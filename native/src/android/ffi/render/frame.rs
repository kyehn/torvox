use super::super::query::session_query_channel;
use super::super::registry::{frame_handles, session_handle, with_entry};
use super::super::{
    EnvUnowned, GhosttyTerminal, JClass, KittyPlacementKeys, Ordering, RenderState,
    SLOW_RENDER_INNER_THROTTLE, ThrowRuntimeExAndFailure, jint, jlong, kitty_cache_invalidation,
    pack_rendered_cursor, render_state_mut, repack_kitty_atlas,
};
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
        kitty_instances,
        kitty_overlay_dirty,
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
        kitty_instances,
        *kitty_overlay_dirty,
    )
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
    // 字形的包围盒（整幅图集是 16MB，而实际用到的是几十 KB）。
    render_state
        .font_pipeline
        .reset_dirty_rect_to_cached_glyphs();
    render_state.renderer.cell_cache = None;
    render_state.renderer.frame_invalidated = true;
    true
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
    // 只读一次 RENDER_STATE 并立即释放，随后才按注册表 → 会话的锁序取句柄。
    let cached_frame_session = {
        let state = render_state_mut();
        state
            .as_ref()
            .and_then(|render_state| render_state.last_frame.as_ref())
            .map(|(_, _, _, _, cached_session)| *cached_session)
    };
    if cached_frame_session.is_some_and(|cached_session| cached_session != session_id) {
        request_session_repaint(session_id);
    }

    // 检查 surface 就绪状态、上传图集脏区、惰性创建管线——全部在**一次**加锁内完成
    // 而非原先的三次，使每帧的 RENDER_STATE 加锁往返从 3 次降到 2 次（第二次在阶段 3）。
    let mut state = render_state_mut();
    let Some(render_state) = state.as_mut() else {
        return false;
    };
    // 任何渲染工作之前必须已挂载 surface。
    if render_state.renderer.surface.is_none() {
        return false;
    }
    // 切会话时按会话键丢弃上一会话的搜索高亮（见 `SessionScoped`）：在阶段 1 这一次
    // 加锁内完成，两条帧路径共用同一份结论。
    render_state.search_highlights.enter_session(session_id);
    // 惰性一次性创建管线（挂载路径已提前建好时此处无事可做）。
    if !ensure_cell_pipeline(render_state) {
        return false;
    }
    // 上传字形图集的脏区（即便在空闲帧：新光栅化的字形必须在下次绘制前抵达 GPU 纹理）。
    if let Some(rect) = render_state.font_pipeline.take_dirty_rect() {
        let (atlas_width, atlas_height) = render_state.font_pipeline.atlas_dimensions();
        render_state.renderer.upload_atlas(
            render_state.font_pipeline.atlas_bitmap(),
            atlas_width,
            atlas_height,
            Some(rect),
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
/// 阶段 3 将直接引用 `last_frame`，省去此处原有的整帧克隆（CellData 96B×行列数）。
/// 暂停期不消费通道：receive 是破坏性取数，暂停帧取走后永不呈现
///（`render_frame` 直接丢弃），恢复后 VT 去重也不再重推——“IME 弹出
/// 时输入不可见”的主因。帧留在通道里，恢复后第一帧即最新。
///
/// `Err(退出码)` 表示本帧不渲染：暂停中或无 surface 记 0，渲染态缺失或会话不存在记 -1。
pub(super) fn collect_frame_data(session_id: u64) -> Result<FrameData, jint> {
    // 无 ANativeWindow 时同样不得消费通道：receive 是破坏性取数，而 VT 的去重基线
    // 在**入队**时就推进（见 push_cell_data），故被本函数取走又丢弃的帧不会被补发——
    // 换 Surface 的空档期（releaseGpuSurface → attachSurface）产出的输出会一直缺失，
    // 直到终端内容再次变化才重绘。与 paused 同一条判据，故同处提前返回。
    //
    // 只读一次 render_state 并立即释放：下方阶段 3 才取 RENDER_STATE，
    // 此处不得跨 SESSION_REGISTRY/Session 两级锁持有它（见阶段 3 的锁序说明）。
    {
        let state = render_state_mut();
        let Some(render_state) = state.as_ref() else {
            log::error!("render: render state missing");
            return Err(-1);
        };
        if render_state.renderer.render_paused || render_state.renderer.surface.is_none() {
            return Err(0);
        }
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
    // （CellData 96B×行列数）。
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
    if total >= std::time::Duration::from_millis(30)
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

/// 单元格几何未同步时对已缓存 Kitty 状态的处置。
///
/// 同会话内只推迟更新、保留缓存：清掉实例会让屏幕上的图像消失到下一次成功同步
/// （静态图像可能再无输出）。换会话时旧缓存属于上一会话，必须丢弃——空闲路径会
/// 拿残留的放置帧按新几何重建实例，把上一会话的图像画到新会话上。
fn defer_kitty_update(render_state: &mut RenderState, session_changed: bool) {
    if session_changed {
        render_state.kitty_overlay_dirty = true;
        render_state.kitty_frames.clear();
        render_state.kitty_instances.clear();
        render_state.kitty_atlas_entries.clear();
    }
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
        return Ok((
            0,
            RenderTiming {
                lock_done,
                keys_done: lock_done,
                query_done: lock_done,
                lock2_done: lock_done,
                prepare_done: std::time::Instant::now(),
                render_done: std::time::Instant::now(),
            },
        ));
    }
    // Kitty 同步：生成戳为 0 且无缓存时跳过查询（纯文本零开销）；
    // 会话/生成戳/滚动/网格任一变化才重查放置；图集仅在生成戳变化时
    // 打包重传，滚动/缩放只经无拷贝布局重建实例。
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
    let kitty_cell_changed = (grid_cell_width - render_state.kitty_cell_width).abs() > f32::EPSILON
        || (grid_cell_height - render_state.kitty_cell_height).abs() > f32::EPSILON;
    // 失效规则集中在 `kitty_cache_invalidation`：放置键或单元格几何变化才重查，
    // 纯文本会话零开销跳过。放置键含上游的「放置生成戳」，故滚动、撤下、
    // 重排都各自推进它，无需另设视口差量通道。
    let invalidation =
        kitty_cache_invalidation(kitty_keys, render_state.kitty_keys, kitty_cell_changed);
    // 单元格几何失步：终端侧仍为旧值时上游按旧几何重算像素尺寸，
    // 与新来源口径不一致。先同步新尺寸到终端再重查
    // （先排空命令积压再处理查询，命令先发即先生效，无竞态）。
    let need_cell_sync = invalidation.sync_cell_size;
    let need_kitty_fetch = invalidation.refetch_placements;
    let sync_cell_width = grid_cell_width.max(1.0) as u32;
    let sync_cell_height = grid_cell_height.max(1.0) as u32;
    // 单元格尺寸是否已同步到终端侧。false 表示本次没同步（会话已销毁或会话锁
    // 被占住）：Kitty 缓存的更新据此推迟到下一帧——终端侧仍是旧几何时按新几何
    // 重建实例，图像的像素尺寸与落点会与终端算出的放置对不上。
    let mut cell_size_synced = true;
    // 锁外工作只在真有工作时才放锁：单元格尺寸同步要按全局锁序先放开渲染
    // 状态锁（否则 RENDER_STATE → 注册表 → 会话构成反向嵌套），放置查询也
    // 不能在锁内等 VT 回复（最长 500 毫秒）。两件事都不做时（纯文本稳态）
    // 保持锁不放手：放锁再重取只给旁路线程开一个抢锁窗口——UI 线程的滚动
    // 回调每帧都要这把锁，渲染线程在窗口里被挤到队尾，一帧可空等数十毫秒
    // （真机实测 39 毫秒慢帧，落在重取锁的等待里）。
    let (mut locked, fetched_kitty_frames, keys_done, query_done, lock2_done) = if need_cell_sync
        || need_kitty_fetch
    {
        drop(locked);
        let keys_done = std::time::Instant::now();
        if need_cell_sync {
            cell_size_synced = sync_cell_pixel_size(session_id, sync_cell_width, sync_cell_height);
        }
        // 渲染状态锁与会话锁之外查询：仅放置键变化时触发；刚推送帧时通常
        // 毫秒级返回（卡住时由 500 毫秒超时兜底），期间其他渲染状态消费者
        // 不再排队，按帧取会话锁的写入路径也不再排队。
        let fetched_kitty_frames = if need_kitty_fetch && cell_size_synced {
            session_query_channel(session_id)
                .map_or_default(|query_tx| GhosttyTerminal::take_kitty_placements_on(&query_tx))
        } else {
            Vec::new()
        };
        let query_done = std::time::Instant::now();
        let locked = lock_render_state();
        let lock2_done = locked.lock_done;
        (
            locked,
            fetched_kitty_frames,
            keys_done,
            query_done,
            lock2_done,
        )
    } else {
        let now = std::time::Instant::now();
        (locked, Vec::new(), now, now, now)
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
        let now = std::time::Instant::now();
        return Ok((
            0,
            RenderTiming {
                lock_done,
                keys_done,
                query_done,
                lock2_done,
                prepare_done: now,
                render_done: now,
            },
        ));
    }
    // 强制重查：旧帧像素尺寸按旧几何解算，必须按新几何重算。
    //
    // 单元格几何未同步到终端侧时，本帧整体推迟 Kitty 缓存的更新：终端侧仍按旧
    // 几何换算图像像素尺寸，此时按新几何重建实例，图像的尺寸与落点会与终端算出的
    // 放置对不上。缓存键也不推进——下一帧据此重试（同步一旦成功即恢复）。
    if !cell_size_synced {
        defer_kitty_update(
            render_state,
            kitty_keys.session_id != render_state.kitty_keys.session_id,
        );
    } else if invalidation.overlay_dirty {
        // 本帧刷新了 kitty 状态（图像增删或放置集合/几何变化）：上一帧留在
        // 累加器里的图像像素已失效，必须整帧重绘才能去掉残影。状态未变的
        // 帧不需要全量——叠加层每帧照画，文本层照旧走脏带。
        render_state.kitty_overlay_dirty = true;
        render_state.kitty_keys = kitty_keys;
        render_state.kitty_cell_width = grid_cell_width;
        render_state.kitty_cell_height = grid_cell_height;
        if kitty_generation == 0 {
            render_state.kitty_frames.clear();
            render_state.kitty_instances.clear();
            render_state.kitty_atlas_entries.clear();
            if render_state.kitty_uploaded_generation != 0 {
                render_state.renderer.set_kgp_atlas(&[], 0, 0);
                render_state.kitty_uploaded_generation = 0;
            }
        } else {
            // 锁外已取回放置帧，此处仅应用，不再持渲染状态锁查询会话。
            if invalidation.refetch_placements {
                render_state.kitty_frames = fetched_kitty_frames;
            }
            if invalidation.repack_atlas {
                repack_kitty_atlas(
                    render_state,
                    grid_cell_width,
                    grid_cell_height,
                    kitty_generation,
                );
            } else if let Some((atlas_width, atlas_height, entries)) =
                crate::render::kitty::layout_entries(
                    &render_state.kitty_frames,
                    render_state.renderer.max_texture_side(),
                )
            {
                // 同图集复用：仅重建实例。判据是尺寸与逐条目布局都未变——
                // 只比总尺寸时，删一个放置再补一个同宽的会让后继条目整体移位，
                // 旧图集里的像素与新 UV 对不上。
                let reusable = crate::render::kitty::atlas_layout_reusable(
                    (
                        render_state.renderer.kgp_atlas_width,
                        render_state.renderer.kgp_atlas_height,
                    ),
                    &render_state.kitty_atlas_entries,
                    (atlas_width, atlas_height),
                    &entries,
                );
                if reusable {
                    render_state.kitty_instances = crate::render::kitty::build_kitty_instances(
                        &render_state.kitty_frames,
                        atlas_width,
                        atlas_height,
                        &entries,
                        grid_cell_width,
                        grid_cell_height,
                    );
                } else {
                    repack_kitty_atlas(
                        render_state,
                        grid_cell_width,
                        grid_cell_height,
                        kitty_generation,
                    );
                }
            } else {
                render_state.kitty_instances.clear();
            }
        }
    }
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
    // 脏行来源二选一，判据在构建侧给出、渲染侧不得另行推断：
    // · 快径——帧序号连续（本帧的前一帧就是手里的上一帧）时，直接采用帧内携带的
    //   保守脏行掩码（抽取路径记账：被重新抽取过的行）；
    // · 回退——中间帧被邮箱覆盖过（序号跳号）或尺寸/会话不一致时，逐行比较。
    //   逐行比较是整帧读两遍（24×80 实测 48.6µs/帧），而掩码路径只读被标脏的行。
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
    // 内容脏标志在此消费而非函数入口：上面的提前返回（例如无 surface）没有
    // 呈现任何内容，不能把「字体/主题已变」这类仅靠该标志送达的信号吃掉。
    render_state.dirty.swap(false, Ordering::AcqRel);
    // 本帧先入缓存再绘制：新帧与空闲帧都从缓存取单元数据，绘制参数序列
    // 只有一处。绘制失败时缓存里已是本帧，下一次重试直接重画它。
    render_state.last_frame = Some((cells, cursor_info, rows, cols, session_id));
    let prepare_done = std::time::Instant::now();
    let result = draw_cached_frame(render_state, cursor);
    let render_done = std::time::Instant::now();
    // 新帧已就位（成功呈现，或留待空闲重绘重试）：滚动在途状态解除。
    // 渲染失败时同样解除——那一帧的单元数据已存进 `last_frame`，重试由
    // `dirty` 标志驱动；若标志不解，重试会被空闲路径自己挡掉。
    render_state.scroll_frame_pending = false;
    render_state.scroll_pending_since = None;
    match result {
        Ok(()) => {
            render_state.kitty_overlay_dirty = false;
            render_state.search_highlights.drawn = render_state.search_highlights.current.clone();
            render_state.last_scroll_px = render_state.renderer.viewport_scroll_px;
            Ok((
                1,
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
        Err(error) => {
            log_frame_failure(&error);
            // receive_cell_data() 是破坏性取数，VT 去重基线已推进，未呈现的帧
            // 不会被 VT 补发。本帧 cells 已在 last_frame（绘制前存入），并置
            // dirty 确保下一帧（Idle 或 New）重试，避免该帧内容永久丢失；
            // 全量标记同样归还，重试才能覆盖失败帧可能只画了一半的区域。
            render_state.dirty.store(true, Ordering::Release);
            render_state.full_repaint = true;
            Ok((
                -1,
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
    }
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
    // Idle Kitty 同步：字体/缩放变化不经过 VT（无 New 帧），缓存实例
    // 会按旧单元格尺寸错位。纯本地经布局重建（无 RPC，图集未变不重传）。
    //
    // 刻意**不**推进 `kitty_cell_width/height`：上游按下单时的单元格像素算
    // `pixel_width/height`，本地重建只换了几何、没有重查放置，缓存的显示尺寸仍是
    // 旧口径。推进键会让下一新帧的 `cell_geometry_changed` 恒假，于是既不
    // `set_cell_pixel_size` 也不重查放置，图像就此停在旧尺寸上。留在旧键上，
    // 下一次有输出的帧会走完整的同步+重查（各一次），本帧则先按新几何近似呈现。
    if !render_state.kitty_frames.is_empty() {
        let (idle_font_width, idle_font_height) = render_state.font_pipeline.cell_metrics();
        let idle_scale = render_state.font_pipeline.get_raster_scale();
        let idle_cell_width = idle_font_width * idle_scale;
        let idle_cell_height = idle_font_height * idle_scale;
        let idle_cell_changed = (idle_cell_width - render_state.kitty_cell_width).abs()
            > f32::EPSILON
            || (idle_cell_height - render_state.kitty_cell_height).abs() > f32::EPSILON;
        if idle_cell_changed {
            let rebuilt = crate::render::kitty::layout_entries(
                &render_state.kitty_frames,
                render_state.renderer.max_texture_side(),
            )
            .filter(|(layout_width, layout_height, entries)| {
                crate::render::kitty::atlas_layout_reusable(
                    (
                        render_state.renderer.kgp_atlas_width,
                        render_state.renderer.kgp_atlas_height,
                    ),
                    &render_state.kitty_atlas_entries,
                    (*layout_width, *layout_height),
                    entries,
                )
            })
            .map(|(layout_width, layout_height, entries)| {
                crate::render::kitty::build_kitty_instances(
                    &render_state.kitty_frames,
                    layout_width,
                    layout_height,
                    &entries,
                    idle_cell_width,
                    idle_cell_height,
                )
            });
            if let Some(instances) = rebuilt {
                render_state.kitty_instances = instances;
            }
        }
    }
    let prepare_done = std::time::Instant::now();
    let result = draw_cached_frame(render_state, cursor);
    let render_done = std::time::Instant::now();
    if result.is_ok() {
        render_state.kitty_overlay_dirty = false;
        render_state.search_highlights.drawn = render_state.search_highlights.current.clone();
        render_state.last_scroll_px = render_state.renderer.viewport_scroll_px;
        // 注意：空闲时**不**更新 `last_frame`——单元未变。
    }
    match result {
        Ok(()) => Ok((
            1,
            RenderTiming {
                lock_done,
                keys_done: lock_done,
                query_done: lock_done,
                lock2_done: lock_done,
                prepare_done,
                render_done,
            },
        )),
        Err(error) => {
            log_frame_failure(&error);
            // 空闲路径是字体/主题等「只置 dirty、无新帧」改动的唯一送达通道：
            // 本帧失败已把该标志换走，不归还就再没有任何触发点，改动永久丢失。
            // 全量标记同理——失败帧可能只画了部分区域，重试必须整幅覆盖。
            render_state.dirty.store(true, Ordering::Release);
            render_state.full_repaint = true;
            Ok((
                -1,
                RenderTiming {
                    lock_done,
                    keys_done: lock_done,
                    query_done: lock_done,
                    lock2_done: lock_done,
                    prepare_done,
                    render_done,
                },
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NewFrame, defer_kitty_update, render_new_frame, sync_cell_pixel_size};
    use crate::terminal::ghostty_terminal::{CursorInfo, CursorStyle};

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

        let (session, _handle) = crate::terminal::mock_pty::mock_arc_session();
        super::super::super::registry::with_registry_mut(|registry| {
            registry.insert(
                SESSION_ID,
                super::super::super::SessionEntry::new(
                    std::sync::Arc::clone(&session),
                    std::sync::Arc::new(super::super::super::RenderWake::default()),
                ),
            );
        });

        // 占住会话锁：此后任何 `session.lock()` 都会阻塞到本 guard 被丢弃。
        let guard = session.lock();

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

        super::super::super::registry::with_registry_mut(|registry| {
            registry.remove(&SESSION_ID);
        });
    }

    /// 单元格几何未同步时：同会话保留缓存（图像不得消失），换会话丢弃。
    ///
    /// 判别力：把 [`defer_kitty_update`] 改成无条件清空时，同会话断言立刻判红；
    /// 改成无条件保留时，换会话断言判红（旧会话的图像会被画到新会话上）。
    #[test]
    fn failed_cell_size_sync_discards_kitty_cache_only_on_session_change() {
        use crate::render::KittyGraphicsInstance;
        use crate::terminal::ghostty_terminal::KittyPlacementFrame;

        let mut state = super::super::super::render_state_mut();
        let render_state = state.as_mut().expect("渲染状态");
        render_state.kitty_frames = vec![KittyPlacementFrame {
            image_id: 1,
            viewport_col: 0,
            viewport_row: 0,
            pixel_width: 4,
            pixel_height: 4,
            source_x: 0,
            source_y: 0,
            source_width: 4,
            source_height: 4,
            cell_offset_x: 0,
            cell_offset_y: 0,
            z: 0,
            image_width: 4,
            image_height: 4,
            image_rgba: vec![0u8; 64].into(),
        }];
        render_state.kitty_instances = vec![KittyGraphicsInstance::new(
            [0.0; 2], [4.0; 2], [0.0; 2], [4.0; 2], 1.0,
        )];

        defer_kitty_update(render_state, false);
        assert_eq!(
            render_state.kitty_frames.len(),
            1,
            "同会话抢锁失败不得丢弃放置帧"
        );
        assert_eq!(
            render_state.kitty_instances.len(),
            1,
            "同会话抢锁失败不得让屏幕上的图像消失"
        );

        defer_kitty_update(render_state, true);
        assert!(
            render_state.kitty_frames.is_empty(),
            "换会话必须丢弃上一会话的放置帧"
        );
        assert!(
            render_state.kitty_instances.is_empty(),
            "换会话必须丢弃上一会话的实例"
        );
        assert!(
            render_state.kitty_overlay_dirty,
            "丢弃后必须整帧重绘，清掉累加器里的旧图像像素"
        );
        // 归还全局渲染态：其它用例可能复用同一份状态。
        render_state.kitty_overlay_dirty = false;
    }

    /// 单元格尺寸命令未送达时不得报告同步成功，也不得用旧几何查询放置。
    #[test]
    fn cell_size_sync_failure_defers_placement_query() {
        use crate::terminal::ghostty_terminal::Command;

        const SESSION_ID: u64 = 0x7A3E_0004;

        let (session, _handle) = crate::terminal::mock_pty::mock_arc_session();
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
        super::super::super::registry::with_registry_mut(|registry| {
            registry.insert(
                SESSION_ID,
                super::super::super::SessionEntry::new(
                    std::sync::Arc::clone(&session),
                    std::sync::Arc::new(super::super::super::RenderWake::default()),
                ),
            );
        });
        super::super::super::render_state_mut()
            .as_mut()
            .expect("渲染状态")
            .kitty_keys = super::KittyPlacementKeys::sentinel();

        let synced = sync_cell_pixel_size(SESSION_ID, 10, 20);
        let frame = NewFrame {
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
                kitty_generation: 1,
                kitty_placement_generation: 1,
                frame_seq: 0,
                changed_rows: 0,
            },
            rows: 1,
            cols: 1,
            latest_scroll_request_id: 0,
        };
        let (count, _) = render_new_frame(SESSION_ID, frame).expect("渲染帧不得报错");
        let query = query_rx.try_recv();
        super::super::super::registry::with_registry_mut(|registry| {
            registry.remove(&SESSION_ID);
        });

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
        let frame = NewFrame {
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
                // 生成戳 0 即纯文本会话：无放置可查。
                kitty_generation: 0,
                kitty_placement_generation: 0,
                frame_seq: 0,
                changed_rows: 0,
            },
            rows: 1,
            cols: 1,
            latest_scroll_request_id: 0,
        };
        let (count, timing) = render_new_frame(4242, frame).expect("纯文本帧不得报错");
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
