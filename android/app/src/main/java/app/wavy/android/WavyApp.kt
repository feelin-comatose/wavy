package app.wavy.android

import android.app.Application
import app.wavy.android.data.Store
import app.wavy.android.widget.WidgetView
import app.wavy.android.yt.YouTube
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

class WavyApp : Application() {
    override fun onCreate() {
        super.onCreate()
        app.wavy.android.data.Lang.reader = { name -> runCatching { assets.open(name).bufferedReader().use { it.readText() } }.getOrNull() }
        Store.init(this)
        app.wavy.android.data.Offline.init(filesDir)
        app.wavy.android.data.Lyrics.init(filesDir)
        Thread { runCatching { YouTube.init() } }.start()
        // the home-screen widget follows the theme, the language and likes
        CoroutineScope(SupervisorJob() + Dispatchers.Main).launch {
            Store.lib.map { l -> listOf(l.settings.theme, l.settings.accent, l.settings.lang, l.liked.size, l.liked.firstOrNull()) }
                .distinctUntilChanged().drop(1).collect { WidgetView.render(this@WavyApp) }
        }
    }
}
