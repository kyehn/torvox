package terminal.emulator.ui

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * table-driven tests for [isWhitespaceCell] — the paste-only blank-target classification (spec
 * text-selection "空白处长按仅粘贴菜单").
 *
 * Boundary semantics pinned here:
 * - a null row (blank scrollback line) is blank;
 * - a whitespace cell is blank;
 * - ANY column at or past the end of the line is blank — this is root-cause A1: the old `col <
 *   line.length` conjunct classified end-of-line columns as TEXT, so long-pressing right of the
 *   prompt showed PASTE;
 * - a printable cell is not blank.
 */
class IsWhitespaceCellTest {

    @Test
    fun nullRowIsBlank() {
        assertTrue(isWhitespaceCell(null, col = 0))
        assertTrue(isWhitespaceCell(null, col = 40))
    }

    @Test
    fun whitespaceCellIsBlank() {
        assertTrue(isWhitespaceCell("ls  ", col = 2))
        assertTrue(isWhitespaceCell("ls  ", col = 3))
        assertTrue(isWhitespaceCell("\ttab", col = 0))
    }

    @Test
    fun endOfLineColumnIsBlank() {
        // Exactly one past the last character.
        assertTrue(isWhitespaceCell("abc", col = 3))
        // Far beyond the end (grid extends past the text).
        assertTrue(isWhitespaceCell("abc", col = 79))
    }

    @Test
    fun printableCellIsNotBlank() {
        assertFalse(isWhitespaceCell("abc", col = 0))
        assertFalse(isWhitespaceCell("abc", col = 2))
        assertFalse(isWhitespaceCell("$ ", col = 0))
    }

    @Test
    fun promptTailScenarioClassifiesAsBlank() {
        // The reported symptom: shell prompt "$ " then long-press on the empty
        // area right of it must be paste-only, not a text selection.
        val promptLine = "jane@host:~$ "
        val firstColumnPastText = promptLine.length
        assertTrue(isWhitespaceCell(promptLine, firstColumnPastText))
        assertTrue(isWhitespaceCell(promptLine, firstColumnPastText + 10))
        // The space inside the prompt is also blank.
        assertTrue(isWhitespaceCell(promptLine, promptLine.length - 1))
    }

    @Test
    fun supplementaryCodePointsPreserveGridColumns() {
        val line = "😀 a"
        assertFalse("the emoji lead cell is text", isWhitespaceCell(line, 0))
        assertTrue("the emoji tail cell is blank", isWhitespaceCell(line, 1))
        assertFalse("the narrow glyph after the emoji is text", isWhitespaceCell(line, 2))
        assertTrue("the column after the last grid cell is blank", isWhitespaceCell(line, 3))

        val lineWithRealSpace = "😀  A"
        assertTrue("a real space after the emoji tail is blank", isWhitespaceCell(lineWithRealSpace, 2))
        assertFalse("a glyph after the real space is text", isWhitespaceCell(lineWithRealSpace, 3))
        assertTrue("the trimmed line end is blank", isWhitespaceCell(lineWithRealSpace, 4))
    }
}
