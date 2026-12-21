package terminal.emulator.ui

import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * kitty Remote Control 开关：点击回写当前值取反，且只回写这一个设置。
 *
 * 判别力：若开关绑定错了回调或忽略入参，点击后的上报值就不是 `!enabled`。
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class SettingsKittyRemoteSectionRobolectricTest {
    @get:Rule val composeRule = createComposeRule()

    private val changes = mutableListOf<Boolean>()

    private fun showSection(enabled: Boolean) {
        composeRule.setContent {
            MaterialTheme {
                KittyRemoteSection(
                    enabled = enabled,
                    onEnabledChange = { changes += it },
                    textColor = Color.Unspecified,
                    cardBackground = Color.Unspecified,
                    sectionTitleColor = Color.Unspecified,
                )
            }
        }
    }

    @Test
    fun `clicking the switch reports the inverted value`() {
        showSection(enabled = false)
        composeRule.onNodeWithTag("KittyRemoteControlSwitch").performClick()
        composeRule.waitForIdle()
        assertEquals(listOf(true), changes)
    }

    @Test
    fun `clicking an enabled switch reports false`() {
        showSection(enabled = true)
        composeRule.onNodeWithTag("KittyRemoteControlSwitch").performClick()
        composeRule.waitForIdle()
        assertEquals(listOf(false), changes)
    }
}
