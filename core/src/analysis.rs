//! Tempo and key of a song (for Auto-DJ and smart playlists): BPM from the autocorrelation of an onset envelope
//! (spectral flux), the key from a chroma profile matched against the Krumhansl–Schmuckler major/minor profiles,
//! written in Camelot notation ("8A" = A minor), where neighbours mix well.
use realfft::RealFftPlanner;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub bpm: f32,
    /// Camelot code: "1A"…"12A" minor, "1B"…"12B" major ("" — unknown)
    pub key: String,
}

/// Analyse mono samples (any rate; the middle minute is enough).
pub fn analyse(mono: &[f32], rate: u32) -> Analysis {
    let take = (rate as usize * 60).min(mono.len());
    let start = (mono.len() - take) / 2;
    let part = &mono[start..start + take];
    Analysis { bpm: bpm(part, rate).unwrap_or(0.0), key: key(part, rate).unwrap_or_default() }
}

fn hann(n: usize) -> Vec<f32> { (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect() }

/// Tempo in beats per minute (70…180), None for silence or no pulse.
pub fn bpm(mono: &[f32], rate: u32) -> Option<f32> {
    let (n, hop) = (1024usize, 256usize);
    if mono.len() < n * 8 { return None; }
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
    let win = hann(n);
    let (mut buf, mut spec) = (fft.make_input_vec(), fft.make_output_vec());
    let mut prev = vec![0f32; n / 2 + 1];
    let low = (200.0 * n as f32 / rate as f32).ceil() as usize;
    // two onset curves: the low end (kick, bass) and everything else. Each gets an equal say, since hi-hats on every
    // off-beat would otherwise outvote the kick and pull the beat to a 2:3 pattern.
    let (mut lows, mut highs) = (Vec::with_capacity(mono.len() / hop), Vec::with_capacity(mono.len() / hop));
    for at in (0..mono.len() - n).step_by(hop) {
        for i in 0..n { buf[i] = mono[at + i] * win[i]; }
        fft.process(&mut buf, &mut spec).ok()?;
        // spectral flux: how much louder each bin got; log scale above (so quiet onsets count), plain magnitude in
        // the low end, where the kick should stand out over the little low rumble every other hit has
        let (mut lo, mut hi) = (0.0, 0.0);
        for (k, c) in spec.iter().enumerate() {
            let m = if k < low { c.norm() } else { (1.0 + 1000.0 * c.norm()).ln() };
            let up = (m - prev[k]).max(0.0);
            if k < low { lo += up } else { hi += up }
            prev[k] = m;
        }
        lows.push(lo);
        highs.push(hi);
    }
    let fps = rate as f32 / hop as f32;
    let (lows, highs) = (onsets(&lows, fps), onsets(&highs, fps));
    if lows.is_none() && highs.is_none() { return None; }
    let len = lows.as_ref().or(highs.as_ref()).map(Vec::len)?;
    let o: Vec<f32> = (0..len).map(|i| lows.as_ref().map_or(0.0, |v| v[i]) + highs.as_ref().map_or(0.0, |v| v[i])).collect();
    // autocorrelation of the onsets at every lag up to four beats of the slowest tempo
    let lag = |b: f32| fps * 60.0 / b;
    let max = (lag(60.0) * 4.0).ceil() as usize + 2;
    if o.len() <= max * 2 { return None; }
    let ac: Vec<f32> = (0..=max).map(|l| o.iter().zip(&o[l..]).map(|(a, b)| a * b).sum::<f32>() / (o.len() - l) as f32).collect();
    let at = |l: f32| { let i = l.floor() as usize; let f = l - i as f32; ac[i] * (1.0 - f) + ac[(i + 1).min(max)] * f };
    // a real beat lines up again at 2, 3 and 4 beats; a 2:3 or off-beat pattern doesn't at all of them.
    // The prior leans toward ~120 BPM, where listeners usually feel the beat.
    let comb = |b: f32| { let l = lag(b); (1..=4).map(|k| at(l * k as f32)).sum::<f32>() };
    let score = |b: f32| comb(b) * (-0.5 * ((b / 120.0).log2() / 0.9).powi(2)).exp();
    let mut b = (600..=2000).map(|x| x as f32 / 10.0).max_by(|x, y| score(*x).total_cmp(&score(*y)))?;
    // half time and the beat line up alike at whole beats; when the hits are there on the half-beat too, it's the beat
    if b * 2.0 <= 180.0 && comb(b) > 0.0 && comb(b * 2.0) >= 0.85 * comb(b) { b *= 2.0; }
    while b < 70.0 { b *= 2.0; }
    while b > 180.0 { b /= 2.0; }
    Some((b * 10.0).round() / 10.0)
}

/// An onset curve ready for autocorrelation: the slow trend removed, peaks a little wider (a beat period is rarely a
/// whole number of frames, so one-frame peaks would miss themselves), around zero (so lags where onsets don't line up
/// count against a tempo) and scaled to unit spread. None when there are no onsets.
fn onsets(env: &[f32], fps: f32) -> Option<Vec<f32>> {
    let w = (fps * 0.5) as usize;
    let mean: Vec<f32> = (0..env.len()).map(|i| { let a = i.saturating_sub(w); let b = (i + w).min(env.len()); env[a..b].iter().sum::<f32>() / (b - a) as f32 }).collect();
    let o: Vec<f32> = env.iter().zip(&mean).map(|(e, m)| (e - m).max(0.0)).collect();
    let o: Vec<f32> = (0..o.len()).map(|i| [(-2i32, 1.0f32), (-1, 2.0), (0, 3.0), (1, 2.0), (2, 1.0)].iter()
        .map(|(d, w)| o.get((i as i32 + d).max(0) as usize).copied().unwrap_or(0.0) * w).sum::<f32>() / 9.0).collect();
    let avg = o.iter().sum::<f32>() / o.len() as f32;
    let sd = (o.iter().map(|x| (x - avg) * (x - avg)).sum::<f32>() / o.len() as f32).sqrt();
    if sd <= 1e-6 { return None; }
    Some(o.iter().map(|x| (x - avg) / sd).collect())
}

const MAJOR: [f32; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR: [f32; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

/// Camelot code of a key: `tonic` 0 = C … 11 = B.
pub fn camelot(tonic: usize, minor: bool) -> String {
    // C major = 8B, A minor = 8A; each fifth up adds one
    // a minor key sits on the number of its relative major (three semitones up)
    let major = if minor { tonic + 3 } else { tonic };
    let n = (major * 7 + 7) % 12;
    format!("{}{}", n + 1, if minor { 'A' } else { 'B' })
}

/// The key as Camelot code, None for silence.
pub fn key(mono: &[f32], rate: u32) -> Option<String> {
    let n = 8192usize;
    if mono.len() < n * 4 { return None; }
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
    let win = hann(n);
    let (mut buf, mut spec) = (fft.make_input_vec(), fft.make_output_vec());
    let mut chroma = [0f32; 12];
    let bin_hz = rate as f32 / n as f32;
    for at in (0..mono.len() - n).step_by(n / 2) {
        for i in 0..n { buf[i] = mono[at + i] * win[i]; }
        fft.process(&mut buf, &mut spec).ok()?;
        for (k, c) in spec.iter().enumerate() {
            let f = k as f32 * bin_hz;
            if !(55.0..=2000.0).contains(&f) { continue; }
            let midi = 69.0 + 12.0 * (f / 440.0).log2();
            let pc = (midi.round() as i32).rem_euclid(12) as usize;
            chroma[pc] += c.norm().sqrt();
        }
    }
    let total: f32 = chroma.iter().sum();
    if total <= 1e-6 { return None; }
    let corr = |p: &[f32; 12], t: usize| {
        let (mx, my) = (chroma.iter().sum::<f32>() / 12.0, p.iter().sum::<f32>() / 12.0);
        let (mut xy, mut xx, mut yy) = (0.0, 0.0, 0.0);
        for i in 0..12 { let (x, y) = (chroma[(i + t) % 12] - mx, p[i] - my); xy += x * y; xx += x * x; yy += y * y; }
        xy / (xx * yy).sqrt().max(1e-9)
    };
    let (t, minor, _) = (0..12).flat_map(|t| [(t, false, corr(&MAJOR, t)), (t, true, corr(&MINOR, t))]).max_by(|a, b| a.2.total_cmp(&b.2))?;
    Some(camelot(t, minor))
}

/// Camelot (number, minor) from a code.
fn parse(code: &str) -> Option<(u32, bool)> {
    let (n, l) = code.split_at(code.len().checked_sub(1)?);
    Some((n.parse().ok().filter(|n| (1..=12).contains(n))?, l.eq_ignore_ascii_case("A")))
}

/// How well two keys mix: 0 = the same, 1 = a neighbour (±1, or the relative major/minor), more = further.
pub fn key_distance(a: &str, b: &str) -> u32 {
    let (Some((na, ma)), Some((nb, mb))) = (parse(a), parse(b)) else { return 3 };
    let d = { let d = na.abs_diff(nb); d.min(12 - d) };
    d + if ma != mb { 1 } else { 0 }
}

/// Tempo difference as a share, allowing half/double time (a 70 BPM song mixes with a 140 one).
pub fn bpm_distance(a: f32, b: f32) -> f32 {
    if a <= 0.0 || b <= 0.0 { return 0.3; }
    [b, b * 2.0, b / 2.0].iter().map(|x| (a - x).abs() / a).fold(f32::MAX, f32::min)
}

/// An Auto-DJ order: starting from the first track, each next one is the closest remaining in key and tempo
/// (tracks without analysis keep their place at the end, in their order).
pub fn dj_order(ids: &[String], info: impl Fn(&str) -> Option<Analysis>) -> Vec<String> {
    let (mut known, unknown): (Vec<(String, Analysis)>, Vec<String>) = {
        let mut k = Vec::new();
        let mut u = Vec::new();
        for id in ids { match info(id).filter(|a| a.bpm > 0.0 || !a.key.is_empty()) { Some(a) => k.push((id.clone(), a)), None => u.push(id.clone()) } }
        (k, u)
    };
    let mut out = Vec::with_capacity(ids.len());
    if known.is_empty() { return unknown; }
    let mut cur = known.remove(0);
    out.push(cur.0.clone());
    while !known.is_empty() {
        let cost = |a: &Analysis| key_distance(&cur.1.key, &a.key).min(4) as f32 + bpm_distance(cur.1.bpm, a.bpm) * 25.0;
        let i = (0..known.len()).min_by(|&x, &y| cost(&known[x].1).total_cmp(&cost(&known[y].1))).unwrap();
        cur = known.remove(i);
        out.push(cur.0.clone());
    }
    out.extend(unknown);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    /// A drum-like click (a decaying noise burst) every beat.
    fn clicks(bpm: f32, secs: f32, rate: u32) -> Vec<f32> {
        let n = (secs * rate as f32) as usize;
        let period = 60.0 / bpm * rate as f32;
        let mut seed = 1u32;
        (0..n).map(|i| {
            let t = i as f32 % period;
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 9) as f32 / (1 << 23) as f32 * 2.0 - 1.0;
            noise * (-t / (rate as f32 * 0.02)).exp() * 0.8
        }).collect()
    }

    #[test]
    fn finds_the_tempo() {
        for want in [90.0f32, 120.0, 128.0, 140.0, 174.0] {
            // a bare click has no off-beats, so half time is as right as the beat itself (Auto-DJ treats them alike)
            let got = bpm(&clicks(want, 30.0, 44100), 44100).unwrap();
            assert!(bpm_distance(want, got) <= 0.01, "{want}: {got}");
            if (80.0..=150.0).contains(&want) { assert!((got - want).abs() <= 1.0, "{want}: {got}"); }
        }
        assert_eq!(bpm(&vec![0.0; 44100 * 10], 44100), None);
    }

    /// A kick on every beat and a hi-hat on every eighth (the hats must not pull the beat to 2:3).
    fn drums(bpm: f32, secs: f32, rate: u32) -> Vec<f32> {
        let beat = 60.0 / bpm * rate as f32;
        let hats = clicks(bpm * 2.0, secs, rate);
        hats.iter().enumerate().map(|(i, h)| {
            let t = (i as f32 % beat) / rate as f32;
            0.15 * h + 0.9 * (2.0 * PI * (50.0 + 80.0 * (-t * 30.0).exp()) * t).sin() * (-t * 12.0).exp()
        }).collect()
    }

    #[test]
    fn hats_dont_fool_it() {
        for want in [95.0f32, 126.0, 170.0] {
            let got = bpm(&drums(want, 40.0, 22050), 22050).unwrap();
            assert!((got - want).abs() <= 1.0, "{want}: {got}");
        }
    }

    /// Chords of a key, each a few seconds: i–iv–v–i in A minor, I–IV–V–I in G major.
    fn chords(roots: &[(f32, bool)], rate: u32) -> Vec<f32> {
        let mut v = Vec::new();
        for &(root, minor) in roots {
            let third = if minor { 3.0 } else { 4.0 };
            let freqs: Vec<f32> = [0.0, third, 7.0, 12.0].iter().map(|s| root * 2f32.powf(s / 12.0)).collect();
            for i in 0..rate as usize * 3 {
                let t = i as f32 / rate as f32;
                v.push(freqs.iter().map(|f| (2.0 * PI * f * t).sin()).sum::<f32>() * 0.15);
            }
        }
        v
    }

    #[test]
    fn finds_the_key() {
        let a = 220.0;
        let st = |n: f32| a * 2f32.powf(n / 12.0);
        // A minor: Am Dm Em Am
        assert_eq!(key(&chords(&[(st(0.0), true), (st(5.0), true), (st(7.0), true), (st(0.0), true)], 22050), 22050).as_deref(), Some("8A"));
        // G major: G C D G (G = A − 2)
        assert_eq!(key(&chords(&[(st(-2.0), false), (st(3.0), false), (st(5.0), false), (st(-2.0), false)], 22050), 22050).as_deref(), Some("9B"));
    }

    #[test]
    fn camelot_wheel() {
        assert_eq!(camelot(0, false), "8B"); // C major
        assert_eq!(camelot(9, true), "8A"); // A minor
        assert_eq!(camelot(7, false), "9B"); // G major
        assert_eq!(camelot(4, true), "9A"); // E minor
        assert_eq!(camelot(5, false), "7B"); // F major
        assert_eq!(camelot(1, true), "12A"); // C# minor
        assert_eq!(key_distance("8A", "8A"), 0);
        assert_eq!(key_distance("8A", "9A"), 1);
        assert_eq!(key_distance("8A", "8B"), 1);
        assert_eq!(key_distance("12A", "1A"), 1);
        assert_eq!(key_distance("8A", "2B"), 7);
        assert!(bpm_distance(140.0, 70.0) < 0.01 && bpm_distance(120.0, 126.0) < 0.06);
    }

    #[test]
    fn orders_a_mix() {
        let info = |id: &str| -> Option<Analysis> {
            Some(match id { "a" => Analysis { bpm: 120.0, key: "8A".into() }, "far" => Analysis { bpm: 170.0, key: "2B".into() },
                "near" => Analysis { bpm: 122.0, key: "9A".into() }, "mid" => Analysis { bpm: 128.0, key: "10A".into() }, _ => return None })
        };
        let ids: Vec<String> = ["a", "far", "x", "mid", "near"].iter().map(|s| s.to_string()).collect();
        assert_eq!(dj_order(&ids, info), vec!["a", "near", "mid", "far", "x"]);
    }
}
