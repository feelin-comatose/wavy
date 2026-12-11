package app.wavy.android.ui

import app.wavy.android.data.L
import app.wavy.android.data.Lang
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material.icons.rounded.SettingsRemote
import androidx.compose.material.icons.rounded.Groups
import androidx.compose.material.icons.rounded.Sync
import androidx.compose.material.icons.rounded.Upload
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.clickable
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.wavy.android.data.Store
import app.wavy.android.data.ShuffleOpts
import app.wavy.android.data.Look
import app.wavy.android.data.Behavior
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.ui.platform.LocalContext
import android.os.Handler
import android.os.Looper
import java.io.File
import app.wavy.android.update.Updater

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SettingsScreen(
    onFloating: (Boolean) -> Unit,
    onExport: () -> Unit,
    onImportFile: () -> Unit,
    onInstallUpdate: () -> Unit,
) {
    val lib by Store.lib.collectAsState()
    val s = lib.settings
    val upd by AppState.update.collectAsState()
    if (AppState.docs.value != null) { DocsScreen(); return }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        Header(L("Настройки", "Settings"))

        Section("Язык · Language") {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Lang.list.forEach { (code, name) ->
                    Pill(name, primary = s.lang == code || (s.lang.isEmpty() && code == "en")) { Store.settings { it.copy(lang = code) } }
                }
            }
        }

        Section(L("Тема", "Theme")) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Themes.list.forEach { (id, names, _) ->
                    Pill(L(names.first, names.second), primary = s.theme == id) { Store.settings { it.copy(theme = id) } }
                }
            }
            Spacer(Modifier.height(12.dp))
            Text(L("Цвет акцента", "Accent color"), color = Muted, fontSize = 13.sp)
            Spacer(Modifier.height(6.dp))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                // the theme's own accent, then the swatches
                val own = Themes.list.firstOrNull { it.first == s.theme }?.third?.accent ?: Accent
                Swatch(own, s.accent.isEmpty(), L("Как в теме", "Theme default")) { Store.settings { it.copy(accent = "") } }
                Themes.accents.forEach { hex -> Swatch(Themes.parseHex(hex)!!, s.accent.equals(hex, true), hex) { Store.settings { it.copy(accent = hex) } } }
            }
            Spacer(Modifier.height(8.dp))
            var hex by remember(s.accent) { mutableStateOf(s.accent) }
            OutlinedTextField(hex, { v -> hex = v.take(7); if (Themes.parseHex(hex) != null) Store.settings { it.copy(accent = "#" + hex.trim().removePrefix("#").lowercase()) } },
                label = { Text(L("Свой цвет: #rrggbb", "Custom color: #rrggbb")) }, singleLine = true, modifier = Modifier.fillMaxWidth())
            Spacer(Modifier.height(12.dp))
            Text(L("Фон", "Background"), color = Muted, fontSize = 13.sp)
            Spacer(Modifier.height(6.dp))
            val ctx = LocalContext.current
            val pickBg = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
                if (uri == null) return@rememberLauncherForActivityResult
                val old = s.background
                Thread {
                    // keep our own copy: the picked picture may be gone later, and the permission to read it expires
                    val f = File(ctx.filesDir, "background_${System.currentTimeMillis()}.img")
                    val ok = runCatching { ctx.contentResolver.openInputStream(uri)!!.use { i -> f.outputStream().use { i.copyTo(it) } } }.isSuccess
                    Handler(Looper.getMainLooper()).post {
                        if (ok) { if (old.isNotEmpty()) File(old).delete(); Store.settings { it.copy(background = f.path) } }
                        else { f.delete(); AppState.say(L("Не вышло поставить фон", "Couldn't set the background")) }
                    }
                }.start()
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Pill(if (s.background.isEmpty()) L("Выбрать картинку", "Choose a picture") else L("Другая картинка", "Another picture"), primary = false) {
                    pickBg.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                }
                if (s.background.isNotEmpty()) Pill(L("Убрать", "Remove"), primary = false) { File(s.background).delete(); Store.settings { it.copy(background = "") } }
            }
            if (s.background.isNotEmpty()) {
                Spacer(Modifier.height(8.dp))
                Text(L("Плотность экрана: ${(s.backgroundDim * 100).toInt()}%", "Screen opacity: ${(s.backgroundDim * 100).toInt()}%"), color = Muted, fontSize = 13.sp)
                Slider(s.backgroundDim, { v -> Store.settings { it.copy(backgroundDim = v) } }, valueRange = 0.3f..0.95f,
                    colors = SliderDefaults.colors(thumbColor = Accent, activeTrackColor = Accent))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(s.backgroundBlur, { v -> Store.settings { it.copy(backgroundBlur = v) } }, colors = CheckboxDefaults.colors(checkedColor = Accent, checkmarkColor = OnAccent))
                    Text(L("Размыть картинку", "Blur the picture"), color = TextC)
                }
            }
        }

        EqSection(s)
        ServerSection(s.subsonic)
        LookSection(s.look)
        BehaviorSection(s.behavior)
        ShuffleSection(s.shuffleOpts)

        Section(L("Мини-плеер поверх приложений", "Mini player over apps")) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(L("Показывать плавающий плеер, когда Wavy свёрнут (поверх игр и других приложений)", "Show a floating player when Wavy is minimized (over games and other apps)"), Modifier.weight(1f), color = Muted, fontSize = 13.sp)
                Switch(s.floatingPlayer, onFloating, colors = SwitchDefaults.colors(checkedTrackColor = Accent, checkedThumbColor = OnAccent))
            }
        }

        Section(L("Синхронизация с ПК", "Sync with PC")) {
            Text(L("Плейлисты и треки YouTube / Spotify переносятся файлом wavy-export.json в обе стороны: «Экспорт» здесь → открыть файл в Wavy на ПК (Настройки → Синхронизация), и наоборот. Локальные файлы не переносятся.", "Playlists and YouTube / Spotify tracks are transferred in both directions with the wavy-export.json file: “Export” here → open the file in Wavy on the PC (Settings → Sync), and the other way round. Local files aren't transferred."), color = Muted, fontSize = 13.sp)
            Spacer(Modifier.height(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Pill(L("Экспорт", "Export"), Icons.Rounded.Upload, primary = true) { onExport() }
                Pill(L("Импорт файла", "Import file"), Icons.Rounded.Download) { onImportFile() }
            }
            Spacer(Modifier.height(14.dp))
            Text(L("По Wi-Fi, без файлов: в Wavy на ПК включи Настройки → Синхронизация → «По Wi-Fi» и впиши сюда адрес и PIN оттуда. Телефон и ПК — в одной сети.", "Over Wi-Fi, without files: in Wavy on the PC turn on Settings → Sync → “Over Wi-Fi” and enter the address and PIN from there. The phone and the PC must be on the same network."), color = Muted, fontSize = 13.sp)
            var addr by remember(s.syncAddr) { mutableStateOf(s.syncAddr) }
            var pin by remember(s.syncPin) { mutableStateOf(s.syncPin) }
            OutlinedTextField(addr, { v -> addr = v.trim(); Store.settings { it.copy(syncAddr = addr) } }, Modifier.fillMaxWidth().padding(top = 8.dp), label = { Text(L("Адрес ПК (например 192.168.1.5:3738)", "PC address (e.g. 192.168.1.5:3738)")) }, singleLine = true)
            OutlinedTextField(pin, { v -> pin = v.filter { it.isDigit() }.take(6); Store.settings { it.copy(syncPin = pin) } }, Modifier.fillMaxWidth().padding(top = 8.dp), label = { Text("PIN") }, singleLine = true)
            Spacer(Modifier.height(8.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Pill(L("Синхронизировать", "Sync"), Icons.Rounded.Sync, primary = true) { if (addr.isBlank() || pin.length < 6) AppState.say(L("Впиши адрес ПК и PIN из 6 цифр", "Enter the PC address and the 6-digit PIN")) else AppState.wifiSync(addr, pin) }
                Pill(L("Пульт ПК", "PC remote"), Icons.Rounded.SettingsRemote) { if (addr.isBlank() || pin.length < 6) AppState.say(L("Впиши адрес ПК и PIN из 6 цифр", "Enter the PC address and the 6-digit PIN")) else AppState.remoteOpen.value = true }
            }
        }

        Section(L("Слушать вместе", "Listen together")) {
            val ses by TogetherState.session.collectAsState()
            Text(L("Слушайте с друзьями одну и ту же музыку синхронно, где бы они ни были. Начните сессию и отправьте приглашение или зайдите по чужому.", "Listen to the same music with friends in sync, wherever they are. Start a session and send the invite, or join someone else's."), color = Muted, fontSize = 13.sp)
            Spacer(Modifier.height(10.dp))
            Pill(if (ses == null) L("Открыть", "Open") else L("Сессия идёт · ${ses!!.peers().size.coerceAtLeast(1)}", "In a session · ${ses!!.peers().size.coerceAtLeast(1)}"), Icons.Rounded.Groups, primary = true) { TogetherState.open.value = true }
        }

        Section(L("Без интернета", "Offline")) {
            val saved by app.wavy.android.data.Offline.saved.collectAsState()
            val mb = remember(saved) { app.wavy.android.data.Offline.size() / 1_048_576 }
            Text(L("Треки с YouTube можно скачать на телефон: кнопка «Скачать» в плейлисте. Скачанное играет без интернета, например в метро.", "YouTube tracks can be downloaded to the phone: the “Download” button in a playlist. Downloaded tracks play without internet, e.g. in the subway."), color = Muted, fontSize = 13.sp)
            Spacer(Modifier.height(8.dp))
            Text(L("Скачано: ${saved.size} трек(ов), $mb МБ", "Downloaded: ${saved.size} track(s), $mb MB"), fontSize = 14.sp)
            if (saved.isNotEmpty()) { Spacer(Modifier.height(8.dp)); Pill(L("Удалить скачанное", "Delete downloads")) { app.wavy.android.data.Offline.clear() } }
        }

        Section("Spotify") {
            Text(L("Ссылки Spotify работают без настроек (до 100 треков из плейлиста). Для больших плейлистов: developer.spotify.com → Create app → Client ID и Client Secret.", "Spotify links work without setup (up to 100 tracks from a playlist). For big playlists: developer.spotify.com → Create app → Client ID and Client Secret."), color = Muted, fontSize = 13.sp)
            var id by remember(s.spotifyClientId) { mutableStateOf(s.spotifyClientId) }
            var sec by remember(s.spotifyClientSecret) { mutableStateOf(s.spotifyClientSecret) }
            OutlinedTextField(id, { v -> id = v.filter { it.isLetterOrDigit() }; Store.settings { it.copy(spotifyClientId = id) } }, Modifier.fillMaxWidth().padding(top = 8.dp), label = { Text("Client ID") }, singleLine = true)
            OutlinedTextField(sec, { v -> sec = v.filter { it.isLetterOrDigit() }; Store.settings { it.copy(spotifyClientSecret = sec) } }, Modifier.fillMaxWidth().padding(top = 8.dp), label = { Text("Client Secret") }, singleLine = true, visualTransformation = PasswordVisualTransformation())
        }

        Section(L("Обновления", "Updates")) {
            Text(L("Версия: сборка ${Updater.currentBuild}", "Version: build ${Updater.currentBuild}"), fontSize = 14.sp)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(L("Проверять обновления при запуске", "Check for updates on launch"), Modifier.weight(1f), color = Muted, fontSize = 13.sp)
                Switch(s.autoUpdate, { v -> Store.settings { it.copy(autoUpdate = v) } }, colors = SwitchDefaults.colors(checkedTrackColor = Accent, checkedThumbColor = OnAccent))
            }
            Spacer(Modifier.height(6.dp))
            when (val u = upd) {
                AppState.Upd.Checking -> Row(verticalAlignment = Alignment.CenterVertically) { CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp); Text(L("  Проверяю…", "  Checking…"), color = Muted) }
                AppState.Upd.UpToDate -> Text(L("У тебя последняя версия", "You have the latest version"), color = Muted)
                is AppState.Upd.Available -> Pill(L("Скачать сборку ${u.rel.build}", "Download build ${u.rel.build}"), Icons.Rounded.SystemUpdate, primary = true) { onInstallUpdate() }
                is AppState.Upd.Downloading -> Text(L("Скачиваю… ${u.pct}%", "Downloading… ${u.pct}%"), color = Muted)
                is AppState.Upd.Ready -> Pill(L("Установить", "Install"), Icons.Rounded.SystemUpdate, primary = true) { onInstallUpdate() }
                is AppState.Upd.Error -> Text(u.msg, color = Bad, fontSize = 13.sp)
                AppState.Upd.Idle -> {}
            }
            if (upd !is AppState.Upd.Available && upd !is AppState.Upd.Ready && upd !is AppState.Upd.Downloading)
                Pill(L("Проверить обновления", "Check for updates"), Icons.Rounded.SystemUpdate) { AppState.checkUpdate(manual = true) }
        }
        Spacer(Modifier.height(24.dp))
    }
}

/** A round color swatch; the chosen one gets a ring in the text color. */
@Composable
private fun Swatch(color: androidx.compose.ui.graphics.Color, selected: Boolean, label: String, onClick: () -> Unit) {
    androidx.compose.foundation.layout.Box(
        Modifier.size(34.dp).clip(androidx.compose.foundation.shape.CircleShape)
            .border(if (selected) 3.dp else 1.dp, if (selected) TextC else Line, androidx.compose.foundation.shape.CircleShape)
            .padding(if (selected) 5.dp else 0.dp).clip(androidx.compose.foundation.shape.CircleShape)
            .background(color).clickable(onClickLabel = label, onClick = onClick)
            .semantics { contentDescription = label }
    )
}

/** Settings → Shuffle (docs/shuffle.md); the same options as the desktop's. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ShuffleSection(o: ShuffleOpts) {
    fun set(f: (ShuffleOpts) -> ShuffleOpts) = Store.settings { it.copy(shuffleOpts = f(it.shuffleOpts)) }
    val sliderColors = SliderDefaults.colors(thumbColor = Accent, activeTrackColor = Accent)
    @Composable fun Toggle(on: Boolean, text: String, enabled: Boolean = true, onChange: (Boolean) -> Unit) =
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(text, Modifier.weight(1f), color = if (enabled) TextC else Muted, fontSize = 14.sp)
            Switch(on, onChange, enabled = enabled, colors = SwitchDefaults.colors(checkedTrackColor = Accent, checkedThumbColor = OnAccent))
        }
    @Composable fun Hint(text: String) = Text(text, color = Muted, fontSize = 12.sp)
    val smart = o.mode != "random"
    Section(L("Перемешивание", "Shuffle")) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Pill(L("Умный", "Smart"), primary = smart) { set { it.copy(mode = "smart") } }
            Pill(L("Обычный случайный", "Plain random"), primary = !smart) { set { it.copy(mode = "random") } }
        }
        Hint(if (smart) L("Как в Spotify: песни одного исполнителя и альбома разнесены по всей очереди.", "Like Spotify: one artist's and one album's songs are spread across the queue.")
             else L("Любой порядок равновероятен — песни одного исполнителя могут идти подряд.", "Every order is equally likely — one artist's songs can come in a row."))
        Toggle(o.spreadArtists, L("Разносить песни одного исполнителя", "Keep one artist's songs apart"), smart) { v -> set { it.copy(spreadArtists = v) } }
        Toggle(o.spreadAlbums, L("Разносить песни одного альбома", "Keep one album's songs apart"), smart) { v -> set { it.copy(spreadAlbums = v) } }
        Toggle(o.mainArtistOnly, L("«A feat. B» и «A, B» считать исполнителем A", "Count “A feat. B” and “A, B” as artist A"), smart) { v -> set { it.copy(mainArtistOnly = v) } }
        if (smart) {
            Text(L("Случайность: ${(o.randomness * 100).toInt()}%", "Randomness: ${(o.randomness * 100).toInt()}%"), color = TextC, fontSize = 14.sp)
            Slider(o.randomness.coerceIn(0f, 1f), { v -> set { it.copy(randomness = (v * 20).toInt() / 20f) } }, valueRange = 0f..1f, colors = sliderColors)
            Hint(L("0% — строго через равные промежутки, 100% — свободнее.", "0% — strictly even gaps, 100% — looser."))
        }
        Toggle(o.separateVersions, L("Не ставить подряд версии одной песни (live, remix, кавер)", "Don't play versions of one song in a row (live, remix, cover)")) { v -> set { it.copy(separateVersions = v) } }
        Text(if (o.recentHours == 0) L("Недавно игравшие — в конец: выключено", "Recently played go last: off")
             else L("Недавно игравшие — в конец: за ${o.recentHours} ч", "Recently played go last: last ${o.recentHours} h"), color = TextC, fontSize = 14.sp)
        Slider(o.recentHours.toFloat(), { v -> set { it.copy(recentHours = v.toInt()) } }, valueRange = 0f..168f, colors = sliderColors)
        Text(L("Чаще в начале", "Earlier in the queue"), color = TextC, fontSize = 14.sp)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for ((k, name) in listOf("none" to L("ничего", "nothing"), "liked" to L("лайкнутые", "liked"), "unplayed" to L("редко слушанные", "rarely played"), "top" to L("любимые по прослушиваниям", "most played")))
                Pill(name, primary = o.favor == k || (k == "none" && o.favor !in listOf("liked", "unplayed", "top"))) { set { it.copy(favor = k) } }
        }
        if (o.favor != "none") {
            Text(L("Насколько сильно: ${(o.favorStrength * 100).toInt()}%", "How strongly: ${(o.favorStrength * 100).toInt()}%"), color = Muted, fontSize = 13.sp)
            Slider(o.favorStrength.coerceIn(0f, 1f), { v -> set { it.copy(favorStrength = (v * 20).toInt() / 20f) } }, valueRange = 0f..1f, colors = sliderColors)
        }
        Toggle(o.reshuffleOnRepeat, L("При повторе очереди — новый порядок каждый круг", "With repeat all — a new order every time round")) { v -> set { it.copy(reshuffleOnRepeat = v) } }
        Text(L("Добавленное в очередь", "Added to the queue"), color = TextC, fontSize = 14.sp)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for ((k, name) in listOf("end" to L("в конец", "at the end"), "random" to L("в случайные места", "at random spots"), "reshuffle" to L("перемешать всё заново", "reshuffle everything")))
                Pill(name, primary = o.added == k || (k == "end" && o.added !in listOf("random", "reshuffle"))) { set { it.copy(added = k) } }
        }
        Hint(L("«Играть далее» всегда играет следующим.", "“Play next” always plays next."))
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Pill(L("Как это работает", "How it works")) { AppState.docs.value = "shuffle.md" }
            // restoreOrder is the desktop's: keep it when resetting
            if (o != ShuffleOpts(restoreOrder = o.restoreOrder)) Pill(L("Сбросить", "Reset")) { set { ShuffleOpts(restoreOrder = it.restoreOrder) } }
        }
    }
}

@Composable
private fun SwitchRow(on: Boolean, text: String, onChange: (Boolean) -> Unit) =
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(text, Modifier.weight(1f), color = TextC, fontSize = 14.sp)
        Switch(on, onChange, colors = SwitchDefaults.colors(checkedTrackColor = Accent, checkedThumbColor = OnAccent))
    }

@Composable
private fun SliderRow(title: String, v: Float, range: ClosedFloatingPointRange<Float>, step: Float, onChange: (Float) -> Unit) {
    Text(title, color = TextC, fontSize = 14.sp, modifier = Modifier.padding(top = 6.dp))
    Slider(v.coerceIn(range.start, range.endInclusive), { x -> onChange((Math.round(x / step) * step).coerceIn(range.start, range.endInclusive)) }, valueRange = range,
        colors = SliderDefaults.colors(thumbColor = Accent, activeTrackColor = Accent))
}

/** Settings → Look (docs/customization.md); the phone's part of the desktop's options. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun LookSection(o: Look) {
    fun set(f: (Look) -> Look) = Store.settings { it.copy(look = f(it.look)) }
    Section(L("Внешний вид", "Look")) {
        SliderRow(L("Размер интерфейса: ${(o.uiScale * 100).toInt()}%", "Interface size: ${(o.uiScale * 100).toInt()}%"), o.uiScale, 0.8f..1.6f, 0.05f) { v -> set { it.copy(uiScale = v) } }
        SwitchRow(o.compactRows, L("Компактный список треков", "Compact track list")) { v -> set { it.copy(compactRows = v) } }
        SwitchRow(o.showCovers, L("Обложки в списках", "Covers in lists")) { v -> set { it.copy(showCovers = v) } }
        SwitchRow(o.showNumbers, L("Номера в списках", "Numbers in lists")) { v -> set { it.copy(showNumbers = v) } }
        SwitchRow(o.showDuration, L("Длительность в списках", "Duration in lists")) { v -> set { it.copy(showDuration = v) } }
        SwitchRow("anime" !in o.hiddenNav, L("Вкладка «Аниме»", "“Anime” tab")) { v -> set { it.copy(hiddenNav = it.hiddenNav.filter { x -> x != "anime" } + if (v) emptyList() else listOf("anime")) } }
        SwitchRow("search" !in o.hiddenNav, L("Вкладка «Поиск»", "“Search” tab")) { v -> set { it.copy(hiddenNav = it.hiddenNav.filter { x -> x != "search" } + if (v) emptyList() else listOf("search")) } }
        Text(L("При запуске открывать", "Open at startup"), color = TextC, fontSize = 14.sp, modifier = Modifier.padding(top = 6.dp))
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            val opts = listOf("library" to L("Библиотека", "Library"), "playlists" to L("Плейлисты", "Playlists"), "anime" to L("Аниме", "Anime"), "search" to L("Поиск", "Search"))
            for ((k, name) in opts) Pill(name, primary = o.startView == k || (k == "library" && opts.none { it.first == o.startView })) { set { it.copy(startView = k) } }
        }
        SwitchRow(o.remainingTime, L("В плеере — сколько осталось вместо длины", "Player shows the time left instead of the length")) { v -> set { it.copy(remainingTime = v) } }
        SliderRow(L("Размер текста песен: ${o.lyricsSize.toInt()}", "Lyrics text size: ${o.lyricsSize.toInt()}"), o.lyricsSize, 12f..28f, 1f) { v -> set { it.copy(lyricsSize = v) } }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Pill(L("Все настройки — описание", "All settings explained")) { AppState.docs.value = "customization.md" }
            // the desktop-only fields are kept on reset
            val def = Look(showAlbum = o.showAlbum, sidebarWidth = o.sidebarWidth, hiddenNav = o.hiddenNav.filter { it != "anime" && it != "search" })
            if (o != def) Pill(L("Сбросить", "Reset")) { set { def } }
        }
    }
}

/** Settings → Behavior: the phone's part (no keyboard, no double click). */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun BehaviorSection(o: Behavior) {
    fun set(f: (Behavior) -> Behavior) = Store.settings { it.copy(behavior = f(it.behavior)) }
    Section(L("Поведение", "Behavior")) {
        val p = o.prevRestartSec.toInt()
        SliderRow(if (p == 0) L("«Назад» всегда включает предыдущую песню", "“Previous” always goes to the previous song") else L("«Назад» перезапускает песню после $p с", "“Previous” restarts the song after $p s"),
            o.prevRestartSec, 0f..15f, 1f) { v -> set { it.copy(prevRestartSec = v) } }
        Text(L("Применится после перезапуска приложения.", "Applies after restarting the app."), color = Muted, fontSize = 12.sp)
        Text(L("При запуске очередь с прошлого раза", "At startup, last time's queue"), color = TextC, fontSize = 14.sp, modifier = Modifier.padding(top = 6.dp))
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            val opts = listOf("paused" to L("на паузе", "paused"), "play" to L("сразу играет", "plays right away"), "off" to L("не восстанавливать", "don't restore"))
            for ((k, name) in opts) Pill(name, primary = o.resumeOnStart == k || (k == "paused" && opts.none { it.first == o.resumeOnStart })) { set { it.copy(resumeOnStart = k) } }
        }
        SliderRow(L("Прослушивание засчитывается после ${o.countPlayAfter.toInt()} с", "A play counts after ${o.countPlayAfter.toInt()} s"), o.countPlayAfter, 5f..240f, 5f) { v -> set { it.copy(countPlayAfter = v) } }
        Text(L("Для «Часто слушаю», истории и умных плейлистов.", "For Most played, history and smart playlists."), color = Muted, fontSize = 12.sp)
        val def = Behavior(seekStep = o.seekStep, volumeStep = o.volumeStep, singleClickPlay = o.singleClickPlay)
        if (o != def) Pill(L("Сбросить", "Reset")) { set { def } }
    }
}
