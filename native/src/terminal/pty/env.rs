//! 子进程环境变量：按白名单重建，不整体继承宿主环境。
//!
//! 单列一处的理由：环境是「哪些变量进子进程」的唯一决策点，与 fork/exec 的
//! 时序细节无关，混在 [`super`] 的 spawn 实现里容易在改启动流程时被顺手改掉。

use crate::terminal::shell_env::ShellEnv;

use super::{PtyError, TERMUX_VERSION};

const DEFAULT_TERM: &str = "xterm-256color";
const DEFAULT_COLORTERM: &str = "truecolor";
const DEFAULT_LANG: &str = "en_US.UTF-8";

/// 透传 Android 系统环境变量。`EXTERNAL_STORAGE` 是 `/system/bin/am` 在至少三星 S7 上
/// 工作的必要条件，调用 `am`/`content` 的 Termux bootstrap shell 需要这些变量。
///
/// 参考 <https://github.com/reapercanuk39/termux-kotlin-app> AndroidShellEnvironment.kt
const ANDROID_ENV_VARS: &[&str] = &[
    "ANDROID_ASSETS",
    "ANDROID_DATA",
    "ANDROID_ROOT",
    "ANDROID_STORAGE",
    "EXTERNAL_STORAGE",
    "ASEC_MOUNTPOINT",
    "LOOP_MOUNTPOINT",
    "ANDROID_RUNTIME_ROOT",
    "ANDROID_ART_ROOT",
    "ANDROID_I18N_ROOT",
    "ANDROID_TZDATA_ROOT",
    "BOOTCLASSPATH",
    "DEX2OATBOOTCLASSPATH",
    "SYSTEMSERVERCLASSPATH",
];

fn base_env(prefix: Option<&str>) -> Vec<(String, String)> {
    base_env_with_host(prefix, &|key| std::env::var(key).ok(), &|dir| {
        std::path::Path::new(dir).is_dir()
    })
}

/// 带可注入宿主环境的 [`base_env`]：生产传真实进程环境，测试传固定映射，
/// 使断言在任何机器上都保持封闭（CI runner 会导出 `ANDROID_ROOT/EXTERNAL_STORAGE`，
/// 开发机通常不会——对 `base_env` 本身做精确集合断言是环境相关的，不可存在）。
///
/// 注入点有两个：宿主变量表（`PATH` 取宿主原值）与目录是否存在（决定
/// `{prefix}/bin` 是否进 `PATH`）。
pub(super) fn base_env_with_host(
    prefix: Option<&str>,
    host_var: &dyn Fn(&str) -> Option<String>,
    dir_exists: &dyn Fn(&str) -> bool,
) -> Vec<(String, String)> {
    let mut result = vec![
        ("TERM".to_string(), DEFAULT_TERM.to_string()),
        ("COLORTERM".to_string(), DEFAULT_COLORTERM.to_string()),
        ("LANG".to_string(), DEFAULT_LANG.to_string()),
    ];
    // 只转发宿主环境中实际存在的变量：各设备/版本取值不同，硬编码
    // ANDROID_ROOT=/system 在 API 26+ 上是错的。
    for key in ANDROID_ENV_VARS {
        if let Some(value) = host_var(key) {
            result.push((key.to_string(), value));
        }
    }
    if let Some(prefix) = prefix {
        result.push(("PREFIX".to_string(), prefix.to_string()));
        result.push(("TMPDIR".to_string(), format!("{prefix}/tmp")));
    }
    // PATH：Termux 的 bin 目录在前、宿主 PATH 在后。Termux 工具（GNU 版
    // `grep`/`sed`/`ls`）仍优先解析，系统命令（`am`/`pm`/`getprop`）亦可按名
    // 解析——DESIGN Shell 节要求原 PATH 得以保留，`{prefix}/bin` 仅在目录存在
    // 时附加；failsafe（无 prefix）时只保留原 PATH。bin 目录必须在 PATH 内：
    // login 的 termux-exec 探针 `$SHELL -c "coreutils …"` 靠它解析
    // `$PREFIX/bin` 下的命令，缺了它 login 会关闭 termux-exec。
    let host_path = host_var("PATH");
    let prefix_bin = prefix
        .map(|prefix| format!("{prefix}/bin"))
        .filter(|bin_dir| dir_exists(bin_dir));
    let path = match (prefix_bin.as_deref(), host_path.as_deref()) {
        (Some(bin_dir), Some(host_path)) => Some(format!("{bin_dir}:{host_path}")),
        (Some(bin_dir), None) => Some(bin_dir.to_string()),
        (None, Some(host_path)) => Some(host_path.to_string()),
        (None, None) => None,
    };
    if let Some(path) = path {
        result.push(("PATH".to_string(), path));
    }
    result
}

pub(super) fn build_env(env: &ShellEnv) -> Vec<(String, String)> {
    let mut result = base_env(env.prefix.as_deref());
    result.push(("HOME".to_string(), env.home.clone()));
    result.push(("TERMUX_HOME_DIR_PATH".to_string(), env.home.clone()));
    if let Some(prefix) = env.prefix.as_deref() {
        result.push(("TERMUX_PREFIX_DIR_PATH".to_string(), prefix.to_string()));
        result.push((
            "TERMUX_TMP_PREFIX_DIR_PATH".to_string(),
            format!("{prefix}/tmp"),
        ));
    }
    result.push(("TERMUX_VERSION".to_string(), TERMUX_VERSION.to_string()));
    // kitty Remote Control：开关开启时两项成对下发；关闭时不出现任何 KITTY_* 变量。
    if let (Some(listen_on), Some(window_id)) = (&env.kitty_listen_on, env.kitty_window_id) {
        result.push(("KITTY_LISTEN_ON".to_string(), listen_on.clone()));
        result.push(("KITTY_WINDOW_ID".to_string(), window_id.to_string()));
    }
    // 远程控制显式请求的附加变量（kitty `launch --env`）：[`validate_extra_env`]
    // 已保证它们不与内建键冲突，此处只按请求顺序追加。
    result.extend(env.extra_env.iter().cloned());
    result
}

/// 校验远程控制附加变量不得覆盖应用管理的环境。
///
/// 子进程环境按白名单重建（DESIGN「只允许设置下面出现的环境变量」）：覆盖
/// HOME/PATH/PREFIX 等内建值会让终端与子进程对环境的认知分裂；`LD_*` 能劫持
/// linker，`KITTY_*` 会伪造协议身份（窗口 id、监听地址）。必须在 fork 之前拒绝。
/// 附加环境变量保留键：无论当前宿主/前缀是否实际产出这些内建变量，都必须拒绝。
///
/// 固定清单而非只对比当前 `build_env`：failsafe（无 prefix）时不产出的
/// `PREFIX`／`TMPDIR`、宿主缺失时的 `PATH`、以及未透传的 Android 系统变量若只按
/// 「当前内建集合」判冲突，攻击者就能借缺省状态注入，随后被其它启动路径继承。
/// shell 启动钩子一律成组封堵：提示符（`PS0`–`PS4`）、`PROMPT_COMMAND`、
/// `BASH_ENV`／`ENV`、`ZDOTDIR`、`INPUTRC`、`SHELLOPTS`／`BASHOPTS`、`IFS`、
/// `TMOUT`、`BASH_XTRACEFD`；`BASH_FUNC_*` 由前缀拒绝，畸形键名由可移植命名
/// 规则拒绝（bash 通过 `BASH_FUNC_foo%%` 导入函数）。
const RESERVED_EXTRA_ENV_KEYS: &[&str] = &[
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
];

fn has_portable_env_name(key: &str) -> bool {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn is_reserved_extra_env_key(key: &str) -> bool {
    RESERVED_EXTRA_ENV_KEYS.contains(&key)
        || ANDROID_ENV_VARS.contains(&key)
        || ["LD_", "KITTY_", "ANDROID_", "TERMUX_", "BASH_FUNC_"]
            .iter()
            .any(|prefix| key.starts_with(prefix))
}

pub(super) fn validate_extra_env(env: &ShellEnv) -> Result<(), PtyError> {
    if env.extra_env.is_empty() {
        return Ok(());
    }
    for (key, value) in &env.extra_env {
        // 键值以 `key=value` 拼成 C 字符串交给 execve：可移植命名规则拒绝空键、
        // `=`、NUL、换行以及会改变 shell 导入语义的畸形名（如 `BASH_FUNC_*%%`）。
        if !has_portable_env_name(key) || value.chars().any(|ch| matches!(ch, '\0' | '\n')) {
            log::error!("malformed extra env var {key:?}");
            return Err(PtyError::InvalidEnvVar(key.clone()));
        }
        if is_reserved_extra_env_key(key) {
            log::error!("extra env var {key:?} is reserved by the terminal");
            return Err(PtyError::ReservedEnvVar(key.clone()));
        }
    }
    Ok(())
}
