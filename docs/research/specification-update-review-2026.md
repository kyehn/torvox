# 规范更新审查与远程控制协议研究（2026-12-16）

## 研究范围与依据

- 审查对象：2026-12-16 的提交 `docs: 更新文档`，改动为 `docs/specification/DESIGN.md` 与新增的 kitty Remote Control 规范。
- 仓库依据：`docs/specification/` 全部 7 份规范、`openspec/specs/session-list/spec.md`、`openspec/specs/osc-coverage/spec.md`、`openspec/specs/documents-provider/spec.md`、相关 Android/Rust 实现与测试、git 命名历史。
- kitty 一手来源：`docs/rc_protocol.rst`、`kitty/remote_control.py`、`kitty/rc/` 下对应命令实现、`kitty/utils.py`、`tools/cmd/at/socket_io.go` 与 `tools/utils/sockets.go`。
- 范围限制：本报告记录事实核对、现状差距与待裁定问题，不代替维护者决定产品范围，也不直接修改 `docs/STATUS.md` 等受保护文件。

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
| OSC 133 | 在设置中新增开关，默认关闭；监听 OSC 133 标记；上滑时显示上一条/下一条命令跳转按钮；长按可识别区域提供“扩选”到用户输入或命令输出 | 未发现原生事件桥接、命令边界或跳转/扩选 UI。`osc-coverage` 记录上游可能解析 OSC 133，但本仓不消费；`research-ledger` 既有条目仍按“未声明，不立项”记录，与新的 `DESIGN.md` 声明不一致 |
| kitty Remote control | 新增默认关闭的开关与 `REMOTE-CONTROL.md` 规范 | 未发现 `kitty-cmd`、`KITTY_LISTEN_ON`、socket server 或协议实现；需要裁决命令子集边界与实现阶段 |
| 编辑 `termux.properties` / `colors.properties` | 点击调用外部文本编辑器，经 DocumentsProvider 修改文件，文件不存在时创建 | `TerminalDocumentsProvider` 已存在并支持查询、打开、创建、重命名、删除等操作；但设置页没有对应入口。`CONFIG.md` 仍规定不创建、不写入、不修改任何配置文件且启动时只读取一次，需要明确外部编辑路径与此约束的边界及编辑后是否重载 |
| 复制/分享超长文本 | 复制超长时仍取后段；并新增“如果是‘分享’行为时则保存到文件” | 复制已按 `CLIPBOARD_TEXT_MAX_LENGTH` 用 `truncateTextKeepingTail` 取后段；`SelectionManager.shareSelection()` 目前同样截断后通过 `Intent.ACTION_SEND` 发送 `EXTRA_TEXT`，没有保存文件的分支 |
| 拖入文件与剪贴板图片 | 拖入文件或剪贴板图片转换为输入路径，图片保存到缓存目录 | 未发现拖放监听、剪贴板图片读取或图片缓存实现；现有 `ClipboardAccess.kt` 处理文本剪贴板 |
| OSC 52 | 在 `DESIGN.md` 补充支持 OSC 52 | 已有实现：`native/src/terminal/output_processor.rs` 扫描读取请求，`Session::answer_clipboard_read` 写回应答，写入走上游回调与队列；已有 clipboard 测试与 `openspec/specs/osc-coverage/spec.md` 记录 |
| 会话标题 OSC 7 回退 | 标题优先使用 OSC 0/2，缺失时使用 OSC 7，并把 `/data/data/com.termux/files/home` 替换为 `~` | 与现有实现及规范直接冲突：`SessionDrawer.kt` 注明标题只来自 OSC 0/2 且 MUST NOT 使用 OSC 7；`openspec/specs/session-list/spec.md` 明确要求 OSC 7 不得充当标题 |
| OSC 9;4 进度条 | 会话列表条目底部显示 `OSC 9;4` 进度条 | 会话列表无进度条实现；`osc-coverage` 记录上游有 `Terminal::on_progress_report` 回调，但此前因为 `DESIGN.md` 未声明而未消费；现在声明已改变，需要补实现或调整判定 |

## 三、kitty Remote Control 协议核对

- 传输与帧格式：官方 `kitten @` 客户端既支持 Unix/TCP/IP/fd socket，也在请求与响应中使用 `ESC P @kitty-cmd <JSON> ESC \` 的 DCS 包裹 JSON；socket 是传输通道，DCS 是消息帧格式，两者不是互斥关系。`KITTY_LISTEN_ON` 使用带协议前缀的地址（如 `unix:`），Linux 支持抽象命名空间 socket。
- 环境变量：官方客户端通过 `KITTY_LISTEN_ON` 定位远端 socket，通过 `KITTY_WINDOW_ID` 指明发起请求的窗口；本仓规范约定设置 `KITTY_LISTEN_ON=unix:@<socket-name>` 与 `KITTY_WINDOW_ID=<window-id>`。
- 请求字段：顶层常见字段包括 `cmd`、`version`、`no_response`、`kitty_window_id` 与 `payload`；异步请求通过 `async` 关联响应，流式请求通过 `stream: true` 与 `stream_id` 区分数据流。字段是否支持应以所选命令的官方实现为准。
- 命令子集核对结果（本仓规范列出的命令）：`ls` 支持环境变量过滤与匹配；`get-text` 支持屏幕/回滚/选区/备用屏范围，其中 `last_cmd_output` 依赖 OSC 133；`get-colors` 可读配置色；`focus-window` / `focus-tab`、`close-window` / `close-tab`、`set-window-title` / `set-tab-title`、`signal-child` 使用窗口或标签页匹配参数；`launch` / `new-window` 对应本仓新建会话；`send-key` / `send-text` 需处理 payload 校验与不返回响应的语义；`scroll-window` 接收带单位的滚动量。
- 规范修正：已将 `REMOTE-CONTROL.md` 中可能被理解为“socket 与 DCS 二选一”的表述澄清为 socket 传输同样使用 DCS 包裹的 JSON 帧，同时保留“仅通过 socket 通信、不接受 TTY 转义序列”的应用约束。

## 四、必要问题

1. **OSC 7 标题回退**：保留 `DESIGN.md` 的新行为并修改 `SessionDrawer.kt`、相关测试与 `openspec/specs/session-list/spec.md`，还是恢复为只使用 OSC 0/2、禁止 OSC 7 的旧约束？
2. **kitty Remote Control 范围**：首批需要实现哪些命令？是否需要 `async`、流式响应、异常/重试语义？是否只支持 Linux abstract socket，还是也要支持路径型 Unix socket？
3. **配置编辑边界**：通过外部编辑器经 DocumentsProvider 编辑配置文件是否明确作为 `CONFIG.md`「不创建、不写入、不修改」的例外？文件不存在时由谁创建？编辑返回后是否要求立即重新加载配置？
4. **OSC 133**：是否同时要求上一条/下一条跳转、扩选到用户输入/命令输出、`get-text` 的 `last_cmd_output` 与未开启开关时完全忽略标记？需要确定命令边界识别、首页/末页行为与错误状态处理。
5. **分享与缓存文件**：分享超长文本保存文件时，是仅在超过上限时保存还是所有分享都保存？文件放在哪个目录、使用什么文件名和 MIME 类型、如何授予 URI 权限、何时清理？拖入图片保存到缓存目录的命名与清理策略是什么？
6. **OSC 9;4 进度语义**：需要支持哪些进度状态（进行中、确定进度、错误、暂停/清除等）？是否与 OSC 133 命令状态绑定，以及在会话无输出后多久清除进度条？

## 五、结论与后续

- 规范文档的命名与文字整理已完成；`docs/specification/` 7 份文档通过 markdownlint。
- 目标提交中新声明的能力与现有实现之间仍有两类待处理事项：一类是明确的规范冲突（OSC 7 标题回退、配置编辑约束），另一类是已声明但尚未实现或尚未拆分 OpenSpec 能力面的功能（OSC 133、kitty Remote Control、分享文件、拖入图片、OSC 9;4 进度条）。
- 在维护者回答上述问题并确认边界后，再分别更新 `openspec/specs/` 能力规范与实现，避免在研究阶段把未裁定的产品选择写成既定约束。
