package terminal.emulator

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.io.File
import java.nio.file.Files
import java.nio.file.LinkOption

/**
 * 清除应用数据时的删除必须不跟随符号链接。
 *
 * `File.deleteRecursively()` 判目录用的是 `File.isDirectory()`——它跟随符号链接。于是
 * 指向目录的链接被当作目录处理，遍历并删掉的是**链接目标的内容**：清缓存清掉了
 * 链接之外的数据。链接本身删除成功，调用方看不出任何异常。
 *
 * 本仓另有两处删除路径（文档提供者的删除、引导安装的清理）已自带不跟随链接的守卫，
 * 唯独清除应用数据这一条没有。
 */
@RunWith(RobolectricTestRunner::class)
class ClearAppDataSymlinkTest {
    @Test
    fun `clearing app data must not delete the target of a symlinked cache entry`() = runBlocking {
        val context = ApplicationProvider.getApplicationContext<Context>()
        // 目标放在 filesDir：清除应用数据只清 cacheDir 与 prefs，filesDir 里的内容
        // 不该被这次清除碰到，才能验出「顺着链接删到了别处」。
        val target = File(context.filesDir, "symlink_target_${System.nanoTime()}")
        target.mkdirs()
        val keep = File(target, "keep.txt")
        keep.writeText("keep")
        val link = File(context.cacheDir, "symlink_entry_${System.nanoTime()}")
        Files.createSymbolicLink(link.toPath(), target.toPath())

        val viewModel = createTestViewModel(createTestRuntime(emptyList()), context)
        viewModel.clearAppData()

        // 队列是异步的：等链接本身被删掉，即说明这次删除已经执行过。
        val deadline = System.nanoTime() + 10_000_000_000L
        while (Files.exists(link.toPath(), LinkOption.NOFOLLOW_LINKS) && System.nanoTime() < deadline) {
            Thread.sleep(20)
        }
        assertTrue("测试前提不成立：缓存里的链接没被删掉", !Files.exists(link.toPath(), LinkOption.NOFOLLOW_LINKS))
        assertTrue("清除应用数据顺着符号链接删掉了链接目标的内容", keep.exists())
    }
}
