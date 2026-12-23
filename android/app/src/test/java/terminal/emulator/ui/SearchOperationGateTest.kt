package terminal.emulator.ui

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** 搜索闸：全局代际作废旧意图，按会话代际只让未被同会话新意图取代的清理执行。 */
class SearchOperationGateTest {
    @Test
    fun `a new intent supersedes older ones globally`() {
        val gate = SearchOperationGate()
        val first = gate.beginIntent(5L)
        assertTrue(gate.isLatest(first))
        val second = gate.beginIntent(9L)
        assertFalse("新的意图必须作废旧意图", gate.isLatest(first))
        assertTrue(gate.isLatest(second))
    }

    @Test
    fun `a clear is only superseded by a newer intent for the same session`() {
        val gate = SearchOperationGate()
        val clear5 = gate.beginIntent(5L)
        gate.beginIntent(9L)
        assertTrue("其他会话的查询不得阻止清理", gate.isLatestForSession(5L, clear5))

        val query5 = gate.beginIntent(5L)
        assertFalse("同会话的新查询必须阻止旧清理", gate.isLatestForSession(5L, clear5))
        assertTrue(gate.isLatestForSession(5L, query5))
    }
}
