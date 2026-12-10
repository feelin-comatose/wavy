package app.wavy.android.player

import android.net.Uri
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.datasource.DataSpec
import app.wavy.android.data.Track
import app.wavy.android.yt.YouTube

/** Track ↔ MediaItem. YouTube/streams get a wavy://… address; the real stream is substituted on load. */
object Media {
    fun uriOf(t: Track): String = when {
        t.isLocal -> t.path ?: ""
        // internet radio: its own scheme — resolved when played, never cached (the stream is endless)
        t.type == "radio" -> "wavyradio://" + Uri.encode(t.url ?: "")
        // own music server: cached like YouTube; the address comes from settings when played (the server may move)
        // (the track id in the query keeps the cache key apart for the same song id on two servers)
        t.type == "subsonic" -> "wavy://sub/" + Uri.encode(app.wavy.android.data.Subsonic.parseRef(t.url ?: "")?.first ?: "") + "?k=" + t.id
        // downloaded for offline — play from the file
        t.videoId != null && app.wavy.android.data.Offline.file(t.videoId) != null -> Uri.fromFile(app.wavy.android.data.Offline.file(t.videoId)).toString()
        t.videoId != null -> "wavy://yt/${t.videoId}"
        else -> "wavy://url/" + Uri.encode(t.url ?: "")
    }

    fun item(t: Track): MediaItem {
        val md = MediaMetadata.Builder()
            .setTitle(t.title).setArtist(t.artist).setAlbumTitle(t.album.ifEmpty { null })
            .setArtworkUri(t.cover?.let(Uri::parse))
            .setIsPlayable(true).setIsBrowsable(false)
            .build()
        return MediaItem.Builder().setMediaId(t.id).setUri(uriOf(t)).setMediaMetadata(md).build()
    }

    /** Key for YouTube.audioStream: videoId or the original link. */
    fun streamKey(uri: Uri): String? = when {
        uri.scheme != "wavy" -> null
        uri.host == "yt" -> uri.lastPathSegment
        uri.host == "url" -> Uri.decode(uri.encodedPath?.removePrefix("/") ?: "")
        else -> null
    }

    /** First stream link inside a .pls / .m3u playlist (same as core/src/radio.rs parse_playlist). */
    fun radioPlaylistEntry(text: String): String? = text.lineSequence().map { it.trim() }.firstNotNullOfOrNull { l ->
        val u = if (l.substringBefore('=').lowercase().startsWith("file") && l.contains('=')) l.substringAfter('=').trim() else l
        u.takeIf { it.startsWith("http://") || it.startsWith("https://") }
    }

    /** Radio link → the audio stream: .pls/.m3u station links are followed (up to 3 levels). */
    private fun radioStream(url: String): String {
        var u = url
        repeat(3) {
            val lower = u.lowercase().substringBefore('?')
            if (!(lower.endsWith(".pls") || lower.endsWith(".m3u") || lower.endsWith(".m3u8"))) return u
            u = runCatching { app.wavy.android.net.Http.get(u) }.getOrNull()?.let(::radioPlaylistEntry) ?: return u
        }
        return u
    }

    /**
     * Where the player (and the cast server) read audio from: wavy://yt/… through the disk cache, wavyradio:// and
     * wavy:// resolved to the real stream, content:// and file:// from the phone, http(s) through OkHttp.
     */
    @androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
    fun dataSources(ctx: android.content.Context): androidx.media3.datasource.DataSource.Factory {
        val http = androidx.media3.datasource.okhttp.OkHttpDataSource.Factory(app.wavy.android.net.Http.client).setUserAgent(app.wavy.android.net.Http.UA)
        val base = androidx.media3.datasource.DefaultDataSource.Factory(ctx, http)
        val resolving = androidx.media3.datasource.ResolvingDataSource.Factory(base) { spec -> resolve(spec) }
        // not cached ("direct") still goes through `resolving`: radio links are resolved there
        return MediaCache.Factory(ctx, resolving, resolving)
    }

    /** Replace wavy://… with the direct stream URL (called by ExoPlayer on a background thread). */
    fun resolve(spec: DataSpec): DataSpec {
        if (spec.uri.scheme == "wavyradio") return spec.withUri(Uri.parse(radioStream(Uri.decode(spec.uri.toString().removePrefix("wavyradio://")))))
        if (spec.uri.scheme == "wavy" && spec.uri.host == "sub") {
            val srv = app.wavy.android.data.Store.lib.value.settings.subsonic
            if (!srv.connected) throw java.io.IOException(app.wavy.android.data.L("Сервер с музыкой не подключён (Настройки → Свой сервер)", "The music server isn't connected (Settings → Own music server)"))
            return spec.withUri(Uri.parse(app.wavy.android.data.Subsonic.streamUrl(srv, Uri.decode(spec.uri.encodedPath?.removePrefix("/") ?: ""))))
        }
        val key = streamKey(spec.uri) ?: return spec
        return spec.withUri(Uri.parse(YouTube.audioStream(key)))
    }
}
