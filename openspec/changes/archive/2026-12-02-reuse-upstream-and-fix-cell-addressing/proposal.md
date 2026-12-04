# Proposal

## Why

当前有三处已核实的小缺口：含星面码点的行文本会让长按空白判定按 UTF-16 码元错位；焦点上报仍硬编码上游已提供的转义序列且启用路径缺少确定性回归；两条视口查询用例复制同一段滚动夹具，使生产口径的重复命中增加。需要以最小改动恢复坐标正确性、上游单一来源与测试夹具单一来源。

## What Changes

- 长按空白判定改为按 Unicode 码点寻址，星面码点前后的文字、宽字符尾格与行尾保持各自网格语义。
- DECSET 1004 焦点序列改由 `libghostty-vt::focus::Event::encode` 产出，并用排空确认后的真实终端状态覆盖获焦与失焦输出。
- 两条视口查询用例共用一份滚动历史夹具，不改变各自的查询对象与断言。
- 同步 `libghostty-vt` API 留档、覆盖缺口登记和重复率实测；不新增第三方依赖。

## Capabilities

### New Capabilities

无。

### Modified Capabilities

- `text-selection`：明确行文本的网格列 MUST 按 Unicode 码点而非 UTF-16 码元寻址。
- `key-input-encoding`：明确焦点序列 MUST 复用上游焦点编码器，并补齐 1004 启用后的可观察输出契约。

## Impact

影响 `SurfaceInput` 的空白目标分类、`Session::focus_event_bytes` 及其 JNI 调用、相关 Rust/Kotlin 测试与 OpenSpec 留档。对外 PTY 字节、菜单类型和 JNI 方法签名不变；不增加依赖，不触及受保护的构建与门禁文件。
