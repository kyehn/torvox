# text-selection Specification

## Purpose

文本选择的启动（长按）、控制柄拖动与边缘滚动、选择菜单内容与锚定、全选与复制、打开链接/文件的对外行为契约，对齐 `docs/specification/DESIGN.md` 文本选择条款与 termux-app、ghostty-android-terminal 参考实现。

## Requirements

### Requirement: 长按启动选择

长按非空文本 MUST 经上游终端词选择语义选中该词并反色，随后出现左右控制柄；长按空白或无可选词的单元格 MUST 仅反色被长按单元格。落点为宽字符后半格时 MUST 先归到该字符起始列再判定空白，使选词而非仅粘贴菜单生效。单元格↔字符的列映射 MUST 取自网格单元的宽度事实，MUST NOT 由行文本反推。选择状态 MUST 由终端持有并随滚动与新输出跟随文本。长按后手指的微动 MUST NOT 改写所选词：越过触摸阈值前的移动 MUST 不改变选区。

反色 MUST 连续覆盖选区内全部像素：选区内的空行同样反色，且行与行之间 MUST NOT 出现主题背景色缝隙。脏带重绘的清除范围 MUST 与单元四边形的光栅化像素范围一致（像素中心落在该行跨度内），MUST NOT 侵入本帧未重绘的相邻行。

逐格行文本的网格列 MUST 按 Unicode 码点寻址，MUST NOT 以 JVM UTF-16 码元下标代替；星面码点占两个 UTF-16 码元但仍只对应一个网格列。列越界与空行 MUST 判为空白，字符是否空白 MUST 按完整码点判定。

#### Scenario: 长按选词

- **WHEN** 长按英文单词
- **THEN** 选区覆盖该词（按上游词边界语义）且出现左右控制柄

#### Scenario: 长按后微抖不改写词选区

- **WHEN** 长按选出 `world`（`(1,6)-(1,10)`）后手指移动未越过触摸阈值（真机长按自身的抖动，注入 1px 位移即复现）
- **THEN** 选区仍是整个词，MUST NOT 塌缩成被按单元格 `(1,6)-(1,7)`；菜单 MUST NOT 因选区变化而重锚

#### Scenario: 空行反白

- **WHEN** 选区跨越内容行之间的空行
- **THEN** 空行与内容行同样反色，选区不在此断开

#### Scenario: 选区行间无缝隙

- **WHEN** 选中跨越多行的连续区域且单元高度为分数像素（模拟器实测 44.625）
- **THEN** 反色区块整片连续，行与行之间不出现背景色细缝

#### Scenario: 长按宽字符后半格

- **WHEN** 长按双宽字符的后半格
- **THEN** 按该字符起始列选词，而非弹出仅粘贴菜单

#### Scenario: 长按空白单元格

- **WHEN** 长按无内容单元格
- **THEN** 仅该单元格反色并显示粘贴菜单

#### Scenario: 宽字符后的空白判定不漂移

- **WHEN** 行内先出现宽字符，其后单元格为空格
- **THEN** 该空格判为空白，判定位移不随宽字符个数累加

#### Scenario: 星面码点后的网格列不漂移

- **WHEN** 行内首格为 emoji，次格为其宽字符尾格，第三格为空格或普通文字
- **THEN** 首格判为文字、尾格与真实空格按各自网格内容判定，第三格及其后列 MUST NOT 因 emoji 的 UTF-16 长度而错位

#### Scenario: 选区随滚动跟随

- **WHEN** 选择激活期间新输出将文本推进回滚区
- **THEN** 选区端点跟随文本移动

### Requirement: 叠加层禁用时不得处理终端手势

`touchEnabled=false` 时 Surface MUST NOT 向缩放或常规手势检测器投递事件，禁用期间不得启动
选区、滚动或缩放。禁用当刻 MUST 停止惯性、撤销缩放预览、结束进行中的拖动并清理滚动状态；
恢复输入后 MUST NOT 沿用上一手势的残留状态。

#### Scenario: 禁用后收到新触摸

- **WHEN** 抽屉或其他叠加层使 `touchEnabled=false` 后收到 DOWN/MOVE
- **THEN** 不启动选区、滚动或缩放，事件按未消费返回

#### Scenario: 手势进行中禁用输入

- **WHEN** 滚动、缩放或选区拖动进行中 `touchEnabled` 变为 false
- **THEN** 当前手势立即收尾，后续 MOVE 不得重新启动它，恢复后不得沿用旧状态

### Requirement: 不支持多击选择

DESIGN 不支持双击/三击/多击选择：多次快速轻击 MUST NOT 触发选词/选行/全选；单击消除选择后 MUST NOT 保留多击计数。

实现：`SurfaceInput` 的「刚经历过长按」标记 MUST 按**手势**复位（`onDown` 归零），MUST NOT
只在 `onSingleTapUp` 里复位——长按抬手时 `GestureDetector` 以长按取代轻击、不回调
`onSingleTapUp`，该标记会跨手势残留，把长按后的**首次**轻击吞掉（选区不被消除）。
长按拖动的抬手另有独立的时限抑制窗口（300ms），两者职责不同、不可互相替代。

#### Scenario: 快速多次轻击不选词

- **WHEN** 在文本上快速连击多次
- **THEN** 不出现选区与控制柄，行为与单击一致

#### Scenario: 单击后不留多击计数

- **WHEN** 先长按选词、再单击消除选择，随后快速连击
- **THEN** 连击不触发选词（上一轮的长按不计入连击次数）

### Requirement: 控制柄拖动

拖动控制柄 MUST 实时更新选区，宽字符单元格 MUST 吸附不被拆分，该吸附 MUST 由网格单元宽度事实给出而非由行文本字符位置推算；一端越过对侧端点 MUST 交换两端归属；拖动期间选择菜单 MUST 隐藏，抬手 MUST 按新选区几何重显菜单。

实现：`SelectionState.applyHandleDrag` 返回五元组（含翻转后的被拖柄归属），越界判据为严格不等（落点恰为锚点时不翻转）；快速路径 `dragMove` 与慢速路径 `dragSelection` 均回传新归属，调用方据此更新 `handleDragState`，连续回拖不再按旧柄解释。

#### Scenario: 宽字符吸附

- **WHEN** 手柄停在双宽字符的后半格
- **THEN** 手柄吸附至该字符起始列

#### Scenario: 行内多个宽字符均吸附

- **WHEN** 行内前一个字符也是双宽字符且手柄停在后一个宽字符的后半格
- **THEN** 手柄吸附至后一个字符的起始列而非更左的列

#### Scenario: 交叉交换归属

- **WHEN** 起点手柄越过终点手柄
- **THEN** 两端归属交换且选区保持非空

#### Scenario: 拖动隐藏菜单

- **WHEN** 抓住控制柄开始移动
- **THEN** 选择菜单不可见；抬手后菜单按新选区重显

### Requirement: 手柄交叉时的触点折算

触点到网格目标的折算 MUST 以**抓柄时**锁定的参考点为基准（首端柄 = 首格左缘，末端柄 = 末格右缘），该参考点 MUST 在整次拖动内保持不变：归属翻转只换被拖柄扮演的角色，MUST NOT 换参考点——参考点随归属翻转会让目标格在翻转瞬间跳一格，被拖的边界反向移动、交叉被立刻撤销。手柄 MUST 画在选区边界上（首端柄在首格左缘、末端柄在末格右缘），MUST NOT 与边界错位。

实现：触点折算由纯函数 `dragTargetColumn`/`dragTargetRow` 承担，抓柄侧在 `latchDragAnchor` 时锁定并贯穿整次手势，边缘滚动路径与快速路径共用同一套列折算。

#### Scenario: 交叉后被拖边界停在手指所在格

- **WHEN** 拖动末端手柄越过首端手柄并继续移动
- **THEN** 被拖的边界停在手指所在格，MUST NOT 反向跳回一格；未拖动的一侧 MUST 钉在交叉前的位置

#### Scenario: 手柄与选区边界对齐

- **WHEN** 手柄拖动结束（含交叉翻转之后）
- **THEN** 首端手柄画在首格左缘、末端手柄画在末格右缘，MUST NOT 与选区边界错位

### Requirement: 抬手帧以最终触点重算

抬手那一帧 MUST 先按最终触点重算选区再提交（最后一个 MOVE 允许落后于手指，不得据此提交）；`ACTION_CANCEL` 不带可靠坐标，MUST NOT 驱动该帧。

实现：抬手帧由 `HandleOverlayLayout.routeStreamEnd` 在 `ACTION_UP` 时以事件坐标驱动一帧 `driveHandleDragMove` 再调用 `finishHandleDrag`。

#### Scenario: 抬手落在手指处

- **WHEN** 快速拖动控制柄后抬手，最后一个 MOVE 事件落后于抬手坐标一两格
- **THEN** 选区以抬手坐标落格，菜单按该落格后的选区重显

### Requirement: 边缘滚动

手柄拖动触及视口上下边缘时，每次触点移动 MUST 使可视区域恰好滚动 1 行；手指停在边缘区内不移动时 MUST NOT 滚动。

#### Scenario: 下缘拖动逐行滚动

- **WHEN** 手柄拖至视口底部边缘外并持续移动
- **THEN** 每次触点移动视口滚动 1 行

#### Scenario: 手指静止不滚动

- **WHEN** 手指停在边缘区内不移动
- **THEN** 视口保持不动

### Requirement: 选择菜单内容

菜单条目 MUST 有且只有：无内容区域长按 → 粘贴，且剪贴板无文本时 MUST NOT 显示菜单；有内容区域 → 复制、分享、全选，选区起点存在 OSC 8 超链接时 MUST 含打开链接。复制与分享的显示判定 MUST 取自与这两个条目动作同一份的选区文本解析结果；解析为空时 MUST NOT 显示，且该空解析 MUST 记入日志。已显示的条目点击后 MUST 产生可观察效果，MUST NOT 静默返回。条目 MUST 一次点击即生效。

#### Scenario: 剪贴板有文本时长按空白

- **WHEN** 剪贴板含文本且长按无内容区域
- **THEN** 菜单仅有粘贴

#### Scenario: 剪贴板无文本时长按空白

- **WHEN** 剪贴板无文本且长按无内容区域
- **THEN** 不显示菜单

#### Scenario: 空文本剪贴时长按空白

- **WHEN** 剪贴板含空文本（远端发空载荷的 OSC 52 写入把剪贴板清空）且长按无内容区域
- **THEN** 不显示菜单（空文本无可粘贴内容，给出粘贴只会得到一次什么也没发生的点击）

#### Scenario: 内容区域完整条目

- **WHEN** 长按含 OSC 8 超链接的区域
- **THEN** 菜单为复制、分享、全选、打开链接

#### Scenario: 一次点击即生效

- **WHEN** 点击复制
- **THEN** 立即写入剪贴板且无需二次确认

#### Scenario: 分享超限文本写入缓存文件

- **WHEN** 全选大回滚区（整段选区可达数百万字符）后点击分享
- **THEN** 整段文本写入 `context.cacheDir` 下的 `text/plain` 文件，Intent 只带一次性授权的 `content://` URI（`EXTRA_STREAM` 与 `FLAG_GRANT_READ_URI_PERMISSION`），MUST NOT 再把整段文本塞进 `EXTRA_TEXT`，不因超过 Binder 事务上限而崩溃

#### Scenario: 未超限的分享仍走纯文本

- **WHEN** 选区文本长度不超过 `CLIPBOARD_TEXT_MAX_LENGTH` 时点击分享
- **THEN** Intent 带 `EXTRA_TEXT` 且内容为选区原文，不产生缓存文件

#### Scenario: 截断点不切断代理对

- **WHEN** 复制的截断点恰落在代理对中间
- **THEN** 多取一字符保住完整码点，MUST NOT 产出半个代理项（目标应用会显示成替换字符）

#### Scenario: 选区文本解析为空时不显示复制

- **WHEN** 文本分支的选区解析结果为空（选区整段落在行尾空白列上，抽取按上游规则裁剪后为空串）
- **THEN** 菜单不含复制与分享、仍含全选，且空解析连同选区边界写入日志

### Requirement: 菜单与手柄覆盖层并存

菜单显示期间手柄覆盖层 MUST 仍可抓取：MUST NOT 为显示菜单而收起覆盖层——那样
`latchDragAnchor`（抓柄即隐藏菜单）成死代码，长按选词后再也无法拖柄扩选。抓柄时
MUST 隐藏菜单，抬手由 `finishHandleDrag` 按新几何重锚重显。

实现：`showSelectionMenu` 不动覆盖层；菜单关闭后由 `hideSelectionMenu(reason,
restoreHandles = true)` 调 `reshowSelectionHandles()`，其自身重开调用传
`restoreHandles = false`。两者的叠放由窗口类型钉死，覆盖层重建压不住菜单（见下一节）。

#### Scenario: 菜单显示期间手柄仍可抓取

- **WHEN** 长按选词使菜单显示后按在 END 柄位
- **THEN** 覆盖层收到该按压并隐藏菜单，拖动开始（而非被当成轻击别处清掉选区）

#### Scenario: 菜单关闭后手柄按当前选区恢复

- **WHEN** 菜单因点击条目或轻击别处而关闭且选区仍在
- **THEN** 手柄覆盖层按当前选区重新显示；选区已空则不显示

### Requirement: 菜单在手柄覆盖层之上

菜单显示期间 MUST 是应用子系统窗口里最上层的一个，且该地位 MUST NOT 依赖「在屏窗口的
重建」：覆盖层每次因选区或主题变化而重建、尺寸又铺满终端表面、把柄位之外的触摸转发给
终端视图——菜单一旦被压住，落在条目上的点击就会变成「柄位外的轻击」并清掉选区
（现象：所有菜单按钮失效、点击菜单消失）。

实现：窗口类型把次序钉死——覆盖层用 `TYPE_APPLICATION_PANEL`（1001）、菜单用
`TYPE_APPLICATION_SUB_PANEL`（1002），层号高者恒在上，与创建先后无关。早先的做法是
覆盖层重建后把菜单 dismiss 再重新 show（`raiseSelectionMenuAboveOverlay`），已废弃：
在屏窗口的重建本身有代价——旧窗口已从窗口管理器消失、新窗口尚未接收触摸，中间几百毫秒
里触摸发给下层，正是「点菜单没反应」的成因之一。

#### Scenario: 覆盖层重建后菜单仍可点击

- **WHEN** 菜单显示期间手柄覆盖层因选区或主题变化而重建
- **THEN** 菜单仍在覆盖层之上，点击条目执行其动作（不再清掉选区、不再自行关闭）

#### Scenario: 状态变化不重建菜单窗口

- **WHEN** 菜单显示期间选区状态变化（剪贴板由空变非空、选区文本或锚点变化）
- **THEN** 菜单窗口 MUST NOT 被 dismiss 重建：条目集变化只原地换条目（`fillMenuBar`），
      锚点变化只 `PopupWindow.update` 挪位；点击落在条目上的那一刻窗口始终有效

#### Scenario: 长按空白后点「粘贴」

- **WHEN** 长按空白单元格得到纯粘贴菜单后点击「粘贴」
- **THEN** 该点击到达菜单条目并执行粘贴，选区随之按条目语义处置

#### Scenario: 仪器侧取到的是菜单根

- **WHEN** 用 Espresso 的 `inRoot(isPlatformPopup())` 或 UiAutomator 查菜单条目
- **THEN** 命中的是菜单窗口——Espresso 取的「最上层 PopupWindow 根」与叠放次序同源，
      被压住的菜单连同其中的条目一并不可见

### Requirement: 拖动中不重建手柄覆盖层

拖动进行中 MUST NOT 重建手柄覆盖层：`hideSelectionHandles` 会 dismiss 承载本次按压的
弹窗、销毁其窗口令牌，平台随即取消手势，后续 MOVE/UP 落到新窗口却已无 DOWN——现象是
按住手柄一瞬即断、抬手不重锚。拖动结束后的重显 MUST 由 `finishHandleDrag` 发起。

实现：`reshowSelectionHandles()` 在 `handleDragState != HandleDrag.NONE` 时直接返回。

#### Scenario: 拖动中不重建覆盖层

- **WHEN** 拖动进行中菜单因抓柄而关闭且选区仍在
- **THEN** 覆盖层不重建，同一窗口继续收到 MOVE/UP，抬手后菜单按新几何重锚重显

### Requirement: 手柄着色随终端主题实时更新

选区手柄的强调色 MUST 取当前终端主题 ANSI 槽位 5（含 `colors.properties` 对该槽的
覆盖），MUST 与原生渲染的同一份调色板一致。主题改变后 MUST 立即以新色重建手柄
覆盖层，MUST NOT 停留在上一套主题的颜色。

实现：运行期以流（`TerminalRuntime.accentColor`）发布强调色，ViewModel 把它实时写进
UI 状态（`TerminalState.selectionAccent`），`TerminalScreen` 以它为覆盖层 effect 的键。
只在会话创建/切换时顺带抄一次，改主题不动运行期状态，手柄便会一直持旧色。

#### Scenario: 改主题后手柄换色

- **WHEN** 用户把终端主题换成另一套并回到终端页，随后长按选词
- **THEN** 手柄以新主题 ANSI 槽位 5 着色，MUST NOT 仍是旧主题的颜色

#### Scenario: 覆盖该 ANSI 槽时手柄取覆盖值

- **WHEN** `colors.properties` 覆盖了 ANSI 槽位 5
- **THEN** 手柄取覆盖后的颜色，与终端里该槽的渲染色一致

### Requirement: 同一份菜单的重复显示沿用既有窗口

同一份菜单被重复请求显示时 MUST 沿用已显示的窗口与视图实例，只重锚不重建；复用前
MUST 确认窗口仍附着在视图树上，`isShowing` 不足以判定存活——每次显示都重建会让用户在
「条目已解析」与「手指落下」之间点到被丢弃的旧实例（现象：点复制/粘贴无反应）。

实现：存活判据为 `contentView.isAttachedToWindow`。

#### Scenario: 内容未变的重复显示不重建弹窗

- **WHEN** 同一选区（起止锚点、条目集、选中文本、剪贴板有无文本全同）再次请求显示菜单
- **THEN** 已显示的窗口与其中的视图实例保持存活，只更新锚点

### Requirement: 菜单锚定与样式

菜单 MUST 位于选区附近：上方优先，贴视口顶缘时翻转到选区下方；水平居中后夹进视口
左右缘。选区变更后 MUST 立即重显并重锚。菜单整体 MUST 落在终端页面之内，视口下缘 MUST 止于修饰键栏顶，MUST NOT 溢出
到修饰键栏，MUST NOT 溢出到屏幕外。上下两处都放不下时（全选盖满视口、选区整体滚出
视口）MUST 把落点夹进视口，允许遮挡选区，MUST NOT 隐藏——全选时遮挡无法避免，隐藏或
把窗口放到视口外都会让用户选中了却没有菜单。视口无尺寸（度量未就绪）时不显示菜单。
菜单样式 MUST 使用 Material 3 主题属性，MUST NOT 硬编码颜色。

#### Scenario: 全选后重锚

- **WHEN** 通过菜单触发全选
- **THEN** 菜单立即按新选区重锚并夹进视口，整体可见

#### Scenario: 贴顶翻转到下方

- **WHEN** 选区贴住视口顶部使上方无空间
- **THEN** 菜单翻转到选区下方且不遮挡选区

#### Scenario: 两侧无空间时夹进视口

- **WHEN** 选区高度使上下方均无处放置菜单
- **THEN** 菜单夹进视口内整体可见，允许遮挡选区，MUST NOT 隐藏

#### Scenario: 选区滚出视口时夹进视口

- **WHEN** 选中一段文本后把视口翻到选区之外，使选区整体落在视口之上或之下
- **THEN** 菜单夹到视口对应边缘内，MUST NOT 隐藏，MUST NOT 被添加到视口之外的坐标

#### Scenario: 菜单不进入修饰键栏

- **WHEN** 选区贴近终端页面底部且键栏占据 Surface 底部一段高度
- **THEN** 菜单整体位于键栏上缘之上

#### Scenario: 选区下缘越出视口仍锚在上方

- **WHEN** 选区下缘越过视口底缘而上方落点整体仍在视口内
- **THEN** 菜单锚在选区上方且不与选区相交

#### Scenario: 主题属性着色

- **WHEN** 构建选择菜单
- **THEN** 使用主题 `colorSurface`/`colorOnSurface` 而非字面颜色值

### Requirement: 全选范围

全选 MUST 覆盖全部可选内容且仅涉及有内容区域（不含尾部空行与尾随空列）；全选后复制 MUST 输出该选区的折行感知文本。

#### Scenario: 尾部空行不入选

- **WHEN** 内容止于视口中部并执行全选
- **THEN** 选区界限不含其后的空行与行尾空列

#### Scenario: 全选复制内容正确

- **WHEN** 全选后点击复制
- **THEN** 剪贴板文本包含全部内容且软换行处无注入换行符

### Requirement: 打开链接

打开链接 MUST 仅检查格式：选中文本非 URL 形态时 MUST 回退使用选区起点的 OSC 8 超链接 URI，经系统意图跳转且 MUST NOT 检查可达性。

URI 的协议 MUST 限于 `http` 与 `https`：OSC 8 的 URI 由远端程序给出，属不可信输入，
放行 `file:` 一类协议会让一次点击把本机文件交给任意处理器。协议段 MUST 按 RFC 3986
的 ASCII 语法解析：首字符为 ASCII 字母，其余为 ASCII 字母、数字或 `+`/`-`/`.`；
Unicode 字母、Unicode 数字或其他非 ASCII 字符 MUST NOT 被当成合法协议字符，否则
规范化后的非 ASCII 协议会绕过白名单或产生错误协议名。协议不在白名单内（或 URI
没有协议段）时 MUST 拒绝并记日志，MUST NOT 静默返回——菜单条目既已显示，点击就必须
留下可查的痕迹。日志 MUST NOT 带 URI 本身（它可能含凭据与令牌）。

#### Scenario: OSC 8 非 URL 文本打开

- **WHEN** 选中文本非 URL 形态但起点存在 OSC 8 超链接且点击打开链接
- **THEN** 经系统意图打开该超链接 URI

#### Scenario: 协议不在白名单内

- **WHEN** 选区起点的 OSC 8 超链接 URI 协议为 `file:`（或没有协议段）且点击打开链接
- **THEN** 拒绝打开并记入日志，日志只带协议名，MUST NOT 带 URI 本身

#### Scenario: 非 ASCII 字符不能充当协议段

- **WHEN** OSC 8 超链接 URI 以 Unicode 字母或数字开头或包含非 ASCII 字符（如
  `héllo://example.com`、`httpé://example.com`）
- **THEN** 该 URI MUST NOT 解析出协议并 MUST 拒绝打开，MUST NOT 进入白名单

### Requirement: 复制语义

复制 MUST 按折行感知拼接：软换行处 MUST NOT 注入换行符，行尾空白 MUST 按上游格式化裁剪。
内容超过 `CLIPBOARD_TEXT_MAX_LENGTH` 时 MUST 仅取后段（末段）：选区尾端是最新输出，
截掉段首才是用户要保留的部分。分享不做截断：超限时整段写入缓存文件并以内容 URI 传出。

#### Scenario: 软换行不注入换行

- **WHEN** 选区跨越自动折行的行
- **THEN** 复制文本在折行处直接拼接且无多余换行

#### Scenario: 超长选区仅取后段

- **WHEN** 选区文本长度超过 `CLIPBOARD_TEXT_MAX_LENGTH`
- **THEN** 剪贴板内容为原文的后段（末 `CLIPBOARD_TEXT_MAX_LENGTH` 个字符），段首被截掉

### Requirement: 拖动边界只有一份实时真源

拖动边界的计算 MUST 以上一次未提交的拖动结果为基准，快速路径与边缘滚动路径 MUST
共用同一份。某一帧读取已提交的选区（拖动开始时的那份）而非实时边界时，未拖动的一侧
会被算回旧端点——表现为另一边界异常增加、手柄与边界不再对齐。

实现：边界折叠由纯函数 `resolveDragBounds` 承担，两条路径都以
`withPendingDrag(lastDragBounds)` 为基准并把结果写回，边缘滚动经返回值直接重定位
两只手柄。

#### Scenario: 反向越过对侧后另一边界不回弹

- **WHEN** 快速拖动已把末端手柄拖过首端手柄（未提交），随后触点进入视口边缘触发逐行滚动
- **THEN** 下一帧 MUST 以上一帧的实时边界为基准，未拖动的一侧保持交叉后的位置，
      MUST NOT 弹回新拖动开始前提交的端点

#### Scenario: 两条路径交替时边界连续

- **WHEN** 拖动在「快速移动」与「边缘滚动」之间反复切换
- **THEN** 每一帧的边界都从上一次的实时边界出发，选区不出现跳变

### Requirement: 长按拖动反向越过锚点保持远端边界

长按（无独立控制柄）拖动在越过对侧锚点后 MUST 沿用实时边界归属；反向回拖时未被拖动的一侧
MUST 钉在交叉后的位置，MUST NOT 跟随手指或弹回已提交端点。

#### Scenario: 反向越界往返

- **WHEN** 长按拖动从 (0,5) 越过起点 (0,2) 到 (0,0) 后再回拖到 (0,6)、(0,10)
- **THEN** 远端边界始终钉在 (0,2) 直到归属翻转，MUST NOT 异常增长

### Requirement: 选区端点按行主序线性语义下发

选区 MUST 是**行主序线性**选区：起止端点按 `(行, 列)` 行主序排列，跨行时首行自起始列
至行尾、末行自行首至结束列。下发给原生的高亮端点与取文端点 MUST 是同一对有序端点，
MUST NOT 用行列各自取极值得到的**包围盒角点**——原生按线性语义解释端点，包围盒角点
会让高亮区域在首行左侧与末行右侧同时外扩，而控制柄仍停在有序端点上，
表现为「另一边界异常增加且两个指针和边界不再对齐」，且复制出的文本与高亮区域不是同一块。

实现：`publishNormalizedSelectionBounds` 与 `syncDragBoundsToNativeThrottled` 统一用
`normalizeSelectionAnchors`（行主序归一）产出端点对；包围盒只用于菜单锚定
（菜单必须不与选区相交），不得回流到选区语义。

#### Scenario: 跨行列倒置时端点不被外扩

- **WHEN** 选区从 `(10, 5)` 拖到 `(12, 2)`（起始列大于结束列）
- **THEN** 下发给原生的端点为 `(10, 5) → (12, 2)`，高亮首行自第 5 列起、
      末行至第 2 列止，MUST NOT 自第 2 列起、至第 5 列止

#### Scenario: 高亮与取文同源

- **WHEN** 选区跨行且两行列序相反
- **THEN** 复制得到的文本与屏幕高亮区域 MUST 是同一块内容

#### Scenario: 行内倒置保持行主序

- **WHEN** 选区在同一行内从第 8 列拖到第 2 列
- **THEN** 下发的端点为 `(行, 2) → (行, 8)`，高亮覆盖第 2 至第 8 列

### Requirement: 选区端点行号是绝对网格行

选区端点的行号 MUST 是**绝对网格行**（0 = 回滚区顶部），MUST NOT 是视口内的行下标。
视口行与绝对行的换算 MUST 统一为 `绝对行 = 视口行 + (回滚长度 - 视口滚动偏移)`，
`视口滚动偏移` 为 0 表示贴底（与 `text-search` 的命中折算同源）。

端点钳位的上界 MUST 是绝对空间的最后一行（`回滚长度 + 网格行数 - 1`），MUST NOT 是
视口末行。上界取成视口末行会把回滚区里的选区静默改写成屏幕底部那一行，选中的内容
与用户所指不是同一块；上界依赖的回滚长度 MUST 取视图侧随每次回滚长度刷新回写的
那份缓存，MUST NOT 在选区路径上另算一份。

实现：`SelectionManager.absoluteMaxRow(rows)` 是钳位上界的唯一来源，
`cachedScrollbackLength` 由 `updateScrollbackLength` 回写；`TerminalSurface.currentViewportTopGrid()`
是视口顶绝对行的唯一来源（`回滚长度 - 视口滚动偏移`）。

#### Scenario: 上滚后视口行的换算

- **WHEN** 回滚长度 100、视口滚动偏移 20（视口顶为绝对行 80）时选中视口第 3 行
- **THEN** 选区端点行号为 83，MUST NOT 为 3

#### Scenario: 回滚区里的选区不被钳到视口末行

- **WHEN** 回滚长度 100、视口 20 行，用户选中绝对行 90（落在回滚区露出的行）
- **THEN** 端点行号仍为 90，MUST NOT 被钳到 19

#### Scenario: 整屏选区按绝对空间表达

- **WHEN** 选中整个网格（从绝对行 0 到网格末行）
- **THEN** 端点行号为 0 与 `回滚长度 + 网格行数 - 1`，MUST NOT 因视口滚动而被改写

### Requirement: 写入剪贴板的内容标记为敏感

终端选区复制与 OSC 52 写入 MUST 在 `ClipDescription` 的 extras 中设置
`ClipDescription.EXTRA_IS_SENSITIVE`，使 Android 13+ 的剪贴板浮层不显示明文预览：
终端内容可能是口令或令牌。旧版系统忽略该 extra。

#### Scenario: 复制或 OSC 52 写入后系统不预览明文

- **WHEN** 用户复制选区或远端经 OSC 52 写入剪贴板
- **THEN** 写入的 `ClipData` 描述 extras 中 `EXTRA_IS_SENSITIVE` 为真

### Requirement: 语义扩选边界

开启 OSC 133 且有语义标记时，长按位于用户输入或命令输出区域的文本 MUST 提供只读边界查询以扩选到该区域；输入区 MUST 覆盖连续含 Input 单元格的行；输出区 MUST 使用上游 `select_output` 语义并裁到实际输出文本，MUST NOT 逐行逐列扫描整表；Prompt 单元格、无标记网格与备用屏 MUST 不扩选。

#### Scenario: 输出区按上游边界扩选

- **WHEN** 长按命令输出文本并查询扩选边界
- **THEN** 边界覆盖该命令输出区且止于最后一个实际输出单元格，MUST NOT 含尾部空白列

#### Scenario: 输入区覆盖多行输入

- **WHEN** 长按用户输入文本并查询扩选边界
- **THEN** 边界覆盖该输入所在行及相邻含输入单元格的续行

#### Scenario: 无标记网格不扩选

- **WHEN** 终端未收到 OSC 133 标记时查询语义扩选边界
- **THEN** 返回无结果，MUST NOT 把默认 Output 的整块缓冲当作输出区

### Requirement: 菜单动作反映当前选区

复用既有菜单窗口时 MUST 按当前选区重新填充条目与动作闭包，MUST NOT 因标签集合未变而
沿用捕获旧选区（旧超链接、旧语义扩选边界）的闭包；扩选动作点击时 MUST 重新查询当前
语义边界。选区缩小或剪贴板变空导致无可用动作时 MUST 收起已显示的菜单。

#### Scenario: 选区变化后沿用旧菜单窗口

- **WHEN** 选区从带超链接/可扩选的区域移动到另一区域，菜单仍复用原窗口显示
- **THEN** 条目与动作对应新选区，点击扩选使用新查询的边界，不再打开旧链接
