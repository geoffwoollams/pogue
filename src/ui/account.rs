//! What visitors do by themselves in arcade mode: log in with an account or a code, make an account, take a break, and "My
//! account" with their name, their language and the time they have. The owner's desk has the accounts and says yes or no.
use super::fonts::Weight;
use super::theme::Roomy;
use super::{Dim, Gui};
use crate::{arcade, util};
use eframe::egui::{self, RichText, Vec2};
use pogue_arcade_protocol::message::{Said, Secret, State, Wish};
use pogue_arcade_protocol::station::Resumed;
use std::sync::mpsc::{channel, Receiver};

/// The longest login, PIN and code.
const LOGIN_MOST: usize = 100;
const PIN_MOST: usize = 12;
const CODE_MOST: usize = 40;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Ask {
    LogIn,
    Code,
    Join,
    /// They were on a break.
    Back,
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Name,
    Login,
    Pin,
    Code,
}

#[derive(Default)]
pub struct AccountUi {
    /// The window that is open on the locked screen.
    ask: Option<Ask>,
    /// "My account" is open.
    window: bool,
    name: String,
    login: String,
    pin: String,
    code: String,
    /// Where the letters on the screen go.
    at: Option<Field>,
    /// The desk is asked, and this is the question.
    asked: Option<String>,
    /// The PIN of someone who comes back is looked at; true: to log off then.
    back: Option<(Receiver<Resumed>, bool)>,
    said: Option<Result<String, String>>,
    /// They are asked whether they mean it.
    leaving: bool,
}

impl AccountUi {
    /// Nothing that was typed stays.
    fn clear(&mut self) {
        *self = AccountUi::default();
    }
    pub(super) fn is_open(&self) -> bool {
        self.ask.is_some() || self.window
    }
    /// Their session began: the window they logged in with is gone.
    pub(super) fn plays(&mut self) {
        if self.ask.is_some() && !self.window {
            self.clear();
        }
    }
}

fn no(s: &Said) -> String {
    match s {
        Said::Wrong => t!("That isn't right. Look at what you typed, and try again.").into(),
        Said::Wait { secs } if *secs > 90 => tn!(secs.div_ceil(60), "Too many tries. Try again in {n} minute, or ask at the desk.", "Too many tries. Try again in {n} minutes, or ask at the desk."),
        Said::Wait { secs } => tn!(*secs, "Too many tries. Try again in {n} second.", "Too many tries. Try again in {n} seconds."),
        Said::NoCredit => t!("There is no time left on it. You can get more at the desk.").into(),
        Said::IsAt { station } => t!("You are logged in at {computer}. Log off there first.", computer = station),
        Said::Elsewhere => t!("You may still be logged in at another computer, and it can't be reached. Ask at the desk.").into(),
        Said::NeedsAccount => t!("This code is for people with an account: log in first, then use it under “My account”.").into(),
        Said::UsedBefore => t!("You have used this code before.").into(),
        Said::BadLogin => t!("Choose another email address or username: this one is taken or can't be used.").into(),
        Said::BadPin => t!("A PIN has 4 to 12 digits.").into(),
        Said::NotAllowed => t!("You can't do that here. Ask at the desk.").into(),
        Said::Busy => t!("This computer isn't free just now.").into(),
        _ => t!("It didn't work. Try again, or ask at the desk.").into(),
    }
}

/// "2 h 5 min", or in days when it is whole ones, as the desk has it.
fn span(secs: u64) -> String {
    let m = secs.div_ceil(60);
    if m > 0 && m % 1440 == 0 { tn!(m / 1440, "{n} day", "{n} days") } else if m >= 60 { t!("{h} h {m} min", h = m / 60, m = m % 60) } else { t!("{m} min", m) }
}

/// What the bar over the games says: minutes, and from two hours on the same as the account's window.
pub(super) fn time_left(secs: u64) -> String {
    let n = secs.div_ceil(60);
    if n >= 120 { t!("Time left: {time}", time = span(secs)) } else { tn!(n, "{n} minute left", "{n} minutes left") }
}

/// Scrolls what is higher than this, and until then is as high as what is in it now (a window remembers how high it was).
fn grows(most: f32) -> egui::ScrollArea {
    egui::ScrollArea::vertical().drag_to_scroll(false).max_height(most).min_scrolled_height(most)
}

impl Gui {
    pub(super) fn station(&self) -> Option<std::sync::Arc<pogue_arcade_protocol::station::Arcade>> {
        self.arcade.as_ref()?.arcade.as_ref().ok().cloned()
    }

    /// The buttons on the locked screen. `k`: how large everything is there.
    pub(super) fn account_buttons(&mut self, ui: &mut egui::Ui, why: State, shown: &arcade::Shown, k: f32) {
        let Some(a) = self.station() else { return };
        let rules = a.logins();
        let account = a.account();
        let button = |ui: &mut egui::Ui, text: &str| ui.add(egui::Button::new(RichText::new(text).size(17.0 * k).bold()).min_size(Vec2::new(200.0 * k, 42.0 * k)));
        let mut open = None;
        let none = self.arcade_ui.account.ask.is_none() && !self.arcade_ui.asks_owner();
        let first = |ui: &egui::Ui, r: &egui::Response| if none && ui.memory(|m| m.focused().is_none()) {
            r.request_focus();
        };
        if let Some((its, using)) = account.filter(|(_, u)| shown.away || why == State::Restarted || why == State::Locked && u.waits) {
            ui.add_space(20.0 * k);
            // (whoever plays on a code has nothing else to log in with; one that many have says nothing of who it is)
            if its.no_break {
                return;
            }
            let code = its.login.is_empty();
            let b = button(ui, if using.paused { t!("I'm back") } else if code { t!("I have a code") } else { t!("Log in") });
            first(ui, &b);
            if b.clicked() {
                open = Some(if using.paused { Ask::Back } else if code { Ask::Code } else { Ask::LogIn });
            }
        } else if let (State::Free, Some((rules, there))) = (why, rules.filter(|r| r.0.log_in)) {
            ui.add_space(20.0 * k);
            if !there {
                ui.dim(t!("Logging in isn't possible just now: the desk can't be reached."));
                return;
            }
            let all: Vec<(Ask, &str)> = [(Ask::LogIn, t!("Log in")), (Ask::Code, t!("I have a code")), (Ask::Join, t!("Create an account"))].into_iter().filter(|b| b.0 != Ask::Join || rules.join).collect();
            // (one below the other where they don't fit)
            if ui.available_width() > all.len() as f32 * 230.0 * k {
                ui.horizontal(|ui| {
                    ui.add_space(((ui.available_width() - all.len() as f32 * (200.0 * k + ui.spacing().item_spacing.x)) / 2.0).max(0.0));
                    for (what, text) in &all {
                        let b = button(ui, text);
                        if *what == Ask::LogIn {
                            first(ui, &b);
                        }
                        if b.clicked() {
                            open = Some(*what);
                        }
                    }
                });
            } else {
                for (what, text) in &all {
                    if button(ui, text).clicked() {
                        open = Some(*what);
                    }
                }
            }
        } else {
            // (what was asked for can't be any more: somebody else was let in, or the time is over)
            if self.arcade_ui.account.ask.is_some() && why != State::Preparing {
                self.arcade_ui.account.clear();
            }
            return;
        }
        if let Some(what) = open {
            self.arcade_ui.account.clear();
            self.arcade_ui.account.ask = Some(what);
        }
    }

    /// What the desk said, or the PIN of whoever comes back.
    fn hear_desk(&mut self) {
        let Some(a) = self.station() else { return };
        let ui = &mut self.arcade_ui.account;
        if let Some(said) = ui.asked.as_ref().and_then(|id| a.said(id)) {
            ui.asked = None;
            ui.pin.clear();
            match said {
                Said::Done if ui.ask == Some(Ask::Join) => {
                    let window = ui.window;
                    ui.clear();
                    // (with nothing on it yet nobody can play: they are told)
                    (ui.window, ui.said) = (window, Some(Ok(t!("Your account is made. Time for it is sold at the desk.").into())));
                    ui.ask = (!window).then_some(Ask::LogIn);
                }
                Said::Done => {
                    let window = ui.window;
                    ui.clear();
                    ui.window = window;
                }
                Said::Added { secs } => {
                    ui.code.clear();
                    ui.said = Some(Ok(if secs > 0 { t!("Added: {time}", time = span(secs)) } else { t!("It is added to your account.").into() }));
                }
                s => ui.said = Some(Err(no(&s))),
            }
        }
        if let Some((r, off)) = ui.back.as_ref().and_then(|(r, off)| Some((r.try_recv().ok()?, *off))) {
            (ui.back, ui.said) = (None, None);
            ui.pin.clear();
            match r {
                Resumed::Yes => {
                    ui.clear();
                    if off {
                        let _ = a.log_off();
                    }
                }
                Resumed::Wrong => ui.said = Some(Err(no(&Said::Wrong))),
                Resumed::Wait(secs) => ui.said = Some(Err(no(&Said::Wait { secs }))),
                // (Pogue was started again meanwhile, and knows the PIN no more)
                Resumed::LogIn => ui.ask = Some(if a.account().is_some_and(|a| a.0.login.is_empty()) { Ask::Code } else { Ask::LogIn }),
            }
        }
    }

    /// A line to type in. True: Enter was pressed in it.
    fn account_field(&mut self, ui: &mut egui::Ui, f: Field, label: &str, first: bool) -> bool {
        let busy = self.arcade_ui.account.asked.is_some() || self.arcade_ui.account.back.is_some();
        let a = &mut self.arcade_ui.account;
        let (text, most) = match f {
            Field::Name => (&mut a.name, util::GAMERTAG_MAX),
            Field::Login => (&mut a.login, LOGIN_MOST),
            Field::Pin => (&mut a.pin, PIN_MOST),
            Field::Code => (&mut a.code, CODE_MOST),
        };
        let l = ui.label(label);
        let wide = ui.available_width() - 12.0;
        let field = ui.add_enabled(!busy, egui::TextEdit::singleline(text).id(egui::Id::new(("account-field", f as u8))).password(f == Field::Pin).desired_width(wide).char_limit(most).roomy()).labelled_by(l.id);
        super::text_nav(ui, &field, text);
        if f == Field::Pin && field.changed() {
            text.retain(|c| c.is_ascii_digit());
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if field.has_focus() {
            a.at = Some(f);
        }
        if first && a.at.is_none() && !busy {
            field.request_focus();
            a.at = Some(f);
        }
        ui.add_space(4.0);
        enter
    }

    /// Letters to press for the field that was chosen last; digits alone for a PIN.
    fn account_letters(&mut self, ui: &mut egui::Ui) {
        let a = &mut self.arcade_ui.account;
        let Some(f) = a.at else { return };
        let (text, most) = match f {
            Field::Name => (&mut a.name, util::GAMERTAG_MAX),
            Field::Login => (&mut a.login, LOGIN_MOST),
            Field::Pin => (&mut a.pin, PIN_MOST),
            Field::Code => (&mut a.code, CODE_MOST),
        };
        let rows: &[&str] = match f {
            Field::Pin => &["123", "456", "789", "0"],
            _ => &["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm", "@.-_+"],
        };
        let side = ((ui.available_width() - 60.0) / 10.0).clamp(24.0, 44.0);
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing = Vec2::splat(6.0);
        for row in rows {
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - row.len() as f32 * (side + 6.0)) / 2.0).max(0.0));
                // (a keyboard goes from left to right in Arabic too)
                let keys: Vec<char> = if super::mirror::on() { row.chars().rev().collect() } else { row.chars().collect() };
                for c in keys {
                    if ui.add(egui::Button::new(RichText::new(c.to_string()).size(17.0)).min_size(Vec2::new(side, side.min(40.0)))).clicked() && text.chars().count() < most {
                        text.push(c);
                    }
                }
            });
        }
        ui.vertical_centered(|ui| if ui.add(egui::Button::new(t!("Backspace")).min_size(Vec2::new(130.0, side.min(40.0)))).clicked() {
            text.pop();
        });
    }

    fn account_said(&self, ui: &mut egui::Ui) {
        match &self.arcade_ui.account.said {
            Some(Ok(text)) => { ui.colored_label(super::theme::ok(ui), text); }
            Some(Err(text)) => { ui.colored_label(super::theme::red(ui), text); }
            None => {}
        }
    }

    fn ask_desk(&mut self, what: Wish) {
        let asked = self.station().and_then(|a| a.ask_desk(what));
        let a = &mut self.arcade_ui.account;
        a.said = asked.is_none().then(|| Err(no(&Said::Failed)));
        a.asked = asked;
    }

    fn secrets(&self) -> (Secret, Secret, Option<Secret>) {
        let a = &self.arcade_ui.account;
        (Secret(a.login.trim().into()), Secret(a.pin.clone()), Some(a.code.trim()).filter(|c| !c.is_empty()).map(|c| Secret(c.into())))
    }

    /// The window in which they log in, on the locked screen.
    pub(super) fn account_asks(&mut self, ctx: &egui::Context) {
        self.hear_desk();
        let Some(what) = self.arcade_ui.account.ask.filter(|_| !self.arcade_ui.account.window) else { return };
        let letters = self.letters_wanted(ctx);
        let busy = self.arcade_ui.account.asked.is_some() || self.arcade_ui.account.back.is_some();
        let join = self.station().and_then(|a| a.logins()).is_some_and(|r| r.0.join);
        let (mut go, mut close, mut off) = (false, false, false);
        let code_login = self.station().and_then(|a| a.account()).is_some_and(|a| a.0.login.is_empty());
        let m = egui::Modal::new(egui::Id::new("account-asks")).frame(egui::Frame::popup(&ctx.style()).inner_margin(egui::Margin::symmetric(18, 14))).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 60.0).min(460.0));
            grows(ctx.screen_rect().height() - 60.0).show(ui, |ui| super::in_view(ui, |ui| {
                ui.heading(match what {
                    Ask::LogIn => t!("Log in"),
                    Ask::Code => t!("Play with a code"),
                    Ask::Join => t!("Create an account"),
                    Ask::Back => t!("Welcome back"),
                });
                ui.add_space(4.0);
                match what {
                    Ask::LogIn => {
                        go |= self.account_field(ui, Field::Login, t!("Email address or username"), true);
                        go |= self.account_field(ui, Field::Pin, "PIN", false); // not translated: the same everywhere
                    }
                    Ask::Code => go |= self.account_field(ui, Field::Code, t!("Code"), true),
                    Ask::Join => self.join_fields(ui, &mut go),
                    Ask::Back if code_login => go |= self.account_field(ui, Field::Code, t!("Type your code to go on."), true),
                    Ask::Back => go |= self.account_field(ui, Field::Pin, t!("Type your PIN to go on."), true),
                }
                self.account_said(ui);
                if letters && !busy {
                    self.account_letters(ui);
                }
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let a = &self.arcade_ui.account;
                    let filled = match what {
                        Ask::LogIn => !a.login.trim().is_empty() && !a.pin.is_empty(),
                        Ask::Join => !a.login.trim().is_empty() && a.pin.len() >= 4,
                        Ask::Code => !a.code.trim().is_empty(),
                        Ask::Back => !(if code_login { a.code.trim() } else { a.pin.as_str() }).is_empty(),
                    };
                    let text = match what {
                        Ask::LogIn => t!("Log in"),
                        Ask::Code => t!("Play"),
                        Ask::Join => t!("Create the account"),
                        Ask::Back => t!("Go on"),
                    };
                    go |= ui.add_enabled(filled && !busy, egui::Button::new(RichText::new(text).bold()).min_size(Vec2::new(120.0, 34.0))).clicked();
                    go &= filled && !busy;
                    if what == Ask::Back {
                        off = ui.add_enabled(filled && !busy, egui::Button::new(t!("Log off")).min_size(Vec2::new(90.0, 34.0))).on_hover_text(t!("Closes your games. What you haven't saved in them is lost.")).clicked();
                    }
                    if what == Ask::LogIn && join && ui.add_enabled(!busy, egui::Button::new(t!("Create an account")).min_size(Vec2::new(90.0, 34.0))).clicked() {
                        self.arcade_ui.account.clear();
                        self.arcade_ui.account.ask = Some(Ask::Join);
                    }
                    close = ui.add(egui::Button::new(t!("Cancel")).min_size(Vec2::new(90.0, 34.0))).clicked();
                    if busy {
                        super::shade::turning(ui, None);
                    }
                });
            }));
        });
        if close || m.should_close() {
            if let Some(a) = self.station() {
                a.ask_no_more();
            }
            return self.arcade_ui.account.clear();
        }
        if go || off {
            let (login, pin, code) = self.secrets();
            match what {
                Ask::LogIn => self.ask_desk(Wish::LogIn { login, pin, code: None }),
                Ask::Code => self.ask_desk(Wish::Code { code: code.unwrap_or(Secret(String::new())) }),
                Ask::Join => self.ask_join(),
                Ask::Back => {
                    let Some(a) = self.station() else { return };
                    let (tx, rx) = channel();
                    let (typed, ctx) = (if code_login { code.unwrap_or(Secret(String::new())) } else { pin }, ctx.clone());
                    self.arcade_ui.account.back = Some((rx, off));
                    // (slow on purpose)
                    std::thread::spawn(move || {
                        let _ = tx.send(a.resume(&typed.0));
                        ctx.request_repaint();
                    });
                }
            }
        }
    }

    fn join_fields(&mut self, ui: &mut egui::Ui, go: &mut bool) {
        ui.label(t!("What you save is kept for your next visit, and so are your name and your language."));
        ui.add_space(4.0);
        *go |= self.account_field(ui, Field::Name, t!("Your player name"), true);
        *go |= self.account_field(ui, Field::Login, t!("Email address or username"), false);
        *go |= self.account_field(ui, Field::Pin, t!("Choose a PIN: 4 to 12 digits"), false);
        *go |= self.account_field(ui, Field::Code, t!("Code, if you have one"), false);
    }
    fn ask_join(&mut self) {
        let (login, pin, code) = self.secrets();
        let name = self.arcade_ui.account.name.trim().to_string();
        self.ask_desk(Wish::Join { name, login, pin, code });
    }

    /// Opens "My account", in the top bar.
    pub(super) fn account_button(&mut self, ui: &mut egui::Ui) {
        let name = crate::net::lobby::player_name(&self.settings);
        let text = if ui.available_width() > 330.0 { t!("My account: {name}", name) } else { name };
        if ui.add(egui::Button::new(RichText::new(text).size(15.0)).truncate()).on_hover_text(t!("Your name, your language and your time")).clicked() {
            self.arcade_ui.account.clear();
            self.arcade_ui.account.window = true;
        }
    }

    pub(super) fn account_window(&mut self, ctx: &egui::Context) {
        #[cfg(debug_assertions)]
        if std::env::var_os("POGUE_TEST_ACCOUNT").is_some() && self.frames > 10 {
            std::env::remove_var("POGUE_TEST_ACCOUNT");
            self.arcade_ui.account.window = true;
        }
        if !self.arcade_ui.account.window {
            return;
        }
        self.hear_desk();
        let Some(a) = self.station() else { return };
        let (mut close, mut go) = (false, false);
        let m = egui::Modal::new(egui::Id::new("my-account")).frame(egui::Frame::popup(&ctx.style()).inner_margin(egui::Margin::symmetric(18, 14))).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 60.0).min(540.0));
            grows(ctx.screen_rect().height() - 110.0).show(ui, |ui| super::in_view(ui, |ui| {
                ui.heading(t!("My account"));
                ui.add_space(4.0);
                self.my_time(ui, &a);
                ui.add_space(6.0);
                ui.separator();
                if self.arcade_ui.account.ask == Some(Ask::Join) {
                    self.join_fields(ui, &mut go);
                } else {
                    self.visitors_name(ui);
                    ui.add_space(8.0);
                    self.visitors_language(ui);
                    ui.add_space(6.0);
                    ui.separator();
                    self.my_code(ui, &a, &mut go);
                }
                self.account_said(ui);
                if self.arcade_ui.account.at.is_some() && self.letters_wanted(ui.ctx()) {
                    self.account_letters(ui);
                }
            }));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if self.arcade_ui.account.ask == Some(Ask::Join) {
                    let a = &self.arcade_ui.account;
                    let filled = !a.login.trim().is_empty() && a.pin.len() >= 4 && a.asked.is_none();
                    go |= ui.add_enabled(filled, egui::Button::new(RichText::new(t!("Create the account")).bold())).clicked();
                    go &= filled;
                    if ui.button(t!("Cancel")).clicked() {
                        self.arcade_ui.account.clear();
                        self.arcade_ui.account.window = true;
                    }
                } else {
                    close = ui.button(t!("Close")).clicked();
                }
                if self.arcade_ui.account.asked.is_some() {
                    super::shade::turning(ui, None);
                }
            });
        });
        if go && self.arcade_ui.account.asked.is_none() {
            if self.arcade_ui.account.ask == Some(Ask::Join) {
                self.ask_join();
            } else if let (_, _, Some(code)) = self.secrets() {
                self.ask_desk(Wish::Code { code });
            }
        }
        if close || m.should_close() {
            a.ask_no_more();
            self.arcade_ui.account.clear();
            self.arcade_ui.visitor.done();
        }
    }

    /// Whose time it is, how much there is, and how to stop using it.
    fn my_time(&mut self, ui: &mut egui::Ui, a: &pogue_arcade_protocol::station::Arcade) {
        let status = a.status();
        let account = a.account();
        let left = if status.unlimited { t!("No time limit").to_string() } else { t!("Time left: {time}", time = span(status.left_secs)) };
        ui.label(RichText::new(left).size(20.0).strong());
        let Some((shown, _)) = account else {
            let customer = status.session.as_ref().is_some_and(|s| s.customer.is_some());
            ui.label(if customer { t!("What you save is kept for your next visit.") } else { t!("You play without an account: what you save goes when your session ends.") });
            return;
        };
        ui.label(if shown.login.is_empty() { t!("You play with a code.").to_string() } else { t!("Logged in as {login}", login = shown.login) });
        if shown.pass_ends > 0 {
            ui.label(t!("Your pass runs until {time}", time = util::date_and_time(shown.pass_ends)));
        }
        if shown.expires > 0 {
            ui.dim(t!("Some of your time expires on {time}", time = util::date_and_time(shown.expires)));
        }
        if shown.places > 1 {
            ui.dim(tn!(shown.places as u64, "You are logged in at {n} computer: your time runs that many times as fast.", "You are logged in at {n} computers at once: your time runs that many times as fast."));
        }
        ui.add_space(6.0);
        if self.arcade_ui.account.leaving {
            ui.label(if self.running.is_empty() { t!("Log off now? The time you haven't used stays yours.") } else { t!("Log off now? Your game is closed, and what you haven't saved in it is lost. The time you haven't used stays yours.") });
            ui.horizontal(|ui| {
                if ui.button(RichText::new(t!("Log off")).bold()).clicked() {
                    self.arcade_ui.account.clear();
                    if a.log_off().is_err() {
                        (self.arcade_ui.account.window, self.arcade_ui.account.said) = (true, Some(Err(no(&Said::Failed))));
                    }
                }
                if ui.button(t!("Cancel")).clicked() {
                    self.arcade_ui.account.leaving = false;
                }
            });
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add(egui::Button::new(RichText::new(t!("Log off")).bold()).min_size(Vec2::new(110.0, 34.0))).on_hover_text(t!("Your time stops, and what you haven't used stays yours.")).clicked() {
                self.arcade_ui.account.leaving = true;
            }
            let hint = if shown.pass_ends > 0 { t!("Locks this computer until you type your PIN or code again. Your games go on.") } else { t!("Locks this computer until you type your PIN or code again. Your games go on, and only a tenth of the time is used.") };
            // (nobody could tell them from others who know the same code)
            if shown.no_break {
                return;
            }
            if ui.add(egui::Button::new(t!("Take a break")).min_size(Vec2::new(110.0, 34.0))).on_hover_text(hint).clicked() {
                self.arcade_ui.account.clear();
                if a.pause().is_err() {
                    (self.arcade_ui.account.window, self.arcade_ui.account.said) = (true, Some(Err(no(&Said::Failed))));
                }
            }
        });
    }

    /// More time from a code, or an account for those who have none.
    fn my_code(&mut self, ui: &mut egui::Ui, a: &pogue_arcade_protocol::station::Arcade, go: &mut bool) {
        let there = a.logins().filter(|r| r.0.log_in);
        if a.account().is_some() {
            if there.is_some_and(|r| r.1) {
                *go |= self.account_field(ui, Field::Code, t!("Do you have a code for more time?"), false);
                let some = !self.arcade_ui.account.code.trim().is_empty() && self.arcade_ui.account.asked.is_none();
                *go |= ui.add_enabled(some, egui::Button::new(t!("Use the code"))).clicked();
            } else {
                ui.dim(t!("More time is sold at the desk."));
            }
            return;
        }
        let customer = a.status().session.is_some_and(|s| s.customer.is_some());
        if !customer && there.is_some_and(|r| r.0.join && r.1) {
            ui.label(t!("With an account your saves, your name and your language are there on your next visit."));
            if ui.button(t!("Create an account")).clicked() {
                self.arcade_ui.account.clear();
                (self.arcade_ui.account.window, self.arcade_ui.account.ask) = (true, Some(Ask::Join));
            }
        } else if !customer {
            ui.dim(t!("Ask at the desk for an account: your saves are then there on your next visit."));
        }
    }

    /// The one setting that is a visitor's. The computer's own comes back when they are gone.
    fn visitors_language(&mut self, ui: &mut egui::Ui) {
        ui.label(t!("Language"));
        let shown = |l: &crate::i18n::Language| if l.code == "en" { l.name.to_string() } else { format!("{} ({})", l.name, l.english) };
        let now = crate::i18n::current();
        let mut code = now.code;
        egui::ComboBox::from_id_salt("visitors-language").selected_text(shown(now)).width(280.0).show_ui(ui, |ui| {
            for l in crate::i18n::LANGUAGES {
                ui.selectable_value(&mut code, l.code, shown(l));
            }
        });
        if code != now.code {
            arcade::speak(code);
        }
        if !self.running.is_empty() {
            ui.dim(t!("Games you have open get the new language at their next start."));
        }
    }

    /// Everything in the language of the visitor, or the computer's own again.
    pub(super) fn speak_theirs(&self, ctx: &egui::Context) {
        let want = arcade::language_or(self.settings.language.as_deref());
        if self.arcade_ui.spoken.lock().map(|mut s| std::mem::replace(&mut *s, Some(want.clone())) != Some(want.clone())).unwrap_or(false) {
            crate::i18n::set(want.as_deref());
            super::fonts::language_changed(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_the_time_left_is_said() {
        for (secs, says) in [(0, "0 minutes left"), (60, "1 minute left"), (90 * 60, "90 minutes left"), (119 * 60, "119 minutes left"),
                             (119 * 60 + 1, "Time left: 2 h 0 min"), (150 * 60, "Time left: 2 h 30 min"), (86_400, "Time left: 1 day"),
                             (10_170 * 60, "Time left: 169 h 30 min"), (7 * 86_400, "Time left: 7 days"), (7 * 86_400 - 60, "Time left: 167 h 59 min")] {
            assert_eq!(time_left(secs), says);
        }
    }
}
