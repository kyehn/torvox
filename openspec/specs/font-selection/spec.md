# font-selection Specification

## Purpose

终端字体选择的来源与生效链路。字体列表须是 `/system/etc/fonts.xml` 声明的族，
不是硬编码表也不是目录扫描结果；渲染路径只常驻主字体、符号族与区域族三族，完整
族索引仅在设置页按需构建。`files/home/.termux/font.{ttf,ttc,otf}` 存在即默认生效
（不复制不移动），`files/home/.termux/fonts` 目录内字体并入列表。设置项写错时
清除该设置而不是弹一次 toast 掩盖。

## Requirements

### Requirement: 渲染侧字体库只常驻三族

渲染路径的字体库 MUST 只常驻主字体、一个符号族（`fonts.xml` 中既无 `name` 也无
`lang` 的族）与一个区域族（当前 locale 对应的 `lang` 块）。主字体恒为 `fonts.xml`
的 monospace 族：用户 `files/home/.termux/font.{ttf,ttc,otf}` 覆盖经 `setFontFamily`
按需装入生效，`files/home/.termux/fonts` 投放字体只进字体列表、选中时经
`load_family` 装入；两者 MUST NOT 在建库时抢占主字体位置。其余 200 余族是
WebView/UI 用字，渲染永不触及，MUST NOT 常驻加载。

#### Scenario: 库只含三族

- **WHEN** 字体库构建完成
- **THEN** 面数等于 fonts.xml 等宽主字体 + 符号族 + 区域族，不含用户投放字体与
  UI 用字族

#### Scenario: 投放字体不抢占主字体

- **WHEN** `files/home/.termux/fonts` 目录存在字体文件且用户未选择字体
- **THEN** 主字体仍是 fonts.xml 的 monospace 族，应用正常启动不 abort

### Requirement: 渲染字体库只增不删，重复装入必须被挡住

渲染字体库在进程内只有一份，装入的面 MUST 保留到进程结束：`fontdb::ID` 是库内
序号，删除或重建会让选区、缓存与回退链里的全部 id 失效（见 `cjk-rendering` 的
「不得重建整个库」）。因此同一字体文件的重复装入 MUST 被挡住（宿主按路径、大小与
修改时间缓存探测结果，原生按族是否已在库内跳过按需装入），库的增长 MUST 以
「进程内装入过的不同字体文件数」为界，MUST NOT 随会话创建或重复选择同一字族增长。
文件被替换（大小或修改时间变化）时 MUST 重新装入，不得沿用旧面。

#### Scenario: 重复选择同一字体

- **WHEN** 用户先后两次选择同一个字体文件
- **THEN** 字体库的面数不增加，终端使用同一字面

#### Scenario: 字体文件被替换

- **WHEN** 同一路径的字体文件被换成另一个字体（大小或修改时间变化）
- **THEN** 重新装入并按新文件出字

### Requirement: `lang` 标签按逗号切分、去空白并忽略大小写比较

区域族的匹配 MUST 把 `fonts.xml` 的 `lang` 属性按逗号切成独立标签、逐标签去除首尾
空白后与当前 locale 的语言标签做 ASCII 不区分大小写比较，MUST NOT 以整串原样比较。
一个 `lang` 可并列多个标签（`zh-Hans,zh-CN`），OEM 常见逗号后带空格（`ja, ZH-Hans`），
BCP 47 本身不区分大小写；按原样比较会让该区域族被静默跳过，CJK 退化为豆腐块，
日志里没有任何异常可循。

#### Scenario: 并列标签与空格

- **WHEN** `lang` 为 `ja, ZH-Hans`，系统 locale 的语言标签为 `zh-Hans`
- **THEN** 该 `lang` 块 MUST 被选为区域族

#### Scenario: 大小写不同

- **WHEN** `lang` 为 `zh-hans` 而 locale 的语言标签为 `zh-Hans`
- **THEN** 该 `lang` 块 MUST 被选为区域族

#### Scenario: 标签不匹配时不猜

- **WHEN** `lang` 的全部标签都不同于 locale 的语言标签
- **THEN** 区域族为空，MUST NOT 取无关的 `lang` 块顶替

### Requirement: 字体列表仅设置页按需构建

完整字体族索引 MUST 只在显示字体列表时构建并缓存至进程结束：族名存在字体的
name 表里，只有读完 `fonts.xml` 声明的全部文件才能得到。渲染路径 MUST NOT 触发该
枚举——用户选定字体文件（`loadFontFile`）时路径已知，MUST 直接把文件装进渲染字体
库并按族名取用，MUST NOT 为定位这一个族而枚举全部字体文件。索引 MUST 按
`fonts.xml` 文档顺序返回并精确去重，不排序、不归并；
`files/home/.termux/fonts` 投放的字体追加在后。

族索引的构建 MUST NOT 发生在渲染状态锁内：它要读完全部声明字体文件（真机实测
127ms），而渲染线程每帧都要取这把锁，构建期间终端完全冻结。族已在渲染字体库中时
（常驻三族、用户选文件装入的面）MUST NOT 触发该枚举。

#### Scenario: 渲染不触发族枚举

- **WHEN** 只启动终端不做字体设置
- **THEN** 族索引日志 `FONT_INDEX` 不出现

#### Scenario: 装载字体文件不触发族枚举

- **WHEN** 用户选定字体文件（`loadFontFile`）
- **THEN** 族索引 MUST NOT 被构建，该文件 MUST 直接装入渲染字体库并可按族名选中

#### Scenario: 按需构建不改变列表顺序

- **WHEN** 打开字体列表
- **THEN** 前若干项与 `fonts.xml` 的 family 声明顺序一致

#### Scenario: 打开字体列表不冻结终端

- **WHEN** 用户打开字体选择器，族索引尚未构建
- **THEN** 族索引在渲染状态锁外构建，渲染线程 MUST NOT 被阻塞

### Requirement: 用户字体路径只追加不覆盖

`loadFontFile` 把自定义字体登记到渲染器时 MUST 追加到已注册路径，MUST NOT 覆盖
`files/home/.termux/fonts` 目录项——覆盖会使目录内其余字体永久不可选。

#### Scenario: 探测 font.ttf 后目录字体仍在

- **WHEN** 先注册 `files/home/.termux/fonts` 目录再探测 `font.ttf`
- **THEN** 额外路径仍含该目录，目录内字体仍可被选中

### Requirement: 字体列表取自渲染侧字体库

字体列表 MUST 取自渲染侧字体库（Android：`font_db::family_index` 的展示名；宿主
构建：渲染字体库内的等宽族），该库内容即 `/system/etc/fonts.xml` 声明的文件集加
用户投放目录，故列表与渲染侧可选择的字体必然一致。列表 MUST 按 `fonts.xml` 文档顺序
返回、按族名精确去重，MUST NOT 做名称归一（不把 `DroidSans` 与 `Droid Sans` 视为
同一）、不排序、不硬编码字体名，也 MUST NOT 出现「系统默认」「从文件加载」等含糊行。
平台 `SystemFonts.getAvailableFonts()` 不可用于此：它返回 `Set<Font>` 而 SDK 无公开
族名访问器，且未装入渲染库的文件本就无法被选择。字体库为空时 MUST 输出日志并抛
`IllegalStateException` 崩溃退出；`fonts.xml` 缺失或不可解析由 native 侧直接 abort。

族索引是进程级缓存、与渲染状态无关，其列表构造 MUST NOT 持有渲染状态锁。

#### Scenario: 列表与可生效字体一致

- **WHEN** 打开字体选择对话框
- **THEN** 列表中任一 family 都能被 `setFontFamily` 成功应用

#### Scenario: 列表顺序等于 fonts.xml 文档顺序

- **WHEN** 打开字体列表
- **THEN** 顺序与 `fonts.xml` 的 family 声明顺序一致，无排序痕迹

#### Scenario: 字体库为空即崩溃

- **WHEN** 字体库为空
- **THEN** 输出日志并抛 `IllegalStateException`，不返回空列表

### Requirement: font.ttf 存在即默认

`files/home/.termux/font.ttf`（或同名 `.ttc` `.otf`）存在时 MUST 将其探测到的 family
作为生效字体，不复制不移动该文件。探测结果 MUST 按路径 + mtime + 大小缓存，同一文件
只进库一次。

#### Scenario: 复制 font.ttf 后生效

- **WHEN** `font.ttf` 存在
- **THEN** 生效字体为其 family，界面显示一致（`docs/specification/TESTING.md` 设备项）

### Requirement: 用户字体目录

`files/home/.termux/fonts` 目录下的字体文件 MUST 出现在列表中（经 `setExtraFontPaths`
登记 + `list_monospace_fonts` 枚举，无手动判断）；目录内含 `.ttc` 与 `.otf`。

#### Scenario: 目录字体可选

- **WHEN** 该目录存在字体文件
- **THEN** 其 family 可在对话框中被选中并生效

### Requirement: 设置错误重置而非提示

用户设置的 family 经 native `setFontFamily` 返回 false 时 MUST 输出日志并清除该
设置（`SettingsRepository.clearFontFamily`），使会话回落默认；MUST NOT 只弹 toast
掩盖失败。无会话可验证（返回 null）时不做处理。

清除 MUST 只作用于被判定为无效的那个值：MUST NOT 删除与判定依据不同的当前值。
判定依据是读到的那份快照，而快照可能已经过时——用户此刻已选了别的族并落盘，
无条件删除会把用户的新选择一并抹掉，且没有任何提示。

#### Scenario: 无效 family 被清除

- **WHEN** `setFontFamily` native 返回 false
- **THEN** 该设置被清除并回落系统默认

#### Scenario: 无会话时不动设置

- **WHEN** `setFontFamily` 因无会话返回 null
- **THEN** 设置保持原值，不清除也不报错

#### Scenario: 迟到的纠正不抹掉更新的选择

- **WHEN** 依据旧快照判定某个 family 无效，而存储值已被用户改成另一个 family
- **THEN** 当前值保持不变，不清除也不报错

### Requirement: 主字体选择降级梯次

主字体选择 MUST 按序降级：声明的等宽文件按词干精确匹配（分隔符归一，再去空白）→
库内首个**正体面**（`fontdb::Style::Normal` 且 `fontdb::Weight::NORMAL`）且覆盖基本
拉丁的等宽面（charmap 探测 `'m'`，跳过 emoji/符号这类被标记为等宽却无拉丁字形的面）
→ 库内首个覆盖基本拉丁的等宽面 → 库内首个覆盖拉丁的面 → 库内首个可用面。
词干匹配命中族内有多面时 MUST 同样正体优先：命中族内的 Bold/Oblique 面排在
Regular 面之前时，取首面会把默认主字体钉成粗体或斜体。
正体优先 MUST 先于「取首面」生效，MUST NOT 把粗体或斜体面当作默认主字体。每级降级
MUST 输出日志。仅当库内没有任何可用面时，MUST 经 `font_db::fatal` 输出日志并 abort。
`fonts.xml` 缺失、不可解析或未声明等宽族 MUST 保持 abort（DESIGN 不变），
并同样经该唯一出口退出。

#### Scenario: 声明文件被 OEM 改包装

- **WHEN** `fonts.xml` 声明的等宽文件已加载但家族名与词干不匹配
- **THEN** 选择库内首个覆盖拉丁的等宽面并输出警告日志，不 abort

#### Scenario: 库内首个等宽面是粗体或斜体面

- **WHEN** 库内枚举顺序把族内 Bold 或 Oblique 面排在 Regular 面之前
- **THEN** 跳过这些面，选择正体面

#### Scenario: 词干命中族内有多面

- **WHEN** 词干匹配命中的族在库内含多个面，且 Bold 或 Oblique 面排在 Regular 面之前
- **THEN** 选择该族的正体面，不取首个面

正体优先的理由：库内面序由字体目录枚举顺序决定，族内 Bold/Oblique 面可能排在 Regular
之前；主字体面一旦自带斜体，此后所有斜体请求都会被 `resolve_style_face` 判成
「基底面已带斜体」而返回该面字形，斜体整段直立。宿主回退分支同因
（`pipeline/families.rs`），两条路径共用 `font_db::pick_upright_or_first` 取面，
不得各自复写该口径。

#### Scenario: 无拉丁字形的等宽面被跳过

- **WHEN** 库内等宽面不含拉丁字形（如 emoji 字体）
- **THEN** 该面被跳过，选择首个覆盖拉丁的面

#### Scenario: 全库无等宽面

- **WHEN** 放宽装库后库内仍无可用等宽面但至少有一个覆盖拉丁的面
- **THEN** 选择首个覆盖拉丁的面并输出错误日志，终端降级可用

#### Scenario: 库为空

- **WHEN** `fonts.xml` 全量声明文件无一可加载
- **THEN** 经 `font_db::fatal` 输出 `FONT_FATAL` 行并 abort

#### Scenario: fonts.xml 未声明等宽族

- **WHEN** `fonts.xml` 可解析但只含 `lang` 族与无名族
- **THEN** 无主字体候选，经 `font_db::fatal` 输出 `FONT_FATAL` 行并 abort

### Requirement: 声明等宽字体不可用时放宽装库

最小常驻集构建完成后若不含任何等宽面（OEM 声明的等宽文件缺失或损坏），MUST 一次性
放宽装入 `fonts.xml` 全量声明文件（跳过已在库中的文件），并由进程级缓存承载；
健康设备 MUST NOT 进入该分支。

#### Scenario: 声明文件缺失时启动

- **WHEN** `fonts.xml` 声明的等宽文件在所有平台字体目录中都不存在
- **THEN** 装库放宽到全量声明集并输出错误日志，应用正常启动

#### Scenario: 健康设备不放宽

- **WHEN** 声明的等宽文件正常加载
- **THEN** 常驻集保持三族，不出现放宽日志

### Requirement: 原生日志在首个 JNI 调用之前就位

原生日志 MUST 由 `JNI_OnLoad` 安装，使 logger 在任何 JNI 方法之前就位。
Kotlin 侧 MUST NOT 以独立线程异步安装日志：启动数秒内的致命退出会抢在安装之前，
经 `log` 门面的原因全部被静默丢弃，现场只剩无符号 tombstone（真实机启动崩溃即此情形）。
MUST NOT 保留已无用途的日志初始化导出与调用方。

#### Scenario: 启动即致命退出仍留下原因

- **WHEN** 进程启动后立即触发原生致命退出
- **THEN** logcat 中出现该退出写出的错误行，而不只是 tombstone

### Requirement: 字体致命退出单一出口且原因指向真实前提

字体侧所有致命退出 MUST 经 `font_db::fatal(reason) -> !` 唯一出口：以 `FONT_FATAL`
为 target 输出 ERROR 后 `abort`，使同类崩溃一次 grep 即可归因。`reason` MUST 陈述真实
前提，MUST NOT 把「字体文件装入失败」写成 `fonts.xml` 问题。
`font_db::fatal` MUST NOT 依赖 `android` 模块（层方向由 semgrep `no-android-in-render`
守卫），日志安装的时序保证由 `JNI_OnLoad` 承担而非直接写 logcat。

#### Scenario: 库空的原因指向字体文件

- **WHEN** `fonts.xml` 可解析但其声明的字体文件一个都装不进 `fontdb`
- **THEN** 致命原因指向字体文件装入失败，`FONT_FATAL` 行不归因 `fonts.xml`

#### Scenario: 等宽字体只解析一次

- **WHEN** 同一进程内创建管线并随后多次以空族名设置字体
- **THEN** `fonts.xml` 只被读盘解析一次，其结果由进程级缓存承载

### Requirement: 字号上下限按完整 sp→px 系数换算

用户可选字号上界 MUST **只有一处定义**，且 MUST 同时满足两条约束：

1. Termux 像素上限（256px）按完整 sp→像素系数（显示密度 × 系统字体缩放，即推给
   原生 `setRasterScale` 的同一值）换算后按**本项目的调整步长**（`FONT_SIZE_STEP_SP`
   = 1sp）向下取整；
2. 「至少放得下 `MIN_USABLE_COLUMNS` 列」——字号与该列数成反比，按同一个列↔字号
   比例（`fontSizeForColumns`）反推。低于该列数时一条常见命令
   （`ls -la /usr/local/bin`、`systemctl status nginx` 各 21 列）都放不下，
   终端失去可用性。

两条约束取紧者。约束 2 与自适应默认字号（同样列目标）共用同一个列↔字号比例，
两条边界不可能分别漂移；约束 1 在大屏/高密度设备上仍是更紧的那条，MUST 保留。

#### Scenario: 上界不得低于自适应默认值

- **WHEN** 窄屏下按密度算出的上界低于自适应默认字号
- **THEN** 上界 MUST 抬到不小于该默认值，使全新安装的默认字号落在调节条范围之内

上界 MUST 同时不小于自适应默认值：窄屏上约束 2 可能低于
`ADAPTIVE_DEFAULT_MIN_SP`（设该下限正是为了让小屏初始字号仍可读），此时若不抬上界，
全新安装得到的默认字号将落在调节条之外——同一类「范围与实际可设范围不一致」，
只是换到了另一端。

只有约束 1 时，低密度设备的上界可达 256sp 量级——等宽字形宽约 0.6em，256sp 的
单元格宽逾 150px，一屏只剩 3 列。调节条一路拖到的尽头并不可用，正是用户反馈的
「设置条范围过大、与实际可用范围不一致」。Kotlin 侧 MUST NOT 另存一份与原生字号守卫
重复的上界常量——两份魔数漂移时用户拖到的字号会被原生静默丢弃，
表现为「设置条范围与实际可设置范围不一致」。

像素上限换算 MUST 使用完整系数，MUST NOT 只按显示密度：字形的实际光栅尺度即为
`sp × 该系数`，只用密度会在系统「字体大小」> 1 时放行实际超出 Termux 像素上限的
字号。调节条、缩放手势、预览、落盘值应用与设置页展示的像素值 MUST 共用该单一来源。

字号上界的**两个输入**都 MUST 单一来源，MUST NOT 让各调用点自行取值：

- sp→px 系数：全仓从 `TerminalRuntime.spToPxScale` 取；
- 屏幕宽：全仓从 `TerminalRuntime.screenWidthDp`（= `resources.configuration
  .screenWidthDp`）取，MUST NOT 用 `displayMetrics.widthPixels / density` 自算
  ——那是**应用窗口**的物理宽换算，与 `configuration.screenWidthDp` 在系统字体
  缩放、display cutout、多窗口下都给不出同一个值。

公式一致而输入分叉比两份常量更难发现：两边的算式完全相同，偏差只藏在输入里，
实测曾出现五处取值源（Compose `LocalConfiguration`、View 的 `resources`、
`displayMetrics.widthPixels / density` 出现三次），使调节条上界、捏合上界、
自适应默认字号与首次启动落盘值按三四个不同的宽度推导——而它们本该是同一条
列↔字号比例的几种问法。
该系数的钳位区间 MUST 取自原生（MUST NOT 由 Kotlin 另存一份字面量）：它与原生
`setRasterScale` 守卫是同一个事实，两端各写一份时，漂移的后果与字号上界那次同型
——Kotlin 把原生会拒收的系数当作合法值，上界随之用错系数算出。守卫与对外查询
（`getRasterScaleRange`）MUST 共用同一常量，使两端在结构上就是同一区间。

原生字号守卫的上界 MUST 由图集边长推导（字形位图必须放进图集是唯一真实约束），
MUST NOT 是另一份魔数；越界值 MUST 记日志，MUST NOT 静默丢弃。级别取 `warn`
而非 `error`：捏合缩放的 preview 路径以动画帧率调用同一条原生入口，一次越界会刷出
每帧一条 error，把真正的错误日志淹掉。该上界 MUST 在
全系数区间（`coerceSpToPxScale` 允许的区间，即原生导出的那个）内始终不小于可选
上界，否则滑块能划到的字号会被原生拒收，重新出现「范围与实际可设置范围不一致」。原生下界则由
Kotlin 侧的 `FONT_SIZE_MIN_SP` 独占（用户界面层的下限，原生不重复表达）。

#### Scenario: 系统字体放大时上界同步收紧

- **WHEN** 设备显示密度为 2.625 且系统字体缩放由 1.0 改为 1.3（系数 3.412）
- **THEN** 可选字号上界由 96sp 收紧为 74sp，实际像素不超过 Termux 的 256px

#### Scenario: 低密度设备的上界由可用列数决定

- **WHEN** sp→px 系数为 1.0、屏宽 360dp，而 Termux 的 256px 对应 256sp
- **THEN** 可选字号上界为 30sp（360 ÷ (0.6 × 20) 后按步长向下取整），
      调节条末端、捏合末端与落盘值三者给出一致结果；NOT 256sp——该值下一屏
      只剩 3 列，落在可用范围之外

#### Scenario: 原生上界不小于可选上界

- **WHEN** 任意合法 sp→px 系数（原生导出区间的全区间采样）下比较「图集边长 ÷ 光栅缩放」
  与按 Termux 换算出的可选上界
- **THEN** 前者不小于后者，即滑块能划到的每个字号都被原生接受；该不变量 MUST
      按本项目的 1sp 档位网格校验——拿 Termux 自身的 2sp 步长换算上界会少算最顶
      一档，使原生上界缺少一档覆盖

#### Scenario: 钳位区间只有原生一处定义

- **WHEN** 原生调整 `setRasterScale` 的接受区间
- **THEN** Kotlin 的 sp→px 钳位随之改变，无需在第二处改数值；两处各存一份时，
      任何一侧被改动都不会被现有断言察觉

#### Scenario: 原生拒收的字号留痕

- **WHEN** 收到的字号超出「图集边长 ÷ 光栅缩放」
- **THEN** 原生记 `warn` 级日志说明合法区间，而不是无声忽略

#### Scenario: 展示的像素值与真实光栅尺度一致

- **WHEN** 设置页显示「字号：94 SP（约 X px）」
- **THEN** X 等于 94 乘以完整 sp→px 系数，而非仅乘显示密度

#### Scenario: 区间收紧时存量字号就地收敛

- **WHEN** 宽屏上存下的 96sp 在旋转、分屏或系统字体放大后超出新的可选上界
- **THEN** 调节条显示值、设置页展示的像素值与原生渲染值 MUST 都收敛到新上界，
      三者一致；MUST NOT 让拇指停在轨末而读数仍打印 96sp，MUST NOT 在首次触摸时
      才把上界悄悄写回

区间不是常量：它随 `screenWidthDp` 与 sp→px 系数变化，而 Activity 自行处理
`orientation|screenSize|fontScale`（组合不重建，`rememberSaveable` 里的旧值会跨过
一次区间收缩）。Slider 对越界值只钳拇指、不钳读数，首次触摸按指针位置换算出端点
写回——用户只是看了一眼设置，值就被改掉。故存量值 MUST 在**进入调节条时**经同一条
钳位函数收敛，MUST NOT 依赖控件在触摸时替调用方收敛。收敛只作用于展示与生效值，
MUST NOT 回写 DataStore：用户回到宽屏时原值仍然有效。

### Requirement: 上报的单元格尺寸为物理像素

`getFontInfo` 上报的单元格宽高 MUST 是**物理**像素，即单元四边形实际布置所用的尺度
（字体逻辑度量乘光栅缩放），MUST NOT 是未乘缩放的逻辑像素：设置页按「px」显示该值，
两者不同尺度时用户看到的单元格与屏幕上的真实格宽对不上。

#### Scenario: 高密度设备上上报值与布局一致

- **WHEN** 光栅缩放为 3.0（420dpi 一类设备）
- **THEN** 上报的单元格宽高等于 `cell_metrics × 3.0`，而非逻辑度量本身

#### Scenario: 等宽主字体的格宽来自字体自身

- **WHEN** 选中面被当作等宽主字体
- **THEN** 该面全部可打印 ASCII 码位的前进宽度彼此相等，且取整后等于上报的格宽——
      字体表里的 `monospaced` 标注若与实际宽度不符，本条即判红

### Requirement: 主字体度量按字体族与字号缓存一次

主字体的格宽、行高与上/下伸部 MUST 取自同一份缓存：它们在字体族或字号变化时算
一次，此后只读缓存值。渲染热路径 MUST NOT 为读这些度量而逐次开面——每次开面都要
重新解析字体表（实测单次约 6.6µs），而重建一屏实例要读多次上伸部（每条脏带一次），
逐次开面即成为该路径上最大的固定开销。

四项度量 MUST 同源：格宽、行高、上伸与下伸 MUST 出自同一个面的同一份字体表，
MUST NOT 一部分走缓存、一部分现算。

度量不可得时（面缺失、面数据不可读、upem 为 0）MUST 回退到比例值；回退口径 MUST
与缓存路径一致，四项各自按既定比例回退。

#### Scenario: 渲染热路径读度量不再开面

- **WHEN** 重建实例时读取主字体上伸部
- **THEN** 该值来自缓存，MUST NOT 触发开面

#### Scenario: 换字号后度量随之重算

- **WHEN** 字号改变
- **THEN** 缓存的格宽、行高、上伸与下伸按新字号重算

### Requirement: 字形查表按不同字形数而非单元数

发射遍逐单元取字形，同一个字形在一屏里出现几十次。渲染热路径 MUST NOT 为每个
单元都重入字形 LRU 查表（实测 ASCII 10ns、CJK 19ns/次），MUST 走按
（码位, 粗, 斜）键的查表备忘，把一帧的查表次数降到「不同字形数」。

同一字形的图集 UV 归一化 MUST 同样只做一次：UV 只随不同字形数变化，逐单元现算
（每格四次浮点除法）是发射段的一份固定开销，一屏即近八千次除法。图集尺寸 MUST
由字形管线自身持有并作为 UV 归一化的唯一权威——渲染配置 MUST NOT 再并传一份，
两处尺寸一旦分叉，同一个字形在主字形路径与叠加层路径上会贴到不同位置。

备忘 MUST 在下列时机整表作废：图集代际推进（驱逐与重建会搬迁字形，旧 UV 不得
再用）、字面来源变化（换字体族、换 locale、装入字体文件——同一码位可能落到
别的面上）。作废后 MUST 重查，MUST NOT 沿用旧结论。

LRU 的最近使用次序 MUST 仍按帧刷新：每帧每个不同字形刷一次，保住本帧工作集
不被驱逐——只刷「首次见到」的那些字形会让长期在屏的旧字形先被驱逐。

#### Scenario: 一屏重复字形只查一次表

- **WHEN** 一屏里同一个字形出现几十次
- **THEN** 字形 LRU 查表次数按不同字形数计，不按单元数计

#### Scenario: 同一字形的 UV 只归一化一次

- **WHEN** 一屏里同一个字形出现几十次
- **THEN** UV 归一化次数按不同字形数计，不按单元数计

#### Scenario: 图集搬迁后备忘作废

- **WHEN** 图集驱逐字形使代际推进
- **THEN** 备忘整表作废，下一帧重新查表，不沿用旧 UV

#### Scenario: 换字体后不沿用旧字形

- **WHEN** 主字体族改变
- **THEN** 备忘整表作废，同一码位按新字面重新解析

### Requirement: 粗/斜体优先取同族真实面，基底面已具备时不合成

样式字形 MUST 优先取主字体同族的真实粗/斜面出图，只有在没有这样的面时才对基底面
做合成（加粗/倾斜）。判定 MUST 覆盖「查询把基底面自己选回来」这一情形：此时若基底面
自身的字重已达 bold（≥ 700）或样式已非正体，MUST 判定为「已有真实面」并直接用基底面
出图，MUST NOT 再叠一遍合成——基底面已是粗体时叠加合成会让粗体比同屏其他粗体更粗，
已是斜体时会被斜两次。

#### Scenario: 族内另有粗体面时用它出图

- **WHEN** 主字体族含 Regular 与 Bold 两面，网格单元带粗体属性
- **THEN** 字形取自 Bold 面，且不加合成

#### Scenario: 主字体本身是粗体族时不再加粗

- **WHEN** 主字体族里最接近请求的面就是基底面自身，且其字重 ≥ 700
- **THEN** 字形取自该面本身，不加合成——不得出现双粗

#### Scenario: 族内只有正体面时合成

- **WHEN** 主字体族只有 Regular 面，或最接近的面字重 < 700，网格单元带粗体属性
- **THEN** 无真实粗面可用，字形由合成加粗给出

合成样式测试 MUST 以 FreeType 独立渲染同一常规面作为参照，覆盖中英文的常规、合成粗体、
合成斜体与合成粗斜体，并比较位图几何、bearing、墨量与灰度覆盖；MUST NOT 用被测实现
自行生成参照结果。两侧 MUST 使用相同光栅尺寸与 hinting 口径，并覆盖 1:1 开启 hinting 与高密度关闭 hinting 两条生产路径。

#### Scenario: 中英文合成样式与 FreeType 一致

- **WHEN** 以同一 Regular 面在 1:1 与高密度尺度分别渲染 `A` 与 `中` 的四种样式
- **THEN** 两种尺度的位图尺寸与 bearing 都和 FreeType 一致，墨量、灰度误差及墨迹重合度处于光栅器
  边缘差异的限定容差内

### Requirement: 彩色位图必须保留 RGBA

彩色字体 MUST 按 `Source::ColorOutline(0)` → `Source::ColorBitmap(StrikeWith::BestFit)` →
`Source::Outline` 的优先级出图；`fonts.xml` 的 `und-Zsye` 族 MUST 只在实际遇到 emoji 码位时
按需装入，MUST NOT 为不显示 emoji 的会话常驻大型彩色字体。普通字形 MUST 保持单色覆盖率
遮罩，彩色位图 MUST 保留完整 RGBA，MUST NOT 被压成灰度或终端前景色。着色器 MUST 按实例
类型分别执行单色覆盖率混合、COLR 预乘 alpha 合成与 CBDT/CBLC 非预乘 alpha 合成。

回归 MUST 同时覆盖 CPU 图集与真实 GPU 回读：图集内须存在非灰度像素与分数 alpha，GPU
输出同样须保留彩色像素，不能只验证字体查表或实例构建成功。

#### Scenario: 彩色 emoji 经图集与 GPU 后仍为彩色

- **WHEN** 渲染开发环境固定提供的彩色 emoji 字体
- **THEN** 图集保留 RGB 与独立 alpha，真实 GPU 输出仍含非灰度像素；COLR 与 CBDT/CBLC
  均按其 alpha 语义合成，不因重复乘 alpha 而变暗

### Requirement: COLR v1 的平台补充光栅

Swash 不支持的 COLR v1 MUST 经 Android `Typeface`/Skia 补充光栅；该路径只接受单面字体，
TTC 面索引无法指定时 MUST 记录错误，MUST NOT 误选首面。补充光栅只返回单字形的
`width/height/left/top` 与 RGBA，MUST NOT 把整帧或网格搬到 Kotlin。

#### Scenario: COLR v1 经平台补充光栅

- **WHEN** 设备字体声明 COLR v1，Swash 无法产出图像
- **THEN** 平台返回该码点的实际彩色位图与 bearing，随后按非预乘 alpha 进入同一图集与 GPU 管线

### Requirement: 上报实际供出字形的字体

`getFontInfo` MUST 在主字体与 CJK 回退族之外，上报**实际供出过字形的**其余族名
（符号族、区域族等）。判据 MUST 是「该面真的出了一张位图」，MUST NOT 是「回退层里
装着的族」：全库扫描找到的符号族不进回退层，只按回退层上报会让真正参与渲染的字体
全部隐形。已在 CJK 回退行单独列出的族 MUST NOT 在该行重复出现。

上报集合 MUST 与 `cjk_glyph_cache` 同批失效（换主字体族、换系统 locale、换字号）。
换 locale 时 `glyph_cache` 被保留，故缓存命中的字形同样算「实际供出」，其面 MUST
重新登记。

#### Scenario: 全库扫描命中的符号族被上报

- **WHEN** 主字体不含某符号的码位，回退层也不含，该码位由全库扫描解析
- **THEN** 该面所属族出现在「其他被使用字体」中，尽管它从未进入 CJK 回退层

#### Scenario: 主字体与 CJK 回退族不重复上报

- **WHEN** 设置页同时显示主字体、CJK 回退族与其他被使用字体
- **THEN** 任一族名至多出现在其中一行；主字体自身不出现在「其他被使用字体」

#### Scenario: 换 locale 后缓存命中重新登记

- **WHEN** 换系统 locale（上报集合清空而 `glyph_cache` 保留）后再次请求同一码位
- **THEN** 该字形由缓存命中返回，其面仍出现在「其他被使用字体」中

#### Scenario: 换字号后旧结论不残留

- **WHEN** 换字号后尚未渲染任何非主字体字形
- **THEN** 「其他被使用字体」为空，不残留换字号之前供出字形的族

### Requirement: 字体家族与字号提交串行生效

字体家族与字号提交 MUST 共用同一条串行队列，串行执行持久化、原生应用与字体状态
发布；后一次提交 MUST NOT 在前一次原生应用尚未结束时越过它，避免持久化顺序或最终
原生状态与用户操作顺序相反。

该队列 MUST 在调用点同步入队：互斥锁只保证「不并发」，锁按协程实际到达锁的顺序
授予，而每次提交各自启一个 IO 协程时，到达顺序不由用户的操作顺序决定——两次快速
提交会反序落盘，用户先选 20sp 再选 30sp，存下的却是 20sp。

运行期的 `applyFontSettings`、`applySettings` 与建会话后的渲染契约下发 MUST 共用
`renderContractMutex`；字体应用的设置快照与原生逐会话下发 MUST 位于锁内，MUST NOT
绕过该锁与另一份完整契约交错覆盖。

#### Scenario: 家族应用期间提交字号

- **WHEN** 一次字体家族提交仍在执行原生应用，随后用户提交新字号
- **THEN** 字号提交等待家族提交完成后再持久化并应用，不并发交错

#### Scenario: 连续提交按用户操作顺序落盘

- **WHEN** 用户连续提交两个字号且第一次仍在落盘
- **THEN** 第二次提交等待第一次完成后再落盘，落盘顺序与提交顺序一致

#### Scenario: 完整契约下发期间应用字体设置

- **WHEN** 另一次渲染契约下发仍持有 `renderContractMutex`
- **THEN** `applyFontSettings` 等待锁释放后才读取快照并进入 Bridge

### Requirement: 状态发射触发的字体重应用串行且读取最新设置

运行期状态发射触发的已存字族重应用 MUST 与字体提交应用互斥串行，且 MUST 在互斥区内
读取最新持久化字族后再下发：并发重应用若在锁外读到旧值，旧值可能在新值之后到达
Bridge，把用户刚选的字族覆盖回去。

#### Scenario: 重应用期间用户改选字族

- **WHEN** 一次状态发射触发的重应用正在向 Bridge 应用旧字族，用户此时改选了新字族
- **THEN** 新字族的重应用等待前一次完成后再读取并应用新字族，最终 Bridge 上的字族为新值

### Requirement: 字体列表只在真正显示时枚举一次

完整字体列表 MUST 只在字体列表**实际要显示**时（用户打开字体选择对话框的那一刻）
枚举，且进程内 MUST 只跑一轮：枚举要走一遍 JNI 全库族索引与用户投放目录注册，而
`fonts.xml` 与投放目录在进程存活期间不会变。外观项本身只显示当前族，把它挂在该组合
的 `LaunchedEffect` 上会让懒加载列表项每次滚进滚出都重跑一轮。

#### Scenario: 滚出再滚回不重复枚举

- **WHEN** 设置页外观项滚出视口再滚回，期间未打开字体选择对话框
- **THEN** 字体列表不重新枚举

#### Scenario: 打开选择对话框时枚举一次

- **WHEN** 用户首次打开字体选择对话框
- **THEN** 枚举一次并把结果缓存到进程结束

#### Scenario: 并发触发只派发一轮枚举

- **WHEN** 两个并发调用同时到达 `refreshFontList`
- **THEN** 判定已派发的检查与派发 MUST 原子生效
- **AND** MUST NOT 出现两个 job，前者被覆盖后仍运行

### Requirement: 字体来源未变时不得重建字体管线

登记额外字体路径（`setExtraFontPaths`）与装载字体文件（`loadFontFile`）MUST NOT
重建字体管线。渲染常驻字体库不读额外字体路径，重建得到的库与重建前同一份；重建还会
把主字体族复位成 `fonts.xml` 的 monospace 族、把光栅缩放复位成 1.0，用户看到字体与
字号突然改变。字体源确实变化时，MUST 只失效按 UV 缓存的实例并请求重绘，判据 MUST 与
`setFontFamily` 同一口径（字体面变化才失效）。

#### Scenario: 登记字体目录不改变当前主字体

- **WHEN** 会话已选定某个主字体族，随后登记额外字体路径
- **THEN** 主字体族 MUST NOT 变回 `fonts.xml` 的 monospace 族，光栅缩放 MUST NOT 被
      复位

#### Scenario: 装载字体文件后字号不变

- **WHEN** 用户装载字体文件使主字体族改变
- **THEN** 光栅缩放 MUST 保持不变，且渲染器 MUST 丢弃按 UV 缓存的实例并重绘

### Requirement: 字体文件被替换后按族名选中必须用新装入的面

字体库只增不删：同一路径的字体文件被替换后旧面仍在库里。渲染字体库 MUST 记住用户
选定文件时装入并选中的面，按族名选中时 MUST 用该面，MUST NOT 按族名扫库取首个而选回
旧面——用户看到的是「换了字体却不生效」。

#### Scenario: 替换字体文件后选中新面

- **WHEN** 同一路径的字体文件被替换并重新装入，随后按同一族名选中
- **THEN** 选中的面 MUST 是重新装入的那份，MUST NOT 是替换前留在库里的旧面

### Requirement: 选定字体文件的基面取族内常规面

按文件装入字体族时，MUST 记住该文件里**族内常规面**（字重 < 700 且非倾斜）作为基面：
基面是全部无样式文本的出字入口，取到粗/斜面等于让整屏正文按那个样式绘制，而用户只是
选了字体文件。文件里没有常规面时（只有粗体的变体包）MUST 退回首个有族名的面，否则该
文件根本选不中；无族名的面（TTC 无名子集）MUST NOT 作基面。

#### Scenario: 文件里粗体面排在前面

- **WHEN** 选定的字体文件含 Bold 与 Regular 两个面，且 Bold 在前
- **THEN** 基面 MUST 是 Regular 面，正文 MUST NOT 显示为粗体

#### Scenario: 文件里没有常规面

- **WHEN** 选定的字体文件只含 Bold/Black 面
- **THEN** 基面取首个有族名的面，该族仍可被选中

### Requirement: 按族名选中跨文件族时基面同样正体优先

同一族跨多个字体文件（族文件列表来自 `fonts.xml` 文档顺序或用户字体目录的
`read_dir` 顺序，后者不是字典序）时，按族名选中 MUST 在命中该族的面中取正体面
（`fontdb::Style::Normal` 且 `fontdb::Weight::NORMAL`），MUST NOT 取库内首个命中面：
取到 Bold/Oblique 会让整屏无样式正文按那个样式绘制，且 `resolve_style_face` 会把
「基面已带样式」判成真，后续粗/斜体请求不再合成。族内没有正体面时 MUST 退回首个
命中面。字面名 `monospace` 的兜底取面 MUST 同样正体优先。该判定 MUST 覆盖全部
匹配分支（精确族名、分隔符归一与去空白模糊匹配）：任一分支取首个命中面都会重新
引入同一缺陷。

#### Scenario: 族文件顺序把粗体排在前面

- **WHEN** 某族由 `Foo-Bold.ttf` 与 `Foo-Regular.ttf` 两个文件组成，且 Bold 先被装入
- **THEN** 按族名 `Foo` 选中的基面 MUST 是 Regular 面，正文 MUST NOT 显示为粗体

#### Scenario: 族内只有非正体面

- **WHEN** 命中族内只有 Bold/Black 面
- **THEN** 仍取首个命中面，该族可被选中

### Requirement: 族名归一后为空即未找到

按族名匹配时，族名经「分隔符折空格 + 去空白 + 小写」归一后为空的（只有 `-`、`_`、
空白），MUST 判为未找到。归一为空的名字继续参与模糊匹配时 `contains("")` 恒真，会把它
匹配到库内任意字族，使「找不到该族」被报成成功。

#### Scenario: 只有分隔符的族名

- **WHEN** 用族名 `-` 调用 `set_font_family`
- **THEN** MUST 返回失败并记录未找到，MUST NOT 选中任何面

### Requirement: 按需装入族时族文件列表必须在渲染状态锁外解析

族不在渲染字体库中时需要按需装入，其族文件列表来自族索引，解析 MUST 在渲染状态
锁外完成：解析可能触发族索引构建（真机实测 127ms），持锁解析会把渲染线程冻结
同样时长。锁内 MUST 只做「把该族的文件装进渲染字体库」与「选中该族」两件事。

族文件列表的解析 MUST NOT 由渲染管线自行触发：管线住在渲染状态里，它自己解析
就等于在锁内解析。调用方 MUST 先判定族是否已在渲染字体库中，已在库中时 MUST NOT
解析族文件列表。

#### Scenario: 应用已存字体族不冻结终端

- **WHEN** 会话启动时应用一个不在渲染常驻字体库中的已存字体族
- **THEN** 族文件列表在渲染状态锁外解析，渲染线程 MUST NOT 被阻塞

#### Scenario: 常驻族不解析族文件列表

- **WHEN** 选中的族已在渲染字体库中（常驻三族或用户选文件装入的面）
- **THEN** 族文件列表 MUST NOT 被解析，族索引 MUST NOT 被构建

### Requirement: 可设字号落在步长档位网格上

用户可设的字号 MUST 是**档位集合**，而不是连续区间：档位 MUST 由
`FONT_SIZE_MIN_SP`（4sp）起、每档 `FONT_SIZE_STEP_SP`（1sp）构成，并与
`fontSizeMaxSp` 给出的区间上界相交。

调节条、捏合手势、缩放预览、落盘值的生效值与设置页展示 MUST 共用**同一处**收敛
入口，该入口 MUST 同时做区间钳位与档位取整：区间外的值收敛到区间端点，区间内的
非档位值收敛到**最近的档位**。MUST NOT 只钳区间而放过非档位值。

理由是「范围与实际可设范围不一致」的同一条链：非档位值一旦被落盘，滑块读数按
整数打印（显示 18 SP）而实际渲染与落盘的是 17.6sp，展示与生效分家；滑块拇指停在
非档位位置，用户只是触碰一次滑块，控件按指针位置换算出的档位值就被写回，用户
字号被静默改动。

取整 MUST NOT 越过上界：上界本身不是档位时，结果取不高于上界的档位。

#### Scenario: 捏合给出的每一档都在调节条档位网格上

- **WHEN** 以任意基准字号与任意累计缩放因子做捏合换算
- **THEN** 结果落在 4sp 起、步长 1sp 的网格上，且落在调节条区间内

#### Scenario: 捏合末端与调节条末端给出同一个值

- **WHEN** 捏合缩放到区间上界并落定
- **THEN** 落定值等于调节条拖到末端给出的值，且等于落盘后生效的值

#### Scenario: 区间内的非档位值被挪到最近档位

- **WHEN** 存量字号落在区间内但不在档位网格上（如旧版本捏合落下的 17.6sp）
- **THEN** 展示值与生效值同为最近的档位（18sp），三者（滑块读数、原生渲染、
  落盘生效）一致

#### Scenario: 区间内的合法档位不被挪动

- **WHEN** 字号本身就在档位网格上且落在区间内
- **THEN** 收敛后原样返回，不被挪到别的档位

#### Scenario: 取整不越过上界

- **WHEN** 上界不是档位（区间端点落在两档之间）
- **THEN** 收敛结果不高于上界

#### Scenario: 外部字号变化同步到调节条

- **WHEN** 设置页显示期间，字号被清除数据或其他入口改变，或可选上界发生变化
- **THEN** 滑块按最新设置值与区间重新收敛，MUST NOT 停在旧值而与设置和实际渲染分叉；
  拖动预览期间设置值未变时不得借此打断预览

### Requirement: 同一字体文件只装入字体库一次

同一字体文件 MUST 只装入渲染字体库一次。`fonts.xml` 的声明单位是「面」而字体库的
单位是「文件」：一个 TTC 装一次即含其全部面，故 `lang` 块按字重重复声明的多个条目
指向同一份文件，只需装一次。

去重 MUST 按解析后的路径进行：同一份文件被不同族以不同文件名声明时（用户投放字体
与系统字体同名即是一例）也算同一份，MUST NOT 按声明里的文件名进行。

理由是资源与代价都按倍数膨胀：一份 CJK TTC 被 mmap 并解析多次，字体库里多出同族
同字形的重复面，而全库扫描找字形（`find_glyph_anywhere`）逐面重建 charmap，重复面
把这条本就以毫秒计的路径按倍数放大。

#### Scenario: 同一文件只装一次

- **WHEN** `fonts.xml` 的 `lang` 块把同一个字体文件按多个字重重复声明
- **THEN** 该文件在渲染字体库中只装入一次，库内无同源重复面

#### Scenario: 跨族声明的同一文件只装一次

- **WHEN** 主字体族与区域族声明了同一个字体文件
- **THEN** 该文件在渲染字体库中只装入一次

### Requirement: 单元格度量落在整数物理像素

`cell_metrics` 返回的格宽与行高 MUST 使 `尺寸 × raster_scale` 落在整数物理像素上：
布局按物理像素铺列，小数格宽会让第 N 列的采样相位随 N 漂移（字形边缘发虚、相邻格
底色出现接缝）。取整 MUST 在物理尺度上做再除回逻辑尺度，MUST NOT 改动布局、PTY
winsize 与 `fontInfo` 使用的逻辑口径。

#### Scenario: 非整数逻辑格宽按物理像素取整

- **WHEN** 逻辑格宽乘光栅缩放为 13.4 物理像素
- **THEN** `cell_metrics` 返回 13.0 / raster_scale，列起点逐列对齐整物理像素
