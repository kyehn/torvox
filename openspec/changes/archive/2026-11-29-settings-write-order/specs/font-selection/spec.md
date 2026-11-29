## MODIFIED Requirements

### Requirement: 字体家族与字号提交串行生效

字体家族与字号提交 MUST 共用同一条串行队列，串行执行持久化、原生应用与字体状态
发布；后一次提交 MUST NOT 在前一次原生应用尚未结束时越过它，避免持久化顺序或最终
原生状态与用户操作顺序相反。

该队列 MUST 在调用点同步入队：互斥锁只保证「不并发」，锁按协程实际到达锁的顺序
授予，而每次提交各自启一个 IO 协程时，到达顺序不由用户的操作顺序决定——两次快速
提交会反序落盘，用户先选 20sp 再选 30sp，存下的却是 20sp。

运行期的 `applyFontSettings`、`applySettings` 与建会话后的渲染契约下发 MUST 共用
`renderContractMutex`；字体应用的设置快照与原生逐会话下发 MUST 位于锁内，MUST NOT
绕过该锁与另一份完整契约交错覆盖。

#### Scenario: 家族应用期间提交字号

- **WHEN** 一次字体家族提交仍在执行原生应用，随后用户提交新字号
- **THEN** 字号提交等待家族提交完成后再持久化并应用，不并发交错

#### Scenario: 连续提交按用户操作顺序落盘

- **WHEN** 用户连续提交两个字号且第一次仍在落盘
- **THEN** 第二次提交等待第一次完成后再落盘，落盘顺序与提交顺序一致

#### Scenario: 完整契约下发期间应用字体设置

- **WHEN** 另一次渲染契约下发仍持有 `renderContractMutex`
- **THEN** `applyFontSettings` 等待锁释放后才读取快照并进入 Bridge
