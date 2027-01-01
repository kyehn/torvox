//! OSC 7 pwd 查询：会话标题回退的数据来源。
//!
//! 断言对象是本仓回调缓存接线：标题缓存一次取回 title（OSC 0/2）与 pwd（OSC 7 原文）
//! 两项且互不覆盖。URI 解析、home 折叠与回退优先级在 JNI 层测试（`session_ops`）。

use super::*;

/// OSC 0/2 标题与 OSC 7 pwd 必须在同一次缓存读取中分别取回。
///
/// 判别力：若缓存只存 title，pwd 缺失不可见，标题回退将无从实现；若 pwd 覆盖
/// title，则设置了 OSC 7 的 shell（多数发行版默认）会把用户的窗口标题顶掉。
#[test]
fn title_query_returns_title_and_pwd_independently() {
    let mut terminal_under_test = small_terminal();
    terminal_under_test.vt_write(b"\x1b]2;my title\x07\x1b]7;file:///home/user/docs\x07");
    terminal_under_test.flush();
    let (title, pwd) = GhosttyTerminal::title_and_pwd_on(&terminal_under_test.title_pwd_cache());
    assert_eq!(title, "my title", "OSC 0/2 标题不得被 OSC 7 覆盖");
    assert_eq!(
        pwd, "file:///home/user/docs",
        "OSC 7 原文必须随同次读取返回"
    );
}

/// 只设 OSC 7 时标题为空、pwd 有值：调用方据此判定回退，不把 pwd 冒充标题。
#[test]
fn pwd_only_query_keeps_title_empty() {
    let mut terminal_under_test = small_terminal();
    terminal_under_test.vt_write(b"\x1b]7;file:///tmp\x07");
    terminal_under_test.flush();
    let (title, pwd) = GhosttyTerminal::title_and_pwd_on(&terminal_under_test.title_pwd_cache());
    assert_eq!(title, "", "未设 OSC 0/2 时标题必须保持为空");
    assert_eq!(pwd, "file:///tmp");
}

/// RIS 与宿主重置都必须清标题/pwd 缓存：RIS 时上游不发
/// TitleChanged/PwdChanged，宿主重置不触发 OnReset——两条路径漏清
/// 都会让宿主继续显示重置前的标题。
#[test]
fn reset_clears_title_and_pwd_cache() {
    let mut terminal_under_test = small_terminal();
    terminal_under_test.vt_write(b"\x1b]2;before\x07\x1b]7;file:///tmp\x07");
    terminal_under_test.flush();
    assert_eq!(terminal_under_test.title(), "before");

    // 程序发 RIS（ESC c）。
    terminal_under_test.vt_write(b"\x1bc");
    terminal_under_test.flush();
    let (title, pwd) = GhosttyTerminal::title_and_pwd_on(&terminal_under_test.title_pwd_cache());
    assert_eq!((title.as_str(), pwd.as_str()), ("", ""), "RIS 必须清缓存");

    terminal_under_test.vt_write(b"\x1b]2;again\x07\x1b]7;file:///var\x07");
    terminal_under_test.flush();
    assert_eq!(terminal_under_test.title(), "again");

    // 宿主重置（Command::Reset）。
    terminal_under_test.reset();
    terminal_under_test.flush();
    let (title, pwd) = GhosttyTerminal::title_and_pwd_on(&terminal_under_test.title_pwd_cache());
    assert_eq!(
        (title.as_str(), pwd.as_str()),
        ("", ""),
        "宿主重置必须清缓存"
    );
}
