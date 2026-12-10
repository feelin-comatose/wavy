//! Manual check of tempo and key detection: `cargo run --release -p wavy-core --example analysis_check -- <audio files…>`
//! (decodes with the system ffmpeg; prints BPM and the Camelot key of each file, then an Auto-DJ order of them).
use std::process::Command;
use wavy_core::analysis;

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    let mut info = std::collections::HashMap::new();
    for f in &files {
        let out = Command::new("ffmpeg").args(["-nostdin", "-loglevel", "error", "-t", "150", "-i", f, "-ac", "1", "-ar", "22050", "-f", "f32le", "-"]).output().expect("ffmpeg");
        let mono: Vec<f32> = out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let t = std::time::Instant::now();
        let a = analysis::analyse(&mono, 22050);
        println!("{f}: {} BPM, key {} ({:?})", a.bpm, a.key, t.elapsed());
        info.insert(f.clone(), a);
    }
    println!("Auto-DJ order:");
    for f in analysis::dj_order(&files, |id| info.get(id).cloned()) { println!("  {f}"); }
}
