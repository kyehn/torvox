# 任务

- [x] 定位分叉一：`logcat-hygiene` 与 `kitty-graphics` 对共享内存介质的拒绝归属口径相反
- [x] 定位分叉二：`documents-provider` 的监视上限「约 128」与实现的 64 不符
- [x] 核实上游绑定未暴露 `UnsupportedMedium` 具名变体（可见错误文本为
      `EINVAL: unsupported medium`）
- [x] 核实实现的监视上限为 `MAX_WATCHED_DIRECTORIES = 64`，且按最近使用淘汰已实现
- [x] 改写两处规范并同步 `DocumentWatcher` 的类注释
- [x] `openspec validate --all --strict`、`:app:detekt`、`:app:spotlessCheck`、
      `:app:testDebugUnitTest` 通过
