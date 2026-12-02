# Spec Delta

## MODIFIED Requirements

### Requirement: 焦点上报直写子 PTY 且只在子进程启用 1004 时发送

DECSET 1004 焦点事件的 `CSI I`/`CSI O` MUST 直写子 PTY，MUST NOT 进入 VT 引擎（引擎的输出流解析器把 `CSI I` 当 CHT、把 `CSI O` 当非法 CSI，送入只会移动光标而非通知应用）；且只在子进程确实启用了 1004 时发送（xterm 语义）。序列 MUST 由 `libghostty-vt::focus::Event::encode` 按获焦或失焦事件产出，MUST NOT 在本仓另写字面量副本。

模式查询的等待窗口 MUST 严格宽于 VT 线程的空闲 tick：VT 线程只在命令批尾与 tick 到点时排空查询通道，窗口与之相等即与该 tick 赛跑，超时先到会被当成「子进程没开 1004」而静默丢掉这一次焦点上报。启用与未启用两条路径 MUST 都有确定性回归：启用序列先写入真实终端并确认排空，再观察焦点查询结果，MUST NOT 以固定睡眠代替状态同步。

#### Scenario: 1004 未启用时静默

- **WHEN** 子进程未启用 1004，视图发生焦点变化
- **THEN** 不向子 PTY 写入任何字节

#### Scenario: 1004 启用后上报获焦与失焦

- **WHEN** 子进程已启用 1004 且终端已确认处理该模式变更，随后分别发生获焦与失焦
- **THEN** 获焦输出上游编码的 `CSI I`，失焦输出上游编码的 `CSI O`，两者都直写子 PTY

#### Scenario: 查询窗口宽于 VT 空闲 tick

- **WHEN** 比对焦点模式查询的等待窗口与 VT 线程的空闲 tick
- **THEN** 前者严格大于后者
