package terminal.emulator

import android.content.Context
import android.database.MatrixCursor
import android.provider.DocumentsContract.Document
import android.webkit.MimeTypeMap
import terminal.emulator.runtime.LogUtil
import terminal.emulator.util.DirectoryListing
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.attribute.BasicFileAttributes
import java.util.Locale

/**
 * 是否是编辑器「替换保存」的让位文件：`<数字>.rollback`（如 `15398985.rollback`）。
 *
 * 只隐藏这个精确形状：任何 `*.rollback` 都隐藏会让用户自己的 `config.rollback`
 * 备份在文件选择器里凭空消失。
 */
internal fun isEditorRollbackName(name: String): Boolean {
    if (!name.endsWith(DocumentQueries.ROLLBACK_SUFFIX)) return false
    val base = name.removeSuffix(DocumentQueries.ROLLBACK_SUFFIX)
    return base.isNotEmpty() && base.all { it in '0'..'9' }
}

/**
 * 查询侧辅助：根目录解析、链接条目归一、行组装、MIME 判定。
 *
 * 从 [TerminalDocumentsProvider] 拆分出来，使提供者主体只剩 DocumentsProvider override 入口，函数数回到 detekt
 * TooManyFunctions 阈值内。变更操作见 [DocumentMutations]。
 */
internal class DocumentQueries(
    private val context: Context,
    private val listDirectoryEntries: DirectoryListing = { it.listFiles() },
) {
    companion object {
        /** 编辑器替换保存流程的让位文件后缀（`deploy.sh` → `15398985.rollback`）。 */
        const val ROLLBACK_SUFFIX = ".rollback"
    }

    /**
     * 暴露给系统文件选择器的家目录，返回**规范形式**：`encodeDocId` 以
     * `rootDir.canonicalPath` 剥前缀，若这里交出词法路径形式（`/data/user/0/…` 之类
     * 经符号链接祖先到达的 `filesDir`），前缀就剥不掉，链接条目的 docId 退化成整条
     * 绝对路径，客户端回查时被重新拼到根目录下而永远打不开。
     */
    fun rootDir(): File = File(
        context.filesDir,
        "home",
    ).also { directory ->
        try {
            Files.createDirectories(directory.toPath())
        } catch (error: IOException) {
            LogUtil.warn(
                "TerminalDocumentsProvider",
                "Failed to create home directory: ${error.javaClass.simpleName}",
            )
        }
    }.let { TerminalDocumentsProvider.canonicalFile(it) }

    // 链接条目返回链接自身而非目标：与 queryChildDocuments 给出的行
    // 保持同一 docId，否则客户端按浏览结果回查会拿到另一个 id。
    // Termux 无此区分（绝对路径即 id）；此处在 Termux 行为之上补齐
    // 链接身份一致性。
    fun resolveLinkEntry(documentId: String, rootDir: File): File {
        val linkCandidate = File(rootDir, documentId)
        // 包含性复用 isHomeLink（规范路径判据：目标存在时解析到目标，目标不存在时留在链接自身）：
        // 此处曾用词法 Path.normalize 自行判断，那既不消解 ".."，也与 isHomeLink
        // 重复，同一条规则的两套实现迟早分叉。
        // 非链接：decodeDocId 内部已做根内校验并返回规范化的 File，
        // 此处再判一次只是对同一个已规范化路径多两次文件系统往返。
        if (!TerminalDocumentsProvider.isHomeLink(linkCandidate, rootDir)) {
            return TerminalDocumentsProvider.decodeDocId(documentId, rootDir)
        }
        return linkCandidate
    }

    fun canonicalOrNull(file: File): String? = try {
        file.canonicalPath
    } catch (error: IOException) {
        LogUtil.warn(
            "TerminalDocumentsProvider",
            "query skipping unreadable entry: ${error.javaClass.simpleName}",
        )
        null
    }

    fun addDocRow(
        cursor: MatrixCursor,
        file: File,
        rootDir: File,
        columns: Array<out String>,
        isDirectory: Boolean = file.isDirectory,
    ) {
        val docId = TerminalDocumentsProvider.encodeDocId(file, rootDir) ?: return
        addRow(cursor, docId, file.name, isDirectory, file.length(), file.lastModified(), columns)
    }

    /**
     * 读一个目录的全部子项，每项**只做一次** `lstat`，且不做路径规范化。
     *
     * 旧实现逐行调用 `encodeDocId`，后者对每个条目都要 `rootDir.canonicalPath`
     * （每行重算）、`Files.isSymbolicLink`（lstat）与 1~2 次 `file.canonicalPath`
     * （沿路径逐级 lstat + readlink），再加 `length()`/`lastModified()` 各一次 stat；
     * 300 项的目录在提供者内实测 **600ms**（`slow listing` 日志）。
     *
     * 现在目录本身先规范化一次（`parentCanonical`），非链接子项的行号/大小/时间
     * 全部取自这一次 `lstat`：子项路径 = 父规范路径 + 名字，名字不含分隔符，
     * 包含性由结构保证，无需再解析。符号链接仍按目标判断包含性（沿用旧行为：
     * 指向 home 之外的链接跳过），且大小/时间仍取目标——与 `encodeDocId` 的注释一致，
     * 链接条目的身份是链接自身，客户端看到的目标大小不变。
     */
    fun readChildren(parentCanonical: File, rootCanonical: String): List<ChildEntry> {
        val parentRel = TerminalDocumentsProvider.relativeDocId(parentCanonical.path, rootCanonical)
        val entries = ArrayList<ChildEntry>()
        // 列举失败不是「空目录」：空游标让客户端把读不到的目录当成空目录，
        // 继续往一个看不见内容的路径写入。
        val children =
            listDirectoryEntries(parentCanonical)
                ?: throw FileNotFoundException("queryChildDocuments: cannot list directory")
        for (child in children) {
            // 编辑器「替换保存」的让位文件（rename 原文件为 `.rollback` → 建同名
            // 新文件 → 删让位文件）是过程性临时名，不是用户文件：列表不显示它。
            // 显示的后果是客户端缓存列表里留下已删除的幽灵行，回查幽灵行触发
            // 框架 W 级日志「DocumentsProvider: Failed during query ... no such
            // document '*.rollback'」。rename/delete 走 docId 直呼不经列表，
            // 隐藏它不影响编辑器的替换流程本身。
            if (isEditorRollbackName(child.name)) {
                continue
            }
            val attributes =
                try {
                    Files.readAttributes(
                        child.toPath(),
                        BasicFileAttributes::class.java,
                        LinkOption.NOFOLLOW_LINKS,
                    )
                } catch (error: IOException) {
                    LogUtil.warn(
                        "TerminalDocumentsProvider",
                        "query skipping unreadable entry: ${error.javaClass.simpleName}",
                    )
                    continue
                }
            val docId = if (parentRel.isEmpty()) child.name else "$parentRel/${child.name}"
            val sortKey = child.name.lowercase(Locale.ROOT)
            if (!attributes.isSymbolicLink) {
                entries +=
                    ChildEntry(
                        docId = docId,
                        name = child.name,
                        isDirectory = attributes.isDirectory,
                        size = attributes.size(),
                        modified = attributes.lastModifiedTime().toMillis(),
                        sortKey = sortKey,
                    )
                continue
            }
            val target = canonicalOrNull(child) ?: continue
            if (!TerminalDocumentsProvider.isInsideRoot(target, rootCanonical)) continue
            entries +=
                ChildEntry(
                    docId = docId,
                    name = child.name,
                    isDirectory = child.isDirectory,
                    size = child.length(),
                    modified = child.lastModified(),
                    sortKey = sortKey,
                )
        }
        return entries.sortedWith(compareByDescending<ChildEntry> { it.isDirectory }.thenBy { it.sortKey })
    }

    fun addChildRow(cursor: MatrixCursor, entry: ChildEntry, columns: Array<out String>) {
        addRow(cursor, entry.docId, entry.name, entry.isDirectory, entry.size, entry.modified, columns)
    }

    /** 行组装：MIME、能力位与列投影只在这里定义，列表与单文档两条路径共用。 */
    private fun addRow(
        cursor: MatrixCursor,
        docId: String,
        name: String,
        isDirectory: Boolean,
        size: Long,
        modified: Long,
        columns: Array<out String>,
    ) {
        val mime = if (isDirectory) Document.MIME_TYPE_DIR else getMimeType(name)
        var flags = 0
        if (isDirectory) flags = flags or Document.FLAG_DIR_SUPPORTS_CREATE
        flags = flags or Document.FLAG_SUPPORTS_DELETE or Document.FLAG_SUPPORTS_WRITE
        // 重命名/复制/移动均已实现并单测覆盖：不声明客户端就不提供入口，
        // “无法重命名/复制”报障即源于此。
        flags =
            flags or
            Document.FLAG_SUPPORTS_RENAME or
            Document.FLAG_SUPPORTS_COPY or
            Document.FLAG_SUPPORTS_MOVE
        // 与 Termux 一致：图片声明缩略图支持，对应 openDocumentThumbnail。
        if (mime.startsWith("image/")) flags = flags or Document.FLAG_SUPPORTS_THUMBNAIL
        cursor.newRow().apply {
            if (Document.COLUMN_DOCUMENT_ID in columns) add(Document.COLUMN_DOCUMENT_ID, docId)
            if (Document.COLUMN_DISPLAY_NAME in columns) add(Document.COLUMN_DISPLAY_NAME, name)
            if (Document.COLUMN_MIME_TYPE in columns) add(Document.COLUMN_MIME_TYPE, mime)
            if (Document.COLUMN_SIZE in columns) add(Document.COLUMN_SIZE, size)
            if (Document.COLUMN_LAST_MODIFIED in columns) add(Document.COLUMN_LAST_MODIFIED, modified)
            if (Document.COLUMN_FLAGS in columns) add(Document.COLUMN_FLAGS, flags)
        }
    }

    fun getMimeType(fileName: String): String {
        val extension = fileName.substringAfterLast('.', "").lowercase(Locale.ROOT)
        if (extension.isEmpty()) return "application/octet-stream"
        return MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension) ?: "application/octet-stream"
    }
}

/**
 * 目录项，字段全部来自 [`DocumentQueries.readChildren`] 里那一次 `lstat`（链接取目标）。
 */
internal data class ChildEntry(
    val docId: String,
    val name: String,
    val isDirectory: Boolean,
    val size: Long,
    val modified: Long,
    val sortKey: String,
)
