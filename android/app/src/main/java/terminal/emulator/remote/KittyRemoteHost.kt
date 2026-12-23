package terminal.emulator.remote

// kitty Remote Control 相关的公共类型与错误。

/** 远程控制写字节时的 bracketed paste 模式，语义对齐 kitty `send-text --bracketed-paste`。 */
internal enum class KittyBracketedPaste {
    /** 原样写入，不包裹也不做粘贴编码（`disable`）。 */
    Disable,

    /** 终端模式 2004 启用时包裹，否则原样写入（`auto`）。 */
    Auto,

    /** 无视终端模式强制包裹（`enable`）。 */
    Enable,
}

/** `launch` 的结果：新窗口 id，或 `wait_for_child_to_exit` 时子进程的退出码。 */
internal sealed interface KittyLaunchOutcome {
    /** 新会话已建出，返回其窗口 id。 */
    data class Window(val windowId: Long) : KittyLaunchOutcome

    /** 子进程已退出；[exitCode] 为 null 表示退出码无从取得。 */
    data class Exited(val exitCode: Int?) : KittyLaunchOutcome
}

/** 请求/响应处理中的可预告错误：消息面向用户（kitten 会原样打印）。 */
internal class KittyRemoteException(message: String, val asyncId: String? = null) : Exception(message)

/** 一个会话（kitty 里的「window」与「tab」）在 ls 中的快照。 */
internal data class KittySession(
    val id: Long,
    val title: String,
    val cmdline: List<String>,
    val cwd: String,
    val pid: Long,
    val isFocused: Boolean,
    /** 视口行数：`scroll-window` 的页数单位按它折成行，也是 `ls` 的 `lines`。 */
    val rows: Int,
    /** 视口列数：`ls` 的 `columns`。 */
    val cols: Int,
    /** 前台进程组里的进程快照（`ls` 的 `foreground_processes`）。 */
    val foregroundProcesses: List<KittyForegroundProcess> = emptyList(),
)

/** `ls` 里 `foreground_processes` 的一项。 */
internal data class KittyForegroundProcess(val pid: Long, val cmdline: List<String>)

/**
 * 监听端依赖的后端能力。
 *
 * 生产实现由 `TerminalViewModel` 提供；测试注入假实现。所有实现必须可在任意线程调用。
 */
internal interface KittyRemoteHost {
    /** 当前全部会话（tab 序即会话列表序）。 */
    fun sessions(): List<KittySession>

    /** 当前活动会话 id；无活动会话时返回 null。 */
    fun activeSessionId(): Long?

    /** 聚焦会话并等待切换完成；激活失败返回 false。 */
    suspend fun focus(ids: List<Long>): Boolean

    /** 关闭会话并等待结果；返回成功关闭的数量。 */
    suspend fun close(ids: List<Long>): Int

    /**
     * 新建会话（`launch` / `new-window`），等待其入库。
     *
     * [waitForChildExit] 为真时（kitty `launch --wait-for-child-to-exit`）等子进程
     * 退出并返回退出码，而不是窗口 id。
     *
     * 失败抛 [KittyRemoteException]。
     */
    suspend fun launch(
        args: List<String>,
        cwd: String?,
        env: Map<String, String>,
        windowTitle: String?,
        tabTitle: String?,
        keepFocus: Boolean,
        waitForChildExit: Boolean,
    ): KittyLaunchOutcome

    /** 向会话写入文本/按键字节，按 [bracketedPaste] 决定是否用 bracketed paste 包裹。 */
    fun writeBytes(sessionId: Long, bytes: ByteArray, bracketedPaste: KittyBracketedPaste): Boolean

    /** 发送按键（如 `ctrl+a`）；返回是否有会话被处理。 */
    fun sendKeys(sessionId: Long, keys: List<String>): Boolean

    /** 按 kitty 方向按行滚动视口（正数向下/向新内容，负数向上/向历史）。 */
    fun scrollLines(sessionId: Long, lines: Int): Boolean

    /** 滚动到顶/底。 */
    fun scrollToStart(sessionId: Long): Boolean
    fun scrollToEnd(sessionId: Long): Boolean

    /**
     * 向会话子进程组发送信号（名称如 `SIGINT`）。
     *
     * 名称全部合法时逐个送达并返回是否全部成功；任一名称未知时在送达任何信号前抛
     * [KittyRemoteException]，不留下部分送达。
     */
    fun signal(sessionId: Long, signalNames: List<String>): Boolean

    /** 取文本（`get-text`）；`extent` 为 `screen|all|selection|alternate|alternate_scrollback`。 */
    fun text(sessionId: Long, extent: String): String

    /**
     * 指定窗口（`null` 取活动会话）的实际调色板，按 kitty `get-colors` 的输出格式
     * （`key #rrggbb` 行）；[configured] 为真时只回配置色、忽略窗口。
     */
    fun colors(sessionId: Long?, configured: Boolean): String
}
