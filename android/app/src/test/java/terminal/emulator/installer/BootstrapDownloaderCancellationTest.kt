package terminal.emulator.installer

import android.content.Context
import android.util.Log
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.asResponseBody
import okio.Buffer
import okio.BufferedSource
import okio.Source
import okio.Timeout
import okio.buffer
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowLog
import java.io.IOException
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 下载中途被取消属**正常路径**（用户中止安装），MUST NOT 留下 error 级日志
 * （见 `logcat-hygiene`「应用自身的正常路径不得产生警告与错误」）。
 *
 * 回归钉：`download` 的外层 `catch (Exception)` 曾把内层重抛的
 * `CancellationException` 一并吞下，再以「Download failed: …」记 error。取消本身由
 * `withContext` 的收尾抛回调用方，故行为层看不出分叉——只有日志能暴露它，本用例
 * 因此断言日志等级。
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class BootstrapDownloaderCancellationTest {
    @Test
    fun `cancelling an in-flight download logs no error`() = runBlocking {
        val client = OkHttpClient
            .Builder()
            .addInterceptor { chain -> endlessResponse(chain.request()) }
            .build()
        val context = ApplicationProvider.getApplicationContext<Context>()
        val downloader = BootstrapDownloader(context, client = client)
        ShadowLog.clear()
        val result = withTimeoutOrNull(CANCEL_AFTER_MS) {
            downloader.download(BOOTSTRAP_URL, "test")
        }
        assertNull("计时到点必须让下载中止，而不是返回成功/失败结果", result)
        val errors = ShadowLog.getLogs().filter { it.tag == TAG && it.type >= Log.ERROR }
        assertTrue("取消不得记 error：${errors.map { it.msg }}", errors.isEmpty())
    }

    /**
     * 阻塞在 `call.execute()`/读上时不响应协程取消：取消必须通过 `Call.cancel()`
     * 解除阻塞。旧实现只挂 `invokeOnCompletion`，它要等协程体返回才触发。
     */
    @Test
    fun `cancelling while waiting for response headers cancels the OkHttp call`() = runBlocking {
        val callCancelled = AtomicBoolean(false)
        val client = OkHttpClient
            .Builder()
            .addInterceptor { chain ->
                val call = chain.call()
                val deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(INTERCEPTOR_WAIT_MS)
                while (!call.isCanceled() && System.nanoTime() < deadline) {
                    Thread.sleep(5)
                }
                if (call.isCanceled()) callCancelled.set(true)
                throw IOException(if (callCancelled.get()) "Canceled" else "interceptor wait expired")
            }
            .build()
        val context = ApplicationProvider.getApplicationContext<Context>()
        val downloader = BootstrapDownloader(context, client = client)
        ShadowLog.clear()
        val result = withTimeoutOrNull(CANCEL_AFTER_MS) {
            downloader.download(BOOTSTRAP_URL, "test")
        }
        assertNull("取消必须中止下载，而不是返回成功/失败结果", result)
        assertTrue("取消必须传到 OkHttp Call.cancel()", callCancelled.get())
        val errors = ShadowLog.getLogs().filter { it.tag == TAG && it.type >= Log.ERROR }
        assertTrue("取消不得记 error：${errors.map { it.msg }}", errors.isEmpty())
    }

    /**
     * 总时限：滴漏服务器每次读都在 readTimeout 之内，只靠读超时永远结束不了下载。
     * 注入短期限（生产 15 分钟）后必须在期限内失败，而不是无限拷贝。
     */
    @Test
    fun `a slow drip is stopped by the total deadline`() = runBlocking {
        val client = OkHttpClient
            .Builder()
            .addInterceptor { chain -> endlessResponse(chain.request()) }
            .build()
        val context = ApplicationProvider.getApplicationContext<Context>()
        val downloader = BootstrapDownloader(context, client = client, maxDownloadDurationMs = 50)

        val result = downloader.download(BOOTSTRAP_URL, "test")

        assertTrue("总时限到点必须失败", result.isFailure)
        assertTrue(
            "错误须说明是总时限：${result.exceptionOrNull()?.message}",
            result.exceptionOrNull()?.message?.contains("exceeded") == true,
        )
    }

    /** 每次读出一块就返回、永不结束，给取消留出确定的窗口。 */
    private fun endlessResponse(request: Request): Response = Response
        .Builder()
        .request(request)
        .protocol(Protocol.HTTP_1_1)
        .code(200)
        .message("OK")
        .body(endlessSource().asResponseBody("application/zip".toMediaType(), ENDLESS_LENGTH))
        .build()

    private fun endlessSource(): BufferedSource {
        val chunk = ByteArray(CHUNK_BYTES)
        return object : Source {
            override fun read(sink: Buffer, byteCount: Long): Long {
                val size = minOf(byteCount, CHUNK_BYTES.toLong()).toInt()
                sink.write(chunk, 0, size)
                return size.toLong()
            }

            override fun timeout(): Timeout = Timeout.NONE

            override fun close() = Unit
        }.buffer()
    }

    private companion object {
        const val TAG = "BootstrapDownloader"
        const val BOOTSTRAP_URL = "https://example.invalid/bootstrap.zip"
        const val CANCEL_AFTER_MS = 200L
        const val INTERCEPTOR_WAIT_MS = 2_000L
        const val CHUNK_BYTES = 8192

        /** 无界响应体的声明长度，用来验证取消在拷贝途中生效。 */
        const val ENDLESS_LENGTH = 512L * 1024 * 1024
    }
}
