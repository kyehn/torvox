# OSC 133 语义提示接线研究

## 现行规范要求

`docs/specification/DESIGN.md` 设置节：OSC 133 开关，默认关闭，仅开启时监听；有标记且有上滑动作时，在右下角（修饰键栏上面）显示上一条/下一条跳转按钮；长按文本时若位于可识别区域，提供「扩选」按钮以覆盖「用户输入」或「命令输出」。`code-health` 的上游取用登记裁定以上游回调与语义状态为唯一数据源，MUST NOT 自建 OSC 133 解析。

本仓现状：Rust 与 Kotlin 均无任何 OSC 133 引用（已核实）。

## 上游 API 事实（rev 6759524）

### 事件回调（本切片不注册）

`effect::OnSemanticPrompt`（`effect.rs:753`）在 shell 上报 `133;A|P|N`（PromptStart）、`133;B|I`（InputStart）、`133;C`（OutputStart，`command()` 携带百分号解码命令行）、`133;D`（CommandEnd，`exit_code()`/`error()`）时触发；字符串只在回调期间有效。注册是构造期 builder（`register_effects(Handler)?.with_on_semantic_prompt()?`，`effect.rs:772`）。

**不注册的依据**：跳转与扩选都是查询路径能力（见下），本切片没有任何事件流消费者；注册回调只为「听起来对」属于未声明功能。若后续需要「命令结束通知」类能力再注册。

### 行级与 cell 级语义状态（跳转与扩选的数据源）

- 行级 `Row::semantic_prompt()`（`screen.rs:65`）→ `RowSemanticPrompt::{None, Prompt, Continuation}`（`screen.rs:325`）：只有 prompt 行有标记，无输入/输出取值。
- cell 级 `Cell::semantic_content()`（`screen.rs:306`）→ `CellSemanticContent::{Output, Input, Prompt}`（`screen.rs:373`）：区分输入/输出/提示符要下沉到 cell 级。
- 标记随行滚动/回滚移动（存在行数据上，`sys/bindings.rs:896`），行被回滚淘汰则消失；与是否注册回调无关（`terminal.rs:1620` 的裸终端测试证明记录无条件）。
- 任意绝对行取行级状态：`Terminal::grid_ref(Point::Screen(Coordinate{x, y}))` → `GridRef::row()` → `Row::semantic_prompt()`；没有扁平的「按行号取语义」API。

### 跳转与行选

- `Terminal::scroll_viewport(ScrollViewport::DeltaPrompt(isize))`（`terminal.rs:947`、`point/terminal.rs:957`）：按「相对当前视口的 prompt 数」滚动，找不到匹配则钳制。上游原生支持，本仓无需自扫边界。
- `selection::with_semantic_prompt_boundary(bool)`（`selection.rs:436`）只存在于 `select_line` 的 builder：行选不跨 prompt 边界。上游无测试用例。

## 设计取舍

### 跳转复用既有滚动命令链

本仓视口滚动是 `Command::ScrollViewport { target: ViewportTarget, request_id }`（`ghostty_terminal/commands.rs:76`），`ViewportTarget::{Top, Bottom, Delta}` 在 `internal/commands.rs:317` 映射上游枚举。跳转新增 `ViewportTarget::PromptDelta(isize)` 变体直通上游 `ScrollViewport::DeltaPrompt`，复用 request_id 帧序、置脏与重推机制，不另开命令。

### 标记探测按需扫描而非随帧附带

跳转按钮显隐判据「有标记且有上滑动作」：「上滑动作」由 Kotlin 侧 scrollOffset 表达；「有标记」新增 VT 查询返回回滚区内全部 Prompt 行的绝对行号（O(scrollback)，回滚上限 2000 行，与 `read_all_text` 同量级先例）。调用点在滚动静默后由 Kotlin 节流触发，结果缓存于会话状态流；不把语义标记塞进 CellData 帧（改动渲染管线，且每帧都付扫描代价）。

### 扩选按行扫 cell 级语义

「覆盖用户输入或命令输出」：从长按落点行起，按 cell 级 `semantic_content()` 向两侧扩展到连续同区域边界（Output 区以上一行 Prompt 行为界，Input 区以 Prompt 行为界），得绝对行区间后经既有 `SetSelection` 安装选区。低频动作（长按），O(区间宽 × 列数) 可接受。不用 `select_line + semantic_prompt_boundary`：它是「行选不跨边界」的截断语义，不是「扩到完整区段」的扩张语义。

### 开关语义

上游无条件记录行标记，「关闭时完全忽略」由本仓表达：开关关闭时不做任何语义查询、不显示跳转与扩选 UI。开关在会话创建时读取生效，运行中切换对新会话生效；已有会话不重建（与 Shell 启动入口等设置一致）。

## 实现切片

1. Rust：`ViewportTarget::PromptDelta` + Prompt 行号探测查询 + 扩选区间查询，各带测试（含备用屏恒无标记、回滚淘汰后行号失效）。
2. 设置：OSC 133 开关（默认关闭）入设置页与会话状态流。
3. UI：跳转按钮（右下角、修饰键栏上面，开关开 + scrollOffset>0 + 有标记时显示）与长按扩选按钮。
4. 验证：定向 Rust 测试、JNI 冒烟、fmt/clippy/detekt/spotless、openspec validate。

## 边界口径

- 备用屏无语义标记（上游 `is_cursor_at_prompt` 恒 false 同源），跳转与扩选在备用屏不出现。
- `DeltaPrompt` 找不到目标时上游钳制不动：跳转按钮点击不产生越界或回绕。
- 标记行被回滚淘汰后探测结果即时失效：每次滚动静默后重查，不信任陈旧行号。
- 事件回调不注册；`code-health` 登记随实现修正为「查询路径覆盖，回调无消费者不注册」。

## 实现期架构修正（2026-12-20）

上文「设计取舍」中「跳转复用既有滚动命令链」与「扩选按行扫 cell 级语义」两节在编码期被核实修正，以本节为准：

- **`ViewportTarget::PromptDelta` 无消费者，已移除。** 本仓视口滚动的真源在 Kotlin 侧（`TerminalSurface.scrollOffset`，即运行时 `activeSessionScrollOffset`）；`Command::ScrollViewport` 只被渲染折算路径使用（Kotlin 设偏移 → native 按增量重定位视口），并不存在独立的「滚动意图」入口。跳转因此复用 Kotlin 既有 `scrollToRow`（视口顶行 = 回滚长度 − 偏移），不新增命令变体。
- **扩选改为纯边界查询。** `SemanticSelectionBounds` 只返回 `[startRow, startCol, endRow, endCol]`，不安装选区；Kotlin 经既有 `SetSelection` 同步路径安装并重取文本。查询无副作用，长按菜单可先取边界决定是否显示「扩选」，且当前选区已等于目标边界时不显示。
- **探测刷新与显隐。** `SemanticPromptRows` 结果在滚动静默后经 120ms 防抖重查（回滚修剪会让陈旧行号失效）；跳转按钮显隐判据为 `scrollOffset > 0` 且提示行非空，备用屏查询恒空故不出现。

## 设备实测（2026-12-20，emulator-5554 / Android 15 x86_64）

- 构建与安装：`scripts/build-android-libs.nu x86_64` 后 `assembleDebug`，`adb install` 成功，应用可启动并建立会话。
- 开关：设置页「OSC 133 semantic prompts」默认关闭，开启后新建会话生效；关闭的会话不出现任何语义 UI。
- 跳转按钮：在终端内注入两轮 `133;A/B/C` 并追加 120 行填充产生回滚，向上滚动后右下角出现
  `SemanticPromptJumpButtons`；它位于修饰键栏之上，并随输入法隐藏与栏一起上移（y=201 → 436）。
  相邻目标随视口移动正确翻转：位于两条提示之间时上/下均可用；跳到最旧提示后「上一条」变
  disabled；在最新提示处「下一条」为 disabled。
- 文本搜索与该覆盖层共存：搜索 `out1` 命中 2 处、`filler-60` 命中 1 处，跳转后按钮仍正确刷新。
- 长按「扩选」未能在设备上脚本化验证：adb 注入的长按在终端单元格上不稳定（偶发只出现 Paste
  菜单，多数无菜单），且共享模拟器会被并行任务反复卸载应用。扩选边界的 native 查询已由 Rust
  测试覆盖（输入区、输出区、备用屏）；菜单层「有边界才挂出扩选项」由
  `SelectionMenuExpandActionTest` 覆盖。
