# Spec Delta

## ADDED Requirements

### Requirement: extra-keys 宽松 JSON 词法

`extra-keys` 的带引号字符串 MUST 按 Android `JSONTokener` 规则解码，包括 JSON 转义与 Unicode 转义，MUST NOT 简单丢弃反斜杠。布局 MUST 接受平台宽松 JSON 的 `//`、`#`、`/* */` 注释、分号分隔以及对象字段的 `=`/`=>` 分隔。

这些词法能力 MUST NOT 改变既定的逐项错误恢复：坏按键对象只丢该项，坏 popup 对象只丢该 popup；显式 `[]` 仍表示零行，非空输入解析后没有可用键时仍回退默认布局。

#### Scenario: Unicode 转义形成键名

- **WHEN** 键对象使用 `{key:'\u0041',display:'line\nnext'}`
- **THEN** 键名为 `A`，显示文本包含解码后的换行，而不是字面量 `u0041` 与 `n`

#### Scenario: 注释与宽松分隔符混用

- **WHEN** 布局在键项之间使用分号、在对象字段使用 `=` 或 `=>`，并夹杂三种注释
- **THEN** 注释被忽略，其余合法键项照常解析

#### Scenario: 宽松词法不扩大错误范围

- **WHEN** 含合法注释或分号的布局同时含一个语法错误的 popup 对象
- **THEN** 只丢该 popup，主键与同一行的其余键位继续生效
