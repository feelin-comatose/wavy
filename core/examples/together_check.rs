//! Listen together through a real relay, without the app (pairs with android TogetherLiveTest):
//!   cargo run -p wavy-core --example together_check -- host [relay] [seconds]   — prints the invite, plays a fake track
//!   cargo run -p wavy-core --example together_check -- join <invite>             — follows the host, chats, suggests a song
use std::time::{Duration, Instant};
use wavy_core::together::*;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let host = args.first().map(String::as_str) == Some("host");
    let inv = if host { Invite::new(args.get(1).map(String::as_str).unwrap_or("")) } else { Invite::parse(args.get(1).expect("join <invite>")).unwrap() };
    let secs: u64 = if host { args.get(2).and_then(|s| s.parse().ok()).unwrap_or(60) } else { 40 };
    let relay = wavy_core::mqtt::MqttRelay::start(inv.relay_url(), inv.topic(), std::sync::Arc::new(|| {})).unwrap();
    let mut s = Session::new(inv.clone(), host, if host { "Rust host" } else { "Rust guest" }, "desktop", Box::new(relay), wavy_core::now_ms());
    if host { println!("INVITE {}", inv.link()); }
    let t: wavy_core::Track = serde_json::from_value(serde_json::json!({"id": "yt_live", "type": "youtube", "videoId": "dQw4w9WgXcQ", "title": "Never Gonna Give You Up", "artist": "Rick Astley", "duration": 213.0})).unwrap();
    let t0 = Instant::now();
    let mut said = false;
    let mut last_follow = None;
    while t0.elapsed() < Duration::from_secs(secs) {
        let now = wavy_core::now_ms();
        for e in s.poll(now) {
            let detail = match (&e, &s.state) {
                (Event::State, Some(st)) => format!(" pos {:.1} playing {} queue {} peers {}", st.pos, st.playing, st.queue.len(), st.peers.len()),
                _ => String::new(),
            };
            println!("{:>5.1}s {}: {e:?}{detail}", t0.elapsed().as_secs_f32(), if host { "host" } else { "guest" });
            if host && matches!(e, Event::Left(_)) && said { return; }
            if !host && matches!(e, Event::Ended | Event::Kicked) { return; }
        }
        if host {
            // pause for 5 s in the middle, to see guests follow
            let el = t0.elapsed().as_secs_f64();
            let playing = !(20.0..25.0).contains(&el);
            s.host_update(now, &Snapshot { track: Some(t.clone()), playing, pos: 30.0 + el.min(20.0) + (el - 25.0).max(0.0), queue: vec![] });
            if !said && s.chat.iter().any(|l| !l.mine) { s.say("hello from Rust"); said = true; }
        } else {
            let f = s.follow(now, &Local { track: Some("yt_live".into()), playing: true, pos: 0.0, duration: 213.0, loading: false }, None);
            let pos = s.expected_pos(now).unwrap_or(0.0);
            if format!("{f:?}").split('(').next() != last_follow.as_deref() {
                println!("{:>5.1}s guest: host at {pos:.1}s playing={:?}, rtt {:?} ms, offset {:?} ms, follow {f:?}", t0.elapsed().as_secs_f32(), s.state.as_ref().map(|x| x.playing), s.rtt(), s.offset());
                last_follow = format!("{f:?}").split('(').next().map(String::from);
            }
            if !said && s.rtt().is_some() {
                s.say("hi from Rust");
                s.add(&serde_json::from_value(serde_json::json!({"id": "yt_rust", "type": "youtube", "videoId": "9bZkp7q19f0", "title": "Added from Rust"})).unwrap());
                said = true;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    s.leave();
    std::thread::sleep(Duration::from_millis(800));
}
