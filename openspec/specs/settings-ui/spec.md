## Purpose

设置界面的信息架构与交互契约：全部设置项在单一纵向滚动列表中按分区连续呈现，不设分类导航、侧边导航栏或子页面，并统一复用共享设置构件、遵循 Material 3 交互与无障碍语义。

## Requirements

### Requirement: 设置界面采用单页纵向滚动

设置界面 MUST 为单页纵向滚动列表，MUST NOT 分页或设置分类子页面。
全部分区 MUST 在同一 `LazyColumn` 内依次呈现，MUST NOT 显示侧边导航栏、
回到底部/顶部按钮，也 MUST NOT 随滚动自动跳转或自动滚动：

- Appearance：字号滑块与字体族选择行。
- Theme：软件主题、日夜切换、终端主题模式与终端主题选择预览。
- Terminal：Shell 启动入口、配置文件编辑、OSC 133 语义提示、Kitty 远程控制。
- Bootstrap：引导 URL 与安装、预设。
- System：日志等级与清除应用数据（清除项 MUST 位于列表末尾并以错误色标识）。

顶部返回按钮 MUST 直接退出设置覆盖层回到终端页。

#### Scenario: 单页直达全部设置

- **WHEN** 用户打开设置界面并纵向滚动
- **THEN** 依次看到 Appearance、Theme、Terminal、Bootstrap、System 五个分区的全部设置项，
      不经过任何分类总览或详情页跳转

#### Scenario: 返回按钮直接退出

- **WHEN** 用户在设置任意滚动位置点击顶部返回按钮
- **THEN** 直接退出设置覆盖层回到终端页

#### Scenario: 无分类导航行或子页

- **WHEN** 审查设置界面
- **THEN** 不存在分类总览行、侧边导航栏、选中分类态、自动滚动跳转或分类详情页

### Requirement: 设置界面使用 ComposePreference 呈现设置行

设置界面 MUST 使用 `me.zhanghai.compose.preference`（ComposePreference）呈现设置行，并通过
`ProvidePreferenceTheme` / `preferenceTheme` 统一分区标题、行内边距、间距与排版；不得另行
重复实现该库已提供的开关行与偏好行外观。

#### Scenario: 设置行通过 ComposePreference 库呈现

- **WHEN** 审查设置界面的设置行实现
- **THEN** 使用 ComposePreference 库，通过 ProvidePreferenceTheme / preferenceTheme 统一样式，
      不另行重复实现开关行与偏好行外观

### Requirement: 设置控件复用共享构件并满足无障碍角色

设置控件 MUST 复用共享构件并满足整行可点击与无障碍角色：

- 开关行 MUST 使用 `SwitchPreference` 实现，整行 `toggleable` 且角色为 `Role.Switch`，开关控件自身不重复响应点击。
- 导航/选择行 MUST 使用共享导航行，整行可点击或可选，标题为主内容，状态摘要为支持内容，不显示独立的重复操作按钮。
- 单选设置（软件主题、字体族、日志等级等）MUST 经单选对话框或单选项列表呈现，选中项 MUST 带 `Role.RadioButton` 与选中语义。
- 字体大小 MUST 使用与原版一致的带刻度滑块（Material 3 `Slider` + 步数刻度，标题与数值同行、滑块整行在下），拖动中只预览、松手提交。
- 软件主题与日志等级 MUST 使用 ComposePreference `ListPreference` 单选行；字体族因需打开时才枚举，保留共享单选对话框。

#### Scenario: 开关行整行切换

- **WHEN** 用户点击开关行的标题区域
- **THEN** 开关切换并只回写该项设置一次

#### Scenario: 软件主题单选对话框

- **WHEN** 用户点击软件主题导航行并选择某个模式
- **THEN** 对话框关闭且只回写所选模式；点击取消 MUST NOT 修改设置

### Requirement: 设置分区采用无卡片扁平分组

设置界面 MUST 采用无卡片扁平分组：同一分区的设置行 MUST 直接排列在页面表面，
不得包入大圆角卡片、嵌套卡片或额外表面容器，也不得用分隔线堆叠。分区之间只通过
留白与分区标题区分，分区标题直接位于页面背景上，子分组 MUST 用紧凑小标题标识。

#### Scenario: 同一分区不出现卡片容器

- **WHEN** 审查设置界面
- **THEN** 同一分区的设置行直接位于页面表面，分区标题直接位于页面背景上，
      不存在卡片背景、未使用的表面容器或分隔线分组，子分组以小标题区分

### Requirement: 设置数值与警告颜色规范

数值读数 MUST 以主色文本直接显示，不得包入胶囊或徽章容器；警告与错误 MUST 使用
主题错误色，不得硬编码颜色。分区标题 MUST 使用强调色 `primary` 与 `titleSmall` 字重分级。
单选对话框中的当前选项 MUST 以 RadioButton 选中态与半粗体文字区分，不附加整行强调色背景。
滑块的禁用态 MUST 使用主题禁用色与 `onSurfaceVariant` 轨道。

#### Scenario: 数值与警告颜色不硬编码

- **WHEN** 审查设置界面的数值、警告与错误呈现
- **THEN** 数值用主色文本直接显示，不入胶囊或徽章；警告与错误用主题错误色，不硬编码颜色；
      分区标题用强调色 `primary` 与 `titleSmall`；单选对话框当前选项以 RadioButton 与半粗体区分；
      滑块禁用态用主题禁用色与 `onSurfaceVariant` 轨道

### Requirement: 设置列表紧凑度与触控高度

设置列表 MUST 保持紧凑：行垂直内边距 10dp、分组间距 8dp、分区标题仅保留小标题留白。
可交互设置行 MUST 至少具备 48dp 触控高度。

#### Scenario: 设置列表紧凑且不牺牲触控目标

- **WHEN** 在窄屏设备上浏览设置列表
- **THEN** 行间距与分区留白保持紧凑，可交互设置行仍满足至少 48dp 触控高度
