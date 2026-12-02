# Tasks

## 1. 修复星面码点的网格列寻址

- [x] 1.1 在 `IsWhitespaceCellTest` 增加 emoji 头格、宽字符尾格、真实空格、后续文字与行尾断言，运行 `:app:testDebugUnitTest --tests terminal.emulator.ui.IsWhitespaceCellTest`，确认旧实现判红。
- [x] 1.2 将 `isWhitespaceCell` 改为 JDK 码点寻址并订正跨语言契约注释，复跑同一用例与 `:app:spotlessCheck :app:detekt`，确认全绿后独立提交并推送。

## 2. 复用上游焦点编码并补齐覆盖

- [ ] 2.1 在焦点测试中以 DECSET 1004 + `FlushAck` 建立确定状态，断言获焦/失焦完整字节；改接 `focus::Event::encode` 并调整定长数组借用，运行 `cargo test terminal::session::tests::focus -- --nocapture`，确认两条事件与未启用门禁全绿。
- [ ] 2.2 更新 `docs/persistence/libghostty.md` 的焦点 API 取舍及 `research-ledger` 的覆盖缺口登记，运行 `openspec validate --all --strict` 与 Markdown 检查，随后独立提交并推送。

## 3. 收敛视口测试夹具

- [ ] 3.1 将两条视口用例的滚动历史准备收敛为模块内共享函数，分别运行 `cargo test absolute_row_text_survives_viewport_scroll -- --nocapture` 与 `cargo test visible_text_follows_scrolled_viewport -- --nocapture`，确认两条行为断言不变。
- [ ] 3.2 复跑生产口径 `jscpd`，确认新增的 18 行命中消失且既有三处天然相似不变，将参数与结果写入代码健康留档后独立提交并推送。

## 4. 集成验证

- [ ] 4.1 运行 `scripts/check.nu`，补跑 `aislop`、生产/全量 `jscpd` 与 Kotlin footgun 扫描；任何失败必须定位并修复，确认没有跳过、忽略或新增未提交改动。

## Workflow follow-up

- 将增量同步到现行规约并归档变更，验证归档结果与最终远端提交。
