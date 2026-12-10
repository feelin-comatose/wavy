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
    /// loudness scan: (songs done, songs to look at) and its stop switch
    measuring: Option<(usize, usize)>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

pub enum Cmd {
    /// download the headphone list (on first search)
    LoadIndex,
    /// load this headphone's correction into the equalizer
    Pick(Headphone),
    /// reopen the current song (exclusive mode switched on or off)
    Reload,
    /// measure the loudness of songs without ReplayGain tags; stop that
    Measure,
    StopMeasure,
    /// parametric equalizer: load filters from an EqualizerAPO/AutoEq text file, save them to one
    ImportPeq,
    ExportPeq,
}

pub enum Msg {
    Index(Result<Vec<Headphone>, String>),
    Profile(Headphone, Result<Profile, String>),
    /// loudness scan progress (done, total); None — finished, with how many songs got measured
    Measuring(Option<(usize, usize)>, usize),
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
            Cmd::Measure => {
                if self.hifi.measuring.is_some() { return; }
                self.hifi.measuring = Some((0, 0));
                self.hifi.stop = Default::default();
                let (store, cache, ff, stop, tx, c) = (self.store.clone(), self.cache.clone(), self.ff.path(), self.hifi.stop.clone(), self.tx.clone(), ctx.clone());
                std::thread::Builder::new().name("loudness".into()).spawn(move || {
                    let n = measure_library(&store, &cache, ff.as_deref(), &stop, |d, t| { let _ = tx.send(Bg::Hifi(Msg::Measuring(Some((d, t)), 0))); c.request_repaint(); });
                    let _ = tx.send(Bg::Hifi(Msg::Measuring(None, n)));
                    c.request_repaint();
                }).ok();
            }
            Cmd::StopMeasure => self.hifi.stop.store(true, std::sync::atomic::Ordering::Relaxed),
            Cmd::ImportPeq => {
                let Some(path) = rfd::FileDialog::new().set_title(l!("Фильтры эквалайзера", "Equalizer filters")).add_filter("EqualizerAPO / AutoEq", &["txt"]).pick_file() else { return };
                let text = std::fs::read(&path).map(|b| wavy_core::cue::decode(&b)).unwrap_or_default();
                match autoeq::parse_parametric(&text) {
                    Some((preamp, filters)) => {
                        let n = filters.len();
                        // your own filters replace a downloaded correction
                        self.apply(Act::Settings(json!({"hifi": {"peq": filters, "peqOn": true, "preamp": preamp, "headphones": "", "headphonesSource": ""}})), ctx);
                        self.toast(lf!("Загружено фильтров: {n}", "Filters loaded: {n}"), false);
                    }
                    None => self.toast(l!("В файле нет фильтров (нужен формат EqualizerAPO: «Filter 1: ON PK Fc 100 Hz Gain 3 dB Q 1.0»)", "No filters in the file (it needs EqualizerAPO's format: “Filter 1: ON PK Fc 100 Hz Gain 3 dB Q 1.0”)"), true),
                }
            }
            Cmd::ExportPeq => {
                let s = self.settings();
                let name = if s.hifi.headphones.is_empty() { "Wavy ParametricEQ.txt".to_string() } else { format!("{} ParametricEQ.txt", s.hifi.headphones) };
                let Some(path) = rfd::FileDialog::new().set_file_name(name).add_filter("EqualizerAPO / AutoEq", &["txt"]).save_file() else { return };
                match std::fs::write(&path, autoeq::export_parametric(s.hifi.preamp, &s.hifi.peq)) {
                    Ok(()) => self.toast(lf!("Сохранено: {}", "Saved: {}", path.display()), false),
                    Err(e) => self.toast(lf!("Не сохранилось: {e}", "Couldn't save: {e}"), true),
                }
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
            Msg::Measuring(Some(p), _) => if self.hifi.measuring.is_some() { self.hifi.measuring = Some(p) },
            Msg::Measuring(None, n) => {
                self.hifi.measuring = None;
                self.toast(if n == 0 { l!("Громкость: новых песен без тегов ReplayGain нет", "Loudness: no new songs without ReplayGain tags").to_string() }
                    else { lf!("Громкость измерена у {n} песен", "Loudness measured for {n} songs") }, false);
            }
            Msg::Profile(h, r) => {
                self.hifi.picking = None;
                match r {
                    // parametric: into its own equalizer, the 10 bands stay yours; 10-band fallback: into the bands
                    Ok(p) if !p.filters.is_empty() => {
                        self.store.lock().unwrap().patch_settings(&json!({"hifi": {"headphones": h.name, "headphonesSource": h.source, "preamp": p.preamp, "peq": p.filters, "peqOn": true}}));
                        self.hifi.query.clear();
                        self.toast(lf!("Коррекция для {} загружена в параметрический эквалайзер", "Correction for {} loaded into the parametric equalizer", h.name), false);
                    }
                    Ok(p) => {
                        self.store.lock().unwrap().patch_settings(&json!({"eq": p.bands, "eqOn": true,
                            "hifi": {"headphones": h.name, "headphonesSource": h.source, "preamp": p.preamp, "peq": []}}));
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
        // a karaoke part is a separate whole file (karaoke.rs)
        let part = cur.as_ref().is_some_and(|t| self.karaoke_file(t).is_some());
        self.audio.exclusive = wasapi::SUPPORTED && s.hifi.exclusive && !part && !self.casting() && cur.as_ref().is_some_and(|t| t.is_local() && !t.video && !t.is_cue());
        self.audio.span = cur.as_ref().filter(|t| t.is_cue() && !part).map(|t| (t.offset, t.duration));
        // a song without ReplayGain tags that Wavy measured
        self.audio.measured = cur.as_ref().and_then(|t| self.store.lock().unwrap().lib.gains.get(&t.id).map(|g| g.factor(self.audio.rg_album)));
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
        // songs without ReplayGain tags: Wavy measures them itself (EBU R128, like ReplayGain 2.0)
        ui.horizontal(|ui| {
            match self.hifi.measuring {
                Some((done, total)) => {
                    ui.spinner();
                    ui.label(RichText::new(if total == 0 { l!("Ищу песни без тегов…", "Looking for songs without tags…").to_string() } else { lf!("Измеряю громкость: {done} / {total}", "Measuring loudness: {done} / {total}") }).color(th().muted));
                    if ui.button(l!("Стоп", "Stop")).clicked() { acts.push(Act::Hifi(Cmd::StopMeasure)); }
                }
                None => {
                    let n = self.store.lock().unwrap().lib.gains.len();
                    if ui.button(l!("Измерить громкость", "Measure loudness")).on_hover_text(l!(
                        "Измерить громкость песен без тегов ReplayGain (свои файлы и уже скачанные песни), как это делает ReplayGain 2.0, чтобы выравнивание работало и для них. Идёт в фоне; песни альбома измеряются вместе, так что режим «альбом» тоже работает.",
                        "Measure the loudness of songs without ReplayGain tags (your own files and songs already downloaded) the way ReplayGain 2.0 does, so normalization works for them too. Runs in the background; an album's songs are measured together, so \"album\" mode works as well.")).clicked() {
                        acts.push(Act::Hifi(Cmd::Measure));
                    }
                    if n > 0 { ui.label(RichText::new(lf!("измерено: {n}", "measured: {n}")).color(th().muted)); }
                }
            }
        });
        // tempo and key of every song (Auto-DJ in the queue, BPM and key rules in smart playlists)
        ui.horizontal(|ui| {
            match self.dj.busy {
                Some((done, total)) => {
                    ui.spinner();
                    ui.label(RichText::new(if total == 0 { l!("Ищу песни…", "Looking for songs…").to_string() } else { lf!("Темп и тональность: {done} / {total}", "Tempo and key: {done} / {total}") }).color(th().muted));
                    if ui.button(l!("Стоп", "Stop")).clicked() { acts.push(Act::Dj(crate::dj::DjAct::Stop)); }
                }
                None => {
                    let n = self.store.lock().unwrap().lib.analysis.values().filter(|a| a.bpm > 0.0).count();
                    if ui.button(l!("Определить темп и тональность", "Detect tempo and key")).on_hover_text(l!(
                        "Определить темп (BPM) и тональность песен, у которых есть файл на диске (свои файлы и скачанные). Нужно для Auto-DJ в очереди и правил «Темп» и «Тональность» в умных плейлистах. Играющие песни определяются и так, по ходу.",
                        "Detect the tempo (BPM) and key of songs that have a file on disk (your own files and downloaded songs). Used by Auto-DJ in the queue and by the Tempo and Key rules of smart playlists. Songs you play get detected along the way anyway.")).clicked() {
                        acts.push(Act::Dj(crate::dj::DjAct::Scan));
                    }
                    if n > 0 { ui.label(RichText::new(lf!("известно: {n}", "known: {n}")).color(th().muted)); }
                }
            }
        });
    }

    /// Parametric equalizer: peaking and shelf filters with any frequency, gain and Q (a headphone correction from
    /// AutoEq lands here, or the user's own filters, typed in or imported from EqualizerAPO text).
    pub(crate) fn parametric_ui(&mut self, ui: &mut egui::Ui, s: &wavy_core::store::Settings, acts: &mut Vec<Act>) {
        use autoeq::{Filter, Kind};
        ui.add_space(4.0);
        let mut peq = s.hifi.peq.clone();
        let mut changed = false;
        ui.horizontal(|ui| {
            let mut on = s.hifi.peq_on;
            if ui.checkbox(&mut on, RichText::new(l!("Параметрический эквалайзер", "Parametric equalizer")).family(semi())).changed() { acts.push(Act::Settings(json!({"hifi": {"peqOn": on}}))); }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !peq.is_empty() && ui.small_button(l!("Сохранить…", "Save…")).on_hover_text(l!("В текстовый файл EqualizerAPO / AutoEq", "To an EqualizerAPO / AutoEq text file")).clicked() { acts.push(Act::Hifi(Cmd::ExportPeq)); }
                if ui.small_button(l!("Загрузить…", "Import…")).on_hover_text(l!("Фильтры из текстового файла EqualizerAPO или AutoEq (ParametricEQ.txt)", "Filters from an EqualizerAPO or AutoEq text file (ParametricEQ.txt)")).clicked() { acts.push(Act::Hifi(Cmd::ImportPeq)); }
            });
        });
        ui.add_enabled_ui(s.hifi.peq_on, |ui| {
            if !peq.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(l!("Предусилитель", "Preamp")).color(th().muted));
                    let mut pre = s.hifi.preamp;
                    if ui.add(egui::DragValue::new(&mut pre).range(-30.0..=0.0).speed(0.1).suffix(l!(" дБ", " dB")).fixed_decimals(1)).changed() { acts.push(Act::Settings(json!({"hifi": {"preamp": pre}}))); }
                });
                let mut remove = None;
                egui::CollapsingHeader::new(RichText::new(lf!("Фильтры: {}", "Filters: {}", peq.len())).color(th().muted)).id_salt("peq-filters").default_open(peq.len() <= 4).show(ui, |ui| {
                    egui::Grid::new("peq-grid").spacing([4.0, 4.0]).show(ui, |ui| {
                    for (i, f) in peq.iter_mut().enumerate() {
                        {
                            changed |= ui.checkbox(&mut f.on, "").changed();
                            let (k, hint) = match f.kind {
                                Kind::Pk => ("PK", l!("Пик: поднимает или опускает полосу вокруг частоты. Нажми, чтобы сменить тип", "Peak: lifts or cuts a band around the frequency. Click to change the type")),
                                Kind::Ls => ("LS", l!("Полка снизу: всё ниже частоты. Нажми, чтобы сменить тип", "Low shelf: everything below the frequency. Click to change the type")),
                                Kind::Hs => ("HS", l!("Полка сверху: всё выше частоты. Нажми, чтобы сменить тип", "High shelf: everything above the frequency. Click to change the type")),
                            };
                            if ui.small_button(k).on_hover_text(hint).clicked() { f.kind = match f.kind { Kind::Pk => Kind::Ls, Kind::Ls => Kind::Hs, Kind::Hs => Kind::Pk }; changed = true; }
                            let step = (f.freq * 0.005) as f64;
                            changed |= ui.add(egui::DragValue::new(&mut f.freq).range(20.0..=20000.0).speed(step).suffix(l!(" Гц", " Hz")).fixed_decimals(0)).changed();
                            changed |= ui.add(egui::DragValue::new(&mut f.gain).range(-24.0..=24.0).speed(0.1).suffix(l!(" дБ", " dB")).fixed_decimals(1)).changed();
                            changed |= ui.add(egui::DragValue::new(&mut f.q).range(0.1..=20.0).speed(0.01).prefix("Q ").fixed_decimals(2)).changed();
                            if ui.small_button("×").on_hover_text(l!("Убрать фильтр", "Remove the filter")).clicked() { remove = Some(i); }
                        }
                        ui.end_row();
                    }
                    });
                });
                if let Some(i) = remove { peq.remove(i); changed = true; }
            }
            ui.horizontal(|ui| {
                if ui.small_button(l!("+ Фильтр", "+ Filter")).clicked() { peq.push(Filter::default()); changed = true; }
                if !peq.is_empty() && ui.small_button(l!("Очистить", "Clear")).clicked() {
                    acts.push(Act::Settings(json!({"hifi": {"peq": [], "preamp": 0.0, "headphones": "", "headphonesSource": ""}})));
                }
            });
        });
        if changed { acts.push(Act::Settings(json!({"hifi": {"peq": peq}}))); }
    }

    /// Under the equalizer: headphone correction from AutoEq.
    pub(crate) fn headphones_ui(&mut self, ui: &mut egui::Ui, s: &wavy_core::store::Settings, acts: &mut Vec<Act>) {
        ui.add_space(4.0);
        ui.label(RichText::new(l!("Коррекция наушников (AutoEq)", "Headphone correction (AutoEq)")).family(semi()));
        if !s.hifi.headphones.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&s.hifi.headphones).color(th().accent)).on_hover_text(lf!("Замеры: {}", "Measured by: {}", s.hifi.headphones_source));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(l!("Выключить", "Turn off")).on_hover_text(l!("Убрать коррекцию", "Remove the correction")).clicked() {
                        // a parametric correction leaves the 10 bands alone; an old 10-band one is reset with them
                        if s.hifi.peq.is_empty() { acts.push(Act::Settings(json!({"eq": ([0.0f32; 10]), "eqOn": false, "hifi": {"headphones": "", "headphonesSource": "", "preamp": 0.0}}))); }
                        else { acts.push(Act::Settings(json!({"hifi": {"headphones": "", "headphonesSource": "", "preamp": 0.0, "peq": []}}))); }
                    }
                });
            });
            let on = if s.hifi.peq.is_empty() { s.eq_on } else { s.hifi.peq_on };
            let note = if on { lf!("Предусилитель {:.1} дБ, чтобы не было перегруза", "Preamp {:.1} dB, so nothing clips", s.hifi.preamp) }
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

/// One song to measure: id, file and (for a CUE song) its slice.
type Job = (String, PathBuf, Option<(f64, f64)>);

/// Measure every song whose file is on disk, has no ReplayGain tags and wasn't measured yet. An album's songs go
/// together, so they also get an album gain. Results go into `Library::gains` along the way; returns how many were measured.
fn measure_library(store: &Arc<Mutex<Store>>, cache: &Path, ff: Option<&Path>, stop: &std::sync::atomic::AtomicBool, progress: impl Fn(usize, usize)) -> usize {
    use wavy_core::loudness::{gain_db, integrated, Gain};
    let groups: Vec<Vec<Job>> = {
        let s = store.lock().unwrap();
        let ok = |t: &Track| t.anime.is_none() && !t.video && t.kind != "podcast" && t.kind != "radio" && !s.lib.gains.contains_key(&t.id);
        let job = |t: &Track| crate::gapless::complete_audio_file(t, cache).map(|p| (t.id.clone(), p, t.is_cue().then_some((t.offset, t.duration))));
        let mut taken = std::collections::HashSet::new();
        let mut groups: Vec<Vec<Job>> = s.albums().iter().map(|a| a.ids.iter().filter_map(|id| s.lib.tracks.get(id)).filter(|t| ok(t)).filter_map(|t| { taken.insert(t.id.clone()); job(t) }).collect::<Vec<_>>()).filter(|g| !g.is_empty()).collect();
        groups.extend(s.lib.tracks.values().filter(|t| ok(t) && !taken.contains(&t.id)).filter_map(job).map(|j| vec![j]));
        groups
    };
    let total: usize = groups.iter().map(Vec::len).sum();
    let (mut done, mut measured, mut unsaved) = (0, 0, 0);
    progress(0, total);
    for g in groups {
        let mut got: Vec<(String, Gain, Vec<f64>)> = Vec::new();
        for (id, path, span) in g {
            if stop.load(std::sync::atomic::Ordering::Relaxed) { break; }
            done += 1;
            // the file has its own tags (local files only: cached downloads never do)
            if !path.starts_with(cache) && wavy_core::local::replaygain(&path).is_some() { progress(done, total); continue; }
            match crate::player::measure(&path, span, ff, stop) {
                Ok(Some(m)) => if let Some(l) = integrated(m.blocks()) {
                    got.push((id, Gain { track: gain_db(l), peak: m.peak, album: None, album_peak: None }, m.blocks().to_vec()));
                },
                Ok(None) => {}
                Err(e) => wavy_core::log(&format!("громкость {}: {e}", path.display())),
            }
            progress(done, total);
        }
        if got.is_empty() { continue; }
        // the album as one: all its songs' blocks together
        if got.len() >= 2 {
            let all: Vec<f64> = got.iter().flat_map(|g| g.2.iter().copied()).collect();
            let peak = got.iter().map(|g| g.1.peak).fold(0.0, f32::max);
            if let Some(l) = integrated(&all) { for g in got.iter_mut() { g.1.album = Some(gain_db(l)); g.1.album_peak = Some(peak); } }
        }
        measured += got.len();
        unsaved += got.len();
        let mut s = store.lock().unwrap();
        for (id, gain, _) in got { s.lib.gains.insert(id, gain); }
        if unsaved >= 50 { s.save(); unsaved = 0; }
    }
    if unsaved > 0 { store.lock().unwrap().save(); }
    measured
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stereo 1 kHz WAV at `db` dBFS.
    fn wav(path: &Path, db: f64, secs: f64) {
        let a = 10f64.powf(db / 20.0);
        let n = (44100.0 * secs) as u32;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF"); b.extend_from_slice(&(36 + n * 4).to_le_bytes()); b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes()); b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&44100u32.to_le_bytes()); b.extend_from_slice(&(44100u32 * 4).to_le_bytes()); b.extend_from_slice(&4u16.to_le_bytes()); b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data"); b.extend_from_slice(&(n * 4).to_le_bytes());
        for i in 0..n {
            let x = ((a * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / 44100.0).sin()) * 32767.0) as i16;
            b.extend_from_slice(&x.to_le_bytes()); b.extend_from_slice(&x.to_le_bytes());
        }
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn measures_songs_and_albums() {
        let d = std::env::temp_dir().join(format!("wavy-loud-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut store = Store::open(&d);
        for (id, db, album) in [("loc_a", -20.0, "A"), ("loc_b", -30.0, "A"), ("loc_c", -10.0, "")] {
            let p = d.join(format!("{id}.wav"));
            wav(&p, db, 4.0);
            let mut t = wavy_core::local::read_track(&p, &d);
            t.id = id.into();
            t.album = album.into();
            store.lib.tracks.insert(id.into(), t);
        }
        let store = Arc::new(Mutex::new(store));
        let stop = std::sync::atomic::AtomicBool::new(false);
        assert_eq!(measure_library(&store, &d.join("cache"), None, &stop, |_, _| {}), 3);
        let g = store.lock().unwrap().lib.gains.clone();
        // ReplayGain 2.0: −18 LUFS; a 1 kHz sine at X dBFS reads X LUFS
        assert!((g["loc_a"].track - 2.0).abs() < 0.2, "{:?}", g["loc_a"]);
        assert!((g["loc_b"].track - 12.0).abs() < 0.2);
        assert!((g["loc_c"].track + 8.0).abs() < 0.2);
        assert!(g["loc_c"].album.is_none());
        // the album as one: louder than its quiet song, quieter than its loud one
        let album = g["loc_a"].album.unwrap();
        assert_eq!(Some(album), g["loc_b"].album);
        assert!(album > 2.0 && album < 12.0, "{album}");
        assert!((g["loc_a"].album_peak.unwrap() - 0.1).abs() < 0.01);
        // measured songs aren't measured again
        assert_eq!(measure_library(&store, &d.join("cache"), None, &stop, |_, _| {}), 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}
