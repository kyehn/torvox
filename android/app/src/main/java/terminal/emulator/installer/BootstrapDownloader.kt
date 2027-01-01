package terminal.emulator.installer

import android.content.Context
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.isActive
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import terminal.emulator.runtime.LogUtil
import terminal.emulator.util.CacheFiles
import terminal.emulator.util.TerminalDispatchers
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.util.concurrent.TimeUnit

class BootstrapDownloader(
    private val context: Context,
    private val onProgress: BootstrapProgressCallback? = null,
    internal val client: OkHttpClient = defaultClient(),
    /** 下载总时限（毫秒）。构造参数只为测试能注入短期限，生产用默认值。 */
    private val maxDownloadDurationMs: Long = MAX_DOWNLOAD_DURATION_MS,
) {
    companion object {
        private const val TAG = "BootstrapDownloader"

        /** 本地引导 zip 的 URL 方案。门控与前缀剥离共用它，避免两处口径漂移。 */
        private const val FILE_URL_SCHEME = "file://"
        private const val NETWORK_CONNECT_TIMEOUT_MS = 30_000L
        private const val NETWORK_READ_TIMEOUT_MS = 300_000L

        /**
         * 下载总时限：慢速滴漏的服务器每次读都在 readTimeout 之内，单靠读超时永远
         * 结束不了下载。引导包是数十 MB 量级，15 分钟对最慢的移动网络也足够宽裕。
         */
        private const val MAX_DOWNLOAD_DURATION_MS = 15 * 60_000L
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
                    CacheFiles.deleteOrWarn(staged, "BootstrapDownloader")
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
                    CacheFiles.deleteOrWarn(staged, "BootstrapDownloader")
                    if (!isActive) throw CancellationException("bootstrap download cancelled")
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
            val call = client.newCall(request)
            val startedAtNanos = System.nanoTime()
            // 协程取消必须传到 OkHttp：阻塞在 `call.execute()`/读上的线程不会自己看
            // isActive，不 cancel 就要等满 readTimeout（5 分钟）才释放，安装锁跟着卡住。
            // `invokeOnCompletion` 要等协程体返回才触发，对阻塞调用是死锁；独立的子协程
            // 挂在 `awaitCancellation()` 上，父任务一取消就醒来并 cancel 底层调用。
            val parentJob = currentCoroutineContext().job
            val cancelOnCancellation =
                launch(start = CoroutineStart.UNDISPATCHED) {
                    try {
                        awaitCancellation()
                    } catch (cancelled: CancellationException) {
                        if (!parentJob.isActive) call.cancel()
                        throw cancelled
                    }
                }
            try {
                call.execute().use { response ->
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
                    // 归档体积不做任何限制（DESIGN Bootstrap 节）：既不设上限也不设下限，
                    // 非归档内容由解压阶段自然失败。
                    val contentLength = response.body.contentLength()
                    val body = response.body
                    val cachedFile = File(context.cacheDir, "bootstrap-$architecture.zip")
                    CacheFiles.deleteOrWarn(cachedFile, "BootstrapDownloader")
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
                                        // 总时限：滴漏服务器每次读都在 readTimeout 内，
                                        // 只看读超时永远结束不了下载。
                                        if ((System.nanoTime() - startedAtNanos) / 1_000_000L >
                                            maxDownloadDurationMs
                                        ) {
                                            throw IOException(
                                                "Bootstrap download exceeded ${maxDownloadDurationMs}ms",
                                            )
                                        }
                                        total = copied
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
                                CacheFiles.deleteOrWarn(cachedFile, "BootstrapDownloader")
                                // 协程取消不是「下载失败」：返回 Result.failure 会让调用方
                                // 把取消当成可重试的错误，而 withContext 返回时仍会抛
                                // CancellationException——那条文案永远到不了 UI。
                                if (!isActive) throw CancellationException("bootstrap download cancelled")
                                return@withContext Result.failure(copyError)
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
                // 阻塞调用被 cancel 后抛 IOException，取消本身不是下载失败。
                if (!isActive) throw CancellationException("bootstrap download cancelled")
                // 只记录异常类名而非异常本身：HTTP 错误消息会嵌入完整 URL
                // （含任何 token/查询参数），而此日志可能被崩溃报告器采集。
                LogUtil.error("BootstrapDownloader", "Download failed: ${exception.javaClass.simpleName}")
                Result.failure(exception)
            } finally {
                cancelOnCancellation.cancel()
            }
        }
}
