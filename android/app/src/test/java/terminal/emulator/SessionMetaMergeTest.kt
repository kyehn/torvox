package terminal.emulator

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * 会话元数据合并的取值口径。
 *
 * 两种「取不到」必须分开：整批查询失败、该会话已不在注册表。把它们混为一谈的后果是
 * 同一个——上一次已知的标题被凭空抹成空。
 */
class SessionMetaMergeTest {

    private val previous =
        listOf(
            SessionInfo(sessionId = 1L, title = "shell"),
            SessionInfo(sessionId = 2L, title = ""),
        )

    @Test
    fun `a failed batch query keeps the known title`() {
        val merged =
            mergeSessionMetas(
                previous = previous,
                sessionIds = listOf(1L, 2L),
                titles = null,
            )
        assertEquals("shell", merged[0].title)
    }

    @Test
    fun `a vanished session keeps the known title`() {
        val merged =
            mergeSessionMetas(
                previous = previous,
                sessionIds = listOf(1L),
                titles = arrayOf(null),
            )
        assertEquals("shell", merged[0].title)
    }

    @Test
    fun `a reported title replaces the known one`() {
        val merged =
            mergeSessionMetas(
                previous = previous,
                sessionIds = listOf(1L),
                titles = arrayOf("vim"),
            )
        assertEquals("vim", merged[0].title)
    }

    @Test
    fun `an alive session without a title reports an empty one`() {
        val merged =
            mergeSessionMetas(
                previous = listOf(SessionInfo(sessionId = 1L, title = "shell")),
                sessionIds = listOf(1L),
                titles = arrayOf(""),
            )
        assertEquals("", merged[0].title)
    }

    @Test
    fun `a refresh keeps the reported progress of a session`() {
        val withProgress =
            listOf(
                SessionInfo(
                    sessionId = 1L,
                    title = "shell",
                    progress = SessionProgress.Determinate(42),
                ),
            )

        val merged =
            mergeSessionMetas(
                previous = withProgress,
                sessionIds = listOf(1L),
                titles = arrayOf("vim"),
            )

        assertEquals("vim", merged[0].title)
        assertEquals(SessionProgress.Determinate(42), merged[0].progress)
    }

    @Test
    fun `the launch title shows only while the terminal has no title of its own`() {
        val initial = mapOf(1L to "launch-title")

        val beforeTerminalTitle =
            mergeSessionMetas(
                previous = emptyList(),
                sessionIds = listOf(1L),
                titles = arrayOf(""),
                initialTitles = initial,
            )
        assertEquals("launch-title", beforeTerminalTitle[0].title)

        val afterTerminalTitle =
            mergeSessionMetas(
                previous = beforeTerminalTitle,
                sessionIds = listOf(1L),
                titles = arrayOf("vim"),
                initialTitles = initial,
            )
        assertEquals("vim", afterTerminalTitle[0].title)
    }
}
