package terminal.emulator

import android.app.Application
import android.content.Context
import android.os.PowerManager
import android.os.Process
import android.os.StrictMode
import dagger.hilt.android.HiltAndroidApp
import terminal.emulator.bridge.NativeBridge
import terminal.emulator.bridge.hostPowerPreference
import terminal.emulator.bridge.nativeClassInitStarted
import terminal.emulator.runtime.LogUtil
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

@HiltAndroidApp
open class TerminalApp : Application() {
    override fun onCreate() {
        super.onCreate()
        if (isInstallProcess(Application.getProcessName())) return
        // 原生库装载要先读整个 .so：debug 构建实测 471ms 主线程 I/O（StrictMode
        // DiskReadViolation）。先起守护线程触碰 NativeBridge 触发类初始化，与
        // Hilt/Compose 的启动并行；主线程之后首次调用 native 时只等剩余装载时间。
        // 墙钟不会因此变短（首帧仍需等装载完成），去掉的是主线程上的磁盘读。
        //
        // 功耗偏好必须在**装载之前**写入：适配器只在 GPU 初始化时选一次，那时
        // 偏好必须已经就位。原生侧由 [NativeBridge] 的类初始化在装载成功后立即
        // 取走它（见 hostPowerPreference），故此处只负责把值备好。
        hostPowerPreference = currentPowerPreference()
        thread(isDaemon = true, name = "native-preload") { NativeBridge.warmUp() }
        // 等到预装载线程真正进入类初始化再继续：否则主线程可能先触碰
        // NativeBridge，471ms 的 .so 读取就落回主线程（且装载线程名不再是
        // native-preload）。这里只等一次线程调度，不等装载完成。
        if (!nativeClassInitStarted.await(2, TimeUnit.SECONDS)) {
            LogUtil.warn(
                "TerminalApp",
                "native-preload did not start within 2s; the load may fall back to the main thread",
            )
        }
        // StrictMode 仅 debug：release 下每次 I/O 的 penaltyLog 拖慢冷启动。
        if (BuildConfig.DEBUG) {
            StrictMode.setThreadPolicy(
                StrictMode.ThreadPolicy
                    .Builder()
                    .detectDiskReads()
                    .detectDiskWrites()
                    .detectNetwork()
                    .detectUnbufferedIo()
                    .penaltyLog()
                    .build(),
            )
            StrictMode.setVmPolicy(
                StrictMode.VmPolicy
                    .Builder()
                    .detectActivityLeaks()
                    .detectLeakedClosableObjects()
                    .detectLeakedRegistrationObjects()
                    .detectFileUriExposure()
                    .detectCleartextNetwork()
                    .penaltyLog()
                    .build(),
            )
        }
        installCrashHandler()
    }

    /**
     * 按系统省电模式算出适配器功耗偏好。
     *
     * 省电模式开着时偏好集成显卡（移动端 SoC 上通常是唯一选项，省电模式下的
     * 独显会显著耗电）；不在省电模式时偏好独显（桌面/高端设备上集显的呈现延迟
     * 明显更高）；读不到电源状态时不排序（`PowerPreference.None`），按驱动枚举
     * 顺序取第一个可用适配器——偏好只影响排序，取不到适配器的风险为零。
     */
    private fun currentPowerPreference(): Int = try {
        val powerManager = getSystemService(Context.POWER_SERVICE) as PowerManager
        powerPreferenceFor(powerManager.isPowerSaveMode)
    } catch (exception: RuntimeException) {
        // 电源服务不可用（如某些定制系统）：按「不排序」继续，不因此拒绝启动。
        LogUtil.warn("App", "power state unavailable", exception)
        POWER_PREFERENCE_NONE
    }

    private fun installCrashHandler() {
        Thread.setDefaultUncaughtExceptionHandler(
            crashHandler(
                defaultHandler = Thread.getDefaultUncaughtExceptionHandler(),
                logCrash = ::logCrash,
                exitProcess = {
                    // 显式结束进程：平台处理器通常自己杀进程且不返回；它缺失或
                    // 返回时若不补这一刀，崩溃线程已死而进程成僵尸（界面冻住、
                    // 前台服务与 PTY 还活着），用户只能强停。
                    Process.killProcess(Process.myPid())
                    kotlin.system.exitProcess(1)
                },
            ),
        )
    }

    /** 崩溃诊断只进 logcat：DESIGN.md 禁止把日志写入文件。 */
    private fun logCrash(thread: Thread, throwable: Throwable) {
        val causedBy = throwable.cause
        LogUtil.error(
            "App",
            "Uncaught ${throwable.javaClass.name}: ${throwable.message} on thread ${thread.name}" +
                (causedBy?.let { "\nCaused by: $it" } ?: ""),
            throwable,
        )
    }

    companion object {
        private const val INSTALL_PROCESS_SUFFIX = ":install"

        /** 适配器功耗偏好取值，与 `NativeBridge.setPowerPreference` 同义。 */
        const val POWER_PREFERENCE_NONE = 0
        const val POWER_PREFERENCE_LOW_POWER = 1
        const val POWER_PREFERENCE_HIGH_PERFORMANCE = 2

        /**
         * 省电模式 → 偏好集显，否则 → 偏好独显。
         *
         * 纯函数：判定与「怎么读电源状态」分开，才能在无 Android 运行时的地方
         * 验证取值（见 `TerminalAppPowerPreferenceTest`）。
         */
        internal fun powerPreferenceFor(isPowerSaveMode: Boolean): Int = if (isPowerSaveMode) {
            POWER_PREFERENCE_LOW_POWER
        } else {
            POWER_PREFERENCE_HIGH_PERFORMANCE
        }

        internal fun isInstallProcess(processName: String?): Boolean =
            processName != null && processName.endsWith(INSTALL_PROCESS_SUFFIX)

        /**
         * 崩溃处理顺序：先记日志，再委托平台默认处理器（它把 FATAL EXCEPTION
         * 堆栈写入 logcat/dropbox 并终止进程），最后显式结束进程兜底。
         *
         * 委托在前：抢在平台处理器之前 kill 会让崩溃堆栈全丢。显式结束在
         * `finally`：默认处理器缺失、返回、或自己抛异常时都必须走到，
         * 否则进程在崩溃后成僵尸。日志失败同样不得挡住后两步。
         * [exitProcess] 注入以便单测断言顺序而不真杀测试进程。
         */
        internal fun crashHandler(
            defaultHandler: Thread.UncaughtExceptionHandler?,
            logCrash: (Thread, Throwable) -> Unit,
            exitProcess: () -> Unit,
        ): Thread.UncaughtExceptionHandler = Thread.UncaughtExceptionHandler { crashedThread, throwable ->
            try {
                try {
                    logCrash(crashedThread, throwable)
                } catch (exception: Exception) {
                    LogUtil.error("App", "Failed to log crash", exception)
                }
                defaultHandler?.uncaughtException(crashedThread, throwable)
            } finally {
                exitProcess()
            }
        }
    }
}
