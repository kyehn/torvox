# Proposal

## Why

设置读取此前由主线程发起：`TerminalViewModel` 的日志等级收集器跑在 `viewModelScope`
（`Dispatchers.Main.immediate`）上，设置快照的 `stateIn` 上游也用同一个作用域。

DataStore 的首次读取会在**调用方**协程里持有它内部的初始化锁：读本身在 IO 上做完，
锁却要等调用方在自己的调度器上恢复才释放（`RunOnce.runIfNeeded` → `doRun()` 里的
`withContext`，恢复后才有 `didRun.complete` 与解锁）。调用方是主线程时，主线程一旦
被占用，这把锁就迟迟不释放：

- 其它线程的设置读取全部卡在初始化锁上；
- 设置写入队列（主题、字号、字体族、Shell 入口、日志等级、清除应用数据）随之停滞；
- DataStore 的更新通知协程（等 `didRun`）不启动，界面再也收不到设置变化。

真机上主线程被占用的窗口是启动期与 ANR 前的主线程繁忙；Robolectric 里则是
`runBlocking` 直接占住主线程——`ClearAppDataOrderingTest` 的间歇性超时即由此而来
（失败栈落在 `RunOnce.runIfNeeded` 的锁上）。

## What Changes

- 设置读取改到 IO 调度器：日志等级收集器与设置快照的 `stateIn` 上游共用一个
  IO 作用域（Job 仍取自 `viewModelScope`，生命周期不变）
- `forcedLogLevel` 改为 `@Volatile`：收集器与写入方此后跨线程
- 规范补上「设置读取不得由主线程发起」的要求与两个场景
- 回归测试：观测设置流在哪个线程上被收集

## Capabilities

### New Capabilities

无。

### Modified Capabilities

- `settings-propagation`：新增「设置读取不得由主线程发起」的要求

## Impact

- `android/app/src/main/java/terminal/emulator/TerminalViewModel.kt`：新增 IO 作用域，
  设置读取改走它；`forcedLogLevel` 改为 `@Volatile`
- `android/app/src/test/java/terminal/emulator/SettingsReadThreadTest.kt`：新增
- 受影响的行为：设置读取不再占用主线程；主线程繁忙时设置写入队列不再被读取卡住
