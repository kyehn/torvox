package terminal.emulator.bridge

import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Test
import java.lang.reflect.InvocationTargetException

class BridgeQueryFailureTest {
    @Test
    fun `native query failure propagates instead of becoming empty text`() {
        val failure = RuntimeException("VT query failed")

        val thrown =
            assertThrows(RuntimeException::class.java) {
                callOnQuery { throw failure }
            }

        assertSame(failure, thrown)
    }

    @Test
    fun `missing session still returns the documented unavailable value`() {
        val result =
            callOnQuery {
                throw IllegalStateException("session not found")
            }

        assertNull(result)
    }

    private fun callOnQuery(call: () -> String?): String? {
        val method =
            Bridge::class.java.getDeclaredMethod(
                "onQuery",
                String::class.java,
                Any::class.java,
                Function0::class.java,
            )
        method.isAccessible = true
        return try {
            method.invoke(TestBridges.create(), "test", null, call) as String?
        } catch (exception: InvocationTargetException) {
            throw requireNotNull(exception.cause)
        }
    }
}
