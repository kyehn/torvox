package terminal.emulator.remote

/** kitty `match` 表达式：`field:query` 单项。
 *
 * 只实现本应用规范声明的子集：`id`、`title`、`cwd`、`cmdline`、`state:focused`
 * 以及 `all`（全部）。多项布尔组合与其余字段一律显式报错——静默匹配
 * 会让客户端以为匹配成功而拿到空列表。
 */
internal class KittyMatch private constructor(private val selectFn: (List<KittySession>) -> List<KittySession>) {
    /** 选出会话列表中的匹配项；保持原顺序。 */
    fun select(sessions: List<KittySession>): List<KittySession> = selectFn(sessions)

    companion object {
        /** 解析 `match` 表达式；`null`/空/`all` 匹配全部。非法输入抛 [KittyRemoteException]。 */
        fun parse(expression: String?): KittyMatch {
            if (expression.isNullOrBlank() || expression == "all") {
                return KittyMatch { sessions -> sessions }
            }
            val field = expression.substringBefore(':', missingDelimiterValue = "").trim().lowercase()
            val query = expression.substringAfter(':', "")
            if (field.isEmpty() || query.isEmpty()) {
                throw KittyRemoteException("match 表达式缺少字段或查询值: $expression")
            }
            return when (field) {
                "id" -> {
                    val id = query.trim().toLongOrNull()
                        ?: throw KittyRemoteException("match id 不是数字: $query")
                    if (id >= 0) {
                        KittyMatch { sessions -> sessions.filter { it.id == id } }
                    } else {
                        // 与 kitty 一致（boss.py 的 window_id_limit）：负数 id 相对
                        // 「最大 id + 1」倒数，-1 为最大 id；id 不连续时 -2 可能无匹配，
                        // 而不是「倒数第二个会话」。
                        KittyMatch { sessions ->
                            val limit = (sessions.maxOfOrNull { it.id } ?: -1L) + 1
                            sessions.filter { it.id == limit + id }
                        }
                    }
                }

                "title" -> textMatch(expression, "title") { it.title }

                "cwd" -> textMatch(expression, "cwd") { it.cwd }

                "cmdline" -> textMatch(expression, "cmdline") { it.cmdline.joinToString(" ") }

                "state" -> when (query.trim().lowercase()) {
                    "focused" -> KittyMatch { sessions -> sessions.filter { it.isFocused } }
                    else -> throw KittyRemoteException("match state 仅支持 focused: $query")
                }

                else -> throw KittyRemoteException("不支持的 match 字段: $field")
            }
        }

        private fun textMatch(expression: String, field: String, valueOf: (KittySession) -> String): KittyMatch {
            val raw = expression.substringAfter(':')
            if (raw.length > MAX_PATTERN_LENGTH) {
                throw KittyRemoteException(
                    "match $field 正则过长（${raw.length} > $MAX_PATTERN_LENGTH）: $expression",
                )
            }
            val translated = translatePythonRegex(raw, field)
            val regex =
                try {
                    Regex(translated)
                } catch (error: IllegalArgumentException) {
                    throw KittyRemoteException("match $field 正则无效: $expression (${error.message})")
                }
            return KittyMatch { sessions -> sessions.filter { regex.containsMatchIn(valueOf(it)) } }
        }

        /**
         * 把 kitty（Python `re`）最常用的方言差异转成 Java 写法。
         *
         * - `(?P<name>…)` → `(?<name>…)`，`(?P=name)` → `\k<name>`：命名组与反向引用。
         * - `\Z` → `\z`：Python 的 `\Z` 是串尾；Java 的 `\Z` 允许末尾终止符之前。
         *
         * 其余构造按 Java 方言原样编译；两边差异在此之外只影响生僻写法。
         */
        private fun translatePythonRegex(pattern: String, field: String): String {
            var translated = pattern.replace("(?P<", "(?<")
            translated = NAMED_BACKREF.replace(translated) { match ->
                "\\k<${match.groupValues[1]}>"
            }
            translated = translated.replace("\\Z", "\\z")
            if (translated.contains("(?P")) {
                throw KittyRemoteException("match $field 不支持的正则构造: $pattern")
            }
            return translated
        }

        /** 上限只为挡住病态输入：正常匹配表达式只有几十个字符。 */
        private const val MAX_PATTERN_LENGTH = 4096

        private val NAMED_BACKREF = Regex("\\(\\?P=([A-Za-z_][A-Za-z0-9_]*)\\)")
    }
}
