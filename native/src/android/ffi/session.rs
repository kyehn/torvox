use super::registry::{session_handle, session_handles, with_registry_mut};
use super::{
    ACTIVE_SESSION_ID, APP_FOREGROUND, Arc, Env, EnvUnowned, JClass, JNI_FALSE, JNI_TRUE,
    JNIString, JString, Mutex, RenderWake, Session, SessionEntry, ShellEnv,
    ThrowRuntimeExAndFailure, jboolean, jint, jlong, jni_str, next_session_id,
    throw_session_missing,
};

// ── 会话生命周期 ──────────────────────────────────────────────────
// ══════════════════════════════════════════════════════════════════════════
// JNI 导出：initSession
// ══════════════════════════════════════════════════════════════════════════

/// 解析远程控制附加环境变量：换行分隔的 `KEY=VALUE`，空行忽略，非法行记警告后跳过。
///
/// 值可含 `=`（按首个 `=` 切分）。Kotlin 侧已拒绝换行与空键，这里仍逐行校验，
/// 避免一条坏行让整组变量悄悄丢失。
fn parse_extra_env(encoded: &str) -> Vec<(String, String)> {
    encoded
        .lines()
        .filter(|line| !line.is_empty())
        .filter_map(|line| match line.split_once('=') {
            Some((key, value)) if !key.is_empty() => Some((key.to_string(), value.to_string())),
            _ => {
                log::warn!("initSession: ignoring malformed extra env line");
                None
            }
        })
        .collect()
}

#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_initSession(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    rows: jint,
    cols: jint,
    shell: JString<'_>,
    home: JString<'_>,
    working_directory: JString<'_>,
    prefix: JString<'_>,
    scrollback_lines: jint,
    kitty_listen_on: JString<'_>,
    kitty_window_id: jlong,
    extra_env: JString<'_>,
) -> jlong {
    jni_export_guard!(&mut unowned_env, 0, |env| {
        init_session_inner(
            env,
            rows,
            cols,
            shell,
            home,
            working_directory,
            prefix,
            scrollback_lines,
            kitty_listen_on,
            kitty_window_id,
            extra_env,
        )
    })
}

// JNI 导出函数体可以合法地拥有很多参数：参数表由 Kotlin 的 `NativeBridge` 声明
// 决定，而非设计选择。参数个数由 ABI 固定，不可能在不配套修改 Kotlin 的情况下减少。
/// 解码一个 JNI 字符串参数。解码失败即抛 `RuntimeException` 并返回 `None`，
/// 由调用方按各自的返回类型提前退出。
///
/// 绝不把解码失败折成「参数不合法」或「未找到」那类正常空结果：前者会让
/// `Bridge.onSession` 记一条警告后继续，后者则零日志——而解码失败
/// 是 Kotlin 传了非法字符串的编程错误，静默返回会让它伪装成配置正常。
pub(super) fn read_jni_string(
    env: &mut Env<'_>,
    value: &JString<'_>,
    caller: &str,
    name: &str,
) -> Option<String> {
    match value.try_to_string(env) {
        Ok(text) => Some(text),
        Err(error) => {
            if !env.exception_check() {
                let _ = env.throw_new(
                    jni_str!("java/lang/RuntimeException"),
                    JNIString::from(format!("{caller}: failed to read {name}: {error}")),
                );
            }
            None
        }
    }
}

pub(super) fn init_session_inner(
    env: &mut Env<'_>,
    rows: jint,
    cols: jint,
    shell: JString<'_>,
    home: JString<'_>,
    working_directory: JString<'_>,
    prefix: JString<'_>,
    scrollback_lines: jint,
    kitty_listen_on: JString<'_>,
    kitty_window_id: jlong,
    extra_env: JString<'_>,
) -> jlong {
    let Ok(rows) = u32::try_from(rows) else {
        if !env.exception_check() {
            let _ = env.throw_new(
                jni_str!("java/lang/IllegalArgumentException"),
                jni_str!("initSession: rows must be non-negative"),
            );
        }
        return 0;
    };
    let Ok(cols) = u32::try_from(cols) else {
        if !env.exception_check() {
            let _ = env.throw_new(
                jni_str!("java/lang/IllegalArgumentException"),
                jni_str!("initSession: cols must be non-negative"),
            );
        }
        return 0;
    };

    let Some(shell_path) = read_jni_string(env, &shell, "initSession", "shell path") else {
        return 0;
    };
    // 生效 shell 由 Kotlin 侧按 DESIGN 的候选顺序解析（按存在性依次探测，均不存在时用系统 shell）。
    // 空串在此直接报错：`pty.rs` 已经以 `EmptyShell` 拒绝空 shell，此处改写会让那个
    // 错误永不可达，并把配置错误伪装成「能启动」（DESIGN 禁止未声明的回退）。
    if shell_path.is_empty() {
        if !env.exception_check() {
            let _ = env.throw_new(
                jni_str!("java/lang/RuntimeException"),
                jni_str!("initSession: shell path is empty"),
            );
        }
        return 0;
    }

    // 读取 Kotlin 侧从 bootstrap 解析出的环境（home / 工作目录 / prefix）。
    // 空串按“未指定”处理：prefix 空表示无 PREFIX（failsafe 会话与未装引导程序时
    // 正是如此，见 TerminalRuntime 的 buildConfig），工作目录空则取 home。
    // 注意这里**不读进程环境**——子进程环境由 `pty::build_env` 按白名单逐项重建。
    let Some(home) = read_jni_string(env, &home, "initSession", "home") else {
        return 0;
    };
    let Some(working_directory) =
        read_jni_string(env, &working_directory, "initSession", "workingDirectory")
    else {
        return 0;
    };
    let Some(prefix) = read_jni_string(env, &prefix, "initSession", "prefix") else {
        return 0;
    };
    let Some(kitty_listen_on) =
        read_jni_string(env, &kitty_listen_on, "initSession", "kittyListenOn")
    else {
        return 0;
    };
    let Some(extra_env) = read_jni_string(env, &extra_env, "initSession", "extraEnv") else {
        return 0;
    };
    // kitty Remote Control 的两项必须成对：地址为空或窗口 id 非正即开关关闭，
    // 半开状态是 Kotlin 侧的编程错误，记警告并整体关闭（不让子进程拿到半套变量）。
    let mut kitty_listen_on = if kitty_listen_on.is_empty() {
        None
    } else {
        Some(kitty_listen_on)
    };
    let mut kitty_window_id = u64::try_from(kitty_window_id).ok().filter(|id| *id > 0);
    if kitty_listen_on.is_some() != kitty_window_id.is_some() {
        log::warn!(
            "initSession: kitty listen address and window id must be set together; disabling both"
        );
        kitty_listen_on = None;
        kitty_window_id = None;
    }
    let default = ShellEnv::default();
    let home = if home.is_empty() { default.home } else { home };
    let working_directory = if working_directory.is_empty() {
        home.clone()
    } else {
        working_directory
    };
    let shell_env = ShellEnv {
        home,
        working_directory,
        prefix: if prefix.is_empty() {
            None
        } else {
            Some(prefix)
        },
        kitty_listen_on,
        kitty_window_id,
        extra_env: parse_extra_env(&extra_env),
    };

    // 回滚行数来自 `termux.properties` 的 `terminal-transcript-rows`（Kotlin 侧已按
    // 上游区间 100..50000 钳制）；负值按默认行数兜底，区间外由会话层统一回退默认。
    // 会话以默认主题起，真实主题随后经 `setTheme` 按标识下发。
    let render_wake = Arc::new(RenderWake::default());
    let output_wake = {
        let wake = Arc::clone(&render_wake);
        Some(Arc::new(move || wake.notify()) as crate::terminal::session::OutputWake)
    };
    let scrollback_lines = u32::try_from(scrollback_lines)
        .unwrap_or(crate::terminal::session::DEFAULT_SCROLLBACK_LINES);
    match Session::spawn(
        &shell_path,
        rows,
        cols,
        &shell_env,
        None,
        output_wake,
        scrollback_lines,
    ) {
        Ok(session) => {
            let id = next_session_id();
            let entry =
                SessionEntry::new(Arc::new(Mutex::new(session)), render_wake, shell_env.home);

            // 原子检查并写入：并发的 `initSession` 调用（`start()` 与在 Kotlin 锁外的
            // `createSession` spawn）不得重复写入活跃 id。
            with_registry_mut(|registry| {
                registry.insert(id, entry);
                let _ = ACTIVE_SESSION_ID.compare_exchange(
                    0,
                    id,
                    std::sync::atomic::Ordering::Release,
                    std::sync::atomic::Ordering::Relaxed,
                );
            });
            // mode 2033：新会话可见性初值是「可能可见」，但确知情形须立刻
            // 纠正——应用在后台新建（远程控制）或已有活跃会话时它确知
            // 不可见，不得等下一次切换才报对。
            if let Some(session) = session_handle(id) {
                let visible = session_visibility(
                    APP_FOREGROUND.load(std::sync::atomic::Ordering::Acquire),
                    id,
                    ACTIVE_SESSION_ID.load(std::sync::atomic::Ordering::Acquire),
                );
                session.lock().set_visible(visible);
            }

            log::info!("FFI: initSession -> id={id}");
            id as jlong
        }
        Err(error) => {
            if !env.exception_check() {
                let _ = env.throw_new(
                    jni_str!("java/lang/RuntimeException"),
                    JNIString::from(format!("initSession failed: {error}")),
                );
            }
            0
        }
    }
}

// ══════════════════════════════════════════════════════════════════════════
// JNI 导出：sessionSignal
// ══════════════════════════════════════════════════════════════════════════

/// 向会话前台进程组发送信号（kitty `signal-child`；无前台作业时退回 shell 进程组）；
/// 会话不存在时抛错。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_sessionSignal(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    session_id: jlong,
    signal: jint,
) -> jboolean {
    jni_export_guard!(&mut unowned_env, JNI_FALSE, |env| {
        let Some(session) = session_handle(session_id as u64) else {
            throw_session_missing(env, "sessionSignal");
            return Ok(JNI_FALSE);
        };
        if session.lock().signal_child(signal) {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    })
}

// ══════════════════════════════════════════════════════════════════════════
// JNI 导出：sessionForegroundProcessGroup
// ══════════════════════════════════════════════════════════════════════════

/// 会话前台进程组 id（`ls` 的 `foreground_processes` 取数口）；无前台作业、
/// 子进程已回收或会话不存在时为 -1。不抛错：这是只读展示字段。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_sessionForegroundProcessGroup(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    session_id: jlong,
) -> jint {
    jni_export_guard!(&mut unowned_env, -1, |_env| {
        let Some(session) = session_handle(session_id as u64) else {
            return Ok(-1);
        };
        session.lock().foreground_process_group().unwrap_or(-1)
    })
}

// ══════════════════════════════════════════════════════════════════════════
// JNI 导出：destroySession
// ══════════════════════════════════════════════════════════════════════════

#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_destroySession(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    session_id: jlong,
) -> jboolean {
    jni_export_guard!(&mut unowned_env, JNI_FALSE, |env| {
        destroy_session_inner(env, session_id)
    })
}

pub(super) fn destroy_session_inner(_env: &mut Env<'_>, session_id: jlong) -> jboolean {
    let id = session_id as u64;
    // 先把条目从注册表取出并在**丢弃之前**释放写锁：`Session::drop` 会杀死子进程并 join
    // 其读取/等待线程（数十至数百毫秒），期间持有全局注册表锁会阻塞所有会话的
    // pollEvent/feedPty/encodeKeyText。活跃 id 的修正在写锁**临界区内**完成，
    // 使并发的 `switchSession` 不可能插入陈旧值。
    let removed_entry = with_registry_mut(|registry| {
        let removed = registry.remove(&id);
        if removed.is_some() {
            // 移除的是活跃会话时，清空活跃 id。
            ACTIVE_SESSION_ID
                .compare_exchange(
                    id,
                    0,
                    std::sync::atomic::Ordering::Release,
                    std::sync::atomic::Ordering::Relaxed,
                )
                .ok();
        }
        removed
    });
    let removed = removed_entry.is_some();
    // 立即向子进程投递结束信号：注册表移除后，剪贴板应答等异步克隆仍可能短期持
    // 有 Arc<Mutex<Session>>，延迟到 Drop 才杀子进程会让 shell 在 destroySession
    // 返回后仍存活（生命周期契约被破坏）。request_exit 幂等，Drop 重复调用无害。
    if let Some(entry) = removed_entry {
        match entry.session.into_arc().try_lock() {
            Some(mut session) => session.request_exit(),
            None => {
                log::warn!(
                    "FFI: destroySession id={id}: session lock contended, exit signal deferred to Drop"
                );
            }
        }
        // 条目在此处、写锁之外丢弃（`Session::drop` 会杀死并 join 子进程线程）。
    }

    if removed {
        log::info!("FFI: destroySession id={id}");
        JNI_TRUE
    } else {
        log::warn!("FFI: destroySession id={id} not found");
        JNI_FALSE
    }
}

// ══════════════════════════════════════════════════════════════════════════
// JNI 导出：switchSession
// ══════════════════════════════════════════════════════════════════════════

#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_switchSession(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    session_id: jlong,
) -> jboolean {
    jni_export_guard!(&mut unowned_env, JNI_FALSE, |env| {
        switch_session_inner(env, session_id)
    })
}

pub(super) fn switch_session_inner(_env: &mut Env<'_>, session_id: jlong) -> jboolean {
    let id = session_id as u64;
    // 在**写锁**下原子地检查并写入：先读锁检查再无锁写入会留下 TOCTOU 窗口——
    // 并发的 `destroySession` 可能在其间删除该 id，导致存入陈旧的活跃 id。
    // destroy/switch 都是低频操作，写锁争用不成问题。
    let mut previous_active = None;
    let switched = with_registry_mut(|registry| {
        if !registry.contains_key(&id) {
            return false;
        }
        let previous = ACTIVE_SESSION_ID.swap(id, std::sync::atomic::Ordering::AcqRel);
        previous_active = (previous != 0).then_some(previous);
        true
    });
    if !switched {
        log::warn!("FFI: switchSession id={id} not found");
        return JNI_FALSE;
    }
    // mode 2033 可见性：切走的会话确知不可见；切入的仅在应用前台时
    // 确知可见——后台切换（远程控制、通知）切入的会话同样看不见。
    // 旧活跃 id 在写锁内已覆盖，这里按新旧 id 分别通知；同 id
    // 重切时 set_visible 值未变不发命令。
    if let Some(previous) = previous_active.filter(|previous| *previous != id)
        && let Some(session) = session_handle(previous)
    {
        session.lock().set_visible(false);
    }
    if let Some(session) = session_handle(id) {
        session
            .lock()
            .set_visible(APP_FOREGROUND.load(std::sync::atomic::Ordering::Acquire));
    }
    JNI_TRUE
}

// ══════════════════════════════════════════════════════════════════════════
// JNI 导出：setAppForeground
// ══════════════════════════════════════════════════════════════════════════

#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_setAppForeground(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    foreground: jboolean,
) {
    jni_export_guard!(&mut unowned_env, (), |_env| {
        set_app_foreground_inner(foreground == JNI_TRUE)
    })
}

/// 应用前后台变化（mode 2033）：切后台（Activity onStop，分屏仍 onStart
/// 不在此列）全部会话确知不可见；回前台仅活跃会话确知可见，其余会话
/// 仍被抽屉挡住。失焦不走这里（分屏失焦仍可见）。
pub(super) fn set_app_foreground_inner(foreground: bool) {
    APP_FOREGROUND.store(foreground, std::sync::atomic::Ordering::Release);
    let active = ACTIVE_SESSION_ID.load(std::sync::atomic::Ordering::Acquire);
    for (id, session) in session_handles() {
        session
            .lock()
            .set_visible(session_visibility(foreground, id, active));
    }
}

/// 会话确知可见的判据（mode 2033）：应用在前台且该会话是活跃会话。
/// 后台时全部不可见；前台时非活跃会话被抽屉挡住，同样不可见。
fn session_visibility(foreground: bool, session_id: u64, active_session_id: u64) -> bool {
    foreground && session_id == active_session_id
}

#[cfg(test)]
mod visibility_tests {
    use super::session_visibility;

    #[test]
    fn only_the_active_session_is_visible_in_the_foreground() {
        assert!(session_visibility(true, 7, 7), "前台活跃会话确知可见");
        assert!(!session_visibility(true, 8, 7), "前台非活跃会话被抽屉挡住");
        assert!(!session_visibility(false, 7, 7), "切后台活跃会话也不可见");
        assert!(!session_visibility(false, 8, 7), "切后台全部会话不可见");
        assert!(
            !session_visibility(true, 7, 0),
            "无活跃会话时不得把任一会话报成可见"
        );
    }
}

// ══════════════════════════════════════════════════════════════════════════
// JNI 导出：resetTerminal
// ══════════════════════════════════════════════════════════════════════════

/// RIS 全重置指定会话：恢复终端初始状态并清空回滚（侧边面板“重置终端”按钮）。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_resetTerminal(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    session_id: jlong,
) {
    jni_export_guard!(&mut unowned_env, (), |env| {
        let id = session_id as u64;
        // 注册表读锁：会话锁可被 PTY 写入按住数秒（见 `setScrollOffset` 的同款理由），
        // 写锁会把销毁/切换会话等全部操作一并堵住，而本路径只读注册表。
        let Some(session) = session_handle(id) else {
            throw_session_missing(env, "resetTerminal");
            return Ok(());
        };
        session.lock().reset_terminal();
    });
}

// ══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::parse_extra_env;

    #[test]
    fn extra_env_parses_key_value_lines() {
        assert_eq!(
            parse_extra_env("A=1\nB=x=y\n\n"),
            vec![
                ("A".to_string(), "1".to_string()),
                // 值里的 `=` 保留：按首个 `=` 切分。
                ("B".to_string(), "x=y".to_string()),
            ]
        );
    }

    #[test]
    fn extra_env_skips_malformed_lines() {
        assert_eq!(
            parse_extra_env("NOVALUE\n=empty-key\nOK=2"),
            vec![("OK".to_string(), "2".to_string())],
            "坏行只丢自己，不得带走同组的其余变量"
        );
    }
}
