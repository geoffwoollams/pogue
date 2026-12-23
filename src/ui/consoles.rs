//! The consoles' games in the library: adding them (the first one downloads what they run on, if it isn't here), their
//! options in the sidebar (the game's patches, and who plays with which controller) and removing them. The work is
//! consoles.rs's.
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::{Dim, Gui, Level};
use crate::apps::App;
use crate::consoles::detect::{look, Seen};
use crate::consoles::{Console, Controller, Options, Patch, Players, KEYBOARD, PLAYERS};
use crate::jobs::JobState;
use crate::util;
use eframe::egui::{self, RichText};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// One console's.
#[derive(Default)]
pub(super) struct ConsoleUi {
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

/// The kinds of patches, in the order they are shown, and what each is headed.
const KINDS: [(&str, &str); 7] = [("", n!("Game patches")), ("widescreen", n!("Widescreen patches")), ("frame rate", n!("Frame rate patches")),
    ("picture", n!("Picture patches")), ("fix", n!("Fixes")), ("other", n!("Other patches")), ("cheat", n!("Cheats"))];
/// A longer group of patches is folded.
const FOLD: usize = 6;

/// A game of one of the consoles.
pub(super) fn console_of(app: &App) -> Option<Console> {
    Console::of(app.other_source()?)
}

impl Gui {
    /// Add the consoles' games at these places (opened, dropped, picked or given to Pogue); what has none stays in
    /// `paths`. A disc that is damaged or has no game gets a message.
    pub(super) fn take_console_games(&mut self, paths: &mut Vec<PathBuf>) {
        let mut found: Vec<(PathBuf, Vec<Console>)> = Vec::new();
        paths.retain(|p| {
            match look(p) {
                Seen::Games(all) => found.push((p.clone(), all)),
                Seen::Damaged => self.banner(Level::Error, t!("{name}: {message}", name = file_name(p), message = t!("this disc image is damaged or incomplete"))),
                Seen::Empty => self.banner(Level::Error, t!("{name}: {message}", name = file_name(p), message = t!("no game was found on this disc"))),
                Seen::Other => return true,
            }
            false
        });
        for c in Console::ALL {
            let places: Vec<PathBuf> = found.iter().filter(|f| f.1.contains(&c)).map(|f| f.0.clone()).collect();
            if !places.is_empty() {
                self.add_console(c, places);
            }
        }
    }

    fn add_console(&mut self, c: Console, places: Vec<PathBuf>) {
        if let Some(why) = c.unsupported() {
            self.banner(Level::Warning, why);
            return;
        }
        let ui = &mut self.consoles[c as usize];
        if ui.job.is_some() {
            ui.places.extend(places); // they go on by themselves after it
            self.show_ready();
        } else if c.installed() {
            ui.places.extend(places);
            self.console_go_on(c);
        } else if let Some(Dialog::ConsoleFirst { places: p, .. }) = self.dialog.iter_mut().chain(self.asks.iter_mut()).find(|d| matches!(d, Dialog::ConsoleFirst { console, .. } if *console == c)) {
            p.extend(places);
        } else {
            self.ask(Dialog::ConsoleFirst { console: c, places, size: c.download_size() });
        }
    }

    fn console_go_on(&mut self, c: Console) {
        let places = std::mem::take(&mut self.consoles[c as usize].places);
        if places.is_empty() {
            return;
        }
        let title = match places.as_slice() {
            [one] => t!("Adding {title}", title = file_name(one)),
            _ => t!("Adding {console} games", console = c.name()),
        };
        let launcher = self.settings.install_launcher;
        self.jobs.spawn_cancellable(title, move |ctx| c.add(ctx, &places, launcher));
    }

    pub(super) fn console_job(&self, c: Console) -> Option<usize> {
        self.consoles[c as usize].job
    }

    /// Download what a console's games run on, or bring it up to date.
    pub(super) fn console_set_up(&mut self, c: Console) {
        if self.console_job(c).is_none() {
            let title = if c.installed() { t!("Updating what {console} games run on", console = c.name()) } else { t!("Getting ready for {console} games", console = c.name()) };
            self.consoles[c as usize].job = Some(self.jobs.spawn_cancellable(title, move |ctx| c.set_up(ctx)));
        }
    }

    pub(super) fn consoles_poll(&mut self) {
        for c in Console::ALL {
            let Some(id) = self.console_job(c) else { continue };
            if matches!(self.jobs.list.iter().find(|j| j.id == id).map(|j| &j.state), Some(JobState::Queued | JobState::Running)) {
                continue;
            }
            let ui = &mut self.consoles[c as usize];
            ui.job = None;
            ui.edit = None;
            ui.sizes.clear();
            // (an update that failed leaves the games on what was there)
            if c.installed() {
                self.console_go_on(c);
            } else {
                ui.places.clear();
            }
        }
    }

    pub(super) fn console_first_dialog(&mut self, ui: &mut egui::Ui, c: Console, places: &[PathBuf], size: u64) -> Outcome {
        ui.heading(t!("Your first {console} game", console = c.name()));
        for p in places.iter().take(6) {
            ui.add(egui::Label::new(RichText::new(file_name(p)).bold()).truncate());
        }
        ui.label(t!("Pogue needs a small extra part to play {console} games, downloaded once.", console = c.name()));
        if size > 0 {
            ui.label(RichText::new(t!("Download: about {size}.", size = util::human_size(size))).bold());
        }
        ui.dim(t!("The game's files stay where they are: keep them there to play it."));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new(t!("Set it up and add")).bold()).clicked() {
                self.consoles[c as usize].places.extend(places.iter().cloned());
                self.console_set_up(c);
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    /// Removing a game: its files are the player's own, and stay. `saves`: delete those too.
    pub(super) fn console_remove_dialog(&mut self, ui: &mut egui::Ui, c: Console, app: &App, saves: &mut bool) -> Outcome {
        let title = self.title_of(app);
        ui.heading(t!("Remove {title} from the library?", title));
        ui.label(t!("The game's own files stay where they are, so you can add it again."));
        super::check(ui, saves, t!("Delete its saves too (this can't be undone)"));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let running = self.is_running(app);
            if ui.add_enabled(!running, egui::Button::new(RichText::new(t!("Remove")).color(super::theme::red(ui))))
                .on_disabled_hover_text(t!("Close the game first")).clicked() {
                self.remove_console_game(c, app, *saves);
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    fn remove_console_game(&mut self, c: Console, app: &App, saves: bool) {
        let (id, title) = (app.id(), self.title_of(app));
        if self.steam_state(app) {
            if let Err(e) = crate::steam::remove(app) {
                self.banner(Level::Warning, t!("{title} is still in Steam: {e}", title, e));
            }
        }
        let native = app.other.as_ref().map(|g| g.native_id().to_string()).unwrap_or_default();
        match c.remove(&native, saves) {
            Ok(()) => self.banner(Level::Success, t!("{title} is removed", title)),
            Err(e) => self.banner(Level::Error, t!("Removing {title}: {e}", title, e)),
        }
        self.state.renamed.remove(&app.name);
        self.state.save();
        self.settings.hidden.retain(|h| h != &id);
        self.settings.save();
        self.consoles[c as usize].edit = None;
        self.reload_apps(None);
    }

    /// A game's options (the sidebar's, and the game menu's): saved as they change, for its next start.
    pub(super) fn console_options_ui(&mut self, ui: &mut egui::Ui, c: Console, app: &App) {
        let Some(id) = app.other.as_ref().map(|g| g.native_id().to_string()) else { return };
        if self.consoles[c as usize].edit.as_ref().is_none_or(|(i, ..)| *i != id) {
            let patches = Arc::new(Mutex::new(None));
            let (to, game, wake) = (patches.clone(), id.clone(), self.wake());
            std::thread::spawn(move || {
                let found = c.patches(&game);
                *to.lock().unwrap() = Some(found);
                wake();
            });
            self.consoles[c as usize].edit = Some((id.clone(), Options::load(c, &id), patches));
        }
        let Some((_, o, patches)) = self.consoles[c as usize].edit.as_mut() else { return };
        let mut changed = super::check(ui, &mut o.windowed, t!("Start in a window"))
            .on_hover_text(t!("Start in a window instead of full screen. F11 switches while playing.")).changed();
        ui.horizontal(|ui| {
            ui.label(t!("Resolution"));
            let sizes = c.runner().resolutions();
            let now = sizes.iter().find(|s| s.0 == o.resolution).unwrap_or(&sizes[0]).1;
            egui::ComboBox::from_id_salt(("resolution", &id)).width(120.0).selected_text(crate::i18n::tr(now)).show_ui(ui, |ui| {
                for (n, name) in sizes {
                    changed |= ui.selectable_value(&mut o.resolution, *n, crate::i18n::tr(name)).changed();
                }
            });
        }).response.on_hover_text(match c {
            Console::Xbox360 => t!("Higher is sharper, and more work for the graphics card. Automatic is 2x on a graphics card with enough memory, and 1x on a processor's built-in graphics. If something looks wrong in a game, try 1x."),
            Console::Xbox => t!("Higher is sharper, and more work for the graphics card. Automatic goes by the display on a graphics card with enough memory, and is 1x on a processor's built-in graphics. If something looks wrong in a game, try 1x."),
        });
        let mut option = |on: &mut bool, name: &str, about: &str| changed |= super::check(ui, on, name).on_hover_text(about).changed();
        match c {
            Console::Xbox360 => option(&mut o.sharp, t!("Sharper textures"), t!("Roads, floors and walls stay sharp into the distance. In rare cases something looks wrong with it.")),
            Console::Xbox => {
                option(&mut o.widescreen, t!("Widescreen"), t!("Tells the game that the television is wide. Games that know what to do with that fill the screen, and others stay as they are or look stretched."));
                option(&mut o.fast_loading, t!("Faster loading"), t!("Reads the disc faster than the console could. A few games have trouble with it."));
            }
        }
        option(&mut o.frame_rate, t!("Show the frame rate"), t!("In the top left corner of the game"));
        option(&mut o.vibration, t!("Controller vibration"), t!("Off, no controller shakes in this game"));
        if c == Console::Xbox360 {
            option(&mut o.full_games, t!("Unlock full arcade games"), t!("For arcade games, and discs with arcade games on them, that start as a trial and offer to unlock the full game"));
        }
        for (kind, title) in KINDS {
            let patches = patches.lock().unwrap();
            let some: Vec<&Patch> = patches.iter().flatten().filter(|p| p.kind == kind || (kind == "other" && KINDS.iter().all(|k| k.0 != p.kind))).collect();
            if some.is_empty() {
                continue;
            }
            ui.add_space(4.0);
            let title = RichText::new(crate::i18n::tr(title)).bold();
            let about = if kind == "cheat" { t!("They count from the game's next start.") } else { t!("Changes to this game made by its players. They count from its next start.") };
            let on = some.iter().filter(|p| o.patches.contains(&p.name)).count();
            if some.len() > FOLD {
                // (one that is on isn't hidden)
                let group = egui::CollapsingHeader::new(title); // not translated: it is, above
                group.id_salt(("patches", &id, kind)).default_open(on > 0).show(ui, |ui| changed |= patch_checks(ui, &some, &mut o.patches))
                    .header_response.on_hover_text(about);
            } else {
                ui.label(title).on_hover_text(about);
                changed |= patch_checks(ui, &some, &mut o.patches);
            }
        }
        let failed = if changed { o.save(c, &id).err() } else { None };
        if let Some(e) = failed {
            self.banner(Level::Error, t!("Couldn't save the options: {e}", e));
        }
    }

    pub(super) fn console_size(&mut self, c: Console, id: &str) -> Option<u64> {
        *self.consoles[c as usize].sizes.entry(id.to_string()).or_insert_with(|| c.size(id))
    }

    /// Who plays with what: each controller plugged in, and the keyboard, given to a player.
    pub(super) fn players_ui(&mut self, ui: &mut egui::Ui, c: Console) {
        {
            let mut l = self.consoles[c as usize].controllers.lock().unwrap();
            if !l.looking && l.at.is_none_or(|t| t.elapsed() > LOOK_AGAIN) {
                l.looking = true;
                let (to, wake) = (self.consoles[c as usize].controllers.clone(), self.wake());
                std::thread::spawn(move || {
                    let found = c.controllers();
                    let mut l = to.lock().unwrap();
                    *l = Looked { found: Some(found), at: Some(std::time::Instant::now()), looking: false };
                    wake();
                });
            }
            ui.ctx().request_repaint_after(LOOK_AGAIN);
        }
        let found = self.consoles[c as usize].controllers.lock().unwrap().found.clone();
        let players = self.consoles[c as usize].players.get_or_insert_with(|| Players::load(c));
        let mut changed = false;
        ui.dim(t!("Everything is player 1's unless you change it here. This counts for every {console} game, from its next start.", console = c.name()));
        let keyboard = Controller { id: KEYBOARD.into(), name: t!("Keyboard").into() };
        let all: Vec<&Controller> = found.iter().flatten().chain([&keyboard]).collect();
        const CHOICE: f32 = 104.0;
        let width = (ui.available_width() - CHOICE - 10.0).max(80.0);
        egui::Grid::new("players").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            for d in &all {
                // two of the same kind are told apart by their number
                let alike = all.iter().filter(|o| o.name == d.name).count() > 1;
                let nth = all.iter().take_while(|o| o.id != d.id).filter(|o| o.name == d.name).count() + 1;
                let name = if alike { format!("{} ({nth})", d.name) } else { d.name.clone() };
                ui.allocate_ui_with_layout(egui::vec2(width, ui.spacing().interact_size.y), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(width);
                    ui.add(egui::Label::new(&name).truncate()).on_hover_text(&name);
                });
                let before = players.of(&d.id);
                let mut now = before;
                egui::ComboBox::from_id_salt(("player", &d.id)).width(CHOICE).selected_text(t!("Player {n}", n = now)).show_ui(ui, |ui| {
                    for n in 1..=PLAYERS {
                        ui.selectable_value(&mut now, n, t!("Player {n}", n));
                    }
                });
                ui.end_row();
                if now != before {
                    players.give(&d.id, now);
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
        let failed = if changed { players.save(c).err() } else { None };
        if let Some(e) = failed {
            self.banner(Level::Error, t!("Couldn't save the options: {e}", e));
        }
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_string()
}

/// A line for each patch, to turn it on or off. Its name and description are its author's, in English.
fn patch_checks(ui: &mut egui::Ui, patches: &[&Patch], on: &mut std::collections::BTreeSet<String>) -> bool {
    let mut changed = false;
    for p in patches {
        let mut is_on = on.contains(&p.name);
        let r = super::check(ui, &mut is_on, &p.name);
        let r = if p.description.is_empty() { r } else { r.on_hover_text(&p.description) };
        if r.changed() {
            changed = true;
            if is_on { on.insert(p.name.clone()); } else { on.remove(&p.name); }
        }
    }
    changed
}
