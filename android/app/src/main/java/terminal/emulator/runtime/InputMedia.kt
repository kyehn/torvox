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

    /** 单个拖入文件/剪贴板图片的复制上限：外部 provider 不可信，流式计数超限即中止并删临时文件。 */
    internal const val MAX_COPIED_FILE_BYTES = 64L * 1024 * 1024

    /** 一次拖放全部复制内容的总上限：单文件上限挡不住多文件叠加填满缓存。 */
    internal const val MAX_DROP_TOTAL_BYTES = 128L * 1024 * 1024

    /** 一次拖放最多处理的 URI 数：ClipData 项数由外部应用决定，不得无界遍历/复制。 */
    internal const val MAX_DROPPED_ITEMS = 32

    /** 每个缓存目录保留的总字节上限：只限文件数时 32 份大文件仍可占满磁盘。 */
    internal const val MAX_CACHE_BYTES = 256L * 1024 * 1024

    private const val COPY_BUFFER_BYTES = 64 * 1024

    /** 拖放载荷是否可转成输入路径：URI 列表或图片。 */
    fun acceptsDrop(clipDescription: ClipDescription?): Boolean {
        if (clipDescription == null) return false
        if (clipDescription.hasMimeType(ClipDescription.MIMETYPE_TEXT_URILIST)) return true
        return (0 until clipDescription.mimeTypeCount).any {
            clipDescription.getMimeType(it).startsWith("image/")
        }
    }

    /** 拖放载荷中的 URI 项；没有 URI 的项（纯文本）不参与，最多取 [MAX_DROPPED_ITEMS] 项。 */
    fun droppedUris(clipData: ClipData?): List<Uri> {
        if (clipData == null) return emptyList()
        return (0 until minOf(clipData.itemCount, MAX_DROPPED_ITEMS))
            .mapNotNull { clipData.getItemAt(it).uri }
    }

    /** 一次拖入解析的结果：[copiedBytes] 只计本次实际复制进缓存的字节，`file://` 直用路径记 0。 */
    internal data class ResolvedDrop(val path: String, val copiedBytes: Long)

    /** POSIX shell 单引号包裹：空格、引号与 shell 元字符都作为字面路径传入。 */
    fun shellQuote(path: String): String = "'" + path.replace("'", "'\\''") + "'"

    /** 拖入 URI 对应的可读路径；读取或复制失败抛异常，由调用方逐项记日志。 */
    fun resolveDroppedUri(context: Context, uri: Uri): String =
        resolveDroppedUri(context, uri, MAX_COPIED_FILE_BYTES).path

    /**
     * 同 [resolveDroppedUri]，但本次复制不得超过 [maxCopiedBytes]（一次拖放的总量预算由调用方
     * 逐项扣减后传入）。`file://` 不读内容、不占预算：路径本身就是交付物，文件多大与复制无关。
     */
    fun resolveDroppedUri(context: Context, uri: Uri, maxCopiedBytes: Long): ResolvedDrop =
        when (uri.scheme?.lowercase()) {
            "file" -> {
                val path = uri.path ?: throw IOException("file URI 没有路径")
                val file = File(path)
                if (!file.isFile) throw IOException("file URI 不存在")
                ResolvedDrop(file.absolutePath, copiedBytes = 0L)
            }

            "content" -> {
                if (maxCopiedBytes <= 0L) throw IOException("拖入复制总量已达上限")
                val extension = extensionFor(mimeTypeOf(context, uri), "bin")
                val name = "dropped-${sha256Hex(uri.toString()).take(16)}.$extension"
                val cached = cacheContent(
                    context,
                    uri,
                    DROPPED_DIR,
                    name,
                    minOf(maxCopiedBytes, MAX_COPIED_FILE_BYTES),
                )
                ResolvedDrop(cached.absolutePath, copiedBytes = cached.length())
            }

            else -> throw IOException("不支持的 URI scheme: ${uri.scheme}")
        }

    /** 剪贴板图片保存到缓存目录；非图片、超限或读取失败抛异常。[maxBytes] 只供单测缩小规模。 */
    fun cacheClipboardImage(
        context: Context,
        uri: Uri,
        maxBytes: Long = MAX_COPIED_FILE_BYTES,
    ): File {
        val mime = mimeTypeOf(context, uri)
        if (mime == null || !mime.startsWith("image/")) {
            throw IOException("剪贴板 URI 不是图片: $mime")
        }
        // 每次粘贴都是新内容：固定文件名会让上一次粘贴的路径悄悄变成新图片。
        val dir = ensureCacheDir(context, CLIPBOARD_IMAGE_DIR)
        val file = writeTempFile(
            context,
            uri,
            dir,
            "clipboard-image-",
            ".${extensionFor(mime, "png")}",
            minOf(maxBytes, MAX_COPIED_FILE_BYTES),
        )
        pruneCacheDir(dir, CACHE_RETENTION, protect = file)
        return file
    }

    /**
     * 只保留目录中最新的 [keep] 个文件且总字节不超过 [maxTotalBytes]；其余删除。
     * 最新一份恒保留：它正是调用方马上要交付的路径，删掉等于刚复制完就失效。
     */
    internal fun pruneCacheDir(
        dir: File,
        keep: Int,
        maxTotalBytes: Long = MAX_CACHE_BYTES,
        protect: File? = null,
    ) {
        val files = dir.listFiles()?.filter { it.isFile } ?: return
        var keptCount = 0
        var keptBytes = 0L
        // protect（刚写完、马上要交付的那份）恒排第一：lastModified 只有毫秒精度，
        // 同毫秒的旧文件可能排在它前面，字节上限随即把新文件当旧的删掉。
        files.sortedWith(
            compareByDescending<File> { it == protect }.thenByDescending { it.lastModified() },
        ).forEach { file ->
            val length = file.length()
            if (keptCount == 0 || (keptCount < keep && keptBytes + length <= maxTotalBytes)) {
                keptCount++
                keptBytes += length
            } else {
                CacheFiles.deleteOrWarn(file, "InputMedia")
            }
        }
    }

    private fun mimeTypeOf(context: Context, uri: Uri): String? =
        runCatchingCancellable { context.contentResolver.getType(uri) }.getOrNull()

    private fun cacheContent(
        context: Context,
        uri: Uri,
        dirName: String,
        name: String,
        maxBytes: Long,
    ): File {
        val dir = ensureCacheDir(context, dirName)
        val temp = writeTempFile(context, uri, dir, "incoming-", ".tmp", maxBytes)
        try {
            val dest = File(dir, name)
            // 同目录内原子替换：旧缓存保持可读到新内容完整落盘，不存在先删后搬的空窗。
            Files.move(
                temp.toPath(),
                dest.toPath(),
                StandardCopyOption.REPLACE_EXISTING,
                StandardCopyOption.ATOMIC_MOVE,
            )
            pruneCacheDir(dir, CACHE_RETENTION, protect = dest)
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

    /**
     * 限界复制：边读边计数，超过 [maxBytes] 立即中止。不得先按 provider 报的大小判定——
     * 大小可缺失也可造假，流本身才是事实；`copyTo` 无界复制会让一个外部 URI 填满缓存分区。
     */
    private fun writeTempFile(
        context: Context,
        uri: Uri,
        dir: File,
        prefix: String,
        suffix: String,
        maxBytes: Long,
    ): File {
        require(maxBytes >= 0L) { "maxBytes 不得为负" }
        val temp = File.createTempFile(prefix, suffix, dir)
        try {
            val input = context.contentResolver.openInputStream(uri) ?: throw IOException("provider 未返回数据流")
            input.use { source ->
                temp.outputStream().use { sink ->
                    val buffer = ByteArray(COPY_BUFFER_BYTES)
                    var copiedBytes = 0L
                    while (true) {
                        val read = source.read(buffer)
                        if (read < 0) break
                        copiedBytes += read
                        if (copiedBytes > maxBytes) {
                            throw IOException("复制内容超过上限 $maxBytes 字节")
                        }
                        sink.write(buffer, 0, read)
                    }
                }
            }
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
