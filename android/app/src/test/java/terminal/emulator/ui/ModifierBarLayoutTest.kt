package terminal.emulator.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import terminal.emulator.settings.ExtraKey
import terminal.emulator.settings.ExtraKeysStyle
import terminal.emulator.settings.KeyAction
import terminal.emulator.settings.TerminalKeyCatalog
import terminal.emulator.settings.TermuxProperties
import terminal.emulator.settings.extraKeyRowCount

/**
 * `extra-keys` → 键栏槽位的转换（[buildExtraKeySlots] / [extraKeyRowCount]）。
 *
 * 两个函数必须给出**同一个行数**：前者决定画几行，后者决定网格为键栏预留多少高度。
 * 一旦分家，键栏就会盖住终端底部若干行——它盖在 Surface 之上，被盖的行既看不见也
 * 点不到，而日志里没有任何异常。
 */
class ModifierBarLayoutTest {

    /** 默认布局取 termux 上游的两行各七键，共这 14 个键，全部可渲染。 */
    @Test
    fun `the default layout is two rows of seven`() {
        val slots = defaultExtraKeySlots()
        assertEquals(2, slots.size)
        assertEquals(7, slots[0].size)
        assertEquals(7, slots[1].size)
    }

    @Test
    fun `row count matches what is actually rendered`() {
        val layout = TermuxProperties.DEFAULT_EXTRA_KEYS
        assertEquals(buildExtraKeySlots(layout, ExtraKeysStyle.DEFAULT, true).size, extraKeyRowCount(layout))
    }

    /**
     * 只写了 `FN` 的一行不占高度。
     *
     * FN 需要一整套二次映射（未实现），故不渲染；若预留高度仍按原始行数算，键栏下方
     * 会空出一条终端的空白带。
     */
    @Test
    fun `a row of only unsupported keys does not reserve height`() {
        val layout = listOf(listOf(ExtraKey("FN")), listOf(ExtraKey("ESC")))
        assertEquals(1, extraKeyRowCount(layout))
        assertEquals(1, buildExtraKeySlots(layout, ExtraKeysStyle.DEFAULT, true).size)
    }

    /**
     * 键名表之外的键名是字面量文本，不是未知键名。
     *
     * 上游 termux 对 `PRIMARY_KEY_CODES_FOR_STRINGS` 之外的键名原样写出，故
     * `-_-` 这类自定义文本在两个应用里都能用。
     */
    @Test
    fun `unknown key names are sent as literal text`() {
        val layout = listOf(listOf(ExtraKey("NOT_A_KEY"), ExtraKey("ESC")))
        val slots = buildExtraKeySlots(layout, ExtraKeysStyle.DEFAULT, true)
        assertEquals(1, slots.size)
        assertEquals(listOf("NOT_A_KEY", "ESC"), slots[0].map { it.name })
        assertEquals(KeyAction.Text("NOT_A_KEY"), slots[0][0].action)
        assertEquals("NOT_A_KEY", slots[0][0].label)
        assertEquals("Key_NOT_A_KEY", slots[0][0].testTag)
        assertEquals(1, extraKeyRowCount(layout))
    }

    /** 单字符按键按字面量发送：没有键码，也没有特殊动作。 */
    @Test
    fun `single character keys are literals`() {
        val slot = buildExtraKeySlots(listOf(listOf(ExtraKey("/"))), ExtraKeysStyle.DEFAULT, true)[0][0]
        assertEquals(KeyAction.Text("/"), slot.action)
        assertNull(slot.special)
        assertEquals("/", slot.name)
    }

    /** `extra-keys-text-all-caps` 只改键帽；小写字面量仍按小写发送。 */
    @Test
    fun `all caps does not change the text sent by a literal key`() {
        val slot = buildExtraKeySlots(listOf(listOf(ExtraKey("a"))), ExtraKeysStyle.DEFAULT, true)[0][0]
        assertEquals("A", slot.label)
        assertEquals(KeyAction.Text("a"), slot.action)
    }

    /** 有键名的键取键码，且方向键标为可重复（按住连发）。 */
    @Test
    fun `named keys carry a key code and repetition flag`() {
        val slots = buildExtraKeySlots(listOf(listOf(ExtraKey("UP"), ExtraKey("ESC"))), ExtraKeysStyle.DEFAULT, true)[0]
        assertEquals(true, slots[0].repeatable)
        assertEquals(false, slots[1].repeatable)
    }

    /** 特殊键（CTRL/ALT/…）不产生键码，交给键栏自身处理。 */
    @Test
    fun `special keys are handled by the bar itself`() {
        val slot = buildExtraKeySlots(listOf(listOf(ExtraKey("CTRL"))), ExtraKeysStyle.DEFAULT, true)[0][0]
        assertEquals(KeyAction.Special(TerminalKeyCatalog.Special.CTRL), slot.action)
        assertEquals(TerminalKeyCatalog.Special.CTRL, slot.special)
    }

    /**
     * `extra-keys-style` 只改显示字形，`testTag` 必须跨样式稳定。
     *
     * 测试与无障碍定位都按 testTag 找键；字形一变就找不到，等于把「换样式」变成
     * 「换一套控件」。
     */
    @Test
    fun `style changes the label but not the test tag`() {
        val layout = listOf(listOf(ExtraKey("UP"), ExtraKey("HOME")))
        val default = buildExtraKeySlots(layout, ExtraKeysStyle.DEFAULT, true)[0]
        val none = buildExtraKeySlots(layout, ExtraKeysStyle.NONE, true)[0]
        assertEquals(default.map { it.testTag }, none.map { it.testTag })
        assertEquals("↑", default[0].label)
        assertEquals("UP", none[0].label)
    }

    /** `extra-keys-text-all-caps = false` 时字母保持原样；符号永远不受影响。 */
    @Test
    fun `all caps only affects letters`() {
        val layout = listOf(listOf(ExtraKey("Tab")))
        assertEquals("TAB", buildExtraKeySlots(layout, ExtraKeysStyle.ARROWS_ONLY, true)[0][0].label)
        assertEquals("Tab", buildExtraKeySlots(layout, ExtraKeysStyle.ARROWS_ONLY, false)[0][0].label)
        // 有字形的键在两种取值下都一样。
        assertEquals(
            "⇱",
            buildExtraKeySlots(listOf(listOf(ExtraKey("HOME"))), ExtraKeysStyle.ARROWS_ALL, false)[0][0].label,
        )
    }

    /**
     * 五档样式是逐级加字形，不是五个随机外观：`default` 只换方向键与最常用的几个，
     * `arrows-all` 才加 Home/End/PgUp/PgDn，`all` 再加 ESC/CTRL/ALT，`none` 一个都不换。
     */
    @Test
    fun `style glyph sets follow the upstream ladder`() {
        fun label(name: String, style: ExtraKeysStyle) =
            buildExtraKeySlots(listOf(listOf(ExtraKey(name))), style, true)[0][0].label

        // default：方向键与常用符号有字形，Home 仍是文字。
        assertEquals("↑", label("UP", ExtraKeysStyle.DEFAULT))
        assertEquals("↲", label("ENTER", ExtraKeysStyle.DEFAULT))
        assertEquals("HOME", label("HOME", ExtraKeysStyle.DEFAULT))
        // arrows-all：Home/End 也有字形了。
        assertEquals("⇱", label("HOME", ExtraKeysStyle.ARROWS_ALL))
        // all：ESC 等换成 ISO 符号。
        assertEquals("⎋", label("ESC", ExtraKeysStyle.ALL))
        assertEquals("ESC", label("ESC", ExtraKeysStyle.ARROWS_ALL))
        // none：全部保持文字。
        assertEquals("UP", label("UP", ExtraKeysStyle.NONE))
        assertEquals("ENTER", label("ENTER", ExtraKeysStyle.NONE))
    }

    /**
     * 宏键会被渲染成一个宏槽位：宏有播放器（见 `MacroParser`），没有理由把它藏起来。
     *
     * 宏槽位没有单一键码，键帽默认显示宏串。
     */
    @Test
    fun `macro keys become macro slots`() {
        val layout = listOf(listOf(ExtraKey("ESC"), ExtraKey("tmux", macro = "CTRL f d", display = "tmux")))
        val slots = buildExtraKeySlots(layout, ExtraKeysStyle.DEFAULT, true)
        assertEquals(2, slots[0].size)
        val macro = slots[0][1]
        // `extra-keys-text-all-caps` 照常作用于显式 display。
        assertEquals("TMUX", macro.label)
        val action = macro.action
        assertTrue("宏键必须是宏动作: $action", action is KeyAction.Macro)
        assertEquals(3, (action as KeyAction.Macro).steps.size)
        assertEquals(1, extraKeyRowCount(layout))
    }

    /** 宏键帽默认显示宏串（上游亦然：逐记号套别名与显示表，再用空格拼回）。 */
    @Test
    fun `a macro without an explicit display shows the macro text`() {
        val slot = buildExtraKeySlots(
            listOf(listOf(ExtraKey("tmux", macro = "CTRL f d"))),
            ExtraKeysStyle.DEFAULT,
            true,
        )[0][0]
        assertEquals("CTRL F D", slot.label)
    }

    /** `extra-keys-style` 对宏的每个记号分别生效，而不是只认整串。 */
    @Test
    fun `macro labels follow the selected style`() {
        val slot = buildExtraKeySlots(
            listOf(listOf(ExtraKey("tmux", macro = "CTRL f d"))),
            ExtraKeysStyle.ALL,
            true,
        )[0][0]
        assertEquals("⎈ F D", slot.label)
    }

    /** 不可解析的宏（含 FN）不渲染，但同行其余键照常。 */
    @Test
    fun `an unusable macro is dropped without dropping the row`() {
        val layout = listOf(listOf(ExtraKey("ESC"), ExtraKey("bad", macro = "FN f")))
        val slots = buildExtraKeySlots(layout, ExtraKeysStyle.DEFAULT, true)
        assertEquals(listOf("ESC"), slots[0].map { it.name })
        assertEquals(1, extraKeyRowCount(layout))
    }

    /** 只有宏的一行占高度：预留高度必须与画出的键栏同判据。 */
    @Test
    fun `a macro-only row reserves height`() {
        val layout = listOf(listOf(ExtraKey("tmux", macro = "CTRL f d")))
        assertEquals(1, extraKeyRowCount(layout))
        assertEquals(1, buildExtraKeySlots(layout, ExtraKeysStyle.DEFAULT, true).size)
    }

    /**
     * 上游的键名别名：`ESCAPE` 与 `ESC` 等价。
     *
     * 不套别名表时 `ESCAPE` 会被当成未知键名丢掉——同一份 `extra-keys` 在两个应用里
     * 画出的键栏不一样。
     */
    @Test
    fun `upstream key aliases resolve to the same key`() {
        val escape = buildExtraKeySlots(listOf(listOf(ExtraKey("ESCAPE"))), ExtraKeysStyle.DEFAULT, true)[0][0]
        assertEquals(KeyAction.Code(android.view.KeyEvent.KEYCODE_ESCAPE, "ESC"), escape.action)
        assertEquals("ESC", escape.name)

        val control = buildExtraKeySlots(listOf(listOf(ExtraKey("CONTROL"))), ExtraKeysStyle.DEFAULT, true)[0][0]
        assertEquals(TerminalKeyCatalog.Special.CTRL, control.special)

        // 别名指向单字符时按字面量发送（上游：BACKSLASH → `\`）。
        val backslash = buildExtraKeySlots(listOf(listOf(ExtraKey("BACKSLASH"))), ExtraKeysStyle.DEFAULT, true)[0][0]
        assertEquals(KeyAction.Text("\\"), backslash.action)
        assertEquals("\\", backslash.name)
    }

    /**
     * popup 是完整的按键（上游 termux 的 `ExtraKeysInfo`）：字面量按键名走文本，
     * 键名走编码器，特殊键走键栏回调，宏走播放器。
     */
    @Test
    fun `popup survives the conversion as a key`() {
        val literal = buildExtraKeySlots(
            listOf(listOf(ExtraKey("-", popup = ExtraKey("|")))),
            ExtraKeysStyle.DEFAULT,
            true,
        )[0][0]
        assertEquals(KeyAction.Text("|"), literal.popup)

        val code = buildExtraKeySlots(
            listOf(listOf(ExtraKey("-", popup = ExtraKey("ESC")))),
            ExtraKeysStyle.DEFAULT,
            true,
        )[0][0]
        assertEquals(KeyAction.Code(android.view.KeyEvent.KEYCODE_ESCAPE, "ESC"), code.popup)

        val special = buildExtraKeySlots(
            listOf(listOf(ExtraKey("-", popup = ExtraKey("PASTE")))),
            ExtraKeysStyle.DEFAULT,
            true,
        )[0][0]
        assertEquals(KeyAction.Special(TerminalKeyCatalog.Special.PASTE), special.popup)

        val macro = buildExtraKeySlots(
            listOf(listOf(ExtraKey("-", popup = ExtraKey(name = "", macro = "CTRL f d")))),
            ExtraKeysStyle.DEFAULT,
            true,
        )[0][0]
        val action = macro.popup
        assertTrue("popup 宏必须是宏动作: $action", action is KeyAction.Macro)
        assertEquals(3, (action as KeyAction.Macro).steps.size)
    }

    /** 不可用的 popup（FN）不产生长按动作，但主键照常渲染。 */
    @Test
    fun `an unusable popup leaves the key without a long press action`() {
        val slot = buildExtraKeySlots(
            listOf(listOf(ExtraKey("-", popup = ExtraKey("FN")))),
            ExtraKeysStyle.DEFAULT,
            true,
        )[0][0]
        assertNull(slot.popup)
        assertEquals(KeyAction.Text("-"), slot.action)
    }

    /** `display` 覆盖键帽文本，且只看它、不改键码/特殊动作。 */
    @Test
    fun `display overrides the label without changing the key`() {
        val slot =
            buildExtraKeySlots(
                listOf(listOf(ExtraKey("ESC", display = "退出"))),
                ExtraKeysStyle.ALL,
                allCaps = false,
            )[0][0]
        assertEquals("退出", slot.label)
        assertEquals(KeyAction.Code(android.view.KeyEvent.KEYCODE_ESCAPE, "ESC"), slot.action)
    }

    /** `extra-keys-text-all-caps` 对显式 display 同样生效（termux 的按钮样式就是全大写）。 */
    @Test
    fun `all caps applies to the explicit display`() {
        val slot =
            buildExtraKeySlots(
                listOf(listOf(ExtraKey("TAB", display = "next"))),
                ExtraKeysStyle.DEFAULT,
                allCaps = true,
            )[0][0]
        assertEquals("NEXT", slot.label)
    }

    /** 空行不占高度（termux 的解析器同样不接受空行）。 */
    @Test
    fun `empty rows are dropped`() {
        val layout = listOf(emptyList(), listOf(ExtraKey("ESC")))
        assertEquals(1, extraKeyRowCount(layout))
        assertEquals(1, buildExtraKeySlots(layout, ExtraKeysStyle.DEFAULT, true).size)
    }

    /** 自定义布局的行数逐行照搬，不多不少。 */
    @Test
    fun `multi row layouts keep their row count`() {
        val layout =
            listOf(
                listOf(ExtraKey("ESC"), ExtraKey("TAB")),
                listOf(ExtraKey("HOME")),
                listOf(ExtraKey("LEFT"), ExtraKey("DOWN"), ExtraKey("RIGHT")),
            )
        assertEquals(3, extraKeyRowCount(layout))
        val slots = buildExtraKeySlots(layout, ExtraKeysStyle.DEFAULT, true)
        assertEquals(3, slots.size)
        assertTrue(slots.all { it.isNotEmpty() })
    }
}
