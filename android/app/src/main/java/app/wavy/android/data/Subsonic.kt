package app.wavy.android.data

import app.wavy.android.net.Http
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import java.net.URLEncoder
import java.security.MessageDigest

/** The connected server; the same fields as core/src/subsonic.rs `Server` (only a salted token, never the password). */
@Serializable
data class SubsonicServer(val url: String = "", val user: String = "", val salt: String = "", val token: String = "") {
    val connected get() = url.isNotEmpty() && token.isNotEmpty()
}

/**
 * Your own music server through the Subsonic API (Navidrome, Jellyfin with its Subsonic plugin, Airsonic, Gonic, …):
 * import its playlists and albums, stream the songs. Mirrors core/src/subsonic.rs (`testdata/parity/subsonic.json`).
 * Tracks: type "subsonic", url "subsonic:<song id>.<suffix>"; the address comes from settings, so the library
 * survives the server moving.
 */
object Subsonic {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }
    fun md5hex(s: String) = hex(MessageDigest.getInstance("MD5").digest(s.toByteArray()))
    /** core/src/lib.rs sha16: the first 16 hex digits of SHA-1 */
    fun sha16(s: String) = hex(MessageDigest.getInstance("SHA-1").digest(s.toByteArray())).take(16)
    /** application/x-www-form-urlencoded, like Rust's form_urlencoded (space → +) */
    private fun enc(s: String) = URLEncoder.encode(s, "UTF-8")

    /** The token the API signs requests with: md5(password + salt). */
    fun token(password: String, salt: String) = md5hex(password + salt)

    fun methodUrl(s: SubsonicServer, method: String, params: String = ""): String {
        val auth = "u=${enc(s.user)}&t=${s.token}&s=${s.salt}&v=1.16.1&c=Wavy&f=json"
        return "${s.url.trimEnd('/')}/rest/$method.view?$auth" + if (params.isEmpty()) "" else "&$params"
    }

    /** The answer's "subsonic-response", or an error with the server's message. */
    fun parse(body: String): JsonObject {
        val v = runCatching { json.parseToJsonElement(body).jsonObject["subsonic-response"]?.jsonObject }.getOrNull()
            ?: throw Exception(L("это не Subsonic-сервер (проверь адрес)", "this isn't a Subsonic server (check the address)"))
        if (v.str("status") == "ok") return v
        throw Exception((v["error"] as? JsonObject)?.str("message") ?: L("сервер вернул ошибку", "the server returned an error"))
    }

    private fun api(s: SubsonicServer, method: String, params: String = ""): JsonObject {
        val body = try { Http.get(methodUrl(s, method, params)) } catch (e: Exception) { throw Exception(L("сервер не ответил: ${e.message}", "the server didn't respond: ${e.message}")) }
        return parse(body)
    }

    /** "music.example.com" → "https://music.example.com" (no trailing slash). */
    fun normalizeUrl(url: String): String {
        val u = url.trim().trimEnd('/')
        return if (u.startsWith("http://") || u.startsWith("https://")) u else "https://$u"
    }

    /** Sign in: checks the address and password; returns the server with a fresh salt and token. Network: call off the main thread. */
    fun connect(url: String, user: String, password: String): SubsonicServer {
        val u = normalizeUrl(url)
        val salt = sha16("${System.currentTimeMillis()}${System.nanoTime()}$u")
        val s = SubsonicServer(u, user.trim(), salt, token(password, salt))
        api(s, "ping")
        return s
    }

    /** A playlist or album on the server. */
    data class Item(val id: String, val name: String, val sub: String, val count: Int)

    private fun JsonObject.str(k: String) = (this[k] as? JsonPrimitive)?.contentOrNull
    private fun JsonElement?.list(k: String) = ((this as? JsonObject)?.get(k) as? JsonArray)?.mapNotNull { it as? JsonObject } ?: emptyList()

    fun items(r: JsonObject, outer: String, inner: String, sub: String) = r[outer].list(inner).map {
        Item(it.str("id") ?: "", it.str("name") ?: "", it.str(sub) ?: "", (it["songCount"] as? JsonPrimitive)?.intOrNull ?: 0)
    }

    fun playlists(s: SubsonicServer) = items(api(s, "getPlaylists"), "playlists", "playlist", "owner")
    /** Newest albums (up to 50). */
    fun albums(s: SubsonicServer) = items(api(s, "getAlbumList2", "type=newest&size=50"), "albumList2", "album", "artist")

    /** Library track for a server song. */
    fun songTrack(s: SubsonicServer, v: JsonObject, addedAt: Long = System.currentTimeMillis()): Track {
        val id = v.str("id") ?: ""
        val suffix = v.str("suffix") ?: "mp3"
        return Track(
            id = "sub_" + sha16("${s.url}|$id"), type = "subsonic", url = "subsonic:$id.$suffix",
            title = v.str("title") ?: "", artist = v.str("artist") ?: "", album = v.str("album") ?: "",
            duration = (v["duration"] as? JsonPrimitive)?.doubleOrNull ?: 0.0,
            cover = v.str("coverArt")?.let { methodUrl(s, "getCoverArt", "id=$it&size=300") }, addedAt = addedAt,
        )
    }

    /** Songs of a playlist or an album, with its name; the server's order is kept under "newest first". */
    fun songs(s: SubsonicServer, id: String, album: Boolean): Pair<String, List<Track>> {
        val r = api(s, if (album) "getAlbum" else "getPlaylist", "id=${enc(id)}")
        val o = r[if (album) "album" else "playlist"] as? JsonObject ?: return "" to emptyList()
        return (o.str("name") ?: "") to tracksOf(s, o, album)
    }

    fun tracksOf(s: SubsonicServer, o: JsonObject, album: Boolean, base: Long = System.currentTimeMillis()): List<Track> {
        val list = o.list(if (album) "song" else "entry")
        return list.mapIndexed { i, v -> songTrack(s, v, base + list.size - i) }
    }

    /** "subsonic:<id>.<suffix>" → (song id, file suffix). */
    fun parseRef(url: String): Pair<String, String>? {
        val r = url.removePrefix("subsonic:").takeIf { it.length < url.length } ?: return null
        val dot = r.lastIndexOf('.')
        return if (dot < 0) r to "mp3" else r.substring(0, dot) to r.substring(dot + 1)
    }

    /** Direct stream address of a song (the original file, no transcoding). */
    fun streamUrl(s: SubsonicServer, songId: String) = methodUrl(s, "stream", "id=${enc(songId)}")

    /** MIME type of a server file by its suffix (for casting). */
    fun mime(suffix: String) = when (suffix.lowercase()) {
        "flac" -> "audio/flac"; "m4a", "aac", "alac", "mp4" -> "audio/mp4"; "ogg", "oga", "opus" -> "audio/ogg"; "wav" -> "audio/wav"; else -> "audio/mpeg"
    }
}
