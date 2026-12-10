package app.wavy.android.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Cast
import androidx.compose.material.icons.rounded.CastConnected
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.mediarouter.media.MediaRouter
import app.wavy.android.data.L
import app.wavy.android.player.Casting

/** The cast button for the player's top bar: shown when cast devices are on the network; accent while casting. */
@Composable
fun CastButton() {
    val ctx = LocalContext.current
    DisposableEffect(Unit) { Casting.init(ctx); onDispose {} }
    val available by Casting.available.collectAsState()
    val device by Casting.device.collectAsState()
    var open by remember { mutableStateOf(false) }
    val problem by Casting.problem.collectAsState()
    androidx.compose.runtime.LaunchedEffect(problem) { problem?.let(AppState::say) }
    if (!available && device == null) return
    IconButton({ open = true }) {
        Icon(if (device != null) Icons.Rounded.CastConnected else Icons.Rounded.Cast, L("Транслировать на устройство", "Cast to a device"), tint = if (device != null) Accent else Muted)
    }
    if (open) CastDialog { open = false }
}

/**
 * Chromecasts, Google TVs and Nest speakers on this Wi-Fi (found through MediaRouter while the dialog is open),
 * or, while casting, the device's name and "Stop casting".
 */
@Composable
fun CastDialog(onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    val device by Casting.device.collectAsState()
    val problem by Casting.problem.collectAsState()
    val selector = remember { runCatching { Casting.context?.mergedSelector }.getOrNull() }
    val router = remember { MediaRouter.getInstance(ctx) }
    var routes by remember { mutableStateOf(emptyList<MediaRouter.RouteInfo>()) }
    DisposableEffect(selector) {
        fun refresh() { routes = if (selector == null) emptyList() else router.routes.filter { !it.isDefaultOrBluetooth && it.isEnabled && it.matchesSelector(selector) } }
        val cb = object : MediaRouter.Callback() {
            override fun onRouteAdded(r: MediaRouter, route: MediaRouter.RouteInfo) = refresh()
            override fun onRouteRemoved(r: MediaRouter, route: MediaRouter.RouteInfo) = refresh()
            override fun onRouteChanged(r: MediaRouter, route: MediaRouter.RouteInfo) = refresh()
        }
        // an active scan while the list is open finds devices faster
        if (selector != null) router.addCallback(selector, cb, MediaRouter.CALLBACK_FLAG_PERFORM_ACTIVE_SCAN)
        refresh()
        onDispose { router.removeCallback(cb) }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = Bg2, titleContentColor = TextC, textContentColor = TextC,
        title = { Text(if (device != null) L("Трансляция", "Casting") else L("Транслировать на…", "Cast to…")) },
        text = {
            Column {
                problem?.let { Text(it, color = Bad, fontSize = 13.sp, modifier = Modifier.padding(bottom = 8.dp)) }
                if (device != null) {
                    Text(L("Играет на «$device». Звук идёт с телефона по Wi-Fi — держи его в той же сети.", "Playing on “$device”. The audio comes from the phone over Wi-Fi, so keep it on the same network."), color = Muted, fontSize = 14.sp)
                } else if (routes.isEmpty()) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        CircularProgressIndicator(Modifier.size(18.dp), color = Accent, strokeWidth = 2.dp)
                        Text(L("Ищу Chromecast, Google TV и колонки Nest в этой сети Wi-Fi…", "Looking for Chromecast, Google TV and Nest speakers on this Wi-Fi…"), color = Muted, fontSize = 14.sp, modifier = Modifier.padding(start = 12.dp))
                    }
                } else {
                    LazyColumn(Modifier.heightIn(max = 320.dp)) {
                        items(routes, key = { it.id }) { r ->
                            Row(Modifier.fillMaxWidth().clickable { Casting.problem.value = null; router.selectRoute(r); onDismiss() }.padding(vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                                Icon(Icons.Rounded.Cast, null, tint = if (r.isSelected) Accent else Muted)
                                Column(Modifier.padding(start = 14.dp)) {
                                    Text(r.name, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    r.description?.takeIf { it.isNotBlank() }?.let { Text(it, color = Muted, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                                }
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {
            if (device != null) TextButton({ Casting.stop(); onDismiss() }) { Text(L("Остановить трансляцию", "Stop casting"), color = Accent) }
        },
        dismissButton = { TextButton(onDismiss) { Text(L("Закрыть", "Close"), color = Muted) } },
    )
}
