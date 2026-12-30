package terminal.emulator.ui

import android.content.Context
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.test.core.app.ApplicationProvider
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import terminal.emulator.R

/**
 * 结果计数必须说真话：未按过上一个/下一个时上游没有选中命中，此时报「第 1 个」是假话，
 * 只能报总数。判别力：计数若恒按 `currentResultIndex + 1` 渲染，第一条用例会读到
 * 「第 1 个，共 3 个」而失败。
 *
 * 期望文案取自字符串资源而非写死：默认语种是英文，`values-zh-rCN` 是中文翻译，
 * 写死某一语种的文案会让用例跟着资源目录的调整一起失效。
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34])
class TextSearchBarCounterRobolectricTest {
    @get:Rule val composeRule = createComposeRule()

    /** 资源里的文案：与被测组件读的是同一份，不会因语种不同而错位。 */
    private fun resourceString(id: Int, vararg args: Any): String =
        ApplicationProvider.getApplicationContext<Context>().getString(id, *args)

    private fun pluralString(id: Int, quantity: Int, vararg args: Any): String =
        ApplicationProvider.getApplicationContext<Context>().resources.getQuantityString(id, quantity, *args)

    private fun showCounter(resultCount: Int, currentResultIndex: Int?) {
        composeRule.setContent {
            MaterialTheme {
                TextSearchBar(
                    query = "MARKER",
                    onQueryChange = {},
                    resultCount = resultCount,
                    currentResultIndex = currentResultIndex,
                    onPrevious = {},
                    onNext = {},
                    onClose = {},
                )
            }
        }
    }

    @Test
    fun `no selection yet reports the total instead of a position`() {
        showCounter(resultCount = 3, currentResultIndex = null)
        composeRule
            .onNodeWithTag("SearchResultCount")
            .assertTextEquals(pluralString(R.plurals.search_results_total, 3, 3))
    }

    @Test
    fun `selected match reports its position`() {
        showCounter(resultCount = 3, currentResultIndex = 1)
        composeRule
            .onNodeWithTag("SearchResultCount")
            .assertTextEquals(resourceString(R.string.search_result_of, 2, 3))
    }

    @Test
    fun `no hit reports no result`() {
        showCounter(resultCount = 0, currentResultIndex = null)
        composeRule
            .onNodeWithTag("SearchResultCount")
            .assertTextEquals(resourceString(R.string.search_no_results))
    }
}
