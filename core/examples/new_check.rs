//! New uploads of artists: cargo run --release -p wavy-core --example new_check -- [name…]
fn main() {
    let yt = wavy_core::youtube::YouTube::new(wavy_core::data_dir().join("bin"));
    let names: Vec<String> = std::env::args().skip(1).collect();
    let names = if names.is_empty() { vec!["Kenshi Yonezu".into(), "Linkin Park".into(), "Daft Punk".into()] } else { names };
    for n in names {
        let a = wavy_core::artist::ArtistRef { id: String::new(), name: n.clone(), avatar: None };
        match yt.new_uploads(&a, 120) {
            Ok(v) => { println!("{n}: {}", v.len()); for (at, t) in v.iter().take(4) { println!("  {} days ago  {}", (wavy_core::now_ms() - at) / 86_400_000, t.title); } }
            Err(e) => println!("{n}: {e}"),
        }
    }
}
