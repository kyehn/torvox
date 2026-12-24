package terminal.emulator.ui

import android.content.Context
import androidx.compose.foundation.layout.Row
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import terminal.emulator.R
import terminal.emulator.theme.TerminalTheme

/** 选中的终端主题必须有可读且可见的指示，未选中项不得误报选中。 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class ThemePreviewSelectedTest {
    @get:Rule val composeRule = createComposeRule()

    private val context: Context
        get() = ApplicationProvider.getApplicationContext()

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
                ThemePreview(theme = theme, isSelected = selected, onClick = {}, isSmallScreen = true)
            }
        }
    }

    @Test
    fun `selected theme shows check indicator and selected semantics`() {
        show(selected = true)
        composeRule.onNodeWithTag("theme_preview_test_theme").assertIsSelected()
        composeRule
            .onNodeWithContentDescription(context.getString(R.string.theme_selected))
            .assertIsDisplayed()
    }

    @Test
    fun `unselected theme has no check indicator`() {
        show(selected = false)
        composeRule.onNodeWithTag("theme_preview_test_theme").assertIsDisplayed().assertIsNotSelected()
        composeRule
            .onNodeWithContentDescription(context.getString(R.string.theme_selected))
            .assertDoesNotExist()
    }

    @Test
    fun `selected and unselected preview frames keep same size`() {
        composeRule.setContent {
            MaterialTheme {
                Row {
                    ThemePreview(theme.copy(name = "off"), isSelected = false, onClick = {}, isSmallScreen = true)
                    ThemePreview(theme.copy(name = "on"), isSelected = true, onClick = {}, isSmallScreen = true)
                }
            }
        }
        val off =
            composeRule
                .onNodeWithTag("theme_preview_frame_off", useUnmergedTree = true)
                .fetchSemanticsNode()
                .size
        val on =
            composeRule
                .onNodeWithTag("theme_preview_frame_on", useUnmergedTree = true)
                .fetchSemanticsNode()
                .size
        assertEquals(off.width, on.width)
        assertEquals(off.height, on.height)
        composeRule.onNodeWithTag("theme_preview_check_on", useUnmergedTree = true).assertExists()
        composeRule.onNodeWithTag("theme_preview_check_off", useUnmergedTree = true).assertDoesNotExist()
    }
}
