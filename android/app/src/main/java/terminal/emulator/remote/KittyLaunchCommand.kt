package terminal.emulator.remote

import terminal.emulator.runtime.InputMedia

/**
 * `launch` 的 argv → 会话 shell 入口（`initSession` 的 shell 字符串）。
 *
 * 原生 spawn 用 `execve`，不搜索 `PATH`：首项不含 `/` 时（如 `true`、`sh`）必须交给
 * 系统 shell 解析，才与 kitty 的 `execvp` 语义一致；含 `/` 时直接执行，保持精确的 argv。
 * `exec` 让 shell 被目标程序替换，退出码就是目标程序的退出码。
 *
 * @return 空 argv 时为 null（走默认 shell 入口）
 */
internal fun kittyLaunchCommand(args: List<String>): String? {
    if (args.isEmpty()) return null
    val quoted = args.joinToString(" ") { InputMedia.shellQuote(it) }
    return if ('/' in args.first()) {
        quoted
    } else {
        "/system/bin/sh -c ${InputMedia.shellQuote("exec $quoted")}"
    }
}
