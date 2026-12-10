//! Check artist pages against YouTube Music: cargo run --release -p wavy-core --example artist_check -- [name]
fn main() {
    let name = std::env::args().nth(1).unwrap_or_else(|| "Daft Punk, Pharrell Williams".into());
    let yt = wavy_core::youtube::YouTube::new(wavy_core::data_dir().join("bin"));
    let a = yt.find_artist(&name).unwrap();
    println!("found: {a:?}");
    for all in [false, true] {
        match yt.artist(&a.id, all) {
            Ok(x) => {
                println!("{} subs {:?} image {:?} about {:?}", x.name, x.subscribers.map(wavy_core::artist::short_count), x.image.is_some(), x.about.chars().take(60).collect::<String>());
                println!("top {}: {:?}", x.top.len(), x.top.iter().take(4).map(|t| (&t.title, &t.album, t.duration)).collect::<Vec<_>>());
                println!("albums {}: {:?}", x.albums.len(), x.albums.iter().take(5).map(|c| (&c.title, &c.subtitle)).collect::<Vec<_>>());
                println!("singles {}: {:?}", x.singles.len(), x.singles.iter().take(3).map(|c| (&c.title, &c.subtitle)).collect::<Vec<_>>());
                println!("similar {}: {:?}", x.similar.len(), x.similar.iter().take(5).map(|s| &s.name).collect::<Vec<_>>());
                if !all { println!("radio: {:?}", yt.artist_radio(&x).map(|v| v.len())); }
            }
            Err(e) => println!("artist err {e}"),
        }
    }
}
