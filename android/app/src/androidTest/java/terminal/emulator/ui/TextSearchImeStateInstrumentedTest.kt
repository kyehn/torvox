package terminal.emulator.ui

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextReplacement
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.filters.LargeTest
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import terminal.emulator.ComposeTerminalLogcatTest
import terminal.emulator.UxTestUtils
import terminal.emulator.awaitBridge
import terminal.emulator.findTerminalSurface
import terminal.emulator.hideImeAndAwaitHidden
import terminal.emulator.isImeVisible
import terminal.emulator.openDrawer
import terminal.emulator.probeAssertion
import terminal.emulator.showImeAndAwaitShown
import terminal.emulator.waitForSession

/** 文本搜索与输入法状态联动：打开必弹、关闭恢复原状态并把焦点交回终端。 */
@RunWith(AndroidJUnit4::class)
@LargeTest
class TextSearchImeStateInstrumentedTest : ComposeTerminalLogcatTest() {
    private companion object {
        const val WAIT_TIMEOUT_MS = 10_000L
    }

    private fun openSearchFromDrawer() {
        composeTestRule.openDrawer()
        composeTestRule.onNodeWithTag("SearchButton").performClick()
        awaitSearchBar()
    }

    /** 不展开抽屉直接触发按钮语义动作，绕过 openDrawer 收起键盘的测试夹具副作用。 */
    private fun openSearchPreservingIme() {
        composeTestRule
            .onNodeWithTag("SearchButton", useUnmergedTree = true)
            .performSemanticsAction(SemanticsActions.OnClick)
        awaitSearchBar()
    }

    private fun awaitSearchBar() {
        composeTestRule.waitUntilAtLeastOneExists(
            hasTestTag("TextSearchBar"),
            WAIT_TIMEOUT_MS,
            useUnmergedTree = true,
        )
        composeTestRule.waitForIdle()
    }

    private fun awaitImeVisible(visible: Boolean) {
        val settled =
            UxTestUtils.pollUntilTrue(timeoutMs = WAIT_TIMEOUT_MS, intervalMs = 100) {
                isImeVisible(composeTestRule.activity) == visible
            }
        assertNotNull("输入法可见性必须恢复为 $visible", settled)
    }

    private fun awaitTerminalFocused() {
        val focused =
            UxTestUtils.pollUntilTrue(timeoutMs = WAIT_TIMEOUT_MS, intervalMs = 100) {
                var hasFocus = false
                InstrumentationRegistry.getInstrumentation().runOnMainSync {
                    hasFocus = findTerminalSurface(composeTestRule.activity).hasFocus()
                }
                hasFocus
            }
        assertNotNull("关闭搜索后焦点必须回到终端", focused)
    }

    @Test
    fun openingSearchShowsImeAndClosingRestoresHiddenState() {
        composeTestRule.waitForSession()
        composeTestRule.hideImeAndAwaitHidden()

        openSearchFromDrawer()
        awaitImeVisible(true)

        composeTestRule.onNodeWithTag("SearchClose").performClick()
        composeTestRule.waitForIdle()
        awaitImeVisible(false)
        awaitTerminalFocused()
    }

    @Test
    fun closingSearchRestoresVisibleImeState() {
        composeTestRule.waitForSession()
        composeTestRule.showImeAndAwaitShown()

        openSearchPreservingIme()
        awaitImeVisible(true)

        composeTestRule.onNodeWithTag("SearchClose").performClick()
        composeTestRule.waitForIdle()
        awaitImeVisible(true)
        awaitTerminalFocused()
    }

    @Test
    fun backClosesSearchAndReturnsToTerminal() {
        composeTestRule.waitForSession()
        composeTestRule.hideImeAndAwaitHidden()

        openSearchFromDrawer()
        awaitImeVisible(true)

        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            composeTestRule.activity.onBackPressedDispatcher.onBackPressed()
        }
        composeTestRule.waitUntil(WAIT_TIMEOUT_MS) {
            composeTestRule
                .onAllNodes(hasTestTag("TextSearchBar"), useUnmergedTree = true)
                .fetchSemanticsNodes()
                .isEmpty()
        }
        awaitImeVisible(false)
        awaitTerminalFocused()
        assertTrue(!composeTestRule.activity.isFinishing)
    }

    @Test
    fun navigatingMatchesDoesNotChangeImeState() {
        composeTestRule.waitForSession()
        composeTestRule.hideImeAndAwaitHidden()
        val bridge = composeTestRule.awaitBridge()
        assertTrue(bridge.feedTerminal("IME_SEARCH_MARKER\n".toByteArray()))

        openSearchFromDrawer()
        composeTestRule.onNodeWithTag("SearchTextField").performTextReplacement("IME_SEARCH_MARKER")
        composeTestRule.waitUntil(WAIT_TIMEOUT_MS) {
            probeAssertion { composeTestRule.onNodeWithTag("SearchNext").assertIsEnabled() }
        }
        awaitImeVisible(true)
        composeTestRule.onNodeWithTag("SearchTextField").assertIsFocused()

        composeTestRule.onNodeWithTag("SearchNext").performClick()
        composeTestRule.waitForIdle()
        composeTestRule.onNodeWithTag("SearchTextField").assertIsFocused()
        awaitImeVisible(true)

        composeTestRule.onNodeWithTag("SearchPrevious").performClick()
        composeTestRule.waitForIdle()
        composeTestRule.onNodeWithTag("SearchTextField").assertIsFocused()
        awaitImeVisible(true)
    }
}
