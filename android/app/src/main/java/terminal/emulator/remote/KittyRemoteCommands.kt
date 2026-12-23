package terminal.emulator.remote

import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import java.util.Base64
import kotlin.math.abs

/** 一条远程控制请求的顶层字段（kitty rc 协议）。 */
internal data class KittyRequest(
    val cmd: String,
    val payload: JsonObject,
    val noResponse: Boolean,
    /** 发起请求的会话窗口 id（客户端环境里的 `KITTY_WINDOW_ID`）；缺失时为 null。 */
    val kittyWindowId: Long?,
    /** 客户端上报的 kitty 版本（`version`）；缺失时为 null。 */
    val version: List<Int>? = null,
    /** 异步请求 id（`async`）：非空时响应必须晚于后续请求发出，不得阻塞连接。 */
    val asyncId: String? = null,
    /** 请求要求流式响应（`stream` 或 `stream_id`）。 */
    val streams: Boolean = false,
)

/** 协议顶层字段：未列出的字段一律明确拒绝，不能静默忽略。 */
private val REQUEST_FIELDS =
    setOf("cmd", "version", "no_response", "kitty_window_id", "payload", "async", "stream", "stream_id")

/** 解析一帧请求负载；结构或类型不合法抛 [KittyRemoteException]。 */
internal fun parseKittyRequest(body: ByteArray): KittyRequest {
    val element =
        try {
            Json.parseToJsonElement(body.decodeToString())
        } catch (error: SerializationException) {
            throw KittyRemoteException("请求不是合法 JSON: ${error.message}")
        }
    val request = element as? JsonObject ?: throw KittyRemoteException("请求必须是 JSON 对象")
    for (field in request.keys) {
        if (field !in REQUEST_FIELDS) throw KittyRemoteException("请求字段不受支持: $field")
    }
    val cmd = request.string("cmd")?.takeIf { it.isNotEmpty() } ?: throw KittyRemoteException("请求缺少 cmd")
    val payloadElement = request["payload"]
    val payload =
        when {
            payloadElement == null || payloadElement is JsonNull -> JsonObject(emptyMap())
            payloadElement is JsonObject -> payloadElement
            else -> throw KittyRemoteException("payload 必须是对象")
        }
    val versionElement = request["version"]
    val version =
        if (versionElement == null || versionElement is JsonNull) {
            null
        } else {
            parseProtocolVersion(versionElement)
        }
    val asyncId =
        request.string("async")?.also {
            if (it.isEmpty()) throw KittyRemoteException("async 必须是非空字符串")
        }
    return KittyRequest(
        cmd = cmd,
        payload = payload,
        noResponse = request.boolean("no_response") ?: false,
        kittyWindowId = request.long("kitty_window_id"),
        version = version,
        asyncId = asyncId,
        streams = request.containsKey("stream") || request.containsKey("stream_id"),
    )
}

private fun parseProtocolVersion(element: JsonElement): List<Int> {
    val array = element as? JsonArray ?: throw KittyRemoteException("version 必须是整数数组")
    if (array.isEmpty()) throw KittyRemoteException("version 不能为空")
    return array.map { item ->
        val primitive = item as? JsonPrimitive
        if (primitive == null || primitive.isString) {
            throw KittyRemoteException("version 的项必须是整数")
        }
        val value = primitive.intOrNull ?: throw KittyRemoteException("version 的项必须是整数")
        if (value < 0) throw KittyRemoteException("version 的项不能为负")
        value
    }
}

/** 错误响应：kitty 客户端据 `ok=false` 打印 `error`。 */
internal fun kittyErrorResponse(message: String): JsonObject = buildJsonObject {
    put("ok", false)
    put("error", message)
}

private fun kittyOkResponse(): JsonObject = buildJsonObject { put("ok", true) }

private fun JsonObject.string(key: String): String? {
    val element = this[key] ?: return null
    if (element is JsonNull) return null
    val primitive = element as? JsonPrimitive ?: throw KittyRemoteException("$key 必须是字符串")
    if (!primitive.isString) throw KittyRemoteException("$key 必须是字符串")
    return primitive.content
}

/** 选择器表达式：空字符串与缺省等价（kitty 按真值判断），绝不能当成“匹配全部”。 */
private fun JsonObject.matchExpression(key: String): String? = string(key)?.takeIf { it.isNotEmpty() }

private fun JsonObject.boolean(key: String): Boolean? {
    val element = this[key] ?: return null
    if (element is JsonNull) return null
    val primitive = element as? JsonPrimitive ?: throw KittyRemoteException("$key 必须是布尔值")
    if (primitive.isString) throw KittyRemoteException("$key 必须是布尔值")
    return primitive.booleanOrNull ?: throw KittyRemoteException("$key 必须是布尔值")
}

private fun JsonObject.long(key: String): Long? {
    val element = this[key] ?: return null
    if (element is JsonNull) return null
    val primitive = element as? JsonPrimitive ?: throw KittyRemoteException("$key 必须是整数")
    if (primitive.isString) throw KittyRemoteException("$key 必须是整数")
    return primitive.longOrNull ?: throw KittyRemoteException("$key 必须是整数")
}

private fun JsonObject.stringList(key: String): List<String>? {
    val element = this[key] ?: return null
    if (element is JsonNull) return null
    val array = element as? JsonArray ?: throw KittyRemoteException("$key 必须是字符串数组")
    return array.map { item ->
        val primitive = (item as? JsonPrimitive)?.takeUnless { it is JsonNull }
        if (primitive == null || !primitive.isString) {
            throw KittyRemoteException("$key 的项必须是字符串")
        }
        primitive.content
    }
}

/**
 * `env` 载荷：kitty 客户端发 `NAME=VALUE` 字符串列表，这里也接受对象映射形式。
 * 列表项缺少 `=` 或键为空时抛错——静默丢掉一个变量比拒绝更糟。
 */
private fun JsonObject.envMap(key: String): Map<String, String>? {
    val element = this[key] ?: return null
    if (element is JsonNull) return null
    val map = element as? JsonObject
    if (map != null) {
        val result = LinkedHashMap<String, String>()
        for ((name, value) in map) {
            val primitive = (value as? JsonPrimitive)?.takeUnless { it is JsonNull }
            if (primitive == null || !primitive.isString) {
                throw KittyRemoteException("$key 的 $name 必须是字符串")
            }
            result[name] = primitive.content
        }
        return result
    }
    val items = element as? JsonArray ?: throw KittyRemoteException("$key 必须是字符串列表或对象")
    return items.associate { item ->
        val primitive = (item as? JsonPrimitive)?.takeUnless { it is JsonNull }
        val entry =
            if (primitive == null || !primitive.isString) {
                throw KittyRemoteException("$key 的项必须是字符串")
            } else {
                primitive.content
            }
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
internal class KittyCommandDispatcher(
    /** 当前会话宿主：进程级监听端跨 ViewModel 存活，新实例接管时只更换引用。 */
    @Volatile var host: KittyRemoteHost,
) {
    suspend fun dispatch(request: KittyRequest): JsonObject = try {
        when (request.cmd) {
            "ls" -> ls(request)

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
    private fun ls(request: KittyRequest): JsonObject {
        val payload = request.payload
        payload.requireAllowedFields(request.cmd, LS_FIELDS)
        payload.validateSelectorTypes()
        val outputFormat = payload.string("output_format") ?: "json"
        if (outputFormat != "json") {
            throw KittyRemoteException("ls 的 output_format 不受支持: $outputFormat")
        }
        if (payload.boolean("all_env_vars") == true) {
            throw KittyRemoteException("ls 的 all_env_vars 不受支持")
        }
        val sessions = lsSessions(request)
        val activeId = host.activeSessionId()
        val tabs = sessions.map { session ->
            tabJson(session, focused = session.id == activeId, selfWindowId = request.kittyWindowId)
        }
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

    /** `ls` 的过滤语义：`self` 优先，其次 `match` / `match_tab`，最后 `exclude_active`。 */
    private fun lsSessions(request: KittyRequest): List<KittySession> {
        val payload = request.payload
        val sessions = host.sessions()
        val activeId = host.activeSessionId()
        val ignore = payload.boolean("ignore_no_match") == true
        val hasMatch = payload.matchExpression("match") != null || payload.matchExpression("match_tab") != null
        var selected =
            when {
                payload.boolean("self") == true -> {
                    // 与 kitty rc/ls.py 一致：self 只匹配来源窗口；没有来源窗口时
                    // 结果为空，不得静默顶替成活动会话。
                    val selfId = request.kittyWindowId
                    if (selfId == null) emptyList() else sessions.filter { it.id == selfId }
                }

                payload.boolean("all") == true -> sessions

                hasMatch -> filterByMatch(sessions, payload, ignore)

                else -> sessions
            }
        if (payload.boolean("exclude_active") == true && activeId != null) {
            selected = selected.filterNot { it.id == activeId }
        }
        return selected
    }

    private fun tabJson(session: KittySession, focused: Boolean, selfWindowId: Long?): JsonObject = buildJsonObject {
        put("id", session.id)
        put("title", session.title)
        put("is_focused", focused)
        put("is_active", focused)
        put("windows", JsonArray(listOf(windowJson(session, focused, selfWindowId))))
    }

    private fun windowJson(session: KittySession, focused: Boolean, selfWindowId: Long?): JsonObject = buildJsonObject {
        put("id", session.id)
        put("title", session.title)
        put("pid", session.pid)
        put("cwd", session.cwd)
        put("cmdline", JsonArray(session.cmdline.map { JsonPrimitive(it) }))
        put("is_focused", focused)
        put("is_active", focused)
        // `is_self`：请求来源窗口就是本窗口。没有来源窗口时全为 false（不猜成活动会话）。
        put("is_self", selfWindowId != null && selfWindowId == session.id)
        put("lines", session.rows)
        put("columns", session.cols)
        put(
            "foreground_processes",
            JsonArray(
                session.foregroundProcesses.map { process ->
                    buildJsonObject {
                        put("pid", process.pid)
                        put("cmdline", JsonArray(process.cmdline.map { JsonPrimitive(it) }))
                    }
                },
            ),
        )
    }

    /**
     * 请求作用的会话：`all` 取全部；`match` / `match_tab` 按表达式过滤；否则取请求
     * 来源窗口（`kitty_window_id`），`self=false` 或缺省来源时回退活动会话。
     *
     * 匹配表达式没有结果时默认报错（客户端必须看到「没有匹配」）；只有显式
     * `ignore_no_match=true`（官方 close-* 客户端会发送）才当作成功的空操作。
     */
    private fun targetSessions(request: KittyRequest): List<KittySession> {
        val payload = request.payload
        val sessions = host.sessions()
        val activeId = host.activeSessionId()
        val ignore = payload.boolean("ignore_no_match") == true
        val hasMatch = payload.matchExpression("match") != null || payload.matchExpression("match_tab") != null
        val self = payload.boolean("self") ?: true
        var targets =
            when {
                // 与 kitty 一致：all 优先于 match（rc/base.py 的 windows_for_match_payload）。
                payload.boolean("all") == true -> sessions

                hasMatch -> filterByMatch(sessions, payload, ignore)

                else -> {
                    val target =
                        if (self && request.kittyWindowId != null) {
                            val requestedId = request.kittyWindowId
                            sessions.firstOrNull { it.id == requestedId }
                                ?: throw KittyRemoteException("会话不存在: $requestedId")
                        } else {
                            activeId?.let { id -> sessions.firstOrNull { it.id == id } }
                                ?: throw KittyRemoteException("没有活动会话")
                        }
                    listOf(target)
                }
            }
        if (payload.boolean("exclude_active") == true && activeId != null) {
            targets = targets.filterNot { it.id == activeId }
        }
        return targets
    }

    /**
     * 应用 `match`（窗口）与 `match_tab`（标签）过滤。
     *
     * 与 kitty `windows_for_payload` 的追加语义一致：两个条件同时给出时，匹配标签的
     * 会话**追加**到 `match` 的结果之后（并集，按会话去重），而不是覆盖它。
     * 任一表达式无匹配且未要求 `ignore_no_match` 时抛错。
     */
    private fun filterByMatch(sessions: List<KittySession>, payload: JsonObject, ignore: Boolean): List<KittySession> {
        var result: List<KittySession>? = null
        val match = payload.matchExpression("match")
        if (match != null) {
            result = matchSessions(match, sessions, ignore)
        }
        val matchTab = payload.matchExpression("match_tab")
        if (matchTab != null) {
            val tabMatched = matchSessions(matchTab, sessions, ignore)
            result = if (result == null) tabMatched else (result + tabMatched).distinctBy { it.id }
        }
        return result.orEmpty()
    }

    private fun matchSessions(expression: String, sessions: List<KittySession>, ignore: Boolean): List<KittySession> {
        val matched = KittyMatch.parse(expression).select(sessions)
        if (matched.isEmpty() && !ignore) throw KittyRemoteException("没有匹配的会话: $expression")
        return matched
    }

    private suspend fun focus(request: KittyRequest): JsonObject {
        val payload = request.payload
        payload.requireAllowedFields(request.cmd, SELECTOR_FIELDS)
        payload.validateSelectorTypes()
        // kitty 的 focus-window / focus-tab 只聚焦第一个匹配目标，不逐个切换。
        val first = targetSessions(request).firstOrNull() ?: return kittyOkResponse()
        if (!host.focus(listOf(first.id))) throw KittyRemoteException("无法聚焦会话: ${first.id}")
        return kittyOkResponse()
    }

    private suspend fun close(request: KittyRequest): JsonObject {
        val payload = request.payload
        payload.requireAllowedFields(request.cmd, SELECTOR_FIELDS)
        payload.validateSelectorTypes()
        val ids = targetSessions(request).map { it.id }
        if (ids.isEmpty()) return kittyOkResponse()
        val closed = host.close(ids)
        if (closed != ids.size) throw KittyRemoteException("只关闭了 $closed/${ids.size} 个会话")
        return kittyOkResponse()
    }

    private fun sendText(request: KittyRequest): JsonObject {
        val payload = request.payload
        payload.requireAllowedFields(request.cmd, SEND_TEXT_FIELDS)
        payload.validateSelectorTypes()
        // 官方客户端把文本放在 `data`，带 `text:` / `base64:` 编码前缀；
        // 纯 `text` 字段是旧式兼容形式。两者并存时不能静默丢掉其一。
        val data = payload.string("data")
        val text = payload.string("text")
        if (data != null && text != null) {
            throw KittyRemoteException("send-text 的 data 与 text 只能给一个")
        }
        val raw = data ?: text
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
        val bracketed =
            when (val mode = payload.string("bracketed_paste") ?: "disable") {
                "disable" -> KittyBracketedPaste.Disable
                "auto" -> KittyBracketedPaste.Auto
                "enable" -> KittyBracketedPaste.Enable
                else -> throw KittyRemoteException("send-text 的 bracketed_paste 必须是 disable/auto/enable: $mode")
            }
        // `disable` 原样写入；`auto` 由原生按终端模式 2004 决定包裹或透传；
        // `enable` 强制包裹——与 kitty `send-text` 一致，不在这里维护第二份模式判断。
        // 逐个目标都尝试：遇到第一个失败就停，会让其后目标完全收不到文本，而错误
        // 只报一个 id，客户端既不知道哪些已生效，也无法安全重试（重试会重复写入）。
        val failed = targetSessions(request).filterNot { session ->
            host.writeBytes(session.id, bytes, bracketed)
        }
        if (failed.isNotEmpty()) {
            throw KittyRemoteException("写入失败: ${failed.joinToString { it.id.toString() }}")
        }
        return kittyOkResponse()
    }

    private fun decodeBase64(encoded: String): ByteArray = try {
        Base64.getDecoder().decode(encoded)
    } catch (error: IllegalArgumentException) {
        throw KittyRemoteException("send-text 的 base64 数据非法: ${error.message}")
    }

    private fun sendKey(request: KittyRequest): JsonObject {
        val payload = request.payload
        payload.requireAllowedFields(request.cmd, SEND_KEY_FIELDS)
        payload.validateSelectorTypes()
        val keys = payload.stringList("keys") ?: throw KittyRemoteException("send-key 缺少 keys")
        if (keys.isEmpty()) throw KittyRemoteException("send-key 的 keys 为空")
        // 与 send-text 同一口径：全部目标都尝试后再汇总失败。
        val failed = targetSessions(request).filterNot { session -> host.sendKeys(session.id, keys) }
        if (failed.isNotEmpty()) {
            throw KittyRemoteException("按键发送失败: ${failed.joinToString { it.id.toString() }}")
        }
        return kittyOkResponse()
    }

    /** `signal-child`：缺省 `SIGINT`（kitty 客户端语义），每个目标的全部信号一次送达。 */
    private fun signalChild(request: KittyRequest): JsonObject {
        val payload = request.payload
        payload.requireAllowedFields(request.cmd, SIGNAL_FIELDS)
        payload.validateSelectorTypes()
        val signalNames = payload.stringList("signals") ?: listOf("SIGINT")
        if (signalNames.isEmpty()) throw KittyRemoteException("signal-child 的 signals 为空")
        // 未知信号名由宿主在送达前拒绝；其余失败按目标汇总，部分送达必须让客户端看见是哪些。
        val failed = targetSessions(request).filterNot { session -> host.signal(session.id, signalNames) }
        if (failed.isNotEmpty()) {
            throw KittyRemoteException("信号发送失败: ${failed.joinToString { it.id.toString() }}")
        }
        return kittyOkResponse()
    }

    private fun scroll(request: KittyRequest): JsonObject {
        val payload = request.payload
        payload.requireAllowedFields(request.cmd, SCROLL_FIELDS)
        payload.validateSelectorTypes()
        val amount = payload["amount"] ?: throw KittyRemoteException("scroll-window 缺少 amount")
        // 先解析再取目标：amount 的合法性不取决于目标集合，零目标
        // （ignore_no_match 过滤为空）时也必须报错，不能静默当作成功。
        val scroll = parseScrollAmount(amount)
        // 全部目标都尝试后再汇总：只有活动会话能滚动，部分成功必须如实报出。
        val failed = targetSessions(request).filterNot(scroll)
        if (failed.isNotEmpty()) {
            throw KittyRemoteException(
                "滚动失败（只支持活动会话）: ${failed.joinToString { it.id.toString() }}",
            )
        }
        return kittyOkResponse()
    }

    /** 解析 amount 为逐会话执行的滚动动作；宿主拒绝时动作返回 false。 */
    private fun parseScrollAmount(amount: JsonElement): (KittySession) -> Boolean = when {
        amount is JsonArray -> parseScrollByAmount(amount)

        amount is JsonPrimitive && amount.isString && amount.content == "start" ->
            { session -> host.scrollToStart(session.id) }

        amount is JsonPrimitive && amount.isString && amount.content == "end" ->
            { session -> host.scrollToEnd(session.id) }

        amount is JsonPrimitive && !amount.isString && amount.intOrNull != null ->
            { session -> host.scrollLines(session.id, amount.intOrNull ?: 0) }

        else -> throw KittyRemoteException("scroll-window 的 amount 必须是 [数量, 单位] 或 start/end")
    }

    /**
     * 官方客户端的 `[数量, 单位]`：`l` 行、`p` 页（按视口行数折算）、`u` 反向行；
     * 数量也可以是 `start`／`end`（此时单位为 null）。
     * `r`（滚动到提示）需要 OSC 133 定位，宿主没有该能力，明确拒绝而不是当行数处理。
     *
     * 与目标无关的校验都在这里完成（结构、单位、整数、范围）；只有 `p` 的行数折算
     * 依赖目标会话的视口行数，留到动作执行时。
     */
    private fun parseScrollByAmount(amount: JsonArray): (KittySession) -> Boolean {
        if (amount.size != 2) throw KittyRemoteException("scroll-window 的 amount 必须是 [数量, 单位]")
        val numberElement = amount[0] as? JsonPrimitive
            ?: throw KittyRemoteException("scroll-window 的数量必须是数字")
        if (numberElement is JsonNull) {
            throw KittyRemoteException("scroll-window 的数量必须是数字")
        }
        val value = numberElement.content
        if (numberElement.isString) {
            when (value) {
                "start", "end" -> {
                    if (amount[1] !is JsonNull) {
                        throw KittyRemoteException("scroll-window 的 start/end 单位必须为 null")
                    }
                    return if (value == "start") {
                        { session -> host.scrollToStart(session.id) }
                    } else {
                        { session -> host.scrollToEnd(session.id) }
                    }
                }

                else -> throw KittyRemoteException("scroll-window 的数量必须是数字")
            }
        }
        val number = value.toDoubleOrNull() ?: throw KittyRemoteException("scroll-window 的数量必须是数字")
        val unit = ((amount[1] as? JsonPrimitive)?.takeIf { it != JsonNull && it.isString })?.content
            ?: throw KittyRemoteException("scroll-window 的单位必须是字符串")
        return when (unit) {
            "l" -> {
                val lines = scrollLineCount(number)
                scrollLinesAction { lines }
            }

            "p" -> scrollLinesAction { session -> scrollLineCount(number * session.rows) }

            "u" -> {
                // u 是「反向滚动」：把回滚区的行拉回屏幕顶部（向历史），与信号无关，
                // 且与 kitty 一致只接受整数。
                if (!number.isFinite() || number % 1.0 != 0.0) {
                    throw KittyRemoteException("scroll-window 的 u 数量必须是整数: $value")
                }
                val lines = scrollLineCount(-abs(number))
                scrollLinesAction { lines }
            }

            "r" -> throw KittyRemoteException("scroll-window 的 r（滚动到提示）暂不支持")

            else -> throw KittyRemoteException("scroll-window 的单位不受支持: $unit")
        }
    }

    /**
     * 把「按会话折算行数」包装成滚动动作：行数为 0 时不触达宿主（与 kitty 一致），
     * 否则返回宿主是否接受该次滚动。
     */
    private fun scrollLinesAction(linesOf: (KittySession) -> Int): (KittySession) -> Boolean = { session ->
        val lines = linesOf(session)
        lines == 0 || host.scrollLines(session.id, lines)
    }

    /** 把已按单位折算的行数转成整数；超出 Int 范围时明确报错而不是回绕。 */
    private fun scrollLineCount(lines: Double): Int {
        val rounded = Math.round(lines)
        if (!lines.isFinite() || rounded !in Int.MIN_VALUE.toLong()..Int.MAX_VALUE.toLong()) {
            throw KittyRemoteException("scroll-window 的数量超出范围: $lines")
        }
        return rounded.toInt()
    }

    private fun getText(request: KittyRequest): JsonObject {
        val payload = request.payload
        payload.requireAllowedFields(request.cmd, GET_TEXT_FIELDS)
        payload.validateSelectorTypes()
        val extent = payload.string("extent") ?: "screen"
        if (extent !in TEXT_EXTENTS) throw KittyRemoteException("不支持的 extent: $extent")
        // 只输出纯文本：带格式/光标/换行标记的请求必须明确拒绝，不能返回纯文本冒充。
        for (option in TEXT_FORMAT_OPTIONS) {
            if (payload.boolean(option) == true) {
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
        // 与 kitty 一致：匹配多个窗口时只取第一个（rc/get_text.py 取 windows[0]）。
        val text = host.text(targets.first().id, extent)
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
        val payload = request.payload
        payload.requireAllowedFields(request.cmd, GET_COLORS_FIELDS)
        payload.validateSelectorTypes()
        val configured = payload.boolean("configured") ?: false
        // kitty 取**第一个**匹配窗口的当前颜色（rc/get_colors.py 的 windows[0]）：
        // OSC 4/10/11 的运行期改写只作用于该会话，不能拿活动会话的调色板顶替。
        // configured=true 时 kitty 忽略窗口，只回配置色；没有显式选择器时按活动会话。
        // 显式选择器匹配为空（仅 ignore_no_match=true 会走到这里）必须返回空数据，
        // 不能回退到活动会话——exclude_active 排除活动会话时同样如此。
        val data =
            when {
                configured -> {
                    // configured=true 忽略窗口，但非法的匹配表达式仍是非法请求：
                    // 静默忽略会让客户端以为选择器生效了。
                    payload.matchExpression("match")?.let { KittyMatch.parse(it) }
                    payload.matchExpression("match_tab")?.let { KittyMatch.parse(it) }
                    host.colors(null, true)
                }

                hasExplicitSelection(payload) ->
                    targetSessions(request).firstOrNull()?.let { host.colors(it.id, false) } ?: ""

                else -> host.colors(host.activeSessionId(), false)
            }
        // 官方客户端的 get-colors 响应把整段 `key #rrggbb` 文本放在 `data` 里原样打印。
        return buildJsonObject {
            put("ok", true)
            put("data", data)
        }
    }

    private fun hasExplicitSelection(payload: JsonObject): Boolean = payload.matchExpression("match") != null ||
        payload.matchExpression("match_tab") != null ||
        payload.boolean("all") == true ||
        payload.boolean("self") == true ||
        payload.boolean("exclude_active") == true

    private suspend fun launch(request: KittyRequest, cmd: String): JsonObject {
        val payload = request.payload
        validateLaunchPayload(payload, cmd)
        val windowTitle =
            if (cmd == "new-window") {
                payload.string("title") ?: payload.string("window_title")
            } else {
                payload.string("window_title")
            }
        val outcome =
            host.launch(
                args = payload.stringList("args") ?: emptyList(),
                cwd = payload.string("cwd"),
                env = payload.envMap("env") ?: emptyMap(),
                windowTitle = windowTitle,
                tabTitle = payload.string("tab_title"),
                keepFocus = payload.boolean("keep_focus") ?: false,
                waitForChildExit = payload.boolean("wait_for_child_to_exit") == true,
            )
        // kitty 语义：`wait_for_child_to_exit` 时响应里给的是退出码而不是窗口 id；
        // 官方客户端打印 `data`。
        val data =
            when (outcome) {
                is KittyLaunchOutcome.Window -> outcome.windowId.toString()

                is KittyLaunchOutcome.Exited ->
                    outcome.exitCode?.toString()
                        ?: throw KittyRemoteException("$cmd: 无法取得子进程退出状态")
            }
        return buildJsonObject {
            put("ok", true)
            put("data", data)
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
        val honored = if (cmd == "new-window") NEW_WINDOW_HONORED_FIELDS else LAUNCH_HONORED_FIELDS
        for ((field, value) in payload) {
            if (field in honored) {
                if (cmd == "new-window" && field == "new_tab" && payload.boolean("new_tab") != true) {
                    throw KittyRemoteException("new-window 的 new_tab 仅支持 true")
                }
                continue
            }
            val tolerated = LAUNCH_DEFAULT_FIELDS[field]
            val primitive = value as? JsonPrimitive
            if (tolerated != null && primitive != null && primitive !is JsonNull && primitive.content == tolerated) {
                continue
            }
            throw KittyRemoteException("$cmd 的字段不受支持: $field")
        }
    }

    private fun JsonObject.requireAllowedFields(cmd: String, allowed: Set<String>) {
        for (field in keys) {
            if (field !in allowed) throw KittyRemoteException("$cmd 的字段不受支持: $field")
        }
    }

    /** 显式校验通用选择器字段的类型；错误类型直接拒绝，不做宽松强转。 */
    private fun JsonObject.validateSelectorTypes() {
        string("match")
        string("match_tab")
        boolean("all")
        boolean("self")
        boolean("ignore_no_match")
        boolean("exclude_active")
    }

    private companion object {
        /** 应用只对应一个 OS window。 */
        const val OS_WINDOW_ID = 1L

        /** `get-text` 的 extent 取值（REMOTE-CONTROL.md）。 */
        val TEXT_EXTENTS = setOf("screen", "all", "selection", "alternate", "alternate_scrollback", "last_cmd_output")

        /** `get-text` 只输出纯文本：格式化与清选区选项明确拒绝。 */
        val TEXT_FORMAT_OPTIONS = listOf("ansi", "cursor", "wrap_markers", "clear_selection")

        /** 通用目标选择字段：`match` / `match_tab` / `all` / `self` / `ignore_no_match` / `exclude_active`。 */
        val SELECTOR_FIELDS = setOf("match", "match_tab", "all", "self", "ignore_no_match", "exclude_active")

        val LS_FIELDS = SELECTOR_FIELDS + setOf("output_format", "all_env_vars")

        val GET_TEXT_FIELDS = SELECTOR_FIELDS + setOf("extent", "ansi", "cursor", "wrap_markers", "clear_selection")

        val GET_COLORS_FIELDS = SELECTOR_FIELDS + "configured"

        val SEND_TEXT_FIELDS = SELECTOR_FIELDS + setOf("data", "text", "bracketed_paste")

        val SEND_KEY_FIELDS = SELECTOR_FIELDS + "keys"

        val SCROLL_FIELDS = SELECTOR_FIELDS + "amount"

        val SIGNAL_FIELDS = SELECTOR_FIELDS + "signals"

        /** `launch`／`new-window` 中真正实现的字段。 */
        val LAUNCH_HONORED_FIELDS =
            setOf("args", "cwd", "env", "window_title", "tab_title", "keep_focus", "wait_for_child_to_exit")

        /** `new-window` 额外接受官方客户端的 `title` 与 `new_tab`（应用总是新开会话）。 */
        val NEW_WINDOW_HONORED_FIELDS = LAUNCH_HONORED_FIELDS + setOf("title", "new_tab")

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
                // 上游 launch 默认不捕获输出；Go 客户端 omitempty 不省略，必发。
                "capture_output" to "none",
            )
    }
}
