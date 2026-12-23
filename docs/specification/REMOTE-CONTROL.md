# kitty Remote Control

- 使用官方 `kitten` 客户端验证兼容性。
- 不设安全机制；仅通过 Linux abstract socket 通信，不处理 TTY 转义序列。
- 设置以下环境变量：
  - `KITTY_LISTEN_ON=unix:@<socket-name>`
  - `KITTY_WINDOW_ID=<window-id>`
- 未支持的命令或字段返回明确错误。

## 对象映射

- 应用对应一个 OS window。
- 每个会话对应一个 tab，且每个 tab 只有一个 window。
- `launch`、`new-window` 均新建会话，不支持分屏和新建 OS window。
- `focus-window` / `focus-tab` 均切换会话。
- `close-window` / `close-tab` 均关闭会话。
- `set-window-title` / `set-tab-title` 等不支持。
- tab/window ID 在应用生命周期内不复用。

## 支持的命令子集

### 只读

- `ls`
- `get-text`：支持 `screen`、`all`、`selection`、`alternate`、`alternate_scrollback`；`last_cmd_output` 依赖 OSC 133 标记。
- `get-colors`

### 写入/控制

- `launch`：支持 `args`、`cwd`、`env`、`window_title`、`tab_title`、`keep_focus`、`wait_for_child_to_exit`。
- `new-window`
- `focus-window` / `focus-tab`
- `close-window` / `close-tab`
- `send-text` / `send-key`
- `scroll-window`
- `signal-child`

## 协议层

- 请求与响应均为 DCS 包裹的 JSON，请求顶层字段包括 `cmd`、`version`、`no_response`、`kitty_window_id`、`payload`、`async`、`stream`、`stream_id`。
  - `async` 为非空字符串时命令异步执行，响应带同一 `async` id。
  - `stream` / `stream_id` 表示流式响应，本实现明确拒绝。
- 处理 socket 半包和单连接多请求。
- 请求与 `get-text` 响应设大小上限，超限返回明确错误。
- `match` 至少支持 `id:`、`title:`、`cwd:`、`cmdline:`、`state:focused`；`match` 与 `match_tab` 同时给出时标签匹配覆盖窗口匹配（kitty `windows_for_payload` 语义）。
- `self` 仅在协议声明它的命令（`ls`、`close-*`、`get-text`、`scroll-window`、`signal-child`）中接受；其余命令多带即拒绝。
- 各命令只接受 kitty 协议声明的选择器字段，多余字段返回明确错误。
