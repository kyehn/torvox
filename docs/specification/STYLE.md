# 风格

## Shell 脚本

所有 Shell 脚本均使用 Nushell（`.nu`），不使用 `bash` 或 `sh`。

- Shebang：`#!/usr/bin/env -S nix develop --command nu`。

### 确定性脚本规则

环境是确定性的：SDK 路径、工具可用性与系统状态在运行时已固定，脚本须与此保持一致。

- 禁止 `do --ignore-errors`：让非零退出码自然传播。仅当失败本身即为预期状态时（如未连接设备时执行 `adb`），才可使用 `try/catch`，禁止用于掩盖错误。
- 禁止 `err> /dev/null` 或 `e>| null`：标准错误输出为诊断信息。若某条命令的错误信息被视为噪声，则说明该命令本身有误。
- 禁止使用 `which X` 查找工具：全部工具由 `nix develop` 保证可用。CI 中路径固定的 SDK 根目录请直接硬编码。

### 禁止模式

- 禁止 `else { print }` 形式的回退分支 — 错误应自然传播。
- 禁止使用 `| ignore` 压制预期失败 — 须显式处理错误。
- 禁止 `print "=== step_name ==="` 形式的步骤标签 — 输出仅保留结果。
- 禁止无意义输出：如 `print "Done!"`、`print "Boot verified"` 等。
- 禁止冗余的 `which X | length` 检查，Shebang 已进入 `nix develop` 环境，无需重复探测。
- 禁止仅使用一次的中间变量别名（如 `let sdkmanager = ...`、`let adb = ...`）— 请直接使用路径。
- 禁止环境变量遮蔽：不要设置 `$env.AVD_DIR = $avd_home` — 请直接使用 `$env.ANDROID_AVD_HOME`。
- 对于必须存在的目录，禁止使用 `if ($dir | path exists)` 预检 — 让命令以清晰的错误直接失败。
- 对于应当存在的目录：须显式检查，若缺失则以非零状态退出。
- 禁止无助于提升清晰度的中间变量，如 `let start = ... let elapsed = ...`。
- 禁止使用 `$env.ANDROID_HOME/platform-tools/adb` 或硬编码路径调用二进制，`adb`、`emulator`、`sdkmanager`、`avdmanager` 命令可直接使用。

### 风格规则

- 使用 `is-not-empty` / `is-empty`，而非 `| length > 0` / `| length == 0`。

## GitHub Actions

- Action 版本使用默认分支（`@main` 或 `@master`），而非标签；唯一例外为 `reactivecircus/android-emulator-runner@v2`（其 `@main` 未包含已编译的 `node_modules`）。
- 禁止设置步骤 `name`。
- 将相邻的 `run` 步骤合并为多行块。
- `||` 仅用于显式错误处理，禁止用于吞没错误。

## 通用

- 尽可能内联中间变量。
- 不做一次性抽象：辅助类型、包装类型、映射类型或命名类型仅使用一次时，优先内联为直接逻辑；仅转调另一个函数的包装函数不新增。
- 尽量避免过度封装，尽量避免对外部接口进行非必要包装，不要为了减少少量代码创建自定义函数或其他降低可读性的做法。
- 变量与函数一律使用完整描述性名称：禁止单字母变量（如 `s`、`p`、`w`、`h`、`t`、`e`），禁止缩写（如 `config` 而非 `cfg`、`background` 而非 `bg`、`application` 而非 `app`）。
- 使用简体中文编写注释和文档，表述需要简明扼要。
- 尽可能少写注释。
- Torvox/torvox 仅为软件名称，除部分介绍文档、少量必要代码外一律不得出现，使用如 terminal 等通用词。
- 除了 `nativeBuildInputs` 检查代码，`nix/store` 不得出现在任何代码中。
- 不得定义任何 crate features。
- 不得保留死代码。
- 代码量不得超过 ghostty-android-terminal + termux，必须最小实现。
- 不实现未在 docs/specification/ 声明的功能/逻辑。
- 代码注释和文档保持极简，不保留意义不大的文本内容。
- 功能代码文件可以包括相关测试代码，但测试必须是联系紧密的。
- 根据功能、作用或目的将代码放置到对应文件，不得随意跨层或跨区域。
- 除了 `android/gradlew`、`android/gradlew.bat` 这类必要的自动生成文件，不使用许可证头。
- 不为本项目设置许可证，仓库不保存许可证文件，不检查依赖的许可证，接受使用任何许可证（包括无许可证、私有许可证等）的依赖。
- `detekt` 和 `clippy` 以及其他类似工具只允许抑制必要的风格规则，如参数数量、行数、嵌套层数、缺失文档（这些仅风格问题可全局设置规则），抑制的规则必须在最小范围，不重复设置默认规则。
- 参数数量、行数、嵌套层数、缺失注释、文件大小等仅风格相关问题允许少量无害的违反。
- 尽量不在代码、注释、提交消息或文档中使用 git 长/短 hash，lock 文件等必要的除外。
- 不在代码、注释、提交消息或文档中使用 Round-xxx/第x轮 等表述。

## 文档

- 命令、路径、按键名、协议名保持原样，不翻译。
- 各级标题尽量不使用序号。
- 表述代码位置不使用易变动的行数，而是使用函数名、变量名等稳定表述。
- 不要添加“第 x 轮审阅无问题”、“xxx 功能审阅未发现问题”等无意义表述，只记录有价值内容。

## Android

- 多语言支持只包括英文（美式）和简体中文（大陆），无其他语言支持（如不支持日文），Shell 及其他技术词汇不得翻译。
- 关闭 `MIN_SDK_VERSION_GREATER_THAN_TARGET_SDK`、`ExpiredTargetSdkVersion` 等检查。

## Git

- 每个提交消息保持简洁，仅一行，详情写入代码注释或文档而不是提交消息。
- 每个提交只暂存本任务相关文件，不夹带会话外修改，不提交构建产物。
- 保持和旧提交相同作者，不允许其他作者/提交者/协作者。
- 不得轻易还原会话外修改的文件（无论修改发生的原因是什么都不得轻易还原，如果不影响当前工作禁止修改），`git checkout --` `git restore` 未经允许不得使用。未经用户明确许可禁止撤销任何人类更改。
- 禁止 Claude、ChatGPT、Amp Code、Devin、Cursor、Aider 以及 Copilot 等工具或相关身份进行任何文件修改和 git 操作，以及其他相关的写入行为。
