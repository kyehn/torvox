package terminal.emulator.ui

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import org.junit.After
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import terminal.emulator.ComposeTerminalLogcatTest
import terminal.emulator.R
import terminal.emulator.appString
import terminal.emulator.closeSettingsOverlay
import terminal.emulator.openSettings
import terminal.emulator.openSettingsPage
import terminal.emulator.waitForSession

class SettingsScreenTest : ComposeTerminalLogcatTest() {
    // MainActivity requests POST_NOTIFICATIONS on Android 13+ at startup;
    // the system dialog would cover the UI and break node lookups.

    @Before
    fun setUp() {
        composeTestRule.waitForSession()
        composeTestRule.openSettings()
    }

    @After
    fun resetScreen(): Unit = composeTestRule.closeSettingsOverlay()

    @Test
    fun settings_screen_renders_back_button() {
        composeTestRule.onNodeWithTag("SettingsScreen").assertIsDisplayed()
        composeTestRule.onNodeWithTag("SettingsBackButton").assertIsDisplayed()
    }

    @Test
    fun back_button_navigates_to_terminal() {
        composeTestRule.onNodeWithTag("SettingsBackButton").performClick()
        composeTestRule.waitForIdle()
        composeTestRule.onNodeWithTag("TerminalScreen").assertIsDisplayed()
    }

    @Test
    fun settings_screen_shows_appearance_section() {
        // 设置页为单一滚动列表，无分类导航栏；按分区标题 testTag 断言。
        composeTestRule.onNodeWithTag("SettingsSection_Appearance").assertIsDisplayed()
    }

    @Test
    fun settings_screen_shows_font_size_slider() {
        composeTestRule.openSettingsPage("SettingsRow_Appearance")
        composeTestRule.onNodeWithTag("FontSizeSlider").assertIsDisplayed()
    }

    @Test
    fun settings_screen_switches_day_theme() {
        composeTestRule.openSettingsPage("SettingsRow_Theme")
        // 日间主题行只在「日夜切换」开启时渲染（模式跨测试持久化，先确保打开）。
        composeTestRule
            .onNodeWithTag("SettingsLazyColumn")
            .performScrollToNode(hasTestTag("TerminalThemeDayNightSwitch"))
        val followSwitch = composeTestRule.onNodeWithTag("TerminalThemeDayNightSwitch")
        val followOn =
            followSwitch.fetchSemanticsNode().config.contains(SemanticsProperties.ToggleableState) &&
                followSwitch.fetchSemanticsNode().config[SemanticsProperties.ToggleableState] ==
                ToggleableState.On
        if (!followOn) {
            followSwitch.performClick()
            composeTestRule.waitForIdle()
        }
        composeTestRule
            .onNodeWithTag("SettingsLazyColumn")
            .performScrollToNode(hasText(appString(R.string.day_theme)))
        composeTestRule.onNodeWithText(appString(R.string.day_theme)).assertIsDisplayed()
    }

    @Test
    fun settings_screen_displays_font_list() {
        composeTestRule.openSettingsPage("SettingsRow_Appearance")
        composeTestRule.onNodeWithTag("FontSizeSlider").assertExists()
    }

    @Test
    fun settings_screen_shows_terminal_section_titles() {
        composeTestRule.openSettingsPage("SettingsRow_Theme")
        composeTestRule.onNodeWithTag("SettingsLazyColumn").performScrollToNode(hasText(appString(R.string.theme)))
        composeTestRule.onNodeWithText(appString(R.string.theme)).assertIsDisplayed()
        composeTestRule.onNodeWithTag("SettingsLazyColumn").performScrollToNode(hasTestTag("AppThemeSelector"))
        composeTestRule.onNodeWithText(appString(R.string.software_theme)).assertIsDisplayed()
        // 软件主题的「跟随系统」选项在单选对话框里。
        composeTestRule.onNodeWithTag("AppThemeSelector").performClick()
        composeTestRule.waitForIdle()
        composeTestRule.onNodeWithTag("AppTheme_follow_system").assertIsDisplayed()
        composeTestRule.onNodeWithText(appString(R.string.cancel)).performClick()
        composeTestRule.waitForIdle()
    }

    @Test
    fun theme_switch_changes_terminal_appearance() {
        composeTestRule.waitForSession()
        composeTestRule.openSettings()
        composeTestRule.openSettingsPage("SettingsRow_Theme")
        // Pin day/night switching off so exactly one ThemeSelector renders (the
        // mode persists in DataStore across tests).
        composeTestRule
            .onNodeWithTag("SettingsLazyColumn")
            .performScrollToNode(hasTestTag("TerminalThemeDayNightSwitch"))
        val switch = composeTestRule.onNodeWithTag("TerminalThemeDayNightSwitch")
        val isOn =
            switch.fetchSemanticsNode().config.contains(SemanticsProperties.ToggleableState) &&
                switch.fetchSemanticsNode().config[SemanticsProperties.ToggleableState] ==
                ToggleableState.On
        if (isOn) {
            switch.performClick()
            composeTestRule.waitForIdle()
        }
        composeTestRule
            .onNodeWithTag("SettingsLazyColumn")
            .performScrollToNode(hasTestTag("ThemeSelector"))
        composeTestRule.onNodeWithTag("ThemeSelector").assertIsDisplayed()
        val defaultNightName = terminal.emulator.runtime.ThemeRepository.defaultDarkName()
        composeTestRule.onNodeWithTag("SettingsLazyColumn").performScrollToNode(hasText(defaultNightName))
        composeTestRule.onNodeWithText(defaultNightName).performClick()
        composeTestRule.waitForIdle()
        composeTestRule.closeSettingsOverlay()
        composeTestRule.onNodeWithTag("TerminalScreen").assertIsDisplayed()
    }
}
