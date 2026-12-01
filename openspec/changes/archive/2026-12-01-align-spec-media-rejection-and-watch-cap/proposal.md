# Proposal

## Why

两处规范与实现不符，且其中一处与另一份规范互相矛盾：

1. `logcat-hygiene`「图像传输介质的路径解析基准由上游决定」把共享内存介质的拒绝
   归给上游，并点名一个上游 Rust 绑定里并不存在的符号 `UnsupportedMedium`。实际
   实现按 `kitty-graphics`「无法服务的介质由本层按上游错误语义代答」在本层代答，
   回的是与上游同款的 `EINVAL: unsupported medium`。两份规范对「谁拒绝」的口径
   相反：按 `logcat-hygiene` 核对会得出「上游拒绝」的错误结论，按 `kitty-graphics`
   核对又与前者冲突。
2. `documents-provider`「终端侧改动即时广播，列表不留幽灵行」写监视目录的
   「应用级上限约 128」，实现的上限是 `MAX_WATCHED_DIRECTORIES = 64`（系统 inotify
   实例预算约 128，本仓留足余量取 64）。规范与实现的注释都写「约 128」，核对者
   按规范查常量会得到不符的结论。

## What Changes

- `logcat-hygiene`：共享内存介质的拒绝归属改为「本层按上游错误语义代答」，
  点名上游可见的错误文本 `EINVAL: unsupported medium`（上游 Rust 绑定未把该拒绝
  暴露成具名变体，规范 MUST NOT 引用不存在的符号），并指向 `kitty-graphics` 的
  对应要求；「不得把上游平台限制误记为应用侧缺陷」这一归因纪律保持不变。
- `documents-provider`：监视目录上限写实为 64，并写明系统 inotify 实例预算约 128、
  本仓留足余量的由来。
- `DocumentWatcher` 的类注释同步写实上限值。

## Capabilities

### New Capabilities

无。

### Modified Capabilities

- `logcat-hygiene`：「图像传输介质的路径解析基准由上游决定」——共享内存介质的拒绝归属
- `documents-provider`：「终端侧改动即时广播，列表不留幽灵行」——监视目录上限的数值

## Impact

- `openspec/specs/logcat-hygiene/spec.md`：共享内存介质一段改写
- `openspec/specs/documents-provider/spec.md`：监视上限一句改写
- `android/app/src/main/java/terminal/emulator/DocumentWatcher.kt`：类注释写实上限
- 受影响的行为：无。两条规范改的是对既有实现的表述，代码行为不变。
