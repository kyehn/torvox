package terminal.emulator

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * OSC 7501 程序状态存储：全量快照替换、聚合紧急度、idle 无状态、done 消除后
 * 不被后续快照带回、转入 blocked / done / error 才通知且同状态不重复。
 */
class ProgramStatusStoreTest {
    private fun record(
        id: String,
        state: ProgramState,
        kind: String? = null,
        progress: Int? = null,
        applicationName: String? = null,
        title: String? = null,
        message: String? = null,
    ) = ProgramStatusRecord(id, state, kind, progress, applicationName, title, message)

    @Test
    fun `aggregate picks blocked over error over working over done`() {
        val status =
            SessionProgramStatus(
                listOf(
                    record("a", ProgramState.Done),
                    record("b", ProgramState.Working),
                    record("c", ProgramState.Error),
                    record("d", ProgramState.Blocked),
                ),
            )
        assertEquals(ProgramState.Blocked, status.aggregateState)
        assertEquals(
            ProgramState.Error,
            SessionProgramStatus(status.records.dropLast(1)).aggregateState,
        )
        assertEquals(
            ProgramState.Working,
            SessionProgramStatus(status.records.dropLast(2)).aggregateState,
        )
        assertEquals(
            ProgramState.Done,
            SessionProgramStatus(status.records.dropLast(3)).aggregateState,
        )
    }

    @Test
    fun `idle is no status and empty snapshot clears`() {
        val store = ProgramStatusStore()
        val transitions =
            store.applySnapshot(1L, listOf(record("a", ProgramState.Idle)), listOf(1L))
        assertTrue(transitions.isEmpty())
        assertNull(store.statuses.value[1L])

        store.applySnapshot(1L, listOf(record("a", ProgramState.Working)), listOf(1L))
        assertEquals(ProgramState.Working, store.statuses.value[1L]?.aggregateState)
        store.applySnapshot(1L, emptyList(), listOf(1L))
        assertNull(store.statuses.value[1L])
    }

    @Test
    fun `snapshot replaces rather than merges`() {
        val store = ProgramStatusStore()
        store.applySnapshot(
            1L,
            listOf(record("a", ProgramState.Working), record("b", ProgramState.Error)),
            listOf(1L),
        )
        store.applySnapshot(1L, listOf(record("a", ProgramState.Working)), listOf(1L))
        assertEquals(listOf("a"), store.statuses.value[1L]?.records?.map { it.id })
    }

    @Test
    fun `transitions notify once per entry into blocked done error`() {
        val store = ProgramStatusStore()
        // working 不通知。
        assertTrue(
            store.applySnapshot(1L, listOf(record("a", ProgramState.Working)), listOf(1L)).isEmpty(),
        )
        // 转入 blocked 通知一次；同状态快照重复到达不重复通知。
        assertEquals(
            listOf(ProgramState.Blocked),
            store.applySnapshot(1L, listOf(record("a", ProgramState.Blocked)), listOf(1L))
                .map { it.state },
        )
        assertTrue(
            store.applySnapshot(1L, listOf(record("a", ProgramState.Blocked)), listOf(1L)).isEmpty(),
        )
        // blocked -> done 是新的转入，再通知；done -> error 同理。
        assertEquals(
            listOf(ProgramState.Done),
            store.applySnapshot(1L, listOf(record("a", ProgramState.Done)), listOf(1L))
                .map { it.state },
        )
        assertEquals(
            listOf(ProgramState.Error),
            store.applySnapshot(1L, listOf(record("a", ProgramState.Error)), listOf(1L))
                .map { it.state },
        )
        // 记录消失后以同状态重新出现，视为新的一次。
        store.applySnapshot(1L, emptyList(), listOf(1L))
        assertEquals(
            listOf(ProgramState.Error),
            store.applySnapshot(1L, listOf(record("a", ProgramState.Error)), listOf(1L))
                .map { it.state },
        )
    }

    @Test
    fun `second record entering blocked notifies even while aggregate stays blocked`() {
        val store = ProgramStatusStore()
        store.applySnapshot(1L, listOf(record("a", ProgramState.Blocked)), listOf(1L))
        val transitions =
            store.applySnapshot(
                1L,
                listOf(record("a", ProgramState.Blocked), record("b", ProgramState.Blocked)),
                listOf(1L),
            )
        assertEquals(listOf("b"), transitions.map { it.id })
    }

    @Test
    fun `clearDone removes done and later snapshots do not bring it back`() {
        val store = ProgramStatusStore()
        val snapshot =
            listOf(record("a", ProgramState.Done), record("b", ProgramState.Working))
        store.applySnapshot(1L, snapshot, listOf(1L))
        store.clearDone(1L)
        assertEquals(listOf("b"), store.statuses.value[1L]?.records?.map { it.id })
        // 全量快照仍带同一条 done：不显示、不再通知。
        assertTrue(store.applySnapshot(1L, snapshot, listOf(1L)).isEmpty())
        assertEquals(listOf("b"), store.statuses.value[1L]?.records?.map { it.id })
        // 该记录消失后再次 done 是新的一次：显示并通知。
        store.applySnapshot(1L, listOf(record("b", ProgramState.Working)), listOf(1L))
        assertEquals(
            listOf("a"),
            store.applySnapshot(1L, snapshot, listOf(1L)).map { it.id },
        )
        assertEquals(listOf("a", "b"), store.statuses.value[1L]?.records?.map { it.id })
    }

    @Test
    fun `clearDone keeps other states and is a no-op without done`() {
        val store = ProgramStatusStore()
        store.applySnapshot(1L, listOf(record("a", ProgramState.Error)), listOf(1L))
        store.clearDone(1L)
        assertEquals(ProgramState.Error, store.statuses.value[1L]?.aggregateState)
        store.clearDone(99L)
        assertEquals(ProgramState.Error, store.statuses.value[1L]?.aggregateState)
    }

    @Test
    fun `unknown session snapshot is ignored and retain prunes closed sessions`() {
        val store = ProgramStatusStore()
        assertTrue(
            store.applySnapshot(2L, listOf(record("a", ProgramState.Done)), listOf(1L)).isEmpty(),
        )
        assertNull(store.statuses.value[2L])
        store.applySnapshot(1L, listOf(record("a", ProgramState.Done)), listOf(1L))
        store.retainSessions(emptyList())
        assertTrue(store.statuses.value.isEmpty())
    }

    @Test
    fun `information flag needs title message kind or multiple records`() {
        assertFalse(
            SessionProgramStatus(listOf(record("a", ProgramState.Working, progress = 10)))
                .hasInformation,
        )
        assertFalse(
            SessionProgramStatus(listOf(record("a", ProgramState.Working, applicationName = "make")))
                .hasInformation,
        )
        assertTrue(
            SessionProgramStatus(listOf(record("a", ProgramState.Working, title = "构建")))
                .hasInformation,
        )
        assertTrue(
            SessionProgramStatus(listOf(record("a", ProgramState.Working, message = "等待输入")))
                .hasInformation,
        )
        assertTrue(
            SessionProgramStatus(listOf(record("a", ProgramState.Working, kind = "build")))
                .hasInformation,
        )
        assertTrue(
            SessionProgramStatus(
                listOf(record("a", ProgramState.Working), record("b", ProgramState.Done)),
            ).hasInformation,
        )
    }

    @Test
    fun `progress percent prefers aggregate record then urgency order`() {
        val status =
            SessionProgramStatus(
                listOf(
                    record("a", ProgramState.Working, progress = 40),
                    record("b", ProgramState.Blocked),
                ),
            )
        assertEquals(40, status.progressPercent)
        assertEquals(
            70,
            SessionProgramStatus(
                listOf(
                    record("a", ProgramState.Working, progress = 40),
                    record("b", ProgramState.Blocked, progress = 70),
                ),
            ).progressPercent,
        )
        assertNull(
            SessionProgramStatus(listOf(record("a", ProgramState.Working))).progressPercent,
        )
    }

    @Test
    fun `effective progress prefers osc 9-4 over program status`() {
        val status = SessionProgramStatus(listOf(record("a", ProgramState.Working, progress = 40)))
        assertEquals(
            SessionProgress.Determinate(40),
            SessionInfo(sessionId = 1L, programStatus = status).effectiveProgress,
        )
        assertEquals(
            SessionProgress.Indeterminate,
            SessionInfo(
                sessionId = 1L,
                progress = SessionProgress.Indeterminate,
                programStatus = status,
            ).effectiveProgress,
        )
        assertNull(SessionInfo(sessionId = 1L).effectiveProgress)
    }

    @Test
    fun `normalize drops idle blanks and duplicate ids keeping last`() {
        val normalized =
            normalizeProgramStatusRecords(
                listOf(
                    record("a", ProgramState.Working, title = "  "),
                    record("a", ProgramState.Blocked, title = "等待"),
                    record("b", ProgramState.Idle),
                    record("", ProgramState.Done),
                    record("", ProgramState.Error),
                ),
            )
        assertEquals(3, normalized.size)
        assertEquals(ProgramState.Blocked, normalized[0].state)
        assertEquals("等待", normalized[0].title)
        // 无 id 记录以位置补齐身份，互不顶替。
        assertEquals(listOf("#3", "#4"), normalized.drop(1).map { it.id })
    }

    @Test(expected = IllegalArgumentException::class)
    fun `normalize rejects out of range progress`() {
        normalizeProgramStatusRecords(listOf(record("a", ProgramState.Working, progress = 101)))
    }
}
