# kitty Remote Control

- 使用官方 `kitten` 客户端验证兼容性。
- 开关默认关闭，仅显式开启时监听；请求与响应均为 DCS 包裹的 JSON，socket 仅作为传输通道，不接受 TTY 转义序列作为远程命令入口。
- 使用应用私有目录下的文件系统 Unix socket，目录权限 `0700`、socket 权限 `0600`；不使用 Linux abstract socket。
- 设置以下环境变量：
  - `KITTY_LISTEN_ON=unix:<socket-absolute-path>`
  - `KITTY_WINDOW_ID=<window-id>`
- 支持 `no_response`；不支持 `async`、`stream` 等异步或流式请求，收到时返回明确错误。
- 未支持的命令或字段返回明确错误。

## 对象映射

- 应用对应一个 OS window。
- 每个会话对应一个 tab，且每个 tab 只有一个 window。
- `launch`、`new-window` 均新建会话，`new-window` 作为 `launch` 的兼容别名；不支持分屏和新建 OS window。
- `focus-window` / `focus-tab` 均切换会话。
- `close-window` / `close-tab` 均关闭会话。
- `set-window-title` / `set-tab-title` 仅更新当前会话在应用内展示的标题，不写入终端 VT 标题状态；终端标题默认只来自 OSC 0/2，UI 不支持手动修改。
- tab/window ID 在应用生命周期内不复用。

## 支持的命令子集

### 只读

- `ls`
- `get-text`：`extent` 支持 `screen`、`all`、`selection`、`alternate`、`alternate_scrollback`；`last_cmd_output` 依赖 OSC 133 标记。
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

- 请求与响应均为 DCS 包裹的 JSON，请求顶层字段包括 `cmd`、`version`、`no_response`、`kitty_window_id`、`payload`。
- 处理 socket 半包和单连接多请求。
- 请求与 `get-text` 响应设大小上限，超限返回明确错误。
- `match` 至少支持 `id:`、`title:`、`cwd:`、`cmdline:`、`state:focused`。
- 支持 `self` 字段。
