# Proposal

## Why

`ui` 目前不是叶子：`runtime` 与 `settings` 反向引用了它 13 处，其中 4 个渲染暂停/窗口所有权
策略文件、整套主题模型，以及 `extra-keys` 的解析与行数计算本身就不是 UI，却被放在 `ui` 下；`runtime` 还引用了 Compose 的
`toArgb`，`ui` 则直接调用 `NativeBridge`。这些正是将来抽取可复用终端视图时的第一批阻塞点，
而现有门禁不检查依赖方向，回归不会出声。

对 termux 与 termlib 的研究结论（`docs/persistence/modularization.md`）是：本仓没有第二个
消费者，现在拆 Gradle 模块或 Cargo workspace 只会增加配置与兼容税；当下应先把 UI 与 Rust
核心的边界钉死，再按触发条件决定是否拆。

## What Changes

- 把 `BackgroundRenderPause`、`RenderPauseLedger`、`SurfaceAttachGate`、`SurfaceOwnership`
  从 `ui` 移到 `runtime`——它们被运行期使用，且不依赖任何 Compose/UI 类型。
- 把 `extra-keys` 的纯语义（`KeyAction`、`resolveKey`、`resolvePopup`、`isRenderableKey`、
  `extraKeyRowCount`、`buttonHeightDp` 及其常量）从 `ui/ModifierBar` 移到 `settings`；
  键帽布局与渲染仍留在 UI。
- 拆分主题：纯数据与模式解析（`TerminalTheme`、`AppThemeMode`、`TerminalThemeMode`、
  `resolveTerminalThemeName`、`resolveAppDarkMode`）移入新包 `theme`，颜色由 Compose `Color`
  改为 ARGB `Int`；原生主题目录仓库移入 `runtime`；Compose/Material3 映射留在 `ui.theme`。
- UI 的最后一处原生查询改经 `bridge` 的带加载守卫接口；删除 `clearNativeSearch` 中重复的
  `isNativeLoaded` 守卫。
- 新增 semgrep 规则，冻结四条边界：非根包不得 import `terminal.emulator.ui.*`；UI 工具包
  （`androidx.compose.ui|material3|foundation|animation` 与 `androidx.activity.compose`）只在
  `ui` 与根包出现；`NativeBridge` 只在 `bridge`、`runtime` 与根包出现；Rust 的 `terminal`
  不得依赖 `render`/`android`，`render` 不得依赖 `android`。
- 不拆 Gradle 模块、不拆 crate、不改任何用户可见行为。

## Capabilities

### New Capabilities

- `layer-boundary`: Kotlin 包与 Rust 模块的依赖方向、JNI 直连范围，以及这些约束的静态门禁。

### Modified Capabilities

无。

## Impact

- Kotlin：`ui`、`runtime`、`settings`、`bridge` 下的文件与 import；主题、extra-keys
  相关单测与仪器化用例的包名引用。
- 静态检查：`.semgrep/rules.yml` 新增规则；`scripts/check.nu` 与 CI 已执行 semgrep，无需改动。
- Rust：只新增扫描约束，不改源码。
- 受保护文件：`docs/specification/`、`scripts/`、`Cargo.toml`、`build.gradle.kts` 均不修改。
- 行为：ARGB 与 Compose `Color` 的转换保持同一色值；搜索上限与主题目录读取的降级路径不变。
