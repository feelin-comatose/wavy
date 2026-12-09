package app.wavy.android.widget

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.BitmapShader
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Shader
import android.os.Build
import android.os.Bundle
import android.util.SizeF
import android.view.KeyEvent
import android.view.View
import android.widget.RemoteViews
import androidx.compose.ui.graphics.toArgb
import androidx.core.content.ContextCompat
import androidx.media3.common.Player
import app.wavy.android.MainActivity
import app.wavy.android.R
import app.wavy.android.data.L
import app.wavy.android.data.Store
import app.wavy.android.data.Track
import app.wavy.android.player.ArtProvider
import app.wavy.android.player.AutoTree
import app.wavy.android.player.PlaybackService
import app.wavy.android.ui.Pal
import app.wavy.android.ui.Themes
import java.util.concurrent.Executors

/**
 * Home-screen player: cover, title and artist, previous / play-pause / next and the heart.
 * Follows the app's theme and accent; tapping the cover or the title opens Wavy.
 * Buttons act on the player directly (it lives in this process); "play" with the player stopped
 * goes through PlaybackService as a media button, which starts it and resumes the last queue.
 */
class PlayerWidget : AppWidgetProvider() {
    override fun onUpdate(ctx: Context, mgr: AppWidgetManager, ids: IntArray) = WidgetView.render(ctx)

    override fun onAppWidgetOptionsChanged(ctx: Context, mgr: AppWidgetManager, id: Int, opts: Bundle) = WidgetView.render(ctx)

    override fun onReceive(ctx: Context, intent: Intent) {
        val p = PlaybackService.player
        when (intent.action) {
            WidgetView.PAUSE -> p?.pause()
            WidgetView.NEXT -> p?.takeIf { it.mediaItemCount > 0 }?.seekToNext()
            WidgetView.PREV -> p?.takeIf { it.mediaItemCount > 0 }?.seekToPrevious()
            WidgetView.LIKE -> {
                Store.init(ctx)
                val t = intent.getStringExtra(WidgetView.EXTRA_ID)?.let(Store::track) ?: return
                if (!Store.lib.value.tracks.containsKey(t.id)) Store.addTracks(listOf(t))
                Store.setLiked(listOf(t.id), !Store.isLiked(t.id))
                Store.flush() // the process may stop right after a broadcast
            }
            else -> return super.onReceive(ctx, intent)
        }
        WidgetView.render(ctx)
    }
}

/** Builds and pushes the widget's views; PlaybackService and the app call [render] when something changes. */
object WidgetView {
    const val PAUSE = "app.wavy.android.widget.PAUSE"
    const val NEXT = "app.wavy.android.widget.NEXT"
    const val PREV = "app.wavy.android.widget.PREV"
    const val LIKE = "app.wavy.android.widget.LIKE"
    const val EXTRA_ID = "id"
    /** cover size in pixels: the views are sent to the launcher twice (two sizes), so it stays small */
    private const val ART = 240

    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    private val bg = Executors.newSingleThreadExecutor { r -> Thread(r, "wavy-widget").apply { isDaemon = true } }
    /** (cover address, its rounded picture or null if it didn't load) */
    @Volatile private var art: Pair<String, Bitmap?>? = null
    @Volatile private var loading: String? = null

    private fun ids(ctx: Context) = AppWidgetManager.getInstance(ctx).getAppWidgetIds(ComponentName(ctx, PlayerWidget::class.java))

    /** Redraw every placed widget (cheap when there are none). */
    fun render(ctx: Context) {
        val app = ctx.applicationContext
        val ids = runCatching { ids(app) }.getOrNull() ?: return
        if (ids.isEmpty()) return
        Store.init(app)
        val p = PlaybackService.player
        // the player's song, or with the player stopped, the one the queue was left at
        val t = (p?.currentMediaItem?.mediaId?.let(AutoTree::trackIdOf) ?: Store.lib.value.session.let { it.queue.getOrNull(it.index) })?.let(Store::track)
        val playing = p != null && p.playWhenReady && p.playbackState != Player.STATE_ENDED && p.playbackState != Player.STATE_IDLE
        val pal = Themes.current
        val cover = cover(app, t, pal)
        val mgr = AppWidgetManager.getInstance(app)
        val big = { build(app, R.layout.widget_player, t, playing, pal, cover) }
        val small = { build(app, R.layout.widget_player_small, t, playing, pal, cover) }
        runCatching {
            if (Build.VERSION.SDK_INT >= 31) mgr.updateAppWidget(ids, RemoteViews(mapOf(SizeF(180f, 40f) to small(), SizeF(180f, 100f) to big())))
            else for (id in ids) mgr.updateAppWidget(id, if (mgr.getAppWidgetOptions(id).getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT, 110) < 100) small() else big())
        }
    }

    private fun build(ctx: Context, layout: Int, t: Track?, playing: Boolean, pal: Pal, cover: Bitmap): RemoteViews {
        val rv = RemoteViews(ctx.packageName, layout)
        val text = pal.text.toArgb(); val muted = pal.muted.toArgb()
        rv.setInt(R.id.w_bg, "setColorFilter", pal.bg2.toArgb())
        rv.setTextViewText(R.id.w_title, t?.title ?: "Wavy")
        rv.setTextColor(R.id.w_title, text)
        rv.setTextViewText(R.id.w_artist, t?.artist?.ifEmpty { null } ?: if (t == null) L("Ничего не играет", "Nothing is playing") else "")
        rv.setTextColor(R.id.w_artist, muted)
        rv.setImageViewBitmap(R.id.w_cover, cover)
        rv.setContentDescription(R.id.w_cover, L("Открыть Wavy", "Open Wavy"))
        for (id in listOf(R.id.w_prev, R.id.w_next)) rv.setInt(id, "setColorFilter", text)
        rv.setContentDescription(R.id.w_prev, L("Назад", "Previous"))
        rv.setContentDescription(R.id.w_next, L("Вперёд", "Next"))
        rv.setInt(R.id.w_play_bg, "setColorFilter", pal.accent.toArgb())
        rv.setInt(R.id.w_play_icon, "setColorFilter", pal.onAccent.toArgb())
        rv.setImageViewResource(R.id.w_play_icon, if (playing) R.drawable.ic_w_pause else R.drawable.ic_w_play)
        rv.setContentDescription(R.id.w_play, if (playing) L("Пауза", "Pause") else L("Играть", "Play"))
        val liked = t != null && Store.isLiked(t.id)
        rv.setImageViewResource(R.id.w_like, if (liked) R.drawable.ic_w_heart else R.drawable.ic_w_heart_outline)
        rv.setInt(R.id.w_like, "setColorFilter", if (liked) pal.accent.toArgb() else muted)
        rv.setContentDescription(R.id.w_like, if (liked) L("Убрать из «Любимого»", "Remove from “Liked”") else L("В «Любимое»", "Add to “Liked”"))
        rv.setViewVisibility(R.id.w_like, if (t == null) View.INVISIBLE else View.VISIBLE)

        val open = PendingIntent.getActivity(ctx, 0, Intent(ctx, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        rv.setOnClickPendingIntent(R.id.w_cover, open)
        rv.setOnClickPendingIntent(R.id.w_texts, open)
        rv.setOnClickPendingIntent(R.id.w_play, when {
            playing -> broadcast(ctx, PAUSE)
            t != null -> play(ctx)
            else -> open // nothing to resume: open the app to pick something
        })
        rv.setOnClickPendingIntent(R.id.w_prev, broadcast(ctx, PREV))
        rv.setOnClickPendingIntent(R.id.w_next, broadcast(ctx, NEXT))
        if (t != null) rv.setOnClickPendingIntent(R.id.w_like, broadcast(ctx, LIKE, t.id))
        return rv
    }

    private fun broadcast(ctx: Context, action: String, id: String? = null): PendingIntent =
        PendingIntent.getBroadcast(ctx, action.hashCode(), Intent(ctx, PlayerWidget::class.java).setAction(action).apply { id?.let { putExtra(EXTRA_ID, it) } },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)

    /**
     * "Play" as a media button to PlaybackService, started in the foreground (like the notification's play button):
     * it may not be running, and then it resumes the last queue (AutoLibrary.onPlaybackResumption).
     */
    private fun play(ctx: Context): PendingIntent {
        val i = Intent(Intent.ACTION_MEDIA_BUTTON).setComponent(ComponentName(ctx, PlaybackService::class.java))
            .putExtra(Intent.EXTRA_KEY_EVENT, KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_PLAY))
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        return if (Build.VERSION.SDK_INT >= 26) PendingIntent.getForegroundService(ctx, KeyEvent.KEYCODE_MEDIA_PLAY, i, flags)
        else PendingIntent.getService(ctx, KeyEvent.KEYCODE_MEDIA_PLAY, i, flags)
    }

    /** The track's cover, rounded; the first time it loads in the background and the widget redraws. */
    private fun cover(ctx: Context, t: Track?, pal: Pal): Bitmap {
        val src = t?.thumb ?: t?.cover
        val a = art
        if (src != null && a?.first == src) return a.second ?: placeholder(ctx, pal)
        if (src != null && loading != src) {
            loading = src
            bg.execute {
                val bmp = runCatching {
                    ArtProvider.uri(ctx, src)?.let { u -> ctx.contentResolver.openInputStream(u)?.use { BitmapFactory.decodeStream(it) } }
                }.getOrNull()
                art = src to bmp?.let(::rounded)
                loading = null
                main.post { render(ctx) } // the player may only be read on the main thread
            }
        }
        return placeholder(ctx, pal)
    }

    /** A square cut from the middle of the picture, with rounded corners. */
    private fun rounded(src: Bitmap): Bitmap {
        val out = Bitmap.createBitmap(ART, ART, Bitmap.Config.ARGB_8888)
        val side = minOf(src.width, src.height).toFloat()
        val m = Matrix().apply {
            val k = ART / side
            setScale(k, k)
            postTranslate(-(src.width - side) / 2 * k, -(src.height - side) / 2 * k)
        }
        val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG).apply { shader = BitmapShader(src, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP).apply { setLocalMatrix(m) } }
        Canvas(out).drawRoundRect(RectF(0f, 0f, ART.toFloat(), ART.toFloat()), ART * 0.12f, ART * 0.12f, paint)
        return out
    }

    @Volatile private var placeholderFor: Pair<Pal, Bitmap>? = null

    /** No cover: a note on the theme's panel color. */
    private fun placeholder(ctx: Context, pal: Pal): Bitmap {
        placeholderFor?.takeIf { it.first == pal }?.let { return it.second }
        val out = Bitmap.createBitmap(ART, ART, Bitmap.Config.ARGB_8888)
        val c = Canvas(out)
        c.drawRoundRect(RectF(0f, 0f, ART.toFloat(), ART.toFloat()), ART * 0.12f, ART * 0.12f, Paint(Paint.ANTI_ALIAS_FLAG).apply { color = pal.bg3.toArgb() })
        ContextCompat.getDrawable(ctx, R.drawable.ic_w_note)?.mutate()?.let { d ->
            d.setTint(pal.muted.toArgb())
            val s = ART * 3 / 8
            d.setBounds((ART - s) / 2, (ART - s) / 2, (ART + s) / 2, (ART + s) / 2)
            d.draw(c)
        }
        placeholderFor = pal to out
        return out
    }
}
