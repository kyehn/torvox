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

/** 低分辨率屏幕上搜索栏保持单行与修饰键栏等高，计数收进输入框，按钮保住 48dp 触摸目标。 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class TextSearchBarCompactTest {
    @get:Rule val composeRule = createComposeRule()

    @Test
    fun `narrow width keeps one row with full touch targets`() {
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

        assertTrue("field width ${field.size.width} must stay usable", field.size.width > close.size.width)
        assertTrue(
            "single row: nav buttons vertically overlap the field",
            next.boundsInRoot.top < field.boundsInRoot.bottom &&
                next.boundsInRoot.bottom > field.boundsInRoot.top,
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

    @Test
    fun `very narrow width with long counter does not overlap`() {
        composeRule.setContent {
            MaterialTheme {
                Box(modifier = Modifier.width(236.dp)) {
                    TextSearchBar(
                        query = "needle",
                        onQueryChange = {},
                        resultCount = 456,
                        currentResultIndex = 122,
                        onPrevious = {},
                        onNext = {},
                        onClose = {},
                    )
                }
            }
        }
        fun bounds(tag: String) = composeRule.onNodeWithTag(tag).fetchSemanticsNode().boundsInRoot
        val field = bounds("SearchTextField")
        val counter = bounds("SearchResultCount")
        val clear = bounds("SearchClear")
        val previous = bounds("SearchPrevious")
        val next = bounds("SearchNext")
        val close = bounds("SearchClose")

        // 计数与清除按钮完整落在输入框内且互不重叠。
        assertTrue(counter.left >= field.left && counter.right <= clear.left)
        assertTrue(clear.right <= field.right)
        assertTrue(counter.top >= field.top && counter.bottom <= field.bottom)
        assertTrue(clear.top >= field.top && clear.bottom <= field.bottom)
        // 输入框与三个按钮同行、横向依次排开、不重叠不溢出。
        assertTrue(field.right <= previous.left)
        assertTrue(previous.right <= next.left)
        assertTrue(next.right <= close.left)
        assertTrue(field.left >= 0f)
    }

    @Test
    fun `minimum search bar height keeps search aligned`() {
        composeRule.setContent {
            MaterialTheme {
                Box(modifier = Modifier.width(360.dp)) {
                    TextSearchBar(
                        query = "needle",
                        onQueryChange = {},
                        resultCount = 2,
                        currentResultIndex = 0,
                        onPrevious = {},
                        onNext = {},
                        onClose = {},
                        barHeight = 56.dp,
                    )
                }
            }
        }
        fun bounds(tag: String) = composeRule.onNodeWithTag(tag).fetchSemanticsNode().boundsInRoot
        val field = bounds("SearchTextField")
        val clear = bounds("SearchClear")
        val next = bounds("SearchNext")
        val close = bounds("SearchClose")
        // 56dp 最小栏高（键栏单行/隐藏时）：输入框与按钮居中、互不重叠。
        assertTrue(field.height <= next.height)
        assertTrue(clear.top >= field.top && clear.bottom <= field.bottom)
        assertTrue(field.right <= next.left && next.right <= close.left)
        assertTrue(next.top < field.bottom && next.bottom > field.top)
    }
}
