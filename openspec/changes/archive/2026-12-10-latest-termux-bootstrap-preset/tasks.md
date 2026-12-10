# Tasks

## 1. 最新发布预设

- [x] 1.1 先把 `TermuxBootstrapTest` 改为断言 `releases/latest/download` 资产地址并运行 `:app:testDebugUnitTest --tests terminal.emulator.installer.TermuxBootstrapTest`，确认旧实现判红。
- [x] 1.2 删除发布标签常量并让预设使用最新资产地址，复跑同一单元测试；用 `curl -I` 验证两种架构的 302 目标与最终 200，随后提交推送。
- [x] 1.3 将增量同步到 `openspec/specs/bootstrap-install/spec.md`，运行 `openspec validate --all --strict`、相关安装单测和格式检查，勾选全部任务并归档变更。
