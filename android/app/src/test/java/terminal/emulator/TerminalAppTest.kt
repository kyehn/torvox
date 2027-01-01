package terminal.emulator

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TerminalAppTest {
    @Test
    fun `install process is detected by suffix`() {
        assertTrue(TerminalApp.isInstallProcess("com.termux:install"))
    }

    @Test
    fun `crash handler logs delegates then exits explicitly`() {
        val events = mutableListOf<String>()
        val handler = TerminalApp.crashHandler(
            defaultHandler = Thread.UncaughtExceptionHandler { _, _ -> events += "delegate" },
            logCrash = { _, _ -> events += "log" },
            exitProcess = { events += "exit" },
        )

        handler.uncaughtException(Thread.currentThread(), RuntimeException("boom"))

        assertEquals(listOf("log", "delegate", "exit"), events)
    }

    @Test
    fun `crash handler exits even without a default handler`() {
        val events = mutableListOf<String>()
        val handler = TerminalApp.crashHandler(
            defaultHandler = null,
            logCrash = { _, _ -> events += "log" },
            exitProcess = { events += "exit" },
        )

        handler.uncaughtException(Thread.currentThread(), RuntimeException("boom"))

        assertEquals(listOf("log", "exit"), events)
    }

    @Test
    fun `crash handler exits even when logging and delegation fail`() {
        val events = mutableListOf<String>()
        val handler = TerminalApp.crashHandler(
            defaultHandler = Thread.UncaughtExceptionHandler { _, _ -> throw RuntimeException("delegate") },
            logCrash = { _, _ -> throw RuntimeException("log") },
            exitProcess = { events += "exit" },
        )

        try {
            handler.uncaughtException(Thread.currentThread(), RuntimeException("boom"))
        } catch (expected: RuntimeException) {
            events += "thrown:${expected.message}"
        }

        assertEquals(listOf("exit", "thrown:delegate"), events)
    }

    @Test
    fun `main process is not install process`() {
        assertFalse(TerminalApp.isInstallProcess("com.termux"))
        assertFalse(TerminalApp.isInstallProcess(null))
    }
}
