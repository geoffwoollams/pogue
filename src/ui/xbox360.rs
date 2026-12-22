//! Xbox 360 games in the library: adding them (the first one downloads what they run on, if it isn't here), their
//! options in the sidebar (the game's patches, and who plays with which controller) and removing them. The work is
//! xbox360.rs's.
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::{Dim, Gui, Level};
use crate::apps::App;
use crate::jobs::JobState;
use crate::util;
use crate::xbox360::{self, Controller, Options, Patch, Players};
use eframe::egui::{self, RichText};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(super) struct Xbox360Ui {
    /// Games to add once what they need is there.
    places: Vec<PathBuf>,
    job: Option<usize>,
    /// The game whose options the sidebar shows, its options, and the patches there are for it (None: being read).
    edit: Option<(String, Options, Arc<Mutex<Option<Vec<Patch>>>>)>,
    players: Option<Players>,
    /// How much room each game's files take, once it was shown.
    sizes: std::collections::HashMap<String, Option<u64>>,
    controllers: Arc<Mutex<Looked>>,
}

/// The controllers plugged in, looked for again every few seconds while they're shown.
#[derive(Default)]
struct Looked {
    found: Option<Vec<Controller>>,
    at: Option<std::time::Instant>,
    looking: bool,
}

const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_secs(4);

impl Gui {
    /// Xbox 360 games opened (dropped, picked or given to Pogue).
    pub(super) fn add_xbox360(&mut self, places: Vec<PathBuf>) {
        if self.xbox360.job.is_some() {
            self.xbox360.places.extend(places); // they go on by themselves after it
            self.show_ready();
        } else if xbox360::installed() {
            self.xbox360.places.extend(places);
            self.xbox360_go_on();
        } else if let Some(Dialog::Xbox360First { places: p, .. }) = self.dialog.iter_mut().chain(self.asks.iter_mut()).find(|d| matches!(d, Dialog::Xbox360First { .. })) {
            p.extend(places);
        } else {
            self.ask(Dialog::Xbox360First { places, size: xbox360::download_size() });
        }
    }

    fn xbox360_go_on(&mut self) {
        let places = std::mem::take(&mut self.xbox360.places);
        if places.is_empty() {
            return;
        }
        let title = match places.as_slice() {
            [one] => t!("Adding {title}", title = one.file_name().unwrap_or_default().to_string_lossy()),
            _ => t!("Adding Xbox 360 games").to_string(),
        };
        let launcher = self.settings.install_launcher;
        self.jobs.spawn_cancellable(title, move |ctx| xbox360::add(ctx, &places, launcher));
    }

    pub(super) fn xbox360_job(&self) -> Option<usize> {
        self.xbox360.job
    }

    /// Download what Xbox 360 games run on, or bring it up to date.
    pub(super) fn xbox360_set_up(&mut self) {
        if self.xbox360.job.is_none() {
            let title = if xbox360::installed() { t!("Updating what Xbox 360 games run on") } else { t!("Getting ready for Xbox 360 games") };
            self.xbox360.job = Some(self.jobs.spawn_cancellable(title, xbox360::set_up));
        }
    }

    pub(super) fn xbox360_poll(&mut self) {
        let Some(id) = self.xbox360.job else { return };
        if matches!(self.jobs.list.iter().find(|j| j.id == id).map(|j| &j.state), Some(JobState::Queued | JobState::Running)) {
            return;
        }
        self.xbox360.job = None;
        self.xbox360.edit = None;
        // (an update that failed leaves the games on what was there)
        self.xbox360.sizes.clear();
        if xbox360::installed() {
            self.xbox360_go_on();
        } else {
            self.xbox360.places.clear();
        }
    }

    pub(super) fn xbox360_first_dialog(&mut self, ui: &mut egui::Ui, places: &[PathBuf], size: u64) -> Outcome {
        ui.heading(t!("Your first Xbox 360 game"));
        for p in places.iter().take(6) {
            ui.add(egui::Label::new(RichText::new(p.file_name().unwrap_or_default().to_string_lossy()).bold()).truncate());
        }
        ui.label(t!("Pogue needs a small extra part to play Xbox 360 games, downloaded once."));
        if size > 0 {
            ui.label(RichText::new(t!("Download: about {size}.", size = util::human_size(size))).bold());
        }
        ui.dim(t!("The game's files stay where they are: keep them there to play it."));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new(t!("Set it up and add")).bold()).clicked() {
                self.xbox360.places.extend(places.iter().cloned());
                self.xbox360_set_up();
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    /// Removing a game: its files are the player's own, and stay. `saves`: delete those too.
    pub(super) fn xbox360_remove_dialog(&mut self, ui: &mut egui::Ui, app: &App, saves: &mut bool) -> Outcome {
        let title = self.title_of(app);
        ui.heading(t!("Remove {title} from the library?", title));
        ui.label(t!("The game's own files stay where they are, so you can add it again."));
        super::check(ui, saves, t!("Delete its saves too (this can't be undone)"));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let running = self.is_running(app);
            if ui.add_enabled(!running, egui::Button::new(RichText::new(t!("Remove")).color(super::theme::red(ui))))
                .on_disabled_hover_text(t!("Close the game first")).clicked() {
                self.remove_xbox360(app, *saves);
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    fn remove_xbox360(&mut self, app: &App, saves: bool) {
        let (id, title) = (app.id(), self.title_of(app));
        if self.steam_state(app) {
            if let Err(e) = crate::steam::remove(app) {
                self.banner(Level::Warning, t!("{title} is still in Steam: {e}", title, e));
            }
        }
        let native = app.other.as_ref().map(|g| g.native_id().to_string()).unwrap_or_default();
        match xbox360::remove(&native, saves) {
            Ok(()) => self.banner(Level::Success, t!("{title} is removed", title)),
            Err(e) => self.banner(Level::Error, t!("Removing {title}: {e}", title, e)),
        }
        self.state.renamed.remove(&app.name);
        self.state.save();
        self.settings.hidden.retain(|h| h != &id);
        self.settings.save();
        self.xbox360.edit = None;
        self.reload_apps(None);
    }

    /// A game's options (the sidebar's, and the game menu's): saved as they change, for its next start.
    pub(super) fn xbox360_options_ui(&mut self, ui: &mut egui::Ui, app: &App) {
        let Some(id) = app.other.as_ref().map(|g| g.native_id().to_string()) else { return };
        if self.xbox360.edit.as_ref().is_none_or(|(i, ..)| *i != id) {
            let patches = Arc::new(Mutex::new(None));
            let (to, game, wake) = (patches.clone(), id.clone(), self.wake());
            std::thread::spawn(move || {
                let found = xbox360::patches(&game);
                *to.lock().unwrap() = Some(found);
                wake();
            });
            self.xbox360.edit = Some((id.clone(), Options::load(&id), patches));
        }
        let Some((_, o, patches)) = self.xbox360.edit.as_mut() else { return };
        let mut changed = super::check(ui, &mut o.windowed, t!("Start in a window"))
            .on_hover_text(t!("Start in a window instead of full screen. F11 switches while playing.")).changed();
        let resolution = |n: u8| match n {
            0 => t!("Automatic").to_string(),
            n => format!("{n}x ({}p)", 720 * n as u32),
        };
        ui.horizontal(|ui| {
            ui.label(t!("Resolution"));
            egui::ComboBox::from_id_salt(("resolution", &id)).width(120.0).selected_text(resolution(o.resolution)).show_ui(ui, |ui| {
                for n in 0..=xbox360::MOST_RESOLUTION {
                    changed |= ui.selectable_value(&mut o.resolution, n, resolution(n)).changed();
                }
            });
        }).response.on_hover_text(t!("Higher is sharper, and more work for the graphics card. Automatic is 2x on a graphics card with enough memory, and 1x on a processor's built-in graphics. If something looks wrong in a game, try 1x."));
        for (on, name, about) in [
            (&mut o.sharp, t!("Sharper textures"), t!("Roads, floors and walls stay sharp into the distance. In rare cases something looks wrong with it.")),
            (&mut o.frame_rate, t!("Show the frame rate"), t!("In the top left corner of the game")),
            (&mut o.vibration, t!("Controller vibration"), t!("Off, no controller shakes in this game")),
            (&mut o.full_games, t!("Unlock full arcade games"), t!("For arcade games, and discs with arcade games on them, that start as a trial and offer to unlock the full game")),
        ] {
            changed |= super::check(ui, on, name).on_hover_text(about).changed();
        }
        if let Some(patches) = patches.lock().unwrap().as_ref().filter(|p| !p.is_empty()) {
            ui.add_space(4.0);
            ui.label(RichText::new(t!("Game patches")).bold())
                .on_hover_text(t!("Changes to this game made by its players. They count from its next start."));
            for p in patches {
                let mut on = o.patches.contains(&p.name);
                // (a patch's name and description are its author's, in English)
                let r = super::check(ui, &mut on, &p.name);
                let r = if p.description.is_empty() { r } else { r.on_hover_text(&p.description) };
                if r.changed() {
                    changed = true;
                    if on { o.patches.insert(p.name.clone()); } else { o.patches.remove(&p.name); }
                }
            }
        }
        let failed = if changed { o.save(&id).err() } else { None };
        if let Some(e) = failed {
            self.banner(Level::Error, t!("Couldn't save the options: {e}", e));
        }
    }

    pub(super) fn xbox360_size(&mut self, id: &str) -> Option<u64> {
        *self.xbox360.sizes.entry(id.to_string()).or_insert_with(|| xbox360::size(id))
    }

    /// Who plays with what: each controller plugged in, and the keyboard, given to a player.
    pub(super) fn players_ui(&mut self, ui: &mut egui::Ui) {
        {
            let mut l = self.xbox360.controllers.lock().unwrap();
            if !l.looking && l.at.is_none_or(|t| t.elapsed() > LOOK_AGAIN) {
                l.looking = true;
                let (to, wake) = (self.xbox360.controllers.clone(), self.wake());
                std::thread::spawn(move || {
                    let found = xbox360::controllers();
                    let mut l = to.lock().unwrap();
                    *l = Looked { found: Some(found), at: Some(std::time::Instant::now()), looking: false };
                    wake();
                });
            }
            ui.ctx().request_repaint_after(LOOK_AGAIN);
        }
        let found = self.xbox360.controllers.lock().unwrap().found.clone();
        let players = self.xbox360.players.get_or_insert_with(Players::load);
        let mut changed = false;
        ui.dim(t!("Everything is player 1's unless you change it here. This counts for every Xbox 360 game, from its next start."));
        let keyboard = Controller { id: xbox360::KEYBOARD.into(), name: t!("Keyboard").into() };
        let all: Vec<&Controller> = found.iter().flatten().chain([&keyboard]).collect();
        const CHOICE: f32 = 104.0;
        let width = (ui.available_width() - CHOICE - 10.0).max(80.0);
        egui::Grid::new("players").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            for c in &all {
                // two of the same kind are told apart by their number
                let alike = all.iter().filter(|o| o.name == c.name).count() > 1;
                let nth = all.iter().take_while(|o| o.id != c.id).filter(|o| o.name == c.name).count() + 1;
                let name = if alike { format!("{} ({nth})", c.name) } else { c.name.clone() };
                ui.allocate_ui_with_layout(egui::vec2(width, ui.spacing().interact_size.y), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(width);
                    ui.add(egui::Label::new(&name).truncate()).on_hover_text(&name);
                });
                let before = players.of(&c.id);
                let mut now = before;
                egui::ComboBox::from_id_salt(("player", &c.id)).width(CHOICE).selected_text(t!("Player {n}", n = now)).show_ui(ui, |ui| {
                    for n in 1..=xbox360::PLAYERS {
                        ui.selectable_value(&mut now, n, t!("Player {n}", n));
                    }
                });
                ui.end_row();
                if now != before {
                    players.give(&c.id, now);
                    changed = true;
                }
            }
        });
        if found.as_ref().is_some_and(|f| f.is_empty()) {
            ui.dim(t!("No controller is plugged in."));
        }
        if ui.add_enabled(!players.is_default(), egui::Button::new(t!("Reset to defaults"))).clicked() {
            *players = Players::default();
            changed = true;
        }
        let failed = if changed { players.save().err() } else { None };
        if let Some(e) = failed {
            self.banner(Level::Error, t!("Couldn't save the options: {e}", e));
        }
    }
}
