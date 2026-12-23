package terminal.emulator.settings

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import terminal.emulator.runtime.LogUtil
import terminal.emulator.util.TerminalDispatchers
import javax.inject.Inject
import javax.inject.Singleton

private const val TAG = "SettingsWriteQueue"

/**
 * 设置变更的串行队列：一次变更（落盘 + 下发）按用户的操作顺序执行。
 *
 * 互斥锁只保证「不并发」，不保证「按提交顺序」：锁按协程实际到达锁的顺序授予，
 * 而每次变更各自启一个 IO 协程时，到达顺序不由调用顺序决定。于是两次快速变更可能
 * 反序落盘——用户先选 A 再选 B，存下的却是 A。
 *
 * 本队列在**调用点**同步入队（不启协程），由单个消费者按 FIFO 取出执行，故执行
 * 顺序恒等于提交顺序，也恒等于用户的操作顺序。
 *
 * 由单例持有，作用域与应用同寿：ViewModel 被销毁时待写的设置变更仍能落盘。
 *
 * 可恢复异常逐任务隔离：一次写入失败（磁盘满、条目在点击与激活之间被删除）只记错误
 * 日志并跳过，队列继续消费。不隔离时异常会终止消费者并关闭队列，此后所有设置变更
 * 都静默不落盘；在 Android 上未捕获异常还会直接杀掉进程。
 */
@Singleton
class SettingsWriteQueue
@Inject
constructor() {
    private val scope = CoroutineScope(SupervisorJob() + TerminalDispatchers.inputOutput)

    private val queue = Channel<suspend () -> Unit>(Channel.UNLIMITED)

    init {
        scope.launch(TerminalDispatchers.inputOutput) {
            try {
                for (change in queue) {
                    try {
                        change()
                    } catch (error: CancellationException) {
                        // 任务自身的取消（如内层超时）不得带走队列：那样后续设置全都静默
                        // 不落盘。只有消费者真的被取消时才退出。
                        currentCoroutineContext().ensureActive()
                        LogUtil.warn(TAG, "设置变更被取消，已跳过", error)
                    } catch (error: Throwable) {
                        // Error（断言失败、OOM 等）同样逐任务隔离：消费者一死，队列关闭，
                        // 此后所有设置变更都静默不落盘。
                        LogUtil.error(TAG, "设置变更执行失败，已跳过", error)
                    }
                }
            } finally {
                queue.close()
            }
        }
    }

    /**
     * 提交一次设置变更。
     *
     * 入队在调用点同步完成：提交顺序就是用户操作顺序，消费者的调度顺序不影响它。
     */
    fun submit(change: suspend () -> Unit) {
        if (queue.trySend(change).isFailure) {
            LogUtil.error(TAG, "设置写入队列已关闭，本次变更未落盘")
        }
    }
}
