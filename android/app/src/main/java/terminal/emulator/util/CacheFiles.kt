package terminal.emulator.util

import terminal.emulator.runtime.LogUtil
import java.io.File
import java.nio.file.Files
import java.nio.file.LinkOption

/** 清理缓存文件并把删除失败暴露到日志，避免静默占用磁盘。 */
internal object CacheFiles {
    fun deleteOrWarn(file: File, tag: String) {
        if (file.delete()) return
        if (Files.exists(file.toPath(), LinkOption.NOFOLLOW_LINKS)) {
            LogUtil.warn(tag, "无法清理缓存文件: ${file.name}")
        }
    }
}
