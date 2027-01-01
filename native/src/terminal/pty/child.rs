//! fork 之后、exec 之前的子进程侧逻辑：终端模式、失败自述与 fd 清理。
//!
//! 单列一处的理由：这些函数只在 fork 出的子进程里运行，受**异步信号安全**
//! 约束（不分配、不记日志、不格式化），与父进程侧的 spawn 流程混在一起时，
//! 改动很容易越过这条约束。

use std::os::unix::io::RawFd;

/// fork 后子进程的终端模式配置，对齐 Termux 的做法：PTY 保留内核行规程
/// （ECHO+ICANON 开启），由 shell 自己的行编辑器（bash readline）负责回显，
/// 全屏程序（vim、less）启动时自行把 tty 切到 raw 模式。
///
/// 在此完整执行 cfmakeraw()（关闭 ECHO|ICANON|ISIG）会破坏 bash readline：实测输入
/// 的字符能到达 shell（命令得以执行）却完全无回显——readline 继承的 termios 中 ECHO
/// 已被清除时不会重新开启，且 ISIG 关闭时它会跳过信号设置。
///
/// 异步信号安全：不分配、不调用 `log::warn!`。失败时写 fd 2（此时 fd 2 仍是应用
/// 的 stderr，送进 logcat），与 fork 子进程的 [`child_exit_with_reason`] 一致——错误
/// 自述自理会静默吞掉 termios 配置失败，让"子进程拿到的不是预期模式"变成不可定位的
/// 罕见会话问题。配置失败不致命，仅告知后继续。
pub(super) fn configure_raw_mode_child(fd: RawFd) {
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: `tcgetattr` 是系统调用包装，在 fork 后的单线程子进程中安全。
    if unsafe { libc::tcgetattr(fd, termios.as_mut_ptr()) } != 0 {
        child_note_fd2(b"pty: child tcgetattr failed\n");
        return; // 不致命
    }
    // SAFETY: `tcgetattr` 成功后 `assume_init()` 安全。
    let mut termios = unsafe { termios.assume_init() };
    // 对齐 termux.c：开启 UTF-8 模式，关闭流控以免 Ctrl+S 锁住显示。
    // 其余（ECHO、ICANON、ISIG、OPOST）保持内核默认。
    termios.c_iflag |= libc::IUTF8;
    termios.c_iflag &= !(libc::IXON | libc::IXOFF);
    // SAFETY: `tcsetattr` 是系统调用包装，在子进程中安全。
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw const termios) } != 0 {
        child_note_fd2(b"pty: child tcsetattr failed\n");
    }
}

/// 子进程内非致命诊断：写 fd 2 而不终止，调用点负责决定是否继续。
fn child_note_fd2(message: &'static [u8]) {
    write_all_child(2, message);
}

/// fork 后子进程内写满一段字节：处理 `EINTR` 与部分写入，不分配、不记日志。
pub(super) fn write_all_child(fd: RawFd, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        // SAFETY: `write(2)` 在 POSIX 异步信号安全列表内；调用方传入 fork 前已备好的
        // 字节与有效 fd，不触碰堆。
        let written =
            unsafe { libc::write(fd, bytes.as_ptr().cast::<libc::c_void>(), bytes.len()) };
        if written < 0 {
            if nix::errno::Errno::last_raw() == libc::EINTR {
                continue;
            }
            break;
        }
        if written == 0 {
            break;
        }
        // SAFETY: `write(2)` 返回本次写出的正字节数，不超过 `bytes.len()`。
        bytes = &bytes[written as usize..];
    }
}

/// fork 后、exec 前的子进程失败诊断：把固定文本写到 PTY 从端（用户可见）与 fd 2
/// （logcat）后按给定码退出。
///
/// 异步信号安全：只调用 `write(2)` 与 `_exit`，不分配、不格式化、不记日志——调用点
/// 都在 fork 之后的子进程里。
///
/// 这三处失败发生在 `dup2` 把 fd 2 指向 PTY 从端**之前**，故 fd 2 仍是应用自身的
/// stderr，Android 会把它送进 logcat。此前是裸 `_exit(code)`，用户只看到
/// `[Process completed (code 3)]` 这样的空会话，失败原因彻底丢失（DESIGN 的 shell
/// 崩溃保留现场要求原因对用户可见，故同时写从端）。
pub(super) fn child_exit_with_reason(slave_fd: RawFd, reason: &str, code: i32) -> ! {
    // `reason` 是调用点传入的 `&'static str` 字面量，fork 后不触碰堆；写失败不致命。
    write_all_child(slave_fd, reason.as_bytes());
    write_all_child(2, reason.as_bytes());
    // SAFETY: `_exit(3)` 在 POSIX 异步信号安全列表内，不返回、不刷新 stdio 缓冲区。
    unsafe { libc::_exit(code) };
}

/// `close_stray_fds` 回退扫描的最大 fd 号；取保守上界，避免在
/// `sysconf(_SC_OPEN_MAX)` 报出极大值（如 100 万以上）的系统上出现
/// 病态扫描时长。`close_range` 可用时不走扫描，此上限不约束它。
const STRAY_FD_SCAN_LIMIT: libc::c_int = 65536;

/// 需要关闭的 fd 区间：标准流（0、1、2）与 `keep_fd` 之外的一切。
/// 返回至多两段 `[first, last]`（含端点）；第二段为空时以
/// `first > last` 表示。纯函数，使区间划分无需真实 fd 即可测试。
fn stray_fd_ranges(keep_fd: RawFd) -> [(u32, u32); 2] {
    if keep_fd > 3 {
        [(3, (keep_fd - 1) as u32), ((keep_fd + 1) as u32, u32::MAX)]
    } else if keep_fd == 3 {
        [(4, u32::MAX), (1, 0)]
    } else {
        [(3, u32::MAX), (1, 0)]
    }
}

/// 经 `close_range(2)` 关闭一段 fd；成功返回 true。
///
/// 直接发系统调用而非 libc 包装：bionic 的 `close_range` 包装引入
/// 较晚（minSdk 31 的设备上未必有符号），内核支持则自 5.9 起；
/// 老内核返回 ENOSYS，由调用方回退逐个 `close`。异步信号安全：
/// 系统调用本身不分配、不记日志。
fn close_range_syscall(first: u32, last: u32) -> bool {
    // SAFETY: `close_range(2)` 只关闭本进程 fd 区间，flags 为 0 是
    // 其契约；区间由 `stray_fd_ranges` 保证不含标准流与 keep_fd。
    unsafe { libc::syscall(libc::SYS_close_range, first, last, 0u32) == 0 }
}

/// 关闭子进程中除标准流（0、1、2，即 `dup2` 后的 PTY 从端）与 [`keep_fd`] 外的
/// 所有已打开 fd，避免启动的 shell 继承父进程的无关 fd（它们会占用资源或泄漏能力）。
///
/// [`keep_fd`] 是 execve 失败回报管道的写端：它必须活到 execve，否则失败时父进程
/// 读不到 errno，只能看到一次没有原因的退出。
///
/// 注意：fork 后、exec 前的单线程子进程中的尽力清理，不在 {0,1,2} 的 fd 一律关闭
/// ——不支持白名单。调用进程持有的库 fd（如日志转发）也会被关闭，但子进程随即
/// exec 成 shell，故可接受。`close()` 失败一律忽略（不致命）。
pub(super) fn close_stray_fds(keep_fd: RawFd) {
    // 首选 close_range：两段区间两次系统调用关掉全部杂散 fd，
    // 高 fd（> 回退扫描上限）也不泄漏。任一段失败（老内核 ENOSYS、
    // seccomp 拦截等）即回退逐个 close；已关掉的 fd 再 close 只得
    // EBADF，无害。
    let ranges = stray_fd_ranges(keep_fd);
    if ranges
        .iter()
        .all(|&(first, last)| first > last || close_range_syscall(first, last))
    {
        return;
    }
    let mut rlim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit(2)` 在 POSIX 异步信号安全列表中。只要 `RLIMIT_NOFILE` 未被
    // 并发修改（此处从不发生），在从多线程进程 fork 出的线程中调用是安全的。
    let upper = if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut rlim) } == 0 {
        // `rlim_cur` 是软限制（现代 Linux 上通常 1024-4096），远比迭代到
        // `sysconf(OPEN_MAX)` 便宜（systemd 系统上后者可达约 100 万）。
        // `RLIM_INFINITY` 表示“无限制”——回退到静态上限，避免扫描到
        // `c_int::MAX`（约 20 亿）。
        if rlim.rlim_cur == libc::RLIM_INFINITY {
            STRAY_FD_SCAN_LIMIT
        } else {
            // 封顶到 `STRAY_FD_SCAN_LIMIT`，避免在 RLIMIT_NOFILE 很大的容器中
            // 迭代数百万个 fd。
            rlim.rlim_cur
                .min(STRAY_FD_SCAN_LIMIT as u64)
                .min(libc::c_int::MAX as u64) as libc::c_int
        }
    } else {
        STRAY_FD_SCAN_LIMIT
    };
    // 注意：此处不能用 log，因为它可能在 fork 后的子进程中运行（非异步信号安全）。
    // 错误按设计静默。
    for fd in 3..=upper {
        if fd == keep_fd {
            continue;
        }
        // SAFETY: 对无效 fd 执行 `close(2)` 只返回 EBADF（无害），
        // 故不存在重复关闭或无效 fd 崩溃的风险。从 3 开始即排除了标准流（0、1、2）。
        unsafe {
            libc::close(fd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::stray_fd_ranges;

    /// 区间划分：标准流与 keep_fd 永不在关闭区间内，其余全覆盖。
    #[test]
    fn stray_fd_ranges_exclude_stdio_and_keep_fd() {
        assert_eq!(stray_fd_ranges(10), [(3, 9), (11, u32::MAX)]);
        assert_eq!(stray_fd_ranges(4), [(3, 3), (5, u32::MAX)]);
        assert_eq!(stray_fd_ranges(3), [(4, u32::MAX), (1, 0)]);
        // keep_fd 落在标准流内（调用方已提升到 ≥3，此为防御口径）：
        // 3 起全关。
        assert_eq!(stray_fd_ranges(2), [(3, u32::MAX), (1, 0)]);
        assert_eq!(stray_fd_ranges(-1), [(3, u32::MAX), (1, 0)]);
    }
}
