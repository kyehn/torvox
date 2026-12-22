package terminal.emulator.ui

import android.content.Context
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.core.app.ApplicationProvider
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import terminal.emulator.R

/**
 * 设置总览的分类行必须带摘要（`settings-ui`「总览分类项 MUST 有标题、摘要与前置图标」）：
 * 只有标题的列表让四个分类看起来一样，用户只能逐个点开才能知道内容。
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SettingsOverviewRobolectricTest {
    @get:Rule val composeRule = createComposeRule()

    private val context: Context
        get() = ApplicationProvider.getApplicationContext()

    @Test
    fun `every overview row shows its summary`() {
        composeRule.setContent {
            MaterialTheme {
                SettingsOverviewList(
                    selectedPage = null,
                    onPageSelected = {},
                    logLevel = 0,
                    onLogLevelSelected = {},
                    onClearAppData = {},
                    listTag = "SettingsList",
                )
            }
        }

        val summaries =
            listOf(
                R.string.appearance_summary,
                R.string.theme_summary,
                R.string.terminal_summary,
                R.string.bootstrap_summary,
            )
        for (summary in summaries) {
            composeRule.onNodeWithText(context.getString(summary)).assertExists()
        }
    }
}
