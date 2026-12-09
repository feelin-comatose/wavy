package app.wavy.android.player

import app.wavy.android.data.Library
import app.wavy.android.data.ShuffleOpts
import kotlin.random.Random

/**
 * Customizable shuffle (user docs: docs/shuffle.md). Mirrors core/src/shuffle.rs; keep both in sync.
 *
 * "Smart" mode is Spotify-like (their 2014 "How to shuffle songs?" post): every artist's songs are
 * spread evenly over the queue — n songs get one slot per 1/n of the list, at a random offset and with
 * some jitter ("randomness") — and inside one artist the same is done for albums. Favored songs are
 * pulled toward the start, recently played ones go to the end, versions of one song are kept apart.
 */
object Shuffle {
    class Item(val artist: String = "", val album: String = "", val title: String = "", val favor: Double = 0.0, val recent: Boolean = false)

    /** Set by PlayerConn.playNext: the list index the "play next" songs are inserted at (they keep playing next). */
    @Volatile var playNextAt = -1

    private val SEPS = listOf(",", "&", ";", " feat", " ft.", " x ", " и ", " with ")

    /** Main artist for grouping: lowercase, without "feat." guests and co-artists. */
    fun artistKey(artist: String): String {
        val a = artist.lowercase()
        val end = SEPS.mapNotNull { s -> a.indexOf(s).takeIf { it >= 0 } }.minOrNull() ?: a.length
        return a.substring(0, end).trim()
    }

    /** The song itself, for keeping versions apart: lowercase, without (…) / […] parts and "feat.". */
    fun titleKey(title: String): String {
        val out = StringBuilder()
        var depth = 0
        for (c in title.lowercase()) when (c) {
            '(', '[' -> depth++
            ')', ']' -> depth = maxOf(depth - 1, 0)
            else -> if (depth == 0) out.append(c)
        }
        val s = out.toString()
        val end = listOf(" feat", " ft.").mapNotNull { f -> s.indexOf(f).takeIf { it >= 0 } }.minOrNull() ?: s.length
        return s.substring(0, end).split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")
    }

    /** Shuffled order of library songs `ids` (as indices) by the settings: artists, albums, likes, plays, history. */
    fun orderFor(ids: List<String>, lib: Library, rnd: Random = Random.Default): List<Int> {
        val o = lib.settings.shuffleOpts
        val since = System.currentTimeMillis() - o.recentHours * 3_600_000L
        val recent = if (o.recentHours > 0) lib.history.asReversed().takeWhile { it.at >= since }.map { it.id }.toSet() else emptySet()
        val maxPlays = maxOf(ids.maxOfOrNull { lib.plays[it] ?: 0 } ?: 0, 1).toDouble()
        val liked = lib.liked.toSet()
        val items = ids.map { id ->
            val t = lib.tracks[id]
            val plays = (lib.plays[id] ?: 0).toDouble()
            val favor = when (o.favor) {
                "liked" -> if (id in liked) 1.0 else 0.0
                "unplayed" -> 1.0 / (1.0 + plays)
                "top" -> plays / maxPlays
                else -> 0.0
            }
            Item(t?.artist ?: "", t?.album ?: "", t?.title ?: "", favor, id in recent)
        }
        return order(items, o, rnd)
    }

    /** Order of the items as indices. */
    fun order(items: List<Item>, o: ShuffleOpts = ShuffleOpts(), rnd: Random = Random.Default): List<Int> {
        // recently played to the end: two parts, each ordered on its own
        val (fresh, recent) = items.indices.partition { !items[it].recent }
        val out = (part(items, fresh, o, rnd) + part(items, recent, o, rnd)).toMutableList()
        if (o.separateVersions) separate(out) { titleKey(items[it].title) }
        return out
    }

    private fun part(items: List<Item>, idx: List<Int>, o: ShuffleOpts, rnd: Random): List<Int> {
        fun artist(i: Int) = if (o.mainArtistOnly) artistKey(items[i].artist) else items[i].artist.trim().lowercase()
        fun album(i: Int): String { val a = items[i].album.trim().lowercase(); return if (a.isEmpty()) a else artist(i) + "\u0000" + a }
        val jitter = o.randomness.coerceIn(0f, 1f).toDouble()
        val slots: MutableList<Pair<Double, Int>> = if (o.mode != "random" && (o.spreadArtists || o.spreadAlbums)) {
            val outer = idx.map { if (o.spreadArtists) artist(it) else album(it) }
            val inner = o.spreadArtists && o.spreadAlbums
            spread(outer, jitter, rnd) { g ->
                if (!inner) g else spread(g.map { album(idx[it]) }, jitter, rnd) { it }.map { g[it.second] }
            }.map { it.first to idx[it.second] }.toMutableList()
        } else idx.map { rnd.nextDouble() to it }.toMutableList()
        // favored songs: their slot shrinks toward 0 (the start)
        val strength = if (o.favor == "none") 0.0 else o.favorStrength.coerceIn(0f, 1f).toDouble()
        if (strength > 0) for (k in slots.indices) slots[k] = slots[k].first * (1 - 0.9 * strength * items[slots[k].second].favor.coerceIn(0.0, 1.0)) to slots[k].second
        return slots.sortedBy { it.first }.map { it.second }
    }

    /** Groups positions by key ("" = own group), orders each group with `inner` (shuffled first), slot per 1/n. Sorted (slot, position). */
    private fun spread(keys: List<String>, jitter: Double, rnd: Random, inner: (List<Int>) -> List<Int>): List<Pair<Double, Int>> {
        val groups = LinkedHashMap<String, MutableList<Int>>()
        keys.forEachIndexed { i, k -> groups.getOrPut(k.ifEmpty { "\u0001$i" }) { mutableListOf() }.add(i) }
        val slots = ArrayList<Pair<Double, Int>>(keys.size)
        for (g0 in groups.values) {
            g0.shuffle(rnd)
            val g = if (g0.size > 1) inner(g0) else g0
            val n = g.size.toDouble()
            val offset = rnd.nextDouble() / n
            g.forEachIndexed { k, i -> slots.add(k / n + offset + (rnd.nextDouble() - 0.5) * jitter / n to i) }
        }
        return slots.sortedBy { it.first }
    }

    /** Where an item has the same key as the one before it, swaps it with another place (later first, then earlier). */
    private fun separate(v: MutableList<Int>, key: (Int) -> String) {
        val keys = v.map(key).toMutableList()
        fun clash(p: Int) = keys[p].isNotEmpty() && ((p > 0 && keys[p] == keys[p - 1]) || (p + 1 < keys.size && keys[p] == keys[p + 1]))
        fun swap(a: Int, b: Int) { val t = keys[a]; keys[a] = keys[b]; keys[b] = t }
        for (p in 1 until v.size) {
            if (keys[p].isEmpty() || keys[p] != keys[p - 1]) continue
            for (q in (p + 1 until v.size) + (p - 2 downTo 0)) {
                swap(p, q)
                if (!clash(p) && !clash(q)) { val t = v[p]; v[p] = v[q]; v[q] = t; break }
                swap(p, q)
            }
        }
    }

    /** Inserts `new` at random places after position `after` (for "added" = "random"). */
    fun <T> insertRandom(v: MutableList<T>, after: Int, new: List<T>, rnd: Random = Random.Default) {
        for (x in new) {
            val lo = minOf(after + 1, v.size)
            v.add(lo + rnd.nextInt(v.size - lo + 1), x)
        }
    }
}
