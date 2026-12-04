package terminal.emulator.benchmark

import android.os.SystemClock
import androidx.test.uiautomator.UiDevice
import kotlin.math.max
import kotlin.math.roundToInt

/*
 * 系统侧逐图层帧时序（`dumpsys SurfaceFlinger --latency <图层名>`）。
 *
 * 终端内容由原生渲染线程直绘 SurfaceView 的 Surface，不经主线程 `ViewRootImpl`，
 * `dumpsys gfxinfo` 记不到这些帧（见 [PresentedFrames]）。系统侧逐图层通道是与
 * 对照应用同口径的终端内容帧面：它按图层给出每帧的呈现时刻，故滚动流畅度与
 * 跨应用比较都取自这里。
 *
 * 设备侧命令不经 shell（`UiAutomation` 走 `Runtime.exec(String)`，按空白切词），
 * 故图层名不能加引号：引号会原样进入参数，图层名便匹配不上。含空白的图层名
 * （如 `Background for SurfaceView[...]`）在这条通道上本就不可寻址。
 */

/** 承载终端内容的图层名前缀：本应用 SurfaceView 的图层。 */
private const val SURFACE_VIEW_LAYER_PREFIX = "SurfaceView[$TARGET_PACKAGE/$TARGET_ACTIVITY]"

/** `--latency` 每帧的列数：期望呈现、实际呈现、就绪时刻。 */
private const val LAYER_FRAME_COLUMN_COUNT = 3

/** 实际呈现列为该值时表示尚未呈现，不是真实帧时刻。 */
private const val PENDING_FRAME_PRESENT_NANOS = Long.MAX_VALUE

/** 空白切分：图层清单与帧记录都按空白分列。 */
internal val WHITESPACE = Regex("\\s+")

/**
 * 系统侧逐图层帧时序的统计。
 *
 * 帧数是保留窗口内的观测值，不是场景总帧数：系统侧只保留最近一段历史（实测每图层
 * 127 行），持续输出的场景会把它截断，故帧数只作「系统侧确实看到了内容帧」的证据，
 * 总帧数仍取应用自己的计数口径。
 */
internal data class LayerFrameStats(
    /** 显示刷新周期（纳秒），`--latency` 首行给出。 */
    val refreshPeriodNanos: Long,
    /** 有内容帧的记录数（保留窗口内的观测值）。 */
    val contentFrameCount: Int,
    /** 呈现间隔跨过刷新槽位折算出的丢帧数。 */
    val missedFrameCount: Int,
    /** 呈现间隔的中位数（毫秒）。 */
    val medianIntervalMillis: Long,
    /** 呈现间隔的 p90（毫秒）。 */
    val p90IntervalMillis: Long,
    /** 呈现间隔的 p95（毫秒）。 */
    val p95IntervalMillis: Long,
    /** 呈现间隔的最大值（毫秒）。 */
    val maxIntervalMillis: Long,
    /** 呈现频率（帧/秒）：相邻呈现时刻之差折算。 */
    val presentationRatePerSecond: Double,
    /** 逐帧的实际呈现时刻（纳秒，绝对单调时刻）：与显示级帧时间线对齐时用它。 */
    val presentTimesNanos: List<Long>,
) {
    /**
     * 呈现占用的刷新槽位比例：呈现频率除以设备刷新率。
     *
     * 这是与设备刷新率无关的无量纲量。丢帧数是保留窗口内的绝对量，会随窗口内帧数
     * 一起变大；只有「刷了多少个槽位」能跨设备刷新率比较。比例可能略大于 1：系统侧
     * 记的是实际呈现时刻，未严格落在刷新槽位边界上。
     */
    val presentationSlotRatio: Double
        get() = presentationRatePerSecond * refreshPeriodNanos / 1_000_000_000.0
}

/**
 * 解析 `--latency` 输出。
 *
 * 首行是刷新周期（纳秒），其后每行三列：期望呈现、实际呈现、就绪时刻（纳秒）。
 * 全零行表示该槽位没有内容帧。没有内容帧时返回 null——图层匹配却没有帧记录即
 * 采集失败，调用方须判红，而不是把它当成「被测路径没有出帧」。
 */
internal fun parseLayerFrameStats(output: String): LayerFrameStats? {
    val lines = output.lineSequence().map { it.trim() }.filter { it.isNotEmpty() }.toList()
    val refreshPeriodNanos = lines.firstOrNull()?.toLongOrNull() ?: return null
    if (refreshPeriodNanos <= 0) return null
    val presentTimesNanos = lines.drop(1).mapNotNull { line ->
        val columns = line.split(WHITESPACE)
        if (columns.size != LAYER_FRAME_COLUMN_COUNT) return@mapNotNull null
        val actualPresentNanos = columns[1].toLongOrNull() ?: return@mapNotNull null
        actualPresentNanos.takeIf { presentNanos ->
            presentNanos > 0 && presentNanos != PENDING_FRAME_PRESENT_NANOS
        }
    }
    if (presentTimesNanos.isEmpty()) return null
    val intervalsNanos = presentTimesNanos.zipWithNext { previous, current -> current - previous }
    val sortedIntervalsNanos = intervalsNanos.sorted()
    val spanNanos = presentTimesNanos.last() - presentTimesNanos.first()
    return LayerFrameStats(
        refreshPeriodNanos = refreshPeriodNanos,
        contentFrameCount = presentTimesNanos.size,
        missedFrameCount = intervalsNanos.sumOf { intervalNanos ->
            max(0, (intervalNanos.toDouble() / refreshPeriodNanos).roundToInt() - 1)
        },
        medianIntervalMillis = percentileMillis(sortedIntervalsNanos, 0.5),
        p90IntervalMillis = percentileMillis(sortedIntervalsNanos, 0.9),
        p95IntervalMillis = percentileMillis(sortedIntervalsNanos, 0.95),
        maxIntervalMillis = sortedIntervalsNanos.lastOrNull()?.div(1_000_000) ?: 0L,
        presentationRatePerSecond = if (spanNanos > 0) {
            (intervalsNanos.size * 1_000_000_000.0) / spanNanos
        } else {
            0.0
        },
        presentTimesNanos = presentTimesNanos,
    )
}

/** 百分位取值：下标取 `floor(比例 × 样本数)` 并夹到端点，样本为空时取 0。 */
private fun percentileMillis(sortedValuesNanos: List<Long>, ratio: Double): Long {
    if (sortedValuesNanos.isEmpty()) return 0L
    val index = (ratio * sortedValuesNanos.size).toInt().coerceIn(0, sortedValuesNanos.size - 1)
    return sortedValuesNanos[index] / 1_000_000
}

/**
 * 找出承载终端内容的图层名。
 *
 * 候选是本应用 SurfaceView 的图层；逐个查帧记录，取第一个带内容帧的。BLAST 模式下
 * 内容在带 `(BLAST)` 的子层，父层不带内容帧（实测父层帧记录全为零）。
 */
internal fun findTerminalContentLayer(device: UiDevice): String {
    val candidates = listLayerNames(device).filter { it.startsWith(SURFACE_VIEW_LAYER_PREFIX) }
    check(candidates.isNotEmpty()) {
        "SurfaceFlinger 未列出本应用的 SurfaceView 图层：$SURFACE_VIEW_LAYER_PREFIX"
    }
    for (candidate in candidates) {
        if (readLayerFrameStats(device, candidate) != null) return candidate
    }
    error("本应用的 SurfaceView 图层都没有内容帧记录：$candidates")
}

/** 清空图层的帧历史：场景开始前调用，否则读到的会含上一个场景的残留帧。 */
internal fun clearLayerFrameHistory(device: UiDevice, layerName: String) {
    require(layerName.none { it.isWhitespace() }) { "图层名不得含空白：$layerName" }
    device.executeShellCommand("dumpsys SurfaceFlinger --latency-clear $layerName")
}

/** 读出指定图层的帧记录统计；图层未匹配或没有内容帧记录时返回 null。 */
internal fun readLayerFrameStats(device: UiDevice, layerName: String): LayerFrameStats? {
    require(layerName.none { it.isWhitespace() }) { "图层名不得含空白：$layerName" }
    return parseLayerFrameStats(device.executeShellCommand("dumpsys SurfaceFlinger --latency $layerName"))
}

/** 读出设备上的图层名清单。 */
private fun listLayerNames(device: UiDevice): List<String> = device.executeShellCommand("dumpsys SurfaceFlinger --list")
    .lineSequence()
    .map { layerNameOf(it) }
    .filter { it.isNotEmpty() }
    .toList()

/**
 * 等终端内容层出帧：图层出现比出帧早，出帧要等一小会儿。
 *
 * 等待有上限：等不到即抛出最后一次失败，不把「没出帧」当成通过。
 */
internal fun awaitTerminalContentFrames(device: UiDevice): Pair<String, LayerFrameStats> {
    var failure: Throwable? = null
    repeat(CONTENT_FRAME_WAIT_ATTEMPT_COUNT) {
        try {
            val contentLayer = findTerminalContentLayer(device)
            val stats = readLayerFrameStats(device, contentLayer)
            if (stats != null && stats.contentFrameCount > 0) return contentLayer to stats
            failure = IllegalStateException("终端内容层还没有内容帧：图层 $contentLayer")
        } catch (thrown: Throwable) {
            failure = thrown
        }
        SystemClock.sleep(CONTENT_FRAME_WAIT_INTERVAL_MILLIS)
    }
    throw checkNotNull(failure) { "终端内容层始终没有出现" }
}

/**
 * 等被测包属主的内容图层出现并带内容帧：按进程号归属，不预设图层名前缀。
 *
 * 跨应用时图层名前缀不再是 `SurfaceView[com.termux/...]`，只能靠帧时间线的
 * `Owner Pid` 归属到内容图层。读不到即判失败，不把「没出帧」当成通过。
 */
internal fun awaitContentLayerOwnedBy(device: UiDevice, packageName: String): String {
    var failure: Throwable? = null
    repeat(CONTENT_FRAME_WAIT_ATTEMPT_COUNT) {
        try {
            val candidates = contentLayerCandidates(device, packageName)
            for (candidate in candidates) {
                if (readLayerFrameStats(device, candidate) != null) return candidate
            }
            failure = IllegalStateException("被测包 $packageName 的内容图层没有内容帧：$candidates")
        } catch (thrown: Throwable) {
            failure = thrown
        }
        SystemClock.sleep(CONTENT_FRAME_WAIT_INTERVAL_MILLIS)
    }
    throw checkNotNull(failure) { "被测包 $packageName 的内容图层始终没有出现" }
}

/**
 * 按属主进程列出承载内容的候选图层名。
 *
 * 候选来源两条：帧时间线里属主为该进程的图层条目（最近的 64 个 display frame 内），
 * 以及图层清单里名字含包名的图层（帧时间线窗口已滑走时的退路）。名字含空白的图层
 * 在这条通道上不可寻址（命令不经 shell，按空白切词），故排除。
 */
internal fun contentLayerCandidates(device: UiDevice, packageName: String): List<String> {
    val ownerPid = targetProcessId(device, packageName)
    val ownedLayerNames = readFrameTimeline(device)
        .layersOwnedBy(ownerPid)
        .filter { it.isBuffer }
        .map { it.name }
    val namedCandidates = listLayerNames(device).filter { it.contains(packageName) }
    return (ownedLayerNames + namedCandidates)
        .distinct()
        .filter { candidate -> candidate.none { character -> character.isWhitespace() } }
}

/**
 * 等被测应用的内容层在指定时刻之后呈现。
 *
 * 「指定时刻之后」是这道取数的关键：界面重建（切回前台、旋转）之后旧图层的帧历史里
 * 还留着重建之前的帧，把它们算进首帧延迟会让恢复看起来是零延迟。多个候选图层时取
 * 最早的那一帧——首个出帧的图层才是这一轮真正恢复的证据。
 *
 * 等不到即返回 null，由调用方判失败，不把「没等到」当成通过。
 */
internal fun awaitContentLayerPresentAfter(
    device: UiDevice,
    packageName: String,
    sinceElapsedMillis: Long,
    timeoutMillis: Long,
    pollMillis: Long,
): Pair<String, LayerFrameStats>? {
    val deadline = SystemClock.elapsedRealtime() + timeoutMillis
    while (true) {
        for (candidate in contentLayerCandidates(device, packageName)) {
            val stats = readLayerFrameStats(device, candidate) ?: continue
            if (firstPresentMillisAfter(stats, sinceElapsedMillis) != null) return candidate to stats
        }
        if (SystemClock.elapsedRealtime() >= deadline) return null
        SystemClock.sleep(pollMillis)
    }
}

/** 图层在指定时刻（单调时钟毫秒）之后的首个呈现时刻（毫秒）；没有则为 null。 */
internal fun firstPresentMillisAfter(stats: LayerFrameStats, sinceElapsedMillis: Long): Double? {
    val sinceNanos = sinceElapsedMillis * 1_000_000L
    return stats.presentTimesNanos.firstOrNull { it >= sinceNanos }?.div(1_000_000.0)
}

/**
 * 等图层在 [sinceMillis]（单调时钟毫秒）之后出现呈现帧，返回首个呈现时刻（纳秒）。
 *
 * 用于 S11 前后台恢复与旋转场景：切回前台/旋转完成后，按属主重新找新内容层，
 * 取其首个呈现时刻算「恢复首帧」。超时抛异常，不把「没出帧」当成通过。
 */
internal fun awaitLayerPresentAfter(
    device: UiDevice,
    layerName: String,
    sinceMillis: Long,
    timeoutMillis: Long,
    pollMillis: Long,
): Long {
    val sinceNanos = sinceMillis * 1_000_000L
    val deadline = SystemClock.elapsedRealtime() + timeoutMillis
    var lastFailure: Throwable? = null
    while (SystemClock.elapsedRealtime() < deadline) {
        val stats = readLayerFrameStats(device, layerName)
        val firstAfter = stats?.presentTimesNanos?.firstOrNull { it >= sinceNanos }
        if (firstAfter != null) return firstAfter
        lastFailure = IllegalStateException("图层 $layerName 在 ${sinceMillis}ms 之后尚无呈现帧")
        SystemClock.sleep(pollMillis)
    }
    throw checkNotNull(lastFailure) { "图层 $layerName 在 ${sinceMillis}ms 之后始终无呈现帧" }
}

/**
 * 从 `--list` 的一行里取出图层名。
 *
 * Android 15 起每行是 `RequestedLayerState{<名字> <键>=<值> ...}`，名字本身可能含
 * 空格（如 `Background for SurfaceView[...]`），故按「首个键值对之前的部分」取名字；
 * 更早的版本整行就是名字。
 */
private fun layerNameOf(listEntry: String): String = listEntry.trim()
    .removePrefix("RequestedLayerState{")
    .removeSuffix("}")
    .split(WHITESPACE)
    .takeWhile { !it.contains('=') }
    .joinToString(" ")
