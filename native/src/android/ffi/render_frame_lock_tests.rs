use std::sync::Arc;
use std::time::Duration;

use super::{RenderWake, SessionEntry};

/// 取帧共享件的取得必须释放注册表锁：取得之后（生产代码此刻起去等会话锁），
/// 注册表写锁仍须能取得。
///
/// 旧实现把「取会话句柄 + 等会话锁」整段放在注册表读锁内：渲染线程等会话锁
/// 期间，销毁/切换/新建会话（都要注册表写锁）会被一起堵住。
#[test]
fn frame_handles_release_the_registry_lock_before_waiting_for_the_session() {
    const SESSION_ID: u64 = 0x7A3E_0001;
    const LOCK_BUDGET: Duration = Duration::from_millis(500);

    let (session, _handle) = crate::terminal::mock_pty::mock_arc_session();
    super::registry::with_registry_mut(|registry| {
        registry.insert(
            SESSION_ID,
            SessionEntry::new(Arc::clone(&session), Arc::new(RenderWake::default())),
        );
    });

    let handles = super::registry::frame_handles(SESSION_ID).expect("会话已登记");
    assert!(
        super::registry::try_write_registry(LOCK_BUDGET),
        "取帧共享件后必须已释放注册表读锁：等会话锁期间不得堵住会话的创建/销毁/切换"
    );
    // 共享件与注册表项同源：帧路径发布的载体就是读方读的那一份。
    assert!(Arc::ptr_eq(&handles.session, &session));

    super::registry::with_registry_mut(|registry| {
        registry.remove(&SESSION_ID);
    });
}

/// 探针本身须有判别力：注册表读锁在手时写锁取不到。
///
/// 否则上一条断言恒真（写锁总能取到），即便取帧路径仍持着读锁也测不出来。
#[test]
fn the_registry_write_probe_fails_while_a_read_lock_is_held() {
    const SESSION_ID: u64 = 0x7A3E_0002;

    let (session, _handle) = crate::terminal::mock_pty::mock_arc_session();
    super::registry::with_registry_mut(|registry| {
        registry.insert(
            SESSION_ID,
            SessionEntry::new(Arc::clone(&session), Arc::new(RenderWake::default())),
        );
    });

    // `with_entry` 的闭包在注册表读锁内执行：在闭包里探测写锁必须失败。
    let acquired = super::registry::with_entry(SESSION_ID, |_| {
        super::registry::try_write_registry(Duration::from_millis(50))
    });
    assert!(
        !acquired.expect("会话已登记"),
        "读锁在手时写锁不得取到：探针无判别力"
    );

    super::registry::with_registry_mut(|registry| {
        registry.remove(&SESSION_ID);
    });
}
