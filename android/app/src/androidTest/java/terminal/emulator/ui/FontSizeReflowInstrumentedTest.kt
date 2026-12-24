package terminal.emulator.ui

import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.JUnit4
import terminal.emulator.ComposeTerminalLogcatTest
import terminal.emulator.MainActivity
import terminal.emulator.UxTestUtils
import terminal.emulator.bridge.coerceSpToPxScale
import terminal.emulator.bridge.rasterScaleRange
import terminal.emulator.findTerminalSurface
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.waitForSession

/**
 * 调节条可划到的**每一个端点**都必须是真正生效的字号（对标 sylirre
 * TerminalUiTest.fontSizeChangeReflowsGridAndSession）。
 *
 * 为什么必须跨端点：调节条范围在 Kotlin 定义，字号是否真的落地由原生
 * `setFontSizeInPlace` 决定。两端各有一份上限常量时，中间档全部正常、只有上端
 * 被原生拒收——历史缺陷正是如此（Kotlin 侧 100sp 与原生 `4.0..=100.0` 两份魔数，
 * 低密度设备上 Termux 允许的 256sp 被截断）。只测中间档的用例对该缺陷完全无感。
 *
 * 判据一律取**原生回读**：字号是否生效以原生字体管线的实际字号（`FontInfo.fontSizeSp`）
 * 为准，而不是 Kotlin 自己刚推送的 `appliedFontSizeSp()`——后者对本次缺陷完全无感
 * （见 [applyAndAwait]）。单元格宽/高会被原生 `cell_metrics` 取整到整数物理像素，
 * 低光栅尺度下量化明显，只作方向断言与列数换算，不作精确比例判据。
 */
@RunWith(JUnit4::class)
class FontSizeReflowInstrumentedTest : ComposeTerminalLogcatTest() {

    private companion object {
        /** 原生字号回读不可用（渲染状态未初始化）时的哨兵值。 */
        const val UNKNOWN_NATIVE_FONT_SIZE_SP = -1f

        /**
         * 原生回读字号与目标字号的允许偏差。字号落在 1sp 档位网格、原生按十分之一 sp
         * 的整数回传，偏差只应来自浮点舍入，给 0.1sp 余量。
         */
        const val NATIVE_FONT_SIZE_TOLERANCE_SP = 0.1f
    }

    /** 设备宽度（dp）：与 Runtime 同源（Activity configuration），恢复设置时也用这一口径。 */
    private val widthDp: Float
        get() = composeTestRule.activity.resources.configuration.screenWidthDp.toFloat()

    /**
     * sp→px 系数：走生产用的同一个函数，不自己乘一遍。
     *
     * `coerceSpToPxScale` 会把乘积钳到原生接受的区间（区间经
     * `NativeBridge.getRasterScaleRange` 从原生取，与 `setRasterScale` 的守卫同一常量）；
     * 测试直接用 `density * fontScale` 时，落在区间外的设备会去测一个调节条
     * 根本划不到的字号。资源取 activity 的：`fontScale` 可被 Activity 的
     * configuration 覆写，target context 上读到的未必是屏幕上生效的那个。
     */
    // 设备屏幕宽（dp）：与 SettingsRepository / Runtime 的两条边界同源。
    private fun screenWidthDp(): Float = widthDp

    private fun spToPxScale(): Float {
        val resources = composeTestRule.activity.resources
        return coerceSpToPxScale(
            resources.displayMetrics.density,
            resources.configuration.fontScale,
            rasterScaleRange,
        )
    }

    /**
     * 原生侧的网格读数。
     *
     * 「字号是否真的生效」的唯一判据是 [nativeFontSizeSp]——原生字体管线的实际字号回读
     * （`FontInfo.fontSizeSp`）。它只在 `setFontSizeInPlace` 被原生接受时更新，拒收时保持
     * 旧值，故能直接判别原生是否静默丢弃。单元格宽/高会被 `cell_metrics` 取整到整数物理
     * 像素（防亚像素漂移），低光栅尺度下量化明显，**不能**当精确比例判据，只用于方向性
     * 断言（变大/变小）与列数换算。二者量纲都是字号单位（sp），物理像素再乘 `spToPxScale`。
     */
    private data class GridMetrics(
        val cols: Int,
        val cellHeight: Float,
        val cellWidth: Float,
        val nativeFontSizeSp: Float,
    )

    /**
     * 该单元格宽度下应有的列数（`floor(视图宽 / 单元格像素宽)`）。
     *
     * 网格宽度是终端 Surface 的宽度而非整屏，故取自视图实测值；查不到时返回 null，
     * 退化为只等宽度。
     */
    private fun expectedColsFor(cellWidth: Float): Int? {
        if (cellWidth <= 0f) return null
        var surfaceWidthPx = 0
        composeTestRule.activityRule.scenario.onActivity { activity: MainActivity ->
            surfaceWidthPx = findTerminalSurface(activity).width
        }
        if (surfaceWidthPx <= 0) return null
        return (surfaceWidthPx / (cellWidth * spToPxScale())).toInt().coerceAtLeast(1)
    }

    private fun readRuntimeMetrics(): GridMetrics {
        var metrics = GridMetrics(0, 0f, 0f, UNKNOWN_NATIVE_FONT_SIZE_SP)
        composeTestRule.activityRule.scenario.onActivity { activity: MainActivity ->
            val runtime = activity.runtime
            val bridge = requireNotNull(runtime.bridge())
            val packed = bridge.getGridRowsColsPacked()
            val cellSize = bridge.cellSize()
            metrics =
                GridMetrics(
                    cols = (packed and 0xffffffffL).toInt(),
                    cellHeight = cellSize.second,
                    cellWidth = cellSize.first,
                    // 渲染状态未初始化时原生回 null：用哨兵值让轮询继续等，而不是误判生效。
                    nativeFontSizeSp = bridge.getFontInfo()?.fontSizeSp ?: UNKNOWN_NATIVE_FONT_SIZE_SP,
                )
        }
        return metrics
    }

    /**
     * 提交目标字号并等待**原生实际生效**，返回落地后的读数。
     *
     * 判据 MUST 是原生回读的实际字号 [GridMetrics.nativeFontSizeSp]：Kotlin 的
     * `appliedFontSizeSp()` 只是自己刚推送的值，与原生是否接受无关——修复前原生对
     * 超限字号静默 `return Ok(())`，该值照样变成请求值。而原生 `font_size` 只在
     * `setFontSizeInPlace` 被接受时更新、拒收时保持旧值，故它是「是否生效」的直接判据。
     * 单元格宽虽随字号变化，但会被 `cell_metrics` 取整到整数物理像素，低光栅尺度下
     * 量化明显、线性外推不可靠，故只用于列数换算。
     */
    private fun applyAndAwait(targetSizeSp: Float): GridMetrics {
        composeTestRule.activityRule.scenario.onActivity { activity: MainActivity ->
            activity.terminalViewModel.setFontSize(targetSizeSp)
        }
        // 列数必须一并等：原生字号立刻变，而网格列数要等 resize 经 PTY 往返才反映到
        // 运行期状态。
        val landed =
            UxTestUtils.pollUntilTrue(timeoutMs = 30_000, intervalMs = 100) {
                val metrics = readRuntimeMetrics()
                val sizeOk =
                    kotlin.math.abs(metrics.nativeFontSizeSp - targetSizeSp) <
                        NATIVE_FONT_SIZE_TOLERANCE_SP
                val expectedCols = expectedColsFor(metrics.cellWidth)
                sizeOk && (expectedCols == null || metrics.cols == expectedCols)
            }
        val settled = readRuntimeMetrics()
        // `pollUntilTrue` 返回「条件成立时的耗时」（毫秒），null 即超时。
        assertNotNull(
            "调节条可划到的字号 $targetSizeSp 必须被原生接受并生效：原生实际字号仍是 " +
                "${settled.nativeFontSizeSp}",
            landed,
        )
        android.util.Log.i("FontSizeReflow", "landed after ${landed}ms")
        composeTestRule.waitForIdle()
        return settled
    }

    /**
     * 调节条两端点都必须真的被原生接受。
     *
     * 覆盖面说明：本用例验证的是**本设备**上的端点落地；跨密度的上界不变量
     * （原生上界 ≥ 任一系数下由 Termux 换算出的可选上界）由 Rust 侧
     * `font_size_cap_tests::cap_never_rejects_a_selectable_font_size` 覆盖——它才能
     * 遍历 0.5..=8.0 的全系数区间。真机上若把原生上界退回旧的 100sp 魔数，本设备
     * （density 2.625 ⇒ 上界 97sp）仍会通过该用例，所以两端都必须保留。
     */
    @Test
    fun sliderEndpointsAreActuallyApplied() {
        composeTestRule.waitForSession()
        UxTestUtils.pollUntilTrue(timeoutMs = 30_000, intervalMs = 200) {
            var ready = false
            composeTestRule.activityRule.scenario.onActivity { activity: MainActivity ->
                ready = activity.runtime.bridge() != null
            }
            ready
        }
        try {
            val minSizeSp = SettingsRepository.FONT_SIZE_MIN_SP
            val maxSizeSp = SettingsRepository.fontSizeMaxSp(spToPxScale(), screenWidthDp())
            // 两端都经 applyAndAwait 等原生实际生效：被原生静默丢弃时原生字号停在旧值，
            // 其 assertNotNull 即失败。单元格宽/高会被原生取整，只作方向断言。
            val minMetrics = applyAndAwait(minSizeSp)
            val colsAtMin = minMetrics.cols
            assertTrue("最小字号下列数必须为正，实际 $colsAtMin", colsAtMin > 0)
            assertTrue("最小字号下单元格宽必须为正，实际 ${minMetrics.cellWidth}", minMetrics.cellWidth > 0f)
            val maxMetrics = applyAndAwait(maxSizeSp)
            val colsAtMax = maxMetrics.cols
            assertTrue("最大字号下列数必须为正，实际 $colsAtMax", colsAtMax > 0)
            assertTrue("最大字号下单元格宽必须为正，实际 ${maxMetrics.cellWidth}", maxMetrics.cellWidth > 0f)
            assertTrue(
                "字号由 ${minSizeSp}sp 升到 ${maxSizeSp}sp，单元格宽必须变大" +
                    "（前 ${minMetrics.cellWidth} 后 ${maxMetrics.cellWidth}）",
                maxMetrics.cellWidth > minMetrics.cellWidth,
            )
            assertTrue(
                "字号由 ${minSizeSp}sp 升到 ${maxSizeSp}sp，单元格高必须变大" +
                    "（前 ${minMetrics.cellHeight} 后 ${maxMetrics.cellHeight}）",
                maxMetrics.cellHeight > minMetrics.cellHeight,
            )
            assertTrue(
                "字号放大后列数必须收缩（$colsAtMin → $colsAtMax）",
                colsAtMax < colsAtMin,
            )
            android.util.Log.i(
                "FontSizeReflow",
                "min=$minSizeSp cols=$colsAtMin cell=${minMetrics.cellWidth}x${minMetrics.cellHeight} " +
                    "max=$maxSizeSp cols=$colsAtMax cell=${maxMetrics.cellWidth}x${maxMetrics.cellHeight}",
            )
        } finally {
            // 恢复规范默认值（持久化在 SharedPreferences，防污染其他测试与后续复跑）。
            composeTestRule.activityRule.scenario.onActivity { activity: MainActivity ->
                activity.terminalViewModel.setFontSize(SettingsRepository.defaultFontSizeFor(widthDp))
            }
        }
    }

    @Test
    fun fontSizeChangeReflowsGridAndScalesCellHeight() {
        composeTestRule.waitForSession()
        UxTestUtils.pollUntilTrue(timeoutMs = 30_000, intervalMs = 200) {
            var ready = false
            composeTestRule.activityRule.scenario.onActivity { activity: MainActivity ->
                ready = activity.runtime.bridge() != null
            }
            ready
        }
        try {
            val before = readRuntimeMetrics()
            val originalSizeSp = before.nativeFontSizeSp
            val colsBefore = before.cols
            val cellHeightBefore = before.cellHeight
            val cellWidthBefore = before.cellWidth
            android.util.Log.i(
                "FontSizeReflow",
                "before sizeSp=$originalSizeSp cols=$colsBefore cellH=$cellHeightBefore",
            )
            assertTrue("应用字号必须为正, 实际: $originalSizeSp", originalSizeSp > 0)
            assertTrue("网格列数必须为正, 实际: $colsBefore", colsBefore > 0)
            assertTrue("单元格高必须为正, 实际: $cellHeightBefore", cellHeightBefore > 0)
            assertTrue("单元格宽必须为正, 实际: $cellWidthBefore", cellWidthBefore > 0)

            // 目标字号取调节条区间内的相邻档：翻倍越界会被钳制导致「未落地」误报；
            // 若已处上限则改走减半，保证尺寸真实变化（变化本身是后续断言的前提）。
            // 目标必须落在档位网格上：生产收敛入口（`SettingsRepository.clampFontSize`）
            // 会把非档位值挪到最近档位，保证目标与原生实际可设档位一致。
            val screenWidth = screenWidthDp()
            val maxSizeSp = SettingsRepository.fontSizeMaxSp(spToPxScale(), screenWidth)
            val doubled =
                SettingsRepository.clampFontSize(originalSizeSp * 2f, spToPxScale(), screenWidth)
            val targetSizeSp =
                if (doubled > originalSizeSp + 0.01f) {
                    doubled
                } else {
                    SettingsRepository.clampFontSize(
                        originalSizeSp / 2f,
                        spToPxScale(),
                        screenWidth,
                    )
                }
            assertTrue(
                "目标字号必须落在档位网格上，否则原生实际生效的不是这个值：$targetSizeSp",
                kotlin.math.abs(
                    (targetSizeSp - SettingsRepository.FONT_SIZE_MIN_SP) /
                        SettingsRepository.FONT_SIZE_STEP_SP -
                        kotlin.math.round(
                            (targetSizeSp - SettingsRepository.FONT_SIZE_MIN_SP) /
                                SettingsRepository.FONT_SIZE_STEP_SP,
                        ),
                ) < 0.001f,
            )
            assertTrue("目标字号必须不高于上界 $maxSizeSp，实际 $targetSizeSp", targetSizeSp <= maxSizeSp)
            // 落地判据为原生实际字号（见 applyAndAwait）；单元格宽/高会被原生取整到
            // 整数物理像素，跨档位比例不再严格，故只作方向断言。
            val landed = applyAndAwait(targetSizeSp)
            val colsAfter = landed.cols
            android.util.Log.i(
                "FontSizeReflow",
                "landed sizeSp=${landed.nativeFontSizeSp} target=$targetSizeSp",
            )
            assertTrue(
                "字号必须真实变化 (前=$originalSizeSp 后=${landed.nativeFontSizeSp})",
                kotlin.math.abs(landed.nativeFontSizeSp - originalSizeSp) > 0.01f,
            )
            if (targetSizeSp > originalSizeSp) {
                assertTrue(
                    "字号增大后单元格宽必须变大（前 $cellWidthBefore 后 ${landed.cellWidth}）",
                    landed.cellWidth > cellWidthBefore,
                )
                assertTrue(
                    "字号增大后单元格高必须变大（前 $cellHeightBefore 后 ${landed.cellHeight}）",
                    landed.cellHeight > cellHeightBefore,
                )
                assertTrue(
                    "字号增大后列数必须收缩 (前=$colsBefore 后=$colsAfter)",
                    colsAfter < colsBefore,
                )
            } else {
                assertTrue(
                    "字号减小后单元格宽必须变小（前 $cellWidthBefore 后 ${landed.cellWidth}）",
                    landed.cellWidth < cellWidthBefore,
                )
                assertTrue(
                    "字号减小后单元格高必须变小（前 $cellHeightBefore 后 ${landed.cellHeight}）",
                    landed.cellHeight < cellHeightBefore,
                )
                assertTrue(
                    "字号减小后列数必须扩张 (前=$colsBefore 后=$colsAfter)",
                    colsAfter > colsBefore,
                )
            }
        } finally {
            composeTestRule.activityRule.scenario.onActivity { activity: MainActivity ->
                activity.terminalViewModel.setFontSize(SettingsRepository.defaultFontSizeFor(widthDp))
            }
        }
    }
}
