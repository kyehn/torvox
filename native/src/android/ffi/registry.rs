//! 会话注册表的唯一入口。
//!
//! 注册表读锁挡住写锁，而写锁由会话销毁/切换持有；读锁内若抛出 JNI 异常，JVM 的
//! GC safepoint 会等待所有 Java 线程到达安全点，而 JNI 调用线程正卡在自己的 Rust
//! 锁上，等不到安全点就放不出锁——整台终端冻在 safepoint 上。故注册表锁只在本模块
//! 内取得：本模块只提供不抛错的访问器，可能抛错的工作一律在调用点、锁外完成。
//!
//! 会话句柄也关在本模块内（[`SessionHandle`]）：模块外只能经本模块的访问器取句柄，
//! 而那些访问器都在读锁释放之后才返回——等会话锁不得跨注册表锁。
//!
//! 锁顺序：`SESSION_REGISTRY` → `Session` → `exit_code`（见 `ffi` 模块文档）。

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, LazyLock};

use parking_lot::RwLock;

use super::{AtomicI32, AtomicI64, Mutex, RenderWake, Session, SessionEntry};

/// 会话注册表：id → 会话条目。读远多于写，故用读写锁。
static SESSION_REGISTRY: LazyLock<RwLock<HashMap<u64, SessionEntry>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// 会话句柄的持有者：字段私有，模块外取不出句柄。
///
/// 会话句柄 MUST 在注册表读锁内取得、锁外使用——等会话锁不得跨过注册表锁
/// （注册表读锁挡住销毁/切换会话的写锁）。把句柄关进本类型，字段的可见性
/// 即纪律：模块外拿不到 `Arc<Mutex<Session>>`，只能经本模块的访问器
/// （[`session_handle`] 等）取——那些访问器都在读锁释放之后才返回句柄。
pub(super) struct SessionHandle(Arc<Mutex<Session>>);

impl SessionHandle {
    /// 造句柄：注册表项的构造方使用。
    pub(super) fn new(session: Arc<Mutex<Session>>) -> Self {
        Self(session)
    }

    /// 取出会话句柄：只能按值取。
    ///
    /// 按值取是关键：`with_entry` 给的是 `&SessionEntry`，取不出里面的句柄，
    /// 故模块外无法在注册表读锁内拿到句柄去取会话锁。
    pub(super) fn into_arc(self) -> Arc<Mutex<Session>> {
        self.0
    }
}

/// 在注册表读锁内读会话条目；会话未登记时返回 `None`。
///
/// 闭包不得抛 JNI 异常：读锁在闭包执行期间持有。需要据此判失败的分支一律在调用点
/// 处理。闭包的返回值不借用条目，故锁外拿不到任何注册表借用。
pub(super) fn with_entry<T>(session_id: u64, work: impl FnOnce(&SessionEntry) -> T) -> Option<T> {
    let registry = SESSION_REGISTRY.read();
    let entry = registry.get(&session_id)?;
    Some(work(entry))
}

/// 取会话句柄（`Arc<Mutex<Session>>`）；注册表读锁在返回前即释放。
pub(super) fn session_handle(session_id: u64) -> Option<Arc<Mutex<Session>>> {
    with_entry(session_id, |entry| Arc::clone(&entry.session.0))
}

/// 取本地输入编码器句柄；会话已销毁时返回 `None`。
///
/// 编码在注册表锁外、会话锁外当场完成（模式取 VT 发布的原子快照），
/// 击键与鼠标移动不再等 VT 线程应答。
pub(super) fn session_input_encoder(
    session_id: u64,
) -> Option<crate::terminal::ghostty_terminal::InputEncoderHandle> {
    with_entry(session_id, |entry| entry.input_encoder.clone())
}

/// 取渲染唤醒器；会话已销毁时返回 `None`。
pub(super) fn render_wake(session_id: u64) -> Option<Arc<RenderWake>> {
    with_entry(session_id, |entry| Arc::clone(&entry.render_wake))
}

/// 取帧所需的共享件：会话句柄与本帧的发布载体。
///
/// 注册表读锁只覆盖取得这份快照：等待会话锁的期间不得持有注册表锁——注册表
/// 写锁被读锁挡住，而销毁/切换/新建会话都要写锁，渲染线程在等会话锁时会把
/// 整台终端的会话操作一起堵住。
pub(super) struct FrameHandles {
    pub(super) session: Arc<Mutex<Session>>,
    pub(super) rendered_cursor: Arc<AtomicI64>,
    pub(super) rendered_scrollback: Arc<AtomicI32>,
    pub(super) rendered_viewport_row: Arc<AtomicI32>,
}

/// 取帧所需的共享件；会话未登记时返回 `None`。
pub(super) fn frame_handles(session_id: u64) -> Option<FrameHandles> {
    with_entry(session_id, |entry| FrameHandles {
        session: Arc::clone(&entry.session.0),
        rendered_cursor: Arc::clone(&entry.rendered_cursor),
        rendered_scrollback: Arc::clone(&entry.rendered_scrollback),
        rendered_viewport_row: Arc::clone(&entry.rendered_viewport_row),
    })
}

/// 测试专用：注册表写锁是否能在期限内取得。
///
/// 取帧路径等待会话锁期间若仍持着注册表读锁，写锁就取不到——这条性质由
/// [`frame_handles`] 的返回类型（不借注册表）保证，此探针把「不持锁」变成
/// 可断言的事实。
#[cfg(test)]
pub(super) fn try_write_registry(timeout: std::time::Duration) -> bool {
    SESSION_REGISTRY.try_write_for(timeout).is_some()
}

/// 测试专用：登记一个 mock 会话，返回会话句柄与其 PTY 观察柄。
///
/// 「建会话 → 登记注册表」在多个用例里复制：注册表是进程级全局量，登记与摘除
/// 的成对语义只有一份，收在一处后各用例只剩自己关心的部分。
#[cfg(test)]
pub(super) fn register_mock_session(
    session_id: u64,
) -> (
    Arc<Mutex<Session>>,
    crate::terminal::mock_pty::MockPtyHandle,
) {
    let (session, pty_handle) = crate::terminal::mock_pty::mock_arc_session();
    with_registry_mut(|registry| {
        registry.insert(
            session_id,
            SessionEntry::new(
                Arc::clone(&session),
                Arc::new(RenderWake::default()),
                crate::terminal::ShellEnv::default().home,
            ),
        );
    });
    (session, pty_handle)
}

/// 测试专用：摘除登记的会话。
#[cfg(test)]
pub(super) fn remove_session(session_id: u64) {
    with_registry_mut(|registry| {
        registry.remove(&session_id);
    });
}

/// 测试专用：占住会话锁，返回守卫。
///
/// 「占住会话锁 → 断言锁确已被占住」在多个用例里复制：守卫类型与占住方式只有
/// 一份，收在一处后各用例只剩自己关心的部分。
#[cfg(test)]
pub(super) fn occupy_session_lock(
    session: &Arc<Mutex<Session>>,
) -> parking_lot::MutexGuard<'_, Session> {
    let guard = session.lock();
    assert!(session.try_lock().is_none(), "前置条件：会话锁须已被占住");
    guard
}

/// 全部已登记会话的 id。
pub(super) fn session_ids() -> Vec<u64> {
    SESSION_REGISTRY.read().keys().copied().collect()
}

/// 全部已登记会话的句柄。
pub(super) fn session_handles() -> Vec<(u64, Arc<Mutex<Session>>)> {
    SESSION_REGISTRY
        .read()
        .iter()
        .map(|(id, entry)| (*id, Arc::clone(&entry.session.0)))
        .collect()
}

/// 在注册表写锁内做一次改动。
///
/// 改动结果（被摘下的会话条目等）在写锁释放后才交给调用方：`Session::drop` 会杀死
/// 子进程并 join 其读取线程（数十至数百毫秒），持锁销毁会把所有会话操作一起堵住。
pub(super) fn with_registry_mut<R>(mutate: impl FnOnce(&mut HashMap<u64, SessionEntry>) -> R) -> R {
    let mut registry = SESSION_REGISTRY.write();
    let result = mutate(&mut registry);
    drop(registry);
    result
}

/// 读某会话最近的帧内光标；会话未登记时返回 `None`（调用方据以区分「未知会话」与
/// 「已知会话但当前无可见光标」）。
pub(super) fn rendered_cursor_packed(session_id: u64) -> Option<i64> {
    with_entry(session_id, |entry| {
        entry.rendered_cursor.load(Ordering::Acquire)
    })
}

/// 读某会话最近一帧的回滚长度；会话未登记时返回 `None`，首帧未发布时返回
/// [`super::RENDERED_SCROLLBACK_NONE`]。
pub(super) fn rendered_scrollback(session_id: u64) -> Option<i32> {
    with_entry(session_id, |entry| {
        entry.rendered_scrollback.load(Ordering::Acquire)
    })
}

/// 读某会话最近一帧的 VT 视口顶部绝对行号；会话未登记时返回 `None`，
/// 首帧未发布时返回 [`super::RENDERED_SCROLLBACK_NONE`]。
pub(super) fn rendered_viewport_row(session_id: u64) -> Option<i32> {
    with_entry(session_id, |entry| {
        entry.rendered_viewport_row.load(Ordering::Acquire)
    })
}

/// 读某会话已呈现的新数据帧计数；会话未登记时返回 `None`。计数只在呈现完成后写入，
/// 故读方等到它变化即「内容确已上屏」，而非仅「已被渲染线程取走」。
pub(super) fn presented_frame_seq(session_id: u64) -> Option<u64> {
    with_entry(session_id, |entry| {
        entry.presented_frame_seq.load(Ordering::Acquire)
    })
}
