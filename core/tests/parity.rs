//! Cases shared with the Android version (testdata/parity/*.json). The same set is read by
//! android/app/src/test/.../ParityLogicTest.kt — if one side changed an algorithm and the other didn't,
//! the test fails on the side that drifted from the cases.
use serde_json::Value;
use wavy_core::{anime, lyrics, spotify, Track};

fn cases(name: &str) -> Vec<Value> {
    let path = format!("{}/../testdata/parity/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let v: Value = serde_json::from_str(&text).unwrap();
    v["cases"].as_array().unwrap().clone()
}

fn s(v: &Value) -> &str { v.as_str().unwrap() }

#[test]
fn anime_names() {
    let mut bad = Vec::new();
    for c in cases("anime") {
        let p = anime::parse_name(s(&c["name"]));
        let got = (p.title.clone(), p.episode.map(|e| e as f64), p.season.map(|x| x as u64), anime::key_of(&p), anime::search_query(&p));
        let want = (s(&c["title"]).to_string(), c["episode"].as_f64(), c["season"].as_u64(), s(&c["key"]).to_string(), s(&c["query"]).to_string());
        if got != want { bad.push(format!("{}\n  ждали {want:?}\n  вышло {got:?}", s(&c["name"]))); }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn spotify_clean_title() {
    for c in cases("spotify_clean") {
        assert_eq!(spotify::clean_title(s(&c["in"])), s(&c["out"]), "{}", s(&c["in"]));
    }
}

#[test]
fn spotify_match() {
    for c in cases("spotify_match") {
        let sp = &c["spotify"];
        let t = spotify::SpTrack {
            title: s(&sp["title"]).into(),
            artists: s(&sp["artists"]).into(),
            album: s(&sp["album"]).into(),
            duration: sp["duration"].as_f64().unwrap(),
        };
        let cands: Vec<Track> = serde_json::from_value(c["candidates"].clone()).unwrap();
        let best = spotify::rank(&t, cands).into_iter().next().and_then(|t| t.video_id);
        assert_eq!(best.as_deref(), c["expect"].as_str(), "{}", s(&c["what"]));
    }
}

#[test]
fn lyrics_clean() {
    for c in cases("lyrics_clean") {
        let t: Track = serde_json::from_value(serde_json::json!({"id": "x", "type": c["type"], "title": c["title"], "artist": c["artist"]})).unwrap();
        let want = (s(&c["clean"][0]).to_string(), s(&c["clean"][1]).to_string());
        assert_eq!(lyrics::clean(&t), want, "{}", s(&c["title"]));
    }
}

#[test]
fn lyrics_lrc() {
    for c in cases("lyrics_lrc") {
        let want: Vec<(f64, String)> = c["lines"].as_array().unwrap().iter().map(|l| (l[0].as_f64().unwrap(), s(&l[1]).to_string())).collect();
        assert_eq!(lyrics::parse_lrc(s(&c["lrc"])), want, "{}", s(&c["lrc"]));
    }
}

#[test]
fn albums() {
    let dir = std::env::temp_dir().join(format!("wavy-parity-albums-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for c in cases("albums") {
        let mut store = wavy_core::store::Store::open(&dir);
        let tracks: Vec<Track> = serde_json::from_value(c["tracks"].clone()).unwrap();
        store.lib.tracks = tracks.into_iter().map(|t| (t.id.clone(), t)).collect();
        let got: Vec<(String, String, String, Vec<String>)> = store.albums().into_iter().map(|a| (a.key, a.name, a.artist, a.ids)).collect();
        let want: Vec<(String, String, String, Vec<String>)> = c["albums"].as_array().unwrap().iter()
            .map(|a| (s(&a["key"]).into(), s(&a["name"]).into(), s(&a["artist"]).into(), a["ids"].as_array().unwrap().iter().map(|i| s(i).to_string()).collect())).collect();
        assert_eq!(got, want, "{}", s(&c["what"]));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn unhex(s: &str) -> Vec<u8> { (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect() }

/// Listen together: encryption (vectors made with a third AES-GCM implementation), invites, the guest's follow rules.
#[test]
fn together() {
    use wavy_core::together::{self as lt, Follow, HostState, Invite, Local};
    for c in cases("together") {
        let key: [u8; 32] = c["key"].as_str().map(unhex).unwrap_or_default().try_into().unwrap_or([0; 32]);
        let room: [u8; 9] = c["room"].as_str().map(unhex).unwrap_or_default().try_into().unwrap_or([0; 9]);
        match s(&c["kind"]) {
            "seal" => {
                let sender: [u8; 4] = unhex(s(&c["sender"])).try_into().unwrap();
                let counter = c["counter"].as_u64().unwrap();
                let sealed = lt::seal(&key, &room, sender, counter, s(&c["plain"]).as_bytes());
                assert_eq!(sealed, unhex(s(&c["sealed"])), "{}", s(&c["plain"]));
                assert_eq!(lt::open(&key, &room, &sealed).unwrap(), (sender, counter, s(&c["plain"]).as_bytes().to_vec()));
            }
            "open_fails" => assert!(lt::open(&key, &room, &unhex(s(&c["sealed"]))).is_err(), "{}", s(&c["what"])),
            "invite" => {
                let inv = Invite { room, key, relay: c["relay"].as_str().map(String::from) };
                assert_eq!(inv.code(), s(&c["code"]));
                assert_eq!(inv.link(), s(&c["link"]));
                assert_eq!(inv.topic(), s(&c["topic"]));
                assert_eq!(Invite::parse(&inv.link()).unwrap(), inv);
            }
            "parse" => match (Invite::parse(s(&c["text"])), c["ok"].as_bool().unwrap()) {
                (Ok(inv), true) => assert_eq!((inv.room, inv.key, inv.relay.as_deref()), (room, key, c["relay"].as_str()), "{}", s(&c["text"])),
                (Err(_), false) => {}
                (r, _) => panic!("{}: {:?}", s(&c["text"]), r.map(|i| i.code())),
            },
            "follow" => {
                let st: HostState = serde_json::from_value(c["state"].clone()).unwrap();
                let l = &c["local"];
                let local = Local { track: l["track"].as_str().map(String::from), playing: l["playing"].as_bool().unwrap(), pos: l["pos"].as_f64().unwrap(), duration: l["duration"].as_f64().unwrap(), loading: l["loading"].as_bool().unwrap() };
                let got = match lt::decide(&st, c["stateAt"].as_u64().unwrap(), c["offset"].as_i64(), c["now"].as_u64().unwrap(), &local, c["lastSeek"].as_u64()) {
                    None => "none".to_string(),
                    Some(Follow::Load(t, p)) => format!("load:{}@{}", t.id, p),
                    Some(Follow::Play) => "play".into(),
                    Some(Follow::Pause) => "pause".into(),
                    Some(Follow::Seek(p)) => format!("seek:{p}"),
                    Some(Follow::Stop) => "stop".into(),
                };
                assert_eq!(got, s(&c["expect"]), "{}", s(&c["what"]));
            }
            k => panic!("unknown case kind {k}"),
        }
    }
}

#[test]
fn autoeq_parametric() {
    use wavy_core::autoeq::{parse_parametric, Kind};
    for c in cases("autoeq") {
        let got = parse_parametric(s(&c["text"]));
        let Some(want) = c["filters"].as_array() else { assert!(got.is_none(), "{}", s(&c["text"])); continue };
        let (preamp, filters) = got.unwrap_or_else(|| panic!("ничего: {}", s(&c["text"])));
        assert!((preamp as f64 - c["preamp"].as_f64().unwrap()).abs() < 1e-4, "{}", s(&c["text"]));
        assert_eq!(filters.len(), want.len(), "{}", s(&c["text"]));
        for (f, w) in filters.iter().zip(want) {
            let kind = match f.kind { Kind::Pk => "pk", Kind::Ls => "ls", Kind::Hs => "hs" };
            assert_eq!((f.on, kind), (w[0].as_bool().unwrap(), s(&w[1])), "{}", s(&c["text"]));
            for (a, b) in [(f.freq, &w[2]), (f.gain, &w[3]), (f.q, &w[4])] { assert!((a as f64 - b.as_f64().unwrap()).abs() < 1e-4, "{a} vs {b}: {}", s(&c["text"])); }
        }
    }
}

#[test]
fn subsonic_api() {
    use wavy_core::subsonic::{self, Server};
    for c in cases("subsonic") {
        let sv = &c["server"];
        let srv = Server { url: s(&sv["url"]).into(), user: s(&sv["user"]).into(), salt: s(&sv["salt"]).into(), token: subsonic::token(s(&sv["password"]), s(&sv["salt"])) };
        assert_eq!(srv.token, s(&c["token"]));
        assert_eq!(subsonic::method_url(&srv, s(&c["method"]), s(&c["params"])), s(&c["methodUrl"]));
        assert_eq!(subsonic::stream_url(&srv, s(&c["stream"])), s(&c["streamUrl"]));
        let t = subsonic::song_track(&srv, &c["song"]);
        let w = &c["track"];
        assert_eq!((t.id.as_str(), t.kind.as_str(), t.url.as_deref(), t.title.as_str(), t.artist.as_str(), t.album.as_str()),
            (s(&w["id"]), "subsonic", Some(s(&w["url"])), s(&w["title"]), s(&w["artist"]), s(&w["album"])));
        assert_eq!(t.duration, w["duration"].as_f64().unwrap());
        assert_eq!(t.cover.as_deref(), w["cover"].as_str());
    }
    let path = format!("{}/../testdata/parity/subsonic.json", env!("CARGO_MANIFEST_DIR"));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for r in v["refs"].as_array().unwrap() {
        let want = r[1].as_str().map(|id| (id, r[2].as_str().unwrap()));
        assert_eq!(subsonic::parse_ref(s(&r[0])), want);
    }
}
