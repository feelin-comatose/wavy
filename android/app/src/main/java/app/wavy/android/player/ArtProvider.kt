package app.wavy.android.player

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.os.ParcelFileDescriptor
import android.util.Size
import app.wavy.android.data.Store
import app.wavy.android.net.Http
import okhttp3.Request
import java.io.File
import java.io.FileNotFoundException
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap

/**
 * Small covers for Android Auto: it only loads artwork from content:// addresses, not from the web,
 * and can't read the phone's album art itself. Each cover (a YouTube thumbnail, a link, the phone's album art)
 * is fetched once, shrunk to [SIZE] px and kept in cache/art/. Only covers of known songs are served:
 * the address is a hash, looked up among the covers handed out and the library's covers.
 */
class ArtProvider : ContentProvider() {
    companion object {
        /** Android Auto shows covers at most ~320–480 px */
        const val SIZE = 320
        private const val MAX_FILES = 400
        private val known = ConcurrentHashMap<String, String>()

        private fun hash(s: String) = MessageDigest.getInstance("SHA-1").digest(s.toByteArray()).joinToString("") { "%02x".format(it) }.take(24)

        /** content:// address of a small copy of the cover (http link or content:// of the phone). */
        fun uri(ctx: Context, src: String?): Uri? {
            if (src.isNullOrEmpty()) return null
            val h = hash(src)
            known[h] = src
            return Uri.parse("content://${ctx.packageName}.art/$h")
        }

        /** After a restart the table is empty: look the hash up among the library's covers. */
        private fun find(h: String): String? {
            known[h]?.let { return it }
            val l = Store.lib.value
            val all = l.tracks.values.asSequence().flatMap { sequenceOf(it.thumb, it.cover) } + l.anime.asSequence().map { it.poster }
            return all.filterNotNull().firstOrNull { hash(it) == h }?.also { known[h] = it }
        }
    }

    override fun onCreate() = true

    private fun dir(ctx: Context) = File(ctx.cacheDir, "art").apply { mkdirs() }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        val ctx = context ?: throw FileNotFoundException()
        val h = uri.lastPathSegment?.takeIf { it.matches(Regex("[0-9a-f]{24}")) } ?: throw FileNotFoundException(uri.toString())
        val f = File(dir(ctx), "$h.jpg")
        if (!f.isFile) {
            Store.init(ctx)
            val src = find(h) ?: throw FileNotFoundException(uri.toString())
            val bmp = runCatching { load(ctx, src) }.getOrNull() ?: throw FileNotFoundException(src)
            val tmp = File(f.parentFile, "$h.${Thread.currentThread().id}.tmp")
            tmp.outputStream().use { bmp.compress(Bitmap.CompressFormat.JPEG, 85, it) }
            tmp.renameTo(f)
            trim(f.parentFile!!)
        }
        return ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    /** The picture, shrunk so its smaller side is about [SIZE] px. */
    private fun load(ctx: Context, src: String): Bitmap? {
        val u = Uri.parse(src)
        val bytes = when (u.scheme) {
            "http", "https" -> Http.client.newCall(Request.Builder().url(src).header("User-Agent", Http.UA).build()).execute().use { r ->
                if (!r.isSuccessful) null else r.body?.bytes()
            }
            "content", "file" -> runCatching { ctx.contentResolver.openInputStream(u)?.use { it.readBytes() } }.getOrNull()
            else -> null
        }
        bytes?.let { decode(it) }?.let { return it }
        // a phone video: its frame (Android 10+)
        if (u.scheme == "content" && Build.VERSION.SDK_INT >= 29) return runCatching { ctx.contentResolver.loadThumbnail(u, Size(SIZE, SIZE), null) }.getOrNull()
        return null
    }

    private fun decode(b: ByteArray): Bitmap? {
        val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(b, 0, b.size, o)
        if (o.outWidth <= 0) return null
        var s = 1
        while (minOf(o.outWidth, o.outHeight) / (s * 2) >= SIZE) s *= 2
        val bmp = BitmapFactory.decodeByteArray(b, 0, b.size, BitmapFactory.Options().apply { inSampleSize = s }) ?: return null
        val k = SIZE.toFloat() / minOf(bmp.width, bmp.height)
        return if (k < 1f) Bitmap.createScaledBitmap(bmp, (bmp.width * k).toInt().coerceAtLeast(1), (bmp.height * k).toInt().coerceAtLeast(1), true) else bmp
    }

    /** Keep the newest [MAX_FILES] covers. */
    private fun trim(d: File) {
        val files = d.listFiles { f -> f.name.endsWith(".jpg") } ?: return
        if (files.size <= MAX_FILES) return
        files.sortedBy { it.lastModified() }.take(files.size - MAX_FILES).forEach { it.delete() }
    }

    override fun getType(uri: Uri) = "image/jpeg"
    override fun query(uri: Uri, p: Array<out String>?, s: String?, a: Array<out String>?, o: String?): Cursor? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, s: String?, a: Array<out String>?) = 0
    override fun update(uri: Uri, v: ContentValues?, s: String?, a: Array<out String>?) = 0
}
