package terminal.emulator.runtime

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import io.mockk.every
import io.mockk.mockk
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import terminal.emulator.settings.SettingsRepository
import terminal.emulator.settings.TermuxConfiguration
import terminal.emulator.settings.TermuxPropertiesRepository

/** 远程控制给出的显式 cwd 与 `default-working-directory` 的优先关系。 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SessionConfigBuilderWorkingDirectoryTest {

    private fun builder(): SessionConfigBuilder {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val settingsRepository = mockk<SettingsRepository>()
        every { settingsRepository.shell } returns flowOf("")
        every { settingsRepository.osc133SemanticPrompt } returns flowOf(false)
        val termuxProperties = mockk<TermuxPropertiesRepository>()
        every { termuxProperties.configuration } returns MutableStateFlow(TermuxConfiguration())
        return SessionConfigBuilder(context, settingsRepository, termuxProperties)
    }

    @Test
    fun `remote cwd override wins over the configured default`() = runTest {
        val config =
            builder().buildConfig(
                failsafeRequested = false,
                fontSizeTenths = { 14 },
                workingDirectoryOverride = "/tmp/remote-cwd",
            )

        assertEquals("/tmp/remote-cwd", config.workingDirectory)
    }

    @Test
    fun `without an override the configured default is resolved`() = runTest {
        val config = builder().buildConfig(failsafeRequested = false, fontSizeTenths = { 14 })

        // 未配置 `default-working-directory` 时回退家目录（DESIGN 的 termux 语义）。
        assertEquals(config.home, config.workingDirectory)
    }
}
