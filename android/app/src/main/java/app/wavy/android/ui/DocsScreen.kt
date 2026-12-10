package app.wavy.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.wavy.android.data.L
import app.wavy.android.data.Lang
import app.wavy.android.data.Markdown
import app.wavy.android.data.Markdown.Block

/**
 * The guides from docs/ (bundled as assets), in the interface language: Settings → "All settings explained"
 * and Shuffle → "How it works". Same pages as the desktop's Help.
 */
@Composable
fun DocsScreen() {
    val target = AppState.docs.value ?: return
    val (page, anchor) = Markdown.resolve(target, "customization.md")
    val close = { AppState.docs.value = null }
    BackHandler { close() }
    val ctx = LocalContext.current
    val uri = LocalUriHandler.current
    val en = Lang.en
    val blocks = remember(page, en) {
        runCatching { ctx.assets.open(Markdown.file(page, en)).bufferedReader().use { it.readText() } }.map { Markdown.parse(it) }.getOrDefault(emptyList())
    }
    val list = rememberLazyListState()
    LaunchedEffect(blocks, anchor) {
        val i = if (anchor == null) 0 else blocks.indexOfFirst { it is Block.Heading && it.anchor == anchor }
        // +1: the tabs row comes first
        list.scrollToItem(if (i < 0) 0 else i + 1)
    }
    val open: (String) -> Unit = { t ->
        if (t.startsWith("http")) runCatching { uri.openUri(t) }
        else { val (p, a) = Markdown.resolve(t, page); AppState.docs.value = if (a == null) p else "$p#$a" }
    }
    Column(Modifier.fillMaxSize()) {
        Header(L("Справка", "Help"), back = close)
        LazyColumn(Modifier.fillMaxSize(), state = list) {
            item {
                Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(
                        "customization.md" to L("Все настройки", "All settings"),
                        "shuffle.md" to L("Перемешивание", "Shuffle"),
                        "listen-together.md" to L("Слушать вместе", "Listen together"),
                        "addons.md" to L("API аддонов (англ.)", "Addons API"),
                    ).forEach { (id, name) -> Pill(name, primary = id == page) { AppState.docs.value = id } }
                }
            }
            itemsIndexed(blocks) { _, b -> DocBlock(b, open) }
            item { Spacer(Modifier.height(96.dp)) }
        }
    }
}

@Composable
private fun DocBlock(b: Block, open: (String) -> Unit) {
    val pad = Modifier.fillMaxWidth().padding(horizontal = 20.dp)
    when (b) {
        is Block.Heading -> Text(inline(b.text, open), pad.padding(top = if (b.level <= 2) 20.dp else 14.dp, bottom = 4.dp),
            fontSize = when (b.level) { 1 -> 26.sp; 2 -> 21.sp; 3 -> 17.sp; else -> 15.sp }, fontWeight = FontWeight.Bold, color = TextC)
        is Block.Para -> Text(inline(b.text, open), pad.padding(vertical = 5.dp), fontSize = 15.sp, lineHeight = 21.sp, color = TextC)
        is Block.Items -> Column(pad.padding(vertical = 4.dp)) {
            b.items.forEachIndexed { i, it ->
                Row(Modifier.padding(vertical = 2.dp)) {
                    Text(if (b.ordered) "${i + 1}." else "•", Modifier.width(22.dp), fontSize = 15.sp, color = Muted)
                    Text(inline(it, open), fontSize = 15.sp, lineHeight = 21.sp, color = TextC)
                }
            }
        }
        // A phone is too narrow for columns: each row becomes a card — the first cell as its title,
        // the middle cells ("Default") as "header: value", the last cell as its text.
        is Block.Table -> Column(pad.padding(vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            b.rows.forEach { r ->
                Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(Bg2).padding(12.dp)) {
                    r.forEachIndexed { i, cell ->
                        if (cell.isEmpty()) return@forEachIndexed
                        when {
                            i == 0 -> Text(inline(cell, open), fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = TextC)
                            i < r.size - 1 -> Text(inline("${b.head.getOrElse(i) { "" }}: $cell", open), fontSize = 13.sp, color = Muted)
                            else -> Text(inline(cell, open), Modifier.padding(top = 2.dp), fontSize = 14.sp, lineHeight = 20.sp, color = TextC)
                        }
                    }
                }
            }
        }
        is Block.Code -> Text(b.text, pad.padding(vertical = 6.dp).clip(RoundedCornerShape(10.dp)).background(Bg2).horizontalScroll(rememberScrollState()).padding(12.dp),
            fontFamily = FontFamily.Monospace, fontSize = 13.sp, color = TextC, softWrap = false)
    }
}

private fun inline(text: String, open: (String) -> Unit): AnnotatedString = buildAnnotatedString {
    for (s in Markdown.spans(text)) when (s) {
        is Markdown.Span.Text -> withStyle(SpanStyle(fontWeight = if (s.bold) FontWeight.Bold else null, fontStyle = if (s.italic) FontStyle.Italic else null)) { append(s.text) }
        is Markdown.Span.Code -> withStyle(SpanStyle(fontFamily = FontFamily.Monospace, background = Bg3)) { append(s.text) }
        is Markdown.Span.Link -> withLink(LinkAnnotation.Clickable(s.target, TextLinkStyles(SpanStyle(color = Accent, textDecoration = TextDecoration.Underline))) { open(s.target) }) { append(s.text) }
    }
}
