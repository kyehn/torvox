package terminal.emulator.remote

/** kitty Remote Control 的帧编解码。
 *
 * 监听在 Linux abstract socket 上，报文是 DCS 包裹的 JSON：
 * `ESC P @kitty-cmd <JSON> ESC \`
 * 同一连接可包含多帧（流水线）；一帧可分多次读完。
 *
 * 不接受任何其它数据：帧前的字节被忽略，帧间的字节被丢弃，
 * 只认 `\x1bP@kitty-cmd ... \x1b\\`。
 */
internal object KittyProtocol {
    private const val ESC: Byte = 0x1b
    private const val CTRL_BACKSLASH: Byte = 0x5c
    private const val PREFIX = "@kitty-cmd"

    /** 单帧负载上限：超限即判该连接失效。 */
    const val MAX_FRAME_BYTES: Int = 1 shl 20

    private val FRAME_START: ByteArray =
        byteArrayOf(ESC, 'P'.code.toByte()) + PREFIX.toByteArray(Charsets.US_ASCII)
    private val FRAME_END: ByteArray = byteArrayOf(ESC, CTRL_BACKSLASH)

    /** 包裹进一帧并返回可直接写出的字节。 */
    fun encode(body: ByteArray): ByteArray {
        val out = ByteArray(FRAME_START.size + body.size + FRAME_END.size)
        System.arraycopy(FRAME_START, 0, out, 0, FRAME_START.size)
        System.arraycopy(body, 0, out, FRAME_START.size, body.size)
        System.arraycopy(FRAME_END, 0, out, FRAME_START.size + body.size, FRAME_END.size)
        return out
    }

    /** 拼接 DCS 帧；调用方保证 body 是合法 UTF-8 JSON。 */
    fun encodeFrame(body: String): ByteArray = encode(body.toByteArray(Charsets.UTF_8))

    /** 增量解码器：把字节流切为完整的帧负载，容忍半包与粘包。 */
    class Decoder {
        private var buf = ByteArray(INITIAL_CAPACITY)
        private var size = 0

        /**
         * 下一个 FRAME_END 的搜索起点（相对 [buf]）。
         *
         * 未收满的帧会在多次 [accept] 之间保留：没有这个偏移时每次喂入都从帧首重扫
         * 整个已积累的负载，1 MiB 帧按 8 KiB 分片喂入即约 128 次 × 平均 512 KiB
         * 的无效扫描。它只会前移；找不到帧起始或帧完成时归零。
         */
        private var endScanFrom = 0

        /** 一旦为真，说明帧超限，连接必须关闭。 */
        var overflow: Boolean = false
            private set

        /**
         * 喂入字节；返回本次得到的所有完整帧（UTF-8 JSON 字节）。
         *
         * 用读偏移在同一缓冲里推进，整批只在末尾压缩一次：逐帧 `compact` 会让
         * 一包多帧的输入退化成 O(n²)。
         */
        fun accept(data: ByteArray): List<ByteArray> {
            if (overflow) return emptyList()
            ensureCapacity(size + data.size)
            System.arraycopy(data, 0, buf, size, data.size)
            size += data.size
            val frames = ArrayList<ByteArray>(4)
            var offset = 0
            while (true) {
                val start = indexOf(FRAME_START, offset)
                if (start < 0) {
                    // 尾部可能只是帧起始的一部分标记，保留它。
                    offset = maxOf(offset, size - PREFIX_KEEP)
                    endScanFrom = 0
                    break
                }
                val end = indexOf(FRAME_END, maxOf(start + FRAME_START.size, endScanFrom))
                if (end < 0) {
                    if (size - (start + FRAME_START.size) > MAX_FRAME_BYTES) overflow = true
                    offset = start
                    // 重叠边界：只有最后一个 needle-1 字节起的匹配可能尚未检查。
                    endScanFrom = maxOf(start + FRAME_START.size, size - (FRAME_END.size - 1))
                    break
                }
                val payloadSize = end - (start + FRAME_START.size)
                if (payloadSize > MAX_FRAME_BYTES) {
                    overflow = true
                    offset = start
                    break
                }
                frames.add(buf.copyOfRange(start + FRAME_START.size, end))
                offset = end + FRAME_END.size
                endScanFrom = 0
            }
            compact(offset)
            return frames
        }

        private fun indexOf(needle: ByteArray, from: Int): Int {
            val last = size - needle.size
            if (last < from) return -1
            outer@ for (i in from..last) {
                for (j in needle.indices) {
                    if (buf[i + j] != needle[j]) continue@outer
                }
                return i
            }
            return -1
        }

        private fun compact(drop: Int) {
            if (drop <= 0) return
            System.arraycopy(buf, drop, buf, 0, size - drop)
            size -= drop
            endScanFrom = maxOf(0, endScanFrom - drop)
            // 大帧读完后收缩到实际需要的量级：缓冲只增不减会让长连接一直占着峰值。
            if (buf.size > SHRINK_THRESHOLD && size <= buf.size / 4) {
                buf = buf.copyOf(maxOf(INITIAL_CAPACITY, size * 2))
            }
        }

        private fun ensureCapacity(need: Int) {
            if (buf.size < need) {
                buf = buf.copyOf(maxOf(need, buf.size * 2))
            }
        }

        private companion object {
            private const val INITIAL_CAPACITY = 1 shl 12
            private const val SHRINK_THRESHOLD = 1 shl 18

            /** 帧起始标记的前缀最大长度（不含完整前缀本身）。 */
            // FRAME_START 是运行时构造的 val（byteArrayOf + 拼接），Kotlin 不允许
            // const val 引用非编译期常量，故这里只能是普通 val。
            private val PREFIX_KEEP = FRAME_START.size - 1
        }
    }
}
