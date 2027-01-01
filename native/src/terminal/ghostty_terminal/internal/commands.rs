use std::borrow::Cow;

use super::{
    Arc, BatchState, Command, CommandOutcome, CommandState, CursorStyle, GridSnapshot, Ordering,
    RenderExtractors, RunConfig, Terminal, ViewportTarget, input_filter, kitty, mark_grid_dirty,
    snapshot_needs_rebuild, try_send,
};

// ── 命令派发 ───────────────────────────────────────────────────

impl super::GhosttyTerminal {
    /// 处理单条命令，返回后续流程。
    ///
    /// 每族命令一个独立函数：各族的失效规则互不相同（换主题要清行缓存、
    /// 单纯滚动只平移缓存、单元格像素尺寸根本不置脏），合成一个大 `match`
    /// 则每次改动都要在几百行里找落点。
    pub(super) fn apply_command<'term>(
        command: Command,
        config: &RunConfig,
        terminal: &mut Terminal<'_>,
        extractors: &mut RenderExtractors<'term>,
        state: &mut CommandState,
        batch: &mut BatchState,
    ) -> CommandOutcome {
        match command {
            Command::Write(data) => {
                Self::apply_write(&data, terminal, extractors, state, batch, config);
                CommandOutcome::Continue
            }
            Command::FlushAck(tx) => {
                // 扣到批尾构建完成才释放：`flush()` 的契约是返回时其前的每条命令
                // ——包括 CellData 推送——都已处理完。测试会调用 flush()
                // 再 receive_cell_data()；提前 ack 会与构建竞争，
                // 把空通道交给它们。
                batch.acks.push(tx);
                CommandOutcome::Continue
            }
            Command::SetTheme { name, palette } => {
                Self::apply_theme_command(
                    name, &palette, config, terminal, extractors, state, batch,
                );
                CommandOutcome::Continue
            }
            Command::SetCursorStyle(style) => {
                Self::apply_cursor_style(style, terminal, state, batch);
                CommandOutcome::Continue
            }
            Command::Resize { rows, cols } => {
                Self::apply_resize(rows, cols, config, terminal, extractors, state, batch)
            }
            Command::SetCellPixelSize {
                cell_width,
                cell_height,
            } => Self::apply_cell_pixel_size(cell_width, cell_height, config, terminal),
            Command::ScrollViewport { target, request_id } => {
                Self::apply_scroll_viewport(target, request_id, terminal, extractors, state, batch);
                CommandOutcome::Continue
            }
            Command::Repaint => {
                // 显式重推：内容可能与上次推送逐字节相同（切会话时终端本身毫无
                // 变化），去重基线必须一并失效，否则这次请求被吞掉。
                state.last_cell_data_push = None;
                state.cell_data_dirty = true;
                CommandOutcome::Continue
            }
            Command::Reset => {
                Self::apply_reset(config, terminal, extractors, state, batch);
                CommandOutcome::Continue
            }
            Command::SetSelection { start, end } => {
                Self::apply_set_selection(terminal, start, end, extractors, state, batch);
                CommandOutcome::Continue
            }
            Command::ClearSelection => {
                Self::apply_clear_selection(terminal, extractors, state, batch);
                CommandOutcome::Continue
            }
            Command::PasteClipboard(data) => {
                Self::apply_paste_clipboard(&data, terminal);
                CommandOutcome::Continue
            }
            Command::VisibilityChanged => {
                // 状态在共享原子量里；报告在批尾 respond 统一发出
                // （与动画 tick、搜索分片同点），此处只起唤醒作用。
                CommandOutcome::Continue
            }
            Command::TakeSnapshot { tx } => {
                Self::apply_snapshot(tx, terminal, extractors, state);
                CommandOutcome::Continue
            }
            Command::Terminate => CommandOutcome::Terminate,
        }
    }

    /// 处理终端输出。
    fn apply_write<'term>(
        data: &[u8],
        terminal: &mut Terminal<'_>,
        extractors: &mut RenderExtractors<'term>,
        state: &mut CommandState,
        batch: &mut BatchState,
        config: &RunConfig,
    ) {
        // 预处理本层代答的协议部分（DECSACE 与 Kitty 能力探测）：上游对这些序列
        // 一律记警告，属于日志噪声；代答的应答按协议写回 PTY，客户端据此回退。
        // 上一块扣留的 APC 前缀先拼回来：判定一条探测要读完整的控制数据，
        // 被 PTY 读边界拆开时上游会替本层处理它，并记两条 `W/kitty_gfx`。
        let chunk = if state.vt_carry.is_empty() {
            Cow::Borrowed(data)
        } else {
            let mut joined = std::mem::take(&mut state.vt_carry);
            joined.extend_from_slice(data);
            Cow::Owned(joined)
        };
        let input_filter::FilteredInput {
            payload,
            responses,
            clears,
            carry,
            clipboard_reads,
        } = input_filter::filter_input_stateful(
            &chunk,
            input_filter::MediaCapabilities::platform(config.kitty_temp_dir.as_deref()),
            &mut state.filter_state,
        );
        state.vt_carry = carry.into_owned();
        for response in responses {
            super::run::push_vt_response(&config.response_buffer, response);
        }
        for selection in clipboard_reads {
            if config.clipboard_read_tx.try_send(selection).is_err() {
                static DROP_LOG: crate::slow_log::CountedLogThrottle =
                    crate::slow_log::CountedLogThrottle::new();
                if let Some(count) = DROP_LOG.record() {
                    log::warn!(
                        "osc52: dropped a clipboard read request (VT event channel full, {count} in window)"
                    );
                }
            }
        }
        // 清屏前先撤下图像放置：撤下必须发生在清屏之前，否则清屏会把旧行连同
        // 放置一起滚进回滚区，那时的放置已不在屏幕上，清屏撤不下它们。分段写入，
        // 每段之后按最新状态生成删除命令（同块内新建的放置也要撤）。
        kitty::write_with_clear_deletes(terminal, &payload, &clears);
        // 输出可能发生在同一批的滚动之后：此时待平移量描述的是旧网格，
        // 继续套用会跳过脏行判定、复用过期内容。
        extractors.clear_scroll_shift();
        mark_grid_dirty(&mut state.grid_dirty, &mut state.cached_all_text);
        state.cell_data_dirty = true;
        state.content_generation = state.content_generation.wrapping_add(1);
        batch.content_changed = true;
    }

    /// 换主题。
    ///
    /// 传入的调色板已与 `colors.properties` 覆盖合并：默认前景/背景参与每个单元的
    /// 颜色解算，故缓存中的颜色逐行过时。
    fn apply_theme_command<'term>(
        name: &str,
        palette: &crate::terminal::theme::Palette,
        config: &RunConfig,
        terminal: &mut Terminal<'_>,
        extractors: &mut RenderExtractors<'term>,
        state: &mut CommandState,
        batch: &mut BatchState,
    ) {
        state.default_background = Self::color_to_float(palette.background);
        state.default_foreground = Self::color_to_float(palette.foreground);
        log::debug!(
            "SetTheme: {name} -> default_background={:?} default_foreground={:?}",
            state.default_background,
            state.default_foreground
        );
        // 用原生主题 API，而不是手写 OSC 10/11 序列：libghostty-vt 不处理
        // OSC 默认色转义（默认值归内嵌方所有，OSC 4 覆盖由上游处理），
        // 所以 OSC 方案会静默保留内置的 xterm 调色板。
        // 这些 setter 写入的默认色正是上游单元颜色查询的解析基准。
        Self::apply_theme(terminal, palette);
        config
            .color_scheme_dark
            .store(palette.is_dark(), Ordering::Release);
        // 明暗按**合并后**的背景亮度判定：深色主题被 `colors.properties` 覆盖成浅色
        // 背景时，仍须向 PTY 上报日间模式。
        Self::report_color_scheme_on_change(
            terminal,
            config,
            palette.is_dark(),
            &mut state.last_reported_dark,
        );
        mark_grid_dirty(&mut state.grid_dirty, &mut state.cached_all_text);
        extractors.invalidate_row_cache();
        state.cell_data_dirty = true;
        batch.content_changed = true;
    }

    /// 应用默认光标样式（`terminal-cursor-style`）。
    ///
    /// 只写**默认值**：程序用 DECSCUSR 设置过样式时以程序为准（上游按此优先级解析），
    /// 这与 termux 一致——用户在 vim 里选的光标形状不该被配置文件覆盖。
    ///
    /// 样式变了要重推单元帧：光标形状烘在 `CellData` 里，不重推则屏幕上的光标保持旧形状
    /// 直到下一次输出。
    fn apply_cursor_style(
        style: CursorStyle,
        terminal: &mut Terminal<'_>,
        state: &mut CommandState,
        batch: &mut BatchState,
    ) {
        let upstream = match style {
            CursorStyle::Block => libghostty_vt::terminal::CursorStyle::Block,
            CursorStyle::Bar => libghostty_vt::terminal::CursorStyle::Bar,
            CursorStyle::Underline => libghostty_vt::terminal::CursorStyle::Underline,
        };
        if let Err(error) = terminal.set_default_cursor_style(Some(upstream)) {
            log::error!("SetCursorStyle: set_default_cursor_style failed: {error}");
            return;
        }
        // 光标形状只影响一个单元，但仍要走整帧重推：CellData 是整帧一次性推送的，
        // 没有「只更新光标格」的通道。
        mark_grid_dirty(&mut state.grid_dirty, &mut state.cached_all_text);
        state.cell_data_dirty = true;
        batch.content_changed = true;
        log::info!("SetCursorStyle: {style:?}");
    }

    /// 主题明暗变化时向 PTY 主动推 `CSI ? 997 ; 1|2 n`。
    ///
    /// 上游只在查询（`CSI ? 996 n`）时作答，不会因默认色改变而主动上报；而
    /// shell/编辑器跟随系统明暗靠的正是 2031 模式下的这条**主动**通知。门控在
    /// 模式位上：程序没声明关心明暗时不得往它的输入流里塞未经请求的字节。
    fn report_color_scheme_on_change(
        terminal: &Terminal<'_>,
        config: &RunConfig,
        dark: bool,
        last_reported: &mut Option<bool>,
    ) {
        use libghostty_vt::mode::Mode;
        use libghostty_vt::report::ColorScheme;
        match terminal.mode(Mode::COLOR_SCHEME_REPORT) {
            Ok(true) => {
                // 明暗没变就不发：重复上报会被程序当成一次变化，触发多余的重查/重绘。
                if *last_reported == Some(dark) {
                    return;
                }
                let scheme = if dark {
                    ColorScheme::Dark
                } else {
                    ColorScheme::Light
                };
                let mut buffer = [0u8; 16];
                let report = match scheme.encode(&mut buffer) {
                    Ok(written) => buffer[..written].to_vec(),
                    Err(error) => {
                        log::warn!("ghostty_terminal: colour scheme encode failed: {error}");
                        return;
                    }
                };
                *last_reported = Some(dark);
                super::run::push_vt_response(&config.response_buffer, report);
            }
            Ok(false) => {}
            Err(error) => {
                log::warn!("ghostty_terminal: reading colour scheme mode failed: {error}");
            }
        }
    }

    /// 调整网格尺寸。
    ///
    /// 尺寸越界直接拒绝而非静默截断（恶意 Kotlin 调用方可能传入 >65535 而
    /// 回绕）。拒绝时结束本批：余下命令留到下一轮唤醒再处理，不在半途变更的
    /// 网格上继续。
    fn apply_resize<'term>(
        rows: u32,
        cols: u32,
        config: &RunConfig,
        terminal: &mut Terminal<'_>,
        extractors: &mut RenderExtractors<'term>,
        state: &mut CommandState,
        batch: &mut BatchState,
    ) -> CommandOutcome {
        let (Ok(cols), Ok(rows)) = (u16::try_from(cols), u16::try_from(rows)) else {
            log::error!("ghostty_terminal: resize rejected — dimensions out of u16 range");
            return CommandOutcome::EndBatch;
        };
        // 网格尺寸变化不改字形度量：沿用当前单元格像素几何，不重置回默认 8×16。
        // 重置会让 XTWINOPS 尺寸应答与 kitty 放置几何在下次 SetCellPixelSize 之前
        // 全都按默认值算（大字号/高 DPI 下图像与鼠标映射明显错位）。
        let cell_width = config.cell_size_px.0.load(Ordering::Acquire);
        let cell_height = config.cell_size_px.1.load(Ordering::Acquire);
        // 先抬回滚字节预算再 resize：变宽时旧预算会先于新行宽裁掉回滚。
        // 变窄时预算同步收紧与 resize 后设置等价；resize 失败时 resize_failed
        // 已置位，下次 resize 会重新设置预算收尾。
        let scrollback_bytes = super::run::scrollback_max_bytes(config.scrollback_lines, cols);
        if let Err(error) = terminal.set_scrollback_max_bytes(Some(scrollback_bytes)) {
            log::error!("ghostty_terminal: resize scrollback budget failed: {error}");
        }
        if let Err(error) = terminal.resize(cols, rows, cell_width, cell_height) {
            // 网格没改成，但 `Session::resize` 已按「命令已入队」把缓存
            // 尺寸发布成新值、并把 `grid_dirty` 清了——同尺寸的下次 resize
            // 因此会短路，两者永久分歧。置位标记让那次重试真正发生。
            config.resize_failed.store(true, Ordering::Release);
            log::error!(
                "ghostty_terminal: resize failed: {error}; grid lags the PTY — next resize retries"
            );
        } else {
            config.resize_failed.store(false, Ordering::Release);
        }
        mark_grid_dirty(&mut state.grid_dirty, &mut state.cached_all_text);
        // 行数变化时行区间整体错位，缓存不可复用。
        // `RowCache::covers` 也会拦下这一情形，这里显式失效
        // 使失效时机与既有 `mark_grid_dirty` 保持同处。
        extractors.invalidate_row_cache();
        state.cell_data_dirty = true;
        state.content_generation = state.content_generation.wrapping_add(1);
        batch.content_changed = true;
        CommandOutcome::Continue
    }

    /// 更新单元格像素几何（Kitty 放置/鼠标映射用）。
    ///
    /// 同行列重调，网格内容不变，不置脏，避免字体变化引发全量重绘。
    fn apply_cell_pixel_size(
        cell_width: u32,
        cell_height: u32,
        config: &RunConfig,
        terminal: &mut Terminal<'_>,
    ) -> CommandOutcome {
        let (Ok(cols), Ok(rows)) = (terminal.cols(), terminal.rows()) else {
            return CommandOutcome::EndBatch;
        };
        if cell_width == 0 || cell_height == 0 {
            return CommandOutcome::EndBatch;
        }
        // 先抬回滚字节预算再 resize：变宽时旧预算会先于新行宽裁掉回滚。
        // 变窄时预算同步收紧与 resize 后设置等价；resize 失败时 resize_failed
        // 已置位，下次 resize 会重新设置预算收尾。
        let scrollback_bytes = super::run::scrollback_max_bytes(config.scrollback_lines, cols);
        if let Err(error) = terminal.set_scrollback_max_bytes(Some(scrollback_bytes)) {
            log::error!("ghostty_terminal: resize scrollback budget failed: {error}");
        }
        if let Err(error) = terminal.resize(cols, rows, cell_width, cell_height) {
            log::error!("ghostty_terminal: cell resize failed: {error}");
        } else {
            config.cell_size_px.0.store(cell_width, Ordering::Release);
            config.cell_size_px.1.store(cell_height, Ordering::Release);
        }
        CommandOutcome::Continue
    }

    /// 滚动视口（回滚浏览）。
    fn apply_scroll_viewport<'term>(
        target: ViewportTarget,
        request_id: u64,
        terminal: &mut Terminal<'_>,
        extractors: &mut RenderExtractors<'term>,
        state: &mut CommandState,
        batch: &mut BatchState,
    ) {
        // 本次请求的序号随下一帧回传：渲染侧据此识别「早于在途滚动命令」的
        // 陈旧帧（那种帧仍是旧视口，呈现它会用旧视口配新余量）。
        extractors.note_scroll_request(request_id);
        // 越界（已在顶部/底部）由上游静默钳制；失败只可能是上游内部错误，
        // 记日志不静默：滚动没生效时用户看到的只是画面没动。
        // 用滚动条偏移的前后差取实际移动行数，避免在边界上按
        // 请求量平移缓存、把内容推出画面。读取失败时不做平移，
        // 下一帧整帧重建（正确性优先）。
        let before = terminal.scrollbar().map(|bar| bar.offset).ok();
        let upstream = match target {
            ViewportTarget::Bottom => libghostty_vt::terminal::ScrollViewport::Bottom,
            ViewportTarget::Delta(delta) => libghostty_vt::terminal::ScrollViewport::Delta(delta),
        };
        if let Err(error) = terminal.scroll_viewport(upstream) {
            log::warn!("ghostty_terminal: scroll_viewport failed: {error}");
        }
        let after = terminal.scrollbar().map(|bar| bar.offset).ok();
        let actual_delta = match (before, after) {
            (Some(before), Some(after)) => Some(after as isize - before as isize),
            _ => None,
        };
        // 显式滚动强制重推：视口内容可能逐字节相同（如已在底部），
        // 内容去重会吞掉本次滑动的即时重绘。与 SetSelection 同款失效。
        state.last_cell_data_push = None;
        state.grid_dirty = true;
        state.cell_data_dirty = true;
        match actual_delta {
            // 只有纯视口滚动才平移缓存；本批已有内容变更时缓存
            // 相对新网格已过期，整帧重建。
            Some(actual) if !batch.content_changed => {
                if actual != 0 {
                    extractors.note_scroll(actual);
                }
                // actual == 0（已在边界）：没有行移动，缓存仍然有效，
                // 按常规行脏路径重推即可，不必整帧重建。
            }
            _ => extractors.invalidate_row_cache(),
        }
    }

    /// RIS 全重置：恢复初始状态并清空回滚；全部帧缓存失效。
    /// 剪贴板粘贴（mode 5522）：走上游 `Terminal::paste`。
    ///
    /// 5522 开且剪贴板读效果已装时上游发 paste event 并登记一次性
    /// 读授权（应用随后经 OSC 5522 读内容）；关时按 2004 文本粘贴。
    /// 输出经 OnPtyWrite 进应答缓冲逐帧回写。`allow_unsafe(true)`：
    /// 规范禁止粘贴确认对话框，保持既有本地编码路径的直接粘贴行为。
    fn apply_paste_clipboard(data: &[u8], terminal: &mut Terminal<'_>) {
        use std::io::Write as _;
        let mimes = [libghostty_vt::effect::ClipboardMime::new(b"text/plain")];
        let options = libghostty_vt::paste::Options::new().with_allow_unsafe(true);
        match terminal.paste(options, &mimes, |_mime, out| out.write_all(data)) {
            Ok(_) => {}
            Err(error) => {
                log::error!("ghostty_terminal: clipboard paste failed: {error}");
            }
        }
    }

    fn apply_reset<'term>(
        config: &RunConfig,
        terminal: &mut Terminal<'_>,
        extractors: &mut RenderExtractors<'term>,
        state: &mut CommandState,
        batch: &mut BatchState,
    ) {
        terminal.reset();
        // 显式清除终端持有的活动选区（幂等，不依赖上游副作用）。
        let _ = terminal.set_selection(None);
        // 块尾扣留的前缀属于重置前的字节流：留着会拼到重置后的输出上，
        // 把一条不完整的旧序列变成真的转义序列（或吞掉新输出的字节）。
        state.vt_carry.clear();
        state.filter_state.reset();
        // Terminal::reset 不触发 OnReset：程序状态、进度、标题/pwd
        // 缓存与搜索失效必须在这里显式做，与 RIS 路径同口径。
        *config.title_pwd.lock() = (String::new(), String::new());
        config.program_status.clear_all();
        config.progress_report.record(super::super::ProgressUpdate {
            state: super::super::ProgressState::Remove,
            progress: None,
        });
        config.reset_generation.fetch_add(1, Ordering::AcqRel);
        state.content_generation = state.content_generation.wrapping_add(1);
        state.cached_snapshot = None;
        state.last_cell_data_push = None;
        mark_grid_dirty(&mut state.grid_dirty, &mut state.cached_all_text);
        extractors.invalidate_row_cache();
        state.cell_data_dirty = true;
        batch.content_changed = true;
    }

    /// 安装线性活动选区。
    ///
    /// 终端持有化：选区经 `set_selection` 安装为终端状态（上游转为跟踪引用，
    /// 随滚动/输出/重排跟随文本）。选区变化改变每行反白，需重推帧。
    fn apply_set_selection<'term>(
        terminal: &Terminal<'_>,
        start: (u32, u32),
        end: (u32, u32),
        extractors: &mut RenderExtractors<'term>,
        state: &mut CommandState,
        batch: &mut BatchState,
    ) {
        Self::install_selection_impl(terminal, start, end);
        state.last_cell_data_push = None;
        state.grid_dirty = true;
        extractors.invalidate_row_cache();
        state.cell_data_dirty = true;
        batch.content_changed = true;
    }

    /// 清除线性活动选区。
    fn apply_clear_selection<'term>(
        terminal: &mut Terminal<'_>,
        extractors: &mut RenderExtractors<'term>,
        state: &mut CommandState,
        batch: &mut BatchState,
    ) {
        if terminal.set_selection(None).is_err() {
            log::warn!("ghostty_terminal: clear selection failed");
        }
        state.last_cell_data_push = None;
        state.grid_dirty = true;
        extractors.invalidate_row_cache();
        state.cell_data_dirty = true;
        batch.content_changed = true;
    }

    /// 取当前视口的网格快照。
    ///
    /// 网格未变则克隆上次建好的缓存，省下逐格 ghostty FFI 重建。
    fn apply_snapshot<'term>(
        tx: flume::Sender<Arc<GridSnapshot>>,
        terminal: &Terminal<'_>,
        extractors: &mut RenderExtractors<'term>,
        state: &mut CommandState,
    ) {
        let needs_rebuild =
            snapshot_needs_rebuild(state.grid_dirty, state.cached_snapshot.is_some());
        let snapshot = if needs_rebuild {
            let snap = Self::build_snapshot(
                terminal,
                state.default_foreground,
                state.default_background,
                extractors,
            );
            let cached = Arc::new(snap);
            state.cached_snapshot = Some(Arc::clone(&cached));
            state.grid_dirty = false;
            cached
        } else {
            // 不变式：`needs_rebuild` 为 false 时 `cached_snapshot` 必为
            // Some（上面第三个子句保证）。违反即渲染管线缺陷，直接崩溃
            // 退出，不回退到空白网格（DESIGN 禁止掩盖错误）。
            state
                .cached_snapshot
                .as_ref()
                .map(Arc::clone)
                .expect("cached_snapshot 在 needs_rebuild=false 时必然存在")
        };
        try_send(
            &tx,
            snapshot,
            "ghostty_terminal: command channel send failed",
        );
    }
}
