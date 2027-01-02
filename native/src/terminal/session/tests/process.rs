use super::super::lifecycle::{exit_signal_target, termination_groups};
use super::super::spawn::{ReaderErrorAction, read_error_action};
use super::super::*;
use super::{child_process_exited, drain_output, spawn_test_session, wait_for_reported_exit};

use crate::terminal::shell_env::ShellEnv;
use nix::errno::Errno;
use std::time::Duration;

/// execve 失败的会话：退出码是 `100 + errno` 编码，失败原因由回报管道给出。
///
/// 判别力：旧实现靠退出码反推 errno（`code - 100`），shell 被 SIGHUP 杀掉时的
/// 退出码 129 会被误判成「errno=29 的 execve 失败」，于是正常会话收尾也打出
/// E 级日志。现在失败与否只由子进程写回管道决定。
#[test]
fn exec_failure_session_exits_with_errno_encoding() {
    let mut session = Session::spawn(
        "/nonexistent/session-shell-for-exec-failure",
        24,
        80,
        &ShellEnv::default(),
        None,
        None,
        2000,
    )
    .expect("spawn failed");
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    drain_output(&mut session, deadline);
    assert!(session.is_exited());
    assert_eq!(
        wait_for_reported_exit(&session, deadline),
        Some(ReportedExit::Code(100 + Errno::ENOENT as i32)),
        "execve 失败的退出码必须是 100 + errno 编码"
    );
}

#[test]
fn take_reported_exit_waits_for_the_real_code_then_reports_once() {
    // 这是本次改动的核心契约：真实 `exit 3` 的会话必须报出 3 而不是 0。
    // 旧实现先锁存上报标志、再忙等退出码，等不到就报 0，且退出事件不会重发——
    // 于是一次 3 退出被永久谎报成 0。
    let mut session = spawn_test_session();
    // 用非零码：裸 `exit` 的惯例码是 0，断言 0 等于没断言——正是本缺陷的形态。
    session.write(b"exit 3\n").expect("write failed");
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    drain_output(&mut session, deadline);
    assert!(session.is_exited());
    // 每帧轮询直到可上报；真实退出码必然在等待线程里被写入，无需忙等。
    let reported = wait_for_reported_exit(&session, deadline)
        .expect("exit code must become reportable well within 3s");
    assert_eq!(reported, ReportedExit::Code(3));
    // 恰好一次：此后不再有可上报的退出。
    assert_eq!(session.take_reported_exit(), None);
}

#[test]
fn take_reported_exit_is_silent_before_exit() {
    // 运行中的会话不得产生退出上报——否则会误报一个还在跑的 shell。
    let session = spawn_test_session();
    assert!(!session.is_exited());
    assert_eq!(session.take_reported_exit(), None);
}

#[test]
fn unknown_exit_code_is_reported_rather_than_suppressed() {
    // `waitpid` 失败时代码槽为 Unknown。必须照常上报（`ReportedExit::Unknown`），
    // 否则退出事件永不到达、会话表泄漏——比报出错误的码更糟。
    let (session, _handle) = crate::terminal::mock_pty::mock_session();
    *session.exit_code.lock() = ExitCodeSlot::Unknown;
    // 仅 EOF 不上报；回收后才上报 Unknown。
    session.output_eof.store(true, Ordering::Release);
    assert_eq!(session.take_reported_exit(), None);
    assert!(!session.is_exited(), "PTY EOF 不等于进程退出");
    session.child_reaped.store(true, Ordering::Release);
    assert_eq!(session.take_reported_exit(), Some(ReportedExit::Unknown));
}

#[test]
fn mark_exit_reported_is_idempotent_under_concurrency() {
    let (session, _handle) = crate::terminal::mock_pty::mock_session();
    // 上报竞态中只能有一个调用者胜出；其余（并发的 pollEvent 线程）都须看到 false，
    // 使 Exit 事件永不重复。`Arc<Mutex<..>>` 镜像生产 SESSION_REGISTRY 的形状
    // （`Box<dyn Pty>` 非 Sync，故会话须经互斥锁共享）。
    let session = std::sync::Arc::new(parking_lot::Mutex::new(session));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let session = Arc::clone(&session);
        handles.push(std::thread::spawn(move || {
            session.lock().mark_exit_reported()
        }));
    }
    let winners = handles
        .into_iter()
        .filter_map(|join_handle| join_handle.join().ok())
        .filter(|won| *won)
        .count();
    assert_eq!(winners, 1, "exactly one caller must report the exit");
    // 后续调用保持 false。
    assert!(!session.lock().mark_exit_reported());
}

/// `request_exit` 必须同时置位会话自己的退出标志。
///
/// 此前这条用例断言的是 `MockPtyHandle::is_exited`，与会话无关：把
/// `request_exit` 整段删掉它照样全绿。`destroySession` 正是靠该标志让此后所有写入
/// 报 `SessionError::Closed`，标志不置位则已关闭的会话仍可接收输入。
#[test]
fn request_exit_marks_the_session_exited() {
    let (mut session, _handle) = crate::terminal::mock_pty::mock_session();
    assert!(!session.is_exited(), "新建会话不得已是退出态");
    session.request_exit();
    assert!(session.is_exited(), "request_exit 后必须置位退出标志");
    assert!(
        session.termination_requested.load(Ordering::Acquire),
        "request_exit 必须置终止标志"
    );
}

/// 护栏：满输出通道下的会话拆卸必须及时完成。
///
/// 读取线程会持续生产直到通道满（128 块）然后阻塞在 `send`。`Drop` 体运行时
/// `output_rx` 仍存活，故若不先换掉接收端，读取线程永远等不到解除——四个
/// `wait_finished` 窗口全部超时，每次关闭会话都要付满约 400ms 并泄漏线程句柄。
/// 这里用真实 PTY 产生远超通道容量的输出，再断言拆卸在预算内返回。
#[test]
fn drop_does_not_stall_on_a_full_output_channel() {
    // 预算：正常拆卸路径含 SIGHUP/SIGCONT 与两个 50ms grace 窗口，理论下界远小于
    // 1s。旧实现在此稳定超过 1s（四个窗口全超时 + 重试）。
    let start = std::time::Instant::now();
    {
        let mut session = spawn_test_session();
        session.write(b"seq 1 4000000\n").expect("write failed");
        // 等到通道真的填满：此时读取线程必然阻塞在 `send` 上。
        //
        // 不等填满就 drop 是测不出来的——子进程可能还没产出 128 块，读取线程于是
        // 从 EOF 正常退出，断言有没有修复都会通过。这正是我第一版测试无效的原因。
        let fill_deadline = std::time::Instant::now() + Duration::from_secs(10);
        while session.output_rx.len() < OUTPUT_CHANNEL_BOUND {
            assert!(
                std::time::Instant::now() < fill_deadline,
                "output channel never filled; this test cannot discriminate"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(1),
        "dropping a session with a full output channel took {elapsed:?},              the reader thread is blocked on send()"
    );
}

#[test]
fn request_exit_kills_child_while_session_still_alive() {
    // destroySession 从注册表摘下条目后即向宿主返回，此时剪贴板应答等异步
    // 克隆仍持有 Arc<Mutex<Session>>，Drop 尚未执行——shell 必须在此时就死，
    // 否则宿主已经认为会话销毁、shell 却在后台继续跑（生命周期契约破裂）。
    let mut session = spawn_test_session();
    session.write(b"echo alive\n").expect("write failed");
    let pid = session.pty.child_pid();
    assert!(pid.as_raw() > 0, "spawned session must have a child pid");

    session.request_exit();
    // 重复拆卸必须短路，不 panic，也不再碰子进程 PID。
    session.request_exit();

    // 子进程必须在 request_exit 返回后即已消失（信号已投递）。
    assert!(
        child_process_exited(pid),
        "request_exit returned but child {} is still alive — destroySession would \
             report success while the shell keeps running",
        pid.as_raw()
    );
    // 会话对象本身仍在（模拟异步克隆持有），清理交给 Drop。
    assert!(session.is_exited());
}

#[test]
fn request_exit_still_signals_when_the_exit_flag_is_already_set() {
    // PTY EOF 只置 output_eof，但子进程可能仍在运行（关掉 tty 不等于退出）。
    // request_exit 不得因 EOF 而直接返回，会话关闭后 shell 留在后台。
    // 这里直接模拟读线程的 EOF 置位，绕开 shell 是否真的关掉全部 tty fd 的不确定性。
    let mut session = spawn_test_session();
    let pid = session.pty.child_pid();
    assert!(pid.as_raw() > 0, "spawned session must have a child pid");
    session.output_eof.store(true, Ordering::Release);

    session.request_exit();

    // 子进程必须在 request_exit 返回后即已消失（信号已投递）。
    assert!(
        child_process_exited(pid),
        "exited 标志已置位（PTY EOF）时 request_exit 仍必须杀掉子进程 {}",
        pid.as_raw()
    );
}

#[test]
fn request_exit_still_terminates_foreground_group_after_shell_reaped() {
    // shell 先退、前台作业留存（忽略 SIGHUP，session leader 退出时
    // 内核对前台组的 HUP 杀不掉它）：request_exit 不得因 shell 已
    // 回收而短路，否则作业永远留在后台。收尾靠 HUP 后的宽限
    // SIGKILL 落到前台组。
    let mut session = spawn_test_session();
    let shell_pid = session.pty.child_pid();
    session
        .write(b"sh -c 'trap \"\" HUP; exec sleep 30'\n")
        .expect("write failed");
    // 等前台组切到作业组（作业控制下 pgid != shell pid）；无作业
    // 控制时前台组就是 shell 组，同样是收尾目标，不强求切换。
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let foreground_pgid = loop {
        if let Some(pgid) = session.foreground_process_group()
            && pgid != shell_pid.as_raw()
        {
            break pgid;
        }
        if std::time::Instant::now() >= deadline {
            break session
                .foreground_process_group()
                .expect("foreground group must exist");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    // 按组探测存活：无作业控制时组长就是 shell，shell 死后组内
    // 仍有作业成员，组探测才不误判。
    let foreground_group = nix::unistd::Pid::from_raw(-foreground_pgid);

    // 只杀 shell 本身并等等待线程回收它。
    nix::sys::signal::kill(shell_pid, nix::sys::signal::Signal::SIGKILL).expect("kill shell");
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while !session.child_reaped() {
        assert!(
            std::time::Instant::now() < deadline,
            "shell must be reaped within 3s"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        nix::sys::signal::kill(foreground_group, None).is_ok(),
        "忽略 HUP 的前台作业在 shell 回收后应仍存活，否则本用例无判别力"
    );

    session.request_exit();

    // HUP 先发、SIGKILL 在宽限期后异步发送：等待收尾。
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while !child_process_exited(foreground_group) {
        if std::time::Instant::now() >= deadline {
            // 清理残留作业再判红，避免 sleep 30 泄漏到后续用例。
            let _ = nix::sys::signal::kill(foreground_group, nix::sys::signal::Signal::SIGKILL);
            panic!("shell 已回收时 request_exit 仍必须收掉前台组 {foreground_pgid}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn read_error_action_classifies_errno() {
    // EINTR/EAGAIN 是瞬时错误，必须保持读取循环存活。
    assert_eq!(
        read_error_action(Some(Errno::EINTR)),
        ReaderErrorAction::Retry
    );
    assert_eq!(
        read_error_action(Some(Errno::EAGAIN)),
        ReaderErrorAction::Retry
    );
    // EIO 表示 PTY 从端已关闭（Linux PTY 上的 EOF）——停止。
    assert_eq!(read_error_action(Some(Errno::EIO)), ReaderErrorAction::Stop);
    // 其他 errno（或无 errno）同样停止读取。
    assert_eq!(
        read_error_action(Some(Errno::EPIPE)),
        ReaderErrorAction::Stop
    );
    assert_eq!(read_error_action(None), ReaderErrorAction::Stop);
}

/// 收尾信号目标的选择就是自杀 guard 的全部逻辑：三种退化都必须直杀子进程。
#[test]
fn exit_signal_target_declines_group_kill_when_unsafe() {
    use nix::unistd::Pid;
    let pid = Pid::from_raw(4242);
    let own = Pid::from_raw(100);
    let child_group = Pid::from_raw(4243);
    // 正常情形：子进程自成组且与本进程不同组 —— 组杀。
    assert_eq!(
        exit_signal_target(pid, Some(child_group), Some(own)),
        Pid::from_raw(-4243)
    );
    // setsid 前：子进程与本进程同组，组杀会连带杀死本进程 —— 直杀子进程。
    assert_eq!(exit_signal_target(pid, Some(own), Some(own)), pid);
    // pgid == 1 时 `-pgid` 就是 -1，会命中本进程有权发信号的所有进程 —— 直杀子进程。
    assert_eq!(
        exit_signal_target(pid, Some(Pid::from_raw(1)), Some(own)),
        pid
    );
    // 本进程组号取不到：确认不了就不组杀。
    assert_eq!(exit_signal_target(pid, Some(child_group), None), pid);
    // 子进程组号取不到 —— 直杀子进程。
    assert_eq!(exit_signal_target(pid, None, Some(own)), pid);
}

#[test]
fn termination_groups_cover_foreground_and_shell_without_self_or_invalid_ids() {
    use nix::unistd::Pid;
    let child = Pid::from_raw(4242);
    let foreground = Pid::from_raw(4243);
    let own = Pid::from_raw(100);
    // 两个不同组都要收尾，前台组在前。
    assert_eq!(
        termination_groups(Some(child), Some(foreground), Some(own)),
        vec![foreground, child]
    );
    // 同一组只发一次。
    assert_eq!(
        termination_groups(Some(child), Some(child), Some(own)),
        vec![child]
    );
    // shell 已回收（child 组为 None）时前台组仍是收尾目标。
    assert_eq!(
        termination_groups(None, Some(foreground), Some(own)),
        vec![foreground]
    );
    // 组号 ≤ 1、本进程组或无法取得自身组号时都不组杀。
    assert!(termination_groups(Some(own), Some(Pid::from_raw(1)), Some(own)).is_empty());
    assert!(termination_groups(Some(child), Some(foreground), None).is_empty());
}
