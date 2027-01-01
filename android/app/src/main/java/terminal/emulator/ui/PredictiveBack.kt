package terminal.emulator.ui

import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.runtime.Composable

/**
 * 预测性返回：手势完成才执行 [action]，中途取消不执行。
 *
 * 只消费进度流而不做跟手动画（抽屉 / 选区 / 搜索 / 设置页的关闭都是瞬时状态
 * 切换，跟手位移需要各自的动画载体，不在此子集内）；按键返回时进度流立即
 * 完成，行为与旧 BackHandler 一致。手势取消时进度流抛 CancellationException，
 * [action] 不会被执行，异常按结构化取消继续上抛，不得捕获。
 */
@Composable
internal fun PredictiveBackAction(enabled: Boolean, action: () -> Unit) {
    PredictiveBackHandler(enabled = enabled) { progress ->
        progress.collect { }
        action()
    }
}
