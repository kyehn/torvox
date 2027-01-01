package terminal.emulator.cucumber.steps

import android.content.pm.ActivityInfo
import android.content.res.Configuration
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithTag
import io.cucumber.java.en.Given
import io.cucumber.java.en.Then
import io.cucumber.java.en.When
import terminal.emulator.UxTestUtils
import terminal.emulator.assertTerminalScreenDisplayed
import terminal.emulator.cucumber.ComposeRuleHolder
import terminal.emulator.waitForSession
import terminal.emulator.waitForTerminalScreenNode
import javax.inject.Inject

class LifecycleSteps
@Inject
constructor(private val composeRuleHolder: ComposeRuleHolder) {
    @Given("^应用已启动且会话处于活动状态$")
    fun appHasLaunchedAndSessionIsActive() {
        composeRuleHolder.composeRule.waitForSession()
    }

    @When("^活动被重建$")
    fun activityIsRecreated() {
        composeRuleHolder.composeRule.activityRule.scenario
            .recreate()
        composeRuleHolder.composeRule.waitForIdle()
    }

    @When("^设备方向改变$")
    fun deviceConfigurationChangesOrientation() {
        // 条件等待方向真的变过去再变回来：固定睡眠既可能在慢设备上没等到
        // 配置变更就切回（等于没测），又在快设备上白等。
        composeRuleHolder.composeRule.activityRule.scenario.onActivity { activity ->
            activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_USER_LANDSCAPE
        }
        awaitOrientation(Configuration.ORIENTATION_LANDSCAPE)
        composeRuleHolder.composeRule.activityRule.scenario.onActivity { activity ->
            activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_USER_PORTRAIT
        }
        awaitOrientation(Configuration.ORIENTATION_PORTRAIT)
    }

    /** 等 Activity 的当前配置方向变为 [expected]，超时大声失败。 */
    private fun awaitOrientation(expected: Int) {
        val reached =
            UxTestUtils.pollUntilTrue(timeoutMs = 10_000, intervalMs = 100) {
                var orientation = Configuration.ORIENTATION_UNDEFINED
                composeRuleHolder.composeRule.activityRule.scenario.onActivity { activity ->
                    orientation = activity.resources.configuration.orientation
                }
                orientation == expected
            }
        check(reached != null) { "方向未在 10s 内变为 $expected" }
    }

    @Then("^终端界面仍显示$")
    fun terminalScreenIsStillDisplayed() {
        composeRuleHolder.composeRule.waitForTerminalScreenNode(15_000)
        composeRuleHolder.composeRule.assertTerminalScreenDisplayed()
    }

    @Then("^会话仍可用$")
    fun sessionIsStillFunctional() {
        composeRuleHolder.composeRule.waitForSession()
        composeRuleHolder.composeRule.assertTerminalScreenDisplayed()
    }

    @Then("^会话不间断继续$")
    fun sessionContinuesWithoutInterruption() {
        composeRuleHolder.composeRule.waitForTerminalScreenNode(10_000)
        composeRuleHolder.composeRule.onNodeWithTag("ModifierBar").assertIsDisplayed()
    }
}
