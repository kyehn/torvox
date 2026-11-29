package terminal.emulator.benchmark

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * Activity 生命周期状态解析的判据：系统侧 `dumpsys activity activities` 的输出。
 *
 * 断言用设备实测输出作字面量，不拿被测实现算出的值反过来当期望。
 */
class AppBackgroundingTest {
    @Test
    fun parsesActivityStatesFromRecordSections() {
        val states = parseActivityStates(ACTIVITY_DUMP_SAMPLE)

        assertEquals("STOPPED", states["com.termux/terminal.emulator.MainActivity"])
        assertEquals("RESUMED", states["com.google.android.apps.nexuslauncher/.NexusLauncherActivity"])
    }

    @Test
    fun ignoresActivityReferencesWithoutRecordSection() {
        // 实测：记录引用（`ResumedActivity:` 等）不带状态行，状态只属于记录段。
        val states = parseActivityStates(
            "  ResumedActivity: ActivityRecord{a6048bc u0 com.termux/terminal.emulator.MainActivity t33}\n",
        )

        assertEquals(emptyMap<String, String>(), states)
    }

    @Test
    fun keepsNewestRecordOfSameComponent() {
        val states = parseActivityStates(
            "* Hist  #1: ActivityRecord{aaaa u0 com.termux/terminal.emulator.MainActivity t33}\n" +
                "      state=RESUMED delayedResume=false finishing=false\n" +
                "* Hist  #0: ActivityRecord{bbbb u0 com.termux/terminal.emulator.MainActivity t33}\n" +
                "      state=STOPPED delayedResume=false finishing=false\n",
        )

        assertEquals("STOPPED", states["com.termux/terminal.emulator.MainActivity"])
    }
}

/** 设备实测输出节选：被测应用已停下，桌面在前台。 */
private val ACTIVITY_DUMP_SAMPLE = """
    * Hist  #1: ActivityRecord{a6048bc u0 com.google.android.apps.nexuslauncher/.NexusLauncherActivity t7}
      packageName=com.google.android.apps.nexuslauncher processName=com.google.android.apps.nexuslauncher
      state=RESUMED delayedResume=false finishing=false
    * Hist  #0: ActivityRecord{6bdb57 u0 com.termux/terminal.emulator.MainActivity t33}
      packageName=com.termux processName=com.termux
      state=STOPPED delayedResume=false finishing=false
""".trimIndent()
