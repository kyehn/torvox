package terminal.emulator.runtime

import android.content.ClipData
import android.content.ClipDescription
import android.content.Context
import android.net.Uri
import android.webkit.MimeTypeMap
import terminal.emulator.util.CacheFiles
import terminal.emulator.util.ensureDirectory
import terminal.emulator.util.runCatchingCancellable
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/**
 * 拖入文件与剪贴板图片的输入路径。
 *
 * `file://` 直接用其路径；`content://` 先复制到 `context.cacheDir` 的私有子目录再取缓存路径——
 * 外部 URI 的读权限只在复制期间有效，终端里必须留下一个真实路径可用。
 *
 * 缓存文件名由来源 URI 决定：同一 URI 重复拖入覆盖同一文件，不随操作次数膨胀。
 */
internal object InputMedia {
    private const val DROPPED_DIR = "dropped"
    private const val CLIPBOARD_IMAGE_DIR = "clipboard-images"

    /** 每个缓存目录保留的最新文件数：缓存无上限会被每次拖入/粘贴永久占用磁盘。 */
    internal const val CACHE_RETENTION = 32

    /** 拖放载荷是否可转成输入路径：URI 列表或图片。 */
    fun acceptsDrop(clipDescription: ClipDescription?): Boolean {
        if (clipDescription == null) return false
        if (clipDescription.hasMimeType(ClipDescription.MIMETYPE_TEXT_URILIST)) return true
        return (0 until clipDescription.mimeTypeCount).any {
            clipDescription.getMimeType(it).startsWith("image/")
        }
    }

    /** 拖放载荷中的 URI 项；没有 URI 的项（纯文本）不参与。 */
    fun droppedUris(clipData: ClipData?): List<Uri> {
        if (clipData == null) return emptyList()
        return (0 until clipData.itemCount).mapNotNull { clipData.getItemAt(it).uri }
    }

    /** POSIX shell 单引号包裹：空格、引号与 shell 元字符都作为字面路径传入。 */
    fun shellQuote(path: String): String = "'" + path.replace("'", "'\\''") + "'"

    /** 拖入 URI 对应的可读路径；读取或复制失败抛异常，由调用方逐项记日志。 */
    fun resolveDroppedUri(context: Context, uri: Uri): String = when (uri.scheme?.lowercase()) {
        "file" -> {
            val path = uri.path ?: throw IOException("file URI 没有路径")
            val file = File(path)
            if (!file.isFile) throw IOException("file URI 不存在")
            file.absolutePath
        }

        "content" -> {
            val extension = extensionFor(mimeTypeOf(context, uri), "bin")
            val name = "dropped-${sha256Hex(uri.toString()).take(16)}.$extension"
            cacheContent(context, uri, DROPPED_DIR, name).absolutePath
        }

        else -> throw IOException("不支持的 URI scheme: ${uri.scheme}")
    }

    /** 剪贴板图片保存到缓存目录；非图片或读取失败抛异常。 */
    fun cacheClipboardImage(context: Context, uri: Uri): File {
        val mime = mimeTypeOf(context, uri)
        if (mime == null || !mime.startsWith("image/")) {
            throw IOException("剪贴板 URI 不是图片: $mime")
        }
        // 每次粘贴都是新内容：固定文件名会让上一次粘贴的路径悄悄变成新图片。
        val dir = ensureCacheDir(context, CLIPBOARD_IMAGE_DIR)
        val file = writeTempFile(context, uri, dir, "clipboard-image-", ".${extensionFor(mime, "png")}")
        pruneCacheDir(dir, CACHE_RETENTION)
        return file
    }

    /** 只保留目录中最新的 [keep] 个文件；其余删除。 */
    internal fun pruneCacheDir(dir: File, keep: Int) {
        val files = dir.listFiles()?.filter { it.isFile } ?: return
        if (files.size <= keep) return
        files.sortedByDescending { it.lastModified() }
            .drop(keep)
            .forEach { CacheFiles.deleteOrWarn(it, "InputMedia") }
    }

    private fun mimeTypeOf(context: Context, uri: Uri): String? =
        runCatchingCancellable { context.contentResolver.getType(uri) }.getOrNull()

    private fun cacheContent(context: Context, uri: Uri, dirName: String, name: String): File {
        val dir = ensureCacheDir(context, dirName)
        val temp = writeTempFile(context, uri, dir, "incoming-", ".tmp")
        try {
            val dest = File(dir, name)
            // 同目录内原子替换：旧缓存保持可读到新内容完整落盘，不存在先删后搬的空窗。
            Files.move(
                temp.toPath(),
                dest.toPath(),
                StandardCopyOption.REPLACE_EXISTING,
                StandardCopyOption.ATOMIC_MOVE,
            )
            pruneCacheDir(dir, CACHE_RETENTION)
            return dest
        } finally {
            discardTemp(temp)
        }
    }

    private fun ensureCacheDir(context: Context, dirName: String): File {
        val dir = File(context.cacheDir, dirName)
        ensureDirectory(dir, "cache directory: ${dir.name}")
        return dir
    }

    private fun writeTempFile(context: Context, uri: Uri, dir: File, prefix: String, suffix: String): File {
        val temp = File.createTempFile(prefix, suffix, dir)
        try {
            val input = context.contentResolver.openInputStream(uri) ?: throw IOException("provider 未返回数据流")
            input.use { source -> temp.outputStream().use { sink -> source.copyTo(sink) } }
            return temp
        } catch (error: Throwable) {
            discardTemp(temp)
            throw error
        }
    }

    private fun discardTemp(temp: File) = CacheFiles.deleteOrWarn(temp, "InputMedia")

    private fun extensionFor(mime: String?, fallback: String): String {
        val extension = mime?.let { MimeTypeMap.getSingleton().getExtensionFromMimeType(it) }?.lowercase()
        val valid = extension != null &&
            extension.length in 1..8 &&
            extension.all { it in 'a'..'z' || it in '0'..'9' }
        return if (valid) extension else fallback
    }
}
