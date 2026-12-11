# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Wavy is a music and anime player. There is a desktop app (Rust, egui; Windows primary, Linux works, macOS on Apple Silicon builds in CI but is barely tested) and an Android app (Kotlin, Jetpack Compose, Media3). Code comments and commit messages are in English (so the project is easy to fork). The default UI language is English (new installs; existing ones keep their saved `lang`); every user-visible string exists in English and Russian in the code, and in Ukrainian, Spanish, German and Japanese in catalogs (see "Translations").

## Commands

Desktop (Cargo workspace: `core` + `native`):

```bash
cargo build --release -p wavy-native          # binary: target/release/wavy-native(.exe)
cargo test --release -p wavy-core             # core unit tests
cargo test --release -p wavy-native           # native unit tests (also builds native/examples, which include src/player.rs, fx.rs, viz.rs, video.rs via #[path]: a new module those files use must be added there too)
cargo test --release -p wavy-core sync        # tests whose name contains "sync"
cargo test --release -p wavy-core --test parity  # Rust side of testdata/parity (shared with Android)
cargo check --release --target x86_64-pc-windows-gnu -p wavy-native   # compile-check Windows-only code (tray, hotkeys) from Linux
cargo run --release -p wavy-core --example stream_check -- <url>       # manual checks: core/examples/*, native/examples/*
python3 scripts/mem-check.py                  # Linux: run the built app through idle/scroll/music/video and report its private memory (fails over 100 MB while playing music)
```

Linux build needs `libasound2-dev`, `libxkbcommon-x11-0`. The Windows compile check needs `rustup target add x86_64-pc-windows-gnu` and `g++-mingw-w64-x86-64` (openh264-sys2 builds C++). `mem-check.py` needs `xvfb`, `xdotool` and `ffmpeg` with libx264; `pulseaudio` is optional. The release profile is size-optimized (`opt-level = "s"`, LTO, strip, `panic = "abort"`), so release builds take a few minutes. `.cargo/config.toml` statically links the MSVC C runtime.

Android (from `android/`):

```bash
./gradlew testDebugUnitTest --tests '*LogicTest*'      # logic tests (CI runs exactly this)
./gradlew testDebugUnitTest --tests '*ScreenshotTest*' # Robolectric + Roborazzi screenshots → app/build/outputs/roborazzi/*.png
./gradlew compileDebugKotlin
./gradlew assembleRelease -PwavyBuild=N
```

Android test classes are picked by name: `*LogicTest` is plain JUnit and is what CI runs; `*ScreenshotTest` and `*Check` (e.g. `MediaServerCheck`) use Robolectric and run only when asked; `*LiveTest` needs the network and is skipped unless `-Plive=true` (`./gradlew testDebugUnitTest -Plive=true --tests '*LiveTest*'`; the music-server check also needs `WAVY_SUBSONIC="<url> <user> <password>"`). A new test CI should run must end in `LogicTest`. Building needs an SDK: `ANDROID_HOME` or a gitignored `android/local.properties` with `sdk.dir`.

## Release and auto-update

Every push to `main` runs `.github/workflows/release.yml`. It runs `wavy-core` tests, then builds `Wavy.exe` on Windows and `ffmpeg.exe` (from `scripts/build-ffmpeg.sh`). On Linux it runs `LogicTest` and builds a signed `Wavy.apk`, and the `memory` job runs `scripts/mem-check.py` and the `wavy-native` tests; if that fails (a test, or over 100 MB while playing music), nothing is released. A `macos` job builds `Wavy-macos.zip` and `Wavy-macos-arm64` best-effort (`continue-on-error`: it never blocks a release). It then publishes GitHub release `build-<run_number>`. The build number is baked in: `WAVY_BUILD` env for Rust (`native/src/update.rs`) and `-PwavyBuild` for Android (`versionCode`). Both apps compare it with the latest release and update themselves, so a local build (no `WAVY_BUILD`) never auto-updates. Pushing to `main` therefore ships to users. Since the Windows job runs the `wavy-core` tests, tests must not assume `/` as the path separator (compare `PathBuf`s, or turn `\` into `/` before comparing strings).

**Commit messages are user-facing:** after an auto-update the desktop app shows the titles and descriptions of the new commits as "What's new" (`native/src/update.rs`, service lines like `Co-Authored-By:` are dropped). Write them for users: a short title, then what changed for them.

**Git workflow:** commit and push straight to `main`. Don't create feature branches or pull requests, even if the session setup assigns a development branch; the owner wants every change on `main`. Since each push ships a release, run the relevant tests before pushing.

## Desktop architecture

- **`core`** is a GUI-free library holding all logic:
  - `store.rs`: the library (`library.json` in `data_dir()`, `%APPDATA%\wavy` or `~/.local/share/wavy`), settings, smart playlists, backups.
  - `youtube.rs`: yt-dlp + rustypipe.
  - `ytaccount.rs`: YouTube Music account via cookies, "My wave".
  - `recs.rs`: the "For you" tab's data (seed tracks from the listening history, similar songs, new releases, charts, mood playlists). New releases and charts are parsed from raw YouTube Music pages (`two_row_cards`): rustypipe's `music_new_albums`/`music_genres`/`music_charts` broke when YouTube dropped those pages. Manual check: `core/examples/recs_check.rs`. UI: `native/src/foryou.rs`.
  - `artist.rs`: artist pages (top songs, albums, "Fans also like", artist radio), followed artists' new uploads. Without an account YouTube Music's artist page often lacks albums and similar artists, so those fall back to the artist's own "full album" playlists and to the artists heard in the radio of their top song; new uploads come from a date-sorted YouTube search kept to the artist's own channels. Manual checks: `core/examples/artist_check.rs`, `new_check.rs`. UI: `native/src/artist.rs`. Daily mixes (`daily_mix_seeds`, `daily_mix`) are in `recs.rs`.
  - `spotify.rs`: Spotify list → YouTube matching.
  - `stream.rs`: progressive chunked download into the cache.
  - `ffmpeg.rs`: the minimal ffmpeg (`scripts/build-ffmpeg.sh`) downloaded on first need (Windows; Linux/macOS use the system one). `EXTRA_AUDIO` maps extensions only ffmpeg plays to the decoder they need; `outdated_for` + `mark_outdated` re-download an older build that lacks it (once per run). Adding a format: its demuxer/decoder in the script, the extension in `EXTRA_AUDIO`, `local::AUDIO_EXT` and `AUDIO_FILTER` in `main.rs`.
  - `anime.rs` / `media.rs`: episode filename parsing, MKV tracks and subtitles.
  - `shazam.rs`: audio fingerprint.
  - Integrations: Twitch, Discord, Last.fm, ListenBrainz, Shikimori, AniList, AniSkip, LRCLIB, AnimeThemes.
  - Embedded HTTP servers: `overlay.rs` (OBS overlay, port 3737, SSE; also the addon API under `/api/v1`, token required) and `wifisync.rs` (phone sync and remote, port 3738, PIN).
  - `romaji.rs`: romaji for Japanese lyrics; kanji readings from `core/assets/romaji-dict.tsv.gz` (common JMdict words, CC BY-SA 4.0 — keep the credit in README). Rebuild it with `python3 scripts/build-romaji-dict.py`; fix wrong lyric readings through its `OVERRIDES`/`STEM_OVERRIDES`, then rebuild.
  - `radio.rs`: internet radio (Icecast/SHOUTcast, `.pls`/`.m3u`): a thread buffers the stream and strips ICY titles. `subsonic.rs`: own music server (Navidrome, Jellyfin…) through the Subsonic API; only a salted token is stored, never the password.
  - Track kinds: `local`, `youtube`, `stream` (other yt-dlp sites), `radio` (url = station link, duration 0), `subsonic` (url = `subsonic:<song id>.<suffix>`; not exported to the phone, which has no server credentials), `podcast` (url = the RSS enclosure, path = a downloaded copy; never in `lib.tracks`, see `podcast.rs`). A CUE sheet's song (`cue.rs`) is a `local` track whose id is the album file's id plus `#NN` (`Track::is_cue`), with `offset` = its start in the file and `duration` = its length; the player plays that slice (`Span` in `player.rs`, set through `Audio::span` in `prepare_output`). Anything that treats a local track's `path` as the song itself (tag writing, `.lrc` lyrics, export, exclusive output) must check `is_cue()`.
  - `analysis.rs`: tempo (onset autocorrelation, low and high bands weighted alike, a comb over 1–4 beats) and key (chroma vs Krumhansl profiles, Camelot codes), `dj_order` for Auto-DJ; results in `Library::analysis`, also used by the `bpm`/`key` smart-playlist rules. Manual check: `core/examples/analysis_check.rs <files>` (system ffmpeg). UI and the background analysis of played songs: `native/src/dj.rs` (decoding in `player::decode_mono`).
  - `books.rs`: audiobooks. A book is a local track with `Track::book` (set on import for `.m4b`/audiobook genres, or by hand); `Track::is_music()` (no anime, no book) is what music views, Recap and scrobbling filter on. Chapters are parsed by hand (MP4 `chpl` and QuickTime chapter tracks, ID3v2 `CHAP`, Vorbis `CHAPTERxxx`); positions in `Library::bookmarks`. Manual check: `core/examples/books_check.rs`. UI and playback hooks (resume, Previous/Next by chapter): `native/src/books.rs`.
  - `dlna.rs`: casting to DLNA/UPnP players: SSDP discovery, the device description, AVTransport/RenderingControl SOAP and `FileServer` (tiny_http with Range, random token per file). LAN requests go through their own ureq agent without a proxy. UI: `native/src/cast.rs`: the PC keeps playing the song muted (`fx::Settings::mute`) and the renderer follows it (play/pause, seeks, volume); the PC is pulled to the renderer's position every few seconds, so lyrics, chapters, scrobbling and queue advance work unchanged. Manual check: `core/examples/dlna_check.rs` (lists players on the LAN).
  - `podcast.rs`: podcast subscriptions in `Library.podcasts` (RSS parsed by hand, iTunes Search API for finding shows), episodes with position/played/download. Episodes are built into `Track`s on the fly (`Store::episode_track`, ids `pod_…`), so they stay out of plays, history, Recap, smart playlists, "For you" and scrobbling (`main.rs` skips `kind == "podcast"` there). UI: `native/src/podcasts.rs`. Manual check: `core/examples/podcast_check.rs` (also checks MusicBrainz).
  - `loudness.rs`: EBU R128 meter (ReplayGain 2.0 gains) for songs without tags; results in `Library::gains`, applied through `Audio::measured` when a file has no tags. The scan (`measure_library`) is in `native/src/hifi.rs`, decoding in `player::measure`.
  - `musicbrainz.rs`: tag lookup (recording search by title/artist/length), Cover Art Archive covers, writing tags into files with lofty. One request per second (global limiter) and a `Wavy/<build> (…)` User-Agent, as MusicBrainz requires. UI (review dialog, "Find missing covers", editing many tracks): `native/src/tagfix.rs`.
  - `rules.rs`: smart playlists the user builds from rules (`Library.smart_lists`, `Store::smart("custom:<id>")`) and the Genres page's lists (`genre:<name>`, `decade:<1990>`); desktop only. `Track.genre`/`year` come from tags; `Library.tags_version` below `TAGS_VERSION` makes the app re-read them once for older imports (`Store::tags_to_refresh`). UI: `native/src/smart.rs`.
  - `organize.rs`: renaming files from tags (`rename_plan`/`rename`) and matching songs whose file moved or was renamed (`find_moved`); the live folder watcher (`notify`) and the scan are in `native/src/watch.rs`.
  - `folders.rs`: the folder view's tree (collapsed single-child chains); UI `native/src/folders.rs`.
  - `together.rs`: "Listen together" (Spotify Jam–style sessions): invite codes, AES-256-GCM envelopes, the message protocol and the host/guest `Session` (drift correction in `decide`). `mqtt.rs`: a minimal MQTT 3.1.1-over-WebSocket client, the default relay transport (public broker, or the user's own in `together.relay`). Protocol and self-hosting: `docs/listen-together.md`; bump `PROTOCOL` only for incompatible changes. UI: `native/src/listen.rs` (`listen_guard` in `apply` turns a guest's playback acts into suggestions). Manual live check: `core/examples/together_check.rs`.
  - `addons.rs`: addons are separate processes started from `data_dir/addons/<id>/addon.json`; they get `WAVY_API`/`WAVY_TOKEN` and die with Wavy (job object / `PR_SET_PDEATHSIG`). The API is documented in `docs/addons.md`; keep it backward compatible (addons are written by other people), and add new commands to `API_COMMANDS` and to `api_tick` in `main.rs`.
- **`native`** is the executable:
  - `main.rs` is very large and holds the whole egui app.
  - A large page can live in its own module that does `use super::*` and adds an `impl App` block. Child modules see `main.rs`'s private items. Example: `foryou.rs`.
  - Also: `theme.rs` (color themes, `th()`), `player.rs`/`fx.rs` (rodio audio and effects; speed is a sample-rate change, or with `keep_pitch` (`Settings.keep_pitch`, always for books and podcasts) a WSOLA time-stretch, manual check `native/examples/stretch_check.rs`; `fx` also feeds `viz.rs`, the spectrum visualizer), `video.rs` (OpenH264, falls back to the downloaded ffmpeg), `tray.rs`, `hotkeys.rs`, `instance.rs`, `update.rs`, `export.rs`, `recap.rs`, `hifi.rs` (Sound panel: parametric equalizer (`Settings.hifi.peq`, filters in `fx.rs`), AutoEq headphone correction (parametric profiles, 10-band fallback), ReplayGain mode and loudness scan, exclusive output), `wasapi.rs` (Windows-only WASAPI exclusive output for local files; it bypasses `fx`), `lyredit.rs` (the lyrics editor: words, then line-by-line sync with Enter; `lyrics::save` writes a `.lrc` next to a local file, otherwise `data_dir/lyrics/<sha16(id)>.lrc`, which `fetch` reads before LRCLIB), `karaoke.rs` (karaoke versions: downloads ONNX Runtime from PyPI/GitHub and the MDX-Net model on first use, then runs `wavy-native --separate …` as a child process so the ~0.5 GB the separation needs leaves with it; the microphone button cycles song/music/voice, and `load_current` plays `data_dir/karaoke/<id>.music.mp3` instead of the song; `core/src/stems.rs` holds the STFT, chunking and model patching (the ONNX time axis is rewritten from 256 to 128 frames to halve memory)), `gapless.rs` (with crossfade off, the next song's complete file is appended to the same rodio `Player` ~8 s before the end, `Audio::queue_next`; `take_advanced` reports the switch and `gapless_advance` does `load_current`'s bookkeeping without touching audio).
  - Pages in their own modules: `welcome.rs` (the empty library's first-run screen), `books.rs` (audiobooks), `artist.rs`, `foryou.rs`, `smart.rs` (rule editor, Genres page), `folders.rs`, `podcasts.rs`, `tagfix.rs`, `listen.rs`, `docs.rs`, `prefs.rs` (settings).
- **UI/event pattern in `main.rs`** (immediate-mode egui):
  - UI code pushes `Act` values into `acts`.
  - `App::apply(Act, ctx)` executes them.
  - Slow work runs on `std::thread` and reports back through the `Bg` enum over an mpsc channel. Messages are drained at the start of each frame in `tick`.
  - Dialogs are the `Modal` enum, rendered in `modal_ui`. egui keeps one popup open at a time: a ComboBox inside a popup closes it, so use inline lists there.
  - An idle window doesn't redraw, so `tick` doesn't run: anything time-based (timers, periodic scans, waiting for API commands) must call `ctx.request_repaint_after(…)` or be woken by its thread.
  - To add a feature, usually add an `Act` variant, its `apply` arm, a `Bg` variant if async, and the UI.
- **Settings** change via `Act::Settings(json!({...}))`. `Store::patch_settings` deep-merges camelCase JSON into `Settings` (serde `rename_all = "camelCase"`). Two consequences:
  - Merging never removes a key, so "reset" or "logout" must write explicit empty or default values.
  - New `Settings` fields need a default in `impl Default` (`#[serde(default)]`), so old `library.json` files still load.
- **Playback** (`load_current` → `fetch_audio` in `main.rs`): radio connects separately (`Bg::RadioReady`), server (`subsonic`) tracks stream straight into the cache. YouTube is a cascade: complete cache file → rustypipe direct URL → yt-dlp streaming into the cache → full download. Playback starts once ~200 KB are available. If a video is gone or 18+, `spotify::find_replacements` substitutes another video under the same track id, so playlists and likes survive. Browser cookies are optional.
- **rustypipe** runs on a single-worker shared tokio runtime (`youtube::rt()`). The YouTube Music account uses a separate rustypipe client with cookies (`YouTube.acc`), so the account never touches playback requests.
- **Vendored rustypipe:** `Cargo.toml` `[patch.crates-io]` points rustypipe at `vendor/rustypipe` (0.11.4 with one fix: `new_visitor_data` returns an error instead of `unwrap()`, which aborted the whole app under `panic = "abort"` when the network failed). See `vendor/README.md`; drop the patch once upstream fixes it, and re-apply the fix if you bump the version.
- **Other top-level folders:**
  - `overlay/`: the OBS overlay's HTML/CSS/JS, compiled into `core/src/overlay.rs` with `include_str!`.
  - `addons/`: example addons (Python). `esp32-display` also holds an Arduino sketch built with `arduino-cli`, which `.claude/settings.json` allows.
- **Running the app headless** (to see a change or take screenshots): follow `scripts/mem-check.py`.
  - Point `HOME`/`XDG_*` at a temp dir with your own `library.json`.
  - Start it under Xvfb.
  - Drive it with `xdotool` or the addon API (token in `<data_dir>/addons/api-token`).
- **In cloud containers**, YouTube refuses playback from datacenter IPs ("Sign in to confirm you're not a bot"), so YouTube tracks stay on "loading…". rustypipe metadata calls (search, radio, playlists) usually still work, but a container's IP can also get blocked outright (HTTP 403 on everything); then online features can't be checked there.
- **Single instance:** the app binds `127.0.0.1:37391`. A second launch asks the first to show its window. A launch with `--restarted` (after an update) tells the old process to quit. The `instance::tests::second_start_asks_first` test fails while any other Wavy (a headless test run, another worktree) holds that port.

## Translations

- **Rust:**
  - `l!("ру", "en")` returns `&'static str`.
  - `lf!("ру {x}", "en {x}", args…)` works like `format!`.
  - Both macros are exported from `core/src/i18n.rs` and available everywhere in `native` through `#[macro_use] extern crate wavy_core`.
  - Strings inside `const` tables (EQ presets, hotkey labels, smart playlists) stay Russian and go through `wavy_core::i18n::tr()` at display time; add new ones to its match.
  - The language is a global set from `settings.lang` (`i18n::set`: "ru" Russian, a catalog code that language, anything else English; `i18n::en()` means "not Russian", for content that exists only in Russian and English: help pages, anime titles, the overlay). Until `set` runs it is Russian, so unit tests can assert Russian text; avoid switching it in tests, which run in parallel.
- **Kotlin:** `L("ру", "en")` in `data/Lang.kt` (a Compose state, so the UI recomposes on change; English until settings load).
- **Other languages** (`uk`, `es`, `de`, `ja`; list in `i18n::LANGS` and `Lang.list`): catalogs `core/assets/i18n/<code>.json` map the English text to its translation; both apps read them (Rust `include_str!`, Android bundles the folder as assets). `lf!`/Kotlin templates are matched by their English template (`{x}` placeholders; a Kotlin `"$x"`/`"${e}"` is keyed as `{x}`/`{e}`) and the values are moved into the translation, so placeholders must stay identical (anonymous `{}` stay in English order). A text a catalog lacks shows in English. **Every new or changed English text needs its four translations**: `python3 scripts/i18n.py missing <code>` lists what a catalog lacks, `check` reports missing/unused entries, and the `catalogs_complete` test in `core/src/i18n.rs` (run by CI) fails on any of them. Values stored in the library (e.g. "Unknown artist" in `local.rs`) stay Russian/English, never a catalog language.

## In-app help

`docs/customization.md`, `docs/shuffle.md` and `docs/listen-together.md` (each with a Russian twin `*.ru.md`) and `docs/addons.md` (English only) are shown inside both apps in the interface language: desktop `native/src/docs.rs` (Help in the sidebar, F1) through `core/src/markdown.rs`; Android `ui/DocsScreen.kt` through `data/Markdown.kt` (the `docs/` folder is bundled as assets). Keep each English guide and its Russian twin in sync, and keep links between guides as relative file links with GitHub-style `#anchors`: tests in both apps check that every link resolves. The two Markdown readers mirror each other (`MarkdownLogicTest`); they handle only what the guides use, so check a guide in the app after adding new Markdown syntax.
- Log messages (`wavy_core::log`) stay Russian only.

## Android app

A separate Kotlin implementation with no shared code. Several algorithms are deliberately duplicated from `core`; change both sides together:

| Kotlin | Rust (`core/src/`) | What |
| --- | --- | --- |
| `yt/Spotify.kt` | `spotify.rs` | matching score, `cleanTitle` |
| `data/Lyrics.kt` | `lyrics.rs` | lyrics fetch and parsing (desktop also reads a local `.lrc`/tag lyrics first; Android can't reach files next to a content:// song) |
| `data/Anime.kt` | `anime.rs` | episode name parsing (tests mirror each other) |
| `data/Store.kt` `smart()` | `store.rs` | smart playlists |
| `data/Store.kt` `albums()` | `store.rs` `albums()` | albums from the library's tracks |
| `data/Sync.kt` | `sync.rs` | `wavy-export.json` format |
| `player/Shuffle.kt` | `shuffle.rs` | shuffle (`ShuffleOpts` settings, docs/shuffle.md); tests mirror each other |
| `data/Together.kt` | `together.rs` | listen together: invite, encryption, messages, session and drift decisions (test vectors in `testdata/parity/together.json`) |
| `net/Mqtt.kt` | `mqtt.rs` | MQTT-over-WebSocket relay client |
| `data/Subsonic.kt` | `subsonic.rs` | own music server: token, request URLs, songs → tracks (`testdata/parity/subsonic.json`); the phone plays them as `wavy://sub/<song id>?k=<track id>` (cached, resolved in `Media.resolve` with the server from settings) |
| `data/Peq.kt`, `player/EqProcessor.kt` | `autoeq.rs`, `native/src/fx.rs` | equalizer: filters (RBJ biquads), EqualizerAPO text, AutoEq index (`testdata/parity/autoeq.json`) |

- **Shared test cases.** `testdata/parity/*.json` holds input → expected output for these algorithms. Both `core/tests/parity.rs` and `ParityLogicTest.kt` read them, so a change on one side that the other lacks fails a test. When you change one of these algorithms, update the JSON and both implementations.
- **Formats.** `Track` JSON fields match between platforms (camelCase; `type` is one of the track kinds above). Android plays `radio` through a `wavyradio://` address resolved in `player/Media.kt` (never cached); `subsonic` tracks aren't exchanged in either direction (each device connects the server itself).
- **Exchange format.** `wavy-export.json` is the PC↔phone format, used both as a file and over Wi-Fi. Keep it backward compatible: unknown fields are ignored on both sides, and new fields need defaults.
- **Layout:**
  - `ui/AppState.kt` holds background operations and cross-screen state.
  - `player/PlayerConn.kt` wraps the Media3 controller.
  - `player/PlaybackService.kt` is a `MediaLibraryService`: its browse tree (`AutoTree.kt`, free of Android types so it's unit-tested; `AutoLibrary.kt` maps it to Media3) serves Android Auto. Auto loads artwork only from `content://`, hence `ArtProvider.kt`.
  - Casting (`Cast.kt`): `CastBridge` swaps ExoPlayer for Media3's `CastPlayer`; `CastServer.kt` serves audio to the cast device over the LAN through the player's own data sources (`Media.dataSources()`), with a random token in every URL.
  - The home-screen widget is a plain `AppWidgetProvider` + `RemoteViews` (`widget/PlayerWidget.kt`); its system-shown labels live in `res/values*/strings.xml`, everything at runtime uses `L()`.
  - Logic tests run without Robolectric; if Gradle can't resolve the test classpath offline, they can be run with plain JUnit from `android/app` (`MarkdownLogicTest` reads `../../docs`).
  - YouTube goes through NewPipeExtractor in `yt/`.
  - `player/MediaCache.kt` is the shared audio cache (only `wavy://` URIs go through it, keyed by that address rather than the expiring stream link); `data/Offline.kt` downloads YouTube tracks into `files/offline/` for offline play; `update/Updater.kt` is the self-update against GitHub releases.

## Product constraints

- Keep memory modest, but it no longer has to be minimal: the app should stay comfortable on a weak PC. It used ~45 MB of its own memory while playing; up to roughly 100 MB is fine when a feature needs it. Measure with `scripts/mem-check.py` (private memory, like Task Manager; on a machine without a GPU the in-process software renderer adds ~8 MB). Baseline, 500 tracks with covers: ~58 MB playing music, ~118 MB playing 720p video, ~76 MB back on music afterwards (allocator retention, not a leak: it stays flat over `--cycles`). Still no browser engine, and heavy pieces (yt-dlp, deno, ffmpeg) download on first use.
- Color themes are allowed. The default theme ("dark") is the original black-and-white look. Themes live in `native/src/theme.rs` and `android/.../ui/Theme.kt`; keep their ids and colors in sync. UI code must take colors from the palette (`th().accent`, `th().text`, … on desktop; `Accent`, `TextC`, … on Android) instead of hard-coding them, so every theme, including the light one, stays readable. Text or icons on an accent fill use `th().on_accent` / `OnAccent` (users can pick any accent color). Video, the in-game overlay and the recap image keep their own fixed colors.
- License is GPL-3.0, required by rustypipe and NewPipeExtractor.
- `CONTEXT.md` is a gitignored local notes file (history, what's verified, what's pending). Read it if it exists, but never commit it.
