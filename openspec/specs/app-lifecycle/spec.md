# app-lifecycle Specification

## Purpose

Android Activity 重建、进程回收与前后台切换时的终端生命周期。Kotlin 持有会话表，
Rust 持有 PTY、VT 与终端状态；生命周期事件不得制造重复会话，也不得把已消失的
Rust 状态伪装成可恢复状态。

## Requirements

### Requirement: Activity 重建复用现有会话

Activity 因旋转或其他配置变化被重建时，应用 MUST 复用进程内已有的会话、PTY 与终端
状态，MUST NOT 为同一意图重复创建会话或重复启动 Shell。

#### Scenario: 旋转后仍使用原会话

- **WHEN** 终端已有活动会话时 Activity 被重建
- **THEN** 重建后的界面连接原会话，Shell 进程数量与重建前一致

### Requirement: 进程回收后不恢复会话

系统回收应用进程时，Rust 状态与 PTY 子进程 MAY 随之消失。应用 MUST NOT 持久化或
恢复会话数据，也 MUST NOT 在新进程中伪造已恢复的终端状态；新进程按冷启动路径建立
新的会话。

#### Scenario: 进程回收后冷启动

- **WHEN** 系统终止应用进程后用户重新启动应用
- **THEN** 应用从冷启动状态开始，不恢复旧会话、标题或终端内容

### Requirement: 启动后自动弹出输入法

应用启动并进入终端页面时 MUST 自动弹出输入法，使用户无需先点一下终端就能输入。
`termux.properties` 的 `hide-soft-keyboard-on-startup` 为 `true` 时 MUST NOT 弹出，
且该行为 MUST 只影响启动这一次。

#### Scenario: 默认启动弹出输入法

- **WHEN** 应用启动并显示终端页面
- **THEN** 输入法自动弹出，键盘上方的修饰键栏不被遮挡

#### Scenario: 配置关闭启动弹出

- **WHEN** `termux.properties` 设置 `hide-soft-keyboard-on-startup = true`
- **THEN** 应用启动后不自动弹出输入法

### Requirement: 前后台切换暂停与恢复渲染

应用进入后台时 MUST 暂停当前会话的渲染；切回前台时 MUST 恢复渲染并呈现最新可用帧。
暂停渲染 MUST NOT 关闭会话、停止 PTY 或销毁终端状态。

#### Scenario: 后台期间暂停渲染

- **WHEN** 应用进入后台
- **THEN** 当前会话停止提交新帧，PTY 与会话仍存活

#### Scenario: 回到前台恢复渲染

- **WHEN** 应用从后台回到前台
- **THEN** 当前会话恢复渲染，不出现黑屏或永久停帧

### Requirement: 回到前台恢复离开时的输入法

应用在输入法可见时离开前台，回到前台后 MUST 主动重新请求输入法，MUST NOT 依赖平台
自动恢复——平台不保证还回键盘，缺席即用户看到的「内容按隐藏态归位、点一下又跳回去」。

「离开时键盘在场」的判定 MUST NOT 依赖 insets 与失焦的到达顺序：平台可能先派发隐藏态
insets 再通知失焦。恢复请求 MUST 重试到超时，而不是只发一次——窗口或输入连接尚未就绪时
`show` 会被平台静默丢弃。等待上限 MUST 覆盖输入法冷启动（实测可达数秒，取 10 秒）。

恢复期间再次离开前台、或用户关闭软键盘时，MUST 结束本次恢复并取消在途重试：
否则旧计时器会在后台或已禁用状态下超时，`pendingKeyboardRestore` 残留使下一次
回前台不再发起请求，位移也会冻结在离开时的值。用户关闭软键盘时 MUST 按隐藏态
收尾（位移归零、键栏与网格同步）。

#### Scenario: 输入法可见时切后台再回来

- **WHEN** 输入法可见时应用进入后台，随后回到前台
- **THEN** 输入法重新显示，终端位移回到离开时的值

#### Scenario: 首次恢复请求被平台丢弃

- **WHEN** 回前台后第一次 `show(Type.ime())` 因窗口或输入连接未就绪被丢弃
- **THEN** 在超时前按固定间隔重试，输入法最终显示；超时仍不可见才按隐藏态归位

### Requirement: Activity 重建不得重放启动 Intent 的状态改写

Activity 因配置变化重建时会再次收到同一个启动 Intent。应用 MUST NOT 因此重放该
Intent 带来的状态改写：MUST NOT 再次切换到桌面通知所属的会话，MUST NOT 再次打开
设置覆盖层。新投递的 Intent（冷启动或 `onNewIntent`）MUST 照常生效。

#### Scenario: 重建不重放通知切换

- **WHEN** Activity 因配置变更重建并再次收到带会话 id 的启动 Intent
- **THEN** 不再次切换会话，用户当前所在会话保持不变

#### Scenario: 重建不重放打开设置

- **WHEN** Activity 因配置变更重建并再次收到带打开设置 extra 的启动 Intent
- **THEN** 设置覆盖层保持重建前的开合状态，不被重新打开

#### Scenario: 新投递的通知点击仍切换会话

- **WHEN** 用户点击桌面通知且该 Intent 为新投递
- **THEN** 应用切换到通知所属的会话

### Requirement: 设置覆盖层的开合状态跨 Activity 重建保持

设置覆盖层的开合状态 MUST 跨 Activity 重建保持：重建前打开的仍打开，重建前已
关闭的 MUST NOT 因重建重新打开。覆盖层状态 MUST NOT 由启动 Intent 决定——Intent
只在本次新投递时触发一次打开。

#### Scenario: 重建前打开的设置页仍打开

- **WHEN** 设置覆盖层打开时 Activity 因配置变更重建
- **THEN** 重建后设置覆盖层仍打开

#### Scenario: 已关闭的设置页不因重建重新打开

- **WHEN** 设置覆盖层已关闭时 Activity 因配置变更重建
- **THEN** 重建后设置覆盖层仍关闭

### Requirement: 外部 Intent 的数据只走结构化通道

外部应用可投递的启动 Intent MUST 只经结构化通道被消费：布尔、长整型与受限枚举取值
各自对应一个既有动作。外部字符串 MUST NOT 被键入 PTY、MUST NOT 拼进命令行、
MUST NOT 当作工作目录或环境变量取值。取值不合法时 MUST 拒绝，MUST NOT 回落成
宽松默认；每次外部输入的处置修复 MUST 留一个可离线运行的回归用例。

#### Scenario: 外部字符串不得键入 PTY

- **WHEN** 第三方应用投递带任意字符串 extra 的启动 Intent
- **THEN** 应用 MUST NOT 把该字符串写入 PTY、命令行、工作目录或环境变量
- **AND** 只接受布尔、长整型与枚举取值；未知枚举值 MUST 拒绝

#### Scenario: 引导包地址只认官方预设

- **WHEN** 启动 Intent 携带的不是本变种官方预设的引导包地址
- **THEN** MUST 拒绝该请求，MUST NOT 下载或解压该地址的归档

#### Scenario: 未知日志等级取值不占告警档

- **WHEN** 启动 Intent 带来未知的日志等级名
- **THEN** MUST 拒绝该取值（不套用任何等级），MUST 记为 debug，MUST NOT 记为 warn
      或 error
- **AND** MUST NOT 把该取值原样写进日志

#### Scenario: 外部输入的修复留永久回归测试

- **WHEN** 修复一处外部输入的处置缺陷
- **THEN** MUST 留一个不依赖网络与真机的回归用例
