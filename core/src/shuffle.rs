//! "Smart" shuffle in the spirit of Spotify's (their 2014 "How to shuffle songs?" post):
//! a plain random shuffle often puts songs of one artist side by side, which feels
//! "not random". Instead every artist's songs are spread evenly over the queue:
//! with n songs an artist gets one slot per 1/n of the list, at a random offset
//! and with a little jitter, then all songs are ordered by their slot.
//! Inside one artist the same is done for albums, so two songs of one album
//! don't follow each other either.
//! Mirrored in android `player/Shuffle.kt`; keep both in sync.

/// Small xorshift generator: enough for shuffling, no extra dependency.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self { Rng(seed ^ 0x9E37_79B9_7F4A_7C15 | 1) }
    pub fn seeded() -> Self { Self::new(crate::now_ms().wrapping_mul(0x2545_F491_4F6C_DD1D)) }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13; x ^= x >> 7; x ^= x << 17;
        self.0 = x;
        x
    }
    /// Uniform in [0, 1).
    pub fn f64(&mut self) -> f64 { (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64 }
    pub fn below(&mut self, n: usize) -> usize { (self.next_u64() % n.max(1) as u64) as usize }
}

/// Main artist for grouping: lowercase, without "feat." guests and co-artists.
pub fn artist_key(artist: &str) -> String {
    let a = artist.to_lowercase();
    let mut end = a.len();
    for sep in [",", "&", ";", " feat", " ft.", " x ", " и ", " with "] {
        if let Some(i) = a.find(sep) { end = end.min(i); }
    }
    a[..end].trim().to_string()
}

/// Order of `items` (artist, album) as indices. Unknown artists ("") are each their own group.
pub fn order(items: &[(&str, &str)], rng: &mut Rng) -> Vec<usize> {
    let keys: Vec<String> = items.iter().map(|t| artist_key(t.0)).collect();
    spread(&keys, rng, &mut |idx, rng| {
        // within one artist: spread their albums the same way
        let albums: Vec<String> = idx.iter().map(|&i| items[i].1.to_lowercase()).collect();
        spread(&albums, rng, &mut |v, _| v.clone()).into_iter().map(|j| idx[j]).collect()
    })
}

/// Groups indices by key (empty = a group of its own), orders each group with `inner`
/// (members are shuffled first), then gives a group of n one slot per 1/n of the list.
fn spread(keys: &[String], rng: &mut Rng, inner: &mut dyn FnMut(&mut Vec<usize>, &mut Rng) -> Vec<usize>) -> Vec<usize> {
    // first-seen order, so the result depends only on rng
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        match groups.iter_mut().find(|g| !k.is_empty() && g.0 == k) {
            Some(g) => g.1.push(i),
            None => groups.push((k, vec![i])),
        }
    }
    let mut slots: Vec<(f64, usize)> = Vec::with_capacity(keys.len());
    for (_, mut idx) in groups {
        fisher_yates(&mut idx, rng);
        let idx = if idx.len() > 1 { inner(&mut idx, rng) } else { idx };
        let n = idx.len() as f64;
        let offset = rng.f64() / n;
        for (k, i) in idx.into_iter().enumerate() {
            // ±10% of the gap so different groups don't lock into a fixed pattern
            let jitter = (rng.f64() - 0.5) * 0.2 / n;
            slots.push(((k as f64) / n + offset + jitter, i));
        }
    }
    slots.sort_by(|a, b| a.0.total_cmp(&b.0));
    slots.into_iter().map(|s| s.1).collect()
}

pub fn fisher_yates<T>(v: &mut [T], rng: &mut Rng) {
    for i in (1..v.len()).rev() { v.swap(i, rng.below(i + 1)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn neighbours(items: &[(&str, &str)], o: &[usize]) -> usize {
        o.windows(2).filter(|w| artist_key(items[w[0]].0) == artist_key(items[w[1]].0)).count()
    }

    #[test]
    fn is_a_permutation() {
        let items: Vec<(&str, &str)> = (0..57).map(|i| (["A", "B", "", "C feat. D"][i % 4], ["x", "y", ""][i % 3])).collect();
        for seed in 0..50 {
            let mut o = order(&items, &mut Rng::new(seed));
            o.sort();
            assert_eq!(o, (0..57).collect::<Vec<_>>());
        }
        assert!(order(&[], &mut Rng::new(1)).is_empty());
    }

    #[test]
    fn spreads_artists() {
        // 3 artists × 10 songs: a plain shuffle puts ~19 same-artist pairs side by side
        let items: Vec<(&str, &str)> = (0..30).map(|i| (["A", "B", "C"][i % 3], "")).collect();
        let total: usize = (0..200).map(|s| neighbours(&items, &order(&items, &mut Rng::new(s)))).sum();
        assert!(total < 200 * 3, "too many neighbours: {total}");
        // one artist much bigger than the rest: the small ones are spread across, not clumped
        let mut items: Vec<(&str, &str)> = (0..20).map(|_| ("Big", "")).collect();
        items.extend((0..4).map(|_| ("Small", "")));
        for s in 0..50 {
            let o = order(&items, &mut Rng::new(s));
            let pos: Vec<usize> = o.iter().enumerate().filter(|(_, &i)| i >= 20).map(|(p, _)| p).collect();
            assert!(pos.windows(2).all(|w| w[1] - w[0] >= 3), "{pos:?}");
        }
    }

    #[test]
    fn spreads_albums_of_one_artist() {
        let items: Vec<(&str, &str)> = (0..20).map(|i| ("A", ["one", "two"][i % 2])).collect();
        let same: usize = (0..100).map(|s| {
            let o = order(&items, &mut Rng::new(s));
            o.windows(2).filter(|w| items[w[0]].1 == items[w[1]].1).count()
        }).sum();
        assert!(same < 100 * 3, "{same}");
    }

    #[test]
    fn artist_keys() {
        assert_eq!(artist_key("Eve feat. Ado"), "eve");
        assert_eq!(artist_key("YOASOBI, Ikura"), "yoasobi");
        assert_eq!(artist_key("  Aimer "), "aimer");
        assert_eq!(artist_key(""), "");
    }
}
