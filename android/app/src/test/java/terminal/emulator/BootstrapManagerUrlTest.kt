package terminal.emulator

import android.content.Context
import io.mockk.every
import io.mockk.mockk
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test
import terminal.emulator.settings.SettingsRepository

/**
 * 安装用的引导 URL 取值。
 *
 * 取值 MUST 以仓库为准：仓库是单例，待写编辑的回放缓存也跨管理器实例存活，
 * 而「是否编辑过」这种按实例记的标志会与仓库状态分叉——管理器重建后它回到未编辑，
 * 于是尚未落盘的编辑被忽略，安装改用存储里的旧 URL。
 */
class BootstrapManagerUrlTest {
    @Test
    fun `install uses the pending url edit`() = runBlocking {
        val manager = manager(edited = EDITED_URL, stored = STORED_URL)

        assertEquals(EDITED_URL, manager.resolveBootstrapUrl())
    }

    @Test
    fun `install uses the stored url when nothing was edited`() = runBlocking {
        val manager = manager(edited = null, stored = STORED_URL)

        assertEquals(STORED_URL, manager.resolveBootstrapUrl())
    }

    @Test
    fun `an emptied input still wins over the stored url`() = runBlocking {
        // 输入框被清空也是一次编辑：安装该按空值走（编排器回「没有 URL」），
        // 而不是拿存储里的旧 URL 去下载。
        val manager = manager(edited = "", stored = STORED_URL)

        assertEquals("", manager.resolveBootstrapUrl())
    }

    private fun manager(edited: String?, stored: String): BootstrapManager {
        val repository = mockk<SettingsRepository>()
        every { repository.latestBootstrapUrlEdit() } returns edited
        every { repository.bootstrapUrl } returns flowOf(stored)
        return BootstrapManager(
            repository,
            mockk<Context>(relaxed = true),
            mockk<CoroutineScope>(relaxed = true),
        )
    }

    private companion object {
        const val EDITED_URL = "https://example.invalid/edited.zip"
        const val STORED_URL = "https://example.invalid/stored.zip"
    }
}
