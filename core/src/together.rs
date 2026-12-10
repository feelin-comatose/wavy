//! Listen together: friends anywhere hear the host's current track at the same position.
//! There is no Wavy server: participants exchange small encrypted control messages through a public
//! pub/sub relay (MQTT over WebSocket by default, see `mqtt.rs`). Each participant streams the audio itself.
//!
//! The protocol (version 1) is documented in docs/listen-together.md; the Android side
//! (`data/Together.kt`) implements the same format, checked by testdata/parity/together.json.
//!
//! * Invite: `base64url(1 · room[9] · key[32])` — 56 characters; the link is `wavy://join/<code>`,
//!   with `?relay=<url-encoded>` when the host uses its own relay.
//! * Relay topic: `wavy/<base64url(room)>` — the relay sees the topic and ciphertext only.
//! * Envelope: `1 · sender[4] · counter[8, big-endian] · AES-256-GCM(json) · tag[16]`; the nonce is
//!   `sender · counter`, the additional data is `1 · room`. Receivers drop counters they've already seen.
use crate::Track;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const PROTOCOL: u8 = 1;
/// shiftr.io's public MQTT instance: WebSocket on port 443 (passes most firewalls), no sign-up.
pub const DEFAULT_RELAY: &str = "wss://public:public@public.cloud.shiftr.io";
pub const ROOM_LEN: usize = 9;
pub const KEY_LEN: usize = 32;
const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;
const LINK: &str = "wavy://join/";

/// Guests correct their position when it is this far (seconds) from the host's.
pub const DRIFT: f64 = 1.5;
/// …but not sooner than this (ms) after the last seek: a download catching up needs a moment.
const SEEK_PAUSE: u64 = 3000;
/// The host repeats its state this often (ms) even when nothing changed.
const HEARTBEAT: u64 = 5000;
/// Guests say "I'm here" this often (ms); the host forgets a guest silent for `GONE`.
const HELLO_EVERY: u64 = 20_000;
const GONE: u64 = 65_000;
/// Without host messages for this long (ms) guests show "the host is offline".
const HOST_QUIET: u64 = 20_000;

/// Settings → Listen together (`together` in settings).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TogetherSettings {
    /// the name others see; empty — the OS user name
    pub name: String,
    /// own relay (wss://user:password@host:port/path); empty — the public default
    pub relay: String,
    /// guests may add songs to the queue of a session I host
    pub allow_add: bool,
}
impl Default for TogetherSettings { fn default() -> Self { Self { name: String::new(), relay: String::new(), allow_add: true } } }

fn random(buf: &mut [u8]) {
    use ring::rand::SecureRandom;
    ring::rand::SystemRandom::new().fill(buf).expect("system random");
}

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

// ---------- invite ----------

#[derive(Clone, Debug, PartialEq)]
pub struct Invite {
    pub room: [u8; ROOM_LEN],
    pub key: [u8; KEY_LEN],
    /// relay URL when it isn't the default one
    pub relay: Option<String>,
}

impl Invite {
    /// A new room with a random id and key. `relay` — the host's own relay ("" or the default → None).
    pub fn new(relay: &str) -> Invite {
        let mut room = [0u8; ROOM_LEN];
        let mut key = [0u8; KEY_LEN];
        random(&mut room);
        random(&mut key);
        let relay = relay.trim();
        Invite { room, key, relay: (!relay.is_empty() && relay != DEFAULT_RELAY).then(|| relay.to_string()) }
    }

    /// The short code (56 characters) without the relay.
    pub fn code(&self) -> String {
        let mut b = Vec::with_capacity(1 + ROOM_LEN + KEY_LEN);
        b.push(PROTOCOL);
        b.extend_from_slice(&self.room);
        b.extend_from_slice(&self.key);
        B64.encode(b)
    }

    /// What to send to friends: `wavy://join/<code>` (plus `?relay=…` for an own relay).
    pub fn link(&self) -> String {
        match &self.relay {
            Some(r) => format!("{LINK}{}?relay={}", self.code(), url::form_urlencoded::byte_serialize(r.as_bytes()).collect::<String>()),
            None => format!("{LINK}{}", self.code()),
        }
    }

    /// Accepts the link, the bare code, or a message with the link somewhere inside.
    pub fn parse(s: &str) -> Result<Invite, String> {
        let s = s.trim();
        let low = s.to_ascii_lowercase();
        let rest = match low.find(LINK) { Some(i) => &s[i + LINK.len()..], None => s };
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).unwrap_or(rest.len());
        let bad = || l!("это не приглашение Wavy", "this isn't a Wavy invite").to_string();
        let b = B64.decode(&rest[..end]).map_err(|_| bad())?;
        if b.len() != 1 + ROOM_LEN + KEY_LEN { return Err(bad()); }
        if b[0] != PROTOCOL { return Err(l!("приглашение из другой версии Wavy — обнови приложение", "the invite is from another Wavy version — update the app").into()); }
        let mut room = [0u8; ROOM_LEN];
        let mut key = [0u8; KEY_LEN];
        room.copy_from_slice(&b[1..1 + ROOM_LEN]);
        key.copy_from_slice(&b[1 + ROOM_LEN..]);
        let tail = rest[end..].split_whitespace().next().unwrap_or("");
        let relay = tail.strip_prefix('?').and_then(|q| url::form_urlencoded::parse(q.as_bytes()).find(|(k, _)| k == "relay").map(|(_, v)| v.into_owned()))
            .filter(|r| !r.is_empty() && r != DEFAULT_RELAY);
        Ok(Invite { room, key, relay })
    }

    /// The relay topic: derived from the room id only (never from the key).
    pub fn topic(&self) -> String { format!("wavy/{}", B64.encode(self.room)) }

    pub fn relay_url(&self) -> &str { self.relay.as_deref().unwrap_or(DEFAULT_RELAY) }
}

// ---------- encryption ----------

fn aead_key(key: &[u8; KEY_LEN]) -> ring::aead::LessSafeKey {
    ring::aead::LessSafeKey::new(ring::aead::UnboundKey::new(&ring::aead::AES_256_GCM, key).expect("aes key"))
}

fn nonce(sender: [u8; 4], counter: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..4].copy_from_slice(&sender);
    n[4..].copy_from_slice(&counter.to_be_bytes());
    n
}

fn aad(room: &[u8; ROOM_LEN]) -> [u8; 1 + ROOM_LEN] {
    let mut a = [PROTOCOL; 1 + ROOM_LEN];
    a[1..].copy_from_slice(room);
    a
}

/// Encrypt one message: `1 · sender · counter · ciphertext · tag`.
pub fn seal(key: &[u8; KEY_LEN], room: &[u8; ROOM_LEN], sender: [u8; 4], counter: u64, plain: &[u8]) -> Vec<u8> {
    let n = nonce(sender, counter);
    let mut buf = plain.to_vec();
    aead_key(key).seal_in_place_append_tag(ring::aead::Nonce::assume_unique_for_key(n), ring::aead::Aad::from(aad(room)), &mut buf).expect("seal");
    let mut out = Vec::with_capacity(13 + buf.len());
    out.push(PROTOCOL);
    out.extend_from_slice(&n);
    out.extend_from_slice(&buf);
    out
}

/// Decrypt: (sender, counter, plaintext). Fails on a wrong key/room, tampering or another version.
pub fn open(key: &[u8; KEY_LEN], room: &[u8; ROOM_LEN], data: &[u8]) -> Result<([u8; 4], u64, Vec<u8>), String> {
    if data.len() < 13 + 16 { return Err("short".into()); }
    if data[0] != PROTOCOL { return Err(format!("protocol {}", data[0])); }
    let mut n = [0u8; 12];
    n.copy_from_slice(&data[1..13]);
    let mut buf = data[13..].to_vec();
    let plain = aead_key(key).open_in_place(ring::aead::Nonce::assume_unique_for_key(n), ring::aead::Aad::from(aad(room)), &mut buf).map_err(|_| "bad tag".to_string())?;
    let plain = plain.to_vec();
    let mut sender = [0u8; 4];
    sender.copy_from_slice(&n[..4]);
    Ok((sender, u64::from_be_bytes(n[4..].try_into().unwrap()), plain))
}

// ---------- messages ----------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PeerName { pub id: String, pub name: String }

/// The host's player as guests see it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostState {
    /// host clock (ms since 1970) when `pos` was taken
    pub ts: u64,
    pub track: Option<Track>,
    pub playing: bool,
    /// seconds
    pub pos: f64,
    /// upcoming tracks (up to 30)
    #[serde(default)]
    pub queue: Vec<Track>,
    /// guests may add songs to the queue
    #[serde(default)]
    pub allow_add: bool,
    /// everyone listening, the host first
    #[serde(default)]
    pub peers: Vec<PeerName>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum Msg {
    /// "I'm here" (on join and every 20 s); `v` — protocol version
    Hello { name: String, #[serde(default)] client: String, #[serde(default)] host: bool, #[serde(default)] v: u32 },
    State(HostState),
    /// guest → host: clock sync request; host → guest: answer (`t1` — host clock)
    Ping { id: u32, t0: u64 },
    Pong { to: String, id: u32, t0: u64, t1: u64 },
    /// guest → host: add a song to the queue
    Add { track: Track },
    /// host: this guest is removed
    Kick { to: String },
    Chat { name: String, text: String },
    /// leaving (from the host: the session is over)
    Bye,
    #[serde(other)]
    Unknown,
}

/// A track as sent to others: no file paths or server links, only what's needed to find and show it.
pub fn wire_track(t: &Track) -> Track {
    let mut w = t.clone();
    w.path = None;
    if t.kind == "local" || t.kind == "subsonic" { w.url = None; }
    w.cover = t.cover.clone().filter(|c| c.starts_with("https://") || c.starts_with("http://"));
    w.added_at = 0;
    w.anime = None;
    w.episode = None;
    w.video = false;
    w
}

/// Whether guests can play this track as is (otherwise they look it up on YouTube by artist, title and duration).
pub fn playable_as_is(t: &Track) -> bool {
    match t.kind.as_str() {
        "youtube" => t.video_id.is_some(),
        "stream" | "radio" => t.url.is_some(),
        _ => false,
    }
}

// ---------- relay ----------

pub enum RelayEvent { Up, Down(String), Msg(Vec<u8>) }

/// A pub/sub channel for one room: every published message reaches every subscriber (the sender too).
pub trait Relay: Send {
    fn send(&mut self, data: Vec<u8>);
    fn poll(&mut self) -> Option<RelayEvent>;
}

/// In-memory relay (tests, and a template for other relays).
pub struct MemRelay { hub: std::sync::Arc<std::sync::Mutex<Vec<std::sync::mpsc::Sender<Vec<u8>>>>>, rx: std::sync::mpsc::Receiver<Vec<u8>>, up: bool }
#[derive(Clone, Default)]
pub struct MemHub(std::sync::Arc<std::sync::Mutex<Vec<std::sync::mpsc::Sender<Vec<u8>>>>>);
impl MemHub {
    pub fn relay(&self) -> MemRelay {
        let (tx, rx) = std::sync::mpsc::channel();
        self.0.lock().unwrap().push(tx);
        MemRelay { hub: self.0.clone(), rx, up: false }
    }
}
impl Relay for MemRelay {
    fn send(&mut self, data: Vec<u8>) { self.hub.lock().unwrap().retain(|tx| tx.send(data.clone()).is_ok()); }
    fn poll(&mut self) -> Option<RelayEvent> {
        if !self.up { self.up = true; return Some(RelayEvent::Up); }
        self.rx.try_recv().ok().map(RelayEvent::Msg)
    }
}

// ---------- session ----------

#[derive(Clone, Debug, PartialEq)]
pub struct Guest { pub id: String, pub name: String, pub client: String, pub seen: u64 }

#[derive(Clone, Debug, PartialEq)]
pub struct Line { pub name: String, pub text: String, pub mine: bool }

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// the relay connected / dropped (the reason is in `Session::relay_error`)
    Online(bool),
    /// guest: a new host state
    State,
    Joined(String),
    Left(String),
    /// host: a guest wants a song in the queue
    Add { from: String, name: String, track: Track },
    Chat(Line),
    /// guest: the host removed you
    Kicked,
    /// guest: the host ended the session
    Ended,
}

/// What a guest's own player is doing (for `follow`).
#[derive(Clone, Debug, Default)]
pub struct Local {
    /// id of the host track the player follows now (None — nothing)
    pub track: Option<String>,
    pub playing: bool,
    pub pos: f64,
    /// length of what's playing (0 — unknown)
    pub duration: f64,
    pub loading: bool,
}

/// What a guest's player should do to stay with the host.
#[derive(Clone, Debug, PartialEq)]
pub enum Follow { Load(Track, f64), Play, Pause, Seek(f64), Stop }

/// What the host's player is doing (for `host_update`).
#[derive(Clone, Debug, Default)]
pub struct Snapshot { pub track: Option<Track>, pub playing: bool, pub pos: f64, pub queue: Vec<Track> }

pub struct Session {
    pub invite: Invite,
    pub host: bool,
    /// my peer id (8 hex characters, the first bytes of every nonce I use)
    pub me: String,
    pub name: String,
    pub client: String,
    sender: [u8; 4],
    counter: u64,
    seen: HashMap<[u8; 4], u64>,
    relay: Box<dyn Relay>,
    pub online: bool,
    pub relay_error: Option<String>,
    pub chat: Vec<Line>,
    // host
    pub allow_add: bool,
    pub guests: Vec<Guest>,
    kicked: HashSet<String>,
    sent: Option<(HostState, u64)>,
    force: bool,
    // guest
    pub host_id: Option<String>,
    pub state: Option<HostState>,
    state_at: u64,
    host_seen: u64,
    started: u64,
    samples: Vec<(u64, i64)>,
    ping_id: u32,
    last_ping: u64,
    last_hello: u64,
    pub ended: bool,
}

impl Session {
    pub fn new(invite: Invite, host: bool, name: &str, client: &str, relay: Box<dyn Relay>, now: u64) -> Session {
        let mut sender = [0u8; 4];
        random(&mut sender);
        Session {
            invite, host, me: hex(&sender), name: name.to_string(), client: client.to_string(), sender, counter: 0, seen: HashMap::new(), relay,
            online: false, relay_error: None, chat: Vec::new(), allow_add: true, guests: Vec::new(), kicked: HashSet::new(), sent: None, force: true,
            host_id: None, state: None, state_at: 0, host_seen: 0, started: now, samples: Vec::new(), ping_id: 0, last_ping: 0, last_hello: 0, ended: false,
        }
    }

    fn send(&mut self, m: &Msg) {
        self.counter += 1;
        let plain = serde_json::to_vec(m).unwrap_or_default();
        let data = seal(&self.invite.key, &self.invite.room, self.sender, self.counter, &plain);
        self.relay.send(data);
    }

    /// Decrypt and check one relay message: (sender id, message). Own echoes, replays and junk → None.
    fn accept(&mut self, data: &[u8]) -> Option<(String, Msg)> {
        let (sender, counter, plain) = open(&self.invite.key, &self.invite.room, data).ok()?;
        if sender == self.sender { return None; }
        let last = self.seen.entry(sender).or_insert(0);
        if counter <= *last { return None; }
        *last = counter;
        Some((hex(&sender), serde_json::from_slice(&plain).ok()?))
    }

    fn name_of(&self, id: &str) -> String {
        if let Some(g) = self.guests.iter().find(|g| g.id == id) { return g.name.clone(); }
        self.state.as_ref().and_then(|s| s.peers.iter().find(|p| p.id == id)).map(|p| p.name.clone()).unwrap_or_else(|| "?".into())
    }

    /// Everyone in the session, the host first: (id, name).
    pub fn peers(&self) -> Vec<PeerName> {
        if self.host {
            let mut v = vec![PeerName { id: self.me.clone(), name: self.name.clone() }];
            v.extend(self.guests.iter().map(|g| PeerName { id: g.id.clone(), name: g.name.clone() }));
            v
        } else {
            self.state.as_ref().map(|s| s.peers.clone()).unwrap_or_default()
        }
    }

    /// Read the relay, answer pings, keep presence. Call often (each frame / every few hundred ms).
    pub fn poll(&mut self, now: u64) -> Vec<Event> {
        let mut ev = Vec::new();
        while let Some(r) = self.relay.poll() {
            match r {
                RelayEvent::Up => {
                    self.online = true; self.relay_error = None; self.force = true; self.last_hello = 0;
                    ev.push(Event::Online(true));
                }
                RelayEvent::Down(e) => { if self.online { ev.push(Event::Online(false)); } self.online = false; self.relay_error = Some(e); }
                RelayEvent::Msg(data) => { if let Some((from, m)) = self.accept(&data) { self.handle(from, m, now, &mut ev); } }
            }
        }
        if !self.online || self.ended { return ev; }
        if self.host {
            let gone: Vec<Guest> = self.guests.iter().filter(|g| now.saturating_sub(g.seen) > GONE).cloned().collect();
            for g in gone { self.guests.retain(|x| x.id != g.id); self.force = true; ev.push(Event::Left(g.name)); }
        } else {
            if self.last_hello == 0 || now.saturating_sub(self.last_hello) >= HELLO_EVERY {
                self.last_hello = now;
                let m = Msg::Hello { name: self.name.clone(), client: self.client.clone(), host: false, v: PROTOCOL as u32 };
                self.send(&m);
            }
            // a few quick pings at the start, then one every 15 s
            let every = if self.ping_id < 4 { 1000 } else { 15_000 };
            if self.host_id.is_some() && now.saturating_sub(self.last_ping) >= every {
                self.last_ping = now;
                self.ping_id += 1;
                let m = Msg::Ping { id: self.ping_id, t0: now };
                self.send(&m);
            }
        }
        ev
    }

    fn handle(&mut self, from: String, m: Msg, now: u64, ev: &mut Vec<Event>) {
        if self.host {
            if self.kicked.contains(&from) { return; }
            match m {
                Msg::Hello { name, client, .. } => {
                    let name = clean_name(&name);
                    match self.guests.iter_mut().find(|g| g.id == from) {
                        Some(g) => { g.seen = now; if g.name != name { g.name = name; self.force = true; } }
                        None => {
                            self.guests.push(Guest { id: from, name: name.clone(), client, seen: now });
                            self.force = true;
                            ev.push(Event::Joined(name));
                        }
                    }
                }
                Msg::Ping { id, t0 } => {
                    if let Some(g) = self.guests.iter_mut().find(|g| g.id == from) { g.seen = now; }
                    self.send(&Msg::Pong { to: from, id, t0, t1: now });
                }
                Msg::Add { track } => {
                    if self.allow_add && self.guests.iter().any(|g| g.id == from) {
                        let name = self.name_of(&from);
                        ev.push(Event::Add { from, name, track });
                    }
                }
                Msg::Chat { text, .. } => {
                    if self.guests.iter().any(|g| g.id == from) {
                        let l = Line { name: self.name_of(&from), text: clean_chat(&text), mine: false };
                        self.push_chat(l.clone()); ev.push(Event::Chat(l));
                    }
                }
                Msg::Bye => {
                    if let Some(i) = self.guests.iter().position(|g| g.id == from) { let g = self.guests.remove(i); self.force = true; ev.push(Event::Left(g.name)); }
                }
                _ => {}
            }
            return;
        }
        // guest: the first sender of a state is the host; only it is listened to for state/pong/kick/bye
        match m {
            Msg::State(s) => {
                if self.host_id.as_ref().is_some_and(|h| *h != from) { return; }
                if self.host_id.is_none() { self.host_id = Some(from); }
                // who joined or left since the last state (the first state isn't news)
                if let Some(o) = &self.state {
                    for p in s.peers.iter().filter(|p| p.id != self.me && !o.peers.iter().any(|x| x.id == p.id)) { ev.push(Event::Joined(p.name.clone())); }
                    for p in o.peers.iter().filter(|p| p.id != self.me && !s.peers.iter().any(|x| x.id == p.id)) { ev.push(Event::Left(p.name.clone())); }
                }
                self.state = Some(s);
                self.state_at = now;
                self.host_seen = now;
                ev.push(Event::State);
            }
            Msg::Pong { to, t0, t1, .. } if to == self.me && self.host_id.as_deref() == Some(from.as_str()) => {
                self.host_seen = now;
                if now >= t0 {
                    let rtt = now - t0;
                    let off = t1 as i64 - (t0 as i64 + now as i64) / 2;
                    self.samples.push((rtt, off));
                    if self.samples.len() > 8 { self.samples.remove(0); }
                }
            }
            Msg::Kick { to } if to == self.me && self.host_id.as_deref() == Some(from.as_str()) => { self.ended = true; ev.push(Event::Kicked); }
            Msg::Bye if self.host_id.as_deref() == Some(from.as_str()) => { self.ended = true; ev.push(Event::Ended); }
            Msg::Chat { name, text } => {
                let l = Line { name: clean_name(&name), text: clean_chat(&text), mine: false };
                self.push_chat(l.clone()); ev.push(Event::Chat(l));
            }
            _ => {}
        }
    }

    fn push_chat(&mut self, l: Line) {
        self.chat.push(l);
        if self.chat.len() > 100 { self.chat.remove(0); }
    }

    // ---------- host ----------

    /// The host's player now: sends the state when something changed, or as a heartbeat.
    pub fn host_update(&mut self, now: u64, snap: &Snapshot) {
        if !self.host || !self.online { return; }
        let queue: Vec<Track> = snap.queue.iter().take(30).map(wire_track).collect();
        let st = HostState { ts: now, track: snap.track.as_ref().map(wire_track), playing: snap.playing, pos: snap.pos.max(0.0), queue, allow_add: self.allow_add, peers: self.peers() };
        let send = self.force || match &self.sent {
            None => true,
            Some((p, at)) => {
                let expected = p.pos + if p.playing { now.saturating_sub(*at) as f64 / 1000.0 } else { 0.0 };
                now.saturating_sub(*at) >= HEARTBEAT
                    || p.track.as_ref().map(|t| &t.id) != st.track.as_ref().map(|t| &t.id)
                    || p.playing != st.playing
                    // a seek; at most once a second, so a player whose clock runs off can't flood the relay
                    || ((expected - st.pos).abs() > 1.0 && now.saturating_sub(*at) >= 1000)
                    || p.allow_add != st.allow_add
                    || p.peers != st.peers
                    || p.queue.iter().map(|t| &t.id).ne(st.queue.iter().map(|t| &t.id))
            }
        };
        if !send { return; }
        self.force = false;
        self.send(&Msg::State(st.clone()));
        self.sent = Some((st, now));
    }

    pub fn set_allow_add(&mut self, on: bool) { self.allow_add = on; self.force = true; }

    /// Remove a guest: it is told to leave, and its messages are ignored from now on.
    pub fn kick(&mut self, id: &str) {
        self.send(&Msg::Kick { to: id.to_string() });
        self.kicked.insert(id.to_string());
        self.guests.retain(|g| g.id != id);
        self.force = true;
    }

    // ---------- guest ----------

    /// Host clock − my clock (ms), from the ping with the shortest round trip.
    pub fn offset(&self) -> Option<i64> { self.samples.iter().min_by_key(|s| s.0).map(|s| s.1) }

    /// Round trip to the host through the relay (ms).
    pub fn rtt(&self) -> Option<u64> { self.samples.iter().map(|s| s.0).min() }

    /// Where the host is in the track right now (seconds).
    pub fn expected_pos(&self, now: u64) -> Option<f64> { Some(host_pos(self.state.as_ref()?, self.state_at, self.offset(), now)) }

    /// The host hasn't been heard from for a while (closed the app, lost the network).
    pub fn host_quiet(&self, now: u64) -> bool { !self.host && now.saturating_sub(self.host_seen.max(self.started)) > HOST_QUIET }

    /// What the guest's player should do now. `last_seek` — when it last seeked (ms), so a slow download isn't seeked again and again.
    pub fn follow(&self, now: u64, local: &Local, last_seek: Option<u64>) -> Option<Follow> {
        decide(self.state.as_ref()?, self.state_at, self.offset(), now, local, last_seek)
    }

    /// Ask the host to add a song to the shared queue.
    pub fn add(&mut self, t: &Track) { self.send(&Msg::Add { track: wire_track(t) }); }

    pub fn say(&mut self, text: &str) {
        let text = clean_chat(text);
        if text.is_empty() { return; }
        let name = self.name.clone();
        self.send(&Msg::Chat { name: name.clone(), text: text.clone() });
        self.push_chat(Line { name, text, mine: true });
    }

    /// Leave (the host: end the session for everyone).
    pub fn leave(&mut self) { if self.online { self.send(&Msg::Bye); } self.ended = true; }
}

/// Where the host is in the track at `now` (s). With a clock offset (host − mine, ms) it counts from the host's
/// own timestamp; until the first ping answer, from when the state arrived (`state_at`, my clock).
pub fn host_pos(s: &HostState, state_at: u64, offset: Option<i64>, now: u64) -> f64 {
    if !s.playing { return s.pos; }
    let elapsed = match offset { Some(off) => (now as i64 + off - s.ts as i64) as f64, None => now.saturating_sub(state_at) as f64 };
    s.pos + elapsed.max(0.0) / 1000.0
}

/// A guest's next step to stay with the host (the same rules as `Together.decide` on the phone; testdata/parity/together.json).
pub fn decide(s: &HostState, state_at: u64, offset: Option<i64>, now: u64, local: &Local, last_seek: Option<u64>) -> Option<Follow> {
    let Some(t) = &s.track else { return local.track.is_some().then_some(Follow::Stop) };
    let expected = host_pos(s, state_at, offset, now);
    if local.track.as_deref() != Some(t.id.as_str()) { return Some(Follow::Load(t.clone(), expected)); }
    if local.loading { return None; }
    if s.playing && !local.playing { return Some(Follow::Play); }
    if !s.playing && local.playing { return Some(Follow::Pause); }
    let near_end = local.duration > 0.0 && expected > local.duration - 2.0;
    if (expected - local.pos).abs() > DRIFT && !near_end && last_seek.is_none_or(|ls| now.saturating_sub(ls) >= SEEK_PAUSE) { return Some(Follow::Seek(expected)); }
    None
}

fn clean_name(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).take(32).collect();
    let s = s.trim();
    if s.is_empty() { "?".into() } else { s.to_string() }
}

fn clean_chat(s: &str) -> String { s.chars().filter(|c| !c.is_control()).take(300).collect::<String>().trim().to_string() }

/// Default display name: the OS user name.
pub fn default_name() -> String {
    let n = std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default();
    let n = clean_name(&n);
    if n == "?" || n == "root" { l!("Слушатель", "Listener").into() } else { n }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        serde_json::from_value(serde_json::json!({"id": id, "type": "youtube", "videoId": "dQw4w9WgXcQ", "title": "Song", "artist": "Band", "duration": 200.0})).unwrap()
    }

    #[test]
    fn invite_roundtrip() {
        let i = Invite::new("");
        assert_eq!(i.code().len(), 56);
        assert_eq!(Invite::parse(&i.code()).unwrap(), i);
        assert_eq!(Invite::parse(&i.link()).unwrap(), i);
        assert_eq!(Invite::parse(&format!("Join me! {} 🎧", i.link())).unwrap(), i);
        let own = Invite::new("wss://me:pw@example.org:8443/mqtt");
        assert!(own.link().contains("?relay=wss%3A%2F%2Fme%3Apw%40example.org%3A8443%2Fmqtt"), "{}", own.link());
        assert_eq!(Invite::parse(&own.link()).unwrap(), own);
        assert_eq!(Invite::new(DEFAULT_RELAY).relay, None);
        assert!(Invite::parse("hello").is_err());
        assert!(Invite::parse(&i.code()[..50]).is_err());
        assert!(i.topic().starts_with("wavy/") && !i.topic().contains(&B64.encode(i.key)[..8]));
    }

    #[test]
    fn seal_open() {
        let i = Invite::new("");
        let c = seal(&i.key, &i.room, [1, 2, 3, 4], 7, b"{\"t\":\"bye\"}");
        assert_eq!(open(&i.key, &i.room, &c).unwrap(), ([1, 2, 3, 4], 7, b"{\"t\":\"bye\"}".to_vec()));
        let mut bad = c.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(open(&i.key, &i.room, &bad).is_err());
        let other = Invite::new("");
        assert!(open(&other.key, &i.room, &c).is_err());
        assert!(open(&i.key, &other.room, &c).is_err(), "another room's additional data");
    }

    #[test]
    fn unknown_messages_are_ignored() {
        let m: Msg = serde_json::from_str(r#"{"t":"dance","speed":3}"#).unwrap();
        assert_eq!(m, Msg::Unknown);
        let m: Msg = serde_json::from_str(r#"{"t":"hello","name":"A","extra":1}"#).unwrap();
        assert_eq!(m, Msg::Hello { name: "A".into(), client: String::new(), host: false, v: 0 });
    }

    #[test]
    fn wire_track_hides_paths() {
        let mut t = track("a");
        t.kind = "local".into();
        t.path = Some("C:/Users/me/song.mp3".into());
        t.cover = Some("C:/covers/x.jpg".into());
        t.url = Some("file:///x".into());
        let w = wire_track(&t);
        assert_eq!((&w.path, &w.cover, &w.url), (&None, &None, &None));
        assert!(!playable_as_is(&w));
        assert!(playable_as_is(&track("b")));
    }

    #[test]
    fn session_end_to_end() {
        let hub = MemHub::default();
        let inv = Invite::new("");
        let mut host = Session::new(inv.clone(), true, "Host", "desktop", Box::new(hub.relay()), 1000);
        let mut g = Session::new(inv.clone(), false, "Anna", "android", Box::new(hub.relay()), 1000);
        // a stranger with another key on the same topic is ignored
        let mut stranger = Session::new(Invite::new(""), false, "Eve", "desktop", Box::new(hub.relay()), 1000);
        let snap = Snapshot { track: Some(track("a")), playing: true, pos: 10.0, queue: vec![track("b")] };
        assert_eq!(host.poll(1000), vec![Event::Online(true)]);
        host.host_update(1000, &snap);
        let ev = g.poll(1000); // online, hello sent, state received
        assert!(ev.contains(&Event::State), "{ev:?}");
        stranger.poll(1000);
        let ev = host.poll(1100);
        assert_eq!(ev, vec![Event::Joined("Anna".into())]);
        assert_eq!(host.guests.len(), 1);
        // a new guest → the state goes out at once, with the guest in it
        host.host_update(1100, &Snapshot { pos: 10.1, ..snap.clone() });
        g.poll(1150);
        assert_eq!(g.peers().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Host", "Anna"]);
        assert_eq!(g.state.as_ref().unwrap().queue.len(), 1);
        // ping → pong → clock offset
        g.poll(2200); // ping
        host.poll(2250); // pong (host clock = 2250, the same clock here)
        g.poll(2300);
        assert_eq!(g.rtt(), Some(100));
        assert_eq!(g.offset(), Some(0));
        // follow: nothing loaded → load at the host position
        let local = Local::default();
        match g.follow(2300, &local, None) { Some(Follow::Load(t, pos)) => { assert_eq!(t.id, "a"); assert!((pos - 11.3).abs() < 0.01, "{pos}"); } f => panic!("{f:?}") }
        let mut local = Local { track: Some("a".into()), playing: true, pos: 11.3, duration: 200.0, loading: false };
        assert_eq!(g.follow(2300, &local, None), None);
        local.pos = 5.0;
        assert!(matches!(g.follow(2300, &local, None), Some(Follow::Seek(p)) if (p - 11.3).abs() < 1e-6));
        assert_eq!(g.follow(2300, &local, Some(1000)), None, "seeked a moment ago");
        // the host pauses → guests pause
        host.host_update(3000, &Snapshot { playing: false, pos: 12.0, ..snap.clone() });
        g.poll(3000);
        local.pos = 12.0;
        assert_eq!(g.follow(3000, &local, None), Some(Follow::Pause));
        // nothing changed → no message until the heartbeat
        host.host_update(3100, &Snapshot { playing: false, pos: 12.0, ..snap.clone() });
        assert!(g.poll(3100).is_empty());
        // add to queue and chat
        g.add(&track("c"));
        g.say("hi 👋");
        let ev = host.poll(3200);
        assert!(matches!(&ev[0], Event::Add { name, track, .. } if name == "Anna" && track.id == "c"), "{ev:?}");
        assert!(matches!(&ev[1], Event::Chat(l) if l.text == "hi 👋" && l.name == "Anna"));
        host.set_allow_add(false);
        host.host_update(3300, &Snapshot { playing: false, pos: 12.0, ..snap.clone() });
        g.poll(3300);
        assert!(!g.state.as_ref().unwrap().allow_add);
        g.add(&track("d"));
        assert!(host.poll(3400).is_empty(), "adding is off");
        // kick
        let gid = g.me.clone();
        host.kick(&gid);
        assert_eq!(g.poll(3500), vec![Event::Kicked]);
        assert!(stranger.poll(3500).is_empty());
        assert!(stranger.state.is_none());
    }

    #[test]
    fn replays_are_dropped() {
        struct Tap(MemRelay, std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>);
        impl Relay for Tap {
            fn send(&mut self, d: Vec<u8>) { self.1.lock().unwrap().push(d.clone()); self.0.send(d) }
            fn poll(&mut self) -> Option<RelayEvent> { self.0.poll() }
        }
        let hub = MemHub::default();
        let inv = Invite::new("");
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut host = Session::new(inv.clone(), true, "Host", "desktop", Box::new(hub.relay()), 0);
        let mut g = Session::new(inv.clone(), false, "Anna", "desktop", Box::new(Tap(hub.relay(), log.clone())), 0);
        host.poll(0);
        g.poll(0);
        assert_eq!(host.poll(10), vec![Event::Joined("Anna".into())]);
        g.say("once");
        assert_eq!(host.poll(20).len(), 1);
        // the relay sends the same ciphertext again
        let again = log.lock().unwrap().last().unwrap().clone();
        hub.relay().send(again);
        assert!(host.poll(30).is_empty());
    }

    #[test]
    fn host_leaves_and_goes_quiet() {
        let hub = MemHub::default();
        let inv = Invite::new("");
        let mut host = Session::new(inv.clone(), true, "Host", "desktop", Box::new(hub.relay()), 0);
        let mut g = Session::new(inv.clone(), false, "Anna", "desktop", Box::new(hub.relay()), 0);
        host.poll(0);
        host.host_update(0, &Snapshot::default());
        g.poll(0);
        assert!(!g.host_quiet(10_000));
        assert!(g.host_quiet(30_000));
        assert_eq!(g.follow(0, &Local { track: Some("x".into()), ..Default::default() }, None), Some(Follow::Stop));
        host.leave();
        assert_eq!(g.poll(100), vec![Event::Ended]);
        assert!(g.ended);
    }
}
