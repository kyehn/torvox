# Design

## Context

原生逐格行文本以 Rust `char` 追加，每格对应一个 Unicode 码点；Kotlin `String` 下标却以 UTF-16 码元计。现有 `read_line_text_index_equals_grid_column_for_wide_chars` 只覆盖 BMP 中文，未覆盖星面码点。焦点编码的上游源码公开 `focus::Event::{Gained,Lost}.encode`，三字节缓冲足以容纳两种结果。当前 `flush` 会等待 VT 命令的 `FlushAck`，因此旧覆盖缺口记录中的“启用状态只能靠不定时睡眠”已不再成立。

## Goals / Non-Goals

**Goals:**

- 用最小代码修复跨语言坐标语义，不改变 JNI 形状。
- 消除焦点序列硬编码并保留无堆分配。
- 保持两条视口用例的独立断言，同时让滚动准备只有一份。

**Non-Goals:**

- 不引入 Unicode、PTY、焦点或测试框架新依赖。
- 不重构视口查询、焦点串行派发或选区状态机。
- 不把上游编码器自身的行为另建一套一致性测试；只验证本仓事件选择与接线。

## Decisions

### 按码点取格

`isWhitespaceCell` 先用 `codePointCount` 判定列是否存在，再以 `offsetByCodePoints` 找到完整码点并交给 `Character.isWhitespace(Int)`。负数、空行与越界列沿用空白语义。该路径只在长按时执行，线性扫描一行比引入 Unicode 库更简单，也不改变宽字符尾格由原生宽度事实吸附的既有顺序。

### 上游焦点编码

在 `Session::focus_event_bytes` 内以 `[u8; 3]` 调用上游 `Event::encode`，返回拥有所有权的定长数组，JNI 调用点改为借用该数组。编码长度与三字节缓冲不符或编码失败均显式 panic：这是上游固定事件的内部不变量，不得把编码故障伪装成“1004 未启用”。

测试先写入 DECSET 1004 并等待 `FlushAck`，再分别断言获焦和失焦的完整字节。这样验证的是本仓布尔事件到上游 `Gained/Lost` 的映射与模式门禁，不另测编码器的协议矩阵。

### 共享滚动夹具

在现有生命周期测试模块内增加一个返回 `(GhosttyTerminal, 回滚长度)` 的私有函数，统一“写 20 行 → 排空 → 校验回滚深度 → 上滚 → 再排空”。两条用例只保留各自的网格/文本断言，不引入跨模块测试工具。

### 依赖取舍

JDK 已提供码点 API，现有 `libghostty-vt` 已提供焦点编码；二者正好消除本地实现。ZIP、properties、搜索、滚动和 Unicode 宽度分别由 JDK、上游 `libghostty-vt` 或既有平台实现覆盖，没有证据支持新增 Commons、zip4j、Unicode 或测试等待库。Rust dry-run 无可更新包，上游 `master` 与当前钉点一致。

## Risks / Trade-offs

- 逐格码点扫描增加一次长整数转换 → 仅在长按路径执行，避免低价值抽象。
- 定长数组依赖上游焦点序列长度 → 同时校验实际写入长度，异常直接暴露。
- 并发会话仍在改其他源码 → 每个提交只暂存本项文件，提交后重新核对 HEAD 与工作树。
