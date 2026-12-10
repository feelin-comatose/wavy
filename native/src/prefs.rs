//! Settings → Look, Behavior and Shuffle sections (docs/customization.md, docs/shuffle.md).
//! Every change goes through `Act::Settings`, which deep-merges camelCase JSON into the settings,
//! so "reset" writes every default explicitly.

use super::*;

/// One slider row: label, value, range; pushes the new value under `{group: {key: v}}`.
fn slider(ui: &mut egui::Ui, acts: &mut Vec<Act>, label: &str, group: &str, key: &str, v: f32, range: std::ops::RangeInclusive<f32>, step: f64, fmt: impl Fn(f64) -> String) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(th().text));
        let mut x = v.clamp(*range.start(), *range.end());
        if ui.add(egui::Slider::new(&mut x, range).step_by(step).custom_formatter(|v, _| fmt(v))).changed() { acts.push(Act::Settings(json!({ group: { key: x } }))); }
    });
}

fn check(ui: &mut egui::Ui, acts: &mut Vec<Act>, label: &str, group: &str, key: &str, v: bool) {
    let mut x = v;
    if ui.checkbox(&mut x, label).changed() { acts.push(Act::Settings(json!({ group: { key: x } }))); }
}

fn hint(ui: &mut egui::Ui, t: &str) { ui.label(RichText::new(t).color(th().muted).size(12.0)); }

/// A row of choices; `cur` falls back to the first one when unknown.
fn choice(ui: &mut egui::Ui, acts: &mut Vec<Act>, label: &str, group: &str, key: &str, cur: &str, opts: &[(&str, &str)]) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(label).color(th().text));
        let known = opts.iter().any(|o| o.0 == cur);
        for (i, (k, name)) in opts.iter().enumerate() {
            if ui.selectable_label(*k == cur || (!known && i == 0), *name).clicked() { acts.push(Act::Settings(json!({ group: { key: k } }))); }
        }
    });
}

fn reset_link(ui: &mut egui::Ui, acts: &mut Vec<Act>, group: &str, differs: bool, default: serde_json::Value) {
    if differs && ui.link(l!("сбросить раздел", "reset this section")).clicked() { acts.push(Act::Settings(json!({ group: default }))); }
}

impl App {
    pub(crate) fn look_settings_ui(&self, ui: &mut egui::Ui, s: &wavy_core::store::Settings, acts: &mut Vec<Act>) {
        let o = &s.look;
        let pct = |v: f64| format!("{:.0}%", v * 100.0);
        slider(ui, acts, l!("Размер интерфейса", "Interface size"), "look", "uiScale", o.ui_scale, 0.8..=1.6, 0.05, pct);
        check(ui, acts, l!("Компактный список треков (больше песен на экране)", "Compact track list (more songs on screen)"), "look", "compactRows", o.compact_rows);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(l!("В списках показывать:", "Show in lists:")).color(th().text));
            check(ui, acts, l!("обложки", "covers"), "look", "showCovers", o.show_covers);
            check(ui, acts, l!("номера", "numbers"), "look", "showNumbers", o.show_numbers);
            check(ui, acts, l!("альбом", "album"), "look", "showAlbum", o.show_album);
            check(ui, acts, l!("длительность", "duration"), "look", "showDuration", o.show_duration);
        });
        // sidebar sections: unchecking hides one
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(l!("В боковой панели:", "In the sidebar:")).color(th().text));
            let all: [(&str, &str); 11] = [("albums", l!("Альбомы", "Albums")), ("artists", l!("Исполнители", "Artists")), ("folders", l!("Папки", "Folders")), ("liked", l!("Любимое", "Liked")), ("recap", l!("Итоги", "Recap")), ("search", l!("Поиск", "Search")),
                ("foryou", l!("Для тебя", "For you")), ("anime", l!("Аниме", "Anime")), ("podcasts", l!("Подкасты", "Podcasts")), ("books", l!("Аудиокниги", "Audiobooks")), ("smart", l!("Умные плейлисты", "Smart playlists"))];
            for (k, name) in all {
                let mut on = !o.hidden(k);
                if ui.checkbox(&mut on, name).changed() {
                    let mut hidden: Vec<String> = o.hidden_nav.iter().filter(|x| *x != k).cloned().collect();
                    if !on { hidden.push(k.to_string()); }
                    // a list replaces the old one when merged (only objects merge key by key)
                    acts.push(Act::Settings(json!({"look": {"hiddenNav": hidden}})));
                }
            }
        });
        choice(ui, acts, l!("При запуске открывать:", "Open at startup:"), "look", "startView", &o.start_view, &[("library", l!("Библиотека", "Library")), ("liked", l!("Любимое", "Liked")),
            ("albums", l!("Альбомы", "Albums")), ("artists", l!("Исполнители", "Artists")), ("folders", l!("Папки", "Folders")), ("foryou", l!("Для тебя", "For you")), ("anime", l!("Аниме", "Anime")), ("podcasts", l!("Подкасты", "Podcasts")), ("books", l!("Аудиокниги", "Audiobooks")), ("search", l!("Поиск", "Search")), ("recap", l!("Итоги", "Recap"))]);
        slider(ui, acts, l!("Ширина боковой панели", "Sidebar width"), "look", "sidebarWidth", o.sidebar_width, 190.0..=320.0, 2.0, |v| format!("{v:.0} px"));
        check(ui, acts, l!("В плеере — сколько осталось («-2:31») вместо длины (или клик по времени)", "Player shows the time left (“-2:31”) instead of the length (or click the time)"), "look", "remainingTime", o.remaining_time);
        slider(ui, acts, l!("Размер текста песен", "Lyrics text size"), "look", "lyricsSize", o.lyrics_size, 12.0..=28.0, 1.0, |v| format!("{v:.0}"));
        ui.horizontal(|ui| {
            if ui.link(l!("Все настройки — описание", "All settings explained")).clicked() { acts.push(Act::Docs("customization.md".into())); }
            let d = wavy_core::store::Look::default();
            reset_link(ui, acts, "look", *o != d, serde_json::to_value(d).unwrap_or_default());
        });
    }

    pub(crate) fn behavior_settings_ui(&self, ui: &mut egui::Ui, s: &wavy_core::store::Settings, acts: &mut Vec<Act>) {
        let o = &s.behavior;
        slider(ui, acts, l!("←/→ перематывают на", "←/→ seek by"), "behavior", "seekStep", o.seek_step, 1.0..=60.0, 1.0, |v| lf!("{v:.0} с", "{v:.0} s"));
        slider(ui, acts, l!("↑/↓ меняют громкость на", "↑/↓ change the volume by"), "behavior", "volumeStep", o.volume_step, 1.0..=25.0, 1.0, |v| format!("{v:.0}%"));
        slider(ui, acts, l!("«Назад» перезапускает песню, если прошло больше", "“Previous” restarts the song after"), "behavior", "prevRestartSec", o.prev_restart_sec, 0.0..=15.0, 1.0,
            |v| if v == 0.0 { l!("никогда", "never").into() } else { lf!("{v:.0} с", "{v:.0} s") });
        hint(ui, l!("0 — «Назад» всегда включает предыдущую песню.", "0 — “Previous” always goes to the previous song."));
        ui.horizontal(|ui| {
            ui.label(RichText::new(l!("Песня в списке включается:", "A song in a list plays on:")).color(th().text));
            if ui.selectable_label(!o.single_click_play, l!("двойным кликом", "double click")).clicked() { acts.push(Act::Settings(json!({"behavior": {"singleClickPlay": false}}))); }
            if ui.selectable_label(o.single_click_play, l!("одним кликом", "single click")).clicked() { acts.push(Act::Settings(json!({"behavior": {"singleClickPlay": true}}))); }
        });
        hint(ui, l!("С одним кликом выделять можно с Ctrl/Shift или правым кликом.", "With single click, select with Ctrl/Shift or a right click."));
        choice(ui, acts, l!("При запуске очередь с прошлого раза:", "At startup, last time's queue:"), "behavior", "resumeOnStart", &o.resume_on_start,
            &[("paused", l!("на паузе", "paused")), ("play", l!("сразу играет", "plays right away")), ("off", l!("не восстанавливать", "don't restore"))]);
        slider(ui, acts, l!("Прослушивание засчитывается после", "A play counts after"), "behavior", "countPlayAfter", o.count_play_after, 5.0..=240.0, 5.0, |v| lf!("{v:.0} с", "{v:.0} s"));
        hint(ui, l!("Для «Часто слушаю», истории, итогов и умных плейлистов. Last.fm считает по своим правилам.", "For Most played, history, Recap and smart playlists. Last.fm counts by its own rules."));
        let d = wavy_core::store::Behavior::default();
        reset_link(ui, acts, "behavior", *o != d, serde_json::to_value(d).unwrap_or_default());
    }

    /// Settings → Shuffle (docs/shuffle.md). Every change goes through `Act::Settings({"shuffleOpts": …})`.
    pub(crate) fn shuffle_settings_ui(&self, ui: &mut egui::Ui, s: &wavy_core::store::Settings, acts: &mut Vec<Act>) {
        let o = &s.shuffle_opts;
        let mut set = |v: serde_json::Value| acts.push(Act::Settings(json!({ "shuffleOpts": v })));
        let hint = |ui: &mut egui::Ui, t: &str| { ui.label(RichText::new(t).color(th().muted).size(12.0)); };
        ui.horizontal(|ui| {
            ui.label(RichText::new(l!("Режим", "Mode")).color(th().text));
            if ui.selectable_label(o.mode != "random", l!("Умный", "Smart")).clicked() { set(json!({"mode": "smart"})); }
            if ui.selectable_label(o.mode == "random", l!("Обычный случайный", "Plain random")).clicked() { set(json!({"mode": "random"})); }
        });
        hint(ui, if o.mode == "random" { l!("Любой порядок равновероятен — песни одного исполнителя могут идти подряд.", "Every order is equally likely — one artist's songs can come in a row.") }
            else { l!("Как в Spotify: песни одного исполнителя и альбома разнесены по всей очереди.", "Like Spotify: one artist's and one album's songs are spread across the queue.") });
        ui.add_enabled_ui(o.mode != "random", |ui| {
            let mut v = o.spread_artists;
            if ui.checkbox(&mut v, l!("Разносить песни одного исполнителя", "Keep one artist's songs apart")).changed() { set(json!({"spreadArtists": v})); }
            let mut v = o.spread_albums;
            if ui.checkbox(&mut v, l!("Разносить песни одного альбома", "Keep one album's songs apart")).changed() { set(json!({"spreadAlbums": v})); }
            let mut v = o.main_artist_only;
            if ui.checkbox(&mut v, l!("«A feat. B» и «A, B» считать исполнителем A", "Count “A feat. B” and “A, B” as artist A")).changed() { set(json!({"mainArtistOnly": v})); }
            ui.horizontal(|ui| {
                ui.label(RichText::new(l!("Случайность", "Randomness")).color(th().text));
                let mut r = o.randomness.clamp(0.0, 1.0);
                if ui.add(egui::Slider::new(&mut r, 0.0..=1.0).step_by(0.05).custom_formatter(|v, _| format!("{:.0}%", v * 100.0))).changed() { set(json!({"randomness": r})); }
            });
            hint(ui, l!("0% — песни расставлены строго через равные промежутки, 100% — свободнее.", "0% — songs are placed at strictly even gaps, 100% — looser."));
        });
        let mut v = o.separate_versions;
        if ui.checkbox(&mut v, l!("Не ставить подряд версии одной песни (live, remix, кавер)", "Don't play versions of one song in a row (live, remix, cover)")).changed() { set(json!({"separateVersions": v})); }
        ui.horizontal(|ui| {
            ui.label(RichText::new(l!("Недавно игравшие — в конец, часов:", "Recently played go last, hours:")).color(th().text));
            let mut h = o.recent_hours;
            if ui.add(egui::DragValue::new(&mut h).range(0..=168)).changed() { set(json!({"recentHours": h})); }
            hint(ui, if h == 0 { l!("(выключено)", "(off)") } else { "" });
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(l!("Чаще в начале:", "Earlier in the queue:")).color(th().text));
            for (k, name) in [("none", l!("ничего", "nothing")), ("liked", l!("лайкнутые", "liked")), ("unplayed", l!("редко слушанные", "rarely played")), ("top", l!("любимые по прослушиваниям", "most played"))] {
                if ui.selectable_label(o.favor == k || (k == "none" && !["liked", "unplayed", "top"].contains(&o.favor.as_str())), name).clicked() { set(json!({"favor": k})); }
            }
        });
        if o.favor != "none" {
            ui.horizontal(|ui| {
                ui.label(RichText::new(l!("Насколько сильно", "How strongly")).color(th().muted));
                let mut f = o.favor_strength.clamp(0.0, 1.0);
                if ui.add(egui::Slider::new(&mut f, 0.0..=1.0).step_by(0.05).custom_formatter(|v, _| format!("{:.0}%", v * 100.0))).changed() { set(json!({"favorStrength": f})); }
            });
        }
        let mut v = o.reshuffle_on_repeat;
        if ui.checkbox(&mut v, l!("При повторе очереди — новый порядок каждый круг", "With repeat all — a new order every time round")).changed() { set(json!({"reshuffleOnRepeat": v})); }
        let mut v = o.restore_order;
        if ui.checkbox(&mut v, l!("Выключил перемешивание — вернуть исходный порядок", "Turning shuffle off brings back the original order")).changed() { set(json!({"restoreOrder": v})); }
        ui.horizontal(|ui| {
            ui.label(RichText::new(l!("Добавленное в очередь:", "Added to the queue:")).color(th().text));
            for (k, name) in [("end", l!("в конец", "at the end")), ("random", l!("в случайные места", "at random spots")), ("reshuffle", l!("перемешать всё заново", "reshuffle everything"))] {
                if ui.selectable_label(o.added == k || (k == "end" && !["random", "reshuffle"].contains(&o.added.as_str())), name).clicked() { set(json!({"added": k})); }
            }
        });
        hint(ui, l!("«Играть далее» всегда играет следующим.", "“Play next” always plays next."));
        ui.horizontal(|ui| {
            if ui.link(l!("Как это работает", "How it works")).clicked() { acts.push(Act::Docs("shuffle.md".into())); }
            if *o != wavy_core::shuffle::ShuffleOpts::default() && ui.link(l!("сбросить", "reset")).clicked() {
                // settings merge, so reset writes every default explicitly
                acts.push(Act::Settings(json!({ "shuffleOpts": serde_json::to_value(wavy_core::shuffle::ShuffleOpts::default()).unwrap() })));
            }
        });
    }

}
