package terminal.emulator.ui

import android.content.Context
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import terminal.emulator.R

/**
 * 软件主题选择行：摘要显示当前模式，点开单选对话框后选择才回写设置。
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class SettingsThemeSectionRobolectricTest {
    @get:Rule val composeRule = createComposeRule()

    private val selected = mutableListOf<String>()

    private val context: Context
        get() = ApplicationProvider.getApplicationContext()

    private fun showSection(mode: String = "day") {
        composeRule.setContent {
            MaterialTheme {
                AppThemeSection(
                    appThemeMode = mode,
                    onAppThemeModeSelected = { selected += it },
                )
            }
        }
    }

    @Test
    fun `summary reflects the current app theme`() {
        showSection(mode = "night")
        composeRule
            .onNodeWithTag("AppThemeSelector")
            .assertTextContains(context.getString(R.string.night))
    }

    @Test
    fun `clicking the row opens the single-choice dialog`() {
        showSection()
        composeRule.onNodeWithTag("AppThemeSelector").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText(context.getString(R.string.night)).assertIsDisplayed()
        composeRule.onNodeWithText(context.getString(R.string.follow_system)).assertIsDisplayed()
    }

    @Test
    fun `selecting an option reports it once and closes the dialog`() {
        showSection()
        composeRule.onNodeWithTag("AppThemeSelector").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText(context.getString(R.string.follow_system)).performClick()
        composeRule.waitForIdle()
        assertEquals(listOf("follow_system"), selected)
        composeRule.onNodeWithText(context.getString(R.string.follow_system)).assertDoesNotExist()
    }

    @Test
    fun `cancelling the dialog does not change the setting`() {
        showSection()
        composeRule.onNodeWithTag("AppThemeSelector").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText(context.getString(R.string.cancel)).performClick()
        composeRule.waitForIdle()
        assertEquals(emptyList<String>(), selected)
        composeRule.onNodeWithText(context.getString(R.string.follow_system)).assertDoesNotExist()
    }
}
