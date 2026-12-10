//! ffmpeg for video and audio the built-in decoder can't handle (HEVC/H.265, 10-bit H.264, VP9, AV1,
//! Opus/AC3/DTS/TrueHD audio). It's a minimal build (scripts/build-ffmpeg.sh, a few MB) from Wavy's releases:
//! downloaded once, and only when first needed. H.264 still plays without it.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

/// Prefix of the "ffmpeg needed" error text (video/audio in a format the built-in decoder can't handle).
pub const NEED: &str = "NEED_FFMPEG:";

/// "ffmpeg needed" error → human-readable text.
pub fn human(err: &str) -> &str { err.strip_prefix(NEED).unwrap_or(err) }

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Missing,
    Downloading(u8),
    Ready(PathBuf),
    Failed(String),
}

#[derive(Clone)]
pub struct Ffmpeg {
    bin_dir: PathBuf,
    state: Arc<Mutex<State>>,
}

fn exe() -> &'static str { if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" } }

/// Where Linux and macOS users get ffmpeg (Wavy downloads its own only on Windows).
fn install_hint() -> &'static str {
    if cfg!(target_os = "macos") { l!("поставь ffmpeg через Homebrew (brew install ffmpeg)", "install ffmpeg with Homebrew (brew install ffmpeg)") }
    else { l!("поставь ffmpeg из пакетов системы (apt install ffmpeg)", "install ffmpeg from your system packages (apt install ffmpeg)") }
}

impl Ffmpeg {
    /// Looks for an existing ffmpeg: data_dir/bin/codecs/, then PATH. Downloads nothing.
    ///
    /// A separate folder isn't a whim: yt-dlp looks for ffmpeg next to itself (in bin/) and, on finding our stripped-down
    /// build, tries to remux downloads with it — and fails ("Error splitting the argument list").
    pub fn new(bin_dir: PathBuf) -> Self {
        let bin_dir = bin_dir.join("codecs");
        let local = bin_dir.join(exe());
        // builds 16–17 put ffmpeg straight into bin/ — move it
        if let Some(old) = bin_dir.parent().map(|d| d.join(exe())).filter(|p| p.exists()) {
            let _ = std::fs::create_dir_all(&bin_dir);
            if std::fs::rename(&old, &local).is_err() { let _ = std::fs::remove_file(&old); }
        }
        // old copies that couldn't be deleted during an update (Windows won't delete a running exe)
        if let Ok(rd) = std::fs::read_dir(&bin_dir) {
            for e in rd.flatten() { if e.file_name().to_string_lossy().starts_with("ffmpeg.old") { let _ = std::fs::remove_file(e.path()); } }
        }
        let works = |p: &Path| cmd(p).arg("-version").output().is_ok_and(|o| o.status.success());
        // an app started from Finder doesn't get the shell's PATH, so Homebrew's folders are checked by name
        let system = if cfg!(windows) { None } else { ["ffmpeg", "/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"].into_iter().map(PathBuf::from).find(|p| works(p)) };
        let state = if local.exists() { State::Ready(local) }
            else if let Some(p) = system { State::Ready(p) }
            else { State::Missing };
        Self { bin_dir, state: Arc::new(Mutex::new(state)) }
    }

    pub fn state(&self) -> State { self.state.lock().unwrap().clone() }
    pub fn path(&self) -> Option<PathBuf> { match self.state() { State::Ready(p) => Some(p), _ => None } }

    /// Download in the background if missing (calling again during the download does nothing).
    pub fn install_background(&self, on_change: impl Fn() + Send + 'static) {
        {
            let mut st = self.state.lock().unwrap();
            if matches!(*st, State::Ready(_) | State::Downloading(_)) { return; }
            if !cfg!(windows) { *st = State::Failed(install_hint().into()); return; }
            *st = State::Downloading(0);
        }
        let (state, dir) = (self.state.clone(), self.bin_dir.clone());
        std::thread::Builder::new().name("ffmpeg-install".into()).spawn(move || {
            let r = download(&dir, |p| { *state.lock().unwrap() = State::Downloading(p); on_change(); });
            crate::log(&format!("ffmpeg: {}", match &r { Ok(p) => format!("скачан в {}", p.display()), Err(e) => lf!("ошибка: {e}", "error: {e}") }));
            *state.lock().unwrap() = match r { Ok(p) => State::Ready(p), Err(e) => State::Failed(e) };
            on_change();
        }).ok();
    }

    /// Our own ffmpeg (Windows) is there but too old for this file's format: true. Linux and macOS use the system's.
    /// Only once per run: if even the newest build lacks the decoder, it isn't downloaded again and again.
    pub fn outdated_for(&self, file: &Path) -> bool {
        let Some(dec) = decoder_for(file) else { return false };
        cfg!(windows) && !UPGRADED.load(std::sync::atomic::Ordering::Relaxed) && matches!(self.state(), State::Ready(p) if !has_decoder(&p, dec))
    }

    /// Forget the old ffmpeg (`outdated_for`): the state goes back to Missing, so the usual download fetches the newest.
    pub fn mark_outdated(&self) {
        UPGRADED.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut st = self.state.lock().unwrap();
        if matches!(*st, State::Ready(_)) { *st = State::Missing; }
    }

    /// ffmpeg with an MP3 encoder (export). Waits for an ongoing download; if the existing ffmpeg is old and lacks MP3 (builds
    /// before 23), downloads a new one. Blocking: call from a background thread.
    pub fn ready_with_mp3(&self, progress: impl Fn(u8)) -> Result<PathBuf, String> {
        loop {
            {
                let mut st = self.state.lock().unwrap();
                match &*st {
                    State::Downloading(_) => {}
                    State::Ready(p) if has_encoder(p, "libmp3lame") => return Ok(p.clone()),
                    _ if !cfg!(windows) => return Err(lf!("нужен ffmpeg с кодировщиком MP3 — {}", "ffmpeg with an MP3 encoder is needed — {}", install_hint())),
                    _ => { *st = State::Downloading(0); break; }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        let r = download(&self.bin_dir, |p| { *self.state.lock().unwrap() = State::Downloading(p); progress(p); });
        crate::log(&format!("ffmpeg (MP3): {}", match &r { Ok(p) => lf!("скачан в {}", "downloaded to {}", p.display()), Err(e) => lf!("ошибка: {e}", "error: {e}") }));
        let had_old = self.bin_dir.join(exe());
        *self.state.lock().unwrap() = match &r { Ok(p) => State::Ready(p.clone()), Err(_) if had_old.exists() => State::Ready(had_old), Err(e) => State::Failed(e.clone()) };
        let p = r?;
        if has_encoder(&p, "libmp3lame") { Ok(p) } else { Err(l!("в декодере с сайта ещё нет MP3 — новая сборка Wavy выйдет через несколько минут, попробуй позже", "the decoder from the site doesn't have MP3 yet — a new Wavy build will be out in a few minutes, try later").into()) }
    }
}

/// Audio formats only ffmpeg plays, by file extension → the decoder they need. Builds before these were added
/// lack them, so `outdated_for` asks for a newer one.
pub const EXTRA_AUDIO: &[(&str, &str)] = &[
    ("ape", "ape"), ("wv", "wavpack"), ("dsf", "dsd_lsbf_planar"), ("dff", "dsd_msbf"), ("wma", "wmav2"),
    ("tta", "tta"), ("mpc", "mpc8"), ("ac3", "ac3"), ("dts", "dca"), ("mka", "opus"),
];

static UPGRADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The decoder a file needs from ffmpeg, if its format is one only ffmpeg plays.
pub fn decoder_for(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    EXTRA_AUDIO.iter().find(|(e, _)| *e == ext).map(|(_, d)| *d)
}

/// Whether this ffmpeg has decoder `name` (asked once per binary and decoder).
pub fn has_decoder(bin: &Path, name: &str) -> bool {
    // keyed by the file's size too: a newer build downloaded over the old one is asked again
    static SEEN: Mutex<Vec<(PathBuf, u64, String, bool)>> = Mutex::new(Vec::new());
    let len = std::fs::metadata(bin).map(|m| m.len()).unwrap_or(0);
    if let Some(r) = SEEN.lock().unwrap().iter().find(|(b, l, n, _)| b == bin && *l == len && n == name).map(|x| x.3) { return r; }
    let r = cmd(bin).args(["-hide_banner", "-h", &format!("decoder={name}")]).output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("Decoder {name}")));
    SEEN.lock().unwrap().push((bin.to_path_buf(), len, name.to_string(), r));
    r
}

/// Length of a file as ffmpeg reads it ("Duration: 00:03:21.12" in its report); for formats the tag reader doesn't know.
pub fn probe_duration(bin: &Path, file: &Path) -> Option<f64> {
    let out = cmd(bin).args(["-hide_banner", "-nostdin", "-i"]).arg(file).output().ok()?;
    parse_duration(&String::from_utf8_lossy(&out.stderr))
}

fn parse_duration(report: &str) -> Option<f64> {
    let d = report.split("Duration: ").nth(1)?.split(',').next()?.trim();
    let p: Vec<f64> = d.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    match p[..] { [h, m, s] => Some(h * 3600.0 + m * 60.0 + s).filter(|v| *v > 0.0), _ => None }
}

/// Whether this ffmpeg has encoder `name`.
pub fn has_encoder(bin: &Path, name: &str) -> bool {
    cmd(bin).args(["-hide_banner", "-h", &format!("encoder={name}")]).output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("Encoder {name}")))
}

fn download(dir: &Path, progress: impl Fn(u8)) -> Result<PathBuf, String> {
    use std::io::{Read, Write};
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let url = "https://github.com/feelin-comatose/wavy/releases/latest/download/ffmpeg.exe";
    let resp = crate::http().get(url).call().map_err(|e| lf!("не удалось скачать декодер: {e}", "couldn't download the decoder: {e}"))?;
    let total: u64 = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
    let dest = dir.join(exe());
    let part = dest.with_extension("part");
    let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut r = resp.into_body().into_reader();
    let (mut buf, mut got, mut last) = (vec![0u8; 256 * 1024], 0u64, 255u8);
    loop {
        let n = r.read(&mut buf).map_err(|e| lf!("загрузка прервалась: {e}", "the download was interrupted: {e}"))?;
        if n == 0 { break; }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        let p = if total > 0 { (got * 100 / total).min(99) as u8 } else { 0 };
        if p != last { last = p; progress(p); }
    }
    drop(f);
    if got < 1_000_000 { let _ = std::fs::remove_file(&part); return Err(l!("скачался не тот файл (слишком маленький)", "the wrong file was downloaded (too small)").into()); }
    if dest.exists() && std::fs::remove_file(&dest).is_err() {
        // the old ffmpeg is running right now (video is playing) — it can't be deleted, but Windows allows renaming it
        let _ = std::fs::rename(&dest, dir.join(format!("ffmpeg.old{}.exe", crate::now_ms())));
    }
    std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
    }
    Ok(dest)
}

/// Launch without a flashing console window on Windows.
pub fn cmd(bin: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// showinfo line → (frame time, width, height).
pub fn parse_showinfo(line: &str) -> Option<(f64, usize, usize)> {
    let t = line.split("pts_time:").nth(1)?.split_whitespace().next()?.parse().ok()?;
    let s = line.split(" s:").nth(1)?.split_whitespace().next()?;
    let (w, h) = s.split_once('x')?;
    Some((t, w.parse().ok()?, h.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_from_the_report() {
        assert_eq!(parse_duration("Input #0, dsf, from 'a.dsf':\n  Duration: 00:03:21.50, start: 0.000000, bitrate: 5644 kb/s"), Some(201.5));
        assert_eq!(parse_duration("  Duration: N/A, bitrate: N/A"), None);
        assert_eq!(decoder_for(Path::new("C:/m/Album.WV")), Some("wavpack"));
        assert_eq!(decoder_for(Path::new("/m/a.flac")), None);
    }

    #[test]
    fn showinfo() {
        let l = "[Parsed_showinfo_2 @ 0x7f] n:   1 pts:   2042 pts_time:2.042   duration:     41 duration_time:0.041   fmt:rgba cl:left sar:1/1 s:640x360 i:P iskey:0 type:P";
        assert_eq!(super::parse_showinfo(l), Some((2.042, 640, 360)));
        assert_eq!(super::parse_showinfo("Input #0, matroska"), None);
    }

    /// ffmpeg moves from bin/ to bin/codecs/ — yt-dlp won't find it there.
    #[test]
    fn moves_out_of_ytdlp_dir() {
        let bin = std::env::temp_dir().join(format!("wavy-ff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&bin);
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join(super::exe()), b"x").unwrap();
        let ff = super::Ffmpeg::new(bin.clone());
        assert!(!bin.join(super::exe()).exists());
        assert_eq!(ff.path(), Some(bin.join("codecs").join(super::exe())));
        let _ = std::fs::remove_dir_all(&bin);
    }
}
