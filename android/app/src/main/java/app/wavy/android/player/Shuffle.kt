package app.wavy.android.player

import kotlin.random.Random

/**
 * Spotify-like shuffle (their 2014 "How to shuffle songs?" post): every artist's songs are spread
 * evenly over the queue — n songs get one slot per 1/n of the list, at a random offset and with a
 * little jitter — and inside one artist the same is done for albums. Mirrors core/src/shuffle.rs.
 */
object Shuffle {
    private val SEPS = listOf(",", "&", ";", " feat", " ft.", " x ", " и ", " with ")

    /** Main artist for grouping: lowercase, without "feat." guests and co-artists. */
    fun artistKey(artist: String): String {
        val a = artist.lowercase()
        val end = SEPS.mapNotNull { s -> a.indexOf(s).takeIf { it >= 0 } }.minOrNull() ?: a.length
        return a.substring(0, end).trim()
    }

    /** Order of the (artist, album) items as indices. Unknown artists ("") are each their own group. */
    fun order(items: List<Pair<String, String>>, rnd: Random = Random.Default): List<Int> =
        spread(items.map { artistKey(it.first) }, rnd) { idx ->
            spread(idx.map { items[it].second.lowercase() }, rnd) { it }.map { idx[it] }
        }

    private fun spread(keys: List<String>, rnd: Random, inner: (List<Int>) -> List<Int>): List<Int> {
        val groups = LinkedHashMap<String, MutableList<Int>>()
        keys.forEachIndexed { i, k -> groups.getOrPut(k.ifEmpty { "\u0000$i" }) { mutableListOf() }.add(i) }
        val slots = ArrayList<Pair<Double, Int>>(keys.size)
        for (g in groups.values) {
            g.shuffle(rnd)
            val idx = if (g.size > 1) inner(g) else g
            val n = idx.size.toDouble()
            val offset = rnd.nextDouble() / n
            idx.forEachIndexed { k, i ->
                // ±10% of the gap so different groups don't lock into a fixed pattern
                val jitter = (rnd.nextDouble() - 0.5) * 0.2 / n
                slots.add(k / n + offset + jitter to i)
            }
        }
        return slots.sortedBy { it.first }.map { it.second }
    }
}
