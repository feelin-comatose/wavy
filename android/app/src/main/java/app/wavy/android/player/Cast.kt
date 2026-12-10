package app.wavy.android.player

import android.content.Context
import android.net.Uri
import androidx.core.content.ContextCompat
import androidx.media3.cast.CastPlayer
import androidx.media3.cast.SessionAvailabilityListener
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.MediaSession
import app.wavy.android.data.L
import app.wavy.android.data.Store
import app.wavy.android.data.Track
import com.google.android.gms.cast.framework.CastContext
import com.google.android.gms.cast.framework.CastOptions
import com.google.android.gms.cast.framework.OptionsProvider
import com.google.android.gms.cast.framework.SessionProvider
import com.google.android.gms.cast.framework.media.CastMediaOptions
import com.google.android.gms.cast.CastMediaControlIntent
import kotlinx.coroutines.flow.MutableStateFlow

/** Cast setup, read by the Cast framework (manifest meta-data): Google's Default Media Receiver, no notification of its own. */
class CastOptionsProvider : OptionsProvider {
    override fun getCastOptions(ctx: Context): CastOptions = CastOptions.Builder()
        .setReceiverApplicationId(CastMediaControlIntent.DEFAULT_MEDIA_RECEIVER_APPLICATION_ID)
        // Wavy's own MediaSession and notification keep working while casting (the session switches to CastPlayer)
        .setCastMediaOptions(CastMediaOptions.Builder().setNotificationOptions(null).setMediaSessionEnabled(false).build())
        .setStopReceiverApplicationWhenEndingSession(true)
        .build()

    override fun getAdditionalSessionProviders(ctx: Context): List<SessionProvider>? = null
}

/** Cast state for the UI: is casting possible on this phone, and to which device it is casting now. Main thread. */
object Casting {
    /** cast devices are on the network (the Cast framework looks while the app is open), so the cast button shows */
    val available = MutableStateFlow(false)
    /** name of the device being cast to; null — playing on the phone */
    val device = MutableStateFlow<String?>(null)
    /** why casting stopped (no Wi-Fi…), shown in the cast dialog */
    val problem = MutableStateFlow<String?>(null)

    @Volatile var context: CastContext? = null; private set
    private var starting = false
    private val waiting = ArrayList<(CastContext) -> Unit>()

    /** Starts the Cast framework once (asynchronously); `then` runs when it's ready, never without Play services. */
    fun init(ctx: Context, then: (CastContext) -> Unit = {}) {
        context?.let { then(it); return }
        waiting += then
        if (starting) return
        starting = true
        val app = ctx.applicationContext
        runCatching {
            CastContext.getSharedInstance(app, ContextCompat.getMainExecutor(app))
                .addOnSuccessListener { cc ->
                    context = cc
                    available.value = cc.castState != com.google.android.gms.cast.framework.CastState.NO_DEVICES_AVAILABLE
                    cc.addCastStateListener { st -> available.value = st != com.google.android.gms.cast.framework.CastState.NO_DEVICES_AVAILABLE }
                    cc.sessionManager.currentCastSession?.castDevice?.friendlyName?.let { if (device.value == null && cc.sessionManager.currentCastSession?.isConnected == true) device.value = it }
                    waiting.toList().forEach { it(cc) }
                    waiting.clear()
                }
                .addOnFailureListener { waiting.clear() }
        }.onFailure { waiting.clear() }
    }

    /** Stop casting: playback comes back to the phone, paused. */
    fun stop() { context?.sessionManager?.endCurrentSession(true) }
}

/**
 * Switches PlaybackService's session between the phone's ExoPlayer and a CastPlayer when a cast session starts or ends.
 * While casting, songs get addresses on CastServer, which serves them from the phone over Wi-Fi.
 */
@androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
class CastBridge(
    private val ctx: Context,
    private val local: ExoPlayer,
    private val session: () -> MediaSession?,
    private val library: AutoLibrary,
    private val listener: Player.Listener,
) : SessionAvailabilityListener {
    private var cast: CastPlayer? = null
    private var server: CastServer? = null
    private var released = false
    /** the session plays on the cast device */
    private var active = false
    private val sources by lazy { Media.dataSources(ctx) }

    init {
        Casting.init(ctx) { cc ->
            if (released) return@init
            cast = CastPlayer(cc).also {
                it.addListener(listener)
                it.setSessionAvailabilityListener(this)
                if (it.isCastSessionAvailable) onCastSessionAvailable()
            }
        }
    }

    /** MIME type the cast device is told; the server also sends it as Content-Type. */
    private fun mimeOf(t: Track): String = when {
        t.isLocal -> t.path?.let { runCatching { ctx.contentResolver.getType(Uri.parse(it)) }.getOrNull() } ?: if (t.video) "video/mp4" else "audio/mpeg"
        t.type == "radio" -> "audio/mpeg"
        t.type == "subsonic" -> app.wavy.android.data.Subsonic.mime(app.wavy.android.data.Subsonic.parseRef(t.url ?: "")?.second ?: "mp3")
        else -> "audio/mp4" // YouTube: m4a is preferred (YouTube.audioStream)
    }

    /** A song as the cast device sees it: its audio (and a phone-only cover) on the phone's server. */
    private fun castItem(base: String, srv: CastServer, t: Track): MediaItem {
        val local = Media.item(t)
        val cover = t.cover ?: t.thumb
        val art = when {
            cover == null -> null
            cover.startsWith("http") -> Uri.parse(cover)
            t.video -> null // the "cover" of a phone video is the video itself
            else -> Uri.parse(base + srv.path("art", t.id))
        }
        return local.buildUpon().setUri(base + srv.path("a", t.id)).setMimeType(mimeOf(t))
            .setMediaMetadata(local.mediaMetadata.buildUpon().setArtworkUri(art).build()).build()
    }

    /** What the server sends for a track: its audio through the player's own data sources (cache, YouTube links, files). */
    private fun body(kind: String, id: String): CastServer.Body? {
        val t = Store.track(id) ?: return null
        return when (kind) {
            "a" -> DataBody(sources.createDataSource(), Uri.parse(Media.uriOf(t)), mimeOf(t))
            "art" -> t.cover?.takeIf { it.startsWith("content:") && !t.video }?.let { DataBody(sources.createDataSource(), Uri.parse(it), "image/jpeg") }
            else -> null
        }
    }

    private class DataBody(private val ds: DataSource, private val uri: Uri, override val type: String) : CastServer.Body {
        override fun open(position: Long): Long {
            val n = ds.open(DataSpec.Builder().setUri(uri).setPosition(position).build())
            return if (n == C.LENGTH_UNSET.toLong()) -1 else n
        }
        override fun read(buf: ByteArray, off: Int, len: Int): Int = ds.read(buf, off, len).let { if (it == C.RESULT_END_OF_INPUT) -1 else it }
        override fun close() = ds.close()
    }

    override fun onCastSessionAvailable() {
        val c = cast ?: return
        val ip = CastServer.lanAddress()
        if (ip == null) {
            // without a local network the cast device can't reach the phone
            Casting.problem.value = L("Трансляция работает только по Wi-Fi: телефон и устройство должны быть в одной сети", "Casting needs Wi-Fi: the phone and the device must be on the same network")
            Casting.stop()
            return
        }
        Casting.problem.value = null
        val srv = CastServer(::body).start()
        server = srv
        val base = "http://$ip:${srv.port}"
        library.itemFor = { castItem(base, srv, it) }
        val items = (0 until local.mediaItemCount).mapNotNull { Store.track(AutoTree.trackIdOf(local.getMediaItemAt(it).mediaId)) }.map(library.itemFor)
        c.repeatMode = local.repeatMode
        if (items.isNotEmpty()) c.setMediaItems(items, local.currentMediaItemIndex.coerceIn(0, items.lastIndex), local.currentPosition.coerceAtLeast(0))
        c.playWhenReady = local.playWhenReady
        local.stop() // keeps the queue, in case the cast device drops off
        session()?.player = c
        active = true
        Casting.device.value = Casting.context?.sessionManager?.currentCastSession?.castDevice?.friendlyName ?: L("устройство", "the device")
    }

    override fun onCastSessionUnavailable() {
        val c = cast ?: return
        if (!active) return
        active = false
        val ids = (0 until c.mediaItemCount).map { c.getMediaItemAt(it).mediaId }
        val idx = c.currentMediaItemIndex
        val pos = c.currentPosition
        library.itemFor = Media::item
        val items = ids.mapNotNull(Store::track).map(Media::item)
        // back on the phone, paused (no sudden sound from the phone's speaker)
        local.playWhenReady = false
        if (items.isNotEmpty()) local.setMediaItems(items, idx.coerceIn(0, items.lastIndex), pos.coerceAtLeast(0))
        local.prepare()
        session()?.player = local
        server?.stop(); server = null
        Casting.device.value = null
    }

    fun release() {
        released = true
        cast?.let { it.setSessionAvailabilityListener(null); it.removeListener(listener); it.release() }
        cast = null
        server?.stop(); server = null
        Casting.device.value = null
    }
}
