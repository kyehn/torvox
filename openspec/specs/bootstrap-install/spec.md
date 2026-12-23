# bootstrap-install Specification

## Purpose

bootstrap 经 staging 目录的原子安装行为：解压防护、清单建链、原子换入；
安装后脚本由用户自行处理。

## Requirements

### Requirement: staging 解压与滑移防护

安装 MUST 先确认 staging 区不存在；已存在时 MUST 拒绝执行，MUST NOT 清空、覆盖或复用。
「存在」MUST 包含符号链接（含悬空链接）：`exists()` 跟随链接，悬空链接会报不存在，
放行后解压经链接写进链接目标、原子换入又把链接本身发布成 prefix。建好之后 MUST 再确认
staging 是真实目录而非链接。
现有 prefix 存活到原子换入为止；归档条目 MUST 拒绝绝对路径与 `..` 逃逸及落 staging 根自身；
安装包体积 MUST NOT 设上下限（DESIGN Bootstrap 节），解压总量同样 MUST NOT 设上限；
清单设 1 MiB 上限以免无界读取 OOM。

#### Scenario: staging 已存在时拒绝

- **WHEN** 安装开始前 `/data/data/com.termux/files/usr-staging` 已存在
- **THEN** 安装拒绝执行，不删除或覆盖该目录，也不触碰现有 prefix

#### Scenario: staging 是悬空链接时拒绝

- **WHEN** 安装开始前 staging 路径是一个指向不存在目录的符号链接
- **THEN** 安装拒绝执行，MUST NOT 经链接写出链接目标，MUST NOT 把链接发布成 prefix

#### Scenario: 失败保留旧 prefix

- **WHEN** 解压或建链失败
- **THEN** 丢弃本次创建的 staging 区，现有 prefix 保持可用

#### Scenario: 恶意条目被拒

- **WHEN** 归档含绝对路径或 `..` 逃逸条目
- **THEN** 安装失败并清理 staging，不写 prefix

#### Scenario: 单个大条目写入期间取消

- **WHEN** 用户在归档条目尚未写完时取消安装
- **THEN** 解压循环 MUST 在下一次读取前中断，清理 staging，不得继续写完整个条目

### Requirement: staging 清理的删除语义

安装失败后丢弃 staging 区时，删除 MUST NOT 跟随符号链接：链接只删 inode 自身，
MUST NOT 删掉链接目标里的内容。遍历 MUST NOT 靠递归——自指链接会让递归打到
StackOverflowError，而 Error 绕过 catch，整进程崩溃。

删除 MUST 把「探测失败」与「不存在」分开：探测失败的条目 MUST 按未清干净记账
（输出错误日志），MUST NOT 计入「已清干净」。清不净 MUST 被调用方检查：清不净的
staging 区会被下一次安装直接拒绝，故 MUST 输出错误日志说明这一点。

#### Scenario: staging 里的符号链接不牵连目标

- **WHEN** staging 区里有指向别处目录的符号链接，安装失败后清理 staging
- **THEN** 链接本身被删除，链接目标里的内容 MUST 保持原样

#### Scenario: 探测失败按未清干净记账

- **WHEN** 清理 staging 时某个条目的属性探测失败
- **THEN** 该条目 MUST 按未清干净记账并输出错误日志，MUST NOT 被当成「已经不在」

### Requirement: 清单建链

`SYMLINKS.txt` 缺失 MUST 失败；符号链接路径与目标 MUST 同受逃逸校验，绝对目标只允许落在规范 prefix 内；`EXECUTABLES.txt` 可执行项 MUST 赋予执行位。

绝对目标 MUST 重写到本机 prefix 后再建链：官方包 SYMLINKS.txt 里的旧式绝对路径
（`…/files/usr/…`）取该分段之后的后缀拼到本机 prefix，落盘的链接 MUST 指向重写后
的路径——校验与建链 MUST 用同一个路径，否则链接会指向归档里的旧 prefix 而断裂。

不含 `files/usr/` 分段的绝对目标分两种：**沙箱根**路径（Nix 引导包里 store
目录的路径——引导环境把 prefix 的顶层目录绑成沙箱里的同名路径）MUST 把根
重新落到 prefix，判据是「引导包确实提供了那个顶层目录」；其余绝对目标 MUST
原样保留，由规范路径校验决定接受与否。

#### Scenario: 缺清单失败

- **WHEN** 归档无 `SYMLINKS.txt`
- **THEN** 安装失败并清理 staging 区（残留的 staging 会让后续安装一律拒绝）

#### Scenario: 链接逃逸被拒

- **WHEN** 链接路径或目标逃出 staging 或规范 prefix
- **THEN** 安装失败并清理 staging

#### Scenario: 绝对目标重写到本机 prefix

- **WHEN** SYMLINKS.txt 的目标形如 `/data/data/com.termux/files/usr/bin/gawk`，
      而本机 prefix 在 `/data/user/10/com.termux/files/usr`
- **THEN** 链接 `bin/awk` 指向本机 prefix 下的 `bin/gawk`，不是归档里的旧路径

#### Scenario: 沙箱根目标落回 prefix

- **WHEN** SYMLINKS.txt 的目标形如沙箱根 store 目录下的包路径（`…-bash/bin/sh`），
      且引导包提供了 store 所在的顶层目录
- **THEN** 链接指向本机 prefix 下的同一路径，MUST NOT 指向 prefix 之外
      （那会让安装因「不安全的目标」失败——Nix 变种即装不上引导包）

#### Scenario: 未提供该顶层目录时保持原样

- **WHEN** SYMLINKS.txt 的目标形如 `/etc/hosts`，而引导包没有 `etc/` 顶层目录
- **THEN** 目标 MUST 原样保留，由规范路径校验拒绝（安装失败，而不是装出断链）

### Requirement: 原子换入与回滚

换入 MUST 经同文件系统 rename；既有 prefix MUST 先移入随机后缀备份再换入，失败 MUST 恢复备份；成功后备份保留由用户手动删除，从不自动删除；不写任何安装标记，状态只认启动入口存在性。

#### Scenario: 旧目录备份保留

- **WHEN** 安装成功且既有 prefix 存在
- **THEN** 旧目录以随机后缀保留，新目录就位

#### Scenario: 换入失败回滚

- **WHEN** staging 换入失败
- **THEN** 备份恢复为 prefix，旧引导仍可用

### Requirement: 应用不运行安装后脚本

换入完成后应用 MUST NOT 运行 `postinstall`、`termux-bootstrap-second-stage.sh`
或任何等价流程；这类脚本的运行与失败交给用户处理。

#### Scenario: 换入完成

- **WHEN** staging 已原子换入 prefix
- **THEN** 安装完成，应用不执行 prefix 内的任何安装后脚本

### Requirement: 所有安装入口共用进程互斥

同一进程内的在线与离线安装 MUST 共用同一把安装互斥锁，锁覆盖下载或中转复制与安装
全过程；任一入口持锁时，另一入口 MUST 返回 `already_in_progress`，MUST NOT 读取新归档或
触碰 staging。

#### Scenario: 在线安装期间拒绝离线安装

- **WHEN** 在线安装已持锁且仍在下载，用户随后选择离线归档
- **THEN** 离线入口返回 `already_in_progress`，不打开所选 URI

### Requirement: 离线安装的中转包必须清理

离线安装（本地路径选包）MUST 把引导归档复制到应用数据目录下的中转位置，并 MUST 在复制
与安装**全过程**结束后删除该中转副本：复制中途失败留下的半截内容同样必须删除。

中转包落在用户数据树内，系统从不清理该目录，故残留即永久占用。离线 SAF 与本地文件
复制 MUST 在读取循环中响应协程取消；正常取消 MUST NOT 被记录为安装失败。

#### Scenario: 中转复制期间取消

- **WHEN** 离线归档尚未复制完成时调用协程被取消
- **THEN** 复制在下一次读取前停止，中转残件被删除，不产生安装失败结果或 error 日志

#### Scenario: 使用结束后中转包已删除

- **WHEN** 中转归档复制成功且安装流程结束（无论安装成败）
- **THEN** 中转位置 MUST NOT 留下任何文件（用例 `PreservedArchiveTest`）

#### Scenario: 复制失败不留残件

- **WHEN** 复制中转归档失败
- **THEN** 中转位置 MUST NOT 留下半截内容（用例 `PreservedArchiveTest`）

### Requirement: 引导归档的来源路径必须限定在应用私有目录内

引导归档可由外部 Intent 指定来源路径（仅 debug 构建响应，供仪器化测试预置归档）。
该路径 MUST 落在应用私有目录（`filesDir` 与 `cacheDir`）内：归档内容会被写进
`files/usr` 并以 shell 身份执行，放开任意路径等于让任何应用借本应用安装自己准备的
二进制。判据 MUST 取规范路径的包含性（`..` 段与站外符号链接都归一到真实目标），
MUST NOT 用字符串前缀；检查失败 MUST 拒绝，MUST NOT 落回宽松路径。

#### Scenario: 私有目录内的归档可安装

- **WHEN** 外部 Intent 指定的归档路径落在应用私有目录内
- **THEN** MUST 照常安装

#### Scenario: 私有目录之外的归档被拒绝

- **WHEN** 指定的归档路径落在应用私有目录之外（含 `..` 逃逸与同前缀兄弟目录）
- **THEN** MUST 拒绝该安装请求，MUST NOT 读取或解压该归档

#### Scenario: 拒绝时不回显路径

- **WHEN** 安装请求因路径越界被拒
- **THEN** 日志 MUST NOT 出现该路径本身

### Requirement: Termux 官方预设跟随最新发布

Termux 官方在线预设 MUST 使用官方 `releases/latest` 发布渠道中与当前架构匹配的引导资产，MUST NOT 在产品代码中固定发布标签。预设与 debug 官方安装入口 MUST 使用同一个地址来源；地址 MUST 使用 HTTPS，且不得引入归档完整性校验。

#### Scenario: 选择 Termux 官方预设

- **WHEN** 用户在受支持的架构上选择 Termux 官方预设
- **THEN** 安装地址指向官方 `releases/latest` 渠道下的对应架构资产，而非某个写死的发布标签

#### Scenario: debug 官方入口与预设一致

- **WHEN** debug 构建通过官方地址入口请求安装
- **THEN** 地址校验与设置页使用同一个预设地址，发布更新不会使两处判断分叉

### Requirement: Termux Pacman 预设跟随最新发布

Termux Pacman 在线预设 MUST 使用 `termux-pacman/termux-packages` 的 `releases/latest` 发布渠道中与当前架构匹配的引导资产（`bootstrap-<arch>.zip`），MUST NOT 固定发布标签，地址 MUST 使用 HTTPS。

#### Scenario: 选择 Termux Pacman 预设

- **WHEN** 用户在受支持的架构上选择 Termux Pacman 预设
- **THEN** 安装地址指向该渠道 `releases/latest` 下的对应架构资产，而非某个写死的发布标签
