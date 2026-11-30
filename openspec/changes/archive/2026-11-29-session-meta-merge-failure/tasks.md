# 任务

- [x] 定位分叉：`refreshSessionMetas` 用 `getOrNull()` 取整批结果，失败后把 null
      当成「无标题 / 无目录」写进列表
- [x] 合并口径抽成纯函数 `mergeSessionMetas`：整批失败、元素为 null、目录为空串
      三种情况都保留上一次已知的值
- [x] 查询失败记一条警告，不再静默
- [x] 回归测试：整批失败保留、元素为 null 保留、未上报 OSC 7 保留、正常取值
      覆盖、活会话无标题为空串
- [x] 变异验证：把「整批失败保留」改回抹空判红
- [x] 规范补上「元数据查询失败不得抹掉已知值」的要求与场景
- [x] `:app:testDebugUnitTest`、`:app:spotlessCheck`、`:app:detekt` 通过
