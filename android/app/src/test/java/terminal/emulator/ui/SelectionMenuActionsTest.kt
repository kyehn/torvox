package terminal.emulator.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

/**
 * 选择菜单链接项显示阈值（纯逻辑，不查可用性）。
 */
class SelectionMenuActionsTest {
    @Test
    fun `OSC8超链接去除首尾空白`() {
        assertEquals("https://osc8.example/", resolveOpenLinkUri("  https://osc8.example/  "))
    }

    @Test
    fun `无超链接或空白超链接返回null`() {
        assertNull(resolveOpenLinkUri(null))
        assertNull(resolveOpenLinkUri("   "))
    }

    @Test
    fun `http与https协议被放行且大小写归一`() {
        assertEquals("http", uriSchemeOf("http://example.com/"))
        assertEquals("https", uriSchemeOf("https://example.com/"))
        assertEquals("https", uriSchemeOf("HTTPS://example.com/"))
    }

    @Test
    fun `非白名单协议取到但不放行`() {
        assertEquals("file", uriSchemeOf("file:///etc/passwd"))
        assertEquals("mailto", uriSchemeOf("mailto:someone@example.com"))
        assertFalse(OPEN_LINK_ALLOWED_SCHEMES.contains(uriSchemeOf("file:///etc/passwd")))
        assertFalse(OPEN_LINK_ALLOWED_SCHEMES.contains(uriSchemeOf("mailto:someone@example.com")))
    }

    @Test
    fun `无协议或协议段非法时返回null`() {
        assertNull(uriSchemeOf("example.com"))
        assertNull(uriSchemeOf("://example.com"))
        assertNull(uriSchemeOf(":example"))
        assertNull(uriSchemeOf("ht tp://example.com"))
        assertNull(uriSchemeOf("1http://example.com"))
        assertNull(uriSchemeOf("h\u00e9llo://example.com"))
        assertNull(uriSchemeOf("http\u00e9://example.com"))
    }

    @Test
    fun `协议段只取首个冒号之前`() {
        assertEquals("http", uriSchemeOf("http://example.com/a:b"))
    }
}
