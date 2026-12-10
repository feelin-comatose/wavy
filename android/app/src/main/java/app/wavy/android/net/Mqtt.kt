package app.wavy.android.net

import app.wavy.android.data.Together
import app.wavy.android.data.Together.RelayEvent
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString
import java.io.ByteArrayOutputStream
import java.net.URI
import java.net.URLDecoder
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * A tiny MQTT 3.1.1 client over WebSocket — the relay for "Listen together" (the same as core/src/mqtt.rs).
 * Connect, subscribe to one topic, publish and receive QoS 0, keep-alive; reconnects by itself.
 * The URL may carry a user and password: wss://user:password@host:port/path.
 */
object Mqtt {
    private fun str(out: ByteArrayOutputStream, s: ByteArray) { out.write(s.size shr 8); out.write(s.size and 0xff); out.write(s) }

    private fun packet(kind: Int, body: ByteArray): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(kind)
        var n = body.size
        do { var b = n % 128; n /= 128; if (n > 0) b = b or 0x80; out.write(b) } while (n > 0)
        out.write(body)
        return out.toByteArray()
    }

    fun connect(clientId: String, user: String?, pass: String?, keepalive: Int): ByteArray {
        val b = ByteArrayOutputStream()
        str(b, "MQTT".toByteArray()); b.write(4)
        var flags = 0x02
        if (user != null) flags = flags or 0x80
        if (pass != null) flags = flags or 0x40
        b.write(flags); b.write(keepalive shr 8); b.write(keepalive and 0xff)
        str(b, clientId.toByteArray())
        user?.let { str(b, it.toByteArray()) }
        pass?.let { str(b, it.toByteArray()) }
        return packet(0x10, b.toByteArray())
    }

    fun subscribe(id: Int, topic: String): ByteArray {
        val b = ByteArrayOutputStream()
        b.write(id shr 8); b.write(id and 0xff); str(b, topic.toByteArray()); b.write(0)
        return packet(0x82, b.toByteArray())
    }

    fun publish(topic: String, payload: ByteArray): ByteArray {
        val b = ByteArrayOutputStream()
        str(b, topic.toByteArray()); b.write(payload)
        return packet(0x30, b.toByteArray())
    }

    val PINGREQ = byteArrayOf(0xC0.toByte(), 0)
    val DISCONNECT = byteArrayOf(0xE0.toByte(), 0)

    sealed interface In { data class ConnAck(val rc: Int) : In; data object SubAck : In; class Publish(val topic: String, val payload: ByteArray) : In; data class Other(val kind: Int) : In }

    /** Take whole packets from the front of `buf` (WebSocket frames may split or join them); the rest stays. */
    fun parse(buf: ByteArrayOutputStream): List<In> {
        val out = ArrayList<In>()
        var data = buf.toByteArray()
        while (data.size >= 2) {
            var len = 0; var mul = 1; var i = 1
            var complete = false
            while (i < data.size) {
                val b = data[i].toInt() and 0xff
                len += (b and 0x7f) * mul; mul *= 128; i++
                if (b and 0x80 == 0) { complete = true; break }
                if (i > 4) throw IllegalStateException("bad MQTT length")
            }
            if (!complete || data.size < i + len) break
            val kind = data[0].toInt() and 0xff
            val body = data.copyOfRange(i, i + len)
            data = data.copyOfRange(i + len, data.size)
            out += when (kind shr 4) {
                2 -> In.ConnAck(if (body.size > 1) body[1].toInt() and 0xff else 0xff)
                9 -> In.SubAck
                3 -> {
                    val tl = ((body[0].toInt() and 0xff) shl 8) or (body[1].toInt() and 0xff)
                    val qos = (kind shr 1) and 3
                    val start = 2 + tl + if (qos > 0) 2 else 0
                    In.Publish(String(body, 2, tl), body.copyOfRange(start, body.size))
                }
                else -> In.Other(kind shr 4)
            }
        }
        buf.reset(); buf.write(data)
        return out
    }

    /** ws(s) address without the user and password, and the decoded (user, password). */
    fun target(relay: String): Triple<String, String?, String?> {
        val u = URI(relay.trim())
        require(u.scheme == "wss" || u.scheme == "ws") { app.wavy.android.data.L("адрес релея должен начинаться с wss:// или ws://", "the relay address must start with wss:// or ws://") }
        val (user, pass) = u.rawUserInfo?.split(":", limit = 2)?.let { p -> URLDecoder.decode(p[0], "UTF-8") to p.getOrNull(1)?.let { URLDecoder.decode(it, "UTF-8") } } ?: (null to null)
        val port = if (u.port > 0) ":${u.port}" else ""
        val path = u.rawPath?.ifEmpty { "/" } ?: "/"
        return Triple("${u.scheme}://${u.host}$port$path${u.rawQuery?.let { "?$it" } ?: ""}", user, pass)
    }

    private val client: OkHttpClient by lazy { Http.client.newBuilder().readTimeout(0, TimeUnit.MILLISECONDS).pingInterval(0, TimeUnit.SECONDS).build() }
    private val timer = Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "together-relay").apply { isDaemon = true } }

    /** The relay connection for one room. `wake` is called when something arrives. */
    class Relay(relay: String, private val topic: String, private val wake: () -> Unit = {}) : Together.Relay {
        private val events = ConcurrentLinkedQueue<RelayEvent>()
        private val target = target(relay)
        @Volatile private var ws: WebSocket? = null
        @Volatile private var ready = false
        @Volatile private var closed = false
        @Volatile private var lastRx = System.currentTimeMillis()
        private var backoff = 2L
        private val buf = ByteArrayOutputStream()
        private val ticker = timer.scheduleWithFixedDelay({ keepAlive() }, 20, 20, TimeUnit.SECONDS)

        init { open() }

        private fun open() {
            if (closed) return
            ready = false
            synchronized(buf) { buf.reset() }
            val req = Request.Builder().url(target.first.replaceFirst("wss://", "https://").replaceFirst("ws://", "http://")).header("Sec-WebSocket-Protocol", "mqtt").build()
            ws = client.newWebSocket(req, object : WebSocketListener() {
                override fun onOpen(webSocket: WebSocket, response: Response) {
                    lastRx = System.currentTimeMillis()
                    webSocket.send(connect("wavy-" + Together.hex(Together.random(6)), target.second, target.third, 60).toByteString())
                }
                override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
                    lastRx = System.currentTimeMillis()
                    val got = synchronized(buf) { buf.write(bytes.toByteArray()); runCatching { parse(buf) }.getOrElse { webSocket.cancel(); emptyList() } }
                    var woke = false
                    for (p in got) when (p) {
                        is In.ConnAck -> if (p.rc == 0) webSocket.send(subscribe(1, topic).toByteString()) else fail(webSocket, "the relay refused (code ${p.rc})")
                        In.SubAck -> { ready = true; backoff = 2; events.add(RelayEvent.Up); woke = true }
                        is In.Publish -> if (p.topic == topic) { events.add(RelayEvent.Msg(p.payload)); woke = true }
                        is In.Other -> {}
                    }
                    if (woke) wake()
                }
                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = down(webSocket, t.message ?: t.toString())
                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) = down(webSocket, "closed ($code)")
            })
        }

        private fun fail(w: WebSocket, why: String) { w.cancel(); down(w, why) }

        private fun down(w: WebSocket, why: String) {
            if (w !== ws) return
            ws = null; ready = false
            if (closed) return
            events.add(RelayEvent.Down(why)); wake()
            timer.schedule({ open() }, backoff, TimeUnit.SECONDS)
            backoff = (backoff * 2).coerceAtMost(30)
        }

        private fun keepAlive() {
            val w = ws ?: return
            if (System.currentTimeMillis() - lastRx > 50_000) { fail(w, "the relay stopped answering"); return }
            w.send(PINGREQ.toByteString())
        }

        override fun send(data: ByteArray) { if (ready) ws?.send(publish(topic, data).toByteString()) }
        override fun poll(): RelayEvent? = events.poll()
        override fun close() {
            closed = true; ticker.cancel(false)
            val w = ws ?: return
            // the "bye" just sent goes first (OkHttp keeps the order), then a clean disconnect
            w.send(DISCONNECT.toByteString()); w.close(1000, null)
        }
    }
}
