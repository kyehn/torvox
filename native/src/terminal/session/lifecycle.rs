//! 生命周期：退出上报、进程组收尾与线程回收。
use std::os::unix::io::{AsRawFd, BorrowedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::{ExitCodeSlot, OUTPUT_CHANNEL_BOUND, ReportedExit, Session};

/// 拆卸会话时 SIGHUP 与 SIGKILL 之间的宽限期，同时作为读/等待线程的 join 超时。
const TRAILING_EXIT_GRACE: Duration = Duration::from_millis(50);
/// 选择收尾信号的目标：`kill(-pgid)` 覆盖整个前台进程组，使 shell 的子进程一并退出。
/// 组号下界 MUST 大于 1——`-1` 会把信号发给本进程有权发信号的所有进程；组号也 MUST NOT
/// 是本进程自身的组——子进程 fork 后尚未 `setsid` 时与本进程同组，组杀会连带杀死自己
/// （设备实证 SIGKILL 自杀）。本进程组号取不到时一律退化为直杀子进程：确认不了就不组杀。
/// 纯函数，使这条 guard 无需真实子进程即可测试。
pub(super) fn exit_signal_target(
    pid: nix::unistd::Pid,
    child_pgid: Option<nix::unistd::Pid>,
    own_pgid: Option<nix::unistd::Pid>,
) -> nix::unistd::Pid {
    let Some(own_pgid) = own_pgid else {
        return pid;
    };
    child_pgid
        .filter(|pgid| pgid.as_raw() > 1 && *pgid != own_pgid)
        .map_or(pid, |pgid| nix::unistd::Pid::from_raw(-pgid.as_raw()))
}

/// 拆卸时需要终止的进程组：当前前台组与 shell 组去重，并过滤不安全组号。
///
/// 本进程组号取不到时返回空表（确认不了就不组杀），由调用方退化为直杀子进程。
pub(super) fn termination_groups(
    child_pgid: Option<nix::unistd::Pid>,
    foreground_pgid: Option<nix::unistd::Pid>,
    own_pgid: Option<nix::unistd::Pid>,
) -> Vec<nix::unistd::Pid> {
    let Some(own_pgid) = own_pgid else {
        return Vec::new();
    };
    let mut groups = Vec::new();
    for pgid in [foreground_pgid, child_pgid].into_iter().flatten() {
        if pgid.as_raw() > 1 && pgid != own_pgid && !groups.contains(&pgid) {
            groups.push(pgid);
        }
    }
    groups
}

pub(crate) fn join_with_timeout(
    handle: &mut Option<std::thread::JoinHandle<()>>,
    timeout: Duration,
) {
    let Some(handle) = handle.take() else {
        return;
    };
    if wait_finished(&handle, timeout) {
        join_finished(handle);
        return;
    }
    log::warn!("session: thread did not exit within {timeout:?}, retrying up to 3×");
    for _attempt in 0..3 {
        if wait_finished(&handle, Duration::from_millis(100)) {
            join_finished(handle);
            return;
        }
    }
    log::error!("session: thread failed to exit after retries — DETACHING (resource leak)");
    // 句柄在此被丢弃 → 分离
}

/// 在截止前轮询句柄完成，完成返回 true（不消费句柄，join 留给调用方）。
fn wait_finished(handle: &std::thread::JoinHandle<()>, timeout: Duration) -> bool {
    const POLL_STEP: Duration = Duration::from_millis(10);
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if handle.is_finished() {
            return true;
        }
        std::thread::sleep(POLL_STEP);
    }
    false
}

/// join 已完成的句柄并报告 panic。
fn join_finished(handle: std::thread::JoinHandle<()>) {
    if let Err(error) = handle.join() {
        log::error!("session: thread panicked: {error:?}");
    }
}

impl Session {
    /// 会话是否已结束：子进程已回收，或已请求终止。单纯 PTY EOF
    /// （子进程关 tty 后继续运行）不算结束。
    pub fn is_exited(&self) -> bool {
        self.child_reaped.load(Ordering::Acquire)
            || self.termination_requested.load(Ordering::Acquire)
    }

    /// PTY 输出 EOF 标志的共享句柄（读取线程置位）。
    pub fn output_eof_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.output_eof)
    }

    /// 子进程是否已被回收（进程真退出）。
    pub fn child_reaped(&self) -> bool {
        self.child_reaped.load(Ordering::Acquire)
    }

    /// 原子地标记退出事件已上报给 Kotlin 侧，仅首个调用者返回 true——pollEvent 的
    /// 逐帧后台扫描据此保证每次退出只上报一次。
    pub fn mark_exit_reported(&self) -> bool {
        !self.exit_reported.swap(true, Ordering::AcqRel)
    }

    /// 取出「已可上报的退出」：`None` 表示子进程还没退出到能上报的程度，调用方
    /// 每帧再问一次即可（不阻塞、不睡眠）。
    ///
    /// 上报条件与 `mark_exit_reported` 合成一个动作，二者因此不可能不一致。原先 FFI
    /// 层先 `mark_exit_reported()` 再去忙等退出码，等不到就上报一个伪造的 0；而标志
    /// 已锁存、退出事件又不会重发——被 OOM kill（137）之类的会话会永远显示成正常退出 0。
    /// 现在「码到手」才上报：拿到的一定是真码，且退出事件仍恰好发一次。
    pub fn take_reported_exit(&self) -> Option<ReportedExit> {
        if !self.child_reaped.load(Ordering::Acquire) {
            return None;
        }
        let reported = {
            let guard = self.exit_code.lock();
            match *guard {
                ExitCodeSlot::Pending => return None,
                ExitCodeSlot::Code(code) => ReportedExit::Code(code),
                ExitCodeSlot::Unknown => ReportedExit::Unknown,
            }
        };
        if self.mark_exit_reported() {
            Some(reported)
        } else {
            None
        }
    }
    /// 请求终止会话：置退出标志、断开输出通道并向子进程发信号。
    pub fn request_exit(&mut self) {
        // 等待线程已回收子进程时不再按 PID/PGID 发信号：可能已被复用，误伤无关进程。
        // 只看「是否回收」：PTY EOF（子进程关掉 tty 后继续运行）不等于退出，
        // 此时关闭会话仍必须把进程组杀掉，否则它永远留在后台。
        let already_reaped = self.child_reaped.load(Ordering::Acquire);
        let already_requested = self.termination_requested.swap(true, Ordering::AcqRel);
        // 先断开输出通道：flume 旧接收端一析构，阻塞的 `output_tx.send` 即返回
        // Err 走到「output channel closed」退出分支，读取线程也随终止标志退出。
        // 换入的是空通道，故 `poll_pty_output` 等后续调用仍安全。自然退出后
        // 也要断开：读取线程可能正卡在满通道的 send 上。
        self.output_rx = flume::bounded::<Vec<u8>>(OUTPUT_CHANNEL_BOUND).1;
        let pid = self.pty.child_pid();
        if already_reaped || already_requested || pid.as_raw() <= 0 {
            return;
        }
        self.terminate_groups(pid);
    }

    /// 按 `SIGHUP → SIGCONT → 让步 → SIGKILL` 收掉全部目标组与子进程：
    /// 先给一次体面退出机会，宽限期后仍存活即强杀。子进程经 pidfd 定向，
    /// 无 pidfd 时以回收锁下的 `child_reaped` 守卫直杀回退。
    /// 回收锁内现取终止目标组：组号快照在锁外取会过期——子进程回收后
    /// pgid 可被复用，宽限期后按旧快照 SIGKILL 会误伤无关进程组。
    /// 子进程已回收时不再按其旧组杀，只杀当前前台组（残留作业）。
    fn current_termination_groups(
        &self,
        pid: nix::unistd::Pid,
    ) -> (Vec<nix::unistd::Pid>, Option<nix::unistd::Pid>) {
        let own_pgid = nix::unistd::getpgid(None).ok();
        let reaped = self.child_reaped.load(Ordering::Acquire);
        let child_pgid = if reaped {
            None
        } else {
            nix::unistd::getpgid(Some(pid)).ok()
        };
        let foreground_pgid = self
            .foreground_process_group_excluding(own_pgid)
            .map(nix::unistd::Pid::from_raw);
        let groups = termination_groups(child_pgid, foreground_pgid, own_pgid);
        let child_group = child_pgid.filter(|pgid| groups.contains(pgid));
        (groups, child_group)
    }

    fn terminate_groups(&self, pid: nix::unistd::Pid) {
        {
            let _reap_guard = self.reap_lock.lock();
            let (groups, child_group) = self.current_termination_groups(pid);
            for pgid in &groups {
                log::debug!("session exit: signalling process group {}", pgid.as_raw());
            }
            let mut child_group_delivered = false;
            for &pgid in &groups {
                if Some(pgid) == child_group && self.child_reaped.load(Ordering::Acquire) {
                    continue;
                }
                let target = nix::unistd::Pid::from_raw(-pgid.as_raw());
                let description = format!("pgid {}", pgid.as_raw());
                let delivered = deliver_signal(
                    target,
                    nix::sys::signal::Signal::SIGHUP,
                    &format!("SIGHUP to {description}"),
                );
                deliver_signal(
                    target,
                    nix::sys::signal::Signal::SIGCONT,
                    &format!("SIGCONT to {description}"),
                );
                if Some(pgid) == child_group && delivered {
                    child_group_delivered = true;
                }
            }
            if !child_group_delivered {
                self.signal_child_identity_locked(
                    nix::sys::signal::Signal::SIGHUP,
                    "SIGHUP to child",
                );
                self.signal_child_identity_locked(
                    nix::sys::signal::Signal::SIGCONT,
                    "SIGCONT to child",
                );
            }
        }
        std::thread::sleep(TRAILING_EXIT_GRACE);
        let _reap_guard = self.reap_lock.lock();
        // 宽限后锁内重取组：第一阶段快照可能已过期/被复用。
        let (groups, child_group) = self.current_termination_groups(pid);
        let mut child_group_killed = false;
        for &pgid in &groups {
            if Some(pgid) == child_group && self.child_reaped.load(Ordering::Acquire) {
                log::debug!(
                    "session exit: child {} reaped during grace; skipping SIGKILL to pgid {}",
                    pid.as_raw(),
                    pgid.as_raw()
                );
                continue;
            }
            let target = nix::unistd::Pid::from_raw(-pgid.as_raw());
            let delivered = deliver_signal(
                target,
                nix::sys::signal::Signal::SIGKILL,
                &format!("SIGKILL to pgid {}", pgid.as_raw()),
            );
            if Some(pgid) == child_group && delivered {
                child_group_killed = true;
            }
        }
        if !child_group_killed {
            self.signal_child_identity_locked(
                nix::sys::signal::Signal::SIGKILL,
                "SIGKILL to child",
            );
        }
    }

    /// 直接向子进程发信号：优先 pidfd（PID 复用不会误伤新进程），无 pidfd 时退化为
    /// `kill(pid)`。调用方 MUST 持有回收锁，保证 `child_reaped` 复查与发信号原子。
    fn signal_child_identity_locked(
        &self,
        signal: nix::sys::signal::Signal,
        description: &str,
    ) -> bool {
        let pid = self.pty.child_pid();
        if pid.as_raw() <= 0 {
            return false;
        }
        if self.child_reaped.load(Ordering::Acquire) {
            log::debug!(
                "session: {description} {} skipped: child already reaped",
                pid.as_raw()
            );
            return false;
        }
        if let Some(pidfd) = self.pty.child_pidfd() {
            return match pidfd_send_signal(pidfd, signal) {
                Ok(()) => true,
                Err(nix::errno::Errno::ESRCH) => false,
                Err(error) => {
                    log::warn!("session: {description} {}: {error}", pid.as_raw());
                    false
                }
            };
        }
        deliver_signal(pid, signal, description)
    }
    /// 向会话的前台进程组发送信号（`signal-child` 用）。
    ///
    /// kitty 把信号交给窗口里正在运行的程序（`window.signal_child` 对
    /// `pid_for_cwd` 调 `os.kill`）。前台进程组是它在终端里的精确落点：内核按作业
    /// 控制维护 `tcgetpgrp`，前台作业一换就换；只发给 shell 组打不到正在跑的程序
    /// （交互 shell 在等作业时通常忽略 SIGINT，信号等于丢失）。没有前台作业
    /// （或取不到）时退回退出路径的同一判据 `exit_signal_target`：整组优先，
    /// 与宿主同组时退到子进程，绝不把信号打到应用自身。返回信号是否送达；
    /// 目标已退出（ESRCH）不记警告。
    pub fn signal_child(&self, signal: i32) -> bool {
        let pid = self.pty.child_pid();
        if pid.as_raw() <= 0 {
            return false;
        }
        let Ok(signal) = nix::sys::signal::Signal::try_from(signal) else {
            log::warn!("signal_child: invalid signal number {signal}");
            return false;
        };
        let _reap_guard = self.reap_lock.lock();
        // 已回收的 PID 可能被复用：此时无论前台组还是子进程组都不可信，
        // 宁可报告未送达，也不把信号打到无关进程。
        if self.child_reaped.load(Ordering::Acquire) {
            log::debug!("signal_child: child {} already reaped", pid.as_raw());
            return false;
        }
        let own_pgid = nix::unistd::getpgid(None).ok();
        let target = match self.foreground_process_group_excluding(own_pgid) {
            Some(pgid) => nix::unistd::Pid::from_raw(-pgid),
            None => exit_signal_target(pid, nix::unistd::getpgid(Some(pid)).ok(), own_pgid),
        };
        if target == pid {
            self.signal_child_identity_locked(signal, "signal-child")
        } else {
            deliver_signal(target, signal, "signal-child")
        }
    }

    /// 会话的前台进程组 id（内核按作业控制维护 `tcgetpgrp`），供 `signal-child`
    /// 与 `ls` 的 `foreground_processes` 共用。
    ///
    /// 过滤 `<= 1`（init/无控制终端）与本进程自己的组：前台组恰好是应用自身时
    /// 调用方绝不能对它下手。子进程已回收时不返回任何组（PID 可能已被复用）。
    pub fn foreground_process_group(&self) -> Option<i32> {
        if self.child_reaped.load(Ordering::Acquire) {
            return None;
        }
        self.foreground_process_group_excluding(nix::unistd::getpgid(None).ok())
    }

    fn foreground_process_group_excluding(
        &self,
        own_pgid: Option<nix::unistd::Pid>,
    ) -> Option<i32> {
        self.pty
            .master_borrowed_fd()
            .and_then(|fd| nix::unistd::tcgetpgrp(fd).ok())
            .filter(|pgid| pgid.as_raw() > 1 && Some(*pgid) != own_pgid)
            .map(|pgid| pgid.as_raw())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.request_exit();
        join_with_timeout(&mut self.reader_handle, TRAILING_EXIT_GRACE);
        join_with_timeout(&mut self.wait_handle, TRAILING_EXIT_GRACE);
    }
}
/// 向进程或进程组发信号并记录失败原因（`Drop` 无法返回错误）。
///
/// `ESRCH` 表示目标已退出，是拆卸过程的正常结局，不记警告；其余 errno 必须留痕，
/// 否则信号丢失会表现为“会话关闭后 shell 仍在后台跑”。返回信号是否送达，供组杀
/// 失败时退化为直杀子进程。
fn pidfd_send_signal(
    fd: BorrowedFd<'_>,
    signal: nix::sys::signal::Signal,
) -> Result<(), nix::errno::Errno> {
    // SAFETY: `fd` 是有效的 pidfd，args 传空指针且 flags 为 0 是 `pidfd_send_signal(2)` 契约。
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            signal as libc::c_int,
            std::ptr::null::<libc::siginfo_t>(),
            0u32,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(nix::errno::Errno::last())
    }
}

fn deliver_signal(
    target: nix::unistd::Pid,
    signal: nix::sys::signal::Signal,
    description: &str,
) -> bool {
    match nix::sys::signal::kill(target, signal) {
        Ok(()) => true,
        Err(error) => {
            if error != nix::errno::Errno::ESRCH {
                log::warn!("session: {description} {}: {error}", target.as_raw());
            }
            false
        }
    }
}
