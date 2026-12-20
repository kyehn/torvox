package terminal.emulator.remote

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** `launch` 的 argv 到会话启动入口的映射。 */
class KittyLaunchCommandTest {
    @Test
    fun `empty argv uses the default entry`() {
        assertNull(kittyLaunchCommand(emptyList()))
    }

    @Test
    fun `an absolute first word is executed directly`() {
        assertEquals(
            "'/system/bin/sh' '-c' 'exit 7'",
            kittyLaunchCommand(listOf("/system/bin/sh", "-c", "exit 7")),
        )
    }

    @Test
    fun `a bare first word is resolved by the system shell`() {
        val command = kittyLaunchCommand(listOf("true"))!!

        assertTrue(command.startsWith("/system/bin/sh -c "))
        assertTrue(command.contains("exec"))
        assertTrue(command.contains("true"))
    }

    @Test
    fun `arguments with spaces stay one argv element`() {
        val command = kittyLaunchCommand(listOf("sh", "-c", "echo hi there"))!!

        assertTrue(command.contains("echo hi there"))
    }
}
