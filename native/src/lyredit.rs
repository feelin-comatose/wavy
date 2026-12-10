//! The lyrics editor in the Lyrics panel: paste or fix the words, then sync them line by line while the
//! song plays (Enter as each line starts). Saved as LRC (`wavy_core::lyrics::save`).
use super::*;
use wavy_core::lyrics;

pub(crate) struct Editor {
    pub(crate) id: String,
    /// (time, text); None — not synced yet
    lines: Vec<(Option<f64>, String)>,
    /// the line Enter stamps next
    at: usize,
    /// Some — editing the words as text
    text: Option<String>,
    scroll: bool,
}

impl Editor {
    pub(crate) fn new(id: String, l: Option<&lyrics::Lyrics>) -> Self {
        let lines: Vec<(Option<f64>, String)> = match l {
            Some(l) if !l.synced.is_empty() => l.synced.iter().map(|(t, s)| (Some(*t), s.clone())).collect(),
            Some(l) => l.plain.lines().map(|s| (None, s.trim().to_string())).collect(),
            None => vec![],
        };
        // nothing timed yet: start with the words
        let text = lines.iter().all(|l| l.0.is_none()).then(|| lines.iter().map(|l| l.1.as_str()).collect::<Vec<_>>().join("\n"));
        Self { id, lines, at: 0, text, scroll: true }
    }

    /// Back from the text: lines whose words didn't change keep their time.
    fn take_text(&mut self, text: &str) {
        let old = std::mem::take(&mut self.lines);
        self.lines = text.lines().map(str::trim).enumerate().map(|(i, s)| (old.get(i).filter(|o| o.1 == s).and_then(|o| o.0), s.to_string())).collect();
        while self.lines.last().is_some_and(|l| l.1.is_empty()) { self.lines.pop(); }
        self.at = self.lines.iter().position(|l| l.0.is_none()).unwrap_or(0);
        self.scroll = true;
    }
}

impl App {
    /// Open the editor for the song playing, from the lyrics found for it (if any).
    pub(crate) fn lyrics_edit_open(&mut self) {
        let Some(t) = &self.current else { return };
        let found = self.lyrics.as_ref().filter(|l| l.0 == t.id).and_then(|l| l.1.as_ref()).and_then(|r| r.as_ref().ok());
        self.lyr_edit = Some(Editor::new(t.id.clone(), found));
    }

    /// The editor in place of the lyrics. Returns false when it's not open for this song.
    pub(crate) fn lyrics_edit_ui(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) -> bool {
        let Some(cur) = self.current.as_ref().map(|t| t.id.clone()) else { return false };
        let Some(mut ed) = self.lyr_edit.take() else { return false };
        if ed.id != cur { return false; } // another song started: the draft is dropped
        let pos = self.audio.position();
        let mut close = false;
        if let Some(mut text) = ed.text.take() {
            let text = &mut text;
            let mut to_sync = false;
            ui.label(RichText::new(l!("Вставь или поправь слова — по строке на строку песни. Потом синхронизируем.", "Paste or fix the words, one line per sung line. Syncing comes next.")).color(th().muted).size(12.5));
            ui.add_space(4.0);
            let h = (ui.available_height() - 50.0).max(120.0);
            egui::ScrollArea::vertical().max_height(h).show(ui, |ui| {
                ui.add_sized([ui.available_width(), h], egui::TextEdit::multiline(text).hint_text(l!("Слова песни…", "The song's words…")));
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let t = text.clone();
                if ui.add_enabled(!t.trim().is_empty(), pill_btn(l!("Синхронизировать →", "Sync →"), true)).clicked() { to_sync = true; }
                if pill(ui, l!("Сохранить без времени", "Save without timing"), false).on_hover_text(l!("Просто текст, без подсветки строк", "Just the words, no line highlighting")).clicked() {
                    acts.push(Act::LyricsSave(ed.id.clone(), t.lines().map(|s| (None, s.trim().to_string())).collect()));
                    close = true;
                }
                if ui.link(l!("Отмена", "Cancel")).clicked() { close = true; }
            });
            if to_sync { ed.take_text(text); } else { ed.text = Some(text.clone()); }
        } else {
            let n = ed.lines.len();
            let timed = ed.lines.iter().filter(|l| l.0.is_some()).count();
            ui.label(RichText::new(l!("Включи песню и жми Enter (или «Отметить»), когда начинается подсвеченная строка.", "Play the song and press Enter (or “Mark”) as the highlighted line starts.")).color(th().muted).size(12.5));
            ui.add_space(4.0);
            let typing = ui.ctx().memory(|m| m.focused().is_some());
            let (enter, back) = ui.input(|i| (!typing && i.key_pressed(egui::Key::Enter), !typing && i.key_pressed(egui::Key::Backspace)));
            ui.horizontal_wrapped(|ui| {
                if (ui.add_enabled(ed.at < n, pill_btn(l!("⏎  Отметить", "⏎  Mark"), true)).clicked() || enter) && ed.at < n {
                    ed.lines[ed.at].0 = Some(pos);
                    // a later line marked earlier than this one is out of order: let it be re-marked
                    for l in ed.lines.iter_mut().skip(ed.at + 1) { if l.0.is_some_and(|t| t < pos) { l.0 = None; } }
                    ed.at += 1;
                    ed.scroll = true;
                }
                if (ui.add_enabled(ed.at > 0, pill_btn(l!("Назад", "Back"), false)).on_hover_text(l!("Вернуться на строку назад (Backspace) и перемотать к ней", "Go back a line (Backspace) and rewind to it")).clicked() || back) && ed.at > 0 {
                    ed.at -= 1;
                    let t = ed.lines[ed.at].0.take();
                    if let Some(t) = t.or_else(|| ed.lines[..ed.at].iter().rev().find_map(|l| l.0)) { acts.push(Act::Seek((t - 2.0).max(0.0))); }
                    ed.scroll = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new(lf!("Отмечено {timed} из {n}", "Marked {timed} of {n}")).color(th().muted).size(12.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (label, d) in [("+0.1 s", 0.1), ("−0.1 s", -0.1)] {
                        if ui.small_button(label).on_hover_text(l!("Сдвинуть все отметки", "Shift every mark")).clicked() {
                            for l in ed.lines.iter_mut() { if let Some(t) = &mut l.0 { *t = (*t + d).max(0.0); } }
                        }
                    }
                    ui.label(RichText::new(l!("все:", "all:")).color(th().muted).size(12.0));
                });
            });
            ui.add_space(4.0);
            let h = (ui.available_height() - 50.0).max(120.0);
            let mut seek = None;
            egui::ScrollArea::vertical().max_height(h).auto_shrink([false, false]).show(ui, |ui| {
                for i in 0..n {
                    let here = i == ed.at;
                    let fill = if here { th().accent.gamma_multiply(0.18) } else { Color32::TRANSPARENT };
                    let r = egui::Frame::new().fill(fill).corner_radius(6).inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let stamp = ed.lines[i].0.map(lyrics::stamp).unwrap_or_else(|| "[--:--.--]".into());
                            if ui.add(egui::Label::new(RichText::new(stamp).monospace().size(12.0).color(if ed.lines[i].0.is_some() { th().accent } else { th().muted })).sense(Sense::click()))
                                .on_hover_text(l!("Перемотать сюда", "Seek here")).clicked() { seek = ed.lines[i].0; }
                            if let Some(t) = &mut ed.lines[i].0 {
                                if ui.small_button("−").on_hover_text("−0.1 s").clicked() { *t = (*t - 0.1).max(0.0); }
                                if ui.small_button("+").on_hover_text("+0.1 s").clicked() { *t += 0.1; }
                            }
                            let text = if ed.lines[i].1.is_empty() { "♪" } else { ed.lines[i].1.as_str() };
                            ui.add(egui::Label::new(RichText::new(text).color(if here { th().text } else { th().muted }).family(if here { semi() } else { egui::FontFamily::Proportional })).wrap());
                        });
                    }).response.interact(Sense::click());
                    if r.clicked() { ed.at = i; }
                    if here && ed.scroll { r.scroll_to_me(Some(Align::Center)); }
                }
                if ed.at >= n { ui.label(RichText::new(l!("Все строки отмечены — можно сохранять.", "Every line is marked — ready to save.")).color(th().accent)); }
            });
            ed.scroll = false;
            if let Some(t) = seek { acts.push(Act::Seek(t)); }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if pill(ui, l!("Сохранить", "Save"), true).clicked() { acts.push(Act::LyricsSave(ed.id.clone(), ed.lines.clone())); close = true; }
                if pill(ui, l!("Слова", "Words"), false).on_hover_text(l!("Поправить текст", "Fix the words")).clicked() { ed.text = Some(ed.lines.iter().map(|l| l.1.as_str()).collect::<Vec<_>>().join("\n")); }
                if ui.link(l!("Отмена", "Cancel")).clicked() { close = true; }
            });
            if self.audio.is_playing() { ui.ctx().request_repaint_after(Duration::from_millis(100)); }
        }
        if !close { self.lyr_edit = Some(ed); }
        true
    }

    pub(crate) fn lyrics_save(&mut self, id: &str, lines: Vec<(Option<f64>, String)>) {
        let Some(t) = self.track(id) else { return };
        match lyrics::save(&t, &lines, &wavy_core::data_dir().join("lyrics")) {
            Ok(p) => {
                self.lyrics = None; // read again: the panel shows what was saved
                let where_ = if p.extension().is_some_and(|e| e == "lrc") && t.is_local() && !t.is_cue() { l!("рядом с файлом песни", "next to the song's file") } else { l!("в Wavy", "in Wavy") };
                self.toast(lf!("Текст сохранён {where_}", "Lyrics saved {where_}"), false);
            }
            Err(e) => self.toast(lf!("Не удалось сохранить текст: {e}", "Couldn't save the lyrics: {e}"), true),
        }
    }
}
