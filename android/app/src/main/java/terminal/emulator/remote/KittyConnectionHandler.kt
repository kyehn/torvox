package terminal.emulator.remote

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import terminal.emulator.runtime.LogUtil
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.SocketTimeoutException
import java.util.concurrent.atomic.AtomicInteger
import kotlin.coroutines.coroutineContext

/**
 * 单条远程控制连接的请求循环：切帧（半包/粘包）、解析、分发、回写。
 *
 * 与 Android socket 解耦：输入输出是普通流，测试可用精确的字节分段复现半包。
 * 帧超限即回一条错误并关闭连接；单条请求的解析或分发失败只回错误响应，连接继续。
 *
 * 同步请求按到达顺序逐条处理；带 `async` 的请求在独立协程里执行、完成后回写，
 * 因此 `launch --wait-for-child-to-exit` 等待子进程时，同连接的后续请求不被阻塞
 * （与 kitty 的异步响应语义一致）。多个协程的回写经同一把锁串行化。
 */
internal class KittyConnectionHandler(private val dispatcher: KittyCommandDispatcher) {
    suspend fun serve(input: InputStream, output: OutputStream) {
        // 异步请求挂在独立的 SupervisorJob 下，不进入本连接的 coroutineScope：
        // 否则客户端断开（读循环结束）时 coroutineScope 会等待仍在运行的长任务
        // （如 launch --wait-for-child-to-exit），socket 与连接槽永不释放。
        val asyncJob = SupervisorJob()
        val asyncScope = CoroutineScope(coroutineContext + asyncJob)
        val asyncInFlight = AtomicInteger(0)
        try {
            coroutineScope {
                val writeLock = Mutex()
                val decoder = KittyProtocol.Decoder()
                val buffer = ByteArray(READ_BUFFER_SIZE)
                while (true) {
                    val read =
                        try {
                            input.read(buffer)
                        } catch (timeout: SocketTimeoutException) {
                            // 空闲读超时只是「本段时间没有新请求」：有异步请求在途时
                            // 必须继续等它的应答（launch --wait-for-child-to-exit 可跑
                            // 数分钟），没有在途工作时才把连接收回，释放连接槽。
                            if (asyncInFlight.get() > 0) continue
                            LogUtil.debug(TAG, "closing idle connection: ${timeout.message}")
                            return@coroutineScope
                        } catch (error: IOException) {
                            LogUtil.warn(TAG, "request read failed: ${error.javaClass.simpleName}")
                            return@coroutineScope
                        }
                    if (read < 0) return@coroutineScope
                    for (frame in decoder.accept(buffer.copyOf(read))) {
                        handleFrame(frame, output, writeLock, asyncScope, asyncInFlight)
                    }
                    if (decoder.overflow) {
                        writeLock.withLock { writeResponse(output, kittyErrorResponse("请求超过大小上限")) }
                        return@coroutineScope
                    }
                }
            }
        } finally {
            asyncJob.cancel()
        }
    }

    private suspend fun handleFrame(
        frame: ByteArray,
        output: OutputStream,
        writeLock: Mutex,
        scope: CoroutineScope,
        asyncInFlight: AtomicInteger,
    ) {
        val request =
            try {
                parseKittyRequest(frame)
            } catch (error: KittyRemoteException) {
                writeLock.withLock {
                    writeResponse(
                        output,
                        withAsyncId(kittyErrorResponse(error.message ?: "无效请求"), error.asyncId),
                    )
                }
                return
            }
        val rejection = rejectionReason(request)
        if (rejection != null) {
            if (!request.noResponse) {
                // 带 async 的请求被拒绝时也必须回 async id：客户端靠它配对并等待应答。
                writeLock.withLock {
                    writeResponse(output, withAsyncId(kittyErrorResponse(rejection), request.asyncId))
                }
            }
            return
        }
        if (request.asyncId != null) {
            // 异步请求立即让出连接：等待子进程退出等长操作在独立协程里完成后再回写。
            // 在途数量与 kitty 上游一致封顶，避免单连接串行洪泛 async 请求耗尽内存。
            if (asyncInFlight.incrementAndGet() > MAX_ASYNC_IN_FLIGHT) {
                asyncInFlight.decrementAndGet()
                if (!request.noResponse) {
                    writeLock.withLock {
                        writeResponse(
                            output,
                            withAsyncId(
                                kittyErrorResponse("同时在途的异步请求超过上限 $MAX_ASYNC_IN_FLIGHT"),
                                request.asyncId,
                            ),
                        )
                    }
                }
                return
            }
            scope.launch {
                try {
                    val response = withAsyncId(dispatch(request), request.asyncId)
                    if (!request.noResponse) writeLock.withLock { writeResponse(output, response) }
                } finally {
                    asyncInFlight.decrementAndGet()
                }
            }
            return
        }
        val response = dispatch(request)
        if (!request.noResponse) writeLock.withLock { writeResponse(output, response) }
    }

    /** 协议层拒绝：版本高于本实现、或要求流式响应。 */
    private fun rejectionReason(request: KittyRequest): String? {
        val version = request.version
        if (version != null) {
            val major = version.getOrNull(0) ?: 0
            val minor = version.getOrNull(1) ?: 0
            if (major > SUPPORTED_PROTOCOL_MAJOR ||
                (major == SUPPORTED_PROTOCOL_MAJOR && minor > SUPPORTED_PROTOCOL_MINOR)
            ) {
                return "kitty 客户端版本 $version 高于本实现对齐的 " +
                    "$SUPPORTED_PROTOCOL_MAJOR.$SUPPORTED_PROTOCOL_MINOR"
            }
        }
        if (request.streams) return "不支持流式请求: ${request.cmd}"
        return null
    }

    private suspend fun dispatch(request: KittyRequest): JsonObject = try {
        dispatcher.dispatch(request)
    } catch (error: CancellationException) {
        // 停止监听时取消连接任务必须向上传播，不能伪装成这条请求的业务错误。
        throw error
    } catch (error: Exception) {
        // 宿主异常不得杀死连接或后台协程：转成一条错误响应，下一帧照常处理。
        LogUtil.error(TAG, "dispatch ${request.cmd} failed", error)
        kittyErrorResponse("${request.cmd} 失败: ${error.javaClass.simpleName}")
    }

    private fun withAsyncId(response: JsonObject, asyncId: String?): JsonObject = if (asyncId == null) {
        response
    } else {
        JsonObject(response + ("async" to JsonPrimitive(asyncId)))
    }

    private fun writeResponse(output: OutputStream, response: JsonObject) {
        val frame = KittyProtocol.encodeFrame(cappedResponse(response).toString())
        try {
            output.write(frame)
            output.flush()
        } catch (error: IOException) {
            LogUtil.warn(TAG, "response write failed: ${error.javaClass.simpleName}")
        }
    }

    private companion object {
        const val TAG = "KittyRemote"
        const val READ_BUFFER_SIZE = 8192

        /** 单连接同时在途异步请求上限，与 kitty 上游一致。 */
        const val MAX_ASYNC_IN_FLIGHT = 32

        /**
         * 本实现对齐的 kitty 版本。上游用客户端上报的 `version` 与 `kitty/constants.py`
         * 的应用版本 `version` 比较 major.minor，客户端更新则拒绝；这里登记为已逐项对照
         * 上游验证的版本，官方 `kitten` 0.51.1 上报 `[0, 51, 1]` 必须被接受。
         */
        const val SUPPORTED_PROTOCOL_MAJOR = 0
        const val SUPPORTED_PROTOCOL_MINOR = 51
    }
}

/**
 * 响应体超过协议上限时换成错误响应。
 *
 * 上限在写出处统一执行，对所有命令生效：`ls` 的会话元数据、标题与 `cmdline`
 * 同样可能很长，只有 `get-text` 自查会漏掉它们。
 */
internal fun cappedResponse(response: JsonObject): JsonObject {
    if (response.toString().toByteArray(Charsets.UTF_8).size <= KittyProtocol.MAX_FRAME_BYTES) return response
    // 换成错误响应，但保留 async id：客户端靠它在异步请求上等待应答，丢了就永远等不到。
    val async = response["async"]
    val error = kittyErrorResponse("响应超过大小上限")
    return if (async == null) error else JsonObject(error + ("async" to async))
}
