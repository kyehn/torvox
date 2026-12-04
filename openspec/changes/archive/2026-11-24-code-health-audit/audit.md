# 代码健康度审计留档

本留档是 `code-health` 能力的唯一审计落点：重复率、代码规模口径、静态形状扫描、依赖
活跃度四类实测数字与逐处判定都写在此处。最新采样日期 2026-12-04；测量对象是复算当时的
已提交树快照（`git archive HEAD` 展开到独立目录；本次为提交 `62efcf4e`），不含工作区
未提交改动，故结果可复算。
2026-11-24 的首次基线保留在各表对照栏，偏差逐项写明来源。

## 重复率扫描

- 工具：`jscpd` 4.0.5（`npx --yes jscpd@4.0.5`）。
- 参数：`--min-lines 8 --min-tokens 60 --max-lines 100000 --max-size 10mb`（片段少于 8 行或
  60 token 不计；文件超过 100000 行或 10MB 即整file不扫，故上限须显式写高）。
- 范围：生产口径为 `native/src` 与 `android/app/src/main`；全量口径为 `native/src` 与
  `android/app/src`，但排除 devShell 从 `assets` 分支播入、由 AGP 生成的
  `**/generated/baselineProfiles/**`（`.gitignore` 已忽略；两份同内容 20468 行，纳入会把
  全量重复率抬到 12.28%，且是否命中随命令是否经 `nix develop` 波动）。
- 语义：同一语言、同一 token 序列、连续行且长度达标即计为 clone。

| 口径 | sources | lines | tokens | clones | duplicatedLines | 重复率 |
| --- | --- | --- | --- | --- | --- | --- |
| 生产 | 293 | 88915 | 663967 | 2 | 18 | 0.02% |
| 全量 | 579 | 129362 | 984571 | 27 | 261 | 0.20% |

复算日期：2026-12-04，快照为提交 `62efcf4e`（同一组参数、同一条命令）。每次复算对应一棵
已提交树快照，克隆集合与基线逐项对照；`lines`/`tokens` 随代码树变化，偏差逐项写明来源。

2026-11-30 的复算发现并消除了扫描覆盖缺口：`jscpd` 默认 `--max-lines 1000`、
`--max-size 100kb`，超限文件被整file静默跳过（不进 `sources` 计数，也不报解析失败）。
旧参数下生产口径只扫到 276 个源文件，实际有 288 个：被跳过的 12 个生产文件含 3539 行的
`TerminalRuntime.kt`（另超 100KB 字节上限）、1366 行的 `RenderSupervisor.kt`、
1202 行的 `font_db.rs` 与 1009 行的 `pty/tests.rs`。该缺口与本规范「扫描器解析失败即跳过
不得留口子」相悖，故参数补上显式上限并按新参数重建基线；上限取 100000 行 / 10MB，
远高于当前最大文件（3539 行 / 约 130KB），后续出现超限文件时必须提高上限，而不是让
扫描器静默跳过。

- 2026-11-27：六次复算。生产行数 68916 → 69140 → 69202 → 69185 → 68748、全量 104924 →
  105230 → 105296 → 105243 → 104516 的波动来自其间代码树的其他提交；68748 那次的回落来自
  `SecondStageRunner` 及其用例随「删除规范禁止的 postinstall 二阶段执行器」落地而删除
  ——生产少一个文件（−421 行）、测试少一个文件（−192 行），克隆集合一字未变，全量口径重复率
  由 0.24% 升到 0.25% 是分母缩小所致，不是新增克隆。其后生产 68748 → 69027 行、全量
  104516 → 104874 行的增长来自组合簇整形零分配改造、Kitty 图集上限判定、JNI 局部引用释放
  与全仓审查留档，重复率不变；再往后生产 69027 → 69222 行、全量 104874 → 105155 行的增长
  来自去重改造与配套回归测试，全量口径重复率由 0.25% 降到 0.24% 是分母增长所致，不是克隆
  减少。
- 2026-11-28：三次复算。生产 69222 → 69520 行、全量 105155 → 105593 行（源文件 266 → 267、
  530 → 532）；增长来自组合簇零分配改造后的测试补充、字形缓存样式面判据与图集回收改造，
  两口径重复率均不变（0.04% / 0.24%），不是克隆增减。其后生产 69520 → 69814 行、全量
  105593 → 105996 行；该次复算曾出现第 4 处生产口径克隆：新增的剪贴板应答回归用例
  （`android/ffi/render/clipboard.rs` 内两条）各自抄了一份「登记会话 → 产出读事件 → 等应答帧
  落盘」的铺陈，规范口径命中 2 处（13 行与 18 行）。按本规范「同一夹具在两处以上复制时
  MUST 收敛为一处共享实现」，该铺陈已收敛为 `register_read_request`、
  `wait_for_answer_frame`、`remove_session` 三个测试夹具，收敛后生产口径回到 3 处克隆、
  全量口径回到 26 处，重复率 0.04% / 0.24%。再往后生产 69814 → 69849 行、全量 105996 →
  106031 行；该次复算为实例构建入口收敛（`CachedInstances::rebuild` 单入口、删除
  `build_instances_from_cell_data`）、适配器失败原因透传与两处失效文档链接修复。克隆集合仍为
  3 / 26 处，两口径重复率均为 0.04% / 0.24%，与基线逐项一致。
- 2026-11-29：两次复算。生产 69849 → 70659 行、全量 106031 → 107144 行；首次复算一度出现
  第 4 至第 6 处生产口径克隆：会话注册表锁收进 `registry` 模块时新增的
  `render_frame_lock_tests.rs` 与被改写的 `grid_size_query_tests.rs`、
  `query_channel_tests.rs`、`busy_marker_tests.rs` 各自抄了一份「建会话 → 登记注册表 →
  摘除登记」与「占住会话锁 → 断言锁确已被占住」夹具，规范口径命中 3 处（8 至 10 行）。
  按本规范「同一夹具在两处以上复制时 MUST 收敛为一处共享实现」，该夹具已收敛为
  `registry::register_mock_session`、`registry::remove_session` 与
  `registry::occupy_session_lock` 三个测试夹具，各调用点的判据与超时不变；收敛后生产口径
  回到 3 处克隆、全量口径回到 26 处，重复率 0.04% / 0.24%，与基线逐项一致。再次复算在
  OSC 52 读取请求登记表独立成模块、字体目录模块拆分与新帧路径按阶段拆分之后进行，克隆
  集合与首次基线逐项相同，行数增长来自上述改造及其配套用例。再下一次复算在中转复制
  协程取消修复、IME 空提交不消费一次性修饰键、基准热启动修复与新增 semgrep 规则之后
  进行：生产 70659 → 70672 行、全量 107144 → 107191 行（源文件 543 → 544），增长来自
  新增的 IME 用例与启动、基准修复的配套改动；克隆集合仍为首次基线那 3 / 26 处，两口径
  重复率均为 0.04% / 0.24%，与基线逐项一致。
- 2026-11-29：又一次复算。生产 70672 → 70850 行、全量 107191 → 107903 行（源文件 274 →
  276、544 → 553），增长来自设置写入顺序化、配置路径三态探测、字体族纠正性清除的条件删除、
  清除应用数据的删除改为不跟随符号链接（新增 `util/FileDeletion.kt`）与其配套用例。规范口径
  的克隆集合仍是首次基线那 3 处（生产 0.04%）；全量口径新增 1 处命中，是
  `FontManagerTest.kt` 与 `ThemeManagerTest.kt` 的同形 import 段（9 行），判为天然相似
  （理由见下方全量口径判定第 1 类），故全量口径重复率由 0.24% 升到 0.25% 是新增一处
  import 段命中与分母增长共同所致，不是新增真重复。
- 2026-11-30：又一次复算。生产 70850 → 70856 行、全量 107903 → 108037 行（源文件 276 不变、
  553 → 554），增长来自引导 URL 写入并入设置写入队列（含其用例）与会话元数据失败不抹已知
  标题的修复。规范口径的克隆集合仍是首次基线那 3 处（生产 0.04%）；全量口径回到 27 处：
  新增用例一度抄了一份清除用例的 ViewModel 搭建（jscpd 命中 1 处 20 行克隆），已收敛为
  一处共享搭建，复扫后该命中消失，全量口径重复率维持 0.25%。
- 2026-11-30：再一次复算。生产 70856 → 70969 行、全量 108037 → 108258 行（源文件 276 不变、
  554 → 555），增长来自引导安装的 staging 清理复用共享删除实现、安装用的引导 URL 只认仓库的
  待写编辑（含其用例）与构建剥离调试级日志的配套改动。规范口径的克隆集合仍是首次基线那
  3 处（生产 0.04%）；全量口径维持 27 处，重复率由 0.25% 降到 0.24% 是分母增长所致，不是
  克隆减少。
- 2026-11-30：再一次复算（显式上限消除扫描覆盖缺口后）。生产 70969 → 87769 行、全量
  108258 → 127750 行（源文件 276 → 288、555 → 568），增长来自此前被默认上限静默跳过的
  12 个生产文件与 1 个测试文件被真正扫入（其间代码树的净变动为数十行），不是重复实现
  增多。新参数下克隆一度为生产 6 处、全量 30 处：新暴露的 3 处生产口径命中
  （`frame.rs` 两处会话注册与单格帧构造、`grid_text.rs` 一处滚轮上报夹具）与严格口径
  暴露的 `pty/tests.rs` 四处夹具（shebang 临时文件、宿主 PATH、shell 输出、读取轮询）按
  「同一夹具在两处以上复制时 MUST 收敛为一处共享实现」收敛为共享实现，收敛后生产口径
  回到 3 处、全量回到 27 处，重复率 0.03% / 0.21%。
- 2026-11-30：再一次复算。生产 87769 → 87790 行、全量 127750 → 127896 行（生产口径源
  文件 288 个不变、全量口径 568 → 569 个），规范口径克隆集合仍是那 3 处、重复率 0.03%；
  全量口径 27 → 28 处，新增的一处是 `ClearAppDataOrderingTest.kt` 与
  `SettingsReadThreadTest.kt` 的同形 import 段（9 行），与其余 import 样板同类（判定见下），
  不是新增真重复。该用例一度还抄了一份被测 ViewModel 的搭建（12 行），按「同一夹具在两处
  以上复制时 MUST 收敛为一处共享实现」收敛为共享夹具 `createViewModelWithSettings`，收敛后
  该命中消失，全量口径维持 28 处；行数增长来自设置读取改由 IO 线程发起的配套用例与删除
  工作目录消费链后各用例的整形。
- 2026-12-01：再一次复算。生产 87790 → 87839 行、全量 127896 → 127965 行（生产口径源
  文件 288 个、全量口径 569 个，均不变），增长来自单字母与缩写变量改为完整描述性名称的
  改名（Rust 侧 37 个文件、Kotlin 侧 17 个文件，净增行数来自改名后拆行）。克隆集合一字未变：
  生产口径仍是那 3 处、全量仍是 28 处，两口径重复率 0.03% / 0.21% 与基线一致，不是克隆
  增减。严格口径（5 行 / 40 token）复扫仍为 232 个源文件、69363 行、503315 token、50 处克隆、
  330 行、0.48%。
- 2026-12-02：在干净 `HEAD` 归档快照上按同一参数复算。生产口径 289 个源文件、88083 行、
  654553 token、3 处克隆 / 30 行 / 0.03%；此前两条视口用例新增的 18 行重复铺陈已收敛为
  `scrolled_terminal`，该命中消失。剩余三处仍为下述两处 Kotlin import 段与一处矢量图几何，
  集合未变。焦点编码改用上游 API 未引入新的重复命中。
- 2026-12-02 完整门禁后的最终复算：生产口径 289 个源文件、88133 行、654873 token、
  3 处克隆 / 30 行 / 0.03%；全量口径 571 个源文件、128512 行、974100 token、27 处克隆 /
  262 行 / 0.20%。与本次审查初扫相比，唯一移除的克隆是上述 18 行视口夹具；全量新增的
  一个源文件是 `MouseGestureButtonTest.kt`，其余克隆集合逐项相同。`aislop` 为 100 分、
  0 error、0 warning、125 个受支持文件；Kotlin footgun 仍只有既有的 9 个 `look` 形状。
- 2026-12-04：在提交 `62efcf4e` 的干净快照上按同一参数复算，并与上次留档对应的提交
  `06dc0b01` 同参数复扫逐项对照。生产口径 293 个源文件、88915 行、663967 token、2 处克隆 /
  18 行 / 0.02%；全量口径 579 个源文件、129362 行、984571 token、27 处克隆 / 261 行 /
  0.20%。相对 `06dc0b01`，生产与全量口径唯一移除的命中都是 `launcher_monochrome.xml` 与
  `logo_art.xml` 的矢量几何（13 行）：`5022a707` 把单色图标改为 `<layer-list>` 引用共享
  素材后，单色版不再自带一份路径数据。全量口径唯一新增的命中是
  `LauncherAdaptiveIconRobolectricTest.kt` 与 `SplashIconRobolectricTest.kt` 的同形 import
  段加 Robolectric 注解（12 行），属下述第 1 类天然相似；其余命中集合逐项不变，行数净差
  −1 即这两处 13 → 12 行，外加一处命中起止行平移。生产口径剩余两处仍是下述 Kotlin 界面
  样板。

生产口径两处命中的判定：

1. `SettingsBootstrapSection.kt` 与 `SettingsShellSection.kt` 的同形包声明与 import 段。
   两个界面文件各自按需 import 同一组 Compose 与项目符号，合并只能靠通配导入或门面对象，
   换来的是可读性与静态检查退化，违 `STYLE.md` 的一次性抽象禁令。
2. `SettingsAppearanceSection.kt` 与 `SettingsLogLevelSection.kt` 的同形 import 段，理由同上。

原第三处命中（`launcher_monochrome.xml` 与 `logo_art.xml` 的矢量几何）已因 `5022a707`
改为共享素材引用而消失；同一几何现在只在严格口径下以 `ic_launcher_background.xml` 与
`logo_art.xml` 的 `<vector>` 头重合出现。

全量口径比生产口径多出的 25 处命中，判定为：

- 24 处是跨文件的同形包声明与 import 段。其中 23 处在测试文件之间，1 处
  （`SettingsDataStoreProvider.kt` 与 `SettingsRepositoryTest.kt`）一端是生产文件的头部、
  另一端是测试文件的同形头部；`HardKeyboardMultipleArrivalTest.kt` 与
  `StickyCtrlInterruptInstrumentedTest.kt`、`RenderPauseSemanticsTest.kt` 与
  `VtCorrectnessInstrumentedTest.kt` 两组的片段尾部各带本用例自己的说明注释，被判为同一
  类 import 样板。此前的两处新增分别是 `FontManagerTest.kt` 与 `ThemeManagerTest.kt` 的同形
  import 段（9 行）与 `ClearAppDataOrderingTest.kt` 与 `SettingsReadThreadTest.kt` 的同形
  import 段（9 行）：各文件各自按需 import 同一组 JUnit 与被测类，合并同样只得到只为转发
  符号的中间层。2026-12-04 复算时该类为 24 处，`06dc0b01` 之后新增的是
  `LauncherAdaptiveIconRobolectricTest.kt` 与 `SplashIconRobolectricTest.kt` 的同形 import
  段加 Robolectric 注解（12 行）：两个用例共用同一组运行器与图形模式注解，注解参数还
  决定各自的像素语义，合并成自定义注解或门面只会把用例前提藏起来。
- 1 处是 `TermuxPropertiesParserTest.kt` 内两段结构相同的测试数据（坏对象只丢一项与相邻
  用例的同形断言段）。两用例断言的键不同，抽公共夹具会掩盖各自的不变量。

结论：首次基线时生产口径无真重复，未做代码改动。当前生产口径是上述 2 处判定为天然相似的
命中，重复率由 0.03% 降到 0.02% 是分母增长与图标改造移除一处命中共同所致，不是新增克隆。
全量口径当前 27 处中新增的 `LauncherAdaptiveIconRobolectricTest` 与
`SplashIconRobolectricTest` 同形 import 段同样不构成真重复。显式上限后的复算暴露出的
3 处生产口径真重复已按上述要求收敛（见下方「本次按该口径判定为真重复并已收敛的命中」）。

复算期间曾出现第 4 处生产口径克隆：`native/src/terminal/pty/tests.rs` 内
`chdir_changes_working_directory` 与 `missing_working_directory_falls_back_to_root`
两处用例各自抄了一份「建 `ShellEnv` → 起 shell → 非阻塞主端 → 写命令」夹具。
按本规范「同一夹具在两处以上复制时 MUST 收敛为一处共享实现」，该夹具已收敛为
`spawn_shell_and_write`（工作目录生效、工作目录缺失回退、PATH 前缀三处共用），
调用点各自的断言强度不变；收敛后生产口径回到 3 处克隆，全量口径回到 26 处。

### 严格口径复扫（min-lines 5 / min-tokens 40）

规范口径只报 8 行 / 60 token 以上的片段，短片段里的真重复会漏过。故另用一组更严的
参数复扫一遍，专门找规范口径看不到的短重复；两组参数不同，结果不直接比较。

- 工具与参数：`jscpd` 4.0.5，`--min-lines 5 --min-tokens 40 --max-lines 100000 --max-size 10mb`，
  范围为 `native/src` 与 `android/app/src/main`，并排除测试专用文件（`tests/` 目录、
  `*_tests.rs`、`*Test.kt`）。
- 结果：233 个源文件、69436 行、503782 token，50 处命中，其中 42 处触及生产文件（41 处两侧均为生产代码、1 处一侧生产一侧测试），
  8 处两侧均为测试代码（测试夹具、断言样板与仅测试使用的计数器）。
  相对 2026-11-28 的同参数复扫，新增的一处是 `android/ffi/render/kitty_cache/tests.rs` 内
  两个用例各自的缓存构造段（6 行），其余命中集合不变，即上述逐类判定沿用不变。
  2026-11-29 的又一次复扫相对同日上一次：原先 `DocumentMutations.kt` 与
  `DocumentQueries.kt` 之间那处 6 行的 import 段命中消失，改为 `util/FileDeletion.kt`
  的 import 段与这两个文件各命中一处（同一段 import 现在出现在三个文件里）。三处都属
  第 1 类的 import 段样板，判定不变。
  2026-11-30 的两次复扫命中集合与集合规模（53 处）逐项不变，`util/FileDeletion.kt` 与两个
  文档提供者文件的 import 段命中仍在，第 1 类判定沿用不变。显式上限后的再一次复扫为
  50 处：新增可见的命中来自此前被跳过的 `frame.rs` 与 `pty/tests.rs`，其中 4 处真重复已
  收敛为共享夹具；收敛后残留 1 处是 `pty/tests.rs` 内两个 shebang 用例对同一共享夹具的
  同形调用（输入与不变式不同：NUL 截断 vs 空白裁剪），判为天然相似。
  2026-12-04 在提交 `62efcf4e` 的干净快照上复扫：237 个源文件、69665 行、506744 token、
  50 处命中 / 324 行 / 0.47%。与上次留档对应的提交 `06dc0b01` 同参数复扫逐项对照，唯一
  新增的命中是 `ic_launcher_background.xml` 与 `logo_art.xml` 的 `<vector>` 头与 `<path>`
  起首（7 行），唯一移除的是 `launcher_monochrome.xml` 与 `logo_art.xml` 的矢量几何
  （13 行），两者都是 `5022a707` 图标改造的直接结果；`internal/mod.rs` 的一处命中仅行号
  平移 3 行，其余命中集合不变。行数净减 6 即 13 → 7 行。

触及生产文件的 42 处逐类判定：

1. Kotlin 的包声明与 import 段（14 处）：各文件按需 import 同一组 Compose 与项目符号，
   合并只能靠通配导入或门面对象，换来的是可读性与静态检查退化，违 `STYLE.md` 的一次性
   抽象禁令。判为天然相似。
2. Android 资源（4 处）：`ic_launcher_background.xml` 与 `logo_art.xml` 的 `<vector>` 头与
   `<path>` 起首、`ic_launcher.xml` 与 `ic_launcher_round.xml` 的启动器别名、
   `data_extraction_rules.xml` 内两段同形排除规则、`values/strings.xml` 与
   `values-zh-rCN/strings.xml` 的 `<!-- Advanced -->` 注释与两个未翻译 string
   （`bootstrap_url_label`、`bootstrap_url_placeholder`）。drawable 不支持跨文件引用
   几何，资源别名必须自带同一份声明；两 locale 的 string 名称集合一致（各 108 个），其中
   9 个名称取值相同（品牌名、引导 URL、字节单位与 `session_index` 格式串），翻译文件必须
   保留同值条目。判为天然相似。
3. JNI 导出签名（9 处）：导出函数名由 `Java_terminal_emulator_bridge_NativeBridge_<方法名>`
   固定，参数表由 Kotlin 的 `NativeBridge` 声明决定，签名形状不可合并；各导出的函数体
   已共享同一实现（会话标量查询、终端标志读取、批量字符串查询、单会话查询）。判为 ABI
   固定。
4. 转发函数的参数表（4 处）：`public_api/encoding.rs` 的公开入口与通道外置版、
   `public_api/construction.rs` 的构造器链（`new_with_frame_wake` 与
   `new_with_frame_wake_and_temp_dir` 逐项相同只多一个临时目录参数）、
   `internal/rendering.rs` 的薄封装与被转发者。参数表与被转发者逐项相同正是转发的
   前提，打包成结构体要改的是调用链而不是重复本身。判为转发形状。
5. VT 核心命令函数的参数表（3 处）：`internal/run.rs`、`internal/dispatch.rs`、
   `internal/commands.rs` 成组传递「配置 + 终端 + 抽取器 + 状态」。打包成上下文结构体
   需改动 VT 线程的全部命令路径，并把「每个函数只拿自己用得到的状态」变成一个共享可变
   别名——判据不变而可读性与借用检查都变差。判为转发形状。
6. wgpu 纹理回读样板（1 处）：`render/context/cover.rs` 的生产实现与
   `render/pass/tests.rs` 的用例各自写一份 `copy_texture_to_buffer` 参数。生产侧是真实
   实现，测试侧是 API 形状，合并需跨模块暴露内部细节。判为天然相似。
7. 轮询等待变体（1 处）：`render/context/poll.rs` 的 `poll_device_wait` 带
   `#[cfg(test)]`，只供测试脚手架使用，其体与生产侧的 `poll_device_now` 同形；生产侧不
   编译该函数，测试侧又要与生产侧保持同一调用形状，合并会迫使生产路径接受只在测试里
   成立的等待语义。判为天然相似。
8. 单元构建入口的长参数表（1 处）：`render/cell_builder.rs` 内两个构建入口的形参表逐项
   相同。形参各自对应构建单元实例所需的不同状态，打包成上下文结构体要改的是调用链而不是
   重复本身。判为转发形状。

两侧均为测试代码的 8 处落在测试夹具与断言样板（`android/ffi/render/kitty_cache/tests.rs`、
`internal/input_filter/tests.rs`、`native/src/terminal/pty/tests.rs`、
`render/font/font_db/tests.rs`、`render/context/tests.rs`、`render/pass/tests.rs`、
`native/src/terminal/test_helpers.rs`）
与仅测试使用的同形代码上：`internal/mod.rs` 的 `#[cfg(test)]` 计数器
（`CacheStats::take` 与 `BatchStats::take`）、`notification_queue.rs` 与
`render/font/shaping.rs` 的 `#[cfg(test)]` 用例、`terminal/output_processor.rs` 的四个
OSC 透传用例。各自的断言对象不同（缓存计划、复用行数与批条数、通知队列去重、整形键构造、
OSC 52 与 OSC 7/8 透传），抽公共夹具会掩盖各自的不变量。判为天然相似。其中
`pty/tests.rs` 内两个 shebang 用例对 `read_shebang_script` 的同形调用（7 行）同属此类：
夹具已收敛为一份，残留的是调用形状，且两用例断言的不变式不同（NUL 截断 vs 空白裁剪）。

本次按该口径判定为真重复并已收敛的命中（收敛后复扫不再命中）：

- 慢帧诊断的 60ms 警告分级（`render/pass/frame.rs` 与 `android/ffi/render/frame.rs`）：
  收敛为 `slow_log::slow_frame_log_level`，级别判定为纯函数，用例无需安装 logger。
- 会话标量查询（`android/ffi/state.rs` 的网格尺寸、VT 忙时长、PTY 投递忙时长）：
  收敛为 `session_scalar`，「会话未知即默认值」只剩一处口径。
- PTY spawn 的参数装配（`terminal/pty.rs`）：linker 路径、argv 收尾与含 NUL 的文本转换
  收敛为 `linker_path`、`push_shell_arguments` 与 `cstring_without_null`。
- 队列溢出裁剪（`terminal/session/output.rs` 的剪贴板读取请求与 VT 应答）：收敛为一个
  泛型实现。
- 手柄拖动结果落点（`ui/HandleDragController.kt` 的快速路径与常规路径）：收敛为
  `applyDragResult`。
- 会话渲染唤醒器（`android/ffi/wake.rs` 的等待输出与唤醒渲染）：收敛为
  `session_render_wake`。
- 图集存储清空（`render/font/atlas.rs` 与 `render/font/pipeline.rs`）：收敛为
  `reset_atlas_storage`。
- 帧用例的会话登记与单格帧构造（`android/ffi/render/frame.rs`）：收敛为既有夹具
  `registry::register_mock_session`/`occupy_session_lock`/`remove_session` 与本模块的
  `single_cell_frame`，调用点的判据与超时不变。
- 滚轮上报夹具（`terminal/ghostty_terminal/tests/grid_text.rs`）：收敛为
  `mouse_tracking_terminal_with_single_notch`。
- PTY 用例夹具（`terminal/pty/tests.rs`）：shebang 临时文件、宿主 PATH、shell 输出与读取
  轮询分别收敛为 `read_shebang_script`、`env_with_host_path`、`spawn_shell_and_write` 与
  `read_available`，各调用点的就绪判据与超时不变。

每项收敛都保持调用点原有的判据与断言强度，并配了回归钉。

## 代码规模口径

统一口径：排除空行、纯注释行、块注释、字符串字面量、资源文件、构建产物与第三方代码；
生产与测试按路径分列。统计脚本全文如下，重跑命令为
`python3 sloc.py <仓库根>`。

```python
#!/usr/bin/env python3
"""统一源码行数（SLOC）口径：排除空行、纯注释行、块注释、文档、配置、资源、
构建产物与第三方代码；生产与测试按路径分列。"""

import os
import re
import sys

SOURCE_EXTENSIONS = {".java", ".kt", ".rs", ".c", ".h", ".cc", ".cpp", ".hpp", ".m", ".mm"}
EXCLUDED_DIRECTORIES = {
    ".git", ".github", ".gradle", ".idea", "build", "target", "out", "dist",
    "node_modules", "generated", "third_party", "thirdparty", "vendor",
    "external", "submodules", "cmake-build-debug", ".cxx", "assets",
}
TEST_DIRECTORIES = {
    "test", "tests", "androidTest", "testDebug", "testRelease", "unitTest",
    "instrumentedTest", "benches", "bench", "benchmark", "benchmarks",
}
TEST_FILE_PATTERN = re.compile(
    r"(^|/)(Test|Tests|TestCase|Spec|Benchmark|Bench)\.[^.]+$"
    r"|(_test|Tests|Test)\.(rs|kt|java)$"
    r"|(Test|Tests|IT|TestCase)\.(kt|java)$"
    r"|(^|/)tests\.(rs)$"
)


def is_test_path(relative_path):
    parts = relative_path.split(os.sep)
    if any(part in TEST_DIRECTORIES for part in parts[:-1]):
        return True
    return bool(TEST_FILE_PATTERN.search(relative_path))


def strip_comments(content, nested_block_comments):
    """返回去掉注释与字符串字面量后的代码行列表。"""
    lines = []
    in_block_comment = False
    block_depth = 0
    for raw_line in content.splitlines():
        result = []
        index = 0
        length = len(raw_line)
        while index < length:
            character = raw_line[index]
            if in_block_comment:
                if raw_line.startswith("*/", index):
                    in_block_comment = False
                    block_depth = 0
                    index += 2
                    continue
                if nested_block_comments and raw_line.startswith("/*", index):
                    block_depth += 1
                    index += 2
                    continue
                index += 1
                continue
            if character == "/" and index + 1 < length:
                following = raw_line[index + 1]
                if following == "/":
                    break
                if following == "*":
                    in_block_comment = True
                    block_depth = 1
                    index += 2
                    continue
            if character == '"':
                index += 1
                while index < length:
                    if raw_line[index] == "\\":
                        index += 2
                        continue
                    if raw_line[index] == '"':
                        index += 1
                        break
                    index += 1
                result.append('""')
                continue
            if character == "'":
                match = re.match(r"'(\\.|[^\\'])'", raw_line[index:])
                if match:
                    index += len(match.group(0))
                    result.append("''")
                    continue
            result.append(character)
            index += 1
        lines.append("".join(result))
    return lines


def count_project(root):
    production = 0
    test = 0
    production_files = 0
    test_files = 0
    for directory, subdirectories, file_names in os.walk(root):
        subdirectories[:] = [
            name for name in subdirectories if name not in EXCLUDED_DIRECTORIES
        ]
        for file_name in file_names:
            extension = os.path.splitext(file_name)[1]
            if extension not in SOURCE_EXTENSIONS:
                continue
            full_path = os.path.join(directory, file_name)
            relative_path = os.path.relpath(full_path, root)
            try:
                with open(full_path, "r", encoding="utf-8", errors="replace") as handle:
                    content = handle.read()
            except OSError:
                continue
            code_lines = strip_comments(content, extension == ".rs")
            counted = sum(1 for line in code_lines if line.strip())
            if is_test_path(relative_path):
                test += counted
                test_files += 1
            else:
                production += counted
                production_files += 1
    return production, test, production_files, test_files


def main():
    for root in sys.argv[1:]:
        production, test, production_files, test_files = count_project(root)
        print(
            f"{root}\tproduction={production}\ttest={test}"
            f"\ttotal={production + test}\tproduction_files={production_files}"
            f"\ttest_files={test_files}"
        )


if __name__ == "__main__":
    main()
```

| 仓库 | 生产 | 测试 | 合计 |
| --- | --- | --- | --- |
| torvox | 42977 | 52855 | 95832 |
| termux-app | 26637 | 2471 | 29108 |
| ghostty-android-terminal | 22381 | 2850 | 25231 |
| 两个参考项目生产之和 | 49018 | 5321 | 54339 |

判定：生产口径 42977 未越界（不超过 49018），满足 `STYLE.md` 的代码量约束；测试口径
52855 远超两个参考项目测试之和 5321，源码合计口径同样越界。按 `code-health`「不同口径
导出相反结论」的条款，该项判定为**不可判定**，并以生产口径数字作为后续复算基线。
不得以删测试的方式满足规模约束。

口径轨迹：2026-11-27 的复算记录生产 41834 → 41520、测试 50734 → 50602，来源是
`SecondStageRunner` 与 `SecondStageRunnerTest` 随二阶段执行器删除而下线（合计 −613 行），
不是为满足规模约束删测试——删除的是规范禁止的 postinstall 执行器与其用例。其后的复算记录
生产 41520 → 41716、测试 50602 → 50818，增长来自组合簇整形零分配改造（内联键与共享切片）、
JNI 局部引用释放、KGP 上限判定与审查留档；再往后生产 41716 → 41761、测试 50818 → 50925，
增长来自去重改造与配套回归测试；生产口径均低于参考项目之和。2026-11-28 的复算记录生产
41761 → 41835、测试 50925 → 51211，生产文件 227 个、测试文件 359 个；增长来自组合簇零分配
的配套用例、字形缓存样式面判据与图集回收改造，生产口径仍低于参考项目之和 49018。该日另一次
复算记录生产 41835 → 42010、测试 51211 → 51318，生产文件 227 个、测试文件 359 → 360 个；
增长来自剪贴板读应答的唯一写线程改造与其回归用例、cell_builder 的无高亮行级免判与两处用例
铺陈去重，生产口径仍低于参考项目之和 49018。2026-11-29 的复算记录生产 42010 → 42909、测试
51318 → 52089，生产文件 227 → 234 个、测试文件 360 → 364 个；增长来自会话注册表锁收进
`registry` 模块与选区写入的锁纪律修复、Kitty 叠加层缓存与单元颜色规则的深模块改造、OSC 52
读取请求登记表独立成模块、字体目录模块拆分、新帧路径按阶段拆分及其配套用例，生产口径仍低于
参考项目之和 49018。同日再下一次复算记录生产 42909 → 42952、测试 52089 → 52327，生产文件
234 → 235 个、测试文件 364 → 369 个；增长来自新增的 IME 用例、离线安装互斥与启动、基准修复
的  配套改动，生产口径仍低于参考项目之和 49018。2026-11-30 的复算记录生产 42952 → 43016、
  测试 52327 → 52703，生产文件 235 → 236 个、测试文件 369 → 375 个；增长来自设置写入
  顺序化与配置路径三态探测的配套用例、引导 URL 写入并入设置写入队列（含其用例）、清除
  应用数据的删除改为不跟随符号链接与会话元数据失败不抹已知标题的修复及其用例；其间清除
  用例与运行期夹具的搭建收敛抵消了部分增长，生产口径仍低于参考项目之和 49018。同日的
  再一次复算记录生产 43016 → 43073、测试 52703 → 52780，生产文件 236 个不变、测试文件
  375 → 376 个；增长来自引导安装的 staging 清理复用共享删除实现、安装用的引导 URL 只认
  仓库的待写编辑（含其用例）与构建剥离调试级日志的配套改动；其间共享删除实现吸收了安装器
  原有的遍历代码，生产口径仍低于参考项目之和 49018。再下一次复算记录生产 43073 → 42938、
  测试 52780 → 52788，生产文件 236 → 235 个、测试文件 376 个不变；回落来自会话标题只取
  OSC 0/2 后整条工作目录消费链下线（`WorkingDirectory.kt`、`getPwd`/`getSessionPwds` 导出与
  其查询分发）与字体族纠正性清除的条件删除，增长来自设置读取改由 IO 线程发起的配套用例与
  `Fonts.xml` 缺失不再回退 `fonts_fallback.xml` 的改编；生产口径仍低于参考项目之和 49018。
  2026-12-01 的复算记录生产 42938 → 42933、测试 52788 → 52851，生产文件 235 个与测试文件
  376 个均不变；生产口径的 −5 行来自 Rust 侧单字母与缩写变量改名（若干处签名拆行与局部
  表达式合并方向相反，净减 5 行），测试口径的 +63 行来自同一改名的 Kotlin 侧（仪器化与
  单测源集里像素采样循环、触摸派发与 import 旁的多行签名拆行）。生产口径仍低于参考项目
  之和 49018。
  2026-12-01 的再一次复算记录生产 42933 → 42953、测试 52851 → 52856，生产文件 235 → 236 个、
  测试文件 376 个不变；增长来自 `fonts.xml` 解析层抽成独立模块
  （`render/font/font_db/fonts_xml.rs`）、`libghostty-vt` 上游 rev 跟进的生命周期标注调整，
  以及本轮 8 处规范引用订正的注释改写；生产口径仍低于参考项目之和 49018。
  2026-12-01 的第三次复算记录生产 42953 → 42977、测试 52856 → 52855，生产文件仍为 236 个、
  测试文件仍为 376 个；生产口径的 +24 行来自弱用例重写（新增覆盖度断言助手与精确行计数
  断言），测试口径的 −1 行来自删除 6 个弱用例与其配套样板；生产口径仍低于参考项目之和 49018。

参考项目取自 `termux-app`（v0.119.0-beta.3 分支）与 `ghostty-android-terminal` 的浅克隆，
与 `docs/specification/DESIGN.md` 点名的两个参考项目一致。

## 静态形状扫描

- semgrep：`semgrep scan --config .semgrep/rules.yml --json --metrics=off
  --disable-version-check .`，57 条规则扫过 1775 个文件，**0 findings、0 errors**。
  扫描文件数随代码树增长（首次基线 1691 → 1693 → 1694 → 1713 → 1717 → 1721 → 1723 → 1740 →
  1742 → 1753 → 1760 → 1764 → 1768 → 1771 → 1775）。
  2026-11-27 的一次复算曾报 637 处：全部来自新增的全仓审查留档——逐文件 SHA-256 摘要列与
  处置表的提交号列命中 `no-git-short-hash-in-source-and-docs`。两列已撤除（`STYLE.md` 本就
  禁止文档出现哈希），复扫 0 findings、0 errors。
  扫描须在 git 仓库内执行并配置 `origin` 远端，否则规则集里的远端引用无法解析。
- aislop 0.24.0：`npx --yes aislop@latest scan --json native/src`，`score` 100、label
  `Healthy`、`errors` 0、`warnings` 0、`coverage.supportedFiles` 125、`unsupportedFiles` 0。
  此前登记的 `complexity/file-too-large` 告警（`render/cell_builder.rs`）随测试体拆到
  `render/cell_builder/tests/` 后消失，告警归零。按 `code-health`「超大文件阈值必须跨源码
  语言一致应用」，本仓不得为凑行数阈值拆分生产源码文件。该工具扫不到 Kotlin 源码，只能
  作为 Rust 侧的门禁。2026-11-27 复算仍为 score 100、Healthy、0 errors、0 warnings、
  `supportedFiles` 116、`unsupportedFiles` 0（同日其余复算同值）。2026-11-28 复算为
  score 100、Healthy、0 errors、0 warnings、`supportedFiles` 117、`unsupportedFiles` 0
  （新增 1 个受支持文件来自字形缓存样式面判据改造）。该日另一次复算为 score 100、
  Healthy、0 errors、0 warnings、`supportedFiles` 116、`unsupportedFiles` 0；同参数在同日
  更早一次提交树上复跑亦为 116，故上条的 117 与同参数复跑结果不符，据实订正（该次基线
  数字未参与任何判定，仅作留档）。2026-11-29 复算为 score 100、Healthy、0 errors、
  0 warnings、`supportedFiles` 123、`unsupportedFiles` 0；同日更晚一次复算为 score 100、
  Healthy、0 errors、1 warning、`supportedFiles` 124、`unsupportedFiles` 0，该 1 条告警是
  `complexity/file-too-large`（`render/font/font_db.rs`，1203 行，越过工具 1100 行的提示
  线）。按 `code-health` 的同一口径，行数不构成拆分理由，该告警只作事实留档。2026-11-29
  的再一次复算仍为 score 100、Healthy、0 errors、1 warning、`supportedFiles` 124、
  `unsupportedFiles` 0，告警与上条同一处。2026-11-30 的两次复算同值（aislop CLI 版本由
  0.23.1 升到 0.24.0，判定口径不变）。2026-11-30 更晚一次复算仍为 score 100、Healthy、
  0 errors、1 warning、`supportedFiles` 124、`unsupportedFiles` 0，告警仍是
  `render/font/font_db.rs`（1202 行）。2026-12-01 的复算仍为 score 100、Healthy、0 errors、
  1 warning、`supportedFiles` 124、`unsupportedFiles` 0，告警仍是同一处
  `complexity/file-too-large`。
  2026-12-01 更晚一次复算（`fonts.xml` 解析层抽成 `render/font/font_db/fonts_xml.rs` 之后）
  为 score 100、Healthy、`errors` 0、**`warnings` 0**、`coverage.supportedFiles` 125、
  `unsupportedFiles` 0：`font_db.rs` 因解析层拆分降到 1100 行提示线以下，先前唯一那条
  `complexity/file-too-large` 告警随之消失。2026-12-01 的第三次复算仍为 score 100、
  Healthy、五个引擎各 0 issues、`coverage.supportedFiles` 125、`unsupportedFiles` 0，
  `errors` 0、`warnings` 0。
- clippy pedantic（一次性评估，非门禁；2026-11-27 复算）：`cargo clippy --all-targets --
  -W clippy::pedantic` 给出 605 条告警，分类为数值转换 425 条（`cast_sign_loss` 144、
  `cast_possible_truncation` 118、`cast_precision_loss` 114、`cast_possible_wrap` 49）、
  文档类 52 条（`missing_errors_doc` 32、`missing_panics_doc` 20）、`assert_is_empty` 39、
  `too_many_lines` 20、`float_cmp` 18、`must_use_candidate` 12、`needless_pass_by_value` 11、
  `doc_markdown` 7、`struct_excessive_bools` 3、`similar_names` 2、
  `redundant_closure_for_method_calls` 2。判定：数值转换集中在渲染与颜色数学（源值域由
  上游协议与网格尺寸限定），文档类与行数类是 pedantic 的接口口味，而本仓门禁为默认
  clippy（当前仅 1 条既存告警）；`needless_pass_by_value` 的 11 处全在 FFI/回调与值语义
  边界（`android/ffi.rs:905`、`android/ffi/input.rs:484`、`android/ffi/render/clipboard.rs:197`、
  `android/ffi/session.rs:69`–`72`、`android/ffi/wake.rs:154`、`render/font/pipeline.rs` 的
  `OverlayQuad` 形参、`terminal/ghostty_terminal/internal/commands.rs:406`、
  `internal/run.rs:29`），按值接收省去一次拷贝或克隆，改成引用只增间接层，故不改。
  复算时不必逐条重判，只需确认默认 clippy 无新增告警。
- JNI 导出面（2026-12-01 复核）：Kotlin `NativeBridge` 的 `external fun` 76 个与 Rust 的
  `Java_terminal_emulator_bridge_NativeBridge_*` 导出 76 个逐一对应，两侧均无孤儿、无重复
  定义。判据是符号名本身——Kotlin 侧按「`Java_` + 包名点换下划线 + 类名 + 方法名」拼出期望
  符号，Rust 侧以函数声明精确匹配。`jni-boundary` 只把「导出须经 `jni_export_guard!`」固化
  成 semgrep 规则，导出面本身不由门禁执行，故复核按 `复现方法` 的脚本执行：任一侧单边新增、
  删除或改名都会在那里判红（单边 Kotlin 声明在运行期是 `UnsatisfiedLinkError`，单边 Rust
  导出是没有调用方的死代码）。
- Rust 生产源码形状：剔除测试专用文件（`*_tests.rs`、`tests.rs`、`test_helpers.rs`、
  `mock_pty.rs` 与 `tests/` 目录）、文件内 `#[cfg(test)]` 项、注释与字符串字面量后，
  `unwrap()` 0 处、`expect(` 27 处、`panic!` 5 处、`unsafe` 130 处（unsafe block 45、
  unsafe fn 3、unsafe extern 4、unsafe impl 0）、`todo!`/`unimplemented!` 0 处。
  计数口径：`unsafe` 统计代码位置的关键字出现次数，细分按语法形态计数，
  `unsafe extern "C" fn` 同时计入 extern 与 fn 两项。

逐处判定：

- 27 处 `expect` 全是不变量断言，每处带解释性注释：日志配额非零与限流闸已初始化
  （`slow_log.rs` 2）、回滚余量已夹到合法区间（`terminal/pty.rs`）、默认主题必在主题清单内
  （`terminal/theme.rs` 2）、命令快照缓存必然存在（`ghostty_terminal/internal/commands.rs`）、
  去重基线蕴含于「无变化」判定（`ghostty_terminal/internal/rendering.rs`）、
  增量渲染蕴含缓存存在（`render/cell_builder.rs`）、可复用槽位非空
  （`render/context/gpu.rs`）、字形缓存容量常量大于零（样式面字形缓存容量常量随字形缓存
  样式面判据改造新增）、内联键长度可折进 `u8`、内联切片来自
  `&str`（`render/font/glyph_cache.rs` 9）、
  `CString` 不含内嵌零字节且日志器未重复安装（`android/logging.rs` 4）、u16 线字段计数成立
  （`android/ffi/font.rs` 2）、渲染状态已初始化（`android/ffi/render/window.rs` 3）。
  上述清单逐文件相加为 27，与总数一致。`terminal/session/mod.rs` 的
  `output_tx send must succeed` 位于 `#[cfg(test)]` 的 `inject_output_for_test` 内，
  不属生产口径，不计入本条。
- 5 处 `panic!` 是「失败即崩、不掩盖错误」的设计决策：alacritty 主题解析失败
  （`terminal/theme.rs`）、VT 线程卡死与快照超时（`ghostty_terminal/public_api/frames.rs`）、
  GPU 初始化失败（`render/context/gpu.rs`）、gpu-acquire 工作线程创建失败
  （`render/pass/acquire.rs`）。
- 130 处 `unsafe` 集中在 FFI 与 wgpu 回调边界（`android/ffi/*`、`terminal/pty.rs`、
  `render/*`）。JNI 导出统一经 `jni_export_guard!`（`native/src/android/ffi.rs`）把 panic
  转成 Java `RuntimeException`，semgrep 规则 `jni-export-must-use-panic-guard` 覆盖该约束，
  本次扫描未报缺口。

形状偏差来源（相对 2026-11-24 的首次基线，基线未被改写）：

- 2026-11-27 同日两次快照：`unwrap` 0、`expect` 23、`panic!` 5、`todo!`/`unimplemented!` 0、
  `unsafe` 132（block 45、fn 3、extern 4、impl 0），与上表逐项一致，无新增形状偏差。
- 2026-11-28 快照：同口径重跑 `shape_scan.py` 得 `unwrap` 0、`expect` 26、`panic!` 5、
  `todo!`/`unimplemented!` 0、`unsafe` 132（block 45、fn 3、extern 4、impl 0）；
  相对上表的唯一变化是 `expect` 25 → 26，新增一处在
  `render/font/glyph_cache.rs`（样式面字形缓存容量常量必须为正，与其余容量常量同一形态）。
- 2026-11-28 另一次快照：同口径重跑 `shape_scan.py` 得 `unwrap` 0、`expect` 26、
  `panic!` 5、`todo!`/`unimplemented!` 0、`unsafe` 132（block 45、fn 3、unsafe extern 4、
  unsafe impl 0），与上表逐项一致，无新增形状偏差。
- 2026-11-29 的再次快照：同口径重跑 `shape_scan.py` 得 `unwrap` 0、`expect` 27、
  `panic!` 5、`todo!`/`unimplemented!` 0、`unsafe` 132（block 45、fn 3、unsafe extern 4、
  unsafe impl 0），与上表逐项一致，无新增形状偏差。
- 2026-11-27 另一次快照：同口径重跑 `shape_scan.py` 得 `unwrap` 0、`expect` 23、
  `panic!` 5、`todo!`/`unimplemented!` 0、`unsafe` 132（block 45、fn 3、extern 4、impl 0），
  与上表逐项一致，无新增形状偏差。
  同一扫描口径在 2026-11-26 的快照上重放得 `unsafe` 131（block 44），差额来自该次之后落地的
  `terminal/pty.rs` 工作目录回退修复新增的 `unsafe { libc::chdir(...) }`，与上述归因一致。

- 2026-11-27 的另一次复算：`expect` 23 → 25，两处新增于整形缓存键 `ShapeText` 的内联长度
  折 `u8` 与内联切片取 `&str` 视图；其余与上表逐项一致。
- `unwrap` 0、`expect` 23、`panic!` 5、`todo!`/`unimplemented!` 0 与首次基线一致。
- `unsafe` 134 → 131：减少的三处来自 `android/logging.rs`（−1）、
  `terminal/ghostty_terminal/internal/selection.rs` 整文件移除（−1）与
  `terminal/ghostty_terminal/mod.rs`（−1）。
- `unsafe` 131 → 132（block 44 → 45）：工作目录缺失回退到 `/` 的修复在 fork 与 exec
  之间新增 `unsafe { libc::chdir(c"/".as_ptr()) }`，带 SAFETY 注释（静态 NUL 结尾路径、
  fork 后 `chdir` 异步信号安全）。
- 首次留档的「unsafe block 129、unsafe extern 2」是「总数减去 fn 与 extern」的残差口径，
  与当前口径「按语法形态逐处计数」不可直接比较；两者 `unsafe` 总数 134 一致，基线未被改写。
- 2026-11-29 复算：同口径重跑 `shape_scan.py` 得 `unwrap` 0、`expect` 27、`panic!` 5、
  `todo!`/`unimplemented!` 0、`unsafe` 132（block 45、fn 3、extern 4、impl 0）；相对上表的
  唯一变化是 `expect` 26 → 27，新增一处在 `terminal/ghostty_terminal/internal/rendering.rs`
  （「无变化」判定蕴含去重基线存在，与其余不变量断言同一形态），其余逐项一致。
- 2026-11-30 复算：同口径重跑 `shape_scan.py` 得 `unwrap` 0、`expect` 27、`panic!` 5、
  `todo!`/`unimplemented!` 0、`unsafe` 130（block 45、fn 3、extern 4、impl 0）；相对上表的
  唯一变化是 `unsafe` 132 → 130：会话标题只取 OSC 0/2 后，整条工作目录消费链下线，
  `android/ffi/render/session_ops.rs` 的两处 `#[unsafe(no_mangle)]` JNI 导出（`getPwd`、
  `getSessionPwds`）随之删除；block/fn/extern/impl 四项细分不变。
- 2026-12-02 复算：同口径得 `unwrap` 0、`expect` 28、`panic!` 5、
  `todo!`/`unimplemented!` 0、`unsafe` 130（block 45、fn 3、extern 4、impl 0）。新增的
  `expect` 位于 `terminal/session/output.rs` 的焦点编码路径：上游固定焦点事件必须接受
  三字节缓冲，失败直接暴露，不得伪装成「1004 未启用」；其余形状逐项不变。

显示节拍核实：`setFrameRate`、`getRefreshRate`、`preferredDisplayModeId` 在生产代码零命中；
`isPowerSaveMode` 只有 `TerminalApp.kt` 的 `powerPreferenceFor` 一处，用于给 wgpu 适配器选
功耗偏好（省电时选集显），不决定帧率或渲染路径，另有 `TerminalAppPowerPreferenceTest`
覆盖该判定。符合 `code-health`「显示节拍禁止使用固定帧率和省电模式分支」。

## Kotlin 脚枪形状扫描

`footgun-scan` 的 32 条形状规则全量扫过 Kotlin 源集（`android/app/src/main` 134 个文件、
`android/app/src/test` 178 个、`android/app/src/androidTest` 90 个、`android/benchmark` 66 个），
命中 9 条、全部为 `look` 级（形状提示，非确认缺陷），逐条按对应陷阱文档判定后全部排除，
无一构成需修复项：

| 处 | 形状 | 陷阱要求 | 判定 |
| --- | --- | --- | --- |
| `bridge/NativeBridge.kt:58` | `System.loadLibrary("native")` | 记下实际解析到的库路径 | 已覆盖：装载后从 `/proc/self/maps` 取 `libnative.so` 的真实路径并打进日志（`path=`），崩溃日志能回答装的是哪一份 |
| `installer/BootstrapInstallService.kt:65` | `runBlocking` | 只在离开主线程或启动期一次性处可容忍 | 离开主线程：`install()` 只由 `onStartCommand` 里的 `Thread { … }`（守护线程）调用，不在主线程路径上 |
| `runtime/RenderSupervisor.kt:275` | `runBlocking` | 同上 | 离开主线程：位于渲染线程的 `Thread { … }` 体内，渲染循环本就不得占用主线程 |
| `ui/ModifierBar.kt:897` | `pointerInput(Unit)` | 手势协程须读到最新状态 | 已覆盖：手势读到的可变值全部经 `rememberUpdatedState`（按键几何、系统手势区、点击/重复/次级动作回调）或 `mutableStateOf` 委托（`isPressed`、`pulseJob`）读取；`viewConfiguration` 是 `PointerInputScope` 的属性而非组合期捕获值 |
| `ui/SettingsAppearanceSection.kt:124` | `valueRange` | 区间须覆盖存量的可能取值 | 已覆盖：滑块值取 `sliderFontSize`，初值与后续变化都由 `SettingsRepository.clampFontSize` 收敛到与 `valueRange` 同源的上下界（`FONT_SIZE_MIN_SP`..`fontSizeMaxSp`），区间随屏宽收紧时由 `LaunchedEffect` 同步收敛 |
| `ui/SettingsScreen.kt:96` | `pointerInput(Unit)` | 同上 | 无外部可变状态：手势体只做 `detectTapGestures(onTap = {})` 吞掉点击，不读任何捕获值 |
| `test/…/bridge/NativeBridgeSmokeTest.kt:55` | `System.load(绝对路径)` | 记下实际打开的文件 | 路径即事实：加载的是拼出的绝对路径，`System.load` 失败即抛错，不存在「同名落到系统副本」的可能，无需再记 |
| `test/…/ui/SettingsSliderRowRobolectricTest.kt:69`、`:116` | `valueRange` | 同上 | 用例自带区间且取值恒在区间内（`8f..24f`/`8f..16f` 对 `12f`），不涉存量越界 |

## 命名形状扫描（STYLE.md 通用节）

`docs/specification/STYLE.md`「通用」节要求「变量与函数一律使用完整描述性名称：禁止单字母
变量（如 `s`、`p`、`w`、`h`、`t`、`e`），禁止缩写（如 `config` 而非 `cfg`、`background` 而非
`bg`、`application` 而非 `app`）」。2026-12-01 按声明位逐项扫描全仓（Rust 的 `let`/`for`/
闭包形参/`fn` 形参/元组模式/自有结构体字段，Kotlin 的 `val`/`var`/`for`/`catch`/闭包形参/
`fun` 形参），命中并已改名的位置：

| 语种 | 位置 | 原写法 | 改后写法 |
| --- | --- | --- | --- |
| Rust | `render/font/atlas.rs` | `let x` / `let y` | `atlas_x` / `atlas_y` |
| Rust | `render/font/mod.rs`（`ShapedGlyphInfo` 字段） | `x` / `w` | `pen_x` / `advance_width` |
| Rust | `render/font/pipeline.rs` | `a` / `b` 形参 | `first` / `second` |
| Rust | `terminal/ghostty_terminal/types.rs`（`KittyPlacementFrame` 字段） | `z` | `layer` |
| Rust | `terminal/pty.rs` | `args` / `buf` | `arguments` / `buffer` |
| Rust | `android/ffi/render/window.rs` | `ptr` | `pointer` |
| Rust | 其余 31 个文件 | `s`/`e`/`t`/`n`/`b`/`c`/`d`/`k`/`v`/`i`/`m` 等模式绑定与闭包形参 | 按语义改为 `queued_event`、`error`、`texture`、`name`、`buffer`、`character`、`is_dirty`、`key`、`info`、`index` 等 |
| Kotlin | `runtime/RenderSupervisor.kt` | `catch (t: Throwable)` | `catch (failure: Throwable)` |
| Kotlin | 仪器化与单测源集 16 个文件 | `var x`/`var y`/`for (i in …)`/`fun(…, x: Float, …)` 等 | `pixelX`/`pixelY`/`index`/`step`/`touchX`/`touchY` 等 |

未改名的单字母字段只剩外部类型自带的名字，本仓无从改名：`libghostty_vt::color::Rgb { r, g, b }`、
`wgpu::Color { r, g, b, a }`、`wgpu::Origin3d { x, y, z }`、上游 `PointCoordinate { x, y }` 与
`mouse::Position { x, y }`。缩写扫描按声明位复核：显式点名的 `cfg`/`bg`/`app` 无一命中标识符
（`cfg` 全是 Rust 的 `#[cfg]` 属性、`app` 全是 Gradle 模块名与散文），其余候选仅余
`buf`/`args`/`ptr`/`idx`/`prev`/`temp` 六类，已一并改名。

验证：`cargo fmt --check`、`cargo clippy --all-targets -- --deny warnings`、`cargo test`
（1045 passed）、`cargo doc --no-deps`（`RUSTDOCFLAGS=-D warnings`）、semgrep（1771 个文件、
0 findings / 0 errors）、`:app:detekt`、`:app:spotlessCheck`、`lintDebug`、
`:app:testDebugUnitTest`、`:app:compileDebugAndroidTestKotlin` 全部通过。

## 规范引用一致性核查（2026-12-01）

代码、测试与构建脚本里存在大量「按规范执行」的注释。这类注释一旦引用的条款在
`docs/specification/` 里不存在或归属错位，就会把一条并不存在的约束固化进代码，让后续维护者
按假约束改动。2026-12-01 按声明位扫描全仓对规范条款的引用：对每个提到 `DESIGN`/`BUILD.md`/
`STYLE.md`/`TESTING.md`/`CONFIG.md`/`PROHIBITED` 的代码行，抽出其中的引号片段，规范化（去
反引号与加粗、空白）后在六篇规范全文里做子串匹配，命不中的逐条人工核对。

本轮改掉的失实引用：

| 位置 | 原引用 | 实情 | 处理 |
| --- | --- | --- | --- |
| `android/app/proguard-rules.pro` | 「DESIGN 日志节『Release 版本构建时应该剥离 DEBUG 和 TRACE 日志代码』」 | `DESIGN.md` 无此条款；「Release 构建必须剥离调试级日志代码」出自 `openspec/specs/logcat-hygiene/spec.md` 的同名 Requirement | 改引该 Requirement，并补上「发布构建有门禁断言剥离真的发生」的锚点 |
| `android/app/src/main/java/terminal/emulator/settings/TermuxProperties.kt` | 「默认列数仍守 DESIGN.md 修饰键栏节的『默认 2 行 7 列』」 | `DESIGN.md` 修饰键栏节只写「布局与 Termux 保持一致」，没有行列数 | 改述为「默认列数取 termux 上游的两行各七键（DESIGN 修饰键栏节要求布局与 Termux 一致）」 |
| `android/app/src/test/java/terminal/emulator/ui/ModifierBarLayoutTest.kt` | 「DESIGN.md 修饰键栏节的默认布局是 2 行 7 列」 | 同上 | 改述为「默认布局取 termux 上游的两行各七键」 |
| `android/app/src/main/java/terminal/emulator/ui/SettingsLogLevelSection.kt` | 「DESIGN 日志节：『Release 和 Debug 的列表应该不同』」 | 该要求出自 `openspec/specs/logcat-hygiene/spec.md`（Debug 与 Release 的可选等级列表 MUST 不同） | 改引该规范条款 |
| `native/src/render/font/font_db.rs` | 「DESIGN 字体节要求『遵循 Android 系统 fonts.xml』」 | `DESIGN.md` 的原话是「默认使用 `/system/etc/fonts.xml` 的 monospace 字体」 | 改用规范原话 |
| `android/app/src/androidTest/java/terminal/emulator/FontFileOverrideInstrumentedTest.kt` | 「TESTING.md『复制字体文件到 font.ttf 后字体被正确设置，检查字形』」 | `TESTING.md` 原句点名 `MapleMonoNormal-NF-CN-Medium.ttf` 与 `.termux/font.ttf` 路径 | 补全引文，并说明本用例复制的是模拟器镜像内的系统字体文件 |
| `android/app/src/androidTest/java/terminal/emulator/DocumentsProviderInstrumentedTest.kt` | 「（DESIGN 终端页文本选择节）」 | 文档提供者的可读可写要求在 `DESIGN.md` 的「软件」节 | 改指「软件」节 |
| `native/src/android/mod.rs` | 「构建规范『发布构建的日志等级 INFO』」 | `BUILD.md` 原句是「release 构建的日志等级 `INFO`/`Info`」 | 改用规范原话 |

同一轮里逐项复核并确认**一致**、无需改动的断言：`CONFIG.md` 声明的 20 个
`termux.properties` 键与解析器实现的 20 个键逐个对上（`shortcut.create-session` /
`shortcut.next-session` / `shortcut.previous-session` 由 `SessionShortcut` 枚举实现，
`shortcut.rename-session` 按 `prohibited-features` 规约跳过并明确报告）；`DESIGN.md` 的
Shell 环境变量白名单（14 个透传项）与取值逐项对上 `native/src/terminal/pty/env.rs`；
默认修饰键布局与上游 `DEFAULT_IVALUE_EXTRA_KEYS` 同为两行各七键且键序一致；13 个终端主题名
与规范点名一致；`BUILD.md` 的 SDK 版本、ABI 集合、Java 版本、签名、`versionCode`/`versionName`
与 `android/app/build.gradle.kts` 一致；Rust `edition = 2024` 与 `rust-version = 1.100` 与
`native/Cargo.toml` 一致；`STYLE.md` 要求的「不得定义任何 crate features」「仓库不保存许可证
文件」「只支持英文与简体中文」「代码里不得出现 git 短哈希」在仓内均成立；`PROHIBITED.md`
列出的 22 类禁止实现逐项在代码里查不到（`contentDescription` 只用于 Compose 语义与 UI 测试，
`SettingsScreen` 还主动清掉语义树使 TalkBack 读不到终端内容，与「无障碍朗读」禁令同向）。

前一轮台账登记的「`STYLE.md`「Android」节点名的 lint issue id 不存在」一条经实测**证伪**，
已撤除：`MIN_SDK_VERSION_GREATER_THAN_TARGET_SDK` 是 AGP `IssueReporter` 的告警类型
（`com.android.builder.errors.IssueReporter$Type`），AGP 自己给出的抑制提示即
「Add android.sync.suppressAgpWarnings=MIN_SDK_VERSION_GREATER_THAN_TARGET_SDK to the
gradle.properties file」，仓内 `android/gradle.properties` 正按此配置；
`ExpiredTargetSdkVersion` 则是 lint 侧的 issue id，由 `android/app/lint.xml` 忽略。
两条分属不同机制，`STYLE.md`「Android」节的表述属实。先前的登记只查了 lint 的
`IssueRegistry`（其中确实没有该 id），漏掉了 AGP 的同步告警表，属误判。

## 测试断言强度扫描（2026-12-01）

`docs/specification/TESTING.md` 明列「每个测试必须断言具体行为与结果，不得只断言非空、
非零或『不崩溃』」。按该口径对全仓测试做机械扫描（断言体只比较非空/非零/长度/存在性，
或整条用例无断言），命中 13 处，逐处改写为对被测语义的精确断言或删除被更强断言取代的
用例：

| 位置 | 原断言 | 改写后 |
| --- | --- | --- |
| `native/src/terminal/ghostty_terminal/tests/selection_search.rs` | `bench_row_extraction_full_versus_incremental` 只断言 `full_extracted > 0` / `reused_total > 0` | 精确断言 `full_extracted == 24`、`full_reused == 0`、`reused_total == 60*23`、`extracted_total == 60`；顺带修正播种行号（`\x1b[{row};1H` 自 row=0 起写会把行 0 当作行 1，且 `{row + 1}` 原写在 format 串的错误位置） |
| `native/src/render/font/shaping.rs` | `cjk_mixed_text_shapes_without_panic` 只断言有字形 | 断言字形数 == 3、首字形 `pen_x` ≈ 0、笔位严格递增（`pen_x >= prev.pen_x + prev.advance_width`）、中文字形 advance 宽于拉丁字形 |
| `native/src/render/font/tests/fallback.rs` | `private_use_glyph_renders_notdef_without_panic` 只断言解析出字形，且用私有区码位（宿主装有 Nerd Font 时会误判） | 改用 Unicode 永久非字符码位 U+FFFE / U+FFFF，断言两者图集覆盖度完全相同且有墨 |
| `native/src/render/font/tests/glyphs.rs` | `bearing_values_for_dot` 只断言宽高 > 0 | 与同一字体的大写 `M` 比形状（句点必须窄于且矮于 `M`），并保留 `left >= 0`、`top > 0` 的方向断言 |
| `native/src/render/font/tests/glyphs.rs` | `bearing_values_non_zero_for_rendered_glyphs` 只断言宽高 > 0 | 断言图集**覆盖度**非零（非位图尺寸非零），抽样 9 个 ASCII 字形 |
| `native/src/render/font/tests/glyphs.rs` | `default_font_name` 只断言非空 | 断言 `default_font_name() == current_font_family_name()` 且该名在 `list_monospace_fonts()` 中 |
| `native/src/render/font/tests/glyphs.rs` | `glyph_hao_cjk_cross_verify`、`glyph_information_ascii`、`glyph_information_has_atlas_coords`、`descent_pixels_is_positive`、`system_monospace_name_returns_nonempty`、`font_pipeline_has_system_fonts` 六个弱用例 | 内容被上述更强断言覆盖，逐个删除 |
| `android/app/src/test/java/terminal/emulator/DocumentsProviderTest.kt` | `shutdown_releases_watchers_and_query_still_works` 只断言 `assertNotNull(cursor)` | 写入探针文件并断言列举结果**包含该文件名**（停止前与停止后各一次） |

新增共享助手 `native/src/render/font/tests/mod.rs` 的 `atlas_region_coverage` /
`atlas_region_has_ink`：按字形自身图集矩形取第 0 字节（alpha）判定覆盖度，
把「有字形」与「字形真画进了图集」分开。

## openspec 规约与实现的交叉核对（2026-12-01）

对 55 个现行 spec 逐条抽出规范性语句（MUST / SHALL），做三类机械交叉核对：
引用的标识符与文件路径是否在仓内存在、规范给出的数值是否能在代码里找到、
禁止项是否真的不在代码里。命不中的逐条人工判定，结论两类：

- 绝大多数是「不采用」登记条目、历史沿革叙述或上游（Ghostty / termux-app / AOSP）
  的符号名，本仓不出现是正确结果；`MUST NOT` 条款点名的那几个符号（`setSurfaceLifecycle`、
  `SURFACE_LIFECYCLE_FOLLOWS_ATTACHMENT`、`Dispatchers.Main.immediate`、
  `raiseSelectionMenuAboveOverlay`、`Key::Unidentified`、`subtree_leader`）在代码里查不到
  正是条款要求的。
- 真实偏差两处，已按 openspec 变更流程订正并归档
  （`openspec/changes/archive/2026-12-01-align-spec-media-rejection-and-watch-cap/`）：
  1. `logcat-hygiene` 把共享内存介质的拒绝归给上游并点名上游 Rust 绑定里并不存在的
     `UnsupportedMedium`，与 `kitty-graphics`「无法服务的介质由本层按上游错误语义代答」
     的口径相反；实现按后者，在本层回与上游同款的 `EINVAL: unsupported medium`。
  2. `documents-provider` 写监视目录的「应用级上限约 128」，实现的
     `MAX_WATCHED_DIRECTORIES` 是 64（系统 inotify 实例预算约 128，本仓留足余量）。

数值交叉核对只剩历史日志条数与一次性能对照的实测值，不属于实现不变量，无需处理。

## 规范条款的逐能力复核（2026-12-01）

机械核对只能定位「符号在不在、数值对不对」，条款的行为语义仍需逐条读实现。本轮按能力
逐条复核 `code-health`、`build-and-validation`、`settings-propagation`、`text-selection`
与 `prohibited-features` 的可验收条款，结论如下。

### 实现偏差一处：zig 包装脚本的重试边界

`build-and-validation`「zig 崩溃按信号有界重试」要求：只在 SIGILL、SIGTRAP、SIGABRT、
SIGBUS、SIGFPE、SIGSEGV 时重试（最多 3 次），编译错误、普通失败与外部终止（SIGHUP、
SIGINT、SIGTERM、SIGKILL，含 OOM 杀手）MUST 立即原样上抛。

`native/tools/zig-build` 原实现只把 SIGHUP/SIGINT/SIGTERM 排除在重试之外，其余信号
一律重试——实测假 `zig` 自杀于 SIGKILL 时包装脚本连跑 3 次才以 137 退出。后果有三：
OOM 终止被拖成三次构建、真实终止原因被重试记录掩盖、且与 `native/.cargo/config.toml`
里「只在崩溃信号下重试」的自身声明不符。

已改为只对上述 6 个崩溃信号重试，其余信号立即原样上抛；新增回归用例
`native/tests/zig_build_wrapper.rs`，用假 `zig` 按信号自杀，逐类断言调用次数、退出码与
stderr 上的重试记录。还原旧实现后该用例判红（SIGKILL 实跑 3 次），确认判别力成立。

### 复核通过、无需改动的条款

- `code-health`：规范内的本仓路径指针全部指向现存文件（5 处失效路径均带「已删除／
  撤回」状态标记，符合历史陈述例外）；`isPowerSaveMode` 只用于选 wgpu 适配器的功耗偏好，
  不决定帧率或渲染路径，且 `DESIGN.md` 的「适配设备省电设置」明文要求该行为；代码里
  无 `setFrameRate` 与固定帧率声明；判定为不采用的上游回调（`on_title_changed`、
  `on_pwd_changed`、`on_render_hold`、`on_progress_report` 等）在代码里查不到通道描述；
  Kotlin 格式化门禁只有 spotless＋detekt 的 ktlint 包装一套。
- `build-and-validation`：`compileSdk` 37＋`compileSdkMinor` 1（构建脚本写明触发原因是
  Compose 2026.11.01 的 `ui-android` 1.13.0 要求 API 37.1）、`minSdk` 31、`targetSdk` 28、
  `versionCode` 2000、`versionName` 0.1.0、`JavaVersion.VERSION_17`；Rust `edition` 2024、
  `rust-version` 1.100；架构只有 `arm64-v8a` 与 `x86_64`；release profile 为
  `opt-level = 3`＋`lto`＋`codegen-units = 1`＋`strip` 且未置 `panic = "abort"`；
  Zig 包缓存落在 `native/target/zig-global-cache`，调用方显式设置同名变量时以调用方为准
  （cargo 的 `[env]` 默认不覆盖已存在的环境变量）；Gradle 脚本里 `setVisible` 引用 0 处。
- `build-and-validation` 的共存构建：nix 变种 `initWith(release)` ＋
  `applicationIdSuffix = ".nix"`（包名 `com.termux.nix`）、`app_name` 为 `Nix`、
  `TERMUX_BOOTSTRAP_PRESET` 置假隐藏 Termux 预设、Nix-on-Droid 预设按架构取地址、
  文档提供者 authority 与快捷方式 `targetPackage` 都跟随实际 `applicationId`、
  自定义引导的 URL 输入与离线 zip 选择不受变种影响。
- `settings-propagation`：live 设置推全部会话、spawn-time 设置只影响新建会话；引导 URL
  的防抖编辑进设置写入队列（同步入队、FIFO 消费，执行顺序恒等于提交顺序）；清除轮次
  在清除动作发生的那一刻划下（`invalidatePendingBootstrapUrlEdits`），早于清除的编辑
  无论何时到期都作废；清除先经 DataStore 清空内存态再删目录，删不掉的条目按未清除
  记账并记错误日志、不提示成功；删除走 `util/FileDeletion.kt` 的不跟随符号链接实现，
  探测失败按未清除记账；设置读取不在主线程发起，跨线程派生状态用 `@Volatile` 发布；
  改字号只按活动会话发布全局网格。
- `text-selection`：`SurfaceInput` 的「刚经历过长按」标记在 `onDown` 按手势复位（不只在
  `onSingleTapUp`）；`SelectionState.applyHandleDrag` 返回含翻转归属的五元组且越界判据为
  严格不等；触点折算由纯函数 `dragTargetColumn`/`dragTargetRow` 承担并由
  `latchDragAnchor` 在抓柄时锁定参考点。
- `prohibited-features`：MCP、Termux:API、termux-exec、termux-am、Tasker、Boot、
  Shizuku 在生产代码里查不到实现或占位入口（仅有两处解释包名沿革与登录 shell PATH 解析的
  注释）；无粘贴确认对话框、无 `termux.float.properties` 解析；`files/home` 下不创建
  `.termux/fonts`／`storage`／`storage/shared`，`files/usr/tmp` 不被自动清理。

## 大规约的逐条复核（2026-12-01）

机械核对只能定位「符号在不在、数值对不对」，条款的行为语义仍需逐条读实现。本轮把
`font-selection`（28 条）、`render-stability`（54 条）、`logcat-hygiene`（32 条）逐条读完
并对照实现，`performance-measurement`（45 条）按可机械核对的条款抽查；随后按「续」至
「续十」十个小节补完全部规约的逐条语义复核——`render-loop-scroll-cadence`、
`jni-boundary`、`cjk-rendering`、`termux-configuration`、`pty-lifecycle`、
`kitty-graphics`、`documents-provider`、`ime-editor-contract`、`terminal-state-regression`、
`session-list`、`key-input-encoding`、`text-search`、`session-liveness`、
`bootstrap-install`、`grid-extraction-incremental`、`app-lifecycle`、
`desktop-notification`、`instrumentation-harness`、`theme-configuration`、`shell-env`、
`shell-entry`、`display-adaptation`、`cursor-rendering`、`colors-configuration`、
`ime-animation-smoothness`、`scroll-physics-drift`、`modifier-bar-sticky-encoding`、
`terminal-foreground-service`、`modifier-bar-gesture-cancel`、`vt-query-latency`、
`startup-grid-resize`、`modifier-bar-height-reservation`、`pty-output-backpressure`、
`paste-encoding`、`bootstrap-integrity`、`storage-access`、`backspace-input-wake`、
`app-shortcuts`、`scroll-gesture-settle`、`ime-small-write-direct`、`osc-coverage`、
`modifier-bar-special-keys`、`modifier-bar-auto-repeat`、`modifier-bar-arrow-encoding`、
`host-linkage`；加上此前「规范条款的逐能力复核」覆盖的 `code-health`、
`build-and-validation`、`settings-propagation`、`text-selection`、`prohibited-features`，
55 条规约中除 `research-ledger`（研究台账，其条目在机械核对中逐项确认为「不采用」登记
或历史沿革叙述，非行为偏差）外，全部完成语义复核。

### 复核通过、无需改动的条款

- `font-selection`：`lang` 标签按逗号切分后逐标签去空白并做 ASCII 不区分大小写比较
  （`native/src/render/font/font_db.rs:361`）；区域族不匹配时不猜（`matching_lang_fallbacks`
  取首个命中项，未命中即空）；渲染侧只常驻主字体＋符号族＋区域族三族，放宽装库只在库内
  无等宽面时触发（`font_db.rs:108`）；主字体降级梯次为「词干匹配 → 首个覆盖拉丁的等宽面
  → 首个拉丁面 → 首个可用面」，每级正体优先且每级出声（`font_db.rs:789`）；字体库为空经
  `font_db::fatal` 输出 `FONT_FATAL` 后 abort（`font_db.rs:649`）；族索引按 `fonts.xml`
  文档顺序返回、精确去重、不排序（`font_db.rs:230`）；用户字体路径只追加
  （`add_extra_font_path`）；`load_font_file` 取族内常规面作基面、无常规面时退回首个有族名的
  面、无族名的面不作基面（`native/src/render/font/pipeline/families.rs:28`），并记住该面
  供按族名选中复用；族名归一后为空即判未找到（`font_db.rs:867`）；全部匹配分支（精确、
  别名、模糊、`monospace` 兜底）统一走 `pick_upright_or_first`；字号上界只有一处定义
  （`SettingsRepository.fontSizeMaxSp`），两条约束取紧者并抬到自适应默认值之上；可设档位
  由 `clampFontSize` 一处收敛，调节条、捏合、预览、落盘值与设置页展示五处共用。
- `render-stability`：`surface_extent` 是交换链尺寸的唯一计算点，`attach_surface` 与
  `reconfigure_swapchain` 两条挂载路径共用，宿主单测以判定表覆盖缩放、下限 1 与上限钳制
  三个不变量（`native/src/render/context/surface.rs:57`、`native/src/render/tests/gpu_core.rs:13`）；
  交换链格式取自同一处定义 `WINDOW_FORMAT_RGBA_8888`，单通道与双通道格式不被选中；失效位
  位于打包返回的第 53 位（`SURFACE_INVALIDATED_BIT`）；换窗预算为 5 次快试（间隔 ≥ 500ms）
  后转 5s 慢重试；启动遮罩 5s 上限撤下、返回前台 30s 上限重新出帧；渲染暂停期间的推进泵
  按活跃 10 块、后台 2 块分批（`MAX_CHUNKS_PER_FRAME`／`PTY_POLL_CHUNKS_PER_FRAME`）；
  排干超时上限 2 秒；`setSurfaceLifecycle` 在生产代码里查不到调用；渲染循环按职责拆成
  `runOneIteration` 等方法，循环体只做流程编排。
- `logcat-hygiene`：限频闸门统一在 `native/src/slow_log.rs`，以进程内单调时钟（`Instant`）
  判定且判定时刻与放行同处闸门锁的临界区；慢循环判定扣除空闲门控与渲染失败退避两段主动
  等待，`SLOW_LOOP` 的 gate／pre／render／backoff／poll／tail 六段之和等于 total；单元
  构建诊断四段为 build／upload／plan／gpu 且 upload 单列；帧内慢渲染诊断分出
  keys／query／lock2／prepare／draw 五段；未捕获 GPU 错误按「校验错误＋上游固定文案」判定
  来源，只有平台收走窗口后的 surface 配置失败记 debug，其余记 error；发布构建的 R8 规则
  同时匹配实例方法 `debug` 与编译器生成的静态桥接 `debug$default`，并有
  `verifyReleaseDebugLogsStripped`／`verifyNixDebugLogsStripped` 两个构建门禁断言；发布
  构建的等级集合封顶到信息级，超出可用集合回退缺省；命令入队、剪贴板回写、剪贴板应答
  缺失三类告警各用一把带计数的闸门；应用内瞬时提示只经 `TransientMessageChannel` 投递
  （生产代码里 `Toast` 引用 0 处）。

### 续：滚动节奏、JNI 边界与 CJK 渲染三规约的逐条复核

- `render-loop-scroll-cadence`：滚动运动窗口常量 250ms
  （`android/app/src/main/java/terminal/emulator/runtime/ScrollFreshness.kt:20`），
  `hasScrollMotion()` 以该窗口判定（`SessionEntry.kt:286`）；手势写入口刷新滚动运动时钟，
  清零入口只清余量不刷新（`TerminalRuntime.kt:990`、`:1007`，`ScrollRemainderTest` 四个
  用例钉住这两条语义）；新输出贴底经 `resetScrollToBottom` 同拍清掉整行偏移与亚行余量；
  滚动入口只刷新空闲时钟并交给 Choreographer 合并（`TerminalRuntime.kt:973-984`、
  `:990-998`），不置 `renderSignaled`；活跃闭锁在 vsync 链健康时取明显大于一个显示周期的
  超时、链停摆时退回 17ms 兜底（`RenderSupervisor.kt:493-520`、`:1311`，
  `RenderLatchCadenceTest` 覆盖）；窗口封尾的会话标题与回滚行数查询已移出渲染线程
  （`TerminalRuntime.kt:1211-1232`），趋势判定仍留在渲染线程单线程语义；VT 通道查询统一
  经 `query_on_attempts`，幂等查询重试一次、动作型 `search_select` 只发一次
  （`native/src/terminal/ghostty_terminal/public_api/queries.rs:96-135`、`:317-331`）；
  唤醒源为「代数 + 条件变量」（`native/src/android/ffi.rs:197-231`），等待期间不持注册表
  锁（`native/src/android/ffi/wake.rs:29-39`），拆卸路径先 `bridge.wakeRender()` 再
  `interrupt()`（`SessionEntry.kt:160-163`、`RenderSupervisor.kt:1114-1132`）；滚动偏移只
  登记待用值、uniform 由开帧路径统一写出（`native/src/android/ffi/state.rs:211-217`），
  会话锁与渲染状态锁的取用均为不阻塞获取（`state.rs:167`）；渲染后采样从注册表共享原子量
  读 `new_output` 与备用屏标志、不取会话锁
  （`native/src/android/ffi/render/diagnostics.rs:105-113`），采样段超过 30ms 输出
  `SLOW_RENDER_SAMPLE`；帧时长窗口按 60 帧或 2 秒先到者结算
  （`FrameTimingStats.kt:69-70`、`:113-118`）；显示周期取自 `doFrame` 的 `frameTimeNanos`
  实测间隔并报平均/p95/最大（`VsyncChain.kt:177-206`）；空白默认背景单元不发射实例
  （`native/src/render/cell_builder/tests/appearance.rs:364`、`:379`）；滚动余量稳定时允许
  部分渲染、余量变化才强制全量（`native/src/render/pass/bands.rs:142-148`、
  `native/src/android/ffi/render/frame.rs:166`、`:837-851`）；滚动命令带进程级单调递增请求
  序号，未送达不推进最新序号
  （`native/src/terminal/ghostty_terminal/public_api/commands.rs:146-173`），陈旧帧不呈现
  且两条帧路径共用带超时的 `scroll_pending()` 判定
  （`native/src/android/ffi/render/frame.rs:688-719`、`:840-843`）。
- `jni-boundary`：76 个 `Java_*` 导出全部经 `jni_export_guard!`
  （`native/src/android/ffi.rs:53`），失败值由调用点声明而非类型默认值
  （`ffi.rs:66-97`）；panic 载荷取可读文本并按「崩溃路径上宁可漏几字节」故意泄漏，杜绝
  解卷中解卷导致的 abort（`ffi.rs:99-125`）；静态扫描规则
  `jni-export-must-use-panic-guard` 固化该约束且不误伤普通 `pub` 函数与加载期钩子
  （`.semgrep/rules.yml:500-511`）；跨 JNI 扁平数据走直接量约定（`IntArray`／`LongArray`），
  JSON 只保留在 `pollEvent`／`pollNotificationEvent` 两处已登记边界
  （`native/src/android/ffi/wake.rs:82`、`:146`）；入参收窄改用 `try_from` 并抛
  `IllegalArgumentException`（`ffi.rs:127-144`），`native/src/android/ffi*` 内无 `as u8`／
  `as u16` 之类静默截断；会话缺失与真实故障分用 `IllegalStateException` 与
  `RuntimeException`；网格尺寸以单原子量成对发布、查询不取会话锁
  （`native/src/terminal/session/mod.rs:62-75`、`native/src/android/ffi/state.rs:86-88`）；
  注册表锁与会话句柄由 `registry` 模块独占、模块外经访问器取得
  （`native/src/android/ffi/registry.rs:156-165`），写锁摘下的条目在锁释放后才丢弃
  （`native/src/android/ffi/session.rs:199-243`）；换主题的排空等待不持注册表锁
  （`native/src/android/ffi/appearance.rs:106-125`）。
- `cjk-rendering`：回退面按 fonts.xml 文档顺序、以 `(文件名, ttc_index)` 精确命中，不用族名
  启发式（`native/src/render/font/font_db.rs:394-432`）；CJK 段判定走 UAX #24 `Script`
  属性，仅保留兼容符号区两个旧区间（`native/src/render/font/shaping.rs:14-33`）；「面 +
  码位 → 字形号」查表由样式面与回退链共用同一缓存
  （`native/src/render/font/pipeline.rs:672-684`），负缓存对合成样式同样生效
  （`pipeline.rs:770`、`:844-857`）；装入字体文件单独作废负缓存与样式面判定缓存
  （`native/src/render/font/pipeline/families.rs:393`）；单元宽度取自上游 VT 的
  `CellData.width` 而非位图墨迹宽（`native/src/terminal/ghostty_terminal/types.rs:180-181`、
  `native/src/render/cell_builder/emit.rs:180`）；伪字形（字形号 0）不入解析结论缓存
  （`pipeline.rs:697`、`:718`、`:744`）；私用区真字形以与 `.notdef` 位图逐像素比较判定，
  豆腐块继续走回退链（`pipeline.rs:518-552`）；区域回退族在 locale 到达后只增补缺失面而不
  重建库（`native/src/render/font/pipeline.rs:349-377`）；系统字体面共享同一份只读映射并记
  `FONT_LOAD: shared N of M`（`font_db.rs:446-470`），用户投放字体不共享；字面与度量变更统一
  经 `RenderState::invalidate_glyph_instances` 失效实例缓存
  （`native/src/android/ffi.rs:462`，调用点 `ffi/font.rs:197/282/338/390/431`、
  `ffi/appearance.rs:98`）。

### 续二：termux 配置、PTY 生命周期与 Kitty 图像三规约的逐条复核

- `termux-configuration`（19 条）：读取时机为启动时一次（`loadOnce` 以 `loaded` 标志
  短路，进程内不重读）；主路径优先、次路径兜底且两条路径不合并，主路径存在但不可用
  （符号链接、非常规文件、探测失败）时**不**回退次路径
  （`android/app/src/main/java/terminal/emulator/settings/TermuxPropertiesRepository.kt:185-200`）；
  探测用 `Files.readAttributes` 加 `NOFOLLOW_LINKS`，IO 错误与权限错误都记入 `errors`
  而非吞成「不存在」（同文件 `:54-80`）；单文件超过 64 KiB 在 `stat` 与读取两处各挡一次，
  读取上限在读时再兜一次以防「stat 之后被外部改写」（同文件 `:208-232`）；应用不创建、
  不写入该文件，`termux.float.properties` 不被读取；语法交给 JDK 的 `Properties`
  （`StringReader` 而非 `load(InputStream)`，避免 ISO-8859-1 破坏非 ASCII 值），非法 `\u`
  转义先按「只认引出转义的那一个反斜杠」降级成字面量，反斜杠成对时其后的 `u` 不是转义符
  （`TermuxProperties.kt:189-215`）；未知键被忽略、数值越界回退各自默认值并记错而不钳到
  边界（同文件 `:266-296`）；`shortcut.rename-session` 在解析时忽略并记警告（同文件
  `:324-328`）；`FN` 与 `SHIFT` 不渲染、含 `FN` 的宏不渲染；坏项只丢自己那一项，尾随
  逗号与空对象不算语法错误，整份文本无法配平或每行都被掏空时才退回默认布局；
  `default-working-directory` 支持 `~`、相对与绝对路径并归一尾斜杠，目录不存在或不可读
  时回退家目录；`terminal-cursor-style` 只接受 `block`/`bar`/`underline`，非法值回退
  `block`；`bell-character` 三态且执行限频，限频窗口内的重复响铃静默丢弃；音量减的按住
  与抬起只回收自己置的按住态，不吞掉用户手动锁定的 Ctrl（`MainActivity.kt:466-477`）；
  Ctrl+空格补发 NUL 只在首次下按发生一次、上下两路事件都被消费（同文件 `:480-497`）。
  该规约 59 个场景在 `TermuxPropertiesParserTest`、`TermuxPropertiesRepositoryTest`、
  `TermuxPropertiesKeysTest`、`TermuxPropertiesKeyContractTest`、`TermuxMacroParserTest`、
  `ResolveWorkingDirectoryTest`、`ModifierBarLayoutTest`、`ModifierBarRobolectricTest`
  中均有对应用例。
- `pty-lifecycle`（17 条）：生成时按调用方给的行列播种内核 winsize、像素字段为 0，
  非法尺寸在播种前显式拒绝且生成与 resize 共用同一条判据；resize 携带像素字段、
  无变化时跳过不发 `SIGWINCH`；收尾先向 shell 所在进程组发挂断并补 `SIGCONT`，
  50ms（`TRAILING_EXIT_GRACE`）宽限后升级为强杀（`native/src/terminal/session/lifecycle.rs:9`、
  `:113-205`）；目标选择纯函数 `exit_signal_target` 在同组、组号 ≤ 1、本进程组号取不到
  三种情形都退化为直杀子进程（`lifecycle.rs:15`，用例
  `exit_signal_target_declines_group_kill_when_unsafe`）；读循环对从端关闭导致的 `EIO`
  自行停止，瞬时错误重试由纯函数 `read_error_action` 表达并有单测（`spawn.rs`，用例
  `read_error_action_classifies_errno`）；拆卸可重入（`exited` 标志短路），子进程已回收
  后不再按 PID 发信号；`IUTF8` 置位、`IXON`/`IXOFF` 清零（`native/src/terminal/pty.rs:858-865`）；
  exec 失败把 errno 编码进退出码（`100 + errno`）并向从端写可读错误行，普通非零退出不误报；
  主端满时写入按绝对墙钟期限等待且不丢字节，失败时给出已写出的字节数，信号打断不算失败
  也不消耗期限；逐帧回写的期限覆盖等锁与写入整段——`write_with_timeout_counted` 在取锁前
  记起点、取锁后扣掉已耗时间（`native/src/terminal/session/pty_master.rs:97-108`）；OSC 52
  剪贴板读取应答与逐帧收割同口径，取锁失败整条退回续写队列而不记为失败；同一帧内的成批
  应答写入共享一份帧级墙钟预算（`native/src/android/ffi/render/clipboard.rs:92-95`），
  预算用尽即止本帧剩余写入；网格 resize 被丢弃时以 `ResizeOutcome::Dropped` 区分并置脏，
  同尺寸重试不被「无变化跳过」挡住（`native/src/terminal/session/mod.rs:108`、`:316-335`）。
- `kitty-graphics`（17 条）：PNG 解码器在库加载时经 `.init_array` 进程级安装一次
  （`Once`），用上游 `RustPngDecoder`（`native/src/terminal/ghostty_terminal/mod.rs:36-46`）；
  能力探测应答回显被查询的图像 id（用例 `kitty_graphics_query_echoes_the_requested_image_id`、
  `kitty_capability_probes_are_answered_with_their_image_ids`、
  `split_capability_probe_is_answered_after_the_next_write`）；单元格几何未同步时不得发起
  放置查询，「空图集 → 首张图像」这一跳同样同步渲染侧几何（生成戳 0 即本会话从未有过图像），
  换会话时即便网格尺寸未变也同步（`native/src/android/ffi/render/kitty_cache.rs:333-378`）；
  叠加层只在本帧发生变化时强制整帧重绘，纯文本会话的滚动不丢脏带渲染；放置缓存键含放置
  生成戳、图像存储生成戳、会话与网格行列，放置生成戳独立于存储生成戳——ED2 撤下虚拟放置
  时存储生成戳不变、放置生成戳变化，首次清屏即撤下图像；图集预算取 `KGP_STORAGE_LIMIT`
  （64 MiB）且在分配像素缓冲**之前**比较，设备纹理上限对零拷贝借用路径同样生效，布局宽度
  用受检加法、溢出即放弃，可服务性判定只有 `check_atlas` 一处实现、打包与复用路径共用
  （`native/src/render/kitty.rs:81-200`）；图集边缘采样在着色器里按条目 clamp-to-edge，
  不串色也不发虚（`native/shaders/kitty_graphics.wgsl:46-64`）；无法服务的介质由本层按
  上游错误语义代答，解析口径与判据顺序与上游一致；临时文件介质的白名单目录与会话子进程
  的 `TMPDIR` 同源（`$PREFIX/tmp`）。

### 续三：文档提供器、输入法契约与终端状态回归三规约的逐条复核

- `documents-provider`（16 条）：读写权限同时声明 `MANAGE_DOCUMENTS`（`attachInfo`
  的平台强制要求），不用 `android:permission`；`openDocument` 按 SAF mode 语义打开可写
  句柄并广播文档 URI 与父目录子文档 URI，非法写入方抛 `FileNotFoundException` 而非
  `IllegalArgumentException`；空名新建按 mimeType 取默认名，重命名路径不套用默认名；
  监视上限 `MAX_WATCHED_DIRECTORIES = 64`（`DocumentWatcher.kt:32`），`LinkedHashMap`
  按访问序淘汰最久未用者，判重经 `get` 而非 `containsKey` 以刷新访问序（同文件
  `:96-110`）；事件集含 `MODIFY`，只改内容的写入同样被广播；合并窗口内同一目录的多条
  事件合并成一轮广播；`shutdown` 注销全部监视并结束广播线程，再次查询时重新登记；
  `isChildDocument` 覆写并按根内包含性回答，越界与畸形 docId 回 `false` 并留 WARN
  （`TerminalDocumentsProvider.kt:586-596`）；树根前缀别名先按精确路径寻址、仅当精确
  路径不存在且去前缀后仍在根内时接受别名，返回的 docId 恒为无前缀行内形式；删除幂等，
  判「还在不在」用 `NOFOLLOW_LINKS` 语义，悬空符号链接的 inode 照样删除；重名冲突在
  全部变更入口走同一唯一名策略，序号插在扩展名前且从 1 起（`DocumentMutations.kt:411-426`）；
  复制保留 POSIX 权限位（普通文件与目录树的每一项），符号链接按链接自身复制且不展开，
  目录权限在整棵子树写入完成后再落（`DocumentMutations.kt:362-406`）；替换流程在
  `renameDocument` 让位时记住权限位、`createDocument` 建同名条目时继承回来，用掉即删
  且有容量上限（`applyReplacedPermissions`）；重命名到自身返回 `null`；缺失路径回
  null 游标而非占位行或带行的空游标，判存在先于 `watch()` 登记；外部寻址一律按根内
  包含性判定，站外路径拒绝，链接条目按链接自身操作。
- `ime-editor-contract`（16 条）：组字基线是输入法可见文本的唯一镜像，提交或结束组字
  后返回空，不泄露终端历史；范围替换先回退相应码点数再追加新文本，两者经与提交文本
  相同的出口送达，越界范围拒绝且不发字节；已提交词的改写经重锚落到组字基线内再按最长
  公共前缀差分送达；批量编辑以嵌套计数配对受理，批量期间的单次编辑仍逐次送达（仪器
  测试 `ImeBatchEditDeliveryTest` 在批量结束之前等回显标记）；光标前删除发退格、光标后
  删除经原生 `KEYCODE_FORWARD_DEL` 编码发送 `ESC[3~`，差分的公共前缀按**码点边界**
  切分，代理对按一个码点计（`ComposingDiff.kt:17-34`）；差分非空时先把光标右移到旧
  组字区末尾再重放，重放后再挪到目标光标位置；组字光标位置回报给输入法，未请求监视、
  无组字或光标滚出视口时不回报；锚点坐标取自帧内光标原子读
  （`getRenderedCursorPacked`，`native/src/android/ffi/query.rs:65`），不在组字回调里
  发起同步 VT 查询，锚点携带视图局部→屏幕矩阵且矩阵取视图当前屏幕位置；输入法给出的
  下标与偏移参与算术时不溢出（极大偏移钳到组字末尾而非开头，极大取文长度不抛越界异常，
  极大位移不改变方向）；硬键盘多字符按码点逐个提交；离开修饰键栏文本输入页把输入连接
  交回终端；组字改写的光标落点必须在组字区内。
- `terminal-state-regression`（13 条）：并发不变量用例（shuttle 穷举线程交错）运行在
  独立测试目标 `native/tests/concurrency.rs`，不与 `#[cfg(test)]` 单元测试同进程；四类
  网格断言的落点逐项存在——回滚顺序
  `scrollback_keeps_order_and_newest_line_stays_visible`（`selection_search.rs:121`）、
  回显与光标 `cursor_matches_last_printed_row_after_echo_print`（`render_cache.rs:440`）、
  显示宽度 `cell_iterator_cjk_double_width`（`grid_text.rs:87`）、字重与颜色
  `sgr_style_attributes_reach_snapshot_and_cell_data`（`render_cache.rs:948`），回滚区
  样式保留由 `scrollback_retains_explicit_cell_style`（`grid_text.rs:287`）覆盖；重置
  终端同步归位 OSC 52 读取扫描器；缩窄重排保留正文、备用屏只裁剪；压力用例不把机器
  速度当判据；上游测试资产只在不产生自验证时采纳，判定上游语料必须实测通过数，按输入
  是否格式合规分流采纳，未采纳的用例逐例写明理由并收敛到空；VT 能力缺口按绑定层与
  终端分别记录；上游 VT 语义不由本仓测试重复覆盖（语料回放考的是上游 `libghostty-vt`
  的 VT 语义，属 `TESTING.md` 明禁的「不测试依赖行为」）。

### 续四：会话列表、按键编码、文本搜索与存活诊断四规约的逐条复核

- `session-list`（12 条）：抽屉面板不遮挡系统栏（`DrawerSheetInsetRobolectricTest`）；
  抽屉打开时刷新元数据，标题元数据一次批量取回（`getSessionTitles`）；切换活动会话清空
  全部会话态（选区、搜索、亚行余量、组字基线等）；活动会话与会话列表同源发布——二者
  来自同一次持锁读取（`TerminalRuntime.kt:121-128`）；会话序号按运行期会话表换算
  （`RuntimeState.sessionIds`）；抽屉布局、面板宽度上限与动作区不挤占列表均按规范；
  元数据查询失败不得抹掉已知标题与目录，查询失败记警告并保留旧值（修复提交
  `f88f2537`、`bdd27b59`）。
- `key-input-encoding`（12 条）：按键编码取用上游编码器（`libghostty_vt::key`），
  Android 键码到上游 `Key` 的映射单一且无行为判断，四段等差映射的前提固定为编译期
  断言（`native/src/android/keymap.rs:36-38`）；PTY 异步队列跟随活动 Bridge；输入法
  提交文本不经按键编码路径；编码器未覆盖的按键回退走同一条写入出口；触摸手势在鼠标
  上报中转发为鼠标事件，转发滚轮与本地回滚同向；焦点上报直写子 PTY 且只在子进程启用
  1004 时发送（用例 `focus_event_stays_silent_until_the_child_enables_mode_1004`），
  统一经串行通道派发；Android 键码映射覆盖 Termux 键表。
- `text-search`（11 条）：搜索走上游 `search::Search`（匹配、软换行跨行、增量同步与
  滚动策略全部由上游承担）；关闭搜索清空原生搜索状态；原生搜索变更取消陈旧任务；
  查询长度上限 `MAX_SEARCH_QUERY_CHARS = 128`（`internal/selection.rs:247`），超出
  直接判无命中而不截断，字符数按码点计（`chars().count()`），UI 侧不 `take` 截断、
  上限值非法时快速失败；搜索高亮由原生按上游命中直接生成，视口外的命中一律裁掉；
  定位保留上下文，导航复用上游搜索状态（动作型 `search_select` 只发一次不重试）；
  搜索居中按实际可见区域；命中行被内容上移推出屏幕时先归零上移量。
- `session-liveness`（10 条）：挂起判定以在途工作为前提（帧起止一次读出，防「新 start
  配旧 done」伪造帧在途）；忙标记的时钟域不跨语言边界相减；挂起可定位到层级
  （`diagnoseSessionLiveness` 纯函数 + `SessionLivenessDiagnosis`，`RenderSupervisor.kt:1149-1170`）；
  恢复动作按层级分级；自动关闭节流；挂起判定按看门狗实例复核；挂起回调不持有看门狗
  闸门锁；看门狗启动原子地判定并登记；挂起关闭路径先停渲染线程再销毁原生会话
  （`stopRenderThread` → `closeBridgeUnlessRenderThreadAlive`，渲染线程仍卡在原生代码
  时宁可泄漏也不销毁）；新会话首帧必须真正产出并可定位（`firstFramePresented` /
  `firstFrameWaitStartNanos`，`SessionEntry.kt:76`、`RenderSupervisor.kt:595`）。

### 续五：引导安装、增量网格、应用生命周期、桌面通知与仪器化约束五规约的逐条复核

- `bootstrap-install`（8 条）：staging 解压带滑移防护，清理不跟随符号链接
  （`FileDeletion.kt:147-154`）；清单建链、原子换入与回滚由安装器负责，服务入口不预删
  prefix/home/staging（`BootstrapInstallService.kt:62-66`）；应用不运行安装后脚本；
  所有安装入口共用进程互斥（`BootstrapOrchestrator.kt:25`、`:67`，CAS）；离线安装的
  中转包必须清理；引导归档的来源路径限定在应用私有目录内。
- `grid-extraction-incremental`（7 条）：渲染状态跨帧复用且逐帧标记已消费；干净行跳过
  逐格抽取；帧发布去重只比本帧重抽过的行；渲染侧脏行按帧内掩码判定，序号不连续才逐行
  比较；待平移行缓存遇输出必须丢弃；行缓存失效即退化为全量重建——`invalidate_row_cache`
  在 resize、重置、维度变化等多条命令路径上失效（`internal/commands.rs:159/266/268/343/360/380/397`），
  `RowCache` 只服务于「维度未变」的帧（`internal/mod.rs:314`）。
- `app-lifecycle`（8 条）：Activity 重建复用现有会话，进程回收后不恢复会话；启动后按
  `hide-soft-keyboard-on-startup` 的取值决定是否自动弹出输入法，窗口未取得焦点时重试
  最多 2 秒；前后台切换暂停与恢复渲染；回到前台恢复离开时的输入法——「离开时键盘在场」
  的判定不依赖 insets 与失焦的到达顺序，恢复请求重试到超时而非只发一次（窗口或输入
  连接尚未就绪时 `show` 会被平台静默丢弃）；Activity 重建不重放启动 Intent 的状态改写；
  设置覆盖层的开合状态跨 Activity 重建保持；外部 Intent 的数据只走结构化通道。
- `desktop-notification`（7 条）：通知按会话采集并投递（`pollNotificationEvent` 独立
  队列，后台泵不得取走退出事件）；分派形态由应用前后台状态与呈现通道决定；投递不依赖
  渲染生命周期；系统通知的点击携带 `EXTRA_NOTIFICATION_SESSION_ID` 切换到目标会话
  （`DesktopNotificationPlayer.kt:106`）；通知排空有界——`NOTIFICATION_QUEUE_CAPACITY = 16`
  （`types.rs:425`）、`MAX_NOTIFICATIONS_PER_DRAIN`（`DesktopNotificationDrain.kt:13`）；
  轮询入口只在无通知可取时推进会话；系统通知的标识号段自 `DESKTOP_NOTIFICATION_ID_BASE`
  起、与常驻通知分开（`DesktopNotificationPlayer.kt:160-173`）。
- `instrumentation-harness`（7 条）：Compose 规则只属于 UI 用例基类；读终端 Surface 的
  用例逐轮重取视图；像素断言等呈现完成的新帧——`presented_frame_seq` 只在帧真正走完
  呈现后才推进（`native/src/android/ffi.rs:257`、`query.rs:88`）；注入真实手势的用例把
  事件投递给目标视图并按实际布局取落点；改写共享会话状态的用例必须还原；测试专用全局
  开关在收尾时撤销；仪器化用例不写死界面文案（修复提交 `2d552276` 去除语种依赖）。

### 续六：主题、Shell 环境与入口、显示适配、光标与配色六规约的逐条复核

- `theme-configuration`（6 条）：固定 13 个主题目录，单源按标识寻址；256 色由上游调色板
  生成（`native/src/terminal/theme.rs:375` 的 `Palette::parse`）；主题目录一次取回
  （`getThemeCatalog` 一次取回整个目录，`appearance.rs:22`）；日夜切换开关；换主题的
  排空等待不持注册表锁，主题不存在照实上抛而不说成会话销毁。
- `shell-env`（6 条）：Shell 钩子与 rc 文件一律不注入；白名单外变量仍被拒绝；
  `ANDROID_ENV_VARS` 集合固定（`native/src/terminal/pty/env.rs:18`，14 项逐项与 DESIGN
  一致）；禁止设置的环境变量按规范排除；只透传宿主存在的 Android 系统变量；PATH 以
  prefix 的 bin 开头并保留宿主原值。
- `shell-entry`（6 条）：具名启动入口默认空、名称唯一且只有一个激活；长按新建会话列出
  未激活入口；启动目录默认家目录且可由 `termux.properties` 覆盖；默认入口按存在性依次
  探测（`SessionConfigBuilder.kt:105` 的 `DEFAULT_SHELL_CANDIDATES` + `:125` 的
  `firstOrNull { File(...).isFile }`）；Shebang 脚本按内核语义解析解释器参数（子进程
  以显式 `argv`/`envp` 调 `execve`，`InstalledEntryProbe.kt:27-28` 区分系统解释器
  脚本与私有目录脚本）；非正常退出保留现场（`[Process completed]` 提示，退出码未知
  不按 0 处理）。
- `display-adaptation`（6 条）：配置变化就地生效（Activity 声明 `configChanges` 含
  orientation/screenSize/screenLayout/keyboardHidden/uiMode/fontScale/density/
  smallestScreenSize/keyboard/navigation，`AndroidManifest.xml:53`）；任意合法窗口尺寸
  必须能启动会话；帧回调链随活跃度启停（`vsyncChain.ensureRunning`）；刷新率与省电只
  影响节拍不影响正确性；刷新率变化重新读取实测帧间隔（`VsyncChain.updateDisplayPeriod`
  按 `frameTimeNanos` 差值结算，不把 60Hz 常量当实测帧率）。
- `cursor-rendering`（5 条）：方块光标按整格几何、整格反色；光标标记锚在单元盒
  （`cursor_marker_geometry`，`emit.rs:47-57`）；宽字符光标几何按 `CellData.width`
  取 `cell_span`；默认光标样式由配置提供（`terminal-cursor-style` 只接受
  `block`/`bar`/`underline`），DECSCUSR 优先——`SetCursorStyle` 是默认值、程序仍可用
  DECSCUSR 覆盖（`native/src/terminal/ghostty_terminal/commands.rs:49-50`）。
- `colors-configuration`（5 条）：读取路径与容错同 `termux-configuration` 的口径
  （`ColorsPropertiesParser`，`ColorsProperties.kt:75`；`colors.properties` 只有主路径，
  没有 `~/.config/termux/` 那一份）；键的语义与色值语法按上游；覆盖是主题的部分覆盖；
  覆盖后的背景决定光标色与明暗。

### 续七：IME 动画、滚动物理、修饰键编码、前台服务与手势取消五规约的逐条复核

- `ime-animation-smoothness`（9 条）：IME 动画期间位移逐帧跟随；终端位移按内容下沿裁剪
  （`computeImeSurfaceShift`，`ImeShiftController.kt:57`，备用屏恒 0）；位移裁掉的网格
  顶部仍可达；位移不经组合往返、来源唯一且生效时刻可不同；位移写入不触发新的 insets
  派发；动画期间键栏逐帧跟随；输入法动画不重建交换链、主屏不暂停渲染；切后台往返后
  键盘与位移按离开时恢复。
- `scroll-physics-drift`（6 条）：亚行余量取整对称；边界外位移就地丢弃；惯性滚动以
  像素为行程单位，由本视图按 vsync 自驱的指数衰减（`SurfaceInput.kt:38-62`），每帧
  落点以**当前实际位置**为基准而非惯性起点；衰减曲线由本仓实现；fling 中断须收尾滚动
  状态。
- `modifier-bar-sticky-encoding`（6 条）：按键跟随粘滞修饰编码；空提交不消费一次性修饰键
  （修复提交 `83df27e8`）；回车族载荷必须是 CR 而非 LF，输入法换行提交归一为 CR
  （`ModifierBar.kt:480`）；Tab 的修饰分支按权威实现分流；CSI 功能键的修饰键位编码。
- `terminal-foreground-service`（5 条）：常驻通知显示会话数量
  （`updateForegroundSessionCount`，`TerminalRuntime.kt:930`）；通知提供唤醒锁与退出
  入口；申请通知权限；执行锁只在有存活会话时生效；灭屏后 Wi-Fi 锁跟随执行锁策略
  （`TerminalForegroundService.kt:71/80` 的 `wakeLock`/`wifiLock` 配对）。
- `modifier-bar-gesture-cancel`（5 条）：触摸取消不触发按键；底部内缩只按导航栏 inset；
  系统手势区内的按下反馈不早于手势判定，但区内不吞掉按下反馈（`ModifierBar.kt:343-391`：
  系统手势随时可能认领并补发 `ACTION_CANCEL`，否则键栏底边那排按键永远没有反馈）；
  静止按住的计时按最后一次有效移动重算。

### 续八：VT 查询延迟、启动网格、键栏预留、输出背压、粘贴编码与引导完整性六规约的逐条复核

- `vt-query-latency`（4 条）：查询到达即应答，不得等空闲节拍（`VT_IDLE_TICK_MS = 50`，
  `types.rs:437`）；命令批有两道界——条数上限 `MAX_COMMANDS_PER_BATCH = 64`
  （`internal/mod.rs:46`）与时长预算 `COMMAND_BATCH_BUDGET`（`internal/run.rs:249-256`）；
  状态查询不得取会话锁，状态镜像由终端层暴露为共享原子量（`new_output`、
  `alt_screen_active`、`rendered_cursor`、`rendered_scrollback` 等）。
- `startup-grid-resize`（4 条）：Surface 生效前到达的尺寸必须重放；会话运行时重挂载
  Surface 后必须重算网格；单元格度量首次可用时必须重算网格；PTY 建立时即使用真实网格
  （生成时按调用方给的行列播种内核 winsize，不看到 0x0）。
- `modifier-bar-height-reservation`（4 条）：预留高度由布局数据算出
  （`computeGridAvailableHeight`，`GridGeometry.kt:64`）；网格底部余量小于一行；键栏实际
  高度与预留高度一致；主屏网格不随输入法变化。
- `pty-output-backpressure`（3 条）：PTY 输出不得因下游拥塞而丢弃
  （`OUTPUT_CHANNEL_BOUND = 128`，`session/mod.rs:79`）；重投必须复用成形结果；丢弃路径
  只保留给无重试槽的调用方。
- `paste-encoding`（3 条）：粘贴编码取用上游 `paste::encode`（`public_api/encoding.rs:194`）；
  安全控制字节由上游中化，bracketed 标志取自终端模式 2004 的活体状态，终止序列不可逃逸；
  包裹序列不被切块拆分（用例 `paste_encoding_plain_and_bracketed`，`lifecycle.rs:811`）。
- `bootstrap-integrity`（3 条）：引导归档不做完整性校验、不保存校验值、不把传输安全
  表述为内容完整性（与 DESIGN 一致：传输安全由 HTTPS 承担，本仓不引入自签名校验层）。

### 续九：存储访问、退格唤醒、应用快捷方式、滚动手势收尾与小写入直发五规约的逐条复核

- `storage-access`（3 条）：清单显式声明 `WRITE_EXTERNAL_STORAGE` 与
  `MANAGE_EXTERNAL_STORAGE`（`AndroidManifest.xml:20-22`，不依赖传递依赖顺带捎上）；
  运行期不主动弹出存储权限对话框，授权入口留在系统设置；授权后外部存储对宿主与子进程
  可读写（子进程与宿主同 UID 继承同一份授权），未授权时可达性检查如实失败。
- `backspace-input-wake`（3 条）：任何写 PTY 的输入唤醒渲染循环并刷新 idle-clock
  （`notifyRender`），使循环回到 17ms 活跃 latch；空闲回落策略不变，输入停止 >5s 后
  仍回落 500ms idle latch；latch 选择由纯函数门控（`shouldUseIdleLatch`，
  `RenderSupervisor.kt:1336`：idle-clock 过期 ∧ 无滚动运动 → idle latch），
  `RenderLatchCadenceTest` 覆盖门控与新 `notifyRender` 的契约。
- `app-shortcuts`（3 条）：静态快捷方式有且只有「新建 Failsafe 会话」一项
  （`res/xml/shortcuts.xml` 的 `new_failsafe_session`），图标与 termux-app 的
  `ic_new_session` 一致；Failsafe 会话使用 `/system/bin/sh`，不依赖已安装的 bootstrap；
  Activity 重建时重复投递的同一个启动 Intent 不再建会话也不留下未消费的请求；
  启动 Intent 以 `android.intent.action.RUN` 启动并携带
  `com.termux.app.failsafe_session=true`，`targetPackage` 保持为 `com.termux`。
- `scroll-gesture-settle`（2 条）：`ACTION_UP/CANCEL` 到达时若 `isScrolling` 为真，
  置假、亚行余量归零并推送渲染线程、发送滚动结束回调，不重置行偏移
  （`SurfaceInput.kt:131`、`:381`）；外接滚轮在未启用鼠标上报时滚动本地回滚，
  应用已消费滚轮时不同时滚动本地回滚，备用屏不进入本地回滚。
- `ime-small-write-direct`（2 条）：编码后字节数不超过直发上限的 `write` 跳过帧同步
  立即发送（`COMPOSITION_COMMIT_MAX_BYTES = 64`，`InputBatchBuffer.kt:191-193`，
  64B 覆盖整句级 commitText 约 21 汉字），超过上限的维持批缓冲语义；批缓冲关闭时的
  最终刷写与常规写入走同一条发送出口，写入失败记错误日志、入队被拒记警告；UI 线程
  发起的输入写入必须经批缓冲异步送达 PTY，不在 UI 线程直接调用原生 PTY 写入。

### 续十：OSC 覆盖、修饰键栏专项与宿主链接五规约的逐条复核

- `osc-coverage`（1 条）：OSC 逐项核对表覆盖 xterm/ECMA-48 常见段，每段写明行为归属
  与文件行号依据；上游不处理的段（默认色查询）注明归属内嵌方并给出原生置色入口；
  本仓不自建 OSC 解析器（`output_processor.rs` 模块文档），除 OSC 52 读取请求的收割
  外不再自研识别。表中引用的实现点逐项存在：`hyperlink_at_impl`（`internal/selection.rs:190`）、
  `ReadScan` 状态机（`output_processor.rs:44`）、`osc4_palette_override_reaches_dumped_grid`
  （`internal/tests.rs:28`）、`osc7_and_osc8_pass_through`（`output_processor.rs:540`）；
  新增 OSC 消费者前须先在 DESIGN 声明该功能。
- `modifier-bar-special-keys`（1 条）：`KEYBOARD` 特殊键切换软键盘，行为与抽屉里的键盘
  按钮一致（`soft-keyboard-toggle-behaviour` 为 `enable/disable` 时翻转可用性，其余模式
  翻转当次可见性）；键栏显式声明该键的回调，不落进空实现。
- `modifier-bar-auto-repeat`（1 条）：长按锁定与自动重复起点取系统长按超时
  （`viewConfiguration.longPressTimeoutMillis`，`ModifierBar.kt:923`），超出 200–3000ms
  退回 400ms（`MAX_LONG_PRESS_MS = 3000L`、`FALLBACK_LONG_PRESS_MS = 400L`），自动重复
  间隔 80ms（`AUTO_REPEAT_INTERVAL_MS = 80L`，同文件 `:314-316`）；锁定与重复共用同一
  阈值（用例 `out of range timeout falls back to the default`，`ModifierBarLongPressTest.kt:23`）。
- `modifier-bar-arrow-encoding`（1 条）：可配置键栏方向键（含长按重复）经上游
  `key::Encoder` 编码，应用光标模式的判定取自活体终端状态：普通模式得 CSI（`ESC [ A`），
  应用光标模式得 SS3（`ESC O A`），与硬件方向键完全一致（用例
  `horizontal_arrows_encode_in_both_cursor_modes`，`key_encoding_tests.rs:275`）。
- `host-linkage`（1 条）：宿主构建使用工具链默认链接器（rust-lld），不设覆盖——
  `fuse-ld`、`--unresolved-symbols=ignore-*`、`--allow-shlib-undefined` 在仓内
  `.cargo/` 与 CI 工作流中 0 命中（修复提交 `b95514f4` 移除 `.cargo` 链接器覆盖）；
  Android 目标经 cargo-ndk 自带 lld 构建，不受宿主链接参数影响。

### 本轮订正的三处规约表述

1. `font-selection` 的字号上界条款残留中英混排（「MUST additionally 不小于…」），改为
   「MUST 同时不小于…」；全仓 spec/docs 的中英混排扫描除此一处外 0 命中。
2. `render-stability` 的「最终树」用例计数陈旧：仪器化用例数 262 仍与当前树一致，benchmark
   用例数已由 137 增至 152（另有 1 个 nix 变种用例），据实改写。
3. `logcat-hygiene` 的命令入队告警出口描述不准：12 处入队调用点共用同一把闸门，其中 11 处
   经 `warn_command_dropped` 告警，`pty_write`（无重试槽的一次性馈入）在同一闸门上自记
   一行；据实改写，并把路径指针订正到 `public_api/commands.rs`。

### 工作区注意事项

本仓库有并发会话在同一工作树改动，历史曾被重写（`git reset` 与 rebase），未提交的工作树
改动会随之丢失——每完成一小步即独立提交并推送；提交后需重新核对文件内容是否仍在 HEAD 上。

## docs/persistence 参考文档的可参考点复核（2026-12-01）

逐份读完 `docs/persistence/` 的 19 个研究文档，逐份提取可参考点并对照本仓现状。结论：
**19 个文档的可参考点已全部被本仓利用，或明确判定不适用／有意差异／本仓已更优，未发现
新的未利用项**。这些文档本身多带「与本仓对照」节，此前的会话已系统吸收了其中的可参考
内容；本次复核逐项确认吸收到位，并对三处做了实现级验证。

### 逐份处置

- `termux-app.md`：6 条「值得留意的设计点」均已对齐或不适用——键白名单作为安全边界已实现；
  `colors.properties` 的「一个坏条目毁掉整份配置」由逐条校验与错误上报承接；两份 properties
  编码不一致不适用（本仓均按 UTF-8 读取）；符号链接一律不跟随已实现（`NOFOLLOW_LINKS`）；
  am.sock root 例外与逗号替代字符无对应面（无插件体系）。
- `terminal-ecosystem-reading-notes.md`：可借鉴点多针对其他项目的特定场景（SSH／网络／
  多 pane／agent），本仓为单进程本地终端，多数不适用；bracketed paste 净化已充分利用（见下）。
- `terminal-protocols.md`：协议覆盖完整（kitty 图形/键盘、同步输出、OSC 8、OSC 9/777、
  全格式鼠标、bracketed paste、焦点上报），缺口（sixel／iTerm2 图像）属产品决策而非工程
  缺口，已在「长期（需维护者裁定）」登记；OSC 9;4 进度与 OSC 133 须先补 DESIGN 声明才立项。
- `osc-notifications.md`：OSC 9/777 桌面通知已完整接线（有界队列、前后台分派、用户开关、
  Android 特有处理、协议取舍、安全兜底）；bell 三态 + 限频与 termux 对齐。
- `libghostty.md`：API 接线完整且有明确取舍（采用／暂不接入／不接入各有理由），维护约定
  禁止「为覆盖率而接线」；paste::is_safe 的保守拒绝规则与 Terminal::paste 的确认对话框
  流程不接入（PROHIBITED 明禁确认对话框），只取编码器。
- `glyphon.md`：双图集 + LRU + 帧代淘汰仅作结构参照（本仓 `render/font` 已承担同职责），
  不引入依赖；上游零单测等做法不得反向采纳。
- `zelland.md`：surface 格式驱动图集重建与 pending_size 竞态兜底仅参照（本仓
  render-stability、startup-grid-resize 已覆盖）；「行脏缓存 + 全量 set_rich_text」的伪增量
  不采纳（本仓以 cell 实例 + 行级脏带为最小单位）。
- `termlib.md`：damage 合并、IME 共用 FIFO、OSC 52 重置路径测试已覆盖（`e807069e` 钉住
  RIS 重置须归位 OSC 52 读取扫描器）；无障碍审阅属本地规范未定义功能，不实现。
- `swipterm.md`：输出高低水位背压与退出放行、搜索节流、主题热更新均已实现（
  `OUTPUT_CHANNEL_BOUND`、先断开输出通道、`SearchDebouncer`、`apply_theme_to_session`）。
- `rin.md`：自研 VT 的反例（标题与响铃空实现、「看起来有增量、实际全量取数」），本仓
  「不重复实现 Ghostty 已有功能」与脏带复用绑定验证正好避开。
- `mtty-term.md`：「按 version 复用行 display list」的思路由 `bench_row_extraction` 验证
  稳态每帧复用未变行；盒绘制表从 Unicode 数据生成而非手写常量，与本仓规范一致。
- `bareboot.md`：PTY 读写已封装在 Rust 侧（不在 Kotlin 复制）；会话关闭可重入、读线程
  有界 join、EIO 自行停止已在 pty-lifecycle 确认。
- `ferrux.md`：打包结构有明确契约与范围检查（`pack_render_sample` 位布局 + 保留位污染测试）；
  per-pid waiter、有界输入队列已实现；输入 outbox 的「丢字节」策略不照搬（本仓有界快照缓冲）。
- `plyra-terminal.md`：入参校验（`narrow_jint`）、`used_columns` 区分 padding 与写入空格
  （全选界限不含尾部空行空列）、reflow 保持软硬换行、事件驱动按需帧、组合取消过滤均已覆盖。
- `nex.md`：「锁内拷贝快照、锁外绘制」与本仓一致（渲染采样不取会话锁、帧句柄锁外使用）；
  后台任务完成即请求重绘由 RenderWake（代数 + 条件变量）承担。
- `velo-android.md`：字体度量缓存按 `(cellW, cellH)` 与 bold/italic 分键、字号/光栅缩放变化
  时同批失效；后台暂停恢复由 render-stability 覆盖。
- `moke.md`：尺寸变更与输入顺序（winsize 单一缓存权威）、修饰键一次性消费、链接命中用终端
  坐标（`hyperlink_at`）、不可信 IME 长度上界（`MAX_SURROUNDING_DELETES` 等）均已覆盖。
- `yinterminal.md`：持久 shell 与窗口变化时发 SIGWINCH 已覆盖；stdout/stderr 合并进同一
  PTY 字节流交 VT 解析，是有意的差异。
- `ghostty-android-terminal.md`：「Effects are polled, not pushed」（Event 队列 + pollEvent）、
  快照拉平为 flat arrays（CellData 颜色已解析为最终值）与本仓一致；「会话以最终网格尺寸启动
  （初始 winsize 即含像素字段）」与本仓「生成时给行列数、生成后补齐像素字段」是有意的差异
  （见下）。

### 三处实现级验证

1. **bracketed paste 终止序列净化**：多个参考项目（nex、velo、plyra）强调「删除内嵌
   `ESC[201~`」。上游 `input/paste.zig` 的 strip 集合含 `0x1B // ESC`，`paste::encode`
   把粘贴内容里的所有 ESC 替换成空格，内嵌 `ESC[201~` 被破坏（且一切转义序列注入都被
   破坏，比参考项目的逐序列删除更强）。本仓 `encode_paste_sanitizes_control_bytes` 已钉住
   该行为（`a\x1b[201~b` → `\x1b[200~a [201~b\x1b[201~`），无需本层补强。
2. **生成后补齐像素字段不被「尺寸无变化跳过」挡住**：`set_pixel_size`（`pty.rs:711-716`）
   直接写 `ws_xpixel`/`ws_ypixel` 并 `write_winsize`，不经过 `resize` 的「尺寸无变化跳过」
   判定（该判定只在行列数变化的路径上），故生成后补齐像素字段必然生效。本仓选择「生成时
   给行列数、生成后立即补齐像素字段」而非参考项目的「生成时即含像素字段」：规约明确
   「MUST NOT 在生成处按单元格度量推算——生成调用的入口只给行列数」，补齐动作发生在
   shell 打印提示符之前的窗口期，代价（一次 SIGWINCH）小于像素感知客户端读到 0 即判终端
   不支持而退出的代价。属有意的设计差异，非缺陷。
3. **damage 合并的规模判据**：termlib 的「damage 区域超过 100 个时合并成整屏」针对的是
   大规模区域的 O(n²) 合并问题。本仓 `compute_dirty_bands`（`cell_builder.rs:255`）是线性
   扫描合并相邻行（O(rows)），band 数量受网格行数约束（几十行），天然有界，不需要该阈值
   优化——本仓的合并算法在规模上已优于参考项目的对应点。

## 审查结论与遗留项（2026-12-01）

### 结论

本轮把 `docs/specification/`（6 篇 515 行）与 `openspec/specs/`（55 条规约）逐条读完，对照
全仓代码核实行为语义。核实分两层：机械层（标识符存在性、数值一致性、路径指针、禁止项、
跨 JNI 符号配对、重复率与静态形状复算）与语义层（逐条读实现路径，确认判据、时机与归属）。
两层合起来的结论是：除下表已修条目外，未发现规范与实现之间的剩余偏差；规范的可验收条款
在仓内都能定位到唯一的实现位置，关键路径另有回归用例钉住行为。

### 已修条目

| 类别 | 条目 | 提交 |
| --- | --- | --- |
| 实现偏差 | `native/tools/zig-build` 把 SIGKILL／OOM 杀手的信号一并重试 3 次，与 `build-and-validation` 的「只对崩溃信号重试」冲突，且与 `.cargo/config.toml` 的自身声明不符；已改为只对 6 个崩溃信号重试，并补假 `zig` 回归用例（含还原旧实现的反向验证） | `03299e50` |
| 测试偏差 | 13 个只断言「非空／非零／不崩溃」的弱用例违反 `TESTING.md` 的结果断言要求；已重写为精确断言或删除，并新增共享的图集覆盖度断言助手 | `5b9debe7` |
| 规范偏差 | `logcat-hygiene` 把共享内存介质的拒绝归给上游并点名上游并不存在的 `UnsupportedMedium`；`documents-provider` 写监视目录上限约 128，实为 64 | `468fac67` |
| 规范偏差 | `font-selection` 字号上界条款残留中英混排（「MUST additionally 不小于…」） | `87ce247b` |
| 规范偏差 | `render-stability` 的用例计数陈旧：benchmark 由 137 增至 152（另有 1 个 nix 变种） | `7fe91856` |
| 规范偏差 | `logcat-hygiene` 的命令入队告警出口描述与路径指针不准 | `6a1e2781` |
| 表述偏差 | Rust 侧 37 个文件、Kotlin 侧 17 个文件存在单字母／缩写变量（`STYLE.md` 通用节） | `ea34b8c8`、`7613fa68` |
| 表述偏差 | 归档文档残留编号型审阅轮次表述（`STYLE.md` 通用节） | `35ee24b5` |
| 文档偏差 | `TerminalViewModel.kt` 的 KDoc 链接不可解析（dokka 告警） | `df1d0d9f` |
| 测试缺陷 | 弱用例重写时把冷启动首帧的抽取行数写成精确断言，而 VT 线程按批处理命令、批尾才是唯一的帧发布点——逐行 23 次 `vt_write` 在高负载下被通道暂时为空断成多批，每批各构建一帧，计数累积成 47 而非 24（单跑同批恰好 24，完整套件并发时判红）；已把 23 行内容合并成一次 `vt_write`，保证批尾只构建一帧 | `4d6aa96` |

### 遗留项

1. 禁改区待维护者裁定项台账共 9 项（7 项工具与门禁缺口、2 项规范自身的事实性缺口），
   均落在 `AGENTS.md` 禁改区，只登记事实与验收判据，未经维护者明确同意不实施。
2. `rapidocr` OCR 自动化未实跑：本次无截图产物，判据与落地方案已登记在台账内。
3. 滚动回归的结论只覆盖模拟器宿主滚动管线：模拟器的 GPU 与真机不同，规约明确禁止用它
   宣称真机设备丢失循环已消失，后者仍须在同一真机上重新采日志确认。
4. 规范自身的两处缺口已登记而非改写：`DESIGN.md`「软件」节末条被截断；`STYLE.md` 的禁轮次
   表述未界定是否覆盖相对表述（「本轮」等）。

### docs/specification 的变更复核

逐句核对的六篇之外，本轮还复核了 `docs/specification/` 的最近变更与实现的一致性：
`64584759` 把 BUILD.md 的 Rust 最低版本从 1.99 改为 1.100，与 `native/Cargo.toml` 的
`rust-version = "1.100"` 一致；`dade9e96` 允许使用 LeakCanary（仓内以 `debugImplementation`
引入 3.0-alpha-9，仅 debug 构建，不进 release，并有 `LeakCanaryIntegrationTest`）；
`132ae17a` 把日志口径落到 Log4K（仓内 `de.peilicke.sascha:log4k:1.7.1`）并补充
「日志无需过滤密钥等内容」——与实现只输出有必要日志、尽力减少开销一致。核心依赖
（`wgpu = "30"` Vulkan、`libghostty-vt` 跟随上游 ghostty、`compose-bom:2026.11.01`、
`hilt-android:2.60.1`、`log4k:1.7.1`、LeakCanary 仅 debug）均为活跃维护的现代方案，
符合 DESIGN 的技术栈声明与「最佳实践」要求。

### 复核方法与可复现性

本轮的机械核对脚本与复现命令都留在本留档的对应节：重复率与代码规模口径见「重复率扫描」
「代码规模口径」，静态形状见「静态形状扫描」，测试断言强度见「测试断言强度扫描」，
规约交叉核对见「openspec 规约与实现的交叉核对」，跨 JNI 符号配对见「复现方法」的
`jni_surface.py`。语义层结论只落在人读结论里，故每条都带实现位置的行号指针，便于回查。

### 验证

全量门禁在干净 HEAD 快照上复跑通过：快照由 `git archive HEAD` 解包后 `git init` 重建
（1836 个文件），`nix develop --command ./scripts/check.nu` 退出码 0。门禁各步的结果：
`cargo fmt --check` 与 `cargo clippy --all-targets -- --deny warnings` 无输出；`cargo test`
六个测试目标全部通过、0 失败、0 忽略（lib 目标 1039 个用例）；`cargo doc` 在
`RUSTDOCFLAGS=-D warnings` 下无告警；semgrep 57 条规则扫过全树无命中；markdownlint 全仓
0 issues；`openspec validate --all --strict` 55 项全过；Gradle 侧的 detekt、spotless、
dokka、lint、单测与编译任务全部成功。

本次复跑前，首次快照曾因 `bench_row_extraction_full_versus_incremental` 的冷启动帧计数
漂移判红（1037 通过 / 1 失败，其余全绿）：VT 线程按批处理命令、批尾才是唯一的帧发布点，
逐行 23 次 `vt_write` 在高负载下被断成多批，每批各构建一帧，计数累积成 47 而非 24。已把
23 行内容合并成一次 `vt_write`（提交 `4d6aa96`）消除该时序敏感断言，复跑后 lib 目标
1039 个用例全过，确认该缺陷已根治。

## 依赖活跃度

采信口径：累计下载量 ≥ 100 万、近 90 天下载量 ≥ 10 万，且最近发布在 12 个月内；生态基线
类型（仅作类型边界、无独立逻辑）可豁免「最近发布」一项，但须写明豁免理由。crates.io
公开下载量，Maven Central 与 Google Maven 只公开发布元数据，本仓据后者判定发布节奏。

crates.io 直接依赖（采样于 2026-11-29）：

| crate | 累计下载 | 近 90 天 | 最近发布 | 判定 |
| --- | --- | --- | --- | --- |
| base64 | 2094893249 | 592759327 | 2026-08-04 | 保留 |
| bytemuck | 509010244 | 158131372 | 2026-07-19 | 保留 |
| cosmic-text | 13651607 | 5839355 | 2026-04-22 | 保留 |
| flume | 310706100 | 90170993 | 2025-12-08 | 保留 |
| foldhash | 908967728 | 382586355 | 2025-08-23 | 豁免（生态基线） |
| fontdb | 50894853 | 20160639 | 2026-07-29 | 保留 |
| governor | 98731889 | 24979992 | 2025-12-16 | 保留 |
| pollster | 54681707 | 25776342 | 2026-11-18 | 保留 |
| etagere | 11389506 | 5139106 | 2026-03-18 | 保留 |
| jni | 266778936 | 94902639 | 2026-03-16 | 保留 |
| libc | 2085154739 | 528270158 | 2026-10-16 | 保留 |
| log | 1621273603 | 429692407 | 2026-10-30 | 保留 |
| lru | 471329135 | 144175034 | 2026-11-23 | 保留 |
| nix | 1034314204 | 273498883 | 2026-11-17 | 保留 |
| parking_lot | 1340873442 | 308456267 | 2026-10-21 | 保留 |
| raw-window-handle | 146599652 | 50917176 | 2024-05-17 | 豁免（生态基线） |
| roxmltree | 117794273 | 48780348 | 2026-10-24 | 保留 |
| serde | 1803258040 | 469672539 | 2026-07-18 | 保留 |
| serde_json | 1710880381 | 473005764 | 2026-10-11 | 保留 |
| shell-words | 190853266 | 51620902 | 2025-12-10 | 保留 |
| swash | 21215616 | 9326103 | 2026-07-17 | 保留 |
| thiserror | 1971184516 | 581060863 | 2026-09-23 | 保留 |
| toml | 1208793444 | 346180903 | 2026-11-25 | 保留 |
| unicode-script | 69683492 | 27234690 | 2026-11-02 | 保留 |
| wgpu | 55835319 | 22558680 | 2026-11-12 | 保留 |
| wgpu-types | 58204024 | 23593422 | 2026-11-12 | 保留 |
| criterion（dev） | 356245508 | 86621400 | 2026-02-04 | 保留 |
| proptest（dev） | 264395170 | 86439319 | 2026-10-10 | 保留 |
| shuttle（dev） | 8141520 | 2868560 | 2026-11-05 | 保留 |
| tempfile（dev） | 1052345039 | 278009172 | 2026-03-11 | 保留 |

`libghostty-vt` 是 git 依赖（钉住上游 master rev），不走 registry 发布节奏，不适用下载量
口径。

2026-11-27 再采一次：30 个 crate 的最新版本逐项未变，下载量随日累计自然增长；唯一的新发布
是 `toml` 1.2.3+spec-1.1.0（2026-11-25），本仓 `native/Cargo.lock` 已钉在该版本，发布日随
本表更新为 2026-11-25。
2026-11-28 再采一次：30 个 crate 的最新版本与发布日期逐项未变（`nix` 的 crate 级发布日期
2026-11-17 与版本 0.32.0 的发布日 2026-11-14 同属一批），下载量按日累计自然增长；两项
豁免（`foldhash`、`raw-window-handle`）的下载量口径不变，判定逐项不变。
2026-11-29 再采一次：30 个 crate 的最新版本与发布日期逐项未变，下载量按日累计自然增长；
两项豁免的下载量口径不变，判定逐项不变。

两项豁免的理由：`foldhash` 与 `raw-window-handle` 只提供哈希函数与窗口句柄的类型边界，
不承担独立逻辑，且被 wgpu 与窗口生态广泛依赖；两者下载量分别 9.0 亿与 1.5 亿，近 90 天
分别 3.8 亿与 5000 万，维护停滞不等于使用面窄。

Maven 与 Google 侧坐标（46 个 Gradle 直接依赖，加 compose-bom 与 4 个 lint 插件坐标，
共 51 个，采样同日）：

| 坐标 | 仓库 | 最新版本 | 最近发布 | 判定 |
| --- | --- | --- | --- | --- |
| `androidx.compose:compose-bom` | google | 2026.11.01 | 2026-11-19 | 通过 |
| `androidx.core:core-ktx` | google | 1.20.0-alpha01 | 2026-11-19 | 通过 |
| `androidx.core:core-splashscreen` | google | 1.2.0 | 2025-11-05 | 超期，见下 |
| `org.jetbrains.kotlinx:kotlinx-collections-immutable` | central | 0.5.2 | 2026-08-28 | 通过 |
| `androidx.lifecycle:lifecycle-runtime-ktx` | google | 2.12.0-alpha06 | 2026-11-19 | 通过 |
| `androidx.lifecycle:lifecycle-viewmodel-compose` | google | 2.12.0-alpha06 | 2026-11-19 | 通过 |
| `androidx.lifecycle:lifecycle-runtime-compose` | google | 2.12.0-alpha06 | 2026-11-19 | 通过 |
| `androidx.activity:activity-compose` | google | 1.14.0-alpha03 | 2026-09-23 | 通过 |
| `androidx.compose.ui:ui` | google | 1.14.0-alpha01 | 2026-11-19 | 通过 |
| `androidx.compose.ui:ui-graphics` | google | 1.14.0-alpha01 | 2026-11-19 | 通过 |
| `androidx.compose.ui:ui-test-junit4` | google | 1.14.0-alpha01 | 2026-11-19 | 通过 |
| `androidx.compose.ui:ui-test-manifest` | google | 1.14.0-alpha01 | 2026-11-19 | 通过 |
| `androidx.compose.material3:material3` | google | 1.6.0-alpha01 | 2026-11-19 | 通过 |
| `androidx.compose.material:material-icons-extended` | google | 1.7.8 | 2025-02-12 | 超期，见下 |
| `androidx.compose.foundation:foundation` | google | 1.14.0-alpha01 | 2026-11-19 | 通过 |
| `com.google.dagger:hilt-android` | central | 2.60.1 | 2026-07-06 | 通过 |
| `com.google.dagger:hilt-android-compiler` | central | 2.60.1 | 2026-07-06 | 通过 |
| `com.google.dagger:hilt-android-testing` | central | 2.60.1 | 2026-07-06 | 通过 |
| `androidx.hilt:hilt-lifecycle-viewmodel-compose` | google | 1.4.0 | 2026-07-01 | 通过 |
| `androidx.datastore:datastore-preferences` | google | 1.3.0 | 2026-10-21 | 通过 |
| `androidx.concurrent:concurrent-futures` | google | 1.4.0-beta01 | 2026-11-18 | 通过 |
| `de.peilicke.sascha:log4k` | central | 1.7.1 | 2026-11-09 | 通过 |
| `com.squareup.okhttp3:okhttp` | central | 5.5.1 | 2026-10-22 | 通过 |
| `com.squareup.okhttp3:mockwebserver3` | central | 5.5.1 | 2026-10-22 | 通过 |
| `com.squareup.okhttp3:okhttp-tls` | central | 5.5.1 | 2026-10-22 | 通过 |
| `com.squareup.leakcanary:leakcanary-android` | central | 3.0-alpha-9 | 2026-06-24 | 通过 |
| `junit:junit` | central | 4.13.2 | 2021-02-13 | 超期，见下 |
| `io.mockk:mockk` | central | 1.14.13 | 2026-12-01 | 通过 |
| `app.cash.turbine:turbine` | central | 1.2.1 | 2025-06-11 | 超期，见下 |
| `org.jetbrains.kotlinx:kotlinx-coroutines-test` | central | 1.11.0 | 2026-05-08 | 通过 |
| `org.jetbrains.kotlinx:kotlinx-coroutines-android` | central | 1.11.0 | 2026-05-08 | 通过 |
| `org.jetbrains.kotlinx:kotlinx-serialization-json` | central | 1.13.0 | 2026-11-11 | 通过 |
| `androidx.profileinstaller:profileinstaller` | google | 1.4.1 | 2024-10-02 | 超期，见下 |
| `org.robolectric:robolectric` | central | 4.18.1 | 2026-11-18 | 通过 |
| `androidx.test:core` | google | 1.8.0-alpha04 | 2026-11-11 | 通过 |
| `androidx.test.ext:junit` | google | 1.4.0-alpha04 | 2026-11-11 | 通过 |
| `androidx.test.espresso:espresso-core` | google | 3.8.0-alpha04 | 2026-11-11 | 通过 |
| `androidx.test.espresso:espresso-contrib` | google | 3.8.0-alpha04 | 2026-11-11 | 通过 |
| `androidx.test.espresso:espresso-intents` | google | 3.8.0-alpha04 | 2026-11-11 | 通过 |
| `androidx.test.uiautomator:uiautomator` | google | 2.4.1 | 2026-11-04 | 通过 |
| `androidx.test:runner` | google | 1.8.0-alpha04 | 2026-11-11 | 通过 |
| `androidx.test:rules` | google | 1.8.0-alpha04 | 2026-11-11 | 通过 |
| `io.cucumber:cucumber-android` | central | 7.19.0 | 2026-10-13 | 通过 |
| `androidx.benchmark:benchmark-macro-junit4` | google | 1.6.0-alpha02 | 2026-11-18 | 通过 |
| `com.slack.lint.compose:compose-lint-checks` | central | 1.6.1 | 2026-10-07 | 通过 |
| `com.slack.lint:slack-lint-checks` | central | 0.11.1 | 2025-10-10 | 超期，见下 |
| `dev.detekt:detekt-rules-ktlint-wrapper` | central | 2.0.0-alpha.7 | 2026-11-29 | 通过 |
| `dev.detekt:detekt-rules-libraries` | central | 2.0.0-alpha.7 | 2026-11-29 | 通过 |
| `dev.detekt:detekt-rules-ruleauthors` | central | 2.0.0-alpha.7 | 2026-11-29 | 通过 |
| `io.github.detekt.sarif4k:sarif4k` | central | 0.8.0 | 2026-08-25 | 通过 |
| `io.github.oshai:kotlin-logging` | central | 8.0.7 | 2026-11-10 | 通过 |

六处超期的逐项结论：

- `junit:junit` 4.13.2（2021-02-13）：JUnit 4 是 Android 测试运行器的事实基线，只承担
  测试框架边界；无新版本可升，退出方案为改接 JUnit 5 与新运行器，收益不足。
- `app.cash.turbine:turbine` 1.2.1（2025-06-11）：上游无更新的稳定版可换，承担 Flow 断言
  的测试侧能力，退出即失去该断言手段。
- `com.slack.lint:slack-lint-checks` 0.11.1（2025-10-10）：detekt 的 lint 规则插件基线，
  版本随 detekt 2.0.0-alpha.7 生态联动。
- `androidx.core:core-splashscreen` 1.2.0（2025-11-05）、`androidx.compose.material:
  material-icons-extended` 1.7.8（2025-02-12）、`androidx.profileinstaller:profileinstaller`
  1.4.1（2024-10-02）：AndroidX 与 Compose 构件，按上游发布节奏，版本由 compose-bom 与
  目标 SDK 对齐，本仓不承担其发布节奏。

本次重跑 51 个坐标：最新版本与 2026-11-24 采样逐项一致，无新版本；发布日按该版本
`.pom` 的 HTTP `Last-Modified` 复核，其中 `kotlinx-coroutines-test` 与
`kotlinx-coroutines-android` 读到 2026-05-07（中央仓库镜像上传时刻），首次记 2026-05-08，
两者指向同一发布批次，不改变判定。2026-11-27 再读同一批坐标，版本号逐项未变，两个协程坐标
仍读到 2026-05-07，其余坐标的发布日与表中一致。2026-11-29 再读同一批坐标，版本号与发布日
逐项未变。
2026-11-28 复算坐标集合随代码树变动：日志通道由 `com.jakewharton.timber:timber` 换为
`de.peilicke.sascha:log4k`（1.7.1，2026-11-09，通过），新增
`androidx.concurrent:concurrent-futures`（1.4.0-beta01，2026-11-18，通过；本仓以
`resolutionStrategy` 钉在 1.3.0），`com.ms-square:debugoverlay` 已不再声明；
`io.github.oshai:kotlin-logging` 仍在坐标集合内，但只作为 ktlint 配置的 lint 工具依赖，
不再是运行时依赖。其余坐标的版本号与发布日期逐项未变，超期项由七处减为六处。
2026-11-30 再读同一批坐标：三个 detekt 规则插件坐标由 2.0.0-alpha.6 升到 2.0.0-alpha.7
（发布日 2026-11-29），其余坐标的版本号与发布日期逐项未变。

## 禁改区待维护者裁定项台账

规范要求而现行门禁缺席、或门禁工具覆盖面小于代码树的项，全部落在 AGENTS.md 禁改区
（`scripts/`、`.github/`、`android/app/build.gradle.kts`）。维护者已裁定「都不改，只登记」，
故本表只登记事实与验收判据，未经维护者明确同意不实施。

| 项 | 规范依据 | 落地方案（未实施） | 当次实测基线 |
| --- | --- | --- | --- |
| aislop 与 jscpd 代码检查门禁 | `docs/specification/TESTING.md` 环境节 | `scripts/check.nu` 与 CI 增 `npx aislop@latest scan` 与 `npx jscpd@latest --min-lines 8 --min-tokens 60 --max-lines 100000 --max-size 10mb` 两步 | aislop：score 100、Healthy、0 errors、0 warnings、supportedFiles 125；jscpd：生产口径 3 处克隆 / 30 行 / 0.03%（显式上限口径；缺上限时只扫到 276 个源文件，静默跳过 12 个生产文件） |
| rapidocr OCR 自动化 | `docs/specification/TESTING.md` 环境节 | `scripts/` 增 OCR 判定脚本并在 CI 模拟器步骤调用 | 未实跑（本次无截图产物） |
| CI 产物哈希比对 | `vercel-labs-wterm` 研究结论 | CI 增产物 sha256 记录步骤 | CI 现无产物哈希步骤 |
| Android 15+ 16KB 页 `.so` 对齐 | `GlobalTechInfo-RedTerm` 研究结论 | `android/app/build.gradle.kts` 按 AGP 16KB 对齐指南调整打包 | `android/app/build.gradle.kts` 现无 16KB 对齐配置 |
| `cargo-nextest` / `cargo-mutants` / `cargo-tarpaulin` 测试工具链 | `rust-dependency-survey-2026` 研究结论 | `scripts/check.nu` 的 `cargo test --no-fail-fast` 改用 nextest 运行；变异测试与覆盖率阈值另配 CI 步骤 | 脚本现用 `cargo test --no-fail-fast`，无 nextest、mutants、tarpaulin |
| detekt 对仪器化测试源集的覆盖面 | `code-health`「规范声明的静态检查工具必须与验证门禁一致」 | `scripts/check.nu` 的 `detekt` 改列 `detektDebugAndroidTest`，使仪器化源集与生产、单测源集同受 detekt 规则约束 | 脚本只执行 `detekt`；Gradle 已提供 `detektDebugAndroidTest` 任务，仪器化源集当前不在 detekt 覆盖面内 |
| `docs/specification/DESIGN.md`「Shell」节的 `argv[0] = "-login"` 口径 | `DESIGN.md`「Shell」节与 `openspec/specs/research-ledger/spec.md` 的「默认入口探测与登录 shell 语义」行 | 把 `DESIGN.md`「Shell」节该括注改为「登录语义由 shell 自身的 `-l` 开关取得（`bin/login` 入口不带参数，脚本自行以 `exec "$SHELL" -l "$@"` 启动 shell）」，删去不可达的 `argv[0] = "-login"` 表述 | 实现已按 `-l` 落地（`SessionConfigBuilder.loginArgument`），行为与 `DESIGN.md` 要求的「登录 shell」一致；`argv[0]` 在 Android 15+ 不可达——应用数据目录里的 ELF 只能经系统链接器启动（SELinux 拒绝 app_data_file 上的 `execute_no_trans`），而 bionic 链接器把被加载程序的 `argv[0]` 改写成程序路径（`g_argv = args.argv + 1`）。`DESIGN.md` 属 AGENTS.md 禁改区，实际内容修改须维护者明确同意，故只登记 |

验收判据：各项接入后，基线数字 MUST NOT 上升；aislop 的 `confirmed-defect` 与 `errors`
MUST 维持 0，`style-policy` 类命中 MUST NOT 阻断构建；jscpd 的重复率 MUST NOT 高于
当次基线，新增克隆 MUST 逐处给出不修的具体理由。

2026-12-01 新增的三项属规范自身的事实性缺口，一并落在 `docs/specification/` 禁改区，只登记
事实与验收判据，未经维护者明确同意不实施：

| 项 | 规范依据 | 落地方案（未实施） | 当次实测基线 |
| --- | --- | --- | --- |
| `docs/specification/DESIGN.md`「软件」节末条被截断 | `STYLE.md` 文档节「表述代码位置不使用易变动的行数」；`AGENTS.md` 禁改区 | 补全该条末尾的省略内容（现状以「等目…」结束，读者无法得知除 `usr/tmp` 外还禁止自动清理哪些路径） | 末句原文止于「不自动清理 `/data/data/com.termux/files/usr/tmp` 等目…」，省略号前为残缺的「目录」；`docs/specification/` 属禁改区，未改 |
| `docs/specification/STYLE.md`「通用」节禁止轮次表述的适用范围 | `STYLE.md`「通用」节「不在代码、注释、提交消息或文档中使用 Round-xxx/第x轮 等表述」 | 明确该条只禁带序号的轮次计数（`Round-N` / `第 N 轮`），相对表述（`本轮` / `该轮` / `轮次`）不在其列；否则需改写约 370 处归档与留档表述 | 已按「只禁带序号计数」执行：带序号的表述全部改写为内容化表述（`前次审计`、`既有变更`、日期标题、`首轮`／`次轮`／`末轮` 等）；相对表述 `本轮` 333 处、`该轮` 20 处、以「轮」字指代本工作项的 67 处未改（全仓扫描，不含本留档本身，避免自计）；目录名里的 `third-pass` / `round2` 属路径标识而非文档措辞，未改 |

## 清洁运行计数

本留档的复算按同一组命令在已提交树快照上重复执行，每次覆盖重复率、代码规模口径、
静态形状扫描与依赖事实复算。当前计数为 **21**（2026-11-24 起，最近一次 2026-12-01：
2026-11-24 一次、2026-11-26 一次、2026-11-27 六次、2026-11-28 三次、2026-11-29 三次、
2026-11-30 四次、2026-12-01 三次），已达「连续清洁运行计数 ≥ 5」；每次的实测数字 MUST 与本留档各表的
基线逐项对照，出现偏差时 MUST 写明偏差来源，不得直接改写基线掩盖偏差。

2026-12-01 的第三次复算（弱用例重写与两处规范订正之后）对照结果：

- 重复率：生产 3 处 / 全量 28 处 / 严格口径 50 处，克隆集合逐字未变；行数与 token 随代码树
  变化（生产 87878 → 87922 行、全量 128005 → 128065 行、严格口径 69436 行），来源已写明。
- 代码规模：生产 SLOC 42953 → 42977、测试 52856 → 52855，生产文件仍为 236 个，生产口径
  仍低于两个参考项目之和 49018。
- 静态形状：`unwrap` 0、`expect` 27、`panic!` 5、`todo` 0、`unimplemented` 0、`unsafe` 130，
  与基线逐项一致；semgrep 57 条规则扫过 1775 个文件，0 findings、0 errors。
- aislop：score 100、Healthy、五个引擎各 0 issues、`supportedFiles` 125。
- JNI 导出面：Kotlin `external fun` 76 ↔ Rust `Java_terminal_emulator_bridge_NativeBridge_*`
  导出 76，零孤儿、零重复定义。

2026-12-01 的第二次复算（规范引用订正与归档清理之后）对照结果：

- 重复率：生产 3 处 / 全量 28 处 / 严格口径 50 处，克隆集合逐字未变；行数与 token 随代码树
  变化（生产 87840 → 87878 行、全量 127965 → 128005 行），来源已写明。
- 代码规模：生产 SLOC 42933 → 42953、测试 52851 → 52856，生产文件 235 → 236 个，生产口径
  仍低于两个参考项目之和 49018。
- 静态形状：`unwrap` 0、`expect` 27、`panic!` 5、`todo` 0、`unimplemented` 0、`unsafe` 130，
  与基线逐项一致；semgrep 57 条规则扫过 1771 个文件，0 findings、0 errors。
- aislop：score 100、Healthy、0 errors、**0 warnings**、`supportedFiles` 125（`font_db.rs`
  因解析层拆分降到行数提示线以下，先前唯一那条 `complexity/file-too-large` 告警消失）。
- JNI 导出面：Kotlin `external fun` 76 ↔ Rust `Java_terminal_emulator_bridge_NativeBridge_*`
  导出 76，零孤儿、零重复定义。

2026-11-27 的六次复算对照结果：

- 克隆集合、重复率、静态形状扫描、依赖版本判定与显示节拍核实逐项与基线一致；偏差只有
  代码树变化带来的行数与 SLOC 浮动，已在对应表内写明轨迹。
- 依赖侧唯一变化是 `toml` 1.2.3+spec-1.1.0 于 2026-11-25 发布，判定不变，其后两次复算
  无新版本发布。
- 其中一次在前一次提交后的同一棵树上复算（期间无新提交），四类口径与前一次逐项相同，
  依赖采样另取当日新值。
- 其后一次在新代码树上复算，四类口径仍与基线逐项相同，行数与 SLOC 的回落已写明来源；
  直接依赖坐标未变（其间只有传递依赖 `allocator-api2` 由 0.2.21 升到 0.2.22），依赖活跃度
  判定不变。
- 再后一次在新代码树上复算：克隆集合与判定不变（生产 3 处 / 全量 26 处），SLOC 与 `expect`
  计数的增长已写明来源（见各表口径轨迹），semgrep 的 637 处短哈希命中随审查留档撤列而清零，
  aislop 仍为 score 100、0 告警；依赖坐标与前次相同。
- 最后一次在去重改造后的新代码树上复算：规范口径克隆集合与判定不变（生产 3 处 / 全量 26 处），
  SLOC 与行数的增长已写明来源（见各表口径轨迹），形状扫描逐项与基线一致（`unwrap` 0、`expect`
  25、`panic!` 5、`unsafe` 132），semgrep 0 findings、0 errors，aislop 仍为 score 100、0 告警；
  依赖坐标与前次相同（该次未改依赖）。另按严格口径（5 行 / 40 token）复扫一遍，触及生产文件
  的 34 处命中已逐类判定并留档，其中 7 类真重复已收敛为共享实现。

2026-11-28 的三次复算：

- 在组合簇零分配改造与字形缓存样式面判据改造后的新代码树上复算：规范口径克隆集合与判定
  不变（生产 3 处 / 全量 26 处），严格口径 51 处命中的逐类判定已更新（触及生产文件 35 处、
  两侧均为测试代码 16 处，无新增真重复），SLOC 与行数增长来源已写明；形状扫描相对基线仅
  `expect` 25 → 26（新增一处在字形缓存的样式面容量常量，与其余容量常量同一形态）；semgrep
  0 findings、0 errors，aislop score 100、0 告警；依赖坐标随日志通道改造而变（Timber 退场、
  log4k 与 concurrent-futures 进场），逐项判定已更新，超期项由七处减为六处。
- 在剪贴板读应答的唯一写线程改造、cell_builder 的高亮查表行级免判与两处用例铺陈去重之后的
  新代码树上复算：规范口径克隆集合回到首次基线那 3 / 26 处（该次一度出现第 4 处生产口径
  克隆，已按「同一夹具在两处以上复制时 MUST 收敛为一处共享实现」收敛为三个测试夹具），严格
  口径 51 处命中的集合与同日更早一次复算逐项相同（集合差为空），SLOC 与行数增长来源已写明；
  形状扫描逐项与基线一致（`unwrap` 0、`expect` 26、`panic!` 5、`unsafe` 132），semgrep
  0 findings、0 errors，aislop score 100、0 告警；依赖坐标与同日更早一次复算相同（该次未改
  依赖，`Cargo.toml`、`Cargo.lock` 与 Gradle 版本目录自那次提交以来无差异），依赖活跃度判定
  不变。
- 在实例构建入口收敛（`CachedInstances::rebuild` 单入口、删除
  `build_instances_from_cell_data`）、适配器失败原因透传与两处失效文档链接修复之后复算：规范
  口径克隆集合与判定不变（生产 3 处 / 全量 26 处），SLOC 与行数增长来源已写明；其余三类
  口径与基线逐项一致，依赖坐标未变。

2026-11-29 的一次复算：在选区写入的锁纪律修复、会话句柄封装与会话夹具收敛之后的新代码树上
复算：规范口径克隆集合回到首次基线那 3 / 26 处（该次一度出现第 4 至第 6 处生产口径克隆，已按
「同一夹具在两处以上复制时 MUST 收敛为一处共享实现」收敛为三个测试夹具），严格口径 52 处命中
中新增一处落在 `android/ffi/render/kitty_cache/tests.rs` 的缓存构造样板，其余集合与同日更早
一次复算相同；SLOC 与行数增长来源已写明；形状扫描相对基线仅 `expect` 26 → 27（新增一处在
渲染的去重基线断言，与其余不变量断言同一形态），semgrep 0 findings、0 errors，aislop score
100、0 告警；依赖坐标与版本逐项未变。

2026-11-29 的另一次复算：在 OSC 52 读取请求登记表独立成模块、字体目录模块拆分、新帧路径按
阶段拆分与离线安装进程互斥锁之后的新代码树上复算：规范口径克隆集合仍为首次基线那 3 / 26 处，
严格口径 52 处命中的集合与同日更早一次复算逐项相同（集合差为空），SLOC 与行数增长来源已写明；
形状扫描逐项与基线一致（`unwrap` 0、`expect` 27、`panic!` 5、`unsafe` 132），semgrep 0 findings、
0 errors，aislop score 100、1 warning（`render/font/font_db.rs` 越过 1100 行提示线，按
`code-health` 的同一口径不作拆分理由），依赖坐标与版本逐项未变。

2026-11-29 的再一次复算：在中转复制协程取消修复、IME 空提交不消费一次性修饰键、基准热启动
修复与新增 semgrep 规则之后的新代码树上复算：规范口径克隆集合仍为首次基线那 3 / 26 处，
严格口径 52 处命中的集合与前次相同（集合差为空）；生产 70672 行、全量 107191 行（源文件
544 个），SLOC 生产 42952、测试 52327、合计 95279（生产文件 235 个、测试文件 369 个），
增长来自新增的 IME 用例与启动、基准修复的配套改动；形状扫描逐项与基线一致（`unwrap` 0、
`expect` 27、`panic!` 5、`unsafe` 132），semgrep 57 条规则扫过 1753 个文件得 0 findings、
0 errors，aislop score 100、Healthy、1 warning（同一处 `render/font/font_db.rs`），依赖坐标
与版本逐项未变。

2026-11-30 的三次复算：

- 在引导 URL 写入并入设置写入队列（含其用例）与构建剥离调试级日志的配套改动之后的新代码
  树上复算：规范口径克隆集合仍是首次基线那 3 处（生产 0.04%），全量口径 27 处；严格口径
  53 处命中的集合与规模逐项不变；生产 70856 行、全量 108037 行（源文件 276 / 554 个），
  SLOC 生产 43016、测试 52703、合计 95719（生产文件 236 个、测试文件 375 个）；形状扫描逐项
  与基线一致（`unwrap` 0、`expect` 27、`panic!` 5、`unsafe` 132），semgrep 57 条规则扫过
  1764 个文件得 0 findings、0 errors，aislop score 100、Healthy、1 warning；依赖坐标与版本
  逐项未变。
- 在引导安装的 staging 清理复用共享删除实现、安装用的引导 URL 只认仓库的待写编辑
  （含其用例）之后复算：规范口径克隆集合仍是首次基线那 3 处（生产 0.04%），全量口径
  27 处（重复率 0.25% → 0.24% 是分母增长所致，不是克隆减少）；严格口径 53 处命中的集合
  与规模逐项不变；生产 70969 行、全量 108258 行（源文件 276 / 555 个），SLOC 生产 43073、
  测试 52780、合计 95853（生产文件 236 个、测试文件 376 个）；形状扫描逐项与基线一致
  （`unwrap` 0、`expect` 27、`panic!` 5、`unsafe` 132），semgrep 57 条规则扫过 1768 个文件
  得 0 findings、0 errors，aislop score 100、Healthy、1 warning（同一处
  `render/font/font_db.rs`），依赖坐标与版本逐项未变（`native/Cargo.toml`、
  `native/Cargo.lock` 与 Gradle 版本目录自前次复算以来无差异）。
- 在 `jscpd` 显式上限消除扫描覆盖缺口之后复算：规范口径克隆一度为生产 6 处、全量 30 处，
  新增暴露的 3 处生产口径真重复与 `pty/tests.rs` 的 4 处用例夹具已按「同一夹具在两处以上
  复制时 MUST 收敛为一处共享实现」收敛，收敛后生产 3 处、全量 27 处，重复率 0.03% /
  0.21%（该次的重复率数字记在「重复率扫描」节）；严格口径 50 处命中；生产 87769 行、
  全量 127750 行（源文件 288 / 568 个），SLOC 生产 42935、测试 52693、合计 95628
  （生产文件 235 个、测试文件 375 个）；形状扫描 `unwrap` 0、`expect` 27、`panic!` 5、
  `unsafe` 130；依赖坐标与版本逐项未变。
- 在会话标题只取 OSC 0/2 并删除工作目录消费链、字体族纠正性清除的条件删除、设置读取改由
  IO 线程发起、`Fonts.xml` 缺失不再回退 `fonts_fallback.xml` 与 detekt 升到
  2.0.0-alpha.7 之后复算：规范口径克隆集合仍是首次基线那 3 处（生产 0.03%），全量口径
  28 处（新增一处是 `ClearAppDataOrderingTest.kt` 与 `SettingsReadThreadTest.kt` 的同形
  import 段，与其余 import 样板同类）；严格口径 50 处命中的集合与规模逐项不变；生产
  87790 行、全量 127896 行（源文件 288 / 569 个），SLOC 生产 42938、测试 52788、
  合计 95726（生产文件 235 个、测试文件 376 个）；形状扫描相对上表仅 `unsafe` 132 → 130
  （两处 `#[unsafe(no_mangle)]` JNI 导出随工作目录消费链下线），semgrep 57 条规则扫过
  1771 个文件得 0 findings、0 errors，aislop score 100、Healthy、1 warning（同一处
  `render/font/font_db.rs`，1203 行），依赖坐标与版本逐项未变。

  该次复算的 semgrep 首扫曾报 2 处 `no-prohibited-shells`：本轮修正 FFI 侧探测顺序注释时
  写入了被该规则禁止的 shell 名，已改写为不举名候选顺序的表述，复扫归零。

2026-12-01 的一次复算：在 Rust 与 Kotlin 两侧把单字母与缩写变量改为完整描述性名称之后的新
代码树上复算：规范口径克隆集合仍是首次基线那 3 处（生产 0.03%），全量口径 28 处（重复率
0.21% 与基线一致）；严格口径 50 处命中、330 行、0.48%，集合与规模逐项不变；生产 87839 行、
全量 127965 行（源文件 288 / 569 个），SLOC 生产 42933、测试 52851、合计 95784
（生产文件 235 个、测试文件 376 个）；形状扫描逐项与基线一致（`unwrap` 0、`expect` 27、
`panic!` 5、`unsafe` 130），semgrep 57 条规则扫过 1771 个文件得 0 findings、0 errors，
aislop score 100、Healthy、1 warning（同一处 `render/font/font_db.rs`，1202 行），依赖坐标
与版本逐项未变。

2026-12-01 的再一次复算（同一日、在 KDoc 全限定链接修复之后）：生产 87839 → 87840 行是那条
KDoc 续行所致（行数按文件行计，SLOC 不计注释，故 SLOC 仍为 42933）；tokens 仍为 653171，
克隆集合与规模（生产 3 处 / 全量 28 处 / 严格口径 50 处）逐项不变；形状扫描逐项一致
（`unwrap` 0、`expect` 27、`panic!` 5、`unsafe` 130），semgrep 0 findings、0 errors，JNI 导出面
76 对 76 且无孤儿、无重复定义。

- 2026-12-01：规范引用订正与归档清理后的复算。生产 87840 → 87878 行、全量 127965 → 128005 行
（生产口径源文件 288 → 289 个、全量 569 → 570 个）；增长来自 `fonts.xml` 解析层抽成
`render/font/font_db/fonts_xml.rs`（新增一个生产文件）、`libghostty-vt` 上游 rev 跟进带来的
生命周期标注调整，以及本轮 8 处规范引用订正的注释改写。克隆集合逐项不变（生产仍是
`SettingsBootstrapSection`/`SettingsShellSection` 11 行、`SettingsAppearanceSection`/
`SettingsLogLevelSection` 9 行、`launcher_monochrome.xml`/`logo_art.xml` 13 行三处），tokens
653171 → 653445 随行数同向变化，严格口径仍是 50 处 / 330 行 / 0.48%。

2026-12-01 拆分 `render/font/font_db.rs` 后的复算（拆出 `font_db/fonts_xml.rs`，纯移动）：
生产口径源文件 288 → 289、87840 → 87850 行、tokens 653171 → 653249，克隆仍是 3 处 /
30 行 / 0.03%；全量口径源文件 569 → 570、127966 → 127976 行、tokens 970034 → 970112，
克隆仍是 28 处 / 273 行 / 0.21%。aislop 对 `native/src` 复扫 0 errors / 0 warnings，原
`font_db.rs` 的超长提示随拆分消失。

2026-12-01 的第三次复算（弱用例重写与两处规范订正之后）：生产口径 289 个源文件、87922 行、
653498 token、3 处克隆 / 30 行 / 0.03%；全量口径 570 个源文件、128065 行、970500 token、
28 处克隆 / 273 行 / 0.21%；严格口径（5 行 / 40 token，排除测试专用文件）233 个源文件、
69436 行、503782 token、50 处克隆 / 330 行 / 0.48%。克隆集合与规范口径逐字未变（生产仍是
`SettingsBootstrapSection`/`SettingsShellSection` 11 行、`SettingsAppearanceSection`/
`SettingsLogLevelSection` 9 行、`launcher_monochrome.xml`/`logo_art.xml` 13 行三处），
严格口径 50 处命中的逐类判定沿用不变。行数与 token 的增长来自弱用例重写（新增覆盖度
断言助手、精确行计数断言与 `DocumentsProvider` 探针列举断言）。

## vendor 与硬编码核对

- 仓内没有 `vendor/`、`third_party/` 目录，没有 `.gitmodules` 子模块，也没有上游 Zig 源码
  副本；上游 Ghostty 的 Zig 源码由 `libghostty-vt-sys` 的构建脚本在编译期拉到
  `native/target/` 下，不进入版本库。
- 硬编码集中在协议常量与设备口径（终端网格尺寸、图集尺寸、PTY 排空期限、轮询间隔、
  超时上限），各自有规范或上游依据；用户侧可配面由 `termux.properties` 覆盖。

## 复现方法

```sh
git archive HEAD | tar -x -C /tmp/audit-head
git -C /tmp/audit-head init -q
git -C /tmp/audit-head remote add origin https://github.com/kyehn/torvox
git -C /tmp/audit-head add -A
git -C /tmp/audit-head -c user.email=audit@local -c user.name=audit commit -qm snapshot
cd /tmp/audit-head
npx --yes jscpd@4.0.5 --max-lines 100000 --max-size 10mb --min-lines 8 --min-tokens 60 \
    --reporters json --output /tmp/jscpd-prod native/src android/app/src/main
npx --yes jscpd@4.0.5 --max-lines 100000 --max-size 10mb --min-lines 8 --min-tokens 60 \
    --ignore "**/generated/baselineProfiles/**" \
    --reporters json --output /tmp/jscpd-all native/src android/app/src
npx --yes jscpd@4.0.5 --max-lines 100000 --max-size 10mb --min-lines 5 --min-tokens 40 \
    --reporters json --output /tmp/jscpd-strict \
    --ignore "**/tests/**,**/*_tests.rs,**/test/**,**/*Tests.kt,**/*Test.kt" \
    native/src android/app/src/main
npx --yes aislop@latest scan --json native/src
semgrep scan --config .semgrep/rules.yml --json --metrics=off --disable-version-check .
python3 sloc.py /tmp/audit-head
```

Rust 形状扫描另按上文口径执行：剔除测试专用文件（`*_tests.rs`、`tests.rs`、
`test_helpers.rs`、`mock_pty.rs` 与 `tests/` 目录）、文件内 `#[cfg(test)]` 项、注释与字符串
字面量后，再统计 `unwrap`/`expect`/`panic!`/`unsafe`/`todo!`/`unimplemented!` 的命中。
2026-11-27 起该扫描由下列脚本执行（`python3 shape_scan.py <仓库根>/native/src`），其输出字段
与上文「Rust 生产源码形状」一条逐项对应：

```python
#!/usr/bin/env python3
"""Rust 生产源码形状扫描：剔除测试专用文件、文件内 #[cfg(test)] 项、注释与字符串字面量，
统计 unwrap/expect/panic!/unsafe/todo!/unimplemented! 的命中。"""

import os
import re
import sys

EXCLUDED_NAMES = {"tests.rs", "test_helpers.rs", "mock_pty.rs"}
EXCLUDED_DIRS = {"tests"}


def strip_comments_and_strings(text):
    out = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == '/' and i + 1 < n and text[i + 1] == '/':
            while i < n and text[i] != '\n':
                i += 1
            continue
        if ch == '/' and i + 1 < n and text[i + 1] == '*':
            depth = 1
            i += 2
            while i < n and depth:
                if text.startswith('/*', i):
                    depth += 1
                    i += 2
                elif text.startswith('*/', i):
                    depth -= 1
                    i += 2
                else:
                    i += 1
            out.append(' ')
            continue
        if ch in '"\'':
            quote = ch
            i += 1
            while i < n:
                if text[i] == '\\':
                    i += 2
                    continue
                if text[i] == quote:
                    i += 1
                    break
                if text[i] == '\n':
                    break
                i += 1
            out.append(' ')
            continue
        out.append(ch)
        i += 1
    return ''.join(out)


def strip_cfg_test(text):
    """移除 #[cfg(test)] 标注的项（含其函数体）。"""
    marker = '#[cfg(test)]'
    while True:
        idx = text.find(marker)
        if idx < 0:
            return text
        cursor = idx + len(marker)
        while True:
            rest = text[cursor:]
            stripped = rest.lstrip()
            cursor += len(rest) - len(stripped)
            if stripped.startswith('#['):
                end = stripped.find(']')
                if end < 0:
                    return text[:idx] + ' '
                cursor += end + 1
                continue
            break
        brace = text.find('{', cursor)
        semi = text.find(';', cursor)
        if brace < 0 or (0 <= semi < brace):
            end = semi + 1 if semi >= 0 else cursor
            text = text[:idx] + ' ' + text[end:]
            continue
        depth = 0
        i = brace
        while i < len(text):
            if text[i] == '{':
                depth += 1
            elif text[i] == '}':
                depth -= 1
                if depth == 0:
                    i += 1
                    break
            i += 1
        text = text[:idx] + ' ' + text[i:]


def production_files(root):
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = [d for d in dirnames if d not in EXCLUDED_DIRS]
        for name in filenames:
            if not name.endswith('.rs'):
                continue
            if name in EXCLUDED_NAMES or name.endswith('_tests.rs'):
                continue
            yield os.path.join(dirpath, name)


def scan(root):
    text = '\n'.join(
        strip_comments_and_strings(strip_cfg_test(open(p, encoding='utf-8').read()))
        for p in production_files(root)
    )
    return {
        'unwrap': len(re.findall(r'\.unwrap\(\)', text)),
        'expect': len(re.findall(r'\.expect\(', text)),
        'panic': len(re.findall(r'panic!\s*[\(\{]', text)),
        'todo': len(re.findall(r'todo!\s*[\(\{]', text)),
        'unimplemented': len(re.findall(r'unimplemented!\s*[\(\{]', text)),
        'unsafe_total': len(re.findall(r'\bunsafe\b', text)),
        'unsafe_block': len(re.findall(r'\bunsafe\s*\{', text)),
        'unsafe_fn': len(re.findall(r'\bunsafe\s+(?:extern\s+"[^"]*"\s+)?fn\b', text)),
        'unsafe_extern': len(re.findall(r'\bunsafe\s+extern\b', text)),
        'unsafe_impl': len(re.findall(r'\bunsafe\s+impl\b', text)),
    }


if __name__ == '__main__':
    print(scan(sys.argv[1]))
```

依赖活跃度采样用 crates.io 的 `https://crates.io/api/v1/crates/<name>` 与
Maven 的 `maven-metadata.xml`（Google Maven 与 Maven Central 各取最新发布元数据），
采样时刻与本留档的表格一致；重跑时 MUST 以当日实测覆盖表中数字。

JNI 导出面交叉校验由下列脚本执行（`python3 jni_surface.py <仓库根>`，两侧不对称或同名重复
定义即非零退出）：

```python
#!/usr/bin/env python3
"""JNI 导出面交叉校验：Kotlin 的 external fun 与 Rust 的 Java_* 导出须逐一对应。"""

import pathlib
import re
import sys

root = pathlib.Path(sys.argv[1])
source = root / 'android/app/src/main/java/terminal/emulator/bridge/NativeBridge.kt'
text = source.read_text(encoding='utf-8')
package = re.search(r'^package\s+(\S+)', text, re.M).group(1)
prefix = 'Java_' + package.replace('.', '_') + '_NativeBridge_'
expected = {prefix + name for name in re.findall(r'external\s+fun\s+(\w+)', text)}

occurrences = {}
for path in (root / 'native/src').rglob('*.rs'):
    for symbol in re.findall(r'fn\s+(Java_[\w]+)\s*(?:<|\()', path.read_text(encoding='utf-8')):
        occurrences.setdefault(symbol, []).append(str(path))
missing = sorted(expected - set(occurrences))
orphans = sorted(set(occurrences) - expected)
duplicated = sorted({s: p for s, p in occurrences.items() if len(p) > 1}.items())
print(f'kotlin={len(expected)} rust={len(occurrences)}')
print(f'missing={missing}')
print(f'orphans={orphans}')
print(f'duplicated={duplicated}')
sys.exit(1 if missing or orphans or duplicated else 0)
```
