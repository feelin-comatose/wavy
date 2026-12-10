//! Bit-perfect output on Windows: WASAPI exclusive mode (opt-in, Settings → Sound).
//! The normal output (rodio/cpal) goes through the Windows mixer, which resamples everything to one rate
//! and may touch the samples. Here a local file is decoded and handed to the device as is: at the file's
//! own sample rate and bit depth, with nothing else playing through the device meanwhile.
//! Wavy's effects (equalizer, speed, normalization, crossfade, visualizer) are bypassed; the volume
//! slider still works, and at 100% the samples reach the device unchanged.
//!
//! The device may refuse the format (or be busy in another app's exclusive mode): `open` then fails
//! and the player falls back to the normal output. On other systems `open` always fails.
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Whether this system has an exclusive output at all.
pub const SUPPORTED: bool = cfg!(windows);

/// State shared with the output thread.
struct Ctl {
    stop: AtomicBool,
    paused: AtomicBool,
    /// played to the end (or the device was lost)
    finished: AtomicBool,
    volume: AtomicU32,
    /// position in the track, seconds (f64 bits)
    pos: AtomicU64,
    seek: Mutex<Option<f64>>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Ctl {
    fn new(volume: f32) -> Self {
        Self { stop: AtomicBool::new(false), paused: AtomicBool::new(false), finished: AtomicBool::new(false), volume: AtomicU32::new(volume.to_bits()),
            pos: AtomicU64::new(0f64.to_bits()), seek: Mutex::new(None) }
    }
    #[cfg_attr(not(windows), allow(dead_code))]
    fn volume(&self) -> f32 { f32::from_bits(self.volume.load(Ordering::Relaxed)) }
}

/// A local file playing in exclusive mode. Dropping it stops playback and frees the device.
pub struct Exclusive {
    ctl: Arc<Ctl>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub duration: f64,
    /// the format the device plays, e.g. "96 kHz · 24 bit · 2 ch"
    pub format: String,
}

impl Exclusive {
    /// Start `path` on `device` (a name from `player::output_devices`, "" — the default output).
    /// `release` is called once the device has agreed to the format, right before taking it over:
    /// the normal output must let go of the device by then (Windows refuses exclusive mode while it's in use).
    #[cfg_attr(not(windows), allow(unused_variables))]
    pub fn open(path: &Path, device: &str, volume: f32, release: &mut dyn FnMut()) -> Result<Self, String> {
        #[cfg(windows)]
        {
            use std::sync::mpsc::sync_channel;
            use std::time::Duration;
            let ctl = Arc::new(Ctl::new(volume));
            let (info_tx, info_rx) = sync_channel(1);
            let (go_tx, go_rx) = sync_channel::<()>(1);
            let (ready_tx, ready_rx) = sync_channel(1);
            let (p, d, c) = (path.to_path_buf(), device.to_string(), ctl.clone());
            let thread = std::thread::Builder::new().name("wasapi-exclusive".into())
                .spawn(move || imp::run(&p, &d, &c, info_tx, go_rx, ready_tx)).map_err(|e| e.to_string())?;
            let mut x = Self { ctl, thread: Some(thread), duration: 0.0, format: String::new() };
            let wait = Duration::from_secs(5);
            let fail = |x: &mut Self, e: String| { x.ctl.stop.store(true, Ordering::Relaxed); x.thread.take(); Err(e) };
            let (duration, format) = match info_rx.recv_timeout(wait) {
                Ok(Ok(info)) => info,
                Ok(Err(e)) => return fail(&mut x, e),
                Err(_) => return fail(&mut x, l!("устройство не отвечает", "the device doesn't answer").into()),
            };
            release();
            let _ = go_tx.send(());
            match ready_rx.recv_timeout(wait) {
                Ok(Ok(())) => {}
                Ok(Err(e)) => return fail(&mut x, e),
                Err(_) => return fail(&mut x, l!("устройство не отвечает", "the device doesn't answer").into()),
            }
            x.duration = duration;
            x.format = format;
            Ok(x)
        }
        #[cfg(not(windows))]
        Err(l!("монопольный режим есть только в Windows", "exclusive mode is only available on Windows").into())
    }

    pub fn set_paused(&self, p: bool) { self.ctl.paused.store(p, Ordering::Relaxed); }
    pub fn paused(&self) -> bool { self.ctl.paused.load(Ordering::Relaxed) }
    pub fn finished(&self) -> bool { self.ctl.finished.load(Ordering::Relaxed) }
    pub fn position(&self) -> f64 { f64::from_bits(self.ctl.pos.load(Ordering::Relaxed)) }
    pub fn set_volume(&self, v: f32) { self.ctl.volume.store(v.to_bits(), Ordering::Relaxed); }
    pub fn seek(&self, sec: f64) {
        *self.ctl.seek.lock().unwrap() = Some(sec.max(0.0));
        self.ctl.pos.store(sec.max(0.0).to_bits(), Ordering::Relaxed);
        self.ctl.finished.store(false, Ordering::Relaxed);
    }
}

impl Drop for Exclusive {
    fn drop(&mut self) {
        self.ctl.stop.store(true, Ordering::Relaxed);
        // the thread wakes at least every 200 ms; joining frees the device before the normal output reopens it
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

/// How samples are written for the device.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Fmt { container: u16, valid: u16, float: bool }

/// Formats to offer the device, best first: the file's own bit depth, then wider containers
/// (a 16-bit file in a 24-bit format is still bit-perfect), never fewer bits than the file has.
#[cfg_attr(not(windows), allow(dead_code))]
fn candidates(bits: Option<u8>) -> Vec<Fmt> {
    let (i16f, i24in32, i24, i32f, f32f) = (Fmt { container: 16, valid: 16, float: false }, Fmt { container: 32, valid: 24, float: false },
        Fmt { container: 24, valid: 24, float: false }, Fmt { container: 32, valid: 32, float: false }, Fmt { container: 32, valid: 32, float: true });
    match bits {
        Some(b) if b <= 16 => vec![i16f, i24in32, i24, i32f, f32f],
        Some(b) if b <= 24 => vec![i24in32, i24, i32f, f32f],
        Some(_) => vec![i32f, f32f, i24in32, i24],
        // lossy files (MP3, AAC, Ogg) decode to floating point: plenty of bits first, 16 bit last
        None => vec![i24in32, i24, i32f, f32f, i16f],
    }
}

/// One sample into the device's format (little-endian). At volume 1.0 an integer sample from the file comes back exactly.
#[cfg_attr(not(windows), allow(dead_code))]
fn put(dst: &mut [u8], x: f32, f: Fmt) {
    if f.float { dst[..4].copy_from_slice(&x.to_le_bytes()); return; }
    let full = (1i64 << (f.valid - 1)) as f64;
    // the valid bits sit at the top of the container (24 in 32: the low byte stays zero)
    let v = ((x as f64 * full).round().clamp(-full, full - 1.0) as i32) << (f.container - f.valid);
    let n = (f.container / 8) as usize;
    dst[..n].copy_from_slice(&v.to_le_bytes()[..n]);
}

#[cfg(windows)]
mod imp {
    use super::*;
    use rodio::Source;
    use std::sync::mpsc::{Receiver, SyncSender};
    use std::time::Duration;
    use windows::core::PCSTR;
    use windows::Win32::Devices::Properties;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, PROPERTYKEY, WAIT_OBJECT_0};
    use windows::Win32::Media::Audio::{self as wa, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0};
    use windows::Win32::Media::{KernelStreaming, Multimedia};
    use windows::Win32::System::Com::{self, StructuredStorage, STGM_READ};
    use windows::Win32::System::Threading;
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

    type Info = Result<(f64, String), String>;

    pub(super) fn run(path: &Path, device: &str, ctl: &Ctl, info: SyncSender<Info>, go: Receiver<()>, ready: SyncSender<Result<(), String>>) {
        let com = unsafe { Com::CoInitializeEx(None, Com::COINIT_MULTITHREADED) };
        let r = play(path, device, ctl, &info, &go, &ready);
        if let Err(e) = r {
            wavy_core::log(&format!("монопольный режим: {e}"));
            // whichever step is waiting gets the error; a failure mid-song ends the song
            let _ = info.try_send(Err(e.clone()));
            let _ = ready.try_send(Err(e));
            ctl.finished.store(true, Ordering::Relaxed);
        }
        if com.is_ok() { unsafe { Com::CoUninitialize() }; }
    }

    fn hr(e: windows::core::Error) -> String {
        match e.code() {
            wa::AUDCLNT_E_DEVICE_IN_USE => l!("устройство занято другой программой", "the device is in use by another program").into(),
            wa::AUDCLNT_E_UNSUPPORTED_FORMAT => l!("устройство не принимает этот формат", "the device doesn't accept this format").into(),
            wa::AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED => l!("монопольный режим запрещён в свойствах устройства Windows", "exclusive mode is turned off in the device's Windows properties").into(),
            wa::AUDCLNT_E_DEVICE_INVALIDATED => l!("устройство отключено", "the device was disconnected").into(),
            _ => e.message().to_string(),
        }
    }

    unsafe fn friendly_name(dev: &IMMDevice) -> Option<String> {
        let store: IPropertyStore = dev.OpenPropertyStore(STGM_READ).ok()?;
        let mut v = store.GetValue(&Properties::DEVPKEY_Device_FriendlyName as *const _ as *const PROPERTYKEY).ok()?;
        let pv = &v.Anonymous.Anonymous;
        let out = if pv.vt == VT_LPWSTR {
            let p = *(&pv.Anonymous as *const _ as *const *const u16);
            let mut n = 0;
            while n < 32768 && *p.add(n) != 0 { n += 1; }
            Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)))
        } else { None };
        let _ = StructuredStorage::PropVariantClear(&mut v);
        out
    }

    /// The chosen output by name (as cpal names it), or the default one.
    unsafe fn find_device(name: &str) -> windows::core::Result<IMMDevice> {
        let en: IMMDeviceEnumerator = Com::CoCreateInstance(&MMDeviceEnumerator, None, Com::CLSCTX_ALL)?;
        if !name.is_empty() {
            let all = en.EnumAudioEndpoints(wa::eRender, wa::DEVICE_STATE_ACTIVE)?;
            for i in 0..all.GetCount()? {
                let d = all.Item(i)?;
                if friendly_name(&d).as_deref() == Some(name) { return Ok(d); }
            }
        }
        en.GetDefaultAudioEndpoint(wa::eRender, wa::eConsole)
    }

    fn wave_format(f: Fmt, rate: u32, ch: u16) -> WAVEFORMATEXTENSIBLE {
        let block = ch * f.container / 8;
        let mask = match ch { 1 => 0x4, 2 => 0x3, 4 => 0x33, 6 => 0x3F, 8 => 0x63F, _ => KernelStreaming::KSAUDIO_SPEAKER_DIRECTOUT };
        WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: KernelStreaming::WAVE_FORMAT_EXTENSIBLE as u16, nChannels: ch, nSamplesPerSec: rate, nAvgBytesPerSec: rate * block as u32,
                nBlockAlign: block, wBitsPerSample: f.container, cbSize: (std::mem::size_of::<WAVEFORMATEXTENSIBLE>() - std::mem::size_of::<WAVEFORMATEX>()) as u16,
            },
            Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: f.valid },
            dwChannelMask: mask,
            SubFormat: if f.float { Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT } else { KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM },
        }
    }

    struct Event(HANDLE);
    impl Drop for Event { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

    fn play(path: &Path, device: &str, ctl: &Ctl, info: &SyncSender<Info>, go: &Receiver<()>, ready: &SyncSender<Result<(), String>>) -> Result<(), String> {
        let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let mut b = rodio::Decoder::builder().with_data(std::io::BufReader::new(f)).with_byte_len(len).with_seekable(true);
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) { b = b.with_hint(ext); }
        let mut dec = b.build().map_err(|e| lf!("не удалось декодировать: {e}", "couldn't decode: {e}"))?;
        let (ch, rate) = (dec.channels().get(), dec.sample_rate().get());
        let duration = dec.total_duration().map(|d| d.as_secs_f64()).unwrap_or(0.0);
        let bits = lofty::read_from_path(path).ok().and_then(|t| lofty::prelude::AudioFile::properties(&t).bit_depth());
        unsafe {
            let dev = find_device(device).map_err(hr)?;
            let mut client: IAudioClient = dev.Activate(Com::CLSCTX_ALL, None).map_err(hr)?;
            // the first format the device takes as is (exclusive mode: no conversion at all)
            let fmt = candidates(bits).into_iter().find(|f| {
                let wf = wave_format(*f, rate, ch);
                client.IsFormatSupported(wa::AUDCLNT_SHAREMODE_EXCLUSIVE, &wf as *const _ as *const WAVEFORMATEX, None).0 == 0
            }).ok_or_else(|| lf!("устройство не играет {} кГц · {} кан. в монопольном режиме", "the device can't play {} kHz · {} ch in exclusive mode", rate as f32 / 1000.0, ch))?;
            let label = format!("{} kHz · {} bit{} · {ch} ch", rate as f32 / 1000.0, fmt.valid, if fmt.float { " float" } else { "" });
            info.send(Ok((duration, label.clone()))).map_err(|e| e.to_string())?;
            // the player lets go of the device, then it's ours
            go.recv().map_err(|_| "cancelled".to_string())?;
            let wf = wave_format(fmt, rate, ch);
            let pwf = &wf as *const _ as *const WAVEFORMATEX;
            let mut period = 0i64;
            client.GetDevicePeriod(Some(&mut period), None).map_err(hr)?;
            let flags = wa::AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
            if let Err(e) = client.Initialize(wa::AUDCLNT_SHAREMODE_EXCLUSIVE, flags, period, period, pwf, None) {
                if e.code() != wa::AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED { return Err(hr(e)); }
                // the documented dance: the period in whole frames the device likes, on a fresh client
                let frames = client.GetBufferSize().map_err(hr)?;
                period = (10_000_000.0 * frames as f64 / rate as f64 + 0.5) as i64;
                client = dev.Activate(Com::CLSCTX_ALL, None).map_err(hr)?;
                client.Initialize(wa::AUDCLNT_SHAREMODE_EXCLUSIVE, flags, period, period, pwf, None).map_err(hr)?;
            }
            let event = Event(Threading::CreateEventA(None, false, false, PCSTR::null()).map_err(hr)?);
            client.SetEventHandle(event.0).map_err(hr)?;
            let frames = client.GetBufferSize().map_err(hr)? as usize;
            let render: IAudioRenderClient = client.GetService().map_err(hr)?;
            let _ = Threading::AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut 0);
            ready.send(Ok(())).map_err(|e| e.to_string())?;
            wavy_core::log(&format!("монопольный режим: {} — {label}, буфер {frames} кадров", path.display()));

            let (ch, size) = (ch as usize, fmt.container as usize / 8);
            let block = ch * size;
            let (mut base, mut read, mut eof, mut tail) = (0.0f64, 0u64, false, 0u32);
            // one buffer of samples (or silence after the end)
            let fill = |dec: &mut rodio::Decoder<std::io::BufReader<std::fs::File>>, read: &mut u64, eof: &mut bool| -> Result<(), String> {
                let p = render.GetBuffer(frames as u32).map_err(hr)?;
                let buf = std::slice::from_raw_parts_mut(p, frames * block);
                let vol = ctl.volume();
                for fr in buf.chunks_exact_mut(block) {
                    for s in fr.chunks_exact_mut(size) {
                        let x = if *eof { 0.0 } else { match dec.next() { Some(x) => x, None => { *eof = true; 0.0 } } };
                        put(s, if vol == 1.0 { x } else { x * vol }, fmt);
                    }
                    if !*eof { *read += 1; }
                }
                render.ReleaseBuffer(frames as u32, 0).map_err(hr)
            };
            fill(&mut dec, &mut read, &mut eof)?;
            let mut running = false;
            while !ctl.stop.load(Ordering::Relaxed) {
                if let Some(sec) = ctl.seek.lock().unwrap().take() {
                    if running { let _ = client.Stop(); running = false; }
                    let _ = client.Reset();
                    let _ = dec.try_seek(Duration::from_secs_f64(sec));
                    (base, read, eof, tail) = (sec, 0, false, 0);
                    fill(&mut dec, &mut read, &mut eof)?;
                }
                let paused = ctl.paused.load(Ordering::Relaxed) || ctl.finished.load(Ordering::Relaxed);
                if paused {
                    if running { let _ = client.Stop(); running = false; }
                    std::thread::sleep(Duration::from_millis(15));
                    continue;
                }
                if !running { client.Start().map_err(hr)?; running = true; }
                if Threading::WaitForSingleObject(event.0, 200) != WAIT_OBJECT_0 { continue; }
                fill(&mut dec, &mut read, &mut eof)?;
                // what's in the device's buffers hasn't been heard yet
                let heard = read.saturating_sub(2 * frames as u64);
                ctl.pos.store((base + heard as f64 / rate as f64).to_bits(), Ordering::Relaxed);
                if eof { tail += 1; if tail > 2 { ctl.finished.store(true, Ordering::Relaxed); } }
            }
            if running { let _ = client.Stop(); }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_come_back_exactly() {
        // a 16-bit sample → f32 (as the decoder gives it) → 16-bit and 24-bit device formats
        for s in [-32768i16, -1, 0, 1, 12345, 32767] {
            let x = s as f32 / 32768.0;
            let mut b = [0u8; 4];
            put(&mut b, x, Fmt { container: 16, valid: 16, float: false });
            assert_eq!(i16::from_le_bytes([b[0], b[1]]), s);
            put(&mut b, x, Fmt { container: 32, valid: 24, float: false });
            assert_eq!(i32::from_le_bytes(b), (s as i32) << 16);
            let mut c = [0u8; 3];
            put(&mut c, x, Fmt { container: 24, valid: 24, float: false });
            assert_eq!(i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8, (s as i32) << 8);
        }
        // a 24-bit sample stays exact in a 24-in-32 container
        for s in [-8388608i32, -5, 0, 77777, 8388607] {
            let mut b = [0u8; 4];
            put(&mut b, s as f32 / 8388608.0, Fmt { container: 32, valid: 24, float: false });
            assert_eq!(i32::from_le_bytes(b) >> 8, s);
        }
        // clipping instead of wrapping around
        let mut b = [0u8; 2];
        put(&mut b, 1.5, Fmt { container: 16, valid: 16, float: false });
        assert_eq!(i16::from_le_bytes(b), i16::MAX);
        assert_eq!(candidates(Some(16))[0], Fmt { container: 16, valid: 16, float: false });
        assert!(candidates(Some(24)).iter().all(|f| f.valid >= 24));
    }
}
