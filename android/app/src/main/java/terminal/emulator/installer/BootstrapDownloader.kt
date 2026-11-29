package terminal.emulator.installer

import android.content.Context
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import terminal.emulator.runtime.LogUtil
import terminal.emulator.util.TerminalDispatchers
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.util.concurrent.TimeUnit

class BootstrapDownloader(
    private val context: Context,
    private val onProgress: BootstrapProgressCallback? = null,
    internal val client: OkHttpClient = defaultClient(),
) {
    companion object {
        private const val TAG = "BootstrapDownloader"

        /** 本地引导 zip 的 URL 方案。门控与前缀剥离共用它，避免两处口径漂移。 */
        private const val FILE_URL_SCHEME = "file://"
        private const val NETWORK_CONNECT_TIMEOUT_MS = 30_000L
        private const val NETWORK_READ_TIMEOUT_MS = 300_000L
        private const val MIN_BOOTSTRAP_SIZE_BYTES = 1_048_576L

        /** 与解压总量上限同源：下载先于解压发生，无界下载会先把缓存目录写满。 */
        internal const val MAX_BOOTSTRAP_SIZE_BYTES = 1L * 1024 * 1024 * 1024
        private const val PROGRESS_PERCENT_STEP = 2

        /**
         * 进程内唯一的默认客户端。
         *
         * 每个 `OkHttpClient` 自带一套 `Dispatcher`（线程池）与 `ConnectionPool`，
         * 都要显式关闭才会立即回收。而 `BootstrapDownloader` 是每次点安装新建的
         * （超时的那个必须随那次安装走完），若这里也现造，连续安装几次就会叠加出
         * 多套线程池与连接池——它们的线程只能在 keep-alive 结束后自退。
         * 超时是常量，无需每次重建，故按进程缓存。
         */
        private val defaultClientHolder =
            lazy(LazyThreadSafetyMode.SYNCHRONIZED) {
                OkHttpClient
                    .Builder()
                    .connectTimeout(NETWORK_CONNECT_TIMEOUT_MS, TimeUnit.MILLISECONDS)
                    .readTimeout(NETWORK_READ_TIMEOUT_MS, TimeUnit.MILLISECONDS)
                    .build()
            }

        fun defaultClient(): OkHttpClient = defaultClientHolder.value
    }

    suspend fun download(url: String, architecture: String): Result<File> =
        withContext(TerminalDispatchers.inputOutput) {
            // 本地 file 链路：测试把已下载的 zip 推到设备，安装器直接用它。
            // 产品 UI 只提供 https URL（见下门控），file 永远到不了用户手里。
            //
            // 必须**复制**到 cacheDir 再返回，而不能把用户的文件本身交出去：本方法的返回值
            // 归调用方所有，`BootstrapOrchestrator` 装完（无论成败）都会 `delete()` 它。
            // 直接返回原文件等于让安装流程删掉用户的 zip——测试里恰好是构建产物，删了不易察觉。
            // 门控与剥离必须同一口径：`String.removePrefix` 区分大小写，此前门控写
            // ignoreCase = true 而剥离没有，于是 `FILE:///sdcard/x.zip` 通过门控却剥不掉
            // 前缀，`File("FILE:///…")` 必然不是文件，落到下面那句「本地文件不可读」——
            // 错误信息与真实原因对不上。file URI 的 scheme 按 RFC 3986 本就小写。
            if (url.startsWith(FILE_URL_SCHEME)) {
                val sourceFile = File(url.removePrefix(FILE_URL_SCHEME).substringBefore("?"))
                if (!sourceFile.isFile || !sourceFile.canRead()) {
                    return@withContext Result.failure(Exception("Local bootstrap file unreadable"))
                }
                val staged = File(context.cacheDir, "bootstrap-local-$architecture.zip")
                return@withContext try {
                    staged.delete()
                    sourceFile.inputStream().use { input ->
                        FileOutputStream(staged).use { output ->
                            copyBootstrapArchive(
                                input = input,
                                output = output,
                                shouldAbort = { !isActive },
                            )
                        }
                    }
                    Result.success(staged)
                } catch (exception: IOException) {
                    staged.delete()
                    Result.failure(exception)
                }
            }
            // 传输门控：引导 zip 会被解压并执行其 postinst 脚本，
            // 故下载必须经 TLS 防链路篡改；默认 URL 本就是 https，
            // 拒绝 http 对合法用户零成本。https 不构成归档内容真值。
            if (!url.startsWith("https://", ignoreCase = true)) {
                return@withContext Result.failure(
                    Exception("Bootstrap URL must be https (got non-https URL)"),
                )
            }
            val request = Request.Builder().url(url).build()
            try {
                client.newCall(request).execute().use { response ->
                    // 重定向绕过防护：okhttp 默认跟随跨协议重定向（https -> http），
                    // 这会架空上方的 https 检查。zip 会被执行（postinst），
                    // 故最终 URL 也必须是 https。
                    val finalScheme = response.request.url.scheme
                    if (!finalScheme.equals("https", ignoreCase = true)) {
                        return@withContext Result.failure(
                            // 只记录最终协议，绝不记录 URL 本身：
                            // 它可能携带 token/查询参数而经编排器进入持久日志。
                            Exception("Bootstrap redirect to non-https URL rejected (final protocol: $finalScheme)"),
                        )
                    }
                    if (!response.isSuccessful) {
                        return@withContext Result.failure(
                            Exception("HTTP ${response.code}: ${response.message}"),
                        )
                    }
                    val contentLength = response.body.contentLength()
                    if (contentLength > MAX_BOOTSTRAP_SIZE_BYTES) {
                        return@withContext Result.failure(Exception("File too large: $contentLength bytes"))
                    }
                    if (contentLength > 0 && contentLength < MIN_BOOTSTRAP_SIZE_BYTES) {
                        return@withContext Result.failure(Exception("File too small: $contentLength bytes"))
                    }
                    val body = response.body
                    val cachedFile = File(context.cacheDir, "bootstrap-$architecture.zip")
                    cachedFile.delete()
                    // 不做内容完整性校验（DESIGN Bootstrap 节）：归档直接进入解压与
                    // 换入阶段，不计算摘要、不比对单独发布的校验文件。https 门控约束的是
                    // 传输链路，不是归档内容——两者都不当作内容真值。
                    body.byteStream().use { input ->
                        FileOutputStream(cachedFile).use { output ->
                            var total = 0L
                            var lastReportedPercent = -100
                            try {
                                copyBootstrapArchive(
                                    input = input,
                                    output = output,
                                    shouldAbort = { !isActive },
                                    onCopied = { copied ->
                                        total = copied
                                        // 声称的长度可以撒谎（分块传输时为 -1）：落盘途中同样封顶。
                                        if (copied > MAX_BOOTSTRAP_SIZE_BYTES) {
                                            throw IOException("Download exceeds $MAX_BOOTSTRAP_SIZE_BYTES bytes")
                                        }
                                        val percent =
                                            if (contentLength > 0L) {
                                                (total * 100L / contentLength).toInt()
                                            } else {
                                                -1
                                            }
                                        if (percent != lastReportedPercent) {
                                            lastReportedPercent = percent
                                            if (percent % PROGRESS_PERCENT_STEP == 0 || percent >= 99) {
                                                onProgress?.onProgress(
                                                    BootstrapProgress.Downloading(total, contentLength),
                                                )
                                            }
                                        }
                                    },
                                )
                            } catch (copyError: IOException) {
                                cachedFile.delete()
                                // 协程取消不是「下载失败」：返回 Result.failure 会让调用方
                                // 把取消当成可重试的错误，而 withContext 返回时仍会抛
                                // CancellationException——那条文案永远到不了 UI。
                                if (!isActive) throw CancellationException("bootstrap download cancelled")
                                return@withContext Result.failure(copyError)
                            }
                            if (total < MIN_BOOTSTRAP_SIZE_BYTES) {
                                cachedFile.delete()
                                return@withContext Result.failure(Exception("Download too small: $total bytes"))
                            }
                        }
                    }
                    Result.success(cachedFile)
                }
            } catch (cancelled: CancellationException) {
                // 取消不是「下载失败」：用户中止安装属正常路径，MUST NOT 留下 error 级
                // 日志（见 logcat-hygiene）。原样抛给结构化并发，与编排器同一口径
                // （`BootstrapOrchestrator` 同样先捕取消再捕异常）。
                throw cancelled
            } catch (exception: Exception) {
                // 只记录异常类名而非异常本身：HTTP 错误消息会嵌入完整 URL
                // （含任何 token/查询参数），而此日志可能被崩溃报告器采集。
                LogUtil.error("BootstrapDownloader", "Download failed: ${exception.javaClass.simpleName}")
                Result.failure(exception)
            }
        }
}
