package terminal.emulator.remote

import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import java.util.Base64
import kotlin.math.roundToInt

/** 一条远程控制请求的顶层字段（kitty rc 协议）。 */
internal data class KittyRequest(
    val cmd: String,
    val payload: JsonObject,
    val noResponse: Boolean,
    /** 发起请求的会话窗口 id（客户端环境里的 `KITTY_WINDOW_ID`）；缺失时为 null。 */
    val kittyWindowId: Long?,
    /** 客户端的协议版本（`version`）；缺失时为 null。 */
    val version: List<Int>? = null,
    /** 异步请求 id（`async`）：非空时响应必须晚于后续请求发出，不得阻塞连接。 */
    val asyncId: String? = null,
    /** 请求要求流式响应（`stream` 或 `stream_id`）。 */
    val streams: Boolean = false,
)

/** 解析一帧请求负载；结构不合法抛 [KittyRemoteException]。 */
internal fun parseKittyRequest(body: ByteArray): KittyRequest {
    val element =
        try {
            Json.parseToJsonElement(body.decodeToString())
        } catch (error: SerializationException) {
            throw KittyRemoteException("请求不是合法 JSON: ${error.message}")
        }
    val request = element as? JsonObject ?: throw KittyRemoteException("请求必须是 JSON 对象")
    val cmd = request.string("cmd") ?: throw KittyRemoteException("请求缺少 cmd")
    return KittyRequest(
        cmd = cmd,
        payload = request["payload"] as? JsonObject ?: JsonObject(emptyMap()),
        noResponse = request.boolean("no_response") ?: false,
        kittyWindowId = request.long("kitty_window_id"),
        version = (request["version"] as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.intOrNull },
        asyncId = request.string("async")?.takeIf { it.isNotEmpty() },
        streams = request.boolean("stream") == true || !request.string("stream_id").isNullOrEmpty(),
    )
}

/** 错误响应：kitty 客户端据 `ok=false` 打印 `error`。 */
internal fun kittyErrorResponse(message: String): JsonObject = buildJsonObject {
    put("ok", false)
    put("error", message)
}

private fun kittyOkResponse(): JsonObject = buildJsonObject { put("ok", true) }

private fun JsonObject.string(key: String): String? = (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content

private fun JsonObject.boolean(key: String): Boolean? = (this[key] as? JsonPrimitive)?.booleanOrNull

private fun JsonObject.long(key: String): Long? = (this[key] as? JsonPrimitive)?.longOrNull

private fun JsonObject.stringList(key: String): List<String>? = (this[key] as? JsonArray)?.mapNotNull { element ->
    (element as? JsonPrimitive)?.takeIf { it.isString }?.content
}

/**
 * `env` 载荷：kitty 客户端发 `NAME=VALUE` 字符串列表，这里也接受对象映射形式。
 * 列表项缺少 `=` 或键为空时抛错——静默丢掉一个变量比拒绝更糟。
 */
private fun JsonObject.envMap(key: String): Map<String, String>? {
    val element = this[key] ?: return null
    (element as? JsonObject)?.let { map ->
        return map.mapNotNull { (name, value) ->
            ((value as? JsonPrimitive)?.takeIf { it.isString }?.content)?.let { name to it }
        }.toMap()
    }
    val items = element as? JsonArray ?: throw KittyRemoteException("$key 必须是字符串列表或对象")
    return items.associate { item ->
        val entry = (item as? JsonPrimitive)?.takeIf { it.isString }?.content
            ?: throw KittyRemoteException("$key 的项必须是字符串")
        val separator = entry.indexOf('=')
        if (separator <= 0) throw KittyRemoteException("$key 的项必须是 NAME=VALUE: $entry")
        entry.substring(0, separator) to entry.substring(separator + 1)
    }
}

/**
 * kitty Remote Control 命令分发：把一条 [KittyRequest] 映射到 [KittyRemoteHost] 能力。
 *
 * 只实现 `docs/specification/REMOTE-CONTROL.md` 声明的子集；未支持的命令或字段返回
 * `ok=false` 的明确错误，不静默忽略。`no_response` 由连接层处理，本类始终产出响应。
 */
internal class KittyCommandDispatcher(private val host: KittyRemoteHost) {
    suspend fun dispatch(request: KittyRequest): JsonObject = try {
        when (request.cmd) {
            "ls" -> ls()

            "get-text" -> getText(request)

            "get-colors" -> getColors(request)

            "focus-window", "focus-tab" -> focus(request)

            "close-window", "close-tab" -> close(request)

            "send-text" -> sendText(request)

            "send-key" -> sendKey(request)

            "scroll-window" -> scroll(request)

            "launch", "new-window" -> launch(request, request.cmd)

            // REMOTE-CONTROL.md 的对象映射声明标题不可由远程控制修改（DESIGN：不支持修改
            // 终端标题）；命令子集表虽列出它们，唯一自洽的行为是明确报错，不假装成功。
            "set-window-title", "set-tab-title" ->
                throw KittyRemoteException("${request.cmd} 不受支持：终端标题由程序经 OSC 0/2 设置")

            // 信号名由宿主解析为平台常量并送达会话进程组；未知名由宿主明确拒绝。
            "signal-child" -> signalChild(request)

            else -> throw KittyRemoteException("不支持的远程控制命令: ${request.cmd}")
        }
    } catch (error: KittyRemoteException) {
        kittyErrorResponse(error.message ?: "远程控制失败")
    }

    /** 应用对应一个 OS window；每个会话是一个 tab，且每个 tab 只有一个 window。 */
    private fun ls(): JsonObject {
        val sessions = host.sessions()
        val activeId = host.activeSessionId()
        val tabs = sessions.map { session -> tabJson(session, focused = session.id == activeId) }
        val osWindow = buildJsonObject {
            put("id", OS_WINDOW_ID)
            put("is_focused", true)
            put("tabs", JsonArray(tabs))
        }
        return buildJsonObject {
            put("ok", true)
            // kitty 协议里 ls 的 data 是 JSON **字符串**（上游 `json.dumps` 后再放进 data），
            // 不是数组：严格解析的客户端按字符串取。
            put("data", JsonArray(listOf(osWindow)).toString())
        }
    }

    private fun tabJson(session: KittySession, focused: Boolean): JsonObject = buildJsonObject {
        put("id", session.id)
        put("title", session.title)
        put("is_focused", focused)
        put("is_active", focused)
        put("windows", JsonArray(listOf(windowJson(session, focused))))
    }

    private fun windowJson(session: KittySession, focused: Boolean): JsonObject = buildJsonObject {
        put("id", session.id)
        put("title", session.title)
        put("pid", session.pid)
        put("cwd", session.cwd)
        put("cmdline", JsonArray(session.cmdline.map { JsonPrimitive(it) }))
        put("is_focused", focused)
        put("is_active", focused)
    }

    /**
     * 请求作用的会话：`all` 取全部；`match` 按表达式；否则取请求来源窗口
     * （`kitty_window_id`），`self=false` 或缺省来源时回退活动会话。
     *
     * 空结果抛错而不是返回空列表：客户端必须看到「没有匹配」而非一个成功的空操作。
     */
    private fun targetSessions(request: KittyRequest): List<KittySession> {
        val sessions = host.sessions()
        if (request.payload.boolean("all") == true) return sessions
        val matchExpression = request.payload.string("match")
        if (matchExpression != null) {
            val matched = KittyMatch.parse(matchExpression).select(sessions)
            // 官方客户端的 --ignore-no-match：没有匹配时按成功的空操作处理。
            if (matched.isEmpty() && request.payload.boolean("ignore_no_match") != true) {
                throw KittyRemoteException("没有匹配的会话: $matchExpression")
            }
            return matched
        }
        val useSelf = request.payload.boolean("self") ?: true
        val requestedId = if (useSelf) request.kittyWindowId else null
        val targetId = requestedId ?: host.activeSessionId() ?: throw KittyRemoteException("没有活动会话")
        val session =
            sessions.firstOrNull { it.id == targetId }
                ?: throw KittyRemoteException("会话不存在: $targetId")
        return listOf(session)
    }

    private suspend fun focus(request: KittyRequest): JsonObject {
        val ids = targetSessions(request).map { it.id }
        if (!host.focus(ids)) throw KittyRemoteException("无法聚焦会话: $ids")
        return kittyOkResponse()
    }

    private suspend fun close(request: KittyRequest): JsonObject {
        val ids = targetSessions(request).map { it.id }
        val closed = host.close(ids)
        if (closed != ids.size) throw KittyRemoteException("只关闭了 $closed/${ids.size} 个会话")
        return kittyOkResponse()
    }

    private fun sendText(request: KittyRequest): JsonObject {
        // 官方客户端把文本放在 `data`，带 `text:` / `base64:` 编码前缀；
        // 纯 `text` 字段是旧式兼容形式。
        val data = request.payload.string("data")
        val raw = data ?: request.payload.string("text")
            ?: throw KittyRemoteException("send-text 缺少 data")
        val bytes =
            when {
                raw.startsWith("text:") -> raw.removePrefix("text:").toByteArray(Charsets.UTF_8)

                raw.startsWith("base64:") -> decodeBase64(raw.removePrefix("base64:"))

                // `data` 的其他前缀（如广播会话的 session:）是未接入的语义，
                // 当普通文本打给 shell 会污染输入，必须明确拒绝。
                data != null -> throw KittyRemoteException("send-text 的 data 编码不受支持: ${raw.substringBefore(':')}")

                else -> raw.toByteArray(Charsets.UTF_8)
            }
        // `auto` / `enable` 都交给上游 paste 编码器：是否真正包裹取自终端模式 2004 的
        // 活体状态，不在这里维护第二份模式判断。
        val bracketedPaste = request.payload.string("bracketed_paste") in setOf("auto", "enable")
        for (session in targetSessions(request)) {
            if (!host.writeBytes(session.id, bytes, bracketedPaste)) {
                throw KittyRemoteException("写入会话 ${session.id} 失败")
            }
        }
        return kittyOkResponse()
    }

    private fun decodeBase64(encoded: String): ByteArray = try {
        Base64.getDecoder().decode(encoded)
    } catch (error: IllegalArgumentException) {
        throw KittyRemoteException("send-text 的 base64 数据非法: ${error.message}")
    }

    private fun sendKey(request: KittyRequest): JsonObject {
        val keys = request.payload.stringList("keys") ?: throw KittyRemoteException("send-key 缺少 keys")
        if (keys.isEmpty()) throw KittyRemoteException("send-key 的 keys 为空")
        for (session in targetSessions(request)) {
            if (!host.sendKeys(session.id, keys)) {
                throw KittyRemoteException("会话 ${session.id} 的按键发送失败")
            }
        }
        return kittyOkResponse()
    }

    /** `signal-child`：缺省 `SIGINT`（kitty 客户端语义），逐个目标、逐个信号送达。 */
    private fun signalChild(request: KittyRequest): JsonObject {
        val signalNames = request.payload.stringList("signals") ?: listOf("SIGINT")
        if (signalNames.isEmpty()) throw KittyRemoteException("signal-child 的 signals 为空")
        for (session in targetSessions(request)) {
            for (signalName in signalNames) {
                if (!host.signal(session.id, signalName)) {
                    throw KittyRemoteException("会话 ${session.id} 的信号 $signalName 发送失败")
                }
            }
        }
        return kittyOkResponse()
    }

    private fun scroll(request: KittyRequest): JsonObject {
        val amount = request.payload["amount"] ?: throw KittyRemoteException("scroll-window 缺少 amount")
        for (session in targetSessions(request)) {
            val handled =
                when {
                    amount is JsonArray -> scrollByAmount(session, amount)

                    amount is JsonPrimitive && amount.isString && amount.content == "start" ->
                        host.scrollToStart(session.id)

                    amount is JsonPrimitive && amount.isString && amount.content == "end" ->
                        host.scrollToEnd(session.id)

                    (amount as? JsonPrimitive)?.intOrNull != null -> host.scrollLines(session.id, amount.intOrNull ?: 0)

                    else -> throw KittyRemoteException("scroll-window 的 amount 必须是 [数量, 单位] 或 start/end")
                }
            if (!handled) throw KittyRemoteException("会话 ${session.id} 滚动失败")
        }
        return kittyOkResponse()
    }

    /**
     * 官方客户端的 `[数量, 单位]`：`l` 行、`p` 页（按视口行数折算）、`u` 反向行；
     * 数量也可以是 `start`／`end`（此时单位为 null）。
     * `r`（滚动到提示）需要 OSC 133 定位，宿主没有该能力，明确拒绝而不是当行数处理。
     */
    private fun scrollByAmount(session: KittySession, amount: JsonArray): Boolean {
        if (amount.size != 2) throw KittyRemoteException("scroll-window 的 amount 必须是 [数量, 单位]")
        val value = (amount[0] as? JsonPrimitive)?.content
            ?: throw KittyRemoteException("scroll-window 的数量必须是数字")
        when (value) {
            "start" -> return host.scrollToStart(session.id)
            "end" -> return host.scrollToEnd(session.id)
        }
        val number = value.toDoubleOrNull() ?: throw KittyRemoteException("scroll-window 的数量必须是数字")
        val unit = ((amount[1] as? JsonPrimitive)?.takeIf { it.isString })?.content
            ?: throw KittyRemoteException("scroll-window 的单位必须是字符串")
        val lines =
            when (unit) {
                "l" -> number
                "p" -> number * session.rows
                "u" -> -number
                "r" -> throw KittyRemoteException("scroll-window 的 r（滚动到提示）暂不支持")
                else -> throw KittyRemoteException("scroll-window 的单位不受支持: $unit")
            }.roundToInt()
        return lines == 0 || host.scrollLines(session.id, lines)
    }

    private fun getText(request: KittyRequest): JsonObject {
        val extent = request.payload.string("extent") ?: "screen"
        if (extent !in TEXT_EXTENTS) throw KittyRemoteException("不支持的 extent: $extent")
        // 只输出纯文本：带格式/光标/换行标记的请求必须明确拒绝，不能返回纯文本冒充。
        for (option in TEXT_FORMAT_OPTIONS) {
            if (request.payload.boolean(option) == true) {
                throw KittyRemoteException("get-text 的 $option 不受支持")
            }
        }
        val targets = targetSessions(request)
        if (targets.isEmpty()) {
            return buildJsonObject {
                put("ok", true)
                put("data", "")
            }
        }
        val session =
            targets.singleOrNull()
                ?: throw KittyRemoteException("get-text 只能作用于一个会话")
        val text = host.text(session.id, extent)
        // REMOTE-CONTROL.md：get-text 响应同样设大小上限，超限返回明确错误而不是把
        // 巨大 JSON 压进一条连接。
        if (text.toByteArray(Charsets.UTF_8).size > KittyProtocol.MAX_FRAME_BYTES) {
            throw KittyRemoteException("get-text 响应超过大小上限: $extent")
        }
        return buildJsonObject {
            put("ok", true)
            put("data", text)
        }
    }

    private fun getColors(request: KittyRequest): JsonObject {
        val configured = request.payload.boolean("configured") ?: false
        // 官方客户端的 get-colors 响应把整段 `key #rrggbb` 文本放在 `data` 里原样打印。
        return buildJsonObject {
            put("ok", true)
            put("data", host.colors(configured))
        }
    }

    private suspend fun launch(request: KittyRequest, cmd: String): JsonObject {
        validateLaunchPayload(request.payload, cmd)
        val createdId =
            host.launch(
                args = request.payload.stringList("args") ?: emptyList(),
                cwd = request.payload.string("cwd"),
                env = request.payload.envMap("env") ?: emptyMap(),
                windowTitle = request.payload.string("window_title"),
                tabTitle = request.payload.string("tab_title"),
                keepFocus = request.payload.boolean("keep_focus") ?: false,
            )
        // kitty 语义：`wait_for_child_to_exit` 时响应里给的是退出码而不是窗口 id；
        // 官方客户端打印 `data`。
        if (request.payload.boolean("wait_for_child_to_exit") == true) {
            val exitCode =
                host.awaitChildExit(createdId)
                    ?: throw KittyRemoteException("$cmd: 无法取得子进程退出状态")
            return buildJsonObject {
                put("ok", true)
                put("data", exitCode.toString())
            }
        }
        return buildJsonObject {
            put("ok", true)
            put("data", createdId.toString())
        }
    }

    /**
     * `launch`／`new-window` 的字段校验：只放行已实现字段与官方客户端的默认值。
     *
     * 官方客户端每次都会带上 `type`、`dock_edge`、`dock_size`、`location`、
     * `stdin_source`、`logo_alpha`、`os_window_state`（`new-window` 带 `window_type`），
     * 默认值不请求任何额外行为，故放行；其余字段（`hold`、`copy_colors`、
     * `stdin_source=@screen`、`type=tab` 等）我们无法兑现，静默忽略会让用户以为生效，
     * 必须明确拒绝（REMOTE-CONTROL.md：未支持的字段返回明确错误）。
     */
    private fun validateLaunchPayload(payload: JsonObject, cmd: String) {
        for ((field, value) in payload) {
            if (field in LAUNCH_HONORED_FIELDS) continue
            val tolerated = LAUNCH_DEFAULT_FIELDS[field]
            val primitive = value as? JsonPrimitive
            if (tolerated != null && primitive != null && primitive.content == tolerated) continue
            throw KittyRemoteException("$cmd 的字段不受支持: $field")
        }
    }

    private companion object {
        /** 应用只对应一个 OS window。 */
        const val OS_WINDOW_ID = 1L

        /** `get-text` 的 extent 取值（REMOTE-CONTROL.md）。 */
        val TEXT_EXTENTS = setOf("screen", "all", "selection", "alternate", "alternate_scrollback", "last_cmd_output")

        /** `get-text` 只输出纯文本：格式化与清选区选项明确拒绝。 */
        val TEXT_FORMAT_OPTIONS = listOf("ansi", "cursor", "wrap_markers", "clear_selection")

        /** `launch`／`new-window` 中真正实现的字段。 */
        val LAUNCH_HONORED_FIELDS =
            setOf("args", "cwd", "env", "window_title", "tab_title", "keep_focus", "wait_for_child_to_exit")

        /** 官方客户端总会发送的字段及其默认值：默认值不请求额外行为。 */
        val LAUNCH_DEFAULT_FIELDS =
            mapOf(
                "type" to "window",
                "window_type" to "kitty",
                "dock_edge" to "bottom",
                "dock_size" to "1",
                "location" to "default",
                "stdin_source" to "none",
                "logo_alpha" to "-1",
                "os_window_state" to "normal",
            )
    }
}
