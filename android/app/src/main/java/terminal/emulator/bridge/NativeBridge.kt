package terminal.emulator.bridge

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import androidx.core.graphics.createBitmap
import androidx.core.graphics.get
import terminal.emulator.runtime.LogUtil
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.CountDownLatch

/**
 * 原生库的类初始化是否已经开始。
 *
 * 它必须是**文件级**属性：通过 `NativeBridge.xxx` 访问同一个闩会在主线程上触发
 * 类初始化，恰好把装载拉回主线程。`TerminalApp` 等这个闩，保证
 * `native-preload` 线程先进入 [NativeBridge] 的 `init`，主线程随后才可能触碰它。
 */
internal val nativeClassInitStarted = CountDownLatch(1)

/**
 * 宿主告知的适配器功耗偏好：`0` = 不排序、`1` = 省电、`2` = 高性能。
 *
 * 它 MUST 在原生库装载**之前**写入：[NativeBridge] 的类初始化在装载成功后立即
 * 把它交给原生侧，故由 JVM 的类初始化顺序保证「偏好先于任何 native 调用」。
 * 若改在装载之后由别的线程上报，就与「首个 native 调用可能已经初始化了 GPU」
 * 形成竞态——适配器只在初始化时选一次，那时偏好还没到就再也改不了。
 */
@Volatile internal var hostPowerPreference: Int = 0

/**
 * 到原生 Rust 终端引擎（`native.so`）的 JNI 桥接，全部为直接 `external fun` 导出，无 JNA、无线路编码。
 *
 * 会话流程：[initSession] 创建 → [feedPty]/[encodeKeyText] 送输入 → 每帧 [pollEvent] 排空事件 → [destroySession] 销毁。
 * 渲染流程：[attachWindow] 传入 Surface 指针，[detachWindow] 在 Surface 销毁时解绑，[resize] 更新尺寸。
 */
object NativeBridge {
    private const val TAG = "NativeBridge"

    /**
     * 触发类初始化（也就是装载原生库）的那条线程的名字。
     *
     * 装载要读整个 `.so`，落在首帧前的主线程上会拖慢冷启动（debug 构建实测
     * 471ms，StrictMode 记为 `DiskReadViolation`），故预装载线程来触碰。
     * 记录它是为了让崩溃日志能回答「库是在哪条线程上装的」，
     * 并由仪器测试钉住「不得落在主线程」。
     */
    @Volatile
    @JvmStatic
    var loaderThreadName: String? = null
        private set

    init {
        loaderThreadName = Thread.currentThread().name
        // 先宣告「装载已在本线程开始」，再读 .so：等待方只等这一次调度，
        // 不替主线程等完整个装载。
        nativeClassInitStarted.countDown()
        try {
            System.loadLibrary("native")
            LogUtil.info(
                TAG,
                "Native library loaded: native on $loaderThreadName" +
                    resolvedLibraryPath()?.let { ", path=$it" }.orEmpty(),
            )
            // 偏好紧接装载之后交给原生侧：适配器只在 GPU 初始化时选一次，那时
            // 偏好必须已经就位（见 hostPowerPreference 的说明）。
            setPowerPreference(hostPowerPreference)
        } catch (exception: UnsatisfiedLinkError) {
            LogUtil.error(TAG, "Failed to load native library: ${exception.message}")
        }
    }

    /** 实际解析到的 `libnative.so` 路径（从 `/proc/self/maps` 取值），读不到返回 null。 */
    private fun resolvedLibraryPath(): String? {
        val line = try {
            File("/proc/self/maps").readLines().firstOrNull { it.contains("libnative.so") }
        } catch (_: IOException) {
            return null
        } catch (_: SecurityException) {
            return null
        }
        return line?.substringAfterLast(' ')?.takeIf { it.isNotEmpty() }
    }

    /**
     * 冷启动预热：调用方 MUST 在后台线程触碰本对象，使 [System.loadLibrary] 的数百毫秒
     * 磁盘 I/O 与首帧前的启动工作并行（debug 构建实测 471ms，StrictMode 记为
     * `DiskReadViolation`）。装载由本类的类初始化完成，本函数只是那样的触碰点；
     * 主线程之后首次调用任一 native 方法时只等剩余装载时间。
     *
     * 在主线程调用等于把装载挪到更早，仍串行阻塞首帧，故不提供主线程入口。
     */
    fun warmUp() {
        // 触碰即触发类初始化（`init` 块里的 loadLibrary）；无需其他动作。
    }

    // ── 会话生命周期 ──

    /** 新建终端会话，返回会话 ID（0 表示失败）；JNI 签名对齐原生 init_session，参数不可合并。 */
    @JvmStatic
    external fun initSession(
        rows: Int,
        cols: Int,
        shell: String,
        home: String,
        workingDirectory: String,
        prefix: String,
        scrollbackLines: Int,
        kittyListenOn: String,
        kittyWindowId: Long,
        extraEnv: String,
    ): Long

    /** 会话 shell 子进程的 pid；未知会话抛 `IllegalStateException`。 */
    @JvmStatic external fun sessionChildPid(sessionId: Long): Long

    /** 向会话 shell 进程组发送信号；未知会话抛 `IllegalStateException`，返回是否送达。 */
    @JvmStatic external fun sessionSignal(sessionId: Long, signal: Int): Boolean

    /** 会话前台进程组 id（`ls` 的 `foreground_processes`）；无前台作业或未知会话时为 -1。 */
    @JvmStatic external fun sessionForegroundProcessGroup(sessionId: Long): Int

    /** 当前终端调色板（kitty `get-colors` 的 `key #rrggbb` 行格式）；查询失败返回 null。 */
    @JvmStatic external fun getTerminalColors(sessionId: Long): String?

    /** 配置调色板（忽略运行期 OSC 4/10/11 覆写）；查询失败返回 null。 */
    @JvmStatic external fun getConfiguredTerminalColors(sessionId: Long): String?

    /** 备用屏文本（[scrollbackOnly] 为真取回滚区）；备用屏未激活或查询失败返回 null。 */
    @JvmStatic external fun getAlternateText(sessionId: Long, scrollbackOnly: Boolean): String?

    /** 最后一条命令的输出（OSC 133 标记界定）；无标记或查询失败返回 null。 */
    @JvmStatic external fun getLastCommandOutput(sessionId: Long): String?

    /** 按 ID 销毁会话，成功返回 true。 */
    @JvmStatic external fun destroySession(sessionId: Long): Boolean

    /** 切换当前会话，会话存在返回 true。 */
    @JvmStatic external fun switchSession(sessionId: Long): Boolean

    /**
     * 按传入顺序返回各会话的终端标题；未知会话对应元素为 null。
     *
     * 标题来自 OSC 0/2，缺失时以 OSC 7 的 `file://` pwd 回退并把会话 home 前缀
     * 折叠为 `~`（与 [getTitle] 同一原生实现）。
     *
     * 会话列表刷新原本逐会话各发一次 [getTitle]：N 个会话就是 N 次同步往返。
     */
    @JvmStatic external fun getSessionTitles(sessionIds: LongArray): Array<String?>?

    /** 活跃会话 ID；数组为空即无会话。 */
    @JvmStatic external fun listSessions(): LongArray

    // ── 终端输入输出 ──

    /** 调整指定会话尺寸。 */
    @JvmStatic external fun resize(sessionId: Long, rows: Int, cols: Int)

    /**
     * 更新 PTY winsize 的像素字段（ws_xpixel/ws_ypixel）而保持 rows/cols 不变。
     * 感知像素的程序（icat、全屏 TUI）经 TIOCGWINSZ 读取该尺寸。
     */
    @JvmStatic external fun setPixelSize(sessionId: Long, widthPx: Int, heightPx: Int)

    /** 向 PTY 写入原始字节（二进制安全，不做 UTF-8 转码）。 */
    @JvmStatic external fun feedPty(sessionId: Long, data: ByteArray)

    /** 字节直接送入 VT 解析器而非 PTY，仅测试用：注入需由终端解析、而非被 shell 回显的转义序列（OSC 8 链接、DECSET）。 */
    @JvmStatic external fun feedTerminal(sessionId: Long, data: ByteArray)

    /**
     * 编码器未覆盖的键码所对应码点的终端字节，`metaPrefix` 为真时带 ESC 前缀（Alt/Super）。
     *
     * 只在 [terminal.emulator.input.KeyModifiers] 之外的回退分支调用（上游
     * `key::Key` 没有对应键，如 `KEYCODE_AT` 的 `@` 实为 Shift+2）。纯编码，不碰会话
     * 也不写 PTY——写入由 [Bridge] 交给既有的按键写入队列，与其余按键同一条有序出口。
     */
    @JvmStatic external fun encodeKeyText(key: String, metaPrefix: Boolean): ByteArray

    /**
     * 用 Ghostty 鼠标编码器把鼠标事件编码为终端转义序列（按应用的 DECSET 选择 SGR/X10/UTF-8）。
     * 坐标为 Surface 像素，cellWidth/cellHeight 为实时单元格尺寸；关闭鼠标上报或编码失败时返回空数组。
     * `modifiers` 取上游 `key.Mods` 原始位（见 [terminal.emulator.input.KeyModifiers.ghosttyMods]），
     * 原生以 `Mods::from_bits_retain` 直接消费：Shift/Ctrl 点击必须与普通左键可区分。
     */
    @JvmStatic
    external fun encodeMouseEvent(
        sessionId: Long,
        pixelX: Float,
        pixelY: Float,
        action: Int,
        button: Int,
        modifiers: Int,
        cellWidth: Float,
        cellHeight: Float,
    ): ByteArray

    /**
     * 把 `repeat` 档滚轮一次编码成 press+release 串（每档一对）。
     *
     * 触摸拖动一个事件可能滚过数行，逐档调用 [encodeMouseEvent] 会把 UI 线程按在
     * 每档一次 VT 应答上；合并后每次事件只有一次往返，PTY 也只写一次。
     * `button` 3 为向上（更旧）、4 为向下（更新）；上报未启用时返回空数组。
     */
    @JvmStatic
    external fun encodeMouseWheel(
        sessionId: Long,
        pixelX: Float,
        pixelY: Float,
        button: Int,
        modifiers: Int,
        cellWidth: Float,
        cellHeight: Float,
        repeat: Int,
    ): ByteArray

    /**
     * 远端是否启用鼠标上报（DECSET 1000/1002/1003）。
     *
     * 读 VT 线程每帧维护的镜像，没有查询往返：触摸拖动的每个事件都要判一次，
     * 走查询通道会把 UI 线程按满一个查询超时。
     */
    @JvmStatic
    external fun mouseTrackingActive(sessionId: Long): Boolean

    /**
     * 用 Ghostty 键编码器把按键事件编码为终端转义序列。
     *
     * DECCKM、modifyOtherKeys、kitty 键盘协议、backarrow key mode 等模式全部由编码器
     * 从终端状态读取，调用方不再查询任何模式。`keyCode` 是 Android 键码，
     * `unicodeChar`/`unshiftedChar` 是 KeyEvent 的码点（0 = 无字符）；
     * `modifiers` 取上游 `key.Mods` 原始位（见 [terminal.emulator.input.KeyModifiers]）。
     *
     * 未收录的键码、不产生序列的键（单独的修饰键）与编码失败都返回空数组；
     * 调用方据此回退到按键文本，不静默丢弃按键。
     */
    @JvmStatic
    external fun encodeKeyEvent(
        sessionId: Long,
        keyCode: Int,
        unicodeChar: Int,
        unshiftedChar: Int,
        modifiers: Int,
        action: Int,
    ): ByteArray

    /**
     * 远端是否处于备用屏幕缓冲（vim/less/htop）。由 Rust VT 线程维护的无锁镜像，
     * 可在每次触摸滚动时安全调用：备用屏下滚动以滚轮转义转发给远端而非本地回滚。
     */
    @JvmStatic external fun getAltScreenState(sessionId: Long): Boolean

    /**
     * VT 线程已忙多久（纳秒）；0 = 空闲等待。
     *
     * 读的是 Rust 侧原子忙标记，不取会话锁。返回的是**时长**而不是时刻：忙标记
     * 存 Rust 单调时钟的读数，与 JVM 的 `System.nanoTime()` 基准不同，跨边界相减
     * 得到的时长没有意义，故差值在 Rust 侧算完再交给 Kotlin。
     *
     * 空闲会话恒为 0——按「一段时间没有进展」判定挂起会把空闲 shell 判死。
     */
    @JvmStatic external fun getVtBusyNanos(sessionId: Long): Long

    /**
     * PTY 输出投递已阻塞多久（纳秒）；0 = 未在投递。
     *
     * 非零且久不归零即「输出已读出却交不出去」——归因指向下游（VT 线程）未消费，
     * 而不是读取线程卡死（读取线程空闲时阻塞在 `read()`，与卡死不可区分）。
     */
    @JvmStatic external fun getPtySendBusyNanos(sessionId: Long): Long

    /** 将窗口焦点变化转发给会话，使子进程收到 DECSET 1004 焦点上报（`\x1b[I` / `\x1b[O`）。 */
    @JvmStatic external fun focusEvent(sessionId: Long, focused: Boolean): Boolean

    /**
     * 上报应用前后台（Activity onStart/onStop）给原生侧 mode 2033 可见性报告：
     * 切后台全部会话确知不可见，回前台仅活跃会话确知可见。分屏仍是 onStart，
     * 不会误报不可见；失焦也不走这里。
     */
    @JvmStatic external fun setAppForeground(foreground: Boolean)

    /**
     * 回复 OSC 52 剪贴板读取请求。每个请求必须且只能回复一次，同一请求 ID 的重复回复是原生空操作。
     * `text` 为 null 表示读取失败：原生据此不写回应答（空串会被远端当成用户清空了剪贴板）。
     */
    @JvmStatic external fun clipboardResult(sessionId: Long, requestId: Long, text: String?)

    // ── 事件 ──

    /**
     * 轮询事件队列，返回 JSON 编码的事件或 null；每帧在协程中调用一次（约 16ms）。
     *
     * 事件 JSON 格式（serde internal tag，snake_case）：
     * {"event":"clipboard","session_id":1,"text":"copied text"}
     * {"event":"exit","session_id":1,"code":0}
     */
    @JvmStatic external fun pollEvent(): String?

    /**
     * 轮询桌面通知队列，返回 JSON 编码的通知事件或 null；无通知时为 null。
     *
     * 与 [pollEvent] 分开：通知队列独立于事件队列，后台期间只有会话推进泵在跑，
     * 它要取得到通知（否则通知要等用户回到应用才出现），却不得取走退出事件。
     *
     * 事件 JSON 格式：
     * {"event":"desktop_notification","session_id":1,"title":"","body":"build done"}
     */
    @JvmStatic external fun pollNotificationEvent(): String?

    // ── 渲染唤醒 ──

    /**
     * 渲染循环的驻留点：等新输出或任意唤醒信号，返回新的唤醒代数。
     *
     * 传入上一次拿到的代数；期间若已发生通知则立即返回，故「查完信号再进场」
     * 与通知竞争时也不会丢唤醒。[timeoutMillis] 为 0 表示只取当前代数、不等待。
     */
    @JvmStatic external fun waitForOutput(sessionId: Long, lastGeneration: Long, timeoutMillis: Long): Long

    /**
     * 唤醒指定会话的渲染循环（vsync、输入、滚动、选区等所有宿主侧信号）。
     *
     * 只是把原生唤醒代数 +1 并 `notify_all`，不触碰会话锁。
     */
    @JvmStatic external fun wakeRender(sessionId: Long)

    // ── Surface ──

    /** 绑定 Android Surface 供 GPU 渲染，原生侧据此 ANativeWindow 指针创建 wgpu surface。 */
    @JvmStatic external fun attachWindow(sessionId: Long, surface: Any, width: Int, height: Int)

    /** 解绑当前 Surface。 */
    @JvmStatic external fun detachWindow(sessionId: Long)

    /**
     * 回读保留的上一帧（RGBA8 像素），供窗口开孔画遮罩。
     *
     * 平台在切后台后会拆掉本应用窗口的 surface（转场动画结束后立即拆除），
     * SurfaceView 的 surface 随之被拆；回前台时交换链必须重建，那几十毫秒里
     * 窗口的透明开孔没有缓冲——把离开时的画面留在开孔里，用户看到的就不是闪一下。
     *
     * [width]/[height] 是期望的尺寸（surface 尺寸）：与回读结果不符即放弃遮罩，
     * 宁可让开孔是平底色，也不要画错内容。
     *
     * 返回 null 表示没有可遮罩的内容（没有累加器、格式不是 RGBA8、回读失败或超时）。
     */
    @JvmStatic external fun readCoverFrame(width: Int, height: Int): ByteArray?

    /** 经 CellData 快路径渲染一帧：1 已输出，0 空闲，-1 出错。 */
    @JvmStatic external fun render(sessionId: Long, width: Int, height: Int): Int

    /**
     * 渲染与 new_output 读取合并为单次 JNI 穿越，返回打包的 `Long`：
     * bit 0..31 为渲染计数，bit 32 为 new_output 标志，bit 33..42 为本帧光标的视口相对行
     * （0x3FF 表示光标不可见或落在视口外），bit 43..52 为视口最后一个有内容的行
     * （0x3FF 表示视口全空），bit 53 为 surface 已判死，bit 54 为备用屏激活。
     * 解码见 `Bridge.renderWithNewOutput`。
     */
    @JvmStatic external fun renderWithNewOutput(sessionId: Long, width: Int, height: Int): Long

    /**
     * 请求指定会话按当前状态重推一帧；会话未知返回 false。
     *
     * 原生侧的渲染路径在「缓存帧属于别的会话」时也会自动索要重推；本入口供宿主在
     * 「新会话首帧迟迟未产出」时补一次索要——内容去重在 VT 侧随之失效，故终端毫无
     * 变化也会推出该帧。
     */
    @JvmStatic external fun requestRepaint(sessionId: Long): Boolean

    // ── 用户输入回调 ──

    // ── 原生查询导出 ──

    /**
     * 会话的终端标题：OSC 0/2 优先；缺失时用 OSC 7 的 `file://` pwd 回退，
     * 并把会话 home 前缀折叠为 `~`（home 取创建会话时解析的值）。pwd 不是
     * `file://` URI 时保留空标题，不编造回退值。
     *
     * 会话未知时抛 `IllegalStateException`（会话竞态），不返回 null——调用方要能区分
     * 「没有标题」与「会话没了」。会话列表按批量查询 [getSessionTitles] 取回全部标题，
     * 本导出供单会话场景与仪器测试使用。
     */
    @JvmStatic external fun getTitle(sessionId: Long): String?

    /** 会话的回滚行数。 */
    @JvmStatic external fun scrollbackLength(sessionId: Long): Int

    /**
     * 最近一帧的回滚长度：与屏幕上这一帧同源，只读一次原子量。
     * 首帧尚未取走时为 -1；未知会话抛异常。
     */
    @JvmStatic external fun getRenderedScrollbackLength(sessionId: Long): Int

    /** 会话已应用的滚动偏移（0 = 视口贴底）；未知会话抛 `IllegalStateException`。 */
    @JvmStatic external fun getSessionScrollOffset(sessionId: Long): Int

    /** 某一行的文本（已去除尾部空白），空行返回 null。row 为绝对行号。 */
    @JvmStatic external fun scrollbackLine(sessionId: Long, row: Int): String?

    /** 光标视口位置，打包为 `(y << 32) | x`，隐藏时为 -1。**当前真值**，代价是一次同步 VT 查询。 */
    @JvmStatic external fun getCursorViewportPacked(sessionId: Long): Long

    /**
     * **最近一帧**渲染取走的光标视口位置，打包同 [getCursorViewportPacked]；首帧取走之前为 -1。
     * 一次原子读，不等待 VT——逐键的热路径（输入法锚点上报）用它。
     */
    @JvmStatic external fun getRenderedCursorPacked(sessionId: Long): Long

    /**
     * 已**呈现**的新数据帧计数（0 起）；未知会话抛异常，首次呈现前为 0。
     * 一次原子读，不等待 VT。
     */
    @JvmStatic external fun getPresentedFrameSeq(sessionId: Long): Long

    /** 可视区与回滚文本以换行连接。 */
    @JvmStatic external fun getTerminalText(sessionId: Long): String?

    /** 仅可见视口的文本，每行以换行连接；代价随网格面积走，不随回滚深度走。 */
    @JvmStatic external fun getVisibleText(sessionId: Long): String?

    /**
     * 用 Ghostty 原生格式化器提取选中文本：软换行处不插入 '\n' 并去除尾部空白，
     * 与 termux 的 TerminalBuffer.getSelectedText 同为换行感知语义。坐标为绝对网格行列
     * （0 = 回滚顶部）；会话不存在抛 `IllegalStateException`，无选区或取文失败返回空串。
     */
    @JvmStatic
    external fun selectionText(sessionId: Long, startRow: Int, startCol: Int, endRow: Int, endCol: Int): String?

    /**
     * 上游 select_word：派生并安装落点词选区，回传有序界限
     * `[startRow, startCol, endRow, endCol]`（绝对网格坐标，0 = 回滚顶部）；落点无可选词或查询失败返回
     * null，会话不存在抛 `IllegalStateException`。
     */
    @JvmStatic external fun selectWordAt(sessionId: Long, row: Int, col: Int): IntArray?

    /** 上游 select_all：全部内容派生并安装（界限不含尾部空行/空列），回传与失败语义同 [selectWordAt]。 */
    @JvmStatic external fun selectAll(sessionId: Long): IntArray?

    /** 回滚区与活动区中全部语义提示主行（OSC 133）的绝对行号，升序；备用屏恒为空，会话不存在抛 `IllegalStateException`。 */
    @JvmStatic external fun semanticPromptRows(sessionId: Long): IntArray?

    /**
     * 查询落点所属语义区段边界（不安装选区），回传格式与失败语义同 [selectWordAt]。
     */
    @JvmStatic external fun semanticSelectionBounds(sessionId: Long, row: Int, col: Int): IntArray?

    /** 网格单元格处的 OSC 8 超链接 URI（row 0 = 回滚顶部），无则返回 null。 */
    @JvmStatic external fun hyperlinkAt(sessionId: Long, row: Int, col: Int): String?

    /**
     * 该行中作为宽字符后半格（`SpacerTail`）的列号，升序；无宽字符或查询失败时为空数组，
     * 会话不存在抛 `IllegalStateException`。
     */
    @JvmStatic external fun wideCharTailCols(sessionId: Long, row: Int): IntArray

    /**
     * 设置搜索 needle 并同步跑完搜索，返回命中总数。
     * 上游 `search::Search` 承担匹配、软换行跨行与增量同步；ASCII 字母不区分大小写，
     * 无区分大小写开关。超时、断连返回 0；会话不存在抛 `IllegalStateException`（会话竞态）。
     */
    @JvmStatic
    external fun searchSetNeedle(sessionId: Long, needle: String): Int

    /**
     * 选中下一个（`forward = true`，朝更旧内容）或上一个命中，返回
     * `[序号, 总数, 行, 起始列, 结束列]`；无命中、超时、断连返回 null；
     * 会话不存在抛 `IllegalStateException`（会话竞态）。
     * 行号是绝对网格行（0 = 回滚顶部）；上游不移动视口，居中由视图侧完成。
     */
    @JvmStatic
    external fun searchSelect(sessionId: Long, forward: Boolean): IntArray?

    /** 字体库族名列表（fonts.xml 声明的文件集 + 用户投放目录）。 */
    @JvmStatic external fun listFontFamilies(): Array<String>?

    /** 默认字体家族名。 */
    @JvmStatic external fun getDefaultFontName(): String?

    /** 搜索查询串长度上限：原生为唯一真源，UI 据此截断输入。 */
    @JvmStatic external fun searchQueryMaxChars(): Int

    /**
     * 原生接受的光栅缩放（sp→px 系数）区间 `[min, max]`：原生为唯一真源。
     *
     * Kotlin MUST NOT 自带一份副本——它与原生 `setRasterScale` 的守卫一旦漂移，
     * 字号上界（`SettingsRepository.fontSizeMaxSp` 以该系数为分母）就会用被原生
     * 拒收的系数算出，重新出现「设置条范围与实际可设置范围不一致」。
     */
    @JvmStatic external fun getRasterScaleRange(): FloatArray?

    /** 字体信息打包字节（布局见 `FontInfo.fromPacked`），渲染器未初始化时为 null。 */
    @JvmStatic external fun getFontInfo(): ByteArray?

    /**
     * 用 Android Skia 光栅化一个 COLR v1 字形。
     *
     * 返回小端 `width/height/left/top` 四个 i32，后接等尺寸 RGBA 像素；无法光栅化时
     * 返回 null。只服务原生 Swash 不支持的 COLR v1，不参与普通字体或逐帧渲染。
     */
    @JvmStatic
    fun rasterizeColrGlyph(path: String, faceIndex: Int, codePoint: Int, sizePx: Float): ByteArray? {
        if (faceIndex != 0 || sizePx <= 0f || !File(path).isFile) return null
        return try {
            val typeface = Typeface.createFromFile(path)
            if (typeface == Typeface.DEFAULT) {
                LogUtil.warn(TAG, "COLR v1: unable to load font")
                return null
            }
            val paint =
                Paint(Paint.ANTI_ALIAS_FLAG).apply {
                    this.typeface = typeface
                    textSize = sizePx
                    color = Color.WHITE
                }
            val side = (sizePx * 2).toInt().coerceAtLeast(8)
            val bitmap = createBitmap(side, side, Bitmap.Config.ARGB_8888)
            val baseline = -paint.fontMetrics.ascent.toInt()
            Canvas(bitmap).drawText(String(Character.toChars(codePoint)), 0f, baseline.toFloat(), paint)

            var minX = side
            var minY = side
            var maxX = -1
            var maxY = -1
            for (pixelY in 0 until side) {
                for (pixelX in 0 until side) {
                    if (Color.alpha(bitmap[pixelX, pixelY]) != 0) {
                        minX = minOf(minX, pixelX)
                        minY = minOf(minY, pixelY)
                        maxX = maxOf(maxX, pixelX)
                        maxY = maxOf(maxY, pixelY)
                    }
                }
            }
            if (maxX < 0) return null

            val width = maxX - minX + 1
            val height = maxY - minY + 1
            val packed =
                ByteBuffer.allocate(16 + width * height * 4)
                    .order(ByteOrder.LITTLE_ENDIAN)
            packed.putInt(width)
            packed.putInt(height)
            packed.putInt(minX)
            packed.putInt(baseline - minY)
            for (pixelY in minY..maxY) {
                for (pixelX in minX..maxX) {
                    val pixel = bitmap[pixelX, pixelY]
                    packed.put(Color.red(pixel).toByte())
                    packed.put(Color.green(pixel).toByte())
                    packed.put(Color.blue(pixel).toByte())
                    packed.put(Color.alpha(pixel).toByte())
                }
            }
            packed.array()
        } catch (exception: RuntimeException) {
            LogUtil.warn(TAG, "COLR v1 rasterization failed (${exception.javaClass.simpleName})")
            null
        }
    }

    /**
     * 推进全部会话的终端状态（输出灌入 VT、收割 VT 副作用、事件入队），但不消费事件。
     *
     * 渲染暂停（切后台、Surface 销毁）时渲染线程停止，[pollEvent] 无人调用；若此时
     * 也无人推进会话，有界输出通道会填满 → 读线程阻塞 → PTY 内核缓冲填满 → 后台
     * 作业停摆。本调用维持推进而不取走事件，故后台期间的剪贴板、退出等事件仍留在
     * 队列中，渲染恢复后由 [pollEvent] 正常派发。
     */
    @JvmStatic external fun pumpSessions()

    /** 清除渲染器的搜索高亮。 */
    @JvmStatic external fun clearSearchHighlights(sessionId: Long)

    /**
     * 把当前搜索的视口命中写入渲染态（下一帧绘制）。
     *
     * 命中区间、选中态与高亮色（当前命中用主题前景色、其余用主题选区色）都由原生
     * 按当前主题给出；本调用只提供视口滚动偏移（0 表示贴底）。
     */
    @JvmStatic
    external fun applySearchHighlights(sessionId: Long, scrollOffset: Int)

    /**
     * 设置当前文本选区（绝对网格行列，0 = 回滚顶部）；高亮颜色由终端侧按主题调色板烘焙，本通道不传颜色参数。
     */
    @JvmStatic
    external fun setSelection(
        sessionId: Long,
        startRow: Int,
        startCol: Int,
        endRow: Int,
        endCol: Int,
        hasSelection: Boolean,
    ): Boolean

    /** RIS 全重置当前会话：恢复终端初始状态并清空回滚（侧边面板“重置终端”按钮）。 */
    @JvmStatic external fun resetTerminal(sessionId: Long)

    /**
     * 按标识应用主题：调色板真源在原生，Kotlin 只传设置里存的标识。
     *
     * [overrides] 是 `~/.termux/colors.properties` 的覆盖通道：19 个槽位（背景、前景、
     * 光标、16 个 ANSI 色），负值表示该槽沿用主题原色。合并在原生侧做一次，故终端
     * 默认色、ANSI 调色板、光标色与搜索高亮色全都取自同一份调色板。
     */
    @JvmStatic
    external fun setTheme(sessionId: Long, themeName: String, overrides: IntArray)

    /**
     * 设置会话的默认光标样式（`termux.properties` 的 `terminal-cursor-style`）。
     *
     * `style` 取 [terminal.emulator.settings.TerminalCursorStyle.nativeValue]：0 方块、
     * 1 竖线、2 下划线；越界抛 `IllegalArgumentException`。
     * 只是默认值——程序用 DECSCUSR 指定过样式时以程序为准。
     */
    @JvmStatic
    external fun setCursorStyle(sessionId: Long, style: Int)

    /**
     * 用上游 `paste::encode` 处理粘贴/远程写入字节。[mode]：0 按终端模式 2004
     * 活体状态编码（剪贴板）；1 强制 bracketed 包裹（send-text enable）；3 仅模式
     * 2004 启用时包裹，否则原样透传（send-text auto）。会话未知、模式非法或编码
     * 失败返回空数组（本次写入被丢弃）；JVM 拷贝失败抛异常并返回 null。
     */
    @JvmStatic
    external fun encodePaste(sessionId: Long, data: ByteArray, mode: Int): ByteArray?

    /**
     * 主题目录与全部调色板的一次性打包：`u16` 主题数（小端）后跟逐条
     * 「标志 + 名称长度 + 名称 + 54 字节颜色」，顺序即设置界面展示顺序
     * （深底在前、日间在后）。标志 bit0 默认深色、bit1 默认浅色。
     *
     * 单源在 Rust 侧（构建期嵌入的 alacritty 主题）；分配失败返回 null。
     * 取代逐个标识取调色板：一次同步调用即取回全部主题。
     */
    @JvmStatic external fun getThemeCatalog(): ByteArray?

    /**
     * 暂停/恢复渲染器。标志挂在唯一的全局渲染器上，与会话无关。
     */
    @JvmStatic
    external fun setRenderPaused(paused: Boolean)

    /**
     * 测试钩子：开启/关闭持续的 surface 级取纹理失败（等价于 BufferQueue 被遗弃）。
     * 仅供仪器化用例验证自愈路径，无生产调用方；关闭后立刻恢复真实取纹理。
     */
    @JvmStatic
    external fun setSurfaceLossInjected(sessionId: Long, injected: Boolean): Boolean

    /** 测试钩子：注入/清除设备丢失（见 `Bridge.setDeviceLostInjectedForTest`）。 */
    @JvmStatic
    external fun setDeviceLostInjected(injected: Boolean)

    @JvmStatic
    external fun setFontFamily(sessionId: Long, family: String): Boolean

    @JvmStatic
    external fun setFontSizeInPlace(sessionId: Long, sizeTenths: Int)

    /** 设置字形光栅化缩放（设备像素密度），保证文字清晰。 */
    @JvmStatic
    external fun setRasterScale(sessionId: Long, scale: Float)

    @JvmStatic
    external fun loadFontFile(sessionId: Long, path: String): String?

    @JvmStatic
    external fun setSystemLocale(sessionId: Long, locale: String)

    @JvmStatic
    external fun setExtraFontPaths(sessionId: Long, paths: Array<String>)

    /**
     * 单元格宽高，打包为一个 `Long`：低 32 位宽度、高 32 位高度的 `f32` 位。
     * 宽高一并取回——两者只可能被同一处消费，分两次查询只是多一次往返。
     */
    @JvmStatic
    external fun getCellSizePacked(): Long

    @JvmStatic
    external fun getGridRowsColsPacked(sessionId: Long): Long

    @JvmStatic
    external fun setScrollOffset(sessionId: Long, offset: Int): Boolean

    @JvmStatic
    external fun setScrollYPx(sessionId: Long, offsetPx: Float)

    /** 后台预热渲染器与字体库（spawn 后调用，不阻塞）；正常路径上 spawn 前的网格计算已完成初始化，此处是幂等重试。 */
    @JvmStatic external fun prefetchRenderState()

    /**
     * 告知适配器功耗偏好：`0` = 不排序、`1` = 省电（偏好集成显卡）、`2` = 高性能（偏好独显）。
     *
     * 必须在 GPU 初始化之前调用：适配器只在初始化时选一次，之后改偏好不会换适配器。
     */
    @JvmStatic external fun setPowerPreference(preference: Int)

    /**
     * 设置原生日志等级：Android 优先级（`2` = VERBOSE … `6` = ERROR，
     * `Int.MAX_VALUE` 表示关闭）。
     *
     * 与 `LogUtil` 的等级是同一个值，两边必须同时设置，否则会出现
     * 「原生日志照刷、Kotlin 日志已静默」的半截状态。
     */
    @JvmStatic external fun setLogLevel(priority: Int)
}

/** 搜索查询串长度上限：保留桥接层边界，原生失败原样上抛。 */
internal fun searchQueryMaxChars(): Int = NativeBridge.searchQueryMaxChars()
