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
        return p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Game".into());
    }
    words.join(" ")
}

/// A new game's prefix: the shared one for a Windows 3.x or DOS program, else one of its own under ~/Games.
fn new_prefix_for(title: &str, exe: &Path) -> String {
    if crate::peicon::kind(exe).is_retro() {
        return paths::retro_prefix().to_string_lossy().to_string();
    }
    paths::games_dir().join(util::slug(title)).to_string_lossy().to_string()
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
            _ => wingames::title_from_exe(&path),
        };
        let prefix = in_prefix.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| new_prefix_for(&title, &path));
        self.dialog = Some(Dialog::AddWindows(WinForm { path: path.clone(), kind, title, prefix, programs: vec![path], choice: 0,
                                                        runner: Runner::WinePogue, launcher: self.settings.install_launcher, in_prefix }));
    }

    /// Offer a folder a Windows game is installed in.
    pub(super) fn open_windows_folder(&mut self, dir: PathBuf) -> bool {
        let programs = wingames::programs_in(&dir);
        if programs.is_empty() {
            return false;
        }
        let in_prefix = wingames::prefix_of(&dir);
        let title = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| wingames::title_from_exe(&programs[0]));
        let prefix = in_prefix.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| new_prefix_for(&title, &programs[0]));
        self.dialog = Some(Dialog::AddWindows(WinForm { path: dir, kind: WinKind::Folder, title, prefix, programs, choice: 0,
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
                f.title = if f.kind == WinKind::Installer { title_from_installer(&f.path) } else { wingames::title_from_exe(&f.path) };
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
            if before != f.choice && f.in_prefix.is_none() {
                if let Some(exe) = f.programs.get(f.choice) {
                    f.prefix = new_prefix_for(&f.title, exe);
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
            None => {
                ui.horizontal(|ui| {
                    ui.label("Prefix");
                    let r = ui.add(egui::TextEdit::singleline(&mut f.prefix).desired_width(360.0).roomy());
                    super::text_nav(ui, &r, &f.prefix);
                });
                if is_retro_prefix(Path::new(f.prefix.trim())) {
                    ui.dim("The prefix Windows 3.x and DOS games share (one C: drive, as they were made for).");
                } else if Path::new(f.prefix.trim()).join("system.reg").exists() {
                    ui.colored_label(super::theme::warn(ui), "That prefix exists already: the game is set up in it as it is.");
                } else {
                    ui.dim("A Wine prefix of its own (its C: drive and settings), made now.");
                }
            }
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
            if ui.add_enabled(can && !f.title.trim().is_empty(), egui::Button::new(RichText::new(go).bold())).clicked() {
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
        let created = f.in_prefix.is_none() && !prefix.join("system.reg").exists() && !is_retro_prefix(&prefix);
        match f.kind {
            WinKind::Installer => {
                let (runner, launcher, installer) = (f.runner, f.launcher, f.path.clone());
                self.jobs.queue(format!("Installing {title}"), move |ctx| {
                    let programs = wingames::run_installer(ctx, &rt, &installer, &prefix, runner)?;
                    let n = programs.len();
                    ctx.ui(crate::jobs::UiEvent::WinInstalled(WinInstalled { title, prefix, programs, runner, launcher, created }));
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
                if ui.button(RichText::new("Add it").bold()).clicked() {
                    let g = WinGame { id: wingames::new_id(&inst.title), title: inst.title.trim().to_string(), exe: p.exe.clone(), args: p.args.clone(),
                                      workdir: p.workdir.clone(), prefix: inst.prefix.clone(), created_prefix: inst.created, runner: inst.runner, ..Default::default() };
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
        let name = wingames::title_from_exe(&exe);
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

    /// The options of a Windows game set up here: saved to its file as they change.
    pub(super) fn win_options_ui(&mut self, ui: &mut egui::Ui, app: &App, full: bool) {
        let Some(id) = app.other.as_ref().map(|g| g.native_id().to_string()) else { return };
        if self.win_edit.as_ref().map(|(i, _)| i != &id).unwrap_or(true) {
            self.win_edit = wingames::load(&id).map(|g| (id.clone(), g));
        }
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
        let mangohud = util::have("mangohud");
        let gamemode = util::have("gamemoderun");
        super::check(ui, &mut g.dxvk_hud, "Show the frame rate (DXVK)");
        ui.add_enabled(mangohud || g.mangohud, super::Check(egui::Checkbox::new(&mut g.mangohud, "MangoHud overlay")))
            .on_disabled_hover_text("MangoHud isn't installed");
        ui.add_enabled(gamemode || g.gamemode, super::Check(egui::Checkbox::new(&mut g.gamemode, "GameMode")))
            .on_disabled_hover_text("GameMode (gamemoderun) isn't installed");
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
            ui.add_space(4.0);
            ui.label("Arguments:");
            let r = ui.add(egui::TextEdit::singleline(&mut g.args).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy());
            super::text_nav(ui, &r, &g.args);
            ui.label("Environment variables (NAME=value, one per line):");
            let r = ui.add(egui::TextEdit::multiline(&mut g.env).desired_rows(2).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).roomy());
            super::text_nav(ui, &r, &g.env);
        }
        let changed = *g != before;
        let g = g.clone();
        if choose {
            self.pick(Pick::WinChangeExe(id.clone()));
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
