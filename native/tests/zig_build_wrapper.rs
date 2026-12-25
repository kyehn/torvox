//! `native/tools/zig-build` 的重试边界。
//!
//! 包装脚本只在 zig 被崩溃信号（SIGILL、SIGTRAP、SIGABRT、SIGBUS、SIGFPE、
//! SIGSEGV）杀死时重试；编译错误、普通失败与外部终止（SIGHUP、SIGINT、
//! SIGTERM、SIGKILL）必须原样上抛且只跑一次。OOM 杀手的 SIGKILL 若被重试，
//! 一次外部终止会被拖成三次构建，既拖慢构建又掩盖真实终止原因。
//!
//! 用例用假 `zig` 按指定方式退出，统计包装脚本实际调用了几次，并核对退出码
//! 与 stderr 上的重试记录。
//!
//! 「被信号杀死」用退出码 128+N 模拟：包装脚本只能从 `$?` 区分二者，直接以
//! 128+N 退出与真实信号死亡在包装脚本看来完全等价。真发信号并不可靠——dash 无法
//! 复位继承自父进程的 SIG_IGN（POSIX 明确禁止 shell 复位），父进程忽略 SIGHUP 时
//! `kill -1 $$` 是无操作，脚本会继续执行到 `exit 0`，测试会伪失败。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

/// 包装脚本的路径：以本测试目标的位置回到 crate 根。
fn wrapper_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/zig-build")
}

/// 假 `zig` 的行为：由环境变量给出退出码与「假装被信号杀死」的信号号。
struct FakeZig {
    /// 放假 `zig` 的 `bin` 目录。
    bin_dir: PathBuf,
    /// 记录调用次数的文件路径。
    counter: PathBuf,
}

/// 写出假 `zig`：`FAKE_ZIG_SIGNAL` 非空时以 `128 + 信号号` 退出（模拟被信号杀死），
/// 否则按 `FAKE_ZIG_EXIT` 退出。
fn install_fake_zig(directory: &TempDir) -> FakeZig {
    let bin_dir = directory.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let counter = directory.path().join("calls");
    let script = "#!/bin/sh\necho x >> \"$FAKE_ZIG_COUNTER\"\n\
                  if [ -n \"$FAKE_ZIG_SIGNAL\" ]; then\n  exit $((128 + FAKE_ZIG_SIGNAL))\nfi\n\
                  exit \"$FAKE_ZIG_EXIT\"\n"
        .to_string();
    let zig_path = bin_dir.join("zig");
    std::fs::write(&zig_path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&zig_path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    FakeZig { bin_dir, counter }
}

/// 跑一次包装脚本，返回其输出与假 `zig` 的调用次数。
fn run_wrapper(fake: &FakeZig, signal: Option<i32>, exit_code: i32) -> (Output, usize) {
    let mut path = fake.bin_dir.display().to_string();
    if let Ok(existing) = std::env::var("PATH") {
        path.push(':');
        path.push_str(&existing);
    }
    let mut command = Command::new(wrapper_path());
    command
        .arg("build")
        .env("PATH", path)
        .env("FAKE_ZIG_COUNTER", &fake.counter)
        .env("FAKE_ZIG_EXIT", exit_code.to_string());
    if let Some(signal) = signal {
        command.env("FAKE_ZIG_SIGNAL", signal.to_string());
    }
    let output = command.output().unwrap();
    let calls = match std::fs::read_to_string(&fake.counter) {
        Ok(contents) => contents.lines().count(),
        Err(_) => 0,
    };
    (output, calls)
}

/// 退出码：包装脚本把被信号杀死的子进程状态按 128+N 原样上抛。
fn exit_code_of(output: &Output) -> i32 {
    output
        .status
        .code()
        .unwrap_or_else(|| panic!("包装脚本应以退出码结束，实际状态为 {:?}", output.status))
}

#[test]
fn successful_build_is_not_retried() {
    let directory = tempfile::tempdir().unwrap();
    let fake = install_fake_zig(&directory);
    let (output, calls) = run_wrapper(&fake, None, 0);

    assert_eq!(exit_code_of(&output), 0, "成功构建的退出码必须是 0");
    assert_eq!(calls, 1, "成功构建不得重试");
}

#[test]
fn compilation_failure_is_not_retried() {
    let directory = tempfile::tempdir().unwrap();
    let fake = install_fake_zig(&directory);
    let (output, calls) = run_wrapper(&fake, None, 1);

    assert_eq!(exit_code_of(&output), 1, "编译错误必须原样上抛");
    assert_eq!(calls, 1, "编译错误不得重试");
    assert!(
        !String::from_utf8_lossy(&output.stderr).contains("重试"),
        "编译错误不得留下重试记录"
    );
}

/// 崩溃信号逐一重试到上限，并在 stderr 上留下信号号。
#[test]
fn crash_signals_are_retried_up_to_the_limit() {
    for signal in [4, 5, 6, 7, 8, 11] {
        let directory = tempfile::tempdir().unwrap();
        let fake = install_fake_zig(&directory);
        let (output, calls) = run_wrapper(&fake, Some(signal), 0);

        assert_eq!(
            calls, 3,
            "崩溃信号 {signal} 必须重试到 3 次上限，实际 {calls} 次"
        );
        assert_eq!(
            exit_code_of(&output),
            128 + signal,
            "崩溃信号 {signal} 的最后一次状态必须原样上抛"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&format!("信号 {signal}")),
            "崩溃信号 {signal} 的重试记录必须写明信号号，实际 stderr：{stderr}"
        );
    }
}

/// 外部终止只跑一次：取消类信号与 OOM 杀手的 SIGKILL 都原样上抛。
#[test]
fn external_terminations_are_not_retried() {
    for signal in [1, 2, 9, 15] {
        let directory = tempfile::tempdir().unwrap();
        let fake = install_fake_zig(&directory);
        let (output, calls) = run_wrapper(&fake, Some(signal), 0);

        assert_eq!(
            calls, 1,
            "信号 {signal} 属外部终止，必须只跑一次，实际 {calls} 次"
        );
        assert_eq!(
            exit_code_of(&output),
            128 + signal,
            "信号 {signal} 的状态必须原样上抛"
        );
        assert!(
            !String::from_utf8_lossy(&output.stderr).contains("重试"),
            "信号 {signal} 不得留下重试记录"
        );
    }
}
