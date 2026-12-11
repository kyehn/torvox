# Design

## Context

Android 与 Termux 使用的 `JSONTokener` 已提供单双引号、JSON/Unicode 转义、注释和宽松分隔符。当前 `Cursor.readString` 自行处理转义，且没有上述完整语义。

不能把整份文本直接交给 `JSONArray`：现行规范要求缺冒号的按键对象只丢该项、坏 popup 只丢 popup，而平台解析器会拒绝整个数组。`JSONTokener` 也不公开可靠的字符位置，无法在异常后同步到指定对象的闭合符。

## Goals / Non-Goals

**Goals:**

- 字符串转义由平台实现，消除双写词法。
- 保留对象级错误恢复与所有现有布局语义。
- 用少量分隔逻辑补齐平台宽松语法，不新增运行时依赖。

**Non-Goals:**

- 不重写键位动作、宏、样式或 UI。
- 不把整个数组交给 `JSONArray`，不牺牲逐项恢复。
- 不引入 Moshi/kotlinx.serialization 等严格 JSON 层；它们不解决 Termux 宽松语法与恢复位置问题。

## Decisions

保留 `Cursor` 作为结构扫描与恢复位置的唯一来源。`readString` 只扫描到带引号 token 的真实结束位置（正确跳过反斜杠转义），随后把完整 token 交给 `JSONTokener.nextValue()` 解码。裸键名仍按 Termux 字面量读取，不经过数值/布尔类型转换。

`skipWhitespace` 扩展为跳过 JSON insignificant：空白、行注释和块注释；未闭合块注释显式报错。数组与对象接受 `;`，对象字段名后接受 `:`、`=`、`=>`。连续分隔产生的空项记说明并忽略，尾随分隔沿用现有容错。

不采用“有效输入走平台、失败时再跑一份旧解析器”的双实现：它保留全部重复代码并制造两条行为路径。字符串解码只有平台一条实现，结构恢复只有现有光标一条实现。

## Risks / Trade-offs

- 扫描 token 结束位置仍是一小段自实现 → 它只处理引号与反斜杠，不再解释任何转义；Unicode 用例直接验证平台行为。
- JVM 单测里的 `android.jar` 只有空桩，故 `testImplementation` 引入官方 `org.json:json` 提供真实 `JSONTokener`；生产 APK 不打包该依赖，运行时仍用平台实现。
- 宽松语法覆盖面扩大 → 用注释、分号、两种等号分隔、连续分隔和既有错误恢复用例共同限定边界。
