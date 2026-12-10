//! Casting to DLNA/UPnP players on the LAN (smart TVs, AV receivers, network speakers): finding them (SSDP),
//! telling them what to play (AVTransport over SOAP) and how loud (RenderingControl), and a small HTTP server
//! that hands them the song's file (with Range requests, so they can seek).
use std::io::{Read, Seek, SeekFrom};
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// HTTP for the LAN: never through a proxy (it can't reach the living room), short timeouts.
fn lan() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| ureq::Agent::config_builder().proxy(None).timeout_global(Some(Duration::from_secs(6))).http_status_as_error(false).build().into())
}

const AVT: &str = "urn:schemas-upnp-org:service:AVTransport:1";
const RC: &str = "urn:schemas-upnp-org:service:RenderingControl:1";

#[derive(Clone, Debug, PartialEq)]
pub struct Renderer {
    pub name: String,
    /// the device description's address (identifies the device)
    pub location: String,
    /// AVTransport control URL
    pub av: String,
    /// RenderingControl control URL (volume), if it has one
    pub rc: Option<String>,
}

/// Players on the LAN that answer within `wait`.
pub fn discover(wait: Duration) -> Vec<Renderer> {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return vec![] };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
    let msg = format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {AVT}\r\n\r\n");
    let mut locations: Vec<String> = Vec::new();
    let end = Instant::now() + wait;
    let mut sent = 0;
    let mut buf = [0u8; 2048];
    while Instant::now() < end {
        // a few searches: UDP gets lost
        if sent < 3 && Instant::now() + wait.mul_f32(1.0 - sent as f32 / 3.0) >= end {
            let _ = sock.send_to(msg.as_bytes(), "239.255.255.250:1900");
            sent += 1;
        }
        if let Ok((n, _)) = sock.recv_from(&mut buf) {
            if let Some(loc) = header(&String::from_utf8_lossy(&buf[..n]), "location") {
                if !locations.contains(&loc) { locations.push(loc); }
            }
        }
    }
    let agent = lan();
    locations.into_iter().filter_map(|loc| {
        let mut r = agent.get(&loc).call().ok()?;
        if r.status().as_u16() != 200 { return None; }
        let xml = r.body_mut().read_to_string().ok()?;
        parse_description(&xml, &loc)
    }).collect()
}

/// A header's value from an HTTP-like message (name case ignored).
fn header(msg: &str, name: &str) -> Option<String> {
    msg.lines().find_map(|l| { let (k, v) = l.split_once(':')?; k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string()) })
}

/// Text inside the first `<tag>…</tag>` (any namespace prefix).
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = xml[from..].find('<').map(|i| i + from) {
        let rest = &xml[i + 1..];
        let end = rest.find(|c: char| c == '>' || c == '/' || c.is_whitespace())?;
        let full = &rest[..end];
        if !full.is_empty() && full.rsplit(':').next() == Some(name) {
            let open_end = i + 1 + rest.find('>')? + 1;
            if xml[..open_end].ends_with("/>") { return Some(""); }
            let c = xml[open_end..].find(&format!("</{full}>"))? + open_end;
            return Some(&xml[open_end..c]);
        }
        from = i + 1;
    }
    None
}

fn unescape(s: &str) -> String { s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&") }
fn escape(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;") }

/// The renderer from a device description (`location` — where it came from, for relative URLs).
pub fn parse_description(xml: &str, location: &str) -> Option<Renderer> {
    let base = tag(xml, "URLBase").map(|s| s.trim().to_string()).unwrap_or_else(|| location.to_string());
    let name = tag(xml, "friendlyName").map(|s| unescape(s.trim())).unwrap_or_else(|| "DLNA".into());
    let mut av = None;
    let mut rc = None;
    for part in xml.split("<service>").skip(1).chain(xml.split("<service ").skip(1)) {
        let ty = tag(part, "serviceType").unwrap_or("").trim();
        let ctrl = tag(part, "controlURL").map(|c| join(&base, c.trim()));
        if ty.starts_with("urn:schemas-upnp-org:service:AVTransport:") { av = av.or(ctrl); }
        else if ty.starts_with("urn:schemas-upnp-org:service:RenderingControl:") { rc = rc.or(ctrl); }
    }
    Some(Renderer { name, location: location.to_string(), av: av?, rc })
}

/// A URL relative to the device's base.
fn join(base: &str, rel: &str) -> String {
    if rel.starts_with("http://") || rel.starts_with("https://") { return rel.to_string(); }
    let root = base.find("://").and_then(|i| base[i + 3..].find('/').map(|j| &base[..i + 3 + j])).unwrap_or(base.trim_end_matches('/'));
    if rel.starts_with('/') { format!("{root}{rel}") } else {
        let dir = if base.ends_with('/') { base.to_string() } else { base.rsplit_once('/').map(|(d, _)| format!("{d}/")).filter(|d| d.len() > root.len()).unwrap_or(format!("{root}/")) };
        format!("{dir}{rel}")
    }
}

/// "01:02:03" / "1:02:03.500" → seconds.
pub fn parse_time(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("NOT_IMPLEMENTED") { return None; }
    s.split(':').try_fold(0.0, |a, p| p.parse::<f64>().ok().map(|x| a * 60.0 + x))
}

pub fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// DIDL-Lite metadata: many players show the title and refuse a URI without `protocolInfo`.
pub fn didl(url: &str, title: &str, artist: &str, mime: &str, cover: Option<&str>) -> String {
    let art = cover.map(|c| format!("<upnp:albumArtURI>{}</upnp:albumArtURI>", escape(c))).unwrap_or_default();
    format!(r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="1" parentID="0" restricted="1"><dc:title>{}</dc:title><upnp:artist>{}</upnp:artist><upnp:class>object.item.audioItem.musicTrack</upnp:class>{art}<res protocolInfo="http-get:*:{mime}:*">{}</res></item></DIDL-Lite>"#,
        escape(title), escape(artist), escape(url))
}

impl Renderer {
    fn soap(&self, url: &str, service: &str, action: &str, args: &[(&str, &str)]) -> Result<String, String> {
        let body: String = args.iter().map(|(k, v)| format!("<{k}>{}</{k}>", escape(v))).collect();
        let env = format!(r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{service}">{body}</u:{action}></s:Body></s:Envelope>"#);
        let agent = lan();
        let mut r = agent.post(url).header("Content-Type", "text/xml; charset=\"utf-8\"").header("SOAPAction", &format!("\"{service}#{action}\""))
            .send(env.as_bytes()).map_err(|e| e.to_string())?;
        let status = r.status().as_u16();
        let text = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
        if status >= 300 {
            let why = tag(&text, "errorDescription").or_else(|| tag(&text, "faultstring")).unwrap_or("").trim().to_string();
            return Err(format!("{action}: HTTP {status} {why}").trim().to_string());
        }
        Ok(text)
    }
    fn av(&self, action: &str, args: &[(&str, &str)]) -> Result<String, String> { self.soap(&self.av, AVT, action, args) }

    pub fn load(&self, url: &str, metadata: &str) -> Result<(), String> {
        self.av("SetAVTransportURI", &[("InstanceID", "0"), ("CurrentURI", url), ("CurrentURIMetaData", metadata)]).map(|_| ())
    }
    pub fn play(&self) -> Result<(), String> { self.av("Play", &[("InstanceID", "0"), ("Speed", "1")]).map(|_| ()) }
    pub fn pause(&self) -> Result<(), String> { self.av("Pause", &[("InstanceID", "0")]).map(|_| ()) }
    pub fn stop(&self) -> Result<(), String> { self.av("Stop", &[("InstanceID", "0")]).map(|_| ()) }
    pub fn seek(&self, secs: f64) -> Result<(), String> { self.av("Seek", &[("InstanceID", "0"), ("Unit", "REL_TIME"), ("Target", &fmt_time(secs))]).map(|_| ()) }
    /// (position, length) in seconds.
    pub fn position(&self) -> Result<(Option<f64>, Option<f64>), String> {
        let r = self.av("GetPositionInfo", &[("InstanceID", "0")])?;
        Ok((tag(&r, "RelTime").and_then(parse_time), tag(&r, "TrackDuration").and_then(parse_time)))
    }
    /// PLAYING, PAUSED_PLAYBACK, STOPPED, TRANSITIONING, NO_MEDIA_PRESENT.
    pub fn state(&self) -> Result<String, String> {
        let r = self.av("GetTransportInfo", &[("InstanceID", "0")])?;
        Ok(tag(&r, "CurrentTransportState").unwrap_or("").trim().to_string())
    }
    /// Volume 0…100.
    pub fn set_volume(&self, v: u32) -> Result<(), String> {
        let Some(rc) = &self.rc else { return Ok(()) };
        self.soap(rc, RC, "SetVolume", &[("InstanceID", "0"), ("Channel", "Master"), ("DesiredVolume", &v.min(100).to_string())]).map(|_| ())
    }
}

/// MIME type of a file the players understand; None — needs converting first.
pub fn mime_of(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_string_lossy().to_lowercase().as_str() {
        "mp3" => Some("audio/mpeg"),
        "flac" => Some("audio/flac"),
        "m4a" | "m4b" | "aac" | "mp4" => Some("audio/mp4"),
        "wav" => Some("audio/wav"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        _ => None,
    }
}

/// Serves the files being cast, each under a random address (`/cast/<token>.<ext>`), to the LAN.
pub struct FileServer {
    srv: Arc<tiny_http::Server>,
    pub port: u16,
    files: Arc<Mutex<Vec<(String, PathBuf)>>>,
}

impl Drop for FileServer { fn drop(&mut self) { self.srv.unblock(); } }

impl FileServer {
    pub fn start() -> Result<Self, String> {
        let srv = Arc::new(tiny_http::Server::http("0.0.0.0:0").map_err(|e| e.to_string())?);
        let port = srv.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
        let files: Arc<Mutex<Vec<(String, PathBuf)>>> = Arc::default();
        for _ in 0..4 {
            let (srv, files) = (srv.clone(), files.clone());
            std::thread::Builder::new().name("cast-http".into()).spawn(move || {
                for req in srv.incoming_requests() {
                    let name = req.url().trim_start_matches("/cast/").split('?').next().unwrap_or("").to_string();
                    let token = name.split('.').next().unwrap_or("").to_string();
                    let path = files.lock().unwrap().iter().find(|f| f.0 == token).map(|f| f.1.clone());
                    let _ = match path { Some(p) => serve(req, &p), None => req.respond(tiny_http::Response::empty(404)) };
                }
            }).map_err(|e| e.to_string())?;
        }
        Ok(Self { srv, port, files })
    }

    /// Make a file available; its URL for a player at `peer` (the LAN address the player reaches this PC by).
    pub fn share(&self, path: &Path, peer_ip: &str) -> String {
        let token = format!("{:04x}{:04x}{:04x}{:04x}", crate::store::rand16(), crate::store::rand16(), crate::store::rand16(), crate::store::rand16());
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let mut f = self.files.lock().unwrap();
        f.push((token.clone(), path.to_path_buf()));
        // the song and its cover now, the previous ones while the player may still read them
        let n = f.len();
        if n > 6 { f.drain(..n - 6); }
        format!("http://{}:{}/cast/{token}.{ext}", local_ip_for(peer_ip).unwrap_or_else(|| "127.0.0.1".into()), self.port)
    }
}

/// This PC's address on the route to `peer`.
pub fn local_ip_for(peer: &str) -> Option<String> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect((peer, 9)).ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

/// The host part of a URL.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let hp = rest.split('/').next()?;
    Some(hp.rsplit_once(':').map(|(h, _)| h).unwrap_or(hp).trim_matches(['[', ']']).to_string())
}

fn serve(req: tiny_http::Request, path: &Path) -> std::io::Result<()> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mime = mime_of(path).unwrap_or("application/octet-stream");
    let range = req.headers().iter().find(|h| h.field.equiv("Range")).map(|h| h.value.as_str().to_string());
    let (start, end) = range.as_deref().and_then(parse_range).map(|(a, b)| (a.min(len), b.unwrap_or(len.saturating_sub(1)).min(len.saturating_sub(1)))).unwrap_or((0, len.saturating_sub(1)));
    let partial = range.is_some() && start < len;
    let n = if len == 0 { 0 } else { end + 1 - start };
    let h = |k: &str, v: &str| tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap();
    let mut headers = vec![h("Content-Type", mime), h("Accept-Ranges", "bytes"), h("transferMode.dlna.org", "Streaming"),
        h("contentFeatures.dlna.org", "DLNA.ORG_OP=01;DLNA.ORG_FLAGS=01700000000000000000000000000000")];
    if partial { headers.push(h("Content-Range", &format!("bytes {start}-{end}/{len}"))); }
    if req.method() == &tiny_http::Method::Head {
        return req.respond(tiny_http::Response::new(if partial { 206.into() } else { 200.into() }, headers, std::io::empty(), Some(n as usize), None));
    }
    f.seek(SeekFrom::Start(start))?;
    req.respond(tiny_http::Response::new(if partial { 206.into() } else { 200.into() }, headers, f.take(n), Some(n as usize), None))
}

/// "bytes=100-" / "bytes=100-199" → (100, None/Some(199)).
fn parse_range(v: &str) -> Option<(u64, Option<u64>)> {
    let r = v.trim().strip_prefix("bytes=")?.split(',').next()?;
    let (a, b) = r.split_once('-')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESC: &str = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0"><specVersion><major>1</major></specVersion>
<device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><friendlyName>Living Room TV &amp; Co</friendlyName>
<serviceList>
<service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><serviceId>urn:upnp-org:serviceId:RenderingControl</serviceId><controlURL>/upnp/control/rc</controlURL></service>
<service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><serviceId>urn:upnp-org:serviceId:AVTransport</serviceId><controlURL>AVTransport/ctrl</controlURL></service>
</serviceList></device></root>"#;

    #[test]
    fn reads_the_device_description() {
        let r = parse_description(DESC, "http://192.168.1.20:49152/desc/device.xml").unwrap();
        assert_eq!(r.name, "Living Room TV & Co");
        assert_eq!(r.av, "http://192.168.1.20:49152/desc/AVTransport/ctrl");
        assert_eq!(r.rc.as_deref(), Some("http://192.168.1.20:49152/upnp/control/rc"));
        assert_eq!(host_of(&r.av).as_deref(), Some("192.168.1.20"));
        // no AVTransport: not a player
        assert!(parse_description(&DESC.replace("AVTransport:1", "Other:1"), "http://x/").is_none());
    }

    #[test]
    fn soap_answers_and_times() {
        let r = r#"<s:Envelope><s:Body><u:GetPositionInfoResponse xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><Track>1</Track><TrackDuration>0:03:25</TrackDuration><RelTime>0:01:02.500</RelTime></u:GetPositionInfoResponse></s:Body></s:Envelope>"#;
        assert_eq!(tag(r, "RelTime").and_then(parse_time), Some(62.5));
        assert_eq!(tag(r, "TrackDuration").and_then(parse_time), Some(205.0));
        assert_eq!(parse_time("NOT_IMPLEMENTED"), None);
        assert_eq!(fmt_time(3725.9), "1:02:05");
        assert_eq!(parse_range("bytes=100-"), Some((100, None)));
        assert_eq!(parse_range("bytes=0-499"), Some((0, Some(499))));
        let d = didl("http://a/b.mp3?x=1&y=2", "Rock & Roll", "<Band>", "audio/mpeg", None);
        assert!(d.contains("Rock &amp; Roll") && d.contains("&lt;Band&gt;") && d.contains("b.mp3?x=1&amp;y=2") && d.contains("http-get:*:audio/mpeg:*"));
    }

    /// The whole round trip against a fake player: SOAP actions arrive as players expect them, and the file
    /// server answers ranges.
    #[test]
    fn talks_to_a_player_and_serves_ranges() {
        let player = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = player.server_addr().to_ip().unwrap().port();
        let got = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let g = got.clone();
        std::thread::spawn(move || for mut req in player.incoming_requests() {
            let action = req.headers().iter().find(|h| h.field.equiv("SOAPAction")).map(|h| h.value.to_string()).unwrap_or_default();
            let mut body = String::new();
            req.as_reader().read_to_string(&mut body).unwrap();
            g.lock().unwrap().push((action.clone(), body));
            let answer = if action.contains("GetTransportInfo") { "<CurrentTransportState>PLAYING</CurrentTransportState>" } else { "" };
            req.respond(tiny_http::Response::from_string(format!("<s:Envelope><s:Body>{answer}</s:Body></s:Envelope>"))).unwrap();
        });
        let r = Renderer { name: "x".into(), location: String::new(), av: format!("http://127.0.0.1:{port}/av"), rc: Some(format!("http://127.0.0.1:{port}/rc")) };
        r.load("http://pc/cast/1.mp3", &didl("http://pc/cast/1.mp3", "T", "A", "audio/mpeg", None)).unwrap();
        r.play().unwrap();
        r.seek(75.0).unwrap();
        r.set_volume(40).unwrap();
        assert_eq!(r.state().unwrap(), "PLAYING");
        let got = got.lock().unwrap();
        assert_eq!(got[0].0, format!("\"{AVT}#SetAVTransportURI\""));
        assert!(got[0].1.contains("<CurrentURI>http://pc/cast/1.mp3</CurrentURI>") && got[0].1.contains("&lt;DIDL-Lite"));
        assert!(got[2].1.contains("<Target>0:01:15</Target>"));
        assert_eq!(got[3].0, format!("\"{RC}#SetVolume\""));
        assert!(got[3].1.contains("<DesiredVolume>40</DesiredVolume>"));
        drop(got);

        let dir = std::env::temp_dir().join(format!("wavy-dlna-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("song.mp3");
        std::fs::write(&file, (0..1000u32).map(|i| i as u8).collect::<Vec<_>>()).unwrap();
        let fs = FileServer::start().unwrap();
        let url = fs.share(&file, "127.0.0.1").replace(&local_ip_for("127.0.0.1").unwrap(), "127.0.0.1");
        let agent = lan();
        let mut resp = agent.get(&url).header("Range", "bytes=10-19").call().unwrap();
        assert_eq!(resp.status().as_u16(), 206);
        assert_eq!(resp.headers().get("Content-Range").unwrap().to_str().unwrap(), "bytes 10-19/1000");
        assert_eq!(resp.body_mut().read_to_vec().unwrap(), (10..20u8).collect::<Vec<_>>());
        assert_eq!(agent.get(&url).call().unwrap().body_mut().read_to_vec().unwrap().len(), 1000);
        assert_eq!(agent.get(&url.replace("/cast/", "/cast/x")).call().unwrap().status().as_u16(), 404);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
