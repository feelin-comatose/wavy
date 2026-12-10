//! A tiny MQTT 3.1.1 client over WebSocket (ws:// or wss://) — the relay for "Listen together".
//! Only what a room needs: connect, subscribe to one topic, publish and receive QoS 0 messages, keep-alive.
//! Reconnects by itself. Goes through `HTTPS_PROXY` when it's set. TLS uses the system's certificates (like `http()`).
//!
//! Any MQTT broker with a WebSocket listener works: mosquitto, EMQX, HiveMQ, shiftr.io…
//! The URL may carry a user name and password: `wss://user:password@host:port/path`.
use crate::together::{Relay, RelayEvent};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

// ---------- packets ----------

fn put_str(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    out.extend_from_slice(s);
}

fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    let mut n = body.len();
    loop {
        let mut b = (n % 128) as u8;
        n /= 128;
        if n > 0 { b |= 0x80; }
        out.push(b);
        if n == 0 { break; }
    }
    out.extend_from_slice(body);
    out
}

pub fn connect_packet(client_id: &str, user: Option<&str>, pass: Option<&str>, keepalive: u16) -> Vec<u8> {
    let mut b = Vec::new();
    put_str(&mut b, b"MQTT");
    b.push(4); // 3.1.1
    let mut flags = 0x02; // clean session
    if user.is_some() { flags |= 0x80; }
    if pass.is_some() { flags |= 0x40; }
    b.push(flags);
    b.extend_from_slice(&keepalive.to_be_bytes());
    put_str(&mut b, client_id.as_bytes());
    if let Some(u) = user { put_str(&mut b, u.as_bytes()); }
    if let Some(p) = pass { put_str(&mut b, p.as_bytes()); }
    packet(0x10, &b)
}

pub fn subscribe_packet(id: u16, topic: &str) -> Vec<u8> {
    let mut b = id.to_be_bytes().to_vec();
    put_str(&mut b, topic.as_bytes());
    b.push(0); // QoS 0
    packet(0x82, &b)
}

pub fn publish_packet(topic: &str, payload: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(topic.len() + 2 + payload.len());
    put_str(&mut b, topic.as_bytes());
    b.extend_from_slice(payload);
    packet(0x30, &b)
}

pub const PINGREQ: [u8; 2] = [0xC0, 0];
pub const DISCONNECT: [u8; 2] = [0xE0, 0];

/// A packet from the broker.
#[derive(Debug, PartialEq)]
pub enum In { ConnAck(u8), SubAck, Publish(String, Vec<u8>), PingResp, Other(u8) }

/// Take whole packets from the front of `buf` (WebSocket frames may split or join them).
pub fn parse(buf: &mut Vec<u8>) -> Result<Vec<In>, String> {
    let mut out = Vec::new();
    loop {
        if buf.len() < 2 { break; }
        let (mut len, mut mul, mut i) = (0usize, 1usize, 1usize);
        loop {
            let Some(&b) = buf.get(i) else { return Ok(out) };
            len += (b & 0x7f) as usize * mul;
            mul *= 128;
            i += 1;
            if b & 0x80 == 0 { break; }
            if i > 4 { return Err("bad MQTT length".into()); }
        }
        if buf.len() < i + len { break; }
        let kind = buf[0];
        let body: Vec<u8> = buf[i..i + len].to_vec();
        buf.drain(..i + len);
        out.push(match kind >> 4 {
            2 => In::ConnAck(*body.get(1).unwrap_or(&0xff)),
            9 => In::SubAck,
            13 => In::PingResp,
            3 => {
                if body.len() < 2 { return Err("bad PUBLISH".into()); }
                let tl = u16::from_be_bytes([body[0], body[1]]) as usize;
                let qos = (kind >> 1) & 3;
                let start = 2 + tl + if qos > 0 { 2 } else { 0 };
                if body.len() < start { return Err("bad PUBLISH".into()); }
                In::Publish(String::from_utf8_lossy(&body[2..2 + tl]).into_owned(), body[start..].to_vec())
            }
            k => In::Other(k),
        });
    }
    Ok(out)
}

// ---------- connection ----------

enum Stream { Plain(TcpStream), Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>) }
impl Stream {
    fn tcp(&self) -> &TcpStream { match self { Stream::Plain(s) => s, Stream::Tls(s) => &s.sock } }
}
impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { match self { Stream::Plain(s) => s.read(b), Stream::Tls(s) => s.read(b) } }
}
impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { match self { Stream::Plain(s) => s.write(b), Stream::Tls(s) => s.write(b) } }
    fn flush(&mut self) -> std::io::Result<()> { match self { Stream::Plain(s) => s.flush(), Stream::Tls(s) => s.flush() } }
}

type Ws = tungstenite::WebSocket<Stream>;

fn tls_config() -> Result<Arc<rustls::ClientConfig>, String> {
    static CFG: std::sync::OnceLock<Result<Arc<rustls::ClientConfig>, String>> = std::sync::OnceLock::new();
    CFG.get_or_init(|| {
        use rustls_platform_verifier::BuilderVerifierExt;
        let c = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions().map_err(|e| e.to_string())?
            .with_platform_verifier().map_err(|e| e.to_string())?
            .with_no_client_auth();
        Ok(Arc::new(c))
    }).clone()
}

/// The proxy for this host from HTTPS_PROXY, unless NO_PROXY lists it.
fn proxy_for(host: &str) -> Option<String> {
    let p = std::env::var("HTTPS_PROXY").or_else(|_| std::env::var("https_proxy")).ok().filter(|p| !p.is_empty())?;
    let no = std::env::var("NO_PROXY").or_else(|_| std::env::var("no_proxy")).unwrap_or_default();
    if host == "localhost" || host.starts_with("127.") || no.split(',').map(str::trim).any(|n| !n.is_empty() && (host == n.trim_start_matches('.') || host.ends_with(&format!(".{}", n.trim_start_matches('.'))))) { return None; }
    let u = url::Url::parse(&p).ok()?;
    Some(format!("{}:{}", u.host_str()?, u.port_or_known_default().unwrap_or(8080)))
}

fn tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    let timeout = Duration::from_secs(15);
    let Some(proxy) = proxy_for(host) else {
        use std::net::ToSocketAddrs;
        let addrs = (host, port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?;
        let mut last = format!("{host}: no address");
        for a in addrs { match TcpStream::connect_timeout(&a, timeout) { Ok(s) => return Ok(s), Err(e) => last = format!("{host}:{port}: {e}") } }
        return Err(last);
    };
    let mut s = TcpStream::connect(&proxy).map_err(|e| format!("proxy {proxy}: {e}"))?;
    s.set_read_timeout(Some(timeout)).ok();
    write!(s, "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n").map_err(|e| e.to_string())?;
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if s.read(&mut b).map_err(|e| format!("proxy: {e}"))? == 0 || head.len() > 8192 { return Err("proxy closed the connection".into()); }
        head.push(b[0]);
    }
    let line = String::from_utf8_lossy(&head);
    if !line.split_whitespace().nth(1).is_some_and(|c| c == "200") { return Err(format!("proxy: {}", line.lines().next().unwrap_or(""))); }
    Ok(s)
}

struct Target { tls: bool, host: String, port: u16, uri: String, user: Option<String>, pass: Option<String> }

fn target(relay: &str) -> Result<Target, String> {
    let u = url::Url::parse(relay.trim()).map_err(|e| format!("{relay}: {e}"))?;
    let tls = match u.scheme() { "wss" => true, "ws" => false, s => return Err(lf!("адрес релея должен начинаться с wss:// или ws://, а не {s}://", "the relay address must start with wss:// or ws://, not {s}://")) };
    let host = u.host_str().ok_or("no host")?.to_string();
    let port = u.port().unwrap_or(if tls { 443 } else { 80 });
    let dec = |s: &str| url::form_urlencoded::parse(format!("x={s}").as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default();
    let user = (!u.username().is_empty()).then(|| dec(u.username()));
    let pass = u.password().map(dec);
    let path = if u.path().is_empty() { "/" } else { u.path() };
    let uri = format!("{}://{}:{port}{path}{}", u.scheme(), host, u.query().map(|q| format!("?{q}")).unwrap_or_default());
    Ok(Target { tls, host, port, uri, user, pass })
}

fn open_ws(t: &Target) -> Result<Ws, String> {
    let sock = tcp(&t.host, t.port)?;
    sock.set_read_timeout(Some(Duration::from_secs(15))).ok();
    sock.set_write_timeout(Some(Duration::from_secs(15))).ok();
    sock.set_nodelay(true).ok();
    let stream = if t.tls {
        let name = rustls::pki_types::ServerName::try_from(t.host.clone()).map_err(|e| e.to_string())?;
        let conn = rustls::ClientConnection::new(tls_config()?, name).map_err(|e| e.to_string())?;
        Stream::Tls(Box::new(rustls::StreamOwned::new(conn, sock)))
    } else { Stream::Plain(sock) };
    use tungstenite::client::IntoClientRequest;
    let mut req = t.uri.as_str().into_client_request().map_err(|e| e.to_string())?;
    req.headers_mut().insert("Sec-WebSocket-Protocol", "mqtt".parse().unwrap());
    let (ws, _) = tungstenite::client(req, stream).map_err(|e| match e {
        tungstenite::HandshakeError::Failure(e) => e.to_string(),
        tungstenite::HandshakeError::Interrupted(_) => "handshake interrupted".into(),
    })?;
    Ok(ws)
}

fn would_block(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
}

/// Read what has arrived (waits up to the socket's read timeout). Ok(None) — nothing yet.
fn read_some(ws: &mut Ws) -> Result<Option<Vec<u8>>, String> {
    match ws.read() {
        Ok(tungstenite::Message::Binary(b)) => Ok(Some(b.to_vec())),
        Ok(tungstenite::Message::Close(_)) => Err("closed by the relay".into()),
        Ok(_) => Ok(Some(Vec::new())),
        Err(e) if would_block(&e) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn send_ws(ws: &mut Ws, data: Vec<u8>) -> Result<(), String> { ws.send(tungstenite::Message::binary(data)).map_err(|e| e.to_string()) }

fn session(t: &Target, topic: &str, out: &Receiver<Vec<u8>>, events: &Sender<RelayEvent>, wake: &(dyn Fn() + Send + Sync), stop: &AtomicBool) -> Result<(), String> {
    let mut ws = open_ws(t)?;
    let mut id = [0u8; 6];
    {
        use ring::rand::SecureRandom;
        ring::rand::SystemRandom::new().fill(&mut id).map_err(|_| "random")?;
    }
    let client_id = format!("wavy-{}", id.iter().map(|b| format!("{b:02x}")).collect::<String>());
    send_ws(&mut ws, connect_packet(&client_id, t.user.as_deref(), t.pass.as_deref(), 60))?;
    let mut buf = Vec::new();
    let started = Instant::now();
    // CONNACK, then subscribe and wait for SUBACK
    let mut subscribed = false;
    while !subscribed {
        if started.elapsed() > Duration::from_secs(20) { return Err("the relay didn't answer".into()); }
        if let Some(b) = read_some(&mut ws)? { buf.extend(b); }
        for p in parse(&mut buf)? {
            match p {
                In::ConnAck(0) => send_ws(&mut ws, subscribe_packet(1, topic))?,
                In::ConnAck(rc) => return Err(match rc { 4 | 5 => lf!("релей не пустил (логин/пароль, код {rc})", "the relay refused (user/password, code {rc})"), _ => lf!("релей отказал (код {rc})", "the relay refused (code {rc})") }),
                In::SubAck => subscribed = true,
                _ => {}
            }
        }
    }
    ws.get_mut().tcp().set_read_timeout(Some(Duration::from_millis(100))).ok();
    let _ = events.send(RelayEvent::Up);
    wake();
    let (mut last_rx, mut last_ping) = (Instant::now(), Instant::now());
    loop {
        if stop.load(Ordering::Relaxed) {
            while let Ok(d) = out.try_recv() { let _ = send_ws(&mut ws, publish_packet(topic, &d)); }
            let _ = send_ws(&mut ws, DISCONNECT.to_vec());
            let _ = ws.close(None);
            return Ok(());
        }
        while let Ok(d) = out.try_recv() { send_ws(&mut ws, publish_packet(topic, &d))?; }
        if last_ping.elapsed() > Duration::from_secs(20) { send_ws(&mut ws, PINGREQ.to_vec())?; last_ping = Instant::now(); }
        if last_rx.elapsed() > Duration::from_secs(50) { return Err(l!("релей перестал отвечать", "the relay stopped answering").into()); }
        if let Some(b) = read_some(&mut ws)? {
            last_rx = Instant::now();
            buf.extend(b);
            let mut got = false;
            for p in parse(&mut buf)? {
                if let In::Publish(tp, payload) = p { if tp == topic { let _ = events.send(RelayEvent::Msg(payload)); got = true; } }
            }
            if got { wake(); }
        }
    }
}

/// MQTT over WebSocket relay: a background thread keeps the connection (reconnecting after drops).
pub struct MqttRelay { tx: Sender<Vec<u8>>, rx: Receiver<RelayEvent>, stop: Arc<AtomicBool> }

impl MqttRelay {
    /// `wake` is called when something arrives (wake the UI).
    pub fn start(relay: &str, topic: String, wake: Arc<dyn Fn() + Send + Sync>) -> Result<MqttRelay, String> {
        let t = target(relay)?;
        let (tx, out) = channel::<Vec<u8>>();
        let (events, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        std::thread::Builder::new().name("together-relay".into()).spawn(move || {
            let mut backoff = 2u64;
            while !st.load(Ordering::Relaxed) {
                let t0 = Instant::now();
                let r = session(&t, &topic, &out, &events, &*wake, &st);
                if st.load(Ordering::Relaxed) { break; }
                let e = r.err().unwrap_or_else(|| "closed".into());
                crate::log(&format!("совместное прослушивание: релей {}: {e}", t.host));
                let _ = events.send(RelayEvent::Down(e));
                wake();
                if t0.elapsed() > Duration::from_secs(60) { backoff = 2; }
                // messages queued while offline are stale by now (the host repeats its state anyway)
                for _ in 0..backoff * 10 { if st.load(Ordering::Relaxed) { return; } std::thread::sleep(Duration::from_millis(100)); }
                while out.try_recv().is_ok() {}
                backoff = (backoff * 2).min(30);
            }
        }).map_err(|e| e.to_string())?;
        Ok(MqttRelay { tx, rx, stop })
    }
}

impl Relay for MqttRelay {
    fn send(&mut self, data: Vec<u8>) { let _ = self.tx.send(data); }
    fn poll(&mut self) -> Option<RelayEvent> { self.rx.try_recv().ok() }
}

impl Drop for MqttRelay {
    // the thread sends what's left (the "bye"), disconnects and ends
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets() {
        let c = connect_packet("wavy-1", Some("public"), Some("public"), 60);
        assert_eq!(&c[..2], &[0x10, 34]);
        assert_eq!(&c[2..10], b"\x00\x04MQTT\x04\xc2");
        // a long publish: remaining length takes two bytes
        let p = publish_packet("wavy/abc", &[7u8; 200]);
        assert_eq!(&p[..3], &[0x30, 210 % 128 + 128, 1]);
        // parse two packets glued together, then a split one
        let mut buf = [vec![0x20, 2, 0, 0], vec![0x90, 3, 0, 1, 0], p.clone()].concat();
        let tail = buf.split_off(buf.len() - 50);
        let got = parse(&mut buf).unwrap();
        assert_eq!(got, vec![In::ConnAck(0), In::SubAck]);
        assert!(!buf.is_empty());
        buf.extend(tail);
        assert_eq!(parse(&mut buf).unwrap(), vec![In::Publish("wavy/abc".into(), vec![7u8; 200])]);
        assert!(buf.is_empty());
        // QoS 1 publish carries a packet id before the payload
        let mut q1 = vec![0x32, 7, 0, 1, b't', 0, 5, b'h', b'i'];
        assert_eq!(parse(&mut q1).unwrap(), vec![In::Publish("t".into(), b"hi".to_vec())]);
    }

    #[test]
    fn relay_urls() {
        let t = target("wss://public:public@public.cloud.shiftr.io").unwrap();
        assert_eq!((t.tls, t.host.as_str(), t.port, t.uri.as_str(), t.user.as_deref(), t.pass.as_deref()), (true, "public.cloud.shiftr.io", 443, "wss://public.cloud.shiftr.io:443/", Some("public"), Some("public")));
        let t = target("ws://localhost:9001/mqtt").unwrap();
        assert_eq!((t.tls, t.port, t.uri.as_str(), t.user), (false, 9001, "ws://localhost:9001/mqtt", None));
        assert!(target("mqtt://x").is_err());
    }

    /// Manual: two clients through a real relay. `WAVY_RELAY=wss://… cargo test -p wavy-core live_relay -- --ignored`
    #[test]
    #[ignore]
    fn live_relay() {
        use crate::together::*;
        let url = std::env::var("WAVY_RELAY").unwrap_or_else(|_| DEFAULT_RELAY.into());
        let inv = Invite::new(&url);
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let mut host = Session::new(inv.clone(), true, "Host", "desktop", Box::new(MqttRelay::start(inv.relay_url(), inv.topic(), wake.clone()).unwrap()), crate::now_ms());
        let mut g = Session::new(inv.clone(), false, "Guest", "desktop", Box::new(MqttRelay::start(inv.relay_url(), inv.topic(), wake).unwrap()), crate::now_ms());
        let t0 = Instant::now();
        let snap = Snapshot { track: Some(serde_json::from_value(serde_json::json!({"id": "a", "type": "youtube", "videoId": "x", "title": "T"})).unwrap()), playing: true, pos: 5.0, queue: vec![] };
        while t0.elapsed() < Duration::from_secs(30) && (g.state.is_none() || g.rtt().is_none() || host.guests.is_empty()) {
            let now = crate::now_ms();
            for e in host.poll(now) { eprintln!("host: {e:?}"); }
            host.host_update(now, &snap);
            for e in g.poll(now) { eprintln!("guest: {e:?}"); }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(g.state.is_some() && !host.guests.is_empty(), "host err {:?}, guest err {:?}", host.relay_error, g.relay_error);
        eprintln!("rtt {:?} ms, offset {:?} ms, in {:?}", g.rtt(), g.offset(), t0.elapsed());
        assert!(g.rtt().is_some());
    }
}
