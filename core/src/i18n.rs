//! Interface language. Russian and English live in the code side by side:
//! `l!("Настройки", "Settings")`, and for strings with arguments `lf!("Добавлено {n}", "Added {n}")`
//! (like `format!`). Every other language is a catalog `core/assets/i18n/<code>.json` that maps the
//! English text to its translation (`scripts/i18n.py` lists what a catalog lacks); a text a catalog
//! doesn't have shows in English. The Android app reads the same catalogs.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

/// Languages offered in settings: (code, name, catalog). Russian and English have no catalog.
pub const LANGS: &[(&str, &str, &str)] = &[
    ("en", "English", ""),
    ("ru", "Русский", ""),
    ("uk", "Українська", include_str!("../assets/i18n/uk.json")),
    ("es", "Español", include_str!("../assets/i18n/es.json")),
    ("de", "Deutsch", include_str!("../assets/i18n/de.json")),
    ("ja", "日本語", include_str!("../assets/i18n/ja.json")),
];

const RU: u8 = 0;
const EN: u8 = 1;
/// RU, EN, or 2 + the index in `LANGS` of a catalog language.
static LANG: AtomicU8 = AtomicU8::new(RU);

/// The interface isn't Russian (English, or a language from a catalog). Content that exists
/// only in Russian and English (help pages, anime titles, the overlay) picks English then.
pub fn en() -> bool { LANG.load(Ordering::Relaxed) != RU }

/// Code of the current language ("ru", "en", "de"…).
pub fn code() -> &'static str {
    match LANG.load(Ordering::Relaxed) { RU => "ru", EN => "en", i => LANGS[i as usize - 2].0 }
}

/// "ru" is Russian, a catalog language's code is that language, anything else (including an
/// empty setting) is English. Before `set` runs (unit tests) the language is Russian, so tests can assert Russian text.
pub fn set(lang: &str) {
    let v = match lang {
        "ru" => RU,
        _ => LANGS.iter().position(|l| l.0 == lang && !l.2.is_empty()).map_or(EN, |i| i as u8 + 2),
    };
    LANG.store(v, Ordering::Relaxed);
}

/// The catalog of a language: English text → translation. Parsed once, on first use.
fn catalog(i: usize) -> &'static HashMap<String, String> {
    static CATS: [OnceLock<HashMap<String, String>>; 8] = [const { OnceLock::new() }; 8];
    CATS[i].get_or_init(|| serde_json::from_str(LANGS[i].2).unwrap_or_default())
}

fn current() -> Option<&'static HashMap<String, String>> {
    match LANG.load(Ordering::Relaxed) { RU | EN => None, i => Some(catalog(i as usize - 2)) }
}

/// What `l!` returns.
#[doc(hidden)]
pub fn pick(ru: &'static str, en: &'static str) -> &'static str {
    match LANG.load(Ordering::Relaxed) {
        RU => ru,
        EN => en,
        _ => current().and_then(|c| c.get(en)).map_or(en, |s| s.as_str()),
    }
}

/// String in the current language.
#[macro_export]
macro_rules! l {
    ($ru:literal, $en:literal) => { $crate::i18n::pick($ru, $en) };
}

/// `format!` in the current language.
#[macro_export]
macro_rules! lf {
    ($ru:literal, $en:literal $(, $a:expr)* $(,)?) => {
        match $crate::i18n::kind() {
            0 => format!($ru $(, $a)*),
            1 => format!($en $(, $a)*),
            _ => $crate::i18n::translate_formatted($en, format!($en $(, $a)*)),
        }
    };
}

/// 0 Russian, 1 English, 2 a catalog language (for `lf!`).
#[doc(hidden)]
pub fn kind() -> u8 { LANG.load(Ordering::Relaxed).min(2) }

/// A piece of a `format!` template: literal text, or a `{…}` placeholder (its text as written).
#[derive(Debug, PartialEq)]
enum Piece<'a> { Text(String), Hole(&'a str) }

fn pieces(t: &str) -> Option<Vec<Piece<'_>>> {
    let (mut out, mut text, mut i) = (Vec::new(), String::new(), 0);
    let b = t.as_bytes();
    while i < b.len() {
        if t[i..].starts_with("{{") { text.push('{'); i += 2; continue; }
        if t[i..].starts_with("}}") { text.push('}'); i += 2; continue; }
        if b[i] == b'{' {
            let end = i + t[i..].find('}')?;
            out.push(Piece::Text(std::mem::take(&mut text)));
            out.push(Piece::Hole(&t[i..=end]));
            i = end + 1;
            continue;
        }
        let c = t[i..].chars().next()?;
        text.push(c);
        i += c.len_utf8();
    }
    out.push(Piece::Text(text));
    Some(out)
}

/// The values of a template's placeholders in a string formatted from it, in order:
/// "Added {n} of {m}" + "Added 3 of 5" → ["3", "5"]. None if the string doesn't fit,
/// or two placeholders touch (where one ends is unknown).
fn fill_values(tpl: &[Piece], s: &str) -> Option<Vec<String>> {
    let mut vals = Vec::new();
    let mut rest = s;
    let mut it = tpl.iter().peekable();
    while let Some(p) = it.next() {
        match p {
            Piece::Text(t) => rest = rest.strip_prefix(t.as_str())?,
            Piece::Hole(_) => {
                let next = match it.peek() { Some(Piece::Text(t)) => t.as_str(), _ => return None };
                // the last placeholder takes up to the final text; others up to the next text's first occurrence
                let last = !it.clone().skip(1).any(|p| matches!(p, Piece::Hole(_)));
                let at = if next.is_empty() { if last { rest.len() } else { return None } }
                    else if last { rest.strip_suffix(next).map(|r| r.len())? }
                    else { rest.find(next)? };
                vals.push(rest[..at].to_string());
                rest = &rest[at..];
            }
        }
    }
    rest.is_empty().then_some(vals)
}

/// Put values into a translated template. Each placeholder of the translation takes the value of
/// the same placeholder in the English one; repeated ones (`{}` twice) go in order.
fn refill(en: &[Piece], vals: &[String], tr: &[Piece]) -> Option<String> {
    let mut used = vec![false; vals.len()];
    let holes: Vec<&str> = en.iter().filter_map(|p| if let Piece::Hole(h) = p { Some(*h) } else { None }).collect();
    let mut out = String::new();
    for p in tr {
        match p {
            Piece::Text(t) => out.push_str(t),
            Piece::Hole(h) => {
                let i = holes.iter().enumerate().position(|(i, x)| x == h && !used[i])
                    .or_else(|| holes.iter().position(|x| x == h))?;
                used[i] = true;
                out.push_str(&vals[i]);
            }
        }
    }
    Some(out)
}

/// What `lf!` returns in a catalog language: `formatted` is the English template `en` filled in.
#[doc(hidden)]
pub fn translate_formatted(en: &str, formatted: String) -> String {
    let Some(tr) = current().and_then(|c| c.get(en)) else { return formatted };
    let (Some(a), Some(b)) = (pieces(en), pieces(tr)) else { return formatted };
    fill_values(&a, &formatted).and_then(|v| refill(&a, &v, &b)).unwrap_or(formatted)
}

/// Translation of strings from constant tables (EQ presets, hotkeys, smart playlists),
/// where `l!` doesn't work because it isn't const.
pub fn tr(ru: &str) -> &str {
    match LANG.load(Ordering::Relaxed) {
        RU => ru,
        EN => tr_en(ru),
        _ => { let en = tr_en(ru); current().and_then(|c| c.get(en)).map_or(en, |s| s.as_str()) }
    }
}

fn tr_en(ru: &str) -> &str {
    match ru {
        "Ровно" => "Flat",
        // smart playlist rules (core/src/rules.rs)
        "Название" => "Title",
        "Исполнитель" => "Artist",
        "Альбом" => "Album",
        "Жанр" => "Genre",
        "Год" => "Year",
        "Прослушиваний" => "Plays",
        "Добавлено, дней назад" => "Added, days ago",
        "Не играло, дней" => "Not played for, days",
        "Длина, минут" => "Length, minutes",
        "Темп, BPM" => "Tempo, BPM",
        "Тональность (Camelot)" => "Key (Camelot)",
        "В любимом" => "Liked",
        "Откуда" => "Source",
        "больше" => "more than",
        "меньше" => "less than",
        "равно" => "is",
        "да" => "yes",
        "нет" => "no",
        "содержит" => "contains",
        "не содержит" => "doesn't contain",
        "начинается с" => "starts with",
        "Вперемешку" => "Shuffled",
        "Новые сначала" => "Newest first",
        "Самые слушаемые" => "Most played",
        "Давно не играло" => "Longest unplayed",
        "По исполнителю" => "By artist",
        "По названию" => "By title",
        "По году" => "By year",
        // moods and genres on the "For you" tab (core/src/recs.rs)
        "Расслабиться" => "Relax",
        "Энергия" => "Energize",
        "Тренировка" => "Workout",
        "Хорошее настроение" => "Feel good",
        "Фокус" => "Focus",
        "Вечеринка" => "Party",
        "Грусть" => "Sad",
        "Романтика" => "Romance",
        "Сон" => "Sleep",
        "Дорога" => "Commute",
        "Поп" => "Pop",
        "Хип-хоп" => "Hip-hop",
        "Джаз" => "Jazz",
        "Классика" => "Classical",
        "Метал" => "Metal",
        "Лоу-фай" => "Lo-fi",
        "Аниме" => "Anime",
        // interface themes (native/src/theme.rs)
        "Тёмная" => "Dark",
        "Чёрная (AMOLED)" => "Black (AMOLED)",
        "Светлая" => "Light",
        "Океан" => "Ocean",
        "Сакура" => "Sakura",
        "Лес" => "Forest",
        "Янтарь" => "Amber",
        "Сумерки" => "Twilight",
        "Неон" => "Neon",
        "Храм" => "Shrine",
        "Меха" => "Mecha",
        "Пастель" => "Pastel",
        "Бас" => "Bass",
        "Вокал" => "Vocal",
        "Электроника" => "Electronic",
        "Рок" => "Rock",
        "Мягче верхи" => "Softer highs",
        "Наушники-затычки" => "Earbuds",
        "Пауза / играть" => "Pause / play",
        "Следующий трек" => "Next track",
        "Предыдущий трек" => "Previous track",
        "Громче" => "Volume up",
        "Тише" => "Volume down",
        "Лайк текущему" => "Like the current track",
        "Пропустить опенинг (+85 с)" => "Skip the opening (+85 s)",
        "Мини-плеер" => "Mini player",
        "Оверлей поверх игры" => "Overlay over the game",
        "Закрепить / двигать оверлей" => "Lock / move the overlay",
        "Топ недели" => "Top of the week",
        "Чаще всего за 7 дней" => "Most played in 7 days",
        "Топ месяца" => "Top of the month",
        "Чаще всего за 30 дней" => "Most played in 30 days",
        "На повторе" => "On repeat",
        "Самое слушаемое за всё время" => "Most played of all time",
        "Забытое любимое" => "Forgotten favorites",
        "Лайкнутое, что не играло больше месяца" => "Liked, but not played for over a month",
        "Свежее" => "Fresh",
        "Добавлено за две недели, ещё не слушал" => "Added in the last two weeks, not played yet",
        "Ни разу не слушал" => "Never played",
        "Всё, что ещё ни разу не играло" => "Everything that has never been played",
        // stored in the library when importing files without tags
        "Неизвестный исполнитель" => "Unknown artist",
        _ => ru,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The language is global and tests run in parallel (and check Russian text), so it isn't switched here;
    // English is checked with a screenshot of the interface.
    #[test]
    fn russian_by_default() {
        let n = 2;
        assert_eq!(l!("Настройки", "Settings"), "Настройки");
        assert_eq!(lf!("Добавлено {n}", "Added {n}"), "Добавлено 2");
        assert_eq!(super::tr("Бас"), "Бас");
    }

    fn redo(en: &str, formatted: &str, tr: &str) -> Option<String> {
        let a = pieces(en)?;
        refill(&a, &fill_values(&a, formatted)?, &pieces(tr)?)
    }

    #[test]
    fn translated_templates() {
        assert_eq!(redo("Added {n} of {m}", "Added 3 of 5", "{m} の {n} 件を追加").unwrap(), "5 の 3 件を追加");
        assert_eq!(redo("“{}” and “{}”", "“a” and “b”", "„{}“ und „{}“").unwrap(), "„a“ und „b“");
        assert_eq!(redo("{} file(s)", "12 file(s)", "{} Datei(en)").unwrap(), "12 Datei(en)");
        assert_eq!(redo("Saved: {}", "Saved: a: b", "Gespeichert: {}").unwrap(), "Gespeichert: a: b");
        assert_eq!(redo("{{x}} {n:.1} s", "{x} 2.5 s", "{{x}} {n:.1} с").unwrap(), "{x} 2.5 с");
        assert_eq!(redo("{a} - {b}", "x - y - z", "{b} / {a}").unwrap(), "y - z / x");
        // touching placeholders or a string that doesn't fit: no translation (English stays)
        assert!(redo("{a}{b}", "xy", "{b}{a}").is_none());
        assert!(redo("Added {n}", "Removed 3", "Hinzugefügt {n}").is_none());
    }

    /// Rust string literal at s[i..] → (text, end).
    fn rust_lit(s: &str, i: usize) -> (String, usize) {
        let b = s.as_bytes();
        if b[i] == b'r' {
            let mut j = i + 1;
            while b[j] == b'#' { j += 1; }
            let close = format!("\"{}", "#".repeat(j - i - 1));
            let end = j + 1 + s[j + 1..].find(&close).unwrap();
            return (s[j + 1..end].to_string(), end + close.len());
        }
        assert_eq!(b[i], b'"');
        let (mut out, mut j) = (String::new(), i + 1);
        loop {
            let c = s[j..].chars().next().unwrap();
            match c {
                '"' => return (out, j + 1),
                '\\' => {
                    let n = b[j + 1] as char;
                    j += 2;
                    match n {
                        'n' => out.push('\n'), 't' => out.push('\t'), 'r' => out.push('\r'), '0' => out.push('\0'),
                        'x' => { out.push(u8::from_str_radix(&s[j..j + 2], 16).unwrap() as char); j += 2; }
                        'u' => { let k = j + s[j..].find('}').unwrap(); out.push(char::from_u32(u32::from_str_radix(&s[j + 1..k], 16).unwrap()).unwrap()); j = k + 1; }
                        '\n' | '\r' => { while matches!(b[j], b' ' | b'\t' | b'\n' | b'\r') { j += 1; } }
                        c => out.push(c),
                    }
                }
                c => { out.push(c); j += c.len_utf8(); }
            }
        }
    }

    /// Kotlin "…" literal; `$x`/`${expr}` become `{x}`/`{expr}` (the catalog's form).
    fn kotlin_lit(s: &str, i: usize) -> (String, usize) {
        let b = s.as_bytes();
        let (mut out, mut j) = (String::new(), i + 1);
        loop {
            let c = s[j..].chars().next().unwrap();
            match c {
                '"' => return (out, j + 1),
                '\\' => {
                    let n = b[j + 1] as char;
                    if n == 'u' { out.push(char::from_u32(u32::from_str_radix(&s[j + 2..j + 6], 16).unwrap()).unwrap()); j += 6; continue; }
                    out.push(match n { 'n' => '\n', 't' => '\t', 'r' => '\r', c => c });
                    j += 2;
                }
                '$' if b[j + 1] == b'{' => {
                    let (mut depth, mut k) = (1, j + 2);
                    while depth > 0 { if b[k] == b'{' { depth += 1 } else if b[k] == b'}' { depth -= 1 } k += 1; }
                    out.push('{'); out.push_str(&s[j + 2..k - 1]); out.push('}');
                    j = k;
                }
                '$' if (b[j + 1] as char).is_ascii_alphabetic() || b[j + 1] == b'_' => {
                    let k = j + 1 + s[j + 1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap();
                    out.push('{'); out.push_str(&s[j + 1..k]); out.push('}');
                    j = k;
                }
                c => { out.push(c); j += c.len_utf8(); }
            }
        }
    }

    fn skip_ws(s: &str, mut i: usize) -> usize { while s.as_bytes()[i].is_ascii_whitespace() { i += 1; } i }

    fn walk(dir: &std::path::Path, ext: &str, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { walk(&p, ext, out) } else if p.extension().is_some_and(|x| x == ext) { out.push(p) }
        }
    }

    /// Every English text of both apps, with whether it is a template (`lf!`, a Kotlin "$x" string).
    /// The same scan as `scripts/i18n.py`.
    fn english_texts() -> HashMap<String, bool> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut found = HashMap::new();
        let mut rs = Vec::new();
        walk(&root.join("core/src"), "rs", &mut rs);
        walk(&root.join("native/src"), "rs", &mut rs);
        for p in rs {
            if p.ends_with("i18n.rs") { continue; }
            let s = std::fs::read_to_string(&p).unwrap();
            let calls = s.match_indices("l!(").map(|(at, _)| (at, false)).chain(s.match_indices("lf!(").map(|(at, _)| (at, true)));
            for (at, fmt) in calls {
                if at > 0 && { let c = s.as_bytes()[at - 1]; c.is_ascii_alphanumeric() || c == b'_' } { continue; }
                let i = skip_ws(&s, at + if fmt { 4 } else { 3 });
                if !matches!(s.as_bytes()[i], b'"' | b'r') { continue; }
                let (_, i) = rust_lit(&s, i);
                let i = skip_ws(&s, i);
                assert_eq!(s.as_bytes()[i], b',', "{}: {}", p.display(), &s[at..(at + 80).min(s.len())]);
                let (en, _) = rust_lit(&s, skip_ws(&s, i + 1));
                found.entry(en).or_insert(fmt);
            }
        }
        let me = std::fs::read_to_string(root.join("core/src/i18n.rs")).unwrap();
        let table = &me[me.find("fn tr_en(").unwrap()..me.find("#[cfg(test)]").unwrap()];
        for (at, _) in table.match_indices("\" => ") {
            let (en, _) = rust_lit(table, at + 5);
            found.entry(en).or_insert(false);
        }
        let mut kt = Vec::new();
        walk(&root.join("android/app/src/main/java"), "kt", &mut kt);
        for p in kt {
            let s = std::fs::read_to_string(&p).unwrap();
            for (at, _) in s.match_indices("L(\"") {
                if at > 0 && { let c = s.as_bytes()[at - 1]; c.is_ascii_alphanumeric() || c == b'_' } { continue; }
                let (_, i) = kotlin_lit(&s, at + 2);
                let i = skip_ws(&s, i);
                assert_eq!(s.as_bytes()[i], b',', "{}", p.display());
                let i = skip_ws(&s, i + 1);
                if s.as_bytes()[i] != b'"' { continue; }
                let (en, _) = kotlin_lit(&s, i);
                let tpl = pieces(&en).is_some_and(|p| p.iter().any(|x| matches!(x, Piece::Hole(_))));
                found.entry(en).or_insert(tpl);
            }
            // ("ру" to "en") pairs that reach L() through a variable (theme names, EQ presets)
            for (at, _) in s.match_indices("\" to \"") {
                let Some(start) = s[..at].rfind('"') else { continue };
                let (ru, end) = kotlin_lit(&s, start);
                if end != at + 1 || !ru.chars().any(|c| ('а'..='я').contains(&c.to_lowercase().next().unwrap())) { continue; }
                let (en, _) = kotlin_lit(&s, at + 5);
                found.entry(en).or_insert(false);
            }
        }
        found
    }

    fn holes(t: &str) -> Vec<String> {
        let mut h: Vec<String> = pieces(t).unwrap_or_default().into_iter().filter_map(|p| if let Piece::Hole(h) = p { Some(h.to_string()) } else { None }).collect();
        h.sort();
        h
    }

    /// Every text of the interface is in every catalog, with the same placeholders, and nothing stale is left.
    /// To fill a catalog: `python3 scripts/i18n.py missing <code>`.
    #[test]
    fn catalogs_complete() {
        let texts = english_texts();
        assert!(texts.len() > 1000, "the scan found only {} texts", texts.len());
        let mut errors = Vec::new();
        for (i, (code, ..)) in LANGS.iter().enumerate().filter(|l| !l.1 .2.is_empty()) {
            let cat = catalog(i);
            for (en, &tpl) in &texts {
                match cat.get(en) {
                    None => errors.push(format!("{code}: missing {en:?}")),
                    Some(t) if tpl && holes(t) != holes(en) => errors.push(format!("{code}: placeholders differ in {en:?} → {t:?}")),
                    _ => {}
                }
            }
            for en in cat.keys().filter(|e| !texts.contains_key(*e)) { errors.push(format!("{code}: unused {en:?}")); }
        }
        errors.sort();
        assert!(errors.is_empty(), "{} problems (python3 scripts/i18n.py check):\n{}", errors.len(), errors.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
    }
}
