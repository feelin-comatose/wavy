package app.wavy.android.ui

import app.wavy.android.data.L
import app.wavy.android.data.Store
import app.wavy.android.data.Together
import app.wavy.android.data.Together.Event
import app.wavy.android.data.Together.Follow
import app.wavy.android.data.Track
import app.wavy.android.net.Mqtt
import app.wavy.android.player.PlayerConn
import app.wavy.android.yt.Spotify
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Listen together on the phone: the session (data/Together.kt) and the player. The host's player state goes out
 * to the relay; a guest's player follows it. Guests' own controls are locked in PlayerConn; "Add to queue" suggests the
 * song to the host. Docs: docs/listen-together.md.
 */
object TogetherState {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    /** the screen is open */
    val open = MutableStateFlow(false)
    val session = MutableStateFlow<Together.Session?>(null)
    /** bumps on every change inside the session (the screen redraws) */
    val tick = MutableStateFlow(0)
    val error = MutableStateFlow<String?>(null)
    /** guest: the host track being looked up on YouTube */
    val matching = MutableStateFlow<String?>(null)
    private var loop: Job? = null
    private var following: String? = null
    private val found = HashMap<String, Track>()
    private var lastSeek: Long? = null

    fun myName(): String = Store.lib.value.settings.together.name.trim().ifEmpty { android.os.Build.MODEL ?: L("Слушатель", "Listener") }

    private fun localId(hostId: String) = "lt:$hostId"

    private fun start(inv: Together.Invite, host: Boolean) {
        end(null)
        val relay = runCatching { Mqtt.Relay(inv.relayUrl, inv.topic) }.getOrElse { error.value = it.message; return }
        val s = Together.Session(inv, host, myName(), "android", relay, System.currentTimeMillis())
        s.setAllowAdd(Store.lib.value.settings.together.allowAdd)
        session.value = s
        error.value = null
        open.value = true
        PlayerConn.guest = !host
        PlayerConn.suggest = ::suggest
        if (!host) PlayerConn.followStop()
        loop = scope.launch { while (isActive) { step(); delay(300) } }
    }

    fun host() = start(Together.Invite.create(Store.lib.value.settings.together.relay), true)

    fun join(text: String) {
        val inv = runCatching { Together.Invite.parse(text) }.getOrElse { error.value = it.message; open.value = true; return }
        start(inv, false)
    }

    fun end(msg: String?) {
        loop?.cancel(); loop = null
        session.value?.let { s -> if (!s.ended) s.leave() }
        session.value = null
        PlayerConn.guest = false
        following = null; lastSeek = null; matching.value = null
        msg?.let { AppState.say(it) }
    }

    fun kick(id: String) { session.value?.kick(id); tick.value++ }
    fun allowAdd(on: Boolean) { session.value?.setAllowAdd(on); Store.settings { it.copy(together = it.together.copy(allowAdd = on)) }; tick.value++ }
    fun say(text: String) { session.value?.say(text); tick.value++ }

    /** Guest: "Add to queue" → a suggestion for the host. */
    private fun suggest(ids: List<String>) {
        val s = session.value ?: return
        if (s.state?.allowAdd != true) return AppState.say(L("Хост выключил добавление песен", "The host turned off adding songs"))
        ids.mapNotNull(Store::track).forEach(s::add)
        AppState.say(L("Предложено в общую очередь", "Suggested for the shared queue"))
    }

    private fun step() {
        val s = session.value ?: return
        val now = System.currentTimeMillis()
        val events = s.poll(now)
        for (e in events) when (e) {
            is Event.Joined -> AppState.say(L("${e.name} слушает с вами", "${e.name} is listening with you"))
            is Event.Left -> AppState.say(L("${e.name} вышел(а)", "${e.name} left"))
            is Event.Add -> if (Together.playableAsIs(e.track)) hostEnqueue(e.name, e.track) else findOnYouTube(e.track, e.name)
            is Event.Chat -> if (!open.value) AppState.say("${e.line.name}: ${e.line.text}")
            Event.Kicked -> return end(L("Хост убрал вас из сессии", "The host removed you from the session"))
            Event.Ended -> return end(L("Хост завершил совместное прослушивание", "The host ended the listening session"))
            else -> {}
        }
        if (s.host) {
            val st = PlayerConn.state.value
            val queue = st.queue.drop(st.index + 1).take(30).mapNotNull(Store::track)
            s.hostUpdate(now, Together.Snapshot(st.currentId?.let(Store::track), st.isPlaying, PlayerConn.position() / 1000.0, queue))
        } else follow(s, now)
        tick.value++
    }

    private fun hostEnqueue(name: String, t: Track) {
        if (Store.track(t.id) == null) Store.remember(listOf(t))
        PlayerConn.enqueue(listOf(t.id))
        AppState.say(L("$name добавляет «${t.title}»", "$name adds “${t.title}”"))
    }

    /** Look a track up on YouTube by artist, title and length (the same matching as Spotify import). */
    private fun findOnYouTube(t: Track, addBy: String?) {
        if (addBy == null) matching.value = t.id
        scope.launch {
            val r = withContext(Dispatchers.IO) { runCatching { Spotify.match(Spotify.SpTrack(t.title, t.artist, t.album, t.duration)) } }.getOrNull()
            if (addBy != null) { if (r != null) hostEnqueue(addBy, r) else AppState.say(L("$addBy предлагает песню, но её не нашлось на YouTube", "$addBy suggests a song that wasn't found on YouTube")); return@launch }
            if (matching.value == t.id) matching.value = null
            if (r == null) return@launch AppState.say(L("Не нашёл эту песню на YouTube — жду следующую", "Couldn't find this song on YouTube — waiting for the next one"))
            found[t.id] = r
            if (following == t.id) play(t.id, r)
        }
    }

    private fun play(hostId: String, t: Track) {
        val s = session.value ?: return
        val now = System.currentTimeMillis()
        val pos = s.expectedPos(now) ?: 0.0
        lastSeek = now
        PlayerConn.follow(t.copy(id = localId(hostId)), (pos * 1000).toLong(), s.state?.playing == true)
    }

    private fun follow(s: Together.Session, now: Long) {
        if (PlayerConn.controller == null) return // still connecting to the player service
        val st = PlayerConn.state.value
        val mine = following != null && st.currentId == localId(following!!)
        // couldn't load (network, an unavailable video): try again every 20 s instead of staying silent until the next song
        val failed = mine && st.error != null && matching.value == null && lastSeek?.let { now - it >= 20_000 } == true
        val local = Together.Local(if (failed) null else following, st.isPlaying, PlayerConn.position() / 1000.0, PlayerConn.duration() / 1000.0,
            loading = matching.value != null || st.buffering || !mine || st.error != null)
        when (val f = s.follow(now, local, lastSeek) ?: return) {
            is Follow.Load -> {
                following = f.track.id
                when {
                    Together.playableAsIs(f.track) -> { matching.value = null; play(f.track.id, f.track) }
                    found[f.track.id] != null -> play(f.track.id, found[f.track.id]!!)
                    else -> { PlayerConn.followStop(); findOnYouTube(f.track, null) }
                }
            }
            Follow.Play -> PlayerConn.followPlay(true)
            Follow.Pause -> PlayerConn.followPlay(false)
            is Follow.Seek -> { PlayerConn.followSeek((f.pos * 1000).toLong()); lastSeek = now }
            Follow.Stop -> { PlayerConn.followStop(); following = null }
        }
    }
}
