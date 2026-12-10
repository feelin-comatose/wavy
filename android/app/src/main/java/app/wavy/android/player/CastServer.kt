package app.wavy.android.player

import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.net.Inet4Address
import java.net.InetAddress
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.net.URLDecoder
import java.net.URLEncoder
import java.security.SecureRandom

/**
 * A small HTTP server on the phone that a Chromecast pulls the current songs from.
 * YouTube links only work from the phone's own IP, and the phone's files (content://) aren't reachable from outside,
 * so the cast device asks the phone and the phone fetches (or reads) the audio for it. Range requests make seeking work.
 *
 * Addresses: /<token>/<kind>/<track id>; the random token keeps other devices on the Wi-Fi from reading the library.
 * No Android types here, so it can be unit-tested.
 */
class CastServer(private val bodyFor: (kind: String, id: String) -> Body?) {
    /** What is sent: opened at a byte position, read to the end. */
    interface Body {
        /** MIME type for Content-Type */
        val type: String
        /** Start at `position`; returns how many bytes are left, or -1 if unknown (a radio stream). */
        fun open(position: Long): Long
        /** Like InputStream.read: -1 at the end. */
        fun read(buf: ByteArray, off: Int, len: Int): Int
        fun close()
    }

    val token: String = ByteArray(12).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }
    @Volatile private var sock: ServerSocket? = null
    val port: Int get() = sock?.localPort ?: 0

    /** The path of a track's audio ("a") or cover ("art"). */
    fun path(kind: String, id: String) = "/$token/$kind/" + URLEncoder.encode(id, "UTF-8")

    fun start(bind: InetAddress? = null): CastServer {
        if (sock != null) return this
        val s = ServerSocket(0, 16, bind)
        sock = s
        Thread({
            while (!s.isClosed) {
                val c = try { s.accept() } catch (e: Exception) { break }
                Thread({ runCatching { c.use(::handle) } }, "wavy-cast-conn").apply { isDaemon = true; start() }
            }
        }, "wavy-cast-server").apply { isDaemon = true; start() }
        return this
    }

    fun stop() { runCatching { sock?.close() }; sock = null }

    private fun handle(c: Socket) {
        c.soTimeout = 30_000
        val input = BufferedInputStream(c.getInputStream())
        val request = readLine(input) ?: return
        val headers = HashMap<String, String>()
        while (true) {
            val l = readLine(input) ?: return
            if (l.isEmpty()) break
            val i = l.indexOf(':')
            if (i > 0) headers[l.substring(0, i).trim().lowercase()] = l.substring(i + 1).trim()
        }
        val out = c.getOutputStream()
        fun reply(status: String, extra: String = "") =
            out.write("HTTP/1.1 $status\r\n${extra}Content-Length: 0\r\nConnection: close\r\n\r\n".toByteArray(Charsets.ISO_8859_1))
        val parts = request.split(' ')
        val method = parts.getOrNull(0) ?: return
        if (method != "GET" && method != "HEAD") return reply("405 Method Not Allowed")
        val seg = (parts.getOrNull(1) ?: "").substringBefore('?').split('/')
        // "", token, kind, id
        if (seg.size != 4 || seg[1] != token) return reply("404 Not Found")
        val body = bodyFor(seg[2], URLDecoder.decode(seg[3], "UTF-8")) ?: return reply("404 Not Found")
        try {
            var range = parseRange(headers["range"])
            // "the last n bytes": the size is needed first
            if (range != null && range.first < 0) {
                val total = body.open(0).also { body.close() }
                if (total < 0) range = null else range = maxOf(0L, total + range.first) to null
            }
            val start = range?.first ?: 0L
            val left = try { body.open(start) } catch (e: Exception) {
                return reply(if (start > 0) "416 Range Not Satisfiable" else "502 Bad Gateway")
            }
            val total = if (left >= 0) start + left else -1L
            if (total >= 0 && start >= total && total > 0) return reply("416 Range Not Satisfiable", "Content-Range: bytes */$total\r\n")
            val end = if (total >= 0) minOf(range?.second ?: (total - 1), total - 1) else -1L
            val h = StringBuilder()
            when {
                range != null && total >= 0 -> h.append("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes $start-$end/$total\r\nContent-Length: ${end - start + 1}\r\n")
                total >= 0 -> h.append("HTTP/1.1 200 OK\r\nContent-Length: $total\r\n")
                else -> h.append("HTTP/1.1 200 OK\r\n")
            }
            if (total >= 0) h.append("Accept-Ranges: bytes\r\n")
            h.append("Content-Type: ${body.type}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n")
            out.write(h.toString().toByteArray(Charsets.ISO_8859_1))
            if (method == "GET") {
                var want = if (end >= 0) end - start + 1 else Long.MAX_VALUE
                val buf = ByteArray(64 * 1024)
                while (want > 0) {
                    val n = body.read(buf, 0, minOf(buf.size.toLong(), want).toInt())
                    if (n < 0) break
                    out.write(buf, 0, n)
                    want -= n
                }
            }
            out.flush()
        } finally { runCatching { body.close() } }
    }

    companion object {
        /**
         * The Range header: "bytes=a-b" → (a, b), "bytes=a-" → (a, null), "bytes=-n" → (-n, null) (the last n bytes).
         * null if there's none or it's not something we serve (several ranges).
         */
        fun parseRange(h: String?): Pair<Long, Long?>? {
            val v = h?.trim()?.takeIf { it.startsWith("bytes=", ignoreCase = true) }?.substring(6)?.trim() ?: return null
            if (',' in v) return null
            val a = v.substringBefore('-').trim()
            val b = v.substringAfter('-', "").trim()
            if (a.isEmpty()) return b.toLongOrNull()?.takeIf { it > 0 }?.let { -it to null }
            val s = a.toLongOrNull() ?: return null
            val e = if (b.isEmpty()) null else b.toLongOrNull()?.takeIf { it >= s } ?: return null
            return s to e
        }

        /** The phone's address on the local network (Wi-Fi, Ethernet or its own hotspot), null if there's none. */
        fun lanAddress(): String? {
            val all = runCatching { NetworkInterface.getNetworkInterfaces()?.toList() }.getOrNull() ?: return null
            val found = all.filter { runCatching { it.isUp && !it.isLoopback }.getOrDefault(false) }.flatMap { ni ->
                ni.inetAddresses.toList().filterIsInstance<Inet4Address>().filter { it.isSiteLocalAddress }.map { ni.name to it.hostAddress }
            }
            // Wi-Fi first, then wired, then anything (mobile data is rarely a private address the cast device could reach)
            return (found.firstOrNull { it.first.startsWith("wlan") } ?: found.firstOrNull { it.first.startsWith("eth") || it.first.startsWith("ap") } ?: found.firstOrNull())?.second
        }

        private fun readLine(i: InputStream): String? {
            val b = ByteArrayOutputStream()
            while (true) {
                val c = i.read()
                if (c < 0) return if (b.size() == 0) null else b.toString("ISO-8859-1")
                if (c == '\n'.code) return b.toString("ISO-8859-1").removeSuffix("\r")
                if (b.size() > 8192) return null
                b.write(c)
            }
        }
    }
}
