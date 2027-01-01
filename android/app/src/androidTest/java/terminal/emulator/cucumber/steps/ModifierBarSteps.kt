package terminal.emulator.cucumber.steps

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import io.cucumber.java.en.Given
import io.cucumber.java.en.Then
import io.cucumber.java.en.When
import terminal.emulator.UxTestUtils
import terminal.emulator.cucumber.ComposeRuleHolder
import terminal.emulator.probeAssertion
import javax.inject.Inject

class ModifierBarSteps
@Inject
constructor(private val composeRuleHolder: ComposeRuleHolder) {
    companion object {
        // 跨场景共享 activity，CTRL 可能被之前场景留在 armed 态：归一到关闭态
        // 再断言切换，上限内仍未关闭则大声失败（不断言掩盖真坏）。
        private const val TOGGLE_NORMALIZE_MAX_TAPS = 3
    }

    @Given("^CTRL 键处于关闭态$")
    fun ctrlKeyStartsOff() {
        val rule = composeRuleHolder.composeRule
        repeat(TOGGLE_NORMALIZE_MAX_TAPS) {
            if (probeAssertion { rule.onNodeWithTag("Key_CTRL").assertIsNotSelected() }) return
            rule.onNodeWithTag("Key_CTRL").performClick()
            rule.waitForIdle()
        }
        rule.onNodeWithTag("Key_CTRL").assertIsNotSelected()
    }

    @Then("^修饰键栏显示 ESC TAB CTRL ALT HOME END PGUP PGDN 按键$")
    fun modifierBarShowsAllKeys() {
        composeRuleHolder.composeRule.onNodeWithTag("ModifierBar").assertIsDisplayed()
        composeRuleHolder.composeRule.onNodeWithTag("Key_ESC").assertIsDisplayed()
        composeRuleHolder.composeRule.onNodeWithTag("Key_TAB").assertIsDisplayed()
        composeRuleHolder.composeRule.onNodeWithTag("Key_CTRL").assertIsDisplayed()
        composeRuleHolder.composeRule.onNodeWithTag("Key_ALT").assertIsDisplayed()
        composeRuleHolder.composeRule.onNodeWithTag("Key_HOME").assertIsDisplayed()
        composeRuleHolder.composeRule.onNodeWithTag("Key_END").assertIsDisplayed()
        composeRuleHolder.composeRule.onNodeWithTag("Key_PGUP").assertIsDisplayed()
        composeRuleHolder.composeRule.onNodeWithTag("Key_PGDN").assertIsDisplayed()
    }

    @When("^轻触 CTRL 键$")
    fun ctrlKeyIsTapped() {
        composeRuleHolder.composeRule.onNodeWithTag("Key_CTRL").performClick()
        composeRuleHolder.composeRule.waitForIdle()
    }

    @When("^双击 CTRL 键$")
    fun ctrlKeyIsTappedTwice() {
        val rule = composeRuleHolder.composeRule
        // 双击 = 两次点按：第一次选中，第二次取消选中。
        // 两次 performClick 之间等选中态落定（waitForIdle 不等重组），
        // 落定后直接点第二次：产品已修偷 Once 的 bug，此处不再重试。
        // 双击前先让 shell 吐出可观测输出：若 PTY 桥尚未就绪（会话孵化中），
        // 先等就绪再点——之前失败的真正面目可能是桥未就绪时点击被吞，
        // 而非手势竞态。用输出存在性做可观测门禁，大声失败。
        // 注意：cucumber 规则是 v2 createAndroidComposeRule，没有
        // activityRule 字段（那是 v1 API），直接用 activity 拿桥。
        // 写一次探针后条件轮询重读终端文本：旧写法写后立刻读文本、固定睡
        // 500ms 再查那份旧快照——睡多久都不会让快照出现回显，只能靠下一轮
        // 重写时读到上一轮的回显，白等且多写一轮。
        var echoed = false
        val deadline = System.currentTimeMillis() + 15000
        while (!echoed && System.currentTimeMillis() < deadline) {
            val latch = java.util.concurrent.CountDownLatch(1)
            rule.activity.runOnUiThread {
                rule.activity.terminalViewModel.runtime.bridge()
                    ?.writeToPty("echo CTRL_PROBE\n".toByteArray(Charsets.UTF_8))
                latch.countDown()
            }
            latch.await(5, java.util.concurrent.TimeUnit.SECONDS)
            echoed =
                UxTestUtils.pollUntilTrue(timeoutMs = 2_000, intervalMs = 50) {
                    var bridgeText: String? = null
                    val readLatch = java.util.concurrent.CountDownLatch(1)
                    rule.activity.runOnUiThread {
                        bridgeText =
                            rule.activity.terminalViewModel.runtime.bridge()?.getTerminalText()
                        readLatch.countDown()
                    }
                    readLatch.await(5, java.util.concurrent.TimeUnit.SECONDS)
                    bridgeText?.contains("CTRL_PROBE") == true
                } != null
        }
        check(echoed) { "shell 无回显，桥未就绪" }
        rule.onNodeWithTag("Key_CTRL").performClick()
        rule.waitUntil(timeoutMillis = 5000) {
            probeAssertion { rule.onNodeWithTag("Key_CTRL").assertIsSelected() }
        }
        rule.onNodeWithTag("Key_CTRL").performClick()
        rule.waitForIdle()
    }

    @Then("^CTRL 键呈选中态$")
    fun ctrlKeyTogglesAppearance() {
        composeRuleHolder.composeRule.onNodeWithTag("Key_CTRL").assertIsSelected()
    }

    @Then("^CTRL 键恢复默认态$")
    fun ctrlKeyReturnsToDefaultAppearance() {
        composeRuleHolder.composeRule.onNodeWithTag("Key_CTRL").assertIsNotSelected()
    }
}
