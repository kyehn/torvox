package terminal.emulator

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** 只隐藏编辑器的数字让位文件，用户同后缀的备份照常可见。 */
class EditorRollbackNameTest {
    @Test
    fun `the editor's numeric rollback file is hidden`() {
        assertTrue(isEditorRollbackName("15398985.rollback"))
    }

    @Test
    fun `a user backup with the same suffix stays visible`() {
        assertFalse(isEditorRollbackName("config.rollback"))
        assertFalse(isEditorRollbackName("2024-notes.rollback"))
    }

    @Test
    fun `a bare suffix is not the editor's file`() {
        assertFalse(isEditorRollbackName(".rollback"))
        assertFalse(isEditorRollbackName("rollback"))
    }

    @Test
    fun `non ascii digits are not the editor's file`() {
        assertFalse(isEditorRollbackName("\u0661\u0662\u0663.rollback"))
    }
}
