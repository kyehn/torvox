package terminal.emulator.settings

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.io.File

/**
 * 配置文件的**读取规则**：首个可读常规文件生效、符号链接跳过、超大文件跳过。
 *
 * 这两条是 `config.md` 明写的要求，也是防止「外部写进来的东西把应用带歪」的边界：
 * 文件由 `adb push`、SAF 等外部途径写入，链接与超大文件都不该被当成配置读进来。
 */
@RunWith(RobolectricTestRunner::class)
class TermuxPropertiesRepositoryTest {

    private val context = ApplicationProvider.getApplicationContext<Context>()

    private fun homeDirectory(): File = File(context.filesDir, "home")

    private fun writeConfig(relativePath: String, text: String): File {
        val file = File(homeDirectory(), relativePath)
        file.parentFile?.mkdirs()
        file.writeText(text)
        return file
    }

    private fun load(repository: TermuxPropertiesRepository) = runBlocking { repository.loadOnce() }

    @Test
    fun `the primary path is read`() {
        writeConfig(".termux/termux.properties", "fullscreen = true")
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertTrue(repository.configuration.value.properties.fullscreen)
    }

    /** 符号链接不是常规文件：跳过它，而不是跟着链接把别处的文件读成配置。 */
    @Test
    fun `a symlinked config file is skipped`() {
        val target = writeConfig("elsewhere/termux.properties", "fullscreen = true")
        val link = File(homeDirectory(), ".termux/termux.properties")
        link.parentFile?.mkdirs()
        java.nio.file.Files.createSymbolicLink(link.toPath(), target.toPath())
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertFalse(repository.configuration.value.properties.fullscreen)
        assertNull(repository.configuration.value.propertiesPath)
    }

    /**
     * 主路径存在但被跳过时不再检查次路径：两条路径是二选一。
     *
     * 悄悄去读次路径等于「读到的不是你写的」——用户看到主路径被拒绝，却拿到了另一份
     * 配置，且没有任何提示。
     */
    @Test
    fun `a symlinked primary path does not fall back to the secondary path`() {
        val target = writeConfig("elsewhere/termux.properties", "fullscreen = true")
        val link = File(homeDirectory(), ".termux/termux.properties")
        link.parentFile?.mkdirs()
        java.nio.file.Files.createSymbolicLink(link.toPath(), target.toPath())
        writeConfig(".config/termux/termux.properties", "fullscreen = true")
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertFalse(repository.configuration.value.properties.fullscreen)
        assertNull(repository.configuration.value.propertiesPath)
    }

    /** 配置只在启动时读一次：启动后文件被改写，当前进程不跟着变。 */
    @Test
    fun `a dangling symlinked primary path does not fall back to the secondary path`() {
        val link = File(homeDirectory(), ".termux/termux.properties")
        link.parentFile?.mkdirs()
        java.nio.file.Files.createSymbolicLink(
            link.toPath(),
            File(homeDirectory(), "missing-target").toPath(),
        )
        writeConfig(".config/termux/termux.properties", "fullscreen = true")
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertFalse(repository.configuration.value.properties.fullscreen)
        assertNull(repository.configuration.value.propertiesPath)
    }

    @Test
    fun `the configuration is read only once`() {
        writeConfig(".termux/termux.properties", "fullscreen = true")
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertTrue(repository.configuration.value.properties.fullscreen)
        writeConfig(".termux/termux.properties", "fullscreen = false")
        load(repository)
        assertTrue(
            "启动后不得重读 termux.properties",
            repository.configuration.value.properties.fullscreen,
        )
    }

    /** 超过 64 KiB 的文件按无效处理：配置是手写的小文件，大文件只会把内存吃满。 */
    @Test
    fun `an oversized config file is skipped`() {
        writeConfig(".termux/termux.properties", "fullscreen = true\n" + "#".repeat(64 * 1024))
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertFalse(repository.configuration.value.properties.fullscreen)
        assertTrue(
            "超大文件必须留痕: ${repository.configuration.value.errors}",
            repository.configuration.value.errors.any { it.contains("larger than") },
        )
    }

    /** 文件不存在是正常状态：全部取默认值，不算错误。 */
    @Test
    fun `a missing config file yields the defaults without errors`() {
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertEquals(TermuxProperties(), repository.configuration.value.properties)
        assertTrue(repository.configuration.value.errors.isEmpty())
    }

    @Test
    fun `the colours file is read`() {
        writeConfig(".termux/colors.properties", "background = #101010")
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertEquals(0x101010, repository.configuration.value.colors.background)
        assertTrue(repository.configuration.value.colorsPath?.endsWith("colors.properties") == true)
    }

    /**
     * 符号链接不是常规文件：跳过它，而不是跟着链接把别处的文件读成配色。
     *
     * 配色直接决定终端画面的颜色，链接指向的文件一旦被换掉，用户看到的颜色会在下次
     * 启动时无声改变。
     */
    @Test
    fun `a symlinked colours file is skipped`() {
        val target = writeConfig("elsewhere/colors.properties", "background = #101010")
        val link = File(homeDirectory(), ".termux/colors.properties")
        link.parentFile?.mkdirs()
        java.nio.file.Files.createSymbolicLink(link.toPath(), target.toPath())
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertNull(repository.configuration.value.colors.background)
        assertNull(repository.configuration.value.colorsPath)
    }

    /**
     * `colors.properties` 只有主路径：上游 `TermuxConstants` 里的
     * `TERMUX_COLOR_PROPERTIES_FILE` 没有 `~/.config/termux/` 那一份。
     */
    @Test
    fun `the secondary path is not used for colours`() {
        writeConfig(".config/termux/colors.properties", "background = #101010")
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertNull(repository.configuration.value.colors.background)
        assertNull(repository.configuration.value.colorsPath)
    }

    /**
     * 配置目录坏掉时必须留痕。
     *
     * `~/.termux` 被建成普通文件时，配置路径落在「父路径不是目录」上，探测失败。
     * 把探测失败与「文件不存在」压成同一个布尔，用户看到的就只是默认配置，
     * 没有任何线索说明自己的文件为什么没生效（规范：读取失败 MUST 记录错误）。
     */
    @Test
    fun `a broken config directory is reported as an error`() {
        val termuxDirectory = File(homeDirectory(), ".termux")
        termuxDirectory.parentFile?.mkdirs()
        termuxDirectory.writeText("not a directory")
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertEquals(TermuxProperties(), repository.configuration.value.properties)
        val errors = repository.configuration.value.errors
        assertTrue(
            "配置目录损坏必须留痕: $errors",
            errors.any { it.startsWith("termux.properties: stat failed") },
        )
        assertTrue(
            "配置目录损坏必须留痕: $errors",
            errors.any { it.startsWith("colors.properties: stat failed") },
        )
    }

    /** 超过 64 KiB 的配色文件按无效处理：配色文件是手写的小文件。 */
    @Test
    fun `an oversized colours file is skipped`() {
        writeConfig(".termux/colors.properties", "background = #101010\n" + "#".repeat(64 * 1024))
        val repository = TermuxPropertiesRepository(context)
        load(repository)
        assertNull(repository.configuration.value.colors.background)
        assertTrue(
            "超大文件必须留痕: ${repository.configuration.value.errors}",
            repository.configuration.value.errors.any { it.contains("larger than") },
        )
    }
}
