package app.wavy.android.data

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** A track. Fields and names match the desktop version — for playlist sync. */
@Serializable
data class Track(
    val id: String,
    val type: String, // local | youtube | stream | radio | subsonic
    val path: String? = null, // for local: content:// URI
    val videoId: String? = null,
    val url: String? = null,
    val title: String,
    val artist: String = "",
    val album: String = "",
    val duration: Double = 0.0, // seconds
    val cover: String? = null,
    val addedAt: Long = 0,
    val video: Boolean = false,
) {
    val isLocal get() = type == "local"
    val hasVideo get() = video || videoId != null
    /** Small cover for lists (saves memory and traffic). */
    val thumb get() = videoId?.let { "https://i.ytimg.com/vi/$it/mqdefault.jpg" } ?: cover
}

/** An album built from the library's tracks (Store.albums). key — the lowercase name; artist "" — several artists. */
data class Album(val key: String, val name: String, val artist: String, val cover: String?, val addedAt: Long, val ids: List<String>)

@Serializable
data class Playlist(
    val id: String,
    val name: String,
    val trackIds: List<String> = emptyList(),
    val source: String? = null,
    val createdAt: Long = 0,
) {
    /** imported from a link or the own music server: "Sync" fetches it again */
    val isRemote get() = source?.startsWith("http") == true || source?.startsWith("subsonic:") == true
}

@Serializable
data class Settings(
    val shuffle: Boolean = false,
    /** how shuffle orders songs (docs/shuffle.md) */
    val shuffleOpts: ShuffleOpts = ShuffleOpts(),
    /** Settings → Look (docs/customization.md); the same field names as core/src/store.rs `Look` */
    val look: Look = Look(),
    /** Settings → Behavior (docs/customization.md); the same field names as core/src/store.rs `Behavior` */
    val behavior: Behavior = Behavior(),
    val repeat: String = "off", // off | all | one
    val autoUpdate: Boolean = true,
    val floatingPlayer: Boolean = false,
    val spotifyClientId: String = "",
    val spotifyClientSecret: String = "",
    /** Wi-Fi sync with the PC: address (192.168.1.5:3738) and PIN from Wavy's settings on the PC */
    val syncAddr: String = "",
    val syncPin: String = "",
    /** Listen together (docs/listen-together.md); the same fields as core/src/together.rs `TogetherSettings` */
    val together: TogetherSettings = TogetherSettings(),
    /** interface language: "ru" or "en" */
    val lang: String = "en",
    /** interface theme id (ui/Theme.kt): dark, amoled, light, ocean, sakura, forest, amber, twilight, neon, shrine, mecha, pastel */
    val theme: String = "dark",
    /** custom accent "#rrggbb" on top of the theme; "" — the theme's own */
    val accent: String = "",
    /** own background picture behind the interface: a copy in filesDir; "" — none */
    val background: String = "",
    /** how solid the screen is over the background (0.3 — the picture shows through a lot, 0.95 — barely) */
    val backgroundDim: Float = 0.75f,
    /** blur the background picture (Android 12+) so text over it stays easy to read */
    val backgroundBlur: Boolean = false,
    /** 10-band equalizer (Peq.BANDS): on, band gains in dB (−12…+12); the same fields as on the PC */
    val eqOn: Boolean = false,
    val eq: List<Float> = List(10) { 0f },
    /** Sound: preamp, parametric equalizer, AutoEq headphone correction (data/Peq.kt) */
    val hifi: Hifi = Hifi(),
    /** own music server (data/Subsonic.kt); the same field as on the PC */
    val subsonic: SubsonicServer = SubsonicServer(),
)

/** Listen together: the name others see ("" — the phone's model), own relay ("" — the public default), guests may add songs. */
@Serializable
data class TogetherSettings(val name: String = "", val relay: String = "", val allowAdd: Boolean = true)

/** Settings → Look. The phone uses uiScale, compactRows, showCovers, showNumbers, showDuration, hiddenNav (anime, search),
 *  startView (library, playlists, anime, search), remainingTime, lyricsSize; the rest is the desktop's. */
@Serializable
data class Look(
    val uiScale: Float = 1f,
    val compactRows: Boolean = false,
    val showCovers: Boolean = true,
    val showNumbers: Boolean = true,
    val showAlbum: Boolean = true,
    val showDuration: Boolean = true,
    val hiddenNav: List<String> = emptyList(),
    val startView: String = "library",
    val sidebarWidth: Float = 232f,
    val remainingTime: Boolean = false,
    /** the phone shows lyrics 4 sp bigger than this */
    val lyricsSize: Float = 15f,
)

/** Settings → Behavior. The phone uses prevRestartSec (after an app restart), resumeOnStart, countPlayAfter. */
@Serializable
data class Behavior(
    val seekStep: Float = 5f,
    val volumeStep: Float = 5f,
    /** 0 — "previous" always goes to the previous song */
    val prevRestartSec: Float = 3f,
    val singleClickPlay: Boolean = false,
    /** "paused" | "play" | "off" */
    val resumeOnStart: String = "paused",
    val countPlayAfter: Float = 30f,
)

/** Shuffle settings; the same fields and defaults as core/src/shuffle.rs `ShuffleOpts`. */
@Serializable
data class ShuffleOpts(
    /** "smart" (spread artists/albums) | "random" */
    val mode: String = "smart",
    val spreadArtists: Boolean = true,
    val spreadAlbums: Boolean = true,
    /** "A feat. B", "A, B" count as artist A */
    val mainArtistOnly: Boolean = true,
    /** versions of one song (same title) never back to back */
    val separateVersions: Boolean = true,
    /** 0 — strictly even gaps, 1 — loose */
    val randomness: Float = 0.2f,
    /** songs played in the last N hours go to the end; 0 — off */
    val recentHours: Int = 0,
    /** "none" | "liked" | "unplayed" | "top": these come earlier */
    val favor: String = "none",
    val favorStrength: Float = 0.5f,
    /** with repeat all: a new order every time round */
    val reshuffleOnRepeat: Boolean = true,
    /** songs added to the queue while shuffling: "end" | "random" | "reshuffle" */
    val added: String = "end",
    /** desktop only: on Android turning shuffle off always returns to the list's order */
    val restoreOrder: Boolean = true,
)

/** Saved queue — to pick up where you left off after a restart. */
@Serializable
data class Session(val queue: List<String> = emptyList(), val index: Int = 0, val positionMs: Long = 0)

@Serializable
data class Library(
    val tracks: Map<String, Track> = emptyMap(),
    val playlists: List<Playlist> = emptyList(),
    val settings: Settings = Settings(),
    val session: Session = Session(),
    val anime: List<Anime> = emptyList(),
    /** likes, newest first */
    val liked: List<String> = emptyList(),
    /** how many times the track played for longer than 30 seconds */
    val plays: Map<String, Int> = emptyMap(),
    /** what played when — for smart playlists */
    val history: List<Play> = emptyList(),
)

/** One play: track and time (ms). */
@Serializable
data class Play(val id: String, val at: Long)

val json = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
    explicitNulls = false
}

fun fmtTime(sec: Double): String {
    if (sec.isNaN() || sec <= 0) return "0:00"
    val s = sec.toLong()
    val h = s / 3600; val m = (s % 3600) / 60; val ss = s % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, ss) else "%d:%02d".format(m, ss)
}
