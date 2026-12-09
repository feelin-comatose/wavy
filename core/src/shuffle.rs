//! Shuffle, customizable (user docs: docs/shuffle.md).
//!
//! "Smart" mode is in the spirit of Spotify's (their 2014 "How to shuffle songs?" post):
//! a plain random shuffle often puts songs of one artist side by side, which feels
//! "not random". Instead every artist's songs are spread evenly over the queue:
//! with n songs an artist gets one slot per 1/n of the list, at a random offset
//! and with some jitter (the "randomness" setting), then all songs are ordered by
//! their slot. Inside one artist the same is done for albums.
//! On top of that: favored songs (liked / unplayed / most played) are pulled toward
//! the start, recently played ones go to the end, and versions of one song are kept apart.
//! Mirrored in android `player/Shuffle.kt`; keep both in sync.

use serde::{Deserialize, Serialize};

/// Shuffle settings (`settings.shuffleOpts`). Every field has a default, so old files load.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ShuffleOpts {
    /// "smart" (spread artists/albums) | "random" (plain, every order equally likely)
    pub mode: String,
    /// Smart: keep one artist's songs apart.
    pub spread_artists: bool,
    /// Smart: keep one album's songs apart.
    pub spread_albums: bool,
    /// Group "A feat. B", "A, B", "A & B" under A (otherwise the whole artist line is the group).
    pub main_artist_only: bool,
    /// Never put two versions of one song (live, remix, cover… — same title) back to back.
    pub separate_versions: bool,
    /// 0 — strictly even spacing, 1 — loose. Smart mode only.
    pub randomness: f32,
    /// Songs played in the last N hours go to the end of the order. 0 — off.
    pub recent_hours: u32,
    /// "none" | "liked" | "unplayed" | "top": these songs come earlier.
    pub favor: String,
    /// 0..1: how strongly favored songs are pulled toward the start.
    pub favor_strength: f32,
    /// With "repeat all": a new order every time the queue starts over.
    pub reshuffle_on_repeat: bool,
    /// Songs added to the queue while shuffling: "end" | "random" (random spots among upcoming) | "reshuffle" (reshuffle all upcoming).
    /// "Play next" always plays next.
    pub added: String,
    /// Turning shuffle off brings back the list's own order (desktop; on Android it always does).
    pub restore_order: bool,
}

impl Default for ShuffleOpts {
    fn default() -> Self {
        ShuffleOpts {
            mode: "smart".into(), spread_artists: true, spread_albums: true, main_artist_only: true, separate_versions: true,
            randomness: 0.2, recent_hours: 0, favor: "none".into(), favor_strength: 0.5, reshuffle_on_repeat: true,
            added: "end".into(), restore_order: true,
        }
    }
}

/// What the shuffle needs to know about one song.
#[derive(Clone, Debug, Default)]
pub struct Item<'a> {
    pub artist: &'a str,
    pub album: &'a str,
    pub title: &'a str,
    /// 0..1: how favored (see `ShuffleOpts::favor`).
    pub favor: f64,
    /// Played recently (see `ShuffleOpts::recent_hours`): goes to the end.
    pub recent: bool,
}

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

/// The song itself, for keeping versions apart: lowercase, without (…) / […] parts and "feat.".
pub fn title_key(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in title.to_lowercase().chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let end = [" feat", " ft."].iter().filter_map(|s| out.find(s)).min().unwrap_or(out.len());
    out[..end].split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Order of `items` as indices.
pub fn order(items: &[Item], o: &ShuffleOpts, rng: &mut Rng) -> Vec<usize> {
    // recently played to the end: two parts, each ordered on its own
    let (fresh, recent): (Vec<usize>, Vec<usize>) = (0..items.len()).partition(|&i| !items[i].recent);
    let mut out = part(items, &fresh, o, rng);
    out.extend(part(items, &recent, o, rng));
    if o.separate_versions { separate(&mut out, |i| title_key(items[i].title)); }
    out
}

/// Orders the subset `idx` of `items`.
fn part(items: &[Item], idx: &[usize], o: &ShuffleOpts, rng: &mut Rng) -> Vec<usize> {
    let smart = o.mode != "random";
    let artist = |i: usize| -> String {
        if o.main_artist_only { artist_key(items[i].artist) } else { items[i].artist.trim().to_lowercase() }
    };
    let album = |i: usize| -> String {
        let a = items[i].album.trim().to_lowercase();
        if a.is_empty() { a } else { format!("{}\u{0}{a}", artist(i)) }
    };
    let jitter = o.randomness.clamp(0.0, 1.0) as f64;
    let mut slots: Vec<(f64, usize)> = if smart && (o.spread_artists || o.spread_albums) {
        let (outer, inner): (Vec<String>, bool) = if o.spread_artists { (idx.iter().map(|&i| artist(i)).collect(), o.spread_albums) }
            else { (idx.iter().map(|&i| album(i)).collect(), false) };
        spread(&outer, jitter, rng, &mut |g, rng| {
            if !inner { return g.clone(); }
            let keys: Vec<String> = g.iter().map(|&j| album(idx[j])).collect();
            spread(&keys, jitter, rng, &mut |v, _| v.clone()).into_iter().map(|(_, k)| g[k]).collect()
        }).into_iter().map(|(s, j)| (s, idx[j])).collect()
    } else {
        idx.iter().map(|&i| (rng.f64(), i)).collect()
    };
    // favored songs: their slot shrinks toward 0 (the start); the strength is how much
    let strength = if o.favor == "none" { 0.0 } else { o.favor_strength.clamp(0.0, 1.0) as f64 };
    if strength > 0.0 { for s in &mut slots { s.0 *= 1.0 - 0.9 * strength * items[s.1].favor.clamp(0.0, 1.0); } }
    slots.sort_by(|a, b| a.0.total_cmp(&b.0));
    slots.into_iter().map(|s| s.1).collect()
}

/// Groups positions by key (empty = a group of its own), orders each group with `inner`
/// (members are shuffled first), then gives a group of n one slot per 1/n of the list.
/// Returns (slot in 0..1, position), sorted by slot.
fn spread(keys: &[String], jitter: f64, rng: &mut Rng, inner: &mut dyn FnMut(&Vec<usize>, &mut Rng) -> Vec<usize>) -> Vec<(f64, usize)> {
    // first-seen order, so the result depends only on rng
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        match groups.iter_mut().find(|g| !k.is_empty() && g.0 == k) {
            Some(g) => g.1.push(i),
            None => groups.push((k, vec![i])),
        }
    }
    let mut slots = Vec::with_capacity(keys.len());
    for (_, mut g) in groups {
        fisher_yates(&mut g, rng);
        let g = if g.len() > 1 { inner(&g, rng) } else { g };
        let n = g.len() as f64;
        let offset = rng.f64() / n;
        for (k, i) in g.into_iter().enumerate() {
            // ±jitter/2 of the gap so different groups don't lock into a fixed pattern
            let j = (rng.f64() - 0.5) * jitter / n;
            slots.push(((k as f64) / n + offset + j, i));
        }
    }
    slots.sort_by(|a, b| a.0.total_cmp(&b.0));
    slots
}

/// Where an item has the same key as the one before it, swaps it with another place
/// (later ones first, then earlier) so that neither spot ends up next to an equal key.
fn separate(v: &mut [usize], key: impl Fn(usize) -> String) {
    let mut keys: Vec<String> = v.iter().map(|&i| key(i)).collect();
    let clash = |k: &[String], p: usize| !k[p].is_empty() && ((p > 0 && k[p] == k[p - 1]) || (p + 1 < k.len() && k[p] == k[p + 1]));
    for p in 1..v.len() {
        if keys[p].is_empty() || keys[p] != keys[p - 1] { continue; }
        for q in (p + 1..v.len()).chain((0..p - 1).rev()) {
            keys.swap(p, q);
            if !clash(&keys, p) && !clash(&keys, q) { v.swap(p, q); break; }
            keys.swap(p, q);
        }
    }
}

/// Inserts `new` into `v` at random places after position `after` (for "added" = "random").
pub fn insert_random<T>(v: &mut Vec<T>, after: usize, new: Vec<T>, rng: &mut Rng) {
    for x in new {
        let lo = (after + 1).min(v.len());
        let at = lo + rng.below(v.len() - lo + 1);
        v.insert(at, x);
    }
}

pub fn fisher_yates<T>(v: &mut [T], rng: &mut Rng) {
    for i in (1..v.len()).rev() { v.swap(i, rng.below(i + 1)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it<'a>(artist: &'a str, album: &'a str) -> Item<'a> { Item { artist, album, ..Default::default() } }
    fn neighbours(items: &[Item], o: &[usize]) -> usize {
        o.windows(2).filter(|w| artist_key(items[w[0]].artist) == artist_key(items[w[1]].artist)).count()
    }
    fn def() -> ShuffleOpts { ShuffleOpts::default() }

    #[test]
    fn is_a_permutation() {
        let items: Vec<Item> = (0..57).map(|i| Item { artist: ["A", "B", "", "C feat. D"][i % 4], album: ["x", "y", ""][i % 3], title: ["t", "u", "t (live)"][i % 3], favor: (i % 2) as f64, recent: i % 5 == 0 }).collect();
        let opts = [def(), ShuffleOpts { mode: "random".into(), ..def() }, ShuffleOpts { spread_artists: false, ..def() },
            ShuffleOpts { favor: "liked".into(), favor_strength: 1.0, randomness: 1.0, main_artist_only: false, ..def() }];
        for o in &opts {
            for seed in 0..30 {
                let mut v = order(&items, o, &mut Rng::new(seed));
                v.sort();
                assert_eq!(v, (0..57).collect::<Vec<_>>());
            }
        }
        assert!(order(&[], &def(), &mut Rng::new(1)).is_empty());
    }

    #[test]
    fn spreads_artists() {
        // 3 artists × 10 songs: a plain shuffle puts ~19 same-artist pairs side by side
        let items: Vec<Item> = (0..30).map(|i| it(["A", "B", "C"][i % 3], "")).collect();
        let total: usize = (0..200).map(|s| neighbours(&items, &order(&items, &def(), &mut Rng::new(s)))).sum();
        assert!(total < 200 * 3, "too many neighbours: {total}");
        let random = ShuffleOpts { mode: "random".into(), ..def() };
        let total_random: usize = (0..200).map(|s| neighbours(&items, &order(&items, &random, &mut Rng::new(s)))).sum();
        assert!(total_random > 200 * 7, "random mode should be plain random: {total_random}");
        // one artist much bigger than the rest: the small ones are spread across, not clumped
        let mut items: Vec<Item> = (0..20).map(|_| it("Big", "")).collect();
        items.extend((0..4).map(|_| it("Small", "")));
        for s in 0..50 {
            let o = order(&items, &def(), &mut Rng::new(s));
            let pos: Vec<usize> = o.iter().enumerate().filter(|(_, &i)| i >= 20).map(|(p, _)| p).collect();
            assert!(pos.windows(2).all(|w| w[1] - w[0] >= 3), "{pos:?}");
        }
    }

    #[test]
    fn spreads_albums_of_one_artist() {
        let items: Vec<Item> = (0..20).map(|i| it("A", ["one", "two"][i % 2])).collect();
        let same = |o: &ShuffleOpts| -> usize { (0..100).map(|s| {
            let v = order(&items, o, &mut Rng::new(s));
            v.windows(2).filter(|w| items[w[0]].album == items[w[1]].album).count()
        }).sum() };
        assert!(same(&def()) < 100 * 3);
        assert!(same(&ShuffleOpts { spread_albums: false, ..def() }) > 100 * 6);
        // albums alone, without artists
        assert!(same(&ShuffleOpts { spread_artists: false, ..def() }) < 100 * 3);
    }

    #[test]
    fn recent_go_last_and_favored_first() {
        let items: Vec<Item> = (0..20).map(|i| Item { artist: "A", recent: i < 5, ..Default::default() }).collect();
        for s in 0..20 { assert!(order(&items, &def(), &mut Rng::new(s))[15..].iter().all(|&i| i < 5)); }
        let items: Vec<Item> = (0..40).map(|i| Item { artist: ["A", "B", "C", "D"][i % 4], favor: if i < 10 { 1.0 } else { 0.0 }, ..Default::default() }).collect();
        // average position of the favored songs
        let avg = |o: &ShuffleOpts| -> f64 { (0..100).map(|s| {
            let v = order(&items, o, &mut Rng::new(s));
            v.iter().enumerate().filter(|(_, &i)| i < 10).map(|(p, _)| p as f64).sum::<f64>() / 10.0
        }).sum::<f64>() / 100.0 };
        let fav = ShuffleOpts { favor: "liked".into(), favor_strength: 1.0, ..def() };
        assert!(avg(&fav) < avg(&def()) * 0.5, "{} vs {}", avg(&fav), avg(&def()));
    }

    #[test]
    fn versions_apart() {
        // 6 of 18 are one song (original, live)
        let items: Vec<Item> = (0..18).map(|i| Item { artist: ["A", "B", "C"][i % 3], title: ["Song", "Other", "Song (Live)", "Third", "Fourth", "Fifth"][i % 6], ..Default::default() }).collect();
        let o = ShuffleOpts { mode: "random".into(), ..def() };
        for s in 0..100 {
            let v = order(&items, &o, &mut Rng::new(s));
            assert!(v.windows(2).all(|w| title_key(items[w[0]].title) != title_key(items[w[1]].title)), "{s}");
        }
    }

    #[test]
    fn keys() {
        assert_eq!(artist_key("Eve feat. Ado"), "eve");
        assert_eq!(artist_key("YOASOBI, Ikura"), "yoasobi");
        assert_eq!(artist_key("  Aimer "), "aimer");
        assert_eq!(artist_key(""), "");
        assert_eq!(title_key("Idol (Official Video) [4K]"), "idol");
        assert_eq!(title_key("Idol  feat. X"), "idol");
    }

    #[test]
    fn insert_random_keeps_played_part() {
        let mut v: Vec<u32> = (0..10).collect();
        insert_random(&mut v, 3, vec![100, 101, 102], &mut Rng::new(7));
        assert_eq!(&v[..4], &[0, 1, 2, 3]);
        assert_eq!(v.len(), 13);
        let mut e: Vec<u32> = vec![];
        insert_random(&mut e, 0, vec![1], &mut Rng::new(1));
        assert_eq!(e, vec![1]);
    }
}
