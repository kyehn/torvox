package terminal.emulator

import android.content.Context
import android.content.Intent
import android.provider.DocumentsContract
import terminal.emulator.settings.locateColorsPropertiesFile
import terminal.emulator.settings.locateTermuxPropertiesFile
import java.io.File
import java.io.IOException
import java.nio.file.Files

/** 设置页可经外部编辑器修改的配置文件。 */
enum class TerminalConfigFile(val fileName: String) {
    TERMUX_PROPERTIES("termux.properties"),
    COLORS_PROPERTIES("colors.properties"),
}

/**
 * 为设置页生成打开配置文件的 [Intent.ACTION_EDIT]。
 *
 * `existingPath`（[editIntent] 的参数）省略时在点击当下重新探测配置读取方实际使用的那份文件（可能位于
 * 次路径 `~/.config/termux/`），不得用启动时的旧缓存：启动时无配置、运行中才写入
 * 次路径后编辑，仍须打开次路径而不是在主路径建空文件把它遮蔽。两份都不存在时使用
 * 主路径，目标不存在则由本应用创建空文件（仅限家目录 `.termux` 内），内容只交给
 * 外部编辑器写入。应用不写入配置内容，也不在返回前台时重新加载。
 * 符号链接不在允许范围内，避免外部编辑器经 SAF 跟随到根外。
 */
object ConfigFileEditor {
    private const val CONFIG_DIR = ".termux"

    fun editIntent(context: Context, config: TerminalConfigFile, existingPath: String? = null): Intent {
        val homePath = File(context.filesDir, "home")
        if (Files.isSymbolicLink(homePath.toPath())) {
            throw IOException("home must not be a symbolic link")
        }
        val home = homePath.canonicalFile
        val file =
            existingPath?.let { File(it) }
                ?: locateExistingConfig(home, config)
                ?: File(File(home, CONFIG_DIR), config.fileName)
        if (!file.canonicalFile.toPath().startsWith(home.toPath())) {
            throw IOException("${config.fileName} must be inside the home directory")
        }
        val dir = file.parentFile ?: throw IOException("${config.fileName} has no parent directory")
        if (Files.isSymbolicLink(dir.toPath())) {
            throw IOException("$CONFIG_DIR must not be a symbolic link")
        }
        try {
            Files.createDirectories(dir.toPath())
        } catch (error: IOException) {
            throw IOException("Failed to create $CONFIG_DIR directory", error)
        }
        if (!dir.isDirectory) {
            throw IOException("$CONFIG_DIR is not a directory")
        }
        if (Files.isSymbolicLink(file.toPath())) {
            throw IOException("${config.fileName} must not be a symbolic link")
        }
        if (!file.exists() && !file.createNewFile()) {
            throw IOException("Failed to create ${config.fileName}")
        }
        if (!file.isFile) {
            throw IOException("${config.fileName} is not a regular file")
        }
        val docId =
            requireNotNull(TerminalDocumentsProvider.encodeDocId(file, home)) {
                "Cannot encode configuration document id"
            }
        return Intent(Intent.ACTION_EDIT)
            .setDataAndType(
                DocumentsContract.buildDocumentUri(TerminalDocumentsProvider.AUTHORITY, docId),
                "text/plain",
            )
            .addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
            )
    }

    private fun locateExistingConfig(home: File, config: TerminalConfigFile): File? {
        val errors = mutableListOf<String>()
        return when (config) {
            TerminalConfigFile.TERMUX_PROPERTIES -> locateTermuxPropertiesFile(home, errors)
            TerminalConfigFile.COLORS_PROPERTIES -> locateColorsPropertiesFile(home, errors)
        }
    }
}
