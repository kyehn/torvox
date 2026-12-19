//! OSC 133 语义提示：行号探测、语义区段扩选与 PromptDelta 跳转。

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

    // 两条提示都被新输出推出回滚容量后，查询不得返回陈旧行号。上游按 ~400KB 页
    // 整页修剪（20 列下首剪实测在 ~2400 行处），写入量必须跨过首剪点；分块入队
    // 避免命令通道满时被丢弃，排空一次即可让后续查询看到全部已处理字节。
    for _ in 0..8 {
        terminal_under_test.vt_write((0..400).map(|_| "x\r\n").collect::<String>().as_bytes());
    }
    terminal_under_test.flush();
    let after_overflow = terminal_under_test.semantic_prompt_rows();
    assert!(
        after_overflow.is_empty(),
        "evicted prompt rows must not remain queryable: {:?} rows={} scrollback={}",
        after_overflow,
        terminal_under_test.semantic_prompt_rows().len(),
        terminal_under_test.scrollback_length()
    );

    terminal_under_test.vt_write(b"\x1b]133;A\x07fresh");
    terminal_under_test.flush();
    let prompts = terminal_under_test.semantic_prompt_rows();
    assert_eq!(prompts.len(), 1, "fresh prompt expected: {prompts:?}");
    assert_eq!(
        terminal_under_test.read_line_text(prompts[0]).as_deref(),
        Some("fresh")
    );
}

#[test]
fn expand_semantic_selection_covers_input_and_output_regions() {
    let mut terminal_under_test = GhosttyTerminal::new(10, 20, 100).expect("terminal");
    terminal_under_test.vt_write(SEMANTIC_TRANSCRIPT);
    terminal_under_test.flush();

    // 回滚/视口行号：$ echo hi 行=scrollback、cont 行=scrollback+1、
    // out1 行=scrollback+2、out2 行=scrollback+3、$ ls 行=scrollback+4。
    let top = terminal_under_test.scrollback_length();
    let input_bounds = terminal_under_test
        .expand_semantic_selection(top, 3)
        .expect("input cell should expand");
    assert_eq!(input_bounds, ((top, 0), (top + 1, 19)));
    let input_text = terminal_under_test.selection_text(input_bounds.0, input_bounds.1);
    assert!(input_text.contains("echo hi"), "input text: {input_text:?}");
    assert!(
        input_text.contains("cont"),
        "input continuation: {input_text:?}"
    );

    let output_bounds = terminal_under_test
        .expand_semantic_selection(top + 3, 0)
        .expect("output cell should expand");
    assert_eq!(output_bounds, ((top + 2, 0), (top + 3, 19)));
    let output_text = terminal_under_test.selection_text(output_bounds.0, output_bounds.1);
    assert!(output_text.contains("out1"), "output text: {output_text:?}");
    assert!(output_text.contains("out2"), "output text: {output_text:?}");

    // 提示符单元格本身不是可扩选区域。
    assert_eq!(
        terminal_under_test.expand_semantic_selection(top, 0),
        None,
        "prompt cell must not expand"
    );
}

#[test]
fn expand_semantic_selection_is_none_on_alternate_screen() {
    let mut terminal_under_test = GhosttyTerminal::new(5, 20, 100).expect("terminal");
    terminal_under_test.vt_write(SEMANTIC_TRANSCRIPT);
    terminal_under_test.vt_write(b"\x1b[?1049h\x1b]133;A\x07alt");
    terminal_under_test.flush();
    let row = terminal_under_test.scrollback_length();
    assert_eq!(terminal_under_test.expand_semantic_selection(row, 1), None);
}

#[test]
fn prompt_delta_scrolls_between_prompts_and_clamps() {
    let mut terminal_under_test = GhosttyTerminal::new(2, 80, 100).expect("terminal");
    terminal_under_test.vt_write(
        b"\x1b]133;P;k=i\x07p1\r\n\
          \x1b]133;B\x07cmd1\r\n\
          \x1b]133;C\x07out1\r\n\
          \x1b]133;P;k=i\x07p2\r\n\
          \x1b]133;B\x07cmd2\r\n\
          \x1b]133;C\x07out2\r\n\
          \x1b]133;P;k=i\x07p3\r\n\
          \x1b]133;B\x07cmd3\r\n\
          \x1b]133;C\x07out3\r\n\
          \x1b]133;P;k=i\x07p4",
    );
    terminal_under_test.flush();
    let _ = terminal_under_test.receive_cell_data();

    assert!(terminal_under_test.scroll_viewport(ViewportTarget::PromptDelta(-1)));
    terminal_under_test.flush();
    await_pushed_frame(&mut terminal_under_test, "prompt delta backward");
    assert!(terminal_under_test.read_visible_text().starts_with("p3"));

    assert!(terminal_under_test.scroll_viewport(ViewportTarget::PromptDelta(-100)));
    terminal_under_test.flush();
    await_pushed_frame(&mut terminal_under_test, "prompt delta clamp top");
    assert!(terminal_under_test.read_visible_text().starts_with("p1"));

    assert!(terminal_under_test.scroll_viewport(ViewportTarget::PromptDelta(1)));
    terminal_under_test.flush();
    await_pushed_frame(&mut terminal_under_test, "prompt delta forward");
    assert!(terminal_under_test.read_visible_text().starts_with("p2"));
}
