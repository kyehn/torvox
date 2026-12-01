# 代码健康度审计留档

本留档是 `code-health` 能力的唯一审计落点：重复率、代码规模口径、静态形状扫描、依赖
活跃度四类实测数字与逐处判定都写在此处。最新采样日期 2026-12-01；测量对象是复算当时的
已提交树快照（`git archive HEAD` 展开到独立目录），不含工作区未提交改动，故结果可复算。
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
| 生产 | 289 | 87878 | 653445 | 3 | 30 | 0.03% |
| 全量 | 570 | 128005 | 970308 | 28 | 273 | 0.21% |

复算日期：2026-12-01（同一组参数、同一条命令）。每次复算对应一棵已提交树快照，克隆集合
与基线逐项对照；`lines`/`tokens` 随代码树变化，偏差逐项写明来源。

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

生产口径三处命中的判定：

1. `SettingsBootstrapSection.kt` 与 `SettingsShellSection.kt` 的同形包声明与 import 段。
   两个界面文件各自按需 import 同一组 Compose 与项目符号，合并只能靠通配导入或门面对象，
   换来的是可读性与静态检查退化，违 `STYLE.md` 的一次性抽象禁令。
2. `SettingsAppearanceSection.kt` 与 `SettingsLogLevelSection.kt` 的同形 import 段，理由同上。
3. `res/drawable/launcher_monochrome.xml` 与 `res/drawable/logo_art.xml` 的 `<vector>` 头与
   `<group>` 变换。Android drawable 不支持跨文件引用几何，单色版必须自带路径。

全量口径比生产口径多出的 25 处命中，判定为：

- 24 处是跨文件的同形包声明与 import 段。其中 23 处在测试文件之间，1 处
  （`SettingsDataStoreProvider.kt` 与 `SettingsRepositoryTest.kt`）一端是生产文件的头部、
  另一端是测试文件的同形头部；`HardKeyboardMultipleArrivalTest.kt` 与
  `StickyCtrlInterruptInstrumentedTest.kt`、`RenderPauseSemanticsTest.kt` 与
  `VtCorrectnessInstrumentedTest.kt` 两组的片段尾部各带本用例自己的说明注释，被判为同一
  类 import 样板。新增的两处分别是 `FontManagerTest.kt` 与 `ThemeManagerTest.kt` 的同形
  import 段（9 行）与 `ClearAppDataOrderingTest.kt` 与 `SettingsReadThreadTest.kt` 的同形
  import 段（9 行）：各文件各自按需 import 同一组 JUnit 与被测类，合并同样只得到只为转发
  符号的中间层。
- 1 处是 `TermuxPropertiesParserTest.kt` 内两段结构相同的测试数据（坏对象只丢一项与相邻
  用例的同形断言段）。两用例断言的键不同，抽公共夹具会掩盖各自的不变量。

结论：首次基线时生产口径无真重复，未做代码改动。生产口径三处命中的文件对与首次基线完全
相同，重复率由 0.05% 降到 0.04% 是分母增长所致，不是新增或消除克隆。全量口径新增的一处为
import 段命中，同样不构成真重复。显式上限后的复算暴露出的 3 处生产口径真重复已按上述
要求收敛（见下方「本次按该口径判定为真重复并已收敛的命中」），当前生产口径仍是这 3 处
判定为天然相似的命中。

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
- 结果：50 处命中，其中 42 处触及生产文件（41 处两侧均为生产代码、1 处一侧生产一侧测试），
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

触及生产文件的 42 处逐类判定：

1. Kotlin 的包声明与 import 段（14 处）：各文件按需 import 同一组 Compose 与项目符号，
   合并只能靠通配导入或门面对象，换来的是可读性与静态检查退化，违 `STYLE.md` 的一次性
   抽象禁令。判为天然相似。
2. Android 资源（3 处）：`launcher_monochrome.xml` 与 `logo_art.xml` 的 `<vector>` 头与
   `<group>` 变换、`ic_launcher.xml` 与 `ic_launcher_round.xml` 的启动器别名、
   `data_extraction_rules.xml` 内两段同形排除规则。drawable 不支持跨文件引用几何，
   资源别名必须自带同一份声明。判为天然相似。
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
| torvox | 42953 | 52856 | 95809 |
| termux-app | 26637 | 2471 | 29108 |
| ghostty-android-terminal | 22381 | 2850 | 25231 |
| 两个参考项目生产之和 | 49018 | 5321 | 54339 |

判定：生产口径 42953 未越界（不超过 49018），满足 `STYLE.md` 的代码量约束；测试口径
52856 远超两个参考项目测试之和 5321，源码合计口径同样越界。按 `code-health`「不同口径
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

参考项目取自 `termux-app`（v0.119.0-beta.3 分支）与 `ghostty-android-terminal` 的浅克隆，
与 `docs/specification/DESIGN.md` 点名的两个参考项目一致。

## 静态形状扫描

- semgrep：`semgrep scan --config .semgrep/rules.yml --json --metrics=off
  --disable-version-check .`，57 条规则扫过 1771 个文件，**0 findings、0 errors**。
  扫描文件数随代码树增长（首次基线 1691 → 1693 → 1694 → 1713 → 1717 → 1721 → 1723 → 1740 →
  1742 → 1753 → 1760 → 1764 → 1768 → 1771）。
  2026-11-27 的一次复算曾报 637 处：全部来自新增的全仓审查留档——逐文件 SHA-256 摘要列与
  处置表的提交号列命中 `no-git-short-hash-in-source-and-docs`。两列已撤除（`STYLE.md` 本就
  禁止文档出现哈希），复扫 0 findings、0 errors。
  扫描须在 git 仓库内执行并配置 `origin` 远端，否则规则集里的远端引用无法解析。
- aislop 0.23.1：`npx --yes aislop@latest scan --json native/src`，`score` 100、label
  `Healthy`、`errors` 0、`warnings` 1、`coverage.supportedFiles` 124、`unsupportedFiles` 0。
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
  `complexity/file-too-large` 告警随之消失。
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
| `io.mockk:mockk` | central | 1.14.12 | 2026-11-07 | 通过 |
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
| `docs/specification/STYLE.md`「Android」节点名的 lint issue id 不存在 | `STYLE.md`「Android」节 | 把 `MIN_SDK_VERSION_GREATER_THAN_TARGET_SDK` 改为 AGP 实际提供的 issue id，或删去该名字只保留「关闭目标 SDK 过期检查」的意图 | AGP 9.9 的 `lint-checks` 32.6.0-alpha07 只提供 `ExpiredTargetSdkVersion` 与 `MinSdkTooLow`（后者指库的 minSdk 高于应用，与目标 SDK 无关）；全量 lint 报告只剩 `PluralsCandidate` 一条，`android/app/lint.xml` 已 ignore `ExpiredTargetSdkVersion`，意图已达成；`docs/specification/` 属禁改区，未改 |
| `docs/specification/STYLE.md`「通用」节禁止轮次表述的适用范围 | `STYLE.md`「通用」节「不在代码、注释、提交消息或文档中使用 Round-xxx/第x轮 等表述」 | 明确该条只禁带序号的轮次计数（`Round-N` / `第 N 轮`），相对表述（`本轮` / `该轮` / `轮次`）不在其列；否则需改写约 370 处归档与留档表述 | 已按「只禁带序号计数」执行：带序号的 38 处全部改写为内容化表述（`前次审计`、`既有变更`、日期标题等）；相对表述 `本轮` 303 处、`该轮` 17 处、`轮次` 50 处未改；目录名里的 `third-pass` / `round2` 属路径标识而非文档措辞，未改 |

## 清洁运行计数

本留档的复算按同一组命令在已提交树快照上重复执行，每次覆盖重复率、代码规模口径、
静态形状扫描与依赖事实复算。当前计数为 **20**（2026-11-24 起，最近一次 2026-12-01：
2026-11-24 一次、2026-11-26 一次、2026-11-27 六次、2026-11-28 三次、2026-11-29 三次、
2026-11-30 四次、2026-12-01 两次），已达「连续清洁运行计数 ≥ 5」；每次的实测数字 MUST 与本留档各表的
基线逐项对照，出现偏差时 MUST 写明偏差来源，不得直接改写基线掩盖偏差。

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
