# jni-boundary Specification

## Purpose

定义 Rust native 引擎与 JVM 之间的 JNI 导出边界：panic 与 Rust 错误如何在越界前
被接住并转成 Java 异常、失败值如何由调用点声明、panic 文本如何保持可读，以及这条
约束如何由静态扫描持续固化，避免一次 panic 带走整个进程。

## Requirements

### Requirement: JNI 导出必须把 panic 转成 Java 异常

Rust 侧导出给 JVM 的每一个函数（`Java_*`）MUST 经 `jni_export_guard!` 守卫：panic 与
Rust 错误 MUST 转为 Java `RuntimeException`，进程 MUST 存活。

panic 越过 `extern "system"` 边界会 abort 整个进程：没有 Java 异常、没有崩溃处理器、
现场只剩 tombstone。守卫把这件事降级为「一次可归因的调用失败」。

失败值 MUST 由调用点声明，MUST NOT 取类型默认值：渲染导出的失败值 `-1` 与「空闲帧」的
`0` 语义不同，取默认值会把 panic 伪装成一帧无输出，渲染线程据此继续空转。

#### Scenario: 导出函数内部 panic

- **WHEN** 任一 JNI 导出函数体内发生 panic
- **THEN** 该 panic MUST 被守卫接住并转为 Java `RuntimeException`，进程 MUST 存活
- **AND** MUST NOT 出现 abort（SIGABRT）导致的进程退出

#### Scenario: 失败值与调用点声明一致

- **WHEN** 守卫把失败转成异常
- **THEN** 返回值 MUST 是该导出函数声明的失败值，MUST NOT 是类型默认值

#### Scenario: 加载期钩子不在守卫范围

- **WHEN** `JNI_OnLoad` 这类由 VM 在加载期调用、没有 `Env` 的导出
- **THEN** 它 MUST NOT 被要求经守卫，也 MUST NOT 被下述静态规则命中

### Requirement: panic 文本必须可读

守卫 MUST 把 panic 载荷转成可读文本：字符串载荷取其原文，其余载荷给出占位说明。
MUST NOT 把所有 panic 都报成同一句「非字符串载荷」——那等于把最该看清的诊断抹掉。

panic 载荷的销毁 MUST NOT 发生在解卷路径上：载荷元素的 `Drop` 若在解卷中再次 panic，
Rust 会直接 abort，守卫连 Java 异常都交不出来。

#### Scenario: 字符串载荷的 panic

- **WHEN** 导出函数以字符串（`&str`／`String`）为载荷 panic
- **THEN** 抛出的 Java 异常消息 MUST 含该字符串原文

#### Scenario: 非字符串载荷的 panic

- **WHEN** 导出函数以非字符串载荷 panic
- **THEN** 抛出的 Java 异常消息 MUST 说明载荷不是字符串，MUST NOT 谎称载荷内容

### Requirement: JNI 导出的守卫约束必须由静态扫描固化

「导出函数经守卫」这条约束 MUST 由仓库内的静态扫描规则表达，使新增导出绕过守卫时
扫描 MUST 命中，而不是只依赖人工复核。

规则 MUST NOT 把非 JNI 导出纳入范围（库内的普通 `pub` 函数没有「越过 FFI 边界」的
问题），MUST NOT 把加载期钩子纳入范围。

#### Scenario: 新增导出绕过守卫

- **WHEN** 新增一个 `Java_*` 导出函数而未使用 `jni_export_guard!`
- **THEN** 静态扫描 MUST 命中该处并报错

#### Scenario: 合规导出不被命中

- **WHEN** 导出函数以 `jni_export_guard!` 作为函数体第一条语句
- **THEN** 静态扫描 MUST NOT 命中该处

#### Scenario: 非 JNI 导出不被命中

- **WHEN** 库内新增一个普通的 `pub` 函数
- **THEN** 静态扫描 MUST NOT 命中该处

### Requirement: 跨 JNI 扁平数据 MUST 用直接量而非 JSON

数据在 JNI 边界上的形状 MUST 由其自身决定，不因「顺手」而套用 JSON。判别标准是
**Kotlin 侧是否会形成一份与 Rust 结构同形的 schema 镜像**：

- 扁平原语集合（三个整数、整数序列、标识序列）MUST 用既有直接量约定回传：
  `IntArray`（`jint_slice_to_int_array`）或 `LongArray`（`u64_vec_to_long_array`）。
- 具名多字段结构、多态判别、可变长字符串集合 MAY 用一次 JSON 编解码，
  但 MUST 在下方登记保留理由，MUST NOT 出现「把失败静默改写为空集合」的回退。

#### Scenario: 扁平集合不得经 JSON

- **WHEN** 新增一项回传 N 个同类型原语的 JNI 查询
- **THEN** 该查询 MUST 返回 `IntArray`/`LongArray` 等直接量，MUST NOT 引入
  `serde_json::to_string` 与 Kotlin 侧可解析该结构的 DTO

#### Scenario: 保留的 JSON 必须写明理由

- **WHEN** 某项回传因字段数量、多态或可变长结构而保留 JSON
- **THEN** 下表 MUST 有对应行，给出字段数/判别方式与「为何直接量会更复杂」的实测对照

### Requirement: 保留 JSON 的边界登记

经实测对照后保留 JSON 的边界逐项记录理由与替代方案的规模，避免后来者重复调研；
保留项的字段一经变更 MUST 同步其单测，MUST NOT 把解码失败改写为空值：

#### Scenario: 保留项不得腐化

- **WHEN** 修改下表 JSON 边界的字段
- **THEN** 对应单测（`PollEventTest`、`ParseEventTest`）MUST 同步更新，
  且 MUST NOT 把反序列化失败改写为空值——空值与「真的没有」必须可区分

保留的边界逐项如下：

| 边界 | 形状 | 保留理由 | 直接量替代方案的实测规模 |
| --- | --- | --- | --- |
| `pollEvent` / `pollResult`（`event.rs`、`ffi.rs`） | 单次调用返回一个事件，3 种变体各自 2–3 个字段，`exit.code` 需表达 `null` 与 0 之别；剪贴板载荷长度不可预知 | 变体判别 + 「一次取出后即消费」的语义由一次 JSON 解码天然保证；拆成标量需跨调用保存槽位，而槽位要引入并发可见性与「取用顺序」两个新失败面 | 至少 1（判别）+ 4（文本/标识/码点/选择区）次调用，外加一处会话级槽位与其线程安全；剪贴板文本还须再加一段长度前缀与分段拉取协议 |
| `pollNotificationEvent`（通知队列） | 单次调用返回一个通知事件，含会话 id、标题、正文三个字段，负载长度不可预知 | 与事件队列同一套 `Event` 枚举、同一 Kotlin `PollEvent` 解码器；通知走独立队列只因后台泵不得取走退出事件，事件形状不变 | 若改为直接量，需新增「会话 id 数组 + 标题数组 + 正文数组」三段并行返回，三段长度必须同步，且 Kotlin 侧要重建同一 schema 镜像 |

已按本标准收敛的形状（供对照，勿回流 JSON）：主题（`theme-configuration`：
`getThemeCatalog` 一次取回整个目录，`u16` 主题数 + 逐条「标志 + 名称长度 +
名称 + 54 字节颜色」）、字体信息（`getFontInfo` 的 `u32` 标志 + 三个 `f32` +
`u16` 名称数 + NUL 分隔 UTF-8 名称，CJK 状态按判别序号传递）、搜索结果
（`searchSelect` 扁平 `IntArray`，命中总数由 `searchSetNeedle` 返回）、会话列表
（`listSessions` 扁平 `LongArray`）、会话标题（`getSessionTitles` 的字符串数组，
按传入顺序对应）。

### Requirement: JNI 边界不得静默截断或静默吞错

跨 JNI 的每个入参 MUST NOT 用 `as` 收窄到更窄的无符号类型：静默截断会让越界值
变成一个**合法但错误**的查询（模式号 65536 落到 DEC 模式 0、鼠标按钮落到「无按键」），
与「该模式确实关闭」无法区分。越界 MUST 抛 `IllegalArgumentException`。

「会话不存在」MUST 与其余故障分用异常类型（`IllegalStateException` 与
`RuntimeException`）：宿主只把前者当作会话竞态并回缺省值，其余异常照实上抛。二者
共用一个类型时，「PTY 写入失败」「主题不存在」「尺寸越界」等真实故障会被一并说成
「会话已销毁」而无声消失。

会话竞态之外的取数失败 MUST NOT 当作「取到了空值」继续：例如读 Java 字符串数组长度
失败若回落成空列表，本次的调用会**替换**掉已登记的数据（用户的字体目录被静默注销）。

#### Scenario: 越界模式号被拒绝

- **WHEN** 以超出 `u16` 的模式号查询终端模式
- **THEN** 抛 `IllegalArgumentException`，MUST NOT 截断后查询另一个模式

#### Scenario: 主题不存在不被说成会话已销毁

- **WHEN** 会话健在但传入未注册的主题标识
- **THEN** 该错误照实上抛，日志与异常都不指会话销毁

#### Scenario: 会话缺失仍按缺省值处理

- **WHEN** 检查之后、调用之前会话被销毁
- **THEN** 调用回缺省值并记一条会话竞态警告，不向上抛

### Requirement: 抛错后不得再调 JNI，且终止条件须与故障分级一致

JVM 侧读到待决异常后，MUST NOT 再调用任何 JNI 函数（JNI 规范只允许极少数调用，
`checkJNI` 下直接 abort 进程）。故「校验失败 → 抛异常」的路径上，返回值 MUST 是调用点
声明的失败常量，MUST NOT 再去构造空数组或取字符串。

抛出的异常类型 MUST 与故障性质一致：会话已退出是正常生命周期终态（与 EAGAIN 同款
记日志返回），MUST NOT 与真实 I/O 故障同抛——击键路径在 UI 线程上，抛出即带走进程。
设置数据失效按 DESIGN 的既定处置执行：记日志并把该设置落回默认值。

#### Scenario: 越界入参不再触发第二次 JNI 调用

- **WHEN** 某个跨 JNI 入参越界触发抛错
- **THEN** 随后的路径不再调用任何 JNI 函数，只交回调用点声明的失败值

#### Scenario: 会话已退出不使击键崩进程

- **WHEN** shell 已退出而退出事件尚未派发，此时按下按键
- **THEN** 该次写入记日志后丢弃，不向上抛异常

### Requirement: 等待终端线程的路径不得跨过注册表锁

JNI 导出若要等终端线程排空（等新单元数据、等 VT 应答），等待期 MUST NOT 跨过
会话注册表锁：注册表读锁挡住写锁，而销毁/切换会话都要写锁，等待期（上限 5s）内
整台终端的会话操作被冻住。会话句柄 MUST 在注册表读锁内取得、锁外使用。

#### Scenario: 换主题等待排空期间注册表仍可写

- **WHEN** 换主题时终端线程尚未排空，换主题路径仍在等待排空
- **THEN** 会话注册表此时仍可取得写锁，销毁或切换会话不被阻塞到排空结束
      （注册表读锁挡住写锁，跨过等待即冻住整台终端）

#### Scenario: 网格尺寸查询不取会话锁

- **WHEN** 查询某会话的网格尺寸
- **THEN** 该次查询 MUST 只读注册表项持有的原子镜像，MUST NOT 取会话锁
      （会话锁会被 PTY 收割与 VT 解析按住数十毫秒，而查询走在 UI 线程；
      取锁还会把注册表读锁一并按住，堵住销毁/切换会话）

网格尺寸的镜像 MUST 把行列打包进**一个**原子量：行列必须成对发布，分成两个
原子量时读方可能取到「新行旧列」的拼接。

#### Scenario: 查询通道取得不取会话锁

- **WHEN** 查询某会话的 VT 查询通道
- **THEN** 该次取得 MUST 从注册表项克隆通道副本，MUST NOT 取会话锁
      （查询走 UI 线程：标题刷新与击键同级、搜索逐键；会话锁会被 PTY 收割与
      VT 解析按住数十毫秒）
- **AND** 注册表项持有的通道 MUST 与终端那一条同通道，否则查询永远等不到应答

#### Scenario: 渲染路径等待会话锁期间不持注册表锁

- **WHEN** 渲染线程取帧时等待会话锁
- **THEN** 该次等待 MUST NOT 持有注册表读锁：会话句柄与本帧的发布载体 MUST 在
      注册表读锁内取得、锁外使用（会话锁可被 PTY 收割与 VT 解析按住数十毫秒，
      而销毁/切换/新建会话都要注册表写锁）

#### Scenario: 单元格尺寸同步不在注册表锁内等会话锁

- **WHEN** 渲染线程同步 Kitty 放置所需的单元格像素尺寸时会话锁被占住
- **THEN** 该次同步 MUST NOT 持有注册表读锁等待会话锁：会话句柄 MUST 在注册表
      读锁内取得、锁外使用，取会话锁 MUST 用不阻塞的方式（拿不到即跳过本帧、
      下一帧重试）
- **AND** 会话锁不可用或尺寸命令未能入队都 MUST 视为本次未同步；未同步时
      MUST NOT 发起本次放置查询或按新几何推进 Kitty 缓存（终端侧仍是旧几何时
      重建的实例与终端算出的放置对不上），MUST NOT 把上一会话的图像实例留给
      新会话绘制
- **AND** 同一会话内 MUST 保留已缓存的放置帧与实例（仅推迟更新）：一次抢锁失败
      不得让屏幕上的图像消失到下一次成功同步（静态图像可能再无输出）；换会话时
      MUST 丢弃旧缓存并整帧重绘

#### Scenario: 选区写入在注册表读锁外取会话锁

- **WHEN** 渲染线程逐帧下发选区（拖动选区每帧一次）
- **THEN** 该次写入 MUST 在注册表读锁内取得会话句柄、锁外取会话锁：MUST NOT 在
      注册表读锁内取会话锁（拖动选区逐帧调用，注册表读锁挡住销毁/切换会话的
      写锁）
- **AND** 取会话锁 MUST 用不阻塞的方式（拿不到即回「未设置」，下一帧重试），
      MUST NOT 排队（排队等于把每帧拖到 PTY 输出的时长）
- **AND** 会话未知 MUST 与「会话锁不可用」分得开：前者按「无需写入」收场，
      后者 MUST 让调用方保留旧值并重试

#### Scenario: 首张图像前同步渲染侧的单元格几何

- **WHEN** 会话的图像存储从空变为非空（此前一直是纯文本）
- **THEN** 渲染线程 MUST 在重查放置前把**渲染侧**的单元格像素几何同步到该会话的
      终端侧，MUST NOT 只按「几何变化」或「换会话」触发同步
- **AND** 理由：纯文本阶段终端侧从未收到渲染侧的几何，宿主推去的是按 surface
      像素整除的近似值（光栅缩放时每列差 1px）；终端按近似值算出的图像像素尺寸
      与渲染侧对不上（80 列宽的图像即差 80px，压到相邻单元格上）

### Requirement: 持锁期间不得抛 JNI 异常

JNI 抛错（`env.throw_new`／`env.throw`）可能触发 JVM 的 GC safepoint：safepoint
期间 JVM 要等所有 Java 线程到达安全点，而 JNI 调用线程正卡在自己的 Rust 锁上，
等不到安全点就放不出锁——持锁抛错会把整台终端冻在 safepoint 上。注册表读锁同时
挡住销毁/切换会话的写锁，冻住的时间还会被放大。

故锁的持有期内 MUST NOT 抛 JNI 异常：

- 会话句柄 MUST 在注册表读锁内取得、锁外使用；
- 入参校验与失败抛错 MUST 在锁外完成；
- 会话锁 MUST 只覆盖不抛错的终端操作，失败 MUST 以返回值带出锁外再抛。

#### Scenario: 会话缺失的异常在锁外抛出

- **WHEN** 注册表里查不到目标会话
- **THEN** 该次调用 MUST 在释放注册表读锁之后抛 `IllegalStateException`

#### Scenario: 入参越界的异常在锁外抛出

- **WHEN** 尺寸或模式号越界
- **THEN** 该次调用 MUST 在释放注册表锁与会话锁之后抛 `IllegalArgumentException`

#### Scenario: 会话锁内的失败在锁外转成异常

- **WHEN** 会话锁内的终端操作失败
- **THEN** 失败 MUST 以返回值带出锁外再抛 `RuntimeException`，MUST NOT 在持锁时抛

### Requirement: 会话注册表锁只由 registry 模块取得

会话注册表与它的读写锁 MUST 只在 `registry` 模块内取得；模块外 MUST 经该模块的
访问器（`with_entry`、`session_handle`、`session_handles`、`session_ids`、
`render_wake`、`with_registry_mut`）访问注册表。会话句柄 MUST 同样只由该模块解出：
模块外 MUST NOT 能在注册表读锁内取得 `Arc<Mutex<Session>>`。

这条约束 MUST 由 Rust 可见性保证（注册表、锁与句柄都关在 `registry` 模块的私有项
里），MUST NOT 只靠人工复核：静态扫描看不穿 `let ... else` 的 `else` 块，写不出
既可靠又不误报的规则，故不用扫描固化。

写锁改动的结果（被摘下的会话条目等）MUST 在写锁释放之后才交给调用方：
`Session::drop` 会杀死子进程并 join 其读取线程（数十至数百毫秒），持锁销毁会把
所有会话操作一起堵住。

#### Scenario: 模块外直接取注册表锁

- **WHEN** 在 `registry` 模块之外直接取得注册表的读锁或写锁
- **THEN** 编译 MUST 失败（注册表与锁是模块私有项）

#### Scenario: 模块外在注册表读锁内取会话句柄

- **WHEN** `registry` 模块之外的代码在注册表读锁内想取出会话句柄去取会话锁
- **THEN** 编译 MUST 失败：`with_entry` 给的 `&SessionEntry` 取不出里面的句柄
      （句柄只能按值从 `registry` 模块的私有类型里取出）

#### Scenario: 销毁会话不在写锁内丢弃条目

- **WHEN** 销毁会话把条目从注册表摘除
- **THEN** 条目的丢弃 MUST 发生在写锁释放之后

### Requirement: Kotlin 查询不得掩盖真实原生故障

原生查询与会话健康检查 MUST 只对明确的会话销毁竞态返回调用点声明的缺省值。其他异常 MUST 原样上抛，MUST NOT 改写为空值、空文本、零或健康状态。

#### Scenario: 会话在查询期间销毁

- **WHEN** 查询因目标会话已不存在而收到会话缺失异常
- **THEN** 调用方获得该查询约定的缺省值，协程取消仍原样上抛

#### Scenario: 原生查询发生真实故障

- **WHEN** 原生查询抛出非会话缺失异常
- **THEN** 该异常原样到达调用方，不被转换为正常查询结果

#### Scenario: 注册表健康检查失败

- **WHEN** 健康检查无法读取原生会话注册表
- **THEN** 本次检查失败，不返回包含空会话表的健康结果
