//! Audiobooks: which tracks are books, their chapters (read from the file) and where the listener stopped.
//!
//! A book is a local track with `Track::book` set: on import for `.m4b` files and files tagged with an audiobook
//! genre, or by hand ("Move to Audiobooks"). Books stay out of the music (library list, shuffle, smart playlists,
//! Recap, scrobbling). The tracks of one album make one book (a book split into files); a track without an album
//! is a book by itself. Where each track stopped is `Library::bookmarks`.
use crate::store::Library;
use crate::Track;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Genres that mean a book (compared lowercased, as a substring).
const BOOK_GENRES: &[&str] = &["audiobook", "audio book", "audiobuch", "hörbuch", "horbuch", "аудиокнига", "livre audio", "audiolibro", "audiolivro", "spoken word"];

/// Whether a newly imported file is a book: an `.m4b`, or an audiobook genre.
pub fn looks_like_book(path: Option<&str>, genre: &str) -> bool {
    let g = genre.to_lowercase();
    path.is_some_and(|p| p.to_lowercase().ends_with(".m4b")) || BOOK_GENRES.iter().any(|b| g.contains(b))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    /// seconds from the start of the file
    pub start: f64,
    pub title: String,
}

/// Where a track of a book stopped.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    /// seconds
    #[serde(default)]
    pub pos: f64,
    /// when it was last listened to, ms
    #[serde(default)]
    pub at: u64,
    /// listened to the end
    #[serde(default)]
    pub done: bool,
}

/// A book: one or more tracks (in order).
#[derive(Clone, Debug)]
pub struct Book {
    /// the album's key (`a:<author>|<album>`), or the track id for a single file
    pub key: String,
    pub title: String,
    pub author: String,
    pub cover: Option<String>,
    pub tracks: Vec<String>,
    pub duration: f64,
}

/// How far a book is.
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    /// the track to continue with, and where in it
    pub track: String,
    pub pos: f64,
    /// seconds listened, counting the earlier files of the book
    pub listened: f64,
    pub done: bool,
    /// last listened, ms (0 — never)
    pub at: u64,
}

fn album_key(t: &Track) -> String { format!("a:{}|{}", t.artist.trim().to_lowercase(), t.album.trim().to_lowercase()) }

/// The library's books, the one listened to last first, then the newest.
pub fn books(lib: &Library) -> Vec<Book> {
    let mut groups: HashMap<String, Vec<&Track>> = HashMap::new();
    for t in lib.tracks.values().filter(|t| t.book) {
        let key = if t.album.trim().is_empty() { t.id.clone() } else { album_key(t) };
        groups.entry(key).or_default().push(t);
    }
    let mut out: Vec<Book> = groups.into_iter().map(|(key, mut v)| {
        // file order (parts are usually numbered), then CUE order, then when added
        v.sort_by(|a, b| a.path.cmp(&b.path).then(a.offset.total_cmp(&b.offset)).then(a.added_at.cmp(&b.added_at)));
        let first = v[0];
        let title = if first.album.trim().is_empty() { first.title.clone() } else { first.album.clone() };
        Book {
            key, title, author: first.artist.clone(), cover: v.iter().find_map(|t| t.cover.clone()),
            duration: v.iter().map(|t| t.duration).sum(), tracks: v.iter().map(|t| t.id.clone()).collect(),
        }
    }).collect();
    let last = |b: &Book| b.tracks.iter().filter_map(|id| lib.bookmarks.get(id)).map(|m| m.at).max().unwrap_or(0);
    let added = |b: &Book| b.tracks.iter().filter_map(|id| lib.tracks.get(id)).map(|t| t.added_at).max().unwrap_or(0);
    out.sort_by(|a, b| last(b).cmp(&last(a)).then(added(b).cmp(&added(a))).then(a.title.cmp(&b.title)));
    out
}

/// The book a track belongs to.
pub fn book_of<'a>(books: &'a [Book], id: &str) -> Option<&'a Book> { books.iter().find(|b| b.tracks.iter().any(|t| t == id)) }

pub fn progress(lib: &Library, b: &Book) -> Progress {
    let mark = |id: &str| lib.bookmarks.get(id).cloned().unwrap_or_default();
    let dur = |id: &str| lib.tracks.get(id).map(|t| t.duration).unwrap_or(0.0);
    let at = b.tracks.iter().map(|id| mark(id).at).max().unwrap_or(0);
    // the file listened to last; once it's finished, the one after it
    let mut i = b.tracks.iter().enumerate().max_by_key(|(i, id)| (mark(id).at, std::cmp::Reverse(*i))).map(|(i, _)| i).unwrap_or(0);
    if at == 0 { i = 0; }
    let done = at > 0 && b.tracks[i..].iter().all(|id| mark(id).done);
    if mark(&b.tracks[i]).done && i + 1 < b.tracks.len() { i += 1; }
    let pos = if mark(&b.tracks[i]).done { 0.0 } else { mark(&b.tracks[i]).pos };
    let listened = if done { b.duration } else { b.tracks[..i].iter().map(|id| dur(id)).sum::<f64>() + pos };
    Progress { track: b.tracks[i].clone(), pos, listened, done, at }
}

/// The chapter playing at `pos` (index), if the file has chapters.
pub fn chapter_at(chs: &[Chapter], pos: f64) -> Option<usize> {
    if chs.is_empty() { return None; }
    Some(chs.iter().rposition(|c| c.start <= pos + 0.05).unwrap_or(0))
}

/// Chapters stored in a file: MP4/M4B (Nero `chpl` or a QuickTime chapter track), MP3 (ID3v2 `CHAP`),
/// FLAC/Ogg/Opus (`CHAPTERxxx` comments). Empty when there are none.
pub fn chapters(path: &Path) -> Vec<Chapter> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut v = match ext.as_str() {
        "m4b" | "m4a" | "mp4" | "m4v" | "mov" | "aac" | "alac" => std::fs::File::open(path).ok().and_then(|mut f| mp4_chapters(&mut f)).unwrap_or_default(),
        "mp3" => std::fs::File::open(path).ok().and_then(|mut f| id3_chapters(&mut f)).unwrap_or_default(),
        "flac" | "ogg" | "oga" | "opus" => vorbis_chapters(path),
        _ => vec![],
    };
    v.sort_by(|a, b| a.start.total_cmp(&b.start));
    v.dedup_by(|b, a| (a.start - b.start).abs() < 0.001);
    for (i, c) in v.iter_mut().enumerate() { if c.title.trim().is_empty() { c.title = lf!("Глава {}", "Chapter {}", i + 1); } }
    v
}

// ---------- MP4 ----------

fn be32(b: &[u8], i: usize) -> Option<u32> { Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?)) }
fn be64(b: &[u8], i: usize) -> Option<u64> { Some(u64::from_be_bytes(b.get(i..i + 8)?.try_into().ok()?)) }

/// Boxes directly inside `b`: (type, payload).
fn boxes(b: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 8 <= b.len() {
        let Some(size) = be32(b, i) else { break };
        let kind: [u8; 4] = b[i + 4..i + 8].try_into().unwrap();
        let (head, size) = match size { 1 => (16, be64(b, i + 8).unwrap_or(0) as usize), 0 => (8, b.len() - i), s => (8, s as usize) };
        if size < head || i + size > b.len() { break; }
        out.push((kind, &b[i + head..i + size]));
        i += size;
    }
    out
}

fn child<'a>(b: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> { boxes(b).into_iter().find(|(k, _)| k == kind).map(|(_, p)| p) }
fn path<'a>(b: &'a [u8], kinds: &[&[u8; 4]]) -> Option<&'a [u8]> { kinds.iter().try_fold(b, |b, k| child(b, k)) }

/// The `moov` box, read from a file (it may sit after a big `mdat`).
fn read_moov<R: Read + Seek>(f: &mut R) -> Option<Vec<u8>> {
    let len = f.seek(SeekFrom::End(0)).ok()?;
    let mut at = 0u64;
    while at + 8 <= len {
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let mut size = u32::from_be_bytes(h[..4].try_into().unwrap()) as u64;
        let mut head = 8;
        if size == 1 { f.read_exact(&mut h[8..]).ok()?; size = u64::from_be_bytes(h[8..].try_into().unwrap()); head = 16; }
        if size == 0 { size = len - at; }
        if size < head { return None; }
        if &h[4..8] == b"moov" {
            if size > 64 << 20 { return None; }
            let mut v = vec![0u8; (size - head) as usize];
            f.read_exact(&mut v).ok()?;
            return Some(v);
        }
        at += size;
    }
    None
}

fn mp4_chapters<R: Read + Seek>(f: &mut R) -> Option<Vec<Chapter>> {
    let moov = read_moov(f)?;
    // QuickTime chapter track first: it's what most audiobook tools write, with the real titles
    let qt = qt_chapters(f, &moov).unwrap_or_default();
    if !qt.is_empty() { return Some(qt); }
    let chpl = path(&moov, &[b"udta", b"chpl"])?;
    nero_chapters(chpl)
}

/// Nero `chpl`: version, flags, [4 bytes in version 1], count, then (start in 100 ns, title length, title).
fn nero_chapters(b: &[u8]) -> Option<Vec<Chapter>> {
    let mut i = 4 + if b.first() == Some(&1) { 4 } else { 0 };
    let n = *b.get(i)? as usize;
    i += 1;
    let mut v = Vec::new();
    for _ in 0..n {
        let start = be64(b, i)? as f64 / 1e7;
        let len = *b.get(i + 8)? as usize;
        let title = String::from_utf8_lossy(b.get(i + 9..i + 9 + len)?).trim().to_string();
        v.push(Chapter { start, title });
        i += 9 + len;
    }
    Some(v)
}

fn track_id(trak: &[u8]) -> Option<u32> {
    let tkhd = child(trak, b"tkhd")?;
    be32(tkhd, if tkhd.first() == Some(&1) { 4 + 16 } else { 4 + 8 })
}

/// The text track that `tref/chap` of another track points to: its samples are the chapter titles.
fn qt_chapters<R: Read + Seek>(f: &mut R, moov: &[u8]) -> Option<Vec<Chapter>> {
    let traks: Vec<&[u8]> = boxes(moov).into_iter().filter(|(k, _)| k == b"trak").map(|(_, p)| p).collect();
    let chap = traks.iter().find_map(|t| path(t, &[b"tref", b"chap"]).and_then(|c| be32(c, 0)))?;
    let trak = traks.iter().find(|t| track_id(t) == Some(chap))?;
    let mdia = child(trak, b"mdia")?;
    let mdhd = child(mdia, b"mdhd")?;
    let scale = be32(mdhd, if mdhd.first() == Some(&1) { 4 + 16 } else { 4 + 8 })? as f64;
    let stbl = path(mdia, &[b"minf", b"stbl"])?;
    // sample times
    let stts = child(stbl, b"stts")?;
    let mut times = Vec::new();
    let mut t = 0u64;
    for e in 0..be32(stts, 4)? as usize {
        let (n, d) = (be32(stts, 8 + e * 8)?, be32(stts, 12 + e * 8)?);
        for _ in 0..n.min(10_000) { times.push(t); t += d as u64; }
    }
    // sample sizes
    let stsz = child(stbl, b"stsz")?;
    let (fixed, count) = (be32(stsz, 4)?, be32(stsz, 8)? as usize);
    let sizes: Vec<u32> = (0..count.min(10_000)).map(|i| if fixed > 0 { Some(fixed) } else { be32(stsz, 12 + i * 4) }).collect::<Option<_>>()?;
    // chunk offsets, and how many samples each chunk holds
    let offsets: Vec<u64> = if let Some(co) = child(stbl, b"stco") {
        (0..be32(co, 4)? as usize).map(|i| be32(co, 8 + i * 4).map(u64::from)).collect::<Option<_>>()?
    } else {
        let co = child(stbl, b"co64")?;
        (0..be32(co, 4)? as usize).map(|i| be64(co, 8 + i * 8)).collect::<Option<_>>()?
    };
    let stsc = child(stbl, b"stsc")?;
    let runs: Vec<(u32, u32)> = (0..be32(stsc, 4)? as usize).map(|i| Some((be32(stsc, 8 + i * 12)?, be32(stsc, 12 + i * 12)?))).collect::<Option<_>>()?;
    let mut v = Vec::new();
    let mut s = 0usize;
    for (c, off) in offsets.iter().enumerate() {
        let per = runs.iter().rev().find(|r| r.0 as usize <= c + 1).map(|r| r.1).unwrap_or(1) as usize;
        let mut at = *off;
        for _ in 0..per {
            let (Some(&size), Some(&time)) = (sizes.get(s), times.get(s)) else { break };
            f.seek(SeekFrom::Start(at)).ok()?;
            let mut buf = vec![0u8; size.min(4096) as usize];
            f.read_exact(&mut buf).ok()?;
            let len = (u16::from_be_bytes([*buf.first()?, *buf.get(1)?]) as usize).min(buf.len() - 2);
            v.push(Chapter { start: time as f64 / scale, title: text16_or_8(&buf[2..2 + len]) });
            at += size as u64;
            s += 1;
        }
    }
    Some(v)
}

/// QuickTime text: UTF-16 when it starts with a byte order mark, UTF-8 otherwise.
fn text16_or_8(b: &[u8]) -> String {
    match b {
        [0xFE, 0xFF, r @ ..] => utf16(r, true),
        [0xFF, 0xFE, r @ ..] => utf16(r, false),
        _ => String::from_utf8_lossy(b).into_owned(),
    }.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string()
}

fn utf16(b: &[u8], big: bool) -> String {
    let u: Vec<u16> = b.chunks_exact(2).map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
    String::from_utf16_lossy(&u)
}

// ---------- ID3v2 ----------

fn syncsafe(b: &[u8]) -> usize { b.iter().take(4).fold(0usize, |a, &x| (a << 7) | (x & 0x7F) as usize) }

fn id3_chapters<R: Read>(f: &mut R) -> Option<Vec<Chapter>> {
    let mut h = [0u8; 10];
    f.read_exact(&mut h).ok()?;
    if &h[..3] != b"ID3" || !(3..=4).contains(&h[3]) { return None; }
    let (ver, flags) = (h[3], h[5]);
    let mut body = vec![0u8; syncsafe(&h[6..10])];
    f.read_exact(&mut body).ok()?;
    if ver == 3 && flags & 0x80 != 0 { body = unsync(&body); }
    let mut i = 0;
    if flags & 0x40 != 0 { i = if ver == 4 { syncsafe(&body) } else { be32(&body, 0)? as usize + 4 }; }
    let mut v: Vec<Chapter> = frames(&body[i.min(body.len())..], ver).into_iter().filter(|(id, _)| id == b"CHAP").filter_map(|(_, p)| {
        let z = p.iter().position(|&c| c == 0)?;
        let start = be32(p, z + 1)? as f64 / 1000.0;
        let title = frames(p.get(z + 17..)?, ver).into_iter().find(|(id, _)| id == b"TIT2").map(|(_, t)| id3_text(t)).unwrap_or_default();
        Some(Chapter { start, title })
    }).collect();
    v.sort_by(|a, b| a.start.total_cmp(&b.start));
    Some(v)
}

fn unsync(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    for (i, &x) in b.iter().enumerate() { if !(x == 0 && i > 0 && b[i - 1] == 0xFF) { out.push(x); } }
    out
}

fn frames(b: &[u8], ver: u8) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 10 <= b.len() && b[i] != 0 {
        let id: [u8; 4] = b[i..i + 4].try_into().unwrap();
        let size = if ver == 4 { syncsafe(&b[i + 4..i + 8]) } else { be32(b, i + 4).unwrap_or(0) as usize };
        if i + 10 + size > b.len() { break; }
        out.push((id, &b[i + 10..i + 10 + size]));
        i += 10 + size;
    }
    out
}

fn id3_text(b: &[u8]) -> String {
    let Some((&enc, t)) = b.split_first() else { return String::new() };
    let s = match enc {
        0 => t.iter().map(|&c| c as char).collect(),
        1 => match t { [0xFE, 0xFF, r @ ..] => utf16(r, true), [0xFF, 0xFE, r @ ..] => utf16(r, false), r => utf16(r, false) },
        2 => utf16(t, true),
        _ => String::from_utf8_lossy(t).into_owned(),
    };
    s.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string()
}

// ---------- Vorbis comments ----------

/// `CHAPTER001=00:00:00.000` with `CHAPTER001NAME=Title`.
fn vorbis_chapters(path: &Path) -> Vec<Chapter> {
    use lofty::file::AudioFile;
    use lofty::config::ParseOptions;
    let Ok(mut f) = std::fs::File::open(path) else { return vec![] };
    let opts = ParseOptions::new().read_properties(false).read_cover_art(false);
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let vc = match ext.as_str() {
        "flac" => lofty::flac::FlacFile::read_from(&mut f, opts).ok().and_then(|x| x.vorbis_comments().cloned()),
        "opus" => lofty::ogg::OpusFile::read_from(&mut f, opts).ok().map(|x| x.vorbis_comments().clone()),
        _ => lofty::ogg::VorbisFile::read_from(&mut f, opts).ok().map(|x| x.vorbis_comments().clone()),
    };
    let Some(vc) = vc else { return vec![] };
    let mut times: HashMap<String, f64> = HashMap::new();
    let mut names: HashMap<String, String> = HashMap::new();
    for (k, val) in vc.items() {
        let k = k.to_uppercase();
        let Some(rest) = k.strip_prefix("CHAPTER") else { continue };
        if let Some(n) = rest.strip_suffix("NAME") { names.insert(n.to_string(), val.trim().to_string()); }
        else if rest.chars().all(|c| c.is_ascii_digit()) { if let Some(t) = clock(val) { times.insert(rest.to_string(), t); } }
    }
    times.into_iter().map(|(n, start)| Chapter { start, title: names.remove(&n).unwrap_or_default() }).collect()
}

/// "01:02:03.500" → seconds.
fn clock(s: &str) -> Option<f64> {
    s.trim().split(':').try_fold(0.0, |a, p| p.trim().parse::<f64>().ok().map(|x| a * 60.0 + x))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn detects_books() {
        assert!(looks_like_book(Some("/b/Dune.m4b"), ""));
        assert!(looks_like_book(Some("/b/01.mp3"), "Audiobook"));
        assert!(looks_like_book(None, "Аудиокнига"));
        assert!(!looks_like_book(Some("/m/song.m4a"), "Rock"));
    }

    #[test]
    fn reads_nero_chapters() {
        let mut chpl = vec![1, 0, 0, 0, 0, 0, 0, 0, 2];
        for (t, name) in [(0u64, "Intro"), (615_000_000u64, "Глава 1")] {
            chpl.extend_from_slice(&t.to_be_bytes());
            chpl.push(name.len() as u8);
            chpl.extend_from_slice(name.as_bytes());
        }
        let file = [bx(b"ftyp", b"M4B \0\0\0\0"), bx(b"mdat", &[0; 100]), bx(b"moov", &bx(b"udta", &bx(b"chpl", &chpl)))].concat();
        let v = mp4_chapters(&mut Cursor::new(file)).unwrap();
        assert_eq!(v, vec![Chapter { start: 0.0, title: "Intro".into() }, Chapter { start: 61.5, title: "Глава 1".into() }]);
    }

    #[test]
    fn reads_quicktime_chapter_track() {
        // the text samples live in mdat, at offset 8 of the file
        let samples: Vec<Vec<u8>> = ["One", "Two", "Three"].iter().map(|s| [(s.len() as u16).to_be_bytes().to_vec(), s.as_bytes().to_vec()].concat()).collect();
        let mdat = bx(b"mdat", &samples.concat());
        let full = |v: &[u8]| [vec![0, 0, 0, 0], v.to_vec()].concat();
        let n32 = |xs: &[u32]| xs.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<u8>>();
        let tkhd = |id: u32| bx(b"tkhd", &full(&n32(&[0, 0, id, 0, 0])));
        let stbl = [
            bx(b"stts", &full(&n32(&[2, 2, 1000, 1, 500]))),           // samples at 0, 1000, 2000 (timescale 1000)
            bx(b"stsz", &full(&n32(&[0, 3, samples[0].len() as u32, samples[1].len() as u32, samples[2].len() as u32]))),
            bx(b"stsc", &full(&n32(&[1, 1, 3, 1]))),                   // one chunk with all three
            bx(b"stco", &full(&n32(&[1, 8]))),
        ].concat();
        let mdhd = bx(b"mdhd", &full(&n32(&[0, 0, 1000, 2500, 0])));
        let text = bx(b"trak", &[tkhd(2), bx(b"mdia", &[mdhd, bx(b"minf", &bx(b"stbl", &stbl))].concat())].concat());
        let audio = bx(b"trak", &[tkhd(1), bx(b"tref", &bx(b"chap", &2u32.to_be_bytes()))].concat());
        let file = [mdat, bx(b"moov", &[audio, text].concat())].concat();
        let v = mp4_chapters(&mut Cursor::new(file)).unwrap();
        assert_eq!(v.iter().map(|c| (c.start, c.title.as_str())).collect::<Vec<_>>(), vec![(0.0, "One"), (1.0, "Two"), (2.0, "Three")]);
    }

    #[test]
    fn reads_id3_chapters() {
        let frame = |id: &[u8; 4], p: &[u8]| [id.to_vec(), (p.len() as u32).to_be_bytes().to_vec(), vec![0, 0], p.to_vec()].concat();
        let chap = |eid: &str, start: u32, title: &str| {
            let tit2 = frame(b"TIT2", &[&[3u8][..], title.as_bytes()].concat());
            frame(b"CHAP", &[eid.as_bytes(), &[0], &start.to_be_bytes(), &(start + 1000).to_be_bytes(), &[0xFF; 8], &tit2].concat())
        };
        let body = [chap("ch1", 90_500, "Второй"), chap("ch0", 0, "First")].concat();
        let size = body.len();
        let ss = [(size >> 21) as u8 & 0x7F, (size >> 14) as u8 & 0x7F, (size >> 7) as u8 & 0x7F, size as u8 & 0x7F];
        let tag = [b"ID3".to_vec(), vec![3, 0, 0], ss.to_vec(), body].concat();
        let v = id3_chapters(&mut Cursor::new(tag)).unwrap();
        assert_eq!(v, vec![Chapter { start: 0.0, title: "First".into() }, Chapter { start: 90.5, title: "Второй".into() }]);
    }

    #[test]
    fn finds_the_chapter() {
        let chs: Vec<Chapter> = [0.0, 60.0, 120.0].iter().map(|&s| Chapter { start: s, title: String::new() }).collect();
        assert_eq!(chapter_at(&chs, 0.0), Some(0));
        assert_eq!(chapter_at(&chs, 59.9), Some(0));
        assert_eq!(chapter_at(&chs, 60.0), Some(1));
        assert_eq!(chapter_at(&chs, 500.0), Some(2));
        assert_eq!(chapter_at(&[], 5.0), None);
        assert_eq!(clock("01:02:03.5"), Some(3723.5));
    }

    fn track(id: &str, album: &str, path: &str, dur: f64) -> Track {
        Track { id: id.into(), kind: "local".into(), path: Some(path.into()), title: id.into(), artist: "Author".into(), album: album.into(), duration: dur, book: true, ..Default::default() }
    }

    #[test]
    fn groups_and_progress() {
        let mut lib = Library::default();
        for t in [track("p2", "Big Book", "/b/02.mp3", 100.0), track("p1", "Big Book", "/b/01.mp3", 100.0), track("solo", "", "/b/solo.m4b", 50.0)] { lib.tracks.insert(t.id.clone(), t); }
        lib.tracks.insert("song".into(), Track { id: "song".into(), kind: "local".into(), ..Default::default() });
        let bs = books(&lib);
        assert_eq!(bs.len(), 2);
        let big = bs.iter().find(|b| b.title == "Big Book").unwrap();
        assert_eq!(big.tracks, vec!["p1", "p2"]);
        assert_eq!(big.duration, 200.0);
        assert_eq!(progress(&lib, big), Progress { track: "p1".into(), pos: 0.0, listened: 0.0, done: false, at: 0 });
        lib.bookmarks.insert("p1".into(), Bookmark { pos: 0.0, at: 5, done: true });
        assert_eq!(progress(&lib, big), Progress { track: "p2".into(), pos: 0.0, listened: 100.0, done: false, at: 5 });
        lib.bookmarks.insert("p2".into(), Bookmark { pos: 40.0, at: 6, done: false });
        assert_eq!(progress(&lib, big).listened, 140.0);
        lib.bookmarks.insert("p2".into(), Bookmark { pos: 0.0, at: 7, done: true });
        assert!(progress(&lib, big).done);
        // the book listened to last comes first
        assert_eq!(books(&lib)[0].title, "Big Book");
        assert_eq!(book_of(&bs, "solo").unwrap().title, "solo");
    }
}
