use super::super::*;

/// 子进程未启用 1004 时不得发出任何焦点字节。
///
/// 契约写在 `focus_event_bytes` 上：序列必须**直写**子 PTY（送入 VT 引擎只会把
/// `CSI I` 当成 CHT 把光标移到下一个制表位），且只在子进程自己开 1004 时才发。
/// 此前该函数**没有任何断言**（只调用不检查），这正是它在无人察觉的情况下被改坏
/// 的原因。
///
/// 启用路径用真实 VT 状态覆盖：先写入 DECSET 1004 并等待 FlushAck，再分别
/// 断言获焦与失焦的完整字节，不用固定睡眠代替状态同步。
#[test]
fn focus_event_stays_silent_until_the_child_enables_mode_1004() {
    let (mut session, handle) = crate::terminal::mock_pty::mock_session();

    assert_eq!(session.focus_event_bytes(true), None);
    assert_eq!(session.focus_event_bytes(false), None);
    assert!(
        handle.written().is_empty(),
        "1004 未启用时不得发出任何字节，收到 {:?}",
        String::from_utf8_lossy(&handle.written())
    );
}

/// 1004 已确认写入终端后，获焦与失焦都必须产生完整序列。
///
/// `flush_with_timeout` 等到 VT 线程处理完模式变更，避免用固定睡眠猜测状态；
/// 两条断言直接观察焦点查询的返回值，不再把「已启用」留成覆盖缺口。
#[test]
fn focus_event_reports_gained_and_lost_after_mode_1004_is_flushed() {
    let (mut session, _handle) = crate::terminal::mock_pty::mock_session();
    session.terminal_mut().vt_write(b"\x1b[?1004h");
    assert!(
        session
            .terminal()
            .flush_with_timeout(std::time::Duration::from_secs(1)),
        "VT 线程须确认处理 DECSET 1004"
    );

    assert_eq!(session.focus_event_bytes(true).as_ref(), Some(b"\x1b[I"));
    assert_eq!(session.focus_event_bytes(false).as_ref(), Some(b"\x1b[O"));
}

/// 焦点模式查询的窗口必须严格宽于 VT 线程的空闲 tick。
///
/// VT 线程处理命令批期间不排空查询（批尾才应答），故一次查询最坏要等一整批
/// 命令处理完。两值相等即赛跑：超时先到就被当成「子进程没开 1004」，这一次焦点
/// 上报静默丢失，vim 一类按 1004 切高亮的程序随即停在错误状态。
///
/// 行为用例只验证模式门禁与事件字节，不直接比较两个时长，故此处单独钉住这条不等式。
#[test]
fn focus_mode_query_window_outlives_the_vt_idle_tick() {
    let tick_ms = crate::terminal::ghostty_terminal::VT_IDLE_TICK_MS;
    assert!(
        Session::FOCUS_MODE_QUERY_TIMEOUT_MS > tick_ms,
        "查询窗口 {}ms 须严格大于 VT 空闲 tick {tick_ms}ms，否则焦点上报随机丢失",
        Session::FOCUS_MODE_QUERY_TIMEOUT_MS
    );
}
