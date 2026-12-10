//! Help: the guides from docs/*.md shown inside the app (View::Docs), in the interface's language.
//! Open with Act::Docs("customization.md#look") — a guide and an optional heading.

use super::*;
use wavy_core::markdown::{self, Block, Span};

/// (page id, Russian file, English file). The addon API exists in English only.
const PAGES: [(&str, &str, &str); 4] = [
    ("customization", include_str!("../../docs/customization.ru.md"), include_str!("../../docs/customization.md")),
    ("shuffle", include_str!("../../docs/shuffle.ru.md"), include_str!("../../docs/shuffle.md")),
    ("addons", include_str!("../../docs/addons.md"), include_str!("../../docs/addons.md")),
    ("listen-together", include_str!("../../docs/listen-together.ru.md"), include_str!("../../docs/listen-together.md")),
];

/// "shuffle.ru.md#где-это-хранится" → ("shuffle", Some("где-это-хранится")). A bare "#x" stays on `cur`.
pub(crate) fn resolve(target: &str, cur: &str) -> (String, Option<String>) {
    let (file, anchor) = target.split_once('#').map_or((target, None), |(f, a)| (f, Some(a.to_string())));
    let page = file.trim_end_matches(".md").trim_end_matches(".ru");
    let page = if page.is_empty() || !PAGES.iter().any(|p| p.0 == page) { cur } else { page };
    (page.to_string(), anchor)
}

fn source(page: &str) -> &'static str {
    let p = PAGES.iter().find(|p| p.0 == page).unwrap_or(&PAGES[0]);
    if wavy_core::i18n::en() { p.2 } else { p.1 }
}

/// Inline text: labels flow and wrap together inside a wrapped row. Returns a clicked link target.
fn inline(ui: &mut egui::Ui, text: &str, size: f32, color: Color32) -> Option<String> {
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
        for s in markdown::spans(text) {
            match s {
                Span::Text { text, bold: b, italic } => {
                    let mut r = RichText::new(text).size(size).color(color);
                    if b { r = r.family(bold()); }
                    if italic { r = r.italics(); }
                    ui.label(r);
                }
                Span::Code(c) => { ui.label(RichText::new(c).size(size - 1.0).code().color(th().text)); }
                Span::Link { text, target } => {
                    // underlined: in the default theme the accent is white like the text
                    let r = ui.link(RichText::new(text).size(size).color(th().accent).underline());
                    let r = if target.starts_with("http") { r.on_hover_text(&target) } else { r };
                    if r.clicked() { clicked = Some(target); }
                }
            }
        }
    });
    clicked
}

impl App {
    pub(crate) fn docs_page(&mut self, ui: &mut egui::Ui, page: &str, acts: &mut Vec<Act>) {
        // tabs: the three guides
        ui.horizontal(|ui| {
            ui.label(RichText::new(l!("\u{E3E8}  Справка", "\u{E3E8}  Help")).size(26.0).family(bold()).color(th().text));
            ui.add_space(16.0);
            for (id, name) in [("customization", l!("Все настройки", "All settings")), ("shuffle", l!("Перемешивание", "Shuffle")), ("listen-together", l!("Слушать вместе", "Listen together")), ("addons", l!("API аддонов (англ.)", "Addons API"))] {
                if pill(ui, name, page == id).clicked() && page != id { acts.push(Act::Docs(format!("{id}.md"))); }
            }
        });
        ui.add_space(10.0);
        let mut go: Option<String> = None;
        let anchor = self.docs_anchor.clone();
        let mut reached = false;
        egui::ScrollArea::vertical().id_salt(("docs", page)).auto_shrink([false, false]).show(ui, |ui| {
            // a readable line length on wide windows
            let w = ui.available_width().min(860.0);
            ui.set_max_width(w);
            for b in markdown::parse(source(page)) {
                match b {
                    Block::Heading(level, text, a) => {
                        ui.add_space(if level <= 2 { 14.0 } else { 8.0 });
                        let size = match level { 1 => 26.0, 2 => 19.0, _ => 16.0 };
                        let r = ui.label(RichText::new(text).size(size).family(bold()).color(th().text));
                        if anchor.as_deref() == Some(a.as_str()) { r.scroll_to_me(Some(Align::TOP)); reached = true; }
                        ui.add_space(4.0);
                    }
                    Block::Para(t) => { if let Some(l) = inline(ui, &t, 14.0, th().text) { go = Some(l); } ui.add_space(6.0); }
                    Block::List(ordered, items) => {
                        for (i, it) in items.iter().enumerate() {
                            ui.horizontal_top(|ui| {
                                let mark = if ordered { format!("{}.", i + 1) } else { "•".into() };
                                ui.add_sized([20.0, 18.0], egui::Label::new(RichText::new(mark).size(14.0).color(th().muted)));
                                ui.vertical(|ui| { ui.set_max_width(w - 26.0); if let Some(l) = inline(ui, it, 14.0, th().text) { go = Some(l); } });
                            });
                        }
                        ui.add_space(6.0);
                    }
                    Block::Table(head, rows) => {
                        let n = head.len().max(1);
                        // the first column holds names, a middle one short defaults; the last one gets the rest
                        let first = if n == 1 { w } else { (w * 0.28).min(240.0) };
                        let mid = if n >= 3 { 110.0 } else { 0.0 };
                        let last = (w - first - mid * (n.saturating_sub(2)) as f32 - 12.0 * n as f32).max(160.0);
                        let width = |c: usize| if c == 0 { first } else if c + 1 == n { last } else { mid };
                        egui::Frame::new().fill(th().bg2).corner_radius(10).inner_margin(10).show(ui, |ui| {
                            egui::Grid::new(ui.next_auto_id()).num_columns(n).striped(true).spacing([12.0, 8.0]).show(ui, |ui| {
                                for (c, h) in head.iter().enumerate() {
                                    ui.vertical(|ui| { ui.set_width(width(c)); ui.label(RichText::new(h).size(12.0).family(semi()).color(th().muted)); });
                                }
                                ui.end_row();
                                for row in &rows {
                                    for c in 0..n {
                                        let cell = row.get(c).map(String::as_str).unwrap_or("");
                                        ui.vertical(|ui| { ui.set_width(width(c)); if let Some(l) = inline(ui, cell, 13.5, th().text) { go = Some(l); } });
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                        ui.add_space(8.0);
                    }
                    Block::Code(code) => {
                        egui::Frame::new().fill(th().bg3).corner_radius(8).inner_margin(10).show(ui, |ui| {
                            ui.set_width(w - 20.0);
                            ui.label(RichText::new(code).size(12.5).code().color(th().text));
                        });
                        ui.add_space(8.0);
                    }
                }
            }
            ui.add_space(24.0);
        });
        if reached { self.docs_anchor = None; }
        if let Some(t) = go {
            if t.starts_with("http") { acts.push(Act::OpenUrl(t)); }
            else { let (p, a) = resolve(&t, page); acts.push(Act::Docs(format!("{p}.md{}", a.map(|a| format!("#{a}")).unwrap_or_default()))); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_links() {
        assert_eq!(resolve("shuffle.ru.md#где-это-хранится", "customization"), ("shuffle".into(), Some("где-это-хранится".into())));
        assert_eq!(resolve("#look", "customization"), ("customization".into(), Some("look".into())));
        assert_eq!(resolve("addons.md", "shuffle"), ("addons".into(), None));
        assert_eq!(resolve("nope.md", "shuffle"), ("shuffle".into(), None));
    }
}
