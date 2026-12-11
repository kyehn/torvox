# Tasks

## 1. 原生失败边界

- [x] 1.1 删除装载状态、轮询和缺省值兜底，保留桥接方向并确认生产源码无旧接口引用
- [x] 1.2 调整 failsafe 与预装载回归测试，通过完整 JVM 单测及模拟器预装载测试

## 2. 规范与质量

- [x] 2.1 同步层边界规范，通过 Detekt、Spotless、仪器 APK 编译和 `openspec validate --all --strict`
