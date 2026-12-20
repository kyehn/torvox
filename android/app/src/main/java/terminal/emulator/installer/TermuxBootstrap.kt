package terminal.emulator.installer

/** Termux 系最新引导包的下载地址（官方 apt 发行与 pacman 发行两套）。 */
internal object TermuxBootstrap {
    private const val OFFICIAL_LATEST_DOWNLOAD =
        "https://github.com/termux/termux-packages/releases/latest/download"

    /** <https://github.com/termux-pacman/termux-packages> 的引导包。 */
    private const val PACMAN_LATEST_DOWNLOAD =
        "https://github.com/termux-pacman/termux-packages/releases/latest/download"

    /** GitHub 将 latest 重定向到最新发布中的对应架构资产。 */
    fun downloadUrl(architecture: String): String = "$OFFICIAL_LATEST_DOWNLOAD/bootstrap-$architecture.zip"

    /** Termux Pacman 预设：资产命名与官方包一致（`bootstrap-<arch>.zip`）。 */
    fun pacmanDownloadUrl(architecture: String): String = "$PACMAN_LATEST_DOWNLOAD/bootstrap-$architecture.zip"
}
