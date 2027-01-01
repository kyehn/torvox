use super::super::query::session_query_channel;
use super::super::registry::{frame_handles, session_handle, with_entry};
use super::super::{
    EnvUnowned, GhosttyTerminal, JClass, Ordering, RenderState, SLOW_RENDER_INNER_THROTTLE,
    ThrowRuntimeExAndFailure, jint, jlong, pack_rendered_cursor, render_paused_flag,
    render_state_mut,
};
use super::kitty_cache::{KittyFrameInput, KittyPlacementKeys, KittySyncPlan};
use crate::terminal::ghostty_terminal::KittyPlacementFrame;
// 仅 Android 构建使用的 JNI 布尔类型与常量：放在 cfg 门闸内，否则宿主构建
// （cargo test 跑在 Linux 上）会把它们判成未使用的导入。
#[cfg(target_os = "android")]
use super::super::{JNI_FALSE, JNI_TRUE, jboolean};
use super::overlay::{
    build_cursor, frame_reflects_scroll, log_frame_failure, mark_dirty_rows,
    request_session_repaint, should_repaint_idle,
};
use super::session_ops::ATLAS_SIZE;

/// 未知会话告警的限频闸门（带计数：行内给出窗口内命中的帧数）。
///
/// 该告警在渲染循环里逐帧判定：会话被销毁后宿主若仍在渲染它，每一帧都会命中。
/// 逐帧记一行会把 logcat 刷成洪水，而窗口内命中了几帧才是排障要的形状。
static UNKNOWN_SESSION_THROTTLE: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::new();

/// 设备丢失后跳过渲染的告警限频闸门（带计数：行内给出丢失后跳过的调用数）。
static DEVICE_LOST_RENDER_THROTTLE: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::new();

// ── 帧准备与呈现 ────────────────────────────────────────────────────
/// 为活跃会话渲染一帧。返回：1 = 有输出且已呈现帧；0 = 会话无待处理单元数据（空闲）；
/// -1 = 出错（surface 缺失、GPU 失败、会话未知）。
///
/// 由 Kotlin 的渲染循环（单一线程）调用。`width`/`height` 仅供参考（真实尺寸由已挂载
/// 的 surface 配置决定），保留它们以便将来的 resize 路径可在此重配置交换链。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_render<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class: JClass<'local>,
    session_id: jlong,
    _width: jint,
    _height: jint,
) -> jint {
    jni_export_guard!(&mut unowned_env, -1, |_env| render_inner(session_id as u64))
}

/// JNI：请求指定会话按当前状态重推一帧。返回是否真的发出了请求。
///
/// 渲染路径自身也会索要重推（缓存帧会话与当前会话不一致时，见 [`prepare_render`]），
/// 但那条请求以「缓存帧归属」为前提：缓存帧恰好属于当前会话时（帧已取走、尚未呈现）
/// 不会再索要。宿主在「新会话首帧迟迟未产出」时经本入口补一次索要：内容去重在
/// VT 侧随之失效，故终端毫无变化也会推出该帧。
///
/// 会话已从注册表消失时返回 false（静默跳过，不抛异常）——宿主据此只记日志。
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_requestRepaint<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class: JClass<'local>,
    session_id: jlong,
) -> jboolean {
    jni_export_guard!(&mut unowned_env, JNI_FALSE, |_env| {
        if request_session_repaint(session_id as u64) {
            JNI_TRUE
        } else {
            JNI_FALSE
        }
    })
}

/// 一帧的单元数据：有新输出时携带自有单元与光标，空闲时只表示可绘制。
pub(super) enum FrameData {
    New(NewFrame),
    Idle,
}

/// 新帧的全部数据：单元、光标、网格尺寸与滚动在途状态。
///
/// 成组传递：取帧与出图按同一组数据走，拆成散参数传一遍只会让两处签名各写
/// 一份字段清单，改一处漏一处。
pub(super) struct NewFrame {
    cells: std::sync::Arc<Vec<crate::terminal::ghostty_terminal::CellData>>,
    cursor_info: crate::terminal::ghostty_terminal::CursorInfo,
    rows: u32,
    cols: u32,
    /// 宿主已送达的最后一个滚动请求序号（0 = 从未下发过滚动命令）。
    latest_scroll_request_id: u64,
}

/// 渲染状态锁：持锁、给出渲染状态引用、记下取锁时刻。
///
/// 取锁时刻一并记下——它是慢帧诊断的分界点（锁内耗时与锁外耗时分开计），
/// 三条帧路径都经此取锁，各写一遍时漏记一处即让慢帧归因失真。
struct RenderStateLock {
    state: parking_lot::MutexGuard<'static, Option<RenderState>>,
    lock_done: std::time::Instant,
}

impl RenderStateLock {
    /// 渲染状态的可变引用；渲染状态缺失即报错退出。
    fn get(&mut self) -> Result<&mut RenderState, jint> {
        let Some(render_state) = self.state.as_mut() else {
            log::error!("render: render state missing");
            return Err(-1);
        };
        Ok(render_state)
    }
}

/// 取渲染状态锁并记下取锁时刻。
fn lock_render_state() -> RenderStateLock {
    let state = render_state_mut();
    let lock_done = std::time::Instant::now();
    RenderStateLock { state, lock_done }
}

/// 绘制渲染状态里的缓存帧。
///
/// 单元数据、行列数与光标都取自渲染状态的帧缓存：新帧路径先把本帧存入缓存
/// 再绘制，空闲路径直接画缓存。绘制参数序列只此一处——两处各写一遍时，
/// 新增一个绘制参数漏改一处即表现为「某一帧少画一层」。
fn draw_cached_frame(
    render_state: &mut RenderState,
    cursor: crate::render::CellCursor,
) -> Result<(), crate::render::GpuError> {
    // 帧缓存与绘制输入同处一个结构，须按字段拆开借用：缓存取不可变，
    // 渲染器与字体管道取可变。
    let RenderState {
        renderer,
        font_pipeline,
        search_highlights,
        dirty_mask,
        kitty,
        last_frame,
        ..
    } = render_state;
    let Some((cells, _, rows, cols, _)) = last_frame.as_ref() else {
        return Ok(());
    };
    renderer.render_cell_data(
        cells,
        *rows,
        *cols,
        cursor,
        font_pipeline,
        &search_highlights.current,
        Some(&dirty_mask[..]),
        kitty.instances(),
        kitty.overlay_dirty(),
    )
}

/// 绘制缓存帧并推进「已呈现」记账；失败时归还脏标志供重试。
///
/// 两条帧路径共用：成功后推进 Kitty 已呈现状态、搜索高亮基线与滚动像素基线；
/// 失败时记日志并置脏、要求整帧重绘——失败帧可能只画了一半，重试必须整幅覆盖。
/// 空闲路径是字体/主题等「只置 dirty、无新帧」改动的唯一送达通道：失败后不归还
/// 该标志，改动就再没有任何触发点。
///
/// 返回 1 = 已呈现，-1 = 呈现失败。
fn present_cached_frame(render_state: &mut RenderState, cursor: crate::render::CellCursor) -> jint {
    match draw_cached_frame(render_state, cursor) {
        Ok(()) => {
            render_state.kitty.mark_presented();
            // clone_from 复用 drawn 的既有容量：逐帧 clone 会为同一份高亮
            // 反复分配；未变化时连拷贝都跳过（空闲重绘的常态）。
            if render_state.search_highlights.drawn != render_state.search_highlights.current {
                render_state
                    .search_highlights
                    .drawn
                    .clone_from(&render_state.search_highlights.current);
            }
            render_state.last_scroll_px = render_state.renderer.viewport_scroll_px;
            1
        }
        Err(error) => {
            log_frame_failure(&error);
            render_state.dirty.store(true, Ordering::Release);
            render_state.full_repaint = true;
            -1
        }
    }
}

/// 建立单元管线与图集纹理（一次性）。
///
/// 返回 false 表示 surface 尺寸尚未就绪（此时不建管线，等尺寸可用后再来）。
///
/// 管线的建立要编译着色器并分配 2048×2048 图集纹理：软件 Vulkan 上实测数十毫秒
/// （真机 Mali 上同样以毫秒计）。这笔开销是**一次性**的，与帧内容无关。放在渲染
/// 循环里做，首帧就得背着它，被慢帧诊断记成一次「渲染回归」——真机与模拟器每次
/// 启动都会多出一条 `SLOW_FRAME`，而根因（管线建立）根本不在渲染路径上。
///
/// 故改由挂载路径（[`attach_window_inner`]，不在 UI 线程）主动调用一次：首帧只做
/// 真正的绘制，慢帧诊断恢复成它本来的用途——抓稳态下的渲染回归。
pub(super) fn ensure_cell_pipeline(render_state: &mut RenderState) -> bool {
    if render_state.renderer.cell_pipeline.is_some() {
        return true;
    }
    let (surface_width, surface_height) = render_state
        .renderer
        .surface_config
        .as_ref()
        .map_or((0, 0), |config| (config.width, config.height));
    if surface_width == 0 || surface_height == 0 {
        return false;
    }
    render_state.renderer.initialize_pipeline_and_bind_group(
        ATLAS_SIZE,
        ATLAS_SIZE,
        surface_width,
        surface_height,
    );
    // initialize_pipeline_and_bind_group 重建了**空的**图集纹理，而 CPU 侧的
    // 字形缓存仍全部命中 → 没有任何字形会被重新 blit，终端只剩背景、无文字，
    // 且不会自愈（重建路径只在 surface 格式变化时触发）。故标脏重传——只传缓存
    // 字形的矩形（整幅图集是 16MB，而实际用到的是几十 KB）。
    render_state
        .font_pipeline
        .reset_dirty_rect_to_cached_glyphs();
    render_state.renderer.cell_cache = None;
    render_state.renderer.frame_invalidated = true;
    true
}

/// 是否需要按当前会话索要一次重推（纯函数，表驱动单测）。
///
/// 缓存帧属于别的会话才索要：空闲路径会拒绘它（防止把旧会话网格画到新会话），
/// 不索要则新会话永远不推帧，屏幕停在旧会话内容上直到碰巧有输出（实测切换后
/// 25s 未变）。`frame_consumable` 为假（无 surface 或渲染暂停）时帧通道无人消费，
/// 索要只会堆积 Repaint 命令——VT 线程每条命令推一帧并经 `frame_wake` 唤醒渲染
/// 线程，渲染线程随即再索要，形成自我唤醒风暴（真机实测 10k+ fps、CPU 打满，
/// 模拟器上拖垮 system_server）。surface 重挂或恢复渲染后的下一帧缓存会话仍
/// 不一致，届时自然重新索要，不会漏帧。
pub(crate) fn should_request_repaint(
    cached_frame_session: Option<u64>,
    session_id: u64,
    frame_consumable: bool,
) -> bool {
    cached_frame_session.is_some_and(|cached_session| cached_session != session_id)
        && frame_consumable
}

/// 阶段 0 + 阶段 1：切会话后索要一帧，并完成渲染前准备（单次持有 `RENDER_STATE` 锁）。
///
/// 返回 false 表示本帧不渲染（无渲染态、无 surface 或管线尺寸未知）。
pub(super) fn prepare_render(session_id: u64) -> bool {
    // 累加器里是上一个会话的像素，而 `last_frame` 缓存也属于它：阶段 3 的空闲路径
    // 会因会话不一致而拒绘（防止把旧会话网格画到新会话），目标会话若无新输出就
    // 永远不推帧——屏幕一直停在旧会话内容上，直到碰巧有输入（实测切换后 25s 未变）。
    // 故此处按当前会话索要一次重推：内容去重在 VT 线程上被失效，下一帧即为
    // `FrameData::New`，阶段 3 对会话变化的 `_ => fill(true)` 分支整幅重画。
    // 重推仅在帧可被消费时索要（见 [`should_request_repaint`]）：无 surface 或
    // 渲染暂停时帧通道不消费，逐帧索要即自我唤醒风暴。
    //
    // 稳态（无需索要）只取一次渲染状态锁并在锁内完成全部准备：此前先读一次、
    // 放锁、再取一次做准备，每帧多一次与 UI 线程争抢的锁往返。只有真要索要
    // 时才放锁——索要走注册表与会话锁，不得持渲染状态锁嵌套（全局锁序）。
    let mut state = render_state_mut();
    let Some(render_state) = state.as_mut() else {
        return false;
    };
    let cached_frame_session = render_state
        .last_frame
        .as_ref()
        .map(|(_, _, _, _, cached_session)| *cached_session);
    let frame_consumable =
        render_state.renderer.surface.is_some() && !render_state.renderer.render_paused;
    if should_request_repaint(cached_frame_session, session_id, frame_consumable) {
        drop(state);
        request_session_repaint(session_id);
        let mut state = render_state_mut();
        return state
            .as_mut()
            .is_some_and(|render_state| prepare_render_locked(render_state, session_id));
    }
    prepare_render_locked(render_state, session_id)
}

/// 渲染前准备的锁内部分：surface 检查、搜索高亮会话键控、管线建立与图集上传。
fn prepare_render_locked(render_state: &mut RenderState, session_id: u64) -> bool {
    // 任何渲染工作之前必须已挂载 surface。
    if render_state.renderer.surface.is_none() {
        return false;
    }
    // 切会话时按会话键丢弃上一会话的搜索高亮（见 `SessionScoped`）：两条帧路径
    // 共用同一份结论。
    render_state.search_highlights.enter_session(session_id);
    // 惰性一次性创建管线（挂载路径已提前建好时此处无事可做）。
    if !ensure_cell_pipeline(render_state) {
        return false;
    }
    // 上传字形图集的脏区（即便在空闲帧：新光栅化的字形必须在下次绘制前抵达 GPU 纹理）。
    let dirty_rects = render_state.font_pipeline.take_dirty_rects();
    if !dirty_rects.is_empty() {
        let (atlas_width, atlas_height) = render_state.font_pipeline.atlas_dimensions();
        render_state.renderer.upload_atlas_rects(
            render_state.font_pipeline.atlas_bitmap(),
            atlas_width,
            atlas_height,
            &dirty_rects,
        );
    }
    true
}

/// 滚动记账基线（纯函数）：宿主下一次滚动目标换算增量时用的「当前位置」。
///
/// 真值口径 = 回滚长度 - 视口顶行 =「离实时视图多少行」。浏览期间新输出把活动区
/// 底边推远，宿主手里的旧偏移会漂移——回到底边时按旧值算出的目标停在底边之上
/// （新输出落在视口外，终端看上去「死了」）。宿主按同一口径重基偏移，两端必须
/// 同口径，故此处把基线校准到真值。
///
/// 只在帧已反映最新滚动请求时校准：滚动在途时该帧仍是旧视口，据此回写会把刚
/// 下发的目标退回旧值（等于撤销这次滚动），此时保持已下发的目标。
pub(crate) fn scroll_bookkeeping_offset(
    frame_request_id: u64,
    latest_request_id: u64,
    scrollback_length: u32,
    viewport_row: u32,
    current_offset: i64,
) -> i64 {
    if !frame_reflects_scroll(frame_request_id, latest_request_id) {
        return current_offset;
    }
    i64::from(scrollback_length) - i64::from(viewport_row)
}

/// 阶段 2：收集单元数据（仅持会话锁）。
///
/// 有新数据时从通道接收自有的 `CellData`（零拷贝移动）；空闲时只记录事实——
/// 阶段 3 将直接引用 `last_frame`，省去此处原有的整帧克隆（CellData 60B×行列数）。
/// 暂停期不消费通道：receive 是破坏性取数，暂停帧取走后永不呈现
///（`render_frame` 直接丢弃），恢复后 VT 去重也不再重推——“IME 弹出
/// 时输入不可见”的主因。帧留在通道里，恢复后第一帧即最新。
///
/// `Err(退出码)` 表示本帧不渲染：暂停中记 0，会话不存在记 -1。调用前提是
/// `prepare_render` 本帧已返回 true（surface 已确认存在）。
pub(super) fn collect_frame_data(session_id: u64) -> Result<FrameData, jint> {
    // 无 ANativeWindow 时同样不得消费通道：receive 是破坏性取数，而 VT 的去重基线
    // 在**入队**时就推进（见 push_cell_data），故被本函数取走又丢弃的帧不会被补发——
    // 换 Surface 的空档期（releaseGpuSurface → attachSurface）产出的输出会一直缺失，
    // 直到终端内容再次变化才重绘。与 paused 同一条判据，故同处提前返回。
    //
    // 暂停判定读原子镜像，不再为它取渲染状态锁：镜像由 setRenderPaused
    // 先于渲染器字段写入（见 control.rs），读到的只会更新不会更旧。
    // surface 存在性已由 prepare_render 在本帧内确认（它返回 true 的前提）；
    // 此后 surface 被拆走的竞态由阶段 3 的 surface 缺失分支兜底存帧，
    // 不会丢帧。故此处不再重复取锁核对这两项。
    if render_paused_flag() {
        return Err(0);
    }
    // 注册表读锁只覆盖取得共享件：等待会话锁的期间不得持有注册表锁。
    collect_frame(session_id)
}

/// 取帧：取得共享件后只持会话锁，注册表锁已释放。
///
/// 会话锁可被 PTY 收割与 VT 解析按住数十毫秒，而注册表写锁（销毁/切换/新建
/// 会话）被读锁挡住：等锁期间持着注册表锁，整台终端的会话操作会被一起堵住。
fn collect_frame(session_id: u64) -> Result<FrameData, jint> {
    let Some(handles) = frame_handles(session_id) else {
        if let Some(unknown_session_frames) = UNKNOWN_SESSION_THROTTLE.record() {
            log::warn!(
                "render: unknown session {session_id} \
                 (unknown_session_frames={unknown_session_frames})"
            );
        }
        return Err(-1);
    };
    let session = handles.session.lock();
    // 关键：**不要**在此调用 `session.terminal().scrollback_length()`——
    // 它是发往 VT 线程的同步 RPC，VT 线程繁忙时会把渲染线程阻塞最多 500ms。
    // 回滚长度搭载在经单元帧邮箱传递的 `CursorInfo` 上
    // （见 `push_cell_data` → `CursorInfo.scrollback_length`）。
    // 网格行列同理：`session.grid_size()` 在 resize 入队时提前发布，
    // VT 尚未应用新网格时与本帧 CellData 不是同一套尺寸；
    // `CursorInfo.rows/cols` 是产出本帧时的真实网格，与单元数据同源。
    match session.terminal().receive_cell_data() {
        Some((cells, cursor_info)) => {
            let rows = cursor_info.rows;
            let cols = cursor_info.cols;
            // 光标随帧发布给会话条目：输入法锚点上报（主线程、逐键）读它，
            // 不再为此发一次同步 VT 查询。载体是原子量，两侧都不因这次发布
            // 多等一把锁。
            handles
                .rendered_cursor
                .store(pack_rendered_cursor(&cursor_info), Ordering::Release);
            handles.rendered_scrollback.store(
                i32::try_from(cursor_info.scrollback_length).unwrap_or(i32::MAX),
                Ordering::Release,
            );
            let latest_scroll_request_id = session.terminal().latest_scroll_request_id();
            // 滚动记账以 VT 真值为准：「离实时视图多少行」= 回滚长度 - 视口顶行。
            // 浏览期间新输出把活动区底边推远，宿主手里的旧偏移会漂移——回到底边时
            // 按旧值算出的目标停在底边之上（新输出落在视口外，终端看上去「死了」）。
            // 宿主按同一口径重基偏移（见 `TerminalSurface.rebaseScrollOffset`），
            // 两端必须同口径，故此处把记账基线校准到真值。
            session.set_last_scroll_offset(scroll_bookkeeping_offset(
                cursor_info.scroll_request_id,
                latest_scroll_request_id,
                cursor_info.scrollback_length,
                cursor_info.viewport_row,
                session.last_scroll_offset(),
            ));
            // 视口顶行真值：锚在内容上，浏览期间新输出不移动它。
            // 滚动在途时发布的是帧里真实的 viewport_row（旧视口），宿主读到的是
            // 可安全采用的当前值。
            handles.rendered_viewport_row.store(
                i32::try_from(cursor_info.viewport_row).unwrap_or(i32::MAX),
                Ordering::Release,
            );
            Ok(FrameData::New(NewFrame {
                cells,
                cursor_info,
                rows,
                cols,
                latest_scroll_request_id,
            }))
        }
        None => Ok(FrameData::Idle),
    }
}

pub(super) fn render_inner(session_id: u64) -> jint {
    let render_start = std::time::Instant::now();
    // 设备丢失后不再进渲染：发现丢失的那次调用正是 wgpu 在 HAL 错误上 panic 的那次
    // （丢失回调在 panic 之前置位），此后逐帧再调只会逐帧复现同一条 panic。
    // 宿主经 `surface_invalidated()` 收到同一信号并换新窗口，重建发生在 attach 路径。
    if crate::render::context::device_lost() {
        if let Some(skipped_calls) = DEVICE_LOST_RENDER_THROTTLE.record() {
            // 丢失本身已由 mark_device_lost 记一条 error；这里是同一事件的余波，
            // 按 warn 限频（不逐帧刷 error）。设备丢失期间渲染线程本就不再出帧。
            log::warn!(
                "render skipped: GPU device is lost; waiting for a fresh surface attach to rebuild it (skipped_calls={skipped_calls})"
            );
        }
        return 0;
    }
    if !prepare_render(session_id) {
        return 0;
    }
    let phase1_done = std::time::Instant::now();
    let frame_data = match collect_frame_data(session_id) {
        Ok(frame_data) => frame_data,
        Err(exit_code) => return exit_code,
    };
    let phase2_done = std::time::Instant::now();

    // ── 阶段 3：渲染（持渲染状态锁）────────────────────────────────────
    // 本阶段是全局锁序 SESSION_REGISTRY → Session → RENDER_STATE 中唯一反向的一处：
    // 其余入口取 RENDER_STATE 前必已释放前两级锁，故不构成环形等待。新增反向取锁的
    // 代码必须先释放注册表与会话锁（`setSelection`/`setTheme` 同款作用域写法）。
    // 按新数据/空闲分支——空闲路径引用 `last_frame` 而不克隆，省去整帧克隆
    // （CellData 60B×行列数）。
    let is_new_frame = matches!(&frame_data, FrameData::New(_));
    let outcome = match frame_data {
        FrameData::New(new_frame) => render_new_frame(session_id, new_frame),
        FrameData::Idle => render_idle_frame(session_id),
    };
    let (count, timing) = match outcome {
        Ok(outcome) => outcome,
        Err(exit_code) => return exit_code,
    };
    // 只在「新数据帧真正呈现完成」后计数：取帧阶段发布的光标可能早于呈现数百毫秒，
    // 仪器化测试据此区分「内容已上屏」与「只是被渲染线程取走」。
    if is_new_frame && count > 0 {
        with_entry(session_id, |entry| {
            entry.presented_frame_seq.fetch_add(1, Ordering::Release);
        });
    }
    let total = timing.render_done.duration_since(render_start);
    // 限频：持续慢时逐帧都会命中，逐帧记会把 logcat 刷成慢帧洪水
    //（实测软件 Vulkan 上一轮采集里此类条目占应用侧 W 级绝大多数）。
    // 规范要求两次输出间隔不小于 500ms，且行内带上窗口内的慢帧数；本类诊断独占
    // 一个闸门。
    if total >= std::time::Duration::from_millis(crate::slow_log::SLOW_FRAME_SAMPLE_THRESHOLD_MS)
        && let Some(slow_frames) = SLOW_RENDER_INNER_THROTTLE.record()
    {
        let milliseconds = |duration: std::time::Duration| duration.as_secs_f64() * 1000.0;
        let message = format!(
            "SLOW_RENDER_INNER phase1={:.3}ms receive={:.3}ms lock={:.3}ms keys={:.3}ms query={:.3}ms lock2={:.3}ms prepare={:.3}ms draw={:.3}ms render={:.3}ms total={:.3}ms count={count} slow_frames={slow_frames}",
            milliseconds(phase1_done.duration_since(render_start)),
            milliseconds(phase2_done.duration_since(phase1_done)),
            milliseconds(timing.lock_done.duration_since(phase2_done)),
            milliseconds(timing.keys_done.duration_since(timing.lock_done)),
            milliseconds(timing.query_done.duration_since(timing.keys_done)),
            milliseconds(timing.lock2_done.duration_since(timing.query_done)),
            milliseconds(timing.prepare_done.duration_since(timing.lock2_done)),
            milliseconds(timing.render_done.duration_since(timing.prepare_done)),
            milliseconds(timing.render_done.duration_since(timing.lock_done)),
            milliseconds(total),
        );
        log::log!(crate::slow_log::slow_frame_log_level(total), "{message}");
    }
    count
}

/// 阶段 3 的时间点：`lock_done` 是首次取渲染状态锁成功的时刻，`keys_done` 是
/// 放置键与失效判据算完的时刻（锁内工作到此为止），`query_done` 是锁外 VT 查询
/// 结束的时刻，`lock2_done` 是查询后重取锁的时刻，`prepare_done` 是绘制前的
/// 最后一刻，`render_done` 是呈现完成。锁外没有工作时既不查询也不重取锁，
/// 此时 `keys_done`、`query_done` 与 `lock2_done` 相等。`render` 段 =
/// `keys + query + lock2 + prepare + draw`，各段之和恒等于 `total`。
pub(super) struct RenderTiming {
    lock_done: std::time::Instant,
    keys_done: std::time::Instant,
    query_done: std::time::Instant,
    lock2_done: std::time::Instant,
    prepare_done: std::time::Instant,
    render_done: std::time::Instant,
}

impl RenderTiming {
    /// 未做锁外工作的帧：`keys`/`query`/`lock2` 三个时间点都等于取锁时刻。
    fn without_out_of_lock_work(
        lock_done: std::time::Instant,
        prepare_done: std::time::Instant,
        render_done: std::time::Instant,
    ) -> Self {
        Self {
            lock_done,
            keys_done: lock_done,
            query_done: lock_done,
            lock2_done: lock_done,
            prepare_done,
            render_done,
        }
    }

    /// 取锁后未进入绘制就放弃的帧：已发生的锁外工作照实记录，绘制段为零。
    fn aborted(
        lock_done: std::time::Instant,
        keys_done: std::time::Instant,
        query_done: std::time::Instant,
        lock2_done: std::time::Instant,
    ) -> Self {
        let now = std::time::Instant::now();
        Self {
            lock_done,
            keys_done,
            query_done,
            lock2_done,
            prepare_done: now,
            render_done: now,
        }
    }
}

/// 把单元格像素尺寸同步到终端侧；拿不到会话锁即跳过（下一帧重试）。
///
/// **不持注册表锁**：会话句柄在注册表读锁内取得、锁外使用——会话锁可被 PTY
/// 写入按住数十毫秒，而注册表写锁（销毁/切换/新建会话）被读锁挡住：渲染线程
/// 在等会话锁时会把整台终端的会话操作一起堵住。取锁用 `try_lock`：等锁不得
/// 发生在逐帧路径上（拿不到即跳过，本帧的 Kitty 更新随之推迟，见调用点）。
///
/// 返回 false 表示本次未同步：会话已销毁、会话锁正被占住，或尺寸命令未能入队。
fn sync_cell_pixel_size(session_id: u64, cell_width: u32, cell_height: u32) -> bool {
    let Some(session) = session_handle(session_id) else {
        return false;
    };
    let Some(session) = session.try_lock() else {
        return false;
    };
    session
        .terminal()
        .set_cell_pixel_size(cell_width, cell_height)
}

/// 锁外 Kitty 工作的结果：取回的放置与单元格几何是否已同步。
struct KittySyncOutcome {
    fetched_placements: Vec<KittyPlacementFrame>,
    cell_size_synced: bool,
}

impl KittySyncOutcome {
    /// 无需锁外工作（纯文本稳态）。
    fn skipped() -> Self {
        Self {
            fetched_placements: Vec::new(),
            cell_size_synced: true,
        }
    }
}

/// 锁外执行 Kitty 计划：同步单元格像素尺寸到终端侧，并按需重查放置。
///
/// 渲染状态锁与会话锁之外查询：仅放置键变化时触发；刚推送帧时通常毫秒级返回
/// （卡住时由 500 毫秒超时兜底），期间其他渲染状态消费者不再排队，按帧取会话锁
/// 的写入路径也不再排队。
///
/// 单元格几何未同步时不得发起放置查询：终端侧仍按旧几何换算图像像素尺寸，
/// 查回的放置按新几何重建会与终端算出的落点对不上。同步失败即整帧推迟，
/// 调用方据此不推进缓存键。
fn resolve_kitty_plan(
    session_id: u64,
    plan: &KittySyncPlan,
    (cell_width, cell_height): (f32, f32),
) -> KittySyncOutcome {
    let cell_size_synced = !plan.sync_cell_size
        || sync_cell_pixel_size(
            session_id,
            cell_width.max(1.0) as u32,
            cell_height.max(1.0) as u32,
        );
    let fetched_placements = if plan.refetch_placements && cell_size_synced {
        session_query_channel(session_id)
            .map_or_default(|query_tx| GhosttyTerminal::take_kitty_placements_on(&query_tx))
    } else {
        Vec::new()
    };
    KittySyncOutcome {
        fetched_placements,
        cell_size_synced,
    }
}

/// 计算本帧脏行、消费内容脏标志，并把本帧单元存入帧缓存；返回绘制用光标。
///
/// 脏行来源二选一，判据在构建侧给出、渲染侧不得另行推断：
/// · 快径——帧序号连续（本帧的前一帧就是手里的上一帧）时，直接采用帧内携带的
///   保守脏行掩码（抽取路径记账：被重新抽取过的行）；
/// · 回退——中间帧被邮箱覆盖过（序号跳号）或尺寸/会话不一致时，逐行比较。
///   逐行比较是整帧读两遍（24×80 实测 48.6µs/帧），而掩码路径只读被标脏的行。
///
/// 内容脏标志在此消费而非函数入口：提前返回（滚动在途、无 surface）没有呈现
/// 任何内容，不能把「字体/主题已变」这类仅靠该标志送达的信号吃掉。
fn prepare_new_frame(
    render_state: &mut RenderState,
    session_id: u64,
    cells: std::sync::Arc<Vec<crate::terminal::ghostty_terminal::CellData>>,
    cursor_info: crate::terminal::ghostty_terminal::CursorInfo,
    rows: u32,
    cols: u32,
) -> crate::render::CellCursor {
    let cursor = build_cursor(render_state, &cursor_info);
    // 用预分配的缓冲构建脏掩码。
    let rows_usize = rows as usize;
    // 先取不可变快照：掩码是对 `render_state.dirty_mask` 的 `&mut` 借用，
    // 无法与下方对 `render_state` 其他字段的读取共存。
    let previous_cursor_row =
        render_state
            .last_frame
            .as_ref()
            .and_then(|(_, old_cursor_info, _, _, cached_session)| {
                if *cached_session == session_id {
                    Some(old_cursor_info.row)
                } else {
                    None
                }
            });
    let dirty_mask = &mut render_state.dirty_mask;
    dirty_mask.clear();
    dirty_mask.resize(rows_usize, false);
    let mask_usable = match &render_state.last_frame {
        Some((_, old_cursor_info, old_rows, old_cols, cached_session)) => {
            *cached_session == session_id
                && *old_rows == rows
                && *old_cols == cols
                && old_cursor_info.frame_seq.checked_add(1) == Some(cursor_info.frame_seq)
                && rows <= u64::BITS
        }
        None => false,
    };
    match &render_state.last_frame {
        Some(_) if mask_usable => {
            let mask = cursor_info.changed_rows;
            for (row, slot) in dirty_mask[..rows_usize].iter_mut().enumerate() {
                *slot = (mask >> row) & 1 == 1;
            }
        }
        Some((old_cells, _, old_rows, old_cols, cached_session))
            if *cached_session == session_id && *old_rows == rows && *old_cols == cols =>
        {
            crate::render::cell_builder::diff_dirty_rows_into(
                old_cells,
                &cells,
                rows,
                &mut dirty_mask[..rows_usize],
            );
        }
        _ => {
            dirty_mask[..rows_usize].fill(true);
        }
    }
    mark_dirty_rows(
        dirty_mask,
        rows_usize,
        cursor.row,
        previous_cursor_row,
        &render_state.search_highlights.current,
        &render_state.search_highlights.drawn,
        render_state.full_repaint,
    );
    render_state.full_repaint = false;
    render_state.dirty.swap(false, Ordering::AcqRel);
    // 本帧先入缓存再绘制：新帧与空闲帧都从缓存取单元数据，绘制参数序列
    // 只有一处。绘制失败时缓存里已是本帧，下一次重试直接重画它。
    render_state.last_frame = Some((cells, cursor_info, rows, cols, session_id));
    cursor
}

/// 阶段 3 的新帧路径：绘制本帧单元数据。
///
/// 返回 `(渲染计数, 各段时间点)`；计数 0 表示本帧没有呈现（滚动在途，或取锁期间
/// surface 已被拆走），各段时间点照常给出，慢帧诊断据此归因；无法继续的情形返回
/// `Err(退出码)`，此时不进入慢帧诊断。
pub(super) fn render_new_frame(
    session_id: u64,
    frame: NewFrame,
) -> Result<(jint, RenderTiming), jint> {
    let NewFrame {
        cells,
        cursor_info,
        rows,
        cols,
        latest_scroll_request_id,
    } = frame;
    let mut locked = lock_render_state();
    let lock_done = locked.lock_done;
    let render_state = locked.get()?;
    // 本帧是否早于在途的滚动命令：VT 尚未处理该命令时推送的帧仍是旧视口，
    // 此刻呈现会用旧视口配新亚行余量——画出的位置比实际视口少滚了整行数，
    // 视觉上内容先上跳半行、待新视口到达再下跳整行（上下滑动晃动）。
    // 故陈旧帧一律不呈现，也不解除滚动在途门控：等 VT 处理命令后推送的帧。
    //
    // 门控自带超时兜底（`RenderState::scroll_pending`）：只有「确有命令在途」
    // 才拦，而「在途」是有时限的。少了这条，任何让 VT 不再推出带某序号帧的
    // 时序都会把画面永久冻住——比原本要修的晃动严重得多。
    if render_state.scroll_pending()
        && !frame_reflects_scroll(cursor_info.scroll_request_id, latest_scroll_request_id)
    {
        // 逐帧事件（滚动期间每帧都可能命中）：按 logcat-hygiene 规范记 trace，
        // 不得以 debug 逐次输出把 logcat 刷满。
        log::trace!(
            "scroll frame stale: processed={} latest={}",
            cursor_info.scroll_request_id,
            latest_scroll_request_id
        );
        // 取帧之后 surface 才被拆走：本帧数据已被 VT 破坏性取出，丢弃就再没有
        // 补发（滚动命令强制重推的是滚动后的视口，不是这一帧的视口）。存进
        // last_frame 并解除滚动在途，重挂载后的空闲重绘据此补画。
        if render_state.renderer.surface.is_none() {
            render_state.last_frame = Some((cells, cursor_info, rows, cols, session_id));
            render_state.scroll_frame_pending = false;
            render_state.scroll_pending_since = None;
        }
        let now = std::time::Instant::now();
        return Ok((
            0,
            RenderTiming::without_out_of_lock_work(lock_done, now, now),
        ));
    }
    // Kitty 同步：失效规则与缓存状态都在 `KittyOverlayCache` 内，调用方只问
    // 「本帧要做什么」并在渲染状态锁外做完，再把结果交回去。
    // 全局锁序：渲染状态锁内绝不嵌套注册表与会话锁。会话查询在锁外完成
    // 后再重取渲染状态锁应用结果，消除渲染线程与主题线程的环形等待。
    let kitty_generation = cursor_info.kitty_generation;
    // 网格单元格像素（与 render_cell_data 同口径：字体度量×光栅缩放）。
    let (font_width, font_height) = render_state.font_pipeline.cell_metrics();
    let raster_scale = render_state.font_pipeline.get_raster_scale();
    let grid_cell_width = font_width * raster_scale;
    let grid_cell_height = font_height * raster_scale;
    let kitty_keys = KittyPlacementKeys {
        session_id,
        generation: kitty_generation,
        placement_generation: cursor_info.kitty_placement_generation,
        rows,
        cols,
    };
    let kitty_plan = render_state
        .kitty
        .plan(kitty_keys, (grid_cell_width, grid_cell_height));
    // 锁外工作只在真有工作时才放锁：单元格尺寸同步要按全局锁序先放开渲染
    // 状态锁（否则 RENDER_STATE → 注册表 → 会话构成反向嵌套），放置查询也
    // 不能在锁内等 VT 回复（最长 500 毫秒）。两件事都不做时（纯文本稳态）
    // 保持锁不放手：放锁再重取只给旁路线程开一个抢锁窗口——UI 线程的滚动
    // 回调每帧都要这把锁，渲染线程在窗口里被挤到队尾，一帧可空等数十毫秒
    // （真机实测 39 毫秒慢帧，落在重取锁的等待里）。
    let (mut locked, kitty_sync, keys_done, query_done, lock2_done) = if kitty_plan.is_noop() {
        let now = std::time::Instant::now();
        (locked, KittySyncOutcome::skipped(), now, now, now)
    } else {
        drop(locked);
        let keys_done = std::time::Instant::now();
        let kitty_sync =
            resolve_kitty_plan(session_id, &kitty_plan, (grid_cell_width, grid_cell_height));
        let query_done = std::time::Instant::now();
        let locked = lock_render_state();
        let lock2_done = locked.lock_done;
        (locked, kitty_sync, keys_done, query_done, lock2_done)
    };
    let render_state = locked.get()?;
    if render_state.renderer.surface.is_none() {
        // collect 之后 surface 才被拆走：本帧数据已被 VT 破坏性取出，丢弃就再没有
        // 补发。存进 last_frame，让重挂载后的空闲重绘能把它画出来；同时解除滚动
        // 在途，否则那个门控会把这次唯一的送达机会也挡掉。
        render_state.last_frame = Some((cells, cursor_info, rows, cols, session_id));
        render_state.scroll_frame_pending = false;
        render_state.scroll_pending_since = None;
        // 放弃渲染也带着各段时间点：取锁与锁外查询的等待是真实开销，丢掉它
        // 就只剩一个「本帧没画」的事实，看不出这一帧是被锁拖住还是被查询拖住。
        return Ok((
            0,
            RenderTiming::aborted(lock_done, keys_done, query_done, lock2_done),
        ));
    }
    // 缓存自行决定推迟、重查、重打包或按新几何重建；单元格几何未同步时整帧
    // 推迟且不推进键——下一帧据此重试（同步一旦成功即恢复）。
    render_state.kitty.apply(
        KittyFrameInput {
            keys: kitty_keys,
            cell_width: grid_cell_width,
            cell_height: grid_cell_height,
            fetched_placements: kitty_sync.fetched_placements,
            cell_size_synced: kitty_sync.cell_size_synced,
        },
        &mut render_state.renderer,
    );
    // 脏行记账、内容脏标志的消费与本帧入缓存是一段：脏行比较要用更新前的
    // `last_frame` 作基线，而本帧必须在绘制前入缓存（绘制失败时下一次重试
    // 直接重画它）。
    let cursor = prepare_new_frame(render_state, session_id, cells, cursor_info, rows, cols);
    let prepare_done = std::time::Instant::now();
    let count = present_cached_frame(render_state, cursor);
    let render_done = std::time::Instant::now();
    // 新帧已就位（成功呈现，或留待空闲重绘重试）：滚动在途状态解除。
    // 渲染失败时同样解除——那一帧的单元数据已存进 `last_frame`，重试由
    // `dirty` 标志驱动；若标志不解，重试会被空闲路径自己挡掉。
    render_state.scroll_frame_pending = false;
    render_state.scroll_pending_since = None;
    Ok((
        count,
        RenderTiming {
            lock_done,
            keys_done,
            query_done,
            lock2_done,
            prepare_done,
            render_done,
        },
    ))
}

/// 阶段 3 的空闲路径：复用上一帧的单元数据，按门控决定是否重绘。
///
/// 返回 `(渲染计数, 各段时间点)`；中途放弃渲染时返回 `Err(退出码)`，此时不进入
/// 慢帧诊断。
pub(super) fn render_idle_frame(session_id: u64) -> Result<(jint, RenderTiming), jint> {
    let mut locked = lock_render_state();
    let lock_done = locked.lock_done;
    let render_state = locked.get()?;
    // 空闲路径：引用 `last_frame`——零克隆。会话不一致时不重绘，避免把旧会话画到新会话。
    // 单元数据与列数由绘制函数自己从缓存取，故此处只取光标、行数与会话号。
    let Some((_, cached_cursor, cached_rows, _, cached_session)) = render_state.last_frame else {
        return Err(0);
    };
    if cached_session != session_id {
        return Err(0);
    }
    // 取 dirty 放在缓存可用性检查之后：没有可画帧时本次不消费任何变化信号。
    let content_dirty = render_state.dirty.swap(false, Ordering::AcqRel);
    let cursor = build_cursor(render_state, &cached_cursor);
    // 空闲重绘门控：仅当确有变化时重绘——搜索高亮、滚动偏移、内容脏标志被置位，
    // 或累加器失效（surface 重挂载/resize：新交换链从未收到过帧，空闲 shell
    // 会永远黑屏）。选区经 VT 线程作为新单元内容到达，故无需自己的门控。
    // 滚动命令在途时一律不重绘：屏幕内容尚未反映本次滚动，此刻只能用旧视口
    // 配新余量重绘（见 [`should_repaint_idle`]）。
    let highlights_changed =
        render_state.search_highlights.current != render_state.search_highlights.drawn;
    let scroll_px_changed =
        (render_state.renderer.viewport_scroll_px - render_state.last_scroll_px).abs()
            > f32::EPSILON;
    // 必须走 `scroll_pending()`（带超时）而不是读 `scroll_frame_pending` 字段：
    // 门控除新帧反映命令外唯一的解除时机就是超时，而空闲路径正是在「没有新帧」
    // 时才反复执行——读字段会让超时兜底在它唯一该生效的场景里失效，画面永久冻结。
    let scroll_in_flight = render_state.scroll_pending();
    let needs_repaint = should_repaint_idle(
        highlights_changed,
        scroll_px_changed,
        content_dirty,
        render_state.renderer.frame_invalidated,
        render_state.full_repaint,
        scroll_in_flight,
    );
    if !needs_repaint {
        // 只有「滚动在途」会带着脏标志跳过：归还它——字体/主题等改动
        // 只置此标志、没有别的触发点，被这一帧消费掉就再也不会画出来。
        if content_dirty {
            render_state.dirty.store(true, Ordering::Release);
        }
        return Err(0);
    }
    let rows_usize = cached_rows as usize;
    let dirty_mask = &mut render_state.dirty_mask;
    dirty_mask.clear();
    dirty_mask.resize(rows_usize, false);
    mark_dirty_rows(
        dirty_mask,
        rows_usize,
        cursor.row,
        None,
        &render_state.search_highlights.current,
        &render_state.search_highlights.drawn,
        render_state.full_repaint,
    );
    render_state.full_repaint = false;
    // Idle Kitty 同步：字体/缩放变化不经过 VT（无 New 帧），缓存实例会按旧单元格
    // 尺寸错位。纯本地经布局重建（无 RPC，图集未变不重传），且刻意不推进缓存键
    // ——理由见 `KittyOverlayCache::reflow`。
    let (idle_font_width, idle_font_height) = render_state.font_pipeline.cell_metrics();
    let idle_scale = render_state.font_pipeline.get_raster_scale();
    render_state.kitty.reflow(
        (idle_font_width * idle_scale, idle_font_height * idle_scale),
        &mut render_state.renderer,
    );
    let prepare_done = std::time::Instant::now();
    let count = present_cached_frame(render_state, cursor);
    let render_done = std::time::Instant::now();
    // 注意：空闲时**不**更新 `last_frame`——单元未变。
    Ok((
        count,
        RenderTiming::without_out_of_lock_work(lock_done, prepare_done, render_done),
    ))
}

#[cfg(test)]
mod tests {
    use super::super::super::registry::{
        occupy_session_lock, register_mock_session, remove_session,
    };
    use super::{NewFrame, render_new_frame, should_request_repaint, sync_cell_pixel_size};
    use crate::terminal::ghostty_terminal::{CursorInfo, CursorStyle};

    /// 重推索要的门控：缓存会话不一致且帧可消费才索要（表驱动）。
    ///
    /// 判别力来自「不可消费仍索要」一列：那正是自我唤醒风暴的形态——帧通道
    /// 无人消费，Repaint 命令逐帧堆积，VT 线程推帧即唤醒渲染线程再索要。
    #[test]
    fn repaint_request_gating() {
        const SESSION_ID: u64 = 7;
        const OTHER_SESSION_ID: u64 = 8;
        let cases: &[(&str, Option<u64>, bool, bool)] = &[
            (
                "缓存属于别的会话且帧可消费：索要",
                Some(OTHER_SESSION_ID),
                true,
                true,
            ),
            (
                "缓存属于别的会话但帧不可消费：不索要（风暴防线）",
                Some(OTHER_SESSION_ID),
                false,
                false,
            ),
            ("缓存属于本会话：不索要", Some(SESSION_ID), true, false),
            ("尚无缓存帧：不索要", None, true, false),
            ("尚无缓存帧且不可消费：不索要", None, false, false),
        ];
        for (name, cached_session, frame_consumable, expected) in cases {
            assert_eq!(
                should_request_repaint(*cached_session, SESSION_ID, *frame_consumable),
                *expected,
                "门控判定错误：{name}"
            );
        }
    }

    fn single_cell_frame(kitty_generation: u64, kitty_placement_generation: u64) -> NewFrame {
        NewFrame {
            cells: std::sync::Arc::new(Vec::new()),
            cursor_info: CursorInfo {
                row: 0,
                col: 0,
                at_wide_tail: false,
                visible: true,
                style: CursorStyle::Block,
                scrollback_length: 0,
                viewport_row: 0,
                scroll_request_id: 0,
                rows: 1,
                cols: 1,
                kitty_generation,
                kitty_placement_generation,
                frame_seq: 0,
                changed_rows: 0,
            },
            rows: 1,
            cols: 1,
            latest_scroll_request_id: 0,
        }
    }

    /// 单元格尺寸同步不得在注册表读锁内等会话锁。
    ///
    /// 旧实现把「取会话句柄 + 等会话锁」整段放在注册表读锁内：渲染线程等会话锁
    /// 期间，销毁/切换/新建会话（都要注册表写锁）会被一起堵住。
    ///
    /// 判别力：探针取注册表写锁。旧实现下同步线程整段持有注册表读锁并阻塞在
    /// 会话锁上，写锁必然取不到；新实现下同步线程不持任何注册表锁（会话句柄在
    /// 读锁内取得、锁外使用），写锁照常可取。
    #[test]
    fn cell_size_sync_does_not_hold_the_registry_lock_while_waiting_for_the_session() {
        use std::sync::mpsc;
        use std::time::Duration;

        const SESSION_ID: u64 = 0x7A3E_0003;
        const PROBE_BUDGET: Duration = Duration::from_millis(300);
        const SYNC_BUDGET: Duration = Duration::from_secs(2);

        let (session, _handle) = register_mock_session(SESSION_ID);

        // 占住会话锁：此后任何 `session.lock()` 都会阻塞到本 guard 被丢弃。
        let guard = occupy_session_lock(&session);

        let (started_tx, started_rx) = mpsc::channel();
        let (result_tx, result_rx) = mpsc::channel();
        std::thread::spawn(move || {
            started_tx.send(()).expect("启动信号");
            let synced = sync_cell_pixel_size(SESSION_ID, 10, 20);
            result_tx.send(synced).expect("结果回传");
        });
        started_rx
            .recv_timeout(SYNC_BUDGET)
            .expect("同步线程须在期限内启动");
        // 给同步线程一点时间进入被测路径：旧实现会在这之后一直持着注册表读锁。
        std::thread::sleep(Duration::from_millis(50));

        // 同步等待会话锁期间，注册表写锁必须仍可取得。
        assert!(
            super::super::super::registry::try_write_registry(PROBE_BUDGET),
            "同步等待会话锁期间不得持有注册表读锁：销毁/切换/新建会话会被一起堵住"
        );

        // 同步本身不得等会话锁：拿不到就跳过，下一帧重试。
        assert!(
            !result_rx
                .recv_timeout(SYNC_BUDGET)
                .expect("同步不得等待会话锁"),
            "会话锁被占住时同步须跳过，而不是照常推进 Kitty 缓存"
        );

        drop(guard);
        assert!(
            sync_cell_pixel_size(SESSION_ID, 10, 20),
            "会话锁释放后同步必须成功"
        );

        remove_session(SESSION_ID);
    }

    /// 单元格尺寸命令未送达时不得报告同步成功，也不得用旧几何查询放置。
    #[test]
    fn cell_size_sync_failure_defers_placement_query() {
        use crate::terminal::ghostty_terminal::Command;

        const SESSION_ID: u64 = 0x7A3E_0004;

        let (session, _handle) = register_mock_session(SESSION_ID);
        let (full_command_tx, _full_command_rx) = flume::bounded::<Command>(1);
        full_command_tx
            .send(Command::Write(Vec::new()))
            .expect("占满命令通道");
        let (query_tx, query_rx) = flume::bounded(1);
        {
            let mut session = session.lock();
            let terminal = session.terminal_mut();
            terminal.cmd_tx = full_command_tx;
            terminal.query_tx = query_tx;
        }
        // 换成全新缓存（键为哨兵）：本用例要的正是「键全变 -> 先同步尺寸」这条路径。
        super::super::super::render_state_mut()
            .as_mut()
            .expect("渲染状态")
            .kitty = crate::android::ffi::render::kitty_cache::KittyOverlayCache::new();

        let synced = sync_cell_pixel_size(SESSION_ID, 10, 20);
        let (count, _) =
            render_new_frame(SESSION_ID, single_cell_frame(1, 1)).expect("渲染帧不得报错");
        let query = query_rx.try_recv();
        remove_session(SESSION_ID);

        assert!(!synced, "命令投递失败不得报告同步成功");
        assert_eq!(count, 0, "无 surface 时本帧不得呈现");
        assert!(
            matches!(query, Err(flume::TryRecvError::Empty)),
            "单元格尺寸未同步时不得发起 Kitty 放置查询"
        );
    }

    /// 纯文本稳态的新帧路径不得放开渲染状态锁。
    ///
    /// 放开再取回只给旁路线程开一个抢锁窗口：UI 线程的滚动回调每帧都要这把锁，
    /// 渲染线程在窗口里被挤到队尾，一帧可空等数十毫秒（真机实测 39 毫秒慢帧）。
    /// 纯文本会话没有锁外工作（不查放置、不同步单元格尺寸），故整段只有一个
    /// 取锁：`keys`、`query` 与 `lock2` 三个时间点必然是同一时刻。
    ///
    /// 判别力：把取锁改成「无条件放开再取回」时 `lock2_done` 必然晚于
    /// `keys_done`（中间隔着一次互斥量往返），断言立刻判红。
    #[test]
    fn plain_text_frame_never_releases_the_render_state_lock() {
        // 生成戳 0 即纯文本会话：无放置可查。
        let (count, timing) =
            render_new_frame(4242, single_cell_frame(0, 0)).expect("纯文本帧不得报错");
        // 无 surface 的宿主单测环境：本帧不呈现，但各段时间点照常给出。
        assert_eq!(count, 0, "无 surface 时本帧不得呈现");
        assert_eq!(
            timing.keys_done, timing.query_done,
            "纯文本帧没有锁外查询，查询段必须与放置键段同一时刻"
        );
        assert_eq!(
            timing.keys_done, timing.lock2_done,
            "纯文本帧没有锁外工作，不得放开再取回渲染状态锁"
        );
    }
}
