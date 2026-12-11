# Spec Delta

## MODIFIED Requirements

### Requirement: JNI 直连限定在桥接与会话层

Kotlin 代码 MUST NOT 直接引用 `NativeBridge`，除非位于 `terminal.emulator.bridge`、
`terminal.emulator.runtime` 或应用根包。UI MUST 经桥接层暴露的接口访问原生能力。

#### Scenario: UI 直接 import NativeBridge

- **WHEN** `terminal.emulator.ui` 下的文件 import `NativeBridge`
- **THEN** 验证门禁 MUST 失败

#### Scenario: 全局原生查询

- **WHEN** UI 需要原生的全局只读查询（如搜索查询上限）
- **THEN** MUST 调用桥接层提供的接口；原生加载或链接失败 MUST 原样上抛，不得转为空值或缺省值
