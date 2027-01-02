//! Arcade mode's screens: the lock, the visitors' library, the owner's way in, and the section in Settings. While it is on,
//! visitors see nothing of the rest of the window: `arcade_frame` draws in place of it.
use super::scroll::{Places, Reveal, Scroll};
use super::theme::Listed;
use super::{Dim, Gui, Roomy};
use crate::apps::App;
use crate::arcade::log::What;
use crate::consoles::Console;
use crate::arcade::{self, Mode, Place};
use crate::{play, util};
use eframe::egui::{self, Color32, FontId, RichText, Sense, Vec2};
use pogue_arcade_protocol::code::Wrong;
use pogue_arcade_protocol::message::{Command, NotReady, Refusal, State, Step};
use pogue_arcade_protocol::station::Pairing;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The owner's view closes by itself after this long without a key, a click or a movement.
const OWNER_IDLE: Duration = Duration::from_secs(10 * 60);
fn owner_idle() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(n) = std::env::var("POGUE_TEST_OWNER_IDLE").ok().and_then(|n| n.parse().ok()) {
        return Duration::from_secs(n);
    }
    OWNER_IDLE
}
/// The shortest code.
const CODE_MIN: usize = 4;
/// So long a right code waits for an update that is being installed: after that the owner may be gone.
const RIGHT_WAITS: Duration = Duration::from_secs(60);
/// So long what the visitors' screens read from files counts: they are drawn again and again.
const READ_EVERY: Duration = Duration::from_secs(1);

/// What was read last, and when.
struct Kept<T>(RefCell<Option<(Instant, Arc<T>)>>);

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Kept(RefCell::new(None))
    }
}

impl<T> Kept<T> {
    fn get(&self, read: impl FnOnce() -> T) -> Arc<T> {
        let mut kept = self.0.borrow_mut();
        match &*kept {
            Some((at, what)) if at.elapsed() < READ_EVERY => what.clone(),
            _ => kept.insert((Instant::now(), Arc::new(read()))).1.clone(),
        }
    }
    fn forget(&self) {
        *self.0.borrow_mut() = None;
    }
}

#[derive(Default)]
pub struct ArcadeUi {
    /// The owner is asked for the code, and what is typed.
    asking: Option<String>,
    /// How the code did: being looked at, or wrong.
    checking: Arc<Mutex<Checking>>,
    /// The owner uses the whole of Pogue, and did something last then.
    owner: Option<Instant>,
    /// A game that didn't start.
    pub failed: Option<String>,
    /// Where the games are scrolled to, and the card that had the focus.
    scroll: Scroll,
    focused: Option<egui::Id>,
    search: String,
    last_front: Option<Instant>,
    /// In Settings.
    new_code: (String, String),
    name: Option<String>,
    said: Option<Result<String, String>>,
    /// Changing the login screen.
    login: Option<usize>,
    /// The locked screen's texts, while they are typed.
    texts: Option<arcade::Config>,
    /// The visitor looks at who else is here, and the name they are typing.
    pub(super) together: bool,
    pub(super) visitor: super::visitor::VisitorUi,
    pub(super) account: super::account::AccountUi,
    /// The language everything is shown in now, once it was set.
    pub(super) spoken: Mutex<Option<Option<String>>>,
    /// The games are in the order they were last played in.
    by_played: bool,
    /// Whose session it is.
    session: Option<String>,
    /// Why the visitor is no longer in a lobby.
    pub(super) out: Option<String>,
    /// When the session closes by itself.
    closes: Option<u64>,
    /// The QR code of the address it was made for.
    page: Option<(String, qrcodegen::QrCode)>,
    /// What the owner set, and which consoles are installed, for the visitors' screens.
    config: Kept<arcade::Config>,
    consoles: Kept<[bool; Console::ALL.len()]>,
}

impl ArcadeUi {
    pub(super) fn asks_owner(&self) -> bool {
        self.asking.is_some()
    }
}

#[derive(Default, Clone, PartialEq)]
enum Checking {
    #[default]
    No,
    Busy,
    /// Since when.
    Right(Instant),
    Wrong(String),
}

impl Checking {
    /// What a right code does now. True: the owner's view opens. False: it waited too long, and is forgotten. None: it waits,
    /// or there is none.
    fn opens(&self, installing: bool) -> Option<bool> {
        match self {
            Checking::Right(at) if at.elapsed() > RIGHT_WAITS => Some(false),
            Checking::Right(_) if !installing => Some(true),
            _ => None,
        }
    }
}

impl Gui {
    pub(super) fn arcade_at_start(&mut self) {
        if arcade::is_on() {
            self.arcade = Some(Mode::start(Some(self.hub.clone()), true, self.arcade_wake()));
        }
        // (for pictures of what the owner sees)
        #[cfg(debug_assertions)]
        if std::env::var_os("POGUE_TEST_OWNER").is_some() {
            self.arcade_ui.owner = Some(Instant::now());
        }
    }

    fn arcade_wake(&self) -> impl Fn() + Send + Sync + 'static {
        let c = self.ctx.clone();
        move || c.request_repaint()
    }

    /// Whether what is seen now is the visitors'.
    pub(super) fn for_visitors(&self) -> bool {
        self.arcade.is_some() && self.arcade_ui.owner.is_none()
    }

    /// The visitors' screen in place of the window's own; false when there is none.
    pub(super) fn arcade_frame(&mut self, ctx: &egui::Context) -> bool {
        let Some(mode) = &self.arcade else { return false };
        let between = mode.between.clone();
        between.busy.store(self.arcade_ui.owner.is_some() || self.jobs.busy(), Ordering::SeqCst);
        if between.news.swap(false, Ordering::SeqCst) {
            self.updated_from_desk();
        }
        if between.settings.swap(false, Ordering::SeqCst) {
            let was = self.settings.theme;
            arcade::contents::take_over(&mut self.settings);
            if was != self.settings.theme {
                super::theme::choose(ctx, self.settings.theme);
            }
        }
        self.speak_theirs(ctx);
        let installing = self.arcade_installs();
        let Some(mode) = &self.arcade else { return false };
        let running = play::all_running();
        let title = |k: &String| self.apps.iter().find(|a| a.play_key() == *k).map_or_else(|| k.clone(), |a| self.title_of(a));
        mode.set_game(running.first().map(title));
        // (the owner's view waits for an update that is being installed)
        let opens = self.arcade_ui.checking.lock().unwrap().opens(installing);
        if let Some(opens) = opens {
            *self.arcade_ui.checking.lock().unwrap() = Checking::No;
            self.arcade_ui.asking = None;
            if opens {
                self.owner_comes();
            }
        }
        if let Some(last) = &mut self.arcade_ui.owner {
            if ctx.input(|i| !i.events.is_empty()) {
                *last = Instant::now();
            }
            if last.elapsed() < owner_idle() {
                self.owner_bar(ctx);
                return false;
            }
            self.owner_leaves();
        }
        let Some(mode) = &self.arcade else { return false };
        // visitors can't close it (Alt+F4)
        if ctx.input(|i| i.viewport().close_requested()) && std::env::var_os("POGUE_TEST_SCREENSHOT").is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let shown = mode.now();
        let back = mode.take_back();
        self.net_poll(ctx);
        if back {
            if let Some(k) = running.first().cloned() {
                std::thread::spawn(move || play::focus(&k));
            }
        }
        // over everything while it is locked, and whenever no game is
        let front = shown.locked.is_some() || running.is_empty();
        if front && self.arcade_ui.last_front.is_none_or(|t| t.elapsed() > Duration::from_millis(700)) {
            self.arcade_ui.last_front = Some(Instant::now());
            let (full, small, focused) = ctx.input(|i| (i.viewport().fullscreen, i.viewport().minimized, i.focused));
            if small == Some(true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            }
            if full != Some(true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            }
            if !focused {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        // (the next visitor finds nothing of the one before)
        if self.arcade_ui.session != shown.session {
            self.arcade_ui.session = shown.session.clone();
            (self.arcade_ui.together, self.arcade_ui.out, self.arcade_ui.visitor, self.arcade_ui.account, self.arcade_ui.by_played) = (false, None, Default::default(), Default::default(), false);
            self.arcade_ui.search.clear();
            // (nor what they copied)
            ctx.copy_text(" ".into());
        }
        if let Some(n) = arcade::renamed_by_desk().filter(|_| shown.session.is_some()) {
            self.arcade_ui.visitor.done();
            if let Some(m) = &self.arcade {
                m.tell(t!("The desk changed your name to {name}.", name = n).into());
            }
        }
        let names: Vec<String> = self.hub.names().into_iter().chain([crate::net::lobby::player_name(&self.settings)]).chain(self.arcade_ui.visitor.typed()).collect();
        super::fonts::for_names(ctx, names.iter().map(String::as_str));
        // (before the time begins)
        let asks = arcade::asks_name() && (shown.locked.is_none() || shown.locked == Some(State::Preparing) && shown.asks);
        if let Some(why) = shown.locked.filter(|_| !asks) {
            (self.arcade_ui.failed, self.arcade_ui.together, self.arcade_ui.out) = (None, false, None);
            self.arcade_ui.visitor.locked();
            self.hub.set_ready(false);
            self.lock_screen(ctx, why, &shown);
            self.account_asks(ctx);
        } else if asks {
            self.ask_name(ctx, &running);
        } else {
            self.arcade_ui.account.plays();
            self.visitors_library(ctx, &running, &shown.played);
            self.account_window(ctx);
            if !self.arcade_ui.account.is_open() {
                self.name_window(ctx);
            }
        }
        self.ask_code(ctx);
        ctx.request_repaint_after(Duration::from_millis(500));
        true
    }

    /// An update from the desk is being installed.
    fn arcade_installs(&self) -> bool {
        // (for pictures of it)
        #[cfg(debug_assertions)]
        if std::env::var_os("POGUE_TEST_INSTALLING").is_some() {
            return true;
        }
        self.arcade.as_ref().and_then(|m| m.arcade.as_ref().ok()).and_then(|a| a.update()).is_some_and(|u| u.step == Step::Installing)
    }

    fn owner_comes(&mut self) {
        self.arcade_ui.owner = Some(Instant::now());
        self.arcade_ui.together = false;
        arcade::OWNER_HERE.store(true, Ordering::SeqCst);
        arcade::log::tell(What::OwnerIn);
    }

    fn owner_leaves(&mut self) {
        arcade::OWNER_HERE.store(false, Ordering::SeqCst);
        arcade::log::tell(What::OwnerOut);
        arcade::log::player();
        self.nearby.stale = true;
        // (the desk asks again what is here and how it is set)
        if let Some(Ok(a)) = self.arcade.as_ref().map(|m| &m.arcade) {
            a.changed();
        }
        self.arcade_ui.owner = None;
        // (what the owner changed is there at once)
        self.arcade_ui.config.forget();
        self.arcade_ui.consoles.forget();
        self.dialog = None;
        self.asks.clear();
        self.arcade_ui.search.clear();
    }

    /// What tells the owner that the rest is as visitors see it.
    fn owner_bar(&mut self, ctx: &egui::Context) {
        let mut leave = false;
        egui::TopBottomPanel::bottom("arcade-owner").frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(super::theme::BAR_PAD)).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(t!("Arcade mode is on, and you opened Pogue as its owner."));
                leave = ui.button(t!("Back to arcade mode")).clicked();
                // (the window's own buttons aren't there; the login that shows only Pogue would start it again)
                if std::env::var_os(arcade::session::INSIDE).is_none() && ui.button(t!("Close Pogue")).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
        if leave {
            self.owner_leaves();
        }
    }

    fn lock_screen(&mut self, ctx: &egui::Context, why: State, shown: &arcade::Shown) {
        let why = if test_percent().is_some() { State::Preparing } else { why };
        let status = self.arcade.as_ref().and_then(|m| m.arcade.as_ref().ok()).map(|a| a.status());
        let left = status.as_ref().map_or(0, |s| s.left_secs);
        let closes = test_closes().or_else(|| status.as_ref()?.closes_in).filter(|_| why == State::TimeUp).map(|n| util::now() + n);
        // (by whole seconds: the same moment all the time)
        if self.arcade_ui.closes.unwrap_or(0).abs_diff(closes.unwrap_or(0)) > 2 {
            self.arcade_ui.closes = closes;
        }
        let closes = closes.and(self.arcade_ui.closes);
        // (whose it is: their saves are kept by themselves, or can be)
        let customer = status.as_ref().and_then(|s| s.session.as_ref()).is_some_and(|s| s.customer.is_some());
        let percent = status.as_ref().and_then(|s| s.preparing.as_ref()).and_then(|p| p.percent).filter(|_| customer).or_else(test_percent).filter(|_| why == State::Preparing);
        let unlimited = status.as_ref().is_some_and(|s| s.unlimited);
        // (whoever has no limit has nothing that could be lost)
        let kept = || if unlimited { String::new() } else { tn!(left.div_ceil(60), "{n} minute is left and kept for you.", "{n} minutes are left and kept for you.") };
        let installing = self.arcade_installs();
        let station = self.arcade.as_ref().and_then(|m| m.arcade.as_ref().ok());
        let waiting = test_waiting().or_else(|| station?.waiting()).filter(|_| why == State::Free);
        let coming = test_coming().or_else(|| station?.contents()).filter(|c| c.done < c.of && matches!(c.step, Step::Receiving | Step::Checking | Step::Waiting | Step::Installing));
        let texts = self.arcade_config();
        let own = |name: &str| texts.text(name).map(String::from);
        let about: String = match why {
            _ if waiting.is_some() => t!("Pogue Manager adds it by itself once it is open there, and sends the games.").into(),
            State::Locked if shown.away => match status.as_ref().and_then(|s| s.accounts.as_ref()?.using.as_ref()).is_some_and(|u| u.pass_ms > 0) {
                true => t!("Your games go on. Come back with your PIN or code.").into(),
                false => t!("Your games go on, and only a tenth of the time is used. Come back with your PIN or code.").into(),
            },
            _ if installing => t!("An update is being installed. That takes a few minutes, and nobody can play until it is done.").into(),
            State::Preparing => t!("It takes a moment. Your time begins when everything is ready.").into(),
            State::TimeUp if own("time_up").is_some() => own("time_up").unwrap_or_default(),
            State::TimeUp if shown.game.is_some() => t!("Your time is over. Your game is paused, and goes on where it was if you get more time at the desk.").into(),
            State::TimeUp => default_text("time_up"),
            // (more time came after it was over: whoever has the account logs in again)
            State::Locked if status.as_ref().and_then(|s| s.accounts.as_ref()?.using.as_ref()).is_some_and(|u| u.waits) => kept(),
            State::Locked => format!("{} {}", own("locked").unwrap_or_else(|| default_text("locked")), kept()).trim_end().into(),
            State::Restarted => format!("{} {}", own("restarted").unwrap_or_else(|| default_text("restarted")), kept()).trim_end().into(),
            _ => own("free").unwrap_or_else(|| default_text("free")),
        };
        let ready = test_ready().unwrap_or_else(arcade::ready::now);
        let heading: String = match &waiting {
            Some(w) => t!("This computer waits for {name}", name = w.desk),
            None if why == State::Preparing => match arcade::shown_name() {
                Some(n) => t!("Getting ready for {name}…", name = n).into(),
                None => t!("Getting ready…").into(),
            },
            None if shown.away => t!("Taking a break").into(),
            None => own("title").unwrap_or_else(|| default_text("title")),
        };
        let paired = station.is_some_and(|s| !s.owners().is_empty()) || cfg!(debug_assertions) && std::env::var_os("POGUE_TEST_PAIRED").is_some();
        let page = Some(texts.page.clone()).filter(|p| paired && !p.is_empty());
        if self.arcade_ui.page.as_ref().map(|p| &p.0) != page.as_ref() {
            self.arcade_ui.page = page.and_then(|p| Some((p.clone(), qrcodegen::QrCode::encode_text(&p, qrcodegen::QrCodeEcc::Medium).ok()?)));
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            let r = ui.max_rect();
            let mid = r.center();
            let k = (r.height() / 800.0).clamp(0.7, 1.6);
            let code = self.which_computer(ui, &texts.called(), k);
            let side = if code > 0.0 { code + 24.0 } else { 40.0 };
            ui.painter().image(self.logo.id(), egui::Rect::from_center_size(mid - egui::vec2(0.0, 150.0 * k), Vec2::splat(110.0 * k)),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            let mut words = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(egui::pos2(r.left() + side, mid.y - 70.0 * k), r.right_bottom() - egui::vec2(side, 70.0)))
                .layout(egui::Layout::top_down(egui::Align::Center)));
            words.label(RichText::new(heading).font(FontId::new(34.0 * k, super::fonts::title_family())).color(ui.visuals().strong_text_color()));
            words.add_space(10.0 * k);
            words.label(RichText::new(about).size(super::theme::TITLE * k));
            let says_keep = paired && why == State::TimeUp && !customer && !texts.keep_not_asked;
            if let Some(until) = closes.filter(|_| shown.game.is_some() && !(says_keep && own("keep").is_none())) {
                words.add_space(6.0 * k);
                words.label(RichText::new(t!("It is kept until {time}.", time = util::time_of_day(until))).size(super::theme::TITLE * k));
            }
            let about_saves: Option<String> = match why {
                State::TimeUp if customer => Some(t!("What you saved is kept for your next visit.").into()),
                State::TimeUp if says_keep => Some(own("keep").unwrap_or_else(|| match closes {
                    Some(until) => t!("Want to keep your saves? Ask at the desk by {time}.", time = util::time_of_day(until)).into(),
                    None => default_text("keep"),
                })),
                State::Preparing if status.as_ref().and_then(|s| s.preparing.as_ref()).is_some_and(|p| p.failed == Some(NotReady::Elsewhere)) || test_elsewhere() =>
                    Some(t!("Your saves are still on their way from another computer. It goes on by itself once they are here.").into()),
                State::Free if shown.keeping => Some(t!("The last visitor's saves are being kept…").into()),
                _ => None,
            };
            if let Some(text) = about_saves {
                words.add_space(6.0 * k);
                words.label(RichText::new(text).size(super::theme::TITLE * k));
            }
            if let Some(n) = percent {
                words.add_space(24.0 * k);
                words.dim(t!("Getting your saves: {n}%", n = n));
                words.add(super::theme::progress(&words, n as f32 / 100.0).desired_width(300.0 * k));
            }
            if let Some(w) = &waiting {
                words.add_space(24.0 * k);
                words.label(RichText::new(&w.check).font(FontId::monospace(26.0 * k)).color(words.visuals().strong_text_color()));
                words.dim(t!("Pogue Manager shows the same letters and digits if it is the right one."));
            }
            if let Some(c) = &coming {
                words.add_space(24.0 * k);
                words.dim(t!("New games are coming: {n} of {all} are here", n = c.done, all = c.of));
                if let Some(title) = &c.title {
                    words.dim(title);
                }
                let part = if c.size > 0 { c.have as f32 / c.size as f32 } else { 0.0 };
                words.add(super::theme::progress(&words, part.clamp(0.0, 1.0)).desired_width(300.0 * k));
            }
            if ready.working && why == State::Free && !installing && coming.is_none() {
                words.add_space(24.0 * k);
                words.dim(t!("Getting the games ready ({i} of {n})", i = (ready.done + 1).min(ready.of), n = ready.of));
                words.add(super::theme::progress(&words, ready.done as f32 / ready.of.max(1) as f32).desired_width(300.0 * k));
            }
            if waiting.is_none() && !installing {
                self.account_buttons(&mut words, why, shown, k);
            }
            if let Some((text, _)) = &shown.message {
                words.add_space(24.0 * k);
                let most = (words.available_width() - 40.0).min(620.0 * k);
                let text = egui::WidgetText::from(RichText::new(text).size(super::theme::TITLE * k)).into_galley(&words, Some(egui::TextWrapMode::Wrap), most, egui::TextStyle::Body);
                let (rect, _) = words.allocate_exact_size(text.size() + Vec2::splat(32.0), Sense::hover());
                words.painter().rect(rect, 8.0, words.visuals().faint_bg_color, words.visuals().window_stroke, egui::StrokeKind::Inside);
                words.painter().galley(rect.min + Vec2::splat(16.0), text, words.visuals().strong_text_color());
            }
            if self.arcade.as_ref().is_some_and(|m| m.arcade.is_err()) {
                words.add_space(16.0);
                words.dim(t!("Arcade mode couldn't start. Its owner can open Pogue here and see why in Settings."));
            }
            if !installing {
                self.owner_button(ui);
            }
        });
    }

    /// This computer's name in the corner, and the code that opens it in Pogue Manager on a phone. How wide the code is.
    fn which_computer(&self, ui: &egui::Ui, name: &str, k: f32) -> f32 {
        let r = ui.max_rect();
        let mut x = r.left() + 12.0;
        let mut wide = 0.0;
        let mut lines = vec![];
        if let Some((_, code)) = &self.arcade_ui.page {
            // whole points of the screen for each module, black on white in both themes: phones want it so
            let ppp = ui.ctx().pixels_per_point();
            let one = (3.6 * k * ppp).round().max(3.0) / ppp;
            wide = one * (code.size() + 8) as f32;
            let corner = |v: f32| (v * ppp).round() / ppp;
            let card = egui::Rect::from_min_size(egui::pos2(corner(x), corner(r.bottom() - 12.0 - wide)), Vec2::splat(wide));
            ui.painter().rect_filled(card, 0.0, Color32::WHITE);
            super::mirror::unturned(ui.painter(), card, || for (i, j) in (0..code.size()).flat_map(|j| (0..code.size()).map(move |i| (i, j))).filter(|(i, j)| code.get_module(*i, *j)) {
                ui.painter().rect_filled(egui::Rect::from_min_size(card.min + egui::vec2((i + 4) as f32, (j + 4) as f32) * one, Vec2::splat(one)), 0.0, Color32::BLACK);
            });
            x += wide + 14.0;
            lines.push((t!("Opens this computer in Pogue Manager").to_string(), FontId::proportional(super::theme::NOTE), ui.visuals().text_color()));
        }
        lines.push((name.to_string(), FontId::new(super::theme::HEADING * k, super::fonts::title_family()), ui.visuals().strong_text_color()));
        let mut y = r.bottom() - 12.0;
        // (beside "For the owner…")
        let most = (r.right() - 230.0 - x).max(80.0);
        for (text, font, color) in lines {
            let mut job = egui::text::LayoutJob::single_section(text, egui::TextFormat::simple(font, color));
            job.wrap = egui::text::TextWrapping { max_width: most, max_rows: 2, break_anywhere: true, overflow_character: Some('…') };
            let g = ui.fonts(|f| f.layout_job(job));
            y -= g.size().y + 2.0;
            ui.painter().galley(egui::pos2(x, y), g, color);
        }
        wide
    }

    pub(super) fn owner_button(&mut self, ui: &mut egui::Ui) {
        let r = ui.max_rect();
        let mut foot = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(r.left_bottom() - egui::vec2(0.0, super::theme::HIGH + 14.0), r.right_bottom() - egui::vec2(14.0, 14.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Center)));
        self.owner_asks(&mut foot);
    }

    fn owner_asks(&mut self, ui: &mut egui::Ui) {
        if ui.button(t!("For the owner…")).clicked() {
            self.arcade_ui.asking = Some(String::new());
        }
    }

    fn ask_code(&mut self, ctx: &egui::Context) {
        let Some(typed) = &mut self.arcade_ui.asking else { return };
        let state = self.arcade_ui.checking.lock().unwrap().clone();
        if !arcade::code().is_set() {
            let mut close = false;
            let m = super::theme::modal(ctx, "arcade-no-code", 380.0, |ui| {
                ui.heading(t!("The owner's code"));
                ui.label(t!("This computer has no code yet. Its owner gives it one in Pogue Manager, and can then open Pogue here with it."));
                ui.add_space(8.0);
                close = ui.button(t!("Close")).clicked();
            });
            if close || m.should_close() {
                self.arcade_ui.asking = None;
            }
            return;
        }
        let (mut go, mut close) = (false, false);
        let m = super::theme::modal(ctx, "arcade-code", 380.0, |ui| {
            ui.heading(t!("The owner's code"));
            let field = ui.add_enabled(state != Checking::Busy, egui::TextEdit::singleline(typed).password(true).desired_width(f32::INFINITY).roomy());
            // (before it gets the focus again, or it never lost it)
            go = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if state != Checking::Busy && !ui.memory(|m| m.focused().is_some()) {
                field.request_focus();
            }
            if let Checking::Wrong(why) = &state {
                ui.colored_label(super::theme::red(ui), why);
            }
            super::theme::buttons(ui, |ui| {
                go |= ui.add_enabled(state != Checking::Busy && !typed.is_empty(), egui::Button::new(t!("Open Pogue"))).clicked();
                close = ui.button(t!("Cancel")).clicked();
            });
        });
        if close || m.should_close() {
            self.arcade_ui.asking = None;
            let mut c = self.arcade_ui.checking.lock().unwrap();
            if *c != Checking::Busy {
                *c = Checking::No;
            }
        } else if go && state != Checking::Busy && !typed.is_empty() {
            let (typed, to, ctx) = (std::mem::take(typed), self.arcade_ui.checking.clone(), ctx.clone());
            *to.lock().unwrap() = Checking::Busy;
            // (slow on purpose)
            std::thread::spawn(move || {
                let r = match arcade::check_code(&typed) {
                    Ok(()) => Checking::Right(Instant::now()),
                    Err(Wrong::Code) => Checking::Wrong(t!("That isn't the code.").into()),
                    Err(Wrong::Wait(secs)) => Checking::Wrong(tn!(secs, "Too many wrong codes. Try again in {n} second.", "Too many wrong codes. Try again in {n} seconds.")),
                    Err(Wrong::File(e)) => Checking::Wrong(e),
                };
                *to.lock().unwrap() = r;
                ctx.request_repaint();
            });
        }
    }

    /// The games visitors may play, by name, or those they played last first. `played`: when, in former sessions.
    fn offered(&self, played: &arcade::Played) -> Vec<App> {
        let config = self.arcade_config();
        let q = self.arcade_ui.search.to_lowercase();
        let here = self.arcade_ui.consoles.get(|| Console::ALL.map(|c| c.installed()));
        let mut all: Vec<App> = self.apps.iter()
            .filter(|a| !self.settings.hidden.contains(&a.id()) && config.offers(&a.id()))
            .filter(|a| a.other.as_ref().and_then(|g| crate::consoles::Console::of(g.source)).is_none_or(|c| here[c as usize]))
            .filter(|a| a.other.as_ref().and_then(|g| Some((crate::consoles::Console::of(g.source)?, g))).is_none_or(|(c, g)| !c.asks_first(g.native_id())))
            .filter(|a| crate::playable::why(a).is_none())
            .filter(|a| q.is_empty() || self.title_of(a).to_lowercase().contains(&q))
            .cloned().collect();
        all.sort_by_cached_key(|a| {
            let last = || self.records.get(&a.play_key()).map_or(0, |r| r.last_played).max(played.get(&a.id()).copied().unwrap_or(0));
            (std::cmp::Reverse(if self.arcade_ui.by_played { last() } else { 0 }), self.title_of(a).to_lowercase())
        });
        all
    }

    fn visitors_library(&mut self, ctx: &egui::Context, running: &[String], played: &arcade::Played) {
        let left = self.arcade.as_ref().and_then(|m| m.arcade.as_ref().ok()).map_or(Some(0), |a| Some(a.status()).filter(|s| !s.unlimited).map(|s| s.left_secs));
        egui::TopBottomPanel::top("arcade-top").frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(super::theme::BAR_PAD)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.image(egui::load::SizedTexture::new(self.logo.id(), Vec2::splat(32.0)));
                ui.add(egui::TextEdit::singleline(&mut self.arcade_ui.search).hint_text(t!("Search")).desired_width((ui.available_width() - 600.0).clamp(80.0, 320.0)).roomy());
                let mut by = self.arcade_ui.by_played;
                egui::ComboBox::from_id_salt("visitors-order").selected_text(if by { t!("Last opened") } else { t!("Name") }).width(super::theme::fits(ui, 120.0)).list(ui, |ui| {
                    ui.selectable_value(&mut by, false, t!("Name"));
                    ui.selectable_value(&mut by, true, t!("Last opened"));
                });
                self.arcade_ui.by_played = by;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(12.0);
                    let n = left.map(|l| l.div_ceil(60));
                    let text = RichText::new(match left {
                        Some(l) => super::account::time_left(l),
                        None => t!("Unlimited").into(),
                    }).size(super::theme::TITLE).strong();
                    ui.label(if n.is_some_and(|n| n <= 5) { text.color(super::theme::warn(ui)) } else { text });
                    ui.add_space(12.0);
                    if self.visitors_together() {
                        if self.nearby_button(ui).clicked() {
                            self.arcade_ui.together = true;
                        }
                        ui.add_space(12.0);
                    }
                    self.account_button(ui);
                });
            });
        });
        let busy = running.first().cloned();
        let starting = self.starting.keys().next().is_some();
        if busy.is_some() || self.arcade_ui.failed.is_some() {
            egui::TopBottomPanel::top("arcade-game").frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(egui::Margin::symmetric(14, 4))).show(ctx, |ui| {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| match (&busy, self.arcade_ui.failed.clone()) {
                    (Some(k), _) => {
                        let title = self.apps.iter().find(|a| a.play_key() == *k).map_or_else(|| k.clone(), |a| self.title_of(a));
                        ui.label(RichText::new(t!("{title} is running", title)).size(super::theme::LARGE));
                        if ui.button(t!("Back to the game")).clicked() {
                            let k = k.clone();
                            std::thread::spawn(move || play::focus(&k));
                        }
                        if ui.button(t!("Close the game")).clicked() {
                            play::stop(k);
                        }
                    }
                    (None, Some(title)) => {
                        ui.label(RichText::new(t!("{title} didn't start. Ask at the desk if you need help.", title)).size(super::theme::LARGE));
                        if ui.button(t!("OK")).clicked() {
                            self.arcade_ui.failed = None;
                        }
                    }
                    _ => {}
                });
                ui.add_space(6.0);
            });
        }
        self.together_notices(ctx, busy.is_some());
        let games = self.offered(played);
        let together = self.visitors_together();
        let (mut play, mut lobby) = (None, None);
        // (a strip of its own: no game is ever under it)
        egui::TopBottomPanel::bottom("arcade-foot").frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(super::theme::BAR_PAD)).show(ctx, |ui| {
            ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.owner_asks(ui)));
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            if games.is_empty() {
                ui.centered_and_justified(|ui| ui.label(if self.arcade_ui.search.is_empty() { t!("There are no games here yet.") } else { t!("No game has this in its name.") }));
            }
            let mut held = self.arcade_ui.scroll.begin(ui);
            let view = held.view;
            let shown = egui::ScrollArea::vertical().auto_shrink(false).vertical_scroll_offset(held.offset).show(ui, |ui| {
                self.arcade_ui.scroll.dragged(ui, &mut held);
                let size = egui::vec2(170.0, 218.0);
                let n = ((ui.available_width() + 12.0) / (size.x + 12.0)).floor().max(1.0) as usize;
                ui.spacing_mut().item_spacing = Vec2::splat(12.0);
                let lead = ui.cursor().top() - ui.min_rect().top();
                // (the card with the focus, and its place)
                let mut focused = None;
                for (r, row) in games.chunks(n).enumerate() {
                    ui.horizontal(|ui| {
                        ui.add_space(((ui.available_width() - n as f32 * (size.x + 12.0)) / 2.0).max(0.0));
                        for (i, a) in row.iter().enumerate() {
                            let card = self.visitors_card(ui, a, size, busy.is_none() && !starting);
                            if card.has_focus() {
                                focused = Some((card.id, r * n + i));
                            }
                            if together && self.can_invite(a) && super::nearby::people(ui, card.rect, &a.id()).on_hover_text(t!("Play with others nearby…")).clicked() {
                                lobby = Some(a.clone());
                            } else if card.clicked() {
                                play = Some(a.clone());
                            }
                        }
                    });
                }
                let scroll = &mut self.arcade_ui.scroll;
                if focused.is_some_and(|f| Some(f.0) != self.arcade_ui.focused) {
                    scroll.reveal(Reveal::Glide);
                }
                self.arcade_ui.focused = focused.map(|f| f.0);
                let places = Places { lead, pitch: size.y + 12.0, high: size.y, per_row: n, view, content: ui.min_rect().height(), margin: 6.0 };
                let mut hasher = DefaultHasher::new();
                games.iter().for_each(|a| a.id().hash(&mut hasher));
                scroll.arrange(places, hasher.finish(), games.len(), focused.map(|f| f.1), self.settings.reduce_motion,
                               |at| games.get(at).map(App::id).unwrap_or_default(), |id| games.iter().position(|a| a.is(id)));
                scroll.arranged(ui, &mut held);
            });
            self.arcade_ui.scroll.end(&held, shown.state.offset.y);
        });
        if let Some(a) = play {
            // (it isn't the lobby's game that starts)
            self.hub.set_ready(false);
            self.visitor_plays(&a, &[]);
        }
        if let Some(a) = lobby {
            if !self.hub.hosting().is_some_and(|h| h.app == a.id()) {
                self.arcade_ui.out = self.hub.open(&a).err();
            }
            self.arcade_ui.together = self.arcade_ui.out.is_none();
        }
        // (for pictures: the window with the others, and a lobby for this game)
        #[cfg(debug_assertions)]
        if let Some(id) = std::env::var("POGUE_TEST_TOGETHER").ok().filter(|_| self.frames > 10) {
            std::env::remove_var("POGUE_TEST_TOGETHER");
            if let Some(a) = self.apps.iter().find(|a| a.id() == id).cloned() {
                self.arcade_ui.out = self.hub.open(&a).err();
            }
            self.arcade_ui.together = true;
        }
        if self.arcade_ui.together {
            self.together_window(ctx);
        }
    }

    /// `with`: who else it is started for.
    pub(super) fn visitor_plays(&mut self, a: &App, with: &[String]) {
        self.arcade_ui.failed = None;
        // (they may have started another one meanwhile)
        if !play::all_alive().is_empty() || !self.starting.is_empty() || !arcade::is_playing() {
            return;
        }
        self.arcade_ui.together = false;
        let started = self.console_can_play(a) && play::start_with(a, true, None, with, &[]).is_ok();
        if started {
            self.starting.insert(a.play_key(), Instant::now());
        } else {
            self.arcade_ui.failed = Some(self.title_of(a));
            arcade::log::tell(What::NotStarted { game: self.title_of(a), kind: arcade::contents::kind(a) });
        }
    }

    /// Whether visitors here play together with those at the other computers in arcade mode.
    pub(super) fn visitors_together(&self) -> bool {
        self.for_visitors() && self.arcade_config().together
    }

    fn arcade_config(&self) -> Arc<arcade::Config> {
        self.arcade_ui.config.get(arcade::Config::load)
    }

    /// The invites that wait, and why a lobby is over.
    fn together_notices(&mut self, ctx: &egui::Context, playing: bool) {
        if self.arcade_ui.together || playing {
            return;
        }
        let invite = self.hub.invites().into_iter().next();
        let out = self.arcade_ui.out.clone();
        if invite.is_none() && out.is_none() {
            return;
        }
        egui::TopBottomPanel::top("arcade-together").frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(egui::Margin::symmetric(14, 4))).show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| if let Some(i) = invite {
                ui.label(RichText::new(t!("{name} invites you to play {title}", name = i.name, title = i.game.title)).size(super::theme::LARGE));
                if ui.button(t!("Show")).clicked() {
                    self.arcade_ui.together = true;
                }
                if ui.button(t!("Not now")).clicked() {
                    self.decline(&i.room);
                }
            } else if let Some(why) = out {
                ui.label(RichText::new(t!("You're not in the lobby any more: {reason}", reason = why)).size(super::theme::LARGE));
                if ui.button(t!("OK")).clicked() {
                    self.arcade_ui.out = None;
                }
            });
            ui.add_space(6.0);
        });
    }

    fn together_window(&mut self, ctx: &egui::Context) {
        self.arcade_ui.out = None;
        let mut close = false;
        let m = super::theme::modal(ctx, "arcade-together-window", 620.0, |ui| {
            close = self.together_dialog(ui);
        });
        if close || m.should_close() {
            self.arcade_ui.together = false;
            self.arcade_ui.visitor.done();
        }
    }

    fn visitors_card(&self, ui: &mut egui::Ui, a: &App, size: Vec2, free: bool) -> egui::Response {
        let (rect, r) = ui.allocate_exact_size(size, if free { Sense::click() } else { Sense::hover() });
        let title = self.title_of(a);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, free, &title));
        if !ui.is_rect_visible(rect) {
            return r;
        }
        let v = ui.visuals();
        let on = r.hovered() && free || r.has_focus();
        ui.painter().rect_filled(rect, 6.0, if on { v.widgets.hovered.weak_bg_fill } else { v.faint_bg_color });
        let tile = egui::Rect::from_min_size(rect.min + Vec2::splat(6.0), Vec2::splat(size.x - 12.0));
        self.paint_icon(ui, ui.painter(), a, tile, 4.0);
        let mut job = egui::text::LayoutJob::single_section(title, egui::TextFormat::simple(FontId::new(super::theme::CARD_NAME, super::fonts::medium_family()), v.strong_text_color()));
        job.wrap = egui::text::TextWrapping { max_width: size.x - 14.0, max_rows: 2, break_anywhere: false, overflow_character: Some('…') };
        job.halign = egui::Align::Center;
        let g = ui.fonts(|f| f.layout_job(job));
        let y = tile.bottom() + (rect.bottom() - tile.bottom() - g.size().y) / 2.0;
        ui.painter().galley(egui::pos2(rect.center().x, y), g, v.strong_text_color());
        if on {
            ui.painter().rect_stroke(rect, 6.0, egui::Stroke::new(3.0, v.strong_text_color()), egui::StrokeKind::Outside);
        }
        if !free {
            ui.painter().rect_filled(rect, 6.0, v.panel_fill.gamma_multiply(0.6));
        }
        r
    }
}

// ---------------------------------------------------------------------------------------------------------- in Settings

/// Pogue's own words on the locked screen, by `arcade::LOCK_TEXTS`.
fn default_text(name: &str) -> String {
    match name {
        "title" => t!("This computer is locked"),
        "time_up" => t!("Your time is over. You can get more at the desk."),
        "locked" => t!("It was locked from the desk."),
        "restarted" => t!("This computer was started again. Ask at the desk to go on."),
        "keep" => t!("Want to keep your saves? Ask at the desk."),
        _ => t!("Ask at the desk to play."),
    }.into()
}

/// (for pictures)
fn test_percent() -> Option<u8> {
    #[cfg(debug_assertions)]
    if let Ok(n) = std::env::var("POGUE_TEST_PERCENT") {
        return n.parse().ok();
    }
    None
}

/// (for pictures)
fn test_elsewhere() -> bool {
    cfg!(debug_assertions) && std::env::var_os("POGUE_TEST_ELSEWHERE").is_some()
}

/// (for pictures)
fn test_closes() -> Option<u64> {
    #[cfg(debug_assertions)]
    if let Ok(n) = std::env::var("POGUE_TEST_CLOSES") {
        return n.parse().ok();
    }
    None
}

/// (for pictures)
fn test_waiting() -> Option<pogue_arcade_protocol::setup::Setup> {
    #[cfg(debug_assertions)]
    if let Ok(desk) = std::env::var("POGUE_TEST_WAITING") {
        return Some(pogue_arcade_protocol::setup::Setup { desk, check: "7K2M-9QXB-04TC-HW3E".into() });
    }
    None
}
fn test_coming() -> Option<pogue_arcade_protocol::message::ContentsStatus> {
    #[cfg(debug_assertions)]
    if let Ok(title) = std::env::var("POGUE_TEST_COMING") {
        return Some(pogue_arcade_protocol::message::ContentsStatus { step: Step::Receiving, title: Some(title), have: 4, size: 10, done: 3, of: 12, ..Default::default() });
    }
    None
}

fn test_ready() -> Option<arcade::ready::Progress> {
    #[cfg(debug_assertions)]
    if std::env::var_os("POGUE_TEST_READYING").is_some() {
        return Some(arcade::ready::Progress { done: 2, of: 12, working: true, title: None, failed: Vec::new() });
    }
    None
}

fn refused(r: Refusal) -> String {
    match r {
        Refusal::NoTime => t!("There is no time left: give some first.").into(),
        Refusal::Updating => t!("An update is being installed: try it again in a few minutes.").into(),
        Refusal::NotSaved => t!("The time couldn't be saved: is the disk full?").into(),
        _ => t!("That didn't work. Try it again.").into(),
    }
}

impl Gui {
    pub(super) fn arcade_settings(&mut self, ui: &mut egui::Ui) {
        super::theme::headline(ui, t!("Arcade mode"));
        ui.label(t!("For an internet café or a club, where many people play at this computer. It is locked until you give a visitor time, and locks again when the time is over. A visitor sees the games and nothing else of Pogue, and what they save goes when their session ends. Your own saves are never touched."));
        ui.add_space(4.0);
        if let Some(said) = &self.arcade_ui.said {
            match said {
                Ok(s) => ui.label(s),
                Err(e) => ui.colored_label(super::theme::red(ui), e),
            };
        }
        if self.arcade.is_none() {
            self.arcade_turn_on(ui);
        } else {
            self.arcade_station(ui);
        }
    }

    /// Two fields for a new code, which must be alike. The code once `text` was pressed.
    fn code_fields(&mut self, ui: &mut egui::Ui, text: &str) -> Option<String> {
        let (a, b) = &mut self.arcade_ui.new_code;
        let mut pressed = false;
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(a).password(true).hint_text(t!("New code")).desired_width(150.0).roomy());
            ui.add(egui::TextEdit::singleline(b).password(true).hint_text(t!("The new code again")).desired_width(150.0).roomy());
            pressed = ui.add_enabled(a.chars().count() >= CODE_MIN && a == b, egui::Button::new(text)).clicked();
        });
        if !a.is_empty() && a.chars().count() < CODE_MIN {
            ui.dim(tn!(CODE_MIN, "A code has at least {n} character.", "A code has at least {n} characters."));
        } else if !b.is_empty() && a != b {
            ui.dim(t!("The two aren't the same."));
        }
        pressed.then(|| std::mem::take(&mut self.arcade_ui.new_code).0)
    }

    fn arcade_turn_on(&mut self, ui: &mut egui::Ui) {
        ui.dim(t!("Choose a code. With it you open the whole of Pogue while arcade mode is on. Pogue then also starts by itself when you log in to this computer."));
        let Some(code) = self.code_fields(ui, t!("Turn on arcade mode")) else { return };
        if !play::all_alive().is_empty() {
            self.arcade_ui.said = Some(Err(t!("Close your games first.").into()));
            return;
        }
        match arcade::turn_on(Some(&code)) {
            Ok(()) => {
                self.arcade_ui.said = None;
                self.arcade = Some(Mode::start(Some(self.hub.clone()), true, self.arcade_wake()));
                self.owner_comes();
            }
            Err(e) => self.arcade_ui.said = Some(Err(t!("Arcade mode couldn't be turned on: {error}", error = e))),
        }
    }

    fn arcade_station(&mut self, ui: &mut egui::Ui) {
        let station = match self.arcade.as_ref().map(|m| m.arcade.clone()) {
            Some(Ok(a)) => a,
            other => {
                let why = other.and_then(|r| r.err()).unwrap_or_default();
                ui.colored_label(super::theme::red(ui), t!("Arcade mode couldn't start, so this computer stays locked: {error}", error = why));
                if ui.button(t!("Turn off arcade mode")).clicked() {
                    self.arcade_off();
                }
                return;
            }
        };
        let s = station.status();
        let minutes = s.left_secs.div_ceil(60);
        ui.label(match s.state {
            State::Free => t!("Free, and locked").to_string(),
            State::Playing if s.unlimited => t!("A visitor is playing, without a time limit").into(),
            State::Locked | State::Restarted if s.unlimited => t!("Locked. The visitor's session has no time limit.").into(),
            State::Playing => tn!(minutes, "A visitor is playing: {n} minute left", "A visitor is playing: {n} minutes left"),
            State::Preparing => t!("Getting ready for a visitor").into(),
            State::TimeUp => match s.closes_in {
                Some(n) => t!("Locked: the visitor's time is over. The session closes by itself in {time}.", time = util::human_duration(n.max(1))).into(),
                None => t!("Locked: the visitor's time is over").into(),
            },
            State::Locked | State::Restarted => tn!(minutes, "Locked, with {n} minute left", "Locked, with {n} minutes left"),
        });
        let mut order = None;
        ui.horizontal_wrapped(|ui| {
            for n in [15u64, 30, 60] {
                // (nothing can be added to a time without a limit: it is set)
                let c = if s.unlimited { Command::SetTime { secs: n * 60 } } else { Command::AddTime { secs: n * 60 } };
                if ui.button(if s.unlimited { tn!(n, "{n} minute", "{n} minutes") } else { tn!(n, "+{n} minute", "+{n} minutes") }).clicked() {
                    order = Some(c);
                }
            }
            if !s.unlimited && ui.button(t!("Unlimited")).on_hover_text(t!("No time runs out, until you lock the computer, end the session or give a time.")).clicked() {
                order = Some(Command::AddTime { secs: pogue_arcade_protocol::message::UNLIMITED });
            }
            if s.state == State::Playing && ui.button(t!("Lock")).clicked() {
                order = Some(Command::Lock);
            }
            if matches!(s.state, State::Locked | State::Restarted) && ui.button(t!("Unlock")).clicked() {
                order = Some(Command::Unlock);
            }
            if s.session.is_some() && ui.button(t!("End the session")).on_hover_text(t!("Closes the visitor's game and deletes what they saved.")).clicked() {
                order = Some(Command::EndSession);
            }
        });
        if let Some(o) = order {
            self.arcade_ui.said = station.command(&o).err().map(|r| Err(refused(r)));
        }

        super::theme::headline(ui, t!("The control app"));
        ui.label(t!("Pogue Manager, on your own computer, shows every computer in arcade mode in your network and gives time to them. Pair it once with each."));
        ui.horizontal_wrapped(|ui| {
            ui.label(t!("This computer's name in the app"));
            let name = self.arcade_ui.name.get_or_insert_with(|| station.name());
            if ui.add(egui::TextEdit::singleline(name).desired_width(160.0).char_limit(40).roomy()).lost_focus() && !name.trim().is_empty() {
                let mut c = arcade::Config::load();
                if c.name != name.trim() {
                    c.name = name.trim().to_string();
                    let _ = c.save();
                    station.set_name(&c.name);
                }
            }
        });
        match station.pairing() {
            Pairing::Off => {
                if ui.button(t!("Pair with the control app…")).clicked() {
                    station.start_pairing();
                }
            }
            Pairing::Code { code, secs_left } => {
                ui.label(t!("Type this code in the control app:"));
                let half = code.len() / 2;
                ui.label(RichText::new(format!("{} {}", &code[..half], &code[half..])).size(super::theme::BANNER).strong());
                ui.horizontal(|ui| {
                    ui.dim(t!("Time left for this code: {time}", time = util::human_duration(secs_left.max(1))));
                    if ui.button(t!("Cancel")).clicked() {
                        station.stop_pairing();
                    }
                });
            }
            Pairing::Wait { secs } => {
                ui.label(tn!(secs, "Too many wrong codes. Try again in {n} second.", "Too many wrong codes. Try again in {n} seconds."));
            }
        }
        for o in station.owners() {
            ui.horizontal(|ui| {
                ui.label(t!("Paired with {name}", name = o.name));
                if ui.button(t!("Forget")).clicked() {
                    let _ = station.forget(&o.key);
                }
            });
        }

        super::theme::headline(ui, t!("Games for visitors"));
        let layers = arcade::layer::works();
        if let Err(e) = &layers {
            ui.dim(t!("Windows games, Store apps and some Linux games can't be shown on this computer: its system doesn't let Pogue keep apart what each visitor saves in them ({error}).", error = e));
            if arcade::layer::can_be_allowed() {
                let busy = self.arcade_ui.login.is_some_and(|id| self.jobs.list.iter().any(|j| j.id == id && matches!(j.state, crate::jobs::JobState::Queued | crate::jobs::JobState::Running)));
                if ui.add_enabled(!busy, egui::Button::new(t!("Allow it…"))).on_hover_text(t!("The system asks for an administrator's password. It then lets Pogue do this, and no other program.")).clicked() {
                    self.arcade_ui.login = Some(self.jobs.queue(t!("Allowing Windows games for visitors"), |_| arcade::layer::allow()));
                }
            }
        }
        let mut c = arcade::Config::load();
        let mut games: Vec<(String, String, Place)> = self.apps.iter().map(|a| (self.title_of(a), a.id(), arcade::place_of(&a.id()))).filter(|g| g.2 != Place::No && (g.2 != Place::Layer || layers.is_ok())).collect();
        games.sort_by_key(|g| g.0.to_lowercase());
        let asks: std::collections::HashSet<String> = self.apps.iter().filter(|a| a.other.as_ref().and_then(|g| Some((crate::consoles::Console::of(g.source)?, g))).is_some_and(|(c, g)| c.asks_first(g.native_id()))).map(|a| a.id()).collect();
        let mut changed = false;
        for (title, id, _) in games {
            let mut on = c.offers(&id);
            let waits = asks.contains(&id);
            if super::check(ui, &mut on, title).changed() {
                c.hidden.retain(|h| *h != id);
                if !on {
                    c.hidden.push(id);
                }
                changed = true;
            }
            if waits && on {
                ui.dim(t!("Start it once yourself first: Pogue asks whether you trust it."));
            }
        }
        if changed {
            self.arcade_ui.said = c.save().err().map(Err);
        }

        super::theme::headline(ui, t!("Player names"));
        let mut asked = !c.names_not_asked;
        if super::check(ui, &mut asked, t!("Ask each visitor for a name")).changed() {
            c.names_not_asked = !asked;
            self.arcade_ui.said = c.save().err().map(Err);
            arcade::log::player();
        }
        ui.dim(t!("They can take the one suggested. Games and other visitors see it, and it goes when the session ends. Your own gamertag stays as it is."));

        super::theme::headline(ui, t!("When the time is over"));
        let mut minutes = c.closes_after();
        let field = ui.horizontal_wrapped(|ui| {
            let l = ui.label(t!("Minutes until the session closes by itself"));
            ui.add(egui::DragValue::new(&mut minutes).range(0..=arcade::CLOSE_AFTER_MAX).update_while_editing(false)).labelled_by(l.id)
        }).inner;
        if field.changed() {
            c.close_after = Some(minutes);
            self.arcade_ui.said = c.save().err().map(Err);
        }
        ui.dim(if minutes == 0 {
            t!("The visitor's game stays paused until you give more time or end the session.")
        } else {
            t!("Until then their game is paused, and goes on if they get more time. After that it is closed, and what they saved is deleted. 0: never.")
        });
        let mut says = !c.keep_not_asked;
        if super::check(ui, &mut says, t!("Tell visitors that the desk can keep their saves")).changed() {
            c.keep_not_asked = !says;
            self.arcade_ui.said = c.save().err().map(Err);
        }
        ui.dim(t!("In Pogue Manager you can keep a visitor as a customer. Their saves are stored there, and are at every computer they come back to."));

        super::theme::headline(ui, t!("Playing nearby"));
        if super::check(ui, &mut c.together, t!("Visitors can play together with those at the other computers")).changed() {
            self.arcade_ui.said = c.save().err().map(Err);
        }
        ui.dim(t!("They see each other's names and what the others play, and can invite each other. Only computers in arcade mode that allow this see one another. No games are copied: the other computer needs the game too."));

        ui.add_space(8.0);
        self.lock_texts(ui);

        super::theme::headline(ui, t!("Updates"));
        ui.label(t!("In arcade mode this computer never looks for updates by itself. The control app downloads them once for every computer and installs them when nobody plays. You can still look for them here yourself, under Updates in Settings."));
        ui.label(t!("What games run on comes from there too, so that it is downloaded only once: Microsoft's runtimes, fonts, pictures and a console's own software."));
        if super::check(ui, &mut c.own_downloads, t!("Download a missing file here when the control app doesn't answer")).changed() {
            self.arcade_ui.said = c.save().err().map(Err);
        }

        super::theme::headline(ui, t!("The owner's code"));
        if let Some(code) = self.code_fields(ui, t!("Change the code")) {
            self.arcade_ui.said = Some(arcade::code().set(&code).map(|()| t!("The code is changed.").into()));
        }
        ui.add_space(8.0);
        self.arcade_login(ui);

        ui.add_space(8.0);
        let free = s.session.is_none();
        if ui.add_enabled(free, egui::Button::new(t!("Turn off arcade mode"))).on_disabled_hover_text(t!("End the session first.")).clicked() {
            self.arcade_off();
        }
    }

    fn lock_texts(&mut self, ui: &mut egui::Ui) {
        super::theme::headline(ui, t!("Texts on the locked screen"));
        ui.dim(t!("Leave one empty for Pogue's own text. You can also change them in Pogue Manager."));
        let names = [t!("Heading"), t!("When nobody plays"), t!("When the time is over"), t!("When it was locked from the desk"), t!("After a restart"), t!("About keeping saves")];
        let typed = self.arcade_ui.texts.get_or_insert_with(arcade::Config::load);
        let (mut done, mut typing) = (None, false);
        for (key, name) in arcade::LOCK_TEXTS.iter().zip(names) {
            ui.label(name);
            let text = typed.texts.entry(key.to_string()).or_default();
            let field = ui.add(egui::TextEdit::singleline(text).hint_text(default_text(key)).desired_width(f32::INFINITY).char_limit(arcade::LOCK_TEXT_MAX).roomy());
            typing |= field.has_focus();
            if field.lost_focus() {
                done = Some((*key, text.clone()));
            }
        }
        if let Some((key, text)) = done {
            // (only this one: the desk may have changed the rest meanwhile)
            let mut c = arcade::Config::load();
            c.set_text(key, &text);
            self.arcade_ui.said = c.save().err().map(Err);
        }
        if !typing {
            self.arcade_ui.texts = None;
        }
    }

    /// The login that shows nothing but Pogue.
    fn arcade_login(&mut self, ui: &mut egui::Ui) {
        use crate::arcade::session;
        super::theme::headline(ui, t!("A login that shows only Pogue"));
        ui.label(t!("On a normal desktop a visitor can still get to other programs with the keyboard. With this, the login screen has a session called Pogue Arcade, where there is only Pogue. Give visitors a separate user account, which doesn't need your password to sign in, and choose the session there."));
        let there = session::is_there();
        let Some(with) = session::compositor() else {
            ui.dim(t!("It needs KWin or Mutter, and neither is on this computer. KDE Plasma brings KWin; on GNOME, install the package called mutter."));
            return;
        };
        ui.dim(t!("It uses {program}.", program = with));
        let busy = self.arcade_ui.login.is_some_and(|id| self.jobs.list.iter().any(|j| j.id == id && matches!(j.state, crate::jobs::JobState::Queued | crate::jobs::JobState::Running)));
        if ui.add_enabled(!busy, egui::Button::new(if there { t!("Remove it from the login screen…") } else { t!("Add it to the login screen…") })).clicked() {
            let title = if there { t!("Removing the login session") } else { t!("Adding the login session") };
            self.arcade_ui.login = Some(self.jobs.queue(title, move |_| session::set(!there)));
        }
    }

    fn arcade_off(&mut self) {
        match arcade::turn_off() {
            Ok(()) => {
                self.arcade = None;
                self.arcade_ui = Default::default();
            }
            Err(e) => self.arcade_ui.said = Some(Err(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_right_code_does_not_wait_for_long() {
        let now = Checking::Right(Instant::now());
        assert_eq!((now.opens(false), now.opens(true)), (Some(true), None));
        if let Some(then) = Instant::now().checked_sub(RIGHT_WAITS + Duration::from_secs(1)) {
            let old = Checking::Right(then);
            assert_eq!((old.opens(false), old.opens(true)), (Some(false), Some(false)));
        }
        assert_eq!((Checking::No.opens(false), Checking::Busy.opens(false)), (None, None));
    }

    #[test]
    fn what_was_read_is_kept_a_moment() {
        let kept = Kept::<u32>::default();
        assert_eq!((*kept.get(|| 1), *kept.get(|| 2)), (1, 1));
        kept.forget();
        assert_eq!(*kept.get(|| 3), 3);
    }
}
