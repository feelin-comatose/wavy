package app.wavy.android.player

import android.content.Context
import android.os.Bundle
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.session.LibraryResult
import androidx.media3.session.MediaConstants
import androidx.media3.session.MediaLibraryService.LibraryParams
import androidx.media3.session.MediaLibraryService.MediaLibrarySession
import androidx.media3.session.MediaSession
import app.wavy.android.data.L
import app.wavy.android.data.Store
import app.wavy.android.data.Track
import app.wavy.android.yt.YouTube
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.MoreExecutors
import java.util.concurrent.Executors

/**
 * The library for Android Auto and other media browsers (AutoTree is the tree itself):
 * Library, Liked, Playlists (own and smart) and Albums, search, and "play X on Wavy" by voice.
 * Also restores a MediaItem's address by track id when a controller (the app's own UI, a car, a watch) sends one.
 */
@androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
class AutoLibrary(private val ctx: Context, private val player: () -> Player) : MediaLibrarySession.Callback {
    /** Track → playable item. Casting swaps it for addresses the cast device can reach. */
    var itemFor: (Track) -> MediaItem = Media::item

    /** YouTube search runs off the main thread. */
    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    private val bg = MoreExecutors.listeningDecorator(Executors.newSingleThreadExecutor { r -> Thread(r, "wavy-auto").apply { isDaemon = true } })

    private fun style(browsable: Int, playable: Int = MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM) = Bundle().apply {
        putInt(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_BROWSABLE, browsable)
        putInt(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_PLAYABLE, playable)
    }

    private fun folder(id: String, title: String, sub: String? = null, art: String? = null, type: Int = MediaMetadata.MEDIA_TYPE_FOLDER_MIXED, extras: Bundle? = null): MediaItem =
        MediaItem.Builder().setMediaId(id).setMediaMetadata(
            MediaMetadata.Builder().setTitle(title).setSubtitle(sub).setArtworkUri(ArtProvider.uri(ctx, art))
                .setIsBrowsable(true).setIsPlayable(false).setMediaType(type).setExtras(extras).build()
        ).build()

    /** A song inside a folder, as the browser shows it: a small cover from ArtProvider. */
    private fun song(folder: String, t: Track): MediaItem {
        val item = itemFor(t)
        val md = item.mediaMetadata.buildUpon().setArtworkUri(ArtProvider.uri(ctx, t.thumb)).setSubtitle(t.artist)
            .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC).setIsBrowsable(false).setIsPlayable(true).build()
        return item.buildUpon().setMediaId(AutoTree.playable(folder, t.id)).setMediaMetadata(md).build()
    }

    private fun tabTitle(id: String) = when (id) {
        AutoTree.LIBRARY -> L("Библиотека", "Library")
        AutoTree.LIKED -> L("Любимое", "Liked")
        AutoTree.PLAYLISTS -> L("Плейлисты", "Playlists")
        else -> L("Альбомы", "Albums")
    }

    /** Folder id → its item (for the root's tabs, playlists, albums, smart playlists). */
    private fun folderItem(id: String): MediaItem? {
        val l = Store.lib.value
        return when {
            id == AutoTree.ALBUMS -> folder(id, tabTitle(id), type = MediaMetadata.MEDIA_TYPE_FOLDER_ALBUMS,
                extras = style(MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM))
            id == AutoTree.PLAYLISTS -> folder(id, tabTitle(id), type = MediaMetadata.MEDIA_TYPE_FOLDER_PLAYLISTS)
            id == AutoTree.LIBRARY || id == AutoTree.LIKED -> folder(id, tabTitle(id), type = MediaMetadata.MEDIA_TYPE_PLAYLIST)
            id.startsWith("pl/") -> {
                val p = l.playlists.firstOrNull { AutoTree.playlist(it.id) == id } ?: return null
                folder(id, p.name, L("${p.trackIds.size} трек(ов)", "${p.trackIds.size} track(s)"), p.trackIds.firstNotNullOfOrNull { l.tracks[it]?.thumb }, MediaMetadata.MEDIA_TYPE_PLAYLIST)
            }
            id.startsWith("smart/") -> {
                val (rule, name, hint) = Store.smartRules().firstOrNull { AutoTree.smart(it.first) == id } ?: return null
                folder(id, name, hint, Store.smart(rule, l).firstNotNullOfOrNull { l.tracks[it]?.thumb }, MediaMetadata.MEDIA_TYPE_PLAYLIST)
            }
            id.startsWith("album/") -> {
                val a = Store.albums(l).firstOrNull { AutoTree.album(it.key) == id } ?: return null
                folder(id, a.name, a.artist.ifEmpty { L("Разные исполнители", "Various artists") }, a.cover, MediaMetadata.MEDIA_TYPE_ALBUM)
            }
            else -> null
        }
    }

    private fun children(id: String): List<MediaItem>? {
        val l = Store.lib.value
        return when (id) {
            AutoTree.ROOT -> AutoTree.tabs.mapNotNull(::folderItem)
            AutoTree.RECENT -> listOfNotNull(recentTrack()?.let { song(AutoTree.LIBRARY, it) })
            AutoTree.PLAYLISTS -> (l.playlists.map { AutoTree.playlist(it.id) } + Store.smartRules().map { AutoTree.smart(it.first) }).mapNotNull(::folderItem)
            AutoTree.ALBUMS -> Store.albums(l).map { AutoTree.album(it.key) }.mapNotNull(::folderItem)
            else -> AutoTree.tracks(id, l)?.mapNotNull { tid -> Store.track(tid)?.let { song(id, it) } }
        }
    }

    /** The song that plays now or played last (for "resume" on the car's screen). */
    private fun recentTrack(): Track? = player().currentMediaItem?.mediaId?.let { Store.track(AutoTree.trackIdOf(it)) }
        ?: Store.lib.value.session.let { s -> s.queue.getOrNull(s.index)?.let(Store::track) }

    private fun <T> page(list: List<T>, page: Int, size: Int): List<T> {
        if (page < 0 || size <= 0) return list
        val from = page.toLong() * size
        if (from >= list.size) return emptyList()
        return list.subList(from.toInt(), minOf(list.size, (from + size).toInt()))
    }

    override fun onGetLibraryRoot(session: MediaLibrarySession, browser: MediaSession.ControllerInfo, params: LibraryParams?): ListenableFuture<LibraryResult<MediaItem>> {
        if (params?.isRecent == true) return Futures.immediateFuture(LibraryResult.ofItem(folder(AutoTree.RECENT, L("Недавнее", "Recent")), params))
        val rootParams = LibraryParams.Builder().setExtras(style(MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM)).build()
        return Futures.immediateFuture(LibraryResult.ofItem(folder(AutoTree.ROOT, "Wavy"), rootParams))
    }

    override fun onGetChildren(session: MediaLibrarySession, browser: MediaSession.ControllerInfo, parentId: String, page: Int, pageSize: Int, params: LibraryParams?): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> {
        var list = children(parentId) ?: return Futures.immediateFuture(LibraryResult.ofError(LibraryResult.RESULT_ERROR_BAD_VALUE))
        // the car says how many tabs it can show
        if (parentId == AutoTree.ROOT) params?.extras?.getInt(MediaConstants.EXTRAS_KEY_ROOT_CHILDREN_LIMIT, 0)?.takeIf { it > 0 }?.let { list = list.take(it) }
        return Futures.immediateFuture(LibraryResult.ofItemList(page(list, page, pageSize), params))
    }

    override fun onGetItem(session: MediaLibrarySession, browser: MediaSession.ControllerInfo, mediaId: String): ListenableFuture<LibraryResult<MediaItem>> {
        val item = AutoTree.parsePlayable(mediaId)?.let { (f, tid) -> Store.track(tid)?.let { song(f, it) } }
            ?: folderItem(mediaId) ?: Store.track(mediaId)?.let(itemFor)
        return Futures.immediateFuture(item?.let { LibraryResult.ofItem(it, null) } ?: LibraryResult.ofError(LibraryResult.RESULT_ERROR_BAD_VALUE))
    }

    override fun onSearch(session: MediaLibrarySession, browser: MediaSession.ControllerInfo, query: String, params: LibraryParams?): ListenableFuture<LibraryResult<Void>> =
        bg.submit<LibraryResult<Void>> {
            val ids = searchAll(query)
            main.post { session.notifySearchResultChanged(browser, query, ids.size, params) }
            LibraryResult.ofVoid()
        }

    override fun onGetSearchResult(session: MediaLibrarySession, browser: MediaSession.ControllerInfo, query: String, page: Int, pageSize: Int, params: LibraryParams?): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> =
        bg.submit<LibraryResult<ImmutableList<MediaItem>>> {
            val f = AutoTree.searchFolder(query)
            val items = searchAll(query).mapNotNull { id -> Store.track(id)?.let { song(f, it) } }
            LibraryResult.ofItemList(page(items, page, pageSize), params)
        }

    /** The library's matches; when there are none, YouTube Music's (kept until the app closes, like search in the app). */
    private fun searchAll(query: String): List<String> {
        AutoTree.searchCache?.takeIf { it.first == query }?.let { return it.second }
        var ids = AutoTree.search(query)
        if (ids.isEmpty() && query.isNotBlank()) ids = runCatching { YouTube.search(query, limit = 20) }.getOrDefault(emptyList()).also(Store::remember).map { it.id }
        AutoTree.searchCache = query to ids
        return ids
    }

    /** Track ids → playable items (unknown ids are dropped). */
    private fun items(ids: List<String>) = ids.mapNotNull(Store::track).map(itemFor)

    override fun onAddMediaItems(session: MediaSession, controller: MediaSession.ControllerInfo, mediaItems: MutableList<MediaItem>): ListenableFuture<MutableList<MediaItem>> =
        // a MediaItem from a controller arrives without its address: restore it by track id
        Futures.immediateFuture(mediaItems.map { mi -> Store.track(AutoTree.trackIdOf(mi.mediaId))?.let(itemFor) ?: mi }.toMutableList())

    override fun onSetMediaItems(session: MediaSession, controller: MediaSession.ControllerInfo, mediaItems: MutableList<MediaItem>, startIndex: Int, startPositionMs: Long): ListenableFuture<MediaSession.MediaItemsWithStartPosition> {
        val one = mediaItems.singleOrNull()
        if (one != null) {
            // "play <query> on Wavy" by voice: an item with just a search query
            val q = one.requestMetadata.searchQuery
            if (one.mediaId.isEmpty() && q != null) return bg.submit<MediaSession.MediaItemsWithStartPosition> { voice(q) }
            // a song tapped in a folder: the whole folder plays from it
            AutoTree.parsePlayable(one.mediaId)?.let { (f, tid) ->
                val ids = AutoTree.tracks(f) ?: listOf(tid)
                val list = items(ids)
                val at = list.indexOfFirst { it.mediaId == tid }
                if (at >= 0) return Futures.immediateFuture(MediaSession.MediaItemsWithStartPosition(list, at, startPositionMs))
            }
            // a folder played as a whole
            AutoTree.tracks(one.mediaId)?.let(::items)?.takeIf { it.isNotEmpty() }?.let {
                return Futures.immediateFuture(MediaSession.MediaItemsWithStartPosition(it, 0, 0))
            }
        }
        return Futures.transform(onAddMediaItems(session, controller, mediaItems), { MediaSession.MediaItemsWithStartPosition(it!!, startIndex, startPositionMs) }, MoreExecutors.directExecutor())
    }

    /** Voice request: matching songs, or with no words — liked songs (else the whole library) shuffled. */
    private fun voice(q: String): MediaSession.MediaItemsWithStartPosition {
        val l = Store.lib.value
        val ids = if (q.isBlank()) (AutoTree.tracks(AutoTree.LIKED, l)?.takeIf { it.isNotEmpty() } ?: AutoTree.tracks(AutoTree.LIBRARY, l).orEmpty()).shuffled()
            else searchAll(q)
        val list = items(ids)
        if (list.isEmpty()) throw IllegalStateException("nothing found for \"$q\"")
        return MediaSession.MediaItemsWithStartPosition(list, 0, 0)
    }

    /** "Play" on a headset or in the car with nothing queued: the queue from last time. */
    override fun onPlaybackResumption(session: MediaSession, controller: MediaSession.ControllerInfo): ListenableFuture<MediaSession.MediaItemsWithStartPosition> {
        val s = Store.lib.value.session
        val list = items(s.queue)
        if (list.isEmpty()) return Futures.immediateFailedFuture(UnsupportedOperationException("nothing to resume"))
        return Futures.immediateFuture(MediaSession.MediaItemsWithStartPosition(list, s.index.coerceIn(0, list.lastIndex), s.positionMs))
    }
}
