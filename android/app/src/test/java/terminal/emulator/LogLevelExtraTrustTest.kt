package terminal.emulator

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** 启动 extra 改日志等级只信任本进程与 shell，导出 Activity 不向任意应用开放。 */
class LogLevelExtraTrustTest {
    @Test
    fun ownUidAndShellAreTrusted() {
        assertTrue(
            MainActivity.isTrustedLogLevelCaller(
                launchedFromUid = 10123,
                ownUid = 10123,
                shellTokenVerified = false,
            ),
        )
        assertTrue(
            MainActivity.isTrustedLogLevelCaller(
                launchedFromUid = 2000,
                ownUid = 10123,
                shellTokenVerified = false,
            ),
        )
    }

    @Test
    fun shellTokenAuthorizesWhenLauncherUidIsHidden() {
        assertTrue(
            MainActivity.isTrustedLogLevelCaller(
                launchedFromUid = -1,
                ownUid = 10123,
                shellTokenVerified = true,
            ),
        )
    }

    @Test
    fun otherApplicationsAreRejected() {
        assertFalse(
            MainActivity.isTrustedLogLevelCaller(
                launchedFromUid = 10456,
                ownUid = 10123,
                shellTokenVerified = false,
            ),
        )
        assertFalse(
            MainActivity.isTrustedLogLevelCaller(
                launchedFromUid = -1,
                ownUid = 10123,
                shellTokenVerified = false,
            ),
        )
    }
}
