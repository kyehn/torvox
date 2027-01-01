package terminal.emulator

import android.annotation.SuppressLint
import android.app.Application
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.core.content.FileProvider
import androidx.test.core.app.ApplicationProvider
import io.mockk.mockk
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import terminal.emulator.runtime.TerminalRuntime
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * 选区复制与分享的载荷上限。
 *
 * 大回滚区全选可达数百万字符，全部塞进 `EXTRA_TEXT` 会超过 Binder 事务上限，
 * `startActivity` 抛 `TransactionTooLargeException`——分享按钮变成崩溃入口。
 *
 * 截断点落在代理对中间时多取一字符保住完整码点：孤立的代理项进剪贴板或
 * Intent 后会被目标应用显示成替换字符，等于在边界处凭空造出一个乱码。
 *
 * 复制超过上限时仅取后段（`DESIGN.md`「文本选择」节）：选区尾端是最新输出。
 * 分享超过上限时完整文本写入应用缓存，只向目标传一次性授权的 `content://` URI。
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SelectionPayloadLimitTest {
    @Before
    fun resetFileProviderRoots() {
        // Robolectric 每个用例给独立 cache 根目录，AndroidX 的 provider 路径表却按 authority 静态缓存；
        // 不清会让同一测试类里第二个分享用例拿上一用例的旧根目录。
        val field = FileProvider::class.java.getDeclaredField("sCache")
        field.isAccessible = true
        val cache = field.get(null)
        check(cache is MutableMap<*, *>) { "FileProvider.sCache 类型变化，更新此清理" }
        cache.clear()
    }

    private fun managerWithText(text: String): SelectionManager {
        val application = ApplicationProvider.getApplicationContext<Application>()
        return SelectionManager(
            terminalState =
            MutableStateFlow(
                TerminalState(
                    selection =
                    SelectionState(
                        active = true,
                        start = SelectionAnchor(0, 0),
                        end = SelectionAnchor(0, 1),
                        selectedText = text,
                    ),
                ),
            ),
            runtime = mockk<TerminalRuntime>(relaxed = true),
            context = application,
            scope = CoroutineScope(Dispatchers.Unconfined),
        )
    }

    private fun sharedTarget(manager: SelectionManager): Intent {
        manager.shareSelection()
        // 分享的提取与写文件在 IO 线程：等 chooser 真正发出再断言，不假设同步完成。
        val application = ApplicationProvider.getApplicationContext<Application>()
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5)
        while (System.nanoTime() < deadline) {
            val chooser = shadowOf(application).nextStartedActivity
            if (chooser != null) {
                return requireNotNull(chooser.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java))
            }
            Thread.sleep(10)
        }
        throw AssertionError("shareSelection 未在 5 秒内发出 chooser")
    }

    private fun readSharedFile(target: Intent): String {
        val application = ApplicationProvider.getApplicationContext<Application>()
        val uri = requireNotNull(target.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java))
        assertNull("超限分享不得再把完整文本塞进 EXTRA_TEXT", target.getStringExtra(Intent.EXTRA_TEXT))
        assertTrue(
            "必须授予目标一次性读权限",
            target.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION != 0,
        )
        return requireNotNull(application.contentResolver.openInputStream(uri)).bufferedReader().use { it.readText() }
    }

    @Test
    fun `share writes oversized selection to a granted content uri`() {
        val text = "a".repeat(CLIPBOARD_TEXT_MAX_LENGTH * 3)
        val target = sharedTarget(managerWithText(text))

        val shared = readSharedFile(target)

        assertEquals(text.length, shared.length)
        assertEquals(text, shared)
    }

    @Test
    fun `share keeps the tail of an oversized selection`() {
        val text = "a".repeat(CLIPBOARD_TEXT_MAX_LENGTH) + "TAIL"
        val target = sharedTarget(managerWithText(text))

        val shared = readSharedFile(target)

        assertEquals(text, shared)
        assertTrue("超限选区文件保留完整内容", shared.endsWith("TAIL"))
    }

    @Test
    fun `share keeps the surrogate pair intact at the truncation boundary`() {
        // 超过上限后走整段文件，不得截断在代理对中间。
        val text = "😀" + "a".repeat(CLIPBOARD_TEXT_MAX_LENGTH - 1)
        val target = sharedTarget(managerWithText(text))

        val shared = readSharedFile(target)

        assertEquals(text, shared)
        assertTrue("完整文件不留下半个代理项", shared.startsWith("😀"))
    }

    @Test
    fun `share file is capped keeping the tail`() {
        val text = "a".repeat(SHARE_TEXT_MAX_LENGTH) + "TAIL"
        val target = sharedTarget(managerWithText(text))

        val shared = readSharedFile(target)

        assertEquals(SHARE_TEXT_MAX_LENGTH, shared.length)
        assertTrue("超上限分享只取后段", shared.endsWith("TAIL"))
    }

    @Test
    fun `a dropped uri releases the drag permission when the paste completes`() {
        val file = File.createTempFile("dropped", ".txt").apply { writeText("hi") }
        val released = CountDownLatch(1)

        managerWithText("").pasteDroppedUris(listOf(Uri.fromFile(file))) { released.countDown() }

        assertTrue("复制结束后必须释放拖放授权", released.await(5, TimeUnit.SECONDS))
    }

    @Test
    fun `an unreadable dropped uri still releases the drag permission`() {
        val released = CountDownLatch(1)

        managerWithText("").pasteDroppedUris(listOf(Uri.parse("content://no-such-provider/item"))) {
            released.countDown()
        }

        assertTrue("读取失败也必须释放拖放授权", released.await(5, TimeUnit.SECONDS))
    }

    @Test
    fun `an empty drop releases the drag permission immediately`() {
        var released = false

        managerWithText("").pasteDroppedUris(emptyList()) { released = true }

        assertTrue(released)
    }

    @Test
    fun `each share writes a new file instead of rewriting the last one`() {
        val oversized = "a".repeat(CLIPBOARD_TEXT_MAX_LENGTH * 3)
        val first = sharedTarget(managerWithText(oversized)).getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        val second = sharedTarget(managerWithText(oversized)).getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)

        assertTrue("在途 URI 的内容不得被下一次分享改写", first != second)
    }

    @Test
    fun `share keeps text extra when the selection fits the limit`() {
        val text = "a".repeat(CLIPBOARD_TEXT_MAX_LENGTH)
        val target = sharedTarget(managerWithText(text))

        assertEquals(text, target.getStringExtra(Intent.EXTRA_TEXT))
        assertNull(target.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java))
    }

    @Test
    @SuppressLint("DeprecatedCall") // primaryClip/getPrimaryClip: no @Deprecated in API 37; slack-lint rule data lag
    fun `copy keeps the tail of an oversized selection`() {
        val application = ApplicationProvider.getApplicationContext<Application>()
        val manager = managerWithText("a".repeat(CLIPBOARD_TEXT_MAX_LENGTH) + "TAIL")

        manager.copySelectionToClipboard()

        val clipboard = application.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val copied = clipboard.primaryClip?.getItemAt(0)?.text?.toString()
        assertEquals(CLIPBOARD_TEXT_MAX_LENGTH, copied?.length)
        assertTrue("超长选区只取后段", copied?.endsWith("TAIL") == true)
    }

    @Test
    @SuppressLint("DeprecatedCall") // primaryClip/getPrimaryClip: no @Deprecated in API 37; slack-lint rule data lag
    fun `copy keeps the surrogate pair intact at the truncation boundary`() {
        val application = ApplicationProvider.getApplicationContext<Application>()
        val manager = managerWithText("😀" + "a".repeat(CLIPBOARD_TEXT_MAX_LENGTH - 1))

        manager.copySelectionToClipboard()

        val clipboard = application.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val copied = clipboard.primaryClip?.getItemAt(0)?.text?.toString()
        assertEquals(CLIPBOARD_TEXT_MAX_LENGTH + 1, copied?.length)
        assertTrue("截断不得留下半个代理项", copied?.startsWith("😀") == true)
    }
}
