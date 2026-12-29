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

### Requirement: 共享设置构件遵循 Material 3 语义

设置控件 MUST 复用共享构件并满足整行可点击与无障碍角色：

- 开关行 MUST 整行 `toggleable` 且角色为 `Role.Switch`，开关控件自身不重复响应点击。
- 导航/选择行 MUST 整行可点击或可选，标题为主内容，状态摘要为支持内容，不显示独立的重复操作按钮。
- 单选设置（软件主题、字体族、日志等级等）MUST 经单选对话框或单选项列表呈现，选中项 MUST 带 `Role.RadioButton` 与选中语义。

#### Scenario: 开关行整行切换

- **WHEN** 用户点击开关行的标题区域
- **THEN** 开关切换并只回写该项设置一次

#### Scenario: 软件主题单选对话框

- **WHEN** 用户点击软件主题导航行并选择某个模式
- **THEN** 对话框关闭且只回写所选模式；点击取消 MUST NOT 修改设置

### Requirement: 设置分区采用卡片容器分组

同一分区的设置行 MUST 聚合在同一大圆角卡片容器（`surfaceContainer`）内，
分区标题位于卡片外；卡片内的子分组 MUST 用紧凑小标题标识而非额外嵌套卡片。
数值读数 MUST 以主题表面容器色胶囊呈现，警告与错误 MUST 使用主题错误色，
不得硬编码颜色。单选对话框中的当前选项 MUST 以 `secondaryContainer` 行底色区分；
滑块读数胶囊使用 `secondaryContainer` / `onSecondaryContainer`，禁用态退回
`surfaceContainerHighest` / `onSurfaceVariant`。窄屏下卡片外边距与行留白 MUST 保持紧凑。

#### Scenario: 同一分区形成一张卡片

- **WHEN** 审查设置界面
- **THEN** 同一分区的设置行位于同一圆角卡片内，分区标题在卡片外，卡片内子分组以小标题区分
