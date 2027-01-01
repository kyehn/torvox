# osc-coverage Specification

## Purpose

OSC 段的处理归属与核对表：每个常见 OSC 段在本仓的行为归属（上游解析并观察／上游处理且有测试／默认色归内嵌方走原生 setter／本仓收割应答／不接）与可复核依据。本仓不自建 OSC 解析器，核对表使各段的归属可脱离代码检索直接读到。

## Requirements

### Requirement: OSC 覆盖逐项核对

外部终端生态的 OSC checklist（xterm/ECMA-48 常见段：0/1/2、4、7、9、10/11/12、
52、104、133、1337、777）MUST 在本规范内有一张逐项核对表，写明每一段在本仓的
行为归属（上游解析并观察 / 上游处理且有测试 / 默认色归内嵌方走原生 setter /
本仓收割应答 / 不接）与可复核依据（文件与行号）。表 MUST 覆盖各段而非概括表述；
上游不处理或本仓不消费的段 MUST 注明理由，MUST NOT 留空。

生态参照面为 `8dmusichannels-star/terminator` 的 OSC 注释清单（该仓 CI 虚假绿灯、
零测试资产，仅其 checklist 构成对照）；判定口径与「上游 API 取用判定登记」一致——
本仓不自建 OSC 解析器（VT 输入预处理层见 `ghostty_terminal/internal/input_filter.rs`），
除 OSC 52 读取请求的收割外不再自研识别。

#### Scenario: 某段 OSC 的行为可脱离代码检索直接读到

- **WHEN** 复查某个 OSC 段在本仓的行为
- **THEN** 在「OSC 覆盖逐项核对」表内读到该段的行为归属与文件行号依据，
      MUST NOT 需要先翻归档变更或全仓 grep

#### Scenario: 上游不处理的段注明归属

- **WHEN** 某 OSC 段的语义上游不处理（如默认色查询）
- **THEN** 表内 MUST 写明其归属（内嵌方）与本仓的置色入口（原生主题 setter），
      MUST NOT 记为「上游处理」

核对表如下。

| OSC 段 | 本仓行为 | 依据 |
| --- | --- | --- |
| 0 / 2（图标名 / 窗口标题） | 上游解析；标题经 `Query::Title`（返回 `(title, pwd)`）与快照 `title` 观察 | `internal/dispatch.rs` 的 `Query::Title` 与快照 `title`；`tests/grid_text.rs`、`tests/osc_notification.rs`、`tests/selection_search.rs` 的 OSC 0/2 标题可读用例（含跨分块重组）；`tests/osc_pwd.rs` 的同次取回用例 |
| 1（图标名查询） | 上游解析；本仓无消费者，不另设查询 | 标题查询已承载用途；`on_title_changed` 类回调不采用见「上游 API 取用判定登记」 |
| 4（调色板覆盖） | 上游处理且有测试钉住生效路径 | `internal/run.rs` 初始主题注释；`internal/tests.rs` 的 `osc4_palette_override_reaches_dumped_grid` |
| 7（工作目录） | 上游解析；会话标题回退消费：标题缺失时取 `Terminal::pwd()` 的 `file://` URI，百分号解码并把会话 home 前缀折叠为 `~`；透传行为有测试 | `docs/specification/DESIGN.md` 会话列表节「终端标题通过 OSC 0/2 获得，缺失时使用 OSC 7，并将 home 替换为 `~`」；`internal/dispatch.rs` 的 `Query::Title` 双项应答、`android/ffi/render/session_ops.rs` 的 `session_display_title`；`tests/osc_pwd.rs` 与 JNI 冒烟测试的回退用例；`on_pwd_changed` 不采用见「上游 API 取用判定登记」 |
| 8（超链接） | 上游解析；本仓经 `hyperlink_at` 查询网格单元 URI | `internal/selection.rs` 的 `hyperlink_at_impl`（4KiB 内联缓冲 + 越界精确重读） |
| 9（iTerm2 通知） | 上游解析并观察：本仓注册 `on_desktop_notification` 回调，通知按会话归属投递 | `docs/specification/DESIGN.md` 软件节要求处理 OSC 9 通知（前台 Toast、后台系统通知、点击切换会话）；回调注册见 `ghostty_terminal/internal/run.rs`，分派见 `runtime/DesktopNotificationPlayer.kt`，规约见 `desktop-notification` |
| 9;4（ConEmu 进度上报） | 上游解析并观察：注册 `on_progress_report` 回调，最近值锁存后按会话上报，Kotlin 按状态渲染 | `docs/specification/DESIGN.md` 会话列表节已按裁定写明五种状态的呈现与清理语义（该研究报告的处置见 `research-ledger` 同名索引行）；回调注册见 `ghostty_terminal/internal/run.rs`，最近值锁存见 `ghostty_terminal/progress.rs`，Kotlin 解码与渲染见 `session-list` 的「OSC 9;4 进度呈现」，测试见 `tests/osc_progress.rs` |
| 10 / 11 / 12（默认前背景色 / 光标色查询与设置） | 上游不处理，默认值归内嵌方；本仓经原生主题 setter 置默认色 | `internal/run.rs` 初始主题段落三处注释（默认色归内嵌方、OSC 4 覆盖归上游、故走原生 setter 而非手写 OSC 序列） |
| 52（剪贴板读写） | 写走上游回调；读取请求由本仓扫描器收割并拼帧应答；扫描器跟踪 VT 字符串状态（DCS/APC/SOS/PM 载荷与普通 OSC 内的伪序列不拦截）；序列内 ESC 中止时整段原样透传不应答，与 VT 解析状态保持一致 | `pty-lifecycle`「OSC 52 读取请求的收割与应答须对每个会话有界」；`ghostty_terminal/internal/input_filter.rs` 的 OSC 52 扫描及其 `escape_aborted_osc_is_passed_through_and_following_read_is_collected`、`osc52_write_and_other_oscs_pass_through` 测试 |
| 104 / 110 / 111 / 112（色重置） | 上游处理；跨分块重组有测试 | `tests.rs` OSC color reset 跨分块用例 |
| 133（shell 集成标记） | 上游解析；本仓消费行级与 cell 级语义状态（提示行探测、上/下一条跳转、长按扩选），不注册回调 | `docs/specification/DESIGN.md` 设置节：以上游语义状态为唯一数据源、开关默认关闭且关闭时完全忽略语义提示，含上/下一条跳转与扩选；「回到底部」跳转按钮独立于 OSC 133 开关，上滑浏览时可单独显示。已接线：`Query::SemanticPromptRows` 与 `Query::SemanticSelectionBounds`（`internal/selection.rs`，备用屏恒空；输出区扩选复用上游 `Terminal::select_output`，输入区覆盖连续 Input 行，不逐行全表扫描）经 JNI 暴露；Kotlin 在滚动静默后防抖刷新并显示右下角横向排列的跳转按钮（无提示标记时只显示已启用的「回到底部」），长按菜单按落点提供「扩选」，且网格上无任何标记时不扩选（上游对无标记单元格默认 Output）。上/下一条 MUST 按输入法弹出后的实际可见区域选择相邻提示并定位目标，目标提示 MUST NOT 落在可见区域外或跳回自身。注册 `on_semantic_prompt` 仅用于 OSC 7501 working/blocked 在新 primary prompt 时失效，不改变语义提示显示与开关语义 |
| 777（rxvt 桌面通知） | 上游解析并观察：走上游 `on_desktop_notification` 回调（同 OSC 9） | 上游 `rxvt_extension.zig` 把 `777;notify;标题;正文` 归到 `show_desktop_notification`，与 OSC 9 同一条命令 |
| 7501（程序状态） | 上游解析；本仓注册 `on_program_status` 与 `on_reset`，Rust 维护记录并以 `program_status` 全量快照事件双路投递事件/通知队列 | 记录语义：clear 删子树（空 id 删全部）、idle 无状态、最多 256 条淘汰最久未更新、RIS 清除、working/blocked 在新 primary prompt 或进程回收时失效、无 app 继承最近祖先；契约字段 `id/state/kind/progress/app/title/message`，缺失为 null；呈现与通知见 `session-list`、`desktop-notification` |
| 5522（kitty 剪贴板） | 写走上游 `on_clipboard_write`（只接受文本表示）；读走 `on_clipboard_read` 同步回调：登记单槽、经既有读请求通道请宿主答复、有界等待 2s，只服务 text/plain，targets 列表只报 text/plain，忙/超时回 Busy、宿主失败回 IoError | OSC 52 读仍走输入过滤器异步拦截，不经同步回调 |
| 1337（iTerm2 媒体 / 通知） | 不接：零消费者 | 上游 `iterm2.zig` 只实现 `Copy` 与 `CurrentDir`，通知类负载（`RequestAttention`）上游记为未实现；本仓不消费 |
| 99（kitty 桌面通知） | 不接：上游未暴露回调 | 上游解析器识别为 `CommandType::KittyDesktopNotification`（`osc.rs`），但绑定未向嵌入方暴露回调，本仓无法采集 |

#### Scenario: 新增 OSC 消费者时先补 DESIGN

- **WHEN** 拟为某个 OSC 段新增本仓消费者（如 cwd 展示、桌面通知）
- **THEN** MUST 先在 `docs/specification/DESIGN.md` 声明该功能再接线，
      MUST NOT 以「上游已解析」为由直接消费
