//! Fixing tags and covers of local files from MusicBrainz (search by title, artist and duration)
//! and the Cover Art Archive. MusicBrainz allows one request per second and asks for a
//! User-Agent that names the app; nothing about the user is sent, only the song's tags.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Settings → Tags and covers.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TagSettings {
    /// Also write accepted tags and covers into the music files (otherwise only Wavy's library changes).
    pub write_files: bool,
    /// "Rename files from tags": the last pattern used ("" — "{artist} - {title}").
    pub rename_pattern: String,
}

/// What MusicBrainz says about a song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: Option<u32>,
    pub track: Option<u32>,
    /// MusicBrainz release and release group (for the cover)
    pub release: Option<String>,
    pub group: Option<String>,
}

/// What we know about a file, cleaned up for the search.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
}

pub fn user_agent() -> String { format!("Wavy/{} ( https://github.com/feelin-comatose/wavy )", option_env!("WAVY_BUILD").unwrap_or("dev")) }

/// The placeholder artist of files without tags.
pub fn unknown_artist(a: &str) -> bool { let a = a.trim(); a.is_empty() || a == "Неизвестный исполнитель" || a == "Unknown artist" }

/// A track's tags → a search: "01 - Artist - Title" file names without tags are split up.
pub fn query(title: &str, artist: &str, album: &str, duration: f64) -> Query {
    let mut title = title.replace('_', " ").trim().to_string();
    // leading track number: "01 ", "01. ", "1 - ", "01)" (but not "7 rings")
    let digits = title.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits) {
        let rest = title[digits..].trim_start_matches(|c: char| c == '.' || c == '-' || c == ')' || c.is_whitespace());
        let sep = &title[digits..title.len() - rest.len()];
        let numbered = sep.contains(['.', '-', ')']) || (title.starts_with('0') && !sep.is_empty());
        if numbered && !rest.is_empty() { title = rest.to_string(); }
    }
    let mut artist = if unknown_artist(artist) { String::new() } else { artist.trim().to_string() };
    if artist.is_empty() {
        if let Some((a, t)) = title.split_once(" - ") { artist = a.trim().to_string(); title = t.trim().to_string(); }
    }
    Query { title, artist, album: album.trim().to_string(), duration }
}

/// One request per second to MusicBrainz, from every thread.
fn wait_turn() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = *last {
        let gap = Duration::from_millis(1100);
        if t.elapsed() < gap { std::thread::sleep(gap - t.elapsed()); }
    }
    *last = Some(Instant::now());
}

fn get_json(url: &str) -> Result<Value, String> {
    let mut last = String::new();
    for attempt in 0..4u64 {
        wait_turn();
        match crate::http().get(url).header("User-Agent", &user_agent()).header("Accept", "application/json").call() {
            Ok(mut r) => {
                let text = r.body_mut().with_config().limit(8 * 1024 * 1024).read_to_string().map_err(|e| e.to_string())?;
                return serde_json::from_str(&text).map_err(|e| e.to_string());
            }
            // busy: MusicBrainz answers 503 when requests come too fast
            Err(ureq::Error::StatusCode(503)) => { last = l!("MusicBrainz занят", "MusicBrainz is busy").into(); std::thread::sleep(Duration::from_secs(2 * (attempt + 1))); }
            Err(e) => return Err(format!("MusicBrainz: {e}")),
        }
    }
    Err(last)
}

/// A phrase for the Lucene query (quotes and backslashes escaped).
fn phrase(s: &str) -> String { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) }

fn search_url(kind: &str, q: &str, limit: u32) -> String {
    let q: String = url::form_urlencoded::byte_serialize(q.as_bytes()).collect();
    format!("https://musicbrainz.org/ws/2/{kind}?fmt=json&limit={limit}&query={q}")
}

/// Look a song up. None — nothing that matches well enough.
pub fn lookup(q: &Query) -> Result<Option<Tags>, String> {
    if q.title.trim().is_empty() { return Ok(None); }
    let mut lq = format!("recording:{}", phrase(&q.title));
    if !q.artist.is_empty() { lq += &format!(" AND artist:{}", phrase(&q.artist)); }
    // the file's album first: the search ranks a song's original recording low (it has many releases)
    if !q.album.is_empty() && !q.artist.is_empty() {
        let v = get_json(&search_url("recording", &format!("{lq} AND release:{}", phrase(&q.album)), 25))?;
        if let Some(t) = pick(&v, q) { return Ok(Some(t)); }
    }
    let v = get_json(&search_url("recording", &lq, 50))?;
    Ok(pick(&v, q))
}

pub fn norm(s: &str) -> String { crate::spotify::clean_title(s).chars().filter(|c| c.is_alphanumeric()).collect() }

/// The best recording and release of a search answer.
pub fn pick(v: &Value, q: &Query) -> Option<Tags> {
    let s = |x: &Value| x.as_str().unwrap_or("").to_string();
    let (want_title, want_album) = (norm(&q.title), norm(&q.album));
    let mut best: Option<(i64, Tags)> = None;
    for rec in v["recordings"].as_array()? {
        let score = rec["score"].as_i64().unwrap_or(0);
        // without an artist, only an exact title with a matching length is trusted
        if score < if q.artist.is_empty() { 100 } else { 80 } { continue; }
        let len = rec["length"].as_f64().map(|ms| ms / 1000.0);
        let dur_diff = match len { Some(l) if q.duration > 0.0 => (l - q.duration).abs(), _ => if q.artist.is_empty() { continue } else { 5.0 } };
        if dur_diff > if q.artist.is_empty() { 3.0 } else { 10.0 } { continue; }
        let title = s(&rec["title"]);
        let artist: String = rec["artist-credit"].as_array().map(|a| a.iter().map(|c| format!("{}{}", s(&c["name"]), s(&c["joinphrase"]))).collect()).unwrap_or_default();
        if title.is_empty() || artist.is_empty() { continue; }
        // the original recording: a matching title, an official studio album, and many releases (reissues, compilations)
        let n_rel = rec["releases"].as_array().map_or(0, |a| a.len()) as i64;
        let mut k = score - ((dur_diff - 2.0).max(0.0) * 4.0) as i64 + if norm(&title) == want_title { 60 } else { 0 } + n_rel.min(40) * 2;
        let mut tags = Tags { title, artist, year: year(&s(&rec["first-release-date"])), ..Default::default() };
        // the release: the file's own album if it's there, otherwise the first official studio album
        let mut rels: Vec<(i64, String, &Value)> = rec["releases"].as_array().map(|a| a.iter().map(|r| {
            let rg = &r["release-group"];
            let mut rk = if s(&r["status"]) == "Official" { 4 } else { 0 };
            rk += match s(&rg["primary-type"]).as_str() { "Album" => 6, "EP" => 3, "Single" => 2, _ => 0 };
            if rg["secondary-types"].as_array().is_some_and(|x| !x.is_empty()) { rk -= 5; }
            if !want_album.is_empty() && norm(&s(&r["title"])) == want_album { rk += 20; }
            let date = s(&r["date"]);
            (rk, if date.is_empty() { "9999".into() } else { date }, r)
        }).collect()).unwrap_or_default();
        rels.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        if let Some((rk, date, r)) = rels.first() {
            k += rk * 5;
            tags.album = s(&r["title"]);
            tags.release = Some(s(&r["id"])).filter(|x| !x.is_empty());
            tags.group = Some(s(&r["release-group"]["id"])).filter(|x| !x.is_empty());
            tags.track = r["media"].as_array().and_then(|m| m.first()).and_then(|m| m["track"].as_array()?.first().map(|t| s(&t["number"]))).and_then(|n| n.parse().ok());
            if let Some(y) = year(date) { tags.year = Some(y); }
        }
        if best.as_ref().is_none_or(|b| k > b.0) { best = Some((k, tags)); }
    }
    best.map(|b| b.1)
}

fn year(date: &str) -> Option<u32> { date.get(0..4)?.parse().ok().filter(|y| (1800..3000).contains(y)) }

/// An album's release (and release group) for its cover, by artist and album name.
pub fn find_release(artist: &str, album: &str) -> Result<Option<(String, Option<String>)>, String> {
    if album.trim().is_empty() { return Ok(None); }
    let mut lq = format!("release:{}", phrase(album));
    if !unknown_artist(artist) { lq += &format!(" AND artist:{}", phrase(artist)); }
    let v = get_json(&search_url("release", &lq, 15))?;
    Ok(pick_release(&v, album))
}

pub fn pick_release(v: &Value, album: &str) -> Option<(String, Option<String>)> {
    let s = |x: &Value| x.as_str().unwrap_or("").to_string();
    let want = norm(album);
    let mut rels: Vec<(i64, &Value)> = v["releases"].as_array()?.iter().filter(|r| r["score"].as_i64().unwrap_or(0) >= 90 && norm(&s(&r["title"])) == want).map(|r| {
        let mut k = if s(&r["status"]) == "Official" { 4 } else { 0 };
        if s(&r["release-group"]["primary-type"]) == "Album" { k += 2; }
        (k, r)
    }).collect();
    rels.sort_by(|a, b| b.0.cmp(&a.0));
    rels.first().map(|(_, r)| (s(&r["id"]), Some(s(&r["release-group"]["id"])).filter(|x| !x.is_empty())))
}

/// The front cover (500 px) from the Cover Art Archive: the release's own, otherwise its release group's.
pub fn cover(release: Option<&str>, group: Option<&str>) -> Result<Option<Vec<u8>>, String> {
    let urls = release.map(|r| format!("https://coverartarchive.org/release/{r}/front-500")).into_iter()
        .chain(group.map(|g| format!("https://coverartarchive.org/release-group/{g}/front-500")));
    for url in urls {
        match crate::http().get(&url).header("User-Agent", &user_agent()).call() {
            Ok(mut r) => return r.body_mut().with_config().limit(10 * 1024 * 1024).read_to_vec().map(Some).map_err(|e| e.to_string()),
            Err(ureq::Error::StatusCode(404)) => continue,
            Err(e) => return Err(format!("Cover Art Archive: {e}")),
        }
    }
    Ok(None)
}

/// Write tags (and the cover) into a music file. Fields left empty/None are not touched.
pub fn write_tags(path: &std::path::Path, t: &Tags, cover: Option<&[u8]>) -> Result<(), String> {
    use lofty::config::WriteOptions;
    use lofty::picture::{MimeType, Picture, PictureType};
    use lofty::prelude::*;
    let mut file = lofty::read_from_path(path).map_err(|e| e.to_string())?;
    let kind = file.primary_tag_type();
    if file.primary_tag_mut().is_none() { file.insert_tag(lofty::tag::Tag::new(kind)); }
    let tag = file.primary_tag_mut().ok_or("no tag")?;
    if !t.title.is_empty() { tag.set_title(t.title.clone()); }
    if !t.artist.is_empty() { tag.set_artist(t.artist.clone()); }
    if !t.album.is_empty() { tag.set_album(t.album.clone()); }
    if let Some(y) = t.year { tag.set_date(lofty::tag::items::Timestamp { year: y as u16, ..Default::default() }); }
    if let Some(n) = t.track { tag.set_track(n); }
    if let Some(data) = cover {
        let mime = if data.starts_with(&[0x89, b'P', b'N', b'G']) { MimeType::Png } else { MimeType::Jpeg };
        tag.remove_picture_type(PictureType::CoverFront);
        tag.push_picture(Picture::unchecked(data.to_vec()).pic_type(PictureType::CoverFront).mime_type(mime).build());
    }
    tag.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_from_file_names() {
        assert_eq!(query("01 - LiSA - Gurenge", "Unknown artist", "", 239.0), Query { title: "Gurenge".into(), artist: "LiSA".into(), album: "".into(), duration: 239.0 });
        assert_eq!(query("03. Numb", "Linkin Park", " Meteora ", 0.0).title, "Numb");
        assert_eq!(query("1979", "Smashing Pumpkins", "", 0.0).title, "1979"); // a title that is a number stays
        assert_eq!(query("7 rings", "Ariana Grande", "", 0.0).title, "7 rings");
        assert_eq!(query("01 Foreword", "Linkin Park", "", 0.0).title, "Foreword");
        assert_eq!(query("Track_Name", "Неизвестный исполнитель", "", 0.0), Query { title: "Track Name".into(), ..Default::default() });
        assert_eq!(phrase(r#"say "hi" \o/"#), r#""say \"hi\" \\o/""#);
    }

    fn answer() -> Value {
        serde_json::json!({"recordings": [
            {"id": "r-remix", "score": 100, "title": "Gurenge (Remix)", "length": 256000, "artist-credit": [{"name": "LiSA"}], "releases": []},
            {"id": "r1", "score": 100, "title": "紅蓮華", "length": 238000, "first-release-date": "2019-07-03",
             "artist-credit": [{"name": "LiSA", "joinphrase": " feat. "}, {"name": "Someone"}],
             "releases": [
                {"id": "rel-comp", "title": "Anime Hits", "status": "Official", "date": "2018-01-01", "release-group": {"id": "g-comp", "primary-type": "Album", "secondary-types": ["Compilation"]}, "media": [{"track": [{"number": "7"}]}]},
                {"id": "rel-single", "title": "紅蓮華", "status": "Official", "date": "2019-07-03", "release-group": {"id": "g-single", "primary-type": "Single"}, "media": [{"track": [{"number": "1"}]}]},
                {"id": "rel-album", "title": "LEO-NiNE", "status": "Official", "date": "2020-10-14", "release-group": {"id": "g-album", "primary-type": "Album"}, "media": [{"track": [{"number": "2"}]}]}
             ]},
            {"id": "r-low", "score": 60, "title": "Gurenge", "length": 239000, "artist-credit": [{"name": "Cover band"}]}
        ]})
    }

    #[test]
    fn picks_the_studio_album() {
        let t = pick(&answer(), &query("Gurenge", "LiSA", "", 239.0)).unwrap();
        assert_eq!((t.title.as_str(), t.artist.as_str(), t.album.as_str()), ("紅蓮華", "LiSA feat. Someone", "LEO-NiNE"));
        assert_eq!((t.year, t.track, t.release.as_deref(), t.group.as_deref()), (Some(2020), Some(2), Some("rel-album"), Some("g-album")));
        // the file's own album wins if MusicBrainz has it
        let t = pick(&answer(), &query("Gurenge", "LiSA", "Anime hits", 239.0)).unwrap();
        assert_eq!((t.album.as_str(), t.track), ("Anime Hits", Some(7)));
        // a far-off length isn't the same recording
        assert!(pick(&answer(), &query("Gurenge", "LiSA", "", 400.0)).is_none());
        // without an artist the length must be known and close
        assert!(pick(&answer(), &query("Gurenge", "", "", 0.0)).is_none());
        assert_eq!(pick(&answer(), &query("Gurenge", "", "", 238.5)).unwrap().album, "LEO-NiNE");
    }

    #[test]
    fn picks_a_release_for_covers() {
        let v = serde_json::json!({"releases": [
            {"id": "a", "score": 100, "title": "Meteora (Live)", "status": "Official", "release-group": {"id": "ga", "primary-type": "Album"}},
            {"id": "b", "score": 95, "title": "Meteora", "status": "Bootleg", "release-group": {"id": "gb", "primary-type": "Album"}},
            {"id": "c", "score": 92, "title": "Meteora", "status": "Official", "release-group": {"id": "gc", "primary-type": "Album"}}
        ]});
        assert_eq!(pick_release(&v, "meteora"), Some(("c".into(), Some("gc".into()))));
        assert_eq!(pick_release(&v, "Hybrid Theory"), None);
    }

    #[test]
    fn writes_tags_into_a_file() {
        // a tiny valid WAV: RIFF INFO tags
        let dir = std::env::temp_dir().join(format!("wavy-mb-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("t.wav");
        let (rate, n) = (8000u32, 800u32);
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF"); w.extend_from_slice(&(36 + n * 2).to_le_bytes()); w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes()); w.extend_from_slice(&1u16.to_le_bytes()); w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes()); w.extend_from_slice(&(rate * 2).to_le_bytes()); w.extend_from_slice(&2u16.to_le_bytes()); w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data"); w.extend_from_slice(&(n * 2).to_le_bytes()); w.extend(std::iter::repeat_n(0u8, (n * 2) as usize));
        std::fs::write(&path, w).unwrap();
        let tags = Tags { title: "Numb".into(), artist: "Linkin Park".into(), album: "Meteora".into(), year: Some(2003), track: Some(13), ..Default::default() };
        write_tags(&path, &tags, None).unwrap();
        let t = crate::local::read_track(&path, &dir);
        assert_eq!((t.title.as_str(), t.artist.as_str(), t.album.as_str()), ("Numb", "Linkin Park", "Meteora"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
