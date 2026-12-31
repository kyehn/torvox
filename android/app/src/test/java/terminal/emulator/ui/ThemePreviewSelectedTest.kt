package terminal.emulator.ui

import androidx.compose.foundation.layout.Row
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import terminal.emulator.theme.TerminalTheme

/** 选中的终端主题必须有可读且可见的指示，未选中项不得误报选中。 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class ThemePreviewSelectedTest {
    @get:Rule val composeRule = createComposeRule()

    private val theme =
        TerminalTheme(
            name = "test_theme",
            background = 0xFF101010.toInt(),
            foreground = 0xFFEEEEEE.toInt(),
            ansi = List(16) { 0xFF102030.toInt() },
        )

    private fun show(selected: Boolean) {
        composeRule.setContent {
            MaterialTheme {
                ThemePreview(theme = theme, isSelected = selected, onClick = {})
            }
        }
    }

    @Test
    fun `selected theme uses selection semantics without a radio button`() {
        show(selected = true)
        composeRule.onNodeWithTag("theme_preview_test_theme").assertIsSelected()
        composeRule
            .onNodeWithTag("theme_preview_radio_test_theme", useUnmergedTree = true)
            .assertDoesNotExist()
    }

    @Test
    fun `unselected theme is not selected and has no radio button`() {
        show(selected = false)
        composeRule.onNodeWithTag("theme_preview_test_theme").assertIsDisplayed().assertIsNotSelected()
        composeRule
            .onNodeWithTag("theme_preview_radio_test_theme", useUnmergedTree = true)
            .assertDoesNotExist()
    }

    @Test
    fun `selected and unselected preview frames keep same size`() {
        composeRule.setContent {
            MaterialTheme {
                Row {
                    ThemePreview(theme.copy(name = "off"), isSelected = false, onClick = {})
                    ThemePreview(theme.copy(name = "on"), isSelected = true, onClick = {})
                }
            }
        }
        val off =
            composeRule
                .onNodeWithTag("theme_preview_off", useUnmergedTree = true)
                .fetchSemanticsNode()
                .size
        val on =
            composeRule
                .onNodeWithTag("theme_preview_on", useUnmergedTree = true)
                .fetchSemanticsNode()
                .size
        assertEquals(off.width, on.width)
        assertEquals(off.height, on.height)
        assertEquals(
            composeRule.onNodeWithTag(
                "theme_preview_frame_off",
                useUnmergedTree = true,
            ).fetchSemanticsNode().size.width,
            composeRule.onNodeWithTag("theme_preview_frame_on", useUnmergedTree = true).fetchSemanticsNode().size.width,
        )
    }

    @Test
    fun `preview frame and item keep compact dimensions`() {
        var expectedWidth = 0
        var expectedHeight = 0
        composeRule.setContent {
            MaterialTheme {
                val density = LocalDensity.current
                expectedWidth = with(density) { 116.dp.roundToPx() }
                expectedHeight = with(density) { 40.dp.roundToPx() }
                ThemePreview(theme = theme, isSelected = false, onClick = {})
            }
        }
        val itemWidth =
            composeRule.onNodeWithTag(
                "theme_preview_test_theme",
                useUnmergedTree = true,
            ).fetchSemanticsNode().size.width
        val frameHeight =
            composeRule.onNodeWithTag("theme_preview_frame_test_theme", useUnmergedTree = true)
                .fetchSemanticsNode()
                .size
                .height
        assertEquals(expectedWidth, itemWidth)
        assertEquals(expectedHeight, frameHeight)
    }

    @Test
    fun `long theme names keep the same item height`() {
        val longName = "github_dark_high_contrast_with_a_very_long_suffix"
        composeRule.setContent {
            MaterialTheme {
                Row {
                    ThemePreview(
                        theme = theme.copy(name = "short"),
                        isSelected = false,
                        onClick = {},
                        itemWidth = 88.dp,
                        nameAreaHeight = 48.dp,
                    )
                    ThemePreview(
                        theme = theme.copy(name = longName),
                        isSelected = true,
                        onClick = {},
                        itemWidth = 88.dp,
                        nameAreaHeight = 48.dp,
                    )
                }
            }
        }
        val shortHeight =
            composeRule.onNodeWithTag("theme_preview_short", useUnmergedTree = true).fetchSemanticsNode().size.height
        val longHeight =
            composeRule.onNodeWithTag(
                "theme_preview_$longName",
                useUnmergedTree = true,
            ).fetchSemanticsNode().size.height
        assertEquals(shortHeight, longHeight)
    }
}
