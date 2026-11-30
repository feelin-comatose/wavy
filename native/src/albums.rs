//! "Albums" page: the library's tracks grouped by album (data: wavy_core::store::Store::albums).
//! A click opens the album as a track list (View::Album); the play button on a cover plays it whole.
use super::*;

impl App {
    pub(crate) fn albums_grid(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let list = self.store.lock().unwrap().albums();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(l!("КОЛЛЕКЦИЯ", "COLLECTION")).size(11.0).color(th().muted));
                ui.label(RichText::new(l!("Альбомы", "Albums")).size(34.0).family(bold()).color(th().text));
                ui.label(RichText::new(if list.is_empty() { l!("Треки с одним альбомом собираются здесь сами", "Tracks from the same album gather here by themselves").to_string() } else { lf!("{} альбом(ов)", "{} album(s)", list.len()) }).color(th().muted));
            });
        });
        ui.add_space(14.0);
        let fr = ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(l!("\u{E30C} Найти альбом…", "\u{E30C} Find an album…")).desired_width(360.0).margin(egui::Margin::symmetric(12, 8)));
        if std::mem::take(&mut self.focus_filter) { fr.request_focus(); }
        ui.add_space(12.0);
        if list.is_empty() {
            ui.add_space(50.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(l!("Пока пусто", "Nothing here yet")).size(22.0).family(bold()).color(th().text));
                ui.label(RichText::new(l!("Альбом появится, когда в библиотеке будет хотя бы два трека с одним названием альбома.", "An album shows up once the library has at least two tracks with the same album name.")).color(th().muted));
                ui.label(RichText::new(l!("Название альбома берётся из тегов файла; его можно поменять через «Изменить…» в меню трека.", "The album name comes from the file's tags; you can change it with “Edit…” in the track's menu.")).color(th().muted));
            });
            return;
        }
        let q = self.filter.trim().to_lowercase();
        let list: Vec<_> = list.into_iter().filter(|a| q.is_empty() || format!("{} {}", a.name, a.artist).to_lowercase().contains(&q)).collect();
        let cw = 168.0;
        egui::ScrollArea::vertical().id_salt("albums").auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(18.0, 18.0);
                for a in &list {
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, cw + 52.0), Sense::click());
                    let cr = Rect::from_min_size(r.min, Vec2::splat(cw));
                    match a.cover.as_ref().and_then(|c| self.thumbs.get(c, 320)) {
                        Some(t) => { egui::Image::new(&t).corner_radius(10).paint_at(ui, cr); }
                        None => {
                            ui.painter().rect_filled(cr, 10, th().bg3);
                            ui.painter().text(cr.center(), Align2::CENTER_CENTER, "\u{ECAC}", FontId::proportional(52.0), th().muted);
                        }
                    }
                    // play the whole album from the cover's corner
                    let pr = Rect::from_center_size(cr.right_bottom() - Vec2::splat(28.0), Vec2::splat(40.0));
                    let play = ui.interact(pr, Id::unique(("album-play", &a.key)), Sense::click());
                    if resp.hovered() || play.hovered() {
                        ui.painter().rect_stroke(cr, 10, Stroke::new(2.0, th().text), egui::StrokeKind::Outside);
                        ui.painter().circle_filled(pr.center(), if play.hovered() { 21.0 } else { 19.0 }, th().accent);
                        glyph(ui.painter(), pr.center() + Vec2::new(1.0, 0.0), "\u{E3D0}", FontId::new(18.0, egui::FontFamily::Name("fill".into())), th().on_accent);
                    }
                    ui.painter().text(cr.left_bottom() + Vec2::new(0.0, 8.0), Align2::LEFT_TOP, ellipsize(&a.name, cw - 4.0, 13.5), FontId::new(13.5, semi()), th().text);
                    let artist = if a.artist.is_empty() { l!("Разные исполнители", "Various artists").to_string() } else { wavy_core::i18n::tr(&a.artist).to_string() };
                    let meta = lf!("{artist} · {} тр.", "{artist} · {} tr.", a.ids.len());
                    ui.painter().text(cr.left_bottom() + Vec2::new(0.0, 28.0), Align2::LEFT_TOP, ellipsize(&meta, cw - 4.0, 12.0), FontId::proportional(12.0), th().muted);
                    if play.on_hover_text(l!("Слушать альбом", "Play the album")).clicked() { acts.push(Act::Play(a.ids.clone(), 0, false)); }
                    else if resp.clicked() { acts.push(Act::View(View::Album(a.key.clone()))); }
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand).context_menu(|ui| {
                        if ui.button(l!("Слушать", "Play")).clicked() { acts.push(Act::Play(a.ids.clone(), 0, false)); ui.close(); }
                        if ui.button(l!("Вперемешку", "Shuffle")).clicked() { acts.push(Act::Play(a.ids.clone(), 0, true)); ui.close(); }
                        if ui.button(l!("Открыть", "Open")).clicked() { acts.push(Act::View(View::Album(a.key.clone()))); ui.close(); }
                        if ui.button(l!("Сохранить как плейлист", "Save as a playlist")).clicked() { acts.push(Act::CreatePlaylist(a.name.clone(), a.ids.clone())); ui.close(); }
                    });
                }
            });
            ui.add_space(20.0);
        });
    }
}
