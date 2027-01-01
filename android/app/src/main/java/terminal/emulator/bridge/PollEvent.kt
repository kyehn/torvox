package terminal.emulator.bridge

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import terminal.emulator.ProgramStatusRecord

/**
 * Rust 原生侧推送的事件，以 internal tagging 序列化，Kotlin 侧匹配 `event` 判别字段。
 * 字段带默认值，缺失或未知字段退化为合理值（coerceInputValues + ignoreUnknownKeys）；
 * 唯独退出码刻意没有默认值（见 [Exit.code]）。Rust 与 Kotlin 的 schema 必须保持一致。
 */
@Serializable
sealed class PollEvent {
    @Serializable
    @SerialName("clipboard")
    data class Clipboard(@SerialName("session_id") val sessionId: Long = 0, val text: String = "") : PollEvent()

    @Serializable
    @SerialName("exit")
    data class Exit(
        @SerialName("session_id") val sessionId: Long = 0,
        /**
         * 退出码；`null` 表示原生侧 `waitpid` 失败、子进程已退出但码无从取得。
         *
         * 刻意**不给默认值**：缺省成 0 会把「查不到原因」读成「正常退出」，界面随即按
         * exit 0 直接关闭会话，用户连一个 `[Process completed]` 提示都看不到。原生侧
         * 序列化为显式 `null`，故真实事件永远带该字段。
         */
        val code: Int?,
    ) : PollEvent()

    @Serializable
    @SerialName("bell")
    data class Bell(@SerialName("session_id") val sessionId: Long = 0) : PollEvent()

    /** OSC 9;4 进度更新；[state] 缺失或未知都会让解码失败并记日志丢弃。 */
    @Serializable
    @SerialName("progress")
    data class Progress(@SerialName("session_id") val sessionId: Long = 0, val state: String, val progress: Int?) :
        PollEvent()

    /**
     * OSC 9 / OSC 777 桌面通知：程序请求弹出一条通知。
     *
     * OSC 9 不带标题，故 [title] 常为空串；负载是程序给出的原始字节，原生侧按替换
     * 字符解码后才到这里。
     */
    @Serializable
    @SerialName("desktop_notification")
    data class DesktopNotification(
        @SerialName("session_id") val sessionId: Long = 0,
        val title: String = "",
        val body: String = "",
    ) : PollEvent()

    /**
     * OSC 7501 程序状态全量快照：[records] 是该会话当前全部记录，替换而非合并。
     *
     * 记录形状见 [ProgramStatusRecord]；空列表表示状态已清除。
     */
    @Serializable
    @SerialName("program_status")
    data class ProgramStatus(
        @SerialName("session_id") val sessionId: Long = 0,
        val records: List<ProgramStatusRecord> = emptyList(),
    ) : PollEvent()

    @Serializable
    @SerialName("clipboard_read")
    data class ClipboardRead(
        @SerialName("session_id") val sessionId: Long = 0,
        @SerialName("request_id") val requestId: Long = 0,
        val selection: String = "",
    ) : PollEvent()
}

/**
 * [PollEvent] 的 JSON 编解码器。
 *
 * `ignoreUnknownKeys` 允许 Rust 增字段；`coerceInputValues` 让缺失/非法值回落默认值。
 * `exceptionsWithDebugInfo = false`：解码错误不得把涉事的 JSON（可能含剪贴板文本/URL）写入日志。
 */
@OptIn(ExperimentalSerializationApi::class)
val pollEventJson: Json =
    Json {
        // Rust 用 `#[serde(tag = "event")]`（internal tagging）序列化，
        // 而 kotlinx 默认判别字段是 "type"，会导致所有事件被拒并静默丢弃——
        // 退出事件永远到不了 Kotlin，shell 死后终端将卡死而渲染线程空转。
        classDiscriminator = "event"
        ignoreUnknownKeys = true
        coerceInputValues = true
        exceptionsWithDebugInfo = false
    }
