# bootstrap-integrity Specification

## Purpose

引导归档（bootstrap zip）不设置 SHA-256 或其他完整性校验机制。本能力明确禁止把
下载链路、归档内容或随包文件包装成完整性信任根，也禁止在代码、配置或持久化数据中
保存校验值。

本能力取代归档变更 `2026-10-30-bootstrap-archive-checksum`：那份 delta 曾要求
「落盘途中流式计算 SHA-256 并与内置常量比对」。该口径已于 2026-11-02 回退：主规约
被改写为「不计算、不比对、不保存」，下载链路的摘要计算、`TermuxBootstrap.sha256` 常量
与 `HexBytes` 辅助随之移除。归档目录只留存历史提案，不代表现行行为；现行口径以本文件
为准。

## Requirements

### Requirement: 引导归档不做完整性校验

下载与安装流程 MUST NOT 计算或比对 SHA-256、校验和、摘要、签名或其他同类完整性值，
MUST NOT 读取随归档单独发布的校验文件。归档 MUST 按来源与安装流程直接进入
解压和换入阶段。

#### Scenario: 下载归档不计算摘要

- **WHEN** 下载器取得引导归档的完整字节流
- **THEN** 字节流直接写入暂存文件，不计算 SHA-256、校验和或同类摘要

#### Scenario: 安装归档不读取校验文件

- **WHEN** 暂存引导归档进入安装流程
- **THEN** 安装器不查找、不读取也不比对任何单独发布的校验文件

### Requirement: 不保存校验值

代码、默认配置、资源、设置与持久化文件 MUST NOT 保存引导归档的校验值或其派生数据，
MUST NOT 维护需要随归档版本同步更新的哈希常量。

#### Scenario: 仓库中不存在引导哈希

- **WHEN** 审阅下载器、安装器与配置常量
- **THEN** 不存在引导归档哈希、摘要或签名列表，也不存在保存这类值的文件或设置项

#### Scenario: 安装状态不携带校验信息

- **WHEN** 应用完成或失败一次 bootstrap 安装
- **THEN** 应用数据中不写入引导归档校验值或可据此推导校验值的状态

### Requirement: 不把传输安全表述为内容完整性

文档与代码注释 MUST NOT 把 HTTPS、URL 来源或体积限制描述为归档内容完整性保证。
这些措施至多约束传输链路或资源消耗，不能证明归档内容可信。

#### Scenario: HTTPS 不被称为完整性门控

- **WHEN** 审阅下载器注释或用户可见说明
- **THEN** 不出现以 HTTPS、预设 URL 或体积区间充当内容完整性依据的表述

### Requirement: 下载有总时限且取消可达底层调用

下载 MUST 设总时限：慢速滴漏的服务器每次读都在读超时之内，单靠读超时永远结束不了
下载。超限 MUST 中止复制、删除暂存文件并返回失败。协程取消 MUST 传入底层 HTTP 调用
（`Call.cancel`），使阻塞中的读尽快返回，MUST NOT 等满读超时；取消本身 MUST NOT 被记
成下载错误。

#### Scenario: 滴漏服务器被总时限中止

- **WHEN** 服务器在总时限内持续滴漏字节、每次读都不触发读超时
- **THEN** 下载在总时限处失败，暂存文件被删除

#### Scenario: 取消打断阻塞读

- **WHEN** 用户中止安装而下载正阻塞在读上
- **THEN** 底层调用被取消，下载协程在短时间内结束，MUST NOT 等满读超时

### Requirement: 元数据清单读取受累计字节上限约束

归档内 `SYMLINKS.txt` 与 `EXECUTABLES.txt` 的读取 MUST 受统一的累计字节上限
（`MAX_METADATA_BYTES`）约束，MUST NOT 按条目各自重置预算：重复的元数据条目
各自受单次上限约束时，累计可达任意大小并在恶意归档上让进程 OOM。恰好达到上限
MUST 允许，超限 MUST 拒绝并报错。

#### Scenario: 重复清单条目累计超限

- **WHEN** 恶意归档包含两个 `SYMLINKS.txt` 条目，合计超过 `MAX_METADATA_BYTES`
- **THEN** 安装 MUST 拒绝并报错，不得把两份清单都读入内存

#### Scenario: 恰好等于上限的清单

- **WHEN** `EXECUTABLES.txt` 恰好为 `MAX_METADATA_BYTES` 字节
- **THEN** 安装 MUST 接受该清单，不因差一判定误拒
