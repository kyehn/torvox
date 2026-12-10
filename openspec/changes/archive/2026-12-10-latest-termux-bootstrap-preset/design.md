# Design

## Context

`TermuxBootstrap.downloadUrl` 当前同步供设置页与 `MainActivity` 的 debug 官方入口使用。改成运行时查询 GitHub API 会迫使两条调用链引入异步状态；GitHub 已提供等价的最新的资产重定向，可直接在现有同步边界解决。

实测 `https://github.com/termux/termux-packages/releases/latest/download/bootstrap-aarch64.zip` 返回 302 到当时最新标签，跟随重定向后返回 200 及对应 ZIP。

## Goals / Non-Goals

**Goals:**

- 预设始终由官方最新发布解析对应架构资产。
- 保留同步调用、官方地址白名单和现有下载流程。
- 删除需要人工跟踪的发布标签常量。

**Non-Goals:**

- 不修改 Nix-on-Droid 预设、下载器、安装器或离线安装。
- 不引入 GitHub API JSON 模型、缓存、重试或新依赖。
- 不增加归档摘要或签名校验。

## Decisions

使用 `https://github.com/termux/termux-packages/releases/latest/download/bootstrap-<架构>.zip` 作为唯一预设地址。GitHub 负责把 `latest` 解析到最新发布，OkHttp 继续按现有策略跟随 HTTPS 重定向。

不采用运行时 `api.github.com` 查询：它需要新的协程、错误展示和 debug 白名单异步化，外部行为相同但改动面显著更大。也不采用仅更新固定标签：那只是暂时掩盖持续漂移。

单元测试钉住最新资产 URL 与两种受支持架构，另以 `curl -I` 验证重定向和最终成功响应；不把当时标签写入产品或测试。

## Risks / Trade-offs

- 最新上游发布可能引入不兼容变更 → 这是 DESIGN 已指定的跟随最新策略；安装与真实终端测试直接验证该资产。
- `latest` 重定向依赖 GitHub 可用性 → 下载失败继续经现有结果通道如实呈现，不添加静默旧版本兜底。
