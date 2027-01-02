//! 中立事件类型与线程安全事件队列。事件从终端引擎流向 JNI 桥接：会话推入
//! [`EventQueue`]，Kotlin `pollEvent()` 按 FIFO 消费。

use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::slow_log::CountedLogThrottle;

/// 缓冲区满时丢弃最旧事件的上限；避免事件突发超过 UI 消费速度时内存无界增长。
const MAX_QUEUED_EVENTS: usize = 1024;

/// 队列负载字节预算：条数上限挡不住大负载——单条剪贴板事件可达 1MiB，
/// 1024 条即近 1GiB。字节预算与条数上限取先到者，淘汰规则与满队列相同。
const MAX_QUEUED_EVENT_BYTES: usize = 8 * 1024 * 1024;

/// 每条事件的固定记账开销（枚举与字符串头等），使小事件也占预算。
const EVENT_OVERHEAD_BYTES: usize = 64;

/// 溢出告警的最小间隔（毫秒，限频）。
const OVERFLOW_WARN_INTERVAL_MS: u64 = 1_000;

/// OSC 7501 程序状态的一条记录（全量快照中的一项）。
///
/// 字段与 Kotlin `ProgramStatusRecord` 契约固定一致：缺失字段序列化为
/// JSON `null`，不省略。`state` 是稳定线上名
/// （`working`/`blocked`/`done`/`error`；`idle` 视为无状态，不进快照）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ProgramStatusRecord {
    /// 记录 id（空串为根记录，`/` 分隔父子）。
    pub id: String,
    /// 稳定状态名：`working`/`blocked`/`done`/`error`。
    pub state: &'static str,
    /// 阻塞种类稳定名：`permission`/`question`/`auth`；无种类为 `null`。
    pub kind: Option<&'static str>,
    /// 0..=100 进度；未报告为 `null`。
    pub progress: Option<u8>,
    /// 程序名；无 app 的记录已由 Rust 侧从最近祖先继承后填入。
    pub app: Option<String>,
    /// 标题；未报告为 `null`。
    pub title: Option<String>,
    /// 消息正文；未报告为 `null`。
    pub message: Option<String>,
}

impl ProgramStatusRecord {
    /// 本条记录的负载字节估算（队列字节预算记账用）。
    fn payload_bytes(&self) -> usize {
        self.id.len()
            + self.app.as_deref().map_or(0, str::len)
            + self.title.as_deref().map_or(0, str::len)
            + self.message.as_deref().map_or(0, str::len)
            + EVENT_OVERHEAD_BYTES
    }
}

/// Rust 发往 Kotlin UI 层的事件。触发来源：`Clipboard` = OSC 52 写入，
/// `ClipboardRead` = OSC 52 读取请求，`Bell` = 终端响铃（BEL，0x07），
/// `DesktopNotification` = OSC 9 / OSC 777 桌面通知，
/// `Exit` = `session.is_exited()`；
/// 均由 `session` 产生（`Exit` 亦可经 `pollEvent` 上报）。
///
/// 跨 JNI 边界前统一序列化为 JSON，用内部标签（`#[serde(tag = "event")]`）供 Kotlin 匹配。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// 剪贴板写入内容：OSC 52 set 交由 Kotlin 经 `setPrimaryClip` 写入系统剪贴板。
    Clipboard {
        /// 事件归属的会话 id。
        session_id: u64,
        /// 写入系统剪贴板的文本内容。
        text: String,
    },
    /// 子进程已退出。
    Exit {
        /// 事件归属的会话 id。
        session_id: u64,
        /// 退出码；`None` 表示子进程已退出但码无从取得（`waitpid` 失败），序列化为
        /// JSON `null`。绝不用 0 顶替——那会把一次原因不明的死亡说成正常退出。
        code: Option<i32>,
    },
    /// 终端收到 BEL（0x07）：Kotlin 侧按 `bell-character` 设置振动/提示音/忽略。
    /// 响铃无负载也无归属语义，Kotlin 侧按「本帧发生过」折叠。
    Bell {
        /// 事件归属的会话 id。
        session_id: u64,
    },
    /// OSC 9;4 进度更新：`state` 是稳定的线上状态名，`progress` 为上游解析后的百分比。
    Progress {
        /// 事件归属的会话 id。
        session_id: u64,
        /// 稳定状态名：`remove`/`set`/`error`/`indeterminate`/`pause`。
        state: &'static str,
        /// 0..=100 百分比；仅 `set`/`error`/`pause` 可携带。
        progress: Option<u8>,
    },
    /// OSC 9 / OSC 777 桌面通知：程序请求弹出一条通知。
    ///
    /// 标题与正文是程序给出的原始字节按替换字符解码的结果；OSC 9 不带标题，
    /// 故标题常为空串。
    DesktopNotification {
        /// 事件归属的会话 id。
        session_id: u64,
        /// 通知标题；协议未给出时为空串。
        title: String,
        /// 通知正文。
        body: String,
    },
    /// OSC 52 剪贴板读取请求（`ESC ] 52 ; c ; ?`）：宿主读系统剪贴板后经
    /// `clipboardResult()` JNI 应答，Rust 写回 PTY。携带请求的 selection 名。
    ClipboardRead {
        /// 事件归属的会话 id。
        session_id: u64,
        /// 读取请求的 id：宿主应答时原样带回，用于配对请求与应答。
        request_id: u64,
        /// 被请求的剪贴板选择名（如 `c`、`p`、`s`）。
        selection: String,
    },
    /// OSC 7501 程序状态全量快照：`records` 是该会话当前全部可见记录，
    /// 空表表示状态已清除（宿主须据此撤下指示点）。同一快照经事件队列与
    /// 通知队列双路投递，宿主按状态去重、只通知一次。
    ProgramStatus {
        /// 事件归属的会话 id。
        session_id: u64,
        /// 全量记录快照（不含 `idle`）。
        records: Vec<ProgramStatusRecord>,
    },
}

impl Event {
    /// 本事件的负载字节估算（队列字节预算记账用）。
    fn payload_bytes(&self) -> usize {
        let payload = match self {
            Event::Clipboard { text, .. } => text.len(),
            Event::DesktopNotification { title, body, .. } => title.len() + body.len(),
            Event::ClipboardRead { selection, .. } => selection.len(),
            Event::ProgramStatus { records, .. } => {
                records.iter().map(ProgramStatusRecord::payload_bytes).sum()
            }
            Event::Exit { .. } | Event::Bell { .. } | Event::Progress { .. } => 0,
        };
        payload + EVENT_OVERHEAD_BYTES
    }
}

/// Rust 与 Kotlin 共享的线程安全事件队列，FIFO 消费。
///
/// 锁顺序：若需同时持有 JNI `SESSION_REGISTRY` 与本队列，必须先锁 `SESSION_REGISTRY`
/// 再锁队列，反序会死锁。
pub struct EventQueue {
    inner: Mutex<EventQueueInner>,
    /// 队列非空的无锁镜像（脏标志）：`pollEvent` 每帧先看它——有事件待
    /// 交付时直接交付，不再先推进全部会话并收割程序状态（排空循环里
    /// 每取一条就全量推进一次是纯浪费，推进产生的事件本就排在现有
    /// 事件之后）。只在持 `inner` 锁改动队列时同步，故与队列内容一致；
    /// 读取方只把它当「是否值得先交付」的提示，交付本身仍走锁内 peek。
    dirty: AtomicBool,
    /// 溢出告警的限频闸门（与渲染侧慢帧诊断、终端侧告警共用同一实现）。
    ///
    /// 带计数：窗口内丢弃了多少条事件 MUST 随那一行交出——限频吞掉的是条数，
    /// 不是次数。
    overflow_warn: CountedLogThrottle,
}

/// 队列内部状态：带序号的事件、负载字节总量与下一序号。
///
/// 序号供 peek 后 pop 精确确认队首未被并发消费者换掉（见
/// [`EventQueue::peek`] 与 [`EventQueue::pop_front_if_seq`]）。
struct EventQueueInner {
    queue: VecDeque<(u64, Event)>,
    payload_bytes: usize,
    next_seq: u64,
}

impl Default for EventQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl EventQueue {
    /// 创建空事件队列。
    #[must_use]
    pub const fn new() -> Self {
        Self {
            inner: Mutex::new(EventQueueInner {
                queue: VecDeque::new(),
                payload_bytes: 0,
                next_seq: 0,
            }),
            dirty: AtomicBool::new(false),
            overflow_warn: CountedLogThrottle::with_interval(OVERFLOW_WARN_INTERVAL_MS),
        }
    }

    /// 将事件推入队尾（FIFO）。
    ///
    /// 队列满时绝不丢弃 `Exit` 与 `ClipboardRead`，而是淘汰最旧的其余事件：
    /// `Exit` 的 `exit_reported` 标志在推入时即置位且不会重发，丢失会永久泄漏会话；
    /// `ClipboardRead` 丢失则应答线程只能超时写回空串，远端会把「用户剪贴板为空」
    /// 当成答案粘出空白，且该 RPC 永不重发。
    ///
    /// 例外：满队列中只剩受保护事件时改为丢弃新事件（淘汰它们的后果更糟）。
    pub fn push(&self, event: Event) {
        // parking_lot Mutex 无中毒，故无需恢复分支。
        let mut guard = self.inner.lock();
        let event_bytes = event.payload_bytes();
        // 条数与字节两道界取先到者：超界时逐条淘汰最旧的可淘汰事件，
        // 直到新事件放得下或只剩受保护事件。
        while guard.queue.len() >= MAX_QUEUED_EVENTS
            || guard.payload_bytes + event_bytes > MAX_QUEUED_EVENT_BYTES
        {
            // 队列只剩受保护事件时，Exit 仍须挤出一个位置：`exit_reported` 已锁存
            // 且不重发，丢掉 Exit 就是永久泄漏会话。被挤掉的是最旧的 ClipboardRead
            // ——它的远端本就在等一个可能永远不来的应答（槽位 2s 过期）。
            let victim = guard
                .queue
                .iter()
                .position(|(_, queued)| is_evictable(queued))
                .or_else(|| {
                    matches!(event, Event::Exit { .. })
                        .then(|| {
                            guard.queue.iter().position(|(_, queued)| {
                                matches!(queued, Event::ClipboardRead { .. })
                            })
                        })
                        .flatten()
                });
            let Some(idx) = victim else {
                // 队列只剩受保护事件：淘汰任一都会遗弃会话或让远端粘出空白，
                // 故丢弃新事件。必须出声——`ClipboardRead` 由 PTY 输出驱动
                // （远端可无界地循环 OSC 52 读请求），一次洪泛就能把队列占满，
                // 之后连 `Exit` 都会无声无息地丢：而 `exit_reported` 已置位且
                // 不会重发，会话就此永久泄漏。
                if let Some(dropped_in_window) = self.overflow_warn.record_events(1) {
                    log::warn!(
                        "EventQueue: dropping new event, queue holds only protected \
                         events (full at {MAX_QUEUED_EVENTS}); dropped {dropped_in_window} \
                         events in window"
                    );
                }
                return;
            };
            // 先记录**将被淘汰**的那个事件，移除之后它已不在队列里，取不到。
            // 不能记队首：`Exit` 与 `ClipboardRead` 常位于队首，
            // 照记队首会把「丢失剪贴板」报成从不淘汰的退出事件。
            self.warn_overflow_once(&guard.queue[idx].1);
            let (_, evicted) = guard
                .queue
                .remove(idx)
                .expect("victim 下标来自同一队列的 position");
            guard.payload_bytes -= evicted.payload_bytes();
        }
        let seq = guard.next_seq;
        guard.next_seq = guard.next_seq.wrapping_add(1);
        guard.payload_bytes += event_bytes;
        guard.queue.push_back((seq, event));
        self.dirty.store(true, Ordering::Release);
    }

    /// 队列是否有待交付事件（无锁读脏标志，不克隆队首事件）。
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Acquire)
    }

    /// 队列溢出告警每秒至多一次。带事件种类与会话 ID：溢出日志若不指明丢的是哪种
    /// 事件、从哪个会话来的，看到「队列满」也无从判断影响（退出事件绝不淘汰，故
    /// 丢的只可能是剪贴板，而剪贴板丢失会静默丢失用户刚复制的内容）。
    ///
    /// 行内再带窗口内累计丢弃的事件数：两类丢弃（淘汰最旧的一条、丢弃新来的事件）
    /// 共用一把闸门，计的是同一件事——窗口内一共丢了多少条事件。
    fn warn_overflow_once(&self, dropped: &Event) {
        let (kind, session_id) = match dropped {
            Event::Clipboard { session_id, .. } => ("clipboard", *session_id),
            Event::ClipboardRead { session_id, .. } => ("clipboard_read", *session_id),
            Event::Bell { session_id } => ("bell", *session_id),
            Event::Progress { session_id, .. } => ("progress", *session_id),
            Event::DesktopNotification { session_id, .. } => ("desktop_notification", *session_id),
            Event::Exit { session_id, .. } => ("exit", *session_id),
            Event::ProgramStatus { session_id, .. } => ("program_status", *session_id),
        };
        if let Some(dropped_in_window) = self.overflow_warn.record_events(1) {
            log::warn!(
                "EventQueue: dropping {kind} event of session {session_id} \
                 (queue full at {MAX_QUEUED_EVENTS}); dropped {dropped_in_window} \
                 events in window"
            );
        }
    }

    /// 弹出队首最旧事件（FIFO）。
    pub fn pop(&self) -> Option<Event> {
        let mut guard = self.inner.lock();
        let (_, event) = guard.queue.pop_front()?;
        guard.payload_bytes -= event.payload_bytes();
        self.dirty.store(!guard.queue.is_empty(), Ordering::Release);
        Some(event)
    }

    /// 查看队首事件而不移除，返回（序号，事件克隆）。
    ///
    /// 供「序列化 + 转 jstring 成功后才 pop」的投递路径用：失败时事件仍在
    /// 队首，下次轮询重试，而不是 pop 后丢失（Exit/ClipboardRead 丢失即
    /// 会话泄漏/远端粘空）。成功后以 [`Self::pop_front_if_seq`] 按序号确认
    /// 移除，并发消费者已取走队首时不会误删新队首。
    pub fn peek(&self) -> Option<(u64, Event)> {
        self.inner
            .lock()
            .queue
            .front()
            .map(|(seq, event)| (*seq, event.clone()))
    }

    /// 队首序号与 `seq` 一致时移除队首并返回真；队首已被取走或换成新事件
    /// 时不移除任何事件、返回假。
    pub fn pop_front_if_seq(&self, seq: u64) -> bool {
        let mut guard = self.inner.lock();
        if guard
            .queue
            .front()
            .is_some_and(|(front_seq, _)| *front_seq == seq)
        {
            let (_, event) = guard.queue.pop_front().expect("队首已确认存在");
            guard.payload_bytes -= event.payload_bytes();
            self.dirty.store(!guard.queue.is_empty(), Ordering::Release);
            true
        } else {
            false
        }
    }
}

/// 队列满时允许被淘汰的事件（见 [`EventQueue::push`] 的不可淘汰理由）。
///
/// 非空的程序状态快照可淘汰：它是全量快照，后续快照会纠正宿主状态。
/// 空快照（清除）不可淘汰：它被洪泛挤掉且此后无新状态时，宿主指示点
/// 会永久残留。
fn is_evictable(event: &Event) -> bool {
    match event {
        Event::Exit { .. } | Event::ClipboardRead { .. } => false,
        Event::ProgramStatus { records, .. } => !records.is_empty(),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 本模块的断言全围绕会话 id 与事件顺序，空剪贴板内容是常量。
    fn clip(session_id: u64) -> Event {
        Event::Clipboard {
            session_id,
            text: String::new(),
        }
    }

    #[test]
    fn push_pop_fifo_order() {
        let queue = EventQueue::new();
        queue.push(clip(1));
        queue.push(clip(2));
        queue.push(clip(3));
        assert_eq!(queue.pop(), Some(clip(1)));
        assert_eq!(queue.pop(), Some(clip(2)));
        assert_eq!(queue.pop(), Some(clip(3)));
        assert_eq!(queue.pop(), None);
    }

    /// 脏标志与队列内容同步：推入置位、取空清零、peek 不清零。
    #[test]
    fn dirty_flag_tracks_queue_emptiness() {
        let queue = EventQueue::new();
        assert!(!queue.is_dirty());
        queue.push(clip(1));
        queue.push(clip(2));
        assert!(queue.is_dirty());
        assert!(queue.peek().is_some());
        assert!(queue.is_dirty(), "peek 不交付，脏标志不得清零");
        assert!(queue.pop().is_some());
        assert!(queue.is_dirty(), "仍有一条待交付");
        let (seq, _) = queue.peek().expect("队首存在");
        assert!(queue.pop_front_if_seq(seq));
        assert!(!queue.is_dirty(), "取空后脏标志清零");
        assert!(queue.pop().is_none());
        assert!(!queue.is_dirty());
    }


    #[test]
    fn pop_empty_returns_none() {
        let queue = EventQueue::new();
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn multiple_events_interleaved() {
        let queue = EventQueue::new();
        queue.push(clip(1));
        queue.push(Event::Exit {
            session_id: 2,
            code: Some(0),
        });
        queue.push(clip(3));
        assert_eq!(queue.pop(), Some(clip(1)));
        queue.push(Event::Clipboard {
            session_id: 4,
            text: "hello".into(),
        });
        assert_eq!(
            queue.pop(),
            Some(Event::Exit {
                session_id: 2,
                code: Some(0),
            })
        );
        assert_eq!(queue.pop(), Some(clip(3)));
        assert_eq!(
            queue.pop(),
            Some(Event::Clipboard {
                session_id: 4,
                text: "hello".into(),
            })
        );
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn push_drops_oldest_when_full() {
        let queue = EventQueue::new();
        for session_sequence in 0..(MAX_QUEUED_EVENTS + 8) {
            queue.push(clip(session_sequence as u64));
        }
        // 最旧事件须被丢弃，最新事件保留。
        assert_eq!(queue.pop(), Some(clip(8)));
        assert_eq!(queue.pop(), Some(clip(9)));
    }

    #[test]
    fn push_never_evicts_exit_events() {
        let queue = EventQueue::new();
        // 先填满 Exit，再推入放不下的非 Exit 事件：Exit 必须全部存活
        //（exit_reported 标志已在原生侧置位且不会重发），改为丢弃新事件。
        for session_sequence in 0..MAX_QUEUED_EVENTS {
            queue.push(Event::Exit {
                session_id: session_sequence as u64,
                code: Some(0),
            });
        }
        queue.push(clip(999));
        queue.push(clip(1000));
        // 全部 Exit 存活，其余事件被丢弃。
        let mut exits = 0;
        while let Some(event) = queue.pop() {
            assert!(
                matches!(event, Event::Exit { .. }),
                "non-Exit evicted: {event:?}"
            );
            exits += 1;
        }
        assert_eq!(exits, MAX_QUEUED_EVENTS);
    }

    #[test]
    fn push_evicts_oldest_non_exit_when_mixed() {
        let queue = EventQueue::new();
        // 先填事件，末尾补一个 Exit 至满。
        for session_sequence in 0..(MAX_QUEUED_EVENTS - 1) {
            queue.push(clip(session_sequence as u64));
        }
        queue.push(Event::Exit {
            session_id: 42,
            code: Some(7),
        });
        // 队列已满；新事件应淘汰最旧的（session 0），而非 Exit。
        queue.push(clip(1000));
        let popped = (0..MAX_QUEUED_EVENTS)
            .filter_map(|_| queue.pop())
            .collect::<Vec<_>>();
        assert_eq!(popped[0], clip(1));
        assert!(popped.contains(&Event::Exit {
            session_id: 42,
            code: Some(7),
        }));
        assert_eq!(popped[MAX_QUEUED_EVENTS - 1], clip(1000));
    }

    #[test]
    fn push_never_evicts_clipboard_read() {
        let queue = EventQueue::new();
        let pending_read = Event::ClipboardRead {
            session_id: 42,
            request_id: 7,
            selection: "c".to_string(),
        };
        queue.push(pending_read.clone());
        for session_sequence in 0..MAX_QUEUED_EVENTS {
            queue.push(clip(session_sequence as u64));
        }
        // 队列已满（1 个 ClipboardRead + 1024 个 Clipboard）。被淘汰的只能是 Clipboard。
        assert_eq!(
            queue.pop(),
            Some(pending_read),
            "ClipboardRead 被淘汰会让远端粘出空剪贴板"
        );
    }

    #[test]
    fn push_never_evicts_clipboard_read_when_mixed() {
        let queue = EventQueue::new();
        for session_sequence in 0..(MAX_QUEUED_EVENTS - 1) {
            queue.push(clip(session_sequence as u64));
        }
        queue.push(Event::ClipboardRead {
            session_id: 42,
            request_id: 7,
            selection: "c".to_string(),
        });
        assert!(
            (0..MAX_QUEUED_EVENTS)
                .filter_map(|_| queue.pop())
                .any(|event| event
                    == Event::ClipboardRead {
                        session_id: 42,
                        request_id: 7,
                        selection: "c".to_string(),
                    }),
            "混合队列中 ClipboardRead 必须存活"
        );
    }

    #[test]
    fn overflow_drops_are_counted_for_the_next_window() {
        let queue = EventQueue::new();
        for session_sequence in 0..MAX_QUEUED_EVENTS {
            queue.push(clip(session_sequence as u64));
        }
        // 队列已满：此后每次推入都淘汰最旧的一条，即每次都丢一条事件。
        queue.push(clip(9000));
        queue.push(clip(9001));
        queue.push(clip(9002));
        // 首条丢弃即放行，窗口计数 1 已随那一行交出；其后两次攒在窗口里，
        // 待下次放行时一并交出——限频吞掉的是条数，不是次数。
        assert_eq!(queue.overflow_warn.pending_count(), 2);
    }

    /// 受保护事件占满队列时，Exit 仍必须挤出一个位置：`exit_reported` 已锁存且不重发，
    /// 丢掉 Exit 就是永久泄漏会话；被挤出的是最旧的 ClipboardRead（其远端本就可能
    /// 等不到应答，槽位 2s 过期）。
    #[test]
    fn exit_evicts_the_oldest_clipboard_read_when_only_protected_events_remain() {
        let queue = EventQueue::new();
        for request in 0..MAX_QUEUED_EVENTS {
            queue.push(Event::ClipboardRead {
                session_id: request as u64,
                request_id: request as u64,
                selection: "c".to_string(),
            });
        }
        let exit = Event::Exit {
            session_id: 7,
            code: Some(1),
        };
        queue.push(exit.clone());

        let popped: Vec<_> = (0..MAX_QUEUED_EVENTS).filter_map(|_| queue.pop()).collect();
        assert_eq!(popped.len(), MAX_QUEUED_EVENTS, "队列长度不得增长");
        assert!(popped.contains(&exit), "Exit 不得被剪贴板读请求挤掉");
        assert!(
            !popped.contains(&Event::ClipboardRead {
                session_id: 0,
                request_id: 0,
                selection: "c".to_string(),
            }),
            "被挤出的是最旧的读请求"
        );
    }

    #[test]
    fn push_pop_default_works() {
        let queue: EventQueue = EventQueue::default();
        queue.push(Event::Exit {
            session_id: 1,
            code: Some(0),
        });
        assert_eq!(
            queue.pop(),
            Some(Event::Exit {
                session_id: 1,
                code: Some(0),
            })
        );
        assert_eq!(queue.pop(), None);
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;

    #[test]
    fn clipboard_serializes_with_snake_case_tag() {
        // Kotlin `PollEvent.Clipboard` 的解码契约：`@SerialName("clipboard")` 匹配事件
        // 标签，`session_id`/`text` 匹配字段名。标签或字段名漂移会让
        // kotlinx-serialization 抛 UnknownField/MissingField，事件整批丢弃，
        // 用户刚复制的内容就此消失。
        let json = serde_json::to_string(&Event::Clipboard {
            session_id: 9,
            text: "hello".to_string(),
        })
        .expect("clipboard serializes");
        assert_eq!(
            json,
            r#"{"event":"clipboard","session_id":9,"text":"hello"}"#
        );
    }

    #[test]
    fn clipboard_read_serializes_with_snake_case_tag() {
        // Kotlin `PollEvent.ClipboardRead` 的解码契约：`@SerialName("clipboard_read")`
        // 匹配事件标签，`session_id`/`request_id`/`selection` 匹配字段名。请求 id 是
        // 应答的配对依据，漂移会让应答找不到请求，远端把空剪贴板粘出来。
        let json = serde_json::to_string(&Event::ClipboardRead {
            session_id: 9,
            request_id: 3,
            selection: "c".to_string(),
        })
        .expect("clipboard read serializes");
        assert_eq!(
            json,
            r#"{"event":"clipboard_read","session_id":9,"request_id":3,"selection":"c"}"#
        );
    }
}

#[cfg(test)]
mod bell_tests {
    use super::*;

    #[test]
    fn bell_serializes_with_snake_case_tag() {
        // Kotlin `PollEvent.Bell` 的解码契约：`@SerialName("bell")` 匹配事件标签，
        // `@SerialName("session_id")` 匹配会话字段。标签或字段名漂移会让
        // kotlinx-serialization 抛 UnknownField/MissingField，事件整批丢弃。
        let json = serde_json::to_string(&Event::Bell { session_id: 9 }).expect("bell serializes");
        assert_eq!(json, r#"{"event":"bell","session_id":9}"#);
    }

    #[test]
    fn bell_is_evictable_when_queue_full() {
        // 响铃是「发生过」提示：限频执行器随后还会收窄，丢一条不导致失步，
        // 故允许被淘汰——队列满时 Exit/ClipboardRead 优先存活。
        assert!(is_evictable(&Event::Bell { session_id: 1 }));
    }
}

#[cfg(test)]
mod notification_tests {
    use super::*;

    #[test]
    fn desktop_notification_serializes_with_snake_case_tag() {
        // Kotlin `PollEvent.DesktopNotification` 的解码契约：`@SerialName("desktop_notification")`
        // 匹配事件标签，`session_id`/`title`/`body` 匹配字段名。标签或字段名漂移会让
        // kotlinx-serialization 抛 UnknownField/MissingField，通知整批丢弃。
        let json = serde_json::to_string(&Event::DesktopNotification {
            session_id: 9,
            title: "Title".to_string(),
            body: "Body".to_string(),
        })
        .expect("desktop notification serializes");
        assert_eq!(
            json,
            r#"{"event":"desktop_notification","session_id":9,"title":"Title","body":"Body"}"#
        );
    }

    #[test]
    fn desktop_notification_is_evictable_when_queue_full() {
        // 通知可被程序洪泛，队列满时允许淘汰：丢一条通知不会失步（不涉及协议应答）。
        assert!(is_evictable(&Event::DesktopNotification {
            session_id: 1,
            title: String::new(),
            body: "Body".to_string(),
        }));
    }
}

#[cfg(test)]
mod exit_tests {
    use super::*;

    #[test]
    fn exit_with_known_code_serializes_the_code() {
        // Kotlin PollEvent.Exit 的解码契约：`code` 缺省为 0，故真实码必须显式出现，
        // 否则一次 137 的 OOM 退出会被 Kotlin 侧读成正常退出。
        let json = serde_json::to_string(&Event::Exit {
            session_id: 3,
            code: Some(137),
        })
        .expect("exit serializes");
        assert_eq!(json, r#"{"event":"exit","session_id":3,"code":137}"#);
    }

    #[test]
    fn exit_with_unknown_code_serializes_null_not_zero() {
        // `code: None`（waitpid 失败）必须序列化为 JSON `null`，让 Kotlin 侧能区分
        // 「查不到退出码」与「退出码就是 0」。序列化成 0 就等于把原因不明的死亡谎报成
        // 正常退出，这正是本改动要消除的缺陷。
        let json = serde_json::to_string(&Event::Exit {
            session_id: 3,
            code: None,
        })
        .expect("exit serializes");
        assert_eq!(json, r#"{"event":"exit","session_id":3,"code":null}"#);
    }
}

#[cfg(test)]
mod progress_tests {
    use super::*;

    #[test]
    fn progress_serializes_with_snake_case_tag() {
        // Kotlin `PollEvent.Progress` 的解码契约：`@SerialName("progress")` 匹配事件标签，
        // `session_id`/`state`/`progress` 匹配字段名；状态名与百分比共同决定进度条显示。
        let json = serde_json::to_string(&Event::Progress {
            session_id: 9,
            state: "set",
            progress: Some(42),
        })
        .expect("progress serializes");
        assert_eq!(
            json,
            r#"{"event":"progress","session_id":9,"state":"set","progress":42}"#
        );
        let json = serde_json::to_string(&Event::Progress {
            session_id: 9,
            state: "remove",
            progress: None,
        })
        .expect("progress remove serializes");
        assert_eq!(
            json,
            r#"{"event":"progress","session_id":9,"state":"remove","progress":null}"#
        );
    }

    #[test]
    fn progress_is_evictable_when_queue_full() {
        // 进度是每会话最新状态快照，程序可无界重发；队列满时允许淘汰旧快照，
        // 但不得挤掉 Exit/ClipboardRead 等不可重发事件。
        assert!(is_evictable(&Event::Progress {
            session_id: 1,
            state: "set",
            progress: Some(1),
        }));
    }
}

#[cfg(test)]
mod program_status_tests {
    use super::*;

    fn record(id: &str, state: &'static str) -> ProgramStatusRecord {
        ProgramStatusRecord {
            id: id.to_string(),
            state,
            kind: None,
            progress: None,
            app: None,
            title: None,
            message: None,
        }
    }

    #[test]
    fn program_status_serializes_with_fixed_contract() {
        // Kotlin PollEvent.ProgramStatus 契约：标签 program_status，字段
        // session_id/records，记录字段 id/state/kind/progress/app/title/message
        // 全量出现、缺失为 null。
        let json = serde_json::to_string(&Event::ProgramStatus {
            session_id: 9,
            records: vec![ProgramStatusRecord {
                id: "build".to_string(),
                state: "blocked",
                kind: Some("permission"),
                progress: Some(40),
                app: Some("agent".to_string()),
                title: Some("需要确认".to_string()),
                message: None,
            }],
        })
        .expect("program status serializes");
        assert_eq!(
            json,
            r#"{"event":"program_status","session_id":9,"records":[{"id":"build","state":"blocked","kind":"permission","progress":40,"app":"agent","title":"需要确认","message":null}]}"#
        );
        let json = serde_json::to_string(&Event::ProgramStatus {
            session_id: 9,
            records: Vec::new(),
        })
        .expect("empty program status serializes");
        assert_eq!(
            json,
            r#"{"event":"program_status","session_id":9,"records":[]}"#
        );
    }

    #[test]
    fn byte_budget_evicts_oldest_large_events() {
        let queue = EventQueue::new();
        // 每条 1MiB：字节预算 8MiB 下至多留 7 条（加记账开销），
        // 条数远未到 1024 也必须淘汰最旧。
        for session_sequence in 0..12u64 {
            queue.push(Event::Clipboard {
                session_id: session_sequence,
                text: "x".repeat(1024 * 1024),
            });
        }
        let mut retained = Vec::new();
        while let Some(Event::Clipboard { session_id, .. }) = queue.pop() {
            retained.push(session_id);
        }
        assert!(retained.len() <= 7, "字节预算须封顶保留条数：{retained:?}");
        assert_eq!(retained.last(), Some(&11), "最新事件必须保留");
        assert!(!retained.contains(&0), "最旧大事件必须被淘汰");
    }

    #[test]
    fn byte_budget_keeps_protected_events() {
        let queue = EventQueue::new();
        queue.push(Event::Exit {
            session_id: 42,
            code: Some(3),
        });
        queue.push(Event::ProgramStatus {
            session_id: 42,
            records: Vec::new(),
        });
        for session_sequence in 0..12u64 {
            queue.push(Event::Clipboard {
                session_id: session_sequence,
                text: "x".repeat(1024 * 1024),
            });
        }
        let mut saw_exit = false;
        let mut saw_clear = false;
        while let Some(event) = queue.pop() {
            saw_exit |= matches!(event, Event::Exit { session_id: 42, .. });
            saw_clear |= matches!(
                event,
                Event::ProgramStatus { session_id: 42, ref records } if records.is_empty()
            );
        }
        assert!(saw_exit, "字节预算淘汰不得挤掉 Exit");
        assert!(saw_clear, "空快照（清除）不得被字节预算淘汰");
    }

    #[test]
    fn peek_does_not_remove_and_pop_front_if_seq_is_exact() {
        let queue = EventQueue::new();
        queue.push(clip_for_peek(1));
        queue.push(clip_for_peek(2));
        let (seq, event) = queue.peek().expect("队首存在");
        assert_eq!(event, clip_for_peek(1));
        // peek 不移除：再次 peek 仍是同一条。
        assert_eq!(queue.peek(), Some((seq, clip_for_peek(1))));
        // 序号不符不误删。
        assert!(!queue.pop_front_if_seq(seq + 100));
        assert_eq!(queue.peek(), Some((seq, clip_for_peek(1))));
        // 序号相符才移除队首，下一条成为新队首。
        assert!(queue.pop_front_if_seq(seq));
        assert_eq!(queue.pop(), Some(clip_for_peek(2)));
        assert_eq!(queue.peek(), None);
    }

    fn clip_for_peek(session_id: u64) -> Event {
        Event::Clipboard {
            session_id,
            text: String::new(),
        }
    }

    #[test]
    fn non_empty_program_status_is_evictable_but_clear_is_not() {
        assert!(is_evictable(&Event::ProgramStatus {
            session_id: 1,
            records: vec![record("a", "working")],
        }));
        assert!(!is_evictable(&Event::ProgramStatus {
            session_id: 1,
            records: Vec::new(),
        }));
    }
}
