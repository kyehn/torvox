package terminal.emulator.cucumber.steps

import android.view.KeyEvent
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import io.cucumber.java.en.Then
import io.cucumber.java.en.When
import terminal.emulator.R
import terminal.emulator.appString
import terminal.emulator.assertTerminalScreenDisplayed
import terminal.emulator.cucumber.ComposeRuleHolder
import terminal.emulator.openDrawer
import terminal.emulator.probeAssertion
import terminal.emulator.util.runCatchingCancellable
import terminal.emulator.waitForSettingsScreen
import terminal.emulator.waitForTerminalScreenNode
import javax.inject.Inject

class NavigationSteps
@Inject
constructor(private val composeRuleHolder: ComposeRuleHolder) {
    @When("^按下返回键$")
    fun backButtonIsPressed() {
        composeRuleHolder.composeRule.activityRule.scenario.onActivity { activity ->
            activity.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_BACK))
            activity.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_BACK))
        }
        composeRuleHolder.composeRule.waitForIdle()
    }

    @When("^打开会话抽屉$")
    fun userOpensSessionDrawer() {
        composeRuleHolder.composeRule.openDrawer()
    }

    @When("^关闭抽屉$")
    fun userClosesDrawer() {
        composeRuleHolder.composeRule.activityRule.scenario.onActivity { activity ->
            activity.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_BACK))
            activity.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_BACK))
        }
        composeRuleHolder.composeRule.waitForIdle()
    }

    @When("^从抽屉进入设置$")
    fun navigatesToSettingsFromDrawer() {
        val rule = composeRuleHolder.composeRule
        // 先直点再兜底，与 TestUtils.openSettings 一致，应对 CI 慢设备。
        // 抽屉内容在关闭时仍被组合，直点常常一步到位。
        val directClickSucceeded =
            runCatchingCancellable {
                rule.onNodeWithTag("SettingsButton", useUnmergedTree = true).performClick()
                rule.waitForIdle()
                val probeDeadline = System.currentTimeMillis() + 8000
                while (System.currentTimeMillis() < probeDeadline) {
                    val visible =
                        probeAssertion {
                            rule
                                .onNodeWithTag("SettingsScreen", useUnmergedTree = true)
                                .assertIsDisplayed()
                        }
                    if (visible) return@runCatchingCancellable true
                    Thread.sleep(200)
                }
                false
            }.getOrDefault(false)
        if (directClickSucceeded) {
            rule.waitForSettingsScreen(timeoutMs = 60_000)
            return
        }
        val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
        val uiDirect =
            runCatchingCancellable {
                if (device.wait(Until.hasObject(By.text(appString(R.string.settings_button))), 5000)) {
                    device.findObject(By.text(appString(R.string.settings_button)))?.click()
                    rule.waitForIdle()
                    // 条件等待设置页出现（超时抛错被 runCatching 收为判否，
                    // 走后续重试），而非固定睡 500ms 后单次 probe。
                    rule.waitUntil(timeoutMillis = 5_000) {
                        probeAssertion {
                            rule
                                .onNodeWithTag("SettingsScreen", useUnmergedTree = true)
                                .assertIsDisplayed()
                        } || device.hasObject(By.text(appString(R.string.font_family)))
                    }
                    true
                } else {
                    false
                }
            }.getOrDefault(false)
        if (uiDirect) {
            rule.waitForSettingsScreen(timeoutMs = 60_000)
            return
        }
        var settingsReached = false
        repeat(3) {
            rule.openDrawer()
            if (device.wait(Until.hasObject(By.text(appString(R.string.settings_button))), 10_000)) {
                device.findObject(By.text(appString(R.string.settings_button)))?.click()
            } else if (device.wait(Until.hasObject(By.desc(appString(R.string.settings_button))), 10_000)) {
                device.findObject(By.desc(appString(R.string.settings_button)))?.click()
            } else if (device.wait(Until.hasObject(By.res("SettingsButton")), 10_000)) {
                device.findObject(By.res("SettingsButton"))?.click()
            }
            rule.waitForIdle()
            // waitForSettingsScreen 本身就是条件等待，前置固定睡眠纯属白等。
            settingsReached =
                runCatchingCancellable {
                    rule.waitForSettingsScreen(timeoutMs = 15_000)
                    true
                }.getOrDefault(false) ||
                device.hasObject(By.text(appString(R.string.font_family))) ||
                device.hasObject(By.res("SettingsScreen"))
            if (settingsReached) return@repeat
            Thread.sleep(1000)
        }
        if (!settingsReached) {
            rule.waitForSettingsScreen(timeoutMs = 60_000)
        }
    }

    @Then("^抽屉已显示$")
    fun drawerIsDisplayed() {
        composeRuleHolder.composeRule
            .onNodeWithTag("SessionDrawer", useUnmergedTree = true)
            .assertIsDisplayed()
    }

    @Then("^终端界面完全可见$")
    fun terminalScreenIsFullyVisible() {
        composeRuleHolder.composeRule.waitForTerminalScreenNode(5_000)
        composeRuleHolder.composeRule.assertTerminalScreenDisplayed()
    }

    @Then("^设置界面已显示$")
    fun settingsScreenIsDisplayed() {
        composeRuleHolder.composeRule
            .onNodeWithTag("SettingsScreen", useUnmergedTree = true)
            .assertIsDisplayed()
    }
}
