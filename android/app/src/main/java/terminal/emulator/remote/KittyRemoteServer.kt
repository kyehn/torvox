package terminal.emulator.remote

import android.net.LocalServerSocket
import android.net.LocalSocket
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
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
    private val connections = mutableSetOf<LocalSocket>()
    private var serverSocket: LocalServerSocket? = null
    private var acceptJob: Job? = null

    /** 是否正在监听。 */
    val isRunning: Boolean
        get() = acceptJob != null

    /**
     * 绑定并开始接受连接；重复调用是空操作。
     *
     * 绑定失败（同名 socket 已在、地址非法等）抛异常，由调用方还原开关状态：
     * 静默不监听会让开关看起来生效而客户端永远连不上。
     */
    fun start(scope: CoroutineScope) {
        if (acceptJob != null) return
        val server = LocalServerSocket(socketName)
        serverSocket = server
        acceptJob =
            scope.launch(ioDispatcher) {
                try {
                    while (isActive) {
                        val client = server.accept() ?: break
                        acceptConnection(client)
                    }
                } catch (error: IOException) {
                    // stop() 关闭 socket 时 accept 以异常结束，此时 isActive 已为 false。
                    if (isActive) LogUtil.error(TAG, "accept failed", error)
                }
            }
    }

    private fun CoroutineScope.acceptConnection(client: LocalSocket) {
        synchronized(connections) { connections += client }
        launch {
            try {
                client.use { socket ->
                    KittyConnectionHandler(dispatcher).serve(socket.inputStream, socket.outputStream)
                }
            } catch (error: IOException) {
                LogUtil.warn(TAG, "connection failed: ${error.javaClass.simpleName}")
            } finally {
                synchronized(connections) { connections -= client }
            }
        }
    }

    /** 停止监听并断开全部连接；阻塞中的读写由关闭 socket 唤醒。 */
    fun stop() {
        acceptJob?.cancel()
        acceptJob = null
        serverSocket?.close()
        serverSocket = null
        synchronized(connections) {
            for (socket in connections) {
                try {
                    socket.close()
                } catch (error: IOException) {
                    LogUtil.warn(TAG, "client close failed: ${error.javaClass.simpleName}")
                }
            }
            connections.clear()
        }
    }

    companion object {
        private const val TAG = "KittyRemote"
    }
}
