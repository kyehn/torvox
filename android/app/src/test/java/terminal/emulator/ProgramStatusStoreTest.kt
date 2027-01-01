package terminal.emulator

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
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

    @Test
    fun `capsule prefers message then differing title`() {
        // msg 存在：胶囊用 msg（哪怕 title 也存在且不同）。
        assertEquals(
            "等待输入",
            SessionProgramStatus(
                listOf(record("a", ProgramState.Blocked, title = "构建", message = "等待输入")),
            ).capsuleText("~"),
        )
        // 无 msg、title 与会话标题不同：胶囊用 title。
        assertEquals(
            "构建",
            SessionProgramStatus(listOf(record("a", ProgramState.Working, title = "构建")))
                .capsuleText("~"),
        )
        // title 与会话标题相同：不重复显示。
        assertNull(
            SessionProgramStatus(listOf(record("a", ProgramState.Working, title = "~")))
                .capsuleText("~"),
        )
        // 两者皆无：无胶囊。次级记录的 msg / title 不回退混入聚合记录的胶囊。
        assertNull(
            SessionProgramStatus(listOf(record("a", ProgramState.Working))).capsuleText("~"),
        )
        assertNull(
            SessionProgramStatus(
                listOf(
                    record("a", ProgramState.Blocked),
                    record("b", ProgramState.Working, message = "次级"),
                ),
            ).capsuleText("~"),
        )
        assertNull(
            SessionProgramStatus(
                listOf(
                    record("a", ProgramState.Blocked),
                    record("b", ProgramState.Working, title = "次级标题"),
                ),
            ).capsuleText("~"),
        )
        // 聚合 title 与会话标题相同：同样不回退次级记录的 msg / title。
        assertNull(
            SessionProgramStatus(
                listOf(
                    record("a", ProgramState.Blocked, title = "~"),
                    record("b", ProgramState.Working, title = "次级标题", message = "次级"),
                ),
            ).capsuleText("~"),
        )
        // 聚合记录有可用文本时用聚合的，不被次级记录的 msg 顶替。
        assertEquals(
            "聚合标题",
            SessionProgramStatus(
                listOf(
                    record("a", ProgramState.Blocked, title = "聚合标题"),
                    record("b", ProgramState.Working, message = "次级"),
                ),
            ).capsuleText("~"),
        )
        assertEquals(
            "聚合消息",
            SessionProgramStatus(
                listOf(
                    record("a", ProgramState.Blocked, message = "聚合消息"),
                    record("b", ProgramState.Working, message = "次级"),
                ),
            ).capsuleText("~"),
        )
        // 同级多条时聚合取快照中靠前一条，胶囊随之取该条而非同级后到者。
        assertNull(
            SessionProgramStatus(
                listOf(
                    record("a", ProgramState.Blocked),
                    record("b", ProgramState.Blocked, message = "同级后到"),
                ),
            ).capsuleText("~"),
        )
    }

    @Test
    fun `raw lines keep protocol names and verbatim values`() {
        assertEquals(
            listOf(
                "state=blocked",
                "kind=build",
                "progress=40",
                "app=make",
                "title=构建 目标",
                "msg=等待 输入",
            ),
            programStatusRawLines(
                record(
                    "a",
                    ProgramState.Blocked,
                    kind = "build",
                    progress = 40,
                    applicationName = "make",
                    title = "构建 目标",
                    message = "等待 输入",
                ),
            ),
        )
        // 缺失字段不占行；状态用原始协议名不翻译。
        assertEquals(
            listOf("state=done"),
            programStatusRawLines(record("a", ProgramState.Done)),
        )
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun `throttle latest emits leading value and coalesces bursts`() = runTest {
        val source = MutableStateFlow(0)
        val seen = mutableListOf<Int>()
        val job = launch { source.throttleLatest(100L).collect { seen.add(it) } }
        runCurrent()
        assertEquals(listOf(0), seen)
        // 间隔内连发：只保留最新，间隔满后才发出。
        source.value = 1
        source.value = 2
        runCurrent()
        assertEquals(listOf(0), seen)
        advanceTimeBy(100L)
        runCurrent()
        assertEquals(listOf(0, 2), seen)
        // 下一窗口内到达的值同样等窗口结束，不提前、不丢失。
        source.value = 3
        runCurrent()
        assertEquals(listOf(0, 2), seen)
        advanceTimeBy(100L)
        runCurrent()
        assertEquals(listOf(0, 2, 3), seen)
        job.cancel()
    }
}
