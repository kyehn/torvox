# instrumentation-harness Specification

## Purpose

仪器化用例共享 JUnit 规则，而规则会驱动真实的 `MainActivity` 与真实的原生会话。
一条多余的 Activity 规则就会多拉起一个 Activity 实例：两个实例同时轮询同一套
原生事件通道，退出事件、渲染事件被另一个实例消费，用例于是偶发失败且失败信息
指向别处。本能力固定「哪类用例用哪个基类」，把这条竞态挡在编写阶段。

## Requirements

### Requirement: Compose 规则只属于 UI 用例基类

需要 Compose 语义树的仪器化用例 MUST 继承 `ComposeTerminalLogcatTest`；不驱动
界面的用例 MUST 继承 `TerminalLogcatTest`，后者 MUST NOT 声明
`createAndroidComposeRule`。

UI 用例 MUST NOT 再自行声明 `createAndroidComposeRule`。确需自行管理 Activity
的用例（例如只用 UiAutomator 驱动系统界面的用例）MUST 只声明一条 Activity
规则，且 MUST 继承 `TerminalLogcatTest`。

#### Scenario: 非 UI 用例不启动 Activity

- **WHEN** 用例只经 JNI、`startService` 或文件系统验证行为
- **THEN** 它继承的基类 MUST NOT 拉起 `MainActivity`
- **AND** 原生会话事件 MUST 只由用例自身的 `pollEvent` 消费

#### Scenario: UI 用例只有一条 Activity 规则

- **WHEN** 用例通过 `composeTestRule` 断言界面
- **THEN** 规则链中 MUST 只有一条 Activity 启动规则
- **AND** `TerminalLogcatRule` MUST 位于其外层，使 Activity 启动失败同样携带日志尾部

### Requirement: 读终端 Surface 的用例 MUST 逐轮重取视图

仪器化用例需要从终端 Surface 取像素时，MUST 在每一轮轮询里重新解析视图，
MUST NOT 复用轮询开始时取到的 `SurfaceView` 引用。

系统重建 Activity（主题切换、输入法重排、旋转）后，旧视图的 Surface 已失效，
对着它做像素拷贝只会一直失败，而画面本身并无问题。用例 MUST 把「读回失败」
与「读回成功但颜色不符」分成两路计数并各自进断言信息，否则失败信息指向
错误的根因。

#### Scenario: Activity 重建后仍能读到当前画面

- **WHEN** 轮询期间 Activity 被重建，旧的 `SurfaceView` 引用已失效
- **THEN** 用例 MUST 读到重建后视图上的像素，MUST NOT 因旧引用恒定失败

#### Scenario: 失败信息区分两种形态

- **WHEN** 断言底色不符
- **THEN** 失败信息 MUST 同时给出读回失败次数与命中的最多像素数

### Requirement: 像素断言必须等呈现完成的新帧

仪器化用例把「写进 VT 的内容」与「屏幕上的像素」对照时，MUST 先记下已呈现帧计数，
再写入标记，并等到计数增长且帧内光标落到目标格；MUST NOT 只等帧内光标。

帧内光标在渲染线程取帧阶段发布，取帧到呈现完成之间可能隔着数十到数百毫秒的绘制；
只等光标会让截图早于呈现，慢帧下量到旧画面。计数只在呈现完成后递增，与帧内光标
同时成立才表示内容确已上屏。

#### Scenario: 慢帧下截图不早于呈现

- **WHEN** 写入标记后帧内光标先发布、呈现耗时较长
- **THEN** 用例 MUST 等到已呈现帧计数增长
- **AND** MUST NOT 在计数未增长时截图

#### Scenario: 计数与光标同时成立

- **WHEN** 用例轮询像素断言
- **THEN** 必须同时满足计数增长与帧内光标等于目标格
- **AND** 任一不满足都继续轮询直到超时

### Requirement: 注入真实手势的用例必须把事件投递给目标视图并按实际布局取落点

向终端注入真实手势的仪器化用例，MUST 把 MotionEvent 投递给终端表面本身，MUST NOT
投递给窗口装饰视图（`decorView`）。

落点 MUST 由被测对象的实际布局推出（网格行列数与单元格像素尺寸），MUST NOT 取窗口
几何中心：终端表面之上覆盖着修饰键栏等组合覆盖层，窗口几何中心并不落在终端内容上，
事件会被覆盖层先行命中而永远到不了终端表面。

用例 MUST 先把输入法收起并确认已收起，再取网格与落点：输入法可见时网格与屏幕坐标
不是一一对应关系。

失败信息 MUST 区分「手势没有到达终端」与「到达了但菜单被错误收起」，MUST NOT 让前者
以后者的措辞出现。

#### Scenario: 长按落在终端内容上

- **WHEN** 用例按网格单元格中心取落点并把事件投递给终端表面
- **THEN** 长按 MUST 到达终端表面，MUST NOT 被修饰键栏覆盖层拦截
- **AND** 选区菜单 MUST 出现并留存到松手之后

#### Scenario: 输入法收起后才取落点

- **WHEN** 输入法可见
- **THEN** 用例 MUST 先收起输入法并等到窗口 inset 中输入法确实不可见，再取网格与落点

#### Scenario: 不向装饰视图投递手势

- **WHEN** 用例注入真实手势
- **THEN** 事件 MUST 投递给终端表面，MUST NOT 投递给 `decorView`

### Requirement: 共享 UI 导航夹具必须走语义动作且可重入

共享夹具打开抽屉或设置页 MUST 通过 Compose 语义动作触发对应控件，MUST NOT 依赖
UiDevice 屏幕坐标点击：坐标点击会被输入法、系统弹窗与动画时序吞掉。夹具 MUST
等待目标节点出现后再触发动作，并在目标面板或设置页已显示时直接返回。

#### Scenario: 打开抽屉

- **WHEN** 调用 `openDrawer()`
- **THEN** 夹具 MUST 等待抽屉键节点就绪并执行其语义点击
- **AND** 抽屉 MUST 在超时内展开

#### Scenario: 打开设置页

- **WHEN** 调用 `openSettings()` 且设置页尚未显示
- **THEN** 夹具 MUST 打开抽屉并对设置入口执行语义点击
- **AND** 设置页 MUST 在超时内显示

### Requirement: 带重试的 UI 夹具不得被循环内断言短路

带重试的 UI 打开/导航夹具（等节点出现 → 点击 → 校验结果 → 失败重开）MUST 把
「目标节点暂时查不到」计入重试：循环体内 MUST NOT 对中间节点直接断言——无障碍树
导出滞后时节点缺失的那一轮直接抛出，重试次数形同虚设，红灯措辞落在「节点应出现」
上而根因是量具时序。重试用尽后才 MUST 抛断言，且 MUST 携带最近一轮的层级摘要
（带 resource-id / content-desc 的节点及边界），使失败信息本身可诊断。

#### Scenario: 节点暂时查不到

- **WHEN** 抽屉键或搜索按钮在某一轮暂时查不到
- **THEN** 该轮 MUST 记摘要并进入下一轮重试
- **AND** MUST NOT 在循环体内对该节点直接断言

#### Scenario: 重试用尽

- **WHEN** 所有重试轮次都未等到目标节点
- **THEN** MUST 抛 AssertionError 并携带最近一轮的层级摘要

### Requirement: 改写共享会话状态的用例必须还原

仪器化套件跨用例共用同一个原生会话（同一块网格、同一份 VT 状态）。用例为了稳住
自己的断言而改写会话状态时，MUST 在离开前还原，且还原 MUST NOT 依赖断言成功——
断言失败时同样要执行。

光标可见性最容易漏：像素比对期间要藏起光标（块光标闪烁是逐像素噪声源），却忘了
还原。后继用例靠帧内光标定位起点（退格、组字两条用例），光标一直藏着时起点判据
整段失效，红灯落在后继用例的措辞上，根因却在更早的用例——只跑后继用例即通过，
这正是跨用例污染的指纹。

#### Scenario: 藏光标的用例还原光标

- **WHEN** 用例为像素比对藏起光标（DECTCEM）
- **THEN** 它 MUST 在离开前恢复光标可见
- **AND** 还原 MUST 放在收尾钩子里，断言失败时同样执行
- **AND** 后继用例 MUST 能重新取到帧内光标
- **AND** 还原 MUST 走共享夹具：序列与出口只有一份，多个用例各写一份时一处改动即让污染复发

#### Scenario: 共用清场恢复光标基线

- **WHEN** 用例经共用清场（`cleanUpTerminalState`）准备基线
- **THEN** 清场 MUST 把光标可见性恢复成可见
- **AND** 清场 MUST NOT 依赖前序用例已经还原
- **AND** 清场 MUST 与用例收尾共用同一份光标显示序列

光标可见性是跨用例存活的会话状态，且隐藏光标时 `cursorViewportPacked` 返回 -1：
光标一直藏着，靠光标位置落格的用例整段失效（实测报「标记必须落格于」），
红灯措辞落在后继用例上，根因却在更早的用例。共用清场 MUST 把这条基线一并恢复，
使后继用例不依赖前序用例的卫生。

### Requirement: 测试专用全局开关必须在收尾时撤销

测试专用开关（如原生侧 `setSurfaceLossInjectedForTest` 的 surface 失效注入）改写的
是**进程级**状态，跨用例存活且与具体 View 实例无关。用例打开它之后，MUST 在收尾
钩子里撤销，且撤销 MUST NOT 依赖断言成功——断言失败时同样要执行。

失效注入的后果最重：注入期间原生侧每帧取纹理都失败，宿主要换掉整个 `SurfaceView`
才拿得到新窗口。开关留着，后继用例的 surface 一直判死，红灯落在「必须出现新窗口」
这类措辞上，根因却在上一条用例；只跑后继用例即通过，正是跨用例污染的指纹。

#### Scenario: 失效注入的用例在 finally 里撤销

- **WHEN** 用例调用 `setSurfaceLossInjectedForTest(true)` 制造稳定的无缓冲开孔
- **THEN** 打开 MUST 断言原生接受（返回 true），否则用例量的是另一套状态
- **AND** 撤销 MUST 放在 `finally` 里，断言失败时同样执行
- **AND** 撤销 MUST 忽略自身失败并继续抛原始断言（否则根因被收尾异常盖住）
- **AND** 撤销后 MUST 等到「已有缓冲且遮罩撤下」再结束，避免把带着遮罩的会话交给后继用例

### Requirement: 仪器化用例不得写死界面文案

仪器化用例经 Compose 语义树或 UiAutomator 定位界面元素时，MUST 取应用在设备当前
语言下的文案（由资源读出），MUST NOT 写死中文标签。

本仓界面支持英文（美国）与简体中文（`docs/specification/STYLE.md`「Android」节），
默认资源是英文而中文在 `values-zh-rCN`；模拟器与真机默认语言为英文。写死中文的用例
在默认设备上必然找不到节点，红灯与产品行为无关，且失败信息指向错误的根因。

需要区分「元素不存在」与「文案不匹配」时，MUST 改用 testTag 定位，或改写成不依赖
文案的判据（如「对话框内的每一条都必须是字体库里的族名」）；MUST NOT 以一个产品里
根本不存在的字面量做「不存在」断言——该断言在任何语言下都恒真，等于没有断言。

带占位符的文案（如 `Font applied: %1$s`）MUST 按占位符之前的字面量匹配，MUST NOT
拿含占位符的整串去匹配：运行时该串已被替换成实际族名，整串匹配必然失配。

#### Scenario: 英文设备上仍能定位菜单项

- **WHEN** 用例在英文（美国）设备上打开选择菜单
- **THEN** 它 MUST 经资源取到该语言下的「复制」文案并据此定位
- **AND** MUST NOT 因写死中文而找不到节点

#### Scenario: 不存在性断言必须有判红能力

- **WHEN** 用例断言某个入口不存在
- **THEN** 判据 MUST 能在该入口真的存在时变红
- **AND** MUST NOT 依赖一个产品里不存在的字面量

#### Scenario: 带占位符的文案按字面前缀匹配

- **WHEN** 用例断言「字体已应用：<族名>」这类带占位符的提示
- **THEN** 它 MUST 只匹配占位符之前的字面量

### Requirement: 用例读终端可见内容必须与视口一致

用例经 `Bridge.getVisibleText()` 读终端文本时，读到的 MUST 是**当前可见视口**的那些
行（视口上滚浏览时它跟随视口，含回滚区露出的行），MUST NOT 是活动区的那些行。
两条口径在视口贴底时重合，故上滚浏览才暴露差异：读到的行与屏幕上的行对不上，
「某行是否看得见」的判据随之失真。

用例据可见文本定位某一行并据此操作时（如建立选区），MUST 先把该行的**视口行**换算
成**绝对网格行**再操作（`绝对行 = 视口行 + (回滚长度 - 视口滚动偏移)`，见
`text-selection` 的「选区端点行号是绝对网格行」），MUST NOT 把视口行直接当作绝对行。
把视口行当绝对行会让操作落在回滚区顶部——屏幕上根本看不到，却「操作成功」。

#### Scenario: 上滚后读到的仍是视口行

- **WHEN** 视口上滚 3 行后读可见文本
- **THEN** 读到的第一行 MUST 是屏幕上当前的第一行，MUST NOT 是活动区的第一行

#### Scenario: 视口行先换算再操作

- **WHEN** 用例在可见文本里定位到某一行并按该行建立选区
- **THEN** 选区端点行号 MUST 是该行的绝对网格行
- **AND** 选中内容 MUST 与该行文本一致
