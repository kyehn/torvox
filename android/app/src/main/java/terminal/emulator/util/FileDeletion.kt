package terminal.emulator.util

import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.NoSuchFileException
import java.nio.file.attribute.BasicFileAttributes

/**
 * 删除失败的原因。
 */
internal enum class DeletionFailureReason(val token: String) {
    /** 探测条目属性失败：无从判断它是什么、是否还在。 */
    PROBE("probe"),

    /** 列举目录内容失败：目录里还有什么无从得知。 */
    LIST("list"),

    /** 删除条目本身失败。 */
    DELETE("delete"),
}

/**
 * 一次删除失败。
 *
 * [detail] 含完整路径：把它写进日志或异常消息之前，自行决定是否外泄——引导安装器的
 * 条目名来自用户提供的归档，带全路径会泄露到 logcat。
 */
internal data class DeletionFailure(val entry: File, val reason: DeletionFailureReason, val detail: String)

/**
 * 删除一棵目录树：不跟随符号链接、不递归栈；失败逐条记账并继续删其余条目。
 *
 * `File.deleteRecursively()` 两样都做不到：它判目录用的是 `File.isDirectory()`——
 * 跟随符号链接，于是指向目录的链接会让遍历走进**链接目标**并删掉目标里的内容
 * （链接本身删除成功，调用方看不出任何异常）；它还靠递归实现，`ln -s . loop` 这类
 * 自指链接会让递归打转到 StackOverflow，而 StackOverflowError 绕过 catch，整进程崩溃。
 *
 * 本实现是显式栈的先序遍历：链接只删 inode 自身，目录自底向上删，深度再大也不爆栈。
 *
 * 尽力而为：一处删不掉不应让整棵树留在原地，故失败只记账并继续删其余条目。
 * 返回失败列表：空列表即「全部删净」。条目本就不存在视为成功——删除的后置条件
 * 是「不再存在」，已满足就没有失败可言。
 */
internal fun deleteTreeBestEffort(root: File): List<DeletionFailure> {
    val failures = mutableListOf<DeletionFailure>()
    val directories = ArrayList<File>()
    val pending = ArrayDeque<File>()
    pending.addLast(root)
    while (pending.isNotEmpty()) {
        val current = pending.removeLast()
        val attributes =
            try {
                probeEntry(current)
            } catch (failure: FileNotFoundException) {
                // 探测失败不是「不在」：条目还在，只是判不出它是什么——按未删记账。
                failures +=
                    DeletionFailure(
                        current,
                        DeletionFailureReason.PROBE,
                        failure.message ?: "Failed to probe '${current.path}'",
                    )
                continue
            } ?: continue
        if (attributes.isSymbolicLink || !attributes.isDirectory) {
            deleteEntry(current, "Failed to delete", failures)
            continue
        }
        directories.add(current)
        // 列举失败不是「目录为空」：内容还在，目录删不掉，如实报错。
        val children = current.listFiles()
        if (children == null) {
            failures +=
                DeletionFailure(
                    current,
                    DeletionFailureReason.LIST,
                    "Failed to list '${current.path}'",
                )
            continue
        }
        children.forEach { pending.addLast(it) }
    }
    // 逆序删目录：子目录必定在父目录之后被访问，逆序即保证子先于父。
    for (index in directories.indices.reversed()) {
        deleteEntry(directories[index], "Failed to delete directory", failures)
    }
    return failures
}

/**
 * 删除一棵目录树；删不掉时抛 [FileNotFoundException]。
 *
 * 严格模式：任何一处删不掉都算失败，抛出的异常带第一条失败的原因与诊断。
 * 条目本就不存在视为成功——删除的后置条件是「不再存在」，未满足即失败。
 */
internal fun deleteTreeWithoutFollowingSymlinks(root: File) {
    val failure = deleteTreeBestEffort(root).firstOrNull() ?: return
    throw FileNotFoundException(failure.detail)
}

/** 删除单个条目；失败（删不掉且仍在）时把原因记进 [failures]。 */
private fun deleteEntry(entry: File, message: String, failures: MutableList<DeletionFailure>) {
    try {
        deleteEntryOrFail(entry, message)
    } catch (failure: FileNotFoundException) {
        failures +=
            DeletionFailure(
                entry,
                DeletionFailureReason.DELETE,
                failure.message ?: "$message '${entry.path}'",
            )
    }
}

/**
 * 删除单个条目；条目已不在时视为成功，删不掉时抛 [FileNotFoundException]。
 *
 * 真机 logcat 实证：文件管理器「覆盖」＝先删目标再拷入，而它缓存的列表里常有
 * 终端侧 `rm` 掉的**幽灵行**——删幽灵时目标已不存在，此前的实现抛 IOException，
 * 跨 Binder 变成 RuntimeException（`exists=false` 那两条未捕获异常即此），
 * 客户端只能报操作失败。删除的后置条件是「不再存在」，已满足就没有失败可言。
 * 确实删不掉（权限、目录非空）时抛 [FileNotFoundException]：框架
 * `DocumentsProvider.call` 只把这一种类型原样转交，其余一律包成 RuntimeException。
 *
 * 「已不在」由 [probeEntry] 判定：条目不存在返回 null（成功），探测失败则抛异常
 * （失败）。用 `Files.exists` 判定会把 IO 错误一并当成「不在」——探测失败被记成
 * 删除成功，调用方据此给出的「已清除」提示遂成假话。
 */
internal fun deleteEntryOrFail(target: File, message: String) {
    if (target.delete()) return
    if (probeEntry(target) == null) return
    throw FileNotFoundException(
        "$message '${target.path}' " +
            "(exists=${target.exists()}, isDirectory=${target.isDirectory()}, " +
            "canWrite=${target.canWrite()}, isSymlink=${Files.isSymbolicLink(target.toPath())})",
    )
}

/**
 * 探测一个条目：返回其属性；条目不存在时返回 null。
 *
 * 探测用 `readAttributes` 而非 `File.exists()`/`Files.exists()`：后两者遇 IO 错误即
 * 返回 false，于是「探测失败」与「不存在」无从区分。
 *
 * 不跟随链接（NOFOLLOW_LINKS）：链接自身就是待删的对象，跟随它会把链接目标的属性
 * 当成链接的属性。
 */
private fun probeEntry(file: File): BasicFileAttributes? = try {
    Files.readAttributes(
        file.toPath(),
        BasicFileAttributes::class.java,
        LinkOption.NOFOLLOW_LINKS,
    )
} catch (error: NoSuchFileException) {
    null
} catch (error: IOException) {
    throw FileNotFoundException("Failed to probe '${file.path}' (${error.message})")
} catch (error: SecurityException) {
    throw FileNotFoundException("Failed to probe '${file.path}' (${error.message})")
}
