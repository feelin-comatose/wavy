package app.wavy.android

import app.wavy.android.data.Subsonic
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import java.net.URLDecoder

/** The phone's music-server client against a small fake Subsonic server (password "secret"). */
class SubsonicLogicTest {
    private val server = MockWebServer()
    private val base get() = server.url("/").toString().trimEnd('/')
    private val asked = mutableListOf<String>()

    private fun ok(body: String) = """{"subsonic-response":{"status":"ok","version":"1.16.1"$body}}"""

    @Before fun start() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val url = request.requestUrl!!
                if (!url.encodedPath.startsWith("/rest/")) return MockResponse().setBody("<html>hello</html>")
                val q = { k: String -> url.queryParameter(k) }
                val method = url.encodedPath.removePrefix("/rest/").removeSuffix(".view")
                synchronized(asked) { asked += method }
                val body = when {
                    // the API's check: t = md5(password + s); the password itself never travels
                    q("t") != Subsonic.md5hex("secret" + q("s")) || q("u") != "me & you" ->
                        """{"subsonic-response":{"status":"failed","error":{"code":40,"message":"Wrong username or password"}}}"""
                    method == "ping" -> ok("")
                    method == "getPlaylists" -> ok(""","playlists":{"playlist":[{"id":"p1","name":"Road trip","owner":"me","songCount":2}]}""")
                    method == "getAlbumList2" -> ok(""","albumList2":{"album":[{"id":"al-3","name":"Low Tide","artist":"Halcyon Drift","songCount":1}]}""")
                    method == "getPlaylist" && q("id") == "p1" -> ok(""","playlist":{"id":"p1","name":"Road trip","entry":[
                        {"id":"tr-1","title":"Undertow","artist":"Halcyon Drift","album":"Low Tide","duration":199,"suffix":"flac","coverArt":"al-3"},
                        {"id":"tr-2","title":"Second","artist":"B","duration":61,"suffix":"mp3"}]}""")
                    else -> """{"subsonic-response":{"status":"failed","error":{"code":70,"message":"Not found"}}}"""
                }
                return MockResponse().setBody(body)
            }
        }
        server.start()
    }

    @After fun stop() = server.shutdown()

    @Test fun signsInListsAndImports() {
        val s = Subsonic.connect("$base/", "me & you ", "secret")
        assertEquals(base, s.url)
        assertEquals("me & you", s.user)
        assertTrue(s.connected && "secret" !in s.token)
        assertEquals(listOf(Subsonic.Item("p1", "Road trip", "me", 2)), Subsonic.playlists(s))
        assertEquals(listOf(Subsonic.Item("al-3", "Low Tide", "Halcyon Drift", 1)), Subsonic.albums(s))
        val (name, tracks) = Subsonic.songs(s, "p1", album = false)
        assertEquals("Road trip", name)
        assertEquals(listOf("subsonic:tr-1.flac", "subsonic:tr-2.mp3"), tracks.map { it.url })
        // newest first keeps the server's order
        assertTrue(tracks[0].addedAt > tracks[1].addedAt)
        assertTrue(tracks[0].cover!!.startsWith("$base/rest/getCoverArt.view?"))
        assertEquals(listOf("ping", "getPlaylists", "getAlbumList2", "getPlaylist"), asked)
    }

    @Test fun explainsWhatWentWrong() {
        fun msg(f: () -> Unit) = try { f(); fail("no error"); "" } catch (e: Exception) { e.message ?: "" }
        assertEquals("Wrong username or password", msg { Subsonic.connect(base, "me & you", "wrong") })
        assertTrue(msg { Subsonic.connect("$base/", "me & you", "secret").let { Subsonic.songs(it, "nope", true) } } == "Not found")
        // a web page that isn't a Subsonic server (the interface language is English in tests)
        val s = Subsonic.connect(base, "me & you", "secret").copy(url = "$base/x")
        assertTrue(msg { Subsonic.playlists(s) }.isNotEmpty())
        assertTrue(msg { Subsonic.connect("http://127.0.0.1:1", "a", "b") }.isNotEmpty())
    }
}
