# Proposal

## Why

运行期目前会把部分真实原生故障折叠成正常结果：查询返回空值、切换报告成功、接替会话留在不可运行的活动状态；通知轮询在没有会话后仍持续空转。这些行为使故障不可诊断，并破坏 Kotlin 与原生的会话状态一致性。

## What Changes

- 查询只在会话销毁竞态下返回调用点声明的缺省值，其余异常原样上抛；健康检查不得掩盖注册表故障。
- 原生活动会话切换或接替激活失败时，停止并回收失效目标，恢复一个真实可渲染的接替会话或明确的空会话终态。
- 无会话时通知轮询挂起等待会话状态变化，不再固定间隔空调用原生接口。

## Capabilities

### New Capabilities

无。

### Modified Capabilities

- `jni-boundary`: 明确 Kotlin 查询端只允许会话缺失回退，真实故障必须保持异常语义。
- `session-liveness`: 明确原生活动会话切换失败后的回收与接替终态。
- `desktop-notification`: 明确无会话期间通知轮询必须挂起。

## Impact

影响 `Bridge`、`TerminalRuntime`、`DesktopNotificationPump` 及其 JVM 测试，不改变 JNI 导出签名、持久化格式或用户设置。
