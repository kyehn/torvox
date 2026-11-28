use std::sync::Arc;

use super::{RenderWake, SessionEntry};

/// 网格尺寸查询走 UI 线程：取会话锁会把它按在 PTY 收割与 VT 解析上，并把
/// 注册表读锁一并按住数十毫秒（销毁/切换会话都要写锁）。
///
/// 回归钉的方式：**占住会话锁**，再走导出所用的读取路径——取锁的实现会在此
/// 阻塞到锁被释放，而无锁实现立即返回。查询放在独立线程里并带超时：取锁的
/// 实现会让本用例以超时失败，而不是挂起整个测试进程。
#[test]
fn grid_size_query_does_not_take_the_session_lock() {
    use std::sync::mpsc;
    use std::time::Duration;

    const SESSION_ID: u64 = 0x6D15_5A11_C0DE;
    const QUERY_BUDGET: Duration = Duration::from_secs(2);

    let (session, _handle) = crate::terminal::mock_pty::mock_arc_session();
    let entry = SessionEntry::new(Arc::clone(&session), Arc::new(RenderWake::default()));
    super::registry::with_registry_mut(|registry| {
        registry.insert(SESSION_ID, entry);
    });

    // 占住会话锁：此后任何 `session.lock()` 都会阻塞到本 guard 被丢弃。
    let guard = session.lock();
    assert!(session.try_lock().is_none(), "前置条件：会话锁须已被占住");

    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(super::state::grid_rows_cols_packed(SESSION_ID));
    });
    let packed = receiver
        .recv_timeout(QUERY_BUDGET)
        .expect("网格尺寸查询不得等待会话锁");
    assert_eq!(packed, (24i64 << 32) | 80, "网格尺寸必须取自会话缓存");

    drop(guard);
    super::registry::with_registry_mut(|registry| {
        registry.remove(&SESSION_ID);
    });
}

/// 注册表项持有的必须是会话那一份原子量：另建副本会在 resize 后与会话缓存
/// 分叉，查询就会一直报旧网格。
#[test]
fn grid_size_query_reads_the_session_cache_itself() {
    const SESSION_ID: u64 = 0x6D15_5A11_C0DF;

    let (session, _handle) = crate::terminal::mock_pty::mock_arc_session();
    let entry = SessionEntry::new(Arc::clone(&session), Arc::new(RenderWake::default()));
    assert!(
        Arc::ptr_eq(&entry.grid_size_packed, &session.lock().grid_size_mirror()),
        "注册表项必须持有会话那一份网格尺寸原子量"
    );

    let (rows, cols) = session.lock().grid_size();
    super::registry::with_registry_mut(|registry| {
        registry.insert(SESSION_ID, entry);
    });
    let packed = super::state::grid_rows_cols_packed(SESSION_ID);
    assert_eq!(
        packed,
        (i64::from(rows) << 32) | i64::from(cols),
        "查询值必须与会话缓存一致"
    );

    super::registry::with_registry_mut(|registry| {
        registry.remove(&SESSION_ID);
    });
}
