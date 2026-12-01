package terminal.emulator.settings

import android.content.Context
import dagger.hilt.android.qualifiers.ApplicationContext
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import terminal.emulator.runtime.LogUtil
import terminal.emulator.util.TerminalDispatchers
import terminal.emulator.util.readAtMost
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.InvalidPathException
import java.nio.file.LinkOption
import java.nio.file.NoSuchFileException
import java.nio.file.attribute.BasicFileAttributes
import javax.inject.Inject
import javax.inject.Singleton

private const val TAG = "TermuxProperties"

/**
 * 配置文件的探测结果。
 *
 * 三态而非布尔：「不存在」是正常状态（等价于取默认值），而「存在但不可用」与
 * 「探测失败」必须留痕——压成一个布尔时，探测失败就与文件不存在无从区分，
 * 用户看到的只是默认配置，没有任何线索说明自己的文件为什么没生效。
 */
internal enum class ConfigFileState {
    /** 路径不存在：正常状态，不是错误。 */
    ABSENT,

    /** 是常规文件且可读：可作为配置读取。 */
    USABLE,

    /** 存在但不可用（符号链接、非常规文件、探测失败、不可读）。 */
    REJECTED,
}

/**
 * 探测一个配置文件路径，结果见 [ConfigFileState]。
 *
 * 探测用 `readAttributes` 而非 `exists` + `isRegularFile`：后者把 IO 错误吞成
 * 「不存在」（`Files.exists` 遇错即返回 false），前者让失败以异常形式暴露出来，
 * 从而得以记入 [errors]——规范要求读取失败 MUST 使用默认值**并记录错误**。
 *
 * 符号链接与非常规文件（目录、管道）按规格跳过：它们不是可读的配置，且主路径
 * 因它们被跳过时不得再检查次路径（见 [TermuxPropertiesRepository.locate]）。
 */
internal fun probeConfigFile(file: File, errors: MutableList<String>): ConfigFileState {
    val attributes =
        try {
            Files.readAttributes(
                file.toPath(),
                BasicFileAttributes::class.java,
                LinkOption.NOFOLLOW_LINKS,
            )
        } catch (error: NoSuchFileException) {
            return ConfigFileState.ABSENT
        } catch (error: InvalidPathException) {
            errors += "${file.name}: invalid path"
            return ConfigFileState.REJECTED
        } catch (error: IOException) {
            errors += "${file.name}: stat failed (${error.message})"
            return ConfigFileState.REJECTED
        } catch (error: SecurityException) {
            errors += "${file.name}: stat denied (${error.message})"
            return ConfigFileState.REJECTED
        }
    if (!attributes.isRegularFile) return ConfigFileState.REJECTED
    if (!file.canRead()) {
        errors += "${file.name}: not readable"
        return ConfigFileState.REJECTED
    }
    return ConfigFileState.USABLE
}

/** 一次加载的完整结果：属性与来源，供设置页展示与诊断。 */
data class TermuxConfiguration(
    val properties: TermuxProperties = TermuxProperties(),
    val propertiesPath: String? = null,
    /** `colors.properties` 的配色覆盖：终端主题的部分覆盖。 */
    val colors: ColorsProperties = ColorsProperties(),
    val colorsPath: String? = null,
    val errors: List<String> = emptyList(),
)

/**
 * termux 配置文件（`~/.termux/termux.properties` 与 `~/.termux/colors.properties`）的
 * 读取与缓存。
 *
 * 读取时机是显式的 [loadOnce]：应用启动时（`TerminalRuntime.start`）读一次，
 * 进程存活期间不再重读。不用 `FileObserver`——它只覆盖 inotify 可达的路径，用户用
 * SAF 或 `adb push` 改写时事件未必到达；而规格要求配置只在启动时读一次，文件之后
 * 的变化等下次启动生效。
 *
 * 文件不存在是正常状态（等价于全部默认值），不是错误；「存在但读不出」才记错误，
 * 并回退默认值——半截文件不该让应用崩溃，也不该把配置换成另一套。
 */
@Singleton
class TermuxPropertiesRepository
@Inject
constructor(@ApplicationContext private val context: Context) {
    private val _configuration = MutableStateFlow(TermuxConfiguration())
    val configuration: StateFlow<TermuxConfiguration> = _configuration.asStateFlow()

    private val loadMutex = Mutex()

    /** 已经读过：启动后不再重读。 */
    private var loaded = false

    /**
     * 读一次配置；重复调用是空操作。
     *
     * 读不到或读失败时使用默认值并记录错误，不抛给调用方。
     */
    suspend fun loadOnce() {
        loadMutex.withLock {
            if (loaded) return
            withContext(TerminalDispatchers.inputOutput) {
                val errors = mutableListOf<String>()
                val home = File(context.filesDir, "home")
                val propertiesFile = locate(home, "termux.properties", errors)

                val properties =
                    if (propertiesFile == null) {
                        TermuxProperties()
                    } else {
                        readFile(propertiesFile, errors)?.let { text ->
                            val parsed = TermuxPropertiesParser.parse(text)
                            errors += parsed.errors.map { "${propertiesFile.name}: $it" }
                            parsed.properties
                        } ?: TermuxProperties()
                    }

                // colors.properties 只有主路径：上游 `TermuxConstants` 里的
                // `TERMUX_COLOR_PROPERTIES_FILE` 是 `~/.termux/colors.properties`，
                // 没有 `~/.config/termux/` 那一份。
                val colorsFile = File(File(home, ".termux"), "colors.properties")
                    .takeIf { probeConfigFile(it, errors) == ConfigFileState.USABLE }
                val colors =
                    if (colorsFile == null) {
                        ColorsProperties()
                    } else {
                        readFile(colorsFile, errors)?.let { text ->
                            val parsed = ColorsPropertiesParser.parse(text)
                            errors += parsed.errors.map { "${colorsFile.name}: $it" }
                            parsed.properties
                        } ?: ColorsProperties()
                    }

                for (error in errors) LogUtil.warn(TAG, error)
                _configuration.value =
                    TermuxConfiguration(
                        properties = properties,
                        propertiesPath = propertiesFile?.absolutePath,
                        colors = colors,
                        colorsPath = colorsFile?.absolutePath,
                        errors = errors,
                    )
            }
            loaded = true
        }
    }

    /**
     * 主路径优先、次路径兜底（与 termux 相同）：`~/.termux/termux.properties`
     * 存在即用，否则 `~/.config/termux/termux.properties`。
     *
     * 只认**常规文件**且不跟随符号链接：这份文件由外部写入（`adb push`、SAF），
     * 链接可以让读取跑到应用家目录之外，也可能指向一个设备；把它们当配置读进来只会
     * 得到无法解释的行为。非常规文件（管道、目录）同样跳过。
     *
     * 主路径**存在但不是可读常规文件**时不再检查次路径：两条路径是二选一，
     * 主路径摆着一个符号链接却悄悄去读别的文件，正是「读到的不是你写的」。
     *
     * 探测失败（路径非法、IO 错误、无权限）记入 [errors] 并按「主路径不可用」
     * 处理：无法确认主路径是否存在时同样不回退次路径——回退后读到的可能不是用户
     * 写的那份；规范要求这种情形用内置默认值。
     */
    private fun locate(home: File, name: String, errors: MutableList<String>): File? {
        val primary = File(File(home, ".termux"), name)
        return when (probeConfigFile(primary, errors)) {
            ConfigFileState.USABLE -> primary

            // 主路径存在但不可用（符号链接、非常规文件、探测失败）：不看次路径——
            // 两条路径二选一，悄悄去读次路径等于「读到的不是你写的」。探测失败时
            // 同样不回退：无法确认主路径是否存在，回退可能读到另一份配置。
            ConfigFileState.REJECTED -> null

            ConfigFileState.ABSENT -> {
                val secondary = File(File(home, ".config/termux"), name)
                if (probeConfigFile(secondary, errors) == ConfigFileState.USABLE) secondary else null
            }
        }
    }

    /**
     * 读不出时记错误并返回 null；`null` 的语义是「回退默认值」，不是「空配置」。
     *
     * 超过 [MAX_BYTES] 的文件按读失败处理：配置是用户手写的小文件，一个几百兆的
     * 文件要么是放错了地方，要么是别的东西——两种情况都不该被读进内存。
     */
    private fun readFile(file: File, errors: MutableList<String>): String? {
        if (file.length() > MAX_BYTES) {
            errors += "${file.name}: larger than $MAX_BYTES bytes; skipped"
            return null
        }
        return try {
            // 上限在读时再兜一次：length() 与打开文件之间文件可能被外部改写，
            // 只信 stat 会把一个已经长到几百兆的文件整份读进内存。
            file.inputStream().buffered().use { stream ->
                val bytes = stream.readAtMost(MAX_BYTES + 1)
                if (bytes.size > MAX_BYTES) {
                    errors += "${file.name}: larger than $MAX_BYTES bytes; skipped"
                    null
                } else {
                    String(bytes, Charsets.UTF_8)
                }
            }
        } catch (error: IOException) {
            errors += "${file.name}: read failed (${error.message})"
            null
        } catch (error: SecurityException) {
            errors += "${file.name}: read denied (${error.message})"
            null
        }
    }
}

/** 单个配置文件的体积上限；超过即视为无效（`config.md` 的读取规则）。 */
private const val MAX_BYTES = 64 * 1024
