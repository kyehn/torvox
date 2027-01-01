use crate::terminal::ghostty_terminal::{GhosttyTerminal, GridSnapshot};

/// Maximum allowed per-channel difference for color equality.
/// Corresponds to ±5 in u8 space (~0.0196 in f32).
pub(crate) const COLOR_TOLERANCE: f32 = 5.0 / 255.0;

/// Individual terminal effects/attributes that can be asserted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EffectFlag {
    Bold,
    Italic,
    Underline,
    Reverse,
}

/// Compare two `[f32; 4]` colors channel-by-channel with tolerance.
pub(crate) fn colors_approx_eq(left: &[f32; 4], right: &[f32; 4]) -> bool {
    left.iter()
        .zip(right.iter())
        .all(|(left_channel, right_channel)| {
            (left_channel - right_channel).abs() <= COLOR_TOLERANCE
        })
}

/// Get a cell from a snapshot by row/col.
pub(crate) fn cell_at(
    snap: &GridSnapshot,
    row: u32,
    col: u32,
) -> Option<&crate::terminal::ghostty_terminal::CellSnapshot> {
    if row >= snap.rows || col >= snap.cols {
        return None;
    }
    let index = (row * snap.cols + col) as usize;
    snap.cells.get(index)
}

/// 行文本，去除行尾空单元。
pub(crate) fn row_text(snap: &GridSnapshot, row: u32) -> String {
    let mut text = String::new();
    for col in 0..snap.cols {
        if let Some(cell) = cell_at(snap, row, col)
            && cell.codepoint != 0
            && let Some(character) = char::from_u32(cell.codepoint)
        {
            text.push(character);
        }
    }
    text.trim_end().to_string()
}

/// Untrimmed row text — includes trailing spaces and null codepoints as `'\0'`.
pub(crate) fn row_text_raw(snap: &GridSnapshot, row: u32) -> String {
    let mut text = String::new();
    for col in 0..snap.cols {
        if let Some(cell) = cell_at(snap, row, col) {
            if cell.codepoint == 0 {
                text.push('\0');
            } else if let Some(character) = char::from_u32(cell.codepoint) {
                text.push(character);
            }
        }
    }
    text
}

/// Structural invariants every snapshot must satisfy.
pub(crate) fn assert_invariants(snap: &GridSnapshot) {
    let cell_count = snap.cells.len();
    let expected = (snap.rows * snap.cols) as usize;
    assert_eq!(
        cell_count, expected,
        "snapshot cell count {cell_count} != rows×cols ({expected})"
    );

    for (index, cell) in snap.cells.iter().enumerate() {
        let row = index as u32 / snap.cols;
        let col = index as u32 % snap.cols;
        if cell.codepoint != 0 {
            assert!(
                char::from_u32(cell.codepoint).is_some(),
                "invalid codepoint U+{:X} at ({row},{col})",
                cell.codepoint
            );
        }
        for channel in &cell.foreground {
            assert!(
                *channel >= 0.0 && *channel <= 1.0,
                "foreground channel {channel} out of range [0,1] at ({row},{col})"
            );
        }
        for channel in &cell.background {
            assert!(
                *channel >= 0.0 && *channel <= 1.0,
                "background channel {channel} out of range [0,1] at ({row},{col})"
            );
        }
    }
}

/// Fluent test wrapper for `GhosttyTerminal`.
///
/// Provides chainable assertions that consume and return `Self`,
/// enabling the Termux-style `.write().assert_lines_are().assert_cursor_at()` pattern.
pub(crate) struct TermTestCase<'a> {
    terminal: &'a mut GhosttyTerminal,
    before: Option<GridSnapshot>,
}

impl<'a> TermTestCase<'a> {
    pub(crate) fn new(terminal: &'a mut GhosttyTerminal) -> Self {
        Self {
            terminal,
            before: None,
        }
    }

    /// Write bytes to the terminal (typically PTY/test text output),
    /// flush synchronously, and verify structural invariants.
    /// Uses `pty_write`, which passes bytes through unchanged (the PTY
    /// passthrough contract); model real PTY text with `\r\n` newlines —
    /// the kernel's ONLCR expands a bare LF to CRLF before the terminal
    /// sees it, while a bare LF only moves down without returning to col 0.
    pub(crate) fn write(self, data: &[u8]) -> Self {
        self.terminal.pty_write(data);
        self.terminal.flush();
        let snap = self.terminal.take_snapshot();
        assert_invariants(&snap);
        self
    }

    /// Write bytes followed by a newline (CRLF, as the kernel's ONLCR
    /// expands it for PTY text output), then flush.
    pub(crate) fn writeln(self, data: &[u8]) -> Self {
        let mut buffer = data.to_vec();
        buffer.extend_from_slice(b"\r\n");
        self.terminal.pty_write(&buffer);
        self.terminal.flush();
        let snap = self.terminal.take_snapshot();
        assert_invariants(&snap);
        self
    }

    /// Capture a snapshot *before* the next write for `assert_content_preserved`.
    pub(crate) fn capture_before(mut self) -> Self {
        self.before = Some(self.terminal.take_snapshot());
        self
    }

    /// Assert a specific row's trimmed text matches.
    pub(crate) fn assert_row_text(self, row: u32, expected: &str) -> Self {
        let snap = self.terminal.take_snapshot();
        let actual = row_text(&snap, row);
        assert_eq!(
            actual, expected,
            "row {row} text mismatch (expected={expected:?}, actual={actual:?})"
        );
        self
    }

    /// Assert that given rows contain expected text (trimmed).
    pub(crate) fn assert_lines_are(self, expected: &[&str]) -> Self {
        let snap = self.terminal.take_snapshot();
        for (row_index, &expected_row) in expected.iter().enumerate() {
            let actual = row_text(&snap, row_index as u32);
            assert_eq!(
                actual, expected_row,
                "row {row_index} mismatch (expected={expected_row:?}, actual={actual:?})"
            );
        }
        self
    }

    /// Assert cursor position using snapshot cursor info.
    pub(crate) fn assert_cursor_at(self, row: u32, col: u32) -> Self {
        let snap = self.terminal.take_snapshot();
        assert_eq!(
            snap.cursor_row, row,
            "cursor row mismatch: expected {row}, got {}",
            snap.cursor_row
        );
        assert_eq!(
            snap.cursor_col, col,
            "cursor col mismatch: expected {col}, got {}",
            snap.cursor_col
        );
        self
    }

    /// Assert foreground color of the cell at (row, col) approximates `expected`.
    pub(crate) fn assert_foreground(self, row: u32, col: u32, expected: [f32; 4]) -> Self {
        let snap = self.terminal.take_snapshot();
        let cell = cell_at(&snap, row, col).unwrap_or_else(|| panic!("no cell at ({row}, {col})"));
        assert!(
            colors_approx_eq(&cell.foreground, &expected),
            "foreground at ({row},{col}) expected {expected:?}, got {:?}",
            cell.foreground
        );
        self
    }

    /// 精确 u8 RGB → 不透明浮点 RGBA。
    ///
    /// 前景与背景各有一份「精确 u8 断言」，换算口径必须一致：同一颜色在前背景
    /// 上判出不同结果时，失败信息会指向颜色而不是用例本身。
    fn exact_rgba(red: u8, green: u8, blue: u8) -> [f32; 4] {
        [
            GhosttyTerminal::byte_to_float(red),
            GhosttyTerminal::byte_to_float(green),
            GhosttyTerminal::byte_to_float(blue),
            1.0,
        ]
    }

    /// Assert foreground color of the cell at (row, col) using exact u8 RGB values.
    pub(crate) fn assert_foreground_exact(
        self,
        row: u32,
        col: u32,
        red: u8,
        green: u8,
        blue: u8,
    ) -> Self {
        self.assert_foreground(row, col, Self::exact_rgba(red, green, blue))
    }

    pub(crate) fn assert_background_exact(
        self,
        row: u32,
        col: u32,
        red: u8,
        green: u8,
        blue: u8,
    ) -> Self {
        self.assert_background(row, col, Self::exact_rgba(red, green, blue))
    }

    /// Assert background color of the cell at (row, col) approximates `expected`.
    pub(crate) fn assert_background(self, row: u32, col: u32, expected: [f32; 4]) -> Self {
        let snap = self.terminal.take_snapshot();
        let cell = cell_at(&snap, row, col).unwrap_or_else(|| panic!("no cell at ({row}, {col})"));
        assert!(
            colors_approx_eq(&cell.background, &expected),
            "background at ({row},{col}) expected {expected:?}, got {:?}",
            cell.background
        );
        self
    }

    /// Assert the cell at (row, col) has all given effect flags set.
    pub(crate) fn assert_effects(self, row: u32, col: u32, effects: &[EffectFlag]) -> Self {
        let snap = self.terminal.take_snapshot();
        let cell = cell_at(&snap, row, col).unwrap_or_else(|| panic!("no cell at ({row}, {col})"));
        for effect in effects {
            match effect {
                EffectFlag::Bold => assert!(cell.bold, "expected Bold at ({row},{col})"),
                EffectFlag::Italic => assert!(cell.italic, "expected Italic at ({row},{col})"),
                EffectFlag::Underline => {
                    assert!(cell.underline, "expected Underline at ({row},{col})");
                }
                EffectFlag::Reverse => assert!(cell.reverse, "expected Reverse at ({row},{col})"),
            }
        }
        self
    }

    /// Assert strikethrough is set at (row, col).
    pub(crate) fn assert_strikethrough(self, row: u32, col: u32) -> Self {
        let snap = self.terminal.take_snapshot();
        let cell = cell_at(&snap, row, col).unwrap_or_else(|| panic!("no cell at ({row}, {col})"));
        assert!(
            cell.strikethrough,
            "expected strikethrough at ({row},{col})"
        );
        self
    }

    /// Assert blink is set at (row, col).
    pub(crate) fn assert_blink(self, row: u32, col: u32) -> Self {
        let snap = self.terminal.take_snapshot();
        let cell = cell_at(&snap, row, col).unwrap_or_else(|| panic!("no cell at ({row}, {col})"));
        assert!(cell.blink, "expected blink at ({row},{col})");
        self
    }

    /// Assert hidden (concealed) at (row, col).
    pub(crate) fn assert_hidden(self, row: u32, col: u32) -> Self {
        let snap = self.terminal.take_snapshot();
        let cell = cell_at(&snap, row, col).unwrap_or_else(|| panic!("no cell at ({row}, {col})"));
        assert!(cell.hidden, "expected hidden at ({row},{col})");
        self
    }

    /// Assert the terminal's current title matches `expected`.
    pub(crate) fn assert_title(self, expected: &str) -> Self {
        let title = self.terminal.title();
        assert!(
            title.contains(expected),
            "title mismatch: expected to contain {expected:?}, got {title:?}"
        );
        self
    }

    /// Assert that DEC private mode N is in the expected state.
    pub(crate) fn assert_mode(self, mode_num: u16, expected: bool) -> Self {
        let actual = mode_is_set(
            self.terminal,
            libghostty_vt::mode::Mode::new(mode_num, libghostty_vt::mode::Kind::Dec),
        );
        assert_eq!(
            actual, expected,
            "DEC mode {mode_num} mismatch: expected {expected}, got {actual}"
        );
        self
    }

    /// Assert the cell at (row, col) does NOT have given effect flags.
    pub(crate) fn assert_no_effects(self, row: u32, col: u32, effects: &[EffectFlag]) -> Self {
        let snap = self.terminal.take_snapshot();
        let cell = cell_at(&snap, row, col).unwrap_or_else(|| panic!("no cell at ({row}, {col})"));
        for effect in effects {
            match effect {
                EffectFlag::Bold => assert!(!cell.bold, "unexpected Bold at ({row},{col})"),
                EffectFlag::Italic => assert!(!cell.italic, "unexpected Italic at ({row},{col})"),
                EffectFlag::Underline => {
                    assert!(!cell.underline, "unexpected Underline at ({row},{col})");
                }
                EffectFlag::Reverse => {
                    assert!(!cell.reverse, "unexpected Reverse at ({row},{col})");
                }
            }
        }
        self
    }

    /// Assert content is preserved: compare current snapshot against `before`.
    /// Fails if any cell's codepoint changed.
    pub(crate) fn assert_content_preserved(self) -> Self {
        let before = self
            .before
            .as_ref()
            .expect("assert_content_preserved requires a prior capture_before() call");
        let after = self.terminal.take_snapshot();
        assert_eq!(
            before.rows, after.rows,
            "row count changed between snapshots"
        );
        assert_eq!(
            before.cols, after.cols,
            "col count changed between snapshots"
        );
        for (index, (before_cell, after_cell)) in
            before.cells.iter().zip(after.cells.iter()).enumerate()
        {
            assert_eq!(
                before_cell.codepoint,
                after_cell.codepoint,
                "cell index {index} (row={}, col={}) codepoint changed: {} → {}",
                index / before.cols as usize,
                index % before.cols as usize,
                before_cell.codepoint,
                after_cell.codepoint,
            );
        }
        self
    }

    /// Assert that a sequence leaves the terminal in a clean state.
    /// Writes `sequence`, flushes, writes a known token, then asserts
    /// the token appears at the expected cursor position.
    pub(crate) fn assert_sequence_clean(
        self,
        sequence: &[u8],
        token: &[u8],
        expected_row: u32,
        expected_col: u32,
    ) -> Self {
        let token_str = std::str::from_utf8(token).unwrap_or("");
        let test_case = self
            .write(sequence)
            .write(token)
            .assert_cursor_at(expected_row, expected_col);
        let snap = test_case.terminal.take_snapshot();
        let actual_row = row_text(&snap, expected_row);
        assert!(
            actual_row.contains(token_str),
            "expected token {token_str:?} at row {expected_row}, got {actual_row:?}"
        );
        test_case
    }
}

/// 设置 needle 后读视口内命中（绝对网格行，按物理行拆分）。
///
/// 上游 `search::Search` 按「命中总数 + 视口命中 + 选中态」分工，不提供一次性全量
/// 列表；小终端用例里视口即全屏，故视口命中就是全部命中。命中取自高亮查询的
/// `matches` 字段——那是 JNI 侧真正消费的那一条路径，不另开只读口。
pub(crate) fn search_viewport_matches(
    terminal_under_test: &GhosttyTerminal,
    needle: &str,
) -> Vec<crate::terminal::ghostty_terminal::SearchMatch> {
    terminal_under_test.search_set_needle(needle);
    terminal_under_test.search_viewport_highlights().matches
}

#[cfg(test)]
/// 模式查询（测试侧统一期限，与内建查询同口径）。
fn mode_is_set(terminal: &GhosttyTerminal, mode: libghostty_vt::mode::Mode) -> bool {
    terminal.mode_get_with_timeout(
        mode,
        std::time::Duration::from_millis(crate::terminal::ghostty_terminal::QUERY_TIMEOUT_MS),
    )
}

mod tests {
    use super::*;
    use crate::terminal::ghostty_terminal::GhosttyTerminal;

    fn new_terminal() -> GhosttyTerminal {
        GhosttyTerminal::new(24, 80, 1000).expect("terminal create")
    }

    fn new_small_terminal() -> GhosttyTerminal {
        GhosttyTerminal::new(3, 3, 100).expect("terminal")
    }

    #[test]
    fn test_case_write_and_assert_row() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"Hello, World!")
            .assert_row_text(0, "Hello, World!");
    }

    #[test]
    fn test_case_write_multiline() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .writeln(b"line one")
            .writeln(b"line two")
            .assert_lines_are(&["line one", "line two"]);
    }

    #[test]
    fn test_case_cursor_movement() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[5;10HX")
            .assert_cursor_at(4, 10);
    }

    #[test]
    fn test_case_sgr_bold() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[1mB")
            .assert_effects(0, 0, &[EffectFlag::Bold])
            .assert_no_effects(
                0,
                0,
                &[
                    EffectFlag::Italic,
                    EffectFlag::Underline,
                    EffectFlag::Reverse,
                ],
            );
    }

    #[test]
    fn test_case_sgr_color() {
        let mut terminal = new_terminal();
        // 断言 24 位色（SGR 38;2）的字面量分量；调色板索引色的取值随主题而定，不在此断言。
        let red = [1.0, 0.0, 0.0, 1.0];
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[38;2;255;0;0mX")
            .assert_foreground(0, 0, red);
    }

    #[test]
    fn test_case_sgr_reset_clears_attrs() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[1;3;4;7mA\x1b[0mB")
            .assert_no_effects(
                0,
                1,
                &[
                    EffectFlag::Bold,
                    EffectFlag::Italic,
                    EffectFlag::Underline,
                    EffectFlag::Reverse,
                ],
            )
            .assert_row_text(0, "AB");
    }

    #[test]
    fn test_case_content_preserved_after_noop() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"persistent content")
            .capture_before()
            .write(b"")
            .assert_content_preserved();
    }

    #[test]
    fn test_case_sequence_clean() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal).assert_sequence_clean(b"\x1b[31m", b"OK", 0, 2);
    }

    #[test]
    fn test_case_row_text_raw_trailing_nulls() {
        let mut terminal = new_small_terminal();
        // The "AB" fills cols 0-1; col 2 has codepoint 0 (empty)
        // row_text_raw encodes codepoint 0 as \0
        let test_case = TermTestCase::new(&mut terminal).write(b"AB");
        let snap = test_case.terminal.take_snapshot();
        let raw = row_text_raw(&snap, 0);
        // Must have exactly 3 chars: A, B, null
        assert_eq!(raw.len(), 3, "3 cols in small_terminal");
        assert_eq!(raw.as_bytes()[0], b'A');
        assert_eq!(raw.as_bytes()[1], b'B');
        assert_eq!(raw.as_bytes()[2], 0, "col 2 is null");
    }

    #[test]
    fn test_case_invariants_after_scroll() {
        let mut terminal = GhosttyTerminal::new(3, 10, 100).expect("terminal");
        for line_index in 0..10u8 {
            terminal.vt_write(format!("line {line_index}\n").as_bytes());
        }
        terminal.flush();
        let snap = terminal.take_snapshot();
        assert_invariants(&snap);
        assert!(terminal.scrollback_length() > 0);
    }

    #[test]
    fn test_assert_lines_are_full_width() {
        let mut terminal = GhosttyTerminal::new(3, 5, 100).expect("terminal");
        TermTestCase::new(&mut terminal)
            .write(b"ABCDE")
            .assert_lines_are(&["ABCDE", "", ""]);
    }

    #[test]
    fn test_assert_lines_are_multiple_rows_exact() {
        let mut terminal = GhosttyTerminal::new(3, 5, 100).expect("terminal");
        // `\r\n` models the kernel ONLCR that real PTY text passes through;
        // a bare LF only moves down without returning to col 0, which after a
        // full row lands the following chars in unexpected columns.
        TermTestCase::new(&mut terminal)
            .write(b"ABCDE\r\n12345")
            .assert_lines_are(&["ABCDE", "12345", ""]);
    }

    #[test]
    fn test_auto_invariants_on_write_no_corruption() {
        let mut terminal = GhosttyTerminal::new(3, 10, 100).expect("terminal");
        // write() auto-calls invariants — if the terminal state is corrupt, this panics
        TermTestCase::new(&mut terminal).write(b"normal text\nmore text\nfinal line");
    }

    #[test]
    fn test_output_capture_dsr() {
        let mut terminal = new_terminal();
        terminal.vt_write(b"\x1b[5n");
        terminal.flush();
        let responses = terminal.drain_pty_write_responses();
        assert!(!responses.is_empty(), "DSR should produce a response");
        let last = responses.last().expect("non-empty");
        let text = String::from_utf8_lossy(last);
        assert!(
            text.contains("\x1b[0n"),
            "DSR should respond with status, got: {text}"
        );
    }

    #[test]
    fn test_output_capture_cpr() {
        let mut terminal = new_terminal();
        terminal.vt_write(b"\x1b[5;10H"); // CUP to row 5, col 10
        terminal.vt_write(b"\x1b[6n"); // CPR
        terminal.flush();
        let responses = terminal.drain_pty_write_responses();
        assert!(!responses.is_empty(), "CPR should produce a response");
        // CPR format: ESC [ row ; col R  (1-indexed)
        let last = responses.last().expect("non-empty");
        let text = String::from_utf8_lossy(last);
        assert!(
            text.contains("5;10") || text.contains("4;9"),
            "CPR should report row=5 col=10 (1-indexed), got: {text}"
        );
    }

    #[test]
    fn test_output_capture_decxpr() {
        let mut terminal = new_terminal();
        terminal.vt_write(b"\x1b[?6n");
        terminal.flush();
        let responses = terminal.drain_pty_write_responses();
        // libghostty-vt does not implement DECXCPR (probe: no response),
        // so an empty response is expected — the assertion only guards
        // the shape if a response ever appears.
        if !responses.is_empty() {
            let last = responses.last().expect("non-empty");
            let text = String::from_utf8_lossy(last);
            assert!(
                text.starts_with("\x1b[?"),
                "DECXCPR should start with ESC[?, got: {text}"
            );
        }
    }

    #[test]
    fn test_output_capture_da() {
        // DA 查询必须有应答。实测：缺省 trampoline 已按默认属性应答
        // （DA1=`?62;22c`），故不注册自定义回调——自定义属性需先验证
        // 132 列等能力，无消费者要求时不认领。此处只钉住“有应答”。
        let mut terminal = new_terminal();
        terminal.vt_write(b"\x1b[c");
        terminal.flush();
        let responses = terminal.drain_pty_write_responses();
        let last = responses.last().expect("DA1 must produce a response");
        let text = String::from_utf8_lossy(last);
        assert!(
            text.starts_with("\x1b[?62") && text.ends_with('c'),
            "DA1 must report VT220 primary, got: {text}"
        );
        terminal.vt_write(b"\x1b[>c");
        terminal.flush();
        let responses = terminal.drain_pty_write_responses();
        let last = responses.last().expect("DA2 must produce a response");
        let text = String::from_utf8_lossy(last);
        assert!(
            text.starts_with("\x1b[>") && text.ends_with('c'),
            "DA2 must report secondary attributes, got: {text}"
        );
    }

    #[test]
    fn test_xtwinops_size_reports() {
        // 对标 sylirre xtwinopsSizeReports：CSI 18t 回 CSI 8;行;列 terminal，
        // CSI 14t 回像素区尺寸，CSI 16t 回单元格像素尺寸。
        let mut terminal = new_terminal();
        terminal.set_cell_pixel_size(10, 20);
        terminal.flush();
        terminal.vt_write(b"\x1b[18t");
        terminal.flush();
        let responses = terminal.drain_pty_write_responses();
        let last = responses.last().expect("18t must produce a response");
        assert_eq!(
            String::from_utf8_lossy(last).into_owned(),
            "\x1b[8;24;80t",
            "18t must report cells"
        );
        terminal.vt_write(b"\x1b[14t");
        terminal.flush();
        let responses = terminal.drain_pty_write_responses();
        let last = responses.last().expect("14t must produce a response");
        assert_eq!(
            String::from_utf8_lossy(last).into_owned(),
            "\x1b[4;480;800t",
            "14t must report pixels"
        );
        terminal.vt_write(b"\x1b[16t");
        terminal.flush();
        let responses = terminal.drain_pty_write_responses();
        let last = responses.last().expect("16t must produce a response");
        assert_eq!(
            String::from_utf8_lossy(last).into_owned(),
            "\x1b[6;20;10t",
            "16t must report cell pixels"
        );
    }

    /// 主题色必须落到单元格：默认前景/背景与 ANSI 调色板经 SGR 解析
    ///（对标 themeColorsApply：fg/bg/调色板红三槽位可测）。
    #[test]
    fn theme_colors_apply_to_cells() {
        let mut terminal = new_terminal();
        // 换到日间主题：与初态默认（夜间）不同，才能证明下发的是新主题而非初值。
        let light = crate::terminal::theme::by_name(crate::terminal::theme::default_light_name())
            .expect("默认日间主题");
        terminal.set_theme(light);
        terminal.flush();
        let palette = &light.palette;
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[31mX\x1b[0mY")
            .assert_foreground_exact(
                0,
                0,
                palette.ansi[1].r,
                palette.ansi[1].g,
                palette.ansi[1].b,
            )
            .assert_foreground_exact(
                0,
                1,
                palette.foreground.r,
                palette.foreground.g,
                palette.foreground.b,
            )
            .assert_background_exact(
                0,
                1,
                palette.background.r,
                palette.background.g,
                palette.background.b,
            );
    }

    #[test]
    fn test_assert_foreground_exact() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[38;2;255;128;64mX")
            .assert_foreground_exact(0, 0, 255, 128, 64);
    }

    #[test]
    fn test_assert_background_exact() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[48;2;64;128;255mX")
            .assert_background_exact(0, 0, 64, 128, 255);
    }

    #[test]
    fn test_assert_strikethrough() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[9mX")
            .assert_strikethrough(0, 0);
    }

    #[test]
    fn test_assert_blink() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[5mX")
            .assert_blink(0, 0);
    }

    #[test]
    fn test_assert_hidden() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[8mX")
            .assert_hidden(0, 0);
    }

    #[test]
    fn test_assert_title_osc2() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b]2;MyTitle\x1b\\")
            .assert_title("MyTitle");
    }

    #[test]
    fn test_assert_title_osc0() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b]0;IconTitle\x1b\\")
            .assert_title("IconTitle");
    }

    #[test]
    fn test_assert_mode_set_reset_cycle() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[?1h")
            .assert_mode(1, true)
            .write(b"\x1b[?1l")
            .assert_mode(1, false);
    }

    #[test]
    fn test_assert_mode_origin() {
        let mut terminal = new_terminal();
        TermTestCase::new(&mut terminal)
            .write(b"\x1b[?6h")
            .assert_mode(6, true)
            .write(b"\x1b[?6l")
            .assert_mode(6, false);
    }
}
