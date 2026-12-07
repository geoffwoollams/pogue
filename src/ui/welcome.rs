//! Pogue's first start, once it has installed itself: what to show and how to run, chosen before the library opens.
//! The launchers whose games are found here are ticked (counted in the background as the screen shows), as are
//! looking for UWP games already on this PC, updates, and, on a Steam Deck or in gamescope, controller and TV mode;
//! opening Windows programs with wine-pogue and sending problem reports without asking are left for the player to tick.
use super::dialogs::Outcome;
use super::fonts::Weight;
use super::{check, Dim, Gui};
use crate::others::Source;
use crate::selfinstall;
use eframe::egui::{self, RichText};
use std::sync::{Arc, Mutex};

pub struct WelcomeForm {
    /// Each launcher with games here, and how many: None while they're being counted.
    found: Arc<Mutex<Option<Vec<(Source, usize)>>>>,
    /// The launchers ticked, once the count is in (all those found, at first).
    sources: Option<Vec<(Source, usize, bool)>>,
    find_uwp: bool,
    wine: bool,
    tv: bool,
    updates: bool,
    prereleases: bool,
    reports: bool,
}

/// On a Steam Deck, or in a gamescope session (Steam's Gaming Mode): played with a controller, on a TV or handheld.
pub fn couch() -> bool {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    env("SteamDeck") == "1"
        || ["Jupiter", "Galileo"].contains(&std::fs::read_to_string("/sys/class/dmi/id/product_name").unwrap_or_default().trim())
        || !env("GAMESCOPE_WAYLAND_DISPLAY").is_empty()
        || env("XDG_CURRENT_DESKTOP").eq_ignore_ascii_case("gamescope")
}

impl WelcomeForm {
    pub fn new(settings: &crate::settings::Settings, wake: impl Fn() + Send + 'static) -> WelcomeForm {
        let found = Arc::new(Mutex::new(None));
        let to = found.clone();
        std::thread::spawn(move || {
            let counts = crate::others::launcher_counts();
            *to.lock().unwrap() = Some(counts);
            wake();
        });
        WelcomeForm {
            found,
            sources: None,
            find_uwp: true,
            wine: false,
            tv: couch(),
            updates: settings.auto_update_self && settings.auto_update_runtime,
            prereleases: settings.prereleases,
            reports: settings.auto_submit_reports,
        }
    }
}

impl Gui {
    pub(super) fn welcome_dialog(&mut self, ui: &mut egui::Ui, f: &mut WelcomeForm) -> Outcome {
        ui.heading("Initial Configuration");

        ui.add_space(4.0);
        ui.label(RichText::new("Your games").bold());
        if f.sources.is_none() {
            if let Some(found) = f.found.lock().unwrap().take() {
                f.sources = Some(found.into_iter().map(|(s, n)| (s, n, true)).collect());
            }
        }
        match &mut f.sources {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.dim("Looking for Steam, Lutris, Heroic and Bottles games…");
                });
            }
            Some(s) if s.is_empty() => {
                ui.dim("No Steam, Lutris, Heroic or Bottles games are installed here.");
            }
            Some(s) => {
                ui.label("Show the games installed with:");
                ui.horizontal_wrapped(|ui| {
                    for (src, n, on) in s.iter_mut() {
                        check(ui, on, format!("{} ({n})", src.label()));
                    }
                });
            }
        }
        check(ui, &mut f.find_uwp, "Look for UWP games already on this PC");
        ui.dim("In ~/Games and its folders, and Lutris's prefixes: you choose which to add.");
        check(ui, &mut f.wine, "Open Windows programs (.exe, .msi) with wine-pogue");

        ui.add_space(4.0);
        ui.label(RichText::new("Playing").bold());
        check(ui, &mut f.tv, "Controller and TV mode");
        ui.dim("Pogue opens fullscreen, for a controller (Steam Deck, a TV), and games start fullscreen too. F11 leaves it.");

        ui.add_space(4.0);
        ui.label(RichText::new("Updates and problem reports").bold());
        check(ui, &mut f.updates, "Update Pogue and wine-pogue by themselves");
        ui.add_enabled_ui(f.updates, |ui| {
            ui.indent("pre", |ui| check(ui, &mut f.prereleases, "Pre-releases too (newer, less tested)"));
        });
        check(ui, &mut f.reports, "Send problem reports without asking");

        ui.add_space(8.0);
        if !ui.button(RichText::new("Start").bold()).clicked() {
            return Outcome::Keep;
        }
        self.welcome_done(f);
        Outcome::Close
    }

    /// Apply the first start's choices. Closing it any other way (Escape) keeps Pogue's defaults.
    fn welcome_done(&mut self, f: &WelcomeForm) {
        let s = &mut self.settings;
        if let Some(sources) = &f.sources {
            s.sources_on = sources.iter().filter(|x| x.2).map(|x| x.0.key().to_string()).collect();
        }
        s.auto_update_self = f.updates;
        s.auto_update_runtime = f.updates;
        s.prereleases = f.updates && f.prereleases;
        s.auto_submit_reports = f.reports;
        if f.wine {
            s.wine_default = true;
            selfinstall::set_wine_default(true);
        }
        if f.tv {
            s.fullscreen = true;
            s.fullscreen_games = true;
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        }
        self.settings.save();
        if !self.settings.sources_on.is_empty() {
            self.scan_others();
        }
        if f.find_uwp {
            self.scan_existing();
        }
    }
}
