use super::super::registry::session_handles;
use super::super::{
    ACTIVE_SESSION_ID, Arc, EVENT_QUEUE, EnvUnowned, Event, JClass, Mutex, NOTIFICATION_QUEUE,
    Session, ThrowRuntimeExAndFailure,
};
use super::clipboard::handle_clipboard_reads;

/// 同一时刻只允许一个推进者：渲染线程 `pollEvent` 与后台 `pumpSessions` 可能并发。
/// 并发推进会让「未作答计数检查 → 登记」与每帧削减回写上限被两倍突破。
static SESSION_PUMP_LOCK: Mutex<()> = Mutex::new(());
static PUMP_SKIPPED_THROTTLE: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::with_interval(5_000);

/// 推进泵的跨帧复用缓冲：每帧新建五个 Vec 会在 60fps 下持续分配，
/// 而它们的内容每帧都被排空。缓冲按线程保存（渲染线程与后台推进
/// 线程各一份），泵的单推进者门闩保证同一时刻只有一份在用。
#[derive(Default)]
struct PumpBuffers {
    events: Vec<Event>,
    notifications: Vec<Event>,
    exits: Vec<(u64, crate::terminal::session::ReportedExit)>,
    clipboard_reads: Vec<(u64, String)>,
    poll_batch: Vec<(u64, Arc<Mutex<Session>>, bool)>,
}

impl PumpBuffers {
    /// 清空全部缓冲但保留容量：`poll_batch` 里的会话 Arc 必须及时释放，
    /// 否则已销毁会话被缓冲多留一帧。
    fn reset(&mut self) {
        self.events.clear();
        self.notifications.clear();
        self.exits.clear();
        self.clipboard_reads.clear();
        self.poll_batch.clear();
    }
}

thread_local! {
    static PUMP_BUFFERS: std::cell::RefCell<PumpBuffers> =
        std::cell::RefCell::new(PumpBuffers::default());
}

// ── 会话推进泵 ──────────────────────────────────────────────────────
/// 推进全部会话的终端状态，并把本轮产生的事件推入事件队列。
///
/// 与 [`poll_event_inner`] 的步骤 2 分离，使 [`Java_terminal_emulator_bridge_NativeBridge_pumpSessions`]
/// 可在渲染暂停期间单独调用：此时渲染线程已停，`pollEvent` 无人调用，若会话也不再
/// 推进，有界输出通道会填满 → 读线程阻塞 → PTY 内核缓冲填满 → 后台作业停摆。
/// 本函数不消费事件队列，故后台期间产生的剪贴板、退出等事件仍在队列中，
/// 渲染恢复后由 `pollEvent` 正常派发。
pub(crate) fn pump_sessions() {
    let Some(_pump_guard) = SESSION_PUMP_LOCK.try_lock() else {
        if let Some(count) = PUMP_SKIPPED_THROTTLE.record() {
            log::warn!("pump_sessions skipped: another pump in progress ({count} times)");
        }
        return;
    };
    // 步骤 1：轮询活跃会话的新事件。先收集事件，释放会话锁后再推入，
    // 以保持锁顺序 `SESSION_REGISTRY` → `Session` → `EVENT_QUEUE`。
    // 绝不在持有 `Session` 锁时锁 `EVENT_QUEUE`。
    // 取出本线程的复用缓冲（panic 时缓冲随栈展开丢失，下一帧重新分配，
    // 不留中毒状态）；正常路径在函数末尾归还。
    let mut buffers = PUMP_BUFFERS.with(|cell| std::mem::take(&mut *cell.borrow_mut()));
    buffers.reset();
    // 本帧可上报 Exit 事件的会话（退出码已就绪者）及其退出结果与存活时长。
    // 退出码在会话锁内就地判定：只读一次 Mutex，不再有原先「先锁存上报标志、再忙等
    // 最多 100ms 取码」的两段式——那会在渲染线程上引入可见停顿，且超时只能上报
    // 伪造的 0。改为每帧问一次「退出了吗」，未就绪就下一帧再问，零阻塞。
    // 剪贴板/退出的轮询对活跃会话与所有后台会话完全相同，共用同一实现。
    let collect_session_events =
        |session_id: u64,
         session: &mut Session,
         events: &mut Vec<Event>,
         notifications: &mut Vec<Event>,
         exits: &mut Vec<(u64, crate::terminal::session::ReportedExit)>| {
            if session.take_bell() {
                events.push(Event::Bell { session_id });
            }
            if let Some(update) = session.poll_progress() {
                events.push(Event::Progress {
                    session_id,
                    state: update.state.wire_name(),
                    progress: update.progress,
                });
            }
            if let Some(text) = session.poll_clipboard() {
                events.push(Event::Clipboard { session_id, text });
            }
            // OSC 9 / OSC 777 通知：取走全部待上报条目（宿主一次可消费多条）。
            while let Some((title, body)) = session.poll_notification() {
                notifications.push(Event::DesktopNotification {
                    session_id,
                    title,
                    body,
                });
            }
            // 退出码就绪才上报（`take_reported_exit` 内部同时锁存「已上报」），后台扫描
            // 分支走同一判定：既保证退出事件恰好一次，也保证报出的是真实退出码。
            if let Some(reported) = session.take_reported_exit() {
                exits.push((session_id, reported));
            }
        };
    let active_id = ACTIVE_SESSION_ID.load(std::sync::atomic::Ordering::Acquire);
    // 采集本帧要处理的会话句柄：读锁内只克隆 Arc，不做任何会话工作。
    // 慢会话的 VT 解析/查询若顶着读锁跑，会把 setScrollOffset 等写锁饿死，
    // 并把单个会话的停顿放大成全局停顿。
    // 句柄是 Arc：锁外处理期间会话被销毁，也只是对着已死的 Arc 做无害功——
    // 事件都带 session_id（Kotlin 侧对未知会话本就是空操作/幂等回收），
    // take 系调用是锁存式的（恰好一次），不存在双重上报。
    {
        let handles = session_handles();
        let batch = &mut buffers.poll_batch;
        // 活跃会话先处理：它拿全部帧预算，其余会话每帧只分到一小块。
        if active_id != 0
            && let Some((_, handle)) = handles.iter().find(|(id, _)| *id == active_id)
        {
            batch.push((active_id, Arc::clone(handle), true));
        }
        // 后台会话同样先收句柄（跳过活跃者，避免一帧处理两次）。
        for (id, handle) in handles {
            if active_id != 0 && id == active_id {
                continue;
            }
            batch.push((id, handle, false));
        }
    }
    // 锁外逐个处理：活跃会话全量，其余每帧 2 块保管道流动。
    for (session_id, session_handle, is_active) in &buffers.poll_batch {
        let mut session = session_handle.lock();
        if *is_active {
            // 处理来自 PTY 读取线程的 VT 输出。这是驱动全部终端状态更新的关键路径：
            // 从 `output_rx` 读取数据送入 Ghostty 的 VT 解析器，并填充下方轮询的
            // 各类事件标志（剪贴板等）。缺少此调用则终端永远不处理输出，输出通道死锁。
            session.process_output();
            // 检查 OSC 52 剪贴板读取请求（`ESC ] 52 ; c ; ?`）。此处（会话锁内）
            // 取走全部待答 selection；一次性槽位与应答线程在注册表/会话锁释放后才建立
            // （见下方），保持锁顺序单一方向。超限由下方单会话上限显式作答。
            for selection in session.take_clipboard_reads() {
                buffers.clipboard_reads.push((*session_id, selection));
            }
        } else {
            // 每个后台会话每帧 2 块：足以在持续输出下不让读取线程阻塞。
            // 后台会话的输出通道一旦填满（读取线程阻塞在有界发送 → PTY 内核缓冲填满
            // → 子进程写入阻塞）就会冻结后台作业；每帧排空若干块既保持管道流动，
            // 又不饿死活跃会话的帧预算。
            session.poll_pty_output();
            // 后台会话同样收割读请求。只排活跃者会让本队列无界增长（后台程序持续
            // 发读请求时每帧进一条、从不取出），且那些程序永远收不到应答。走的是
            // 与活跃会话同一条削减路径，故成本同样受下方的每帧上限约束。
            for selection in session.take_clipboard_reads() {
                buffers.clipboard_reads.push((*session_id, selection));
            }
        }
        // 立即消费事件标志并带上正确的 `session_id` 推入。若留着不管，
        // 它们会在数分钟后该会话重新活跃时被重放（陈旧重放）。
        collect_session_events(
            *session_id,
            &mut session,
            &mut buffers.events,
            &mut buffers.notifications,
            &mut buffers.exits,
        );
        // 会话锁在此释放（循环迭代末尾）。
    }
    // handle_clipboard_reads 按值消费读请求表：take 后该表容量不保留，
    // 其余四份缓冲跨帧复用。
    let clipboard_reads = std::mem::take(&mut buffers.clipboard_reads);
    handle_clipboard_reads(clipboard_reads, &mut buffers.events);

    if !buffers.exits.is_empty() {
        // 进程退出使 working/blocked 程序状态失效，而失效判定在收割
        // 快照时才做；不置脏标志，收割门控会跳过它，指示点永久残留。
        crate::terminal::ghostty_terminal::mark_program_status_dirty();
    }
    for (id, reported) in buffers.exits.drain(..) {
        buffers.events.push(Event::Exit {
            session_id: id,
            code: match reported {
                crate::terminal::session::ReportedExit::Code(code) => Some(code),
                crate::terminal::session::ReportedExit::Unknown => None,
            },
        });
    }
    // 推入已收集的事件——此时不持有 `Session` 或 `SESSION_REGISTRY` 锁。
    // drain 排空但保留容量，供下一帧复用。
    for event in buffers.events.drain(..) {
        EVENT_QUEUE.push(event);
    }
    for event in buffers.notifications.drain(..) {
        NOTIFICATION_QUEUE.push(event);
    }
    buffers.reset();
    PUMP_BUFFERS.with(|cell| *cell.borrow_mut() = buffers);
}

/// 不消费事件的会话推进泵：渲染暂停期间维持终端状态前进，避免后台作业停摆。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_pumpSessions(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
) {
    jni_export_guard!(&mut unowned_env, (), |_env| pump_sessions());
}

#[cfg(test)]
mod tests {
    use super::{Event, PumpBuffers};

    /// 复用缓冲 reset 后长度归零但容量保留：下一帧填充不再分配。
    #[test]
    fn pump_buffers_reset_keeps_capacity() {
        let mut buffers = PumpBuffers::default();
        buffers.events.push(Event::Bell { session_id: 1 });
        buffers.notifications.push(Event::Bell { session_id: 2 });
        buffers.clipboard_reads.push((1, "c".to_string()));
        let capacities = (
            buffers.events.capacity(),
            buffers.notifications.capacity(),
            buffers.clipboard_reads.capacity(),
        );
        assert!(capacities.0 > 0 && capacities.1 > 0 && capacities.2 > 0);
        buffers.reset();
        assert!(buffers.events.is_empty());
        assert!(buffers.notifications.is_empty());
        assert!(buffers.clipboard_reads.is_empty());
        assert!(buffers.poll_batch.is_empty());
        assert_eq!(buffers.events.capacity(), capacities.0);
        assert_eq!(buffers.notifications.capacity(), capacities.1);
        assert_eq!(buffers.clipboard_reads.capacity(), capacities.2);
    }
}
