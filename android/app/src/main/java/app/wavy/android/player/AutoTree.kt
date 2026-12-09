package app.wavy.android.player

import app.wavy.android.data.Library
import app.wavy.android.data.Store
import app.wavy.android.data.Track
import java.net.URLDecoder
import java.net.URLEncoder

/**
 * The browse tree that Android Auto (and other media browsers) sees, without Android types so it can be unit-tested.
 * AutoLibrary turns these ids into MediaItems.
 *
 * Folder ids: [LIBRARY], [LIKED], [PLAYLISTS] (own playlists, then smart ones), [ALBUMS],
 * "pl/<id>", "smart/<rule>", "album/<key>", "search/<query>" (searchFolder).
 * A playable track is "t/<folder>/<track id>": tapping it plays the whole folder from that track.
 */
object AutoTree {
    const val ROOT = "root"
    /** asked by the system for "resume playback" (the last song) */
    const val RECENT = "recent"
    const val LIBRARY = "library"
    const val LIKED = "liked"
    const val PLAYLISTS = "playlists"
    const val ALBUMS = "albums"

    /** Root tabs, in order (Android Auto shows up to 4). */
    val tabs = listOf(LIBRARY, LIKED, PLAYLISTS, ALBUMS)

    private fun enc(s: String) = URLEncoder.encode(s, "UTF-8")
    private fun dec(s: String) = URLDecoder.decode(s, "UTF-8")

    fun playlist(id: String) = "pl/" + enc(id)
    fun smart(rule: String) = "smart/" + enc(rule)
    fun album(key: String) = "album/" + enc(key)
    fun searchFolder(query: String) = "search/" + enc(query)

    /** The id of a playable track inside a folder. */
    fun playable(folder: String, trackId: String) = "t/" + enc(folder) + "/" + enc(trackId)

    /** "t/<folder>/<track>" → (folder, track id); null for anything else. */
    fun parsePlayable(id: String): Pair<String, String>? {
        if (!id.startsWith("t/")) return null
        val parts = id.removePrefix("t/").split('/')
        if (parts.size != 2) return null
        return dec(parts[0]) to dec(parts[1])
    }

    /** The track id behind a media id (the app's own player sends plain track ids). */
    fun trackIdOf(mediaId: String) = parsePlayable(mediaId)?.second ?: mediaId

    /** Songs for the car: no local videos (films, episodes) — the car shows no picture. */
    private fun forCar(t: Track?) = t != null && !(t.isLocal && t.video)

    /** Tracks of a folder in play order; null if the id is not a list of tracks. */
    fun tracks(folder: String, l: Library = Store.lib.value): List<String>? {
        fun arg(prefix: String) = dec(folder.removePrefix(prefix))
        val ids = when {
            folder == LIBRARY -> Store.libraryIds(l)
            folder == LIKED -> l.liked
            folder.startsWith("pl/") -> l.playlists.firstOrNull { it.id == arg("pl/") }?.trackIds ?: return null
            folder.startsWith("smart/") -> Store.smart(arg("smart/"), l)
            folder.startsWith("album/") -> Store.albums(l).firstOrNull { it.key == arg("album/") }?.ids ?: return null
            folder.startsWith("search/") -> searchCache?.takeIf { it.first == arg("search/") }?.second ?: search(arg("search/"), l)
            else -> return null
        }
        return ids.filter { forCar(l.tracks[it] ?: Store.track(it)) }
    }

    /** The last search with its results (YouTube hits included), so tapping a result doesn't search again. */
    @Volatile var searchCache: Pair<String, List<String>>? = null

    /**
     * Library search for the car (typed or by voice): every word must be in the title, artist or album.
     * Title matches come first, then liked songs, then the most played.
     */
    fun search(query: String, l: Library = Store.lib.value, limit: Int = 50): List<String> {
        val words = query.lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
        if (words.isEmpty()) return emptyList()
        val liked = l.liked.toHashSet()
        val music = Store.libraryIds(l)
        return music.mapNotNull { id ->
            val t = l.tracks[id]?.takeIf(::forCar) ?: return@mapNotNull null
            val title = t.title.lowercase()
            val hay = "$title ${t.artist.lowercase()} ${t.album.lowercase()}"
            if (!words.all { it in hay }) return@mapNotNull null
            val score = (if (title == query.lowercase().trim()) 100 else 0) + words.count { it in title } * 10 +
                (if (id in liked) 5 else 0) + minOf(l.plays[id] ?: 0, 4)
            id to score
        }.sortedByDescending { it.second }.take(limit).map { it.first }
    }
}
