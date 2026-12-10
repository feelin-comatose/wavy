//! Lyrics: for local files first a .lrc next to the song or lyrics stored in its tags (works offline),
//! otherwise LRCLIB (open database, no key): synced (line by line with timestamps) or plain.
//! LRCLIB responses are cached on disk — the second time works offline.
use crate::Track;
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lyrics {
    /// timed lines (seconds); empty — no synced lyrics
    pub synced: Vec<(f64, String)>,
    pub plain: String,
    pub instrumental: bool,
}

impl Lyrics {
    pub fn is_empty(&self) -> bool { self.synced.is_empty() && self.plain.trim().is_empty() && !self.instrumental }
    /// Index of the current line.
    pub fn line_at(&self, t: f64) -> Option<usize> {
        let i = self.synced.partition_point(|(s, _)| *s <= t + 0.15);
        i.checked_sub(1)
    }
}

/// "[01:23.45] text" → (83.45, "text"). Several timestamps on a line give several lines.
pub fn parse_lrc(s: &str) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    for line in s.lines() {
        let mut rest = line.trim();
        let mut times = Vec::new();
        while let Some(r) = rest.strip_prefix('[') {
            let Some(end) = r.find(']') else { break };
            let tag = &r[..end];
            let parsed = tag.split_once(':').and_then(|(m, s)| Some(m.trim().parse::<f64>().ok()? * 60.0 + s.trim().parse::<f64>().ok()?));
            match parsed { Some(t) => times.push(t), None => break }
            rest = r[end + 1..].trim_start();
        }
        for t in times { out.push((t, rest.trim().to_string())); }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// Title without YouTube junk: "(Official Video)", "[MV]", "feat." etc.; "Artist - Song" → split.
pub fn clean(track: &Track) -> (String, String) {
    let mut artist = track.artist.trim_end_matches(" - Topic").trim().to_string();
    let re = regex::Regex::new(r"(?i)\s*[\(\[【][^\)\]】]*(official|video|audio|lyric|mv|m/v|hd|4k|remaster|visuali[sz]er|music|clip|full|ver\.?|version|opening|ending)[^\)\]】]*[\)\]】]").unwrap();
    let mut title = re.replace_all(&track.title, "").to_string();
    title = regex::Regex::new(r"(?i)\s*(official\s+)?(music\s+)?(video|audio|mv|lyric video)\s*$").unwrap().replace(&title, "").to_string();
    // Japanese style: "YOASOBI「アイドル」"
    if let Some(c) = regex::Regex::new(r"^(.*?)\s*「(.+?)」").unwrap().captures(&title) {
        if !c[1].trim().is_empty() { artist = c[1].trim().to_string(); }
        title = c[2].to_string();
    } else if let Some((a, t)) = title.split_once(" - ").or_else(|| title.split_once(" – ")).or_else(|| title.split_once(" — ")) {
        // "Artist - Song" — how YouTube videos are usually named
        if track.kind != "local" || artist.is_empty() {
            artist = a.trim().to_string();
            title = t.trim().to_string();
        }
    }
    let title = regex::Regex::new(r"(?i)\s+(feat\.?|ft\.?)\s.*$").unwrap().replace(&title, "").trim().trim_matches('"').trim().to_string();
    (artist, title)
}

fn from_json(v: &Value) -> Lyrics {
    Lyrics {
        synced: v["syncedLyrics"].as_str().map(parse_lrc).unwrap_or_default(),
        plain: v["plainLyrics"].as_str().unwrap_or("").to_string(),
        instrumental: v["instrumental"].as_bool().unwrap_or(false),
    }
}

fn get_json(url: &str) -> Result<Option<Value>, String> {
    match crate::http().get(url).header("User-Agent", "Wavy (https://github.com/feelin-comatose/wavy)").call() {
        Ok(mut r) => Ok(r.body_mut().read_to_string().ok().and_then(|t| serde_json::from_str(&t).ok())),
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(e) => Err(lf!("LRCLIB недоступен: {e}", "LRCLIB is unavailable: {e}")),
    }
}

/// Text → lyrics: LRC timestamps make it synced, otherwise it's plain text.
fn from_text(text: &str) -> Lyrics {
    let synced = parse_lrc(text);
    Lyrics { plain: if synced.is_empty() { text.trim().to_string() } else { String::new() }, synced, instrumental: false }
}

/// Lyrics of a local file: "Song.lrc" next to "Song.mp3", then lyrics in the file's tags
/// (USLT in MP3, LYRICS/UNSYNCEDLYRICS in FLAC/Ogg, ©lyr in M4A; LRC text inside a tag is shown synced).
pub fn local(track: &Track) -> Option<Lyrics> {
    // a CUE song shares its file (and that file's .lrc and tags) with the whole album
    let path = Path::new(track.path.as_deref().filter(|_| track.is_local() && !track.is_cue())?);
    for ext in ["lrc", "LRC"] {
        if let Ok(bytes) = std::fs::read(path.with_extension(ext)) {
            let l = from_text(&String::from_utf8_lossy(&bytes));
            if !l.is_empty() { return Some(l); }
        }
    }
    use lofty::prelude::*;
    let tagged = lofty::read_from_path(path).ok()?;
    tagged.tags().iter().find_map(|tag| {
        let text = tag.get_string(lofty::tag::ItemKey::Lyrics).or_else(|| tag.get_string(lofty::tag::ItemKey::UnsyncLyrics))?;
        let l = from_text(text);
        (!l.is_empty()).then_some(l)
    })
}

/// Lyrics the user wrote or synced in Wavy for a song that isn't a file of their own (or whose folder
/// can't be written): kept in the lyrics folder, ahead of LRCLIB.
pub fn user_file(track: &Track, dir: &Path) -> std::path::PathBuf { dir.join(format!("{}.lrc", crate::sha16(track.id.as_bytes()))) }

/// "[mm:ss.xx]" for LRC.
pub fn stamp(t: f64) -> String {
    let cs = (t.max(0.0) * 100.0).round() as u64;
    format!("[{:02}:{:02}.{:02}]", cs / 6000, cs / 100 % 60, cs % 100)
}

/// Lines (with a time, or without one when not synced yet) → LRC text. Lines without a time follow the
/// last timed one; if no line has a time, it's plain text.
pub fn to_lrc(track: &Track, lines: &[(Option<f64>, String)]) -> String {
    if lines.iter().all(|l| l.0.is_none()) { return lines.iter().map(|l| l.1.as_str()).collect::<Vec<_>>().join("\n"); }
    let mut out = String::new();
    if !track.artist.trim().is_empty() { out += &format!("[ar:{}]\n", track.artist.trim()); }
    if !track.title.trim().is_empty() { out += &format!("[ti:{}]\n", track.title.trim()); }
    let mut last = 0.0;
    for (t, text) in lines {
        let t = t.unwrap_or(last).max(last);
        last = t;
        out += &format!("{}{}\n", stamp(t), text.trim());
    }
    out
}

/// Saves lyrics edited in Wavy. A song file of your own gets "Song.lrc" next to it (other players read it
/// too); anything else, or a folder that can't be written, goes to the lyrics folder. → where it went.
pub fn save(track: &Track, lines: &[(Option<f64>, String)], dir: &Path) -> Result<std::path::PathBuf, String> {
    let text = to_lrc(track, lines);
    let user = user_file(track, dir);
    if track.is_local() && !track.is_cue() {
        if let Some(p) = track.path.as_deref() {
            let lrc = Path::new(p).with_extension("lrc");
            if std::fs::write(&lrc, &text).is_ok() { let _ = std::fs::remove_file(&user); return Ok(lrc); }
        }
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(&user, &text).map_err(|e| e.to_string())?;
    Ok(user)
}

/// Find a track's lyrics: local file first, then lyrics edited in Wavy, then the LRCLIB cache, then LRCLIB.
pub fn fetch(track: &Track, cache: &Path) -> Result<Lyrics, String> {
    if let Some(l) = local(track) { return Ok(l); }
    if let Ok(t) = std::fs::read_to_string(user_file(track, cache)) { let l = from_text(&t); if !l.is_empty() { return Ok(l); } }
    let file = cache.join(format!("{}.json", crate::sha16(track.id.as_bytes())));
    if let Some(v) = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) { return Ok(from_json(&v)); }
    let (artist, title) = clean(track);
    if title.is_empty() { return Ok(Lyrics::default()); }
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    let mut found = None;
    if !artist.is_empty() {
        let mut u = format!("https://lrclib.net/api/get?artist_name={}&track_name={}", enc(&artist), enc(&title));
        if track.duration > 0.0 { u += &format!("&duration={}", track.duration.round()); }
        found = get_json(&u)?;
    }
    if found.is_none() {
        // search: take a result with a close duration, preferably with synced lyrics
        let q = format!("{artist} {title}");
        if let Some(Value::Array(list)) = get_json(&format!("https://lrclib.net/api/search?q={}", enc(q.trim())))? {
            let close = |v: &&Value| track.duration <= 0.0 || (v["duration"].as_f64().unwrap_or(0.0) - track.duration).abs() < 8.0;
            found = list.iter().filter(close).find(|v| v["syncedLyrics"].is_string()).or_else(|| list.iter().find(close)).cloned();
        }
    }
    let v = found.unwrap_or(Value::Null);
    let _ = std::fs::create_dir_all(cache);
    let _ = std::fs::write(&file, v.to_string());
    Ok(from_json(&v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_lrc() {
        let t: Track = serde_json::from_value(serde_json::json!({"id": "yt_x", "type": "youtube", "title": "Song", "artist": "Kino"})).unwrap();
        let lines = vec![(Some(1.5), "one".to_string()), (None, "two".to_string()), (Some(65.257), "three".to_string()), (Some(3.0), "".to_string())];
        let lrc = to_lrc(&t, &lines);
        assert_eq!(lrc, "[ar:Kino]\n[ti:Song]\n[00:01.50]one\n[00:01.50]two\n[01:05.26]three\n[01:05.26]\n");
        assert_eq!(parse_lrc(&lrc).iter().map(|l| l.1.as_str()).collect::<Vec<_>>(), ["one", "two", "three", ""]);
        assert_eq!(to_lrc(&t, &[(None, "a".into()), (None, "b".into())]), "a\nb");
        // a song that isn't a file goes to the lyrics folder, and fetch finds it there first
        let dir = std::env::temp_dir().join(format!("wavy-lyr-{}", crate::now_ms()));
        let at = save(&t, &lines, &dir).unwrap();
        assert_eq!(at, user_file(&t, &dir));
        assert_eq!(fetch(&t, &dir).unwrap().synced[2], (65.26, "three".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_lrc_and_tags() {
        let d = std::env::temp_dir().join(format!("wavy-lyr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = |p: &Path| -> Track { serde_json::from_value(serde_json::json!({"id": "x", "type": "local", "path": p.to_string_lossy(), "title": "T"})).unwrap() };
        // .lrc next to the song
        std::fs::write(d.join("song.mp3"), b"not really mp3").unwrap();
        std::fs::write(d.join("song.lrc"), "[ar:X]\n[00:01.00]first\n[00:03.50]second\n").unwrap();
        assert_eq!(local(&t(&d.join("song.mp3"))).unwrap().synced, vec![(1.0, "first".into()), (3.5, "second".into())]);
        // plain .lrc without timestamps
        std::fs::write(d.join("plain.mp3"), b"x").unwrap();
        std::fs::write(d.join("plain.lrc"), "just words\nmore words\n").unwrap();
        let l = local(&t(&d.join("plain.mp3"))).unwrap();
        assert!(l.synced.is_empty() && l.plain == "just words\nmore words");
        // nothing local; YouTube tracks are never looked up on disk
        assert!(local(&t(&d.join("none.mp3"))).is_none());
        let yt: Track = serde_json::from_value(serde_json::json!({"id": "yt_x", "type": "youtube", "title": "T"})).unwrap();
        assert!(local(&yt).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn lrc() {
        let v = parse_lrc("[00:12.50] Привет\n[01:02.00][01:30.10]Припев\n[ar: x]\nбез времени");
        assert_eq!(v, vec![(12.5, "Привет".into()), (62.0, "Припев".into()), (90.1, "Припев".into())]);
        let l = Lyrics { synced: v, ..Default::default() };
        assert_eq!(l.line_at(5.0), None);
        assert_eq!(l.line_at(13.0), Some(0));
        assert_eq!(l.line_at(100.0), Some(2));
    }

    #[test]
    fn cleans_youtube_titles() {
        let t: Track = serde_json::from_value(serde_json::json!({"id": "x", "type": "youtube", "title": "LiSA - Gurenge (Official Music Video)", "artist": "LiSA Official YouTube"})).unwrap();
        assert_eq!(clean(&t), ("LiSA".into(), "Gurenge".into()));
        let t: Track = serde_json::from_value(serde_json::json!({"id": "x", "type": "youtube", "title": "Героиня", "artist": "9mice - Topic"})).unwrap();
        assert_eq!(clean(&t), ("9mice".into(), "Героиня".into()));
        let t: Track = serde_json::from_value(serde_json::json!({"id": "x", "type": "youtube", "title": "YOASOBI「アイドル」 Official Music Video", "artist": "Ayase / YOASOBI"})).unwrap();
        assert_eq!(clean(&t), ("YOASOBI".into(), "アイドル".into()));
    }
}
