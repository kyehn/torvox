package terminal.emulator.bridge

import android.view.KeyCharacterMap
import android.view.KeyEvent
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import terminal.emulator.ProgramStatusRecord
import terminal.emulator.SessionProgress
import terminal.emulator.decodeSessionProgress
import terminal.emulator.input.KeyModifiers
import terminal.emulator.normalizeProgramStatusRecords
import terminal.emulator.runtime.LogUtil
import terminal.emulator.settings.TermuxProperties
import terminal.emulator.termuxDefaultFontFile
import terminal.emulator.util.TerminalDispatchers
import java.io.File

/** 终端会话的 shell 配置。 */
sealed interface Shell {
    /** 使用系统默认 shell（/system/bin/sh）。 */
    data object SystemDefault : Shell

    /** 使用指定路径的自定义 shell。 */
    data class Custom(val path: String) : Shell
}

/** 一次搜索命中的网格区间：`row` 是绝对网格行（0 = 回滚顶部），`endCol` 为开区间上界。 */
data class SearchMatchRange(val row: Int, val startCol: Int, val endCol: Int)

/** 搜索选中态：命中序号（0 = 最新）、命中总数与选中命中的区间。 */
data class SearchSelection(val index: Int, val total: Int, val matched: SearchMatchRange)

/** 构造 [Bridge] 时传入的配置。 */
data class TerminalConfig(
    val shell: Shell,
    val home: String,
    val workingDirectory: String,
    val prefix: String,
    val fontSizeTenths: Int,
    // 回滚行的唯一真源是 termux 配置项（DESIGN：与 termux-app 一致），此处只给测试
    // 一个省略入口，避免第二份数字各自漂移。
    val scrollbackLines: Int = TermuxProperties.DEFAULT_TRANSCRIPT_ROWS,
    /** OSC 133 语义提示开关；会话创建时固定，默认关闭。 */
    val osc133SemanticPrompt: Boolean = false,
    /** kitty Remote Control 监听地址（`unix:@...`）；空串表示开关关闭。 */
    val kittyListenOn: String = "",
    /** kitty Remote Control 窗口 id；0 表示开关关闭。 */
    val kittyWindowId: Long = 0L,
    /** 远程控制显式请求的附加环境变量（kitty `launch --env`），覆盖同名的内建变量。 */
    val extraEnv: Map<String, String> = emptyMap(),
)

/**
 * 包裹 [NativeBridge] 静态 JNI 导出的实例桥接。每个 Bridge 持有会话 ID 并管理生命周期，
 * 使调用方不直接接触会话 ID；所有按会话的 JNI 调用都经 [onSession]，集中处理「拿不到结果」的情况。
 * 函数数量对应 JNI 表面而非接口异味。
 *
 * 原生查询面（取值与写入）也归本模块：查询路径曾另立一层转发模块，
 * 那层只是把一次 JNI 调用换了个名字，既不隐藏策略也不隔离会话——删除后复杂度
 * 集中在本模块的调用点，而不是散在两层同名方法之间。
 */
class Bridge(private val config: TerminalConfig) {
    /** 本会话创建时固定的 OSC 133 语义提示开关。 */
    val osc133SemanticPrompt: Boolean
        get() = config.osc133SemanticPrompt

    @Volatile private var sessionId: Long = 0L

    @Volatile private var lastSurfaceWidth: Int = 0

    @Volatile private var lastSurfaceHeight: Int = 0

    /**
     * 每次 PTY 写入的钩子：在所有 PTY 写路径（[Bridge.writeToPty]、[processKeyEvent]、
     * [sendFallbackKey]、[encodeMouseEvent]）上调用，使绕过 TerminalRuntime.writeToPty
     * 的硬件按键也能唤醒渲染。
     * 同时是渲染唤醒接缝：空闲 >5s 后的退格不再需要等满 500ms 空闲闭锁才能看到回显。
     */
    @Volatile var onPtyWrite: (() -> Unit)? = null

    /**
     * 把 PTY 写入交给宿主排队的钩子；为 null 时直写。
     *
     * 原生 `feedPty` 在主端满时最多等 `WRITE_DRAIN_TIMEOUT`（5s），而击键与鼠标
     * 事件从 UI 线程直连——子进程不读 stdin 时每次按键冻住主线程。宿主把本钩子接到
     * 按帧合并的批缓冲上，写入即落到单线程发送器：UI 线程不阻塞，且与输入法写入
     * 共用同一条有序出口（此前两路各写，缓冲中待发的退格会被直写的击键越过）。
     *
     * [writeToPty] 这条**不走**本钩子——它本身就是批缓冲的 sink，排队会自调用。
     * 由 [terminal.emulator.ui.TerminalSurface] 在 attach/detach 之间设置。
     */
    @Volatile var ptyWriteQueue: ((Long, ByteArray) -> Unit)? = null

    /** 交给宿主队列（若有），否则直写。调用点无须再判，语义一致。 */
    private fun sendToPty(sessionId: Long, data: ByteArray) {
        val queue = ptyWriteQueue
        if (queue != null) queue(sessionId, data) else NativeBridge.feedPty(sessionId, data)
    }

    /**
     * 编码器未覆盖的键码走这条出口：编码在原生，写入与其余按键同一条队列。
     *
     * 原实现在原生侧直接同步写 PTY，主端满时最多等 5s——调用点在 UI 线程上，
     * 子进程不读 stdin 时每次这类击键冻住主线程，正是 [ptyWriteQueue] 要避免的事；
     * 它还绕过队列与 [onPtyWrite]，回显要多等一个空闲闭锁才出现。
     */
    private fun sendFallbackKey(sessionId: Long, text: String, metaPrefix: Boolean) {
        val encoded = NativeBridge.encodeKeyText(text, metaPrefix)
        sendToPty(sessionId, encoded)
        onPtyWrite?.invoke()
    }

    /**
     * 统一转发一次 JNI 调用。
     *
     * 两种「拿不到结果」的状态共用 [onUnavailable]：会话尚未建立（id 为 0），
     * 以及检查之后、调用之前会话被销毁（native 对未知会话抛
     * [IllegalStateException]，见 DESIGN 的 Activity 重建/进程回收场景）。
     * 两者都不是崩溃理由，但都记警告而非静默丢弃。
     *
     * 只捕获 [IllegalStateException] 这一种：其余异常（PTY 写入失败、主题不存在、
     * 尺寸越界、native panic）必须照实上抛。此前这里捕的是整个 `RuntimeException`，
     * 于是这些真实故障被一并归因为「会话已销毁」而无声消失——用户选了个损坏的
     * 主题名，界面毫无反应，日志还写着一条错误的归因。
     */
    private inline fun <T> onSession(name: String, onUnavailable: T, call: (Long) -> T): T {
        val capturedSessionId = sessionId
        if (capturedSessionId == 0L) return onUnavailable
        return try {
            call(capturedSessionId)
        } catch (sessionMissing: IllegalStateException) {
            LogUtil.warn(TAG, "$name: 会话 $capturedSessionId 已销毁，返回缺省值")
            onUnavailable
        }
    }

    /**
     * 只有会话销毁竞态与协程取消按各自契约处理；原生 panic、VT 故障等其余异常
     * MUST 原样上抛，不得把一次真实故障伪装成空值、空文本或零。
     */
    private inline fun <T> onQuery(name: String, onUnavailable: T, call: () -> T): T {
        try {
            return call()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (sessionMissing: IllegalStateException) {
            LogUtil.warn(TAG, "$name: 会话已销毁，返回缺省值")
            return onUnavailable
        }
    }

    fun ping(): String {
        val sessions = NativeBridge.listSessions()
        return "native library OK, sessions=${sessions.size}"
    }

    // ── 会话生命周期 ──

    /** 把配置的 [Shell] 解析为绝对可执行路径。 */
    fun shellPath(): String = when (val shell = config.shell) {
        is Shell.SystemDefault -> "/system/bin/sh"
        is Shell.Custom -> shell.path
    }

    fun spawnTerminal(rows: Int, cols: Int, shell: String): Long {
        sessionId =
            NativeBridge.initSession(
                rows,
                cols,
                shell,
                config.home,
                config.workingDirectory,
                config.prefix,
                config.scrollbackLines,
                config.kittyListenOn,
                // 开关关闭时不注入窗口 id：两项成对，半开只会让原生侧记警告并整体关闭。
                if (config.kittyListenOn.isEmpty()) 0L else config.kittyWindowId,
                // 键值已在校验处拒绝空键、`=` 与换行，换行分隔可无损往返。
                config.extraEnv.entries.joinToString("\n") { (key, value) -> "$key=$value" },
            )
        return sessionId
    }

    /**
     * 后台预热渲染器与字体库：PTY 已 spawn，故它不推迟 shell 的启动。
     *
     * 正常路径上初始化早在 spawn 前算网格时就已完成（`getCellSizePacked` → 原生
     * `render_state_mut`），这里通常是幂等空转；它真正保住的是「GPU 初始化失败不致命」：
     * 那次度量查询赶上 GPU 暂不可用会返回 0、由 Kotlin 退回默认网格，此处再试一次。
     *
     * 下方 `catch` 只接得住 JNI 层抛回的 `RuntimeException`；字体库无任何可用面时
     * `font_db::fatal` 走 `process::abort`，是进程级终止，此处接不到。
     */
    fun prefetchRenderStateAsync(scope: CoroutineScope) {
        scope.launch(TerminalDispatchers.inputOutput) {
            try {
                NativeBridge.prefetchRenderState()
            } catch (exception: CancellationException) {
                // 作用域取消不是预热失败。
                throw exception
            } catch (exception: RuntimeException) {
                LogUtil.warn("Bridge", "prefetchRenderState failed", exception)
            }
        }
    }

    fun close() {
        if (sessionId != 0L) {
            try {
                NativeBridge.destroySession(sessionId)
            } catch (exception: Throwable) {
                LogUtil.error(TAG, "close: destroySession failed", exception)
                throw exception
            } finally {
                sessionId = 0L
            }
        }
    }

    /**
     * 把本会话设为原生活动会话：原生侧只有一个「当前会话」，`pollEvent` 与
     * `process_output` 都作用于它，其余会话降级到后台清扫速率。
     *
     * 失败后重试一次：瞬时 JNI 失败会让原生活动 id 陈旧，症状是「切过去的会话
     * 画面冻结、事件仍投给上一个会话」，而重试只是一次 JNI 调用，代价可忽略。
     * 两次都失败才返回 false，由调用方按「没有活动会话」处理。
     *
     * @param caller 日志前缀（如 "switchSession"），标明是哪条路径发起的切换
     */
    fun activateNativeSession(caller: String): Boolean = try {
        NativeBridge.switchSession(sessionId)
    } catch (exception: RuntimeException) {
        LogUtil.error(TAG, "$caller: native switchSession failed for session $sessionId", exception)
        try {
            val retried = NativeBridge.switchSession(sessionId)
            if (retried) {
                LogUtil.warn(TAG, "$caller: native switchSession recovered on retry")
            }
            retried
        } catch (retryException: RuntimeException) {
            LogUtil.error(TAG, "$caller: native switchSession retry failed", retryException)
            false
        }
    }

    fun resize(rows: Int, cols: Int) {
        onSession("resize", Unit) { NativeBridge.resize(it, rows, cols) }
    }

    /**
     * 更新本会话 PTY winsize 的像素字段（ws_xpixel/ws_ypixel）而保持 rows/cols。
     * 每次网格 resize 时 Kotlin 侧同时以 Surface 像素尺寸调用，使感知像素的程序
     * （icat、全屏 TUI）能经 TIOCGWINSZ 读到真实像素。
     */
    fun setPixelSize(widthPx: Int, heightPx: Int) {
        onSession("setPixelSize", Unit) { NativeBridge.setPixelSize(it, widthPx, heightPx) }
    }

    fun getGridRowsColsPacked(): Long = onSession("getGridRowsColsPacked", 0L, NativeBridge::getGridRowsColsPacked)

    /** 单元格宽高（字号单位）。宽高恒定同批消费，故一次查询一并取回。 */
    fun cellSize(): Pair<Float, Float> = unpackCellSize(NativeBridge.getCellSizePacked())

    // ── 渲染 ──

    /**
     * 渲染一帧。>0 表示有输出，0 表示空闲，-1 表示出错。
     *
     * 「无会话」与「会话已销毁」都归为 idle（0）而非错误：两者都是「没有可渲染的会话」，
     * 且不会随首帧重试自愈（重试只对原生返回的 -1 有意义）。首帧重试依赖的 -1 由
     * `NativeBridge.render` 原样返回，不经 [onSession]。
     */
    fun render(): Int = onSession("render", RENDER_IDLE) {
        NativeBridge.render(it, lastSurfaceWidth, lastSurfaceHeight)
    }

    /**
     * 渲染与 new_output 读取合并为单次 JNI 穿越（比两次单独调用每帧省约 0.1-0.3ms）。
     * 返回渲染计数、输出标志、本帧光标的视口相对行（光标不可见或落在视口外时为 -1）、
     * 视口最后一个有内容的行（视口全空时为 -1）、
     * surface 失效标志（true = 缓存的原生窗口已被遗弃，宿主须换新的原生窗口才能恢复
     * 渲染）与备用屏激活标志。
     *
     * 光标行与内容下沿随帧上报而非另发查询：回车把光标移到下一空行时内容下沿不变，
     * 只看内容下沿会漏掉这一行位移（光标留在键盘后面）。
     * 备用屏随每帧上报而非另发阻塞查询：输入法弹出动画期间它会翻转（用户启动
     * helix 的同时键盘正收起），查询得到的缓存必然滞后于该帧的位移计算。
     */
    fun renderWithNewOutput(): RenderResult = onSession(
        "renderWithNewOutput",
        RenderResult(
            RENDER_IDLE,
            false,
            CURSOR_ROW_NONE,
            LAST_CONTENT_ROW_NONE,
            false,
            false,
        ),
    ) {
        decodeRenderResult(
            NativeBridge.renderWithNewOutput(it, lastSurfaceWidth, lastSurfaceHeight),
        )
    }

    data class RenderResult(
        val count: Int,
        val newOutput: Boolean,
        /** 本帧光标的视口相对行（0 起，[CURSOR_ROW_NONE] = 光标不可见或落在视口外）。 */
        val cursorRow: Int,
        val lastContentRow: Int,
        val surfaceInvalidated: Boolean,
        /** 备用屏（helix/vim 等全屏 TUI）激活：输入法跟随位移须为 0，否则应用顶部被推出屏幕。 */
        val altScreenActive: Boolean,
    )

    /**
     * 回读保留的上一帧（RGBA8 像素），供窗口开孔画遮罩。
     *
     * 平台在切后台后会拆掉本应用窗口的 surface，回前台时交换链必须重建，那几十
     * 毫秒里窗口的透明开孔没有缓冲：把离开时的画面留在开孔里，用户看到的就
     * 不是闪一下。
     *
     * 尺寸取自本 Bridge 记住的 surface 尺寸（与原生回读时的累加器尺寸同源）；
     * 尺寸为 0 表示还没有挂过 surface，此时没有可遮罩的内容。
     */
    fun readCoverFrame(): CoverFrame? {
        val width = lastSurfaceWidth
        val height = lastSurfaceHeight
        if (width <= 0 || height <= 0) return null
        val pixels = NativeBridge.readCoverFrame(width, height) ?: return null
        return CoverFrame(width, height, pixels)
    }

    /** 开孔遮罩的一帧：尺寸与 RGBA8 像素（每像素 4 字节，行首对齐）。 */
    data class CoverFrame(val width: Int, val height: Int, val pixels: ByteArray)

    /**
     * 请求本会话按当前状态重推一帧；会话已销毁时返回 false。
     *
     * 用于「新会话首帧迟迟未产出」的恢复：内容去重在 VT 侧随之失效，故终端毫无变化
     * 也会推出该帧。渲染路径自身在「缓存帧属于别的会话」时也会自动索要，本入口补的是
     * 「缓存帧恰好属于本会话（帧已取走、尚未呈现）」这一情形。
     */
    fun requestRepaint(): Boolean = onSession("requestRepaint", false) {
        NativeBridge.requestRepaint(it)
    }

    /** 绑定 Android Surface 供 GPU 渲染。 */
    fun attachSurface(surface: Any, width: Int, height: Int) {
        lastSurfaceWidth = width
        lastSurfaceHeight = height
        onSession("attachWindow", Unit) { NativeBridge.attachWindow(it, surface, width, height) }
    }

    /**
     * 将调用线程挂起最多 [timeoutMs] 毫秒，或直到有新输出 / 宿主信号（先到为准），
     * 返回新的唤醒代数。
     *
     * 等待在原生条件变量上完成：PTY 读线程与 [wakeRender] 都是同一把通知，
     * 因此既保留「空闲时零唤醒」的省电语义，又让**没有输入**的后台输出立即上屏，
     * 不必等满空闲闭锁。调用方把返回值存回 `SessionEntry.wakeGeneration`，
     * 下次等待若期间已有通知则立即返回——不丢唤醒。
     */
    fun waitOutput(lastGeneration: Long, timeoutMs: Long): Long = onSession("waitOutput", lastGeneration) {
        NativeBridge.waitForOutput(it, lastGeneration, timeoutMs)
    }

    /**
     * 唤醒本会话的渲染循环：把原生唤醒代数 +1。
     *
     * 会话已销毁时静默忽略（[onSession] 契约）——渲染循环的存亡由渲染线程自身的
     * `running` 标志裁决，唤醒失败不构成错误。
     */
    fun wakeRender() {
        onSession("wakeRender", Unit) { NativeBridge.wakeRender(it) }
    }

    fun releaseGpuSurface() {
        LogUtil.debug(TAG, "releaseGpuSurface()")
        onSession("releaseGpuSurface", Unit) { NativeBridge.detachWindow(it) }
    }

    /**
     * 测试钩子：开启/关闭持续的 surface 级取纹理失败（等价于原生窗口的 BufferQueue
     * 被遗弃，实测形态是每帧都失败）。仅供仪器化用例验证 surface 失效自愈，
     * 无生产调用方。
     */
    fun setSurfaceLossInjectedForTest(injected: Boolean): Boolean =
        onSession("setSurfaceLossInjected", false) { NativeBridge.setSurfaceLossInjected(it, injected) }

    /**
     * 测试钩子：注入设备丢失（模拟器上设备不会真的被判死），驱动「宿主换窗口 →
     * attach 重建 → 画面恢复」自愈链。仅供仪器化用例，无生产调用方。
     */
    fun setDeviceLostInjectedForTest(injected: Boolean) = NativeBridge.setDeviceLostInjected(injected)

    // ── 事件 ──
    data class PollResult(
        /**
         * 本帧最后一次剪贴板写入的文本；`null` 仅表示「本帧没有写入事件」。
         * 空串是合法写入（OSC 52 清空剪贴板），必须与「无事件」区分。
         */
        val clipboard: String? = null,
        val hasClipboard: Boolean = false,
        val exit: Boolean = false,
        /** 退出码；`null` 为「原生未能取得」（`waitpid` 失败），不是退出码 0。 */
        val exitCode: Int? = null,
        val sessionId: Long = 0L,
        /** 本帧有会话收到 BEL（终端响铃）。 */
        val bell: Boolean = false,
        /** 本帧收到的 OSC 9;4 进度更新，按序；[ProgressEvent.progress] 为 null 表示清除。 */
        val progressEvents: List<ProgressEvent> = emptyList(),
        /** 本帧收到的 OSC 7501 程序状态全量快照，按序；同会话后到者覆盖先到者。 */
        val programStatusEvents: List<ProgramStatusEvent> = emptyList(),
        val clipboardReads: List<ClipboardRequest> = emptyList(),
        // 本帧见到的全部退出事件，按序。上方单槽字段只描述首个退出；
        // 同帧多余退出必须从该列表回收，否则会泄漏（原生 exit_reported 在推送时置位且不重发）。
        val exits: List<ExitInfo> = emptyList(),
    ) {
        /** 把后续轮询到的事件并入本结果，标量字段以后者为准。 */
        fun merge(later: PollResult): PollResult = PollResult(
            // 剪贴板写入按键值事件处理：后来的事件即使文本为空也必须覆盖前值，
            // 否则「先写入、后清空」在同一帧里会被合成为仍保留旧内容。
            clipboard = if (later.hasClipboard) later.clipboard else clipboard,
            hasClipboard = hasClipboard || later.hasClipboard,
            exit = exit || later.exit,
            // exitCode 与 sessionId 属于同一次（首次）退出。
            exitCode = if (later.exit && !exit) later.exitCode else exitCode,
            // sessionId 只用于退出归属：本帧首个退出获胜，后续非退出事件不得覆盖
            // 正在退出会话的 id（否则会误回收仍存活的会话）。
            sessionId = if (later.exit && !exit) later.sessionId else sessionId,
            // 响铃是「本帧发生过」的标记：任一事件带响铃即成立。
            bell = bell || later.bell,
            // 进度按到达顺序累加，后到的值覆盖先到的值。
            progressEvents = progressEvents + later.progressEvents,
            // 程序状态快照按到达顺序累加，应用时后到的全量快照覆盖先到的。
            programStatusEvents = programStatusEvents + later.programStatusEvents,
            // 请求事件累加：每个都带不同的 request_id，必须且只能分发一次。
            clipboardReads = clipboardReads + later.clipboardReads,
            exits = exits + later.exits,
        )
    }

    data class ExitInfo(
        val sessionId: Long,
        /** 同 [PollResult.exitCode]：`null` 表示码未知，不可当 0 用。 */
        val exitCode: Int?,
    )

    data class ClipboardRequest(val sessionId: Long, val requestId: Long, val selection: String = "")

    /** 一条已解码的 OSC 9;4 进度更新；[progress] 为 null 时清除该会话进度。 */
    data class ProgressEvent(val sessionId: Long, val progress: SessionProgress?)

    /** 一份 OSC 7501 程序状态全量快照；[records] 为空表示该会话状态已清除。 */
    data class ProgramStatusEvent(val sessionId: Long, val records: List<ProgramStatusRecord>)

    fun pollAll(): PollResult {
        // 每帧最多排空 MAX_EVENTS_PER_POLL 个事件，使积压在几帧内消化而非每帧只取一个。
        // 合并结果：同类以靠后的事件为准（exit 为 sticky，死会话的后续事件已陈旧）。
        var result = PollResult()
        // 有界排空：队列见空即 break；计数器具名（下划线形式需实验开关）。
        var pollAttempt = 0
        while (pollAttempt < MAX_EVENTS_PER_POLL) {
            pollAttempt += 1
            val json = NativeBridge.pollEvent() ?: break
            val parsed =
                try {
                    parseEvent(json)
                } catch (exception: IllegalArgumentException) {
                    // 解码失败（SerializationException 是 IllegalArgumentException 子类）
                    // 与字段校验失败（OSC 9;4 / 7501 的 require）都落在这里；其余异常
                    // 是程序错误，不得被当作坏事件吞掉。
                    // 只记异常类名与 JSON 长度，不记 `exception.message`（解析器会把出错的
                    // 片段带进 message，而事件 JSON 可能含剪贴板文本或 URL——见 PollEvent
                    // 的 `exceptionsWithDebugInfo = false` 脱敏约定）与 JSON 本身。
                    // 长度足以区分「空/截断」与「结构不符」，且不泄露内容。
                    LogUtil.warn(
                        TAG,
                        "pollAll: undecodable event dropped (${exception.javaClass.simpleName}, ${json.length} chars)",
                    )
                    continue
                }
            result = result.merge(parsed)
            // 遇 exit 不 break：其后排队的事件否则会滞留在原生队列中——没有其他会话会排空它们。
            // exit 在 merge 中是 sticky，继续排空无害。
        }
        return result
    }

    private fun parseEvent(json: String): PollResult = when (
        val event =
            pollEventJson.decodeFromString<PollEvent>(
                json,
            )
    ) {
        is PollEvent.Clipboard -> {
            PollResult(
                clipboard = event.text,
                hasClipboard = true,
                sessionId = event.sessionId,
            )
        }

        is PollEvent.Exit -> {
            PollResult(
                exit = true,
                exitCode = event.code,
                sessionId = event.sessionId,
                exits =
                listOf(
                    ExitInfo(
                        sessionId = event.sessionId,
                        exitCode = event.code,
                    ),
                ),
            )
        }

        is PollEvent.Bell -> {
            // sessionId 不参与：响铃无归属语义（不回收会话），只标记「这一帧响过」。
            PollResult(bell = true)
        }

        is PollEvent.Progress -> {
            PollResult(
                progressEvents =
                listOf(
                    ProgressEvent(
                        sessionId = event.sessionId,
                        progress = decodeSessionProgress(event.state, event.progress),
                    ),
                ),
            )
        }

        is PollEvent.ClipboardRead -> {
            PollResult(
                clipboardReads =
                listOf(
                    ClipboardRequest(
                        sessionId = event.sessionId,
                        requestId = event.requestId,
                        selection = event.selection,
                    ),
                ),
            )
        }

        is PollEvent.ProgramStatus -> {
            PollResult(
                programStatusEvents =
                listOf(
                    ProgramStatusEvent(
                        sessionId = event.sessionId,
                        // 在此校验：progress 越界即整条事件被 pollAll 记日志丢弃。
                        records = normalizeProgramStatusRecords(event.records),
                    ),
                ),
            )
        }

        is PollEvent.DesktopNotification -> {
            // 桌面通知走独立的队列与轮询入口（见 NativeBridge.pollNotificationEvent）：
            // 事件队列里不会出现它。此处显式空转以穷尽 when 分支——漏掉它会让
            // 编译器把「新增事件变体」变成一次构建失败，而不是一次静默丢弃。
            PollResult()
        }
    }

    // ── 主题 / 外观 ──
    // 端到端接线：只下发主题标识与 `colors.properties` 的覆盖槽，终端默认色、ANSI
    // 调色板、光标色与搜索高亮色都由原生按同一份构建期嵌入的 alacritty 主题解析并
    // 合并覆盖，故两端不可能各自持一份颜色。
    fun setTheme(themeName: String, overrides: IntArray) {
        LogUtil.debug(TAG, "setTheme: $themeName")
        onSession("setTheme", Unit) { NativeBridge.setTheme(it, themeName, overrides) }
    }

    /** 默认光标样式（`terminal-cursor-style`）；程序用 DECSCUSR 覆盖时以程序为准。 */
    fun setCursorStyle(nativeValue: Int) {
        onSession("setCursorStyle", Unit) { NativeBridge.setCursorStyle(it, nativeValue) }
    }

    fun setSystemLocale(locale: String) {
        LogUtil.debug(TAG, "setSystemLocale($locale)")
        onSession("setSystemLocale", Unit) { NativeBridge.setSystemLocale(it, locale) }
    }

    // 字体设置的应用会从 IO 协程与设置流程并发到达。去重状态与 JNI 下发必须在同一把锁内：
    // 只对缓存做 CAS 时，两个不同列表可以都下发成功，而缓存只留下先完成 CAS 的那个，
    // 此后再次设置真正生效的列表会被误判为「未变化」而跳过。
    private val extraFontPathsLock = Any()
    private var lastExtraFontPaths: List<String> = emptyList()

    fun setExtraFontPaths(paths: List<String>) {
        LogUtil.debug(TAG, "setExtraFontPaths($paths)")
        // 原生只把路径列表登记给字体枚举（不重建管线、不重分配图集）；列表未变时
        // 跳过重复的 JNI 调用与日志。缓存只能在调用成功后推进：会话尚未建立时
        // onSession 会跳过调用，提前写缓存会让这次路径再也送不到原生。
        synchronized(extraFontPathsLock) {
            if (lastExtraFontPaths == paths) return
            var delivered = false
            onSession("setExtraFontPaths", Unit) {
                NativeBridge.setExtraFontPaths(it, paths.toTypedArray())
                delivered = true
            }
            if (delivered) lastExtraFontPaths = paths
        }
    }

    private fun probeDefaultFontFile(): String? =
        defaultFontProbe.familyOf(termuxDefaultFontFile(config.home)) { loadFontFile(it) }

    /**
     * 设置字族。
     *
     * 字族是**全局**的：原生侧只落在唯一的字体管线上，与会话无关
     * （`NativeBridge.setFontFamily` 的 session_id 未被使用）。故不经会话闸：
     * 会话建立之前也必须能下发——PTY 的初始 winsize 由字体度量算出，字族若在
     * spawn 之后才落定，attach 时的一次 resize 会给 shell 发 SIGWINCH，
     * shell 重排已打印的 prompt（首屏多出一行提示符）。
     *
     * false = 原生明确未找到该字族。
     */
    fun setFontFamily(family: String): Boolean {
        LogUtil.debug(TAG, "setFontFamily($family)")
        // DESIGN 字体选择节：font.ttf 存在即默认，不复制文件，直接应用覆盖存入设置。
        val override = probeDefaultFontFile()
        return NativeBridge.setFontFamily(0L, override ?: family)
    }

    /** 字号：同样是全局量（字体管线的唯一一份），会话建立之前也须能下发。 */
    fun setFontSizeInPlace(sizeTenths: Int) {
        LogUtil.debug(TAG, "setFontSizeInPlace($sizeTenths)")
        NativeBridge.setFontSizeInPlace(0L, sizeTenths)
    }

    /** 光栅尺度（sp→px 系数）：全局量，与会话无关。 */
    fun setRasterScale(scale: Float) {
        NativeBridge.setRasterScale(0L, scale)
    }

    /**
     * 自定义字体由原生 fontdb 探测文件、注册到渲染器并返回家族名，失败返回 null。
     *
     * 原生侧是全局操作（把文件装进唯一的字体库并应用），与会话无关：会话建立
     * 之前也必须可用——`font.ttf` 覆盖的探测发生在 spawn 之前。
     */
    fun loadFontFile(path: String): String? {
        LogUtil.debug(TAG, "loadFontFile($path)")
        return NativeBridge.loadFontFile(0L, path)
    }

    // ── 输入 ──
    fun feedTerminal(data: ByteArray): Boolean = onSession("feedTerminal", false) {
        NativeBridge.feedTerminal(it, data)
        true
    }

    fun writeToPty(data: ByteArray): Boolean = onSession("writeToPty", false) {
        // 原始字节端到端：此处解码为 Java String 会把非 UTF-8 序列
        // （粘贴的 GBK/ISO-8859-1、二进制协议）替换为 U+FFFD 并破坏子进程收到的内容。
        NativeBridge.feedPty(it, data)
        onPtyWrite?.invoke()
        true
    }

    /**
     * 用 Ghostty 鼠标编码器编码鼠标事件并把转义序列写入 PTY。
     * 生成并写入序列时返回 true；关闭鼠标上报、编码失败或会话消失（事件丢弃）时返回 false。
     */
    fun encodeMouseEvent(
        pixelX: Float,
        pixelY: Float,
        action: Int,
        button: Int,
        modifiers: Int,
        cellWidth: Float,
        cellHeight: Float,
    ): Boolean {
        // 编码与写入在**同一次** `onSession` 里：两次 `onSession` 各读一遍 `sessionId`，
        // 两次之间会话被销毁并重建时，按旧会话坐标算出的转义序列会写进新会话的 PTY。
        // 与 `processKeyEvent` 同款写法。
        return onSession("encodeMouseEvent", false) { sessionId ->
            val bytes =
                NativeBridge.encodeMouseEvent(
                    sessionId,
                    pixelX,
                    pixelY,
                    action,
                    button,
                    modifiers,
                    cellWidth,
                    cellHeight,
                )
            if (bytes.isEmpty()) return@onSession false
            sendToPty(sessionId, bytes)
            onPtyWrite?.invoke()
            true
        }
    }

    /**
     * 把 `repeat` 档滚轮一次编码并写入 PTY（每档一个 press + release）。
     *
     * 触摸拖动一个事件可能滚过数行：逐档调用 [encodeMouseEvent] 会让 UI 线程按在
     * 每档一次 VT 应答上，PTY 也要被写满 2×repeat 次。合并后一次事件只有一次往返。
     * 返回是否真的写入了（上报关闭、编码失败或会话消失时为 false）。
     */
    fun encodeMouseWheel(
        pixelX: Float,
        pixelY: Float,
        button: Int,
        modifiers: Int,
        cellWidth: Float,
        cellHeight: Float,
        repeat: Int,
    ): Boolean {
        if (repeat <= 0) return false
        return onSession("encodeMouseWheel", false) { sessionId ->
            val bytes =
                NativeBridge.encodeMouseWheel(
                    sessionId,
                    pixelX,
                    pixelY,
                    button,
                    modifiers,
                    cellWidth,
                    cellHeight,
                    repeat,
                )
            if (bytes.isEmpty()) return@onSession false
            sendToPty(sessionId, bytes)
            onPtyWrite?.invoke()
            true
        }
    }

    /**
     * 远端是否启用鼠标上报（DECSET 1000/1002/1003）。
     *
     * 与 [isAltScreenActive] 同理读镜像而非查询通道：触摸拖动的每个事件都要判一次，
     * 查询会把 UI 线程按满一个查询超时，正是「滚动卡顿」的来源。
     */
    fun isMouseTrackingActive(): Boolean = onSession("mouseTrackingActive", false, NativeBridge::mouseTrackingActive)

    /**
     * 远端是否处于备用屏幕缓冲（vim/less/htop）。无锁，可在每次触摸滚动时安全调用。
     * 为真时触摸滚动必须以滚轮转义转发给远端（见 [terminal.emulator.ui.TerminalSurface] onScroll）而非滚动本地回滚。
     */
    fun isAltScreenActive(): Boolean = onSession("getAltScreenState", false, NativeBridge::getAltScreenState)

    /**
     * VT 线程已忙多久（纳秒）；0 = 空闲等待。
     *
     * 供存活看门狗判「VT 层挂起」：有工作在途却久不返回。空闲会话恒为 0，
     * 不会被误判成挂起。
     */
    fun vtBusyNanos(): Long = onSession("getVtBusyNanos", 0L, NativeBridge::getVtBusyNanos)

    /**
     * PTY 输出投递已阻塞多久（纳秒）；0 = 未在投递。
     *
     * 供存活看门狗判「输出投递阻塞」：非零且久不归零即输出交不出去，
     * 归因指向下游未消费。
     */
    fun ptySendBusyNanos(): Long = onSession("getPtySendBusyNanos", 0L, NativeBridge::getPtySendBusyNanos)

    fun processKeyEvent(keyCode: Int, modifiers: Int, action: Int, unicodeChar: Int, unshiftedChar: Int): Boolean {
        LogUtil.debug(TAG, "processKeyEvent($keyCode, $modifiers, $action)")
        // 仅 ACTION_DOWN 产生输出：onKeyDown 与 onKeyUp 都走这里，若在 UP 也写入
        // 会把每次击键写两遍（"llss"、双击 Enter、双击 Ctrl+C）。ACTION_UP 返回
        // false，交由平台默认实现（空操作）处理。
        if (action != KeyEvent.ACTION_DOWN) return false
        // 修饰位取上游 `key.Mods` 原始位（1=shift，2=ctrl，4=alt，8=super），
        // 由编码器直接消费，应用不再自行解读。
        val ctrlActive = modifiers and KeyModifiers.CTRL != 0
        // Alt/Super 在终端语义上是「加 ESC 前缀」，而本入口只处理编码器未覆盖的
        // 键码，故把这条规则折成一个布尔下发：掩码位值不必在两端各写一份。
        val metaPrefix = modifiers and (KeyModifiers.ALT or KeyModifiers.SUPER) != 0
        return onSession("processKeyEvent", false) { sessionId ->
            // 编码器按终端状态选择形态：DECCKM 下方向键走 SS3、modifyOtherKeys
            // 下 Ctrl+字母走 `CSI 27;mod;code~`、backarrow key mode 下退格发 BS
            // 而非 DEL。应用不再查询任何模式，也不再维护转义序列表。
            // 直接发送键名（keyCodeToName："Up"、"Home"…）会把这些字面文本写进
            // PTY —— 原生不解析键名，vim/less 的方向键、Home/End、PageUp/Down、
            // Delete 都会失效。
            val encoded =
                NativeBridge.encodeKeyEvent(
                    sessionId = sessionId,
                    keyCode = keyCode,
                    unicodeChar = unicodeChar,
                    unshiftedChar = unshiftedChar,
                    modifiers = modifiers,
                    action = action,
                )
            if (encoded.isNotEmpty()) {
                // 排队写：几乎全部按键走这一支，直写会让子进程不读 stdin 时冻住主线程。
                sendToPty(sessionId, encoded)
                onPtyWrite?.invoke()
                return@onSession true
            }
            // 编码器未覆盖的键码（上游没有对应的 Key，如 `KEYCODE_AT` 的 `@`
            // 实为 Shift+2）或该键不产生字节的（单独修饰键），回退到平台给出的
            // 码点直写。按 Ctrl 时绝不走此路：折叠在回退入口按 c & 0x1F 进行，
            // 会把 Ctrl+9/Ctrl+0 变成 Ctrl+Y/Ctrl+P。Ctrl+可打印键已由编码器
            // 编码或按上游规则丢弃。
            if (!ctrlActive && unicodeChar > 0 && unicodeChar != 0x7F) {
                if (!Character.isValidCodePoint(unicodeChar)) return@onSession false
                sendFallbackKey(sessionId, String(Character.toChars(unicodeChar)), metaPrefix)
                return@onSession true
            }
            // 部分输入法（Gboard 在 InputType.TYPE_NULL 下、组合输入中）发出的按键事件
            // unicodeChar == 0，尽管该键是可打印字符。回退到虚拟键盘的按键字符映射表
            // 推导字符，保证这类击键仍能到达 PTY：范围必须覆盖**整个**按键码域而非只有
            // A..Z，否则空格、数字与标点（输入法同样报告 unicodeChar=0）会被整键丢弃。
            if (!ctrlActive) {
                val derived = virtualKeyboardMap.get(keyCode, 0)
                if (derived > 0 && Character.isValidCodePoint(derived)) {
                    sendFallbackKey(sessionId, String(Character.toChars(derived)), metaPrefix)
                    return@onSession true
                }
            }
            false
        }
    }

    fun focusEvent(focused: Boolean) {
        onSession("focusEvent", Unit) { NativeBridge.focusEvent(it, focused) }
    }

    // ── 选区 ──

    /** 返回 false 表示写入被推迟（会话锁被 PTY 写入持有）：调用方保留旧快照并下一帧重试。 */
    fun setSelection(startRow: Int, startCol: Int, endRow: Int, endCol: Int, hasSelection: Boolean?): Boolean {
        // 选区由终端侧持有（引用跟踪，经 NativeBridge.setSelection 安装）：
        // VT 线程把反色烘焙进 CellData，视图侧无需维护单元格簿记。
        val active = hasSelection ?: true
        return NativeBridge.setSelection(sessionId, startRow, startCol, endRow, endCol, active)
    }

    // ── 搜索 / 回滚 ──
    // 取值类查询经 onQuery 把会话竞态异常转为缺省值，使 UI/触摸路径不崩。
    // 下方五个写入类覆写不走 onQuery：
    // 它们返回 Unit，吞掉异常等于让调用方以为写入成功——错误必须出声。
    fun clearSearchHighlights() = NativeBridge.clearSearchHighlights(sessionId)

    fun applySearchHighlights(scrollOffset: Int) = NativeBridge.applySearchHighlights(sessionId, scrollOffset)

    fun scrollbackLine(row: Int): String? = onQuery("scrollbackLine", null) {
        NativeBridge.scrollbackLine(sessionId, row)
    }

    fun scrollbackLength(): Int = onQuery("scrollbackLength", 0) { NativeBridge.scrollbackLength(sessionId) }

    /**
     * 会话**已应用**的滚动偏移（0 = 视口贴底）。
     *
     * 与 [terminal.emulator.runtime.TerminalRuntime.activeSessionScrollOffset] 的「待消费命令槽」不同：只有 VT 侧
     * 接受了本次滚动后这个值才变化，故可作为「归位已完成」的稳定判据（仪器测试用）。
     */
    fun sessionScrollOffset(): Int = onSession("sessionScrollOffset", 0) {
        NativeBridge.getSessionScrollOffset(it)
    }

    /**
     * 最近一帧的回滚长度；首帧未发布时为 -1。**绝不同步询问 VT 线程**，
     * 故可在每一帧的滚动/拖柄热路径调用。
     */
    fun renderedScrollbackLength(): Int = onQuery("renderedScrollbackLength", -1) {
        NativeBridge.getRenderedScrollbackLength(sessionId)
    }

    fun cursorViewportPacked(): Long = onQuery("cursorViewportPacked", -1L) {
        NativeBridge.getCursorViewportPacked(sessionId)
    }

    /** 最近一帧渲染取走的光标（同 [cursorViewportPacked] 的打包）；一次原子读，不等待 VT。 */
    fun renderedCursorPacked(): Long = onQuery("renderedCursorPacked", -1L) {
        NativeBridge.getRenderedCursorPacked(sessionId)
    }

    /**
     * 已**呈现**的新数据帧计数；未知会话为 -1。计数只在呈现完成后递增，故「写进 VT
     * 再等它变化」等于等到内容上屏——[renderedCursorPacked] 在取帧阶段就发布，
     * 慢帧下截图可能仍早于呈现。
     */
    fun presentedFrameSeq(): Long = onQuery("presentedFrameSeq", -1L) {
        NativeBridge.getPresentedFrameSeq(sessionId)
    }

    fun searchSetNeedle(needle: String): Int = onQuery("searchSetNeedle", 0) {
        NativeBridge.searchSetNeedle(sessionId, needle)
    }

    fun searchSelect(forward: Boolean): SearchSelection? = onQuery("searchSelect", null) {
        NativeBridge.searchSelect(sessionId, forward)?.let { flat ->
            // 长度不符即原生与 Kotlin 的打包契约已不一致：在此明确报出，
            // 不让取值落在一次无来由的 ArrayIndexOutOfBounds 上。
            require(flat.size == SEARCH_SELECTION_FIELDS) {
                "searchSelect packed ${flat.size} fields, expected $SEARCH_SELECTION_FIELDS"
            }
            SearchSelection(
                index = flat[0],
                total = flat[1],
                matched = SearchMatchRange(flat[2], flat[3], flat[4]),
            )
        }
    }

    fun setScrollOffset(offset: Int): Boolean = NativeBridge.setScrollOffset(sessionId, offset)

    fun setScrollYPx(offsetPx: Float) = NativeBridge.setScrollYPx(sessionId, offsetPx)

    fun getTerminalText(): String? = onQuery("getTerminalText", null) { NativeBridge.getTerminalText(sessionId) }

    /** 当前终端调色板（kitty `get-colors` 行格式）；查询失败时为 null。 */
    fun terminalColors(): String? = onQuery("terminalColors", null) { NativeBridge.getTerminalColors(sessionId) }

    /** 配置调色板（忽略运行期 OSC 4/10/11 覆写）；查询失败时为 null。 */
    fun configuredTerminalColors(): String? =
        onQuery("configuredTerminalColors", null) { NativeBridge.getConfiguredTerminalColors(sessionId) }

    /** 备用屏文本（回滚区或视口）；备用屏未激活时为 null。 */
    fun alternateText(scrollbackOnly: Boolean): String? =
        onQuery("alternateText", null) { NativeBridge.getAlternateText(sessionId, scrollbackOnly) }

    /** 最后一条命令的输出（OSC 133 标记界定）；无标记时为 null。 */
    fun lastCommandOutput(): String? =
        onQuery("lastCommandOutput", null) { NativeBridge.getLastCommandOutput(sessionId) }

    /**
     * 当前可见视口的文本（视口行数行；视口上滚时含回滚区露出的行）。
     *
     * 判断「某行是否看得见」用它，别用全量文本。
     */
    fun getVisibleText(): String = onQuery("getVisibleText", "") { NativeBridge.getVisibleText(sessionId).orEmpty() }

    fun selectionText(startRow: Int, startCol: Int, endRow: Int, endCol: Int): String? =
        onQuery("selectionText", null) {
            NativeBridge.selectionText(sessionId, startRow, startCol, endRow, endCol)
        }

    fun listFontFamilies(): List<String>? = onQuery("listFontFamilies", null) {
        NativeBridge.listFontFamilies()?.toList()
    }

    fun hyperlinkAt(row: Int, col: Int): String? = onQuery("hyperlinkAt", null) {
        NativeBridge.hyperlinkAt(sessionId, row, col)
    }

    // 上游选择派生：native 侧已安装选区并回传界限；unknown session 异常
    // 与其余查询方法一致转为缺省值（UI/触摸路径不崩）。
    fun selectWordAt(row: Int, col: Int): IntArray? = onQuery("selectWordAt", null) {
        NativeBridge.selectWordAt(sessionId, row, col)
    }

    fun selectAll(): IntArray? = onQuery("selectAll", null) { NativeBridge.selectAll(sessionId) }

    /** 回滚区与活动区中全部语义提示主行的绝对行号，升序；开关关闭时不发 JNI。 */
    fun semanticPromptRows(): IntArray? = if (!config.osc133SemanticPrompt) {
        null
    } else {
        onQuery("semanticPromptRows", null) {
            NativeBridge.semanticPromptRows(sessionId)
        }
    }

    /** 查询落点所属语义区段边界（不安装选区）；不可扩选时 null；开关关闭时不发 JNI。 */
    fun semanticSelectionBounds(row: Int, col: Int): IntArray? = if (!config.osc133SemanticPrompt) {
        null
    } else {
        onQuery("semanticSelectionBounds", null) {
            NativeBridge.semanticSelectionBounds(sessionId, row, col)
        }
    }

    fun wideCharTailCols(row: Int): IntArray = onQuery("wideCharTailCols", IntArray(0)) {
        NativeBridge.wideCharTailCols(sessionId, row)
    }

    fun getDefaultFontName(): String = onQuery("getDefaultFontName", "") { NativeBridge.getDefaultFontName() ?: "" }

    fun getFontInfo(): FontInfo? = onQuery("getFontInfo", null) {
        NativeBridge.getFontInfo()?.let(FontInfo::fromPacked)
    }

    companion object {
        private const val TAG = "Bridge"

        /** `searchSelect` 打包数组的字段数：[index, total, row, startCol, endCol]。 */
        private const val SEARCH_SELECTION_FIELDS = 5

        // font.ttf 覆盖探测缓存：native 每次加载都会向渲染字体库追加面，
        // 同一文件只探测一次，内容变化才重新探测。
        // 缓存必须是**进程级**：Bridge 按会话创建，挂在实例上会让每次新建会话
        // 都把同一个 font.ttf 再装一遍，重复面在进程内不可回收。
        private val defaultFontProbe = FontProbeCache()

        /**
         * 虚拟键盘的按键字符映射表：进程内取一次。
         *
         * `KeyCharacterMap.load` 每次都新建对象并走一次 `nativeLoad`，平台不缓存——
         * 原先在每次击键的回退路径上调，等于每次按键都重新加载整张映射表。
         */
        private val virtualKeyboardMap: KeyCharacterMap by lazy {
            KeyCharacterMap.load(KeyCharacterMap.VIRTUAL_KEYBOARD)
        }

        /** renderWithNewOutput 打包：光标行占 bit 33..42，该值表示光标不可见。 */
        const val CURSOR_ROW_NONE_BITS = 0x3FF

        /** renderWithNewOutput 打包：内容下沿行占 bit 43..52，该值表示视口全空。 */
        const val LAST_CONTENT_ROW_NONE_BITS = 0x3FF

        /** renderWithNewOutput 打包：bit 53 = 原生 surface 已判死，须换新的原生窗口。 */
        const val SURFACE_INVALIDATED_BIT = 1L shl 53

        /** renderWithNewOutput 打包：bit 54 = 备用屏（helix/vim 等全屏 TUI）激活。 */
        const val ALT_SCREEN_ACTIVE_BIT = 1L shl 54

        /** getCellSizePacked 打包：低 32 位是单元格宽度的 `f32` 位。 */
        internal const val LOW_32_BITS = 0xFFFFFFFFL

        /** 光标不可见（或无会话）时解码出的光标行。 */
        const val CURSOR_ROW_NONE = -1

        /** 视口全空（或无会话）时解码出的内容下沿行。 */
        const val LAST_CONTENT_ROW_NONE = -1

        /** render 缺省返回值：无可渲染的会话（未建立或已销毁），按 idle 处理。 */
        private const val RENDER_IDLE = 0

        /**
         * pollAll() 每帧最多排空的事件数，限定渲染线程开销。
         *
         * 供桌面通知排空取同值（`MAX_NOTIFICATIONS_PER_DRAIN`）：两条路径面对的都是
         * 「远端程序可无限触发」的输入，量级相同。
         */
        internal const val MAX_EVENTS_PER_POLL = 32
    }
}

/**
 * `renderWithNewOutput` 打包值 → [Bridge.RenderResult] 的纯解码。
 *
 * 顶层而非 [Bridge] 成员：解码只依赖位形，不依赖会话，故可脱离 JNI 直接以字面量
 * 测试。留在回调内联时，测试只能复述常量而测不到真实解码路径。
 */
internal fun decodeRenderResult(packed: Long): Bridge.RenderResult {
    val count = packed.toInt()
    // 仅屏蔽第 32 位：第 33..54 位承载光标行/内容下沿/失效位/备用屏位，
    // 不得泄漏到输出标志（空闲闭锁依赖该标志）。
    val newOutput = ((packed shr 32) and 0x1L) != 0L
    val cursorRow =
        ((packed shr 33) and Bridge.CURSOR_ROW_NONE_BITS.toLong()).toInt().let { raw ->
            if (raw == Bridge.CURSOR_ROW_NONE_BITS) Bridge.CURSOR_ROW_NONE else raw
        }
    val lastContentRow =
        ((packed shr 43) and Bridge.LAST_CONTENT_ROW_NONE_BITS.toLong()).toInt().let { raw ->
            if (raw == Bridge.LAST_CONTENT_ROW_NONE_BITS) Bridge.LAST_CONTENT_ROW_NONE else raw
        }
    return Bridge.RenderResult(
        count,
        newOutput,
        cursorRow,
        lastContentRow,
        (packed and Bridge.SURFACE_INVALIDATED_BIT) != 0L,
        (packed and Bridge.ALT_SCREEN_ACTIVE_BIT) != 0L,
    )
}

/**
 * `getCellSizePacked` 打包值 → (宽, 高)。顶层而非 [Bridge] 成员：解码只依赖位形，
 * 不依赖会话，故可脱离 JNI 直接以字面量测试。
 */
internal fun unpackCellSize(packed: Long): Pair<Float, Float> {
    val width = Float.fromBits((packed and Bridge.LOW_32_BITS).toInt())
    return Pair(width, Float.fromBits((packed shr 32).toInt()))
}

/**
 * `~/.termux/font.ttf` 覆盖探测的进程级缓存。
 *
 * 原生渲染字体库在进程内只有一份，装入字体会向库内追加面且不可回收，故同一
 * 路径、大小与修改时间只探测一次；并发建会话时也只装载一次。缓存若挂在
 * [Bridge] 实例上，每次新建会话都会重复装入同一文件（2026-11-19 运行日志里
 * 第二次 `loadFontFile` 即此）。
 */
internal class FontProbeCache {
    // 键与族名成对读写：方法整体同步，拆成两个字段不会出现「键已更新、族名还是旧的」。
    private var cached: Pair<String, String?>? = null

    /** 探测 [file] 的字族；文件不存在时清空缓存。 */
    @Synchronized
    fun familyOf(file: File?, loadFamily: (String) -> String?): String? {
        if (file == null) {
            cached = null
            return null
        }
        val key = "${file.absolutePath}:${file.lastModified()}:${file.length()}"
        val hit = cached
        if (hit != null && hit.first == key) return hit.second
        return loadFamily(file.absolutePath).also { cached = key to it }
    }
}
