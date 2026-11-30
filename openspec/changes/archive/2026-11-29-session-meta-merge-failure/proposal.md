# Proposal

## Why

会话抽屉的标题与工作目录来自一次批量 JNI 查询（`getSessionTitles` / `getSessionPwds`）。
查询失败时宿主侧用 `runCatchingCancellable { … }.getOrNull()` 取值，整个数组变成
null，而随后的合并直接把 `null` 当成「该会话没有标题 / 没有目录」写进列表：一次
JNI 故障会让**全部**会话的标题与工作目录同时被抹成空串，且日志里没有任何痕迹。

同一仓库的运行期标题刷新路径（`TerminalRuntime.scheduleActiveSessionTitleRefresh`）
早已定下相反的口径——「查询失败时不动已有标题：宁可显示旧标题，也不要把还能用的
名字抹成空」。两处口径不一致，抽屉的批量路径少了这条保护。

工作目录另有第三种「取不到」：原生返回空串表示 shell 尚未上报 OSC 7。原生契约
（`NativeBridge.getSessionPwds` 与 Rust 侧 `session_pwd`）明确要求调用方据此保留
上一次已知的目录，而宿主侧把空串直接写进列表，等于用「还没有」顶掉「已经知道」。

## What Changes

- 批量查询失败时记一条警告，MUST NOT 静默
- 合并口径抽成纯函数 `mergeSessionMetas`：整批失败、该会话已不在注册表、shell
  尚未上报 OSC 7 三种情况都保留上一次已知的值
- 规范补上「元数据查询失败不得抹掉已知值」的要求与场景

## Capabilities

### New Capabilities

无。

### Modified Capabilities

- `session-list`：会话元数据的批量查询失败或尚未上报时 MUST 保留上一次已知的
  标题与工作目录，MUST NOT 抹成空串，且失败 MUST 留痕。

## Impact

- `android/app/src/main/java/terminal/emulator/SessionState.kt`：新增纯函数
  `mergeSessionMetas`
- `android/app/src/main/java/terminal/emulator/TerminalViewModel.kt`：
  `refreshSessionMetas` 改用该函数，查询失败记警告
- `android/app/src/test/java/terminal/emulator/SessionMetaMergeTest.kt`：合并口径的
  表驱动回归钉
- 受影响的行为：会话抽屉的标题与工作目录在一次 JNI 查询失败后保持原值，不再整表
  清空
