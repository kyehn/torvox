# input-media Specification

## Purpose

拖入终端的文件与剪贴板图片转换为输入路径：外部 URI 先落到应用缓存目录，再按 shell 参数形式写入终端。

## Requirements

### Requirement: 终端页面受理文件与图片拖放

终端页面 MUST 受理 URI 列表与图片载荷的拖放：纯文本拖放 MUST NOT 进入终端。
被受理的拖放在落下时 MUST 把载荷中的 URI 项逐个转成输入路径写入终端。

路径解析与写入 MUST 在 IO 线程完成，MUST NOT 阻塞拖放手势。

跨应用拖放的 URI 读授权只在该手势期间有效：落下时 MUST 向系统请求
（`Activity.requestDragAndDropPermissions`）并在复制结束后（含失败）释放，
否则异步复制开始时授权可能已被撤销。

实现：`TerminalSurface.onDragEvent` 只受理 `text/uri-list` 与 `image/*`，落下时经
`TerminalViewModel.pasteDroppedUris` 进入 `SelectionManager`。

#### Scenario: URI 列表拖放被受理

- **WHEN** 用户把文件从文件管理器拖入终端
- **THEN** 终端页面受理该拖放并把文件路径写入终端

#### Scenario: 纯文本拖放被忽略

- **WHEN** 用户拖入一段纯文本
- **THEN** 终端页面不受理该拖放，文本 MUST NOT 被写入终端

#### Scenario: 未绑定会话时不写入

- **WHEN** 终端页面尚未绑定会话时发生拖放
- **THEN** 该拖放被记日志并忽略，MUST NOT 崩溃

### Requirement: 外部 URI 先落缓存再转路径

`content://` URI 的读权限只在复制期间有效，MUST 先复制到 `context.cacheDir` 的私有子目录，
再把缓存路径写入终端；`file://` URI MUST 直接使用其路径。

缓存文件名 MUST 由来源 URI 决定：同一 URI 重复拖入 MUST 覆盖同一文件，MUST NOT 每次新增一份。
复制或读取失败 MUST 记日志并跳过该项，MUST NOT 影响其余项。

缓存目录 MUST 有保留上限（超限删除最旧文件）。剪贴板图片每次粘贴 MUST 写新文件，MUST NOT 覆盖上一次粘贴的路径；一次性分享文件同理 MUST 每次新建并受限保留。

#### Scenario: 内容 URI 被复制到缓存目录

- **WHEN** 用户拖入一个由内容提供者给出的文件
- **THEN** 文件被复制到应用缓存目录，写入终端的是该缓存文件的路径

#### Scenario: 同一 URI 重复拖入不新增缓存文件

- **WHEN** 同一个内容 URI 被拖入两次
- **THEN** 两次得到同一个缓存文件路径，缓存目录中不出现第二份副本

#### Scenario: 读取失败只跳过该项

- **WHEN** 载荷中有一项读取失败
- **THEN** 该项被记日志并跳过，其余项照常写入终端

### Requirement: 缓存文件必须以临时文件原子发布

写入缓存目录的固定文件名条目 MUST 先写入同一目录内的临时文件，内容写完后用
`Files.move(..., REPLACE_EXISTING, ATOMIC_MOVE)` 原子发布到最终路径；MUST NOT 先删除
旧缓存再写入，否则发布失败会留下半截文件或丢失旧缓存。临时文件 MUST 在成功发布后的
清理分支以及复制、写入、原子发布任一步失败时删除；清理失败 MUST 记 WARN，MUST NOT
静默忽略。

#### Scenario: 重复拖入同一 URI 时发布新内容

- **WHEN** 同一内容 URI 第二次拖入并成功复制
- **THEN** 最终缓存路径保持唯一且内容完整替换为新副本，目录内不残留临时文件

#### Scenario: 复制或原子发布失败

- **WHEN** 内容提供者读取中途失败或原子发布失败
- **THEN** 临时文件 MUST 被清理，旧缓存（若存在）保持不变，失败 MUST 经异常与日志
  向上报告，MUST NOT 返回半截缓存路径

### Requirement: 剪贴板图片转输入路径

剪贴板持有图片时，粘贴动作 MUST 把图片复制到 `context.cacheDir` 的图片子目录，
并把该路径按 shell 参数形式写入终端；剪贴板持有文本时 MUST 粘贴文本本身。

写入终端的路径 MUST 用 shell 单引号包裹，使空格与 shell 元字符只作为字面路径传入。

#### Scenario: 剪贴板图片被转成路径

- **WHEN** 剪贴板只有图片且用户执行粘贴
- **THEN** 图片被复制到缓存目录，终端收到该路径

#### Scenario: 剪贴板文本优先

- **WHEN** 剪贴板持有文本且用户执行粘贴
- **THEN** 终端收到文本本身，MUST NOT 转成文件路径

#### Scenario: 空剪贴板不写入

- **WHEN** 剪贴板为空且用户执行粘贴
- **THEN** 该动作被记日志并跳过，MUST NOT 写入任何内容
