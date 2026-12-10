//! Your own files on disk: renaming them from their tags, and finding songs whose file moved or was renamed
//! in a watched folder (so the song keeps its id, plays, likes and playlists).
use crate::Track;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The file name a song gets from a pattern like "{artist} - {title}" (tokens: artist, album, title, year,
/// genre), keeping its extension. Characters Windows doesn't allow become "_"; an empty token takes the
/// separators around it away ("{year} - {title}" without a year is just the title).
pub fn file_name(t: &Track, pattern: &str, ext: &str) -> String {
    let year = if t.year > 0 { t.year.to_string() } else { String::new() };
    let mut s = pattern.to_string();
    for (k, v) in [("artist", t.artist.as_str()), ("album", t.album.as_str()), ("title", t.title.as_str()), ("year", year.as_str()), ("genre", t.genre.as_str())] {
        let v: String = v.trim().chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
        s = s.replace(&format!("{{{k}}}"), &v);
    }
    // what an empty token leaves behind
    for _ in 0..3 {
        for junk in ["()", "[]", "  ", "- -", "--"] { s = s.replace(junk, if junk.contains('-') { "-" } else if junk == "  " { " " } else { "" }); }
    }
    let s = s.trim_matches(|c: char| c.is_whitespace() || "-_.,".contains(c));
    let s: String = s.chars().take(180).collect();
    let s = s.trim_end_matches(['.', ' ']);
    let stem = if s.is_empty() { "untitled" } else { s };
    if ext.is_empty() { stem.to_string() } else { format!("{stem}.{ext}") }
}

/// What renaming would do: (track id, from, to) for local songs whose name changes. Skipped: CUE songs
/// (several songs share one file), a name another song or file already has.
pub fn rename_plan(tracks: &[&Track], pattern: &str) -> Vec<(String, PathBuf, PathBuf)> {
    let mut taken: HashSet<PathBuf> = HashSet::new();
    let mut out = vec![];
    for t in tracks {
        if !t.is_local() || t.is_cue() { continue; }
        let Some(from) = t.path.as_deref().map(PathBuf::from) else { continue };
        let ext = from.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let to = from.with_file_name(file_name(t, pattern, &ext));
        if to == from { continue; }
        let key = PathBuf::from(to.to_string_lossy().to_lowercase());
        // case-only renames are fine (the same file); anything else already there is not
        let same_file = to.to_string_lossy().to_lowercase() == from.to_string_lossy().to_lowercase();
        if (!same_file && to.exists()) || !taken.insert(key) { continue; }
        out.push((t.id.clone(), from, to));
    }
    out
}

/// Renames the files (and a `.lrc` next to them). Returns the songs moved and the errors (a file in use…).
pub fn rename(plan: &[(String, PathBuf, PathBuf)]) -> (Vec<(String, PathBuf)>, Vec<String>) {
    let (mut done, mut errors) = (vec![], vec![]);
    for (id, from, to) in plan {
        match std::fs::rename(from, to) {
            Ok(()) => {
                let lrc = from.with_extension("lrc");
                if lrc.exists() { let _ = std::fs::rename(&lrc, to.with_extension("lrc")); }
                done.push((id.clone(), to.clone()));
            }
            Err(e) => errors.push(format!("{}: {e}", from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())),
        }
    }
    (done, errors)
}

/// Songs whose file is gone, matched with files that are new to the library: the same tags and length,
/// or the same file name and length. Only a one-to-one match counts. → (track id, new file)
pub fn find_moved(missing: &[&Track], fresh: &[Track]) -> Vec<(String, PathBuf)> {
    let key = |t: &Track| format!("{}\u{1}{}\u{1}{}", t.title.trim().to_lowercase(), t.artist.trim().to_lowercase(), t.album.trim().to_lowercase());
    let name = |t: &Track| t.path.as_deref().and_then(|p| Path::new(p).file_name().map(|n| n.to_string_lossy().to_lowercase()));
    let close = |a: &Track, b: &Track| (a.duration - b.duration).abs() < 1.5;
    let fits = |m: &Track, f: &Track| close(m, f) && (key(m) == key(f) || (name(m).is_some() && name(m) == name(f)));
    let mut out = vec![];
    for m in missing {
        let found: Vec<&Track> = fresh.iter().filter(|f| fits(m, f)).collect();
        if found.len() != 1 { continue; }
        // and that file fits no other missing song
        if missing.iter().filter(|o| fits(o, found[0])).count() != 1 { continue; }
        if let Some(p) = &found[0].path { out.push((m.id.clone(), PathBuf::from(p))); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, path: &str, title: &str, artist: &str, album: &str, year: u32, dur: f64) -> Track {
        serde_json::from_value(serde_json::json!({"id": id, "type": "local", "path": path, "title": title, "artist": artist, "album": album, "year": year, "duration": dur})).unwrap()
    }

    #[test]
    fn names_from_tags() {
        let a = t("1", "/m/x.mp3", "Kukushka", "Kino", "Chorny albom", 1990, 200.0);
        assert_eq!(file_name(&a, "{artist} - {title}", "mp3"), "Kino - Kukushka.mp3");
        assert_eq!(file_name(&a, "{year} - {album} - {title}", "flac"), "1990 - Chorny albom - Kukushka.flac");
        let b = t("2", "/m/y.mp3", "What? / Why: <yes>", "AC/DC", "", 0, 1.0);
        assert_eq!(file_name(&b, "{artist} - {title}", "mp3"), "AC_DC - What_ _ Why_ _yes.mp3");
        // empty tokens take their separators along
        assert_eq!(file_name(&b, "{year} - {title}", ""), "What_ _ Why_ _yes");
        assert_eq!(file_name(&b, "{title} ({album})", "ogg"), "What_ _ Why_ _yes.ogg");
        assert_eq!(file_name(&t("3", "", "", "", "", 0, 0.0), "{album} - {title}", "mp3"), "untitled.mp3");
    }

    #[test]
    fn renames_files() {
        let dir = std::env::temp_dir().join(format!("wavy-org-{}", crate::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        for n in ["01.mp3", "01.lrc", "02.mp3", "Kino - B.mp3", "03.mp3"] { std::fs::write(dir.join(n), n).unwrap(); }
        let a = t("a", &p("01.mp3"), "A", "Kino", "", 0, 1.0);
        let b = t("b", &p("02.mp3"), "B", "Kino", "", 0, 1.0); // its new name is taken
        let c = t("c", &p("03.mp3"), "A", "Kino", "", 0, 1.0); // the same name as a: only the first one gets it
        let plan = rename_plan(&[&a, &b, &c], "{artist} - {title}");
        assert_eq!(plan.len(), 1);
        let (done, errors) = rename(&plan);
        assert!(errors.is_empty());
        assert_eq!(done, vec![("a".to_string(), dir.join("Kino - A.mp3"))]);
        assert!(dir.join("Kino - A.lrc").exists() && !dir.join("01.mp3").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn moved_files() {
        let gone = [t("a", "/m/old/a.mp3", "A", "X", "Al", 0, 100.0), t("b", "/m/b.mp3", "B", "X", "", 0, 50.0), t("c", "/m/c.mp3", "C", "Y", "", 0, 70.0), t("d", "/m/d1.mp3", "D", "Y", "", 0, 80.0), t("e", "/m/d2.mp3", "D", "Y", "", 0, 80.0)];
        let fresh = [
            t("n1", "/m/new/a.mp3", "A", "X", "Al", 0, 100.4), // moved
            t("n2", "/m/renamed.mp3", "b", "x", "", 0, 50.0),  // renamed, same tags
            t("n3", "/m/c.flac", "C", "Y", "", 0, 120.0),      // another length: not the same song
            t("n4", "/m/d.mp3", "D", "Y", "", 0, 80.0),        // fits two missing songs: unsure
        ];
        let missing: Vec<&Track> = gone.iter().collect();
        let mut m = find_moved(&missing, &fresh);
        m.sort();
        assert_eq!(m, vec![("a".to_string(), PathBuf::from("/m/new/a.mp3")), ("b".to_string(), PathBuf::from("/m/renamed.mp3"))]);
    }
}
