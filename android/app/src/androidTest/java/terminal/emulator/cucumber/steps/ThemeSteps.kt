package terminal.emulator.cucumber.steps

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import io.cucumber.java.en.Then
import io.cucumber.java.en.When
import org.junit.Assert.assertTrue
import terminal.emulator.assertTerminalScreenDisplayed
import terminal.emulator.closeSettingsOverlay
import terminal.emulator.cucumber.ComposeRuleHolder
import terminal.emulator.openSettingsPage
import terminal.emulator.runtime.ThemeRepository
import terminal.emulator.waitForSession
import terminal.emulator.waitForTerminalScreenNode
import javax.inject.Inject

class ThemeSteps
@Inject
constructor(private val composeRuleHolder: ComposeRuleHolder) {
    // 跨场景共享的胶水实例会常驻，字段只在同一场景的当/那么之间传递。
    private var selectedThemeName: String? = null

    private fun currentThemeNames(): Triple<String, String, String> {
        var names = Triple("", "", "")
        composeRuleHolder.composeRule.activityRule.scenario.onActivity { activity ->
            val settings = activity.terminalViewModel.settings.value
            names = Triple(settings.themeName, settings.dayThemeName, settings.nightThemeName)
        }
        return names
    }

    @When("^用户选择另一个主题$")
    fun userSelectsDifferentTheme() {
        val before = currentThemeNames()
        // 选一个当前未使用的内置主题，保证点下去一定是“切换”而非原地确认。
        val target =
            listOf("catppuccin_mocha", "dracula_plus").firstOrNull {
                it != before.first && it != before.second && it != before.third
            } ?: "catppuccin_mocha"
        selectedThemeName = target
        composeRuleHolder.composeRule.openSettingsPage("SettingsRow_Theme")
        composeRuleHolder.composeRule
            .onNodeWithTag("SettingsLazyColumn", useUnmergedTree = true)
            .performScrollToNode(hasTestTag("ThemeSelector"))
        composeRuleHolder.composeRule.waitUntil(timeoutMillis = 5000) {
            try {
                composeRuleHolder.composeRule
                    .onNodeWithText(target, useUnmergedTree = true)
                    .assertIsDisplayed()
                true
            } catch (_: AssertionError) {
                false
            }
        }
        composeRuleHolder.composeRule
            .onNodeWithText(target, useUnmergedTree = true)
            .performClick()
        composeRuleHolder.composeRule.waitForIdle()
    }

    @Then("^终端主题变为所选主题$")
    fun terminalThemeUpdates() {
        val target = checkNotNull(selectedThemeName) { "主题切换步骤未记录所选主题" }
        selectedThemeName = null
        val after = currentThemeNames()
        assertTrue(
            "点击 $target 后主题状态应变为该主题，实际 $after",
            after.first == target || after.second == target || after.third == target,
        )
        composeRuleHolder.composeRule.closeSettingsOverlay()
        composeRuleHolder.composeRule.waitForTerminalScreenNode(5_000)
        composeRuleHolder.composeRule.assertTerminalScreenDisplayed()
    }

    @Then("^终端应用的是有效内置主题$")
    fun appliedThemeIsValidBuiltIn() {
        composeRuleHolder.composeRule.waitForSession()
        val validNames = ThemeRepository.all().map { it.name }.toSet()
        val current = currentThemeNames()
        assertTrue(
            "当前主题应为有效内置主题，实际 $current",
            current.first in validNames && current.second in validNames && current.third in validNames,
        )
        composeRuleHolder.composeRule
            .onNodeWithTag("TerminalScreen", useUnmergedTree = true)
            .assertIsDisplayed()
    }
}
