//! Library folders in the window: choosing them in Settings, giving what they have to the library as it is found, and the
//! list of what can be installed from them. The looking is folders.rs's.
use super::notes::About;
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::{Dim, Gui, Level, Pick};
use crate::consoles::Console;
use crate::folders::{self, Kept, Status, Took, Watched};
use crate::jobs::UiEvent;
use crate::playable;
use crate::util;
use eframe::egui::{self, RichText};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The library is read again this often while many games are added.
const REFRESH: Duration = Duration::from_secs(3);
/// Coming back to the window looks at network folders again, if that was longer ago than this.
const LOOK_AGAIN: Duration = Duration::from_secs(60);

enum Told {
    Status(PathBuf, Status),
    /// What became of one place, and the names of its new games.
    Took(Took, Vec<String>),
    Added,
}

pub(super) struct Folders {
    list: Vec<Watched>,
    tx: Sender<Told>,
    rx: Receiver<Told>,
    kept: Kept,
    /// Games are being added.
    adding: bool,
    /// Given to the library, until the folder's thread says so too.
    given: HashSet<PathBuf>,
    new: Vec<String>,
    refreshed: Option<Instant>,
    looked: Option<Instant>,
    /// The player asked for a look.
    asked: Option<Instant>,
    /// Archives that wait to be unpacked, and whether some are being unpacked.
    archives: Arc<Mutex<(VecDeque<PathBuf>, bool)>>,
    /// What was known of which games can be played, and those that were to be and couldn't.
    playable: u64,
    refused: HashSet<String>,
    store: Store,
}

/// Installing the folders' Store games, one at a time.
#[derive(Default)]
struct Store {
    /// A place being looked at.
    look: Option<Receiver<(PathBuf, Option<crate::store_games::Game>)>>,
    /// The install under way: its job, place and version.
    job: Option<(usize, PathBuf, String)>,
    /// Places that aren't to be installed, as far as this run of Pogue goes.
    passed: HashSet<PathBuf>,
}

impl Default for Folders {
    fn default() -> Self {
        let (tx, rx) = channel();
        Folders { list: Vec::new(), tx, rx, kept: Kept::load(), adding: false, given: HashSet::new(), new: Vec::new(), refreshed: None, looked: None, asked: None, archives: Default::default(), playable: 0, refused: HashSet::new(), store: Default::default() }
    }
}

impl Folders {
    /// What can be installed: those shown, and those put away.
    fn installable(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let installing = self.store.job.as_ref().map(|j| j.1.as_path());
        self.list.iter().flat_map(|w| w.status.install.iter().cloned()).filter(|p| Some(p.as_path()) != installing).partition(|p| !self.kept.hidden.contains(p))
    }
}

/// Why a folder can't be chosen beside those there are, and those it takes the place of.
fn fits(new: &Path, list: &[PathBuf]) -> Result<Vec<PathBuf>, PathBuf> {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let n = real(new);
    if let Some(outer) = list.iter().find(|l| n.starts_with(real(l))) {
        return Err(outer.clone());
    }
    Ok(list.iter().filter(|l| real(l).starts_with(&n)).cloned().collect())
}

impl Gui {
    /// Follow the folders the settings name.
    pub(super) fn folders_follow(&mut self) {
        let mut wanted = self.settings.library_folders.clone();
        wanted.extend(self.games_folder_watched());
        self.folders.list.retain(|w| wanted.contains(&w.root));
        for root in wanted {
            if self.folders.list.iter().any(|w| w.root == root) {
                continue;
            }
            let (tx, wake) = (self.folders.tx.clone(), self.wake());
            let told = move |root, status| {
                let _ = tx.send(Told::Status(root, status));
                wake();
            };
            match Watched::new(root.clone(), told) {
                Ok(w) => self.folders.list.push(w),
                Err(e) => self.banner(About::File(root.clone()), Level::Error, t!("{name}: {message}", name = root.display(), message = e)),
            }
        }
        self.playable_follow();
    }

    /// The folder for new games, if it has to be looked through beside those the player named. (A station's games are what
    /// its desk sends.)
    fn games_folder_watched(&self) -> Option<PathBuf> {
        let dir = self.settings.games_dir();
        let watched = self.settings.watch_games_folder && !crate::arcade::is_on() && fits(&dir, &self.settings.library_folders).is_ok();
        watched.then_some(dir)
    }

    /// Its folders for the consoles are made, in the background.
    pub(super) fn games_folder_at_start(&self) {
        if !crate::arcade::is_on() {
            let dir = self.settings.games_dir();
            std::thread::spawn(move || crate::gamesdir::make(&dir));
        }
    }

    pub(super) fn folder_chosen(&mut self, p: PathBuf) {
        let in_games = self.games_folder_watched().filter(|g| fits(&p, std::slice::from_ref(g)).is_err());
        match in_games.map_or_else(|| fits(&p, &self.settings.library_folders), Err) {
            Err(outer) if outer == p => self.banner(About::File(p.clone()), Level::Info, t!("{folder} is looked through already.", folder = p.display())),
            Err(outer) => self.banner(About::File(p.clone()), Level::Info, t!("{folder} is looked through already, with {outer}.", folder = p.display(), outer = outer.display())),
            Ok(inner) => {
                self.settings.library_folders.retain(|l| !inner.contains(l));
                self.settings.library_folders.push(p);
                self.settings.save();
                self.folders_follow();
            }
        }
    }

    pub(super) fn folders_poll(&mut self) {
        let told: Vec<Told> = self.folders.rx.try_iter().collect();
        let mut finished = false;
        for t in told {
            match t {
                Told::Status(root, status) => {
                    if let Some(w) = self.folders.list.iter_mut().find(|w| w.root == root) {
                        w.status = status;
                    }
                    let there: std::collections::HashSet<&Path> = self.folders.list.iter().flat_map(|w| &w.status.games).map(|g| g.0.as_path()).collect();
                    self.folders.given.retain(|p| there.contains(p.as_path()));
                }
                Told::Took(t, new) => {
                    self.folders.list.iter().for_each(|w| w.took(t.clone()));
                    // (a game that only moved is read again too)
                    let changed = !t.ids.is_empty();
                    self.folders.new.extend(new);
                    if changed && self.folders.refreshed.is_none_or(|r| r.elapsed() > REFRESH) {
                        self.folders.refreshed = Some(Instant::now());
                        self.scan_others();
                    }
                }
                Told::Added => {
                    self.folders.adding = false;
                    finished = true;
                }
            }
        }
        if !self.folders.adding {
            self.folders_add();
        }
        self.store_games_install();
        if finished && !self.folders.adding {
            self.folders.refreshed = None;
            self.scan_others();
            match std::mem::take(&mut self.folders.new).as_slice() {
                [] => {}
                [title] => self.banner(About::Topic("added"), Level::Success, t!("{title} was added from your folders", title)),
                all => self.banner(About::Topic("added"), Level::Success, tn!(all.len(), "{n} game was added from your folders", "{n} games were added from your folders")),
            }
        }
        // back at the window: another computer may have changed what is in a network folder
        if self.had_focus && self.folders.looked.is_none_or(|l| l.elapsed() > LOOK_AGAIN) {
            if self.folders.looked.is_some() {
                self.folders.list.iter().filter(|w| w.status.network).for_each(|w| w.look(false));
                playable::look_at_shares();
            }
            self.folders.looked = Some(Instant::now());
        }
    }

    /// Windows Store games in the folders are installed without asking, as the Install button would: one at a time, not
    /// while a game runs, and only what isn't in the library, and wasn't removed, hidden or tried before.
    fn store_games_install(&mut self) {
        if let Some((job, path, version)) = self.folders.store.job.clone() {
            let state = self.jobs.list.iter().find(|j| j.id == job).map(|j| &j.state);
            if matches!(state, Some(crate::jobs::JobState::Queued | crate::jobs::JobState::Running)) {
                return;
            }
            let failed = matches!(state, Some(crate::jobs::JobState::Failed(_)));
            Kept::change(|k| {
                k.tried.insert(path.clone(), version);
                // (one that failed stays in the list, to be tried by hand)
                if !failed {
                    k.hidden.insert(path.clone());
                }
            });
            self.folders.kept = Kept::load();
            self.folders.store.job = None;
            // (the next is decided by the library as it is with this one)
            self.uwp_read = false;
            self.reload_apps(None);
            return;
        }
        let may = self.arcade.is_none() && !crate::arcade::is_on() && self.rt.installed() && self.runtime_job.is_none() && self.uwp_read && !self.apps_loading
            && self.apps_error.is_none() && !self.jobs.busy() && self.starting.is_empty() && self.running.is_empty() && !folders::is_playing();
        if !may {
            return;
        }
        if let Some(look) = &self.folders.store.look {
            let Ok((path, game)) = look.try_recv() else { return };
            self.folders.store.look = None;
            match game {
                Some(g) => self.store_game_found(path, g),
                None => {
                    self.folders.store.passed.insert(path);
                }
            }
            return;
        }
        let (shown, _) = self.folders.installable();
        let next = shown.into_iter().filter(|p| !self.folders.store.passed.contains(p) && !self.store_game_removed(p))
            .min_by_key(|p| (crate::store_games::rank(p), p.clone()));
        let Some(path) = next else { return };
        let (tx, rx) = channel();
        let wake = self.wake();
        std::thread::spawn(move || {
            let game = std::panic::catch_unwind(|| crate::store_games::look(&path)).unwrap_or_default();
            let _ = tx.send((path, game));
            wake();
        });
        self.folders.store.look = Some(rx);
    }

    fn store_game_removed(&self, p: &Path) -> bool {
        let at = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        self.folders.kept.removed.iter().any(|r| r.0 == folders::STORE && (Path::new(&r.1) == at || at.starts_with(&r.1)))
    }

    fn store_game_found(&mut self, path: PathBuf, g: crate::store_games::Game) {
        let (name, version) = (g.info.name.clone(), g.info.version.clone());
        let existing: Vec<crate::apps::App> = self.apps.iter().filter(|a| a.name.eq_ignore_ascii_case(&name)).cloned().collect();
        let slot = crate::install::slot_for(&version);
        if existing.iter().any(|a| a.version.as_deref() == Some(version.as_str()) || a.versions.iter().any(|v| v.slot == slot)) {
            // here already: it isn't offered either
            Kept::change(|k| {
                k.hidden.insert(path);
            });
            self.folders.kept = Kept::load();
            return;
        }
        if self.folders.kept.tried.get(&path) == Some(&version) {
            self.folders.store.passed.insert(path);
            return;
        }
        // another version beside one that is here has its own prefix and saves
        let (slot, home) = self.plan_setup(&existing, &name, &version, None);
        // (a package file is unpacked into the folder of games)
        let to = match path.is_file() {
            true => self.settings.games_dir(),
            false => home.clone().unwrap_or_else(crate::paths::uwp_data),
        };
        let there = to.ancestors().find(|p| p.exists()).unwrap_or(Path::new("/"));
        let need = g.copies.saturating_add(crate::store_games::SPARE);
        if g.copies > 0 && crate::bundle::free_space(there).is_some_and(|free| free < need) {
            let free = crate::bundle::free_space(there).unwrap_or(0);
            if !self.folders.kept.no_room.contains(&path) {
                Kept::change(|k| {
                    k.no_room.insert(path.clone());
                });
                self.folders.kept = Kept::load();
                self.banner(About::File(path.clone()), Level::Warning, t!("There isn't room to install {title}: it takes about {size}, and {free} are free.",
                    title = g.info.display_name, size = util::human_size(need), free = util::human_size(free)));
            }
            self.folders.store.passed.insert(path);
            return;
        }
        let source = crate::store_games::source(&path);
        // (no launcher of a version beside the first: it would be named like its)
        let launcher = self.settings.install_launcher && home.is_none();
        let id = self.queue_setup(source, name, slot, home, launcher, None);
        self.install_banner(id, &g.info.display_name, &version);
        self.folders.store.job = Some((id, path, version));
    }

    /// The next games of one kind that wait, once what they run on is here.
    fn folders_add(&mut self) {
        let mut waiting: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        for (p, k) in self.folders.list.iter().flat_map(|w| &w.status.games).filter(|(p, _)| !self.folders.given.contains(p)) {
            waiting.entry(k.clone()).or_default().push(p.clone());
        }
        let ready = |k: &String| match crate::others::Source::from_key(k).and_then(Console::of) {
            Some(c) => c.installed() && self.console_job(c).is_none(),
            None => k.starts_with(folders::WIN) && self.rt.installed(),
        };
        let Some((key, places)) = waiting.into_iter().find(|(k, _)| ready(k)) else { return };
        let bios = if key == Console::Ps2.source().key() { self.folders.list.iter().flat_map(|w| w.status.bios.clone()).collect() } else { Vec::new() };
        self.folders.given.extend(places.iter().cloned());
        self.folders.adding = true;
        let (tx, wake, rt) = (self.folders.tx.clone(), self.wake(), self.rt.clone());
        std::thread::spawn(move || {
            if crate::ps2::all_bios().is_empty() {
                let _ = bios.iter().find(|b: &&PathBuf| crate::ps2::take_bios(b).is_ok());
            }
            let said = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| folders::add(&rt, &key, &places, &mut |t, new| {
                let _ = tx.send(Told::Took(t, new));
                wake();
            })));
            if said.is_err() {
                for p in places {
                    let _ = tx.send(Told::Took(Took { place: p, ids: Vec::new(), failed: Some(t!("this file couldn't be read").into()), extra: false }, Vec::new()));
                }
            }
            let _ = tx.send(Told::Added);
            wake();
        });
    }

    /// An archive goes into the folder of games without a question. Those that come together are one job.
    pub(super) fn take_archive(&mut self, p: PathBuf) {
        let waiting = self.folders.archives.clone();
        {
            let mut w = waiting.lock().unwrap();
            if !w.0.contains(&p) {
                w.0.push_back(p);
            }
            if std::mem::replace(&mut w.1, true) {
                return;
            }
        }
        let rt = self.rt.clone();
        self.jobs.queue_cancellable(t!("Unpacking"), move |ctx| {
            let ended = std::cell::Cell::new(false);
            let mut next = || {
                let mut w = waiting.lock().unwrap();
                let p = w.0.pop_front();
                if p.is_none() {
                    w.1 = false;
                    ended.set(true);
                }
                p
            };
            let said = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::incoming::take(ctx, &rt, &mut next, &|p, open| ctx.ui(match open {
                Some(dir) => UiEvent::Unpacked { archive: p.to_path_buf(), dir: Some(dir) },
                None => UiEvent::Taken(p.to_path_buf()),
            }))));
            // (stopped, or no folder to put them in: the others aren't taken either)
            if !ended.get() {
                *waiting.lock().unwrap() = Default::default();
            }
            ctx.ui(UiEvent::RefreshApps { select: None });
            said.unwrap_or_else(|e| std::panic::resume_unwind(e))
        });
    }

    /// One in a library folder isn't offered any more.
    pub(super) fn archive_taken(&mut self, p: PathBuf) {
        if self.folders.list.iter().any(|w| w.status.install.contains(&p)) {
            Kept::change(|k| {
                k.hidden.insert(p);
            });
            self.folders.kept = Kept::load();
        }
    }

    /// An archive that was opened: nothing is unpacked before the player says so.
    pub(super) fn ask_to_unpack(&mut self, p: PathBuf, size: u64, free: Option<u64>) {
        if let Some(Dialog::Unpack { archives }) = self.dialog.iter_mut().chain(self.asks.iter_mut()).find(|d| matches!(d, Dialog::Unpack { .. })) {
            if !archives.iter().any(|a| a.0 == p) {
                archives.push((p, size, free));
            }
            return;
        }
        self.ask(Dialog::Unpack { archives: vec![(p, size, free)] });
    }

    pub(super) fn unpack_dialog(&mut self, ui: &mut egui::Ui, archives: &[(PathBuf, u64, Option<u64>)]) -> Outcome {
        ui.heading(tn!(archives.len(), "Unpack this file?", "Unpack these files?"));
        for (p, ..) in archives.iter().take(6) {
            ui.add(egui::Label::new(RichText::new(name_of(p)).bold()).truncate());
        }
        if archives.len() > 6 {
            ui.label("…");
        }
        let one = archives.len() == 1;
        ui.label(if one { t!("Pogue unpacks it into a folder beside it, and adds the games, updates and extra content it finds there. The file itself stays.") }
                 else { t!("Pogue unpacks each into a folder beside it, and adds the games, updates and extra content it finds there. The files themselves stay.") });
        let mut folders: Vec<String> = archives.iter().filter_map(|(p, ..)| p.parent()).map(util::short).collect();
        folders.dedup();
        ui.dim(folders.join("\n"));
        let size = archives.iter().fold(0u64, |n, a| n.saturating_add(a.1));
        // (the least of them, where they are on several disks: said, not decided by)
        let free = archives.iter().filter_map(|a| a.2).min();
        ui.label(match free {
            Some(f) if f < size.saturating_add(256 << 20) && !one => t!("There isn't room: unpacked, they take about {size}, and {free} are free.", size = util::human_size(size), free = util::human_size(f)),
            Some(f) if f < size.saturating_add(256 << 20) => t!("There isn't room: unpacked, it takes about {size}, and {free} are free.", size = util::human_size(size), free = util::human_size(f)),
            _ if !one => t!("Unpacked, they take about {size}.", size = util::human_size(size)),
            _ => t!("Unpacked, it takes about {size}.", size = util::human_size(size)),
        });
        super::theme::buttons(ui, |ui| {
            if ui.button(RichText::new(t!("Unpack and add")).bold()).clicked() {
                archives.iter().for_each(|(p, ..)| self.folder_open(p.clone()));
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        })
    }

    /// Install something of the list. An archive is unpacked beside itself first.
    pub(super) fn folder_open(&mut self, p: PathBuf) {
        if !(p.is_file() && crate::archives::is_archive(&p)) {
            self.open_path(p);
            return;
        }
        let rt = self.rt.clone();
        self.jobs.queue_cancellable(t!("Unpacking {title}", title = name_of(&p)), move |ctx| {
            if crate::incoming::takes(&p) {
                let (mut one, taken) = (Some(p.clone()), std::cell::Cell::new(false));
                let said = crate::incoming::take(ctx, &rt, &mut || one.take(), &|_, open| {
                    taken.set(true);
                    if open.is_some() {
                        ctx.ui(UiEvent::Unpacked { archive: p.clone(), dir: open });
                    }
                });
                if !taken.get() && (said.is_err() || ctx.cancelled()) {
                    ctx.ui(UiEvent::Unpacked { archive: p.clone(), dir: None });
                }
                ctx.ui(UiEvent::RefreshApps { select: None });
                return said;
            }
            // (nobody else takes what is only half there)
            let _putting = crate::gamesdir::putting();
            let dir = match crate::archives::unpack(ctx, &p).inspect_err(|_| ctx.ui(UiEvent::Unpacked { archive: p.clone(), dir: None })) {
                Err(_) if ctx.cancelled() => return Ok(t!("Cancelled").into()),
                r => r?,
            };
            let console = folders::console_of(&p).unwrap_or("-"); // not translated: no folder's name
            let added = folders::add_unpacked(ctx, &rt, &dir, console);
            ctx.ui(UiEvent::RefreshApps { select: None });
            if let Ok(Some(said)) = added {
                return Ok(said);
            }
            // (the player says what is to be done with it, as with any folder)
            ctx.ui(UiEvent::Unpacked { archive: p.clone(), dir: Some(dir.clone()) });
            added.map(|_| t!("{file} is unpacked in {folder}", file = name_of(&p), folder = util::short(&dir)).into())
        });
    }

    pub(super) fn unpacked(&mut self, archive: &Path, dir: Option<PathBuf>) {
        match dir {
            Some(d) => self.open_path(d),
            // (it can be tried again)
            None => {
                Kept::change(|k| {
                    k.hidden.remove(archive);
                });
                self.folders.kept = Kept::load();
            }
        }
    }

    /// Over the library: that the folders have more, which has to be installed.
    pub(super) fn folders_line(&mut self, ui: &mut egui::Ui) {
        let n = self.folders.installable().0.len();
        if n == 0 {
            return;
        }
        ui.horizontal(|ui| {
            ui.dim(tn!(n, "{n} more game in your folders can be installed", "{n} more games in your folders can be installed"));
            if ui.button(t!("Show")).clicked() {
                self.ask(Dialog::FromFolders { hidden: false });
            }
        });
        ui.add_space(2.0);
    }

    pub(super) fn from_folders_dialog(&mut self, ui: &mut egui::Ui, hidden: &mut bool) -> Outcome {
        ui.heading(t!("Games to install from your folders"));
        ui.label(t!("These have to be installed before they can be played. Pogue installs Windows Store games by itself; the others wait for you. The files stay where they are."));
        let (shown, away) = self.folders.installable();
        let all = if *hidden { &away } else { &shown };
        let (mut install, mut turn) = (None, None);
        let height = (super::theme::room(ui.ctx()).y - 370.0).clamp(120.0, 420.0);
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(height).auto_shrink([false, true]).show(ui, |ui| super::in_view(ui, |ui| {
            if all.is_empty() {
                ui.dim(t!("Nothing"));
            }
            for p in all {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(if *hidden { t!("Show again") } else { t!("Hide") }).clicked() {
                            turn = Some(p.clone());
                        }
                        if ui.button(RichText::new(t!("Install")).bold()).clicked() {
                            install = Some(p.clone());
                        }
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.add(egui::Label::new(RichText::new(name_of(p)).bold()).truncate());
                            let folder = p.parent().unwrap_or(p).display().to_string();
                            ui.add(egui::Label::new(RichText::new(folder).color(super::theme::dim(ui)).size(super::theme::SMALL)).truncate());
                        });
                    });
                });
                ui.add_space(4.0);
            }
        }));
        if let Some(p) = turn {
            let put_away = !*hidden;
            Kept::change(|k| {
                if put_away { k.hidden.insert(p); } else { k.hidden.remove(&p); }
            });
            self.folders.kept = Kept::load();
        }
        if let Some(p) = install {
            Kept::change(|k| {
                k.hidden.insert(p.clone());
            });
            self.folders.kept = Kept::load();
            // (asked once this is closed)
            self.folder_install = Some(p);
            return Outcome::Close;
        }
        if !away.is_empty() || *hidden {
            super::check(ui, hidden, t!("The ones you hid or installed ({n})", n = away.len()));
        }
        ui.add_space(8.0);
        if ui.button(t!("Close")).clicked() { Outcome::Close } else { Outcome::Keep }
    }

    /// The folder for new games (None: the default one).
    pub(super) fn games_folder_chosen(&mut self, p: Option<PathBuf>) {
        #[cfg(feature = "dev")]
        if let Some(d) = p.as_ref().filter(|d| !crate::dev::may_have_games(d)) {
            // not translated: PogueDev's
            return self.banner(About::Topic("games folder"), Level::Error, format!("{} isn't empty, or the regular Pogue has games in it: PogueDev needs a folder of its own", d.display()));
        }
        crate::gamesdir::choose(&mut self.settings, p);
        self.settings.save();
        self.games_folder_at_start();
        self.folders_follow();
    }

    fn games_folder_settings(&mut self, ui: &mut egui::Ui) {
        super::theme::headline(ui, t!("Folder for new games"));
        ui.dim(t!("Games you receive go here. It has a folder for each console: games you put there are added to the library. Changing it doesn't move anything."));
        let dir = self.settings.games_dir();
        let status = self.folders.list.iter().find(|w| w.root == dir).map(|w| w.status.clone());
        super::theme::row(ui, |ui| {
            if self.settings.games_folder.is_some() && ui.button(t!("Reset")).on_hover_text(util::short(&crate::paths::default_games_dir())).clicked() {
                self.games_folder_chosen(None);
            }
            if ui.button(t!("Change…")).clicked() {
                self.pick(Pick::GamesFolder);
            }
            if ui.add_enabled(is_folder(ui, &dir) == Some(true), egui::Button::new(t!("Open"))).clicked() {
                util::open_path(&dir);
            }
        }, |ui| {
            ui.add(egui::Label::new(RichText::new(util::short(&dir)).strong()).truncate());
            if let Some(s) = &status {
                how_it_is(ui, s);
            }
        });
        if let Some(w) = self.folders.list.iter().find(|w| w.root == dir) {
            what_is_wrong(ui, &w.status);
        }
        if super::check(ui, &mut self.settings.watch_games_folder, t!("Add the games I put in it")).changed() {
            self.settings.save();
            self.folders_follow();
        }
        ui.add_space(10.0);
    }

    pub(super) fn library_settings(&mut self, ui: &mut egui::Ui) {
        self.games_folder_settings(ui);
        self.bring_settings(ui);
        super::theme::headline(ui, t!("Folders with games"));
        ui.dim(t!("Pogue looks through these folders when it starts and while it's open. Games that can be played at once are added to the library, Windows Store games are installed by themselves, and the others are offered for installing. The files stay where they are."));
        let mut remove = None;
        for w in self.folders.list.iter().filter(|w| self.settings.library_folders.contains(&w.root)) {
            let s = &w.status;
            ui.push_id(&w.root, |ui| {
                super::theme::row(ui, |ui| {
                    if ui.button(t!("Remove")).on_hover_text(t!("Pogue will no longer look through this folder. Its games stay in the library.")).clicked() {
                        remove = Some(w.root.clone());
                    }
                    if ui.button("⟳").on_hover_text(t!("Look through it again now")).clicked() {
                        w.look(true);
                    }
                    if ui.add_enabled(s.here == Some(true), egui::Button::new(t!("Open"))).clicked() {
                        util::open_path(&w.root);
                    }
                }, |ui| {
                    ui.add(egui::Label::new(RichText::new(w.root.display().to_string()).strong()).truncate());
                    how_it_is(ui, s);
                });
                what_is_wrong(ui, s);
            });
        }
        if let Some(r) = remove {
            self.settings.library_folders.retain(|l| *l != r);
            self.settings.save();
            self.folders_follow();
            crate::folders::forget(&r);
        }
        if ui.button(t!("Add a folder…")).clicked() {
            self.pick(Pick::LibraryFolder);
        }
        let out = self.folders.kept.removed.len();
        if out > 0 && !self.folders.list.is_empty() {
            ui.horizontal(|ui| {
                ui.dim(tn!(out, "{n} game you removed isn't added again.", "{n} games you removed aren't added again."));
                if ui.button(t!("Let them be added again")).on_hover_text(t!("Those that are still in your folders come back to the library.")).clicked() {
                    Kept::change(|k| {
                        // (Store games that were removed are installed again)
                        for r in std::mem::take(&mut k.removed).into_iter().filter(|r| r.0 == folders::STORE) {
                            k.tried.remove(Path::new(&r.1));
                            k.hidden.remove(Path::new(&r.1));
                        }
                        k.tried.retain(|p, _| k.hidden.contains(p));
                        k.no_room.clear();
                    });
                    self.folders.store.passed.clear();
                    crate::extras::all_back();
                    self.folders.kept = Kept::load();
                    self.folders.list.iter().for_each(|w| w.forgot());
                }
            });
        }
        ui.add_space(10.0);
        self.sources_settings(ui);
    }

    /// Every folder is looked through now, because the player asked.
    pub(super) fn folders_look(&mut self) {
        self.folders.list.iter().for_each(|w| w.look(true));
        playable::look_again();
        self.folders.asked = (!self.folders.list.is_empty()).then(Instant::now);
    }

    /// The same without a word: something in one of them isn't as the library has it.
    pub(super) fn folders_glance(&self) {
        self.folders.list.iter().for_each(|w| w.look(false));
    }

    /// Whether to show that the folders are being looked through. (Long enough to be seen; a network share that doesn't
    /// answer isn't waited for.)
    pub(super) fn folders_looking(&self) -> bool {
        self.folders.asked.is_some_and(|a| a.elapsed() < Duration::from_millis(600) || a.elapsed() < Duration::from_secs(120) && self.folders.list.iter().any(|w| w.is_looking()))
    }

    /// The library has changed by the player's hand.
    pub(super) fn folders_reread(&mut self) {
        self.folders.kept = Kept::load();
    }

    /// Whether the games can be played is followed for those in the library now.
    pub(super) fn playable_follow(&self) {
        playable::follow(self.folders.list.iter().map(|w| w.root.clone()).collect(), playable::packages(&self.uwp_apps));
    }

    /// Some can be played again, or can't any more.
    pub(super) fn playable_poll(&mut self) {
        let now = playable::changes();
        if std::mem::replace(&mut self.folders.playable, now) == now {
            return;
        }
        self.nearby.stale = true;
        // (one that was moved is found again, and one that is there may have a picture)
        self.scan_others();
        self.sizes.count_again();
        self.consoles.iter_mut().for_each(|c| c.sizes.lock().unwrap().count_again());
        // (what was said when one was to be played is over)
        let back: Vec<String> = self.apps.iter().filter(|a| self.folders.refused.contains(&a.play_key()) && playable::why(a).is_none()).map(|a| a.play_key()).collect();
        for key in back {
            self.folders.refused.remove(&key);
            self.withdraw(&About::Game(key));
        }
        // a Store app's package has gone or come: what is known of it is read again
        if self.uwp_apps.iter().any(|a| a.broken() && playable::is_back(a)) {
            self.reload_apps(None);
        }
    }

    /// A game that can't be played was to be: the player is told why.
    pub(super) fn refuse(&mut self, a: &crate::apps::App, why: playable::Why) {
        self.folders_glance();
        self.folders.refused.insert(a.play_key());
        self.banner(About::Game(a.play_key()), Level::Warning, why.text());
    }
}

/// Whether this is a folder: None until its disk has answered.
pub(super) fn is_folder(ui: &egui::Ui, d: &Path) -> Option<bool> {
    let is = crate::reach::soon("folder", d, Path::is_dir);
    if is.is_none() {
        ui.ctx().request_repaint_after(Duration::from_millis(200));
    }
    is
}

fn how_it_is(ui: &mut egui::Ui, s: &Status) {
    ui.dim(match s.here {
        None => t!("Being looked through").to_string(),
        Some(false) => t!("Not there at the moment. Its games stay in the library.").to_string(),
        Some(true) => tn!(s.count, "{n} game", "{n} games").to_string(),
    });
}

fn what_is_wrong(ui: &mut egui::Ui, s: &Status) {
    if s.more {
        ui.dim(t!("This folder has more in it than Pogue looks through. Choose the folders in it that have games instead."));
    }
    if !s.failed.is_empty() {
        egui::CollapsingHeader::new(tn!(s.failed.len(), "{n} file couldn't be added", "{n} files couldn't be added")).id_salt("failed").show(ui, |ui| {
            for (p, why) in s.failed.iter().take(100) {
                ui.add(egui::Label::new(t!("{name}: {message}", name = name_of(p), message = why)).wrap()).on_hover_text(p.display().to_string());
            }
        });
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_inside_each_other() {
        let list = [PathBuf::from("/nowhere/games/ps2"), PathBuf::from("/nowhere/games2")];
        assert_eq!(fits(Path::new("/nowhere/games/ps2/a"), &list), Err(list[0].clone()));
        assert_eq!(fits(Path::new("/nowhere/games2"), &list), Err(list[1].clone()));
        assert_eq!(fits(Path::new("/nowhere/games"), &list), Ok(vec![list[0].clone()]));
        assert_eq!(fits(Path::new("/nowhere/other"), &list), Ok(vec![]));
    }
}
