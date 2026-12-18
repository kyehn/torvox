package terminal.emulator

import android.content.Context
import android.content.Intent
import android.provider.DocumentsContract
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
 * 读取配置本身不创建文件；仅用户点击编辑且目标不存在时，由本应用创建空文件（仅限家目录
 * `.termux` 内），内容只交给外部编辑器写入。应用不写入配置内容，也不在返回前台时重新加载。
 * 符号链接不在允许范围内，避免外部编辑器经 SAF 跟随到根外。
 */
object ConfigFileEditor {
    private const val CONFIG_DIR = ".termux"

    fun editIntent(context: Context, config: TerminalConfigFile): Intent {
        val homePath = File(context.filesDir, "home")
        if (Files.isSymbolicLink(homePath.toPath())) {
            throw IOException("home must not be a symbolic link")
        }
        val home = homePath.canonicalFile
        val dir = File(home, CONFIG_DIR)
        if (Files.isSymbolicLink(dir.toPath())) {
            throw IOException("$CONFIG_DIR must not be a symbolic link")
        }
        if (!dir.exists() && !dir.mkdirs()) {
            throw IOException("Failed to create $CONFIG_DIR directory")
        }
        if (!dir.isDirectory) {
            throw IOException("$CONFIG_DIR is not a directory")
        }
        val file = File(dir, config.fileName)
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
}
