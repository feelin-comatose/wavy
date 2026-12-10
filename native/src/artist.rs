//! Artist pages (data: wavy_core::artist) and the "Artists" page: followed artists and the artists of
//! the library. An artist opens by YouTube Music channel id, or by name ("?Name") when only the name is
//! known (a track's tags): the page then shows the library's tracks at once and looks the artist up.
use super::*;
use wavy_core::artist::{by_artist, library_artists, short_count, Artist, ArtistRef};
use wavy_core::recs::Card;

/// Row slots (scroll positions in foryou.rs's rows) of an artist page.
const SLOT_ALBUMS: u32 = 200;
const SLOT_SINGLES: u32 = 201;
const SLOT_SIMILAR: u32 = 202;
const SLOT_FOLLOWED: u32 = 203;

#[derive(Default)]
pub struct ArtistPage {
    /// channel id, or "?" + name
    pub key: String,
    /// the name to show before the page loads
    pub name: String,
    pub avatar: Option<String>,
    /// None — loading
    pub data: Option<Result<Artist, String>>,
    /// the artist's tracks in the library
    pub local: Vec<String>,
    pub all_top: bool,
    pub about_open: bool,
    pub radio_busy: bool,
}

/// The key that opens an artist page for a name.
pub fn by_name(name: &str) -> String { format!("?{}", wavy_core::artist::lookup_name(name)) }

impl App {
    /// Open an artist page: "UC…" channel id or "?Name".
    pub(crate) fn artist_open(&mut self, key: String, ctx: &egui::Context) {
        let same = self.artist.key == key && matches!(self.artist.data, Some(Ok(_)));
        self.view = View::Artist(key.clone());
        self.show_video = false;
        if same { return; }
        let followed = self.store.lock().unwrap().lib.followed.iter().find(|f| f.id == key).cloned();
        let name = key.strip_prefix('?').map(String::from).or_else(|| followed.as_ref().map(|f| f.name.clone())).unwrap_or_default();
        self.artist = ArtistPage { key: key.clone(), name: name.clone(), avatar: followed.and_then(|f| f.avatar), ..Default::default() };
        self.artist_local();
        let (yt, tx, c) = (self.yt.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = match key.strip_prefix('?') {
                Some(n) => yt.find_artist(n).and_then(|a| yt.artist(&a.id, false).map(|mut x| { if x.image.is_none() { x.image = a.avatar; } x })),
                None => yt.artist(&key, false),
            };
            let _ = tx.send(Bg::Artist(key, r));
            c.request_repaint();
        });
    }

    /// Library tracks of the artist on the page (by the loaded name, or the name it was opened with).
    fn artist_local(&mut self) {
        let name = match &self.artist.data { Some(Ok(a)) => a.name.clone(), _ => self.artist.name.clone() };
        if name.is_empty() { self.artist.local.clear(); return; }
        let s = self.store.lock().unwrap();
        let mut v: Vec<&Track> = s.lib.tracks.values().filter(|t| t.anime.is_none() && t.kind != "radio" && by_artist(&t.artist, &name)).collect();
        // most played first, then newest
        v.sort_by_key(|t| (std::cmp::Reverse(s.lib.plays.get(&t.id).copied().unwrap_or(0)), std::cmp::Reverse(t.added_at)));
        self.artist.local = v.into_iter().map(|t| t.id.clone()).collect();
    }

    pub(crate) fn artist_loaded(&mut self, key: String, r: Result<Artist, String>) {
        if key != self.artist.key { return; }
        if let Err(e) = &r { wavy_core::log(&format!("исполнитель {key}: {e}")); }
        if let Ok(a) = &r {
            // tracks of the page can be played and queued like search results
            let cards: Vec<Card> = a.top.iter().cloned().map(Card::track).collect();
            self.foryou_pool(&cards);
            // a followed artist keeps a fresh name and picture
            let mut s = self.store.lock().unwrap();
            if let Some(f) = s.lib.followed.iter_mut().find(|f| f.id == a.id) {
                if f.name != a.name || (f.avatar.is_none() && a.image.is_some()) {
                    f.name = a.name.clone();
                    if f.avatar.is_none() { f.avatar = a.image.clone(); }
                    let _ = s.save();
                }
            }
        }
        self.artist.data = Some(r);
        self.artist_local();
    }

    pub(crate) fn follow(&mut self, a: ArtistRef, on: bool) {
        if a.id.is_empty() { return; }
        let mut s = self.store.lock().unwrap();
        s.lib.followed.retain(|f| f.id != a.id);
        if on { s.lib.followed.insert(0, a.clone()); }
        let _ = s.save();
        drop(s);
        // a new artist's current uploads aren't news: mark them as seen at the next check
        if on { self.releases_checked = Instant::now() - Duration::from_secs(6 * 3600 - 20); }
        self.toast(if on { lf!("Ты подписан на {}", "You follow {}", a.name) } else { lf!("Ты больше не подписан на {}", "You no longer follow {}", a.name) }, false);
    }

    /// Followed artists' recent uploads: announce the ones not seen before (the very first check only
    /// remembers them) and offer to play them.
    pub(crate) fn releases_found(&mut self, v: Vec<(u64, Track)>) {
        self.releases_busy = false;
        let mut s = self.store.lock().unwrap();
        let first = s.lib.releases_seen.is_empty();
        let fresh: Vec<Track> = v.into_iter().map(|x| x.1).filter(|t| t.video_id.as_ref().is_some_and(|id| !s.lib.releases_seen.contains(id))).collect();
        if fresh.is_empty() { return; }
        s.lib.releases_seen.extend(fresh.iter().filter_map(|t| t.video_id.clone()));
        let n = s.lib.releases_seen.len();
        if n > 500 { s.lib.releases_seen.drain(..n - 500); }
        let _ = s.save();
        drop(s);
        if first { return; }
        let cards: Vec<Card> = fresh.iter().cloned().map(Card::track).collect();
        self.foryou_pool(&cards);
        let msg = if fresh.len() == 1 { lf!("Новое у {}: {}", "New from {}: {}", fresh[0].artist, fresh[0].title) } else { lf!("Новое у твоих исполнителей: {} — смотри «Для тебя»", "New from your artists: {} — see “For you”", fresh.len()) };
        self.toast(msg, false);
        // the next visit to "For you" shows them
        self.foryou.at = None;
    }

    fn artist_avatar(&mut self, ui: &mut egui::Ui, url: Option<&str>, name: &str, size: f32) -> egui::Response {
        let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
        if !ui.is_rect_visible(r) { return resp; }
        match url.and_then(|u| self.thumbs.get(u, (size * 1.5) as u32)) {
            Some(t) => { egui::Image::new(&t).corner_radius(size / 2.0).paint_at(ui, r); }
            None => {
                ui.painter().circle_filled(r.center(), size / 2.0, th().bg3);
                let ch: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                ui.painter().text(r.center(), Align2::CENTER_CENTER, ch, FontId::new(size * 0.4, bold()), th().muted);
            }
        }
        resp
    }

    /// A row of round artist cards; a click opens the artist.
    pub(crate) fn artist_row(&mut self, ui: &mut egui::Ui, slot: u32, title: &str, list: &[ArtistRef], acts: &mut Vec<Act>) {
        if list.is_empty() { return; }
        ui.add_space(18.0);
        ui.label(RichText::new(title).size(19.0).family(bold()).color(th().text));
        ui.add_space(8.0);
        egui::ScrollArea::horizontal().id_salt(("artist-row", slot)).auto_shrink([false, true]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                for a in list {
                    ui.vertical(|ui| {
                        ui.set_width(130.0);
                        let resp = self.artist_avatar(ui, a.avatar.as_deref(), &a.name, 130.0);
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&a.name);
                        if resp.hovered() { ui.painter().circle_stroke(resp.rect.center(), 65.0, Stroke::new(2.0, th().text)); }
                        if resp.clicked() { acts.push(Act::Artist(if a.id.is_empty() { by_name(&a.name) } else { a.id.clone() })); }
                        ui.add_space(6.0);
                        ui.vertical_centered(|ui| { ui.label(RichText::new(ellipsize(&a.name, 126.0, 13.5)).family(semi()).color(th().text)); });
                    });
                }
            });
        });
    }

    /// Song rows: number, cover, title / album, length. A click plays the list from that song.
    pub(crate) fn artist_songs(&mut self, ui: &mut egui::Ui, tracks: &[Track], local: bool, acts: &mut Vec<Act>) {
        let pls: Vec<(String, String)> = self.store.lock().unwrap().lib.playlists.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
        let cur = self.current.as_ref().map(|t| t.id.clone());
        let ids: Vec<String> = tracks.iter().map(|t| t.id.clone()).collect();
        for (i, t) in tracks.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(860.0), 52.0), Sense::click());
            if !ui.is_rect_visible(r) { continue; }
            let playing = cur.as_deref() == Some(t.id.as_str());
            if resp.hovered() { ui.painter().rect_filled(r, 8, th().bg3); }
            let p = ui.painter();
            p.text(r.left_center() + Vec2::new(18.0, 0.0), Align2::CENTER_CENTER, if resp.hovered() { "\u{E3D0}".to_string() } else { (i + 1).to_string() }, FontId::proportional(13.0), if playing { th().accent } else { th().muted });
            let cr = Rect::from_min_size(r.min + Vec2::new(40.0, 6.0), Vec2::splat(40.0));
            match t.cover.as_deref().and_then(|u| self.thumbs.get(u, 80)) {
                Some(tex) => { egui::Image::new(&tex).corner_radius(6).paint_at(ui, cr); }
                None => { ui.painter().rect_filled(cr, 6, th().bg3); }
            }
            let w = r.width() - 160.0;
            ui.painter().text(r.min + Vec2::new(92.0, 9.0), Align2::LEFT_TOP, ellipsize(&t.title, w, 14.0), FontId::new(14.0, semi()), if playing { th().accent } else { th().text });
            let sub = if t.album.is_empty() { t.artist.clone() } else { format!("{} · {}", t.artist, t.album) };
            ui.painter().text(r.min + Vec2::new(92.0, 29.0), Align2::LEFT_TOP, ellipsize(&sub, w, 12.0), FontId::proportional(12.0), th().muted);
            if t.duration > 0.0 { ui.painter().text(r.right_center() - Vec2::new(12.0, 0.0), Align2::RIGHT_CENTER, fmt_time(t.duration), FontId::proportional(12.5), th().muted); }
            if resp.clicked() { acts.push(if local { Act::Play(ids.clone(), i, false) } else { Act::RecPlay(tracks.to_vec(), i, false) }); }
            let t2 = t.clone();
            let in_lib = local || self.store.lock().unwrap().lib.tracks.contains_key(&t.id);
            resp.context_menu(|ui| {
                if local { track_menu(ui, std::slice::from_ref(&t2.id), &t2, None, &pls, acts); return; }
                let one = vec![t2.id.clone()];
                if ui.button(l!("Играть далее", "Play next")).clicked() { acts.push(Act::PlayNext(one.clone())); ui.close(); }
                if ui.button(l!("Добавить в очередь", "Add to queue")).clicked() { acts.push(Act::Enqueue(one.clone())); ui.close(); }
                ui.separator();
                if ui.add_enabled(!in_lib, egui::Button::new(if in_lib { l!("Уже в библиотеке", "Already in library") } else { l!("+ В библиотеку", "+ To library") })).clicked() { acts.push(Act::AddTracks(vec![t2.clone()])); ui.close(); }
                ui.menu_button(l!("Добавить в плейлист", "Add to playlist"), |ui| {
                    if ui.button(l!("+ Новый плейлист…", "+ New playlist…")).clicked() { acts.push(Act::Modal(Modal::NewPlaylist { name: String::new(), ids: one.clone() })); ui.close(); }
                    if !pls.is_empty() { ui.separator(); }
                    for (id, name) in &pls { if ui.button(name).clicked() { acts.push(Act::AddTo(id.clone(), one.clone())); ui.close(); } }
                });
                if ui.button(l!("Радио по треку", "Track radio")).clicked() { acts.push(Act::Radio(t2.id.clone())); ui.close(); }
                if let Some(u) = &t2.url { if ui.button(l!("Открыть в браузере", "Open in browser")).clicked() { acts.push(Act::OpenUrl(u.clone())); ui.close(); } }
            });
        }
    }

    pub(crate) fn artist_page(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let data = self.artist.data.clone();
        let a = data.as_ref().and_then(|r| r.as_ref().ok());
        let name = a.map(|a| a.name.clone()).unwrap_or_else(|| self.artist.name.clone());
        let image = a.and_then(|a| a.image.clone()).or_else(|| self.artist.avatar.clone());
        let id = a.map(|a| a.id.clone()).unwrap_or_else(|| if self.artist.key.starts_with('?') { String::new() } else { self.artist.key.clone() });
        let following = !id.is_empty() && self.store.lock().unwrap().lib.followed.iter().any(|f| f.id == id);
        egui::ScrollArea::vertical().id_salt(("artist", self.artist.key.clone())).auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                self.artist_avatar(ui, image.as_deref(), &name, 150.0);
                ui.add_space(18.0);
                ui.vertical(|ui| {
                    ui.add_space(14.0);
                    ui.label(RichText::new(l!("ИСПОЛНИТЕЛЬ", "ARTIST")).size(11.0).color(th().muted));
                    ui.label(RichText::new(&name).size(38.0).family(bold()).color(th().text));
                    let mut info = Vec::new();
                    if let Some(n) = a.and_then(|a| a.subscribers) { info.push(lf!("{} подписчиков", "{} subscribers", short_count(n))); }
                    if !self.artist.local.is_empty() { info.push(lf!("{} в библиотеке", "{} in your library", self.artist.local.len())); }
                    if !info.is_empty() { ui.label(RichText::new(info.join(" · ")).color(th().muted)); }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let top: Vec<Track> = a.map(|a| a.top.clone()).unwrap_or_default();
                        if !top.is_empty() && pill(ui, l!("\u{E3D0}  Слушать", "\u{E3D0}  Play"), true).clicked() { acts.push(Act::RecPlay(top.clone(), 0, false)); }
                        else if top.is_empty() && !self.artist.local.is_empty() && pill(ui, l!("\u{E3D0}  Слушать", "\u{E3D0}  Play"), true).clicked() { acts.push(Act::Play(self.artist.local.clone(), 0, false)); }
                        if a.is_some() {
                            let lbl = if self.artist.radio_busy { l!("Собираю радио…", "Building the radio…") } else { l!("\u{E802}  Радио", "\u{E802}  Radio") };
                            if ui.add_enabled(!self.artist.radio_busy, pill_btn(lbl, false)).on_hover_text(l!("Песни исполнителя вперемешку с похожими", "The artist's songs mixed with similar ones")).clicked() { acts.push(Act::ArtistRadio); }
                        }
                        if !id.is_empty() {
                            let lbl = if following { l!("\u{E182}  Подписан", "\u{E182}  Following") } else { l!("+  Подписаться", "+  Follow") };
                            let hint = l!("Новые релизы подписок — на вкладке «Для тебя»", "New releases of the artists you follow show up in “For you”");
                            if pill(ui, lbl, false).on_hover_text(hint).clicked() { acts.push(Act::Follow(ArtistRef { id: id.clone(), name: name.clone(), avatar: image.clone() }, !following)); }
                            if ui.add(pill_btn(l!("Открыть в браузере", "Open in browser"), false)).clicked() { acts.push(Act::OpenUrl(format!("https://music.youtube.com/channel/{id}"))); }
                        }
                    });
                });
            });
            match &data {
                None => { ui.add_space(20.0); ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new(l!("Загружаю страницу исполнителя…", "Loading the artist page…")).color(th().muted)); }); }
                Some(Err(e)) => { ui.add_space(20.0); ui.label(RichText::new(lf!("Не удалось загрузить страницу с YouTube Music: {e}", "Couldn't load the page from YouTube Music: {e}")).color(th().muted)); }
                Some(Ok(_)) => {}
            }
            if let Some(a) = a {
                if !a.top.is_empty() {
                    ui.add_space(22.0);
                    ui.label(RichText::new(l!("Популярное", "Popular")).size(19.0).family(bold()).color(th().text));
                    ui.add_space(6.0);
                    let n = if self.artist.all_top { a.top.len() } else { a.top.len().min(5) };
                    let top = a.top[..n].to_vec();
                    self.artist_songs(ui, &top, false, acts);
                    if a.top.len() > 5 && ui.link(RichText::new(if self.artist.all_top { l!("Свернуть", "Show less") } else { l!("Показать ещё", "Show more") }).color(th().muted)).clicked() { self.artist.all_top = !self.artist.all_top; }
                }
            }
            if !self.artist.local.is_empty() {
                ui.add_space(22.0);
                ui.label(RichText::new(l!("В твоей библиотеке", "In your library")).size(19.0).family(bold()).color(th().text));
                ui.add_space(6.0);
                let tracks: Vec<Track> = self.artist.local.iter().take(50).filter_map(|i| self.track(i)).collect();
                self.artist_songs(ui, &tracks, true, acts);
            }
            if let Some(a) = a {
                let pls: Vec<(String, String)> = self.store.lock().unwrap().lib.playlists.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
                if !a.albums.is_empty() { self.rec_row(ui, SLOT_ALBUMS, l!("Альбомы", "Albums"), "", Some(&Ok(a.albums.clone())), false, &pls, acts); }
                if !a.singles.is_empty() { self.rec_row(ui, SLOT_SINGLES, l!("Синглы и EP", "Singles and EPs"), "", Some(&Ok(a.singles.clone())), false, &pls, acts); }
                let similar = a.similar.clone();
                self.artist_row(ui, SLOT_SIMILAR, l!("Похожие исполнители", "Fans also like"), &similar, acts);
                if !a.about.is_empty() {
                    ui.add_space(22.0);
                    ui.label(RichText::new(l!("Об исполнителе", "About")).size(19.0).family(bold()).color(th().text));
                    ui.add_space(6.0);
                    let long = a.about.chars().count() > 420;
                    let text: String = if long && !self.artist.about_open { a.about.chars().take(400).collect::<String>() + "…" } else { a.about.clone() };
                    ui.scope(|ui| { ui.set_max_width(760.0); ui.label(RichText::new(text).color(th().text)); });
                    if long && ui.link(RichText::new(if self.artist.about_open { l!("Свернуть", "Show less") } else { l!("Читать дальше", "Read more") }).color(th().muted)).clicked() { self.artist.about_open = !self.artist.about_open; }
                }
            }
            ui.add_space(30.0);
        });
    }

    /// "Artists": followed artists, then the library's artists by number of tracks.
    pub(crate) fn artists_page(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let (followed, list) = { let s = self.store.lock().unwrap(); (s.lib.followed.clone(), library_artists(&s.lib)) };
        ui.label(RichText::new(l!("КОЛЛЕКЦИЯ", "COLLECTION")).size(11.0).color(th().muted));
        ui.label(RichText::new(l!("Исполнители", "Artists")).size(34.0).family(bold()).color(th().text));
        ui.label(RichText::new(lf!("Подписки: {} · в библиотеке: {}", "Following: {} · in your library: {}", followed.len(), list.len())).color(th().muted));
        ui.add_space(12.0);
        let fr = ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(l!("\u{E30C} Найти исполнителя…", "\u{E30C} Find an artist…")).desired_width(360.0).margin(egui::Margin::symmetric(12, 8)));
        if std::mem::take(&mut self.focus_filter) { fr.request_focus(); }
        let q = self.filter.trim().to_lowercase();
        egui::ScrollArea::vertical().id_salt("artists").auto_shrink([false, false]).show(ui, |ui| {
            let followed: Vec<ArtistRef> = followed.into_iter().filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q)).collect();
            if followed.is_empty() && q.is_empty() {
                ui.add_space(14.0);
                ui.label(RichText::new(l!("Подпишись на исполнителя на его странице — его новинки появятся во вкладке «Для тебя».", "Follow an artist on their page, and their new releases show up in “For you”.")).color(th().muted));
            }
            self.artist_row(ui, SLOT_FOLLOWED, l!("Подписки", "Following"), &followed, acts);
            ui.add_space(22.0);
            ui.label(RichText::new(l!("В библиотеке", "In your library")).size(19.0).family(bold()).color(th().text));
            ui.add_space(8.0);
            let covers: HashMap<String, Option<String>> = {
                let s = self.store.lock().unwrap();
                list.iter().map(|(n, ids)| (n.clone(), ids.iter().filter_map(|i| s.lib.tracks.get(i)).find_map(|t| t.cover.clone()))).collect()
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(18.0, 14.0);
                for (n, ids) in list.iter().filter(|(n, _)| q.is_empty() || n.to_lowercase().contains(&q)) {
                    ui.vertical(|ui| {
                        ui.set_width(130.0);
                        let resp = self.artist_avatar(ui, covers.get(n).cloned().flatten().as_deref(), n, 130.0);
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.hovered() { ui.painter().circle_stroke(resp.rect.center(), 65.0, Stroke::new(2.0, th().text)); }
                        if resp.clicked() { acts.push(Act::Artist(by_name(n))); }
                        ui.add_space(6.0);
                        ui.vertical_centered(|ui| {
                            ui.label(RichText::new(ellipsize(n, 126.0, 13.5)).family(semi()).color(th().text));
                            ui.label(RichText::new(lf!("{} трек(ов)", "{} track(s)", ids.len())).size(12.0).color(th().muted));
                        });
                    });
                }
            });
            ui.add_space(30.0);
        });
    }
}
