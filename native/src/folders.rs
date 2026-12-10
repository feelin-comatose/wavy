//! "Folders" page: the library's own files by the folders they sit in on disk (data: wavy_core::folders).
//! Breadcrumbs on top, then the subfolders, then the tracks right in this folder (the usual track list).
//! View::Folder("") is the top: the deepest folder that holds all the music.
use super::*;
use wavy_core::folders;

impl App {
    /// (id, path) of the library's local files (anime episodes live in their own section).
    fn folder_files(&self) -> Vec<(String, PathBuf)> {
        let s = self.store.lock().unwrap();
        s.lib.tracks.values().filter(|t| t.is_local() && t.anime.is_none()).filter_map(|t| Some((t.id.clone(), PathBuf::from(t.path.as_ref()?)))).collect()
    }

    /// The folder `View::Folder(dir)` shows ("" — the top).
    fn folder_dir(files: &[(String, PathBuf)], dir: &str) -> Option<PathBuf> {
        if dir.is_empty() { folders::top_dir(files.iter().map(|(i, p)| (i.as_str(), p.as_path()))) } else { Some(PathBuf::from(dir)) }
    }

    /// Tracks right in the folder, filtered (for the list and for "play" with nothing playing).
    pub(crate) fn folder_ids(&self, dir: &str) -> Vec<String> {
        let files = self.folder_files();
        let d = Self::folder_dir(&files, dir);
        let ids = folders::listing(files.iter().map(|(i, p)| (i.as_str(), p.as_path())), d.as_deref()).tracks;
        let q = self.filter.trim().to_lowercase();
        if q.is_empty() { return ids; }
        let s = self.store.lock().unwrap();
        ids.into_iter().filter(|id| s.lib.tracks.get(id).is_some_and(|t| format!("{} {} {}", t.title, t.artist, t.album).to_lowercase().contains(&q))).collect()
    }

    pub(crate) fn folders_page(&mut self, ui: &mut egui::Ui, dir: &str, acts: &mut Vec<Act>) {
        let files = self.folder_files();
        let it = || files.iter().map(|(i, p)| (i.as_str(), p.as_path()));
        let d = Self::folder_dir(&files, dir);
        let listing = folders::listing(it(), d.as_deref());
        let crumbs = d.as_ref().filter(|_| !dir.is_empty()).map(|d| folders::crumbs(it(), d)).unwrap_or_default();
        let all = d.as_ref().map(|d| folders::all_under(it(), d)).unwrap_or_else(|| files.iter().map(|f| f.0.clone()).collect());
        ui.label(RichText::new(l!("КОЛЛЕКЦИЯ", "COLLECTION")).size(11.0).color(th().muted));
        let title = crumbs.last().map(|c| c.0.clone()).unwrap_or_else(|| l!("Папки", "Folders").into());
        ui.add(egui::Label::new(RichText::new(title).size(34.0).family(bold()).color(th().text)).truncate());
        // breadcrumbs: Folders › Rock › Queen
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let link = |ui: &mut egui::Ui, text: &str, here: bool| ui.add(egui::Label::new(RichText::new(text).color(if here { th().text } else { th().muted })).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
            if link(ui, l!("\u{E260}  Папки", "\u{E260}  Folders"), crumbs.is_empty()).clicked() { acts.push(Act::View(View::Folder(String::new()))); }
            for (i, (label, path)) in crumbs.iter().enumerate() {
                ui.label(RichText::new("›").color(th().muted));
                if link(ui, label, i + 1 == crumbs.len()).clicked() { acts.push(Act::View(View::Folder(path.to_string_lossy().into_owned()))); }
            }
            if crumbs.is_empty() { if let Some(d) = &d { ui.label(RichText::new(format!("· {}", d.display())).color(th().muted).size(12.0)); } }
        });
        ui.label(RichText::new(lf!("{} трек(ов) здесь и во вложенных папках", "{} track(s) here and in subfolders", all.len())).color(th().muted));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if !all.is_empty() {
                if pill(ui, l!("\u{E3D0}  Слушать всё", "\u{E3D0}  Play all"), true).on_hover_text(l!("С вложенными папками, по порядку файлов", "With subfolders, in file order")).clicked() { acts.push(Act::Play(all.clone(), 0, false)); }
                if pill(ui, l!("\u{E422}  Вперемешку", "\u{E422}  Shuffle"), false).clicked() { acts.push(Act::Play(all.clone(), 0, true)); }
                if pill(ui, l!("\u{E6B6}  Теги с MusicBrainz", "\u{E6B6}  Tags from MusicBrainz"), false).on_hover_text(l!("Проверить названия, исполнителей, альбомы и обложки всех треков в этой папке", "Check titles, artists, albums and covers of every track in this folder")).clicked() { acts.push(Act::Tag(tagfix::TagAct::Lookup(all.clone()))); }
            }
            if let Some(d) = &d { if pill(ui, l!("\u{E256}  Открыть папку", "\u{E256}  Open the folder"), false).clicked() { open_folder(d); } }
        });
        ui.add_space(10.0);
        if files.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(l!("Здесь появятся твои файлы", "Your own files show up here")).size(22.0).family(bold()).color(th().text));
                ui.label(RichText::new(l!("Добавь папку с музыкой — треки разложатся по папкам, как на диске.", "Add a music folder — the tracks are arranged by folder, as on the disk.")).color(th().muted));
                ui.add_space(10.0);
                if pill(ui, l!("\u{E25A}  Добавить папку", "\u{E25A}  Add a folder"), true).clicked() { acts.push(Act::ImportFolder); }
            });
            return;
        }
        if !listing.subs.is_empty() {
            let max_h = if listing.tracks.is_empty() { f32::INFINITY } else { (ui.available_height() * 0.4).max(90.0) };
            egui::ScrollArea::vertical().id_salt(("subfolders", dir)).max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                    for s in &listing.subs {
                        let text = format!("\u{E24A}  {}", s.label);
                        let galley_w = ui.fonts_mut(|f| f.layout_no_wrap(text.clone(), FontId::proportional(14.0), th().text).size().x).min(300.0);
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(galley_w + 70.0, 40.0), Sense::click());
                        ui.painter().rect_filled(r, 10, if resp.hovered() { th().hover } else { th().bg3 });
                        ui.painter().rect_stroke(r, 10, Stroke::new(1.0, th().line), egui::StrokeKind::Inside);
                        ui.painter().text(r.left_center() + Vec2::new(12.0, 0.0), Align2::LEFT_CENTER, ellipsize(&text, 300.0, 14.0), FontId::proportional(14.0), th().text);
                        ui.painter().text(r.right_center() - Vec2::new(12.0, 0.0), Align2::RIGHT_CENTER, s.count.to_string(), FontId::proportional(12.0), th().muted);
                        let path = s.path.to_string_lossy().into_owned();
                        if resp.clicked() { acts.push(Act::View(View::Folder(path.clone()))); }
                        let under = folders::all_under(it(), &s.path);
                        resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(s.path.display().to_string()).context_menu(|ui| {
                            if ui.button(l!("Открыть", "Open")).clicked() { acts.push(Act::View(View::Folder(path.clone()))); ui.close(); }
                            if ui.button(l!("Слушать всё", "Play all")).clicked() { acts.push(Act::Play(under.clone(), 0, false)); ui.close(); }
                            if ui.button(l!("Вперемешку", "Shuffle")).clicked() { acts.push(Act::Play(under.clone(), 0, true)); ui.close(); }
                            if ui.button(l!("Сохранить как плейлист", "Save as a playlist")).clicked() { acts.push(Act::CreatePlaylist(s.label.rsplit(['/', '\\']).next().unwrap_or(&s.label).to_string(), under.clone())); ui.close(); }
                            if ui.button(l!("Открыть в проводнике", "Show in the file manager")).clicked() { open_folder(&s.path); ui.close(); }
                        });
                    }
                });
            });
            ui.add_space(10.0);
        }
        if listing.tracks.is_empty() { return; }
        let fr = ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(l!("\u{E30C} Фильтр (Ctrl+F)…", "\u{E30C} Filter (Ctrl+F)…")).desired_width(300.0).margin(egui::Margin::symmetric(12, 8)));
        if std::mem::take(&mut self.focus_filter) { fr.request_focus(); }
        if fr.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) { self.filter.clear(); fr.surrender_focus(); }
        ui.add_space(8.0);
        let ids = self.folder_ids(dir);
        if ids.is_empty() { ui.label(RichText::new(l!("Ничего не нашлось", "Nothing found")).color(th().muted)); return; }
        self.track_table(ui, &ids, acts);
    }
}
