package terminal.emulator

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import org.junit.After
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import terminal.emulator.bridge.NativeBridge

/**
 * 字体族设置：选择器入口、对话框列表、以及选定后应用成功。
 *
 * 字体族是**持久化设置**，选错一次即污染同一次运行内的全部后继用例：单元格宽度
 * 随主字体变化（实测 Droid Sans Mono 8.40px ↔ MapleMono NF CN 12.42px），网格
 * 列数随之从 38 掉到 25，所有按网格坐标断言的用例集体漂移。故 [tearDown] 必须
 * 还原族名——缺失还原时失败只出现在 CI 整类连跑，本地单跑恒绿。
 */
class FontSwitchInstrumentedTest : ComposeTerminalLogcatTest() {

    private var originalFamily = ""

    @Before
    fun setUp() {
        composeTestRule.waitForSession()
        var family = ""
        composeTestRule.activityRule.scenario.onActivity { activity: MainActivity ->
            family = activity.terminalViewModel.settings.value.fontFamily
        }
        originalFamily = family
    }

    @After
    fun tearDown() {
        composeTestRule.closeSettingsOverlay()
        composeTestRule.activityRule.scenario.onActivity { activity: MainActivity ->
            activity.terminalViewModel.setFontFamily(originalFamily)
        }
    }

    /** 字体选择器入口：设置页滚动到该节点后点击。 */
    private fun openFontPicker() {
        composeTestRule.openSettings()
        composeTestRule.openSettingsPage("SettingsRow_Appearance")
        composeTestRule.onNodeWithTag("SettingsLazyColumn")
            .performScrollToNode(hasTestTag("FontFamilySelector"))
        composeTestRule.onNodeWithTag("FontFamilySelector").performClick()
        composeTestRule.waitForIdle()
    }

    @Test
    fun settings_shows_font_family_section() {
        composeTestRule.openSettings()
        composeTestRule.openSettingsPage("SettingsRow_Appearance")
        composeTestRule.onNodeWithTag("SettingsLazyColumn")
            .performScrollToNode(hasTestTag("FontFamilySelector"))
        composeTestRule.onNodeWithTag("FontFamilySelector").assertIsDisplayed()
        composeTestRule.onNodeWithText(appString(R.string.font_family)).assertIsDisplayed()
    }

    @Test
    fun font_change_opens_dialog_without_file_picker() {
        openFontPicker()
        composeTestRule.onNodeWithText(appString(R.string.select_font_family)).assertIsDisplayed()
        // 列表即字体库本身（原生公开 API），不写死族名：模拟器镜像的字体清单随
        // 版本变，写死即环境耦合的脆弱断言。
        val families = checkNotNull(NativeBridge.listFontFamilies()) { "字体库必须非空" }
        check(families.isNotEmpty()) { "字体库必须非空（fonts.xml 不可读时产品已崩溃退出）" }
        // DESIGN: 字体列表不提供“从文件加载”选项，故对话框里的每一条都必须是字体库
        // 里的族名：多出来的条目就是设计禁止的加载入口。原先断言一个中文字面量“不存在”，
        // 而产品里根本没有这个串——该断言在任何语言下都恒真，等于没断言。
        val dialogTexts = fontPickerTexts().filter { it.isNotBlank() }
        val foreign = dialogTexts.filterNot { it in families }
        assertTrue("字体选择器只许列出字体库里的族，实际多出：$foreign", foreign.isEmpty())
        assertTrue(
            "字体库首项必须出现在选择器里：${families.first()}",
            families.first() in dialogTexts,
        )
    }

    /**
     * 选择器列表内的文本。
     *
     * testTag 挂在列表（LazyColumn）上而非整个对话框，故这里只取列表内的项，
     * 不含对话框标题与取消按钮。
     */
    private fun fontPickerTexts(): List<String> = composeTestRule
        .onAllNodes(hasAnyAncestor(hasTestTag("FontPickerDialog")), useUnmergedTree = true)
        .fetchSemanticsNodes()
        .map { node -> node.config.getOrNull(SemanticsProperties.Text)?.joinToString("") ?: "" }

    @Test
    fun font_select_applies_selected_family() {
        openFontPicker()
        val families = checkNotNull(NativeBridge.listFontFamilies()) { "字体库必须非空" }
        val target =
            families.firstOrNull { it != originalFamily }
                ?: throw AssertionError("字体库必须含非当前族以验证切换")
        // 限定在选择器列表内定位：设置页那一行也显示族名，不限定就会命中两个节点。
        composeTestRule
            .onNode(hasText(target) and hasAnyAncestor(hasTestTag("FontPickerDialog")))
            .performClick()
        composeTestRule.waitForIdle()
        // 断言落到持久化设置而非“应用没崩”：族名进设置流即选定生效，
        // 原用例只断言进程存活，任何选定失败都判绿。
        val applied =
            UxTestUtils.pollUntilTrue(timeoutMs = 15_000, intervalMs = 200) {
                var family = ""
                composeTestRule.activityRule.scenario.onActivity { activity: MainActivity ->
                    family = activity.terminalViewModel.settings.value.fontFamily
                }
                family == target
            }
        assertTrue("选定后字体族必须落入设置流 (期望=$target)", applied != null)
        // 提示必须看得见：它由应用内通道承载并以 Snackbar 呈现，平台提示窗口那条路
        // 已被规约禁用（那条路会把提示限额丢弃，用户看不到反馈）。
        // 提示文案带占位符（“字体已应用：%1$s”），运行时才替换成族名，故只按占位符
        // 之前的字面量匹配——拿带占位符的整串去匹配必然失配。
        val appliedPrefix = appString(R.string.font_applied).replace(Regex("%\\d+\\$[a-zA-Z]"), "")
        val shown =
            UxTestUtils.pollUntilTrue(timeoutMs = 15_000, intervalMs = 200) {
                composeTestRule.onAllNodesWithText(appliedPrefix, substring = true)
                    .fetchSemanticsNodes()
                    .isNotEmpty()
            }
        assertTrue("字族切换后必须给出可见提示", shown != null)
    }

    @Test
    fun font_library_has_no_blank_family_entry() {
        // DESIGN: 不展示“系统默认”等含糊选项。空族名回落 fonts.xml 的 monospace，
        // 故字体库里不得有空名项。原先断言一个中文字面量“不存在”，而产品里根本没有
        // 这个串——该断言在任何语言下都恒真，等于没断言。
        assertNull(
            "字体库不得含空名条目（空名即含糊的系统默认）",
            NativeBridge.listFontFamilies()?.firstOrNull { it.isBlank() },
        )
    }
}
