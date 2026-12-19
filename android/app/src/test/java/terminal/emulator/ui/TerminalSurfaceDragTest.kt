package terminal.emulator.ui

import android.content.ClipData
import android.content.ClipDescription
import android.content.Context
import android.net.Uri
import android.view.DragEvent
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.DragEventBuilder

/**
 * 终端页面的拖放受理范围。
 *
 * `ACTION_DRAG_STARTED` 返回 false 时框架不再派发后续事件：纯文本拖放因此
 * 不会进入终端，只有 URI 列表与图片载荷被受理。
 *
 * 直接调 `onDragEvent` 而非 `dispatchDragEvent`：后者还要与 ViewRootImpl 交换
 * 拖放焦点，未挂到窗口的视图上会空指针——那与受理判定无关。
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class TerminalSurfaceDragTest {
    private fun surface() = TerminalSurface(ApplicationProvider.getApplicationContext<Context>())

    private fun dragStarted(vararg mimeTypes: String): DragEvent = DragEventBuilder.newBuilder()
        .setAction(DragEvent.ACTION_DRAG_STARTED)
        .setClipDescription(ClipDescription("drag", mimeTypes))
        .build()

    @Test
    fun `uri list drag is accepted`() {
        val surface = surface()

        assertTrue(surface.onDragEvent(dragStarted(ClipDescription.MIMETYPE_TEXT_URILIST)))
    }

    @Test
    fun `image drag is accepted`() {
        val surface = surface()

        assertTrue(surface.onDragEvent(dragStarted("image/png")))
    }

    @Test
    fun `plain text drag is rejected`() {
        val surface = surface()

        assertFalse(surface.onDragEvent(dragStarted(ClipDescription.MIMETYPE_TEXT_PLAIN)))
    }

    @Test
    fun `drop without a bound session is acknowledged`() {
        val surface = surface()
        val clipData = ClipData.newUri(surface.context.contentResolver, "file", Uri.parse("content://test/item/1"))
        val event =
            DragEventBuilder.newBuilder()
                .setAction(DragEvent.ACTION_DROP)
                .setClipDescription(ClipDescription("drag", arrayOf(ClipDescription.MIMETYPE_TEXT_URILIST)))
                .setClipData(clipData)
                .build()

        assertTrue("无会话时不得崩溃", surface.onDragEvent(event))
    }
}
