package app.wavy.android.data

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonPrimitive

/**
 * Interface language. Russian and English live in the code: L("Настройки", "Settings").
 * Other languages come from the desktop's catalogs (`core/assets/i18n/<code>.json`, bundled as assets):
 * English text → translation; a text a catalog lacks stays in English.
 */
object Lang {
    /** Languages offered in settings: code to name. */
    val list = listOf("en" to "English", "ru" to "Русский", "uk" to "Українська", "es" to "Español", "de" to "Deutsch", "ja" to "日本語")

    /** The interface isn't Russian: content that exists only in Russian and English (help, anime titles) picks English. */
    var en by mutableStateOf(true)
        private set
    /** Current language code; a Compose state too, so the UI recomposes when it changes. */
    var code by mutableStateOf("en")
        private set

    /** Reads a bundled catalog ("de.json"); set by the app at start, absent in unit tests. */
    var reader: ((String) -> String?)? = null
    private var catalog: Catalog? = null

    fun set(lang: String) {
        val c = if (lang == "ru" || list.any { it.first == lang }) lang else "en"
        if (c != "ru" && c != "en" && catalog?.code != c) catalog = reader?.invoke("$c.json")?.let { runCatching { Catalog(c, it) }.getOrNull() }
        en = c != "ru"
        code = c
    }

    internal fun translate(en: String): String {
        val cat = catalog?.takeIf { it.code == code } ?: return en
        return cat.get(en)
    }
}

/** A catalog: exact texts, and templates ("Added {n} track(s)") matched against already-filled strings. */
class Catalog(val code: String, json: String) {
    private val map: Map<String, String> = (Json.parseToJsonElement(json) as JsonObject).mapValues { it.value.jsonPrimitive.content }
    private val templates = map.keys.filter { '{' in it }.mapNotNull { k -> Tpl.parse(k)?.takeIf { t -> t.holes.isNotEmpty() }?.let { it to map.getValue(k) } }
    private val cache = HashMap<String, String>()

    fun get(en: String): String {
        map[en]?.let { return it }
        synchronized(cache) { cache[en]?.let { return it } }
        val out = templates.firstNotNullOfOrNull { (tpl, tr) -> tpl.match(en)?.let { tpl.refill(it, tr) } } ?: en
        synchronized(cache) { if (cache.size > 2000) cache.clear(); cache[en] = out }
        return out
    }
}

/** A template's pieces: texts[i] comes before holes[i]; texts has one more element. Same rules as `core/src/i18n.rs`. */
class Tpl(val texts: List<String>, val holes: List<String>) {
    /** The values of the holes in a filled string, or null if it doesn't fit (or two holes touch). */
    fun match(s: String): List<String>? {
        if (!s.startsWith(texts[0])) return null
        var rest = s.substring(texts[0].length)
        val vals = ArrayList<String>()
        for (i in holes.indices) {
            val next = texts[i + 1]
            val last = i == holes.lastIndex
            val at = when {
                last -> if (rest.endsWith(next)) rest.length - next.length else return null
                next.isEmpty() -> return null
                else -> rest.indexOf(next).takeIf { it >= 0 } ?: return null
            }
            vals += rest.substring(0, at)
            rest = rest.substring(at + next.length)
        }
        return if (rest.isEmpty()) vals else null
    }

    /** Put the values into a translated template: each hole takes the value of the same hole here, repeats in order. */
    fun refill(vals: List<String>, translated: String): String? {
        val tr = parse(translated) ?: return null
        val used = BooleanArray(holes.size)
        val sb = StringBuilder()
        for (i in tr.texts.indices) {
            sb.append(tr.texts[i])
            if (i < tr.holes.size) {
                val h = tr.holes[i]
                val j = holes.indices.firstOrNull { holes[it] == h && !used[it] } ?: holes.indexOf(h).takeIf { it >= 0 } ?: return null
                used[j] = true
                sb.append(vals[j])
            }
        }
        return sb.toString()
    }

    companion object {
        fun parse(t: String): Tpl? {
            val texts = ArrayList<String>(); val holes = ArrayList<String>()
            val sb = StringBuilder(); var i = 0
            while (i < t.length) {
                when {
                    t.startsWith("{{", i) -> { sb.append('{'); i += 2 }
                    t.startsWith("}}", i) -> { sb.append('}'); i += 2 }
                    t[i] == '{' -> {
                        val end = t.indexOf('}', i).takeIf { it >= 0 } ?: return null
                        texts += sb.toString(); sb.clear(); holes += t.substring(i, end + 1); i = end + 1
                    }
                    else -> { sb.append(t[i]); i++ }
                }
            }
            texts += sb.toString()
            return Tpl(texts, holes)
        }
    }
}

/** String in the current language (Compose redraws the screen when the language changes). */
fun L(ru: String, en: String): String = when (Lang.code) {
    "ru" -> ru
    "en" -> en
    else -> Lang.translate(en)
}
