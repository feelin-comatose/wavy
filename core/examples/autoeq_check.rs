//! Check headphone correction against AutoEq: cargo run --release -p wavy-core --example autoeq_check -- [query]
fn main() {
    let q = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let q = if q.is_empty() { "HD 600".to_string() } else { q };
    let dir = std::env::temp_dir().join("wavy-autoeq-check");
    let _ = std::fs::create_dir_all(&dir);
    let t = std::time::Instant::now();
    let list = wavy_core::autoeq::index(&dir).expect("index");
    println!("index: {} headphones in {:.1} s", list.len(), t.elapsed().as_secs_f32());
    let hits = wavy_core::autoeq::search(&list, &q, 5);
    for h in &hits { println!("  {} — {}", h.name, h.source); }
    if let Some(h) = hits.first() { println!("{} ({}): {:?}", h.name, h.source, wavy_core::autoeq::profile(h)); }
}
