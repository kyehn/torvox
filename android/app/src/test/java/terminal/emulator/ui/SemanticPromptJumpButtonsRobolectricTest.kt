package terminal.emulator.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class SemanticPromptJumpButtonsRobolectricTest {
    @get:Rule val composeRule = createComposeRule()

    @Test
    fun `三个跳转按钮横向排列且各自回调独立`() {
        val calls = mutableListOf<String>()
        composeRule.setContent {
            MaterialTheme {
                Box {
                    SemanticPromptJumpButtons(
                        navigation = SemanticPromptNavigationState(true, true, true),
                        showPrevious = true,
                        showNext = true,
                        showBackToBottom = true,
                        onPrevious = { calls += "previous" },
                        onNext = { calls += "next" },
                        onBackToBottom = { calls += "back" },
                    )
                }
            }
        }
        val previous = horizontalBounds("SemanticPromptPrevious")
        val next = horizontalBounds("SemanticPromptNext")
        val back = horizontalBounds("SemanticPromptBackToBottom")
        assertEquals("同一行", previous.first, next.first)
        assertEquals("同一行", next.first, back.first)
        assertTrue("横向依次排列", previous.second < next.second && next.second < back.second)
        for (tag in listOf("SemanticPromptPrevious", "SemanticPromptNext", "SemanticPromptBackToBottom")) {
            composeRule.onNodeWithTag(tag).assertIsDisplayed()
        }
        composeRule.onNodeWithTag("SemanticPromptPrevious").performClick()
        composeRule.onNodeWithTag("SemanticPromptNext").performClick()
        composeRule.onNodeWithTag("SemanticPromptBackToBottom").performClick()
        assertEquals(listOf("previous", "next", "back"), calls)
    }

    @Test
    fun `无提示标记时只显示回到底部按钮`() {
        val calls = mutableListOf<String>()
        composeRule.setContent {
            MaterialTheme {
                Box {
                    SemanticPromptJumpButtons(
                        navigation = SemanticPromptNavigationState(visible = true, hasMarks = false),
                        showPrevious = true,
                        showNext = true,
                        showBackToBottom = true,
                        onPrevious = { calls += "previous" },
                        onNext = { calls += "next" },
                        onBackToBottom = { calls += "back" },
                    )
                }
            }
        }
        composeRule.onNodeWithTag("SemanticPromptPrevious").assertDoesNotExist()
        composeRule.onNodeWithTag("SemanticPromptNext").assertDoesNotExist()
        composeRule.onNodeWithTag("SemanticPromptBackToBottom").assertIsDisplayed().performClick()
        assertEquals(listOf("back"), calls)
    }

    /** 节点的 (顶边, 右边)，单位为像素。 */
    private fun horizontalBounds(tag: String): Pair<Float, Float> {
        val node = composeRule.onNodeWithTag(tag).fetchSemanticsNode()
        return node.positionInRoot.y to (node.positionInRoot.x + node.size.width)
    }
}
