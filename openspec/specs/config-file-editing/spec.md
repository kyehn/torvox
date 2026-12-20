# config-file-editing Specification

## Purpose

设置页经外部文本编辑器修改 `termux.properties` 与 `colors.properties`：目标文件由本应用的 DocumentsProvider 暴露，编辑器只经该文件的内容 URI 访问。

## Requirements

### Requirement: 编辑入口只暴露配置文件的文档 URI

设置页 MUST 为 `termux.properties` 与 `colors.properties` 各提供一个编辑入口，点击后 MUST 以
`Intent.ACTION_EDIT` 打开目标文件：URI MUST 指向本应用 DocumentsProvider 的文档（MIME `text/plain`），
并 MUST 授予目标应用对该 URI 的读写权限，MUST NOT 授予整个家目录。

应用 MUST NOT 内嵌编辑器，MUST NOT 自己写入配置内容——配置内容只由外部编辑器写入。

编辑入口 MUST 打开配置读取方实际使用的那一份文件：`termux.properties` 主路径
`~/.termux/` 存在即编辑主路径，否则编辑次路径 `~/.config/termux/` 中的那一份；
`colors.properties` 只有主路径。两份都不存在时才在主路径创建空文件。
MUST NOT 在已有次路径配置时创建空的主路径文件把它遮蔽。

#### Scenario: 打开外部编辑器

- **WHEN** 用户点击 `termux.properties` 的编辑入口
- **THEN** 系统以 `ACTION_EDIT` 打开该文件的内容 URI，编辑器只拿到这一份文件的读写授权

#### Scenario: 文件不存在时创建空文件

- **WHEN** 主路径与次路径都不存在目标配置文件且用户点击编辑入口
- **THEN** 应用先在主路径创建空文件再打开编辑器；创建失败 MUST 报错并终止，MUST NOT 静默跳过

#### Scenario: 只有次路径有配置

- **WHEN** 用户只在 `~/.config/termux/termux.properties` 写了配置并点击编辑入口
- **THEN** 编辑器打开的是那一份文件，MUST NOT 在主路径创建空文件

#### Scenario: 没有可用编辑器

- **WHEN** 系统没有可处理 `ACTION_EDIT` 的应用
- **THEN** 应用提示无法编辑，MUST NOT 崩溃

### Requirement: 编辑不得越出家目录

编辑入口 MUST 只操作家目录下的两个配置文件（`.termux/` 或 `termux.properties` 的次路径
`.config/termux/`）。家目录、目标目录或目标文件任一为符号链接、或解析后落在家的目录之外时
MUST 拒绝并报错，MUST NOT 跟随链接编辑家目录外的文件。

#### Scenario: 符号链接被拒绝

- **WHEN** 目标配置路径是符号链接
- **THEN** 编辑入口报错并终止，MUST NOT 跟随链接打开家目录外的文件

### Requirement: 编辑后不自动重载

配置文件只在应用启动时读取一次：编辑入口 MUST NOT 在返回前台时重新读取或应用配置，
编辑结果在下次启动时生效。

#### Scenario: 编辑返回后配置保持原值

- **WHEN** 外部编辑器保存文件后回到应用
- **THEN** 应用仍使用启动时读到的配置，编辑结果在下次启动时生效
