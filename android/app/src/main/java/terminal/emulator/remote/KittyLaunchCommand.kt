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
    // 原生 spawn 按 C 字符串接收命令行：NUL 会把请求截断成另一条命令。
    if (args.any { it.contains('\u0000') }) {
        throw KittyRemoteException("launch 的 args 含非法 NUL")
    }
    val quoted = args.joinToString(" ") { InputMedia.shellQuote(it) }
    return if ('/' in args.first()) {
        quoted
    } else {
        "/system/bin/sh -c ${InputMedia.shellQuote("exec $quoted")}"
    }
}

/**
 * launch 的 env：键值须可安全传给原生 spawn，且不得覆盖应用管理的环境。
 *
 * 保留集合与原生 `validate_extra_env` 同步：保留键无条件拒绝（不依赖当前 prefix/宿主
 * 是否存在该变量），键名须符合可移植环境变量命名。在这里失败不会先建出会话再退出；
 * 最终判定仍以原生侧为准。
 */
internal fun validateKittyLaunchEnv(env: Map<String, String>) {
    env.forEach { (key, value) ->
        if (!PORTABLE_ENV_NAME.matches(key) || value.contains('\n') || value.contains('\u0000')) {
            throw KittyRemoteException("launch 的 env 键值非法: $key")
        }
        if (key in RESERVED_SHELL_ENV_KEYS ||
            key.startsWith("LD_") ||
            key.startsWith("KITTY_") ||
            key.startsWith("ANDROID_") ||
            key.startsWith("TERMUX_") ||
            key.startsWith("BASH_FUNC_")
        ) {
            throw KittyRemoteException("launch 的 env 不得覆盖应用管理的变量: $key")
        }
    }
}

private val PORTABLE_ENV_NAME = Regex("[A-Za-z_][A-Za-z0-9_]*")

private val RESERVED_SHELL_ENV_KEYS =
    setOf(
        "TERM",
        "COLORTERM",
        "LANG",
        "PREFIX",
        "TMPDIR",
        "PATH",
        "HOME",
        "PWD",
        "ENV",
        "PROMPT_COMMAND",
        "BASH_ENV",
        "ZDOTDIR",
        "INPUTRC",
        "PS0",
        "PS1",
        "PS2",
        "PS3",
        "PS4",
        "SHELLOPTS",
        "BASHOPTS",
        "IFS",
        "TMOUT",
        "BASH_XTRACEFD",
        "EXTERNAL_STORAGE",
        "ASEC_MOUNTPOINT",
        "LOOP_MOUNTPOINT",
        "BOOTCLASSPATH",
        "DEX2OATBOOTCLASSPATH",
        "SYSTEMSERVERCLASSPATH",
    )

/** launch 的 cwd：必须是绝对路径，且不含 NUL（原生按 C 字符串传给 chdir）。 */
internal fun validateKittyLaunchCwd(cwd: String?) {
    if (cwd == null) return
    if (!cwd.startsWith("/")) throw KittyRemoteException("launch 的 cwd 必须是绝对路径: $cwd")
    if (cwd.contains('\u0000')) throw KittyRemoteException("launch 的 cwd 含非法 NUL")
}
