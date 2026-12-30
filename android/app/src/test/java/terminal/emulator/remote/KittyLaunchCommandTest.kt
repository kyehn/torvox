package terminal.emulator.remote

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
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
        val command = requireNotNull(kittyLaunchCommand(listOf("true")))

        assertTrue(command.startsWith("/system/bin/sh -c "))
        assertTrue(command.contains("exec"))
        assertTrue(command.contains("true"))
    }

    @Test
    fun `arguments with spaces stay one argv element`() {
        val command = requireNotNull(kittyLaunchCommand(listOf("sh", "-c", "echo hi there")))

        assertTrue(command.contains("echo hi there"))
    }

    @Test
    fun `an argv element containing NUL is rejected`() {
        assertThrows(KittyRemoteException::class.java) {
            kittyLaunchCommand(listOf("/system/bin/sh", "-c", "safe\u0000; rm -rf /"))
        }
    }

    @Test
    fun `env rejects malformed and reserved entries`() {
        for (key in listOf(
            "HOME",
            "PATH",
            "PWD",
            "ENV",
            "PROMPT_COMMAND",
            "BASH_ENV",
            "ZDOTDIR",
            "INPUTRC",
            "PS0",
            "PS1",
            "PS2",
            "PS3",
            "PS4",
            "SHELLOPTS",
            "BASHOPTS",
            "IFS",
            "TMOUT",
            "BASH_XTRACEFD",
            "LD_PRELOAD",
            "KITTY_WINDOW_ID",
            "ANDROID_ROOT",
            "EXTERNAL_STORAGE",
            "BOOTCLASSPATH",
            "TERMUX_VERSION",
        )) {
            assertThrows(KittyRemoteException::class.java) {
                validateKittyLaunchEnv(mapOf(key to "x"))
            }
        }
        assertThrows(KittyRemoteException::class.java) {
            validateKittyLaunchEnv(mapOf("A=B" to "x"))
        }
        assertThrows(KittyRemoteException::class.java) {
            validateKittyLaunchEnv(mapOf("A" to "line1\nline2"))
        }
        assertThrows(KittyRemoteException::class.java) {
            validateKittyLaunchEnv(mapOf("A" to "bad\u0000value"))
        }
        assertThrows(KittyRemoteException::class.java) {
            validateKittyLaunchEnv(mapOf("BAD\u0000KEY" to "x"))
        }
        for (key in listOf(
            "BASH_FUNC_echo%%",
            "1ABC",
            "A-B",
            "A.B",
            "A B",
        )) {
            assertThrows(KittyRemoteException::class.java) {
                validateKittyLaunchEnv(mapOf(key to "x"))
            }
        }
        validateKittyLaunchEnv(mapOf("REMOTE_VAR" to "a=b", "LC_ALL" to "C.UTF-8"))
    }

    @Test
    fun `cwd must be absolute and free of NUL`() {
        validateKittyLaunchCwd(null)
        validateKittyLaunchCwd("/tmp")
        assertThrows(KittyRemoteException::class.java) { validateKittyLaunchCwd("relative") }
        assertThrows(KittyRemoteException::class.java) { validateKittyLaunchCwd("/tmp/\u0000x") }
    }
}
