use super::registry::{render_wake, session_handles};
use super::render::{pump_sessions, string_to_jstring};
use super::{
    Duration, EVENT_QUEUE, Env, EnvUnowned, Event, JClass, NOTIFICATION_QUEUE,
    ThrowRuntimeExAndFailure, jlong, jstring,
};
use crate::event::EventQueue;

// ── 渲染唤醒 ────────────────────────────────────────────────────
// ══════════════════════════════════════════════════════════════════════════
// JNI 导出：waitForOutput / wakeRender
// ══════════════════════════════════════════════════════════════════════════

/// 渲染循环的驻留点：等新输出或任意唤醒信号，返回新的唤醒代数。
///
/// `last_generation` 是调用方上次拿到的代数；期间若已发生 notify，立即返回，
/// 因此「检查完信号再进场」与 notify 竞争也不会丢唤醒。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_waitForOutput(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    session_id: jlong,
    last_generation: jlong,
    timeout_millis: jlong,
) -> jlong {
    jni_export_guard!(&mut unowned_env, last_generation, |_env| {
        // 负值是调用方缺陷：记日志并按 0 处理，不静默吞掉。
        if timeout_millis < 0 || last_generation < 0 {
            log::warn!(
                "waitForOutput 负参数 timeout={timeout_millis} generation={last_generation}"
            );
        }
        // 上限封顶：调用方传极大值会把渲染线程无限期挂起且销毁路径无法打断。
        const MAX_WAIT_MILLIS: u64 = 10_000;
        let requested_millis = u64::try_from(timeout_millis).unwrap_or(0);
        if requested_millis > MAX_WAIT_MILLIS {
            log::warn!("waitForOutput timeout={requested_millis} 超上限，钳到 {MAX_WAIT_MILLIS}");
        }
        let timeout = Duration::from_millis(requested_millis.min(MAX_WAIT_MILLIS));
        let last_generation = u64::try_from(last_generation).unwrap_or(0);
        // 注册表读锁只用于取一份 Arc：等待期间绝不能持注册表锁（销毁会话要写锁）。
        let wake = render_wake(session_id as u64);
        if let Some(wake) = wake {
            wake.wait(last_generation, timeout) as jlong
        } else {
            // 会话已销毁：按同一节奏睡一段再返回，调用方下一拍就会看到会话消失
            // 并退出循环。返回原代数而不是新值，避免伪造「有新信号」。
            std::thread::sleep(timeout);
            last_generation as jlong
        }
    })
}

/// 唤醒指定会话的渲染循环（vsync、输入、滚动、选区等所有 Kotlin 侧信号）。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_wakeRender(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    session_id: jlong,
) {
    jni_export_guard!(&mut unowned_env, (), |_env| {
        let wake = render_wake(session_id as u64);
        if let Some(wake) = wake {
            wake.notify();
        }
    });
}

// ── 事件轮询 ────────────────────────────────────────────────────
// ══════════════════════════════════════════════════════════════════════════
// JNI 导出：pollEvent
// ══════════════════════════════════════════════════════════════════════════

#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_pollEvent<'local>(
    mut unowned_env: EnvUnowned<'local>,
    class: JClass<'local>,
) -> jstring {
    // 此处的 panic（如 ghostty 的 VT 处理内部）会 abort 整个进程，故转为 Java 异常。
    jni_export_guard!(&mut unowned_env, std::ptr::null_mut(), |env| {
        poll_event_inner(env, class)
    })
}

/// 收割各会话的 OSC 7501 程序状态快照，双路投递事件队列与通知队列
/// （Kotlin 同一 store 去重、只通知一次；后台经通知队列及时送达）。
/// 会话锁忙则本轮跳过，快照留待下轮，不阻塞轮询线程。
fn harvest_program_status() {
    // 脏标志门控：无会话报告过程序状态变化时，整段收割（克隆全部会话
    // 句柄 + 逐个 try_lock）跳过。排空循环每取一条事件都会走到这里，
    // 无门控时一帧最多白收割 MAX_EVENTS_PER_POLL 次。
    if !crate::terminal::ghostty_terminal::take_program_status_dirty() {
        return;
    }
    let mut snapshots = Vec::new();
    let mut skipped_locked_session = false;
    for (session_id, session) in session_handles() {
        let Some(mut session) = session.try_lock() else {
            skipped_locked_session = true;
            continue;
        };
        if let Some(records) = session.take_program_status_snapshot() {
            snapshots.push(Event::ProgramStatus {
                session_id,
                records,
            });
        }
    }
    if skipped_locked_session {
        // 有会话没收割成：脏标志已取走，必须重新置位，否则该会话的
        // 快照要等下一次状态变化才会被收割（可能永远不来）。
        crate::terminal::ghostty_terminal::mark_program_status_dirty();
    }
    // 释放全部会话锁后再入队，保持锁顺序 registry → Session → EventQueue。
    for event in snapshots {
        EVENT_QUEUE.push(event.clone());
        NOTIFICATION_QUEUE.push(event);
    }
}

/// peek 后 pop：序列化或 jstring 分配失败时事件留在队首下轮重试，
/// 不得先 pop 再失败丢事件（退出/清除类事件丢了无从补发）。
fn deliver_peeked_event(env: &mut Env<'_>, queue: &EventQueue, entry: &str) -> jstring {
    let Some((sequence, event)) = queue.peek() else {
        return std::ptr::null_mut();
    };
    let json = match serde_json::to_string(&event) {
        Ok(json) => json,
        Err(error) => {
            log::error!("{entry}: event serialization failed: {error}");
            return std::ptr::null_mut();
        }
    };
    let result = string_to_jstring(env, &json);
    if !result.is_null() {
        queue.pop_front_if_seq(sequence);
    }
    result
}

pub(super) fn poll_event_inner<'local>(env: &mut Env<'local>, _class: JClass<'local>) -> jstring {
    // 队列已有待交付事件时直接交付：宿主排空循环每取一条就调一次，
    // 每条都先推进全部会话等于把一帧的推进做 MAX_EVENTS_PER_POLL 遍；
    // 推进新产生的事件本就排在现有事件之后，推迟到队列排空的那一调
    // 不改变交付顺序。积压有界（队列上限），推进至多推迟积压排空的
    // 帧数，且积压期间不再产生新事件（产生事件靠推进本身）。
    if EVENT_QUEUE.is_dirty() {
        return deliver_peeked_event(env, &EVENT_QUEUE, "pollEvent");
    }
    // 步骤 1：推进全部会话（输出灌入终端、收割 VT 副作用、事件入队）。
    pump_sessions();
    harvest_program_status();
    // 步骤 2：peek 交付成功后才 pop。
    deliver_peeked_event(env, &EVENT_QUEUE, "pollEvent")
}

// ══════════════════════════════════════════════════════════════════════════
// JNI 导出：pollNotificationEvent
// ══════════════════════════════════════════════════════════════════════════

/// 取走一个待上报的桌面通知事件（JSON）；无通知时返回 null。
///
/// 与 `pollEvent` 分开：后台期间只有会话推进泵在跑，它要取得到通知（否则通知
/// 要等用户回到应用才出现），却不得取走退出事件。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_pollNotificationEvent<
    'local,
>(
    mut unowned_env: EnvUnowned<'local>,
    class: JClass<'local>,
) -> jstring {
    jni_export_guard!(&mut unowned_env, std::ptr::null_mut(), |env| {
        poll_notification_event_inner(env, class)
    })
}

pub(super) fn poll_notification_event_inner<'local>(
    env: &mut Env<'local>,
    _class: JClass<'local>,
) -> jstring {
    // 先 try_lock 收割已产生的程序状态（不推进会话），队列仍空才推进
    // 一轮再收割；交付走 peek 后 pop，失败不丢事件。
    harvest_program_status();
    if !NOTIFICATION_QUEUE.is_dirty() {
        pump_sessions();
        harvest_program_status();
    }
    deliver_peeked_event(env, &NOTIFICATION_QUEUE, "pollNotificationEvent")
}

/// 取一条待上报的桌面通知。
///
/// 队列非空时直接取用，**不推进会话**：排空方每取一条通知就调一次轮询入口，
/// 先推进后取等于每条通知一次全量会话推进（推进要取会话锁并解析 VT 输出，与
/// 渲染线程争锁）。队列非空说明已有通知待取，此时推进与否都不改变这一轮的取用结果。
///
/// 队列为空时推进一次会话再取：通知的产出依赖会话推进（OSC 9 序列要先被 VT 解析，
/// 回调才会触发），故本入口在无通知可取时自带推进，不能指望渲染循环或后台推进泵
/// 恰好先跑过一轮。
#[cfg(test)]
pub(super) fn take_notification_event(queue: &EventQueue, pump: impl FnOnce()) -> Option<Event> {
    if let Some(event) = queue.pop() {
        return Some(event);
    }
    pump();
    queue.pop()
}
