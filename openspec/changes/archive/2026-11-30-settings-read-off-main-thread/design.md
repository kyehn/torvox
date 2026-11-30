# 设计

## 问题的准确形状

表面上这是「Robolectric 里 `runBlocking` 占住主线程，测试间歇性超时」。真实的形状
是：**设置读取的发起线程决定了 DataStore 内部初始化锁由谁跨挂起持有**。

DataStore 1.3.0 的初始化是 `RunOnce`：

```kotlin
suspend fun runIfNeeded() {
    if (didRun.isCompleted) return
    runMutex.withLock {
        if (didRun.isCompleted) return
        doRun()               // 内部 withContext 到 DataStore 自己的 IO 作用域
        didRun.complete(Unit) // ← 在调用方的上下文里执行
    }                         // ← 解锁也在调用方的上下文里执行
}
```

`doRun()` 里的 `withContext` 换掉了 Job：块本身在 IO 上跑完，但**恢复**回到调用方
的调度器。于是 `didRun.complete` 与 `runMutex` 的解锁都要等调用方在自己的线程上
恢复。

调用方是 IO 线程时，这没有问题：IO 线程不会被应用占住。调用方是主线程时，主线程
被占用 ⇒ 锁不释放 ⇒ 其它线程的设置读取全部卡在 `runMutex.lock()`。

## 为什么此前是主线程

两处：

1. `viewModelScope.launch { settingsRepository.logLevel.collect { … } }`——
   `viewModelScope` 是 `Dispatchers.Main.immediate`。
2. `settingsRepository.settings.stateIn(viewModelScope, WhileSubscribed(…))`——
   `stateIn` 的上游在给定作用域的上下文里跑，故订阅一发生，主线程就成了读取的
   发起者。

## 为什么改作用域而不是改测试

改测试（让 `runBlocking` 不占住主线程）能消掉症状，但生产上主线程被占用是常态：
启动期主线程忙着布局与类装载，ANR 前主线程也在忙。主线程一忙，初始化锁就按主
线程的忙闲程度被扣住——扣住期间设置写入队列整体停滞，用户改了字号却没存上。

把读取移到 IO 线程，锁的持有者就不是「会被应用占住」的线程了：IO 线程不会因为
应用的主线程繁忙而停下。

## 为什么作用域的 Job 仍取自 viewModelScope

设置读取的生命周期必须跟着 ViewModel：ViewModel 销毁后不该再有设置读取在跑，也
不该有协程继续持有 DataStore 的初始化锁。只换调度器、不换 Job，即
`CoroutineScope(viewModelScope.coroutineContext + TerminalDispatchers.inputOutput)`。

## `forcedLogLevel` 为什么加 `@Volatile`

收集器移到 IO 线程后，`forceLogLevel()`（主线程调用）与收集器里的读取分属两个
线程。原先同在主线程时不需要可见性保证，现在需要——否则主线程写入的强制等级
可能迟迟不被 IO 线程看到。

## 界面侧为什么不受影响

`stateIn` 的**上游**在 IO 上跑，产出的仍是 `StateFlow`；Compose 侧
`collectAsStateWithLifecycle()` 照旧在主线程消费快照。`StateFlow` 的值可从任意
线程写入，消费侧在自己的调度器上恢复。
