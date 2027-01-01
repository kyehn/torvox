package terminal.emulator.settings

import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.floatPreferencesKey
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import terminal.emulator.runtime.LogLevel
import terminal.emulator.runtime.LogUtil
import terminal.emulator.runtime.ThemeRepository
import terminal.emulator.theme.AppThemeMode
import terminal.emulator.theme.TerminalThemeMode
import terminal.emulator.util.TerminalDispatchers
import java.io.IOException
import java.util.concurrent.atomic.AtomicLong
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.math.floor
import kotlin.math.roundToInt

private const val TAG = "SettingsRepository"

/** 一条具名 Shell 启动入口：名称用于列表与长按菜单，命令行原样交给 shell 解析。 */
@Serializable
data class ShellEntry(val name: String, val command: String)

@Singleton
class SettingsRepository
@Inject
constructor(
    private val provider: SettingsDataStoreProvider,
    private val writeQueue: SettingsWriteQueue,
) {
    private object Keys {
        val FONT_SIZE = floatPreferencesKey("font_size")
        val FONT_FAMILY = stringPreferencesKey("font_family")
        val THEME_NAME = stringPreferencesKey("theme_name")
        val DAY_THEME_NAME = stringPreferencesKey("day_theme_name")
        val NIGHT_THEME_NAME = stringPreferencesKey("night_theme_name")
        val THEME_MODE = stringPreferencesKey("theme_mode")
        val SHELL = stringPreferencesKey("shell")
        val SHELL_ACTIVE_NAME = stringPreferencesKey("shell_active_name")
        val SHELL_ENTRIES = stringPreferencesKey("shell_entries")
        val APP_THEME_MODE = stringPreferencesKey("app_theme_mode")
        val BOOTSTRAP_URL = stringPreferencesKey("bootstrap_url")
        val LOG_LEVEL = intPreferencesKey("log_level")
        val KITTY_REMOTE_CONTROL = booleanPreferencesKey("kitty_remote_control")
        val OSC133_SEMANTIC_PROMPT = booleanPreferencesKey("osc133_semantic_prompt")
        val OSC133_PREVIOUS_BUTTON = booleanPreferencesKey("osc133_previous_button")
        val OSC133_NEXT_BUTTON = booleanPreferencesKey("osc133_next_button")
        val OSC133_BACK_TO_BOTTOM_BUTTON = booleanPreferencesKey("osc133_back_to_bottom_button")
    }

    companion object {
        /** 默认夜间主题：单源在 Rust 侧，不在 Kotlin 侧另存名字面量。 */
        private fun defaultTheme(): String = ThemeRepository.defaultDarkName()

        /** 默认日间主题：单源在 Rust 侧。 */
        private fun defaultDayTheme(): String = ThemeRepository.defaultLightName()

        const val DEFAULT_FOLLOW_SYSTEM = AppThemeMode.FOLLOW_SYSTEM
        const val DEFAULT_THEME_MODE = TerminalThemeMode.FIXED

        /** 自由文本落盘的防抖窗口：每次写入都是完整文件重写。 */
        internal const val DEBOUNCE_MILLIS = 300L

        /** Shell 启动入口默认空（DESIGN.md 设置节「未设置时为空」），空即走默认回退链。 */
        const val DEFAULT_SHELL = ""

        /**
         * 「在宽 [screenWidthDp] 的屏幕上显示 [columns] 列所需的字号（sp）」。
         *
         * 单一来源：自适应默认字号（[defaultFontSizeFor] 按
         * [DEFAULT_FONT_COLUMNS_TARGET] 列）与可用性上界（按 [MIN_USABLE_COLUMNS] 列）
         * 是同一件事的两种问法，故共用本比例而不各写一式。
         *
         * 在 dp 空间度量：列数 = 屏宽 dp ÷ (字号 sp × 0.6)（密度与 fontScale 在分子
         * 分母相约），故只需屏宽，不需要另传密度。
         */
        private fun fontSizeForColumns(screenWidthDp: Float, columns: Int): Float =
            screenWidthDp / (columns * MONOSPACE_CHAR_ASPECT)

        /**
         * 首次启动的按设备自适应字号（sp）：全新安装得到的尺寸能显示约
         * [DEFAULT_FONT_COLUMNS_TARGET] 个可见列（等宽字形约 0.6em 宽：sp = widthDp / (0.6 * target)），
         * 并钳位到 [ADAPTIVE_DEFAULT_MIN_SP, ADAPTIVE_DEFAULT_MAX_SP]。
         * 该区间约束的是「自适应算出的默认值落在哪」，与用户可选的
         * [FONT_SIZE_MIN_SP]..[fontSizeMaxSp] 是两件事：此处的下限使小屏手机
         * 的初始字号不低于可读范围，上限使超大屏不会一启动就只有几列字。
         * 已在同一模拟器上与真 termux 0.118.3 标定（1080x2400@420dpi）：
         * termux 字形带 27px / 字距 ~21.2px / ~51 列，本应用 27px / 21.8px / ~49 列
         * ——在 ±10% 容差内，无需再改。
         */
        fun defaultFontSizeFor(screenWidthDp: Float): Float =
            fontSizeForColumns(screenWidthDp, DEFAULT_FONT_COLUMNS_TARGET.toInt())
                .coerceIn(ADAPTIVE_DEFAULT_MIN_SP, ADAPTIVE_DEFAULT_MAX_SP)

        private const val DEFAULT_FONT_COLUMNS_TARGET = 52f

        /**
         * 等宽字形的宽高 em 比（列方向的宽 ÷ em）：字形宽约 0.6em。
         *
         * 单一来源：自适应默认字号按屏宽推算列数（[defaultFontSizeFor]）。
         * 运行期不再按显示尺寸推导 Surface 像素下界（分屏与自由窗口是合法的小窗口），
         * 故此比例只此一处使用。
         */
        const val MONOSPACE_CHAR_ASPECT = 0.6f

        /** 自适应默认值的下限/上限，与用户可选范围无关（见 [defaultFontSizeFor]）。 */
        const val ADAPTIVE_DEFAULT_MIN_SP = 14f
        const val ADAPTIVE_DEFAULT_MAX_SP = 24f

        /**
         * 用户可选的字号范围与精度：DESIGN.md 设置节字体大小项规定
         * 「调节条与捏合缩放的精度和范围应当一致，精度 1 sp」，而下限与像素上限
         * 取自 Termux 的 `TermuxAppSharedPreferences.getDefaultFontSizes`：下限 4dip；
         * 上限写作 256**像素**而非 sp，故换算需除以 sp→px 系数。
         *
         * 步长取 1 而非 Termux 的偶数默认值 12dip 所暗示的 2：规范要求的是精度，
         * 不是「与 Termux 的默认值同为偶数」。上限与下限仍按 Termux 的真值换算。
         *
         * 这是用户可选区间的**唯一**定义处。此前另有一份与原生
         * `setFontSizeInPlace` 守卫（`4.0..=100.0`）重复的 `NATIVE_FONT_SIZE_MAX_SP`，
         * 两份常量一旦漂移，调节条上界就与原生实际接受的区间脱节，而原生对超限值
         * 是静默丢弃——用户看到的正是「设置条范围和实际可设置范围不一致」。
         * 原生侧的上界改由图集边长推导（`native/src/android/ffi.rs::font_size_cap_sp`，
         * `FontPipeline::get_raster_scale` 提供系数），不再有第二份魔数；下界则由本处的
         * [FONT_SIZE_MIN_SP] 独占，原生不重复表达。
         */
        const val FONT_SIZE_MIN_SP = 4f
        const val FONT_SIZE_MAX_PX = 256f
        const val FONT_SIZE_STEP_SP = 1f

        /**
         * 调节条能拖到的最大字号仍须容纳得下一行可用输出：低于这个列数，
         * 连一条常见命令（`ls -la /usr/local/bin` 21 列、
         * `systemctl status nginx` 21 列）都放不下，终端失去可用性。
         * 这是**语义**下限而不是魔法数：取「命令放不下」这个事实作为边界。
         */
        const val MIN_USABLE_COLUMNS = 20

        /**
         * 调节条上界（sp）：两个约束取紧者，按步长向下取整使每一档恰好相差
         * [FONT_SIZE_STEP_SP]。
         *
         * ① Termux 的像素上限（[FONT_SIZE_MAX_PX]）按完整系数换算——DESIGN 要求
         *    参考 Termux，而它给出的上限是**像素**。
         * ② 「至少放得下 [MIN_USABLE_COLUMNS] 列」——按 [fontSizeForColumns] 的同一
         *    比例反推。与自适应默认字号共用同一个列↔字号比例，于是「默认字号能显示
         *    多少列」与「最大字号至少能显示多少列」恒为同一条事实，不会分别漂移。
         *
         * 为什么必须有②：①单独存在时，低密度设备的上界会推到 256sp 量级——等宽
         * 字形 0.6em 宽，256sp 的单元格宽逾 150px，一屏只剩 3 列。Slider 一路拖到底
         * 得到的正是这种不可用状态，用户反馈即「设置条范围过大、与实际可用范围不一致」。
         * ①仍是必要的：高密度或大屏设备上②往往比①宽松，Termux 的像素上限此时是更紧的那条。
         *
         * @param spToPxScale sp→像素的完整系数（显示密度 × 系统字体缩放，见
         *   [terminal.emulator.runtime.TerminalRuntime.spToPxScale]）。必须用完整系数而非仅密度：字形实际
         *   光栅尺度即 `sp * spToPxScale`，只用密度会在系统「字体大小」大于 1 时
         *   放行超出 Termux 像素上限的字号（实测 fontScale=1.3 时 96sp 实际
         *   327px > 256px）。
         * @param screenWidthDp 屏幕宽（dp），与 [defaultFontSizeFor] 读同一个值，
         *   使两条边界对同一设备给出一致的列数口径。
         */
        fun fontSizeMaxSp(spToPxScale: Float, screenWidthDp: Float): Float {
            val termuxCeiling =
                floor(FONT_SIZE_MAX_PX / spToPxScale / FONT_SIZE_STEP_SP)
                    .times(FONT_SIZE_STEP_SP)
            val usableCeiling =
                floor(
                    fontSizeForColumns(screenWidthDp, MIN_USABLE_COLUMNS) / FONT_SIZE_STEP_SP,
                ).times(FONT_SIZE_STEP_SP)
            // 自适应默认值必须恒在可选区间内：窄屏上列数上界可能低于
            // ADAPTIVE_DEFAULT_MIN_SP（设这个下限正是为了让小屏初始仍可读），
            // 此时调节条给不出默认字号——那是同一类「范围与实际可设范围不一致」，
            // 只是换到了另一端。默认值优先，列数上界让位。
            return minOf(termuxCeiling, usableCeiling)
                .coerceAtLeast(defaultFontSizeFor(screenWidthDp))
                .coerceAtLeast(FONT_SIZE_MIN_SP + FONT_SIZE_STEP_SP)
        }

        /** 上界内的最大档位序号；上界本身不在档位网格时向下取整。 */
        private fun fontSizeMaxSteps(spToPxScale: Float, screenWidthDp: Float): Int = floor(
            (fontSizeMaxSp(spToPxScale, screenWidthDp) - FONT_SIZE_MIN_SP) / FONT_SIZE_STEP_SP,
        ).toInt()

        /** 调节条终点（sp），恒落在 [FONT_SIZE_MIN_SP] 起的档位网格上且不越过 [fontSizeMaxSp]。 */
        fun fontSizeRangeMaxSp(spToPxScale: Float, screenWidthDp: Float): Float =
            FONT_SIZE_MIN_SP + fontSizeMaxSteps(spToPxScale, screenWidthDp) * FONT_SIZE_STEP_SP

        /**
         * 调节条档数（Material `steps` 语义：两端点之间的中间档数）。
         * 档位网格与 [fontSizeRangeMaxSp] 同源，故不会出现半档。
         */
        fun fontSizeRangeSteps(spToPxScale: Float, screenWidthDp: Float): Int =
            fontSizeMaxSteps(spToPxScale, screenWidthDp) - 1

        /**
         * 把任意字号收敛到**本机当前的可设档位**：调节条、捏合预览、落盘值与设置页展示
         * 都经这一处，四者永远对同一集合给出一致结果。
         *
         * 可设档位 = 区间 [FONT_SIZE_MIN_SP]..[fontSizeMaxSp] 与「[FONT_SIZE_MIN_SP]
         * 起、每档 [FONT_SIZE_STEP_SP] 的网格」的交集：区间外的值收敛到区间端点，
         * 区间内的**非档位**值收敛到最近的档位。
         *
         * 必须存在有两个原因：
         *
         * ① 区间本身随设备变化：宽屏存下的 96sp 旋转到 360dp 竖屏后上界只剩
         *    30sp，分屏、改系统字体缩放同理。Slider 对越界值只钳拇指不钳读数（拇指停在
         *    轨末，读数仍打印原值），而首次触摸会按指针位置换算出区间端点写回——用户只是
         *    看了一眼设置，值就被悄悄改掉。
         * ② 档位网格是调节条能给出的**全部**取值：非档位值（如捏合未取整时给出的
         *    17.6sp）一旦落盘，滑块读数按整数打印（显示「18 SP」）而实际渲染与落盘的
         *    是 17.6sp，展示与生效分家；拇指停在非档位位置，用户只是触碰一次滑块，
         *    控件按指针位置换算出的档位值就被写回，用户字号被静默改动。
         *
         * 收敛后的值才是实际渲染的值（原生同样按此区间钳位），故展示与生效从此同源。
         * 取整不得越过上界：上界本身不是档位时，结果取不高于上界的档位。
         */
        fun clampFontSize(sp: Float, spToPxScale: Float, screenWidthDp: Float): Float {
            val clamped = sp.coerceIn(FONT_SIZE_MIN_SP, fontSizeMaxSp(spToPxScale, screenWidthDp))
            val steps = ((clamped - FONT_SIZE_MIN_SP) / FONT_SIZE_STEP_SP)
                .roundToInt()
                .coerceAtMost(fontSizeMaxSteps(spToPxScale, screenWidthDp))
            return FONT_SIZE_MIN_SP + steps * FONT_SIZE_STEP_SP
        }
    }

    /**
     * 本机当前的缺省字号（sp）：按 [SettingsDataStoreProvider.screenWidthDp] 自适应。
     *
     * 公开而非私有，是为了让「流建立前的初始快照」（`TerminalViewModel.settings` 的
     * `stateIn` 初值）与「原生尚未应用字号时的回落值」（`TerminalRuntime.appliedFontSizeSp`）
     * 都取自这里，而不是各自再调一次 [defaultFontSizeFor] 并自带一份屏宽来源。
     */
    val defaultFontSize: Float
        get() = defaultFontSizeFor(provider.screenWidthDp)

    /**
     * 全部持久化设置的单一合并快照，由一次 DataStore 读取派生。UI 订阅这一条流，
     * 而非 13 条并行的按字段管线。字段流（[appThemeMode] 等）都从它派生。
     *
     * 默认参数只放**纯 Kotlin 常量**：[fontSize] 与三个主题名没有默认值，因为它们的
     * 真实缺省值要么随设备宽度变化（[defaultFontSize]），要么来自原生主题目录（JNI）。
     * 给它们写常量默认值会让 `SettingsState(...)` 造出的快照谎报（窄屏上把 24sp 报成
     * 14sp、把未知主题名当成用户选择），而把 `defaultTheme()` 写进默认参数更糟：
     * Kotlin 在**构造时**求值默认参数，于是每读一次设置都强制加载一次原生库——纯 JVM
     * 测试直接 UnsatisfiedLinkError，真机上也白调两次 JNI。缺省主题名因而只在
     * [settings] 的 elvis 右侧求值，即真正缺键时才取。
     */
    data class SettingsState(
        val appThemeMode: String = DEFAULT_FOLLOW_SYSTEM,
        /** 见类注释：无默认值，必须来自 [settings] 流（或 [defaultFontSize]）。 */
        val fontSize: Float,
        val fontFamily: String = "",
        /** 见类注释：缺省值由 [settings] 按需从原生主题目录取。 */
        val themeName: String,
        val dayThemeName: String,
        val nightThemeName: String,
        val themeMode: String = DEFAULT_THEME_MODE,
        val shell: String = DEFAULT_SHELL,
        /** 激活入口的名称；与命令行分开存，避免两条同名不同内容的入口同时显示激活。 */
        val activeShellName: String = "",
        /** 具名启动入口列表；默认空，详见 [ShellEntry]。 */
        val shellEntries: List<ShellEntry> = emptyList(),
        val bootstrapUrl: String = "",
        /** 日志等级，见 `terminal.emulator.runtime.LogLevel`。 */
        val logLevel: Int = LogLevel.DEFAULT.ordinal,
        /** kitty Remote Control 开关，默认关闭。 */
        val kittyRemoteControl: Boolean = false,
        /** OSC 133 语义提示开关，默认关闭；仅在新会话创建时读取。 */
        val osc133SemanticPrompt: Boolean = false,
        /** 上一条/下一条/回到底部跳转按钮的独立开关；只在有标记且上滑时生效。 */
        val osc133PreviousButton: Boolean = false,
        val osc133NextButton: Boolean = false,
        val osc133BackToBottomButton: Boolean = false,
    )

    val settings: Flow<SettingsState> =
        provider.dataStore.data.map { prefs ->
            SettingsState(
                appThemeMode = AppThemeMode.normalize(prefs[Keys.APP_THEME_MODE] ?: DEFAULT_FOLLOW_SYSTEM),
                fontSize = prefs[Keys.FONT_SIZE] ?: defaultFontSize,
                fontFamily = prefs[Keys.FONT_FAMILY] ?: "",
                // 只有真正缺键时才查原生主题目录（elvis 右侧惰性求值）。
                themeName = prefs[Keys.THEME_NAME] ?: defaultTheme(),
                dayThemeName = prefs[Keys.DAY_THEME_NAME] ?: defaultDayTheme(),
                nightThemeName = prefs[Keys.NIGHT_THEME_NAME] ?: defaultTheme(),
                themeMode = TerminalThemeMode.normalize(prefs[Keys.THEME_MODE] ?: DEFAULT_THEME_MODE),
                shell = prefs[Keys.SHELL] ?: DEFAULT_SHELL,
                activeShellName = prefs[Keys.SHELL_ACTIVE_NAME] ?: "",
                shellEntries = decodeShellEntries(prefs[Keys.SHELL_ENTRIES]) {
                    provider.dataStore.edit { it.remove(Keys.SHELL_ENTRIES) }
                },
                bootstrapUrl = prefs[Keys.BOOTSTRAP_URL] ?: "",
                logLevel = LogLevel.fromOrdinal(prefs[Keys.LOG_LEVEL] ?: LogLevel.DEFAULT.ordinal).ordinal,
                kittyRemoteControl = prefs[Keys.KITTY_REMOTE_CONTROL] ?: false,
                osc133SemanticPrompt = prefs[Keys.OSC133_SEMANTIC_PROMPT] ?: false,
                osc133PreviousButton = prefs[Keys.OSC133_PREVIOUS_BUTTON] ?: false,
                osc133NextButton = prefs[Keys.OSC133_NEXT_BUTTON] ?: false,
                osc133BackToBottomButton = prefs[Keys.OSC133_BACK_TO_BOTTOM_BUTTON] ?: false,
            )
        }

    // 逐字段视图都从同一快照派生：字段默认值不再各写一份。
    val appThemeMode: Flow<String> = settings.map { it.appThemeMode }

    val fontSize: Flow<Float> = settings.map { it.fontSize }

    /**
     * 用户是否已显式选定字号；全新安装时为 false。
     *
     * 不能用「当前字号是否等于默认值」判断：用户完全可能正好选了默认值。
     */
    val fontSizeExplicitlySet: Flow<Boolean> = provider.dataStore.data.map { it[Keys.FONT_SIZE] != null }

    val fontFamily: Flow<String> = settings.map { it.fontFamily }

    val themeName: Flow<String> = settings.map { it.themeName }

    val dayThemeName: Flow<String> = settings.map { it.dayThemeName }

    val nightThemeName: Flow<String> = settings.map { it.nightThemeName }

    val themeMode: Flow<String> = settings.map { it.themeMode }

    val shell: Flow<String> = settings.map { it.shell }

    val bootstrapUrl: Flow<String> = settings.map { it.bootstrapUrl }

    /**
     * 日志等级（`LogLevel` 的序号）。
     *
     * 去重：设置项的任意写入都会让 `settings` 重新发射，若不过滤，改字号等无关操作
     * 也会把同一等级重新应用到两侧并逐次记日志。
     */
    val logLevel: Flow<Int> = settings.map { it.logLevel }.distinctUntilChanged()

    /** kitty Remote Control 开关；关闭时应用不监听 socket，会话环境也不带 `KITTY_*`。 */
    val kittyRemoteControl: Flow<Boolean> = settings.map { it.kittyRemoteControl }.distinctUntilChanged()

    /** OSC 133 语义提示开关；新会话创建时读取，关闭时不做语义查询也不展示相关 UI。 */
    val osc133SemanticPrompt: Flow<Boolean> = settings.map { it.osc133SemanticPrompt }.distinctUntilChanged()

    suspend fun setFontSize(size: Float) = put(Keys.FONT_SIZE, size)

    /**
     * 首次启动时持久化按设备自适应的默认字号，使全新安装在用户触碰字号滑块前
     * 就渲染出可读的网格。用户已显式选过字号后为空操作。
     */
    suspend fun applyFirstLaunchDefaultFontSize(screenWidthDp: Float) {
        // 用户已选过字号则完全跳过写事务。
        if (fontSizeExplicitlySet.first()) return
        provider.dataStore.edit { prefs ->
            if (prefs[Keys.FONT_SIZE] == null) {
                prefs[Keys.FONT_SIZE] = defaultFontSizeFor(screenWidthDp.coerceAtLeast(0f))
            }
        }
    }

    suspend fun setFontFamily(family: String) = put(Keys.FONT_FAMILY, family)

    /**
     * 清除无效的字体族设置（DESIGN 字体选择节：设置数据错误 → 清除设置数据）。
     *
     * 只在存储值仍等于 [expected] 时才删。清除的依据是「读到的那份快照」，快照可能
     * 已经过时：会话启动路径读到无效族、原生拒绝它之后，用户已在设置页选了别的族并
     * 落盘。DataStore 的写事务按到达顺序提交，无条件删除若落在用户写入之后，就会把
     * 用户的新选择一并抹掉，且没有任何提示。条件删除把纠正与被纠正的那个值绑在一起：
     * 值已经变了，就不再是同一个错误。
     */
    suspend fun clearFontFamily(expected: String) {
        provider.dataStore.edit { prefs ->
            if (prefs[Keys.FONT_FAMILY] == expected) prefs.remove(Keys.FONT_FAMILY)
        }
    }

    suspend fun setThemeName(name: String) = put(Keys.THEME_NAME, name)

    suspend fun setDayThemeName(name: String) = put(Keys.DAY_THEME_NAME, name)

    suspend fun setNightThemeName(name: String) = put(Keys.NIGHT_THEME_NAME, name)

    /**
     * 清除存有未知主题名的键（DESIGN 主题节：设置错误重置应用数据）。
     * 只删存错值的那个键，其余主题设置保持不变。
     */
    suspend fun clearUnknownThemeNames(unknown: Set<String>) {
        provider.dataStore.edit { prefs ->
            if (unknown.contains(prefs[Keys.THEME_NAME])) prefs.remove(Keys.THEME_NAME)
            if (unknown.contains(prefs[Keys.DAY_THEME_NAME])) prefs.remove(Keys.DAY_THEME_NAME)
            if (unknown.contains(prefs[Keys.NIGHT_THEME_NAME])) prefs.remove(Keys.NIGHT_THEME_NAME)
        }
    }

    /**
     * 清空全部设置项。
     *
     * 只删文件不够：DataStore 单例在进程内缓存着已读入的状态，外部删掉
     * `preferences_pb` 之后它仍按旧值对外供给，下一次写入还会把旧值整份写回——
     * 「已清除」的提示成了假话。故清除必须先经 DataStore 本身把内容清空，
     * 让内存态与文件态同时归零。
     */
    suspend fun clearAllSettings() {
        provider.dataStore.edit { it.clear() }
    }

    suspend fun setThemeMode(mode: String) = put(Keys.THEME_MODE, mode)

    suspend fun setAppThemeMode(mode: String) = put(Keys.APP_THEME_MODE, mode)

    /** 直接写命令行（无具名入口）时不再有激活条目。 */
    suspend fun setShell(shell: String) {
        provider.dataStore.edit { prefs ->
            prefs[Keys.SHELL] = shell
            prefs.remove(Keys.SHELL_ACTIVE_NAME)
        }
    }

    /**
     * 非法设置数据按「没有条目」处理，并清除损坏项：设置数据错误 → 清除设置数据，
     * 不得让坏数据持续占据存储。读取路径经 [onCorrupt] 在同一事件内清除存储；
     * 写入路径直接清理待提交的 `MutablePreferences`。
     */
    private suspend fun decodeShellEntries(raw: String?, onCorrupt: suspend () -> Unit = {}): List<ShellEntry> {
        if (raw.isNullOrEmpty()) return emptyList()
        val decoded =
            try {
                Json.decodeFromString<List<ShellEntry>>(raw)
            } catch (exception: IllegalArgumentException) {
                LogUtil.warn(TAG, "Shell 入口数据损坏: ${exception.javaClass.simpleName}")
                onCorrupt()
                emptyList()
            }
        return decoded.filter { it.name.isNotBlank() }
    }

    /** 按名称保存条目；同名即更新，故列表中的名称始终唯一。首个条目自动激活。 */
    suspend fun saveShellEntry(entry: ShellEntry) {
        require(entry.name.isNotBlank()) { "Shell entry name must not be blank" }
        provider.dataStore.edit { prefs ->
            val entries = decodeShellEntries(prefs[Keys.SHELL_ENTRIES]) { prefs.remove(Keys.SHELL_ENTRIES) }
            val updated = if (entries.any { it.name == entry.name }) {
                entries.map { if (it.name == entry.name) entry else it }
            } else {
                entries + entry
            }
            prefs[Keys.SHELL_ENTRIES] = Json.encodeToString(updated)
            if (prefs[Keys.SHELL_ACTIVE_NAME].isNullOrEmpty()) {
                prefs[Keys.SHELL_ACTIVE_NAME] = entry.name
                prefs[Keys.SHELL] = entry.command
            } else if (prefs[Keys.SHELL_ACTIVE_NAME] == entry.name) {
                // 更新激活项的命令行时命令必须同步，否则界面显示新值、会话仍用旧值。
                prefs[Keys.SHELL] = entry.command
            }
        }
    }

    /** 删除条目；被删除的是当前激活项时清空激活命令，走默认启动入口链。 */
    suspend fun removeShellEntry(name: String) {
        provider.dataStore.edit { prefs ->
            prefs[Keys.SHELL_ENTRIES] = Json.encodeToString(
                decodeShellEntries(prefs[Keys.SHELL_ENTRIES]) { prefs.remove(Keys.SHELL_ENTRIES) }.filterNot {
                    it.name ==
                        name
                },
            )
            if (prefs[Keys.SHELL_ACTIVE_NAME] == name) {
                prefs.remove(Keys.SHELL_ACTIVE_NAME)
                prefs[Keys.SHELL] = DEFAULT_SHELL
            }
        }
    }

    /** 激活具名条目；激活只改命令，不改条目列表。 */
    suspend fun activateShellEntry(name: String) {
        // 读取与写入放在同一事务里：先读后写会让条目在两步之间被删除时，
        // 激活名指向一个已不存在的条目。
        provider.dataStore.edit { prefs ->
            val entry =
                decodeShellEntries(prefs[Keys.SHELL_ENTRIES]) { prefs.remove(Keys.SHELL_ENTRIES) }.firstOrNull {
                    it.name ==
                        name
                }
                    ?: throw IllegalArgumentException("Unknown shell entry: $name")
            prefs[Keys.SHELL] = entry.command
            prefs[Keys.SHELL_ACTIVE_NAME] = entry.name
        }
    }

    /** 设置日志等级（`LogLevel` 的序号）。 */
    suspend fun setLogLevel(level: Int) = put(Keys.LOG_LEVEL, level)

    /** 设置 kitty Remote Control 开关。 */
    suspend fun setKittyRemoteControl(enabled: Boolean) = put(Keys.KITTY_REMOTE_CONTROL, enabled)

    /** 设置 OSC 133 语义提示开关。 */
    suspend fun setOsc133SemanticPrompt(enabled: Boolean) = put(Keys.OSC133_SEMANTIC_PROMPT, enabled)

    /** 设置 OSC 133 上一条/下一条/回到底部按钮的显示开关。 */
    suspend fun setOsc133PreviousButton(enabled: Boolean) = put(Keys.OSC133_PREVIOUS_BUTTON, enabled)

    suspend fun setOsc133NextButton(enabled: Boolean) = put(Keys.OSC133_NEXT_BUTTON, enabled)

    suspend fun setOsc133BackToBottomButton(enabled: Boolean) = put(Keys.OSC133_BACK_TO_BOTTOM_BUTTON, enabled)

    /**
     * 记录一次引导 URL 编辑，由本单例的防抖写入落盘。
     *
     * 防抖必须活在本单例而不是 ViewModel 里：每次写入都是完整文件重写，逐击键
     * 落盘不可接受；而放在 ViewModel 的收集器里，收集器随 ViewModel 一起被取消，
     * 防抖窗口内（[DEBOUNCE_MILLIS]）的最后一次编辑会被静默丢弃。单例的收集器与
     * 应用同寿，页面销毁带不走待写值。
     */
    fun recordBootstrapUrlEdit(url: String) {
        bootstrapUrlEdits.tryEmit(BootstrapUrlEdit(url, bootstrapUrlEditGeneration.get()))
    }

    /** 最近一次编辑值（含尚未落盘的），供安装动作直接读取。 */
    fun latestBootstrapUrlEdit(): String? = bootstrapUrlEdits.replayCache.lastOrNull()?.value

    private val scope = CoroutineScope(SupervisorJob() + TerminalDispatchers.inputOutput)

    /**
     * 一次引导 URL 编辑：值 + 它所属的「清除轮次」。
     *
     * 轮次（generation）用来区分「清除之前编辑的」与「清除之后编辑的」：清除应用
     * 数据要删目录并重建 prefs，耗时可能长于剩余的防抖窗口，故清除之前编辑的值
     * 无论何时到期都作废，而清除之后的新编辑照常落盘。
     */
    private data class BootstrapUrlEdit(val value: String, val generation: Long)

    private val bootstrapUrlEdits =
        MutableSharedFlow<BootstrapUrlEdit>(
            replay = 1,
            extraBufferCapacity = 1,
            onBufferOverflow = BufferOverflow.DROP_OLDEST,
        )

    /**
     * 清除轮次：每次清除应用数据递增一次。
     *
     * 轮次让清除之前的编辑无论何时到期都作废：防抖窗口与清除的耗时互不相干，
     * 那个待写值可能在清除之后才到期，落盘就会把刚清掉的 URL 写回去
     * （「已清除」的提示成了假话）。
     */
    private val bootstrapUrlEditGeneration = AtomicLong(0)

    /**
     * 作废清除之前编辑的引导 URL，并让此后编辑的值带着新轮次落盘。
     *
     * MUST 在清除动作发生的那一刻调用，而不是在清除任务开始执行时：「清除之前/
     * 之后」由用户的操作顺序决定，与防抖到期时刻、清除任务的执行时刻都无关。
     * 边界划晚一步，用户在清除之后编辑的 URL 就会随清除一起消失。
     *
     * 连带清空 replay 缓存：清除之前编辑的值不再是「最近一次编辑」，安装动作
     * 不该再拿它当输入。
     */
    fun invalidatePendingBootstrapUrlEdits() {
        bootstrapUrlEditGeneration.incrementAndGet()
        @OptIn(ExperimentalCoroutinesApi::class)
        bootstrapUrlEdits.resetReplayCache()
    }

    init {
        scope.launch {
            @OptIn(FlowPreview::class)
            bootstrapUrlEdits.debounce(DEBOUNCE_MILLIS).collect { edit ->
                // 落盘进设置写入队列：引导 URL 也是一项设置变更，MUST 与其它设置写入
                // 一样按用户的操作顺序串行。它与清除应用数据的关系尤其要紧：清除要
                // 删目录并重建 prefs，一次落在清除执行期间的写入会把刚清掉的 URL
                // 写回去，「已清除」的提示遂成假话。
                writeQueue.submit { persistBootstrapUrlEdit(edit) }
            }
        }
    }

    /**
     * 把一版引导 URL 编辑落盘。
     *
     * 轮次在**执行时**比对：防抖到期时刻与清除的执行时刻互不相干，只有执行到这一
     * 步时才知道这一版编辑是不是清除之前留下的。
     *
     * 与存储里的现值相同就不重写：清除之后存储值已空，用户重新输入同一个 URL
     * 必须真的再写一次——拿内存里的「上次落盘值」去重会在清除后把这次写入抑制掉，
     * 重启后 URL 又是空的。
     */
    private suspend fun persistBootstrapUrlEdit(edit: BootstrapUrlEdit) {
        if (edit.generation != bootstrapUrlEditGeneration.get()) return
        try {
            provider.dataStore.edit { prefs ->
                if (prefs[Keys.BOOTSTRAP_URL] != edit.value) {
                    prefs[Keys.BOOTSTRAP_URL] = edit.value
                }
            }
        } catch (exception: IOException) {
            // 只兜住 IO 失败（磁盘满、目录不可写）：那类失败重试一次就能补上，
            // 用户重新编辑一次即可，不值得为此杀掉整个写入队列——队列一死，此后
            // 用户的所有设置变更都写不下去（每次提交只记一条错误日志），而用户
            // 只看到「设置没保存」。其余异常（编程错误、取消）照原样抛出：取消是
            // 协作式终止，必须原样重抛；其余按 DESIGN 的「极端情况 → 错误日志并
            // 崩溃退出」处理，不得在此静默吞掉。
            LogUtil.error(TAG, "bootstrap url edit persist failed", exception)
        }
    }

    private suspend fun <T> put(key: Preferences.Key<T>, value: T) {
        provider.dataStore.edit { it[key] = value }
    }
}
