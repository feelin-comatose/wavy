//! Sound panel extras: headphone correction (AutoEq → the equalizer), the ReplayGain mode and
//! exclusive output (docs/customization.md#sound). Data: wavy_core::autoeq; output: wasapi.rs.
use super::*;
use wavy_core::autoeq::{self, Headphone, Profile};

/// How many search results the headphone list shows.
const SHOWN: usize = 40;

#[derive(Default)]
pub struct Hifi {
    /// the AutoEq headphone list (None — not loaded yet)
    list: Option<Result<Arc<Vec<Headphone>>, String>>,
    loading: bool,
    query: String,
    /// the profile being downloaded
    picking: Option<String>,
    /// the list just arrived: bring it into view
    scroll: bool,
}

pub enum Cmd {
    /// download the headphone list (on first search)
    LoadIndex,
    /// load this headphone's correction into the equalizer
    Pick(Headphone),
    /// reopen the current song (exclusive mode switched on or off)
    Reload,
}

pub enum Msg {
    Index(Result<Vec<Headphone>, String>),
    Profile(Headphone, Result<Profile, String>),
}

impl App {
    pub(crate) fn hifi_act(&mut self, c: Cmd, ctx: &egui::Context) {
        match c {
            Cmd::LoadIndex => {
                if self.hifi.loading || matches!(self.hifi.list, Some(Ok(_))) { return; }
                self.hifi.loading = true;
                self.hifi.list = None;
                let (tx, c) = (self.tx.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(Bg::Hifi(Msg::Index(autoeq::index(&wavy_core::data_dir()))));
                    c.request_repaint();
                });
            }
            Cmd::Pick(h) => {
                if self.hifi.picking.is_some() { return; }
                self.hifi.picking = Some(h.name.clone());
                let (tx, c) = (self.tx.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let r = autoeq::profile(&h);
                    let _ = tx.send(Bg::Hifi(Msg::Profile(h, r)));
                    c.request_repaint();
                });
            }
            Cmd::Reload => {
                let (pos, playing) = (self.audio.position(), self.audio.is_playing());
                if let Some(t) = self.current.clone().filter(|t| t.is_local() && !t.video) {
                    self.resume = Some((t.id, pos, playing));
                    self.load_current(ctx);
                }
            }
        }
    }

    pub(crate) fn hifi_msg(&mut self, m: Msg) {
        match m {
            Msg::Index(r) => {
                self.hifi.loading = false;
                self.hifi.list = Some(r.map(Arc::new));
                self.hifi.scroll = true;
            }
            Msg::Profile(h, r) => {
                self.hifi.picking = None;
                match r {
                    Ok(p) => {
                        self.store.lock().unwrap().patch_settings(&json!({"eq": p.bands, "eqOn": true,
                            "hifi": {"headphones": h.name, "headphonesSource": h.source, "preamp": p.preamp}}));
                        self.hifi.query.clear();
                        self.toast(lf!("Коррекция для {} загружена в эквалайзер", "Correction for {} loaded into the equalizer", h.name), false);
                    }
                    Err(e) => self.toast(lf!("AutoEq: {e}", "AutoEq: {e}"), true),
                }
            }
        }
    }

    /// Before a file starts: exclusive output (local music only) and which ReplayGain tag to use.
    pub(crate) fn prepare_output(&mut self) {
        let s = self.settings();
        let cur = self.current.clone();
        // a CUE song is a slice of a bigger file: the exclusive output plays whole files only
        self.audio.exclusive = wasapi::SUPPORTED && s.hifi.exclusive && cur.as_ref().is_some_and(|t| t.is_local() && !t.video && !t.is_cue());
        self.audio.span = cur.as_ref().filter(|t| t.is_cue()).map(|t| (t.offset, t.duration));
        let near = |i: Option<usize>| i.and_then(|i| self.queue.get(i)).and_then(|id| self.track(id));
        let (prev, next) = (near(self.qi.checked_sub(1)), near(self.qi.checked_add(1)));
        self.audio.rg_album = cur.as_ref().is_some_and(|t| wavy_core::local::album_gain(&s.hifi.replay_gain, t, prev.as_ref(), next.as_ref()));
    }

    /// Output: exclusive mode (Windows only).
    pub(crate) fn exclusive_ui(&mut self, ui: &mut egui::Ui, s: &wavy_core::store::Settings, acts: &mut Vec<Act>) {
        if !wasapi::SUPPORTED { return; }
        let mut ex = s.hifi.exclusive;
        if ui.checkbox(&mut ex, l!("Монопольный режим (bit-perfect)", "Exclusive mode (bit-perfect)")).on_hover_text(l!(
            "Песни с компьютера идут в устройство напрямую, в своей частоте и разрядности, мимо микшера Windows. Пока играет Wavy, другие программы на этом устройстве не слышно. Если устройство не принимает формат файла, песня играет как обычно.",
            "Songs from your computer go straight to the device, at their own sample rate and bit depth, bypassing the Windows mixer. While Wavy plays, other programs can't be heard on this device. If the device doesn't take the file's format, the song plays as usual.")).changed() {
            acts.push(Act::Settings(json!({"hifi": {"exclusive": ex}})));
            acts.push(Act::Hifi(Cmd::Reload));
        }
        if s.hifi.exclusive {
            let line = match self.audio.exclusive_format() {
                Some(f) => lf!("Сейчас: {f}. Выключены эквалайзер, скорость, выравнивание громкости, кроссфейд и визуализатор.", "Now: {f}. Off: equalizer, speed, volume normalization, crossfade and visualizer."),
                None => l!("Только для песен с компьютера. В этом режиме выключены эквалайзер, скорость, выравнивание громкости, кроссфейд и визуализатор; громкость на 100% — звук без изменений.", "Only for songs from your computer. Off in this mode: equalizer, speed, volume normalization, crossfade and visualizer; at 100% volume the sound is untouched.").into(),
            };
            ui.label(RichText::new(line).color(th().muted).size(11.5));
        }
    }

    /// Under "Normalize volume": which ReplayGain tag to use.
    pub(crate) fn replaygain_ui(&mut self, ui: &mut egui::Ui, s: &wavy_core::store::Settings, acts: &mut Vec<Act>) {
        if !s.normalize { return; }
        ui.horizontal(|ui| {
            ui.label(RichText::new(l!("ReplayGain:", "ReplayGain:")).color(th().muted));
            for (id, name, hint) in [
                ("track", l!("трек", "track"), l!("Каждая песня на одной громкости", "Every song at the same loudness")),
                ("album", l!("альбом", "album"), l!("Громкость альбома целиком: тихие песни альбома остаются тихими", "The whole album's loudness: quiet songs on an album stay quiet")),
                ("auto", l!("авто", "auto"), l!("Альбом, когда песни альбома идут подряд, иначе трек", "Album while an album's songs play in a row, otherwise track")),
            ] {
                if ui.selectable_label(s.hifi.replay_gain == id, name).on_hover_text(hint).clicked() && s.hifi.replay_gain != id {
                    acts.push(Act::Settings(json!({"hifi": {"replayGain": id}})));
                }
            }
        });
    }

    /// Under the equalizer: headphone correction from AutoEq.
    pub(crate) fn headphones_ui(&mut self, ui: &mut egui::Ui, s: &wavy_core::store::Settings, acts: &mut Vec<Act>) {
        ui.add_space(4.0);
        ui.label(RichText::new(l!("Коррекция наушников (AutoEq)", "Headphone correction (AutoEq)")).family(semi()));
        if !s.hifi.headphones.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&s.hifi.headphones).color(th().accent)).on_hover_text(lf!("Замеры: {}", "Measured by: {}", s.hifi.headphones_source));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(l!("Выключить", "Turn off")).on_hover_text(l!("Убрать коррекцию: эквалайзер ровный и выключен", "Remove the correction: the equalizer goes flat and off")).clicked() {
                        acts.push(Act::Settings(json!({"eq": ([0.0f32; 10]), "eqOn": false, "hifi": {"headphones": "", "headphonesSource": "", "preamp": 0.0}})));
                    }
                });
            });
            let note = if s.eq_on { lf!("Предусилитель {:.1} дБ, чтобы не было перегруза", "Preamp {:.1} dB, so nothing clips", s.hifi.preamp) }
                else { l!("Эквалайзер выключен — коррекция не работает", "The equalizer is off — the correction isn't applied").into() };
            ui.label(RichText::new(note).color(th().muted).size(11.5));
        }
        let r = ui.add(egui::TextEdit::singleline(&mut self.hifi.query).hint_text(l!("Найти свои наушники…", "Find your headphones…")).desired_width(f32::INFINITY));
        if (r.gained_focus() || r.changed()) && self.hifi.list.is_none() { acts.push(Act::Hifi(Cmd::LoadIndex)); }
        if let Some(name) = &self.hifi.picking {
            ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new(lf!("Загружаю коррекцию для {name}…", "Loading the correction for {name}…")).color(th().muted)); });
            return;
        }
        if self.hifi.query.trim().is_empty() { return; }
        match &self.hifi.list {
            None => { ui.horizontal(|ui| { ui.spinner(); ui.label(RichText::new(l!("Загружаю список наушников…", "Loading the headphone list…")).color(th().muted)); }); }
            Some(Err(e)) => {
                ui.label(RichText::new(e.as_str()).color(BAD).size(11.5));
                if ui.button(l!("Повторить", "Retry")).clicked() { self.hifi.list = None; acts.push(Act::Hifi(Cmd::LoadIndex)); }
            }
            Some(Ok(list)) => {
                let list = list.clone();
                let hits = autoeq::search(&list, &self.hifi.query, SHOWN);
                if hits.is_empty() { ui.label(RichText::new(l!("Не нашлось — попробуй часть названия", "Nothing found — try part of the name")).color(th().muted).size(11.5)); }
                egui::ScrollArea::vertical().id_salt("headphones").max_height(150.0).min_scrolled_height(150.0).show(ui, |ui| {
                    for h in hits {
                        let chosen = s.hifi.headphones == h.name && s.hifi.headphones_source == h.source;
                        let label = RichText::new(format!("{}  ·  {}", h.name, h.source));
                        if ui.selectable_label(chosen, label).clicked() { acts.push(Act::Hifi(Cmd::Pick(h.clone()))); }
                    }
                });
                // the list is at the bottom of the panel: keep it in view while typing
                if r.changed() || std::mem::take(&mut self.hifi.scroll) { ui.scroll_to_cursor(Some(Align::BOTTOM)); }
            }
        }
    }
}
