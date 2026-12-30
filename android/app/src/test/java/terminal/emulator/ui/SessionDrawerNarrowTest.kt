package terminal.emulator.ui

import android.content.Context
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import terminal.emulator.R
import terminal.emulator.SessionInfo
import terminal.emulator.SessionProgress
import terminal.emulator.settings.ShellEntry
import kotlin.math.abs

/** 抽屉高度，单位像素。 */
private const val DRAWER_HEIGHT = 360f

/** 动作区（两行）高度占抽屉高度的上限比例。 */
private const val ACTION_AREA_MAX_FRACTION = 1f / 3f

/** 会话列表区高度占抽屉高度的下限比例。 */
private const val SESSION_LIST_MIN_FRACTION = 2f / 5f

/**
 * 抽屉窄屏不断言：最小 240.dp 宽度下四个操作按钮必须直接可见
 * （两行两列网格，无需横向滚动），不溢出崩溃、不截断标签。
 *
 * 同时钉住 `DESIGN.md` 侧边面板节的布局口径：动作按「重置终端 文本搜索 /
 * 显示/隐藏输入法 设置」两行两列排列，「新建会话」位于会话列表底部。
 *
 * 标题文案取自字符串资源而非写死：默认语种是英文，`values-zh-rCN` 是中文翻译，
 * 写死某一语种的文案会让用例跟着资源目录的调整一起失效。
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class SessionDrawerNarrowTest {
    @get:Rule val composeRule = createComposeRule()

    /**
     * 摆出抽屉内容。
     *
     * 夹具只有一份：三条用例共用同一个抽屉组装（空会话 / 带会话 / 限高），
     * 各自只改「会话表」与「高度」两处参数——会话表不同则断言对象不同，
     * 高度不同则动作区与会话列表的比例才有意义。
     *
     * [drawerHeight] 为 null 时不约束高度：只关心窄屏动作网格的用例不必钉高度。
     */
    private fun setDrawer(
        sessions: List<SessionInfo> = emptyList(),
        activeSessionId: Long = 0L,
        drawerHeight: Dp? = null,
        shellEntries: List<ShellEntry> = emptyList(),
        activeShellName: String = "",
        onAddSessionFromEntry: (String) -> Unit = {},
    ) {
        composeRule.setContent {
            MaterialTheme {
                val width = Modifier.width(240.dp)
                val boxModifier = if (drawerHeight == null) width else width.height(drawerHeight)
                Box(boxModifier) {
                    SessionDrawer(
                        sessions = sessions,
                        activeSessionId = activeSessionId,
                        onSwitchSession = {},
                        onCloseSession = {},
                        onAddSession = {},
                        shellEntries = shellEntries,
                        activeShellName = activeShellName,
                        onAddSessionFromEntry = onAddSessionFromEntry,
                        onSettings = {},
                        onSearch = {},
                        onKeyboardToggle = {},
                        onResetTerminal = {},
                        onClose = {},
                    )
                }
            }
        }
    }

    private fun setDrawerWithSession() {
        setDrawer(
            sessions =
            listOf(
                SessionInfo(
                    sessionId = 1L,
                    title = "VT_TITLE",
                ),
            ),
            activeSessionId = 1L,
        )
    }

    /** 会话列表标题的资源文案：与被测组件读的是同一份，不会因语种不同而错位。 */
    private fun sessionsTitle(): String =
        ApplicationProvider.getApplicationContext<Context>().getString(R.string.sessions)

    /** 节点在根坐标里的纵向范围（上沿、下沿），单位像素。 */
    private fun verticalRange(tag: String): Pair<Float, Float> {
        val node = composeRule.onNodeWithTag(tag).fetchSemanticsNode()
        val top = node.positionInRoot.y
        return top to (top + node.size.height)
    }

    /** 节点在根坐标里的矩形（像素）。 */
    private fun bounds(tag: String): androidx.compose.ui.geometry.Rect {
        val node = composeRule.onNodeWithTag(tag).fetchSemanticsNode()
        return androidx.compose.ui.geometry.Rect(
            left = node.positionInRoot.x,
            top = node.positionInRoot.y,
            right = node.positionInRoot.x + node.size.width,
            bottom = node.positionInRoot.y + node.size.height,
        )
    }

    /** 同行判定：布局按像素取整，容差 1 像素。 */
    private fun assertSameRow(firstTop: Float, secondTop: Float) {
        assertTrue("同一行的两个动作必须等高（上沿 $firstTop 与 $secondTop）", abs(firstTop - secondTop) < 1f)
    }

    @Test
    fun narrow_drawer_keeps_all_action_buttons() {
        setDrawer()
        for (tag in listOf("SearchButton", "KeyboardToggle", "ResetTerminalButton", "SettingsButton")) {
            val count =
                composeRule
                    .onAllNodes(hasTestTag(tag), useUnmergedTree = true)
                    .fetchSemanticsNodes()
                    .size
            assertTrue("按钮必须存在: $tag", count == 1)
        }
    }

    @Test
    fun narrow_drawer_last_button_visible_without_scrolling() {
        setDrawer()
        // 两行两列网格：设置按钮必须直接可见，无需滚动。
        composeRule.onNodeWithTag("SettingsButton").assertIsDisplayed()
    }

    @Test
    fun narrow_drawer_session_item_renders() {
        setDrawerWithSession()
        val items =
            composeRule
                .onAllNodes(hasTestTag("SessionItem"), useUnmergedTree = true)
                .fetchSemanticsNodes()
        assertTrue("会话项必须存在", items.size == 1)
        // 序号与终端标题同行（termux 无会话名时的渲染，DESIGN 示例 `[1] ~`）。
        composeRule.onNodeWithText("[1] VT_TITLE").assertIsDisplayed()
    }

    @Test
    fun drawer_actions_follow_spec_layout() {
        setDrawer()
        val resetTop = verticalRange("ResetTerminalButton").first
        val searchTop = verticalRange("SearchButton").first
        val keyboardTop = verticalRange("KeyboardToggle").first
        val settingsTop = verticalRange("SettingsButton").first
        assertSameRow(resetTop, searchTop)
        assertSameRow(keyboardTop, settingsTop)
        assertTrue("第一行必须位于第二行之上（重置终端 $resetTop，键盘 $keyboardTop）", resetTop < keyboardTop)
    }

    @Test
    fun add_session_button_sits_below_session_list() {
        setDrawerWithSession()
        val itemBottom = verticalRange("SessionItem").second
        val addTop = verticalRange("AddSessionButton").first
        assertTrue("新建会话必须位于会话列表下方（会话项底边 $itemBottom，按钮顶边 $addTop）", addTop >= itemBottom)
    }

    /**
     * 抽屉高度受限时（输入法弹起只剩半屏），动作区 MUST NOT 吃掉会话列表的空间。
     *
     * 口径按抽屉高度的比例：360dp 高的抽屉里，两个动作行合计 MUST 不超过三分之一，
     * 会话列表区（标题下沿到「新建会话」上沿）MUST 不少于五分之二。
     */
    @Test
    fun action_area_leaves_room_for_session_list() {
        setDrawer(drawerHeight = DRAWER_HEIGHT.dp)
        val resetTop = verticalRange("ResetTerminalButton").first
        val settingsBottom = verticalRange("SettingsButton").second
        assertTrue(
            "动作区高度必须紧凑（首行上沿 $resetTop，末行下沿 $settingsBottom）",
            settingsBottom - resetTop <= DRAWER_HEIGHT * ACTION_AREA_MAX_FRACTION,
        )
        val titleBottom =
            composeRule.onNodeWithText(sessionsTitle()).fetchSemanticsNode().let {
                it.positionInRoot.y + it.size.height
            }
        val addTop = verticalRange("AddSessionButton").first
        assertTrue(
            "会话列表区必须留出足够高度（标题下沿 $titleBottom，新建会话上沿 $addTop）",
            addTop - titleBottom >= DRAWER_HEIGHT * SESSION_LIST_MIN_FRACTION,
        )
    }

    @Test
    fun session_item_renders_each_osc_9_4_progress_state() {
        setDrawer(
            sessions =
            listOf(
                SessionInfo(1L, "determinate", SessionProgress.Determinate(42)),
                SessionInfo(2L, "indeterminate", SessionProgress.Indeterminate),
                SessionInfo(3L, "error", SessionProgress.Error(30)),
                SessionInfo(4L, "paused", SessionProgress.Paused(70)),
                SessionInfo(5L, "idle", null),
            ),
            activeSessionId = 1L,
        )
        composeRule.onNodeWithContentDescription("Task 42% complete").assertExists()
        composeRule.onNodeWithContentDescription("Task in progress").assertExists()
        composeRule.onNodeWithText("Task error").assertExists()
        composeRule.onNodeWithText("Task paused").assertExists()
        // 触摸目标放大到 48dp 后行更高，最后一条可能不在视口内：先滚到它。
        composeRule.onNode(hasScrollAction()).performScrollToNode(hasText("[5] idle"))
        composeRule.onNodeWithText("[5] idle").assertExists()
    }

    @Test
    fun expand_menu_lists_only_inactive_entries() {
        var selected: String? = null
        setDrawer(
            shellEntries =
            listOf(ShellEntry("alpha", "/usr/bin/alpha"), ShellEntry("beta", "/usr/bin/beta")),
            activeShellName = "alpha",
            onAddSessionFromEntry = { selected = it },
        )
        composeRule.onNodeWithTag("AddSessionMenuButton").performClick()
        composeRule.onNodeWithText("beta").assertIsDisplayed()
        assertTrue(
            "激活的启动入口不得出现在拓展菜单",
            composeRule.onAllNodesWithText("alpha").fetchSemanticsNodes().isEmpty(),
        )
        composeRule.onNodeWithText("beta").performClick()
        assertEquals("/usr/bin/beta", selected)
    }

    @Test
    fun expand_button_is_absent_when_no_inactive_entry_exists() {
        setDrawer(shellEntries = listOf(ShellEntry("alpha", "/usr/bin/alpha")), activeShellName = "alpha")

        composeRule.onNodeWithTag("AddSessionMenuButton").assertDoesNotExist()
        composeRule.onNodeWithTag("AddSessionDivider").assertDoesNotExist()
    }

    @Test
    fun add_session_button_is_split_with_wider_main_area() {
        setDrawer(shellEntries = listOf(ShellEntry("alpha", "/usr/bin/alpha")))
        val outer = bounds("AddSessionButton")
        val main = bounds("AddSessionMainButton")
        val divider = bounds("AddSessionDivider")
        val menu = bounds("AddSessionMenuButton")
        val tolerance = 1f
        assertTrue("主按钮与分割线之间不得有间隙", main.right <= divider.left + tolerance)
        assertTrue("分割线与菜单按钮之间不得有间隙", divider.right <= menu.left + tolerance)
        assertTrue("菜单按钮须在按钮右端（${menu.right} vs ${outer.right}）", menu.right <= outer.right + tolerance)
        assertTrue(
            "添加会话主按钮须占大部分区域（主 ${main.width}，菜单 ${menu.width}）",
            main.width > outer.width * 0.6f && main.width > menu.width * 2f,
        )
        assertTrue("分割线须有可见宽度", divider.width >= 1f)
    }

    @Test
    fun add_session_button_is_centered() {
        setDrawer(shellEntries = listOf(ShellEntry("alpha", "/usr/bin/alpha")))
        val outer = bounds("AddSessionButton")
        val main = bounds("AddSessionMainButton")
        val menu = bounds("AddSessionMenuButton")
        val tolerance = 1f
        val groupCenter = (main.left + menu.right) / 2f
        val drawerCenter = (outer.left + outer.right) / 2f
        assertTrue(
            "添加会话主按钮与拓展菜单整体须水平居中（组中心 $groupCenter，抽屉中心 $drawerCenter）",
            abs(groupCenter - drawerCenter) <= tolerance,
        )
    }

    @Test
    fun active_session_item_is_selected_with_indicator() {
        setDrawerWithSession()
        composeRule.onNodeWithTag("SessionItem").assertIsSelected()
        composeRule.onNodeWithTag("SessionActiveIndicator", useUnmergedTree = true).assertExists()
    }

    @Test
    fun only_active_session_shows_indicator() {
        setDrawer(
            sessions = listOf(SessionInfo(1L, "one"), SessionInfo(2L, "two")),
            activeSessionId = 2L,
        )
        val items = composeRule.onAllNodesWithTag("SessionItem")
        items[0].assertIsNotSelected()
        items[1].assertIsSelected()
        assertEquals(
            1,
            composeRule.onAllNodesWithTag("SessionActiveIndicator", useUnmergedTree = true).fetchSemanticsNodes().size,
        )
    }

    @Test
    @Config(qualifiers = "w411dp-h1000dp")
    fun session_item_grows_with_available_drawer_height() {
        var drawerHeight by mutableStateOf(360.dp)
        composeRule.setContent {
            MaterialTheme {
                Box(Modifier.width(240.dp).height(drawerHeight)) {
                    SessionDrawer(
                        sessions = listOf(SessionInfo(sessionId = 1L, title = "VT_TITLE")),
                        activeSessionId = 1L,
                        onSwitchSession = {},
                        onCloseSession = {},
                        onAddSession = {},
                        shellEntries = emptyList(),
                        activeShellName = "",
                        onAddSessionFromEntry = {},
                        onSettings = {},
                        onSearch = {},
                        onKeyboardToggle = {},
                        onResetTerminal = {},
                        onClose = {},
                    )
                }
            }
        }
        val compact = bounds("SessionItem").height
        drawerHeight = 720.dp
        composeRule.waitForIdle()
        val tall = bounds("SessionItem").height
        assertTrue("会话条目应随可用高度增高：$compact -> $tall", tall > compact + 4f)
    }

    @Test
    @Config(qualifiers = "w411dp-h1000dp")
    fun session_item_with_progress_is_taller_than_idle_item() {
        setDrawer(
            sessions =
            listOf(
                SessionInfo(sessionId = 1L, title = "idle"),
                SessionInfo(sessionId = 2L, title = "progress", progress = SessionProgress.Determinate(50)),
            ),
            activeSessionId = 1L,
            drawerHeight = 720.dp,
        )
        val items = sessionItemHeightsDp()
        assertEquals(2, items.size)
        assertTrue(
            "带进度的会话条目应更高：${items[0]}dp -> ${items[1]}dp",
            items[1] > items[0] + 4f,
        )
    }

    @Test
    fun compact_height_shows_more_rows_without_inflating_touch_target() {
        setDrawer(
            sessions = (1..6).map { SessionInfo(sessionId = it.toLong(), title = "session$it") },
            activeSessionId = 1L,
            drawerHeight = DRAWER_HEIGHT.dp,
        )
        val items = sessionItemHeightsDp()
        assertTrue("小屏会话条目应保持紧凑（当前 ${items.first()}dp）", items.first() <= 50f)
        composeRule.onNodeWithText("[3] session3").assertIsDisplayed()
    }

    private fun sessionItemHeightsDp(): List<Float> {
        val density = ApplicationProvider.getApplicationContext<Context>().resources.displayMetrics.density
        return composeRule
            .onAllNodes(hasTestTag("SessionItem"), useUnmergedTree = true)
            .fetchSemanticsNodes()
            .map { it.size.height / density }
    }
}
