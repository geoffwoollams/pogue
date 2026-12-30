//! The controller of a game, among its options, and the same game for several players in windows of their own.
use super::consoles::{device_name, LOOK_AGAIN};
use super::notes::About;
use super::theme::Listed;
use super::{Gui, Level};
use crate::apps::App;
use crate::consoles::Controller;
use crate::controllers::{self, Choice, Chosen, On};
use crate::play;
use eframe::egui;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The games that are shown (the sidebar's, and another one's menu can be open beside it), and the one asked about last.
#[derive(Default)]
pub(super) struct Pads {
    key: String,
    all: HashMap<String, Pad>,
}

/// What was found out about a game, looked for again every few seconds.
#[derive(Default)]
struct Pad {
    choice: Choice,
    looked: Arc<Mutex<Looked>>,
}

#[derive(Default)]
struct Looked {
    /// What it runs on, if that can keep a controller to one start of it.
    on: Option<On>,
    /// It can run once more beside itself.
    twice: bool,
    found: Vec<Controller>,
    at: Option<Instant>,
    looking: bool,
}

impl Pads {
    /// The game that is asked about now; the ones not shown any more are forgotten.
    fn turn_to(&mut self, key: String) -> &mut Pad {
        if !self.all.contains_key(&key) {
            self.all.retain(|_, p| {
                let l = p.looked.lock().unwrap();
                l.looking || l.at.is_some_and(|t| t.elapsed() < 2 * LOOK_AGAIN)
            });
        }
        self.key = key;
        self.now()
    }
    fn now(&mut self) -> &mut Pad {
        self.all.entry(self.key.clone()).or_insert_with_key(|k| Pad { choice: Choice::load(k), ..Default::default() })
    }
}

impl Gui {
    /// Find out what controllers there are for this game, in the background.
    pub(super) fn look_at_pads(&mut self, app: &App) {
        let looked = self.pads.turn_to(app.play_key()).looked.clone();
        let mut l = looked.lock().unwrap();
        if l.looking || l.at.is_some_and(|t| t.elapsed() < LOOK_AGAIN) {
            return;
        }
        l.looking = true;
        let (to, app, wake) = (looked.clone(), app.clone(), self.wake());
        std::thread::spawn(move || {
            let on = controllers::on(&app).filter(|o| o.can(&app));
            let twice = on.is_some_and(|o| o.can_twice(&app)) && !crate::arcade::is_on();
            let found = on.map(On::plugged).unwrap_or_default();
            let mut l = to.lock().unwrap();
            let changed = (l.on, l.twice, &l.found) != (on, twice, &found);
            *l = Looked { on, twice, found, at: Some(Instant::now()), looking: false };
            drop(l);
            if changed {
                wake();
            }
        });
    }

    /// Whether a game that is no console's can be started for two players at this computer.
    pub(super) fn runs_twice(&self, app: &App) -> bool {
        self.pads.all.get(&app.play_key()).is_some_and(|p| {
            let l = p.looked.lock().unwrap();
            l.twice && !matches!(l.on, Some(On::Console(_)))
        })
    }

    /// The controllers plugged in for it. None: not looked for yet.
    pub(super) fn pads_of(&mut self, ui: &egui::Ui, app: &App) -> Option<Vec<Controller>> {
        self.look_at_pads(app);
        ui.ctx().request_repaint_after(LOOK_AGAIN);
        let l = self.pads.now().looked.lock().unwrap();
        l.at.map(|_| l.found.clone())
    }

    /// The list to choose a game's controller from; nothing where what it runs on can't do that.
    pub(super) fn controller_ui(&mut self, ui: &mut egui::Ui, app: &App) {
        let found = self.pads_of(ui, app).unwrap_or_default();
        if self.pads.now().looked.lock().unwrap().on.is_none() {
            return;
        }
        let before = self.pads.now().choice.controller.clone();
        let all: Vec<&Controller> = found.iter().collect();
        let away = before.as_ref().filter(|c| found.iter().all(|f| f.id != c.id));
        let name_away = |c: &Chosen| t!("{controller} (not plugged in)", controller = c.name);
        let shown = match &before {
            None => t!("Default").to_string(),
            Some(c) => found.iter().find(|f| f.id == c.id).map_or_else(|| name_away(c), |f| device_name(f, &all)),
        };
        let mut now = before.clone();
        ui.horizontal(|ui| {
            ui.label(t!("Controller"));
            egui::ComboBox::from_id_salt(("controller", &self.pads.key)).width(super::theme::fits(ui, f32::INFINITY)).selected_text(shown).list(ui, |ui| {
                ui.selectable_value(&mut now, None, t!("Default"));
                for f in &found {
                    if ui.selectable_label(before.as_ref().is_some_and(|c| c.id == f.id), device_name(f, &all)).clicked() {
                        now = Some(Chosen { id: f.id.clone(), name: device_name(f, &all) });
                    }
                }
                if let Some(c) = away {
                    ui.selectable_value(&mut now, Some(c.clone()), name_away(c));
                }
            });
        }).response.on_hover_text(t!("The one you choose is always for this game, whichever window is in front, and for no other. With Default, a controller is for the game you used last."));
        if now != before {
            self.pads.now().choice.controller = now;
            self.save_pads();
        }
    }

    pub(super) fn pads_choice(&mut self) -> &mut Choice {
        &mut self.pads.now().choice
    }

    pub(super) fn save_pads(&mut self) {
        let about = About::Options(self.pads.key.clone());
        let choice = self.pads.now().choice.clone();
        match choice.save(&self.pads.key) {
            Ok(()) => self.withdraw(&about),
            Err(e) => self.banner(about, Level::Error, t!("Couldn't save the options: {e}", e)),
        }
    }

    /// Start a game for several players, each in a window of their own and with what they have.
    pub(super) fn start_each(&mut self, a: &App, who: &[Option<String>]) {
        if let Some(why) = crate::playable::why(a) {
            self.refuse(a, why);
            return;
        }
        if self.is_running(a) || !self.may_start(a) {
            return;
        }
        for (i, device) in who.iter().enumerate() {
            let (n, key) = (i + 1, controllers::key_of(&a.play_key(), i + 1));
            if self.running.contains(&key) {
                continue;
            }
            let mut more = vec!["--windowed".to_string(), "--player".into(), n.to_string()];
            more.extend(device.iter().flat_map(|d| ["--controller".to_string(), d.clone()]));
            match play::start_with(a, false, None, &[], &more) {
                Ok(()) => {
                    self.withdraw(&About::Game(key.clone()));
                    self.starting.insert(key, Instant::now());
                }
                Err(e) => self.banner(About::Game(key), Level::Error, e),
            }
        }
    }

    /// The other players' copies of a game that run now.
    pub(super) fn copies_running(&self, a: &App) -> Vec<(usize, String)> {
        let key = a.play_key();
        (2..=crate::instances::MOST).map(|n| (n, controllers::key_of(&key, n))).filter(|(_, k)| self.running.contains(k)).collect()
    }

    /// Said once, as a game begins to run: the controller it was given isn't there. False: the game isn't in the library
    /// (yet).
    pub(super) fn say_what_waits(&mut self, key: &str) -> bool {
        let game = controllers::game_of(key).0;
        let Some(title) = self.apps.iter().find(|a| a.play_key() == game).map(|a| self.title_of(a)) else { return false };
        if let Some(controller) = play::waits_for(key) {
            self.banner(About::Of("controller", key.to_string()), Level::Warning, t!("{title} waits for its controller, which isn't plugged in: {controller}", title, controller));
        }
        true
    }

    /// Said once, too: what a running game had to be started without, which is known a moment after it began.
    pub(super) fn say_whats_missing(&mut self) {
        self.without.retain(|k| self.running.contains(k));
        for key in self.running.iter().filter(|k| !self.without.contains(*k)).cloned().collect::<Vec<_>>() {
            let game = controllers::game_of(&key).0;
            let Some(names) = play::without(&key) else { continue };
            let Some(title) = self.apps.iter().find(|a| a.play_key() == game).map(|a| self.title_of(a)) else { continue };
            self.banner(About::Of("without", key.clone()), Level::Warning, t!("{title} was started without these, which aren't where they were: {names}", title, names));
            self.without.insert(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_games_are_shown() {
        let mut p = Pads::default();
        let seen = |p: &mut Pads, k: &str| p.turn_to(k.into()).looked.lock().unwrap().at = Some(Instant::now());
        seen(&mut p, "test:one");
        p.now().choice.windows = true;
        // (another game's menu beside it, frame after frame)
        for _ in 0..3 {
            seen(&mut p, "test:two");
            assert!(!p.now().choice.windows);
            assert!(p.turn_to("test:one".into()).choice.windows && p.now().looked.lock().unwrap().at.is_some());
        }
        // neither is shown any more
        for one in p.all.values() {
            one.looked.lock().unwrap().at = None;
        }
        seen(&mut p, "test:three");
        assert_eq!(p.all.keys().collect::<Vec<_>>(), ["test:three"]);
    }
}
