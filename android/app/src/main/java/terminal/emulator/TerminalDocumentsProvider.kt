package terminal.emulator

import android.content.Context
import android.content.res.AssetFileDescriptor
import android.database.Cursor
import android.database.MatrixCursor
import android.graphics.Point
import android.os.CancellationSignal
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.provider.DocumentsProvider
import terminal.emulator.runtime.LogUtil
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.nio.file.Files
import java.util.Locale

class TerminalDocumentsProvider : DocumentsProvider() {
    companion object {
        val AUTHORITY = "${BuildConfig.APPLICATION_ID}.documents"
        const val ROOT_ID = "terminal_home"
        private const val TAG = "TerminalDocumentsProvider"

        // 搜索结果上限，与 Termux 的 MAX_SEARCH_RESULTS 对齐。
        private const val MAX_SEARCH_RESULTS = 50

        /**
         * 搜索遍历的目录项上限（[querySearchDocuments] 的工作量上限）。
         *
         * 结果上限挡不住工作量：一个不含匹配项的 home 目录会被**完整**遍历——无深度上限、
         * 无已访问集合、无取消检查，全程占用调用方的 binder 线程。已装满的 SDK 目录轻易
         * 达到数十万项，于是文档选择器里的搜索既不返回也不响应关闭。
         *
         * 故结果与遍历量各自设限。触顶即停止并如实告知调用方（见 `truncated`），不谎称
         * 「这就是全部结果」。
         */
        private const val MAX_SEARCH_VISITS = 20_000

        /** SAF mode 字符串的最大长度（`ParcelFileDescriptor.parseMode` 的上界）。 */
        private const val MAX_OPEN_MODE_LENGTH = 4

        /** 列举超过该耗时即落日志：正常规模在毫秒级，出现即说明目录规模异常。 */
        private const val SLOW_LISTING_MILLIS = 250L

        /** mode 字符串允许的字符（与 [parseOpenMode] 的语义集合一致）。 */
        private const val OPEN_MODE_CHARACTERS = "rwatsd"

        private val ROOT_PROJECTION =
            arrayOf(
                Root.COLUMN_ROOT_ID,
                Root.COLUMN_DOCUMENT_ID,
                Root.COLUMN_TITLE,
                Root.COLUMN_SUMMARY,
                Root.COLUMN_FLAGS,
                Root.COLUMN_ICON,
                Root.COLUMN_MIME_TYPES,
                Root.COLUMN_AVAILABLE_BYTES,
            )

        private val DOC_PROJECTION =
            arrayOf(
                Document.COLUMN_DOCUMENT_ID,
                Document.COLUMN_DISPLAY_NAME,
                Document.COLUMN_MIME_TYPE,
                Document.COLUMN_SIZE,
                Document.COLUMN_LAST_MODIFIED,
                Document.COLUMN_FLAGS,
            )

        /**
         * 规范化 [file]，失败时换成不带路径的通用异常。
         *
         * `File.canonicalFile` 抛的 [IOException] 消息带绝对路径（符号链接环、
         * 权限等情形），原样跨 Binder 会把家目录真实路径泄给客户端与框架
         * 日志。提供者内一切规范化都走这里（查询侧的 `canonicalOrNull`
         * 返回 null 除外），且不挂 cause，免得堆栈把原消息带出去。
         */
        internal fun canonicalFile(file: File): File = try {
            file.canonicalFile
        } catch (_: IOException) {
            throw FileNotFoundException("Document not found or not accessible")
        }

        /** [canonicalFile] 的路径形式，同样的脱敏口径。 */
        internal fun canonicalPath(file: File): String = canonicalFile(file).path

        fun encodeDocId(file: File, rootDir: File): String? {
            val rootPath = canonicalPath(rootDir)
            // 对符号链接，编码链接自身的路径而非其规范目标：
            // SAF 客户端于是寻址该链接条目本身，
            // deleteDocument 只删除链接——绝不会删除目标的整棵目录树。
            // 包含性仍针对规范路径检查（指向 home 之外的链接在下文被跳过，同之前）。
            val isLink = Files.isSymbolicLink(file.toPath())
            val filePath = if (isLink) file.path else canonicalPath(file)
            val fileCanonical = canonicalPath(file)
            // 终端中指向 home 目录之外的符号链接很常见
            // （如 ln -s /sdcard/x ~/link）。跳过它们而非抛异常
            // ——require() 会使每次浏览都中断整个 SAF 目录列举。
            if (!isInsideRoot(fileCanonical, rootPath) || !isInsideRoot(filePath, rootPath)) {
                return null
            }
            // 根身份只认真实 inode：指向根的符号链接是家目录里的普通条目，
            // 若也编码成 ROOT_ID，SAF 客户端就拿不到这个链接，改名/移动/复制的
            // 返回值还会把客户端直接送回家目录。
            return if (!isLink && fileCanonical == rootPath) {
                ROOT_ID
            } else {
                relativeDocId(filePath, rootPath)
            }
        }

        /**
         * 规范路径 [path] 相对根 [rootCanonical] 的 docId；根自身为空串。
         *
         * 行内 docId 的前缀剥离只有这一份实现：目录列举（[DocumentQueries.readChildren]）
         * 与单条编码（[encodeDocId]）各写一遍时，任一处改了分隔符处理，
         * 列举出来的 docId 就与回查时的编码不再是同一个字符串。
         */
        internal fun relativeDocId(path: String, rootCanonical: String): String =
            if (path == rootCanonical) "" else path.removePrefix(rootCanonical + File.separator)

        /**
         * 规范路径 [path] 是否落在根 [rootCanonical] 之内（含根本身）。
         *
         * 前缀必须带分隔符：`/home2` 不得被判为在 `/home` 之内。链接目标、去前缀别名
         * 与目录列举共用这一条判据，避免同一条规则出现分叉实现。
         */
        fun isInsideRoot(path: String, rootCanonical: String): Boolean =
            path == rootCanonical || path.startsWith(rootCanonical + File.separator)

        fun decodeDocId(docId: String, rootDir: File): File {
            requireEntryInsideRoot(docId, rootDir)
            if (docId == ROOT_ID) return canonicalFile(rootDir)
            // 树 URI 线形：外部文件管理器经树 URI 寻址时，传进来的 docId 会带上树根前缀
            // （`terminal_home/nix.conf`），而本提供者行内只发行无前缀的相对路径。
            // 真机 logcat 实证：该前缀形 delete/rename 落到 `home/terminal_home/…`（不存在）而失败。
            // 精确路径优先（家目录里真有一个 `terminal_home` 子目录时，其行内地址不受影响），
            // 仅当精确路径不存在、去前缀后仍在根内时接受别名；两者都不存在时按原样解码，
            // 错误形态与此前一致。返回值恒为无前缀的规范地址，调用方回传的 docId 自愈为行内形式。
            val exact = File(rootDir, docId)
            val rootPrefix = "$ROOT_ID/"
            if (docId.startsWith(rootPrefix) && !exact.exists() &&
                !Files
                    .isSymbolicLink(exact.toPath())
            ) {
                // 去前缀别名只收无链接的普通路径：前缀形恰好命中一条家目录内的链接时，
                // 交给原样解码走链接自身的读写分支（重命名只动链接、删除只删链接）。
                val stripped = File(rootDir, docId.removePrefix(rootPrefix))
                if (!Files
                        .isSymbolicLink(stripped.toPath())
                ) {
                    val resolved = canonicalFile(stripped)
                    requireInsideRoot(resolved, rootDir)
                    return resolved
                }
            }
            val resolved = canonicalFile(exact)
            requireInsideRoot(resolved, rootDir)
            return resolved
        }

        /**
         * [rawFile] 是否是**按链接自身操作**的那一类符号链接条目。
         *
         * 判据是**规范路径**（[File.getCanonicalPath]）：目标存在时规范路径解析到目标，
         * 目标不存在（悬空链接）时规范路径留在链接自身。于是：
         *
         * - 指向家目录内的链接：规范路径在根内 → 属此类。删除只删链接 inode，
         *   复制只复制 inode，链接指向的目标不被搬走或改名；
         * - 指向家目录之外的链接：规范路径在根外 → 不属此类。寻址一律拒绝，
         *   家目录之外的目标既不被读进家目录，也不被删改；
         * - 悬空链接：目标不存在、无从解析，规范路径留在链接自身 → 属此类。
         *
         * [rawFile] 可能含 ".." 段（恶意 docId），而 [File] 不会规范化它们：
         * 规范解析父目录后重新追加文件名，使判据覆盖实际被触及的条目。
         * 条目自身也必须落在根内：`../outside-link` 这种指向家目录的站外链接
         * 不是家目录条目，按链接操作会删改根外文件。
         */
        fun isHomeLink(rawFile: File, rootDir: File): Boolean {
            if (!Files
                    .isSymbolicLink(rawFile.toPath())
            ) {
                return false
            }
            val parentCanonical = rawFile.parentFile?.let { canonicalFile(it) } ?: return true
            val linkEntry = File(parentCanonical, rawFile.name)
            val rootPath = canonicalPath(rootDir)
            if (!isInsideRoot(linkEntry.path, rootPath)) {
                return false
            }
            val linkPath = canonicalPath(linkEntry)
            return isInsideRoot(linkPath, rootPath)
        }

        /**
         * 校验 docId 词法上指向的条目（不跟随最后一段链接）落在根内。
         *
         * `decodeDocId` 的规范路径校验会被 `..` 别名绕过：`../outside-link`
         * 若是一条指向家目录的站外链接，规范路径落在根内，校验通过，
         * 但被操作的条目在根外。故所有寻址入口先按父目录规范路径 + 文件名
         * 定位条目自身，再允许后续解析。
         */
        internal fun requireEntryInsideRoot(docId: String, rootDir: File) {
            val rawFile = File(rootDir, docId)
            val parent = rawFile.parentFile?.let { canonicalFile(it) } ?: canonicalFile(rootDir)
            val entry = File(parent, rawFile.name)
            if (!isInsideRoot(entry.path, canonicalPath(rootDir))) {
                // 消息不带 docId/路径：异常会跨 Binder 并可能被框架写进日志，
                // 文件名与绝对路径不该随之泄漏（客户端本就知道自己请求了什么）。
                throw FileNotFoundException("Access denied: outside the terminal home directory")
            }
        }

        internal fun requireInsideRoot(file: File, rootDir: File) {
            val root = canonicalFile(rootDir)
            val target = canonicalFile(file)
            if (!isInsideRoot(target.path, root.path)) {
                throw FileNotFoundException("Access denied: outside the terminal home directory")
            }
        }

        internal fun parseOpenMode(mode: String): Int {
            // 抛 FileNotFoundException 而非 require() 的 IllegalArgumentException：
            // openDocument 跨 Binder 返回，后者在调用方进程里是未捕获异常（崩溃），
            // 前者才是 SAF 契约里「这个文档打不开」的可处理失败。
            fun unsupported(reason: String): Nothing =
                throw FileNotFoundException("Unsupported open mode '$mode': $reason")
            if (mode.isEmpty() || mode.length > MAX_OPEN_MODE_LENGTH) {
                unsupported("length must be 1..$MAX_OPEN_MODE_LENGTH")
            }
            if (!mode.all { it in OPEN_MODE_CHARACTERS }) {
                unsupported("allowed characters are $OPEN_MODE_CHARACTERS")
            }
            val read = mode.contains('r')
            val write = mode.contains('w')
            val append = mode.contains('a')
            if (!read && !write && !append) {
                unsupported("needs at least one of r/w/a")
            }
            var parsed =
                if (read && write) {
                    ParcelFileDescriptor.MODE_READ_WRITE
                } else if (write || append) {
                    ParcelFileDescriptor.MODE_WRITE_ONLY
                } else {
                    ParcelFileDescriptor.MODE_READ_ONLY
                }
            if (write || append) parsed = parsed or ParcelFileDescriptor.MODE_CREATE
            if (append) parsed = parsed or ParcelFileDescriptor.MODE_APPEND
            // SAF 的 "w" 与 "wt" 都截断，追加模式不得隐式截断。
            if (mode == "w" || mode.contains('t')) parsed = parsed or ParcelFileDescriptor.MODE_TRUNCATE
            return parsed
        }
    }

    /**
     * 提供者创建即开始监视家目录：客户端看得见哪一层，查询哪一层时再登记
     * （见 [DocumentWatcher]）。根目录在此登记，`queryChildDocuments` 登记其余。
     */
    override fun onCreate(): Boolean {
        watcher.watch(queries.rootDir())
        return true
    }

    /**
     * 系统停止提供者时释放全部目录监视与广播线程。
     *
     * `onCreate` 必然先执行，故此处 [watcher] 已初始化；若进程继续存活而提供者被
     * 再次拉起，下一次查询会重新登记并向观察者广播。
     */
    override fun shutdown() {
        watcher.shutdown()
        // 写回通知线程由本提供者创建，必须由本提供者回收：
        // 平台给的 shutdown() 是唯一释放钩子，而进程还可能继续存活。
        // 退出后置空，下次用时重建——与目录监视器同一套「停用后可再拉起」的约定。
        synchronized(this) {
            closeNotifyThread?.quitSafely()
            closeNotifyThread = null
            closeNotifyHandler = null
        }
        super.shutdown()
    }

    private val providerContext: Context
        get() = requireNotNull(context) { "TerminalDocumentsProvider requires a Context" }

    private val queries: DocumentQueries by lazy {
        DocumentQueries(providerContext)
    }

    private val watcher: DocumentWatcher by lazy {
        DocumentWatcher(
            providerContext,
            { queries.rootDir() },
        )
    }

    private val mutations: DocumentMutations by lazy {
        DocumentMutations(
            providerContext,
            { queries.rootDir() },
        )
    }

    /**
     * 写回通知的回调线程。`openDocument` 跑在 Binder 线程上，而
     * `ParcelFileDescriptor.OnCloseListener` 需要一个带 Looper 的 Handler。
     *
     * 用专用线程而非主 Looper：回调要读盘（`rootDir()` 的 `mkdirs`/`isDirectory`）
     * 并广播，写在主线程既触发 StrictMode 的磁盘写告警，也会让通知排在整帧
     * 渲染之后；进程被切后台/回收时主 Looper 排空不完，通知就永久丢了。
     * 专用线程只做这一次 I/O，不与渲染争主线程；provider 的生命周期等于进程，
     * 线程随进程消亡，无需单独回收（`ContentProvider` 也没有可覆写的销毁钩子）。
     */
    private var closeNotifyThread: HandlerThread? = null
    private var closeNotifyHandler: Handler? = null

    /** 取写回通知的 Handler；线程已退出时重建。 */
    private fun closeNotifyHandler(): Handler {
        synchronized(this) {
            val thread = closeNotifyThread
            val handler = closeNotifyHandler
            if (thread != null && handler != null && thread.isAlive) return handler
            val newThread = HandlerThread("terminal-documents-writeback").apply { start() }
            closeNotifyThread = newThread
            return Handler(newThread.looper).also { closeNotifyHandler = it }
        }
    }

    override fun queryRoots(projection: Array<out String>?): Cursor {
        val columns = projection ?: ROOT_PROJECTION
        val rootDir = queries.rootDir()
        val cursor = MatrixCursor(columns)
        cursor.newRow().apply {
            if (Root.COLUMN_ROOT_ID in columns) add(Root.COLUMN_ROOT_ID, ROOT_ID)
            if (Root.COLUMN_DOCUMENT_ID in columns) add(Root.COLUMN_DOCUMENT_ID, encodeDocId(rootDir, rootDir))
            if (Root.COLUMN_TITLE in columns) add(Root.COLUMN_TITLE, "Terminal Home")
            // 摘要不放绝对路径：根的家目录路径对 SAF 客户端无用，却会把应用私有
            // 目录结构暴露给任何能查询根的应用。标题已足够标识。
            if (Root.COLUMN_SUMMARY in columns) add(Root.COLUMN_SUMMARY, null)
            if (Root.COLUMN_FLAGS in columns) {
                add(
                    Root.COLUMN_FLAGS,
                    Root.FLAG_SUPPORTS_CREATE or Root.FLAG_SUPPORTS_SEARCH or Root.FLAG_SUPPORTS_IS_CHILD,
                )
            }
            if (Root.COLUMN_ICON in columns) add(Root.COLUMN_ICON, R.mipmap.ic_launcher)
            if (Root.COLUMN_MIME_TYPES in columns) add(Root.COLUMN_MIME_TYPES, "*/*")
            if (Root.COLUMN_AVAILABLE_BYTES in columns) add(Root.COLUMN_AVAILABLE_BYTES, rootDir.freeSpace)
        }
        context?.contentResolver?.let { resolver ->
            cursor.setNotificationUri(
                resolver,
                DocumentsContract.buildRootsUri(AUTHORITY),
            )
        }
        return cursor
    }

    override fun queryDocument(documentId: String, projection: Array<out String>?): Cursor? {
        val columns = projection ?: DOC_PROJECTION
        val rootDir = queries.rootDir()
        // 缺失文档（含越出根目录、地址不可解析）回 null 游标，而不是抛
        // FileNotFoundException：框架的 `DocumentsProvider#query` 捕获该异常后回的
        // 同样是 null 游标，客户端看到的结果逐位相同，差异只有它在 catch 块打出的一条
        // W 级「Failed during query」。文件管理器的「替换保存」流程每次都先回查让位
        // 文件与原 docId，真机上每次回查都留下一条这样的框架告警。
        // 越出根目录的 docId 同样回 null：它与「文档不存在」对客户端是同一件事，
        // 且不泄露根外是否存在。
        val file =
            try {
                queries.resolveLinkEntry(documentId, rootDir)
            } catch (error: FileNotFoundException) {
                return null
            }
        // 此前无条件 addDocRow 会回一行 size=0/lastModified=0 的空壳：客户端把不存在的
        // 路径当成仍存在，新建/改名撞「路径已存在」，列表停在旧快照。回 null 游标同样
        // 不含任何行，且被框架原样转交客户端。
        // 链接按链接自身判存在（lstat 语义）：断链会出现在列举结果里，按列举结果回查
        // 必须同样拿得到，否则客户端点开列举里的条目就报「不存在」。
        if (!file.exists() &&
            !Files
                .isSymbolicLink(file.toPath())
        ) {
            return null
        }
        // 游标在全部可能失败的检查之后才建：查询失败时框架只回 null，先建后失败会留下
        // 没人关闭的游标，回收时平台打出「A resource failed to call AbstractCursor.close.」
        // 告警。
        val cursor = MatrixCursor(columns)
        queries.addDocRow(cursor, file, rootDir, columns)
        context?.contentResolver?.let { resolver ->
            // 通知 URI 取由文件反推的行内 docId，而非客户端传来的原样字符串。
            // 树 URI 寻址传的是 `terminal_home/nix.conf`，广播只发行 `nix.conf`，
            // 两者构成兄弟 URI——注册成前缀形式就永远收不到广播，客户端于是
            // 停在旧快照上，拿幽灵行把创建/改名拒成「路径已存在」。
            // 站外链接（`ln -s /sdcard/x ~/link`）编码得 null：addDocRow 已按同一
            // 判断跳过该行，这里同样不设通知 URI，而不是把合法输入当不变量破坏。
            encodeDocId(file, rootDir)?.let { docId ->
                cursor.setNotificationUri(
                    resolver,
                    DocumentsContract.buildDocumentUri(AUTHORITY, docId),
                )
            }
        }
        return cursor
    }

    override fun queryChildDocuments(
        parentDocumentId: String,
        projection: Array<out String>?,
        sortOrder: String?,
    ): Cursor? {
        val started = SystemClock.elapsedRealtime()
        val columns = projection ?: DOC_PROJECTION
        val rootDir = queries.rootDir()
        // 同 queryDocument：目录不存在、越出根目录、或内容列举失败，一律回 null 游标。
        // 框架把 FileNotFoundException 吞成同样的 null 游标，客户端看到的完全一致，
        // 差异只有框架在 catch 块打出的一条 W 级「Failed during query」。
        val parent =
            try {
                decodeDocId(parentDocumentId, rootDir).also { requireInsideRoot(it, rootDir) }
            } catch (error: FileNotFoundException) {
                return null
            }
        // 规范路径只算一次：列目录与行编码都以它为准（子项路径 = 父规范路径 + 名字）。
        val parentCanonical = canonicalFile(parent)
        if (!parentCanonical.isDirectory) {
            return null
        }
        watcher.watch(parentCanonical)
        // 每项一次 lstat，排序键 `isDirectory` 与折叠名也只取一次，
        // 避免 O(n log n) 次比较各触发一次 stat，也避免默认 Locale 把 `i` 排错。
        val entries =
            try {
                queries.readChildren(parentCanonical, canonicalPath(rootDir))
            } catch (error: FileNotFoundException) {
                // 列举失败不是「空目录」：这一支的条目读不到，必须如实告诉客户端，
                // 否则它会把「读不到」当成「空目录」继续往看不见内容的路径写入。
                return null
            }
        val cursor = MatrixCursor(columns)
        for (entry in entries) {
            queries.addChildRow(cursor, entry, columns)
        }
        // 逐条目 stat 在巨大目录里会拖慢整次列举；「保存超时」一类反馈需要一条
        // 「慢在哪一层」的证据，正常规模（毫秒级）不落日志。
        val elapsed = SystemClock.elapsedRealtime() - started
        if (elapsed >= SLOW_LISTING_MILLIS) {
            LogUtil.warn(TAG, "slow listing: ${entries.size} entries in ${elapsed}ms")
        }
        context?.contentResolver?.let { resolver ->
            // 同 queryDocument：通知 URI 必须是行内无前缀形式，广播也只发这种，
            // 客户端带树根前缀寻址时两者才是同一个 URI。parent 已过
            // requireInsideRoot，编码失败即不变量被破坏。
            val parentId =
                requireNotNull(encodeDocId(parent, rootDir)) {
                    "queryChildDocuments: cannot encode docId for parent directory"
                }
            cursor.setNotificationUri(
                resolver,
                DocumentsContract.buildChildDocumentsUri(AUTHORITY, parentId),
            )
        }
        return cursor
    }

    override fun openDocument(documentId: String, mode: String, signal: CancellationSignal?): ParcelFileDescriptor {
        // 本重写直接落地（基类对 openDocument 无实现），取消检查得自己做：
        // 客户端取消后不再等句柄，此时继续开文件等于白做 I/O。
        signal?.throwIfCanceled()
        val rootDir = queries.rootDir()
        val file = decodeDocId(documentId, rootDir)
        requireInsideRoot(file, rootDir)
        // 非普通文件（FIFO、设备节点等）打开即阻塞 Binder 线程：明确拒绝，不挂起。
        // 不存在的条目仍允许按模式创建（见下），故只在已存在时拒绝。
        if (file.exists() && !file.isFile) {
            throw FileNotFoundException("Not a regular file")
        }
        // 不要求条目已存在：目录在 queryDocument 里声明了 FLAG_DIR_SUPPORTS_CREATE，
        // 平台据此允许客户端经 openDocument 直接落盘（编辑器 SAVE、文件管理器
        // 覆盖写都走这条）。此前「只打开已存在条目」的理由是防止客户端凭空造出
        // .mkshrc 等点文件——该前提不成立：createDocument 的 sanitize 只拒空名、
        // "."、".." 与路径分隔符，并不拦点文件，客户端一次 createDocument 即可造出
        // 同样的文件。那条检查因此不增加任何安全性，只让按平台惯例用 MODE_CREATE
        // 的客户端拿到 FileNotFoundException，正是「无法修改文件」的直接成因。
        // 是否创建交由模式位决定：只读模式不含 CREATE，文件不存在时
        // ParcelFileDescriptor.open 自然抛 FileNotFoundException。
        // 平台 parseMode 只接受固定组合；规范还要求 rwa 等 CREATE 组合，且非法模式
        // 必须以 FileNotFoundException 跨 Binder 返回，故统一走本类的语义解析。
        val fileMode = parseOpenMode(mode)
        // 句柄关闭即视为外部写回：广播文档与父目录，文件选择器才能看到大小/时间变化。裸 open() 时外部编辑"看起来没反应"。
        return try {
            ParcelFileDescriptor.open(file, fileMode, closeNotifyHandler()) {
                mutations.notifyWritten(file)
            }
        } catch (error: FileNotFoundException) {
            // 平台异常消息带绝对路径；跨 Binder 前换成通用消息且不挂 cause，
            // 否则框架日志与客户端都能看到家目录的真实路径。
            throw FileNotFoundException("Document not found or not accessible")
        }
    }

    override fun openDocumentThumbnail(
        documentId: String,
        sizeHint: Point?,
        signal: CancellationSignal?,
    ): AssetFileDescriptor {
        // 仅图片行声明 FLAG_SUPPORTS_THUMBNAIL，缩略图即原文件只读句柄：
        // 平台约定「不能生成缩略图的提供者直接交整档，由选择器缩放」，故不按
        // sizeHint 另造小图；取消检查仍须自己做（本重写不走基类实现）。
        signal?.throwIfCanceled()
        val rootDir = queries.rootDir()
        val file = queries.resolveLinkEntry(documentId, rootDir)
        // 非普通文件（FIFO 等）打开即阻塞 Binder 线程：明确拒绝，不挂起。
        if (!file.isFile) throw FileNotFoundException("Not a regular file")
        val parcelFileDescriptor = try {
            ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
        } catch (error: FileNotFoundException) {
            throw FileNotFoundException("Document not found or not accessible")
        }
        return AssetFileDescriptor(parcelFileDescriptor, 0, file.length())
    }

    override fun createDocument(parentDocumentId: String, mimeType: String, displayName: String): String =
        trace("createDocument") {
            mutations.createDocument(parentDocumentId, mimeType, displayName)
        }

    override fun renameDocument(documentId: String, displayName: String): String? =
        trace("renameDocument") {
            mutations.renameDocument(documentId, displayName)
        }

    override fun copyDocument(sourceDocumentId: String, targetParentDocumentId: String): String =
        trace("copyDocument") {
            mutations.copyDocument(sourceDocumentId, targetParentDocumentId)
        }

    override fun moveDocument(
        sourceDocumentId: String,
        sourceParentDocumentId: String,
        targetParentDocumentId: String,
    ): String = trace("moveDocument") {
        mutations.moveDocument(sourceDocumentId, targetParentDocumentId, sourceParentDocumentId)
    }

    override fun deleteDocument(documentId: String) {
        trace("deleteDocument") { mutations.deleteDocument(documentId) }
    }

    /**
     * 变更入口的统一取证：每次调用的耗时与结果都进 logcat。
     *
     * 真机反馈里「保存超时」「重命名卡死」两种形态都只有客户端一侧的现象——是提供者
     * 慢、根本没被调用，还是客户端自己等待，从现有日志分不出来。落一条「进来了、多久
     * 出去、结果如何」就能把下一份反馈直接归因，不必再靠猜。
     */
    private fun <T> trace(operation: String, block: () -> T): T {
        val started = SystemClock.elapsedRealtime()
        try {
            val result = block()
            LogUtil.info(TAG, "$operation ok (${SystemClock.elapsedRealtime() - started}ms)")
            return result
        } catch (error: Exception) {
            // 只记错误类别不记堆栈：异常消息常带文件名/绝对路径，logcat 不该留这些。
            LogUtil.warn(
                TAG,
                "$operation failed (${SystemClock.elapsedRealtime() - started}ms): " +
                    error.javaClass.simpleName,
            )
            throw error
        }
    }

    override fun isChildDocument(parentDocumentId: String, documentId: String): Boolean {
        val rootDir = queries.rootDir()
        return try {
            val parent = decodeDocId(parentDocumentId, rootDir)
            val child = decodeDocId(documentId, rootDir)
            canonicalPath(child).startsWith(canonicalPath(parent) + File.separator)
        } catch (error: FileNotFoundException) {
            LogUtil.warn(TAG, "isChildDocument: docId outside root: ${error.javaClass.simpleName}")
            false
        } catch (error: IllegalArgumentException) {
            LogUtil.warn(TAG, "isChildDocument: malformed docId: ${error.javaClass.simpleName}")
            false
        }
    }

    override fun getDocumentType(documentId: String): String {
        val rootDir = queries.rootDir()
        val file = decodeDocId(documentId, rootDir)
        requireInsideRoot(file, rootDir)
        return if (file.isDirectory) Document.MIME_TYPE_DIR else queries.getMimeType(file.name)
    }

    override fun querySearchDocuments(rootId: String, query: String, projection: Array<out String>?): Cursor? {
        // 与 Termux 一致的按文件名搜索：迭代遍历、上限截断、符号链接
        // 不得跳出 home。查询词双向小写，修正 Termux 仅小写文件名的遗漏。
        // Locale.ROOT：跟随系统区域会让 I/i 等字符按区域规则折叠（土耳其语
        // I→ı），文件名搜索在切换系统语言后漏掉结果。
        val columns = projection ?: DOC_PROJECTION
        val rootDir = queries.rootDir()
        val rootPath = canonicalPath(rootDir)
        val needle = query.lowercase(Locale.ROOT)
        val pending = ArrayDeque<File>()
        // 搜索根越出根目录时回 null 游标：同 queryDocument，框架把异常吞成同样的 null。
        val searchRoot =
            try {
                decodeDocId(rootId, rootDir)
            } catch (error: FileNotFoundException) {
                return null
            }
        pending.addLast(searchRoot)
        val cursor = MatrixCursor(columns)
        var visits = 0
        var truncated = false
        while (pending.isNotEmpty() && cursor.count < MAX_SEARCH_RESULTS) {
            if (visits >= MAX_SEARCH_VISITS) {
                truncated = true
                break
            }
            visits++
            val current = pending.removeFirst()
            // 与 queryChildDocuments 一致：让位文件是保存过程性临时名，
            // 搜索里露出来会给客户端留下幽灵结果。
            if (isEditorRollbackName(current.name)) continue
            val canonical = queries.canonicalOrNull(current) ?: continue
            if (!(canonical.startsWith(rootPath + File.separator) || canonical == rootPath)) {
                continue
            }
            if (!Files
                    .isSymbolicLink(current.toPath()) && current.isDirectory
            ) {
                if (canonical != rootPath && current.name.lowercase(Locale.ROOT).contains(needle)) {
                    queries.addDocRow(cursor, current, rootDir, columns)
                }
                // 用 DirectoryStream 流式枚举并按剩余预算入队：`listFiles()` 会为
                // 单目录一次性分配完整数组，且全量入队会让「按出队计」的遍历上限
                // 挡不住单目录的百万级条目。预算覆盖已出队与待出队的总和。
                val remainingBudget = MAX_SEARCH_VISITS - visits - pending.size
                if (remainingBudget <= 0) {
                    truncated = true
                } else {
                    try {
                        Files.newDirectoryStream(current.toPath()).use { children ->
                            for (child in children) {
                                if (pending.size >= remainingBudget) {
                                    truncated = true
                                    break
                                }
                                pending.addLast(child.toFile())
                            }
                        }
                    } catch (error: IOException) {
                        // 列举失败不是「空目录」：这一支的条目搜不到，必须留证据，
                        // 否则用户只看到「文件不存在」。newDirectoryStream 抛
                        // IOException，迭代中途失败抛 DirectoryIteratorException
                        // （RuntimeException 子类），故两类都要接。
                        LogUtil.warn(
                            TAG,
                            "querySearchDocuments: cannot list a directory; subtree skipped: " +
                                error.javaClass.simpleName,
                        )
                    } catch (error: RuntimeException) {
                        LogUtil.warn(
                            TAG,
                            "querySearchDocuments: cannot list a directory; subtree skipped: " +
                                error.javaClass.simpleName,
                        )
                    }
                }
            } else if (current.name.lowercase(Locale.ROOT).contains(needle)) {
                queries.addDocRow(cursor, current, rootDir, columns)
            }
        }
        if (truncated) {
            // 静默截断会让用户以为「文件不存在」：只搜到部分目录时必须留证据。
            LogUtil.info(
                TAG,
                "querySearchDocuments: traversal hit $MAX_SEARCH_VISITS entries; results truncated",
            )
        }
        context?.contentResolver?.let { resolver ->
            cursor.setNotificationUri(
                resolver,
                DocumentsContract.buildSearchDocumentsUri(AUTHORITY, rootId, query),
            )
        }
        return cursor
    }
}
