//! Music folders: live watching (a new, changed, moved or renamed file shows up within seconds, not at the
//! next 5-minute check) and renaming your own files from their tags.
use super::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use wavy_core::organize;

/// How long the folders must stay quiet after a change before the scan (a copy of an album is many events).
const SETTLE_MS: u64 = 2500;

#[derive(Default)]
pub(crate) struct Watch {
    watcher: Option<notify::RecommendedWatcher>,
    paths: Vec<String>,
    /// when the last change was seen (ms), 0 — nothing new
    last_event: Arc<AtomicU64>,
    /// missing songs already looked for in this run (looking means reading the tags of every unknown file)
    pub(crate) searched: Arc<Mutex<HashSet<String>>>,
    /// a change happened: look for moved files again
    pub(crate) changed: Arc<AtomicBool>,
}

impl Watch {
    /// Folders changed and then went quiet.
    pub(crate) fn due(&self) -> bool {
        let at = self.last_event.load(Ordering::SeqCst);
        at > 0 && wavy_core::now_ms().saturating_sub(at) >= SETTLE_MS && self.last_event.compare_exchange(at, 0, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }
}

impl App {
    /// Watch the folders from settings (call after they change).
    pub(crate) fn watch_sync(&mut self, ctx: &egui::Context) {
        use notify::Watcher;
        let paths: Vec<String> = self.settings().watch_folders.into_iter().map(|w| w.path).collect();
        if paths == self.watch.paths && (self.watch.watcher.is_some() || paths.is_empty()) { return; }
        self.watch.paths = paths.clone();
        self.watch.watcher = None;
        if paths.is_empty() { return; }
        let (last, changed, c) = (self.watch.last_event.clone(), self.watch.changed.clone(), ctx.clone());
        let handler = move |res: notify::Result<notify::Event>| {
            let Ok(e) = res else { return };
            if matches!(e.kind, notify::EventKind::Access(_)) { return; }
            // our own files only: audio, video, CUE sheets, and folders (a whole album moved in)
            let relevant = e.paths.iter().any(|p| p.is_dir() || p.extension().is_none() || wavy_core::local::is_audio(p) || wavy_core::local::VIDEO_EXT.iter().any(|x| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(x))) || p.extension().is_some_and(|x| x.eq_ignore_ascii_case("cue")));
            if !relevant { return; }
            last.store(wavy_core::now_ms(), Ordering::SeqCst);
            changed.store(true, Ordering::SeqCst);
            c.request_repaint_after(Duration::from_millis(SETTLE_MS + 100));
        };
        match notify::recommended_watcher(handler) {
            Ok(mut w) => {
                for p in &paths {
                    if let Err(e) = w.watch(Path::new(p), notify::RecursiveMode::Recursive) { wavy_core::log(&format!("слежение за папкой {p}: {e}")); }
                }
                self.watch.watcher = Some(w);
            }
            Err(e) => wavy_core::log(&format!("слежение за папками: {e}")),
        }
    }

    /// Watched folders, on a thread: add files that appeared since the last scan (the first scan takes
    /// everything), re-read the tags of files changed since then, and find songs whose file was moved or
    /// renamed. Deleted tracks don't come back: their files are older than the last scan.
    pub(crate) fn scan_watched(&mut self, ctx: &egui::Context) {
        self.watch_checked = Instant::now();
        let folders = self.settings().watch_folders;
        if folders.is_empty() { return; }
        if self.watch_busy.swap(true, Ordering::SeqCst) {
            // a scan is running and may have missed this change: look again once it's quiet
            if self.watch.changed.load(Ordering::SeqCst) { self.watch.last_event.store(wavy_core::now_ms(), Ordering::SeqCst); ctx.request_repaint_after(Duration::from_millis(SETTLE_MS + 100)); }
            return;
        }
        let (store, covers, busy, tx, c) = (self.store.clone(), self.covers.clone(), self.watch_busy.clone(), self.tx.clone(), ctx.clone());
        let (searched, changed) = (self.watch.searched.clone(), self.watch.changed.swap(false, Ordering::SeqCst));
        if changed { searched.lock().unwrap().clear(); }
        std::thread::spawn(move || {
            let (mut added, mut moved_n, mut updated) = (0, 0, 0);
            for w in folders {
                let started = wavy_core::now_ms();
                let dir = PathBuf::from(&w.path);
                if !dir.is_dir() { continue; } // a disconnected drive: try again next time, don't move last_scan
                let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                let root = canon(&dir);
                // what the library knows: by id and by file
                let (ids, paths, missing): (HashSet<String>, HashMap<PathBuf, String>, Vec<Track>) = {
                    let s = store.lock().unwrap();
                    let paths = s.lib.tracks.values().filter(|t| t.is_local() && !t.is_cue()).filter_map(|t| Some((PathBuf::from(t.path.as_ref()?), t.id.clone()))).collect();
                    let missing = s.lib.tracks.values().filter(|t| t.is_local() && !t.is_cue() && t.anime.is_none())
                        .filter(|t| t.path.as_deref().is_some_and(|p| Path::new(p).starts_with(&root) && !Path::new(p).exists())).cloned().collect();
                    (s.lib.tracks.keys().cloned().collect(), paths, missing)
                };
                let known = |f: &Path| ids.contains(&local::local_id(f)) || paths.contains_key(&canon(f));
                let changed_files = local::changed_since(&dir, w.last_scan);
                // songs whose file is gone: look among the files the library doesn't know (once per change)
                let todo: Vec<&Track> = { let seen = searched.lock().unwrap(); missing.iter().filter(|t| !seen.contains(&t.id)).collect() };
                let mut moved = vec![];
                if !todo.is_empty() {
                    let fresh: Vec<Track> = local::changed_since(&dir, 0).into_iter().filter(|f| !known(f)).map(|f| local::read_track(&f, &covers)).collect();
                    moved = organize::find_moved(&todo, &fresh);
                    searched.lock().unwrap().extend(todo.iter().map(|t| t.id.clone()));
                }
                let moved_to: HashSet<PathBuf> = moved.iter().map(|m| canon(&m.1)).collect();
                let new_files: Vec<PathBuf> = changed_files.iter().filter(|f| !known(f) && !moved_to.contains(&canon(f))).cloned().collect();
                // tags edited in another program
                let retag: Vec<(String, Track)> = if w.last_scan == 0 { vec![] } else {
                    changed_files.iter().filter_map(|f| paths.get(&canon(f)).map(|id| (id.clone(), local::read_track(f, &covers)))).collect()
                };
                let res = if new_files.is_empty() { None } else { Some(local::import_paths(&new_files, &covers, |_, _| {})) };
                let mut s = store.lock().unwrap();
                moved_n += moved.len();
                s.set_paths(&moved);
                for (id, fresh) in retag {
                    let Some(t) = s.lib.tracks.get_mut(&id) else { continue };
                    let before = (t.title.clone(), t.artist.clone(), t.album.clone(), t.genre.clone(), t.year, t.cover.clone());
                    t.title = fresh.title; t.artist = fresh.artist; t.album = fresh.album; t.genre = fresh.genre; t.year = fresh.year;
                    if fresh.cover.is_some() { t.cover = fresh.cover; }
                    if fresh.duration > 0.0 { t.duration = fresh.duration; }
                    if before != (t.title.clone(), t.artist.clone(), t.album.clone(), t.genre.clone(), t.year, t.cover.clone()) { updated += 1; }
                }
                if let Some(res) = res { added += res.tracks.len(); s.add_tracks(res.tracks); }
                if let Some(x) = s.lib.settings.watch_folders.iter_mut().find(|x| x.path == w.path) { x.last_scan = started; }
                s.save();
            }
            if added + moved_n + updated > 0 {
                wavy_core::log(&format!("папки с музыкой: добавлено {added}, перемещено {moved_n}, теги обновлены {updated}"));
                let mut parts = vec![];
                if added > 0 { parts.push(lf!("новых песен: {added}", "new songs: {added}")); }
                if moved_n > 0 { parts.push(lf!("перемещённых файлов: {moved_n}", "moved files: {moved_n}")); }
                if updated > 0 { parts.push(lf!("обновлённых тегов: {updated}", "updated tags: {updated}")); }
                let _ = tx.send(Bg::Status(format!("{} {}", l!("Папки с музыкой —", "Music folders —"), parts.join(", "))));
            }
            busy.store(false, Ordering::SeqCst);
            c.request_repaint();
        });
    }

    fn rename_targets(&self, ids: &[String], pattern: &str) -> Vec<(String, PathBuf, PathBuf)> {
        let s = self.store.lock().unwrap();
        let tracks: Vec<&Track> = ids.iter().filter_map(|id| s.lib.tracks.get(id)).filter(|t| t.anime.is_none()).collect();
        organize::rename_plan(&tracks, pattern)
    }

    pub(crate) fn rename_modal(&mut self, ui: &mut egui::Ui, ids: &[String], pattern: &mut String, acts: &mut Vec<Act>, close: &mut bool) {
        if pattern.is_empty() {
            let saved = self.settings().tag_fix.rename_pattern;
            *pattern = if saved.is_empty() { "{artist} - {title}".into() } else { saved };
        }
        ui.label(RichText::new(l!("Переименовать файлы", "Rename files")).size(20.0).family(bold()));
        ui.label(RichText::new(l!("Имена файлов из тегов. Песни останутся в плейлистах, лайки и прослушивания сохранятся.", "File names from the tags. The songs stay in their playlists; likes and plays are kept.")).color(th().muted));
        ui.add_space(8.0);
        ui.add(egui::TextEdit::singleline(pattern).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 8)));
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(l!("Можно: {artist} {title} {album} {year} {genre}. Например:", "You can use {artist} {title} {album} {year} {genre}. For example:")).color(th().muted).size(12.0));
            for p in ["{artist} - {title}", "{title}", "{year} - {album} - {title}"] { if ui.link(p).clicked() { *pattern = p.into(); } }
        });
        ui.add_space(8.0);
        let plan = self.rename_targets(ids, pattern);
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for (_, from, to) in plan.iter().take(200) {
                ui.add(egui::Label::new(RichText::new(name(from)).color(th().muted).size(12.0)).truncate());
                ui.add(egui::Label::new(RichText::new(format!("→ {}", name(to))).color(th().text)).truncate());
                ui.add_space(3.0);
            }
        });
        let skipped = ids.len() - plan.len();
        ui.label(RichText::new(if plan.is_empty() { l!("Переименовывать нечего: имена уже такие или заняты.", "Nothing to rename: the names are already like that or taken.").to_string() }
            else if skipped > 0 { lf!("Файлов: {}. Не тронуты: {skipped} (уже так названы, имя занято, CUE или не файлы).", "Files: {}. Left alone: {skipped} (already named so, the name is taken, CUE, or not files).", plan.len()) }
            else { lf!("Файлов: {}", "Files: {}", plan.len()) }).color(th().muted).size(12.5));
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add_enabled(!plan.is_empty(), pill_btn(l!("Переименовать", "Rename"), true)).clicked() { acts.push(Act::RenameFiles(ids.to_vec(), pattern.clone())); *close = true; }
            if pill(ui, l!("Отмена", "Cancel"), false).clicked() { *close = true; }
        });
    }

    pub(crate) fn rename_files(&mut self, ids: &[String], pattern: &str, ctx: &egui::Context) {
        let plan = self.rename_targets(ids, pattern);
        // the song playing holds its file open (Windows won't rename it): stop it for the rename
        let playing = self.current.clone().filter(|c| plan.iter().any(|p| p.0 == c.id)).map(|c| (c.id, self.audio.position(), self.audio.is_playing()));
        if playing.is_some() { self.audio.stop(); }
        let (done, errors) = organize::rename(&plan);
        {
            let mut s = self.store.lock().unwrap();
            s.set_paths(&done);
            s.patch_settings(&json!({"tagFix": {"renamePattern": pattern}}));
        }
        if let Some(r) = playing { self.resume = Some(r); self.load_current(ctx); }
        if errors.is_empty() { self.toast(lf!("Переименовано файлов: {}", "Renamed {} file(s)", done.len()), false); }
        else {
            for e in &errors { wavy_core::log(&format!("переименование: {e}")); }
            self.toast(lf!("Переименовано: {}, не вышло: {} — {}", "Renamed: {}, failed: {} — {}", done.len(), errors.len(), errors[0]), true);
        }
    }
}
