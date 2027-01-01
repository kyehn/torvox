package terminal.emulator.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import terminal.emulator.ProgramState
import terminal.emulator.ProgramStatusRecord
import terminal.emulator.SessionInfo
import terminal.emulator.SessionProgramStatus

/**
 * OSC 7501 在会话列表的呈现：状态符号取代当前会话指示点位置（非当前会话
 * 同样显示）、msg / 异于会话标题的 title 作胶囊文本、带 title/msg/kind 或
 * 多记录时符号可点击开原始信息弹窗且不切换会话、无信息时点击符号照常切换。
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class SessionDrawerProgramStatusTest {
    @get:Rule val composeRule = createComposeRule()

    private var switchedSessionId: Long? = null

    private fun setDrawer(sessions: List<SessionInfo>, activeSessionId: Long) {
        switchedSessionId = null
        composeRule.setContent {
            MaterialTheme {
                Box(Modifier.width(280.dp)) {
                    SessionDrawer(
                        sessions = sessions,
                        activeSessionId = activeSessionId,
                        onSwitchSession = { switchedSessionId = it },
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
    }

    private fun status(vararg records: ProgramStatusRecord) =
        SessionProgramStatus(records.toList())

    @Test
    fun status_symbol_replaces_active_dot_and_shows_on_inactive_session() {
        setDrawer(
            sessions =
            listOf(
                SessionInfo(
                    sessionId = 1L,
                    title = "one",
                    programStatus = status(ProgramStatusRecord("a", ProgramState.Working)),
                ),
                SessionInfo(
                    sessionId = 2L,
                    title = "two",
                    programStatus = status(ProgramStatusRecord("a", ProgramState.Done)),
                ),
                SessionInfo(sessionId = 3L, title = "three"),
            ),
            activeSessionId = 1L,
        )
        // 当前会话有状态时符号取代指示点；非当前会话有状态同样显示符号。
        composeRule.onNodeWithTag("${PROGRAM_STATUS_INFO_TAG_PREFIX}1", useUnmergedTree = true).assertExists()
        composeRule.onNodeWithTag("${PROGRAM_STATUS_INFO_TAG_PREFIX}2", useUnmergedTree = true).assertExists()
        composeRule.onNodeWithTag("SessionActiveIndicator", useUnmergedTree = true)
            .assertDoesNotExist()
    }

    @Test
    fun capsule_shows_message_or_differing_title_only() {
        setDrawer(
            sessions =
            listOf(
                SessionInfo(
                    sessionId = 1L,
                    title = "one",
                    programStatus =
                    status(
                        ProgramStatusRecord(
                            "a",
                            ProgramState.Blocked,
                            title = "构建",
                            message = "等待输入",
                        ),
                    ),
                ),
                SessionInfo(
                    sessionId = 2L,
                    title = "two",
                    programStatus =
                    status(ProgramStatusRecord("a", ProgramState.Working, title = "编译中")),
                ),
                SessionInfo(
                    sessionId = 3L,
                    title = "three",
                    programStatus =
                    status(ProgramStatusRecord("a", ProgramState.Working, title = "three")),
                ),
                SessionInfo(
                    sessionId = 4L,
                    title = "four",
                    programStatus =
                    status(
                        ProgramStatusRecord("a", ProgramState.Blocked),
                        ProgramStatusRecord(
                            "b",
                            ProgramState.Working,
                            title = "次级标题",
                            message = "次级消息",
                        ),
                    ),
                ),
            ),
            activeSessionId = 1L,
        )
        composeRule.onNodeWithTag("${PROGRAM_STATUS_CAPSULE_TAG_PREFIX}1", useUnmergedTree = true).assertIsDisplayed()
        composeRule.onNodeWithText("等待输入", useUnmergedTree = true).assertIsDisplayed()
        composeRule.onNodeWithText("编译中", useUnmergedTree = true).assertIsDisplayed()
        // title 与会话标题相同不作胶囊。
        composeRule.onNodeWithTag("${PROGRAM_STATUS_CAPSULE_TAG_PREFIX}3", useUnmergedTree = true).assertDoesNotExist()
        // 聚合记录无 msg/title 时不回退次级记录文本作胶囊。
        composeRule.onNodeWithTag("${PROGRAM_STATUS_CAPSULE_TAG_PREFIX}4", useUnmergedTree = true).assertDoesNotExist()
        composeRule.onNodeWithText("次级消息", useUnmergedTree = true).assertDoesNotExist()
        composeRule.onNodeWithText("次级标题", useUnmergedTree = true).assertDoesNotExist()
    }

    @Test
    fun clicking_symbol_with_information_opens_raw_dialog_without_switching() {
        setDrawer(
            sessions =
            listOf(
                SessionInfo(sessionId = 1L, title = "one"),
                SessionInfo(
                    sessionId = 2L,
                    title = "two",
                    programStatus =
                    status(
                        ProgramStatusRecord(
                            "a",
                            ProgramState.Error,
                            kind = "build",
                            progress = 40,
                            applicationName = "make",
                            title = "构建",
                            message = "失败详情",
                        ),
                        ProgramStatusRecord("b", ProgramState.Working),
                    ),
                ),
            ),
            activeSessionId = 1L,
        )
        composeRule.onNodeWithTag("${PROGRAM_STATUS_INFO_TAG_PREFIX}2", useUnmergedTree = true).performClick()
        composeRule.onNodeWithTag("ProgramStatusInfoDialog").assertIsDisplayed()
        // 原始格式：协议字段名与状态原名，不翻译、不转换。
        composeRule.onNodeWithText(
            "state=error\nkind=build\nprogress=40\napp=make\ntitle=构建\nmsg=失败详情",
        ).assertIsDisplayed()
        composeRule.onNodeWithText("state=working").assertIsDisplayed()
        assertNull("点击符号开弹窗不得切换会话", switchedSessionId)
    }

    @Test
    fun clicking_symbol_without_information_switches_session() {
        setDrawer(
            sessions =
            listOf(
                SessionInfo(sessionId = 1L, title = "one"),
                SessionInfo(
                    sessionId = 2L,
                    title = "two",
                    programStatus =
                    status(
                        ProgramStatusRecord(
                            "a",
                            ProgramState.Working,
                            progress = 10,
                            applicationName = "make",
                        ),
                    ),
                ),
            ),
            activeSessionId = 1L,
        )
        // 仅 app/progress 不触发弹窗：符号不可点击，点击落到条目切换会话。
        composeRule.onNodeWithTag("${PROGRAM_STATUS_INFO_TAG_PREFIX}2", useUnmergedTree = true).performClick()
        composeRule.onNodeWithTag("ProgramStatusInfoDialog").assertDoesNotExist()
        assertEquals(2L, switchedSessionId)
    }
}
