package terminal.emulator

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * 会话元数据合并的取值口径。
 *
 * 三种「取不到」必须分开：整批查询失败、该会话已不在注册表、shell 尚未上报 OSC 7。
 * 把它们混为一谈的后果是同一个——上一次已知的标题或目录被凭空抹成空。
 */
class SessionMetaMergeTest {

    private val previous =
        listOf(
            SessionInfo(sessionId = 1L, title = "shell", workingDirectory = "/home/u"),
            SessionInfo(sessionId = 2L, title = "", workingDirectory = ""),
        )

    @Test
    fun `a failed batch query keeps the known title and directory`() {
        val merged =
            mergeSessionMetas(
                previous = previous,
                sessionIds = listOf(1L, 2L),
                titles = null,
                directories = null,
            )
        assertEquals("shell", merged[0].title)
        assertEquals("/home/u", merged[0].workingDirectory)
    }

    @Test
    fun `a vanished session keeps the known title`() {
        val merged =
            mergeSessionMetas(
                previous = previous,
                sessionIds = listOf(1L),
                titles = arrayOf(null),
                directories = arrayOf(null),
            )
        assertEquals("shell", merged[0].title)
    }

    @Test
    fun `an unreported working directory keeps the known one`() {
        val merged =
            mergeSessionMetas(
                previous = previous,
                sessionIds = listOf(1L),
                titles = arrayOf("shell"),
                directories = arrayOf(""),
            )
        assertEquals("shell", merged[0].title)
        assertEquals("/home/u", merged[0].workingDirectory)
    }

    @Test
    fun `a reported title and directory replace the known ones`() {
        val merged =
            mergeSessionMetas(
                previous = previous,
                sessionIds = listOf(1L),
                titles = arrayOf("vim"),
                directories = arrayOf("file://localhost/etc"),
            )
        assertEquals("vim", merged[0].title)
        assertEquals("/etc", merged[0].workingDirectory)
    }

    @Test
    fun `an alive session without a title reports an empty one`() {
        val merged =
            mergeSessionMetas(
                previous = listOf(SessionInfo(sessionId = 1L, title = "shell")),
                sessionIds = listOf(1L),
                titles = arrayOf(""),
                directories = arrayOf("file://localhost/etc"),
            )
        assertEquals("", merged[0].title)
        assertEquals("/etc", merged[0].workingDirectory)
    }
}
