//! Ghostty 终端引擎：VT 解析、命令分发与公开 API。
//! 以命令方式在 PTY 读取线程与渲染线程间通信。

use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Once};
use std::thread;
use std::time::Duration;

use flume::Sender;

use notification_queue::NotificationQueue;

mod commands;
mod frame_mailbox;
pub(crate) mod input_encoding;
mod internal;
mod notification_queue;
mod program_status;
mod progress;
mod public_api;
mod types;

pub use commands::Command;
pub use commands::PasteMode;
pub use commands::Query;
pub use commands::ViewportTarget;
pub(crate) use program_status::{mark_program_status_dirty, take_program_status_dirty};
pub(crate) use public_api::InputEncoderHandle;
pub use types::*;

use self::frame_mailbox::FrameMailbox;

/// 安装进程级 PNG 解码器：Kitty Graphics Protocol 的 PNG 载荷在进程内解码为 RGBA8。
///
/// 上游把解码器回调存为 libghostty 的全局量且不做同步，要求在任何线程进入
/// libghostty 之前设置完毕；各 VT 线程各自安装会与其他会话的 libghostty 调用相撞。
/// 用上游解码器：它按 libghostty 的分配器上限先取缓冲区再解码，未经该上限的尺寸
/// 不会被 PNG 头放大成巨额分配。
#[cfg(any(target_os = "android", target_os = "linux"))]
fn install_png_decoder() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        if let Err(error) = libghostty_vt::sys::PNG_DECODER
            .install_with(|| Box::leak(Box::new(libghostty_vt::sys::RustPngDecoder::new())))
        {
            log::error!("ghostty_terminal: PNG_DECODER install failed: {error}");
        }
    });
}

/// 库加载即安装 PNG 解码器，理由见 [`install_png_decoder`]。
///
/// Miri 无法执行 FFI（`PNG_DECODER` 安装走 libghostty 门闩），且纯 Rust 单测不触及
/// PNG 解码，故模型检查构建跳过这次进程级安装。
#[cfg(all(any(target_os = "android", target_os = "linux"), not(miri)))]
#[used]
#[unsafe(link_section = ".init_array")]
static PNG_DECODER_INIT: extern "C" fn() = {
    extern "C" fn init() {
        install_png_decoder();
    }
    init
};

/// 终端标题与 pwd 的共享缓存：`(title, pwd)`，分别是 OSC 0/2 与
/// OSC 7 原文。VT 线程经 `OnTitleChanged`/`OnPwdChanged` 回调写入，
/// 宿主直接读缓存，不再逐帧经查询通道向 VT 线程轮询（标题刷新与
/// 击键同级，VT 忙于输出时一次轮询最长阻塞一个查询超时）。
pub(crate) type TitlePwdCache = Arc<Mutex<(String, String)>>;

/// Ghostty VT 引擎的句柄：持命令/查询通道、单元帧邮箱与 VT 线程。
///
/// 对外只暴露无状态查询与动作下发；网格状态由 VT 线程独占。
pub struct GhosttyTerminal {
    pub(crate) cmd_tx: Sender<Command>,
    pub(crate) query_tx: Sender<Query>,
    /// 输入编码模式快照：VT 线程每批命令后发布，输入线程本地编码时读取。
    pub(crate) input_snapshot: Arc<AtomicU64>,
    /// 本地输入编码器（键鼠/粘贴/焦点）：输入线程持锁当场编码，
    /// 不经查询队列等 VT 应答。句柄可克隆出会话锁外使用。
    pub(crate) input_encoder: Arc<Mutex<input_encoding::LocalInputEncoder>>,
    /// 单元帧邮箱（VT 线程写入，渲染线程取走）：只保留最新一帧。
    pub(crate) cell_data_mailbox: Arc<FrameMailbox>,
    /// 上游 OSC 52 回调事件接收端（VT 线程经 `on_clipboard_write` 推送）。
    /// session 在 flush 后收割到锁存槽；BDD 直接轮询断言。
    pub(crate) clipboard_rx: flume::Receiver<(String, String)>,
    /// OSC 52 读取请求（选择器名）接收端：VT 线程在输入预处理阶段拦截并推送。
    pub(crate) clipboard_read_rx: flume::Receiver<String>,
    /// OSC 5522 同步读槽位（与 VT 回调共享）：宿主答复优先交付等待中的回调。
    pub(crate) sync_clipboard_read:
        Arc<parking_lot::Mutex<Option<std::sync::mpsc::SyncSender<Option<String>>>>>,
    /// 上游 OSC 9/777 通知队列（VT 线程经 `on_desktop_notification` 推送）。
    /// 收割方逐帧取走，转成带会话归属的通知事件。
    pub(crate) notification_queue: Arc<NotificationQueue>,
    pub(crate) handle: Option<thread::JoinHandle<()>>,
    pub(crate) pty_write_responses: Arc<Mutex<internal::VtResponseBuffer>>,
    /// 标题/pwd 共享缓存（见 [`TitlePwdCache`]）：VT 回调写入，
    /// 标题查询只读此处。
    pub(crate) title_pwd: TitlePwdCache,
    /// `Terminal::active_screen() == Alternate` 的无锁镜像，由 VT 线程每帧更新。
    /// 供 Android 输入路径免阻塞 RPC 检出备用屏（vim/less/htop），使触摸滚动
    /// 转发为滚轮转义序列而非滚动本地回滚（备用屏会吞掉滚轮）。
    pub(crate) alt_screen_active: Arc<AtomicBool>,
    /// 鼠标上报（DECSET 1000/1002/1003）是否启用的无锁镜像，同样由 VT 线程
    /// 每帧刷新。触摸拖动每个事件都要判断一次是否转发滚轮给远端，读原子量
    /// 才能让 UI 线程完全不碰查询通道。
    pub(crate) mouse_tracking_active: Arc<AtomicBool>,
    /// 会话可见性（mode 2033）：与 VT 线程共享同一原子量。
    pub(crate) visible: Arc<AtomicBool>,
    /// OSC 9;4 进度上报的最近值锁存，宿主每帧取走。
    pub(crate) progress_report: Arc<progress::ProgressReportState>,
    /// OSC 7501 程序状态记录集：VT 回调写入，宿主取全量快照。
    pub(crate) program_status: Arc<program_status::ProgramStatusState>,
    /// RIS / 会话重置代数：VT 线程据此失效搜索状态（搜索对象只在 VT 线程）。
    pub(crate) reset_generation: Arc<AtomicU64>,
    /// 终端响铃（BEL）的无锁镜像：上游 `on_bell` 回调置位，收割方每帧取走复位。
    /// 与 [`Self::mouse_tracking_active`] 同款的无锁镜像——VT 写入路径上的回调
    /// 不得阻塞，原子量恰好满足。
    pub(crate) bell_flag: Arc<AtomicBool>,
    /// VT 线程上 `Terminal::resize` 失败留下的标记：网格仍是旧尺寸，而
    /// `Session::resize` 已按「命令已入队」把缓存尺寸发布成新值。调用方据此
    /// 让下一次 resize 事件（即使尺寸相同）重试，修复永久分歧。
    pub(crate) resize_failed: Arc<AtomicBool>,
    /// VT 线程的忙标记：存「自忙起时刻」的单调纳秒读数，0 = 空闲等待。
    ///
    /// 挂起判定看的是「有工作在途却久不返回」：VT 线程卡在命令处理里时该值停在
    /// 原处不动，判定方取当前读数相减即得挂起时长。空闲时 VT 线程阻塞在通道
    /// 等待上，计数不推进——故不能把「计数未推进」当作挂起证据。
    pub(crate) vt_busy_since_nanos: Arc<AtomicU64>,
    /// 行级抽取的可观测计数，仅测试使用。
    #[cfg(test)]
    pub(crate) cache_stats: internal::CacheStats,
    /// 最近一次**已送达**的滚动请求序号（0 = 从未下发过滚动命令）。
    ///
    /// 渲染侧拿它与帧携带的「VT 已处理的最后一个序号」比较：帧的序号更小即
    /// 说明该帧早于在途的滚动命令。
    pub(crate) latest_scroll_request_id: AtomicU64,
    /// 命令入队失败的告警闸门：命令通道有界，VT 线程繁忙时入队会失败。
    /// 逐次告警会把 logcat 刷成洪水（实测一次输出高峰刷出两万余行），
    /// 故按窗口限频，并带上窗口内累计丢弃次数。
    pub(crate) cmd_drop_log: crate::slow_log::CountedLogThrottle,
    /// 批大小计数（批数 / 最大批条数），仅测试使用。
    #[cfg(test)]
    pub(crate) batch_stats: internal::BatchStats,
}

/// Terminate 投递的短时等待：`try_send` 在队列满时失败，但 VT 线程按批排空
/// 有界队列，短等待通常即可送达；重试在回收器任务里跑，不阻塞析构。
const TERMINATE_SEND_TIMEOUT: Duration = Duration::from_millis(50);

/// 投递 `Command::Terminate` 并报告是否送达，`timeout` 为队列满时的等待上限。
///
/// 队列满是常态而非异常：VT 线程按批排空有界队列，一次 `try_send` 失败就放弃
/// 等于把终止推迟到信道彻底断开，回滚缓冲与终端存储的回收都被推到不确定的
/// 更晚时刻。故失败时给一次有界等待（在回收器任务内）。
fn deliver_terminate(cmd_tx: &Sender<Command>, timeout: Duration) -> bool {
    match cmd_tx.try_send(Command::Terminate) {
        Ok(()) => true,
        Err(error) => {
            log::warn!(
                "ghostty_terminal: try_send Terminate failed ({error}), retrying with timeout"
            );
            cmd_tx.send_timeout(Command::Terminate, timeout).is_ok()
        }
    }
}

impl Drop for GhosttyTerminal {
    fn drop(&mut self) {
        // 不阻塞：Terminate 先 try_send，队列满时把限时重试交回收器任务；
        // VT 线程句柄交回收器 join。旧实现在此最多等约 400ms（投递重试 +
        // 限时 join），超时后 detach 泄漏句柄。命令通道随本对象析构断开，
        // 即便 Terminate 最终没送达，VT 线程也会因通道断开退出并被回收。
        if self.cmd_tx.try_send(Command::Terminate).is_err() {
            let cmd_tx = self.cmd_tx.clone();
            crate::terminal::reaper::reap_task(move || {
                if !deliver_terminate(&cmd_tx, TERMINATE_SEND_TIMEOUT) {
                    log::error!("ghostty_terminal: failed to deliver Command::Terminate");
                }
            });
        }
        if let Some(handle) = self.handle.take() {
            crate::terminal::reaper::reap_join("ghostty-vt", handle);
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod input_output_tests;

#[cfg(test)]
mod snapshot_cache_unit_tests;

#[cfg(test)]
mod key_encoding_tests;
