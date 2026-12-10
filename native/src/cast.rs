//! Casting to a DLNA/UPnP player (TV, receiver, network speaker; protocol in wavy_core::dlna).
//!
//! While casting, the PC keeps playing the same song silently (the effects mute it) and the player follows it:
//! the PC's play/pause, seeking and volume are passed on, and the PC's position is pulled to the player's every few
//! seconds. So lyrics, chapters, scrobbling and moving on to the next song keep working exactly as without casting.
use super::*;
use std::sync::mpsc::{channel, Receiver as Rx, RecvTimeoutError};
use wavy_core::dlna::{self, FileServer, Renderer};

#[derive(Default)]
pub(crate) struct Cast {
    found: Option<Vec<Renderer>>,
    searching: bool,
    on: Option<On>,
}

pub(crate) struct On {
    r: Renderer,
    tx: Sender<Cmd>,
    server: FileServer,
    /// the track id sent to the player, and one being converted for it
    loaded: Option<String>,
    preparing: Option<String>,
    /// what was last sent: playing, volume
    playing: bool,
    volume: f32,
    /// the PC's position last frame, and when (to notice a seek)
    last_pos: f64,
    last_at: Instant,
    /// the player's last report: state, position and when it came
    state: String,
    remote: Option<(f64, Instant)>,
    /// the PC was moved to the player's position (don't send that seek back)
    synced: Instant,
    error: Option<String>,
}

pub(crate) enum Cmd { Load { url: String, meta: String, at: f64, play: bool }, Play, Pause, Seek(f64), Volume(u32), Stop }

pub(crate) enum CastMsg {
    Found(Vec<Renderer>),
    Status { state: String, pos: Option<f64> },
    Error(String),
    /// a file converted for the player (track id, file)
    Prepared(String, Result<PathBuf, String>),
}

#[derive(Clone)]
pub(crate) enum CastAct { Search, Start(Renderer), Stop }

/// The player's own thread: commands in order, and its state polled once a second.
fn worker(r: Renderer, rx: Rx<Cmd>, tx: Sender<Bg>, ctx: egui::Context) {
    let mut loaded = false;
    loop {
        let res = match rx.recv_timeout(Duration::from_millis(1000)) {
            Ok(Cmd::Load { url, meta, at, play }) => {
                let _ = r.stop();
                let res = r.load(&url, &meta).and_then(|_| r.play());
                if res.is_ok() {
                    loaded = true;
                    // a player can't seek before it has started: wait for it a little
                    if at > 2.0 { for _ in 0..20 { if r.state().is_ok_and(|s| s == "PLAYING") { break; } std::thread::sleep(Duration::from_millis(250)); } let _ = r.seek(at); }
                    if !play { let _ = r.pause(); }
                }
                res
            }
            Ok(Cmd::Play) => r.play(),
            Ok(Cmd::Pause) => r.pause(),
            Ok(Cmd::Seek(s)) => r.seek(s),
            Ok(Cmd::Volume(v)) => r.set_volume(v),
            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => { let _ = r.stop(); return; }
            Err(RecvTimeoutError::Timeout) => Ok(()),
        };
        if let Err(e) = res { let _ = tx.send(Bg::Cast(CastMsg::Error(e))); }
        if loaded {
            if let Ok(state) = r.state() {
                let pos = r.position().ok().and_then(|p| p.0);
                let _ = tx.send(Bg::Cast(CastMsg::Status { state, pos }));
            }
        }
        ctx.request_repaint();
    }
}

impl App {
    pub(crate) fn casting(&self) -> bool { self.cast.on.is_some() }

    pub(crate) fn cast_apply(&mut self, a: CastAct, ctx: &egui::Context) {
        match a {
            CastAct::Search => {
                if self.cast.searching { return; }
                self.cast.searching = true;
                let (tx, c) = (self.tx.clone(), ctx.clone());
                std::thread::Builder::new().name("dlna-search".into()).spawn(move || {
                    let _ = tx.send(Bg::Cast(CastMsg::Found(dlna::discover(Duration::from_secs(3)))));
                    c.request_repaint();
                }).ok();
            }
            CastAct::Start(r) => {
                self.cast_apply(CastAct::Stop, ctx);
                let server = match FileServer::start() { Ok(s) => s, Err(e) => { self.toast(lf!("Не получилось начать трансляцию: {e}", "Couldn't start casting: {e}"), true); return; } };
                let (tx, rx) = channel();
                let (btx, c, r2) = (self.tx.clone(), ctx.clone(), r.clone());
                if std::thread::Builder::new().name("dlna".into()).spawn(move || worker(r2, rx, btx, c)).is_err() { return; }
                wavy_core::log(&format!("трансляция на «{}» ({})", r.name, r.location));
                self.toast(lf!("Играет на «{}»", "Playing on “{}”", r.name), false);
                let volume = -1.0; // send the volume on the first tick
                self.cast.on = Some(On { r, tx, server, loaded: None, preparing: None, playing: false, volume, last_pos: 0.0, last_at: Instant::now(), state: String::new(), remote: None, synced: Instant::now(), error: None });
                // exclusive output can't be muted: reopen the song through the normal output
                if self.audio.exclusive { self.resume_here(ctx); }
            }
            CastAct::Stop => {
                if let Some(on) = self.cast.on.take() {
                    let _ = on.tx.send(Cmd::Stop);
                    if self.settings().hifi.exclusive { self.resume_here(ctx); }
                }
            }
        }
    }

    /// Reload the current song at the same place (the output changes).
    fn resume_here(&mut self, ctx: &egui::Context) {
        if let Some(t) = self.current.clone() {
            let pos = self.audio.position();
            self.resume = Some((t.id, pos, self.audio.is_playing()));
            self.load_current(ctx);
        }
    }

    pub(crate) fn cast_msg(&mut self, m: CastMsg, ctx: &egui::Context) {
        match m {
            CastMsg::Found(v) => { self.cast.searching = false; self.cast.found = Some(v); }
            CastMsg::Status { state, pos } => if let Some(on) = &mut self.cast.on {
                on.error = None;
                on.state = state;
                on.remote = pos.map(|p| (p, Instant::now()));
            },
            CastMsg::Error(e) => {
                wavy_core::log(&format!("трансляция: {e}"));
                if let Some(on) = &mut self.cast.on { on.error = Some(e); }
            }
            CastMsg::Prepared(id, res) => {
                let Some(on) = &mut self.cast.on else { return };
                if on.preparing.as_deref() != Some(id.as_str()) { return; }
                on.preparing = None;
                match res {
                    Ok(p) => self.cast_send(&id, Src::File(p)),
                    Err(e) => { on.loaded = Some(id); self.toast(lf!("Эту песню не получилось отправить: {e}", "Couldn't send this song: {e}"), true); }
                }
                ctx.request_repaint();
            }
        }
    }

    /// Every frame while casting: send the song when it changes, follow play/pause/seek/volume, stay in sync.
    pub(crate) fn cast_tick(&mut self, ctx: &egui::Context) {
        if self.cast.on.is_none() { return; }
        ctx.request_repaint_after(Duration::from_millis(500));
        let Some(t) = self.current.clone() else { return };
        let (pos, playing) = (self.audio.position(), self.audio.is_playing());
        let volume = self.settings().volume;
        let on = self.cast.on.as_mut().unwrap();
        // a new song
        if on.loaded.as_deref() != Some(t.id.as_str()) && on.preparing.as_deref() != Some(t.id.as_str()) {
            if !self.audio.loaded { return; }
            match self.cast_source(&t) {
                Some(Ok(src)) => self.cast_send(&t.id, src),
                Some(Err(e)) => { let on = self.cast.on.as_mut().unwrap(); on.loaded = Some(t.id.clone()); self.toast(e, true); }
                None => {} // still downloading
            }
            return;
        }
        if on.loaded.as_deref() != Some(t.id.as_str()) { return; }
        // play/pause, from anywhere (button, hotkey, tray, sleep timer)
        if playing != on.playing { on.playing = playing; let _ = on.tx.send(if playing { Cmd::Play } else { Cmd::Pause }); }
        if (volume - on.volume).abs() > 0.004 { on.volume = volume; let _ = on.tx.send(Cmd::Volume((volume * 100.0).round() as u32)); }
        // a seek on the PC: the position jumped away from where time alone would take it
        let expected = on.last_pos + if playing { on.last_at.elapsed().as_secs_f64() } else { 0.0 };
        if (pos - expected).abs() > 1.5 && on.synced.elapsed() > Duration::from_millis(800) { let _ = on.tx.send(Cmd::Seek(pos)); on.remote = None; on.synced = Instant::now(); }
        // the player leads: pull the PC to its position (it buffers, it starts late)
        else if let Some((rp, at)) = on.remote.filter(|_| playing && on.state == "PLAYING") {
            let now_remote = rp + at.elapsed().as_secs_f64();
            if (now_remote - pos).abs() > 1.2 && on.synced.elapsed() > Duration::from_secs(3) {
                on.synced = Instant::now();
                on.remote = None;
                self.audio.seek(now_remote);
            }
        }
        let on = self.cast.on.as_mut().unwrap();
        on.last_pos = self.audio.position();
        on.last_at = Instant::now();
    }

    /// What to give the player for a track: a file to serve (converted when the player can't read it), a link
    /// it can open itself, None while the song is still downloading, or why it can't be cast.
    fn cast_source(&mut self, t: &Track) -> Option<Result<Src, String>> {
        if t.video { return Some(Err(l!("Видео пока не транслируется — только звук", "Videos can't be cast yet, only audio").into())); }
        if t.kind == "radio" || (t.kind == "podcast" && t.path.as_ref().is_none_or(|p| !Path::new(p).is_file())) {
            return Some(t.url.clone().filter(|u| u.starts_with("http")).map(Src::Url).ok_or_else(|| l!("Нет ссылки для трансляции", "No link to cast").into()));
        }
        let path = self.karaoke_file(t).or_else(|| if t.kind == "podcast" { t.path.as_ref().map(PathBuf::from) } else { crate::gapless::complete_audio_file(t, &self.cache) })?;
        let part = self.karaoke_file(t).is_some();
        if dlna::mime_of(&path).is_some() && (part || !t.is_cue()) { return Some(Ok(Src::File(path))); }
        // convert to MP3 (other formats, a CUE sheet's slice)
        let ff = self.audio.ffmpeg.clone().or_else(|| wavy_core::ffmpeg::Ffmpeg::new(wavy_core::data_dir().join("bin")).path());
        let Some(ff) = ff else { return Some(Err(l!("Для этого формата нужен ffmpeg: он скачается, когда такая песня сыграет здесь", "This format needs ffmpeg: it downloads when such a song plays here").into())) };
        let on = self.cast.on.as_mut().unwrap();
        on.preparing = Some(t.id.clone());
        let dir = wavy_core::data_dir().join("cast");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let out = dir.join(format!("{}.mp3", wavy_core::sha16(t.id.as_bytes())));
        let slice = (t.is_cue() && !part).then_some((t.offset, t.duration));
        let (tx, id) = (self.tx.clone(), t.id.clone());
        std::thread::Builder::new().name("cast-convert".into()).spawn(move || {
            let mut cmd = std::process::Command::new(&ff);
            cmd.args(["-v", "error", "-y"]);
            if let Some((o, d)) = slice { cmd.args(["-ss", &o.to_string(), "-t", &d.to_string()]); }
            cmd.arg("-i").arg(&path).args(["-vn", "-c:a", "libmp3lame", "-b:a", "320k"]).arg(&out);
            wavy_core::addons::quiet(&mut cmd);
            let res = match cmd.output() { Ok(o) if o.status.success() => Ok(out), Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()), Err(e) => Err(e.to_string()) };
            let _ = tx.send(Bg::Cast(CastMsg::Prepared(id, res)));
        }).ok();
        None
    }

    fn cast_send(&mut self, id: &str, src: Src) {
        let Some(t) = self.track(id).or_else(|| self.current.clone().filter(|t| t.id == id)) else { return };
        let (pos, playing) = (self.audio.position(), self.audio.is_playing());
        let on = self.cast.on.as_mut().unwrap();
        let peer = dlna::host_of(&on.r.av).unwrap_or_default();
        let (url, mime) = match src {
            Src::File(p) => { let m = dlna::mime_of(&p).unwrap_or("audio/mpeg"); (on.server.share(&p, &peer), m) }
            Src::Url(u) => (u, "audio/mpeg"),
        };
        let cover = t.cover.as_ref().map(PathBuf::from).filter(|p| p.is_file() && dlna::mime_of(p).is_some()).map(|p| on.server.share(&p, &peer))
            .or_else(|| t.cover.clone().filter(|c| c.starts_with("http")));
        let meta = dlna::didl(&url, &t.title, &t.artist, mime, cover.as_deref());
        let _ = on.tx.send(Cmd::Load { url, meta, at: pos, play: playing });
        on.loaded = Some(id.to_string());
        on.playing = playing;
        on.remote = None;
        on.synced = Instant::now() + Duration::from_secs(2); // the player needs a moment to start
        on.last_pos = pos;
        on.last_at = Instant::now();
    }

    /// Player bar: where the sound goes.
    pub(crate) fn cast_button(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let on = self.cast.on.as_ref();
        let tip = match on {
            Some(o) if o.error.is_some() => lf!("Трансляция на «{}»: {}", "Casting to “{}”: {}", o.r.name, o.error.clone().unwrap_or_default()),
            Some(o) => lf!("Играет на «{}»", "Playing on “{}”", o.r.name),
            None => l!("Играть на телевизоре или колонке (DLNA)", "Play on a TV or speaker (DLNA)").into(),
        };
        let r = icon_btn(ui, "\u{E404}", 34.0, on.is_some()).name(&tip);
        if r.clicked() && self.cast.found.is_none() { acts.push(Act::Cast(CastAct::Search)); }
        egui::Popup::menu(&r).show(|ui| {
            ui.set_min_width(240.0);
            ui.label(RichText::new(l!("Где играть", "Play on")).color(th().muted).size(12.0));
            let cur = self.cast.on.as_ref().map(|o| o.r.location.clone());
            if ui.selectable_label(cur.is_none(), l!("Этот компьютер", "This computer")).clicked() { acts.push(Act::Cast(CastAct::Stop)); ui.close(); }
            if let Some(v) = &self.cast.found {
                for d in v {
                    if ui.selectable_label(cur.as_deref() == Some(d.location.as_str()), &d.name).clicked() && cur.as_deref() != Some(d.location.as_str()) { acts.push(Act::Cast(CastAct::Start(d.clone()))); ui.close(); }
                }
                if v.is_empty() && !self.cast.searching { ui.label(RichText::new(l!("Ничего не нашлось. Телевизор или колонка должны быть включены и в той же сети.", "Nothing found. The TV or speaker must be on and on the same network.")).color(th().muted).size(12.0)); }
            }
            ui.separator();
            if self.cast.searching { ui.horizontal(|ui| { ui.spinner(); ui.label(l!("Ищу в сети…", "Searching the network…")); }); }
            else if ui.button(l!("Искать ещё раз", "Search again")).clicked() { acts.push(Act::Cast(CastAct::Search)); }
        });
    }
}

pub(crate) enum Src { File(PathBuf), Url(String) }
