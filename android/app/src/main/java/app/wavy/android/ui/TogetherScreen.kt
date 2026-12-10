package app.wavy.android.ui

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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Groups
import androidx.compose.material.icons.rounded.Login
import androidx.compose.material.icons.rounded.Logout
import androidx.compose.material.icons.rounded.Send
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.wavy.android.data.L
import app.wavy.android.data.Store
import app.wavy.android.data.Together

/** Listen together: start or join a session, the invite, who's listening, the shared queue and a small chat. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TogetherScreen(back: () -> Unit) {
    val session by TogetherState.session.collectAsState()
    @Suppress("UNUSED_VARIABLE") val tick by TogetherState.tick.collectAsState()
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        Header(L("Слушать вместе", "Listen together"), back = back)
        val s = session
        if (s == null) StartPart() else SessionPart(s)
        Spacer(Modifier.height(24.dp))
    }
}

@Composable
private fun StartPart() {
    val lib by Store.lib.collectAsState()
    val st = lib.settings.together
    val err by TogetherState.error.collectAsState()
    Section(L("Начать", "Start")) {
        Text(L("Друзья слышат то же, что и вы, в ту же секунду — где бы они ни были. Каждый качает музыку сам, между вами идут только короткие зашифрованные сообщения.", "Friends hear what you hear, at the same second, wherever they are. Everyone streams the music themselves; only short encrypted messages travel between you."), color = Muted, fontSize = 13.sp)
        var name by remember(st.name) { mutableStateOf(st.name) }
        OutlinedTextField(name, { v -> name = v.take(32); Store.settings { it.copy(together = it.together.copy(name = name.trim())) } }, Modifier.fillMaxWidth().padding(top = 8.dp),
            label = { Text(L("Ваше имя", "Your name")) }, placeholder = { Text(TogetherState.myName()) }, singleLine = true)
        Spacer(Modifier.height(10.dp))
        Pill(L("Начать сессию", "Start a session"), Icons.Rounded.Groups, primary = true) { TogetherState.host() }
    }
    Section(L("Присоединиться", "Join")) {
        var code by remember { mutableStateOf("") }
        OutlinedTextField(code, { code = it }, Modifier.fillMaxWidth(), label = { Text(L("Приглашение (wavy://join/…)", "Invite (wavy://join/…)")) }, singleLine = true)
        err?.let { Text(it, color = Bad, fontSize = 13.sp) }
        Spacer(Modifier.height(8.dp))
        Pill(L("Войти", "Join"), Icons.Rounded.Login, primary = true) { if (code.isNotBlank()) TogetherState.join(code) }
    }
    Section(L("Свой релей", "Own relay")) {
        Text(L("По умолчанию сообщения идут через публичный MQTT-брокер shiftr.io. Можно поднять свой (mosquitto, EMQX) — адрес попадёт в приглашение.", "By default messages go through the public shiftr.io MQTT broker. You can run your own (mosquitto, EMQX) — its address goes into the invite."), color = Muted, fontSize = 13.sp)
        var relay by remember(st.relay) { mutableStateOf(st.relay) }
        OutlinedTextField(relay, { v -> relay = v.trim(); Store.settings { it.copy(together = it.together.copy(relay = relay)) } }, Modifier.fillMaxWidth().padding(top = 8.dp),
            placeholder = { Text(Together.DEFAULT_RELAY, maxLines = 1, overflow = TextOverflow.Ellipsis) }, singleLine = true)
        TextButton({ AppState.docs.value = "listen-together.md#own-relay"; TogetherState.open.value = false }) { Text(L("Как поднять свой релей", "How to run your own relay")) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SessionPart(s: Together.Session) {
    val now = System.currentTimeMillis()
    val clip = LocalClipboardManager.current
    val ctx = LocalContext.current
    val matching by TogetherState.matching.collectAsState()
    val relayHost = runCatching { java.net.URI(s.invite.relayUrl).host }.getOrNull() ?: ""
    val (status, bad) = when {
        !s.online -> (s.relayError?.let { L("Нет связи с релеем $relayHost: $it — переподключаюсь…", "No connection to the relay $relayHost: $it — reconnecting…") } ?: L("Подключаюсь к $relayHost…", "Connecting to $relayHost…")) to false
        s.host -> L("Вы хост · через $relayHost · сквозное шифрование", "You're the host · via $relayHost · end-to-end encrypted") to false
        s.state == null -> L("Жду хоста… (он должен быть в сети)", "Waiting for the host… (they need to be online)") to false
        s.hostQuiet(now) -> L("Хост не отвечает — может, закрыл Wavy или пропала сеть", "The host isn't answering — maybe Wavy closed or the network dropped") to true
        else -> L("Слушаете вместе · через $relayHost", "Listening together · via $relayHost") + (s.rtt()?.let { L(" · задержка ${it / 2} мс", " · delay ${it / 2} ms") } ?: "") to false
    }
    Text(status, Modifier.padding(horizontal = 20.dp), color = if (bad) Bad else Muted, fontSize = 13.sp)
    if (s.host) Section(L("Приглашение", "Invite")) {
        val link = s.invite.link
        Text(link, fontFamily = FontFamily.Monospace, fontSize = 12.sp)
        Spacer(Modifier.height(8.dp))
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Pill(L("Отправить", "Share"), Icons.Rounded.Share, primary = true) {
                val i = android.content.Intent(android.content.Intent.ACTION_SEND).setType("text/plain").putExtra(android.content.Intent.EXTRA_TEXT, L("Послушай со мной в Wavy: $link", "Listen with me in Wavy: $link"))
                ctx.startActivity(android.content.Intent.createChooser(i, null))
            }
            Pill(L("Копировать", "Copy"), Icons.Rounded.ContentCopy) { clip.setText(AnnotatedString(link)); AppState.say(L("Приглашение скопировано", "Invite copied")) }
        }
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(top = 8.dp)) {
            Text(L("Гости могут добавлять песни в очередь", "Guests can add songs to the queue"), Modifier.weight(1f), fontSize = 14.sp)
            Switch(s.allowAdd, { TogetherState.allowAdd(it) }, colors = SwitchDefaults.colors(checkedTrackColor = Accent, checkedThumbColor = OnAccent))
        }
    } else s.state?.let { st ->
        Section(L("Хост: ${st.peers.firstOrNull()?.name ?: ""}", "Host: ${st.peers.firstOrNull()?.name ?: ""}")) {
            val t = st.track
            if (t == null) Text(L("Сейчас ничего не играет", "Nothing is playing right now"), color = Muted)
            else Text((if (st.playing) "▶ " else "⏸ ") + (if (t.artist.isEmpty()) t.title else "${t.artist} — ${t.title}") + (if (matching == t.id) L(" · ищу на YouTube…", " · looking it up on YouTube…") else ""), maxLines = 2, overflow = TextOverflow.Ellipsis)
            if (st.queue.isNotEmpty()) {
                Text(L("Далее", "Up next"), color = Muted, fontSize = 13.sp, modifier = Modifier.padding(top = 8.dp))
                st.queue.take(10).forEach { q -> Text(if (q.artist.isEmpty()) q.title else "${q.artist} — ${q.title}", color = Muted, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
            }
            Text(if (st.allowAdd) L("Предложить песню: «Добавить в очередь» в меню любого трека", "Suggest a song: “Add to queue” in any track's menu") else L("Хост не разрешил добавлять песни", "The host doesn't allow adding songs"), color = Muted, fontSize = 12.sp, modifier = Modifier.padding(top = 8.dp))
        }
    }
    val peers = s.peers()
    Section(L("Слушают · ${peers.size.coerceAtLeast(1)}", "Listening · ${peers.size.coerceAtLeast(1)}")) {
        peers.forEachIndexed { i, p ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                val tag = (if (i == 0) L(" (хост)", " (host)") else "") + (if (p.id == s.me) L(" — вы", " — you") else "")
                Text(p.name + tag, Modifier.weight(1f), fontSize = 14.sp)
                if (s.host && i > 0) TextButton({ TogetherState.kick(p.id) }) { Text(L("Убрать", "Remove"), color = Bad) }
            }
        }
    }
    Section(L("Чат", "Chat")) {
        s.chat.takeLast(30).forEach { l -> Text(buildString { append(l.name); append(": "); append(l.text) }, fontSize = 14.sp, color = if (l.mine) Accent else TextC, fontWeight = if (l.mine) FontWeight.SemiBold else FontWeight.Normal) }
        var line by remember { mutableStateOf("") }
        Row(verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(line, { line = it.take(300) }, Modifier.weight(1f), placeholder = { Text(L("Сообщение…", "Message…")) }, singleLine = true)
            androidx.compose.material3.IconButton({ if (line.isNotBlank()) { TogetherState.say(line); line = "" } }) { androidx.compose.material3.Icon(Icons.Rounded.Send, L("Отправить", "Send")) }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) { listOf("👍", "🔥", "❤️", "😂", "🎉").forEach { e -> TextButton({ TogetherState.say(e) }) { Text(e, fontSize = 18.sp) } } }
    }
    Row(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
        Pill(if (s.host) L("Завершить для всех", "End for everyone") else L("Выйти из сессии", "Leave the session"), Icons.Rounded.Logout) { TogetherState.end(null) }
    }
}
