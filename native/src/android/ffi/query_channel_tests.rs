use std::sync::Arc;

use super::{RenderWake, SessionEntry};

/// 取查询通道不得等会话锁：查询走 UI 线程（标题刷新与击键同级、搜索逐键），
/// 会话锁会被 PTY 收割与 VT 解析按住数十毫秒。
///
/// 回归钉的方式：**占住会话锁**，再走导出所用的取通道路径——取锁的实现会在此
/// 阻塞到锁被释放，而无锁实现立即返回。查询放在独立线程里并带超时：取锁的
/// 实现会让本用例以超时失败，而不是挂起整个测试进程。
#[test]
fn query_channel_lookup_does_not_take_the_session_lock() {
    use std::sync::mpsc;
    use std::time::Duration;

    const SESSION_ID: u64 = 0x9E00_0001;
    const LOOKUP_BUDGET: Duration = Duration::from_secs(2);

    let (session, _handle) = crate::terminal::mock_pty::mock_arc_session();
    // 终端那条通道先取好：会话锁不可重入，占住之后不能再取。
    let terminal_channel = session.lock().terminal().query_channel();
    super::registry::with_registry_mut(|registry| {
        registry.insert(
            SESSION_ID,
            SessionEntry::new(Arc::clone(&session), Arc::new(RenderWake::default())),
        );
    });

    // 占住会话锁：此后任何 `session.lock()` 都会阻塞到本 guard 被丢弃。
    let guard = session.lock();
    assert!(session.try_lock().is_none(), "前置条件：会话锁须已被占住");

    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(super::query::session_query_channel(SESSION_ID));
    });
    let channel = receiver
        .recv_timeout(LOOKUP_BUDGET)
        .expect("取查询通道不得等待会话锁")
        .expect("会话已登记");

    // 注册表持的必须是终端那一条通道：换了通道，查询会永远等不到应答。
    assert!(
        channel.same_channel(&terminal_channel),
        "注册表持有的查询通道必须与终端同通道"
    );

    drop(guard);
    super::registry::with_registry_mut(|registry| {
        registry.remove(&SESSION_ID);
    });
}
