# Spec Delta

## ADDED Requirements

### Requirement: Termux 官方预设跟随最新发布

Termux 官方在线预设 MUST 使用官方 `releases/latest` 发布渠道中与当前架构匹配的引导资产，MUST NOT 在产品代码中固定发布标签。预设与 debug 官方安装入口 MUST 使用同一个地址来源；地址 MUST 使用 HTTPS，且不得引入归档完整性校验。

#### Scenario: 选择 Termux 官方预设

- **WHEN** 用户在受支持的架构上选择 Termux 官方预设
- **THEN** 安装地址指向官方 `releases/latest` 渠道下的对应架构资产，而非某个写死的发布标签

#### Scenario: debug 官方入口与预设一致

- **WHEN** debug 构建通过官方地址入口请求安装
- **THEN** 地址校验与设置页使用同一个预设地址，发布更新不会使两处判断分叉
