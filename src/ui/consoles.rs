//! The consoles' games in the library: adding them (the first one downloads what they run on, if it isn't here), their
//! options in the sidebar (the game's patches, and who plays with which controller) and removing them. The work is
//! consoles.rs's.
use super::notes::About;
use super::theme::Listed;
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::{Dim, Gui, Level, Roomy};
use crate::apps::App;
use crate::consoles::detect::{cue_files, look, Seen};
use crate::consoles::{Choice, Console, Controller, Extras, Options, Patch, PatchValue, Players, When, KEYBOARD};
use crate::instances::{self, Seats};
use crate::jobs::JobState;
use crate::util;
use eframe::egui::{self, RichText};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What to know about a game, and how much room it takes on the console's hard disk. Whether they were looked up.
type Facts = Arc<Mutex<(Vec<String>, Option<u64>, bool)>>;

/// One console's.
#[derive(Default)]
pub(super) struct ConsoleUi {
    /// Games to add once what they need is there.
    places: Vec<PathBuf>,
    job: Option<usize>,
    /// The game whose options the sidebar shows, its options, and what there is for it alone (None: being read).
    edit: Option<(String, Options, Arc<Mutex<Option<Extras>>>)>,
    /// What to know about a game, how much room it takes on the console's hard disk, and when that was looked up.
    facts: Option<(String, Facts, std::time::Instant)>,
    players: Option<Players>,
    /// How much room each game's files take, once it was shown. None while it is counted.
    pub(super) sizes: Arc<Mutex<crate::sizes::Counts<String, Option<u64>>>>,
    controllers: Arc<Mutex<Looked>>,
}

impl ConsoleUi {
    /// A game is gone: what was read of it is too.
    pub(super) fn forget(&mut self) {
        (self.edit, self.facts) = (None, None);
    }
}

/// A game about to be started for several players.
pub struct Several {
    app: App,
    /// None: an Android or Windows game, which each has a window of its own for.
    console: Option<Console>,
    id: String,
    seats: Seats,
    /// Why it can't be, if it can't, and whether an update helps (None: being looked up).
    not_yet: Arc<Mutex<Option<Option<(String, bool)>>>>,
    /// What they should know first, once it was looked up.
    know: Arc<Mutex<Option<String>>>,
    /// Play had the keyboard's focus once it could be pressed.
    focused: bool,
}

/// The controllers plugged in, looked for again every few seconds while they're shown.
#[derive(Default)]
struct Looked {
    found: Option<Vec<Controller>>,
    at: Option<std::time::Instant>,
    looking: bool,
}

pub(super) const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_secs(4);

/// The kinds of patches, in the order they are shown, and what each is headed.
const KINDS: [(&str, &str); 7] = [("", n!("Game patches")), ("widescreen", n!("Widescreen patches")), ("frame rate", n!("Frame rate patches")),
    ("picture", n!("Picture patches")), ("fix", n!("Fixes")), ("other", n!("Other patches")), ("cheat", n!("Cheats"))];
/// A longer group of patches is folded.
const FOLD: usize = 6;

/// A game of one of the consoles.
pub(super) fn console_of(app: &App) -> Option<Console> {
    Console::of(app.other_source()?)
}

/// The discs a game can also be started from.
pub(super) fn discs_of(app: &App) -> Vec<u32> {
    if console_of(app) != Some(Console::Xbox360) {
        return Vec::new();
    }
    crate::bundle::console_game(app).map(|(_, k)| crate::xbox360::other_discs(&k)).unwrap_or_default()
}

impl Gui {
    /// Add the consoles' games at these places (opened, dropped, picked or given to Pogue); what has none stays in
    /// `paths`. A disc that is damaged or has no game gets a message.
    pub(super) fn take_console_games(&mut self, paths: &mut Vec<PathBuf>) {
        let mut found: Vec<(PathBuf, Vec<Console>)> = Vec::new();
        // (a CD's files dropped together with the .cue that names them are that one disc)
        let parts: std::collections::HashSet<PathBuf> = paths.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cue")))
            .filter(|p| matches!(look(p), Seen::Games(_))).flat_map(|p| cue_files(p)).collect();
        paths.retain(|p| !parts.contains(p));
        paths.retain(|p| {
            match self.looked.iter().find(|l| l.0 == *p).map_or_else(|| look(p), |l| l.1.clone()) {
                Seen::Games(all) => {
                    if p.is_dir() {
                        self.look_beside(p.clone());
                    }
                    found.push((p.clone(), all));
                }
                Seen::Damaged => self.banner(About::File(p.clone()), Level::Error, t!("{name}: {message}", name = file_name(p), message = t!("this disc image is damaged or incomplete"))),
                Seen::Empty => self.banner(About::File(p.clone()), Level::Error, t!("{name}: {message}", name = file_name(p), message = t!("no game was found on this disc"))),
                Seen::Bios => found.push((p.clone(), vec![Console::Ps2])),
                Seen::Firmware => found.push((p.clone(), vec![Console::Ps3])),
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

    /// Look for what else such a folder has, for Windows, Android and others.
    fn look_beside(&self, dir: PathBuf) {
        let ctx = self.jobs.ctx();
        std::thread::spawn(move || {
            let (more, asked) = crate::folders::beside_consoles(&dir);
            if !more.is_empty() || !asked.is_empty() {
                ctx.ui(crate::jobs::UiEvent::Beside { more, asked });
            }
        });
    }

    pub(super) fn beside_consoles(&mut self, more: Vec<PathBuf>, asked: Vec<(Console, PathBuf)>) {
        for c in Console::ALL {
            let places: Vec<PathBuf> = asked.iter().filter(|a| a.0 == c).map(|a| a.1.clone()).collect();
            if !places.is_empty() {
                self.add_console(c, places);
            }
        }
        self.open_paths(more);
    }

    /// What nothing in it says: those that play such games are asked, and it is opened with the answer.
    pub(super) fn ask_consoles(&mut self, p: PathBuf) {
        let (to, wake) = (self.asked.clone(), self.wake());
        std::thread::spawn(move || {
            let known = crate::consoles::who_knows(&p, false);
            to.lock().unwrap().push((p, known.map(|k| k.0)));
            wake();
        });
    }

    pub(super) fn add_console(&mut self, c: Console, places: Vec<PathBuf>) {
        if let Some(why) = c.unsupported() {
            self.banner(About::Topic(c.name()), Level::Warning, why);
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
            let update = c.installed();
            let title = if c.installed() { t!("Updating what {console} games run on", console = c.name()) } else { t!("Getting ready for {console} games", console = c.name()) };
            let id = self.jobs.spawn_cancellable(title, move |ctx| c.set_up(ctx));
            self.consoles[c as usize].job = Some(id);
            if update {
                self.ready.available.consoles.retain(|a| *a != c);
                self.show_update(|r| r.consoles[c as usize] = Some(id));
            }
        }
    }

    pub(super) fn consoles_poll(&mut self) {
        let asked = std::mem::take(&mut *self.asked.lock().unwrap());
        for (p, console) in asked {
            match console {
                Some(c) => self.add_console(c, vec![p]),
                None => self.open_one(p, true),
            }
        }
        for c in Console::ALL {
            let Some(id) = self.console_job(c) else { continue };
            if matches!(self.jobs.list.iter().find(|j| j.id == id).map(|j| &j.state), Some(JobState::Queued | JobState::Running)) {
                continue;
            }
            let ui = &mut self.consoles[c as usize];
            ui.job = None;
            ui.edit = None;
            ui.facts = None;
            ui.sizes.lock().unwrap().count_again();
            // (an update that failed leaves the games on what was there)
            if c.installed() {
                self.console_go_on(c);
                // (it may know what nothing else did)
                self.folders_glance();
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
        ui.label(match c {
            Console::Ps3 => t!("Pogue needs an extra part to play {console} games, and the console's own software, which comes from Sony. Both are downloaded once.", console = c.name()),
            _ => t!("Pogue needs a small extra part to play {console} games, downloaded once.", console = c.name()),
        });
        if c == Console::Ps2 && crate::ps2::all_bios().is_empty() {
            ui.label(t!("They also need the BIOS of a PlayStation 2, which you have to bring. Pogue looks for it in your Downloads folder, and else asks for it."));
        }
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

    /// Removing a game: with what it installed on the console's hard disk, if the player wants that.
    pub(super) fn console_remove_dialog(&mut self, ui: &mut egui::Ui, c: Console, app: &App, boxes: &mut super::removal::Boxes) -> Outcome {
        let title = self.title_of(app);
        ui.heading(t!("Remove {title} from the library?", title));
        ui.label(t!("Takes it out of the library, with its menu launcher and Steam shortcut."));
        self.removal_boxes(ui, &title, boxes, t!("Also move its saves to the Trash"));
        if let Some(size) = app.other.as_ref().and_then(|g| self.console_facts(c, g.native_id()).1) {
            let (what, about) = match c {
                // (the player installed them, and no game writes there)
                Console::Xbox360 => (t!("Also move its updates and extra content to the Trash ({size})", size = util::human_size(size)),
                                     t!("To play with them again, you have to install them again.")),
                _ => (t!("Also move what the game installed to the Trash ({size})", size = util::human_size(size)),
                      t!("The game makes it again when it's next started, and its updates and extra content have to be installed again. A few games keep their progress there.")),
            };
            super::check(ui, &mut boxes.ticked.installed, what).on_hover_text(about);
        }
        ui.add_space(8.0);
        self.remove_buttons(ui, app, boxes, t!("Remove"))
    }

    /// A game's options (the sidebar's, and the game menu's): saved as they change, for its next start.
    pub(super) fn console_options_ui(&mut self, ui: &mut egui::Ui, c: Console, app: &App) {
        let Some(id) = app.other.as_ref().map(|g| g.native_id().to_string()) else { return };
        if self.consoles[c as usize].edit.as_ref().is_none_or(|(i, ..)| *i != id) {
            let extras = Arc::new(Mutex::new(None));
            let (to, game, wake) = (extras.clone(), id.clone(), self.wake());
            std::thread::spawn(move || {
                let found = c.extras(&game);
                *to.lock().unwrap() = Some(found);
                wake();
            });
            self.consoles[c as usize].edit = Some((id.clone(), Options::load(c, &id), extras));
        }
        self.controller_ui(ui, app);
        let all = self.settings.net_on(crate::netlimit::On::Console(c));
        let Some((_, o, extras)) = self.consoles[c as usize].edit.as_mut() else { return };
        let mut changed = super::check(ui, &mut o.windowed, t!("Start in a window"))
            .on_hover_text(t!("Start in a window instead of full screen. F11 switches while playing.")).changed();
        changed |= super::net_choice(ui, &mut o.net, None, all);
        let setting = c.setting_size(&self.settings);
        if !c.runner().resolutions().is_empty() {
            let about = match c {
                Console::Xbox360 => t!("Higher is sharper, and more work for the graphics card. Automatic is 2x on a graphics card with enough memory, and the console's own on a processor's built-in graphics. If a game is slow, or something looks wrong in it, try the console's own resolution."),
                _ => t!("Higher is sharper, and more work for the graphics card. Automatic goes by the display on a graphics card with enough memory, and is the console's own on a processor's built-in graphics. If a game is slow, or something looks wrong in it, try the console's own resolution."),
            };
            changed |= size_ui(ui, c, &id, o, setting, about);
        }
        let extras = extras.lock().unwrap().clone();
        let choices = c.runner().choices();
        if !choices.is_empty() {
            let there = extras.clone().unwrap_or_default();
            let mine = |when: bool| choices.iter().filter(move |x| matches!(x.when, When::More | When::MoreOf(_)) == when);
            for x in mine(false).filter(|x| x.is_for(&there.known, &there.offered)) {
                changed |= if x.set == "resolution" { size_ui(ui, c, &id, o, setting, crate::i18n::tr(x.about)) } else { choice_ui(ui, &id, x, o) };
            }
            // (one that isn't as it was made isn't hidden)
            let open = mine(true).any(|x| o.set.contains_key(x.set)) || o.no_advice;
            egui::CollapsingHeader::new(t!("More options")).id_salt(("more", &id)).default_open(open).show(ui, |ui| {
                for x in mine(true).filter(|x| x.is_for(&there.known, &there.offered)) {
                    changed |= choice_ui(ui, &id, x, o);
                }
                if c == Console::Ps3 && extras.is_some() && crate::ps3::has_advice(&there.known) {
                    let mut on = !o.no_advice;
                    if super::check(ui, &mut on, t!("Settings made for this game")).on_hover_text(t!("Testers found that this game needs them. They count unless you choose something else above.")).changed() {
                        o.no_advice = !on;
                        changed = true;
                    }
                }
            });
        }
        let mut option = |on: &mut bool, name: &str, about: &str| changed |= super::check(ui, on, name).on_hover_text(about).changed();
        match c {
            Console::Xbox360 => option(&mut o.sharp, t!("Sharper textures"), t!("Roads, floors and walls stay sharp into the distance. In rare cases something looks wrong with it.")),
            Console::Xbox => {
                option(&mut o.widescreen, t!("Widescreen"), t!("Tells the game that the television is wide. Games that know what to do with that fill the screen, and others stay as they are or look stretched."));
                option(&mut o.fast_loading, t!("Faster loading"), t!("Reads the disc faster than the console could. A few games have trouble with it."));
            }
            _ => {}
        }
        if choices.is_empty() {
            option(&mut o.frame_rate, t!("Show the frame rate"), t!("In the top left corner of the game"));
            option(&mut o.vibration, t!("Controller vibration"), t!("Off, no controller shakes in this game"));
        }
        if c == Console::Xbox360 {
            option(&mut o.full_games, t!("Unlock full arcade games"), t!("For arcade games, and discs with arcade games on them, that start as a trial and offer to unlock the full game"));
        }
        if matches!(c, Console::Ps2 | Console::Ps3) && extras.as_ref().is_some_and(|e| !e.patches.is_empty()) {
            ui.dim(t!("Changes made by players can crash the game or harm its saves."));
        }
        if let Some(v) = extras.as_ref().map(|e| &e.patched_versions).filter(|v| !v.is_empty()) {
            ui.dim(tn!(v.len(), "There are patches for version {versions} of this game.", "There are patches for versions {versions} of this game.", versions = v.join(", ")));
        }
        for (kind, title) in KINDS {
            let some: Vec<&Patch> = extras.iter().flat_map(|e| &e.patches).filter(|p| p.kind == kind || (kind == "other" && KINDS.iter().all(|k| k.0 != p.kind))).collect();
            if some.is_empty() {
                continue;
            }
            ui.add_space(4.0);
            let title = RichText::new(crate::i18n::tr(title)).bold();
            let about = if kind == "cheat" { t!("They count from the game's next start.") } else { t!("Changes to this game made by its players. They count from its next start.") };
            let on = some.iter().filter(|p| o.has(p)).count();
            if some.len() > FOLD {
                // (one that is on isn't hidden)
                let group = egui::CollapsingHeader::new(title); // not translated: it is, above
                group.id_salt(("patches", &id, kind)).default_open(on > 0).show(ui, |ui| changed |= patch_checks(ui, &some, o))
                    .header_response.on_hover_text(about);
            } else {
                ui.label(title).on_hover_text(about);
                changed |= patch_checks(ui, &some, o);
            }
        }
        let failed = if changed { o.save(c, &id).err() } else { None };
        if let Some(e) = failed {
            self.banner(About::Options(id.to_string()), Level::Error, t!("Couldn't save the options: {e}", e));
        } else if changed {
            self.withdraw(&About::Options(id.to_string()));
        }
    }

    /// None until it is counted (away from the window's thread: a game may be a folder of many thousand files).
    pub(super) fn console_size(&mut self, c: Console, id: &str) -> Option<Option<u64>> {
        let sizes = &self.consoles[c as usize].sizes;
        let (known, count) = sizes.lock().unwrap().get(id.to_string());
        if !count {
            return known;
        }
        let (to, id, wake) = (sizes.clone(), id.to_string(), self.wake());
        std::thread::spawn(move || {
            let size = std::panic::catch_unwind(|| c.size(&id)).unwrap_or(None);
            to.lock().unwrap().counted(id, size);
            wake();
        });
        known
    }

    /// What the player should know about a game, and how much room it takes on the console's hard disk. Looked up again
    /// every few seconds: a game that was played changes both.
    pub(super) fn console_facts(&mut self, c: Console, id: &str) -> (Vec<String>, Option<u64>) {
        let wake = self.wake();
        let f = &mut self.consoles[c as usize].facts;
        // (on the side: what they are told by may be on a disk that takes its time)
        let old = f.as_ref().filter(|f| f.0 == id).map(|(_, now, at)| (now.lock().unwrap().clone(), at.elapsed()));
        if old.as_ref().is_none_or(|(now, at)| now.2 && *at > std::time::Duration::from_secs(10)) {
            // (what was known is shown until then)
            let to: Facts = Arc::new(Mutex::new(old.map(|(o, _)| (o.0, o.1, false)).unwrap_or_default()));
            *f = Some((id.to_string(), to.clone(), std::time::Instant::now()));
            let id = id.to_string();
            std::thread::spawn(move || {
                let new = std::panic::catch_unwind(|| (c.notes(&id), c.installed_size(&id))).unwrap_or_default();
                *to.lock().unwrap() = (new.0, new.1, true);
                wake();
            });
        }
        f.as_ref().map(|f| f.1.lock().unwrap().clone()).map(|f| (f.0, f.1)).unwrap_or_default()
    }

    /// Whether a game can be started: a PlayStation 2 game needs a BIOS, which is asked for. A game that takes minutes
    /// this time says so.
    pub(super) fn console_can_play(&mut self, a: &App) -> bool {
        let Some((c, g)) = console_of(a).zip(a.other.as_ref()) else { return true };
        if c == Console::Ps2 && c.installed() && crate::ps2::all_bios().is_empty() {
            self.ask_bios(Some(a.id()));
            return false;
        }
        if c.asks_first(g.native_id()) {
            self.ask(Dialog::Trust { app: a.clone() });
            return false;
        }
        if c == Console::Ps3 && c.installed() {
            if let Some(about) = crate::ps3::first_start(c, g.native_id()) {
                self.banner(About::Of("first start", a.play_key()), Level::Info, about);
            }
        }
        true
    }

    /// Ask for the BIOS PlayStation 2 games need, after a look in the Downloads folder; then start this game.
    pub(super) fn ask_bios(&mut self, play: Option<String>) {
        if self.dialog.iter().chain(&self.asks).any(|d| matches!(d, Dialog::Bios { .. })) {
            return;
        }
        let looked: Arc<Mutex<Option<String>>> = Default::default();
        if crate::ps2::all_bios().is_empty() {
            let (to, wake) = (looked.clone(), self.wake());
            std::thread::spawn(move || {
                let found = crate::ps2::find_bios(&[]);
                *to.lock().unwrap() = Some(found.unwrap_or_default());
                wake();
            });
        }
        self.ask(Dialog::Bios { play, looked });
    }

    pub(super) fn trust_dialog(&mut self, ui: &mut egui::Ui, a: &App) -> Outcome {
        ui.heading(t!("Do you trust this game?"));
        ui.label(t!("{title} is a program for Linux. When it runs, it can do whatever you can do on this computer. Start it only if you know where it comes from.", title = self.title_of(a)));
        ui.dim(t!("Pogue asks this once for each game."));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new(t!("Start it")).bold()).clicked() {
                if let Some((c, g)) = console_of(a).zip(a.other.as_ref()) {
                    match c.allow(g.native_id()) {
                        Ok(()) => self.play(a),
                        Err(e) => self.banner(About::Game(a.play_key()), Level::Error, e),
                    }
                }
                return Outcome::Close;
            }
            if ui.button(t!("Not now")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    pub(super) fn without_dialog(&mut self, ui: &mut egui::Ui, a: &App, asks: &crate::play::Asks) -> Outcome {
        let [question, missing, about] = crate::run_mode::without_text(&self.title_of(a), &asks.names);
        ui.heading(question);
        ui.label(missing);
        ui.label(about);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(t!("Start without them")).clicked() {
                let (app, several, ctx) = (a.clone(), asks.several, self.jobs.ctx());
                // (its disk may still not answer)
                std::thread::spawn(move || {
                    if let Some((c, k)) = crate::bundle::console_game(&app) {
                        c.go_without_extras(&k);
                    }
                    ctx.ui(crate::jobs::UiEvent::Start { id: app.id(), several });
                });
                return Outcome::Close;
            }
            if ui.button(RichText::new(t!("Not now")).bold()).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    pub(super) fn test_console_dialog(&mut self, which: &str) {
        let selected = self.selected.as_ref().and_then(|id| self.apps.iter().find(|a| &a.id() == id)).cloned();
        match (which, selected) {
            ("bios", _) => self.ask_bios(None),
            ("nearby", _) => self.open_nearby(None),
            ("lobby", Some(app)) => self.open_nearby(Some(app.id())),
            ("offer", _) => self.test_offer(),
            #[cfg(debug_assertions)]
            (w, _) if w.starts_with("family") => self.family_test(w),
            ("updates", _) => self.ask(Dialog::UpdatesFound { what: vec!["Pogue 9.9.9".into(), "wine-pogue".into()] }),
            ("trust", Some(app)) => self.ask(Dialog::Trust { app }),
            ("several", Some(app)) => self.ask_several(&app),
            ("earlier", Some(app)) => self.earlier_saves(&app),
            ("unpack", _) => self.ask(Dialog::Unpack { archives: vec![("/games/A game.zip".into(), 3 << 30, None)] }),
            ("without", Some(app)) => self.ask(Dialog::Without { app, asks: crate::play::Asks { names: vec!["Map Pack 1".into(), "Map Pack 2".into()], several: false } }),
            ("folders", _) => self.ask(Dialog::FromFolders { hidden: false }),
            ("export", Some(app)) => {
                let net = self.export_net(&app);
                self.ask(Dialog::Export { app, saves: true, net, appimage: false });
            }
            ("play", Some(app)) => self.play(&app),
            ("remove", Some(app)) => self.ask(match app.is_uwp() {
                true => Dialog::Uninstall { boxes: self.boxes_for_test(&app), app },
                false => Dialog::RemoveOther { boxes: self.boxes_for_test(&app), app },
            }),
            _ => for c in [Console::Ps2, Console::Ps3] {
                self.ask(Dialog::ConsoleFirst { console: c, places: vec!["/games/A game.iso".into()], size: c.download_size() });
            },
        }
    }

    pub(super) fn bios_dialog(&mut self, ui: &mut egui::Ui, play: &Option<String>, looked: &Arc<Mutex<Option<String>>>) -> Outcome {
        let all = crate::ps2::all_bios();
        let looked = looked.lock().unwrap().clone();
        ui.heading(t!("The PlayStation 2 BIOS"));
        if !all.is_empty() {
            match looked.filter(|l| !l.is_empty()) {
                Some(found) => ui.label(found),
                None => ui.label(t!("The PlayStation 2 BIOS is in place ({names})", names = all.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(", "))),
            };
            ui.add_space(8.0);
            return ui.horizontal(|ui| {
                let game = play.as_ref().and_then(|id| self.apps.iter().find(|a| &a.id() == id).cloned());
                if let Some(a) = game {
                    if ui.button(RichText::new(t!("Play")).bold()).clicked() {
                        self.play(&a);
                        return Outcome::Close;
                    }
                }
                if ui.button(t!("Close")).clicked() { Outcome::Close } else { Outcome::Keep }
            }).inner;
        }
        ui.label(t!("PlayStation 2 games need the BIOS of a PlayStation 2, a file only you can bring. Drop yours on this window, its file or the folder it is in, or choose it here."));
        ui.dim(t!("Pogue makes a copy of its own and leaves yours where it is. One is enough for every game."));
        ui.horizontal(|ui| if looked.is_none() {
            super::shade::turning(ui, None);
            ui.dim(t!("Looking in your Downloads folder…"));
        } else {
            ui.dim(t!("There is none in your Downloads folder."));
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new(t!("Choose the file…")).bold()).clicked() {
                self.pick(super::Pick::ConsoleFile);
            }
            if ui.button(t!("Choose its folder…")).clicked() {
                self.pick(super::Pick::ConsoleFolder);
            }
            if ui.button(t!("Not now")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    /// The resolution of each console's games, of those that are set up.
    fn resolution_settings(&mut self, ui: &mut egui::Ui) -> bool {
        let here: Vec<Console> = Console::ALL.into_iter().filter(|c| c.installed() && !c.sizes().is_empty()).collect();
        if here.is_empty() {
            return false;
        }
        let mut changed = false;
        super::theme::headline(ui, t!("Resolution"));
        egui::Grid::new("console_resolutions").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            for c in here {
                let sizes = c.sizes();
                let before = c.setting_size(&self.settings);
                let mut now = before;
                ui.label(c.label());
                egui::ComboBox::from_id_salt(("console_resolution", c.source().key())).width(super::theme::fits(ui, 220.0)).selected_text(size_name(&sizes, now)).list(ui, |ui| {
                    for (v, _) in &sizes {
                        ui.selectable_value(&mut now, *v, size_name(&sizes, v));
                    }
                });
                ui.end_row();
                if now != before {
                    c.set_setting_size(&mut self.settings, now);
                    changed = true;
                }
            }
        });
        ui.dim(t!("For every game of the console, from its next start, unless the game's own options say otherwise. If games are slow, try the console's own resolution."));
        ui.add_space(6.0);
        changed
    }

    /// Settings' section for the consoles: their resolution, what the PlayStations need, and the graphics card.
    pub(super) fn playstation_settings(&mut self, ui: &mut egui::Ui) {
        let mut changed = self.resolution_settings(ui);
        if two_graphics_cards() {
            super::theme::headline(ui, t!("Graphics card"));
            ui.horizontal(|ui| {
                changed |= super::theme::radio(ui, &mut self.settings.playstation_saves_power, false, t!("The fast one")).changed();
                changed |= super::theme::radio(ui, &mut self.settings.playstation_saves_power, true, t!("The one that saves power")).changed();
            });
            ui.dim(t!("For the games of the PlayStation and most other consoles, from their next start. The one that saves power makes a laptop last longer and is slower."));
            ui.add_space(6.0);
        }
        if Console::Ps2.installed() {
            super::theme::headline(ui, t!("The PlayStation 2 BIOS"));
            let all = crate::ps2::all_bios();
            for b in &all {
                ui.horizontal(|ui| {
                    ui.label(&b.name);
                    if ui.button(t!("Remove")).on_hover_text(t!("Deletes Pogue's copy. Your own file stays.")).clicked() {
                        if let Err(e) = crate::ps2::remove_bios(&b.id) {
                            self.banner(About::Topic("bios"), Level::Error, e);
                        }
                    }
                });
            }
            ui.dim(if all.is_empty() { t!("There is none yet, and PlayStation 2 games need one.") } else { t!("One is enough. With several, each game gets the one from its own part of the world.") });
            if ui.button(t!("Add a BIOS…")).clicked() {
                self.pick(super::Pick::ConsoleFile);
            }
            ui.add_space(6.0);
        }
        if Console::Ps3.installed() {
            ui.label(RichText::new("PlayStation 3").bold()); // not translated: product name
            changed |= super::check(ui, &mut self.settings.playstation_circle, t!("Circle confirms, and cross goes back"))
                .on_hover_text(t!("As on Japanese consoles. Games made elsewhere may not follow it.")).changed();
            if let Some(t) = crate::ps3::advice_from() {
                ui.dim(t!("Settings made for each game are used by themselves. The last ones came: {when}", when = util::human_when(t)));
            }
            ui.add_space(6.0);
        }
        if ![Console::Psx, Console::Ps2, Console::Ps3].iter().any(|c| c.installed()) {
            ui.label(t!("PlayStation games aren't set up yet: drop one on Pogue."));
        }
        if changed {
            self.settings.save();
        }
    }

    /// The controllers plugged in (None: not looked for yet).
    fn plugged_in(&mut self, ui: &egui::Ui, c: Console) -> Option<Vec<Controller>> {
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
        found
    }

    /// Whether a game can be started for several players at this computer.
    pub(super) fn offers_several(&self, a: &App) -> bool {
        console_of(a).map_or_else(|| self.runs_twice(a), |c| c.most_instances(&self.settings) > 1)
    }

    /// Ask how many play, and with what.
    pub(super) fn ask_several(&mut self, a: &App) {
        self.look_at_pads(a);
        let Some(id) = a.other.as_ref().map(|g| g.native_id().to_string()) else { return };
        let Some(c) = console_of(a) else {
            let seats = Seats { count: 2, devices: self.pads_choice().devices.clone() };
            self.dialog = Some(Dialog::Several(Several { app: a.clone(), console: None, seats, id, not_yet: Arc::new(Mutex::new(Some(None))), know: Arc::new(Mutex::new(crate::netlimit::not_nearby(a))), focused: false }));
            return;
        };
        let not_yet: Arc<Mutex<Option<Option<(String, bool)>>>> = Default::default();
        let know: Arc<Mutex<Option<String>>> = Default::default();
        let (to, tell, wake, game) = (not_yet.clone(), know.clone(), self.wake(), id.clone());
        std::thread::spawn(move || {
            let why = instances::not_yet(c, &game);
            *tell.lock().unwrap() = c.known(&game).and_then(|k| c.runner().before_several(&c.data(), &k));
            *to.lock().unwrap() = Some(why);
            wake();
        });
        self.dialog = Some(Dialog::Several(Several { app: a.clone(), console: Some(c), seats: Seats::load(c, &id), id, not_yet, know, focused: false }));
    }

    pub(super) fn several_dialog(&mut self, ui: &mut egui::Ui, s: &mut Several) -> Outcome {
        let c = s.console;
        let pads = self.pads_of(ui, &s.app);
        let found = c.map_or(pads, |c| self.plugged_in(ui, c));
        let plugged = found.clone().unwrap_or_default();
        let most = c.map_or(2, |c| c.most_instances(&self.settings).max(2));
        ui.heading(t!("{title} for several players", title = self.title_of(&s.app)));
        let apart = self.pads_choice().windows && !crate::arcade::is_on();
        ui.label(match c.filter(|_| !apart) {
            None => t!("Everyone gets a copy of the game in a window of their own. You then meet in the game's own menu for playing with others, so the game needs to have one."),
            Some(Console::Xbox | Console::Xbox360) => t!("Everyone gets a console and a part of the screen of their own. You then meet in the game's own System Link menu, so the game needs to have one."),
            Some(Console::Psx) => t!("Everyone gets a console and a part of the screen of their own. You then meet in the game's own link cable menu, so the game needs to have one."),
            Some(Console::Ps2 | Console::Ps3) => t!("Everyone gets a console and a part of the screen of their own. You then meet in the game's own LAN menu, so the game needs to have one."),
            _ => t!("Everyone gets a console and a part of the screen of their own. You then meet in the game's own menu for playing with others, so the game needs to have one."),
        });
        if most > 2 {
            ui.horizontal(|ui| {
                ui.label(t!("Players"));
                for n in 2..=most {
                    if ui.add(super::theme::choice(RichText::new(n.to_string()).size(super::theme::LARGE), s.seats.count == n).min_size(egui::vec2(46.0, super::theme::HIGH))).clicked() {
                        s.seats.count = n;
                    }
                }
            });
        }
        let keyboard = Controller { id: KEYBOARD.into(), name: t!("Keyboard and mouse").into() };
        let all: Vec<&Controller> = plugged.iter().chain([&keyboard]).collect();
        let who = s.seats.who(&plugged);
        let mut chosen = None;
        egui::Grid::new("several").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            for (i, has) in who.iter().enumerate() {
                ui.label(t!("Player {n}", n = i + 1));
                let shown = has.as_ref().and_then(|h| all.iter().find(|d| d.id == *h)).map_or_else(|| t!("Nothing left").to_string(), |d| device_name(d, &all));
                let list = egui::ComboBox::from_id_salt(("several", i)).width(super::theme::fits(ui, 300.0)).selected_text(shown).list(ui, |ui| {
                    for d in &all {
                        if ui.selectable_label(has.as_ref() == Some(&d.id), device_name(d, &all)).clicked() {
                            chosen = Some((i, d.id.clone()));
                        }
                    }
                });
                // (a list chosen from with keys or a controller stays open by itself)
                if chosen.as_ref().is_some_and(|c| c.0 == i) {
                    ui.memory_mut(|m| m.close_popup());
                    list.response.request_focus();
                }
                ui.end_row();
            }
        });
        if let Some((i, device)) = chosen {
            s.seats.choose(i, &device, &plugged);
        }
        let enough = who.iter().all(|w| w.is_some());
        if found.is_none() {
            ui.dim(t!("Looking for controllers…"));
        } else if !enough {
            ui.colored_label(super::theme::red(ui), if s.seats.count > 2 { t!("There aren't enough controllers: plug in another one, or choose fewer players.") } else { t!("There aren't enough controllers: plug one in.") });
        }
        let can_part = c.is_some() && !crate::arcade::is_on();
        if can_part {
            super::check(ui, &mut self.pads_choice().windows, t!("Each in a window of their own"));
        }
        ui.dim(t!("Player 1 has your saves. The others have saves of their own, kept for the next time."));
        let not_yet = s.not_yet.lock().unwrap().clone();
        let mut update = false;
        if let Some(Some(why)) = &not_yet {
            super::banner_frame(ui, Level::Warning, |ui| {
                ui.add(egui::Label::new(&why.0).wrap());
                update = why.1 && ui.button(t!("Update")).clicked();
            });
        }
        if let Some(what) = s.know.lock().unwrap().as_ref() {
            super::banner_frame(ui, Level::Warning, |ui| {
                ui.add(egui::Label::new(what).wrap());
            });
        }
        if update {
            c.into_iter().for_each(|c| self.console_set_up(c));
            return Outcome::Close;
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let ready = enough && found.is_some() && not_yet == Some(None);
            let play = ui.add_enabled(ready, egui::Button::new(RichText::new(t!("▶  Play")).bold()));
            if ready && !std::mem::replace(&mut s.focused, ready) {
                play.request_focus();
            }
            if play.clicked() {
                // (what each of them has now is what they chose)
                s.seats.settle(who.clone());
                match c {
                    Some(c) => match s.seats.save(c, &s.id) {
                        Ok(()) => self.withdraw(&About::Options(s.id.to_string())),
                        Err(e) => self.banner(About::Options(s.id.to_string()), Level::Error, t!("Couldn't save the options: {e}", e)),
                    },
                    None => self.pads_choice().devices = s.seats.devices.clone(),
                }
                self.save_pads();
                if c.is_none() || can_part && self.pads_choice().windows {
                    self.start_each(&s.app, &who);
                } else {
                    self.start(&s.app, true);
                }
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    /// Settings' section for what few need.
    pub(super) fn advanced_settings(&mut self, ui: &mut egui::Ui) {
        if crate::runners::exist_here() {
            super::theme::headline(ui, t!("Windows games"));
            self.default_runner_settings(ui);
            ui.add_space(4.0);
        }
        super::theme::headline(ui, t!("Several players at this computer"));
        let mut changed = super::check(ui, &mut self.settings.spread_instances, t!("Spread the players over all screens")).changed();
        ui.dim(t!("As evenly as possible. Turned off, they all share one screen: the one Pogue is on, or the main one where the desktop doesn't tell Pogue which that is."));
        ui.add_space(4.0);
        changed |= super::check(ui, &mut self.settings.heavy_instances, t!("Xbox 360 and PlayStation 3 games too")).changed();
        ui.dim(t!("These consoles ask a lot of the computer, and once more for every player: even with two, large games can be too slow on a fast laptop."));
        if changed {
            self.settings.save();
        }
        ui.add_space(8.0);
        self.arcade_settings(ui);
    }

    /// In the Network section: the computers the player names, for console games and for Pogue itself.
    pub(super) fn peers_settings(&mut self, ui: &mut egui::Ui) {
        super::theme::headline(ui, t!("Computers that aren't found"));
        ui.label(t!("Console games find other computers in your network, and in most VPNs, by themselves. If one isn't found, enter its address or name here."));
        let changed = ui.add(egui::TextEdit::singleline(&mut self.settings.lan_peers).hint_text("192.168.1.20, my-other-pc").desired_width((ui.available_width() - 24.0).min(420.0)).roomy()).changed(); // not translated: examples of an address and a name
        match instances::peers(&self.settings.lan_peers) {
            Err(why) => {
                ui.colored_label(super::theme::red(ui), why);
                ui.dim(t!("The list isn't used until this is right."));
            }
            Ok(_) => {
                ui.dim(t!("Put commas between several. It counts for the games of every console, from their next start."));
            }
        }
        if changed {
            self.settings.save();
        }
    }

    /// Who plays with what: each controller plugged in, and the keyboard, given to a player.
    pub(super) fn players_ui(&mut self, ui: &mut egui::Ui, c: Console) {
        let found = self.plugged_in(ui, c);
        let players = self.consoles[c as usize].players.get_or_insert_with(|| Players::load(c));
        let mut changed = false;
        ui.dim(t!("Everything is player 1's unless you change it here. This counts for every {console} game, from its next start.", console = c.name()));
        let keyboard = Controller { id: KEYBOARD.into(), name: t!("Keyboard").into() };
        let all: Vec<&Controller> = found.iter().flatten().chain([&keyboard]).collect();
        const CHOICE: f32 = 104.0;
        let width = (ui.available_width() - CHOICE - 14.0 - 2.0 * super::theme::BUTTON_PAD.x).max(80.0);
        egui::Grid::new("players").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
            for d in &all {
                let name = device_name(d, &all);
                ui.allocate_ui_with_layout(egui::vec2(width, ui.spacing().interact_size.y), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(width);
                    ui.add(egui::Label::new(&name).truncate()).on_hover_text(&name);
                });
                let before = players.of(&d.id);
                let mut now = before;
                egui::ComboBox::from_id_salt(("player", &d.id)).width(super::theme::fits(ui, CHOICE)).selected_text(t!("Player {n}", n = now)).list(ui, |ui| {
                    for n in 1..=c.runner().players() {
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
            self.banner(About::Options(c.name().into()), Level::Error, t!("Couldn't save the options: {e}", e));
        } else if changed {
            self.withdraw(&About::Options(c.name().into()));
        }
    }
}

/// One of a game's options: a box to tick, or a list to choose from.
fn choice_ui(ui: &mut egui::Ui, game: &str, x: &Choice, o: &mut Options) -> bool {
    let (name, about) = (crate::i18n::tr(x.name), crate::i18n::tr(x.about));
    let before = x.value(o);
    let mut now = before;
    if x.is_switch() {
        // (ticked means on, whichever of the two the runner has by itself)
        let ticked = |v: &str| if x.values[0].0 == "on" { v == "on" } else { v != x.values[0].0 };
        let mut on = ticked(before);
        if super::check(ui, &mut on, name).on_hover_text(about).changed() {
            now = x.values.iter().find(|v| ticked(v.0) == on).map_or(before, |v| v.0);
        }
    } else {
        ui.horizontal(|ui| {
            ui.label(name);
            let shown = x.values.iter().find(|v| v.0 == before).map_or("", |v| v.1);
            egui::ComboBox::from_id_salt((x.set, game)).width(super::theme::fits(ui, 120.0)).selected_text(crate::i18n::tr(shown)).list(ui, |ui| {
                for (v, name) in x.values {
                    ui.selectable_value(&mut now, *v, crate::i18n::tr(name));
                }
            });
        }).response.on_hover_text(about);
    }
    if now != before {
        x.choose(o, now);
    }
    now != before
}

/// What a size of a console's is called.
fn size_name(sizes: &[(&'static str, &'static str)], size: &str) -> &'static str {
    crate::i18n::tr(sizes.iter().find(|s| s.0 == size).map_or("", |s| s.1))
}

/// A game's resolution: as the console's `setting`, or one of its own.
fn size_ui(ui: &mut egui::Ui, c: Console, game: &str, o: &mut Options, setting: &str, about: &str) -> bool {
    let sizes = c.sizes();
    let as_setting = t!("As in Settings: {size}", size = size_name(&sizes, setting));
    let before = c.own_size(o);
    let mut now = before;
    // (on a line of its own, wrapped: its names are long, and the sidebar is narrow)
    ui.vertical(|ui| {
        ui.label(t!("Resolution"));
        let shown = now.map_or_else(|| as_setting.clone(), |v| size_name(&sizes, v).to_string());
        egui::ComboBox::from_id_salt(("resolution", game)).width(super::theme::fits(ui, f32::INFINITY)).selected_text(shown).list(ui, |ui| {
            ui.selectable_value(&mut now, None, as_setting.as_str());
            for (v, _) in &sizes {
                ui.selectable_value(&mut now, Some(*v), size_name(&sizes, v));
            }
        });
    }).response.on_hover_text(about);
    if now != before {
        c.set_own_size(o, now);
    }
    now != before
}

/// A controller's name. Two of the same kind are told apart by their number.
pub(super) fn device_name(d: &Controller, all: &[&Controller]) -> String {
    let alike = all.iter().filter(|o| o.name == d.name).count() > 1;
    let nth = all.iter().take_while(|o| o.id != d.id).filter(|o| o.name == d.name).count() + 1;
    if alike { format!("{} ({nth})", d.name) } else { d.name.clone() }
}

fn two_graphics_cards() -> bool {
    static MANY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *MANY.get_or_init(|| std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten().filter(|d| d.file_name().to_string_lossy().starts_with("renderD")).count() > 1)
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_string()
}

/// A line for each patch, to turn it on or off. Its name and description are its author's, in English.
fn patch_checks(ui: &mut egui::Ui, patches: &[&Patch], o: &mut Options) -> bool {
    let mut changed = false;
    for p in patches {
        let mut is_on = o.has(p);
        let r = super::check(ui, &mut is_on, &p.name);
        let r = if p.description.is_empty() { r } else { r.on_hover_text(&p.description) };
        if r.changed() {
            changed = true;
            if is_on {
                // (they change the same thing)
                for other in patches.iter().filter(|x| !p.group.is_empty() && x.group == p.group) {
                    o.turn(other, false);
                }
            }
            o.turn(p, is_on);
        }
        if is_on && !p.values.is_empty() {
            ui.indent(("values", &p.name), |ui| for v in &p.values {
                changed |= patch_value(ui, p, v, o);
            });
        }
    }
    changed
}

/// Something to choose in a patch that is on.
fn patch_value(ui: &mut egui::Ui, p: &Patch, v: &PatchValue, o: &mut Options) -> bool {
    let chosen = o.patch_values.get(&p.name).and_then(|all| all.get(&v.name)).cloned();
    let mut now = chosen.clone();
    ui.horizontal(|ui| {
        ui.label(&v.name);
        if v.choices.is_empty() {
            let before: f64 = chosen.as_ref().and_then(|c| c.parse().ok()).unwrap_or(v.default);
            let (mut n, whole) = (before, v.whole);
            let range = v.min.unwrap_or(f64::MIN)..=v.max.unwrap_or(f64::MAX);
            ui.add(egui::DragValue::new(&mut n).range(range).speed(if whole { 1.0 } else { 0.01 }).max_decimals(if whole { 0 } else { 4 }));
            if n != before {
                now = Some(if whole { n.round() } else { n }).filter(|n| *n != v.default).map(|n| n.to_string());
            }
        } else {
            let first = v.choices.iter().find(|c| c.value == v.default).unwrap_or(&v.choices[0]);
            let shown = v.choices.iter().find(|c| Some(&c.name) == chosen.as_ref()).unwrap_or(first);
            egui::ComboBox::from_id_salt(("value", &p.name, &v.name)).width(super::theme::fits(ui, 120.0)).selected_text(&shown.name).list(ui, |ui| {
                for c in &v.choices {
                    if ui.selectable_label(c.name == shown.name, &c.name).clicked() {
                        now = Some(c.name.clone()).filter(|_| c.name != first.name);
                    }
                }
            });
        }
    });
    if now == chosen {
        return false;
    }
    let all = o.patch_values.entry(p.name.clone()).or_default();
    match now {
        Some(n) => all.insert(v.name.clone(), n),
        None => all.remove(&v.name),
    };
    o.patch_values.retain(|_, all| !all.is_empty());
    true
}
