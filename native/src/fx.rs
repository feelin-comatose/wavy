//! Audio effects on top of any source: speed (nightcore/slowed, or keeping the pitch: WSOLA time-stretch), 10-band equalizer,
//! volume normalization and a soft limiter. Plus an honest position in the track: rodio's built-in one
//! counts real time, so at speed ≠ 1 the seek bar would be wrong.
//!
//! Settings change on the fly: the effect rereads them every ~2048 frames (≈40 ms).
use rodio::Source;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const BANDS: [f32; 10] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub speed: f32,
    /// change the speed without changing the pitch (time-stretch) instead of like a tape
    pub keep_pitch: bool,
    /// silent (casting: another device plays), the visualizer still moves
    pub mute: bool,
    pub eq_on: bool,
    /// band gains, dB (−12…+12)
    pub eq: [f32; 10],
    pub normalize: bool,
    /// equalizer preamp, dB (≤ 0; headphone correction lowers the level so boosted bands don't clip)
    pub preamp: f32,
    /// equalizer filter width (1.1; AutoEq profiles are made for 1.41)
    pub q: f32,
    /// parametric equalizer (empty — off); runs after the 10 bands, and the preamp applies to it too
    pub peq: Vec<wavy_core::autoeq::Filter>,
}

impl Default for Settings {
    fn default() -> Self { Self { speed: 1.0, keep_pitch: false, mute: false, eq_on: false, eq: [0.0; 10], normalize: false, preamp: 0.0, q: 1.1, peq: Vec::new() } }
}

/// Settings shared by all tracks (changed from the UI).
#[derive(Clone, Default)]
pub struct Shared {
    settings: Arc<Mutex<(Settings, u64)>>,
    /// the last played samples, for the visualizer
    pub tap: crate::viz::Tap,
}

impl Shared {
    pub fn set(&self, s: Settings) {
        let mut g = self.settings.lock().unwrap();
        if g.0 != s { g.0 = s; g.1 += 1; }
    }
    fn snapshot(&self) -> (Settings, u64) { self.settings.lock().unwrap().clone() }
}

/// Position in the track (source seconds), updated by the effect.
#[derive(Clone, Default)]
pub struct Pos(Arc<AtomicU64>);
impl Pos {
    pub fn get(&self) -> f64 { f64::from_bits(self.0.load(Ordering::Relaxed)) }
    fn set(&self, v: f64) { self.0.store(v.to_bits(), Ordering::Relaxed) }
}

#[derive(Clone, Copy, Default)]
struct Biquad { b0: f32, b1: f32, b2: f32, a1: f32, a2: f32 }

impl Biquad {
    /// Peaking filter (RBJ cookbook).
    fn peaking(f: f32, q: f32, db: f32, fs: f32) -> Self {
        let a = 10f32.powf(db / 40.0);
        let w = 2.0 * PI * f / fs;
        let (sn, cs) = w.sin_cos();
        let alpha = sn / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Self { b0: (1.0 + alpha * a) / a0, b1: -2.0 * cs / a0, b2: (1.0 - alpha * a) / a0, a1: -2.0 * cs / a0, a2: (1.0 - alpha / a) / a0 }
    }

    /// Low or high shelf with a Q (RBJ cookbook), as AutoEq's LSC/HSC filters.
    fn shelf(high: bool, f: f32, q: f32, db: f32, fs: f32) -> Self {
        let a = 10f32.powf(db / 40.0);
        let w = 2.0 * PI * f / fs;
        let (sn, cs) = w.sin_cos();
        let beta = 2.0 * a.sqrt() * sn / (2.0 * q);
        let s = if high { -1.0 } else { 1.0 }; // the high shelf mirrors the signs of the (A−1)·cos terms
        let a0 = (a + 1.0) + s * (a - 1.0) * cs + beta;
        Self {
            b0: a * ((a + 1.0) - s * (a - 1.0) * cs + beta) / a0,
            b1: s * 2.0 * a * ((a - 1.0) - s * (a + 1.0) * cs) / a0,
            b2: a * ((a + 1.0) - s * (a - 1.0) * cs - beta) / a0,
            a1: -s * 2.0 * ((a - 1.0) + s * (a + 1.0) * cs) / a0,
            a2: ((a + 1.0) + s * (a - 1.0) * cs - beta) / a0,
        }
    }

    fn of(f: &wavy_core::autoeq::Filter, fs: f32) -> Self {
        use wavy_core::autoeq::Kind;
        let q = f.q.clamp(0.1, 20.0);
        match f.kind { Kind::Pk => Self::peaking(f.freq, q, f.gain, fs), Kind::Ls => Self::shelf(false, f.freq, q, f.gain, fs), Kind::Hs => Self::shelf(true, f.freq, q, f.gain, fs) }
    }
}

const MAX_CH: usize = 8;
const SPAN: usize = 2048;

/// WSOLA time-stretch: plays `speed` times faster or slower at the same pitch. Each step takes a piece of the input
/// near where it should be (the analysis position moves `hop × speed`), shifted by up to `tol` frames to where it
/// best continues what was played (cross-correlation), and cross-fades it in over `hop` frames.
struct Stretch {
    ch: usize,
    hop: usize,
    tol: usize,
    /// input frames (interleaved), `start` = the absolute index of the first one
    buf: Vec<f32>,
    start: usize,
    /// absolute index of the input frame the next piece should start near
    ana: f64,
    /// where the piece being played started (absolute)
    prev: usize,
    /// output frames ready (interleaved) and how many were handed out
    out: Vec<f32>,
    out_i: usize,
    /// the input ran out
    ended: bool,
    fade: Vec<f32>,
}

impl Stretch {
    fn new(ch: usize, rate: u32) -> Self {
        let hop = ((rate as usize) / 86).clamp(128, 1024) & !1; // ≈ 12 ms (512 at 44.1 kHz): pieces of ≈ 23 ms
        let fade = (0..hop).map(|i| { let x = (i as f32 + 0.5) / hop as f32; (x * PI / 2.0).sin().powi(2) }).collect();
        Self { ch, hop, tol: hop / 2, buf: Vec::new(), start: 0, ana: 0.0, prev: 0, out: Vec::new(), out_i: 0, ended: false, fade }
    }

    /// A fresh stretcher for input read from now on (`_secs` only documents where: positions are relative).
    fn restart(ch: usize, rate: u32, _secs: f64) -> Self { Self::new(ch, rate) }

    /// Have input frames up to (absolute) `end`; false if the input ended before.
    fn fill<I: Iterator<Item = f32>>(&mut self, src: &mut I, end: usize) -> bool {
        while self.start + self.buf.len() / self.ch < end {
            if self.ended { return false; }
            for _ in 0..self.ch { match src.next() { Some(x) => self.buf.push(x), None => { self.ended = true; let n = self.buf.len() / self.ch * self.ch; self.buf.truncate(n); return false; } } }
        }
        true
    }

    fn mono(&self, abs: usize) -> f32 {
        let i = (abs - self.start) * self.ch;
        self.buf[i..i + self.ch].iter().sum::<f32>()
    }

    /// One step: `hop` output frames into `out`. False at the end of the input.
    fn step<I: Iterator<Item = f32>>(&mut self, src: &mut I, speed: f32) -> bool {
        let (hop, tol, ch) = (self.hop, self.tol, self.ch);
        // the natural continuation of the piece playing now
        let cont = self.prev + hop;
        let want = (self.ana.round() as usize).max(self.start + tol);
        let lo = want - tol;
        let have_all = self.fill(src, (want + tol + hop).max(cont + hop));
        let avail = self.start + self.buf.len() / ch;
        if avail < cont + hop { return false; }
        // the best place near `want`: the piece that continues `cont…cont+hop` most alike (every 4th frame compared)
        let hi = (want + tol).min(avail.saturating_sub(hop));
        let mut best = (f32::MIN, cont.clamp(lo, hi.max(lo)));
        if have_all || hi > lo {
            let tpl: Vec<f32> = (0..hop).step_by(4).map(|i| self.mono(cont + i)).collect();
            for k in lo..=hi.max(lo) {
                if k + hop > avail { break; }
                let (mut xy, mut yy) = (0.0f32, 1e-9f32);
                for (j, t) in tpl.iter().enumerate() { let y = self.mono(k + j * 4); xy += t * y; yy += y * y; }
                let score = xy / yy.sqrt();
                if score > best.0 { best = (score, k); }
            }
        }
        let k = if best.1 + hop <= avail { best.1 } else { cont };
        self.out.clear();
        self.out_i = 0;
        for i in 0..hop {
            let w = self.fade[i];
            let (a, b) = ((cont + i - self.start) * ch, (k + i - self.start) * ch);
            for c in 0..ch { self.out.push(self.buf[a + c] * (1.0 - w) + self.buf[b + c] * w); }
        }
        self.prev = k;
        self.ana += hop as f64 * speed as f64;
        // drop what no later step can reach
        let keep = (self.prev + hop).min((self.ana as usize).saturating_sub(tol)).max(self.start);
        let drop = (keep - self.start) * ch;
        if drop >= 8192 { self.buf.drain(..drop); self.start = keep; }
        true
    }

    /// The next output frame into `frame`; false at the end.
    fn next<I: Iterator<Item = f32>>(&mut self, src: &mut I, speed: f32, frame: &mut [f32]) -> bool {
        if self.out_i >= self.out.len() && !self.step(src, speed) { return false; }
        let i = self.out_i;
        frame[..self.ch].copy_from_slice(&self.out[i..i + self.ch]);
        self.out_i += self.ch;
        true
    }
}

pub struct Fx<S: Source> {
    inner: S,
    shared: Shared,
    pos: Pos,
    version: u64,
    settings: Settings,
    // current chunk
    ch: usize,
    rate: u32,
    left: usize, // samples until the end of the chunk
    frame_i: usize,
    // equalizer: active bands and their per-channel state (x1, x2, y1, y2)
    filters: Vec<Biquad>,
    state: Vec<[[f32; 4]; MAX_CH]>,
    // volume normalization
    ms: f32,
    gain: f32,
    heard: f32,
    secs: f64,
    frame: [f32; MAX_CH],
    /// ReplayGain from the file's tags (volume factor): with normalization on it replaces the adaptive gain
    replaygain: Option<f32>,
    /// mono samples collected for the visualizer, handed over in batches (one lock per batch, not per sample)
    tap_buf: Vec<f32>,
    /// time-stretch, while the speed changes without the pitch
    stretch: Option<Stretch>,
}

impl<S: Source> Fx<S> {
    pub fn new(inner: S, shared: Shared, pos: Pos) -> Self {
        let (settings, version) = shared.snapshot();
        let mut fx = Self {
            inner, shared, pos, version: u64::MAX, settings, ch: 2, rate: 44100, left: 0, frame_i: 0,
            filters: Vec::new(), state: Vec::new(), ms: 0.0, gain: 1.0, heard: 0.0, secs: 0.0, frame: [0.0; MAX_CH], replaygain: None, tap_buf: Vec::with_capacity(crate::viz::BATCH), stretch: None,
        };
        fx.version = version.wrapping_sub(1);
        fx.pos.set(0.0);
        fx
    }

    /// Use the file's ReplayGain (when normalization is on) instead of measuring loudness on the fly.
    pub fn with_replaygain(mut self, g: Option<f32>) -> Self { self.replaygain = g; self }

    fn rebuild(&mut self) {
        let fs = self.rate as f32;
        let old = std::mem::take(&mut self.filters);
        self.filters = if self.settings.eq_on {
            BANDS.iter().zip(self.settings.eq.iter())
                .filter(|(f, db)| db.abs() > 0.05 && **f < fs * 0.45)
                .map(|(f, db)| Biquad::peaking(*f, self.settings.q.clamp(0.3, 4.0), *db, fs)).collect()
        } else { Vec::new() };
        self.filters.extend(self.settings.peq.iter().filter(|f| f.on && f.gain.abs() > 0.05 && f.freq < fs * 0.45).map(|f| Biquad::of(f, fs)));
        if self.filters.len() != old.len() { self.state = vec![[[0.0; 4]; MAX_CH]; self.filters.len()]; }
    }

    /// Start of a new chunk: reread settings and format.
    fn new_span(&mut self) {
        let (ch, rate) = (self.inner.channels().get() as usize, self.inner.sample_rate().get());
        let (s, v) = self.shared.snapshot();
        let fmt_changed = ch != self.ch || rate != self.rate;
        self.ch = ch.min(MAX_CH);
        self.rate = rate;
        if v != self.version || fmt_changed {
            let eq_changed = s.eq != self.settings.eq || s.eq_on != self.settings.eq_on || s.q != self.settings.q || s.peq != self.settings.peq;
            self.settings = s;
            self.version = v;
            if eq_changed || fmt_changed || self.filters.is_empty() == (self.settings.eq_on || !self.settings.peq.is_empty()) { self.rebuild(); }
        }
        // time-stretch on, off, or the format changed under it (a few ms of buffered input are skipped when it goes off)
        let want = self.stretching();
        if !want || fmt_changed || self.stretch.as_ref().is_some_and(|s| s.ch != self.ch) {
            if self.stretch.is_some() && want { self.stretch = Some(Stretch::restart(self.ch, self.rate, self.secs)); } else if !want { self.stretch = None; }
        }
        if want && self.stretch.is_none() { self.stretch = Some(Stretch::restart(self.ch, self.rate, self.secs)); }
        let inner_left = if self.stretch.is_some() { usize::MAX } else { self.inner.current_span_len().unwrap_or(usize::MAX) };
        let per = SPAN * self.ch;
        self.left = inner_left.min(per).max(self.ch);
        self.left -= self.left % self.ch.max(1);
        if self.left == 0 { self.left = self.ch; }
    }

    fn stretching(&self) -> bool { self.settings.keep_pitch && (self.settings.speed - 1.0).abs() > 0.01 }

    fn process_frame(&mut self) -> bool {
        let ch = self.ch;
        let speed = self.settings.speed.clamp(0.5, 2.0);
        if let Some(st) = &mut self.stretch {
            if !st.next(&mut self.inner, speed, &mut self.frame) { return false; }
        } else {
            for c in 0..ch {
                match self.inner.next() { Some(x) => self.frame[c] = x, None => return false }
            }
        }
        // equalizer
        for (bi, f) in self.filters.iter().enumerate() {
            let st = &mut self.state[bi];
            for c in 0..ch {
                let s = &mut st[c];
                let x = self.frame[c];
                let y = f.b0 * x + f.b1 * s[0] + f.b2 * s[1] - f.a1 * s[2] - f.a2 * s[3];
                s[1] = s[0]; s[0] = x; s[3] = s[2]; s[2] = y;
                self.frame[c] = y;
            }
        }
        // normalization: average power over ~3 s → gain toward the target level (smoothly, within ×0.3…×3)
        let dt = 1.0 / self.rate as f32;
        if let (true, Some(rg)) = (self.settings.normalize, self.replaygain) {
            // the file knows its own loudness: a fixed gain, reached smoothly
            self.gain += (rg - self.gain) * (dt / 0.3).min(1.0);
        } else if self.settings.normalize {
            let p = self.frame[..ch].iter().map(|x| x * x).sum::<f32>() / ch as f32;
            self.ms += (p - self.ms) * (dt / 3.0).min(1.0);
            self.heard += dt;
            if self.heard > 1.0 && self.ms > 1e-7 {
                let want = (0.16 / self.ms.sqrt()).clamp(0.3, 3.0);
                self.gain += (want - self.gain) * (dt / 1.5).min(1.0);
            }
        } else {
            self.gain += (1.0 - self.gain) * (dt / 0.3).min(1.0);
        }
        let needs_limit = self.gain > 1.0 || !self.filters.is_empty();
        let pre = if (self.settings.eq_on || !self.settings.peq.is_empty()) && self.settings.preamp < 0.0 { 10f32.powf(self.settings.preamp.max(-20.0) / 20.0) } else { 1.0 };
        for c in 0..ch {
            let mut y = self.frame[c] * self.gain * pre;
            // soft limiting: louder than 0.9 is smoothly pressed toward 1.0 (no crackle)
            if needs_limit && y.abs() > 0.9 { y = y.signum() * (0.9 + 0.1 * ((y.abs() - 0.9) / 0.1).tanh()); }
            self.frame[c] = y;
        }
        // track time: a stretched frame stands for `speed` frames of the track
        self.secs += dt as f64 * if self.stretch.is_some() { speed as f64 } else { 1.0 };
        if self.frame_i % 256 == 0 { self.pos.set(self.secs); }
        self.tap_buf.push(self.frame[..ch].iter().sum::<f32>() / ch as f32);
        if self.tap_buf.len() >= crate::viz::BATCH { self.shared.tap.push(&self.tap_buf, self.rate); self.tap_buf.clear(); }
        if self.settings.mute { self.frame[..ch].fill(0.0); }
        true
    }
}

impl<S: Source> Iterator for Fx<S> {
    type Item = rodio::Sample;
    fn next(&mut self) -> Option<rodio::Sample> {
        if self.frame_i == 0 {
            if self.left == 0 { self.new_span(); }
            if !self.process_frame() { self.pos.set(self.secs); return None; }
        }
        let v = self.frame[self.frame_i];
        self.frame_i += 1;
        if self.frame_i >= self.ch { self.frame_i = 0; }
        self.left = self.left.saturating_sub(1);
        Some(v)
    }
}

impl<S: Source> Source for Fx<S> {
    fn current_span_len(&self) -> Option<usize> { Some(if self.left == 0 { SPAN * self.ch } else { self.left }) }
    fn channels(&self) -> rodio::ChannelCount { std::num::NonZero::new(self.ch as u16).unwrap_or(std::num::NonZero::<u16>::MIN) }
    /// speed = sample rate times the factor (pitch changes along with speed)
    fn sample_rate(&self) -> rodio::SampleRate {
        let f = if self.stretching() { 1.0 } else { self.settings.speed.clamp(0.5, 2.0) };
        let r = (self.rate as f32 * f).round() as u32;
        std::num::NonZero::new(r.max(1000)).unwrap_or(std::num::NonZero::<u32>::MIN)
    }
    fn total_duration(&self) -> Option<Duration> { self.inner.total_duration() }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.inner.try_seek(pos)?;
        self.secs = pos.as_secs_f64();
        self.pos.set(self.secs);
        self.frame_i = 0;
        self.left = 0;
        if self.stretch.is_some() { self.stretch = Some(Stretch::restart(self.ch, self.rate, self.secs)); }
        for s in &mut self.state { *s = [[0.0; 4]; MAX_CH]; }
        Ok(())
    }
}

/// Equalizer presets.
pub const PRESETS: &[(&str, [f32; 10])] = &[
    ("Ровно", [0.0; 10]),
    ("Бас", [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Вокал", [-2.0, -2.0, -1.0, 1.0, 3.0, 4.0, 3.0, 1.0, 0.0, -1.0]),
    ("Электроника", [5.0, 4.0, 1.0, 0.0, -2.0, 1.0, 0.0, 2.0, 4.0, 5.0]),
    ("Рок", [4.0, 3.0, 1.0, -1.0, -2.0, -1.0, 1.0, 3.0, 4.0, 4.0]),
    ("Мягче верхи", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, -3.0, -5.0, -6.0]),
    ("Наушники-затычки", [3.0, 2.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.0, 1.0, 0.0]),
];

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    fn tone(f: f32, secs: f32) -> SamplesBuffer {
        let n = (44100.0 * secs) as usize;
        let v: Vec<f32> = (0..n).flat_map(|i| { let x = (2.0 * PI * f * i as f32 / 44100.0).sin() * 0.5; [x, x] }).collect();
        SamplesBuffer::new(std::num::NonZero::new(2).unwrap(), std::num::NonZero::new(44100).unwrap(), v)
    }

    fn rms(v: &[f32]) -> f32 { (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt() }

    /// Zero crossings per second of the left channel: the pitch.
    fn crossings(v: &[f32], secs: f32) -> f32 { v.chunks(2).map(|f| f[0]).collect::<Vec<_>>().windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f32 / secs }

    #[test]
    fn keeps_the_pitch_at_another_speed() {
        for speed in [1.5f32, 0.75] {
            let sh = Shared::default();
            sh.set(Settings { speed, keep_pitch: true, ..Default::default() });
            let pos = Pos::default();
            let fx = Fx::new(tone(440.0, 2.0), sh, pos.clone());
            assert_eq!(fx.sample_rate().get(), 44100, "the rate stays: the pitch doesn't change");
            let out: Vec<f32> = fx.collect();
            let secs = out.len() as f32 / 2.0 / 44100.0;
            assert!((secs - 2.0 / speed).abs() < 0.05, "{speed}: {secs} s");
            let f = crossings(&out[8820..out.len() - 8820], secs - 0.2); // 0.1 s off each end
            assert!((f - 440.0).abs() < 6.0, "{speed}: {f} Hz");
            // no clicks: the level stays even
            assert!((rms(&out[8820..out.len() - 8820]) - 0.3535).abs() < 0.03, "{speed}: rms {}", rms(&out[8820..out.len() - 8820]));
            assert!((pos.get() - 2.0).abs() < 0.05, "{speed}: track time {}", pos.get());
        }
    }

    #[test]
    fn passthrough_and_position() {
        let sh = Shared::default();
        let pos = Pos::default();
        let fx = Fx::new(tone(440.0, 1.0), sh, pos.clone());
        let out: Vec<f32> = fx.collect();
        assert_eq!(out.len(), 88200);
        assert!((rms(&out) - 0.3535).abs() < 0.01);
        assert!((pos.get() - 1.0).abs() < 0.01, "{}", pos.get());
    }

    #[test]
    fn eq_boosts_band() {
        let sh = Shared::default();
        let mut s = Settings::default();
        s.eq_on = true;
        s.eq[2] = 12.0; // 125 Hz
        sh.set(s);
        let out: Vec<f32> = Fx::new(tone(125.0, 1.0), sh.clone(), Pos::default()).collect();
        let hi: Vec<f32> = Fx::new(tone(4000.0, 1.0), sh, Pos::default()).collect();
        assert!(rms(&out[20000..]) > 0.6, "буст не сработал: {}", rms(&out[20000..]));
        assert!((rms(&hi[20000..]) - 0.3535).abs() < 0.03, "задело другие частоты: {}", rms(&hi[20000..]));
        assert!(out.iter().all(|x| x.abs() <= 1.0));
    }

    #[test]
    fn preamp_lowers_the_level() {
        let sh = Shared::default();
        sh.set(Settings { eq_on: true, preamp: -6.0, q: wavy_core::autoeq::Q, ..Default::default() });
        let out: Vec<f32> = Fx::new(tone(1000.0, 1.0), sh.clone(), Pos::default()).collect();
        assert!((rms(&out[20000..]) / 0.3535 - 0.501).abs() < 0.01, "{}", rms(&out[20000..]));
        // the preamp belongs to the equalizer: off with it
        sh.set(Settings { eq_on: false, preamp: -6.0, ..Default::default() });
        let out: Vec<f32> = Fx::new(tone(1000.0, 1.0), sh, Pos::default()).collect();
        assert!((rms(&out[20000..]) - 0.3535).abs() < 0.01);
        // AutoEq's bands are the equalizer's bands
        assert_eq!(BANDS, wavy_core::autoeq::BANDS);
    }

    /// Parametric filters: a low shelf lifts the lows and leaves the highs, a high shelf the other way round,
    /// a peaking filter only around its frequency; a switched-off filter does nothing; the preamp applies.
    #[test]
    fn parametric_filters() {
        use wavy_core::autoeq::{Filter, Kind};
        let level = |peq: Vec<Filter>, preamp: f32, f: f32| {
            let sh = Shared::default();
            sh.set(Settings { peq, preamp, ..Default::default() });
            let out: Vec<f32> = Fx::new(tone(f, 1.0), sh, Pos::default()).collect();
            20.0 * (rms(&out[20000..]) / 0.3535).log10()
        };
        let ls = vec![Filter { kind: Kind::Ls, freq: 200.0, gain: 6.0, q: 0.71, on: true }];
        assert!((level(ls.clone(), 0.0, 40.0) - 6.0).abs() < 0.5, "{}", level(ls.clone(), 0.0, 40.0));
        assert!(level(ls.clone(), 0.0, 8000.0).abs() < 0.3);
        let hs = vec![Filter { kind: Kind::Hs, freq: 4000.0, gain: -6.0, q: 0.71, on: true }];
        assert!((level(hs.clone(), 0.0, 15000.0) + 6.0).abs() < 0.5, "{}", level(hs.clone(), 0.0, 15000.0));
        assert!(level(hs, 0.0, 100.0).abs() < 0.3);
        let pk = vec![Filter { kind: Kind::Pk, freq: 1000.0, gain: -9.0, q: 2.0, on: true }];
        assert!((level(pk.clone(), 0.0, 1000.0) + 9.0).abs() < 0.3);
        assert!(level(pk, 0.0, 125.0).abs() < 0.3);
        assert!(level(vec![Filter { on: false, gain: 9.0, ..Default::default() }], 0.0, 1000.0).abs() < 0.1);
        assert!((level(vec![Filter { gain: 0.0, ..Default::default() }], -6.0, 1000.0) + 6.0).abs() < 0.1);
    }

    #[test]
    fn speed_reports_rate_and_keeps_track_time() {
        let sh = Shared::default();
        sh.set(Settings { speed: 1.25, ..Default::default() });
        let pos = Pos::default();
        let mut fx = Fx::new(tone(440.0, 2.0), sh, pos.clone());
        let _ = fx.next();
        assert_eq!(fx.sample_rate().get(), 55125);
        let _: Vec<f32> = fx.collect();
        assert!((pos.get() - 2.0).abs() < 0.01); // position is track time, not real time
    }

    #[test]
    fn replaygain_is_a_fixed_gain() {
        let sh = Shared::default();
        sh.set(Settings { normalize: true, ..Default::default() });
        let quiet: Vec<f32> = tone(440.0, 4.0).map(|x| x * 0.1).collect();
        let level = rms(&quiet[quiet.len() - 44100..]);
        let src = SamplesBuffer::new(std::num::NonZero::new(2).unwrap(), std::num::NonZero::new(44100).unwrap(), quiet);
        // −6 dB from the tags: half as loud, not lifted like the adaptive mode would
        let out: Vec<f32> = Fx::new(src, sh, Pos::default()).with_replaygain(Some(0.5)).collect();
        let tail = rms(&out[out.len() - 44100..]);
        assert!((tail / level - 0.5).abs() < 0.02, "{tail} vs {level}");
    }

    #[test]
    fn normalize_lifts_quiet() {
        let sh = Shared::default();
        sh.set(Settings { normalize: true, ..Default::default() });
        let quiet: Vec<f32> = tone(440.0, 8.0).map(|x| x * 0.1).collect();
        let src = SamplesBuffer::new(std::num::NonZero::new(2).unwrap(), std::num::NonZero::new(44100).unwrap(), quiet);
        let out: Vec<f32> = Fx::new(src, sh, Pos::default()).collect();
        let tail = rms(&out[out.len() - 44100..]);
        assert!(tail > 0.1, "тихий трек не подтянулся: {tail}");
    }
}
