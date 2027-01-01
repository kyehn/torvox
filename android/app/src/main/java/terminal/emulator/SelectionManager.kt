package terminal.emulator

import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import androidx.core.content.FileProvider
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import terminal.emulator.bridge.NativeBridge
import terminal.emulator.runtime.ClipboardAccess
import terminal.emulator.runtime.InputMedia
import terminal.emulator.runtime.LogUtil
import terminal.emulator.runtime.TerminalRuntime
import terminal.emulator.runtime.pasteByteChunks
import terminal.emulator.runtime.truncatePasteText
import terminal.emulator.util.CacheFiles
import terminal.emulator.util.TerminalDispatchers
import terminal.emulator.util.truncateTextKeepingTail
import java.io.File
import java.io.IOException
import java.nio.file.Files

/** 剪贴板文本上限：超出部分只取后段，避免一次性搬运超大文本。 */
internal const val CLIPBOARD_TEXT_MAX_LENGTH = 100_000

/**
 * 分享文件文本上限（字符）：超限只取后段，与复制同口径。
 * 分享走文件不走 Binder，但无上限时一次全选可写出数十 MB 缓存文件并长期占用。
 */
internal const val SHARE_TEXT_MAX_LENGTH = 1_000_000

/**
 * 选区状态机：开始/更新/结束、拖动手柄、剪贴板复制/分享/粘贴、全选。
 *
 * 从 [TerminalViewModel] 拆出：选区只依赖终端状态、运行期与剪贴板，
 * 不掺入会话、主题、引导等职责。状态经构造传入的 [MutableStateFlow] 读写，
 * 粘贴字节出口 [pasteSink] 由 Surface 侧注入批缓冲后替换。
 */
internal class SelectionManager(
    private val terminalState: MutableStateFlow<TerminalState>,
    private val runtime: TerminalRuntime,
    private val context: Context,
    private val scope: CoroutineScope,
) {
    private val clipboardAccess = ClipboardAccess(context, tag = "SelectionManager")

    /** 粘贴字节出口：默认同步写，Surface 侧注入批缓冲后走异步合并写。会话 id 随块传入，不在刷写时解析。 */
    var pasteSink: (Long, ByteArray) -> Unit = { sessionId, data -> runtime.writeToPty(sessionId, data) }

    fun startSelection(row: Int, col: Int, pasteOnly: Boolean = false) {
        val anchor = SelectionAnchor(row, col)
        // 新一次长按必须丢弃上一轮快速拖动留下的实时边界，否则首个 MOVE
        // 会以旧选区为基准算出错误端点。
        lastDragBounds = null
        // CAS：选区在主线程上被触碰，但 _state 也被 IO 协程写入；
        // 普通读-改-写可能丢失其中之一的更新。mode 在 lambda 内读取。
        terminalState.update { state ->
            state.copy(
                selection =
                SelectionState(
                    active = true,
                    dragging = true,
                    start = anchor,
                    end = anchor,
                    pasteOnly = pasteOnly,
                    menuDismissed = false,
                    sessionId = runtime.state.value.activeSessionId,
                ),
            )
        }
    }

    fun updateSelection(row: Int, col: Int) = dragSelection(row = row, col = col)

    /**
     * 快速拖动路径：不触碰 Compose 状态地计算选区边界。
     * 返回归一化后的拖动结果（含翻转后的归属柄）供直接重定位手柄；
     * 拖动未激活或仅粘贴时返回 null。
     *
     * 调用方必须依返回的 `draggingStart` 更新被拖柄归属，否则越过锚点后的
     * 连续回拖会按旧柄解释（对标 termlib applyHandleDrag 五元组语义）。
     * 调用方直接依返回的边界重定位手柄，避开 Compose _state
     * → 重组 → 回读的往返，而这正是每次 MOVE 的主要帧瓶颈。
     */
    fun dragMove(draggingStart: Boolean, row: Int, col: Int, cachedMaxRow: Int, cachedMaxCol: Int): HandleDragResult? {
        val current = terminalState.value.selection
        if (!current.active || current.pasteOnly) return null
        val flipped =
            resolveDragBounds(
                current = current,
                pending = lastDragBounds,
                draggingStart = draggingStart,
                row = row,
                col = col,
                maxRow = cachedMaxRow,
                maxCol = cachedMaxCol,
            )
        lastDragBounds = flipped
        syncDragBoundsToNativeThrottled(flipped)
        return flipped
    }

    /**
     * 以节流频率把进行中的拖动边界推送到原生渲染器，使单元格反色高亮实时跟随手柄
     * （termux updatePosition 对等），而无需在每个 MOVE 帧都付出一次 JNI 穿越与重渲染。
     * 最终的精确边界由松手时 endSelection 经 runtime.setSelection 提交。
     *
     * 下发的是选区自身的两个端点（行主序有序，见 [resolveDragBounds] 的钳位），
     * 不是行列各自取极值的包围盒角点：原生按线性语义解释端点，角点会让高亮区域
     * 在首行左侧与末行右侧同时外扩，而手柄仍停在端点上。
     */
    private fun syncDragBoundsToNativeThrottled(bounds: HandleDragResult) {
        val nowMs = SystemClock.uptimeMillis()
        if (nowMs - lastDragNativeSyncUptimeMs < DRAG_NATIVE_SYNC_INTERVAL_MS) return
        lastDragNativeSyncUptimeMs = nowMs
        runtime.setSelection(
            bounds.startRow,
            bounds.startCol,
            bounds.endRow,
            bounds.endCol,
            hasSelection = true,
        )
    }

    @Volatile private var lastDragNativeSyncUptimeMs = 0L

    /**
     * 在 endSelection 之前把最后一次 dragMove 的边界提交到 Compose 状态。
     * 必须由 finishHandleDrag 调用，使 endSelection 读到正确的边界。
     */
    fun commitDragBounds() {
        val bounds = lastDragBounds ?: return
        terminalState.update { state ->
            val currentSelection = state.selection
            if (!currentSelection.active) return@update state
            state.copy(
                selection =
                currentSelection.copy(
                    start = SelectionAnchor(bounds.startRow, bounds.startCol),
                    end = SelectionAnchor(bounds.endRow, bounds.endCol),
                ),
            )
        }
        lastDragBounds = null
    }

    private var lastDragBounds: HandleDragResult? = null

    /** 慢速路径：直接写 Compose 状态地拖动末端边界（遗留触摸路径与仪器化用例使用）。 */
    private fun dragSelection(row: Int, col: Int) {
        // 拖动路径钳位所用的绝对网格边界（见下）；只读一次——
        // 并发的 resize 最多使该边界陈旧一帧。
        val runtimeState = runtime.state.value
        val maxRow = absoluteMaxRow(runtimeState.rows)
        val maxCol = (runtimeState.cols - 1).coerceAtLeast(0)
        // CAS，活跃性检查置于 lambda 内部：选区读取与写入相对并发的
        // _state 更新是原子的。仅粘贴的选区（空单元格/空白处长按）不可变
        // ——长按期间手指的微小移动绝不能使该单格漂移。
        terminalState.update { state ->
            val current = state.selection
            if (!current.active || current.pasteOnly) {
                state
            } else {
                // 与快速路径共用同一份「当前边界」：拖动途中的边界可能尚未提交到
                // _state（快速路径刻意不写），直接拿已提交的旧端点当基准会把
                // **没被拖动**的一侧算到错误位置——快速路径与边缘滚动交替时，
                // 现象就是「另一边界异常增加」。
                val flipped =
                    resolveLongPressDragBounds(
                        current = current,
                        pending = lastDragBounds,
                        row = row,
                        col = col,
                        maxRow = maxRow,
                        maxCol = maxCol,
                    )
                // 两条路径都写同一份实时边界，下一帧无论走哪条都以它为基准。
                lastDragBounds = flipped
                state.copy(
                    selection =
                    current.copy(
                        dragging = true,
                        start = SelectionAnchor(flipped.startRow, flipped.startCol),
                        end = SelectionAnchor(flipped.endRow, flipped.endCol),
                        // 拖动期间隐藏浮动菜单；它在 ACTION_UP 时
                        // 于新位置重新出现（endSelection 恢复 menuDismissed=false）。
                        menuDismissed = true,
                    ),
                )
            }
        }
    }

    fun endSelection() {
        val current = terminalState.value.selection
        if (!current.active || current.start == null || current.end == null) return
        // 先提交「拖动结束、菜单出现」，文本交给后台提取：提取是一次同步 VT 查询，
        // 大选区可达数百毫秒，在主线程做会卡住手势收尾。
        val ended = current.copy(dragging = false, menuDismissed = false)
        terminalState.update { state ->
            if (state.selection == current) state.copy(selection = ended) else state
        }
        extractSelectionTextInBackground(ended)
        publishNormalizedSelectionBounds(current.start, current.end)
    }

    /**
     * 后台提取 [selection] 的文本，并在选区仍未被替换时写回。
     *
     * CAS 守卫：提取期间任何并发选区更新（新长按、切换会话清空、全选）都会让本次
     * 结果作废，陈旧文本绝不覆盖新选区。
     */
    private fun extractSelectionTextInBackground(selection: SelectionState) {
        scope.launch(TerminalDispatchers.inputOutput) {
            val text = extractSelectedText(selection)
            while (true) {
                val state = terminalState.value
                if (state.selection != selection) return@launch
                if (terminalState.compareAndSet(
                        state,
                        state.copy(selection = state.selection.copy(selectedText = text)),
                    )
                ) {
                    return@launch
                }
            }
        }
    }

    /**
     * 选区文本的**唯一**解析入口：菜单可用性判定与菜单动作共用它。
     *
     * 缓存为空时按需重取——原生 `selection_text` 在部分回滚/重排状态下返回空，
     * 此时动作仍必须拿到真实文本。共用同一解析是「复制按钮毫无反应」的根治点：
     * 只要某一侧独立判定，就会出现「项显示、动作却取到空串 → 静默返回」的分叉
     * （实测：长按落在有内容的格子、抽取范围却整段落在行尾空白列上，
     * 修剪后为空串，点复制后剪贴板不变、菜单照样关闭）。
     */
    fun resolvedSelectionText(): String = resolvedSelectionText(terminalState.value.selection)

    /** 同 [resolvedSelectionText]，但按发起时捕获的选区快照解析，供异步动作使用。 */
    private fun resolvedSelectionText(selection: SelectionState): String {
        if (!selection.active) return ""
        // 重新提取而不信任缓存的 selectedText：若缓存文本为空
        // （某些回滚状态下原生 selection_text 为 null），
        // 按需提取保证菜单动作总是复制当前选区。
        return selection.selectedText.ifEmpty { extractSelectedText(selection) }
    }

    /**
     * 远程查询用的选区文本：不信任缓存。
     *
     * 选区不变时终端内容也会变（新输出、滚动、重排），缓存文本可能已不是当前选区的
     * 内容；查询方要的是此刻的真实值，故总是重新从原生提取。
     */
    fun freshSelectionText(): String {
        val selection = terminalState.value.selection
        if (!selection.active) return ""
        return extractSelectedText(selection)
    }

    /** 选区边界的日志形式：空解析告警必须自带定位信息，否则等于没记。 */
    private fun selectionBoundsForLog(): String = selectionBoundsForLog(terminalState.value.selection)

    private fun selectionBoundsForLog(selection: SelectionState): String {
        val start = selection.start
        val end = selection.end
        if (start == null || end == null) return "(无界)"
        return "(start=${start.row},${start.col} end=${end.row},${end.col} pasteOnly=${selection.pasteOnly})"
    }

    fun copySelectionToClipboard() {
        val rawText = resolvedSelectionText()
        if (rawText.isEmpty()) {
            // 不再静默：空解析是用户可见的「点了没反应」，必须留痕可查。
            LogUtil.warn("SelectionManager", "复制跳过: 选区文本为空 ${selectionBoundsForLog()}")
            return
        }
        // 截断点落在代理对中间时多取一字符保住完整码点：孤立的代理项进剪贴板
        // 后会被目标应用显示成替换字符，等于在边界处凭空造出一个乱码。
        // 超过上限时只取后段（DESIGN.md「文本选择」节）：选区尾端是最新输出。
        val clipped = truncateTextKeepingTail(rawText, CLIPBOARD_TEXT_MAX_LENGTH)
        clipboardAccess.setClipboardText(clipped, label = "terminal selection")
        // 动作完成后关闭浮动菜单；保留高亮。
        terminalState.update { it.copy(selection = it.selection.copy(menuDismissed = true)) }
    }

    fun clearSelection() {
        // 同批作废未提交的拖动边界：输入法显隐、surface 销毁等路径会在拖动途中
        // 清选区，`finishHandleDrag` 不再到达。此后新建的选区若再提交一次拖动，
        // `commitDragBounds` 会把**上一段**的旧边界写进来，抽取与复制随即取到
        // 不相干的内容。
        lastDragBounds = null
        terminalState.update { it.copy(selection = SelectionState()) }
        syncSelectionToNative()
        // 强制立即重绘：否则原生侧的脏标志要等下一个 vsync 节拍，
        // 使陈旧的选区高亮在屏幕上残留长达一帧周期。
        runtime.forceRender()
    }

    private fun syncSelectionToNative() {
        val selection = terminalState.value.selection
        if (selection.active && selection.start != null && selection.end != null) {
            publishNormalizedSelectionBounds(selection.start, selection.end)
        } else {
            runtime.setSelection(0, 0, 0, 0, false)
        }
    }

    /**
     * 选区边界同步到原生：下发行主序有序的端点对（见 [selectionEndpoints]），
     * 调用方保证非空。
     */
    private fun publishNormalizedSelectionBounds(start: SelectionAnchor, end: SelectionAnchor) {
        val bounds = selectionEndpoints(start, end)
        runtime.setSelection(
            bounds.startRow,
            bounds.startCol,
            bounds.endRow,
            bounds.endCol,
            true,
        )
    }

    /**
     * 分享选区。提取（同步 JNI）与写文件都在 IO 线程：菜单点击回调在主线程，
     * 大选区提取可达数百毫秒、写文件又是整段落盘，在主线程做会卡住手势收尾。
     * 选区在发起时捕获快照：异步期间切会话/改选区不得改变本次分享内容。
     */
    fun shareSelection() {
        val selection = terminalState.value.selection
        scope.launch(TerminalDispatchers.inputOutput) {
            val rawText = resolvedSelectionText(selection)
            if (rawText.isEmpty()) {
                LogUtil.warn("SelectionManager", "分享跳过: 选区文本为空 ${selectionBoundsForLog(selection)}")
                return@launch
            }
            // 超限文本不进入 Intent extra：整段选区可达数百万字符，经 Binder 传给目标应用会超过
            // 事务上限，startActivity 直接抛 TransactionTooLargeException。改为写入私有缓存后
            // 只传受一次性授权的内容 URI（DESIGN「文本选择」节）。文件本身同样设上限，
            // 超出只取后段（与复制同口径，选区尾端是最新输出）。
            val sharedFile = if (rawText.length <= CLIPBOARD_TEXT_MAX_LENGTH) {
                null
            } else {
                writeSharedSelectionFile(truncateTextKeepingTail(rawText, SHARE_TEXT_MAX_LENGTH))
                    ?: return@launch
            }
            val send =
                Intent(Intent.ACTION_SEND).apply {
                    type = "text/plain"
                    if (sharedFile == null) {
                        putExtra(Intent.EXTRA_TEXT, rawText)
                    } else {
                        val uri =
                            FileProvider.getUriForFile(
                                context,
                                "${context.packageName}.fileprovider",
                                sharedFile,
                            )
                        putExtra(Intent.EXTRA_STREAM, uri)
                        clipData = ClipData.newUri(context.contentResolver, "selection", uri)
                        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    }
                }
            val shareIntent = Intent.createChooser(send, null)
            shareIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            try {
                context.startActivity(shareIntent)
            } catch (error: android.content.ActivityNotFoundException) {
                LogUtil.error("SelectionManager", "shareSelection: no activity for chooser", error)
                return@launch
            }
            // 动作完成后关闭浮动菜单。
            terminalState.update { it.copy(selection = it.selection.copy(menuDismissed = true)) }
        }
    }

    private fun writeSharedSelectionFile(text: String): File? {
        val dir = File(context.cacheDir, SHARE_DIR)
        try {
            Files.createDirectories(dir.toPath())
        } catch (error: IOException) {
            LogUtil.error("SelectionManager", "writeSharedSelectionFile: cannot create $SHARE_DIR", error)
            return null
        }
        // 每次分享一个新文件：固定文件名会改写在途 URI 的内容（目标应用可能还没读完）。
        return try {
            val file = Files.createTempFile(dir.toPath(), "selection-", ".txt").toFile()
            try {
                file.writeText(text, Charsets.UTF_8)
            } catch (error: IOException) {
                CacheFiles.deleteOrWarn(file, "SelectionManager")
                throw error
            }
            // 一次性授权用完即弃；保留最近几份且总字节有上限，避免目录无上限增长。
            InputMedia.pruneCacheDir(dir, SHARE_RETENTION, SHARE_CACHE_MAX_BYTES, protect = file)
            file
        } catch (error: IOException) {
            LogUtil.error("SelectionManager", "writeSharedSelectionFile: write failed", error)
            null
        }
    }

    /**
     * 当前选区可语义扩选时的目标边界（`[startRow, startCol, endRow, endCol]`）。
     *
     * 开关关闭、仅粘贴选区、无选区或落点不在语义区域时返回 null；选区已等于目标边界
     * 也返回 null，避免重复出现点击无效的「扩选」按钮。查询只读边界，不安装选区。
     */
    fun semanticExpansionBounds(): IntArray? {
        val bridge = runtime.bridge() ?: return null
        if (!bridge.osc133SemanticPrompt) return null
        val selection = terminalState.value.selection
        if (!selection.active || selection.pasteOnly) return null
        val start = selection.start ?: return null
        val end = selection.end ?: return null
        val bounds = bridge.semanticSelectionBounds(start.row, start.col) ?: return null
        if (bounds.size != SELECTION_BOUNDS_LENGTH) {
            LogUtil.warn("SelectionManager", "semanticSelectionBounds: unexpected size ${bounds.size}")
            return null
        }
        val current = selectionEndpoints(start, end)
        if (current.startRow == bounds[0] &&
            current.startCol == bounds[1] &&
            current.endRow == bounds[2] &&
            current.endCol == bounds[3]
        ) {
            return null
        }
        return bounds
    }

    /** 把当前选区扩到 [bounds] 覆盖的用户输入或命令输出区域；选区变化后重取文本。 */
    fun expandSelectionToSemanticRegion(bounds: IntArray) {
        if (bounds.size != SELECTION_BOUNDS_LENGTH) {
            LogUtil.warn("SelectionManager", "expandSelectionToSemanticRegion: unexpected size ${bounds.size}")
            return
        }
        installSelectionBounds(bounds)
    }

    fun selectAll() {
        // 上游 select_all：整个内容（回滚 + 视口）一次派生，native 侧已
        // 安装为终端选区，Kotlin 只消费回传的有序界限（不含尾部空行）。
        val bounds = runtime.bridge()?.selectAll()
        if (bounds == null || bounds.size != SELECTION_BOUNDS_LENGTH) {
            // 无内容/查询失败：按“无数据”处理，不伪造选择。显式记录：
            // 静默返回让调用方无法区分空缓冲与查询超时。
            LogUtil.warn("SelectionManager", "selectAll: no bounds (bridge/request failed), skipping")
            return
        }
        installSelectionBounds(bounds)
    }

    /** 以有序边界 [startRow, startCol, endRow, endCol] 安装选区、提取文本并同步原生。 */
    private fun installSelectionBounds(bounds: IntArray) {
        val selectionState =
            SelectionState(
                active = true,
                dragging = false,
                start = SelectionAnchor(row = bounds[0], col = bounds[1]),
                end = SelectionAnchor(row = bounds[2], col = bounds[3]),
                sessionId = runtime.state.value.activeSessionId,
            )
        // 文本随后台提取补上：与 endSelection 同一条 CAS 守卫（选区被替换即作废）。
        terminalState.update { it.copy(selection = selectionState) }
        extractSelectionTextInBackground(selectionState)
        syncSelectionToNative()
    }

    private fun extractSelectedText(selection: SelectionState): String {
        val start = selection.start ?: return ""
        val end = selection.end ?: return ""
        // 选区只属于活动会话（切走即清空）：状态尚未清掉而会话已切换时，
        // 绝不能拿新会话的终端去解析旧选区，否则返回的是不相干的文本。
        if (selection.sessionId != 0L && selection.sessionId != runtime.state.value.activeSessionId) {
            LogUtil.warn(
                "SelectionManager",
                "extractSelectedText: 选区属于会话 ${selection.sessionId}，不是活动会话；按无选区处理",
            )
            return ""
        }
        val bridge =
            if (selection.sessionId != 0L) {
                runtime.bridgeFor(selection.sessionId)
            } else {
                runtime.bridge()
            }
        if (bridge == null) {
            LogUtil.error("SelectionManager", "extractSelectedText: 无活动会话，选区文本未提取")
            return ""
        }
        // 选区行以绝对网格坐标存储（0 = 回滚顶部），与 Ghostty 格式化器的网格行一致。
        //
        // 换行感知的提取（termux TerminalBuffer.getSelectedText 语义）：
        // 软换行行拼接时不插入
        // 软换行处不插入 '\n'（解包）并去除尾部空白，
        // 且格式化器在内部把网格列映射到字符下标，使 CJK 宽字符绝不被切开
        // （等效于 TerminalRow.findStartOfColumn）。
        // 旧的逐行 scrollbackLine + '\n' 拼接无法侦测换行，且可能切开代理对。
        val bounds = selectionEndpoints(start, end)
        // 空选区返回 ""，查询失败返回 null——后者必须出声：合并成 "" 会让
        // 复制按钮无声失败，用户只看到「选中了却看不出选中」（无高亮变化）。
        val text =
            bridge.selectionText(
                bounds.startRow,
                bounds.startCol,
                bounds.endRow,
                bounds.endCol,
            )
        if (text == null) {
            LogUtil.error("SelectionManager", "extractSelectedText: 原生选区查询失败，选区文本未提取")
            return ""
        }
        return text
    }

    /**
     * 把剪贴板内容直接粘贴到 PTY（无确认对话框）。
     *
     * **必须**离开主线程：`encodePaste` 是同步 JNI，100 万字符剪贴板要整块转
     * UTF-8 并经上游 `paste::encode` 重新编码，仓库自述上界 500ms
     * （`QUERY_TIMEOUT_MS`），而它是菜单与侧键按钮的点击回调。
     *
     * 粘贴走 `pasteSink`（Surface 侧注入 `InputBatchBuffer.write`）：100 万字符
     * 剪贴板产生 250 块，主线程逐块同步写 PTY 会阻塞在会话锁 + PTY 写入上（N1-26）。
     * ViewModel 自身无批缓冲，sink 由调用方（Surface 侧）注入；它内部加锁，
     * 故从 IO 线程调用无碍。
     *
     * 返回值曾是「粘贴字符数」，三个调用点一个都没用，故去掉。
     */
    fun pasteFromClipboard() {
        // 目标会话在**发起时**定死：下面的剪贴板读取与图片缓存都在 IO 线程异步完成，
        // 期间用户切了会话，粘进的就该仍是发起时那个会话的终端。
        val sessionId = runtime.inputTargetSessionId
        scope.launch(TerminalDispatchers.inputOutput) {
            val text = clipboardAccess.clipboardText().getOrNull()
            if (text != null) {
                executePaste(text, sessionId)
                return@launch
            }
            val imageUri = clipboardAccess.clipboardImageUri()
            if (imageUri == null) {
                // 空剪贴板与读取失败都不许无声：失败已由 ClipboardAccess 记日志，
                // 这里补的是「点粘贴却什么都不发生」的空剪贴板/非文本非图片项。
                LogUtil.warn("SelectionManager", "粘贴跳过: 剪贴板无文本或图片")
                return@launch
            }
            val image =
                try {
                    InputMedia.cacheClipboardImage(context, imageUri)
                } catch (error: IOException) {
                    LogUtil.warn("SelectionManager", "剪贴板图片缓存失败: ${error.javaClass.simpleName}")
                    null
                } catch (error: SecurityException) {
                    LogUtil.warn("SelectionManager", "剪贴板图片读取被拒: ${error.javaClass.simpleName}")
                    null
                }
            if (image == null) return@launch
            executePaste(InputMedia.shellQuote(image.absolutePath), sessionId)
        }
    }

    /**
     * 拖入的 URI 转为可读路径后按 shell 参数形式输入（DESIGN「拖入文件或剪贴板图片」）。
     *
     * [onFinished] 在复制结束后（含失败）调用：调用方据此释放拖放手势的临时 URI 授权
     * （`DragAndDropPermissions`）。授权只在该手势期间有效，异步复制开始时可能已撤销，
     * 故必须在 ACTION_DROP 时请求、复制完成后再释放。
     */
    fun pasteDroppedUris(uris: List<Uri>, onFinished: () -> Unit = {}) {
        if (uris.isEmpty()) {
            onFinished()
            return
        }
        // 同粘贴：目标在发起时定死，URI 解析期间切会话不得改变落点。
        val sessionId = runtime.inputTargetSessionId
        scope.launch(TerminalDispatchers.inputOutput) {
            try {
                // 一次拖放的复制总量预算逐项扣减：单文件上限挡不住多文件叠加。
                // file:// 直用路径不复制、不占预算（见 InputMedia.resolveDroppedUri）。
                var remainingBytes = InputMedia.MAX_DROP_TOTAL_BYTES
                val paths = uris.take(InputMedia.MAX_DROPPED_ITEMS).mapNotNull { uri ->
                    try {
                        val resolved = InputMedia.resolveDroppedUri(context, uri, remainingBytes)
                        remainingBytes -= resolved.copiedBytes
                        resolved.path
                    } catch (error: IOException) {
                        LogUtil.warn("SelectionManager", "拖入路径解析失败: ${error.javaClass.simpleName}")
                        null
                    } catch (error: SecurityException) {
                        LogUtil.warn("SelectionManager", "拖入内容读取被拒: ${error.javaClass.simpleName}")
                        null
                    }
                }
                if (paths.isEmpty()) {
                    LogUtil.warn("SelectionManager", "拖放跳过: 无可用路径")
                    return@launch
                }
                executePaste(paths.joinToString(" ") { InputMedia.shellQuote(it) }, sessionId)
            } finally {
                onFinished()
            }
        }
    }

    /** 把 [text] 编码后真正写入 PTY。
     *
     * 主线程禁直接写：100 万字符剪贴板产生 250 块 JNI 同步写，
     * 阻塞在会话锁 + PTY 写入上。调用方须经 `InputBatchBuffer` 入队。
     *
     * 编码经上游 `paste::encode`（原生 `encodePaste`）：bracketed 包裹与否
     * 取自终端模式 2004 的活体状态，控制字节由上游中化，本处不解释内容。
     * 编码失败（会话已消失等）记警告后跳过：后续写入同样落空。
     */
    private fun executePaste(text: String, sessionId: Long) {
        // [sessionId] 由调用方在粘贴发起时捕获：分块入队是异步刷写，期间切会话
        // 不得让粘贴尾部写进新会话。
        val truncated = truncatePasteText(text)
        if (truncated.isEmpty()) {
            LogUtil.debug("SelectionManager", "粘贴跳过：空白或截断后无内容")
            terminalState.update { it.copy(selection = it.selection.copy(menuDismissed = true)) }
            return
        }
        val encoded =
            try {
                NativeBridge.encodePaste(sessionId, truncated.toByteArray(Charsets.UTF_8), 0)
            } catch (exception: RuntimeException) {
                LogUtil.warn("SelectionManager", "粘贴编码失败", exception)
                null
            }
        if (encoded == null || encoded.isEmpty()) {
            LogUtil.warn("SelectionManager", "粘贴跳过：编码无输出")
            terminalState.update { it.copy(selection = it.selection.copy(menuDismissed = true)) }
            return
        }
        // `pasteSink` 由 Surface 注入批缓冲（内部 `synchronized`），任意线程可调。
        for (chunk in pasteByteChunks(encoded)) {
            pasteSink(sessionId, chunk)
        }
        terminalState.update { it.copy(selection = it.selection.copy(menuDismissed = true)) }
    }

    // 视图侧回写的回滚长度缓存：选区行是绝对行（0 = 回滚顶部），
    // 钳位上界必须是绝对空间最后一行（回滚长度 + 视口行数 - 1），不得用视口行数。
    @Volatile private var cachedScrollbackLength = 0

    /** 绝对空间的最后一行：两处选区钳位的唯一来源，避免各自计算再次漂移。 */
    private fun absoluteMaxRow(rows: Int): Int = (cachedScrollbackLength + rows - 1).coerceAtLeast(0)

    /**
     * 视图侧每次刷新回滚长度后回写，使选区钳位与视图用同一口径。
     *
     * 刻意不另起一个 `StateFlow` 镜像：组合侧没有订阅者（重组期间自己发起同步 JNI
     * 查询是最长可阻塞两次查询超时（约 1s）的调用），镜像只会在每次手势查询时多发一次通知。
     */
    fun updateScrollbackLength(length: Int) {
        cachedScrollbackLength = length
    }

    /** 网格 resize 后把选区锚点钳位到绝对网格，使原生 setSelection 绝不收到越界单元格。 */
    fun clampSelectionToGrid(selection: SelectionState, rows: Int, cols: Int): SelectionState {
        val start = selection.start ?: return selection
        val end = selection.end ?: return selection
        val maxRow = absoluteMaxRow(rows)
        val maxCol = (cols - 1).coerceAtLeast(0)
        return selection.copy(
            start =
            start.copy(
                row = start.row.coerceIn(0, maxRow),
                col = start.col.coerceIn(0, maxCol),
            ),
            end =
            end.copy(
                row = end.row.coerceIn(0, maxRow),
                col = end.col.coerceIn(0, maxCol),
            ),
        )
    }

    /**
     * termux setInitialTextSelectionPosition 流程：在空白单元格/仅粘贴的选区上抓住手柄时，
     * 将其升级为普通文本选区，使随后的拖动能*扩展*范围，而不被「仅粘贴不可变」守卫吞掉。
     */
    fun beginHandleDragOnPasteOnly() {
        terminalState.update { state ->
            val current = state.selection
            if (!current.active || !current.pasteOnly) {
                state
            } else {
                state.copy(selection = current.copy(pasteOnly = false, dragging = true))
            }
        }
    }

    companion object {
        private const val SHARE_DIR = "share"
        private const val SHARE_RETENTION = 8

        // 分享缓存总字节上限：单份已限 SHARE_TEXT_MAX_LENGTH 字符，目录总量再封一层。
        private const val SHARE_CACHE_MAX_BYTES = 32L * 1024 * 1024

        // 手柄拖动期间两次原生推送之间的最小间隔：一帧（60Hz），即高亮最多落后
        // 手指一帧。更长（原先 50ms≈3 帧）在快速拖动时可被看出「不跟手」，
        // 更短不会更快——notifyRender 会立刻让渲染线程做一次整屏重绘，
        // 这个间隔正是拖动期间的渲染节奏上限。
        private const val DRAG_NATIVE_SYNC_INTERVAL_MS = 16L
    }
}
