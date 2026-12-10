package terminal.emulator.installer

/** Termux 官方最新引导包的下载地址。 */
internal object TermuxBootstrap {
    private const val LATEST_DOWNLOAD =
        "https://github.com/termux/termux-packages/releases/latest/download"

    /** GitHub 将 latest 重定向到最新发布中的对应架构资产。 */
    fun downloadUrl(architecture: String): String = "$LATEST_DOWNLOAD/bootstrap-$architecture.zip"
}
