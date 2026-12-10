package app.wavy.android.data

/**
 * A small Markdown reader for the guides shown inside the app (docs/…md, bundled as assets):
 * headings, paragraphs, lists, tables, code blocks; inline **bold**, *italic*, `code` and [links](target).
 * Mirrors core/src/markdown.rs (only what those guides use — not a full CommonMark parser).
 */
object Markdown {
    sealed interface Block {
        /** level 1–6, text, anchor (GitHub-style, for `#anchor` links) */
        data class Heading(val level: Int, val text: String, val anchor: String) : Block
        data class Para(val text: String) : Block
        data class Items(val ordered: Boolean, val items: List<String>) : Block
        data class Table(val head: List<String>, val rows: List<List<String>>) : Block
        data class Code(val text: String) : Block
    }

    sealed interface Span {
        data class Text(val text: String, val bold: Boolean, val italic: Boolean) : Span
        data class Code(val text: String) : Span
        data class Link(val text: String, val target: String) : Span
    }

    /** GitHub's heading anchors: lowercase, spaces become "-", other punctuation is dropped. */
    fun anchor(heading: String): String = buildString {
        for (c in heading.trim().lowercase()) when {
            c == ' ' -> append('-')
            c.isLetterOrDigit() || c == '-' || c == '_' -> append(c)
        }
    }

    private fun listItem(line: String): Pair<Boolean, String>? {
        val t = line.trimStart()
        if (t.startsWith("- ") || t.startsWith("* ")) return false to t.substring(2)
        val digits = t.takeWhile { it in '0'..'9' }.length
        if (digits > 0 && t.startsWith(". ", digits)) return true to t.substring(digits + 2)
        return null
    }

    private fun cells(line: String): List<String> {
        val t = line.trim().trimStart('|').trimEnd('|')
        // a "|" inside `code` isn't a cell border
        val out = mutableListOf(StringBuilder())
        var code = false
        for (c in t) {
            if (c == '`') code = !code
            if (c == '|' && !code) out.add(StringBuilder()) else out.last().append(c)
        }
        return out.map { it.toString().trim() }
    }

    fun parse(md: String): List<Block> {
        val lines = md.lines()
        val out = mutableListOf<Block>()
        var i = 0
        while (i < lines.size) {
            val line = lines[i]
            val t = line.trim()
            if (t.isEmpty()) { i++; continue }
            if (t.startsWith("```")) {
                val code = mutableListOf<String>()
                i++
                while (i < lines.size && !lines[i].trimStart().startsWith("```")) { code.add(lines[i]); i++ }
                out.add(Block.Code(code.joinToString("\n")))
                i++
                continue
            }
            val hashes = t.takeWhile { it == '#' }.length
            if (hashes in 1..6 && t.startsWith(" ", hashes)) {
                val text = t.substring(hashes).trim()
                out.add(Block.Heading(hashes, text, anchor(text)))
                i++
                continue
            }
            if (t.startsWith("|")) {
                val rows = mutableListOf<List<String>>()
                while (i < lines.size && lines[i].trim().startsWith("|")) {
                    val r = cells(lines[i])
                    // the "| --- | --- |" line
                    if (!r.all { c -> c.isNotEmpty() && c.all { it == '-' || it == ':' } }) rows.add(r)
                    i++
                }
                val head = if (rows.isEmpty()) emptyList() else rows.removeAt(0)
                out.add(Block.Table(head, rows))
                continue
            }
            val li = listItem(line)
            if (li != null) {
                val items = mutableListOf(li.second.trim())
                i++
                while (i < lines.size) {
                    val l = lines[i]
                    if (l.isBlank()) break
                    val next = listItem(l)
                    if (next != null) items.add(next.second.trim())
                    // an indented line continues the item
                    else if (l.startsWith(" ")) items[items.size - 1] = items.last() + " " + l.trim()
                    else break
                    i++
                }
                out.add(Block.Items(li.first, items))
                continue
            }
            val para = mutableListOf(t)
            i++
            while (i < lines.size) {
                val l = lines[i].trim()
                if (l.isEmpty() || l.startsWith("#") || l.startsWith("|") || l.startsWith("```") || listItem(lines[i]) != null) break
                para.add(l)
                i++
            }
            out.add(Block.Para(para.joinToString(" ")))
        }
        return out
    }

    /** Inline formatting of one paragraph, list item or table cell. */
    fun spans(text: String): List<Span> {
        val out = mutableListOf<Span>()
        var bold = false
        var italic = false
        val cur = StringBuilder()
        fun flush() { if (cur.isNotEmpty()) { out.add(Span.Text(cur.toString(), bold, italic)); cur.clear() } }
        fun find(from: Int, pat: String): Int = text.indexOf(pat, from)
        var i = 0
        while (i < text.length) {
            val c = text[i]
            if (c == '`') {
                val e = find(i + 1, "`")
                if (e >= 0) { flush(); out.add(Span.Code(text.substring(i + 1, e))); i = e + 1; continue }
            }
            if (c == '[') {
                val m = find(i + 1, "](")
                val e = if (m >= 0) find(m + 2, ")") else -1
                if (e >= 0) { flush(); out.add(Span.Link(text.substring(i + 1, m), text.substring(m + 2, e))); i = e + 1; continue }
            }
            if (c == '*' && text.getOrNull(i + 1) == '*') { flush(); bold = !bold; i += 2; continue }
            // a lone "*" toggles italic; "*" with spaces on both sides is just a star
            if (c == '*' && !(i > 0 && text[i - 1] == ' ' && text.getOrNull(i + 1) == ' ')) { flush(); italic = !italic; i++; continue }
            cur.append(c)
            i++
        }
        flush()
        return out
    }

    /** The guides shown in the app: id (the English file name), Russian file, English file. */
    val PAGES = listOf(
        Triple("customization.md", "customization.ru.md", "customization.md"),
        Triple("shuffle.md", "shuffle.ru.md", "shuffle.md"),
        Triple("addons.md", "addons.md", "addons.md"),
        Triple("listen-together.md", "listen-together.ru.md", "listen-together.md"),
    )

    /** A link target inside a guide ("shuffle.ru.md#где-это-хранится", "#theme") → page id and anchor. */
    fun resolve(target: String, cur: String): Pair<String, String?> {
        val file = target.substringBefore('#')
        val anchor = target.substringAfter('#', "").ifEmpty { null }
        if (file.isEmpty()) return cur to anchor
        val page = PAGES.firstOrNull { file == it.first || file == it.second || file == it.third }?.first ?: cur
        return page to anchor
    }

    fun file(page: String, en: Boolean): String = PAGES.firstOrNull { it.first == page }?.let { if (en) it.third else it.second } ?: page
}
