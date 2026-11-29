package terminal.emulator.benchmark

import android.os.SystemClock
import androidx.test.uiautomator.UiDevice

/**
 * Activity 记录头：`ActivityRecord{<散列> u<用户> <组件> t<任务>}`。
 *
 * 散列、用户号、任务号与组件名都不含空白，故第三段是组件名。
 */
private val ACTIVITY_RECORD_COMPONENT = Regex("""ActivityRecord\{\S+ u\d+ (\S+) t\d+\}""")

/** Activity 的生命周期状态行：`state=STOPPED delayedResume=false finishing=false`。 */
private val ACTIVITY_STATE_ROW = Regex("""^state=(\w+)""")

/** Activity 已停下的状态名：界面不在前台，窗口已拆掉。 */
private const val STOPPED_STATE = "STOPPED"

/**
 * 解析 `dumpsys activity activities` 里各 Activity 的生命周期状态。
 *
 * 记录头带组件名，同一段里的 `state=` 行是该记录的状态。任务栈自顶向下打印，栈内
 * 记录按 `Hist` 序号从大到小打印（序号越大越靠近栈顶），故最先出现的那段记录最新。
 */
internal fun parseActivityStates(output: String): Map<String, String> {
    val states = linkedMapOf<String, String>()
    var currentComponent: String? = null
    for (rawLine in output.lineSequence()) {
        val line = rawLine.trim()
        if (line.startsWith("* ")) {
            currentComponent = ACTIVITY_RECORD_COMPONENT.find(line)?.groupValues?.get(1)
            continue
        }
        val state = ACTIVITY_STATE_ROW.find(line)?.groupValues?.get(1) ?: continue
        val component = currentComponent ?: continue
        states.putIfAbsent(component, state)
    }
    return states
}

/**
 * 等被测应用的 Activity 真的停下：HOME 只是发出切前台的请求，系统稍后才停掉它。
 *
 * 焦点离开只说明窗口不再在前台，Activity 还在跑：这时把应用拉回前台，系统认为界面
 * 一直都在前台，这次启动不是「切回前台」——系统侧的启动态是 UNKNOWN 而不是 HOT，
 * 量到的不是被测行为。
 *
 * 等不到即返回 false，由调用方判红。
 */
internal fun awaitAppStopped(device: UiDevice, packageName: String, timeoutMillis: Long): Boolean {
    val deadline = SystemClock.elapsedRealtime() + timeoutMillis
    while (true) {
        val states = parseActivityStates(device.executeShellCommand("dumpsys activity activities"))
            .filterKeys { component -> component.substringBefore('/') == packageName }
        if (states.isNotEmpty() && states.values.all { state -> state == STOPPED_STATE }) return true
        if (SystemClock.elapsedRealtime() >= deadline) return false
        SystemClock.sleep(APP_STOPPED_POLL_MILLIS)
    }
}
