package terminal.emulator.remote

import android.net.LocalServerSocket
import android.net.LocalSocket
import android.net.LocalSocketAddress
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import terminal.emulator.runtime.LogUtil
import terminal.emulator.util.TerminalDispatchers
import java.io.IOException

/**
 * kitty Remote Control 监听端：Linux abstract socket 上的 DCS 帧 + JSON 请求。
 *
 * 地址为 `unix:@<socketName>`（abstract 命名空间，客户端经 `KITTY_LISTEN_ON` 获知），
 * 每条连接按序处理请求，帧格式与请求循环见 [KittyProtocol] 与 [KittyConnectionHandler]。
 * 不设安全机制（`docs/specification/REMOTE-CONTROL.md`）：只校验帧结构、请求大小与 JSON。
 */
internal class KittyRemoteServer(
    private val socketName: String,
    private val dispatcher: KittyCommandDispatcher,
    private val ioDispatcher: CoroutineDispatcher = TerminalDispatchers.inputOutput,
) {
    private val lock = Any()
    private val connections = mutableSetOf<LocalSocket>()
    private var serverSocket: LocalServerSocket? = null
    private var acceptJob: Job? = null

    /** 是否正在监听。 */
    val isRunning: Boolean
        get() = synchronized(lock) { acceptJob != null }

    /**
     * 绑定并开始接受连接；重复调用是空操作。
     *
     * 绑定失败（同名 socket 已在、地址非法等）抛异常，由调用方还原开关状态：
     * 静默不监听会让开关看起来生效而客户端永远连不上。
     */
    fun start(scope: CoroutineScope) {
        val server =
            synchronized(lock) {
                if (acceptJob != null) return
                val bound = LocalServerSocket(socketName)
                serverSocket = bound
                bound
            }
        // LAZY：先登记 acceptJob 再启动循环，避免首条连接先于登记到达而被当作“已停止”拒绝。
        val job =
            scope.launch(ioDispatcher, start = CoroutineStart.LAZY) { acceptLoop(server) }
        val stale =
            synchronized(lock) {
                // stop() 可能在绑定后、任务登记前并发执行：此时本次启动已作废。
                if (serverSocket !== server) {
                    job
                } else {
                    acceptJob = job
                    null
                }
            }
        if (stale != null) {
            stale.cancel()
            closeServer(server)
        } else {
            job.start()
        }
    }

    private suspend fun CoroutineScope.acceptLoop(server: LocalServerSocket) {
        try {
            while (isActive) {
                val client = server.accept() ?: break
                // stop() 用一次占位连接唤醒阻塞中的 accept：此时任务已取消，
                // 不能把占位连接当成真实客户端。
                if (!isActive) {
                    client.close()
                    break
                }
                acceptConnection(client)
            }
        } catch (error: IOException) {
            // stop() 关闭 socket 时 accept 以异常结束，此时 isActive 已为 false。
            if (isActive) LogUtil.error(TAG, "accept failed", error)
        }
    }

    private fun CoroutineScope.acceptConnection(client: LocalSocket) {
        val accepted =
            synchronized(lock) {
                // 与 stop() 同锁登记：停止后到达的连接绝不落入无人回收的集合。
                if (acceptJob == null || connections.size >= MAX_CONNECTIONS) {
                    false
                } else {
                    connections += client
                    true
                }
            }
        if (!accepted) {
            // 无上限时每个连接都占一个协程与一块读缓冲，恶意/失控客户端可以耗尽内存。
            LogUtil.warn(TAG, "连接数达到上限 $MAX_CONNECTIONS 或监听已停止，拒绝新连接")
            try {
                client.close()
            } catch (error: IOException) {
                LogUtil.warn(TAG, "rejected client close failed: ${error.javaClass.simpleName}")
            }
            return
        }
        launch {
            try {
                client.use { socket ->
                    // 空闲读超时：不说话也不等异步应答的连接必须在期限后收回，
                    // 否则一条连接就能永久占住一个连接槽（上限 32），新客户端被拒。
                    socket.soTimeout = CONNECTION_IDLE_TIMEOUT_MS
                    KittyConnectionHandler(dispatcher).serve(socket.inputStream, socket.outputStream)
                }
            } catch (error: IOException) {
                LogUtil.warn(TAG, "connection failed: ${error.javaClass.simpleName}")
            } finally {
                synchronized(lock) { connections -= client }
            }
        }
    }

    /** 停止监听并断开全部连接；阻塞中的读写由关闭 socket 唤醒。 */
    fun stop() {
        val (job, server, active) =
            synchronized(lock) {
                val currentJob = acceptJob
                val currentServer = serverSocket
                val currentConnections = connections.toList()
                connections.clear()
                acceptJob = null
                serverSocket = null
                Triple(currentJob, currentServer, currentConnections)
            }
        job?.cancel()
        if (server != null) {
            // 阻塞中的 accept 不会被 close 唤醒：调用仍持有底层 fd，abstract 名会一直被占着，
            // 下一次开启就 bind 失败。先连一次让 accept 返回，再关闭监听端。
            try {
                LocalSocket().use {
                    it.connect(LocalSocketAddress(socketName, LocalSocketAddress.Namespace.ABSTRACT))
                }
            } catch (error: IOException) {
                LogUtil.warn(TAG, "accept wake-up connect failed: ${error.javaClass.simpleName}")
            }
            closeServer(server)
        }
        for (socket in active) {
            closeConnection(socket)
        }
    }

    /**
     * 断开一条连接：先 shutdown 再 close。
     *
     * 只 close 不够：连接协程可能正阻塞在 `read()`／`write()` 上，Linux 的阻塞读持有
     * 文件描述引用，另一个线程 close 不会让它返回，对端也就收不到 EOF（实测客户端
     * 永不观察到连接关闭）。`shutdown` 直接发送 FIN 并唤醒阻塞的读写。
     */
    private fun closeConnection(socket: LocalSocket) {
        try {
            socket.shutdownInput()
        } catch (error: IOException) {
            LogUtil.warn(TAG, "client shutdownInput failed: ${error.javaClass.simpleName}")
        }
        try {
            socket.shutdownOutput()
        } catch (error: IOException) {
            LogUtil.warn(TAG, "client shutdownOutput failed: ${error.javaClass.simpleName}")
        }
        try {
            socket.close()
        } catch (error: IOException) {
            LogUtil.warn(TAG, "client close failed: ${error.javaClass.simpleName}")
        }
    }

    private fun closeServer(server: LocalServerSocket) {
        try {
            server.close()
        } catch (error: IOException) {
            LogUtil.warn(TAG, "server close failed: ${error.javaClass.simpleName}")
        }
    }

    companion object {
        /** 并发连接上限：正常客户端各占一条短连接，32 条足够且能挡住失控的客户端。 */
        internal const val MAX_CONNECTIONS = 32

        /**
         * 连接的读空闲上限。官方客户端每条命令一条短连接，空闲一分钟即视为弃用；
         * 有在途异步请求时连接继续保留（见 `KittyConnectionHandler.serve`），
         * 长任务不会被误断。
         */
        internal const val CONNECTION_IDLE_TIMEOUT_MS = 60_000

        private const val TAG = "KittyRemote"
    }
}
