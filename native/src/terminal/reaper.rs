//! 全局回收器：接管本应 detach 的线程句柄与阻塞式拆卸任务。
//!
//! `Drop` 不得阻塞：会话/VT 线程的 join、终止宽限后的 SIGKILL、`waitpid`
//! 都可能等上数百毫秒乃至无界（D 状态子进程、卡死的 VT 线程）。旧实现
//! join 超时后直接丢弃句柄 detach，线程与它持有的回滚缓冲、fd 何时回收
//! 无人知晓，也无从观测。回收器把这两类工作收进一条进程级管理线程：
//!
//! - 线程句柄：登记后由管理线程轮询 `is_finished`，完成即 join 并报告
//!   panic；未完成的留在表里继续等，不 detach、不泄漏句柄。
//! - 拆卸任务（闭包）：管理线程逐个转交独立工作线程执行，单个任务阻塞
//!   （如 `waitpid` 等 D 状态子进程）不堵住句柄回收与其他任务。
//!
//! 管理线程惰性启动、进程生命周期内常驻（一条线程的常驻成本远低于每次
//! 拆卸新建线程池）。启动或投递失败时退化为当场执行并记 error：回收
//! 语义不丢，只是回到旧的阻塞行为。

use std::sync::LazyLock;
use std::thread::JoinHandle;
use std::time::Duration;

/// 交给回收器的工作。
enum ReapJob {
    /// 待 join 的线程句柄；`label` 只用于日志归因。
    Join {
        label: &'static str,
        handle: JoinHandle<()>,
    },
    /// 阻塞式拆卸闭包（宽限等待、SIGKILL、`waitpid` 等）。
    Task(Box<dyn FnOnce() + Send>),
}

/// 回收通道（无界：投递方在 `Drop` 里，绝不能因通道满而阻塞或丢弃工作；
/// 每项工作都对应一次会话拆卸，量级由会话数封顶）。
static REAPER: LazyLock<Option<flume::Sender<ReapJob>>> = LazyLock::new(|| {
    let (sender, receiver) = flume::unbounded::<ReapJob>();
    match std::thread::Builder::new()
        .name("terminal-reaper".into())
        .spawn(move || run_reaper(&receiver))
    {
        Ok(_manager) => Some(sender),
        Err(error) => {
            log::error!("reaper: manager thread spawn failed: {error}; falling back to inline");
            None
        }
    }
});

/// 管理线程主循环：有待 join 句柄时以短节拍轮询完成情况并顺带收新工作，
/// 无句柄时阻塞等工作，不空转。
fn run_reaper(receiver: &flume::Receiver<ReapJob>) {
    let mut pending_joins: Vec<(&'static str, JoinHandle<()>)> = Vec::new();
    loop {
        let job = if pending_joins.is_empty() {
            receiver.recv().ok()
        } else {
            match receiver.recv_timeout(Duration::from_millis(20)) {
                Ok(job) => Some(job),
                Err(flume::RecvTimeoutError::Timeout) => None,
                Err(flume::RecvTimeoutError::Disconnected) => return,
            }
        };
        match job {
            Some(ReapJob::Join { label, handle }) => pending_joins.push((label, handle)),
            Some(ReapJob::Task(task)) => spawn_task(task),
            None => {}
        }
        reap_finished_joins(&mut pending_joins);
    }
}

/// join 全部已完成的句柄并报告 panic，未完成的留表。
fn reap_finished_joins(pending_joins: &mut Vec<(&'static str, JoinHandle<()>)>) {
    let mut index = 0;
    while index < pending_joins.len() {
        if pending_joins[index].1.is_finished() {
            let (label, handle) = pending_joins.swap_remove(index);
            if let Err(error) = handle.join() {
                log::error!("reaper: {label} thread panicked: {error:?}");
            }
        } else {
            index += 1;
        }
    }
}

/// 拆卸任务转交独立线程：任务可能无界阻塞（`waitpid`），不得堵管理线程。
/// 线程创建失败时当场执行——语义不丢，代价是管理线程被堵住这一次。
fn spawn_task(task: Box<dyn FnOnce() + Send>) {
    // 闭包装进共享槽：spawn 失败时闭包已被消费、无从取回，拆卸语义
    // （SIGKILL/waitpid）会随之丢失；共享槽使失败时仍可当场执行。
    let slot = std::sync::Arc::new(parking_lot::Mutex::new(Some(task)));
    let slot_for_thread = std::sync::Arc::clone(&slot);
    let spawned = std::thread::Builder::new()
        .name("terminal-reap-task".into())
        .spawn(move || {
            if let Some(task) = slot_for_thread.lock().take() {
                task();
            }
        });
    if let Err(error) = spawned {
        log::error!("reaper: task thread spawn failed: {error}; running inline");
        if let Some(task) = slot.lock().take() {
            task();
        }
    }
}

/// 把线程句柄交给全局回收器 join，立即返回（已完成的当场 join）。
///
/// 取代旧的「限时 join + 超时 detach」：调用方（`Drop`）不再付等待成本，
/// 句柄也不再被丢弃——线程活多久，回收器就等多久，panic 仍会被报告。
pub(crate) fn reap_join(label: &'static str, handle: JoinHandle<()>) {
    if handle.is_finished() {
        if let Err(error) = handle.join() {
            log::error!("reaper: {label} thread panicked: {error:?}");
        }
        return;
    }
    if let Some(sender) = REAPER.as_ref() {
        match sender.send(ReapJob::Join { label, handle }) {
            Ok(()) => return,
            Err(flume::SendError(ReapJob::Join { handle, .. })) => {
                // 回收器已退出：句柄只能 detach，留痕不静默泄漏。
                log::error!("reaper: unavailable, detaching {label} thread");
                drop(handle);
                return;
            }
            Err(flume::SendError(_)) => unreachable!("刚投递的是 Join"),
        }
    }
    log::error!("reaper: unavailable, detaching {label} thread");
    drop(handle);
}

/// 把阻塞式拆卸任务交给全局回收器异步执行，立即返回。
///
/// 任务在独立线程上跑（见 [`spawn_task`]）；回收器不可用时当场执行，
/// 保证拆卸语义（SIGKILL、`waitpid`）不因异步化而丢失。
pub(crate) fn reap_task(task: impl FnOnce() + Send + 'static) {
    if let Some(sender) = REAPER.as_ref() {
        match sender.send(ReapJob::Task(Box::new(task))) {
            Ok(()) => return,
            Err(flume::SendError(ReapJob::Task(task))) => {
                log::error!("reaper: unavailable, running teardown task inline");
                task();
                return;
            }
            Err(flume::SendError(_)) => unreachable!("刚投递的是 Task"),
        }
    }
    log::error!("reaper: unavailable, running teardown task inline");
    task();
}

#[cfg(test)]
mod tests {
    use super::{reap_join, reap_task};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    fn wait_until(deadline: Duration, condition: impl Fn() -> bool) -> bool {
        let started = Instant::now();
        while started.elapsed() < deadline {
            if condition() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        condition()
    }

    #[test]
    fn reap_join_does_not_block_on_a_running_thread() {
        let finished = Arc::new(AtomicBool::new(false));
        let finished_for_thread = Arc::clone(&finished);
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            finished_for_thread.store(true, Ordering::Release);
        });
        let started = Instant::now();
        reap_join("test-slow", handle);
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "reap_join 不得等线程跑完"
        );
        assert!(
            wait_until(Duration::from_secs(5), || finished.load(Ordering::Acquire)),
            "被回收的线程仍须跑完"
        );
    }

    #[test]
    fn reap_task_runs_asynchronously_and_completes() {
        let done = Arc::new(AtomicBool::new(false));
        let done_for_task = Arc::clone(&done);
        let started = Instant::now();
        reap_task(move || {
            std::thread::sleep(Duration::from_millis(200));
            done_for_task.store(true, Ordering::Release);
        });
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "reap_task 不得当场执行任务"
        );
        assert!(
            wait_until(Duration::from_secs(5), || done.load(Ordering::Acquire)),
            "拆卸任务最终必须执行"
        );
    }

    #[test]
    fn blocking_task_does_not_stall_join_reaping() {
        // 先投一个阻塞任务，再投一个很快结束的线程句柄：句柄的 join
        // 不得排在阻塞任务之后（管理线程只转交、不执行任务）。
        let release = Arc::new(AtomicBool::new(false));
        let release_for_task = Arc::clone(&release);
        reap_task(move || {
            while !release_for_task.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let joined = Arc::new(AtomicBool::new(false));
        let joined_for_thread = Arc::clone(&joined);
        reap_join(
            "test-quick",
            std::thread::spawn(move || {
                joined_for_thread.store(true, Ordering::Release);
            }),
        );
        assert!(
            wait_until(Duration::from_secs(5), || joined.load(Ordering::Acquire)),
            "阻塞任务不得堵住句柄回收"
        );
        release.store(true, Ordering::Release);
    }
}
