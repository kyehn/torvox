//! mode 2033 可见性报告与 mode 5522 粘贴事件：本层接管的协议面。
//!
//! 上游对 2033 恒答「可能可见」（绑定无可见性 setter），单参数形式
//! 由输入过滤器接管；5522 的 DECRQM 应答此前与粘贴行为不一致
//! （应答可设置、粘贴从不发事件），粘贴改走 VT 线程上游 paste。

use super::*;

fn responses(terminal_under_test: &mut GhosttyTerminal) -> String {
    terminal_under_test.flush();
    String::from_utf8_lossy(&terminal_under_test.drain_pty_write_responses().concat()).into_owned()
}

/// DECSET 2033 立即报告当前可见性；切走/切回各报一次；停用后不再报。
#[test]
fn visibility_reports_follow_session_visibility() {
    let mut terminal_under_test = terminal();
    terminal_under_test.vt_write(b"\x1b[?2033h");
    assert!(
        responses(&mut terminal_under_test).contains("\x1b[?999;1n"),
        "启用时立即报告可能可见"
    );

    terminal_under_test.set_visible(false);
    assert!(
        responses(&mut terminal_under_test).contains("\x1b[?999;2n"),
        "确知不可见时报告 2"
    );

    terminal_under_test.set_visible(true);
    assert!(
        responses(&mut terminal_under_test).contains("\x1b[?999;1n"),
        "恢复可见时报告 1"
    );

    terminal_under_test.vt_write(b"\x1b[?2033l");
    let _ = responses(&mut terminal_under_test);
    terminal_under_test.set_visible(false);
    assert!(
        !responses(&mut terminal_under_test).contains("999;"),
        "停用后变化不再报告"
    );
}

/// DECRQM 与单次查询如实应答启用态与当前可见性。
#[test]
fn visibility_decrqm_and_query_answer_truthfully() {
    let mut terminal_under_test = terminal();
    terminal_under_test.vt_write(b"\x1b[?2033$p");
    assert!(
        responses(&mut terminal_under_test).contains("\x1b[?2033;2$y"),
        "未启用应答 2"
    );
    terminal_under_test.vt_write(b"\x1b[?2033h\x1b[?2033$p");
    let reply = responses(&mut terminal_under_test);
    assert!(reply.contains("\x1b[?2033;1$y"), "已启用应答 1: {reply:?}");

    terminal_under_test.set_visible(false);
    let _ = responses(&mut terminal_under_test);
    terminal_under_test.vt_write(b"\x1b[?998n");
    assert!(
        responses(&mut terminal_under_test).contains("\x1b[?999;2n"),
        "单次查询报当前不可见"
    );
}

/// mode 5522 启用时粘贴发 paste event（不直发文本）；快照同步可见。
#[test]
fn paste_events_replace_text_when_mode_5522_enabled() {
    let mut terminal_under_test = terminal();
    assert!(!terminal_under_test.paste_events_enabled());
    terminal_under_test.vt_write(b"\x1b[?5522h");
    terminal_under_test.flush();
    assert!(
        terminal_under_test.paste_events_enabled(),
        "输入快照须反映 5522 启用"
    );

    assert!(terminal_under_test.paste_clipboard_event(b"secret text".to_vec()));
    let reply = responses(&mut terminal_under_test);
    assert!(
        reply.contains("]5522;type=read"),
        "应发 paste event: {reply:?}"
    );
    assert!(
        !reply.contains("secret text"),
        "paste event 不得直发剪贴板文本: {reply:?}"
    );
}

/// mode 5522 未启用时 VT 粘贴按文本走（2004 关时原样）。
#[test]
fn paste_without_mode_5522_sends_text() {
    let mut terminal_under_test = terminal();
    assert!(terminal_under_test.paste_clipboard_event(b"hello".to_vec()));
    let reply = responses(&mut terminal_under_test);
    assert!(reply.contains("hello"), "文本粘贴原样送达: {reply:?}");
    assert!(
        !reply.contains("5522"),
        "未启用不得发 paste event: {reply:?}"
    );
}
