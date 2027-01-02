# 设计

- 文中“有 `a`、`b`、`c` 项”的描述指有且只有，不得增加未声明行为。
- 未声明的实现细节可参考 [termux-app](https://github.com/termux/termux-app/tree/github-releases/v0.119.0-beta.3)、[ghostty-android-terminal](https://github.com/sylirre/ghostty-android-terminal) 和 [termlib](https://github.com/connectbot/termlib)，并遵循最佳实践。
- 文档中如 `/data/data/com.termux/` 等路径仅用于清楚表达，代码中不得硬编码，使用如 `context.cacheDir`、`context.filesDir`。

---

## 依赖

- 依赖、工具尽量使用最新版本，尽量不固定小版本，版本声明尽量不写精确版本（尽量不用 `=x.y.z`）。
- 多使用库，尽量使用外部依赖，尽量保持代码精简，尽量避免自定义实现，绝不重复造轮子。如读取 `toml` 等格式文件必须使用库，不得自行实现。
- 图标（非软件桌面图标）使用系统提供或图标包，不做 `vendor`，不从外部单独下载。

## 习惯

- 只允许设置下面出现的环境变量，尽量不要读取环境变量。
- 尽量选择简洁、可靠、优雅、先进、激进、不妥协的设计方案，追求质量而不是编写代码的速度，充分调研和测试，不盲信静态检查，不尝试绕过或跳过必要的复杂步骤。
- 异常处理代码尽量简洁，不随意回退。通常：极端情况/错误 → 输出错误日志并崩溃退出；设置数据错误 → 清除设置数据。
- 不做不必要功能。
- 高性能、低功耗，低内存友好，低资源占用，平衡性能和功耗，不要为了微小的性能提升浪费设备资源。
- 不做过多冗余，减少兜底，不做未要求的 `Fallback` 机制，尽早抛出错误，不要掩盖错误，避免浪费资源。
- 解决问题前必须通过调试确定原因，修复后需要验证，不做猜测。
- 不设计应用内权限管理或授权流程，不引入额外隐私策略 UI。
- 尽量响应式设计和事件触发，减少固定时间轮询和无效空转。
- 基本不考虑安全性和隐私，不考虑被攻击和恶意软件，效率优先。
- 日志无需过滤“密钥”等内容，只输出有必要的日志记录，尽力减少开销。
- 不得考虑不同版本的兼容性，不考虑历史版本，只有当前版本，没有迁移机制，不合法的设置数据被清除。
- 面向专业用户，尽量减少“防误操作”机制，避免过度防御，尽量不考虑极端场景。
- 配置或字体等文件读取后无需监听文件变化。
- 桌面图标、通知图标、启动画面保持和 termux-app 的基本一致，并适配自适应图标。
  - Termux 前景图案：<https://github.com/termux/termux-app/blob/master/app/src/main/res/drawable/ic_foreground.xml>
  - Termux 自适应图标定义：<https://github.com/termux/termux-app/blob/master/app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml>
  - Termux 通知图标：<https://github.com/termux/termux-app/blob/master/app/src/main/res/drawable/ic_service_notification.xml>
- 视觉设计保证美观和可读性，对比充足、层级分明、无冗余装饰，确保合理的信息密度，并遵循最新标准和潮流，不要使用过时的设计。
  - 对低分辨率屏幕进行优化，不要浪费空间。
  - 避免过度使用容器层背景和边框描线，合理使用容器对内容进行嵌套，避免无用的嵌套卡片。谨慎使用边框描线和分割线。
  - 合理使用容器或空白对内容进行分隔。
  - 布局确保合理，保证合理的信息密度，避免松散，避免过度稠密和层级不分。
  - 合理使用强调色表示选中状态，合理使用颜色，避免过度绚丽或单调。
  - 合理使用 Material 3 Expressive
  - 使用 <https://github.com/zhanghai/ComposePreference>，并尽量遵循相同的设计风格。
  - 合理设置标题字体的大小和描述文本的位置。
  - 避免内容重叠，避免错位，必须适配常见分辨率。
  - 强调色根据系统设置，不使用固定值。
  - 尽量避免组件紧靠容器边缘。
  - 圆角大小等风格根据系统设置和使用目的合理设置。

## 架构

### Rust

- Rust crate 结构：

  ```text
  root/
  ├── native/
  │   ├── Cargo.toml
  │   └── src/
  │       ├── *.rs
  │       ├── android/  ← JNI 导出（ffi.rs）
  │       ├── render/
  │       └── terminal/
  ```

- 不重复实现 Ghostty 已有功能。

- 渲染在 Rust 侧通过 `wgpu` 完成；Kotlin 通过直接 JNI 调用渲染与查询接口，只接收轻量事件与查询结果，不持有逐帧网格快照。

- 终端状态、PTY、VT 线程与 GPU 绘制归属 Rust；Kotlin 持有会话表（id、标题、界面状态）、设置与渲染线程调度。

- 每个会话的 PTY 读取线程把输出送入有界通道，Ghostty VT 线程解析并维护终端状态；Kotlin 为当前活动会话运行一个渲染线程，经 JNI 调用 Rust 将当前帧绘制。切换会话时停止旧渲染线程并启动新线程。

- 独立传输适配器将「会话」与「本地 PTY」解耦，字节源可替换。采用控制流与终端字节流分离的双通道设计、有界快照缓冲，以及处理请求退出与取退出码的生命周期设计。

- Android Activity 生命周期要求应用正确处理以下场景：
  - Activity 重建（屏幕旋转、配置变更）复用现有会话。
  - 进程被回收：系统可能终止应用进程，全部 Rust 状态与 PTY 进程随之消失。
  - 后台切回前台：后台时暂停渲染，切回前台恢复渲染。

- GPU Vulkan 渲染（无 CPU/OpenGL 回退）。

- `libghostty-vt` / `libghostty-vt-sys` 跟踪 git master rev，无本地补丁。

- 使用 `roxmltree`、`unicode-script` 等 crate。

### Kotlin

- 日志需要在 Android `logcat` 中可见以便调试，同时避免在渲染热路径上产生性能开销，避免大量内存占用和高频输出，日志不该影响功能，不阻塞运行。不将日志写入文件，不保存日志。使用 <https://github.com/saschpe/Log4K>。kotlinx.coroutines 可用于日志限流。

- <https://github.com/Manabu-GT/DebugOverlay-Android>、<https://github.com/square/leakcanary> 可被使用。

- `applicationId = "com.termux"`。

- Namespace 为 `terminal.emulator`。

- 使用 AOSP testkey（`android/app/aosp-testkey.p12`）签名，禁止 debug 签名，禁止使用其他签名。

## 设置

- 避免显示如“默认关闭”等无意义描述。设置单页纵向滚动，全部设置项同页呈现，不分页、无子页面、无分割线、无侧边栏、无回到底部/顶部、无自动滚动/跳转。开关与单选即改即保存，无二次确认，危险操作置于页尾。副文本尽量保持简短，标题应该明显，合理布局，避免无用留白，不要浪费空间，保证合理的信息密度。注意设置的生效时机，配置文件等不因更改而重新加载，需重启应用后生效，而字体、主题等应立即生效。可以参考 <https://developer.android.com/design/ui/mobile/guides/patterns/settings>
- **字体大小**：提供带每步刻度点的调节条，终端页面支持双指捏合缩放。默认字号按屏宽自适应，调节条的步长和范围必须合理并且是实际可设置数值，即渲染情况应该和设置 UI 一致。调节条与捏合缩放的精度和范围应当一致，精度为 1 sp。
- **字体选择**：显示当前设置的主字体（默认使用 `/system/etc/fonts.xml` 的 monospace 字体），支持从字体列表中选择字体。
  - 完整字体列表只在实际显示字体列表时获取，字体列表需要被缓存直到应用关闭。
  - 系统不存在 `fonts.xml` 或其内容无法解析，软件输出日志并崩溃退出，不做复杂处理。
  - 相关设置出现错误时（如默认字体设置错误）重置设置数据。
  - 从不复制/移动文件。
  - `/data/data/com.termux/files/home/.termux/font.ttf` 或 `/data/data/com.termux/files/home/.config/termux/font.ttf`（也支持 `ttc`、`otf` 等格式）如果存在则设置为主字体。
  - 支持多字重字体、动态字体文件。
  - 如果目录 `/data/data/com.termux/files/home/.termux/fonts` 或 `/data/data/com.termux/files/home/.config/termux/fonts` 存在，则将其加入字体扫描路径，并在字体列表中显示其中的字体。
  - 只有一项主字体选择，不支持粗体/斜体单独设置，粗体/斜体跟随主字体。
  - 字体列表无重复项（“DroidSans”“Droid Sans”与“Droid Sans Regular”视为重复项），要求外部库 API 提供正确的字体列表。
  - 字体列表中不展示“系统默认”等含糊选项，不显示不存在的字体，不使用硬编码，字体列表不提供“从文件加载”选项。
- **实际字体信息框**：展示字体的实际使用情况，包括主字体、其他被使用字体（除主字体外当前被使用的字体的列表，包括符号字体和区域字体等）、字体实际大小与单元格信息等。应该被容器嵌套。
  - 区域字体情况应正确提示“非匹配区域”“主字体已覆盖”“未匹配到”等状态。
- **软件主题**：“日间”、“夜间”、“跟随系统”三种。
- **终端主题**：作用于终端页面与修饰键栏，默认 dracula_plus 主题，开启“日夜切换”开关后可以分别设置日/夜两种终端主题，并跟随“软件主题”在两者间切换。
  - 构建时从 <https://github.com/alacritty/alacritty-theme> 读取主题配置，仓库不硬编码颜色，`catppuccin_mocha` 等主题名称在代码中应该只出现一次，硬编码主题列表 dracula_plus catppuccin_latte catppuccin_mocha monokai gruvbox_light gruvbox_dark tomorrow tomorrow_night tokyo_night tokyo_night_light github_dark_high_contrast moonfly pastel_dark flexoki-light flexoki horizon_dark kanagawa_wave kanagawa_dragon miasma solarized_osaka_day solarized_osaka rose_pine_moon rose_pine_dawn rose_pine，不得转换名称，不使用 Dracula Plus 命名。
  - 默认主题在第一次使用时即被应用。
  - 主题效果支持预览，主题名称不在预览框内，而是在其下方，长主题名称可以被正常显示。
  - 主题列表横向滚动。激活与未激活的预览框尺寸一致，圆角矩形，颜色居中排列，设计合理的尺寸大小，避免大量空白区域，主题名称位于预览框下方，主题名称起始高度对齐，长名称允许多行显示，每个主题名称可用区域尺寸一致（适应最长名称），主题列表中每一项的尺寸相同，滚动主题列表不能导致其他控件位移。不需要显示单选框，对激活项包括预览框和主题名称整体附加强调色背景以表明选择状态，激活项的预览框和主题名称在容器中位置居中。
- **Shell 启动入口**：支持保存多个 Shell 启动入口，但只有一个能被激活。每个条目包括“名称”和“Shell 启动入口命令行”。
  - 默认列表为空。
  - “名称”不可重复。
  - “Shell 启动入口命令行”可以为空，保存时不检查文本，不检查路径是否存在，不检查参数是否合法，绝对禁止检查、扫描、分析启动入口文件。
  - “Shell 启动入口命令行”支持如 `/data/data/com.termux/files/usr/bin/sh`、`/system/bin/sh /data/data/com.termux/files/usr/bin/login.sh`、`/data/data/com.termux/files/usr/bin/bash -l` 等写法。
  - 启动入口必须使用绝对路径并指向可执行文件；无 Shebang 的脚本（如 `/data/data/com.termux/files/usr/bin/login.sh`）必须经 `/system/bin/sh` 显式指定解释器，具有 Shebang 的可执行文件可直接作为入口。
  - 启动目录为 `/data/data/com.termux/files/home`。
- **Bootstrap**：支持 URL 与本地文件安装。
  - 提供 Termux 预设选项，使用 <https://github.com/termux/termux-packages/releases/latest>。
  - 提供 Termux Pacman 选项，使用 <https://github.com/termux-pacman/termux-packages/releases/latest>。
  - 原子化替换 `/data/data/com.termux/files/usr/` 目录，下载/安装前目录 `/data/data/com.termux/files/usr-staging` 如果存在则拒绝执行，原 `usr` 重命名为 `usr.xxxxx`（随机后缀），安装完成后旧目录由用户手动删除，不自动删除。
  - 使用 `context.cacheDir` 保存临时文件，不自动清除
  - 不限制安装包大小。
  - 不进行任何 SHA-256 校验或其他类似检查，所有文件中亦不得保存此类数据，不考虑传输安全。
  - 尽量避免非必要的文件复制，不得考虑“安装时文件变动”等用户不会做的事。
  - 不记录 Bootstrap 状态，不得生成安装标记，亦不创建这类文件。
  - 不得特殊化设置权限，按照 Termux 同款流程设置，不额外设置。
  - 禁止对其他 bootstrap 特殊处理，不做无意义检查/校验，出现问题正常报错。
  - `postinstall` 等不得运行，不得运行 `termux-bootstrap-second-stage.sh`，不得设计替代或类似流程。一旦运行此类命令如果切换失败选择回滚具有风险。`termux-bootstrap-second-stage.sh` 的运行或失败交给用户处理。
  - 正确处理 SYMLINKS.txt 文件，参考 <https://github.com/termux/termux-docker/blob/7033c7639eb86107a4fdf8b72bd6388c07b1284a/generate.sh#L357> 和 <https://github.com/nix-community/nix-on-droid/blob/3264519d7df25f82e716e83607acf5e61f89b1ea/pkgs/bootstrap.nix#L30>。
  - 正确处理 EXECUTABLES.txt 文件，参考 <https://github.com/nix-community/nix-on-droid/blob/3264519d7df25f82e716e83607acf5e61f89b1ea/pkgs/bootstrap.nix#L28>。
- **OSC 133**：开关，默认关闭；仅开启时监听 OSC 133。
  - 长按文本时，如果位于可识别区域，提供“扩选”按钮以覆盖“用户输入”或“命令输出”。
  - **上一条/下一条/回到底部 按钮**：三个单独开关，默认全部关闭。有标记且有上滑动作时，在右下角（修饰键栏上面）显示跳转按钮，横向排列。“回到底部”按钮不要求开启 OSC 133，可独立开启。
- **kitty Remote control**：开关，默认关闭。
- **编辑 termux.properties**：点击调用外部文本编辑器通过 DocumentsProvider 修改文件，文件不存在时创建空文件。
- **编辑 colors.properties**。
- **日志等级**：允许调整日志等级和关闭日志，`INFO` 和 `DEBUG` 等无需语言翻译和转换，显示原始信息。
- **清除应用数据按钮**：清除设置数据、缓存数据等，不得影响 `/data/data/com.termux/files` 目录。

## 终端

### 终端页面

- 脏跟踪，跳过干净快照，跳过逐行复制，减少突发输出期间的工作量。
- 减少固定时间轮询机制，使用事件触发或更优机制。
- 根据系统提供的刷新率/分辨率工作，不假设固定数值，不能假设屏幕刷新率都是 60Hz。
- 对于 `nix --help` 这类输出分页显示的命令，修饰键栏的向右按键（`->`）、向左按键（`<-`）以及向上和向下按键应该正确发送信号。
- 部分接口支持批量查询以保证性能。
- 只渲染当前使用的会话，后台会话/切换应用/进入设置时暂停渲染。
- 输入光标方块样式（高度、宽度、颜色等均参考 Termux），回车后及时扩展显示下一行和输入光标而不是等命令输出完毕，参考 Termux 实现。
- 用户不在底部时，新输出不改变滚动位置，键盘输入或粘贴时滚动到底部并恢复跟随，手动回到底部后恢复输出跟随。
- 切换应用返回或从应用设置返回终端应该正常渲染且无进入卡顿、黑屏、闪烁、跳跃。输入弹出/隐藏时无卡顿、闪烁、跳跃、压扁、拉伸、溢出。
- 只加载实际需要的字体（如 `DroidSansMono` `NotoColorEmoji` `Noto Sans CJK SC`），加载字体族如 `Noto Sans CJK SC` 而不是仅 `Noto Sans CJK SC Regular`，不加载未使用字体。支持非等宽字体作为主字体。
- 不重复加载字体。
- 支持 CJK 字体，比如退格一次一个汉字而不是两次一个汉字。CJK 字体渲染速度应该和英文字体基本一致，退格 CJK 字符的速度应该和英文基本一致，不卡顿。
- **文本选择**：应该和 Termux 设计一致，终端支持长按文本选择，被长按文本单元格反色，文本左右侧出现可拖动控制柄（可灵活拖动，流畅不卡顿，拖动时菜单隐藏），文本附近显示选项菜单：
  - 长按有内容区域：复制、分享、全选；无可复制文本时不显示复制/分享；选区起点为 OSC 8 超链接时增加打开链接。
  - 复制内容超过 CLIPBOARD_TEXT_MAX_LENGTH 时仅取后段，如果是“分享”行为时则保存到文本文件（使用 `context.cacheDir` 目录保存）。
  - 长按无内容区域：仅反色该单元格；剪贴板有文本时显示粘贴，无文本时不显示菜单。
  - 控制柄/菜单等样式遵循 Termux 设计和系统样式。
  - 选区随滚动跟随，支持宽字符吸附、交叉交换归属、拖动时隐藏菜单、下缘拖动逐行滚动。
  - 上下滑动终端时保持选区状态。
  - 选区行间无空隙。
  - 全选时尾部空行不入选。
  - 不得支持双击、三击、多击选择。
  - 全选后复制功能必须能够正常工作，全选只涉及有内容区域。
  - 弹出菜单尽量不遮挡被选择文本（全选时可能无法满足），保持合理位置，包括变更选择范围后，按钮一次点击即生效无需重复点击，菜单必须出现在终端页面内，不得溢出到修饰键栏，更不得溢出到屏幕外，亦不得隐藏，参考 Termux 实现。
  - 链接识别仅查询 `libghostty-vt` 的 OSC 8 超链接，不扫描纯文本裸 URL，不检查链接的实际可用性，点击后交系统 API 跳转。
  - 控制柄必须位于选区两端。
  - 一侧选区移动不会干扰另一侧。
  - 拖动、滚动应该有合适的阻尼，要求流畅、跟手、受控制。
- 支持全功能输入法，不限制输入法特性。
- 支持单码位整形与复杂文种叠加、kitty 图像协议等特性（参考 ghostty-android-terminal 实现），不做跨单元连字。
- 支持触摸操作。
- 支持按像素流畅滚动，参考 ghostty-android-terminal 实现。
- 输入法弹出时终端（包括使用备用屏情况，如 helix 等 tui 应用）正确匹配窗口大小不溢出，无字体拉伸/压扁情况。
- 拖入文件或剪贴板图片（图片保存到 `context.cacheDir` 目录）时转换为输入路径。
- 支持 OSC 52 和 OSC 5522，需要注意剪贴板的读取和写入可能在部分 ROM 上被限制。

### Shell

- 不检查 Bootstrap 状态，不探测外部应用，设置下面的环境变量：
  - `HOME` 为 `/data/data/com.termux/files/home`。
  - `PREFIX` 为 `/data/data/com.termux/files/usr`。
  - `TMPDIR` 为 `/data/data/com.termux/files/usr/tmp`。
  - `LANG` 为 `en_US.UTF-8`。
  - `COLORTERM` 为 `truecolor`。
  - `TERM` 为 `xterm-256color`。
  - `TERMUX_VERSION` 为 `0.119.0-beta.3`。
  - `PATH` 由 `/data/data/com.termux/files/usr/bin` 与原 `PATH` 组成，前者置于前面；仅在该目录存在时附加。Failsafe 时保留原 `PATH`，不附加该目录。
- 不得设置 `LD_LIBRARY_PATH`、`PWD`、`LD_PRELOAD`、`ENV` 等环境变量。
- 不得设置 `.mkshrc`，不得注入 `PROMPT_COMMAND`。
- 仅宿主存在时透传环境变量，不硬编码：`ANDROID_ASSETS`、`ANDROID_DATA`、`ANDROID_ROOT`、`ANDROID_STORAGE`、`EXTERNAL_STORAGE`、`ASEC_MOUNTPOINT`、`LOOP_MOUNTPOINT`、`ANDROID_RUNTIME_ROOT`、`ANDROID_ART_ROOT`、`ANDROID_I18N_ROOT`、`ANDROID_TZDATA_ROOT`、`BOOTCLASSPATH`、`DEX2OATBOOTCLASSPATH`、`SYSTEMSERVERCLASSPATH`。
- 设置中 Shell 启动入口为空时依次寻找 `/data/data/com.termux/files/usr/bin/{login, bash, zsh, fish, sh}`（仅为这些情况设置 argv[0] = "-login"）以及 `/system/bin/sh`，文件存在即启动，不检查文件权限，失败输出错误，无其他回退。禁止读取内容、扫描、解析 `/data/data/com.termux/files/usr/bin/login` 等文件。
- shell 崩溃（非主动正常退出）保留现场不关闭会话（参考 Termux，如执行 `exit -1` 后输出 `[Process completed (code 255) - press Enter]`，不主动关闭会话），正常退出时（如 `exit` 命令或用户点击关闭按钮）关闭会话。
- 回滚行数和 termux-app 保持一致。
- 较快的启动速度，能够在启动动画结束后直接显示 Shell 和主题背景，而不是从黑屏花费较长时间过渡。
- 没有任何内建命令，不内置提供 `termux-setup-storage` `termux-open` 等，也没有替代实现。
- bell character（`bell-character` 三态：`vibrate` / `beep` / `ignore`）实现和 termux-app 一致。
- 启动后自动弹出输入法和 termux-app 一致。
- 应用的 Shell 位于后台时能够继续活跃，参考 termux-app 实现唤醒锁（不自动申请），包括通知栏按钮；不自动持锁，锁由通知栏按钮切换，无超时机制。
- 处理 `OSC 9` `OSC 7501`（程序状态变为 `blocked`、`done`、`error` 时通知，`working`、`idle` 的状态不通知，同一状态不重复通知。） 等通知，输出会话序号和通知。应用位于前台时使用 Toast Notification。位于后台时使用“系统通知”，点击后切换到目标会话。

### 修饰键栏

- 不能和系统全面屏手势冲突：底部上滑不触发按键动画或点击；手势被系统取消时不产生按键。
- CTRL、ALT 等粘滞键点击切换一次性激活，发送带修饰键的按键后消费一次性状态。激活反馈为文字/背景变化与短促缩放，不做双击持久或其他复杂操作。
- 动画/逻辑与 Termux 基本一致，动画简短、不复杂、不卡顿、快速、不浪费时间。
- 布局与 Termux 保持一致。
- 支持左右滑动在按键页与文本输入页之间切换，和 Termux 实现一致。
- 修饰键栏不被输入法遮挡，在输入法弹出/隐藏时跟随移动。
- **文本搜索栏**：当文本搜索时，文本搜索栏取代修饰键栏，在原修饰键栏位置显示文本输入框、当前位置/总匹配数、上一个、下一个、关闭等按钮，这些组件一行显示，不得分行。默认配置下搜索栏占用空间和修饰键栏一致，修饰键栏为单行、隐藏时文本搜索栏高度取合理数值，终端网格预留随之增减，搜索栏不得遮挡终端页面内容，不得与终端内容重叠或错位。当前位置/总匹配数等组件不可进入文本输入框，文本输入框不需要提示文本，可以提供清除输入内容按钮。
  - 使用 `libghostty-vt` 提供的功能。
  - 超出查询长度直接判为无命中且不截断，命中规模上限走上游，不另设命中表。
  - 搜索存在延迟，避免浪费资源，避免未完成输入时搜索。
  - 搜索覆盖回滚区而不只是当前屏幕。
  - 匹配到的单元格反色；当前选中命中特殊高亮并居中显示，其余命中保持反色。
  - 计数在未选中时显示 `共 N 个`，选中后显示 `第 k 个，共 N 个`。
  - 上一个、下一个滚动到匹配位置，需要考虑输入法弹出时的实际可见区域。
  - 打开文本搜索时，输入框获焦，弹出输入法。
  - 关闭文本搜索时恢复打开文本搜索前的输入法状态，焦点回到终端，打开文本搜索前输入法是开着的就恢复显示，原本关着就保持关闭。
  - 点击上一个/下一个时不改变输入法状态。

## 侧边面板（合理布局，不可溢出）

- 宽度参考 termux-app 但稍窄。
- 可以遮挡部分修饰键栏。

- “添加会话”位于“会话列表”底部，其他布局位置：

  ```text
  重置终端 文本搜索
  显示/隐藏输入法 设置
  ```

- **会话列表**：列表可能超出可显示范围，可滚动列表，参考 termux-app 实现并保持一致。
  - 每一项包括“会话序号、终端标题”和关闭按钮（点击条目切换会话并关闭面板；斜体显示终端标题，不支持修改终端标题；终端标题通过 OSC 0/2 获得，缺失时使用 OSC 7，并将 `/data/data/com.termux/files/home` 替换为 `~`）。示例：`[1] ~`。
  - 会话序号从 1 开始递增，序号动态更新。
  - 列表只在打开时刷新，标题由一次批量查询按会话顺序取回。
  - 切换会话时清空上一会话的选区。
  - 处理 `OSC 9;4`，条目底部显示进度条。无 `OSC 9;4` 时使用 `OSC 7501` 的 `progress`，无 `progress` 时不显示。
  - 处理 `OSC 7501` 程序状态上报，有程序状态时显示状态符号或图标（不只是当前会话才显示，对于当前会话取代“指示当前会话的指示点”的位置，非当前会话且无程序状态时不显示），同一会话多条记录时按 `blocked`、`error`、`working`、`done` 顺序取最紧急一条表示会话状态，`idle` 视为无状态。`working`、`blocked` 在进程退出或新 Shell 提示符时失效，`done` 在切换到该会话后消除，`error` 保留到被替换或清除。`msg` 存在时作为胶囊文本显示，不存在但有  `title` 且与会话标题不同时也作为胶囊文本显示，记录如果带有 `title`、`msg`、`kind` 的信息或同一会话有多条记录时，指示符号或图标可点击，点击显示信息弹窗，列出该会话全部记录的状态与信息，信息保持原始格式，不做翻译、转换，点击不切换会话。参考 <https://www.superlogical.com/rex> <https://github.com/XYenon/termux-app-ghostty> 实现。状态响应式更新，做好合理限频，符号、图标无需动画，注意选择合适的符号、图标、颜色。
  - 条目高度根据屏幕大小和是否需要显示进度条等适当合理调整，确保充分利用空间，不同条目的高度可以不同。
  - 列表行间无卡片、无分割线，仅当前会话条目被容器包裹背景高亮、粗体文本并显示指示点，当前会话组件包括指示点、关闭按钮、进度条等在容器内居中显示，指示点不可紧靠容器边缘。
- **添加会话按钮**：仅当存在其他“Shell 启动入口”时在添加会话右侧区域显示拓展菜单按钮，未配置时不显示扩展菜单按钮，中间存在分割线，添加会话按钮占大部分区域，拓展菜单按钮点击显示“未被激活的 Shell 启动入口列表”（显示的是每个“Shell 启动入口”的名称），不包括激活的条目，也不包括 Failsafe，点击条目以对应的“Shell 启动入口命令行”启动新会话。不需要容器包裹。添加会话按钮水平居中显示，如果存在扩展菜单按钮则整体水平居中。列表弹窗应该显示在扩展菜单按钮附近，确保足够顺手。
- “重置终端”按钮，重置终端状态以恢复卡住的终端，重置 VT 状态、显示状态、会话/渲染缓存等，不得终止进程。终端页面应该干净，没有残余内容。
- 文本搜索按钮。
- 显示/隐藏输入法按钮。
- 设置按钮。

## 应用快捷方式 shortcuts

- 只有“新建会话（Failsafe）”一项，图标和 termux-app 一致，应用已启动和未启动时都能使用这种方式新建会话，使用 `/system/bin/sh` 作为启动入口，支持打开多个 Failsafe 会话。

## 软件

- 应用启动时检查应用数据兼容性：无法解析或引用不存在的主题/字体时清除该项并回退默认；不得清除 `/data/data/com.termux/files`。
- 实现文档提供器，向系统文件选择器暴露 `/data/data/com.termux/files/home`，可读可写，可执行文件被修改后不丢失权限，正确处理链接文件。
- 参考 termux-app 实现前台通知常驻，显示会话数量，提供“唤醒锁”、“退出”按钮，申请通知权限。
- **不得修改用户文件**：`/data/data/com.termux/files` 由用户管理，应用自身不得修改 `/data/data/com.termux/files/home`，不得创建 `/data/data/com.termux/files/home/.termux/fonts` `/data/data/com.termux/files/home/storage` `/data/data/com.termux/files/home/storage/shared` 等路径，对于 `/data/data/com.termux/files/usr` 只有在 Bootstrap 安装阶段可以作为重命名目标，其他情况不得修改。不自动清理 `/data/data/com.termux/files/usr/tmp` 等目录。除读取软件特定配置文件等必要行为外不得读取内容、扫描、探测、解析、修改、删除在 `/data/data/com.termux/files` 目录的文件。
- 适配 Android 软件启动屏动画，启动屏显示直到首帧呈现，超时不死等。
- 遵循 Material Design 3
- 声明文件权限（不提示，允许用户自行授权），支持 `/sdcard` 目录。
- 声明 `MANAGE_VIRTUAL_MACHINE`、`USE_CUSTOM_VIRTUAL_MACHINE`、`DUMP`、`READ_LOGS`、`WRITE_SECURE_SETTINGS`、`PACKAGE_USAGE_STATS`、`BATTERY_STATS`、`CHANGE_CONFIGURATION`、`CONTROL_UI_TRACING`、`READ_DROPBOX_DATA`、`GET_APP_OPS_STATS` 权限，应用本身不主动调用对应 API，是否授予应用均无任何行为变化，应用不检测、不引导。
- 尽量减少非前台期间的资源消耗，设计尽量为事件触发，减少固定循环机制。适配设备省电设置和电源策略，如 `wgpu` 的 `PowerPreference` 应根据情况合理设置，也包括其他情况的相关代码。
- 日志和计时器及其他相关代码应谨慎设计，避免过度影响性能。
- 异常消耗资源时尽快尽早主动退出，不要降级强撑。
- 参考 termux-app 导出 `TermuxActivity`、`SettingsActivity`、`RunCommandService`、`TermuxService`，无强一致性要求，允许合理的缺失，不做权限管理，保证与 Termux:API、Termux:Boot、Termux:Widget、Termux:Tasker、Termux:Styling、Termux:Float 的兼容性（大部分主要功能）。
- 不检查电池优化，被杀后不自动重启。
