# Tasks

## 1. 共享策略下移

- [x] 1.1 把 `BackgroundRenderPause`、`RenderPauseLedger`、`SurfaceAttachGate`、`SurfaceOwnership` 从 `ui` 移到 `runtime`，更新 `TerminalRuntime`、`CoverCapture`、`ResizeManager` 的 import；验证 `./gradlew :app:compileDebugKotlin` 通过，且 `grep -rn "terminal.emulator.ui.\(BackgroundRenderPause\|RenderPauseLedger\|SurfaceAttachGate\|SurfaceOwnership\)" android/app/src/main` 无输出。
- [x] 1.2 把 `KeyAction`、`KeyResolution`、`resolveKey`、`resolvePopup`、`isRenderableKey`、`extraKeyRowCount`、`buttonHeightDp` 与 `BUTTON_HEIGHT_DP` 从 `ui/ModifierBar.kt` 移到 `settings` 的新文件，`ModifierBar` 只保留 `ExtraKeySlot`、键帽标签与 Compose 渲染，运行期改从 `settings` 取行数与高度；验证 `ModifierBarLayoutTest`、`ModifierBarRobolectricTest` 通过，`./gradlew :app:compileDebugKotlin` 通过。

## 2. 主题拆分

- [x] 2.1 新建 `theme` 包，迁入 `TerminalTheme`、`AppThemeMode`、`TerminalThemeMode`、`resolveTerminalThemeName`、`resolveAppDarkMode`，颜色字段改为 ARGB `Int`，`fromPackedColors` 直接产出 ARGB；把模式解析测试移到 `theme`、目录解析测试留到 `runtime`，并补一条字节 → ARGB 的断言；验证 `./gradlew :app:testDebugUnitTest --tests "terminal.emulator.theme.*"` 通过。
- [x] 2.2 `ui/theme` 只保留 `resolveMaterialColorScheme` 与 Material3 映射，设置页的颜色预览改用 `Color(argb)`，运行期光标色直接取 ARGB；验证 `SystemBarIconThemeTest` 与主题设置相关编译通过。
- [x] 2.3 把 `ThemeRepository` 移到 `runtime`，更新 `settings`、`runtime`、`ui` 与测试（`ThemeRepositoryTest`、`TerminalThemePaletteTest`、`ClearAppDataOrderingTest`、`SettingsRepositoryTest`、`SettingsReadThreadTest` 及相关仪器化用例）的引用；验证 `./gradlew :app:testDebugUnitTest` 中主题与设置用例通过。

## 3. UI 原生出口

- [x] 3.1 在 `bridge` 增加带加载守卫的搜索查询上限接口（原生缺失时返回 0），`TerminalScreen` 改调该接口并删除 `clearNativeSearch` 里重复的 `isNativeLoaded` 检查；验证 `grep -rn "NativeBridge" android/app/src/main/java/terminal/emulator/ui` 只剩注释、`./gradlew :app:compileDebugKotlin` 通过。
- [x] 3.2 验证搜索关闭与超长查询路径行为不变：`coerceSearchQuery` 及搜索相关单测通过，空查询仍清空原生搜索状态。

## 4. 门禁规则

- [x] 4.1 在 `.semgrep/rules.yml` 新增 3 条 Kotlin 规则：非根包 import `terminal.emulator.ui`、UI 工具包越界、`NativeBridge` 越界；Rust 两方向沿用已有的 `no-render-in-terminal` 与 `no-android-in-render`。验证 `semgrep scan --error --config .semgrep/rules.yml android/app/src/main/java native/src` 零命中。
- [x] 4.2 用临时文件逐条制造违规（Kotlin 三个包各一处、Rust 两处），确认 semgrep 命中并指出文件后删除临时文件；验证 `git status` 无残留。

## 5. 集成验证

- [x] 5.1 运行 `scripts/check.nu` 全量门禁，验证 cargo fmt/clippy/test/doc/bench、semgrep、markdownlint、`openspec validate --all --strict` 与 Gradle 检查全部通过。
- [x] 5.2 复查 `docs/persistence/modularization.md` 的结论与本变更一致，并确认 `docs/specification/` 未被修改（`git diff -- docs/specification` 为空）。

## Workflow follow-up

- 审阅通过后归档本变更，使 `layer-boundary` 进入 `openspec/specs/`。
- 归档后检查主规范中的路径指针与 `docs/persistence/modularization.md` 仍然有效。
