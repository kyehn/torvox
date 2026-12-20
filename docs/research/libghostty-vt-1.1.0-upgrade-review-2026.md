# libghostty-vt 1.1.0 升级研究（2026-12-18）

## 研究范围与依据

- 审查对象：提交「chore(deps): 更新依赖锁并升级 libghostty-vt 1.1.0」对 `native/Cargo.toml` 的两处改动——`libghostty-vt` 的 git rev 升到 Ghostty VT 1.1.0 对应的上游提交（具体 rev 以 `native/Cargo.toml` 的依赖钉为准），并显式启用 `vendored` feature；同提交另带 Gradle 依赖与 `flake.lock` 更新。
- 一手依据：上游 `Uzaaft/libghostty-rs` 两个 rev 的 `crates/libghostty-vt/`、`crates/libghostty-vt-sys/`（含 `build.rs`、`src/bindings.rs`、`src/layouts.rs`）全量源码，逐文件比对。
- 仓库依据：`docs/specification/` 全部 7 份规范、`openspec/specs/code-health/spec.md`、`openspec/specs/osc-coverage/spec.md`、`native/Cargo.toml`、`native/build.rs` 与本仓全部 `libghostty-vt` 调用点。
- 方法：源码 diff、构建脚本路径分析、构建与测试实测、构建期产物哈希核验。
- 范围限制：本报告只评估该依赖变更本身。`docs/specification/DESIGN.md` 新声明能力（OSC 133、OSC 9;4 进度、kitty Remote Control 等）的范围裁定与实现计划另见 `specification-update-review-2026.md`，本报告只负责指出上游能力面与本仓消费面的差距。

## 一、变更清单

| 面 | 旧 rev（Ghostty VT 1.0.2） | 新 rev（Ghostty VT 1.1.0） |
| --- | --- | --- |
| Ghostty VT 版本 | 1.0.2 | 1.1.0 |
| 上游提交 | `vt-sys: update to vt-1.1.0`（新 rev 即 `origin/master` HEAD） | 同左 |
| `libghostty-vt-sys` 默认 feature | `default = ["vendored"]` | `default = []` |
| `vendored` 语义 | 从 `ghostty-org/ghostty` 整仓 `git clone` 后 checkout 上游固定提交 | 下载 Ghostty 官方源码发布包 `libghostty-vt-1.1.0.tar.gz`，校验 SHA-256 后用 Zig 构建 |
| FFI 绑定 | VT 1.0.2 | VT 1.1.0；新增 `TerminalData::MOUSE_SHIFT_CAPTURE`(43)、`TerminalData::MODIFY_OTHER_KEYS_STATE_2`(44)、`KeyEventWin32` 结构体、`ghostty_key_event_set_win32`／`ghostty_key_event_get_win32`、`KeyEncoderOption::WIN32_INPUT`(9) |
| 布局断言 | 无 `KeyEventWin32` | `layouts.rs` 增加 `KeyEventWin32` 的 size=8／align=2 断言 |

## 二、构建路径的变化（本变更的关键面）

### 2.1 `vendored` 必须显式启用

上游把 `libghostty-vt-sys` 的默认 feature 从 `["vendored"]` 改为空。默认路径改走 `pkg-config`（或 `GHOSTTY_DIR`／`GHOSTTY_LIB_DIR`＋`GHOSTTY_INCLUDE_DIR`）查找**已安装**的 `libghostty-vt`；找不到即在构建脚本内 `panic`：

> could not find an installed libghostty-vt: … Install the library and pkg-config, set GHOSTTY_DIR …, or enable vendored to build from source with Zig

Android 构建机上不存在预装的 Ghostty 系统库，因此本仓必须显式写出 `features = ["vendored"]`，否则构建在 `build.rs` 阶段直接失败。这不是可选优化，而是新 rev 下的必要条件。

### 2.2 `vendored` 内部路径由「整仓 clone」改为「发布包 + 哈希校验」

| 维度 | 旧路径 | 新路径 |
| --- | --- | --- |
| 取得源码 | `git clone https://github.com/ghostty-org/ghostty.git` + `git checkout <commit>` | `GET https://release.files.ghostty.org/libghostty-vt/1.1.0/libghostty-vt-1.1.0.tar.gz` |
| 完整性 | 依赖 git 传输与提交哈希 | 构建脚本固定 SHA-256 `e6bc7f1299b57c74c61fbf8d8a05cc102974d0a848731dae568bb7a362eee570`，不匹配即删除文件并 panic |
| 产物形态 | 整个 Ghostty 仓库工作树 | 4,648,103 字节的源码发布包（含 `LIB_VERSION` 与打包后的库源码） |
| 缓存 | 无显式 stamp | 解包目录写入 `.complete` stamp（内容为该 SHA-256），命中即跳过下载与解包 |
| 失败语义 | clone/checkout 失败即 panic | 下载或解包失败不写 stamp；网络失败不会静默切换到别的库或源码 |

新路径在体积、确定性与失败可诊断性上都优于旧路径。实测构建缓存中的发布包哈希与固定值逐字节一致。

### 2.3 风险面与处置

- **构建期强制网络访问**：`vendored` 路径在冷构建时需要访问 `release.files.ghostty.org`。命中 Cargo `OUT_DIR` 缓存后不再需要网络。实测该 URL 当前返回 `HTTP/2 200`、`content-length: 4648103`。若上游发布包被撤下且本地无缓存，冷构建会失败——构建脚本对此不做静默降级（改用别的库或源码），与本仓「不隐藏错误」的取向一致。
- **`GHOSTTY_SOURCE_DIR` 覆盖**：设置该变量时直接使用本地 Ghostty 源码树（要求含 `build.zig`），跳过下载与哈希校验。这是上游提供的离线/本地构建口，本仓不设置该变量，验收路径始终走「下载 + 校验」。
- **CPU 档位**：`LIBGHOSTTY_VT_SYS_CPU` 默认 `baseline`。本仓目标架构含 `arm64-v8a`，必须保证在全部 arm64 设备上可运行，默认值正确；不可为性能改成 `native`。
- **优化档位**：`LIBGHOSTTY_VT_SYS_OPTIMIZE` 未设置时按 Cargo profile 推导——`dev`（`DEBUG=true`）→ `Debug`，`OPT_LEVEL` 为 `s`／`z` → `ReleaseSmall`，其余 → `ReleaseFast`。本仓 `native/Cargo.toml` 的 `release` profile 为 `opt-level = 3`，故 release 产物走 `ReleaseFast`。该耦合关系已在本仓 `native/Cargo.toml` 的 profile 注释中写明。
- **其他上游环境变量**：`GHOSTTY_DIR`、`GHOSTTY_LIB_DIR`、`GHOSTTY_INCLUDE_DIR`、`GHOSTTY_ZIG_SYSTEM_DIR`、`ZIG` 均为可选覆盖，本仓不设置。

### 2.4 锁文件影响

锁文件新增 30 个条目（290 → 320），全部来自 `vendored` 的构建期依赖链：`ureq`／`ureq-proto`／`rustls`／`aws-lc-rs`／`ring`／`webpki-roots`（下载与 TLS）、`sha2`／`digest`（哈希校验）、`tar`／`xattr`／`filetime`（解包）、`cmake`／`jobserver`／`aws-lc-sys`（`aws-lc-rs` 原生构建）及其传递依赖。`flate2` 与 `cc` 在本仓锁文件中原本已有（由其它依赖引入），本次只是被 `vendored` 复用，无新增条目。这些都是 `libghostty-vt-sys` 的 `build-dependencies`，不进入本仓产物的运行时依赖面。无条目被移除。

## 三、VT 语义面变化与本仓消费面

新 rev 的 safe API 新增了三类回调与两处查询面：

| 上游能力 | 上游位置 | 本仓现状 |
| --- | --- | --- |
| `OnProgressReport`（OSC 9;4 进度上报） | `crates/libghostty-vt/src/effect.rs` | 无消费者 |
| `OnSemanticPrompt`（OSC 133 shell 集成标记） | `crates/libghostty-vt/src/effect.rs` | 无消费者 |
| `OnPwdChanged`（OSC 7 工作目录） | `crates/libghostty-vt/src/effect.rs` | 无消费者 |
| `screen::semantic_prompt()` → `RowSemanticPrompt` | `crates/libghostty-vt/src/screen.rs` | 无消费者 |
| `selection::with_semantic_prompt_boundary(bool)` | `crates/libghostty-vt/src/selection.rs` | 无消费者 |

绑定层新增的 `MOUSE_SHIFT_CAPTURE`、`MODIFY_OTHER_KEYS_STATE_2`、`KeyEncoderOption::WIN32_INPUT` 与 `KeyEventWin32` 均为 Win32 平台输入面，本仓为 Android，不涉及。

**差距判定**：上游提供的 OSC 7／OSC 133／OSC 9;4 回调与语义查询面，正是 `docs/specification/DESIGN.md` 新声明的三项能力所需的数据源。本仓此前登记为「不采用」，理由是「Kotlin 侧零消费者；DESIGN 不做不必要功能」——该依据在 DESIGN 更新后已不成立。本仓不自行解析 OSC 7／9;4／133（`output_processor.rs` 的模块文档确立「不自建 OSC 解析器」），后续实现应直接取用上游回调与语义面。

上游回调取用与否的裁定见 `openspec/specs/code-health/spec.md` 的「上游 API 取用判定登记」；能力范围与实现计划见 `specification-update-review-2026.md` 的问题 4 与问题 6。

## 四、破坏性变更核对

- 本仓对 `libghostty-vt` 的调用面（`native/src/terminal/ghostty_terminal/`、`native/src/android/ffi/`、`native/src/render/`）在新 rev 下编译通过，`clippy --all-targets -- --deny warnings` 无告警，说明既有调用点未受签名变更影响。
- `libghostty-vt-sys` 的 `build.rs` 为整文件重写（含 iOS xcframework 路径、`link_install` 校验、`pkg-config` 兜底），本仓只走 Android 下的 `vendored` 分支，不触及 iOS 与系统库分支。
- `native/build.rs` 未因该 rev 变更而需要调整；`native/Cargo.toml` 的 `vendored` feature 是唯一必要改动。

## 五、实测验证

| 项 | 命令 | 结果 |
| --- | --- | --- |
| 主机编译 | `cargo build --package native` | 通过（含 `libghostty-vt-sys`、`libghostty-vt` 由新 rev 重新编译） |
| 格式 | `cargo fmt --all -- --check` | 通过 |
| 静态检查 | `cargo clippy --all-targets -- --deny warnings` | 通过 |
| 依赖卫生 | `cargo machete --with-metadata` | 无未使用依赖 |
| Rust 测试 | `cargo test` | 1061 条通过（单元 1053 ＋ `alloc_budget` 1 ＋ `concurrency` 2 ＋ `instance_alloc_budget` 1 ＋ `zig_build_wrapper` 4），0 失败 |
| Android 交叉编译 | `cargo ndk -t arm64-v8a -t x86_64 --platform 31 build --package native --profile release` | 两架构均通过 |
| 发布包哈希 | `sha256sum` 构建缓存中的 `libghostty-vt-1.1.0.tar.gz` | `e6bc7f1299b57c74c61fbf8d8a05cc102974d0a848731dae568bb7a362eee570`，与构建脚本固定值一致 |
| 发布包可达性 | 对上游 URL 发起 HEAD 请求 | `HTTP/2 200`，`content-length: 4648103` |

## 六、结论与待办

1. 该依赖变更成立且必要：新 rev 的默认 feature 已不含 `vendored`，不显式启用则 Android 构建必然失败；显式启用后构建路径由「整仓 clone」变为「发布包 + SHA-256 校验」，在体积、确定性与失败可诊断性上均优于旧路径。
2. 本仓的既有调用面无破坏性变更，构建、静态检查、测试与两架构交叉编译全绿。
3. 新 rev 暴露的 OSC 7／OSC 133／OSC 9;4 上游能力面是 DESIGN 新声明能力的数据源，本仓尚未消费；取用裁定与实现计划不在本报告范围内，阻塞在 `specification-update-review-2026.md` 的问题 1、4、6。
4. 唯一需要持续关注的环境面：冷构建需要访问上游发布服务。该路径无静默降级，属上游构建脚本的既定取舍；本仓不额外引入缓存代理或镜像。

## 后续 rev 跟进（2026-12-20）

依赖随后跟到上游 master 的更新 rev（具体 rev 以 `native/Cargo.toml` 依赖钉为准），含大规模 value API 重构（`crates/libghostty-vt/src/value.rs` 等）。对本仓的影响只有两处 setter 改名：`set_kitty_image_from_file_allowed` → `allow_kitty_image_from_file`、`set_kitty_image_from_shared_mem_allowed` → `allow_kitty_image_from_shared_mem`（`internal/run.rs` 与 `internal/input_filter/tests.rs`）。适配后 `scripts/check.nu` 全绿：Rust 1074 条单测加集成测试与 doctest、benchmark、release 构建、semgrep、markdownlint、openspec strict 校验、Kotlin 单测与全部构建变体，行为面无回归。
