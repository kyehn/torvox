# 任务

- [x] 定位分叉：设置读取由主线程发起（`viewModelScope` 即 `Dispatchers.Main.immediate`）
- [x] 定位机制：DataStore 首次读取在调用方协程里跨挂起持有内部初始化锁
- [x] 实测复现：`ClearAppDataOrderingTest` 间歇性超时，失败栈落在
      `RunOnce.runIfNeeded` 的锁上
- [x] 判别实验：去掉主线程上的设置读取后失败消失（3 轮 × 30 次全过）
- [x] 修复：日志等级收集器与设置快照上游改走 IO 作用域；`forcedLogLevel` 改
      `@Volatile`
- [x] 回归测试：设置读取线程（RED：修复前 2 次读落在主线程；GREEN）
- [x] 规范补上「设置读取不得由主线程发起」的要求与场景
- [x] `:app:testDebugUnitTest`、`:app:detekt`、`:app:spotlessCheck`、
      `openspec validate --all --strict` 通过
