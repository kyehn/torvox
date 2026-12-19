//! OSC 7 pwd 查询：会话标题回退的数据来源。
//!
//! 断言对象是本仓查询接线：标题查询一次取回 title（OSC 0/2）与 pwd（OSC 7 原文）
//! 两项且互不覆盖。URI 解析、home 折叠与回退优先级在 JNI 层测试（`session_ops`）。

use super::*;

/// OSC 0/2 标题与 OSC 7 pwd 必须在同一次查询中分别取回。
///
/// 判别力：若查询只返回 title，pwd 缺失不可见，标题回退将无从实现；若 pwd 覆盖
/// title，则设置了 OSC 7 的 shell（多数发行版默认）会把用户的窗口标题顶掉。
#[test]
fn title_query_returns_title_and_pwd_independently() {
    let mut terminal_under_test = small_terminal();
    terminal_under_test.vt_write(b"\x1b]2;my title\x07\x1b]7;file:///home/user/docs\x07");
    terminal_under_test.flush();
    let (title, pwd) = GhosttyTerminal::title_and_pwd_on(&terminal_under_test.query_channel());
    assert_eq!(title, "my title", "OSC 0/2 标题不得被 OSC 7 覆盖");
    assert_eq!(
        pwd, "file:///home/user/docs",
        "OSC 7 原文必须随同次查询返回"
    );
}

/// 只设 OSC 7 时标题为空、pwd 有值：调用方据此判定回退，不把 pwd 冒充标题。
#[test]
fn pwd_only_query_keeps_title_empty() {
    let mut terminal_under_test = small_terminal();
    terminal_under_test.vt_write(b"\x1b]7;file:///tmp\x07");
    terminal_under_test.flush();
    let (title, pwd) = GhosttyTerminal::title_and_pwd_on(&terminal_under_test.query_channel());
    assert_eq!(title, "", "未设 OSC 0/2 时标题必须保持为空");
    assert_eq!(pwd, "file:///tmp");
}
