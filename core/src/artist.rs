//! Artist pages: an artist's top songs, albums, singles and similar artists from YouTube Music
//! (no account needed). The desktop's page is native/src/artist.rs; followed artists live in
//! `Library::followed` (store.rs).
use crate::recs::{best, main_artist, Card, CardKind};
use crate::youtube::{rt, ytm_track, YouTube};
use crate::Track;
use serde::{Deserialize, Serialize};

/// An artist in a list (search result, "Fans also like", a followed artist).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ArtistRef {
    /// YouTube Music channel id ("UC…")
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
}

/// Everything an artist page shows.
#[derive(Clone, Debug, Default)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub about: String,
    pub subscribers: Option<u64>,
    /// the wide header picture (or the avatar)
    pub image: Option<String>,
    pub top: Vec<Track>,
    /// albums and EPs, newest first
    pub albums: Vec<Card>,
    /// singles, newest first
    pub singles: Vec<Card>,
    pub similar: Vec<ArtistRef>,
    /// the artist's radio (a YouTube Music playlist id)
    pub radio: Option<String>,
}

/// "1.2M" / "12K" for subscriber counts.
pub fn short_count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.0}K", n as f64 / 1e3),
        _ => { let m = n as f64 / 1e6; if m < 10.0 { format!("{m:.1}M") } else { format!("{m:.0}M") } }
    }
}

/// Is this search result the artist we asked for? Names are compared without case and punctuation.
pub fn same_name(a: &str, b: &str) -> bool {
    let k = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    !k(a).is_empty() && k(a) == k(b)
}

/// Is `name` one of the artists of a track's artist field ("A, B feat. C", "A & B", "A x B")?
pub fn by_artist(field: &str, name: &str) -> bool {
    same_name(field, name) || credits(field).iter().any(|p| same_name(p, name))
}

/// The parts of an artist field, lowercased ("A, B feat. C" → a, b, c).
fn credits(field: &str) -> Vec<String> {
    let lower = field.to_lowercase();
    let mut parts = vec![lower.as_str()];
    for sep in [",", "&", " feat.", " feat ", " ft.", " ft ", " x ", " и ", " with ", " vs. ", " / ", ";"] {
        parts = parts.into_iter().flat_map(|p| p.split(sep)).collect();
    }
    parts.into_iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

/// Artists of the library by number of tracks (anime episodes, radio and podcasts aside): (name as written
/// most often, track ids). Biggest first. A song counts for its main artist, and also for a featured one
/// ("A feat. B", "A, B") who is the main artist of another song: that way "Simon & Garfunkel" doesn't
/// add a "Garfunkel" artist, but a guest you also have songs of does get the duet.
pub fn library_artists(lib: &crate::store::Library) -> Vec<(String, Vec<String>)> {
    let mut by: std::collections::HashMap<String, (std::collections::HashMap<String, usize>, Vec<String>)> = Default::default();
    let key_of = |s: &str| -> String { s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() };
    let tracks: Vec<&crate::Track> = lib.tracks.values().filter(|t| t.is_music() && t.kind != "radio" && t.kind != "podcast").collect();
    let mut mains: Vec<String> = vec![];
    for t in &tracks {
        let name = lookup_name(&t.artist);
        let key = key_of(&name);
        if key.is_empty() || key == "youtube" || key == "unknownartist" || key == "неизвестныйисполнитель" { mains.push(String::new()); continue; }
        let e = by.entry(key.clone()).or_default();
        *e.0.entry(name).or_default() += 1;
        e.1.push(t.id.clone());
        mains.push(key);
    }
    for (t, main) in tracks.iter().zip(&mains) {
        let mut seen = vec![main.clone()];
        for p in credits(&t.artist) {
            let k = key_of(&p);
            if seen.contains(&k) { continue; }
            if let Some(e) = by.get_mut(&k) { e.1.push(t.id.clone()); }
            seen.push(k);
        }
    }
    let mut out: Vec<(String, Vec<String>)> = by.into_values().map(|(names, ids)| (names.into_iter().max_by_key(|(n, c)| (*c, std::cmp::Reverse(n.clone()))).map(|x| x.0).unwrap_or_default(), ids)).collect();
    out.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    out
}

/// Was a playlist uploaded by the artist (their channel or their VEVO channel)?
fn own_upload(channel: &str, artist: &str) -> bool {
    let c = channel.trim();
    same_name(c, artist) || c.strip_suffix("VEVO").is_some_and(|c| same_name(c, artist))
}

/// The artist to look up for a track's artist field: the main one ("A feat. B" → "A"), as written.
pub fn lookup_name(artist_field: &str) -> String {
    let main = main_artist(artist_field);
    // keep the original case: cut the field at the same length
    artist_field.char_indices().nth(main.chars().count()).map(|(i, _)| artist_field[..i].trim().to_string())
        .filter(|s| s.to_lowercase() == main).unwrap_or_else(|| artist_field.trim().to_string())
}

fn album_card(a: rustypipe::model::AlbumItem) -> Card {
    let kind = match a.album_type {
        rustypipe::model::AlbumType::Single => l!("Сингл", "Single"),
        rustypipe::model::AlbumType::Ep => "EP",
        _ => l!("Альбом", "Album"),
    };
    let subtitle = match a.year { Some(y) => format!("{kind} · {y}"), None => kind.to_string() };
    Card { kind: CardKind::Album, cover: best(&a.cover), id: a.id, title: a.name, subtitle }
}

/// The artists a radio item stands for (see `similar_from_radio`).
fn radio_artists(t: &rustypipe::model::TrackItem) -> Vec<ArtistRef> {
    if t.track_type == rustypipe::model::TrackType::Track {
        return t.artists.iter().map(|x| ArtistRef { id: x.id.clone().unwrap_or_default(), name: x.name.clone(), avatar: None }).collect();
    }
    let Some(name) = title_artist(&t.name) else { return Vec::new() };
    // the channel's id only when the channel is the artist (not a label or a lyrics channel)
    let id = t.artists.iter().find(|x| same_name(&x.name, &name)).and_then(|x| x.id.clone()).unwrap_or_default();
    vec![ArtistRef { id, name, avatar: None }]
}

/// The artist at the start of a video title: "Eric Prydz – Call On Me (Official Video)" → "Eric Prydz".
pub fn title_artist(title: &str) -> Option<String> {
    let (head, _) = [" - ", " – ", " — "].iter().filter_map(|s| title.split_once(s)).min_by_key(|(h, _)| h.len())?;
    if head.contains('|') || head.contains('•') || head.chars().count() > 40 { return None; }
    let n = lookup_name(head);
    (!n.is_empty()).then_some(n)
}

/// Artists met in a radio → "Fans also like": without the artist itself, merged by name, most frequent first.
fn rank_similar(found: Vec<ArtistRef>, id: &str, name: &str, n: usize) -> Vec<ArtistRef> {
    let mut count: Vec<(ArtistRef, usize)> = Vec::new();
    for x in found {
        if (!x.id.is_empty() && x.id == id) || same_name(&x.name, name) || x.name.trim().is_empty() { continue; }
        match count.iter_mut().find(|c| same_name(&c.0.name, &x.name)) {
            Some(c) => { c.1 += 1; if c.0.id.is_empty() { c.0.id = x.id; } }
            None => count.push((x, 1)),
        }
    }
    // stable: ties keep the radio's order
    count.sort_by_key(|c| std::cmp::Reverse(c.1));
    count.into_iter().take(n).map(|c| c.0).collect()
}

impl YouTube {
    /// Artists matching a search, best first.
    pub fn search_artists(&self, query: &str, limit: usize) -> Result<Vec<ArtistRef>, String> {
        let rp = self.rustypipe()?;
        let r = rt().block_on(rp.query().music_search_artists(query)).map_err(|e| format!("YouTube Music: {e}"))?;
        Ok(r.items.items.into_iter().take(limit).map(|a| ArtistRef { avatar: best(&a.avatar), id: a.id, name: a.name }).collect())
    }

    /// The YouTube Music artist for a name from a track's tags: an exact name match among the first
    /// results, otherwise the first result.
    pub fn find_artist(&self, name: &str) -> Result<ArtistRef, String> {
        let name = lookup_name(name);
        let list = self.search_artists(&name, 5)?;
        list.iter().find(|a| same_name(&a.name, &name)).or(list.first()).cloned()
            .ok_or_else(|| lf!("«{}» нет на YouTube Music", "“{}” isn't on YouTube Music", name))
    }

    /// An artist page. `all_albums` also loads the full discography (one more request).
    /// Without an account YouTube Music's artist page often lacks albums and "Fans also like",
    /// so those come from the discography request, an album search and the radio of the top song.
    pub fn artist(&self, id: &str, all_albums: bool) -> Result<Artist, String> {
        let rp = self.rustypipe()?;
        let a = rt().block_on(rp.query().music_artist(id, all_albums)).map_err(|e| format!("YouTube Music: {e}"))?;
        let image = best(&a.header_image);
        let mut list = a.albums;
        if list.is_empty() {
            list = rt().block_on(rp.query().music_artist_albums(id, None, None)).unwrap_or_default();
        }
        if list.is_empty() {
            // album search, only this artist's
            if let Ok(r) = rt().block_on(rp.query().music_search_albums(&a.name)) {
                // (one artist can have several channels: match the id or the exact name)
                list = r.items.items.into_iter().filter(|x| x.artist_id.as_deref() == Some(id) || x.artists.iter().any(|y| y.id.as_deref() == Some(id) || same_name(&y.name, &a.name))).collect();
            }
        }
        let mut albums_cards = Vec::new();
        if list.is_empty() {
            // no YouTube Music albums (it happens without an account): the artist's own "full album" playlists
            if let Ok(cards) = self.search_albums(&format!("{} album", a.name), 20) {
                albums_cards = cards.into_iter().filter(|c| c.kind == CardKind::Playlist && own_upload(&c.subtitle, &a.name)).collect();
            }
        }
        let (mut singles, mut albums): (Vec<_>, Vec<_>) = list.into_iter().partition(|x| x.album_type == rustypipe::model::AlbumType::Single);
        // newest first (no year — last)
        singles.sort_by_key(|x| std::cmp::Reverse(x.year.unwrap_or(0)));
        albums.sort_by_key(|x| std::cmp::Reverse(x.year.unwrap_or(0)));
        let top: Vec<Track> = a.tracks.into_iter().map(ytm_track).collect();
        let mut similar: Vec<ArtistRef> = a.similar_artists.into_iter().map(|s| ArtistRef { avatar: best(&s.avatar), id: s.id, name: s.name }).collect();
        if similar.is_empty() {
            if let Some(v) = top.first().and_then(|t| t.video_id.clone()) { similar = self.similar_from_radio(id, &a.name, &v); }
        }
        Ok(Artist {
            id: a.id, name: a.name, about: a.description.unwrap_or_default(), subscribers: a.subscriber_count, image, top,
            albums: albums.into_iter().map(album_card).chain(albums_cards).collect(),
            singles: singles.into_iter().map(album_card).collect(),
            similar, radio: a.radio_id,
        })
    }

    /// "Fans also like" from the radio of a song: the other artists in it, most frequent first.
    /// Songs name their artists; music videos are named from their title ("Artist - Song"), since a
    /// video's channel is often a label. An artist without a channel id is looked up by name when opened.
    fn similar_from_radio(&self, id: &str, name: &str, video_id: &str) -> Vec<ArtistRef> {
        let Ok(rp) = self.rustypipe() else { return Vec::new() };
        let Ok(r) = rt().block_on(rp.query().music_radio_track(video_id)) else { return Vec::new() };
        let found = r.items.into_iter().flat_map(|t| radio_artists(&t)).collect::<Vec<_>>();
        rank_similar(found, id, name, 12)
    }

    /// The artist's radio: their own songs mixed with similar ones. The artist radio playlist when
    /// YouTube Music gives one, else the radio of their top song.
    pub fn artist_radio(&self, artist: &Artist) -> Result<Vec<Track>, String> {
        let rp = self.rustypipe()?;
        if let Some(r) = &artist.radio {
            if let Ok(p) = rt().block_on(rp.query().music_playlist(r)) {
                if !p.tracks.items.is_empty() { return Ok(p.tracks.items.into_iter().map(ytm_track).collect()); }
            }
        }
        let v = artist.top.first().and_then(|t| t.video_id.clone()).ok_or_else(|| l!("у исполнителя нет песен", "the artist has no songs").to_string())?;
        let r = rt().block_on(rp.query().music_radio_track(&v)).map_err(|e| format!("YouTube Music: {e}"))?;
        Ok(r.items.into_iter().map(ytm_track).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artists_of_the_library() {
        let mut lib = crate::store::Library::default();
        let t = |id: &str, artist: &str| crate::Track { id: id.into(), kind: "local".into(), path: None, video_id: None, url: None, title: id.into(), artist: artist.into(),
            album: String::new(), duration: 0.0, cover: None, added_at: 0, video: false, anime: None, episode: None, offset: 0.0, genre: String::new(), year: 0, book: false };
        for x in [t("1", "Daft Punk"), t("2", "daft punk, Pharrell Williams"), t("3", "Daft Punk"), t("4", "Radiohead"), t("5", "YouTube"), t("6", ""),
            t("7", "Pharrell Williams"), t("8", "Simon & Garfunkel"), t("9", "Radiohead feat. Daft Punk")] { lib.tracks.insert(x.id.clone(), x); }
        let a = library_artists(&lib);
        let names: Vec<&str> = a.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(names, ["Daft Punk", "Pharrell Williams", "Radiohead", "Simon"]);
        // the duet counts for both, the featured song too
        assert_eq!(a[0].1.len(), 4);
        assert_eq!(a[1].1.len(), 2);
    }

    #[test]
    fn names() {
        assert_eq!(lookup_name("Daft Punk, Pharrell Williams"), "Daft Punk");
        assert_eq!(lookup_name("Eminem feat. Rihanna"), "Eminem");
        assert_eq!(lookup_name("  Radiohead "), "Radiohead");
        assert!(same_name("AC/DC", "acdc"));
        assert!(!same_name("", ""));
        assert!(by_artist("Daft Punk, Pharrell Williams", "pharrell williams") && by_artist("Eminem feat. Rihanna", "Rihanna") && by_artist("AC/DC", "acdc"));
        assert!(!by_artist("Eminem", "Em") && !by_artist("Simon & Garfunkel", "Simon Garfunkel x"));
        assert!(own_channel("Kenshi Yonezu  米津玄師", "Kenshi Yonezu") && own_channel("Daft Punk - Topic", "Daft Punk") && own_channel("DaftPunkVEVO", "Daft Punk"));
        assert!(!own_channel("Dafunk Lounge", "Daft Punk") && !own_channel("Nicholas Dark TV", "Kenshi Yonezu") && !own_channel("Linkin Park Fans", "Linkin Park x"));
        assert!(own_upload("DaftPunkVEVO", "Daft Punk") && own_upload("Daft Punk", "Daft Punk") && !own_upload("misterepicpants", "Daft Punk"));
        assert_eq!(title_artist("Eric Prydz – Call On Me (Official Video) | Ministry of Sound").as_deref(), Some("Eric Prydz"));
        assert_eq!(title_artist("David Guetta Feat. Kid Cudi - Memories (Official Video)").as_deref(), Some("David Guetta"));
        assert_eq!(title_artist("DECADE OF POP • 100 Song Mashup | DJ Earworm - x"), None);
        assert_eq!(title_artist("Creep"), None);
        let r = |id: &str, n: &str| ArtistRef { id: id.into(), name: n.into(), avatar: None };
        let ranked = rank_similar(vec![r("", "Gorillaz"), r("me", "Daft Punk"), r("", "daft punk"), r("g", "GORILLAZ"), r("", "Stardust")], "me", "Daft Punk", 5);
        assert_eq!(ranked, vec![r("g", "Gorillaz"), r("", "Stardust")]);
        assert_eq!(short_count(950), "950");
        assert_eq!(short_count(12_400), "12K");
        assert_eq!(short_count(2_340_000), "2.3M");
        assert_eq!(short_count(23_400_000), "23M");
    }
}

/// Is a YouTube channel the artist's own? "Daft Punk", "DaftPunkVEVO", "Daft Punk - Topic",
/// "Kenshi Yonezu  米津玄師" (the name and its native spelling).
pub fn own_channel(channel: &str, artist: &str) -> bool {
    let c = channel.trim();
    let c = c.strip_suffix(" - Topic").unwrap_or(c);
    if own_upload(c, artist) { return true; }
    let key = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let (c, a) = (key(c), key(artist));
    !a.is_empty() && (c.starts_with(&format!("{a} ")) || c.ends_with(&format!(" {a}")))
}

impl YouTube {
    /// An artist's uploads of the last `days` days, newest first: (published, ms; track). Found through a
    /// YouTube search sorted by date and kept to the artist's own channels (an artist's channel page
    /// lists no videos without an account). Shorts and live streams are left out.
    pub fn new_uploads(&self, a: &ArtistRef, days: u64) -> Result<Vec<(u64, Track)>, String> {
        use rustypipe::param::search_filter::{ItemType, Order, SearchFilter, UploadDate};
        let rp = self.rustypipe()?;
        let f = SearchFilter::new().sort(Order::Date).date(if days <= 31 { UploadDate::Month } else { UploadDate::Year }).item_type(ItemType::Video);
        let r = rt().block_on(rp.query().search_filter::<rustypipe::model::VideoItem, _>(&a.name, &f)).map_err(|e| format!("YouTube: {e}"))?;
        let since = crate::now_ms().saturating_sub(days * 86_400_000);
        let mut v: Vec<(u64, Track)> = r.items.items.into_iter().filter_map(|v| {
            if v.is_short || v.is_live || v.is_upcoming { return None; }
            let ch = v.channel.as_ref()?;
            if !(own_channel(&ch.name, &a.name) || (!a.id.is_empty() && ch.id == a.id)) { return None; }
            let at = v.publish_date.map(|d| (d.unix_timestamp().max(0) as u64) * 1000)?;
            if at < since { return None; }
            let t = Track {
                id: format!("yt_{}", v.id), kind: "youtube".into(), path: None, url: Some(format!("https://music.youtube.com/watch?v={}", v.id)),
                cover: Some(format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", v.id)), title: v.name, artist: a.name.clone(), album: String::new(),
                duration: v.duration.unwrap_or(0) as f64, video_id: Some(v.id), added_at: crate::now_ms(), video: false, anime: None, episode: None, offset: 0.0, genre: String::new(), year: 0, book: false,
            };
            Some((at, t))
        }).collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.0));
        Ok(v)
    }

    /// "New from your artists": the newest uploads of up to `n` followed artists (starting at `offset`,
    /// so a refresh looks at others when there are many), at most 3 per artist, newest first.
    pub fn followed_new(&self, followed: &[ArtistRef], offset: usize, n: usize, days: u64) -> Vec<(u64, Track)> {
        let mut out = Vec::new();
        for i in 0..followed.len().min(n) {
            let a = &followed[(offset + i) % followed.len()];
            if let Ok(v) = self.new_uploads(a, days) { out.extend(v.into_iter().take(3)); }
        }
        out.sort_by_key(|x| std::cmp::Reverse(x.0));
        out
    }
}
