package terminal.emulator

import android.content.Context
import android.net.Uri
import android.os.Process
import android.os.SystemClock
import android.system.OsConstants
import android.view.InputDevice
import android.view.KeyCharacterMap
import android.view.KeyEvent
import android.view.Surface
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import terminal.emulator.bridge.Bridge
import terminal.emulator.bridge.FontInfo
import terminal.emulator.bridge.NativeBridge
import terminal.emulator.input.DeadKeyState
import terminal.emulator.input.KeyModifiers
import terminal.emulator.input.ModifierState
import terminal.emulator.input.toggled
import terminal.emulator.installer.BootstrapProgress
import terminal.emulator.remote.KittyBracketedPaste
import terminal.emulator.remote.KittyCommandDispatcher
import terminal.emulator.remote.KittyForegroundProcess
import terminal.emulator.remote.KittyLaunchOutcome
import terminal.emulator.remote.KittyProtocol
import terminal.emulator.remote.KittyRemoteException
import terminal.emulator.remote.KittyRemoteHost
import terminal.emulator.remote.KittyRemoteServer
import terminal.emulator.remote.KittySession
import terminal.emulator.remote.kittyLaunchCommand
import terminal.emulator.remote.parseKittyKey
import terminal.emulator.remote.validateKittyLaunchCwd
import terminal.emulator.remote.validateKittyLaunchEnv
import terminal.emulator.runtime.LogLevel
import terminal.emulator.runtime.LogUtil
import terminal.emulator.runtime.SessionEntry
import terminal.emulator.runtime.TerminalRuntime
import terminal.emulator.settings.MacroParser
import terminal.emulator.settings.MacroStep
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.settings.SettingsWriteQueue
import terminal.emulator.settings.ShellEntry
import terminal.emulator.settings.TermuxConfiguration
import terminal.emulator.settings.TermuxPropertiesRepository
import terminal.emulator.ui.TerminalInputEncoder
import terminal.emulator.util.TerminalDispatchers
import terminal.emulator.util.deleteTreeWithoutFollowingSymlinks
import terminal.emulator.util.runCatchingCancellable
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap
import javax.inject.Inject

/**
 * 输入驱动的滚动复位决策，纯函数以便表驱动测试：
 * 含换行/回车的用户输入表明了与实时屏幕交互的意图，故视口立即贴回
 * ——不等 shell 回显（在空闲提示符上单独按回车根本不产生任何输出，
 * 这正是所反馈的现象）。
 *
 * @param hasSelectionOrDrag 选区激活或手柄拖拽会像输出驱动路径一样抑制贴底。
 */
internal fun shouldResetScrollOnInput(data: ByteArray, hasSelectionOrDrag: Boolean): Boolean = !hasSelectionOrDrag &&
    data.any { byte -> byte == '\r'.code.toByte() || byte == '\n'.code.toByte() }

// ═══════════════════════════════════════════════════════════════════════════
// 一、字段与构造函数
// ═══════════════════════════════════════════════════════════════════════════

@HiltViewModel
class TerminalViewModel
@Inject
constructor(
    @ApplicationContext private val context: Context,
    private val settingsRepository: SettingsRepository,
    private val termuxProperties: TermuxPropertiesRepository,
    /**
     * 设置变更的串行队列：一次变更（落盘 + 下发）按用户的操作顺序执行。
     *
     * 队列由单例持有，作用域与应用同寿：ViewModel 被销毁时待写的设置变更仍能落盘。
     */
    private val settingsWriteQueue: SettingsWriteQueue,
    val runtime: TerminalRuntime,
    /**
     * 应用内瞬时提示的投递通道：终端页与设置页各自订阅并以 Snackbar 呈现。
     *
     * 通道是进程内单例，故两条界面与三条业务路径（字体应用、清除数据、桌面通知）共用
     * 同一条通道；通道本身无窗口，不受平台的提示窗口独占与按包限额约束。
     */
    internal val transientMessages: TransientMessageChannel,
) : ViewModel() {
    /**
     * `~/.termux/termux.properties` 的最新解析结果。
     *
     * 视图只读这里，不自己读文件：该文件是外部输入，读取时机由运行期裁定——进程启动
     * 时读一次，之后的外部改写等下次启动才生效（见 `TermuxPropertiesRepository.loadOnce`）。
     * 视图多处各自读会出现「键栏用新布局、边距还是旧的」。
     */
    val termuxConfiguration: StateFlow<TermuxConfiguration> = termuxProperties.configuration

    /**
     * 终端页是否在前台。
     *
     * `termux.properties` 的音量键 / Ctrl+Space / back-key 改写挂在 Activity 的分发上，
     * 设置页遮住终端时必须停用；否则在输入框里按音量键或 Ctrl+Space 也会写进终端。
     */
    @Volatile
    var terminalScreenActive: Boolean = false
        private set

    fun setTerminalScreenActive(active: Boolean) {
        terminalScreenActive = active
    }

    /**
     * 宏键的文本来源：虚拟键盘的字符表。
     *
     * 与实体键盘同源（平台自己的布局表），故「Shift+f → F」「AltGr → 组合字符」
     * 这些细节不必在应用侧另写一份。
     */
    private val macroCharacterMap by lazy { KeyCharacterMap.load(KeyCharacterMap.VIRTUAL_KEYBOARD) }

    private val _state = MutableStateFlow(TerminalState())
    val state: StateFlow<TerminalState> = _state.asStateFlow()

    private val selectionManager =
        SelectionManager(
            terminalState = _state,
            runtime = runtime,
            context = context,
            scope = viewModelScope,
        )

    /** 视图侧每次刷新回滚长度后回写（实现在 SelectionManager）。 */
    internal fun updateScrollbackLength(length: Int) = selectionManager.updateScrollbackLength(length)

    // SCROLL 按钮锁最后同步到的会话 id：只在活动会话换人时才需要重新同步（见
    // runtime.state 收集器）。同会话内的普通状态更新不必重复推。
    private var lastScrollLockSyncedSessionId = 0L

    // 从运行期见到的最近网格尺寸；缩小时会钳位活跃选区（见 runtime.state 收集器）。
    @Volatile private var lastGridRows = 0

    @Volatile private var lastGridCols = 0

    // 视图侧回写的回滚长度缓存：选区行是绝对行（0 = 回滚顶部），
    // 钳位上界必须是绝对空间最后一行（回滚长度 + 视口行数 - 1），不得用视口行数。
    private val fontManager =
        FontManager(
            runtime = runtime,
            settingsRepository = settingsRepository,
            context = context,
            scope = viewModelScope,
            messages = transientMessages,
            writeQueue = settingsWriteQueue,
        )

    private val themeManager =
        ThemeManager(
            settingsRepository = settingsRepository,
            runtime = runtime,
            writeQueue = settingsWriteQueue,
        )

    // ── 引导转发（实现在 BootstrapManager） ──

    private val bootstrapManager =
        BootstrapManager(
            settingsRepository = settingsRepository,
            context = context,
            scope = viewModelScope,
        )

    /** 引导安装是否在进行中。 */
    val bootstrapRunning: StateFlow<Boolean> = bootstrapManager.bootstrapRunning

    /** 最近一次引导安装的结果文案。 */
    val bootstrapResult: StateFlow<String?> = bootstrapManager.bootstrapResult

    /** 最近一次引导安装的进度。 */
    val bootstrapProgress: StateFlow<BootstrapProgress?> = bootstrapManager.bootstrapProgress

    fun setBootstrapUrl(url: String) = bootstrapManager.setBootstrapUrl(url)

    fun runBootstrap() = bootstrapManager.runBootstrap()

    fun installOffline(uri: Uri) = bootstrapManager.installOffline(uri)

    // ── 字体转发（实现在 FontManager） ──

    fun setFontSize(size: Float) = fontManager.setFontSize(size)

    /** 拖动预览（不写设置、不重排网格）——见 FontManager。 */
    fun setFontSizeInPlacePreview(size: Float) = fontManager.setFontSizeInPlacePreview(size)

    fun setFontFamily(family: String) = fontManager.setFontFamily(family)

    /** 字体列表 UI 实际显示时枚举并发布列表，平时不触发。 */
    fun refreshFontList() = fontManager.refreshFontList()

    // ── 选区转发（实现在 SelectionManager） ──

    fun startSelection(row: Int, col: Int, pasteOnly: Boolean = false) =
        selectionManager.startSelection(row, col, pasteOnly)

    fun updateSelection(row: Int, col: Int) = selectionManager.updateSelection(row, col)

    fun endSelection() = selectionManager.endSelection()

    /** 快速拖动路径：计算选区边界而不写 Compose 状态；见 [SelectionManager.dragMove]。 */
    fun dragMove(draggingStart: Boolean, row: Int, col: Int, cachedMaxRow: Int, cachedMaxCol: Int): HandleDragResult? =
        selectionManager.dragMove(draggingStart, row, col, cachedMaxRow, cachedMaxCol)

    /** 把最后一次快速路径的拖动边界提交到 Compose 状态；见 [SelectionManager.commitDragBounds]。 */
    fun commitDragBounds() = selectionManager.commitDragBounds()

    /**
     * termux setInitialTextSelectionPosition 流程：在空白单元格/仅粘贴的选区上抓住手柄时，
     * 将其升级为普通文本选区，使随后的拖动能*扩展*范围，
     * 而不被「仅粘贴不可变」守卫吞掉。
     * 该守卫仍保护长按的微小移动窗口——转换仅在刻意锁定手柄时发生。
     */
    fun beginHandleDragOnPasteOnly() = selectionManager.beginHandleDragOnPasteOnly()

    fun copySelectionToClipboard() = selectionManager.copySelectionToClipboard()

    /**
     * 菜单可用性判定用的选区文本：与 [copySelectionToClipboard]/[shareSelection]
     * 共用同一解析（[SelectionManager.resolvedSelectionText]），
     * 故「复制/分享项显示」与「动作取得到文本」不可能分叉。
     */
    fun selectionTextForAction(): String = selectionManager.resolvedSelectionText()

    /** 当前选区的语义扩选目标边界；开关关闭或不可扩选时 null。 */
    fun semanticExpansionBounds(): IntArray? = selectionManager.semanticExpansionBounds()

    /** 将当前选区扩到给定语义区段。 */
    fun expandSelectionToSemanticRegion(bounds: IntArray) = selectionManager.expandSelectionToSemanticRegion(bounds)

    fun clearSelection() = selectionManager.clearSelection()

    fun shareSelection() = selectionManager.shareSelection()

    fun selectAll() = selectionManager.selectAll()

    fun pasteFromClipboard() = selectionManager.pasteFromClipboard()

    /** 拖入的文件或图片转成输入路径写入终端。 */
    fun pasteDroppedUris(uris: List<Uri>, onFinished: () -> Unit = {}) =
        selectionManager.pasteDroppedUris(uris, onFinished)

    /**
     * 共用的输入驱动滚动处理：任何用户输入都清除 SCROLL 锁；
     * 提交性输入（CR/LF 或硬件回车）还会把视口立即贴到实时屏幕，不等 PTY 输出。
     * 抽出此方法使输入法 [writeToPty] 路径与硬件 [terminal.emulator.ui.TerminalSurface.onKeyDown] 路径共用一个贴底点
     * ——硬件回车经 bridge.processKeyEvent 绕过 [writeToPty]，
     * 正是「输入新命令 + 回车不滚动」这一反馈的根因。
     */
    internal fun onUserInputForScrollSnap(isCommit: Boolean) {
        if (_state.value.scrollActive) {
            _state.update { it.copy(scrollActive = false) }
            runtime.setScrollActive(false)
        }
        if (!isCommit) return
        val selection = _state.value.selection
        if (selection.active || selection.dragging) return
        runtime.setScrollOffset(0)
        _state.update { it.copy(scrollEpoch = it.scrollEpoch + 1) }
    }

    fun writeToPty(sessionId: Long, data: ByteArray) {
        noteUserInput(data)
        // 写失败的原因（会话不存在/正在关闭，或存活但无 bridge）已由 runtime 记全，
        // 此处不再重复一条泛化错误。
        runtime.writeToPty(sessionId, data)
    }

    /**
     * UI 线程的字节出口：经 Surface 安装的批缓冲异步写 PTY。
     *
     * 主线程直写 [writeToPty] 会在子进程暂不读 stdin 时阻塞（原生排空上限 5s，
     * 足以触发 ANR）——输入法、硬件键与粘贴都已走批缓冲，修饰键栏的文本提交与
     * 宏文本也 MUST 走同一条出口。批缓冲同时保证与已缓冲击键的先后顺序：先排空
     * 驻留字节再写本批，后写不会越过先写。
     *
     * Surface 尚未附着时 [pasteSink] 是该视图模型的默认直写实现（没有可显示的
     * 终端），行为与直写一致。
     */
    fun writeToPtyQueued(sessionId: Long, data: ByteArray) {
        noteUserInput(data)
        pasteSink(sessionId, data)
    }

    /** 输入引起的滚动吸附判定：两条写出口共用，避免一条路径忘了吸底。 */
    private fun noteUserInput(data: ByteArray) {
        val isCommit =
            shouldResetScrollOnInput(data, _state.value.selection.let { it.active || it.dragging })
        // hasSelectionOrDrag 在 onUserInputForScrollSnap 内部也会检查；
        // 此处透传，使共用的辅助函数拥有最终守卫权。
        onUserInputForScrollSnap(isCommit)
    }

    /** 把字节直接送入 VT 解析器（供转义序列测试使用）。 */
    fun feedTerminal(data: ByteArray) {
        runtime.feedTerminal(data)
    }

    fun cycleCtrlState() {
        _state.update { it.copy(ctrlState = it.ctrlState.toggled()) }
    }

    fun cycleAltState() {
        _state.update { it.copy(altState = it.altState.toggled()) }
    }

    fun lockCtrlState() {
        _state.update { it.copy(ctrlState = ModifierState.Locked) }
    }

    fun lockAltState() {
        _state.update { it.copy(altState = ModifierState.Locked) }
    }

    /** Ctrl 的当前粘滞态，供按住类输入（音量键虚拟 Ctrl）判断是否需要回退自己置的位。 */
    val ctrlModifierState: ModifierState
        get() = _state.value.ctrlState

    /**
     * 直接设定 Ctrl 粘滞态。
     *
     * 与 [cycleCtrlState]/[lockCtrlState] 分开是为让调用方表达「我要它处于这个状态」而不是
     * 「把它推到下一个状态」：音量键按下/抬起是一对事件，用 `cycle` 表达会在中途被用户的
     * 手动切换打乱——抬起时再 cycle 一次就把用户刚点亮的 Ctrl 关掉了。
     */
    fun setCtrlModifier(state: ModifierState) {
        if (_state.value.ctrlState == state) return
        _state.update { it.copy(ctrlState = state) }
    }

    fun consumeOneShotModifiers() {
        val currentState = _state.value
        var newCtrl = currentState.ctrlState
        var newAlt = currentState.altState
        if (newCtrl == ModifierState.Once) newCtrl = ModifierState.Off
        if (newAlt == ModifierState.Once) newAlt = ModifierState.Off
        // `Held`（音量键按住）由抬起事件回收，此处不消费。
        if (newCtrl != currentState.ctrlState || newAlt != currentState.altState) {
            _state.update { current -> current.copy(ctrlState = newCtrl, altState = newAlt) }
        }
    }

    /** 粘贴字节出口（实现在 SelectionManager）。 */
    var pasteSink: (Long, ByteArray) -> Unit
        get() = selectionManager.pasteSink
        set(value) {
            selectionManager.pasteSink = value
        }

    companion object {
        private const val TIMEOUT_MILLIS = 5_000L

        /**
         * 会话总数上限。
         *
         * 每个会话占一条 PTY、一个 VT 线程与回滚缓冲；远程控制（`launch` 循环）与
         * 反复的外部 Intent 都能无限新建，直到进程被 OOM 杀死。上限是安全阀，
         * 不是精确配额（检查与创建之间存在竞态）。
         */
        internal const val MAX_SESSIONS = 64
    }

    /**
     * 当前可用的 Surface。
     *
     * 赋值即「Surface 已交付」的唯一时刻，故 setter 在此补建挂起的 Failsafe 会话
     * （见 [createPendingFailsafeSession]）：快捷方式以标准 launchMode 新建 Activity
     * 实例时，新实例的 Surface 要等布局之后才交付；应用从后台被拉起时同样如此。
     * 只在非空时补建——销毁路径把 Surface 置空不代表「有新的可用窗口」。
     */
    @Volatile
    var currentSurface: Surface? = null
        set(value) {
            field = value
            if (value != null) {
                createPendingFailsafeSession()
            }
        }

    @Volatile var surfaceWidth: Int = 0

    @Volatile var surfaceHeight: Int = 0

    /**
     * 待建的 Failsafe 会话：外部 Intent 到达时应用已在运行，但建会话所需的 Surface
     * 尚未交付。
     *
     * 挂起而非丢弃：用户点了快捷方式必须有反应；也不得提前建（无 Surface 建不出
     * 会话）。若既不建也不记下，请求要么落空，要么滞留到用户下一次任意新建会话
     * 才生效——把一个无关的普通会话变成应急会话。
     */
    @Volatile private var pendingFailsafeSession = false

    /**
     * 待执行的会话切换请求（来自桌面通知点击）；0 表示无请求。
     *
     * 通知点击常把应用从后台拉起，那时 Surface 尚未交付——直接切换会因「surface null
     * or invalid」失败，用户点了通知却什么都没发生。故记下请求，待 Surface 就绪
     * 后再执行。
     */
    @Volatile private var pendingSessionSwitchId: Long = 0L

    /**
     * 切到指定会话；Surface 未就绪时记下请求，待 [startRuntime] 拿到可用 Surface
     * 后执行。
     *
     * @param freshIntent 本次 Intent 是否为新投递。Activity 重建会再次走 `onCreate`
     *   并带上同一个启动 Intent；据此再切一次会话，用户在重建前手动切走的会话会被
     *   拽回去。与 Failsafe Intent 同一纪律：重建时的重复投递不重放状态改写。
     */
    fun requestSessionSwitch(sessionId: Long, freshIntent: Boolean) {
        if (!freshIntent) {
            LogUtil.info(
                "TerminalViewModel",
                "requestSessionSwitch: stale launch intent, ignored (id=$sessionId)",
            )
            return
        }
        if (currentSurface?.isValid != true || surfaceWidth <= 0 || surfaceHeight <= 0) {
            pendingSessionSwitchId = sessionId
            LogUtil.info(
                "TerminalViewModel",
                "requestSessionSwitch: surface not ready; pending id=$sessionId",
            )
            return
        }
        pendingSessionSwitchId = 0L
        switchSession(sessionId)
    }

    /**
     * 外部 Failsafe Intent（应用快捷方式 / 第三方启动器）到达。
     *
     * 应用未启动时首个会话由 [startRuntime] → `runtime.start()` 建出，它读到 failsafe
     * 标记后即以 `/system/bin/sh` 启动；应用已启动时 `start()` 会因「已有会话」早退，
     * 故必须显式建一个新会话——否则快捷方式点了毫无反应，而标记滞留到用户下一次
     * 任意新建会话时才生效（把无关的普通会话变成应急会话）。
     *
     * @param freshIntent 本次 Intent 是新投递的。Activity 重建会再次走 `onCreate`
     *   并带上同一个启动 Intent；若据此再建会话，每次配置变更（密度、语言）都会
     *   多出一个应急会话。重建时运行期已有会话，故按 [decideFailsafeIntent] 忽略。
     */
    fun requestFailsafeSession(freshIntent: Boolean) {
        val hasSession = runtime.state.value.sessionIds.isNotEmpty()
        when (decideFailsafeIntent(hasSession = hasSession, freshIntent = freshIntent)) {
            FailsafeIntentAction.IGNORE -> {
                LogUtil.debug(
                    "TerminalViewModel",
                    "requestFailsafeSession: stale launch intent, ignored",
                )
            }

            FailsafeIntentAction.MARK_ONLY -> {
                // 冷启动：首个会话尚未建出，runtime.start() 会读到标记。
                runtime.requestFailsafeSession()
            }

            FailsafeIntentAction.MARK_AND_CREATE -> {
                runtime.requestFailsafeSession()
                pendingFailsafeSession = true
                createPendingFailsafeSession()
            }
        }
    }

    /**
     * Surface 就绪后补建挂起的 Failsafe 会话（见 [requestFailsafeSession]）。
     *
     * Surface 尚未交付时保持挂起：请求不得丢（用户点了快捷方式必须有反应），
     * 也不得提前建（无 Surface 建不出会话）。
     */
    private fun createPendingFailsafeSession() {
        if (!pendingFailsafeSession) return
        if (currentSurface?.isValid != true || surfaceWidth <= 0 || surfaceHeight <= 0) {
            LogUtil.info(
                "TerminalViewModel",
                "createPendingFailsafeSession: surface not ready; pending",
            )
            return
        }
        pendingFailsafeSession = false
        createSession()
    }

    fun startRuntime(surface: Surface?, width: Int, height: Int) {
        // 尺寸先于 Surface：currentSurface 的 setter 会补建挂起的 Failsafe 会话，
        // 而建会话需要尺寸就绪（见 [createPendingFailsafeSession]）。
        surfaceWidth = width
        surfaceHeight = height
        currentSurface = surface
        viewModelScope.launch(TerminalDispatchers.inputOutput) {
            runtime.start(surface, width, height)
            // 通知点击带来的切换请求：此时 Surface 已就绪、启动已完成。
            val pending = pendingSessionSwitchId
            if (pending != 0L) {
                pendingSessionSwitchId = 0L
                switchSession(pending)
            }
        }
    }

    /**
     * 设置读取的作用域：IO 线程。
     *
     * 设置读取 MUST NOT 由主线程发起。DataStore 的首次读取会在**调用方**协程里跨挂起
     * 持有它内部的初始化锁：读在 IO 上做完，锁却要等调用方在自己的调度器上恢复才释放。
     * 调用方是主线程时，主线程一旦被占用（启动期、Robolectric 的 `runBlocking`、ANR），
     * 这把锁就迟迟不释放，其它线程的设置读取随之卡住——设置写入队列里的首次启动字号
     * 正是这样一个读者，整个写入队列会因此停摆，用户看到的是「设置没保存」。
     *
     * 作用域的 Job 仍取自 [viewModelScope]：设置读取随 ViewModel 一起结束，不额外
     * 延长生命周期；换掉的只是调度器。
     */
    private val settingsScope: CoroutineScope =
        CoroutineScope(viewModelScope.coroutineContext + TerminalDispatchers.inputOutput)

    /**
     * 全部持久化设置的单一合并快照。UI 订阅这一条 StateFlow；
     * 按字段访问形如 `settings.fontSize`。
     *
     * 上游读取走 [settingsScope]（IO 线程），订阅仍在主线程：StateFlow 的值可从任意
     * 线程写入，Compose 侧照旧在主线程消费。
     */
    val settings: StateFlow<SettingsRepository.SettingsState> =
        settingsRepository.settings.stateIn(
            settingsScope,
            SharingStarted.WhileSubscribed(TIMEOUT_MILLIS),
            // 与按设备自适应的默认值一致，使流建立前的快照
            // 不会闪现固定的 10sp 兜底值；缺省值只从 Repository 取，不在此重算。
            SettingsRepository.SettingsState(
                fontSize = settingsRepository.defaultFontSize,
                // 主题名留空：它们的缺省值来自原生主题目录（JNI），首帧只是占位，
                // 真值随流到达。不为此在 ViewModel 构造期强行加载原生库。
                themeName = "",
                dayThemeName = "",
                nightThemeName = "",
            ),
        )

    /** 系统可用字体族（枚举由 FontManager 负责）。 */
    val availableFonts: StateFlow<List<String>> = fontManager.availableFonts

    /** 原生当前默认字体族名（由 FontManager 发布）。 */
    val defaultFontName: StateFlow<String> = fontManager.defaultFontName

    /** 原生字体信息；null 表示原生尚未上报（由 FontManager 发布）。 */
    val fontInfo: StateFlow<FontInfo?> = fontManager.fontInfo

    /**
     * 本进程强制日志等级：仅宏基准经启动 extra 设置，不写回持久化设置。
     *
     * 宏基准读原生的呈现汇总（debug 级）与首输出标记（info 级）来量化滚动；
     * release 构建的设置页不提供 debug 档位（等级上限是 info）。测试入口
     * 必须能把等级提到 debug，同时不能污染用户设置。
     */
    @Volatile private var forcedLogLevel: LogLevel? = null

    init {
        // 日志等级：设置流到达即生效（Kotlin 与原生两边同时改）。
        // 首次启动也走这条路径：缺省等级由 `LogLevel.DEFAULT` 给出，
        // 原生侧的等级初值与之对应（见 `native/src/android/mod.rs` 的
        // `level_filter`：同一组 Android 优先级）。
        // 收集跑在 IO 线程（见 [settingsScope]）：设置读取不得由主线程发起，
        // 而应用等级只动 JVM 与原生日志器，不碰界面状态。
        settingsScope.launch {
            settingsRepository.logLevel.collect { ordinal ->
                applyLogLevel(forcedLogLevel ?: LogLevel.fromOrdinal(ordinal))
            }
        }
        // 首次启动：固定一个按设备自适应的默认字号，使网格在用户触碰字号滑块前即可读。
        // 进写入队列：设置存储的写入 MUST 串行（见 [clearAppData] 的同一条理由）。
        settingsWriteQueue.submit {
            // 屏幕宽与字号上界同源（runtime.screenWidthDp → resources.configuration）：
            // 自建 widthPixels/density 换算是窗口物理宽，与上界用的 configuration
            // 在系统字体缩放/多窗口下不同值，自适应默认字号会按另一个宽度推导。
            settingsRepository.applyFirstLaunchDefaultFontSize(runtime.screenWidthDp)
        }
        // 强调色随主题变化实时发布：选区手柄的着色取自这份状态，
        // 若只在会话创建/切换时顺带抄一次，改主题后手柄会一直持旧主题的颜色。
        viewModelScope.launch {
            runtime.accentColor.collect { accent ->
                _state.update { current -> current.copy(selectionAccent = accent) }
            }
        }
        viewModelScope.launch {
            runtime.state.collect { runtimeState ->
                // 网格 resize 可能把尺寸缩到当前选区边界之下；
                // 把 start/end 钳位到新网格，使原生 setSelection 绝不看到越界单元格。
                if (runtimeState.rows != lastGridRows || runtimeState.cols != lastGridCols) {
                    lastGridRows = runtimeState.rows
                    lastGridCols = runtimeState.cols
                    _state.update { current ->
                        current.copy(
                            selection =
                            selectionManager.clampSelectionToGrid(
                                current.selection,
                                runtimeState.rows,
                                runtimeState.cols,
                            ),
                        )
                    }
                }
                // 运行期按升序发布（契约见 `RuntimeState.sessionIds`）：合并时保留已取回的
                // 标题/目录，排序只在 mergeSessions 一处发生——「谁负责排序」只有一个答案。
                val sortedIds = runtimeState.sessionIds
                val active = runtimeState.activeSessionId
                // SCROLL 按钮锁是 Compose 状态，每个 SessionEntry 各存一份镜像。
                // 活动会话一换就把它对齐：新建会话的条目以 scrollActive=false 起步，
                // 而前一个会话关闭后接替上来的条目带着**它自己**的锁——任一方向不
                // 同步，按钮都会显示锁定而渲染线程并不抑制新输出引起的滚动复位。
                // 放在这里而不是各切换入口：三处入口（switchSession / createSession /
                // 接替）共用这一条，少一份就漏一处。
                if (active != 0L && active != lastScrollLockSyncedSessionId) {
                    lastScrollLockSyncedSessionId = active
                    runtime.setScrollActive(_state.value.scrollActive)
                }
                if (active != 0L) {
                    val displayIndex = sortedIds.indexOf(active) + 1
                    val title =
                        runtimeState.title.ifEmpty { context.getString(R.string.session_number, displayIndex) }
                    // 用 _state.update（CAS）而非读-改-写：
                    // IO 调度器上的 createSession/switchSession 也会更新 _state，
                    // 此处非原子的写入会覆盖它们刚提交的会话列表。合并也必须在
                    // CAS 内用 current.sessions：在外面读旧列表会把并发回填的标题/目录
                    // 连同新会话条目一起覆盖。
                    _state.update { current ->
                        current.copy(
                            isRunning = runtimeState.isRunning,
                            title = title,
                            sessions = mergeSessions(current.sessions, sortedIds),
                            activeSessionId = active,
                        )
                    }
                    // 用本轮的快照，不再二次读 runtime.state：两读之间会话可能已全部关闭，
                    // 那会让已发布的空列表又去应用一次字体。
                    if (sortedIds.isNotEmpty()) {
                        // 会话启动只应用已存字体（bridge 按会话持有）；列表枚举是
                        // 字体列表 UI 的事，不在此触发。
                        fontManager.applyStoredFontSettings()
                        // 字体查询是同步 JNI，不得在 Main.immediate 收集器上执行。
                        viewModelScope.launch(TerminalDispatchers.inputOutput) {
                            fontManager.publishFontState(runtime.bridge())
                        }
                    }
                } else {
                    _state.update { current ->
                        current.copy(
                            sessions = mergeSessions(current.sessions, sortedIds),
                            activeSessionId = active,
                        )
                    }
                }
                refreshSessionMetas()
            }
        }
        // kitty Remote Control 的收集在 kittySocketName/kittyHost 初始化之后启动（见文件后部的 init 块）。
    }

    /**
     * 清空设置内容，删除与用户数据（files 目录下的 home/usr）无关的设置与缓存数据，
     * 并重建 DataStore 的 prefs 目录，使下一次设置写入不会失败。
     *
     * 整条清除进 [settingsWriteQueue]：清除 MUST 与其它设置变更串行。清除前提交的
     * 写入若落在清除之后，DataStore 的内存态会把清除前的值重新写回新文件——「已清除」
     * 的提示遂成假话，用户刚清掉的设置又回来了。队列的顺序在**调用点**确定，故清除
     * 排在它之前的全部变更之后、它之后的全部变更之前。
     *
     * 成功提示经 [transientMessages] 投递（与 `setFontFamily` 同款）：通道线程安全，
     * 界面层在主线程订阅并呈现，不要求调用方切线程。
     * 有条目删不掉时记错误日志且**不**提示成功——抛异常会经协程默认处理器杀掉整个
     * 进程，而无条件提示又会让用户被告知「已清除」而 `settings.preferences_pb` 原封不动。
     */
    fun clearAppData() {
        // 清除的边界在动作发生的那一刻划下：此后编辑的引导 URL 必须落盘，此前编辑的
        // 必须作废。边界若等清除任务开始执行时才划，队列里等着的清除与防抖窗口里的
        // 待写值谁都可能落在边界之后——用户在清除之后编辑的 URL 会随清除一起消失。
        settingsRepository.invalidatePendingBootstrapUrlEdits()
        settingsWriteQueue.submit { clearAppDataNow() }
    }

    /** 清除的实际执行体；由 [clearAppData] 排进写入队列。 */
    private suspend fun clearAppDataNow() {
        // 先经 DataStore 清空内容：它缓存着已读入的状态，只删文件的话
        // 内存态仍是旧值，下一次写入还会把旧值整份写回。
        // 清空失败按未清除记账：照旧提示「已清除」就是把假话当事实。
        val settingsReset =
            runCatchingCancellable { settingsRepository.clearAllSettings() }
                .onFailure { LogUtil.error("TerminalViewModel", "clear app data failed to reset settings", it) }
                .isSuccess
        // 进程级 DataStore 单例仍在运行：删后必须重建，
        // 否则下一次设置写入失败。
        val watchedDirs = listOf("prefs")
        val undeletedWatchedDirs =
            watchedDirs.filterNot { deletedOrAbsent(context.getDir(it, Context.MODE_PRIVATE)) }
        // listFiles() 返回 null 是 I/O 失败而非「目录为空」：按未清除记账。
        val cacheEntries = context.cacheDir.listFiles()
        val undeletedCacheEntries =
            cacheEntries?.filterNot { deletedOrAbsent(it) }?.map { it.name }
                ?: listOf("${context.cacheDir.name}(不可枚举)")
        val survivors =
            undeletedWatchedDirs + undeletedCacheEntries +
                if (settingsReset) emptyList() else listOf("settings")
        // 重建必须无条件执行：删除与重建必须成对——目录一旦消失，进程级
        // DataStore 单例将因父目录缺失而写不进去，此后所有设置写入全失败，
        // 比不清除更糟。
        watchedDirs.forEach { context.getDir(it, Context.MODE_PRIVATE) }
        if (survivors.isNotEmpty()) {
            LogUtil.error("TerminalViewModel", "clear app data incomplete, undeleted or unreadable: $survivors")
            return
        }
        // 设置已回默认，必须重新下发给原生：否则主题、字号与字族仍停在清除前，
        // 界面与设置分家。
        runCatchingCancellable { runtime.applySettings() }
            .onFailure { LogUtil.error("TerminalViewModel", "clear app data failed to reapply settings", it) }
        transientMessages.send(context.getString(R.string.clear_app_data_done))
    }

    /**
     * 条目已删掉或本就不存在返回 true；删不掉返回 false。
     *
     * 删除 MUST 不跟随符号链接：`File.deleteRecursively()` 判目录用的是跟随语义的
     * `isDirectory()`，指向目录的链接会让遍历走进**链接目标**并删掉目标里的内容——
     * 清缓存清到了链接之外的数据，而删除本身还「成功」。本仓三条删除路径（这里、
     * 文档提供者的删除、引导安装的清理）共用同一份实现（`util/FileDeletion.kt`）。
     *
     * 「本就不存在」由删除器自己判定（删不掉时再探一次），不经 `File.exists()`：
     * 后者遇 IO 错误即返回 false，于是探测失败会被当成「已经不在了」——删不掉的条目
     * 被计成已清除，「已清除」的提示遂成假话。
     */
    private fun deletedOrAbsent(file: File): Boolean = try {
        deleteTreeWithoutFollowingSymlinks(file)
        true
    } catch (exception: FileNotFoundException) {
        LogUtil.error("TerminalViewModel", "clear app data: failed to delete ${file.name}: ${exception.message}")
        false
    }

    // ══════════════════════════════════════════════════════════════════════
    // 二、会话编排与设置 setter
    // ══════════════════════════════════════════════════════════════════════

    /** 非强制会话元数据刷新节流窗口；抽屉打开、关闭会话的强制刷新不受此限。 */
    private var lastMetaRefreshMs: Long = 0L

    /**
     * 按 id 升序合并会话列表：已有条目连同标题一起保留。
     *
     * 运行期收集器与 [createSession] 做的是同一件事。两处各写一份时，任一处漏掉
     * `previousById` 就会把其余会话当成新条目、清掉抽屉里已取回的标题；
     * 排序也只在这里发生，避免「谁负责排序」有两处答案。
     */
    private fun mergeSessions(previous: List<SessionInfo>, ids: List<Long>): List<SessionInfo> {
        val previousById = previous.associateBy { it.sessionId }
        return ids.distinct().sorted().map { previousById[it] ?: SessionInfo(sessionId = it) }
    }

    /**
     * 会话序号：无终端标题时显示的「会话 N」中的 N。
     *
     * 按运行期发布的会话 id 列表换算（契约见
     * [terminal.emulator.runtime.RuntimeState.sessionIds]）。界面层的
     * 会话列表由运行期状态流在主线程合并，而新建/切换在 IO 线程直接改状态：运行期刚
     * 发布的会话表此刻可能还没被合并进界面层列表——按它换算会得到偏小的序号，目标
     * 不在列表里时甚至是 0（不存在的「会话 0」）。
     *
     * @param sessionIds 运行期会话 id 列表（升序）
     * @param sessionId 目标会话 id
     * @param fallback 目标不在运行期列表时的兜底序号
     */
    private fun sessionNumber(sessionIds: List<Long>, sessionId: Long, fallback: Int): Int {
        val position = sessionIds.indexOf(sessionId)
        return if (position >= 0) position + 1 else fallback.coerceAtLeast(1)
    }

    /**
     * 回填抽屉列表的终端标题（序号由列表按位置从 1 递增渲染）。 JNI 查询在 IO 线程执行；
     * 写入时校验集合未变，避免覆盖更新的列表。
     */
    fun refreshSessionMetas(force: Boolean = false) {
        if (!force && SystemClock.uptimeMillis() - lastMetaRefreshMs < SESSION_META_REFRESH_THROTTLE_MS) return
        val sessionIds = _state.value.sessions.map { it.sessionId }.sorted()
        if (sessionIds.isEmpty()) return
        // 消费节流窗口须在空表早退之后：空列表本无事可做，占掉窗口会让紧跟着的
        // 首个真实会话错过一次标题回填。
        lastMetaRefreshMs = SystemClock.uptimeMillis()
        viewModelScope.launch(TerminalDispatchers.inputOutput) {
            // 一次批量查询取代逐会话往返：N 个会话原本是 N 次同步 JNI。
            val titles =
                runCatchingCancellable { NativeBridge.getSessionTitles(sessionIds.toLongArray()) }
                    .onFailure { LogUtil.warn("TerminalViewModel", "getSessionTitles failed", it) }
                    .getOrNull()
            withContext(TerminalDispatchers.main) {
                _state.update { current ->
                    if (current.sessions.map { it.sessionId }.sorted() != sessionIds) {
                        current
                    } else {
                        current.copy(
                            sessions = mergeSessionMetas(current.sessions, sessionIds, titles, initialSessionTitles),
                        )
                    }
                }
            }
        }
    }

    fun ensureDefaultSession() {
        if (
            !shouldCreateDefaultSession(
                surfaceValid = currentSurface?.isValid == true,
                surfaceWidth = surfaceWidth,
                surfaceHeight = surfaceHeight,
                uiSessions = _state.value.sessions,
                runtimeSessionIds = runtime.state.value.sessionIds,
            )
        ) {
            return
        }
        LogUtil.debug("TerminalViewModel", "ensureDefaultSession: creating default session")
        createSession()
    }

    // ── 主题转发（实现在 ThemeManager） ──

    fun setThemeName(name: String) = themeManager.setThemeName(name)

    fun setDayThemeName(name: String) = themeManager.setDayThemeName(name)

    fun setNightThemeName(name: String) = themeManager.setNightThemeName(name)

    fun setThemeMode(mode: String) = themeManager.setThemeMode(mode)

    fun setAppThemeMode(mode: String) = themeManager.setAppThemeMode(mode)

    /**
     * 设置日志等级：Kotlin 与原生两边同时改。
     *
     * 两边必须同步：原生日志（渲染、VT、PTY）经 Rust 的 `log` 门面进同一个
     * logcat sink，只改一边会出现「原生日志照刷、Kotlin 日志已静默」这类
     * 半截状态，排障时反而更难判断。
     */
    fun setLogLevel(level: LogLevel) {
        applyLogLevel(level)
        settingsWriteQueue.submit { settingsRepository.setLogLevel(level.ordinal) }
    }

    /** kitty Remote Control 开关：启用后应用经 abstract socket 接受 kitten 客户端连接。 */
    fun setKittyRemoteControl(enabled: Boolean) {
        settingsWriteQueue.submit { settingsRepository.setKittyRemoteControl(enabled) }
    }

    /** OSC 133 语义提示开关：新会话创建时读取，已有会话不重建。 */
    fun setOsc133SemanticPrompt(enabled: Boolean) {
        settingsWriteQueue.submit { settingsRepository.setOsc133SemanticPrompt(enabled) }
    }

    /** OSC 133 跳转按钮的显示开关：纯界面设置，立即生效。 */
    fun setOsc133PreviousButton(enabled: Boolean) {
        settingsWriteQueue.submit { settingsRepository.setOsc133PreviousButton(enabled) }
    }

    fun setOsc133NextButton(enabled: Boolean) {
        settingsWriteQueue.submit { settingsRepository.setOsc133NextButton(enabled) }
    }

    fun setOsc133BackToBottomButton(enabled: Boolean) {
        settingsWriteQueue.submit { settingsRepository.setOsc133BackToBottomButton(enabled) }
    }

    /**
     * 本进程强制日志等级，覆盖持久化设置；不写回设置。
     *
     * 只供宏基准使用：release 的设置页不提供 debug 级，但原生侧接受任意等级。
     */
    fun forceLogLevel(level: LogLevel) {
        forcedLogLevel = level
        applyLogLevel(level)
    }

    /** 把等级应用到 Kotlin 与原生两侧。 */
    private fun applyLogLevel(level: LogLevel) {
        LogUtil.setLevel(level)
        NativeBridge.setLogLevel(level.androidPriority)
    }

    /** 死键（组合符）状态：组合键本身不产生输出，等下一次击键合成。 */
    private val deadKeys = DeadKeyState()

    /**
     * Shell 启动入口的增删改：进同一条设置写入队列。
     *
     * 队列保证落盘顺序与用户的操作顺序一致：保存与删除各自启一个协程时，两个写
     * 事务到达 DataStore 的先后不由调用顺序决定，「先存后删」可能只剩一条。
     */
    fun saveShellEntry(name: String, command: String) {
        settingsWriteQueue.submit {
            settingsRepository.saveShellEntry(ShellEntry(name.trim(), command))
        }
    }

    fun removeShellEntry(name: String) {
        settingsWriteQueue.submit { settingsRepository.removeShellEntry(name) }
    }

    fun activateShellEntry(name: String) {
        settingsWriteQueue.submit { settingsRepository.activateShellEntry(name) }
    }

    // ══════════════════════════════════════════════════════════════════════
    // 四、键盘与硬件按键处理

    fun handleLayoutAwareHardwareKey(event: KeyEvent): Boolean {
        if (event.action != KeyEvent.ACTION_DOWN) return false

        // 只处理物理键盘。软键盘/输入法输入经 InputConnection（commitText）流动；
        // 在此拦截会把 CJK/语音组字变成原始拉丁字母。
        if ((event.flags and KeyEvent.FLAG_SOFT_KEYBOARD) != 0) return false
        if (event.deviceId == KeyCharacterMap.VIRTUAL_KEYBOARD) return false
        if (!event.isFromSource(InputDevice.SOURCE_KEYBOARD)) return false

        val keyCode = event.keyCode
        // 跳过纯修饰键的按压，交由视图处理。
        when (keyCode) {
            KeyEvent.KEYCODE_SHIFT_LEFT,
            KeyEvent.KEYCODE_SHIFT_RIGHT,
            KeyEvent.KEYCODE_CTRL_LEFT,
            KeyEvent.KEYCODE_CTRL_RIGHT,
            KeyEvent.KEYCODE_ALT_LEFT,
            KeyEvent.KEYCODE_ALT_RIGHT,
            KeyEvent.KEYCODE_META_LEFT,
            KeyEvent.KEYCODE_META_RIGHT,
            KeyEvent.KEYCODE_CAPS_LOCK,
            KeyEvent.KEYCODE_NUM_LOCK,
            KeyEvent.KEYCODE_SCROLL_LOCK,
            KeyEvent.KEYCODE_FUNCTION,
            -> return false
        }

        val metaState = event.metaState
        val hasAltGr = (metaState and KeyEvent.META_ALT_RIGHT_ON) != 0
        // Ctrl+键与左 Alt+键基于按键码（控制字节 / ESC 前缀），不依赖布局
        // ——交给编码器路径处理。AltGr 是例外：它产生的是组合字符。
        if ((metaState and KeyEvent.META_CTRL_ON) != 0 && !hasAltGr) return false
        if ((metaState and KeyEvent.META_ALT_ON) != 0 && !hasAltGr) return false

        val unicodeChar = event.getUnicodeChar(metaState)
        if (unicodeChar == 0) return false

        // 死键本身不产生字符：返回 null 表示已消费，等下一次击键合成。
        val outChar = resolveUnicodeChar(unicodeChar, hasAltGr) ?: return true
        if (outChar <= 0) return false

        val bridge = runtime.bridge() ?: return false

        // 修饰键掩码只由工具栏粘滞状态构建。Shift 已由 getUnicodeChar 并入生成的字符。
        val state = _state.value
        val mask = KeyModifiers.fromStickyStates(state.ctrlState, state.altState)

        val success =
            bridge.processKeyEvent(
                keyCode,
                mask,
                0,
                outChar,
                // 无修饰码点：Shift 已并入 outChar，把它单独给出供上游编码器
                // 识别该键的档位。
                event.getUnicodeChar(0),
            )
        if (success) {
            // 硬件输入同样经过共用的贴底点，否则粘滞 SCROLL 永不被物理键盘解除。
            onUserInputForScrollSnap(
                isCommit = keyCode in TerminalInputEncoder.enterKeyCodes,
            )
            // 清除一次性（轻点）粘滞修饰键，使其不会延续到下一次击键。
            // 上方编码器已看到本次击键的激活修饰键；消费发生在编码之后。
            consumeOneShotModifiers()
            LogUtil.debug(
                "TerminalViewModel",
                // 绝不记录字符本身——硬件键盘输入可能含密码，logcat 无差别记录。
                "handleLayoutAwareHardwareKey: keyCode=$keyCode mask=$mask",
            )
        }
        return success
    }

    /**
     * 字符级输入：死键合成与丢弃诊断。
     *
     * 平台按键事件的过滤（软键盘、修饰键、AltGr）留在 [handleLayoutAwareHardwareKey]；
     * 字符级的状态机在这里——字符级的行为不必经由 [KeyEvent] 就能被验证。
     *
     * @return 要发给终端的字符；`null` 表示该字符是死键本身——它不产生输出，
     *   只等下一次击键合成。
     */
    internal fun resolveUnicodeChar(unicodeChar: Int, hasAltGr: Boolean): Int? {
        // 死键（组合符）本身不产生字符：先记下，等下一次击键合成。丢掉它会让
        // AZERTY / US-International / Nordic 等布局只能打出裸字母。
        if (deadKeys.isDead(unicodeChar)) {
            deadKeys.hold(unicodeChar)
            return null
        }

        // AltGr 的组合字符已由键位表合成完毕，与待合成的组合键无关。
        val accent = if (hasAltGr) 0 else deadKeys.take()
        val composed = deadKeys.composeWith(accent, unicodeChar)
        if (accent != 0 && composed == 0) {
            // 死键与无预组合形式的字母相邻是正常输入（如 ´ 后接 x），
            // 丢弃重音即设计行为，不得记为 warn。
            LogUtil.debug("TerminalViewModel", "dead key $accent has no combination with $unicodeChar; accent dropped")
        }
        return if (composed != 0) composed else unicodeChar
    }

    fun toggleScrollMode() {
        _state.update { it.copy(scrollActive = !it.scrollActive) }
        // 把 scrollActive 同步到 SessionEntry，使渲染线程知道新输出时是否自动复位滚动。
        runtime.setScrollActive(_state.value.scrollActive)
    }

    /** [shellCommand] 仅在拓展菜单选中未激活入口时使用：新建该入口的会话，不改变激活项。 */
    fun createSession(shellCommand: String? = null) {
        viewModelScope.launch(TerminalDispatchers.inputOutput) { createSessionAwait(shellCommand) }
    }

    /**
     * 建会话并挂起直到它入库并发布；返回新会话 id，失败返回 null。
     *
     * 与 [createSession] 是同一实现：界面入口只需发起，远程控制（kitty `launch`）
     * 必须拿到真实结果才能回响应。
     */
    internal suspend fun createSessionAwait(
        shellCommand: String?,
        workingDirectory: String? = null,
        extraEnv: Map<String, String> = emptyMap(),
        onRegistered: ((SessionEntry) -> Unit)? = null,
    ): Long? {
        val surface = currentSurface
        if (surface == null || !surface.isValid) {
            LogUtil.error(
                "TerminalViewModel",
                "createSession: surface null or invalid, currentSurface=$currentSurface",
            )
            return null
        }
        val surfaceWidthPixels = surfaceWidth
        val surfaceHeightPixels = surfaceHeight
        if (surfaceWidthPixels <= 0 || surfaceHeightPixels <= 0) {
            LogUtil.error(
                "TerminalViewModel",
                "createSession: invalid dimensions ${surfaceWidthPixels}x$surfaceHeightPixels",
            )
            return null
        }
        val currentSurfaceNow = currentSurface
        if (currentSurfaceNow == null || !currentSurfaceNow.isValid) {
            LogUtil.error(
                "TerminalViewModel",
                "createSession: surface became invalid before launch",
            )
            return null
        }
        // 会话总数上限：每个会话都带一条 PTY、一个 VT 线程与回滚缓冲，远程控制或
        // 反复的外部 Intent 能无限建会话直到进程被 OOM 杀死。检查与创建之间有竞态，
        // 并发创建可能多出几个——上限是安全阀而不是精确配额。
        val sessionCount = runtime.state.value.sessionIds.size
        if (sessionCount >= MAX_SESSIONS) {
            LogUtil.error(
                "TerminalViewModel",
                "createSession: 会话数已达上限 $MAX_SESSIONS，拒绝新建",
            )
            return null
        }
        return try {
            val newId =
                runtime.createSession(
                    currentSurfaceNow,
                    surfaceWidthPixels,
                    surfaceHeightPixels,
                    shellCommand,
                    workingDirectory,
                    extraEnv,
                    onRegistered,
                )
            if (newId > 0) {
                // 运行期的会话表是唯一真源（契约见 [RuntimeState.sessionIds]）。
                // 界面层列表由运行期状态流在主线程合并，而本段在 IO 线程直接改状态：
                // 运行期刚发布的会话表此刻可能还没被合并进界面层列表——按界面层
                // 列表换算序号会偏小，按它合并还会把运行期已有而界面未合并的会话
                // 整个丢掉（抽屉里凭空少一个会话，编号也跟着错位）。
                // 运行期在返回前已发布新的会话表（见 TerminalRuntime.createSession），
                // 这里仍补上 newId：运行期若尚未发布，列表也不得缺这一项。
                val runtimeSessionIds = (runtime.state.value.sessionIds + newId).distinct().sorted()
                _state.update { current ->
                    // mergeSessions 去重使列表不含重复 id（否则 LazyColumn 键冲突：
                    // "Key N was already used"）。
                    val sessions = mergeSessions(current.sessions, runtimeSessionIds)
                    current.copy(
                        isRunning = true,
                        title =
                        context.getString(
                            R.string.session_number,
                            sessionNumber(runtimeSessionIds, newId, runtimeSessionIds.size),
                        ),
                        selection = SelectionState(),
                        sessions = sessions,
                        activeSessionId = newId,
                    )
                }
                newId
            } else {
                LogUtil.error(
                    "TerminalViewModel",
                    "createSession: runtime returned invalid id=$newId",
                )
                null
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (exception: Exception) {
            LogUtil.error("TerminalViewModel", "createSession failed", exception)
            null
        }
    }

    fun switchSession(sessionId: Long) {
        viewModelScope.launch(TerminalDispatchers.inputOutput) { switchSessionAwait(sessionId) }
    }

    /**
     * 切换会话并挂起直到运行期完成；返回是否真的切过去了。
     *
     * 与 [switchSession] 是同一实现：远程控制需要真实结果而不是「已派发」。
     */
    internal suspend fun switchSessionAwait(sessionId: Long): Boolean {
        // 协程内重读（同 createSession）：锁外捕获的 surface 在派发到 IO 调度器
        // 期间可能已失效或被换掉。
        val surface = currentSurface
        if (surface == null || !surface.isValid) {
            LogUtil.error(
                "TerminalViewModel",
                "switchSession: surface null or invalid, currentSurface=$currentSurface",
            )
            return false
        }
        val surfaceWidthPixels = surfaceWidth
        val surfaceHeightPixels = surfaceHeight
        if (surfaceWidthPixels == 0 || surfaceHeightPixels == 0) {
            LogUtil.error(
                "TerminalViewModel",
                "switchSession: invalid dimensions ${surfaceWidthPixels}x$surfaceHeightPixels",
            )
            return false
        }
        val switched =
            try {
                runtime.switchSession(sessionId, surface, surfaceWidthPixels, surfaceHeightPixels)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (exception: Exception) {
                LogUtil.error("TerminalViewModel", "switchSession failed for id=$sessionId", exception)
                return false
            }
        // 运行期中止了切换（会话已关、surface 失效、渲染线程起不来）：
        // 此时活动会话仍是别的 id，发布 activeSessionId=id 会让 UI 状态与
        // runtime.state/inputTargetSessionId 分裂，敲键将送往未显示的会话。
        if (!switched) {
            LogUtil.warn("TerminalViewModel", "switchSession aborted by runtime for id=$sessionId")
            return false
        }
        // 运行期快照取一次：标题与序号都出自同一份状态，两次读之间会话可能已换。
        val runtimeState = runtime.state.value
        _state.update { current ->
            current.copy(
                isRunning = true,
                title =
                runtimeState.title.ifEmpty {
                    // 序号按运行期会话表的既定顺序换算（契约见 [RuntimeState.sessionIds]）：
                    // 界面层的会话列表可能尚未合并该会话，用它算序号会得到「会话 0」。
                    context.getString(
                        R.string.session_number,
                        sessionNumber(runtimeState.sessionIds, sessionId, runtimeState.sessionIds.size + 1),
                    )
                },
                activeSessionId = sessionId,
                selection = SelectionState(),
            )
        }
        return true
    }

    /**
     * 切到相邻会话（`shortcut.next-session` / `shortcut.previous-session`）。
     *
     * 顺序取会话表的既有顺序（按 id 升序，与抽屉里显示的顺序一致），循环：
     * 最后一个的下一个回到第一个。只有一个会话时什么都不做——「切换到自身」
     * 会白走一次 surface 重挂载，屏幕闪一下。
     */
    fun switchToAdjacentSession(forward: Boolean) {
        val sessions = _state.value.sessions
        if (sessions.size < 2) return
        val activeIndex = sessions.indexOfFirst { it.sessionId == _state.value.activeSessionId }
        if (activeIndex < 0) return
        val step = if (forward) 1 else -1
        val target = sessions[Math.floorMod(activeIndex + step, sessions.size)].sessionId
        switchSession(target)
    }

    /**
     * 发送一个不带修饰键的按键。
     *
     * 供「返回键映射为 ESC」「音量键映射为方向键」这类**不经过输入法**的通道使用：
     * 它们不是用户在键盘上敲的字符，而是宿主把平台按键改写成终端按键。
     *
     * 返回 false 表示没有会话或原生拒绝了该键（编码器不产生字节），调用方应把事件
     * 放回平台默认路径——否则音量键会被静默吞掉，用户既调不了音量也发不出方向键。
     */
    fun sendKey(keyCode: Int, modifiers: Int = 0): Boolean {
        val bridge = runtime.bridge() ?: return false
        return bridge.processKeyEvent(
            keyCode = keyCode,
            modifiers = modifiers,
            action = KeyEvent.ACTION_DOWN,
            unicodeChar = 0,
            unshiftedChar = 0,
        )
    }

    /**
     * 播放 `extra-keys` 的宏（`{macro: "CTRL f d"}`）。
     *
     * 有键码的普通记号走原生键编码器：修饰位与可打印键的**平台文本**一并下发，编码器
     * 据此折叠 Ctrl 字节、加 ESC 前缀（Alt）、并按 Shift 给出大写文本。只下键码不下
     * 文本的话，可打印键在编码器眼里「没有字面量」——它不会发出任何字节（上游
     * `key::Encoder` 的既有约束）。
     *
     * 没有键码的记号按上游 `TerminalView.inputCodePoint` 的语义直接写出：Ctrl 折叠每个
     * 码点，Alt 在每个码点前加 ESC，Shift 对字面量没有作用。
     *
     * 宏自带修饰位，不吃键栏上的粘滞 CTRL/ALT：两者叠加会让「Ctrl f」这类宏在用户
     * 恰好按着粘滞 Ctrl 时变成 Ctrl+Ctrl+f。
     */
    fun sendMacro(steps: List<MacroStep>) {
        val bridge = runtime.bridge() ?: return
        var modifiers = 0
        for (step in steps) {
            when (step) {
                is MacroStep.Modifier -> modifiers = modifiers or step.bit

                is MacroStep.Key -> {
                    sendMacroKey(bridge, step, modifiers)
                    // 修饰位只作用于其后第一个普通键（上游语义）。
                    modifiers = 0
                }

                is MacroStep.Text -> {
                    val bytes = MacroParser.encodeLiteral(step.text, modifiers)
                    if (bytes.isNotEmpty()) writeToPtyQueued(runtime.inputTargetSessionId, bytes)
                    modifiers = 0
                }
            }
        }
    }

    /** 宏里的一个普通键：键码 + 平台文本 → 编码器。 */
    private fun sendMacroKey(bridge: Bridge, step: MacroStep.Key, modifiers: Int) {
        // 文本只按 Shift 取：Ctrl 的字面量仍是未折叠的字母（折叠由编码器做），
        // Alt 的 ESC 前缀也由编码器加——文本若已带上这两种修饰，编码器就会折两次。
        val metaState = if (modifiers and KeyModifiers.SHIFT != 0) KeyEvent.META_SHIFT_ON else 0
        val text = macroCharacterMap.get(step.keyCode, metaState)
        val unshifted = macroCharacterMap.get(step.keyCode, 0)
        if (!bridge.processKeyEvent(step.keyCode, modifiers, KeyEvent.ACTION_DOWN, text, unshifted)) {
            LogUtil.warn("TerminalViewModel", "macro key '${step.token}' produced no bytes")
        }
    }

    fun closeSession() {
        closeSession(_state.value.activeSessionId)
    }
    fun closeSession(sessionId: Long) {
        viewModelScope.launch(TerminalDispatchers.inputOutput) { closeSessionAwait(sessionId) }
    }

    /** 关闭会话并挂起直到界面状态更新；返回是否成功关闭。 */
    internal suspend fun closeSessionAwait(sessionId: Long): Boolean {
        // 关闭资格必须在 closeSession **之前**捕获：runtime 在关掉活动会话时会切到
        // 接替会话并推 runtime.state，而该 state 的收集器跑在主线程、其 runnable
        // 先于下面的 withContext(main) 入队，会先把 _state.activeSessionId 改成接替
        // id。若在块内再读，closedActive 恒为 false——清选区分支永不执行，屏幕上
        // 留下无手柄、无菜单的幽灵反色（复制还会取到不相干区域）。
        val closedActive = _state.value.activeSessionId == sessionId
        try {
            runtime.closeSession(sessionId)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (exception: Exception) {
            // closeSession 绝不能逃逸到主线程的未捕获处理器：
            // 崩溃会让整个会话进程不可用。
            // 原生侧能容忍未知/已死的会话。
            LogUtil.error("TerminalViewModel", "closeSession failed for id=$sessionId", exception)
            return false
        }
        withContext(TerminalDispatchers.main) {
            initialSessionTitles.remove(sessionId)
            _state.update { current ->
                val remaining = current.sessions.filter { it.sessionId != sessionId }.sortedBy { it.sessionId }
                if (remaining.isEmpty()) {
                    current.copy(
                        isRunning = false,
                        sessions = emptyList(),
                        activeSessionId = 0L,
                        selection = SelectionState(),
                    )
                } else {
                    val newActive =
                        if (current.activeSessionId == sessionId) {
                            // 与运行期同一条规则（`remaining.keys.sorted().last()`）：
                            // 接替的是最大 id。两侧各选各的会让 UI 高亮的会话与真正
                            // 接收输入的会话分叉，敲键就发往未显示的会话。
                            remaining.last().sessionId
                        } else {
                            current.activeSessionId
                        }
                    val newActiveIndex = remaining.indexOfFirst { it.sessionId == newActive }
                    current.copy(
                        sessions = remaining,
                        activeSessionId = newActive,
                        title =
                        runtime.state.value.title.ifEmpty {
                            context.getString(R.string.session_number, newActiveIndex + 1)
                        },
                        // 只在关掉的就是活动会话时才清选区：此前无条件清空，
                        // 于是「关掉一个后台会话」会顺手抹掉**活动**会话的选区状态，
                        // 而原生侧的 setSelection 仍在——屏幕上留下无手柄、无菜单
                        // 的幽灵反色，复制还会取到不相干的区域。清选区必须与
                        // 原生同步，否则同一条路径也会留下幽灵反色。
                        selection = if (closedActive) SelectionState() else current.selection,
                    )
                }
            }
            if (closedActive) {
                selectionManager.clearSelection()
            }
            refreshSessionMetas(force = true)
        }
        return true
    }

    /** RIS 全重置当前会话：恢复终端初始状态并清空回滚，同时清除已选区（端点已失效）。 */
    fun resetActiveTerminal() {
        val sessionId = _state.value.activeSessionId
        if (sessionId == 0L) return
        viewModelScope.launch(TerminalDispatchers.inputOutput) {
            try {
                NativeBridge.resetTerminal(sessionId)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (exception: Exception) {
                LogUtil.error("TerminalViewModel", "resetTerminal failed for id=$sessionId", exception)
                return@launch
            }
            // VT 视口已归零：同步清零 Kotlin 侧滚动记账并通知 surface 重同步，
            // 否则残留偏移会在下次滚动时算出错误 delta。
            runtime.setScrollOffset(0)
            runtime.clearScrollRemainder()
            _state.update { it.copy(scrollEpoch = it.scrollEpoch + 1) }
            clearSelection()
            // 搜索高亮是渲染覆盖层，存于全局 RenderState，reset 后空网格上会残留旧框。
            // 经 Bridge 清除（仅拿 RENDER_STATE 锁，不进 registry，无锁序反转）。
            runtime.bridge()?.clearSearchHighlights()
            runtime.forceRender()
        }
    }

    // ── kitty Remote Control ──────────────────────────────────────────────

    /**
     * abstract socket 名：进程内唯一（一个进程只有一个监听端），随进程消亡回收。
     * 注入 shell 的 `KITTY_LISTEN_ON` 与监听端同源，客户端据此找到本应用。
     */
    private val kittySocketName = "kitty-${Process.myPid()}"

    /**
     * `launch` / `new-window` 请求的窗口/标签标题，按会话 id 记录。
     *
     * 只是终端尚未上报标题时的回退（见 [mergeSessionMetas]）：终端标题一旦非空即优先。
     * 由 IO 线程的 launch 写入、主线程的元数据刷新读取，故用并发映射。
     */
    private val initialSessionTitles = ConcurrentHashMap<Long, String>()

    /**
     * 远程控制的宿主实现：接入已有能力，未接入的在分发层返回明确错误。
     *
     * 方法可能从 socket 线程调用：只读线程安全的运行期接口与不可变快照，
     * 切换/关闭会话沿用其既有的异步入场口（结果由界面状态自洽，不在此同步等待）。
     */
    private val kittyHost = object : KittyRemoteHost {
        override fun sessions(): List<KittySession> {
            val titles = _state.value.sessions.associate { it.sessionId to it.title }
            return runtime.kittyWindows().map { window ->
                val pid = sessionChildPid(window.sessionId)
                KittySession(
                    id = window.windowId,
                    title = titles[window.sessionId].orEmpty(),
                    cmdline = processCmdline(pid),
                    cwd = processCwd(pid),
                    pid = pid,
                    isFocused = window.isActive,
                    rows = runtime.state.value.rows,
                    cols = runtime.state.value.cols,
                    foregroundProcesses = foregroundProcesses(window.sessionId),
                )
            }
        }

        override fun activeSessionId(): Long? = runtime.kittyWindows().firstOrNull { it.isActive }?.windowId

        override suspend fun focus(ids: List<Long>): Boolean = ids.all { windowId ->
            val sessionId = runtime.kittySessionId(windowId) ?: return@all false
            switchSessionAwait(sessionId)
        }

        override suspend fun close(ids: List<Long>): Int {
            var closed = 0
            for (windowId in ids) {
                val sessionId = runtime.kittySessionId(windowId) ?: continue
                if (closeSessionAwait(sessionId)) closed++
            }
            return closed
        }

        override suspend fun launch(
            args: List<String>,
            cwd: String?,
            env: Map<String, String>,
            windowTitle: String?,
            tabTitle: String?,
            keepFocus: Boolean,
            waitForChildExit: Boolean,
        ): KittyLaunchOutcome {
            // 相对路径相对的是子进程（应用）的 cwd，而不是发起请求的 shell 的 cwd，
            // 静默按错误目录启动比拒绝更糟。
            validateKittyLaunchCwd(cwd)
            // 值里可以出现 `=`，但键与值都不能带换行：原生按换行分隔逐行解析。
            validateKittyLaunchEnv(env)
            // window_title / tab_title 是窗口与标签的标题；本应用每个会话就是一个
            // tab 且只有一个 window，故二者都落到该会话的初始标题上（window 优先）。
            // 终端经 OSC 0/2 命名自己后，终端标题优先（见 mergeSessionMetas）。
            val initialTitle = windowTitle ?: tabTitle
            // args 是 argv：含 `/` 的首项直接执行，否则经系统 shell 解析 PATH
            // （原生 spawn 是 execve，不搜索 PATH）。空 args 用默认入口。
            val shellCommand = kittyLaunchCommand(args)
            val previousActive = runtime.state.value.activeSessionId
            // 条目引用必须在这里接住：子进程可能在 createSessionAwait 返回前就退出并从
            // 注册表移除，只有条目的 exitSignal（移除前已以退出码完成）能跨越这个时间差。
            var registered: SessionEntry? = null
            val newSessionId =
                createSessionAwait(shellCommand, workingDirectory = cwd, extraEnv = env) { registered = it }
            val entry = registered
            if (newSessionId == null && (entry == null || !entry.exitSignal.isCompleted)) {
                throw KittyRemoteException("新建会话失败")
            }
            if (newSessionId != null && initialTitle != null) {
                initialSessionTitles[newSessionId] = initialTitle
                // 立即生效：元数据刷新有节流，不等下一次批量查询；已有标题（终端已上报）不被覆盖。
                _state.update { current ->
                    current.copy(
                        sessions =
                        current.sessions.map {
                            if (it.sessionId == newSessionId) it.copy(title = it.title.ifEmpty { initialTitle }) else it
                        },
                    )
                }
            }
            // kitty `launch --keep-focus`：新窗口建出但不抢焦点，把活动会话切回原来的那个。
            // 会话已退出时没有可保留焦点的窗口，跳过。
            if (newSessionId != null && keepFocus && previousActive != 0L && previousActive != newSessionId &&
                runtime.kittyWindows().any { it.sessionId == previousActive } &&
                !switchSessionAwait(previousActive)
            ) {
                throw KittyRemoteException("launch 无法恢复原活动会话: $previousActive")
            }
            if (waitForChildExit) {
                val exitCode =
                    entry?.exitSignal?.await()
                        ?: throw KittyRemoteException("launch: 无法取得子进程退出状态")
                return KittyLaunchOutcome.Exited(exitCode)
            }
            // 会话在创建期间退出时窗口已不在注册表里，但它的 id 仍在条目上：
            // kitty 的 launch 返回的是「建出的窗口 id」，与该窗口随后是否关闭无关。
            val windowId =
                newSessionId?.let { id -> runtime.kittyWindows().firstOrNull { it.sessionId == id }?.windowId }
                    ?: entry?.kittyWindowId
            if (windowId == null) throw KittyRemoteException("新会话没有 kitty 窗口 id")
            return KittyLaunchOutcome.Window(windowId)
        }

        override fun writeBytes(sessionId: Long, bytes: ByteArray, bracketedPaste: KittyBracketedPaste): Boolean {
            val target = runtime.kittySessionId(sessionId) ?: return false
            val payload =
                when (bracketedPaste) {
                    KittyBracketedPaste.Disable -> bytes

                    // 1 = 强制 bracketed 包裹；3 = 仅模式 2004 启用时包裹，否则原样透传。
                    KittyBracketedPaste.Enable -> NativeBridge.encodePaste(target, bytes, 1) ?: return false

                    KittyBracketedPaste.Auto -> NativeBridge.encodePaste(target, bytes, 3) ?: return false
                }
            return runtime.writeToPty(target, payload)
        }

        override fun sendKeys(sessionId: Long, keys: List<String>): Boolean {
            val target = runtime.kittySessionId(sessionId) ?: return false
            val bridge = runtime.bridgeFor(target) ?: return false
            // 先全部解析再发送：后面的键表达式非法时不能已经发出前面的键。
            val strokes = keys.map { parseKittyKey(it) }
            for (stroke in strokes) {
                val handled =
                    bridge.processKeyEvent(
                        stroke.keyCode,
                        stroke.modifiers,
                        KeyEvent.ACTION_DOWN,
                        stroke.unicodeChar,
                        stroke.unshiftedChar,
                    )
                if (!handled) return false
            }
            return true
        }

        override fun scrollLines(sessionId: Long, lines: Int): Boolean = scrollActive(sessionId) { max ->
            // 宿主的 lines 沿用 kitty 方向（正数向新内容），而偏移是「距底部行数」，故相减。
            (runtime.activeSessionScrollOffset() - lines).coerceIn(0, max)
        }

        override fun scrollToStart(sessionId: Long): Boolean = scrollActive(sessionId) { max -> max }

        override fun scrollToEnd(sessionId: Long): Boolean = scrollActive(sessionId) { _ -> 0 }

        override fun signal(sessionId: Long, signalNames: List<String>): Boolean {
            val target = runtime.kittySessionId(sessionId) ?: return false
            // 先解析全部名称再送达：未知名称不能留下部分已送达的信号。
            val signals =
                signalNames.map { name ->
                    signalNumber(name) ?: throw KittyRemoteException("不支持的信号: $name")
                }
            var allSent = true
            for (signal in signals) {
                if (!NativeBridge.sessionSignal(target, signal)) allSent = false
            }
            return allSent
        }

        override fun text(sessionId: Long, extent: String): String {
            val target = runtime.kittySessionId(sessionId) ?: throw KittyRemoteException("会话不存在: $sessionId")
            val bridge = runtime.bridgeFor(target) ?: throw KittyRemoteException("会话没有可用的终端桥: $target")
            return when (extent) {
                "screen" -> bridge.getVisibleText()

                "all" ->
                    bridge.getTerminalText()
                        ?: throw KittyRemoteException("会话已销毁或无法读取全部文本")

                // 选区只属于活动会话：切走即清空（DESIGN 会话列表），后台会话没有选区可读，
                // 不能把活动会话的选区当成目标会话的内容返回。
                "selection" ->
                    if (target != runtime.state.value.activeSessionId) {
                        ""
                    } else {
                        // 不复用缓存：选区不变时终端内容也会变，远程查询要的是此刻的真实值。
                        val selected = selectionManager.freshSelectionText()
                        // 与响应上限同口径：超限明确报错，不静默截断。
                        if (selected.toByteArray(Charsets.UTF_8).size > KittyProtocol.MAX_FRAME_BYTES) {
                            throw KittyRemoteException("get-text selection 超过大小上限")
                        }
                        selected
                    }

                "alternate" ->
                    bridge.alternateText(scrollbackOnly = false)
                        ?: throw KittyRemoteException("备用屏未激活：上游无法读取非活动屏")

                "alternate_scrollback" ->
                    bridge.alternateText(scrollbackOnly = true)
                        ?: throw KittyRemoteException("备用屏未激活：上游无法读取非活动屏")

                "last_cmd_output" ->
                    bridge.lastCommandOutput()
                        ?: throw KittyRemoteException("OSC 133 标记不可用：无法界定最后一条命令的输出")

                else -> throw KittyRemoteException("extent 暂不支持: $extent")
            }
        }

        override fun colors(sessionId: Long?, configured: Boolean): String {
            // configured=true 取上游终端默认色（主题 + colors.properties），忽略 OSC 4/10/11
            // 覆写；所有会话同源，故只需任意一个存活会话作查询载体。
            val target =
                when {
                    // 显式指定却已失效时报错：静默回退活动会话会把别的会话调色板当成它的。
                    sessionId != null ->
                        runtime.kittySessionId(sessionId)
                            ?: throw KittyRemoteException("会话不存在: $sessionId")

                    // 配置色与窗口无关：没有活动会话时任取一个存活会话。
                    configured ->
                        runtime.state.value.activeSessionId.takeIf { it != 0L }
                            ?: runtime.state.value.sessionIds.firstOrNull()
                            ?: throw KittyRemoteException("没有可用的会话")

                    else -> runtime.state.value.activeSessionId
                }
            val bridge = runtime.bridgeFor(target) ?: throw KittyRemoteException("没有活动会话")
            val colors =
                if (configured) bridge.configuredTerminalColors() else bridge.terminalColors()
            return colors ?: throw KittyRemoteException("无法读取会话 $target 的调色板")
        }
    }

    /** 按开关启停监听端；监听端由运行期进程级持有（见 [TerminalRuntime.setKittyRemoteListener]）。 */
    private fun applyKittyRemoteSetting(enabled: Boolean) {
        runtime.setKittyRemoteListener(enabled, kittySocketName, kittyHost)
    }

    init {
        // 必须等 kittySocketName 与 kittyHost 初始化后再开始收集：收集跑在 IO 线程，
        // 若在构造函数中途启动，首条设置会把尚未赋值的字段读成 null。
        settingsScope.launch {
            settingsRepository.kittyRemoteControl.collect { enabled -> applyKittyRemoteSetting(enabled) }
        }
    }

    /** 只有活动会话有视口；后台会话滚动无意义，明确返回失败。 */
    private fun scrollActive(sessionId: Long, offsetFor: (max: Int) -> Int): Boolean {
        val target = runtime.kittySessionId(sessionId) ?: return false
        if (target != runtime.state.value.activeSessionId) return false
        val max = runtime.bridge()?.scrollbackLength() ?: 0
        runtime.setScrollOffset(offsetFor(max))
        return true
    }

    /** kitty 信号名（`SIGINT` 或 `INT`）→ 平台常量；未知名为 null。 */
    private fun signalNumber(name: String): Int? = when (name.uppercase().removePrefix("SIG")) {
        "HUP" -> OsConstants.SIGHUP
        "INT" -> OsConstants.SIGINT
        "QUIT" -> OsConstants.SIGQUIT
        "ILL" -> OsConstants.SIGILL
        "TRAP" -> OsConstants.SIGTRAP
        "ABRT" -> OsConstants.SIGABRT
        "BUS" -> OsConstants.SIGBUS
        "FPE" -> OsConstants.SIGFPE
        "KILL" -> OsConstants.SIGKILL
        "USR1" -> OsConstants.SIGUSR1
        "SEGV" -> OsConstants.SIGSEGV
        "USR2" -> OsConstants.SIGUSR2
        "PIPE" -> OsConstants.SIGPIPE
        "ALRM" -> OsConstants.SIGALRM
        "TERM" -> OsConstants.SIGTERM
        "CHLD" -> OsConstants.SIGCHLD
        "CONT" -> OsConstants.SIGCONT
        "STOP" -> OsConstants.SIGSTOP
        "TSTP" -> OsConstants.SIGTSTP
        "TTIN" -> OsConstants.SIGTTIN
        "TTOU" -> OsConstants.SIGTTOU
        "WINCH" -> OsConstants.SIGWINCH
        else -> null
    }

    private fun sessionChildPid(sessionId: Long): Long = try {
        NativeBridge.sessionChildPid(sessionId)
    } catch (error: IllegalStateException) {
        LogUtil.warn("TerminalViewModel", "kitty ls: 会话 $sessionId 已销毁")
        0L
    }

    /** `/proc/<pid>/cwd`：shell 与本应用同 uid；进程已退出或读取受限时为空。 */
    private fun processCwd(pid: Long): String {
        if (pid <= 0L) return ""
        return try {
            // toRealPath 解析符号链接且目标不存在时抛错；canonicalPath 对已消失的
            // 进程会原样返回 `/proc/<pid>/cwd`，把无效路径当成真实 cwd 上报。
            File("/proc/$pid/cwd").toPath().toRealPath().toString()
        } catch (error: IOException) {
            ""
        }
    }

    /** `/proc/<pid>/cmdline`：NUL 分隔的 argv。 */
    private fun processCmdline(pid: Long): List<String> {
        if (pid <= 0L) return emptyList()
        return try {
            parseProcCmdline(File("/proc/$pid/cmdline").readBytes())
        } catch (error: IOException) {
            emptyList()
        }
    }

    /**
     * 前台进程组里的进程快照（`ls` 的 `foreground_processes`）。
     *
     * 进程组 id 来自内核的 `tcgetpgrp`；组里可能已换过成员（组长退出很常见），
     * 故只报能读到的组长：读不到就为空列表，不编造。
     */
    private fun foregroundProcesses(sessionId: Long): List<KittyForegroundProcess> {
        val pgid =
            try {
                NativeBridge.sessionForegroundProcessGroup(sessionId)
            } catch (error: IllegalStateException) {
                LogUtil.warn("TerminalViewModel", "kitty ls: 会话 $sessionId 已销毁")
                return emptyList()
            }
        if (pgid <= 0) return emptyList()
        val cmdline = processCmdline(pgid.toLong())
        if (cmdline.isEmpty()) return emptyList()
        return listOf(KittyForegroundProcess(pid = pgid.toLong(), cmdline = cmdline))
    }

    override fun onCleared() {
        // 监听端归运行期（进程级）：这里不停止它，否则新活动刚启动的实例会被旧实例清掉。
        super.onCleared()
    }
}

/**
 * 解析 `/proc/<pid>/cmdline`：NUL 分隔、末尾带终止符。
 *
 * 只去掉末尾的终止符：中间的空串是合法的 argv 项（`execve` 允许空参数），
 * 逐个过滤会把它删掉，`ls` 报出的 cmdline 便与真实 argv 不符。
 */
internal fun parseProcCmdline(raw: ByteArray): List<String> {
    val parts = raw.decodeToString().split('\u0000')
    return if (parts.lastOrNull()?.isEmpty() == true) parts.dropLast(1) else parts
}
