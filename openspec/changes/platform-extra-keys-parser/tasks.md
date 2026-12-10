# Tasks

## 1. 平台字符串解码与宽松分隔

- [ ] 1.1 在 `TermuxPropertiesParserTest` 增加 Unicode 转义、注释、分号与 `=`/`=>` 分隔回归用例，运行该测试类并确认旧实现判红。
- [ ] 1.2 用 `JSONTokener` 解码带引号 token，扩展 insignificant 与分隔符处理，保留对象/popup 恢复；复跑新增与既有解析测试并提交推送。
- [ ] 1.3 同步 `termux-configuration` 现行规范，运行相关单测、detekt、spotless、markdownlint 与 OpenSpec 严格校验，归档变更。
