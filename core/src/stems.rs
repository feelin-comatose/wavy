//! Karaoke: splitting a song into the music and the voice with an MDX-Net model (from Ultimate Vocal
//! Remover). This file is the signal processing around the model: the song is cut into overlapping chunks,
//! each chunk becomes a spectrogram (STFT), the model turns it into the instrumental's spectrogram, and the
//! inverse STFT brings it back to sound. The model itself runs in `native` (onnxruntime), passed in as `infer`.
//! It mirrors UVR's MDX code (torch.stft/istft with center=True and a periodic Hann window).
use realfft::{num_complex::Complex32, RealFftPlanner};
use std::path::{Path, PathBuf};

/// The model and how it was trained (UVR's model_data.json).
pub struct Model {
    pub file: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub n_fft: usize,
    pub hop: usize,
    pub dim_f: usize,
    pub dim_t: usize,
    /// the model's output is a touch quiet: UVR scales it back
    pub compensate: f32,
}

/// UVR's karaoke model: takes the lead voice out and keeps backing vocals.
/// The time axis is cut to 128 frames instead of the trained 256 (`patch_model`), as UVR's "segment size"
/// does: about half the memory (≈ 0.5 GB while it works) for nearly the same result.
pub const MODEL: Model = Model {
    file: "UVR_MDXNET_KARA_2.onnx",
    url: "https://github.com/TRvlvr/model_repo/releases/download/all_public_uvr_models/UVR_MDXNET_KARA_2.onnx",
    size: 52_786_726,
    n_fft: 5120, hop: 1024, dim_f: 2048, dim_t: 128, compensate: 1.065,
};

/// MDX models declare a 256-frame time axis on their input and output, though nothing inside depends on
/// it: rewrite those two declarations to `dim_t` (128…16383, same byte length, so nothing else moves).
pub fn patch_model(mut bytes: Vec<u8>, dim_f: usize, dim_t: usize) -> Result<Vec<u8>, String> {
    if dim_t == 256 { return Ok(bytes); }
    if !(128..16384).contains(&dim_t) || !(128..16384).contains(&dim_f) { return Err("segment size out of range".into()); }
    let v2 = |x: usize| [(x as u8 & 0x7f) | 0x80, (x >> 7) as u8];
    // dims 4, dim_f, 256 of a TensorShapeProto: (0a len 08 varint) each
    let mut pat = vec![0x0a, 2, 8, 4, 0x0a, 3, 8];
    pat.extend(v2(dim_f));
    pat.extend([0x0a, 3, 8, 0x80, 2]);
    let at: Vec<usize> = bytes.windows(pat.len()).enumerate().filter(|(_, w)| *w == pat.as_slice()).map(|(i, _)| i).collect();
    if at.len() != 2 { return Err(format!("unexpected model layout ({} shapes)", at.len())); }
    for i in at { let e = i + pat.len(); bytes[e - 2..e].copy_from_slice(&v2(dim_t)); }
    Ok(bytes)
}

pub const RATE: u32 = 44_100;

/// Where a song's parts are kept: `<dir>/<sha16(id)>.music.<ext>` and `.voice.<ext>`.
pub fn part_path(dir: &Path, id: &str, voice: bool, ext: &str) -> PathBuf {
    dir.join(format!("{}.{}.{ext}", crate::sha16(id.as_bytes()), if voice { "voice" } else { "music" }))
}

/// A song's separated part if it was made: mp3 (with ffmpeg) or wav.
pub fn existing(dir: &Path, id: &str, voice: bool) -> Option<PathBuf> {
    ["mp3", "wav"].iter().map(|e| part_path(dir, id, voice, e)).find(|p| p.exists())
}

fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect()
}

/// Reflect padding like torch (the edge sample isn't repeated).
fn reflect(x: &[f32], pad: usize) -> Vec<f32> {
    let n = x.len();
    let at = |i: isize| -> f32 {
        let mut i = i;
        if n == 1 { return x[0]; }
        let p = 2 * (n as isize - 1);
        i = i.rem_euclid(p);
        if i >= n as isize { i = p - i; }
        x[i as usize]
    };
    (-(pad as isize)..(n + pad) as isize).map(at).collect()
}

struct Stft { n_fft: usize, hop: usize, window: Vec<f32>, fwd: std::sync::Arc<dyn realfft::RealToComplex<f32>>, inv: std::sync::Arc<dyn realfft::ComplexToReal<f32>> }

impl Stft {
    fn new(n_fft: usize, hop: usize) -> Self {
        let mut p = RealFftPlanner::<f32>::new();
        Self { n_fft, hop, window: hann(n_fft), fwd: p.plan_fft_forward(n_fft), inv: p.plan_fft_inverse(n_fft) }
    }

    /// One channel → frames × bins (complex), center=True.
    fn forward(&self, x: &[f32]) -> Vec<Vec<Complex32>> {
        let padded = reflect(x, self.n_fft / 2);
        let frames = 1 + x.len() / self.hop;
        let mut buf = self.fwd.make_input_vec();
        (0..frames).map(|f| {
            let s = f * self.hop;
            for i in 0..self.n_fft { buf[i] = padded[s + i] * self.window[i]; }
            let mut out = self.fwd.make_output_vec();
            self.fwd.process(&mut buf, &mut out).expect("fft");
            out
        }).collect()
    }

    /// frames × bins → `len` samples (overlap-add, divided by the window's envelope; center=True).
    fn inverse(&self, spec: &[Vec<Complex32>], len: usize) -> Vec<f32> {
        let total = self.n_fft + self.hop * (spec.len() - 1);
        let (mut out, mut env) = (vec![0f32; total], vec![0f32; total]);
        let mut time = self.inv.make_output_vec();
        for (f, frame) in spec.iter().enumerate() {
            let mut c = frame.clone();
            // a real signal: the DC and Nyquist bins have no imaginary part
            c[0].im = 0.0;
            if let Some(last) = c.last_mut() { last.im = 0.0; }
            self.inv.process(&mut c, &mut time).expect("ifft");
            let s = f * self.hop;
            for i in 0..self.n_fft {
                out[s + i] += time[i] / self.n_fft as f32 * self.window[i];
                env[s + i] += self.window[i] * self.window[i];
            }
        }
        let start = self.n_fft / 2;
        (0..len).map(|i| { let e = env[start + i]; if e > 1e-8 { out[start + i] / e } else { 0.0 } }).collect()
    }
}

/// Split a stereo song (two channels at 44.1 kHz) into the music without the voice. `infer` runs the model
/// on one chunk: input and output are `[1, 4, dim_f, dim_t]` (L re, L im, R re, R im), flattened.
/// `progress(done, total)` after each chunk; return false from it to stop.
pub fn separate(m: &Model, left: &[f32], right: &[f32], mut infer: impl FnMut(&[f32]) -> Result<Vec<f32>, String>, mut progress: impl FnMut(usize, usize) -> bool) -> Result<(Vec<f32>, Vec<f32>), String> {
    let n = left.len();
    let stft = Stft::new(m.n_fft, m.hop);
    let chunk = m.hop * (m.dim_t - 1);
    let trim = m.n_fft / 2;
    let gen = chunk - 2 * trim;
    let pad = gen - n % gen;
    let padded = |x: &[f32]| { let mut v = vec![0f32; trim]; v.extend_from_slice(x); v.resize(trim + n + pad + trim, 0.0); v };
    let (pl, pr) = (padded(left), padded(right));
    let total = (n + pad) / gen;
    let (mut out_l, mut out_r) = (Vec::with_capacity(n + pad), Vec::with_capacity(n + pad));
    let bins = m.n_fft / 2 + 1;
    let plane = m.dim_f * m.dim_t;
    for k in 0..total {
        let s = k * gen;
        let specs = [stft.forward(&pl[s..s + chunk]), stft.forward(&pr[s..s + chunk])];
        // [4, dim_f, dim_t]: channel-major, then frequency, then time
        let mut input = vec![0f32; 4 * plane];
        for (c, spec) in specs.iter().enumerate() {
            for (t, frame) in spec.iter().enumerate().take(m.dim_t) {
                for f in 0..m.dim_f {
                    input[(2 * c) * plane + f * m.dim_t + t] = frame[f].re;
                    input[(2 * c + 1) * plane + f * m.dim_t + t] = frame[f].im;
                }
            }
        }
        let output = infer(&input)?;
        if output.len() != input.len() { return Err(format!("model output {} != {}", output.len(), input.len())); }
        for (c, out) in [&mut out_l, &mut out_r].into_iter().enumerate() {
            let spec: Vec<Vec<Complex32>> = (0..m.dim_t).map(|t| (0..bins).map(|f| if f < m.dim_f {
                Complex32::new(output[(2 * c) * plane + f * m.dim_t + t], output[(2 * c + 1) * plane + f * m.dim_t + t])
            } else { Complex32::new(0.0, 0.0) }).collect()).collect();
            let wave = stft.inverse(&spec, chunk);
            out.extend(wave[trim..chunk - trim].iter().map(|x| x * m.compensate));
        }
        if !progress(k + 1, total) { return Err("stopped".into()); }
    }
    out_l.truncate(n);
    out_r.truncate(n);
    Ok((out_l, out_r))
}

/// 16-bit stereo WAV.
pub fn write_wav(path: &Path, left: &[f32], right: &[f32]) -> std::io::Result<()> {
    let data = (left.len() * 4) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    let q = |x: f32| ((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes();
    for (l, r) in left.iter().zip(right) { b.extend_from_slice(&q(*l)); b.extend_from_slice(&q(*r)); }
    std::fs::write(path, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stft_round_trip() {
        let s = Stft::new(64, 16);
        let x: Vec<f32> = (0..1000).map(|i| (i as f32 * 0.05).sin() * 0.5 + ((i * 37 % 11) as f32 / 30.0)).collect();
        let y = s.inverse(&s.forward(&x), x.len());
        let err = x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 1e-4, "{err}");
    }

    #[test]
    fn a_model_that_changes_nothing_gives_the_song_back() {
        // small settings so the test is quick; the cut between chunks must not be heard
        let m = Model { file: "", url: "", size: 0, n_fft: 256, hop: 64, dim_f: 128, dim_t: 32, compensate: 1.0 };
        let n = 10_000;
        let l: Vec<f32> = (0..n).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
        let r: Vec<f32> = (0..n).map(|i| (i as f32 * 0.003).cos() * 0.3).collect();
        let mut chunks = 0;
        let (ol, or) = separate(&m, &l, &r, |x| Ok(x.to_vec()), |_, _| { chunks += 1; true }).unwrap();
        assert_eq!((ol.len(), or.len()), (n, n));
        assert!(chunks > 3);
        // the top bin (Nyquist) is dropped like the model drops it: these signals have nothing there
        let err = l.iter().zip(&ol).chain(r.iter().zip(&or)).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 2e-3, "{err}");
    }

    #[test]
    fn patches_the_time_axis() {
        let shape = |t: [u8; 2]| { let mut v = vec![9u8, 9, 0x0a, 2, 8, 4, 0x0a, 3, 8, 0x80, 0x10, 0x0a, 3, 8]; v.extend(t); v.push(7); v };
        let model: Vec<u8> = [shape([0x80, 2]), shape([0x80, 2])].concat();
        let out = patch_model(model.clone(), 2048, 128).unwrap();
        assert_eq!(out, [shape([0x80, 1]), shape([0x80, 1])].concat());
        assert_eq!(patch_model(model.clone(), 2048, 256).unwrap(), model);
        assert!(patch_model(model[..20].to_vec(), 2048, 128).is_err());
    }

    #[test]
    fn picks_the_wheel() {
        let files = serde_json::json!([
            {"filename": "onnxruntime-1.31.0-cp311-cp311-win_amd64.whl", "url": "a"},
            {"filename": "onnxruntime-1.31.0-cp313-cp313t-manylinux_2_28_x86_64.whl", "url": "free-threaded"},
            {"filename": "onnxruntime-1.31.0-cp313-cp313-win_amd64.whl", "url": "b"},
            {"filename": "onnxruntime-1.31.0-cp39-cp39-manylinux_2_28_x86_64.whl", "url": "c"},
            {"filename": "onnxruntime-1.31.0-cp310-cp310-manylinux_2_28_x86_64.whl", "url": "d"},
            {"filename": "onnxruntime-1.31.0.tar.gz", "url": "src"},
        ]);
        assert_eq!(pick_wheel(&files, "win_amd64", "").as_deref(), Some("b"));
        assert_eq!(pick_wheel(&files, "manylinux", "x86_64").as_deref(), Some("d"));
        assert_eq!(pick_wheel(&files, "macosx", "arm64"), None);
    }

    #[test]
    fn reflect_like_torch() {
        assert_eq!(reflect(&[1.0, 2.0, 3.0, 4.0], 2), vec![3.0, 2.0, 1.0, 2.0, 3.0, 4.0, 3.0, 2.0]);
    }
}

/// onnxruntime, the engine that runs the model: downloaded on first use, one library kept. It comes from
/// the Python package on PyPI (14–22 MB; the library inside is the plain C one), or from Microsoft's
/// release archive (up to 83 MB) if PyPI doesn't answer.
pub const ORT_VERSION: &str = "1.31.0";

/// The library's file name on this system.
pub fn ort_lib_name() -> &'static str {
    if cfg!(windows) { "onnxruntime.dll" } else if cfg!(target_os = "macos") { "libonnxruntime.dylib" } else { "libonnxruntime.so" }
}

/// Microsoft's release archive for this system; None — no build for it.
pub fn ort_archive() -> Option<String> {
    let plat = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "win-x64", ("windows", "aarch64") => "win-arm64",
        ("linux", "x86_64") => "linux-x64", ("linux", "aarch64") => "linux-aarch64",
        ("macos", "aarch64") => "osx-arm64", ("macos", "x86_64") => "osx-x86_64",
        _ => return None,
    };
    let ext = if cfg!(windows) { "zip" } else { "tgz" };
    Some(format!("https://github.com/microsoft/onnxruntime/releases/download/v{ORT_VERSION}/onnxruntime-{plat}-{ORT_VERSION}.{ext}"))
}

/// The Python package's file name tag for this system.
fn wheel_tag() -> Option<(&'static str, &'static str)> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => ("win_amd64", ""), ("windows", "aarch64") => ("win_arm64", ""),
        ("linux", "x86_64") => ("manylinux", "x86_64"), ("linux", "aarch64") => ("manylinux", "aarch64"),
        ("macos", "aarch64") => ("macosx", "arm64"), ("macos", "x86_64") => ("macosx", "x86_64"),
        _ => return None,
    })
}

/// The best wheel in PyPI's file list: this system's, for a regular (not free-threaded) CPython, newest Python.
pub fn pick_wheel(files: &serde_json::Value, os: &str, arch: &str) -> Option<String> {
    let mut v: Vec<(String, String)> = files.as_array()?.iter().filter_map(|f| Some((f["filename"].as_str()?.to_string(), f["url"].as_str()?.to_string())))
        .filter(|(n, _)| n.ends_with(".whl") && n.contains(os) && n.contains(arch) && n.contains("-cp3") && !n.split('-').nth(3).is_some_and(|abi| abi.ends_with('t')))
        .collect();
    // "cp313" > "cp312"… (numbers, not text: cp39 < cp310)
    let py = |n: &str| n.split('-').nth(2).and_then(|t| t.strip_prefix("cp")).and_then(|t| t.parse::<u32>().ok()).unwrap_or(0);
    v.sort_by_key(|(n, _)| std::cmp::Reverse(py(n)));
    v.into_iter().next().map(|x| x.1)
}

/// Where to download onnxruntime from: the PyPI wheel, else Microsoft's archive.
pub fn ort_source() -> Option<String> {
    let from_pypi = || -> Option<String> {
        let (os, arch) = wheel_tag()?;
        let mut r = crate::http().get(&format!("https://pypi.org/pypi/onnxruntime/{ORT_VERSION}/json")).call().ok()?;
        let v: serde_json::Value = serde_json::from_str(&r.body_mut().read_to_string().ok()?).ok()?;
        pick_wheel(&v["urls"], os, arch)
    };
    from_pypi().or_else(ort_archive)
}

/// Download `url` to `dest` (through a .part file). `progress(got, total)`; false from it stops.
pub fn fetch(url: &str, dest: &Path, mut progress: impl FnMut(u64, u64) -> bool) -> Result<(), String> {
    use std::io::{Read, Write};
    if let Some(d) = dest.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
    let resp = crate::http().get(url).call().map_err(|e| lf!("не удалось скачать: {e}", "couldn't download: {e}"))?;
    let total: u64 = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
    let part = dest.with_extension("part");
    let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut r = resp.into_body().into_with_config().limit(u64::MAX).reader();
    let (mut buf, mut got) = (vec![0u8; 256 * 1024], 0u64);
    loop {
        let n = r.read(&mut buf).map_err(|e| lf!("загрузка прервалась: {e}", "the download was interrupted: {e}"))?;
        if n == 0 { break; }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        if !progress(got, total) { drop(f); let _ = std::fs::remove_file(&part); return Err("stopped".into()); }
    }
    drop(f);
    if total > 0 && got != total { let _ = std::fs::remove_file(&part); return Err(l!("загрузка оборвалась", "the download was cut short").into()); }
    std::fs::rename(&part, dest).map_err(|e| e.to_string())
}

/// Take the onnxruntime library out of the release archive into `dir` (as `ort_lib_name()`).
pub fn extract_ort(archive: &Path, dir: &Path) -> Result<PathBuf, String> {
    let dest = dir.join(ort_lib_name());
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // the real library: "onnxruntime.dll", "libonnxruntime.so.1.22.0", "libonnxruntime.1.22.0.dylib" (not the providers)
    let wanted = |name: &str| {
        let base = name.rsplit('/').next().unwrap_or(name);
        if cfg!(windows) { base == "onnxruntime.dll" } else { base.starts_with("libonnxruntime") && !base.contains("providers") && (base.contains(".so") || base.ends_with(".dylib")) }
    };
    let mut best: Option<Vec<u8>> = None;
    let file = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    if archive.extension().is_some_and(|e| e == "zip" || e == "whl") {
        let mut z = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        for i in 0..z.len() {
            let mut e = z.by_index(i).map_err(|e| e.to_string())?;
            let name = e.name().map_err(|e| e.to_string())?.to_string();
            let base = name.rsplit('/').next().unwrap_or(&name).to_ascii_lowercase();
            // the C++ runtime the library needs, if the archive brings it (Windows; the child starts in this folder)
            if cfg!(windows) && (base.starts_with("msvcp140") || base.starts_with("vcruntime140")) && base.ends_with(".dll") {
                let mut v = vec![];
                std::io::Read::read_to_end(&mut e, &mut v).map_err(|e| e.to_string())?;
                let _ = std::fs::write(dir.join(&base), v);
                continue;
            }
            if !wanted(&name) { continue; }
            let mut v = vec![];
            std::io::Read::read_to_end(&mut e, &mut v).map_err(|e| e.to_string())?;
            if best.as_ref().is_none_or(|b| v.len() > b.len()) { best = Some(v); }
        }
    } else {
        let mut t = tar::Archive::new(flate2::read::GzDecoder::new(file));
        for e in t.entries().map_err(|e| e.to_string())? {
            let mut e = e.map_err(|e| e.to_string())?;
            // symlinks (libonnxruntime.so → .so.1.22.0) have no data: the biggest match is the library
            if !e.header().entry_type().is_file() { continue; }
            let name = e.path().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
            if !wanted(&name) { continue; }
            let mut v = vec![];
            std::io::Read::read_to_end(&mut e, &mut v).map_err(|e| e.to_string())?;
            if best.as_ref().is_none_or(|b| v.len() > b.len()) { best = Some(v); }
        }
    }
    let data = best.ok_or_else(|| l!("в архиве нет библиотеки onnxruntime", "the archive has no onnxruntime library").to_string())?;
    std::fs::write(&dest, data).map_err(|e| e.to_string())?;
    Ok(dest)
}
