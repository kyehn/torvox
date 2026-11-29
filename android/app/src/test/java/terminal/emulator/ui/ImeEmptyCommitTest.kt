package terminal.emulator.ui

import android.content.Context
import android.view.inputmethod.EditorInfo
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import terminal.emulator.createTestRuntime
import terminal.emulator.createTestViewModel
import terminal.emulator.input.ModifierState
import terminal.emulator.runtime.InputBatchBuffer

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ImeEmptyCommitTest {
    @Test
    fun `empty commit does not consume one shot modifiers`() {
        val viewModel = createTestViewModel(createTestRuntime(sessionIds = emptyList()))
        viewModel.cycleCtrlState()
        val surface = TerminalSurface(ApplicationProvider.getApplicationContext<Context>())
        surface.viewModel = viewModel
        surface.inputBatchBuffer = InputBatchBuffer.forTest({ _, _ -> })
        val connection = surface.onCreateInputConnection(EditorInfo())
        try {
            assertTrue(connection.commitText("", 1))
            assertEquals(ModifierState.Once, viewModel.state.value.ctrlState)
        } finally {
            surface.inputBatchBuffer.close()
        }
    }
}
