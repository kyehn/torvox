package terminal.emulator

import android.content.Context
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import terminal.emulator.bridge.Bridge
import terminal.emulator.bridge.FontInfo
import terminal.emulator.runtime.LogUtil
import terminal.emulator.runtime.TerminalRuntime
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.settings.SettingsWriteQueue
import terminal.emulator.settings.availableFontFamilies
import terminal.emulator.util.TerminalDispatchers
import java.lang.ref.WeakReference

/**
 * 字体加载、字号/家族设置与字体文件安装。
 *
 * 从 [TerminalViewModel] 拆出：字体三条状态流（可用列表、默认族名、字体信息）
 * 与枚举缓存闩的归属都在此处，视图层经 [availableFonts] 等只读流订阅。
 */
internal class FontManager(
    private val runtime: TerminalRuntime,
    private val settingsRepository: SettingsRepository,
    private val context: Context,
    private val scope: CoroutineScope,
    private val messages: TransientMessageChannel,
    private val writeQueue: SettingsWriteQueue,
) {
    private val _availableFonts = MutableStateFlow<List<String>>(emptyList())

    /** 系统可用字体族（[refreshFontList] 枚举后发布）。 */
    val availableFonts: StateFlow<List<String>> = _availableFonts.asStateFlow()

    private val _defaultFontName = MutableStateFlow("")

    /** 原生当前默认字体族名。 */
    val defaultFontName: StateFlow<String> = _defaultFontName.asStateFlow()

    private val _fontInfo = MutableStateFlow<FontInfo?>(null)

    /** 原生字体信息；null 表示原生尚未上报。 */
    val fontInfo: StateFlow<FontInfo?> = _fontInfo.asStateFlow()

    /** 字体列表是否已枚举过（进程内一次，见 [refreshFontList]）。 */
    @Volatile private var fontListLoaded = false

    /**
     * 从原生发布字体族名与字体信息，两个字段总是同批写入。
     *
     * null 即「原生尚未上报」：设置页据此只显示族名与字号，不伪造单元格尺寸。
     */
    fun publishFontState(bridge: Bridge?) {
        _defaultFontName.value = bridge?.getDefaultFontName().orEmpty()
        _fontInfo.value = bridge?.getFontInfo()
    }

    /**
     * DESIGN 字体选择节：native 应用返回 false 即设置数据错误，
     * 输出日志并清除该设置使会话回落默认。null 表示无会话可验证，不处理。
     */
    private suspend fun clearUnknownFontFamily(requestedFamily: String, applied: Boolean?) {
        if (applied != false) return
        LogUtil.error("FontManager", "Unknown font family, clearing setting: $requestedFamily")
        settingsRepository.clearFontFamily(requestedFamily)
    }

    /**
     * 在途加载的协程句柄。字体列表 UI 可在短时间内多次进入，
     * 若无此门闩每次进入都会再启一个枚举并发跑
     * setExtraFontPaths/listFontFamilies/_fontInfo 写入。
     */
    private var fontLoadJob: Job? = null

    /** 串行化所有字族/字号应用，避免状态发射的重应用与设置提交交叉覆盖。 */
    private val fontApplyMutex = Mutex()

    /**
     * 把用户投放目录注册到 bridge，使其字体在 bridge 上可见
     * （重复注册为空操作）；主/次路径都纳入。
     *
     * 会话启动与字体列表两条路径共用这一份注册逻辑，避免目录集合格一漂移。
     */
    private fun registerUserFontDirs(bridge: Bridge) {
        val fontDirs = termuxFontDirs(context).filter {
            it.isDirectory
        }.map { it.absolutePath }
        if (fontDirs.isNotEmpty()) bridge.setExtraFontPaths(fontDirs)
    }

    /** 在途的已存字体重应用；非空表示合并循环正在跑（见 [applyStoredFontSettings]）。 */
    private var storedFontApplyJob: Job? = null

    /** 合并循环运行期间又收到请求：只记一个待办，循环末尾按最新设置再跑一轮。 */
    private var storedFontApplyPending = false

    /**
     * 上次成功应用的 (bridge, 已存字族)：同一 bridge 上同字族重复应用是纯重复 JNI
     * （含 font.ttf 探测），直接跳过。bridge 用弱引用持有，不延长已关闭会话的寿命；
     * 换 bridge（新会话）或字族变化才真正重应用。失败不记账，下次触发重试。
     */
    private var lastAppliedBridge: WeakReference<Bridge>? = null
    private var lastAppliedFamily: String? = null

    /**
     * 会话启动路径：把已存字族应用到本会话的 bridge（bridge 按会话持有，
     * 每个新会话都要应用一次）。只做应用，不列举——列表是 UI 的事。
     *
     * 调用方只在会话/bridge 变化时触发；此处再做两层合并防重复：
     * 在途期间的多次请求 conflated 成一个待办（每轮都在锁内读最新设置，
     * 故待办跑的恒是最新值，不积压一串过期应用）；同 bridge 同字族已成功
     * 应用过则整轮跳过。
     */
    @Synchronized
    fun applyStoredFontSettings() {
        if (storedFontApplyJob?.isActive == true) {
            storedFontApplyPending = true
            return
        }
        storedFontApplyJob = scope.launch(TerminalDispatchers.inputOutput) {
            while (true) {
                synchronized(this@FontManager) { storedFontApplyPending = false }
                applyStoredFontSettingsOnce()
                // 退出判定与清句柄必须同锁原子完成：请求若落在「判无待办」之后、
                // 协程真正结束之前，只会置 pending 而无人再跑，本次会话变化就丢了。
                val rerun = synchronized(this@FontManager) {
                    if (storedFontApplyPending) {
                        true
                    } else {
                        storedFontApplyJob = null
                        false
                    }
                }
                if (!rerun) break
            }
        }
    }

    private suspend fun applyStoredFontSettingsOnce() {
        fontApplyMutex.withLock {
            val bridge = runtime.bridge()
            if (bridge == null) {
                // 无活动会话：跳过本轮且不记账，下一会话出现时触发方会再请求。
                return@withLock
            }
            // 在锁内读取最新设置：合并待办与设置提交都可能改字族，
            // 锁外读到的旧值会覆盖刚提交的新字族。
            val storedFamily = settingsRepository.fontFamily.first()
            if (lastAppliedBridge?.get() === bridge && lastAppliedFamily == storedFamily) {
                return@withLock
            }
            // 先注册用户投放目录再应用（同 bridge 重复注册在 bridge 内已去重）。
            registerUserFontDirs(bridge)
            val applied = bridge.setFontFamily(resolveEffectiveFontFamily(storedFamily))
            if (applied) {
                lastAppliedBridge = WeakReference(bridge)
                lastAppliedFamily = storedFamily
            }
            clearUnknownFontFamily(storedFamily, applied)
            // 应用后发布实际字体状态：触发方不再另起协程与本轮赛跑读旧值。
            publishFontState(bridge)
        }
    }

    /**
     * 字体列表 UI 路径：枚举并发布可用列表、默认字体名与字体信息。
     * 只在字体列表实际显示时调用（设置页打开字体选择对话框那一刻），
     * 不由会话状态发射触发。
     *
     * 进程内只跑一轮（DESIGN：字体列表被缓存直到应用关闭）：`fonts.xml` 与用户
     * 投放目录在进程存活期间不会变，重跑只会反复走一遍 JNI 列举与目录注册。
     *
     * 整方法同步，使 guard 与 launch 原子：否则两个并发调用会都通过
     * `fontLoadJob?.isActive` 检查，各自派发一个 job，前一个 job 被字段
     * 指向后不再可达却仍在运行——重复列举与重复注册。
     */
    @Synchronized
    fun refreshFontList() {
        // 并发闩只管「别并发起多轮」；缓存闩只在**真的枚举完成**后置位——
        // 提前置位会让「会话尚未就绪」这一次早退把整进程都锁成空列表，
        // 之后再点开选择框也不再重试。
        if (fontListLoaded || fontLoadJob?.isActive == true) return
        // 旧 job 已非活跃（guard 为真即早退）；置空让孤儿不再持有字段，cancel 为保险。
        fontLoadJob?.cancel()
        fontLoadJob = scope.launch(TerminalDispatchers.inputOutput) {
            try {
                val bridge = runtime.bridge()
                if (bridge == null) {
                    // 会话已登记但 bridge 尚未就绪（spawn 前的瞬间）：跳过本轮。
                    // _availableFonts 仍为空，直接交给 availableFontFamilies
                    // 会因空列表抛致命异常，把「还没准备好」变成「进程崩溃」。
                    return@launch
                }
                // 先注册用户投放目录再列举，使其字体家族即使在早于
                // Runtime.start() 完成时也被纳入。
                registerUserFontDirs(bridge)
                val allFonts =
                    availableFontFamilies(
                        bridge.listFontFamilies().orEmpty(),
                    )
                _availableFonts.value = allFonts
                fontListLoaded = true
                // 空即「原生未上报」，不得改用列表首项冒充：DESIGN 要求主字体为空时
                // 取 fonts.xml 的 monospace 家族，列表首项是字体库枚举顺序，与之无关。
                // 显示侧本就对空值有回落（FontFamilySelectors 取列表首项仅作标签）。
                publishFontState(bridge)
            } catch (cancelled: CancellationException) {
                // 取消是协作式终止，不是「字体列表加载失败」：不得记错误日志，
                // 更不得把它当成加载失败继续往下走。
                throw cancelled
            } catch (fatal: IllegalStateException) {
                // 系统 fonts.xml 缺失或不可解析：按 DESIGN 记录日志并崩溃退出，
                // 不得静默回退为空列表。
                LogUtil.error("FontManager", "Fatal: system fonts.xml unreadable", fatal)
                throw fatal
            } catch (exception: Exception) {
                LogUtil.error("FontManager", "Failed to load font list", exception)
                throw exception
            }
        }
    }

    /**
     * 轻量的拖动预览：把字号应用到原生管线并刷新单元格度量，
     * 但不写设置、不重排网格。开销足够低，可每个拖动步都运行；
     * 松手手势经 [setFontSize] 提交。
     */
    fun setFontSizeInPlacePreview(size: Float) {
        runtime.setFontSizePreview(size)
    }

    /**
     * 提交一次字号变更：落盘、原生应用与字体状态发布整条链串行执行。
     *
     * 家族与字号共用同一条 [SettingsWriteQueue]：快速拖动滑块会连续提交多个字号，
     * 并发执行时原生 `setFontSizeInPlace` 的调用乱序交错（实测一次拖动中值从 96
     * 跳到 280）并在序列中途重排网格——即布局错乱的反馈来源。队列还保证落盘顺序
     * 与用户的操作顺序一致：互斥锁只保证不并发，锁的授予顺序是协程到达锁的顺序，
     * 不是用户提交变更的顺序。
     */
    fun setFontSize(size: Float) {
        writeQueue.submit {
            fontApplyMutex.withLock {
                settingsRepository.setFontSize(size)
                runtime.applyFontSettings()
            }
            publishFontState(runtime.bridge())
        }
    }

    /** 提交一次字体家族变更：与字号共用同一条队列，故两者不会交错。 */
    fun setFontFamily(family: String) {
        writeQueue.submit {
            try {
                LogUtil.debug("FontManager", "Setting font family: $family")
                val applied =
                    fontApplyMutex.withLock {
                        settingsRepository.setFontFamily(family)
                        val result = runtime.applyFontSettings()
                        clearUnknownFontFamily(family, result)
                        publishFontState(runtime.bridge())
                        result
                    }
                LogUtil.debug("FontManager", "Font applied: ${_defaultFontName.value}")
                val message =
                    if (applied == false) {
                        context.getString(R.string.font_apply_failed, family)
                    } else {
                        context.getString(R.string.font_applied, _defaultFontName.value)
                    }
                messages.send(message)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (exception: Exception) {
                LogUtil.error("FontManager", "setFontFamily failed for $family", exception)
                messages.send(
                    context.getString(R.string.font_apply_failed, exception.message ?: ""),
                )
            }
        }
    }
}
