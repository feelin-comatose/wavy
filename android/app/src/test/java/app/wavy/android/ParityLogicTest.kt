package app.wavy.android

import app.wavy.android.data.AnimeParse
import app.wavy.android.data.Library
import app.wavy.android.data.Lyrics
import app.wavy.android.data.Peq
import app.wavy.android.data.Subsonic
import app.wavy.android.data.SubsonicServer
import app.wavy.android.data.Store
import app.wavy.android.data.Together
import app.wavy.android.data.Track
import app.wavy.android.data.json
import app.wavy.android.yt.Spotify
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.double
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.JsonNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * Cases shared with the PC version (files in testdata/parity, also read by core/tests/parity.rs).
 * The algorithms are duplicated in Kotlin and Rust — these tests catch one side drifting from the other.
 * The name contains "LogicTest" so CI runs them with the rest.
 */
class ParityLogicTest {
    private fun cases(name: String): List<JsonObject> {
        // Gradle runs tests from android/app; search upward for testdata
        var dir: File? = File("").absoluteFile
        while (dir != null && !File(dir, "testdata/parity").isDirectory) dir = dir.parentFile
        val f = File(dir ?: error("не нашёл testdata/parity"), "testdata/parity/$name.json")
        return json.parseToJsonElement(f.readText()).jsonObject["cases"]!!.jsonArray.map { it.jsonObject }
    }

    private fun JsonObject.s(k: String) = this[k]!!.jsonPrimitive.content
    private fun JsonElement?.numOrNull() = (this as? JsonPrimitive)?.doubleOrNull

    @Test fun animeNames() {
        val bad = cases("anime").mapNotNull { c ->
            val p = AnimeParse.parseName(c.s("name"))
            val got = listOf(p.title, p.episode, p.season, AnimeParse.key(p), AnimeParse.searchQuery(p))
            val want = listOf(c.s("title"), c["episode"].numOrNull(), (c["season"] as? JsonPrimitive)?.intOrNull, c.s("key"), c.s("query"))
            if (got != want) "${c.s("name")}\n  ждали $want\n  вышло $got" else null
        }
        assertTrue(bad.joinToString("\n"), bad.isEmpty())
    }

    @Test fun subsonicApi() {
        for (c in cases("subsonic")) {
            val sv = c["server"]!!.jsonObject
            val srv = SubsonicServer(sv.s("url"), sv.s("user"), sv.s("salt"), Subsonic.token(sv.s("password"), sv.s("salt")))
            assertEquals(c.s("token"), srv.token)
            assertEquals(c.s("methodUrl"), Subsonic.methodUrl(srv, c.s("method"), c.s("params")))
            assertEquals(c.s("streamUrl"), Subsonic.streamUrl(srv, c.s("stream")))
            val t = Subsonic.songTrack(srv, c["song"]!!.jsonObject)
            val w = c["track"]!!.jsonObject
            assertEquals(listOf(w.s("id"), "subsonic", w.s("url"), w.s("title"), w.s("artist"), w.s("album")), listOf(t.id, t.type, t.url, t.title, t.artist, t.album))
            assertEquals(w["duration"]!!.jsonPrimitive.double, t.duration, 0.0)
            assertEquals((w["cover"] as? JsonPrimitive)?.contentOrNull, t.cover)
        }
        val dir = generateSequence(File("").absoluteFile) { it.parentFile }.first { File(it, "testdata/parity").isDirectory }
        for (r in json.parseToJsonElement(File(dir, "testdata/parity/subsonic.json").readText()).jsonObject["refs"]!!.jsonArray) {
            val a = r.jsonArray
            val want = (a[1] as? JsonPrimitive)?.contentOrNull?.let { it to a[2].jsonPrimitive.content }
            assertEquals(a[0].jsonPrimitive.content, want, Subsonic.parseRef(a[0].jsonPrimitive.content))
        }
    }

    @Test fun autoEqParametric() {
        for (c in cases("autoeq")) {
            val text = c.s("text")
            val got = Peq.parseParametric(text)
            if (c["filters"] is JsonNull) { assertEquals(text, null, got); continue }
            val (preamp, filters) = got ?: error("ничего: $text")
            assertEquals(text, c["preamp"]!!.jsonPrimitive.double, preamp.toDouble(), 1e-4)
            val want = c["filters"]!!.jsonArray
            assertEquals(text, want.size, filters.size)
            for ((f, w) in filters.zip(want)) {
                val a = w.jsonArray
                assertEquals(text, a[0].jsonPrimitive.boolean to a[1].jsonPrimitive.content, f.on to f.kind)
                assertEquals(text, a[2].jsonPrimitive.double, f.freq.toDouble(), 1e-3)
                assertEquals(text, a[3].jsonPrimitive.double, f.gain.toDouble(), 1e-4)
                assertEquals(text, a[4].jsonPrimitive.double, f.q.toDouble(), 1e-4)
            }
        }
    }

    @Test fun spotifyCleanTitle() {
        for (c in cases("spotify_clean")) assertEquals(c.s("in"), c.s("out"), Spotify.cleanTitle(c.s("in")))
    }

    @Test fun spotifyMatch() {
        for (c in cases("spotify_match")) {
            val sp = c["spotify"]!!.jsonObject
            val t = Spotify.SpTrack(sp.s("title"), sp.s("artists"), sp.s("album"), sp["duration"]!!.jsonPrimitive.double)
            val cands = c["candidates"]!!.jsonArray.map { json.decodeFromJsonElement(Track.serializer(), it) }
            val best = Spotify.match(t) { cands }?.videoId
            assertEquals(c.s("what"), (c["expect"] as? JsonPrimitive)?.contentOrNull, best)
        }
    }

    @Test fun lyricsClean() {
        for (c in cases("lyrics_clean")) {
            val t = Track("x", c.s("type"), title = c.s("title"), artist = c.s("artist"))
            val want = c["clean"]!!.jsonArray.let { it[0].jsonPrimitive.content to it[1].jsonPrimitive.content }
            assertEquals(c.s("title"), want, Lyrics.clean(t))
        }
    }

    @Test fun lyricsLrc() {
        for (c in cases("lyrics_lrc")) {
            val want = (c["lines"] as JsonArray).map { l -> l.jsonArray.let { it[0].jsonPrimitive.double to it[1].jsonPrimitive.content } }
            assertEquals(c.s("lrc"), want, Lyrics.parseLrc(c.s("lrc")))
        }
    }

    @Test fun albums() {
        for (c in cases("albums")) {
            val tracks = c["tracks"]!!.jsonArray.map { json.decodeFromJsonElement(Track.serializer(), it) }
            val got = Store.albums(Library(tracks = tracks.associateBy { it.id })).map { listOf(it.key, it.name, it.artist, it.ids) }
            val want = c["albums"]!!.jsonArray.map { a -> a.jsonObject.let { listOf(it.s("key"), it.s("name"), it.s("artist"), it["ids"]!!.jsonArray.map { i -> i.jsonPrimitive.content }) } }
            assertEquals(c.s("what"), want, got)
        }
    }

    private fun unhex(h: String) = ByteArray(h.length / 2) { h.substring(it * 2, it * 2 + 2).toInt(16).toByte() }
    private fun JsonObject.sOrNull(k: String) = (this[k] as? JsonPrimitive)?.contentOrNull
    private fun JsonObject.long(k: String) = (this[k] as? JsonPrimitive)?.contentOrNull?.toLong()
    private fun num(d: Double) = if (d == kotlin.math.floor(d) && kotlin.math.abs(d) < 1e15) d.toLong().toString() else d.toString()

    /** Listen together: encryption (vectors made with a third AES-GCM implementation), invites, the guest's follow rules. */
    @Test fun together() {
        for (c in cases("together")) {
            val key = c.sOrNull("key")?.let(::unhex) ?: ByteArray(32)
            val room = c.sOrNull("room")?.let(::unhex) ?: ByteArray(9)
            when (c.s("kind")) {
                "seal" -> {
                    val sender = unhex(c.s("sender")); val counter = c.long("counter")!!
                    val sealed = Together.seal(key, room, sender, counter, c.s("plain").toByteArray())
                    assertEquals(c.s("plain"), c.s("sealed"), Together.hex(sealed))
                    val o = Together.open(key, room, sealed)!!
                    assertEquals(c.s("plain"), String(o.plain)); assertEquals(counter, o.counter); assertTrue(o.sender.contentEquals(sender))
                }
                "open_fails" -> assertTrue(c.s("what"), Together.open(key, room, unhex(c.s("sealed"))) == null)
                "invite" -> {
                    val inv = Together.Invite(room, key, c.sOrNull("relay"))
                    assertEquals(c.s("code"), inv.code); assertEquals(c.s("link"), inv.link); assertEquals(c.s("topic"), inv.topic)
                    assertEquals(inv, Together.Invite.parse(inv.link))
                }
                "parse" -> {
                    val r = runCatching { Together.Invite.parse(c.s("text")) }
                    if (c.s("ok") == "true") assertEquals(c.s("text"), Together.Invite(room, key, c.sOrNull("relay")), r.getOrThrow())
                    else assertTrue(c.s("text"), r.isFailure)
                }
                "follow" -> {
                    val st = json.decodeFromJsonElement(Together.HostState.serializer(), c["state"]!!)
                    val l = c["local"]!!.jsonObject
                    val local = Together.Local(l.sOrNull("track"), l.s("playing") == "true", l["pos"]!!.jsonPrimitive.double, l["duration"]!!.jsonPrimitive.double, l.s("loading") == "true")
                    val got = when (val f = Together.decide(st, c.long("stateAt")!!, c.long("offset"), c.long("now")!!, local, c.long("lastSeek"))) {
                        null -> "none"
                        is Together.Follow.Load -> "load:${f.track.id}@${num(f.pos)}"
                        Together.Follow.Play -> "play"
                        Together.Follow.Pause -> "pause"
                        is Together.Follow.Seek -> "seek:${num(f.pos)}"
                        Together.Follow.Stop -> "stop"
                    }
                    assertEquals(c.s("what"), c.s("expect"), got)
                }
                else -> error("unknown case kind ${c.s("kind")}")
            }
        }
    }
}
