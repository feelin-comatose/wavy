//! Podcasts: subscriptions to RSS feeds (by link or found through the iTunes Search API),
//! their episodes, where each one stopped and whether it was played.
//! Episodes are not library tracks: they never count toward music stats or get scrobbled.
//! An episode plays as a track of kind "podcast" (`episode_track`): url = the enclosure,
//! path = the downloaded copy for offline listening, if any.
use crate::{now_ms, sha16, Track};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Podcast {
    /// "pc_" + hash of the feed link it was subscribed with (stays the same if the feed moves)
    pub id: String,
    pub feed: String,
    pub title: String,
    pub author: String,
    pub cover: Option<String>,
    /// the show's description, plain text, shortened
    pub description: String,
    /// newest first
    pub episodes: Vec<Episode>,
    pub added_at: u64,
    /// when the feed was last checked (ms)
    pub checked_at: u64,
    /// when the podcast's page was last opened (ms): later unplayed episodes count as new
    pub seen_at: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Episode {
    /// "pod_" + hash of the podcast id and the episode's guid
    pub id: String,
    pub title: String,
    /// the audio file (RSS enclosure)
    pub url: String,
    /// publication time (ms), 0 — unknown
    pub published: u64,
    /// seconds, 0 — unknown
    pub duration: f64,
    /// short plain-text summary
    pub summary: String,
    pub played: bool,
    /// where listening stopped (s); 0 — from the start
    pub position: f64,
    /// downloaded copy for offline listening
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// Settings → Podcasts.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PodcastSettings {
    /// Check feeds for new episodes every this many hours; 0 — only by hand.
    pub check_hours: u32,
}

impl Default for PodcastSettings {
    fn default() -> Self { PodcastSettings { check_hours: 6 } }
}

impl Podcast {
    /// Unplayed episodes that came out after the page was last opened.
    pub fn new_count(&self) -> usize {
        self.episodes.iter().filter(|e| !e.played && e.published > self.seen_at).count()
    }
}

/// What a feed holds right now.
#[derive(Clone, Debug, Default)]
pub struct Feed {
    pub title: String,
    pub author: String,
    pub cover: Option<String>,
    pub description: String,
    /// the feed says it moved here (itunes:new-feed-url)
    pub moved_to: Option<String>,
    pub episodes: Vec<Episode>,
}

/// A podcast found by the search.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub title: String,
    pub author: String,
    pub feed: String,
    pub cover: Option<String>,
    pub genre: String,
    pub count: u32,
}

pub fn podcast_id(feed: &str) -> String { format!("pc_{}", sha16(feed.trim().as_bytes())) }

fn user_agent() -> String { format!("Wavy/{} ( https://github.com/feelin-comatose/wavy )", option_env!("WAVY_BUILD").unwrap_or("dev")) }

/// Find podcasts by name through the iTunes Search API (no key needed).
pub fn search(q: &str) -> Result<Vec<Found>, String> {
    let term: String = url::form_urlencoded::byte_serialize(q.trim().as_bytes()).collect();
    let url = format!("https://itunes.apple.com/search?media=podcast&entity=podcast&limit=25&term={term}");
    let mut r = crate::http().get(&url).header("User-Agent", &user_agent()).call().map_err(|e| lf!("поиск подкастов: {e}", "podcast search: {e}"))?;
    let text = r.body_mut().with_config().limit(5 * 1024 * 1024).read_to_string().map_err(|e| e.to_string())?;
    parse_search(&text)
}

pub fn parse_search(text: &str) -> Result<Vec<Found>, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let s = |x: &serde_json::Value| x.as_str().unwrap_or("").trim().to_string();
    Ok(v["results"].as_array().map(|a| a.iter().filter_map(|r| {
        let feed = s(&r["feedUrl"]);
        if feed.is_empty() { return None; }
        let cover = ["artworkUrl600", "artworkUrl100"].iter().map(|k| s(&r[*k])).find(|c| !c.is_empty());
        Some(Found { title: s(&r["collectionName"]), author: s(&r["artistName"]), feed, cover, genre: s(&r["primaryGenreName"]), count: r["trackCount"].as_u64().unwrap_or(0) as u32 })
    }).collect()).unwrap_or_default())
}

/// Download and parse a feed.
pub fn fetch(feed: &str) -> Result<Feed, String> {
    let mut r = crate::http().get(feed.trim()).header("User-Agent", &user_agent()).call().map_err(|e| lf!("лента не загрузилась: {e}", "the feed didn't load: {e}"))?;
    let text = r.body_mut().with_config().limit(60 * 1024 * 1024).read_to_string().map_err(|e| e.to_string())?;
    parse_feed(&podcast_id(feed), &text)
}

/// RSS 2.0 (with the iTunes tags) → feed. `pid` — the podcast id (episode ids are made from it).
pub fn parse_feed(pid: &str, xml: &str) -> Result<Feed, String> {
    let Some(ch) = inner(xml, "channel").next() else {
        return Err(l!("это не RSS-лента подкаста", "this isn't a podcast RSS feed").into());
    };
    // the channel's own tags come before the first item; <image> has its own <title>
    let head_end = find_open(ch, "item").unwrap_or(ch.len());
    let mut head = ch[..head_end].to_string();
    while let Some(a) = find_open(&head, "image") {
        let Some(b) = head[a..].find("</image>") else { break };
        head.replace_range(a..a + b + 8, "");
    }
    let image_url = inner(&ch[..head_end], "image").next().and_then(|i| text_of(i, "url"));
    let mut f = Feed {
        title: text_of(&head, "title").unwrap_or_default(),
        author: text_of(&head, "itunes:author").or_else(|| text_of(&head, "itunes:name")).unwrap_or_default(),
        cover: attr_of(&ch[..head_end], "itunes:image", "href").or(image_url).filter(|c| c.starts_with("http")),
        description: short(&text_of(&head, "description").or_else(|| text_of(&head, "itunes:summary")).unwrap_or_default(), 600),
        moved_to: text_of(&head, "itunes:new-feed-url").filter(|u| u.starts_with("http")),
        episodes: Vec::new(),
    };
    for it in inner(&ch[head_end..], "item") {
        let Some(url) = attr_of(it, "enclosure", "url").filter(|u| !u.is_empty()) else { continue };
        let guid = text_of(it, "guid").filter(|g| !g.is_empty()).unwrap_or_else(|| url.clone());
        let summary = text_of(it, "itunes:summary").or_else(|| text_of(it, "description")).or_else(|| text_of(it, "itunes:subtitle")).unwrap_or_default();
        f.episodes.push(Episode {
            id: format!("pod_{}", sha16(format!("{pid}|{guid}").as_bytes())),
            title: text_of(it, "title").or_else(|| text_of(it, "itunes:title")).unwrap_or_else(|| l!("Без названия", "Untitled").into()),
            url,
            published: text_of(it, "pubDate").and_then(|d| parse_date(&d)).unwrap_or(0),
            duration: text_of(it, "itunes:duration").and_then(|d| parse_duration(&d)).unwrap_or(0.0),
            summary: short(&summary, 300),
            ..Default::default()
        });
    }
    f.episodes.sort_by(|a, b| b.published.cmp(&a.published));
    let mut seen = std::collections::HashSet::new();
    f.episodes.retain(|e| seen.insert(e.id.clone()));
    Ok(f)
}

/// Contents of every `<tag …>…</tag>` (not nested in themselves).
fn inner<'a>(s: &'a str, tag: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    let close = format!("</{tag}>");
    let mut rest = s;
    std::iter::from_fn(move || {
        let a = find_open(rest, tag)?;
        let gt = a + rest[a..].find('>')?;
        if rest[..gt].ends_with('/') { rest = &rest[gt + 1..]; return Some(""); }
        let body = &rest[gt + 1..];
        let b = body.find(&close).unwrap_or(body.len());
        let out = &body[..b];
        rest = &body[(b + close.len()).min(body.len())..];
        Some(out)
    })
}

/// Where `<tag` opens (followed by `>`, `/` or whitespace — so `<title` doesn't match `<titles`).
fn find_open(s: &str, tag: &str) -> Option<usize> {
    let pat = format!("<{tag}");
    let mut from = 0;
    while let Some(i) = s[from..].find(&pat) {
        let at = from + i;
        match s[at + pat.len()..].chars().next() {
            Some(c) if c == '>' || c == '/' || c.is_whitespace() => return Some(at),
            _ => from = at + pat.len(),
        }
    }
    None
}

fn text_of(s: &str, tag: &str) -> Option<String> {
    let t = inner(s, tag).next()?;
    let t = decode(t.trim());
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// An attribute of the first `<tag …>`.
fn attr_of(s: &str, tag: &str, name: &str) -> Option<String> {
    let a = find_open(s, tag)?;
    let open = &s[a..a + s[a..].find('>')?];
    let mut rest = open;
    loop {
        let i = rest.find(name)?;
        let before = rest[..i].chars().last();
        let after = rest[i + name.len()..].trim_start();
        rest = &rest[i + name.len()..];
        if !before.is_some_and(char::is_whitespace) { continue; }
        let Some(after) = after.strip_prefix('=') else { continue };
        let after = after.trim_start();
        let q = after.chars().next()?;
        if q != '"' && q != '\'' { continue; }
        let end = after[1..].find(q)?;
        return Some(decode(&after[1..1 + end]).trim().to_string());
    }
}

/// CDATA and XML entities → text.
fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("<![CDATA[") {
        out.push_str(&entities(&rest[..i]));
        let body = &rest[i + 9..];
        let e = body.find("]]>").unwrap_or(body.len());
        out.push_str(&body[..e]);
        rest = &body[(e + 3).min(body.len())..];
    }
    out.push_str(&entities(rest));
    out
}

fn entities(s: &str) -> String {
    if !s.contains('&') { return s.to_string(); }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let end = tail.find(';').filter(|e| *e <= 10);
        let rep = end.and_then(|e| {
            let name = &tail[1..e];
            match name {
                "amp" => Some('&'), "lt" => Some('<'), "gt" => Some('>'), "quot" => Some('"'), "apos" => Some('\''), "nbsp" => Some(' '),
                _ if name.starts_with("#x") || name.starts_with("#X") => u32::from_str_radix(&name[2..], 16).ok().and_then(char::from_u32),
                _ if name.starts_with('#') => name[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            }
        });
        match (rep, end) {
            (Some(c), Some(e)) => { out.push(c); rest = &tail[e + 1..]; }
            _ => { out.push('&'); rest = &tail[1..]; }
        }
    }
    out.push_str(rest);
    out
}

/// HTML of a description → plain text, at most `max` characters.
fn short(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in s.chars() {
        match c { '<' => { tag = true; out.push(' '); } '>' if tag => tag = false, _ if !tag => out.push(c), _ => {} }
    }
    let text = entities(&out).split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max { return text; }
    let mut cut: String = text.chars().take(max).collect();
    if let Some(sp) = cut.rfind(' ') { cut.truncate(sp); }
    cut.push('…');
    cut
}

/// itunes:duration: "1:02:03", "62:03" or seconds ("3723").
pub fn parse_duration(s: &str) -> Option<f64> {
    let parts: Vec<f64> = s.trim().split(':').map(|p| p.trim().parse::<f64>()).collect::<Result<_, _>>().ok()?;
    if parts.is_empty() || parts.len() > 3 { return None; }
    let v = parts.iter().fold(0.0, |acc, p| acc * 60.0 + p);
    (v > 0.0).then_some(v)
}

/// RFC 822 date of RSS ("Wed, 09 Dec 2026 10:45:00 +0000", "… GMT", "… PST") or ISO 8601 → ms.
pub fn parse_date(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.len() >= 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        let y: i64 = s[0..4].parse().ok()?;
        let mo: u32 = s[5..7].parse().ok()?;
        let d: u32 = s[8..10].parse().ok()?;
        let (h, mi, se) = if s.len() >= 19 { (s[11..13].parse().ok()?, s[14..16].parse().ok()?, s[17..19].parse().ok()?) } else { (0, 0, 0) };
        let zone = s.get(19..).map(|z| z.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit())).unwrap_or("");
        return to_ms(y, mo, d, h, mi, se, zone_minutes(zone));
    }
    let s = s.split_once(',').map(|x| x.1).unwrap_or(s);
    let t: Vec<&str> = s.split_whitespace().collect();
    if t.len() < 3 { return None; }
    let d: u32 = t[0].parse().ok()?;
    const M: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let mo = M.iter().position(|m| t[1].to_lowercase().starts_with(m))? as u32 + 1;
    let mut y: i64 = t[2].parse().ok()?;
    if y < 100 { y += if y < 70 { 2000 } else { 1900 }; }
    let (mut h, mut mi, mut se) = (0, 0, 0);
    if let Some(tm) = t.get(3) {
        let p: Vec<u32> = tm.split(':').filter_map(|x| x.parse().ok()).collect();
        h = *p.first().unwrap_or(&0);
        mi = *p.get(1).unwrap_or(&0);
        se = *p.get(2).unwrap_or(&0);
    }
    to_ms(y, mo, d, h, mi, se, zone_minutes(t.get(4).copied().unwrap_or("")))
}

fn zone_minutes(z: &str) -> i64 {
    let z = z.trim();
    match z.to_uppercase().as_str() {
        "" | "Z" | "GMT" | "UT" | "UTC" => 0,
        "EST" => -300, "EDT" => -240, "CST" => -360, "CDT" => -300, "MST" => -420, "MDT" => -360, "PST" => -480, "PDT" => -420,
        _ => {
            let (sign, digits) = match z.as_bytes()[0] { b'+' => (1, &z[1..]), b'-' => (-1, &z[1..]), _ => return 0 };
            let digits: String = digits.chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.len() < 4 { return 0; }
            let (h, m): (i64, i64) = (digits[0..2].parse().unwrap_or(0), digits[2..4].parse().unwrap_or(0));
            sign * (h * 60 + m)
        }
    }
}

fn to_ms(y: i64, mo: u32, d: u32, h: u32, mi: u32, se: u32, zone_min: i64) -> Option<u64> {
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 { return None; }
    // days since 1970-01-01 (Howard Hinnant's days_from_civil)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let m = mo as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + h as i64 * 3600 + mi as i64 * 60 + se as i64 - zone_min * 60;
    (secs > 0).then(|| secs as u64 * 1000)
}

/// An episode as a playable track (kind "podcast"): the show is its artist and album.
pub fn episode_track(p: &Podcast, e: &Episode) -> Track {
    // built through JSON so new Track fields (with defaults) don't need changes here
    serde_json::from_value(serde_json::json!({
        "id": e.id, "type": "podcast", "path": e.file, "url": e.url, "title": e.title, "artist": p.title, "album": p.title,
        "duration": e.duration, "cover": p.cover, "addedAt": e.published,
    })).expect("podcast track")
}

/// An episode counts as played once this close to its end.
pub fn near_end(pos: f64, dur: f64) -> bool { dur > 0.0 && (pos >= dur - 30.0 || pos >= dur * 0.97) && pos > 0.0 }

impl crate::store::Store {
    pub fn podcast(&self, id: &str) -> Option<&Podcast> { self.lib.podcasts.iter().find(|p| p.id == id) }

    /// The podcast and the episode for an episode id.
    pub fn episode(&self, eid: &str) -> Option<(&Podcast, &Episode)> {
        if !eid.starts_with("pod_") { return None; }
        self.lib.podcasts.iter().find_map(|p| p.episodes.iter().find(|e| e.id == eid).map(|e| (p, e)))
    }

    fn episode_mut(&mut self, eid: &str) -> Option<&mut Episode> {
        self.lib.podcasts.iter_mut().find_map(|p| p.episodes.iter_mut().find(|e| e.id == eid))
    }

    pub fn episode_track(&self, eid: &str) -> Option<Track> { self.episode(eid).map(|(p, e)| episode_track(p, e)) }

    /// Subscribe (or refresh an existing subscription with the same feed). Returns the podcast id and how many episodes are new.
    pub fn subscribe(&mut self, feed_url: &str, feed: Feed) -> (String, usize) {
        let id = podcast_id(feed_url);
        if !self.lib.podcasts.iter().any(|p| p.id == id || p.feed == feed_url) {
            let now = now_ms();
            self.lib.podcasts.push(Podcast { id: id.clone(), feed: feed_url.trim().to_string(), added_at: now, seen_at: now, ..Default::default() });
        }
        let id = self.lib.podcasts.iter().find(|p| p.id == id || p.feed == feed_url).map(|p| p.id.clone()).unwrap_or(id);
        let n = self.merge_feed(&id, feed);
        (id, n)
    }

    /// New feed contents → the podcast: episodes keep their position, played mark and download.
    /// Episodes that left the feed stay (some feeds only list the latest ones). Returns how many are new.
    pub fn merge_feed(&mut self, id: &str, feed: Feed) -> usize {
        let Some(p) = self.lib.podcasts.iter_mut().find(|p| p.id == id) else { return 0 };
        if !feed.title.is_empty() { p.title = feed.title; }
        if !feed.author.is_empty() { p.author = feed.author; }
        if feed.cover.is_some() { p.cover = feed.cover; }
        if !feed.description.is_empty() { p.description = feed.description; }
        if let Some(to) = feed.moved_to { p.feed = to; }
        p.checked_at = now_ms();
        let mut new = 0;
        let fresh = p.episodes.is_empty();
        for mut e in feed.episodes {
            match p.episodes.iter_mut().find(|x| x.id == e.id) {
                Some(old) => { old.title = e.title; old.url = e.url; old.summary = e.summary; if e.published > 0 { old.published = e.published; } if e.duration > 0.0 { old.duration = e.duration; } }
                None => {
                    if !fresh { new += 1; }
                    e.played = false;
                    p.episodes.push(e);
                }
            }
        }
        p.episodes.sort_by(|a, b| b.published.cmp(&a.published));
        p.episodes.truncate(5000);
        self.save();
        new
    }

    /// The feed couldn't be checked: don't try again until the next period.
    pub fn podcast_checked(&mut self, id: &str) {
        if let Some(p) = self.lib.podcasts.iter_mut().find(|p| p.id == id) { p.checked_at = now_ms(); }
        self.save();
    }

    /// Unsubscribe. Returns the podcast (its downloaded files are for the caller to delete).
    pub fn unsubscribe(&mut self, id: &str) -> Option<Podcast> {
        let i = self.lib.podcasts.iter().position(|p| p.id == id)?;
        let p = self.lib.podcasts.remove(i);
        self.save();
        Some(p)
    }

    pub fn podcast_seen(&mut self, id: &str) {
        if let Some(p) = self.lib.podcasts.iter_mut().find(|p| p.id == id) { p.seen_at = now_ms(); }
        self.save();
    }

    /// Remember where an episode stopped; near the end it becomes played (and starts over next time).
    /// `save` — write the library now (otherwise it's written with the next change).
    pub fn set_episode_pos(&mut self, eid: &str, pos: f64, dur: f64, save: bool) -> bool {
        let Some(e) = self.episode_mut(eid) else { return false };
        if dur > 0.0 && e.duration <= 0.0 { e.duration = dur; }
        let ended = near_end(pos, dur);
        if ended { e.played = true; e.position = 0.0; } else if pos > 0.0 { e.position = pos; }
        if save || ended { self.save(); }
        ended
    }

    pub fn mark_played(&mut self, eids: &[String], played: bool) {
        for id in eids { if let Some(e) = self.episode_mut(id) { e.played = played; e.position = 0.0; } }
        self.save();
    }

    pub fn set_episode_file(&mut self, eid: &str, file: Option<String>) {
        if let Some(e) = self.episode_mut(eid) { e.file = file; }
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
  <channel>
    <title>Tea &amp; Code</title>
    <description><![CDATA[<p>A show about <b>tea</b> and code.</p>]]></description>
    <image><url>https://ex.com/small.jpg</url><title>Image title</title></image>
    <itunes:author>Ann</itunes:author>
    <itunes:image href="https://ex.com/cover.jpg"/>
    <itunes:new-feed-url>https://new.ex.com/feed</itunes:new-feed-url>
    <item>
      <title>Episode 1: Hello</title>
      <guid isPermaLink="false">ep-1</guid>
      <pubDate>Mon, 01 Jan 2024 08:00:00 GMT</pubDate>
      <itunes:duration>1:02:03</itunes:duration>
      <enclosure url="https://ex.com/1.mp3?a=1&amp;b=2" length="100" type="audio/mpeg"/>
      <description>First &lt;i&gt;one&lt;/i&gt;</description>
    </item>
    <item>
      <title><![CDATA[Episode 2 — "Ünïcode"]]></title>
      <pubDate>Tue, 2 Jan 2024 10:00:00 +0200</pubDate>
      <itunes:duration>754</itunes:duration>
      <enclosure type="audio/mpeg" url='https://ex.com/2.mp3'/>
    </item>
    <item><title>No audio</title></item>
  </channel>
</rss>"#;

    #[test]
    fn parses_rss() {
        let f = parse_feed("pc_x", FEED).unwrap();
        assert_eq!(f.title, "Tea & Code");
        assert_eq!(f.author, "Ann");
        assert_eq!(f.cover.as_deref(), Some("https://ex.com/cover.jpg"));
        assert_eq!(f.description, "A show about tea and code.");
        assert_eq!(f.moved_to.as_deref(), Some("https://new.ex.com/feed"));
        assert_eq!(f.episodes.len(), 2);
        // newest first
        assert_eq!(f.episodes[0].title, "Episode 2 — \"Ünïcode\"");
        assert_eq!(f.episodes[0].url, "https://ex.com/2.mp3");
        assert_eq!(f.episodes[0].duration, 754.0);
        assert_eq!(f.episodes[0].published, 1_704_182_400_000); // 2024-01-02 08:00 UTC
        assert_eq!(f.episodes[1].url, "https://ex.com/1.mp3?a=1&b=2");
        assert_eq!(f.episodes[1].duration, 3723.0);
        assert_eq!(f.episodes[1].published, 1_704_096_000_000);
        assert_eq!(f.episodes[1].summary, "First one");
        // ids are stable: from the guid, or the link without one
        assert_eq!(parse_feed("pc_x", FEED).unwrap().episodes[1].id, f.episodes[1].id);
        assert_ne!(f.episodes[0].id, f.episodes[1].id);
        assert!(parse_feed("pc_x", "<html>nope</html>").is_err());
    }

    #[test]
    fn dates_and_durations() {
        assert_eq!(parse_date("Thu, 01 Jan 1970 00:00:01 GMT"), Some(1000));
        assert_eq!(parse_date("Wed, 9 Dec 2026 10:45:00 +0000"), parse_date("2026-12-09T10:45:00Z"));
        assert_eq!(parse_date("Wed, 9 Dec 2026 02:45:00 PST"), parse_date("2026-12-09T10:45:00Z"));
        assert_eq!(parse_date("2026-12-09T12:45:00+02:00"), parse_date("2026-12-09T10:45:00Z"));
        assert_eq!(parse_date("9 Dec 26 10:45 GMT"), parse_date("2026-12-09T10:45:00Z"));
        assert_eq!(parse_date("someday"), None);
        assert_eq!(parse_duration("45:10"), Some(2710.0));
        assert_eq!(parse_duration("3600.5"), Some(3600.5));
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("1:2:3:4"), None);
    }

    #[test]
    fn itunes_search() {
        let r = parse_search(r#"{"resultCount":2,"results":[{"collectionName":"Show","artistName":"Ann","feedUrl":"https://ex.com/feed","artworkUrl600":"https://ex.com/a.jpg","primaryGenreName":"Tech","trackCount":12},{"collectionName":"No feed"}]}"#).unwrap();
        assert_eq!(r, vec![Found { title: "Show".into(), author: "Ann".into(), feed: "https://ex.com/feed".into(), cover: Some("https://ex.com/a.jpg".into()), genre: "Tech".into(), count: 12 }]);
    }

    #[test]
    fn subscribe_merge_progress() {
        let mut s = crate::store::Store::open(&std::env::temp_dir().join(format!("wavy-pod-{}", std::process::id())).tap_dir());
        let f = parse_feed(&podcast_id("https://ex.com/feed"), FEED).unwrap();
        let (id, new) = s.subscribe("https://ex.com/feed", f.clone());
        assert_eq!(new, 0, "the first fetch isn't 'new'");
        let p = s.podcast(&id).unwrap();
        assert_eq!((p.title.as_str(), p.episodes.len(), p.feed.as_str()), ("Tea & Code", 2, "https://new.ex.com/feed"));
        let eid = p.episodes[1].id.clone();
        // the episode plays as a "podcast" track and keeps its position
        let t = s.episode_track(&eid).unwrap();
        assert_eq!((t.kind.as_str(), t.artist.as_str(), t.url.as_deref()), ("podcast", "Tea & Code", Some("https://ex.com/1.mp3?a=1&b=2")));
        assert!(!s.set_episode_pos(&eid, 600.0, 3723.0, false));
        assert_eq!(s.episode(&eid).unwrap().1.position, 600.0);
        // a refresh with one more episode: the position stays, one new
        let mut f2 = f.clone();
        f2.episodes.insert(0, Episode { id: "pod_new".into(), title: "Episode 3".into(), url: "https://ex.com/3.mp3".into(), published: now_ms() + 1000, ..Default::default() });
        assert_eq!(s.merge_feed(&id, f2), 1);
        assert_eq!(s.podcast(&id).unwrap().new_count(), 1);
        assert_eq!(s.episode(&eid).unwrap().1.position, 600.0);
        assert_eq!(s.podcast(&id).unwrap().episodes[0].id, "pod_new");
        // near the end — played, starts over next time
        assert!(s.set_episode_pos(&eid, 3700.0, 3723.0, false));
        let e = s.episode(&eid).unwrap().1;
        assert!(e.played && e.position == 0.0);
        s.mark_played(&["pod_new".to_string()], true);
        assert_eq!(s.podcast(&id).unwrap().new_count(), 0);
        // podcast episodes aren't library tracks (no Recap, smart playlists, albums)
        assert!(s.lib.tracks.is_empty() && s.library_ids().is_empty());
        assert!(s.unsubscribe(&id).is_some() && s.lib.podcasts.is_empty());
        // an old library without podcasts still loads
        let lib: crate::store::Library = serde_json::from_str(r#"{"tracks":{}}"#).unwrap();
        assert!(lib.podcasts.is_empty() && lib.settings.podcasts.check_hours == 6);
    }

    trait TapDir { fn tap_dir(self) -> Self; }
    impl TapDir for std::path::PathBuf { fn tap_dir(self) -> Self { let _ = std::fs::remove_dir_all(&self); let _ = std::fs::create_dir_all(&self); self } }
}
