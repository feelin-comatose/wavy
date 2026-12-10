//! Auto-DJ: Wavy detects each song's tempo and key (wavy_core::analysis) and orders the queue so every song
//! flows into the next (the same or a neighbouring key, a close tempo). Only songs whose whole file is on disk can
//! be analysed (your own files, downloaded songs); the songs Wavy plays get analysed along the way.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use wavy_core::analysis::{self, Analysis};

/// Sample rate the analysis runs at, and how much of a song it decodes.
const RATE: u32 = 22050;
const SECS: f64 = 150.0;

#[derive(Default)]
pub(crate) struct Dj {
    /// analysis progress (done, total)
    pub(crate) busy: Option<(usize, usize)>,
    stop: Arc<AtomicBool>,
    /// order the queue once the analysis finishes
    mix_after: bool,
    /// the playing song was handed to the background analysis already
    seen: Option<String>,
}

pub(crate) enum DjMsg { Progress(usize, usize), Done(usize) }

#[derive(Clone)]
pub(crate) enum DjAct {
    /// analyse what's left of the queue, then order it
    Mix,
    /// analyse every song in the library
    Scan,
    Stop,
}

/// Analyse these tracks (those not analysed yet whose file is complete); results go into the library as they come.
fn analyse_tracks(store: &Arc<Mutex<Store>>, cache: &Path, ff: Option<&Path>, ids: Option<Vec<String>>, stop: &AtomicBool, progress: impl Fn(usize, usize)) -> usize {
    let jobs: Vec<(String, PathBuf, Option<(f64, f64)>)> = {
        let s = store.lock().unwrap();
        let ok = |t: &&Track| t.is_music() && !t.video && t.kind != "podcast" && t.kind != "radio" && !s.lib.analysis.contains_key(&t.id);
        let job = |t: &Track| crate::gapless::complete_audio_file(t, cache).map(|p| (t.id.clone(), p, t.is_cue().then_some((t.offset, t.duration))));
        let mut seen = HashSet::new();
        match ids {
            Some(ids) => ids.iter().filter(|id| seen.insert(id.to_string())).filter_map(|id| s.lib.tracks.get(id)).filter(ok).filter_map(job).collect(),
            None => s.lib.tracks.values().filter(ok).filter_map(job).collect(),
        }
    };
    let (total, mut done, mut unsaved) = (jobs.len(), 0, 0);
    progress(0, total);
    for (id, path, span) in jobs {
        if stop.load(Ordering::Relaxed) { break; }
        let a = match crate::player::decode_mono(&path, span, ff, RATE, SECS) {
            Ok(mono) => analysis::analyse(&mono, RATE),
            Err(e) => { wavy_core::log(&format!("темп и тональность {}: {e}", path.display())); Analysis::default() }
        };
        // a song that can't be analysed is remembered too, so it isn't tried every time
        let mut s = store.lock().unwrap();
        s.lib.analysis.insert(id, a);
        done += 1;
        unsaved += 1;
        if unsaved >= 50 { s.save(); unsaved = 0; }
        drop(s);
        progress(done, total);
    }
    if unsaved > 0 { store.lock().unwrap().save(); }
    done
}

/// "128 BPM · 8A" for a song Wavy analysed.
pub(crate) fn label(a: &Analysis) -> String {
    let mut v = Vec::new();
    if a.bpm > 0.0 { v.push(format!("{:.0} BPM", a.bpm)); }
    if !a.key.is_empty() { v.push(a.key.clone()); }
    v.join(" · ")
}

impl App {
    pub(crate) fn dj_act(&mut self, a: DjAct, ctx: &egui::Context) {
        match a {
            DjAct::Stop => { self.dj.stop.store(true, Ordering::Relaxed); self.dj.mix_after = false; }
            DjAct::Mix | DjAct::Scan => {
                if self.dj.busy.is_some() { return; }
                let mix = matches!(a, DjAct::Mix);
                if mix && self.qi + 2 >= self.queue.len() { self.toast(l!("В очереди после этой песни меньше двух треков — нечего сводить", "Fewer than two songs left in the queue — nothing to mix"), true); return; }
                let ids = mix.then(|| self.queue[self.qi..].to_vec());
                self.dj.busy = Some((0, 0));
                self.dj.mix_after = mix;
                self.dj.stop = Default::default();
                let (store, cache, ff, stop, tx, c) = (self.store.clone(), self.cache.clone(), self.ff.path(), self.dj.stop.clone(), self.tx.clone(), ctx.clone());
                std::thread::Builder::new().name("auto-dj".into()).spawn(move || {
                    let n = analyse_tracks(&store, &cache, ff.as_deref(), ids, &stop, |d, t| { let _ = tx.send(Bg::Dj(DjMsg::Progress(d, t))); c.request_repaint(); });
                    let _ = tx.send(Bg::Dj(DjMsg::Done(n)));
                    c.request_repaint();
                }).ok();
            }
        }
    }

    pub(crate) fn dj_msg(&mut self, m: DjMsg) {
        match m {
            DjMsg::Progress(d, t) => if self.dj.busy.is_some() { self.dj.busy = Some((d, t)) },
            DjMsg::Done(n) => {
                self.dj.busy = None;
                if std::mem::take(&mut self.dj.mix_after) { self.dj_mix(); }
                else if n > 0 { self.toast(lf!("Темп и тональность определены у {n} песен", "Tempo and key found for {n} songs"), false); }
                else { self.toast(l!("Новых песен для анализа нет (нужен файл на диске: свои файлы и скачанные песни)", "No new songs to analyse (they need a file on disk: your own files and downloaded songs)"), false); }
            }
        }
    }

    /// Order the rest of the queue from the playing song: each next one closest in key and tempo.
    fn dj_mix(&mut self) {
        let Some(cur) = self.queue.get(self.qi).cloned() else { return };
        let rest = self.queue.split_off(self.qi + 1);
        let info: HashMap<String, Analysis> = { let s = self.store.lock().unwrap(); rest.iter().chain([&cur]).filter_map(|id| s.lib.analysis.get(id).map(|a| (id.clone(), a.clone()))).collect() };
        let known = rest.iter().filter(|id| info.get(*id).is_some_and(|a| a.bpm > 0.0 || !a.key.is_empty())).count();
        let mut ids = vec![cur.clone()];
        ids.extend(rest.iter().cloned());
        // the playing song leads even when it isn't analysed itself: then the order starts from the nearest to the first known
        let mut order = analysis::dj_order(&ids, |id| info.get(id).cloned());
        if let Some(i) = order.iter().position(|x| *x == cur) { order.remove(i); }
        self.queue.extend(order);
        let left = rest.len() - known;
        self.toast(if left == 0 { lf!("Auto-DJ: {known} песен сведены по темпу и тональности", "Auto-DJ: {known} songs mixed by tempo and key") }
            else { lf!("Auto-DJ: {known} песен сведены; {left} без файла на диске — в конце", "Auto-DJ: {known} songs mixed; {left} without a file on disk go last") }, false);
    }

    /// Every frame: the playing song gets analysed in the background once its whole file is on disk.
    pub(crate) fn dj_tick(&mut self, ctx: &egui::Context) {
        let Some(t) = self.current.clone() else { return };
        if self.dj.seen.as_deref() == Some(t.id.as_str()) || self.dj.busy.is_some() || !t.is_music() || t.video || t.kind == "radio" || t.kind == "podcast" { return; }
        if self.store.lock().unwrap().lib.analysis.contains_key(&t.id) { self.dj.seen = Some(t.id.clone()); return; }
        // a song still downloading: look again in a while
        if crate::gapless::complete_audio_file(&t, &self.cache).is_none() { ctx.request_repaint_after(Duration::from_secs(5)); return; }
        self.dj.seen = Some(t.id.clone());
        let (store, cache, ff, id) = (self.store.clone(), self.cache.clone(), self.ff.path(), t.id.clone());
        std::thread::Builder::new().name("auto-dj".into()).spawn(move || { analyse_tracks(&store, &cache, ff.as_deref(), Some(vec![id]), &AtomicBool::new(false), |_, _| {}); }).ok();
    }

    /// The queue panel's Auto-DJ line.
    pub(crate) fn dj_ui(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        ui.horizontal(|ui| match self.dj.busy {
            Some((d, t)) => {
                ui.spinner();
                ui.label(RichText::new(if t == 0 { l!("Слушаю песни…", "Listening to the songs…").to_string() } else { lf!("Темп и тональность: {d} / {t}", "Tempo and key: {d} / {t}") }).size(12.0).color(th().muted));
                if ui.link(RichText::new(l!("стоп", "stop")).size(12.0)).clicked() { acts.push(Act::Dj(DjAct::Stop)); }
            }
            None => {
                if self.qi + 2 < self.queue.len() && ui.link(RichText::new("Auto-DJ").size(12.5)).on_hover_text(l!(
                    "Переставить оставшиеся песни так, чтобы каждая плавно переходила в следующую: та же или соседняя тональность (круг Камелота) и близкий темп. Песни без файла на диске (не скачанные) уйдут в конец.",
                    "Reorder the remaining songs so each flows into the next: the same or a neighbouring key (the Camelot wheel) and a close tempo. Songs without a file on disk (not downloaded) go last.")).clicked() {
                    acts.push(Act::Dj(DjAct::Mix));
                }
            }
        });
    }
}
