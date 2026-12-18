# OSC 7 会话标题回退研究

## 现行规范与实现差距

`docs/specification/DESIGN.md` 的会话列表条要求：终端标题通过 OSC 0/2 获得，缺失时使用 OSC 7，并把会话 home 前缀替换为 `~`。本研究只修改实现与 `openspec/` 现行规范，不修改 `docs/specification/`。

当前差距：

- `native/src/terminal/ghostty_terminal/internal/dispatch.rs` 的 `Query::Title` 只读取上游 `Terminal::title()`。
- `native/src/android/ffi/render/session_ops.rs` 的 `session_title` 直接返回该结果，单个与批量 JNI 标题查询都没有 OSC 7 回退。
- `android/app/src/main/java/terminal/emulator/ui/SessionDrawer.kt`、`SessionState.kt` 与 `NativeBridge.kt` 的注释仍声明标题只来自 OSC 0/2。
- `openspec/specs/session-list/spec.md` 仍保留「不得用工作目录充当标题」的旧场景；这与 `docs/specification/` 冲突，应随实现改为现行行为。

已实现的 OSC 9;4 进度、配置编辑与超限分享不属本切片。拖入文件与剪贴板图片由另一条在途改动处理，本切片不触碰其文件。

## 上游数据源

上游 `crates/libghostty-vt/src/terminal.rs` 提供：

- `Terminal::title()`：返回 OSC 0/2 设置的原始字节，未设置时为空。
- `Terminal::pwd()`：返回 shell 上报的原始字节；OSC 7 通常是 `file://` URI，其他 OSC 也可能写入裸路径。上游不解析 URI、不保证 UTF-8。

`on_pwd_changed` 只用于变更通知，不提供本仓需要而查询接口没有的新数据。会话列表本就有按打开/刷新触发的批量标题查询，因此直接在同一次 VT 查询中读取 title 与 pwd 即可，无需新增回调、事件通道或 Kotlin 侧缓存。

`pwd()` 同时可能承载 OSC 9/1337 的裸路径。为严格满足「缺失时使用 OSC 7」，回退只接受 `file://` URI；裸路径与其他 scheme 不充当 OSC 7 标题。

## 设计取舍

### 单次查询保留 title 与 pwd

把 `Query::Title` 的应答从单个 `String` 改为 `(title, pwd)` 两项，避免「标题是 `file://...`」与「标题缺失、pwd 是 `file://...`」无法区分，也避免每个无标题会话每次刷新都发第二次 VT 查询。

`GhosttyTerminal::title()` 保持只返回 OSC 0/2 标题，供既有终端测试与内部调用使用；JNI 的 `session_title` 使用同一查询返回的两项完成回退。批量 JNI 仍只调用一次 `getSessionTitles`，不改变跨 JNI 数据形状。

### home 属于会话而非全局常量

`SessionEntry` 保存创建会话时已经解析好的 `ShellEnv.home`。它随 Nix 变种和调用方配置变化，不能在标题格式化处硬编码路径。`session_title` 在注册表读锁内只克隆查询通道与 home，VT 查询仍在锁外执行。

### URI 与 home 处理

- 仅接受 `file://`；scheme 按 ASCII 大小写不敏感处理。
- 在 scheme 后的 authority 结束位置取第一个 `/` 作为路径起点；`file:///path`、`file://localhost/path` 与带主机名的形式共用同一路径规则。没有路径的 URI 不产出标题。
- 用 `percent-encoding` 对路径做百分号解码，再按既有标题口径做 UTF-8 lossy 转换。该 crate 已在锁文件中，新增为直接依赖不会引入新的第三方源码包。
- 用 `Path::strip_prefix` 做路径组件级 home 匹配：home 本身显示 `~`，子路径显示 `~/...`；仅字符串前缀相同但不是同一目录的路径保持不变。
- title 非空时永远优先，pwd 非法或不属于 OSC 7 形式时保留空标题，不编造回退值，也不把正常的「未上报 OSC 7」当成错误刷日志。

## 修改计划

1. Rust 查询：扩展 `Query::Title` 应答，读取 title 与 pwd；保留单个标题 API 的既有行为。
2. JNI 标题：注册表保存会话 home，`session_title` 实现 title 优先、OSC 7 回退与 home 替换。
3. 注释与现行规范：更新 Kotlin 的标题来源说明；把 `session-list` 的旧禁止场景改为回退场景；同步 `osc-coverage` 与 `code-health` 的上游能力登记。
4. 测试先行：
   - Rust URI/home 纯函数用例覆盖 home、子目录、百分号解码、路径前缀碰撞、非 file scheme、无路径与 title 优先。
   - Rust VT 用例确认同一次查询分别取得 title 与 pwd，且 OSC 0/2 与 OSC 7 不互相覆盖。
   - `NativeBridgeSmokeTest` 经真实 JNI 验证 OSC 7 回退、home 替换和 OSC 0/2 优先级。
5. 验证：定向 Rust 测试、真实 JNI 单测、`cargo fmt`/`clippy`、相关 Gradle 单测与 `openspec validate`；通过后单独提交并推送。

## 错误与边界口径

- title/pwd 的上游读取失败沿用现有查询错误日志与断开值，不伪装成新标题。
- 空 title 是「未设置」的正常状态，不记错误；pwd 不是 `file://` 时只表示没有可用的 OSC 7 回退，不记错误。
- 不 trim 非空 title，不把空白标题改写成 pwd。
- 不自动监听 pwd 变化；标题仍在既有会话元数据刷新点查询，避免新增轮询与状态副本。
