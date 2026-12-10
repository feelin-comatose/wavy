package app.wavy.android.data

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import java.net.URLDecoder
import java.net.URLEncoder
import java.security.SecureRandom
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * Listen together: the protocol (version 1) and the session logic — the same as core/src/together.rs on the PC,
 * checked by testdata/parity/together.json. Documented in docs/listen-together.md.
 * The relay (MQTT over WebSocket) is net/Mqtt.kt; the player glue is ui/TogetherState.kt.
 */
object Together {
    const val PROTOCOL = 1
    /** shiftr.io's public MQTT instance: WebSocket on port 443, no sign-up. */
    const val DEFAULT_RELAY = "wss://public:public@public.cloud.shiftr.io"
    const val ROOM_LEN = 9
    const val KEY_LEN = 32
    /** guests seek when they are this far (s) from the host… */
    const val DRIFT = 1.5
    /** …but not sooner than this (ms) after their last seek */
    const val SEEK_PAUSE = 3000L
    const val HEARTBEAT = 5000L
    const val HELLO_EVERY = 20_000L
    const val GONE = 65_000L
    const val HOST_QUIET = 20_000L
    private const val LINK = "wavy://join/"
    private val rnd = SecureRandom()
    private val b64e = Base64.getUrlEncoder().withoutPadding()
    private val b64d = Base64.getUrlDecoder()

    fun random(n: Int) = ByteArray(n).also { rnd.nextBytes(it) }
    fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }
    fun b64(b: ByteArray): String = b64e.encodeToString(b)

    // ---------- invite ----------

    data class Invite(val room: ByteArray, val key: ByteArray, val relay: String? = null) {
        val code: String get() = b64(byteArrayOf(PROTOCOL.toByte()) + room + key)
        val link: String get() = LINK + code + (relay?.let { "?relay=" + URLEncoder.encode(it, "UTF-8") } ?: "")
        /** The relay topic: derived from the room id only (never from the key). */
        val topic: String get() = "wavy/" + b64(room)
        val relayUrl: String get() = relay ?: DEFAULT_RELAY
        override fun equals(other: Any?) = other is Invite && room.contentEquals(other.room) && key.contentEquals(other.key) && relay == other.relay
        override fun hashCode() = room.contentHashCode()

        companion object {
            /** A new room with a random id and key; `relay` — the host's own relay ("" or the default → none). */
            fun create(relay: String): Invite = Invite(random(ROOM_LEN), random(KEY_LEN), relay.trim().takeIf { it.isNotEmpty() && it != DEFAULT_RELAY })

            /** The link, the bare code, or a message with the link inside. Throws with a readable message. */
            fun parse(text: String): Invite {
                val s = text.trim()
                val i = s.lowercase().indexOf(LINK)
                val rest = if (i >= 0) s.substring(i + LINK.length) else s
                val end = rest.indexOfFirst { !(it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_') }.let { if (it < 0) rest.length else it }
                val bad = { IllegalArgumentException(L("это не приглашение Wavy", "this isn't a Wavy invite")) }
                val b = runCatching { b64d.decode(rest.substring(0, end)) }.getOrElse { throw bad() }
                if (b.size != 1 + ROOM_LEN + KEY_LEN) throw bad()
                if (b[0].toInt() != PROTOCOL) throw IllegalArgumentException(L("приглашение из другой версии Wavy — обнови приложение", "the invite is from another Wavy version — update the app"))
                val tail = rest.substring(end).trim().split(Regex("\\s+")).firstOrNull() ?: ""
                val relay = tail.removePrefix("?").takeIf { tail.startsWith("?") }?.split('&')
                    ?.firstOrNull { it.startsWith("relay=") }?.let { URLDecoder.decode(it.removePrefix("relay="), "UTF-8") }
                    ?.takeIf { it.isNotEmpty() && it != DEFAULT_RELAY }
                return Invite(b.copyOfRange(1, 1 + ROOM_LEN), b.copyOfRange(1 + ROOM_LEN, b.size), relay)
            }
        }
    }

    // ---------- encryption ----------

    private fun cipher(mode: Int, key: ByteArray, room: ByteArray, nonce: ByteArray) = Cipher.getInstance("AES/GCM/NoPadding").apply {
        init(mode, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
        updateAAD(byteArrayOf(PROTOCOL.toByte()) + room)
    }

    private fun nonce(sender: ByteArray, counter: Long) = sender + java.nio.ByteBuffer.allocate(8).putLong(counter).array()

    /** `1 · sender[4] · counter[8] · ciphertext · tag[16]` */
    fun seal(key: ByteArray, room: ByteArray, sender: ByteArray, counter: Long, plain: ByteArray): ByteArray {
        val n = nonce(sender, counter)
        return byteArrayOf(PROTOCOL.toByte()) + n + cipher(Cipher.ENCRYPT_MODE, key, room, n).doFinal(plain)
    }

    class Opened(val sender: ByteArray, val counter: Long, val plain: ByteArray)

    /** Null for a wrong key/room, tampering or another version. */
    fun open(key: ByteArray, room: ByteArray, data: ByteArray): Opened? {
        if (data.size < 13 + 16 || data[0].toInt() != PROTOCOL) return null
        val n = data.copyOfRange(1, 13)
        val plain = runCatching { cipher(Cipher.DECRYPT_MODE, key, room, n).doFinal(data, 13, data.size - 13) }.getOrNull() ?: return null
        return Opened(n.copyOfRange(0, 4), java.nio.ByteBuffer.wrap(n, 4, 8).long, plain)
    }

    // ---------- messages ----------

    @Serializable data class PeerName(val id: String, val name: String)

    /** The host's player as guests see it (`t: "state"`). */
    @Serializable
    data class HostState(
        val ts: Long = 0, val track: Track? = null, val playing: Boolean = false, val pos: Double = 0.0,
        val queue: List<Track> = emptyList(), val allowAdd: Boolean = false, val peers: List<PeerName> = emptyList(),
    )

    /** A track as sent to others: no file paths or server links. */
    fun wireTrack(t: Track) = t.copy(
        path = null, url = if (t.type == "local" || t.type == "subsonic") null else t.url,
        cover = t.cover?.takeIf { it.startsWith("https://") || it.startsWith("http://") }, addedAt = 0, video = false,
    )

    /** Guests play it as is; otherwise they look it up on YouTube. */
    fun playableAsIs(t: Track) = when (t.type) { "youtube" -> t.videoId != null; "stream", "radio" -> t.url != null; else -> false }

    private fun trackJson(t: Track) = json.encodeToJsonElement(Track.serializer(), wireTrack(t))
    fun msg(type: String, block: kotlinx.serialization.json.JsonObjectBuilder.() -> Unit = {}): JsonObject = buildJsonObject { put("t", type); block() }

    // ---------- relay ----------

    sealed interface RelayEvent { data object Up : RelayEvent; data class Down(val error: String) : RelayEvent; class Msg(val data: ByteArray) : RelayEvent }

    /** A pub/sub channel for one room: every message reaches every subscriber (the sender too). */
    interface Relay {
        fun send(data: ByteArray)
        fun poll(): RelayEvent?
        fun close() {}
    }

    /** In-memory relay (tests). */
    class MemHub {
        private val subs = mutableListOf<java.util.concurrent.ConcurrentLinkedQueue<ByteArray>>()
        fun relay(): Relay {
            val q = java.util.concurrent.ConcurrentLinkedQueue<ByteArray>()
            synchronized(subs) { subs += q }
            var up = false
            return object : Relay {
                override fun send(data: ByteArray) = synchronized(subs) { subs.forEach { it.add(data) } }
                override fun poll(): RelayEvent? { if (!up) { up = true; return RelayEvent.Up }; return q.poll()?.let { RelayEvent.Msg(it) } }
            }
        }
    }

    // ---------- guest follow rules ----------

    data class Local(val track: String? = null, val playing: Boolean = false, val pos: Double = 0.0, val duration: Double = 0.0, val loading: Boolean = false)

    sealed interface Follow {
        data class Load(val track: Track, val pos: Double) : Follow
        data object Play : Follow
        data object Pause : Follow
        data class Seek(val pos: Double) : Follow
        data object Stop : Follow
    }

    /** Where the host is now (s): with a clock offset (host − mine, ms) from its timestamp, until then from when the state arrived. */
    fun hostPos(s: HostState, stateAt: Long, offset: Long?, now: Long): Double {
        if (!s.playing) return s.pos
        val elapsed = if (offset != null) (now + offset - s.ts).toDouble() else (now - stateAt).coerceAtLeast(0).toDouble()
        return s.pos + elapsed.coerceAtLeast(0.0) / 1000.0
    }

    /** A guest's next step to stay with the host (the same rules as `decide` in core/src/together.rs). */
    fun decide(s: HostState, stateAt: Long, offset: Long?, now: Long, local: Local, lastSeek: Long?): Follow? {
        val t = s.track ?: return if (local.track != null) Follow.Stop else null
        val expected = hostPos(s, stateAt, offset, now)
        if (local.track != t.id) return Follow.Load(t, expected)
        if (local.loading) return null
        if (s.playing && !local.playing) return Follow.Play
        if (!s.playing && local.playing) return Follow.Pause
        val nearEnd = local.duration > 0 && expected > local.duration - 2.0
        if (kotlin.math.abs(expected - local.pos) > DRIFT && !nearEnd && (lastSeek == null || now - lastSeek >= SEEK_PAUSE)) return Follow.Seek(expected)
        return null
    }

    fun cleanName(s: String) = s.filter { !it.isISOControl() }.take(32).trim().ifEmpty { "?" }
    fun cleanChat(s: String) = s.filter { !it.isISOControl() }.take(300).trim()

    // ---------- session ----------

    data class Guest(val id: String, val name: String, val client: String, val seen: Long)
    data class Line(val name: String, val text: String, val mine: Boolean)
    data class Snapshot(val track: Track?, val playing: Boolean, val pos: Double, val queue: List<Track>)

    sealed interface Event {
        data class Online(val up: Boolean) : Event
        data object State : Event
        data class Joined(val name: String) : Event
        data class Left(val name: String) : Event
        data class Add(val from: String, val name: String, val track: Track) : Event
        data class Chat(val line: Line) : Event
        data object Kicked : Event
        data object Ended : Event
    }

    class Session(val invite: Invite, val host: Boolean, val name: String, val client: String, private val relay: Relay, now: Long) {
        private val sender = random(4)
        val me = hex(sender)
        private var counter = 0L
        private val seen = HashMap<String, Long>()
        var online = false; private set
        var relayError: String? = null; private set
        val chat = ArrayList<Line>()
        // host
        var allowAdd = true; private set
        val guests = ArrayList<Guest>()
        private val kicked = HashSet<String>()
        private var sent: Pair<HostState, Long>? = null
        private var force = true
        // guest
        var hostId: String? = null; private set
        var state: HostState? = null; private set
        private var stateAt = 0L
        private var hostSeen = 0L
        private val started = now
        private val samples = ArrayList<Pair<Long, Long>>()
        private var pingId = 0
        private var lastPing = 0L
        private var lastHello = 0L
        var ended = false; private set

        private fun send(m: JsonObject) {
            counter++
            relay.send(seal(invite.key, invite.room, sender, counter, m.toString().toByteArray()))
        }

        private fun accept(data: ByteArray): Pair<String, JsonObject>? {
            val o = open(invite.key, invite.room, data) ?: return null
            if (o.sender.contentEquals(sender)) return null
            val id = hex(o.sender)
            if (o.counter <= (seen[id] ?: 0L)) return null
            seen[id] = o.counter
            val m = runCatching { json.parseToJsonElement(String(o.plain)).jsonObject }.getOrNull() ?: return null
            return id to m
        }

        private fun nameOf(id: String) = guests.firstOrNull { it.id == id }?.name ?: state?.peers?.firstOrNull { it.id == id }?.name ?: "?"

        /** Everyone in the session, the host first. */
        fun peers(): List<PeerName> = if (host) listOf(PeerName(me, name)) + guests.map { PeerName(it.id, it.name) } else state?.peers ?: emptyList()

        fun offset(): Long? = samples.minByOrNull { it.first }?.second
        fun rtt(): Long? = samples.minOfOrNull { it.first }
        fun expectedPos(now: Long): Double? = state?.let { hostPos(it, stateAt, offset(), now) }
        fun hostQuiet(now: Long) = !host && now - maxOf(hostSeen, started) > HOST_QUIET
        fun follow(now: Long, local: Local, lastSeek: Long?): Follow? = state?.let { decide(it, stateAt, offset(), now, local, lastSeek) }

        /** Read the relay, answer pings, keep presence. Call every few hundred ms. */
        fun poll(now: Long): List<Event> {
            val ev = ArrayList<Event>()
            while (true) {
                when (val r = relay.poll() ?: break) {
                    RelayEvent.Up -> { online = true; relayError = null; force = true; lastHello = 0; ev += Event.Online(true) }
                    is RelayEvent.Down -> { if (online) ev += Event.Online(false); online = false; relayError = r.error }
                    is RelayEvent.Msg -> accept(r.data)?.let { (from, m) -> handle(from, m, now, ev) }
                }
            }
            if (!online || ended) return ev
            if (host) {
                guests.filter { now - it.seen > GONE }.forEach { g -> guests.remove(g); force = true; ev += Event.Left(g.name) }
            } else {
                if (lastHello == 0L || now - lastHello >= HELLO_EVERY) {
                    lastHello = now
                    send(msg("hello") { put("name", name); put("client", client); put("host", false); put("v", PROTOCOL) })
                }
                val every = if (pingId < 4) 1000L else 15_000L
                if (hostId != null && now - lastPing >= every) {
                    lastPing = now; pingId++
                    send(msg("ping") { put("id", pingId); put("t0", now) })
                }
            }
            return ev
        }

        private fun JsonObject.str(k: String) = (this[k] as? JsonPrimitive)?.contentOrNull
        private fun JsonObject.long(k: String) = (this[k] as? JsonPrimitive)?.longOrNull
        private fun JsonObject.track(k: String) = this[k]?.let { runCatching { json.decodeFromJsonElement(Track.serializer(), it) }.getOrNull() }

        private fun handle(from: String, m: JsonObject, now: Long, ev: MutableList<Event>) {
            val t = m.str("t")
            if (host) {
                if (from in kicked) return
                when (t) {
                    "hello" -> {
                        val n = cleanName(m.str("name") ?: "")
                        val i = guests.indexOfFirst { it.id == from }
                        if (i >= 0) { if (guests[i].name != n) force = true; guests[i] = guests[i].copy(name = n, seen = now) }
                        else { guests += Guest(from, n, m.str("client") ?: "", now); force = true; ev += Event.Joined(n) }
                    }
                    "ping" -> {
                        val i = guests.indexOfFirst { it.id == from }
                        if (i >= 0) guests[i] = guests[i].copy(seen = now)
                        val id = (m["id"] as? JsonPrimitive)?.intOrNull ?: 0
                        send(msg("pong") { put("to", from); put("id", id); put("t0", m.long("t0") ?: 0); put("t1", now) })
                    }
                    "add" -> { val tr = m.track("track"); if (allowAdd && tr != null && guests.any { it.id == from }) ev += Event.Add(from, nameOf(from), tr) }
                    "chat" -> if (guests.any { it.id == from }) { val l = Line(nameOf(from), cleanChat(m.str("text") ?: ""), false); pushChat(l); ev += Event.Chat(l) }
                    "bye" -> { val i = guests.indexOfFirst { it.id == from }; if (i >= 0) { val g = guests.removeAt(i); force = true; ev += Event.Left(g.name) } }
                }
                return
            }
            when (t) {
                "state" -> {
                    if (hostId != null && hostId != from) return
                    val s = runCatching { json.decodeFromJsonElement(HostState.serializer(), m) }.getOrNull() ?: return
                    if (hostId == null) hostId = from
                    state?.let { o ->
                        s.peers.filter { p -> p.id != me && o.peers.none { it.id == p.id } }.forEach { ev += Event.Joined(it.name) }
                        o.peers.filter { p -> p.id != me && s.peers.none { it.id == p.id } }.forEach { ev += Event.Left(it.name) }
                    }
                    state = s; stateAt = now; hostSeen = now
                    ev += Event.State
                }
                "pong" -> if (m.str("to") == me && hostId == from) {
                    hostSeen = now
                    val t0 = m.long("t0") ?: return; val t1 = m.long("t1") ?: return
                    if (now >= t0) { samples += (now - t0) to (t1 - (t0 + now) / 2); if (samples.size > 8) samples.removeAt(0) }
                }
                "kick" -> if (m.str("to") == me && hostId == from) { ended = true; ev += Event.Kicked }
                "bye" -> if (hostId == from) { ended = true; ev += Event.Ended }
                "chat" -> { val l = Line(cleanName(m.str("name") ?: ""), cleanChat(m.str("text") ?: ""), false); pushChat(l); ev += Event.Chat(l) }
            }
        }

        private fun pushChat(l: Line) { chat += l; if (chat.size > 100) chat.removeAt(0) }

        /** Host: sends the state when something changed, or as a heartbeat. */
        fun hostUpdate(now: Long, snap: Snapshot) {
            if (!host || !online) return
            val st = HostState(now, snap.track?.let(::wireTrack), snap.playing, snap.pos.coerceAtLeast(0.0), snap.queue.take(30).map(::wireTrack), allowAdd, peers())
            val p = sent
            val changed = force || p == null || run {
                val (ps, at) = p
                val expected = ps.pos + if (ps.playing) (now - at) / 1000.0 else 0.0
                now - at >= HEARTBEAT || ps.track?.id != st.track?.id || ps.playing != st.playing || (kotlin.math.abs(expected - st.pos) > 1.0 && now - at >= 1000) ||
                    ps.allowAdd != st.allowAdd || ps.peers != st.peers || ps.queue.map { it.id } != st.queue.map { it.id }
            }
            if (!changed) return
            force = false
            val o = json.encodeToJsonElement(HostState.serializer(), st).jsonObject
            send(JsonObject(mapOf("t" to JsonPrimitive("state")) + o))
            sent = st to now
        }

        fun setAllowAdd(on: Boolean) { allowAdd = on; force = true }
        fun kick(id: String) { send(msg("kick") { put("to", id) }); kicked += id; guests.removeAll { it.id == id }; force = true }
        fun add(t: Track) = send(msg("add") { put("track", trackJson(t)) })
        fun say(text: String) {
            val tx = cleanChat(text); if (tx.isEmpty()) return
            send(msg("chat") { put("name", name); put("text", tx) }); pushChat(Line(name, tx, true))
        }
        /** Leave (the host: end the session for everyone). */
        fun leave() { if (online) send(msg("bye")); ended = true; relay.close() }
    }

}
