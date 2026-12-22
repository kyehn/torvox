package terminal.emulator

import android.content.Intent
import android.provider.DocumentsContract
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import java.io.File
import java.io.IOException
import java.nio.file.Files

@RunWith(RobolectricTestRunner::class)
class ConfigFileEditorTest {
    private val context = RuntimeEnvironment.getApplication()

    private fun home() = File(context.filesDir, "home").apply { mkdirs() }

    @Test
    fun `creates missing files and returns editable document uri`() {
        val intent = ConfigFileEditor.editIntent(context, TerminalConfigFile.TERMUX_PROPERTIES)
        val file = File(home(), ".termux/termux.properties")
        assertTrue("missing config file must be created", file.isFile)
        assertEquals("", file.readText())
        assertEquals(Intent.ACTION_EDIT, intent.action)
        assertEquals("text/plain", intent.type)
        assertEquals(
            DocumentsContract.buildDocumentUri(
                TerminalDocumentsProvider.AUTHORITY,
                ".termux/termux.properties",
            ),
            intent.data,
        )
        assertEquals(
            Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
            intent.flags and
                (Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION),
        )
    }

    @Test
    fun `existing file content is preserved`() {
        val file = File(home(), ".termux/colors.properties").apply {
            checkNotNull(parentFile).mkdirs()
            writeText("foreground=#ff00ff\n")
        }
        val intent = ConfigFileEditor.editIntent(context, TerminalConfigFile.COLORS_PROPERTIES)
        assertEquals("foreground=#ff00ff\n", file.readText())
        assertEquals(".termux/colors.properties", DocumentsContract.getDocumentId(requireNotNull(intent.data)))
    }

    @Test
    fun `edits the secondary config file instead of shadowing it with an empty primary`() {
        val secondary = File(home(), ".config/termux/termux.properties").apply {
            checkNotNull(parentFile).mkdirs()
            writeText("extra-keys = [['CTRL']]\n")
        }

        val intent = ConfigFileEditor.editIntent(context, TerminalConfigFile.TERMUX_PROPERTIES, secondary.path)

        assertEquals("extra-keys = [['CTRL']]\n", secondary.readText())
        assertEquals(".config/termux/termux.properties", DocumentsContract.getDocumentId(requireNotNull(intent.data)))
        assertTrue(
            "不得在主路径创建空文件遮蔽次路径配置",
            !File(home(), ".termux/termux.properties").exists(),
        )
    }

    @Test
    fun `re-probes secondary config created after startup`() {
        val secondary = File(home(), ".config/termux/termux.properties").apply {
            checkNotNull(parentFile).mkdirs()
            writeText("extra-keys = [['ESC']]\n")
        }

        val intent = ConfigFileEditor.editIntent(context, TerminalConfigFile.TERMUX_PROPERTIES)

        assertEquals("extra-keys = [['ESC']]\n", secondary.readText())
        assertEquals(".config/termux/termux.properties", DocumentsContract.getDocumentId(requireNotNull(intent.data)))
        assertTrue(!File(home(), ".termux/termux.properties").exists())
    }

    @Test
    fun `edits the primary config file when it is the one in use`() {
        val primary = File(home(), ".termux/termux.properties").apply {
            checkNotNull(parentFile).mkdirs()
            writeText("bell-character = ignore\n")
        }

        val intent = ConfigFileEditor.editIntent(context, TerminalConfigFile.TERMUX_PROPERTIES, primary.path)

        assertEquals(".termux/termux.properties", DocumentsContract.getDocumentId(requireNotNull(intent.data)))
    }

    @Test
    fun `rejects a config path outside the home directory`() {
        val outside = File(context.filesDir, "outside.properties").apply { writeText("x") }

        assertThrows(IOException::class.java) {
            ConfigFileEditor.editIntent(context, TerminalConfigFile.TERMUX_PROPERTIES, outside.path)
        }
    }

    @Test
    fun `rejects non directory config path`() {
        val blocker = File(home(), ".termux").apply { writeText("not a directory") }
        assertThrows(IOException::class.java) {
            ConfigFileEditor.editIntent(context, TerminalConfigFile.TERMUX_PROPERTIES)
        }
        assertTrue(blocker.isFile)
    }

    @Test
    fun `rejects symbolic links`() {
        val outside = File(context.filesDir, "outside.txt").apply { writeText("secret") }
        val dir = File(home(), ".termux").apply { mkdirs() }
        Files.createSymbolicLink(
            File(dir, "colors.properties").toPath(),
            outside.toPath(),
        )
        assertThrows(IOException::class.java) {
            ConfigFileEditor.editIntent(context, TerminalConfigFile.COLORS_PROPERTIES)
        }
    }
}
