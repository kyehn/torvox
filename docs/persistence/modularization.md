# 终端项目的模块化分层研究（termlib / termux-app）

## 来源与口径

- `termux-app`：<https://github.com/termux/termux-app>，HEAD `8629e632`（2026-12-03）。
- `termlib`：<https://github.com/connectbot/termlib>，HEAD `5219b9bb`（2026-12-03）。
- 本仓：`6f6d12be`（2026-12-03）。
- 行数按扩展名统计 `src/main`（termlib 额外分主源集与测试源集），空行与注释计入；文件数按
  源文件计。上游模块行数只作规模对照，不追求与历史快照一致。
- 既有逐项研究见 `docs/persistence/termlib.md`、`docs/persistence/termux-app.md`；本文只讨论
  拆分、分层与库化。

## 结论

本仓的合适形态是「两层核 + 一层壳」，不是 Gradle 多模块：

- Rust `terminal`（VT 与终端状态，零 `wgpu`）与 `render`（绘制后端）已是单向 DAG，
  `android` 是适配层。这是本仓相对 termux 的真正优势，应保持并冻结方向。
- Kotlin 侧只有一个消费者，拆 `:terminal-view` 的收益要等第二个宿主才出现；现在应先把
  `ui` 变成「不被下层引用」的顶层包，并把 Compose UI 与 `NativeBridge` 的直连范围收窄。
- `termux` 的 `termux-shared` 说明「先建 shared 模块」是陷阱：它 120 个文件、2.67 万行，
  反而依赖 `terminal-view`，成了上层垃圾桶。
- `termlib` 说明「单 AAR + 深模块」可行，但代价是 29 个参数的公开 Composable、二进制兼容
  重载与发布/API 跟踪税；值得抄的是宿主 JNI + 共享测试的基建，不是模块数量。

## termux-app：四模块，但不是分层

| 模块 | 主源码文件 | 主源码行数 | 直接依赖 |
| --- | ---: | ---: | --- |
| `terminal-emulator` | 18 | 7,801 | `androidx.annotation` |
| `terminal-view` | 8 | 2,880 | `terminal-emulator` + `annotation` |
| `termux-shared` | 120 | 26,748 | `terminal-view`、appcompat/material、Guava、Markwon、commons-io、termux-am 等 |
| `app` | 33 | 6,953 | `terminal-view`、`termux-shared` |

总主源码约 44,382 行，`app` 只占 15.7%，`termux-shared` 占 60.3%，且其源码下共有 61 个目录。

关键事实：

- `terminal-emulator` 是干净叶：依赖面只有注解库，18 个文件覆盖 `TerminalEmulator`、
  `TerminalSession`、`TerminalBuffer`/`TerminalRow`、`TerminalOutput`、`KeyHandler` 等。
  它是 termux 唯一真正可独立复用的层。
- `terminal-view` 的宿主接缝是 `TerminalViewClient`（`terminal-view/src/main/java/com/termux/view/TerminalViewClient.java:17`），
  23 个回调方法。视图不持有 PTY、会话策略或设置，方向正确；但 2,880 行里仍混有
  `TerminalView` 的触摸、缩放与渲染细节，抽出来只能作为「终端 View」而不是完整终端。
- `termux-shared` 名字像底座，实际在 `terminal-view` 之上：`TermuxTerminalViewClientBase`
  直接 import `com.termux.view.TerminalViewClient`，`TerminalExtraKeys` import
  `TerminalView`。它同时装下修饰键、主题、shell 环境、通知、安装器辅助等，源码目录 61 个。
  这是「没有依赖方向时，shared 会变成上层杂物间」的实证。
- `app` 只剩 Service/Installer/Activity 与 33 个文件，但 `sharedUserId` 与 termux-am 把
  进程边界绑死，模块化并没有带来可替换的宿主面。

可抄的：`terminal-emulator` 的「引擎不依赖视图」和 `TerminalViewClient` 的宿主回调。
不可抄的：先建一个 `shared` 模块再往里堆。

## termlib：一个深模块，发布税很高

`:lib` 是唯一发布的 AAR，`:test-app`、`:macrobenchmark` 只作验证宿主。

| 部分 | 文件 | 行数 |
| --- | ---: | ---: |
| `lib/src/main` Kotlin | 57 | 15,797 |
| `lib/src/test` Kotlin | 54 | 13,155 |
| `lib/src/androidTest` Kotlin | 12 | 1,596 |
| `lib/src/sharedTest` Kotlin | 7 | 1,813 |
| C/C++（含 vendored libvterm 与 JNI） | — | 11,235 |

公开面：

- `lib/api.txt` 414 行、32 个公开类型（含 sealed 子类与 companion）；`lib/src/main` 有 149 处
  `internal`。Metalava 跟踪 API，Maven Publish、Dokka、Kover、Roborazzi 都在 `:lib` 上。
- `Terminal(...)` 这个公开 Composable 有 29 个参数；为二进制兼容保留了一个
  `@Deprecated(level = HIDDEN)` 的 26 参数重载（`lib/src/main/java/org/connectbot/terminal/Terminal.kt:394`）。
- 测试基建值得单独记：`:lib` 用宿主 CMake 构建 `jni_cb_term`，JVM 测试（Robolectric）能跑真
  libvterm；`sharedTest` 同时挂到 `test` 与 `androidTest`，同一批断言跨 JVM/设备。
- 组件只做显示：PTY、SSH、网络由宿主负责，`writeInput` 喂字节、`onKeyboardInput` 回字节。

结论：单模块可以是好的库边界，但「深模块」不等于「零成本」。公开 Composable 的参数表、
`@Deprecated(HIDDEN)` 重载、Metalava/Dokka 与四套测试源集都是持续税；只有出现外部宿主时
才值得付。

## 本仓：Rust 已分层，Kotlin 还是壳

### Rust

| 层 | 文件 | 行数 | 依赖 |
| --- | ---: | ---: | --- |
| `native/src/terminal` | 61 | 24,498 | 仅内部日志模块，`wgpu` 引用 0 |
| `native/src/render` | 45 | 22,164 | `terminal` |
| `native/src/android` | 50 | 9,859 | `terminal` + `render` |

代码级跨层依赖为零；`render/font/pipeline.rs:47` 只有一条指向 `crate::android` 的文档链接。
方向已正确，缺的是编译器/门禁强制：新增一处 `use crate::render` 不会有人拦。

### Kotlin

117 个文件、30,941 行：

| 包 | 文件 | 行数 | 角色 |
| --- | ---: | ---: | --- |
| `ui` | 34 | 11,309 | Compose 屏幕、Surface、键栏、手势 |
| `runtime` | 29 | 7,800 | 会话、线程、surface 生命周期 |
| `settings` | 9 | 2,283 | 偏好、termux.properties、字体 |
| `bridge` | 6 | 2,079 | JNI 外观、渲染契约 |
| `input` | 5 | 440 | 输入映射，零依赖 |

阻塞点：

- 本变更前非根包 import `ui` 共 13 处（`runtime` 10、`settings` 3）；现已下移为 0，
  只剩根包组装层 8 处（`MainActivity`、`TerminalViewModel`、`SelectionState`），
  由 semgrep 的 `no-ui-import-outside-ui` 固化。
- `runtime` 已无 `androidx.compose` 引用：`surfaceRecreateSignal` 改为 `StateFlow<Int>`，
  光标色直接取 ARGB；`settings/ExtraKeySemantics` 也去掉了 `@Immutable`。
- `ui` 已无 `NativeBridge` import（只剩一条说明性注释）；搜索查询上限的加载守卫收归
  `bridge.searchQueryMaxCharsOrZero`，由 `no-native-bridge-in-ui` 固化。
- `ui/TerminalSurface.kt` 1,352 行、93 处成员声明（63 处非 private），同时依赖
  `TerminalViewModel`、`Bridge` 与 `runtime`/`input` 类型；它事实上是「终端 View」，但还没有
  `TerminalViewClient` 那样的宿主契约。
- 根包 `TerminalViewModel`/`TerminalApp` 与 `ui` 互相引用；根包是组装层，这个环不在本次
  范围内，抽取视图时要先有 view-client 契约。

按 termux 的教训，现在不应新建 `shared` 或 `:terminal-view`；按 termlib 的教训，也不应为了
「像库」而提前背发布税。先做边界收敛，计划见
`openspec/changes/2026-12-03-layer-boundary/`。

## 拆分触发条件

| 触发 | 动作 |
| --- | --- |
| 出现第二个 Android 宿主/演示 app，需要嵌入终端视图 | 抽 `:terminal-view`：先把 `TerminalSurface` 的 1,352 行与 93 处成员收成宿主回调，反转 `ui→runtime/settings/bridge` 的 40 处 import |
| 出现第二个 Rust 消费者，或核测试必须绕开 `wgpu` | 拆 Cargo workspace：`terminal` 独立 crate；需先改受保护的 crate 结构声明，不引入 features |
| 服务层变更使 `LogUtil`/配置模型下移 | 消除 `runtime ↔ settings` 环，再评估 `theme`/`config` 包 |
| 仅单应用、单 `applicationId` | 不拆；只保留门禁与包边界 |

## 风险与未验证项

- 本次只做了源码/构建文件级审计，没有在设备上测量拆模块后的构建或启动收益；结论依赖
  「单消费者」这一前提，若计划支持外部宿主，优先级要反过来。
- termux/termlib 的行数随上游 master 变动；本文锚定上述两个 commit，后续复核需重取。
- `docs/specification/` 未声明模块结构，本结论不构成规范变更；若要把「不拆」写成长期约束，
  需另开规范变更。
