//! First run: what the Library page shows while there's no music at all. Language and theme on the spot, then
//! the ways to bring music in (a watched folder, a playlist link, YouTube search, a music server, anime).
use super::*;

impl App {
    /// Whether the library has nothing yet (no tracks, playlists or anime): then the Library page welcomes.
    pub(crate) fn library_is_new(&self) -> bool {
        let s = self.store.lock().unwrap();
        s.lib.tracks.is_empty() && s.lib.playlists.is_empty() && s.lib.podcasts.is_empty() && s.lib.settings.subsonic.url.is_empty()
    }

    pub(crate) fn welcome(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let s = self.settings();
        egui::ScrollArea::vertical().id_salt("welcome").auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(16.0);
            ui.label(RichText::new(l!("Добро пожаловать в Wavy", "Welcome to Wavy")).size(30.0).family(bold()).color(th().text));
            ui.label(RichText::new(l!("Пара секунд на настройку — и музыку можно слушать.", "A few seconds of setup, then on to the music.")).color(th().muted));
            ui.add_space(18.0);
            // language and theme, right here
            egui::Grid::new("welcome-look").num_columns(2).spacing([16.0, 12.0]).show(ui, |ui| {
                ui.label(RichText::new(l!("Язык", "Language")).color(th().text).family(semi()));
                ui.horizontal(|ui| {
                    for (code, name) in [("en", "English"), ("ru", "Русский")] {
                        let on = if code == "ru" { s.lang == "ru" } else { s.lang != "ru" };
                        if ui.selectable_label(on, name).clicked() && !on { acts.push(Act::Settings(json!({"lang": code}))); }
                    }
                });
                ui.end_row();
                ui.label(RichText::new(l!("Тема", "Theme")).color(th().text).family(semi()));
                ui.horizontal_wrapped(|ui| {
                    for (id, name, p) in theme::THEMES {
                        let on = s.theme == *id;
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                        let resp = resp.on_hover_text(wavy_core::i18n::tr(name));
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, wavy_core::i18n::tr(name)));
                        ui.painter().circle_filled(r.center(), 14.0, p.bg);
                        ui.painter().circle_stroke(r.center(), 14.0, Stroke::new(if on { 2.5 } else { 1.0 }, if on { th().accent } else { th().line }));
                        ui.painter().circle_filled(r.center(), 6.0, p.accent);
                        if resp.clicked() && !on { acts.push(Act::Settings(json!({"theme": id}))); }
                    }
                });
                ui.end_row();
            });
            ui.add_space(22.0);
            ui.label(RichText::new(l!("Где твоя музыка?", "Where's your music?")).size(18.0).family(semi()).color(th().text));
            ui.add_space(8.0);
            let cards: [(&str, &str, &str, &str, Act); 5] = [
                ("\u{E25A}", l!("Папка на компьютере", "A folder on this computer"),
                 l!("Wavy добавит всё из неё и будет сам подхватывать новые файлы", "Wavy adds everything in it and picks up new files by itself"),
                 l!("Выбрать папку…", "Choose a folder…"), Act::WatchAdd),
                ("\u{E2E2}", l!("Плейлист по ссылке", "A playlist link"),
                 l!("YouTube, YouTube Music или Spotify — песни найдутся на YouTube", "YouTube, YouTube Music or Spotify: the songs are found on YouTube"),
                 l!("Вставить ссылку…", "Paste a link…"), Act::Modal(Modal::ImportUrl { url: String::new(), into: false, busy: false, err: None })),
                ("\u{E30C}", l!("Поиск", "Search"),
                 l!("Найди любую песню или исполнителя на YouTube и YouTube Music", "Find any song or artist on YouTube and YouTube Music"),
                 l!("Искать", "Search"), Act::View(View::Search)),
                ("\u{E2A0}", l!("Свой музыкальный сервер", "Your own music server"),
                 l!("Navidrome, Jellyfin, Airsonic и другие с Subsonic API", "Navidrome, Jellyfin, Airsonic and others with the Subsonic API"),
                 l!("Подключить…", "Connect…"), Act::Modal(Modal::Settings { client_id: s.discord.client_id.clone(), port: s.overlay.port.to_string(), sp_id: s.spotify.client_id.clone(), sp_secret: s.spotify.client_secret.clone() })),
                ("\u{E754}", l!("Аниме", "Anime"),
                 l!("Серии с диска: продолжение с места остановки, субтитры, пропуск опенингов", "Episodes from disk: resume, subtitles, skipping openings"),
                 l!("Открыть", "Open"), Act::View(View::Anime)),
            ];
            let w = ((ui.available_width() - 12.0) / 2.0).clamp(220.0, 440.0);
            egui::Grid::new("welcome-cards").num_columns(2).spacing([12.0, 12.0]).show(ui, |ui| {
                for (i, (icon, title, text, button, act)) in cards.into_iter().enumerate() {
                    egui::Frame::new().fill(th().bg2).stroke(Stroke::new(1.0, th().line)).corner_radius(12).inner_margin(14).show(ui, |ui| {
                        ui.set_width(w - 28.0);
                        ui.set_min_height(84.0);
                        ui.horizontal_top(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                            glyph(ui.painter(), r.center(), icon, FontId::proportional(24.0), th().accent);
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(title).family(semi()).color(th().text));
                                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(th().muted)).wrap());
                                ui.add_space(6.0);
                                if pill(ui, button, i == 0).clicked() { acts.push(act); }
                            });
                        });
                    });
                    if i % 2 == 1 { ui.end_row(); }
                }
            });
            ui.add_space(18.0);
            ui.label(RichText::new(l!("Файлы и папки можно в любой момент просто перетащить в окно.", "You can also drag files and folders into the window at any time.")).color(th().muted));
            ui.horizontal(|ui| {
                if ui.link(l!("Что умеет Wavy и все настройки (F1)", "What Wavy can do, and every setting (F1)")).clicked() { acts.push(Act::Docs("customization.md".into())); }
            });
        });
    }
}
