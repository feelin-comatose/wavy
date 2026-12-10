//! Check the speed without the pitch change: cargo run --release -p wavy-native --example stretch_check -- <in.wav> <out.wav> <speed>
//! Writes the file played at `speed` through the player's effects, keeping the pitch.
#[allow(dead_code)]
#[macro_use]
extern crate wavy_core;
#[path = "../src/viz.rs"]
#[allow(dead_code)]
mod viz;
#[path = "../src/fx.rs"]
#[allow(dead_code)]
mod fx;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let speed: f32 = a[3].parse().expect("speed");
    let f = std::fs::File::open(&a[1]).expect("in");
    let d = rodio::Decoder::try_from(f).expect("decode");
    let (ch, rate) = (rodio::Source::channels(&d).get(), rodio::Source::sample_rate(&d).get());
    let sh = fx::Shared::default();
    sh.set(fx::Settings { speed, keep_pitch: true, ..Default::default() });
    let t = std::time::Instant::now();
    let out: Vec<f32> = fx::Fx::new(d, sh, fx::Pos::default()).collect();
    let secs = out.len() as f64 / ch as f64 / rate as f64;
    println!("{secs:.2} s of audio in {:?} ({:.0}× real time)", t.elapsed(), secs / t.elapsed().as_secs_f64());
    // 16-bit PCM WAV
    let data: Vec<u8> = out.iter().flat_map(|x| ((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
    let mut w = Vec::new();
    w.extend_from_slice(b"RIFF"); w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes()); w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes()); w.extend_from_slice(&1u16.to_le_bytes()); w.extend_from_slice(&ch.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes()); w.extend_from_slice(&(rate * ch as u32 * 2).to_le_bytes()); w.extend_from_slice(&(ch * 2).to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes()); w.extend_from_slice(b"data"); w.extend_from_slice(&(data.len() as u32).to_le_bytes()); w.extend_from_slice(&data);
    std::fs::write(&a[2], w).expect("out");
}
