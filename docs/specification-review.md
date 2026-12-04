# 规范内容审查与修改建议

本文件审查 `docs/specification/` 的实际内容，不替代规范，也不构成对下列语义修改的授权。
格式、拼写和不改变语义的表述修正已直接落实到规范；本文件只记录需要维护者决策的问题。

## 审查范围与方法

- 完整阅读六份规范，交叉检查构建、配置、Shell、测试、风格和禁止项之间的约束。
- 将构建常量与 `android/app/build.gradle.kts`、`native/Cargo.toml`、`android/gradle.properties` 对照。
- 将配置键和读取行为与 `TermuxPropertiesParser`、`TermuxPropertiesRepository`、`ColorsPropertiesParser` 对照。
- 将 Shell 环境与 `base_env_with_host`、`build_env` 及其真实 PTY 测试对照。
- 将测试要求与设备测试、Rust 基准、Macrobenchmark 和 Nix 中的实际工具对照。
- 检查主分支与 `assets` 分支的基线配置文件，区分手写输入、生成输入和发布产物。

## 优先处理

### 指定字体文件与字形验收未按规范落地

- **规范**：`TESTING.md`「覆盖范围」要求复制 `MapleMonoNormal-NF-CN-Medium.ttf` 到 `.termux/font.ttf`，检查字体设置和字形；同节还声明严格按描述实现，不接受替代方案。
- **实现**：`FontFileOverrideInstrumentedTest.termux_font_file_becomes_primary_font` 实际复制 `/system/fonts/Roboto-Regular.ttf`，断言族名、等宽标志和单元格度量。测试注释明确说明字形 OCR 自动化尚未实现。Nix 字体环境安装的是 `MapleMonoNormal-NF-CN-Regular.ttf`，也不是规范指定的 Medium 文件。
- **影响**：现有测试能证明用户字体文件被应用，但不能证明指定 Medium 字体覆盖正确，也不能证明最终字形像素正确；测试注释中的“覆盖该契约”强于实际证据。
- **建议**：优先补齐原要求：在确定性环境中提供 Medium 文件，测试时复制到目标路径，并增加最终字形像素或 OCR 断言。若产品决定改用 Roboto 和字体度量作为验收，应先明确修改规范中的文件名与验收口径，再调整测试引用；不得只改测试注释来宣称覆盖完成。

## 需要澄清的规则

### 基线配置的输入、产物和采集任务口径不完整

- **规范**：`BUILD.md` 一方面禁止提交构建产物，另一方面要求 `baselineprofile` 文件保存到 `assets` 分支。
- **实现**：`baselineProfile { saveInSrc = true }` 将采集结果写入主分支的 `android/app/src/release/generated/baselineProfiles/`；`android/app/src/main/baselineProfiles/` 另有手写规则，两者由 AGP 合并。`assets` 分支也保存发布用文件，且与主分支同名文件内容不同。差异本身不等于缺陷，但规范未说明各自的来源和同步关系。
- **另一处分歧**：`BaselineProfileGenerator.generate` 是 JUnit 测试且注释明确“全程不断言”，而 `TESTING.md` 要求每个测试都断言具体行为与结果。
- **建议**：明确区分手写规则、生成的构建输入和发布快照，说明哪些允许提交、由何任务生成、如何同步到 `assets` 分支。对采集任务，应声明其不属于正确性测试的例外，或增加非空产物、关键规则存在等采集验收，避免“测试”一词同时覆盖两种口径。

### 禁止条件触发测试的句子缺少明确宾语和边界

- **规范**：`TESTING.md`「运行测试」包含“不得设置某些测试条件触发”，语法不完整。
- **影响**：无法确定它禁止的是条件跳过、按环境选择用例、测试触发器，还是特定构建参数；也无法据此审查实现。
- **建议**：由维护者确认原意后写成可判定规则。若意在禁止选择性执行，可与“不存在跳过”合并，明确禁止通过环境、构建参数或条件注解启用、禁用或跳过既定测试，同时保留命令行按需运行针对性测试的既有要求。

## 确定性与内部约束

### 移动工具版本与“确定性环境”口径冲突

- **规范**：`TESTING.md` 使用 `npx aislop@latest scan` 和不带版本的 `npm install -g jscpd`；`STYLE.md` 要求 GitHub Actions 使用 `@main` 或 `@master`。与此同时，构建和测试环境被描述为确定性的。
- **验证**：当前工作流确实使用移动分支引用；`latest` 和无版本全局安装也不由仓库锁文件固定。
- **影响**：同一代码在不同时间可能使用不同检查器或 Action 代码，失败难以复现；Action 移动引用还会让上游变更无需本仓修改即可进入构建。
- **建议**：明确“确定性”是否只覆盖 Nix 管理的部分。若要求完整可复现，应固定检查器和 Action 版本，优先使用不可变提交，并在更新任务中有意升级；若保留移动引用，应记录这是明确接受的例外，不再笼统宣称整个环境确定。

### 文档禁用 Git 哈希与固定源码链接冲突

- **规范**：`STYLE.md` 禁止在文档中使用 Git 长、短哈希，只有 lock 文件等必要内容例外；`DESIGN.md` 的 Nix-on-Droid 参考链接包含完整提交哈希。
- **问题**：按字面执行会破坏现有固定版本源码链接；但此类链接正是避免上游文件变化后引用漂移的必要手段。
- **建议**：增加“用于固定外部源码版本的 permalink”例外，保留不可变参考链接。若上一项决定用提交固定 Action，也应同时说明工作流中的必要提交 pinning 不受该禁令限制。

## 建议处理顺序

1. 先补齐指定字体与最终字形验收，这项直接影响测试证据。
2. 明确基线配置、采集任务和条件测试语句的口径。
3. 最后统一移动版本、提交 pinning 与文档哈希例外的整体策略，避免分别修改后产生新的冲突。
