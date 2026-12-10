//! "Podcasts" page: subscriptions (RSS by link or found through the iTunes search), each show's
//! episodes, playback with resume, played marks, periodic checks and downloads for offline
//! listening (data: wavy_core::podcast). Episodes play as tracks of kind "podcast" and never
//! count toward plays, Recap, smart playlists, "For you" or scrobbling.
use super::*;
use std::sync::atomic::{AtomicU8, Ordering};
use wavy_core::podcast::{self, Found};

#[derive(Default)]
pub(crate) struct Pods {
    query: String,
    searching: bool,
    results: Option<Result<Vec<Found>, String>>,
    /// feeds being subscribed to right now
    adding: HashSet<String>,
    /// podcasts being checked right now (ids), and whether a check of all of them runs
    refreshing: HashSet<String>,
    checking: bool,
    /// downloads for offline listening: episode id → percent (255 — failed)
    downloads: HashMap<String, Arc<AtomicU8>>,
    hide_played: bool,
    /// episode already marked played during this listen
    ended: Option<String>,
    /// "Unsubscribe" pressed once — press again to confirm
    confirm: Option<String>,
}

/// Why a feed is being fetched.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Why { Subscribe, Manual, Auto }

pub(crate) enum PodMsg {
    Search(Result<Vec<Found>, String>),
    Feed(String, Why, Result<podcast::Feed, String>),
    CheckDone,
    Downloaded(String, Result<PathBuf, String>),
}

pub(crate) enum PodAct {
    Search(String),
    Subscribe(String),
    Unsubscribe(String),
    /// check for new episodes now: one podcast, or all
    Refresh(Option<String>),
    Played(Vec<String>, bool),
    Download(String),
    DeleteDownload(String),
}

fn pod_dir() -> PathBuf { wavy_core::data_dir().join("podcasts") }

/// "12.11.2026 · 1:02:03"
fn meta(e: &podcast::Episode) -> String {
    let mut v = Vec::new();
    if e.published > 0 { v.push(fmt_date(e.published)); }
    if e.duration > 0.0 { v.push(fmt_time(e.duration)); }
    if e.played { v.push(l!("прослушано", "played").into()); }
    else if e.position > 0.0 {
        let left = if e.duration > e.position { lf!("осталось {}", "{} left", fmt_time(e.duration - e.position)) } else { lf!("остановился на {}", "stopped at {}", fmt_time(e.position)) };
        v.push(left);
    }
    v.join(" · ")
}

impl App {
    pub(crate) fn pod_apply(&mut self, a: PodAct, ctx: &egui::Context) {
        let (tx, c) = (self.tx.clone(), ctx.clone());
        let send = move |m: PodMsg| { let _ = tx.send(Bg::Pod(m)); c.request_repaint(); };
        match a {
            PodAct::Search(q) => {
                let q = q.trim().to_string();
                if q.is_empty() { return; }
                if q.starts_with("http") { return self.pod_apply(PodAct::Subscribe(q), ctx); }
                self.pods.searching = true;
                std::thread::spawn(move || send(PodMsg::Search(podcast::search(&q))));
            }
            PodAct::Subscribe(url) => {
                let url = url.trim().to_string();
                if let Some(p) = self.store.lock().unwrap().lib.podcasts.iter().find(|p| p.feed == url || p.id == podcast::podcast_id(&url)) {
                    self.view = View::Podcast(p.id.clone());
                    return;
                }
                if !self.pods.adding.insert(url.clone()) { return; }
                std::thread::spawn(move || { let r = podcast::fetch(&url); send(PodMsg::Feed(url, Why::Subscribe, r)) });
            }
            PodAct::Unsubscribe(id) => {
                let Some(p) = self.store.lock().unwrap().unsubscribe(&id) else { return };
                for e in &p.episodes { if let Some(f) = &e.file { let _ = std::fs::remove_file(f); } }
                if self.view == View::Podcast(id) { self.view = View::Podcasts; }
                self.toast(lf!("Подписка на «{}» отменена", "Unsubscribed from “{}”", p.title), false);
            }
            PodAct::Refresh(one) => {
                let feeds: Vec<(String, String)> = self.store.lock().unwrap().lib.podcasts.iter().filter(|p| one.as_ref().is_none_or(|id| *id == p.id)).map(|p| (p.id.clone(), p.feed.clone())).collect();
                if feeds.is_empty() || (one.is_none() && self.pods.checking) { return; }
                if one.is_none() { self.pods.checking = true; }
                self.pods.refreshing.extend(feeds.iter().map(|f| f.0.clone()));
                let all = one.is_none();
                std::thread::spawn(move || {
                    for (_, feed) in feeds { let r = podcast::fetch(&feed); send(PodMsg::Feed(feed, Why::Manual, r)); }
                    if all { send(PodMsg::CheckDone); }
                });
            }
            PodAct::Played(ids, on) => {
                self.store.lock().unwrap().mark_played(&ids, on);
                // the playing episode was just marked: don't mark it again right away
                if on { if let Some(c) = self.current.as_ref().filter(|c| ids.contains(&c.id)) { self.pods.ended = Some(c.id.clone()); } }
            }
            PodAct::Download(eid) => {
                let Some(url) = self.store.lock().unwrap().episode(&eid).map(|(_, e)| e.url.clone()) else { return };
                if self.pods.downloads.contains_key(&eid) { return; }
                let pct = Arc::new(AtomicU8::new(0));
                self.pods.downloads.insert(eid.clone(), pct.clone());
                std::thread::spawn(move || { let r = download(&url, &eid, &pct); send(PodMsg::Downloaded(eid, r)) });
            }
            PodAct::DeleteDownload(eid) => {
                let file = self.store.lock().unwrap().episode(&eid).and_then(|(_, e)| e.file.clone());
                if self.current.as_ref().is_some_and(|c| c.id == eid) && self.audio.is_playing() {
                    return self.toast(l!("Эпизод сейчас играет — удалю, когда он закончится", "The episode is playing — delete it once it ends"), true);
                }
                if let Some(f) = file { let _ = std::fs::remove_file(f); }
                self.store.lock().unwrap().set_episode_file(&eid, None);
            }
        }
    }

    pub(crate) fn pod_msg(&mut self, m: PodMsg) {
        match m {
            PodMsg::Search(r) => { self.pods.searching = false; self.pods.results = Some(r); }
            PodMsg::Feed(url, why, r) => {
                self.pods.adding.remove(&url);
                let id = { let s = self.store.lock().unwrap(); s.lib.podcasts.iter().find(|p| p.feed == url).map(|p| p.id.clone()) };
                if let Some(id) = &id { self.pods.refreshing.remove(id); }
                match (r, why) {
                    (Ok(f), Why::Subscribe) => {
                        let (id, _) = self.store.lock().unwrap().subscribe(&url, f);
                        let title = self.store.lock().unwrap().podcast(&id).map(|p| p.title.clone()).unwrap_or_default();
                        self.toast(lf!("Подписка на «{title}» оформлена", "Subscribed to “{title}”"), false);
                        if self.view == View::Podcasts { self.view = View::Podcast(id); }
                    }
                    (Ok(f), _) => {
                        let Some(id) = id else { return };
                        let n = self.store.lock().unwrap().merge_feed(&id, f);
                        let title = self.store.lock().unwrap().podcast(&id).map(|p| p.title.clone()).unwrap_or_default();
                        if n > 0 { self.toast(lf!("Новые эпизоды «{title}»: {n}", "New episodes of “{title}”: {n}"), false); }
                        else if why == Why::Manual && !self.pods.checking { self.toast(lf!("«{title}»: новых эпизодов нет", "“{title}”: no new episodes"), false); }
                    }
                    (Err(e), Why::Subscribe) => self.toast(lf!("Не получилось подписаться: {e}", "Couldn't subscribe: {e}"), true),
                    (Err(e), why) => {
                        wavy_core::log(&format!("подкаст {url}: {e}"));
                        if let Some(id) = id { self.store.lock().unwrap().podcast_checked(&id); }
                        if why == Why::Manual { self.toast(e, true); }
                    }
                }
            }
            PodMsg::CheckDone => self.pods.checking = false,
            PodMsg::Downloaded(eid, r) => {
                self.pods.downloads.remove(&eid);
                match r {
                    Ok(p) => self.store.lock().unwrap().set_episode_file(&eid, Some(p.to_string_lossy().into_owned())),
                    Err(e) => self.toast(lf!("Эпизод не скачался: {e}", "The episode didn't download: {e}"), true),
                }
            }
        }
    }

    /// Unplayed episodes newer than the last visit, over all podcasts (the sidebar count).
    pub(crate) fn pod_new_count(&self) -> usize { self.store.lock().unwrap().lib.podcasts.iter().map(|p| p.new_count()).sum() }

    /// Remember where the playing episode is (called with the session save and before another track loads).
    pub(crate) fn pod_save(&mut self) {
        let Some(t) = self.current.as_ref().filter(|t| t.kind == "podcast") else { return };
        let pos = self.resume.as_ref().filter(|r| r.0 == t.id).map(|r| r.1).unwrap_or_else(|| self.audio.position());
        if pos <= 0.0 { return; }
        let dur = if self.audio.duration > 0.0 { self.audio.duration } else { t.duration };
        self.store.lock().unwrap().set_episode_pos(&t.id, pos, dur, true);
    }

    /// A track is about to load: save the old episode's place, and continue the new one from where it stopped.
    pub(crate) fn pod_before_load(&mut self, next: &Track) {
        if !self.loading { self.pod_save(); }
        self.pods.ended = None;
        if next.kind != "podcast" || self.resume.as_ref().is_some_and(|r| r.0 == next.id) { return; }
        let at = self.store.lock().unwrap().episode(&next.id).filter(|(_, e)| !e.played && e.position > 5.0).map(|(_, e)| e.position);
        if let Some(pos) = at { self.resume = Some((next.id.clone(), (pos - 3.0).max(0.0), true)); }
    }

    /// Every frame (before the "track ended" handling): mark the playing episode played near its end; check feeds on schedule.
    pub(crate) fn podcast_tick(&mut self, ctx: &egui::Context) {
        if let Some(t) = self.current.clone().filter(|t| t.kind == "podcast" && self.pods.ended.as_deref() != Some(t.id.as_str())) {
            let dur = if self.audio.duration > 0.0 { self.audio.duration } else { t.duration };
            let pos = self.audio.position();
            // near the end; or it just ended and its length is unknown (a known length that ends early is a dropped download)
            if self.audio.loaded && (podcast::near_end(pos, dur) || (dur <= 0.0 && pos > 0.0 && self.audio.finished())) {
                self.store.lock().unwrap().set_episode_pos(&t.id, pos, if dur > 0.0 { dur } else { pos }, true);
                self.pods.ended = Some(t.id.clone());
            }
        }
        if !self.pods.downloads.is_empty() { ctx.request_repaint_after(Duration::from_millis(500)); }
        let hours = self.settings().podcasts.check_hours;
        if hours == 0 || self.pods.checking || self.started.elapsed() < Duration::from_secs(20) { return; }
        let period = hours as u64 * 3_600_000;
        let now = wavy_core::now_ms();
        let (due, next): (Vec<(String, String)>, Option<u64>) = {
            let s = self.store.lock().unwrap();
            let due = s.lib.podcasts.iter().filter(|p| now.saturating_sub(p.checked_at) >= period).map(|p| (p.id.clone(), p.feed.clone())).collect();
            (due, s.lib.podcasts.iter().map(|p| (p.checked_at + period).saturating_sub(now)).min())
        };
        if !due.is_empty() {
            self.pods.checking = true;
            let (tx, c) = (self.tx.clone(), ctx.clone());
            std::thread::Builder::new().name("podcasts".into()).spawn(move || {
                for (_, feed) in due {
                    let r = podcast::fetch(&feed);
                    let _ = tx.send(Bg::Pod(PodMsg::Feed(feed, Why::Auto, r)));
                    c.request_repaint();
                }
                let _ = tx.send(Bg::Pod(PodMsg::CheckDone));
                c.request_repaint();
            }).ok();
        } else if let Some(ms) = next {
            // an idle window doesn't redraw: wake up for the next check
            ctx.request_repaint_after(Duration::from_millis(ms.min(3_600_000) + 500));
        }
    }

    pub(crate) fn podcast_settings_ui(&self, ui: &mut egui::Ui, s: &wavy_core::store::Settings, acts: &mut Vec<Act>) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(l!("Проверять новые эпизоды:", "Check for new episodes:")).color(th().text));
            for (h, name) in [(0u32, l!("вручную", "by hand")), (1, l!("каждый час", "every hour")), (6, l!("каждые 6 ч", "every 6 h")), (24, l!("раз в день", "once a day"))] {
                if ui.selectable_label(s.podcasts.check_hours == h, name).clicked() { acts.push(Act::Settings(json!({"podcasts": {"checkHours": h}}))); }
            }
        });
        let n = self.store.lock().unwrap().lib.podcasts.len();
        ui.label(RichText::new(lf!("Подписок: {n}. Скачанные эпизоды лежат в {}", "Subscriptions: {n}. Downloaded episodes are in {}", pod_dir().display())).color(th().muted).size(12.0));
    }

    // ---------- pages ----------

    pub(crate) fn podcasts_page(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let pods = self.store.lock().unwrap().lib.podcasts.clone();
        ui.label(RichText::new(l!("СЛУШАТЬ", "LISTEN")).size(11.0).color(th().muted));
        ui.horizontal(|ui| {
            ui.label(RichText::new(l!("Подкасты", "Podcasts")).size(34.0).family(bold()).color(th().text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !pods.is_empty() {
                    let label = if self.pods.checking { l!("Проверяю…", "Checking…") } else { l!("\u{E094}  Проверить новые", "\u{E094}  Check for new") };
                    if ui.add_enabled(!self.pods.checking, pill_btn(label, false)).clicked() { acts.push(Act::Pod(PodAct::Refresh(None))); }
                }
            });
        });
        ui.label(RichText::new(if pods.is_empty() { l!("Найди подкаст по названию или вставь ссылку на RSS-ленту", "Find a podcast by name or paste an RSS feed link").to_string() } else { lf!("Подписок: {}", "{} subscription(s)", pods.len()) }).color(th().muted));
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.pods.query).hint_text(l!("\u{E30C} Найти подкаст… или вставь ссылку на RSS", "\u{E30C} Find a podcast… or paste an RSS link")).desired_width(420.0).margin(egui::Margin::symmetric(12, 8)));
            if std::mem::take(&mut self.focus_filter) { r.request_focus(); }
            let busy = self.pods.searching || !self.pods.adding.is_empty();
            let label = if self.pods.searching { l!("Ищу…", "Searching…") } else if !self.pods.adding.is_empty() { l!("Подписываюсь…", "Subscribing…") } else if self.pods.query.trim().starts_with("http") { l!("Подписаться", "Subscribe") } else { l!("Искать", "Search") };
            let go = ui.add_enabled(!busy, pill_btn(label, true)).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if go && !busy { acts.push(Act::Pod(PodAct::Search(self.pods.query.clone()))); }
        });
        ui.add_space(10.0);
        egui::ScrollArea::vertical().id_salt("podcasts").auto_shrink([false, false]).show(ui, |ui| {
            if let Some(res) = self.pods.results.clone() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(l!("Найдено", "Found")).size(15.0).family(semi()).color(th().text));
                    if ui.link(l!("скрыть", "hide")).clicked() { self.pods.results = None; }
                });
                match res {
                    Err(e) => { ui.label(RichText::new(e).color(BAD)); }
                    Ok(v) if v.is_empty() => { ui.label(RichText::new(l!("Ничего не нашлось — попробуй иначе или вставь ссылку на RSS", "Nothing found — try other words or paste an RSS link")).color(th().muted)); }
                    Ok(v) => for f in &v {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
                            match f.cover.as_ref().and_then(|c| self.thumbs.get(c, 80)) {
                                Some(t) => { egui::Image::new(&t).corner_radius(6).paint_at(ui, r); }
                                None => { ui.painter().rect_filled(r, 6, th().bg3); glyph(ui.painter(), r.center(), "\u{E326}", FontId::proportional(20.0), th().muted); }
                            }
                            ui.vertical(|ui| {
                                ui.set_width((ui.available_width() - 150.0).max(120.0));
                                ui.add(egui::Label::new(RichText::new(&f.title).color(th().text).family(semi())).truncate());
                                let sub = [f.author.clone(), f.genre.clone(), if f.count > 0 { lf!("{} эп.", "{} ep.", f.count) } else { String::new() }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
                                ui.add(egui::Label::new(RichText::new(sub).color(th().muted).size(12.0)).truncate());
                            });
                            let have = pods.iter().find(|p| p.feed == f.feed || p.id == podcast::podcast_id(&f.feed));
                            match have {
                                Some(p) => if pill(ui, l!("\u{E182}  Открыть", "\u{E182}  Open"), false).clicked() { acts.push(Act::View(View::Podcast(p.id.clone()))); },
                                None => {
                                    let busy = self.pods.adding.contains(&f.feed);
                                    if ui.add_enabled(!busy, pill_btn(if busy { l!("Подписываюсь…", "Subscribing…") } else { l!("Подписаться", "Subscribe") }, true)).clicked() { acts.push(Act::Pod(PodAct::Subscribe(f.feed.clone()))); }
                                }
                            }
                        });
                        ui.add_space(6.0);
                    },
                }
                ui.add_space(16.0);
            }
            if pods.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("\u{E326}").size(44.0).color(th().muted));
                    ui.label(RichText::new(l!("Пока нет подписок", "No subscriptions yet")).size(22.0).family(bold()).color(th().text));
                    ui.label(RichText::new(l!("Эпизоды играют прямо из ленты, Wavy помнит, где ты остановился, и сам проверяет новые.", "Episodes play straight from the feed; Wavy remembers where you stopped and checks for new ones by itself.")).color(th().muted));
                });
                return;
            }
            ui.label(RichText::new(l!("Мои подписки", "My subscriptions")).size(15.0).family(semi()).color(th().text));
            ui.add_space(8.0);
            let cw = 150.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(18.0, 18.0);
                for p in &pods {
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, cw + 48.0), Sense::click());
                    let cr = Rect::from_min_size(r.min, Vec2::splat(cw));
                    match p.cover.as_ref().and_then(|c| self.thumbs.get(c, 300)) {
                        Some(t) => { egui::Image::new(&t).corner_radius(10).paint_at(ui, cr); }
                        None => { ui.painter().rect_filled(cr, 10, th().bg3); glyph(ui.painter(), cr.center(), "\u{E326}", FontId::proportional(48.0), th().muted); }
                    }
                    if resp.hovered() { ui.painter().rect_stroke(cr, 10, Stroke::new(2.0, th().text), egui::StrokeKind::Outside); }
                    let n = p.new_count();
                    if n > 0 {
                        let b = Rect::from_min_size(cr.right_top() + Vec2::new(-34.0, 6.0), Vec2::new(28.0, 20.0));
                        ui.painter().rect_filled(b, 10, th().accent);
                        ui.painter().text(b.center(), Align2::CENTER_CENTER, n.min(99).to_string(), FontId::new(12.0, semi()), th().on_accent);
                    }
                    ui.painter().text(cr.left_bottom() + Vec2::new(0.0, 8.0), Align2::LEFT_TOP, ellipsize(&p.title, cw - 4.0, 13.5), FontId::new(13.5, semi()), th().text);
                    ui.painter().text(cr.left_bottom() + Vec2::new(0.0, 27.0), Align2::LEFT_TOP, ellipsize(&p.author, cw - 4.0, 12.0), FontId::proportional(12.0), th().muted);
                    if resp.clicked() { acts.push(Act::View(View::Podcast(p.id.clone()))); }
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand).context_menu(|ui| {
                        if ui.button(l!("Открыть", "Open")).clicked() { acts.push(Act::View(View::Podcast(p.id.clone()))); ui.close(); }
                        if ui.button(l!("Проверить новые", "Check for new")).clicked() { acts.push(Act::Pod(PodAct::Refresh(Some(p.id.clone())))); ui.close(); }
                        if ui.button(RichText::new(l!("Отписаться", "Unsubscribe")).color(BAD)).clicked() { acts.push(Act::Pod(PodAct::Unsubscribe(p.id.clone()))); ui.close(); }
                    });
                }
            });
            ui.add_space(20.0);
        });
    }

    pub(crate) fn podcast_page(&mut self, ui: &mut egui::Ui, id: &str, acts: &mut Vec<Act>) {
        let Some(p) = self.store.lock().unwrap().podcast(id).cloned() else { acts.push(Act::View(View::Podcasts)); return };
        // opening the page: what was new is now seen
        if p.new_count() > 0 { self.store.lock().unwrap().podcast_seen(id); }
        let cur = self.current.as_ref().map(|t| t.id.clone());
        let playing = self.audio.is_playing();
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(120.0), Sense::hover());
            match p.cover.as_ref().and_then(|c| self.thumbs.get(c, 240)) {
                Some(t) => { egui::Image::new(&t).corner_radius(12).paint_at(ui, r); }
                None => { ui.painter().rect_filled(r, 12, th().bg3); glyph(ui.painter(), r.center(), "\u{E326}", FontId::proportional(44.0), th().accent); }
            }
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.add_space(4.0);
                if ui.add(egui::Label::new(RichText::new(l!("\u{E138}  Подкасты", "\u{E138}  Podcasts")).size(11.0).color(th().muted)).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { acts.push(Act::View(View::Podcasts)); }
                ui.add(egui::Label::new(RichText::new(&p.title).size(30.0).family(bold()).color(th().text)).truncate());
                if !p.author.is_empty() { ui.label(RichText::new(&p.author).size(15.0).color(th().text)); }
                let unplayed = p.episodes.iter().filter(|e| !e.played).count();
                ui.label(RichText::new(lf!("{} эпизод(ов) · не прослушано {}", "{} episode(s) · {} unplayed", p.episodes.len(), unplayed)).color(th().muted));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    // the newest unplayed one, or the one in progress
                    let next = p.episodes.iter().find(|e| !e.played && e.position > 0.0).or_else(|| p.episodes.iter().find(|e| !e.played));
                    if let Some(e) = next {
                        let label = if e.position > 0.0 { l!("\u{E3D0}  Продолжить", "\u{E3D0}  Continue") } else { l!("\u{E3D0}  Слушать новое", "\u{E3D0}  Play latest") };
                        if pill(ui, label, true).on_hover_text(&e.title).clicked() { acts.push(Act::Play(vec![e.id.clone()], 0, false)); }
                    }
                    let busy = self.pods.refreshing.contains(id);
                    if ui.add_enabled(!busy, pill_btn(if busy { l!("Проверяю…", "Checking…") } else { l!("\u{E094}  Проверить новые", "\u{E094}  Check for new") }, false)).clicked() { acts.push(Act::Pod(PodAct::Refresh(Some(id.to_string())))); }
                    if unplayed > 0 && pill(ui, l!("\u{E182}  Всё прослушано", "\u{E182}  Mark all played"), false).clicked() {
                        acts.push(Act::Pod(PodAct::Played(p.episodes.iter().filter(|e| !e.played).map(|e| e.id.clone()).collect(), true)));
                    }
                    let sure = self.pods.confirm.as_deref() == Some(id);
                    if pill(ui, if sure { l!("Точно отписаться?", "Really unsubscribe?") } else { l!("Отписаться", "Unsubscribe") }, false).on_hover_text(l!("Скачанные эпизоды тоже удалятся", "Downloaded episodes are deleted too")).clicked() {
                        if sure { self.pods.confirm = None; acts.push(Act::Pod(PodAct::Unsubscribe(id.to_string()))); } else { self.pods.confirm = Some(id.to_string()); }
                    }
                });
            });
        });
        if !p.description.is_empty() {
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(&p.description).color(th().muted).size(12.5)).wrap());
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(l!("\u{E30C} Найти эпизод…", "\u{E30C} Find an episode…")).desired_width(300.0).margin(egui::Margin::symmetric(12, 8)));
            if std::mem::take(&mut self.focus_filter) { r.request_focus(); }
            ui.checkbox(&mut self.pods.hide_played, l!("Скрыть прослушанные", "Hide played"));
        });
        ui.add_space(6.0);
        let q = self.filter.trim().to_lowercase();
        let eps: Vec<&podcast::Episode> = p.episodes.iter().filter(|e| !(self.pods.hide_played && e.played) && (q.is_empty() || e.title.to_lowercase().contains(&q) || e.summary.to_lowercase().contains(&q))).collect();
        if eps.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| { ui.label(RichText::new(if p.episodes.is_empty() { l!("В ленте пока нет эпизодов", "The feed has no episodes yet") } else { l!("Ничего не нашлось", "Nothing found") }).color(th().muted)); });
            return;
        }
        let row_h = 64.0;
        egui::ScrollArea::vertical().id_salt(("podcast", id)).auto_shrink([false, false]).show_rows(ui, row_h, eps.len(), |ui, range| {
            for e in &eps[range] {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
                if resp.hovered() { ui.painter().rect_filled(r, 8, th().hover); }
                let is_cur = cur.as_deref() == Some(e.id.as_str());
                // play button
                let pb = Rect::from_center_size(r.left_center() + Vec2::new(24.0, 0.0), Vec2::splat(34.0));
                let play = ui.interact(pb, Id::unique(("ep-play", &e.id)), Sense::click());
                ui.painter().circle_filled(pb.center(), 17.0, if play.hovered() || is_cur { th().accent } else { th().bg3 });
                let icon = if is_cur && playing { "\u{E39E}" } else { "\u{E3D0}" };
                glyph(ui.painter(), pb.center(), icon, FontId::new(15.0, egui::FontFamily::Name("fill".into())), if play.hovered() || is_cur { th().on_accent } else { th().text });
                // played: a progress line under the title shows how far it got
                let x0 = r.left() + 54.0;
                let right_w = 90.0;
                let tw = (r.width() - 54.0 - right_w).max(80.0);
                let tcol = if is_cur { th().accent } else if e.played { th().muted } else { th().text };
                ui.painter().text(Pos2::new(x0, r.top() + 10.0), Align2::LEFT_TOP, ellipsize(&e.title, tw, 14.0), FontId::new(14.0, if e.played { egui::FontFamily::Proportional } else { semi() }), tcol);
                ui.painter().text(Pos2::new(x0, r.top() + 30.0), Align2::LEFT_TOP, ellipsize(&meta(e), tw, 12.0), FontId::proportional(12.0), th().muted);
                if !e.played && e.position > 0.0 && e.duration > 0.0 {
                    let bar = Rect::from_min_size(Pos2::new(x0, r.top() + 50.0), Vec2::new(tw.min(220.0), 3.0));
                    ui.painter().rect_filled(bar, 2, th().track);
                    ui.painter().rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * (e.position / e.duration).clamp(0.0, 1.0) as f32, 3.0)), 2, th().accent);
                }
                // right side: download state, played mark
                let mark = Rect::from_center_size(r.right_center() - Vec2::new(22.0, 0.0), Vec2::splat(30.0));
                let mr = ui.interact(mark, Id::unique(("ep-played", &e.id)), Sense::click());
                glyph(ui.painter(), mark.center(), "\u{E184}", FontId::new(18.0, if e.played { egui::FontFamily::Name("fill".into()) } else { egui::FontFamily::Proportional }), if e.played { th().accent } else if mr.hovered() { th().text } else { th().muted });
                let dl = Rect::from_center_size(r.right_center() - Vec2::new(60.0, 0.0), Vec2::splat(30.0));
                let dr = ui.interact(dl, Id::unique(("ep-dl", &e.id)), Sense::click());
                let pct = self.pods.downloads.get(&e.id).map(|p| p.load(Ordering::Relaxed));
                match (pct, &e.file) {
                    (Some(p), _) => { ui.painter().text(dl.center(), Align2::CENTER_CENTER, format!("{}%", p.min(100)), FontId::proportional(11.0), th().muted); }
                    (None, Some(_)) => { glyph(ui.painter(), dl.center(), "\u{E20C}", FontId::new(17.0, egui::FontFamily::Name("fill".into())), th().accent); }
                    (None, None) => { glyph(ui.painter(), dl.center(), "\u{E20C}", FontId::proportional(17.0), if dr.hovered() { th().text } else { th().muted }); }
                }
                let dr = dr.on_hover_text(match (pct, &e.file) { (Some(_), _) => l!("Скачивается…", "Downloading…"), (None, Some(_)) => l!("Скачано — играет без интернета. Клик — удалить", "Downloaded — plays offline. Click to delete"), _ => l!("Скачать для прослушивания без интернета", "Download for offline listening") });
                if dr.clicked() && pct.is_none() { acts.push(Act::Pod(if e.file.is_some() { PodAct::DeleteDownload(e.id.clone()) } else { PodAct::Download(e.id.clone()) })); }
                if mr.on_hover_text(if e.played { l!("Отметить непрослушанным", "Mark unplayed") } else { l!("Отметить прослушанным", "Mark played") }).clicked() { acts.push(Act::Pod(PodAct::Played(vec![e.id.clone()], !e.played))); }
                if play.clicked() || resp.double_clicked() {
                    if is_cur { acts.push(Act::TogglePlay); } else { acts.push(Act::Play(vec![e.id.clone()], 0, false)); }
                }
                let resp = if e.summary.is_empty() { resp } else { resp.on_hover_text(&e.summary) };
                resp.context_menu(|ui| {
                    if ui.button(l!("Слушать", "Play")).clicked() { acts.push(Act::Play(vec![e.id.clone()], 0, false)); ui.close(); }
                    if ui.button(l!("Играть далее", "Play next")).clicked() { acts.push(Act::PlayNext(vec![e.id.clone()])); ui.close(); }
                    if ui.button(l!("Добавить в очередь", "Add to queue")).clicked() { acts.push(Act::Enqueue(vec![e.id.clone()])); ui.close(); }
                    ui.separator();
                    if ui.button(if e.played { l!("Отметить непрослушанным", "Mark unplayed") } else { l!("Отметить прослушанным", "Mark played") }).clicked() { acts.push(Act::Pod(PodAct::Played(vec![e.id.clone()], !e.played))); ui.close(); }
                    if e.file.is_none() && pct.is_none() && ui.button(l!("Скачать", "Download")).clicked() { acts.push(Act::Pod(PodAct::Download(e.id.clone()))); ui.close(); }
                    if e.file.is_some() && ui.button(l!("Удалить загрузку", "Delete the download")).clicked() { acts.push(Act::Pod(PodAct::DeleteDownload(e.id.clone()))); ui.close(); }
                    if ui.button(l!("Открыть в браузере", "Open in browser")).clicked() { acts.push(Act::OpenUrl(e.url.clone())); ui.close(); }
                });
            }
        });
    }
}

/// Download an episode for offline listening into data_dir/podcasts.
fn download(url: &str, eid: &str, pct: &AtomicU8) -> Result<PathBuf, String> {
    use std::io::{Read, Write};
    let dir = pod_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ext = audio_ext(url);
    let path = dir.join(format!("{eid}.{ext}"));
    let part = dir.join(format!("{eid}.part"));
    let r = (|| {
        let resp = wavy_core::http().get(url).header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:128.0) Gecko/20100101 Firefox/128.0").call().map_err(|e| e.to_string())?;
        let total: u64 = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut rd = resp.into_body().into_reader();
        let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let (mut buf, mut got) = (vec![0u8; 64 * 1024], 0u64);
        loop {
            let n = rd.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 { break; }
            f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            got += n as u64;
            if total > 0 { pct.store(((got * 100) / total).min(99) as u8, Ordering::Relaxed); }
        }
        if got == 0 { return Err(l!("пустой файл", "empty file").to_string()); }
        f.flush().map_err(|e| e.to_string())?;
        drop(f);
        std::fs::rename(&part, &path).map_err(|e| e.to_string())
    })();
    if r.is_err() { let _ = std::fs::remove_file(&part); }
    r.map(|_| path)
}

/// The audio format from the enclosure link (the decoder needs a hint for streams).
pub(crate) fn audio_ext(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or("").to_lowercase();
    ["mp3", "m4a", "aac", "ogg", "opus", "mp4", "flac", "wav"].into_iter().find(|e| path.ends_with(&format!(".{e}"))).unwrap_or("mp3")
}

#[cfg(test)]
mod tests {
    #[test]
    fn enclosure_formats() {
        assert_eq!(super::audio_ext("https://ex.com/a/ep1.M4A?x=1.mp3"), "m4a");
        assert_eq!(super::audio_ext("https://ex.com/stream?id=5"), "mp3");
    }
}
