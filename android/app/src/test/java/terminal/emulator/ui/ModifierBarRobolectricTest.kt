package terminal.emulator.ui

import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeLeft
import androidx.compose.ui.test.swipeRight
import androidx.compose.ui.unit.height
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import terminal.emulator.input.ModifierState
import terminal.emulator.input.toggled
import terminal.emulator.settings.ExtraKey
import terminal.emulator.settings.ExtraKeysStyle
import terminal.emulator.settings.MacroStep

/**
 * JVM (Robolectric) Compose tests for [ModifierBar] — proof that pure-UI semantics run WITHOUT an
 * emulator. ModifierBar has no JNI dependency, so it is the reference case for "backend/frontend
 * separation in tests" (see docs/specification/TESTING.md §Instrumented 方法论).
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class ModifierBarRobolectricTest {

    @get:Rule val composeRule = createComposeRule()

    private fun setModifierBar() {
        composeRule.setContent {
            MaterialTheme {
                var ctrl by remember { mutableStateOf(ModifierState.Off) }
                var alt by remember { mutableStateOf(ModifierState.Off) }
                ModifierBar(
                    onSubmit = {},
                    onKeyboardClick = {},
                    onKey = { _, _ -> false },
                    ctrlState = ctrl,
                    altState = alt,
                    onToggleCtrl = { ctrl = ctrl.toggled() },
                    onToggleAlt = { alt = alt.toggled() },
                )
            }
        }
    }

    @Test
    fun `ctrl key visible and toggles selection state`() {
        setModifierBar()
        composeRule.onNodeWithTag("Key_CTRL").assertIsDisplayed()
        composeRule.onNodeWithTag("Key_CTRL").assertIsNotSelected()
        composeRule.onNodeWithTag("Key_CTRL").performClick()
        composeRule.onNodeWithTag("Key_CTRL").assertIsSelected()
    }

    @Test
    fun `arrow keys and common keys are rendered`() {
        setModifierBar()
        composeRule.onNodeWithTag("Key_\u2191").assertIsDisplayed()
        composeRule.onNodeWithTag("Key_HOME").assertIsDisplayed()
        composeRule.onNodeWithTag("Key_ESC").assertIsDisplayed()
        composeRule.onNodeWithTag("Key_TAB").assertIsDisplayed()
    }

    private fun setClickCountingBar(onKey: (Int, Int) -> Boolean) {
        composeRule.setContent {
            MaterialTheme {
                ModifierBar(onSubmit = {}, onKeyboardClick = {}, onKey = onKey)
            }
        }
    }

    /** 抽屉键的点击与粘贴计数：两条互斥断言共用同一夹具。 */
    private class DrawerCounters {
        var pastes = 0
        var drawerOpens = 0
    }

    /** 装上只计数抽屉键与粘贴键的键栏；其余按键回调无副作用。 */
    private fun setDrawerCountingBar(counters: DrawerCounters) {
        composeRule.setContent {
            MaterialTheme {
                ModifierBar(
                    onSubmit = {},
                    onKeyboardClick = {},
                    onKey = { _, _ -> false },
                    onDrawerClick = { counters.drawerOpens++ },
                    onPasteClick = { counters.pastes++ },
                )
            }
        }
    }

    @Test
    fun `key exposes a button click action for TalkBack activation`() {
        var clicks = 0
        setClickCountingBar { _, _ ->
            clicks++
            true
        }
        composeRule.onNodeWithTag("Key_ESC").assertHasClickAction()
        composeRule
            .onNodeWithTag("Key_ESC")
            .performSemanticsAction(SemanticsActions.OnClick)
        composeRule.waitForIdle()
        org.junit.Assert.assertEquals("semantics click must fire the key", 1, clicks)
    }

    @Test
    fun `plain extra key fires on release within slop`() {
        // spec modifier-bar-interaction 松手确认：单击在抬手时触发一次；
        // 任一阶段滑出触摸容差即取消，底部上滑不再误触按键。
        var clicks = 0
        setClickCountingBar { _, _ ->
            clicks++
            true
        }
        composeRule.onNodeWithTag("Key_ESC").performTouchInput {
            down(center)
            up()
        }
        composeRule.waitForIdle()
        org.junit.Assert.assertEquals(
            "tap must fire once on release",
            1,
            clicks,
        )
    }

    @Test
    fun `slide off key cancels the tap without firing`() {
        // 底部上滑误触回归：按下后滑出按键再松手，不得触发。
        var clicks = 0
        setClickCountingBar { _, _ ->
            clicks++
            true
        }
        composeRule.onNodeWithTag("Key_ESC").performTouchInput {
            down(center)
            moveBy(Offset(0f, -300f))
            up()
        }
        composeRule.waitForIdle()
        org.junit.Assert.assertEquals(
            "swipe off the key must not fire",
            0,
            clicks,
        )
    }

    @Test
    fun `configurable ctrl key toggles selected on tap`() {
        // Termux 对等接线：点击必须使 CTRL 进入 armed（selected）态，
        // 对应设备场景「修饰键可以切换状态」曾回归为 Selected=false。
        var ctrl by mutableStateOf(ModifierState.Off)
        composeRule.setContent {
            MaterialTheme {
                ModifierBar(
                    onSubmit = {},
                    onKeyboardClick = {},
                    onKey = { _, _ -> false },
                    ctrlState = ctrl,
                    onToggleCtrl = { ctrl = ctrl.toggled() },
                )
            }
        }
        composeRule.onNodeWithTag("Key_CTRL").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("Key_CTRL").assertIsSelected()
    }

    @Test
    fun `plain extra keys route through the encoder with the android keycode`() {
        // 键栏不再自带转义序列表（ToolbarKey.sequence 已删）：每次点击只允许
        // 上送 Android 键码，字节由原生编码器产出。
        val sent = mutableListOf<Pair<Int, Int>>()
        composeRule.setContent {
            MaterialTheme {
                ModifierBar(onSubmit = {}, onKeyboardClick = {}, onKey = { keyCode, modifiers ->
                    sent.add(keyCode to modifiers)
                    true
                })
            }
        }
        composeRule.onNodeWithTag("Key_PGUP").performClick()
        composeRule.waitForIdle()
        org.junit.Assert.assertEquals(
            listOf(android.view.KeyEvent.KEYCODE_PAGE_UP to 0),
            sent,
        )
    }

    @Test
    fun `ctrl sticky key routes upstream modifier bits to the encoder`() {
        // 粘滞 CTRL 点亮后点 PGUP：上送的必须是上游 key.Mods 的 CTRL 位（2），
        // 且 Once 态被消费。
        val sent = mutableListOf<Pair<Int, Int>>()
        var consumed = 0
        composeRule.setContent {
            MaterialTheme {
                ModifierBar(
                    onSubmit = {},
                    onKeyboardClick = {},
                    onKey = { keyCode, modifiers ->
                        sent.add(keyCode to modifiers)
                        true
                    },
                    onConsumeModifiers = { consumed++ },
                    ctrlState = ModifierState.Once,
                )
            }
        }
        composeRule.onNodeWithTag("Key_PGUP").performClick()
        composeRule.waitForIdle()
        org.junit.Assert.assertEquals(
            listOf(android.view.KeyEvent.KEYCODE_PAGE_UP to terminal.emulator.input.KeyModifiers.CTRL),
            sent,
        )
        org.junit.Assert.assertEquals(1, consumed)
    }

    @Test
    fun `keys without a keycode are not sent`() {
        // DRAWER/SCROLL 必须走自己的回调，不得进入按键编码通道。
        val sent = mutableListOf<Pair<Int, Int>>()
        var drawerOpens = 0
        composeRule.setContent {
            MaterialTheme {
                ModifierBar(
                    onSubmit = {},
                    onKeyboardClick = {},
                    onKey = { keyCode, modifiers ->
                        sent.add(keyCode to modifiers)
                        true
                    },
                    onDrawerClick = { drawerOpens++ },
                )
            }
        }
        composeRule.onNodeWithTag("Key_DRAWER").performClick()
        composeRule.waitForIdle()
        org.junit.Assert.assertTrue("DRAWER 不得进入按键编码通道", sent.isEmpty())
        org.junit.Assert.assertEquals(1, drawerOpens)
    }

    @Test
    fun `keyboard special key toggles the soft keyboard`() {
        // `extra-keys` 里的 `KEYBOARD` 是 termux 的软键盘行为键：按下必须触发切换动作，
        // 而不是画出一个有动画、无反应的键帽。
        var toggles = 0
        composeRule.setContent {
            MaterialTheme {
                ModifierBar(
                    onSubmit = {},
                    onKeyboardClick = { toggles++ },
                    onKey = { _, _ -> false },
                    layout =
                    buildExtraKeySlots(
                        listOf(listOf(ExtraKey("KEYBOARD"))),
                        ExtraKeysStyle.DEFAULT,
                        true,
                    ),
                )
            }
        }
        composeRule.onNodeWithTag("Key_KEYBOARD").performClick()
        composeRule.waitForIdle()
        org.junit.Assert.assertEquals(1, toggles)
    }

    @Test
    fun `swipe left enters text input page and swipe right returns`() {
        // DESIGN.md 修饰键栏节「支持左右滑动在按键页与文本输入页之间切换」：分页器两页
        // （按键页 → 文本输入页），此前两向滑动都没有覆盖。
        setModifierBar()
        composeRule.onNodeWithTag("TextInputPage").assertDoesNotExist()
        composeRule.onNodeWithTag("ModifierBarPager").performTouchInput { swipeLeft() }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("TextInputPage").assertIsDisplayed()
        composeRule.onNodeWithTag("ModifierBarPager").performTouchInput { swipeRight() }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("TextInputPage").assertDoesNotExist()
        composeRule.onNodeWithTag("Key_ESC").assertIsDisplayed()
    }

    @Test
    fun `text input page keeps the height of a single row key layout`() {
        // 预留高度按 extra-keys 行数算；文本页若固定两行，单行布局下会多盖住
        // 终端一行，滑页时键栏还会跳高。两条都从分页器高度直接量。
        composeRule.setContent {
            MaterialTheme {
                ModifierBar(
                    onSubmit = {},
                    onKeyboardClick = {},
                    onKey = { _, _ -> false },
                    layout =
                    buildExtraKeySlots(
                        listOf(listOf(ExtraKey("ESC"))),
                        ExtraKeysStyle.DEFAULT,
                        true,
                    ),
                )
            }
        }
        val keyPageHeight =
            composeRule.onNodeWithTag("ModifierBarPager").getUnclippedBoundsInRoot().height
        composeRule.onNodeWithTag("ModifierBarPager").performTouchInput { swipeLeft() }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("TextInputPage").assertIsDisplayed()
        val textPageHeight =
            composeRule.onNodeWithTag("ModifierBarPager").getUnclippedBoundsInRoot().height
        org.junit.Assert.assertEquals(
            "文本页必须与单行按键页同高",
            keyPageHeight.value,
            textPageHeight.value,
            0.5f,
        )
    }

    @Test
    fun `switching layouts keeps the pager page and renders the new keys`() {
        // `extra-keys` 改了以后键栏会换一批按键，但用户当时可能停在文本输入页：
        // 换布局不能把分页状态弄丢，也不能画出上一批的按键。
        var useCustomLayout by mutableStateOf(false)
        val customLayout =
            buildExtraKeySlots(listOf(listOf(ExtraKey("ESC"))), ExtraKeysStyle.DEFAULT, true)
        composeRule.setContent {
            MaterialTheme {
                ModifierBar(
                    onSubmit = {},
                    onKeyboardClick = {},
                    onKey = { _, _ -> false },
                    layout = if (useCustomLayout) customLayout else null,
                )
            }
        }
        composeRule.onNodeWithTag("ModifierBarPager").performTouchInput { swipeLeft() }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("TextInputPage").assertIsDisplayed()

        useCustomLayout = true
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("TextInputPage").assertIsDisplayed()

        composeRule.onNodeWithTag("ModifierBarPager").performTouchInput { swipeRight() }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("Key_ESC").assertIsDisplayed()
        composeRule.onNodeWithTag("Key_HOME").assertDoesNotExist()

        useCustomLayout = false
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("Key_ESC").assertIsDisplayed()
        composeRule.onNodeWithTag("Key_HOME").assertIsDisplayed()
    }

    @Test
    fun `drawer long press pastes clipboard`() {
        // Termux `popup: 'PASTE'`：DRAWER 长按必须粘贴，轻点仍开抽屉。
        val counters = DrawerCounters()
        setDrawerCountingBar(counters)
        composeRule.onNodeWithTag("Key_DRAWER").performTouchInput {
            down(center)
            advanceEventTime(LONG_PRESS_HOLD_MS)
            up()
        }
        composeRule.waitForIdle()
        org.junit.Assert.assertEquals("长按必须粘贴", 1, counters.pastes)
        org.junit.Assert.assertEquals("长按不得打开抽屉", 0, counters.drawerOpens)
    }

    @Test
    fun `drawer tap opens drawer without pasting`() {
        val counters = DrawerCounters()
        setDrawerCountingBar(counters)
        composeRule.onNodeWithTag("Key_DRAWER").performClick()
        composeRule.waitForIdle()
        org.junit.Assert.assertEquals("轻点必须打开抽屉", 1, counters.drawerOpens)
        org.junit.Assert.assertEquals("轻点不得粘贴", 0, counters.pastes)
    }

    /**
     * 长按执行 popup 次级键（上游 termux 的 popup 是一个完整的按键）。
     *
     * 键名走编码器、字面量直接写出、宏走播放器——popup 与主键同构。
     */
    @Test
    fun `long press runs the popup key`() {
        val sent = mutableListOf<Pair<Int, Int>>()
        val submitted = mutableListOf<String>()
        val macros = mutableListOf<List<MacroStep>>()
        composeRule.setContent {
            MaterialTheme {
                ModifierBar(
                    onSubmit = { submitted.add(it) },
                    onKeyboardClick = {},
                    onKey = { keyCode, modifiers ->
                        sent.add(keyCode to modifiers)
                        true
                    },
                    onMacro = { macros.add(it) },
                    layout =
                    buildExtraKeySlots(
                        listOf(
                            listOf(
                                ExtraKey("-", popup = ExtraKey("ESC")),
                                ExtraKey("_", popup = ExtraKey("|")),
                                ExtraKey("+", popup = ExtraKey(name = "", macro = "CTRL f d")),
                            ),
                        ),
                        ExtraKeysStyle.DEFAULT,
                        true,
                    ),
                )
            }
        }
        composeRule.onNodeWithTag("Key_-").performTouchInput {
            down(center)
            advanceEventTime(LONG_PRESS_HOLD_MS)
            up()
        }
        composeRule.onNodeWithTag("Key__").performTouchInput {
            down(center)
            advanceEventTime(LONG_PRESS_HOLD_MS)
            up()
        }
        composeRule.onNodeWithTag("Key_+").performTouchInput {
            down(center)
            advanceEventTime(LONG_PRESS_HOLD_MS)
            up()
        }
        composeRule.waitForIdle()
        org.junit.Assert.assertEquals(
            listOf(android.view.KeyEvent.KEYCODE_ESCAPE to 0),
            sent,
        )
        org.junit.Assert.assertEquals(listOf("|"), submitted)
        org.junit.Assert.assertEquals(1, macros.size)
        org.junit.Assert.assertEquals(3, macros[0].size)
    }

    /** 长按执行 popup 的主键不得被连带触发（否则一次长按发两串内容）。 */
    @Test
    fun `long press does not also fire the main key`() {
        val sent = mutableListOf<Pair<Int, Int>>()
        composeRule.setContent {
            MaterialTheme {
                ModifierBar(
                    onSubmit = {},
                    onKeyboardClick = {},
                    onKey = { keyCode, modifiers ->
                        sent.add(keyCode to modifiers)
                        true
                    },
                    layout =
                    buildExtraKeySlots(
                        listOf(listOf(ExtraKey("-", popup = ExtraKey("ESC")))),
                        ExtraKeysStyle.DEFAULT,
                        true,
                    ),
                )
            }
        }
        composeRule.onNodeWithTag("Key_-").performTouchInput {
            down(center)
            advanceEventTime(LONG_PRESS_HOLD_MS)
            up()
        }
        composeRule.waitForIdle()
        org.junit.Assert.assertEquals(
            listOf(android.view.KeyEvent.KEYCODE_ESCAPE to 0),
            sent,
        )
    }

    private companion object {
        /** 长按阈值（系统值，默认 500ms）之上留出余量。 */
        const val LONG_PRESS_HOLD_MS = 700L
    }
}
