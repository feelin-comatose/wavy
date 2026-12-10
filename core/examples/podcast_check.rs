//! Check podcasts and MusicBrainz against the real services:
//! cargo run --release -p wavy-core --example podcast_check -- [podcast search words]
fn main() {
    let q = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let q = if q.is_empty() { "the daily".to_string() } else { q };
    match wavy_core::podcast::search(&q) {
        Ok(v) => {
            println!("iTunes «{q}»: {}", v.len());
            for f in v.iter().take(3) { println!("  {} — {} ({} ep.) {}", f.title, f.author, f.count, f.feed); }
            if let Some(f) = v.first() {
                match wavy_core::podcast::fetch(&f.feed) {
                    Ok(feed) => {
                        println!("feed «{}» by {}: {} episodes, cover {:?}", feed.title, feed.author, feed.episodes.len(), feed.cover);
                        for e in feed.episodes.iter().take(3) { println!("  {} | {} | {} | {}", e.published, wavy_core::fmt_time(e.duration), e.title, e.url); }
                    }
                    Err(e) => println!("feed: ошибка {e}"),
                }
            }
        }
        Err(e) => println!("iTunes: ошибка {e}"),
    }
    let mq = wavy_core::musicbrainz::query("01 - Linkin Park - Numb", "Unknown artist", "", 187.0);
    println!("MusicBrainz query: {mq:?}");
    match wavy_core::musicbrainz::lookup(&mq) {
        Ok(Some(t)) => {
            println!("  {t:?}");
            match wavy_core::musicbrainz::cover(t.release.as_deref(), t.group.as_deref()) {
                Ok(c) => println!("  cover: {:?} bytes", c.map(|c| c.len())),
                Err(e) => println!("  cover: ошибка {e}"),
            }
        }
        Ok(None) => println!("  nothing found"),
        Err(e) => println!("  ошибка {e}"),
    }
    println!("release for covers: {:?}", wavy_core::musicbrainz::find_release("Linkin Park", "Meteora"));
}
