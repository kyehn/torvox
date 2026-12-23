package terminal.emulator.ui

import android.content.Context
import io.mockk.every
import io.mockk.mockk
import io.mockk.verify
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test
import terminal.emulator.R
import terminal.emulator.TerminalState
import terminal.emulator.TerminalViewModel

/**
 * 「扩选」菜单项的条件挂载：只有拿到语义区段边界时出现。
 *
 * 边界本身来自 native 查询（由其 Rust 测试覆盖），这里只钉住菜单层的接线，
 * 不需要真机或 Robolectric。
 */
class SelectionMenuExpandActionTest {
    private fun menu(): SelectionMenu {
        val surface = mockk<TerminalSurface>(relaxed = true)
        val context = mockk<Context>(relaxed = true)
        every { surface.context } returns context
        every { context.getString(R.string.expand_selection) } returns EXPAND_LABEL
        val viewModel = mockk<TerminalViewModel>(relaxed = true)
        every { viewModel.state } returns MutableStateFlow(TerminalState())
        every { surface.viewModel } returns viewModel
        return SelectionMenu(surface)
    }

    @Test
    fun `有语义边界时菜单挂出扩选项`() {
        val actions = menu().menuActionsForSelection(
            pasteOnly = false,
            pasteEnabled = false,
            hasCopyableText = true,
            semanticExpansionBounds = intArrayOf(0, 0, 1, 9),
        )
        assertNotNull(actions.firstOrNull { it.first == EXPAND_LABEL })
    }

    @Test
    fun `无语义边界时菜单不挂扩选项`() {
        val actions = menu().menuActionsForSelection(
            pasteOnly = false,
            pasteEnabled = false,
            hasCopyableText = true,
            semanticExpansionBounds = null,
        )
        assertNull(actions.firstOrNull { it.first == EXPAND_LABEL })
    }

    @Test
    fun `扩选动作点击时重取边界而不是沿用建菜单时的旧边界`() {
        val surface = mockk<TerminalSurface>(relaxed = true)
        val context = mockk<Context>(relaxed = true)
        every { surface.context } returns context
        every { context.getString(R.string.expand_selection) } returns EXPAND_LABEL
        val viewModel = mockk<TerminalViewModel>(relaxed = true)
        every { viewModel.state } returns MutableStateFlow(TerminalState())
        every { surface.viewModel } returns viewModel
        val fresh = intArrayOf(0, 0, 2, 4)
        every { viewModel.semanticExpansionBounds() } returns fresh
        val menu = SelectionMenu(surface)
        val actions =
            menu.menuActionsForSelection(
                pasteOnly = false,
                pasteEnabled = false,
                hasCopyableText = true,
                semanticExpansionBounds = intArrayOf(0, 0, 1, 9),
            )
        val expand = actions.first { it.first == EXPAND_LABEL }
        expand.second.invoke()
        verify(exactly = 1) { viewModel.expandSelectionToSemanticRegion(fresh) }
    }

    private companion object {
        const val EXPAND_LABEL = "Expand"
    }
}
