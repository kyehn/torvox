# kitty Remote Control

- 使用官方 `kitten` 客户端验证兼容性。
- 不设安全机制；仅通过 socket 通信，不接受 TTY 转义序列。
- 使用 Linux abstract socket。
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
- `set-window-title` / `set-tab-title` 均设置会话标题。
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
- `set-window-title` / `set-tab-title`
- `signal-child`

## 协议层

- 请求与响应均为 DCS 包裹的 JSON，socket 传输使用相同帧格式；请求顶层字段包括 `cmd`、`version`、`no_response`、`kitty_window_id`、`payload`。
- 处理 socket 半包和单连接多请求。
- 请求与 `get-text` 响应设大小上限，超限返回明确错误。
- `match` 至少支持 `id:`、`title:`、`cwd:`、`cmdline:`、`state:focused`。
- 支持 `self` 字段。
