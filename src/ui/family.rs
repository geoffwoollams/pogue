//! "Shared libraries": the computers connected with this one, connecting with another, their games to look through and get,
//! and the line that says who is copying what from here. The work is net/family.rs's.
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::theme::Dim;
use super::{Gui, Level};
use crate::jobs::JobState;
use crate::net::family::{self, Asked, Connected, Getting, Happened, Shared, Standing, Visit};
use crate::net::{parts, Peer};
use crate::util::human_size;
use eframe::egui::{self, RichText};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

const ROW: f32 = 54.0;

pub enum Page {
    /// The computers.
    All,
    /// One to connect with: its id and name.
    Connect(String, String),
    /// One whose games are shown.
    Games,
    /// And what they run on.
    Things,
    Disconnect(Connected),
}

/// Somebody who wants to be connected, on screen.
struct Ask {
    asked: Asked,
    /// Once the player said yes: the code, the job, and the tries left after a wrong one.
    code: Option<(String, usize, Option<u32>)>,
}

#[derive(Default)]
pub(super) struct Family {
    connected: Vec<Connected>,
    looked: Option<Instant>,
    asks: Vec<Ask>,
    visit: Option<Visit>,
    search: String,
    /// Only those that aren't in the library here.
    missing: bool,
    picked: BTreeSet<String>,
    pictures: HashMap<String, (usize, egui::TextureHandle)>,
    /// Which of the games shown are here: for the list and the library it was worked out with.
    here: Option<(usize, u64, HashSet<usize>)>,
    /// Games were being set up a moment ago.
    setting_up: bool,
    /// Kinds of what games run on that are picked, by their labels.
    kinds: BTreeSet<String>,
    /// Whether to take what can't be checked: from whom, what, and where the answer goes.
    unchecked: Vec<(String, String, std::sync::mpsc::Sender<bool>, std::sync::Weak<()>)>,
}

impl Family {
    fn begin(&mut self, visit: Visit) {
        *self = Family { asks: std::mem::take(&mut self.asks), unchecked: std::mem::take(&mut self.unchecked), connected: std::mem::take(&mut self.connected), looked: self.looked, setting_up: self.setting_up,
                         visit: Some(visit), ..Default::default() };
    }

    fn leave(&mut self) {
        self.visit = None;
        self.pictures.clear();
        self.picked.clear();
        self.kinds.clear();
        self.here = None;
    }
}

fn older(p: &Peer) -> bool {
    p.pogue != crate::selfinstall::VERSION && crate::github::newer(family::SINCE, &p.pogue)
}

/// A point of what connecting means.
fn point(ui: &mut egui::Ui, text: &str) {
    ui.horizontal_top(|ui| {
        ui.label("•");
        ui.add(egui::Label::new(text).wrap());
    });
}

fn on_list(kinds: &BTreeSet<String>, g: &parts::Group) -> bool {
    kinds.contains(&g.label)
}

fn kind(g: &Shared) -> &'static str {
    crate::i18n::tr(crate::bundle::Item { kind: g.game.kind.clone(), console: g.game.console.clone(), ..Default::default() }.kind_label())
}

impl Gui {
    pub(super) fn open_family(&mut self) {
        self.family.leave();
        self.family.looked = None;
        self.nearby.stale = true;
        self.dialog = Some(Dialog::Family { page: Page::All });
    }

    /// The computers connected with this one, as they are about now.
    fn connected(&mut self) -> &[Connected] {
        if self.family.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            self.family.looked = Some(Instant::now());
            self.family.connected = self.hub.family.list();
        }
        &self.family.connected
    }

    /// Whether the network side is to know the library's games.
    pub(super) fn family_looks(&mut self) -> bool {
        matches!(self.dialog, Some(Dialog::Family { .. })) || !self.connected().is_empty()
    }

    pub(super) fn family_poll(&mut self) {
        for h in self.hub.family.happened() {
            self.family.looked = None;
            match h {
                Happened::Ended(name) => self.banner(Level::Info, t!("{name} isn't connected with this computer any more: you no longer see each other's games.", name)),
            }
        }
        let came = self.hub.family.arrived();
        self.nearby.expect(came);
        let busy = self.jobs.list.iter().any(|j| matches!(j.state, JobState::Queued | JobState::Running));
        if std::mem::replace(&mut self.family.setting_up, busy) && !busy {
            self.hub.family.all_set_up();
            if let Some(v) = &self.family.visit {
                v.things_changed();
            }
        }
        if self.family.visit.is_some() && !matches!(self.dialog, Some(Dialog::Family { .. })) {
            self.family.leave();
        }
    }

    // ----------------------------------------------------------------------------------------------------- being asked

    pub(super) fn family_asked(&mut self, ctx: &egui::Context, asked: Asked) {
        self.family.asks.push(Ask { asked, code: None });
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
    }

    pub(super) fn family_ask_gone(&mut self, key: &str) {
        if let Some(i) = self.family.asks.iter().position(|a| a.asked.key == key && a.code.is_none()) {
            let a = self.family.asks.remove(i);
            self.banner(Level::Info, t!("{name} doesn't want to connect any more.", name = a.asked.name));
        }
    }

    /// The code was typed at the other computer.
    pub(super) fn family_paired(&mut self, key: &str, ok: bool, tries: u32) {
        if ok || tries == 0 {
            self.family.asks.retain(|a| a.asked.key != key);
        } else if let Some(c) = self.family.asks.iter_mut().find(|a| a.asked.key == key).and_then(|a| a.code.as_mut()) {
            c.2 = Some(tries);
        }
    }

    pub(super) fn family_windows(&mut self, ctx: &egui::Context) {
        let mut asks = std::mem::take(&mut self.family.asks);
        let running = |id: usize| self.jobs.list.iter().any(|j| j.id == id && matches!(j.state, JobState::Queued | JobState::Running));
        asks.retain(|a| a.code.as_ref().is_none_or(|c| running(c.1)));
        asks.retain_mut(|a| {
            let keep = self.ask_window(ctx, a);
            if !keep {
                crate::net::receive::done_asking(&a.asked.id);
            }
            keep
        });
        asks.append(&mut self.family.asks);
        self.family.asks = asks;
        self.unchecked_window(ctx);
    }

    pub(super) fn family_ask_unchecked(&mut self, peer: String, what: String, reply: std::sync::mpsc::Sender<bool>, waits: std::sync::Weak<()>) {
        self.family.unchecked.push((peer, what, reply, waits));
    }

    /// Nothing here can say whether some of it is right: the player does.
    fn unchecked_window(&mut self, ctx: &egui::Context) {
        // (a job that was stopped waits for no answer)
        self.family.unchecked.retain(|u| u.3.strong_count() > 0);
        let Some((name, what, reply, _)) = self.family.unchecked.first() else { return };
        let mut said = None;
        let width = (ctx.screen_rect().width() - 60.0).clamp(240.0, 480.0);
        egui::Window::new(t!("Take these from {name} unchecked?", name)).id(egui::Id::new("family-unchecked")).collapsible(false).resizable(false)
            .order(egui::Order::Foreground).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(t!("Pogue normally compares what games run on with the lists of those who make it. Without the internet it can't do that for these:"));
                ui.label(RichText::new(what).bold());
                ui.label(t!("Take them from {name} anyway? They are programs, so say yes only if you trust that computer. If you say yes, Pogue won't ask again for that computer.", name));
                ui.horizontal_wrapped(|ui| {
                    if ui.button(RichText::new(t!("Yes, take them")).bold()).clicked() {
                        said = Some(true);
                    }
                    if ui.button(t!("Leave them out")).clicked() {
                        said = Some(false);
                    }
                });
            });
        if let Some(yes) = said {
            // (its job may have been stopped)
            let _ = reply.send(yes);
            self.family.unchecked.remove(0);
        }
    }

    /// Somebody wants to be connected: false once that is answered.
    fn ask_window(&mut self, ctx: &egui::Context, a: &mut Ask) -> bool {
        let mut keep = true;
        let name = a.asked.name.clone();
        let width = (ctx.screen_rect().width() - 60.0).clamp(240.0, 480.0);
        egui::Window::new(t!("Connect with {name}?", name)).id(egui::Id::new(("family-ask", &a.asked.key))).collapsible(false).resizable(false)
            .order(egui::Order::Foreground).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 8.0;
                if let Some((code, job, wrong)) = &a.code {
                    ui.heading(t!("Type this code on {name}", name));
                    ui.label(RichText::new(crate::net::pair::show(code)).monospace().size(42.0).strong());
                    ui.label(t!("Once it's typed there, the two computers are connected."));
                    if let Some(left) = wrong {
                        ui.colored_label(super::theme::warn(ui), tn!(*left as usize, "The code typed there was wrong: {n} try left.",
                                                                     "The code typed there was wrong: {n} tries left."));
                    }
                    if ui.button(t!("Cancel")).clicked() {
                        self.jobs.cancel(*job);
                        keep = false;
                    }
                    return;
                }
                ui.label(t!("{name} wants to connect with this computer, so you can share your games.", name));
                self.what_it_means(ui, &name);
                ui.dim(t!("The other computer's ID is {id}. Once you say yes, you'll get a code to type on it, so you know it's the computer you think.",
                          id = crate::net::identity::short(&a.asked.id)));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new(t!("Yes, connect")).bold()).clicked() {
                        // (it may have gone at this moment)
                        let Some(session) = a.asked.session.lock().unwrap().take() else { keep = false; return };
                        let (hub, key, name, code) = (self.hub.clone(), a.asked.key.clone(), name.clone(), crate::net::pair::new_code());
                        let shown = code.clone();
                        let job = self.jobs.spawn_cancellable(t!("Connecting with {name}", name), move |ctx| family::accept(ctx, &hub, &key, &name, session, &code));
                        a.code = Some((shown, job, None));
                    }
                    if ui.button(t!("No")).clicked() {
                        if let Some(mut s) = a.asked.session.lock().unwrap().take() {
                            crate::net::receive::mute(&a.asked.id, s.ch.peer_addr().map(|a| a.ip()));
                            std::thread::spawn(move || {
                                let _ = s.ch.send_json(&crate::net::proto::Msg::Decision(crate::net::proto::Decision { accept: false, ..Default::default() }));
                            });
                        }
                        keep = false;
                    }
                });
            });
        keep
    }

    fn what_it_means(&self, ui: &mut egui::Ui, name: &str) {
        point(ui, t!("From then on, {name} can see the games on this computer and copy them at any time, without asking you. You can do the same there.", name).as_ref());
        point(ui, t!("Your saves, play time and player name aren't shared, and neither are games you have hidden. Nobody can change or delete anything on the other computer."));
        point(ui, t!("DOS and Windows 3.x games keep their saves in their own folder: those come along with the game."));
        point(ui, t!("Either of you can disconnect at any time."));
    }

    // ------------------------------------------------------------------------------------------------------ the window

    pub(super) fn family_dialog(&mut self, ui: &mut egui::Ui, page: &mut Page) -> Outcome {
        // (others come and go)
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        match page {
            Page::All => self.computers_page(ui, page),
            Page::Connect(id, name) => {
                let (id, name) = (id.clone(), name.clone());
                ui.heading(t!("Connect with {name}?", name));
                self.what_it_means(ui, &name);
                ui.dim(t!("Somebody at {name} has to say yes, and you type the code it shows then. That is needed only once.", name));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let peer = self.net.as_ref().and_then(|n| n.peers().into_iter().find(|p| p.id == id));
                    if ui.add_enabled(peer.is_some(), egui::Button::new(RichText::new(t!("Connect")).bold())).clicked() {
                        if let Some(peer) = peer {
                            let hub = self.hub.clone();
                            self.jobs.spawn_cancellable(t!("Connecting with {name}", name), move |ctx| family::connect(ctx, &hub, &peer));
                        }
                        return Outcome::Close;
                    }
                    if ui.button(t!("Back")).clicked() {
                        *page = Page::All;
                    }
                    Outcome::Keep
                }).inner
            }
            Page::Disconnect(c) => {
                let c = c.clone();
                ui.heading(t!("Disconnect {name}?", name = c.name));
                ui.label(t!("You no longer see each other's games, and what is being copied stops. The games you already have stay. To connect again, you need a new code."));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new(t!("Disconnect")).color(super::theme::red(ui))).clicked() {
                        if let Err(e) = family::disconnect(&self.hub, &c) {
                            self.banner(Level::Error, e);
                        }
                        self.family.looked = None;
                        *page = Page::All;
                    } else if ui.button(t!("Back")).clicked() {
                        *page = Page::All;
                    }
                });
                Outcome::Keep
            }
            Page::Games => self.games_page(ui, page),
            Page::Things => self.things_page(ui, page),
        }
    }

    fn computers_page(&mut self, ui: &mut egui::Ui, page: &mut Page) -> Outcome {
        let connected = self.connected().to_vec();
        let peers = self.net.as_ref().map(|n| n.peers()).unwrap_or_default();
        super::fonts::for_names(ui.ctx(), connected.iter().map(|c| c.name.as_str()).chain(peers.iter().map(|p| p.name.as_str())));
        ui.heading(t!("Shared libraries"));
        ui.label(t!("Connect the computers in your home once, with a code. From then on, everybody can look through the others' games and get them at any time."));
        let max = (ui.ctx().screen_rect().height() - 260.0).max(120.0);
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(max).auto_shrink([false, true]).show(ui, |ui| super::in_view(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if !connected.is_empty() {
                ui.label(RichText::new(t!("Connected computers")).bold());
            }
            for c in &connected {
                let peer = peers.iter().find(|p| p.id == c.id());
                ui.push_id(&c.key, |ui| self.computer(ui, &c.name, match peer {
                    None => t!("Not there at the moment. Pogue has to be open on it, or kept running."),
                    Some(p) if p.arcade => t!("In arcade mode, where libraries aren't shared."),
                    Some(p) if older(p) => t!("Its Pogue needs an update to share games."),
                    Some(_) => t!("On this network now"),
                }, |g, ui| {
                    if ui.button(t!("Disconnect…")).clicked() {
                        *page = Page::Disconnect(c.clone());
                    }
                    if ui.add_enabled(peer.is_some_and(|p| !p.arcade), egui::Button::new(RichText::new(t!("Show its games")).bold())).clicked() {
                        g.family.begin(Visit::begin(&g.hub, c.clone()));
                        *page = Page::Games;
                    }
                }));
            }
            let others: Vec<&Peer> = peers.iter().filter(|p| !p.arcade && !connected.iter().any(|c| c.id() == p.id)).collect();
            if !others.is_empty() {
                ui.label(RichText::new(t!("Other computers on this network")).bold());
            }
            for p in &others {
                let (old, closed) = (older(p), !p.offers);
                ui.push_id(&p.id, |ui| self.computer(ui, &p.name, if old {
                    t!("Its Pogue needs an update to share games.")
                } else if closed {
                    t!("To connect, open Pogue's window on it, with \"Let other Pogues on this network find me\" on in Settings, Network.")
                } else {
                    t!("Not connected")
                }, |_, ui| {
                    if ui.add_enabled(!old && !closed, egui::Button::new(t!("Connect…"))).clicked() {
                        *page = Page::Connect(p.id.clone(), p.name.clone());
                    }
                }));
            }
            if others.is_empty() {
                ui.horizontal(|ui| {
                    super::shade::turning(ui, None);
                    ui.label(if connected.is_empty() { t!("Looking for other Pogues on this network…") } else { t!("Looking for more computers…") });
                });
                if connected.is_empty() {
                    ui.dim(t!("They need to be open, on the same network, with \"Let other Pogues on this network find me\" on in Settings, Network."));
                }
            }
            if !self.settings.takes_offers() {
                ui.colored_label(super::theme::warn(ui), t!("Other computers can't find this one, so nobody can get games from it. To change that, turn on \"Let other Pogues on this network find me\" in Settings, Network."));
            }
        }));
        ui.separator();
        if ui.button(t!("Close")).clicked() { Outcome::Close } else { Outcome::Keep }
    }

    /// A computer's name and how it is, with its buttons (from the right).
    fn computer(&mut self, ui: &mut egui::Ui, name: &str, how: &str, buttons: impl FnOnce(&mut Gui, &mut egui::Ui)) {
        ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            buttons(self, ui);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                let c = super::theme::dim(ui);
                ui.add(egui::Label::new(RichText::new(how).color(c)).wrap());
            });
        }));
    }

    // ---------------------------------------------------------------------------------------------- another's games

    fn games_page(&mut self, ui: &mut egui::Ui, page: &mut Page) -> Outcome {
        let Some(visit) = self.family.visit.take() else {
            *page = Page::All;
            return Outcome::Keep;
        };
        let name = visit.who.name.clone();
        let from = visit.who.id();
        let (standing, games) = visit.now();
        if standing == Standing::Over {
            self.family.looked = None;
            self.family.leave();
            *page = Page::All;
            return Outcome::Keep;
        }
        // which of them are here
        let (at, told) = (Arc::as_ptr(&games) as usize, self.hub.told_library());
        let here = match self.family.here.take() {
            Some((a, t, h)) if a == at && t == told => h,
            _ => self.hub.are_here(games.iter().map(|g| &g.game)),
        };
        let getting = self.hub.family.getting(&from);
        let free_to_get = |n: usize| !here.contains(&n) && matches!(getting.get(&games[n].id), None | Some(Getting::Failed(_)));
        self.family.picked.retain(|id| games.iter().position(|g| g.id == *id).is_some_and(free_to_get));

        ui.heading(t!("Games on {name}", name));
        match &standing {
            Standing::Looking => {
                ui.horizontal(|ui| {
                    super::shade::turning(ui, None);
                    ui.label(t!("Looking at its games…"));
                });
            }
            Standing::Trouble(why) => { ui.colored_label(super::theme::warn(ui), why); }
            _ if games.is_empty() => { ui.label(t!("There are no games to share on {name} yet.", name)); }
            _ => {}
        }
        if !games.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.add(super::theme::Roomy::roomy(egui::TextEdit::singleline(&mut self.family.search).hint_text(t!("Search")).desired_width(200.0)));
                super::check(ui, &mut self.family.missing, t!("Only games I don't have"));
            });
        }
        if standing == Standing::Here && ui.button(t!("What games run on…")).on_hover_text(t!("Get what games need to run without a game: for a computer that has no internet.")).clicked() {
            *page = Page::Things;
        }
        let search = self.family.search.trim().to_lowercase();
        let rows: Vec<usize> = (0..games.len()).filter(|n| {
            (!self.family.missing || !here.contains(n)) && (search.is_empty() || games[*n].title.to_lowercase().contains(&search) || kind(&games[*n]).to_lowercase().contains(&search))
        }).collect();
        if !games.is_empty() && rows.is_empty() {
            ui.dim(if search.is_empty() { t!("You have all of its games already.") } else { t!("No game matches your search.") });
        }
        // (the buttons below keep their place in a low window)
        let max = (ui.ctx().screen_rect().height() - 330.0).max(2.0 * ROW);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().drag_to_scroll(false).max_height(max).auto_shrink([false, true]).show_viewport(ui, |ui, view| super::in_view(ui, |ui| {
                let (area, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW * rows.len() as f32), egui::Sense::hover());
                // (some more than are seen: the keyboard goes on to them)
                let first = ((view.min.y / ROW) as usize).saturating_sub(3);
                let last = ((view.max.y / ROW) as usize + 4).min(rows.len());
                let shown = &rows[first.min(last)..last];
                super::fonts::for_names(ui.ctx(), shown.iter().map(|n| games[*n].title.as_str()));
                for (at, n) in shown.iter().enumerate() {
                    let rect = egui::Rect::from_min_size(area.min + egui::vec2(0.0, ROW * (first + at) as f32), egui::vec2(area.width(), ROW));
                    self.shared_row(ui, rect, &visit, &games[*n], here.contains(n), getting.get(&games[*n].id));
                }
            }));
        });

        // those picked, or all that aren't here
        let missing: Vec<usize> = rows.iter().copied().filter(|n| free_to_get(*n)).collect();
        if !missing.is_empty() {
            ui.horizontal_wrapped(|ui| {
                let all = missing.iter().all(|n| self.family.picked.contains(&games[*n].id));
                if ui.add_enabled(!all, egui::Button::new(t!("Pick all I don't have"))).clicked() {
                    self.family.picked.extend(missing.iter().map(|n| games[*n].id.clone()));
                }
                if ui.add_enabled(!self.family.picked.is_empty(), egui::Button::new(t!("Clear the picks"))).clicked() {
                    self.family.picked.clear();
                }
            });
        }
        let picked: Vec<Shared> = games.iter().filter(|g| self.family.picked.contains(&g.id)).cloned().collect();
        let size = picked.iter().fold(0u64, |n, g| n.saturating_add(g.size));
        let free = super::network::free_space(&crate::paths::games_dir());
        // (a game is here twice while it is set up)
        let largest = picked.iter().map(|g| g.size).max().unwrap_or(0);
        let room = free.is_none_or(|f| f > size.saturating_add(largest).saturating_add(512 << 20));
        if !room {
            ui.colored_label(super::theme::red(ui), t!("There isn't room: {size} to receive, {free} free.", size = human_size(size), free = human_size(free.unwrap_or(0))));
        }
        if picked.iter().any(|g| matches!(g.game.kind.as_str(), "dos" | "win3x")) {
            ui.dim(t!("DOS and Windows 3.x games keep their saves in their own folder: those come along with the game."));
        }
        ui.separator();
        let out = ui.horizontal_wrapped(|ui| {
            let label = if picked.is_empty() { t!("Get games").to_string() } else { tn!(picked.len(), "Get {n} game ({size})", "Get {n} games ({size})", size = human_size(size)).to_string() };
            if ui.add_enabled(!picked.is_empty() && room && standing == Standing::Here, egui::Button::new(RichText::new(label).bold())).clicked() {
                let (hub, who) = (self.hub.clone(), visit.who.clone());
                self.jobs.spawn_cancellable(t!("Getting games from {name}", name), move |ctx| family::get(ctx, &hub, &who, picked));
                self.family.picked.clear();
            }
            if ui.button(t!("Back")).clicked() {
                *page = Page::All;
            }
            if ui.button(t!("Close")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner;
        self.family.here = Some((at, told, here));
        if matches!(page, Page::Games | Page::Things) {
            self.family.visit = Some(visit);
        } else {
            self.family.leave();
        }
        out
    }

    /// What games run on, without a game: by kind.
    fn things_page(&mut self, ui: &mut egui::Ui, page: &mut Page) -> Outcome {
        let Some(visit) = self.family.visit.take() else {
            *page = Page::All;
            return Outcome::Keep;
        };
        let (name, from) = (visit.who.name.clone(), visit.who.id());
        let (standing, _) = visit.now();
        if standing == Standing::Over {
            self.family.looked = None;
            self.family.leave();
            *page = Page::All;
            return Outcome::Keep;
        }
        ui.heading(t!("What games run on, from {name}", name));
        ui.label(t!("Games bring along what they need. Get it here without a game, so that this computer is ready even without internet."));
        if let Standing::Trouble(why) = &standing {
            ui.colored_label(super::theme::warn(ui), why);
        }
        let all = visit.things();
        let getting = self.hub.family.getting(&from).remove(family::THINGS);
        let busy = matches!(getting, Some(Getting::Waiting | Getting::Now(_) | Getting::Arrived));
        let mut names: Vec<String> = Vec::new();
        let mut size = 0u64;
        match &all {
            None if standing != Standing::Here => {}
            None => {
                ui.horizontal(|ui| {
                    super::shade::turning(ui, None);
                    ui.label(t!("Looking at what is there…"));
                });
            }
            Some(all) if all.0.is_empty() => { ui.label(t!("There is nothing on {name} that this computer could use.", name)); }
            Some(all) => {
                let (things, here) = (&all.0, &all.1);
                let groups = parts::groups(things);
                let lacks = |t: &&parts::Thing| !parts::is_among(here, &t.name);
                let can = |g: &parts::Group| g.things.iter().any(|t| t.can && lacks(&t));
                self.family.kinds.retain(|k| groups.iter().any(|g| g.label == *k && can(g)));
                let max = (ui.ctx().screen_rect().height() - 330.0).max(110.0);
                egui::ScrollArea::vertical().drag_to_scroll(false).max_height(max).auto_shrink([false, true]).show(ui, |ui| super::in_view(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for g in &groups {
                        let missing: Vec<&parts::Thing> = g.things.iter().filter(lacks).collect();
                        let bytes = missing.iter().filter(|t| t.can).fold(0u64, |n, t| n.saturating_add(t.size));
                        let cant = missing.iter().any(|t| !t.can);
                        ui.horizontal_wrapped(|ui| {
                            let mut on = self.family.kinds.contains(&g.label);
                            ui.add_enabled_ui(can(g) && !busy, |ui| if super::check(ui, &mut on, &g.label).changed() {
                                if on { self.family.kinds.insert(g.label.clone()); } else { self.family.kinds.remove(&g.label); }
                            });
                            if missing.is_empty() {
                                ui.colored_label(super::theme::ok(ui), t!("On this computer already"));
                            } else if can(g) {
                                ui.dim(human_size(bytes));
                            }
                        });
                        if cant {
                            ui.dim(if can(g) { t!("Some of it can't come: {name} didn't keep those files, and has no internet to get them again.", name) }
                                   else { t!("It can't come: {name} didn't keep the files, and has no internet to get them again.", name) });
                        }
                        if on_list(&self.family.kinds, g) {
                            names.extend(missing.iter().filter(|t| t.can).map(|t| t.name.clone()));
                        }
                    }
                }));
                parts::with_what_they_need(&mut names, things, here);
                size = things.iter().filter(|t| names.contains(&t.name)).fold(0u64, |n, t| n.saturating_add(t.size));
                let open: Vec<&parts::Group> = groups.iter().filter(|g| can(g)).collect();
                if !open.is_empty() && !busy {
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(self.family.kinds.len() < open.len(), egui::Button::new(t!("Pick all I don't have"))).clicked() {
                            self.family.kinds = open.iter().map(|g| g.label.clone()).collect();
                        }
                        if ui.add_enabled(!self.family.kinds.is_empty(), egui::Button::new(t!("Clear the picks"))).clicked() {
                            self.family.kinds.clear();
                        }
                    });
                }
            }
        }
        match &getting {
            Some(Getting::Now(p)) => { ui.label(t!("Coming: {percent}%", percent = (p * 100.0) as u32)); }
            Some(Getting::Waiting) => { ui.label(t!("Waiting")); }
            Some(Getting::Arrived) => { ui.label(t!("Being set up")); }
            Some(Getting::Failed(why)) => { ui.colored_label(super::theme::warn(ui), why); }
            None => {}
        }
        // (what comes is unpacked, and is a few times as large then)
        let free = super::network::free_space(&crate::paths::games_dir());
        let room = free.is_none_or(|f| f > size.saturating_mul(4).saturating_add(512 << 20));
        if !room {
            ui.colored_label(super::theme::red(ui), t!("There isn't room: unpacked, it takes about {size}, and {free} are free.", size = human_size(size.saturating_mul(4)), free = human_size(free.unwrap_or(0))));
        }
        ui.separator();
        let out = ui.horizontal_wrapped(|ui| {
            let label = if names.is_empty() { t!("Get these").to_string() } else { t!("Get these ({size})", size = human_size(size)) };
            if ui.add_enabled(!names.is_empty() && room && !busy && standing == Standing::Here, egui::Button::new(RichText::new(label).bold())).clicked() {
                let (hub, who) = (self.hub.clone(), visit.who.clone());
                self.jobs.spawn_cancellable(t!("Getting what games run on from {name}", name), move |ctx| family::get_things(ctx, &hub, &who, &names));
                self.family.kinds.clear();
            }
            if ui.button(t!("Back")).clicked() {
                *page = Page::Games;
            }
            if ui.button(t!("Close")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner;
        self.family.visit = Some(visit);
        out
    }

    fn shared_row(&mut self, ui: &mut egui::Ui, rect: egui::Rect, visit: &Visit, g: &Shared, here: bool, getting: Option<&Getting>) {
        let can = !here && matches!(getting, None | Some(Getting::Failed(_)));
        let on = self.family.picked.contains(&g.id);
        let r = ui.interact(rect, egui::Id::new(("family-game", &g.id)), if can { egui::Sense::click() } else { egui::Sense::hover() });
        r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, can, on, &g.title));
        if r.clicked() && !self.family.picked.remove(&g.id) {
            self.family.picked.insert(g.id.clone());
        }
        if !ui.is_rect_visible(rect) {
            return;
        }
        let inside = rect.shrink2(egui::vec2(2.0, 1.0));
        let p = ui.painter().clone();
        let v = ui.visuals().clone();
        if on {
            p.rect_filled(inside, 6.0, v.selection.bg_fill.gamma_multiply(0.45));
        } else if can && r.hovered() {
            p.rect_filled(inside, 6.0, v.widgets.hovered.bg_fill.gamma_multiply(0.6));
        }
        let square = egui::Rect::from_center_size(egui::pos2(inside.left() + 18.0, inside.center().y), egui::vec2(17.0, 17.0));
        if can {
            let w = ui.style().interact(&r);
            p.rect(square, 3.0, w.bg_fill, egui::Stroke::new(1.0_f32, super::theme::dim(ui)), egui::StrokeKind::Inside);
            if on {
                let tick = [(0.22, 0.52), (0.43, 0.74), (0.8, 0.28)].map(|(x, y)| square.lerp_inside(egui::vec2(x, y)));
                p.add(egui::Shape::line(tick.to_vec(), egui::Stroke::new(2.0_f32, v.strong_text_color())));
            }
        }
        let picture = egui::Rect::from_min_size(egui::pos2(inside.left() + 36.0, inside.center().y - 20.0), egui::vec2(40.0, 40.0));
        match self.shared_picture(ui.ctx(), visit, g) {
            Some(t) => {
                // (whole, whatever its shape)
                let s = t.size_vec2();
                let s = s * (40.0 / s.x.max(s.y).max(1.0));
                egui::Image::new(&t).corner_radius(5.0).paint_at(ui, egui::Rect::from_center_size(picture.center(), s));
            }
            None => {
                p.rect_filled(picture, 5.0, super::theme::tile(ui));
                let first: String = g.title.chars().take(1).flat_map(char::to_uppercase).collect();
                p.text(picture.center(), egui::Align2::CENTER_CENTER, first, egui::FontId::proportional(20.0), v.text_color());
            }
        }
        // what became of it, on the right
        let (how, color) = match getting {
            _ if here => (t!("In your library").to_string(), super::theme::ok(ui)),
            None => (String::new(), v.text_color()),
            Some(Getting::Waiting) => (t!("Waiting").into(), super::theme::dim(ui)),
            Some(Getting::Now(p)) => (t!("Coming: {percent}%", percent = (p * 100.0) as u32).to_string(), super::theme::accent(ui)),
            Some(Getting::Arrived) => (t!("Being set up").into(), super::theme::accent(ui)),
            Some(Getting::Failed(_)) => (t!("Didn't come").into(), super::theme::warn(ui)),
        };
        let mut right = inside.right() - 10.0;
        if !how.is_empty() {
            let how = super::library::fit(ui, &how, &egui::FontId::proportional(12.5), inside.width() * 0.35);
            right = p.text(egui::pos2(right, inside.center().y), egui::Align2::RIGHT_CENTER, how, egui::FontId::proportional(12.5), color).left() - 10.0;
        }
        let x = picture.right() + 10.0;
        let room = (right - x).max(40.0);
        let font = egui::FontId::new(15.0, super::fonts::medium_family());
        p.text(egui::pos2(x, inside.top() + 7.0), egui::Align2::LEFT_TOP, super::library::fit(ui, &g.title, &font, room), font, v.strong_text_color());
        let font = egui::FontId::proportional(12.0);
        let about = t!("{kind}, {size}", kind = kind(g), size = human_size(g.size));
        p.text(egui::pos2(x, inside.top() + 28.0), egui::Align2::LEFT_TOP, super::library::fit(ui, about.as_ref(), &font, room), font, super::theme::dim(ui));
        match getting {
            Some(Getting::Failed(why)) if !here => { r.on_hover_text(why); }
            _ => {}
        }
    }

    fn shared_picture(&mut self, ctx: &egui::Context, visit: &Visit, g: &Shared) -> Option<egui::TextureHandle> {
        let p = visit.picture(&g.id)?;
        let key = Arc::as_ptr(&p) as usize;
        if let Some((_, t)) = self.family.pictures.get(&g.id).filter(|(k, _)| *k == key) {
            return Some(t.clone());
        }
        if self.family.pictures.len() > 400 {
            self.family.pictures.clear();
        }
        let t = ctx.load_texture(format!("family-{}", g.id), egui::ColorImage::from_rgba_unmultiplied(p.1, &p.0), egui::TextureOptions::LINEAR);
        self.family.pictures.insert(g.id.clone(), (key, t.clone()));
        Some(t)
    }

    // -------------------------------------------------------------------------------------------------- elsewhere

    /// Who is copying what from here, with a way to stop it.
    pub(super) fn giving_ui(&mut self, ui: &mut egui::Ui) {
        for g in self.hub.family.giving().into_iter().filter(|g| g.begun) {
            let mut stop = false;
            super::banner_frame(ui, Level::Info, |ui| {
                ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    stop = ui.button(t!("Stop")).on_hover_text(t!("{name} can try again in a minute. To end it for good, disconnect it in Settings, Network.", name = g.name)).clicked();
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let percent = (g.progress * 100.0) as u32;
                        let text = if g.title.is_empty() { t!("{name} is copying what games run on from this computer ({percent}%)", name = g.name, percent) }
                                   else { t!("{name} is copying {title} from this computer ({percent}%)", name = g.name, title = g.title, percent) };
                        ui.add(egui::Label::new(text).wrap());
                    });
                }));
            });
            if stop {
                self.hub.family.stop_giving(&g.id);
            }
        }
    }

    pub(super) fn is_giving(&self) -> bool {
        self.hub.family.giving().iter().any(|g| g.begun)
    }

    /// Settings' part of it, in Network.
    pub(super) fn family_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new(t!("Shared libraries")).strong());
        let connected = self.connected().to_vec();
        ui.dim(if connected.is_empty() { t!("No computers are connected. Connected computers can see each other's games and copy them at any time.") }
               else { t!("These computers can see the games on this one and copy them at any time, and you can do the same there.") });
        for c in connected {
            ui.push_id(&c.key, |ui| ui.horizontal_wrapped(|ui| {
                ui.label(format!("🖥  {}", c.name));
                ui.dim(crate::net::identity::short(&c.id()));
                if ui.button(t!("Disconnect…")).clicked() {
                    self.ask(Dialog::Family { page: Page::Disconnect(c.clone()) });
                }
            }));
        }
        if ui.button(t!("Open shared libraries…")).clicked() {
            self.open_family();
        }
        ui.add_space(6.0);
    }

    /// For pictures of the windows, with made-up computers and games (POGUE_TEST_DIALOG=family…).
    #[cfg(debug_assertions)]
    pub(super) fn family_test(&mut self, which: &str) {
        let name = "Ana's computer";
        let someone = Connected { key: "00".repeat(32), name: name.into(), ..Default::default() };
        self.family.looked = Some(Instant::now() + Duration::from_secs(3600));
        match which {
            "family" => {
                self.family.connected = vec![someone, Connected { key: "11".repeat(32), name: "Living room".into(), ..Default::default() }];
                self.dialog = Some(Dialog::Family { page: Page::All });
            }
            "family-connect" => self.dialog = Some(Dialog::Family { page: Page::Connect("00".into(), name.into()) }),
            "family-disconnect" => self.dialog = Some(Dialog::Family { page: Page::Disconnect(someone) }),
            "family-ask" | "family-code" => {
                let code = (which == "family-code").then(|| {
                    let job = self.jobs.spawn_cancellable("", |ctx| { while !ctx.cancelled() { std::thread::sleep(Duration::from_millis(50)); } Err(String::new()) });
                    ("123456".to_string(), job, None)
                });
                self.family.asks.push(Ask { asked: Asked { key: "0".into(), name: name.into(), id: "ab".repeat(32), session: Default::default() }, code });
            }
            "family-unchecked" => {
                let what = [t!("What Windows games run on").to_string(), t!("What {console} games run on", console = "PlayStation 2")].join(", ");
                // (nobody waits for the answer)
                let waits = std::sync::Arc::new(());
                self.family_ask_unchecked(name.into(), what, std::sync::mpsc::channel().0, std::sync::Arc::downgrade(&waits));
                std::mem::forget(waits);
            }
            _ => {
                let n = match which { "family-empty" => 0, "family-many" => 3000, _ => 7 };
                let games = (0..n).map(|i| {
                    let (title, kind, console) = [("Kites", "windows", None), ("Paper Boats and the Very Long Journey Home Across the Sea", "store", None), ("Marbles", "dos", None),
                                                  ("Night Garden", "console", Some("ps2")), ("سباق النجوم", "windows", None), ("Tin Robots", "win3x", None), ("Umbrella Race", "console", Some("psx"))][i % 7];
                    let title = if n > 7 { format!("{title} {}", i / 7 + 1) } else { title.to_string() };
                    Shared { id: format!("{i:032x}"), title, size: 40_000_000 * (i as u64 * 7 % 90 + 1),
                             game: crate::net::lobby::Game { title: "x".into(), kind: kind.into(), console: console.map(String::from), key: "x".into(), ..Default::default() } }
                }).collect();
                let thing = |name: &str, mb: u64, can| parts::Thing { name: name.into(), size: mb << 20, can, title: String::new() };
                let things = vec![thing("wine-pogue", 240, true), thing("framework/A/x64", 610, true), thing("framework/B/x64", 0, which != "family-things"), thing("dosbox-x", 32, true),
                                  thing("psp/runtime", 9, true), thing("ps2/runtime", 61, true), thing("own/ps2/a.bin", 4, true), thing("runner/ge-proton", 590, true),
                                  thing("android/system", 540, false), thing("font/cjk", 19, true), thing("knownapps", 88, true)];
                self.family.begin(Visit::made_up(name, games, things, vec!["psp/runtime".into()]));
                if which == "family-things" {
                    self.family.kinds = [t!("What Windows games run on").to_string()].into();
                    self.dialog = Some(Dialog::Family { page: Page::Things });
                    return;
                }
                self.family.picked = [0, 2, 3].map(|i| format!("{i:032x}")).into();
                self.dialog = Some(Dialog::Family { page: Page::Games });
            }
        }
    }
}
