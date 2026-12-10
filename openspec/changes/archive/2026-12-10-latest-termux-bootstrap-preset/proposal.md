# Proposal

## Why

Termux 官方引导预设仍固定在旧发布标签，与 `docs/specification/DESIGN.md` 要求的 `releases/latest` 不一致；版本常量还会随上游发布持续漂移，用户可能长期安装旧引导包。

## What Changes

- Termux 预设改用 GitHub 原生的 `releases/latest/download/bootstrap-<架构>.zip` 地址。
- 删除产品代码中的发布标签常量，设置页与 debug 官方安装入口继续共用同一个 URL 来源。
- 更新 URL 单元测试与外部重定向验证，不引入依赖、异步 UI 或完整性校验。

## Capabilities

### New Capabilities

无。

### Modified Capabilities

- `bootstrap-install`: Termux 官方在线预设必须解析到最新发布的对应架构资产，不再固定发布标签。

## Impact

影响 `TermuxBootstrap.kt`、其单元测试及 `bootstrap-install` 现行规范；下载、安装、离线归档与 Nix-on-Droid 路径不变，不新增依赖。
