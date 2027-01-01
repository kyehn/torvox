package terminal.emulator.runtime

import android.content.Context
import kotlinx.coroutines.CancellationException
import terminal.emulator.service.TerminalForegroundService

/**
 * 前台服务（常驻通知）的运行标志与调用策略。
 *
 * 运行期只管「有多少会话」，服务怎么起、标志何时算陈旧、失败后怎么办，全在本模块内：
 * 标志与实际服务状态一旦漂移，存活会话就失去常驻通知（后台随时可能被杀），
 * 而症状只在切到后台后出现，极难归因。
 *
 * 调用点 MUST 持有会话总闸：标志与会话表在同一把锁下才自洽。
 */
internal class ForegroundServiceController(
    private val context: Context,
    private val startService: (Context) -> Unit = TerminalForegroundService::start,
    private val stopService: (Context) -> Boolean = TerminalForegroundService::stop,
    private val sendSessionCount: (Context, Int) -> Boolean = TerminalForegroundService::updateSessionCount,
) {
    private companion object {
        const val TAG = "ForegroundService"
    }

    /** 服务是否已由本模块拉起；只在本模块内读写。 */
    @Volatile private var running = false

    /**
     * 会话建立后拉起前台服务并同步会话数。
     *
     * 失败只记日志：服务启动失败（API 31+ 的后台启动限制、ROM 的 SecurityException）
     * 绝不能回滚已创建的会话。取消则按项目约定重抛。
     */
    fun startForSession(sessionId: Long, sessionCount: Int) {
        try {
            if (!running) {
                startService(context)
                running = true
                LogUtil.debug(TAG, "foreground service started")
            }
            updateSessionCount(sessionCount)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (exception: RuntimeException) {
            LogUtil.error(TAG, "Failed to start foreground service for session $sessionId", exception)
        }
    }

    /**
     * 更新前台服务的会话数，并保持 [running] 标志同步：计数降到 0 时服务自行停止，
     * 故此处必须清除标志，否则后续 [startForSession] 会跳过重启服务
     * ——无前台通知，后台会话可能被杀。
     */
    fun updateSessionCount(sessionCount: Int) {
        if (sessionCount <= 0) {
            running = false
        }
        try {
            if (!sendSessionCount(context, sessionCount)) {
                running = false
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (exception: RuntimeException) {
            // 启动没成功就不能让标志停在真，否则后续 startForSession 跳过重启，
            // 存活会话没有常驻通知。
            running = false
            LogUtil.error(TAG, "updateSessionCount failed", exception)
        }
    }

    /**
     * Activity 拆除路径（onDestroy）：无会话时停服务，有会话时刷新通知计数。
     *
     * 停止不以 [running] 标志为闸门：服务可能被系统回收而标志仍停在真
     * （START_STICKY 尚未重启），以标志控制停止会让存活会话的服务再也停不掉。
     * 对未运行的服务调 stopService 是无害空操作（返回 false）。
     */
    fun stopWhenNoSessions(sessionCount: Int) {
        if (sessionCount > 0) {
            updateSessionCount(sessionCount)
            return
        }
        val wasRunning = running
        try {
            if (!stopService(context) && wasRunning) {
                LogUtil.debug(TAG, "foreground service was already stopped")
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (exception: RuntimeException) {
            // stopService 的 binder 失败（罕见）不得让标志残留为真：陈旧标志会使
            // 下次 startForSession 跳过启动，存活会话因此没有常驻通知。
            // 无论如何都重置标志——服务要么已停止，要么即将被系统杀死。
            LogUtil.error(TAG, "Failed to stop foreground service", exception)
        }
        running = false
    }
}
