package app.wavy.android

import app.wavy.android.data.Together
import app.wavy.android.data.Together.Event
import app.wavy.android.data.Together.Follow
import app.wavy.android.data.Track
import app.wavy.android.net.Mqtt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream

/** Listen together: mirrors the tests in core/src/together.rs and core/src/mqtt.rs. */
class TogetherLogicTest {
    private fun track(id: String) = Track(id, "youtube", videoId = "dQw4w9WgXcQ", title = "Song", artist = "Band", duration = 200.0)

    @Test fun inviteRoundtrip() {
        val i = Together.Invite.create("")
        assertEquals(56, i.code.length)
        assertEquals(i, Together.Invite.parse(i.code))
        assertEquals(i, Together.Invite.parse("Join me! ${i.link} 🎧"))
        val own = Together.Invite.create("wss://me:pw@example.org:8443/mqtt")
        assertTrue(own.link, own.link.contains("?relay=wss%3A%2F%2Fme%3Apw%40example.org%3A8443%2Fmqtt"))
        assertEquals(own, Together.Invite.parse(own.link))
        assertNull(Together.Invite.create(Together.DEFAULT_RELAY).relay)
        assertTrue(runCatching { Together.Invite.parse("hello") }.isFailure)
    }

    @Test fun wireTrackHidesPaths() {
        val t = track("a").copy(type = "local", path = "content://media/1", cover = "/data/x.jpg", url = "file:///x")
        val w = Together.wireTrack(t)
        assertEquals(listOf(null, null, null), listOf(w.path, w.cover, w.url))
        assertTrue(!Together.playableAsIs(w) && Together.playableAsIs(track("b")))
    }

    @Test fun sessionEndToEnd() {
        val hub = Together.MemHub()
        val inv = Together.Invite.create("")
        val host = Together.Session(inv, true, "Host", "android", hub.relay(), 1000)
        val g = Together.Session(inv, false, "Anna", "desktop", hub.relay(), 1000)
        val stranger = Together.Session(Together.Invite.create(""), false, "Eve", "android", hub.relay(), 1000)
        val snap = Together.Snapshot(track("a"), true, 10.0, listOf(track("b")))
        assertEquals(listOf(Event.Online(true)), host.poll(1000))
        host.hostUpdate(1000, snap)
        assertTrue(Event.State in g.poll(1000))
        stranger.poll(1000)
        assertEquals(listOf(Event.Joined("Anna")), host.poll(1100))
        host.hostUpdate(1100, snap.copy(pos = 10.1))
        g.poll(1150)
        assertEquals(listOf("Host", "Anna"), g.peers().map { it.name })
        g.poll(2200); host.poll(2250); g.poll(2300)
        assertEquals(100L, g.rtt()); assertEquals(0L, g.offset())
        val load = g.follow(2300, Together.Local(), null) as Follow.Load
        assertEquals("a", load.track.id); assertEquals(11.3, load.pos, 0.01)
        val local = Together.Local("a", true, 5.0, 200.0, false)
        assertTrue(g.follow(2300, local, null) is Follow.Seek)
        assertNull(g.follow(2300, local, 1000))
        host.hostUpdate(3000, snap.copy(playing = false, pos = 12.0))
        g.poll(3000)
        assertEquals(Follow.Pause, g.follow(3000, local.copy(pos = 12.0), null))
        host.hostUpdate(3100, snap.copy(playing = false, pos = 12.0))
        assertTrue(g.poll(3100).isEmpty())
        g.add(track("c")); g.say("hi 👋")
        val ev = host.poll(3200)
        assertTrue(ev.toString(), (ev[0] as Event.Add).let { it.name == "Anna" && it.track.id == "c" })
        assertEquals("hi 👋", (ev[1] as Event.Chat).line.text)
        host.setAllowAdd(false)
        host.hostUpdate(3300, snap.copy(playing = false, pos = 12.0))
        g.poll(3300)
        assertTrue(g.state?.allowAdd == false)
        g.add(track("d"))
        assertTrue(host.poll(3400).isEmpty())
        host.kick(g.me)
        assertEquals(listOf(Event.Kicked), g.poll(3500))
        assertTrue(stranger.poll(3500).isEmpty())
        assertNull(stranger.state)
    }

    @Test fun hostLeaves() {
        val hub = Together.MemHub()
        val inv = Together.Invite.create("")
        val host = Together.Session(inv, true, "Host", "android", hub.relay(), 0)
        val g = Together.Session(inv, false, "Anna", "android", hub.relay(), 0)
        host.poll(0); host.hostUpdate(0, Together.Snapshot(null, false, 0.0, emptyList()))
        g.poll(0)
        assertTrue(!g.hostQuiet(10_000) && g.hostQuiet(30_000))
        assertEquals(Follow.Stop, g.follow(0, Together.Local(track = "x"), null))
        host.leave()
        assertEquals(listOf(Event.Ended), g.poll(100))
    }

    @Test fun mqttPackets() {
        val c = Mqtt.connect("wavy-1", "public", "public", 60)
        assertEquals(listOf(0x10, 34), c.take(2).map { it.toInt() and 0xff })
        val p = Mqtt.publish("wavy/abc", ByteArray(200) { 7 })
        assertEquals(listOf(0x30, 210 % 128 + 128, 1), p.take(3).map { it.toInt() and 0xff })
        val all = byteArrayOf(0x20, 2, 0, 0) + byteArrayOf(0x90.toByte(), 3, 0, 1, 0) + p
        val buf = ByteArrayOutputStream().apply { write(all, 0, all.size - 50) }
        assertEquals(listOf(Mqtt.In.ConnAck(0), Mqtt.In.SubAck), Mqtt.parse(buf))
        buf.write(all, all.size - 50, 50)
        val pub = Mqtt.parse(buf).single() as Mqtt.In.Publish
        assertEquals("wavy/abc", pub.topic); assertEquals(200, pub.payload.size)
        assertEquals(0, buf.size())
        val q1 = ByteArrayOutputStream().apply { write(byteArrayOf(0x32, 7, 0, 1, 't'.code.toByte(), 0, 5, 'h'.code.toByte(), 'i'.code.toByte())) }
        assertEquals("hi", String((Mqtt.parse(q1).single() as Mqtt.In.Publish).payload))
        assertEquals(Triple("wss://public.cloud.shiftr.io/", "public", "public"), Mqtt.target(Together.DEFAULT_RELAY))
        assertEquals(Triple("ws://localhost:9001/mqtt", null, null), Mqtt.target("ws://localhost:9001/mqtt"))
    }
}
