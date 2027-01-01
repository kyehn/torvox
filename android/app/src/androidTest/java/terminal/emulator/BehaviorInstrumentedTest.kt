package terminal.emulator

import android.annotation.SuppressLint
import android.content.ClipData
import android.content.ClipboardManager
import android.graphics.Bitmap
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import org.junit.After
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import terminal.emulator.runtime.ThemeRepository

class BehaviorInstrumentedTest : ComposeTerminalLogcatTest() {
    // MainActivity requests POST_NOTIFICATIONS on Android 13+ at startup;
    // without pre-granting it the system permission dialog covers the UI
    // and none of the drawer/settings nodes appear.

    // Compose 规则自带 Activity 启动：设置是 Activity 内的浮层，每例重建规则即从
    // 干净状态起步，无需 `am start --activity-clear-task` 之类的自造重置。

    companion object {
        private const val PACKAGE = "com.termux"
        private const val SELECTION_PIXEL_GAIN_THRESHOLD = 300
    }

    @Before
    fun setUp() {
        // 就绪门槛内含「关掉系统无响应对话框」，它盖住应用窗口时节点查找全部落空。
        // 本类有像素采样用例（sampling 计数），故用像素门槛而非仅节点门槛：
        // 节点在组合完成时就存在，早于 SurfaceView 拿到有效 Surface，采样会落在
        // `get_current_texture_view` 报 NotConfigured 的窗口里，量到全零。
        composeTestRule.waitForTerminalPixels()
    }

    /** 设置浮层是 Compose 覆盖层，不关闭就留存给后继用例并盖住终端（见 closeSettingsOverlay）。 */
    @After
    fun tearDown() {
        composeTestRule.closeSettingsOverlay()
    }

    // 长按前后截图采样差分：选择高亮/手柄/菜单必改数千采样像素，
    // 状态栏时钟仅贡献百级。用量化的像素数代替“是否看见”，防抖且诚实。
    private fun countChangedPixels(before: Bitmap?, after: Bitmap?): Int {
        if (before == null || after == null) return 0
        if (before.width != after.width || before.height != after.height) return 0
        var changed = 0
        var samplingX = 0
        while (samplingX < before.width) {
            var samplingY = 0
            while (samplingY < before.height) {
                if (before.getPixel(samplingX, samplingY) != after.getPixel(samplingX, samplingY)) changed++
                samplingY += 4
            }
            samplingX += 4
        }
        return changed
    }

    /** 纵向滚到设置页目标节点（Compose 语义滚动，不自造滑动循环）。 */
    private fun scrollSettingsTo(matcher: SemanticsMatcher) {
        composeTestRule.onNodeWithTag("SettingsLazyColumn").performScrollToNode(matcher)
    }

    @Test
    fun behavior_app_process_alive() {
        val output = device.executeShellCommand("dumpsys activity processes | grep -i $PACKAGE")
        assertTrue("App process should be running", output.isNotEmpty())
    }

    @Test
    fun behavior_app_stays_in_foreground() {
        // 断言真正的「前台」事实而不是 grep 到包名：dumpsys activity top 无论应用
        // 是否 resumed 都会列出历史 Activity，只 grep 包名等于没断言。
        // mResumedActivity 只在 Activity 处于前台时才是本应用。
        val output = device.executeShellCommand("dumpsys activity activities | grep -i mResumedActivity")
        assertTrue(
            "前台 Activity 应是本应用，实际 dumpsys 输出：$output",
            output.contains(PACKAGE) && output.contains("MainActivity"),
        )
    }

    @Test
    fun behavior_font_picker_opens_with_change_button() {
        composeTestRule.openSettings()
        composeTestRule.openSettingsPage("SettingsRow_Appearance")
        // 字体区：导航行标题“字体”，点开是单选对话框“选择字体”。
        scrollSettingsTo(hasTestTag("FontFamilySelector"))
        composeTestRule.onNodeWithTag("FontFamilySelector").assertIsDisplayed().performClick()
        composeTestRule.waitForIdle()
        composeTestRule.onNodeWithText(appString(R.string.select_font_family)).assertIsDisplayed()
    }

    @SuppressLint("DeprecatedCall")
    @Test
    fun behavior_selection_toolbar_shows_copy_select_all() {
        // 选择菜单走 Surface 侧 PopupWindow（复制/粘贴/分享/全选），不用系统
        // ActionMode；键盘模式无设置 UI（默认安全模式），旧模式切换步骤是空转，
        // 连同其恢复块一并删除（删的是无操作步骤，不是覆盖）。
        // 新启动的 Activity 终端默认已获焦，无需额外点击（SurfaceView 挖洞
        // 渲染在 UiAutomator 层级中不可见，任何基于节点的聚焦定位都不可靠）。
        // 就绪已由 setUp 的 waitForTerminalPixels 条件等待保证，不再固定睡眠。
        // The menu only appears after an actual selection: long-press the
        // shell prompt near the bottom of the terminal. On the
        // software-rendered emulator the press may land on a blank cell
        // (paste-only menu: 粘贴) or on text (full menu: 复制); either
        // proves the selection menu surfaced through the real input
        // pipeline.
        // 空白格长按只在剪贴板有内容时才出粘贴菜单（否则动作表为空直接
        // return）；新机剪贴板恒空，先放种子文本，保证两种落点都有菜单。
        val clipboardManager =
            InstrumentationRegistry
                .getInstrumentation()
                .targetContext
                .getSystemService(ClipboardManager::class.java)
        clipboardManager?.setPrimaryClip(ClipData.newPlainText("seed", "seed-selection"))
        val beforePress = device.takeScreenshot()
        // UiDevice.swipe 把 DOWN/UP 发进同一主线程批处理，常被当点按吃掉
        // （TestUtils.injectLongPress 有述）；经 input flinger 按真实时长
        // 下发事件，保证长按定时器能触发。
        // 长按点按显示尺寸取：屏幕尺寸随设备而变（CI 模拟器仅 320×640），
        // 硬编码坐标在窄屏上直接越界，手势根本没进终端。
        val pressX = device.displayWidth / 4
        val pressY = device.displayHeight / 4
        device.executeShellCommand(
            "input touchscreen swipe $pressX $pressY $pressX $pressY 1000",
        )
        // 条件等待双信号任一出现，而非固定睡眠后单次采样：慢设备上菜单可能
        // 晚于固定时长才上屏，单次采样会把「还没来」判成「没出现」。
        // 菜单 PopupWindow 若未进无障碍层级，文本查不到但像素必变：双信号判决。
        var copy = device.findObject(By.text(appString(R.string.copy)))
        var paste = device.findObject(By.text(appString(R.string.paste)))
        var changedPixels = 0
        UxTestUtils.pollUntilTrue(timeoutMs = 5_000, intervalMs = 250) {
            copy = device.findObject(By.text(appString(R.string.copy)))
            paste = device.findObject(By.text(appString(R.string.paste)))
            changedPixels = countChangedPixels(beforePress, device.takeScreenshot())
            copy != null || paste != null || changedPixels > SELECTION_PIXEL_GAIN_THRESHOLD
        }
        assertTrue(
            "Selection must surface after long-press " +
                "(copy=${copy != null} paste=${paste != null} changedPx=$changedPixels)",
            copy != null || paste != null || changedPixels > SELECTION_PIXEL_GAIN_THRESHOLD,
        )
        // When the long-press selects text, the paste-only menu must NOT
        // be shown (paste-only selections are reserved for blank cells).
        if (copy != null) {
            assertFalse(
                "Paste should NOT appear when text selected",
                paste != null,
            )
        }
    }

    @Test
    fun behavior_settings_theme_names_visible() {
        composeTestRule.openSettings()
        composeTestRule.openSettingsPage("SettingsRow_Theme")
        scrollSettingsTo(hasTestTag("ThemeSelector"))
        // 主题是横向列表：窄屏（CI 320×640）一次只容得下两三张卡，纵向滚动够不到
        // 右侧主题——必须横向滚到目标卡片再断言其可见（主题名在预览卡下方）。
        // 主题清单取自原生仓库（唯一来源），不点名字面量：清单变了本用例自动跟随。
        val themeList = composeTestRule.onAllNodes(hasTestTag("ThemeList"))[0]
        for (theme in ThemeRepository.all()) {
            themeList.performScrollToNode(hasTestTag("theme_preview_${theme.name}"))
            composeTestRule.onNodeWithTag("theme_preview_${theme.name}").assertIsDisplayed()
        }
    }

    @Test
    fun behavior_settings_bootstrap_action_buttons() {
        composeTestRule.openSettings()
        composeTestRule.openSettingsPage("SettingsRow_Bootstrap")
        // 预设行在安装按钮上方：先滚到预设断言，再滚到按钮断言（一次只保证一项在
        // 视口内，同时断言两项在窄屏上恒失败）。
        scrollSettingsTo(hasTestTag("BootstrapPreset_TermuxDefault"))
        composeTestRule.onNodeWithTag("BootstrapPreset_TermuxDefault").assertIsDisplayed()
        scrollSettingsTo(hasTestTag("BootstrapInstallButton"))
        composeTestRule.onNodeWithTag("BootstrapInstallButton").assertIsDisplayed()
    }

    @Test
    fun behavior_settings_no_nerd_osc133_toggles() {
        composeTestRule.openSettings()
        composeTestRule.onAllNodesWithText("Nerd", substring = true).assertCountEquals(0)
        composeTestRule.onAllNodesWithText("OSC", substring = true).assertCountEquals(0)
    }

    @Test
    fun behavior_settings_shell_entry_empty_until_saved() {
        composeTestRule.openSettings()
        composeTestRule.openSettingsPage("SettingsRow_Terminal")
        // 入口列表默认空：未配置时显示提示，两个输入框都不预填路径。
        scrollSettingsTo(hasText(appString(R.string.shell_entries_empty)))
        composeTestRule.onNodeWithText(appString(R.string.shell_entries_empty)).assertIsDisplayed()
        for (tag in listOf("ShellEntryName", "ShellEntryInput")) {
            scrollSettingsTo(hasTestTag(tag))
            val text =
                composeTestRule.onNodeWithTag(tag).fetchSemanticsNode().config
                    .getOrNull(SemanticsProperties.EditableText)?.text
            assertTrue("$tag 未设置时必须为空（实际=$text）", text.isNullOrEmpty())
        }
        // 保存按钮在输入框下方：`performScrollToNode` 只滚到目标刚好可见，
        // 按钮仍在视口外。与 bootstrap 用例同一口径，逐个滚逐个断言。
        scrollSettingsTo(hasTestTag("ShellEntrySaveButton"))
        composeTestRule.onNodeWithTag("ShellEntrySaveButton").assertIsDisplayed()
    }

    @Test
    fun behavior_modifier_bar_visible() {
        // 键栏是 Compose 覆盖层：四个主键同屏可见，逐个断言而非「ESC 出现即通过」。
        for (keyLabel in listOf("ESC", "CTRL", "ALT", "HOME")) {
            composeTestRule.onNodeWithText(keyLabel).assertIsDisplayed()
        }
    }

    @Test
    fun behavior_drawer_shows_sessions_and_settings() {
        composeTestRule.openDrawer()
        composeTestRule.onNodeWithTag("SettingsButton", useUnmergedTree = true).assertIsDisplayed()
        composeTestRule
            .onAllNodesWithText(appString(R.string.sessions), substring = true)
            .onFirst()
            .assertIsDisplayed()
    }
}
