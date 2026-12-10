//! Gapless playback: near the end of a song the next one is appended to the same audio output,
//! so it starts on the sample after the last one (live albums, DJ mixes, classical movements
//! that run into each other). Used when crossfade is off; crossfade is its own seamless transition.
//! Only for songs whose whole file is on disk: local files and complete cache files.
use super::*;

/// How many seconds before the end the next song is opened and queued.
const AHEAD: f64 = 8.0;

impl App {
    /// Every frame: the queued song started → move the queue on; otherwise queue (or unqueue) the next song.
    pub(crate) fn gapless_tick(&mut self, ctx: &egui::Context) {
        if self.audio.take_advanced() { self.gapless_advance(ctx); return; }
        if self.gapless.is_some() && !self.audio.has_queued() { self.gapless = None; } // the output was cleared (a new song, a stop)
        let want = self.gapless_candidate();
        match (&self.gapless, want) {
            (Some(q), Some((id, ..))) if *q == id => {}
            (Some(_), _) => { self.audio.cancel_next(); self.gapless = None; }
            (None, Some((id, path, rg, span, measured))) if self.gapless_skip.as_deref() != Some(id.as_str()) => {
                match self.audio.queue_next(&path, rg, span, measured) {
                    Ok(()) => self.gapless = Some(id),
                    // can't be opened ahead (an unusual format): it'll load the usual way when this song ends
                    Err(e) => { wavy_core::log(&format!("без паузы не вышло ({e}) — следующий трек загрузится обычным путём")); self.gapless_skip = Some(id); }
                }
            }
            _ => {}
        }
        if self.gapless.is_some() { ctx.request_repaint_after(Duration::from_millis(50)); }
    }

    /// The next song to queue now, its file and whether it uses the album ReplayGain; None when it's not time or not possible.
    fn gapless_candidate(&self) -> Option<(String, PathBuf, bool, Option<(f64, f64)>, Option<f32>)> {
        let st = self.settings();
        if st.crossfade > 0.0 || st.repeat == "one" || self.loading || !self.audio.is_playing() || self.audio.exclusive_active() { return None; }
        if self.sleep == Some(Sleep::EndOfTrack) || self.listen.guest() || self.show_video || self.fullscreen || self.karaoke.mode != karaoke::Mode::Song { return None; }
        let cur = self.current.as_ref()?;
        if cur.video || cur.kind == "podcast" || cur.kind == "radio" { return None; }
        let dur = if self.audio.duration > 0.0 { self.audio.duration } else { cur.duration };
        if dur <= 1.0 || self.audio.position() < dur - AHEAD { return None; }
        let next = self.track(self.queue.get(self.qi + 1)?)?;
        if next.video || next.kind == "podcast" || next.kind == "radio" { return None; }
        // the next song should go to the exclusive output: that needs the usual load
        if wasapi::SUPPORTED && st.hifi.exclusive && next.is_local() && !next.is_cue() { return None; }
        let path = complete_audio_file(&next, &self.cache)?;
        let after = self.queue.get(self.qi + 2).and_then(|id| self.track(id));
        let rg = wavy_core::local::album_gain(&st.hifi.replay_gain, &next, Some(cur), after.as_ref());
        let span = next.is_cue().then_some((next.offset, next.duration));
        let measured = self.store.lock().unwrap().lib.gains.get(&next.id).map(|g| g.factor(rg));
        Some((next.id.clone(), path, rg, span, measured))
    }

    /// The queued song is playing: the same bookkeeping as `load_current`, without touching the audio.
    fn gapless_advance(&mut self, ctx: &egui::Context) {
        let Some(id) = self.gapless.take() else { return };
        match self.queue.get(self.qi + 1) {
            Some(n) if *n == id => self.qi += 1,
            _ => match self.queue.iter().position(|x| *x == id) { Some(i) => self.qi = i, None => return },
        }
        let Some(t) = self.track(&id) else { return };
        self.resume = None;
        self.counted = None;
        self.lfm_np = None;
        self.lfm_done = None;
        self.pod_before_load(&t);
        self.book_before_load(&t);
        self.token += 1;
        self.current = Some(t.clone());
        self.shown_at = Instant::now();
        self.station = None;
        self.radio_retry = None;
        self.errors_in_row = 0;
        self.prepare_media(&t);
        self.prepare_output();
        self.push_state();
        // like load_current: fetch the song after this one in advance, so it can follow without a gap too
        let next = self.queue.get(self.qi + 1).and_then(|n| self.track(n)).filter(|n| !n.is_local() && n.kind != "radio" && n.kind != "podcast");
        if let Some(n) = next.filter(|n| complete_audio_file(n, &self.cache).is_none()) {
            let (yt, cache) = (self.yt.clone(), self.cache.clone());
            std::thread::spawn(move || { if let Ok(AudioSrc::Stream(dl)) = fetch_audio(&yt, &n, &cache) { dl.wait_for(u64::MAX, Duration::from_secs(600)); } });
        }
        ctx.request_repaint();
    }
}

/// The song's whole audio file, if it's already on disk: a local file, or a finished cache download.
pub(crate) fn complete_audio_file(t: &Track, cache: &Path) -> Option<PathBuf> {
    if t.is_local() { return t.path.as_ref().map(PathBuf::from).filter(|p| p.is_file()); }
    let path = audio_cache_path(t, cache)?;
    wavy_core::stream::is_complete(&path).then_some(path)
}
