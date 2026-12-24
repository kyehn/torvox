package terminal.emulator.ui

import androidx.compose.material3.MaterialTheme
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
 * OSC 133 的三个跳转按钮开关相互独立：每个开关只回写自己的设置。
 * 判别力：若三个开关共用同一个回调（或都改主开关），点击任意一个都会同时改变其他项。
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class SettingsOsc133SectionRobolectricTest {
    @get:Rule val composeRule = createComposeRule()

    private val toggles = mutableListOf<String>()

    private fun showSection(enabled: Boolean = true) {
        composeRule.setContent {
            MaterialTheme {
                Osc133SemanticPromptSection(
                    enabled = enabled,
                    onEnabledChange = { toggles += "master:$it" },
                    previousButton = false,
                    onPreviousButtonChange = { toggles += "previous:$it" },
                    nextButton = false,
                    onNextButtonChange = { toggles += "next:$it" },
                    backToBottomButton = false,
                    onBackToBottomButtonChange = { toggles += "backToBottom:$it" },
                )
            }
        }
    }

    @Test
    fun `previous and next switches ignore clicks while semantic prompts are disabled`() {
        showSection(enabled = false)
        composeRule.onNodeWithTag("Osc133PreviousButtonSwitch").performClick()
        composeRule.onNodeWithTag("Osc133NextButtonSwitch").performClick()
        composeRule.waitForIdle()
        assertEquals(emptyList<String>(), toggles)
    }

    @Test
    fun `back to bottom switch stays available while semantic prompts are disabled`() {
        showSection(enabled = false)
        composeRule.onNodeWithTag("Osc133BackToBottomButtonSwitch").performClick()
        composeRule.waitForIdle()
        assertEquals(listOf("backToBottom:true"), toggles)
    }

    @Test
    fun `each navigation switch reports only its own change`() {
        showSection()
        composeRule.onNodeWithTag("Osc133PreviousButtonSwitch").performClick()
        composeRule.onNodeWithTag("Osc133NextButtonSwitch").performClick()
        composeRule.onNodeWithTag("Osc133BackToBottomButtonSwitch").performClick()
        composeRule.waitForIdle()
        assertEquals(listOf("previous:true", "next:true", "backToBottom:true"), toggles)
    }

    @Test
    fun `master switch is independent from navigation switches`() {
        showSection(enabled = false)
        composeRule.onNodeWithTag("Osc133SemanticPromptSwitch").performClick()
        composeRule.waitForIdle()
        assertEquals(listOf("master:true"), toggles)
    }
}
