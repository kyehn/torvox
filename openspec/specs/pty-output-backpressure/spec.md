# pty-output-backpressure Specification

## Purpose

PTY 输出从读取线程到 VT 引擎之间有两个有界通道（`output_rx` 与 VT 命令通道）。
本规范规定二者拥塞时的行为：**把压力传回上游，不丢字节**。终端状态必须与 PTY 流
逐字节一致——少一块，屏幕与真实输出就永久分叉，而分叉不可自愈、也不可诊断。

## Requirements

### Requirement: PTY 输出不得因下游拥塞而丢弃

VT 命令通道满时，会话 MUST 把**原始载荷**留到下一帧重试，并在同一帧内停止从
`output_rx` 取新数据。MUST NOT 丢弃该块，MUST NOT 跳过它去投递更新的块（命令通道是
FIFO，跳过去会让引擎按错误顺序解析同一段字节流）。

停手是背压的实现方式：`output_rx` 是有界通道，读取线程用阻塞 `send`，压力依次传到
PTY 的内核缓冲，最终让子进程的 `write` 阻塞。这是**期望**行为，不是故障。

#### Scenario: 命令通道拥塞

- **WHEN** 命令通道已满，收割到一块新的 PTY 输出
- **THEN** 该块 MUST 存入会话的单槽 `pending_pty_output` 并在下一帧优先补投；
      本帧 MUST 停止取新块；`poll_pty_output` MUST 返回真（本帧确实处理过 VT 数据）

#### Scenario: 补投仍失败

- **WHEN** 下一帧补投时通道仍满
- **THEN** 块 MUST 原样留在槽内继续等待，MUST NOT 取新块，MUST NOT 计入丢弃

#### Scenario: 补投成功

- **WHEN** 通道腾空后补投成功
- **THEN** 槽 MUST 清空，本帧继续按序处理新块

#### Scenario: 终端重置

- **WHEN** 用户触发 RIS 全重置
- **THEN** 槽 MUST 清空：重置的语义是抛弃旧终端状态，把重置前的字节补投进新网格
      等于用旧内容污染新会话

### Requirement: PTY 输出必须直透上游，不得在应用层改写字节

PTY 输出的字节 MUST 原样交给 libghostty 解析，MUST NOT 在应用层做 LF→CRLF 展开
或剔除 NUL。普通 shell 的 LF 已由内核 ONLCR 转为 CRLF；程序关闭 OPOST 或切 raw 时，
LF 要保留「只下移不回列」的语义。OSC/APC/DCS 的载荷内也可能出现 LF 与 NUL，提前
改写会破坏协议内容。LNM（模式 20）由上游按终端状态处理。

#### Scenario: raw 模式 LF 只下移不回列

- **WHEN** 程序关闭 OPOST 后通过 PTY 输出 `a` LF `b`
- **THEN** 终端收到裸 LF，`b` 落在下一行同一列（不回列）
- **AND** 应用层 MUST NOT 插入 `\r`

#### Scenario: LNM 开启后 LF 回列

- **WHEN** 终端开启模式 20 后输出 `a` LF `b`
- **THEN** 上游将 LF 按 CR+LF 处理，`b` 落在下一行第 0 列

#### Scenario: 载荷字节原样保留

- **WHEN** PTY 输出块内含 OSC/APC/DCS 载荷以及 LF、NUL
- **THEN** 交还重试的载荷与实际入队的字节 MUST 与原始输入逐字节一致
- **AND** MUST NOT 把载荷内的 NUL 删除或把 LF 改为 CRLF

#### Scenario: 丢弃计数不得虚增

- **WHEN** 载荷已交还调用方等待重试
- **THEN** MUST NOT 计入 `cmd_drop_log`：数据仍在应用手里，没有丢

### Requirement: 丢弃路径只保留给无重试槽的调用方

`pty_write` 保留给测试与一次性馈入。它 MUST 在通道满时按窗口累计告警（一个窗口一行、
带窗口内累计条数），MUST NOT 逐次告警——逐次告警正是本次要修的两万余行日志。

#### Scenario: 输出高峰

- **WHEN** 一段持续数十秒的输出高峰（例如 `yes`）期间命令通道反复拥塞
- **THEN** 应用侧 MUST NOT 出现逐块丢弃告警；会话路径不产生任何丢弃类日志

### Requirement: VT 应答写回零等待试写与失败退避

VT 应答（DSR/DECRPM/DA、OSC 52 应答等）逐帧收割持会话锁，写回 MUST
零等待试写：取不到写入锁或主端满立即留队，MUST NOT 等主端排空。
试写失败 MUST 指数退避重试（16ms 起、翻倍、500ms 封顶），退避期内只
收割入队不试写；队列排空后退避清零。只退回未写出的尾巴，顺序与
溢出丢最旧口径不变。

#### Scenario: 子进程不读 stdin 时不按住会话锁

- **WHEN** 子进程长时间不读 stdin、主端缓冲已满
- **THEN** 每帧收割至多一次失败的系统调用即返回，渲染与看门狗不被
  写回等待按住，应答在退避到期后重试
