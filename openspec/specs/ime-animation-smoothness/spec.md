# ime-animation-smoothness Specification

## Purpose

输入法弹出/隐藏动画流畅性。取证（Android 15 x86_64 模拟器，guest GPU，logcat
与 OCR 实测）：IME show/hide 全程零 `setRenderPaused` / `attachWindow` /
`applySurfaceResize`——暂停链未参与动画；渲染循环在动画及此后 5s 内跑 17ms
活跃 latch（≈62fps，帧本体 0ms、无新输出），随后回落 500ms idle latch——
热泵属设计内行为。结构性成本是 `TerminalScreen` 组合体逐帧读
`WindowInsets.ime.getBottom()`：键盘动画每帧 insets 变化都整屏重组（终端
Column + 修饰键栏 + 搜索层），主线程动画帧成本随 UI 树规模增长。

## Requirements

### Requirement: IME 动画期间位移逐帧跟随

输入法弹出/隐藏动画期间，终端区与修饰键栏位移 MUST 随 insets 逐帧更新，
不卡顿、不闪烁、不跳跃、不压扁拉伸；修饰键栏 MUST 位于键盘上方不被遮挡，
键盘隐藏动画期间 MUST 逐帧跟随到 0（不得用 settled 值提前冻结）。

#### Scenario: 键盘弹出修饰键栏越过键盘

- **WHEN** 点击终端弹出输入法
- **THEN** 修饰键栏随动画逐帧上移、完整位于键盘上方，终端内容与提示符原位

#### Scenario: 键盘隐藏修饰键栏回落

- **WHEN** BACK 隐藏输入法
- **THEN** 修饰键栏随动画逐帧下移回到底部，不出现滞留或迟跳

### Requirement: 终端位移按内容下沿裁剪

输入法弹出时终端 Surface 的位移量 MUST 等于「键盘遮住且放不下的内容高度」，
即 `max(0, revealBottomPx − (surfaceHeightPx − barHeightPx − imeBottomPx))` 且
MUST NOT 超过 `imeBottomPx`，MUST NOT 无条件取整个 imeBottom。网格自顶端锚定渲染，
键盘遮挡的是网格**末尾**行：无条件按 imeBottom 平移会把稀疏会话（提示符在首行）
整体推出屏幕上边界，终端区表现为全空（实测提示符由 y=134 落到 y=−686）。
`revealBottomPx` MUST 取「最后一个有内容的行」下沿与「可见光标所在格」下沿中较低者
（空格/制表/NUL 不计内容）；光标不可用时 MUST 退化为只按内容行计算。

该裁剪等价于 Termux `adjustResize` 会砍掉的那部分高度：稀疏会话 shift = 0
（内容每像素原位），内容占满网格时 shift 恒等于 imeBottom（末行紧贴键栏顶边）。

#### Scenario: 内容较少时终端不移动

- **WHEN** 会话只有少量内容（如首行提示符）时点击终端弹出输入法
- **THEN** 终端 Surface 位移为 0，提示符像素位置与弹出前完全相同且位于键盘上方可见

#### Scenario: 内容较多时底部不被吞

- **WHEN** 内容占满网格时点击终端弹出输入法
- **THEN** 终端 Surface 位移恒等于 imeBottom，末行紧贴键栏顶边、弹出前后底部像素相同

#### Scenario: 光标落在最后一个有字行的下一行

- **WHEN** 提示符占满整行（或命令行结尾换行）使光标位于最后一个有字行的下一行，
      且该行会被键盘遮住时点击终端弹出输入法
- **THEN** 位移比「只按内容下沿」多出的部分恰好把光标所在格顶到键盘上方，
      光标完整可见

#### Scenario: 无光标坐标时退化到渲染帧内容下沿

- **WHEN** 应用光标隐藏（`tput civis`）或视口已滚入回滚区
- **THEN** 内容下沿仍取自渲染帧的视口内容（有内容时 shift = imeBottom），
      MUST NOT 因无光标坐标而退化为整体平移或零位移

### Requirement: 位移输入随帧发布并触发重算

内容下沿与光标行 MUST 随渲染帧同批发布，且任一变化 MUST 触发位移重算；
MUST NOT 只在内容下沿变化时重算。回车把光标移到下一空行时内容下沿不变，
只漏这一步时光标会被键盘吞掉，且命令执行期间没有新输出就一直不可见。

#### Scenario: 回车后光标移到下一空行

- **WHEN** 输入法已弹出，提示符行恰在键盘可见区最后一行时回车执行无输出的命令
      （如 `sleep`），光标移到其下一空行、内容下沿不变
- **THEN** 位移随光标行多移一行，光标完整位于键盘上方可见，命令执行期间不消失

### Requirement: 位移裁掉的网格顶部仍可达

Surface 实际施加的平移 MUST 等于上述裁剪值减去**显出量**（无过度上滑时显出量为 0，
即恒等于裁剪值）。位移把网格**顶部**的裁剪值像素裁在屏幕上边界之外，而回滚区上滑
行程以回滚区顶端为终点：偏移到底后继续上滑 MUST 按像素把这部分位移收回来
（显出量），使网格最早一行能到达内容区顶边可见；否则最上面的 `裁剪值 / 行高` 行
永久不可达（表现为「输入法弹出时上滑不能到顶部」）。回收量 MUST 与手指位移 1:1，
反向拖动时 MUST 先按同一比例还原再滚动（不得出现 2 倍行程）。显出量 MUST NOT 越过
「回到底部所需的上滑行程」，偏移归 0（实时视图）时 MUST 为 0——否则提示符被键盘
吞掉，与「内容较多时底部不被吞」冲突。显出量只改视图位移，MUST NOT 触发网格重排。

#### Scenario: 上滑到回滚区顶端后继续上滑

- **WHEN** 内容占满网格、输入法展开，上滑到回滚区顶端后继续上滑
- **THEN** 终端 Surface 位移按像素回收至 0，网格最早一行位于内容区顶边可见；
      回收量与手指位移 1:1，反向拖动先按同一比例还原位移

#### Scenario: 回到底部时位移复原

- **WHEN** 显出量非零时滚动回到实时视图（偏移 0）
- **THEN** 显出量为 0，位移回到完整裁剪值，末行仍紧贴键栏顶边、底部像素与
      「弹出前后底部像素相同」一致

### Requirement: 位移不经组合往返

键盘动画逐帧 insets 变化 MUST NOT 触发主组合整屏重组，且终端 Surface 的位移 MUST NOT
经组合往返：insets 读取限定在 `TerminalSurface` 的平台 insets 派发回调，位移直接写
视图属性（`translationY`）。

组合叶节点读取（`WindowInsets.ime.getBottom()`）与 `rootView.rootWindowInsets` 轮询
两条通道 MUST NOT 存在：它们的终点是组合状态写入，在重组滞后时不生效。派发是平台自己的
分发路径，已挂载视图必然收到，且回调直接改视图属性时在同一拍内生效。

遮挡高度 MUST 按每一帧派发的最新值更新，MUST NOT 存在「静置 N 帧后冻结」的节流：
冻结会让隐藏动画在静置瞬间跳变。

#### Scenario: 主线程被渲染阻塞时位移仍即时

- **WHEN** 每帧绘制都阻塞在等待渲染线程，且输入法在弹出
- **THEN** 终端 Surface 的平移量在 insets 派发的同一拍内生效，不等组合重组

### Requirement: 位移来源唯一且生效时刻可不同

输入法弹出时终端 Surface 与修饰键栏 MUST 只以**同一个**输入法遮挡高度为唯一位移
来源（同一 insets 派发回调里算出的 `reserved`：Surface 把它写进自身字段并在回调
同一拍生效，键栏经 `imeInsetFlow` 生效）。两者 MUST NOT 各取来源。
两者 MUST NOT 各自持有独立位移来源（叶节点 vs view 监听、后写覆盖）：两个位移源
取值不一致（如一个跟随 live insets、另一个跟随 settled 值）即表现为持续闪烁。

生效时刻 MUST NOT 要求相同：终端 Surface 由视图属性承担，在 insets 回调内同一拍
生效；键栏由组合 `offset` 承担，要等一次重组。键栏覆盖在 Surface 底部，其高度已由
网格按同一口径预留，故位移不改变 Surface 尺寸，主屏网格不重排。

#### Scenario: 键栏底边恒等于键盘顶边

- **WHEN** 键盘弹出完成定居
- **THEN** 修饰键栏底边像素与键盘顶边像素相等（同屏实测 `y=1516/1517` 相接），
      无空隙无重叠

#### Scenario: 位移源唯一

- **WHEN** 键盘动画期间
- **THEN** insets 仅由 `TerminalSurface` 上的 `OnApplyWindowInsetsListener` 读取并
      发布到 `imeInsetFlow`，终端 Surface 的位移直接写 `translationY`；MUST NOT
      另有组合叶节点读取或 `rootWindowInsets` 轮询

### Requirement: 位移写入不得触发新的 insets 派发

键入/隐藏动画期间位移值 MUST 收敛静止。insets 派发回调内 MUST NOT 写入会反过来
触发该派发的状态（组合/布局状态会经重组再触发一轮派发，构成反馈环）；写**视图属性**
与运行期的 StateFlow 不触发派发，是该回调内允许的写入。

#### Scenario: 定居后位移静止

- **WHEN** 键盘保持打开并持续输出
- **THEN** 连续 8 帧截图中，修饰键栏所在条带逐帧一致；差异只允许出现在系统状态栏
      时钟等无关区域（MUST NOT 出现键栏条带整块跳变）

### Requirement: 动画期间键栏逐帧跟随

键盘动画逐帧 insets 变化 MUST NOT 触发主组合整屏重组，位移 MUST 随每一帧派发更新。

#### Scenario: 动画帧只有键栏重组

- **WHEN** 键盘动画期间 insets 每帧变化
- **THEN** 终端 Surface 的平移量在 insets 回调内同拍写入 `translationY`，
      键栏随 `imeInsetFlow` 重组

#### Scenario: 位移值随每一帧派发更新

- **WHEN** 键盘隐藏动画期间 insets 逐帧减小
- **THEN** 位移逐帧跟到 0，MUST NOT 停在某个中间值

### Requirement: 输入法动画不重建交换链，主屏不暂停渲染

输入法弹出/隐藏动画及定居 MUST NOT 触发 `attachWindow` 或交换链重建（窗口是
`adjustNothing`，Surface 尺寸不变）。渲染循环 cadence 由既有 idle-clock 语义驱动
（动画后 5s 活跃、随后 idle latch 回落）。

**主屏**下的输入法动画 MUST NOT 触发 `setRenderPaused`：那里的遮挡计为 0，网格重排
是 no-op，而键盘动画期间平台逐帧派发 insets，每次都重新起算防抖，暂停会一直挂到动画
结束、终端停止上帧。**备用屏**下按可见高度重排网格 MAY 触发一对配对的
`setRenderPaused`（防抖窗内，48ms），窗内的新旧行数 MUST NOT 被呈现。

#### Scenario: 主屏动画全程无暂停链调用

- **WHEN** 主屏上弹出与隐藏输入法各一次并完成定居
- **THEN** logcat 无 `setRenderPaused` / `attachWindow` / `applySurfaceResize` 记录

#### Scenario: 备用屏重排期间不出帧

- **WHEN** 备用屏下输入法弹出，防抖窗内新旧行数交替
- **THEN** 该窗内不上帧；窗结束后恢复渲染，且恢复 MUST 恰好发生一次

### Requirement: 切后台往返后键盘与位移按离开时恢复

离开时键盘在显示，回到前台后应用 MUST 显式要求它回来：平台不保证自动恢复（同进程
实测既有 `show(ime(), fromIme=true)` 的自动恢复，也有一路不恢复直到用户轻点、
`fromIme=false` 的路径）。恢复请求 MUST 在窗口重新取得焦点后发出（`show` 只在有焦点
时被平台接受）。

恢复完成前（输入法重新可见或等待上限到达之前）MUST NOT 采纳「输入法已隐藏」的 insets
把位移归零：窗口重新可见的那一拍先派发的是隐藏态，此刻归零会让内容先下移、键盘回来
再上移，即「输入法弹出时切后台返回终端闪烁」。等待上限到达后 MUST 按隐藏态收尾
（位移归零、键栏与网格同步），MUST NOT 无限期冻结位移。

快照 MUST 取窗口不可见之前的键盘可见性，MUST NOT 取后台期间派发的隐藏态；系统对话框
期间窗口仍可见，MUST NOT 触发恢复。

#### Scenario: 键盘在显示时切后台再返回

- **WHEN** 键盘可见时应用切到后台再回到前台
- **THEN** 键盘重新弹出，终端平移量与离开时相同
  （`ImePopupPixelInstrumentedTest#imeShiftFrozenWhileBackgrounded`）

#### Scenario: 平台拒收恢复请求

- **WHEN** 恢复请求已发出但输入法未在等待上限内变为可见
- **THEN** 位移按隐藏态归零并重排网格，不残留离开时的平移量
