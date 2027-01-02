# libghostty-vt API 清单

## 0. 来源与口径

- 上游：<https://github.com/Uzaaft/libghostty-rs>，crate `libghostty-vt`（安全封装 `libghostty-vt-sys`，对 C 库 libghostty-vt 的 FFI 绑定）。
- 本项目经 `native/Cargo.toml` 的 `rev` 字段钉住 master（2027-01-02 对齐，rev `cc3f883`；相对 `d02969b` 仅 `vt` 的 TerminalView 拆分（上游 #151）：`Terminal` 保留为所有权句柄，多数方法迁至无尺寸视图 `TerminalView`，经 `Deref` 强转对既有 `Terminal` 调用点透明，effect 回调与 `key`/`mouse` 编码器入参改为 `&TerminalView<'_>`），特性 `vendored` + `log` + `png`（`vendored` 编译随 crate 捆绑的 C 源，不依赖系统共享库），无本地补丁。
- 统计口径：对 `crates/libghostty-vt/src` 中手写 `pub` 声明做静态枚举（`pub(crate)`/`pub(super)`、`#[cfg(test)]` 模块、trait 实现与私有 `io`/`sys` 子模块不计；`pub use` 按导出名逐个计；公开字段计入；宏展开生成的方法未计入）。`d02969b` 口径手写公开项 **763** 个；`cc3f883` 的 TerminalView 拆分在其上新增 `TerminalView` 类型、对应根导出名与 `IncrementalDecoder::terminal_mut`，其余为方法迁移与签名变更。该版本把大量终端查询与渲染迭代器迁到 `value` 宏与 `render` 宏，实际可调用 API 多于静态声明数。
- 本仓接线程度可复现口径（对 `native/src` 全部 `.rs` 计）：**显式 `use libghostty_vt::` 导入名与正文全限定路径 `libghostty_vt::…` 合并去重后覆盖上游路径**；因代码经 `internal/mod.rs` 统一 `use` 后由 `super::` 再导出给兄弟模块，该口径系统性低估真实接线范围，逐项证据见 §2。
- 目标：只接入“本仓需要且能降低本地复杂度/提高正确性”的 API；不为覆盖率而接线，不引入会话持久化等被禁止能力（见 `docs/specification/PROHIBITED.md`）。

## 1. 模块总览（上游当前 pin）

| 模块 | 公开项 |
| --- | ---: |
| `effect` | 145 |
| `render` | 72 |
| `mode` | 55 |
| `color` | 46 |
| `kitty::graphics` | 42 |
| `terminal` | 42 |
| `mouse` | 38 |
| `selection::gesture` | 38 |
| `key` | 36 |
| `selection` | 33 |
| `(root)` | 32 |
| `snapshot` | 25 |
| `search` | 20 |
| `style` | 17 |
| `grid_ref` | 14 |
| `build_info` | 12 |
| `value` | 12 |
| `fmt` | 11 |
| `osc` | 11 |
| `sgr` | 10 |
| `paste` | 9 |
| `sys` | 9 |
| `screen` | 8 |
| `terminal::keys` | 6 |
| `alloc` | 5 |
| `point` | 5 |
| `report` | 5 |
| `error` | 2 |
| `focus` | 2 |
| `kitty` | 2 |
| `unicode` | 2 |
| 合计 | 766 |

说明：`io` 与 `sys` 下的 `log`/`png`/`secure_random_source` 为私有模块，公开项经 `sys::{LOGGER, Level, Logger, PNG_DECODER, RustPngDecoder, ...}` 再导出，已并入 `sys` 计数；`screen::Cell` 现定义在 `screen.rs`，不再单列。旧版 `PointCoordinate`/`PointSpace` 对应 `point::Coordinate`/`point::Space`（本仓用别名适配）。新版 `value` 模块以 `Source`/`Target`/`Getter`/`Setter` 泛型访问器承载终端查询。

## 2. 已使用 API（按能力域）

调用点主要位于 `native/src/terminal/ghostty_terminal/internal/`（VT 主循环、命令、渲染、选区、Kitty）、`native/src/terminal/session/`、`native/src/terminal/test_helpers.rs`、`native/src/render/` 与 `native/src/android/ffi/`。`internal/mod.rs` 集中了大部分上游 `use`，兄弟模块经 `super::` 取用；其余直连点是各测试模块（`key`/`color::Rgb`）、`theme` 的 `color::Rgb` 与 `android/logging.rs` 的 `sys::Logger`/`sys::LOGGER` 接线。此处列出的都是源码中可验证的已接线项，不是上游清单。

### 2.1 终端与输出

- `Terminal`/`TerminalView`::{new, vt_write, resize, reset, rows, cols, total_rows, scrollback_rows, cursor_x, cursor_y, title, active_screen, is_cursor_visible, is_mouse_tracking, scrollbar, mode, set_mode, default_fg_color, set_default_fg_color, default_bg_color, set_default_bg_color, default_cursor_color, set_default_cursor_color, set_default_color_palette, default_color_palette, color_palette, set_default_cursor_style, set_scrollback_max_lines, set_scrollback_max_bytes, scroll_viewport, grid_ref, point_from_grid_ref, kitty_graphics, set_selection, selection, paste}`（`cc3f883` 起多数方法定义在 `TerminalView`，`Terminal` 经 `Deref` 强转透明直达）。
- effect 回调经 `Terminal::register_effects` 链式登记（`internal/run.rs` 的 `install_effects`）：`on_pty_write`、`on_bell`、`on_progress_report`、`on_clipboard_write`、`on_clipboard_read`、`on_desktop_notification`、`on_program_status`、`on_semantic_prompt`、`on_reset`、`on_size`、`on_color_scheme`、`on_render_hold`、`on_xtversion`、`on_title_changed`、`on_pwd_changed`；回调入参为 `&TerminalView<'_>`。
- `terminal::{ScrollViewport, CursorStyle}`（滚动 Top/Bottom/Delta 与主题光标 Block/Bar/Underline）、`mode::{Mode, Kind}`（模式位查询/设置，含 `BRACKETED_PASTE`/`FOCUS_EVENT`/`SYNC_OUTPUT`/`COLOR_SCHEME_REPORT`；`Mode::new`/`Kind::Dec` 仅测试使用）、`report::SizeReportSize`（`on_size` 回调回答 XTWINOPS）。
- 剪贴板写（OSC 52）：`effect::ClipboardWrite` 及其 `location()`/`contents()`/`reply()` 方法、`effect::ClipboardLocation::{Standard, Primary, Selection}`、`effect::ClipboardWriteError::Busy`（通道满时回 `Err`，不静默）。`ClipboardContent`/`ClipboardContents` 两种类型不具名出现（contents 迭代产物直接按字段读 `mime`/`data`）。
- 剪贴板读（OSC 5522）：`effect::ClipboardRead` 及其 `mimes()`/`list()`/`location()`/`reply()` 方法、`effect::ClipboardMime`、`effect::ClipboardReplyContent`、`effect::ClipboardReadError::{Busy, Unsupported, IoError}`。同步回调契约：登记单槽并经读请求通道请宿主答复，有界等待 2s；超时/忙/宿主失败分别回 Busy/Busy/IoError。只服务 text/plain。
- 剪贴板粘贴（mode 5522）：`Terminal::paste` 与 `paste::Options::new().with_allow_unsafe(true)`（`internal/commands.rs` 的 `apply_paste_clipboard`）；`allow_unsafe` 因 PROHIBITED 禁止粘贴确认对话框，保持直接粘贴。5522 开且读效果已装时上游发 paste event 并登记一次性读授权，输出经 `on_pty_write` 进应答缓冲逐帧回写。
- 默认色与光标：`set_default_fg_color`/`set_default_bg_color`（主题推送；上游不处理 OSC 10/11 默认色，调色板覆盖 OSC 4 由上游处理）、`set_default_cursor_color`/`set_default_cursor_style`、`set_default_color_palette`/`default_color_palette`/`color_palette`。`default_fg_color`/`default_bg_color`/`default_cursor_color`/`default_color_palette` 用于 kitty `get-colors --configured`，跳过运行期 OSC 覆写。

### 2.2 渲染快照与单元提取

- `render::{RenderState, Snapshot, RowIterator, CellIterator, ImageIterator, ImageProtocol}`：脏行走 `RowIteration::next_dirty`（约 10 处），单元颜色/样式/选中态经 `CellIteration::{fg_color, bg_color, style, is_selected}` 读出，`Snapshot::image_placements_generation` 用于帧同步戳。光标样式取自 `Snapshot::cursor_visual_style()` 返回的 `terminal::CursorStyle`（旧 `render::CursorVisualStyle` 已移除）。**`DirtyState`/`CellFg`/`CellBg`/`StyleSet`/`render::Cursor` 没有引用**——颜色与样式一律经迭代方法读出。
- `screen::{Screen, CellWide}`（活动屏判定、宽字符列宽；`Screen::Alternate` 判定于帧构建）、`style::{Style, StyleColor, Underline, Id}`（下划线形状直接按枚举判定，不再维护本地布尔包装；`style::Id` 用作样式缓存键）。
- `point::{Point, Coordinate, Space}`（本仓别名 `PointCoordinate`/`PointSpace`）用于 `grid_ref`、历史/视口寻址与坐标换算。
- 单元字形：`CellIter::codepoint()` 现返回 `char`，本仓以 `u32::from` 转成字形索引。

### 2.3 选区与搜索

- `selection::{Selection, Order, SelectWord}` 与 `Terminal::{select_word, select_all, set_selection}`：词选由 `Terminal::select_word(grid_ref)` 返回的 `SelectWord` builder 经 `finish()` 取边界（旧 `SelectWordOptions` 已移除），全选走 `select_all`；`Selection::new`+`to_ordered(Order::Forward)` 排序后用 `set_selection` 安装，矩形选区由本仓 `SELECTION_RECTANGLE`（`bool`）表达。
- `search::{Search, MatchBuffer, Scroll}` 与 `Search::snapshot` / `Snapshot::{selected_match, terminal}`：终端内增量搜索与高亮命中；命中集合以本仓 `SearchMatch` 镜像交 Kotlin 侧（无全量一次性取回，滚动状态走 `Scroll`）。
- 选区文本导出走 `fmt::Formatter`（见 2.6）。

### 2.4 输入、焦点、粘贴与上报

- `key::{Encoder, Event, Key, Action, Mods}`：按终端模式编码按键。`Encoder::set_options_from_terminal` 在每个事件前从活体终端同步 DECCKM、keypad、alt ESC 前缀、modifyOtherKeys 状态与 kitty 键盘协议标志，故 `set_kitty_flags`/`set_modify_other_keys_state_2` 两个显式 setter 不必单独调用——kitty 键盘协议与 modifyOtherKeys 状态 2 均已接线，用例见 `key_encoding_tests.rs` 的 `kitty_disambiguate_reports_escape_by_codepoint` 与 `modify_other_keys_state_two_wraps_modified_chars`。`set_macos_option_as_alt` 未接线：macOS Option→Alt 无产品需求，且上游每次 `set_options_from_terminal` 会把它复位为 False。Android `KeyEvent` 不属上游，经本仓映射逐字段写 `key::Event`。
- `mouse::{Encoder, Event, Action, Button, Position, EncoderSize}`：鼠标编码跨事件复用，`Encoder::set_options_from_terminal` 同步跟踪模式与编码格式，`EncoderSize` 写入当前网格像素（尺寸写不进编码器时丢这一事件并记日志，不沿用过期尺寸）。`mouse::TrackingMode`/`Format` 不具名——二者取自终端活体状态，本仓不手选。
- `focus::{Event}`：焦点开关由 `Mode::FOCUS_EVENT` 判定；获焦/失焦分别映射为 `Event::Gained`/`Event::Lost`，经 `Event::encode` 写入三字节栈缓冲后直写子 PTY。`focus_event_reports_gained_and_lost_after_mode_1004_is_flushed` 先确认模式变更已排空，再覆盖两种完整输出。
- `paste::encode`：括号化编码（含 `OutOfSpace` 扩容重试）；`paste::Options`/`Terminal::paste` 的接线见 §2.1，`paste::is_safe` 未接线的原因见 §3。
- `report::{ColorScheme, SizeReportSize}`：主题明暗变化主动上报 `CSI ? 997 ; 1|2 n`（`COLOR_SCHEME_REPORT` 模式开启时）；`OnColorScheme` 应答 CSI ?996 查询；on_size 回答 XTWINOPS 尺寸查询。
- `effect::OnXtversion`：XTVERSION（CSI > q）应答本应用名而非库名，程序不致按 Ghostty 行为差异分支。
- `effect::OnRenderHold`：mode 2026 保持镜像，发布路径据此不发中间帧。
- `effect::OnTitleChanged`/`OnPwdChanged`：OSC 0/2 与 OSC 7/9/1337 变化写入 `TitlePwdCache` 共享缓存，`GhosttyTerminal::title()` 与批量 `getSessionTitles` 直读缓存，不经查询通道轮询 VT 线程；RIS 重置时上游不发标题/pwd 变更，由 `OnReset` 清缓存并清程序状态与进度。
- `effect::OnProgramStatus`：OSC 7501 程序状态复制进记录集供宿主收割（会话列表呈现）；未知状态/种类限频日志丢弃，不 panic。
- `effect::OnSemanticPrompt`：无条件注册（不随 OSC 133 开关），仅用于新主提示符使 OSC 7501 working/blocked 记录失效，不改变语义提示显示与开关语义。

### 2.5 Kitty 图形

- `Terminal::kitty_graphics` 现返回 `Result<Graphics>`（不再包 `Option`），取得 `kitty::graphics::{Graphics, Image}` 与 `PlacementIterator`，读取可见放置与图像元数据；`render::{ImageIterator, ImageProtocol}`（纹理传输协议判别与放置图迭代）与 `Snapshot::image_placements_generation`（帧构建同步戳）配套。
- PNG 解码器：库加载（`.init_array`）时经 `sys::PNG_DECODER.install_with(|| Box::leak(Box::new(sys::RustPngDecoder::new())))` 安装（旧的 `kitty::graphics::set_png_decoder` 已移除）。
- 像素格式：`ImageFormat::{Rgba, Rgb, Gray, GrayAlpha, Png}`。
- 上游不向内嵌方暴露 APC 命令解析类型（`Command`/`Response`/`CommandData`/`ControlData` 不是公共类型：kitty 指令随 VT 流由上游状态机处理）。本仓对 kitty 只做：清屏前撤下可见放置（`DELETE_VISIBLE_PLACEMENTS`/`d=I` 字节序列）、放置/图像采集、生成戳给帧构建。

### 2.6 其它

- 日志：`android/logging.rs` 实现 `sys::Logger`，在 `JNI_OnLoad` 时以 `sys::LOGGER.install(&GHOSTTY_LOGGER)` 安装（上游改为静态 `SysFunc` 槽位，旧的 `set_logger` 已移除）；消息经 Rust `log` facade 落到 Android logcat，`sys::Level` 用于级别映射。`sys::LogStderr`/`sys::TracingLogger` 未使用。
- `error::Error`：统一错误传播与日志。
- `fmt::Formatter`：选区复制时把选中范围格式化为纯文本导出（`set_selection`/`set_unwrap`/`set_trim` + `format_alloc`）。

## 3. 未使用但应关注的 API（结论与取舍）

| 模块/项 | 结论 | 理由 |
| --- | --- | --- |
| `report` 其余报告类型 | 暂不接入 | 当前仅需配色变化主动上报；其它报告由终端查询/应答路径按需补。 |
| `effect::DesktopNotification`（OSC 9/777 桌面通知） | 采用 | `docs/specification/DESIGN.md` 软件节要求处理 OSC 9 等通知；回调注册见 `ghostty_terminal/internal/run.rs`，分派见 `runtime/DesktopNotificationPlayer.kt`，规约见 `desktop-notification`。 |
| `effect::ProgressReport`/`ProgressState`（OSC 9;4 进度回调） | 采用 | 回调注册在 `ghostty_terminal/internal/run.rs`（`on_progress_report`），`ghostty_terminal/progress.rs` 锁存最近一条，Kotlin 经 `decodeSessionProgress` 在会话列表按状态呈现；未知上游状态记日志丢弃，规约见 `session-list` 的「OSC 9;4 进度呈现」。 |
| `screen::RowSemanticPrompt`/`CellSemanticContent` 与 `Terminal::select_output`（OSC 133） | 采用 | 设置默认关闭时完全忽略；开启后按上游语义状态查询提示行与扩选边界，不自建 OSC 133 解析；输出区直接走上游 `Terminal::select_output` 派生的选区（裁到实际输出文本，不逐行逐列扫描），输入区因上游无跨硬换行接口且 `select_line` 仅覆盖软换行当前行（不等价）仍按行/格语义状态收集连续输入行。实现见 `ghostty_terminal/internal/selection.rs` 的 `Query::SemanticPromptRows`/`Query::SemanticSelectionBounds`；`effect::OnSemanticPrompt` 无条件注册，仅用于 OSC 7501 working/blocked 在新主提示符时失效，不改变显示与开关语义，规约见 `code-health` 与 `osc-coverage`。 |
| `effect::OnProgramStatus`（OSC 7501 程序状态回调） | 采用 | 回调复制进记录集供宿主收割，会话列表呈现状态符号/胶囊文本；未知状态限频日志丢弃，规约见 `session-list`。 |
| `Terminal::pwd`（OSC 7 工作目录） | 采用 | 会话标题在 OSC 0/2 缺失时回退 OSC 7 的 `file://` URI（百分号解码、home 前缀折叠为 `~`）；标题与 pwd 同存 `TitlePwdCache`，一次取回。 |
| `effect::OnTitleChanged`/`OnPwdChanged`（OSC 0/2 与 OSC 7 回调） | 采用 | 写入 `TitlePwdCache` 共享缓存（`internal/run.rs`），`GhosttyTerminal::title()` 与批量 `getSessionTitles` 直读缓存；RIS 重置时上游不发变更，由 `OnReset` 清缓存。 |
| `effect` 的其余设备属性类型 | 暂不接入 | 只需剪贴板读写、响铃、桌面通知、进度、程序状态、尺寸/配色上报、XTVERSION、渲染保持与标题/pwd 缓存，其余由上游状态机消费，直接解析会重复。 |
| `paste::is_safe` | 暂不接入 | 与终端状态无关的保守拒绝规则；`paste::encode` 已逐字节中化 NUL/ESC/DEL 等不安全控制字节为空格，接线收益不足。 |
| `paste::Options`/`Terminal::paste` | 采用 | mode 5522 剪贴板粘贴走上游 `Terminal::paste`（`internal/commands.rs` 的 `apply_paste_clipboard`）；`allow_unsafe(true)` 因 PROHIBITED 禁止粘贴确认对话框，保持直接粘贴。 |
| `grid_ref::TrackedGridRef` | 暂不接入 | 选区/搜索已由 `selection`+`search` 覆盖；渲染期 grid_ref 均为帧内瞬态引用，无跨帧跟踪需求。 |
| `terminal::Terminal::set_default_cursor_blink` | 不接入 | 光标闪烁由子进程 DECSCUSR 与上游默认决定，本仓主题层只下发样式，无独立「光标闪烁」设置项。 |
| `snapshot` | 不接入 | 会话/状态持久化在本仓被禁止，且与现有生命周期冲突。 |
| `osc`/`sgr` 低层解析类型 | 不直接接入 | `Terminal::vt_write` 与回调已覆盖所需语义；直接解析会重复上游状态机。 |
| `selection::gesture`、`build_info`、`alloc` 与 `sys` 其余项 | 不接入 | 无产品需求或已有等价实现；`sys` 仅用日志与 PNG 解码器安装点。 |
| `Terminal::memory_usage`、调试/诊断扩展 | 可按需 | 仅在出现内存诊断需求时接线，避免无谓探针。 |

## 4. 本次对齐带来的本地代码收敛

- 日志接线改为实现 `sys::Logger` 并调用 `sys::LOGGER.install`，不再使用已移除的 `set_logger`。
- PNG 解码器安装改走 `sys::PNG_DECODER.install_with`；`Terminal::kitty_graphics()` 改为直接处理 `Result<Graphics>`。
- `scroll_viewport` 改为处理 `Result`，错误显式记日志；越界滚动由上游静默钳制。
- 光标视觉样式改从 `Snapshot::cursor_visual_style()` 取 `terminal::CursorStyle`，不再依赖 `render::CursorVisualStyle`。
- 词选改用 `SelectWord` builder；`Search` 生命周期参数减为一；`CellIter::codepoint()` 返回 `char`，本仓按 `u32::from` 转换。
- 焦点序列改用 `focus::Event::encode`，删除本地 `CSI I`/`CSI O` 字面量；启用路径以 `FlushAck` 同步状态并覆盖获焦与失焦。
- 进度上报接入 `on_progress_report` 回调（锁存最近一条供宿主按帧读取），Kotlin 会话列表呈现进度/错误/不确定状态，不自行解析 OSC 9;4。
- OSC 133 语义提示走上游 `screen` 语义状态查询与 `Terminal::select_output`（输出区扩选），只在设置开启时执行并复用 Kotlin 侧滚动定位，不自建解析；输入区上游无跨硬换行的派生接口，按行/格语义状态收集连续 Input 行。`OnSemanticPrompt` 回调仅用于 OSC 7501 失效，不随开关。
- 标题与 OSC 7 工作目录由 `OnTitleChanged`/`OnPwdChanged` 回调写入 `TitlePwdCache` 共享缓存，`title()` 与批量 `getSessionTitles` 直读缓存用于标题回退，不经查询通道轮询 VT 线程；RIS 重置由 `OnReset` 清缓存与程序状态/进度。
- XTVERSION 应答本应用名（`OnXtversion`），mode 2026 保持镜像（`OnRenderHold`），OSC 5522 剪贴板读写（`OnClipboardRead` 与 `Terminal::paste`）均走上游 effect/粘贴路径，不自行解析。

## 5. 维护约定

- 升级 pin 后：先 `git diff` 上游 `crates/libghostty-vt/src` 的 `pub` 面，再按「能消除本地重复/提高正确性」筛选接入点，最后同步本文件的 pin 日期、计数与结论。
- 计数口径固定：上游公开项按 `crates/libghostty-vt/src` 手写 `pub` 声明枚举（排除 `pub(crate)`/`pub(super)`、`#[cfg(test)]` 模块、trait 实现与私有 `io` 及 `sys` 子模块，`pub use` 按导出名逐个计，公开字段计入，宏展开生成的方法不计）；本仓接线按 `native/src` 的 `use libghostty_vt::…` 导入名与正文全限定路径计。
- 禁止把「未使用项数量」当作目标去强行接线；禁止为使用 API 而绕开上游回调/状态机语义。
- 若后续引入搜索 UI、更多 Kitty 能力或鼠标手势，优先复用 `search`/`kitty::graphics`/`selection::gesture` 的既有抽象，并在此文档补充“已使用/暂不接入”的理由。
