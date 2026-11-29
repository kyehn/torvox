# theme-configuration Specification

## Purpose

固定终端主题目录与预览、日夜跟随切换：构建期从上游读取配置，运行时按标识单源寻址。
自定义终端主题是禁止实现。

## Requirements

### Requirement: 固定主题目录

终端主题目录 MUST 有且只有 13 个标识，不可增减，清单以 DESIGN 终端主题节 13 标识为准。
构建期 MUST 从
`https://github.com/alacritty/alacritty-theme` 读取配置，仓库 MUST NOT
硬编码任何颜色。

#### Scenario: 目录数量固定

- **WHEN** 审查主题清单
- **THEN** 标识数量为 13，不多不少，与 DESIGN 终端主题节点名的集合逐一相同

#### Scenario: 目录数量回归

- **WHEN** 主题清单被增减
- **THEN** 清单规模用例判红，使偏离 DESIGN 点名集合的改动无处遁形

#### Scenario: 颜色不硬编码

- **WHEN** 审查主题颜色来源
- **THEN** 所有颜色来自上游 TOML 解析，仓内无手写颜色副本

### Requirement: 单源按标识寻址

主题真源 MUST 在 Rust 侧：清单经 `include_str!` 在构建期嵌入 TOML，
运行时解析为调色板。标识既是文件名也是设置落盘键值，各出现且只出现一次，
默认主题用清单下标引用。颜色语法与深浅判定 MUST 取自上游 ghostty，
本仓 MUST NOT 另造颜色算法。清单内每个主题 MUST 写全两组十六色，
缺项即解析失败，MUST NOT 回退手写默认色。Kotlin 侧 MUST NOT 存名字与
颜色副本：经原生直接量按标识取回，不经 JSON，不做序号算术。下发
`setTheme(标识)` 后终端默认色、ANSI 调色板、光标色与搜索高亮色都由原生按
同一份调色板解析，MUST NOT 存在第二份副本。

#### Scenario: 标识即文件名即落盘键

- **WHEN** 按标识请求主题
- **THEN** 原生按同一标识返回调色板，Kotlin 无颜色副本可漂移

#### Scenario: 缺十六色即失败

- **WHEN** 某主题缺一组十六色
- **THEN** 解析失败，不回退默认色

#### Scenario: 不经 JSON 与序号算术

- **WHEN** 审查 Kotlin 取主题路径
- **THEN** 只见一次原生目录调用与其后的字节解包，不见 JSON 解析、逐个标识的往返与序号换算

### Requirement: 256 色由上游调色板生成

SGR `38;5;n` / `48;5;n` 的 16..255 槽位 MUST 由 `libghostty-vt` 按 xterm 标准生成
（6×6×6 色立方与 24 级灰阶），本仓 MUST NOT 手写 256 色表或另造取色公式。0..15
MUST 取当前主题的十六色，随 `setTheme` 即时切换。

#### Scenario: 色立方与灰阶取 xterm 标准值

- **WHEN** 写入 `SGR 38;5;196`、`21`、`231`、`232`
- **THEN** 前景分别为 `(255,0,0)`、`(0,0,255)`、`(255,255,255)`、`(8,8,8)`

### Requirement: 主题目录一次取回

设置页一次显示全部主题，故 Kotlin MUST 经单次同步调用取回整个目录（`u16` 主题数后跟逐条「标志 + 名称长度 + 名称 + 54 字节颜色」），MUST NOT 逐个标识各发一次查询。标志位 MUST 携带默认日夜标记，使默认主题无须另设查询；深底与日间的分组由原生排序表达，MUST NOT 另占标志位（无人读取的字段即死数据）。目录字节不完整 MUST 抛错，MUST NOT 截断或补默认色；光标色与选区色 MUST NOT 入包（终端页由渲染器按同一份调色板绘制，设置页不消费）。

#### Scenario: 一次调用即取回全部主题

- **WHEN** 审查主题查询路径
- **THEN** 每个进程只发一次主题查询，列表与默认标识同源解析

#### Scenario: 目录字节不完整即失败

- **WHEN** 目录长度或某条固定字段越界
- **THEN** 解析抛错，不截断、不补默认色

### Requirement: 日夜切换开关

终端主题设置 MUST 是一个名为「日夜切换」的开关（DESIGN 软件主题/终端主题节），
不是四态模式。默认夜间主题 MUST 为 `dracula_plus`，默认日间主题 MUST 为
`catppuccin_latte`；开关默认关闭，固定使用 `theme_name`（缺省即默认夜间主题）。

开关开启后 MUST 分别使用 `day_theme_name` 与 `night_theme_name`，并跟随**软件主题**
在两者间切换（软件主题为日间/夜间/跟随系统三种，见 DESIGN）。软件主题若固定日间/
夜间，终端不再看系统夜览状态。

落盘值 MUST 只有 `fixed` 与 `day_night` 两种。旧版四态值（`day`、`night`、
`follow_system`）在读取时 MUST 归一为 `day_night`——它们在旧 UI 上都等价于开关开启，
不得落进「未知值即日夜」的隐式分支。

#### Scenario: 默认主题生效

- **WHEN** 首次启动且无主题设置
- **THEN** 开关关闭、使用 `dracula_plus`，不随系统夜览切换

#### Scenario: 日夜切换开启后跟随软件主题

- **WHEN** 打开日夜切换，软件主题为「跟随系统」，系统在日夜间切换
- **THEN** 终端主题随之在 `catppuccin_latte` 与 `dracula_plus` 间切换

#### Scenario: 软件主题固定日间时终端不跟随系统

- **WHEN** 日夜切换开启且软件主题固定为日间，系统处于夜间
- **THEN** 终端使用日间主题，MUST NOT 因系统夜览状态切到夜间主题

#### Scenario: 旧版落盘值归一

- **WHEN** `theme_mode` 里存着旧值 `day`、`night` 或 `follow_system`
- **THEN** 读取结果为 `day_night`，行为与开关开启一致

### Requirement: 应用与错误处理

主题选择 MUST 即时生效。主题名显示于预览框下方，长名 MUST 完整显示，
MUST NOT 在预览框内。设置中存着无法解析的名字 MUST 清除对应键，
MUST NOT 静默替换为默认主题。

主题解析与下发 MUST 以最新设置为准：并发到达的主题变更中，终态主题 MUST 是
最后一次变更对应的主题，MUST NOT 让较早解析出的主题晚于较晚解析出的主题落地。
新建会话 MUST 使用当前生效的主题，MUST NOT 使用建会话之前解析出的旧主题。

主题变更的**落盘**顺序 MUST 与用户的操作顺序一致：并发到达的两次变更中，先发生
的那次 MUST 先落盘，存储里的主题名 MUST 是最后一次变更对应的主题。落盘顺序 MUST
在调用点确定，MUST NOT 取决于调度器对协程的到达顺序。

#### Scenario: 选择即时生效

- **WHEN** 选择另一主题
- **THEN** 终端配色立即按新调色板渲染

#### Scenario: 并发主题变更以最新主题为准

- **WHEN** 多个主题设置在短时间内连续变更，各次变更并发下发
- **THEN** 终态主题是最后一次变更对应的主题，旧主题不会晚到并覆盖它

#### Scenario: 并发主题变更按操作顺序落盘

- **WHEN** 用户先选主题 A 再选主题 B，且 A 的写入仍在进行
- **THEN** B 的写入等待 A 完成后才发生，存储里的主题名为 B

#### Scenario: 新建会话使用当前主题

- **WHEN** 当前生效的是日间主题时新建会话
- **THEN** 新会话使用当前生效的日间主题，不使用建会话之前解析出的旧主题

#### Scenario: 主题切换全屏重绘不留残影

- **WHEN** 终端主题切换（含日夜跟随切换）
- **THEN** 所有行按新主题底色重绘，旧底色像素数低于阈值，不残留

#### Scenario: 预览名在框下方

- **WHEN** 预览主题
- **THEN** 主题名在预览框下方完整显示

#### Scenario: 无效主题名被清除

- **WHEN** 设置中的主题名在清单中不存在
- **THEN** 该设置键被清除，后续读取回落默认，不静默替换
