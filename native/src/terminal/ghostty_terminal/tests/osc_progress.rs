//! OSC 9;4 进度上报：程序请求显示/清除进度时的宿主通道与状态映射。

use super::*;
use crate::terminal::ghostty_terminal::{ProgressState, ProgressUpdate};

/// 一次写入所有状态码并断言最近一次上报；上游按状态码映射到宿主状态。
#[test]
fn osc9_4_progress_states_reach_host() {
    let mut terminal_under_test = terminal();
    for (bytes, expected, context) in [
        (
            b"\x1b]9;4;1;42\x07".as_slice(),
            ProgressUpdate {
                state: ProgressState::Set,
                progress: Some(42),
            },
            "set 保留百分比",
        ),
        (
            b"\x1b]9;4;2;7\x07".as_slice(),
            ProgressUpdate {
                state: ProgressState::Error,
                progress: Some(7),
            },
            "error 保留上游解析的百分比",
        ),
        (
            b"\x1b]9;4;3;9\x07".as_slice(),
            ProgressUpdate {
                state: ProgressState::Indeterminate,
                progress: None,
            },
            "indeterminate 不带百分比",
        ),
        (
            b"\x1b]9;4;4;100\x07".as_slice(),
            ProgressUpdate {
                state: ProgressState::Pause,
                progress: Some(100),
            },
            "pause 保留百分比",
        ),
        (
            b"\x1b]9;4;0;50\x07".as_slice(),
            ProgressUpdate {
                state: ProgressState::Remove,
                progress: None,
            },
            "remove 不带百分比",
        ),
    ] {
        terminal_under_test.vt_write(bytes);
        terminal_under_test.flush();
        assert_eq!(
            terminal_under_test.poll_progress_event(),
            Some(expected),
            "OSC 9;4 {context}"
        );
    }
}

/// 上游语义：set 缺省百分比为 0、越界钳制到 100；只有最新值会被宿主取走。
#[test]
fn osc9_4_progress_clamps_and_keeps_latest() {
    let mut terminal_under_test = terminal();
    terminal_under_test.vt_write(b"\x1b]9;4;1\x07");
    terminal_under_test.flush();
    assert_eq!(
        terminal_under_test.poll_progress_event(),
        Some(ProgressUpdate {
            state: ProgressState::Set,
            progress: Some(0),
        }),
        "set 缺省百分比为 0"
    );
    terminal_under_test.vt_write(b"\x1b]9;4;1;900\x07");
    terminal_under_test.flush();
    assert_eq!(
        terminal_under_test.poll_progress_event(),
        Some(ProgressUpdate {
            state: ProgressState::Set,
            progress: Some(100),
        }),
        "越界百分比由上游钳制到 100"
    );
}

/// 无关 OSC 与重复取走不得产生进度事件；reset 必须显式上报 Remove。
#[test]
fn unrelated_osc_produces_no_progress_and_reset_clears() {
    let mut terminal_under_test = terminal();
    terminal_under_test.vt_write(b"\x1b]0;title\x07");
    terminal_under_test.flush();
    assert_eq!(terminal_under_test.poll_progress_event(), None);
    terminal_under_test.vt_write(b"\x1b]9;4;1;10\x07");
    terminal_under_test.flush();
    assert!(terminal_under_test.poll_progress_event().is_some());
    assert_eq!(terminal_under_test.poll_progress_event(), None);
    terminal_under_test.clear_progress();
    assert_eq!(
        terminal_under_test.poll_progress_event(),
        Some(ProgressUpdate {
            state: ProgressState::Remove,
            progress: None,
        })
    );
}

/// OSC 7501：记录维护、prompt 失效与 RIS 清除经宿主快照可见。
#[test]
fn osc7501_snapshot_prompt_expiry_and_ris_clear() {
    let mut terminal_under_test = terminal();
    // libghostty-vt 7501 线格式：冒号分隔 key=value，msg/title 为 base64。
    terminal_under_test.vt_write(
        b"\x1b]7501;state=working:id=build:app=make:progress=42:title=QnVpbGRpbmc=\x07\
          \x1b]7501;state=blocked:id=build/test:kind=question:msg=Q29udGludWU/\x07\
          \x1b]7501;state=done:id=lint\x07",
    );
    terminal_under_test.flush();
    let snapshot = terminal_under_test
        .take_program_status_snapshot()
        .expect("7501 快照");
    assert_eq!(snapshot.len(), 3);
    assert_eq!(snapshot[0].state, "working");
    assert_eq!(snapshot[0].progress, Some(42));
    assert_eq!(snapshot[1].kind, Some("question"));
    assert_eq!(
        snapshot[1].app.as_deref(),
        Some("make"),
        "子记录继承祖先 app"
    );
    assert!(terminal_under_test.take_program_status_snapshot().is_none());

    // 新 primary prompt 使 working/blocked 失效，done 保留。
    terminal_under_test.vt_write(b"\x1b]133;A\x07$ ");
    terminal_under_test.flush();
    let snapshot = terminal_under_test
        .take_program_status_snapshot()
        .expect("prompt 后快照");
    assert_eq!(snapshot.len(), 1);
    assert_eq!(snapshot[0].state, "done");

    // RIS 清全部，产生空快照。
    terminal_under_test.vt_write(b"\x1bc");
    terminal_under_test.flush();
    let snapshot = terminal_under_test
        .take_program_status_snapshot()
        .expect("RIS 空快照");
    assert!(snapshot.is_empty());
}

/// OSC 7501 支持查询经 PTY 回复。
#[test]
fn osc7501_support_query_replies() {
    let mut terminal_under_test = terminal();
    terminal_under_test.vt_write(b"\x1b]7501;?\x07");
    terminal_under_test.flush();
    let responses = terminal_under_test.drain_pty_write_responses();
    let joined: Vec<u8> = responses.concat();
    assert!(
        joined.windows(4).any(|window| window == b"7501"),
        "支持查询须有 PTY 回复: {joined:?}"
    );
}
