package terminal.emulator

import org.junit.Assert.assertEquals
import org.junit.Test

/** `/proc/<pid>/cmdline` 的解析：只去掉末尾终止符，保留合法的空 argv 项。 */
class ProcCmdlineTest {
    @Test
    fun `the trailing terminator is dropped`() {
        assertEquals(
            listOf("/system/bin/sh", "-l"),
            parseProcCmdline("/system/bin/sh\u0000-l\u0000".toByteArray()),
        )
    }

    @Test
    fun `an empty argument in the middle is preserved`() {
        assertEquals(
            listOf("prog", "", "--flag"),
            parseProcCmdline("prog\u0000\u0000--flag\u0000".toByteArray()),
        )
    }

    @Test
    fun `an empty last argument survives the terminator`() {
        // argv = ["prog", ""] 编码为 "prog\0\0"：只去掉一个终止符。
        assertEquals(listOf("prog", ""), parseProcCmdline("prog\u0000\u0000".toByteArray()))
    }

    @Test
    fun `an empty file yields no arguments`() {
        assertEquals(emptyList<String>(), parseProcCmdline(ByteArray(0)))
    }
}
