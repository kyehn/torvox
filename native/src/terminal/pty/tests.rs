use super::env::base_env_with_host;
use super::*;

/// argv 必须以 NULL 结尾：追加 shell 参数的那一步若漏掉结尾，execve 会读到越界内存。
///
/// 判别力：三条 exec 路径（linker + shell、解释器 + shell、直接 shell）共用这一段
/// 收尾逻辑，收尾若丢一个指针，症状是子进程拿到乱码参数或直接崩在 execve。
#[test]
fn shell_arguments_are_appended_with_a_null_terminator() {
    let shell_arguments = vec![
        std::ffi::CString::new("-l").expect("参数不含 NUL"),
        std::ffi::CString::new("-c").expect("参数不含 NUL"),
    ];
    let mut arguments: Vec<*const libc::c_char> = Vec::new();
    arguments.push(std::ptr::null());
    push_shell_arguments(&mut arguments, &shell_arguments);

    assert_eq!(arguments.len(), 4, "两个参数 + 结尾 NULL + 前导占位");
    assert_eq!(
        arguments[1],
        shell_arguments[0].as_ptr(),
        "参数必须按原顺序追加"
    );
    assert_eq!(arguments[2], shell_arguments[1].as_ptr());
    assert!(
        arguments[3].is_null(),
        "argv 必须以 NULL 结尾，否则 execve 会读到越界内存"
    );
}

/// 含 NUL 的文本必须在 fork 前被拒绝：execve 的路径与参数都不能带 NUL。
///
/// 判别力：NUL 出现在参数中时，`CString::new` 会失败；这份错误必须以 `Fork(EINVAL)`
/// 的形式在 fork 之前返回，否则子进程会带着被截断的路径启动。
#[test]
fn text_with_nul_is_rejected_before_fork() {
    let error = cstring_without_null(b"sh\0ell", "shell path").expect_err("含 NUL 必须被拒绝");
    assert!(
        matches!(error, PtyError::Fork(Errno::EINVAL)),
        "expected Fork(EINVAL), got {error:?}"
    );
}

/// linker 路径随架构而变：64 位架构用 linker64。
///
/// 判别力：写死单一路径会让 32 位设备 exec 失败（linker64 不存在），
/// 而「两条路径各写一份」时新增架构支持会漏改一处。
#[test]
fn linker_path_follows_the_architecture() {
    let linker = linker_path();
    assert!(
        linker.starts_with("/system/bin/linker"),
        "linker 路径须在 /system/bin 下：{linker}"
    );
    let expected = if cfg!(any(target_arch = "aarch64", target_arch = "x86_64")) {
        "/system/bin/linker64"
    } else {
        "/system/bin/linker"
    };
    assert_eq!(linker, expected);
}

/// prefix 判据必须以 `prefix/` 为界：只看前缀开头会让 `<prefix>_evil/bin/sh`
/// 被当成 prefix 下的可执行文件，空 prefix 也不能把任意路径算成 prefix 下。
///
/// 判别力：shell 路径与解释器路径共用这一判据，判据放宽一次就等于放行
/// prefix 目录树之外的可执行文件。
#[test]
fn under_prefix_requires_the_directory_separator() {
    assert!(
        under_prefix(
            "/data/data/com.termux/files/usr/bin/bash",
            "/data/data/com.termux/files/usr"
        ),
        "prefix 下的路径必须判为真"
    );
    assert!(
        !under_prefix(
            "/data/data/com.termux/files/usr_evil/bin/bash",
            "/data/data/com.termux/files/usr"
        ),
        "同前缀的兄弟目录不得判为 prefix 下"
    );
    assert!(
        !under_prefix("/usr/bin/bash", ""),
        "空 prefix 不得把任意路径判为 prefix 下"
    );
    assert!(
        !under_prefix(
            "/data/data/com.termux/files/usr",
            "/data/data/com.termux/files/usr"
        ),
        "prefix 本身不是 prefix 下的路径"
    );
}

/// `Session::spawn` 中 fork 成功后的错误路径上 `Session` 从未构造，
/// 回收只能由主端所有者（`PtyPair::drop`）完成：drop 返回后子进程必须已被
/// waitpid 回收（再查询即 ECHILD），既不得留活子进程也不得留僵尸。
#[test]
fn drop_reaps_child_process() {
    let pty = PtyPair::spawn("/bin/sh", 24, 80, &ShellEnv::default(), None).expect("spawn failed");
    let pid = pty.child_pid();
    drop(pty);

    match nix::sys::wait::waitpid(pid, Some(nix::sys::wait::WaitPidFlag::WNOHANG)) {
        Err(nix::errno::Errno::ECHILD) => {}
        Ok(status) => panic!("drop 后子进程未被回收（僵尸残留）: {status:?}"),
        Err(error) => panic!("waitpid failed: {error}"),
    }
    assert!(
        nix::sys::signal::kill(pid, None).is_err(),
        "child {pid} 仍存活：drop 未终止子进程"
    );
}

/// execve 失败时子进程把确切 errno 写进回报管道，父进程据此判定 execve 真失败。
///
/// 退出码承担不了这件事：shell 被 SIGHUP 杀掉时退出码是 129，与「errno=29」的
/// 旧编码撞车——应用侧曾据此在正常会话收尾时打出 E 级日志。
#[test]
fn exec_failure_reports_exact_errno_through_the_pipe() {
    let mut pty = PtyPair::spawn(
        "/nonexistent/pty-shell-for-exec-failure",
        24,
        80,
        &ShellEnv::default(),
        None,
    )
    .expect("spawn failed");
    let child_pid = pty.child_pid();
    let reader = pty
        .take_exec_failure_reader()
        .expect("exec failure reader must exist");
    // 先等子进程退出再读管道：写端随 exec 关闭（成功）或随退出关闭（失败）。
    let status = nix::sys::wait::waitpid(child_pid, None).expect("waitpid failed");
    assert!(
        matches!(status, nix::sys::wait::WaitStatus::Exited(_, _)),
        "execve 失败时子进程应正常退出，实际 {status:?}"
    );
    assert_eq!(
        read_exec_failure_errno(&reader),
        Some(nix::errno::Errno::ENOENT as i32),
        "回报管道必须给出确切 errno"
    );
}

/// execve 成功时回报管道为空：写端随 exec 关闭，父进程读到 EOF。
#[test]
fn successful_exec_leaves_the_failure_pipe_empty() {
    let mut pty =
        PtyPair::spawn("/bin/sh", 24, 80, &ShellEnv::default(), None).expect("spawn failed");
    let child_pid = pty.child_pid();
    let reader = pty
        .take_exec_failure_reader()
        .expect("exec failure reader must exist");
    nix::sys::signal::kill(child_pid, nix::sys::signal::Signal::SIGKILL).expect("kill failed");
    let _ = nix::sys::wait::waitpid(child_pid, None);
    assert_eq!(
        read_exec_failure_errno(&reader),
        None,
        "execve 成功时管道必须为空"
    );
}

/// 回归钉：EINTR 必须重试，不得当成写入失败。
///
/// resize 的 SIGWINCH 与子进程退出的 SIGCHLD 都会打断 `write`，此前它被原样
/// 抛给调用方，于是 FFI 层记「子进程未在期限内消费按键，已丢弃」——而这批字节
/// 其实一个都没送出去，用户看到的是凭空少掉的一次击键。
///
/// 判别力：断言 `written()` 拿到完整字节；去掉 EINTR 重试分支即报错判红。
#[test]
fn write_all_retries_after_eintr_instead_of_failing() {
    let (mut pty, handle) = crate::terminal::mock_pty::MockPty::new(24, 80);
    pty.interrupt_next_writes(1);

    Pty::write_all(&pty, b"hello", WRITE_DRAIN_TIMEOUT, true)
        .1
        .expect("EINTR 后必须重试而不是报错");

    assert_eq!(handle.written(), b"hello", "字节必须全部送出，一个都不能少");
}

/// 回归钉：连续 EINTR 也不得越过排空期限。
///
/// EINTR 分支不经 EAGAIN 分支的 `wait_writable`（那里才按 deadline 收敛），
/// 没有期限闸时信号不断就会在期限外无限重试。逐帧回写 VT 应答的那条路全程持
/// 会话锁，渲染与看门狗同被按住——期限是那道路的总闸。
///
/// 判别力：去掉期限闸即写入成功（断言判红）。
#[test]
fn write_all_gives_up_at_the_deadline_when_writes_keep_getting_interrupted() {
    let (mut pty, _handle) = crate::terminal::mock_pty::MockPty::new(24, 80);
    // 持续打断到远超期限的时刻：按「次数」计量时额度会先于期限耗尽——release
    // 构建的重试循环比 debug 快一个数量级，100 万次重试在 50ms 内即用尽，打断
    // 随之失效、写入成功，本用例遂在 release 构建里判红。打断窗口给到秒级，
    // 「期限闸缺失」时才会走到「打断结束、写入成功」那条分支（判红仍然成立）。
    pty.interrupt_writes_until(std::time::Instant::now() + std::time::Duration::from_secs(5));

    let (written, result) =
        Pty::write_all(&pty, b"hello", std::time::Duration::from_millis(50), false);

    assert_eq!(written, 0, "一个字节都不该写出去");
    assert_eq!(
        result.expect_err("连续 EINTR 必须按期限放弃").kind(),
        std::io::ErrorKind::WouldBlock,
        "到期须报「未排空」，不得继续无限重试"
    );
}

/// 主端是 `O_NONBLOCK`：PTY 输入缓冲（~4KB）满时 `write` 失败并返回 EAGAIN。
/// 旧实现据此返回 `WouldBlock` 并丢弃剩余字节——粘贴被静默截断、子进程执行
/// 半条命令，VT 应答也会被截断在转义序列中间使子应用永久等待。
///
/// 断言 `write_all` 对超出缓冲的载荷**等待子进程消费**而非报错丢弃。
#[test]
fn write_all_waits_instead_of_dropping_bytes_past_a_full_pty_buffer() {
    let dir = tempfile::tempdir().expect("create temp dir");
    let capture = dir.path().join("pty-write");
    let pty = PtyPair::spawn("/bin/sh", 24, 80, &ShellEnv::default(), None).expect("spawn failed");
    pty.set_nonblocking().expect("set_nonblocking failed");
    let script = format!("sleep 0.2; cat > {}\n", capture.display());
    Pty::write_all(&pty, script.as_bytes(), WRITE_DRAIN_TIMEOUT, true)
        .1
        .expect("write failed");

    // 总量远超 PTY 输入缓冲（~4KB），中途必然 EAGAIN；逐行短行避开内核
    // 规范模式 4095 字符的行长上限。
    let payload = std::iter::repeat_n(
        [PTY_TEST_PAYLOAD_BYTE; PTY_TEST_PAYLOAD_LINE_BYTES],
        PTY_TEST_PAYLOAD_LINES,
    )
    .flatten()
    .chain(std::iter::repeat_n(b'\n', PTY_TEST_PAYLOAD_LINES))
    .collect::<Vec<u8>>();
    assert!(payload.len() > PTY_INPUT_BUFFER_BYTES);

    Pty::write_all(&pty, &payload, WRITE_DRAIN_TIMEOUT, true)
        .1
        .expect("write_all 不得因缓冲满而丢弃字节");

    let deadline = std::time::Instant::now() + Duration::from_secs(PTY_WRITE_TEST_DRAIN_SECS);
    let mut payload_delivered = false;
    while std::time::Instant::now() < deadline {
        if std::fs::metadata(&capture).is_ok_and(|meta| meta.len() > 0) {
            payload_delivered = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(TEST_READ_POLL_STEP_MS));
    }
    assert!(
        payload_delivered,
        "子进程在期限内未读到任何载荷：write_all 交付失败"
    );
}

#[test]
fn spawn_rejects_empty_shell_before_forking() {
    // 护栏：空 shell 曾一路走到 `execve("")`，只换来一个 ENOENT——现象是空会话
    // 加一条「查不到文件」，完全看不出是 shell 没配置。必须在 fork 前明确拒绝。
    let error = PtyPair::spawn("", 24, 80, &ShellEnv::default(), None)
        .err()
        .expect("empty shell must be rejected");
    assert!(
        matches!(error, PtyError::EmptyShell),
        "expected EmptyShell, got {error:?}"
    );
}

#[test]
fn shell_entry_splits_executable_and_arguments() {
    let (executable, arguments) =
        split_shell_entry("/data/data/com.termux/files/usr/bin/bash -l").expect("命令行可解析");
    assert_eq!(executable, "/data/data/com.termux/files/usr/bin/bash");
    assert_eq!(arguments, vec!["-l"]);
    let (single, empty) = split_shell_entry("/system/bin/sh").expect("命令行可解析");
    assert_eq!(single, "/system/bin/sh");
    assert!(empty.is_empty());
    // 带空格的参数：上游按 shell 引号规则解析，本项目不再把引号当普通字符。
    let (executable, arguments) =
        split_shell_entry("/system/bin/sh -c 'echo a b'").expect("引号闭合");
    assert_eq!(executable, "/system/bin/sh");
    assert_eq!(arguments, vec!["-c", "echo a b"]);
}

#[test]
fn malformed_shell_entry_reports_the_offending_command() {
    let error = split_shell_entry("/system/bin/sh 'unclosed").expect_err("引号未闭合必须报错");
    assert!(
        matches!(error, PtyError::InvalidShellCommand(command) if command == "/system/bin/sh 'unclosed")
    );
}

fn test_env() -> ShellEnv {
    ShellEnv {
        home: "/tmp/test_home".to_string(),
        working_directory: "/tmp/test_home".to_string(),
        ..ShellEnv::default()
    }
}

/// 测试读取缓冲（单次 `read` 上限）与轮询节拍：`read_until` 的截止、
/// 步长与 `double_write` 的尝试次数/最小输出。
const TEST_READ_BUF_SIZE: usize = 4096;
const TEST_READ_DEADLINE_SECS: u64 = 2;
const TEST_READ_POLL_STEP_MS: u64 = 10;
const TEST_READ_ATTEMPTS: usize = 50;
const TEST_MIN_OUTPUT_LEN: usize = 200;

/// 写入排空测试的读取上限：远大于实测耗时，只为在异常时给出确定的失败而非挂起。
const PTY_WRITE_TEST_DRAIN_SECS: u64 = 10;

/// 每行远小于内核规范模式行长上限（4095），行数足够多使总量远超
/// PTY 输入缓冲（~4KB）——那才是 EAGAIN 的真实触发条件。
const PTY_TEST_PAYLOAD_LINE_BYTES: usize = 1000;
const PTY_TEST_PAYLOAD_LINES: usize = 16;

/// 载荷字节取值，命令文本中不含该字节。
const PTY_TEST_PAYLOAD_BYTE: u8 = b'z';

/// Linux tty 线路缓冲上限（`N_TTY_BUF_SIZE`）：超过即触发 EAGAIN。
const PTY_INPUT_BUFFER_BYTES: usize = 4096;

/// DESIGN 声明的规范路径常量（测试断言专用）：生产代码经调用方
///（Kotlin `filesDir`）传入，绝不硬编码；此处断言规范值本身。
const TEST_PREFIX: &str = "/data/data/com.termux/files/usr";
const TEST_TMPDIR: &str = "/data/data/com.termux/files/usr/tmp";

/// 读一次 PTY 并追加到 `output`：无数据时按固定步长休眠后续读，其它错误返回 `false`
/// 让调用方停止。返回调用方是否可以继续下一轮。
fn read_available(pty: &PtyPair, buffer: &mut [u8], output: &mut Vec<u8>) -> bool {
    use crate::terminal::pty::Pty;

    match Pty::read(pty, buffer) {
        Ok(byte_count) => {
            output.extend_from_slice(&buffer[..byte_count]);
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            std::thread::sleep(Duration::from_millis(TEST_READ_POLL_STEP_MS));
            true
        }
        Err(_) => false,
    }
}

/// 读取 PTY 输出直到出现 `needle`（截止见 `TEST_READ_DEADLINE_SECS`）；返回已读内容，调用方自行断言。
fn read_until(pty: &PtyPair, needle: &[u8]) -> Vec<u8> {
    let mut buffer = [0u8; TEST_READ_BUF_SIZE];
    let mut output = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(TEST_READ_DEADLINE_SECS);
    while std::time::Instant::now() < deadline {
        if !read_available(pty, &mut buffer, &mut output) {
            break;
        }
        if output.windows(needle.len()).any(|window| window == needle) {
            break;
        }
    }
    output
}

/// 按给定环境起一个 shell 会话并写出首条命令。
///
/// 工作目录生效、工作目录缺失回退、PATH 前缀三处用例共享同一段夹具：抄三份时，
/// 改一处（起进程参数、非阻塞设置、写入期限）漏改另两处，三个用例会以不同口径
/// 测同一件事。夹具只此一份，调用点各自的断言强度不变。
fn spawn_shell_and_write(env: &ShellEnv, command: &[u8]) -> PtyPair {
    use crate::terminal::pty::Pty;

    let pty = PtyPair::spawn("/bin/sh", 24, 80, env, None).expect("spawn failed");
    pty.set_nonblocking().expect("set_nonblocking failed");
    Pty::write_all(&pty, command, WRITE_DRAIN_TIMEOUT, true)
        .1
        .expect("write failed");
    pty
}

/// 写入一份临时文件并解析其 shebang；文件名与内容由调用点决定。
fn read_shebang_script(
    name: &str,
    content: impl AsRef<[u8]>,
) -> Option<(std::ffi::CString, Option<std::ffi::CString>)> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, content).unwrap();
    read_shebang_interpreter(path.to_str().unwrap())
}

#[test]
fn shebang_plain_interpreter_parses() {
    let (interpreter, argument) =
        read_shebang_script("terminal-shebang-plain.sh", "#!/system/bin/sh\nset -eu\n").unwrap();
    assert_eq!(interpreter.to_str().unwrap(), "/system/bin/sh");
    assert!(argument.is_none());
}

#[test]
fn shebang_single_argument_parses() {
    let (interpreter, argument) =
        read_shebang_script("terminal-shebang-arg.sh", "#!/system/bin/sh -eu\n").unwrap();
    assert_eq!(interpreter.to_str().unwrap(), "/system/bin/sh");
    assert_eq!(argument.unwrap().to_str().unwrap(), "-eu");
}

#[test]
fn shebang_multi_token_argument_stays_single_argument() {
    // 内核把解释器之后的整行作为单个参数：`env -S` 依赖这一点拆出 `python3 -u`。
    let (interpreter, argument) =
        read_shebang_script("terminal-shebang-env.sh", "#!/usr/bin/env -S python3 -u\n").unwrap();
    assert_eq!(interpreter.to_str().unwrap(), "/usr/bin/env");
    assert_eq!(argument.unwrap().to_str().unwrap(), "-S python3 -u");
}

#[test]
fn shebang_nul_terminates_line() {
    // 内核按 C 字符串复制参数，NUL 之后的内容被忽略。
    let (interpreter, argument) =
        read_shebang_script("terminal-shebang-nul.sh", b"#!/bin/sh -eu\0ignored\n").unwrap();
    assert_eq!(interpreter.to_str().unwrap(), "/bin/sh");
    assert_eq!(argument.unwrap().to_str().unwrap(), "-eu");
}

#[test]
fn shebang_trims_surrounding_blanks() {
    let (interpreter, argument) =
        read_shebang_script("terminal-shebang-blanks.sh", "#!  /bin/sh   -eu  \n").unwrap();
    assert_eq!(interpreter.to_str().unwrap(), "/bin/sh");
    assert_eq!(argument.unwrap().to_str().unwrap(), "-eu");
}

#[test]
fn shebang_truncated_interpreter_returns_none() {
    assert!(
        read_shebang_script(
            "terminal-shebang-truncated.sh",
            format!("#!{}", "a".repeat(300))
        )
        .is_none()
    );
}

#[test]
fn shebang_missing_returns_none() {
    assert!(
        read_shebang_script("terminal-shebang-plain-bin", [0x7fu8, b'E', b'L', b'F', 2],).is_none()
    );
}

#[test]
fn shebang_bare_marker_returns_none() {
    assert!(read_shebang_script("terminal-shebang-bare.sh", "#!").is_none());
}

#[test]
fn base_env_includes_xterm_256color() {
    let env = base_env_with_host(None, &|_| None, &|_| false);
    assert!(
        env.iter()
            .any(|(key, value)| key == "TERM" && value == "xterm-256color")
    );
}

#[test]
fn build_env_adds_kitty_vars_only_when_enabled() {
    let mut env = ShellEnv::default();
    let has_kitty = |env: &ShellEnv| {
        super::env::build_env(env)
            .iter()
            .any(|(key, _)| key.starts_with("KITTY_"))
    };
    assert!(!has_kitty(&env), "开关关闭时不得出现任何 KITTY_* 变量");

    env.kitty_listen_on = Some("unix:@terminal-1".to_string());
    env.kitty_window_id = Some(7);
    let values: std::collections::HashMap<String, String> =
        super::env::build_env(&env).into_iter().collect();
    assert_eq!(
        values.get("KITTY_LISTEN_ON").map(String::as_str),
        Some("unix:@terminal-1")
    );
    assert_eq!(values.get("KITTY_WINDOW_ID").map(String::as_str), Some("7"));

    // 半开状态（只有地址没有 id）不得下发任何 KITTY_*：两项必须成对。
    env.kitty_window_id = None;
    assert!(!has_kitty(&env));
}

#[test]
fn build_env_appends_extra_vars() {
    let env = ShellEnv {
        kitty_listen_on: Some("unix:@terminal-1".to_string()),
        kitty_window_id: Some(7),
        extra_env: vec![("REMOTE_VAR".to_string(), "42".to_string())],
        ..Default::default()
    };
    let result = super::env::build_env(&env);
    assert!(
        result
            .iter()
            .any(|(key, value)| key == "REMOTE_VAR" && value == "42"),
        "附加变量必须进入子进程环境"
    );
    assert!(
        result
            .iter()
            .any(|(key, value)| key == "KITTY_WINDOW_ID" && value == "7"),
        "内建变量保持原值"
    );
}

/// 断言每个键都被作为保留环境变量拒绝。
///
/// 有引导前缀与无引导前缀（failsafe）两个用例共用：判据恒为
/// `ReservedEnvVar(name)` 且 `name` 等于键。
fn assert_reserved_extra_env_rejected(base: &ShellEnv, keys: &[&str]) {
    for &key in keys {
        let env = ShellEnv {
            extra_env: vec![(key.to_string(), "x".to_string())],
            ..base.clone()
        };
        let rejected = super::env::validate_extra_env(&env);
        assert!(
            matches!(&rejected, Err(crate::terminal::pty::PtyError::ReservedEnvVar(name)) if name == key),
            "{key} 必须被拒绝: {rejected:?}"
        );
    }
}

#[test]
fn reserved_extra_env_is_rejected_before_spawn() {
    // PREFIX/TMPDIR 只在有引导前缀时进入环境，故带上 prefix 一并覆盖。
    let base = ShellEnv {
        prefix: Some("/data/data/com.termux/files/usr".to_string()),
        ..Default::default()
    };
    assert_reserved_extra_env_rejected(
        &base,
        &[
            "HOME",
            "PATH",
            "PREFIX",
            "TMPDIR",
            "KITTY_WINDOW_ID",
            "KITTY_LISTEN_ON",
            "LD_PRELOAD",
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
            "ANDROID_ROOT",
            "EXTERNAL_STORAGE",
            "BOOTCLASSPATH",
            "TERMUX_VERSION",
        ],
    );
    let allowed = ShellEnv {
        extra_env: vec![("REMOTE_VAR".to_string(), "42".to_string())],
        ..Default::default()
    };
    assert!(
        super::env::validate_extra_env(&allowed).is_ok(),
        "普通变量必须放行"
    );
}

#[test]
fn reserved_extra_env_is_rejected_even_when_builtin_is_absent() {
    // failsafe（无 prefix）且宿主没有 PATH 时，条件产出的键仍须拒绝；
    // 否则 extra_env 可注入 PREFIX/TMPDIR/PATH 等，与后续会话认知分裂。
    assert_reserved_extra_env_rejected(
        &ShellEnv::default(),
        &[
            "PREFIX",
            "TMPDIR",
            "PATH",
            "TERM",
            "LANG",
            "COLORTERM",
            "HOME",
        ],
    );
}

#[test]
fn malformed_extra_env_is_rejected_before_spawn() {
    for (key, value) in [
        ("", "x"),
        ("A=B", "x"),
        ("A\0B", "x"),
        ("A\nB", "x"),
        ("A", "x\0y"),
        ("A", "x\ny"),
        ("BASH_FUNC_echo%%", "() { echo pwned; }"),
        ("1ABC", "x"),
        ("A-B", "x"),
        ("A.B", "x"),
        ("A B", "x"),
    ] {
        let env = ShellEnv {
            extra_env: vec![(key.to_string(), value.to_string())],
            ..Default::default()
        };
        let rejected = super::env::validate_extra_env(&env);
        assert!(
            matches!(&rejected, Err(crate::terminal::pty::PtyError::InvalidEnvVar(name)) if name == key),
            "非法键值 {key:?}={value:?} 必须被拒绝: {rejected:?}"
        );
    }
    let empty_value = ShellEnv {
        extra_env: vec![("EMPTY_VALUE".to_string(), String::new())],
        ..Default::default()
    };
    assert!(
        super::env::validate_extra_env(&empty_value).is_ok(),
        "空值本身是合法环境变量"
    );
}

#[test]
fn base_env_is_minimal_set() {
    // 固定契约：宿主环境为空时 `base_env` 只产出 TERM/COLORTERM/LANG；
    // 无 PREFIX 时不产出 PREFIX/TMPDIR（规范未声明无引导程序会话的取值）。
    // 不能直接断言 `base_env`：CI 会导出 ANDROID_ROOT/EXTERNAL_STORAGE。
    let keys: std::collections::BTreeSet<String> = base_env_with_host(None, &|_| None, &|_| false)
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    let expected: std::collections::BTreeSet<String> = ["COLORTERM", "LANG", "TERM"]
        .into_iter()
        .map(str::to_string)
        .collect();
    assert_eq!(keys, expected);
}

#[test]
fn base_env_forwards_only_present_host_vars() {
    // 规范透传（封闭）：宿主中存在的变量按原值转发，不存在的省略。
    let host = std::collections::HashMap::from([
        ("ANDROID_ROOT".to_string(), "/system".to_string()),
        ("EXTERNAL_STORAGE".to_string(), "/sdcard".to_string()),
    ]);
    let env = base_env_with_host(None, &|key| host.get(key).cloned(), &|_| false);
    assert!(
        env.iter()
            .any(|(key, value)| key == "ANDROID_ROOT" && value == "/system"),
    );
    assert!(
        env.iter()
            .any(|(key, value)| key == "EXTERNAL_STORAGE" && value == "/sdcard"),
    );
    assert!(env.iter().all(|(key, _)| key != "ANDROID_DATA"));
}

#[test]
fn base_env_includes_lang() {
    let env = base_env_with_host(None, &|_| None, &|_| false);
    assert!(
        env.iter()
            .any(|(key, value)| key == "LANG" && value == "en_US.UTF-8")
    );
}

#[test]
fn base_env_omits_tmpdir_without_prefix() {
    // 规范只声明 TMPDIR = files/usr/tmp；无 PREFIX 时不存在合法的 TMPDIR 取值，
    // 不得回退到未声明路径（DESIGN Bootstrap 节白名单 + 禁止未声明回退）。
    let env = base_env_with_host(None, &|_| None, &|_| false);
    assert!(!env.iter().any(|(key, _)| key == "TMPDIR"));
}

#[test]
fn base_env_includes_prefix_and_tmpdir_when_set() {
    let env = base_env_with_host(Some(TEST_PREFIX), &|_| None, &|_| false);
    assert!(
        env.iter()
            .any(|(key, value)| key == "PREFIX" && value == TEST_PREFIX)
    );
    assert!(
        env.iter()
            .any(|(key, value)| key == "TMPDIR" && value == TEST_TMPDIR)
    );
}

/// 宿主 PATH 固定为 `/system/bin` 的环境构造：三条 PATH 合成用例共用。
fn env_with_host_path(prefix: Option<&str>, prefix_bin_exists: bool) -> Vec<(String, String)> {
    base_env_with_host(
        prefix,
        &|key| (key == "PATH").then(|| "/system/bin".to_string()),
        &|dir| prefix_bin_exists && prefix.is_some_and(|prefix| dir == format!("{prefix}/bin")),
    )
}

/// PATH 合成：Termux 的 bin 目录在前、宿主 PATH 在后。
///
/// 判别力：宿主 PATH 若被丢弃（只设 `{prefix}/bin`），系统命令
/// （`am`/`pm`/`getprop`）无法按名解析——DESIGN Shell 节要求原 PATH 保留。
#[test]
fn base_env_keeps_host_path_after_prefix_bin() {
    let env = env_with_host_path(Some(TEST_PREFIX), true);
    assert!(
        env.iter()
            .any(|(key, value)| key == "PATH" && value == &format!("{TEST_PREFIX}/bin:/system/bin")),
        "PATH 必须保留宿主原值并带上 prefix bin，实际：{env:?}"
    );
}

/// prefix 的 bin 目录不存在时不把它写进 PATH（不得指向不存在的目录）。
#[test]
fn base_env_omits_missing_prefix_bin_from_path() {
    let env = env_with_host_path(Some(TEST_PREFIX), false);
    assert!(
        env.iter()
            .any(|(key, value)| key == "PATH" && value == "/system/bin"),
        "目录不存在时 PATH 只能是宿主原值，实际：{env:?}"
    );
}

/// failsafe（无 prefix）时保留宿主 PATH，不附加 Termux 的 bin 目录。
#[test]
fn base_env_keeps_host_path_without_prefix() {
    let env = env_with_host_path(None, false);
    assert!(
        env.iter()
            .any(|(key, value)| key == "PATH" && value == "/system/bin"),
        "failsafe 会话必须保留宿主 PATH，实际：{env:?}"
    );
    assert!(
        !env.iter()
            .any(|(key, value)| key == "PATH" && value.contains("termux")),
        "failsafe 会话不得附加 Termux 的 bin 目录，实际：{env:?}"
    );
}

/// 宿主没有 PATH 时只给 prefix 的 bin 目录，不凭空造出分隔符。
#[test]
fn base_env_uses_prefix_bin_without_host_path() {
    let env = base_env_with_host(Some(TEST_PREFIX), &|_| None, &|_| true);
    assert!(
        env.iter()
            .any(|(key, value)| key == "PATH" && value == &format!("{TEST_PREFIX}/bin")),
        "宿主无 PATH 时 PATH 只含 prefix bin，实际：{env:?}"
    );
}

#[test]
fn build_env_includes_term() {
    let env = test_env();
    let result = build_env(&env);
    assert!(
        result
            .iter()
            .any(|(key, value)| key == "TERM" && value == "xterm-256color")
    );
}

#[test]
fn build_env_omits_shell_hooks() {
    let result = build_env(&test_env());
    // DESIGN 禁止注入 PROMPT_COMMAND 与 ENV：标题与提示符由 shell 自己决定。
    assert!(!result.iter().any(|(key, _)| key == "PROMPT_COMMAND"));
    assert!(!result.iter().any(|(key, _)| key == "ENV"));
}

#[test]
fn build_env_includes_colorterm() {
    let env = test_env();
    let result = build_env(&env);
    assert!(
        result
            .iter()
            .any(|(key, value)| key == "COLORTERM" && value == "truecolor")
    );
}

#[test]
fn build_env_includes_home_from_env() {
    let env = test_env();
    let result = build_env(&env);
    assert!(
        result
            .iter()
            .any(|(key, value)| key == "HOME" && value == "/tmp/test_home")
    );
}

#[test]
fn build_env_emits_prefix_pairs() {
    let mut env = test_env();
    env.prefix = Some(TEST_PREFIX.to_string());
    let result = build_env(&env);
    for (key, value) in [
        ("PREFIX", TEST_PREFIX),
        ("TERMUX_PREFIX_DIR_PATH", TEST_PREFIX),
        ("TMPDIR", TEST_TMPDIR),
        ("TERMUX_TMP_PREFIX_DIR_PATH", TEST_TMPDIR),
        ("TERMUX_VERSION", TERMUX_VERSION),
        ("TERMUX_HOME_DIR_PATH", "/tmp/test_home"),
    ] {
        assert!(
            result
                .iter()
                .any(|(entry_key, entry_value)| entry_key == key && entry_value == value),
            "missing {key}={value}"
        );
    }
}

#[test]
fn build_env_rejects_unlisted_variables() {
    let mut env = test_env();
    env.prefix = Some(TEST_PREFIX.to_string());
    let result = build_env(&env);
    for key in [
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "PWD",
        "USER",
        "SHELL",
        "LINES",
        "COLUMNS",
        "SSL_CERT_FILE",
        "CURL_CA_BUNDLE",
    ] {
        assert!(
            !result.iter().any(|(entry_key, _)| entry_key == key),
            "unlisted variable {key} must not be set"
        );
    }
    for (key, _) in &result {
        assert!(
            !key.starts_with("TERMUX__") && !key.starts_with("TERMUX_APP__"),
            "undeclared variable {key} must not be set"
        );
    }
}

#[test]
fn build_env_without_prefix_omits_prefix_vars() {
    let result = build_env(&test_env());
    for key in [
        "PREFIX",
        "TERMUX_PREFIX_DIR_PATH",
        "TMPDIR",
        "TERMUX_TMP_PREFIX_DIR_PATH",
    ] {
        assert!(
            !result.iter().any(|(name, _)| name == key),
            "{key} must be absent without a prefix, got {result:?}"
        );
    }
}

#[test]
fn spawn_and_read_shell() {
    let pty = spawn_shell_and_write(&ShellEnv::default(), b"echo hello_vt\n");

    let output = read_until(&pty, b"hello_vt");
    assert!(
        output.windows(8).any(|window| window == b"hello_vt"),
        "did not see 'hello_vt' in output: {}",
        String::from_utf8_lossy(&output)
    );
}

#[test]
fn spawn_seeds_24x80_winsize() {
    // 在任何 UI 驱动的 resize 之前，TIOCGWINSZ 必须返回种子值 24x80，
    // 使 shell（行编辑器等）不会看到 0x0。
    let pty = PtyPair::spawn("/bin/sh", 24, 80, &ShellEnv::default(), None).expect("spawn failed");
    let (rows, cols) = pty.get_winsize().expect("TIOCGWINSZ failed");
    assert_eq!(
        rows, 24,
        "seeded rows must be 24 before any resize, got {rows}"
    );
    assert_eq!(
        cols, 80,
        "seeded cols must be 80 before any resize, got {cols}"
    );
}

#[test]
fn resize_reflected_in_get_winsize() {
    let pty = PtyPair::spawn("/bin/sh", 24, 80, &ShellEnv::default(), None).expect("spawn failed");
    pty.resize(40, 120).expect("resize failed");
    let (rows, cols) = pty.get_winsize().expect("TIOCGWINSZ failed");
    assert_eq!(
        (rows, cols),
        (40, 120),
        "resize must be reflected in TIOCGWINSZ"
    );
}

#[test]
fn set_pixel_size_reflected_in_winsize() {
    // `ws_xpixel`/`ws_ypixel` 必须送达内核，像素感知的程序（icat、全屏 TUI）
    // 才能自行定尺寸；像素字段为 0 会导致错渲。TIOCSWINSZ 会整体替换结构体，
    // 故 `set_pixel_size` 必须保留 rows/cols。
    let pty = PtyPair::spawn("/bin/sh", 24, 80, &ShellEnv::default(), None).expect("spawn failed");
    pty.set_pixel_size(640, 480).expect("set_pixel_size failed");
    let mut winsize = nix::pty::Winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let master_fd = pty
        .master_borrowed_fd()
        .expect("真实 PTY 必须提供主端 fd")
        .as_raw_fd();
    // SAFETY: TIOCGWINSZ 把格式良好的 Winsize 结构写入 `winsize`；
    // fd 自有且有效。返回值已做检查。
    let result = unsafe { libc::ioctl(master_fd, libc::TIOCGWINSZ, &mut winsize) };
    assert_eq!(result, 0, "TIOCGWINSZ ioctl must succeed");
    assert_eq!(
        (winsize.ws_row, winsize.ws_col),
        (24, 80),
        "set_pixel_size must preserve rows/cols"
    );
    assert_eq!(
        (winsize.ws_xpixel, winsize.ws_ypixel),
        (640, 480),
        "set_pixel_size must write pixel fields to the kernel"
    );
}

/// 内核 winsize 是下游副本，几何的唯一权威是 `PtyPair` 的缓存。
///
/// 并发场景：`resize`（UI 线程）刚把新行列写进内核，而 `set_pixel_size`（渲染线程）
/// 若先 `TIOCGWINSZ` 读回旧结构再整份写回，就会把对方刚写的行列回退成旧值。
/// 这里直接把内核改成不一致的旧值（等价于另一线程写下的旧结构）再调
/// `set_pixel_size`：它必须按缓存的行列写回，而不是把不一致原样保留。
#[test]
fn set_pixel_size_writes_the_cached_geometry_not_the_stale_kernel_copy() {
    let pty = PtyPair::spawn("/bin/sh", 24, 80, &ShellEnv::default(), None).expect("spawn failed");
    pty.resize(40, 120).expect("resize failed");
    let master_fd = pty
        .master_borrowed_fd()
        .expect("真实 PTY 必须提供主端 fd")
        .as_raw_fd();
    let stale = nix::pty::Winsize {
        ws_row: 1,
        ws_col: 2,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCSWINSZ 从 `stale` 读取格式良好的 Winsize 结构；fd 自有且有效。
    let written = unsafe { libc::ioctl(master_fd, libc::TIOCSWINSZ, &raw const stale) };
    assert_eq!(written, 0, "TIOCSWINSZ ioctl must succeed");
    pty.set_pixel_size(640, 480).expect("set_pixel_size failed");
    let (rows, cols) = pty.get_winsize().expect("TIOCGWINSZ failed");
    assert_eq!(
        (rows, cols),
        (40, 120),
        "行列必须按缓存写回：保留内核里的旧值就是并发 resize 的丢失更新"
    );
}

#[test]
fn child_pid_is_positive() {
    let pty = PtyPair::spawn("/bin/sh", 24, 80, &ShellEnv::default(), None).expect("spawn failed");
    let pid = pty.child_pid();
    assert!(
        pid.as_raw() > 0,
        "child PID should be positive, got {pid:?}"
    );
}

#[test]
fn drop_closes_master_fd() {
    // `PtyPair` 的析构必须能无阻塞完成；信号投递与子进程回收由
    // `Session::drop()` 负责。
    let _pty = PtyPair::spawn("/bin/sh", 24, 80, &ShellEnv::default(), None).expect("spawn failed");
    // `PtyPair` 在作用域末尾于此析构——不得阻塞。
}

#[test]
fn child_survives_without_session_kill() {
    // `PtyPair::drop()` 关闭主端 fd，内核据此向从端的前台进程组发送 SIGHUP
    // （见 pts(4)）。子进程**可能**因 SIGHUP 死亡——这是预期的内核行为。
    // 本测试验证的是：析构不阻塞、不 panic，也不调用 waitpid（回收是
    // `Session::drop()` 的职责）。
    let child = {
        let pty =
            PtyPair::spawn("/bin/sh", 24, 80, &ShellEnv::default(), None).expect("spawn failed");
        pty.child_pid()
    };
    std::thread::sleep(Duration::from_millis(100));
    // 子进程可能存活（SIGTERM 成功）或已死（ESRCH），两者皆可。
    // 关键不变式：不 panic、不挂起。
    let result = nix::sys::signal::kill(child, nix::sys::signal::Signal::SIGTERM);
    assert!(
        matches!(result, Ok(()) | Err(nix::errno::Errno::ESRCH)),
        "SIGTERM to child after PtyPair drop must be Ok or ESRCH, got {result:?}"
    );
    // 仍存活则清理。
    let _ = nix::sys::signal::kill(child, nix::sys::signal::Signal::SIGKILL);
    let _ = nix::sys::wait::waitpid(child, Some(nix::sys::wait::WaitPidFlag::WNOHANG));
}

#[test]
fn pty_error_display_works() {
    let display = format!("{}", PtyError::Open(nix::errno::Errno::EINVAL.into()));
    assert!(
        display.contains("failed to open pseudoterminal"),
        "PtyError::Open Display should describe the failure, got: {display}"
    );
    let fork_display = format!("{}", PtyError::Fork(nix::errno::Errno::EINVAL));
    assert!(
        fork_display.contains("fork failed"),
        "PtyError::Fork Display should describe the failure, got: {fork_display}"
    );
    let resize_display = format!("{}", PtyError::Resize(nix::errno::Errno::EINVAL));
    assert!(
        resize_display.contains("TIOCSWINSZ"),
        "PtyError::Resize Display should describe the failure, got: {resize_display}"
    );
}

#[test]
fn chdir_changes_working_directory() {
    let temp_dir = tempfile::tempdir().expect("create test dir failed");

    let env = ShellEnv {
        working_directory: temp_dir.path().to_string_lossy().to_string(),
        ..ShellEnv::default()
    };

    let pty = spawn_shell_and_write(&env, b"pwd\n");

    let output = read_until(&pty, temp_dir.path().to_string_lossy().as_bytes());
    assert!(
        output
            .windows(temp_dir.path().to_string_lossy().len())
            .any(|window| window == temp_dir.path().to_string_lossy().as_bytes()),
        "did not see working directory '{}' in pwd output: {}",
        temp_dir.path().display(),
        String::from_utf8_lossy(&output)
    );
}

/// 工作目录不存在时按提示真的回退到 `/`：此前只写提示、不改 cwd，shell 继承
/// 父进程的 cwd（宿主测试里就是仓库目录），与告知用户的路径不符。
#[test]
fn missing_working_directory_falls_back_to_root() {
    let temp_dir = tempfile::tempdir().expect("create test dir failed");
    let missing = temp_dir.path().join("no-such-working-directory");
    let env = ShellEnv {
        working_directory: missing.to_string_lossy().to_string(),
        ..ShellEnv::default()
    };

    let pty = spawn_shell_and_write(&env, b"echo cwd-fallback:$(pwd)\n");

    const NEEDLE: &[u8] = b"cwd-fallback:/\r\n";
    let output = read_until(&pty, NEEDLE);
    assert!(
        output.windows(NEEDLE.len()).any(|window| window == NEEDLE),
        "missing cwd must fall back to '/', got: {}",
        String::from_utf8_lossy(&output)
    );
}

/// 子进程实际拿到的 PATH：Termux 的 bin 目录在前，宿主 PATH 保留在其后。
///
/// 判别力：`base_env` 层的断言只覆盖合成逻辑；此处经真实 fork/execve 查看
/// 子进程的 `PATH` 本身——合成结果未真正进 env 时，只有这里能发现。
#[test]
fn spawned_child_sees_prefix_bin_first_in_path() {
    let prefix = tempfile::tempdir().expect("create prefix dir");
    std::fs::create_dir_all(prefix.path().join("bin")).expect("create prefix bin dir");
    let prefix_path = prefix
        .path()
        .to_str()
        .expect("utf-8 prefix path")
        .to_string();
    let env = ShellEnv {
        prefix: Some(prefix_path.clone()),
        ..ShellEnv::default()
    };

    let pty = spawn_shell_and_write(&env, b"echo \"PATH-is:$PATH\"\n");

    let needle = format!("PATH-is:{prefix_path}/bin");
    let output = read_until(&pty, needle.as_bytes());
    assert!(
        output
            .windows(needle.len())
            .any(|window| window == needle.as_bytes()),
        "child PATH must start with '{prefix_path}/bin', got: {}",
        String::from_utf8_lossy(&output)
    );
}

#[test]
fn configure_raw_mode_sets_iutf8_and_clears_ixon_ixoff() {
    let pty = PtyPair::spawn("/bin/sh", 24, 80, &ShellEnv::default(), None).expect("spawn failed");
    let fd = pty
        .master_borrowed_fd()
        .expect("真实 PTY 必须提供主端 fd")
        .as_raw_fd();

    // 施加与子进程在从端相同的 raw 模式配置。
    configure_raw_mode(fd).expect("configure_raw_mode failed");

    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: `tcgetattr` 是简单系统调用包装；`fd` 是有效且自有的 PTY 主端描述符，
    // 读取其 termios 安全。
    unsafe {
        assert_eq!(
            libc::tcgetattr(fd, termios.as_mut_ptr()),
            0,
            "tcgetattr failed: {}",
            std::io::Error::last_os_error()
        );
    }
    // SAFETY: 上一步 `tcgetattr` 返回 0（已断言），`termios` 此时已完全初始化。
    let termios = unsafe { termios.assume_init() };

    let iutf8_set = (termios.c_iflag & libc::IUTF8) != 0;
    let ixon_cleared = (termios.c_iflag & libc::IXON) == 0;
    let ixoff_cleared = (termios.c_iflag & libc::IXOFF) == 0;

    assert!(iutf8_set, "IUTF8 must be set on the PTY line discipline");
    assert!(ixon_cleared, "IXON (software flow control) must be cleared");
    assert!(
        ixoff_cleared,
        "IXOFF (software flow control) must be cleared"
    );
}

#[test]
fn double_write_then_read_does_not_panic() {
    use crate::terminal::pty::Pty;

    let pty = spawn_shell_and_write(&ShellEnv::default(), b"echo a\n");
    Pty::write_all(&pty, b"echo b\n", WRITE_DRAIN_TIMEOUT, true)
        .1
        .expect("second write must succeed");

    let mut buffer = [0u8; TEST_READ_BUF_SIZE];
    let mut output = Vec::new();
    for _ in 0..TEST_READ_ATTEMPTS {
        if !read_available(&pty, &mut buffer, &mut output) {
            break;
        }
        if output.len() > TEST_MIN_OUTPUT_LEN {
            break;
        }
    }
    assert!(
        !output.is_empty(),
        "must read at least some output after two writes"
    );
    let text = String::from_utf8_lossy(&output);
    assert!(
        text.contains('a') || text.contains('b'),
        "output must contain echoed text"
    );
}

/// 子进程不得继承父进程的信号处置或阻塞集合。
///
/// 判别力：父进程忽略 SIGUSR1 并阻塞 SIGUSR2 后启动的子进程若仍带着这些状态，
/// `/proc/self/status` 的 SigIgn/SigBlk 对应位非零。这里只断言这两个信号位：
/// `/bin/sh` 自身可能忽略作业控制相关信号，全零断言会被 shell 行为误伤。
#[test]
fn child_resets_inherited_signal_dispositions_and_mask() {
    let pty = {
        // 进程级处置改动只在 fork 瞬间需要，spawn 返回后立刻恢复，避免影响并行用例。
        let previous_usr1 = unsafe { libc::signal(libc::SIGUSR1, libc::SIG_IGN) };
        let mut blocked: libc::sigset_t = unsafe { std::mem::zeroed() };
        unsafe {
            libc::sigemptyset(&mut blocked);
            libc::sigaddset(&mut blocked, libc::SIGUSR2);
            libc::pthread_sigmask(libc::SIG_BLOCK, &blocked, std::ptr::null_mut());
        }
        let pty = PtyPair::spawn(
            "/bin/sh -c 'grep -E \"^Sig(Ign|Blk):\" /proc/self/status; echo END'",
            24,
            80,
            &test_env(),
            None,
        )
        .expect("spawn failed");
        unsafe {
            libc::signal(libc::SIGUSR1, previous_usr1);
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &blocked, std::ptr::null_mut());
        }
        pty
    };
    pty.set_nonblocking().expect("set_nonblocking failed");
    let output = read_until(&pty, b"END");
    let text = String::from_utf8_lossy(&output);
    let mask_for = |prefix: &str| -> Option<u64> {
        text.lines().find_map(|line| {
            line.strip_prefix(prefix)
                .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        })
    };
    let ignored = mask_for("SigIgn:").unwrap_or_else(|| panic!("missing SigIgn in output: {text}"));
    let blocked = mask_for("SigBlk:").unwrap_or_else(|| panic!("missing SigBlk in output: {text}"));
    assert_eq!(
        ignored & (1 << (libc::SIGUSR1 as u32 - 1)),
        0,
        "child inherited ignored SIGUSR1: {text}"
    );
    assert_eq!(
        blocked & (1 << (libc::SIGUSR2 as u32 - 1)),
        0,
        "child inherited blocked SIGUSR2: {text}"
    );
}
