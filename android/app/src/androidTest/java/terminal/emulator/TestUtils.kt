package terminal.emulator

import android.app.Activity
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import androidx.annotation.StringRes
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.AndroidComposeTestRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.espresso.Espresso
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import terminal.emulator.bridge.Bridge
import terminal.emulator.bridge.NativeBridge
import terminal.emulator.installer.TerminalPrefix
import terminal.emulator.util.runCatchingCancellable

// contentDescription 随界面语言变化；testTag 经 testTagsAsResourceId 暴露为稳定的 resource id。
private const val DRAWER_BUTTON_TEST_TAG = "Key_DRAWER"
private const val DRAWER_BUTTON_TIMEOUT_MS = 5_000L
private const val BRIDGE_READY_TIMEOUT_MS = 30_000L
private const val BRIDGE_POLL_INTERVAL_MS = 200L
private const val DRAWER_VISIBLE_TIMEOUT_MS = 10_000L

/** 关抽屉时最多按几次返回：一次收键盘，一次关抽屉。 */
private const val DRAWER_CLOSE_BACK_PRESSES = 3

/** 每次返回后等抽屉收起动画的时间。 */
private const val DRAWER_CLOSE_SETTLE_MS = 2_000L
private const val NOT_RESPONDING_DIALOG_WAIT_ID = "android:id/aerr_wait"
private const val NOT_RESPONDING_DIALOG_CLOSE_ID = "android:id/aerr_close"
private const val DIALOG_DISMISS_SETTLE_MS = 500L

/**
 * 取应用在设备当前语言下的文案。
 *
 * 仪器测试不得写死中文标签：应用的默认文案是英文（`values/strings.xml`），中文只是
 * `values-zh-rCN` 的可选语言，而模拟器默认 en-US——写死中文的用例在默认设备上必然
 * 判红，且失败与产品行为无关。
 */
fun appString(@StringRes resId: Int): String =
    InstrumentationRegistry.getInstrumentation().targetContext.getString(resId)

// ── Data model ──────────────────────────────────────

/**
 * Display probe for Compose assertions: returns false when the assertion
 * fails instead of throwing. Compose assertions throw AssertionError (an
 * Error, not an Exception), so the cancellable Result wrapper cannot be
 * used for probes — it would propagate and fail the calling test at the
 * probe site instead of letting fallbacks run.
 */
internal inline fun probeAssertion(crossinline check: () -> Unit): Boolean = try {
    check()
    true
} catch (_: AssertionError) {
    false
} catch (error: IllegalStateException) {
    // Activity 已启动但 Compose 根节点尚未注册时，任何节点查询都会抛此异常；
    // 对探针而言这只是「还没就绪」，不是真实失败。其他 IllegalStateException 照常外抛。
    if (error.message?.startsWith("No compose hierarchies found") == true) false else throw error
}

/** 当前 Activity 的终端 ViewModel（Activity 重建后取到的是新实例）。 */
fun AndroidComposeTestRule<*, *>.terminalViewModel(): TerminalViewModel = (activity as MainActivity).terminalViewModel

fun AndroidComposeTestRule<*, *>.waitForSession(timeoutMs: Long = 60_000) {
    // 「会话可用」包含「有 shell 可交互」：依赖真实 shell 的用例要往 PTY 里打标记并
    // 等回显，而 `:app:connectedAndroidTest` 开跑前会全新安装（应用数据清空，prefix
    // 一并消失）。prefix 只由 installer.* 的用例装回，字典序却排在后面——于是失败与否
    // 取决于类名字母序。实测本地全量套件里 PasteButtonInstrumentedTest 等 8 个用例因此
    // 报「标记未落格」，单跑即过。幂等，已装时只是一次文件存在性检查。
    TerminalPrefix.ensureInstalled()
    System.setProperty("test.minSurface", "true")
    // MainActivity.onCreate() requests POST_NOTIFICATIONS on first run
    // (Android 13+); the permission dialog overlays the activity and
    // blocks waitUntil(TerminalScreen). Grant up front — idempotent,
    // and a pending request dialog is dismissed once the permission is
    // granted underneath it.
    grantNotificationPermission()
    // Use the standard assertion approach (same as search steps) instead of
    // allNodes + fetchSemanticsNodes, which may fail in merged-tree scenarios
    waitForTerminalScreen(timeoutMs)
}

/**
 * 等待终端页面节点可断言。
 *
 * 像素/选择类用例的公共就绪门槛：Activity 已起但 Compose 尚未组合出节点时，
 * 任何 `onNodeWithTag(...).assert*` 都会抛断言错误，而那只是「还没好」。
 *
 * 就绪门槛同时包含「系统弹窗不在挡路」：终端节点在设置浮层与无响应对话框之下
 * 仍照常组合（`assertIsDisplayed` 照样通过），而后两者一旦出现，节点查找与像素
 * 采样量到的全是它们——判红原因与被测行为无关。放在这里而非各调用点，是因为
 * 两者都等同一个节点，而只有部分调用点记得关对话框（漏关者即本仓的
 * `diag.CursorPixelAcceptanceTest`）。
 */
fun AndroidComposeTestRule<*, *>.waitForTerminalScreen(timeoutMs: Long = 60_000) {
    dismissNotRespondingDialog()
    waitUntil(timeoutMillis = timeoutMs) {
        probeAssertion { onNodeWithTag("TerminalScreen").assertIsDisplayed() }
    }
}

/**
 * 等待终端页面节点出现（未合并树）。
 *
 * 与 [waitForTerminalScreen] 的差别：后者判「节点已显示」（合并树），本函数只判
 * 「节点已组合出来」。Cucumber 步骤的公共就绪门槛用后者——步骤随后各有自己的断言
 * （终端页面可见、键栏可见……），就绪门槛不该替它们选断言。
 *
 * 超时由调用点给出：收敛只消除复制，各调用点原有的等待预算保持不变。
 */
fun AndroidComposeTestRule<*, *>.waitForTerminalScreenNode(timeoutMs: Long) {
    waitUntil(timeoutMillis = timeoutMs) {
        probeAssertion {
            onNodeWithTag("TerminalScreen", useUnmergedTree = true).assertExists()
        }
    }
}

/** 终端页面节点可见（未合并树）：与 [waitForTerminalScreenNode] 配套的可见性断言。 */
fun AndroidComposeTestRule<*, *>.assertTerminalScreenDisplayed() {
    onNodeWithTag("TerminalScreen", useUnmergedTree = true).assertIsDisplayed()
}

/**
 * 像素类用例的就绪门槛：在 [waitForTerminalScreen] 之上再等原生 Surface 挂载。
 *
 * 终端节点在 Compose 组合完成时**就已存在**，那早于 SurfaceView 拿到有效
 * Surface（`surfaceCreated` 在 0 尺寸或无效 Surface 时会推迟到 `surfaceChanged`）。
 * 只等节点时，像素类用例会在 `Surface::get_current_texture_view` 报
 * `NotConfigured` 的窗口内采样，量到的全是零——判红原因与被测行为无关。
 * CI 实测：run 的日志里该 Validation Error 与像素用例判红同批出现，
 * 且资源越紧（CI 为 1536M/2 核）窗口越大。
 *
 * 只对**确实采样像素**的用例是必需的：不采样像素的用例（会话、抽屉、安装）
 * 不该被 surface 时序绑住，故不并入 [waitForTerminalScreen]。
 */
fun AndroidComposeTestRule<*, *>.waitForTerminalPixels(timeoutMs: Long = 60_000) {
    waitForTerminalScreen(timeoutMs)
    waitUntil(timeoutMillis = timeoutMs) { isTerminalSurfaceAttached() }
}

/** 终端 Surface 是否已 attach 且仍然有效（主线程同步读）。 */
fun AndroidComposeTestRule<*, *>.isTerminalSurfaceAttached(): Boolean {
    var attached = false
    runOnMainThread { attached = (activity as MainActivity).terminalViewModel.currentSurface?.isValid == true }
    return attached
}

/**
 * 关掉系统「应用无响应」对话框（点「等待」）。
 *
 * 该对话框是系统级模态窗口：它一旦出现，UiAutomator 只能看到它，`By.desc(...)` /
 * `By.text(...)` 全部查不到应用节点，于是与产品无关的用例成片报「抽屉按钮必须存在」。
 * 软件渲染（swiftshader）的模拟器被应用渲染压满时必然触发——本地全量套件实测如此：
 * 同批用例单跑全过、全量跑成片红。没有对话框时本函数为空操作。
 */
fun dismissNotRespondingDialog() {
    val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
    val dialogButton =
        device.findObject(By.res(NOT_RESPONDING_DIALOG_WAIT_ID))
            ?: device.findObject(By.res(NOT_RESPONDING_DIALOG_CLOSE_ID))
            ?: return
    runCatchingCancellable { dialogButton.click() }
    Thread.sleep(DIALOG_DISMISS_SETTLE_MS)
}

fun grantNotificationPermission() {
    val instrumentation = androidx.test.platform.app.InstrumentationRegistry.getInstrumentation()
    instrumentation.uiAutomation.grantRuntimePermission(
        instrumentation.targetContext.packageName,
        android.Manifest.permission.POST_NOTIFICATIONS,
    )
}

/**
 * 在主线程同步执行 [block]，已身处主线程时直接执行。
 *
 * `Instrumentation.runOnMainSync` 禁止在主线程上调用（抛
 * "This method can not be called from the main application thread"），
 * 而用例体、`@After` 与 `runOnUiThread` 回调都可能已在主线程上——这些调用点
 * 必须直接跑，否则 `@After` 会在清场前抛出，把共享会话的污染整轮留给后继用例。
 * 其异常保持外抛：它只在 activity 缺失这类真实故障上出现，吞掉会把故障
 * 伪装成「桥为 null」或孵化超时。
 */
private fun runOnMainThread(block: () -> Unit) {
    if (Looper.myLooper() == Looper.getMainLooper()) {
        block()
    } else {
        InstrumentationRegistry.getInstrumentation().runOnMainSync(block)
    }
}

fun AndroidComposeTestRule<*, *>.getBridge(): Bridge? {
    var bridge: Bridge? = null
    // v2 createAndroidComposeRule 没有 activityRule 字段（v1 API）：
    // 用 activity 直接进主线程读桥。必须同步等待：runOnUiThread 仅在本线程
    // 即主线程时同步执行，测试线程调用时只投递就立即返回，读到的恒为 null；
    // 桥为 null（会话孵化中）则由调用方重试。
    runOnMainThread { bridge = (activity as MainActivity).runtime.bridge() }
    return bridge
}

/**
 * 等待运行时桥孵化完成并返回。会话创建后桥异步建立，`waitForSession` 只等界面
 * 节点，首次直读必为 null——未等即用会拿到「桥为 null」的假失败。
 */
fun AndroidComposeTestRule<*, *>.awaitBridge(timeoutMs: Long = BRIDGE_READY_TIMEOUT_MS): Bridge {
    UxTestUtils.pollUntilTrue(timeoutMs = timeoutMs, intervalMs = BRIDGE_POLL_INTERVAL_MS) {
        getBridge() != null
    }
    return checkNotNull(getBridge()) { "运行时桥必须就绪（${timeoutMs}ms 未孵化）" }
}

/**
 * 仪器化用例的通用就绪门槛：会话节点就绪 → 原生 Surface 已出像素 → 运行时桥就绪。
 *
 * 三个门槛各有其因，且先后有序：界面节点在 Compose 组合完成时就存在（早于
 * SurfaceView 拿到有效 Surface），桥又晚于 Surface 才孵化。少等一个，像素类用例
 * 量到全零、需要读写会话的用例拿到 null 桥——判红原因与被测行为无关。
 *
 * 各门槛的超时沿用其原函数的默认值（会话与像素各 60s、桥 30s），与调用点原先
 * 逐个调用时一致。
 */
fun AndroidComposeTestRule<*, *>.awaitTerminalReady() {
    waitForSession()
    waitForTerminalPixels()
    awaitBridge()
}

/**
 * 运行时桥（要求已就绪）。
 *
 * 与 [awaitBridge] 的区别是**不等待**：调用点已过就绪门槛（setUp 或用例内显式
 * 等待），此时桥仍为 null 说明会话被换掉或压根没孵化，属断言失败而非可重试状态。
 */
fun AndroidComposeTestRule<*, *>.requireBridge(): Bridge = getBridge() ?: throw AssertionError("运行时桥必须就绪")

/**
 * 泵送事件队列后读全量终端文本。
 *
 * 运行时输出收割由 `pollEvent` 驱动：不泵一次就读，拿到的可能是上一轮的文本
 * （命令回显尚未落到网格）。
 */
fun AndroidComposeTestRule<*, *>.pumpedTerminalText(): String? {
    runCatchingCancellable { NativeBridge.pollEvent() }
    return getBridge()?.getTerminalText()
}

/**
 * 同步地在 UI 线程执行 [block] 并取回结果。
 *
 * 必须用 `runOnMainSync` 而不是 `Activity.runOnUiThread`：后者只是 post，立即返回，
 * 读到的结果恒为空——耗时也就量成了零。
 */
fun <T> onUiThread(block: () -> T): T {
    var result: T? = null
    InstrumentationRegistry.getInstrumentation().runOnMainSync { result = block() }
    @Suppress("UNCHECKED_CAST")
    return result as T
}

/**
 * 输入法是否可见（主线程同步读窗口 inset）。
 *
 * 输入法可见性是**窗口级**状态，故只认窗口 decor 上的一处读数。终端 Surface 另有一份
 * 读数，两处口径一旦分叉，「before 截图必须无键盘」的前提就会自相矛盾，
 * 像素比对随之失去意义。
 */
fun isImeVisible(activity: Activity): Boolean = onUiThread {
    activity.window.decorView.rootWindowInsets?.isVisible(WindowInsets.Type.ime()) == true
}

/**
 * 收起输入法并确认已隐藏。
 *
 * 启动期会自动弹出输入法（`hide-soft-keyboard-on-startup = false`，对齐 termux 上游），
 * 键盘占据屏幕下半部时修饰键栏被抬到屏幕中部：按窗口几何取落点的用例会落在键栏上，
 * 手势根本到不了终端内容。只发一次隐藏指令不够——平台可能在收起动画期间再弹，
 * 故必须等到窗口 inset 里输入法确实不可见。
 *
 * @return true 表示在 [timeoutMs] 内确认已隐藏。
 */
fun hideImeAndConfirm(activity: Activity, timeoutMs: Long = 10_000L): Boolean {
    val hidden =
        UxTestUtils.pollUntilTrue(timeoutMs = timeoutMs, intervalMs = 200) {
            onUiThread {
                val decor = activity.window.decorView
                decor.windowInsetsController?.hide(WindowInsets.Type.ime())
                decor.rootWindowInsets?.isVisible(WindowInsets.Type.ime()) != true
            }
        }
    return hidden != null
}

/** 收起输入法并等到确实收起（超时仍未收起即断言失败）。 */
fun AndroidComposeTestRule<*, *>.hideImeAndAwaitHidden(timeoutMs: Long = 10_000L) {
    assertTrue("输入法必须收起（${timeoutMs}ms 内仍未隐藏）", hideImeAndConfirm(activity, timeoutMs))
}

/** 弹出输入法并确认已显示（与 [hideImeAndAwaitHidden] 对称，供主屏/备用屏对比用例复用）。 */
fun AndroidComposeTestRule<*, *>.showImeAndAwaitShown(timeoutMs: Long = 10_000L) {
    val shown =
        UxTestUtils.pollUntilTrue(timeoutMs = timeoutMs, intervalMs = 200) {
            onUiThread {
                val decor = activity.window.decorView
                val visible = decor.rootWindowInsets?.isVisible(WindowInsets.Type.ime()) == true
                if (!visible) decor.windowInsetsController?.show(WindowInsets.Type.ime())
                visible
            }
        }
    assertTrue("输入法必须弹出（${timeoutMs}ms 内仍未显示）", shown != null)
}

/**
 * 触摸一次让窗口真正拿到焦点，并清掉切换余波的抑制窗口。
 *
 * 失焦时输入法写入会被拒收（有界抑制窗口），故须先拿到焦点再提交文本。
 */
fun tapToFocus(surface: View) {
    val location = IntArray(2)
    onUiThread { surface.getLocationOnScreen(location) }
    injectTap(
        surface,
        (location[0] + surface.width / 2).toFloat(),
        (location[1] + surface.height / 2).toFloat(),
    )
    val focused =
        UxTestUtils.pollUntilTrue(timeoutMs = 5_000, intervalMs = 100) {
            onUiThread { surface.hasWindowFocus() }
        }
    assertNotNull("触摸后窗口仍未获得焦点，输入法写入会被拒收", focused)
}

fun AndroidComposeTestRule<*, *>.openDrawer() {
    waitForIdle()
    val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
    // 安装/重活之后的 ANR 对话框会盖住整个窗口：它存在时点击落不到抽屉键上。
    dismissNotRespondingDialog()
    // 系统权限对话框会遮挡抽屉按钮：存在就点掉，不存在不是错误。
    if (device.hasObject(By.text("Allow")) || device.hasObject(By.text("ALLOW"))) {
        (device.findObject(By.text("Allow")) ?: device.findObject(By.text("ALLOW")))?.click()
    }
    if (!device.wait(Until.hasObject(By.res(DRAWER_BUTTON_TEST_TAG)), DRAWER_BUTTON_TIMEOUT_MS)) {
        fail("会话抽屉按钮未出现，无法继续")
    }
    // 抽屉键本身在键栏上（屏幕底部），软键盘弹起时正好压住它；而 UiDevice 的
    // 点击是**屏幕坐标**，被 IME 挡住时事件落在键盘上，抽屉永远不展开。
    // 引导安装用例实测在此卡满 10 秒（CI 单跑日志只有一行 ComposeTimeout），
    // 故点击前统一收起键盘。
    Espresso.closeSoftKeyboard()
    waitForIdle()
    device.findObject(By.res(DRAWER_BUTTON_TEST_TAG))?.click()
        ?: fail("会话抽屉按钮无法点击")
    waitForIdle()
    // 第一次点击可能正落在 IME 收起动画上（坐标在动画期间仍属键盘）：未展开就重点一次。
    if (!drawerVisible(device, DRAWER_VISIBLE_TIMEOUT_MS / 2)) {
        device.findObject(By.res(DRAWER_BUTTON_TEST_TAG))?.click()
        waitForIdle()
        if (!drawerVisible(device, DRAWER_VISIBLE_TIMEOUT_MS)) {
            fail("会话抽屉点击后 ${DRAWER_VISIBLE_TIMEOUT_MS}ms 内未展开（已重试一次）")
        }
    }
}

/** 抽屉是否已展开；[timeoutMs] 内轮询，超时返回 false（不抛，便于重试）。 */
private fun AndroidComposeTestRule<*, *>.drawerVisible(device: UiDevice, timeoutMs: Long): Boolean =
    UxTestUtils.pollUntilTrue(timeoutMs = timeoutMs, intervalMs = 200) {
        probeAssertion {
            onNodeWithTag("SessionDrawer", useUnmergedTree = true).assertIsDisplayed()
        } || device.hasObject(By.text(appString(R.string.sessions))) || device.hasObject(By.res("SessionDrawer"))
    } != null

/**
 * 关掉抽屉：`SessionDrawer` 是 `ModalNavigationDrawer`，其 `BackHandler` 在展开时
 * 接管返回键。点抽屉外的遮罩会落在终端上（可能触发选择），返回键是唯一无副作用的路。
 *
 * 返回键可能被输入法先吃掉：键盘可见时第一次返回只收起键盘，抽屉原地不动。
 * 故按下后按「抽屉是否仍显示」决定要不要再按——只按一次就断言，抽屉在键盘
 * 可见时永远关不掉（实测预览截图用例稳定卡满 10s）。
 */
fun AndroidComposeTestRule<*, *>.closeDrawer() {
    waitForIdle()
    val deadline = SystemClock.uptimeMillis() + DRAWER_VISIBLE_TIMEOUT_MS
    var presses = 0
    while (SystemClock.uptimeMillis() < deadline && presses < DRAWER_CLOSE_BACK_PRESSES) {
        Espresso.pressBack()
        presses++
        // 每次返回后给动画留时间；抽屉仍在就再按一次（第一次可能只收键盘）。
        val closed =
            UxTestUtils.pollUntilTrue(
                timeoutMs = minOf(DRAWER_CLOSE_SETTLE_MS, deadline - SystemClock.uptimeMillis())
                    .coerceAtLeast(0),
                intervalMs = 100,
            ) {
                !probeAssertion {
                    onNodeWithTag("SessionDrawer", useUnmergedTree = true).assertIsDisplayed()
                }
            }
        if (closed != null) return
    }
    fail("返回键按了 $presses 次仍未关掉抽屉")
}

/** 当前活跃会话 sessionId（主线程同步读）：会话增删断言的共享读口。 */
fun AndroidComposeTestRule<*, *>.activeSessionId(): Long {
    var sessionId = -1L
    runOnMainThread { sessionId = (activity as MainActivity).terminalViewModel.state.value.activeSessionId }
    return sessionId
}

/** 全部会话 sessionId（主线程同步读）：与 [activeSessionId] 同口径，按列表顺序。 */
fun AndroidComposeTestRule<*, *>.sessionIds(): List<Long> {
    var sessionIds = emptyList<Long>()
    runOnMainThread {
        sessionIds =
            (activity as MainActivity).terminalViewModel.state.value.sessions.map { it.sessionId }
    }
    return sessionIds
}

/** 会话总数（主线程同步读）：与 [activeSessionId] 同口径。 */
fun AndroidComposeTestRule<*, *>.sessionCount(): Int {
    var count = -1
    runOnMainThread { count = (activity as MainActivity).terminalViewModel.state.value.sessions.size }
    return count
}

/** 会话在抽屉列表中的位置（0 起）：按 sessionId 定位，避免硬编码“会话 N”文本。 */
fun AndroidComposeTestRule<*, *>.sessionIndex(sessionId: Long): Int {
    var index = -1
    runOnMainThread {
        index =
            (activity as MainActivity).terminalViewModel.state.value.sessions.indexOfFirst { it.sessionId == sessionId }
    }
    return index
}

/**
 * 关掉可能盖住终端的设置浮层，回到终端页面。设置未打开时为空操作。
 *
 * 设置是 `MainActivity` 内的 Compose 浮层：`TerminalScreen(isOverlayVisible=…)`
 * 始终保持组合、其上再盖一层 `SettingsScreen`。于是**只 `openSettings()` 不返回**
 * 的用例会留下两个后果，且都不报错：终端节点仍在语义树里（`assertIsDisplayed`
 * 照样通过），而截图量到的已是设置界面——其后每一个像素用例的断言都在测设置页
 * （实测光标反差与红/绿/蓝像素同时为 0）。这是「本地单跑全绿、整类连跑成片红」
 * 的又一例同类根因。
 */
fun AndroidComposeTestRule<*, *>.closeSettingsOverlay() {
    if (!probeAssertion { onNodeWithTag("SettingsScreen", useUnmergedTree = true).assertIsDisplayed() }) return
    // 设置已取消详情子页：返回按钮一次即退出设置；循环兼容残留旧状态。
    repeat(4) {
        if (!probeAssertion { onNodeWithTag("SettingsScreen", useUnmergedTree = true).assertIsDisplayed() }) {
            return
        }
        if (probeAssertion { onNodeWithTag("SettingsBackButton", useUnmergedTree = true).assertExists() }) {
            onNodeWithTag("SettingsBackButton").performClick()
        } else {
            UiDevice.getInstance(InstrumentationRegistry.getInstrumentation()).pressBack()
        }
        waitForIdle()
    }
    waitUntil(timeoutMillis = 10_000) {
        probeAssertion { onNodeWithTag("TerminalScreen").assertIsDisplayed() }
    }
}

/**
 * 滚动到设置单页中的某个分区（历史测试沿用 `SettingsRow_*` 名称）。
 *
 * 设置已取消总览/详情分页：所有分区在同一 `SettingsLazyColumn` 内纵向排列，
 * 这里按分区锚点滚动到对应位置。
 */
fun AndroidComposeTestRule<*, *>.openSettingsPage(rowTag: String) {
    val sectionTag =
        when (rowTag) {
            "SettingsRow_Appearance" -> "SettingsSection_Appearance"
            "SettingsRow_Theme" -> "SettingsSection_Theme"
            "SettingsRow_Terminal" -> "SettingsSection_Terminal"
            "SettingsRow_Bootstrap" -> "SettingsSection_Bootstrap"
            "SettingsRow_System" -> "SettingsSection_System"
            else -> rowTag
        }
    onNodeWithTag("SettingsLazyColumn", useUnmergedTree = true).performScrollToNode(hasTestTag(sectionTag))
    waitForIdle()
}

fun AndroidComposeTestRule<*, *>.openSettings() {
    // Grant notification permission before probing: the permission dialog overlays
    // the activity and blocks Settings navigation on first run (CI cold start on PlayStore image).
    runCatchingCancellable { grantNotificationPermission() }
    // Also dismiss the system permission dialog if it is still visible (PlayStore image shows
    // Allow/Deny).
    dismissBlockingSystemDialog(UiDevice.getInstance(InstrumentationRegistry.getInstrumentation()))
    // Fast-path: Settings may already be visible (shared activity across cucumber scenarios).
    val settingsAlreadyVisible =
        probeAssertion {
            onNodeWithTag("SettingsScreen", useUnmergedTree = true).assertIsDisplayed()
        }
    if (settingsAlreadyVisible) return
    val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
    if (
        device.hasObject(By.text(appString(R.string.font_family))) ||
        device.hasObject(By.res("SettingsScreen")) ||
        device.hasObject(By.text(appString(R.string.appearance)))
    ) {
        return
    }
    // Try direct Compose click on SettingsButton even when drawer is closed — the drawer content is
    // composed off-screen (ModalNavigationDrawer) and the button is still in the semantics tree.
    val directClickOpened =
        runCatchingCancellable {
            onNodeWithTag("SettingsButton", useUnmergedTree = true).performClick()
            waitForIdle()
            waitForSettingsScreenProbe(8000)
        }
            .getOrDefault(false)
    if (directClickOpened) return
    // 只按本应用 testTag 暴露的 resource id 查找。通用的 desc/text "Settings" 会命中
    // 输入法自身的设置入口，点开后 Gboard 的 SettingsActivity 盖住应用，后续抽屉永远找不到。
    val uiResClickOpened =
        runCatchingCancellable {
            if (device.wait(Until.hasObject(By.res("SettingsButton")), 3000)) {
                device.findObject(By.res("SettingsButton"))?.click()
                waitForIdle()
                waitForSettingsScreenProbe(8000)
            } else {
                false
            }
        }
            .getOrDefault(false)
    if (uiResClickOpened) return
    // Fallback: open drawer explicitly then click Settings. Retry up to 3 times for CI flakiness.
    repeat(3) { attempt ->
        // 对话框可能晚于上面那次清理才弹出（冷启动 CI），之后每一击都打在它身上。
        dismissBlockingSystemDialog(device)
        openDrawer()
        // After drawer is open, try Compose first (most reliable), then UiDevice res/desc/text.
        val composeAfterDrawer =
            runCatchingCancellable {
                onNodeWithTag("SettingsButton", useUnmergedTree = true).performClick()
                waitForIdle()
                waitForSettingsScreenProbe(8000)
            }
                .getOrDefault(false)
        if (composeAfterDrawer) return
        val selector = By.res("SettingsButton")
        val selectorClicked =
            runCatchingCancellable {
                if (device.wait(Until.hasObject(selector), 5000)) {
                    device.findObject(selector)?.click()
                    true
                } else {
                    false
                }
            }
                .getOrDefault(false)
        if (selectorClicked) {
            waitForIdle()
            if (waitForSettingsScreenProbe(8000)) return
            // Also try a second Compose click after UiDevice click (covers scrim race)
            runCatchingCancellable {
                onNodeWithTag("SettingsButton", useUnmergedTree = true).performClick()
                waitForIdle()
                if (waitForSettingsScreenProbe(5000)) return
            }
        }
        if (attempt < 2) Thread.sleep(700)
    }
    // 兜底：冷启动 CI 上设置页可能只是极慢。失败时 MUST 报出「谁挡在前面」——梯子里
    // 每一击的错误都被 runCatchingCancellable 吃掉，只剩一句「Condition still not
    // satisfied after 60000 ms」，看不出是权限对话框挡着还是应用根本没起来。
    dismissBlockingSystemDialog(device)
    try {
        waitForSettingsScreen(timeoutMs = 60_000)
    } catch (error: AssertionError) {
        throw AssertionError("设置页始终未出现（${foregroundReport(device)}）", error)
    }
}

/**
 * 清掉挡在应用之上的系统权限对话框——它吃掉所有点击。返回是否清理过。
 *
 * 冷启动 CI（PlayStore 镜像）上该对话框可能晚于导航开始才弹出，故重试梯子每轮都要
 * 再看一眼，而不是只在入口处清一次。
 */
private fun dismissBlockingSystemDialog(device: UiDevice): Boolean {
    var dismissed = false
    runCatchingCancellable {
        if (device.hasObject(By.text("Allow"))) {
            device.findObject(By.text("Allow"))?.click()
            dismissed = true
        }
        if (device.hasObject(By.text("ALLOW"))) {
            device.findObject(By.text("ALLOW"))?.click()
            dismissed = true
        }
        if (device.hasObject(By.text("Deny"))) {
            // Do not click Deny; just grant via uiAutomation and wait
            Thread.sleep(300)
        }
    }
    return dismissed
}

/** 设置页兜底失败时的定性报告：前台是谁、有没有系统对话框挡着。 */
private fun foregroundReport(device: UiDevice): String {
    val packageName = runCatchingCancellable { device.currentPackageName }.getOrNull() ?: "未知"
    val dialog =
        listOf("Allow", "ALLOW", "Deny").firstOrNull { label ->
            runCatchingCancellable { device.hasObject(By.text(label)) }.getOrDefault(false)
        }
    return "前台包=$packageName，系统对话框=${dialog ?: "无"}"
}

private fun AndroidComposeTestRule<*, *>.waitForSettingsScreenProbe(timeoutMs: Long): Boolean {
    val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
    val deadline = System.currentTimeMillis() + timeoutMs
    while (System.currentTimeMillis() < deadline) {
        val visible =
            probeAssertion {
                onNodeWithTag("SettingsScreen", useUnmergedTree = true).assertIsDisplayed()
            }
        if (visible) return true
        // 只看设置页自己的锚点：Sessions 单独出现说明抽屉还开着，继续等。
        if (
            device.hasObject(By.text(appString(R.string.font_family))) ||
            device.hasObject(By.res("SettingsScreen")) ||
            device.hasObject(By.text(appString(R.string.appearance)))
        ) {
            return true
        }
        Thread.sleep(200)
    }
    return false
}

/** Wait until [SettingsScreen] test-tag is displayed. */
fun AndroidComposeTestRule<*, *>.waitForSettingsScreen(timeoutMs: Long = 60_000) {
    val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
    // CI PlayStore emulator (swiftshader, 2 cores, 1536M) is much slower than local google_apis:
    // 30s still timed out in  (8 failures). Use 60s and poll both Compose tag and
    // UiDevice resource/text so we succeed even when Compose idle is delayed or semantics are merged.
    waitUntil(timeoutMillis = timeoutMs) {
        probeAssertion { onNodeWithTag("SettingsScreen", useUnmergedTree = true).assertIsDisplayed() } ||
            device.hasObject(By.res("SettingsScreen")) ||
            device.hasObject(By.text(appString(R.string.font_family))) ||
            device.hasObject(By.text(appString(R.string.appearance)))
    }
}

// ── 单元格坐标 ───────────────────────────────────────

/**
 * 单元格物理尺寸（px）：桥给的是逻辑值，必须乘光栅缩放——直接当 px 用会小 2~3 倍。
 *
 * 缩放系数须与运行时同口径（`TerminalRuntime.spToPxScale` = 密度 × 系统字体缩放，
 * 亦即推给原生 `setRasterScale` 的值）：渲染的四边形尺寸是 `cell_metrics × raster_scale`
 * （`native/src/render/pass/mod.rs`），只乘密度会在系统字体缩放 ≠ 1 时与渲染相差
 * 一个 fontScale 倍，触摸数学随之错位。
 */
fun terminalCellSizePx(activity: Activity, bridge: Bridge): Pair<Float, Float> {
    val spToPxScale =
        activity.resources.displayMetrics.density * activity.resources.configuration.fontScale
    val (cellWidthSp, cellHeightSp) = bridge.cellSize()
    return Pair(cellWidthSp * spToPxScale, cellHeightSp * spToPxScale)
}

/**
 * 视口内第 [col] 列、第 [row] 行单元格中心的**屏幕**坐标。
 *
 * 屏幕尺寸随设备而变（CI 模拟器 320×640、真机 1080×2400），硬编码坐标在这些尺寸上
 * 直接越界，手势根本没进终端——外部表现是「长按没建选择」「点击没关选择」，与产品无关。
 */
fun terminalCellCenterOnScreen(activity: Activity, bridge: Bridge, col: Int, row: Int): Pair<Int, Int> {
    val (cellWidth, cellHeight) = terminalCellSizePx(activity, bridge)
    val location = IntArray(2)
    findTerminalSurface(activity).getLocationOnScreen(location)
    return (location[0] + (col + 0.5f) * cellWidth).toInt() to
        (location[1] + (row + 0.5f) * cellHeight).toInt()
}

/**
 * 视口列数（表面实际宽度 ÷ 单元格宽度）。网格列数随屏幕宽度变化，依赖固定列数的
 * 用例必须先量出列数：超出即折行，文本查询按整串匹配时恒不成立。
 */
fun terminalGridColumns(activity: Activity, bridge: Bridge): Int {
    val (cellWidth, _) = terminalCellSizePx(activity, bridge)
    return (findTerminalSurface(activity).width / cellWidth).toInt()
}

/** 抽屉边缘手势区宽度（dp），与 `TerminalSurface.onTouchEvent` 的判据同值。 */
private const val DRAWER_EDGE_WIDTH_DP = 32

/**
 * 终端表面**不吃触摸**的最左列号：中心点仍在边缘区内的列一律被丢弃
 * （`TerminalSurface.onTouchEvent` 对 `event.x < 32dp` 直接返回 false，
 * 手势交给抽屉边缘滑动手势）。
 *
 * 必须用本函数而非写死列号：边缘区是 dp 而列是设备相关的
 * （1080×2400@420dpi 时约占前 4 列，320×640@160dpi 时约占前 3 列），
 * 写死的列号在这两种尺寸上会分别落在区内与区外。
 */
fun firstColumnBeyondDrawerEdge(activity: Activity, bridge: Bridge): Int {
    val (cellWidth, _) = terminalCellSizePx(activity, bridge)
    val edgePixels = DRAWER_EDGE_WIDTH_DP * activity.resources.displayMetrics.density
    val columns = terminalGridColumns(activity, bridge)
    var column = 0
    while (column < columns && (column + 0.5f) * cellWidth <= edgePixels) {
        column++
    }
    return column
}

fun injectLongPress(view: View, pointerX: Float, pointerY: Float) {
    val downTimeMillis = SystemClock.uptimeMillis()
    // Must NOT block the main thread — GestureDetector uses a Handler on the
    // main-thread looper.  If we dispatch DOWN then sleep(800) on the main
    // thread the long-press timer message is queued but never processed before
    // ACTION_UP arrives — GestureDetector then cancels the pending long-press
    // and treats the gesture as a tap (the root cause of long-press
    // selection assertions failing in text-selection tests).
    view.post {
        view.dispatchTouchEvent(
            MotionEvent.obtain(downTimeMillis, downTimeMillis, MotionEvent.ACTION_DOWN, pointerX, pointerY, 0),
        )
    }
    // Sleep on the CALLER test thread — the main thread is free to process
    // the GestureDetector long-press handler (~500 ms) and the selection
    // state update before MOVE / UP arrive.
    try {
        Thread.sleep(1200)
    } catch (_: InterruptedException) {
        Thread.currentThread().interrupt()
    }
    view.post {
        view.dispatchTouchEvent(
            MotionEvent.obtain(
                downTimeMillis,
                downTimeMillis + 1200,
                MotionEvent.ACTION_MOVE,
                pointerX + 1f,
                pointerY + 1f,
                0,
            ),
        )
        view.dispatchTouchEvent(
            MotionEvent.obtain(
                downTimeMillis,
                downTimeMillis + 1250,
                MotionEvent.ACTION_UP,
                pointerX + 1f,
                pointerY + 1f,
                0,
            ),
        )
    }
    // Give the main thread time to process MOVE/UP before the caller
    // continues to the "Then" assertion step.
    try {
        Thread.sleep(300)
    } catch (_: InterruptedException) {
        Thread.currentThread().interrupt()
    }
}

// 点击时序（实测根因：DOWN→UP 100ms 恰压在框架 TAP_TIMEOUT 边界上，
// GestureDetector 不认 tap，onSingleTapUp 永不触发；
// 真实触摸 DOWN→UP 约 50ms，取 50ms。）
private const val TAP_DOWN_UP_MILLIS = 50L

fun injectTap(view: View, pointerX: Float, pointerY: Float) {
    val downTimeMillis = SystemClock.uptimeMillis()
    view.post {
        view.dispatchTouchEvent(
            MotionEvent.obtain(downTimeMillis, downTimeMillis, MotionEvent.ACTION_DOWN, pointerX, pointerY, 0),
        )
    }
    try {
        Thread.sleep(TAP_DOWN_UP_MILLIS)
    } catch (_: InterruptedException) {
        Thread.currentThread().interrupt()
    }
    view.post {
        view.dispatchTouchEvent(
            MotionEvent.obtain(
                downTimeMillis,
                downTimeMillis + TAP_DOWN_UP_MILLIS,
                MotionEvent.ACTION_UP,
                pointerX,
                pointerY,
                0,
            ),
        )
    }
}

// ── Selection assertion helpers ─────────────────────

/**
 * 用例收尾：把**共用会话**恢复干净——选区与浮动菜单、滚动偏移、屏幕内容、回滚。
 *
 * `TerminalRuntime` 是 `@Singleton`，`:app:connectedDebugAndroidTest` 全部用例
 * 同进程：选区/菜单/滚动偏移都跨用例存活。不清场的用例会把上千行回滚、悬着的
 * 选区菜单留给后继用例，全量文本查询越过原生 `QUERY_TIMEOUT_MS` 即返回空串，
 * 渲染快照也可能超时——外部表现是与被测行为无关的成片红灯。ED3 后回滚必须真的
 * 归零，不归零就大声失败：静默失效会把污染继续往后传。
 *
 * 光标可见性（DECTCEM）同样跨用例存活，且产品自身从不隐藏光标，故清场时一并
 * 恢复成可见：藏过光标又忘了还原的用例会让后继用例取光标位置恒为 -1（隐藏光标
 * 时 `cursorViewportPacked` 返回 -1），落格与帧内光标判据整段失效。
 */
fun AndroidComposeTestRule<*, *>.cleanUpTerminalState() {
    closeSettingsOverlay()
    // 选区与其浮动菜单同为跨用例存活的状态：不清掉，下一个用例的「全选后必须
    // 出现复制」会对着上一个用例留下的菜单判空——判红原因与全选无关。
    runOnMainThread { (activity as MainActivity).terminalViewModel.clearSelection() }
    val bridge = getBridge() ?: return
    bridge.setScrollOffset(0)
    val reset =
        "\u001B[2J\u001B[3J\u001B[H" + SHOW_CURSOR_SEQUENCE
    if (!bridge.feedTerminal(reset.toByteArray(Charsets.UTF_8))) {
        throw AssertionError("清屏送显失败")
    }
    val cleared =
        UxTestUtils.pollUntilTrue(timeoutMs = 5_000, intervalMs = 100) {
            bridge.scrollbackLength() == 0
        }
    if (cleared == null) {
        throw AssertionError("ED3 必须真的清空回滚（残留 ${bridge.scrollbackLength()} 行）")
    }
}

fun findTerminalSurface(activity: Activity): View {
    val content = activity.findViewById<View>(android.R.id.content) as ViewGroup
    return content.findViewWithTag<View>("TerminalSurfaceView")
        ?: run {
            fun traverse(group: ViewGroup): View? {
                for (index in 0 until group.childCount) {
                    val child = group.getChildAt(index)
                    if (child is android.view.TextureView) return child
                    if (child is ViewGroup) {
                        val result = traverse(child)
                        if (result != null) return result
                    }
                }
                return null
            }
            traverse(content) ?: content
        }
}
