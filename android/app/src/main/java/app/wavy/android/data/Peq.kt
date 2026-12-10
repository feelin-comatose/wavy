package app.wavy.android.data

import kotlinx.serialization.Serializable
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.ln
import kotlin.math.log10
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

/** One filter of the parametric equalizer; the same fields as core/src/autoeq.rs `Filter` (kind: pk, ls, hs). */
@Serializable
data class PeqFilter(val on: Boolean = true, val kind: String = "pk", val freq: Float = 1000f, val gain: Float = 0f, val q: Float = 1f)

/** Settings → Sound: the same field names as core/src/store.rs `Hifi` (the phone uses the equalizer part). */
@Serializable
data class Hifi(
    /** headphone model whose AutoEq correction is loaded ("" — none) and who measured it */
    val headphones: String = "",
    val headphonesSource: String = "",
    /** equalizer preamp, dB (−20…0): lowers the level so boosted bands don't clip */
    val preamp: Float = 0f,
    val peq: List<PeqFilter> = emptyList(),
    val peqOn: Boolean = true,
)

/**
 * The equalizer's math and text formats, free of Android types (unit-tested). Mirrors native/src/fx.rs (filters)
 * and core/src/autoeq.rs (EqualizerAPO text, the AutoEq index); `testdata/parity/autoeq.json` keeps the parsers alike.
 */
object Peq {
    val BANDS = floatArrayOf(31f, 62f, 125f, 250f, 500f, 1000f, 2000f, 4000f, 8000f, 16000f)
    /** filter width of the 10 bands; AutoEq's fixed-band profiles are made for 1.41 */
    const val Q = 1.1f
    const val AUTOEQ_Q = 1.41f

    /** (Russian, English, gains) — the desktop's presets (native/src/fx.rs PRESETS). */
    val PRESETS: List<Triple<String, String, List<Float>>> = listOf(
        Triple("Ровно", "Flat", List(10) { 0f }),
        Triple("Бас", "Bass", listOf(6f, 5f, 4f, 2f, 0f, 0f, 0f, 0f, 0f, 0f)),
        Triple("Вокал", "Vocals", listOf(-2f, -2f, -1f, 1f, 3f, 4f, 3f, 1f, 0f, -1f)),
        Triple("Электроника", "Electronic", listOf(5f, 4f, 1f, 0f, -2f, 1f, 0f, 2f, 4f, 5f)),
        Triple("Рок", "Rock", listOf(4f, 3f, 1f, -1f, -2f, -1f, 1f, 3f, 4f, 4f)),
        Triple("Мягче верхи", "Softer highs", listOf(0f, 0f, 0f, 0f, 0f, 0f, -1f, -3f, -5f, -6f)),
        Triple("Наушники-затычки", "Earbuds", listOf(3f, 2f, 1f, 0f, 0f, 0f, 1f, 2f, 1f, 0f)),
    )

    class Biquad(val b0: Double, val b1: Double, val b2: Double, val a1: Double, val a2: Double) {
        /** gain in dB at frequency f */
        fun responseDb(f: Double, fs: Double): Double {
            val w = 2 * PI * f / fs
            // |B(e^jw)| / |A(e^jw)|
            fun mag(c0: Double, c1: Double, c2: Double): Double {
                val re = c0 + c1 * cos(w) + c2 * cos(2 * w)
                val im = -(c1 * sin(w) + c2 * sin(2 * w))
                return sqrt(re * re + im * im)
            }
            return 20 * log10(mag(b0, b1, b2) / mag(1.0, a1, a2))
        }
    }

    /** Peaking filter (RBJ cookbook). */
    fun peaking(f: Double, q: Double, db: Double, fs: Double): Biquad {
        val a = 10.0.pow(db / 40)
        val w = 2 * PI * f / fs
        val (sn, cs) = sin(w) to cos(w)
        val alpha = sn / (2 * q)
        val a0 = 1 + alpha / a
        return Biquad((1 + alpha * a) / a0, -2 * cs / a0, (1 - alpha * a) / a0, -2 * cs / a0, (1 - alpha / a) / a0)
    }

    /** Low or high shelf with a Q (RBJ cookbook), as AutoEq's LSC/HSC filters. */
    fun shelf(high: Boolean, f: Double, q: Double, db: Double, fs: Double): Biquad {
        val a = 10.0.pow(db / 40)
        val w = 2 * PI * f / fs
        val (sn, cs) = sin(w) to cos(w)
        val beta = 2 * sqrt(a) * sn / (2 * q)
        val s = if (high) -1.0 else 1.0
        val a0 = (a + 1) + s * (a - 1) * cs + beta
        return Biquad(
            a * ((a + 1) - s * (a - 1) * cs + beta) / a0,
            s * 2 * a * ((a - 1) - s * (a + 1) * cs) / a0,
            a * ((a + 1) - s * (a - 1) * cs - beta) / a0,
            -s * 2 * ((a - 1) + s * (a + 1) * cs) / a0,
            ((a + 1) + s * (a - 1) * cs - beta) / a0,
        )
    }

    fun of(f: PeqFilter, fs: Double): Biquad {
        val q = f.q.toDouble().coerceIn(0.1, 20.0)
        return when (f.kind) {
            "ls" -> shelf(false, f.freq.toDouble(), q, f.gain.toDouble(), fs)
            "hs" -> shelf(true, f.freq.toDouble(), q, f.gain.toDouble(), fs)
            else -> peaking(f.freq.toDouble(), q, f.gain.toDouble(), fs)
        }
    }

    /** Whether the equalizer changes the sound at all. */
    fun active(s: Settings) = (s.eqOn && s.eq.any { abs(it) > 0.05f }) || (s.hifi.peqOn && s.hifi.peq.any { it.on && abs(it.gain) > 0.05f })

    /** The filter chain for these settings at sample rate fs: the 10 bands (when on), then the parametric filters. */
    fun chain(s: Settings, fs: Double): List<Biquad> {
        // a correction loaded into the 10 bands needs AutoEq's filter width
        val q = if (s.hifi.headphones.isEmpty() || s.hifi.peq.isNotEmpty()) Q else AUTOEQ_Q
        val bands = if (s.eqOn) BANDS.indices.mapNotNull { i ->
            val db = s.eq.getOrElse(i) { 0f }
            if (abs(db) > 0.05f && BANDS[i] < fs * 0.45) peaking(BANDS[i].toDouble(), q.toDouble(), db.toDouble(), fs) else null
        } else emptyList()
        val peq = if (s.hifi.peqOn) s.hifi.peq.filter { it.on && abs(it.gain) > 0.05f && it.freq < fs * 0.45 }.map { of(it, fs) } else emptyList()
        return bands + peq
    }

    /** Linear preamp factor (applies while the equalizer does something). */
    fun preamp(s: Settings): Float = if (active(s) && s.hifi.preamp < 0f) 10f.pow(s.hifi.preamp.coerceAtLeast(-20f) / 20f) else 1f

    /** EqualizerAPO / AutoEq "ParametricEQ" text → (preamp, filters); null when there's no filter. Same rules as `parse_parametric`. */
    fun parseParametric(text: String): Pair<Float, List<PeqFilter>>? {
        var preamp = 0f
        val out = mutableListOf<PeqFilter>()
        for (raw in text.lines()) {
            val line = raw.trim()
            if (line.startsWith("Preamp:")) { preamp = parseGain(line.removePrefix("Preamp:")) ?: 0f; continue }
            val words = line.split(Regex("\\s+")).filter { it.isNotEmpty() }
            if (words.firstOrNull()?.lowercase()?.startsWith("filter") != true) continue
            fun after(key: String): Float? = words.indexOfFirst { it.equals(key, true) }.takeIf { it >= 0 }?.let { words.getOrNull(it + 1)?.toFloatOrNull() }
            val on = words.none { it.equals("off", true) }
            val kind = words.firstNotNullOfOrNull { w ->
                when (w.uppercase()) { "PK", "PEQ" -> "pk"; "LS", "LSC", "LSQ" -> "ls"; "HS", "HSC", "HSQ" -> "hs"; else -> null }
            } ?: continue
            val freq = after("Fc") ?: continue
            val gain = after("Gain") ?: continue
            if (!(freq > 0f)) continue
            val q = after("Q")?.takeIf { it > 0f } ?: if (kind == "pk") 1f else 0.71f
            out += PeqFilter(on, kind, freq.coerceIn(10f, 24000f), gain.coerceIn(-24f, 24f), q.coerceIn(0.1f, 20f))
        }
        return if (out.isEmpty()) null else preamp.coerceIn(-30f, 0f) to out
    }

    /** "-7.5 dB" → −7.5 (core/src/local.rs parse_gain). */
    private fun parseGain(s: String): Float? = s.trim().trimEnd { it.isLetter() || it.isWhitespace() }.trim().toFloatOrNull()

    /** The filters as EqualizerAPO text (export_parametric). */
    fun exportParametric(preamp: Float, filters: List<PeqFilter>): String = buildString {
        append("Preamp: ${"%.1f".format(java.util.Locale.ROOT, preamp)} dB\n")
        filters.forEachIndexed { i, f ->
            val k = when (f.kind) { "ls" -> "LSC"; "hs" -> "HSC"; else -> "PK" }
            append("Filter ${i + 1}: ${if (f.on) "ON" else "OFF"} $k Fc ${"%.0f".format(java.util.Locale.ROOT, f.freq)} Hz Gain ${"%.1f".format(java.util.Locale.ROOT, f.gain)} dB Q ${"%.2f".format(java.util.Locale.ROOT, f.q)}\n")
        }
    }

    /** A headphone in AutoEq's index: name, who measured it, its folder under results/ (percent-encoded). */
    data class Headphone(val name: String, val source: String, val path: String) {
        fun url(kind: String) = "$AUTOEQ/$path/${path.substringAfterLast('/')}%20$kind.txt"
    }

    const val AUTOEQ = "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results"

    /** INDEX.md lines like `- [Sennheiser HD 600](./oratory1990/over-ear/Sennheiser%20HD%20600) by oratory1990`. */
    fun parseIndex(text: String): List<Headphone> = text.lines().mapNotNull { l ->
        val rest = l.removePrefix("- [").takeIf { it.length < l.length } ?: return@mapNotNull null
        val i = rest.indexOf("](./").takeIf { it >= 0 } ?: return@mapNotNull null
        val j = rest.lastIndexOf(") by ").takeIf { it >= i + 4 } ?: return@mapNotNull null
        val (name, path, source) = Triple(rest.substring(0, i), rest.substring(i + 4, j), rest.substring(j + 5).trim())
        if (name.isEmpty() || path.isEmpty() || ".." in path) null else Headphone(name, source, path)
    }

    /** Headphones whose name or source has every word of the query; names starting with it first, shorter first. */
    fun search(list: List<Headphone>, query: String, limit: Int): List<Headphone> {
        val words = query.lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
        if (words.isEmpty()) return emptyList()
        val q = words.joinToString(" ")
        return list.filter { h -> val hay = "${h.name} ${h.source}".lowercase(); words.all { it in hay } }
            .sortedWith(compareBy({ !it.name.lowercase().startsWith(q) }, { it.name.length })).take(limit)
    }

    /** AutoEq's 10-band ("FixedBandEQ") text → (preamp, band gains), the fallback for models without a parametric profile. */
    fun parseFixedBand(text: String): Pair<Float, List<Float>>? {
        var preamp = 0f
        val bands = MutableList(10) { 0f }
        var any = false
        for (line in text.lines()) {
            val words = line.split(Regex("\\s+")).filter { it.isNotEmpty() }
            if (line.trim().startsWith("Preamp:")) { preamp = parseGain(line.trim().removePrefix("Preamp:")) ?: return null; continue }
            if (words.firstOrNull() != "Filter" || "ON" !in words || "PK" !in words) continue
            fun after(key: String) = words.indexOf(key).takeIf { it >= 0 }?.let { words.getOrNull(it + 1)?.toFloatOrNull() }
            val fc = after("Fc") ?: continue
            val gain = after("Gain") ?: continue
            if (fc <= 0f) continue
            val band = BANDS.indices.minBy { abs(ln(BANDS[it]) - ln(fc)) }
            bands[band] = (bands[band] + gain).coerceIn(-12f, 12f)
            any = true
        }
        return if (any) preamp.coerceIn(-20f, 0f) to bands else null
    }
}
