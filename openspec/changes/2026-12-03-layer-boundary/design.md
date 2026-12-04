# Design

## Context

现状测量（提交 `6f6d12be`）：

- Kotlin 117 个文件、约 3.1 万行：`ui` 34 / 11,309，`runtime` 29 / 7,800，`settings` 9 / 2,283，
  `bridge` 6 / 2,079。
- 下层引用 UI 共 13 处：`runtime` 10（4 个 surface 策略、2 个键栏度量、3 个主题类型，
  加 `CoverCapture` 对 `BackgroundRenderPause` 的引用），`settings` 3（主题模式与仓库）。
  其中 4 个文件（`BackgroundRenderPause`、`RenderPauseLedger`、`SurfaceAttachGate`、
  `SurfaceOwnership`，共 212 行）只依赖 `androidx.annotation`，与 UI 无关；`extra-keys` 的
  解析（`KeyAction`/`resolveKey`/`resolvePopup`）与行数计算也不依赖 Compose。
- `runtime` 唯一一处 Compose UI 引用是 `TerminalRuntime.kt:13` 的 `toArgb`；另两处
  `androidx.compose.runtime` 是刻意持有的快照状态（`surfaceRecreateSignal`，代码注释已说明
  不能用回调或帧轮询替代）。
- `ui` 直接引用 `NativeBridge` 的文件有 2 个：`TerminalScreen.kt`（全局查询与一处重复守卫）、
  `ui/theme/ThemeRepository.kt`（主题目录）。
- Rust 已是单向：`terminal` 61 / 24,498（零 wgpu 引用）、`render` 45 / 22,164、`android`
  50 / 9,859；代码级跨层依赖为零，`render/font/pipeline.rs:47` 只有一条指向 `crate::android`
  的文档链接。
- 现有门禁：`scripts/check.nu:15` 运行 semgrep，CI 在 `.github/workflows/check.yml:43`
  调用该脚本。JNI 守卫等静态约束已由 `.semgrep/rules.yml` 表达。

## Goals / Non-Goals

**Goals:**

- `ui` 不再被 `runtime`/`settings` 等下层引用，反向依赖清零；真正抽取仍需后续的视图宿主
  契约（见 Non-Goals）。
- Compose UI 工具包与 `NativeBridge` 的直连范围收敛到明确的两三个包。
- Rust 三层方向由门禁冻结，回归立即失败。
- 不改变任何用户可见行为，不新增 Gradle 模块或 crate。

**Non-Goals:**

- 不追求所有非根包的严格 DAG：`runtime ↔ settings`（`LogUtil`、`ThemeRepository`）与
  `runtime ↔ service`（前台服务入口）仍是有环的，留待服务层变更。
- 不移动 `LogUtil`/`LogLevel`、`termux.properties` 配置模型，不改 `TerminalSurface` 的
  ViewModel 依赖；这些是后续抽取 `:terminal-view` 的前置工作。
- 不改 `docs/specification/`、`scripts/`、`Cargo.toml`、`build.gradle.kts`。

## Decisions

### 1. 用 semgrep 固化，而不是 Gradle 任务或 Rust 测试

`scripts/check.nu` 已经运行 semgrep，CI 也调用该脚本；JNI 守卫就是同一机制。新增 3 条
Kotlin 规则，Rust 两方向沿用已有的 `no-render-in-terminal` 与 `no-android-in-render`，
即可同时覆盖两端，且不需要改受保护的 `scripts/check.nu`，也不给每次构建增加任务。
Gradle 任务方案需要改 `build.gradle.kts` 并单独接门禁；Rust 测试方案只能覆盖 Rust。

### 2. 主题拆为纯模型 + 原生仓库 + Compose 映射

- `theme`（新包）：`TerminalTheme`、`AppThemeMode`、`TerminalThemeMode`、
  `resolveTerminalThemeName`、`resolveAppDarkMode`。颜色改为 ARGB `Int`，与原生打包的
  `0xRRGGBB` 同域，Compose `Color` 只在 UI 边界构造。
- `runtime/ThemeRepository.kt`：目录缓存与字节解析，继续直接使用 `NativeBridge`。
- `ui/theme/MaterialTheme.kt`：只保留 `resolveMaterialColorScheme` 与 Material3 映射。

仓库放 `runtime` 而不是 `bridge`/`settings`/`theme` 的理由：`runtime` 已持有 `NativeBridge`
与进程级状态；`settings` 已依赖 `runtime`，不新增环；放 `bridge` 会与 `bridge → settings`
的配置类型形成两包环，放 `theme` 会形成 `theme → bridge → settings → theme` 三包环。

### 3. 渲染暂停策略下移到 runtime，extra-keys 语义下移到 settings

4 个 surface 策略文件是运行期的生命周期策略，`ui` 与 `runtime` 都使用；下移后 `ui` 从
`runtime` import，方向正确，且没有 Compose 依赖。

`extra-keys` 的 `KeyAction`、键解析与行数计算是 `termux.properties` 的语义，和
`TerminalKeyCatalog`、`MacroParser`、`ExtraKey` 同属 `settings`；移到 `settings` 后，
`ui/ModifierBar` 只保留 `ExtraKeySlot`、键帽标签与 Compose 渲染。`buttonHeightDp` 是
`terminal-toolbar-height` 属性到 dp 的映射，同样归 `settings`，运行期用它预留网格行数。

### 4. 只禁 Compose UI 工具包，保留 runtime 的快照状态

`runtime` 的 `surfaceRecreateSignal` 是刻意选择的快照状态（见 `TerminalRuntime.kt` 注释），
替换成 `StateFlow`/回调会改变仪器化 idling 行为；`KeyAction` 的 `@Immutable` 也是 Compose
稳定性契约。故门禁只禁 `androidx.compose.ui|material3|foundation|animation` 与
`androidx.activity.compose`，放行 `androidx.compose.runtime`。这样既消除 `toArgb` 的 UI
依赖，也不推翻已论证的设计。

### 5. UI 的原生查询经 bridge

在 `bridge` 增加带加载守卫的全局查询函数（搜索查询上限），把 `UnsatisfiedLinkError` 的
捕获留在桥接层；`TerminalScreen` 改调该函数。`clearNativeSearch` 里的
`isNativeLoaded` 守卫删除：`runtime.bridge()` 为 null 时已提前返回，原生库不会卸载，
该检查是重复的。

### 6. 根包是应用组装层，不纳入 UI 禁引

`MainActivity`、`TerminalApp`、`SelectionState` 需要 import UI；根包在 UI 之上。
`ui` 反向 import 根包的 `TerminalViewModel` 是已知环，本次不动：抽取视图时需要的是
`TerminalSurface` 的宿主回调契约，单纯移动 ViewModel 不能解决问题。

### 7. Rust 规则匹配代码依赖而非注释

规则匹配 `^\s*use crate::render` 与 `crate::render::`（`android` 同理），不匹配裸模块名，
因此 `[`crate::android`]` 这类文档链接不会误报。

## Risks / Trade-offs

- **ARGB 转换错色** → 颜色域与原生一致，转换只发生在 `Color(Int)`；保留/补充主题解析单测，
  断言字节 → ARGB 的值与 Compose 往返一致。
- **包移动漏改引用** → 编译器会拦截；`theme` 的 7 个主源码消费者与 14 个测试文件逐处更新，跑
  `testDebugUnitTest` 与主题/设置相关仪器化用例。
- **semgrep 正则误报注释或字符串** → Kotlin 规则锚定 `^import`；Rust 规则要求 `use` 或 `::`
  路径；实施后先跑一遍全树 semgrep，确认零命中。
- **根包豁免留下 UI ↔ 根包环** → 在规范中写明根包是组装层；抽取 `:terminal-view` 时以
  view-client 契约替代直接引用，作为后续变更。
- **`ThemeRepository` 留在 runtime 使 runtime 继续承担配置缓存** → 可接受：它已持有原生访问与
  进程级状态；服务层重构时再决定是否下移到 `config`。

## Migration Plan

1. 先移 4 个策略文件与主题模型，更新 import，跑单测。
2. 再移 `ThemeRepository` 与 UI 原生查询，跑主题/设置用例。
3. 最后加 semgrep 规则并跑 `semgrep --config .semgrep/rules.yml`，确认现有树零命中。
4. 回滚即 revert 单个提交；无数据格式与设置键变化（主题仍按原字节解析，ARGB 仅内部表示）。

## Open Questions

无。
