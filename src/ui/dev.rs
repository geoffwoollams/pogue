//! What PogueDev's window has besides Pogue's (dev.rs): its sign in the top bar, and its page in Settings.
use super::notes::About;
use super::{dialogs::Dialog, fonts::Weight, theme::{Dim, Roomy}, Gui, Level};
use crate::dev::{builds, copy, state, Choices};
use crate::{dev, paths};
use eframe::egui::{self, Color32, RichText};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// The colour of its top bar.
pub fn bar(dark: bool) -> Color32 {
    if dark { Color32::from_rgb(0x7A, 0x45, 0x00) } else { Color32::from_rgb(0xFF, 0xC0, 0x66) }
}

/// Beside its name: no one takes it for the other.
pub fn sign(ui: &mut egui::Ui) {
    ui.add_space(6.0);
    let text = RichText::new("DEVELOPMENT").size(super::theme::SMALL).strong().color(Color32::BLACK);
    egui::Frame::default().fill(Color32::from_rgb(0xFF, 0xA0, 0x1E)).corner_radius(4.0).inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| ui.add(egui::Label::new(text).selectable(false)).on_hover_text(format!("{} {}, {}", paths::NAME, crate::selfinstall::VERSION, dev::build())));
}

/// What was read for the page, which takes a while (the repositories are asked), and what is typed on it.
#[derive(Default)]
pub struct Page {
    runners: Arc<Mutex<Option<Vec<builds::Runner>>>>,
    asked: bool,
    games: Arc<Mutex<Option<Result<Vec<copy::Game>, String>>>>,
    asked_games: bool,
    search: String,
    name: String,
    sure: Option<Vec<String>>,
    version: String,
}

impl Gui {
    /// Before updates are looked for. Whether that is to be done: only when it is asked for.
    pub(super) fn dev_checks(&mut self, asked: bool) -> bool {
        if let Ok(said) = std::env::var("POGUE_DEV_SAID") {
            std::env::remove_var("POGUE_DEV_SAID");
            self.banner(About::Topic("dev"), Level::Info, said);
        }
        // (a test's picture has nothing to do with this computer's builds)
        if std::env::var_os("POGUE_TEST_SCREENSHOT").is_none() {
            self.dev_follow();
        }
        if asked || dev::rehearsal::is_on() {
            return true;
        }
        *self.checks.lock().unwrap() = super::Checks { began: true, over: true, ..Default::default() };
        if !self.rt.installed() && self.rt.managed() {
            self.banner(About::Topic("dev"), Level::Info, "wine-pogue isn't here yet: choose the folder with the runners' repositories (Settings, Development), or download the released one with Check for updates (Settings, Updates)");
        }
        false
    }

    fn dev_follow(&mut self) {
        self.dev_page.asked = false;
        self.jobs.queue("Builds of this computer", |ctx| {
            let new = builds::follow(ctx)?;
            Ok(if new.is_empty() { "No runner was built since".into() } else { format!("In place: {}", new.join(", ")) })
        });
    }

    /// Something that starts PogueDev over: its window closes for it.
    fn dev_over(&mut self, args: &[&str]) {
        if !self.running.is_empty() || self.jobs.busy() {
            self.banner(About::Topic("dev"), Level::Warning, "A game or a job is still running: close it first");
            return;
        }
        let e = state::from_window(args);
        self.banner(About::Topic("dev"), Level::Error, e);
    }

    pub(super) fn dev_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new(format!("{} {}", paths::NAME, crate::selfinstall::VERSION)).bold());
        ui.dim(format!("Build: {}", dev::build()));
        let mut choices = Choices::load();
        let before = choices.clone();

        ui.add_space(6.0);
        ui.label(RichText::new("Runners").bold());
        ui.dim(match choices.sources() {
            Some(d) => format!("Builds from {} are used, except where the released one is chosen.", crate::util::short(&d)),
            None => "No folder with the runners' repositories is chosen: the released ones are used.".into(),
        });
        if ui.button("Choose the folder…").clicked() {
            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                choices.sources = Some(d);
            }
        }
        if !self.dev_page.asked {
            self.dev_page.asked = true;
            let (to, wake) = (self.dev_page.runners.clone(), self.wake());
            std::thread::spawn(move || {
                let all = builds::all();
                *to.lock().unwrap() = Some(all);
                wake();
            });
        }
        let runners = self.dev_page.runners.clone();
        let mut put = None;
        if let Some(all) = runners.lock().unwrap().as_ref() {
            for r in all {
                ui.horizontal(|ui| {
                    let name = ui.label(RichText::new(&r.name).strong()).rect.width();
                    ui.add_space((150.0 - name).max(0.0));
                    let mut released = choices.released.contains(r.key);
                    if super::check(ui, &mut released, "Released").changed() {
                        if released { choices.released.insert(r.key.into()); } else { choices.released.remove(r.key); }
                    }
                    if r.key != builds::WINE && ui.button("Put in place").on_hover_text("The one that is chosen; the released one is downloaded").clicked() {
                        put = Some((r.key, r.name.clone()));
                    }
                });
                ui.dim(format!("In place: {} · Built here: {}", r.used, r.local.as_deref().unwrap_or("no")));
            }
        } else {
            super::shade::turning(ui, None);
        }

        ui.add_space(6.0);
        ui.label(RichText::new("Test games").bold());
        ui.dim("Folders with games that are only read. Games that write beside themselves are played from a copy.");
        let mut gone = None;
        for d in &choices.test_games {
            ui.horizontal(|ui| {
                ui.label(crate::util::short(d));
                if ui.button("Remove").clicked() {
                    gone = Some(d.clone());
                }
            });
        }
        let mut test: Option<Vec<PathBuf>> = gone.map(|g| choices.test_games.iter().filter(|d| **d != g).cloned().collect());
        if ui.button("Add a folder…").clicked() {
            test = rfd::FileDialog::new().pick_folder().map(|d| choices.test_games.iter().cloned().chain([d]).collect());
        }

        ui.add_space(6.0);
        ui.label(RichText::new("Copy a game from Pogue").bold());
        ui.dim("With its saves. Nothing of the regular Pogue's is changed.");
        if !self.dev_page.asked_games {
            if ui.button("Show its games").clicked() {
                self.dev_page.asked_games = true;
                *self.dev_page.games.lock().unwrap() = None;
                let (to, wake) = (self.dev_page.games.clone(), self.wake());
                std::thread::spawn(move || {
                    let r = copy::list();
                    *to.lock().unwrap() = Some(r);
                    wake();
                });
            }
        } else {
            let games = self.dev_page.games.clone();
            let games = games.lock().unwrap();
            match games.as_ref() {
                None => super::shade::turning(ui, None),
                Some(Err(e)) => {
                    self.dev_page.asked_games = false;
                    self.banner(About::Topic("dev"), Level::Error, e.clone());
                    ui.label(e)
                }
                Some(Ok(all)) => {
                    let search = ui.add(egui::TextEdit::singleline(&mut self.dev_page.search).hint_text("Search").roomy());
                    let wanted = self.dev_page.search.to_lowercase();
                    egui::ScrollArea::vertical().id_salt("dev-copy").max_height(160.0).show(ui, |ui| {
                        for g in all.iter().filter(|g| g.title.to_lowercase().contains(&wanted)) {
                            ui.horizontal(|ui| {
                                if ui.button("Copy").clicked() {
                                    let id = g.id.clone();
                                    self.jobs.queue(format!("Copying {}", g.title), move |ctx| copy::game(ctx, &id));
                                }
                                ui.label(&g.title);
                            });
                        }
                    });
                    search
                }
            };
        }

        ui.add_space(6.0);
        ui.label(RichText::new("Start over").bold());
        ui.dim("Only PogueDev's own folders are touched. What is chosen on this page and the saved states stay. Android's games are not in a saved state: they stay as they are when one is restored.");
        if let Some(what) = self.dev_page.sure.clone() {
            ui.label(match what[0].as_str() {
                "reset" => "Delete all of PogueDev's games, saves and settings?".to_string(),
                w => format!("{} {}?", if w == "forget" { "Delete the state" } else { "Replace all of PogueDev's games, saves and settings with" }, what[1]),
            });
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Yes").color(super::theme::red(ui))).clicked() {
                    self.dev_page.sure = None;
                    if what[0] == "forget" {
                        if let Err(e) = state::forget(&what[1]) {
                            self.banner(About::Topic("dev"), Level::Error, e);
                        }
                    } else {
                        self.dev_over(&what.iter().map(String::as_str).collect::<Vec<_>>());
                    }
                }
                if ui.button("No").clicked() {
                    self.dev_page.sure = None;
                }
            });
        } else {
            if ui.button("As on the first start…").clicked() {
                self.dev_page.sure = Some(vec!["reset".into()]);
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.dev_page.name).hint_text("A name").desired_width(180.0).roomy());
                let name = self.dev_page.name.trim().to_string();
                if ui.add_enabled(!name.is_empty() && !state::all().contains(&name), egui::Button::new("Save this state")).clicked() {
                    self.dev_over(&["save", &name]);
                }
            });
            for s in state::all() {
                ui.horizontal(|ui| {
                    ui.label(&s);
                    if ui.button("Restore…").clicked() {
                        self.dev_page.sure = Some(vec!["restore".into(), s.clone()]);
                    }
                    if ui.button("Delete…").clicked() {
                        self.dev_page.sure = Some(vec!["forget".into(), s.clone()]);
                    }
                });
            }
        }

        ui.add_space(6.0);
        ui.label(RichText::new("Try an update").bold());
        match &choices.rehearsal {
            Some(r) => {
                ui.dim(format!("PogueDev is {} and updates to {} the next time it starts.", r.version, crate::util::short(&r.file)));
                if ui.button("Leave it").clicked() {
                    choices.rehearsal = None;
                }
            }
            None => {
                ui.dim("PogueDev takes itself for an older version, and updates to another build of PogueDev on this computer.");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.dev_page.version).hint_text("Older version").desired_width(120.0).roomy());
                    let version = self.dev_page.version.trim().to_string();
                    if ui.add_enabled(!version.is_empty(), egui::Button::new("Choose the new program…")).clicked() {
                        if let Some(f) = rfd::FileDialog::new().pick_file() {
                            match dev::rehearsal::set(&version, &f) {
                                Ok(said) => self.banner(About::Topic("dev"), Level::Info, said),
                                Err(e) => self.banner(About::Topic("dev"), Level::Error, e),
                            }
                            return;
                        }
                    }
                });
            }
        }

        ui.add_space(6.0);
        ui.label(RichText::new("Network").bold());
        super::check(ui, &mut choices.network, "Find other Pogues, and be found by them (from the next start on)");

        // (what changed elsewhere meanwhile stays)
        if choices != before {
            let new = choices.clone();
            let r = Choices::change(|c| {
                c.sources = new.sources;
                c.released = new.released;
                c.network = new.network;
                if before.rehearsal != new.rehearsal {
                    c.rehearsal = new.rehearsal;
                }
            });
            if let Err(e) = r {
                self.banner(About::Topic("dev"), Level::Error, e);
            }
            if choices.sources != before.sources || choices.released != before.released {
                self.dev_page.asked = false;
                self.dev_follow();
            }
        }
        if let Some(dirs) = test {
            self.settings.save();
            if let Err(e) = dev::add_test_games(dirs) {
                self.banner(About::Topic("dev"), Level::Error, e);
            }
            self.settings = crate::settings::Settings::load();
        }
        if let Some((key, name)) = put {
            self.dev_page.asked = false;
            self.jobs.queue(format!("Putting {name} in place"), move |ctx| builds::put(ctx, key));
            self.dialog = Some(Dialog::Settings { section: super::dialogs::SECTIONS.len() - 1 });
        }
    }
}
