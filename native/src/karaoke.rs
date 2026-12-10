//! Karaoke: a song split into the music without the voice (and the voice alone), made on this computer
//! by an MDX-Net model (`wavy_core::stems`). The model (≈ 53 MB) and onnxruntime download on first use.
//! The separation runs in a child process of Wavy (`--separate`), so its memory (several hundred MB
//! while it works) goes back to the system as soon as it's done and never weighs on the player.
use super::*;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use wavy_core::stems;

pub(crate) fn dir() -> PathBuf { wavy_core::data_dir().join("karaoke") }
fn ort_dir() -> PathBuf { wavy_core::data_dir().join("bin").join(format!("onnxruntime-{}", stems::ORT_VERSION)) }
fn model_path() -> PathBuf { wavy_core::data_dir().join("models").join(stems::MODEL.file) }

/// What playing a song sounds like.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Mode { #[default] Song, Music, Voice }

#[derive(Default)]
pub(crate) struct Karaoke {
    pub(crate) mode: Mode,
    /// the song being split and what's happening (shown in the player bar)
    pub(crate) job: Option<(String, Arc<Mutex<String>>, Arc<AtomicBool>)>,
}

pub(crate) enum Msg { Done(String, Result<(), String>) }

impl App {
    /// The file to play instead of the song itself, when karaoke is on and the parts exist.
    pub(crate) fn karaoke_file(&self, t: &Track) -> Option<PathBuf> {
        match self.karaoke.mode { Mode::Song => None, m => stems::existing(&dir(), &t.id, m == Mode::Voice) }
    }

    pub(crate) fn karaoke_ready(&self, id: &str) -> bool { stems::existing(&dir(), id, false).is_some() }

    /// Start making a song's karaoke version (one at a time).
    pub(crate) fn karaoke_make(&mut self, id: &str, ctx: &egui::Context) {
        if self.karaoke.job.is_some() { self.toast(l!("Уже делаю караоке для другой песни — подожди", "Already making karaoke for another song — wait a little"), true); return; }
        let Some(t) = self.track(id) else { return };
        let Some(input) = gapless::complete_audio_file(&t, &self.cache) else {
            self.toast(l!("Сначала дослушай песню до конца (или скачай её): караоке делается из полного файла", "Play the song to the end first (or download it): karaoke is made from the complete file"), true);
            return;
        };
        if stems::ort_archive().is_none() { self.toast(l!("Для этой системы нет движка onnxruntime", "There's no onnxruntime engine for this system"), true); return; }
        let status = Arc::new(Mutex::new(l!("Готовлюсь…", "Getting ready…").to_string()));
        let stop = Arc::new(AtomicBool::new(false));
        self.karaoke.job = Some((t.id.clone(), status.clone(), stop.clone()));
        let (tx, c, ff) = (self.tx.clone(), ctx.clone(), self.ff.path());
        let span = t.is_cue().then_some((t.offset, t.duration));
        std::thread::Builder::new().name("karaoke".into()).spawn(move || {
            let set = |s: String| { *status.lock().unwrap() = s; c.request_repaint(); };
            let r = make(&t, &input, span, ff.as_deref(), &set, &stop);
            if let Err(e) = &r { wavy_core::log(&format!("караоке «{}»: {e}", t.title)); }
            let _ = tx.send(Bg::Karaoke(Msg::Done(t.id.clone(), r)));
            c.request_repaint();
        }).ok();
    }

    pub(crate) fn karaoke_msg(&mut self, m: Msg, ctx: &egui::Context) {
        match m {
            Msg::Done(id, r) => {
                self.karaoke.job = None;
                match r {
                    Ok(()) => {
                        self.toast(l!("Караоке готово — включи кнопкой с микрофоном", "Karaoke is ready — turn it on with the microphone button"), false);
                        // the song is playing: switch to the music right away
                        if self.current.as_ref().is_some_and(|t| t.id == id) && self.karaoke.mode == Mode::Song { self.karaoke_set(Mode::Music, ctx); }
                    }
                    Err(e) if e == "stopped" => {}
                    Err(e) => self.toast(lf!("Караоке не получилось: {e}", "Karaoke didn't work out: {e}"), true),
                }
            }
        }
    }

    pub(crate) fn karaoke_delete(&mut self, id: &str, ctx: &egui::Context) {
        // playing it: back to the song first (the file is open)
        if self.current.as_ref().is_some_and(|t| t.id == id) { self.karaoke_set(Mode::Song, ctx); self.audio.stop(); }
        for voice in [false, true] { while let Some(p) = stems::existing(&dir(), id, voice) { if std::fs::remove_file(&p).is_err() { break; } } }
        if self.current.as_ref().is_some_and(|t| t.id == id) { let pos = self.audio.position(); if let Some(t) = self.current.clone() { self.resume = Some((t.id, pos, true)); self.load_current(ctx); } }
    }

    /// Switch what's heard and reload the song at the same place.
    pub(crate) fn karaoke_set(&mut self, mode: Mode, ctx: &egui::Context) {
        if self.karaoke.mode == mode { return; }
        self.karaoke.mode = mode;
        if let Some(t) = self.current.clone() {
            let (pos, playing) = (self.audio.position(), self.audio.is_playing());
            self.resume = Some((t.id, pos, playing));
            self.load_current(ctx);
        }
    }

    /// The microphone button in the player bar (only for songs that have a karaoke version, or while one is made).
    pub(crate) fn karaoke_button(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        if let Some((id, status, stop)) = &self.karaoke.job {
            let status = status.lock().unwrap().clone();
            let r = ui.add(egui::Spinner::new().size(16.0)).on_hover_text(format!("{} — {status}\n{}", self.track(id).map(|t| t.title).unwrap_or_default(), l!("клик — остановить", "click to stop")));
            if r.interact(Sense::click()).clicked() { stop.store(true, Ordering::SeqCst); }
            ctx.request_repaint_after(Duration::from_millis(500));
            return;
        }
        let Some(t) = self.current.clone() else { return };
        if !self.karaoke_ready(&t.id) { return; }
        let (label, next) = match self.karaoke.mode {
            Mode::Song => (l!("Караоке: выкл. Клик — музыка без голоса", "Karaoke: off. Click for the music without the voice"), Mode::Music),
            Mode::Music => (l!("Караоке: музыка без голоса. Клик — только голос", "Karaoke: music without the voice. Click for the voice alone"), Mode::Voice),
            Mode::Voice => (l!("Караоке: только голос. Клик — песня как есть", "Karaoke: the voice alone. Click for the song as it is"), Mode::Song),
        };
        let icon = "\u{E75C}"; // Phosphor microphone-stage
        if icon_btn(ui, icon, 34.0, self.karaoke.mode != Mode::Song).on_hover_text(label).clicked() { self.karaoke_set(next, ctx); }
    }
}

/// Download what's missing, then run the separation in a child process.
fn make(t: &Track, input: &Path, span: Option<(f64, f64)>, ff: Option<&Path>, set: &dyn Fn(String), stop: &AtomicBool) -> Result<(), String> {
    let mb = |b: u64| b as f64 / 1_048_576.0;
    let lib = ort_dir().join(stems::ort_lib_name());
    if !lib.exists() {
        let url = stems::ort_source().ok_or("no onnxruntime for this system")?;
        let archive = ort_dir().join(if url.ends_with(".whl") { "ort.whl" } else if url.ends_with(".zip") { "ort.zip" } else { "ort.tgz" });
        stems::fetch(&url, &archive, |got, total| { set(lf!("Скачиваю движок: {:.0} из {:.0} МБ (один раз)", "Downloading the engine: {:.0} of {:.0} MB (once)", mb(got), mb(total))); !stop.load(Ordering::SeqCst) })?;
        set(l!("Распаковываю движок…", "Unpacking the engine…").into());
        let r = stems::extract_ort(&archive, &ort_dir());
        let _ = std::fs::remove_file(&archive);
        r?;
    }
    let model = model_path();
    if std::fs::metadata(&model).map(|m| m.len()).unwrap_or(0) != stems::MODEL.size {
        stems::fetch(stems::MODEL.url, &model, |got, total| { set(lf!("Скачиваю модель: {:.0} из {:.0} МБ (один раз)", "Downloading the model: {:.0} of {:.0} MB (once)", mb(got), mb(total))); !stop.load(Ordering::SeqCst) })?;
    }
    set(l!("Разделяю голос и музыку…", "Separating the voice from the music…").into());
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (offset, len) = span.unwrap_or((0.0, 0.0));
    let mut c = std::process::Command::new(exe);
    c.arg("--separate").arg(input).arg(dir()).arg(&t.id).arg(offset.to_string()).arg(len.to_string()).arg(&lib).arg(&model)
        .arg(ff.map(|p| p.as_os_str().to_owned()).unwrap_or_else(|| "-".into()))
        .current_dir(ort_dir()) // Windows finds the library's C++ runtime next to it
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    wavy_core::addons::quiet(&mut c);
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    wavy_core::addons::tie(&child);
    let out = child.stdout.take().ok_or("no output")?;
    let (lines_tx, lines_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { for l in std::io::BufReader::new(out).lines().map_while(Result::ok) { if lines_tx.send(l).is_err() { break; } } });
    let mut error = None;
    loop {
        if stop.load(Ordering::SeqCst) { let _ = child.kill(); let _ = child.wait(); return Err("stopped".into()); }
        match lines_rx.recv_timeout(Duration::from_millis(300)) {
            Ok(l) => {
                if let Some(p) = l.strip_prefix("progress ") {
                    if let Some((d, n)) = p.split_once(' ') { set(lf!("Разделяю голос и музыку: {}%", "Separating the voice from the music: {}%", d.parse::<usize>().unwrap_or(0) * 100 / n.parse::<usize>().unwrap_or(1).max(1))); }
                } else if l == "encoding" { set(l!("Сохраняю…", "Saving…").into()); }
                else if let Some(e) = l.strip_prefix("error ") { error = Some(e.to_string()); }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if let Some(e) = error { return Err(e); }
    if !status.success() { return Err(lf!("процесс разделения упал ({status})", "the separation process crashed ({status})")); }
    if stems::existing(&dir(), &t.id, false).is_none() { return Err(l!("файл не появился", "the file didn't appear").into()); }
    Ok(())
}

/// `wavy --separate <input> <out dir> <track id> <offset> <length> <onnxruntime lib> <model> <ffmpeg or ->`:
/// the child process. Prints "progress <done> <total>", "encoding", and "error <text>" on failure.
pub(crate) fn child_main(args: &[String]) -> i32 {
    let out = std::io::stdout();
    let say = |s: String| { let mut o = out.lock(); let _ = writeln!(o, "{s}"); let _ = o.flush(); };
    match separate(args, &say) {
        Ok(()) => 0,
        Err(e) => { say(format!("error {e}")); 1 }
    }
}

fn separate(args: &[String], say: &dyn Fn(String)) -> Result<(), String> {
    let [input, out_dir, id, offset, len, lib, model, ff] = args else { return Err("wrong arguments".into()) };
    let ff = (ff != "-").then(|| PathBuf::from(ff));
    let (offset, len): (f64, f64) = (offset.parse().unwrap_or(0.0), len.parse().unwrap_or(0.0));
    let span = (len > 0.0).then_some((offset, len));
    let env = ort::init_from(lib).map_err(|e| lf!("движок onnxruntime не загрузился: {e}", "the onnxruntime engine didn't load: {e}"))?
        .build().map_err(|e| e.to_string())?;
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let mut session = ort::session::Session::builder(&env).map_err(|e| e.to_string())?
        .with_intra_threads(threads).map_err(|e| e.to_string())?
        // no memory arena and no preplanned buffers: several times less memory for the same speed
        .with_memory_pattern(false).map_err(|e| e.to_string())?
        .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()]).map_err(|e| e.to_string())?
        .commit_from_memory(&stems::patch_model(std::fs::read(model).map_err(|e| e.to_string())?, stems::MODEL.dim_f, stems::MODEL.dim_t)?)
        .map_err(|e| lf!("модель не загрузилась: {e}", "the model didn't load: {e}"))?;
    let (l, r) = player::decode_stereo(Path::new(input), span, ff.as_deref(), stems::RATE)?;
    if l.len() < stems::RATE as usize { return Err(l!("слишком короткая песня", "the song is too short").into()); }
    let m = &stems::MODEL;
    let (ml, mr) = stems::separate(m, &l, &r, |x| {
        let t = ort::value::Tensor::from_array(([1usize, 4, m.dim_f, m.dim_t], x.to_vec())).map_err(|e| e.to_string())?;
        let outs = session.run(ort::inputs![t]).map_err(|e| e.to_string())?;
        let (_, data) = outs[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        Ok(data.to_vec())
    }, |d, n| { say(format!("progress {d} {n}")); true })?;
    say("encoding".into());
    let out_dir = PathBuf::from(out_dir);
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let vl: Vec<f32> = l.iter().zip(&ml).map(|(a, b)| a - b).collect();
    let vr: Vec<f32> = r.iter().zip(&mr).map(|(a, b)| a - b).collect();
    for (voice, a, b) in [(false, &ml, &mr), (true, &vl, &vr)] {
        let wav = stems::part_path(&out_dir, id, voice, "wav");
        stems::write_wav(&wav, a, b).map_err(|e| e.to_string())?;
        // smaller as MP3 when there's an ffmpeg (≈ 8 MB instead of 40 per song)
        if let Some(ff) = &ff {
            let mp3 = stems::part_path(&out_dir, id, voice, "mp3");
            let ok = wavy_core::ffmpeg::cmd(ff).args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"]).arg(&wav).args(["-c:a", "libmp3lame", "-b:a", "256k"]).arg(&mp3)
                .status().is_ok_and(|s| s.success());
            if ok { let _ = std::fs::remove_file(&wav); } else { let _ = std::fs::remove_file(&mp3); }
        }
    }
    Ok(())
}
