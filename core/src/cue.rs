//! CUE sheets: a whole album ripped into one file (`album.flac` + `album.cue`) shows up as its songs.
//! Each song is a `Track` with the album file as `path`, `offset` = where it starts and `duration` = its length;
//! its id is the file's id plus `#NN`. Files the sheet lists with only one song stay ordinary tracks.
use crate::{local, Track};
use std::path::{Path, PathBuf};

#[derive(Debug, Default, PartialEq)]
pub struct Sheet {
    pub title: String,
    pub performer: String,
    pub files: Vec<CueFile>,
}

#[derive(Debug, Default, PartialEq)]
pub struct CueFile {
    pub path: PathBuf,
    pub tracks: Vec<CueTrack>,
}

#[derive(Debug, Default, PartialEq)]
pub struct CueTrack {
    pub number: u32,
    pub title: String,
    pub performer: String,
    /// INDEX 01, seconds from the start of the file
    pub start: f64,
}

/// The text of a sheet: UTF-8 (with or without BOM), UTF-16 with BOM, otherwise a guess between
/// Shift-JIS (Japanese rips), Windows-1251 (Cyrillic) and Windows-1252 (Western).
pub fn decode(b: &[u8]) -> String {
    if let Some((enc, bom)) = encoding_rs::Encoding::for_bom(b) { return enc.decode_without_bom_handling(&b[bom..]).0.into_owned(); }
    if let Ok(s) = std::str::from_utf8(b) { return s.to_string(); }
    let (sj, _, bad) = encoding_rs::SHIFT_JIS.decode(b);
    if !bad && sj.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c)) { return sj.into_owned(); }
    // Cyrillic words are runs of high bytes; Western accents are single high bytes between ASCII letters
    let mut run = 0;
    let cyr = b.iter().any(|&c| { run = if c >= 0xC0 { run + 1 } else { 0 }; run >= 3 });
    let enc = if cyr { encoding_rs::WINDOWS_1251 } else { encoding_rs::WINDOWS_1252 };
    enc.decode(b).0.into_owned()
}

/// A quoted or bare value after the keyword: `TITLE "Song name"` → `Song name`.
fn value(rest: &str) -> String {
    let r = rest.trim();
    match r.strip_prefix('"') {
        Some(q) => q.rfind('"').map(|e| &q[..e]).unwrap_or(q).to_string(),
        None => r.to_string(),
    }
}

/// `mm:ss:ff` (75 frames a second) → seconds.
fn time(s: &str) -> Option<f64> {
    let p: Vec<f64> = s.trim().split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    match p[..] { [m, s, f] => Some(m * 60.0 + s + f / 75.0), [m, s] => Some(m * 60.0 + s), _ => None }
}

/// Parse a sheet; FILE names are resolved against `base` (the sheet's folder).
pub fn parse(text: &str, base: &Path) -> Sheet {
    let mut sh = Sheet::default();
    for line in text.lines() {
        let line = line.trim();
        let (kw, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        match kw.to_ascii_uppercase().as_str() {
            "FILE" => {
                // FILE "name.flac" WAVE: drop the type word after the name
                let r = rest.trim();
                let name = if r.starts_with('"') { value(r) } else { r.rsplit_once(' ').map(|(n, _)| n).unwrap_or(r).to_string() };
                sh.files.push(CueFile { path: base.join(name), tracks: Vec::new() });
            }
            "TRACK" => {
                let n = rest.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
                // only audio tracks (a CD's data track has no sound)
                if !rest.to_ascii_uppercase().contains("AUDIO") { continue; }
                if let Some(f) = sh.files.last_mut() { f.tracks.push(CueTrack { number: n, ..Default::default() }); }
            }
            "TITLE" | "PERFORMER" => {
                let v = value(rest);
                let is_title = kw.eq_ignore_ascii_case("TITLE");
                match sh.files.last_mut().and_then(|f| f.tracks.last_mut()) {
                    Some(t) => if is_title { t.title = v } else { t.performer = v },
                    None => if is_title { sh.title = v } else { sh.performer = v },
                }
            }
            "INDEX" => {
                let mut it = rest.split_whitespace();
                if it.next().and_then(|i| i.parse::<u32>().ok()) != Some(1) { continue; }
                if let (Some(t), Some(at)) = (sh.files.last_mut().and_then(|f| f.tracks.last_mut()), it.next().and_then(time)) { t.start = at; }
            }
            _ => {}
        }
    }
    sh
}

pub fn read(cue: &Path) -> Option<Sheet> {
    let b = std::fs::read(cue).ok()?;
    Some(parse(&decode(&b), cue.parent().unwrap_or(Path::new("."))))
}

/// Same file? CUE names often differ in case or point at a `.wav` the rip was later converted from (`.flac` next to it).
fn same_file(listed: &Path, file: &Path) -> bool {
    let low = |p: &Path| p.to_string_lossy().to_lowercase();
    if low(listed) == low(file) { return true; }
    listed.parent() == file.parent() && listed.file_stem().map(|s| s.to_string_lossy().to_lowercase()) == file.file_stem().map(|s| s.to_string_lossy().to_lowercase())
        && !listed.exists()
}

/// The songs a sheet next to `file` (in the same folder) cuts it into; None when no sheet splits this file.
pub fn tracks_for(file: &Path, covers: &Path) -> Option<Vec<Track>> {
    let dir = file.parent()?;
    let mut sheets: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cue"))).collect();
    sheets.sort();
    sheets.iter().filter_map(|c| read(c)).find_map(|sh| tracks_of(&sh, file, covers))
}

/// The songs `sheet` lists for `file` (two or more), as library tracks.
pub fn tracks_of(sh: &Sheet, file: &Path, covers: &Path) -> Option<Vec<Track>> {
    let f = sh.files.iter().find(|f| same_file(&f.path, file))?;
    if f.tracks.len() < 2 { return None; }
    let whole = local::read_track(file, covers);
    let id = whole.id.clone();
    let n = f.tracks.len();
    Some(f.tracks.iter().enumerate().map(|(i, t)| {
        let end = f.tracks.get(i + 1).map(|x| x.start).unwrap_or(whole.duration);
        let mut tr = whole.clone();
        tr.id = format!("{id}#{:02}", t.number);
        tr.title = if t.title.trim().is_empty() { lf!("Трек {}", "Track {}", t.number) } else { t.title.clone() };
        let artist = [&t.performer, &sh.performer].into_iter().find(|a| !a.trim().is_empty());
        if let Some(a) = artist { tr.artist = a.clone(); }
        if !sh.title.trim().is_empty() { tr.album = sh.title.clone(); }
        tr.offset = t.start;
        tr.duration = (end - t.start).max(0.0);
        tr.added_at = whole.added_at + (n - i) as u64; // album order under "newest first" (import renumbers these)
        tr
    }).collect())
}

/// The audio files a `.cue` dropped on its own points at.
pub fn files_of(cue: &Path) -> Vec<PathBuf> {
    let Some(sh) = read(cue) else { return Vec::new() };
    sh.files.into_iter().filter_map(|f| {
        if f.path.exists() { return Some(f.path); }
        // the listed .wav was converted: take the file with the same name and another audio extension
        let dir = f.path.parent()?;
        let stem = f.path.file_stem()?.to_string_lossy().to_lowercase();
        std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path())
            .find(|p| local::is_audio(p) && p.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == stem))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHEET: &str = "REM GENRE Rock\r\nPERFORMER \"The Band\"\r\nTITLE \"Live at Home\"\r\nFILE \"Live at Home.wav\" WAVE\r\n  TRACK 01 AUDIO\r\n    TITLE \"Intro\"\r\n    INDEX 01 00:00:00\r\n  TRACK 02 AUDIO\r\n    TITLE \"Second Song\"\r\n    PERFORMER \"Guest\"\r\n    INDEX 00 03:58:50\r\n    INDEX 01 04:00:15\r\n  TRACK 03 AUDIO\r\n    TITLE \"Last\"\r\n    INDEX 01 10:30:00\r\n";

    #[test]
    fn parses_a_sheet() {
        let sh = parse(SHEET, Path::new("/music"));
        assert_eq!(sh.title, "Live at Home");
        assert_eq!(sh.performer, "The Band");
        assert_eq!(sh.files.len(), 1);
        assert_eq!(sh.files[0].path, Path::new("/music").join("Live at Home.wav"));
        let t = &sh.files[0].tracks;
        assert_eq!(t.len(), 3);
        assert_eq!((t[0].number, t[0].title.as_str(), t[0].start), (1, "Intro", 0.0));
        // INDEX 01, not the pregap's INDEX 00; frames are 1/75 s
        assert!((t[1].start - 240.2).abs() < 1e-9, "{}", t[1].start);
        assert_eq!(t[1].performer, "Guest");
        assert_eq!(t[2].start, 630.0);
    }

    #[test]
    fn decodes_legacy_encodings() {
        assert_eq!(decode("TITLE \"Кино\"".as_bytes()), "TITLE \"Кино\"");
        let (cp1251, _, _) = encoding_rs::WINDOWS_1251.encode("TITLE \"Группа крови\"");
        assert_eq!(decode(&cp1251), "TITLE \"Группа крови\"");
        let (latin, _, _) = encoding_rs::WINDOWS_1252.encode("TITLE \"Café Señor\"");
        assert_eq!(decode(&latin), "TITLE \"Café Señor\"");
        let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode("TITLE \"残酷な天使のテーゼ\"");
        assert_eq!(decode(&sjis), "TITLE \"残酷な天使のテーゼ\"");
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice("TITLE \"x\"".as_bytes());
        assert_eq!(decode(&bom), "TITLE \"x\"");
    }

    #[test]
    fn splits_the_album_file() {
        let d = std::env::temp_dir().join(format!("wavy-cue-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // the sheet lists a .wav, the folder has the .flac it was converted to
        let flac = d.join("Live at Home.flac");
        std::fs::write(&flac, b"not really audio").unwrap();
        std::fs::write(d.join("Live at Home.cue"), SHEET).unwrap();
        assert_eq!(files_of(&d.join("Live at Home.cue")), vec![flac.clone()]);
        let v = tracks_for(&flac, &d).expect("cut into songs");
        assert_eq!(v.len(), 3);
        assert!(v.iter().all(|t| t.is_cue() && t.path == v[0].path));
        assert_eq!(v[1].id, format!("{}#02", local::local_id(&flac)));
        assert_eq!((v[1].title.as_str(), v[1].artist.as_str(), v[1].album.as_str()), ("Second Song", "Guest", "Live at Home"));
        assert!((v[0].duration - 240.2).abs() < 1e-9);
        assert!((v[1].offset - 240.2).abs() < 1e-9 && (v[1].duration - 389.8).abs() < 1e-9);
        assert!(v[0].added_at > v[1].added_at);
        // a file no sheet splits stays as it is
        std::fs::write(d.join("other.flac"), b"x").unwrap();
        assert!(tracks_for(&d.join("other.flac"), &d).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
