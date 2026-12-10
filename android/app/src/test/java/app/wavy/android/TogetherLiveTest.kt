package app.wavy.android

import app.wavy.android.data.Together
import app.wavy.android.data.Track
import app.wavy.android.net.Mqtt
import org.junit.Assume
import org.junit.Test
import java.io.File

/**
 * Live check of "Listen together" through a real relay, against the PC side (core/examples/together_check.rs):
 *  - the phone joins a PC host:  cargo run -p wavy-core --example together_check -- host   (prints the invite)
 *    then run this with -Dinvite=<link>
 *  - the PC joins a phone host:  run this with -Dhost=<file to write the invite to>, then
 *    cargo run -p wavy-core --example together_check -- join <link>
 */
class TogetherLiveTest {
    private fun loop(s: Together.Session, seconds: Int, done: () -> Boolean, each: (Long) -> Unit = {}) {
        val end = System.currentTimeMillis() + seconds * 1000
        while (System.currentTimeMillis() < end && !done()) {
            val now = System.currentTimeMillis()
            s.poll(now).forEach { println("LIVE ${if (s.host) "host" else "guest"}: $it") }
            each(now)
            Thread.sleep(50)
        }
    }

    @Test fun joinPcHost() {
        val link = System.getProperty("invite") ?: ""
        Assume.assumeTrue(link.isNotEmpty())
        val inv = Together.Invite.parse(link)
        val s = Together.Session(inv, false, "Kotlin guest", "android", Mqtt.Relay(inv.relayUrl, inv.topic), System.currentTimeMillis())
        loop(s, 40, { s.state != null && s.rtt() != null })
        loop(s, 4, { false }) // a few more pings
        println("LIVE guest: state ${s.state?.track?.title} playing=${s.state?.playing} pos=${s.state?.pos}, rtt ${s.rtt()} ms, offset ${s.offset()} ms, peers ${s.peers().map { it.name }}")
        check(s.state != null && s.rtt() != null)
        s.say("hi from Kotlin")
        s.add(Track("yt_kotlin", "youtube", videoId = "dQw4w9WgXcQ", title = "Added from Kotlin", duration = 213.0))
        loop(s, 3, { false })
        s.leave()
        Thread.sleep(1000)
    }

    @Test fun hostForPc() {
        val out = System.getProperty("host") ?: ""
        Assume.assumeTrue(out.isNotEmpty())
        val inv = Together.Invite.create(System.getProperty("relay") ?: "")
        val s = Together.Session(inv, true, "Kotlin host", "android", Mqtt.Relay(inv.relayUrl, inv.topic), System.currentTimeMillis())
        File(out).writeText(inv.link)
        println("LIVE host: invite ${inv.link}")
        val t = Track("yt_live", "youtube", videoId = "dQw4w9WgXcQ", title = "Never Gonna Give You Up", artist = "Rick Astley", duration = 213.0)
        val started = System.currentTimeMillis()
        var chat = false
        loop(s, 60, { chat && s.guests.isEmpty() }, { now ->
            s.hostUpdate(now, Together.Snapshot(t, true, 42.0 + (now - started) / 1000.0, listOf(t.copy(id = "yt_next", title = "Next song"))))
            if (s.chat.any { !it.mine }) chat = true
        })
        check(chat) { "no chat line from the PC guest" }
        s.leave()
        Thread.sleep(1000)
    }
}
