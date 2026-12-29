package terminal.emulator.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** 低分辨率屏幕上搜索栏必须分两行，同时保住输入框可读宽度与 48dp 触摸目标。 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class TextSearchBarCompactTest {
    @get:Rule val composeRule = createComposeRule()

    @Test
    fun `narrow width stacks actions below the field with full touch targets`() {
        composeRule.setContent {
            MaterialTheme {
                Box(modifier = Modifier.width(320.dp)) {
                    TextSearchBar(
                        query = "needle",
                        onQueryChange = {},
                        resultCount = 2,
                        currentResultIndex = 0,
                        onPrevious = {},
                        onNext = {},
                        onClose = {},
                    )
                }
            }
        }
        val field = composeRule.onNodeWithTag("SearchTextField").fetchSemanticsNode()
        val close = composeRule.onNodeWithTag("SearchClose").fetchSemanticsNode()
        val next = composeRule.onNodeWithTag("SearchNext").fetchSemanticsNode()

        assertTrue("field width ${field.size.width} must stay usable", field.size.width >= close.size.width * 4)
        assertEquals("search field is 48dp tall", field.size.height, close.size.height)
        assertEquals("nav buttons keep 48dp touch target", field.size.height, next.size.height)
        assertTrue(
            "compact layout must put actions on a second row",
            next.boundsInRoot.top >= field.boundsInRoot.bottom,
        )
    }

    @Test
    fun `typing in narrow layout still reports changes`() {
        var latest = ""
        composeRule.setContent {
            MaterialTheme {
                Box(modifier = Modifier.width(320.dp)) {
                    TextSearchBar(
                        query = "",
                        onQueryChange = { latest = it },
                        resultCount = 0,
                        currentResultIndex = null,
                        onPrevious = {},
                        onNext = {},
                        onClose = {},
                    )
                }
            }
        }
        composeRule.onNodeWithTag("SearchTextField").performTextInput("abc")
        composeRule.waitUntil(timeoutMillis = 1_000) { latest == "abc" }
        assertEquals("abc", latest)
    }
}
