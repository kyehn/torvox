use super::{
    CommandState, DISCONNECTED_CURSOR_VISIBLE, DISCONNECTED_CURSOR_X, DISCONNECTED_CURSOR_Y,
    KittyGraphicsImageData, Mode, Mods, PasteMode, Query, QueryContext, RenderExtractors, Terminal,
    cell_codepoint, cursor_in_viewport, encode_paste_data, grid_cols, grid_rows, mouse,
    scrollback_len, try_send, viewport_row,
};

// ── 查询应答 ─────────────────────────────────────────────────

/// 单次排空处理的查询上限：查询通道可积压 256 条，其中全量文本/语义选区等查询
/// 会扫描整屏或回滚区，一次全排空会让 VT 线程长时间不返回，输出与帧发布都被推迟。
/// 剩余查询由下一轮循环（查询通道仍就绪，`wait_for_event` 立即唤醒）继续处理。
pub(super) const MAX_QUERIES_PER_DRAIN: usize = 32;

/// 查询分级：交互查询（击键/鼠标编码、模式、标题、光标）不得排在
/// 全量扫描类重查询之后等满超时。0 最高、2 最低；同级保持 FIFO，
/// 使 SearchSetNeedle→SearchSelect、SelectWordAt→SelectionText 等
/// 有序对不被打乱。
pub(super) fn query_priority(query: &Query) -> u8 {
    match query {
        Query::EncodeKeyEvent { .. }
        | Query::EncodeMouseEvent { .. }
        | Query::EncodeMouseWheel { .. }
        | Query::ModeGet(..)
        | Query::Title(_)
        | Query::Rows(_)
        | Query::Cols(_)
        | Query::CursorX(_)
        | Query::CursorY(_)
        | Query::CursorVisible(_)
        | Query::ScrollbackLength(_)
        | Query::RenderCursor(_)
        | Query::WideCharTailCols { .. }
        | Query::HyperlinkAt { .. }
        | Query::ReadLineText { .. }
        | Query::GetColors(_)
        | Query::GetConfiguredColors(_) => 0,
        Query::SearchSetNeedle { .. }
        | Query::SearchSelect { .. }
        | Query::SearchViewportHighlights { .. }
        | Query::SelectWordAt { .. }
        | Query::SelectAll { .. }
        | Query::SelectionText { .. }
        | Query::SemanticSelectionBounds { .. }
        | Query::ReadVisibleText(_) => 1,
        // 大粘贴编码本身是重活；小粘贴是交互路径。
        Query::EncodePaste { data, .. } => {
            if data.len() > 64 * 1024 {
                2
            } else {
                1
            }
        }
        Query::SemanticPromptRows { .. }
        | Query::ReadAlternateText { .. }
        | Query::ReadLastCommandOutput(_)
        | Query::ReadAllText(_)
        | Query::DumpGrid { .. }
        | Query::TakeKittyGraphicsImage { .. }
        | Query::TakeKittyPlacements { .. } => 2,
    }
}

/// 是否重查询（全量扫描/大负载）：超时不重试，重发只会重复整趟扫描。
pub(super) fn is_heavy_query(query: &Query) -> bool {
    query_priority(query) == 2
}

impl super::GhosttyTerminal {
    /// 处理单条查询。上游 `select_*` 查询会在查询路径内安装选区；成功安装时返回
    /// true，由 run 循环按 `Command::SetSelection` 同款规则失效行缓存并重推帧。
    pub(super) fn process_query<'term>(
        query: Query,
        terminal: &mut Terminal<'_>,
        state: &mut CommandState,
        extractors: &mut RenderExtractors<'term>,
        query_context: &mut QueryContext<'term>,
    ) -> bool {
        let mut selection_installed = false;
        match query {
            Query::Rows(tx) => {
                try_send(
                    &tx,
                    grid_rows(terminal),
                    "ghostty_terminal: query channel send failed",
                );
            }
            Query::Cols(tx) => {
                try_send(
                    &tx,
                    grid_cols(terminal),
                    "ghostty_terminal: query channel send failed",
                );
            }
            Query::CursorX(tx) => {
                try_send(
                    &tx,
                    u32::from(terminal.cursor_x().unwrap_or(DISCONNECTED_CURSOR_X as u16)),
                    "ghostty_terminal: query channel send failed",
                );
            }
            Query::CursorY(tx) => {
                try_send(
                    &tx,
                    u32::from(terminal.cursor_y().unwrap_or(DISCONNECTED_CURSOR_Y as u16)),
                    "ghostty_terminal: query channel send failed",
                );
            }
            Query::CursorVisible(tx) => {
                // 上游取不到光标状态时按「不可见」处理，与查询通道断开时的回退一致：
                // 少画一个光标好过凭空显示一个，见 `DISCONNECTED_CURSOR_VISIBLE`。
                try_send(
                    &tx,
                    terminal
                        .is_cursor_visible()
                        .unwrap_or(DISCONNECTED_CURSOR_VISIBLE),
                    "query channel send failed",
                );
            }
            Query::Title(tx) => {
                // pwd 是 OSC 7（也可能是 OSC 9/1337）的原始字节，不做 URI 解析——
                // 解析与回退判定属于 JNI 会话标题层，见 `session_display_title`。
                let title =
                    String::from_utf8_lossy(terminal.title().unwrap_or_default()).into_owned();
                let pwd = String::from_utf8_lossy(terminal.pwd().unwrap_or_default()).into_owned();
                try_send(&tx, (title, pwd), "query channel send failed");
            }
            Query::ModeGet(mode, tx) => {
                // 模式查询失败按「未启用」作答，但必须出声：静默 false 会让调用方
                // 把「读不到」当成「应用没开」，焦点上报与粘贴包装都会走错分支。
                let enabled = match terminal.mode(mode) {
                    Ok(enabled) => enabled,
                    Err(error) => {
                        log::error!("ghostty_terminal: mode query failed: {error}");
                        false
                    }
                };
                try_send(&tx, enabled, "ghostty_terminal: query channel send failed");
            }
            Query::ScrollbackLength(tx) => {
                let scrollback_rows = scrollback_len(terminal);
                // 热路径：滚动期间每次手势都会查一次，debug 级别会在 logcat 里
                // 刷出每秒十几行、并给渲染线程添一次同步写。降为 trace。
                log::trace!("ghostty_terminal: scrollback_rows query returned {scrollback_rows}");
                try_send(
                    &tx,
                    scrollback_rows,
                    "ghostty_terminal: query channel send failed",
                );
            }
            Query::ReadLineText { row, tx } => {
                try_send(
                    &tx,
                    Self::read_line_text_impl(terminal, row),
                    "query channel send failed",
                );
            }
            Query::SemanticPromptRows { tx } => {
                try_send(
                    &tx,
                    Self::semantic_prompt_rows_impl(terminal),
                    "semantic prompt rows response send failed",
                );
            }
            Query::SemanticSelectionBounds { row, col, tx } => {
                try_send(
                    &tx,
                    Self::semantic_selection_bounds_impl(terminal, row, col),
                    "semantic selection bounds response send failed",
                );
            }
            Query::GetColors(tx) => {
                // 与 RenderCursor 同理：只更新渲染快照读调色板，不构建单元格数据。
                // 快照里的颜色是主题与 colors.properties 覆盖合并后、再叠加 OSC
                // 4/10/11 的运行期实际调色板。
                let (render_state, _, _, _, _) = extractors.parts();
                let colors = render_state
                    .update(terminal)
                    .ok()
                    .and_then(|snapshot| snapshot.colors().ok())
                    .map(|colors| {
                        format_kitty_colors(
                            colors.background,
                            colors.foreground,
                            colors.cursor,
                            &colors.palette,
                        )
                    });
                try_send(&tx, colors, "get colors response send failed");
            }
            Query::GetConfiguredColors(tx) => {
                let colors = configured_colors_impl(terminal);
                try_send(&tx, colors, "get configured colors response send failed");
            }
            Query::RenderCursor(tx) => {
                // 只更新快照取光标视口，**不**走 build_cell_data：本查询要的只是
                // (row, col) 与可见性，而 build_cell_data 会把整张网格逐行抽一遍、
                // 写进跨帧行缓存、再 `snapshot.clean()` 标为已消费。为两个整数做这件事
                // 既浪费，又让「取光标」与「渲染」共用同一份可变抽取状态——此前本查询
                // 甚至会把抽取结果按调用处的默认色存进缓存。
                let (render_state, _, _, _, _) = extractors.parts();
                let visible_cursor = render_state
                    .update(terminal)
                    .map(|snapshot| cursor_in_viewport(&snapshot))
                    .ok()
                    .filter(|(_, _, _, visible)| *visible)
                    .map(|(row, col, _, _)| (row, col));
                try_send(&tx, visible_cursor, "query channel send failed");
            }
            Query::ReadVisibleText(tx) => {
                try_send(
                    &tx,
                    Self::viewport_text_impl(terminal),
                    "ghostty_terminal: query channel send failed",
                );
            }
            Query::ReadAlternateText {
                scrollback_only,
                tx,
            } => {
                // 上游只寻址活动屏：备用屏未激活时读不到它的内容，明确返回 None，
                // 由调用方报「备用屏未激活」而不是编造空文本。
                let alternate_active = matches!(
                    terminal.active_screen(),
                    Ok(libghostty_vt::screen::Screen::Alternate)
                );
                let text = if !alternate_active {
                    None
                } else if scrollback_only {
                    Some(Self::scrollback_text_impl(terminal))
                } else {
                    Some(Self::viewport_text_impl(terminal))
                };
                try_send(&tx, text, "alternate text response send failed");
            }
            Query::ReadLastCommandOutput(tx) => {
                try_send(
                    &tx,
                    Self::last_command_output_impl(terminal),
                    "last command output response send failed",
                );
            }
            // 行域与 DumpGrid 相同（回滚顶部起连到视口末行），每格只读 codepoint。
            // 网格未变时复用上次产出：回滚填满时逐格 FFI 单趟即可越过
            // QUERY_TIMEOUT_MS，轮询方会读超时后的空值（表现为「内容不见了」）。
            Query::ReadAllText(tx) => {
                if state.cached_all_text.is_none() {
                    let total_rows = scrollback_len(terminal) + grid_rows(terminal);
                    let mut text = String::new();
                    for row in 0..total_rows {
                        text.push_str(&Self::read_all_text_row_impl(terminal, row));
                        text.push('\n');
                    }
                    state.cached_all_text = Some(text);
                }
                try_send(
                    &tx,
                    state.cached_all_text.clone().unwrap_or_default(),
                    "ghostty_terminal: query channel send failed",
                );
            }
            Query::SelectionText { start, end, tx } => {
                // Ghostty 原生的换行感知选区文本提取（termux
                // TerminalBuffer.getSelectedText 语义）：unwrap 拼接软换行行且
                // 不带 '\n'，trim 去掉尾部空白，格式化器内部把网格列映射为
                // 字符下标，故 CJK 宽字符不会被拆开。
                let text = Self::selection_text_impl(terminal, start, end);
                try_send(&tx, text, "selection text response send failed");
            }
            Query::SelectWordAt { row, col, tx } => {
                let bounds = Self::select_word_at_impl(terminal, row, col);
                selection_installed = bounds.is_some();
                try_send(&tx, bounds, "select word response send failed");
            }
            Query::SelectAll { tx } => {
                let bounds = Self::select_all_impl(terminal);
                selection_installed = bounds.is_some();
                try_send(&tx, bounds, "select all response send failed");
            }
            Query::HyperlinkAt { row, col, tx } => {
                let url = Self::hyperlink_at_impl(terminal, row, col);
                try_send(&tx, url, "hyperlink_at response send failed");
            }
            Query::WideCharTailCols { row, tx } => {
                try_send(
                    &tx,
                    Self::wide_char_tail_cols_impl(terminal, row),
                    "wide_char_tail_cols response send failed",
                );
            }
            Query::SearchSetNeedle { needle, tx } => {
                let total = Self::search_set_needle_impl(query_context, terminal, &needle);
                try_send(
                    &tx,
                    total,
                    "ghostty_terminal: search needle response send failed",
                );
            }
            Query::SearchSelect { forward, tx } => {
                let selection = Self::search_select_impl(
                    query_context,
                    terminal,
                    forward,
                    state.content_generation,
                );
                try_send(
                    &tx,
                    selection,
                    "ghostty_terminal: search select response send failed",
                );
            }
            Query::SearchViewportHighlights { tx } => {
                let highlights = Self::search_viewport_highlights_impl(
                    query_context,
                    terminal,
                    state.content_generation,
                );
                try_send(
                    &tx,
                    highlights,
                    "ghostty_terminal: search viewport highlights response send failed",
                );
            }
            Query::DumpGrid { tx } => {
                let dumped = Self::build_dumped_grid(
                    terminal,
                    state.default_foreground,
                    state.default_background,
                );
                try_send(&tx, dumped, "ghostty_terminal: query channel send failed");
            }
            Query::TakeKittyGraphicsImage { id, tx } => {
                let kitty_graphics_data = (|| -> Option<KittyGraphicsImageData> {
                    let graphics = terminal.kitty_graphics().ok()?;
                    let image = graphics.image(id)?;
                    let (width, height, rgba) = Self::kitty_image_to_rgba(&image)?;
                    Some(KittyGraphicsImageData {
                        id,
                        width,
                        height,
                        data: rgba.to_vec(),
                    })
                })();
                try_send(
                    &tx,
                    kitty_graphics_data,
                    "ghostty_terminal: query channel send failed",
                );
            }
            Query::TakeKittyPlacements { tx } => {
                // 几何取自上游渲染状态的图像列表：它按协议口径给出放置的视口
                // 位置、显示尺寸与源矩形，含 Unicode 占位符的等比缩放与居中。
                let (render_state, _, _, image_iter, _) = extractors.parts();
                let placements = Self::collect_kitty_placements(
                    terminal,
                    &mut query_context.kitty_cache,
                    render_state,
                    image_iter,
                );
                try_send(
                    &tx,
                    placements,
                    "ghostty_terminal: query channel send failed",
                );
            }
            Query::EncodeMouseEvent {
                position,
                action,
                button,
                modifiers,
                cell_width,
                cell_height,
                tx,
            } => {
                let mut response = Vec::new();
                // 参考：zelland src-tauri/src/terminal.rs 的 `encode_mouse_event`——
                // 用 Ghostty 鼠标编码器配合渲染器的实时单元格尺寸，并在鼠标上报
                // 关闭时丢弃事件。编码器选项取自终端（跟踪模式 + 格式），故
                // SGR/X10/UTF-8 输出遵循应用的 DECSET 选择。
                Self::encode_mouse_event_into(
                    &mut query_context.encoders,
                    terminal,
                    &mut response,
                    position,
                    match action {
                        1 => mouse::Action::Release,
                        2 => mouse::Action::Motion,
                        _ => mouse::Action::Press,
                    },
                    Some(Self::mouse_button(button)),
                    modifiers,
                    cell_width,
                    cell_height,
                );
                try_send(&tx, response, "mouse encode response send failed");
            }
            Query::EncodeMouseWheel {
                position,
                button,
                modifiers,
                cell_width,
                cell_height,
                repeat,
                tx,
            } => {
                let mut response = Vec::new();
                // 一个滚轮档 = press + release。`repeat` 档合并在这一次应答里：
                // 触摸拖动一次事件滚过几行就编几档，PTY 也只写一次。
                let wheel = Some(Self::mouse_button(button));
                for _ in 0..repeat.max(1) {
                    Self::encode_mouse_event_into(
                        &mut query_context.encoders,
                        terminal,
                        &mut response,
                        position,
                        mouse::Action::Press,
                        wheel,
                        modifiers,
                        cell_width,
                        cell_height,
                    );
                    Self::encode_mouse_event_into(
                        &mut query_context.encoders,
                        terminal,
                        &mut response,
                        position,
                        mouse::Action::Release,
                        wheel,
                        modifiers,
                        cell_width,
                        cell_height,
                    );
                }
                try_send(&tx, response, "mouse encode response send failed");
            }
            Query::EncodeKeyEvent {
                key,
                action,
                modifiers,
                text,
                unshifted,
                tx,
            } => {
                let (key_encoder, key_event) = &mut query_context.encoders.key;
                let mods = Mods::from_bits_retain(modifiers);
                key_encoder.set_options_from_terminal(terminal);
                key_event
                    .set_action(action)
                    .set_key(key)
                    .set_mods(mods)
                    // Shift 已体现在文本里（如 Shift+A 的 `A`）：不标为已消费，
                    // 编码器会再叠一层 Shift 修饰序列，终端收到的是两次 Shift+A。
                    .set_consumed_mods(if text.is_some() {
                        mods & Mods::SHIFT
                    } else {
                        Mods::empty()
                    })
                    .set_utf8(text.map(String::from))
                    // `key::Event` 跨事件复用而 `set_unshifted_codepoint` 没有清零入口：
                    // 只在有值时设置，上一键的码位会残留到本次。上游以 0 表示「未提供」
                    // （kitty 表格未命中时不猜码位、Ctrl 折叠不套用大写字母的基字母），
                    // 故缺省时显式写 0。
                    .set_unshifted_codepoint(unshifted.unwrap_or('\0'));
                let mut response = Vec::new();
                if let Err(error) = key_encoder.encode_to_vec(key_event, &mut response) {
                    log::warn!("ghostty_terminal: key encode failed: {error}");
                }
                try_send(&tx, response, "key encode response send failed");
            }
            Query::EncodePaste { data, mode, tx } => {
                // 剪贴板粘贴取活体模式 2004；send-text 的 enable/auto 按上游语义
                // 强制包裹或仅按活体状态决定，不在这里猜测客户端意图。
                // 查询失败按未启用处理但记 error：这是粘贴注入的防线，失效必须可诊断。
                let bracketed = match mode {
                    PasteMode::Bracketed => true,
                    _ => match terminal.mode(Mode::BRACKETED_PASTE) {
                        Ok(bracketed) => bracketed,
                        Err(error) => {
                            log::error!(
                                "ghostty_terminal: bracketed paste mode query failed: {error}"
                            );
                            false
                        }
                    },
                };
                if mode == PasteMode::TextAuto && !bracketed {
                    try_send(&tx, data, "paste encode response send failed");
                } else {
                    try_send(
                        &tx,
                        encode_paste_data(data, bracketed),
                        "paste encode response send failed",
                    );
                }
            }
        }
        selection_installed
    }

    /// 排空查询通道，使查询看到最新终端状态。返回真表示本批中有查询安装了选区，
    /// 调用方须按 `Command::SetSelection` 同款规则失效行缓存并重推帧。
    /// 全量文本缓存跨批次保留：网格变动由调用方置 `None`（与快照缓存同款失效时机）。
    ///
    /// `first` 是本轮等待时已从通道取出的查询（见 [`VtEvent`]）：它已离开通道，
    /// 必须在此处理，否则会被丢弃、查询方只能等到超时。
    pub(super) fn drain_queries<'term>(
        query_receiver: &flume::Receiver<Query>,
        first: Option<Query>,
        terminal: &mut Terminal<'_>,
        state: &mut CommandState,
        extractors: &mut RenderExtractors<'term>,
        query_context: &mut QueryContext<'term>,
        reset_generation: &std::sync::atomic::AtomicU64,
    ) -> bool {
        // RIS / 会话重置后搜索对象与选中命中整体失效：上游搜索索引锚在
        // 重置前的屏幕上，继续用会把旧命中画到新网格上。
        let generation = reset_generation.load(std::sync::atomic::Ordering::Acquire);
        if generation != query_context.seen_reset_generation {
            query_context.seen_reset_generation = generation;
            query_context.search = None;
            query_context.selected_search.clear();
        }
        // 先收集本批（上轮分级/预算留下的 + 本轮取走的 + 通道内至多
        // MAX_QUERIES_PER_DRAIN 条），按分级稳定排序后处理；预算外
        // 未处理的留在 pending_queries，下一轮先处理，不丢弃。
        let mut batch: Vec<Query> = query_context.pending_queries.drain(..).collect();
        if let Some(query) = first {
            batch.push(query);
        }
        while batch.len() < MAX_QUERIES_PER_DRAIN {
            match query_receiver.try_recv() {
                Ok(query) => batch.push(query),
                Err(_) => break,
            }
        }
        batch.sort_by_key(query_priority);
        let mut selection_installed = false;
        let drain_started = std::time::Instant::now();
        let mut processed = 0usize;
        for query in batch {
            // 时间预算：重查询单条即可占满数毫秒，整批全排空会堵住输出
            // 与帧发布。至少处理一条，超预算余下下一轮继续。
            if processed > 0 && drain_started.elapsed() > std::time::Duration::from_millis(4) {
                query_context.pending_queries.push_back(query);
                continue;
            }
            if query.reply_disconnected() {
                continue;
            }
            processed += 1;
            // 累积而非覆盖：同批中选区安装查询之后若跟着普通查询（如 SelectionText），
            // 普通查询返回 false 会抹掉安装信号，导致行缓存不失效、反白帧不重推。
            selection_installed |=
                Self::process_query(query, terminal, state, extractors, query_context);
        }
        selection_installed
    }

    /// 内容文本单行：逐格取上游完整字素簇（含组合记号与 ZWJ 序列），跳过空单元
    /// 与宽字符尾格，行尾去空白。
    ///
    /// 与 [`Self::read_line_text_impl`] 的区别是这里不保证列对齐：列对齐读口按
    /// 「每列一个码点」服务 Kotlin 列寻址，这里面向「这一行写了什么」，语义与
    /// 选区文本和 [`Self::build_dumped_grid`] 的消费侧一致。
    pub(crate) fn row_grapheme_text(terminal: &Terminal<'_>, row: u32) -> String {
        let cols = grid_cols(terminal);
        let mut text = String::new();
        for col in 0..cols {
            let Some(grid_ref) = Self::grid_ref_at(terminal, row, col) else {
                continue;
            };
            let mut buffer = ['\0'; 32];
            match grid_ref.graphemes(&mut buffer) {
                Ok(len) => text.extend(buffer.iter().take(len)),
                Err(libghostty_vt::error::Error::OutOfSpace { required }) => {
                    let mut grown = vec!['\0'; required];
                    if let Ok(len) = grid_ref.graphemes(&mut grown) {
                        text.extend(grown.iter().take(len));
                    }
                }
                Err(_) => {}
            }
        }
        text.trim_end().to_string()
    }

    pub(crate) fn read_all_text_row_impl(terminal: &Terminal<'_>, row: u32) -> String {
        Self::row_grapheme_text(terminal, row)
    }

    /// 单行文本，**每个网格列恰好一个字符**：codepoint 为 0 的空单元与宽字符尾格
    /// 都以空格占位。
    ///
    /// 最后一条命令的输出（OSC 133 语义标记）。
    ///
    /// 光标不在提示/输入区说明命令仍在运行：输出是提示行以下那一段（可能尚为空）。
    /// 光标已回到提示符说明命令已结束：输出是提示行上方连续的输出区，止于上一条
    /// Prompt/Continuation 行。
    ///
    /// 首个提示符之上是启动 banner 而不是任何命令的输出，返回 None；没有任何标记
    /// （未启用 shell 集成）或处于备用屏时同样返回 None，调用方据此明确报错，
    /// 而不是把整屏文本当成命令输出。
    fn last_command_output_impl(terminal: &Terminal<'_>) -> Option<String> {
        if !matches!(
            terminal.active_screen(),
            Ok(libghostty_vt::screen::Screen::Primary)
        ) {
            return None;
        }
        let total_rows = terminal.total_rows().ok()? as u32;
        let prompt_row = (0..total_rows)
            .rev()
            .find(|&row| Self::row_is_prompt(terminal, row))?;
        // 输入区里光标停在提示行上（用户正在输入）；命令运行时则停在输出里。
        if !terminal.is_cursor_at_prompt().ok()? {
            return Some(Self::rows_text(terminal, prompt_row + 1, total_rows));
        }
        let mut top = prompt_row;
        while top > 0 && !Self::row_is_prompt(terminal, top - 1) {
            top -= 1;
        }
        if top == 0 {
            return None;
        }
        Some(Self::rows_text(terminal, top, prompt_row))
    }

    /// 行是否带提示符标记（Prompt 或软换行的 Continuation）。
    fn row_is_prompt(terminal: &Terminal<'_>, row: u32) -> bool {
        Self::grid_ref_at(terminal, row, 0)
            .and_then(|grid_ref| grid_ref.row().ok())
            .and_then(|row| row.semantic_prompt().ok())
            .is_some_and(|prompt| prompt != libghostty_vt::screen::RowSemanticPrompt::None)
    }

    /// `[start, end)` 行的文本，每行一个换行，尾部空行与行尾空白裁掉。
    fn rows_text(terminal: &Terminal<'_>, start: u32, end: u32) -> String {
        let mut text = String::new();
        for row in start..end {
            text.push_str(&Self::row_grapheme_text(terminal, row));
            text.push('\n');
        }
        text.trim_end().to_string()
    }

    /// 视口文本：每行一个换行（空行也保留，保证行号与网格对齐）。
    ///
    fn viewport_text_impl(terminal: &Terminal<'_>) -> String {
        let mut text = String::new();
        let viewport_top = viewport_row(terminal);
        for row in 0..grid_rows(terminal) {
            // 空行也必须产出一个换行：调用方按行号定位，跳过会让其后每行上移。
            text.push_str(&Self::row_grapheme_text(terminal, viewport_top + row));
            text.push('\n');
        }
        text
    }

    /// 回滚区文本（绝对行 0..回滚长度）：每行一个换行，空行保留行号。
    fn scrollback_text_impl(terminal: &Terminal<'_>) -> String {
        let mut text = String::new();
        for row in 0..scrollback_len(terminal) {
            text.push_str(&Self::row_grapheme_text(terminal, row));
            text.push('\n');
        }
        text
    }

    /// Unicode 码点下标即列号（JVM 调用方须按码点而非 UTF-16 码元寻址），故供需要按列
    /// 寻址的消费方使用（选区拖动经 JNI 的 `scrollbackLine` 取行文本后按列换算）。搜索高亮不用此读口：它按列填充会把宽字符拆成「字 + 空格」，
    /// CJK 多字命中因而无法定位到整字，见 [`Self::selection_endpoint_columns`]。
    pub(crate) fn read_line_text_impl(terminal: &Terminal<'_>, row: u32) -> Option<String> {
        let cols = grid_cols(terminal);
        let mut text = String::new();
        for col in 0..cols {
            // 每个网格列必须**恰好**产出一个字符：读不到单元时若少产一个字符，
            // 其后所有列号都会左移一格，且偏移会经软换行段累加继续放大。
            let codepoint = cell_codepoint(terminal, row, col);
            match char::from_u32(codepoint) {
                Some(character) if codepoint != 0 => text.push(character),
                _ => text.push(' '),
            }
        }
        let trimmed = text.trim_end().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }
}

/// 配置调色板：取上游终端默认色与默认 256 色盘（忽略 OSC 4/10/11 覆写）。
fn configured_colors_impl(terminal: &Terminal<'_>) -> Option<String> {
    let background = match terminal.default_bg_color() {
        Ok(Some(color)) => color,
        Ok(None) => {
            log::error!("ghostty_terminal: default background color is unset");
            return None;
        }
        Err(error) => {
            log::error!("ghostty_terminal: default background color query failed: {error}");
            return None;
        }
    };
    let foreground = match terminal.default_fg_color() {
        Ok(Some(color)) => color,
        Ok(None) => {
            log::error!("ghostty_terminal: default foreground color is unset");
            return None;
        }
        Err(error) => {
            log::error!("ghostty_terminal: default foreground color query failed: {error}");
            return None;
        }
    };
    let cursor = match terminal.default_cursor_color() {
        Ok(cursor) => cursor,
        Err(error) => {
            log::error!("ghostty_terminal: default cursor color query failed: {error}");
            return None;
        }
    };
    let palette = match terminal.default_color_palette() {
        Ok(palette) => palette,
        Err(error) => {
            log::error!("ghostty_terminal: default color palette query failed: {error}");
            return None;
        }
    };
    Some(format_kitty_colors(
        background, foreground, cursor, &palette.0,
    ))
}

/// 把调色板格式化为 kitty `get-colors` 的行格式（`key #rrggbb`）。
///
/// 256 色全量输出：客户端按同名键读取，缺项会被当成未设置。
fn format_kitty_colors(
    background: libghostty_vt::color::Rgb,
    foreground: libghostty_vt::color::Rgb,
    cursor: Option<libghostty_vt::color::Rgb>,
    palette: &[libghostty_vt::color::Rgb; 256],
) -> String {
    let line = |key: &str, color: libghostty_vt::color::Rgb| {
        format!("{key} #{:02x}{:02x}{:02x}\n", color.r, color.g, color.b)
    };
    let mut out = line("background", background);
    out.push_str(&line("foreground", foreground));
    if let Some(cursor) = cursor {
        out.push_str(&line("cursor", cursor));
    }
    for (index, color) in palette.iter().enumerate() {
        out.push_str(&line(&format!("color{index}"), *color));
    }
    out
}

#[cfg(test)]
mod query_priority_tests {
    use super::{is_heavy_query, query_priority};
    use crate::terminal::ghostty_terminal::commands::Query;

    #[test]
    fn heavy_queries_rank_last() {
        let (tx, _rx) = flume::bounded(1);
        assert_eq!(query_priority(&Query::Rows(tx.clone())), 0);
        let (tx, _rx) = flume::bounded(1);
        assert!(is_heavy_query(&Query::ReadAllText(tx)));
        let (tx, _rx) = flume::bounded(1);
        assert!(!is_heavy_query(&Query::SearchViewportHighlights { tx }));
    }
}
