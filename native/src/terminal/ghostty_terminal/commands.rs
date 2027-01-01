use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};

use flume::{Receiver, Sender};
use libghostty_vt::key;

use super::frame_mailbox::FrameMailbox;
use super::notification_queue::NotificationQueue;
use super::types::{
    CursorStyle, DumpedGrid, GridSnapshot, KittyGraphicsImageData, KittyPlacementFrame,
    SearchSelection, SearchViewportHighlights,
};

/// 视口滚动目标。
///
/// 「回到底部」是**意图**而非增量：回滚浏览期间若有新输出，活动区底边已经下移，
/// 按增量回退只会退回浏览起点，停在离底边若干行处——新输出落在视口之外，终端
/// 看上去「死了」（剩余输出不可见）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportTarget {
    /// 回到活动区底边：视口跟随最新输出。
    Bottom,
    /// 按增量滚动（向上为负）。
    Delta(isize),
}

/// 调用方发往 VT 线程的命令，按序处理。
///
/// 通道**有界**，VT 线程卡住时内存不会无限增长；发送方用 `try_send` 并回退到缓存值。
/// 无状态查询归 [`Query`]，两条通道使动作顺序与查询延迟互不干扰。
pub enum Command {
    /// 把字节送入终端解析（VT 输入路径）。
    Write(Vec<u8>),
    /// 写入已被 VT 线程处理完后的应答（`flush()` 的栅栏）。
    FlushAck(Sender<()>),
    /// 换主题：主题与其上叠加的 `colors.properties` 覆盖**合并后**的调色板。
    ///
    /// 合并在下发前完成，命令只携带一份调色板：终端默认色、ANSI 调色板、光标色与
    /// 搜索高亮色都从它取，不存在第二份颜色副本。
    SetTheme {
        /// 主题标识（日志与诊断用）。
        name: &'static str,
        /// 合并后的调色板。
        palette: crate::terminal::theme::Palette,
    },
    /// 默认光标样式（`termux.properties` 的 `terminal-cursor-style`）。
    ///
    /// 是**默认值**：程序仍可用 DECSCUSR 覆盖它，覆盖优先级与 termux 一致。
    SetCursorStyle(CursorStyle),
    /// 调整网格尺寸。
    Resize {
        /// 新的网格行数。
        rows: u32,
        /// 新的网格列数。
        cols: u32,
    },
    /// 更新终端单元格像素尺寸（Kitty 图像几何与鼠标像素映射依赖它）。
    /// 由 PTY 像素尺寸除以网格行列得出；VT 线程以当前行列重调 resize。
    SetCellPixelSize {
        /// 单元格像素宽。
        cell_width: u32,
        /// 单元格像素高。
        cell_height: u32,
    },
    /// 取当前视口网格快照。回滚浏览走单元帧邮箱（`ScrollViewport` +
    /// `receive_cell_data`），本命令只覆盖当前视口，因此没有偏移参数。
    TakeSnapshot {
        /// 快照回传通道。
        tx: Sender<Arc<GridSnapshot>>,
    },
    /// 滚动终端视口，供应用浏览回滚。
    ///
    /// `request_id` 是本次请求的序号（进程级单调递增）：VT 处理命令后把序号随帧
    /// 回传，渲染侧据此判断收到的帧是否早于在途的滚动命令。
    ScrollViewport {
        /// 滚动目标（顶、底或按增量滚动）。
        target: ViewportTarget,
        /// 本次滚动的请求序号。
        request_id: u64,
    },
    /// 安装终端持有的线性活动选区（跟踪网格引用，随滚动/输出/重排跟随文本）。
    /// 坐标为绝对网格行（0 = 回滚顶部）与列。
    SetSelection {
        /// 选区起点（绝对行, 列）。
        start: (u32, u32),
        /// 选区终点（绝对行, 列）。
        end: (u32, u32),
    },
    /// 清除当前选区。
    ClearSelection,
    /// RIS 全重置：恢复终端初始状态并清空回滚（侧边面板“重置终端”按钮）。
    Reset,
    /// 请求按当前状态重推一帧 CellData（不改变终端状态）。
    ///
    /// 用于累加器里的像素属于别人而本会话又没有新输出的场合（切会话、换 surface）：
    /// 重推的帧才让渲染侧把整幅重画一遍，否则屏幕停在上一个会话的内容上。
    Repaint,
    /// 终止 VT 线程。
    Terminate,
}

/// 滚动请求序号：进程级单调递增（1 起）。
///
/// 序号不复用：会话重启后新请求的序号恒大于重启前的任何序号，渲染侧
/// 「帧序号 < 在途请求序号 ⇒ 帧早于该次滚动」的判定不会把重启前的帧误判为最新。
static SCROLL_REQUEST_SEQ: AtomicU64 = AtomicU64::new(0);

/// 分配下一个滚动请求序号。
pub(super) fn next_scroll_request_id() -> u64 {
    SCROLL_REQUEST_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

/// 由 VT 线程 `process_query` 应答的无状态查询。
///
/// 走 `query_tx` 通道（有界 256，`try_send` + 回退）：查询突发（如设置面板遍历所有模式）
/// 既不阻塞调用方也不延迟命令通道上的有序动作；VT 线程在每条命令后与空闲超时后抽取。
///
/// 注意：查询在命令之间抽取，故查询可能先于先发的动作（Write/Resize）被应答，两条通道
/// 之间无顺序保证。必须观察先前状态变更的动作应走命令通道（如 `Command::TakeSnapshot`）。
pub enum Query {
    /// 查询网格行数。
    Rows(Sender<u32>),
    /// 查询网格列数。
    Cols(Sender<u32>),
    /// 查询光标列号。
    CursorX(Sender<u32>),
    /// 查询光标行号。
    CursorY(Sender<u32>),
    /// 查询光标是否可见。
    CursorVisible(Sender<bool>),
    /// 查询终端标题与 pwd：`(title, pwd)`，分别是 OSC 0/2 与 OSC 7 原文
    /// （pwd 不解析，可能携带非 `file://` 的其他 OSC 负载）。
    ///
    /// 同次取回两项而非只取 title：会话标题在 title 缺失时用 pwd 的 `file://`
    /// URI 回退，拆成两次查询会让每个无标题会话每次刷新都多一次 VT 往返，
    /// 也无法区分「标题是 `file://...`」与「标题缺失、pwd 是 `file://...`」。
    Title(Sender<(String, String)>),
    /// 查询某个终端模式是否开启。
    ModeGet(libghostty_vt::mode::Mode, Sender<bool>),
    /// 查询回滚区行数。
    ScrollbackLength(Sender<u32>),
    /// 回滚区与活动区中全部语义提示主行（OSC 133）的绝对行号，升序。
    SemanticPromptRows {
        /// 提示行号回传通道；备用屏恒为空。
        tx: Sender<Vec<u32>>,
    },
    /// 从落点扩展到同一语义内容区段的绝对行区间（不安装选区）。
    SemanticSelectionBounds {
        /// 长按落点网格行。
        row: u32,
        /// 长按落点网格列。
        col: u32,
        /// 有序区段边界；落点不在可扩选区域时为 None。
        tx: Sender<Option<((u32, u32), (u32, u32))>>,
    },
    /// 读取指定行的文本。
    ReadLineText {
        /// 目标行号（绝对行）。
        row: u32,
        /// 行文本回传通道；该行不存在时为 None。
        tx: Sender<Option<String>>,
    },
    /// 经 `build_cell_data` 读取的光标视口 (row, col)，即渲染线程消费的同一数据源，
    /// 可断言与 GPU 绘制一致的坐标。光标隐藏或构建失败时为 None。
    RenderCursor(Sender<Option<(u32, u32)>>),
    /// 当前终端调色板（主题与 `colors.properties` 覆盖合并后的实际颜色），
    /// 按 kitty `get-colors` 的 `key #rrggbb` 行格式返回；查询失败时为 None。
    GetColors(Sender<Option<String>>),
    /// 配置调色板（忽略运行期 OSC 4/10/11 覆写），格式同 [`Query::GetColors`]。
    GetConfiguredColors(Sender<Option<String>>),
    /// 读取视口内的全部文本。
    ReadVisibleText(Sender<String>),
    /// 备用屏文本：`scrollback_only` 为假取可见视口、为真取回滚区。
    ///
    /// 上游只寻址活动屏，备用屏未激活时无法读取非活动屏，应答为 None
    /// （调用方明确报「备用屏未激活」，不编造空文本）。
    ReadAlternateText {
        /// true = 回滚区，false = 可见视口。
        scrollback_only: bool,
        /// 文本回传通道；备用屏未激活时为 None。
        tx: Sender<Option<String>>,
    },
    /// 最后一条命令的输出（由 OSC 133 语义标记界定）。
    ///
    /// 没有任何标记（未启用 shell 集成）或处于备用屏时应答为 None，
    /// 调用方据此明确报错，而不是把整屏文本当成命令输出。
    ReadLastCommandOutput(Sender<Option<String>>),
    /// 视口 + 回滚区以换行拼接的全量文本。仅读 codepoint，不构建前景/背景/下划线
    /// 等样式，故与 [`Query::DumpGrid`] 相比每格少三次跨语言调用。
    ReadAllText(Sender<String>),
    /// 用 Ghostty 原生格式化器提取选中文本：软换行行被合并（不加 '\n'）并去尾随空白。
    /// 列端点是网格列，格式化器内部自行映射到字符下标（宽字符安全）。
    SelectionText {
        /// 网格行号（绝对；ghostty 语义下回滚行为负偏移，调用方传 `Point::Screen` 坐标）。
        start: (u32, u32),
        /// 选区终点（绝对行, 列）。
        end: (u32, u32),
        /// 选中文本回传通道。
        tx: Sender<String>,
    },
    /// 用上游 `Terminal::select_word`（Ghostty 词边界规则）在绝对网格单元导出选区并安装到
    /// 终端，返回有序边界 (start, end)（绝对网格行，0 = 回滚顶部）；无选区时 None。
    SelectWordAt {
        /// 目标网格行号。
        row: u32,
        /// 目标网格列号。
        col: u32,
        /// 词边界回传通道；该格无可选词时为 None。
        tx: Sender<Option<((u32, u32), (u32, u32))>>,
    },
    /// 用上游 `Terminal::select_all` 导出全部可选内容并安装，返回有序边界
    /// （上游语义：边界不含尾部空白行列）。
    SelectAll {
        /// 全选边界回传通道；没有可选内容时为 None。
        tx: Sender<Option<((u32, u32), (u32, u32))>>,
    },
    /// 查询网格单元处的 OSC 8 超链接 URI（无则 None）。
    HyperlinkAt {
        /// 目标网格行号。
        row: u32,
        /// 目标网格列号。
        col: u32,
        /// 超链接 URI 回传通道；该格无链接时为 None。
        tx: Sender<Option<String>>,
    },
    /// 该行中作为宽字符后半格（SpacerTail）的列号，升序。宽字符占几列只有网格知道
    /// ——行文本里尾格与真空白同为 `' '`，故吸附判定不可由行文本反推（见 design 第 1 节）。
    /// 一次取整行而非逐列查询：手柄拖动的每个 MOVE 都要吸附，逐列 RPC 会把发往 VT
    /// 线程的同步查询压到每个触摸帧上。
    WideCharTailCols {
        /// 目标行号（绝对行）。
        row: u32,
        /// 宽字符尾格列号回传通道。
        tx: Sender<Vec<u32>>,
    },
    /// 设置搜索 needle 并同步跑完搜索，返回命中总数；空 needle 清除并归零。
    ///
    /// 匹配、软换行跨行、增量同步与滚动策略全部由上游 `search::Search` 承担，
    /// `search` 对象随 VT 线程存活，跨查询复用同一份索引状态。
    SearchSetNeedle {
        /// 搜索关键字；空串清除搜索。
        needle: String,
        /// 命中总数回传通道。
        tx: Sender<usize>,
    },
    /// 选中下一个（`forward = true`，朝更旧内容）或上一个命中，返回选中态；
    /// 无命中时 None。选中时不移动视口（`Scroll::None`），居中由宿主完成。
    SearchSelect {
        /// true = 朝更旧内容的方向选择下一个命中，false = 朝更新内容。
        forward: bool,
        /// 选中态回传通道；无命中时为 None。
        tx: Sender<Option<SearchSelection>>,
    },
    /// 绘制视口高亮所需的全部输入：视口命中、选中命中与回滚长度。
    SearchViewportHighlights {
        /// 视口高亮输入回传通道。
        tx: Sender<SearchViewportHighlights>,
    },
    /// 导出整个网格（活动区 + 回滚区），供跨 FFI 序列化。
    DumpGrid {
        /// 网格回传通道。
        tx: Sender<DumpedGrid>,
    },
    /// 按 id 取回 Kitty 图像的原始像素。
    TakeKittyGraphicsImage {
        /// 目标图像 id。
        id: u32,
        /// 图像回传通道；id 不存在时为 None。
        tx: Sender<Option<KittyGraphicsImageData>>,
    },
    /// 采集全部可见 Kitty 放置（含几何 + RGBA），供渲染线程组装图集。
    ///
    /// 几何取自上游渲染状态的图像列表，故无需宿主提供任何辅助信息。
    TakeKittyPlacements {
        /// 放置列表回传通道。
        tx: Sender<Vec<KittyPlacementFrame>>,
    },
    /// 用 Ghostty 鼠标编码器把鼠标事件编码为终端转义序列（按终端状态选 SGR/X10/UTF-8）。
    /// `position` 为表面像素，`cell_width`/`cell_height` 为实时单元格像素尺寸以便像素→单元映射。
    /// 鼠标上报关闭或编码失败时返回空 Vec。
    EncodeMouseEvent {
        /// 事件位置（表面像素坐标）。
        position: (f32, f32),
        /// 上游 `key::Action` 的原始值。
        action: u8,
        /// 上游鼠标按钮号。
        button: u8,
        /// 上游 `key.Mods` 原始位（`Mods::from_bits_retain` 直接消费）：
        /// Shift/Ctrl 点击到达 vim/tmux 时必须与普通左键可区分。
        modifiers: u16,
        /// 实时单元格像素宽（用于像素→单元映射）。
        cell_width: f32,
        /// 实时单元格像素高（用于像素→单元映射）。
        cell_height: f32,
        /// 编码结果回传通道；未启用鼠标上报时为空。
        tx: Sender<Vec<u8>>,
    },
    /// 一次往返编码多档滚轮：`repeat` 个 press+release 对拼进同一个缓冲区。
    /// 触摸拖动一个事件可能滚过数行，逐行发查询会把 UI 线程按在 VT 线程上
    /// （每行两次应答，且每次都可能排在整个 `QUERY_TIMEOUT_MS` 之后）；
    /// 合并成一次往返后，每次手势事件只阻塞一次，PTY 也只写一次。
    EncodeMouseWheel {
        /// 事件位置（表面像素坐标）。
        position: (f32, f32),
        /// 3 = 滚轮上（更旧），4 = 滚轮下（更新），与 [`Self::EncodeMouseEvent`] 同号。
        button: u8,
        /// 上游 `key::Mods` 的原始位。
        modifiers: u16,
        /// 实时单元格像素宽（用于像素→单元映射）。
        cell_width: f32,
        /// 实时单元格像素高（用于像素→单元映射）。
        cell_height: f32,
        /// 编码几档，调用方保证 ≥1。
        repeat: u32,
        /// 编码结果回传通道。
        tx: Sender<Vec<u8>>,
    },
    /// 用上游 `key::Encoder` 把按键事件编码为终端转义序列。DECCKM、keypad 应用
    /// 模式、modifyOtherKeys、kitty 键盘协议与 backarrow key mode 全部由
    /// `set_options_from_terminal` 从终端状态接管，调用方无需查询任何模式。
    ///
    /// 编码必须在 VT 线程完成：`set_options_from_terminal` 需要 `&Terminal`，
    /// 而 `Terminal` 只存在于该线程。
    EncodeKeyEvent {
        /// 逻辑键位。
        key: key::Key,
        /// 按下或释放动作。
        action: key::Action,
        /// 上游 `key::Mods` 原始位（`Mods::from_bits_retain` 直接消费）。
        modifiers: u16,
        /// 平台按当前布局与修饰状态生成的文本（如 Shift+A 的 `A`）。无文本的键
        /// （方向键、回车、单独的修饰键）传 `None`——上游文档要求 C0 控制字符与
        /// U+007F 一律以 `None` 表达，由编码器按逻辑键推导。
        text: Option<char>,
        /// 该键无修饰时的码点；kitty 键盘协议据此区分 Shift 前后的大小写档位。
        unshifted: Option<char>,
        /// 编码结果回传通道。
        tx: Sender<Vec<u8>>,
    },
    /// 用上游 `paste::encode` 把剪贴板文本编码为 PTY 写入字节。
    ///
    /// [PasteMode] 决定 bracketed 包裹：
    ///
    /// - `Live` 取终端模式 2004 的活体状态（剪贴板粘贴路径）；
    /// - `Bracketed` 无条件包裹（`send-text --bracketed-paste=enable`）；
    /// - `TextAuto` 仅在模式 2004 启用时包裹，否则原样透传（`send-text --bracketed-paste=auto`）。
    ///
    /// 控制字节由上游中化。不取 `Terminal::paste`（拒绝流程要求确认对话框，PROHIBITED 明禁）。
    EncodePaste {
        /// 剪贴板 UTF-8 字节（调用方已截断）。
        data: Vec<u8>,
        /// 包裹模式。
        mode: PasteMode,
        /// 编码结果回传通道。
        tx: Sender<Vec<u8>>,
    },
}

impl Query {
    /// 应答接收端是否已放弃（查询超时）：执行前跳过，避免迟到副作用覆盖新状态。
    pub(crate) fn reply_disconnected(&self) -> bool {
        match self {
            Query::Rows(.., tx) => tx.is_disconnected(),
            Query::Cols(.., tx) => tx.is_disconnected(),
            Query::CursorX(.., tx) => tx.is_disconnected(),
            Query::CursorY(.., tx) => tx.is_disconnected(),
            Query::CursorVisible(.., tx) => tx.is_disconnected(),
            Query::Title(.., tx) => tx.is_disconnected(),
            Query::ModeGet(.., tx) => tx.is_disconnected(),
            Query::ScrollbackLength(.., tx) => tx.is_disconnected(),
            Query::RenderCursor(.., tx) => tx.is_disconnected(),
            Query::GetColors(.., tx) => tx.is_disconnected(),
            Query::GetConfiguredColors(.., tx) => tx.is_disconnected(),
            Query::ReadVisibleText(.., tx) => tx.is_disconnected(),
            Query::ReadLastCommandOutput(.., tx) => tx.is_disconnected(),
            Query::ReadAllText(.., tx) => tx.is_disconnected(),
            Query::SemanticPromptRows { tx, .. } => tx.is_disconnected(),
            Query::SemanticSelectionBounds { tx, .. } => tx.is_disconnected(),
            Query::ReadLineText { tx, .. } => tx.is_disconnected(),
            Query::ReadAlternateText { tx, .. } => tx.is_disconnected(),
            Query::SelectionText { tx, .. } => tx.is_disconnected(),
            Query::SelectWordAt { tx, .. } => tx.is_disconnected(),
            Query::SelectAll { tx, .. } => tx.is_disconnected(),
            Query::HyperlinkAt { tx, .. } => tx.is_disconnected(),
            Query::WideCharTailCols { tx, .. } => tx.is_disconnected(),
            Query::SearchSetNeedle { tx, .. } => tx.is_disconnected(),
            Query::SearchSelect { tx, .. } => tx.is_disconnected(),
            Query::SearchViewportHighlights { tx, .. } => tx.is_disconnected(),
            Query::DumpGrid { tx, .. } => tx.is_disconnected(),
            Query::TakeKittyGraphicsImage { tx, .. } => tx.is_disconnected(),
            Query::TakeKittyPlacements { tx, .. } => tx.is_disconnected(),
            Query::EncodeMouseEvent { tx, .. } => tx.is_disconnected(),
            Query::EncodeMouseWheel { tx, .. } => tx.is_disconnected(),
            Query::EncodeKeyEvent { tx, .. } => tx.is_disconnected(),
            Query::EncodePaste { tx, .. } => tx.is_disconnected(),
        }
    }
}

/// `paste::encode` 的 bracketed 包裹模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteMode {
    /// 按终端模式 2004 的真实状态编码（未启用时仍做普通粘贴编码）。
    Live,
    /// 无论终端模式如何都包裹为 bracketed paste。
    Bracketed,
    /// 仅当终端模式 2004 启用时包裹并在括号内编码，否则原样透传。
    TextAuto,
}

pub(crate) struct RunConfig {
    pub(crate) command_receiver: Receiver<Command>,
    pub(crate) query_receiver: Receiver<Query>,
    pub(crate) rows: u16,
    pub(crate) cols: u16,
    pub(crate) scrollback_lines: u32,
    /// 初态主题：调色板经 [`crate::terminal::theme`] 单源解析，`SetTheme` 换主题后
    /// 以命令携带的新主题为准。
    pub(crate) theme: &'static crate::terminal::theme::Theme,
    /// Kitty 文件介质允许的临时目录（客户端 `t=t` 的路径须落在这里）。
    /// 与子进程 `TMPDIR` 同源；`None` 时上游拒绝全部临时文件传输。
    pub(crate) kitty_temp_dir: Option<std::path::PathBuf>,
    /// 待回写的 VT 应答队列，源头封顶（见 [`super::internal::run::push_vt_response`]）。
    pub(crate) response_buffer: Arc<Mutex<VecDeque<Vec<u8>>>>,
    /// 备用屏状态的无锁镜像，由 VT 线程每帧更新，供输入路径免阻塞 RPC 检出。
    pub(crate) alt_screen_active: Arc<AtomicBool>,
    /// 鼠标上报（DECSET 1000/1002/1003）是否启用的无锁镜像，同样每帧刷新。
    /// 触摸拖动每个事件都要判一次「远端要不要滚轮」，走查询通道会把 UI 线程
    /// 钉在 VT 线程的一次应答上；读原子量则是纯本地判断。
    pub(crate) mouse_tracking_active: Arc<AtomicBool>,
    /// 终端响铃（BEL）的无锁镜像：上游 `on_bell` 回调置位，收割方取走复位。
    /// 响铃是「发生过」语义——帧内连响多次只报一次，单原子量即足够，
    /// 不需要像剪贴板那样保序保量的通道。
    pub(crate) bell_flag: Arc<AtomicBool>,
    /// OSC 9;4 进度上报的最近值锁存，宿主每帧取走。
    pub(crate) progress_report: Arc<super::progress::ProgressReportState>,
    /// OSC 7501 程序状态记录集（回调写入、宿主取快照）。
    pub(crate) program_status: Arc<super::program_status::ProgramStatusState>,
    /// RIS / 会话重置代数（搜索失效信号）。
    pub(crate) reset_generation: Arc<AtomicU64>,
    /// VT 线程置位表示 `Terminal::resize` 失败（网格未真正改尺寸）。
    pub(crate) resize_failed: Arc<AtomicBool>,
    /// VT 线程忙标记：存「自忙起时刻」的单调纳秒读数，0 = 空闲等待。
    ///
    /// 与 [`crate::terminal::ghostty_terminal::GhosttyTerminal::vt_busy_since_nanos`]
    /// 同一份原子量：VT 线程写入，宿主读出挂起时长。
    pub(crate) vt_busy_since_nanos: Arc<AtomicU64>,
    /// 上游 OSC 52 回调事件通道（VT 线程推送，调用方轮询）：剪贴板写入。
    /// 有界丢弃——VT 线程永不阻塞；Kotlin 经 session 锁存槽读取。
    pub(crate) clipboard_tx: flume::Sender<(String, String)>,
    /// OSC 52 读取请求（选择器名）：VT 线程预处理阶段拦截后推送，会话侧收割。
    pub(crate) clipboard_read_tx: flume::Sender<String>,
    /// 上游 OSC 9/777 通知队列（VT 线程推送，调用方轮询）：桌面通知。
    /// 有界丢弃（满时丢最旧）——VT 线程永不阻塞；收割方逐帧转成带会话归属的通知事件。
    pub(crate) notification_queue: Arc<NotificationQueue>,
    /// 当前单元格像素几何（XTWINOPS 14/16t 应答用）：`SetCellPixelSize` 写真实
    /// 字形度量，Resize 保持不重置；回调经此共享，无锁读取。
    pub(crate) cell_size_px: Arc<(AtomicU32, AtomicU32)>,
    /// 当前主题是否深色（合并后背景亮度）：CSI ?996 应答与 2031 报告同源。
    pub(crate) color_scheme_dark: Arc<AtomicBool>,
    /// 同步输出保持（mode 2026）镜像：OnRenderHold 回调写入，发布路径读取。
    pub(crate) render_hold: Arc<AtomicBool>,
    /// OSC 5522 同步读槽位：回调登记等待，宿主答复经此交付（单槽，忙则 Busy）。
    pub(crate) sync_clipboard_read:
        Arc<parking_lot::Mutex<Option<std::sync::mpsc::SyncSender<Option<String>>>>>,
    /// 单元帧邮箱：VT 线程在网格变化时构建并写入 `Vec<CellData>`，
    /// 即线程拆分架构的数据路径（会话线程 → Vec<CellData> → 渲染线程）。
    pub(crate) cell_data_mailbox: Arc<FrameMailbox>,
    /// 帧入队后的唤醒回调（会话侧接渲染循环的条件变量）。渲染线程只知道
    /// 「有输出」时会被叫醒，但那一拍 VT 线程可能还没解析完、邮箱里没有新帧，
    /// 于是它重新睡满空闲闭锁——真机上表现为静置 5s 后后台输出晚 0..500ms 上屏。
    /// 帧真正入队时再叫一次，屏幕上的延迟就只剩一帧。
    pub(crate) frame_wake: Option<crate::terminal::session::OutputWake>,
    /// VT 线程初始化完成后的就绪信号：构造方在收到它之前不得返回句柄，
    /// 否则终端/抽取器初始化失败时调用方会拿到一个没有 VT 线程的僵尸会话。
    pub(crate) vt_ready: std::sync::mpsc::SyncSender<Result<(), String>>,
    /// 行级抽取的可观测计数，仅测试使用：生产构建无此字段。
    #[cfg(test)]
    pub(crate) cache_stats: super::internal::CacheStats,
    /// 批大小计数，仅测试使用：断言命令批有条数上界（持续输出不得饿死帧与查询）。
    #[cfg(test)]
    pub(crate) batch_stats: super::internal::BatchStats,
}
