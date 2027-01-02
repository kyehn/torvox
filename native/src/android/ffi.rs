//! JNI FFI 桥接层：导出 `extern "system"` 函数供 Kotlin 调用，命名遵循
//! `Java_terminal_emulator_bridge_NativeBridge_<方法名>`。会话经 `initSession` 注册、
//! `destroySession` 注销、`switchSession` 切换；事件推入全局队列由 `pollEvent` 排空。
//!
//! 线程模型：各导出的调用线程随触发源而异（生命周期与焦点多在 `Dispatchers.IO`，
//! 硬件按键在 UI 线程，渲染线程也会发起会话拆卸、切换与焦点重发）。
//! 无界等待只有两类：`initSession` 的 fork/execve（不在锁内调用），以及 GPU 初始化
//! （`render` 首次调用、`attachWindow` 与 `prefetchRenderState` 共用同一条路径，
//! GPU 故障时可挂起；其中 `attachWindow` 在 `sessionLock` 内调用，
//! 与该处锁内 join 同一取舍）。
//! 其余等待皆有限额（网格命令 `try_send`、查询 RPC 有界超时、PTY 排空限时，
//! 线程 join 限时，取纹理另有时限）。`pollEvent` 由活动会话的渲染线程按帧率调用。
//!
//! 并发：会话注册表是 `RwLock`（读多于写，锁只在 `registry` 模块内取得），
//! `EVENT_QUEUE` 是 `Mutex`，
//! `ACTIVE_SESSION_ID` 是 `AtomicU64`（`Acquire`/`Release`，0 = 无活跃会话）。
//! 锁顺序 `SESSION_REGISTRY` → `Session` → `exit_code`；`EVENT_QUEUE` 独立加锁，
//! 绝不在持有 `Session` 锁时获取。

use parking_lot::{Condvar, Mutex};
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicI32;
use std::sync::atomic::AtomicI64;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::event::Event;
use jni::objects::{JClass, JString};
use jni::objects::{JLongArray, JObject};
use jni::strings::JNIString;
use jni::sys::{
    JNI_FALSE, JNI_TRUE, jboolean, jbyteArray, jfloat, jfloatArray, jint, jintArray, jlong,
    jlongArray, jobjectArray, jsize, jstring,
};
use jni::{Env, EnvUnowned, jni_str};

use super::text_utils::encode_meta_prefix;
use crate::render::GpuError;
use crate::render::cell_builder::SearchHighlight;
use crate::render::cell_builder::{SEARCH_HIGHLIGHT_CURRENT_ALPHA, SEARCH_HIGHLIGHT_OTHER_ALPHA};
use crate::terminal::ShellEnv;
use crate::terminal::ghostty_terminal::{GhosttyTerminal, Query};

use crate::terminal::session::Session;
use crate::terminal::theme;
use libghostty_vt::key;
use std::sync::Arc;

/// 捕获逸出 JNI 导出函数体的 panic。panic 越过 `extern "system"` 边界属未定义行为
/// （进程 abort）——所有会话瞬间死亡且崩溃处理器不运行。本守卫把 panic 与 Rust 错误
/// 转为 Java RuntimeException，并向 Kotlin 返回**调用点声明**的失败值。
macro_rules! jni_export_guard {
    ($unowned:expr, $failure:expr, |$env_param:ident| $call:expr) => {{
        $unowned
            .with_env(|$env_param| -> jni::errors::Result<_> { Ok($call) })
            .resolve_with::<ThrowRuntimeExAndFailure<_>, _>(|| $failure)
    }};
}

/// 把错误与 panic 转为 Java `RuntimeException` 并返回调用点声明的失败值。
///
/// 与 `jni::errors::ThrowRuntimeExAndDefault` 的唯一差别是缺省值来源：后者恒返回
/// `T::default()`。若守卫照搬它，渲染导出声明的失败值 `-1` 会变成 `0`，而 `0` 在
/// Kotlin 侧意为「空闲帧」——panic 就此被伪装成一帧无输出，渲染线程据此继续空转。
struct ThrowRuntimeExAndFailure<T>(std::marker::PhantomData<T>);

impl<T: Copy + Default, E: std::error::Error> jni::errors::ErrorPolicy<T, E>
    for ThrowRuntimeExAndFailure<T>
{
    type Captures<'local: 'native_method, 'native_method> = T;

    fn on_error<'local: 'native_method, 'native_method>(
        env: &mut Env<'local>,
        failure: &mut T,
        error: E,
    ) -> jni::errors::Result<T> {
        if !env.exception_check() {
            let _ = env.throw(format!("Rust error: {error}"));
        }
        Ok(*failure)
    }

    fn on_panic<'local: 'native_method, 'native_method>(
        env: &mut Env<'local>,
        failure: &mut T,
        payload: Box<dyn std::any::Any + Send + 'static>,
    ) -> jni::errors::Result<T> {
        if env.exception_check() {
            // 已有 Java 异常在飞，载荷只需处置掉：仍走同一条「不销毁」路径。
            take_panic_text_and_leak(payload);
        } else {
            let _ = env.throw(format!("Rust panic: {}", take_panic_text_and_leak(payload)));
        }
        Ok(*failure)
    }
}

/// 取 panic 载荷的可读文本，并**故意泄漏**该载荷本身。
///
/// 本函数跑在**解卷路径**上：此刻已经有一个 panic 在途。载荷的 `Box` 若在此按值
/// 销毁、而载荷元素的 `Drop` 又 panic，就是「解卷中解卷」——Rust 不会尝试第二次
/// 解卷，而是直接 `abort`。这正是 `jni_export_guard!` 唯一还能漏出 abort 的机制：
/// 守卫接住了首个 panic，却在**处理**它时崩掉，调用方连 Java 异常都拿不到。
/// 真机日志里 `prefetchRenderState` 的 SIGABRT 即属此类（栈顶是 `abort`，而不是
/// `rust_panic` 的展开路径）。
///
/// 故按「崩溃路径上宁可漏几字节」取舍：`mem::forget` 掉整个 `Box`。panic 载荷
/// 通常是 `&'static str` 或 `String`，泄漏量可忽略；而把它误降级成整进程 abort 的
/// 代价比高得多——那会丢掉本已备好的诊断信息，且不可恢复。
///
/// 刻意做成独立函数而非内联进 `on_panic`：`on_panic` 需要活的 `&mut Env`（只有设备上
/// 才有），抽出来才能在宿主单测里钉住「绝不销毁」这一条性质。
fn take_panic_text_and_leak(payload: Box<dyn std::any::Any + Send + 'static>) -> String {
    // 必须写 `as_ref()`（即 `&*payload`），不能写 `&payload`。
    //
    // 后者靠 deref coercion 把 `&Box<dyn Any + Send>` 转成 `&(dyn Any + Send)`，
    // 转出来的 trait object 丢掉了具体类型：实测 `&payload` 调 `downcast_ref` 恒为
    // `None`，而 `&*payload` 正常命中。后果是**每一个真实 panic 的文本都被报成
    // "non-string panic payload"**——守卫明明接住了 panic，抛给 Java 的诊断却是
    // 一句占位话，等于把最该看清的那条信息抹掉。此处曾经就是这样错的。
    let text = crate::panic_text(payload.as_ref());
    std::mem::forget(payload);
    text
}

/// 把 `jint` 收窄到无符号小类型，越界抛 `IllegalArgumentException` 并返回 `None`。
///
/// `as` 在此处是静默截断：鼠标按钮 65536 会落进合法的小按钮号，越界的模式号同理，
/// 与「该模式确实关闭 / 确实无按键」无法区分。仓库内行列与像素尺寸早已改用
/// `try_from` + 抛错（见 `initSession`、`setPixelSize`），此处补齐其余跨语言收窄点。
fn narrow_jint<T>(env: &mut Env<'_>, method: &str, field: &str, value: jint) -> Option<T>
where
    T: TryFrom<jint>,
{
    if let Ok(narrowed) = T::try_from(value) {
        Some(narrowed)
    } else {
        let message =
            jni::strings::JNIString::from(format!("{method}: {field} out of range: {value}"));
        if !env.exception_check() {
            let _ = env.throw_new(jni_str!("java/lang/IllegalArgumentException"), &message);
        }
        None
    }
}

/// 会话不存在（注册表查无此 id）时抛出。
///
/// 与其余故障**必须**分用异常类型：Kotlin 侧 [`Bridge.onSession`] 只把本类型当作
/// 会话竞态（Activity 重建/进程回收，见 DESIGN）并回缺省值，其余异常照实上抛。
/// 二者共用一个 `RuntimeException` 时，「PTY 写入失败」「主题不存在」「尺寸越界」
/// 等真实故障会被一并说成「会话已销毁」而无声消失——日志里只剩一句错误的归因。
fn throw_session_missing(env: &mut Env<'_>, method: &str) {
    let message = jni::strings::JNIString::from(format!("{method}: session not found"));
    if !env.exception_check() {
        let _ = env.throw_new(jni_str!("java/lang/IllegalStateException"), &message);
    }
}

// ══════════════════════════════════════════════════════════════════════════
// NDK FFI 声明
// ══════════════════════════════════════════════════════════════════════════

#[cfg(target_os = "android")]
type JNIEnvPtr = *mut std::ffi::c_void;
#[cfg(target_os = "android")]
type JObjectPtr = *mut std::ffi::c_void;
#[cfg(target_os = "android")]
use jni::sys::jobject;

// SAFETY: 这些是来自 `libandroid.so` 的公开 Android NDK 函数。指针参数必须是有效的
// JNI 环境与 jobject 引用，调用方通过 JNI 入口点从 Kotlin/Java 运行时接收有效参数
// 从而保证这一点。
#[cfg(target_os = "android")]
#[link(name = "android")]
unsafe extern "C" {
    pub(crate) fn ANativeWindow_fromSurface(
        env: JNIEnvPtr,
        surface: JObjectPtr,
    ) -> *mut std::ffi::c_void;
    pub(crate) fn ANativeWindow_release(window: *mut std::ffi::c_void);
    pub(crate) fn ANativeWindow_setBuffersGeometry(
        window: *mut std::ffi::c_void,
        width: i32,
        height: i32,
        format: i32,
    ) -> i32;
}

// ══════════════════════════════════════════════════════════════════════════
// 会话注册表
// ══════════════════════════════════════════════════════════════════════════

/// 光标载体无值：首帧尚未被渲染线程取走，或该帧的光标不可见（隐藏、滚出视口）。
const RENDERED_CURSOR_NONE: i64 = -1;

/// 渲染帧回滚长度无值：首帧尚未被渲染线程取走。
const RENDERED_SCROLLBACK_NONE: i32 = -1;

/// 渲染循环的唤醒源：一个「代数 + 条件变量」。
///
/// 渲染线程没有自己的输入队列可等，旧实现让它在 Kotlin 侧 `LockSupport.parkNanos`
/// 定时醒来轮询输出：活跃时每 17ms 空转一次，空闲闭锁 500ms 则让**没有输入**的
/// 后台输出最坏等满半秒才上屏。把等待搬到原生条件变量后，PTY 读线程与 Kotlin 侧
/// 信号（vsync/输入/滚动）都只是把代数 +1 并 `notify_all`：输出到达即刻返回，
/// 空闲时一次唤醒都不发。
///
/// 代数而非裸信号量：等待方把「上次醒来时的代数」带进来，若期间已有 notify，
/// `wait` 立即返回而不丢失唤醒，也不需要额外的「先检查后睡眠」窗口。
#[derive(Default)]
struct RenderWake {
    generation: Mutex<u64>,
    condvar: Condvar,
}

impl RenderWake {
    /// 通知等待方：代数 +1 并唤醒。可从任意线程调用（读线程、UI 线程、渲染线程自身）。
    fn notify(&self) {
        let mut generation = self.generation.lock();
        *generation = generation.saturating_add(1);
        drop(generation);
        self.condvar.notify_all();
    }

    /// 等到代数变化或超时，返回当前代数。`timeout` 为零表示不等待。
    fn wait(&self, last_generation: u64, timeout: Duration) -> u64 {
        let mut generation = self.generation.lock();
        if *generation == last_generation && !timeout.is_zero() {
            // 超时结果无需区分：返回的代数相同即「没等到东西」，调用方照旧落一帧。
            let _timeout_result = self.condvar.wait_for(&mut generation, timeout);
        }
        *generation
    }
}

struct SessionEntry {
    /// 会话句柄：关在 [`registry::SessionHandle`] 里，模块外取不出来——
    /// 会话句柄 MUST 在注册表读锁内取得、锁外使用，这条纪律由字段可见性保证。
    session: registry::SessionHandle,
    /// 本会话渲染循环的唤醒源。PTY 输出到达（读线程）与 Kotlin 侧信号共用它。
    render_wake: Arc<RenderWake>,
    /// 渲染线程每消费一帧新数据就以 `Release` 写入本会话**那一帧**的光标格
    /// （编码见 [`pack_rendered_cursor`]）。读方是输入法锚点上报：主线程、逐键发生，
    /// 只做一次 `Acquire` 读——不发 VT 查询、不取会话锁。会话锁可能被 PTY 写入按住，
    /// 而锚点必须在同一拍里给出坐标（旧路走同步查询，实测每次组字回退等 18ms p50）。
    ///
    /// 用 `Arc` 包裹：帧路径在**注册表锁之外**发布（见
    /// [`registry::frame_handles`]），发布载体须能与注册表项分离。
    rendered_cursor: Arc<AtomicI64>,
    /// 同一帧的回滚长度（`CursorInfo.scrollback_length`）。滚动钳位与选区手柄
    /// 每帧都要用；改读此处后不再向 VT 线程发同步 RPC——VT 忙于输出时那次查询
    /// 最长阻塞 500ms，正是滚动/拖柄的卡顿来源。
    rendered_scrollback: Arc<AtomicI32>,
    /// 同一帧的视口顶行绝对行号（锚在内容上）。搜索高亮与选区手柄按它折算行号：
    /// 浏览期间新输出只把活动区底边推远，视口顶行不动。
    rendered_viewport_row: Arc<AtomicI32>,
    /// 已**呈现**的新数据帧计数。只在帧真正走完呈现后才 `fetch_add`；仪器化测试
    /// 据此确认「写进 VT 的内容已经上屏」——[`Self::rendered_cursor`] 在取帧阶段
    /// 就发布，取帧到呈现之间可能隔着数十到数百毫秒的绘制，慢帧下截图会早于呈现。
    presented_frame_seq: AtomicU64,
    /// PTY 摄入标志的共享镜像。渲染线程每帧读清它；放在注册表而非会话里，
    /// 是因为取会话锁可能被 VT 解析按住数十毫秒。
    new_output: Arc<AtomicBool>,
    /// 备用屏激活的共享镜像，与 `new_output` 同批上报，读取同样不取会话锁。
    alt_screen_active: Arc<AtomicBool>,
    /// 鼠标上报（DECSET 1000/1002/1003）开关的共享镜像，与备用屏同款：
    /// VT 线程每帧刷新，输入路径（触摸拖动、外接滚轮）每个事件都要判一次，
    /// 读原子量才让 UI 线程完全不碰会话锁。
    mouse_tracking_active: Arc<AtomicBool>,
    /// VT 线程忙标记：存「自忙起时刻」的 Rust 单调时钟读数，0 = 空闲等待。
    ///
    /// 看门狗据此判「VT 层挂起」：有工作在途却久不返回。空闲会话读数为 0，
    /// 不会被误判成挂起。读它不取会话锁（会话锁可能被 PTY 写入按住数秒）。
    vt_busy_since_nanos: Arc<AtomicU64>,
    /// PTY 输出投递忙标记：存「自忙起时刻」的读数，0 = 未在投递。
    ///
    /// 非零且久不归零即「输出已读出却交不出去」——归因指向下游未消费，
    /// 而不是读取线程卡死。
    pty_send_since_nanos: Arc<AtomicU64>,
    /// 会话缓存的网格尺寸（高 32 位行、低 32 位列）。
    ///
    /// 会话侧同一份原子量的镜像：查询网格尺寸走 UI 线程，取会话锁会把它按在
    /// PTY 收割与 VT 解析上，并把注册表读锁一并按住（销毁/切换会话都要写锁）。
    grid_size_packed: Arc<AtomicU64>,
    /// VT 查询通道（与终端那一条同通道）。
    ///
    /// 会话锁内克隆的副本：查询通道在会话存活期内不变（RIS 重置只投命令，不换
    /// 通道），故注册表持一份即可。取查询通道走 UI 线程（标题刷新与击键同级、
    /// 搜索逐键），取会话锁会把它按在 PTY 收割与 VT 解析上。
    query_tx: flume::Sender<Query>,
    /// 标题/pwd 共享缓存：VT 回调写入，标题刷新读缓存替代经查询
    /// 通道轮询 VT 线程（与击键同级频率，VT 忙时轮询最长阻塞一个
    /// 查询超时）。
    title_pwd: crate::terminal::ghostty_terminal::TitlePwdCache,
    /// 本地输入编码器句柄：键鼠/粘贴编码不走查询队列、不取会话锁，
    /// 注册表持一份克隆供输入路径直接取用。
    input_encoder: crate::terminal::ghostty_terminal::InputEncoderHandle,
    /// 会话 home（创建时经 `ShellEnv` 解析好的值）。
    ///
    /// 会话标题的 OSC 7 回退把路径前缀折叠为 `~`，匹配对象必须是**本会话**的
    /// home：它随 Nix 变种与调用方配置变化，不是全局常量，故随条目存注册表。
    home: String,
}

impl SessionEntry {
    fn new(session: Arc<Mutex<Session>>, render_wake: Arc<RenderWake>, home: String) -> Self {
        let (
            new_output,
            alt_screen_active,
            mouse_tracking_active,
            vt_busy_since_nanos,
            pty_send_since_nanos,
            grid_size_packed,
            query_tx,
            title_pwd,
            input_encoder,
        ) = {
            let session = session.lock();
            (
                session.new_output_flag(),
                session.alt_screen_active_flag(),
                session.mouse_tracking_active_flag(),
                session.vt_busy_since_nanos_flag(),
                session.pty_send_since_nanos_flag(),
                session.grid_size_mirror(),
                session.terminal().query_channel(),
                session.terminal().title_pwd_cache(),
                session.terminal().input_encoder_handle(),
            )
        };
        Self {
            session: registry::SessionHandle::new(session),
            render_wake,
            rendered_cursor: Arc::new(AtomicI64::new(RENDERED_CURSOR_NONE)),
            rendered_scrollback: Arc::new(AtomicI32::new(RENDERED_SCROLLBACK_NONE)),
            rendered_viewport_row: Arc::new(AtomicI32::new(RENDERED_SCROLLBACK_NONE)),
            presented_frame_seq: AtomicU64::new(0),
            new_output,
            alt_screen_active,
            mouse_tracking_active,
            vt_busy_since_nanos,
            pty_send_since_nanos,
            grid_size_packed,
            query_tx,
            title_pwd,
            input_encoder,
            home,
        }
    }
}

/// 一帧的 `CursorInfo` → [`SessionEntry::rendered_cursor`] 的编码，格式同
/// `getCursorViewportPacked`：`(row << 32) | col`，不可见时为 [`RENDERED_CURSOR_NONE`]。
///
/// 不含第二次解读：`CursorInfo` 的行列本就由 `cursor_in_viewport` 产出（隐藏与
/// 滚出视口都表现为 `visible = false`），故这里只做打包。
fn pack_rendered_cursor(info: &crate::terminal::ghostty_terminal::CursorInfo) -> i64 {
    if info.visible {
        (i64::from(info.row) << 32) | i64::from(info.col)
    } else {
        RENDERED_CURSOR_NONE
    }
}

/// 全局渲染状态：Android 渲染线程使用的 wgpu 渲染器 + 字体管线。首次 `attachWindow`
/// 时惰性创建，由 JNI 渲染线程持有（Kotlin 渲染循环只从单一线程调用 `render`）。
/// `Renderer` 是 `Send + Sync`（`render::context` 的编译期测试保证），故互斥锁安全，
/// 且争用可忽略（每帧一次 `render`）。
static RENDER_STATE: Mutex<Option<RenderState>> = Mutex::new(None);

/// 当前 surface 挂载在（全局）渲染状态上的会话 id，0 = 无。`detachWindow` 仅在调用方
/// 是属主会话时才丢弃 surface——`switchSession` 先挂载新会话的 surface 再释放旧的，
/// 无条件 detach 会抹掉刚挂载的 surface（首个之后的每个会话都黑屏）。
#[cfg(target_os = "android")]
static ATTACHED_SESSION_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 渲染暂停标志的原子镜像。
///
/// 渲染状态锁被整帧 GPU 工作持有，旁路线程不能去抢它；而「宿主此刻是否还在渲染」
/// 正是剪贴板应答缺失的分级依据：暂停期间（切后台、设置页、Surface 销毁）宿主
/// 不派发应答，超时是必然的正常退化。镜像由 `setRenderPaused` 导出同步写入。
static RENDER_PAUSED_FLAG: AtomicBool = AtomicBool::new(false);

/// 记录宿主的渲染暂停状态（供旁路线程无锁读取）。
pub(crate) fn set_render_paused_flag(paused: bool) {
    RENDER_PAUSED_FLAG.store(paused, Ordering::Release);
}

/// 宿主此刻是否暂停了渲染。
pub(crate) fn render_paused_flag() -> bool {
    RENDER_PAUSED_FLAG.load(Ordering::Acquire)
}

struct RenderState {
    renderer: crate::render::context::Renderer,
    font_pipeline: crate::render::font::FontPipeline,
    /// 下一帧的搜索高亮区间。由 `applySearchHighlights` 写入（按字节打包的 rows/cols），
    /// `render_inner` 消费；只有最新输入有意义（渲染循环约 60fps 且每次按键都重设）。
    /// 存为已解析结构便于按切片传入，由 `clearSearchHighlights` 清除。
    ///
    /// 按会话键控，见 [`SessionScoped`]。
    search_highlights: SessionScoped<crate::render::cell_builder::SearchHighlight>,
    /// 上次渲染的帧（单元 + 光标 + 尺寸 + 会话）。`render()` 只在有新输出时绘制，故空闲
    /// 终端复用此缓存帧而非逐帧重新合成。会话标识避免切会话后把旧会话网格画到新会话。
    last_frame: Option<(
        std::sync::Arc<Vec<crate::terminal::ghostty_terminal::CellData>>,
        crate::terminal::ghostty_terminal::CursorInfo,
        u32,
        u32,
        u64,
    )>,
    /// 上次绘制时的视口 Y 像素偏移——供空闲重绘门控检测逐像素滚动余数变化并强制重绘
    /// （该偏移移动像素但不改单元内容）。
    last_scroll_px: f32,
    /// 当前生效的调色板：当前主题的。
    /// 渲染态自身的颜色——光标色——取自它；单元颜色由 VT 线程按同一调色板解析，
    /// 故两处不会分叉。由 `setTheme` 写入。
    palette: crate::terminal::theme::Palette,
    /// 预分配的脏行掩码，跨帧复用以避免逐帧 `Vec<bool>` 分配（约 100-300 字节 × 120fps）。
    dirty_mask: Vec<bool>,
    /// Kitty 叠加层缓存（按会话键控）：放置帧、实例、图集布局与失效协议。
    /// VT 线程经生成戳推送变更通知，渲染线程仅在放置键变化时查询放置，平时复用实例。
    kitty: crate::android::ffi::render::kitty_cache::KittyOverlayCache,
    /// 内容脏标志：由改动延迟渲染输入的 JNI 入口
    /// （`setSearchHighlights`/`clearSearchHighlights`、`setFontSizeInPlace`）置位，
    /// 渲染线程在 `render_inner` 中用一次 `getAndSet(false)` 交换消费。与每会话的
    /// `new_output` 标志（PTY 摄入）独立：高亮/字号变化必须重绘但绝不复位视口。
    ///
    /// 它**同时**是 Kotlin 渲染循环的唤醒信号与空闲门控的通过条件之一——绝不可作为
    /// 外层短路（空闲重绘决策在门控内部做出）。
    dirty: AtomicBool,
    /// 主题变更等需要整屏重绘的标志。置位后下一帧所有行标脏，
    /// 避免仅 cursor/highlight 行重绘导致旧底色残留在其余行。
    full_repaint: bool,
    /// 滚动命令在途：滚动已发给 VT 线程，屏幕内容尚未反映它。
    ///
    /// 空闲重绘 MUST NOT 在此期间发生——它只能用缓存帧（旧视口）配新余量重绘，
    /// 画出的内容比实际视口少滚了整行数（滑动慢一拍），且那是一次多余的全量提交。
    /// 滚动后的帧到达即解除（见 [`render_inner`] 的新帧路径）。
    scroll_frame_pending: bool,
    /// 在途滚动命令的序号与其置位时刻；`None` 即不在途。
    ///
    /// 与 [`Self::scroll_frame_pending`] 必须同步更新：它是给该门控兜底用的，
    /// 时刻缺失则无从判断是否已经等太久。
    scroll_pending_since: Option<(u64, std::time::Instant)>,
}

/// 滚动命令下发后，允许它反映到帧上的最长等待时长。
///
/// 拦帧的前提是「VT 处理了该命令就会推出带该序号的帧」。这个前提一旦在某种
/// 时序下不成立（命令入队与帧推送交错），门控就没有第二个解除时机——画面从
/// 「滑动偶尔晃动」变成「永久冻结」，比它要修的那个问题严重得多。超时把最坏
/// 情况降回「晃一下」，代价可控。
const SCROLL_PENDING_TIMEOUT_MS: u128 = 200;

/// 在途滚动命令是否已等待过久（纯函数，供单测钉住阈值）。
///
/// 解除时机只在两条帧路径上：新帧反映命令，或超时。故超时判据本身必须能脱离
/// 时钟被断言——它决定「永久冻结」与「晃一下」的分界。
fn scroll_pending_expired(elapsed_ms: u128) -> bool {
    elapsed_ms > SCROLL_PENDING_TIMEOUT_MS
}

impl RenderState {
    /// 记下一次滚动命令已送达：此后拦帧，直到 VT 把它反映出来。
    ///
    /// 序号相同则保留原有时刻：同一次命令的重复送达不该让等待期重新计时，
    /// 否则连续滚动时门控永远等不到超时，兜底也就形同虚设。
    fn begin_scroll_pending(&mut self, request_id: u64) {
        if self
            .scroll_pending_since
            .is_none_or(|(id, _)| id != request_id)
        {
            self.scroll_pending_since = Some((request_id, std::time::Instant::now()));
        }
        self.scroll_frame_pending = true;
    }

    /// 字形实例缓存失效并请求重绘：字体源（主字面、字号、光栅缩放、CJK 回退顺序）
    /// 或主题色变更后，旧实例携带的 UV 与行高已过期，混用会导致字形错乱。
    ///
    /// 六处字体与主题入口 MUST 共用本方法，MUST NOT 各自复制这两步——复制会使某入口
    /// 遗漏其中一步，而遗漏处不会产生任何日志。
    fn invalidate_glyph_instances(&mut self) {
        self.renderer.cell_cache = None;
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// 已送达的滚动命令是否仍在途（帧里还没见到它），超时即自动解除。
    ///
    /// 超时一并按「不在途」处理并解除门控：任何原因让 VT 不再推出带该序号的
    /// 帧时，画面 MUST NOT 永久冻结——宁可晃一帧，不可冻住。
    ///
    /// 两条帧路径 MUST 都走本方法而不是直接读 [`Self::scroll_frame_pending`]：
    /// 「VT 不再推出帧」恰恰意味着新帧路径不会被调用，只剩空闲路径在跑，
    /// 读字段的空闲路径看不到超时，门控就再没有解除时机。
    fn scroll_pending(&mut self) -> bool {
        if self.scroll_frame_pending
            && self
                .scroll_pending_since
                .is_none_or(|(_, since)| !scroll_pending_expired(since.elapsed().as_millis()))
        {
            return true;
        }
        self.scroll_frame_pending = false;
        self.scroll_pending_since = None;
        false
    }
}

/// 渲染状态创建前到达的配置：与渲染状态分离保存，创建时回放。
///
/// 主题、字号、光栅缩放、locale、逐像素滚动偏移与 surface 失效注入都只是
/// 「一个待用值」：为存它而提前创建渲染器与字体管线，等于让一次设置下发
/// 付出 GPU 初始化的代价（失败时还会 panic），而宿主在会话启动期下发设置
/// 时渲染状态本就可能尚不存在。故配置先落此处，[`render_state_mut`]
/// 首次创建渲染状态时按固定顺序回放（locale → 光栅缩放 → 字号 → 主题 →
/// 滚动偏移 → 注入开关）；同项多次下发只保留最新值。渲染状态一旦存在，
/// 配置直接应用，本表保持为空。
///
/// 锁序：`RENDER_STATE` → 本表。创建路径持渲染状态锁回放，配置入口持
/// 渲染状态锁判定「尚不存在」并在此登记，二者同序，不会环形等待；判定与
/// 登记之间若放开渲染状态锁，创建路径可能在登记前完成回放，配置就此丢失。
#[derive(Default)]
struct PendingRenderConfig {
    palette: Option<crate::terminal::theme::Palette>,
    font_size: Option<f32>,
    raster_scale: Option<f32>,
    system_locale: Option<String>,
    viewport_scroll_px: Option<f32>,
    surface_loss_injected: Option<bool>,
    font_family: Option<String>,
    font_file_path: Option<String>,
}

static PENDING_RENDER_CONFIG: Mutex<PendingRenderConfig> = Mutex::new(PendingRenderConfig {
    palette: None,
    font_size: None,
    raster_scale: None,
    system_locale: None,
    viewport_scroll_px: None,
    surface_loss_injected: None,
    font_family: None,
    font_file_path: None,
});

impl PendingRenderConfig {
    /// 取走全部待回放配置（回放后本表为空）。
    fn take(&mut self) -> Self {
        std::mem::take(self)
    }

    /// 字号校验要用的光栅缩放：待回放值优先，否则管线默认值 1.0。
    fn raster_scale_or_default(&self) -> f32 {
        self.raster_scale.unwrap_or(1.0)
    }

    /// 把待回放配置应用到刚创建的渲染状态。
    ///
    /// 顺序即依赖顺序：locale 决定回退族，光栅缩放决定字号的光栅尺寸，
    /// 故两者先于字号；主题与滚动偏移互不依赖。字号与 locale 与现值相同
    /// 时跳过——管线创建时已按进程级 locale 与默认字号光栅化 ASCII，
    /// 无谓重做只会多一次图集重建。
    fn apply_to(self, render_state: &mut RenderState) {
        if let Some(system_locale) = self.system_locale
            && render_state.font_pipeline.system_locale() != system_locale
        {
            render_state.font_pipeline.set_system_locale(&system_locale);
        }
        if let Some(raster_scale) = self.raster_scale {
            render_state.font_pipeline.set_raster_scale(raster_scale);
        }
        if let Some(font_size) = self.font_size
            && (render_state.font_pipeline.font_size - font_size).abs() >= f32::EPSILON
        {
            render_state.font_pipeline.set_font_size_in_place(font_size);
        }
        if let Some(palette) = self.palette {
            render_state
                .renderer
                .set_background_color(palette.background);
            render_state.palette = palette;
            render_state.full_repaint = true;
        }
        if let Some(viewport_scroll_px) = self.viewport_scroll_px {
            render_state
                .renderer
                .set_viewport_scroll_px(viewport_scroll_px);
        }
        // 字体文件先装入再选族：族可能只存在于该文件内。
        if let Some(font_file_path) = self.font_file_path {
            match render_state
                .font_pipeline
                .load_font_file(std::path::Path::new(&font_file_path))
            {
                Some(family) => {
                    // 额外字体路径登记只存在于 Android 字体库（host 测试无此表）。
                    #[cfg(target_os = "android")]
                    crate::render::font::font_db::add_extra_font_path(std::path::PathBuf::from(
                        &font_file_path,
                    ));
                    let _ = &font_file_path;
                    if self.font_family.is_none() {
                        render_state.font_pipeline.set_font_family(&family, &[]);
                    }
                }
                None => log::warn!("pending loadFontFile: no family name in {font_file_path}"),
            }
        }
        if let Some(font_family) = self.font_family {
            let resident = render_state.font_pipeline.family_resident(&font_family);
            let files = if resident {
                Vec::new()
            } else {
                crate::render::font::font_db::family_files(&font_family).unwrap_or_default()
            };
            if !render_state
                .font_pipeline
                .set_font_family(&font_family, &files)
            {
                log::warn!("pending setFontFamily: {font_family} 未找到");
            }
        }
        if let Some(surface_loss_injected) = self.surface_loss_injected {
            render_state
                .renderer
                .set_surface_loss_injected_for_test(surface_loss_injected);
        }
    }
}

/// 配置入口的统一落点：渲染状态已存在则当场应用，尚不存在则登记待回放。
///
/// 判定与登记在同一次渲染状态锁内完成（锁序见 [`PendingRenderConfig`]）：
/// 登记后创建路径必然在回放时看到它，应用后也不会再有同一份配置被回放。
fn apply_or_defer_render_config(
    apply: impl FnOnce(&mut RenderState),
    defer: impl FnOnce(&mut PendingRenderConfig),
) {
    let mut state = render_state_if_present();
    match state.as_mut() {
        Some(render_state) => apply(render_state),
        None => defer(&mut PENDING_RENDER_CONFIG.lock()),
    }
}

/// 按会话键控的一段渲染态数据。
///
/// 渲染态是进程级唯一的，而产生它的查询是**每会话**的：切会话时宿主重建搜索状态而
/// 不再发一次清除，于是新会话首帧会带着上一会话的命中框合成。键控让「这份数据属于
/// 谁」与数据本身同生共死——拆成并行字段时，任一入口漏清都会画到错误的会话上。
///
/// `drawn` 与 `current` 成对：脏带渲染靠二者判脏哪些行，故 `enter_session` **只**清
/// `current`——`drawn` 里那批正留在累加器像素里的旧内容必须再进一次脏掩码才会被重画掉
/// （判据与理由见 `enter_session`）。谁把两者一起清，谁就重新引入「关搜索后反色块
/// 不消失」：那些行不再进掩码，旧高亮就永久留在屏幕上。
struct SessionScoped<T> {
    session: u64,
    current: Vec<T>,
    drawn: Vec<T>,
}

impl<T> SessionScoped<T> {
    fn new() -> Self {
        Self {
            session: 0,
            current: Vec::new(),
            drawn: Vec::new(),
        }
    }

    /// 丢弃不属于本会话的内容。每帧在渲染前调用一次，两条帧路径共用同一份结论。
    ///
    /// `drawn` 故意**不**清：脏带渲染靠 `current ∪ drawn` 决定标脏哪些行，而被丢弃的
    /// 那批高亮正是此刻还留在累加器像素里的行，必须再进一次脏掩码才会被重画掉。
    /// 连它一起清，切会话与 `clearSearchHighlights` 后这些行不在掩码里，旧高亮就
    /// 一直留在屏幕上（实测：关闭搜索后反色块不消失，随后只有光标行在重绘）。
    /// 渲染成功后 `drawn` 被赋成 `current`（此刻已空），故这份残留只活一帧，自净。
    fn enter_session(&mut self, session: u64) {
        if self.session != session {
            self.session = session;
            self.current.clear();
        }
    }
}

/// 宿主设置原生日志等级（Android 优先级：`2`…`6`，`Int.MAX_VALUE` 表示关闭）。
///
/// 与 Kotlin 侧的 `LogUtil` 共用同一个等级值：两边各自过滤，原生日志与
/// Kotlin 日志才会一致地出现在同一个等级下。
#[unsafe(no_mangle)]
pub extern "system" fn Java_terminal_emulator_bridge_NativeBridge_setLogLevel(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    priority: jint,
) {
    jni_export_guard!(&mut unowned_env, (), |_env| {
        crate::android::set_log_level(priority);
    });
}

/// 宿主按电源状态告知适配器功耗偏好。
///
/// 必须在 GPU 初始化之前调用：适配器只在初始化时选一次，之后改偏好不会换适配器
/// （`wgpu` 的 `request_adapter` 只在初始化路径上被调用一次）。
///
/// 取值：`0` = 不排序（默认）、`1` = 省电（偏好集成显卡）、`2` = 高性能（偏好独显）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_terminal_emulator_bridge_NativeBridge_setPowerPreference(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    preference: jint,
) {
    jni_export_guard!(&mut unowned_env, (), |_env| {
        let preference = crate::render::wgpu_backend::PowerPreference::from_host(preference);
        crate::render::wgpu_backend::set_power_preference(preference);
        log::info!("power preference set to {preference:?}");
    });
}

/// 在无 surface 的情况下预热渲染器与字体库；spawn 后在后台线程调用一次。
///
/// 顺序说明：spawn 前算网格的 `getCellSizePacked` 走的也是 `render_state_mut`，正常启动里
/// 初始化因此已经发生，此处通常是**幂等兜底**——度量查询赶上 GPU 暂不可用而返回 0 时，
/// 这里再试一次。它真正保住的语义是「GPU 初始化失败不致命」：字体库无任何可用面时
/// `font_db::fatal` 是 `process::abort`（进程级终止，见下），而 GPU 失败只记账，
/// 致命判定留给渲染路径（那段 attach→首帧本就要等初始化，软件 GL 上约 3s）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_terminal_emulator_bridge_NativeBridge_prefetchRenderState(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
) {
    jni_export_guard!(&mut unowned_env, (), |_env| {
        // GPU 初始化是预热，失败可重试：不可用时只记账，不致命。
        // 渲染路径的 fatal 判定不变（见 render_state_mut），故真无 GPU 的设备仍在
        // 首帧得到明确的 GPU initialization failed，而不会被一次瞬时失败提前 abort。
        match crate::render::context::try_global_gpu() {
            Ok(_) => {
                // 但**字体**部分不享有该豁免：render_state_mut 里的
                // font_db::fatal 是 process::abort —— 进程级终止，jni_export_guard
                // 与 Kotlin 的 try/catch 都接不住（真机 SIGABRT 即由此而来，见
                // DESIGN 字体节「输出日志并崩溃退出，不做复杂处理」）。
                drop(render_state_mut());
                log::info!("render state prefetched");
            }
            Err(initialization_error) => {
                // 设备已判死时这次预热注定失败，且随后必有宿主发起的重建：如实归因，
                // 不把它当成「GPU 初始化失败」再记一条 error（真机上每次丢失后必现）。
                if crate::render::context::device_lost() {
                    log::debug!(
                        "render state prefetch skipped (device lost): {initialization_error}"
                    );
                } else {
                    log::error!("render state prefetch skipped: {initialization_error}");
                }
            }
        }
    });
}

/// 确保渲染状态存在，首次使用时创建渲染器与字体管线。GPU 初始化失败时 panic
/// （致命——按项目策略不做优雅降级：无法渲染的终端是坏的，不应跚行运转）。
fn render_state_mut() -> parking_lot::MutexGuard<'static, Option<RenderState>> {
    let mut guard = RENDER_STATE.lock();
    if guard.is_none() {
        let mut renderer = crate::render::context::Renderer::new_with_no_surface();
        renderer.set_render_paused(render_paused_flag());
        let font_pipeline = crate::render::font::FontPipeline::new(
            ATLAS_SIZE as i32,
            ATLAS_SIZE as i32,
            DEFAULT_FONT_CELL_SIZE,
        );
        let mut render_state = RenderState {
            renderer,
            font_pipeline,
            search_highlights: SessionScoped::new(),
            last_frame: None,
            last_scroll_px: 0.0,
            palette: crate::terminal::theme::default_dark().palette.clone(),
            dirty_mask: Vec::new(),
            kitty: crate::android::ffi::render::kitty_cache::KittyOverlayCache::new(),
            dirty: AtomicBool::new(false),
            full_repaint: false,
            scroll_frame_pending: false,
            scroll_pending_since: None,
        };
        // 创建前到达的配置在此回放（持渲染状态锁，锁序见 PendingRenderConfig）：
        // 配置入口要么在此之前登记、被本次回放取走，要么在此之后直接应用。
        PENDING_RENDER_CONFIG
            .lock()
            .take()
            .apply_to(&mut render_state);
        *guard = Some(render_state);
        log::info!("render state initialized (renderer + font pipeline)");
    }
    guard
}

/// 只在渲染状态已存在时读取：不创建渲染器，也不触发 GPU 初始化。
///
/// 纯查询一律走这里（或 [`render_state_if_present`]）：查询不得为了回答
/// 一个问题付出 GPU 初始化的代价，更不得在 GPU 不可用时把查询变成 panic。
/// 锁的持有期只覆盖「读渲染状态」这一段：调用方拿到值后再去调 JNI，而 JNI
/// 可能回调宿主，回调回头取同一把锁即死锁——故取值与交还 JNI 必须分成两段。
///
/// 供不拥有渲染生命周期的查询（字体信息、渲染控制等）使用，避免在 GPU
/// 尚未/无法初始化时因一次普通查询 panic，也不因查询而提前付出初始化代价。
fn with_render_state_if_present<T>(read: impl FnOnce(&RenderState) -> T) -> Option<T> {
    let state = RENDER_STATE.lock();
    let value = read(state.as_ref()?);
    drop(state);
    Some(value)
}

/// 只在渲染状态已存在时取可变访问：不触发 GPU 初始化。
fn render_state_if_present() -> parking_lot::MutexGuard<'static, Option<RenderState>> {
    RENDER_STATE.lock()
}

static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

static ACTIVE_SESSION_ID: AtomicU64 = AtomicU64::new(0);

/// 应用是否在前台（mode 2033 可见性判据之一）：由 Kotlin 生命周期钩子
/// （Activity onStart/onStop）经 `setAppForeground` 写入。初值取「可能可见」
/// 的保守口径，与会话可见性初值一致；钩子首次回调后即为确知值。切会话/
/// 获焦置可见前须先看它——后台切换会话（远程控制、通知）不得把会话报成
/// 可见。
static APP_FOREGROUND: AtomicBool = AtomicBool::new(true);

fn next_session_id() -> u64 {
    NEXT_SESSION_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

// ══════════════════════════════════════════════════════════════════════════
// 事件队列
// ══════════════════════════════════════════════════════════════════════════

static EVENT_QUEUE: crate::event::EventQueue = crate::event::EventQueue::new();

/// 桌面通知队列：与事件队列分开。
///
/// 后台期间只有会话推进泵在跑，它必须能取到通知（否则通知要等用户回到应用才
/// 出现），却不得取走退出事件——退出事件的处理与渲染循环耦合，由后台线程消费
/// 会留下无人回收的会话。故通知单列一条队列。
static NOTIFICATION_QUEUE: crate::event::EventQueue = crate::event::EventQueue::new();

/// 宿主在渲染却没应答时的诊断闸门（窗口内累计次数）。
static CLIPBOARD_ANSWER_MISSING_LOG: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::new();

/// 宿主已暂停渲染时的同一诊断闸门：正常退化路径，与上一把分开计数，
/// 否则恢复渲染后的那次输出会把正常退化的次数说成异常。
static CLIPBOARD_ANSWER_MISSING_WHILE_PAUSED_LOG: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::new();

/// 剪贴板应答缺失该记什么级别。
///
/// 宿主暂停渲染（切后台、设置页、Surface 销毁）时不派发应答，超时是必然的正常
/// 退化：记 debug。仍在渲染却没应答，说明宿主漏了这条读请求：记 warn。
fn clipboard_answer_missing_level(rendering_paused: bool) -> log::Level {
    if rendering_paused {
        log::Level::Debug
    } else {
        log::Level::Warn
    }
}

/// 记一条应答缺失诊断：按窗口汇总，行内带上窗口内累计的次数。
///
/// 逐次记会刷屏：宿主暂停渲染时每条读请求都在 2s 后超时，一个窗口内可达数十次。
/// 窗口内的次数不得因限频而丢失——排障时要看出「多久一次、一次多少」。
///
/// 闸门由调用方传入：两种情形各用一把，测试才能在不受其它用例影响的前提下断言
/// 窗口计数。
fn log_clipboard_answer_missing(
    reason: &str,
    rendering_paused: bool,
    missing_log: &crate::slow_log::CountedLogThrottle,
) {
    let level = clipboard_answer_missing_level(rendering_paused);
    if let Some(count) = missing_log.record() {
        let rendering_state = if rendering_paused { "paused" } else { "active" };
        log::log!(
            level,
            "osc52: clipboard answer {reason} while rendering is {rendering_state}, {count} time(s) in the last window"
        );
    }
}

/// 记一条应答缺失诊断：按宿主是否仍在渲染选闸门与级别。
fn report_clipboard_answer_missing(reason: &str) {
    let rendering_paused = render_paused_flag();
    let missing_log = if rendering_paused {
        &CLIPBOARD_ANSWER_MISSING_WHILE_PAUSED_LOG
    } else {
        &CLIPBOARD_ANSWER_MISSING_LOG
    };
    log_clipboard_answer_missing(reason, rendering_paused, missing_log);
}

/// 清掉超期未答复的请求槽位：槽位留着既占「未作答」额度（后续请求全被洪泛
/// 削减），又让本表随远端反复请求无界增长。
///
/// 每清掉一条即记一次应答缺失诊断：宿主不应答是真实异常（仍在渲染时）或正常
/// 退化（已暂停渲染时），分级见 [`clipboard_answer_missing_level`]。
pub(crate) fn expire_stale_requests() {
    let expired = clipboard_requests::CLIPBOARD_REQUESTS.expire_stale(std::time::Instant::now());
    for _ in 0..expired {
        report_clipboard_answer_missing("timed out");
    }
}

/// 单会话未作答 OSC 52 读取上限：远端循环 `\e]52;c;?\a` flood 时，
/// 每个请求都在注册表占槽、spawn 应答线程并推一个不可淘汰的保护事件；
/// 无上限则 1024 槽被读请求填满后连 Exit 一起丢，会话永久泄漏。
/// 超限的请求不占槽，就地显式作答空串（xterm 兼容的空剪贴板响应）。
const MAX_UNANSWERED_CLIPBOARD_READS_PER_SESSION: usize = 8;

/// 每帧允许的洪泛削减回写次数上限。
///
/// 削减分支要同步写 PTY，而写 PTY 在子进程不读 stdin 时每次可等到 50ms。一帧十块
/// 输出就可能带来数千条读请求，全写一遍等于把渲染线程整个交给病态远端。取 16 是
/// 「足够让远端知道终端已拒绝」与「回写条数有界」之间的折中。
///
/// 条数上限之外另有一份**帧级墙钟预算**（见 `render::clipboard::handle_clipboard_reads`）：
/// 两个上限各管一件事——条数封顶「写多少次」，墙钟封顶「这些写占住渲染线程多久」。
/// 只按条数封顶时最坏耗时是 16 × 50ms = 800ms，远超一帧预算。
const MAX_FLOOD_SHED_ANSWERS_PER_FRAME: usize = 16;

/// 单会话当前未作答的读请求数（上段上限的判据）。
pub(crate) fn unanswered_clipboard_reads(session_id: u64) -> usize {
    clipboard_requests::CLIPBOARD_REQUESTS.unanswered(session_id)
}

/// 读请求洪泛削减告警的限频（毫秒）：超限每帧都发生，逐条记会淹没 logcat。
const FLOOD_SHED_WARN_INTERVAL_MS: u64 = 5_000;
static FLOOD_SHED_WARN_THROTTLE: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::with_interval(FLOOD_SHED_WARN_INTERVAL_MS);

/// 帧内分段慢帧诊断的限频闸门（两次输出间隔不小于 500ms，行内带窗口内慢帧数）。
static SLOW_RENDER_INNER_THROTTLE: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::new();
/// 采样段慢帧诊断的限频闸门（与帧内分段各自限频，互不吞掉；行内带窗口内慢帧数）。
static SLOW_RENDER_SAMPLE_THROTTLE: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::new();

/// 读请求洪泛削减的告警：行内带上窗口内累计削减的条数。
///
/// 带计数是排障要的形状：削减是逐请求发生的（每帧至多若干条），窗口内削减了多少
/// 条才是关键，`unanswered` 只是当刻的积压量。返回窗口内累计的条数，让用例能
/// 钉住「计数随那一行交出」。
fn flood_shed_warn_throttled(
    session_id: u64,
    unanswered: usize,
    flood_shed_log: &crate::slow_log::CountedLogThrottle,
) -> Option<u32> {
    let shed_reads = flood_shed_log.record()?;
    log::warn!(
        "osc52: clipboard read flood from session {session_id}, \
         answering empty past {unanswered} unanswered \
         (shed_reads={shed_reads} in window)"
    );
    Some(shed_reads)
}
mod appearance;
mod clipboard_requests;
mod font;
mod input;
mod query;
mod registry;
mod render;
mod session;
mod state;
mod wake;

use render::{ATLAS_SIZE, DEFAULT_FONT_CELL_SIZE};

#[cfg(test)]
mod busy_marker_tests;
#[cfg(test)]
mod cell_size_packing_tests;
#[cfg(test)]
mod clipboard_answer_tests;
#[cfg(test)]
mod clipboard_read_flood_tests;
#[cfg(test)]
mod cursor_anchor_tests;
#[cfg(test)]
mod font_info_packing_tests;
#[cfg(test)]
mod font_size_cap_tests;
#[cfg(test)]
mod grid_size_query_tests;
#[cfg(test)]
mod idle_repaint_gate_tests;
#[cfg(test)]
mod jni_contract_tests;
#[cfg(test)]
mod notification_poll_tests;
#[cfg(test)]
mod panic_payload_tests;
#[cfg(test)]
mod query_channel_tests;
#[cfg(test)]
mod render_frame_lock_tests;
#[cfg(test)]
mod render_sample_bits_tests;
#[cfg(test)]
mod render_wake_tests;
#[cfg(test)]
mod scroll_bookkeeping_tests;
#[cfg(test)]
mod scroll_frame_staleness_tests;
#[cfg(test)]
mod search_highlight_repaint_tests;
#[cfg(test)]
mod search_highlight_tests;
#[cfg(test)]
mod selection_tests;
#[cfg(test)]
mod session_entry_flag_tests;
#[cfg(test)]
mod session_registry_tests;
#[cfg(test)]
mod session_scoped_tests;
#[cfg(test)]
mod theme_apply_tests;

#[cfg(test)]
mod pending_render_config_tests {
    use super::PendingRenderConfig;

    /// 同项多次下发只保留最新值，取走后本表为空：回放不得把旧值
    /// （如启动期先下发的默认字号）盖到新值上，也不得重复回放。
    #[test]
    fn pending_config_keeps_latest_value_and_drains_on_take() {
        let mut pending = PendingRenderConfig {
            font_size: Some(14.0),
            raster_scale: Some(2.0),
            viewport_scroll_px: Some(3.5),
            ..Default::default()
        };
        pending.font_size = Some(18.0);
        assert_eq!(pending.font_size, Some(18.0));
        assert_eq!(pending.raster_scale_or_default(), 2.0);

        let taken = pending.take();
        assert_eq!(taken.font_size, Some(18.0));
        assert_eq!(taken.raster_scale, Some(2.0));
        assert_eq!(taken.viewport_scroll_px, Some(3.5));
        assert!(pending.font_size.is_none());
        assert!(pending.raster_scale.is_none());
        assert_eq!(pending.raster_scale_or_default(), 1.0);
    }
}
