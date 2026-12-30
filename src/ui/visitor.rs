//! A visitor's name in arcade mode: the question when their session begins, and changing it later. With a controller or a
//! finger there are letters on the screen to type it with.
use super::fonts::Weight;
use super::theme::Roomy;
use super::{Dim, Gui};
use crate::{arcade, util};
use eframe::egui::{self, FontId, Key, RichText, Vec2};
use std::time::{Duration, Instant};

/// The question goes by itself after so long, with what is typed then.
const ASKED_FOR: Duration = Duration::from_secs(60);
fn asked_for() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(n) = std::env::var("POGUE_TEST_ASKED_FOR").ok().and_then(|n| n.parse().ok()) {
        return Duration::from_secs(n);
    }
    ASKED_FOR
}

#[derive(Default)]
pub struct VisitorUi {
    /// The name as it is typed; None: nothing was changed.
    typed: Option<String>,
    /// Since when they are asked. Their time doesn't run meanwhile.
    asked: Option<Instant>,
    /// They change their name in a window of its own.
    window: bool,
    /// The letters on the screen.
    letters: bool,
    /// When the controller was last used, as this has seen it.
    pad: Option<Instant>,
    /// What became of the name, when it isn't as typed.
    became: Option<String>,
}

impl VisitorUi {
    pub fn typed(&self) -> Option<String> {
        self.typed.clone()
    }
    pub fn locked(&mut self) {
        (self.asked, self.window) = (None, false);
    }
    pub fn done(&mut self) {
        (self.typed, self.window, self.became) = (None, false, None);
    }
}

fn rows() -> [&'static str; 4] {
    match crate::i18n::current().code {
        "ru" => ["1234567890", "йцукенгшщзхъ", "фывапролджэё", "ячсмитьбю"],
        "uk" => ["1234567890", "йцукенгшщзхї", "фівапролджєґ", "ячсмитьбю"],
        _ => ["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm"],
    }
}

impl Gui {
    /// Whether they use a controller or a finger, and so need letters on the screen.
    pub(super) fn letters_wanted(&mut self, ctx: &egui::Context) -> bool {
        let v = &mut self.arcade_ui.visitor;
        if self.pad_last != v.pad {
            v.pad = self.pad_last;
            v.letters |= self.pad_last.is_some_and(|t| t.elapsed() < Duration::from_secs(1));
        }
        let (finger, keyboard) = ctx.input(|i| (i.any_touches(), i.events.iter().any(|e| matches!(e, egui::Event::Text(_)))));
        if finger {
            v.letters = true;
        } else if keyboard {
            v.letters = false;
        }
        // (for pictures and tests: a controller is used)
        #[cfg(debug_assertions)]
        if std::env::var_os("POGUE_TEST_LETTERS").is_some() {
            v.letters = true;
        }
        v.letters
    }

    /// True: it was entered.
    fn name_field(&mut self, ui: &mut egui::Ui, now: &str) -> bool {
        let v = &mut self.arcade_ui.visitor;
        let mut text = v.typed.clone().unwrap_or_else(|| now.to_string());
        let id = egui::Id::new("visitor-name");
        // typing without choosing the field first: a new name
        let fresh: String = if ui.memory(|m| m.focused()) == Some(id) { String::new() } else {
            ui.input(|i| i.events.iter().filter_map(|e| match e { egui::Event::Text(t) => Some(t.as_str()), _ => None }).collect::<String>()).trim_start().to_string()
        };
        if !fresh.is_empty() {
            text = fresh;
            v.typed = Some(text.clone());
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(text.chars().count()))));
            state.store(ui.ctx(), id);
            ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
            ui.memory_mut(|m| m.request_focus(id));
        }
        let field = ui.add(egui::TextEdit::singleline(&mut text).id(id).desired_width(280.0).char_limit(util::GAMERTAG_MAX).roomy());
        super::text_nav(ui, &field, &text);
        if field.changed() {
            v.typed = Some(text.clone());
        }
        field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
    }

    /// What the name will be, when it isn't what stands there.
    fn name_known(&mut self, ui: &mut egui::Ui, now: &str) {
        let taken = self.hub.names();
        if let Some(t) = self.arcade_ui.visitor.typed.clone().filter(|t| t.trim() != now && !t.trim().is_empty()) {
            let n = arcade::name_from(&t, &taken);
            if n.name != t.trim() {
                ui.dim(t!("You will be called {name}.", name = n.name));
            }
            if n.in_games != n.name {
                ui.dim(t!("Games can't show every letter or sign. They call you {name}.", name = n.in_games));
            }
        }
    }

    /// Letters to press. They follow on what is typed; the first one takes the place of the name suggested.
    fn letters(&mut self, ui: &mut egui::Ui, wide: f32) {
        let v = &mut self.arcade_ui.visitor;
        let side = ((wide - 11.0 * 6.0) / 12.0).clamp(24.0, 44.0);
        let key = Vec2::new(side, side.min(40.0));
        let so_far = v.typed.clone().unwrap_or_default();
        let large = so_far.is_empty() || so_far.ends_with(' ');
        let mut press = None;
        // (close together, and only they)
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
            ui.spacing_mut().button_padding = Vec2::splat(2.0);
            for row in rows() {
                let n = row.chars().count() as f32;
                ui.horizontal(|ui| {
                    ui.add_space(((ui.available_width() - n * (side + 6.0)) / 2.0).max(0.0));
                    // (a keyboard goes from left to right in Arabic too)
                    let keys: Vec<char> = if super::mirror::on() { row.chars().rev().collect() } else { row.chars().collect() };
                    for c in keys {
                        let c = if large { c.to_uppercase().next().unwrap_or(c) } else { c };
                        if ui.add(egui::Button::new(RichText::new(c.to_string()).size(super::theme::SUBTITLE)).min_size(key)).clicked() {
                            press = Some(c);
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - 280.0) / 2.0).max(0.0));
                if ui.add(egui::Button::new(t!("Space")).min_size(Vec2::new(130.0, key.y))).clicked() {
                    press = Some(' ');
                }
                if ui.add(egui::Button::new(t!("Backspace")).min_size(Vec2::new(130.0, key.y))).clicked() {
                    let mut t = v.typed.take().unwrap_or_default();
                    t.pop();
                    v.typed = Some(t);
                }
            });
        });
        if let Some(c) = press {
            let mut t = so_far;
            if t.chars().count() < util::GAMERTAG_MAX && (c != ' ' || !large) {
                t.push(c);
            }
            v.typed = Some(t);
        }
    }

    /// Take the name typed, or the one that stood there.
    fn take_name(&mut self, now: &str) {
        let typed = self.arcade_ui.visitor.typed.take().unwrap_or_else(|| now.to_string());
        let got = arcade::name_visitor(&typed, &self.hub.names(), None);
        self.arcade_ui.visitor.done();
        // (they may not have been looking)
        self.arcade_ui.visitor.became = got.map(|g| g.name).filter(|n| !typed.trim().is_empty() && *n != typed.trim());
        if let Some(Ok(a)) = self.arcade.as_ref().map(|m| &m.arcade) {
            a.changed();
        }
    }

    /// Before the library: what the visitor is called. One press takes the name that stands there.
    pub(super) fn ask_name(&mut self, ctx: &egui::Context, running: &[String]) {
        let now = arcade::suggested_name();
        let letters = self.letters_wanted(ctx);
        let v = &mut self.arcade_ui.visitor;
        let first = v.asked.is_none();
        if v.asked.get_or_insert_with(Instant::now).elapsed() > asked_for() || !running.is_empty() {
            return self.take_name(&now);
        }
        let mut go = false;
        egui::CentralPanel::default().show(ctx, |ui| {
            let r = ui.max_rect();
            let k = (r.height() / 800.0).clamp(0.7, 1.4);
            egui::ScrollArea::vertical().drag_to_scroll(false).auto_shrink(false).max_height(r.height() - 50.0).show(ui, |ui| super::in_view(ui, |ui| ui.vertical_centered(|ui| {
                ui.add_space(r.height() * if letters { 0.06 } else { 0.2 });
                ui.image(egui::load::SizedTexture::new(self.logo.id(), Vec2::splat(90.0 * k)));
                ui.add_space(12.0 * k);
                ui.label(RichText::new(t!("What's your name?")).font(FontId::new(32.0 * k, super::fonts::title_family())).color(ui.visuals().strong_text_color()));
                ui.add_space(10.0 * k);
                go = self.name_field(ui, &now);
                self.name_known(ui, &now);
                ui.add_space(4.0);
                ui.dim(if self.visitors_together() { t!("The others see it, and so do your games. It goes when your session ends.") } else { t!("Your games see it. It goes when your session ends.") });
                ui.add_space(12.0 * k);
                let play = ui.add(egui::Button::new(RichText::new(t!("Continue")).size(super::theme::TITLE).bold()).min_size(Vec2::new(200.0, super::theme::MAIN_HIGH)));
                if self.arcade_ui.asks_owner() {
                } else if first || ui.memory(|m| m.focused().is_none()) {
                    play.request_focus();
                }
                go |= play.clicked();
                if letters {
                    ui.add_space(14.0 * k);
                    self.letters(ui, r.width().min(620.0));
                }
            })));
            self.owner_button(ui);
        });
        if go {
            self.take_name(&now);
        }
    }

    /// The name, where it can be changed: in the window with the others, and in one of its own.
    pub(super) fn visitors_name(&mut self, ui: &mut egui::Ui) {
        let now = crate::net::lobby::player_name(&self.settings);
        if arcade::name_is_fixed() {
            ui.label(t!("Your player name: {name}", name = now));
            return;
        }
        let letters = self.letters_wanted(ui.ctx());
        let mut go = false;
        ui.label(t!("Your player name"));
        ui.horizontal(|ui| {
            go = self.name_field(ui, &now);
            let changed = self.arcade_ui.visitor.typed.as_ref().is_some_and(|t| t.trim() != now);
            go |= ui.add_enabled(changed, egui::Button::new(t!("Change"))).clicked();
        });
        self.name_known(ui, &now);
        if let Some(n) = &self.arcade_ui.visitor.became {
            ui.label(t!("You are now called {name}.", name = n));
        }
        let customer = self.station().and_then(|a| a.status().session).is_some_and(|s| s.customer.is_some());
        ui.dim(match (self.visitors_together(), customer) {
            (true, true) => t!("The others see it, and so do your games."),
            (false, true) => t!("Your games see it."),
            (true, false) => t!("The others see it, and so do your games. It goes when your session ends."),
            (false, false) => t!("Your games see it. It goes when your session ends."),
        });
        if !self.running.is_empty() {
            ui.dim(t!("Games you have open get the new name at their next start."));
        }
        if letters {
            let wide = ui.available_width();
            self.letters(ui, wide);
        }
        if go {
            self.take_name(&now);
        }
    }

    pub(super) fn name_window(&mut self, ctx: &egui::Context) {
        // (it was asked for a moment ago, and another one came of it)
        let told = self.arcade_ui.visitor.became.is_some() && !self.arcade_ui.together;
        if !self.arcade_ui.visitor.window && !told {
            return;
        }
        let mut close = false;
        let m = super::theme::modal(ctx, "visitor-name-window", 500.0, |ui| {
            self.visitors_name(ui);
            ui.separator();
            close = ui.button(t!("Close")).clicked();
        });
        if close || m.should_close() {
            self.arcade_ui.visitor.done();
        } else {
            self.arcade_ui.visitor.window = true;
        }
    }
}
