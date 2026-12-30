//! "Playing nearby": the players on the network and what they play, the lobby for a game, and invites. Also what happens
//! when the window is closed while others see the player (background.rs), and updates found while Pogue stays open
//! (daily.rs). The work is net/lobby.rs's.
use super::notes::About;
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::theme::Dim;
use super::{BannerAction, Gui, Level};
use crate::consoles::Console;
use crate::jobs::JobState;
use crate::net::lobby::{Answer, Files, Game, Happened, Invitation, SeatSeen, Standing};
use crate::tray::{Did, Notifier, Shown, Tray};
use crate::util;
use eframe::egui::{self, RichText};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The icon beside the clock, once it is there. (A desktop that doesn't answer holds no window up.)
#[derive(Default)]
enum Icon {
    #[default]
    None,
    Coming(Receiver<Option<Tray>>, Receiver<Did>),
    There(Tray, Receiver<Did>),
    /// There is no way to have one.
    Never,
}

impl Icon {
    fn did(&self) -> impl Iterator<Item = Did> + '_ {
        let rx = match self {
            Icon::There(_, rx) => Some(rx),
            _ => None,
        };
        rx.into_iter().flat_map(|rx| rx.try_iter())
    }
}

#[derive(Default)]
pub(super) struct Nearby {
    pictures: HashMap<String, (usize, egui::TextureHandle)>,
    /// Games coming for an invite: whose it was, and the job.
    downloads: Vec<(Invitation, usize)>,
    /// Games that came and are being set up, and who sent them.
    expected: Vec<(Game, String)>,
    /// The library changed since the network side was told.
    pub(super) stale: bool,
    /// What the network side was started with in arcade mode, and when it last heard which games visitors see.
    shown: Option<(bool, bool)>,
    offered: Option<Instant>,
    notifier: Option<Option<(Notifier, Receiver<Did>)>>,
    /// The window was asked for just now: it doesn't close at the same time.
    wanted: bool,
    /// The icon beside the clock.
    tray: Icon,
    /// The player wants Pogue gone, not kept without its window.
    pub(super) quit: bool,
    /// Its window is closed, and jobs are still running; since when none is.
    hidden: bool,
    /// (on Wayland it is only minimised then, and shown again by whoever opens it: it had lost the focus)
    away: bool,
    frames: crate::minimised::Frames,
    idle: Option<Instant>,
    daily: Option<crate::daily::Daily>,
    looked: Arc<Mutex<Option<Result<Vec<String>, String>>>>,
    /// Updates to offer once the player is back.
    found: Option<Vec<String>>,
    /// Those offered are being installed, whatever Settings says.
    pub(super) update_all: bool,
}

impl Nearby {
    /// Games on their way into the library, and whose they were.
    pub(super) fn expect(&mut self, games: Vec<(Game, String)>) {
        self.expected.extend(games);
    }
}

/// Where the players meet, once the game has started for everyone.
fn where_to_meet(g: &Game, system: Option<&str>) -> &'static str {
    match (g.console(), system) {
        (Some(Console::Xbox | Console::Xbox360), _) => t!("Once the game has started, meet in its System Link menu: one creates a match, the others join it there."),
        (Some(Console::Psx), _) => t!("Once the game has started, meet in its link cable menu."),
        (Some(Console::Ps2 | Console::Ps3), _) => t!("Once the game has started, meet in its LAN menu: one creates a match, the others join it there."),
        (Some(Console::Psp), _) => t!("Once the game has started, meet in its ad hoc menu: one creates a match, the others join it there."),
        (Some(Console::Nds), _) => t!("Once the game has started, meet in its wireless menu: one creates a match, the others join it there."),
        (Some(Console::Nintendo), Some("wii")) => t!("Wii games can't find other computers: everybody plays at one of them."),
        (Some(Console::Nintendo), _) => t!("Once the game has started, meet in its LAN menu. Only a few GameCube games have one: with the others everybody plays at one computer."),
        (Some(Console::Dreamcast), _) => t!("Once the game has started, meet in its network menu. Only some games have one."),
        (Some(Console::Cartridge), Some("gb" | "gbc" | "gba")) => t!("Once the game has started, meet in its link cable menu."),
        (Some(Console::Cartridge), _) => t!("Once the game has started, everybody can share one console: turn playing together on in the game's menu, or in its options, on every computer."),
        (Some(Console::Adventure), _) => t!("Once the game has started, meet in its own menu for playing with others, if it has one."),
        _ => t!("Once the game has started, meet in its LAN or multiplayer menu: one creates a match, the others join it there."),
    }
}

/// How a guest's computer differs from the host's, in plain words; whether it keeps them from playing.
fn what_differs(s: &SeatSeen, host: &SeatSeen, seats: &[SeatSeen], me: bool) -> Vec<(bool, String)> {
    let mut out = Vec::new();
    if s.away {
        out.push((true, t!("Not heard from at the moment").into()));
    }
    if !s.here {
        out.push((true, if me { t!("The game isn't in your library").into() } else { t!("Doesn't have the game yet").into() }));
    } else if !s.runner.is_empty() && !host.runner.is_empty() && s.runner != host.runner {
        out.push((false, t!("Runs it with version {theirs}, the host with {version}. If you don't find each other, look for updates in Settings on both computers.",
                            theirs = s.runner, version = host.runner).into()));
    }
    let names: Vec<String> = s.unseen.iter().filter_map(|u| seats.iter().find(|o| o.id == *u)).map(|o| o.name.clone()).collect();
    if !names.is_empty() {
        out.push((false, t!("Can't see {names} on the network. Enter their computer's address in Settings, Network.", names = names.join(", ")).into()));
    }
    out
}

/// A Steam game's page in the store.
fn store_page(g: &Game) -> Option<String> {
    (g.kind == "steam" && !g.key.is_empty() && g.key.len() < 12 && g.key.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("https://store.steampowered.com/app/{}", g.key))
}

fn two_people(p: &egui::Painter, c: egui::Pos2, color: egui::Color32) {
    for (x, s, a) in [(4.5, 0.85, 0.6), (-2.5, 1.0, 1.0)] {
        let color = color.gamma_multiply(a);
        p.circle_filled(c + egui::vec2(x, -3.2), 3.2 * s, color);
        let body = egui::Rect::from_min_size(c + egui::vec2(x - 5.0 * s, 1.0), egui::vec2(10.0 * s, 5.5));
        p.rect_filled(body, egui::CornerRadius { nw: 5, ne: 5, sw: 1, se: 1 }, color);
    }
}

/// The button on a visitor's game that opens a lobby for it.
pub(super) fn people(ui: &mut egui::Ui, card: egui::Rect, id: &str) -> egui::Response {
    let at = egui::Rect::from_min_size(egui::pos2(card.right() - 48.0, card.top() + 10.0), egui::vec2(38.0, 30.0));
    let r = ui.interact(at, ui.id().with(("people", id)), egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, t!("Play with others nearby…")));
    let v = ui.style().interact(&r);
    ui.painter().rect(at, 6.0, v.weak_bg_fill, v.bg_stroke, egui::StrokeKind::Inside);
    if r.has_focus() {
        ui.painter().rect_stroke(at, 6.0, egui::Stroke::new(2.0, ui.visuals().strong_text_color()), egui::StrokeKind::Outside);
    }
    two_people(ui.painter(), at.center(), v.fg_stroke.color);
    r
}

impl Gui {
    /// What happened around the lobby since the last frame. Also while the window is closed.
    pub(super) fn nearby_poll(&mut self, ctx: &egui::Context) {
        if self.arcade.is_some() {
            self.nearby.tray = Icon::None;
            self.nearby_in_arcade();
            return;
        }
        self.family_poll();
        if self.nearby.stale && (self.settings.player_visible || self.family_looks()) {
            self.nearby.stale = false;
            let (hub, apps) = (self.hub.clone(), self.apps.clone());
            std::thread::spawn(move || hub.set_library(&apps));
        }
        for h in self.hub.happened() {
            match h {
                Happened::Invited(i) => self.invited(ctx, &i),
                Happened::Start(id) => {
                    if let Some(a) = self.apps.iter().find(|a| a.id() == id).cloned() {
                        let players = self.hub.visiting().map_or(1, |v| v.players);
                        self.play_together(&a, players);
                    }
                }
                // (the lobby's window says it itself)
                Happened::Out(_) if matches!(self.dialog, Some(Dialog::Nearby { .. })) => {}
                Happened::Out(why) => self.banner(About::Topic("lobby"), Level::Info, t!("You're not in the lobby any more: {reason}", reason = why)),
            }
        }
        // (those taken back, too old or answered; and what the window shows needs no notice of the desktop's)
        let waiting = self.hub.invites();
        if !waiting.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_secs(20));
        }
        let there = |room: &str| waiting.iter().any(|i| i.room == room);
        self.banners.retain(|b| !matches!(&b.about, About::Invite(room) if !there(room)));
        if let Some(Some((n, _))) = &self.nearby.notifier {
            let seen = !self.nearby.hidden && ctx.input(|i| i.focused);
            n.keep(|room| !seen && there(room));
        }
        if self.hub.hosting().is_some() || self.hub.visiting().is_some() {
            self.withdraw(&About::Topic("lobby"));
        }
        // (an invite's game came: from whom is kept once it is in the library)
        let hub = &self.hub;
        let here: Vec<(String, String)> = self.nearby.expected.iter().filter_map(|(g, from)| Some((hub.mine(g)?.0, from.clone()))).collect();
        if !here.is_empty() {
            self.nearby.expected.retain(|(g, _)| hub.mine(g).is_none());
            self.state.received_from.extend(here);
            self.state.save();
        }
        let running = |id: usize| self.jobs.list.iter().any(|j| j.id == id && matches!(j.state, JobState::Queued | JobState::Running));
        let (going, over): (Vec<_>, Vec<_>) = std::mem::take(&mut self.nearby.downloads).into_iter().partition(|(_, id)| running(*id));
        self.nearby.downloads = going;
        for (i, id) in over {
            if self.jobs.list.iter().any(|j| j.id == id && matches!(j.state, JobState::Done(_))) {
                self.nearby.expected.push((i.game, i.name));
            }
        }
        self.icon();
        let did: Vec<Did> = self.nearby.notifier.iter().flatten().flat_map(|n| n.1.try_iter()).chain(self.nearby.tray.did()).collect();
        for d in did {
            match d {
                Did::Pressed(room, button) if button == "no" => self.decline(&room),
                Did::Pressed(..) | Did::Invites => {
                    self.show_window(ctx);
                    self.open_nearby(None);
                }
                Did::Open => self.show_window(ctx),
                Did::ToggleVisible => {
                    self.show_to_others(!self.settings.player_visible);
                }
                Did::ToggleDisturb => {
                    self.settings.do_not_disturb = !self.settings.do_not_disturb;
                    self.settings.save();
                }
                Did::Quit => {
                    self.nearby.quit = true;
                    super::STAY.store(false, Ordering::SeqCst);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        self.closing(ctx);
        self.look_daily(ctx);
    }

    fn invited(&mut self, ctx: &egui::Context, i: &Invitation) {
        if self.settings.do_not_disturb {
            return;
        }
        self.hub.told(&i.room);
        let text = t!("{name} invites you to play {title}", name = i.name, title = i.game.title);
        if !matches!(self.dialog, Some(Dialog::Nearby { .. })) {
            self.banner_with(About::Invite(i.room.clone()), Level::Info, text, vec![(t!("Show").into(), BannerAction::Nearby), (t!("Not now").into(), BannerAction::Decline(i.room.clone()))]);
        }
        if self.nearby.hidden || !ctx.input(|i| i.focused) && !util::game_mode() {
            if self.nearby.notifier.is_none() {
                let (tx, rx) = self.hears();
                self.nearby.notifier = Some(Notifier::new(tx).ok().map(|n| (n, rx)));
            }
            if let Some(Some((n, _))) = &self.nearby.notifier {
                let title = t!("{name} invites you to play", name = i.name);
                n.say(&i.room, &title, &i.game.title, &[("open", t!("Show")), ("no", t!("Not now"))]);
            }
        }
    }

    /// What the player does with an icon or a notice, as it happens.
    fn hears(&self) -> (std::sync::mpsc::Sender<Did>, Receiver<Did>) {
        let wake = self.wake();
        let (tx, rx) = std::sync::mpsc::channel();
        let (heard, to) = std::sync::mpsc::channel();
        std::thread::spawn(move || for d in rx {
            if heard.send(d).is_err() {
                return;
            }
            wake();
        });
        (tx, to)
    }

    pub(super) fn decline(&mut self, room: &str) {
        self.hub.decline(room);
        self.withdraw(&About::Invite(room.to_string()));
    }

    /// "Playing nearby", or with a game: a lobby for it.
    pub(super) fn open_nearby(&mut self, game: Option<String>) {
        self.nearby.stale = true;
        // (they are all in it)
        self.banners.retain(|b| !matches!(b.about, About::Invite(_)));
        self.dialog = Some(Dialog::Nearby { game });
    }

    /// Whether a game can be played with others at other computers, as far as Pogue can tell.
    pub(super) fn can_invite(&self, a: &crate::apps::App) -> bool {
        crate::playable::why(a).is_none() && super::consoles::console_of(a) != Some(Console::Flash) && (self.arcade.is_none() || self.visitors_together()) && !a.other.as_ref().is_some_and(|g| matches!(g.kind, Some(crate::wingames::GameKind::Os(_))))
    }

    /// How many can play at this computer, each with a console of their own.
    fn most_here(&self, app: Option<&str>) -> u8 {
        if self.arcade.is_some() {
            return 1;
        }
        let a = app.and_then(|id| self.apps.iter().find(|a| a.id() == id));
        a.and_then(super::consoles::console_of).map_or(1, |c| c.most_instances(&self.settings)).clamp(1, 8) as u8
    }

    /// The game, started for the lobby, for as many as play here.
    fn play_together(&mut self, a: &crate::apps::App, players: u8) {
        if !self.may_meet(a) {
            return;
        }
        if self.arcade.is_some() {
            let me = self.net.as_ref().map(|n| n.id.fingerprint()).unwrap_or_default();
            let seats = self.hub.visiting().map_or_else(|| self.hub.seats(), |v| v.seats);
            let with: Vec<String> = seats.into_iter().enumerate().filter(|(n, s)| s.id != me && (*n == 0 || s.ready && !s.away)).map(|(_, s)| s.name).collect();
            return self.visitor_plays(a, &with);
        }
        let mut several = false;
        if players > 1 {
            if let (Some(c), Some(id)) = (super::consoles::console_of(a), a.other.as_ref().map(|g| g.native_id().to_string())) {
                let mut s = crate::instances::Seats::load(c, &id);
                s.count = (players as usize).min(c.most_instances(&self.settings));
                several = s.count > 1 && s.save(c, &id).is_ok();
            }
        }
        self.start(a, several);
    }

    /// Whether this game reaches the others at all; if it doesn't, that is said.
    fn may_meet(&mut self, a: &crate::apps::App) -> bool {
        let why = crate::netlimit::not_nearby(a);
        let may = why.is_none();
        match why {
            Some(why) if self.arcade.is_some() => self.arcade_ui.out = Some(why),
            Some(why) => self.banner(About::Game(a.play_key()), Level::Warning, why),
            None => {}
        }
        may
    }

    fn show_to_others(&mut self, on: bool) {
        self.settings.player_visible = on;
        self.settings.player_visible_asked = true;
        self.settings.save();
        if !on {
            self.hub.close();
            self.hub.leave();
        }
        self.nearby.stale = true;
        self.net_start();
    }

    /// The top bar's button: two people, and how many invites are waiting.
    pub(super) fn nearby_button(&mut self, ui: &mut egui::Ui) -> egui::Response {
        let invites = self.hub.invites().len();
        let busy = self.hub.hosting().is_some() || self.hub.visiting().is_some();
        let r = ui.add(egui::Button::new("").min_size(super::theme::BAR_ICON + egui::vec2(4.0, 0.0)));
        let color = ui.style().interact(&r).fg_stroke.color;
        let p = ui.painter();
        two_people(p, r.rect.center(), color);
        if invites > 0 {
            let at = r.rect.right_top() + egui::vec2(-6.0, 6.0);
            p.circle_filled(at, 8.0, super::theme::ASKS);
            p.text(at, egui::Align2::CENTER_CENTER, invites.to_string(), egui::FontId::proportional(10.5), egui::Color32::WHITE);
        } else if busy {
            p.circle_filled(r.rect.right_top() + egui::vec2(-6.0, 6.0), 4.0, super::theme::THERE);
        }
        r.on_hover_text(if invites > 0 { tn!(invites, "{n} invite is waiting", "{n} invites are waiting").to_string() } else { t!("Playing nearby").to_string() })
    }

    /// Somebody's picture, or the first letter of their name.
    fn face(&mut self, ui: &mut egui::Ui, id: &str, name: &str, size: f32) {
        let (r, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
        if self.net.as_ref().is_some_and(|n| n.id.fingerprint() == id) {
            if let Some(p) = self.settings.gamerpic_file() {
                egui::Image::new(super::file_uri(&p)).corner_radius(6.0).paint_at(ui, r);
                return;
            }
        }
        if let Some(p) = self.hub.picture_of(id) {
            let key = Arc::as_ptr(&p.rgba) as usize;
            if self.nearby.pictures.get(id).is_none_or(|(k, _)| *k != key) {
                let img = egui::ColorImage::from_rgba_unmultiplied(p.size, &p.rgba);
                let t = ui.ctx().load_texture(format!("player-{id}"), img, egui::TextureOptions::LINEAR);
                self.nearby.pictures.insert(id.to_string(), (key, t));
            }
            if let Some((_, t)) = self.nearby.pictures.get(id) {
                egui::Image::new(t).corner_radius(6.0).paint_at(ui, r);
                return;
            }
        }
        ui.painter().rect_filled(r, 6.0, super::theme::tile(ui));
        let first: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, first, egui::FontId::proportional(size * 0.5), ui.visuals().text_color());
    }

    pub(super) fn nearby_dialog(&mut self, ui: &mut egui::Ui, game: &mut Option<String>) -> Outcome {
        // (others come and go)
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        if !self.settings.player_visible {
            return self.ask_visible(ui);
        }
        if let Some(id) = game.take() {
            if let Some(a) = self.apps.iter().find(|a| a.id() == id).cloned() {
                let open = self.hub.hosting().is_some_and(|h| h.app == id);
                if !open {
                    if let Err(e) = self.hub.open(&a) {
                        self.banner(About::Topic("lobby"), Level::Warning, e);
                        return Outcome::Close;
                    }
                }
            }
        }
        let max = (super::theme::room(ui.ctx()).y - 150.0).max(200.0);
        let lobby = self.hub.hosting().is_some() || self.hub.visiting().is_some();
        ui.heading(t!("Playing nearby"));
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(max).auto_shrink([false, true]).show(ui, |ui| super::in_view(ui, |ui| {
            self.invites_ui(ui);
            if let Some(h) = self.hub.hosting() {
                self.host_ui(ui, h);
            } else if let Some(v) = self.hub.visiting() {
                self.visit_ui(ui, v);
            }
            self.others_ui(ui);
        }));
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            let mut seen = true;
            if super::check(ui, &mut seen, t!("Visible to other players")).changed() {
                self.show_to_others(false);
            }
            if super::check(ui, &mut self.settings.do_not_disturb, t!("Do not disturb")).on_hover_text(t!("Invites wait here without a notice.")).changed() {
                self.settings.save();
            }
        });
        let close = ui.button(t!("Close"));
        if lobby {
            close.clone().on_hover_text(t!("The lobby stays open."));
        }
        if close.clicked() { Outcome::Close } else { Outcome::Keep }
    }

    /// What happened around a visitor's lobby.
    fn nearby_in_arcade(&mut self) {
        let shown = (self.settings.takes_offers(), self.settings.visible_to_players());
        if self.net.is_some() && self.nearby.shown.replace(shown).is_some_and(|was| was != shown) {
            if !shown.1 {
                self.hub.visitor_gone();
            }
            self.nearby.stale = true;
            self.net_start();
        }
        // (the desk may have changed which games visitors see)
        if shown.1 && (std::mem::take(&mut self.nearby.stale) || self.nearby.offered.is_none_or(|t| t.elapsed() > Duration::from_secs(15))) {
            self.nearby.offered = Some(Instant::now());
            let config = crate::arcade::Config::load();
            let (hub, apps) = (self.hub.clone(), self.apps.iter().filter(|a| config.offers(&a.id())).cloned().collect::<Vec<_>>());
            std::thread::spawn(move || hub.set_library(&apps));
        }
        for h in self.hub.happened() {
            match h {
                _ if !self.for_visitors() => {}
                Happened::Invited(i) => {
                    if let Some(m) = self.arcade.as_ref().filter(|_| !self.running.is_empty()) {
                        m.tell(t!("{name} invites you to play {title}", name = i.name, title = i.game.title).into());
                    }
                }
                Happened::Start(id) => {
                    if let Some(a) = self.apps.iter().find(|a| a.id() == id).cloned() {
                        self.play_together(&a, 1);
                    }
                }
                Happened::Out(why) => self.arcade_ui.out = Some(why),
            }
        }
    }

    /// A visitor's window on the others in arcade mode. True: close it.
    pub(super) fn together_dialog(&mut self, ui: &mut egui::Ui) -> bool {
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        let max = (super::theme::room(ui.ctx()).y - 150.0).max(200.0);
        let (host, visit) = (self.hub.hosting(), self.hub.visiting());
        ui.heading(t!("Playing nearby"));
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(max).auto_shrink([false, true]).show(ui, |ui| super::in_view(ui, |ui| {
            self.visitors_name(ui);
            self.invites_ui(ui);
            if let Some(h) = host {
                self.host_ui(ui, h);
            } else if let Some(v) = visit {
                self.visit_ui(ui, v);
            }
            self.others_ui(ui);
        }));
        ui.separator();
        let lobby = self.hub.hosting().is_some() || self.hub.visiting().is_some();
        let close = ui.button(t!("Close"));
        if lobby {
            close.clone().on_hover_text(t!("The lobby stays open."));
        }
        close.clicked()
    }

    fn ask_visible(&mut self, ui: &mut egui::Ui) -> Outcome {
        ui.heading(t!("Play with others on your network"));
        ui.label(t!("Pogue can show you who else is there and what they play, invite them to a game, and send it to those who don't have it."));
        ui.label(t!("For that, others see you too: your gamertag, your picture and the game you're playing. Nothing else, and only Pogues on your own network and VPNs."));
        ui.dim(t!("You can turn it off here or in Settings, Player profile, at any time."));
        ui.add_space(6.0);
        let mut out = Outcome::Keep;
        ui.horizontal(|ui| {
            let yes = ui.button(RichText::new(t!("Show me to other players")).bold());
            if ui.memory(|m| m.focused().is_none()) {
                yes.request_focus();
            }
            if yes.clicked() {
                self.show_to_others(true);
            }
            if ui.button(t!("Not now")).clicked() {
                self.settings.player_visible_asked = true;
                self.settings.save();
                out = Outcome::Close;
            }
        });
        out
    }

    fn invites_ui(&mut self, ui: &mut egui::Ui) {
        for i in self.hub.invites() {
            super::banner_frame(ui, Level::Info, |ui| {
                ui.horizontal(|ui| {
                    self.face(ui, &i.id, &i.name, 44.0);
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(RichText::new(t!("{name} invites you to play {title}", name = i.name, title = i.game.title)).bold().color(ui.visuals().widgets.noninteractive.fg_stroke.color)).wrap());
                        self.invite_choices(ui, &i);
                    });
                });
            });
        }
    }

    fn invite_choices(&mut self, ui: &mut egui::Ui, i: &Invitation) {
        let here = self.hub.mine(&i.game).is_some();
        let none = Default::default();
        let along = i.parts.as_ref().unwrap_or(&none);
        // (what doesn't come along is downloaded)
        let comes = along.take.iter().any(|p| p.name.ends_with("/runtime"));
        let more = i.game.console().filter(|c| !c.installed() && !comes).map_or(0, |c| c.download_size());
        let unsupported = i.game.console().and_then(|c| c.unsupported());
        let room = super::network::free_space(&crate::paths::games_dir()).is_none_or(|f| f > i.size.saturating_add(more).saturating_add(along.size()).saturating_add(512 << 20));
        let offered = !here && i.size > 0 && unsupported.is_none();
        if offered {
            ui.add(egui::Label::new(t!("The game isn't in your library. {name} can send it: {size}.", name = i.name, size = util::human_size(i.size))).wrap());
            if i.looking() {
                super::shade::turning(ui, None);
            } else {
                super::network::parts_ui(ui, &i.name, along);
            }
            if more > 0 && !i.looking() {
                ui.add(egui::Label::new(t!("What it runs on is downloaded too: {size}.", size = util::human_size(more))).wrap());
            }
            if !room {
                ui.label(t!("There isn't enough room for it."));
            }
        } else if !here && self.arcade.is_some() {
            ui.add(egui::Label::new(t!("This computer doesn't have this game.")).wrap());
        } else if let (false, Some(why)) = (here, unsupported) {
            ui.add(egui::Label::new(why).wrap());
        } else if !here {
            ui.add(egui::Label::new(t!("The game isn't in your library, and can't be sent. Once you have added it, you can join.")).wrap());
        }
        ui.horizontal_wrapped(|ui| {
            if here && ui.button(t!("Join")).clicked() {
                let a = self.hub.mine(&i.game).and_then(|(id, _)| self.apps.iter().find(|a| a.id() == id).cloned());
                if a.is_none_or(|a| self.may_meet(&a)) {
                    self.hub.accept(&i.room);
                }
            }
            if offered && ui.add_enabled(room && !i.looking(), egui::Button::new(t!("Download and join"))).clicked() {
                if let Some(inv) = self.hub.accept(&i.room) {
                    self.download(inv);
                }
            }
            if let Some(url) = store_page(&i.game).filter(|_| !here && self.arcade.is_none()) {
                if ui.button(t!("Open its page in Steam's store")).clicked() {
                    util::open_path(std::path::Path::new(&url));
                }
            }
            if ui.button(t!("Not now")).clicked() {
                self.decline(&i.room);
            }
            if self.arcade.is_none() {
                self.ignore_menu(ui, i);
            }
        });
    }

    /// Nothing more from this player, for a time or forever.
    fn ignore_menu(&mut self, ui: &mut egui::Ui, i: &Invitation) {
        let button = egui::Id::new(("ignore", &i.room));
        let was_focused = ui.data(|d| d.get_temp::<egui::Id>(button)).is_some_and(|b| ui.memory(|m| m.has_focus(b)));
        let r = ui.menu_button(t!("Ignore"), |ui| {
            super::theme::menu(ui);
            for (n, (label, secs)) in crate::net::ignore::TIMES.into_iter().enumerate() {
                let choice = ui.button(crate::i18n::tr(label));
                // (opened from the keyboard or a controller: into the menu)
                if n == 0 && was_focused {
                    choice.request_focus();
                }
                if choice.clicked() {
                    if let Err(e) = self.hub.ignore(&i.room, secs) {
                        self.banner_with(About::Topic("ignore"), Level::Error, e, vec![]);
                    }
                    self.decline(&i.room);
                    ui.close_menu();
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(button, r.response.id));
        r.response.on_hover_text(t!("Invites and games from {name} aren't shown for the time you choose. You can change it in Settings, Player profile.", name = i.name));
    }

    fn download(&mut self, inv: Invitation) {
        let (hub, i) = (self.hub.clone(), inv.clone());
        let title = t!("Receiving {title} from {name}", title = inv.game.title, name = inv.name);
        let id = self.jobs.spawn_cancellable(title, move |ctx| crate::net::lobby::fetch(ctx, &hub, &i));
        self.nearby.downloads.push((inv, id));
    }

    /// The lobby opened here.
    fn host_ui(&mut self, ui: &mut egui::Ui, h: crate::net::lobby::Host) {
        let seats = self.hub.seats();
        ui.label(RichText::new(t!("Your lobby for {title}", title = h.game.title)).bold().size(super::theme::LARGE));
        let system = self.apps.iter().find(|a| a.id() == h.app).and_then(|a| a.other.as_ref()).and_then(|g| g.system).map(|s| s.key());
        ui.add(egui::Label::new(RichText::new(where_to_meet(&h.game, system)).color(super::theme::dim(ui))).wrap());
        self.players_here(ui, h.players, Some(&h.app));
        let coming: HashMap<String, f32> = h.invited.iter().filter_map(|i| Some((i.id.clone(), i.download.filter(|d| *d < 1.0)?))).collect();
        self.seats_ui(ui, &seats, true, &coming);
        // those invited who aren't in it (yet)
        for i in h.invited.iter().filter(|i| !seats.iter().any(|s| s.id == i.id)) {
            ui.horizontal(|ui| {
                self.face(ui, &i.id, &i.name, 28.0);
                ui.label(&i.name);
                let (text, open) = match &i.answer {
                    Answer::Sending => (t!("Inviting…").to_string(), true),
                    Answer::Waiting | Answer::Joined => (t!("Invited").to_string(), true),
                    Answer::Declined => (t!("Not now, they say").to_string(), false),
                    Answer::Over => (t!("The invite was taken back").to_string(), false),
                    Answer::Failed(e) => (e.clone(), false),
                };
                ui.dim(text);
                if let Some(d) = i.download.filter(|_| open) {
                    let percent = (d * 100.0) as u32;
                    ui.dim(if i.doing.is_empty() { t!("Downloading the game: {percent}%", percent) } else { t!("{step}: {percent}%", step = i.doing, percent) });
                }
                if open && ui.button(t!("Take back")).clicked() {
                    self.hub.uninvite(&i.id);
                }
            });
        }
        match &h.files {
            Files::Looking => {}
            _ if self.arcade.is_some() => {}
            Files::Yes(size, _) => { ui.dim(t!("Those you invite who don't have the game can download it from you ({size}). Your saves stay here.", size = util::human_size(*size))); }
            Files::No(why) => { ui.dim(t!("Only for those who have the game: it can't be sent ({reason}).", reason = why)); }
        }
        let guests = &seats[1.min(seats.len())..];
        let ready = guests.iter().filter(|g| g.ready && !g.away).count();
        ui.horizontal_wrapped(|ui| {
            let r = ui.add_enabled(ready > 0, egui::Button::new(RichText::new(t!("Start for everyone")).bold()))
                .on_disabled_hover_text(t!("Somebody has to be ready first."));
            if r.clicked() {
                if let Some(a) = self.hub.start().and_then(|id| self.apps.iter().find(|a| a.id() == id).cloned()) {
                    self.play_together(&a, h.players);
                }
            }
            if ready > 0 && ready < guests.len() {
                ui.dim(t!("It starts only for those who are ready."));
            }
            if ui.button(t!("Close the lobby")).clicked() {
                self.hub.close();
            }
        });
    }

    /// The lobby of somebody else.
    fn visit_ui(&mut self, ui: &mut egui::Ui, v: crate::net::lobby::Visit) {
        let host = v.seats.first().map_or(v.host.name.clone(), |s| s.name.clone());
        ui.label(RichText::new(t!("{name}'s lobby for {title}", name = host, title = v.game.title)).bold().size(super::theme::LARGE));
        match &v.standing {
            Standing::Joining => {
                ui.horizontal(|ui| {
                    super::shade::turning(ui, None);
                    ui.label(t!("Joining…"));
                });
            }
            Standing::Out(why) => {
                ui.label(why);
            }
            Standing::In => {
                let mine = self.hub.mine(&v.game);
                let app = mine.as_ref().map(|m| m.0.clone());
                let system = app.as_ref().and_then(|id| self.apps.iter().find(|a| a.id() == *id)).and_then(|a| a.other.as_ref()).and_then(|g| g.system).map(|s| s.key());
                ui.add(egui::Label::new(RichText::new(where_to_meet(&v.game, system)).color(super::theme::dim(ui))).wrap());
                self.players_here(ui, v.players, app.as_deref());
                self.seats_ui(ui, &v.seats, false, &HashMap::new());
                let job = self.nearby.downloads.iter().find(|(i, _)| i.room == v.room).map(|(_, id)| *id);
                if let Some(j) = job.and_then(|id| self.jobs.list.iter().find(|j| j.id == id)) {
                    ui.add(super::theme::counted(j.progress.unwrap_or(0.0)).text(t!("Downloading the game: {percent}%", percent = (j.progress.unwrap_or(0.0) * 100.0) as u32)));
                    if ui.button(t!("Cancel")).clicked() {
                        self.jobs.cancel(j.id);
                    }
                } else if mine.is_none() && self.nearby.expected.iter().any(|(g, _)| g.is(&v.game)) {
                    ui.horizontal(|ui| {
                        super::shade::turning(ui, None);
                        ui.label(t!("Setting the game up…"));
                    });
                } else if mine.is_none() && self.arcade.is_some() {
                    ui.label(t!("This computer doesn't have this game."));
                } else if mine.is_none() {
                    ui.label(t!("The game isn't in your library. An invite from {name} may bring it.", name = host));
                }
                let mut ready = v.ready;
                if ui.add_enabled_ui(mine.is_some(), |ui| super::check(ui, &mut ready, t!("I'm ready"))).inner.changed() {
                    self.hub.set_ready(ready);
                }
                ui.dim(t!("The game starts by itself once {name} starts it for everyone.", name = host));
            }
        }
        let out = matches!(v.standing, Standing::Out(_));
        if ui.button(if out { t!("Close") } else { t!("Leave the lobby") }).clicked() {
            self.hub.leave();
        }
    }

    fn players_here(&mut self, ui: &mut egui::Ui, now: u8, app: Option<&str>) {
        let most = self.most_here(app);
        if most < 2 {
            return;
        }
        ui.horizontal(|ui| {
            ui.label(t!("Players at this computer"));
            for n in 1..=most {
                if ui.add(super::theme::choice(n.to_string(), now == n).min_size(egui::vec2(40.0, super::theme::HIGH))).clicked() {
                    self.hub.set_players(n);
                }
            }
        });
    }

    fn seats_ui(&mut self, ui: &mut egui::Ui, seats: &[SeatSeen], hosting: bool, coming: &HashMap<String, f32>) {
        let me = self.net.as_ref().map(|n| n.id.fingerprint()).unwrap_or_default();
        let mut fine = seats.len() > 1;
        for (n, s) in seats.iter().enumerate() {
            let mine = s.id == me;
            ui.push_id(&s.id, |ui| ui.horizontal(|ui| {
                self.face(ui, &s.id, &s.name, 40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&s.name).bold());
                        if n == 0 {
                            ui.dim(t!("Host"));
                        } else if s.ready {
                            ui.colored_label(super::theme::ok(ui), t!("Ready to play"));
                        } else {
                            ui.dim(t!("Not ready yet"));
                        }
                        if s.players > 1 {
                            ui.dim(tn!(s.players as usize, "{n} player", "{n} players"));
                        }
                        if n > 0 && s.delay > 0 {
                            ui.dim(t!("{ms} ms", ms = s.delay)).on_hover_text(t!("How long a message to the host and back takes. Under 30 is good."));
                        }
                        if hosting && n > 0 && ui.button(t!("Send away")).clicked() {
                            self.hub.send_away(&s.id);
                        }
                    });
                    if let Some(d) = coming.get(&s.id) {
                        ui.horizontal(|ui| {
                            ui.add(super::theme::counted(*d).desired_width(250.0).text(t!("Downloading the game: {percent}%", percent = (d * 100.0) as u32)));
                            if ui.button(t!("Cancel")).clicked() {
                                self.hub.uninvite(&s.id);
                            }
                        });
                        fine = false;
                        return;
                    }
                    for (bad, text) in what_differs(s, &seats[0], seats, mine) {
                        fine = false;
                        let c = if bad { super::theme::red(ui) } else { super::theme::warn(ui) };
                        ui.add(egui::Label::new(RichText::new(text).color(c)).wrap());
                    }
                });
            }));
        }
        if fine {
            ui.colored_label(super::theme::ok(ui), t!("Everybody has the game, and you all see each other."));
        }
    }

    fn others_ui(&mut self, ui: &mut egui::Ui) {
        let around = self.hub.around(true);
        super::fonts::for_names(ui.ctx(), around.iter().map(|(_, s)| s.card.name.as_str()));
        let host = self.hub.hosting();
        let visiting = self.hub.visiting().filter(|v| !matches!(v.standing, Standing::Out(_)));
        let seats: Vec<String> = self.hub.seats().into_iter().map(|s| s.id).collect();
        let rest: Vec<_> = around.into_iter().filter(|(p, _)| !seats.contains(&p.id) && visiting.as_ref().is_none_or(|v| !v.seats.iter().any(|s| s.id == p.id))).collect();
        if rest.is_empty() {
            if host.is_none() && visiting.is_none() || seats.len() == 1 {
                ui.horizontal(|ui| {
                    super::shade::turning(ui, None);
                    ui.label(t!("Looking for other players…"));
                });
                if self.arcade.is_some() {
                    return;
                }
                ui.dim(t!("They need Pogue open, or kept running, with \"Visible to other players\" on. One that isn't found, over some VPNs for example, can be named in Settings, Network."));
            }
            return;
        }
        if host.is_some() || visiting.is_some() {
            ui.separator();
        }
        super::theme::headline(ui, t!("Players on your network"));
        for (p, s) in rest {
            ui.push_id(&p.id, |ui| ui.horizontal(|ui| {
                self.face(ui, &p.id, &s.card.name, 40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&s.card.name).bold());
                        // (two may have the same name: which computer it is)
                        if self.arcade.is_some() && p.name != s.card.name {
                            ui.dim(&p.name);
                        }
                    });
                    let doing = match (&s.card.playing, &s.card.room) {
                        (Some(g), _) => t!("Plays {title}", title = g).to_string(),
                        (None, Some((_, g))) => t!("Has a lobby for {title}", title = g.title).to_string(),
                        _ => t!("Isn't playing at the moment").to_string(),
                    };
                    ui.dim(doing);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(h) = &host {
                        let out = h.invited.iter().any(|i| i.id == p.id && matches!(i.answer, Answer::Sending | Answer::Waiting | Answer::Joined));
                        if ui.add_enabled(!out, egui::Button::new(if out { t!("Invited") } else { t!("Invite") })).clicked() {
                            self.hub.invite(&p.id);
                        }
                    } else if let Some((room, g)) = &s.card.room {
                        let here = self.hub.mine(g).is_some();
                        if ui.add_enabled(here, egui::Button::new(t!("Join"))).on_disabled_hover_text(if self.arcade.is_some() { t!("This computer doesn't have this game.").to_string() } else { t!("The game isn't in your library. Ask {name} to invite you: the invite may bring it.", name = s.card.name).to_string() }).clicked() {
                            self.hub.join(&p.id, room, g);
                        }
                    }
                });
            }));
        }
        if host.is_none() && visiting.is_none() {
            if self.arcade.is_some() {
                ui.dim(t!("To invite somebody, close this and press the two people on a game's picture."));
                return;
            }
            ui.dim(t!("To invite somebody, open a game's menu and choose \"Play with others nearby…\"."));
        }
    }

    // ------------------------------------------------------------------------------------------------ closing the window

    pub(super) fn show_window(&mut self, ctx: &egui::Context) {
        self.nearby.wanted = true;
        if std::mem::take(&mut self.nearby.hidden) {
            super::STAY.store(false, Ordering::SeqCst);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// The icon is there while it is wanted, whether the window is or not, and says how things are.
    fn icon(&mut self) {
        if !crate::background::has_icon(&self.settings) {
            self.nearby.tray = Icon::None;
            return;
        }
        self.nearby.tray = match std::mem::take(&mut self.nearby.tray) {
            Icon::None => {
                let (did, heard) = self.hears();
                let (tx, rx) = std::sync::mpsc::channel();
                let (shown, wake) = (self.on_the_icon(), self.wake());
                std::thread::spawn(move || {
                    let _ = tx.send(Tray::new(shown, did).map_err(|e| eprintln!("pogue: {e}")).ok());
                    wake();
                });
                Icon::Coming(rx, heard)
            }
            Icon::Coming(rx, did) => match rx.try_recv() {
                Ok(Some(t)) => Icon::There(t, did),
                Ok(None) | Err(TryRecvError::Disconnected) => Icon::Never,
                Err(TryRecvError::Empty) => Icon::Coming(rx, did),
            },
            i => i,
        };
        if let Icon::There(t, _) = &self.nearby.tray {
            t.show(self.on_the_icon());
        }
    }

    fn on_the_icon(&self) -> Shown {
        Shown { visible: self.settings.player_visible, do_not_disturb: self.settings.do_not_disturb, invites: self.hub.invites().len(), update: self.nearby.found.is_some() }
    }

    /// The button that minimises the window.
    pub(super) fn minimise(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }

    /// Frames go on while the window is minimised, and one that was hidden comes back when it is opened.
    fn minimised(&mut self, ctx: &egui::Context) {
        if crate::minimised::wayland() && !util::game_mode() {
            let focused = ctx.input(|i| i.focused);
            self.nearby.frames.focused(focused);
            if self.nearby.hidden && focused && self.nearby.away {
                self.show_window(ctx);
            }
            self.nearby.away = self.nearby.hidden && !focused;
        }
    }

    fn closing(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.nearby.wanted) && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            return;
        }
        if self.nearby.hidden {
            // what was still running has ended
            if self.jobs.busy() {
                self.nearby.idle = None;
            } else if self.nearby.expected.is_empty() || self.nearby.idle.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(10) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        self.minimised(ctx);
        if !ctx.input(|i| i.viewport().close_requested()) || self.nearby.quit || std::env::var_os("POGUE_TEST_SCREENSHOT").is_some() || !crate::background::stays(&self.settings) {
            return;
        }
        super::STAY.store(true, Ordering::SeqCst);
        if self.jobs.busy() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            if crate::minimised::wayland() {
                // (nothing there is hidden; and it goes on)
                self.nearby.frames.focused(false);
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            self.nearby.hidden = true;
        }
    }

    /// Settings, Player profile: being there for others.
    pub(super) fn visible_settings(&mut self, ui: &mut egui::Ui) {
        super::theme::headline(ui, t!("Playing nearby"));
        let mut seen = self.settings.player_visible;
        if super::check(ui, &mut seen, t!("Visible to other players")).changed() {
            self.show_to_others(seen);
        }
        ui.dim(t!("Other Pogues on your network and VPNs see your gamertag, your picture and the game you're playing, and can invite you."));
        ui.add_enabled_ui(seen, |ui| {
            if super::check(ui, &mut self.settings.do_not_disturb, t!("Do not disturb")).on_hover_text(t!("Invites wait here without a notice.")).changed() {
                self.settings.save();
            }
        });
        let ignored = crate::net::ignore::list();
        if !ignored.is_empty() {
            super::theme::headline(ui, t!("Players you ignore"));
        }
        for i in ignored {
            ui.horizontal(|ui| {
                ui.label(&i.name);
                ui.dim(match i.left() {
                    None => t!("Forever").into(),
                    Some(s) if s > 86400 => tn!(s.div_ceil(86400), "{n} day", "{n} days"),
                    Some(s) => util::human_duration(s.max(1)),
                });
                if ui.button(t!("Stop ignoring")).clicked() {
                    if let Err(e) = crate::net::ignore::remove(&i.id) {
                        self.banner_with(About::Topic("ignore"), Level::Error, e, vec![]);
                    }
                }
            });
        }
        ui.add_space(6.0);
    }

    // ------------------------------------------------------------------------------------- updates while it stays open

    /// The clock of the Pogue before this one goes on, and what it found is offered.
    pub(super) fn updates_from_background(&mut self) -> bool {
        let Some((daily, found)) = crate::daily::handed_over() else { return false };
        self.nearby.daily = Some(daily);
        self.nearby.found = (!found.is_empty()).then_some(found);
        true
    }

    /// What was updated while there was no window, once.
    pub(super) fn quiet_news(&mut self) {
        if crate::arcade::is_on() {
            return;
        }
        let Some(n) = crate::quiet::news() else { return };
        if !n.done.is_empty() {
            self.banner(About::Topic("updated"), Level::Success, t!("Updated while Pogue's window was closed: {what}", what = n.done.join(", ")));
        }
        for (what, why) in n.failed {
            self.banner(About::update(&what), Level::Warning, t!("{what} couldn't be updated: {why}", what, why));
        }
    }

    fn look_daily(&mut self, ctx: &egui::Context) {
        let daily = self.nearby.daily.get_or_insert_with(crate::daily::Daily::new);
        if daily.is_due() && self.nearby.found.is_none() {
            let (looked, wake) = (self.nearby.looked.clone(), self.wake());
            std::thread::spawn(move || {
                let r = crate::daily::look();
                *looked.lock().unwrap() = Some(r);
                wake();
            });
        }
        let r = self.nearby.looked.lock().unwrap().take();
        match r {
            Some(Ok(found)) if !found.is_empty() => self.nearby.found = Some(found),
            Some(Err(e)) => {
                eprintln!("pogue: looking for updates: {e}");
                if let Some(d) = &mut self.nearby.daily {
                    d.failed();
                }
            }
            _ => {}
        }
        // (offered to somebody who is there: the window in front, and nothing else going on)
        let there = ctx.input(|i| i.focused && !i.events.is_empty()) || std::env::var_os("POGUE_TEST_FASTER").is_some();
        if self.nearby.found.is_some() && there && !self.nearby.hidden && self.dialog.is_none() && self.running.is_empty() && !self.updating() && !self.hub.busy() {
            let what = self.nearby.found.take().unwrap_or_default();
            self.dialog = Some(Dialog::UpdatesFound { what });
        }
    }

    pub(super) fn hand_over_updates(&self) {
        if let Some(d) = &self.nearby.daily {
            crate::daily::hand_over(d, self.nearby.found.as_deref().unwrap_or_default());
        }
    }

    pub(super) fn updates_dialog(&mut self, ui: &mut egui::Ui, what: &[String]) -> Outcome {
        ui.heading(t!("Updates are ready"));
        ui.label(t!("Found while Pogue was open:"));
        for w in what {
            ui.label(format!("•  {w}"));
        }
        ui.add_space(6.0);
        let mut out = Outcome::Keep;
        ui.horizontal(|ui| {
            if ui.button(RichText::new(t!("Update now")).bold()).clicked() {
                self.nearby.update_all = true;
                self.start_checks(true);
                out = Outcome::Close;
            }
            if ui.button(t!("Later")).on_hover_text(t!("You're asked again tomorrow.")).clicked() {
                self.nearby.daily = Some(crate::daily::Daily::new());
                out = Outcome::Close;
            }
        });
        out
    }

    /// For testing: everybody found is invited (POGUE_TEST_INVITE=all, or names).
    pub(super) fn nearby_test(&mut self, ctx: &egui::Context) {
        if let Ok(who) = std::env::var("POGUE_TEST_INVITE") {
            self.hub.around(true).into_iter().filter(|(p, _)| who.split(',').any(|w| w == p.name) || who == "all").for_each(|(p, _)| {
                if self.hub.hosting().is_some_and(|h| !h.invited.iter().any(|i| i.id == p.id)) {
                    self.hub.invite(&p.id);
                }
            });
            ctx.request_repaint_after(Duration::from_millis(300));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_number_opens_a_page() {
        let g = |kind: &str, key: &str| Game { kind: kind.into(), key: key.into(), ..Default::default() };
        assert_eq!(store_page(&g("steam", "440")).unwrap(), "https://store.steampowered.com/app/440");
        for bad in [g("steam", ""), g("steam", "440/../x"), g("steam", "-1"), g("lutris", "440"), g("steam", "123456789012345")] {
            assert!(store_page(&bad).is_none());
        }
    }

    #[test]
    fn differences_are_told() {
        let host = SeatSeen { id: "a".into(), name: "Ana".into(), here: true, ready: true, runner: "2".into(), ..Default::default() };
        let mut ben = SeatSeen { id: "b".into(), name: "Ben".into(), here: true, runner: "2".into(), ..Default::default() };
        let all = |b: &SeatSeen| what_differs(b, &host, &[host.clone(), b.clone()], false).into_iter().map(|d| d.0).collect::<Vec<_>>();
        assert!(all(&ben).is_empty());
        ben.runner = "1".into();
        assert_eq!(all(&ben), [false]);
        ben.unseen = vec!["a".into(), "gone".into()];
        assert_eq!(all(&ben), [false, false]);
        ben.here = false;
        ben.away = true;
        assert_eq!(all(&ben), [true, true, false]);
    }
}
