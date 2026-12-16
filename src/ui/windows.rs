//! Windows games (not UWP) in the library: adding them from an installer, their program or their folder, choosing
//! what an installer installed, their options, and removing them; and the games of other launchers' removal.
use super::Dim;
use super::Roomy;
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::{Gui, Level, Pick};
use crate::apps::App;
use crate::others::Source;
use crate::peicon::ExeKind;
use crate::wingames::{self, Program, Runner, WinGame};
use crate::{paths, util};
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
        return p.parent().map(wingames::title_from_folder).filter(|t| !t.is_empty()).unwrap_or_else(|| "Game".into());
    }
    words.join(" ")
}

/// A new game's prefix, chosen for it: the shared retro one for a Windows 3.x or DOS program, else the shared default
/// one (what the desktop runs Windows programs in too). Store apps have one of their own (prefixes/uwp).
pub(super) fn new_prefix_for(_title: &str, exe: &Path) -> String {
    if crate::peicon::kind(exe).is_retro() {
        return paths::retro_prefix().to_string_lossy().to_string();
    }
    paths::default_prefix().to_string_lossy().to_string()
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
        let prefix = in_prefix.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| new_prefix_for(&title, &path));
        self.ask(Dialog::AddWindows(WinForm { path: path.clone(), kind, title, prefix, programs: vec![path], choice: 0,
                                              runner: Runner::WinePogue, launcher: self.settings.install_launcher, in_prefix }));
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
            let rows: Vec<ManyRow> = games.into_iter().map(|(p, title, _)| ManyRow { path: p.clone(), folder: false, programs: vec![p], choice: 0,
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
        let prefix = in_prefix.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| new_prefix_for(&title, &programs[0]));
        self.ask(Dialog::AddWindows(WinForm { path: dir, kind: WinKind::Folder, title, prefix, programs, choice: 0,
                                              runner: Runner::WinePogue, launcher: self.settings.install_launcher, in_prefix }));
        true
    }

    fn runner_choice(ui: &mut egui::Ui, runner: &mut Runner) {
        let umu = wingames::umu().is_some();
        if !umu && *runner == Runner::WinePogue {
            return;
        }
        ui.horizontal(|ui| {
            ui.label("Run it with");
            egui::ComboBox::from_id_salt("runner").selected_text(runner.label()).width(200.0).show_ui(ui, |ui| {
                ui.selectable_value(runner, Runner::WinePogue, Runner::WinePogue.label());
                ui.add_enabled_ui(umu, |ui| { ui.selectable_value(runner, Runner::Umu, Runner::Umu.label()); });
            });
        }).response.on_hover_text("wine-pogue's Wine comes with Pogue, with DXVK and vkd3d-proton for Direct3D 10 to 12. \
                                   Proton (through umu-run, which Lutris has) suits some games better; it downloads itself the first time.");
    }

    pub(super) fn add_windows_dialog(&mut self, ui: &mut egui::Ui, f: &mut WinForm) -> Outcome {
        ui.heading("Add a Windows game or app");
        ui.add(egui::Label::new(RichText::new(f.path.display().to_string()).color(super::theme::dim(ui)).size(11.5)).truncate());
        if f.kind != WinKind::Folder && !f.path.extension().map(|e| e.eq_ignore_ascii_case("msi")).unwrap_or(false) {
            let before = f.kind;
            ui.radio_value(&mut f.kind, WinKind::Installer, "It's an installer: run it, then add the game it installs");
            ui.radio_value(&mut f.kind, WinKind::Program, "It's the game itself: add it as it is");
            if before != f.kind {
                f.title = if f.kind == WinKind::Installer { title_from_installer(&f.path) }
                          else { self.known_title(&f.path).unwrap_or_else(|| wingames::title_from_exe(&f.path)) };
                if f.in_prefix.is_none() {
                    f.prefix = new_prefix_for(&f.title, &f.path);
                }
            }
        }
        if f.kind == WinKind::Folder {
            let before = f.choice;
            ui.horizontal(|ui| {
                ui.label("Program");
                let dir = f.path.clone();
                let rel = |p: &PathBuf| p.strip_prefix(&dir).unwrap_or(p).display().to_string();
                egui::ComboBox::from_id_salt("winexe").width(380.0)
                    .selected_text(f.programs.get(f.choice).map(rel).unwrap_or_default())
                    .show_ui(ui, |ui| {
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
                        f.prefix = new_prefix_for(&f.title, exe);
                    }
                }
            }
        }
        ui.horizontal(|ui| {
            ui.label("Name");
            let r = ui.add(egui::TextEdit::singleline(&mut f.title).desired_width(360.0).roomy());
            super::text_nav(ui, &r, &f.title);
            if r.changed() && f.in_prefix.is_none() {
                if let Some(exe) = f.programs.get(f.choice) {
                    f.prefix = new_prefix_for(&f.title, exe);
                }
            }
        });
        match &f.in_prefix {
            Some(p) => {
                ui.dim(format!("It's in the Wine prefix {}: it runs there.", p.display()));
            }
            // chosen for it behind the scenes (new_prefix_for)
            None => {}
        }
        Self::runner_choice(ui, &mut f.runner);
        if let Some(exe) = f.programs.get(f.choice) {
            match crate::peicon::kind(exe) {
                ExeKind::Win16 => {
                    ui.dim("A Windows 3.x program: Wine runs it with its 16-bit support, in the program's folder.");
                }
                ExeKind::Dos => match crate::runtime::Runtime::dosbox() {
                    Some(d) => {
                        ui.dim(format!("A DOS program: Wine runs it in {}, in the program's folder.",
                                       d.file_name().unwrap_or_default().to_string_lossy()));
                    }
                    _ => {
                        ui.colored_label(super::theme::warn(ui), "A DOS program: Wine runs these in DOSBox, which isn't installed. \
                                                                 Install DOSBox-X, DOSBox Staging or DOSBox to play it.");
                    }
                },
                _ => {}
            }
        }
        super::check(ui, &mut f.launcher, "Add a launcher to the applications menu");
        if f.kind == WinKind::Installer {
            ui.dim("The installer opens in its own window: install to the folder it suggests. What it installed is found afterwards.");
        } else if f.kind == WinKind::Folder || f.in_prefix.is_none() {
            ui.dim("Its files stay where they are.");
        }
        ui.add_space(8.0);
        let can = self.rt.installed() || f.runner == Runner::Umu;
        if !can {
            ui.colored_label(super::theme::warn(ui), "wine-pogue is still being set up: this works once it's ready.");
        }
        ui.horizontal(|ui| {
            let go = if f.kind == WinKind::Installer { "Run the installer" } else { "Add it" };
            let ok = can && !f.title.trim().is_empty();
            if ui.add_enabled(ok, egui::Button::new(RichText::new(go).bold())).clicked() || (ok && super::enter_confirms(ui)) {
                self.settings.install_launcher = f.launcher;
                self.settings.save();
                self.start_windows(f.clone());
                return Outcome::Close;
            }
            if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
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
                self.jobs.queue(format!("Installing {title}"), move |ctx| {
                    let programs = wingames::run_installer(ctx, &rt, &installer, &prefix, runner)?;
                    let n = programs.len();
                    ctx.ui(crate::jobs::UiEvent::WinInstalled(WinInstalled { title, prefix, programs, runner, launcher, created, cd_image: String::new() }));
                    Ok(if n == 0 { "The installer finished, but no program was found: choose it".into() } else { "The installer finished".into() })
                });
            }
            WinKind::Program | WinKind::Folder => {
                let Some(exe) = f.programs.get(f.choice).cloned() else { return };
                let g = WinGame { id: wingames::new_id(&title), title: title.clone(), exe, prefix, created_prefix: created, runner: f.runner, ..Default::default() };
                self.queue_win_add(g, f.launcher);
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
                return games.into_iter().map(|(x, title, _)| ManyRow { path: x.clone(), folder: false, programs: vec![x], choice: 0, title,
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
        let added: std::collections::HashSet<PathBuf> = wingames::load_all().into_iter()
            .map(|g| std::fs::canonicalize(&g.exe).unwrap_or(g.exe)).collect();
        programs.iter().filter(|p| !added.contains(&std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()))).filter_map(|p| {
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
        Some(ManyRow { path: p.to_path_buf(), folder, programs, choice: 0, title, on: true, in_prefix })
    }

    pub(super) fn add_many_dialog(&mut self, ui: &mut egui::Ui, rows: &mut [ManyRow], launcher: &mut bool) -> Outcome {
        ui.heading(format!("Add {} games", rows.len()));
        ui.label("Each is added as a game of its own, its files left where they are. Its options (the runner and the rest) can be changed once it's added.");
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(420.0).show(ui, |ui| super::in_view(ui, |ui| {
            for (i, r) in rows.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        super::check(ui, &mut r.on, "");
                        let edit = ui.add_enabled(r.on, egui::TextEdit::singleline(&mut r.title).desired_width(440.0).roomy());
                        super::text_nav(ui, &edit, &r.title);
                    });
                    ui.indent("about", |ui| {
                        ui.add(egui::Label::new(RichText::new(r.path.display().to_string()).color(super::theme::dim(ui)).size(11.5)).truncate());
                        if r.folder && r.programs.len() > 1 {
                            let before = r.choice;
                            ui.horizontal(|ui| {
                                ui.label("Program");
                                let dir = r.path.clone();
                                let rel = |p: &PathBuf| p.strip_prefix(&dir).unwrap_or(p).display().to_string();
                                egui::ComboBox::from_id_salt("exe").width(380.0)
                                    .selected_text(r.programs.get(r.choice).map(rel).unwrap_or_default())
                                    .show_ui(ui, |ui| {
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
                        let what = match r.programs.get(r.choice).map(|p| crate::peicon::kind(p)) {
                            Some(ExeKind::Win16) => "A Windows 3.x game",
                            Some(ExeKind::Dos) if crate::runtime::Runtime::dosbox().is_none() => "A DOS game: DOSBox isn't installed, which it needs",
                            Some(ExeKind::Dos) => "A DOS game",
                            _ => "A Windows game",
                        };
                        ui.dim(match &r.in_prefix {
                            Some(p) => format!("{what}, in the Wine prefix {}: it runs there.", p.display()),
                            None => format!("{what}."),
                        });
                    });
                    ui.add_space(4.0);
                });
            }
        }));
        super::check(ui, launcher, "Add launchers to the applications menu");
        ui.add_space(8.0);
        let can = self.rt.installed();
        if !can {
            ui.colored_label(super::theme::warn(ui), "wine-pogue is still being set up: this works once it's ready.");
        }
        ui.horizontal(|ui| {
            let n = rows.iter().filter(|r| r.on && !r.title.trim().is_empty()).count();
            if ui.add_enabled(can && n > 0, egui::Button::new(RichText::new(format!("Add {n}")).bold())).clicked() || (can && n > 0 && super::enter_confirms(ui)) {
                self.settings.install_launcher = *launcher;
                self.settings.save();
                self.add_rows(rows, *launcher);
                return Outcome::Close;
            }
            if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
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
        // ids kept apart from each other too: none of these is saved yet
        let mut taken: Vec<String> = Vec::new();
        let mut games = Vec::new();
        for r in rows.iter().filter(|r| r.on && !r.title.trim().is_empty()) {
            let Some(exe) = r.programs.get(r.choice).cloned() else { continue };
            let title = r.title.trim().to_string();
            let mut id = wingames::new_id(&title);
            let mut k = 2;
            while taken.contains(&id) {
                id = wingames::new_id(&format!("{title} {k}"));
                k += 1;
            }
            taken.push(id.clone());
            let prefix = r.in_prefix.clone().unwrap_or_else(|| PathBuf::from(new_prefix_for(&title, &exe)));
            games.push(WinGame { id, title, exe, prefix, runner: Runner::WinePogue, ..Default::default() });
        }
        match games.len() {
            0 => {}
            1 => self.queue_win_add(games.remove(0), launcher),
            n => {
                let rt = self.rt.clone();
                self.jobs.queue(format!("Adding {n} games"), move |ctx| {
                    let mut added = Vec::new();
                    for (i, g) in games.iter().enumerate() {
                        ctx.step(format!("Adding {} ({} of {n})", g.title, i + 1));
                        match wingames::add(ctx, &rt, g, launcher) {
                            Ok(_) => added.push(g.title.clone()),
                            Err(e) => ctx.warning(format!("{}: {e}", g.title)),
                        }
                    }
                    match added.len() {
                        0 => Err("none of the games could be added".into()),
                        k if k == n => Ok(format!("{n} games are in the library: {}", crate::util::and_list(&added))),
                        k => Ok(format!("{k} of {n} games are in the library: {} (the output says why not the rest)", crate::util::and_list(&added))),
                    }
                });
            }
        }
    }

    pub(super) fn queue_win_add(&mut self, g: WinGame, launcher: bool) {
        let rt = self.rt.clone();
        self.jobs.queue(format!("Adding {}", g.title), move |ctx| wingames::add(ctx, &rt, &g, launcher));
    }

    pub(super) fn win_pick_dialog(&mut self, ui: &mut egui::Ui, inst: &mut WinInstalled, choice: &mut usize) -> Outcome {
        ui.heading(format!("Add {}", inst.title));
        if inst.programs.is_empty() {
            ui.label("The installer finished, but no new shortcut or program folder was found. Choose the game's program.");
        } else {
            ui.label("Which of these is the game?");
            egui::ScrollArea::vertical().drag_to_scroll(false).max_height(260.0).show(ui, |ui| super::in_view(ui, |ui| {
                for (i, p) in inst.programs.iter().enumerate() {
                    ui.radio_value(choice, i, format!("{} (from {})", p.name, p.how));
                    ui.add(egui::Label::new(RichText::new(p.exe.display().to_string()).color(super::theme::dim(ui)).size(11.5)).truncate());
                }
            }));
        }
        ui.horizontal(|ui| {
            ui.label("Name");
            let r = ui.add(egui::TextEdit::singleline(&mut inst.title).desired_width(360.0).roomy());
            super::text_nav(ui, &r, &inst.title);
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if let Some(p) = inst.programs.get(*choice) {
                if ui.button(RichText::new("Add it").bold()).clicked() || super::enter_confirms(ui) {
                    let g = WinGame { id: wingames::new_id(&inst.title), title: inst.title.trim().to_string(), exe: p.exe.clone(), args: p.args.clone(),
                                      workdir: p.workdir.clone(), prefix: inst.prefix.clone(), created_prefix: inst.created, runner: inst.runner,
                                      cd_image: inst.cd_image.clone(), ..Default::default() };
                    self.queue_win_add(g, inst.launcher);
                    return Outcome::Close;
                }
            }
            if ui.button("Choose a program…").clicked() {
                self.pick(Pick::WinProgramIn(inst.clone()));
                return Outcome::Close;
            }
            if ui.button("Cancel").clicked() {
                self.banner(Level::Info, format!("What the installer installed is still in {}; delete it if you don't need it.", inst.prefix.display()));
                return Outcome::Close;
            }
            Outcome::Keep
        }).inner
    }

    /// A program chosen by hand for what an installer installed.
    pub(super) fn win_program_chosen(&mut self, mut inst: WinInstalled, exe: PathBuf) {
        let name = self.known_title(&exe).unwrap_or_else(|| wingames::title_from_exe(&exe));
        if self.known_title(&exe).is_some() {
            inst.title = name.clone();
        }
        inst.programs.retain(|p| p.exe != exe);
        inst.programs.insert(0, Program { exe, name, args: String::new(), workdir: None, how: "your choice".into() });
        self.dialog = Some(Dialog::WinPick { found: inst, choice: 0 });
    }

    /// Removing a game that isn't a UWP app: a Windows game set up here is taken out of the library (its prefix too, if
    /// asked); a launcher's game is uninstalled by its launcher.
    pub(super) fn remove_other_dialog(&mut self, ui: &mut egui::Ui, app: &App, delete_prefix: &mut bool) -> Outcome {
        let title = self.title_of(app);
        let Some(g) = app.other.as_ref() else { return Outcome::Close };
        if g.source != Source::Windows {
            ui.heading(format!("Uninstall {title}?"));
            ui.label(format!("{title} belongs to {}: it's uninstalled there, and leaves this library by itself once it is.", g.source.label()));
            ui.add_space(8.0);
            return ui.horizontal(|ui| {
                if let Some(cmd) = g.uninstall.clone() {
                    if ui.button(RichText::new(format!("Uninstall in {}", g.source.label())).bold()).clicked() {
                        if let Err(e) = crate::others::spawn_detached(&cmd) {
                            self.banner(Level::Warning, e);
                        }
                        return Outcome::Close;
                    }
                } else if let Some(cmd) = g.open_launcher.clone() {
                    if ui.button(RichText::new(format!("Open {}", g.source.label())).bold()).clicked() {
                        if let Err(e) = crate::others::spawn_detached(&cmd) {
                            self.banner(Level::Warning, e);
                        }
                        return Outcome::Close;
                    }
                }
                if ui.button("Hide it here instead").on_hover_text("Settings can show hidden games again").clicked() {
                    if !self.settings.hidden.contains(&app.id()) {
                        self.settings.hidden.push(app.id());
                        self.settings.save();
                    }
                    return Outcome::Close;
                }
                if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
            }).inner;
        }
        let Some(wg) = wingames::load(g.native_id()) else { return Outcome::Close };
        ui.heading(format!("Remove {title}?"));
        ui.label("Takes it out of the library, with its menu launcher and Steam shortcut.");
        let prefix_ok = wg.created_prefix && self.deletable_prefix(app, &wg.prefix);
        if prefix_ok {
            let size = self.sizes.get(&wg.prefix).map(util::human_size).unwrap_or_else(|| "counting…".into());
            super::check(ui, delete_prefix, format!("Also delete its Wine prefix, with what's installed in it and its saves ({size})"));
            ui.add(egui::Label::new(RichText::new(wg.prefix.display().to_string()).color(super::theme::dim(ui)).size(11.5)).truncate());
        } else {
            ui.dim(format!("Its prefix {} is left alone.", wg.prefix.display()));
        }
        if !wg.exe.starts_with(&wg.prefix) {
            ui.dim(format!("Its files in {} are left alone.", wg.install_dir().display()));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.is_running(app), egui::Button::new(RichText::new("Remove").color(super::theme::red(ui)))).clicked() {
                self.remove_windows_game(app, wg.clone(), *delete_prefix && prefix_ok);
                return Outcome::Close;
            }
            if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    fn remove_windows_game(&mut self, app: &App, g: WinGame, delete_prefix: bool) {
        let title = self.title_of(app);
        if self.steam_state(app) {
            if let Err(e) = crate::steam::remove(app) {
                self.banner(Level::Warning, format!("{title} is still in Steam: {e}"));
            }
        }
        crate::others::remove_launcher(&app.id());
        g.remove();
        // its disc's unpacked copy, unless another game uses that disc too
        for image in wingames::cd_images(&g) {
            crate::iso::forget_disc(&image);
        }
        self.state.renamed.remove(&app.name);
        self.state.save();
        self.settings.hidden.retain(|h| h != &app.id());
        if delete_prefix {
            let rt = self.rt.clone();
            let id = app.id();
            self.jobs.queue(format!("Deleting the prefix of {title}"), move |ctx| {
                ctx.step(format!("Deleting {}", g.prefix.display()));
                rt.kill_prefix(&g.prefix);
                std::fs::remove_dir_all(&g.prefix).map_err(|e| format!("couldn't delete {}: {e}", g.prefix.display()))?;
                let _ = std::fs::remove_file(paths::play_dir().join(format!("{id}.json")));
                Ok(format!("{title} is removed"))
            });
        }
        self.scan_others();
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
        let width = (ui.available_width() - 8.0).clamp(120.0, 260.0);

        // speed
        let preset = wingames::DOS_SPEEDS.iter().find(|p| p.1 == d.cycles.trim());
        let custom = flag(ui, custom_id) || (!d.cycles.trim().is_empty() && preset.is_none());
        let shown = if custom { "Custom".to_string() } else { preset.map(|p| p.0.to_string()).unwrap_or_else(|| "Automatic".into()) };
        ui.label("PC speed:").on_hover_text("How fast the emulated PC runs. Too fast and a game is unplayable; too slow and it stutters.");
        egui::ComboBox::from_id_salt(("dos-cycles", &id)).selected_text(shown).width(width).show_ui(ui, |ui| {
            if ui.selectable_label(!custom && d.cycles.trim().is_empty(), "Automatic")
                .on_hover_text("The PC the game was made for, from its program's date (the usual choice)").clicked() {
                d.cycles.clear();
                set_flag(ui, custom_id, false);
            }
            for (label, value, about) in wingames::DOS_SPEEDS {
                if ui.selectable_label(!custom && d.cycles.trim() == *value, *label).on_hover_text(*about).clicked() {
                    d.cycles = value.to_string();
                    set_flag(ui, custom_id, false);
                }
            }
            if ui.selectable_label(custom, "Custom…").on_hover_text("Type DOSBox's own cycles setting (\"fixed 3000\", \"auto 8000 limit 50000\", \"max\")").clicked() {
                set_flag(ui, custom_id, true);
            }
        });
        if custom {
            let r = ui.add(egui::TextEdit::singleline(&mut d.cycles).hint_text("fixed 3000").font(egui::TextStyle::Monospace).desired_width(width).roomy())
                .on_hover_text("DOSBox's cycles setting: \"fixed <n>\", \"auto <n> limit <n>\" or \"max\". Empty: automatic.");
            super::text_nav(ui, &r, &d.cycles);
        }
        ui.dim("Ctrl+F11 and Ctrl+F12 slow it down and speed it up while playing.");
        ui.add_space(4.0);

        // picture
        let known = wingames::DOS_SHADERS.iter().find(|s| s.0 == d.shader.trim());
        let other = flag(ui, other_id) || (!d.shader.trim().is_empty() && known.is_none());
        let shown = if other { "Other".to_string() } else { known.map(|s| s.1).unwrap_or(wingames::DOS_SHADERS[0].1).to_string() };
        ui.label("Picture:").on_hover_text("How the game's picture is drawn: like the CRT monitor it was made for, or with sharp pixels");
        egui::ComboBox::from_id_salt(("dos-shader", &id)).selected_text(shown).width(width).show_ui(ui, |ui| {
            for (i, (name, label, about)) in wingames::DOS_SHADERS.iter().enumerate() {
                let on = !other && (d.shader.trim() == *name || (i == 0 && d.shader.trim().is_empty()));
                if ui.selectable_label(on, *label).on_hover_text(*about).clicked() {
                    // the default is kept as none chosen, so a new default in wine-pogue reaches it
                    d.shader = if i == 0 { String::new() } else { name.to_string() };
                    set_flag(ui, other_id, false);
                }
            }
            if ui.selectable_label(other, "Other…").on_hover_text("Type the name of another of DOSBox-X's shaders (its glshaders folder)").clicked() {
                set_flag(ui, other_id, true);
            }
        });
        if other {
            let r = ui.add(egui::TextEdit::singleline(&mut d.shader).hint_text("crt-pi").font(egui::TextStyle::Monospace).desired_width(width).roomy())
                .on_hover_text("A DOSBox-X shader's name, without .glsl. Empty: the CRT monitor.");
            super::text_nav(ui, &r, &d.shader);
        }
        ui.add_space(4.0);

        // network play
        let join = flag(ui, join_id) || (!d.ipx.trim().is_empty() && d.ipx.trim() != "server");
        let shown = if join { "Join a game" } else if d.ipx.trim() == "server" { "Host a game" } else { "Off" };
        ui.label("Network play (IPX):").on_hover_text("For DOS games' network multiplayer (Doom, Warcraft II, Duke Nukem 3D ...): \
                                                         one player hosts, the others join them over the LAN or the internet");
        egui::ComboBox::from_id_salt(("dos-ipx", &id)).selected_text(shown).width(width).show_ui(ui, |ui| {
            if ui.selectable_label(shown == "Off", "Off").on_hover_text("No network play").clicked() {
                d.ipx.clear();
                set_flag(ui, join_id, false);
            }
            if ui.selectable_label(shown == "Host a game", "Host a game")
                .on_hover_text("The others join this computer (UDP port 213 must be open to them)").clicked() {
                d.ipx = "server".into();
                set_flag(ui, join_id, false);
            }
            if ui.selectable_label(join, "Join a game…").on_hover_text("Join the computer hosting the game, by its address").clicked() {
                if !join {
                    d.ipx.clear();
                }
                set_flag(ui, join_id, true);
            }
        });
        if join {
            let r = ui.add(egui::TextEdit::singleline(&mut d.ipx).hint_text("192.168.1.20 or host:port").font(egui::TextStyle::Monospace).desired_width(width).roomy())
                .on_hover_text("The host's name or IP address, and its port if it isn't 213 (host:port)");
            super::text_nav(ui, &r, &d.ipx);
        }
        ui.add_space(4.0);

        super::check(ui, &mut d.windowed, "Start in a window")
            .on_hover_text("Start the game in a window instead of full screen (Alt+Enter switches while playing)");
        super::check(ui, &mut d.system_frame, "Use DOSBox's own window")
            .on_hover_text("DOSBox-X's own window, with its menus, instead of Pogue's title bar");
        let mut vsync = !d.no_vsync;
        super::check(ui, &mut vsync, "Sync to the display")
            .on_hover_text("Show each frame in step with the display's refresh, without tearing (the game's speed stays the same)");
        d.no_vsync = !vsync;
        ui.add_space(4.0);
        let default = *d == wingames::DosSettings::default();
        if ui.add_enabled(!default, egui::Button::new("Reset to defaults")).on_hover_text("Automatic speed, the CRT monitor, full screen, no network play").clicked() {
            *d = wingames::DosSettings::default();
            for k in [custom_id, other_id, join_id] {
                set_flag(ui, k, false);
            }
        }
        if g.dos != before {
            let g = g.clone();
            if let Err(e) = g.save() {
                self.banner(Level::Error, e);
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
        // the boxes take what the labels leave, with room beside them for a button's + (another key), so they line up
        let font = egui::TextStyle::Body.resolve(ui.style());
        let labels = wingames::PAD_INPUTS.iter()
            .map(|(_, l, _)| ui.painter().layout_no_wrap(l.to_string(), font.clone(), egui::Color32::WHITE).size().x)
            .fold(0.0, f32::max);
        let width = (ui.available_width() - labels - 8.0 - 36.0).clamp(100.0, 200.0);
        egui::Grid::new(("pad-grid", &id)).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            for (input, label, set) in wingames::PAD_INPUTS {
                let default = wingames::pad_default(input, dos);
                let current = g.controls.get(*input).cloned().unwrap_or_else(|| default.to_string());
                let choices: Vec<(&str, &str)> = if *set {
                    // the mouse from a stick, in Windows 3.x games only
                    wingames::PAD_STICKS.iter().copied().filter(|(k, _)| *k != "mouse" || (!dos && *input != "dpad")).collect()
                } else {
                    wingames::PAD_KEYS.iter().copied().filter(|(k, _)| !dos || !k.ends_with("mouse")).collect()
                };
                let name = |k: &str| choices.iter().find(|c| c.0 == k).map(|c| c.1.to_string()).unwrap_or_else(|| k.to_string());
                ui.label(*label);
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
                                .show_ui(ui, |ui| {
                                    for (k, l) in &choices {
                                        // the first key's choices name the default; a further key is taken away by Nothing
                                        let text = if i == 0 && *k == default { format!("{l} (default)") } else { l.to_string() };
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
                                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                        for (k, l) in choices.iter().filter(|(k, _)| *k != "none" && !keys.iter().any(|x| x == k)) {
                                            if ui.button(*l).clicked() {
                                                add = Some(k.to_string());
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                })
                                .response
                                .on_hover_text("Another key this button presses at the same time");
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
            super::check(ui, &mut g.dos.keys_only, "Keys only, no joystick")
                .on_hover_text("The game sees no joystick, and every button and stick always acts as its keys. For games that \
                                read the joystick while played with the keyboard, where a button's key otherwise does nothing");
        }
        ui.dim(if dos && g.dos.keys_only {
            "The game sees no joystick: the controller acts only as these keys."
        } else if dos {
            "The game's own joystick support still sees the controller as a joystick."
        } else {
            "While the game reads the joystick itself, the controller is its joystick instead."
        });
        ui.dim("+ adds another key a button presses at the same time, such as Ctrl+Alt, or Enter and Alt for menus and play alike.");
        ui.dim("Press View and B together for the in-game menu: Resume or Quit Game (Create and Circle on PlayStation, − and A on Switch).");
        ui.add_space(4.0);
        if ui.add_enabled(!g.controls.is_empty(), egui::Button::new("Reset to defaults")).clicked() {
            g.controls.clear();
        }
        if g.controls != before || g.dos.keys_only != keys_only_before {
            let g = g.clone();
            if let Err(e) = g.save() {
                self.banner(Level::Error, e);
            }
        }
    }

    /// The options of a Windows game set up here: saved to its file as they change.
    pub(super) fn win_options_ui(&mut self, ui: &mut egui::Ui, app: &App, full: bool) {
        let Some(id) = self.win_editing(app) else { return };
        // the programs in its install folder, for choosing which one starts (read once)
        let exes = match &self.win_edit {
            // never a whole home folder or the root (a program run from there): too much to look through
            Some((_, g)) if full && g.install_dir().components().count() > 3 && g.install_dir() != crate::paths::home() => {
                let dir = g.install_dir();
                self.exe_lists.entry(dir.clone()).or_insert_with(|| util::find_exes(&dir, 4)).clone()
            }
            _ => Vec::new(),
        };
        let Some((_, g)) = self.win_edit.as_mut() else { return };
        let before = g.clone();
        let mut choose = false;
        let (mut choose_icon, mut reset_icon) = (false, false);
        let mangohud = util::have("mangohud");
        let gamemode = util::have("gamemoderun");
        super::check(ui, &mut g.dxvk_hud, "Show the frame rate (DXVK)");
        ui.add_enabled(mangohud || g.mangohud, super::Check(egui::Checkbox::new(&mut g.mangohud, "MangoHud overlay")))
            .on_disabled_hover_text("MangoHud isn't installed");
        ui.add_enabled(gamemode || g.gamemode, super::Check(egui::Checkbox::new(&mut g.gamemode, "GameMode")))
            .on_disabled_hover_text("GameMode (gamemoderun) isn't installed");
        if g.kind() == wingames::GameKind::Win3x {
            super::check(ui, &mut g.windowed, "Start in a window")
                .on_hover_text("Games start full screen: this starts it in a window instead. Its title bar's button switches either way.");
            let default = wingames::keep_size_default(&g.exe);
            let mut keep = g.keep_size.unwrap_or(default);
            if super::check(ui, &mut keep, "Keep its original size when enlarged")
                .on_hover_text("Scale the whole game up when its window is enlarged or full screen, instead of letting it \
                                maximise and draw in its top left corner (on by default for Chip's Challenge, JezzBall, \
                                Tetravex, TriPeaks and Tut's Tomb)")
                .changed()
            {
                g.keep_size = if keep == default { None } else { Some(keep) };
            }
            let label = |z: Option<f32>| z.map(|z| format!("{z}×")).unwrap_or_else(|| "Auto".to_string());
            ui.horizontal(|ui| {
                ui.label("Scale in full screen:").on_hover_text("How much bigger a game whose window can be resized is \
                    drawn in full screen: 2× fills the screen with a game drawn at half its size, twice as big. Auto is 1×.");
                egui::ComboBox::from_id_salt("win16-zoom").selected_text(label(g.zoom)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut g.zoom, None, "Auto");
                    for i in 1..=20 {
                        let z = i as f32 * 0.25;
                        ui.selectable_value(&mut g.zoom, Some(z), label(Some(z)));
                    }
                });
            });
        }
        if g.kind() != wingames::GameKind::Dos {
            super::pointer_choice(ui, &mut g.pointer);
        }
        if g.kind() == wingames::GameKind::Windows {
            let names = crate::knownapps_schema::WINVER;
            let label = |v: &Option<String>| v.as_deref().and_then(|v| names.iter().find(|(k, _)| *k == v)).map(|(_, l)| *l).unwrap_or("Automatic");
            ui.horizontal(|ui| {
                ui.label("Windows version:").on_hover_text("The Windows the game is told it runs on. Automatic is Windows 10;                     a game from the Windows 95 era that says it needs Windows 95 starts with Windows 95, \
                    which also gives it the 256-colour screen modes it asks for, its picture scaled to the screen.");
                egui::ComboBox::from_id_salt("winver").selected_text(label(&g.winver)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut g.winver, None, "Automatic");
                    for (k, l) in names {
                        ui.selectable_value(&mut g.winver, Some(k.to_string()), *l);
                    }
                });
            });
            ui.add(super::Check(egui::Checkbox::new(&mut g.colors256, "256-colour screen"))).on_hover_text("Shows the game on \
                a 256-colour palette display, as Windows 95 era games that draw through their own palette need: without \
                it their colours can be wrong and their pointer leaves marks. The game is shown full screen, scaled \
                up as a whole as Windows 3.x games are.");
        }
        if full {
            Self::runner_choice(ui, &mut g.runner);
            // the program to start, from those in its install folder (a launcher, the game, a tool beside it); the game
            // keeps its name and icon
            let dir = g.install_dir();
            let shown = g.exe.strip_prefix(&dir).map(|r| r.to_string_lossy().replace('/', "\\")).unwrap_or_else(|_| g.exe.display().to_string());
            ui.horizontal(|ui| {
                ui.label("Program to start:");
                if exes.len() > 1 {
                    let mut pick: Option<String> = None;
                    egui::ComboBox::from_id_salt(("win-exe", &id)).selected_text(&shown).width((ui.available_width() - 24.0).clamp(80.0, 240.0)).show_ui(ui, |ui| {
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
                    ui.add(egui::Label::new(RichText::new(&shown).monospace().size(11.5)).truncate()).on_hover_text(g.exe.display().to_string());
                }
            });
            if ui.button("Choose another program…").on_hover_text("Any program, anywhere: the game takes that program's icon").clicked() {
                choose = true;
            }
            ui.horizontal(|ui| {
                if ui.button("Choose icon…").on_hover_text("A picture of your own (PNG, JPEG, ICO or BMP) as the game's icon").clicked() {
                    choose_icon = true;
                }
                if g.icon_from == Some(crate::knownapps::IconFrom::User) && ui.button("Default icon")
                    .on_hover_text("The game's own icon again").clicked() {
                    reset_icon = true;
                }
            });
            ui.add_space(4.0);
            ui.label("Arguments:");
            let r = ui.add(egui::TextEdit::singleline(&mut g.args).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy());
            super::text_nav(ui, &r, &g.args);
            ui.label("Environment variables (NAME=value, one per line):");
            let r = ui.add(egui::TextEdit::multiline(&mut g.env).desired_rows(2).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy());
            super::text_nav(ui, &r, &g.env);
        }
        // a DOS or Windows 3.x game's CD, as an image
        let mut choose_cd = false;
        if full && matches!(g.kind(), wingames::GameKind::Dos | wingames::GameKind::Win3x) {
            ui.add_space(4.0);
            let images = wingames::cd_images(g);
            let names: Vec<String> = images.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().to_string()).collect();
            ui.horizontal(|ui| {
                ui.label("CD image:");
                let text = if names.is_empty() { "None".to_string() } else { names.join(", ") };
                let auto = g.cd_image.trim().is_empty() && !names.is_empty();
                ui.add(egui::Label::new(RichText::new(if auto { format!("{text} (found beside the game)") } else { text }).size(11.5)).truncate())
                    .on_hover_text(images.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"));
            });
            ui.horizontal(|ui| {
                if ui.button("Choose…").on_hover_text("The game's CD as a .cue (with its .bin or .wav tracks) or .iso image; \
                                                         choose one per disc for a game on several (Ctrl+F4 changes disc in DOS games)").clicked() {
                    choose_cd = true;
                }
                if ui.add_enabled(!g.cd_image.trim().is_empty(), egui::Button::new("Automatic"))
                    .on_hover_text("Use the .cue or .iso images in the game's folder, if there are any").clicked() {
                    g.cd_image.clear();
                }
            });
            ui.dim(if g.kind() == wingames::GameKind::Dos {
                "DOS games find it as drive D:, with its CD music."
            } else {
                "Windows 3.x games play its CD music."
            });
        }
        let changed = *g != before;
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
                self.banner(Level::Error, e);
            }
            self.win_edit = None;
            self.ctx.forget_all_images();
            self.scan_others();
            return;
        }
        if changed {
            if let Err(e) = g.save() {
                self.banner(Level::Error, e);
            }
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
