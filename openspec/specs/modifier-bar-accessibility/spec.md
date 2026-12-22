# modifier-bar-accessibility Specification

## Purpose

修饰键栏按键用自定义 `pointerInput` 处理点按、长按、滑出与手势取消，不产生 Compose
的点击语义：TalkBack 聚焦不到按键，双击也无法激活。本能力规定按键必须暴露按钮
角色与点击语义动作。

## Requirements

### Requirement: 按键暴露按钮角色与点击语义动作

每个修饰键栏按键 MUST 在语义树中声明 `Role.Button` 与点击动作，点击动作 MUST
调用与触摸点按相同的主回调；按键的切换状态与内容描述 MUST 保持在同一个语义节点。
MUST NOT 只依赖原始触摸事件：无触摸的事件源（TalkBack、无障碍开关）必须能激活按键。

#### Scenario: 无障碍点击激活按键

- **WHEN** 无障碍服务对按键节点执行点击语义动作
- **THEN** 按键的主回调触发一次，与触摸点按效果一致

#### Scenario: 切换类按键仍暴露置起状态

- **WHEN** `CTRL` 键处于 armed 或 locked 状态
- **THEN** 按键语义节点为按钮且 `selected` 为真
