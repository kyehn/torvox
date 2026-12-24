package terminal.emulator.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import terminal.emulator.settings.SettingsRepository
import kotlin.math.abs

/**
 * 从 TerminalSurface 抽出的纯交互逻辑（边缘滚动区、像素→格映射、宽字符对齐、
 * 捏合缩放映射）——不依赖 View、Bridge 或 MotionEvent 即可在 JVM 上测试。
 */
class TerminalSurfaceLogicTest {

    // ── edge-scroll zones ─────────────────────────────────────────────────────

    @Test
    fun `top zone scrolls up and bottom zone scrolls down`() {
        val cellHeight = 20f
        val surfaceHeightPx = 200f
        // Top boundary is strict `<`: dead-center of the top half-cell is up.
        assertEquals(
            EdgeScrollDirection.UP,
            edgeScrollDirection(pixelY = 9f, surfaceHeightPx = surfaceHeightPx, cellHeight = cellHeight),
        )
        // Bottom boundary is `>= surface - half`: exactly at the edge is down.
        assertEquals(
            EdgeScrollDirection.DOWN,
            edgeScrollDirection(pixelY = 190f, surfaceHeightPx = surfaceHeightPx, cellHeight = cellHeight),
        )
        assertEquals(
            EdgeScrollDirection.DOWN,
            edgeScrollDirection(pixelY = 200f, surfaceHeightPx = surfaceHeightPx, cellHeight = cellHeight),
        )
        assertEquals(
            EdgeScrollDirection.STOP,
            edgeScrollDirection(pixelY = 100f, surfaceHeightPx = surfaceHeightPx, cellHeight = cellHeight),
        )
    }

    @Test
    fun `degenerate surface favors the top zone`() {
        // Surface shorter than a cell: top zone (y < cellHeight/2) wins at 0
        // when both zones would overlap — matches the `<`/`>=` asymmetry.
        assertEquals(EdgeScrollDirection.UP, edgeScrollDirection(pixelY = 0f, surfaceHeightPx = 10f, cellHeight = 20f))
        assertEquals(
            EdgeScrollDirection.DOWN,
            edgeScrollDirection(pixelY = 10f, surfaceHeightPx = 10f, cellHeight = 20f),
        )
    }

    // ── pixel → cell mapping ──────────────────────────────────────────────────

    @Test
    fun `pixel maps to floored cell`() {
        assertEquals(3, pixelToCell(pixelX = 70f, cellSize = 20f, maxCells = 40))
        assertEquals(0, pixelToCell(pixelX = 19f, cellSize = 20f, maxCells = 40))
        assertEquals(9, pixelToCell(pixelX = 199f, cellSize = 20f, maxCells = 40))
    }

    @Test
    fun `pixel is clamped to the grid`() {
        assertEquals(0, pixelToCell(pixelX = -50f, cellSize = 20f, maxCells = 40))
        assertEquals(39, pixelToCell(pixelX = 10_000f, cellSize = 20f, maxCells = 40))
        // Zero-cell grid stays 0 instead of clamping to -1.
        assertEquals(0, pixelToCell(pixelX = 10_000f, cellSize = 20f, maxCells = 0))
    }

    // ── wide-char cell mapping ───────────────────────────────────────────────

    @Test
    fun `isWhitespaceCell indexes by grid column`() {
        // scrollbackLine 每列恰好一个字符（原生不变式）：「中」占列 0..1，空格占列 2，
        // 列 3 起为行尾。宽字符的吸附由 cellCharStartCol 在调用前完成，此处只按列取字符。
        val line = "中 a"
        assertFalse("wide glyph lead cell is text", isWhitespaceCell(line, 0))
        assertTrue("a real space cell is blank", isWhitespaceCell(line, 1))
        assertFalse("the narrow glyph after a wide one is text", isWhitespaceCell(line, 2))
        assertTrue("past end of line is blank", isWhitespaceCell(line, 3))
        assertTrue("null line is blank", isWhitespaceCell(null, 0))
        assertTrue("a space cell is blank", isWhitespaceCell("  ", 0))
    }

    @Test
    fun `isWhitespaceCell does not drift across wide glyphs`() {
        // 旧的宽度累加模型把「宽字符之后的空格」读成前一个宽字符，判位每经一个
        // 宽字符再左移一格：中日韩行上的空白长按恒弹完整菜单而非仅粘贴。
        assertTrue("blank right after a wide glyph is still blank", isWhitespaceCell("中 a", 1))
        assertFalse("narrow glyph right after a wide glyph is text", isWhitespaceCell("中 a", 2))
        assertTrue("blank after two wide glyphs is still blank", isWhitespaceCell("中 文 a", 3))
        assertFalse("narrow glyph after two wide glyphs is text", isWhitespaceCell("中 文 a", 4))
    }

    @Test
    fun `isWhitespaceCell stays blank past the trimmed line end`() {
        // 行文本经 trim_end 变短；行尾之后的列仍算空白。
        assertTrue(isWhitespaceCell("中", 1))
        assertTrue(isWhitespaceCell("中", 40))
    }

    // ── clampSelection (order-preserving range clamp) ─────────────────────────

    @Test
    fun `clampSelection keeps an ordered in-bounds selection unchanged`() {
        assertEquals(
            SelectionBounds(startRow = 2, startCol = 3, endRow = 5, endCol = 7),
            clampSelection(2, 3, 5, 7, maxRow = 23, maxCol = 79),
        )
    }

    @Test
    fun `clampSelection swaps an inverted selection`() {
        // End dragged above/left of start → anchors swap so start ≤ end.
        assertEquals(
            SelectionBounds(startRow = 1, startCol = 4, endRow = 6, endCol = 9),
            clampSelection(6, 9, 1, 4, maxRow = 23, maxCol = 79),
        )
        // Same-row inversion (end col before start col).
        assertEquals(
            SelectionBounds(startRow = 3, startCol = 2, endRow = 3, endCol = 8),
            clampSelection(3, 8, 3, 2, maxRow = 23, maxCol = 79),
        )
    }

    @Test
    fun `clampSelection clamps out-of-bounds anchors to the grid`() {
        assertEquals(
            SelectionBounds(startRow = 0, startCol = 0, endRow = 23, endCol = 79),
            clampSelection(-5, -1, 100, 200, maxRow = 23, maxCol = 79),
        )
    }

    @Test
    fun `clampSelection clamps then swaps so the result is always ordered`() {
        // Both anchors out of bounds AND inverted: clamping alone would leave
        // start > end; the swap must run after clamping.
        assertEquals(
            SelectionBounds(startRow = 0, startCol = 0, endRow = 10, endCol = 10),
            clampSelection(50, 50, -10, -10, maxRow = 10, maxCol = 10),
        )
    }

    @Test
    fun `clampSelection degenerates on empty grids`() {
        // Negative max sizes coerce to zero-size grids: everything collapses
        // to (0,0)-(0,0) instead of negative coordinates.
        assertEquals(
            SelectionBounds(0, 0, 0, 0),
            clampSelection(4, 5, 8, 9, maxRow = -1, maxCol = -3),
        )
        assertEquals(
            SelectionBounds(0, 0, 0, 0),
            clampSelection(0, 0, 0, 0, maxRow = 10, maxCol = 10),
        )
    }

    @Test
    fun `clampSelection keeps scrolled-off selections in absolute space`() {
        // 选区行是绝对行（0 = 回滚顶部）：回滚 100 行、视口 24 行时，
        // 上界必须是 100 + 24 - 1，视口下半部分的词选区不得被拉到视口最后一行。
        val absoluteMaxRow = 100 + 24 - 1
        assertEquals(
            SelectionBounds(startRow = 110, startCol = 3, endRow = 110, endCol = 9),
            clampSelection(110, 3, 110, 9, maxRow = absoluteMaxRow, maxCol = 79),
        )
    }

    // ── 300ms menu re-show guard ─────────────────────────────────────────────

    @Test
    fun `tap inside the guard window is suppressed after a drag ends`() {
        // Release instant and just under the window boundary are suppressed.
        assertTrue(shouldSuppressTapAfterDragEnd(nowMs = 1_000, lastDragEndMs = 1_000))
        assertTrue(shouldSuppressTapAfterDragEnd(nowMs = 1_299, lastDragEndMs = 1_000))
    }

    @Test
    fun `tap at or past the guard boundary is a real tap`() {
        // Strict `<` at the boundary: exactly 300ms after release is NOT
        // suppressed.
        assertFalse(shouldSuppressTapAfterDragEnd(nowMs = 1_300, lastDragEndMs = 1_000))
        assertFalse(shouldSuppressTapAfterDragEnd(nowMs = 2_500, lastDragEndMs = 1_000))
    }

    @Test
    fun `no prior drag end means the guard is inactive`() {
        assertFalse(shouldSuppressTapAfterDragEnd(nowMs = 100, lastDragEndMs = 0L))
    }

    // ── pinch zoom mapping ───────────────────────────────────────────────────

    // 系数 3.0 时 Termux 那条上界为 floor(256 / 3 / 2) * 2 = 84sp，下限 4sp。
    // 屏宽取 1200dp：可用性上界 100sp 比它宽松，故这里度量的就是 Termux 那条约束。
    private val zoomSpToPxScale = 3.0f
    private val zoomScreenWidthDp = 1200f

    @Test
    fun `zoom scales around the gesture base size`() {
        // 基准 20sp：放大 1.2 倍得 24sp、缩小 0.8 倍得 16sp，两端都落在档位网格上。
        assertEquals(24f, zoomFontSize(20f, 1.2f, zoomSpToPxScale, zoomScreenWidthDp))
        assertEquals(16f, zoomFontSize(20f, 0.8f, zoomSpToPxScale, zoomScreenWidthDp))
    }

    @Test
    fun `zoom lands on the same detents as the settings slider`() {
        // 手势给出的每一个字号都必须落在调节条的档位网格上（4sp 起、步长 1sp）：
        // 否则落盘的是调节条给不出的值（如 17.6sp），读数按整数打印（显示「18 SP」）
        // 而实际渲染 17.6，展示与生效分家，拇指还停在非档位位置。
        val step = SettingsRepository.FONT_SIZE_STEP_SP
        val floor = SettingsRepository.FONT_SIZE_MIN_SP
        var factor = 0.3f
        while (factor < 8f) {
            val size = zoomFontSize(16f, factor, zoomSpToPxScale, zoomScreenWidthDp)
            val detents = (size - floor) / step
            assertEquals(
                "factor=$factor 给出的 $size 不在 ${floor}sp 起、步长 ${step}sp 的网格上",
                detents,
                kotlin.math.round(detents),
                0.001f,
            )
            factor *= 1.07f
        }
    }

    @Test
    fun `zoom result is a value the slider can produce`() {
        // 捏合落定值 MUST 是调节条拖得出来的值：上界一致，且每一档都能在调节条的
        // 档位序列里找到（不是「区间内就算」——区间内的非档位值调节条给不出）。
        val maxSp = SettingsRepository.fontSizeMaxSp(zoomSpToPxScale, zoomScreenWidthDp)
        assertEquals(maxSp, zoomFontSize(16f, 100f, zoomSpToPxScale, zoomScreenWidthDp))
        val detents = mutableListOf<Float>()
        val step = SettingsRepository.FONT_SIZE_STEP_SP
        var detent = SettingsRepository.FONT_SIZE_MIN_SP
        while (detent <= maxSp) {
            detents.add(detent)
            detent += step
        }
        listOf(0.7f, 1.0f, 1.35f, 2.2f, 5.0f).forEach { factor ->
            val size = zoomFontSize(16f, factor, zoomSpToPxScale, zoomScreenWidthDp)
            assertTrue(
                "factor=$factor 给出的 $size 不是调节条的档位值",
                detents.any { abs(it - size) < 0.001f },
            )
        }
    }

    @Test
    fun `zoom clamps to the same bounds as the settings slider`() {
        // 捏合与调节条改的是同一个字号设置，共用 SettingsRepository 的范围。
        assertEquals(
            SettingsRepository.fontSizeMaxSp(zoomSpToPxScale, zoomScreenWidthDp),
            zoomFontSize(16f, 100f, zoomSpToPxScale, zoomScreenWidthDp),
        )
        assertEquals(
            SettingsRepository.FONT_SIZE_MIN_SP,
            zoomFontSize(16f, 0.01f, zoomSpToPxScale, zoomScreenWidthDp),
        )
    }

    @Test
    fun `zoom on low density stops where the grid is still usable`() {
        // 低密度（系数 1.0）下 Termux 的 256px 虽允许 256sp，但 360dp 的手机在 256sp
        // 下一屏只剩 3 列——调节条与捏合都不该把用户送到那里。上界由「至少
        // MIN_USABLE_COLUMNS 列」决定：360 ÷ (0.6 × 20) = 30sp。
        val phoneWidthDp = 360f
        assertEquals(30f, zoomFontSize(16f, 100f, 1.0f, phoneWidthDp), 0.001f)
        assertEquals(30f, SettingsRepository.fontSizeMaxSp(1.0f, phoneWidthDp), 0.001f)
        assertTrue(
            "停下的字号必须仍放得下最少列数",
            phoneWidthDp /
                (
                    zoomFontSize(16f, 100f, 1.0f, phoneWidthDp) *
                        SettingsRepository.MONOSPACE_CHAR_ASPECT
                    ) >= SettingsRepository.MIN_USABLE_COLUMNS,
        )
    }

    @Test
    fun `zoom clamp tightens with the system font scaling`() {
        // 系统「字体大小」放大时同一手势能给出的字号上界必须同步收紧：
        // 上界由 spToPxScale 决定，而 spToPxScale 含系统字体缩放。
        // 系数放大到 2.625×1.3 = 3.4125（fontScale=1.3）后为 75sp。
        val spToPxScale = 2.625f
        assertEquals(97f, zoomFontSize(16f, 100f, spToPxScale, zoomScreenWidthDp), 0.001f)
        assertEquals(
            SettingsRepository.fontSizeMaxSp(spToPxScale * 1.3f, zoomScreenWidthDp),
            zoomFontSize(16f, 100f, spToPxScale * 1.3f, zoomScreenWidthDp),
            0.001f,
        )
        assertTrue(
            "系数变大时同一手势的换算字号必须更小",
            zoomFontSize(16f, 100f, spToPxScale * 1.3f, zoomScreenWidthDp) <
                zoomFontSize(16f, 100f, spToPxScale, zoomScreenWidthDp),
        )
    }

    @Test
    fun `pinch sequence accumulates then settles on a new size`() {
        // Begin(16sp) → previews → end: cumulative factor decides one outcome.
        var factor = 1.0f
        factor *= 1.1f
        // 17.6sp 收敛到最近的档位 18sp——预览与落定是同一个值，手势结束不跳档。
        assertEquals(18f, zoomFontSize(16f, factor, zoomSpToPxScale, zoomScreenWidthDp))
        factor *= 1.1f
        val finalSize = zoomFontSize(16f, factor, zoomSpToPxScale, zoomScreenWidthDp)
        assertTrue(zoomSettledOnNewSize(16f, finalSize))
    }

    @Test
    fun `pinch returning to base only reverts the preview`() {
        // Tiny drift: the gesture stays on the base detent, so no persist, just revert.
        val finalSize = zoomFontSize(16f, 1.001f, zoomSpToPxScale, zoomScreenWidthDp)
        assertEquals(16f, finalSize)
        assertFalse(zoomSettledOnNewSize(16f, finalSize))
    }

    @Test
    fun `no-op pinch never settles`() {
        // 累计因子为 1 的手势（双指落下又抬起）不得落盘新值：收敛后的字号与基准
        // 相等即「未变化」。
        assertFalse(zoomSettledOnNewSize(8f, zoomFontSize(8f, 1.0f, zoomSpToPxScale, zoomScreenWidthDp)))
        assertFalse(zoomSettledOnNewSize(16f, zoomFontSize(16f, 1.0f, zoomSpToPxScale, zoomScreenWidthDp)))
    }

    // ── menu anchoring (design decision 3) ────────────────────────────────────

    private val viewport = PixelRect(0, 0, 400, 800)

    @Test
    fun `menu anchors above the selection, centered`() {
        // 上方优先：底缘高出选择顶缘一个手柄高；水平居中 (100+200)/2-180/2=60。
        val anchor = menuAnchor(
            selection = PixelRect(100, 300, 200, 320),
            viewport = viewport,
            menuWidth = 180,
            menuHeight = 44,
            handleHeight = 40,
        )
        assertEquals(60 to 216, anchor)
    }

    @Test
    fun `menu flips below when the selection touches the top`() {
        // 上方贴顶（20-44-40<0）→ 翻到选择底缘之下 (60+40)；x 居中 90-90=0。
        val anchor = menuAnchor(
            selection = PixelRect(40, 20, 140, 60),
            viewport = viewport,
            menuWidth = 180,
            menuHeight = 44,
            handleHeight = 40,
        )
        assertEquals(0 to 100, anchor)
    }

    @Test
    fun `menu clamps to the right edge`() {
        // 中心 385 → 295 超出右钳制 400-180=220，贴右夹回。
        val anchor = menuAnchor(
            selection = PixelRect(350, 300, 420, 320),
            viewport = viewport,
            menuWidth = 180,
            menuHeight = 44,
            handleHeight = 40,
        )
        assertEquals(220 to 216, anchor)
    }

    @Test
    fun `menu clamps to the viewport when the selection covers it`() {
        // 全选盖满视口：上方越顶、下方越底 → 夹到视口顶，宁可遮挡选区也不隐藏。
        val anchor = menuAnchor(
            selection = PixelRect(0, 0, 400, 800),
            viewport = viewport,
            menuWidth = 180,
            menuHeight = 44,
            handleHeight = 40,
        )
        assertEquals(110 to 0, anchor)
    }

    @Test
    fun `menu hides when the viewport has no size`() {
        // 视口无尺寸（度量未就绪）：没有可放置的页面，返回 null。
        val anchor = menuAnchor(
            selection = PixelRect(10, 10, 20, 20),
            viewport = PixelRect(0, 0, 0, 0),
            menuWidth = 180,
            menuHeight = 44,
            handleHeight = 40,
        )
        assertEquals(null, anchor)
    }

    @Test
    fun `menu clamps to the viewport top when the selection is scrolled out above`() {
        // 选区整体在视口之上（翻阅回滚后选中区仍留在旧处）：夹到视口顶，不隐藏。
        val anchor = menuAnchor(
            selection = PixelRect(0, -400, 400, -200),
            viewport = viewport,
            menuWidth = 180,
            menuHeight = 44,
            handleHeight = 40,
        )
        assertEquals(110 to 0, anchor)
    }

    @Test
    fun `menu clamps to the viewport bottom when the selection is below`() {
        // 选区整体在视口之下：夹到视口底（800-44），不返回屏外锚点、不隐藏。
        val anchor = menuAnchor(
            selection = PixelRect(0, 900, 400, 1000),
            viewport = viewport,
            menuWidth = 180,
            menuHeight = 44,
            handleHeight = 40,
        )
        assertEquals(110 to 756, anchor)
    }

    @Test
    fun `menu clamp respects a viewport shortened by the modifier bar`() {
        // 视口下缘止于键栏顶（700）：夹回时不得落进键栏（700-44=656）。
        val anchor = menuAnchor(
            selection = PixelRect(0, 900, 400, 1000),
            viewport = PixelRect(0, 0, 400, 700),
            menuWidth = 180,
            menuHeight = 44,
            handleHeight = 40,
        )
        assertEquals(110 to 656, anchor)
    }

    @Test
    fun `menu stays inside the viewport for a selection clipped at the bottom`() {
        // 选区下缘越过视口底：上方落点整体在视口内（600-44-40=516，516+44=560 ≤ 800）。
        val anchor = menuAnchor(
            selection = PixelRect(0, 600, 400, 900),
            viewport = viewport,
            menuWidth = 180,
            menuHeight = 44,
            handleHeight = 40,
        )
        assertEquals(110 to 516, anchor)
    }

    // ── 词选边界解析 ──────────────────────────────────────────────────────────

    @Test
    fun `word bounds from the native derivation are used verbatim`() {
        val bounds = resolveWordSelectionBounds(intArrayOf(7, 2, 7, 9), gridRow = 7, col = 4)
        assertEquals(SelectionBounds(startRow = 7, startCol = 2, endRow = 7, endCol = 9), bounds)
    }

    @Test
    fun `no selectable word falls back to the tapped cell`() {
        // 空白格无词（上游 select_word 返回空）：退化为落点单格，粘贴菜单语义不变。
        assertEquals(
            SelectionBounds(startRow = 12, startCol = 5, endRow = 12, endCol = 5),
            resolveWordSelectionBounds(null, gridRow = 12, col = 5),
        )
    }

    @Test
    fun `a bounds array of the wrong length falls back to the tapped cell`() {
        // 长度不符即视为查询失败：错位数组会把别处的界限写进本次选区。
        val bounds = resolveWordSelectionBounds(intArrayOf(1, 2, 3), gridRow = 20, col = 6)
        assertEquals(SelectionBounds(startRow = 20, startCol = 6, endRow = 20, endCol = 6), bounds)
    }
}

class VisibleBandRowTest {
    @org.junit.Test
    fun `no ime shift has no hidden top rows`() {
        org.junit.Assert.assertEquals(0, visibleTopRowOffset(0, 16f))
        org.junit.Assert.assertEquals(0, visibleTopRowOffset(-40, 16f))
        org.junit.Assert.assertEquals(0, visibleTopRowOffset(40, 0f))
    }

    @org.junit.Test
    fun `ime shift hides the rows clipped above the screen`() {
        org.junit.Assert.assertEquals(3, visibleTopRowOffset(40, 16f))
        org.junit.Assert.assertEquals(13, visibleTopRowOffset(200, 16f))
        // 40/16=2.5：前两行整行被裁，0 起的第 3 行行顶已在屏内，可见带顶取它。
    }

    @org.junit.Test
    fun `visible band top placement subtracts hidden rows`() {
        org.junit.Assert.assertEquals(97, viewportTopForVisibleTopRow(100, 40, 16f))
        org.junit.Assert.assertEquals(100, viewportTopForVisibleTopRow(100, 0, 16f))
        // 行顶的屏幕纵坐标 = 视口行 × 单元高 − 上移量，应落在可见带内。
        val viewportTop = viewportTopForVisibleTopRow(100, 40, 16f)
        val screenY = (100 - viewportTop) * 16f - 40f
        org.junit.Assert.assertTrue("目标行顶不得被裁到屏幕外：$screenY", screenY >= 0f && screenY < 16f)
    }

    @org.junit.Test
    fun `fractional cell height rounds hidden rows upward`() {
        org.junit.Assert.assertEquals(59, visibleTopRowOffset(1200, 20.4f))
        val viewportTop = viewportTopForVisibleTopRow(100, 1200, 20.4f)
        val screenY = (100 - viewportTop) * 20.4f - 1200f
        org.junit.Assert.assertTrue("小数行高下目标行顶仍须可见：$screenY", screenY in 0f..20.4f)
    }
}

class SearchCenterViewportRowTest {
    /** 命中行的屏幕纵坐标：视口行 × 单元高 − 内容上移量。 */
    private fun screenY(row: Int, shift: Int, cellHeight: Float): Float = row * cellHeight - shift

    @org.junit.Test
    fun `no ime centers the match in the grid`() {
        // 24 行 × 16px = 384px，无输入法遮挡、无上移：命中行落在视口第 12 行。
        org.junit.Assert.assertEquals(12, centerSearchViewportRow(384, 0, 16f))
    }

    @org.junit.Test
    fun `ime inset keeps the match inside the visible band`() {
        // 输入法遮住 40px，内容整体上移 40px：可见带 344px，正中 172px，
        // 反解命中行落在视口第 13 行（屏幕纵坐标 13×16−40=168，仍在带内）。
        val viewportRow = centerSearchViewportRow(344, 40, 16f)
        org.junit.Assert.assertEquals(13, viewportRow)
        org.junit.Assert.assertTrue(screenY(viewportRow, 40, 16f) in 0f..344f)
    }

    @org.junit.Test
    fun `a tall ime does not push the match above the screen top`() {
        // 输入法遮住 200px（超过总高三分之一），内容上移 200px：
        // 命中行落在视口第 18 行，屏幕纵坐标 18×16−200=88，仍在可见带 [0,184] 内。
        // 只按「总行数 − 输入法行数」折算会得到第 5 行，屏幕纵坐标 −120（上看不到）。
        val viewportRow = centerSearchViewportRow(184, 200, 16f)
        org.junit.Assert.assertEquals(18, viewportRow)
        org.junit.Assert.assertTrue(screenY(viewportRow, 200, 16f) in 0f..184f)
    }

    @org.junit.Test
    fun `a zero cell height yields no offset`() {
        org.junit.Assert.assertEquals(0, centerSearchViewportRow(384, 0, 0f))
    }

    /**
     * 单元高带小数时不得截断。
     *
     * 判别力：真实网格的单元高常带小数（如 44.625）。截断成整数后折算量被放大：
     * 折算量 2000px、单元高 20.4 时按 20 算得第 100 行，按真实值算得第 98 行——
     * 命中行偏离可见带正中两个单元（41px），大字号下尤为明显。
     */
    @org.junit.Test
    fun `a fractional cell height keeps the match near the band center`() {
        val viewportRow = centerSearchViewportRow(1600, 1200, 20.4f)
        org.junit.Assert.assertEquals(98, viewportRow)
        val bandCenterYPx = 1600 / 2f
        org.junit.Assert.assertTrue(
            "命中行须落在可见带正中一个单元内，实际 ${screenY(viewportRow, 1200, 20.4f)}px",
            screenY(viewportRow, 1200, 20.4f) - bandCenterYPx in -20.4f..20.4f,
        )
    }

    // ── 开孔遮罩的贴合 ───────────────────────────────────────────────────────

    /**
     * 尺寸一致时按原样贴上（1:1，不缩放）。
     */
    @org.junit.Test
    fun `cover fit keeps the frame as is when sizes match`() {
        val fit = checkNotNull(coverFit(472, 819, 472, 819))
        assertEquals(819f, fit.sourceHeight, 0.01f)
        assertEquals(819f, fit.destHeight, 0.01f)
    }

    /**
     * 输入法弹出后开孔变矮：遮罩帧按宽度等比缩放，超出部分裁掉。
     *
     * 判别力：尺寸不一致就整块作废的话，遮罩退回平底色——用户看到的是
     * 「输入法弹出时切后台返回终端闪烁」。故必须给出贴合参数而不是 null。
     */
    @org.junit.Test
    fun `cover fit crops a taller frame to the shorter hole`() {
        val fit = checkNotNull(coverFit(472, 819, 472, 400))
        assertEquals(400f, fit.sourceHeight, 0.01f)
        assertEquals(400f, fit.destHeight, 0.01f)
    }

    /**
     * 输入法收起后开孔变高：遮罩帧顶边对齐，差下的一段由终端底色补。
     *
     * 等比缩放不拉伸字形：宽度不变即缩放系数为 1，高度原样。
     */
    @org.junit.Test
    fun `cover fit keeps a shorter frame top aligned`() {
        val fit = checkNotNull(coverFit(472, 400, 472, 819))
        assertEquals(400f, fit.sourceHeight, 0.01f)
        assertEquals(400f, fit.destHeight, 0.01f)
    }

    /**
     * 宽度不同的开孔（旋转等）：按宽度等比缩放，字形不被拉扁。
     */
    @org.junit.Test
    fun `cover fit scales uniformly when the width differs`() {
        val fit = checkNotNull(coverFit(472, 819, 944, 819))
        assertEquals(2f, 819f / fit.sourceHeight, 0.01f)
        assertEquals(819f, fit.destHeight, 0.01f)
    }

    /**
     * 尺寸非法（退化开孔）时不给出贴合参数：调用方退回平底色。
     */
    @org.junit.Test
    fun `cover fit rejects degenerate sizes`() {
        assertEquals(null, coverFit(0, 819, 472, 819))
        assertEquals(null, coverFit(472, 819, 472, 0))
    }
}
