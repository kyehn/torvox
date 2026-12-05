# tuxport 研究留档

## 定位

Tuxport 是单进程、无 root、在应用进程内运行用户态 Linux 的 Android 终端。它没有采用
Termux 的“执行真实 Linux ELF”路线，而是用同 ISA 动态二进制翻译（DBT）加用户态内核，
在 Android 应用地址空间里虚拟出 Linux ABI；Alpine 3.24 随 APK 提供，也支持导入 Termux
bootstrap。终端前端使用 `libghostty-vt`，绘制是自绘 `View` + Canvas，不用 Compose。

研究快照：`fb9d0ef3a498daec6895c8ecf4e351bf85cbc89f`（2026-12-02），
`AGPL-3.0-or-later`。本文件只记录事实与取舍，不复制其代码；该许可证与任何代码搬运都
需要单独评估。

## 规模

| 组成 | 规模 |
| --- | --- |
| 全部源码（Rust/C/汇编/Kotlin） | 162,885 行 |
| 仓库文件 | 1,024 个 |
| 用户态内核 | 107,127 行，83 个 Rust 文件 |
| CPU 引擎（解释器 + DBT + 汇编） | 13,529 行 |
| Android 主源码 | 15,161 行，44 个 Kotlin 文件 |
| Android 仪器测试 | 3,877 行，16 个 Kotlin 文件 |
| 宿主侧 Rust/C（Android + CLI） | 7,167 行 |
| 内核/引擎测试与差分工具 | 9,809 行，304 个文件 |
| JNI 导出 | 48 个 |

终端相关代码集中在：

- `android/app/src/main/java/io/github/sajadxdp0/tuxport/VtView.kt`：2,176 行，输入、选择、
  IME、手势、画布。
- `.../VtSession.kt`：692 行，PTY、线程、快照、事件。
- `.../TerminalService.kt`：1,334 行，内核、标签页与通知。
- `.../VtRenderer.kt`：471 行；`VtFrame.kt`：176 行；`VtNative.kt`：336 行。
- `hosts/android/src/vt.c`：3,503 行；`hosts/android/src/vt.rs`：1,834 行。

## 为什么不是 Termux 的另一个壳

关键约束来自 Android 进程模型：普通应用不能 `fork`/`exec` 自带二进制，也没有 root。
Tuxport 因此把 guest 线程实现成宿主线程，把“系统调用”实现成用户态内核调用，把客户机
地址空间实现成软 MMU；未修改的 aarch64 ELF 由引擎翻译后执行。README 与
`docs/design/README.md` 的定位描述是单进程、可在 Google Play 分发、类似 iSH 的
Android 对应物。

这意味着：

- 每个 guest 线程对应一个宿主线程；guest 进程是内核对象，所有 guest 进程共享同一宿主
  地址空间，`fork` 的隔离、写时复制、信号与退出都要由用户态内核自己实现。
- 内核有一把全局大锁（BKL），并为核心路径保留少量 no-BKL 快路径；这是以简单换并发，
  不是传统 Linux 内核的锁粒度。
- 引擎的 Tier 0 逐条解释，Tier 1 做同 ISA 翻译；软 TLB、128 MiB 代码缓存、块链接、
  失效与工作集回收都在引擎内部完成。
- 终端只负责字节流，不参与客户机进程调度；它和普通 Android 终端一样面对 PTY、VT 状态
  与绘制，只是 PTY 的另一端是本应用的用户态内核。

本仓的产品模型相反：使用 Termux bootstrap，执行真实 Linux 二进制，终端状态、PTY 与
GPU 绘制归 Rust。Tuxport 的引擎/内核不能移植，也没有移植价值。

## 分层

Tuxport 的边界是真实存在的，但“库化”只完成了一半。

1. `core/engine`：C 实现的 CPU 引擎，公开契约很窄；`include/tuxport/engine.h` 只暴露
   CPU 状态、退出原因、kick、断点与 Tier 1 实例。Rust 绑定在 `core/engine/src/lib.rs`。
2. `core/kernel`：Rust 用户态内核，按 35 个模块 map 拆分（`kernel/mm`、`kernel/tty`、
   `kernel/vfs`、`kernel/signal` 等），实现 Linux ABI、文件系统、网络、命名空间与进程。
3. `hosts/`：`tuxport-run` 是开发用 CLI 宿主；`hosts/android` 是 Android 宿主。两者复用
   同一内核，说明内核有真正的宿主抽象，不是只服务一个 Activity。
4. `android/app`：`TerminalService` 持有唯一的 `Machine`，每个标签页持有
   `VtSession`（PTY + 原生 terminal）；`VtView` 是终端 View，自己处理 Canvas、IME、
   选区、手势与叠加层。

但 Android 终端本身不是库：

- 48 个 JNI 导出、3,503 行 `vt.c`、1,834 行 `vt.rs`，把 `TuxportVt`、帧格式与
  `VtScreen`/`VtView` 绑成一个应用内协议；没有公开 AAR，也没有第二宿主消费它。
- `vt.c` 同时承担 libghostty C API 封装、帧序列化、选择/搜索/图像和快照；`vt.rs` 再加
  线程安全 `Tab` 与 JNI 边界。三语言边界的类型与所有权规则需要人工保持一致。
- `VtView` 2,176 行，说明“终端 View”仍是应用层大件；这与本仓 `TerminalSurface` 的
  体量问题同源，不是可抄的拆分答案。

结论：Tuxport 是“内核/引擎有内部库边界、终端仍是 mono-app”的案例。它能证明窄 C ABI
可以做，但不能证明终端已经库化；对本仓的借鉴应落在边界契约与进程/线程职责，而不是
照搬 48 个 JNI 或三语言链路。

## 终端管线

### 会话与线程

`VtSession.start` 启动三条守护线程：

- `vt-waiter`：等待 shell 退出，取退出码并结束会话。
- `vt-pump`：从控制台 PTY 读输出，喂给 `libghostty-vt`；输出改变状态时置 dirty，并
  调用一次 `onOutput`。连续输出被合并成一次重绘请求。
- `vt-writer`：接收输入队列并写入 PTY；写失败按会话错误处理。

终端状态与帧由原生侧持有；Kotlin 只保存会话表、标签页和 UI 状态。标签页切换不复制
终端对象，只换当前 `VtSession` 与 `VtView` 的绑定。

### 帧协议

`vt.c` 定义了一个紧凑的二进制帧，`VtFrame.kt` 在 Kotlin 侧原地读取：

| 部分 | 大小 | 内容 |
| --- | --- | --- |
| 头 | 64 字节 | 列/行、dirty、光标、默认色、光标色、行数、视口/标志、选区、滚动、搜索、图像数、overscan、指针形状、动画时刻 |
| 图像放置 | 56 字节/个 | id、图层、generation、目标矩形、源矩形、图像尺寸 |
| 行头 | 12 字节/行 | y、单元格数、额外码点数、选区列范围 |
| 单元格 | 16 字节/个 | 首码点、fg、bg、属性、额外码点数 |
| 额外码点 | 4 字节/个 | 一个字素簇的后续码点 |

几个值得注意的语义：

- dirty 为 0/1/2：无变化、部分行、全帧；行在单元格或搜索标记变化时发送；图像放置变化
  会强制整帧。
- 标志位覆盖鼠标跟踪、备用屏、备用滚动、焦点事件、选区、矩形选区、搜索未追平、输出
  未稳定/同步输出仍持有。
- 光标有 `CURSOR_LOCK`：密码输入无回显时显示锁定光标，并让 IME 关闭联想；这是产品层
  的安全输入提示，不是 VT 标准。
- 搜索未追平或输出未稳定时，View 会再取一帧继续追；这避免一次重绘承担全部搜索/解析
  工作。
- 帧缓冲是 native 持有的 direct `ByteBuffer`，只在下一次 `frame()` 前有效；View 立即
  读取并复制到自己的镜像。它避免每帧分配，但仍是跨语言快照，不是共享内存渲染。

### 绘制

`VtRenderer` 用 Canvas 画单元格、字形和 Kitty 图像，不依赖 GPU；`VtView` 负责触摸、
选择手柄、搜索栏、IME 与滚动。图像按图层与 generation 绘制，帧里只带放置和像素查询
所需的信息，像素由 `VtNative.image` 复制到 `Bitmap`。

这与本仓的架构相反：本仓由 Rust 持有渲染状态并经 `wgpu` 直接绘制，Kotlin 不持有逐帧
网格快照。Tuxport 的帧协议解决的是“C 终端状态 → Canvas”的跨语言绘制，不是通用终端
渲染的必然选择。

### 会话恢复

Tuxport 会周期性保存标签页：

- `libghostty-vt` 的整终端快照上限 16 MiB；落盘时 zlib 压缩，文件名取内容摘要。
- 快照带 `libghostty-vt` 版本；版本不匹配时解码失败，退回纯文本 transcript。
- transcript 最多保留 256 KiB（约 2,000 行）；新标签从保存的登录目录重新启动 shell。
- 保存索引与文件采用“临时文件 + rename”，进程被系统杀死后下次启动恢复标签页；
  客户机进程本身不恢复，只恢复终端画面并启动新 shell。

这套设计对 Tuxport 的“随时被系统杀死”场景很合适，但与本仓规范冲突：本仓明确禁止会话
数据持久化与恢复，进程重启后不得重建终端状态。因此只能作为“如果将来改变产品约束”的
参考，不能落地。

### 交互特性

Tuxport 终端还包含一些可以单独研究的产品点：

- OSC 133 提示符标记：`atPrompt`/`busy`、跳到上/下一个提示符、点击提示符移动 shell
  光标、命令结束通知。
- 密码输入检测：控制台无回显时锁定光标并关闭 IME 联想。
- Kitty 图像、选区、搜索、链接、剪贴板、tmux 分屏/重连、通知与隐私锁。

本仓的 `osc-coverage` 已明确 OSC 133 不消费；`prohibited-features` 禁止粘贴确认等
交互。没有先在 `DESIGN.md` 声明前，不应因 Tuxport 有这些特性而添加。

## 工程方法

- `.agents/MODULES.md` 是模块登记表；`.agents/maps/` 有 58 个模块地图（其中内核 35 个），
  `.agents/decisions/` 有 59 份决策记录。`AGENTS.md` 要求在改代码前先读受影响模块的
  map 与 decision，再按需展开源码，而不是让代理通读全仓。
- 测试链路分五层：指令级 lockstep、LTP、端到端场景、与原生 ARM64 Linux 的差分、
  Android 仪器测试。CI 有四个工作流：Linux arm64 的 `cargo test`，与原生 ARM64 Linux
  对比的 difftest，Android 构建/lint，以及需要 rootfs/网络的重型 full 套件。
- Android 侧没有 JVM 单测，16 个仪器测试文件覆盖内核桥、终端交互、文件、隐私、浏览器、
  启动与运行策略；`android/tests` map 明确写着 CI 不运行这些测试（需要 KVM），只在
  本地/设备上跑。测试投入集中在内核正确性，终端 UI 的自动化覆盖相对薄。
- 设计文档先钉“最危险的假设”：例如先做 Tier 1 性能探针，用实测决定是否继续软 MMU
  路线，再投入完整内核。这个顺序值得借鉴到高风险重构，而不是先写完整实现再验证。

## 已核实局限

- **执行模型不可移植**：用户态内核 + DBT 是为“不能 exec 的 Android 应用”设计的；
  本仓用 Termux bootstrap 执行真实二进制，二者不是同一问题。照搬会推翻本仓的 PTY、
  bootstrap 与性能模型。
- **终端不是库**：48 个 JNI、`vt.c` + `vt.rs` + Kotlin 三层、帧协议与 `VtView` 强耦合；
  没有稳定终端 API，也没有第二消费者。它的“分层”主要发生在 engine/kernel，不在终端。
- **Canvas 帧协议与本仓渲染模型冲突**：本仓 `DESIGN.md` 明确 Kotlin 不持有逐帧网格
  快照，绘制在 Rust/wgpu；引入 Tuxport 的帧协议会重复状态并增加拷贝。
- **恢复能力与本仓禁令冲突**：快照、transcript、标签页恢复均属于本仓明确禁止的会话
  持久化。
- **交互特性未在本仓声明**：OSC 133、密码锁光标、粘贴确认、隐私锁都不是当前规范内容；
  不得以“上游有”为由直接加入。
- **许可证**：AGPL-3.0-or-later；只可研究思想，代码搬运需单独合规评估。
- **测试结论的边界**：其 Android 仪器测试未进 CI，真实设备/IME/手势覆盖有限；不能把
  其测试数量当作终端质量的证明。

## 与本仓对照

| 主题 | Tuxport | 本仓 | 结论 |
| --- | --- | --- | --- |
| 执行环境 | 应用内用户态 Linux + DBT | Termux bootstrap + 真实进程 | 不移植 |
| 终端状态 | 原生 C/Rust + Kotlin 镜像 | Rust 持有，Kotlin 不持帧 | 保持本仓 |
| 绘制 | Canvas + 跨语言帧 | Rust wgpu 直接绘制 | 保持本仓 |
| 输出合并 | dirty + 一次 `onOutput` | PTY 背压 + 渲染门控 | 核对是否等价，不搬代码 |
| 会话恢复 | 16 MiB 快照 + transcript | 明确禁止 | 不采用 |
| 提示符/密码交互 | OSC 133 + 光标锁 | 未声明 | 先改 DESIGN 再谈 |
| 边界 | engine/kernel 窄契约，终端 app-bound | Rust 分层，Kotlin 仍有泄漏 | 学契约，不学三语言链路 |
| 测试 | lockstep/difftest 强，Android 测试弱 | 单测强，需继续补终端集成 | 只借差分思路 |

可执行的结论只有四条：

1. 不引入 Tuxport 的 VM/DBT/用户态内核，继续使用 Termux bootstrap。
2. 不引入 Kotlin 帧协议；现有 Rust/wgpu 直接绘制是更深的模块边界。
3. 把帧协议里的状态清单当作本仓渲染/会话规范的核对表：备用屏、焦点、选区、搜索追平、
   输出待定、overscan、动画、指针形状、密码锁；逐项确认已有归属或明确不实现。
4. 检查本仓输出合并是否真的做到“一次输出 burst 一次重绘”；Tuxport 的 dirty 标志与单次
   `onOutput` 是这个问题的最小实现，不需要复制它的线程结构。

## 参考锚点

- `README.md`：产品约束、执行模型、构建入口。
- `docs/design/README.md`：单进程目标、硬约束、总体架构。
- `docs/design/13-engineering.md`：模块划分、开发/测试宿主、CI 分层。
- `docs/design/14-milestones.md`：先验证高风险假设的顺序与 Tier 1 性能门槛。
- `.agents/maps/engine.md`：Tier 0/1、软 TLB、退出原因与 kick。
- `.agents/maps/kernel/tty.md`：PTY、控制台与终端内核侧。
- `.agents/maps/android/vt.md`、`vtcore.md`、`vtview.md`、`vtrender.md`：终端分层。
- `hosts/android/src/vt.c`：帧格式、选择/搜索/图像、快照与恢复。
- `hosts/android/src/vt.rs`：JNI、`Tab` 锁、direct `ByteBuffer` 帧。
- `android/.../VtSession.kt`、`VtView.kt`、`VtFrame.kt`、`Tabs.kt`：会话、View、帧读取、
  持久化。
