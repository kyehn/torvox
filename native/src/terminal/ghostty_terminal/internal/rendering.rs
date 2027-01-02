use super::{
    Arc, AtomicBool, CellData, CellSnapshot, CursorInfo, CursorStyle, DumpedGrid, FrameMailbox,
    GridSnapshot, MAX_GRAPHEME_CLUSTERS, MAX_GRAPHEME_EXTRA, Ordering, Point, PointCoordinate,
    RenderExtractors, RowCache, RunConfig, Terminal, cursor_in_viewport, grid_cols, grid_rows,
    scrollback_len, viewport_row,
};
use libghostty_vt::screen::{CellContentTag, CellWide};
use libghostty_vt::style::Underline;

use crate::terminal::ghostty_terminal::cell_flags;

/// 行级选区读取失败的限频闸门：有选区时每帧每行都可能失败，逐条 warn 会刷屏。
static ROW_SELECTION_FAILURE_LOG: crate::slow_log::CountedLogThrottle =
    crate::slow_log::CountedLogThrottle::new();

/// VT 线程每帧刷新的无锁屏幕状态镜像。
///
/// Android 输入路径在每一次触摸/滚轮事件里都要读它（决定「转发给远端」还是
/// 「滚本地回滚」），因此这些值绝不能靠查询通道获得：一次查询就要等 VT 线程
/// 从解析里抽身应答，终端正刷输出时会把 UI 线程按满一个 `QUERY_TIMEOUT_MS`。
pub(crate) struct ScreenMirrors<'a> {
    /// 备用屏（vim / less / htop）是否活动。
    pub(crate) alt_screen: &'a Arc<AtomicBool>,
    /// 鼠标上报（DECSET 1000/1002/1003）是否启用。
    pub(crate) mouse_tracking: &'a Arc<AtomicBool>,
}

// ── 帧构建 ───────────────────────────────────────────────────

impl super::GhosttyTerminal {
    /// 构建用于渲染的扁平全量 `CellData` 网格。
    ///
    /// 逐格抽取只对上游判脏的行执行，干净行整段复制 [`RowCache`] 的上一帧内容。
    /// 判脏依据是 [`RowIteration::dirty`]，它依赖跨帧复用的 [`RenderState`]——
    /// 本函数的迭代器由 [`Self::run`] 跨帧持有，且每次成功抽完后经
    /// [`Snapshot::clean`] 标记快照已消费，两者缺一则全部行恒为脏。
    ///
    /// 每帧的行数据全部读出后才 `clean`：上游要求整帧渲染完成后才可清脏，
    /// 提前标记会让本帧尚未读完的行被下一帧当作干净行复用。
    ///
    /// 跳过干净快照（网格级）由 `snapshot_needs_rebuild` 在上层完成，与行级判定
    /// 是同一决策的两层：网格未变时本函数根本不执行。
    pub(crate) fn build_cell_data<'alloc>(
        terminal: &Terminal<'_>,
        default_foreground: [f32; 4],
        default_background: [f32; 4],
        mirrors: &ScreenMirrors<'_>,
        extractors: &mut RenderExtractors<'alloc>,
    ) -> Option<(Arc<Vec<CellData>>, CursorInfo, bool)> {
        // VT 线程每推一帧就同步这个无锁的备用屏镜像。Android 输入路径在每次
        // 触摸滚动时无锁读取它，以决定手势是否转发给远端
        // （Haven 研究：altScreen 滚轮消费）。
        mirrors.alt_screen.store(
            terminal
                .active_screen()
                .is_ok_and(|screen| screen == libghostty_vt::screen::Screen::Alternate),
            Ordering::Release,
        );
        // 鼠标上报开关同样每帧镜像：输入路径（触摸拖动、外接滚轮）每次事件都要
        // 决定「转发给远端还是滚本地回滚」，走查询通道会把 UI 线程钉在 VT 线程
        // 的一次应答上；读原子量是纯本地判断。
        mirrors.mouse_tracking.store(
            terminal.is_mouse_tracking().unwrap_or(false),
            Ordering::Release,
        );
        let rows = grid_rows(terminal);
        let cols = grid_cols(terminal);
        let size = (rows * cols) as usize;

        // 计数句柄须在 `parts()` 的独占借用之前取一份副本：`extractors` 在整个
        // 抽取期间已被可变借用，此处再借即冲突。句柄内部是 `Arc`，副本共享
        // 同一组原子量。
        #[cfg(test)]
        let cache_stats = extractors.cache_stats.clone();
        // 只在本帧消费：平移量描述的是「上一帧缓存 → 本帧网格」的关系，
        // 一旦本帧抽取失败或内容另有变更，后续帧不得继续套用。
        let scroll_shift = extractors.take_scroll_shift();
        // 已处理的滚动请求序号随本帧回传：须在 `parts()` 独占借用之前取值。
        let scroll_request_id = extractors.scroll_request_id;
        let (render_state, row_iter, cell_iter, _image_iter, row_cache) = extractors.parts();

        let snapshot = match render_state.update(terminal) {
            Ok(render_snapshot) => render_snapshot,
            Err(update_error) => {
                log::error!("build_cell_data: render_state.update failed: {update_error}");
                row_cache.invalidate();
                return None;
            }
        };

        let mut row_iter_impl = match row_iter.update(&snapshot) {
            Ok(row_iterator) => row_iterator,
            Err(row_error) => {
                log::error!("build_cell_data: row_iter.update failed: {row_error}");
                row_cache.invalidate();
                return None;
            }
        };

        // 缓存行数与网格不一致（尺寸变更/重置/首次抽取）时不可复用：
        // 区间按行数划分，错位复用会把别行的内容写进本行。
        // 旧帧缓冲经 `take_previous` 移出后即由本帧输出重建，故不留悬空副本。
        let reusable_rows = row_cache.covers(rows);
        let (previous_cells, previous_ranges) = if reusable_rows {
            row_cache.take_previous()
        } else {
            (Arc::new(Vec::new()), Vec::new())
        };
        // 纯视口滚动：上一帧的每一行内容整体上下移动，平移缓存即可复用，
        // 只需逐格抽取露出的 |delta| 行。没有这一步时每次滚轮事件都会
        // 重走全网格（真机 24×80 约 58ms/帧），滚动明显卡顿。
        // 只记平移量与逐行复用标记：干净行在下面从上一帧源行直接拷进
        // 本帧输出并改行号，不先物化一份平移副本（每行少一次整行拷贝）。
        let shifted_clean = if reusable_rows
            && let Some(delta) = scroll_shift
            && delta != 0
        {
            Some((delta, RowCache::shift_reusable(delta, rows)))
        } else {
            None
        };
        let mut data = Vec::with_capacity(size);
        // 每行终点的行边界：逐行拼接时顺手记下，故不变量「边界覆盖整帧」由构造保证。
        let mut row_ends: Vec<usize> = Vec::with_capacity(rows as usize);
        // 本帧内容与上一帧是否逐字节相同：抽取路径顺手判定，供帧发布去重使用。
        // 无可比基线（缓存不可复用）或视口整体平移时一律判「变」。
        let mut content_changed = !reusable_rows || shifted_clean.is_some();
        // 本帧重抽过的行（保守脏行掩码）：渲染侧据此只比较「可能变了」的行，
        // 不必再整帧逐字节比对（24×80 实测 48.6µs/帧）。
        //
        // 视口整体平移时**全部**行都要标脏：平移后的行只是换了行号，内容逐字节
        // 与上一帧同位置的行不同——只标「露出行」会让渲染侧沿用旧实例，屏幕不滚动。
        let mut changed_rows: u64 = if shifted_clean.is_some() { u64::MAX } else { 0 };
        let mut current_row = 0u32;
        let mut extraction_complete = true;
        // 组合记号码位的复用缓冲，避免每单元一次堆分配。
        // 脏行单元直接写进本帧输出尾部（见 `row_start`），不再经行缓冲
        // 中转拷贝一遍（60B/单元）。
        let mut grapheme_buffer = ['\0'; MAX_GRAPHEME_CLUSTERS];
        // 本次抽取的行级分流结果，仅测试读取；生产构建不声明，零开销。
        #[cfg(test)]
        let (mut reused_rows, mut extracted_rows) = (0u64, 0u64);
        // 无选区时跳过每行一次 selection FFI。读失败按「无选区」作答并出声：
        // 若真读成 false 而终端确有选区，本帧的反白会整帧消失且无处可查。
        let selection_active = match terminal.selection() {
            Ok(selected) => selected.is_some(),
            Err(error) => {
                log::error!("build_cell_data: selection query failed: {error}");
                false
            }
        };

        while let Some(row) = row_iter_impl.next() {
            // 行数校验：迭代器给出行数多于网格行数时整帧作废——继续
            // 处理会让平移复用标记越界索引、行边界与网格错位。少于
            // 网格行数在循环后统一校验（半张网格不得发布）。
            if current_row >= rows {
                log::error!(
                    "build_cell_data: row iterator yielded more than {rows} rows — frame dropped"
                );
                extraction_complete = false;
                break;
            }
            // 行级脏判定：缓存不可复用（尺寸变更/首次）时全部行逐格抽取；
            // 上游报该行干净时整段复制上一帧该行——内容逐字节相同，省下
            // 一次逐单元 FFI 往返。判读失败按「脏」处理：宁可多抽，
            // 不可拿可能失配的缓存冒充本帧内容。
            let row_dirty = match &shifted_clean {
                // 平移帧：缓存命中行内容就是本帧该行（整体移动），直接复用；
                // 露出行没有旧内容，必须逐格抽取，不能再问上游脏标记——
                // 上游只报告内容变化，不报告视口移动。
                Some((_, clean)) => !clean[current_row as usize],
                None => {
                    !reusable_rows
                        || match row.dirty() {
                            Ok(dirty) => dirty,
                            Err(error) => {
                                log::warn!("build_cell_data: row dirty query failed: {error}");
                                true
                            }
                        }
                }
            };
            if !row_dirty {
                // 平移帧的源行是上一帧的 `current_row + delta` 行：直接
                // 拷进输出并改行号（旧内容与帧邮箱共享，不可就地改写）。
                let (source_row, rewrite_row) = match &shifted_clean {
                    Some((delta, _)) => ((current_row as isize + delta) as u32, true),
                    None => (current_row, false),
                };
                let row_start = data.len();
                data.extend_from_slice(RowCache::row_slice(
                    &previous_cells,
                    &previous_ranges,
                    source_row,
                ));
                if rewrite_row {
                    for cell in &mut data[row_start..] {
                        cell.row = current_row;
                    }
                }
                // 行边界两条分支都要记：漏记会让本行在下一帧被当成空区间。
                row_ends.push(data.len());
                #[cfg(test)]
                {
                    reused_rows += 1;
                }
                current_row += 1;
                continue;
            }
            if current_row < u64::BITS {
                changed_rows |= 1 << current_row;
            }
            #[cfg(test)]
            {
                extracted_rows += 1;
            }

            // 行级选区范围（无选区时为 None）：每行一次 FFI，避免逐单元格查询。
            // 读失败按「无选区」作答但必须出声：静默会让该行反白整行消失而无处可查。
            let row_selection = if selection_active {
                match row.selection() {
                    Ok(selection) => selection,
                    Err(error) => {
                        if let Some(failures) = ROW_SELECTION_FAILURE_LOG.record() {
                            log::warn!(
                                "build_cell_data: row selection query failed {failures} times in window: {error}"
                            );
                        }
                        None
                    }
                }
            } else {
                None
            };

            // 本行单元直接追加到帧输出尾部；行起点供去重比较切片。
            let row_start = data.len();
            let mut current_col = 0u32;
            // CellRun 式逐行样式缓存（termlib CellRun.kt）：共享同一 style_id 的
            // 连续单元只解析一次 style/前景/背景；扁平 CellData 输出不变，
            // 但该 run 内跳过了逐单元的 FFI 调用（style/前景/背景）。
            let mut cached_style_id: Option<libghostty_vt::style::Id> = None;
            let mut cached_foreground = default_foreground;
            let mut cached_background = default_background;
            let mut cached_underline = default_foreground;
            let mut cached_flags = 0u32;
            // 组合簇附加码位：绝大多数单元没有组合簇，这份数组跨单元复用，
            // 只在组合簇单元写入，写完复位（省掉每单元清零 7 个 u32）。
            let mut grapheme_extra = [0u32; MAX_GRAPHEME_EXTRA];

            // 单元迭代器只在样式解析与组合簇附加码位处用到：上游的样式、颜色、
            // 组合簇都以「当前列」为口径，用前先定位到目标列。
            let mut cell_iter_impl = match cell_iter.update(row) {
                Ok(ci) => ci,
                Err(error) => {
                    log::warn!("build_cell_data: cell_iter.update failed: {error}");
                    // 该行已不完整，不得以缓存版本冒充：整帧作废并清空缓存。
                    row_cache.invalidate();
                    extraction_complete = false;
                    break;
                }
            };

            // 整行批量取原始单元：一次 FFI 拿到该行全部单元，取代「逐单元
            // `next()` + 逐单元 `raw_cell()`」两趟往返——上游 `cells_raw` 明确
            // 是逐单元取值的批量等价物。
            match row.cells_raw() {
                Ok(raw_cells) => {
                    for (column, raw) in raw_cells.enumerate() {
                        let style_id = raw.style_id().ok();
                        let wide = raw.wide().unwrap_or(CellWide::Narrow);
                        // 单元占用的列数：`None` 是 spacer（宽字符的尾/头格），
                        // 它不产出 `CellData`，两列已由宽字符本身消耗。
                        let width = Self::cell_columns(wide);

                        let (_style, foreground, background, underline_color, flags) = if style_id
                            .is_some()
                            && style_id == cached_style_id
                        {
                            // 同一样式 run：复用已缓存的解析颜色。
                            (
                                None,
                                cached_foreground,
                                cached_background,
                                cached_underline,
                                cached_flags,
                            )
                        } else {
                            // 样式变了：把单元迭代器定位到本格再取样式与颜色。
                            let style = cell_iter_impl
                                .select(column as u16)
                                .and_then(|()| cell_iter_impl.style());
                            match style {
                                Ok(style) => {
                                    let foreground = Self::cell_color(
                                        cell_iter_impl.fg_color(),
                                        default_foreground,
                                    );
                                    let background = Self::cell_color(
                                        cell_iter_impl.bg_color(),
                                        default_background,
                                    );
                                    let underline = Self::resolve_style_color(
                                        terminal,
                                        style.underline_color,
                                        foreground,
                                    );
                                    let style_flags = Self::pack_style_flags(&style);
                                    cached_style_id = style_id;
                                    cached_foreground = foreground;
                                    cached_background = background;
                                    cached_underline = underline;
                                    cached_flags = style_flags;
                                    (Some(style), foreground, background, underline, style_flags)
                                }
                                Err(error) => {
                                    // 样式读不出：该格按空白推进，但宽度仍要照真实
                                    // 值——宽字符（中日韩）按 1 列推进会让本行其后
                                    // 每一个单元的 `col` 左移一格，且行长度不再等于
                                    // cols。spacer（None）：两列已由宽字符本身消耗。
                                    log::warn!("build_cell_data: cell style read failed: {error}");
                                    if let Some(width) = width {
                                        Self::push_blank_cell(
                                            &mut data,
                                            default_foreground,
                                            default_background,
                                            current_row,
                                            current_col,
                                            width,
                                        );
                                        current_col += width;
                                    }
                                    continue;
                                }
                            }
                        };

                        // 跳过 Ghostty 为宽字符发出的 spacer 单元（SpacerTail、SpacerHead）。
                        // 它们没有内容，若照常推进会让 `current_col` 错位，
                        // 导致其后所有单元右移一列。
                        // spacer 单元不产出 CellData 条目。
                        // `current_col` 保持不变——两列已由宽字符本身消耗。
                        let Some(width) = width else {
                            continue;
                        };

                        let codepoint = raw.codepoint().unwrap_or('\0');

                        // 组合簇：只有标记为组合簇成员的单元才有附加码位；其余单元
                        // 取簇只会得到基础码位本身——跳过这次 FFI 往返。
                        let mut grapheme_cluster = false;
                        if raw.content_tag().unwrap_or(CellContentTag::Codepoint)
                            == CellContentTag::CodepointGrapheme
                        {
                            grapheme_cluster = true;
                            // 复用调用方缓冲：上游 `graphemes()` 每次调用都新建 `Vec<char>`，
                            // 全屏重绘即每帧约 1920 次堆分配（实测整屏帧 1029 次/帧）。
                            // `graphemes_buf` 写入调用方缓冲；空间不足时按上游约定保留前
                            // `cap` 个码位，与旧的「取前 MAX_GRAPHEME_EXTRA 个附加码位」
                            // 截断语义一致。
                            match cell_iter_impl.select(column as u16) {
                                Ok(()) => {
                                    grapheme_buffer.fill('\0');
                                    match cell_iter_impl.graphemes_buf(&mut grapheme_buffer) {
                                        Ok(())
                                        | Err(libghostty_vt::error::Error::OutOfSpace { .. }) => {
                                            for (grapheme_index, &codepoint) in grapheme_buffer
                                                .iter()
                                                .enumerate()
                                                .skip(1)
                                                .take(MAX_GRAPHEME_EXTRA)
                                            {
                                                grapheme_extra[grapheme_index - 1] =
                                                    codepoint as u32;
                                            }
                                        }
                                        Err(_) => {}
                                    }
                                }
                                Err(error) => {
                                    log::warn!(
                                        "build_cell_data: grapheme cell select failed: {error}"
                                    );
                                }
                            }
                        }

                        // 终端持有选区的行内反白（经典反白：前景背景互换，与覆盖层旧语义一致）。
                        // 未显式设置 SGR 58 时下划线色跟随反白后的前景，保证选中文本的下划线
                        // 仍可见；显式下划线色是程序的选择（可以与前景同色），反白不得覆盖。
                        let selected = row_selection.as_ref().is_some_and(|range| {
                            let col = current_col as u16;
                            col >= range.start_x && col <= range.end_x
                        });
                        let (foreground, background) = if selected {
                            (background, foreground)
                        } else {
                            (foreground, background)
                        };
                        let underline_color = if selected
                            && (flags >> cell_flags::UNDERLINE_COLOR_EXPLICIT) & 1 == 0
                        {
                            foreground
                        } else {
                            underline_color
                        };

                        data.push(CellData {
                            codepoint: u32::from(codepoint),
                            width,
                            grapheme_extra,
                            foreground: super::super::pack_cell_color(foreground),
                            background: super::super::pack_cell_color(background),
                            underline_color: super::super::pack_cell_color(underline_color),
                            flags: if selected {
                                flags | (1 << cell_flags::SELECTED)
                            } else {
                                flags
                            },
                            row: current_row,
                            col: current_col,
                        });
                        current_col += width;
                        if grapheme_cluster {
                            // 复位：下一个单元若不是组合簇，直接复用这份全零数组。
                            grapheme_extra.fill(0);
                        }
                    }
                }
                Err(error) => {
                    // 该行原始单元读不出：连宽度都无从得知，只能整行按空白推进——
                    // 这是该失败路径的固有上限（同逐单元读失败时的降级口径）。
                    log::warn!("build_cell_data: row cells_raw failed: {error}");
                    for _ in 0..cols {
                        Self::push_blank_cell(
                            &mut data,
                            default_foreground,
                            default_background,
                            current_row,
                            current_col,
                            1,
                        );
                        current_col += 1;
                    }
                }
            }
            // 内容去重只比本帧重抽过的行：干净行逐字节来自上一帧缓存，无需再验。
            // 此前在 `push_cell_data` 里做整屏 memcmp（24×80 约 184KB），实测
            // 51µs/帧——比重建一帧（约 8µs）还贵 6 倍，且是纯浪费。
            if !content_changed {
                let previous_row =
                    RowCache::row_slice(&previous_cells, &previous_ranges, current_row);
                #[cfg(test)]
                cache_stats.record_dedup_compare(
                    ((data.len() - row_start) * std::mem::size_of::<CellData>()) as u64,
                );
                if bytemuck::cast_slice::<CellData, u8>(previous_row)
                    != bytemuck::cast_slice::<CellData, u8>(&data[row_start..])
                {
                    content_changed = true;
                }
            }
            row_ends.push(data.len());
            current_row += 1;
        }
        // 行迭代在此自然结束：它持有 `RowIterator` 的可变借用与快照的共享借用，
        // 而后续的 `Snapshot::clean` 与读光标都只取 `&self`，两者不冲突——
        // 无需提前 drop（`RowIteration` 不实现 `Drop`，显式 drop 只延长借用而无作用）。

        // 抽取中断或行数与网格不一致：该帧网格不完整，不得把半张
        // 网格推给渲染线程，也不留作缓存（行边界按网格行数划分，
        // 缺行补空区间只会让下一帧把空行当干净行复用）。
        if !extraction_complete || current_row != rows {
            if extraction_complete {
                log::error!(
                    "build_cell_data: row iterator yielded {current_row} of {rows} rows — frame dropped"
                );
            }
            row_cache.invalidate();
            return None;
        }

        // 本帧完整后才刷新缓存与标记快照已消费：
        // · 缓存按 `build_row_ranges_into` 的行边界划分，行数与内容不符即无法复用；
        // · 上游要求整帧完成后才可 `clean`，提前标记会让下一帧误判未读出的行为干净。
        //
        // 缓存只存一份共享引用（不拷贝整网格）：下一帧据此少走 22 行的逐单元 FFI
        // 往返（实测同一 `RenderState` 跨帧复用时，改一行只判脏该行与末行）。
        // 行边界：由逐行终点还原成区间（起点是上一行的终点）。
        let mut range_start = 0usize;
        let ranges: Vec<std::ops::Range<usize>> = row_ends
            .into_iter()
            .map(|end| {
                let range = range_start..end;
                range_start = end;
                range
            })
            .collect();
        let frame = Arc::new(data);
        row_cache.store(&frame, ranges, rows);
        if let Err(clean_error) = snapshot.clean() {
            log::warn!("build_cell_data: snapshot clean failed: {clean_error}");
        }
        #[cfg(test)]
        cache_stats.record(reused_rows, extracted_rows);

        let cursor_style = Self::cursor_style_from_snapshot(&snapshot);
        // 光标取视口相对坐标：口径与判据见 [cursor_in_viewport]。
        let (cursor_row, cursor_col, cursor_at_wide_tail, cursor_visible) =
            cursor_in_viewport(&snapshot);
        Some((
            frame,
            CursorInfo {
                row: cursor_row,
                col: cursor_col,
                at_wide_tail: cursor_at_wide_tail,
                visible: cursor_visible,
                style: cursor_style,
                scrollback_length: scrollback_len(terminal),
                viewport_row: viewport_row(terminal),
                scroll_request_id,
                rows,
                cols,
                kitty_generation: terminal
                    .kitty_graphics()
                    .ok()
                    .and_then(|graphics| graphics.generation().ok())
                    .unwrap_or(0),
                kitty_placement_generation: snapshot.image_placements_generation().unwrap_or(0),
                // 帧序号由推进入口赋值（它才知道这是第几次推送）。
                frame_seq: 0,
                changed_rows: if rows > u64::BITS {
                    u64::MAX
                } else {
                    changed_rows
                },
            },
            content_changed,
        ))
    }

    /// 把样式属性打包成与 `cell.wgsl` 着色器布局一致的位掩码：
    /// 第 0 位=bold、1=italic、2=reverse、3=underline、
    /// 4=`blink`、5=`strikethrough`、6=`overline`、7=`dim`、8=`double_underline`、
    /// 9=`conceal`、12=波浪、13=点状、14=虚线下划线
    /// （blink 会带上，着色器忽略它；conceal 由单元构建器消费）。
    pub(crate) fn pack_style_flags(style: &libghostty_vt::style::Style) -> u32 {
        let mut flags = 0u32;
        if style.bold {
            flags |= 1 << cell_flags::BOLD;
        }
        if style.italic {
            flags |= 1 << cell_flags::ITALIC;
        }
        if style.inverse {
            flags |= 1 << cell_flags::REVERSE;
        }
        if style.blink {
            flags |= 1 << cell_flags::BLINK;
        }
        if style.underline != Underline::None {
            flags |= 1 << cell_flags::UNDERLINE;
        }
        if style.strikethrough {
            flags |= 1 << cell_flags::STRIKETHROUGH;
        }
        if style.overline {
            flags |= 1 << cell_flags::OVERLINE;
        }
        if style.faint {
            flags |= 1 << cell_flags::FAINT;
        }
        match style.underline {
            Underline::Double => flags |= 1 << cell_flags::DOUBLE_UNDERLINE,
            Underline::Curly => flags |= 1 << cell_flags::CURLY_UNDERLINE,
            Underline::Dotted => flags |= 1 << cell_flags::DOTTED_UNDERLINE,
            Underline::Dashed => flags |= 1 << cell_flags::DASHED_UNDERLINE,
            Underline::None | Underline::Single => {}
            // 上游新增的未知样式按单下划线绘制（UNDERLINE 位已置）。
            _ => {}
        }
        if style.invisible {
            flags |= 1 << cell_flags::CONCEAL;
        }
        // 显式 SGR 58 与「未设置、沿用前景」必须可区分：二者颜色可以恰好相等。
        if style.underline_color != libghostty_vt::style::StyleColor::None {
            flags |= 1 << cell_flags::UNDERLINE_COLOR_EXPLICIT;
        }
        flags
    }

    pub(crate) fn build_snapshot<'alloc>(
        terminal: &Terminal<'_>,
        default_foreground: [f32; 4],
        default_background: [f32; 4],
        extractors: &mut RenderExtractors<'alloc>,
    ) -> GridSnapshot {
        let rows = grid_rows(terminal);
        let cols = grid_cols(terminal);
        let size = (rows * cols) as usize;
        let mut cells = Vec::with_capacity(size);

        // 与 build_cell_data 共用同一套 RenderState/迭代器：终端脏位是全局的，
        // 由 RenderState::update 消费；独立实例会把同一批写入的脏位吃掉，使
        // 随后的 build_cell_data 收不到变化而沿用旧行缓存。快照抽取后不 clean，
        // 脏行留给 cell-data 帧重抽并更新行缓存。
        let (render_state, row_iter, cell_iter, _image_iter, row_cache) = extractors.parts();

        let snapshot = match render_state.update(terminal) {
            Ok(render_snapshot) => render_snapshot,
            Err(update_error) => {
                log::error!("build_snapshot: render_state.update failed: {update_error}");
                row_cache.invalidate();
                return GridSnapshot::fallback(rows, cols);
            }
        };

        let mut row_iter_impl = match row_iter.update(&snapshot) {
            Ok(row_iterator) => row_iterator,
            Err(row_error) => {
                log::error!("build_snapshot: row_iter.update failed: {row_error}");
                row_cache.invalidate();
                return GridSnapshot::fallback(rows, cols);
            }
        };

        // ── CellIterator 循环 ──
        // 先用 RowIterator 遍历全部可见行，再用 CellIterator 遍历每行的
        // 全部单元。取代了逐单元的 grid_ref。
        // 空白单元：抽取失败处的占位。快照按网格索引取单元，缺一格就会让其后所有
        // 行错位，故任何缺格都补在这里，绝不让行短掉。
        let blank_cell = || CellSnapshot {
            foreground: default_foreground,
            background: default_background,
            ..CellSnapshot::default()
        };

        while let Some(row) = row_iter_impl.next() {
            let row_start = cells.len();
            let mut cell_iter_impl = match cell_iter.update(row) {
                Ok(cell_iterator) => cell_iterator,
                Err(error) => {
                    // 逐行失败只丢这一行：后面的行仍要读出，故不用 break 丢弃整屏。
                    log::warn!("build_snapshot: cell_iter.update failed: {error}");
                    cells.resize(row_start + cols as usize, blank_cell());
                    continue;
                }
            };

            while let Some(cell) = cell_iter_impl.next() {
                let raw = match cell.raw_cell() {
                    Ok(raw_cell) => raw_cell,
                    Err(error) => {
                        log::warn!("build_snapshot: raw_cell failed: {error}");
                        cells.push(blank_cell());
                        continue;
                    }
                };

                let style = match cell.style() {
                    Ok(cell_style) => cell_style,
                    Err(error) => {
                        log::warn!("build_snapshot: cell style failed: {error}");
                        cells.push(blank_cell());
                        continue;
                    }
                };

                let codepoint = raw.codepoint().unwrap_or('\0');

                // 快照路径保留占位：与 CellData 跳过 Spacer 不同，快照按网格索引逐格存放，宽字符占位格须保留 width=1 条目以对齐行列。仅测试行使。
                let width = match raw.wide() {
                    Ok(libghostty_vt::screen::CellWide::Wide) => 2,
                    _ => 1,
                };

                let graphemes: Vec<u32> = match cell.graphemes() {
                    Ok(grapheme_slice) if grapheme_slice.len() <= MAX_GRAPHEME_CLUSTERS => {
                        grapheme_slice
                            .iter()
                            .map(|&codepoint| codepoint as u32)
                            .collect()
                    }
                    Ok(grapheme_slice) => grapheme_slice
                        .iter()
                        .take(MAX_GRAPHEME_CLUSTERS)
                        .map(|&codepoint| codepoint as u32)
                        .collect(),
                    Err(_) => vec![u32::from(codepoint)],
                };

                let foreground = Self::cell_color(cell.fg_color(), default_foreground);
                let background = Self::cell_color(cell.bg_color(), default_background);
                let underline_color =
                    Self::resolve_style_color(terminal, style.underline_color, foreground);

                cells.push(CellSnapshot {
                    codepoint: u32::from(codepoint),
                    graphemes,
                    foreground,
                    background,
                    underline_color,
                    bold: style.bold,
                    dim: style.faint,
                    italic: style.italic,
                    underline: style.underline != Underline::None,
                    reverse: style.inverse,
                    strikethrough: style.strikethrough,
                    blink: style.blink,
                    hidden: style.invisible,
                    overline: style.overline,
                    double_underline: style.underline == Underline::Double,
                    width,
                });
            }
            // 单行取不满：补齐本行，否则其后每一行都按错误列号取单元。
            if cells.len() - row_start != cols as usize {
                log::warn!(
                    "build_snapshot: 行单元数 {} 与 cols={cols} 不符，按空白补齐",
                    cells.len() - row_start
                );
                cells.resize(row_start + cols as usize, blank_cell());
            }
        }

        // 视口相对的光标坐标（与按视口行存放的单元行一致）：口径见 [cursor_in_viewport]。
        let (cursor_row, cursor_col, _, cursor_visible) = cursor_in_viewport(&snapshot);

        // 行迭代提前结束时补齐缺行，多出的单元截断：`cells` 必须恰为 rows×cols，
        // 否则按网格索引取单元会越界或错位（行内缺格已在上方补齐）。
        if cells.len() != size {
            log::error!(
                "build_snapshot: extracted {} cells, expected {size}",
                cells.len()
            );
            cells.resize(size, blank_cell());
        }

        let dirty = vec![true; (rows as usize) * (cols as usize)];

        GridSnapshot {
            rows,
            cols,
            cursor_row,
            cursor_col,
            cursor_visible,
            cursor_style: Self::cursor_style_from_snapshot(&snapshot),
            cells,
            dirty,

            // 标题读失败不静默留空：会话列表会把该会话显示成无名，而空标题与
            // 「应用本来就没设标题」不可区分。
            title: match terminal.title() {
                Ok(title) => String::from_utf8_lossy(title).into_owned(),
                Err(error) => {
                    log::error!("ghostty_terminal: title query failed: {error}");
                    String::new()
                }
            },
            scrollback_length: scrollback_len(terminal),
        }
    }

    pub(crate) fn apply_style_to_snapshot(
        data: &mut CellSnapshot,
        style: &libghostty_vt::style::Style,
        terminal: &Terminal<'_>,
        default_foreground: [f32; 4],
        default_background: [f32; 4],
    ) {
        data.foreground = Self::resolve_style_color(terminal, style.fg_color, default_foreground);
        data.background = Self::resolve_style_color(terminal, style.bg_color, default_background);
        // SGR 58 下划线色：未设置时回退到解析后的前景（着色器旧 `deco = foreground` 语义）。
        data.underline_color =
            Self::resolve_style_color(terminal, style.underline_color, data.foreground);
        data.bold = style.bold;
        data.dim = style.faint;
        data.italic = style.italic;
        data.strikethrough = style.strikethrough;
        data.overline = style.overline;
        data.blink = style.blink;
        data.hidden = style.invisible;
        data.underline = style.underline != Underline::None;
        data.double_underline = style.underline == Underline::Double;
        data.reverse = style.inverse;
    }

    /// `default_foreground`/`default_background` 必须与渲染路径
    /// [`Self::build_cell_data`] 收到的是同一对值（由 run 循环经 [`RunConfig`] 初始化、
    /// 经 `SetTheme` 更新）。转储是渲染的对照物：若这里另行从终端反查默认色，两条路径
    /// 一旦分歧，测试就会对着与 GPU 不同的颜色下断言。不设兜底——主题由构造参数给定，
    /// 不存在"查不到"。
    pub(crate) fn build_dumped_grid(
        terminal: &Terminal<'_>,
        default_foreground: [f32; 4],
        default_background: [f32; 4],
    ) -> DumpedGrid {
        let rows = grid_rows(terminal);
        let cols = grid_cols(terminal);
        let scrollback_rows = scrollback_len(terminal);

        let snapshot_at = |point: Point| {
            let mut data = CellSnapshot::default();
            if let Ok(point) = terminal.grid_ref(point) {
                if let Ok(cell) = point.cell() {
                    data.codepoint = u32::from(cell.codepoint().unwrap_or('\0'));
                    data.width = match cell.wide() {
                        Ok(libghostty_vt::screen::CellWide::Wide) => 2,
                        _ => 1,
                    };
                }
                let mut grapheme_buffer = ['\0'; 32];
                match point.graphemes(&mut grapheme_buffer) {
                    Ok(len) => {
                        data.graphemes = grapheme_buffer[..len]
                            .iter()
                            .map(|&codepoint| codepoint as u32)
                            .collect();
                    }
                    Err(libghostty_vt::error::Error::OutOfSpace { required }) => {
                        let mut grown = vec!['\0'; required];
                        if let Ok(len) = point.graphemes(&mut grown) {
                            data.graphemes = grown[..len].iter().map(|&c| c as u32).collect();
                        }
                    }
                    Err(_) => {}
                }
                if let Ok(style) = point.style() {
                    Self::apply_style_to_snapshot(
                        &mut data,
                        &style,
                        terminal,
                        default_foreground,
                        default_background,
                    );
                }
            }
            data
        };

        let mut visible = Vec::with_capacity((rows * cols) as usize);
        for row in 0..rows {
            for col in 0..cols {
                visible.push(snapshot_at(Point::Viewport(PointCoordinate {
                    x: col as u16,
                    y: row,
                })));
            }
        }

        let mut scrollback = Vec::with_capacity(scrollback_rows as usize);
        for scrollback_row in 0..scrollback_rows {
            let mut row_cells = Vec::with_capacity(cols as usize);
            for col in 0..cols {
                row_cells.push(snapshot_at(Point::History(PointCoordinate {
                    x: col as u16,
                    y: scrollback_row,
                })));
            }
            scrollback.push(row_cells);
        }

        DumpedGrid {
            rows,
            cols,
            visible,
            scrollback,
        }
    }

    /// 向行数据推入空白（码点 0）单元。用于原始 ghostty 数据或样式
    /// 无法解析的单元。
    pub(crate) fn push_blank_cell(
        data: &mut Vec<CellData>,
        default_foreground: [f32; 4],
        default_background: [f32; 4],
        row: u32,
        col: u32,
        width: u32,
    ) {
        data.push(CellData {
            codepoint: 0,
            width,
            grapheme_extra: [0; MAX_GRAPHEME_EXTRA],
            foreground: super::super::pack_cell_color(default_foreground),
            background: super::super::pack_cell_color(default_background),
            underline_color: super::super::pack_cell_color(default_foreground),
            flags: 0,
            row,
            col,
        });
    }

    /// 单元占用的列数：`None` 表示 spacer 单元（宽字符的尾/头格），
    /// 它不产出 `CellData`，两列已由宽字符本身消耗。
    pub(crate) fn cell_columns(wide: CellWide) -> Option<u32> {
        match wide {
            CellWide::Wide => Some(2),
            CellWide::SpacerTail | CellWide::SpacerHead => None,
            CellWide::Narrow => Some(1),
        }
    }

    /// 把 ghostty 光标可视样式映射为应用层光标样式。
    /// 空心块暂时按实心块渲染（细分形状留待以后）。
    /// 上游将来新增的未知样式回退为块：光标必须始终画出点什么
    /// （DESIGN 的极端崩溃不适用于每帧可见元素）。
    pub(crate) fn cursor_style_from_snapshot(
        snapshot: &libghostty_vt::render::Snapshot<'_, '_>,
    ) -> CursorStyle {
        use libghostty_vt::terminal::CursorStyle as UpstreamCursorStyle;
        match snapshot.cursor_visual_style() {
            Ok(UpstreamCursorStyle::Bar) => CursorStyle::Bar,
            Ok(UpstreamCursorStyle::Underline) => CursorStyle::Underline,
            _ => CursorStyle::Block,
        }
    }

    /// 把单元颜色解析为 `[r, g, b, 1.0]` 浮点值；FFI 报错或颜色透明时
    /// 回退到单元默认值。
    pub(crate) fn cell_color(
        color: Result<Option<libghostty_vt::color::Rgb>, libghostty_vt::error::Error>,
        default: [f32; 4],
    ) -> [f32; 4] {
        match color {
            Ok(Some(rgb)) => Self::color_to_float(rgb),
            _ => default,
        }
    }

    /// 按当前终端状态重建 `CellData` 并推给渲染线程的帧邮箱。
    /// Write/SetTheme/Resize/ScrollViewport 共用的帧推送块只有这一个调用点。
    /// [`Self::push_cell_data`] 的薄封装，补齐各命令处理器共用的
    /// 标准 config/状态接线。
    pub(crate) fn refresh_cell_data<'alloc>(
        config: &RunConfig,
        terminal: &libghostty_vt::terminal::Terminal<'_>,
        default_foreground: [f32; 4],
        default_background: [f32; 4],
        last_push: &mut Option<super::FramePushState>,
        extractors: &mut RenderExtractors<'alloc>,
    ) {
        Self::push_cell_data(
            &config.cell_data_mailbox,
            config.frame_wake.as_ref(),
            &ScreenMirrors {
                alt_screen: &config.alt_screen_active,
                mouse_tracking: &config.mouse_tracking_active,
            },
            terminal,
            default_foreground,
            default_background,
            last_push,
            extractors,
        );
    }

    /// 重建一份 cell-data 快照并存入帧邮箱（只留最新一帧）。
    pub(crate) fn push_cell_data<'alloc>(
        cell_data_mailbox: &FrameMailbox,
        frame_wake: Option<&crate::terminal::session::OutputWake>,
        mirrors: &ScreenMirrors<'_>,
        terminal: &Terminal<'_>,
        default_foreground: [f32; 4],
        default_background: [f32; 4],
        last_push: &mut Option<super::FramePushState>,
        extractors: &mut RenderExtractors<'alloc>,
    ) {
        if let Some((frame, cursor, content_changed)) = Self::build_cell_data(
            terminal,
            default_foreground,
            default_background,
            mirrors,
            extractors,
        ) {
            // 自上次推送以来什么都没变时跳过发送：循环定时器（50ms 空闲唤醒）
            // 会在终端毫无活动时重跑这条路径，而渲染线程把收到的每批都当作
            // 新数据 → 每帧全量重绘。
            //
            // 「内容变没变」由抽取路径在重建时顺手判定：只有本帧重抽过的行才可能
            // 与上一帧不同，干净行逐字节来自上一帧缓存。此前在这里做整屏 memcmp
            // （24×80 约 184KB），实测 51µs/帧——比重建一帧（约 8µs）还贵 6 倍，
            // 而且光标不动时必然跑满全程。
            let unchanged = !content_changed
                && last_push
                    .as_ref()
                    .is_some_and(|state| state.cursor.same_presentation(&cursor));
            // 未推送的构建也要把脏行并进待推掩码：渲染侧的基线是最后推出去的那帧。
            let pending_changed =
                last_push.as_ref().map_or(0, |state| state.pending_changed) | cursor.changed_rows;
            let frame_seq = last_push.as_ref().map_or(1, |state| state.seq + 1);
            let mut cursor = cursor;
            cursor.frame_seq = frame_seq;
            cursor.changed_rows = pending_changed;
            if unchanged {
                last_push
                    .as_mut()
                    .expect("unchanged 蕴含去重基线存在")
                    .pending_changed = pending_changed;
                return;
            }
            // 邮箱只留最新一帧：写入即覆盖旧帧，最新的画面不会被丢掉。
            // 邮箱与去重基线共享同一份网格：整网格约 184KB（24×80），
            // 克隆一份等于每帧多一次整网格分配与拷贝。
            #[cfg(test)]
            cell_data_mailbox.record_published(&frame);
            cell_data_mailbox.store((Arc::clone(&frame), cursor));
            *last_push = Some(super::FramePushState {
                cursor,
                seq: frame_seq,
                pending_changed: 0,
            });
            // 帧已可被取走：叫醒可能正睡在空闲闭锁上的渲染线程。
            if let Some(wake) = frame_wake {
                wake();
            }
        }
    }
}
