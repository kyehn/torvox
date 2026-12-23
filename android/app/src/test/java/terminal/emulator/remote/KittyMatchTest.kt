package terminal.emulator.remote

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** `match` 正则：Python 方言的最小等价转换与上限。 */
class KittyMatchTest {
    private fun session(id: Long, title: String = "", cwd: String = "", cmdline: List<String> = emptyList()) =
        KittySession(
            id = id,
            title = title,
            cmdline = cmdline,
            cwd = cwd,
            pid = 0,
            isFocused = false,
            rows = 24,
            cols = 80,
        )

    private val sessions = listOf(session(1, title = "shell"), session(2, title = "editor"))

    @Test
    fun `python named groups are translated`() {
        val match = KittyMatch.parse("title:(?P<first>sh)ell")

        assertEquals(listOf(1L), match.select(sessions).map { it.id })
    }

    @Test
    fun `backreferences are rejected explicitly instead of risking runaway backtracking`() {
        assertThrows(KittyRemoteException::class.java) {
            KittyMatch.parse("title:(?P<w>l)(?P=w)")
        }
    }

    @Test
    fun `pathological patterns match in linear time`() {
        val match = KittyMatch.parse("title:(a+)+\$")
        val longTitle = "a".repeat(20_000) + "b"

        val started = System.nanoTime()
        assertEquals(emptyList<Long>(), match.select(listOf(session(9, title = longTitle))).map { it.id })
        val elapsedMs = (System.nanoTime() - started) / 1_000_000
        assertTrue("线性时间匹配超时: ${elapsedMs}ms", elapsedMs < 1_000)
    }

    @Test
    fun `python Z anchors at the very end of the string`() {
        val match = KittyMatch.parse("title:hello\\Z")

        // Java 的 \Z 允许末尾换行之前，Python 的 \Z 不允许：翻译必须保住 Python 语义。
        assertTrue(match.select(listOf(session(3, title = "hello"))).isNotEmpty())
        assertTrue(match.select(listOf(session(4, title = "hello\n"))).isEmpty())
    }

    @Test
    fun `an escaped backslash before Z stays a literal`() {
        // 正则 `\\Z` 匹配字面量 `\Z`；裸替换会把它改成 `\\z`（匹配 `\z`）。
        val match = KittyMatch.parse("title:\\\\Z")

        assertTrue(match.select(listOf(session(3, title = "\\Z"))).isNotEmpty())
        assertTrue(match.select(listOf(session(4, title = "\\z"))).isEmpty())
    }

    @Test
    fun `an oversized pattern is rejected`() {
        assertThrows(KittyRemoteException::class.java) {
            KittyMatch.parse("title:" + "a".repeat(5000))
        }
    }

    @Test
    fun `an untranslatable python construct is rejected explicitly`() {
        assertThrows(KittyRemoteException::class.java) {
            KittyMatch.parse("title:(?P>name)")
        }
    }
}
