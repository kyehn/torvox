//! OSC 133 语义提示：行号探测与语义区段边界查询。

use super::*;

const SEMANTIC_TRANSCRIPT: &[u8] = b"\x1b]133;A\x07$ \x1b]133;B\x07echo hi\r\ncont\r\n\x1b]133;C\x07out1\r\nout2\r\n\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07file\r\n";

#[test]
fn semantic_prompt_rows_track_primary_screen_and_eviction() {
    let mut terminal_under_test = GhosttyTerminal::new(3, 20, 20).expect("terminal");
    terminal_under_test.vt_write(SEMANTIC_TRANSCRIPT);
    terminal_under_test.flush();

    let prompts = terminal_under_test.semantic_prompt_rows();
    assert_eq!(
        prompts.len(),
        2,
        "two primary prompts expected: {prompts:?}"
    );
    let texts: Vec<_> = prompts
        .iter()
        .map(|&row| terminal_under_test.read_line_text(row).unwrap_or_default())
        .collect();
    assert_eq!(
        texts,
        vec!["$ echo hi".to_string(), "$ ls".to_string()],
        "prompt rows carry the inline input written before B"
    );

    // 备用屏恒不记录语义提示。
    terminal_under_test.vt_write(b"\x1b[?1049h\x1b]133;A\x07alt");
    terminal_under_test.flush();
    assert!(
        terminal_under_test.semantic_prompt_rows().is_empty(),
        "alternate screen must not expose prompt rows"
    );
    terminal_under_test.vt_write(b"\x1b[?1049l");
    terminal_under_test.flush();
    assert_eq!(terminal_under_test.semantic_prompt_rows().len(), 2);

    // 一次性写入整段流，跨过上游按页修剪的阈值；随后必须确认排空完成，
    // 否则查询看到的只是处理到一半的中间状态（行号仍对应未回收的旧页）。
    // 80 列缩短每页行数、800 行足以淘汰旧页，比窄网格的数千行明显更快。
    let mut overflow_terminal = GhosttyTerminal::new(3, 80, 20).expect("terminal");
    overflow_terminal.vt_write(SEMANTIC_TRANSCRIPT);
    assert!(overflow_terminal.flush_with_timeout(std::time::Duration::from_secs(30)));
    assert_eq!(overflow_terminal.semantic_prompt_rows().len(), 2);
    let overflow: String = (0..800).map(|_| "x\r\n").collect();
    overflow_terminal.vt_write(overflow.as_bytes());
    assert!(
        overflow_terminal.flush_with_timeout(std::time::Duration::from_secs(30)),
        "overflow write must drain within the test deadline"
    );
    let after_overflow = overflow_terminal.semantic_prompt_rows();
    assert!(
        after_overflow.is_empty(),
        "evicted prompt rows must not remain queryable: {:?}",
        after_overflow
    );

    overflow_terminal.vt_write(b"\x1b]133;A\x07fresh");
    assert!(overflow_terminal.flush_with_timeout(std::time::Duration::from_secs(30)));
    let prompts = overflow_terminal.semantic_prompt_rows();
    assert_eq!(prompts.len(), 1, "fresh prompt expected: {prompts:?}");
    assert_eq!(
        overflow_terminal.read_line_text(prompts[0]).as_deref(),
        Some("fresh")
    );
}

#[test]
fn semantic_selection_bounds_covers_input_and_output_regions() {
    let mut terminal_under_test = GhosttyTerminal::new(10, 20, 100).expect("terminal");
    terminal_under_test.vt_write(SEMANTIC_TRANSCRIPT);
    terminal_under_test.flush();

    // 回滚/视口行号：$ echo hi 行=scrollback、cont 行=scrollback+1、
    // out1 行=scrollback+2、out2 行=scrollback+3、$ ls 行=scrollback+4。
    let top = terminal_under_test.scrollback_length();
    let input_bounds = terminal_under_test
        .semantic_selection_bounds(top, 3)
        .expect("input cell should expand");
    assert_eq!(input_bounds, ((top, 0), (top + 1, 19)));
    let input_text = terminal_under_test.selection_text(input_bounds.0, input_bounds.1);
    assert!(input_text.contains("echo hi"), "input text: {input_text:?}");
    assert!(
        input_text.contains("cont"),
        "input continuation: {input_text:?}"
    );

    let output_bounds = terminal_under_test
        .semantic_selection_bounds(top + 3, 0)
        .expect("output cell should expand");
    assert_eq!(
        output_bounds,
        ((top + 2, 0), (top + 3, 3)),
        "输出区走上游 select_output，边界裁到实际输出文本"
    );
    let output_text = terminal_under_test.selection_text(output_bounds.0, output_bounds.1);
    assert!(output_text.contains("out1"), "output text: {output_text:?}");
    assert!(output_text.contains("out2"), "output text: {output_text:?}");

    // 提示符单元格本身不是可扩选区域。
    assert_eq!(
        terminal_under_test.semantic_selection_bounds(top, 0),
        None,
        "prompt cell must not expand"
    );
}

#[test]
fn semantic_selection_bounds_is_none_without_any_marks() {
    let mut terminal_under_test = GhosttyTerminal::new(3, 20, 20).expect("terminal");
    terminal_under_test.vt_write(b"plain output\r\nmore output\r\n");
    terminal_under_test.flush();

    assert_eq!(
        terminal_under_test.semantic_selection_bounds(0, 1),
        None,
        "无标记时上游默认角色是 Output，不得据此扩选整个回滚区"
    );
}

#[test]
fn semantic_selection_bounds_is_none_on_alternate_screen() {
    let mut terminal_under_test = GhosttyTerminal::new(5, 20, 100).expect("terminal");
    terminal_under_test.vt_write(SEMANTIC_TRANSCRIPT);
    terminal_under_test.vt_write(b"\x1b[?1049h\x1b]133;A\x07alt");
    terminal_under_test.flush();
    let row = terminal_under_test.scrollback_length();
    assert_eq!(terminal_under_test.semantic_selection_bounds(row, 1), None);
}

/// `get-text` 的 `last_cmd_output`：用 OSC 133 标记界定最后一条命令的输出。
#[test]
fn last_command_output_uses_semantic_marks() {
    let mut terminal_under_test = GhosttyTerminal::new(10, 20, 100).expect("terminal");
    // 没有任何标记时无法界定输出区：明确为 None，而不是把整屏文本当成输出。
    assert_eq!(terminal_under_test.last_command_output(), None);

    terminal_under_test
        .vt_write(b"\x1b]133;A\x07$ \x1b]133;B\x07echo hi\r\n\x1b]133;C\x07out1\r\nout2\r\n");
    terminal_under_test.flush();
    // 命令仍在运行：输出在提示行之下。
    let running = terminal_under_test
        .last_command_output()
        .expect("running command output");
    assert!(
        running.contains("out1") && running.contains("out2"),
        "{running:?}"
    );

    // 新提示符出现：同一段输出改为落在提示行之上。
    terminal_under_test.vt_write(b"\x1b]133;A\x07$ ");
    terminal_under_test.flush();
    let finished = terminal_under_test
        .last_command_output()
        .expect("finished command output");
    assert!(
        finished.contains("out1") && finished.contains("out2"),
        "{finished:?}"
    );
    assert!(!finished.contains("$ "), "提示行不得混入输出: {finished:?}");

    // 备用屏没有语义标记。
    terminal_under_test.vt_write(b"\x1b[?1049h");
    terminal_under_test.flush();
    assert_eq!(terminal_under_test.last_command_output(), None);
}

#[test]
fn last_command_output_ignores_the_startup_banner() {
    let mut terminal_under_test = GhosttyTerminal::new(10, 20, 100).expect("terminal");
    terminal_under_test.vt_write(b"banner line\r\n\x1b]133;A\x07$ \x1b]133;B\x07");
    terminal_under_test.flush();

    assert_eq!(
        terminal_under_test.last_command_output(),
        None,
        "首个提示符之上是启动 banner，不是任何命令的输出"
    );
}

#[test]
fn last_command_output_is_empty_while_a_command_runs_without_output() {
    let mut terminal_under_test = GhosttyTerminal::new(10, 20, 100).expect("terminal");
    terminal_under_test.vt_write(
        b"\x1b]133;A\x07$ \x1b]133;B\x07echo first\r\n\x1b]133;C\x07FIRST_OUT\r\n\
          \x1b]133;A\x07$ \x1b]133;B\x07sleep 1\r\n\x1b]133;C\x07",
    );
    terminal_under_test.flush();

    assert_eq!(
        terminal_under_test.last_command_output().as_deref(),
        Some(""),
        "运行中且尚无输出时不得返回上一条命令的输出"
    );
}

#[test]
fn an_empty_command_output_does_not_fall_back_to_the_previous_command() {
    let mut terminal_under_test = GhosttyTerminal::new(10, 20, 100).expect("terminal");
    terminal_under_test.vt_write(
        b"\x1b]133;A\x07$ \x1b]133;B\x07echo first\r\n\x1b]133;C\x07FIRST_OUT\r\n\
          \x1b]133;A\x07$ \x1b]133;B\x07true\r\n\x1b]133;C\x07\x1b]133;A\x07$ \x1b]133;B\x07",
    );
    terminal_under_test.flush();

    assert_eq!(
        terminal_under_test.last_command_output().as_deref(),
        Some(""),
        "空输出仍然是最后一条命令的答案，不得回退到 FIRST_OUT"
    );
}

#[test]
fn a_multiline_input_continuation_is_not_mixed_into_output() {
    let mut terminal_under_test = GhosttyTerminal::new(10, 20, 100).expect("terminal");
    terminal_under_test.vt_write(
        b"\x1b]133;A\x07$ \x1b]133;B\x07echo \\\r\n  CONT_MARK\r\n\x1b]133;C\x07DONE_MARK\r\n\
          \x1b]133;A\x07$ \x1b]133;B\x07",
    );
    terminal_under_test.flush();

    let output = terminal_under_test.last_command_output().expect("output");
    assert!(output.contains("DONE_MARK"), "{output:?}");
    assert!(
        !output.contains("CONT_MARK"),
        "续行属于输入区，不得混入输出: {output:?}"
    );
}

/// 语义缓存：同代数重复查询结果一致，新输出推进代数后缓存失效、结果更新。
#[test]
fn semantic_cache_repeats_within_generation_and_invalidates_on_write() {
    let mut terminal_under_test = GhosttyTerminal::new(10, 20, 100).expect("terminal");
    terminal_under_test.vt_write(SEMANTIC_TRANSCRIPT);
    terminal_under_test.flush();

    let top = terminal_under_test.scrollback_length();
    let first_bounds = terminal_under_test.semantic_selection_bounds(top, 3);
    let first_rows = terminal_under_test.semantic_prompt_rows();
    // 无新输出时重复查询（长按菜单反复问同一落点）必须恒定。
    for _ in 0..3 {
        assert_eq!(
            terminal_under_test.semantic_selection_bounds(top, 3),
            first_bounds
        );
        assert_eq!(terminal_under_test.semantic_prompt_rows(), first_rows);
    }

    // 新一轮提示+输入写入后，旧缓存不得遮住新行。
    terminal_under_test.vt_write(b"\x1b]133;A\x07$ \x1b]133;B\x07pwd\r\n\x1b]133;C\x07/home\r\n");
    terminal_under_test.flush();
    let rows = terminal_under_test.semantic_prompt_rows();
    assert_eq!(rows.len(), first_rows.len() + 1, "新提示行须可见: {rows:?}");
    let last = *rows.last().expect("prompt row");
    assert_eq!(
        terminal_under_test.read_line_text(last).as_deref(),
        Some("$ pwd")
    );
    assert!(
        terminal_under_test
            .semantic_selection_bounds(last, 3)
            .is_some(),
        "新输入区须可扩选"
    );
}
