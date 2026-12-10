//! "Audiobooks" page and audiobook playback (data: wavy_core::books): each book continues where it stopped,
//! chapters come from the file, and Previous/Next jump between chapters while a book plays.
//! Books are local tracks with `Track::book` set; they never count toward plays, Recap or scrobbling.
use super::*;
use wavy_core::books::{self, Book, Chapter};

#[derive(Default)]
pub(crate) struct Books {
    /// chapters read from files, by track id (empty: none in the file)
    chapters: HashMap<String, Vec<Chapter>>,
    reading: HashSet<String>,
    /// the playing book track was already marked finished during this listen
    ended: Option<String>,
}

pub(crate) enum BookMsg { Chapters(String, Vec<Chapter>) }

#[derive(Clone)]
pub(crate) enum BookAct {
    /// continue a book (key) where it stopped
    Continue(String),
    /// play a book (key) from this track and second
    At(String, String, f64),
    /// mark tracks as books (true) or music (false)
    Mark(Vec<String>, bool),
    /// a book (key): start over (false) or mark finished (true)
    Reset(String, bool),
}

/// "1 h 05 min" / "12 min".
fn hours(sec: f64) -> String {
    let m = (sec / 60.0).round() as u64;
    if m >= 60 { lf!("{} ч {:02} мин", "{} h {:02} min", m / 60, m % 60) } else { lf!("{} мин", "{} min", m) }
}

impl App {
    pub(crate) fn has_books(&self) -> bool { self.store.lock().unwrap().lib.tracks.values().any(|t| t.book) }

    pub(crate) fn book_msg(&mut self, m: BookMsg) {
        match m { BookMsg::Chapters(id, v) => { self.books.reading.remove(&id); self.books.chapters.insert(id, v); } }
    }

    /// Chapters of a track (read once in the background; empty until then).
    pub(crate) fn book_chapters(&mut self, t: &Track, ctx: &egui::Context) -> Vec<Chapter> {
        if let Some(v) = self.books.chapters.get(&t.id) { return v.clone(); }
        if !t.is_cue() && self.books.reading.insert(t.id.clone()) {
            if let Some(p) = t.path.clone() {
                let (tx, c, id) = (self.tx.clone(), ctx.clone(), t.id.clone());
                std::thread::Builder::new().name("chapters".into()).spawn(move || {
                    let _ = tx.send(Bg::Book(BookMsg::Chapters(id, books::chapters(Path::new(&p)))));
                    c.request_repaint();
                }).ok();
            }
        }
        vec![]
    }

    pub(crate) fn book_apply(&mut self, a: BookAct, ctx: &egui::Context) {
        match a {
            BookAct::Continue(key) => {
                let s = self.store.lock().unwrap();
                let Some(b) = books::books(&s.lib).into_iter().find(|b| b.key == key) else { return };
                let p = books::progress(&s.lib, &b);
                drop(s);
                let pos = if p.done { 0.0 } else { p.pos };
                let track = if p.done { b.tracks[0].clone() } else { p.track };
                self.book_apply(BookAct::At(key, track, pos), ctx);
            }
            BookAct::At(key, track, pos) => {
                let Some(b) = books::books(&self.store.lock().unwrap().lib).into_iter().find(|b| b.key == key) else { return };
                let i = b.tracks.iter().position(|t| *t == track).unwrap_or(0);
                if self.current.as_ref().is_some_and(|t| t.id == track) {
                    self.audio.seek(pos);
                    if !self.audio.is_playing() { self.apply(Act::TogglePlay, ctx); }
                    return;
                }
                self.book_save();
                self.resume = Some((track, pos, true));
                self.wave_on = false;
                self.play_list(b.tracks, i, false, ctx);
            }
            BookAct::Mark(ids, on) => {
                let n = ids.len();
                self.store.lock().unwrap().set_books(&ids, on);
                self.toast(if on { lf!("В аудиокнигах: {n}", "Moved to Audiobooks: {n}") } else { lf!("Снова в музыке: {n}", "Back in music: {n}") }, false);
            }
            BookAct::Reset(key, done) => {
                let mut s = self.store.lock().unwrap();
                if let Some(b) = books::books(&s.lib).into_iter().find(|b| b.key == key) { s.reset_book(&b.tracks, done); }
            }
        }
    }

    /// Remember where the playing book is (with the session save and before another track loads).
    pub(crate) fn book_save(&mut self) {
        let Some(t) = self.current.as_ref().filter(|t| t.book) else { return };
        let pos = self.resume.as_ref().filter(|r| r.0 == t.id).map(|r| r.1).unwrap_or_else(|| self.audio.position());
        if pos <= 0.0 || self.books.ended.as_deref() == Some(t.id.as_str()) { return; }
        let dur = if self.audio.duration > 0.0 { self.audio.duration } else { t.duration };
        self.store.lock().unwrap().set_book_pos(&t.id, pos, dur);
    }

    /// A track is about to load: save the old book's place, continue the new one where it stopped.
    pub(crate) fn book_before_load(&mut self, next: &Track) {
        if !self.loading { self.book_save(); }
        self.books.ended = None;
        if !next.book || self.resume.as_ref().is_some_and(|r| r.0 == next.id) { return; }
        let at = self.store.lock().unwrap().lib.bookmarks.get(&next.id).filter(|m| !m.done && m.pos > 5.0).map(|m| m.pos);
        if let Some(pos) = at { self.resume = Some((next.id.clone(), (pos - 3.0).max(0.0), true)); }
    }

    /// Every frame: a book track that reached its end is finished.
    pub(crate) fn book_tick(&mut self) {
        let Some(t) = self.current.clone().filter(|t| t.book && self.books.ended.as_deref() != Some(t.id.as_str())) else { return };
        let dur = if self.audio.duration > 0.0 { self.audio.duration } else { t.duration };
        let pos = self.audio.position();
        if self.audio.loaded && (wavy_core::podcast::near_end(pos, dur) && dur - pos < 2.0 || self.audio.finished()) {
            self.store.lock().unwrap().set_book_pos(&t.id, dur.max(pos), dur.max(pos));
            self.books.ended = Some(t.id.clone());
        }
    }

    /// Previous/Next while a book with chapters plays: jump between chapters. False — not a book, or past its last chapter.
    pub(crate) fn book_skip(&mut self, dir: i32, ctx: &egui::Context) -> bool {
        let Some(t) = self.current.clone().filter(|t| t.book) else { return false };
        let chs = self.book_chapters(&t, ctx);
        let pos = self.audio.position();
        let Some(i) = books::chapter_at(&chs, pos) else { return false };
        let to = if dir > 0 {
            match chs.get(i + 1) { Some(c) => c.start, None => return false }
        } else if pos - chs[i].start > 3.0 || i == 0 {
            if i == 0 && pos - chs[0].start <= 3.0 { return false; }
            chs[i].start
        } else { chs[i - 1].start };
        self.apply(Act::Seek(to), ctx);
        true
    }

    /// The playing chapter's title (shown under the book's title in the player).
    pub(crate) fn book_chapter_title(&mut self, ctx: &egui::Context) -> Option<String> {
        let t = self.current.clone().filter(|t| t.book)?;
        let chs = self.book_chapters(&t, ctx);
        books::chapter_at(&chs, self.audio.position()).map(|i| chs[i].title.clone())
    }

    /// Player bar: the chapter list of the playing book.
    pub(crate) fn book_button(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let Some(t) = self.current.clone().filter(|t| t.book) else { return };
        let chs = self.book_chapters(&t, ui.ctx());
        if chs.len() < 2 { return; }
        let cur = books::chapter_at(&chs, self.audio.position());
        let r = icon_btn(ui, "\u{E0EA}", 34.0, false).name(l!("Главы", "Chapters"));
        egui::Popup::menu(&r).show(|ui| {
            ui.set_min_width(260.0);
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                for (i, c) in chs.iter().enumerate() {
                    let text = format!("{}   {}", fmt_time(c.start), c.title);
                    if ui.selectable_label(cur == Some(i), text).clicked() { acts.push(Act::Seek(c.start)); ui.close(); }
                }
            });
        });
    }

    pub(crate) fn books_page(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let (list, progress): (Vec<Book>, Vec<books::Progress>) = {
            let s = self.store.lock().unwrap();
            let list = books::books(&s.lib);
            let p = list.iter().map(|b| books::progress(&s.lib, b)).collect();
            (list, p)
        };
        ui.label(RichText::new(l!("СЛУШАТЬ", "LISTEN")).size(11.0).color(th().muted));
        ui.label(RichText::new(l!("Аудиокниги", "Audiobooks")).size(34.0).family(bold()).color(th().text));
        ui.label(RichText::new(if list.is_empty() { l!("Пока пусто", "Nothing here yet").to_string() } else { lf!("Книг: {}", "{} book(s)", list.len()) }).color(th().muted));
        ui.add_space(12.0);
        if list.is_empty() {
            ui.label(RichText::new(l!("Файлы .m4b и файлы с жанром «Audiobook» попадают сюда сами. Любой свой трек можно перенести сюда из меню по правому клику: «Перенести в аудиокниги». Книга продолжается с того места, где остановилась, главы берутся из файла, а «Назад»/«Вперёд» прыгают по главам.", "Files in .m4b and files tagged with the \u{201C}Audiobook\u{201D} genre land here by themselves. Any of your own tracks can be moved here from its right-click menu: \u{201C}Move to Audiobooks\u{201D}. A book continues where it stopped, chapters come from the file, and Previous/Next jump between chapters.")).color(th().muted));
            return;
        }
        let cur = self.current.as_ref().map(|t| t.id.clone());
        egui::ScrollArea::vertical().id_salt("books").auto_shrink([false, false]).show(ui, |ui| {
            for (b, p) in list.iter().zip(&progress) {
                let playing = cur.as_ref().is_some_and(|c| b.tracks.contains(c));
                let row = ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                    match b.cover.as_ref().and_then(|c| self.thumbs.get(c, 128)) {
                        Some(t) => { egui::Image::new(&t).corner_radius(8).paint_at(ui, r); }
                        None => { ui.painter().rect_filled(r, 8, th().bg3); glyph(ui.painter(), r.center(), "\u{E0E6}", FontId::proportional(26.0), th().muted); }
                    }
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 160.0).max(160.0));
                        ui.add(egui::Label::new(RichText::new(&b.title).color(if playing { th().accent } else { th().text }).family(semi())).truncate());
                        let parts = if b.tracks.len() > 1 { lf!(" · {} файл(ов)", " · {} file(s)", b.tracks.len()) } else { String::new() };
                        ui.add(egui::Label::new(RichText::new(format!("{}{parts}", b.author)).color(th().muted).size(12.0)).truncate());
                        ui.add_space(4.0);
                        let frac = if b.duration > 0.0 { (p.listened / b.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
                        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(360.0), 4.0), Sense::hover());
                        ui.painter().rect_filled(r, 2, th().track);
                        ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width() * frac, 4.0)), 2, th().accent);
                        let state = if p.done { l!("Прослушана", "Finished").to_string() }
                            else if p.at == 0 { lf!("{} · не начата", "{} · not started", hours(b.duration)) }
                            else { lf!("Осталось {}", "{} left", hours((b.duration - p.listened).max(0.0))) };
                        ui.label(RichText::new(state).color(th().muted).size(12.0));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let label = if playing && self.audio.is_playing() { l!("\u{E39E}  Пауза", "\u{E39E}  Pause") } else if p.at > 0 && !p.done { l!("\u{E3D0}  Продолжить", "\u{E3D0}  Continue") } else { l!("\u{E3D0}  Слушать", "\u{E3D0}  Play") };
                        if pill(ui, label, !playing).clicked() {
                            acts.push(if playing { Act::TogglePlay } else { Act::Book(BookAct::Continue(b.key.clone())) });
                        }
                    });
                }).response.interact(Sense::click());
                row.context_menu(|ui| {
                    if ui.button(l!("Начать сначала", "Start over")).clicked() { acts.push(Act::Book(BookAct::Reset(b.key.clone(), false))); ui.close(); }
                    if !p.done && ui.button(l!("Отметить прослушанной", "Mark as finished")).clicked() { acts.push(Act::Book(BookAct::Reset(b.key.clone(), true))); ui.close(); }
                    if ui.button(l!("Вернуть в музыку", "Move back to music")).clicked() { acts.push(Act::Book(BookAct::Mark(b.tracks.clone(), false))); ui.close(); }
                });
                // chapters of the book playing now (or its files)
                if playing {
                    ui.indent(("book-ch", &b.key), |ui| self.book_contents(ui, b, acts));
                }
                ui.add_space(10.0);
            }
        });
    }

    /// Under the playing book: its chapters (one file) or its files with their chapters.
    fn book_contents(&mut self, ui: &mut egui::Ui, b: &Book, acts: &mut Vec<Act>) {
        let ctx = ui.ctx().clone();
        let cur = self.current.as_ref().map(|t| t.id.clone());
        let pos = self.audio.position();
        for id in &b.tracks {
            let Some(t) = self.track(id) else { continue };
            let chs = self.book_chapters(&t, &ctx);
            let here = cur.as_deref() == Some(id.as_str());
            if b.tracks.len() > 1 {
                let r = ui.selectable_label(here && chs.is_empty(), RichText::new(format!("{}  ·  {}", t.title, fmt_time(t.duration))).color(if here { th().text } else { th().muted }));
                if r.clicked() { acts.push(Act::Book(BookAct::At(b.key.clone(), id.clone(), 0.0))); }
            }
            if here || b.tracks.len() == 1 {
                let now = if here { books::chapter_at(&chs, pos) } else { None };
                for (i, c) in chs.iter().enumerate() {
                    let r = ui.selectable_label(now == Some(i), RichText::new(format!("{}   {}", fmt_time(c.start), c.title)).size(13.0));
                    if r.clicked() { acts.push(Act::Book(BookAct::At(b.key.clone(), id.clone(), c.start))); }
                }
            }
        }
    }
}
