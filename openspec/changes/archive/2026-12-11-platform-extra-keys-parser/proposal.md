# Proposal

## Why

`extra-keys` 的手写词法把 JSON 转义退化成“反斜杠后取下一字符”，例如 `\u0041` 被读成 `u0041`；同时不支持 `org.json` 与 Termux 接受的注释、分号和 `=`/`=>` 字段分隔符。继续逐条补齐语法会扩大重复实现。

## What Changes

- 带引号键名与字符串值交由 Android 平台 `JSONTokener` 解码，保留结构错误恢复所需的轻量光标。
- 对齐平台宽松语法：三种注释、分号分隔、`=`/`=>` 字段分隔与空项容错。
- 保持现有逐项/逐 popup 恢复、显式空布局、全空布局回退和类型检查，不新增依赖。

## Capabilities

### New Capabilities

无。

### Modified Capabilities

- `termux-configuration`: `extra-keys` 字符串与分隔词法跟平台宽松 JSON 对齐，同时保留逐项错误恢复。

## Impact

影响 `TermuxProperties.kt` 的键栏光标、现有解析测试和 `termux-configuration` 规范；不改键位语义、UI 或运行时，不新增外部依赖。
