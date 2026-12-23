# kitty-remote-control Specification

## Purpose

按 `docs/specification/REMOTE-CONTROL.md` 在 Linux abstract socket 上提供 kitty Remote Control：应用对应一个 OS window，每个会话对应一个 tab（且每个 tab 只有一个 window），客户端经 `kitten` 兼容的 DCS 帧 JSON 协议控制会话。

## Requirements

### Requirement: 开关、监听与环境

kitty Remote Control 开关 MUST 默认关闭。开启时应用 MUST 在 abstract socket 上监听，并 MUST 让此后新建的会话环境带上 `KITTY_LISTEN_ON=unix:@<socket-name>` 与 `KITTY_WINDOW_ID=<window-id>`；关闭时 MUST NOT 监听，会话环境 MUST NOT 带任何 `KITTY_*` 变量。

开关 MUST 在会话创建时生效：已有会话的环境不因切换开关而改变。`window-id` MUST 对每个会话恒分配，且在应用生命周期内不复用；开关只决定是否监听与是否注入 `KITTY_*`（先开会话再开开关时，`ls` 仍列出该会话，只是它没有环境变量）。

#### Scenario: 开启后新会话可被发现

- **WHEN** 用户开启开关并新建会话
- **THEN** 该会话环境含成对的 `KITTY_LISTEN_ON` 与 `KITTY_WINDOW_ID`，且值指向正在监听的 socket

#### Scenario: 关闭时不产生任何影响

- **WHEN** 开关关闭（默认）时新建会话
- **THEN** 不监听 socket，会话环境不含 `KITTY_*` 变量

### Requirement: 协议帧与错误应答

请求与响应 MUST 是 DCS 包裹的 JSON（`ESC P @kitty-cmd <JSON> ESC \`）。同一连接 MUST 支持半包、粘包与多请求按序处理。单帧 MUST 有大小上限，超限 MUST 返回错误并结束该连接。

请求顶层字段 MUST 支持 `cmd`、`version`、`no_response`、`kitty_window_id`、`payload`；`async`、`stream`、`stream_id` 见「异步与流式请求」（`stream`／`stream_id` 明确拒绝）。并发连接 MUST 有上限，超限连接 MUST 被关闭且不处理任何请求。连接 MUST 有读空闲上限（60 秒）：期间没有新请求且没有在途异步请求时 MUST 关闭连接并释放连接槽；有在途异步请求时 MUST 继续保留连接等待其应答。未支持的命令、字段或非法值 MUST 返回 `ok=false` 的明确错误，MUST NOT 静默忽略。`no_response` 为真时 MUST 执行命令但不回写响应。

#### Scenario: 半包与会话在一条连接上

- **WHEN** 客户端把一帧分成多段写入，并在同一连接上再发一帧
- **THEN** 监听端完整重组两帧并各回一条按序响应

#### Scenario: 超限请求

- **WHEN** 单帧负载超过上限
- **THEN** 客户端收到一条错误响应，连接随后关闭，后续帧不再处理

#### Scenario: 未支持的命令

- **WHEN** 客户端请求本规范未列出的命令
- **THEN** 响应为 `ok=false` 且 `error` 指明该命令

#### Scenario: 空闲连接被收回

- **WHEN** 客户端建立连接后 60 秒内不发送请求，且没有在途异步请求
- **THEN** 连接被关闭并释放连接槽，其他客户端可再连接

#### Scenario: 等待异步应答的连接不被收回

- **WHEN** 连接上有一个在途的异步 `launch --wait-for-child-to-exit`，期间没有新请求
- **THEN** 连接保持打开直到异步应答回写完成

### Requirement: 协议版本比较

请求的 `version` 是客户端上报的 kitty 版本。上游以客户端 major.minor 与 kitty `constants.py` 的应用版本 `version` 比较，客户端更新则返回明确错误（补丁号不参与比较）。本实现登记为已逐项对照上游验证的 0.51，客户端 major.minor 高于 0.51 时 MUST 返回明确错误；官方 `kitten` 0.51.1 上报 `[0, 51, 1]` MUST 被接受。

#### Scenario: 对齐版本的官方客户端被接受

- **WHEN** `kitten` 0.51.1 上报 `version` 为 `[0, 51, 1]`
- **THEN** 请求正常执行，不因版本比较被拒绝

#### Scenario: 更新版本的客户端被拒绝

- **WHEN** 客户端上报的 major.minor 高于 0.51（如 `[0, 52, 0]`）
- **THEN** 响应为 `ok=false` 且错误说明客户端版本高于本实现对齐的版本

### Requirement: 异步请求执行与并发上限

带 `async` 的请求 MUST 不阻塞同连接的后续请求：命令在独立协程执行，完成后回写响应。单连接同时在途的异步请求 MUST 有上限（`MAX_ASYNC_IN_FLIGHT = 32`，与 kitty 上游一致），超限的异步请求 MUST 立即返回明确错误且 MUST NOT 排队。

#### Scenario: 异步请求不阻塞后续请求

- **WHEN** 同一连接先后发送 `launch`（`wait_for_child_to_exit` 且带 `async`）与 `ls`
- **THEN** `ls` 的响应先到，`launch` 的响应在子进程退出后到

#### Scenario: 在途异步请求超限

- **WHEN** 单连接已有 32 条在途异步请求，再发第 33 条带 `async` 的请求
- **THEN** 第 33 条立即得到 `ok=false` 的明确错误，且不排队等待

### Requirement: 流式响应明确拒绝

`stream` 或 `stream_id` MUST 被明确拒绝（本实现不支持流式响应）。

#### Scenario: 流式请求被拒绝

- **WHEN** 请求带 `stream` 或 `stream_id`
- **THEN** 响应为 `ok=false` 且错误说明不支持流式响应

### Requirement: 异步 id 在错误响应中保留

异步响应超过帧上限被换成错误时 MUST 保留 `async` id，客户端据它等待应答；请求解析或字段校验失败时，只要该请求带合法的 `async` 字符串，错误响应同样 MUST 带回该 `async` id。

#### Scenario: 超限的异步响应保留 async id

- **WHEN** 带 `async` 的异步响应超过帧上限而被换成错误响应
- **THEN** 错误响应仍带同一 `async` id

#### Scenario: 请求非法时仍带回 async id

- **WHEN** 请求带合法 `async` 字符串但 JSON 或字段校验失败
- **THEN** 错误响应仍带同一 `async` id

### Requirement: 停止监听与客户端断开时的取消

停止监听 MUST 取消所有在途请求并关闭现有连接：取消 MUST NOT 被写成业务错误响应，accept 循环在绑定后、任务登记前的停止竞争 MUST 自行退出并释放 socket。客户端断开（读循环结束）时 MUST 取消该连接上尚未完成的异步请求，连接槽与 socket MUST 随读循环结束释放，MUST NOT 等待仍在运行的异步任务（如 `launch --wait-for-child-to-exit`）；异步任务的取消同样 MUST NOT 写成业务错误响应。

#### Scenario: 客户端断开取消在途异步请求

- **WHEN** 连接上有在途的异步 `launch --wait-for-child-to-exit`，客户端随后断开
- **THEN** 该异步任务被取消，连接槽与 socket 随读循环结束释放，不等子进程退出

### Requirement: 会话寻址

`match` MUST 支持 `id:`、`title:`、`cwd:`、`cmdline:` 与 `state:focused`。`title`/`cwd`/`cmdline` 的正则以 RE2 线性时间引擎匹配，MUST NOT 出现回溯爆炸；不支持的反向引用与环视 MUST 明确报错。匹配为空 MUST 报错，MUST NOT 返回成功的空操作；仅 `close-window`／`close-tab` 接受 `ignore_no_match=true` 并返回成功的空操作。`get-text` 匹配多个会话时 MUST 只取第一个（与 kitty 一致）。

#### Scenario: 按 id 匹配

- **WHEN** 请求带 `match` 为 `id:<窗口 id>`
- **THEN** 命令只作用于该会话

#### Scenario: 表达式不匹配任何会话

- **WHEN** `match` 表达式没有匹配项
- **THEN** 响应为 `ok=false`，错误说明没有匹配

### Requirement: 选择器字段按命令白名单

每个命令 MUST 只接受 kitty 协议声明的选择器字段，多余字段 MUST 明确拒绝。`focus-*` 仅 `match`；`ls` 接受 `match`／`match_tab`／`self`／`output_format`／`all_env_vars`；`close-*` 接受 `match`／`self`／`ignore_no_match`；`get-colors` 接受 `match`／`configured`；`get-text`、`scroll-window`、`signal-child` 另接受各自字段与 `self`；`send-text`／`send-key` 接受 `match`／`match_tab`／`all`／`exclude_active`。

#### Scenario: 命令带未声明选择器字段

- **WHEN** `focus-window` 请求带 `match_tab` 或 `all`，或 `get-colors` 请求带 `ignore_no_match`
- **THEN** 响应为 `ok=false` 并指明不支持的字段

### Requirement: 空选择器与 all 优先级

空字符串的 `match`／`match_tab` MUST 按 kitty 真值判断视为缺省：默认目标回退到来源窗口或活动会话，`ls` 显式空串回到来源/活动窗口，MUST NOT 匹配全部会话。`all` 仅 `send-text`／`send-key` 有效，且 MUST 优先于 `match`／`match_tab`。

#### Scenario: 空 match 不是全部会话

- **WHEN** `send-text` 带 `match` 为空字符串且请求来源窗口为 9
- **THEN** 文本只发送到该来源会话或活动会话，不发送到全部会话

### Requirement: self 与请求来源窗口

`ls` 的 `self=true` MUST 只匹配请求来源窗口（`kitty_window_id`），缺省来源窗口时结果 MUST 为空，MUST NOT 顶替活动会话。`get-colors` 无 `match` 时以来源窗口为目标，缺省时取活动会话；`send-text` 缺省同样取来源窗口或活动会话；`send-key` 按上游传空来源只作用活动会话。

#### Scenario: ls 的 self 缺省来源窗口

- **WHEN** `ls` 请求带 `self=true` 但没有 `kitty_window_id`
- **THEN** 匹配结果为空，MUST NOT 返回活动会话

### Requirement: match_tab 覆盖 match

上游 `windows_for_payload` 中，`match` 与 `match_tab` 同时给出时 `match` 先校验并报错，随后 `match_tab` 的匹配结果 MUST **覆盖** `match` 的窗口结果（本应用一 tab 一会话，等价于标签匹配覆盖会话匹配），MUST NOT 取并集。

#### Scenario: match_tab 覆盖 match

- **WHEN** `ls`／`send-text` 同时带 `match` 与 `match_tab` 且各自匹配不同会话
- **THEN** 最终目标只包含 `match_tab` 匹配的会话；`match` 无匹配时仍先报错

### Requirement: 只读命令

只读命令 MUST 支持：`ls`（OS window → tabs → windows）、`get-text`（`screen`、`all`、`selection`、`alternate`、`alternate_scrollback`、`last_cmd_output`）、`get-colors`。

`last_cmd_output` MUST 由 OSC 133 语义标记界定最后一条命令的输出，没有标记时 MUST 返回明确错误；首个提示符之上的启动 banner MUST NOT 视为输出，空输出 MUST NOT 回退到上一条命令，多行输入的续行 MUST NOT 混入输出。

`get-text` 的响应 MUST 受大小上限约束，超限时 MUST 返回明确错误而不是发送超限响应。

#### Scenario: 列出会话

- **WHEN** 客户端请求 `ls`
- **THEN** 响应为单个 OS window，每个会话一个 tab，且每个 tab 含一个 window，字段含窗口 id、标题与焦点标志

### Requirement: get-colors 的调色板与寻址

`get-colors` MUST 返回目标会话的实际调色板（`key #rrggbb` 行）并放在响应的 `data` 字段里（官方 `kitten` 客户端原样打印 `data`）。`configured=true` 时 MUST 忽略窗口只回配置色，并仍校验 `match` 语法；无 `match` 时 MUST 按请求来源窗口寻址，缺省来源窗口时取活动会话。

#### Scenario: get-colors 缺省来源窗口

- **WHEN** 客户端请求 `get-colors` 且 `kitty_window_id` 指向会话 9
- **THEN** 返回会话 9 的实际调色板，而不是活动会话的调色板

#### Scenario: 取调色板

- **WHEN** 客户端请求 `get-colors`
- **THEN** 响应的 `data` 文本含 `background`、`foreground`、`cursor` 与 `color0`..`color255`，值与终端实际渲染的调色板一致

#### Scenario: 多会话时取第一个匹配会话的调色板

- **WHEN** 两个会话经 OSC 4 把同一色位改成不同颜色，客户端以 `match` 分别查询
- **THEN** 各自返回本会话的颜色，不返回活动会话的颜色

### Requirement: get-text 只返回纯文本

`ansi`、`cursor`、`wrap_markers`、`clear_selection` 为真时 MUST 明确拒绝，MUST NOT 用纯文本冒充带格式的内容。

#### Scenario: 请求 ANSI 格式

- **WHEN** 客户端请求 `get-text` 且 `ansi` 为真
- **THEN** 响应为 `ok=false`，错误指明 `ansi` 不受支持

### Requirement: 写入与控制命令

写入/控制命令 MUST 支持：`focus-window`／`focus-tab`、`close-window`／`close-tab`、`send-text`、`send-key`、`scroll-window`、`signal-child`、`launch`／`new-window` 的 `args`、`cwd`、`env`、`window_title`、`tab_title`、`keep_focus` 与 `wait_for_child_to_exit` 字段。

`launch` 的响应 MUST 把新窗口 id 放在 `data`；`wait_for_child_to_exit` 时 `data` MUST 是退出码字符串，信号致死 MUST 按本应用惯例报 128+信号值。

#### Scenario: 子进程被信号杀死

- **WHEN** `launch --wait-for-child-to-exit` 的子进程被 SIGTERM 杀死
- **THEN** `data` 为 `143`（128+15），与终端 `[Process completed]` 提示的退出码惯例一致（kitty 原版打印信号名）

#### Scenario: 等待的子进程在创建期间退出

- **WHEN** `launch --wait-for-child-to-exit` 的子进程在会话登记完成前退出并被移除
- **THEN** 响应仍为 `ok=true` 且 `data` 是真实退出码；退出码未知时为 `ok=false`

#### Scenario: 写入命令按窗口寻址

- **WHEN** 客户端请求 `send-key` 且 `match` 为 `id:<窗口 id>`
- **THEN** 只有该会话的 PTY 收到按键编码

### Requirement: send-key 与 signal-child

`send-key` MUST 把 kitty 按键表达式映射到既有键编码路径；支持单字符、`plus`、`space`、功能键与 `kp_*` 数字小键盘键名，未知表达式 MUST 报错。`signal-child` MUST 把信号送到会话的前台进程组（与 kitty 一致；无前台作业退回 shell 组，绝不发给应用自身）；未知信号名 MUST 在送达任何信号前报错，其余送达失败 MUST 按目标汇总后报错。

#### Scenario: 发送按键

- **WHEN** 客户端请求 `send-key` 且 `keys` 为 `["ctrl+a"]`
- **THEN** 目标会话的 PTY 收到该按键编码的字节

#### Scenario: 未知按键表达式

- **WHEN** `keys` 含无法解析的表达式
- **THEN** 响应为 `ok=false`，MUST NOT 静默丢弃该按键

### Requirement: 多目标写入命令全部尝试后汇总失败

多目标的写入/控制命令 MUST 对全部目标都尝试，MUST NOT 在第一个失败处停止：随后以一条
`ok=false` 汇总失败目标。半途而止会让其余目标收不到动作，而客户端既不知道哪些已生效，
也无法安全重试（重试会重复写入已成功的目标）。

#### Scenario: 一个目标失败不阻止其余目标

- **WHEN** `send-text` 匹配两个会话且第一个写入失败
- **THEN** 第二个会话仍收到文本，响应为 `ok=false` 且错误列出失败的会话

### Requirement: send-text 的数据编码

`send-text` MUST 接受官方客户端的 `data` 字段：`text:` 前缀为 UTF-8 文本、`base64:` 前缀为标准 base64，非法 base64 MUST 报错。其他前缀（如广播会话的 `session:`）MUST 明确拒绝，MUST NOT 当作普通文本写入。

`bracketed_paste` 三种取值的语义 MUST 与 kitty 一致：`disable` 原样写入；`enable` 无视终端模式强制包裹为 `ESC[200~…ESC[201~`；`auto` 仅在终端模式 2004 启用时包裹，未启用时原样透传（不转换换行、不中化控制字节）。包裹与普通粘贴编码一律交给上游 `paste::encode`，MUST NOT 在 Kotlin 侧复制模式判断。

#### Scenario: bracketed_paste 三种模式

- **WHEN** 终端模式 2004 未启用，客户端分别以 `disable`、`auto`、`enable` 发送含换行的文本
- **THEN** `disable` 与 `auto` 写入原始字节，`enable` 写入带 `ESC[200~`／`ESC[201~` 且换行保留的编码

#### Scenario: 未知 data 前缀

- **WHEN** 客户端发送 `data` 为 `session:start`
- **THEN** 响应为 `ok=false`，且没有字节写入任何 PTY

### Requirement: scroll-window 的数量单位

`scroll-window` MUST 接受官方客户端的 `[数量, 单位]` 形式：`l` 行、`p` 页（按视口行数折算）、`u` 反向行；数量为 `start`／`end` 时 MUST 滚到顶/底。`l`／`p` 的方向 MUST 与 kitty 一致：正数向下（向新内容），负数向上（向历史），小数数量 MUST 四舍五入；`u` 是反向滚动，数量 MUST 为整数且忽略符号，按绝对值把回滚区的行拉回屏幕顶部（向历史）。数量超出平台整数范围时 MUST 明确拒绝。`scroll-window` 只作用于活动会话，其他会话 MUST 明确报错。`r`（滚动到提示）需要 OSC 133 定位，MUST 明确拒绝。`amount` 的合法性 MUST 在解析目标之前校验，与目标集合无关，畸形数量 MUST 报错。

#### Scenario: 按页滚动

- **WHEN** 客户端请求 `amount` 为 `[2, "p"]` 且会话视口为 24 行
- **THEN** 视口向下滚动 48 行

#### Scenario: 无目标时仍校验数量

- **WHEN** 客户端请求 `scroll-window`，`amount` 为不受支持的 `[1, "r"]`
- **THEN** 响应为 `ok=false` 并说明 `r` 不受支持，MUST NOT 返回成功

### Requirement: launch 的路径与环境

`launch` 的 `cwd` MUST 作为新会话的启动目录，相对路径或含 NUL 的路径 MUST 明确拒绝（相对路径相对的不是发起请求的 shell 的 cwd）。

`env` 载荷 MUST 接受 kitty 客户端的 `NAME=VALUE` 字符串列表（并兼容对象映射形式），缺少 `=` 或空键 MUST 明确拒绝；变量 MUST 追加到新会话的子进程环境，但 MUST NOT 覆盖保留集（下条）中的变量，冲突时 MUST 明确拒绝。

#### Scenario: launch 的 cwd 与 env

- **WHEN** 客户端请求 `launch` 且带绝对路径 `cwd` 与 `env`
- **THEN** 新会话以该目录启动，其 shell 环境含请求的变量；与保留变量同名时该请求被拒绝

### Requirement: launch 的 env 保留集无条件成立

`env` 保留集 MUST 与当前是否具备 prefix、宿主是否实际存在该变量无关：内建变量（`TERM`、`COLORTERM`、`LANG`、`PREFIX`、`TMPDIR`、`PATH`、`HOME`）、`LD_*`、`KITTY_*`、`ANDROID_*`、`TERMUX_*`、非前缀 Android 透传变量（`EXTERNAL_STORAGE`、`ASEC_MOUNTPOINT`、`LOOP_MOUNTPOINT`、`BOOTCLASSPATH`、`DEX2OATBOOTCLASSPATH`、`SYSTEMSERVERCLASSPATH`）、`PWD`、`ENV`、`PROMPT_COMMAND`、`BASH_ENV`、`ZDOTDIR`、`INPUTRC`、`PS0`–`PS4`、`SHELLOPTS`、`BASHOPTS`、`IFS`、`TMOUT`、`BASH_XTRACEFD`、`BASH_FUNC_*` 均 MUST 无条件拒绝。

#### Scenario: failsafe 无 prefix 时保留键仍拒绝

- **WHEN** 当前无引导 prefix（failsafe），客户端请求 `env` 含 `PREFIX`、`TMPDIR`、`PATH`、`PS2`、`BOOTCLASSPATH` 或 `SHELLOPTS`
- **THEN** 请求被明确拒绝，MUST NOT 先创建会话

### Requirement: launch 的 env 键值可移植命名

`env` 键 MUST 匹配 `[A-Za-z_][A-Za-z0-9_]*`；空键或含 `=`、换行、NUL、`%` 等字符的键 MUST 拒绝（`BASH_FUNC_*%%` 会被 bash 导入为函数）。值含换行或 NUL MUST 拒绝；其余可含 `=`。

#### Scenario: 畸形 env 键被拒绝

- **WHEN** 客户端请求 `env` 含 `BASH_FUNC_echo%%`、`A-B`、`1ABC` 或值含换行
- **THEN** 请求被明确拒绝，MUST NOT 传递到子进程

### Requirement: launch 的 argv 与等待

`args` 是 argv：首项含 `/` 时 MUST 直接执行；不含 `/` 时 MUST 经系统 shell 解析 `PATH`（原生 spawn 是 `execve`，不搜索 `PATH`），并以 `exec` 保持退出码为目标程序的退出码。

`wait_for_child_to_exit` 为真时响应 MUST 等子进程真正退出后再发，且 `data` MUST 为退出码；会话在退出前被关闭、退出码无从取得时 MUST 返回明确错误。

#### Scenario: launch 等待子进程退出

- **WHEN** 客户端请求 `launch` 且 `wait_for_child_to_exit` 为真
- **THEN** 子进程退出后响应为 `ok=true` 且 `data` 为退出码

### Requirement: launch 的未支持字段

`launch`／`new-window` 中未实现的字段 MUST 明确拒绝，MUST NOT 静默忽略。官方客户端总会发送的字段（`type`、`dock_edge`、`dock_size`、`location`、`stdin_source`、`logo_alpha`、`os_window_state`、`capture_output`，`new-window` 另有 `window_type`）在其默认值时不请求额外行为，MUST 放行；非默认值（如 `hold=true`、`stdin_source=@screen`、`type=tab`、`location=vsplit`、`capture_output=ansi`）MUST 返回 `ok=false`。

#### Scenario: 请求无法兑现的字段

- **WHEN** 客户端请求 `launch` 且带 `--hold`
- **THEN** 响应为 `ok=false`，错误指明 `hold` 不受支持，且不新建会话

### Requirement: launch 的标题与焦点

`window_title`／`tab_title` MUST 作为新会话的初始标题：终端自身尚未上报标题（OSC 0/2）时显示它，终端一旦有标题即让位（两者都有时 `window_title` 优先）。

`keep_focus` 为真时新会话建出后 MUST 把活动会话切回启动前的那个。

#### Scenario: launch 的 keep_focus

- **WHEN** 客户端请求 `launch` 且 `keep_focus` 为真
- **THEN** 新会话建出并返回其窗口 id，活动会话仍是启动前的那个

#### Scenario: launch 的初始标题

- **WHEN** 客户端请求 `launch` 且带 `window_title`
- **THEN** 新会话在终端上报自己的标题之前显示该标题，之后显示终端标题

### Requirement: 不受支持的命令与字段必须明确拒绝

`set-window-title`／`set-tab-title` 类的标题命令 MUST 被明确拒绝：`docs/specification/DESIGN.md` 声明终端标题不可修改，标题只由程序经 OSC 0/2 设置。

#### Scenario: 设置标题被拒绝

- **WHEN** 客户端请求 `set-window-title`
- **THEN** 响应为 `ok=false`，错误说明标题由程序经 OSC 0/2 设置

### Requirement: 备用屏文本的可得性

`alternate` 与 `alternate_scrollback` MUST 只在备用屏激活时返回内容：上游库只寻址活动屏，未激活时 MUST 返回明确错误，MUST NOT 编造空文本。`alternate` 取备用屏可见视口，`alternate_scrollback` 取备用屏回滚区。

#### Scenario: 备用屏未激活

- **WHEN** 会话处于主屏时请求 `get-text` 的 `alternate`
- **THEN** 响应为 `ok=false`，错误说明备用屏未激活

## 验证

设备内 Termux 提供的 `kitten` 以 Go 的 `GOOS=android` 构建，连接 `unix:@name` 时会被客户端自身拒绝（`tools/utils/sockets.go` 只接受 `runtime.GOOS == "linux"`）。真实客户端验证使用官方 release 的静态 Linux 二进制：`KittyOfficialClientInstrumentedTest` 按设备 ABI 从 `https://github.com/kovidgoyal/kitty/releases/latest/download/` 下载 `kitten-linux-amd64` 或 `kitten-linux-arm64`，以应用 uid 在设备内执行，依次验证 `ls` 的窗口树、`send-text` 写入 PTY、`send-key` 提交与 `get-text` 读回。取不到客户端时测试直接失败，不跳过。
