//! Windows games (not UWP) in the library: adding them from an installer, their program or their folder, choosing
//! what an installer installed, their options, and removing them; and the games of other launchers' removal.
use super::notes::About;
use super::theme::Listed;
use super::Dim;
use super::Roomy;
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::removal::Boxes;
use super::{Gui, Level, Pick};
use crate::apps::App;
use crate::others::Source;
use crate::peicon::ExeKind;
use crate::wingames::{self, Program, Runner, WinGame};
use crate::{paths, runners, util};
use eframe::egui::{self, RichText};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinKind {
    /// An installer (.exe or .msi): run it in the prefix, then choose what it installed.
    Installer,
    /// The game's own program: added as it is.
    Program,
    /// A folder the game is installed in: one of its programs is the game.
    Folder,
}

/// The add-a-Windows-game dialog's choices.
#[derive(Clone, Debug)]
pub struct WinForm {
    pub path: PathBuf,
    pub kind: WinKind,
    pub title: String,
    pub prefix: String,
    /// The programs in a folder, likeliest first (Folder only).
    pub programs: Vec<PathBuf>,
    pub choice: usize,
    pub runner: Runner,
    pub launcher: bool,
    /// The program or folder is inside a Wine prefix already: it runs there.
    pub in_prefix: Option<PathBuf>,
}

pub use crate::wingames::Installed as WinInstalled;

/// A game in the window for several dropped at once: a Windows game's program, or the folder it's installed in.
#[derive(Clone, Debug)]
pub struct ManyRow {
    pub path: PathBuf,
    pub folder: bool,
    /// Its programs, likeliest first (a program: itself).
    pub programs: Vec<PathBuf>,
    pub choice: usize,
    pub title: String,
    pub on: bool,
    pub in_prefix: Option<PathBuf>,
    /// The kind of the chosen program, and which choice it was read for.
    pub kind: Option<(usize, ExeKind)>,
}

/// "setup_the_witcher_3_wild_hunt_4.04.exe" -> "The Witcher 3 Wild Hunt"; a plain setup.exe takes its folder's name.
pub fn title_from_installer(p: &Path) -> String {
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    // version numbers (4.04, v2, build numbers) and bracketed notes go; a number in the name (The Witcher 3) stays
    let version = |w: &str| {
        let d = w.strip_prefix(['v', 'V']).unwrap_or(w);
        (d.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) && (d.contains('.') || d.len() >= 4 || d.len() < w.len()))
            || w.starts_with('(') || w.starts_with('[')
    };
    let words: Vec<String> = stem.split(['_', ' ', '-'])
        .filter(|w| !w.is_empty())
        .filter(|w| !["setup", "install", "installer", "x64", "x86", "win64", "win32", "gog", "en", "multi"].contains(&w.to_lowercase().as_str()))
        .filter(|w| !version(w))
        .map(|w| { let mut c = w.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() })
        .collect();
    if words.is_empty() {
        return p.parent().map(wingames::title_from_folder).filter(|t| !t.is_empty()).unwrap_or_else(|| t!("Game").into());
    }
    words.join(" ")
}

pub(super) fn new_prefix_for(own: bool, title: &str, exe: &Path) -> String {
    wingames::new_prefix_for(own, title, exe).to_string_lossy().to_string()
}

fn is_retro_prefix(p: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(p) == canon(&paths::retro_prefix())
}

impl Gui {
    /// Offer a Windows program (an installer, or the game itself) for adding. `kind`: what the menu said it is.
    pub(super) fn open_windows(&mut self, path: PathBuf, kind: Option<WinKind>) {
        let in_prefix = wingames::prefix_of(&path);
        let kind = kind.unwrap_or(if wingames::looks_like_installer(&path) && in_prefix.is_none() { WinKind::Installer } else { WinKind::Program });
        let title = match kind {
            WinKind::Installer => title_from_installer(&path),
            _ => self.known_title(&path).unwrap_or_else(|| wingames::title_from_exe(&path)),
        };
        let prefix = in_prefix.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| new_prefix_for(self.settings.own_prefixes, &title, &path));
        self.ask(Dialog::AddWindows(WinForm { path: path.clone(), kind, title, prefix, programs: vec![path], choice: 0,
                                              runner: Runner::Default, launcher: self.settings.install_launcher, in_prefix }));
    }

    /// Offer a folder a Windows game is installed in. A folder holding several games Pogue's list knows (a Windows
    /// Entertainment Pack) offers each as a game of its own; one holding only an installer runs it first.
    pub(super) fn open_windows_folder(&mut self, dir: PathBuf) -> bool {
        let mut programs = wingames::programs_in(&dir);
        if programs.is_empty() {
            return false;
        }
        let in_prefix = wingames::prefix_of(&dir);
        let games = self.games_in(&programs);
        if games.len() > 1 {
            let all_known = games.iter().all(|(_, _, k)| *k);
            let rows: Vec<ManyRow> = games.into_iter().map(|(p, title, _)| ManyRow { path: p.clone(), folder: false, programs: vec![p], choice: 0, kind: None,
                                                                                    title, on: true, in_prefix: in_prefix.clone() }).collect();
            if all_known {
                // every one a game Pogue's list knows: nothing to ask
                self.add_rows(&rows, self.settings.install_launcher);
            } else {
                self.ask(Dialog::AddMany { rows, launcher: self.settings.install_launcher });
            }
            return true;
        }
        let known: Vec<_> = games.into_iter().filter(|(_, _, k)| *k).collect();
        if known.is_empty() && in_prefix.is_none() {
            if let Some(installer) = wingames::installer_only(&programs) {
                self.open_windows(installer, Some(WinKind::Installer));
                return true;
            }
        }
        // a program Pogue's list knows is the game: first, with its name
        let known = programs.iter().position(|p| self.known_title(p).is_some());
        if let Some(i) = known {
            let p = programs.remove(i);
            programs.insert(0, p);
        }
        let title = known.and_then(|_| self.known_title(&programs[0]))
            .or_else(|| Some(wingames::title_from_folder(&dir)).filter(|t| !t.is_empty()))
            .unwrap_or_else(|| wingames::title_from_exe(&programs[0]));
        let prefix = in_prefix.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| new_prefix_for(self.settings.own_prefixes, &title, &programs[0]));
        self.ask(Dialog::AddWindows(WinForm { path: dir, kind: WinKind::Folder, title, prefix, programs, choice: 0,
                                              runner: Runner::Default, launcher: self.settings.install_launcher, in_prefix }));
        true
    }

    pub(super) fn add_windows_dialog(&mut self, ui: &mut egui::Ui, f: &mut WinForm) -> Outcome {
        ui.heading(t!("Add a Windows game or app"));
        ui.add(egui::Label::new(RichText::new(f.path.display().to_string()).color(super::theme::dim(ui)).size(super::theme::SMALL)).truncate());
        if f.kind != WinKind::Folder && !f.path.extension().map(|e| e.eq_ignore_ascii_case("msi")).unwrap_or(false) {
            let before = f.kind;
            super::theme::radio(ui, &mut f.kind, WinKind::Installer, t!("It's an installer: run it, then add the game it installs"));
            super::theme::radio(ui, &mut f.kind, WinKind::Program, t!("It's the game itself: add it as it is"));
            if before != f.kind {
                f.title = if f.kind == WinKind::Installer { title_from_installer(&f.path) }
                          else { self.known_title(&f.path).unwrap_or_else(|| wingames::title_from_exe(&f.path)) };
                if f.in_prefix.is_none() {
                    f.prefix = new_prefix_for(self.settings.own_prefixes, &f.title, &f.path);
                }
            }
        }
        if f.kind == WinKind::Folder {
            let before = f.choice;
            super::theme::named(ui, t!("Program"), "", |ui| {
                let dir = f.path.clone();
                let rel = |p: &PathBuf| p.strip_prefix(&dir).unwrap_or(p).display().to_string();
                egui::ComboBox::from_id_salt("winexe").width(super::theme::full(ui))
                    .selected_text(f.programs.get(f.choice).map(rel).unwrap_or_default())
                    .list(ui, |ui| {
                        for (i, p) in f.programs.iter().enumerate() {
                            ui.selectable_value(&mut f.choice, i, rel(p));
                        }
                    });
            });
            if before != f.choice {
                // the name follows the program while it's one Pogue gave (a known name, or the folder's)
                let old = f.programs.get(before).and_then(|p| self.known_title(p))
                    .or_else(|| f.path.file_name().map(|n| n.to_string_lossy().to_string()));
                if old.as_deref() == Some(f.title.as_str()) {
                    if let Some(t) = f.programs.get(f.choice).and_then(|p| self.known_title(p)).or(old) {
                        f.title = t;
                    }
                }
                if f.in_prefix.is_none() {
                    if let Some(exe) = f.programs.get(f.choice) {
                        f.prefix = new_prefix_for(self.settings.own_prefixes, &f.title, exe);
                    }
                }
            }
        }
        super::theme::named(ui, t!("Name"), "", |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut f.title).desired_width(f32::INFINITY).roomy());
            super::text_nav(ui, &r, &f.title);
            if r.changed() && f.in_prefix.is_none() {
                if let Some(exe) = f.programs.get(f.choice) {
                    f.prefix = new_prefix_for(self.settings.own_prefixes, &f.title, exe);
                }
            }
        });
        match &f.in_prefix {
            Some(p) => {
                ui.dim(t!("It's in the Wine prefix {prefix}: it runs there.", prefix = p.display()));
            }
            // chosen for it behind the scenes (new_prefix_for)
            None => {}
        }
        let program = if f.kind == WinKind::Installer { Some(&f.path) } else { f.programs.get(f.choice) };
        // (its headers are read from the file)
        let kind_of = |p: &PathBuf| super::lately(ui.ctx(), ("exe", p), || crate::peicon::kind(p));
        let windows = program.is_some_and(|p| !matches!(kind_of(p), ExeKind::Win16 | ExeKind::Dos));
        let chosen = f.programs.get(f.choice).map(kind_of);
        if let Some(r) = super::runners::choice(ui, &mut f.runner, program.map(|p| runners::begins_on(Runner::Default, p).0).unwrap_or_default(), windows) {
            self.runner_set_up(r);
        }
        if let Some(kind) = chosen {
            match kind {
                ExeKind::Win16 => {
                    ui.dim(t!("A Windows 3.x program: Wine runs it with its 16-bit support, in the program's folder."));
                }
                ExeKind::Dos => match super::lately(ui.ctx(), "dosbox", crate::runtime::Runtime::dosbox) {
                    Some(d) => {
                        ui.dim(t!("A DOS program: Wine runs it in {dosbox}, in the program's folder.",
                                  dosbox = d.file_name().unwrap_or_default().to_string_lossy()));
                    }
                    _ => {
                        ui.colored_label(super::theme::warn(ui), t!("A DOS program: Wine runs these in DOSBox, which isn't installed. \
                                                                 Install DOSBox-X, DOSBox Staging or DOSBox to play it."));
                    }
                },
                _ => {}
            }
        }
        super::check(ui, &mut f.launcher, t!("Add a launcher to the applications menu"));
        if f.kind == WinKind::Installer {
            ui.dim(t!("The installer opens in its own window: install to the folder it suggests. What it installed is found afterwards."));
        } else if self.settings.bring_in == crate::bringin::How::Keep && (f.kind == WinKind::Folder || f.in_prefix.is_none()) {
            // (else the player is asked about them next, or has said what happens to them)
            ui.dim(t!("Its files stay where they are."));
        }
        ui.add_space(8.0);
        let can = self.rt.installed() || f.runner == Runner::Umu;
        if !can {
            ui.colored_label(super::theme::warn(ui), t!("wine-pogue is still being set up: this works once it's ready."));
        }
        ui.horizontal(|ui| {
            let go = if f.kind == WinKind::Installer { t!("Run the installer") } else { t!("Add it") };
            let ok = can && !f.title.trim().is_empty();
            if ui.add_enabled(ok, egui::Button::new(RichText::new(go).bold())).clicked() || (ok && super::enter_confirms(ui)) {
                self.settings.install_launcher = f.launcher;
                self.settings.save();
                self.start_windows(f.clone());
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    fn start_windows(&mut self, f: WinForm) {
        let rt = self.rt.clone();
        let title = f.title.trim().to_string();
        let prefix = f.in_prefix.clone().unwrap_or_else(|| {
            let p = f.prefix.trim();
            if let Some(rest) = p.strip_prefix("~/") { paths::home().join(rest) } else { PathBuf::from(p) }
        });
        // the shared prefix of Windows 3.x and DOS games is never deleted with one of them
        let created = f.in_prefix.is_none() && !prefix.join("system.reg").exists() && !is_retro_prefix(&prefix)
            && prefix != paths::default_prefix();
        match f.kind {
            WinKind::Installer => {
                let (runner, launcher, installer) = (f.runner, f.launcher, f.path.clone());
                self.jobs.queue(t!("Installing {title}", title), move |ctx| {
                    // (what it is set to run on now: the game stays on the same)
                    let (on, began_on) = runners::begins_on(runner, &installer);
                    let programs = wingames::run_installer(ctx, &rt, &installer, &prefix, on, Some(&title))?;
                    let n = programs.len();
                    ctx.ui(crate::jobs::UiEvent::WinInstalled(WinInstalled { title, prefix, programs, runner, began_on, launcher, created, cd_image: String::new() }));
                    Ok(if n == 0 { t!("The installer finished, but no program was found: choose it").into() } else { t!("The installer finished").into() })
                });
            }
            WinKind::Program | WinKind::Folder => {
                let Some(exe) = f.programs.get(f.choice).cloned() else { return };
                let (given, hint) = match f.kind {
                    WinKind::Folder => (f.path.clone(), crate::bringin::Hint::Folder),
                    _ => (exe.clone(), crate::bringin::Hint::Program),
                };
                let (runner, launcher) = (f.runner, f.launcher);
                self.bring(vec![(given, hint)], move |gui, now| {
                    let Some(exe) = now(&exe) else { return };
                    let g = WinGame { id: wingames::new_id(&title), title, exe, prefix, created_prefix: created, runner, ..Default::default() };
                    gui.queue_win_add(g, launcher);
                });
            }
        }
    }

    /// A dropped program or folder as rows of the window for several: a Windows game's own program (not an
    /// installer, which runs first and is asked about on its own), a folder with programs and no Store package, or
    /// each game Pogue's list knows in a folder holding several. None for a folder with only an installer (it runs
    /// first, asked about on its own).
    pub(super) fn windows_rows(&self, p: &Path) -> Vec<ManyRow> {
        let in_prefix = wingames::prefix_of(p);
        if p.is_dir() {
            let programs = wingames::programs_in(p);
            let games = self.games_in(&programs);
            if games.len() > 1 {
                return games.into_iter().map(|(x, title, _)| ManyRow { path: x.clone(), folder: false, programs: vec![x], choice: 0, kind: None, title,
                                                                        on: true, in_prefix: in_prefix.clone() }).collect();
            }
            if !games.iter().any(|(_, _, k)| *k) && in_prefix.is_none() && wingames::installer_only(&programs).is_some() {
                return Vec::new();
            }
        }
        self.windows_row(p).into_iter().collect()
    }

    /// The games among a folder's programs, each with its name and whether Pogue's list knows it: every program the
    /// list knows, and every other (not a helper) that names itself (a Windows 3.x program's description, a Windows
    /// program's product name; not "Setup" or "Help"). One program for each game: the likeliest, as programs_in sorts
    /// them. A folder of one game usually gives one, and is then offered as before.
    /// Games already in the library are left out (the folder added again after more games were put in it).
    fn games_in(&self, programs: &[PathBuf]) -> Vec<(PathBuf, String, bool)> {
        let mut seen = std::collections::HashSet::new();
        let mut links = crate::reach::Links::now();
        let added: std::collections::HashSet<PathBuf> = wingames::load_all().into_iter()
            .map(|g| links.lead(&g.exe)).collect();
        programs.iter().filter(|p| !added.contains(&links.lead(p))).filter_map(|p| {
            if let Some(e) = crate::knownapps::known_entry(&self.known, p) {
                let title = e.title.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(String::from)
                    .unwrap_or_else(|| wingames::title_from_exe(p));
                return (seen.insert(e.id.clone()) && seen.insert(title.to_lowercase())).then_some((p.clone(), title, true));
            }
            // nor Wine's own programs, in a prefix dropped as a whole
            let wine_own = ["/drive_c/windows/", "/internet explorer/", "/windows nt/", "/windows media player/"]
                .iter().any(|d| p.to_string_lossy().to_lowercase().contains(d));
            if wingames::is_helper(p) || wingames::looks_like_installer(p) || wine_own {
                return None;
            }
            let title = crate::peicon::program_title(p)?;
            seen.insert(title.to_lowercase()).then_some((p.clone(), title, false))
        }).collect()
    }

    fn windows_row(&self, p: &Path) -> Option<ManyRow> {
        let in_prefix = wingames::prefix_of(p);
        let (folder, mut programs) = if p.is_file() {
            if crate::install::is_iso(p) || !wingames::is_windows_program(p) || (wingames::looks_like_installer(p) && in_prefix.is_none()) {
                return None;
            }
            (false, vec![p.to_path_buf()])
        } else if p.is_dir() {
            let content = crate::install::gdk_content_dir(p);
            if content.is_some() || crate::install::is_bundle_folder(p) || p.join("AppxManifest.xml").is_file() {
                return None;
            }
            let mut dirs = Vec::new();
            crate::install::find_manifests(p, 4, &mut dirs);
            if !dirs.is_empty() {
                return None;
            }
            (true, wingames::programs_in(p))
        } else {
            return None;
        };
        if programs.is_empty() {
            return None;
        }
        let known = programs.iter().position(|x| self.known_title(x).is_some());
        if let Some(i) = known {
            let x = programs.remove(i);
            programs.insert(0, x);
        }
        let title = self.known_title(&programs[0]).unwrap_or_else(|| match folder {
            true => wingames::title_from_folder(p),
            false => wingames::title_from_exe(p),
        });
        Some(ManyRow { path: p.to_path_buf(), folder, programs, choice: 0, kind: None, title, on: true, in_prefix })
    }

    pub(super) fn add_many_dialog(&mut self, ui: &mut egui::Ui, rows: &mut [ManyRow], launcher: &mut bool) -> Outcome {
        ui.heading(tn!(rows.len(), "Add {n} game", "Add {n} games"));
        ui.label(t!("Each is added as a game of its own, its files left where they are. Its options (the runner and the rest) can be changed once it's added."));
        let no_dosbox = super::lately(ui.ctx(), "dosbox", crate::runtime::Runtime::dosbox).is_none();
        super::theme::scrolls(ui, 420.0, |ui| {
            for (i, r) in rows.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        super::check(ui, &mut r.on, "");
                        let edit = ui.add_enabled(r.on, egui::TextEdit::singleline(&mut r.title).desired_width(f32::INFINITY).roomy());
                        super::text_nav(ui, &edit, &r.title);
                    });
                    ui.indent("about", |ui| {
                        ui.add(egui::Label::new(RichText::new(r.path.display().to_string()).color(super::theme::dim(ui)).size(super::theme::SMALL)).truncate());
                        if r.folder && r.programs.len() > 1 {
                            let before = r.choice;
                            super::theme::named(ui, t!("Program"), "", |ui| {
                                let dir = r.path.clone();
                                let rel = |p: &PathBuf| p.strip_prefix(&dir).unwrap_or(p).display().to_string();
                                egui::ComboBox::from_id_salt("exe").width(super::theme::full(ui))
                                    .selected_text(r.programs.get(r.choice).map(rel).unwrap_or_default())
                                    .list(ui, |ui| {
                                        for (j, p) in r.programs.iter().enumerate() {
                                            ui.selectable_value(&mut r.choice, j, rel(p));
                                        }
                                    });
                            });
                            // the name follows the program while it's one Pogue gave (a known name, or the folder's)
                            if before != r.choice {
                                let folder_name = r.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                let old = r.programs.get(before).and_then(|p| self.known_title(p)).unwrap_or(folder_name.clone());
                                if old == r.title {
                                    r.title = r.programs.get(r.choice).and_then(|p| self.known_title(p)).unwrap_or(folder_name);
                                }
                            }
                        }
                        if r.kind.is_none_or(|(at, _)| at != r.choice) {
                            r.kind = r.programs.get(r.choice).map(|p| (r.choice, crate::peicon::kind(p)));
                        }
                        let kind = r.kind.map(|k| k.1);
                        ui.dim(match (&r.in_prefix, kind) {
                            (Some(p), Some(ExeKind::Win16)) => t!("A Windows 3.x game, in the Wine prefix {prefix}: it runs there.", prefix = p.display()),
                            (Some(p), Some(ExeKind::Dos)) if no_dosbox => t!("A DOS game, which runs in the Wine prefix {prefix}. It needs DOSBox, which isn't installed.", prefix = p.display()),
                            (Some(p), Some(ExeKind::Dos)) => t!("A DOS game, in the Wine prefix {prefix}: it runs there.", prefix = p.display()),
                            (Some(p), _) => t!("A Windows game, in the Wine prefix {prefix}: it runs there.", prefix = p.display()),
                            (None, Some(ExeKind::Win16)) => t!("A Windows 3.x game.").to_string(),
                            (None, Some(ExeKind::Dos)) if no_dosbox => t!("A DOS game: DOSBox isn't installed, which it needs.").to_string(),
                            (None, Some(ExeKind::Dos)) => t!("A DOS game.").to_string(),
                            (None, _) => t!("A Windows game.").to_string(),
                        });
                    });
                    ui.add_space(4.0);
                });
            }
        });
        super::check(ui, launcher, t!("Add launchers to the applications menu"));
        ui.add_space(8.0);
        let can = self.rt.installed();
        if !can {
            ui.colored_label(super::theme::warn(ui), t!("wine-pogue is still being set up: this works once it's ready."));
        }
        ui.horizontal(|ui| {
            let n = rows.iter().filter(|r| r.on && !r.title.trim().is_empty()).count();
            if ui.add_enabled(can && n > 0, egui::Button::new(RichText::new(t!("Add {n}", n)).bold())).clicked() || (can && n > 0 && super::enter_confirms(ui)) {
                self.settings.install_launcher = *launcher;
                self.settings.save();
                self.add_rows(rows, *launcher);
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    /// A program's name in Pogue's list of known games.
    fn known_title(&self, exe: &Path) -> Option<String> {
        crate::knownapps::title_for(&self.known, exe)
    }

    /// An installer finished: a program Pogue's list knows among what it installed is the game, offered first and
    /// with its name.
    pub(super) fn win_installed(&mut self, mut found: WinInstalled) {
        if let Some(i) = found.programs.iter().position(|p| self.known_title(&p.exe).is_some()) {
            let mut p = found.programs.remove(i);
            if let Some(t) = self.known_title(&p.exe) {
                p.name = t.clone();
                found.title = t;
            }
            found.programs.insert(0, p);
        }
        self.ask(Dialog::WinPick { found, choice: 0 });
    }

    /// Add the ticked rows of the window for several, each as a game of its own: one job (one notice) for them all.
    fn add_rows(&mut self, rows: &[ManyRow], launcher: bool) {
        let rows: Vec<ManyRow> = rows.iter().filter(|r| r.on && !r.title.trim().is_empty() && r.programs.get(r.choice).is_some()).cloned().collect();
        let given = rows.iter().map(|r| match r.folder {
            true => (r.path.clone(), crate::bringin::Hint::Folder),
            false => (r.programs[r.choice].clone(), crate::bringin::Hint::Program),
        }).collect();
        self.bring(given, move |gui, now| {
            let rows: Vec<ManyRow> = rows.into_iter().filter_map(|mut r| {
                for p in &mut r.programs {
                    *p = now(p)?;
                }
                Some(r)
            }).collect();
            gui.add_rows_now(&rows, launcher);
        });
    }

    fn add_rows_now(&mut self, rows: &[ManyRow], launcher: bool) {
        // ids kept apart from each other too: none of these is saved yet
        let mut taken: Vec<String> = Vec::new();
        let mut games = Vec::new();
        for r in rows {
            let Some(exe) = r.programs.get(r.choice).cloned() else { continue };
            let title = r.title.trim().to_string();
            let mut id = wingames::new_id(&title);
            let mut k = 2;
            while taken.contains(&id) {
                id = wingames::new_id(&format!("{title} {k}"));
                k += 1;
            }
            taken.push(id.clone());
            // several added at once: none has made its prefix yet
            let own = self.settings.own_prefixes && r.in_prefix.is_none();
            let prefix = r.in_prefix.clone().unwrap_or_else(|| if own {
                paths::new_app_prefix(&id, &games.iter().map(|g: &WinGame| g.prefix.clone()).collect::<Vec<_>>())
            } else {
                PathBuf::from(new_prefix_for(false, &title, &exe))
            });
            games.push(WinGame { id, title, exe, prefix, created_prefix: own, runner: Runner::Default, ..Default::default() });
        }
        match games.len() {
            0 => {}
            1 => self.queue_win_add(games.remove(0), launcher),
            n => {
                let rt = self.rt.clone();
                self.jobs.queue(tn!(n, "Adding {n} game", "Adding {n} games"), move |ctx| {
                    let mut added = Vec::new();
                    for (i, g) in games.iter().enumerate() {
                        ctx.step(t!("Adding {title} ({i} of {n})", title = g.title, i = i + 1, n));
                        match wingames::add(ctx, &rt, g, launcher) {
                            Ok(_) => added.push(g.title.clone()),
                            Err(e) => ctx.warning(format!("{}: {e}", g.title)),
                        }
                    }
                    match added.len() {
                        0 => Err(t!("none of the games could be added").into()),
                        k if k == n => Ok(tn!(n, "{n} game is in the library: {games}", "{n} games are in the library: {games}", games = crate::util::and_list(&added))),
                        k => Ok(tn!(n, "{k} of {n} game is in the library: {games} (the output says why not the rest)", "{k} of {n} games are in the library: {games} (the output says why not the rest)", k, games = crate::util::and_list(&added))),
                    }
                });
            }
        }
    }

    /// What tuning a Windows for Pogue changes (and the drivers it gets), listed.
    fn tune_list(ui: &mut egui::Ui, version: crate::guestos::OsVersion, folder: bool) {
        let mut items = crate::guestsetup::tune_plan(version);
        if folder {
            items.extend(crate::guestsetup::drivers_plan(version));
        }
        for i in items {
            let c = super::theme::dim(ui);
            super::theme::point(ui, RichText::new(i).color(c));
        }
    }

    /// Windows' own setup media found where a folder or file was dropped: offered for installing (guestsetup.rs).
    pub(super) fn open_os_media(&mut self, media: crate::guestsetup::Media) {
        let title = crate::i18n::tr(media.version.label()).to_string();
        let name = std::env::var("USER").ok().map(|u| { let mut c = u.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }).unwrap_or_default();
        self.ask(Dialog::InstallOs { media, title, name, key: String::new(), launcher: self.settings.install_launcher });
    }

    pub(super) fn install_os_dialog(&mut self, ui: &mut egui::Ui, media: &crate::guestsetup::Media, title: &mut String, name: &mut String,
                                    key: &mut String, launcher: &mut bool) -> Outcome {
        use crate::guestsetup::MediaKind;
        let version = crate::i18n::tr(media.version.label());
        ui.heading(t!("Install {version}", version));
        ui.add(egui::Label::new(RichText::new(media.source().display().to_string()).color(super::theme::dim(ui)).size(super::theme::SMALL)).truncate());
        let can = wingames::check_install(&self.rt).and_then(|_| wingames::check_version(&self.rt, media.version));
        super::theme::scrolls(ui, f32::INFINITY, |ui| {
            match &media.kind {
                MediaKind::Disks(disks) => {
                    ui.label(tn!(disks.len(), "Its setup disk: its files are copied into one folder on a new C: drive, and its Setup runs from there \
                        in DOSBox-X when you start it, without swapping disks.", "Its {n} setup disks: their files are copied into one folder on a new C: \
                        drive, and its Setup runs from there in DOSBox-X when you start it, without swapping disks."));
                    ui.dim(match media.version {
                        crate::guestos::OsVersion::Win1 => t!("Setup asks for its disks one by one: they're all in drive A: already, so press C \
                            each time. Choose a hard disk (H), Microsoft Mouse (2) and EGA with more than 64K (6), keep its other answers, and \
                            skip the printer (N). Windows starts when it has finished."),
                        crate::guestos::OsVersion::Win2 => t!("Setup asks a few questions: keep the answers it suggests, choose COMPAQ 80386-Based Personal Computers and compatibles if it asks which \
                            computer you have, and skip the printer (C). Windows starts when it has finished. Windows/386 starts in real mode: for \
                            its 386 mode, choose an MS-DOS 3.1 to 4.01 boot floppy in its Options once it's installed."),
                        crate::guestos::OsVersion::Win31 => t!("Setup runs by itself, without questions, then Windows starts as it will each time."),
                        _ => t!("Setup asks a few questions: Enter takes what it suggests, except on Set Up Applications, where you click OK. \
                            When it has finished, choose Reboot; Windows then starts as it will each time."),
                    });
                    // 3.1's answer file has the player's name
                    if media.version == crate::guestos::OsVersion::Win31 {
                        super::theme::named(ui, t!("Your name"), "", |ui| {
                            let r = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY).roomy());
                            super::text_nav(ui, &r, name);
                        });
                    }
                }
                MediaKind::Cd { .. } if media.version.is_nt() => {
                    use crate::guestos::OsVersion;
                    ui.label(t!("Its CD: when you start it, a new hard disk image is made and Windows NT's setup copies the CD's files onto it in \
                        DOSBox-X, then restarts a few times as it installs Windows."));
                    ui.dim(if media.version == OsVersion::WinNt31 {
                        t!("Setup asks a few questions. On its blue screens, press Enter each time; when it asks for Ctrl+Alt+Del to restart, \
                            choose Press Ctrl+Alt+Del in the game's menu. Then type your name and a computer name, keep the language, Cancel \
                            the printer, choose No Network and then OK, leave the Administrator password empty (Continue, then OK), Cancel \
                            the local account (then OK), keep the date and time, choose Cancel and then OK when it can't make an Emergency \
                            Repair Disk, and finally Restart Computer.")
                    } else {
                        t!("Setup runs by itself, without questions, then Windows starts as it will each time.")
                    });
                    ui.dim(t!("Windows NT asks for Ctrl+Alt+Del to log on: choose Press Ctrl+Alt+Del in the game's menu in Pogue (right-click \
                        the game) or in the in-game menu. Log on as Administrator, with no password."));
                    let first = match media.version {
                        OsVersion::WinNt31 => Some(t!("The first time, type Administrator as the user name.")),
                        OsVersion::WinNt351 => Some(t!("The first time, type Administrator as the user name; Windows then says it found your \
                            display: choose OK, then Cancel.")),
                        _ => None,
                    };
                    if let Some(first) = first {
                        ui.dim(first);
                    }
                    // 3.51 and 4.0's answer file has the player's name; 4.0's has its product key when one is typed
                    if media.version != OsVersion::WinNt31 {
                        super::theme::named(ui, t!("Your name"), "", |ui| {
                            let r = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY).roomy());
                            super::text_nav(ui, &r, name);
                        });
                    }
                    if media.version == OsVersion::WinNt4 {
                        super::theme::named(ui, t!("Product key"), "", |ui| {
                            let r = ui.add(egui::TextEdit::singleline(key).hint_text("XXX-XXXXXXX").font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY).roomy());
                            super::text_nav(ui, &r, key);
                        });
                        ui.dim(t!("The key on its CD's case or certificate. Left empty, Setup asks for it. It's kept only until Windows is installed."));
                    } else {
                        key.clear();
                    }
                }
                MediaKind::Cd { .. } => {
                    ui.label(t!("Its CD: when you start it, a new hard disk image is made, the CD's setup files are copied onto it and its Setup \
                        runs from there in DOSBox-X, then Windows restarts a few times as it sets itself up."));
                    super::theme::named(ui, t!("Your name"), "", |ui| {
                        let r = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY).roomy());
                        super::text_nav(ui, &r, name);
                    });
                    if matches!(media.version, crate::guestos::OsVersion::Win98 | crate::guestos::OsVersion::Win98Se | crate::guestos::OsVersion::WinMe) {
                        let windows = crate::i18n::tr(media.version.label());
                        // only an OEM CD's setup (its SETUPPP.INF says ProductType=9) shows them; a retail CD's shows none
                        ui.dim(t!("If this CD came with a PC (an OEM CD), {windows}'s setup still shows a few pages after its first restart: \
                            User Information and Product Key, both filled in already (choose Next), and its License Agreement (choose \
                            I accept); Windows 98 and 98 SE also show their Start Wizard (choose Finish, Fertig stellen on a \
                            German CD).", windows));
                    }
                    // 95 installs without a key (its first releases' setup, given one, asks every question)
                    let no_key = media.version == crate::guestos::OsVersion::Win95;
                    if !no_key {
                        super::theme::named(ui, t!("Product key"), "", |ui| {
                            // 95's CD key (retail; OEM's is XXXXX-OEM-XXXXXXX-XXXXX), 98 and ME's product key
                            let hint = if media.version == crate::guestos::OsVersion::Win95 { "XXX-XXXXXXX" } else { "XXXXX-XXXXX-XXXXX-XXXXX-XXXXX" };
                            let r = ui.add(egui::TextEdit::singleline(key).hint_text(hint).font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY).roomy());
                            super::text_nav(ui, &r, key);
                        });
                        ui.dim(t!("The key on its CD's case or certificate. Left empty, Setup asks for it. It's kept only until Windows is installed."));
                    } else {
                        key.clear();
                    }
                }
            }
            // every Windows' own mouse driver reads movements, which DOSBox-X passes on only while it holds the mouse
            ui.dim(t!("Click in its window to use the mouse; Ctrl+F10 lets it go."));
            super::theme::named(ui, t!("Name"), "", |ui| {
                let r = ui.add(egui::TextEdit::singleline(title).desired_width(f32::INFINITY).roomy());
                super::text_nav(ui, &r, title);
            });
            ui.dim(t!("It goes in {folder}.", folder = crate::guestsetup::systems_dir().display()));
            if !crate::guestsetup::tune_plan(media.version).is_empty() {
                ui.label(t!("Once it's installed, Pogue tunes it:"));
                Self::tune_list(ui, media.version, !media.version.image_only());
            }
            super::check(ui, launcher, t!("Add a launcher to the applications menu"));
            if let Err(e) = &can {
                ui.colored_label(super::theme::warn(ui), e.as_str());
            }
        });
        super::theme::buttons(ui, |ui| {
            let ok = can.is_ok() && !title.trim().is_empty();
            if ui.add_enabled(ok, egui::Button::new(RichText::new(t!("Add it")).bold())).clicked() || (ok && super::enter_confirms(ui)) {
                self.settings.install_launcher = *launcher;
                self.settings.save();
                let title = title.trim().to_string();
                let id = wingames::new_id(&title);
                let (mut os, install) = crate::guestsetup::plan_install(media, &id);
                os.install = Some(install);
                let g = WinGame { id, title: title.clone(), exe: os.disk.clone(), prefix: paths::retro_prefix(),
                                  kind: Some(wingames::GameKind::Os(media.version)), os: Some(os), ..Default::default() };
                let disks = match &media.kind { MediaKind::Disks(d) => d.clone(), MediaKind::Cd { .. } => Vec::new() };
                let answers = crate::guestsetup::answer_file(media, name, key);
                let (rt, launcher) = (self.rt.clone(), *launcher);
                self.jobs.queue(t!("Adding {title}", title), move |ctx| wingames::add_os_install(ctx, &rt, &g, launcher, &disks, &answers));
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        })
    }

    /// Tuning a Windows already in the library, asked first with what it changes.
    pub(super) fn tune_os_dialog(&mut self, ui: &mut egui::Ui, id: &str) -> Outcome {
        let Some(g) = wingames::load(id) else { return Outcome::Close };
        let Some((version, _)) = g.guest_os() else { return Outcome::Close };
        ui.heading(t!("Tune {title} for Pogue", title = g.title));
        ui.label(t!("These changes are made to it while it's off:"));
        super::theme::scrolls(ui, f32::INFINITY, |ui| Self::tune_list(ui, version, g.disk_is_folder()));
        let running = crate::play::running(&format!("win:{id}")).is_some();
        if running {
            ui.colored_label(super::theme::warn(ui), t!("Shut it down first."));
        }
        super::theme::buttons(ui, |ui| {
            if ui.add_enabled(!running, egui::Button::new(RichText::new(t!("Tune it")).bold())).clicked() {
                let (rt, id) = (self.rt.clone(), id.to_string());
                self.jobs.queue(t!("Tuning {title}", title = g.title), move |ctx| wingames::tune_os(ctx, &rt, &id));
                self.win_edit = None;
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        })
    }

    /// A whole Windows installation found in a dropped folder or disk image: offered for adding (guestos.rs).
    pub(super) fn open_guest_os(&mut self, found: crate::guestos::Found) {
        let mut links = crate::reach::Links::now();
        let mut canon = |p: &Path| links.lead(p);
        if let Some(g) = wingames::load_all().into_iter().find(|g| g.os.as_ref().is_some_and(|o| canon(&o.disk) == canon(&found.disk))) {
            self.banner(About::File(found.disk.clone()), Level::Info, t!("{title} is in the library already.", title = g.title));
            return;
        }
        let title = crate::guestos::title(&found);
        self.ask(Dialog::AddOs { found, title, launcher: self.settings.install_launcher });
    }

    pub(super) fn add_os_dialog(&mut self, ui: &mut egui::Ui, found: &crate::guestos::Found, title: &mut String, launcher: &mut bool) -> Outcome {
        let version = crate::i18n::tr(found.version.label());
        let is_folder = super::folders::is_folder(ui, &found.disk) == Some(true);
        ui.heading(t!("Add {version}", version));
        ui.add(egui::Label::new(RichText::new(found.disk.display().to_string()).color(super::theme::dim(ui)).size(super::theme::SMALL)).truncate());
        let can = wingames::check_boot(&self.rt).and_then(|_| wingames::check_version(&self.rt, found.version));
        let tune = super::theme::scrolls(ui, f32::INFINITY, |ui| {
            let memory = found.version.memory().0;
            ui.label(if found.version.is_early() {
                t!("A whole {version} installation, in this folder: it starts in DOSBox-X with the folder as its C: drive, on a PC of \
                    its time with a VGA graphics card and a mouse: click in its window to use the mouse; Ctrl+F10 lets it go.", version)
            } else if is_folder {
                t!("A whole {version} installation, in this folder: it starts in DOSBox-X with the folder as its C: drive, on a PC of \
                    its time with an S3 graphics card, a Sound Blaster 16 and {memory} MB of memory.", version, memory)
            } else {
                t!("A whole {version} installation, on this hard disk image: it boots in DOSBox-X as a PC of its own, with an S3 \
                    graphics card, a Sound Blaster 16 and {memory} MB of memory. Windows writes to the image as it runs.", version, memory)
            });
            // 1.x and 2.x say it above; every Windows' own mouse driver reads movements, which DOSBox-X passes on only while
            // it holds the mouse
            if !found.version.is_early() {
                ui.dim(t!("Click in its window to use the mouse; Ctrl+F10 lets it go."));
            }
            // Windows/386: its 386 mode once an MS-DOS boot disk is chosen (dosboot.rs)
            if found.version == crate::guestos::OsVersion::Win2 && is_folder && {
                let windir = found.windir.clone();
                crate::reach::soon("win386", &found.disk, move |d| crate::guestos::Folder(d.into()).resolve(&[&windir, "WIN386.EXE"]).is_some()) == Some(true)
            } {
                ui.dim(t!("This is Windows/386: it starts in real mode. For its 386 mode, choose an MS-DOS 3.1 to 4.01 boot floppy in \
                    its Options once it's added."));
            }
            if found.version.is_nt() {
                ui.dim(t!("Windows NT asks for Ctrl+Alt+Del to log on: choose Press Ctrl+Alt+Del in the game's menu in Pogue (right-click \
                    the game) or in the in-game menu. Log on as Administrator, with no password."));
            }
            super::theme::named(ui, t!("Name"), "", |ui| {
                let r = ui.add(egui::TextEdit::singleline(title).desired_width(f32::INFINITY).roomy());
                super::text_nav(ui, &r, title);
            });
            super::check(ui, launcher, t!("Add a launcher to the applications menu"));
            let tune_id = egui::Id::new("addos-tune");
            let mut tune = ui.ctx().data(|m| m.get_temp::<bool>(tune_id).unwrap_or(true));
            // Windows 1.x and 2.x: nothing to tune
            let tunable = !crate::guestsetup::tune_plan(found.version).is_empty();
            if tunable && super::check(ui, &mut tune, t!("Tune it for Pogue")).changed() {
                ui.ctx().data_mut(|m| m.insert_temp(tune_id, tune));
            }
            tune &= tunable;
            if tune {
                Self::tune_list(ui, found.version, is_folder);
            }
            ui.dim(t!("Quitting shuts Windows down, as its own Shut Down does; if it hasn't after 30 seconds, Force quit is offered. \
                       Keep a copy of it: a PC switched off while Windows runs can damage its files."));
            if let Err(e) = &can {
                ui.colored_label(super::theme::warn(ui), e.as_str());
            }
            tune
        });
        super::theme::buttons(ui, |ui| {
            let ok = can.is_ok() && !title.trim().is_empty();
            if ui.add_enabled(ok, egui::Button::new(RichText::new(t!("Add it")).bold())).clicked() || (ok && super::enter_confirms(ui)) {
                self.settings.install_launcher = *launcher;
                self.settings.save();
                let g = wingames::os_game(found, title.trim());
                if tune {
                    let (rt, launcher) = (self.rt.clone(), *launcher);
                    self.jobs.queue(t!("Adding {title}", title = g.title), move |ctx| {
                        let done = wingames::add(ctx, &rt, &g, launcher)?;
                        wingames::tune_os(ctx, &rt, &g.id)?;
                        Ok(done)
                    });
                } else {
                    self.queue_win_add(g, *launcher);
                }
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        })
    }

    /// A whole Windows' options: its PC (memory, speed, graphics and sound cards), its picture and window, its CD.
    /// Saved as they change, given to winevdm when it starts (guestos::OsSettings::env).
    fn os_options_ui(&mut self, ui: &mut egui::Ui, id: &str, full: bool) {
        let all = self.settings.net_on(crate::netlimit::On::Dos);
        let Some((_, g)) = self.win_edit.as_mut() else { return };
        let Some(version) = g.os.as_ref().and_then(|o| o.version) else { return };
        if let Some(i) = g.os.as_ref().and_then(|o| o.install.as_ref()) {
            let from = if i.media.as_os_str().is_empty() { t!("its setup disks").to_string() } else { i.media.display().to_string() };
            ui.colored_label(super::theme::warn(ui), t!("Not installed yet: start it to install Windows from {media}.", media = from));
        } else if !g.os.as_ref().is_some_and(|o| o.tuned) && !crate::guestsetup::tune_plan(version).is_empty() && ui.button(t!("Tune for Pogue…"))
            .on_hover_text(t!("Changes that suit it to Pogue, listed before they're made")).clicked() {
            let id = id.to_string();
            self.ask(Dialog::TuneOs { id });
            return;
        }
        let Some((_, g)) = self.win_edit.as_mut() else { return };
        let before = g.clone();
        let width = super::theme::full(ui);
        let (choose_cd, mut choose_icon, mut reset_icon) = (std::cell::Cell::new(false), false, false);
        let mut choose_dos = false;
        {
            let os = g.os.get_or_insert_with(Default::default);
            let (default_memory, max_memory) = version.memory();
            let mb = |m: u32| t!("{m} MB", m);
            super::theme::named(ui, t!("Memory"), t!("How much memory the PC has. The automatic amount is what this Windows \
                takes without changes to its own settings; more can make it fail to start."), |ui| {
                egui::ComboBox::from_id_salt(("os-memory", id)).width(width)
                    .selected_text(os.memory.map(mb).unwrap_or_else(|| t!("Automatic ({memory})", memory = mb(default_memory))))
                    .list(ui, |ui| {
                        ui.selectable_value(&mut os.memory, None, t!("Automatic ({memory})", memory = mb(default_memory)));
                        for m in [8, 16, 32, 64, 128, 256, 384, 480, 512].into_iter().filter(|m| *m <= max_memory) {
                            ui.selectable_value(&mut os.memory, Some(m), mb(m));
                        }
                    });
            });
            let speed = g.dos.cycles.trim().to_string();
            let shown = crate::guestos::SPEEDS.iter().find(|s| s.0 == speed).map(|s| crate::i18n::tr(s.1).to_string()).unwrap_or_else(|| speed.clone());
            super::theme::named(ui, t!("PC speed"), t!("How fast the PC runs: as fast as this computer can, or as a PC of its time \
                for games that run too fast"), |ui| {
                egui::ComboBox::from_id_salt(("os-speed", id)).width(width).selected_text(shown).list(ui, |ui| {
                    for (value, label) in crate::guestos::SPEEDS {
                        if ui.selectable_label(speed == *value, crate::i18n::tr(label)).clicked() {
                            g.dos.cycles = value.to_string();
                        }
                    }
                });
            });
        }
        super::net_choice(ui, &mut g.net, None, all);
        // Windows/386: its 386 mode on a real MS-DOS the player gives (dosboot.rs)
        if g.os.as_ref().is_some_and(crate::dosboot::is_win386) {
            let os = g.os.get_or_insert_with(Default::default);
            let mut on = os.dos.is_some();
            if super::check(ui, &mut on, t!("Run in 386 mode")).on_hover_text(t!("Windows/386's own 386 mode, with more memory \
                and DOS programs in windows of their own. It needs MS-DOS 3.1 to 4.01, which Pogue boots from a hard disk it \
                makes from the C: folder each time.")).changed() {
                if on {
                    choose_dos = true;
                } else {
                    os.dos = None;
                }
            }
            match &os.dos {
                Some(d) => {
                    let file = d.disk.file_name().unwrap_or_default().to_string_lossy().to_string();
                    ui.dim(t!("It starts on MS-DOS {version} ({file}). What Windows changes on its hard disk is copied back \
                        into the C: folder when it ends.", version = d.version, file));
                    if ui.button(t!("Choose another MS-DOS disk…")).clicked() {
                        choose_dos = true;
                    }
                }
                None => {
                    ui.dim(t!("It starts in real mode. Its 386 mode needs MS-DOS 3.1 to 4.01: tick Run in 386 mode and choose \
                        an MS-DOS boot floppy image (its first disk)."));
                }
            }
            ui.add_space(4.0);
        }
        // Windows 1.x and 2.x: a standard VGA (their EGA and VGA drivers), no sound card driver
        if !version.is_early() {
            let os = g.os.get_or_insert_with(Default::default);
            let choice = |list: &[(&str, &str)], v: &str| list.iter().find(|x| x.0 == v).map(|x| crate::i18n::tr(x.1).to_string()).unwrap_or_else(|| v.to_string());
            super::theme::named(ui, t!("Graphics card"), t!("The PC's graphics card. Windows needs a driver for it: keep the one \
                Windows was set up with, unless it has the other card's driver too."), |ui| {
                egui::ComboBox::from_id_salt(("os-machine", id)).width(width).selected_text(choice(crate::guestos::MACHINES, &os.machine)).list(ui, |ui| {
                    for (value, label) in crate::guestos::MACHINES {
                        ui.selectable_value(&mut os.machine, value.to_string(), crate::i18n::tr(label));
                    }
                });
            });
            super::theme::named(ui, t!("Sound card"), t!("The PC's sound card. Windows 95, 98 and ME find the plug and play \
                Sound Blaster 16 Vibra and have its driver; Windows 3.x needs Creative's driver installed for a Sound Blaster 16."), |ui| {
                egui::ComboBox::from_id_salt(("os-sound", id)).width(width).selected_text(choice(crate::guestos::SOUNDS, &os.sound)).list(ui, |ui| {
                    for (value, label) in crate::guestos::SOUNDS {
                        ui.selectable_value(&mut os.sound, value.to_string(), crate::i18n::tr(label));
                    }
                });
            });
        }
        // its picture and window, as DOS games': sharp pixels unless another is chosen (a desktop's small text)
        let shader = Some(g.dos.shader.trim()).filter(|s| !s.is_empty()).unwrap_or(wingames::OS_SHADER).to_string();
        let shown = wingames::DOS_SHADERS.iter().find(|s| s.0 == shader).map(|s| s.1).unwrap_or(wingames::DOS_SHADERS[0].1);
        super::theme::named(ui, t!("Picture"), t!("How the picture is drawn: like the CRT monitor of its time, or with sharp pixels"), |ui| {
            egui::ComboBox::from_id_salt(("os-shader", id)).width(width).selected_text(crate::i18n::tr(shown)).list(ui, |ui| {
                for (i, (name, label, about)) in wingames::DOS_SHADERS.iter().enumerate() {
                    let _ = i;
                    if ui.selectable_label(shader == *name, crate::i18n::tr(label)).on_hover_text(crate::i18n::tr(about)).clicked() {
                        g.dos.shader = if *name == wingames::OS_SHADER { String::new() } else { name.to_string() };
                    }
                }
            });
        });
        super::check(ui, &mut g.dos.windowed, t!("Start in a window"))
            .on_hover_text(t!("Start in a window instead of full screen (Alt+Enter switches while it runs)"));
        let mut vsync = !g.dos.no_vsync;
        super::check(ui, &mut vsync, t!("Sync to the display"))
            .on_hover_text(t!("Show each frame in step with the display's refresh, without tearing"));
        g.dos.no_vsync = !vsync;
        if full {
            ui.add_space(4.0);
            let disk = g.os.as_ref().map(|o| o.disk.display().to_string()).unwrap_or_default();
            super::theme::named(ui, if g.disk_is_folder() { t!("C: drive") } else { t!("Disk image") }, "", |ui| {
                ui.add(egui::Label::new(RichText::new(&disk).monospace().size(super::theme::SMALL)).truncate()).on_hover_text(&disk);
            });
            let names: Vec<String> = g.cd_image.split(';').map(str::trim).filter(|s| !s.is_empty())
                .map(|p| Path::new(p).file_name().unwrap_or_default().to_string_lossy().to_string()).collect();
            super::theme::named(ui, t!("CD image"), "", |ui| {
                ui.add(egui::Label::new(RichText::new(if names.is_empty() { t!("None").to_string() } else { names.join(", ") }).size(super::theme::SMALL)).truncate());
            });
            ui.horizontal(|ui| {
                if ui.button(t!("Choose…")).on_hover_text(t!("A CD as a .cue or .iso image, in the PC's CD-ROM drive")).clicked() {
                    choose_cd.set(true);
                }
                if ui.add_enabled(!g.cd_image.trim().is_empty(), egui::Button::new(t!("Take it out"))).clicked() {
                    g.cd_image.clear();
                }
            });
            ui.horizontal(|ui| {
                if ui.button(t!("Choose icon…")).on_hover_text(t!("A picture of your own (PNG, JPEG, ICO or BMP) as its icon")).clicked() {
                    choose_icon = true;
                }
                if g.icon_from == Some(crate::knownapps::IconFrom::User) && ui.button(t!("Default icon")).clicked() {
                    reset_icon = true;
                }
            });
            super::theme::named(ui, t!("Environment variables (NAME=value, one per line)"), "", |ui| {
                let r = ui.add(egui::TextEdit::multiline(&mut g.env).desired_rows(2).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy());
                super::text_nav(ui, &r, &g.env);
            });
        }
        ui.dim(t!("Quitting shuts Windows down; Force quit is offered if it hasn't after 30 seconds."));
        ui.add_space(4.0);
        let default = g.dos == wingames::DosSettings::default()
            && g.os.as_ref().is_some_and(|o| o.memory.is_none() && o.machine.is_empty() && o.sound.is_empty());
        if ui.add_enabled(!default, egui::Button::new(t!("Reset to defaults"))).clicked() {
            g.dos = wingames::DosSettings::default();
            if let Some(o) = g.os.as_mut() {
                o.memory = None;
                o.machine.clear();
                o.sound.clear();
            }
        }
        let changed = *g != before;
        let g = g.clone();
        if choose_cd.get() {
            self.pick(Pick::WinCdImage(id.to_string()));
        }
        if choose_icon {
            self.pick(Pick::WinIcon(id.to_string()));
        }
        if choose_dos {
            self.pick(Pick::OsDosDisk(id.to_string()));
        }
        if reset_icon {
            let mut g = g.clone();
            if let Err(e) = wingames::reset_icon(&mut g) {
                self.banner(About::Options(g.id.clone()), Level::Error, e);
            }
            self.win_edit = None;
            self.ctx.forget_all_images();
            self.scan_others();
            return;
        }
        if changed {
            if let Err(e) = g.save() {
                self.banner(About::Options(g.id.clone()), Level::Error, e);
            } else {
                self.withdraw(&About::Options(g.id.clone()));
            }
        }
    }

    pub(super) fn queue_win_add(&mut self, g: WinGame, launcher: bool) {
        let rt = self.rt.clone();
        self.jobs.queue(t!("Adding {title}", title = g.title), move |ctx| wingames::add(ctx, &rt, &g, launcher));
    }

    pub(super) fn win_pick_dialog(&mut self, ui: &mut egui::Ui, inst: &mut WinInstalled, choice: &mut usize) -> Outcome {
        ui.heading(t!("Add {title}", title = inst.title));
        if inst.programs.is_empty() {
            ui.label(t!("The installer finished, but no new shortcut or program folder was found. Choose the game's program."));
        } else {
            ui.label(t!("Which of these is the game?"));
            super::theme::scrolls(ui, 260.0, |ui| {
                for (i, p) in inst.programs.iter().enumerate() {
                    super::theme::with_path(ui, &p.exe, |ui| super::theme::radio(ui, choice, i, t!("{name} (from {how})", name = p.name, how = p.how)));
                }
            });
        }
        super::theme::named(ui, t!("Name"), "", |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut inst.title).desired_width(f32::INFINITY).roomy());
            super::text_nav(ui, &r, &inst.title);
        });
        super::theme::buttons(ui, |ui| {
            if let Some(p) = inst.programs.get(*choice) {
                if ui.button(RichText::new(t!("Add it")).bold()).clicked() || super::enter_confirms(ui) {
                    let g = WinGame { id: wingames::new_id(&inst.title), title: inst.title.trim().to_string(), exe: p.exe.clone(), args: p.args.clone(),
                                      workdir: p.workdir.clone(), prefix: inst.prefix.clone(), created_prefix: inst.created, runner: inst.runner, began_on: inst.began_on.clone(),
                                      cd_image: inst.cd_image.clone(), ..Default::default() };
                    self.queue_win_add(g, inst.launcher);
                    return Outcome::Close;
                }
            }
            if ui.button(t!("Choose a program…")).clicked() {
                self.pick(Pick::WinProgramIn(inst.clone()));
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() {
                self.banner(About::File(inst.prefix.clone()), Level::Info, t!("What the installer installed is still in {prefix}; delete it if you don't need it.", prefix = inst.prefix.display()));
                return Outcome::Close;
            }
            Outcome::Keep
        })
    }

    /// A program chosen by hand for what an installer installed.
    pub(super) fn win_program_chosen(&mut self, mut inst: WinInstalled, exe: PathBuf) {
        let name = self.known_title(&exe).unwrap_or_else(|| wingames::title_from_exe(&exe));
        if self.known_title(&exe).is_some() {
            inst.title = name.clone();
        }
        inst.programs.retain(|p| p.exe != exe);
        inst.programs.insert(0, Program { exe, name, args: String::new(), workdir: None, how: t!("your choice").into() });
        self.dialog = Some(Dialog::WinPick { found: inst, choice: 0 });
    }

    /// Removing a game that isn't a UWP app: a Windows game set up here is taken out of the library (its prefix too, if
    /// asked); a launcher's game is uninstalled by its launcher.
    pub(super) fn remove_other_dialog(&mut self, ui: &mut egui::Ui, app: &App, boxes: &mut Boxes) -> Outcome {
        let title = self.title_of(app);
        let Some(g) = app.other.as_ref() else { return Outcome::Close };
        if g.source == Source::Android {
            return self.android_remove_dialog(ui, app, &mut boxes.ticked.saves);
        }
        if let Some(c) = crate::consoles::Console::of(g.source) {
            return self.console_remove_dialog(ui, c, app, boxes);
        }
        if g.source != Source::Windows {
            ui.heading(t!("Uninstall {title}?", title));
            ui.label(t!("{title} belongs to {launcher}: it's uninstalled there, and leaves this library by itself once it is.", title, launcher = crate::i18n::tr(g.source.label())));
            ui.add_space(8.0);
            return ui.horizontal(|ui| {
                if let Some(cmd) = g.uninstall.clone() {
                    if ui.button(RichText::new(t!("Uninstall in {launcher}", launcher = crate::i18n::tr(g.source.label()))).bold()).clicked() {
                        if let Err(e) = crate::others::spawn_detached(&cmd) {
                            self.banner(About::Of("launcher", g.id.clone()), Level::Warning, e);
                        }
                        return Outcome::Close;
                    }
                } else if let Some(cmd) = g.open_launcher.clone() {
                    if ui.button(RichText::new(t!("Open {launcher}", launcher = crate::i18n::tr(g.source.label()))).bold()).clicked() {
                        if let Err(e) = crate::others::spawn_detached(&cmd) {
                            self.banner(About::Of("launcher", g.id.clone()), Level::Warning, e);
                        }
                        return Outcome::Close;
                    }
                }
                if ui.button(t!("Hide it here instead")).on_hover_text(t!("Settings can show hidden games again")).clicked() {
                    if !self.settings.hidden.contains(&app.id()) {
                        self.settings.hidden.push(app.id());
                        self.settings.save();
                    }
                    return Outcome::Close;
                }
                if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
            }).inner;
        }
        ui.heading(t!("Remove {title}?", title));
        ui.label(t!("Takes it out of the library, with its menu launcher and Steam shortcut."));
        self.removal_boxes(ui, &title, boxes, t!("Also move its saves to the Trash"));
        ui.add_space(8.0);
        self.remove_buttons(ui, app, boxes, t!("Remove"))
    }

    /// The Windows game set up here that is being edited: loaded again when another is shown. Its id.
    fn win_editing(&mut self, app: &App) -> Option<String> {
        let id = app.other.as_ref().map(|g| g.native_id().to_string())?;
        if self.win_edit.as_ref().map(|(i, _)| i != &id).unwrap_or(true) {
            self.win_edit = wingames::load(&id).map(|g| (id.clone(), g));
        }
        Some(id)
    }

    /// A DOS game's DOSBox settings (speed, picture, window, network play): saved to its file as they change, given to
    /// winevdm as WINEDOSBOX_* variables when it starts.
    pub(super) fn dos_settings_ui(&mut self, ui: &mut egui::Ui, app: &App) {
        let Some(id) = self.win_editing(app) else { return };
        let Some((_, g)) = self.win_edit.as_mut() else { return };
        let before = g.dos.clone();
        let d = &mut g.dos;
        // "Custom" and "Join a game" chosen with nothing typed yet: remembered while Pogue runs
        let custom_id = egui::Id::new(("dos-cycles-custom", &id));
        let other_id = egui::Id::new(("dos-shader-other", &id));
        let join_id = egui::Id::new(("dos-ipx-join", &id));
        let flag = |ui: &egui::Ui, k: egui::Id| ui.ctx().data(|m| m.get_temp::<bool>(k).unwrap_or(false));
        let set_flag = |ui: &egui::Ui, k: egui::Id, v: bool| ui.ctx().data_mut(|m| m.insert_temp(k, v));
        let width = super::theme::full(ui);

        // speed
        let preset = wingames::DOS_SPEEDS.iter().find(|p| p.1 == d.cycles.trim());
        let custom = flag(ui, custom_id) || (!d.cycles.trim().is_empty() && preset.is_none());
        let shown = if custom { t!("Custom").to_string() } else { preset.map(|p| crate::i18n::tr(p.0).to_string()).unwrap_or_else(|| t!("Automatic").into()) };
        super::theme::named(ui, t!("PC speed"), t!("How fast the emulated PC runs. Too fast and a game is unplayable; too slow and it stutters."), |ui| {
            egui::ComboBox::from_id_salt(("dos-cycles", &id)).selected_text(shown).width(width).list(ui, |ui| {
                if ui.selectable_label(!custom && d.cycles.trim().is_empty(), t!("Automatic"))
                    .on_hover_text(t!("The PC the game was made for, from its program's date (the usual choice)")).clicked() {
                    d.cycles.clear();
                    set_flag(ui, custom_id, false);
                }
                for (label, value, about) in wingames::DOS_SPEEDS {
                    if ui.selectable_label(!custom && d.cycles.trim() == *value, crate::i18n::tr(label)).on_hover_text(crate::i18n::tr(about)).clicked() {
                        d.cycles = value.to_string();
                        set_flag(ui, custom_id, false);
                    }
                }
                if ui.selectable_label(custom, t!("Custom…")).on_hover_text(t!("Type DOSBox's own cycles setting (\"fixed 3000\", \"auto 8000 limit 50000\", \"max\")")).clicked() {
                    set_flag(ui, custom_id, true);
                }
            });
        });
        if custom {
            let r = ui.add(egui::TextEdit::singleline(&mut d.cycles).hint_text("fixed 3000").font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy()) // not translated: a DOSBox setting
                .on_hover_text(t!("DOSBox's cycles setting: \"fixed <n>\", \"auto <n> limit <n>\" or \"max\". Empty: automatic."));
            super::text_nav(ui, &r, &d.cycles);
        }
        ui.dim(t!("Ctrl+F11 and Ctrl+F12 slow it down and speed it up while playing."));
        ui.add_space(4.0);

        // picture
        let known = wingames::DOS_SHADERS.iter().find(|s| s.0 == d.shader.trim());
        let other = flag(ui, other_id) || (!d.shader.trim().is_empty() && known.is_none());
        let shown = if other { t!("Other").to_string() } else { crate::i18n::tr(known.map(|s| s.1).unwrap_or(wingames::DOS_SHADERS[0].1)).to_string() };
        super::theme::named(ui, t!("Picture"), t!("How the game's picture is drawn: like the CRT monitor it was made for, or with sharp pixels"), |ui| {
            egui::ComboBox::from_id_salt(("dos-shader", &id)).selected_text(shown).width(width).list(ui, |ui| {
                for (i, (name, label, about)) in wingames::DOS_SHADERS.iter().enumerate() {
                    let on = !other && (d.shader.trim() == *name || (i == 0 && d.shader.trim().is_empty()));
                    if ui.selectable_label(on, crate::i18n::tr(label)).on_hover_text(crate::i18n::tr(about)).clicked() {
                        // the default is kept as none chosen, so a new default in wine-pogue reaches it
                        d.shader = if i == 0 { String::new() } else { name.to_string() };
                        set_flag(ui, other_id, false);
                    }
                }
                if ui.selectable_label(other, t!("Other…")).on_hover_text(t!("Type the name of another of DOSBox-X's shaders (its glshaders folder)")).clicked() {
                    set_flag(ui, other_id, true);
                }
            });
        });
        if other {
            let r = ui.add(egui::TextEdit::singleline(&mut d.shader).hint_text("crt-pi").font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy()) // not translated: a shader name
                .on_hover_text(t!("A DOSBox-X shader's name, without .glsl. Empty: the CRT monitor."));
            super::text_nav(ui, &r, &d.shader);
        }
        ui.add_space(4.0);

        // network play
        let join = flag(ui, join_id) || (!d.ipx.trim().is_empty() && d.ipx.trim() != "server");
        let host = !join && d.ipx.trim() == "server";
        let shown = if join { t!("Join a game") } else if host { t!("Host a game") } else { t!("Off") };
        super::theme::named(ui, t!("Network play (IPX)"), t!("For DOS games' network multiplayer (Doom, Warcraft II, Duke Nukem 3D ...): \
                                                         one player hosts, the others join them over the LAN or the internet"), |ui| {
            egui::ComboBox::from_id_salt(("dos-ipx", &id)).selected_text(shown).width(width).list(ui, |ui| {
                if ui.selectable_label(!join && !host, t!("Off")).on_hover_text(t!("No network play")).clicked() {
                    d.ipx.clear();
                    set_flag(ui, join_id, false);
                }
                if ui.selectable_label(host, t!("Host a game"))
                    .on_hover_text(t!("The others join this computer (UDP port 213 must be open to them)")).clicked() {
                    d.ipx = "server".into();
                    set_flag(ui, join_id, false);
                }
                if ui.selectable_label(join, t!("Join a game…")).on_hover_text(t!("Join the computer hosting the game, by its address")).clicked() {
                    if !join {
                        d.ipx.clear();
                    }
                    set_flag(ui, join_id, true);
                }
            });
        });
        if join {
            let r = ui.add(egui::TextEdit::singleline(&mut d.ipx).hint_text(t!("192.168.1.20 or host:port")).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy())
                .on_hover_text(t!("The host's name or IP address, and its port if it isn't 213 (host:port)"));
            super::text_nav(ui, &r, &d.ipx);
        }
        ui.add_space(4.0);

        super::check(ui, &mut d.windowed, t!("Start in a window"))
            .on_hover_text(t!("Start the game in a window instead of full screen (Alt+Enter switches while playing)"));
        super::check(ui, &mut d.system_frame, t!("Use DOSBox's own window"))
            .on_hover_text(t!("DOSBox-X's own window, with its menus, instead of Pogue's title bar"));
        let mut vsync = !d.no_vsync;
        super::check(ui, &mut vsync, t!("Sync to the display"))
            .on_hover_text(t!("Show each frame in step with the display's refresh, without tearing (the game's speed stays the same)"));
        d.no_vsync = !vsync;
        ui.add_space(4.0);
        let default = *d == wingames::DosSettings::default();
        if ui.add_enabled(!default, egui::Button::new(t!("Reset to defaults"))).on_hover_text(t!("Automatic speed, the CRT monitor, full screen, no network play")).clicked() {
            *d = wingames::DosSettings::default();
            for k in [custom_id, other_id, join_id] {
                set_flag(ui, k, false);
            }
        }
        if g.dos != before {
            let g = g.clone();
            if let Err(e) = g.save() {
                self.banner(About::Options(g.id.clone()), Level::Error, e);
            } else {
                self.withdraw(&About::Options(g.id.clone()));
            }
        }
    }

    /// A DOS or Windows 3.x game's controller layout: each button, the D-pad and the sticks, changed from wine-pogue's
    /// own layout; saved to its file as it changes, given to winevdm as WINE_PAD_MAP.
    pub(super) fn controls_ui(&mut self, ui: &mut egui::Ui, app: &App) {
        let Some(id) = self.win_editing(app) else { return };
        let Some((_, g)) = self.win_edit.as_mut() else { return };
        let dos = g.kind() == wingames::GameKind::Dos;
        let before = g.controls.clone();
        let keys_only_before = g.dos.keys_only;
        // the boxes take what the labels leave, with room beside them for a button's + (another key), so they line up; long
        // labels go on in the next line
        const BETWEEN: f32 = 10.0;
        const PAD: f32 = 10.0;
        let font = egui::TextStyle::Body.resolve(ui.style());
        let width_of = |text: &str| ui.painter().layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE).size().x;
        let longest = wingames::PAD_INPUTS.iter().map(|(_, l, _)| width_of(crate::i18n::tr(l))).fold(0.0, f32::max);
        let room = ui.available_width() - BETWEEN - ui.spacing().item_spacing.x - (width_of("+") + 2.0 * PAD) - 2.0 * PAD - 2.0;
        let labels = longest.ceil().min((room * 0.5).max(room - 200.0));
        let width = (room - labels).clamp(60.0, 200.0);
        egui::Grid::new(("pad-grid", &id)).num_columns(2).spacing([BETWEEN, 8.0]).show(ui, |ui| {
            ui.spacing_mut().button_padding.x = PAD;
            for (input, label, set) in wingames::PAD_INPUTS {
                let default = wingames::pad_default(input, dos);
                let current = g.controls.get(*input).cloned().unwrap_or_else(|| default.to_string());
                let choices: Vec<(&str, &str)> = if *set {
                    // the mouse from a stick, in Windows 3.x games only
                    wingames::PAD_STICKS.iter().copied().filter(|(k, _)| *k != "mouse" || (!dos && *input != "dpad")).collect()
                } else {
                    wingames::PAD_KEYS.iter().copied().filter(|(k, _)| !dos || !k.ends_with("mouse")).collect()
                };
                let name = |k: &str| choices.iter().find(|c| c.0 == k).map(|c| crate::i18n::tr(c.1).to_string()).unwrap_or_else(|| k.to_string());
                ui.vertical(|ui| {
                    ui.set_width(labels);
                    ui.add_space(((super::theme::HIGH - ui.text_style_height(&egui::TextStyle::Body)) / 2.0).round());
                    ui.add(egui::Label::new(crate::i18n::tr(label)).wrap());
                });
                // a button's keys: one, or several joined by "+" that it presses together (Ctrl+Alt); a stick one mode
                let mut keys: Vec<String> = if *set { vec![current.clone()] } else { current.split('+').map(str::to_string).collect() };
                let mut changed = false;
                let can_add = !*set && keys.len() < wingames::PAD_CHORD && keys[0] != "none";
                ui.vertical(|ui| {
                    for i in 0..keys.len() {
                        ui.horizontal(|ui| {
                            let last = i + 1 == keys.len();
                            let mut chosen = None;
                            egui::ComboBox::from_id_salt(("pad", &id, *input, i)).selected_text(name(&keys[i])).width(width).height(320.0)
                                .list(ui, |ui| {
                                    for (k, l) in &choices {
                                        // the first key's choices name the default; a further key is taken away by Nothing
                                        let text = if i == 0 && *k == default { t!("{key} (default)", key = crate::i18n::tr(l)) } else { crate::i18n::tr(l).to_string() };
                                        if (i == 0 || !keys.iter().any(|x| x == k) || keys[i] == *k)
                                            && ui.selectable_label(keys[i] == *k, text).clicked()
                                        {
                                            chosen = Some(k.to_string());
                                        }
                                    }
                                });
                            if let Some(k) = chosen {
                                if k == "none" && i > 0 {
                                    keys.remove(i);
                                } else if k == "none" || i == 0 && keys.len() > 1 && keys[1..].contains(&k) {
                                    // Nothing for the first key, or a key the button already presses: that alone
                                    keys = vec![k];
                                } else {
                                    keys[i] = k;
                                }
                                changed = true;
                            }
                            if last && can_add {
                                let mut add = None;
                                ui.menu_button("+", |ui| {
                                    super::theme::menu(ui);
                                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                        for (k, l) in choices.iter().filter(|(k, _)| *k != "none" && !keys.iter().any(|x| x == k)) {
                                            if ui.button(crate::i18n::tr(l)).clicked() {
                                                add = Some(k.to_string());
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                })
                                .response
                                .on_hover_text(t!("Another key this button presses at the same time"));
                                if let Some(k) = add {
                                    keys.push(k);
                                    changed = true;
                                }
                            }
                        });
                        if changed {
                            break;
                        }
                    }
                });
                if changed {
                    let k = keys.join("+");
                    // the default is kept as no change, so a new default in wine-pogue reaches it
                    if k == default {
                        g.controls.remove(*input);
                    } else {
                        g.controls.insert(input.to_string(), k);
                    }
                }
                ui.end_row();
            }
        });
        ui.add_space(2.0);
        if dos {
            ui.add_space(2.0);
            super::check(ui, &mut g.dos.keys_only, t!("Keys only, no joystick"))
                .on_hover_text(t!("The game sees no joystick, and every button and stick always acts as its keys. For games that \
                                read the joystick while played with the keyboard, where a button's key otherwise does nothing"));
        }
        ui.dim(if dos && g.dos.keys_only {
            t!("The game sees no joystick: the controller acts only as these keys.")
        } else if dos {
            t!("The game's own joystick support still sees the controller as a joystick.")
        } else {
            t!("While the game reads the joystick itself, the controller is its joystick instead.")
        });
        ui.dim(t!("+ adds another key a button presses at the same time, such as Ctrl+Alt, or Enter and Alt for menus and play alike."));
        ui.dim(t!("Press View and B together for the in-game menu: Resume or Quit Game (Create and Circle on PlayStation, − and A on Switch)."));
        ui.add_space(4.0);
        if ui.add_enabled(!g.controls.is_empty(), egui::Button::new(t!("Reset to defaults"))).clicked() {
            g.controls.clear();
        }
        if g.controls != before || g.dos.keys_only != keys_only_before {
            let g = g.clone();
            if let Err(e) = g.save() {
                self.banner(About::Options(g.id.clone()), Level::Error, e);
            } else {
                self.withdraw(&About::Options(g.id.clone()));
            }
        }
    }

    /// The options of a Windows game set up here: saved to its file as they change.
    pub(super) fn win_options_ui(&mut self, ui: &mut egui::Ui, app: &App, full: bool) {
        let Some(id) = self.win_editing(app) else { return };
        if self.win_edit.as_ref().is_some_and(|(_, g)| g.os.is_some()) {
            self.os_options_ui(ui, &id, full);
            return;
        }
        // the programs in its install folder, for choosing which one starts (read once)
        let exes = match &self.win_edit {
            // never a whole home folder or the root (a program run from there): too much to look through
            Some((_, g)) if full && g.install_dir().components().count() > 3 && g.install_dir() != crate::paths::home() => {
                let dir = g.install_dir();
                if crate::playable::is_there(&app.id(), &g.exe) != Some(true) {
                    Vec::new()
                } else {
                    crate::reach::soon("programs", &dir, |d| util::find_exes(d, 4)).unwrap_or_default()
                }
            }
            _ => Vec::new(),
        };
        self.controller_ui(ui, app);
        let Some((_, g)) = self.win_edit.as_mut() else { return };
        let all = self.settings.net_on(crate::netlimit::On::of_game(g));
        let before = g.clone();
        let mut choose = false;
        let (mut choose_icon, mut reset_icon) = (false, false);
        let mut get_runner = None;
        let mangohud = super::have(ui.ctx(), "mangohud");
        let gamemode = super::have(ui.ctx(), "gamemoderun");
        super::check(ui, &mut g.dxvk_hud, t!("Show the frame rate (DXVK)"));
        ui.add_enabled(mangohud || g.mangohud, super::Check::new(&mut g.mangohud, t!("MangoHud overlay")))
            .on_disabled_hover_text(t!("MangoHud isn't installed"));
        ui.add_enabled(gamemode || g.gamemode, super::Check::new(&mut g.gamemode, t!("GameMode")))
            .on_disabled_hover_text(t!("GameMode (gamemoderun) isn't installed"));
        super::net_choice(ui, &mut g.net, None, all);
        if g.kind() == wingames::GameKind::Win3x {
            super::check(ui, &mut g.windowed, t!("Start in a window"))
                .on_hover_text(t!("Games start full screen: this starts it in a window instead. Its title bar's button switches either way."));
            let default = wingames::keep_size_default(&g.exe);
            let mut keep = g.keep_size.unwrap_or(default);
            if super::check(ui, &mut keep, t!("Keep its original size when enlarged"))
                .on_hover_text(t!("Scale the whole game up when its window is enlarged or full screen, instead of letting it \
                                maximise and draw in its top left corner (on by default for Chip's Challenge, JezzBall, \
                                Tetravex, TriPeaks and Tut's Tomb)"))
                .changed()
            {
                g.keep_size = if keep == default { None } else { Some(keep) };
            }
            let label = |z: Option<f32>| z.map(|z| t!("{z}×", z)).unwrap_or_else(|| t!("Auto").to_string());
            super::theme::named(ui, t!("Scale in full screen"), t!("How much bigger a game whose window can be resized is \
                    drawn in full screen: 2× fills the screen with a game drawn at half its size, twice as big. Auto is 1×."), |ui| {
                egui::ComboBox::from_id_salt("win16-zoom").width(super::theme::full(ui)).selected_text(label(g.zoom)).list(ui, |ui| {
                    ui.selectable_value(&mut g.zoom, None, t!("Auto"));
                    for i in 1..=20 {
                        let z = i as f32 * 0.25;
                        ui.selectable_value(&mut g.zoom, Some(z), label(Some(z)));
                    }
                });
            });
        }
        // (what only wine-pogue's Wine knows)
        let default = runners::effective(&WinGame { runner: Runner::Default, ..g.clone() });
        let ours = g.kind() != wingames::GameKind::Windows || runners::effective(g) == Runner::WinePogue && runners::chosen(g).is_none();
        if g.kind() != wingames::GameKind::Dos && ours {
            super::pointer_choice(ui, &mut g.pointer);
        }
        if g.kind() == wingames::GameKind::Windows && ours {
            // (radio buttons as for the pointer: this is in the right-click menu too)
            super::theme::choices(ui, t!("Title bar"), t!("Pogue's title bar on the game's windows. Over a full screen game it comes \
                    when you rest the pointer at the top edge and then move it onto the small tab that appears there."), |ui| {
                for c in crate::apps::TitleBar::ALL {
                    super::theme::radio(ui, &mut g.title_bar, c, c.label());
                }
            });
        }
        if g.kind() == wingames::GameKind::Windows && ours {
            let names = crate::knownapps_schema::WINVER;
            let label = |v: &Option<String>| v.as_deref().and_then(|v| names.iter().find(|(k, _)| *k == v)).map(|(_, l)| crate::i18n::tr(l)).unwrap_or(t!("Automatic"));
            super::theme::named(ui, t!("Windows version"), t!("The Windows the game is told it runs on. Automatic is Windows 10; \
                    a game from the Windows 95 era that says it needs Windows 95 starts with Windows 95, \
                    which also gives it the 256-colour screen modes it asks for, its picture scaled to the screen."), |ui| {
                egui::ComboBox::from_id_salt("winver").width(super::theme::full(ui)).selected_text(label(&g.winver)).list(ui, |ui| {
                    ui.selectable_value(&mut g.winver, None, t!("Automatic"));
                    for (k, l) in names {
                        ui.selectable_value(&mut g.winver, Some(k.to_string()), crate::i18n::tr(l));
                    }
                });
            });
            ui.add(super::Check::new(&mut g.colors256, t!("256-colour screen"))).on_hover_text(t!("Shows the game on \
                a 256-colour palette display, as Windows 95 era games that draw through their own palette need: without \
                it their colours can be wrong and their pointer leaves marks. The game is shown full screen, scaled \
                up as a whole as Windows 3.x games are."));
            super::check(ui, &mut g.real_steam, t!("Use the real Steam, not wine-pogue's offline Steam"))
                .on_hover_text(t!("wine-pogue gives games that use Steam their own offline Steam, so they run without the Steam client \
                    (it never contacts Steam). Tick this to turn that off, when the game is run through a real Steam client."));
        }
        if full {
            let windows = g.kind() == wingames::GameKind::Windows;
            get_runner = super::runners::choice(ui, &mut g.runner, default, windows);
            // the program to start, from those in its install folder (a launcher, the game, a tool beside it); the game
            // keeps its name and icon
            let dir = g.install_dir();
            let shown = g.exe.strip_prefix(&dir).map(|r| r.to_string_lossy().replace('/', "\\")).unwrap_or_else(|_| g.exe.display().to_string());
            super::theme::named(ui, t!("Program to start"), "", |ui| {
                if exes.len() > 1 {
                    let mut pick: Option<String> = None;
                    egui::ComboBox::from_id_salt(("win-exe", &id)).selected_text(&shown).width(super::theme::full(ui)).list(ui, |ui| {
                        for e in &exes {
                            if ui.selectable_label(e.eq_ignore_ascii_case(&shown), e).clicked() {
                                pick = Some(e.clone());
                            }
                        }
                    }).response.on_hover_text(g.exe.display().to_string());
                    if let Some(e) = pick.filter(|e| !e.eq_ignore_ascii_case(&shown)) {
                        g.exe = dir.join(e.replace('\\', "/"));
                        // it starts in its own folder (a shortcut's folder was the old program's)
                        g.workdir = None;
                        // and is whatever kind that program is
                        g.kind = None;
                    }
                } else {
                    ui.add(egui::Label::new(RichText::new(&shown).monospace().size(super::theme::SMALL)).truncate()).on_hover_text(g.exe.display().to_string());
                }
            });
            if ui.button(t!("Choose another program…")).on_hover_text(t!("Any program, anywhere: the game takes that program's icon")).clicked() {
                choose = true;
            }
            ui.horizontal(|ui| {
                if ui.button(t!("Choose icon…")).on_hover_text(t!("A picture of your own (PNG, JPEG, ICO or BMP) as the game's icon")).clicked() {
                    choose_icon = true;
                }
                if g.icon_from == Some(crate::knownapps::IconFrom::User) && ui.button(t!("Default icon"))
                    .on_hover_text(t!("The game's own icon again")).clicked() {
                    reset_icon = true;
                }
            });
            super::theme::named(ui, t!("Arguments"), "", |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut g.args).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy());
                super::text_nav(ui, &r, &g.args);
            });
            super::theme::named(ui, t!("Environment variables (NAME=value, one per line)"), "", |ui| {
                let r = ui.add(egui::TextEdit::multiline(&mut g.env).desired_rows(2).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy());
                super::text_nav(ui, &r, &g.env);
            });
        }
        // a DOS or Windows 3.x game's CD, as an image
        let mut choose_cd = false;
        if full && matches!(g.kind(), wingames::GameKind::Dos | wingames::GameKind::Win3x) {
            ui.add_space(4.0);
            let images = match g.cd_image.trim() {
                "" => {
                    let its = g.clone();
                    crate::reach::soon("discs", &g.exe, move |_| wingames::cd_images(&its)).unwrap_or_default()
                }
                _ => wingames::cd_images(g),
            };
            let names: Vec<String> = images.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().to_string()).collect();
            super::theme::named(ui, t!("CD image"), "", |ui| {
                let text = if names.is_empty() { t!("None").to_string() } else { names.join(", ") };
                let auto = g.cd_image.trim().is_empty() && !names.is_empty();
                ui.add(egui::Label::new(RichText::new(if auto { t!("{text} (found beside the game)", text) } else { text }).size(super::theme::SMALL)).truncate())
                    .on_hover_text(images.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"));
            });
            ui.horizontal(|ui| {
                if ui.button(t!("Choose…")).on_hover_text(t!("The game's CD as a .cue (with its .bin or .wav tracks) or .iso image; \
                                                         choose one per disc for a game on several (Ctrl+F4 changes disc in DOS games)")).clicked() {
                    choose_cd = true;
                }
                if ui.add_enabled(!g.cd_image.trim().is_empty(), egui::Button::new(t!("Automatic")))
                    .on_hover_text(t!("Use the .cue or .iso images in the game's folder, if there are any")).clicked() {
                    g.cd_image.clear();
                }
            });
            ui.dim(if g.kind() == wingames::GameKind::Dos {
                t!("DOS games find it as drive D:, with its CD music.")
            } else {
                t!("Windows 3.x games play its CD music.")
            });
        }
        let changed = *g != before;
        let runner_before = before.runner;
        let g = g.clone();
        if choose {
            self.pick(Pick::WinChangeExe(id.clone()));
        }
        if choose_cd {
            self.pick(Pick::WinCdImage(id.clone()));
        }
        if choose_icon {
            self.pick(Pick::WinIcon(id.clone()));
        }
        if reset_icon {
            let mut g = g.clone();
            if let Err(e) = wingames::reset_icon(&mut g) {
                self.banner(About::Options(g.id.clone()), Level::Error, e);
            }
            self.win_edit = None;
            self.ctx.forget_all_images();
            self.scan_others();
            return;
        }
        if changed {
            if let Err(e) = g.save() {
                self.banner(About::Options(g.id.clone()), Level::Error, e);
            } else {
                self.withdraw(&About::Options(g.id.clone()));
            }
            // (its processes are elsewhere)
            if g.runner != runner_before {
                self.scan_others();
            }
        }
        if let Some(f) = get_runner {
            self.runner_set_up(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_titles() {
        assert_eq!(title_from_installer(Path::new("/d/setup_the_witcher_3_wild_hunt_4.04.exe")), "The Witcher 3 Wild Hunt");
        assert_eq!(title_from_installer(Path::new("/d/Max Payne 3/setup.exe")), "Max Payne 3");
        assert_eq!(title_from_installer(Path::new("/d/Northgard-Installer-v2.exe")), "Northgard");
    }
}
