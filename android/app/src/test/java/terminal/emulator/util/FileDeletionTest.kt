package terminal.emulator.util

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.io.FileNotFoundException
import java.nio.file.Files

/**
 * 删除一棵目录树的安全约定：不跟随符号链接、不递归栈、已不在即成功。
 */
class FileDeletionTest {
    @Test
    fun `deleting a symlink to a directory leaves the target untouched`() {
        val target = File(tempRoot(), "target").apply { mkdirs() }
        val keep = File(target, "keep.txt").apply { writeText("keep") }
        val link = File(tempRoot(), "link")
        Files.createSymbolicLink(link.toPath(), target.toPath())

        deleteTreeWithoutFollowingSymlinks(link)

        assertFalse("符号链接本身没被删掉", Files.exists(link.toPath()))
        assertTrue("链接目标里的内容被删掉了", keep.exists())
    }

    @Test
    fun `deleting a self referential symlink does not recurse forever`() {
        val root = tempRoot()
        val loop = File(root, "loop")
        // 自指链接：`deleteRecursively` 会在这里打转到 StackOverflow。
        Files.createSymbolicLink(loop.toPath(), root.toPath())

        deleteTreeWithoutFollowingSymlinks(loop)

        assertFalse("自指链接没被删掉", Files.exists(loop.toPath()))
    }

    @Test
    fun `deleting a tree removes its files and directories`() {
        val root = tempRoot()
        val nested = File(root, "nested").apply { mkdirs() }
        File(nested, "file.txt").writeText("x")

        deleteTreeWithoutFollowingSymlinks(root)

        assertFalse("目录没被删掉", root.exists())
    }

    @Test
    fun `deleting an absent path reports success`() {
        val missing = File(tempRoot(), "missing")

        deleteTreeWithoutFollowingSymlinks(missing)
    }

    @Test
    fun `best effort deletion removes the tree and reports nothing`() {
        val root = tempRoot()
        val nested = File(root, "nested").apply { mkdirs() }
        File(nested, "file.txt").writeText("x")

        val failures = deleteTreeBestEffort(root)

        assertTrue("删干净的树不该有失败记录", failures.isEmpty())
        assertFalse("目录没被删掉", root.exists())
    }

    @Test
    fun `best effort deletion does not follow symlinks`() {
        val target = File(tempRoot(), "target").apply { mkdirs() }
        val keep = File(target, "keep.txt").apply { writeText("keep") }
        val link = File(tempRoot(), "link")
        Files.createSymbolicLink(link.toPath(), target.toPath())

        val failures = deleteTreeBestEffort(link)

        assertTrue("删链接不该有失败记录", failures.isEmpty())
        assertFalse("符号链接本身没被删掉", Files.exists(link.toPath()))
        assertTrue("链接目标里的内容被删掉了", keep.exists())
    }

    @Test
    fun `best effort deletion reports a probe failure instead of claiming success`() {
        val regularFile = File(tempRoot(), "file").apply { writeText("x") }
        // 父不是目录：探测报 ENOTDIR，而不是「不存在」——两者不可混同。
        val child = File(regularFile, "child")

        val failures = deleteTreeBestEffort(child)

        assertEquals("探测失败没有被记账", 1, failures.size)
        assertEquals(DeletionFailureReason.PROBE, failures.first().reason)
    }

    @Test
    fun `deleting a non empty directory reports failure`() {
        val root = tempRoot()
        val nested = File(root, "nested").apply { mkdirs() }
        File(nested, "file.txt").writeText("x")
        // 目录自身删不掉（内容还在），条目仍存在：按失败记账。
        val failure =
            try {
                deleteEntryOrFail(nested, "Failed to delete")
                null
            } catch (exception: FileNotFoundException) {
                exception
            }
        assertTrue("非空目录的删除没有报失败", failure is FileNotFoundException)
    }

    private fun tempRoot(): File =
        File(System.getProperty("java.io.tmpdir"), "file_deletion_${System.nanoTime()}").apply {
            mkdirs()
        }
}
