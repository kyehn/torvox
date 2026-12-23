package terminal.emulator.remote

import android.view.KeyEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import terminal.emulator.input.KeyModifiers

/** kitty 按键表达式 → `Bridge.processKeyEvent` 参数：键码、修饰位与文本码点。 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class KittyKeyExpressionTest {

    @Test
    fun `plain character passes itself as text`() {
        val stroke = parseKittyKey("a")

        assertEquals(KeyEvent.KEYCODE_A, stroke.keyCode)
        assertEquals(0, stroke.modifiers)
        assertEquals('a'.code, stroke.unicodeChar)
        assertEquals('a'.code, stroke.unshiftedChar)
    }

    @Test
    fun `uppercase and shift modifier mean the same thing`() {
        val uppercase = parseKittyKey("A")
        val explicit = parseKittyKey("shift+a")

        assertEquals(KeyModifiers.SHIFT, uppercase.modifiers)
        assertEquals('A'.code, uppercase.unicodeChar)
        assertEquals(uppercase, explicit)
    }

    @Test
    fun `ctrl suppresses the text so the encoder derives the control code`() {
        val stroke = parseKittyKey("ctrl+a")

        assertEquals(KeyModifiers.CTRL, stroke.modifiers)
        assertEquals(0, stroke.unicodeChar)
        assertEquals('a'.code, stroke.unshiftedChar)
    }

    @Test
    fun `shifted digit uses the shifted symbol`() {
        val stroke = parseKittyKey("shift+1")

        assertEquals(KeyEvent.KEYCODE_1, stroke.keyCode)
        assertEquals('!'.code, stroke.unicodeChar)
        assertEquals('1'.code, stroke.unshiftedChar)
    }

    @Test
    fun `alt keeps the text because the encoder adds the meta prefix`() {
        val stroke = parseKittyKey("alt+-")

        assertEquals(KeyEvent.KEYCODE_MINUS, stroke.keyCode)
        assertEquals(KeyModifiers.ALT, stroke.modifiers)
        assertEquals('-'.code, stroke.unicodeChar)
    }

    @Test
    fun `named keys map to their Android key codes without text`() {
        assertEquals(KeyEvent.KEYCODE_ENTER, parseKittyKey("enter").keyCode)
        assertEquals(KeyEvent.KEYCODE_ESCAPE, parseKittyKey("escape").keyCode)
        assertEquals(KeyEvent.KEYCODE_DPAD_UP, parseKittyKey("up").keyCode)
        assertEquals(KeyEvent.KEYCODE_PAGE_UP, parseKittyKey("page_up").keyCode)
        assertEquals(KeyEvent.KEYCODE_F1, parseKittyKey("f1").keyCode)
        assertEquals(KeyEvent.KEYCODE_F12, parseKittyKey("f12").keyCode)
        assertEquals(0, parseKittyKey("enter").unicodeChar)
    }

    @Test
    fun `modifier order is irrelevant and combinations add up`() {
        val stroke = parseKittyKey("alt+ctrl+shift+f5")

        assertEquals(
            KeyModifiers.ALT or KeyModifiers.CTRL or KeyModifiers.SHIFT,
            stroke.modifiers,
        )
        assertEquals(KeyEvent.KEYCODE_F5, stroke.keyCode)
    }

    @Test
    fun `unknown modifier or key is rejected explicitly`() {
        assertThrows(KittyRemoteException::class.java) { parseKittyKey("hyper+a") }
        assertThrows(KittyRemoteException::class.java) { parseKittyKey("no_such_key") }
        assertThrows(KittyRemoteException::class.java) { parseKittyKey("ctrl+") }
        assertThrows(KittyRemoteException::class.java) { parseKittyKey("中") }
    }

    @Test
    fun `keypad names and plus map to their Android keys`() {
        assertEquals(KeyEvent.KEYCODE_NUMPAD_0, parseKittyKey("kp_0").keyCode)
        assertEquals(KeyEvent.KEYCODE_NUMPAD_9, parseKittyKey("kp_9").keyCode)
        assertEquals(KeyEvent.KEYCODE_NUMPAD_ENTER, parseKittyKey("kp_enter").keyCode)
        assertEquals(KeyEvent.KEYCODE_NUMPAD_ADD, parseKittyKey("kp_add").keyCode)
        assertEquals(KeyEvent.KEYCODE_NUMPAD_DOT, parseKittyKey("kp_decimal").keyCode)
        val plus = parseKittyKey("plus")
        assertEquals(KeyEvent.KEYCODE_PLUS, plus.keyCode)
        assertEquals('+'.code, plus.unicodeChar)
        assertEquals('+'.code, plus.unshiftedChar)
    }

    @Test
    fun `space is a character key`() {
        val stroke = parseKittyKey("space")

        assertEquals(KeyEvent.KEYCODE_SPACE, stroke.keyCode)
        assertTrue(stroke.unicodeChar == ' '.code)
    }
}
