package app.wavy.android

import app.wavy.android.data.Catalog
import app.wavy.android.data.Tpl
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.io.File

/** Translations from the shared catalogs (core/assets/i18n): same template rules as core/src/i18n.rs. */
class LangLogicTest {
    private fun redo(en: String, filled: String, tr: String): String? {
        val t = Tpl.parse(en)!!
        return t.match(filled)?.let { t.refill(it, tr) }
    }

    @Test fun templates() {
        assertEquals("5 の 3 件を追加", redo("Added {n} of {m}", "Added 3 of 5", "{m} の {n} 件を追加"))
        assertEquals("12 Datei(en)", redo("{n} file(s)", "12 file(s)", "{n} Datei(en)"))
        assertEquals("Gespeichert: a: b", redo("Saved: {x}", "Saved: a: b", "Gespeichert: {x}"))
        assertEquals("y - z / x", redo("{a} - {b}", "x - y - z", "{b} / {a}"))
        assertNull(redo("{a}{b}", "xy", "{b}{a}"))
        assertNull(redo("Added {n}", "Removed 3", "Hinzugefügt {n}"))
    }

    @Test fun catalogs() {
        val dir = File("../../core/assets/i18n").takeIf { it.isDirectory } ?: File("../core/assets/i18n")
        for (code in listOf("de", "es", "ja", "uk")) {
            val cat = Catalog(code, File(dir, "$code.json").readText())
            // a plain text, and a Kotlin template filled at the call site
            assertEquals(code, true, cat.get("Settings") != "Settings")
            val filled = cat.get("Added {tracks.size} track(s){note}".replace("{tracks.size}", "7").replace("{note}", ""))
            assertEquals(code, true, "7" in filled && filled != "Added 7 track(s)")
        }
        assertEquals("Einstellungen", Catalog("de", File(dir, "de.json").readText()).get("Settings"))
    }
}
