package app.wavy.android

import app.wavy.android.yt.Spotify
import app.wavy.android.yt.YouTube
import org.junit.Assume
import org.junit.Before
import org.junit.Test

/** Live checks with network: ./gradlew testDebugUnitTest -Plive=true --tests '*LiveTest*' */
class LiveTest {
    @Before fun live() = Assume.assumeTrue(System.getProperty("live") == "true")

    /** Own music server: WAVY_SUBSONIC="https://host user password" (skipped without it). */
    @Test fun musicServer() {
        val (url, user, pass) = (System.getenv("WAVY_SUBSONIC") ?: "").split(' ').takeIf { it.size == 3 } ?: return
        val srv = app.wavy.android.data.Subsonic.connect(url, user, pass)
        val pls = app.wavy.android.data.Subsonic.playlists(srv)
        val albums = app.wavy.android.data.Subsonic.albums(srv)
        println("LIVE server: playlists ${pls.map { it.name to it.count }}, albums ${albums.map { it.name to it.count }}")
        for ((item, album) in pls.map { it to false } + albums.map { it to true }) {
            val (name, tracks) = app.wavy.android.data.Subsonic.songs(srv, item.id, album)
            println("LIVE «$name»: ${tracks.map { "${it.title} ${it.url} ${it.duration}s" }}")
            check(tracks.size == item.count && tracks.all { it.type == "subsonic" && it.title.isNotEmpty() })
            // the first bytes of the stream are the file itself (FLAC or MP3)
            val ref = app.wavy.android.data.Subsonic.parseRef(tracks[0].url!!)!!
            val head = app.wavy.android.net.Http.client.newCall(okhttp3.Request.Builder().url(app.wavy.android.data.Subsonic.streamUrl(srv, ref.first)).build()).execute()
                .use { it.body!!.byteStream().readNBytes(4) }.decodeToString(throwOnInvalidSequence = false)
            println("LIVE stream ${ref.second}: starts with ${head.take(3)}")
            check(head.startsWith("fLaC") || head.startsWith("ID3") || head[0].code == 0xFF || ref.second !in listOf("flac", "mp3"))
        }
    }

    @Test fun musicSearch() {
        val r = YouTube.search("daft punk get lucky", music = true, limit = 5)
        r.forEach { println("LIVE search: ${it.artist} — ${it.title} [${it.duration}] ${it.id}") }
        check(r.isNotEmpty())
    }

    @Test fun ytMusicPlaylist() {
        val r = YouTube.importUrl("https://music.youtube.com/playlist?list=PLY1Ew7TDxB6U") { }
        println("LIVE playlist: «${r.name}» ${r.tracks.size} треков; первый: ${r.tracks.firstOrNull()?.title}")
        check(r.tracks.size > 100)
    }

    @Test fun streamUrls() {
        println("LIVE audio: " + YouTube.audioStream("dQw4w9WgXcQ").take(60))
        println("LIVE video: " + YouTube.videoStream("dQw4w9WgXcQ").take(60))
    }

    @Test fun spotifyAlbum() {
        val t = System.currentTimeMillis()
        val r = Spotify.import("https://open.spotify.com/album/4aawyAB9vmqN3uQ7FjRGTy")
        println("LIVE spotify: «${r.name}» найдено ${r.tracks.size}, не найдено ${r.notFound.size}, ${(System.currentTimeMillis() - t) / 1000} с")
        r.tracks.take(4).forEach { println("LIVE   ${it.artist} — ${it.title} → ${it.videoId}") }
        check(r.tracks.size >= 15)
    }
}
