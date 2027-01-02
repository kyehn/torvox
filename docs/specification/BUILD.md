# 构建

## 环境

- 使用 `nix develop && nix print-dev-env > result-dev.sh` 创建开发环境，使用 `source result-dev.sh` 进入开发环境，工具由 `flake.nix` 声明。
- 禁止使用 `apt` 等包管理器安装工具。
- 禁止使用 `which` 进行运行时路径探测。
- 环境是确定性的：Zig 版本以 `flake.nix` 中声明的为准，禁止进行 Zig 版本检查。
- 可以从外部下载且能自动处理的文件不得 vendor，也不得作为代码片段或文档段落引入。
- 如 `nix develop --command env TEST_ENV=1 cargo build` 等手动修改环境的行为仅可用于路径探索，不可用于构建结果，也不可作为验收证据。
- 绝对禁止复制字体及其他类似资源到项目目录，即使非 git 跟踪目录或构建目录亦不允许。

## 构建配置

- 使用 `cargo ndk` 进行 Android 构建，不使用 `cargo zigbuild`。
- 构建顺序：先构建 `.so`，再构建 APK。APK 构建阶段要求 `jniLibs/` 已填充。运行时如果 APK 缺少 `jniLibs/`，应用将无法正常工作；代码中不得设计降级或其他尝试兼容的行为。出现相关错误时不做处理，亦无须自定义代码在运行时检查 `jniLibs/`。
- `app_name` 为 `Torvox`。
- `compileOptions` 包括 `JavaVersion.VERSION_17`。
- `minSdkVersion` 为 31，`compileSdkVersion` 为 37，`targetSdkVersion` 为 28。
- 提供基于 `release` 构建的 `Nix` 变种：`applicationIdSuffix = ".nix"`，`app_name` 即应用名称为 `Nix`，使用 `/data/data/com.termux.nix` 目录，并对其禁用如 termux bootstrap 等不兼容功能。
  - Nix 前景图案：<https://github.com/nix-community/nix-on-droid-app/blob/master/app/src/main/res/drawable/ic_foreground_nix.xml>
  - Nix 自适应图标定义：<https://github.com/nix-community/nix-on-droid-app/blob/master/app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml>
  - 启动屏动画等需要根据图标处理。
  - 设置中 Bootstrap 提供 Nix-on-Droid 预设选项，根据架构选择 `https://nix-on-droid.unboiled.info/bootstrap-release-24.05/bootstrap-x86_64.zip` 或 `https://nix-on-droid.unboiled.info/bootstrap-release-24.05/bootstrap-aarch64.zip`。
- `versionCode` 为 `2000`，`versionName` 为 `0.1.0`。
- 声明 `sharedUserId="com.termux"`，nix 变体不声明。
- 使用相同签名构建和发布 Termux:API、Termux:Boot、Termux:Widget、Termux:Tasker、Termux:Styling、Termux:Float 等的 `release` 构建。
- Rust 版本最低为 1.100，`edition` 最低为 2024。
- 不得保留未使用依赖，所有依赖使用最新稳定版本。目前已使用不稳定版本（如 alpha、beta 等相关版本）且无更高稳定版本时，使用最新不稳定版本，不得降级依赖。尽力处理破坏性更新。
- 代码、Gradle 配置等不得出现 `cargo build`、`cargo test`、`./gradlew`、`git clone` 等未受管理的构建和外部源引入。
- 尽量避免添加自定义 gradlew tasks。
- 只支持 `arm64-v8a`、`x86_64` 架构；`x86_64` 用于构建、测试与模拟器测试。
- Cargo/Gradle 等配置必须保持简洁高效，Gradle 构建配置不进行 `jniLibs/` 检查（避免影响并发构建，测试任务等除外）。
- `release` 构建的日志等级为 `INFO`/`Info`，需尽可能覆盖 Android、Rust、Kotlin 等，避免输出调试信息并影响性能。
- `debug` 构建的日志等级为 `DEBUG`/`Debug`。
- `release` 构建必须尽可能确保性能，正确设置构建参数。
- 关闭 `android.enableJetifier`。
- 避免在 `release` 版本进行可能有负面作用的 `debug` 行为，正确编码处理，不使用不可靠的 `assumenosideeffects` 规则。
- 禁止依赖校验，禁止添加 verification-metadata.xml 这类文件。未经用户明确同意不得修改构建流程。

## ProGuard/R8

- 尽量保持优化，不做混淆，方便调试。
- 不添加 `-dontoptimize`。
- 添加 `-dontobfuscate`。
- 谨慎使用 `-assumenosideeffects`。

## 产物

- 构建产物不得提交到仓库。
- Baseline profile 的手写规则可以保存到主分支。采集生成的构建输入保存到 `assets` 分支。
