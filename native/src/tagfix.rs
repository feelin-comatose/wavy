//! Tags and covers for local files: look tracks up on MusicBrainz (one request per second),
//! show what would change (old → new) and apply only what the user accepts; "Find missing covers"
//! from the Cover Art Archive; editing many tracks at once (data: wavy_core::musicbrainz).
//! Changes always go into Wavy's library; with Settings → Tags and covers → "Also write into
//! the files" they are written into the music files too (through lofty, like the MP3 export).
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use wavy_core::musicbrainz as mb;

/// One track's proposal.
#[derive(Clone)]
pub(crate) struct Fix {
    pub id: String,
    /// current title, artist, album
    pub old: [String; 3],
    pub old_cover: Option<String>,
    /// what MusicBrainz says (None — nothing found, or only a cover is offered)
    pub new: Option<mb::Tags>,
    /// a found cover, saved in data_dir/covers
    pub cover: Option<String>,
    pub take_tags: bool,
    pub take_cover: bool,
}

impl Fix {
    fn changes(&self) -> bool {
        self.new.as_ref().is_some_and(|n| [&n.title, &n.artist, &n.album].iter().zip(&self.old).any(|(a, b)| !a.is_empty() && a.trim() != b.trim()))
    }
}

/// The review dialog: proposals arrive one by one while the lookup runs.
pub(crate) struct Review {
    pub covers_only: bool,
    pub gen: u64,
    pub items: Vec<Fix>,
    pub total: usize,
    pub done: usize,
    pub running: bool,
    pub err: Option<String>,
}

/// Editing several tracks at once: a field that differs between them starts empty ("various")
/// and stays as it is unless something is typed.
pub(crate) struct Multi {
    pub ids: Vec<String>,
    pub vals: [String; 3],
    pub start: [String; 3],
    pub various: [bool; 3],
}

#[derive(Default)]
pub(crate) struct TagState {
    gen: u64,
    stop: Option<Arc<AtomicBool>>,
}

pub(crate) enum TagMsg {
    /// (generation, proposals, lookups done) / finished (error if it stopped on one)
    Found(u64, Vec<Fix>, usize),
    Done(u64, Option<String>),
    /// applied: how many tracks, the ones whose file couldn't be written
    Applied(Vec<String>, Vec<String>),
}

pub(crate) enum TagAct {
    /// look these tracks up on MusicBrainz (local files only)
    Lookup(Vec<String>),
    MissingCovers,
    Apply(Vec<Fix>),
    /// stop the lookup (the dialog closes)
    Stop,
    OpenEdit(Vec<String>),
    /// (ids, title, artist, album): None — leave as it is
    EditMany(Vec<String>, [Option<String>; 3]),
    CoverMany(Vec<String>),
}

/// Local music files among `ids` (not anime episodes).
fn local_tracks(s: &Store, ids: &[String]) -> Vec<Track> {
    ids.iter().filter_map(|id| s.lib.tracks.get(id)).filter(|t| t.is_local() && t.anime.is_none() && t.path.is_some()).cloned().collect()
}

/// Save a downloaded cover into the covers folder (named by the release, so a whole album shares one file).
fn save_cover(covers: &Path, key: &str, data: &[u8]) -> Option<String> {
    let _ = std::fs::create_dir_all(covers);
    let ext = if data.starts_with(&[0x89, b'P', b'N', b'G']) { "png" } else { "jpg" };
    let path = covers.join(format!("mb_{}.{ext}", wavy_core::sha16(key.as_bytes())));
    if !path.exists() && std::fs::write(&path, data).is_err() { return None; }
    Some(path.to_string_lossy().into_owned())
}

/// A cover for a release, from the covers folder if it was fetched already.
fn fetch_cover(covers: &Path, rel: Option<&str>, grp: Option<&str>) -> Option<String> {
    let key = rel.or(grp)?;
    for ext in ["jpg", "png"] {
        let p = covers.join(format!("mb_{}.{ext}", wavy_core::sha16(key.as_bytes())));
        if p.exists() { return Some(p.to_string_lossy().into_owned()); }
    }
    match mb::cover(rel, grp) {
        Ok(Some(data)) => save_cover(covers, key, &data),
        Ok(None) => None,
        Err(e) => { wavy_core::log(&format!("обложка {key}: {e}")); None }
    }
}

impl Multi {
    pub(crate) fn new(s: &Store, ids: Vec<String>) -> Self {
        let ts: Vec<&Track> = ids.iter().filter_map(|id| s.lib.tracks.get(id)).collect();
        let mut vals: [String; 3] = Default::default();
        let mut various = [false; 3];
        let fields: [fn(&Track) -> String; 3] = [|t| t.title.clone(), |t| t.artist.clone(), |t| t.album.clone()];
        for (k, f) in fields.iter().enumerate() {
            let first = ts.first().map(|t| f(t)).unwrap_or_default();
            if ts.iter().all(|t| f(t) == first) { vals[k] = first; } else { various[k] = true; }
        }
        Multi { ids, start: vals.clone(), vals, various }
    }

    /// What to change: a field is changed only if it was edited (and a "various" field only if something was typed).
    pub(crate) fn edits(&self) -> [Option<String>; 3] {
        std::array::from_fn(|k| {
            let v = self.vals[k].trim();
            let changed = if self.various[k] { !v.is_empty() } else { v != self.start[k].trim() };
            (changed && (k > 0 || !v.is_empty())).then(|| v.to_string())
        })
    }
}

impl App {
    pub(crate) fn tag_apply(&mut self, a: TagAct, ctx: &egui::Context) {
        match a {
            TagAct::Lookup(ids) => {
                let tracks = local_tracks(&self.store.lock().unwrap(), &ids);
                if tracks.is_empty() { return self.toast(l!("Поиск тегов работает для своих файлов", "Tag lookup works for your own files"), true); }
                let (gen, stop) = self.tag_start(false, tracks.len());
                let (tx, c, covers) = (self.tx.clone(), ctx.clone(), self.covers.clone());
                std::thread::Builder::new().name("musicbrainz".into()).spawn(move || {
                    let send = |m: TagMsg| { let _ = tx.send(Bg::Tag(m)); c.request_repaint(); };
                    let mut errors = 0;
                    for t in tracks {
                        if stop.load(Ordering::Relaxed) { break; }
                        let q = mb::query(&t.title, &t.artist, &t.album, t.duration);
                        let found = match mb::lookup(&q) {
                            Ok(v) => { errors = 0; v }
                            Err(e) => {
                                errors += 1;
                                wavy_core::log(&format!("musicbrainz «{}»: {e}", t.title));
                                if errors >= 3 { return send(TagMsg::Done(gen, Some(e))); }
                                None
                            }
                        };
                        let cover = found.as_ref().and_then(|n| fetch_cover(&covers, n.release.as_deref(), n.group.as_deref()));
                        let mut f = Fix { id: t.id.clone(), old: [t.title.clone(), t.artist.clone(), t.album.clone()], take_cover: cover.is_some() && t.cover.is_none(), old_cover: t.cover.clone(), new: found, cover, take_tags: false };
                        f.take_tags = f.changes();
                        send(TagMsg::Found(gen, vec![f], 1));
                    }
                    send(TagMsg::Done(gen, None));
                }).ok();
            }
            TagAct::MissingCovers => {
                // local files without a cover, grouped by album: one lookup per album
                let groups: Vec<Vec<Track>> = {
                    let s = self.store.lock().unwrap();
                    let mut g: Vec<(String, Vec<Track>)> = Vec::new();
                    let mut v: Vec<&Track> = s.lib.tracks.values().filter(|t| t.is_local() && t.anime.is_none() && !t.video && t.cover.is_none()).collect();
                    v.sort_by(|a, b| a.path.cmp(&b.path));
                    for t in v {
                        let key = if t.album.trim().is_empty() { format!("\u{1}{}", t.id) } else { format!("{}\u{1}{}", mb::norm(&t.artist), mb::norm(&t.album)) };
                        match g.iter_mut().find(|x| x.0 == key) { Some(x) => x.1.push(t.clone()), None => g.push((key, vec![t.clone()])) }
                    }
                    g.into_iter().map(|x| x.1).collect()
                };
                if groups.is_empty() { return self.toast(l!("У всех своих треков уже есть обложки", "All your own tracks already have covers"), false); }
                let (gen, stop) = self.tag_start(true, groups.len());
                let (tx, c, covers) = (self.tx.clone(), ctx.clone(), self.covers.clone());
                std::thread::Builder::new().name("covers".into()).spawn(move || {
                    let send = |m: TagMsg| { let _ = tx.send(Bg::Tag(m)); c.request_repaint(); };
                    let mut errors = 0;
                    for g in groups {
                        if stop.load(Ordering::Relaxed) { break; }
                        let t = &g[0];
                        let r = if t.album.trim().is_empty() {
                            mb::lookup(&mb::query(&t.title, &t.artist, "", t.duration)).map(|v| v.map(|n| (n.release, n.group)))
                        } else {
                            mb::find_release(&t.artist, &t.album).map(|v| v.map(|(r, g)| (Some(r), g)))
                        };
                        let cover = match r {
                            Ok(Some((rel, grp))) => { errors = 0; fetch_cover(&covers, rel.as_deref(), grp.as_deref()) }
                            Ok(None) => { errors = 0; None }
                            Err(e) => {
                                errors += 1;
                                wavy_core::log(&format!("обложка «{}»: {e}", t.album));
                                if errors >= 3 { return send(TagMsg::Done(gen, Some(e))); }
                                None
                            }
                        };
                        let fixes = match cover {
                            Some(c) => g.iter().map(|t| Fix { id: t.id.clone(), old: [t.title.clone(), t.artist.clone(), t.album.clone()], old_cover: None, new: None, cover: Some(c.clone()), take_tags: false, take_cover: true }).collect(),
                            None => vec![],
                        };
                        send(TagMsg::Found(gen, fixes, 1));
                    }
                    send(TagMsg::Done(gen, None));
                }).ok();
            }
            TagAct::Stop => {
                if let Some(s) = self.tagfix.stop.take() { s.store(true, Ordering::Relaxed); }
                self.tagfix.gen += 1;
            }
            TagAct::Apply(fixes) => {
                if let Some(s) = self.tagfix.stop.take() { s.store(true, Ordering::Relaxed); }
                let write = self.settings().tag_fix.write_files;
                let (store, tx, c) = (self.store.clone(), self.tx.clone(), ctx.clone());
                std::thread::Builder::new().name("tags-apply".into()).spawn(move || {
                    let (mut done, mut failed) = (Vec::new(), Vec::new());
                    for f in fixes.iter().filter(|f| f.take_tags || f.take_cover) {
                        let tags = f.new.clone().filter(|_| f.take_tags);
                        let cover = f.cover.clone().filter(|_| f.take_cover);
                        let path = {
                            let mut s = store.lock().unwrap();
                            let Some(t) = s.lib.tracks.get(&f.id).cloned() else { continue };
                            let n = tags.clone().unwrap_or_default();
                            let pick = |new: &str, old: &str| if new.is_empty() { old.to_string() } else { new.to_string() };
                            s.edit_track(&f.id, &pick(&n.title, &t.title), &pick(&n.artist, &t.artist), &pick(&n.album, &t.album), cover.clone().map(Some));
                            // a CUE song's file is the whole album: its tags stay as they are
                            t.path.clone().filter(|_| !t.is_cue())
                        };
                        done.push(f.id.clone());
                        if write {
                            let Some(path) = path else { continue };
                            let data = cover.as_ref().and_then(|c| std::fs::read(c).ok());
                            if let Err(e) = mb::write_tags(Path::new(&path), &tags.unwrap_or_default(), data.as_deref()) {
                                wavy_core::log(&format!("теги в файл {path}: {e}"));
                                failed.push(Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(path));
                            }
                        }
                    }
                    let _ = tx.send(Bg::Tag(TagMsg::Applied(done, failed)));
                    c.request_repaint();
                }).ok();
            }
            TagAct::OpenEdit(ids) => {
                let m = Multi::new(&self.store.lock().unwrap(), ids);
                if !m.ids.is_empty() { self.modal = Some(Modal::EditMany(m)); }
            }
            TagAct::EditMany(ids, edits) => {
                let mut s = self.store.lock().unwrap();
                for id in &ids {
                    let Some(t) = s.lib.tracks.get(id).cloned() else { continue };
                    let v = |k: usize, old: &str| edits[k].clone().unwrap_or_else(|| old.to_string());
                    s.edit_track(id, &v(0, &t.title), &v(1, &t.artist), &v(2, &t.album), None);
                }
                drop(s);
                self.refresh_current(&ids);
                self.toast(lf!("Изменено треков: {}", "Tracks changed: {}", ids.len()), false);
            }
            TagAct::CoverMany(ids) => {
                let Some(src) = rfd::FileDialog::new().set_title(l!("Картинка для обложки", "Cover image")).add_filter(l!("Картинки", "Images"), &["jpg", "jpeg", "png", "webp"]).pick_file() else { return };
                match playlist_cover(&src, &self.covers, &format!("t_{}", wavy_core::sha16(ids.join(",").as_bytes()))) {
                    Ok(path) => {
                        let mut s = self.store.lock().unwrap();
                        for id in &ids { if let Some(t) = s.lib.tracks.get(id).cloned() { s.edit_track(id, &t.title, &t.artist, &t.album, Some(Some(path.to_string_lossy().into_owned()))); } }
                        drop(s);
                        self.refresh_current(&ids);
                    }
                    Err(e) => self.toast(lf!("Не вышло поставить обложку: {e}", "Couldn't set the cover: {e}"), true),
                }
            }
        }
    }

    fn refresh_current(&mut self, ids: &[String]) {
        if let Some(c) = self.current.as_ref().filter(|c| ids.contains(&c.id)).map(|c| c.id.clone()) { self.current = self.track(&c); self.push_state(); }
    }

    /// A new lookup: stop the old one, open the review dialog.
    fn tag_start(&mut self, covers_only: bool, total: usize) -> (u64, Arc<AtomicBool>) {
        if let Some(s) = self.tagfix.stop.take() { s.store(true, Ordering::Relaxed); }
        self.tagfix.gen += 1;
        let stop = Arc::new(AtomicBool::new(false));
        self.tagfix.stop = Some(stop.clone());
        self.modal = Some(Modal::TagFix(Review { covers_only, gen: self.tagfix.gen, items: Vec::new(), total, done: 0, running: true, err: None }));
        (self.tagfix.gen, stop)
    }

    pub(crate) fn tag_msg(&mut self, m: TagMsg) {
        if let TagMsg::Applied(done, failed) = m {
            self.refresh_current(&done);
            if failed.is_empty() { self.toast(lf!("Обновлено треков: {}", "Tracks updated: {}", done.len()), false); }
            else { self.toast(lf!("Обновлено треков: {}. В файлы не записалось: {}", "Tracks updated: {}. Couldn't write into: {}", done.len(), failed.join(", ")), true); }
            return;
        }
        let Some(Modal::TagFix(r)) = &mut self.modal else { return };
        match m {
            TagMsg::Found(g, v, n) if g == r.gen => { r.items.extend(v); r.done += n; }
            TagMsg::Done(g, e) if g == r.gen => { r.running = false; r.err = e; self.tagfix.stop = None; }
            _ => {}
        }
    }

    /// The review dialog (inside `modal_ui`).
    pub(crate) fn tagfix_modal(&mut self, ui: &mut egui::Ui, r: &mut Review, acts: &mut Vec<Act>, close: &mut bool) {
        ui.set_width(660.0);
        ui.label(RichText::new(if r.covers_only { l!("Обложки с MusicBrainz", "Covers from MusicBrainz") } else { l!("Теги с MusicBrainz", "Tags from MusicBrainz") }).size(20.0).family(bold()));
        ui.label(RichText::new(if r.covers_only { l!("Обложки альбомов из Cover Art Archive для своих файлов без обложки. Сними галочку, если картинка не та.", "Album covers from the Cover Art Archive for your files without one. Untick a picture that's wrong.") }
            else { l!("Название, исполнитель, альбом, год и номер трека по данным MusicBrainz. Сними галочку там, где не то.", "Title, artist, album, year and track number from MusicBrainz. Untick what's wrong.") }).color(th().muted));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if r.running {
                ui.spinner();
                ui.label(RichText::new(lf!("Ищу… {} из {} (MusicBrainz отвечает раз в секунду)", "Looking up… {} of {} (MusicBrainz answers once a second)", r.done, r.total)).color(th().muted));
            } else {
                let found = r.items.iter().filter(|f| f.new.is_some() || f.cover.is_some()).count();
                let msg = if r.covers_only { lf!("Найдено обложек: {} (треков: {})", "Covers found: {} ({} tracks)", r.items.iter().filter_map(|f| f.cover.as_ref()).collect::<HashSet<_>>().len(), found) }
                    else { lf!("Готово: найдено {} из {}", "Done: found {} of {}", found, r.total) };
                ui.label(RichText::new(msg).color(th().muted));
            }
        });
        if let Some(e) = &r.err { ui.label(RichText::new(lf!("Поиск остановился: {e}", "The lookup stopped: {e}")).color(BAD)); }
        ui.add_space(6.0);
        let any = !r.items.is_empty();
        egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
            if !any && !r.running { ui.label(RichText::new(l!("Ничего не нашлось", "Nothing found")).color(th().muted)); }
            for f in r.items.iter_mut() {
                ui.horizontal(|ui| {
                    // cover: the new one if found, otherwise the current one
                    let (cr, _) = ui.allocate_exact_size(Vec2::splat(52.0), Sense::hover());
                    match f.cover.as_ref().or(f.old_cover.as_ref()).and_then(|c| self.thumbs.get(c, 80)) {
                        Some(t) => { egui::Image::new(&t).corner_radius(6).paint_at(ui, cr); }
                        None => { ui.painter().rect_filled(cr, 6, th().bg3); glyph(ui.painter(), cr.center(), "\u{E33C}", FontId::proportional(20.0), th().muted); }
                    }
                    ui.vertical(|ui| {
                        match &f.new {
                            None if r.covers_only => {
                                ui.add(egui::Label::new(RichText::new(&f.old[0]).color(th().text).family(semi())).truncate());
                                ui.add(egui::Label::new(RichText::new(format!("{} · {}", f.old[1], f.old[2])).color(th().muted).size(12.0)).truncate());
                            }
                            None => {
                                ui.add(egui::Label::new(RichText::new(&f.old[0]).color(th().text).family(semi())).truncate());
                                ui.label(RichText::new(l!("На MusicBrainz не нашлось", "Not found on MusicBrainz")).color(th().muted).size(12.0));
                            }
                            Some(n) => {
                                let changed = f.changes();
                                ui.checkbox(&mut f.take_tags, RichText::new(&f.old[0]).family(semi()).color(th().text));
                                for (k, (name, new)) in [(l!("Название", "Title"), &n.title), (l!("Исполнитель", "Artist"), &n.artist), (l!("Альбом", "Album"), &n.album)].into_iter().enumerate() {
                                    if new.is_empty() || new.trim() == f.old[k].trim() { continue; }
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(format!("{name}:")).color(th().muted).size(12.0));
                                        let old = if f.old[k].is_empty() { "—".to_string() } else { f.old[k].clone() };
                                        ui.add(egui::Label::new(RichText::new(old).color(th().muted).size(12.0).strikethrough()).truncate());
                                        ui.label(RichText::new("→").color(th().muted).size(12.0));
                                        ui.add(egui::Label::new(RichText::new(new).color(th().accent).size(12.0)).truncate());
                                    });
                                }
                                let extra: Vec<String> = [n.year.map(|y| lf!("год {y}", "year {y}")), n.track.map(|t| lf!("трек {t}", "track {t}"))].into_iter().flatten().collect();
                                if !extra.is_empty() || !changed {
                                    let mut line = extra.join(" · ");
                                    if !changed { line = if line.is_empty() { l!("теги уже верные", "tags are already right").into() } else { lf!("{line} · теги уже верные", "{line} · tags are already right") }; }
                                    ui.label(RichText::new(line).color(th().muted).size(12.0));
                                }
                            }
                        }
                        if f.cover.is_some() {
                            let label = if f.old_cover.is_some() { l!("заменить обложку", "replace the cover") } else { l!("взять обложку", "use the cover") };
                            ui.checkbox(&mut f.take_cover, RichText::new(label).size(12.0));
                        }
                    });
                });
                ui.add_space(6.0);
            }
        });
        ui.add_space(8.0);
        let write = self.settings().tag_fix.write_files;
        let mut w = write;
        if ui.checkbox(&mut w, l!("Записать и в сами файлы (иначе меняется только библиотека Wavy)", "Also write into the files (otherwise only Wavy's library changes)")).changed() { acts.push(Act::Settings(json!({"tagFix": {"writeFiles": w}}))); }
        if w && !r.covers_only { ui.label(RichText::new(l!("Год и номер трека попадают только в файлы.", "Year and track number go into the files only.")).color(th().muted).size(12.0)); }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if any {
                if ui.link(l!("выбрать всё", "select all")).clicked() { for f in r.items.iter_mut() { f.take_tags = f.changes(); f.take_cover = f.cover.is_some(); } }
                if ui.link(l!("снять всё", "select none")).clicked() { for f in r.items.iter_mut() { f.take_tags = false; f.take_cover = false; } }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let n = r.items.iter().filter(|f| (f.take_tags && f.new.is_some()) || (f.take_cover && f.cover.is_some())).count();
                if ui.add_enabled(n > 0, pill_btn(&lf!("Применить ({n})", "Apply ({n})"), true)).clicked() {
                    acts.push(Act::Tag(TagAct::Apply(std::mem::take(&mut r.items))));
                    *close = true;
                }
                if pill(ui, if r.running { l!("Остановить", "Stop") } else { l!("Закрыть", "Close") }, false).clicked() {
                    if r.running { r.running = false; acts.push(Act::Tag(TagAct::Stop)); } else { *close = true; }
                }
            });
        });
        if *close {
            acts.push(Act::Tag(TagAct::Stop));
            // covers nobody took: delete their files (unless a track uses one)
            let used: HashSet<String> = self.store.lock().unwrap().lib.tracks.values().filter_map(|t| t.cover.clone()).collect();
            let taken: HashSet<String> = r.items.iter().filter(|f| f.take_cover).filter_map(|f| f.cover.clone()).collect();
            for c in r.items.iter().filter_map(|f| f.cover.as_ref()) { if !used.contains(c) && !taken.contains(c) { let _ = std::fs::remove_file(c); } }
        }
    }

    /// Settings → Tags and covers.
    pub(crate) fn tagfix_settings_ui(&self, ui: &mut egui::Ui, s: &wavy_core::store::Settings, acts: &mut Vec<Act>) {
        let mut w = s.tag_fix.write_files;
        if ui.checkbox(&mut w, l!("Исправленные теги и обложки записывать и в сами файлы", "Also write fixed tags and covers into the files themselves")).changed() { acts.push(Act::Settings(json!({"tagFix": {"writeFiles": w}}))); }
        ui.label(RichText::new(l!("Иначе меняется только библиотека Wavy, а файлы остаются как были. Теги ищутся на MusicBrainz: меню трека → «Теги с MusicBrainz…», обложки — кнопка «Обложки» в библиотеке.", "Otherwise only Wavy's library changes and the files stay as they were. Tags come from MusicBrainz: a track's menu → “Tags from MusicBrainz…”; covers — the “Covers” button in the Library.")).color(th().muted).size(12.0));
        ui.horizontal(|ui| {
            if pill(ui, l!("\u{E2CA}  Найти недостающие обложки", "\u{E2CA}  Find missing covers"), false).clicked() { acts.push(Act::Tag(TagAct::MissingCovers)); }
        });
    }

    /// Editing several tracks (inside `modal_ui`).
    pub(crate) fn edit_many_modal(&mut self, ui: &mut egui::Ui, m: &mut Multi, acts: &mut Vec<Act>, close: &mut bool) {
        ui.label(RichText::new(lf!("Изменить треки: {}", "Edit {} tracks", m.ids.len())).size(20.0).family(bold()));
        ui.label(RichText::new(l!("Поле «(разные)» не изменится, если в нём ничего не написать.", "A “(various)” field stays as it is unless you type something.")).color(th().muted));
        ui.add_space(8.0);
        for (k, label) in [l!("Название", "Name"), l!("Исполнитель", "Artist"), l!("Альбом", "Album")].into_iter().enumerate() {
            ui.label(RichText::new(label).color(th().muted).size(12.0));
            let hint = if m.various[k] { l!("(разные)", "(various)") } else { "" };
            ui.add(egui::TextEdit::singleline(&mut m.vals[k]).hint_text(hint).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 8)));
            ui.add_space(4.0);
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if pill(ui, l!("Одна обложка на все…", "One cover for all…"), false).clicked() { acts.push(Act::Tag(TagAct::CoverMany(m.ids.clone()))); }
            if pill(ui, l!("\u{E6B6}  MusicBrainz…", "\u{E6B6}  MusicBrainz…"), false).on_hover_text(l!("Найти верные теги и обложки для этих файлов", "Find the right tags and covers for these files")).clicked() { acts.push(Act::Tag(TagAct::Lookup(m.ids.clone()))); *close = true; }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pill(ui, l!("Сохранить", "Save"), true).clicked() {
                    let e = m.edits();
                    if e.iter().any(Option::is_some) { acts.push(Act::Tag(TagAct::EditMany(m.ids.clone(), e))); }
                    *close = true;
                }
                if pill(ui, l!("Отмена", "Cancel"), false).clicked() { *close = true; }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_edit_keeps_various_fields() {
        let mut s = Store::open(&std::env::temp_dir().join(format!("wavy-multi-{}", std::process::id())));
        s.lib = Default::default();
        for (id, title, album) in [("a", "One", "Meteora"), ("b", "Two", "Meteora")] {
            let t: Track = serde_json::from_value(json!({"id": id, "type": "local", "title": title, "artist": "LP", "album": album})).unwrap();
            s.lib.tracks.insert(id.into(), t);
        }
        let mut m = Multi::new(&s, vec!["a".into(), "b".into()]);
        assert_eq!(m.various, [true, false, false]);
        assert_eq!(m.vals, ["".to_string(), "LP".into(), "Meteora".into()]);
        assert_eq!(m.edits(), [None, None, None]);
        m.vals[1] = "Linkin Park".into();
        assert_eq!(m.edits(), [None, Some("Linkin Park".into()), None]);
        // clearing the album of all of them is an edit; an empty title never is
        m.vals[2].clear();
        assert_eq!(m.edits(), [None, Some("Linkin Park".into()), Some(String::new())]);
        m.vals[0] = "Same".into();
        assert_eq!(m.edits()[0], Some("Same".into()));
    }
}
