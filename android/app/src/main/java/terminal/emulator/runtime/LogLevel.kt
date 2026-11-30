package terminal.emulator.runtime

/**
 * 应用日志等级：与 Android `logcat` 的优先级一一对应，从严到宽。
 *
 * 数值即 Android 优先级（`Log.ASSERT`…`Log.VERBOSE`），便于直接交给
 * `Log.println`。`OFF` 用 `Int.MAX_VALUE` 表示「什么都不输出」——
 * Android 没有「关闭」这一级，只能由本仓自己比较后跳过。
 */
enum class LogLevel(val androidPriority: Int) {
    OFF(Int.MAX_VALUE),
    ERROR(android.util.Log.ERROR),
    WARN(android.util.Log.WARN),
    INFO(android.util.Log.INFO),
    DEBUG(android.util.Log.DEBUG),
    VERBOSE(android.util.Log.VERBOSE),
    ;

    /** 本级是否放行给定优先级的日志。 */
    fun allows(priority: Int): Boolean = priority >= androidPriority

    companion object {
        /**
         * 缺省等级与构建类型一致：debug 放行调试级，release 按构建规范放行信息级。
         *
         * 调试级调用点已在 release 被 R8 剥离，故信息级不会带回调试噪声。
         */
        val DEFAULT: LogLevel =
            if (terminal.emulator.BuildConfig.DEBUG) DEBUG else INFO

        /**
         * 发布构建可选的等级：调试级与详细级不在其中。
         *
         * 发布构建里 Kotlin 侧的调试级调用点已被 R8 剥离（见 `proguard-rules.pro`），
         * 详细级则根本没有 Kotlin 侧的调用点；列出它们只会让用户选中一个不生效的档位。
         */
        val releaseLevels: List<LogLevel> = listOf(OFF, ERROR, WARN, INFO)

        /** 当前构建可选的等级：发布构建只到信息级。 */
        val availableLevels: List<LogLevel> =
            if (terminal.emulator.BuildConfig.DEBUG) entries else releaseLevels

        /**
         * 按存储的序号取等级；越界、缺失或超出当前构建可用集合时回退到 [DEFAULT]。
         *
         * [allowed] 默认取当前构建的可用集合。持久化值可能来自调试构建（同一个
         * 应用 ID 共用同一个 DataStore），而调试级调用点在发布构建里已被 R8 移除，
         * 等级若仍停在调试级，两侧就对不上：原生侧会照常写出调试级日志。
         */
        fun fromOrdinal(ordinal: Int, allowed: List<LogLevel> = availableLevels): LogLevel {
            val level = entries.getOrElse(ordinal) { DEFAULT }
            return if (level in allowed) level else DEFAULT
        }
    }
}
