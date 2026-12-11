# Customizing Wavy

Everything in Wavy that can be changed, in one place. On the PC, open **Settings** at the bottom
of the sidebar (or `Ctrl+K` → "Settings"). On the phone, it's the **Settings** tab. Changes apply
right away and are saved on their own.

This guide is also inside the app. PC: **Help** at the bottom of the sidebar, `F1`, or "All
settings explained" in Settings. Phone: Settings → "All settings explained". It's in the app's
language (in English for languages other than English and Russian).

Each section below says where it applies: **PC**, **phone**, or both. The PC and the phone keep
their settings separately (syncing moves playlists and tracks, not settings).

Contents:
[Language](#language) · [Theme](#theme) · [Look](#look) · [Behavior](#behavior) ·
[Shuffle](#shuffle) · [Sound](#sound) · [Keys and hotkeys](#keys-and-hotkeys) ·
[Window and tray](#window-and-tray) · [Overlay](#overlay) · [Discord](#discord) ·
[Stream](#stream) · [YouTube](#youtube) · [Cache and offline](#cache-and-offline) ·
[Scrobbling](#scrobbling) · [Anime](#anime) · [Video](#video) · [Sync with the phone](#sync-with-the-phone) ·
[Listen together](#listen-together) · [Spotify](#spotify) · [Own music server](#own-music-server) · [Music folders](#music-folders) ·
[Folders](#folders) · [Editing tracks](#editing-tracks) · [Tags and covers](#tags-and-covers) · [Podcasts](#podcasts) · [Audiobooks](#audiobooks) ·
[Addons](#addons) · [Backups](#backups) · [Updates](#updates) · [Where settings live](#where-settings-live)

## Language

**PC, phone.** English (the default for new installs), Russian, Ukrainian, Spanish, German or Japanese, at the very top of
Settings. It switches instantly, without a restart. On the PC the tray menu follows after a restart. The help pages exist in
English and Russian; with another language they show in English.

## Theme

**PC, phone.**

| Setting | What it does |
| --- | --- |
| **Theme** | Dark (the default black and white), Black (AMOLED), Light, Ocean, Sakura, Forest, Amber, Twilight, Neon, Shrine, Mecha, Pastel. The PC and the phone have the same themes. |
| **Custom accent color** | Replaces the theme's accent (buttons, the playing song, sliders) with any color. On the PC, text on the accent switches between black and white by itself so it stays readable. "Reset" goes back to the theme's own color. The phone has a set of swatches plus a field for any `#rrggbb`. |
| **Background** | Any picture behind the interface. **Panel opacity** (30–95%) says how much of it shows through; **Blur the picture** makes text over it easier to read (on the phone: Android 12 and newer). |

## Look

**PC; the phone has the options marked "phone too".**

| Setting | Default | What it does |
| --- | --- | --- |
| **Interface size** | 100% | Scales the whole interface from 80% to 160%: text, buttons, covers. Handy on a 4K screen or a small laptop. On the PC `Ctrl+plus` and `Ctrl+minus` change it in 10% steps and `Ctrl+0` brings back 100%. *Phone too.* |
| **Compact track list** | Off | Lower rows with smaller covers, so more songs fit on screen. *Phone too.* |
| **Show in lists: covers / numbers / album / duration** | All on | Turn off the columns you don't need. With numbers off, the playing song still gets its icon. *Phone too, except album* (the phone has no album column). |
| **In the sidebar** | All shown | Untick sections you never use: Albums, Artists, Folders, Liked, Recap, Search, For you, Anime, Podcasts, Audiobooks, Smart playlists. Library, playlists and Settings always stay. *Phone:* the Anime and Search tabs can be hidden. |
| **Open at startup** | Library | The page Wavy opens on: Library, Liked, Albums, Artists, Folders, For you, Anime, Podcasts, Audiobooks, Search or Recap. *Phone:* Library, Playlists, Anime or Search. |
| **Sidebar width** | 232 px | 190–320 px. Wider shows longer playlist names. |
| **Player shows the time left** | Off | The player shows "-2:31" (time left) instead of the song's length. Clicking (tapping) the time in the player switches it too. *Phone too.* |
| **Lyrics text size** | 15 | 12–28. The current line is a bit bigger. The phone shows lyrics slightly larger at the same value. *Phone too.* |

**Reset this section** puts every Look option back to its default.

## Behavior

**PC; the phone has the options marked "phone too".**

| Setting | Default | What it does |
| --- | --- | --- |
| **←/→ seek by** | 5 s | How far the arrow keys jump, 1–60 seconds. |
| **↑/↓ change the volume by** | 5% | 1–25% per key press. |
| **"Previous" restarts the song after** | 3 s | Pressing "previous" later than this into a song starts it over; earlier goes to the previous song. **0** means "previous" always goes to the previous song. *Phone too* (applies after restarting the app). |
| **A song in a list plays on** | Double click | **Single click** plays a song with one click. Select songs with Ctrl/Shift-click or a right click then. |
| **At startup, last time's queue** | Paused | **Paused**: the queue is back, at the same spot, waiting for play. **Plays right away**: it starts playing. **Don't restore**: Wavy starts with an empty player. *Phone too.* |
| **A play counts after** | 30 s | How long a song must play to count as a play: for "Most played", history, Recap and smart playlists. 5–240 seconds. Last.fm and ListenBrainz have their own rule (half the song or 4 minutes). *Phone too.* |

## Shuffle

**PC, phone.** How shuffle mixes songs: smart (like Spotify) or plain random, spreading artists
and albums, randomness, liked or rarely played songs first, recently played last, a new order on
repeat, where added songs go. It has its own guide: [Shuffle](shuffle.md).

## Sound

**PC.** The sliders button in the player opens the sound panel.

| Setting | What it does |
| --- | --- |
| **Output** | The audio device. "System default" follows Windows. If the chosen device is unplugged, Wavy uses the default until it's back. |
| **Exclusive mode (bit-perfect)** | *Windows only, off by default.* Songs from your computer go straight to the device at their own sample rate and bit depth, bypassing the Windows mixer. While it's on, the **equalizer, speed, volume normalization, crossfade and visualizer are off** for those songs, and other programs can't be heard on that device. At 100% volume the sound reaches the device untouched. YouTube, radio and server songs, and videos, play as usual. If the device doesn't accept a file's format, that song plays through the normal output and Wavy says why. |
| **Visualizer** | Spectrum bars in the player while music plays. |
| **Speed** | 0.5×–2×. The pitch changes with the speed, like nightcore or slowed versions; with **Keep the pitch** on, it's faster or slower in the same voice. Audiobooks and podcasts always keep the pitch. "Normal" resets it. |
| **Crossfade** | 0–12 seconds of overlap between songs. Off by default. With crossfade off, songs follow each other **without a gap** (gapless): the next song starts on the very next sample, so live albums and DJ mixes play as one piece. This works for your own files and for songs already in the cache (the next YouTube song is fetched in advance); in exclusive mode and with videos, songs still change the usual way. |
| **Normalize volume** | Brings quiet songs up and loud ones down, so you don't keep reaching for the volume. Files with ReplayGain tags use them instead of measuring. |
| **ReplayGain** | Shown with Normalize volume on. **Track** (the default): every song at the same loudness. **Album**: the album's gain, so an album's quiet songs stay quiet next to its loud ones (track gain when a file has no album gain). **Auto**: album gain while an album's songs play in a row, track gain in a mix. Applies to songs from your computer from the next song on. |
| **Measure loudness** | Shown with Normalize volume on. Measures, in the background, the loudness of every song that has no ReplayGain tags (your own files, and YouTube and server songs already downloaded) the way ReplayGain 2.0 does (EBU R128, to −18 LUFS), and remembers it, so those songs get a fixed level too instead of one guessed while they play. An album's songs are measured together, so **Album** works for them as well. Nothing in your files changes. Press it again after adding music; songs already measured are skipped. |
| **Equalizer** | 10 bands, ±12 dB, with presets (flat, bass, vocals and others). *Phone too.* |
| **Parametric equalizer** | Filters with any frequency, gain and width (Q): **PK** (peak) lifts or cuts a band around its frequency, **LS**/**HS** (low/high shelf) everything below/above it; click the type to change it, drag or type the numbers, **×** removes a filter. It works on top of the 10 bands, with its own switch, and the **Preamp** lowers the level so boosts don't clip. **Import…** loads filters from an EqualizerAPO or AutoEq text file (`ParametricEQ.txt`), **Save…** writes them to one. *Phone too.* |
| **Headphone correction (AutoEq)** | Type your headphone model under the equalizer and pick it from the list: its correction from the [AutoEq](https://github.com/jaakkopasanen/AutoEq) project loads into the **parametric equalizer** (the precise filters AutoEq computed), so the 10 bands stay free for your taste. Models without a parametric profile get the 10-band one in the equalizer instead. Some models have several measurements; the list says whose. The level drops by the profile's preamp (shown under the name) so boosts don't clip. You can still edit the filters by hand. **Turn off** removes the correction. The list (about 1 MB) downloads the first time you search and is kept for a month. *Phone too.* |

**Sleep timer** (the moon button, PC and phone): stop in 15, 30, 45, 60 or 90 minutes, or after
the current song.

**Play on a TV or speaker** (PC). The cast button in the player finds DLNA/UPnP players on your network:
smart TVs, AV receivers, network speakers. Pick one and the music plays there; the player bar keeps
working as usual (pause, seeking, volume, next song, lyrics), and **This computer** in the same menu
brings the sound back. Your own files, downloaded songs, podcasts and radio can be cast (formats a
player may not read are converted to MP3 on the fly); videos can't yet. The TV fetches the song from
Wavy over your network, so your firewall may ask once whether to allow Wavy on private networks.

**Karaoke** (PC). Right-click a song → **Make a karaoke version…** splits it into the music and the
voice. The first time, Wavy downloads the separation model (about 53 MB) and the engine that runs it
(about 15–25 MB); after that a song takes about a minute, in the background, and nothing is sent
anywhere. When it's ready, the microphone button in the player switches between the **song as it
is**, the **music without the voice** and the **voice alone**, at the same place in the song. It works
for your own files and for songs already downloaded. The versions take about 15 MB per song;
**Delete the karaoke version** in the same menu removes them. Backing vocals may stay in the music.

**Auto-DJ** (PC). **Auto-DJ** at the top of the queue reorders the songs after the current one so each
flows into the next: the same or a neighbouring key and a close tempo, the way DJs mix (keys are shown
in Camelot notation: 8A is A minor, and its neighbours are 7A, 9A and 8B). Wavy works out each song's
tempo (BPM) and key from the sound; songs you play get done along the way, and **Detect tempo and key**
in the Sound panel does the whole library at once. Only songs with a file on disk can be analysed (your
own files and downloaded songs); the rest go to the end of the queue. Tempo and key also show in the
queue and work as rules in smart playlists ("Tempo, BPM greater than 140" for a workout).

## Keys and hotkeys

**PC.**

- **Keys in the window:** Space pause · ←/→ seek (step: [Behavior](#behavior)) ·
  Ctrl+←/→ previous/next song · ↑/↓ volume (step: [Behavior](#behavior)) · M mute · L like ·
  Q queue · T lyrics · S shuffle · R repeat · Ctrl+F search · Ctrl+K command palette ·
  Ctrl+Z undo a delete · Ctrl+plus/minus/0 interface size ([Look](#look)) · F1 this guide.
  These are fixed.
- **Global hotkeys** (Settings → Convenience) work everywhere, also in games: play/pause, next,
  previous, louder, quieter, like the current song, skip an anime opening (+85 s), mini player,
  overlay over games, lock/move the overlay. Click a combination and press a
  new one. Esc cancels, Backspace turns it off, "default" brings the original back. A combination
  shown in red is taken by another program.

## Window and tray

**PC.** Settings → Convenience.

- **The close button minimizes to tray** (Windows): music keeps playing; quit from the tray menu.
- **Mini player on top of all windows**: a small always-on-top player. Drag it to move it.

**Phone.** **Mini player over apps**: a floating player over games and other apps while Wavy is
minimized (Android asks for the permission).

## Overlay

**PC.** Settings → Overlay. "Now playing" for OBS and over games.

| Setting | What it does |
| --- | --- |
| **Link for OBS** | Add it in OBS as a Browser Source (500×160; vertical 260×320; with queue or lyrics 260 high). |
| **OBS style** | Card, Compact, Vertical, Minimal, Text only, Vinyl. Can also be set in the link: `?theme=compact`. |
| **Show what's next in the queue** / **Lyrics** | Extra lines in the overlay. |
| **Hide after, sec** | Hides the overlay this many seconds after a song starts (0: always shown). |
| **Port** | The local port (default 3737). Change it if another program uses it. |
| **Overlay over games** | The same overlay as a window over games (borderless window mode). **Move/Lock** to place it; Ctrl+Shift+O shows/hides it, Ctrl+Shift+L locks/moves it. |

## Discord

**PC.** Show what you're listening to in your Discord profile. Needs your own Application ID
from discord.com/developers (its name shows after "Listening to"). **"Open track" button**
adds a button that opens YouTube tracks.

## Stream

**PC.** For streamers.

- **Twitch chat requests**: viewers request songs with `!sr <link or title>`. Set the channel,
  the **max length** of a requested song, and how many **!skip votes** skip a song (0 turns
  voting off; mods and the streamer skip right away). Other commands: `!song`, `!queue`.
- **Request for channel points**: link a channel-points reward; redeeming it with a song in the
  text requests that song.
- **Sign in** lets Wavy reply in chat ("added", `!song`).
- **Write the current track to a file**: for OBS → Text → "Read from file".

## YouTube

**PC.**

- **YouTube (yt-dlp)**: Wavy downloads yt-dlp on first use. **Update yt-dlp** if YouTube stops
  playing. **Open the logs folder** has `wavy.log`, useful when reporting a problem.
- **YouTube 18+ → Cookies from**: Firefox or a `cookies.txt` file, for age-restricted videos.
  Used only for those.
- **YouTube Music account**: sign in to get "My wave" and to import your likes and playlists.

## Cache and offline

- **PC, Cache**: downloaded songs are kept for replays. **Limit** (no limit, 1, 2, 5, 10 or
  20 GB) and **Clear**.
- **Phone, Offline**: download YouTube songs to the phone (the "Download" button in a playlist);
  **Delete downloads** frees the space.

## Scrobbling

**PC.** **Last.fm** (your own API key and secret) and **ListenBrainz** (your token). A song
counts once half of it has played, or 4 minutes. Anime and podcast episodes aren't sent.

## Anime

**PC.**

- **Skip openings automatically** (timings from AniSkip).
- **Offer the next episode** at the ending.
- **Shikimori** and **AniList**: mark watched episodes in your list.

## Video

**PC.** H.264 plays with the built-in decoder. For HEVC, 10-bit, VP9, AV1 and some audio formats
Wavy downloads a small ffmpeg once; **Download the decoder now** gets it in advance.

## Sync with the phone

**PC, phone.** Move playlists and YouTube / Spotify tracks between the PC and the phone with the
`wavy-export.json` file, or **over Wi-Fi** (same network; the phone needs the PC's address and
PIN). The phone can also act as a **PC remote**.

## Listen together

**PC, phone.** Listen with friends in sync, wherever they are. PC: **Listen together** at the
bottom of the sidebar (or `Ctrl+K`). Phone: Settings → Listen together. How it works, privacy and
running your own relay: [Listen together](listen-together.md).

| Setting | Default | What it does |
| --- | --- | --- |
| **Your name** | The computer's user name (PC), the phone's model (phone) | The name others in the session see. |
| **Own relay** | Empty (the public shiftr.io broker) | Your own MQTT-over-WebSocket broker, `wss://user:password@host:port/path`. It goes into your invites. See [Own relay](listen-together.md#own-relay). |
| **Guests can add songs to the queue** | On | Whether guests in your session may suggest songs for your queue. |

## Spotify

**PC, phone.** Spotify links work without setup (up to 100 songs from a playlist). For bigger
playlists add a Client ID and Client Secret from developer.spotify.com.

## Own music server

**PC, phone.** Navidrome, Jellyfin (Subsonic plugin), Airsonic, Gonic and other Subsonic-API servers:
address, user, password. Only a key derived from the password is stored, so the server has to accept
that kind of sign-in (Subsonic API 1.13 and newer; Supysonic, for one, doesn't). **Import from the
server…** lists its playlists and newest albums: one tap adds it as a playlist, and importing it again
(or **Sync** in the playlist on the phone) refreshes it. Songs stream in their original quality and
are kept in the cache for replays. Server songs don't travel between the PC and the phone with
playlists: connect the server on each.

## Music folders

**PC.** Wavy watches these folders while it runs: a new file joins the library a few seconds after
it appears (and every 5 minutes Wavy checks again, for drives that don't report changes). Songs you
delete aren't added back. If you move or rename a file inside a watched folder, the song keeps its
place in playlists, its like and its plays; tags you change in another program show up too.

To name your files from their tags, select songs, right-click → **Rename files…** and pick a
pattern such as `{artist} - {title}` (also `{album}`, `{year}`, `{genre}`). The dialog shows every
new name before anything changes; a name that's already taken is skipped.

## Folders

**PC.** **Folders** in the sidebar shows your own files the way they sit on disk. It starts at the
deepest folder that holds all your music; a chain of folders with nothing but one subfolder is
shown as one step ("Music/Rock/Old"). Breadcrumbs on top lead back up. Each subfolder shows how
many songs it holds, with everything inside it; the songs right in the folder are the usual
track list. **Play all** and **Shuffle** take the folder with its subfolders, in file order;
**Tags from MusicBrainz** checks all of them; right-click a subfolder to play it or save it as a
playlist. Hide the section in [Look](#look) if you don't need it.

## Editing tracks

**PC.** "Edit…" in a song's menu changes its title, artist, album and cover. Select several
songs (Ctrl/Shift-click) and choose **Edit N tracks…** to change them together: a field that
differs between them shows "(various)" and stays as it is unless you type something; **One
cover for all…** puts the same picture on every one of them. Edits change Wavy's library, not
the files.

## Tags and covers

**PC.** For your own files Wavy can look up the right tags on [MusicBrainz](https://musicbrainz.org):
**Tags from MusicBrainz…** in a song's menu (or for several selected songs, or a whole folder in
[Folders](#folders)). Wavy searches by title, artist and length (file names like "01 - Artist -
Title" are understood), then shows what would change, old → new: title, artist, album, year,
track number and a cover from the Cover Art Archive. Untick what's wrong and press **Apply**.
MusicBrainz answers one request a second, so a long list takes a while; the results show up as
they arrive and you can apply them before it finishes.

**Covers** at the top of the Library (also in Settings and `Ctrl+K`) finds missing covers: one
search per album for your files without a cover.

| Setting | Default | What it does |
| --- | --- | --- |
| **Also write fixed tags and covers into the files themselves** | Off | Off: only Wavy's library changes and your files stay untouched. On: accepted tags and covers are also written into the music files (MP3, FLAC, M4A, OGG…), so other players see them. Year and track number are only kept in the files. |

Only the song's tags are sent to MusicBrainz, never anything about you.

## Podcasts

**PC.** **Podcasts** in the sidebar. Find a show by name (through the Apple Podcasts directory)
or paste its RSS feed link, then **Subscribe**. A show's page lists its episodes, newest first,
with the date and length. Episodes play straight from the feed; Wavy remembers where you stopped
and continues from there, marks an episode played once it's nearly over, and shows how much is
left of one you started. The tick on the right marks an episode played or not; the arrow next to
it downloads it for listening without the internet (into the `podcasts` folder in the data
folder). **Hide played** keeps the list short. The number next to "Podcasts" in the sidebar counts
new episodes since you last opened the show.

Episodes don't count toward plays, Recap, smart playlists or "For you", and aren't sent to
Last.fm or ListenBrainz.

| Setting | Default | What it does |
| --- | --- | --- |
| **Check for new episodes** | Every 6 h | By hand, every hour, every 6 hours or once a day. **Check for new** on the Podcasts page checks right away. |

## Audiobooks

**PC.** Audiobooks have their own page in the sidebar, which appears once you have one. `.m4b` files and
files tagged with an audiobook genre ("Audiobook", "Spoken Word", "Аудиокнига"…) go there by themselves
when added; any other file of yours moves there from its right-click menu, **Move to Audiobooks** (and
back with **Move back to music**). The files of one album make one book.

- A book **continues where it stopped**, even after another song or a restart. The page shows how much
  is left; right-click a book to **start over** or **mark it as finished**.
- **Chapters** come from the file (M4B/MP4, MP3 and Ogg/Opus chapter marks). While a book plays, the
  chapter's name is under its title, the bookmark button in the player lists the chapters, and
  **Previous/Next** jump between chapters (Previous goes to the start of the chapter first).
- Books stay out of your music: the library list, shuffle, albums, smart playlists, "For you", Recap
  and scrobbling.

## Addons

**PC.** Small programs that extend Wavy. Turn each on or off, see its log, restart it. Writing
your own: [Addons API](addons.md).

## Backups

**PC.** Once a day Wavy saves playlists, likes, history and settings (the last 14 copies).
Choose a folder (another drive survives a Windows reinstall), **Back up now**, or **Restore**.

## Updates

**PC, phone.** **Update automatically** (PC) / **Check for updates on launch** (phone).

## Where settings live

- **PC:** `library.json` in the data folder (`%APPDATA%\wavy` on Windows,
  `~/.local/share/wavy` on Linux, `~/Library/Application Support/wavy` on macOS), under
  `settings`. The new groups are `settings.look`, `settings.behavior`, `settings.shuffleOpts` and
  `settings.hifi`. A missing field takes its default, so older
  files keep working, and deleting a field resets it.
- **Phone:** inside the app's own storage.
- Backups (PC) include settings, so **Restore** brings them back too.

Field names, for editing the file by hand (Wavy must be closed):

| Group | Field | Values |
| --- | --- | --- |
| `look` | `uiScale` | 0.8–1.6 |
| | `compactRows`, `showCovers`, `showNumbers`, `showAlbum`, `showDuration`, `remainingTime` | true / false |
| | `hiddenNav` | list of `albums`, `artists`, `folders`, `liked`, `recap`, `search`, `foryou`, `anime`, `podcasts`, `smart` |
| | `startView` | `library`, `liked`, `albums`, `artists`, `folders`, `foryou`, `anime`, `podcasts`, `search`, `recap` (phone: `library`, `playlists`, `anime`, `search`) |
| | `sidebarWidth` | 190–320 |
| | `lyricsSize` | 12–28 |
| `behavior` | `seekStep` | 1–60 (seconds) |
| | `volumeStep` | 1–25 (percent) |
| | `prevRestartSec` | 0–15 (seconds; 0 = always previous) |
| | `singleClickPlay` | true / false |
| | `resumeOnStart` | `paused`, `play`, `off` |
| | `countPlayAfter` | 5–240 (seconds) |
| `shuffleOpts` | see [Shuffle → Where it's stored](shuffle.md#where-its-stored) | |
| `podcasts` | `checkHours` | 0 (by hand), 1, 6, 24 |
| `tagFix` | `writeFiles` | true / false |
| `hifi` | `headphones`, `headphonesSource` | the chosen headphone model and whose measurement it is (`""` — no correction) |
| | `preamp` | −20–0 (dB; applied while the equalizer is on) |
| | `replayGain` | `track`, `album`, `auto` |
| | `exclusive` | true / false (Windows) |
| `together` | `name`, `relay` | text (empty = default) |
| | `allowAdd` | true / false |
