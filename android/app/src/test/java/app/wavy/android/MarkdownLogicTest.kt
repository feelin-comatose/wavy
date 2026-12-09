package app.wavy.android

import app.wavy.android.data.Markdown
import app.wavy.android.data.Markdown.Block
import app.wavy.android.data.Markdown.Span
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** Mirrors the tests in core/src/markdown.rs (the in-app guides). */
class MarkdownLogicTest {
    private fun t(s: String, bold: Boolean = false, italic: Boolean = false) = Span.Text(s, bold, italic)

    @Test fun blocks() {
        val md = "# Title\n\nOne\ntwo.\n\n- a\n  more\n- b\n\n1. x\n2. y\n\n| A | B |\n| --- | --- |\n| 1 | `a|b` |\n| | 2 |\n\n```\nlet x;\n```\n## Where it's stored\n"
        assertEquals(listOf(
            Block.Heading(1, "Title", "title"),
            Block.Para("One two."),
            Block.Items(false, listOf("a more", "b")),
            Block.Items(true, listOf("x", "y")),
            Block.Table(listOf("A", "B"), listOf(listOf("1", "`a|b`"), listOf("", "2"))),
            Block.Code("let x;"),
            Block.Heading(2, "Where it's stored", "where-its-stored"),
        ), Markdown.parse(md))
    }

    @Test fun inline() {
        assertEquals(listOf(t("a "), t("b", bold = true), t(" "), t("c", italic = true), t(" "), Span.Code("d"), t(" "), Span.Link("e", "f.md#g"), t(" h")),
            Markdown.spans("a **b** *c* `d` [e](f.md#g) h"))
        assertEquals(listOf(t("Mode", bold = true), t(" "), t("(smart)", italic = true)), Markdown.spans("**Mode** *(smart)*"))
        assertEquals(listOf(t("2 * 3 [x")), Markdown.spans("2 * 3 [x"))
    }

    @Test fun anchors() {
        assertEquals("где-это-хранится", Markdown.anchor("Где это хранится"))
        assertEquals("shuffle.md" to "где-это-хранится", Markdown.resolve("shuffle.ru.md#где-это-хранится", "customization.md"))
        assertEquals("customization.md" to "look", Markdown.resolve("#look", "customization.md"))
        assertEquals("addons.md" to null, Markdown.resolve("addons.md", "shuffle.md"))
        assertEquals("shuffle.md" to null, Markdown.resolve("nope.md", "shuffle.md"))
    }

    @Test fun realGuidesParse() {
        // the guides bundled into the app (android/app → ../../docs): every link points at a guide and heading that exist
        val dir = File("../../docs")
        val docs = Markdown.PAGES.flatMap { listOf(it.second, it.third) }.distinct().associateWith { File(dir, it).readText() }
        fun anchors(md: String) = Markdown.parse(md).filterIsInstance<Block.Heading>().map { it.anchor }
        for ((name, md) in docs) {
            val blocks = Markdown.parse(md)
            val texts = blocks.flatMap { b -> when (b) { is Block.Para -> listOf(b.text); is Block.Items -> b.items; is Block.Table -> b.head + b.rows.flatten(); else -> emptyList() } }
            for (s in texts.flatMap { Markdown.spans(it) }) {
                if (s !is Span.Link || s.target.startsWith("http")) continue
                val file = s.target.substringBefore('#').ifEmpty { name }
                val a = s.target.substringAfter('#', "")
                val doc = docs[file] ?: error("$name: link to an unknown guide ${s.target}")
                if (a.isNotEmpty()) assertTrue("$name: no heading for ${s.target}", a in anchors(doc))
            }
            assertTrue(name, blocks.any { it is Block.Table || it is Block.Code })
        }
    }
}
