# 规范跟进与深度审查

日期：2026-12-21。范围：自远程控制与 OSC 133 特性落地以来的全部修改（含 12 月上旬至今日的 125 个提交），对照 `docs/specification/` 现行规范与 kitty 上游实现。

## 结论

规范列出的功能均已落地或已在本轮修复；测试与静态检查全绿。审查中发现并修复了一个真实的启动竞态和一处跨会话数据归属错误，其余新增代码未发现会降低性能或体验的问题。

## 本轮发现并修复

- **kitty 设置收集的启动竞态**：`TerminalViewModel` 在构造早期的 init 块里启动设置收集，而收集回调依赖之后才初始化的 socket 名与宿主对象，IO 线程抢先执行时读到 null 直接崩溃（仪器测试在无关的图形用例里复现）。收集改到相关字段初始化之后再启动。
- **`get-text` 的 `selection` 归属**：选区只属于活动会话，此前对后台会话请求也会返回活动会话的选区文本。现在目标会话不是活动会话时返回空文本。
- **输入法弹出后无回滚内容无法显出顶部**：显出量的上界此前恒按「偏移 × 行高」计算，无回滚时偏移恒为 0，上界为 0，被键盘裁掉的顶部内容在像素上不可达（STATUS 遗留项）。上界现在区分有无回滚行程：无回滚时以完整位移为界。贴底新输出、回到底部、会话切换都会把显出量归零，避免光标留在键盘后面。模拟器验收用例覆盖了「内容未超出整屏 → 弹出输入法 → 上滑显出顶部」。
- **OSC 133 导航按钮**：按规范拆为「上一条 / 下一条 / 回到底部」三个独立开关（默认全部关闭），并新增「回到底部」按钮。开关相互独立由 Robolectric 用例钉住。
- **设置页描述**：中英文描述不再出现「默认关闭 / Off by default」等默认状态文本。
- **Nix 变体图标**：按规范使用 Nix 雪花前景的自适应图标，覆盖主变体的启动图标。
- **kitty 安装测试**：`apt install` 遇到引导包自带的配置文件冲突会停在交互询问上；改为非交互并保留现有配置。

## kitty 对照

逐项对照了上游 `kitten` 客户端与 `kitty/rc/`：`get-text` 多窗口只取第一个、`focus-window` 只聚焦第一个匹配、`all` 优先于 `match`、`self` 的缺省语义、`send-text` 的 `data` 前缀与 `bracketed_paste` 取值、`launch` 的 `env` 列表形式与 `wait-for-child-to-exit` 的退出码响应，均与本实现一致；未实现的命令与字段一律返回明确错误。

官方 `kitten` 若由 Termux 提供，在 Android 上是 Go 的 `GOOS=android` 构建，客户端自身拒绝 `unix:@name`（只认 `linux`）。`KittyOfficialClientInstrumentedTest` 改从官方 `releases/latest` 下载与设备 ABI 对应的静态 Linux 二进制，在设备内以应用 uid 执行，完成了真实客户端的端到端验证（`ls`、`send-text`、`send-key`、`get-text` 全部互通）；下载失败即测试失败，不跳过。该限制与验证方式已记录在 `openspec/specs/kitty-remote-control`。

## 性能核查

- **关闭的开关不产生工作**：OSC 133 关闭时滚动回调只读一个布尔快照即返回，语义查询在 JNI 层直接返回空；kitty Remote Control 关闭时不监听、不注入环境变量、无逐帧代码。
- **热路径变更**：每帧上报的光标行复用已缓存的渲染帧数据；OSC 9;4 进度状态与终端界面状态流分离，只有抽屉局部重组；桌面通知轮询在无会话时挂起等待；会话泵里每会话一次无竞争的互斥取进度。
- **重复率**：对改动文件运行 `jscpd`，重复行占 0.26%（67 个文件），其中两处为同类代码骨架而非可合并逻辑；`npx aislop scan` 得分 100/100。

## 验证结果

- Rust：`cargo fmt --check`、`cargo clippy -D warnings`、`cargo test`，1097 通过、0 失败。
- Kotlin：全量 `testDebugUnitTest`、`spotlessCheck`、`detekt` 通过。
- 模拟器（Android 15 x86_64）：kitty 图形/`icat`/监听端相关 6 个仪器用例全部通过；输入法像素验收 5 个用例全部通过（含新增的显出顶部用例）。

## 未覆盖

- 官方 `kitten @` 在设备内由 `KittyOfficialClientInstrumentedTest` 从 `releases/latest` 下载静态 Linux 客户端验证；Termux 自带的 Android 构建仍受上游限制。
- 仪器测试在模拟器上运行，未在真实设备或真实 Nix 变体安装环境复测。
