//! Sending games to other Pogues in the window: "Send to another Pogue…" (a game's menu, or several picked with
//! Ctrl+click), the transfers offered to this Pogue (a window asking whether to accept, with the pairing code once
//! accepted from a computer not trusted yet), the code typed when sending, and Settings' Network section. The work is
//! crate::net's.
use super::notes::About;
use super::theme::Listed;
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::theme::{Dim, Roomy};
use super::{Gui, Level, Pick};
use crate::bundle::SavesPolicy;
use crate::net::proto::Want;
use crate::netlimit::{Net, On};
use crate::net::receive::{Choice, Incoming};
use eframe::egui::{self, RichText};
use std::path::PathBuf;

/// A transfer offered to this Pogue, on screen.
pub struct OfferView {
    pub inc: Box<Incoming>,
    /// For each game: what to take, and the name it gets.
    rows: Vec<(Want, String)>,
    policy: SavesPolicy,
    base: PathBuf,
    trust: bool,
    launcher: bool,
    icons: Vec<Option<egui::TextureHandle>>,
    /// Accepted from a computer not trusted yet: the code shown, the receiving job, and the tries left after a wrong one.
    code: Option<(String, usize, Option<u32>)>,
}

/// The code to type, asked for while sending.
pub struct CodeAsk {
    transfer: String,
    peer: String,
    tries: u32,
    wrong: bool,
    reply: std::sync::mpsc::Sender<Option<String>>,
    text: String,
    focus: bool,
}

impl Gui {
    /// Start (or start again, after Settings changed) the network side: announcing and listening when allowed, looking
    /// for others always.
    pub(super) fn net_start(&mut self) {
        if let Some(mut s) = self.net.take() {
            s.stop();
        }
        let wake = self.wake();
        let name = crate::net::shown_name(&self.settings);
        self.hub.family.set_can_ask(self.arcade.is_none());
        let shown = crate::net::discover::Shown { offers: self.settings.takes_offers(), player: self.settings.visible_to_players(), family: false, gives: crate::net::source::gives() };
        match crate::net::Service::start(&name, shown, &self.hub, std::sync::Arc::new(wake)) {
            Ok(s) => {
                if let Some(e) = &s.error {
                    eprintln!("pogue: network: {e}");
                }
                self.net = Some(s);
            }
            Err(e) => eprintln!("pogue: network: {e}"),
        }
    }

    /// What the network side and the transfers' jobs said.
    pub(super) fn net_poll(&mut self, ctx: &egui::Context) {
        if self.net.is_none() && !self.net_tried {
            self.net_tried = true;
            crate::net::receive::clean_old();
            self.net_start();
        }
        // the name or the switch changed in Settings: the network hears it once the typing stops
        if self.net_dirty.is_some_and(|t| t.elapsed() > std::time::Duration::from_millis(800)) {
            self.net_dirty = None;
            self.net_start();
        } else if self.net_dirty.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        let events: Vec<crate::net::Event> = match &self.net {
            Some(s) => s.events.try_iter().collect(),
            None => return,
        };
        for e in events {
            match e {
                crate::net::Event::Peers => ctx.request_repaint(),
                crate::net::Event::Offer(inc) => self.net_offered(ctx, inc),
                crate::net::Event::Resume(inc) => {
                    if let Some(st) = inc.resume.clone() {
                        let title = t!("Receiving from {name}", name = inc.name);
                        self.net_receive(*inc, st.choice, None, title);
                    }
                }
                crate::net::Event::Connect(a) => self.family_asked(ctx, a),
                crate::net::Event::ConnectGone(key) => self.family_ask_gone(&key),
                crate::net::Event::OfferGone(transfer) => {
                    if let Some(i) = self.net_offers.iter().position(|o| o.inc.transfer == transfer && o.code.is_none()) {
                        let o = self.net_offers.remove(i);
                        self.banner(About::Person(o.inc.name.clone()), Level::Info, t!("{name} took back its offer.", name = o.inc.name));
                    }
                }
            }
        }
    }

    fn net_offered(&mut self, ctx: &egui::Context, inc: Box<Incoming>) {
        let rows = inc.offer.games.iter().zip(&inc.here).map(|(g, here)| {
            let want = match here {
                Some(_) if g.saves > 0 => Want::Saves,
                Some(_) => Want::None,
                None if inc.offer.what == "saves" => Want::None,
                None => Want::All,
            };
            (want, g.title.clone())
        }).collect();
        // the saves here newer than those coming: each file the newer, unless the player says otherwise
        let newer_here = inc.offer.games.iter().zip(&inc.saves_here).any(|(g, h)| h.is_some_and(|h| h > g.saves_newest));
        let icons = inc.icons.iter().enumerate().map(|(i, ic)| ic.as_ref().map(|(rgba, w, h)| {
            ctx.load_texture(format!("net-icon-{}-{i}", inc.transfer), egui::ColorImage::from_rgba_unmultiplied([*w as usize, *h as usize], rgba),
                             egui::TextureOptions::LINEAR)
        })).collect();
        self.net_offers.push(OfferView { inc, rows, policy: if newer_here { SavesPolicy::Newer } else { SavesPolicy::Replace },
                                         base: crate::paths::games_dir(), trust: false,
                                         launcher: self.settings.install_launcher, icons, code: None });
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
    }

    /// For testing: a game offered with all that can be said about what comes along (POGUE_TEST_DIALOG=offer).
    pub(super) fn test_offer(&mut self) {
        use crate::net::proto::{OfferGame, Part};
        let part = |name: &str, size| Part { name: name.into(), sha256: name.into(), size, ..Default::default() };
        let mut inc = placeholder_incoming();
        inc.name = "Ana's computer".into();
        inc.offer.what = "games".into();
        inc.offer.games = vec![OfferGame { id: "kites".into(), title: "Kites".into(), kind: "console".into(), console: Some("ps2".into()), size: 4_400_000_000, ..Default::default() }];
        inc.here = vec![None];
        inc.saves_here = vec![None];
        inc.icons = vec![None];
        inc.parts.take = vec![part("ps2/runtime", 60_000_000), part("own/ps2/bios.bin", 4 << 20)];
        inc.parts.unchecked = vec!["ps2/runtime".into()];
        inc.parts.refused = vec![part("ps2/patches", 9_000_000)];
        self.net_offers.push(OfferView { inc: Box::new(inc), rows: vec![(Want::All, "Kites".into())], base: crate::paths::games_dir(), icons: vec![None], ..placeholder() });
    }

    #[cfg(debug_assertions)]
    pub(super) fn net_codes_test(&mut self, peer: &str) {
        self.net_codes.push(CodeAsk { transfer: "0".into(), peer: peer.into(), tries: 3, wrong: false, reply: std::sync::mpsc::channel().0, text: String::new(), focus: true });
    }

    /// Start receiving: a job that can be cancelled.
    fn net_receive(&mut self, inc: Incoming, choice: Choice, code: Option<String>, title: String) -> Option<usize> {
        let session = inc.session.lock().unwrap().take()?;
        let id = self.net.as_ref()?.id.clone();
        let info = inc.info();
        Some(self.jobs.spawn_cancellable(title, move |ctx| crate::net::receive::run(ctx, id, info, session, choice, code)))
    }

    /// Received games: set up in the queue, as an install is.
    pub(super) fn net_received(&mut self, r: crate::net::receive::Received) {
        let rt = self.rt.clone();
        let title = t!("Setting up what {name} sent", name = r.from);
        self.jobs.queue(title, move |ctx| crate::net::receive::install(ctx, &rt, r));
    }

    pub(super) fn net_paired(&mut self, transfer: &str, ok: bool, tries: u32) {
        self.family_paired(transfer, ok, tries);
        if ok {
            self.net_offers.retain(|o| o.inc.transfer != transfer);
            self.net_codes.retain(|c| c.transfer != transfer);
        } else if let Some(o) = self.net_offers.iter_mut().find(|o| o.inc.transfer == transfer) {
            if let Some(c) = o.code.as_mut() {
                c.2 = Some(tries);
            }
            if tries == 0 {
                self.net_offers.retain(|o| o.inc.transfer != transfer);
            }
        }
    }

    pub(super) fn net_ask_code(&mut self, transfer: String, peer: String, tries: u32, wrong: bool, reply: std::sync::mpsc::Sender<Option<String>>) {
        self.net_codes.retain(|c| c.transfer != transfer);
        self.net_codes.push(CodeAsk { transfer, peer, tries, wrong, reply, text: String::new(), focus: true });
    }

    /// The windows of transfers offered here, and of codes to type for those sent.
    pub(super) fn net_windows(&mut self, ctx: &egui::Context) {
        // offers whose receiving job has ended (a failure, a cancel) go
        let jobs = &self.jobs;
        self.net_offers.retain(|o| o.code.as_ref().is_none_or(|(_, job, _)| {
            jobs.list.iter().any(|j| j.id == *job && matches!(j.state, crate::jobs::JobState::Queued | crate::jobs::JobState::Running))
        }));
        let mut i = 0;
        while i < self.net_offers.len() {
            let mut o = std::mem::replace(&mut self.net_offers[i], placeholder());
            let keep = self.offer_window(ctx, &mut o, i);
            self.net_offers[i] = o;
            if keep {
                i += 1;
            } else {
                let o = self.net_offers.remove(i);
                crate::net::receive::done_asking(&o.inc.id);
            }
        }
        let mut i = 0;
        while i < self.net_codes.len() {
            if self.code_window(ctx, i) {
                i += 1;
            } else {
                self.net_codes.remove(i);
            }
        }
    }

    /// One offer's window: false once it's answered (or gone).
    fn offer_window(&mut self, ctx: &egui::Context, o: &mut OfferView, n: usize) -> bool {
        let mut keep = true;
        let title = if o.inc.offer.what == "saves" { t!("Saves from {name}", name = o.inc.name) } else { t!("Games from {name}", name = o.inc.name) };
        let id = ("net-offer", o.inc.transfer.clone());
        super::theme::asking(ctx, id, if o.code.is_some() { 420.0 } else { 600.0 }, egui::Vec2::splat(20.0 * n as f32), |ui| {
                if let Some((code, _, wrong)) = &o.code {
                    if super::theme::code_shown(ui, &o.inc.name, code, t!("Once it's typed there, the games come. This code is for this transfer only.").as_ref(), wrong.map(|n| n as usize)) {
                        self.jobs.cancel(o.code.as_ref().unwrap().1);
                        keep = false;
                    }
                    return;
                }
                ui.heading(title);
                ui.label(if o.inc.offer.what == "saves" { // not translated: the words are below
                    t!("{name} wants to send you saves for games you have.", name = o.inc.name)
                } else {
                    t!("{name} wants to send you games.", name = o.inc.name)
                });
                let who = crate::net::identity::short(&o.inc.id);
                if o.inc.trusted {
                    ui.dim(t!("A computer you trust ({id}).", id = who));
                } else {
                    ui.dim(t!("Its ID is {id}. Once you accept, you'll get a code to type on that computer, so you know it's the computer you think.", id = who));
                }
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    for (k, g) in o.inc.offer.games.iter().enumerate() {
                        ui.push_id(k, |ui| {
                            ui.horizontal(|ui| {
                                match o.icons.get(k).and_then(|t| t.as_ref()) {
                                    Some(t) => { ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(40.0, 40.0))); }
                                    None => {
                                        let (r, _) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
                                        let logo = super::cover::Logo::of_kind(&g.kind, g.console.as_deref());
                                        super::cover::paint(ui, ui.painter(), r, 5.0, &g.title, &g.title, logo);
                                    }
                                }
                                ui.vertical(|ui| {
                                    let (want, name) = &mut o.rows[k];
                                    let here = o.inc.here[k].is_some();
                                    let kind = crate::i18n::tr(crate::bundle::Item { kind: g.kind.clone(), console: g.console.clone(), ..Default::default() }.kind_label()).to_string();
                                    if here || o.inc.offer.what == "saves" {
                                        ui.label(RichText::new(name.as_str()).strong());
                                        if here {
                                            ui.horizontal(|ui| {
                                                ui.dim(t!("Already here."));
                                                if g.saves > 0 {
                                                    super::theme::radio(ui, want, Want::Saves, t!("Take its saves ({size})", size = crate::util::human_size(g.saves)));
                                                }
                                                super::theme::radio(ui, want, Want::None, t!("Skip"));
                                            });
                                        } else {
                                            *want = Want::None;
                                            ui.dim(t!("Not here: its saves can't be used without it."));
                                        }
                                    } else {
                                        ui.horizontal(|ui| {
                                            let mut on = *want == Want::All;
                                            super::check(ui, &mut on, "");
                                            *want = if on { Want::All } else { Want::None };
                                            ui.add_enabled(on, egui::TextEdit::singleline(name).desired_width(380.0).roomy());
                                        });
                                        let size = crate::util::human_size(g.size);
                                        if g.saves > 0 {
                                            ui.dim(t!("{kind}, {size}, with its saves ({saves})", kind, size, saves = crate::util::human_size(g.saves)));
                                        } else {
                                            ui.dim(t!("{kind}, {size}", kind, size));
                                        }
                                    }
                                    if let Some(why) = crate::bundle::why_saves_stay(&g.saves_stay) {
                                        ui.dim(crate::i18n::tr(why));
                                    }
                                });
                            });
                        });
                    }
                });
                // saves where the game has some already
                let clash = o.inc.offer.games.iter().zip(&o.rows).zip(&o.inc.saves_here)
                    .any(|((g, (w, _)), h)| h.is_some() && g.saves > 0 && *w != Want::None);
                if clash {
                    let newer = o.inc.offer.games.iter().zip(&o.inc.saves_here).any(|(g, h)| h.is_some_and(|h| h > g.saves_newest));
                    ui.label(RichText::new(t!("Saves already here")).strong());
                    if newer {
                        ui.colored_label(super::theme::warn(ui), t!("Some saves here are newer than those coming."));
                    }
                    super::theme::radio(ui, &mut o.policy, SavesPolicy::Replace, t!("Replace them (the ones here are backed up first)"));
                    super::theme::radio(ui, &mut o.policy, SavesPolicy::Newer, t!("Keep the newer of each file"));
                    super::theme::radio(ui, &mut o.policy, SavesPolicy::Skip, t!("Keep the ones here"));
                }
                let taking = o.rows.iter().any(|(w, _)| *w == Want::All);
                if taking {
                    ui.horizontal(|ui| {
                        ui.label(t!("Games go into {folder}", folder = o.base.display()));
                        if ui.button(t!("Change…")).clicked() {
                            self.pick(Pick::NetDest(o.inc.transfer.clone()));
                        }
                    });
                    parts_ui(ui, &o.inc.name, &o.inc.parts);
                    super::check(ui, &mut o.launcher, t!("Add launchers to the applications menu"));
                }
                if !o.inc.trusted {
                    super::check(ui, &mut o.trust, t!("Always trust this computer (no code next time)"));
                }
                let n = o.rows.iter().filter(|(w, _)| *w != Want::None).count();
                let size: u64 = o.inc.offer.games.iter().zip(&o.rows).map(|(g, (w, _))| match w {
                    Want::All => g.size.saturating_add(g.saves),
                    Want::Saves => g.saves,
                    Want::None => 0,
                }).chain(taking.then(|| o.inc.parts.size())).fold(0u64, u64::saturating_add);
                let free = free_space(&o.base);
                let needed = size.saturating_add(crate::net::receive::SPARE);
                let room = free.is_none_or(|f| f > needed);
                if !room {
                    ui.colored_label(super::theme::red(ui), t!("There isn't room: {size} needed, {free} free.", size = crate::util::human_size(needed),
                                                               free = crate::util::human_size(free.unwrap_or(0))));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let label = if n > 0 && !taking { t!("Accept the saves ({size})", size = crate::util::human_size(size)).to_string() }
                                else { tn!(n, "Accept {n} game ({size})", "Accept {n} games ({size})", size = crate::util::human_size(size)) };
                    if ui.add_enabled(n > 0 && room, egui::Button::new(RichText::new(label).bold())).clicked() {
                        let choice = Choice {
                            games: o.inc.offer.games.iter().zip(&o.rows).map(|(g, (w, _))| (g.id.clone(), *w)).collect(),
                            titles: o.inc.offer.games.iter().zip(&o.rows).map(|(g, (_, t))| (g.id.clone(), t.trim().to_string())).collect(),
                            saves: o.policy,
                            base: o.base.clone(),
                            parts: if taking { o.inc.parts.take.clone() } else { Vec::new() },
                            launcher: o.launcher,
                            trust: o.trust,
                        };
                        let code = (!o.inc.trusted).then(crate::net::pair::new_code);
                        let title = t!("Receiving from {name}", name = o.inc.name);
                        let inc = std::mem::replace(&mut o.inc, Box::new(placeholder_incoming()));
                        let transfer = inc.transfer.clone();
                        let (name, id) = (inc.name.clone(), inc.id.clone());
                        let job = self.net_receive(*inc, choice, code.clone(), title);
                        // keep what the window needs to show the code
                        o.inc.transfer = transfer;
                        o.inc.name = name;
                        o.inc.id = id;
                        match (job, code) {
                            (Some(j), Some(c)) => o.code = Some((c, j, None)),
                            _ => keep = false,
                        }
                    }
                    if ui.button(t!("Decline")).clicked() {
                        let session = o.inc.session.lock().unwrap().take();
                        if let Some(mut s) = session {
                            let ip = s.ch.peer_addr().map(|a| a.ip());
                            crate::net::receive::mute(&o.inc.id, ip);
                            std::thread::spawn(move || {
                                let _ = s.ch.send_json(&crate::net::proto::Msg::Decision(crate::net::proto::Decision {
                                    accept: false, ..Default::default() }));
                            });
                        }
                        keep = false;
                    }
                });
            });
        keep
    }

    /// The code window for a transfer being sent: false once answered.
    fn code_window(&mut self, ctx: &egui::Context, i: usize) -> bool {
        let mut keep = true;
        let c = &mut self.net_codes[i];
        let id = ("net-code", c.transfer.clone());
        super::theme::asking(ctx, id, 420.0, egui::Vec2::ZERO, |ui| {
                let r = ui.vertical_centered(|ui| {
                    ui.add_space(4.0);
                    ui.heading(t!("Pair with {name}", name = c.peer));
                    ui.label(t!("{name} accepted. Type the code it shows, so it knows this is your computer.", name = c.peer));
                    if c.wrong {
                        ui.colored_label(super::theme::warn(ui), tn!(c.tries as usize, "That code was wrong: {n} try left.", "That code was wrong: {n} tries left."));
                    }
                    ui.add_space(8.0);
                    let r = ui.add(egui::TextEdit::singleline(&mut c.text).font(egui::FontId::monospace(28.0)).horizontal_align(egui::Align::Center)
                        .desired_width(200.0).hint_text("123 456").roomy());
                    ui.add_space(8.0);
                    r
                }).inner;
                if std::mem::take(&mut c.focus) {
                    r.request_focus();
                }
                let digits = crate::net::pair::clean(&c.text);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                super::theme::middle(ui, |ui| {
                    if (ui.add_enabled(digits.len() == 6, egui::Button::new(RichText::new(t!("Pair")).bold())).clicked() || enter) && digits.len() == 6 {
                        let _ = c.reply.send(Some(digits.clone()));
                        keep = false;
                    }
                    if ui.button(t!("Cancel")).clicked() {
                        let _ = c.reply.send(None);
                        keep = false;
                    }
                });
            });
        keep
    }

    /// The games a send is for: those picked with Ctrl+click when this one is among them, else this one.
    pub(super) fn ask_send(&mut self, ids: Vec<String>, saves_only: bool) {
        self.dialog = Some(Dialog::NetSend { ids, saves: false, saves_only, peer: None });
    }

    pub(super) fn send_dialog(&mut self, ui: &mut egui::Ui, ids: &[String], saves: &mut bool, saves_only: bool, peer: &mut Option<String>) -> Outcome {
        let apps: Vec<crate::apps::App> = ids.iter().filter_map(|id| self.apps.iter().find(|a| &a.id() == id).cloned()).collect();
        let what = match apps.as_slice() {
            [a] => self.title_of(a),
            _ => tn!(apps.len(), "{n} game", "{n} games"),
        };
        ui.heading(if saves_only { t!("Send the saves of {what} to another Pogue", what) } else { t!("Send {what} to another Pogue", what) });
        let peers: Vec<_> = self.net.as_ref().map(|s| s.peers()).unwrap_or_default().into_iter().filter(|p| p.offers).collect();
        if peers.is_empty() {
            ui.horizontal(|ui| {
                super::shade::turning(ui, None);
                ui.label(t!("Looking for other Pogues on this network…"));
            });
            ui.dim(t!("They need to be open, on the same network, with \"Let other Pogues on this network find me\" on in Settings, Network."));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        } else {
            ui.label(t!("Send to:"));
            if let ([p], None) = (peers.as_slice(), &peer) {
                *peer = Some(p.id.clone());
            }
            let trusted = super::lately(ui.ctx(), "trusted", crate::net::identity::trusted);
            for p in &peers {
                let mine = trusted.iter().any(|t| crate::net::identity::unhex(&t.key).is_some_and(|k| crate::net::identity::fingerprint(&k) == p.id));
                let label = if mine { format!("🖥  {}   ✔", p.name) } else { format!("🖥  {}", p.name) };
                let r = ui.selectable_label(peer.as_deref() == Some(p.id.as_str()), RichText::new(label).size(super::theme::LARGE))
                    .on_hover_text(t!("Pogue {version}, ID {id}", version = p.pogue, id = crate::net::identity::short(&p.id)));
                if r.clicked() {
                    *peer = Some(p.id.clone());
                }
            }
        }
        if !saves_only {
            super::check(ui, saves, if apps.len() == 1 { t!("Send its saves too") } else { t!("Send their saves too") })
                .on_hover_text(t!("The saves Pogue finds for each game: a Store app's, folders named after a Windows game in its Documents and \
                                   AppData, and a console game's with its save states. DOS and Windows 3.x games keep theirs in their own folder, which always goes."));
            if *saves {
                for a in &apps {
                    if let Some(why) = crate::bundle::why_saves_stay(crate::bundle::saves_that_stay(a)) {
                        ui.dim(format!("{}: {}", self.title_of(a), crate::i18n::tr(why)));
                    }
                }
            }
        }
        ui.add_space(6.0);
        let chosen = peer.as_ref().and_then(|id| peers.iter().find(|p| &p.id == id)).cloned();
        ui.horizontal(|ui| {
            if ui.add_enabled(chosen.is_some() && !apps.is_empty(), egui::Button::new(RichText::new(t!("Send")).bold())).clicked() {
                let p = chosen.clone().unwrap();
                let Some(net) = self.net.as_ref() else { return Outcome::Close };
                let id = net.id.clone();
                let rt = self.rt.clone();
                let req = crate::net::send::Request { peer: p.clone(), apps: apps.clone(), saves: *saves, saves_only,
                                                      name: crate::net::computer_name(&self.settings) };
                let title = if saves_only { t!("Sending saves to {name}", name = p.name) } else { t!("Sending to {name}", name = p.name) };
                self.jobs.spawn_cancellable(title, move |ctx| crate::net::send::run(ctx, &rt, id, req));
                self.picked.clear();
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    /// Settings' Network section.
    pub(super) fn network_settings(&mut self, ui: &mut egui::Ui) {
        super::theme::headline(ui, t!("Network for games"));
        let was = self.settings.games_net;
        for n in Net::ALL {
            super::theme::radio(ui, &mut self.settings.games_net, n, crate::i18n::tr(n.label())).on_hover_text(crate::i18n::tr(n.about()));
        }
        ui.dim(crate::i18n::tr(self.settings.games_net.about()));
        let changed = self.runners_net_settings(ui);
        ui.dim(t!("For games from their next start; a game's options can say otherwise. Pogue's own downloads, updates and sharing go on as usual."));
        if self.settings.games_net != Net::Internet && self.apps.iter().any(|a| self.launcher_unlimited(a)) {
            ui.dim(t!("Games that Steam or another launcher starts can't be limited. Pogue asks before it starts one."));
        }
        if self.settings.games_net != was || changed {
            self.settings.save();
            crate::android::keep_out_soon();
        }
        ui.add_space(6.0);
        let before = (self.settings.network_visible, self.settings.network_name.clone(), self.settings.network_pass_on);
        super::check(ui, &mut self.settings.network_visible, t!("Let other Pogues on this network find me"))
            .on_hover_text(t!("Other Pogues on this network see this computer by its name and can offer it games and saves. Nothing \
                               comes without you accepting it here."));
        // (nothing is handed on by a computer that isn't to be found, whatever was chosen here)
        let found = crate::net::source::may_be_found(&self.settings);
        let mut shares = self.settings.network_pass_on && found;
        ui.add_enabled_ui(found, |ui| super::check(ui, &mut shares, t!("Share what games run on with other Pogues on this network"))).inner
            .on_hover_text(t!("Each file that Pogue and the games need is downloaded from the internet once, and then passed on between the \
                               computers here. Your games, saves, settings and BIOS files are never passed on this way."));
        if found {
            self.settings.network_pass_on = shares;
        } else {
            ui.dim(t!("Nothing is shared while other Pogues can't find this one."));
        }
        super::theme::headline(ui, t!("This computer's name"));
        let host = { let mut s = self.settings.clone(); s.network_name.clear(); crate::net::computer_name(&s) };
        ui.add(egui::TextEdit::singleline(&mut self.settings.network_name).hint_text(host).desired_width(280.0).roomy());
        if let Some(s) = &self.net {
            ui.dim(t!("This Pogue's ID: {id}", id = crate::net::identity::short(&s.id.fingerprint())));
            if let Some(e) = &s.error {
                ui.colored_label(super::theme::warn(ui), e);
            }
        }
        super::theme::headline(ui, t!("Trusted computers"));
        let trusted = super::lately(ui.ctx(), "trusted", crate::net::identity::trusted);
        if trusted.is_empty() {
            ui.dim(t!("None yet. A computer is trusted when you tick \"Always trust this computer\" while accepting from it."));
        }
        for t in trusted {
            ui.horizontal(|ui| {
                let id = crate::net::identity::unhex(&t.key).map(|k| crate::net::identity::short(&crate::net::identity::fingerprint(&k))).unwrap_or_default();
                ui.label(format!("🖥  {}", t.name));
                ui.dim(id);
                if ui.button(t!("Remove")).on_hover_text(t!("It will need a code again next time it sends")).clicked() {
                    crate::net::identity::untrust(&t.key);
                }
            });
        }
        ui.add_space(6.0);
        self.family_settings(ui);
        if before != (self.settings.network_visible, self.settings.network_name.clone(), self.settings.network_pass_on) {
            self.settings.save();
            self.net_dirty = Some(std::time::Instant::now());
        }
        ui.add_space(6.0);
        self.peers_settings(ui);
    }

    /// The same for each runner that is here, or that something was chosen for. Whether it changed.
    fn runners_net_settings(&mut self, ui: &mut egui::Ui) -> bool {
        // (asked now and then: it is looked up on the disk)
        if self.net_runners.as_ref().is_none_or(|(t, _)| t.elapsed().as_secs() >= 3) {
            self.net_runners = Some((std::time::Instant::now(), On::all().filter(|o| o.is_here()).collect()));
        }
        let here = self.net_runners.as_ref().map(|r| r.1.clone()).unwrap_or_default();
        let all = t!("As for all games ({level})", level = crate::i18n::tr(self.settings.games_net.label()));
        let listed: Vec<On> = On::all().filter(|o| here.contains(o) || self.settings.runner_net(*o).is_some()).collect();
        let mut changed = false;
        super::theme::headline(ui, t!("What games run on"));
        egui::Grid::new("runners_net").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            for on in listed {
                let was = self.settings.runner_net(on);
                let mut now = was;
                let usual = on.usual(self.settings.games_net);
                let all = if usual == self.settings.games_net { all.clone() } else { t!("Default ({program})", program = crate::i18n::tr(usual.label())) };
                let name = |n: Option<Net>| n.map_or(all.as_str(), |n| crate::i18n::tr(n.label()));
                ui.label(on.label());
                egui::ComboBox::from_id_salt(("runner_net", on.key())).width(super::theme::fits(ui, 260.0)).selected_text(name(now)).list(ui, |ui| {
                    ui.selectable_value(&mut now, None, name(None));
                    for n in Net::ALL {
                        ui.selectable_value(&mut now, Some(n), name(Some(n))).on_hover_text(crate::i18n::tr(n.about()));
                    }
                });
                ui.end_row();
                if now != was {
                    self.settings.set_runner_net(on, now);
                    changed = true;
                }
            }
        });
        changed
    }

    /// The folder chosen for an offer's games.
    pub(super) fn net_dest(&mut self, transfer: &str, dir: PathBuf) {
        if let Some(o) = self.net_offers.iter_mut().find(|o| o.inc.transfer == transfer) {
            o.base = dir;
        }
    }
}

/// What comes with a game, how much each is, and what is to be said about it.
pub(super) fn parts_ui(ui: &mut egui::Ui, from: &str, p: &crate::net::parts::Sifted) {
    if !p.take.is_empty() {
        ui.dim(t!("Comes along, as it is missing here:"));
        for (what, size) in crate::net::parts::shown(&p.take) {
            let text = if size > 0 { t!("{kind}, {size}", kind = what, size = crate::util::human_size(size)).to_string() } else { what.to_string() };
            let c = super::theme::dim(ui);
            super::theme::point(ui, RichText::new(text).color(c));
        }
    }
    if !p.unchecked.is_empty() {
        let text = t!("Pogue can't check this at the moment, as it needs the internet for that: {what}. Take it only if you trust {name}.", what = p.names_unchecked(), name = from);
        ui.add(egui::Label::new(RichText::new(text).color(super::theme::warn(ui))).wrap());
    }
    if !p.refused.is_empty() {
        let text = t!("Not taken from {name}, as it isn't what its makers publish: {what}. Pogue downloads it itself.", name = from, what = p.names_refused());
        ui.add(egui::Label::new(RichText::new(text).color(super::theme::warn(ui))).wrap());
    }
    if !p.take.is_empty() || !p.refused.is_empty() {
        ui.dim(t!("A game is a program that somebody else gives you: it can do on this computer what you can."));
    }
}

pub(super) fn free_space(p: &std::path::Path) -> Option<u64> {
    // the nearest folder there is
    let mut p = p.to_path_buf();
    while !p.exists() {
        p = p.parent()?.to_path_buf();
    }
    let c = std::ffi::CString::new(p.to_string_lossy().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

fn placeholder_incoming() -> Incoming {
    Incoming { transfer: String::new(), name: String::new(), id: String::new(), trusted: false, offer: Default::default(),
               icons: Vec::new(), here: Vec::new(), saves_here: Vec::new(), parts: Default::default(),
               session: Default::default(), resume: None }
}

fn placeholder() -> OfferView {
    OfferView { inc: Box::new(placeholder_incoming()), rows: Vec::new(), policy: SavesPolicy::Replace, base: PathBuf::new(),
                trust: false, launcher: false, icons: Vec::new(), code: None }
}
