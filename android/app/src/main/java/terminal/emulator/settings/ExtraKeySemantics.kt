package terminal.emulator.settings

import terminal.emulator.runtime.LogUtil

/** 单个修饰键按钮高度（dp）。网格预留高度按行数由它派生（见 TerminalRuntime 的 MODIFIER_BAR_HEIGHT_DP）。 */
internal const val BUTTON_HEIGHT_DP = 36

/**
 * 键栏上一个键「按下时做什么」。
 *
 * 四种动作互斥：走原生键编码器的逻辑键、键栏自身的特殊动作、直接写出的字面量文本、
 * 宏。主键与长按次级键（`popup`）共用这一套动作——上游 termux 的 popup 就是一个
 * 完整的按键，故两者的语义必须一致，不能一个按键名一个当纯文本。
 */
sealed interface KeyAction {
    /** 走原生键编码器的逻辑键（方向键、ESC、F1……）。 */
    data class Code(val keyCode: Int, val name: String) : KeyAction

    /** 键栏自身处理的动作：CTRL/ALT/DRAWER/SCROLL/KEYBOARD/PASTE。 */
    data class Special(val special: TerminalKeyCatalog.Special) : KeyAction

    /** 直接写出的文本（`/`、`|` 等字面量按键）。 */
    data class Text(val text: String) : KeyAction

    /** 宏：按顺序发一串键（`{macro: "CTRL f d"}`）。 */
    data class Macro(val steps: List<MacroStep>) : KeyAction
}

/**
 * 一个 `extra-keys` 项的解析结果。
 *
 * 「能不能渲染」与「渲染成什么」必须同源：两处各判一次就会出现「判为可用却拿不到
 * 动作」的空档，键帽画出来却点了没反应。
 */
internal sealed interface KeyResolution {
    /** 可渲染：动作与归一键名（测试标签、连发判据都用它）。 */
    data class Resolved(val action: KeyAction, val normalizedName: String) : KeyResolution

    /** 不可渲染：原因（写进日志，让用户知道这个键去哪了）。 */
    data class Unusable(val reason: String) : KeyResolution
}

/**
 * `extra-keys` 一项 → 它的动作。
 *
 * 单一判据：含 `FN` 的宏不可用（本应用没有 FN 二次映射）、`FN` 需要一整套二次映射
 * （未实现）、`SHIFT` 需要一整套粘滞修饰态（本应用只有 CTRL/ALT），三者都不渲染。其余
 * 没有键码的键名按上游语义是字面量文本——termux 里 `-_-` 就是发送这三个字符，不是未知
 * 键名。
 */
internal fun resolveKey(key: ExtraKey): KeyResolution {
    val macro = key.macro
    if (macro != null) {
        val steps = MacroParser.parse(macro)
        return if (steps == null) {
            KeyResolution.Unusable("macro '$macro' is not supported")
        } else {
            KeyResolution.Resolved(KeyAction.Macro(steps), TerminalKeyCatalog.normalizeKeyName(key.name))
        }
    }
    val normalized = TerminalKeyCatalog.normalizeKeyName(key.name)
    val special = TerminalKeyCatalog.specialFor(normalized)
    val keyCode = TerminalKeyCatalog.keyCodeFor(normalized)
    return when {
        special == TerminalKeyCatalog.Special.FN -> KeyResolution.Unusable("FN is not supported")

        special != null -> KeyResolution.Resolved(KeyAction.Special(special), normalized)

        normalized == "SHIFT" -> KeyResolution.Unusable("SHIFT is not supported")

        keyCode != null -> KeyResolution.Resolved(KeyAction.Code(keyCode, normalized), normalized)

        // 上游把键名表之外的键名整串当文本发送（`TerminalExtraKeys` 的 else 分支）。
        else ->
            KeyResolution.Resolved(
                KeyAction.Text(TerminalKeyCatalog.literalText(key.name, normalized)),
                normalized,
            )
    }
}

/**
 * `popup`（长按次级键）→ 它的动作；不可用时为 null（长按无动作）。
 *
 * popup 与主键同构：键名走编码器、特殊键走键栏回调、宏走播放器。上游 termux 的
 * popup 就是完整的按键（`ExtraKeysInfo.normalizeKeyConfig`），故这里复用
 * [resolveKey] 而不是另写一套判定。
 */
internal fun resolvePopup(popup: ExtraKey): KeyAction? = when (val resolution = resolveKey(popup)) {
    is KeyResolution.Resolved -> resolution.action

    is KeyResolution.Unusable -> {
        LogUtil.warn("ExtraKeys", "extra-keys: popup ${resolution.reason}; long-press action dropped")
        null
    }
}

/**
 * 这个按键是否会被渲染。
 *
 * 与 `ModifierBar.buildExtraKeySlots` 同一判据（[resolveKey]）：任何一侧单独写一份判定都会让
 * 「预留的行数」与「实际画出的行数」分家。
 */
internal fun isRenderableKey(key: ExtraKey): Boolean = resolveKey(key) is KeyResolution.Resolved

/**
 * 键栏实际渲染的行数，供网格预留高度使用。
 *
 * 必须与 `ModifierBar.buildExtraKeySlots` 给出同一个数：预留高度与实际键栏高度一旦分家，
 * 键栏就会盖住终端底部若干行——它盖在 Surface 之上，被盖的行既看不见也点不到。空行与
 * 整行都被过滤掉的行（例如只写了 `FN`）不算行。
 */
internal fun extraKeyRowCount(rows: List<List<ExtraKey>>): Int = rows.count { row -> row.any { isRenderableKey(it) } }

/** 单键高度（dp）：`terminal-toolbar-height` 是相对默认值的缩放系数。 */
internal fun buttonHeightDp(scale: Float): Float = BUTTON_HEIGHT_DP * scale
