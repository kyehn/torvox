package terminal.emulator.theme

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * 主题名解析的纯逻辑：模式切换只做字符串选择，不碰 JNI、不读硬编码表。
 * 未知名是否报错由调用方（ThemeRepository.byName / 设置清理）裁决，
 * 此处只锁定“同名输入得到同名输出”的透传语义。
 */
class TerminalThemePaletteTest {

    @Test
    fun `fixed mode passes through the stored name`() {
        assertEquals(
            "test_theme",
            resolveTerminalThemeName(
                mode = "fixed",
                fixedName = "test_theme",
                dayName = "test_day",
                nightName = "test_night",
                isDark = true,
            ),
        )
    }

    @Test
    fun `follow system picks night or day by darkness`() {
        assertEquals(
            "test_night",
            resolveTerminalThemeName(
                mode = "follow_system",
                fixedName = "test_theme",
                dayName = "test_day",
                nightName = "test_night",
                isDark = true,
            ),
        )
        assertEquals(
            "test_day",
            resolveTerminalThemeName(
                mode = "follow_system",
                fixedName = "test_theme",
                dayName = "test_day",
                nightName = "test_night",
                isDark = false,
            ),
        )
    }

    @Test
    fun `packed colors become opaque ARGB`() {
        val packed =
            byteArrayOf(0x11, 0x22, 0x33, 0x44, 0x55, 0x66) +
                ByteArray(TerminalTheme.PACKED_COLOR_BYTES - 6) { 0x01 }
        val theme = TerminalTheme.fromPackedColors("test_theme", packed)
        assertEquals(0xFF112233.toInt(), theme.background)
        assertEquals(0xFF445566.toInt(), theme.foreground)
        assertEquals(0xFF010101.toInt(), theme.ansi.first())
        assertEquals(0xFF010101.toInt(), theme.ansi.last())
    }
}
