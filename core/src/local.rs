//! Local file import: folders, m3u, tags and covers.
use crate::{now_ms, sha16, Track};
use lofty::prelude::*;
use std::path::{Path, PathBuf};

/// The last group plays through ffmpeg (`ffmpeg::EXTRA_AUDIO`).
pub const AUDIO_EXT: &[&str] = &["mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "m4b", "aac", "webm", "weba", "wma", "aiff", "aif", "alac", "mp4", "m4v", "mov", "mkv",
    "ape", "wv", "dsf", "dff", "tta", "mpc", "ac3", "dts", "mka", "caf", "w64"];
/// Video the player can show (MP4/MOV/MKV, H.264 codec).
pub const VIDEO_EXT: &[&str] = &["mp4", "m4v", "mov", "mkv"];
pub const PLAYLIST_EXT: &[&str] = &["m3u", "m3u8"];

fn ext(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase()
}
pub fn is_audio(p: &Path) -> bool { AUDIO_EXT.contains(&ext(p).as_str()) }
fn is_playlist(p: &Path) -> bool { PLAYLIST_EXT.contains(&ext(p).as_str()) }

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() { walk(&p, out) } else if is_audio(&p) { out.push(p) }
    }
}

fn parse_m3u(file: &Path) -> Vec<PathBuf> {
    let base = file.parent().unwrap_or(Path::new("."));
    std::fs::read_to_string(file).unwrap_or_default().lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            if let Some(rest) = l.strip_prefix("file://") {
                PathBuf::from(url::Url::parse(&format!("file://{rest}")).ok().and_then(|u| u.to_file_path().ok()).unwrap_or_else(|| PathBuf::from(rest)))
            } else {
                base.join(l)
            }
        })
        .filter(|p| is_audio(p) && p.exists())
        .collect()
}

/// Audio files in `dir` (recursively) created or modified after `since_ms` (0 — all of them).
/// Creation time counts too: a copied file often keeps its old modification time but gets a new creation time.
pub fn changed_since(dir: &Path, since_ms: u64) -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk(dir, &mut files);
    if since_ms == 0 { return files; }
    let ms = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
    files.retain(|f| std::fs::metadata(f).is_ok_and(|m| ms(m.modified()).max(ms(m.created())) > since_ms));
    files
}

/// "-6.53 dB" / "+1.2 dB" / "-6.53" → dB.
pub fn parse_gain(s: &str) -> Option<f32> { s.trim().trim_end_matches(|c: char| c.is_alphabetic() || c.is_whitespace()).trim().parse().ok() }

/// ReplayGain of a file as a volume factor (track gain; the peak keeps it from clipping). None — no tags.
pub fn replaygain(file: &Path) -> Option<f32> { replaygain_of(file, false) }

/// ReplayGain as a volume factor: the album gain when `album` is set and the file has it, otherwise the track gain.
pub fn replaygain_of(file: &Path, album: bool) -> Option<f32> {
    use lofty::tag::ItemKey::*;
    let tagged = lofty::read_from_path(file).ok()?;
    let read = |gain: lofty::tag::ItemKey, peak: lofty::tag::ItemKey| tagged.tags().iter().find_map(|tag| {
        let db = parse_gain(tag.get_string(gain.clone())?)?;
        let peak = tag.get_string(peak.clone()).and_then(|p| p.trim().parse::<f32>().ok()).filter(|p| *p > 0.0);
        let g = 10f32.powf(db.clamp(-24.0, 24.0) / 20.0);
        Some(match peak { Some(p) => g.min(1.0 / p), None => g })
    });
    if album { if let Some(g) = read(ReplayGainAlbumGain, ReplayGainAlbumPeak) { return Some(g); } }
    read(ReplayGainTrackGain, ReplayGainTrackPeak)
}

/// Whether to use the album gain for `cur` ("Normalize volume" → ReplayGain: "track", "album" or "auto").
/// "auto": the album gain while an album plays in order — the song before or after it in the queue is from the same album
/// (a shuffled mix keeps track gain, so every song sounds equally loud).
pub fn album_gain(mode: &str, cur: &Track, prev: Option<&Track>, next: Option<&Track>) -> bool {
    match mode {
        "album" => true,
        "auto" => {
            // the same album name, and the same artist or folder (a "Greatest Hits" of someone else isn't the same album)
            let album = cur.album.trim().to_lowercase();
            let dir = |t: &Track| t.path.as_deref().and_then(|p| Path::new(p).parent().map(Path::to_path_buf));
            let same = |o: Option<&Track>| o.is_some_and(|o| o.album.trim().to_lowercase() == album && (o.artist == cur.artist || dir(o).is_some_and(|d| Some(d) == dir(cur))));
            !album.is_empty() && (same(prev) || same(next))
        }
        _ => false,
    }
}

pub fn local_id(p: &Path) -> String {
    let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    format!("loc_{}", sha16(abs.to_string_lossy().as_bytes()))
}

pub fn read_track(file: &Path, covers: &Path) -> Track {
    let abs = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let mut t = Track {
        id: local_id(file),
        kind: "local".into(),
        path: Some(abs.to_string_lossy().into_owned()),
        video_id: None,
        url: None,
        title: file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        // stored, so not in a catalog language: `musicbrainz::unknown_artist` recognizes these two
        artist: if crate::i18n::en() { "Unknown artist" } else { "Неизвестный исполнитель" }.into(),
        album: String::new(),
        duration: 0.0,
        cover: None,
        added_at: now_ms(),
        video: VIDEO_EXT.contains(&ext(file).as_str()),
        anime: None,
        episode: None,
        offset: 0.0, genre: String::new(), year: 0, book: false,
    };
    if crate::media::is_mkv(file) { t.duration = crate::media::duration_of(file).unwrap_or(0.0); }
    if ext(file) == "dsf" { t.duration = dsf_duration(file).unwrap_or(0.0); }
    if let Ok(tagged) = lofty::read_from_path(file) {
        t.duration = tagged.properties().duration().as_secs_f64();
        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            if let Some(v) = tag.title() { if !v.trim().is_empty() { t.title = v.into_owned(); } }
            if let Some(v) = tag.artist() { if !v.trim().is_empty() { t.artist = v.into_owned(); } }
            if let Some(v) = tag.album() { t.album = v.into_owned(); }
            if let Some(v) = tag.genre() { t.genre = clean_genre(&v); }
            if let Some(d) = tag.date() { t.year = d.year as u32; }
            if let Some(pic) = tag.pictures().first() {
                let data = pic.data();
                let ext = if pic.mime_type().is_some_and(|m| m.as_str().contains("png")) { "png" } else { "jpg" };
                let path = covers.join(format!("{}.{ext}", sha16(data)));
                if !path.exists() { let _ = std::fs::write(&path, data); }
                t.cover = Some(path.to_string_lossy().into_owned());
            }
        }
    }
    t.book = !t.video && crate::books::looks_like_book(t.path.as_deref(), &t.genre);
    // formats the tag reader doesn't know (WMA, TTA, DSDIFF…): ffmpeg, if it's already there
    if t.duration <= 0.0 && crate::ffmpeg::decoder_for(file).is_some() {
        if let Some(ff) = crate::ffmpeg::Ffmpeg::new(crate::data_dir().join("bin")).path() { t.duration = crate::ffmpeg::probe_duration(&ff, file).unwrap_or(0.0); }
    }
    t
}

/// Genre and year from a file's tags (for songs imported before Wavy read them).
pub fn genre_year(file: &Path) -> Option<(String, u32)> {
    let tagged = lofty::read_from_path(file).ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
    Some((tag.genre().map(|g| clean_genre(&g)).unwrap_or_default(), tag.date().map(|d| d.year as u32).unwrap_or(0)))
}

/// DSD Stream File: the "fmt " chunk holds the sample rate and the sample count per channel.
fn dsf_duration(file: &Path) -> Option<f64> {
    use std::io::Read;
    let mut h = [0u8; 80];
    std::fs::File::open(file).ok()?.read_exact(&mut h).ok()?;
    if &h[0..4] != b"DSD " || &h[28..32] != b"fmt " { return None; }
    let rate = u32::from_le_bytes(h[56..60].try_into().ok()?) as f64;
    let count = u64::from_le_bytes(h[64..72].try_into().ok()?) as f64;
    (rate > 0.0).then(|| count / rate)
}

/// ID3v1-style genres come as "(17)" or "17" — the number's name; several genres ("Rock; Pop", "Rock\0Pop") keep the first.
pub fn clean_genre(g: &str) -> String {
    const ID3: [&str; 80] = ["Blues", "Classic Rock", "Country", "Dance", "Disco", "Funk", "Grunge", "Hip-Hop", "Jazz", "Metal", "New Age", "Oldies", "Other", "Pop", "R&B", "Rap", "Reggae", "Rock", "Techno", "Industrial",
        "Alternative", "Ska", "Death Metal", "Pranks", "Soundtrack", "Euro-Techno", "Ambient", "Trip-Hop", "Vocal", "Jazz+Funk", "Fusion", "Trance", "Classical", "Instrumental", "Acid", "House", "Game", "Sound Clip", "Gospel", "Noise",
        "Alternative Rock", "Bass", "Soul", "Punk", "Space", "Meditative", "Instrumental Pop", "Instrumental Rock", "Ethnic", "Gothic", "Darkwave", "Techno-Industrial", "Electronic", "Pop-Folk", "Eurodance", "Dream", "Southern Rock", "Comedy", "Cult", "Gangsta",
        "Top 40", "Christian Rap", "Pop/Funk", "Jungle", "Native American", "Cabaret", "New Wave", "Psychedelic", "Rave", "Showtunes", "Trailer", "Lo-Fi", "Tribal", "Acid Punk", "Acid Jazz", "Polka", "Retro", "Musical", "Rock & Roll", "Hard Rock"];
    let first = g.split(['\0', ';', '/']).map(str::trim).find(|s| !s.is_empty()).unwrap_or("");
    let num = first.trim_start_matches('(').split(')').next().unwrap_or("");
    match num.parse::<usize>() { Ok(n) if first.starts_with('(') || first == num => ID3.get(n).map(|s| s.to_string()).unwrap_or_default(), _ => first.to_string() }
}

pub struct ImportResult {
    pub tracks: Vec<Track>,
    pub playlists: Vec<(String, Vec<String>)>,
}

/// Files, folders and m3u → tracks. `progress(i, n)` is called along the way.
pub fn import_paths(paths: &[PathBuf], covers: &Path, mut progress: impl FnMut(usize, usize)) -> ImportResult {
    let _ = std::fs::create_dir_all(covers);
    let mut files = Vec::new();
    let mut playlists = Vec::new();
    for p in paths {
        if p.is_dir() {
            walk(p, &mut files);
        } else if is_audio(p) {
            files.push(p.clone());
        } else if ext(p) == "cue" {
            files.extend(crate::cue::files_of(p));
        } else if is_playlist(p) {
            let list = parse_m3u(p);
            let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            playlists.push((name, list.iter().map(|f| local_id(f)).collect::<Vec<String>>()));
            files.extend(list);
        }
    }
    let mut seen = std::collections::HashSet::new();
    files.retain(|f| seen.insert(f.clone()));
    let n = files.len();
    let base = now_ms();
    let mut tracks = Vec::with_capacity(n);
    for (i, f) in files.iter().enumerate() {
        // a single-file album with a CUE sheet next to it comes in as its songs
        match crate::cue::tracks_for(f, covers) {
            Some(songs) => {
                // an m3u that listed the whole file now points at the album's first song
                let (whole, first) = (local_id(f), songs[0].id.clone());
                for (_, ids) in playlists.iter_mut() { for id in ids.iter_mut().filter(|id| **id == whole) { *id = first.clone(); } }
                tracks.extend(songs);
            }
            None => tracks.push(read_track(f, covers)),
        }
        progress(i + 1, n);
    }
    // keep file (and album) order under "newest first"
    let len = tracks.len() as u64;
    for (k, t) in tracks.iter_mut().enumerate() { t.added_at = base + len - k as u64; }
    ImportResult { tracks, playlists }
}

#[cfg(test)]
mod watch_tests {
    use super::*;

    #[test]
    fn genres() {
        assert_eq!(clean_genre("(17)"), "Rock");
        assert_eq!(clean_genre("13"), "Pop");
        assert_eq!(clean_genre("Rock; Pop"), "Rock");
        assert_eq!(clean_genre("J-Pop\0Anime"), "J-Pop");
        assert_eq!(clean_genre("  Drum & Bass "), "Drum & Bass");
        assert_eq!(clean_genre(""), "");
        assert_eq!(clean_genre("(999)"), "");
    }

    #[test]
    fn replaygain_values() {
        assert_eq!(parse_gain("-6.53 dB"), Some(-6.53));
        assert_eq!(parse_gain("+1.20 dB"), Some(1.2));
        assert_eq!(parse_gain(" -3 "), Some(-3.0));
        assert_eq!(parse_gain("loud"), None);
        assert!(replaygain(Path::new("/no/such/file.mp3")).is_none());
        assert!(replaygain_of(Path::new("/no/such/file.mp3"), true).is_none());
    }

    #[test]
    fn album_gain_modes() {
        let t = |album: &str, artist: &str, path: &str| -> Track {
            serde_json::from_value(serde_json::json!({ "id": path, "type": "local", "title": "x", "artist": artist, "album": album, "path": path })).unwrap()
        };
        let (a1, a2) = (t("Meteora", "Linkin Park", "/m/lp/01.flac"), t("Meteora", "Linkin Park", "/m/lp/02.flac"));
        let various = t("Meteora", "Someone", "/m/va/05.flac");
        let other = t("Hybrid Theory", "Linkin Park", "/m/ht/01.flac");
        assert!(!album_gain("track", &a1, None, Some(&a2)));
        assert!(album_gain("album", &a1, None, None));
        // auto: album order → album gain, a mix → track gain
        assert!(album_gain("auto", &a2, Some(&a1), Some(&other)));
        assert!(album_gain("auto", &a1, None, Some(&a2)));
        assert!(!album_gain("auto", &a1, Some(&other), Some(&various)));
        assert!(!album_gain("auto", &t("", "A", "/x/1.mp3"), Some(&t("", "A", "/x/2.mp3")), None));
        // a compilation: other artists, but the same folder
        assert!(album_gain("auto", &t("Hits", "B", "/c/02.mp3"), Some(&t("Hits", "A", "/c/01.mp3")), None));
    }

    #[test]
    fn only_new_files_after_the_first_scan() {
        let d = std::env::temp_dir().join(format!("wavy-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Album")).unwrap();
        std::fs::write(d.join("Album/old.mp3"), b"x").unwrap();
        std::fs::write(d.join("notes.txt"), b"x").unwrap();
        assert_eq!(changed_since(&d, 0).len(), 1); // first scan: everything (audio only)
        std::thread::sleep(std::time::Duration::from_millis(30));
        let scan = now_ms();
        std::thread::sleep(std::time::Duration::from_millis(30));
        assert!(changed_since(&d, scan).is_empty());
        std::fs::write(d.join("Album/new.flac"), b"x").unwrap();
        let v = changed_since(&d, scan);
        assert_eq!(v.len(), 1);
        assert!(v[0].ends_with("new.flac"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
