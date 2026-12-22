package terminal.emulator.runtime

import android.annotation.SuppressLint
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowClipboardManager

/**
 * ClipboardAccess write/read semantics: a plain-text write round-trips
 * through `clipboardText()`, the clip label survives, and an empty
 * clipboard reports `Ok(null)` — 空剪贴板是合法状态，必须与读取失败
 * （`Result.failure`）可区分，否则 OSC 52 应答会把失败说成空剪贴板。
 */
@RunWith(RobolectricTestRunner::class)
class ClipboardAccessTest {

    private lateinit var access: ClipboardAccess

    @Before
    fun setUp() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        access = ClipboardAccess(context, "Test")
    }

    @Test
    fun `plain write round trip preserves content`() {
        access.setClipboardText("osc-52-content")
        assertEquals(
            "osc-52-content",
            access.clipboardText().getOrNull(),
        )
    }

    @Test
    @SuppressLint("DeprecatedCall") // primaryClip/getPrimaryClip: no @Deprecated in API 37; slack-lint rule data lag
    fun `clipboard label is preserved`() {
        access.setClipboardText("content", label = "custom label")
        val manager = ApplicationProvider.getApplicationContext<Context>()
            .getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
        assertEquals("custom label", manager.primaryClip?.description?.label)
        assertEquals("content", manager.primaryClip?.getItemAt(0)?.text?.toString())
    }

    @Test
    @SuppressLint("DeprecatedCall")
    fun `written clip is marked sensitive so the system hides its preview`() {
        access.setClipboardText("secret-token")
        val manager = ApplicationProvider.getApplicationContext<Context>()
            .getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
        val sensitive =
            manager.primaryClip?.description?.extras
                ?.getBoolean(android.content.ClipDescription.EXTRA_IS_SENSITIVE)
        assertEquals(true, sensitive)
    }

    @Test
    fun `empty clipboard reads as empty not failure`() {
        val result = access.clipboardText()
        assertTrue("空剪贴板不是读取失败", result.isSuccess)
        assertNull(result.getOrNull())
    }

    @Test
    fun `hasClipboardText is false on empty clipboard`() {
        // Pre-condition: a prior test may have left clip text; clear it.
        org.junit.Assert.assertFalse(
            "empty/fresh clipboard must report no text",
            access.hasClipboardText(),
        )
    }

    @Test
    fun `hasClipboardText is true after a write`() {
        access.setClipboardText("paste-me")
        org.junit.Assert.assertTrue(
            "clipboard with text must report hasClipboardText",
            access.hasClipboardText(),
        )
    }

    /**
     * 远端发空载荷的 OSC 52 写入把剪贴板清空后，剪贴板里没有可粘贴的文本：
     * 粘贴菜单据此 MUST NOT 给出 PASTE——给出的话点下去什么也不会发生。
     */
    @Test
    fun `hasClipboardText is false for an empty-text clip`() {
        access.setClipboardText("")
        assertEquals(
            "空载荷写入须把剪贴板内容清空",
            "",
            access.clipboardText().getOrNull(),
        )
        org.junit.Assert.assertFalse(
            "clip with empty text must not report hasClipboardText",
            access.hasClipboardText(),
        )
    }

    /**
     * 非文本剪贴（复制了一个链接 / 一张图片）在平台上 `hasPrimaryClip()` 为真，
     * 但没有任何可粘贴文本。粘贴菜单若据此提供 PASTE，点下去只会得到「剪贴板无文本」
     * ——正是该接口声称要消除的反馈，故此处钉住 hasClipboardText 只为文本项返回真。
     */
    @Test
    @SuppressLint("DeprecatedCall") // 剪贴板读写无替代面：测试必须构造真实非文本 clip
    fun `hasClipboardText is false for a non-text clip`() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val manager = context.getSystemService(Context.CLIPBOARD_SERVICE)
            as android.content.ClipboardManager
        val uri = android.net.Uri.parse("content://terminal.emulator.test/link")
        manager.setPrimaryClip(
            android.content.ClipData.newRawUri("copied link", uri),
        )
        org.junit.Assert.assertFalse(
            "clip with no text must not report hasClipboardText",
            access.hasClipboardText(),
        )
    }

    /**
     * 非文本剪贴必须只读描述就判否：菜单的反复显隐不应为一个不可能粘贴的 URI/图片
     * 调用 `getPrimaryClip()`，触发 Android 12+ 的剪贴板读取提示。
     */
    @Test
    @Config(shadows = [ClipboardAccessTest.ContentReadRejectingClipboard::class])
    @SuppressLint("DeprecatedCall")
    fun `hasClipboardText rejects a non-text clip without reading its content`() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val manager = context.getSystemService(Context.CLIPBOARD_SERVICE)
            as android.content.ClipboardManager
        manager.setPrimaryClip(
            android.content.ClipData.newRawUri(
                "copied link",
                android.net.Uri.parse("content://terminal.emulator.test/link"),
            ),
        )

        org.junit.Assert.assertFalse(access.hasClipboardText())
    }

    /** 一旦读取剪贴内容即让用例失败，证明非文本分支只使用描述。 */
    @Implements(android.content.ClipboardManager::class)
    class ContentReadRejectingClipboard : ShadowClipboardManager() {
        @Implementation
        override fun getPrimaryClip(): android.content.ClipData? =
            throw AssertionError("non-text clip content must not be read")
    }

    /**
     * Android 10+ 应用失焦时系统拒绝写剪贴板（SecurityException），而 OSC 52 的写入
     * 恰恰常发生在后台。写入失败必须就地记日志消化，不得外抛——渲染循环外层 catch
     * 会把它记成「pollAll failed」并把同帧后续的剪贴板读取应答一并丢弃。
     */
    @Test
    @Config(shadows = [ClipboardAccessTest.SecurityRejectingClipboard::class])
    fun `setClipboardText swallows system rejection instead of throwing`() {
        // shadow 使 setPrimaryClip 抛 SecurityException，模拟系统拒绝后台写入。
        access.setClipboardText("rejected-content")
        // 不抛即通过：异常被 runCatching 消化，渲染循环继续。
        assertTrue(
            "先前写入的剪贴内容不受被拒写入影响",
            access.clipboardText().getOrNull() != "rejected-content",
        )
    }

    /** 让 [android.content.ClipboardManager.setPrimaryClip] 抛出系统拒绝异常。 */
    @Implements(android.content.ClipboardManager::class)
    class SecurityRejectingClipboard : ShadowClipboardManager() {
        @Implementation
        override fun setPrimaryClip(clip: android.content.ClipData): Unit =
            throw SecurityException("Permission Denial: not allowed to set clipboard")
    }
}
