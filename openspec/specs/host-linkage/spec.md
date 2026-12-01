# host-linkage Specification

## Purpose

宿主（`x86_64-unknown-linux-gnu`）链接口径：使用工具链默认链接器，不设覆盖。

## Requirements

### Requirement: 宿主链接器口径

宿主构建 MUST 使用工具链默认链接器（rust-lld）。`libghostty-vt.a` 中的 Zig
`compiler_rt.o` 与其余目标文件的重定位 MUST 能被它直接解析。

MUST NOT 以 `[target.*] rustflags`、`.cargo/config.toml` 或 CI 步骤覆盖链接器：
覆盖会把构建绑到某个具体链接器实现上（gold 已被 rustc 标记弃用），并把
「上游产物可链接」这一事实掩盖起来。

#### Scenario: 全新环境链接不失败

- **WHEN** 清空 `libghostty-vt-sys` 构建产物后执行
      `cargo build --manifest-path native/Cargo.toml`
- **THEN** 主机 cdylib、单测二进制与 bench 链接成功，MUST NOT 出现
      `undefined symbol` 类链接错误

#### Scenario: 不覆盖链接器

- **WHEN** 审查仓库根与 `native/` 的 `.cargo/config.toml` 及 CI 工作流
- **THEN** MUST NOT 出现 `-fuse-ld=` 之类链接器选择参数，也 MUST NOT 出现
      `--unresolved-symbols=ignore-*`、`--allow-shlib-undefined` 之类把真实
      未定义符号降级为静默的参数

#### Scenario: Android 链接口径不变

- **WHEN** 经 `cargo ndk` 构建 Android 目标
- **THEN** 使用 cargo-ndk 自带 lld，MUST NOT 受宿主链接参数影响
