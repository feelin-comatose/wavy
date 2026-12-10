//! "Listen together": the window, and the glue between a session (wavy_core::together) and the player.
//! The host's player state goes out to the relay; a guest's player follows it (loads the same track,
//! plays/pauses, seeks when it drifts more than 1.5 s). Guests' own playback controls are locked while
//! they're in a session; "Add to queue" suggests the song to the host instead. Protocol: docs/listen-together.md.
use super::*;
use wavy_core::together::{self as lt, Event, Follow, Invite, Local, Session, Snapshot};

/// What the window and the palette ask for (`Act::Listen`).
pub enum Do { Open, Host, Join(String), Leave, Kick(String), AllowAdd(bool), Say(String) }

/// A YouTube lookup for a track that isn't on YouTube (a local file or a server track): (host track id, why, result).
type Matched = (String, Option<String>, Result<Track, String>);

pub struct Listen {
    pub session: Option<Session>,
    pub open: bool,
    /// the "join" field and the chat field
    pub code: String,
    pub line: String,
    pub error: Option<String>,
    /// guest: the host track the player follows (its id on the host), and the one being looked up on YouTube
    following: Option<String>,
    matching: Option<String>,
    /// host track id → what plays for it here (found on YouTube)
    found: HashMap<String, Track>,
    last_seek: Option<u64>,
    tx: Sender<Matched>,
    rx: Receiver<Matched>,
}

impl Default for Listen {
    fn default() -> Self {
        let (tx, rx) = channel();
        Listen { session: None, open: false, code: String::new(), line: String::new(), error: None, following: None, matching: None, found: HashMap::new(), last_seek: None, tx, rx }
    }
}

impl Listen {
    pub fn guest(&self) -> bool { self.session.as_ref().is_some_and(|s| !s.host) }
}

/// The id a host track gets in a guest's queue (kept apart from the guest's own library).
fn local_id(host_id: &str) -> String { format!("lt:{host_id}") }

impl App {
    fn my_name(&self) -> String {
        let n = self.settings().together.name.trim().to_string();
        if n.is_empty() { lt::default_name() } else { n }
    }

    fn start_session(&mut self, inv: Invite, host: bool, ctx: &egui::Context) {
        let c = ctx.clone();
        match wavy_core::mqtt::MqttRelay::start(inv.relay_url(), inv.topic(), Arc::new(move || c.request_repaint())) {
            Ok(relay) => {
                let mut s = Session::new(inv, host, &self.my_name(), "desktop", Box::new(relay), wavy_core::now_ms());
                s.allow_add = self.settings().together.allow_add;
                self.listen = Listen { session: Some(s), open: true, ..Default::default() };
                if !host { self.wave_on = false; self.audio.stop(); }
            }
            Err(e) => self.listen.error = Some(e),
        }
    }

    fn end_session(&mut self, msg: Option<String>) {
        if let Some(mut s) = self.listen.session.take() { if !s.ended { s.leave(); } }
        let open = self.listen.open;
        self.listen = Listen { open, ..Default::default() };
        if let Some(m) = msg { self.toast(m, false); }
    }

    /// Before quitting: say goodbye so guests don't wait for a host that's gone.
    pub(crate) fn listen_quit(&mut self) {
        if self.listen.session.is_some() { self.end_session(None); std::thread::sleep(Duration::from_millis(300)); }
    }

    pub(crate) fn listen_do(&mut self, d: Do, ctx: &egui::Context) {
        match d {
            Do::Open => self.listen.open = true,
            Do::Host => { let relay = self.settings().together.relay; self.start_session(Invite::new(&relay), true, ctx); }
            Do::Join(text) => match Invite::parse(&text) {
                Ok(inv) => { self.end_session(None); self.start_session(inv, false, ctx); }
                Err(e) => { self.listen.open = true; self.listen.error = Some(e); }
            },
            Do::Leave => self.end_session(None),
            Do::Kick(id) => if let Some(s) = self.listen.session.as_mut() { s.kick(&id); },
            Do::AllowAdd(on) => {
                if let Some(s) = self.listen.session.as_mut() { s.set_allow_add(on); }
                self.store.lock().unwrap().patch_settings(&json!({"together": {"allowAdd": on}}));
            }
            Do::Say(t) => if let Some(s) = self.listen.session.as_mut() { s.say(&t); },
        }
    }

    /// A guest's own controls are locked: playback follows the host. "Add to queue" becomes a suggestion to the host.
    /// Returns the action back if it's allowed.
    pub(crate) fn listen_guard(&mut self, a: Act) -> Option<Act> {
        if !self.listen.guest() { return Some(a); }
        match a {
            Act::Enqueue(ids) | Act::PlayNext(ids) => {
                let tracks: Vec<Track> = ids.iter().filter_map(|id| self.track(id)).collect();
                let s = self.listen.session.as_mut()?;
                if !s.state.as_ref().is_some_and(|st| st.allow_add) { self.toast(l!("Хост выключил добавление песен", "The host turned off adding songs"), true); return None; }
                for t in &tracks { s.add(t); }
                self.toast(if tracks.len() > 1 { lf!("Предложено хосту: {} песен", "Suggested to the host: {} songs", tracks.len()) } else { l!("Предложено в общую очередь", "Suggested for the shared queue").into() }, false);
                None
            }
            Act::TogglePlay | Act::Next | Act::Prev | Act::Seek(_) | Act::Play(..) | Act::JumpQueue(_) | Act::MoveQueue(..) | Act::RecPlay(..) | Act::PlayAnime(..) | Act::Wave(_) | Act::Radio(_) => {
                self.toast(l!("Вы слушаете вместе — плеером управляет хост. «Добавить в очередь» предложит песню; выйти — в окне «Слушать вместе»", "You're listening together — the host controls the player. “Add to queue” suggests a song; leave in the “Listen together” window"), false);
                self.listen.open = true;
                None
            }
            a => Some(a),
        }
    }

    /// Each frame: read the relay; the host sends its state, a guest follows it.
    pub(crate) fn listen_tick(&mut self, ctx: &egui::Context) {
        // YouTube lookups finished
        while let Ok((hid, add_by, r)) = self.listen.rx.try_recv() {
            match (add_by, r) {
                (Some(name), Ok(t)) => self.host_enqueue(&name, t, ctx),
                (Some(name), Err(_)) => self.toast(lf!("{name} предлагает песню, но её не нашлось на YouTube", "{name} suggests a song that wasn't found on YouTube"), true),
                (None, r) => {
                    if self.listen.matching.as_deref() == Some(hid.as_str()) { self.listen.matching = None; }
                    match r {
                        Ok(t) => { self.listen.found.insert(hid.clone(), t.clone()); if self.listen.following.as_deref() == Some(hid.as_str()) { self.guest_play(&hid, t, ctx); } }
                        Err(e) => self.toast(lf!("Не нашёл эту песню на YouTube ({e}) — жду следующую", "Couldn't find this song on YouTube ({e}) — waiting for the next one"), true),
                    }
                }
            }
        }
        let Some(s) = self.listen.session.as_mut() else { return };
        ctx.request_repaint_after(Duration::from_millis(250));
        let now = wavy_core::now_ms();
        let events = s.poll(now);
        let host = s.host;
        for e in events {
            match e {
                Event::Online(true) | Event::State => {}
                Event::Online(false) => {}
                Event::Joined(n) => self.toast(lf!("{n} слушает с вами", "{n} is listening with you"), false),
                Event::Left(n) => self.toast(lf!("{n} вышел(а)", "{n} left"), false),
                Event::Add { name, track, .. } => {
                    if lt::playable_as_is(&track) { self.host_enqueue(&name, track, ctx); } else { self.find_on_youtube(track, Some(name)); }
                }
                Event::Chat(l) => if !self.listen.open { self.toast(format!("{}: {}", l.name, emoji_icons(&l.text)), false); },
                Event::Kicked => { self.end_session(Some(l!("Хост убрал вас из сессии", "The host removed you from the session").into())); return; }
                Event::Ended => { self.end_session(Some(l!("Хост завершил совместное прослушивание", "The host ended the listening session").into())); return; }
            }
        }
        if host { self.host_push(now) } else { self.guest_follow(now, ctx) }
    }

    fn host_push(&mut self, now: u64) {
        let queue: Vec<Track> = self.queue.iter().skip(self.qi + 1).take(30).filter_map(|id| self.track(id)).collect();
        let snap = Snapshot { track: self.current.clone(), playing: self.audio.is_playing(), pos: self.audio.position(), queue };
        if let Some(s) = self.listen.session.as_mut() { s.host_update(now, &snap); }
    }

    /// A guest's suggestion goes to the end of the host's queue.
    fn host_enqueue(&mut self, name: &str, t: Track, ctx: &egui::Context) {
        let title = t.title.clone();
        if self.track(&t.id).is_none() { self.radio.retain(|r| r.id != t.id); self.radio.push(t.clone()); }
        self.apply(Act::Enqueue(vec![t.id]), ctx);
        self.toast(lf!("{name} добавляет «{title}»", "{name} adds “{title}”"), false);
    }

    /// Look a track up on YouTube by artist, title and length (the same matching as for vanished videos).
    fn find_on_youtube(&mut self, t: Track, add_by: Option<String>) {
        let (yt, tx) = (self.yt.clone(), self.listen.tx.clone());
        if add_by.is_none() { self.listen.matching = Some(t.id.clone()); }
        std::thread::spawn(move || {
            let r = wavy_core::spotify::find_replacements(&yt, &t).and_then(|v| v.into_iter().next().ok_or_else(|| l!("ничего похожего", "nothing similar").to_string()))
                .map(|mut f| { f.id = format!("yt_{}", f.video_id.clone().unwrap_or_default()); f });
            let _ = tx.send((t.id.clone(), add_by, r));
        });
    }

    fn guest_play(&mut self, host_id: &str, mut t: Track, ctx: &egui::Context) {
        let playing = self.listen.session.as_ref().and_then(|s| s.state.as_ref()).is_some_and(|s| s.playing);
        let pos = self.listen.session.as_ref().and_then(|s| s.expected_pos(wavy_core::now_ms())).unwrap_or(0.0);
        t.id = local_id(host_id);
        self.radio.retain(|r| r.id != t.id);
        self.radio.push(t.clone());
        self.queue = vec![t.id.clone()];
        self.qi = 0;
        self.unshuffled = None;
        self.resume = Some((t.id.clone(), pos, playing));
        self.listen.last_seek = Some(wavy_core::now_ms());
        self.load_current(ctx);
    }

    fn guest_follow(&mut self, now: u64, ctx: &egui::Context) {
        let Some(s) = self.listen.session.as_ref() else { return };
        let mine = self.current.as_ref().is_some_and(|c| Some(&c.id) == self.listen.following.as_ref().map(|f| local_id(f)).as_ref());
        // played to the end before the host did (a shorter copy, or a clock running fast): an empty player can't seek, so reload it
        let ended = mine && self.audio.finished() && s.expected_pos(now).is_some_and(|p| p < self.audio.duration - 2.0)
            && self.listen.last_seek.is_none_or(|t| now.saturating_sub(t) >= 3000);
        // couldn't load (network, an unavailable video): try again every 20 s instead of staying silent until the next song
        let failed = !self.loading && self.listen.matching.is_none() && !self.audio.loaded && self.listen.following.is_some()
            && self.listen.last_seek.is_some_and(|t| now.saturating_sub(t) >= 20_000);
        let ended = ended || failed;
        let local = Local {
            track: if ended { None } else { self.listen.following.clone() },
            playing: self.audio.is_playing(),
            pos: self.audio.position(),
            duration: self.audio.duration,
            loading: self.loading || self.listen.matching.is_some() || self.audio.buffering() || !mine || !self.audio.loaded,
        };
        // a track still loading (or that failed, until the retry above) counts as "loading": no point pressing play on nothing
        let Some(f) = s.follow(now, &local, self.listen.last_seek) else { return };
        match f {
            Follow::Load(t, _) => {
                self.listen.following = Some(t.id.clone());
                self.listen.last_seek = Some(now);
                if lt::playable_as_is(&t) { self.listen.matching = None; let id = t.id.clone(); self.guest_play(&id, t, ctx); }
                else if let Some(found) = self.listen.found.get(&t.id).cloned() { self.guest_play(&t.id, found, ctx); }
                else { self.audio.stop(); self.find_on_youtube(t, None); }
            }
            Follow::Play => { self.audio.play(); self.push_state(); }
            Follow::Pause => { self.audio.pause(); self.push_state(); }
            Follow::Seek(p) => {
                self.audio.seek(p);
                if let Some((_, v)) = &mut self.video { v.seek(p); }
                self.listen.last_seek = Some(now);
                self.push_state();
            }
            Follow::Stop => { self.audio.stop(); self.listen.following = None; self.push_state(); }
        }
    }

    /// Sidebar / player bar label: "Listen together · 3".
    pub(crate) fn listen_label(&self) -> String {
        match &self.listen.session {
            Some(s) => lf!("\u{E2A6}  Вместе · {}", "\u{E2A6}  Together · {}", s.peers().len().max(1)),
            None => l!("\u{E2A6}  Слушать вместе", "\u{E2A6}  Listen together").into(),
        }
    }

    pub(crate) fn listen_ui(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let mut open = self.listen.open;
        egui::Window::new(RichText::new(l!("Слушать вместе", "Listen together")).family(semi())).id(Id::unique("listen-together")).open(&mut open).collapsible(false).resizable(false).default_width(400.0)
            .frame(egui::Frame::popup(&ctx.global_style()).fill(th().bg2).inner_margin(18).corner_radius(14))
            .show(ctx, |ui| {
                ui.set_width(400.0);
                if self.listen.session.is_some() { self.session_ui(ui, acts); } else { self.start_ui(ui, acts); }
            });
        self.listen.open = open;
    }

    fn start_ui(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let s = self.settings().together;
        ui.label(RichText::new(l!("Друзья слышат то же, что и вы, в ту же секунду — где бы они ни были. Каждый качает музыку сам, между вами идут только короткие зашифрованные сообщения.", "Friends hear what you hear, at the same second, wherever they are. Everyone streams the music themselves; only short encrypted messages travel between you.")).color(th().muted));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(l!("Ваше имя", "Your name"));
            let mut name = if s.name.is_empty() { lt::default_name() } else { s.name.clone() };
            if ui.add(egui::TextEdit::singleline(&mut name).desired_width(220.0).char_limit(32)).changed() { acts.push(Act::Settings(json!({"together": {"name": name.trim()}}))); }
        });
        ui.add_space(10.0);
        if pill(ui, l!("Начать сессию", "Start a session"), true).clicked() { acts.push(Act::Listen(Do::Host)); }
        ui.add_space(14.0);
        ui.label(RichText::new(l!("Присоединиться", "Join")).family(semi()));
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.listen.code).hint_text(l!("вставьте приглашение (wavy://join/…)", "paste an invite (wavy://join/…)")).desired_width(280.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (pill(ui, l!("Войти", "Join"), false).clicked() || enter) && !self.listen.code.trim().is_empty() { acts.push(Act::Listen(Do::Join(self.listen.code.clone()))); }
        });
        if let Some(e) = &self.listen.error { ui.label(RichText::new(e.as_str()).color(BAD)); }
        ui.add_space(10.0);
        egui::CollapsingHeader::new(RichText::new(l!("Свой релей", "Own relay")).color(th().muted)).id_salt("lt-relay").show(ui, |ui| {
            ui.label(RichText::new(l!("По умолчанию сообщения идут через публичный MQTT-брокер shiftr.io. Можно поднять свой (mosquitto, EMQX) — адрес попадёт в приглашение.", "By default messages go through the public shiftr.io MQTT broker. You can run your own (mosquitto, EMQX) — its address goes into the invite.")).color(th().muted).size(12.0));
            let mut relay = s.relay.clone();
            if ui.add(egui::TextEdit::singleline(&mut relay).hint_text(lt::DEFAULT_RELAY).desired_width(f32::INFINITY)).changed() { acts.push(Act::Settings(json!({"together": {"relay": relay.trim()}}))); }
            if ui.link(l!("Как поднять свой релей", "How to run your own relay")).clicked() { acts.push(Act::Docs("listen-together.md#own-relay".into())); }
        });
    }

    fn session_ui(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let now = wavy_core::now_ms();
        let s = self.listen.session.as_ref().unwrap();
        let (host, online, relay_err) = (s.host, s.online, s.relay_error.clone());
        let relay_host = url::Url::parse(s.invite.relay_url()).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
        // status line
        let (txt, col) = if !online {
            (match relay_err { Some(e) => lf!("Нет связи с релеем {relay_host}: {e} — переподключаюсь…", "No connection to the relay {relay_host}: {e} — reconnecting…"), None => lf!("Подключаюсь к {relay_host}…", "Connecting to {relay_host}…") }, th().muted)
        } else if host {
            (lf!("Вы хост · через {relay_host} · сквозное шифрование", "You're the host · via {relay_host} · end-to-end encrypted"), OK)
        } else if s.state.is_none() {
            (l!("Жду хоста… (он должен быть в сети)", "Waiting for the host… (they need to be online)").into(), th().muted)
        } else if s.host_quiet(now) {
            (l!("Хост не отвечает — может, закрыл Wavy или пропала сеть", "The host isn't answering — maybe Wavy closed or the network dropped").into(), BAD)
        } else {
            let lag = s.rtt().map(|r| lf!(" · задержка {} мс", " · delay {} ms", r / 2)).unwrap_or_default();
            (lf!("Слушаете вместе · через {relay_host}{lag}", "Listening together · via {relay_host}{lag}"), OK)
        };
        ui.label(RichText::new(txt).color(col).size(12.5));
        ui.add_space(6.0);
        if host {
            let link = s.invite.link();
            ui.label(RichText::new(l!("Приглашение — отправьте друзьям:", "Invite — send it to friends:")).family(semi()));
            egui::Frame::new().fill(th().bg3).corner_radius(8).inner_margin(8).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(&link).monospace().size(11.5).color(th().text)).wrap());
            });
            ui.horizontal(|ui| {
                if pill(ui, l!("Копировать приглашение", "Copy invite"), true).clicked() {
                    ui.ctx().copy_text(lf!("Послушай со мной в Wavy: {link}", "Listen with me in Wavy: {link}"));
                    self.toast = Some((l!("Приглашение скопировано", "Invite copied").into(), false, Instant::now()));
                }
                if pill(ui, l!("Только код", "Code only"), false).on_hover_text(l!("Его можно вставить в поле «Присоединиться»", "It can be pasted into the “Join” field")).clicked() {
                    ui.ctx().copy_text(link.clone());
                    self.toast = Some((l!("Код скопирован", "Code copied").into(), false, Instant::now()));
                }
            });
            let mut allow = s.allow_add;
            if ui.checkbox(&mut allow, l!("Гости могут добавлять песни в очередь", "Guests can add songs to the queue")).changed() { acts.push(Act::Listen(Do::AllowAdd(allow))); }
        } else if let Some(st) = &s.state {
            let host_name = st.peers.first().map(|p| p.name.clone()).unwrap_or_default();
            ui.label(RichText::new(lf!("Хост: {host_name}", "Host: {host_name}")).family(semi()));
            match &st.track {
                Some(t) => {
                    let what = if self.listen.matching.as_deref() == Some(t.id.as_str()) { l!(" · ищу на YouTube…", " · looking it up on YouTube…") } else { "" };
                    ui.add(egui::Label::new(RichText::new(format!("{} {}{what}", if st.playing { "\u{E3D0}" } else { "\u{E39E}" }, Self::track_name(t))).color(th().text)).truncate());
                }
                None => { ui.label(RichText::new(l!("Сейчас ничего не играет", "Nothing is playing right now")).color(th().muted)); }
            }
            if !st.queue.is_empty() {
                egui::CollapsingHeader::new(RichText::new(lf!("Далее · {}", "Up next · {}", st.queue.len())).color(th().muted)).id_salt("lt-queue").show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                        for t in &st.queue { ui.add(egui::Label::new(RichText::new(Self::track_name(t)).size(12.5).color(th().muted)).truncate()); }
                    });
                });
            }
            ui.label(RichText::new(if st.allow_add { l!("Предложить песню: «Добавить в очередь» в меню любого трека", "Suggest a song: “Add to queue” in any track's menu") } else { l!("Хост не разрешил добавлять песни", "The host doesn't allow adding songs") }).color(th().muted).size(12.0));
        }
        ui.add_space(8.0);
        // participants
        let peers = s.peers();
        let me = s.me.clone();
        ui.label(RichText::new(lf!("Слушают · {}", "Listening · {}", peers.len().max(1))).family(semi()));
        for (i, p) in peers.iter().enumerate() {
            ui.horizontal(|ui| {
                let tag = if i == 0 { l!(" (хост)", " (host)") } else { "" };
                let you = if p.id == me { l!(" — вы", " — you") } else { "" };
                ui.label(RichText::new(format!("\u{E4C2}  {}{tag}{you}", p.name)).color(th().text));
                if host && i > 0 {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button(l!("Убрать", "Remove")).on_hover_text(l!("Гость выйдет из сессии; его сообщения больше не принимаются", "The guest leaves the session; their messages are ignored from now on")).clicked() { acts.push(Act::Listen(Do::Kick(p.id.clone()))); }
                    });
                }
            });
        }
        ui.add_space(8.0);
        // chat and reactions
        let lines = s.chat.clone();
        egui::ScrollArea::vertical().id_salt("lt-chat").max_height(120.0).stick_to_bottom(true).show(ui, |ui| {
            for l in &lines {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{}:", l.name)).family(semi()).color(if l.mine { th().accent } else { th().text }));
                    ui.label(RichText::new(emoji_icons(&l.text)).color(th().text));
                });
            }
        });
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.listen.line).hint_text(l!("Сообщение…", "Message…")).desired_width(200.0).char_limit(300));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.listen.line.trim().is_empty() {
                acts.push(Act::Listen(Do::Say(std::mem::take(&mut self.listen.line))));
                r.request_focus();
            }
            // reactions travel as emoji (phones show them natively) and are drawn here with Phosphor icons
            for (e, icon) in REACTIONS.iter().take(5) {
                if ui.small_button(*icon).clicked() { acts.push(Act::Listen(Do::Say((*e).into()))); }
            }
        });
        ui.add_space(10.0);
        let label = if host { l!("Завершить для всех", "End for everyone") } else { l!("Выйти из сессии", "Leave the session") };
        if ui.add(pill_btn(label, false)).clicked() { acts.push(Act::Listen(Do::Leave)); }
    }
}

/// Emoji → Phosphor icon: the UI fonts have no color emoji, so common reactions would be boxes.
const REACTIONS: [(&str, &str); 8] = [("👍", "\u{E48E}"), ("🔥", "\u{E242}"), ("❤", "\u{E2A8}"), ("😂", "\u{E436}"), ("🎉", "\u{E81A}"), ("👏", "\u{E6A0}"), ("👋", "\u{E580}"), ("🙂", "\u{E436}")];

fn emoji_icons(s: &str) -> String {
    let mut s = s.replace('\u{FE0F}', "");
    for (e, icon) in REACTIONS { s = s.replace(e, icon); }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guest_ids_stay_apart() {
        assert_eq!(local_id("yt_abc"), "lt:yt_abc");
    }
    #[test]
    fn reactions_become_icons() {
        assert_eq!(emoji_icons("❤️ ok 👍"), "\u{E2A8} ok \u{E48E}");
    }
}
