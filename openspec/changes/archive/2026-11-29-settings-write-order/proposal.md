# Proposal

## Why

用户从界面发起的设置变更没有落盘顺序保证：每次变更各自启一个 IO 协程，两个写
事务到达 DataStore 的先后不由用户的操作顺序决定。于是「先选 A 再选 B」可能存下 A，
「先存后删」可能只剩一条。

主题路径上这条缺陷可以稳定复现：第一次写入挂起时，第二次写入照常落地，最终存下
的是较早那次选择——用户选了新主题，终端与存储却停在旧主题。

字体路径此前用一把互斥锁串行化，但互斥锁只保证「不并发」，不保证「按提交顺序」：
锁按协程实际到达锁的顺序授予，而到达顺序不由用户的操作顺序决定，落盘顺序仍可能
与操作顺序相反。

## What Changes

- 新增 `SettingsWriteQueue`：设置变更在调用点同步入队，由单个消费者按 FIFO 执行，
  执行顺序恒等于提交顺序，也恒等于用户的操作顺序
- 终端主题（五个设置器）、字体家族与字号、Shell 启动入口的增删改、日志等级全部
  走同一条队列
- 队列由单例持有，作用域与应用同寿：ViewModel 被销毁时待写的设置变更仍能落盘
- 规范补上「用户发起的设置变更按操作顺序落盘」的要求，并把字体与主题两处既有
  要求的措辞对齐到队列语义

## Capabilities

### New Capabilities

无。

### Modified Capabilities

- `settings-propagation`：新增「用户发起的设置变更按操作顺序落盘」的要求
- `font-selection`：「字体家族与字号提交串行生效」由互斥锁改为串行队列，并补上
  落盘顺序与提交顺序一致的场景
- `theme-configuration`：「应用与错误处理」补上主题变更的落盘顺序要求

## Impact

- `android/app/src/main/java/terminal/emulator/settings/SettingsWriteQueue.kt`：新增
- `android/app/src/main/java/terminal/emulator/ThemeManager.kt`：主题变更改走队列
- `android/app/src/main/java/terminal/emulator/FontManager.kt`：字体提交由互斥锁改走
  队列
- `android/app/src/main/java/terminal/emulator/TerminalViewModel.kt`：注入队列，
  Shell 入口与日志等级的写入改走队列
- `android/app/src/test/java/terminal/emulator/ThemeManagerTest.kt`：新增落盘顺序回归
- `android/app/src/test/java/terminal/emulator/FontManagerTest.kt`：新增落盘顺序回归
- `android/app/src/test/java/terminal/emulator/settings/SettingsWriteQueueTest.kt`：新增
- 受影响的行为：设置变更的落盘顺序与用户的操作顺序一致
