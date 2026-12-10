//! Smart playlists the user builds from rules ("genre is Rock and year after 1990, most played first, 50 songs"),
//! plus the genre and decade lists of the Genres page. Rule ids for `Store::smart`: `custom:<id>`, `genre:<name>`,
//! `decade:<1990>`. Desktop only: the phone shows the built-in smart playlists.
use crate::store::Library;
use crate::{now_ms, Track};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SmartList {
    pub id: String,
    pub name: String,
    /// true: a song needs any one rule; false: all of them
    pub any: bool,
    pub rules: Vec<Rule>,
    /// one of SORTS
    pub sort: String,
    /// 0 — no limit
    pub limit: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    /// one of FIELDS
    pub field: String,
    /// one of the field's ops (`ops_for`)
    pub op: String,
    pub value: String,
}

/// (field, Russian name, kind): "text", "num", "bool"
pub const FIELDS: &[(&str, &str, &str)] = &[
    ("title", "Название", "text"), ("artist", "Исполнитель", "text"), ("album", "Альбом", "text"), ("genre", "Жанр", "text"),
    ("year", "Год", "num"), ("plays", "Прослушиваний", "num"), ("added", "Добавлено, дней назад", "num"),
    ("played", "Не играло, дней", "num"), ("duration", "Длина, минут", "num"), ("bpm", "Темп, BPM", "num"), ("key", "Тональность (Camelot)", "text"), ("liked", "В любимом", "bool"), ("source", "Откуда", "text"),
];

/// (op, Russian label) for a field kind.
pub fn ops_for(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "num" => &[("gt", "больше"), ("lt", "меньше"), ("eq", "равно")],
        "bool" => &[("yes", "да"), ("no", "нет")],
        _ => &[("has", "содержит"), ("not", "не содержит"), ("is", "равно"), ("starts", "начинается с")],
    }
}

pub fn kind_of(field: &str) -> &'static str { FIELDS.iter().find(|f| f.0 == field).map(|f| f.2).unwrap_or("text") }

/// (sort, Russian label)
pub const SORTS: &[(&str, &str)] = &[("random", "Вперемешку"), ("added", "Новые сначала"), ("plays", "Самые слушаемые"), ("played", "Давно не играло"),
    ("artist", "По исполнителю"), ("title", "По названию"), ("year", "По году")];

impl SmartList {
    pub fn new(id: String, name: String) -> Self {
        Self { id, name, any: false, rules: vec![Rule { field: "genre".into(), op: "has".into(), value: String::new() }], sort: "added".into(), limit: 0 }
    }
}

const DAY: f64 = 86_400_000.0;

fn source(t: &Track) -> &str {
    match t.kind.as_str() { "local" => "local file", "youtube" => "youtube", "subsonic" => "server", other => other }
}

fn matches(r: &Rule, t: &Track, lib: &Library, last: &HashMap<&str, u64>, now: u64) -> bool {
    let low = |s: &str| s.to_lowercase();
    let v = low(r.value.trim());
    let text = |s: &str| {
        let s = low(s);
        match r.op.as_str() { "not" => !s.contains(&v), "is" => s == v, "starts" => s.starts_with(&v), _ => s.contains(&v) }
    };
    let num = |x: f64| {
        let Ok(n) = v.replace(',', ".").parse::<f64>() else { return false };
        match r.op.as_str() { "lt" => x < n, "eq" => (x - n).abs() < 0.5, _ => x > n }
    };
    match r.field.as_str() {
        "title" => text(&t.title),
        "artist" => text(&t.artist),
        "album" => text(&t.album),
        "genre" => text(&t.genre),
        "source" => text(source(t)),
        "year" => t.year > 0 && num(t.year as f64),
        "plays" => num(lib.plays.get(&t.id).copied().unwrap_or(0) as f64),
        "added" => num((now.saturating_sub(t.added_at)) as f64 / DAY),
        // never played counts as "a very long time"
        "played" => num(last.get(t.id.as_str()).map(|at| now.saturating_sub(*at) as f64 / DAY).unwrap_or(1e9)),
        "duration" => t.duration > 0.0 && num(t.duration / 60.0),
        // tempo and key are known once Wavy analysed the song (Auto-DJ)
        "bpm" => lib.analysis.get(&t.id).is_some_and(|a| a.bpm > 0.0 && num(a.bpm as f64)),
        "key" => lib.analysis.get(&t.id).is_some_and(|a| !a.key.is_empty() && text(&a.key)),
        "liked" => lib.liked.contains(&t.id) == (r.op != "no"),
        _ => true,
    }
}

/// The songs of a user's smart playlist, in its order. Anime episodes, podcasts and radio stay out.
pub fn eval(list: &SmartList, lib: &Library) -> Vec<String> {
    let now = now_ms();
    let mut last: HashMap<&str, u64> = HashMap::new();
    for (id, at) in &lib.history { let e = last.entry(id.as_str()).or_default(); *e = (*e).max(*at); }
    // an empty value means the rule isn't filled in yet: it doesn't filter
    let rules: Vec<&Rule> = list.rules.iter().filter(|r| !r.value.trim().is_empty() || kind_of(&r.field) == "bool").collect();
    let mut v: Vec<&Track> = lib.tracks.values().filter(|t| t.is_music() && t.kind != "radio" && t.kind != "podcast").filter(|t| {
        if rules.is_empty() { return true; }
        if list.any { rules.iter().any(|r| matches(r, t, lib, &last, now)) } else { rules.iter().all(|r| matches(r, t, lib, &last, now)) }
    }).collect();
    let plays = |t: &Track| lib.plays.get(&t.id).copied().unwrap_or(0);
    let lw = |s: &str| s.to_lowercase();
    match list.sort.as_str() {
        "random" => {
            // a new order every day, stable within the day (the list doesn't jump while you look at it)
            let day = now / 86_400_000;
            v.sort_by_key(|t| crate::sha16(format!("{day}{}", t.id).as_bytes()));
        }
        "plays" => v.sort_by(|a, b| plays(b).cmp(&plays(a)).then(a.title.cmp(&b.title))),
        "played" => v.sort_by_key(|t| last.get(t.id.as_str()).copied().unwrap_or(0)),
        "artist" => v.sort_by(|a, b| lw(&a.artist).cmp(&lw(&b.artist)).then(lw(&a.album).cmp(&lw(&b.album))).then(a.path.cmp(&b.path)).then(a.offset.total_cmp(&b.offset)).then(a.title.cmp(&b.title))),
        "title" => v.sort_by_key(|t| lw(&t.title)),
        "year" => v.sort_by(|a, b| b.year.cmp(&a.year).then(lw(&a.artist).cmp(&lw(&b.artist)))),
        _ => v.sort_by(|a, b| b.added_at.cmp(&a.added_at)),
    }
    if list.limit > 0 { v.truncate(list.limit as usize); }
    v.into_iter().map(|t| t.id.clone()).collect()
}

/// Genres in the library with their song counts, most songs first.
pub fn genres(lib: &Library) -> Vec<(String, usize)> {
    let mut m: HashMap<String, (String, usize)> = HashMap::new();
    for t in lib.tracks.values().filter(|t| t.is_music() && !t.genre.trim().is_empty()) {
        let e = m.entry(t.genre.trim().to_lowercase()).or_insert_with(|| (t.genre.trim().to_string(), 0));
        e.1 += 1;
    }
    let mut v: Vec<(String, usize)> = m.into_values().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

/// Decades (1970, 1980…) with song counts, newest first.
pub fn decades(lib: &Library) -> Vec<(u32, usize)> {
    let mut m: HashMap<u32, usize> = HashMap::new();
    for t in lib.tracks.values().filter(|t| t.is_music() && t.year >= 1900) { *m.entry(t.year / 10 * 10).or_default() += 1; }
    let mut v: Vec<(u32, usize)> = m.into_iter().collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v
}

/// Songs of a genre or a decade (by artist, album, file order).
pub fn by_tag(lib: &Library, rule: &str) -> Vec<String> {
    let lw = |s: &str| s.trim().to_lowercase();
    let mut v: Vec<&Track> = lib.tracks.values().filter(|t| t.is_music()).filter(|t| match rule.split_once(':') {
        Some(("genre", g)) => lw(&t.genre) == lw(g),
        Some(("decade", d)) => d.parse::<u32>().is_ok_and(|d| t.year >= d && t.year < d + 10),
        _ => false,
    }).collect();
    v.sort_by(|a, b| lw(&a.artist).cmp(&lw(&b.artist)).then(lw(&a.album).cmp(&lw(&b.album))).then(a.path.cmp(&b.path)).then(a.offset.total_cmp(&b.offset)).then(a.title.cmp(&b.title)));
    v.into_iter().map(|t| t.id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> Library {
        let mut l = Library::default();
        let now = now_ms();
        for (id, artist, genre, year, dur, days_ago) in [("a", "Kino", "Rock", 1988, 240.0, 1.0), ("b", "Kino", "Rock", 1990, 300.0, 40.0), ("c", "LiSA", "J-Pop", 2019, 200.0, 3.0), ("d", "Daft Punk", "House", 2001, 600.0, 10.0)] {
            let t: Track = serde_json::from_value(serde_json::json!({"id": id, "type": "local", "title": format!("Song {id}"), "artist": artist, "genre": genre, "year": year, "duration": dur, "addedAt": now - (days_ago * DAY) as u64})).unwrap();
            l.tracks.insert(id.into(), t);
        }
        l.plays.insert("b".into(), 5);
        l.plays.insert("c".into(), 9);
        l.liked.push("d".into());
        l.history.push(("c".into(), now));
        l
    }

    fn list(any: bool, rules: &[(&str, &str, &str)], sort: &str, limit: u32) -> SmartList {
        SmartList { id: "x".into(), name: "x".into(), any, rules: rules.iter().map(|(f, o, v)| Rule { field: f.to_string(), op: o.to_string(), value: v.to_string() }).collect(), sort: sort.into(), limit }
    }

    #[test]
    fn rules_filter_and_sort() {
        let l = lib();
        assert_eq!(eval(&list(false, &[("genre", "is", "rock")], "added", 0), &l), vec!["a", "b"]);
        assert_eq!(eval(&list(false, &[("genre", "is", "rock"), ("year", "gt", "1989")], "added", 0), &l), vec!["b"]);
        assert_eq!(eval(&list(true, &[("artist", "starts", "daft"), ("plays", "gt", "8")], "plays", 0), &l), vec!["c", "d"]);
        assert_eq!(eval(&list(false, &[("liked", "yes", "")], "added", 0), &l), vec!["d"]);
        assert_eq!(eval(&list(false, &[("duration", "gt", "5")], "added", 0), &l), vec!["d"]);
        assert_eq!(eval(&list(false, &[("added", "lt", "5")], "added", 0), &l), vec!["a", "c"]);
        // never played counts as long ago; played today doesn't
        assert_eq!(eval(&list(false, &[("played", "gt", "30")], "title", 0), &l), vec!["a", "b", "d"]);
        assert_eq!(eval(&list(false, &[("artist", "not", "kino")], "year", 0), &l), vec!["c", "d"]);
        // an empty value doesn't filter yet; the limit cuts
        assert_eq!(eval(&list(false, &[("genre", "has", "")], "plays", 2), &l), vec!["c", "b"]);
        assert_eq!(eval(&list(false, &[], "random", 0), &l).len(), 4);
    }

    #[test]
    fn genres_and_decades() {
        let l = lib();
        assert_eq!(genres(&l)[0], ("Rock".to_string(), 2));
        assert_eq!(decades(&l), vec![(2010, 1), (2000, 1), (1990, 1), (1980, 1)]);
        assert_eq!(by_tag(&l, "genre:ROCK"), vec!["a", "b"]);
        assert_eq!(by_tag(&l, "decade:1980"), vec!["a"]);
        assert!(by_tag(&l, "nonsense").is_empty());
    }
}
