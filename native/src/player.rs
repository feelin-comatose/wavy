//! Audio on rodio (symphonia): mp3, flac, wav, ogg/vorbis, m4a/aac, alac.
use std::path::Path;
use std::time::Duration;

pub struct Audio {
    _sink: Option<rodio::MixerDeviceSink>,
    player: Option<rodio::Player>,
    pub duration: f64,
    pub loaded: bool,
    pub error: Option<String>,
    /// playing from a stream that's still downloading: (download, pending seek)
    stream: Option<(wavy_core::stream::Download, Option<f64>)>,
    volume: f32,
    /// seek into an undownloaded part: audio pauses until the chunk arrives, then plays again
    play_after: bool,
    /// ffmpeg for audio symphonia can't handle (Opus, AC3, DTS…)
    pub ffmpeg: Option<std::path::PathBuf>,
    /// effects (speed, equalizer, volume) and position in the track
    pub fx: crate::fx::Shared,
    pos: crate::fx::Pos,
    /// crossfade: outgoing tracks (player, its volume, start, duration, their download) and the new one fading in
    fading: Vec<(rodio::Player, f32, std::time::Instant, f32, Option<wavy_core::stream::Download>)>,
    fade_in: Option<(std::time::Instant, f32)>,
    /// chosen output device name (empty — the system default)
    device: String,
    /// ReplayGain: use the album gain for the next local file (Settings → Sound)
    pub rg_album: bool,
    /// play local music files in WASAPI exclusive mode (Windows, opt-in) and what's playing that way now
    pub exclusive: bool,
    excl: Option<crate::wasapi::Exclusive>,
    /// a message for the user after a load (exclusive mode fell back to the normal output)
    pub notice: Option<String>,
    /// the last reason exclusive mode didn't work (told once, not on every song)
    excl_err: String,
    /// gapless: the next song, already queued behind the current one in the same output
    queued: Option<Queued>,
    /// the next local file is a CUE sheet's song: (start in the file, length), seconds
    pub span: Option<(f64, f64)>,
    /// the next song's loudness as Wavy measured it (a volume factor), for files without ReplayGain tags
    pub measured: Option<f32>,
}

/// A song appended behind the playing one, so it starts on the very next sample (no gap).
struct Queued {
    pos: crate::fx::Pos,
    duration: f64,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// Names of the output devices the system offers right now (for the picker in the Sound window).
pub fn output_devices() -> Vec<String> {
    use rodio::cpal::traits::HostTrait;
    let mut v: Vec<String> = rodio::cpal::default_host().output_devices().map(|d| d.map(|d| d.to_string()).collect()).unwrap_or_default();
    v.dedup();
    v
}

impl Audio {
    pub fn new(device: &str) -> Self {
        let mut a = Self { _sink: None, player: None, duration: 0.0, loaded: false, error: None, stream: None, volume: 1.0, play_after: false, ffmpeg: None, fx: Default::default(), pos: Default::default(), fading: Vec::new(), fade_in: None, device: device.to_string(), rg_album: false, exclusive: false, excl: None, notice: None, excl_err: String::new(), queued: None, span: None, measured: None };
        a.open();
        a
    }

    /// Open the output device (again, if there wasn't one at startup).
    fn open(&mut self) {
        match self.open_chosen().unwrap_or_else(rodio::DeviceSinkBuilder::open_default_sink) {
            Ok(mut sink) => {
                sink.log_on_drop(false);
                self.player = Some(rodio::Player::connect_new(sink.mixer()));
                self._sink = Some(sink);
                self.error = None;
            }
            Err(e) => self.error = Some(lf!("Нет устройства вывода звука: {e}", "No audio output device: {e}")),
        }
    }

    /// The chosen device, if it's set and connected; None → use the default (e.g. headphones unplugged).
    fn open_chosen(&self) -> Option<Result<rodio::MixerDeviceSink, rodio::stream::DeviceSinkError>> {
        use rodio::cpal::traits::HostTrait;
        if self.device.is_empty() { return None; }
        let dev = rodio::cpal::default_host().output_devices().ok()?.find(|d| d.to_string() == self.device);
        if dev.is_none() { wavy_core::log(&format!("устройство «{}» не найдено — играю в устройство по умолчанию", self.device)); }
        let r = rodio::DeviceSinkBuilder::from_device(dev?).and_then(|b| b.open_sink_or_fallback());
        if let Err(e) = &r { wavy_core::log(&format!("устройство «{}» не открылось: {e}", self.device)); }
        r.ok().map(Ok)
    }

    /// Switch the output device ("" — system default). Playback stops; the app reloads the track
    /// at the same position, and the device is opened on that load.
    pub fn set_device(&mut self, name: &str) {
        if self.device == name { return; }
        self.device = name.to_string();
        self.stop();
        self.excl = None;
        for (p, ..) in self.fading.drain(..) { p.stop(); }
        self.fade_in = None;
        self.player = None;
        self._sink = None;
        self.queued = None;
    }

    /// Whether there's somewhere to output audio.
    pub fn has_device(&self) -> bool { self.player.is_some() || self.excl.is_some() }

    /// The current song plays in exclusive mode (no effects, no crossfade).
    pub fn exclusive_active(&self) -> bool { self.excl.is_some() }
    /// The format the device plays in exclusive mode, e.g. "96 kHz · 24 bit · 2 ch".
    pub fn exclusive_format(&self) -> Option<&str> { self.excl.as_ref().map(|x| x.format.as_str()) }

    /// Try a local music file in exclusive mode. The normal output lets go of the device only once
    /// the device has agreed to the file's format; any failure leaves the normal output to play it.
    fn load_exclusive(&mut self, path: &Path, volume: f32) -> Result<(), String> {
        let dev = self.device.clone();
        let x = crate::wasapi::Exclusive::open(path, &dev, volume, &mut || {
            for (p, ..) in self.fading.drain(..) { p.stop(); }
            self.fade_in = None;
            self.player = None;
            self._sink = None;
        })?;
        self.duration = if x.duration > 0.0 { x.duration } else { 0.0 };
        self.volume = volume;
        self.pos = Default::default();
        self.excl = Some(x);
        self.loaded = true;
        Ok(())
    }

    /// Play while the file is still downloading: the decoder reads fragments in order (no seeking),
    /// audio starts from the first kilobytes. Seeking happens once the needed chunk arrives.
    pub fn load_stream(&mut self, dl: wavy_core::stream::Download, volume: f32) -> Result<(), String> {
        self.excl = None;
        if self.player.is_none() { self.open(); }
        self.queued = None;
        let p = self.player.as_ref().ok_or_else(|| self.error.clone().unwrap_or_default())?;
        p.clear();
        self.loaded = false;
        self.volume = volume;
        let reader = dl.reader().map_err(|e| e.to_string())?;
        // format hint from the cache file name: YouTube streams are m4a, server songs keep their own format (flac, mp3…)
        let hint = dl.path.extension().and_then(|e| e.to_str()).unwrap_or("m4a").to_string();
        let dec = rodio::Decoder::builder().with_data(std::io::BufReader::new(reader)).with_seekable(false).with_hint(&hint)
            .build().map_err(|e| lf!("не удалось декодировать поток: {e}", "couldn't decode the stream: {e}"))?;
        self.duration = 0.0; // the stream's duration is unknown — take it from the track
        p.append(crate::fx::Fx::new(dec, self.fx.clone(), self.pos.clone()).with_replaygain(self.measured));
        p.set_volume(if self.fade_in.is_some() { 0.0 } else { volume });
        p.play();
        self.loaded = true;
        self.stream = Some((dl, None));
        Ok(())
    }

    /// Internet radio: decode from the station buffer (endless, no seeking).
    pub fn load_radio(&mut self, reader: wavy_core::radio::RadioReader, codec: &str, volume: f32) -> Result<(), String> {
        self.excl = None;
        if self.player.is_none() { self.open(); }
        self.stream = None;
        self.volume = volume;
        self.queued = None;
        let p = self.player.as_ref().ok_or_else(|| self.error.clone().unwrap_or_default())?;
        p.clear();
        self.loaded = false;
        let dec = rodio::Decoder::builder().with_data(std::io::BufReader::new(reader)).with_seekable(false).with_hint(codec)
            .build().map_err(|e| lf!("не удалось декодировать станцию: {e}", "couldn't decode the station: {e}"))?;
        self.duration = 0.0;
        self.pos = Default::default();
        p.append(crate::fx::Fx::new(dec, self.fx.clone(), self.pos.clone()));
        p.set_volume(if self.fade_in.is_some() { 0.0 } else { volume });
        p.play();
        self.loaded = true;
        Ok(())
    }

    /// A seek waiting for the download (for the "buffering…" indicator).
    pub fn buffering(&self) -> bool { self.stream.as_ref().is_some_and(|s| s.1.is_some()) }

    /// Gapless: append the next song (a complete local or cached audio file) behind the playing one,
    /// so the output goes from the last sample of this song to the first of the next with nothing between.
    /// Only for the normal output, and only once the current song is fully downloaded.
    pub fn queue_next(&mut self, path: &Path, rg_album: bool, span: Option<(f64, f64)>, measured: Option<f32>) -> Result<(), String> {
        if self.excl.is_some() || self.queued.is_some() || !self.loaded { return Err("busy".into()); }
        if self.stream.as_ref().is_some_and(|(dl, pending)| !dl.done() || pending.is_some()) { return Err("still downloading".into()); }
        let p = self.player.as_ref().ok_or("no output")?;
        let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let mut b = rodio::Decoder::builder().with_data(std::io::BufReader::new(f)).with_byte_len(len).with_seekable(true).with_gapless(true);
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) { b = b.with_hint(ext); }
        let dec = match b.build() {
            Ok(d) => d,
            // a format only ffmpeg plays (WavPack, APE, DSD…): queue its ffmpeg stream instead
            Err(e) => {
                let ff = self.ffmpeg.clone().ok_or_else(|| e.to_string())?;
                let src = FfAudio::open(ff, path, 0, 0.0)?;
                let (mut duration, cancel, pos) = (src.duration.unwrap_or(0.0), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)), crate::fx::Pos::default());
                match span {
                    Some((at, len)) => { duration = len; p.append(crate::fx::Fx::new(Cancel { inner: Span::new(src, at, len), cancel: cancel.clone() }, self.fx.clone(), pos.clone()).with_replaygain(measured)); }
                    None => p.append(crate::fx::Fx::new(Cancel { inner: src, cancel: cancel.clone() }, self.fx.clone(), pos.clone()).with_replaygain(measured)),
                }
                self.queued = Some(Queued { pos, duration, cancel });
                return Ok(());
            }
        };
        let mut duration = rodio::Source::total_duration(&dec).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let pos = crate::fx::Pos::default();
        let rg = wavy_core::local::replaygain_of(path, rg_album).or(measured);
        match span {
            Some((at, len)) => {
                duration = len;
                let src = Cancel { inner: Span::new(dec, at, len), cancel: cancel.clone() };
                p.append(crate::fx::Fx::new(src, self.fx.clone(), pos.clone()).with_replaygain(rg));
            }
            None => p.append(crate::fx::Fx::new(Cancel { inner: dec, cancel: cancel.clone() }, self.fx.clone(), pos.clone()).with_replaygain(rg)),
        }
        self.queued = Some(Queued { pos, duration, cancel });
        Ok(())
    }

    /// Whether a next song is queued for a gapless start.
    pub fn has_queued(&self) -> bool { self.queued.is_some() }

    /// Forget the queued next song: it ends at once when its turn comes, so the player sees the current one finish.
    pub fn cancel_next(&mut self) {
        if let Some(q) = self.queued.take() { q.cancel.store(true, std::sync::atomic::Ordering::Relaxed); }
    }

    /// Call every frame: true once the queued song has started playing (the previous one just ended).
    /// From here on position and duration are the new song's.
    pub fn take_advanced(&mut self) -> bool {
        if !self.queued.as_ref().is_some_and(|q| q.pos.get() > 0.0) { return false; }
        let q = self.queued.take().unwrap();
        self.pos = q.pos;
        self.duration = q.duration;
        self.stream = None; // the previous song's download is complete; the new one plays from a file
        self.play_after = false;
        true
    }

    /// Call every frame: once the stream has downloaded, perform the pending seek.
    pub fn poll(&mut self) {
        let ready = match &self.stream { Some((dl, Some(_))) => dl.done(), _ => false };
        if ready {
            let (dl, pending) = self.stream.take().unwrap();
            if let Some(sec) = pending {
                self.reopen_at(&dl.path, sec);
                if std::mem::take(&mut self.play_after) { if let Some(p) = &self.player { p.play(); } }
            }
        }
    }

    /// Open the downloaded file (now seekable) and go to the position, keeping pause/play.
    /// Reopen the same file with a different audio track, staying at the same position.
    pub fn switch_track(&mut self, path: &Path, audio: usize) -> Result<(), String> {
        let (pos, playing, vol) = (self.position(), self.is_playing(), self.volume);
        self.load_track(path, vol, audio)?;
        if let Some(p) = &self.player { let _ = p.try_seek(Duration::from_secs_f64(pos)); if !playing { p.pause(); } }
        Ok(())
    }

    fn reopen_at(&mut self, path: &Path, sec: f64) {
        let was_playing = self.is_playing() || self.player.as_ref().is_some_and(|p| !p.is_paused());
        let vol = self.volume;
        // a finished download keeps the output it started on (exclusive mode is for local files)
        let excl = std::mem::replace(&mut self.exclusive, false);
        let ok = self.load(path, vol).is_ok();
        self.exclusive = excl;
        if ok {
            if let Some(p) = &self.player { let _ = p.try_seek(Duration::from_secs_f64(sec.max(0.0))); if !was_playing { p.pause(); } }
        }
    }

    pub fn load(&mut self, path: &Path, volume: f32) -> Result<(), String> { self.load_track(path, volume, 0) }

    /// Open a file; for video — with the chosen audio track (index among audio tracks).
    pub fn load_track(&mut self, path: &Path, volume: f32, audio: usize) -> Result<(), String> {
        self.excl = None;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if self.exclusive && !wavy_core::local::VIDEO_EXT.contains(&ext.as_str()) {
            self.stream = None;
            if let Some(p) = &self.player { p.clear(); }
            self.queued = None;
            match self.load_exclusive(path, volume) {
                Ok(()) => { self.excl_err.clear(); return Ok(()); }
                Err(e) => {
                    wavy_core::log(&format!("монопольный режим не вышел ({e}) — обычный вывод"));
                    if self.excl_err != e { self.notice = Some(lf!("Монопольный режим: {e}. Играет через обычный вывод.", "Exclusive mode: {e}. Playing through the normal output.")); }
                    self.excl_err = e;
                }
            }
        }
        if self.player.is_none() { self.open(); }
        self.stream = None;
        self.volume = volume;
        self.queued = None;
        let p = self.player.as_ref().ok_or_else(|| self.error.clone().unwrap_or_default())?;
        p.clear();
        self.loaded = false;
        if wavy_core::local::VIDEO_EXT.contains(&ext.as_str()) {
            // video file: rodio would take the first track (video), so we pick the audio one ourselves
            match AudioOfVideo::open(path, audio) {
                Ok(src) => { self.duration = src.duration.map(|d| d.as_secs_f64()).unwrap_or(0.0); p.append(crate::fx::Fx::new(src, self.fx.clone(), self.pos.clone())); }
                Err(e) if e.starts_with(wavy_core::ffmpeg::NEED) => {
                    let ff = self.ffmpeg.clone().ok_or(e)?;
                    let src = FfAudio::open(ff, path, audio, 0.0)?;
                    self.duration = src.duration.unwrap_or(0.0);
                    p.append(crate::fx::Fx::new(src, self.fx.clone(), self.pos.clone()));
                }
                Err(e) => return Err(e),
            }
            p.set_volume(if self.fade_in.is_some() { 0.0 } else { volume });
            p.play();
            self.loaded = true;
            return Ok(());
        }
        let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let mut b = rodio::Decoder::builder().with_data(std::io::BufReader::new(f)).with_byte_len(len).with_seekable(true);
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) { b = b.with_hint(ext); }
        let dec = match b.build() {
            Ok(d) => d,
            // a format symphonia lacks (Opus, AC3, DTS…) — through ffmpeg, if available
            Err(e) => {
                let Some(ff) = self.ffmpeg.clone() else { return Err(lf!("{}не удалось декодировать: {e}", "{}couldn't decode: {e}", wavy_core::ffmpeg::NEED)) };
                let src = FfAudio::open(ff, path, 0, 0.0)?;
                self.duration = src.duration.unwrap_or(0.0);
                match self.span {
                    Some((at, len)) => { self.duration = len; p.append(crate::fx::Fx::new(Span::new(src, at, len), self.fx.clone(), self.pos.clone()).with_replaygain(self.measured)); }
                    None => p.append(crate::fx::Fx::new(src, self.fx.clone(), self.pos.clone()).with_replaygain(self.measured)),
                }
                p.set_volume(if self.fade_in.is_some() { 0.0 } else { volume });
                p.play();
                self.loaded = true;
                return Ok(());
            }
        };
        self.duration = rodio::Source::total_duration(&dec).map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let rg = wavy_core::local::replaygain_of(path, self.rg_album).or(self.measured);
        match self.span {
            Some((at, len)) => { self.duration = len; p.append(crate::fx::Fx::new(Span::new(dec, at, len), self.fx.clone(), self.pos.clone()).with_replaygain(rg)); }
            None => p.append(crate::fx::Fx::new(dec, self.fx.clone(), self.pos.clone()).with_replaygain(rg)),
        }
        p.set_volume(if self.fade_in.is_some() { 0.0 } else { volume });
        p.play();
        self.loaded = true;
        Ok(())
    }

    pub fn stop(&mut self) {
        self.play_after = false;
        self.queued = None;
        self.excl = None;
        if let Some(p) = &self.player { p.clear(); }
        self.loaded = false;
        // the previous track's unfinished stream isn't needed anymore
        if let Some((dl, _)) = self.stream.take() { if !dl.done() { dl.cancel(); } }
    }
    pub fn play(&mut self) {
        if self.buffering() { self.play_after = true; return; } // will play from the right place once downloaded
        if let Some(x) = &self.excl { x.set_paused(false); }
        if let Some(p) = &self.player { p.play() }
    }
    pub fn pause(&mut self) {
        self.play_after = false;
        for (p, ..) in self.fading.drain(..) { p.stop(); } // pause in the middle of a crossfade — silence immediately
        if let Some(x) = &self.excl { x.set_paused(true); }
        if let Some(p) = &self.player { p.pause() }
    }
    pub fn is_playing(&self) -> bool {
        if let Some(x) = &self.excl { return self.loaded && !x.paused() && !x.finished(); }
        self.loaded && self.player.as_ref().is_some_and(|p| !p.is_paused() && !p.empty())
    }
    /// Position in the track (track time, taking speed into account).
    pub fn position(&self) -> f64 {
        if let Some(x) = &self.excl { return x.position(); }
        if self.player.is_some() { self.pos.get() } else { 0.0 }
    }
    pub fn set_volume(&mut self, v: f32) {
        self.volume = v * v; // quadratic curve — sounds more natural
        if let Some(x) = &self.excl { x.set_volume(v * v); }
        if self.fade_in.is_none() { if let Some(p) = &self.player { p.set_volume(v * v) } }
    }

    /// Crossfade: the current track moves to a separate player and fades out over `secs`; the next one will fade in.
    pub fn begin_crossfade(&mut self, secs: f32) {
        if self.excl.is_some() { return; } // exclusive mode plays one song at a time
        if self._sink.is_none() || self.player.is_none() { return; }
        self.cancel_next();
        let Some(sink) = &self._sink else { return };
        let Some(old) = self.player.take() else { return };
        let dl = self.stream.take().map(|(d, _)| d);
        self.fading.push((old, self.volume, std::time::Instant::now(), secs, dl));
        let p = rodio::Player::connect_new(sink.mixer());
        p.set_volume(0.0);
        self.player = Some(p);
        self.pos = Default::default();
        self.fade_in = Some((std::time::Instant::now(), secs));
        self.loaded = false;
        self.play_after = false;
    }

    /// Call every frame: volumes of the outgoing and incoming tracks during a crossfade.
    pub fn tick(&mut self) -> bool {
        self.fading.retain(|(p, v0, t0, d, _)| {
            let t = (t0.elapsed().as_secs_f32() / d.max(0.1)).min(1.0);
            p.set_volume(v0 * (1.0 - t) * (1.0 - t));
            if t >= 1.0 || p.empty() { p.stop(); false } else { true }
        });
        if let Some((t0, d)) = self.fade_in {
            // the fade-in starts when the new track actually starts playing
            if self.is_playing() {
                let t = (t0.elapsed().as_secs_f32() / d.max(0.1)).min(1.0);
                if let Some(p) = &self.player { p.set_volume(self.volume * t.sqrt()); }
                if t >= 1.0 { self.fade_in = None; }
            } else if !self.loaded { self.fade_in = Some((std::time::Instant::now(), d)); }
        }
        !self.fading.is_empty() || self.fade_in.is_some()
    }
    pub fn seek(&mut self, sec: f64) {
        if let Some((dl, pending)) = &mut self.stream {
            if dl.done() {
                let path = dl.path.clone();
                self.stream = None;
                self.reopen_at(&path, sec);
            } else {
                *pending = Some(sec); // will seek once downloaded
                // stay silent meanwhile: otherwise the old position would play (after a drop — the song from the start)
                if let Some(p) = &self.player { if !p.is_paused() { p.pause(); self.play_after = true; } }
            }
            return;
        }
        if let Some(x) = &self.excl { x.seek(sec); return; }
        if let Some(p) = &self.player { let _ = p.try_seek(Duration::from_secs_f64(sec.max(0.0))); }
    }
    /// The track played to the end.
    pub fn finished(&self) -> bool {
        if let Some(x) = &self.excl { return self.loaded && x.finished(); }
        self.loaded && self.player.as_ref().is_some_and(|p| p.empty())
    }
}

/// A slice of a source: `len` seconds from `start` (a CUE sheet's song inside an album file).
/// Its time starts at 0, so seeking, position and length are the song's own.
struct Span<S> { inner: S, start: f64, len: f64, left: usize }

impl<S: rodio::Source> Span<S> {
    fn new(mut inner: S, start: f64, len: f64) -> Self {
        if start > 0.0 { let _ = inner.try_seek(Duration::from_secs_f64(start)); }
        let left = Self::samples(&inner, len);
        Self { inner, start, len, left }
    }
    /// Whole frames in `secs`: the cut falls between frames, so the next song continues on the very next one.
    fn samples(inner: &S, secs: f64) -> usize {
        (secs.max(0.0) * inner.sample_rate().get() as f64).round() as usize * inner.channels().get() as usize
    }
}

impl<S: rodio::Source> Iterator for Span<S> {
    type Item = rodio::Sample;
    fn next(&mut self) -> Option<rodio::Sample> {
        if self.left == 0 { return None; }
        self.left -= 1;
        self.inner.next()
    }
}

impl<S: rodio::Source> rodio::Source for Span<S> {
    fn current_span_len(&self) -> Option<usize> { Some(self.inner.current_span_len().unwrap_or(self.left).min(self.left)) }
    fn channels(&self) -> rodio::ChannelCount { self.inner.channels() }
    fn sample_rate(&self) -> rodio::SampleRate { self.inner.sample_rate() }
    fn total_duration(&self) -> Option<Duration> { Some(Duration::from_secs_f64(self.len)) }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        let at = pos.as_secs_f64().min(self.len);
        self.inner.try_seek(Duration::from_secs_f64(self.start + at))?;
        self.left = Self::samples(&self.inner, self.len - at);
        Ok(())
    }
}

/// A source that can be told to end early (a queued song the queue no longer wants).
struct Cancel<S> { inner: S, cancel: std::sync::Arc<std::sync::atomic::AtomicBool> }

impl<S: rodio::Source> Iterator for Cancel<S> {
    type Item = rodio::Sample;
    fn next(&mut self) -> Option<rodio::Sample> {
        if self.cancel.load(std::sync::atomic::Ordering::Relaxed) { return None; }
        self.inner.next()
    }
}

impl<S: rodio::Source> rodio::Source for Cancel<S> {
    fn current_span_len(&self) -> Option<usize> { self.inner.current_span_len() }
    fn channels(&self) -> rodio::ChannelCount { self.inner.channels() }
    fn sample_rate(&self) -> rodio::SampleRate { self.inner.sample_rate() }
    fn total_duration(&self) -> Option<Duration> { self.inner.total_duration() }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> { self.inner.try_seek(pos) }
}

/// Audio track from a video file (MP4/MOV) through symphonia — with an explicit audio track choice.
pub struct AudioOfVideo {
    format: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track: u32,
    buf: Vec<f32>,
    pos: usize,
    channels: std::num::NonZero<u16>,
    rate: std::num::NonZero<u32>,
    pub duration: Option<Duration>,
}

impl AudioOfVideo {
    pub fn open(path: &Path, nth: usize) -> Result<Self, String> {
        use symphonia::core::{codecs::DecoderOptions, formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint};
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(e) = path.extension().and_then(|e| e.to_str()) { hint.with_extension(e); }
        let probed = symphonia::default::get_probe()
            .format(&hint, mss, &FormatOptions { enable_gapless: true, ..Default::default() }, &MetadataOptions::default())
            .map_err(|e| lf!("не удалось открыть файл: {e}", "couldn't open the file: {e}"))?;
        let format = probed.format;
        let codecs = symphonia::default::get_codecs();
        let audio: Vec<_> = format.tracks().iter().filter(|t| t.codec_params.sample_rate.is_some()).collect();
        // the chosen track is in a format symphonia lacks (Opus, AC3, DTS…) — that's a job for ffmpeg
        let track = match audio.get(nth) {
            Some(t) if codecs.get_codec(t.codec_params.codec).is_some() => *t,
            Some(_) => return Err(lf!("{}звук в формате, который нужен ffmpeg", "{}the audio is in a format that needs ffmpeg", wavy_core::ffmpeg::NEED)),
            None => audio.iter().copied().find(|t| codecs.get_codec(t.codec_params.codec).is_some())
                .ok_or_else(|| lf!("{}в видео нет звуковой дорожки, которую можно воспроизвести без ffmpeg", "{}the video has no audio track that can be played without ffmpeg", wavy_core::ffmpeg::NEED))?,
        };
        let decoder = codecs.make(&track.codec_params, &DecoderOptions::default()).map_err(|e| e.to_string())?;
        let rate = track.codec_params.sample_rate.and_then(std::num::NonZero::new).ok_or(l!("неизвестная частота", "unknown sample rate"))?;
        let channels = track.codec_params.channels.map(|c| c.count() as u16).and_then(std::num::NonZero::new).unwrap_or(std::num::NonZero::new(2).unwrap());
        let duration = match (track.codec_params.time_base, track.codec_params.n_frames) {
            (Some(tb), Some(n)) => { let t = tb.calc_time(n); Some(Duration::from_secs_f64(t.seconds as f64 + t.frac)) }
            _ => None,
        };
        let id = track.id;
        let mut s = Self { format, decoder, track: id, buf: Vec::new(), pos: 0, channels, rate, duration };
        s.refill();
        Ok(s)
    }

    fn refill(&mut self) -> bool {
        use symphonia::core::{audio::SampleBuffer, errors::Error};
        loop {
            let packet = match self.format.next_packet() { Ok(p) => p, Err(_) => return false };
            if packet.track_id() != self.track { continue; }
            match self.decoder.decode(&packet) {
                Ok(audio) => {
                    // channel count and sample rate come from the decoded audio: MP4 often doesn't specify them
                    let spec = *audio.spec();
                    if let Some(c) = std::num::NonZero::new(spec.channels.count() as u16) { self.channels = c; }
                    if let Some(r) = std::num::NonZero::new(spec.rate) { self.rate = r; }
                    let mut sb = SampleBuffer::<f32>::new(audio.capacity() as u64, spec);
                    sb.copy_interleaved_ref(audio);
                    self.buf.clear();
                    self.buf.extend_from_slice(sb.samples());
                    self.pos = 0;
                    if !self.buf.is_empty() { return true; }
                }
                Err(Error::DecodeError(_)) => continue,
                Err(_) => return false,
            }
        }
    }
}

impl Iterator for AudioOfVideo {
    type Item = rodio::Sample;
    fn next(&mut self) -> Option<rodio::Sample> {
        if self.pos >= self.buf.len() && !self.refill() { return None; }
        let v = self.buf[self.pos];
        self.pos += 1;
        Some(v as rodio::Sample)
    }
}

impl rodio::Source for AudioOfVideo {
    fn current_span_len(&self) -> Option<usize> { Some(self.buf.len().saturating_sub(self.pos).max(1)) }
    fn channels(&self) -> rodio::ChannelCount { self.channels }
    fn sample_rate(&self) -> rodio::SampleRate { self.rate }
    fn total_duration(&self) -> Option<Duration> { self.duration }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        use symphonia::core::{formats::{SeekMode, SeekTo}, units::Time};
        let time = Time::new(pos.as_secs(), pos.subsec_nanos() as f64 / 1e9);
        let _ = self.format.seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(self.track) });
        self.decoder.reset();
        self.buf.clear();
        self.pos = 0;
        Ok(())
    }
}

/// Loudness of a whole song (or a CUE song's slice of its file): feeds every sample to a meter.
/// Formats the built-in decoder lacks go through ffmpeg. `stop` ends it early (None).
pub fn measure(path: &Path, span: Option<(f64, f64)>, ffmpeg: Option<&Path>, stop: &std::sync::atomic::AtomicBool) -> Result<Option<wavy_core::loudness::Meter>, String> {
    fn run<S: rodio::Source>(src: S, stop: &std::sync::atomic::AtomicBool) -> Option<wavy_core::loudness::Meter> {
        let mut m = wavy_core::loudness::Meter::new(src.channels().get() as usize, src.sample_rate().get());
        let mut buf = Vec::with_capacity(8192);
        for x in src {
            buf.push(x);
            if buf.len() == 8192 {
                m.push(&buf);
                buf.clear();
                if stop.load(std::sync::atomic::Ordering::Relaxed) { return None; }
            }
        }
        m.push(&buf);
        Some(m)
    }
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut b = rodio::Decoder::builder().with_data(std::io::BufReader::new(f)).with_byte_len(len).with_seekable(span.is_some());
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) { b = b.with_hint(ext); }
    match b.build() {
        Ok(d) => Ok(match span { Some((at, l)) => run(Span::new(d, at, l), stop), None => run(d, stop) }),
        Err(e) => {
            let ff = ffmpeg.ok_or_else(|| e.to_string())?.to_path_buf();
            let src = FfAudio::open(ff, path, 0, 0.0)?;
            Ok(match span { Some((at, l)) => run(Span::new(src, at, l), stop), None => run(src, stop) })
        }
    }
}

/// The start of a song (or a CUE slice of it), at most `secs` seconds, mixed to mono at `rate` (tempo and key detection).
pub fn decode_mono(path: &Path, span: Option<(f64, f64)>, ffmpeg: Option<&Path>, rate: u32, secs: f64) -> Result<Vec<f32>, String> {
    fn run<S: rodio::Source>(src: S, rate: u32, secs: f64) -> Vec<f32> {
        let two = std::num::NonZero::new(2u16).unwrap();
        let src = rodio::source::UniformSourceIterator::new(src, two, std::num::NonZero::new(rate).unwrap());
        let max = (secs * rate as f64) as usize * 2;
        let mut v = Vec::with_capacity(max / 2);
        let mut it = src.take(max);
        while let (Some(l), Some(r)) = (it.next(), it.next()) { v.push((l + r) * 0.5); }
        v
    }
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut b = rodio::Decoder::builder().with_data(std::io::BufReader::new(f)).with_byte_len(len).with_seekable(span.is_some());
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) { b = b.with_hint(ext); }
    match b.build() {
        Ok(d) => Ok(match span { Some((at, l)) => run(Span::new(d, at, l), rate, secs), None => run(d, rate, secs) }),
        Err(e) => {
            let ff = ffmpeg.ok_or_else(|| e.to_string())?.to_path_buf();
            let src = FfAudio::open(ff, path, 0, 0.0)?;
            Ok(match span { Some((at, l)) => run(Span::new(src, at, l), rate, secs), None => run(src, rate, secs) })
        }
    }
}

/// A whole song (or a CUE slice of it) as two channels at `rate` (for karaoke separation).
pub fn decode_stereo(path: &Path, span: Option<(f64, f64)>, ffmpeg: Option<&Path>, rate: u32) -> Result<(Vec<f32>, Vec<f32>), String> {
    fn run<S: rodio::Source>(src: S, rate: u32) -> (Vec<f32>, Vec<f32>) {
        let two = std::num::NonZero::new(2u16).unwrap();
        let src = rodio::source::UniformSourceIterator::new(src, two, std::num::NonZero::new(rate).unwrap());
        let (mut l, mut r) = (Vec::new(), Vec::new());
        for (i, x) in src.enumerate() { if i % 2 == 0 { l.push(x) } else { r.push(x) } }
        r.resize(l.len(), 0.0);
        (l, r)
    }
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut b = rodio::Decoder::builder().with_data(std::io::BufReader::new(f)).with_byte_len(len).with_seekable(span.is_some());
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) { b = b.with_hint(ext); }
    match b.build() {
        Ok(d) => Ok(match span { Some((at, l)) => run(Span::new(d, at, l), rate), None => run(d, rate) }),
        Err(e) => {
            let ff = ffmpeg.ok_or_else(|| e.to_string())?.to_path_buf();
            let src = FfAudio::open(ff, path, 0, 0.0)?;
            Ok(match span { Some((at, l)) => run(Span::new(src, at, l), rate), None => run(src, rate) })
        }
    }
}

/// A chunk of audio from a file (any: music, MP4, MKV) for Shazam: `secs` seconds from `start`, 16 kHz mono.
/// `audio` — audio track index (for videos with several dubs).
pub fn sample_for_shazam(path: &Path, start: f64, secs: f64, audio: usize, ffmpeg: Option<&Path>) -> Result<Vec<f32>, String> {
    match sample_symphonia(path, start, secs, audio) {
        Err(e) if e.starts_with(wavy_core::ffmpeg::NEED) => {
            let ff = ffmpeg.ok_or_else(|| wavy_core::ffmpeg::human(&e).to_string())?;
            let out = wavy_core::ffmpeg::cmd(ff).args(["-nostdin", "-hide_banner", "-loglevel", "error", "-ss", &format!("{:.3}", start.max(0.0)), "-t", &format!("{secs}")])
                .arg("-i").arg(path).arg("-map").arg(format!("0:a:{audio}?")).args(["-vn", "-ac", "1", "-ar", "16000", "-f", "f32le", "-"])
                .output().map_err(|e| format!("ffmpeg: {e}"))?;
            let v: Vec<f32> = out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
            if v.len() < 16000 * 3 { return Err(l!("слишком мало звука", "too little audio").into()); }
            Ok(v)
        }
        r => r,
    }
}

fn sample_symphonia(path: &Path, start: f64, secs: f64, audio: usize) -> Result<Vec<f32>, String> {
    use symphonia::core::{audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::{FormatOptions, SeekMode, SeekTo}, io::MediaSourceStream, meta::MetadataOptions, probe::Hint, units::Time};
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) { hint.with_extension(e); }
    let mut format = symphonia::default::get_probe().format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| lf!("{}не удалось открыть файл: {e}", "{}couldn't open the file: {e}", wavy_core::ffmpeg::NEED))?.format;
    let codecs = symphonia::default::get_codecs();
    let audio_tracks: Vec<_> = format.tracks().iter().filter(|t| t.codec_params.sample_rate.is_some()).cloned().collect();
    let track = match audio_tracks.get(audio) {
        Some(t) if codecs.get_codec(t.codec_params.codec).is_some() => t.clone(),
        Some(_) => return Err(lf!("{}звук в формате, который нужен ffmpeg", "{}the audio is in a format that needs ffmpeg", wavy_core::ffmpeg::NEED)),
        None => audio_tracks.iter().find(|t| codecs.get_codec(t.codec_params.codec).is_some()).cloned()
            .ok_or_else(|| lf!("{}нет звуковой дорожки, которую можно разобрать", "{}no audio track that can be parsed", wavy_core::ffmpeg::NEED))?,
    };
    let mut dec = codecs.make(&track.codec_params, &DecoderOptions::default()).map_err(|e| e.to_string())?;
    if start > 0.5 {
        let t = Time::new(start as u64, start.fract());
        let _ = format.seek(SeekMode::Coarse, SeekTo::Time { time: t, track_id: Some(track.id) });
    }
    let (mut pcm, mut ch, mut rate) = (Vec::<f32>::new(), 2usize, track.codec_params.sample_rate.unwrap_or(44100));
    loop {
        if pcm.len() as f64 >= secs * rate as f64 * ch as f64 { break; }
        let packet = match format.next_packet() { Ok(p) => p, Err(_) => break };
        if packet.track_id() != track.id { continue; }
        match dec.decode(&packet) {
            Ok(buf) => {
                let spec = *buf.spec();
                ch = spec.channels.count().max(1);
                rate = spec.rate;
                let mut sb = SampleBuffer::<f32>::new(buf.capacity() as u64, spec);
                sb.copy_interleaved_ref(buf);
                pcm.extend_from_slice(sb.samples());
            }
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    if pcm.len() < rate as usize * ch * 3 { return Err(l!("слишком мало звука", "too little audio").into()); }
    Ok(wavy_core::shazam::to_mono_16k(&pcm, ch, rate))
}

/// Audio through ffmpeg (Opus, AC3/E-AC3, DTS, TrueHD…): f32 stereo 48 kHz over a pipe. Seeking restarts with -ss.
pub struct FfAudio {
    ff: std::path::PathBuf,
    path: std::path::PathBuf,
    track: usize,
    child: Option<std::process::Child>,
    out: Option<std::io::BufReader<std::process::ChildStdout>>,
    pub duration: Option<f64>,
}

impl FfAudio {
    pub fn open(ff: std::path::PathBuf, path: &Path, track: usize, at: f64) -> Result<Self, String> {
        // formats the tag reader doesn't know (WMA, DSDIFF, TTA…): ask ffmpeg itself
        let duration = wavy_core::media::duration_of(path).or_else(|| wavy_core::ffmpeg::probe_duration(&ff, path));
        let mut s = Self { ff, path: path.to_path_buf(), track, child: None, out: None, duration };
        s.spawn(at)?;
        Ok(s)
    }

    fn spawn(&mut self, at: f64) -> Result<(), String> {
        use std::process::Stdio;
        self.kill();
        let mut c = wavy_core::ffmpeg::cmd(&self.ff);
        c.args(["-nostdin", "-hide_banner", "-nostats", "-loglevel", "error"]);
        if at > 0.05 { c.arg("-ss").arg(format!("{at:.3}")); }
        c.arg("-i").arg(&self.path).arg("-map").arg(format!("0:a:{}?", self.track))
            .args(["-vn", "-sn", "-dn", "-ac", "2", "-ar", "48000", "-f", "f32le", "-"])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = c.spawn().map_err(|e| lf!("не удалось запустить ffmpeg: {e}", "couldn't start ffmpeg: {e}"))?;
        self.out = child.stdout.take().map(|o| std::io::BufReader::with_capacity(256 * 1024, o));
        self.child = Some(child);
        Ok(())
    }

    fn kill(&mut self) {
        self.out = None;
        if let Some(mut c) = self.child.take() { let _ = c.kill(); let _ = c.wait(); }
    }
}

impl Drop for FfAudio { fn drop(&mut self) { self.kill(); } }

impl Iterator for FfAudio {
    type Item = rodio::Sample;
    fn next(&mut self) -> Option<rodio::Sample> {
        use std::io::Read;
        let mut b = [0u8; 4];
        self.out.as_mut()?.read_exact(&mut b).ok()?;
        Some(f32::from_le_bytes(b) as rodio::Sample)
    }
}

impl rodio::Source for FfAudio {
    fn current_span_len(&self) -> Option<usize> { None }
    fn channels(&self) -> rodio::ChannelCount { std::num::NonZero::new(2).unwrap() }
    fn sample_rate(&self) -> rodio::SampleRate { std::num::NonZero::new(48000).unwrap() }
    fn total_duration(&self) -> Option<Duration> { self.duration.map(Duration::from_secs_f64) }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        let _ = self.spawn(pos.as_secs_f64());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;
    use std::sync::{atomic::AtomicBool, Arc};

    fn block(v: f32, frames: usize) -> SamplesBuffer {
        SamplesBuffer::new(std::num::NonZero::new(2).unwrap(), std::num::NonZero::new(44100).unwrap(), vec![v; frames * 2])
    }

    /// Two songs in one player follow each other sample by sample: no silence between them,
    /// and the second song's position moves only once it is actually heard.
    #[test]
    fn queued_song_follows_without_a_gap() {
        let (player, mut out) = rodio::Player::new();
        let fx = crate::fx::Shared::default();
        let (p1, p2) = (crate::fx::Pos::default(), crate::fx::Pos::default());
        player.append(crate::fx::Fx::new(block(0.25, 1000), fx.clone(), p1.clone()));
        player.append(crate::fx::Fx::new(Cancel { inner: block(0.5, 1000), cancel: Arc::new(AtomicBool::new(false)) }, fx, p2.clone()));
        player.play();
        let first: Vec<f32> = out.by_ref().take(2000).collect();
        assert!(first.iter().all(|x| (*x - 0.25).abs() < 1e-3), "first song intact");
        assert_eq!(p2.get(), 0.0, "the next song hasn't started yet");
        let second: Vec<f32> = out.by_ref().take(2000).collect();
        assert!(second.iter().all(|x| (*x - 0.5).abs() < 1e-3), "the next song starts on the very next sample: {:?}", &second[..8]);
        assert!(p2.get() > 0.0);
    }

    /// A CUE song is exactly its slice of the album file, and the next slice continues on the next frame.
    #[test]
    fn span_cuts_exact_frames() {
        // 1 s of a ramp: sample value = frame index
        let ramp = || SamplesBuffer::new(std::num::NonZero::new(2).unwrap(), std::num::NonZero::new(1000).unwrap(), (0..1000).flat_map(|i| [i as f32, i as f32]).collect::<Vec<f32>>());
        let a: Vec<f32> = Span::new(ramp(), 0.0, 0.25).collect();
        let b: Vec<f32> = Span::new(ramp(), 0.25, 0.75).collect();
        assert_eq!(a.len(), 500);
        assert_eq!((a[0], a[499]), (0.0, 249.0));
        assert_eq!((b[0], *b.last().unwrap()), (250.0, 999.0));
        let mut c = Span::new(ramp(), 0.25, 0.5);
        rodio::Source::try_seek(&mut c, Duration::from_secs_f64(0.1)).unwrap();
        let c: Vec<f32> = c.collect();
        assert_eq!((c[0], c.len()), (350.0, 800));
    }

    /// A queued song the queue no longer wants ends at once: the player sees the current one finish.
    #[test]
    fn cancelled_song_is_skipped() {
        let (player, mut out) = rodio::Player::new();
        let fx = crate::fx::Shared::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let p2 = crate::fx::Pos::default();
        player.append(crate::fx::Fx::new(block(0.25, 100), fx.clone(), Default::default()));
        player.append(crate::fx::Fx::new(Cancel { inner: block(0.5, 100), cancel: cancel.clone() }, fx, p2.clone()));
        player.play();
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        let all: Vec<f32> = out.by_ref().take(1000).collect();
        assert!(all.iter().all(|x| (*x - 0.5).abs() > 0.1), "nothing of the cancelled song is heard");
        assert_eq!(p2.get(), 0.0);
        assert!(player.empty());
    }
}
