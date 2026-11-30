# 任务

- [x] 定位失配：`javap` 核对编译产物，确认 `LogUtil.debug` 是实例方法、静态桥接
      方法名为 `debug$default`，而规则写的是 `public static void debug(...)`
- [x] 复现：发布构建的 DEX 里实测 95 处 `LogUtil.debug` 引用（`classes.dex` 89、
      `classes2.dex` 6）
- [x] 修正规则：实例方法 `debug` 与静态桥接 `debug$default` 一并列入
- [x] 构建门禁：发布与 nix 构建断言调试级调用点已剥离，失配即失败
- [x] 变异验证：把规则改回旧写法，门禁判红（R8 映射里出现 `LogUtil.debug`），
      恢复后判绿
- [x] 等级集合：发布构建的生效等级夹取到可用档位内，持久化值超出时回退缺省
- [x] 原生侧初值随构建类型：发布构建信息级、调试构建调试级
- [x] 过期注释：发布缺省等级不再写成警告级
- [x] 回归测试：等级夹取口径
- [x] 门禁通过：`:app:detekt`、`:app:spotlessCheck`、`:app:testDebugUnitTest`、
      `cargo test`、`cargo clippy`、`openspec validate --all --strict`
