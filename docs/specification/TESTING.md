# 测试

## 测试代码

- 只测试本项目功能，不测试依赖行为，不关注 libghostty 等依赖的小瑕疵。
- 不得存在不稳定的测试，测试必须可复现，无需手动辅助。
- 每个测试必须断言具体行为与结果，不得只断言非空、非零或“不崩溃”。
- 由外部标准定义的期望值使用外部文件，不得用被测实现自行生成期望值再反向断言。
- 不得根据环境跳过，不得隐藏错误。不得使用 `#[ignore = "requires GPU adapter"]` 等忽略标记；缺少 Mesa lavapipe 时 Vulkan 测试失败表明未正确使用环境进行测试，不得设置为跳过、忽略或仅警告。依赖 Rust 的 Kotlin 测试在缺少 Rust 产物时应失败，不得跳过或忽略。
- 新测试尽量进入 `cargo test` `testDebugUnitTest` `connectedDebugAndroidTest` 等现有体系，不随意添加新体系。
- 不保留无意义或低价值测试。被测试部分应当曾经发生过错误或该测试可以证明最终功能正确。
- 测试应该在保证正确性的同时尽量节省时间和资源。
- 只可使用 `FONTCONFIG_FILE`、`VK_LAYER_PATH` 等来自外部标准的环境变量，禁止使用任何自定义环境变量。
- 禁止过度测试，必须考虑测试成本。

## 运行测试

- 测试失败时检查问题，尽量避免重复测试，只在非常可疑时才怀疑稳定性。
- 测试失败无法解决并且找不到任何解决途径/探索路径/方法时停止并如实报告。
- 针对性测试，不要随意运行所有测试。
- 尽可能开启 warningsAsErrors 或类似选项。

## 环境

- 使用 Mesa lavapipe 提供 Vulkan 测试环境。
- 使用 `rapidocr` 进行 OCR 识别，使用对应的 cli 而不是 python 库。
- 使用 `npx aislop scan` 和 `npx jscpd` 检查代码。
- 使用 [code-review-skill](https://github.com/awesome-skills/code-review-skill) 审查代码。
- 测试使用 nix 提供的字体和系统字体。在模拟器测试使用系统提供的字体，如果需要 nix 提供的字体可以复制文件，但仅可通过库或者 `FONTCONFIG_FILE` 环境变量寻找字体位置。环境是确定性的，不允许根据环境跳过或隐藏问题，环境不一致视为错误。
- 性能测试必须有断言，并依据实测结果校准接近当前表现的预算，以发现之后的性能降低，不得放大到数量级。
- 使用本地环境进行测试，针对性测试，不浪费资源，不启动新的 GitHub Actions 任务。
- 复杂问题尽量先复现问题、确定原因，再设计修复和测试；合理并充分使用 Android 模拟器测试，不得要求真机测试。复杂或顽固问题不可在具有复现条件却不尝试复现问题的情况下处理，不得为了方便或快捷放弃正确性。
- 不得同时运行多个相同的测试。
- 不得轻易运行 `connectedDebugAndroidTest` 的完整测试。
- 只能运行一个 Android 模拟器，不得存在多个。冲突回避，不得争抢。

## 覆盖范围

严格按照描述实现下面的测试，不接受替代方案。

- 字体设置值与实际渲染尺寸的对照测试。
- 会话列表序号与终端标题读取。
- 简体中文显示宽度，简体中文字体应该被正确渲染，渲染速度应该正常，退格不卡顿。
- 超出屏幕的旧输出进入回滚区，旧行必须按顺序进入回滚，新行显示在底部。
- 输入回显与光标，写入的文本必须出现在对应行且光标跟随移动。
- 复制 `MapleMonoNormal-NF-CN-Regular.ttf` 到 `/data/data/com.termux/files/home/.termux/font.ttf` 后，字体被正确设置，检查字形。
- 启动后，`shell prompt` 正常显示，首行不被吞。
- 实际内容较少时输入法弹出时终端无动画、无闪烁、无变化。
- 实际内容较多时输入法弹出时终端内容上移且无闪烁、无卡顿、无撕裂，上移后终端与上移前终端的底部像素完全相同，输入法弹出时输入文本后正确显示，底部不被吞。
- 上滑/下滑时正确移动终端，无卡顿、无撕裂，输入回车后终端自动滚动到底部。
- 文本搜索的 `上一个`/`下一个` 按钮可触发终端滚动到对应位置。
- 不同字重（如 `SemiBoldItalic`）的文本可以被正常显示，颜色文本（如红色的 `error`）可以被正常显示，不会只显示背景。
- 输入法弹出/隐藏不卡顿，终端无闪烁。
- `fonts.xml` 可以被正确解析和应用。
- 安装 fastfetch，运行 `fastfetch --logo none --pipe -s "Title:Separator:OS:Host:Kernel:Uptime:Packages:Shell:Terminal:CPU:Memory:Swap:Disk:Locale"` 命令，预览截图保存到 assets 分支。
- `macrobenchmark` 需要在模拟器上运行并断言，要求在模拟器上流畅运行。
- 对中英文字体检查是否模糊、发虚，对比其他软件（如 FreeType 等），也检查斜体、粗体，以及自动生成的斜体、粗体。
- 安装 termux-packages 的 kitty，使用 `kitten icat` 和 `clear` 测试，检查图片是否被正确显示和清除。
- 已打开时添加多个 Failsafe 新建会话和未打开时添加多个 Failsafe 新建会话。
- 对 nix 变种测试 Nix-on-Droid bootstrap 的安装，只需测试安装流程，不需要重启会话，不测试安装之后 Shell 是否可用。
- 使用 <https://github.com/kovidgoyal/kitty/releases/latest> 提供的 kitten 测试 kitty Remote Control 相关功能
- 使用 <https://github.com/ThomasDickey/esctest2>，以 `esctest.py --expected-terminal=xterm --max-vt-level=4 --xterm-reverse-wrap=383 --timeout=1 --no-print-logs` 运行，通过数不得低于已登记地板，修复新例时同步抬高地板
- 使用 <https://github.com/jquast/ucs-detect> 对字体与宽度逻辑进行检查
- 对 Termux:API、Termux:Boot、Termux:Widget、Termux:Tasker、Termux:Styling、Termux:Float 进行兼容性测试
