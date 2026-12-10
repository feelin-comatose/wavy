package app.wavy.android.player

import android.app.PendingIntent
import android.content.Intent
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.datasource.HttpDataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.exoplayer.source.ShuffleOrder
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import app.wavy.android.MainActivity
import app.wavy.android.data.Store
import app.wavy.android.overlay.FloatingBubble
import app.wavy.android.widget.WidgetView
import app.wavy.android.yt.YouTube

/**
 * Background playback: ExoPlayer + MediaSession. Provides a notification with buttons and control
 * from the lock screen, headphones and watches. While music plays, the service runs in the foreground.
 * It's a media library too: Android Auto browses and searches it through AutoLibrary.
 */
@androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
class PlaybackService : MediaLibraryService() {
    companion object {
        @Volatile private var instance: PlaybackService? = null
        /** The session's player while the service runs (for the home-screen widget, same process; main thread only). */
        val player: Player? get() = instance?.session?.player
    }

    private var session: MediaLibrarySession? = null
    private var bubble: FloatingBubble? = null
    private var errorsInRow = 0
    private var exo: ExoPlayer? = null
    private var cast: CastBridge? = null

    /** The song ids the current shuffle order was made for (to tell our own changes from new songs). */
    private var shuffledFor: List<String> = emptyList()
    /** The list index that was playing, to notice the shuffled queue starting over. */
    private var playingIdx = -1

    private fun ids(player: ExoPlayer) = (0 until player.mediaItemCount).map { player.getMediaItemAt(it).mediaId }

    /** The player's current shuffle order (list indices, in play order). */
    private fun currentOrder(player: ExoPlayer): List<Int> {
        val tl = player.currentTimeline
        if (tl.isEmpty) return emptyList()
        val out = ArrayList<Int>(tl.windowCount)
        var i = tl.getFirstWindowIndex(true)
        while (i != C.INDEX_UNSET && out.size < tl.windowCount) { out.add(i); i = tl.getNextWindowIndex(i, Player.REPEAT_MODE_OFF, true) }
        return out
    }

    private fun setOrder(player: ExoPlayer, order: List<Int>) =
        player.setShuffleOrder(ShuffleOrder.DefaultShuffleOrder(order.toIntArray(), System.currentTimeMillis()))

    /** Replaces ExoPlayer's plain random order with ours (Shuffle.kt, by the settings); the current song goes first. */
    private fun reshuffle(player: ExoPlayer, avoidSecond: Int = -1) {
        val ids = ids(player)
        shuffledFor = ids
        if (ids.isEmpty()) return
        val cur = player.currentMediaItemIndex
        val order = (listOf(cur) + Shuffle.orderFor(ids, Store.lib.value).filter { it != cur }).toMutableList()
        // the song that just ended doesn't play again right away
        if (avoidSecond >= 0 && order.size > 2 && order[1] == avoidSecond) { val j = 2 + kotlin.random.Random.nextInt(order.size - 2); order[1] = order[j]; order[j] = avoidSecond }
        setOrder(player, order)
    }

    /** The song list changed while shuffling: new songs are placed by the "added" setting, the rest keeps its order. */
    private fun playlistChanged(player: ExoPlayer) {
        val ids = ids(player)
        val old = shuffledFor
        if (ids == old) return // our own setShuffleOrder also reports a playlist change
        val k = ids.size - old.size
        var p = 0
        while (p < old.size && p < ids.size && ids[p] == old[p]) p++
        // a block of songs removed at p: ExoPlayer keeps the order of the rest
        if (k < 0 && old.isNotEmpty() && ids.subList(p, ids.size) == old.subList(p - k, old.size)) { shuffledFor = ids; return }
        // otherwise, unless a block of k songs was inserted at p, it's a new list
        if (old.isEmpty() || k <= 0 || ids.subList(p + k, ids.size) != old.subList(p, old.size)) return reshuffle(player)
        shuffledFor = ids
        val added = (p until p + k).toList()
        val rest = currentOrder(player).filter { it !in p until p + k }
        val at = rest.indexOf(player.currentMediaItemIndex) + 1
        val order = rest.toMutableList()
        val mode = Store.lib.value.settings.shuffleOpts.added
        when {
            p == Shuffle.playNextAt -> order.addAll(at, added)
            mode == "random" -> Shuffle.insertRandom(order, at - 1, added)
            mode == "reshuffle" -> {
                val upcoming = order.subList(at, order.size).toList() + added
                val sub = Shuffle.orderFor(upcoming.map { ids[it] }, Store.lib.value)
                while (order.size > at) order.removeAt(order.size - 1)
                order.addAll(sub.map { upcoming[it] })
            }
            else -> order.addAll(added)
        }
        setOrder(player, order)
    }

    override fun onCreate() {
        super.onCreate()
        Store.init(this)
        // faster start: begin playing after buffering 1 s of audio (default is 2.5 s)
        val loadControl = DefaultLoadControl.Builder()
            .setBufferDurationsMs(15_000, 120_000, 1_000, 2_000)
            .build()
        // the equalizer runs inside the audio sink (EqProcessor), so it hears everything the phone plays
        val renderers = object : DefaultRenderersFactory(this) {
            override fun buildAudioSink(context: android.content.Context, enableFloatOutput: Boolean, enableAudioTrackPlaybackParams: Boolean): AudioSink =
                DefaultAudioSink.Builder(context).setEnableFloatOutput(enableFloatOutput).setEnableAudioTrackPlaybackParams(enableAudioTrackPlaybackParams)
                    .setAudioProcessors(arrayOf(EqProcessor())).build()
        }
        val player = ExoPlayer.Builder(this, renderers)
            .setMediaSourceFactory(DefaultMediaSourceFactory(Media.dataSources(this)))
            .setLoadControl(loadControl)
            .setAudioAttributes(AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(), true)
            .setHandleAudioBecomingNoisy(true) // headphones unplugged — pause
            .setWakeMode(C.WAKE_MODE_NETWORK)
            // "previous" past N seconds restarts the song (Settings → Behavior; 0 — always the previous song)
            .setMaxSeekToPreviousPositionMs(Store.lib.value.settings.behavior.prevRestartSec.let { if (it <= 0f) Long.MAX_VALUE else (it * 1000).toLong() })
            .build()
        player.addListener(object : Player.Listener {
            override fun onPlayerError(error: PlaybackException) {
                val cause = error.cause
                // the YouTube link expired — forget it and try again
                if (cause is HttpDataSource.InvalidResponseCodeException && cause.responseCode == 403 && errorsInRow == 0) {
                    player.currentMediaItem?.localConfiguration?.uri?.let(Media::streamKey)?.let(YouTube::invalidate)
                    errorsInRow++
                    player.prepare(); player.play()
                    return
                }
                errorsInRow++
                if (errorsInRow < 5 && player.hasNextMediaItem()) { player.seekToNextMediaItem(); player.prepare(); player.play() }
            }
            override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
                if (reason != Player.MEDIA_ITEM_TRANSITION_REASON_PLAYLIST_CHANGED) errorsInRow = 0
                val prev = playingIdx
                playingIdx = player.currentMediaItemIndex
                // the shuffled queue starts over (repeat all): a new order every time round
                val tl = player.currentTimeline
                if (reason != Player.MEDIA_ITEM_TRANSITION_REASON_PLAYLIST_CHANGED && player.shuffleModeEnabled && player.repeatMode == Player.REPEAT_MODE_ALL
                    && Store.lib.value.settings.shuffleOpts.reshuffleOnRepeat && !tl.isEmpty && tl.windowCount > 2
                    && prev == tl.getLastWindowIndex(true) && playingIdx == tl.getFirstWindowIndex(true)) reshuffle(player, avoidSecond = prev)
            }
            override fun onIsPlayingChanged(isPlaying: Boolean) { if (isPlaying) errorsInRow = 0 }
            override fun onShuffleModeEnabledChanged(on: Boolean) { if (on) reshuffle(player) }
            override fun onTimelineChanged(timeline: Timeline, reason: Int) {
                if (reason != Player.TIMELINE_CHANGE_REASON_PLAYLIST_CHANGED) return
                if (player.shuffleModeEnabled) playlistChanged(player)
                Shuffle.playNextAt = -1
            }
        })
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val library = AutoLibrary(this) { session?.player ?: player }
        session = MediaLibrarySession.Builder(this, player, library)
            .setSessionActivity(open)
            .build()
        exo = player
        // the home-screen widget follows whichever player plays: the phone's or the cast device's
        val widget = object : Player.Listener {
            override fun onEvents(p: Player, events: Player.Events) {
                if (events.containsAny(Player.EVENT_MEDIA_ITEM_TRANSITION, Player.EVENT_PLAY_WHEN_READY_CHANGED, Player.EVENT_PLAYBACK_STATE_CHANGED))
                    WidgetView.render(this@PlaybackService)
            }
        }
        player.addListener(widget)
        cast = CastBridge(this, player, { session }, library, widget)
        bubble = FloatingBubble(this, player)
        instance = this
        WidgetView.render(this)
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaLibrarySession? = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        val p = session?.player
        if (p == null || !p.playWhenReady || p.mediaItemCount == 0) stopSelf()
    }

    override fun onDestroy() {
        bubble?.release()
        cast?.release(); cast = null
        session?.release()
        exo?.release(); exo = null
        session = null
        instance = null
        WidgetView.render(this)
        super.onDestroy()
    }
}
