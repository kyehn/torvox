package terminal.emulator.util

import java.io.File
import java.io.IOException
import java.nio.file.Files

/** 创建目录并保留底层失败原因；幂等，已存在目录直接成功。 */
internal fun ensureDirectory(directory: File, description: String) {
    try {
        Files.createDirectories(directory.toPath())
    } catch (error: IOException) {
        throw IOException("Failed to create $description", error)
    }
}
