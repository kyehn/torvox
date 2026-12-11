# Tasks

## 1. 查询异常契约

- [x] 1.1 以回归测试复现真实查询故障被改写为空值的问题，收紧查询与健康检查的异常分流，并通过对应测试、完整 JVM 单测、Spotless、Detekt 与 `jni-boundary` 增量规范校验

## 2. 原生活动会话失败终态

- [x] 2.1 以普通切换失败及连续接替失败的回归测试复现活动僵尸条目，复用回收路径并迭代候选，通过针对性测试、完整 JVM 单测、Spotless、Detekt 与 `session-liveness` 增量规范校验

## 3. 无会话通知休眠

- [x] 3.1 以无会话不调用原生接口及新会话自动恢复的回归测试驱动状态流休眠，通过针对性测试、完整 JVM 单测、Spotless、Detekt 与 `desktop-notification` 增量规范校验

## 4. 集成验证

- [ ] 4.1 运行受管全量检查与 `openspec validate --all --strict`，复核差异只包含本变更及既有会话外修改，随后同步规范并归档
