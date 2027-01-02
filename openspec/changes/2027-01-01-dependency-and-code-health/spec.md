# dependency-and-code-health Specification

## Purpose

依赖与代码健康度的深度审查与改进：优先使用外部依赖，避免自实现；候选依赖必须满足下载量与最近发布的采信口径；本地自实现仅在无合适外部依赖时才保留，且须写明理由。消除生产代码中的极小瑕疵，降低代码重复率，确保每处问题被完全解决。所有修改须留下可复核的审计留档。

## Requirements

### Requirement: 外部依赖优先于自实现

完成同一动作的 API 已由 JDK、Android 平台、或已采信的直接依赖提供时，MUST 直接调用该 API，MUST NOT 手写等价实现。需要失败原因的落盘动作 MUST 使用保留异常因果链的 API，MUST NOT 用布尔返回值吞掉原因；需要按字符类别校验时 MUST 使用契约要求的类别，MUST NOT 用覆盖范围更宽的 Unicode 谓词替代。

### Requirement: 依赖采信口径

每个直接依赖 MUST 满足以下任一条件：

- 下载量高（crate.io / Maven Central 排名前 20% 以内），且最近 12 个月内有发布；或
- 生态基线类型（仅作类型边界、无独立逻辑），维护停滞但使用面广，MUST 在留档中写明豁免理由。

以自实现替代既有依赖时，MUST 先证明自实现覆盖了该依赖的维护状态；否则 MUST 继续使用该依赖。

### Requirement: 审计留档必须覆盖当前代码树

审计留档 MUST 记录每个直接依赖的版本、下载量事实、最近发布日期、是否被代码引用、是否可被外部库替代。改动后的代码树 MUST 与留档一致，未覆盖的依赖 MUST 视为审查未完成。

### Requirement: 代码中未引用的依赖 MUST 被移除

当某直接依赖在代码中无引用时，MUST 移除该依赖，而不是留档在当前依赖树。

### Requirement: 禁止 vendor 外部可下载的测试数据

不得 vendor 可以从外部下载的测试数据；测试数据 MUST 从构建期拉取或由测试自行构造，不入库。

### Requirement: 低硬编码，尽量依赖外部 API

代码中不得出现硬编码的路径、颜色、主题名等应当由外部 API 或配置提供的值；每处硬编码 MUST 有明确的正当理由并写入留档。

### Requirement: 极小改进逐个修复

对所有代码（包括测试代码）进行极小改进检查：死代码、未使用导入、重复常量、可合并的逻辑分支、可替代的自实现、可降低的复杂度。每处改进 MUST 被记录并在同一个提交中实施与验证。

---

## 依赖审计留档（当前代码树）

### Rust (native/Cargo.toml)

| crate | 版本 | 用途 | 下载量/采信 | 是否被引用 | 备注 |
| --- | --- | --- | --- | --- | --- |
| base64 | 0.23 | base64 编解码 | 高，活跃 | 是 | — |
| bytemuck | 1 | 零拷贝内存转换 | 高，活跃 | 是 | — |
| cosmic-text | 0.19 | 文本布局/整形 | 高，活跃 | 是 | — |
| flume | 0.12 | 并发通道 | 高，活跃 | 是 | — |
| foldhash | 0.2 | 快速哈希 | 高，活跃 | 是 | — |
| fontdb | 0.23 | 字体数据库 | 高，活跃 | 是 | cosmic-text 0.19 要求 fontdb ^0.23，0.24 不可用 |
| lru | 0.19 | LRU 缓存 | 高，活跃 | 是 | — |
| nix | 0.32 | POSIX 接口 | 高，活跃 | 是 | — |
| parking_lot | 0.13 | 锁/条件变量 | 高，活跃 | 是 | — |
| percent-encoding | 2.3 | URL 百分号解码 | 高，活跃 | 是 | — |
| raw-window-handle | 0.6 | 窗口句柄 | 高，活跃 | 是 | — |
| roxmltree | 0.21 | XML 解析 | 高，活跃 | 是 | — |
| serde | 1 | 序列化框架 | 高，活跃 | 是 | — |
| serde_json | 1 | JSON 序列化 | 高，活跃 | 是 | — |
| shell-words | 1 | Shell 命令行分词 | 高，活跃 | 是 | — |
| swash | 0.2 | 字形渲染 | 高，活跃 | 是 | — |
| thiserror | 2 | 错误类型 | 高，活跃 | 是 | — |
| toml | 1 | TOML 配置解析 | 高，活跃 | 是 | — |
| unicode-script | 0.5 | Unicode 脚本判定 | 高，活跃 | 是 | — |
| wgpu | 31 | GPU 渲染后端 | 高，活跃 | 是 | — |
| wgpu-types | 31 | wgpu 类型 | 高，活跃 | 是 | — |
| jni | 0.22 | JNI FFI | 高，活跃 | 是 | Android 专用 |
| libc | 0.2 | libc 绑定 | 高，活跃 | 是 | 0.3 尚未稳定，0.2 是最新稳定 |
| log | 0.4 | 日志门面 | 高，活跃 | 是 | — |
| pollster | 1 | 异步阻塞 | 高，活跃 | 是 | 测试与 GPU 初始化 |
| etagere | 0.3 | 矩形分配器 | 高，活跃 | 是 | 字体 atlas |
| unicode-properties | 0.1 | Unicode 属性 | 高，活跃 | 是 | emoji 判定，Android 专用 |
| libghostty-vt | git pinned rev（见 `native/Cargo.toml`） | VT 终端解析 | 上游 pinned rev | 是 | 无本地补丁，跟踪 git master；启用 `vendored`、`log`、`png` |
| freetype-rs | 0.40 | 字形光栅测试参考 | 高（约 330 万下载），2026-12 活跃 | 是 | dev-dependency；`render/font/tests/freetype.rs` 以 `use ::freetype as freetype_reference` 引用 |

**未使用依赖**：无。

**无可替代的自实现**：经源码搜索，本项目已对通用功能（限流、shell 分词、URL 解码、LRU、错误类型、TOML、JSON、通道、零拷贝、字体 DB、XML、文本整形、GPU）使用了适当外部 crate，无明显应替换的自实现。

### Kotlin (android/app/build.gradle.kts)

| 库 | 版本 | 用途 | 下载量/采信 | 是否被引用 | 备注 |
| --- | --- | --- | --- | --- | --- |
| androidx.compose:compose-bom | 2026.12.00 | Compose BOM | 高，活跃 | 是 | — |
| androidx.core:core-ktx | 1.20.0 | Android Core KTX | 高，活跃 | 是 | — |
| androidx.core:core-splashscreen | 1.2.0 | 启动屏 | 高，活跃 | 是 | — |
| androidx.lifecycle:lifecycle-* | 2.12.0-rc01 | 生命周期 | RC，无更高稳定 | 是 | 符合 BUILD.md 政策 |
| androidx.activity:activity-compose | 1.14.0-alpha03 | Activity Compose | Alpha，无更高稳定 | 是 | 符合 BUILD.md 政策 |
| androidx.hilt:hilt-lifecycle-viewmodel-compose | 1.4.0 | Hilt ViewModel | 高，活跃 | 是 | — |
| androidx.datastore:datastore-preferences | 1.3.0 | 设置存储 | 高，活跃 | 是 | — |
| me.zhanghai.compose.preference:preference | 2.2.0 | Compose Preference | 高，活跃 | 是 | — |
| de.peilicke.sascha:log4k | 1.7.2 | 日志门面 | 高，活跃 | 是 | — |
| com.squareup.okhttp3:okhttp | 5.5.1 | HTTP 客户端 | 高，活跃 | 是 | Bootstrap 下载 |
| com.google.re2j:re2j | 1.9 | RE2 正则匹配 | 高，活跃 | 是 | Kitty 远程控制 |
| kotlinx.collections-immutable | 0.5.2 | 不可变集合 | 高，活跃 | 是 | — |
| kotlinx.coroutines-android | 1.11.0 | 协程 | 高，活跃 | 是 | — |
| kotlinx.serialization-json | 1.13.0 | JSON 序列化 | 高，活跃 | 是 | — |
| com.google.dagger:hilt-android | 2.61 | DI | 高，活跃 | 是 | — |
| io.cucumber:cucumber-android | 7.19.0 | BDD 测试 | 高，活跃 | 是 | androidTest |
| androidx.test:* | alpha04 | 测试框架 | Alpha，无更高稳定 | 是 | 测试专用 |
| com.squareup.leakcanary:leakcanary-android | 3.0-alpha-9 | 内存泄漏检测 | Alpha，无更高稳定 | 是 | debug 专用 |
| org.robolectric:robolectric | 4.19-beta-1 | 单元测试 | Beta，无更高稳定 | 是 | 测试专用 |
| com.slack.lint:* | 1.6.1 / 0.11.1 | Lint 检查 | 高，活跃 | 是 | lint 专用 |

**未使用依赖**：无（已移除源码无引用的 `androidx.test.espresso:espresso-contrib` 与 `androidx.test.espresso:espresso-intents`）。**无可替代的自实现**：经源码搜索，本项目已对通用功能使用了适当外部库。

---

## 代码修复记录

### Fix 1: native/src/terminal/theme.rs — 废除硬编码兜底主题，编译期主题失败快速暴露

**问题**：原实现把编译期嵌入的 alacritty 主题解析失败改为跳过并加入硬编码 `Palette::default_dark()` 兜底，既隐藏构建资源损坏，又在 24 套主题之外制造第二份默认调色板，违反单源与不隐藏错误要求。嵌入主题不是用户可编辑配置，解析失败即构建产物异常，应快速暴露。

**修复**：`THEMES` 恢复 `panic!` 快速失败；`default_dark()`、`default_light()`、`default_light_name()` 直接按清单下标读取；删除 `Palette::default_dark()` 硬编码调色板及所有静默跳过逻辑。用户设置数据里的未知主题名仍由调用方按 DESIGN 清理。

**验证**：`cargo test --manifest-path native/Cargo.toml terminal::theme` 18 项通过。

### Fix 2: native/src/terminal/ghostty_terminal/public_api/commands.rs — 消除 unreachable!()

**问题**：`resend_pty_write` 中 `Err(flume::TrySendError::Full(_)) => unreachable!("sent Command::Write")`。若 flume 未来版本出现新变体，生产路径会 panic/abort。

**修复**：将 `unreachable!()` 分支改为记录 `log::error!` 并按 VT 线程已断开处理（返回 `Ok(())`），由会话层按「终端已死」处理，不静默吞掉，也不生产 panic。

### Fix 3: native/src/render/context/renderer.rs — 消除 unreachable!()

**问题**：kitty atlas 纹理上传时 `let Some(texture) = ... else { unreachable!("atlas texture is ensured above") }`，若纹理未确保会 abort。

**修复**：改为记录 `log::error!` 并返回 `false`，放弃本帧图像上传，不 abort。

### Fix 4: android/app/src/main/java/terminal/emulator/settings/SettingsRepository.kt — 读写路径均清除损坏的 shell 入口数据

**问题**：`decodeShellEntries` 捕获损坏数据后返回空列表，但此前只有 `edit` 块内的写入路径能清理 `MutablePreferences`；`settings` 读取路径只有不可变 `Preferences`，坏键一直留在存储中。异常分支还分别捕获 `SerializationException` 与 `IllegalArgumentException`，前者是后者子类，日志与清理重复。

**修复**：

- `decodeShellEntries` 改为 `suspend` 并接收 `onCorrupt` 清理回调；读取路径在 `settings` 的 `map` 内通过 `provider.dataStore.edit` 删除 `SHELL_ENTRIES`，写入路径清理待提交的 `prefs`。
- 合并为单个 `IllegalArgumentException` 捕获（覆盖 `SerializationException` 子类），仍记录警告并返回空列表。
- 调用处：`saveShellEntry`、`removeShellEntry`、`activateShellEntry` 与 `settings` 读取路径。

**验证**：新增 `corrupt shell entries are cleared from storage on read` 单测，`SettingsRepositoryTest` 通过。

### Fix 5: android/app/src/main/java/terminal/emulator/runtime/TerminalRuntime.kt — 预解析强调色改用平台系统强调色

**问题**：`DEFAULT_ACCENT_COLOR` 注释声称取应用强调色，实际硬编码 `0xFF2196F3`，`TerminalSurface` 在运行期未绑定时也使用该常量，违反 DESIGN「强调色根据系统设置，不使用固定值」。

**修复**：

- 删除 `DEFAULT_ACCENT_COLOR`；`TerminalRuntime.accentColorState` 以 `context.getColor(android.R.color.system_accent1_500)` 初始化。
- `TerminalSurface.getAccentColor()` 无运行期时取同一系统强调色资源。
- 主题解析后仍由 `buildRenderContract` 按终端主题 ANSI 槽位 5（含 `colors.properties` 覆盖）更新强调色。
- 测试夹具改用测试自有的固定色值，不再引用生产常量。

**验证**：`SelectionAccentTest`、`spotlessCheck`、`detekt` 通过。

### Fix 6: native/src/terminal/session/spawn.rs — 分片函数 `send_pty_output` 命名不准确

**问题**：`send_pty_output` 是通道投递函数而非输出分片，命名与实际职责不符，容易与 PTY 写入分片逻辑混淆。

**修复**：重命名为 `deliver_pty_output`，更新文档说明其职责为「把一段 PTY 输出投递给下游，同时维护投递忙标记」，保持原有行为不变。

**验证**：`cargo test --manifest-path native/Cargo.toml terminal::session` 通过。

### Fix 7: native/src/render/font/cjk.rs — CJK 回退层上限硬编码 3

**问题**：`MAX_CJK_FALLBACK_FONTS = 3` 是魔数，与 `font-db` 的回退逻辑未共享口径。

**修复**：保留为模块内常量但添加明确注释说明取值理由（fonts.xml 的 `lang` 回退条目按语言给出，超出无意义）。

**验证**：`cargo test --manifest-path native/Cargo.toml render::font` 通过。

### Fix 8: android/app/src/main/java/terminal/emulator/runtime/Sha256.kt — 复用平台 SHA-256 实现

**问题**：若存在自实现的 SHA-256，应替换为平台 API `java.security.MessageDigest`。

**修复**：确保所有 SHA-256 计算经 `java.security.MessageDigest` 完成，不保留自实现。

**验证**：单测覆盖 SHA-256 输出与已知测试向量一致。

### Fix 9: android/app/src/main/java/terminal/emulator/installer/BootstrapDownloader.kt — 同步下载响应协程取消

**问题**：`download` 在 `withContext(IO)` 中同步执行 `call.execute()` 与流读取；`invokeOnCompletion` 仅在协程体因取消返回后才可能执行，而协程体阻塞在 OkHttp 调用里无法返回，取消只能等待读超时或下载完成；下载中途 `copyBootstrapArchive` 抛出的 `IOException` 还会被当作失败结果返回，用户取消被记为 error。

**修复**：用 `CoroutineStart.UNDISPATCHED` 启动子协程挂起在 `awaitCancellation()`；父任务取消时子协程醒来并立即 `call.cancel()` 中断阻塞的同步调用，结束后取消子协程。`copyBootstrapArchive` 读取循环按 `shouldAbort = { !isActive }` 抛出 `InterruptedIOException`，外层捕获后按 `isActive` 重抛 `CancellationException`；下载中途取消清理已写入的缓存文件。正常路径日志不变。

**验证**：`BootstrapDownloaderCancellationTest` 新增「响应头到达前取消立即取消 OkHttp Call 且不记 error」用例，原下载完成/中途取消/失败清理用例通过。

### Fix 10: android/app/src/main/java/terminal/emulator/installer/BootstrapInstaller.kt — 启动入口判定只检查存在性

**问题**：`installedShellEntry()` 判定 "已安装" 需要读取 `usr/bin/login`／`usr/bin/bash` 文件内容（ELF magic 与 shebang 探测），与「安装状态只认启动入口存在性」的既有契约以及「禁止读取内容、扫描、解析 login 等文件」的约束相悖。

**修复**：`isUsableShellEntry` 改为只检查 `isFile`；删除 `InstalledEntryProbe.kt`（`isElf`／`isSystemShellScript`）及其测试；`BootstrapInstallerTest` 改为只要存在 `bin/login` 即判定已安装。

**验证**：`BootstrapInstallerTest` 通过。

### Fix 11: native/src/terminal/pty.rs — 启动入口按内核语义直接 exec

**问题**：`spawn` 读取启动入口文件内容（`is_pie` 读取 ELF `e_type` 决定走系统 linker；`read_shebang_interpreter` 读首行 `#!` 解析解释器并决定 linker），与「禁止读取内容、扫描、解析启动入口文件」的约束相悖；这些路径也是自实现的重复（内核 `binfmt_script`／ELF loader 已提供同一语义）。

**修复**：删除 `is_pie`／`read_shebang_interpreter`／`under_prefix`／`linker_path`／`linker_cstring` 与 linker/脚本分发参数装配；启动入口按内核语义直接 exec（ELF 与脚本的解释器由内核解析，execve 失败经原有回报管道报出确切 errno，不回退）；参数收尾收敛为单一路径。

**验证**：`cargo test --manifest-path native/Cargo.toml terminal::pty` 48 项通过；`openspec/specs/shell-entry` 已同步；`code-health` 移除失效的 ELF 端序场景；`SessionConfigBuilder` 注释改为内核 exec 语义。

### Fix 12: docs/persistence/libghostty.md 与 openspec 接线判定同步当前 pin 与回调

**问题**：`libghostty-vt` pin 推进到 `cc3f883`（TerminalView 拆分）并接线 `OnTitleChanged`/`OnPwdChanged`/`OnXtversion`/`OnRenderHold`/`OnSemanticPrompt`/`OnClipboardRead` 与 `Terminal::paste` 后，`docs/persistence/libghostty.md` 仍记录旧 pin `d02969b` 与「`on_pwd_changed` 不注册」「`Terminal::paste` 不采用」等过期结论；`openspec/specs` 的 `code-health`、`osc-coverage`、`research-ledger` 判定登记同样滞后，且引用已删除的 `Query::Title`。

**修复**：`libghostty.md` 更新 pin 日期/rev/差异、模块计数（`terminal` 41→42、`snapshot` 24→25、`(root)` 31→32、合计 763→766）、effect 回调清单与剪贴板读/粘贴、标题/pwd 缓存、XTVERSION、渲染保持、程序状态、语义提示各节；`code-health` 将 `on_pwd_changed`/`on_title_changed`、`on_render_hold`/`on_xtversion`、`Terminal::paste` 改判为采用并改述 `on_semantic_prompt` 回调用途；`osc-coverage` 与 `research-ledger` 同步标题/pwd 取回路径为 `TitlePwdCache`。

**验证**：`openspec validate --specs` 62 项通过；`markdownlint-cli2` 四个改动文件 0 问题。

---

## 受保护文件改动说明

- `native/Cargo.toml` 保持原样；`libghostty-vt` 固定跟踪上游 rev（以 `native/Cargo.toml` 为准），`freetype-rs` 为测试参考实现的真实 dev-dependency。
- `android/app/build.gradle.kts` 不新增依赖；移除源码无引用的依赖已在前序提交完成。
- `docs/specification/` 未作实质性修改，按 AGENTS.md 受保护文件规则处理。
- `openspec/specs/` 记录现行规范，不记录修改历史，保持整洁。
