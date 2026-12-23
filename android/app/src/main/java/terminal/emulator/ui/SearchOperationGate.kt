package terminal.emulator.ui

import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

/**
 * 原生搜索操作的串行闸。
 *
 * 全局代际让排队者开跑前就发现自己已被更新的意图取代；按会话记录最新意图，使
 * 「离开会话时的清理」既不会被无关会话的新查询误杀（旧 needle 残留），也不会
 * 清掉同会话刚发出的新查询。
 */
internal class SearchOperationGate {
    private val latestGeneration = AtomicLong(0)
    private val latestBySession = ConcurrentHashMap<Long, Long>()

    /** 登记一次意图（查询或清理）并返回其代际：同会话后登记的意图取代先前的。 */
    fun beginIntent(sessionId: Long): Long {
        val generation = latestGeneration.incrementAndGet()
        latestBySession[sessionId] = generation
        return generation
    }

    /** 当前全局代际：只读操作（如上一个/下一个）据此判断结果是否已过期。 */
    fun latest(): Long = latestGeneration.get()

    /** 该代际是否仍是全局最新：过期者连 JNI 都不必跑。 */
    fun isLatest(generation: Long): Boolean = latestGeneration.get() == generation

    /** 该代际是否仍是此会话最新：清理只在自己未被同会话新意图取代时执行。 */
    fun isLatestForSession(sessionId: Long, generation: Long): Boolean = latestBySession[sessionId] == generation
}
