use super::{
    CellWide, GridRef, HYPERLINK_INLINE_BUFFER_SIZE, MAX_HYPERLINK_URI_BYTES, Order, Point,
    PointCoordinate, PointSpace, QueryContext, SELECTION_RECTANGLE, Scroll, Search, SearchMatch,
    SearchSelection, SearchViewportHighlights, Selection, Terminal, cell_codepoint, grid_cols,
    scrollback_len,
};

// ── 选区与搜索 ───────────────────────────────────────────────

/// 语义扩选缓存：提示行扫描、标记存在性、扩选边界与逐行 Input 判定。
///
/// 长按菜单打开期间同一落点会被反复查询（菜单定位、扩选按钮可见性、
/// 点击扩选），而每次现扫的代价随回滚深度走（无标记时 `has_semantic_marks`
/// 扫完全部行、输入区扩选逐行逐格 FFI）。缓存按内容代数失效：代数只在
/// VT 写入/缩放/重置时推进，输出停顿时命中恒有效；新输出一到整表作废，
/// 不存在陈旧行号。`row_has_input` 表封顶，超限整表清空（仍正确、只是重扫）。
#[derive(Default)]
pub(crate) struct SemanticCache {
    generation: Option<u64>,
    prompt_rows: Option<Vec<u32>>,
    has_marks: Option<bool>,
    bounds: Option<((u32, u32), Option<((u32, u32), (u32, u32))>)>,
    row_has_input: std::collections::HashMap<u32, bool>,
}

/// `row_has_input` 缓存条目上限：输入区行数远小于此，超限说明在扫大片
/// 历史，整表清空比无界增长好。
const ROW_HAS_INPUT_CACHE_LIMIT: usize = 512;

impl SemanticCache {
    fn sync(&mut self, generation: u64) {
        if self.generation != Some(generation) {
            *self = Self {
                generation: Some(generation),
                ..Self::default()
            };
        }
    }
}

impl super::GhosttyTerminal {
    /// 经 Ghostty 原生格式化器做换行感知的选区文本提取。
    ///
    /// 参考：termux-app TerminalBuffer.getSelectedText（joinBackLines）加
    /// TerminalRow.findStartOfColumn。格式化器的 `unwrap` 拼接软换行行且不带
    /// '\n'，`trim` 去掉尾部空白；网格列内部映射为字符下标，故 CJK 宽字符
    /// 不会被拆开（代理对不产生列到字符的漂移）。
    ///
    /// 坐标是绝对网格行（0 = 回滚顶部；视口自 `scrollback_rows` 起）。
    /// 回移行经 `Point::History` 解析，视口行经 `Point::Viewport`（等价于带绝对
    /// y 的 `Point::Screen`）。选区无效时返回空串。
    pub(crate) fn selection_text_impl(
        terminal: &Terminal<'_>,
        start: (u32, u32),
        end: (u32, u32),
    ) -> String {
        // 绝对网格行（0 = 回滚顶部）→ Point 的空间解析统一见 absolute_point。
        let start_point = Self::absolute_point(terminal, start.0, start.1);
        let end_point = Self::absolute_point(terminal, end.0, end.1);
        let (Ok(start_gref), Ok(end_gref)) =
            (terminal.grid_ref(start_point), terminal.grid_ref(end_point))
        else {
            return String::new();
        };
        let selection = libghostty_vt::selection::Selection::new(
            terminal,
            start_gref,
            end_gref,
            SELECTION_RECTANGLE,
        );
        let mut formatter = match libghostty_vt::fmt::Formatter::new(terminal) {
            Ok(initialized_formatter) => initialized_formatter,
            Err(error) => {
                log::error!("ghostty_terminal: formatter new failed: {error}");
                return String::new();
            }
        };
        // 选区两端点取自同一终端活动屏的网格快照（`absolute_point` + `grid_ref`），
        // 且建格式化器与装选区之间没有任何终端写操作，快照仍然有效；上游按终端
        // 绑定校验选区，不同源时直接报错而非静默采用。
        if let Err(error) = formatter.set_selection(Some(selection)) {
            log::error!("ghostty_terminal: formatter set_selection failed: {error}");
            return String::new();
        }
        if let Err(error) = formatter.set_unwrap(true) {
            log::error!("ghostty_terminal: formatter set_unwrap failed: {error}");
            return String::new();
        }
        if let Err(error) = formatter.set_trim(true) {
            log::error!("ghostty_terminal: formatter set_trim failed: {error}");
            return String::new();
        }
        match formatter.format_alloc(None) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) => {
                log::error!("ghostty_terminal: formatter format failed: {error}");
                String::new()
            }
        }
    }

    /// 该行中作为宽字符后半格（`SpacerTail`）的列号，升序。
    ///
    /// 宽字符占几列只有网格知道：行文本里尾格与真空白同为 `' '`，据此反推必然出错
    /// （见 change design 第 1 节）。`SpacerHead` 不计入——它出现在软换行续行的行首，
    /// 该行前一列属于折行前的上一行，把它当尾格会把选区跨过折行边界。
    pub(crate) fn wide_char_tail_cols_impl(terminal: &Terminal<'_>, row: u32) -> Vec<u32> {
        (0..grid_cols(terminal))
            .filter(|&col| {
                terminal
                    .grid_ref(Self::absolute_point(terminal, row, col))
                    .and_then(|point| point.cell())
                    .is_ok_and(|cell| {
                        matches!(cell.wide(), Ok(libghostty_vt::screen::CellWide::SpacerTail))
                    })
            })
            .collect()
    }

    /// 绝对网格行（0 = 回滚顶部）→ Point：唯一前向映射规则，列钳制到网格宽度。
    ///
    /// 恒用 [`PointSpace::Screen`]/`Point::Screen`（上游 `.screen` 的原点恒为
    /// `pages.first`，即回滚顶部的绝对行）。`Point::Viewport` 的原点随
    /// `pages.viewport` 滚动而移动，把它当绝对坐标会在上滚 `s` 行后整体错位 `s` 行。
    /// 供 `selection_text_impl`、`install_selection_impl` 与上游选择派生共用。
    pub(crate) fn absolute_point(terminal: &Terminal<'_>, row: u32, col: u32) -> Point {
        let clamped_col = col.min(grid_cols(terminal).saturating_sub(1)) as u16;
        Point::Screen(PointCoordinate {
            x: clamped_col,
            y: row,
        })
    }

    /// 绝对网格坐标 → gref：三处选择派生与超链接查询的公共读口，
    /// 越界/无效坐标一律 None（调用方据此返回"无该格"）。
    pub(crate) fn grid_ref_at<'a>(
        terminal: &'a Terminal<'_>,
        row: u32,
        col: u32,
    ) -> Option<GridRef<'a>> {
        terminal
            .grid_ref(Self::absolute_point(terminal, row, col))
            .ok()
    }

    /// gref → 绝对网格坐标：`absolute_point` 的逆，单次 Screen 空间回读
    /// （`.screen` 原点与 `absolute_point` 同一），无法表达该格时返回 None。
    pub(crate) fn absolute_coordinate(
        terminal: &Terminal<'_>,
        grid_ref: GridRef<'_>,
    ) -> Option<(u32, u32)> {
        let coordinate = terminal
            .point_from_grid_ref(grid_ref, PointSpace::Screen)
            .ok()??;
        Some((coordinate.y, u32::from(coordinate.x)))
    }

    /// 上游派生选区的公共收尾（design 决策 1 的顺序）：`to_ordered(Forward)`
    /// 取序 → gref 反解为绝对坐标 → `set_selection` 安装 → 回传界限。
    /// 反解或安装失败时返回 None，绝不回传未安装到终端的界限。
    pub(crate) fn installed_bounds(
        terminal: &Terminal<'_>,
        selection: Selection<'_>,
    ) -> Option<((u32, u32), (u32, u32))> {
        let ordered = selection.to_ordered(Order::Forward).ok()?;
        let start = Self::absolute_coordinate(terminal, ordered.start())?;
        let end = Self::absolute_coordinate(terminal, ordered.end())?;
        if terminal.set_selection(Some(ordered)).is_err() {
            log::warn!("ghostty_terminal: install derived selection failed");
            return None;
        }
        Some((start, end))
    }

    /// 上游词选语义（`Terminal::select_word`，Ghostty 默认词边界码位）：
    /// 派生该格所属词的选区、安装并回传有序绝对界限。
    pub(crate) fn select_word_at_impl(
        terminal: &Terminal<'_>,
        row: u32,
        col: u32,
    ) -> Option<((u32, u32), (u32, u32))> {
        let grid_ref = Self::grid_ref_at(terminal, row, col)?;
        let selection = terminal.select_word(grid_ref).finish().ok()??;
        Self::installed_bounds(terminal, selection)
    }

    /// 上游全选语义（`Terminal::select_all`，“all selectable terminal
    /// content”）：界限不含尾部空行/空列（design 决策 2，由 cargo 测试钉住）。
    pub(crate) fn select_all_impl(terminal: &Terminal<'_>) -> Option<((u32, u32), (u32, u32))> {
        let selection = terminal.select_all().ok()??;
        Self::installed_bounds(terminal, selection)
    }

    /// 将绝对网格坐标的选区安装为终端持有的活动选区（跟踪引用）。
    /// 与 `selection_text_impl` 同一坐标系：绝对网格行（0 = 回滚顶部）。
    /// 无效端点时静默忽略（调用方已标记脏并重推，保持帧一致）。
    pub(crate) fn install_selection_impl(
        terminal: &Terminal<'_>,
        start: (u32, u32),
        end: (u32, u32),
    ) {
        let (Ok(start_ref), Ok(end_ref)) = (
            terminal.grid_ref(Self::absolute_point(terminal, start.0, start.1)),
            terminal.grid_ref(Self::absolute_point(terminal, end.0, end.1)),
        ) else {
            return;
        };
        let selection = libghostty_vt::selection::Selection::new(
            terminal,
            start_ref,
            end_ref,
            SELECTION_RECTANGLE,
        );
        if terminal.set_selection(Some(selection)).is_err() {
            log::warn!("ghostty_terminal: install selection failed");
        }
    }

    /// 语义提示主行（缓存版）：同代数内复用扫描结果，见 [`SemanticCache`]。
    pub(crate) fn semantic_prompt_rows_cached(
        terminal: &Terminal<'_>,
        query_context: &mut QueryContext<'_>,
        generation: u64,
    ) -> Vec<u32> {
        query_context.semantic_cache.sync(generation);
        if let Some(rows) = &query_context.semantic_cache.prompt_rows {
            return rows.clone();
        }
        let (rows, has_marks) = Self::semantic_scan(terminal);
        query_context.semantic_cache.has_marks = Some(has_marks);
        query_context.semantic_cache.prompt_rows = Some(rows.clone());
        rows
    }

    /// 扫描整个网格（回滚 + 活动区），返回全部语义提示主行的绝对行号，
    /// 以及是否存在任何语义标记（Prompt 或 Continuation）。
    /// 备用屏不记录语义提示，恒为空且无标记。
    fn semantic_scan(terminal: &Terminal<'_>) -> (Vec<u32>, bool) {
        if !matches!(terminal.active_screen(), Ok(screen) if screen == libghostty_vt::screen::Screen::Primary)
        {
            return (Vec::new(), false);
        }
        let total_rows = match terminal.total_rows() {
            Ok(rows) => rows as u32,
            Err(error) => {
                log::warn!(
                    "ghostty_terminal: total_rows failed during semantic prompt scan: {error}"
                );
                return (Vec::new(), false);
            }
        };
        let mut rows = Vec::new();
        let mut has_marks = false;
        // 逐行读取失败会随行数刷屏：按窗口汇总，行号只在首条示例里给出。
        static SEMANTIC_PROMPT_WARN: crate::slow_log::CountedLogThrottle =
            crate::slow_log::CountedLogThrottle::new();
        for row in 0..total_rows {
            let prompt = Self::grid_ref_at(terminal, row, 0)
                .and_then(|grid_ref| grid_ref.row().ok())
                .and_then(|row| row.semantic_prompt().ok());
            match prompt {
                Some(libghostty_vt::screen::RowSemanticPrompt::Prompt) => {
                    has_marks = true;
                    rows.push(row);
                }
                Some(libghostty_vt::screen::RowSemanticPrompt::Continuation) => {
                    has_marks = true;
                }
                Some(_) => {}
                None => {
                    if let Some(count) = SEMANTIC_PROMPT_WARN.record() {
                        log::warn!(
                            "ghostty_terminal: semantic prompt read failed at row {row} ({count} in window)"
                        );
                    }
                }
            }
        }
        (rows, has_marks)
    }

    /// 单元格级语义角色：Prompt 优先于 Input，其余归 Output。
    fn semantic_role_at(
        terminal: &Terminal<'_>,
        row: u32,
        col: u32,
    ) -> Option<libghostty_vt::screen::CellSemanticContent> {
        Self::grid_ref_at(terminal, row, col)?
            .cell()
            .ok()?
            .semantic_content()
            .ok()
    }

    /// 网格上是否存在任何 OSC 133 语义标记（Prompt 或 Continuation 行）。
    ///
    /// 上游把无标记的单元格默认为 Output：只按单元格角色判断，会把整个回滚区当成
    /// 「输出区」并扩选到全缓冲。自底向上找（当前提示符在最下方），有标记时通常
    /// 几步即命中；完全没有标记时才扫完全部行。
    fn has_semantic_marks(terminal: &Terminal<'_>) -> bool {
        use libghostty_vt::screen::RowSemanticPrompt;
        let Ok(total_rows) = terminal.total_rows() else {
            return false;
        };
        (0..total_rows as u32).rev().any(|row| {
            Self::grid_ref_at(terminal, row, 0)
                .and_then(|grid_ref| grid_ref.row().ok())
                .and_then(|row| row.semantic_prompt().ok())
                .is_some_and(|prompt| prompt != RowSemanticPrompt::None)
        })
    }

    /// 行内是否记录提示符（上行 `RowSemanticPrompt` 已按行汇总，无需逐格 FFI）。
    fn row_has_prompt(terminal: &Terminal<'_>, row: u32) -> bool {
        use libghostty_vt::screen::RowSemanticPrompt;
        Self::grid_ref_at(terminal, row, 0)
            .and_then(|grid_ref| grid_ref.row().ok())
            .and_then(|row| row.semantic_prompt().ok())
            .is_some_and(|prompt| prompt != RowSemanticPrompt::None)
    }

    /// 行内是否含有 Input 单元格（输入可落在无提示符标记的行上，只能逐格确认）。
    /// 结果进语义缓存：扩选上下探行时相邻落点反复问同一行。
    fn row_has_input(
        terminal: &Terminal<'_>,
        query_context: &mut QueryContext<'_>,
        row: u32,
    ) -> bool {
        if let Some(has_input) = query_context.semantic_cache.row_has_input.get(&row) {
            return *has_input;
        }
        let has_input = (0..grid_cols(terminal)).any(|col| {
            Self::semantic_role_at(terminal, row, col)
                == Some(libghostty_vt::screen::CellSemanticContent::Input)
        });
        if query_context.semantic_cache.row_has_input.len() >= ROW_HAS_INPUT_CACHE_LIMIT {
            query_context.semantic_cache.row_has_input.clear();
        }
        query_context
            .semantic_cache
            .row_has_input
            .insert(row, has_input);
        has_input
    }

    /// 上游 `select_output` 派生命令输出选区，返回有序绝对边界（不安装选区）。
    ///
    /// 上游按提示符语义扫描输出区并裁掉尾部空白；多行输出一次性给出完整区段，
    /// 调用方无需逐行逐列经 FFI 扫描。
    fn output_region_bounds(
        terminal: &Terminal<'_>,
        grid_ref: GridRef<'_>,
    ) -> Option<((u32, u32), (u32, u32))> {
        let selection = terminal.select_output(grid_ref).ok()??;
        let ordered = selection.to_ordered(Order::Forward).ok()?;
        let start = Self::absolute_coordinate(terminal, ordered.start())?;
        let end = Self::absolute_coordinate(terminal, ordered.end())?;
        Some((start, end))
    }

    /// 从落点扩展到同一语义区段，返回有序绝对边界（不安装选区）。
    ///
    /// 输出区走上游 `select_output`（按 OSC 133 提示符界定并裁掉尾部空白，单次调用）；
    /// 输入区覆盖落在 Input 上的行及相邻含 Input 的行（上游无跨硬换行输入区的派生接口，
    /// `select_line` 只含软换行当前行，不等价）。Prompt 单元格不在可扩选范围内，
    /// 备用屏恒无结果。
    /// 语义扩选边界（缓存版）：同代数同落点复用结果，标记存在性与
    /// 逐行 Input 判定一并缓存，见 [`SemanticCache`]。
    pub(crate) fn semantic_selection_bounds_cached(
        terminal: &Terminal<'_>,
        query_context: &mut QueryContext<'_>,
        generation: u64,
        row: u32,
        col: u32,
    ) -> Option<((u32, u32), (u32, u32))> {
        query_context.semantic_cache.sync(generation);
        if let Some((cached_at, bounds)) = query_context.semantic_cache.bounds
            && cached_at == (row, col)
        {
            return bounds;
        }
        let bounds = Self::semantic_selection_bounds_impl(terminal, query_context, row, col);
        query_context.semantic_cache.bounds = Some(((row, col), bounds));
        bounds
    }

    fn semantic_selection_bounds_impl(
        terminal: &Terminal<'_>,
        query_context: &mut QueryContext<'_>,
        row: u32,
        col: u32,
    ) -> Option<((u32, u32), (u32, u32))> {
        use libghostty_vt::screen::{CellSemanticContent, Screen};
        if !matches!(terminal.active_screen(), Ok(screen) if screen == Screen::Primary) {
            return None;
        }
        let has_marks = match query_context.semantic_cache.has_marks {
            Some(has_marks) => has_marks,
            None => {
                let has_marks = Self::has_semantic_marks(terminal);
                query_context.semantic_cache.has_marks = Some(has_marks);
                has_marks
            }
        };
        if !has_marks {
            return None;
        }
        let total_rows = terminal.total_rows().ok()? as u32;
        if row >= total_rows || col >= grid_cols(terminal) {
            return None;
        }
        let role = Self::semantic_role_at(terminal, row, col)?;
        if role == CellSemanticContent::Prompt {
            return None;
        }
        if role == CellSemanticContent::Output {
            // 同一提示行上输入后的空白仍按 Output 默认值存储，不能把整行提示误当输出区。
            if Self::row_has_prompt(terminal, row)
                || Self::row_has_input(terminal, query_context, row)
            {
                return None;
            }
            let grid_ref = Self::grid_ref_at(terminal, row, col)?;
            return Self::output_region_bounds(terminal, grid_ref);
        }
        let mut top = row;
        while top > 0 && Self::row_has_input(terminal, query_context, top - 1) {
            top -= 1;
        }
        let mut bottom = row;
        while bottom + 1 < total_rows && Self::row_has_input(terminal, query_context, bottom + 1) {
            bottom += 1;
        }
        let cols = grid_cols(terminal);
        Some(((top, 0), (bottom, cols.saturating_sub(1))))
    }

    /// 查询某网格单元处的 OSC 8 超链接 URI（等价 termux `TerminalView` 的
    /// openLinkAt；ghostty 侧用 `cell.has_hyperlink` + `hyperlink_uri`）。
    pub(crate) fn hyperlink_at_impl(terminal: &Terminal<'_>, row: u32, col: u32) -> Option<String> {
        let cols = grid_cols(terminal);
        let Ok(total_rows) = terminal.total_rows() else {
            log::error!("ghostty_terminal: total_rows failed during hyperlink hit test");
            return None;
        };
        if col >= cols || row >= total_rows as u32 {
            return None;
        }
        let grid_ref = Self::grid_ref_at(terminal, row, col)?;
        let cell = grid_ref.cell().ok()?;
        match cell.has_hyperlink() {
            Ok(true) => {}
            Ok(false) => return None,
            // 读不到时当「无链接」，但必须出声：静默 false 会让用户点不动链接
            // 且无从判断是坐标没落在链接上还是读取失败。
            Err(error) => {
                log::warn!("ghostty_terminal: has_hyperlink failed: {error}");
                return None;
            }
        }
        // 超长 URI（>4KiB）按上游 OutOfSpace{required} 重试，避免截断长链接。
        let mut buffer = [0u8; HYPERLINK_INLINE_BUFFER_SIZE];
        match grid_ref.hyperlink_uri(&mut buffer) {
            Ok(0) => None,
            Ok(len) => Some(String::from_utf8_lossy(&buffer[..len]).into_owned()),
            Err(libghostty_vt::error::Error::OutOfSpace { required }) => {
                // 超过上限的 URI 直接丢弃并出声：截断的链接指向错误地址，
                // 比没有链接更糟；上限内才值得第二次精确读取。
                if required == 0 || required > MAX_HYPERLINK_URI_BYTES {
                    log::warn!(
                        "ghostty_terminal: hyperlink URI unusable (required {required} bytes), dropping link"
                    );
                    return None;
                }
                let mut grown = vec![0u8; required];
                match grid_ref.hyperlink_uri(&mut grown) {
                    Ok(0) => None,
                    Ok(grown_len) => {
                        Some(String::from_utf8_lossy(&grown[..grown_len]).into_owned())
                    }
                    Err(error) => {
                        log::warn!("ghostty_terminal: hyperlink URI reread failed: {error}");
                        None
                    }
                }
            }
            Err(error) => {
                log::warn!("ghostty_terminal: hyperlink URI read failed: {error}");
                None
            }
        }
    }

    /// 搜索 needle 长度上限：超长 needle 判为无命中，避免上游搜索器为不可能命中的
    /// 长串付出代价。唯一真源，Kotlin 侧经 `NativeBridge.searchQueryMaxChars()` 取值
    /// 截断输入，不再自带副本（改这里即两侧同步生效）。
    pub(crate) const MAX_SEARCH_QUERY_CHARS: usize = 128;
    /// 行内最后一个有内容的列的开区间上界：行尾未写下的填充不计，高亮不越过它。
    ///
    /// 自右向左扫。宽字符的尾格自身无 codepoint，故命中尾格即以 `col + 1` 收尾
    /// （它与前一格的首列同属一个宽字符）。
    pub(crate) fn row_content_columns(terminal: &Terminal<'_>, row: u32) -> u32 {
        for col in (0..grid_cols(terminal)).rev() {
            let Ok(grid_ref) = terminal.grid_ref(Self::absolute_point(terminal, row, col)) else {
                continue;
            };
            let Ok(cell) = grid_ref.cell() else { continue };
            if matches!(cell.wide(), Ok(CellWide::SpacerTail)) {
                return col + 1;
            }
            if cell_codepoint(terminal, row, col) != 0 {
                return col
                    + Self::cell_columns(cell.wide().unwrap_or(CellWide::Narrow)).unwrap_or(1);
            }
        }
        0
    }

    /// 选区端点单元的 `(行, 首列, 开区间上界)`：宽字符覆盖两列，端点落在它的头/尾格
    /// 时起点回退到该宽字符的首列。端点格读不出时返回 None。
    pub(crate) fn selection_endpoint_columns(
        terminal: &Terminal<'_>,
        grid_ref: GridRef<'_>,
    ) -> Option<(u32, u32, u32)> {
        let (row, col) = Self::absolute_coordinate(terminal, grid_ref)?;
        let cell = grid_ref.cell().ok()?;
        let start_col = match cell.wide() {
            Ok(CellWide::SpacerTail | CellWide::SpacerHead) => col.saturating_sub(1),
            _ => col,
        };
        let columns = match cell.wide() {
            Ok(CellWide::Wide | CellWide::SpacerTail | CellWide::SpacerHead) => 2,
            _ => 1,
        };
        Some((row, start_col, start_col + columns))
    }

    /// 上游命中的 [`Selection`] → 按物理行拆分的绝对网格区间。
    ///
    /// 上游按软换行把跨行命中表达为一条选区，本仓的高亮按行表达：首行自命中起点到
    /// 行内容末尾，末行自 0 到命中终点，中间整行覆盖，且每行末尾按行内容裁剪。
    /// 端点可能反向（上游保留选择方向），按行优先序对调即得正向区间。
    pub(crate) fn search_matches_from_selection(
        terminal: &Terminal<'_>,
        selection: &Selection<'_>,
        matches: &mut Vec<SearchMatch>,
    ) {
        let Some((start_row, start_col, start_limit)) =
            Self::selection_endpoint_columns(terminal, selection.start())
        else {
            return;
        };
        let Some((end_row, end_col, end_limit)) =
            Self::selection_endpoint_columns(terminal, selection.end())
        else {
            return;
        };
        let ((first_row, first_col), (last_row, last_limit)) =
            if (start_row, start_col) <= (end_row, end_col) {
                ((start_row, start_col), (end_row, end_limit))
            } else {
                ((end_row, end_col), (start_row, start_limit))
            };
        for row in first_row..=last_row {
            let content_columns = Self::row_content_columns(terminal, row);
            let row_start = if row == first_row { first_col } else { 0 };
            let row_end = if row == last_row {
                last_limit
            } else {
                content_columns
            };
            let start_col = row_start.min(content_columns);
            let end_col = row_end.min(content_columns);
            if start_col < end_col {
                matches.push(SearchMatch {
                    row,
                    start_col,
                    end_col,
                });
            }
        }
    }

    /// 搜索单时间片预算：与命令批同量级（4ms），大回滚扫描分片
    /// 推进，期间命令/查询/帧发布不被整趟扫描堵住。
    pub(crate) const SEARCH_SLICE_BUDGET: std::time::Duration = std::time::Duration::from_millis(4);

    /// 设置 needle 并推进一个时间片：完成返回 `Some(命中总数)`，
    /// 未完返回 `None`（应答通道由调用方挂起，VT 循环继续分片）。
    ///
    /// 此前同步 `run()` 跑完：大回滚扫描超过调用方 500ms 查询期限时
    /// 调用方超时回退 0 并重发，VT 线程再扫一遍且仍误报无命中。
    /// 分片后调用方单发长期限等总数，VT 线程逐片推进不堵帧。
    ///
    /// 搜索对象随 VT 线程存活：首次调用时创建，之后复用同一份索引状态，故连续
    /// 查询不必重建。needle 超上限不截断而是判为无命中——截断会让用户搜到另一个
    /// 串的结果。
    pub(crate) fn search_set_needle_impl<'term>(
        query_context: &mut QueryContext<'term>,
        terminal: &mut Terminal<'_>,
        needle: &str,
    ) -> Option<usize> {
        let needle = if needle.chars().count() > Self::MAX_SEARCH_QUERY_CHARS {
            log::warn!(
                "ghostty_terminal: search needle over {} chars ignored",
                Self::MAX_SEARCH_QUERY_CHARS
            );
            ""
        } else {
            needle
        };
        // 换 needle 即重启搜索：上游丢弃全部结果，选中命中随之消失，缓存的
        // 选中行一并清掉（否则高亮仍按旧命中的位置画强调色）。
        query_context.selected_search.clear();
        // 关闭搜索（空 needle）且从未建过搜索对象时无事可做：不为一次清空
        // 分配并运行一个 idle 搜索。
        if query_context.search.is_none() && needle.is_empty() {
            return Some(0);
        }
        if query_context.search.is_none() {
            match Search::new(&*terminal) {
                Ok(mut created) => {
                    // 视口滚动只能有一个来源：本仓的 `setScrollOffset` 以会话记录的
                    // `last_scroll_offset` 为增量基线，Kotlin 再按同一偏移算高亮行与
                    // 居中目标。上游默认 `IfNeeded` 会在 `select_next` 里**偷偷移动视口**
                    // （真机日志：选中后高亮与定位一起偏到非匹配行），基线不随之更新，
                    // 下一次增量就会落到错误行。故关掉上游滚动，由宿主居中。
                    if let Err(error) = created.set_scroll(Scroll::None) {
                        log::error!("ghostty_terminal: search scroll policy failed: {error}");
                    }
                    query_context.search = Some(created);
                }
                Err(error) => {
                    log::error!("ghostty_terminal: search::Search::new failed: {error}");
                    return Some(0);
                }
            }
        }
        let Some(active) = query_context.search.as_mut() else {
            return Some(0);
        };
        if let Err(error) = active.set_needle(terminal, needle.as_bytes()) {
            log::error!("ghostty_terminal: search set_needle failed: {error}");
            return Some(0);
        }
        Self::drive_search_slice(query_context, terminal)
    }

    /// 推进搜索一个时间片（`feed`/`tick` 至 `Complete` 或预算耗尽）。
    ///
    /// 上游 `feed`/`tick` 本身有界：`FeedRequired` 时喂入终端当前
    /// 状态，`Running` 时继续 tick。完成返回命中总数，未完 `None`。
    pub(crate) fn drive_search_slice<'term>(
        query_context: &mut QueryContext<'term>,
        terminal: &mut Terminal<'_>,
    ) -> Option<usize> {
        let active = query_context.search.as_mut()?;
        let started = std::time::Instant::now();
        loop {
            let status = match active.status() {
                Ok(status) => status,
                Err(error) => {
                    log::error!("ghostty_terminal: search status failed: {error}");
                    return Some(0);
                }
            };
            match status {
                super::SearchStatus::Complete => {
                    return Some(match active.total_matches() {
                        Ok(total) => total,
                        Err(error) => {
                            log::error!("ghostty_terminal: search total_matches failed: {error}");
                            0
                        }
                    });
                }
                super::SearchStatus::FeedRequired => {
                    if let Err(error) = active.feed(&*terminal) {
                        log::error!("ghostty_terminal: search feed failed: {error}");
                        return Some(0);
                    }
                }
                super::SearchStatus::Running => {
                    if let Err(error) = active.tick() {
                        log::error!("ghostty_terminal: search tick failed: {error}");
                        return Some(0);
                    }
                }
                // 上游 `Status` 标了 `#[non_exhaustive]`：未来新增的状态无法解释时
                // 结束本次搜索（返回 0 命中）而不是在未知状态上空转。
                _ => {
                    log::warn!("ghostty_terminal: unknown search status; ending search");
                    return Some(0);
                }
            }
            if started.elapsed() >= Self::SEARCH_SLICE_BUDGET {
                // 预算耗尽前再确认一次完成态：恰好跑完时不挂起应答。
                return match active.status() {
                    Ok(super::SearchStatus::Complete) => Some(active.total_matches().unwrap_or(0)),
                    _ => None,
                };
            }
        }
    }

    /// 当前搜索命中总数（无搜索对象/读失败为 0）：分片搜索被
    /// `SearchSelect` 的 catch-up 提前跑完时补应答挂起的总数。
    pub(crate) fn search_total<'term>(query_context: &mut QueryContext<'term>) -> usize {
        query_context
            .search
            .as_mut()
            .and_then(|active| active.total_matches().ok())
            .unwrap_or(0)
    }

    /// 选中下一个（`forward = true`，朝更旧内容）或上一个命中，返回选中态。
    ///
    /// 上游按 `Scroll::None` 选中、不移动视口；居中由宿主在拿到行号后完成，
    /// 滚动来源只有宿主的 `setScrollOffset`（见 `text-search` 规范）。
    pub(crate) fn search_select_impl<'term>(
        query_context: &mut QueryContext<'term>,
        terminal: &mut Terminal<'_>,
        forward: bool,
        content_generation: u64,
    ) -> Option<SearchSelection> {
        let active = query_context.search.as_mut()?;
        // 先跟随最新输出再导航：select_* 虽自带 catch-up，但 total 与
        // 选中区间须与同一时刻的命中集一致，显式 run 后三者同源。
        if let Err(error) = active.run(&*terminal) {
            log::error!("ghostty_terminal: search run before select failed: {error}");
            query_context.selected_search.clear();
            return None;
        }
        // 上游只在选中那一刻给出选中命中（`select_*` 的返回值），事后无处可读：
        // 序号与命中区间都在这里取出来，`Match` 随作用域结束即释放。
        let (index, selected_match) = {
            let selected = if forward {
                active.select_next(&*terminal)
            } else {
                active.select_prev(&*terminal)
            };
            let selected = match selected {
                Ok(Some(selected)) => selected,
                Ok(None) => {
                    // 无命中即无选中态：上游清掉选中，缓存同步清空。
                    query_context.selected_search.clear();
                    return None;
                }
                Err(error) => {
                    log::error!("ghostty_terminal: search select failed: {error}");
                    return None;
                }
            };
            let index = match selected.index() {
                Ok(index) => index,
                Err(error) => {
                    log::error!("ghostty_terminal: search selected index failed: {error}");
                    return None;
                }
            };
            let selected_match = match selected.selection() {
                Ok(selected_match) => selected_match,
                Err(error) => {
                    log::error!("ghostty_terminal: search selected match failed: {error}");
                    return None;
                }
            };
            (index, selected_match)
        };
        let total = match active.total_matches() {
            Ok(total) => total,
            Err(error) => {
                log::error!("ghostty_terminal: search total_matches failed: {error}");
                return None;
            }
        };
        let mut rows = Vec::new();
        Self::search_matches_from_selection(terminal, &selected_match, &mut rows);
        let matched = rows.first()?.clone();
        query_context.selected_search = rows;
        query_context.selected_generation = content_generation;
        Some(SearchSelection {
            index,
            total,
            matched,
        })
    }

    /// 视口高亮输入：视口命中取自上游搜索器（读前先喂一次，使命中集跟随终端
    /// 输出），选中命中取自上次导航时记下的行区间，回滚长度供渲染侧折算绝对行
    /// 到网格行。
    ///
    /// 选中命中只能来自导航那一刻：上游只把选中命中交给 `select_*` 的返回值，
    /// 事后无处可读，故导航时把它的行区间记在 [`QueryContext::selected_search`]。
    /// 换 needle 时上游丢弃全部结果，缓存同步清空。
    pub(crate) fn search_viewport_highlights_impl<'term>(
        query_context: &mut QueryContext<'term>,
        terminal: &mut Terminal<'_>,
        content_generation: u64,
    ) -> SearchViewportHighlights {
        let scrollback_lines = scrollback_len(terminal);
        let Some(active) = query_context.search.as_mut() else {
            return SearchViewportHighlights {
                matches: Vec::new(),
                selected: Vec::new(),
                scrollback_lines,
            };
        };
        // 喂一次搜索：命中集随终端输出变化，不喂则视口命中停留在上次喂入时的状态。
        if let Err(error) = active.feed(&*terminal) {
            log::error!("ghostty_terminal: search feed failed: {error}");
            return SearchViewportHighlights {
                matches: Vec::new(),
                selected: query_context.selected_search.clone(),
                scrollback_lines,
            };
        }
        let mut matches = Vec::new();
        {
            let Ok(viewport_matches) =
                active.viewport_matches(&*terminal, &mut query_context.match_buffer)
            else {
                log::error!("ghostty_terminal: search viewport_matches failed");
                return SearchViewportHighlights {
                    matches: Vec::new(),
                    selected: query_context.selected_search.clone(),
                    scrollback_lines,
                };
            };
            for selection in viewport_matches {
                Self::search_matches_from_selection(terminal, &selection, &mut matches);
            }
        }
        // 内容代数变化（新输出/缩放/重置）后，缓存的选中区间可能已不是
        // 命中（行被改写、回滚淘汰、重排）。选中段落在视口内却不在当前
        // 视口命中集里即失效清除；视口外的段不参与绘制，保留待滚入时
        // 再验证。验证通过则更新代数，避免每帧重复比对。
        if content_generation != query_context.selected_generation
            && !query_context.selected_search.is_empty()
        {
            let viewport_top = super::viewport_row(terminal);
            let viewport_bottom = viewport_top + super::grid_rows(terminal);
            let still_valid = query_context.selected_search.iter().all(|segment| {
                !(viewport_top..viewport_bottom).contains(&segment.row) || matches.contains(segment)
            });
            // 视口外段尚未验证：不推进代数，滚入视口后仍要比对，
            // 否则淘汰/改写后的残留段会被当成已验证永久保留。
            let all_in_viewport = query_context
                .selected_search
                .iter()
                .all(|segment| (viewport_top..viewport_bottom).contains(&segment.row));
            if still_valid && all_in_viewport {
                query_context.selected_generation = content_generation;
            } else if !still_valid {
                query_context.selected_search.clear();
            }
        }
        SearchViewportHighlights {
            matches,
            selected: query_context.selected_search.clone(),
            scrollback_lines,
        }
    }
}
