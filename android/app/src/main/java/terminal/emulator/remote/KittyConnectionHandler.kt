package terminal.emulator.remote

import kotlinx.serialization.json.JsonObject
import terminal.emulator.runtime.LogUtil
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream

/**
 * 单条远程控制连接的请求循环：切帧（半包/粘包）、解析、分发、回写。
 *
 * 与 Android socket 解耦：输入输出是普通流，测试可用精确的字节分段复现半包。
 * 帧超限即回一条错误并关闭连接；单条请求的解析或分发失败只回错误响应，连接继续。
 * 同一连接按到达顺序逐条处理（不并发），响应顺序与请求一致。
 */
internal class KittyConnectionHandler(private val dispatcher: KittyCommandDispatcher) {
    suspend fun serve(input: InputStream, output: OutputStream) {
        val decoder = KittyProtocol.Decoder()
        val buffer = ByteArray(READ_BUFFER_SIZE)
        while (true) {
            val read =
                try {
                    input.read(buffer)
                } catch (error: IOException) {
                    LogUtil.warn(TAG, "request read failed: ${error.javaClass.simpleName}")
                    return
                }
            if (read < 0) return
            for (frame in decoder.accept(buffer.copyOf(read))) {
                handleFrame(frame, output)
            }
            if (decoder.overflow) {
                writeResponse(output, kittyErrorResponse("请求超过大小上限"))
                return
            }
        }
    }

    private suspend fun handleFrame(frame: ByteArray, output: OutputStream) {
        val request =
            try {
                parseKittyRequest(frame)
            } catch (error: KittyRemoteException) {
                writeResponse(output, kittyErrorResponse(error.message ?: "无效请求"))
                return
            }
        val response =
            try {
                dispatcher.dispatch(request)
            } catch (error: Exception) {
                // 宿主异常不得杀死连接或后台协程：转成一条错误响应，下一帧照常处理。
                LogUtil.error(TAG, "dispatch ${request.cmd} failed", error)
                kittyErrorResponse("${request.cmd} 失败: ${error.javaClass.simpleName}")
            }
        if (!request.noResponse) writeResponse(output, response)
    }

    private fun writeResponse(output: OutputStream, response: JsonObject) {
        try {
            output.write(KittyProtocol.encodeFrame(response.toString()))
            output.flush()
        } catch (error: IOException) {
            LogUtil.warn(TAG, "response write failed: ${error.javaClass.simpleName}")
        }
    }

    private companion object {
        const val TAG = "KittyRemote"
        const val READ_BUFFER_SIZE = 8192
    }
}
