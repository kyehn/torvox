package terminal.emulator.runtime

import android.os.Handler
import android.os.Looper
import android.view.Choreographer
import java.nio.ByteBuffer
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException

/**
 * 把 PTY 写入按帧合并为一块，使输入法输入避开逐字节的原生调用路径。
 *
 * 原生 [flushSink] 写入**可能阻塞**：PTY 主 fd 虽是 O_NONBLOCK，但原生
 * `write_all` 在 WouldBlock 上 poll 到子进程消费（上限见 native 的
 * `WRITE_DRAIN_TIMEOUT`，5s），绝不丢弃字节——丢弃会让粘贴被静默截断成半条命令。
 * 下方单守护执行器正是为把这段等待挡在输入法主线程与 Choreographer 帧回调之外
 * （ANR 会被当作进程杀死）。
 * 直接调用方（经 viewModel.writeToPty 的 TerminalSurface 按键/软键盘路径）
 * 在其自身线程上承受同一等待。
 * 所有 sink 调用都跑在单个守护发送线程上：调用方永不阻塞，
 * 且单线程执行器在并发写入之间保持排空顺序。代价是该线程被所有会话共享，
 * 一个不读 stdin 的子进程会把其余会话的输入一并堵住。
 *
 * 每次 [write] 都在调用点捕获目标会话（[inputSessionId]），随字节一起送往下沉：
 * 刷写发生在别处（帧回调或 PtyWriter 线程），到那时再解析活动会话会把
 * 粘贴尾部写进用户刚切换到的新会话。会话变化时先按旧会话排空，保证顺序。
 */
class InputBatchBuffer(
    private val flushSink: (Long, ByteArray) -> Unit,
    private val inputSessionId: () -> Long,
    private val capacity: Int = BATCH_CAPACITY,
    private val useChoreographer: Boolean = true,
) {
    private val lock = Any()
    private var buffer: ByteBuffer = ByteBuffer.allocateDirect(capacity)
    private var frameCallback: Choreographer.FrameCallback? = null
    private var scheduled = false
    private var closed = false
    private var bufferedSessionId = 0L
    private val fallbackHandler = Handler(Looper.getMainLooper())
    private val fallbackFlush = Runnable { flush() }

    /**
     * 把帧回调投递到主 Looper。
     *
     * `Choreographer` 依附**调用线程**的 Looper，而批缓冲的写入方不只有输入法主线程：
     * 粘贴分块经 `pasteSink` 从 IO 调度器进来，那里 `Choreographer.getInstance()` 会抛
     * `IllegalStateException`（"The current thread must have a looper!"），把整条粘贴
     * 协程炸掉——用户看到的是「粘贴导致闪退」。经主 Handler 中转一次，帧调度与
     * 写入线程无关；主 Handler 本身可在任意线程 `post`。
     */
    private val postFrameOnMain =
        Runnable {
            val callback =
                frameCallback ?: Choreographer.FrameCallback { _ -> flush() }.also { frameCallback = it }
            Choreographer.getInstance().postFrameCallback(callback)
        }
    private val sender: ExecutorService =
        Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "PtyWriter").apply { isDaemon = true }
        }

    fun write(data: ByteArray, sessionId: Long = inputSessionId()) {
        // 关闭判定与入队必须在同一个临界区内：[close] 在同一临界区内排空并置
        // [closed]，故进入此处的写要么在关闭前（随本次排空送出），要么在关闭后
        // （当场记警告）。拆开判定与入队时，关闭前一刻落进来的字节会留在缓冲里，
        // 而回调与帧调度都已被摘除——输入静默丢失。
        synchronized(lock) {
            if (closed) {
                // 关闭后的写入必须出声：无痕丢弃会表现为「输入法能打字、字却到不了
                // shell」，视图重建与粘贴协程竞态时最常撞见。
                LogUtil.warn("InputBatchBuffer", "PTY write rejected: batch buffer closed (${data.size} 字节)")
                return
            }
            // 组合提交直发：单次 IME 组合提交量级（UTF-8 多码点短语，含 3 字节/码点
            // 汉字与 4 字节 emoji）的 write 跳过帧同步，延迟与退格直连路径对齐；
            // 中文一次 commitText 常含多个码点，编码后超单码点上限即被帧调度钳制，
            // 帧等待按次累加即体感退格慢。仅超过组合提交量级的（粘贴、大批量、
            // 编程性写入）仍走批缓冲合并写。保序：先排空驻留字节再直发，避免后写先到。
            if (data.size <= COMPOSITION_COMMIT_MAX_BYTES) {
                val (pendingId, pending) = drainLocked()
                sendLocked(pendingId, pending)
                sendLocked(sessionId, data)
                return
            }
            if (data.size > capacity) {
                // 先 flush 已缓冲的输入，使先前排队的字节写在大块之前
                // ——否则顺序会颠倒（大块粘贴越过更早的击键）。
                val (pendingId, pending) = drainLocked()
                sendLocked(pendingId, pending)
                sendLocked(sessionId, data)
            } else {
                if (buffer.position() != 0 && bufferedSessionId != sessionId) {
                    // 目标会话已变：旧会话的字节必须先走，绝不并入新会话。
                    val (staleId, stale) = drainLocked()
                    sendLocked(staleId, stale)
                }
                if (buffer.remaining() < data.size) {
                    val (fullId, full) = drainLocked()
                    sendLocked(fullId, full)
                }
                bufferedSessionId = sessionId
                buffer.put(data)
                if (!scheduled) {
                    scheduleFrame()
                }
            }
        }
    }

    fun flush() {
        fallbackHandler.removeCallbacks(fallbackFlush)
        synchronized(lock) {
            val (pendingId, pending) = drainLocked()
            sendLocked(pendingId, pending)
        }
    }

    /** 排空缓冲区，连同驻留字节的目标会话。必须在持有 [lock] 时调用。 */
    private fun drainLocked(): Pair<Long, ByteArray> {
        buffer.flip()
        val bytes = ByteArray(buffer.remaining())
        buffer.get(bytes)
        buffer.clear()
        scheduled = false
        return bufferedSessionId to bytes
    }

    /**
     * 把 [bytes] 交给单个发送线程处理（绝不阻塞调用方：执行器队列无界，
     * 入队永不阻塞，故可在持有 [lock] 时调用）。
     *
     * 必须在持有 [lock] 时调用：排空与入队原子，并发写入者不再可能
     * 按 X、Y 排空却按 Y、X 入队。
     */
    private fun sendLocked(sessionId: Long, bytes: ByteArray) {
        if (bytes.isEmpty()) return
        try {
            sender.execute {
                try {
                    flushSink(sessionId, bytes)
                } catch (exception: RuntimeException) {
                    LogUtil.error("InputBatchBuffer", "PTY write failed", exception)
                }
            }
        } catch (exception: RejectedExecutionException) {
            // 发送线程已停机。正常路径的关闭后写入在 [write] 入口就被挡下，
            // 此处只兜关闭与刷新的极端竞态；仍必须记日志：静默丢弃会让输入
            // 与粘贴在没有任何症状的情况下彻底失效。
            LogUtil.warn("InputBatchBuffer", "PTY write rejected: sender stopped (${bytes.size} 字节)", exception)
        }
    }

    /**
     * 停止发送线程。应在宿主视图的 detach 路径调用，
     * 否则重建的视图会泄漏一个「PtyWriter」线程（每个 TerminalSurface 实例一个）。
     */
    fun close() {
        // 置 closed、摘回调、排空与送出必须在同一个临界区内：拆成两段时，写线程可在
        // 两段之间把字节放进缓冲并排上回调，随后第二段摘掉回调、把 scheduled 复位，
        // 这些字节就再无路径排空——输入静默丢失。合并后，[write] 对 [closed] 的判定
        // 也受同一把锁保护：写要么在临界区前（随本次排空送出），要么在临界区后
        // （当场记警告），不存在既不发送也不出声的落点。
        synchronized(lock) {
            fallbackHandler.removeCallbacks(fallbackFlush)
            fallbackHandler.removeCallbacks(postFrameOnMain)
            if (useChoreographer) {
                frameCallback?.let { Choreographer.getInstance().removeFrameCallback(it) }
            }
            val (pendingId, pending) = drainLocked()
            closed = true
            // 走与常规写入同一条出口：执行器会把未捕获异常吞掉（FutureTask 静默收场），
            // 写入失败必须出声——detach 前的最后一击键丢失没有任何症状才是最难查的故障。
            sendLocked(pendingId, pending)
        }
        sender.shutdown()
    }

    private fun scheduleFrame() {
        if (!useChoreographer) return
        // Choreographer 在应用不渲染任何内容时会静默丢弃帧回调
        // （空闲降频完全停止出帧），于是已缓冲的击键永远等不到，
        // 输入法提交在打字中途丢失。Handler 回退保证零帧时也能排空。
        scheduled = true
        fallbackHandler.removeCallbacks(fallbackFlush)
        fallbackHandler.postDelayed(fallbackFlush, FALLBACK_FLUSH_TIMEOUT_MS)
        // 摘掉上一轮尚未执行的投递，避免同一回调在主队列里排两份。
        fallbackHandler.removeCallbacks(postFrameOnMain)
        fallbackHandler.post(postFrameOnMain)
    }

    companion object {
        private const val BATCH_CAPACITY = 8192
        private const val FALLBACK_FLUSH_TIMEOUT_MS = 50L

        /** 组合提交直发上限：UTF-8 汉字 3 字节/码点，64B 覆盖整句级 commitText
         *  （约 21 汉字）；粘贴/大批量/编程性写入通常数百字节以上，仍走批缓冲。 */
        private const val COMPOSITION_COMMIT_MAX_BYTES = 64

        /** 供测试用的工厂——避免依赖 Choreographer。 */
        fun forTest(
            flushSink: (Long, ByteArray) -> Unit,
            capacity: Int = BATCH_CAPACITY,
            inputSessionId: () -> Long = { 1L },
        ): InputBatchBuffer = InputBatchBuffer(flushSink, inputSessionId, capacity, useChoreographer = false)
    }
}
