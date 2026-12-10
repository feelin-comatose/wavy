package app.wavy.android

import app.wavy.android.data.AnimeParse
import app.wavy.android.data.Shazam
import app.wavy.android.data.Shikimori
import app.wavy.android.data.Store
import app.wavy.android.data.Sync
import app.wavy.android.data.Track
import app.wavy.android.data.ShuffleOpts
import app.wavy.android.player.Shuffle
import app.wavy.android.yt.Spotify
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.file.Files

class LogicTest {
    // mirrors core/src/shuffle.rs tests
    private fun item(artist: String, album: String = "", title: String = "", favor: Double = 0.0, recent: Boolean = false) = Shuffle.Item(artist, album, title, favor, recent)
    private fun rnd(s: Int) = kotlin.random.Random(s)

    @Test fun shuffleIsAPermutation() {
        val items = (0 until 57).map { i -> item(listOf("A", "B", "", "C feat. D")[i % 4], listOf("x", "y", "")[i % 3], listOf("t", "u", "t (live)")[i % 3], (i % 2).toDouble(), i % 5 == 0) }
        val opts = listOf(ShuffleOpts(), ShuffleOpts(mode = "random"), ShuffleOpts(spreadArtists = false),
            ShuffleOpts(favor = "liked", favorStrength = 1f, randomness = 1f, mainArtistOnly = false))
        for (o in opts) repeat(30) { s -> assertEquals((0 until 57).toList(), Shuffle.order(items, o, rnd(s)).sorted()) }
        assertTrue(Shuffle.order(emptyList()).isEmpty())
    }

    @Test fun shuffleSpreadsArtistsAndAlbums() {
        val items = (0 until 30).map { item(listOf("A", "B", "C")[it % 3]) }
        fun near(o: ShuffleOpts) = (0 until 200).sumOf { s -> Shuffle.order(items, o, rnd(s)).zipWithNext().count { (a, b) -> items[a].artist == items[b].artist } }
        assertTrue(near(ShuffleOpts()) < 200 * 3)
        assertTrue(near(ShuffleOpts(mode = "random")) > 200 * 7)
        val big = List(20) { item("Big") } + List(4) { item("Small") }
        repeat(50) { s ->
            val pos = Shuffle.order(big, rnd = rnd(s)).withIndex().filter { it.value >= 20 }.map { it.index }
            assertTrue("$pos", pos.zipWithNext().all { (a, b) -> b - a >= 3 })
        }
        val albums = (0 until 20).map { item("A", listOf("one", "two")[it % 2]) }
        fun same(o: ShuffleOpts) = (0 until 100).sumOf { s -> Shuffle.order(albums, o, rnd(s)).zipWithNext().count { (a, b) -> albums[a].album == albums[b].album } }
        assertTrue(same(ShuffleOpts()) < 100 * 3)
        assertTrue(same(ShuffleOpts(spreadAlbums = false)) > 100 * 6)
        assertTrue(same(ShuffleOpts(spreadArtists = false)) < 100 * 3)
    }

    @Test fun shuffleRecentLastFavoredFirstVersionsApart() {
        val rec = (0 until 20).map { item("A", recent = it < 5) }
        repeat(20) { s -> assertTrue(Shuffle.order(rec, rnd = rnd(s)).drop(15).all { it < 5 }) }
        val fav = (0 until 40).map { item(listOf("A", "B", "C", "D")[it % 4], favor = if (it < 10) 1.0 else 0.0) }
        fun avg(o: ShuffleOpts) = (0 until 100).sumOf { s -> Shuffle.order(fav, o, rnd(s)).withIndex().filter { it.value < 10 }.sumOf { it.index.toDouble() } / 10 } / 100
        assertTrue(avg(ShuffleOpts(favor = "liked", favorStrength = 1f)) < avg(ShuffleOpts()) * 0.5)
        val songs = (0 until 18).map { item(listOf("A", "B", "C")[it % 3], title = listOf("Song", "Other", "Song (Live)", "Third", "Fourth", "Fifth")[it % 6]) }
        repeat(100) { s ->
            val o = Shuffle.order(songs, ShuffleOpts(mode = "random"), rnd(s))
            assertTrue("$s", o.zipWithNext().all { (a, b) -> Shuffle.titleKey(songs[a].title) != Shuffle.titleKey(songs[b].title) })
        }
        assertEquals("eve", Shuffle.artistKey("Eve feat. Ado"))
        assertEquals("yoasobi", Shuffle.artistKey("YOASOBI, Ikura"))
        assertEquals("idol", Shuffle.titleKey("Idol (Official Video) [4K]"))
        assertEquals("idol", Shuffle.titleKey("Idol  feat. X"))
        val v = (0 until 10).toMutableList()
        Shuffle.insertRandom(v, 3, listOf(100, 101, 102), rnd(7))
        assertEquals(listOf(0, 1, 2, 3), v.take(4)); assertEquals(13, v.size)
    }

    @Test fun spotifyUrls() {
        assertEquals("playlist" to "37i9dQZF1DXcBWIGoYBM5M", Spotify.parseUrl("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=abc"))
        assertEquals("album" to "4aawyAB9vmqN3uQ7FjRGTy", Spotify.parseUrl("https://open.spotify.com/intl-ru/album/4aawyAB9vmqN3uQ7FjRGTy"))
        assertEquals("track" to "3h5T5JypYU7huFiVYhv1dr", Spotify.parseUrl("spotify:track:3h5T5JypYU7huFiVYhv1dr"))
        assertNull(Spotify.parseUrl("https://music.youtube.com/playlist?list=x"))
    }

    private fun yt(id: String, title: String, artist: String, dur: Double) = Track("yt_$id", "youtube", videoId = id, url = "https://www.youtube.com/watch?v=$id", title = title, artist = artist, duration = dur)

    @Test fun spotifyMatchPrefersRightVersion() {
        val sp = Spotify.SpTrack("Feel This Moment (feat. Christina Aguilera)", "Pitbull, Christina Aguilera", "Global Warming", 229.0)
        val cands = listOf(
            yt("aaaaaaaaaaa", "Feel This Moment (Live)", "Pitbull", 260.0),
            yt("bbbbbbbbbbb", "Feel This Moment (feat. Christina Aguilera)", "Pitbull", 230.0),
            yt("ccccccccccc", "Feel This Moment (Remix)", "DJ Someone", 200.0),
        )
        val m = Spotify.match(sp) { cands }
        assertNotNull(m)
        assertEquals("yt_bbbbbbbbbbb", m!!.id)
        assertEquals("Pitbull, Christina Aguilera", m.artist) // name from Spotify
        assertTrue(m.url!!.startsWith("https://music.youtube.com/"))
    }

    @Test fun spotifyMatchRejectsGarbage() {
        val sp = Spotify.SpTrack("Song", "Artist", "", 200.0)
        assertNull(Spotify.match(sp) { listOf(yt("xxxxxxxxxxx", "Totally different 10h mix", "Other", 36000.0)) })
    }

    @Test fun syncRoundTripAndDesktopFormat() {
        Store.initForTest(Files.createTempDirectory("wavy").toFile())
        Store.addTracks(listOf(yt("aaaaaaaaaaa", "A", "X", 100.0), Track("and_a_1", "local", path = "content://x", title = "Local")))
        Store.createPlaylist("Mix", listOf("yt_aaaaaaaaaaa", "and_a_1"), "https://music.youtube.com/playlist?list=PL1")
        val text = Sync.export()
        assertTrue(Sync.isExport(text))
        assertTrue("локальные треки не уходят", !text.contains("content://x"))
        // on "another device"
        Store.initForTest(Files.createTempDirectory("wavy2").toFile())
        val r = Sync.import(text)
        assertEquals(1, r.tracks); assertEquals(1, r.newPlaylists)
        assertEquals(listOf("yt_aaaaaaaaaaa"), Store.lib.value.playlists.single().trackIds)
        // importing again doesn't create duplicates
        val r2 = Sync.import(text)
        assertEquals(0, r2.newPlaylists); assertEquals(1, Store.lib.value.playlists.size)
        // file from the PC: extra fields are ignored
        val desktop = """{"wavyExport":1,"app":"desktop","playlists":[{"name":"Desk","tracks":[{"id":"yt_bbbbbbbbbbb","type":"youtube","videoId":"bbbbbbbbbbb","title":"B","artist":"Y","duration":5.0,"addedAt":1,"futureField":true}]}],"tracks":[]}"""
        Sync.import(desktop)
        assertNotNull(Store.track("yt_bbbbbbbbbbb"))
    }

    private fun p(s: String) = AnimeParse.parseName(s).let { Triple(it.title, it.episode, it.season) }

    /** The same cases as in the PC version's tests (core/src/anime.rs). */
    @Test fun animeFansubNames() {
        assertEquals(Triple("Sousou no Frieren", 1.0, null), p("[SubsPlease] Sousou no Frieren - 01 (1080p) [ABCD1234]"))
        assertEquals(Triple("Kimetsu no Yaiba - Hashira Geiko-hen", 8.0, null), p("[Erai-raws] Kimetsu no Yaiba - Hashira Geiko-hen - 08 [1080p][Multiple Subtitle][F2A7C0D1]"))
        assertEquals(Triple("Jujutsu Kaisen", 12.0, null), p("[AniLibria.TV] Jujutsu Kaisen - 12 [WEBRip 1080p]"))
        assertEquals(Triple("Jujutsu Kaisen", 5.0, null), p("Jujutsu_Kaisen_-_05_[AniLibria.TV]_[WEBRip_1080p]"))
        assertEquals(Triple("Jujutsu Kaisen", 1.0, null), p("Jujutsu_Kaisen_[01]_[AniLibria_TV]_[WEBRip_1080p_HEVC]"))
        assertEquals(Triple("Chainsaw Man", 5.0, null), p("[AniLibria.TV] Chainsaw Man [05 из 12] [1080p]"))
        assertEquals(Triple("Shingeki no Kyojin", 16.0, 4), p("[Judas] Shingeki no Kyojin - S04E16v2 [1080p][HEVC x265 10bit]"))
        assertEquals(Triple("Spy x Family", 3.0, 2), p("Spy.x.Family.S02E03.1080p.WEB-DL.AAC.x264"))
        assertEquals(Triple("Mushoku Tensei S2", 13.0, 2), p("[SubsPlease] Mushoku Tensei S2 - 13 (1080p) [0B3A1B7C]"))
        assertEquals(Triple("One Piece", 1100.0, null), p("[SubsPlease] One Piece - 1100 (1080p) [ABCDEF12]"))
        assertEquals(Triple("Oshi no Ko", 11.5, null), p("[Group] Oshi no Ko - 11.5 (1080p)"))
        assertEquals(Triple("Chainsaw Man", 3.0, null), p("Chainsaw Man Episode 3"))
        assertEquals(Triple("Chainsaw Man", 3.0, null), p("Chainsaw Man 03"))
        assertEquals(Triple("Атака титанов", 7.0, null), p("Атака титанов - Серия 7"))
        assertEquals(Triple("Атака титанов", 7.0, null), p("07. Атака титанов"))
        assertEquals(Triple("Kimi no Na wa", null, null), p("Kimi no Na wa (2016) [BDRip 1080p]"))
        assertEquals("Dr. Stone", p("Dr. Stone - 05 [1080p]").first)
        // title from the folder if the file name is just a number
        assertEquals("Тетрадь смерти", AnimeParse.parse("05", "Тетрадь смерти").title)
        assertEquals(AnimeParse.key(AnimeParse.parseName("[A] Mushoku Tensei S2 - 01")), AnimeParse.key(AnimeParse.parseName("[B] Mushoku Tensei Season 2 - 02")))
        assertEquals("Mushoku Tensei 2", AnimeParse.searchQuery(AnimeParse.parseName("[SubsPlease] Mushoku Tensei S2 - 13 (1080p)")))
    }

    @Test fun shikimoriPicksRightSeason() {
        fun a(id: Long, name: String, ru: String, kind: String, eps: Int) = Shikimori.Hit(id, name, ru, "", "", emptyList(), kind, eps, 0.0, 0, null, "")
        val list = listOf(a(1, "Sousou no Frieren", "Провожающая в последний путь Фрирен", "tv", 28), a(2, "Sousou no Frieren: ●● no Mahou", "", "ona", 24), a(3, "Sousou no Frieren 2nd Season", "Провожающая в последний путь Фрирен 2", "tv", 10))
        assertEquals(1L, Shikimori.bestMatch("Sousou no Frieren", null, 12, list)?.id)
        assertEquals(3L, Shikimori.bestMatch("Sousou no Frieren", 2, 10, list)?.id)
        assertNull(Shikimori.bestMatch("Совсем другое", null, 3, list))
    }

    /** The Shazam fingerprint matches the PC version (core/src/shazam.rs, test vector::dump). */
    @Test fun shazamMatchesDesktop() {
        var x = 12345
        val sig = FloatArray(Shazam.RATE * 4) { i ->
            x = x * 1103515245 + 12345
            val noise = ((x ushr 16) and 0x7ff) - 1024
            val period = 16 + (i / 4000) % 40
            val sq = if ((i / period) % 2 == 0) 6000 else -6000
            (sq + noise) / 32768f
        }
        val ours = Shazam.signature(sig)
        val hex = javaClass.classLoader!!.getResource("shazam_desktop.hex")!!.readText().trim()
        val desktop = ByteArray(hex.length / 2) { hex.substring(it * 2, it * 2 + 2).toInt(16).toByte() }
        assertEquals(desktop.size, ours.size)
        val diff = desktop.indices.count { desktop[it] != ours[it] }
        // header (except the CRC) is identical; in the peaks we allow rare differences in the last rounding bit
        assertTrue("различий: $diff", diff < desktop.size / 50 + 8)
        assertEquals(desktop.copyOfRange(8, 48).toList(), ours.copyOfRange(8, 48).toList())
    }

    @Test fun offlineChunks() {
        // a server with Range, like googlevideo: a 10,000-byte file downloaded in 3000-byte chunks
        val data = ByteArray(10_000) { (it % 251).toByte() }
        val srv = java.net.ServerSocket(0, 50, java.net.InetAddress.getByName("127.0.0.1"))
        val th = Thread {
            while (!srv.isClosed) {
                val c = try { srv.accept() } catch (e: Exception) { break }
                c.use {
                    val head = c.getInputStream().bufferedReader().let { r -> generateSequence { r.readLine() }.takeWhile { it.isNotEmpty() }.toList() }
                    val (a, b) = head.first { it.startsWith("Range:", true) }.substringAfter("bytes=").split('-').map { it.trim().toInt() }
                    val end = minOf(b, data.size - 1)
                    val o = c.getOutputStream()
                    o.write("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes $a-$end/${data.size}\r\nContent-Length: ${end - a + 1}\r\nConnection: close\r\n\r\n".toByteArray())
                    o.write(data, a, end - a + 1)
                    o.flush()
                }
            }
        }.apply { isDaemon = true; start() }
        try {
            val f = java.io.File.createTempFile("wavy", ".part")
            app.wavy.android.data.Offline.fetch("http://127.0.0.1:${srv.localPort}/a", f, chunk = 3000)
            assertArrayEquals(data, f.readBytes())
        } finally { srv.close(); th.join(1000) }
    }

    @Test fun likesSyncAndSmartLists() {
        Store.initForTest(Files.createTempDirectory("likes").toFile())
        Store.addTracks(listOf(yt("aaaaaaaaaaa", "A", "X", 100.0), yt("bbbbbbbbbbb", "B", "X", 100.0), yt("ccccccccccc", "C", "X", 100.0)))
        Store.setLiked(listOf("yt_aaaaaaaaaaa"), true)
        Store.setLiked(listOf("yt_bbbbbbbbbbb"), true)
        assertEquals(listOf("yt_bbbbbbbbbbb", "yt_aaaaaaaaaaa"), Store.lib.value.liked)
        val now = 100L * 86_400_000L
        Store.countPlay("yt_aaaaaaaaaaa", now - 1000); Store.countPlay("yt_aaaaaaaaaaa", now - 2000); Store.countPlay("yt_ccccccccccc", now - 40L * 86_400_000L)
        assertEquals(listOf("yt_aaaaaaaaaaa"), Store.smart("week", now = now))
        assertEquals(listOf("yt_aaaaaaaaaaa", "yt_ccccccccccc"), Store.smart("alltime", now = now))
        assertEquals(listOf("yt_bbbbbbbbbbb"), Store.smart("forgotten", now = now))
        assertEquals(listOf("yt_bbbbbbbbbbb"), Store.smart("never", now = now))
        val text = Sync.export()
        Store.initForTest(Files.createTempDirectory("likes2").toFile())
        Sync.import(text)
        assertEquals(listOf("yt_bbbbbbbbbbb", "yt_aaaaaaaaaaa"), Store.lib.value.liked)
        // likes from the PC: an unknown track is skipped
        Sync.import("""{"wavyExport":1,"app":"desktop","liked":["yt_ccccccccccc","yt_gone"],"tracks":[]}""")
        assertTrue(Store.isLiked("yt_ccccccccccc") && !Store.isLiked("yt_gone"))
        Store.removeTracks(setOf("yt_ccccccccccc"))
        assertTrue(!Store.isLiked("yt_ccccccccccc"))
    }

    @Test fun lyricsParseAndClean() {
        val l = app.wavy.android.data.Lyrics.parseLrc("[00:01.50] one\n[00:10.00][01:00.00] chorus\nplain")
        assertEquals(listOf(1.5 to "one", 10.0 to "chorus", 60.0 to "chorus"), l)
        val t = app.wavy.android.data.Lyrics.Text(l)
        assertEquals(-1, t.lineAt(0.5)); assertEquals(1, t.lineAt(30.0))
        assertEquals("YOASOBI" to "アイドル", app.wavy.android.data.Lyrics.clean(yt("x", "YOASOBI「アイドル」Official Music Video", "Ayase", 200.0)))
        assertEquals("LiSA" to "Gurenge", app.wavy.android.data.Lyrics.clean(yt("y", "LiSA - Gurenge (Official Video)", "LiSA Official", 200.0)))
    }

    @Test fun radioLinks() {
        val m = app.wavy.android.player.Media
        assertEquals("http://ice.example:8000/live", m.radioPlaylistEntry("[playlist]\nNumberOfEntries=1\nFile1=http://ice.example:8000/live\nTitle1=X\n"))
        assertEquals("https://s.example/stream.mp3", m.radioPlaylistEntry("#EXTM3U\n#EXTINF:-1,Station\nhttps://s.example/stream.mp3\n"))
        assertNull(m.radioPlaylistEntry("<html>nope</html>"))
    }

    @Test fun spotifyCleanTitle() {
        assertEquals("come together", Spotify.cleanTitle("Come Together - Remastered 2009"))
        assertEquals("stay", Spotify.cleanTitle("Stay (feat. Justin Bieber)"))
        assertEquals("song (live)", Spotify.cleanTitle("Song (Live)"))
    }

    @Test fun autoTreeFoldersAndSearch() {
        val t = app.wavy.android.player.AutoTree
        Store.initForTest(Files.createTempDirectory("auto").toFile())
        val vid = Track("and_v_1", "local", path = "content://media/external/video/media/1", title = "Movie", video = true, addedAt = 5)
        Store.addTracks(listOf(yt("aaaaaaaaaaa", "Gurenge", "LiSA", 200.0).copy(album = "LEO-NiNE", addedAt = 1),
            yt("bbbbbbbbbbb", "Homura", "LiSA", 200.0).copy(album = "Leo-nine", addedAt = 2),
            yt("ccccccccccc", "Idol", "YOASOBI", 200.0).copy(addedAt = 3), vid))
        Store.setLiked(listOf("yt_ccccccccccc"), true)
        val p = Store.createPlaylist("Road / trip", listOf("yt_bbbbbbbbbbb", "and_v_1", "yt_aaaaaaaaaaa"))
        // ids survive any characters in playlist ids, album keys and track ids
        val id = t.playable(t.playlist(p.id), "yt_bbbbbbbbbbb")
        assertEquals(t.playlist(p.id) to "yt_bbbbbbbbbbb", t.parsePlayable(id))
        assertEquals("yt_x", t.trackIdOf("yt_x"))
        assertEquals("a/b c", t.parsePlayable(t.playable(t.album("x/y"), "a/b c"))!!.second)
        // folders: newest first in the library, local videos left out, albums grouped ignoring case
        assertEquals(listOf("yt_ccccccccccc", "yt_bbbbbbbbbbb", "yt_aaaaaaaaaaa"), t.tracks(t.LIBRARY))
        assertEquals(listOf("yt_bbbbbbbbbbb", "yt_aaaaaaaaaaa"), t.tracks(t.playlist(p.id)))
        assertEquals(listOf("yt_ccccccccccc"), t.tracks(t.LIKED))
        assertEquals(listOf("yt_aaaaaaaaaaa", "yt_bbbbbbbbbbb"), t.tracks(t.album("leo-nine")))
        assertNull(t.tracks(t.playlist("gone")))
        assertNull(t.tracks("yt_aaaaaaaaaaa"))
        // search: every word somewhere, title matches first
        assertEquals(listOf("yt_bbbbbbbbbbb", "yt_aaaaaaaaaaa"), t.search("lisa"))
        assertEquals(listOf("yt_bbbbbbbbbbb"), t.search("homura LISA"))
        assertEquals(listOf("yt_aaaaaaaaaaa", "yt_bbbbbbbbbbb"), t.search("leo gurenge").plus(t.search("homura nine")))
        assertTrue(t.search("  ").isEmpty() && t.search("movie").isEmpty())
    }

    @Test fun castServerRanges() {
        val c = app.wavy.android.player.CastServer
        assertEquals(0L to null, c.parseRange("bytes=0-"))
        assertEquals(100L to 199L, c.parseRange("bytes=100-199"))
        assertEquals(-500L to null, c.parseRange("bytes=-500"))
        assertNull(c.parseRange(null)); assertNull(c.parseRange("bytes=5-1")); assertNull(c.parseRange("bytes=0-1,5-9")); assertNull(c.parseRange("items=0-"))

        // a 10,000-byte "song" served with seeking, like a Chromecast asks for it
        val data = ByteArray(10_000) { (it % 251).toByte() }
        class Mem(val endless: Boolean) : app.wavy.android.player.CastServer.Body {
            var pos = 0
            override val type = "audio/mp4"
            override fun open(position: Long): Long {
                // like a DataSource past the end
                if (!endless && position > data.size) throw java.io.EOFException()
                pos = position.toInt(); return if (endless) -1 else (data.size - pos).toLong() }
            override fun read(buf: ByteArray, off: Int, len: Int): Int {
                if (pos >= data.size) return -1
                val n = minOf(len, data.size - pos); System.arraycopy(data, pos, buf, off, n); pos += n; return n
            }
            override fun close() {}
        }
        val srv = app.wavy.android.player.CastServer { kind, id -> if (kind == "a" && id == "yt_x y") Mem(false) else if (kind == "a" && id == "radio") Mem(true) else null }
            .start(java.net.InetAddress.getByName("127.0.0.1"))
        try {
            fun get(path: String, range: String? = null, head: Boolean = false): Triple<Int, Map<String, String>, ByteArray> {
                val u = java.net.URL("http://127.0.0.1:${srv.port}$path").openConnection() as java.net.HttpURLConnection
                if (range != null) u.setRequestProperty("Range", range)
                if (head) u.requestMethod = "HEAD"
                val code = u.responseCode
                val body = if (code < 300) u.inputStream.readBytes() else ByteArray(0)
                val h = u.headerFields.filterKeys { it != null }.mapValues { it.value.first() }.mapKeys { it.key.lowercase() }
                u.disconnect()
                return Triple(code, h, body)
            }
            val all = get(srv.path("a", "yt_x y"))
            assertEquals(200, all.first); assertEquals("10000", all.second["content-length"]); assertEquals("audio/mp4", all.second["content-type"])
            assertArrayEquals(data, all.third)
            val mid = get(srv.path("a", "yt_x y"), "bytes=1000-1999")
            assertEquals(206, mid.first); assertEquals("bytes 1000-1999/10000", mid.second["content-range"])
            assertArrayEquals(data.copyOfRange(1000, 2000), mid.third)
            val tail = get(srv.path("a", "yt_x y"), "bytes=9000-")
            assertArrayEquals(data.copyOfRange(9000, 10_000), tail.third)
            val last = get(srv.path("a", "yt_x y"), "bytes=-100")
            assertEquals("bytes 9900-9999/10000", last.second["content-range"]); assertArrayEquals(data.copyOfRange(9900, 10_000), last.third)
            assertEquals(416, get(srv.path("a", "yt_x y"), "bytes=20000-").first)
            assertEquals(0, get(srv.path("a", "yt_x y"), head = true).third.size)
            // a stream of unknown length: no Content-Length, read to the end
            val radio = get(srv.path("a", "radio"))
            assertEquals(200, radio.first); assertNull(radio.second["content-length"]); assertArrayEquals(data, radio.third)
            // wrong token, unknown track
            assertEquals(404, get("/nope/a/yt_x").first)
            assertEquals(404, get(srv.path("a", "gone")).first)
        } finally { srv.stop() }
    }
}
