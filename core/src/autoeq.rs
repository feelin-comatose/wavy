//! Headphone correction from the AutoEq project (github.com/jaakkopasanen/AutoEq, MIT):
//! measured frequency responses of thousands of headphones turned into equalizer settings.
//! Its "ParametricEQ" profiles (peaking and shelf filters) load into the parametric equalizer, leaving the
//! 10-band one free for taste; "FixedBandEQ" (exactly Wavy's 10 bands) is the fallback for models without one.
//! The same `Filter: ON PK Fc … Gain … Q …` text is EqualizerAPO's format, used for importing and exporting. The list of headphones (results/INDEX.md, ~0.9 MB) is downloaded
//! on first use and cached in data_dir; profiles are a few hundred bytes and fetched when picked.
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Wavy's equalizer bands (the same as `native/src/fx.rs`), Hz.
pub const BANDS: [f32; 10] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
/// Filter width of AutoEq's fixed-band profiles; the equalizer uses it while a correction is loaded.
pub const Q: f32 = 1.41;

const BASE: &str = "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results";
const CACHE: &str = "autoeq-index.md";
/// The cached list is refreshed after this long (new headphones appear in AutoEq every few weeks).
const MAX_AGE: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);

/// One measured headphone in the AutoEq index.
#[derive(Clone, Debug, PartialEq)]
pub struct Headphone {
    pub name: String,
    /// Who measured it, e.g. "oratory1990" or "crinacle on 711".
    pub source: String,
    /// Folder under results/, percent-encoded as in the index.
    path: String,
}

impl Headphone {
    fn url(&self, kind: &str) -> String {
        let last = self.path.rsplit('/').next().unwrap_or_default();
        format!("{BASE}/{}/{last}%20{kind}.txt", self.path)
    }
    fn profile_url(&self) -> String { self.url("FixedBandEQ") }
}

/// A loaded correction: the preamp (≤ 0) and either parametric `filters` or (fallback) 10 band gains in dB.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub preamp: f32,
    pub bands: [f32; 10],
    pub filters: Vec<Filter>,
}

/// Filter shapes: peaking, low shelf, high shelf.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { #[default] Pk, Ls, Hs }

/// One filter of the parametric equalizer (`Settings.hifi.peq`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub on: bool,
    pub kind: Kind,
    /// centre (shelves: corner) frequency, Hz
    pub freq: f32,
    /// dB
    pub gain: f32,
    pub q: f32,
}

impl Default for Filter {
    fn default() -> Self { Self { on: true, kind: Kind::Pk, freq: 1000.0, gain: 0.0, q: 1.0 } }
}

/// EqualizerAPO / AutoEq "ParametricEQ" text → (preamp, filters). Peaking (PK, PEQ) and shelves (LS/LSC/LSQ, HS/HSC/HSQ);
/// shelves without a Q get 0.71. Other lines and filter types are skipped. None when there's no filter at all.
pub fn parse_parametric(text: &str) -> Option<(f32, Vec<Filter>)> {
    let mut preamp = 0.0;
    let mut out = Vec::new();
    let num_after = |words: &[&str], key: &str| words.iter().position(|w| w.eq_ignore_ascii_case(key)).and_then(|i| words.get(i + 1)).and_then(|v| v.parse::<f32>().ok());
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("Preamp:") { preamp = crate::local::parse_gain(v).unwrap_or(0.0); continue; }
        let words: Vec<&str> = line.split_whitespace().collect();
        if !words.first().is_some_and(|w| w.eq_ignore_ascii_case("filter") || w.to_ascii_lowercase().starts_with("filter")) { continue; }
        let on = !words.iter().any(|w| w.eq_ignore_ascii_case("off"));
        let kind = match words.iter().find_map(|w| match w.to_ascii_uppercase().as_str() {
            "PK" | "PEQ" => Some(Kind::Pk), "LS" | "LSC" | "LSQ" => Some(Kind::Ls), "HS" | "HSC" | "HSQ" => Some(Kind::Hs), _ => None,
        }) { Some(k) => k, None => continue };
        let (Some(freq), Some(gain)) = (num_after(&words, "Fc"), num_after(&words, "Gain")) else { continue };
        if !(freq > 0.0) { continue; }
        let q = num_after(&words, "Q").filter(|q| *q > 0.0).unwrap_or(if kind == Kind::Pk { 1.0 } else { 0.71 });
        out.push(Filter { on, kind, freq: freq.clamp(10.0, 24000.0), gain: gain.clamp(-24.0, 24.0), q: q.clamp(0.1, 20.0) });
    }
    (!out.is_empty()).then_some((preamp.clamp(-30.0, 0.0), out))
}

/// The filters as EqualizerAPO text (AutoEq's ParametricEQ format), for saving to a file.
pub fn export_parametric(preamp: f32, filters: &[Filter]) -> String {
    let mut s = format!("Preamp: {preamp:.1} dB\n");
    for (i, f) in filters.iter().enumerate() {
        let k = match f.kind { Kind::Pk => "PK", Kind::Ls => "LSC", Kind::Hs => "HSC" };
        s += &format!("Filter {}: {} {k} Fc {:.0} Hz Gain {:.1} dB Q {:.2}\n", i + 1, if f.on { "ON" } else { "OFF" }, f.freq, f.gain, f.q);
    }
    s
}

/// INDEX.md lines like `- [Sennheiser HD 600](./oratory1990/over-ear/Sennheiser%20HD%20600) by oratory1990`.
pub fn parse_index(text: &str) -> Vec<Headphone> {
    text.lines().filter_map(|l| {
        let rest = l.strip_prefix("- [")?;
        let i = rest.find("](./")?;
        // names can end in ")", so the link ends at the last ") by "
        let j = rest.rfind(") by ")?;
        if j < i + 4 { return None; }
        let (name, path, source) = (&rest[..i], &rest[i + 4..j], rest[j + 5..].trim());
        if name.is_empty() || path.is_empty() || path.contains("..") { return None; }
        Some(Headphone { name: name.to_string(), source: source.to_string(), path: path.to_string() })
    }).collect()
}

/// `Preamp: -7.5 dB` and `Filter 1: ON PK Fc 31 Hz Gain 6.9 dB Q 1.41` lines → a profile.
/// Filters go to the nearest band (on a log scale), so slightly different centre frequencies still land right.
pub fn parse_profile(text: &str) -> Option<Profile> {
    let mut p = Profile { preamp: 0.0, bands: [0.0; 10], filters: Vec::new() };
    let mut any = false;
    let num_after = |words: &[&str], key: &str| words.iter().position(|w| *w == key).and_then(|i| words.get(i + 1)).and_then(|v| v.parse::<f32>().ok());
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if let Some(v) = line.trim().strip_prefix("Preamp:") {
            p.preamp = crate::local::parse_gain(v)?;
            continue;
        }
        if words.first() != Some(&"Filter") || !words.contains(&"ON") || !words.contains(&"PK") { continue; }
        let (Some(fc), Some(gain)) = (num_after(&words, "Fc"), num_after(&words, "Gain")) else { continue };
        if fc <= 0.0 { continue; }
        let band = (0..BANDS.len()).min_by(|a, b| (BANDS[*a].ln() - fc.ln()).abs().total_cmp(&(BANDS[*b].ln() - fc.ln()).abs()))?;
        p.bands[band] = (p.bands[band] + gain).clamp(-12.0, 12.0);
        any = true;
    }
    p.preamp = p.preamp.clamp(-20.0, 0.0);
    any.then_some(p)
}

/// Headphones whose name (or source) contains every word of the query, case-insensitive; up to `limit`.
pub fn search<'a>(list: &'a [Headphone], query: &str, limit: usize) -> Vec<&'a Headphone> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() { return Vec::new(); }
    let mut hits: Vec<&Headphone> = list.iter().filter(|h| {
        let hay = format!("{} {}", h.name, h.source).to_lowercase();
        words.iter().all(|w| hay.contains(w.as_str()))
    }).collect();
    // names that start with the query first, then shorter names (the plain model before its variants)
    let q = words.join(" ");
    hits.sort_by_key(|h| (!h.name.to_lowercase().starts_with(&q), h.name.len()));
    hits.truncate(limit);
    hits
}

fn get(url: &str) -> Result<String, String> {
    match crate::http().get(url).header("User-Agent", "wavy-player").call() {
        Ok(mut r) => r.body_mut().read_to_string().map_err(|e| e.to_string()),
        Err(ureq::Error::StatusCode(404)) => Err(l!("для этой модели нет профиля", "there's no profile for this model").into()),
        Err(e) => Err(lf!("AutoEq недоступен: {e}", "AutoEq is unavailable: {e}")),
    }
}

/// The list of headphones: the cached copy in `dir` while it's fresh, otherwise downloaded again
/// (an old copy is still used when the download fails).
pub fn index(dir: &Path) -> Result<Vec<Headphone>, String> {
    let file = dir.join(CACHE);
    let fresh = std::fs::metadata(&file).ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age < MAX_AGE);
    if fresh {
        if let Ok(text) = std::fs::read_to_string(&file) {
            let list = parse_index(&text);
            if !list.is_empty() { return Ok(list); }
        }
    }
    match get(&format!("{BASE}/INDEX.md")) {
        Ok(text) => {
            let list = parse_index(&text);
            if list.is_empty() { return Err(l!("непонятный список наушников AutoEq", "unexpected AutoEq headphone list").into()); }
            let _ = std::fs::write(&file, &text);
            Ok(list)
        }
        Err(e) => {
            let old = parse_index(&std::fs::read_to_string(&file).unwrap_or_default());
            if old.is_empty() { Err(e) } else { crate::log(&format!("AutoEq: список не обновился ({e}), беру старый")); Ok(old) }
        }
    }
}

/// Download the correction for a headphone: the parametric profile, or the 10-band one for models without it.
pub fn profile(h: &Headphone) -> Result<Profile, String> {
    if let Ok(text) = get(&h.url("ParametricEQ")) {
        if let Some((preamp, filters)) = parse_parametric(&text) { return Ok(Profile { preamp, bands: [0.0; 10], filters }); }
    }
    parse_profile(&get(&h.profile_url())?).ok_or_else(|| l!("профиль AutoEq не разобрался", "couldn't read the AutoEq profile").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str = "# Index\nThis is a list of all equalization profiles.\n\n\
- [Sennheiser HD 600](./oratory1990/over-ear/Sennheiser%20HD%20600) by oratory1990\n\
- [Sennheiser HD 600](./crinacle/GRAS%2043AG-7%20over-ear/Sennheiser%20HD%20600) by crinacle on GRAS 43AG-7\n\
- [Steven Slate Audio VSX (passive plugin inactive))](./oratory1990/over-ear/Steven%20Slate%20Audio%20VSX%20(passive%20plugin%20inactive))) by oratory1990\n\
- [Anker Zolo Liberty+](./Rtings/HMS%20II.3%20in-ear/Anker%20Zolo%20Liberty+) by Rtings on HMS II.3\n\
- [Sennheiser HD 6XX](./oratory1990/over-ear/Sennheiser%20HD%206XX) by oratory1990\n";

    #[test]
    fn index_lines() {
        let l = parse_index(INDEX);
        assert_eq!(l.len(), 5);
        assert_eq!((l[1].name.as_str(), l[1].source.as_str()), ("Sennheiser HD 600", "crinacle on GRAS 43AG-7"));
        assert_eq!(l[2].name, "Steven Slate Audio VSX (passive plugin inactive))");
        assert_eq!(l[0].profile_url(), format!("{BASE}/oratory1990/over-ear/Sennheiser%20HD%20600/Sennheiser%20HD%20600%20FixedBandEQ.txt"));
        assert!(l[2].profile_url().ends_with("/Steven%20Slate%20Audio%20VSX%20(passive%20plugin%20inactive))%20FixedBandEQ.txt"));
        let hits = search(&l, "hd 6", 10);
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].name, "Sennheiser HD 600");
        assert_eq!(search(&l, "hd600 nothing", 10).len(), 0);
        assert_eq!(search(&l, "crinacle 600", 10).len(), 1);
        assert!(search(&l, "  ", 10).is_empty());
    }

    #[test]
    fn parametric_profile() {
        let text = "Preamp: -6.2 dB\nFilter 1: ON LSC Fc 105 Hz Gain 5.5 dB Q 0.70\nFilter 2: ON PK Fc 2532 Hz Gain -3.1 dB Q 2.06\n\
            Filter 3: OFF PK Fc 6000 Hz Gain 2 dB Q 4\nFilter 4: ON HSC Fc 10000 Hz Gain -2.4 dB Q 0.70\nFilter 5: ON LP Fc 18000 Hz\nFilter: ON LS Fc 80 Hz Gain 3 dB\n";
        let (pre, f) = parse_parametric(text).unwrap();
        assert_eq!(pre, -6.2);
        assert_eq!(f.len(), 5);
        assert_eq!(f[0], Filter { on: true, kind: Kind::Ls, freq: 105.0, gain: 5.5, q: 0.7 });
        assert_eq!((f[1].kind, f[1].freq, f[1].gain, f[1].q), (Kind::Pk, 2532.0, -3.1, 2.06));
        assert!(!f[2].on);
        assert_eq!(f[3].kind, Kind::Hs);
        assert_eq!((f[4].kind, f[4].q), (Kind::Ls, 0.71)); // a shelf without a Q
        // saved and read back: the same filters
        let (pre2, f2) = parse_parametric(&export_parametric(pre, &f)).unwrap();
        assert_eq!(pre2, pre);
        assert_eq!(f2, f);
        assert!(parse_parametric("Preamp: -3 dB\n").is_none());
        assert!(Headphone { name: "X".into(), source: "Y".into(), path: "oratory1990/over-ear/X%201".into() }.url("ParametricEQ").ends_with("/X%201/X%201%20ParametricEQ.txt"));
    }

    #[test]
    fn fixed_band_profile() {
        let txt = "Preamp: -7.5 dB\nFilter 1: ON PK Fc 31 Hz Gain 6.9 dB Q 1.41\nFilter 2: ON PK Fc 62 Hz Gain 3.3 dB Q 1.41\n\
Filter 3: ON PK Fc 125 Hz Gain -1.1 dB Q 1.41\nFilter 4: ON PK Fc 250 Hz Gain -1.6 dB Q 1.41\nFilter 5: ON PK Fc 500 Hz Gain 0.6 dB Q 1.41\n\
Filter 6: ON PK Fc 1000 Hz Gain -0.8 dB Q 1.41\nFilter 7: ON PK Fc 2000 Hz Gain 0.1 dB Q 1.41\nFilter 8: ON PK Fc 4000 Hz Gain -1.0 dB Q 1.41\n\
Filter 9: ON PK Fc 8000 Hz Gain 3.9 dB Q 1.41\nFilter 10: ON PK Fc 16000 Hz Gain -6.5 dB Q 1.41\n";
        let p = parse_profile(txt).unwrap();
        assert_eq!(p.preamp, -7.5);
        assert_eq!(p.bands, [6.9, 3.3, -1.1, -1.6, 0.6, -0.8, 0.1, -1.0, 3.9, -6.5]);
        // other centre frequencies go to the nearest band; gains stay within the equalizer's range
        let p = parse_profile("Preamp: -30 dB\nFilter 1: ON PK Fc 16500 Hz Gain 20 dB Q 1.41\nFilter 2: OFF PK Fc 31 Hz Gain 5 dB Q 1.41\nFilter 3: ON LSC Fc 105 Hz Gain 6.5 dB Q 0.70\n").unwrap();
        assert_eq!((p.preamp, p.bands[9], p.bands[0], p.bands[2]), (-20.0, 12.0, 0.0, 0.0));
        assert!(parse_profile("<html>404</html>").is_none());
    }
}
