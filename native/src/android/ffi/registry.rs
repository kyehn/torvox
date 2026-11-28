//! 会话注册表的唯一入口。
//!
//! 注册表读锁挡住写锁，而写锁由会话销毁/切换持有；读锁内若抛出 JNI 异常，JVM 的
//! GC safepoint 会等待所有 Java 线程到达安全点，而 JNI 调用线程正卡在自己的 Rust
//! 锁上，等不到安全点就放不出锁——整台终端冻在 safepoint 上。故注册表锁只在本模块
//! 内取得：本模块只提供不抛错的访问器，可能抛错的工作一律在调用点、锁外完成。
//!
//! 锁顺序：`SESSION_REGISTRY` → `Session` → `exit_code`（见 `ffi` 模块文档）。

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, LazyLock};

use parking_lot::RwLock;

use super::{Mutex, RenderWake, Session, SessionEntry};

/// 会话注册表：id → 会话条目。读远多于写，故用读写锁。
static SESSION_REGISTRY: LazyLock<RwLock<HashMap<u64, SessionEntry>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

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
    with_entry(session_id, |entry| Arc::clone(&entry.session))
}

/// 取渲染唤醒器；会话已销毁时返回 `None`。
pub(super) fn render_wake(session_id: u64) -> Option<Arc<RenderWake>> {
    with_entry(session_id, |entry| Arc::clone(&entry.render_wake))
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
        .map(|(id, entry)| (*id, Arc::clone(&entry.session)))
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
