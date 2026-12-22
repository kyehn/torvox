# settings-ui Specification

## Purpose

设置界面的信息架构与交互契约：按 Material 3 列表-详情模式组织分类页，统一共享构件与无障碍语义。

## Requirements

### Requirement: 设置界面采用自适应列表-详情结构

设置界面 MUST 以总览列表列出 Appearance、Theme、Terminal、Bootstrap 四个分类页，
并在 System 分区保留日志等级与清除应用数据。总览分类项 MUST 有标题、摘要与前置图标，
点击后进入对应详情页；详情页 MUST 只展示该分类下的设置项。

#### Scenario: 紧凑屏逐级导航

- **WHEN** 屏幕宽度小于 `EXPANDED_SCREEN_WIDTH_DP` 且用户点击总览中的分类行
- **THEN** 界面切换到该分类详情页，顶部返回箭头回总览列表，总览列表此时 MUST NOT 高亮任何分类项

#### Scenario: 宽屏双栏并排

- **WHEN** 屏幕宽度不小于 `EXPANDED_SCREEN_WIDTH_DP`
- **THEN** 左侧总览与右侧当前分类详情并排显示，当前分类行 MUST 带选中语义与高亮底色

#### Scenario: 紧凑屏详情页返回退出设置

- **WHEN** 用户在紧凑屏处于某分类详情页并点击顶部返回箭头
- **THEN** 先返回设置总览；再次点击返回箭头才退出设置覆盖层并回到终端页

### Requirement: 分类内容归属固定

设置项 MUST 归入下列分类，MUST NOT 混排在同一长页中：

- Appearance：字号滑块与字体族选择行。
- Theme：软件主题、日夜切换、终端主题模式与主题选择、主题预览。
- Terminal：OSC 133 语义提示、Kitty 远程控制、Shell 启动入口、配置文件编辑。
- Bootstrap：引导 URL 与安装、预设。
- System：日志等级与清除应用数据（清除项 MUST 位于列表末尾并以错误色标识）。

#### Scenario: 总览不直接展示详情控件

- **WHEN** 审查设置总览页
- **THEN** 总览只展示分类行与 System 分区项，字号滑块、主题选择器等详情控件仅在对应分类页出现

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
