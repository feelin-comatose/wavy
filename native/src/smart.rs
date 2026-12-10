//! Smart playlists built from rules (the editor, sidebar entries) and the Genres page.
//! The rules themselves live in `wavy_core::rules`.
use super::*;
use wavy_core::i18n::tr;
use wavy_core::rules::{self, Rule, SmartList, FIELDS, SORTS};

impl App {
    /// The user's smart playlists under the built-in ones, then "Genres and decades" and "+ New".
    pub(crate) fn smart_sidebar(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let lists = self.store.lock().unwrap().lib.smart_lists.clone();
        for l in &lists {
            let rule = format!("custom:{}", l.id);
            let name = if l.name.trim().is_empty() { l!("Без названия", "Untitled") } else { l.name.as_str() };
            if nav(ui, name, self.view == View::Smart(rule.clone()), None).clicked() { acts.push(Act::View(View::Smart(rule))); }
        }
        if nav(ui, l!("Жанры и годы", "Genres and decades"), self.view == View::Genres, None).on_hover_text(l!("Песни по жанру и десятилетию из тегов файлов", "Songs by genre and decade, from the files' tags")).clicked() { acts.push(Act::View(View::Genres)); }
        if nav(ui, l!("+ Свой умный плейлист…", "+ New smart playlist…"), false, None).on_hover_text(l!("Плейлист по правилам: жанр, год, прослушивания…", "A playlist from rules: genre, year, plays…")).clicked() {
            let id = format!("sl_{:x}{:04x}", wavy_core::now_ms(), wavy_core::store::rand16());
            acts.push(Act::Modal(Modal::SmartEdit(SmartList::new(id, String::new()))));
        }
    }

    /// Edit and Delete in a user's smart playlist header.
    pub(crate) fn smart_header_ui(&mut self, ui: &mut egui::Ui, id: &str, acts: &mut Vec<Act>) {
        let Some(l) = self.store.lock().unwrap().lib.smart_lists.iter().find(|l| l.id == id).cloned() else { return };
        if pill(ui, l!("Правила", "Rules"), false).on_hover_text(l!("Изменить правила этого плейлиста", "Change this playlist's rules")).clicked() { acts.push(Act::Modal(Modal::SmartEdit(l))); }
        if pill(ui, l!("Удалить", "Delete"), false).clicked() { acts.push(Act::SmartDelete(id.to_string())); }
    }

    pub(crate) fn smart_edit_modal(&mut self, ui: &mut egui::Ui, l: &mut SmartList, acts: &mut Vec<Act>, close: &mut bool) {
        let exists = self.store.lock().unwrap().lib.smart_lists.iter().any(|x| x.id == l.id);
        ui.label(RichText::new(if exists { l!("Умный плейлист", "Smart playlist") } else { l!("Новый умный плейлист", "New smart playlist") }).size(20.0).family(bold()));
        ui.label(RichText::new(l!("Обновляется сам: в нём всегда песни, которые подходят под правила.", "It updates itself: it always holds the songs that fit the rules.")).color(th().muted));
        ui.add_space(8.0);
        ui.add(egui::TextEdit::singleline(&mut l.name).hint_text(l!("Название", "Name")).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 8)));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(l!("Песня подходит, если верны", "A song fits when it matches")).color(th().muted));
            ui.selectable_value(&mut l.any, false, l!("все правила", "all rules"));
            ui.selectable_value(&mut l.any, true, l!("любое правило", "any rule"));
        });
        ui.add_space(4.0);
        let mut remove = None;
        egui::Grid::new("smart-rules").num_columns(4).spacing([6.0, 6.0]).show(ui, |ui| {
            for (i, r) in l.rules.iter_mut().enumerate() {
                let kind = rules::kind_of(&r.field);
                egui::ComboBox::from_id_salt(("sf", i)).width(150.0).selected_text(FIELDS.iter().find(|f| f.0 == r.field).map(|f| tr(f.1)).unwrap_or("")).show_ui(ui, |ui| {
                    for (f, name, _) in FIELDS { ui.selectable_value(&mut r.field, f.to_string(), tr(name)); }
                });
                // a field of another kind needs another operator
                let ops = rules::ops_for(rules::kind_of(&r.field));
                if kind != rules::kind_of(&r.field) || !ops.iter().any(|o| o.0 == r.op) { r.op = ops[0].0.to_string(); r.value.clear(); }
                egui::ComboBox::from_id_salt(("so", i)).width(110.0).selected_text(ops.iter().find(|o| o.0 == r.op).map(|o| tr(o.1)).unwrap_or("")).show_ui(ui, |ui| {
                    for (o, name) in ops { ui.selectable_value(&mut r.op, o.to_string(), tr(name)); }
                });
                if rules::kind_of(&r.field) == "bool" { ui.label(""); } else {
                    let hint = match r.field.as_str() { "source" => "local file, youtube, server…", "genre" => "Rock", "year" => "1999", _ => "" };
                    ui.add_sized([150.0, 26.0], egui::TextEdit::singleline(&mut r.value).hint_text(hint));
                }
                if ui.small_button("×").on_hover_text(l!("Убрать правило", "Remove the rule")).clicked() { remove = Some(i); }
                ui.end_row();
            }
        });
        if let Some(i) = remove { l.rules.remove(i); }
        if ui.link(l!("+ Правило", "+ Rule")).clicked() { l.rules.push(Rule { field: "artist".into(), op: "has".into(), value: String::new() }); }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(l!("Порядок", "Order")).color(th().muted));
            egui::ComboBox::from_id_salt("ss").width(170.0).selected_text(SORTS.iter().find(|s| s.0 == l.sort).map(|s| tr(s.1)).unwrap_or("")).show_ui(ui, |ui| {
                for (s, name) in SORTS { ui.selectable_value(&mut l.sort, s.to_string(), tr(name)); }
            });
            ui.add_space(10.0);
            ui.label(RichText::new(l!("Не больше", "At most")).color(th().muted));
            ui.add(egui::DragValue::new(&mut l.limit).range(0..=5000).speed(1.0).custom_formatter(|n, _| if n == 0.0 { l!("всех", "all").to_string() } else { format!("{n:.0}") }));
        });
        ui.add_space(8.0);
        let n = { let s = self.store.lock().unwrap(); rules::eval(l, &s.lib).len() };
        ui.label(RichText::new(lf!("Сейчас подходит песен: {n}", "Songs that fit now: {n}")).color(th().muted));
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if pill(ui, l!("Сохранить", "Save"), true).clicked() {
                let mut l = l.clone();
                if l.name.trim().is_empty() { l.name = smart_title(&l); }
                acts.push(Act::SmartSave(l));
                *close = true;
            }
            if pill(ui, l!("Отмена", "Cancel"), false).clicked() { *close = true; }
        });
    }

    pub(crate) fn genres_page(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let (genres, decades) = { let s = self.store.lock().unwrap(); (rules::genres(&s.lib), rules::decades(&s.lib)) };
        ui.label(RichText::new(l!("КОЛЛЕКЦИЯ", "COLLECTION")).size(11.0).color(th().muted));
        ui.label(RichText::new(l!("Жанры и годы", "Genres and decades")).size(34.0).family(bold()).color(th().text));
        ui.label(RichText::new(l!("Из тегов твоих файлов. Песни с YouTube тегов жанра не имеют.", "From your files' tags. Songs from YouTube have no genre tags.")).color(th().muted));
        ui.add_space(12.0);
        let fr = ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(l!("\u{E30C} Найти жанр…", "\u{E30C} Find a genre…")).desired_width(360.0).margin(egui::Margin::symmetric(12, 8)));
        if std::mem::take(&mut self.focus_filter) { fr.request_focus(); }
        let q = self.filter.trim().to_lowercase();
        egui::ScrollArea::vertical().id_salt("genres").auto_shrink([false, false]).show(ui, |ui| {
            if genres.is_empty() && decades.is_empty() {
                ui.add_space(14.0);
                ui.label(RichText::new(l!("В тегах файлов нет ни жанров, ни годов. Их можно найти через MusicBrainz: выдели песни → «Теги MusicBrainz».", "Your files' tags have no genres or years. MusicBrainz can find them: select songs → “MusicBrainz tags”.")).color(th().muted));
            }
            let chips = |ui: &mut egui::Ui, items: Vec<(String, String, usize)>, acts: &mut Vec<Act>| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    for (rule, name, n) in items {
                        if pill(ui, &format!("{name}  ·  {n}"), false).clicked() { acts.push(Act::View(View::Smart(rule))); }
                    }
                });
            };
            if !genres.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new(l!("Жанры", "Genres")).size(19.0).family(bold()).color(th().text));
                ui.add_space(8.0);
                chips(ui, genres.into_iter().filter(|(g, _)| q.is_empty() || g.to_lowercase().contains(&q)).map(|(g, n)| (format!("genre:{g}"), g, n)).collect(), acts);
            }
            if !decades.is_empty() && q.is_empty() {
                ui.add_space(22.0);
                ui.label(RichText::new(l!("Десятилетия", "Decades")).size(19.0).family(bold()).color(th().text));
                ui.add_space(8.0);
                chips(ui, decades.into_iter().map(|(d, n)| (format!("decade:{d}"), lf!("{d}-е", "{d}s"), n)).collect(), acts);
            }
            ui.add_space(30.0);
        });
    }

    /// Genre and year for songs imported before Wavy read them: once, on a thread.
    pub(crate) fn backfill_tags(&self, files: Vec<(String, PathBuf)>) {
        let store = self.store.clone();
        if files.is_empty() { return; }
        std::thread::Builder::new().name("tags".into()).spawn(move || {
            let found = files.into_iter().filter_map(|(id, p)| wavy_core::local::genre_year(&p).map(|(g, y)| (id, g, y))).collect();
            store.lock().unwrap().refresh_tags(found);
        }).ok();
    }
}

/// A name for a list saved without one: its first filled rule ("Genre: Rock").
fn smart_title(l: &SmartList) -> String {
    l.rules.iter().find(|r| !r.value.trim().is_empty())
        .map(|r| format!("{}: {}", FIELDS.iter().find(|f| f.0 == r.field).map(|f| tr(f.1)).unwrap_or(""), r.value.trim()))
        .unwrap_or_else(|| l!("Умный плейлист", "Smart playlist").to_string())
}
