//! 自定义 `log::Log` 实现，写入 logcat，由 `JNI_OnLoad` 初始化。

#![cfg(target_os = "android")]

use core::ffi::{c_char, c_void};
use log::{Level, Log, Metadata, Record};
use std::ffi::CString;

// ── Android 日志优先级（来自 <android/log.h>） ─────────────────────────

const ANDROID_LOG_VERBOSE: i32 = 2;
const ANDROID_LOG_DEBUG: i32 = 3;
const ANDROID_LOG_INFO: i32 = 4;
const ANDROID_LOG_WARN: i32 = 5;
const ANDROID_LOG_ERROR: i32 = 6;

// SAFETY: `__android_log_write` 是 liblog.so 公开的 NDK 日志函数。`tag` 与 `text`
// 指针须为 NUL 结尾的 C 字符串且在调用期间有效；所有调用点传入的 CString/str::as_ptr
// 均指向生命周期长于本次调用的字符串（见下方 `log`）。
#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(prio: i32, tag: *const c_char, text: *const c_char) -> i32;
}

fn level_to_android(level: Level) -> i32 {
    match level {
        Level::Error => ANDROID_LOG_ERROR,
        Level::Warn => ANDROID_LOG_WARN,
        Level::Info => ANDROID_LOG_INFO,
        Level::Debug => ANDROID_LOG_DEBUG,
        Level::Trace => ANDROID_LOG_VERBOSE,
    }
}

/// 错误策略的「输出日志并崩溃退出」的日志安装保证：`JNI_OnLoad` 由 VM 在加载本库时
/// 调用，早于任何 JNI 方法，因此 logger 在第一个 `log::*` 调用之前即已就位。
///
/// 曾经的 `NativeBridge.initLogger` 由 Kotlin 的独立线程异步调用，启动数秒内的致命
/// 退出会抢在该线程之前，经 `log` 门面的原因被静默丢弃，现场只剩无符号 tombstone
/// （2026-10-02 真机启动崩溃即为此）。`#[unsafe(no_mangle)]` 是 JNI 的 ABI 约定。
#[unsafe(no_mangle)]
pub extern "system" fn JNI_OnLoad(_vm: *mut c_void, _reserved: *mut c_void) -> i32 {
    // 跨越 extern "system" 的 panic 会直接 abort 进程；初始化失败时宁可拒绝加载
    //（Java 侧得到可恢复的 UnsatisfiedLinkError），也不要把半初始化状态带进运行时。
    let initialized = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::initialize_java_vm(_vm);
        init();
    }));
    if initialized.is_err() {
        // logger 可能尚未安装，直接走 liblog 保证失败原因可查。
        // SAFETY: 两个 C 字符串均为静态 NUL 结尾字面量。
        unsafe {
            __android_log_write(
                ANDROID_LOG_ERROR,
                c"torvox".as_ptr(),
                c"JNI_OnLoad panicked during initialization".as_ptr(),
            );
        }
        return JNI_ERR;
    }
    JNI_VERSION_1_6
}

/// `JNI_OnLoad` 返回的 JNI 版本（`jni.h` 的 `JNI_VERSION_1_6`）：返回任何有效版本即
/// 使 VM 为本库缓存 JNIEnv；仅初始化失败时返回 `JNI_ERR` 拒绝加载。
const JNI_VERSION_1_6: i32 = 0x0001_0006;
const JNI_ERR: i32 = -1;

// ── Logger ─────────────────────────────────────────────────────────────

struct AndroidLogger;

impl Log for AndroidLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        crate::android::log_enabled(metadata, log::max_level())
    }

    fn log(&self, record: &Record) {
        // `log!` 宏只查 `max_level()`，不查 `enabled()`：模块级过滤必须在这里再判一次，
        // 否则 wgpu/naga 的逐帧 Debug 日志仍会灌满 logcat（实测单次启动数万行）。
        if !self.enabled(record.metadata()) {
            return;
        }
        let tag = record.target();
        let message = format!("{}", record.args());
        let prio = level_to_android(record.level());
        let tag_c = CString::new(tag).unwrap_or_else(|_| {
            // SAFETY: "Rust" 不含内部 NUL 字节
            CString::new("Rust").expect("hardcoded string without NUL")
        });
        // 消息里含内嵌 NUL 时截断到第一个 NUL：整条丢弃会把 panic 现场（路径、
        // 用户可控的字符串）变成空行，而空行既无处可查也读不出「出过什么事」。
        let message_end = message.find('\0').unwrap_or(message.len());
        // SAFETY: 已截断到首个 NUL 之前，该切片不含 NUL 字节。
        let message_c = CString::new(&message[..message_end]).expect("truncated before first NUL");
        // SAFETY: `__android_log_write` 是公开 NDK 函数，指针指向有效的 NUL 结尾 C 字符串。
        unsafe {
            __android_log_write(prio, tag_c.as_ptr(), message_c.as_ptr());
        }
    }

    fn flush(&self) {}
}

static LOGGER: AndroidLogger = AndroidLogger;

/// 把 libghostty 的日志回调转发到 `log` 门面，scope 作为 target。
struct GhosttyLogger;

impl libghostty_vt::sys::Logger for GhosttyLogger {
    fn log(&self, level: libghostty_vt::sys::Level, scope: &str, message: &str) {
        let level = match level {
            libghostty_vt::sys::Level::Error => Level::Error,
            libghostty_vt::sys::Level::Warning => Level::Warn,
            libghostty_vt::sys::Level::Info => Level::Info,
            libghostty_vt::sys::Level::Debug => Level::Debug,
            _ => Level::Debug,
        };
        log::log!(target: scope, level, "{message}");
    }
}

static GHOSTTY_LOGGER: GhosttyLogger = GhosttyLogger;

/// 必须且只需调用一次（经 [`std::sync::Once`] 幂等）。
pub(crate) fn init() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        log::set_logger(&LOGGER).expect("Logger already set");
        // 初值随构建类型：发布构建放行到信息级，与宿主的 `LogLevel.DEFAULT`
        // 同口径（见 `crate::android::default_log_level_filter`）。宿主随后会用
        // 持久化的设置值覆盖它，但这段窗口里初值已经在生效。
        log::set_max_level(crate::android::default_log_level_filter(cfg!(
            debug_assertions
        )));
        // 未安装时上游把内部日志全部静默丢弃：VT 解析错误、分配失败、状态机异常
        // 一律无从查证，而 Ghostty 是本项目终端状态的单一来源。装上后这些消息经
        // `log` 门面进同一个 logcat sink，scope 作为 target，与本 crate 日志同源。
        // 上游只接受静态 logger 引用，并要求在任何线程进入 libghostty 之前安装；
        // 本函数只由 `JNI_OnLoad` 调用，VM 加载本库时执行，早于任何 JNI 方法。
        libghostty_vt::sys::LOGGER
            .install(&GHOSTTY_LOGGER)
            .expect("libghostty-vt logger already set");
        install_panic_hook();
    });
}

/// wgpu 在 `Device::poll` 真出错时内部 panic 的消息前缀。
///
/// 来自上游 `wgpu_core::backend::wgpu_core::handle_error_fatal`：`panic!("Error in {operation}: {f}")`，
/// 其中 `operation` 固定为 `"Device::poll"`。该 panic
/// 会被 `render::context::poll::poll_outcome` 的 `catch_unwind` 接住并归一成设备丢失结局；
/// 丢失本身已由 `mark_device_lost` 记一条 error，钩子再记一条 error 只是同一事件的
/// 副本（`render-stability` 要求只记一条）。其余 panic 均记 error，不吞、不滤 tag。
const EXPECTED_POLL_PANIC_PREFIX: &str = "Error in Device::poll: ";

/// 将任意 Rust 线程的 panic 连同 backtrace 导入日志系统。
///
/// 无此钩子时，非 JNI 线程（如 `session/spawn.rs` 起的 PTY 读取线程，无 `catch_unwind`）
/// 的 panic 只进 stderr，在 Android 上不可见：线程静默死亡且丢失崩溃现场；
/// Kotlin 的 `Thread.setDefaultUncaughtExceptionHandler` 不覆盖 Rust 线程。
/// `Backtrace::force_capture()` 在 release 构建下无需 `RUST_BACKTRACE` 亦生效。
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        let payload_text = crate::panic_text(info.payload());
        // 载荷压成单行再记：wgpu 的判死载荷自带空行（正文与 `Caused by:` 原因树
        // 之间），按行采集的日志通道会在空行处截断记录，原因就此丢失——真机日志
        // 里只剩「Error in Device::poll: Validation Error」，判死原因
        // 「Parent device is lost」整段不见。压平后原因仍在正文里。
        let text = crate::panic_record_text(&payload_text, info.location());
        if payload_text.starts_with(EXPECTED_POLL_PANIC_PREFIX) {
            log::debug!("panic (expected, classified by caller): {text}\n{backtrace}");
        } else {
            log::error!("panic: {text}\n{backtrace}");
        }
    }));
}
