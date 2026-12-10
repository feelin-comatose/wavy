//! Folder view: the library's local files arranged by the folders they sit in on disk.
//! A chain of folders with nothing but one subfolder is shown as one step ("Music/Rock/Old").
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A subfolder: what it's shown as, its full path, and how many tracks are inside (with subfolders).
#[derive(Clone, Debug, PartialEq)]
pub struct Sub {
    pub label: String,
    pub path: PathBuf,
    pub count: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub subs: Vec<Sub>,
    /// tracks right in this folder (not in subfolders), by file name
    pub tracks: Vec<String>,
}

/// Contents of `dir` (None — the top: the outermost folders that hold music).
/// `files` — (track id, file path) of the library's local tracks.
pub fn listing<'a>(files: impl IntoIterator<Item = (&'a str, &'a Path)>, dir: Option<&Path>) -> Listing {
    let files: Vec<(&str, &Path)> = files.into_iter().collect();
    let mut out = Listing::default();
    let mut direct: Vec<(&str, &Path)> = Vec::new();
    // child folder (one step below dir) → the folders under it that hold files
    let mut children: BTreeMap<PathBuf, Vec<&Path>> = BTreeMap::new();
    for (id, f) in &files {
        let Some(parent) = f.parent() else { continue };
        match dir {
            Some(d) if parent == d => direct.push((id, f)),
            Some(d) => if let Ok(rest) = parent.strip_prefix(d) {
                if let Some(first) = rest.components().next() { children.entry(d.join(first)).or_default().push(parent); }
            },
            None => {
                let first: PathBuf = parent.components().take(1).collect();
                children.entry(first).or_default().push(parent);
            }
        }
    }
    direct.sort_by_key(|(_, f)| f.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default());
    out.tracks = direct.into_iter().map(|(id, _)| id.to_string()).collect();
    for (child, parents) in children {
        // collapse: while the folder has no files of its own and only one subfolder, step into it
        let mut at = child.clone();
        loop {
            if parents.iter().any(|p| *p == at) { break; }
            let mut next: Option<PathBuf> = None;
            let mut several = false;
            for p in &parents {
                let Ok(rest) = p.strip_prefix(&at) else { continue };
                let Some(c) = rest.components().next() else { continue };
                let n = at.join(c);
                match &next { None => next = Some(n), Some(x) if *x != n => { several = true; break; } _ => {} }
            }
            match (next, several) { (Some(n), false) => at = n, _ => break }
        }
        let label = match dir {
            Some(d) => at.strip_prefix(d).unwrap_or(&at).to_string_lossy().into_owned(),
            None => at.to_string_lossy().into_owned(),
        };
        out.subs.push(Sub { label, path: at, count: parents.len() });
    }
    out.subs.sort_by_key(|s| s.label.to_lowercase());
    out
}

/// Every track in `dir` and its subfolders, in path order (for "Play all").
pub fn all_under<'a>(files: impl IntoIterator<Item = (&'a str, &'a Path)>, dir: &Path) -> Vec<String> {
    let mut v: Vec<(&str, &Path)> = files.into_iter().filter(|(_, f)| f.starts_with(dir)).collect();
    v.sort_by_key(|(_, f)| f.to_string_lossy().to_lowercase());
    v.into_iter().map(|(id, _)| id.to_string()).collect()
}

/// Where the folder view starts: the deepest folder that holds all the music (None — music sits
/// on several drives, so the top lists them).
pub fn top_dir<'a>(files: impl IntoIterator<Item = (&'a str, &'a Path)>) -> Option<PathBuf> {
    let files: Vec<(&str, &Path)> = files.into_iter().collect();
    let l = listing(files.iter().copied(), None);
    if l.subs.len() != 1 { return None; }
    let mut at = l.subs[0].path.clone();
    loop {
        let l = listing(files.iter().copied(), Some(&at));
        if !l.tracks.is_empty() || l.subs.len() != 1 { return Some(at); }
        at = l.subs[0].path.clone();
    }
}

/// Steps from the top (not included) down to `dir`, as (label, path).
pub fn crumbs<'a>(files: impl IntoIterator<Item = (&'a str, &'a Path)>, dir: &Path) -> Vec<(String, PathBuf)> {
    let files: Vec<(&str, &Path)> = files.into_iter().collect();
    let (mut out, mut at) = match top_dir(files.iter().copied()) {
        Some(t) => (vec![], t),
        None => match listing(files.iter().copied(), None).subs.into_iter().find(|s| dir.starts_with(&s.path)) {
            Some(s) => (vec![(s.label, s.path.clone())], s.path),
            None => return vec![(dir.to_string_lossy().into_owned(), dir.to_path_buf())],
        },
    };
    let Ok(rest) = dir.strip_prefix(&at) else { return vec![(dir.to_string_lossy().into_owned(), dir.to_path_buf())] };
    for c in rest.to_path_buf().components() {
        at = at.join(c);
        out.push((c.as_os_str().to_string_lossy().into_owned(), at.clone()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> Vec<(String, PathBuf)> {
        [
            ("a", "/home/u/Music/Rock/Queen/01 One.mp3"),
            ("b", "/home/u/Music/Rock/Queen/02 Two.mp3"),
            ("c", "/home/u/Music/Rock/Muse/x.flac"),
            ("d", "/home/u/Music/Pop/y.mp3"),
            ("e", "/home/u/Music/loose.mp3"),
            ("f", "/media/usb/Deep/Er/z.mp3"),
        ].iter().map(|(i, p)| (i.to_string(), PathBuf::from(p))).collect()
    }

    fn files(v: &[(String, PathBuf)]) -> impl Iterator<Item = (&str, &Path)> { v.iter().map(|(i, p)| (i.as_str(), p.as_path())) }

    #[test]
    fn top_collapses_single_chains() {
        let v = lib();
        let top = listing(files(&v), None);
        assert!(top.tracks.is_empty());
        // everything is under "/" — the view starts there (it splits into /home/u/Music and /media/usb/Deep/Er)
        assert_eq!((top.subs.len(), top.subs[0].count), (1, 6));
        assert_eq!(top_dir(files(&v)), Some(PathBuf::from("/")));
        assert_eq!(top_dir(files(&v[..5])), Some(PathBuf::from("/home/u/Music")));
        let m = listing(files(&v), Some(Path::new("/home/u/Music")));
        assert_eq!(m.tracks, vec!["e"]);
        assert_eq!(m.subs.iter().map(|s| (s.label.as_str(), s.count)).collect::<Vec<_>>(), vec![("Pop", 1), ("Rock", 3)]);
        let r = listing(files(&v), Some(Path::new("/home/u/Music/Rock")));
        assert_eq!(r.subs.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), vec!["Muse", "Queen"]);
        let q = listing(files(&v), Some(Path::new("/home/u/Music/Rock/Queen")));
        assert_eq!(q.tracks, vec!["a", "b"]);
        assert!(q.subs.is_empty());
        // "/" holds two branches: each collapsed to where it splits or has files
        let slash = listing(files(&v), Some(Path::new("/")));
        // labels use the system's separator (backslashes on Windows)
        assert_eq!(slash.subs.iter().map(|s| s.label.replace('\\', "/")).collect::<Vec<_>>(), vec!["home/u/Music", "media/usb/Deep/Er"]);
        assert_eq!(all_under(files(&v), Path::new("/home/u/Music/Rock")), vec!["c", "a", "b"]);
        let c = crumbs(files(&v[..5]), Path::new("/home/u/Music/Rock/Queen"));
        assert_eq!(c, vec![("Rock".to_string(), PathBuf::from("/home/u/Music/Rock")), ("Queen".to_string(), PathBuf::from("/home/u/Music/Rock/Queen"))]);
        assert!(crumbs(files(&v[..5]), Path::new("/home/u/Music")).is_empty());
    }
}
