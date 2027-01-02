package terminal.emulator.runtime

import android.content.ClipData
import android.content.ClipDescription
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File
import java.io.IOException

/**
 * 拖入文件与剪贴板图片的路径转换。
 *
 * 外部 `content://` URI 的读权限只在复制期间有效，终端里必须留下真实路径：
 * 复制目标固定在 `context.cacheDir` 的私有子目录，文件名由来源 URI 决定，
 * 同一 URI 重复拖入覆盖同一文件而不是每次新增一份。
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class InputMediaTest {
    private lateinit var context: Context
    private lateinit var provider: BytesProvider

    @Before
    fun setUp() {
        context = ApplicationProvider.getApplicationContext()
        provider = Robolectric.setupContentProvider(BytesProvider::class.java, AUTHORITY)
    }

    @Test
    fun `file uri resolves to the existing path`() {
        val file = File(context.cacheDir, "sample.txt").apply { writeText("payload") }

        val resolved = InputMedia.resolveDroppedUri(context, Uri.fromFile(file))

        assertEquals(file.absolutePath, resolved)
    }

    @Test
    fun `missing file uri is rejected`() {
        val missing = Uri.fromFile(File(context.cacheDir, "absent.txt"))

        assertThrows(IOException::class.java) {
            InputMedia.resolveDroppedUri(context, missing)
        }
    }

    @Test
    fun `content uri is copied into the cache directory`() {
        provider.bytes = "image-bytes".toByteArray()
        provider.mimeType = "image/png"

        val resolved = InputMedia.resolveDroppedUri(context, contentUri("item/1"))

        val cached = File(resolved)
        assertTrue("复制结果必须在缓存目录内", cached.absolutePath.startsWith(context.cacheDir.absolutePath))
        assertEquals("image-bytes", cached.readText())
        assertEquals("png", cached.extension)
    }

    @Test
    fun `same content uri overwrites the same cached file`() {
        provider.bytes = "first".toByteArray()
        provider.mimeType = "image/png"
        val first = InputMedia.resolveDroppedUri(context, contentUri("item/1"))

        provider.bytes = "second".toByteArray()
        val second = InputMedia.resolveDroppedUri(context, contentUri("item/1"))

        assertEquals("同一 URI 不得每次新增缓存文件", first, second)
        assertEquals("second", File(second).readText())
    }

    @Test
    fun `the cache directory is bounded to the newest files`() {
        provider.bytes = "x".toByteArray()
        provider.mimeType = "image/png"
        repeat(InputMedia.CACHE_RETENTION + 5) { index ->
            InputMedia.resolveDroppedUri(context, contentUri("item/retention-$index"))
        }

        val cached = File(context.cacheDir, "dropped").listFiles()?.count { it.isFile } ?: 0
        assertTrue("缓存必须有上限（实际 $cached）", cached <= InputMedia.CACHE_RETENTION)
    }

    @Test
    fun `failed content copy leaves no partial cache file`() {
        provider.mimeType = "image/png"
        provider.failOpen = true

        assertThrows(IOException::class.java) {
            InputMedia.resolveDroppedUri(context, contentUri("item/fail"))
        }

        assertTrue(File(context.cacheDir, "dropped").listFiles().isNullOrEmpty())
    }

    @Test
    fun `blocked cache directory reports the underlying cause`() {
        val blocked = File(context.cacheDir, "dropped")
        blocked.parentFile?.mkdirs()
        blocked.writeText("not a directory")
        try {
            val error =
                assertThrows(IOException::class.java) {
                    InputMedia.resolveDroppedUri(context, contentUri("item/blocked"))
                }

            assertTrue(error.message?.contains("Failed to create cache directory") == true)
            assertTrue("底层 IOException 必须保留为 cause", error.cause is IOException)
        } finally {
            blocked.delete()
        }
    }

    @Test
    fun `clipboard images do not overwrite an earlier paste`() {
        provider.bytes = byteArrayOf(1, 2, 3)
        provider.mimeType = "image/png"
        val first = InputMedia.cacheClipboardImage(context, contentUri("clip/1"))

        provider.bytes = byteArrayOf(4, 5)
        val second = InputMedia.cacheClipboardImage(context, contentUri("clip/1"))

        assertTrue("每次粘贴必须是新文件", first != second)
        assertEquals(3, first.readBytes().size)
        assertEquals(2, second.readBytes().size)
    }

    @Test
    fun `unsupported scheme is rejected`() {
        val http = Uri.parse("https://example.com/image.png")

        assertThrows(IOException::class.java) {
            InputMedia.resolveDroppedUri(context, http)
        }
    }

    @Test
    fun `clipboard image is cached as an image file`() {
        provider.bytes = byteArrayOf(1, 2, 3)
        provider.mimeType = "image/jpeg"

        val cached = InputMedia.cacheClipboardImage(context, contentUri("clip/1"))

        assertTrue(cached.absolutePath.startsWith(context.cacheDir.absolutePath))
        assertEquals("jpg", cached.extension)
        assertEquals(3, cached.readBytes().size)
    }

    @Test
    fun `content copy over the byte limit is rejected and leaves no file`() {
        provider.bytes = ByteArray(1024)
        provider.mimeType = "image/png"

        assertThrows(IOException::class.java) {
            InputMedia.resolveDroppedUri(context, contentUri("item/too-large"), maxCopiedBytes = 128)
        }

        assertTrue(
            "超限中止不得留下半截缓存",
            File(context.cacheDir, "dropped").listFiles().isNullOrEmpty(),
        )
    }

    @Test
    fun `content copy exactly at the byte limit succeeds`() {
        provider.bytes = ByteArray(128)
        provider.mimeType = "image/png"

        val resolved = InputMedia.resolveDroppedUri(context, contentUri("item/exact"), maxCopiedBytes = 128)

        assertEquals(128L, resolved.copiedBytes)
        assertEquals(128, File(resolved.path).readBytes().size)
    }

    @Test
    fun `exhausted drop budget rejects content but file uri still resolves`() {
        provider.bytes = byteArrayOf(1)
        provider.mimeType = "image/png"
        assertThrows(IOException::class.java) {
            InputMedia.resolveDroppedUri(context, contentUri("item/no-budget"), maxCopiedBytes = 0)
        }

        val file = File(context.cacheDir, "direct.txt").apply { writeText("payload") }
        val resolved = InputMedia.resolveDroppedUri(context, Uri.fromFile(file), maxCopiedBytes = 0)
        assertEquals(file.absolutePath, resolved.path)
        assertEquals(0L, resolved.copiedBytes)
    }

    @Test
    fun `clipboard image over the byte limit is rejected and leaves no file`() {
        provider.bytes = ByteArray(1024)
        provider.mimeType = "image/png"

        assertThrows(IOException::class.java) {
            InputMedia.cacheClipboardImage(context, contentUri("clip/too-large"), maxBytes = 128)
        }

        assertTrue(
            "超限中止不得留下半截缓存",
            File(context.cacheDir, "clipboard-images").listFiles().isNullOrEmpty(),
        )
    }

    @Test
    fun `cache pruning bounds total bytes keeping the newest`() {
        val dir = File(context.cacheDir, "prune-bytes").apply { mkdirs() }
        val oldest = File(dir, "oldest").apply {
            writeBytes(ByteArray(100))
            setLastModified(1_000)
        }
        val middle = File(dir, "middle").apply {
            writeBytes(ByteArray(100))
            setLastModified(2_000)
        }
        val newest = File(dir, "newest").apply {
            writeBytes(ByteArray(100))
            setLastModified(3_000)
        }

        InputMedia.pruneCacheDir(dir, keep = 32, maxTotalBytes = 150)

        assertTrue("最新一份恒保留", newest.exists())
        assertFalse("总字节超限时次新也要删", middle.exists())
        assertFalse(oldest.exists())
    }

    @Test
    fun `dropped uris are capped to the item limit`() {
        val clipData = ClipData.newUri(context.contentResolver, "file", contentUri("item/0"))
        repeat(InputMedia.MAX_DROPPED_ITEMS + 5) { index ->
            clipData.addItem(ClipData.Item(contentUri("item/${index + 1}")))
        }

        assertEquals(InputMedia.MAX_DROPPED_ITEMS, InputMedia.droppedUris(clipData).size)
    }

    @Test
    fun `clipboard non image is rejected`() {
        provider.bytes = "text".toByteArray()
        provider.mimeType = "text/plain"

        assertThrows(IOException::class.java) {
            InputMedia.cacheClipboardImage(context, contentUri("clip/1"))
        }
    }

    @Test
    fun `shell quote keeps spaces and quotes literal`() {
        assertEquals("'/tmp/a b'", InputMedia.shellQuote("/tmp/a b"))
        assertEquals("'/tmp/it'\\''s'", InputMedia.shellQuote("/tmp/it's"))
        assertEquals("'/tmp/\$(rm -rf /)'", InputMedia.shellQuote("/tmp/\$(rm -rf /)"))
    }

    @Test
    fun `drop accepts uri list and image payloads only`() {
        assertTrue(InputMedia.acceptsDrop(description(ClipDescription.MIMETYPE_TEXT_URILIST)))
        assertTrue(InputMedia.acceptsDrop(description("image/png")))
        assertFalse(InputMedia.acceptsDrop(description(ClipDescription.MIMETYPE_TEXT_PLAIN)))
        assertFalse(InputMedia.acceptsDrop(null))
    }

    @Test
    fun `dropped uris skip items without uri`() {
        val clipData = ClipData.newUri(context.contentResolver, "file", contentUri("item/1"))
        clipData.addItem(ClipData.Item("plain text"))

        val uris = InputMedia.droppedUris(clipData)

        assertEquals(listOf(contentUri("item/1")), uris)
        assertEquals(emptyList<Uri>(), InputMedia.droppedUris(null))
    }

    private fun contentUri(path: String): Uri = Uri.parse("content://$AUTHORITY/$path")

    private fun description(vararg mimeTypes: String): ClipDescription = ClipDescription("drag", mimeTypes)

    /** 只提供字节与 MIME 的最小内容提供者：拖放路径只读这两项。 */
    private class BytesProvider : ContentProvider() {
        var bytes: ByteArray = ByteArray(0)
        var mimeType: String? = null
        var failOpen: Boolean = false

        override fun onCreate(): Boolean = true

        override fun query(
            uri: Uri,
            projection: Array<out String>?,
            selection: String?,
            selectionArgs: Array<out String>?,
            sortOrder: String?,
        ): Cursor? = null

        override fun getType(uri: Uri): String? = mimeType

        override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
            if (failOpen) throw IOException("provider unavailable")
            val file = File.createTempFile("input-media", ".bin")
            file.writeBytes(bytes)
            return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
        }

        override fun insert(uri: Uri, values: ContentValues?): Uri? = null

        override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = 0

        override fun update(
            uri: Uri,
            values: ContentValues?,
            selection: String?,
            selectionArgs: Array<out String>?,
        ): Int = 0
    }

    private companion object {
        private const val AUTHORITY = "test.input-media"
    }
}
