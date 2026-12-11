# layer-boundary Specification

## Purpose

约束 Kotlin 包与 Rust 模块的依赖方向，使 UI 层与渲染核心可以被替换或抽取时不必回头拆解
下层，并让违反方向的改动在验证门禁中立即失败。约束作用于生产源码
（`android/app/src/main` 与 `native/src`），不含测试源集。

## Requirements

### Requirement: UI 包不得被非 UI 层引用

`terminal.emulator.ui` 下的类型 MUST NOT 被应用根包与 UI 包自身之外的代码引用。UI 与下层
共同需要的类型 MUST 位于 UI 之下的包。

#### Scenario: 下层引用 UI

- **WHEN** `runtime`、`settings`、`bridge` 或任何新增包 import `terminal.emulator.ui.*`
- **THEN** 验证门禁 MUST 失败，并指出文件与违规 import

#### Scenario: 新增包引用 UI

- **WHEN** 新增一个顶层包并 import `terminal.emulator.ui.*`
- **THEN** 该包 MUST 自动受同一约束，不需要维护 allowlist

### Requirement: Compose UI 工具包限定在 UI 层

`androidx.compose.ui`、`androidx.compose.material3`、`androidx.compose.foundation`、
`androidx.compose.animation` 与 `androidx.activity.compose` MUST 只出现在
`terminal.emulator.ui` 与应用根包。`androidx.compose.runtime` 的快照状态与稳定性注解 MAY
由下层使用。

#### Scenario: 下层引入 Compose UI

- **WHEN** 非 UI 包 import `androidx.compose.ui.*` 或其余被禁的 UI 工具包
- **THEN** 验证门禁 MUST 失败并指出该 import

#### Scenario: 下层只用 Compose 运行时

- **WHEN** 下层只 import `androidx.compose.runtime.*` 以持有被 UI 观察的快照状态，或标注
  跨层传递的不可变类型
- **THEN** 门禁 MUST NOT 命中

### Requirement: JNI 直连限定在桥接与会话层

Kotlin 代码 MUST NOT 直接引用 `NativeBridge`，除非位于 `terminal.emulator.bridge`、
`terminal.emulator.runtime` 或应用根包。UI MUST 经桥接层暴露的接口访问原生能力。

#### Scenario: UI 直接 import NativeBridge

- **WHEN** `terminal.emulator.ui` 下的文件 import `NativeBridge`
- **THEN** 验证门禁 MUST 失败

#### Scenario: 全局原生查询

- **WHEN** UI 需要原生的全局只读查询（如搜索查询上限）
- **THEN** MUST 调用桥接层提供的接口；原生加载或链接失败 MUST 原样上抛，不得转为空值或缺省值

### Requirement: Rust 层方向必须单向

`terminal` 模块 MUST NOT 依赖 `render` 或 `android`；`render` MUST NOT 依赖 `android`。
`android` MAY 依赖两者。

#### Scenario: terminal 引用 render 或 android

- **WHEN** `native/src/terminal` 下出现对 `crate::render` 或 `crate::android` 的代码依赖
- **THEN** 验证门禁 MUST 失败并指出文件

#### Scenario: render 引用 android

- **WHEN** `native/src/render` 下出现对 `crate::android` 的代码依赖
- **THEN** 验证门禁 MUST 失败并指出文件

#### Scenario: 注释提及跨层模块

- **WHEN** 代码注释或文档链接只提到模块名，不构成依赖
- **THEN** 门禁 MUST NOT 命中

### Requirement: 层边界由现有验证门禁强制

上述约束 MUST 由仓库内的静态扫描规则表达，并随 `scripts/check.nu` 在持续集成中执行；
MUST NOT 依赖人工复核，也 MUST NOT 新增独立的构建步骤。命中 MUST 给出文件与违规依赖。

#### Scenario: 违反依赖方向

- **WHEN** 任一层边界被破坏
- **THEN** `scripts/check.nu` MUST 以非零状态退出并列出违规位置

#### Scenario: 合规代码

- **WHEN** 所有依赖都符合方向约束
- **THEN** 静态扫描 MUST NOT 产生命中
