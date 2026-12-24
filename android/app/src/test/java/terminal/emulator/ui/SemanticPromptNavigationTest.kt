package terminal.emulator.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SemanticPromptNavigationTest {
    @Test
    fun `滚回顶部且无标记时不显示跳转按钮`() {
        assertFalse(semanticPromptNavigationState(listOf(0, 4), viewportTop = 10, scrollOffset = 0).visible)
        assertFalse(semanticPromptNavigationState(emptyList(), viewportTop = 0, scrollOffset = 5).visible)
    }

    @Test
    fun `上滑且有标记时显示并给出前后目标`() {
        val navigation = semanticPromptNavigationState(listOf(0, 4, 8), viewportTop = 5, scrollOffset = 3)
        assertTrue(navigation.visible)
        assertTrue(navigation.canNavigateBackward)
        assertTrue(navigation.canNavigateForward)
        assertEquals(4, previousSemanticPromptRow(listOf(0, 4, 8), viewportTop = 5))
        assertEquals(8, nextSemanticPromptRow(listOf(0, 4, 8), viewportTop = 5))
    }

    @Test
    fun `位于最旧或最新提示时对应方向禁用且目标为空`() {
        val beforeFirst = semanticPromptNavigationState(listOf(4, 8), viewportTop = 2, scrollOffset = 3)
        assertFalse(beforeFirst.canNavigateBackward)
        assertTrue(beforeFirst.canNavigateForward)
        assertNull(previousSemanticPromptRow(listOf(4, 8), viewportTop = 2))

        val afterLast = semanticPromptNavigationState(listOf(0, 4), viewportTop = 6, scrollOffset = 3)
        assertTrue(afterLast.canNavigateBackward)
        assertFalse(afterLast.canNavigateForward)
        assertNull(nextSemanticPromptRow(listOf(0, 4), viewportTop = 6))
    }

    @Test
    fun `视口顶行本身是提示时跳过当前行寻找相邻提示`() {
        assertEquals(0, previousSemanticPromptRow(listOf(0, 4, 8), viewportTop = 4))
        assertEquals(8, nextSemanticPromptRow(listOf(0, 4, 8), viewportTop = 4))
    }

    @Test
    fun `无标记时仅回到底部可独立显示`() {
        val onlyBack =
            semanticPromptNavigationState(
                emptyList(),
                viewportTop = 0,
                scrollOffset = 5,
                showWithoutMarks = true,
            )
        assertTrue(onlyBack.visible)
        assertFalse(onlyBack.hasMarks)
        assertFalse(onlyBack.canNavigateBackward)
        assertFalse(onlyBack.canNavigateForward)
        assertFalse(
            semanticPromptNavigationState(
                emptyList(),
                viewportTop = 0,
                scrollOffset = 0,
                showWithoutMarks = true,
            ).visible,
        )
    }
}
