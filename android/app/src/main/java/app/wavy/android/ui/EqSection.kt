package app.wavy.android.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.wavy.android.data.Hifi
import app.wavy.android.data.L
import app.wavy.android.data.Peq
import app.wavy.android.data.Settings
import app.wavy.android.data.Store
import app.wavy.android.net.Http
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import kotlin.math.abs

/** AutoEq's headphone list: cached in filesDir for 30 days (an old copy is used when the download fails). */
private object AutoEqIndex {
    @Volatile var list: List<Peq.Headphone>? = null
    fun load(dir: File): List<Peq.Headphone> {
        list?.let { return it }
        val f = File(dir, "autoeq-index.md")
        val fresh = f.exists() && System.currentTimeMillis() - f.lastModified() < 30L * 24 * 3600 * 1000
        val text = if (fresh) f.readText() else runCatching { Http.get("${Peq.AUTOEQ}/INDEX.md").also { f.writeText(it) } }.getOrElse { e -> if (f.exists()) f.readText() else throw e }
        return Peq.parseIndex(text).also { if (it.isEmpty()) error(L("непонятный список наушников AutoEq", "unexpected AutoEq headphone list")); list = it }
    }
}

private fun fmtDb(v: Float) = (if (v > 0) "+" else "") + "%.1f".format(v)
private fun fmtHz(f: Float) = if (f >= 1000) "%.1f kHz".format(f / 1000).replace(".0 ", " ") else "${f.toInt()} Hz"

/** Settings → Equalizer: 10 bands with presets, the preamp, AutoEq headphone correction and parametric filters. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun EqSection(s: Settings) {
    fun set(f: (Settings) -> Settings) = Store.settings(f)
    fun hifi(f: (Hifi) -> Hifi) = set { it.copy(hifi = f(it.hifi)) }
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    Section(L("Эквалайзер", "Equalizer")) {
        SwitchLine(s.eqOn, L("10 полос", "10 bands")) { v -> set { it.copy(eqOn = v) } }
        if (s.eqOn) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for ((ru, en, gains) in Peq.PRESETS) Pill(L(ru, en), primary = s.eq == gains) { set { it.copy(eq = gains) } }
            }
            Peq.BANDS.forEachIndexed { i, f ->
                val v = s.eq.getOrElse(i) { 0f }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(fmtHz(f), color = Muted, fontSize = 12.sp, modifier = Modifier.width(58.dp))
                    Slider(v, { x -> set { st -> st.copy(eq = List(10) { j -> if (j == i) (Math.round(x * 2) / 2f) else st.eq.getOrElse(j) { 0f } }) } },
                        valueRange = -12f..12f, modifier = Modifier.weight(1f), colors = SliderDefaults.colors(thumbColor = Accent, activeTrackColor = Accent))
                    Text(fmtDb(v), color = TextC, fontSize = 12.sp, modifier = Modifier.width(44.dp).padding(start = 6.dp))
                }
            }
        }
        // the preamp belongs to the equalizer: it lowers the level so boosted bands don't clip
        Text(L("Предусиление: ${fmtDb(s.hifi.preamp)} дБ", "Preamp: ${fmtDb(s.hifi.preamp)} dB"), color = TextC, fontSize = 14.sp, modifier = Modifier.padding(top = 6.dp))
        Slider(s.hifi.preamp, { x -> hifi { it.copy(preamp = Math.round(x * 2) / 2f) } }, valueRange = -20f..0f, colors = SliderDefaults.colors(thumbColor = Accent, activeTrackColor = Accent))

        // ---- headphone correction (AutoEq) ----
        Text(L("Коррекция наушников (AutoEq)", "Headphone correction (AutoEq)"), color = TextC, fontSize = 14.sp, modifier = Modifier.padding(top = 10.dp))
        if (s.hifi.headphones.isNotEmpty()) Row(verticalAlignment = Alignment.CenterVertically) {
            Text("${s.hifi.headphones} · ${s.hifi.headphonesSource}", color = Accent, fontSize = 13.sp, modifier = Modifier.weight(1f))
            Pill(L("Убрать", "Remove")) { hifi { it.copy(headphones = "", headphonesSource = "", peq = emptyList(), preamp = 0f) } }
        }
        var query by remember { mutableStateOf("") }
        var hits by remember { mutableStateOf<List<Peq.Headphone>>(emptyList()) }
        var busy by remember { mutableStateOf(false) }
        fun find(q: String) {
            query = q
            scope.launch {
                val r = runCatching { withContext(Dispatchers.IO) { AutoEqIndex.load(ctx.filesDir) } }
                r.onSuccess { hits = Peq.search(it, query, 8) }.onFailure { AppState.say(L("AutoEq недоступен: ${it.message}", "AutoEq is unavailable: ${it.message}")) }
            }
        }
        OutlinedTextField(query, ::find, Modifier.fillMaxWidth(), singleLine = true, placeholder = { Text(L("Модель наушников, например HD 600", "Headphone model, e.g. HD 600")) })
        if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
        if (query.isNotBlank()) for (h in hits) Text("${h.name}  ·  ${h.source}", color = TextC, fontSize = 14.sp, modifier = Modifier.fillMaxWidth().clickable(enabled = !busy) {
            busy = true
            scope.launch {
                // the parametric profile; the 10-band one for models without it
                val (para, fixed) = withContext(Dispatchers.IO) {
                    val p = runCatching { Peq.parseParametric(Http.get(h.url("ParametricEQ"))) }.getOrNull()
                    p to (if (p == null) runCatching { Peq.parseFixedBand(Http.get(h.url("FixedBandEQ"))) }.getOrNull() else null)
                }
                busy = false
                when {
                    para != null -> hifi { it.copy(headphones = h.name, headphonesSource = h.source, peq = para.second, peqOn = true, preamp = para.first) }
                    fixed != null -> { hifi { it.copy(headphones = h.name, headphonesSource = h.source, peq = emptyList(), preamp = fixed.first) }; set { it.copy(eqOn = true, eq = fixed.second) } }
                    else -> { AppState.say(L("Для этой модели нет профиля (или нет сети)", "There's no profile for this model (or no network)")); return@launch }
                }
                query = ""; hits = emptyList()
                AppState.say(L("Коррекция для ${h.name} включена", "Correction for ${h.name} is on"))
            }
        }.padding(vertical = 8.dp))
        Text(L("Профили проекта AutoEq: измерения тысяч моделей. Коррекция идёт в параметрический эквалайзер, 10 полос остаются для вкуса.",
            "Profiles from the AutoEq project: measurements of thousands of models. The correction goes into the parametric equalizer, leaving the 10 bands for taste."), color = Muted, fontSize = 12.sp)

        // ---- parametric filters ----
        val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            val text = uri?.let { runCatching { ctx.contentResolver.openInputStream(it)?.use { s -> s.readBytes().decodeToString() } }.getOrNull() } ?: return@rememberLauncherForActivityResult
            val p = Peq.parseParametric(text)
            if (p == null) AppState.say(L("В файле нет фильтров (нужен формат EqualizerAPO: «Filter 1: ON PK Fc 100 Hz Gain 3 dB Q 1.0»)", "No filters in the file (it needs EqualizerAPO's format: “Filter 1: ON PK Fc 100 Hz Gain 3 dB Q 1.0”)"))
            else { hifi { it.copy(peq = p.second, peqOn = true, preamp = p.first, headphones = "", headphonesSource = "") }; AppState.say(L("Загружено фильтров: ${p.second.size}", "Filters loaded: ${p.second.size}")) }
        }
        val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("text/plain")) { uri ->
            uri?.let { runCatching { ctx.contentResolver.openOutputStream(it)?.use { o -> o.write(Peq.exportParametric(s.hifi.preamp, s.hifi.peq).toByteArray()) } } }
        }
        Text(L("Параметрический эквалайзер", "Parametric equalizer"), color = TextC, fontSize = 14.sp, modifier = Modifier.padding(top = 10.dp))
        if (s.hifi.peq.isNotEmpty()) {
            SwitchLine(s.hifi.peqOn, L("Включён (${s.hifi.peq.size} фильтров)", "On (${s.hifi.peq.size} filters)")) { v -> hifi { it.copy(peqOn = v) } }
            s.hifi.peq.forEachIndexed { i, f ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(f.on, { v -> hifi { h -> h.copy(peq = h.peq.mapIndexed { j, x -> if (j == i) x.copy(on = v) else x }) } }, colors = CheckboxDefaults.colors(checkedColor = Accent, checkmarkColor = OnAccent))
                    val kind = when (f.kind) { "ls" -> L("НЧ-полка", "Low shelf"); "hs" -> L("ВЧ-полка", "High shelf"); else -> L("Пик", "Peak") }
                    Text("$kind  ${fmtHz(f.freq)}  ${fmtDb(f.gain)} dB  Q ${"%.2f".format(f.q)}", color = if (f.on && s.hifi.peqOn) TextC else Muted, fontSize = 13.sp, modifier = Modifier.weight(1f))
                    IconButton({ hifi { h -> h.copy(peq = h.peq.filterIndexed { j, _ -> j != i }) } }) { Icon(Icons.Rounded.Close, L("Удалить фильтр", "Delete the filter"), tint = Muted) }
                }
            }
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Pill(L("Загрузить из файла", "Load from a file")) { open.launch(arrayOf("text/*")) }
            if (s.hifi.peq.isNotEmpty()) {
                Pill(L("Сохранить в файл", "Save to a file")) { save.launch(if (s.hifi.headphones.isEmpty()) "Wavy ParametricEQ.txt" else "${s.hifi.headphones} ParametricEQ.txt") }
                Pill(L("Очистить", "Clear")) { hifi { it.copy(peq = emptyList(), headphones = "", headphonesSource = "") } }
            }
        }
        Text(L("Файлы в формате EqualizerAPO / AutoEq ParametricEQ, как на ПК. Эквалайзер работает на телефоне; при трансляции на телевизор звук идёт без него.",
            "Files in EqualizerAPO / AutoEq ParametricEQ format, the same as on the PC. The equalizer works on the phone; when casting to a TV the sound goes without it."), color = Muted, fontSize = 12.sp)
        if (Peq.active(s) && abs(s.hifi.preamp) < 0.05f && (s.eq.any { it > 3f } || s.hifi.peq.any { it.on && it.gain > 3f }))
            Text(L("Совет: при сильном подъёме полос опустите предусиление, чтобы громкие места не сжимались.", "Tip: with bands boosted a lot, lower the preamp so loud parts don't get squashed."), color = Muted, fontSize = 12.sp)
    }
}

@Composable
private fun SwitchLine(on: Boolean, text: String, onChange: (Boolean) -> Unit) =
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(text, Modifier.weight(1f), color = TextC, fontSize = 14.sp)
        Switch(on, onChange, colors = SwitchDefaults.colors(checkedTrackColor = Accent, checkedThumbColor = OnAccent))
    }
