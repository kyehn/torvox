package terminal.emulator.installer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

/** Termux 官方预设必须始终经最新发布渠道下载对应架构资产。 */
class TermuxBootstrapTest {

    @Test
    fun `preset uses the latest release asset for each supported architecture`() {
        listOf("aarch64", "x86_64").forEach { architecture ->
            assertEquals(
                "https://github.com/termux/termux-packages/releases/latest/download/" +
                    "bootstrap-$architecture.zip",
                TermuxBootstrap.downloadUrl(architecture),
            )
        }
    }

    @Test
    fun `preset does not pin a release tag or expose another transport`() {
        val url = TermuxBootstrap.downloadUrl("aarch64")
        assertFalse("不得固定发布标签", url.contains("/releases/download/"))
        assertFalse("不得使用非 HTTPS 地址", url.startsWith("http://"))
    }
}
