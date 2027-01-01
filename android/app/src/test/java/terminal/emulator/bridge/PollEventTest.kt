package terminal.emulator.bridge

import kotlinx.serialization.decodeFromString
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test
import terminal.emulator.ProgramState
import terminal.emulator.ProgramStatusRecord

/**
 * Verifies [pollEventJson] can decode the exact JSON shape Rust emits
 * (`native/src/event.rs`, `#[serde(tag = "event", rename_all = "snake_case")]`).
 *
 * Regression: the Json instance lacked `classDiscriminator =
 * "event"`, so kotlinx.serialization looked for the default "type" field,
 * rejected every event with "Class discriminator was missing", and the
 * poll loop dropped clipboard/exit silently — a dead
 * shell left the render thread running forever (emulator-verified).
 */
class PollEventTest {

    @Test
    fun `clipboard event decodes with event discriminator`() {
        val event: PollEvent =
            pollEventJson.decodeFromString("""{"event":"clipboard","session_id":7,"text":"hello"}""")
        assertEquals(PollEvent.Clipboard(sessionId = 7L, text = "hello"), event)
    }

    @Test
    fun `exit event decodes with event discriminator`() {
        val event: PollEvent =
            pollEventJson.decodeFromString("""{"event":"exit","session_id":7,"code":137}""")
        assertEquals(PollEvent.Exit(sessionId = 7L, code = 137), event)
    }

    @Test
    fun `desktop notification event decodes with event discriminator`() {
        val event: PollEvent =
            pollEventJson.decodeFromString(
                """{"event":"desktop_notification","session_id":7,"title":"构建","body":"完成"}""",
            )
        assertEquals(
            PollEvent.DesktopNotification(sessionId = 7L, title = "构建", body = "完成"),
            event,
        )
    }

    @Test
    fun `progress event decodes with state and optional percent`() {
        val set: PollEvent =
            pollEventJson.decodeFromString(
                """{"event":"progress","session_id":4,"state":"set","progress":42}""",
            )
        assertEquals(PollEvent.Progress(sessionId = 4L, state = "set", progress = 42), set)
        val remove: PollEvent =
            pollEventJson.decodeFromString(
                """{"event":"progress","session_id":4,"state":"remove","progress":null}""",
            )
        assertEquals(PollEvent.Progress(sessionId = 4L, state = "remove", progress = null), remove)
    }

    @Test
    fun `progress event missing state is rejected`() {
        try {
            val decoded =
                pollEventJson.decodeFromString<PollEvent>(
                    """{"event":"progress","session_id":4,"progress":42}""",
                )
            throw AssertionError("missing state must throw, decoded $decoded")
        } catch (_: kotlinx.serialization.SerializationException) {
            // State is required: defaulting to remove would silently hide a task bar.
        }
    }

    @Test
    fun `program status event decodes full snapshot records`() {
        val event: PollEvent =
            pollEventJson.decodeFromString(
                """{"event":"program_status","session_id":7,"records":[
                    {"id":"a","state":"working","kind":"build","progress":40,"app":"make","title":"构建","message":"编译中"},
                    {"id":"b","state":"idle"}]}""",
            )
        assertEquals(
            PollEvent.ProgramStatus(
                sessionId = 7L,
                records =
                listOf(
                    ProgramStatusRecord(
                        id = "a",
                        state = ProgramState.Working,
                        kind = "build",
                        progress = 40,
                        applicationName = "make",
                        title = "构建",
                        message = "编译中",
                    ),
                    ProgramStatusRecord(id = "b", state = ProgramState.Idle),
                ),
            ),
            event,
        )
    }

    @Test
    fun `program status record missing state is rejected`() {
        try {
            val decoded =
                pollEventJson.decodeFromString<PollEvent>(
                    """{"event":"program_status","session_id":7,"records":[{"id":"a"}]}""",
                )
            throw AssertionError("missing state must throw, decoded $decoded")
        } catch (_: kotlinx.serialization.SerializationException) {
            // State is required: defaulting would invent a program status.
        }
    }

    @Test
    fun `unknown fields are ignored`() {
        val event: PollEvent =
            pollEventJson.decodeFromString("""{"event":"clipboard","session_id":1,"text":"x","future_field":42}""")
        assertEquals(PollEvent.Clipboard(sessionId = 1L, text = "x"), event)
    }

    @Test
    fun `missing optional fields fall back to defaults`() {
        val event: PollEvent = pollEventJson.decodeFromString("""{"event":"clipboard"}""")
        assertEquals(PollEvent.Clipboard(sessionId = 0L, text = ""), event)
    }

    @Test
    fun `every rust event variant has a decodable discriminator`() {
        // Keep in sync with native/src/event.rs variant list. Decoding
        // must succeed for every discriminator the Rust side can emit.
        val samples =
            listOf(
                """{"event":"clipboard","session_id":1,"text":"x"}""",
                """{"event":"exit","session_id":1,"code":0}""",
                """{"event":"bell","session_id":1}""",
                """{"event":"clipboard_read","session_id":1,"request_id":2,"selection":"x"}""",
                """{"event":"desktop_notification","session_id":1,"title":"","body":"x"}""",
                """{"event":"progress","session_id":1,"state":"set","progress":10}""",
                """{"event":"program_status","session_id":1,"records":[]}""",
            )
        samples.forEach { sample ->
            // Decoding succeeding is the assertion: a missing/renamed
            // discriminator throws SerializationException here.
            assertNotNull(pollEventJson.decodeFromString<PollEvent>(sample))
        }
    }

    @Test
    fun `unknown discriminator is rejected`() {
        val thrown =
            try {
                val decoded =
                    pollEventJson.decodeFromString<PollEvent>("""{"event":"no_such_event","session_id":1}""")
                throw AssertionError("unknown event discriminator must throw, decoded $decoded")
            } catch (exception: kotlinx.serialization.SerializationException) {
                exception
            }
        // A renamed Rust discriminator must surface here so Kotlin's
        // decoder learns about it instead of silently misreading events.
        assertNotNull("unknown event discriminator must throw", thrown)
    }
}
