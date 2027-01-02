# Termux 插件兼容性研究（Termux:API / Boot / Widget / Tasker / Styling / Float）

## 来源与口径

- 主应用参照：`termux-app` 的 `github-releases/v0.119.0-beta.3`（`docs/specification/DESIGN.md` 指定的基准），其 `termux-shared` 的 `TermuxConstants.java`、`TermuxUtils.java`、`ExecutionCommand.java` 为插件契约的权威来源。
- 六个插件仓库（`termux/termux-api`、`termux/termux-boot`、`termux/termux-widget`、`termux/termux-tasker`、`termux/termux-styling`、`termux/termux-float`）的 `master` 分支源码与各自最新 GitHub Release。
- 本仓现状：`android/app/src/main/AndroidManifest.xml`、`android/app/build.gradle.kts`、`android/app/aosp-testkey.p12`、`docs/specification/`（BUILD/DESIGN/PROHIBITED/TESTING/CONFIG）、`openspec/specs/`。
- 实测：用 `apksigner verify --print-certs` 核对了 termux-api 官方 Release APK 的签名指纹；用 `keytool` 核对了 `testkey_untrusted.jks` 与本仓 `aosp-testkey.p12` 的指纹。

本文是研究记录与决策登记，不是行为规范；行为规范以 `docs/specification/` 与 `openspec/specs/` 为准。文中 `:行号` 指对应锚点下的源码行号。

## 结论速览

| 插件 | 包名 | 最新 Release | 与主应用的耦合 | 最低要求 | 可行性 |
| --- | --- | --- | --- | --- | --- |
| Termux:API | `com.termux.api` | v0.54.1 | 无（自包含，仅经共享 UID 收广播） | 共享 UID | 高 |
| Termux:Boot | `com.termux.boot` | v0.8.1 | 硬编码调 `com.termux.app.TermuxService` | 共享 UID + `TermuxService` | 中 |
| Termux:Widget | `com.termux.widget` | v0.15.0 | 硬编码调 `com.termux.app.TermuxService` | 共享 UID + `TermuxService` + prefix 可访问 | 中 |
| Termux:Tasker | `com.termux.tasker` | v0.9.0 | 硬编码调 `TermuxService` + `RUN_COMMAND` 权限 | 共享 UID + `TermuxService` + `RUN_COMMAND` 权限 + `allow-external-apps` | 中 |
| Termux:Styling | `com.termux.styling` | v0.32.1 | 经 `createPackageContext` 写文件 + 广播 `reload_style` | 共享 UID（写 `~/.termux`）；读文件本仓已实现 | 中（ live 重载受 CONFIG 约束，见下） |
| Termux:Float | `com.termux.window` | v0.17.0 | 无（自带 `TermuxSession`，仅读文件） | 共享 UID + prefix | 高 |

**核心判断**：兼容与否取决于**两条相互独立的轴**，缺一不可：

1. **签名 / `sharedUserId` 轴**：六个插件全部声明 `android:sharedUserId="com.termux"`。Android 要求同一 `sharedUserId` 组内所有 APK 用**同一证书**签名，否则安装报 `INSTALL_FAILED_SHARED_USER_INCOMPATIBLE`。本仓当前用 AOSP testkey，官方插件 Release 用 Termux 的 `testkey_untrusted.jks`，**两者不同**，故官方 Release 无法与本仓共享 UID。
2. **组件契约轴**：Boot/Widget/Tasker 用**硬编码的类名/Action** 调主应用（`com.termux.app.TermuxService`、`com.termux.service_execute` 等）。本仓组件命名空间是 `terminal.emulator.*`，**当前未暴露任何 Termux 命名组件**。即使签名一致，不调用契约也对不上。

因此「用官方 Release」与「重新编译」不是二选一的兴趣题，而是由签名轴决定的硬约束；组件契约轴则无论哪条路都要补。

## 签名与 sharedUserId 现状

### 两把钥匙（实测指纹）

| 用途 | 密钥库 | 主体 DN | 证书 SHA-256 |
| --- | --- | --- | --- |
| 本仓 debug/release/nix | `android/app/aosp-testkey.p12`（AOSP testkey，`scripts/download-aosp-testkey.nu` 从 AOSP `target/product/security/testkey.{x509.pem,pk8}` 生成） | `EMAILADDRESS=android@android.com, CN=Android, OU=Android, O=Android, L=Mountain View, ST=California, C=US` | `A4:0D:A8:0A:59:D1:70:CA:A9:50:CF:15:C1:8C:45:4D:47:A3:9B:26:98:9D:8B:64:0E:CD:74:5B:A7:1B:F5:DC` |
| Termux 官方 Release（app + 六插件） | 各仓库内 `testkey_untrusted.jks`（alias `alias`，口令公开） | `CN=APK Signer, OU=Earth, O=Earth` | `B6:DA:01:48:0E:EF:D5:FB:F2:CD:37:71:B8:D1:02:1E:C7:91:30:4B:DD:6C:4B:F4:1D:3F:AA:BA:D4:8E:E5:E1` |

实测 termux-api 官方 Release APK（`termux-api-app_v0.54.1+github.debug.apk`）签名指纹为 `b6da0148…`，且 manifest 声明 `android:sharedUserId="com.termux"`——即官方插件 Release 与官方 Termux 同证书、同 shared UID。

### 本仓现状与缺口

- `android/app/src/main/AndroidManifest.xml` **未声明** `android:sharedUserId`（`grep -c sharedUserId` 为 0）。`docs/specification/BUILD.md:26` 要求「声明 `sharedUserId="com.termux"`，nix 变体不声明」，属**未落地的规范条目**。
- 本仓 `applicationId = "com.termux"`（`android/app/build.gradle.kts:41`），与官方 Termux 同包名。这是 fork 的预期行为：同包名下本仓与官方 Termux 互斥（证书不同则无法共存升级），但插件共享 UID 的前提正是包名 `com.termux`。
- `sharedUserId` 自 API 29 起被 Android 标记为 deprecated，官方表述为「未来版本可能移除」；当前仍可用。本仓与六插件 `targetSdk` 均为 28，短期内不受影响。**长期风险**：Google 一旦移除 `sharedUserId`，整条共享 UID 路线失效，届时只能靠「同包名 + 各自独立 UID + 显式文件授权」重做，成本远高于现在。

## 组件契约（主应用需暴露什么）

插件以**硬编码字符串**寻址主应用，常量全部来自 `termux-shared` 的 `TermuxConstants.java`。本仓若要被插件找到，必须按下列精确值暴露组件（类名可任意，但 manifest 里的组件名/Action/权限名必须逐字一致）：

| 契约项 | 精确值 | 谁用 |
| --- | --- | --- |
| 服务组件名 | `com.termux.app.TermuxService` | Boot、Widget、Tasker |
| 执行 Action | `com.termux.service_execute` | Boot、Widget、Tasker |
| 停止 Action | `com.termux.service_stop` | （可选，完整契约） |
| WakeLock Action | `com.termux.service_wake_lock` / `com.termux.service_wake_unlock` | （可选） |
| 可执行文件 Uri scheme | `com.termux.file` | Boot、Widget、Tasker |
| 参数 extra | `com.termux.execute.arguments`（`String[]`） | Widget、Tasker |
| 工作目录 extra | `com.termux.execute.cwd` | Tasker |
| stdin extra | `com.termux.execute.stdin` | Tasker |
| Runner extra | `com.termux.execute.runner`，取值 `terminal-session` / `app-shell` | Widget、Tasker |
| 后台 extra（已 deprecated） | `com.termux.execute.background`（boolean） | Boot、Widget |
| 会话动作 extra | `com.termux.execute.session_action` | Tasker |
| shell 名 extra | `com.termux.execute.shell_name` | （完整契约） |
| RUN_COMMAND 权限 | `com.termux.permission.RUN_COMMAND`（termux-app 声明为 `protectionLevel="dangerous"`） | Tasker（其 FireReceiver 以此为 `android:permission`） |
| RUN_COMMAND Action | `com.termux.RUN_COMMAND` | RunCommandService（DESIGN 要求导出） |
| Styling 重载广播 | `com.termux.app.reload_style`，extra 同名，取值 `colors` / `font` | Styling |

插件侧调用样例（实测自源码）：

- Boot（`termux-boot` `BootJobService.java:33-40`）：`Intent("com.termux.service_execute", Uri scheme "com.termux.file")`，`setClassName("com.termux", "com.termux.app.TermuxService")`，`putExtra("com.termux.execute.background", true)`，`startForegroundService`。
- Widget（`termux-widget` `TermuxWidgetProvider.java:331-336`）：`Intent(TERMUX_SERVICE.ACTION_SERVICE_EXECUTE, Uri)`，`setClassName(TERMUX_PACKAGE_NAME, TERMUX_SERVICE_NAME)`，`putExtra(EXTRA_RUNNER, …)`、`putExtra(EXTRA_BACKGROUND, …)`。
- Tasker（`termux-tasker` `FireReceiver.java`）：同上 + `EXTRA_ARGUMENTS`/`EXTRA_WORKDIR`/`EXTRA_STDIN`/`EXTRA_SESSION_ACTION`/`EXTRA_RUNNER`。
- Styling（`termux-styling` `TermuxStyleActivity.kt:copyFile`）：`createPackageContext("com.termux", CONTEXT_IGNORE_SECURITY)` 取 `filesDir`，写 `home/.termux/colors.properties` 或 `home/.termux/font.ttf`，再 `sendBroadcast(Intent("com.termux.app.reload_style"))`。
- API（`termux-api-package` `termux-api.c:359-401`）：shell 内 `execv(PREFIX "/bin/am", …)`，目标 `com.termux.api/.TermuxApiReceiver`（该 receiver `exported="false"`，仅共享 UID 内可达）。

## 逐插件分析

### Termux:API（`com.termux.api`）

- **机制**：终端里的 `termux-api` 命令（`termux-packages` 的 `termux-api` 包，依赖 `termux-am`、`bash`）是一个 C helper，`execv` 调 `am broadcast com.termux.api/.TermuxApiReceiver --es socket_input … --es api_method …`（`termux-api.c:359-401`）。`TermuxApiReceiver` 在 manifest 中 `exported="false"`，**只有共享 UID 内的进程能送达**。API 应用自身处理各 `api_method`（位置、传感器、通知、TTS 等），回调经 abstract namespace socket 回传。
- **对主应用的依赖**：核心 API **不调用主应用任何组件**。主应用只是提供 Termux 环境（prefix）。
- **最低要求**：共享 UID（让 shell 内 `am` 能 reach 非导出 receiver）+ prefix 已安装。主应用**无需**暴露 `TermuxService`。
- **可行性**：高。是六个里耦合最低的。
- **注意**：`docs/specification/PROHIBITED.md:16` 明禁「termux-api」。见下文「规范冲突」。

### Termux:Boot（`com.termux.boot`）

- **机制**：`BootReceiver`（`exported="false"`，收 `BOOT_COMPLETED`）枚举 `/data/data/com.termux/files/home/.termux/boot/*`，按文件名排序，逐个 `ensureFileReadableAndExecutable` 后经 `JobScheduler` 排入 `BootJobService`（`BootReceiver.java:24-52`）。`BootJobService` 构造 `com.termux.service_execute` Intent 直指 `com.termux.app.TermuxService` 并 `startForegroundService`（`BootJobService.java:33-40`）。
- **对主应用的依赖**：**硬依赖** `com.termux.app.TermuxService` 处理 `com.termux.service_execute` + `com.termux.execute.background`。
- **最低要求**：共享 UID + 主应用暴露 `TermuxService`（含 `service_execute`）。脚本目录 `~/.termux/boot` 由用户管理。
- **可行性**：中。需补一个 `com.termux.app.TermuxService` 组件（类名可映射到本仓既有前台服务，但 manifest 组件名必须逐字为 `com.termux.app.TermuxService`）。
- **注意**：`PROHIBITED.md:27` 明禁「Termux:Boot」。见下文「规范冲突」。

### Termux:Widget（`com.termux.widget`）

- **机制**：桌面小部件与快捷方式（`~/.shortcuts`、`~/.shortcuts/tasks`，图标 `~/.shortcuts/icons`）触发 `TermuxLaunchShortcutActivity` → `TermuxWidgetProvider.handleTermuxShortcutExecutionIntent` → `sendExecutionIntentToTermuxService`：构造 `com.termux.service_execute` Intent 直指 `com.termux.app.TermuxService`，带 `EXTRA_RUNNER`（`tasks/` 下用 `app-shell`，其余 `terminal-session`）、`EXTRA_BACKGROUND`（`TermuxWidgetProvider.java:257-352`）。执行前 `TermuxUtils.isTermuxAppAccessible`（检查 `com.termux` 已安装、`getTermuxPackageContext` 可用、`TERMUX_PREFIX_DIR_PATH` 存在且权限合格，`TermuxUtils.java:198-220`）。
- **对主应用的依赖**：**硬依赖** `TermuxService` + `service_execute`；并要求 prefix 可访问。
- **最低要求**：共享 UID + `TermuxService` + prefix 可访问。
- **可行性**：中。

### Termux:Tasker（`com.termux.tasker`）

- **机制**：Locale/Tasker 触发 `FireReceiver`（`exported="true"`，`android:permission="com.termux.permission.RUN_COMMAND"`，独立进程 `:background`）。`FireReceiver` 校验可执行文件在 `~/.termux/tasker` 内或 `allow-external-apps=true`，再构造 `com.termux.service_execute` Intent 直指 `com.termux.app.TermuxService`，带 `EXTRA_ARGUMENTS`/`EXTRA_WORKDIR`/`EXTRA_STDIN`/`EXTRA_SESSION_ACTION`/`EXTRA_RUNNER` 等（`FireReceiver.java`）。
- **对主应用的依赖**：**硬依赖** `TermuxService` + `service_execute`；且 `com.termux.permission.RUN_COMMAND` 权限须由主应用声明（Tasker 的 receiver 以它门禁，termux-app 中该权限 `protectionLevel="dangerous"`）。另受 `~/.termux/termux.properties` 的 `allow-external-apps` 二次门禁（`TermuxConstants.java:888` 附近）。
- **最低要求**：共享 UID + `TermuxService` + 声明 `com.termux.permission.RUN_COMMAND` + 解析 `allow-external-apps`。
- **可行性**：中。是契约面最宽的一个。
- **注意**：`PROHIBITED.md:26` 明禁「Termux:Tasker」。见下文「规范冲突」。

### Termux:Styling（`com.termux.styling`）

- **机制**：`TermuxStyleActivity.copyFile` 用 `createPackageContext("com.termux", CONTEXT_IGNORE_SECURITY)` 取主应用 `filesDir`，在 `home/.termux/` 下以 `AtomicFile` 写 `colors.properties` 或 `font.ttf`，随后 `sendBroadcast(Intent("com.termux.app.reload_style"))`，extra 取值 `colors`/`font`（`TermuxStyleActivity.kt:copyFile`）。
- **对主应用的依赖**：依赖共享 UID（`createPackageContext` 跨包写 `filesDir` 需同 UID）；写完后广播请求主应用重载。
- **本仓现状**：`colors.properties` 解析已实现（`openspec/specs/termux-configuration`、`docs/specification/CONFIG.md`「`colors.properties`」节、`settings/ColorsProperties.kt`）；`font.ttf` 覆盖已实现（`Bridge.kt:629`、`FontUtils.kt:20`）。但 `CONFIG.md` 明确「只在应用启动时读取一次……从不重新加载配置文件」，故 `reload_style` 广播**本仓不监听**——Styling 写入的文件要到**下次启动**才生效。
- **最低要求**：共享 UID（写文件）；读文件本仓已具备。live 重载与 CONFIG「不重读」约束冲突，属设计取舍而非缺陷。
- **可行性**：中（文件落地即可用；live 重载需 maintainer 决定是否放宽 CONFIG）。

### Termux:Float（`com.termux.window`）

- **机制**：自包含的悬浮终端。`TermuxFloatService` 用 `termux-shared` 的 `TermuxSession` + `terminal-view` 库自建会话（`TermuxFloatService.java:218-244`），读 `TermuxConstants.TERMUX_COLOR_PROPERTIES_FILE` / `TERMUX_FONT_FILE`（`:157-158`）。**不调用主应用任何组件**。
- **对主应用的依赖**：仅共享 UID（访问 `/data/data/com.termux/files`）+ prefix 存在。
- **最低要求**：共享 UID + prefix。
- **可行性**：高。与 Termux:API 同属「自包含」一类。

## 签名方案：重新编译 vs 换签名

`sharedUserId` 组要求证书一致，故只有两条路让插件与本仓同 UID：

### 方案 A：用本仓密钥重新编译六插件（推荐）

- 做法：以本仓 `aosp-testkey.p12`（或专门的 release keystore）作为六插件的 `signingConfig`，从源码 `assembleRelease`，产物与本仓同证书。
- 优点：保持本仓既有身份（AOSP testkey，CI/模拟器/仪器化测试都围绕它）；与 `BUILD.md:27`「使用相同签名构建和发布 …… 的 `release` 构建」完全一致；插件版本可钉在本仓基准（`v0.119.0-beta.3`）相容的 tag。
- 缺点：需要维护六份外部仓库的构建（见下节工具链）；插件升级要跟着重编。

### 方案 B：本仓改用 Termux 的 `testkey_untrusted.jks`

- 做法：把 `android/app/build.gradle.kts` 的 `signingConfigs` 指向 Termux 的 `testkey_untrusted.jks`，即可直接安装官方插件 Release。
- 优点：零编译，官方 Release 即用。
- 缺点：
  - 改变本应用签名身份——已安装用户无法直接覆盖升级（同包名异证书），且与全仓围绕 AOSP testkey 的 CI/测试约定背离；
  - `testkey_untrusted.jks` 字面即「不可信」测试钥匙，用它做本仓 release 身份在语义上不妥；
  - F-Droid 版 Termux 又是另一把钥匙，「官方 Release」本身就不止一种签名，方案 B 只能对齐 GitHub Release 一种；
  - 即便换了签名，**组件契约轴仍要补**（见下），换签名并未减少工作量。

**结论**：推荐方案 A。它与本仓既有约定和 `BUILD.md` 一致，且把「签名一致」与「组件契约」两件事解耦后，组件契约无论如何都得做，换签名省不掉。若 maintainer 更看重「零维护、直接吃官方 Release」，方案 B 可行但需接受签名身份变更与 F-Droid 不一致。

## 构建工具链：nu vs GHA yml vs py

**推荐：nushell 脚本为主，GHA workflow 为可选编排；不用 Python。** 理由：

- 本仓构建惯例就是 `scripts/*.nu` 在 `nix develop` 内运行（`build-apk.nu` 调 `./gradlew`、`download-aosp-testkey.nu` 调 `git clone` + `openssl`），GHA `build.yml` 只负责调用这些 nu 脚本并上传产物。插件构建沿用同一模式最自然：新增 `scripts/build-termux-addons.nu`，内部 `git clone --depth 1 --branch <pinned-tag>` 各插件、把 `signingConfig` 指到本仓 keystore、`./gradlew assembleRelease`，产物落到固定目录。
- **纯 GHA yml** 也可行（在 workflow 里直接写 clone+gradle 步骤），但会把构建逻辑塞进 yml，偏离「构建逻辑在 nu、yml 只编排」的现有分层，且本地不可复现。
- **Python** 与本仓构建栈无关（仓库无 py 构建工具链），引入只会增加维护面，不推荐。
- **合规提醒**：`BUILD.md:29` 禁止「代码、Gradle 配置等不得出现 `cargo build`、`./gradlew`、`git clone` 等未受管理的构建和外部源引入」。这里的关键是「**未受管理**」——`build-apk.nu`/`download-aosp-testkey.nu` 这类受管 nu 脚本里出现 `./gradlew`/`git clone` 是仓库既有且被接受的模式。插件构建应做成**独立、受管、版本钉死**的 nu 脚本（必要时配 GHA job 上传产物），而不是塞进主应用 Gradle 配置或 Kotlin 代码。主应用构建保持自包含、不引入插件构建。

## 下载路径

### 源码仓库（重新编译用，建议钉 tag）

- <https://github.com/termux/termux-api>（最新 v0.54.1）
- <https://github.com/termux/termux-boot>（最新 v0.8.1）
- <https://github.com/termux/termux-widget>（最新 v0.15.0）
- <https://github.com/termux/termux-tasker>（最新 v0.9.0）
- <https://github.com/termux/termux-styling>（最新 v0.32.1）
- <https://github.com/termux/termux-float>（最新 v0.17.0）

各仓库 `app/build.gradle` 用 `manifestPlaceholders.TERMUX_PACKAGE_NAME = "com.termux"` 注入包名，`gradle.properties` 钉 `compileSdkVersion`/`targetSdkVersion`/`minSdkVersion`；`signingConfigs.debug` 默认指向仓库内 `testkey_untrusted.jks`。重新编译时用本仓 keystore 覆盖该 `signingConfig` 即可。

### 官方 Release APK（方案 B 直接安装用）

GitHub Release 资产命名规律 `termux-<name>-app_v<version>+github.debug.apk`，附 `checksums-sha256.txt`：

- <https://github.com/termux/termux-api/releases/latest>
- <https://github.com/termux/termux-boot/releases/latest>
- <https://github.com/termux/termux-widget/releases/latest>
- <https://github.com/termux/termux-tasker/releases/latest>
- <https://github.com/termux/termux-styling/releases/latest>
- <https://github.com/termux/termux-float/releases/latest>

另：F-Droid 亦分发六插件（<https://f-droid.org/packages/> 下 `com.termux.api` 等），但 F-Droid 用 F-Droid 签名钥匙，与 GitHub Release、与本仓都不同 UID——**只能整套同源**（全 GitHub 或全 F-Droid），混装会 `INSTALL_FAILED_SHARED_USER_INCOMPATIBLE`。

## 如何测试

### 前置

1. 卸载设备上官方 Termux 与全部插件（同包名/同 shared UID 冲突）。
2. 安装本仓 `com.termux`（方案 A 下插件也用本仓密钥重编；方案 B 下插件用官方 Release）。
3. 安装 Bootstrap，使 `/data/data/com.termux/files/usr` 存在（Boot/Widget/Tasker/Float 的 `isTermuxAppAccessible` 与 prefix 检查需要）。
4. 模拟器或真机；本仓 CI 已有 `reactivecircus/android-emulator-runner` job（`.github/workflows/build.yml`），可挂载插件兼容性仪器化用例。

### 逐插件验证

- **Termux:API**：终端内 `pkg install termux-api` 后跑 `termux-battery-status`、`termux-toast hi` 等；验证广播能到达 `TermuxApiReceiver`（共享 UID 生效）。无需主应用组件。
- **Termux:Boot**：在 `~/.termux/boot/` 放一个写标记文件的脚本，重启设备，验证脚本被执行（即 `TermuxService` 收到 `service_execute`）。
- **Termux:Widget**：在 `~/.shortcuts/` 放脚本，桌面添加小部件/快捷方式，点击验证执行；`~/.shortcuts/tasks/` 下验证走 `app-shell`。
- **Termux:Tasker**：需 Tasker/Locale；配置一个指向 `~/.termux/tasker/` 脚本的 Task，触发验证 `TermuxService` 执行；另测 `allow-external-apps=false` 时根外脚本被拒。
- **Termux:Styling**：选一个字体/配色，验证 `~/.termux/font.ttf`、`~/.termux/colors.properties` 被写入；本仓因 CONFIG「不重读」约束，**重启应用后**验证生效（live 重载不做，属设计取舍）。
- **Termux:Float**：打开悬浮窗，验证终端可用、颜色/字体随 Styling 变化（Float 自己读文件）。

### 仪器化/CI

- 用本仓既有 `UiAutomatorTest`/Compose 规则对「打开抽屉→搜索」等路径回归的同时，可加一条挂载插件的兼容性用例：安装重编插件 → 触发对应 Intent/广播 → 断言主应用组件被调用。
- 共享 UID 生效的判据：插件能读写 `/data/data/com.termux/files`（如 Styling 写文件成功、Float 起会话成功）。签名不匹配时安装即失败，是最早的信号。

## 规范冲突与待决策项

**这是本文最重要的登记项。** 规范集内部对插件体系存在直接矛盾，需 maintainer 裁决，本文不擅自改动：

- `docs/specification/PROHIBITED.md`「终端」节明禁：**termux-api**（:16）、**termux-exec**、**termux-am**、**Termux:Tasker**（:26）、**Termux:Boot**（:27）。
- 但 `docs/specification/DESIGN.md:280` 要求「保证与 Termux:API、Termux:Boot、Termux:Widget、Termux:Tasker、Termux:Styling、Termux:Float 的兼容性（大部分主要功能）」；`BUILD.md:27` 要求「使用相同签名构建和发布……的 `release` 构建」；`TESTING.md:64` 要求「对……进行兼容性测试」。
- `openspec/specs/research-ledger/spec.md` 历史判定为「插件体系不适用：PROHIBITED 明禁 Termux:API、termux-exec、Termux:Tasker、Termux:Boot，其余插件属 DESIGN 未声明不立项」。

**两种读法**（需 maintainer 定夺）：

1. **PROHIBITED 指「不要把这些插件的功能重新实现进本应用」**（如不要内置 termux-api CLI、不要把 Tasker/Boot 的 receiver 逻辑搬进本仓），而 DESIGN/BUILD/TESTING 指「与独立插件 APK 互操作，暴露标准契约即可」。按此读法，本仓应暴露 `TermuxService`/`RUN_COMMAND`/`reload_style` 等契约、用相同签名重编插件，但不复刻插件内部逻辑。矛盾点仅在 Termux:Tasker/Termux:Boot 同时出现在两个清单——若严格按字面，「兼容 Tasker/Boot」与「禁 Tasker/Boot」无法同时成立。
2. **PROHIBITED 优先**：则 Termux:API/Tasker/Boot 根本不应兼容，DESIGN:280 的清单应相应收窄，本文的兼容工作只对 Widget/Styling/Float 有意义。

在裁决前，本文的技术结论（两轴、契约、签名、工具链、测试）对任一读法都成立，只是「做不做」取决于裁决。

**另一待决策项**：`sharedUserId` 的 deprecated/未来移除风险（见上文）。若 maintainer 判断长期价值不足，可考虑只实现不依赖 shared UID 的部分（如 Styling 经 SAF/文件授权），但会损失 Boot/Widget/Tasker/Float 的共享 UID 便利。

## 参考

- termux-app `TermuxConstants.java`（`github-releases/v0.119.0-beta.3`）：`TERMUX_SERVICE_NAME`、`ACTION_SERVICE_EXECUTE`、`EXTRA_*`、`PERMISSION_RUN_COMMAND`、各脚本目录常量。
- termux-app `TermuxUtils.java:198-220`：`isTermuxAppAccessible`。
- termux-boot `BootReceiver.java`、`BootJobService.java`。
- termux-widget `TermuxWidgetProvider.java:238-352`、`ShortcutUtils.java`。
- termux-tasker `FireReceiver.java`。
- termux-styling `TermuxStyleActivity.kt:copyFile`。
- termux-float `TermuxFloatService.java:218-244`。
- termux-api-package `termux-api.c:359-401`（`am broadcast` 调用）。
- 本仓 `docs/specification/{BUILD,DESIGN,PROHIBITED,TESTING,CONFIG}.md`、`openspec/specs/{termux-configuration,research-ledger}/spec.md`。
