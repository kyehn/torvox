package terminal.emulator.remote

import android.view.KeyEvent
import terminal.emulator.input.KeyModifiers

/** kitty 按键表达式的解析结果，字段与 `Bridge.processKeyEvent` 一一对应。 */
internal data class KittyKeyStroke(
    val keyCode: Int,
    /** 平台按修饰状态生成的文本码点；0 = 无字符（由编码器按逻辑键推导）。 */
    val unicodeChar: Int,
    /** 无修饰时的码点；0 = 无字符。 */
    val unshiftedChar: Int,
    /** 上游 `key.Mods` 原始位（见 [KeyModifiers]）。 */
    val modifiers: Int,
)

/**
 * 解析 kitty 按键表达式（`ctrl+a`、`shift+alt+f1`、`enter`）。
 *
 * 修饰键顺序任意、可组合：`ctrl`/`control`、`alt`/`option`、`shift`、`super`/`cmd`/`meta`。
 * 键名支持单个字符（大写隐含 Shift）与常用功能键名。未知修饰键或键名抛
 * [KittyRemoteException]：客户端必须知道按键没有发出去，不得静默丢弃。
 */
internal fun parseKittyKey(expression: String): KittyKeyStroke {
    val tokens = expression.trim().split('+')
    if (tokens.any { it.isEmpty() }) throw KittyRemoteException("按键表达式含空段: $expression")
    var modifiers = 0
    for (modifier in tokens.dropLast(1)) {
        modifiers = modifiers or modifierBit(modifier, expression)
    }
    val keyName = tokens.last()
    // 大写单字符隐含 Shift（与 kitty 键名口径一致：`A` 等于 `shift+a`）。
    if (keyName.length == 1 && keyName[0].isUpperCase()) modifiers = modifiers or KeyModifiers.SHIFT
    return resolveKey(keyName, modifiers, expression)
}

private fun modifierBit(token: String, expression: String): Int = when (token.lowercase()) {
    "ctrl", "control" -> KeyModifiers.CTRL
    "alt", "option" -> KeyModifiers.ALT
    "shift" -> KeyModifiers.SHIFT
    "super", "cmd", "command", "meta" -> KeyModifiers.SUPER
    else -> throw KittyRemoteException("不支持的修饰键 '$token': $expression")
}

private fun resolveKey(keyName: String, modifiers: Int, expression: String): KittyKeyStroke {
    if (keyName.length == 1) return characterStroke(keyName[0], modifiers)
    val normalized = keyName.lowercase().replace("_", "").replace("-", "")
    if (normalized == "space") return characterStroke(' ', modifiers)
    if (normalized == "plus") return characterStroke('+', modifiers)
    val keyCode =
        NAMED_KEYS[normalized] ?: throw KittyRemoteException("不支持的键名 '$keyName': $expression")
    return KittyKeyStroke(keyCode = keyCode, unicodeChar = 0, unshiftedChar = 0, modifiers = modifiers)
}

/**
 * 单字符键：Ctrl 组合的文本按上游约定传 0（C0 控制字符由编码器按逻辑键推导），
 * Shift 组合传 Shift 后的符号，其余传字符本身。
 */
private fun characterStroke(character: Char, modifiers: Int): KittyKeyStroke {
    val shift = modifiers and KeyModifiers.SHIFT != 0
    val ctrl = modifiers and KeyModifiers.CTRL != 0
    val lower = character.lowercaseChar()
    val (keyCode, shifted) =
        when {
            lower in 'a'..'z' ->
                KeyEvent.KEYCODE_A + (lower - 'a') to lower.uppercaseChar()

            lower in '0'..'9' ->
                KeyEvent.KEYCODE_0 + (lower - '0') to SHIFTED_DIGITS[lower - '0']

            else -> {
                val punctuation = PUNCTUATION[lower]
                if (punctuation == null) {
                    throw KittyRemoteException("不支持的字符键: $character")
                }
                punctuation.first to punctuation.second
            }
        }
    val unicodeChar =
        when {
            ctrl -> 0
            shift -> shifted.code
            else -> lower.code
        }
    return KittyKeyStroke(
        keyCode = keyCode,
        unicodeChar = unicodeChar,
        unshiftedChar = lower.code,
        modifiers = modifiers,
    )
}

/** 数字键 Shift 后的符号，下标为数字本身。 */
private const val SHIFTED_DIGITS = ")!@#$%^&*("

/** 标点键：`基础字符 -> (Android 键码, Shift 后字符)`。 */
private val PUNCTUATION: Map<Char, Pair<Int, Char>> =
    mapOf(
        ' ' to (KeyEvent.KEYCODE_SPACE to ' '),
        '+' to (KeyEvent.KEYCODE_PLUS to '+'),
        '-' to (KeyEvent.KEYCODE_MINUS to '_'),
        '=' to (KeyEvent.KEYCODE_EQUALS to '+'),
        '[' to (KeyEvent.KEYCODE_LEFT_BRACKET to '{'),
        ']' to (KeyEvent.KEYCODE_RIGHT_BRACKET to '}'),
        '\\' to (KeyEvent.KEYCODE_BACKSLASH to '|'),
        ';' to (KeyEvent.KEYCODE_SEMICOLON to ':'),
        '\'' to (KeyEvent.KEYCODE_APOSTROPHE to '"'),
        ',' to (KeyEvent.KEYCODE_COMMA to '<'),
        '.' to (KeyEvent.KEYCODE_PERIOD to '>'),
        '/' to (KeyEvent.KEYCODE_SLASH to '?'),
        '`' to (KeyEvent.KEYCODE_GRAVE to '~'),
    )

/**
 * 具名键（名字去掉 `_`/`-` 并小写后查表）。
 *
 * 不含 `set-window-title` 那类终端无法表达的动作；`f1..f12` 由循环生成，
 * Android 没有 f13 以上的键码，超出即明确报错。
 */
private val NAMED_KEYS: Map<String, Int> =
    buildMap {
        put("enter", KeyEvent.KEYCODE_ENTER)
        put("return", KeyEvent.KEYCODE_ENTER)
        put("escape", KeyEvent.KEYCODE_ESCAPE)
        put("esc", KeyEvent.KEYCODE_ESCAPE)
        put("tab", KeyEvent.KEYCODE_TAB)
        put("backspace", KeyEvent.KEYCODE_DEL)
        put("insert", KeyEvent.KEYCODE_INSERT)
        put("delete", KeyEvent.KEYCODE_FORWARD_DEL)
        put("home", KeyEvent.KEYCODE_MOVE_HOME)
        put("end", KeyEvent.KEYCODE_MOVE_END)
        put("pageup", KeyEvent.KEYCODE_PAGE_UP)
        put("pagedown", KeyEvent.KEYCODE_PAGE_DOWN)
        put("up", KeyEvent.KEYCODE_DPAD_UP)
        put("down", KeyEvent.KEYCODE_DPAD_DOWN)
        put("left", KeyEvent.KEYCODE_DPAD_LEFT)
        put("right", KeyEvent.KEYCODE_DPAD_RIGHT)
        put("menu", KeyEvent.KEYCODE_MENU)
        put("capslock", KeyEvent.KEYCODE_CAPS_LOCK)
        put("scrolllock", KeyEvent.KEYCODE_SCROLL_LOCK)
        put("printscreen", KeyEvent.KEYCODE_SYSRQ)
        put("pause", KeyEvent.KEYCODE_BREAK)
        for (index in 1..12) {
            put("f$index", KeyEvent.KEYCODE_F1 + index - 1)
        }
        // kitty 的数字小键盘键名：Android 有对应键码，原生键映射把它们编码为
        // 上游 Numpad* 逻辑键（小键盘模式关闭时与普通数字/运算符同义）。
        for (index in 0..9) {
            put("kp$index", KeyEvent.KEYCODE_NUMPAD_0 + index)
        }
        put("kpdecimal", KeyEvent.KEYCODE_NUMPAD_DOT)
        put("kpdivide", KeyEvent.KEYCODE_NUMPAD_DIVIDE)
        put("kpmultiply", KeyEvent.KEYCODE_NUMPAD_MULTIPLY)
        put("kpsubtract", KeyEvent.KEYCODE_NUMPAD_SUBTRACT)
        put("kpadd", KeyEvent.KEYCODE_NUMPAD_ADD)
        put("kpenter", KeyEvent.KEYCODE_NUMPAD_ENTER)
        put("kpequal", KeyEvent.KEYCODE_NUMPAD_EQUALS)
        put("kpseparator", KeyEvent.KEYCODE_NUMPAD_COMMA)
    }
