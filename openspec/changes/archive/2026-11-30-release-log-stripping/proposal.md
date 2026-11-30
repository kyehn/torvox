# Proposal

## Why

发布构建 MUST 剥离调试级日志代码（`logcat-hygiene` 的既有要求），本仓的做法是
`proguard-rules.pro` 里的 `assumenosideeffects`。但那条规则的成员签名与编译产物
不一致：

```proguard
-assumenosideeffects class terminal.emulator.runtime.LogUtil {
    public static void debug(...);
}
```

`LogUtil` 是 Kotlin `object`，`debug` 是**实例**方法
（`public final void debug(String, String, Throwable)`），编译器为默认参数生成的
静态桥接方法才叫 `debug$default`。规则写的是 `static void debug(...)`，匹配不到
任何成员，于是 R8 静默放行：实测发布 APK 的 DEX 里有 95 处对 `LogUtil.debug` 的
引用（`classes.dex` 89 处、`classes2.dex` 6 处），调试级调用点连同消息构造原样
留在发布产物里。

两处配套事实让这个问题一直没被看见：

- `LogLevel.DEFAULT` 早已从警告级改成信息级（发布构建），但 `LogUtil.debug` 的
  调用点仍在产物里，运行时又被等级门控挡住——「运行期不出声」掩盖了「编译期没
  剥离」。
- `assumenosideeffects` 成立的前提是「被移除的调用没有副作用」。本仓的
  `LogUtil.debug` 会写 logcat，前提是发布构建里调试级永远不生效；而持久化的等级
  可能来自调试构建（同一个应用 ID、同一份设置存储），发布构建读到的仍是调试级，
  前提并不成立。

原生侧也有同类缺口：`JNI_OnLoad` 把日志门槛写死为调试级，宿主用持久化设置覆盖它
之前的那段窗口里，发布构建会照常写出调试级日志。

## What Changes

- 剥离规则的成员签名与编译产物对齐（实例方法 `debug` + 静态桥接 `debug$default`）
- 新增构建门禁：发布与 nix 构建 MUST 断言调试级调用点真的被剥离，失配时构建失败
- 发布构建的生效等级 MUST 落在该构建的可用档位内：持久化值超出可用集合时回退到
  缺省等级
- 原生侧的日志等级初值随构建类型：发布构建为信息级，调试构建为调试级
- 修正两处把发布缺省等级写成警告级的过期注释

## Capabilities

### New Capabilities

无。

### Modified Capabilities

- `logcat-hygiene`：发布构建的调试级日志剥离 MUST 真的生效并有构建门禁断言；
  发布构建的生效等级 MUST 落在可用档位内；原生侧的等级初值 MUST 随构建类型。

## Impact

- `android/app/proguard-rules.pro`：剥离规则的成员签名
- `android/app/build.gradle.kts`：新增 `verifyReleaseDebugLogsStripped` 与
  `verifyNixDebugLogsStripped` 两个门禁任务
- `android/app/src/main/java/terminal/emulator/runtime/LogLevel.kt`：新增
  `availableLevels`，`fromOrdinal` 按可用集合夹取
- `android/app/src/main/java/terminal/emulator/ui/SettingsLogLevelSection.kt`：
  等级列表改用 `LogLevel.availableLevels`
- `android/app/src/test/java/terminal/emulator/runtime/LogLevelTest.kt`：新增夹取
  口径的回归钉
- `native/src/android/mod.rs`、`native/src/android/logging.rs`：原生侧的等级初值
  随构建类型
- 受影响的行为：发布 APK 不再含调试级日志调用点；发布构建的日志等级不会停在被
  剥离的档位上；原生侧在宿主同步设置之前不再放出调试级日志
