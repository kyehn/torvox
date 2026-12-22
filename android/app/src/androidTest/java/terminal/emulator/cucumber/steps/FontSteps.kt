package terminal.emulator.cucumber.steps

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import io.cucumber.java.en.Then
import io.cucumber.java.en.When
import terminal.emulator.R
import terminal.emulator.appString
import terminal.emulator.cucumber.ComposeRuleHolder
import terminal.emulator.openSettings
import terminal.emulator.openSettingsPage
import javax.inject.Inject

class FontSteps
@Inject
constructor(private val composeRuleHolder: ComposeRuleHolder) {
    @When("^打开设置$")
    fun userOpensSettings() {
        composeRuleHolder.composeRule.openSettings()
    }

    @When("^更改字体$")
    fun changesFontFamily() {
        composeRuleHolder.composeRule
            .onNodeWithTag("SettingsScreen", useUnmergedTree = true)
            .assertIsDisplayed()
        composeRuleHolder.composeRule.openSettingsPage("SettingsRow_Appearance")
        // 字体设置项在小屏设备上位于首屏下方，必须先滚动到标题再断言，
        // 否则 onNodeWithText 会因节点不在视口内而断言失败。
        composeRuleHolder.composeRule
            .onNodeWithTag("SettingsLazyColumn", useUnmergedTree = true)
            .performScrollToNode(hasText(appString(R.string.font_family)))
        composeRuleHolder.composeRule.onNodeWithText(appString(R.string.font_family)).performScrollTo()
        composeRuleHolder.composeRule.onNodeWithText(appString(R.string.font_family)).assertIsDisplayed()
        // 只有一个主字体选择器（粗体/斜体跟随主字体，无独立设置）。
        composeRuleHolder.composeRule
            .onNodeWithTag("FontFamilySelector", useUnmergedTree = true)
            .performScrollTo()
        composeRuleHolder.composeRule
            .onNodeWithTag("FontFamilySelector", useUnmergedTree = true)
            .performClick()
        composeRuleHolder.composeRule.waitForIdle()
    }

    @Then("^字体选择器已打开且无错误$")
    fun fontPickerOpensWithoutError() {
        // 点击选择器应无崩溃地打开字体选择对话框（标题“选择字体”）。
        composeRuleHolder.composeRule.onNodeWithText(
            appString(R.string.select_font_family),
            useUnmergedTree = true,
        ).assertIsDisplayed()
    }
}
