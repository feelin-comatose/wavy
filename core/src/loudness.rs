//! Loudness of songs without ReplayGain tags, measured the way ReplayGain 2.0 does it: EBU R128 / ITU-R BS.1770
//! integrated loudness (K-weighting, 400 ms blocks every 100 ms, absolute gate −70 LUFS, relative gate −10 LU),
//! and the gain that brings it to −18 LUFS. The decoding is the app's; this only sees samples.
use serde::{Deserialize, Serialize};

/// ReplayGain 2.0 reference level.
pub const REFERENCE: f64 = -18.0;

/// What a measurement leaves in the library (`Library::gains`, by track id).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gain {
    /// track gain, dB
    pub track: f32,
    /// sample peak (1.0 = full scale)
    pub peak: f32,
    /// album gain, dB, when the whole album was measured together
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_peak: Option<f32>,
}

impl Gain {
    /// As a volume factor, like `local::replaygain_of`: album gain when asked for and known; the peak keeps it from clipping.
    pub fn factor(&self, album: bool) -> f32 {
        let (db, peak) = match (album, self.album) { (true, Some(a)) => (a, self.album_peak.unwrap_or(self.peak)), _ => (self.track, self.peak) };
        let g = 10f32.powf(db.clamp(-24.0, 24.0) / 20.0);
        if peak > 0.0 { g.min(1.0 / peak) } else { g }
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad { b0: f64, b1: f64, b2: f64, a1: f64, a2: f64 }

/// The two K-weighting stages for a sample rate (the formulas libebur128 uses, valid at any rate).
fn k_weighting(fs: f64) -> [Biquad; 2] {
    use std::f64::consts::PI;
    let (f0, g, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (PI * f0 / fs).tan();
    let vh = 10f64.powf(g / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad { b0: (vh + vb * k / q + k * k) / a0, b1: 2.0 * (k * k - vh) / a0, b2: (vh - vb * k / q + k * k) / a0, a1: 2.0 * (k * k - 1.0) / a0, a2: (1.0 - k / q + k * k) / a0 };
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (PI * f0 / fs).tan();
    let a0 = 1.0 + k / q + k * k;
    let hp = Biquad { b0: 1.0, b1: -2.0, b2: 1.0, a1: 2.0 * (k * k - 1.0) / a0, a2: (1.0 - k / q + k * k) / a0 };
    [shelf, hp]
}

/// Feeds on interleaved samples; collects the energy of every 400 ms block (100 ms apart).
pub struct Meter {
    ch: usize,
    filters: [Biquad; 2],
    /// per channel, per stage: x1, x2, y1, y2
    state: Vec<[[f64; 4]; 2]>,
    /// weighted mean-square sums of the last four 100 ms quarters
    quarters: [f64; 4],
    q_len: usize,
    q_at: usize,
    q_sum: f64,
    filled: usize,
    frame: usize,
    blocks: Vec<f64>,
    pub peak: f32,
}

impl Meter {
    pub fn new(channels: usize, rate: u32) -> Self {
        let ch = channels.max(1);
        Self { ch, filters: k_weighting(rate as f64), state: vec![[[0.0; 4]; 2]; ch], quarters: [0.0; 4], q_len: (rate as usize / 10).max(1), q_at: 0, q_sum: 0.0, filled: 0, frame: 0, blocks: Vec::new(), peak: 0.0 }
    }

    pub fn push(&mut self, samples: &[f32]) {
        for (i, &x) in samples.iter().enumerate() {
            let c = (self.frame + i) % self.ch;
            self.peak = self.peak.max(x.abs());
            let mut v = x as f64;
            for (f, s) in self.filters.iter().zip(self.state[c].iter_mut()) {
                let y = f.b0 * v + f.b1 * s[0] + f.b2 * s[1] - f.a1 * s[2] - f.a2 * s[3];
                s[1] = s[0]; s[0] = v; s[3] = s[2]; s[2] = y;
                v = y;
            }
            self.q_sum += v * v; // every channel weighs 1 (stereo; surround weights are left out)
            if c == self.ch - 1 {
                self.q_at += 1;
                if self.q_at == self.q_len {
                    self.quarters.rotate_left(1);
                    self.quarters[3] = self.q_sum / self.q_len as f64;
                    self.q_sum = 0.0;
                    self.q_at = 0;
                    self.filled += 1;
                    if self.filled >= 4 { self.blocks.push(self.quarters.iter().sum::<f64>() / 4.0); }
                }
            }
        }
        self.frame = (self.frame + samples.len()) % self.ch;
    }

    /// The block energies so far (for an album: all its songs' blocks together).
    pub fn blocks(&self) -> &[f64] { &self.blocks }
}

fn lufs(energy: f64) -> f64 { -0.691 + 10.0 * energy.log10() }

/// Gated integrated loudness of these blocks, LUFS; None for silence.
pub fn integrated(blocks: &[f64]) -> Option<f64> {
    let gated: Vec<f64> = blocks.iter().copied().filter(|&e| e > 0.0 && lufs(e) > -70.0).collect();
    if gated.is_empty() { return None; }
    let rel = lufs(gated.iter().sum::<f64>() / gated.len() as f64) - 10.0;
    let kept: Vec<f64> = gated.into_iter().filter(|&e| lufs(e) > rel).collect();
    if kept.is_empty() { return None; }
    Some(lufs(kept.iter().sum::<f64>() / kept.len() as f64))
}

/// The ReplayGain 2.0 gain for a loudness, dB.
pub fn gain_db(lufs: f64) -> f32 { (REFERENCE - lufs) as f32 }

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(f: f64, db: f64, secs: f64, rate: u32) -> Vec<f32> {
        let a = 10f64.powf(db / 20.0);
        (0..(secs * rate as f64) as usize).flat_map(|i| { let x = (a * (2.0 * std::f64::consts::PI * f * i as f64 / rate as f64).sin()) as f32; [x, x] }).collect()
    }

    /// EBU Tech 3341 case 1 and 2: a stereo 1 kHz sine at −23 dBFS reads −23 LUFS, at −33 dBFS −33 LUFS, at any rate.
    #[test]
    fn reference_tones() {
        for rate in [44100, 48000, 96000] {
            for db in [-23.0, -33.0] {
                let mut m = Meter::new(2, rate);
                m.push(&sine(1000.0, db, 20.0, rate));
                let l = integrated(m.blocks()).unwrap();
                assert!((l - db).abs() < 0.1, "{rate} Hz, {db} dBFS → {l:.2} LUFS");
            }
        }
    }

    /// Case 3: 10 s at −36, 60 s at −23, 10 s at −36 dBFS → −23 LUFS (the relative gate drops the quiet parts).
    #[test]
    fn relative_gate() {
        let mut m = Meter::new(2, 48000);
        for (db, s) in [(-36.0, 10.0), (-23.0, 60.0), (-36.0, 10.0)] { m.push(&sine(1000.0, db, s, 48000)); }
        assert!((integrated(m.blocks()).unwrap() + 23.0).abs() < 0.1);
        assert!(integrated(&[]).is_none());
        let mut quiet = Meter::new(2, 48000);
        quiet.push(&vec![0.0; 96000]);
        assert!(integrated(quiet.blocks()).is_none());
    }

    #[test]
    fn gain_and_factor() {
        assert_eq!(gain_db(-23.0), 5.0);
        let g = Gain { track: -6.0, peak: 0.9, album: Some(-3.0), album_peak: Some(0.95) };
        assert!((g.factor(false) - 0.501).abs() < 0.01);
        assert!((g.factor(true) - 0.708).abs() < 0.01);
        // a gain above 0 dB stops where the peak would clip
        assert!((Gain { track: 6.0, peak: 0.8, ..Default::default() }.factor(false) - 1.25).abs() < 1e-3);
        // chunks split anywhere give the same result
        let s = sine(440.0, -20.0, 5.0, 44100);
        let (mut a, mut b) = (Meter::new(2, 44100), Meter::new(2, 44100));
        a.push(&s);
        for c in s.chunks(777) { b.push(c); }
        assert_eq!(a.blocks().len(), b.blocks().len());
        assert!((integrated(a.blocks()).unwrap() - integrated(b.blocks()).unwrap()).abs() < 1e-9);
    }
}
