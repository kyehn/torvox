# 规范更新审查与远程控制协议研究（2026-12-16）

## 研究范围与依据

- 审查对象：2026-12-16 的提交 `docs: 更新文档`，改动为 `docs/specification/DESIGN.md` 与新增的 kitty Remote Control 规范；其后的规范整理提交 `docs(specification): 规范文件命名并整理格式与表述` 一并纳入差异审计。
- 仓库依据：`docs/specification/` 全部 7 份规范、`openspec/specs/session-list/spec.md`、`openspec/specs/osc-coverage/spec.md`、`openspec/specs/documents-provider/spec.md`、相关 Android/Rust 实现与测试、git 命名历史。
- kitty 一手来源：`docs/rc_protocol.rst`、`docs/remote-control.rst`、`kitty/remote_control.py`、`kitty/rc/` 下对应命令实现、`kitty/utils.py`、`tools/cmd/at/socket_io.go` 与 `tools/utils/sockets.go`。
- 上游 VT 依据：`native/Cargo.lock` 使用的 `libghostty-vt` 0.2.1 源码中的 `effect.rs`、`screen.rs`、`selection.rs` 及对应 FFI 定义。
- 审查方法：逐项对照提交差异并做 `--word-diff=plain` 复核；交叉检查规范、OpenSpec 与源码；运行 markdownlint、`openspec validate`、标题重复检查与空白检查；协议字段以 kitty 源码的 `protocol_spec` 及官方文档为准。
- 范围限制：本报告记录事实核对、差异审计、修改计划与待裁定问题，不代替维护者决定产品范围，也不直接修改 `docs/STATUS.md` 等受保护文件。

## 一、文件名大小写判定

结论：继续使用全大写 `docs/specification/REMOTE-CONTROL.md`。

依据：

- `docs/specification/` 下原有 6 份文档自目录建立时即为全大写（`BUILD.md`、`CONFIG.md`、`DESIGN.md`、`PROHIBITED.md`、`STYLE.md`、`TESTING.md`），历史中不存在大小写重命名，目标提交新增的小写 `remote-control.md` 是唯一例外。
- 全仓未发现引用 `docs/specification/remote-control.md` 或 `specification/REMOTE-CONTROL` 的路径，重命名为 `REMOTE-CONTROL.md` 不破坏任何调用方。
- 与同目录约定保持一致，避免对大小写敏感或排序规则不同的工具产生路径歧义。

已据此将文件统一为 `REMOTE-CONTROL.md`，并同步完成全部 7 份规范文档的标点、格式、错别字与表述整理，保留原规范语义。

## 二、目标提交逐项内容与仓库现状

| 能力面 | 目标提交的改动 | 仓库现状与核对结论 |
| --- | --- | --- |
| OSC 133 | 在设置中新增开关，默认关闭；监听 OSC 133 标记；上滑时显示上一条/下一条命令跳转按钮；长按可识别区域提供“扩选”到用户输入或命令输出 | 未发现原生事件桥接、命令边界或跳转/扩选 UI。`libghostty-vt` 0.2.1 已提供 `on_semantic_prompt`、`RowSemanticPrompt`/`CellSemanticContent` 与选区 `semantic_prompt_boundary`，本仓尚未接线或消费；`osc-coverage` 仍按“未声明，不立项”记录，与新的 `DESIGN.md` 声明不一致 |
| kitty Remote control | 新增默认关闭的开关与 `REMOTE-CONTROL.md` 规范 | 未发现 `kitty-cmd`、`KITTY_LISTEN_ON`、socket server 或协议实现；需要裁决命令子集边界与实现阶段 |
| 编辑 `termux.properties` / `colors.properties` | 点击调用外部文本编辑器，经 DocumentsProvider 修改文件，文件不存在时创建 | `TerminalDocumentsProvider` 已存在并支持查询、打开、创建、重命名、删除等操作；但设置页没有对应入口。`CONFIG.md` 仍规定不创建、不写入、不修改任何配置文件且启动时只读取一次，需要明确外部编辑路径与此约束的边界及编辑后是否重载 |
| 复制/分享超长文本 | 复制超长时仍取后段；并新增“如果是‘分享’行为时则保存到文件” | 复制已按 `CLIPBOARD_TEXT_MAX_LENGTH` 用 `truncateTextKeepingTail` 取后段；`SelectionManager.shareSelection()` 目前同样截断后通过 `Intent.ACTION_SEND` 发送 `EXTRA_TEXT`，没有保存文件的分支 |
| 拖入文件与剪贴板图片 | 拖入文件或剪贴板图片转换为输入路径，图片保存到缓存目录 | 未发现拖放监听、剪贴板图片读取或图片缓存实现；现有 `ClipboardAccess.kt` 处理文本剪贴板 |
| OSC 52 | 在 `DESIGN.md` 补充支持 OSC 52 | 已有实现：`native/src/terminal/output_processor.rs` 扫描读取请求，`Session::answer_clipboard_read` 写回应答，写入走上游回调与队列；已有 clipboard 测试与 `openspec/specs/osc-coverage/spec.md` 记录 |
| 会话标题 OSC 7 回退 | 标题优先使用 OSC 0/2，缺失时使用 OSC 7，并把 `/data/data/com.termux/files/home` 替换为 `~` | 与现有实现及规范直接冲突：`SessionDrawer.kt` 注明标题只来自 OSC 0/2 且 MUST NOT 使用 OSC 7；`openspec/specs/session-list/spec.md` 明确要求 OSC 7 不得充当标题 |
| OSC 9;4 进度条 | 会话列表条目底部显示 `OSC 9;4` 进度条 | 会话列表无进度条实现；`libghostty-vt` 0.2.1 已提供 `on_progress_report` 与 `ProgressReport`/`ProgressState`（Remove、Set、Error、Indeterminate、Pause），本仓尚未接线；`osc-coverage` 仍按“DESIGN 未声明”记录，现已冲突 |

## 三、kitty Remote Control 协议核对

- 传输与帧格式：官方 `kitten @` 客户端既支持 Unix/TCP/IP/fd socket，也在请求与响应中使用 `ESC P @kitty-cmd <JSON> ESC \` 的 DCS 包裹 JSON；socket 是传输通道，DCS 是消息帧格式，两者不是互斥关系。`KITTY_LISTEN_ON` 使用带协议前缀的地址（如 `unix:`），Linux 支持抽象命名空间 socket。
- 环境变量：官方客户端通过 `KITTY_LISTEN_ON` 定位远端 socket，通过 `KITTY_WINDOW_ID` 指明发起请求的窗口；本仓规范约定设置 `KITTY_LISTEN_ON=unix:@<socket-name>` 与 `KITTY_WINDOW_ID=<window-id>`。
- 请求字段：顶层常见字段包括 `cmd`、`version`、`no_response`、`kitty_window_id` 与 `payload`；异步请求通过 `async` 关联响应，流式请求通过 `stream: true` 与 `stream_id` 区分数据流。字段是否支持应以所选命令的官方实现为准。
- 命令子集核对结果（本仓规范列出的命令）：`ls` 支持环境变量过滤与匹配；`get-colors` 可读配置色；`focus-window` / `focus-tab`、`close-window` / `close-tab`、`set-window-title` / `set-tab-title`、`signal-child` 使用窗口或标签页匹配参数；`launch` / `new-window` 对应本仓新建会话，其中官方已将 `new-window` 标注为弃用并建议用 `launch`；`send-key` / `send-text` 需处理 payload 校验与不返回响应的语义；`scroll-window` 接收带单位的滚动量，官方还支持 `start`/`end` 与 `u`/`r` 单位。
- 已发现的规范字段错误：`REMOTE-CONTROL.md` 第 26 行把 `get-text` 的 `extent` 取值（`screen`、`all`、`selection`、`alternate`、`alternate_scrollback`）写成字段名，且遗漏 `extent` 字段。官方 `GetText.protocol_spec` 的字段为 `match`、`extent`、`ansi`、`cursor`、`wrap_markers`、`clear_selection`、`self`，其中 `extent` 取值包括 `screen`、`all`、`selection`、`first_cmd_output_on_screen`、`last_cmd_output`、`last_visited_cmd_output`、`last_non_empty_output`、`alternate`、`alternate_scrollback`；后四个命令输出取值依赖 shell integration（OSC 133）。实现前必须修正规范。
- 安全模型差异：kitty 官方文档说明，任何具备相应权限、能访问 socket 的程序都可控制 kitty；文件系统 Unix socket 依赖目录或文件权限，而 Linux abstract socket 没有文件系统权限。`REMOTE-CONTROL.md` 同时写明“不设安全机制”和“使用 Linux abstract socket”，在 Android 多应用环境下需确认系统隔离是否足够，或改用应用私有目录下的文件系统 socket 并限制权限；这是实现前必须决策的安全边界。
- 规范修正：已将 `REMOTE-CONTROL.md` 中可能被理解为“socket 与 DCS 二选一”的表述澄清为 socket 传输同样使用 DCS 包裹的 JSON 帧，同时保留“仅通过 socket 通信、不接受 TTY 转义序列”的应用约束。

## 四、变动差异审计与问题清单

### 目标提交与整理提交的边界

- 目标提交（2026-12-16 `docs: 更新文档`）只改动 2 个文件：`DESIGN.md` 与新增的 `remote-control.md`（共 +57/-2），没有代码、测试或 `openspec/` 改动。这是“规范先声明、实现未跟进”的直接原因，本次审计重点即核对每项声明与现状的差距。
- 后续整理提交修改 7 份规范并重命名 `remote-control.md` 为 `REMOTE-CONTROL.md`；`--word-diff=plain` 复核确认改动集中于标点、列表格式、错别字与语句通顺度，未新增能力或改变旧规范语义。
- 整理仍漏掉一处标题问题：`BUILD.md` 第 13 行 `## 构建` 与第 1 行 `# 构建` 同名（层级不同）；markdownlint 未检出，建议改为不重名的标题（如 `## 构建配置`），属格式修正而非语义修改。**已修（2026-12-18）**：第 13 行改为 `## 构建配置`，标题层级与语义不变，全仓无指向该锚点的引用。

### 已确认的现状差距

- OSC 52 已有实现，不属于缺口；目标提交只是把既有能力补入 `DESIGN.md`。
- `TerminalDocumentsProvider` 已支持创建、打开、查询、重命名、删除，配置编辑缺的是设置页入口、外部编辑器交互、`CONFIG.md` 约束例外及编辑后重载语义。
- `SelectionManager.shareSelection()` 已有 `CLIPBOARD_TEXT_MAX_LENGTH` 与取后段截断，但所有分享仍走 `EXTRA_TEXT`；没有超限时保存文件、URI 授权与清理逻辑。
- 拖入文件与剪贴板图片没有拖放监听、图片读取或缓存实现。
- 上游 `libghostty-vt` 0.2.1 已提供 `on_pwd_changed`（回调中经 `Terminal::pwd()` 读取原始 URI/路径）、`on_progress_report`、`on_semantic_prompt`，以及行/单元级 `RowSemanticPrompt`、`CellSemanticContent` 和选区 `semantic_prompt_boundary`。本仓无需自行解析 OSC 7/9;4/133，但需要补原生事件桥接、状态保存与 UI 消费；当前 `code-health` 明确记录这些回调“不采用/零消费者”，与新声明冲突。

## 五、修改计划

### Phase 0：决策冻结

先回答第六节 7 个问题；未决策的能力不进入实现切片。每项决定确定后，先更新 `docs/specification/` 与 `openspec/specs/`，再写测试与实现，避免再次出现规范与实现反向漂移。

### Phase 1：规范一致性（仅文档）

1. `REMOTE-CONTROL.md`：修正 `get-text` 的 `extent` 字段与完整取值清单；明确是否支持 `async`、`stream` 与 `new-window` 兼容别名；按安全决策改写 socket/访问约束。
2. `DESIGN.md` / `CONFIG.md`：按问题 1 决定 OSC 7 标题回退（保留则同步修改 `session-list` 规范、`SessionDrawer.kt` 注释与相关测试；否则删除新回退）；按问题 3 明确配置编辑例外、文件创建方与重载规则。
3. `DESIGN.md` / `osc-coverage`：按问题 4、6 写入 OSC 133 与 OSC 9;4 的开关、状态、清理及支持范围。
4. `BUILD.md`：修正第 13 行与一级标题同名的 `## 构建`。
5. `openspec/specs/`：同步 `session-list`、`osc-coverage`、`code-health` 与新增的 remote-control 能力规范，保持现行规范与 `DESIGN.md` 一致。

### Phase 2：实现切片（按依赖顺序）

| 切片 | 主要落点 | 关键点与验收 |
| --- | --- | --- |
| S1 OSC 7 标题回退 | `SessionDrawer.kt`、native 标题/pwd 查询或事件桥接、`session-list` 规范与测试 | `libghostty-vt` 的 `pwd()` 返回 shell 发出的原始字节，OSC 7 为 `file://` URI，需做 URI 解码、host 处理和 home 前缀替换；空值、非法 URI、非 `file` scheme 或非本机 host 的来源需定义回退规则；扩展已有会话标题与抽屉测试 |
| S2 配置编辑入口 | 设置页、配置仓库、`TerminalDocumentsProvider`、`CONFIG.md` 相关测试 | 明确文件不存在时创建、外部编辑器取消/保存/删除后的行为、返回应用后是否重载；用已有 `TermuxPropertiesRepositoryTest`、`SettingsScreenTest` 覆盖 |
| S3 分享超长文本保存文件 | `SelectionManager.kt`、缓存目录、分享 URI 授权与清理、`SelectionPayloadLimitTest` | 按问题 5 决定保存条件、文件名、MIME 类型与目录；授予 URI 权限并及时清理；不破坏未超限时的 `text/plain` 分享 |
| S4 拖入文件与剪贴板图片 | 终端页面拖放/输入桥接、剪贴板读取、缓存目录与测试 | 图片保存到缓存并转换为可输入路径；覆盖拖入文件、非图片、剪贴板为空、权限失败与缓存清理 |
| S5 OSC 133 | native `run.rs`/效果回调、事件桥接、Kotlin 会话状态与 UI、`get-text` 的 `last_cmd_output`、`osc-coverage` | 使用上游 `on_semantic_prompt`、`RowSemanticPrompt`/`CellSemanticContent` 与选区 `semantic_prompt_boundary`；实现开关默认关闭、上/下一条命令跳转、扩选、无可识别区域与重复事件处理；用 OSC 133 序列做针对性测试 |
| S6 OSC 9;4 进度条 | native `on_progress_report` 事件桥接、Kotlin 会话状态、`SessionDrawer` 进度条与测试 | 映射 Remove/Set/Error/Indeterminate/Pause 五种状态；明确百分比缺省、会话关闭、切后台、输出结束后的清理；补充进度状态渲染测试 |
| S7 kitty Remote control | 新增 native socket server/协议解析、会话映射与控制命令、Kotlin 开关与测试 | 按现行规范用 Linux abstract socket 与 `KITTY_LISTEN_ON=unix:@<socket-name>`；实现 DCS JSON 请求/响应、半包与单连接多请求、大小上限、错误响应、`match`、`KITTY_WINDOW_ID`；用协议帧夹具与真实 `kitten` 客户端互通验证兼容性 |

### Phase 3：验证与收尾

- 文档：运行 markdownlint 与 `openspec validate`，确认规范与规范能力文档一致。
- 代码：按 `TESTING.md` 先做针对性单测与必要的仪器化测试，不轻易运行完整 `connectedDebugAndroidTest`；每完成一个切片更新对应 `openspec/specs/` 与测试，不把未裁定内容写成既定约束。
- 每个切片单独提交并推送，提交前更新本报告与 `openspec/specs/research-ledger/spec.md` 的去向记录。

## 六、必要问题（决策前沿）

以下问题按依赖顺序列出；每项附推荐答案，回答“同意”即采用推荐。未回答前，Phase 2 对应切片不进入实现。

**裁定结果（2026-12-18）**：七项均按推荐答案裁定，已落到 `docs/specification/`（提交 `docs(specification): 消除规范冲突并明确边界`）：

| 问题 | 裁定 | 规范落点 |
| --- | --- | --- |
| Q1 OSC 7 标题回退 | 恢复旧约束：终端标题只来自 OSC 0/2，缺失时保持默认标题，不使用 OSC 7 或工作目录替代 | `DESIGN.md` 会话列表节 |
| Q2 kitty Remote Control 范围 | 保留已列命令子集；`new-window` 作为 `launch` 兼容别名；支持 `no_response`，不支持 `async`／`stream` | `REMOTE-CONTROL.md` 对象映射节与协议层节 |
| Q3 配置编辑边界 | 明确为用户主动触发的唯一例外：仅目标文件不存在时创建空文件，内容由外部编辑器写入，返回前台时重新读取并应用 | `CONFIG.md`、`DESIGN.md` 设置节与「不得修改用户文件」条 |
| Q4 OSC 133 | 以上游 `on_semantic_prompt` 与语义状态为唯一数据源；开关默认关闭且关闭时完全忽略；含上/下一条跳转与扩选 | `DESIGN.md` 设置节 OSC 133 条 |
| Q5 分享与缓存文件 | 仅超 `CLIPBOARD_TEXT_MAX_LENGTH` 时存缓存文件并一次性授权内容 URI；图片存独立缓存子目录并限制大小与总量 | `DESIGN.md` 文本选择条与拖入文件条 |
| Q6 OSC 9;4 进度语义 | 五种状态按区分度呈现，`Remove` 立即隐藏；不与 OSC 133 绑定；仅由 `Remove`、终端 reset、会话关闭或应用重启清理 | `DESIGN.md` 会话列表节 |
| Q7 远程控制安全边界 | 不用 abstract socket；改用应用私有目录下的文件系统 socket，目录 `0700`、socket `0600`，开关默认关闭 | `DESIGN.md` 设置节与 `REMOTE-CONTROL.md` 首节 |

Phase 1 随之完成：`BUILD.md` 同名标题已修（`## 构建` → `## 构建配置`）；`REMOTE-CONTROL.md` 的 `get-text` 已写明字段名为 `extent`。

### 裁定回退与现行口径（2026-12-18）

`docs(specification): 消除规范冲突并明确边界`（提交 `d33f6d1f`）已被 `c6a50082` 整体回退，随后 `86a2ee85` 按目标提交措辞补回 `CONFIG.md` 的总约束、`DESIGN.md` 的 OSC 133/配置编辑/分享与拖入文件条，以及 `REMOTE-CONTROL.md` 的 abstract socket 表述。`docs/specification/` 是现行行为的唯一准绳，故实现按回退后的口径：

- OSC 7 标题回退保留：标题优先 OSC 0/2，缺失时用 OSC 7 并把 home 换成 `~`；`openspec/specs/session-list/` 的「不得使用 OSC 7」随之作废（切片 S1）。
- kitty Remote Control 使用 Linux abstract socket，`KITTY_LISTEN_ON=unix:@<socket-name>`；文件系统 socket 方案随回退失效（切片 S7）。
- 拖入文件与剪贴板图片按现行条落地：图片保存到 `context.cacheDir` 目录并转换为输入路径（切片 S4）；单文件大小上限、缓存总量与过期清理未在现行规范中声明，不额外实现。
- OSC 133 与 OSC 9;4 的现行条只声明开关与交互，实现复用上游 `on_semantic_prompt` 与 `on_progress_report`，不重复实现 Ghostty 已有功能。

**Q1 · OSC 7 标题回退**
`DESIGN.md` 要求标题缺失时使用 OSC 7，并替换 home 前缀；这与 `session-list` 的 MUST NOT 及现有 `SessionDrawer.kt` 冲突。应保留新行为并同步修改规范、实现与测试，还是恢复旧约束？
**推荐答案**：恢复旧约束，标题只来自 OSC 0/2。旧约束是明确的 MUST NOT；OSC 7 表达工作目录，直接映射为标题会扩大信息暴露且语义不等价。若确需目录标题，应单独立项，并同步修改 `session-list` 规范、`SessionDrawer.kt` 注释与测试。

**Q2 · kitty Remote Control 范围**
首批需要实现哪些命令与协议特性？`new-window` 是否作为 `launch` 的兼容别名？是否需要 `async`、`stream`、`cancel_async`？`get-text` 是否一次支持全部 `extent`？socket 采用 Linux abstract socket 还是文件系统路径？
**推荐答案**：保留 `REMOTE-CONTROL.md` 已列命令子集；`new-window` 作为 `launch` 的兼容别名；首版支持 `no_response`，暂缓 `async` 与 `stream`，除非 `launch` 的 `wait_for_child_to_exit` 需要（如需要则只对该项支持 async）；`get-text` 先支持不依赖 OSC 133 的 `screen`、`all`、`selection`、`alternate`、`alternate_scrollback`，命令输出类 `extent` 随 Q4 一起上线；传输按 Q7 使用应用私有目录下的文件系统 socket，仅保留 `unix:` 前缀兼容 `kitten`。

**Q3 · 配置编辑边界**
通过外部编辑器经 DocumentsProvider 编辑配置文件，是否明确作为 `CONFIG.md`「不创建、不写入、不修改」的例外？文件不存在时由谁创建？编辑返回后是否要求立即重新加载配置？
**推荐答案**：明确为用户主动触发的唯一外部编辑例外；首次编辑时由应用经 `TerminalDocumentsProvider` 创建空文件，内容由外部编辑器写入；设置页不内嵌编辑器；从编辑器返回前台时重新读取并应用配置；外部删除文件后显示未配置状态，不自动重建。

**Q4 · OSC 133**
是否同时要求上一条/下一条跳转、扩选到用户输入/命令输出、`get-text` 的 `last_cmd_output` 与未开启开关时完全忽略标记？是否以上游回调与语义状态作为唯一数据源？需要确定命令边界识别、首页/末页行为与错误状态处理。
**推荐答案**：以上游 `on_semantic_prompt`、`RowSemanticPrompt`/`CellSemanticContent` 与 `semantic_prompt_boundary` 为唯一数据源，不自行解析 OSC 133；开关默认关闭且关闭时完全忽略标记；首版包含上一条/下一条跳转（到首尾时停在边界并禁用对应按钮）、扩选到 prompt/input/output、`get-text` 的命令输出类 `extent`；无标记或标记不完整时隐藏相关操作，不猜测边界。

**Q5 · 分享与缓存文件**
分享超长文本保存文件时，是仅在超过上限时保存还是所有分享都保存？文件放在哪个目录、使用什么文件名和 MIME 类型、如何授予 URI 权限、何时清理？拖入图片保存到缓存目录的命名与清理策略是什么？
**推荐答案**：仅在超过 `CLIPBOARD_TEXT_MAX_LENGTH` 时保存到缓存目录下的 `text/plain` 文件，通过受权限保护的内容 URI（复用现有 `TerminalDocumentsProvider` 或新增 `FileProvider`）授予一次性 `FLAG_GRANT_READ_URI_PERMISSION`；未超限继续使用 `EXTRA_TEXT`。文件名使用应用前缀加时间戳，启动时清理过期分享文件；拖入与剪贴板图片保存到独立缓存子目录，限制单文件大小与缓存总量，启动或会话结束时清理过期文件。

**Q6 · OSC 9;4 进度语义**
上游已有 Remove/Set/Error/Indeterminate/Pause 五种状态；UI 如何显示每种状态、百分比与未知进度？是否与 OSC 133 命令状态绑定？无输出、切后台或关闭会话后多久清除进度条？
**推荐答案**：`Set` 带百分比显示确定进度，`Set` 无百分比与 `Indeterminate` 显示不确定进度，`Error` 与 `Pause` 使用可区分的视觉状态，`Remove` 立即隐藏；不与 OSC 133 绑定；仅由 `Remove`、终端 reset、会话关闭或应用重启清理，不因切后台或普通输出自动清除；UI 更新做节流。

**Q7 · 远程控制安全边界**
`REMOTE-CONTROL.md` 写明“不设安全机制”并使用 Linux abstract socket。abstract socket 没有文件权限，Android 上是否确认 SELinux/应用隔离足以阻止其他应用连接？是否改用应用私有目录下的文件系统 socket 并限制权限，或至少要求用户显式开启且默认不监听？
**推荐答案**：不默认使用 abstract socket；改为应用私有目录下的文件系统 Unix socket，目录权限 0700、socket 权限 0600，并保持设置默认关闭、仅在用户显式开启时监听；`KITTY_LISTEN_ON` 使用 `unix:<绝对路径>`。Android 沙箱下其他应用无法访问私有目录，而 abstract socket 仅依赖 SELinux 隔离，不符合最小暴露原则。若必须兼容 abstract socket，应作为明确 opt-in 并单独做威胁评估。

## 七、实际测试记录

- `nix develop --command markdownlint-cli2 'docs/specification/*.md' 'docs/research/*.md'`：检查全部规范与本报告，0 issues。
- `openspec validate --specs --no-interactive`：56 项通过、0 项失败；`research-ledger` 存在 1 条既有警告（某 Requirement 文本超过 500 字符），非本次新增。
- 自定义 Markdown 审计：8 份文档未发现行尾空白或制表符；同一文档内标题文本查重发现 1 项同名标题（`BUILD.md` 的 `# 构建` 与 `## 构建`）；本报告 7 个问题均附推荐答案。
- `git diff --check`：通过。

## 八、结论与后续

- 规范文档的命名与文字整理已完成；`docs/specification/` 7 份文档通过 markdownlint。
- 目标提交中新声明的能力与现有实现之间的差距已全部裁定（见第六节裁定结果）：一类是明确的规范冲突或错误（OSC 7 标题回退、配置编辑约束、`get-text` 字段名），另一类是已声明但尚未实现或尚未拆分 OpenSpec 能力面的功能（OSC 133、kitty Remote Control、分享文件、拖入图片、OSC 9;4 进度条）。裁定的规范侧改动已被 `c6a50082` 回退，现行口径见第六节「裁定回退与现行口径」；`BUILD.md` 同名标题已按格式修正处理。
- 已落地切片：S2 配置编辑入口（外部编辑器经 DocumentsProvider 修改配置文件）、S3 分享超长文本写入缓存文件并授予一次性内容 URI、S6 OSC 9;4 进度条；未落地切片：S1 OSC 7 标题回退、S4 拖入文件与剪贴板图片、S5 OSC 133、S7 kitty Remote control。
- 上游 `libghostty-vt` 已提供 OSC 133 与 OSC 9;4 所需回调与语义数据，实现应优先复用这些能力，而非自建解析器；OSC 7 标题回退按现行规范实现（标题优先 OSC 0/2，缺失时用 OSC 7）。
- Phase 2 的实现切片按现行规范推进：每片独立测试、提交并推送，并同步 `openspec/specs/` 的现行规范。
