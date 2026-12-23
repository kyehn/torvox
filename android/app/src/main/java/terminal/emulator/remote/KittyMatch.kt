package terminal.emulator.remote

import com.google.re2j.Pattern
import com.google.re2j.PatternSyntaxException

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
            val pattern =
                try {
                    Pattern.compile(translated)
                } catch (error: PatternSyntaxException) {
                    throw KittyRemoteException("match $field 正则无效: $expression (${error.message})")
                }
            return KittyMatch { sessions -> sessions.filter { pattern.matcher(valueOf(it)).find() } }
        }

        /**
         * 把 kitty（Python `re`）最常用的方言差异转成 RE2 写法。
         *
         * - `\Z` → `\z`：Python 的 `\Z` 是串尾；RE2 没有 `\Z`。
         *
         * 逐 token 扫描而不是裸字符串替换：`\\Z`（转义反斜杠 + 字面 Z）与字符类里的
         * `\Z` 都不是串尾锚点，替换会改掉字面量，让 match 选错会话。
         *
         * 反向引用与环视不受 RE2 支持（它们也是回溯爆炸的来源），由 RE2 明确拒绝。
         */
        private fun translatePythonRegex(pattern: String, field: String): String {
            if (pattern.contains("(?P=") || pattern.contains("(?=") || pattern.contains("(?!") ||
                pattern.contains("(?<=") || pattern.contains("(?<!")
            ) {
                throw KittyRemoteException("match $field 不支持反向引用或环视: $pattern")
            }
            val translated = StringBuilder(pattern.length)
            var inCharacterClass = false
            var index = 0
            while (index < pattern.length) {
                val character = pattern[index]
                when {
                    character == '\\' && index + 1 < pattern.length -> {
                        val escaped = pattern[index + 1]
                        // 只有字符类之外的 `\Z` 才是串尾锚点。
                        if (escaped == 'Z' && !inCharacterClass) {
                            translated.append("\\z")
                        } else {
                            translated.append(character).append(escaped)
                        }
                        index += 2
                    }

                    character == '[' && !inCharacterClass -> {
                        inCharacterClass = true
                        translated.append(character)
                        index += 1
                    }

                    character == ']' && inCharacterClass -> {
                        inCharacterClass = false
                        translated.append(character)
                        index += 1
                    }

                    else -> {
                        translated.append(character)
                        index += 1
                    }
                }
            }
            return translated.toString()
        }

        /** 上限只为挡住病态输入：正常匹配表达式只有几十个字符。 */
        private const val MAX_PATTERN_LENGTH = 4096
    }
}
