package app.wavy.android.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.wavy.android.data.L
import app.wavy.android.data.Store
import app.wavy.android.data.Subsonic
import app.wavy.android.data.SubsonicServer
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Settings → Own music server (Subsonic API): sign in, then import its playlists and albums. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ServerSection(srv: SubsonicServer) {
    val scope = rememberCoroutineScope()
    Section(L("Свой сервер с музыкой", "Own music server")) {
        if (srv.connected) {
            Text(L("Подключён: ${srv.user} @ ${srv.url}", "Connected: ${srv.user} @ ${srv.url}"), color = TextC, fontSize = 14.sp)
            // the server's playlists and newest albums, loaded when asked for
            var lists by remember(srv) { mutableStateOf<Pair<List<Subsonic.Item>, List<Subsonic.Item>>?>(null) }
            var loading by remember { mutableStateOf(false) }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.padding(top = 6.dp)) {
                Pill(if (lists == null) L("Импорт с сервера…", "Import from the server…") else L("Обновить список", "Refresh the list"), primary = lists == null) {
                    loading = true
                    scope.launch {
                        runCatching { withContext(Dispatchers.IO) { Subsonic.playlists(srv) to Subsonic.albums(srv) } }
                            .onSuccess { lists = it }.onFailure { AppState.say(it.message ?: "") }
                        loading = false
                    }
                }
                Pill(L("Отключить", "Disconnect")) { Store.settings { it.copy(subsonic = SubsonicServer()) } }
            }
            if (loading) CircularProgressIndicator(Modifier.size(20.dp).padding(top = 4.dp), strokeWidth = 2.dp)
            lists?.let { (pls, albums) ->
                @Composable fun Group(title: String, items: List<Subsonic.Item>, album: Boolean) {
                    Text(title, fontWeight = FontWeight.SemiBold, fontSize = 14.sp, modifier = Modifier.padding(top = 10.dp))
                    if (items.isEmpty()) Text(L("пусто", "empty"), color = Muted, fontSize = 13.sp)
                    for (it in items) Row(Modifier.fillMaxWidth().clickable { AppState.importServer(it.id, album) }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(it.name, color = TextC, fontSize = 14.sp)
                            if (it.sub.isNotEmpty()) Text(it.sub, color = Muted, fontSize = 12.sp)
                        }
                        Text(L("${it.count} тр.", "${it.count} tr."), color = Muted, fontSize = 12.sp)
                    }
                }
                Text(L("Нажми, чтобы добавить в библиотеку как плейлист (повторный импорт обновит его, «Синхронизировать» в плейлисте — тоже).",
                    "Tap one to add it to the library as a playlist (importing it again refreshes it, so does “Sync” in the playlist)."), color = Muted, fontSize = 12.sp, modifier = Modifier.padding(top = 6.dp))
                Group(L("Плейлисты", "Playlists"), pls, false)
                Group(L("Новые альбомы", "Newest albums"), albums, true)
            }
        } else {
            Text(L("Navidrome, Jellyfin (с плагином Subsonic), Airsonic, Gonic — всё, что понимает Subsonic API. Пароль не сохраняется, только ключ из него.",
                "Navidrome, Jellyfin (with its Subsonic plugin), Airsonic, Gonic — anything that speaks the Subsonic API. The password isn't stored, only a key derived from it."), color = Muted, fontSize = 12.sp)
            var url by remember { mutableStateOf("") }
            var user by remember { mutableStateOf("") }
            var pass by remember { mutableStateOf("") }
            var busy by remember { mutableStateOf(false) }
            OutlinedTextField(url, { url = it }, Modifier.fillMaxWidth(), singleLine = true, label = { Text(L("Адрес", "Address")) }, placeholder = { Text("https://music.example.com") },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri))
            OutlinedTextField(user, { user = it }, Modifier.fillMaxWidth(), singleLine = true, label = { Text(L("Логин", "User")) })
            OutlinedTextField(pass, { pass = it }, Modifier.fillMaxWidth(), singleLine = true, label = { Text(L("Пароль", "Password")) },
                visualTransformation = PasswordVisualTransformation(), keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password))
            Row(Modifier.padding(top = 8.dp)) {
                Pill(if (busy) L("Подключаюсь…", "Connecting…") else L("Подключить", "Connect"), primary = true) {
                    if (busy || url.isBlank() || user.isBlank() || pass.isEmpty()) return@Pill
                    busy = true
                    scope.launch {
                        runCatching { withContext(Dispatchers.IO) { Subsonic.connect(url, user, pass) } }
                            .onSuccess { s -> pass = ""; Store.settings { it.copy(subsonic = s) }; AppState.say(L("Сервер подключён: ${s.user} @ ${s.url}", "Server connected: ${s.user} @ ${s.url}")) }
                            .onFailure { AppState.say(it.message ?: "") }
                        busy = false
                    }
                }
            }
        }
    }
}
