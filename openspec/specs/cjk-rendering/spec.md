# cjk-rendering Specification

## Purpose

CJK 字形在终端中的渲染质量与输入链路要求。记录设备取证结论、根因与已验证的实现细节，作为后续渲染/输入工作的参考（置信度低于 docs/specification/DESIGN.md）。

实现细节：字体面、字号、光栅缩放与 CJK 回退顺序均就地作用于活动字体管线，不重建管线；改动生效后经 `native/src/android/ffi.rs` 的 `RenderState::invalidate_glyph_instances` 失效字形实例缓存并请求新帧。`setExtraFontPaths` 只登记枚举路径，不触碰渲染管线。

## Requirements

### Requirement: CJK 回退字体遵循系统 fonts.xml

CJK fallback MUST 遵循 Android fonts.xml：zh-Hans 链首选 `NotoSansCJK-Regular.ttc`
index=2（Noto Sans CJK SC），MUST NOT 回退到 Serif/JP。`FontPipeline::find_cjk_fallback_fonts`
按 fonts.xml 顺序匹配，首个命中即用。匹配 MUST 为纯 `(文件名, ttc_index)` 精确命中，
MUST NOT 使用族名子串启发式或打分排序：族名在不同 ROM 间不稳定，启发式会把
Noto Serif CJK 或 Noto Sans CJK JP 排到 SC 之前。

#### Scenario: 简体中文环境选中 CJK SC

- **WHEN** 系统 locale 为 zh-Hans 且需要 CJK 字形回退
- **THEN** 选中 Noto Sans CJK SC，不使用 Noto Serif 或 Noto Sans CJK JP

#### Scenario: 同名族不靠打分取

- **WHEN** 库内同时存在 Serif 与 Sans 两个 CJK 族且 fonts.xml 先声明 Sans
- **THEN** 命中 Sans 的精确面，不因族名启发式改序

### Requirement: CJK 字形按位图物理像素 1:1 取样

CJK 字形 SHALL 按 atlas 位图物理像素 1:1 采样，MUST NOT 按
`glyph_advance / quad_size` 比率缩放（等宽西文 advance==cell 时比率恒为 1.0，
掩盖了公式错误；CJK quad 与 advance 不等会导致水平拉伸约 1.197x）。

#### Scenario: 中英文混排字形大小协调

- **WHEN** 同一终端同时显示西文与 CJK 字形
- **THEN** CJK 笔画不增粗，中/文/测/试宽度与 FreeType 无 hint 参考一致（比率 1.000）

### Requirement: 多字形簇按物理基线定位并保留单元样式

复杂字素簇整形后的每个叠加字形 MUST 使用上游物理坐标
`x + font_size * x_offset` 与 `y - font_size * y_offset` 定位，MUST NOT 只取
以字号为单位的字面偏移后直接当像素使用。簇整形 MUST 继承单元的粗体与斜体，
整形缓存键 MUST 区分这两个维度，MUST NOT 让粗斜体簇复用常规字面。

#### Scenario: ZWJ 序列的后续分量不叠回起点

- **WHEN** 渲染包含多个非零推进字形的 ZWJ 簇
- **THEN** 后续叠加字形落在前一字形推进之后，而非全部叠在单元起点

#### Scenario: 粗体组合字符保持粗体

- **WHEN** 粗体单元包含多码点字素簇并整形成单一字形
- **THEN** 使用同族粗体字面，不回落为常规字面

### Requirement: IME 提交的 CJK 文本首帧可见

IME commitText 经 TerminalInputEncoder UTF-8 编码、InputBatchBuffer 单线程发送、
bridge.writeToPty 进入 PTY 后，提交的 CJK 文本 MUST 在首帧渲染可见，无需额外点击。
退格按码点 1:1（CJK 一次一个汉字）。

#### Scenario: 拼音提交后立即显示

- **WHEN** 冷启动后一次点击开键盘，经拼音 SPACE 提交“你好”
- **THEN** 终端立即显示“你好”，无需额外点击

### Requirement: 区域回退族按 locale 增补而非冻结

字体库构建时若 locale 尚未到达（Kotlin 侧按会话调用在 `sessionId == 0` 时被丢弃，
spawn 后重放的 locale 晚于库定型），区域回退族 MUST 能在 locale 到达后被补装进
**活动字体库**。实现 MUST 只增补缺失的面而不得重建整个库：`fontdb::ID` 是库内序号，
重建会使主字体 `font_id` 指向另一个面。同一文件已装入时 MUST NOT 重复装入。

CJK 回退层的发现 MUST NOT 依赖 locale 早于字体库构建这一调用顺序。

#### Scenario: locale 晚于字体库构建到达

- **WHEN** 字体库在 locale 为空时已定型（仅主字体与符号族）
- **AND** 随后 `setSystemLocale("zh-CN")` 到达
- **THEN** 区域族被补装，`find_cjk_fallback_fonts` 找到 fonts.xml `zh-Hans` 块声明的面
- **AND** 汉字渲染出真实字形而非 `.notdef`，`CJK_FALLBACK: found` 计数大于零

#### Scenario: 补装幂等

- **WHEN** 同一 locale 重复到达
- **THEN** 库内面数不变，区域族不重复装入

#### Scenario: 非 CJK locale 不补装

- **WHEN** locale 为 `en-US`
- **THEN** 不补装任何 `lang` 族，CJK 回退层保持为空

### Requirement: 系统字体面共享同一份只读映射

`fontdb::Source::File` 的 `with_face_data` 每次调用都会重新 open + mmap 字体文件。
CJK 回退面通常是几十 MB 的 TTC，而字形号解析与光栅化各要取一次面数据；冷字形集中
出现时（整屏 CJK 首次绘制）逐字符重映射会把单帧拖到 24ms，触发慢帧告警。

系统字体目录（`FONT_DIRS`，只读分区）下的面 MUST 在装入后（建库、区域回退补装、
字体族切换三条路径）转为共享映射，使同一查询只剩一次 `Arc` 取值，整库只保留一份
映射。共享 MUST 记录「已共享面数 / 总面数」到 `FONT_LOAD` 日志，便于核对是否覆盖到
最贵的回退面。

用户投放字体 MUST NOT 共享：文件可被覆盖或截断，映射后长度可变。

#### Scenario: 冷字形整屏绘制不再慢帧

- **WHEN** 首次把整屏 CJK 文本写入终端
- **THEN** 字形解析与光栅化 MUST 复用已共享的系统字体映射
- **AND** 单帧实例构建 MUST NOT 因逐字符重映射字体文件而超过慢帧阈值
- **AND** `FONT_LOAD: shared N of M face mappings` 中的 N MUST 覆盖区域回退面

### Requirement: CJK 后备状态按判据上报

设置页展示的 CJK 后备状态 MUST 与渲染器实际取舍同源。

代表字符只是一枚探针（zh/ja 等为「中」、ko 为「가」、非 CJK locale 退到
「中」）：覆盖它不等于覆盖整套 CJK 字符，MUST NOT 把「覆盖了代表字符」夸大成
「支持 CJK」。

缺席原因 MUST 按下列次序判定并分别上报（原生 `CjkFallbackState`）：
系统语言未知 → `SkippedLocaleUnknown`；系统语言不是 CJK →
`SkippedNonCjkLocale`；CJK 语言下主字体覆盖代表字符 →
`SkippedPrimaryCovers`；CJK 语言下主字体不覆盖代表字符且无回退族 →
`None`（缺失，带告警）；装上回退族 → `Fallback`。

#### Scenario: 代表字符未被覆盖时报缺失

- **WHEN** CJK 语言下主字体不覆盖代表字符，且系统 fonts.xml 未提供可用的回退族
- **THEN** 上报 `None`，设置页据此给出告警

### Requirement: CJK 后备提示如实反映状态且只在一处展示

提示文案 MUST 如实反映判据。「按设计跳过」与「确实缺失」 MUST 分开提示：前者是
正常状态（语言回退层按平台语义只对 CJK 语言声明，主字体已覆盖代表字符，
或系统语言尚未知），MUST NOT 报成「未检测到 CJK 备用字体」；后者才是真问题
（该装却没装上），MUST 给出告警。

同一事实 MUST 只有一处展示：CJK 状态行与缺失告警 MUST 同出一处，页面内其他位置
MUST NOT 重复展示同一句告警。

原生尚未上报状态时（应用刚起来、字体信息还没到手），MUST 显示中性文案，MUST NOT
断言「缺失」或「已跳过」——此时两者都还没有结论。

#### Scenario: 主字体覆盖代表字符时提示如何措辞

- **WHEN** CJK 语言下主字体覆盖了本 locale 的 CJK 代表字符（回退层因此不需要装）
- **THEN** 设置页显示「CJK 后备已跳过（主字体已覆盖本语言的代表字符）」，
  MUST NOT 显示「主字体支持 CJK」这类超出判据的断言

#### Scenario: 非 CJK 语言下不得报缺失

- **WHEN** 系统语言不是 CJK（如 `en-US`），无论主字体是否覆盖汉字
- **THEN** 设置页显示「CJK 后备已跳过（系统语言不是 CJK，未装语言回退族）」
  且 MUST NOT 附带「未检测到 CJK 备用字体」的告警

#### Scenario: 系统语言未知时不得报缺失

- **WHEN** 系统语言尚未知
- **THEN** 设置页显示「CJK 后备已跳过（系统语言未知，未装语言回退族）」
  且 MUST NOT 附带告警

#### Scenario: 缺失时给出明确告警

- **WHEN** CJK 语言下主字体不覆盖代表字符，且系统 fonts.xml 未提供可用的回退族
- **THEN** 设置页显示「CJK 后备：无」并附「未检测到 CJK 备用字体」的告警，
  且告警 MUST 说明东亚字符改由全库扫描补齐（可能缺字或更慢）

#### Scenario: 同一句告警只出现一次

- **WHEN** 打开设置页
- **THEN** 「未检测到 CJK 备用字体」这句告警在页面上只出现一处

#### Scenario: 原生尚未上报时不得断言结论

- **WHEN** 原生还没给出 CJK 后备状态
- **THEN** 设置页显示中性文案（如「CJK 后备：尚未上报」），
  MUST NOT 显示「CJK 后备：无」或任何「已跳过」措辞

### Requirement: CJK 回退段判定走 Unicode 文字属性

整形侧 `needs_cjk_fallback` MUST 走 UAX #24 `Script` 属性（`unicode-script`
直接依赖，随 Unicode 版本跟进）判定 Han/Hiragana/Katakana/Hangul/Bopomofo/
Yi/Tangut/Khitan_Small_Script/Nushu，MUST NOT 硬编码码点区间：硬编码漏掉
扩展 G/H 等新区且随版本漂移。兼容符号区（U+3000..U+303F、U+FF00..U+FFEF）
的 `Script` 多为 `Common`，沿用旧区间语义保留。

#### Scenario: 扩展区字符同样挂回退

- **WHEN** 整形文本含扩展 G 区汉字（如 U+3000B）
- **THEN** 该段挂 CJK 回退族，拉丁与空格不挂

### Requirement: 行尾孤立代理项不越界

宽字符宽度判定在行尾遇到孤立高代理项 MUST 有长度守卫，MUST NOT 越界读取下一个码元或将其误配对；孤立代理项按宽度 1 处理。

#### Scenario: 行尾孤立高代理项不越界

- **WHEN** 行尾最后一个码元为无配对低代理项的高代理项
- **THEN** 宽度判定返回 1 且不读取行外内存，不崩溃

### Requirement: 回退链的「面 → 字形号」查表走缓存

字体回退链定位某个码位由哪个面提供时，MUST 走「面 + 码位 → 字形号」缓存，
MUST NOT 每次都重入 `with_face_data` 重建 charmap。合成样式（粗体/斜体）逐帧
重走回退链，查表不缓存则每帧每字都要重新 mmap 字体文件并重建 charmap。

样式面与回退链查的是同一件事（某个面能否解析某个码位），MUST 共用同一份缓存，
MUST NOT 各自维护。

该缓存的失效 MUST NOT 随样式变化：charmap 映射与样式无关。

#### Scenario: 粗体汉字的回退链查表被缓存

- **WHEN** 主字体不覆盖某个汉字，解析经回退链落到回退面，且以粗体请求
- **THEN** 回退面与该码位的查表结果被记入缓存，再次解析不再重建 charmap

#### Scenario: 样式面与回退链共用一份缓存

- **WHEN** 样式面查询与回退链查询都发生过
- **THEN** 两者的条目落在同一个「面 + 码位」缓存里，不存在第二份同键缓存

### Requirement: 「解析不出」的负缓存覆盖合成样式

「库内无面能解析此码位」的负缓存 MUST 对合成样式同样生效。全库扫描的结论
（某个码位能否被解析）与样式无关，合成样式扫不出结果时常规样式同样扫不出。

负缓存 MUST NOT 仅按常规样式写入：否则粗体/斜体文本里的罕见码位每帧都要遍历
fontdb 全部 face 重扫一次全库。

#### Scenario: 粗体的罕见码位只扫一次

- **WHEN** 以粗体请求一个库内无面能解析的码位
- **THEN** 该码位被记入负缓存，再次请求不再触发全库扫描

### Requirement: 字体库内容变化时负缓存必须作废

负缓存的前提是「库内无面能解析此码位」。往库里加面（装入字体文件）当场推翻这个
前提，而负缓存会让全库扫描整条跳过：刚装入的字体提供的字形永远出不来，用户看到的
仍是豆腐块，直到碰巧换一次字号或字体族才恢复。

故任何改变字体库内容的路径 MUST 作废负缓存：换字体、换 locale、换字号经
`clear_identity_caches` 一并清理，装入字体文件 MUST 单独清理。

#### Scenario: 装入字体后负缓存作废

- **WHEN** 某个码位因「库内无面能解析」被记入负缓存，随后装入覆盖该码位的字体文件
- **THEN** 负缓存 MUST 被清空，该码位 MUST NOT 仍因命中负缓存而跳过全库扫描
      （用例 `loading_a_font_file_invalidates_the_unresolvable_negative_cache`）

### Requirement: 装入字体文件时样式面判定必须作废

「某个族有没有真粗/斜面」由 fontdb 查询得出并按 `(面, 粗, 斜)` 缓存。装入字体文件会
给库里加面，可能让装入前的「无匹配面」结论失效；沿用旧结论会让粗体一直在常规面上
合成，真粗面永不生效。

故 `load_font_file` MUST 作废样式面判定缓存，与负缓存同批清理。

#### Scenario: 装入字体后重新判定样式面

- **WHEN** 样式面判定已被缓存，随后装入字体文件
- **THEN** 样式面判定缓存 MUST 被清空
      （用例 `loading_a_font_file_invalidates_the_style_face_verdict`）

### Requirement: 单元宽度取自上游 VT，字形位图宽度不得充当宽度判据

单元宽度（一个单元占几列）MUST 取自上游 VT 的宽度表，经 `CellData.width` 传递
（1 = 常规，2 = 宽）；MUST NOT 由字形位图的墨迹宽度推断。

`GlyphInfo.width`/`height` 是光栅化位图的像素尺寸（取自 swash 的 `Placement`），
与单元宽度无关：同一字体的墨迹宽度随字形而变，不同字体的比值也不同。
CJK 字形按位图物理像素 1:1 取样绘制，位图宽度恰是绘制宽度，把它当作「是否双格宽」
的判据既无判别力，又随宿主字体集漂移。

#### Scenario: 汉字由回退面解析出真实字形

- **WHEN** 主字体不覆盖某个汉字
- **THEN** 该汉字由回退面解析到非零字形号并光栅化出非空位图，而非主字体的 `.notdef`

#### Scenario: 宽字符按上游宽度推进列号

- **WHEN** 一行含双宽字符
- **THEN** 该字符的单元宽度为 2，其后单元的列号跳过这两列

### Requirement: 解析结论缓存的读取不得以样式或回退层为条件

「某个码位由哪个面的哪个字形解析」这一**结论** MUST 与样式无关、与「装没装 CJK
回退层」无关：粗体/斜体是对光栅化后的遮罩做的后处理，用的还是同一个字形号；
回退层只是解析途径之一，而缓存记的是结论。

结论缓存的读取 MUST NOT 挂在 `has_cjk_fallback` 或 `!synthesized` 之类的条件上。
读取条件 MUST 与写入条件一致，否则会出现「结论只写不读」：没装回退层时（设备上
「主字体已覆盖 CJK」即走这条路）全库扫描是唯一出路，扫描结论写进表却不被读，
同一个码位每出现一次就重扫一遍全库——`find_glyph_anywhere` 要遍历 fontdb 全部
face 并逐个 `with_face_data` 重建 charmap，是毫秒级开销。

伪字形 MUST NOT 入缓存，MUST NOT 从缓存命中返回：字形号 0 是 `.notdef`（非空的
空心方框），私用区码位在主字体上多为 `.notdef`。一旦入缓存，「主字体没有这个码位」
就会被当成已解析，整条回退链被跳过。

#### Scenario: 没装回退层时结论仍被复用

- **WHEN** 主字体不覆盖某码位、未装 CJK 回退层，库内其他面能解析它
- **THEN** 第一次解析走全库扫描，第二次解析 MUST 命中结论缓存，
      MUST NOT 再次触发全库扫描

#### Scenario: 粗体文本复用同一结论

- **WHEN** 某码位以常规样式解析过并记入结论缓存，随后以粗体请求
- **THEN** MUST 命中同一结论（字形号相同），MUST NOT 重新走回退链或全库扫描

#### Scenario: 伪字形不被当成已解析

- **WHEN** 主字体对某码位只给出字形号 0
- **THEN** 该码位 MUST NOT 记入结论缓存，后续解析 MUST 继续走回退链或全库扫描

### Requirement: 私用区真字形以 `.notdef` 位图比较判定

主字体对私用区（U+E000–U+F8FF）码位给出非零字形号时，MUST 先把该字形与主字体的
`.notdef` 位图逐像素比较：两者不同即真字形（如 Nerd Font 图标），相同即豆腐块。

- 真字形 MUST 直接采用，MUST NOT 走回退链或全库扫描；结论 MAY 入解析结论缓存
  （字体与字形号相同，粗斜样式在光栅化时另行后处理）。
- 豆腐块 MUST 按伪字形处理，继续回退链与全库扫描；其结论 MUST NOT 入正向缓存。
- `.notdef` 自身无位图（宽或高为 0）时，任何能出图的私用区字形都按真字形处理。

字形号非零不等于真字形：不少字体把整个私用区映射到与 `.notdef` 同形的占位字形。
反之，对每个新出现的私用区码位都扫一遍全库的代价是毫秒级：真机实测一屏 yazi 图标
（Maple Mono NF CN 主字体）因此多花 98ms。

#### Scenario: Nerd Font 图标不触发全库扫描

- **WHEN** 主字体为 Nerd Font，私用区码位的字形位图与 `.notdef` 不同
- **THEN** 首帧 MUST 直接采用主字体字形，MUST NOT 触发 `find_glyph_anywhere`
- **AND** 同一码位再次出现时 MUST 命中解析结论缓存

#### Scenario: 私用区豆腐块仍走回退

- **WHEN** 主字体把某私用区码位映射到与 `.notdef` 同形的字形
- **THEN** 该码位 MUST 继续走回退链与全库扫描，不得被当成真字形直接采用

### Requirement: 字面与度量变更统一失效实例缓存并请求新帧

任何改变字形来源或度量的入口（主字面切换、字号、光栅缩放、CJK 回退顺序）以及改变
主题色的入口 MUST 在改动生效后失效字形实例缓存并请求新帧：实例缓存的 UV 指向旧图集、
行高或旧颜色，混用会导致字形错乱且不会主动重绘。

这些入口 MUST 共用 `RenderState::invalidate_glyph_instances`
（`native/src/android/ffi.rs`）这一实现，MUST NOT 各自复制「清缓存 + 置脏」两步——
复制会使某入口遗漏其中一步，且遗漏处不会产生任何日志。改动是否真的发生由各入口自己的
判据决定（字体面未变、字号未变则不失效），判据 MUST 留在调用点。

#### Scenario: 更换主字体后字形立即正确

- **WHEN** 用户选定字体族或加载字体文件使主字面切换
- **THEN** 实例缓存失效且请求新帧，终端以新字体渲染

### Requirement: VS16 选择 emoji 呈现

含 VS16（U+FE0F）的簇 MUST 挂上 emoji 族整形，MUST NOT 被主字体的单色字形抢占：
变体选择符正是「要求 emoji 呈现」的声明。emoji 族在 Android 上按需补装
（`lang="und-Zsye"` 声明的文件），补装后回退代际推进使旧整形缓存失配。emoji 族 span
MUST 覆盖「基础字符 + VS16」整段，MUST NOT 只覆盖变体选择符本身。

#### Scenario: 带 VS16 的心形走 emoji 字体

- **WHEN** 整形 `❤️`（U+2764 U+FE0F）而宿主/设备有彩色 emoji 字体
- **THEN** 首字形来自 emoji 族，MUST NOT 与 `❤`（无 VS16）的字体相同

### Requirement: 双宽单元内的字形水平居中

双宽单元（`CellData.width` 为 2）的字形位图 MUST 在 2 格盒内水平居中，MUST NOT
贴着字体自带的左边距左对齐：回退字形的位图通常比两格窄，贴左会让字看起来偏左。
位图比盒还宽时 MUST 保留原左边距（居中会把两侧都裁掉）。单宽单元 MUST NOT 受影响。

#### Scenario: 双宽汉字居中

- **WHEN** 宽字符单元的位图窄于两格盒宽
- **THEN** 字形实例的左边距为 `(盒宽 - 位图宽) / 2`，而不是字体自带的 left side bearing

#### Scenario: 单宽字形保持原左边距

- **WHEN** 单宽单元的字符有非零 left side bearing
- **THEN** 字形实例的左边距等于该 bearing，不被居中逻辑改写

### Requirement: 整形字形直查保留逐字形源字符

按字形号直查字形时 MUST 传入该字形在簇内对应的源字符：COLR v1 的平台补充光栅按
**码位**请求。连接符（ZWJ/ZWNJ）、变体选择符与 emoji 肤色修饰符不占字形位，按字形
顺序取第 n 个可见字符；叠加层 MUST 取自己的源字符，MUST NOT 用簇的基础字符冒充
（否则 ZWJ 序列的第二个 emoji 会被第一个顶替入图集缓存）。预热路径 MUST 与发射路径
同口径，MUST NOT 为簇内每个字形都传基础字符毒化图集缓存。无法确定源字符时 MUST 以
NUL 表示未知并保持空图（限频告警），MUST NOT 拿 U+0000 去请求平台光栅，也 MUST NOT
回退到簇的基础字符。图集重建按缓存条目记录的源字符重放，字形 MUST NOT 消失。

#### Scenario: ZWJ/VS16 簇的主体字形带字符

- **WHEN** 一个含 VS16 的簇整形成单个字形并按字形号直查
- **THEN** 得到的字形信息记录的是该簇的第一个可见字符，而不是 NUL

#### Scenario: ZWJ 簇的第二个 emoji 不被基础字符顶替

- **WHEN** 一个 ZWJ 序列整形为多个字形，且第二个字形对应第二个 emoji
- **THEN** 第二个字形直查传入的是第二个 emoji 的字符，不是第一个 emoji 的字符

#### Scenario: 图集重建后彩色字形仍在

- **WHEN** 以真实字符缓存的 COLR v1 字形因图集满触发重建
- **THEN** 重建按记录的字符重新光栅化，字形 MUST NOT 消失
