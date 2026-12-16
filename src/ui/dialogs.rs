//! Dialogs: installing, ISO steps, uninstalling, versions, settings, self-install and self-update.
use super::Dim;
use super::Roomy;
use super::fonts::Weight;
use super::{Gui, Level, Pick};
use crate::apps::App;
use crate::install::{self, Found, PackageInfo, SameName};
use crate::iso;
use crate::{paths, selfinstall, util};
use eframe::egui::{self, RichText};
use std::path::{Path, PathBuf};

pub enum Dialog {
    Install { path: PathBuf, is_file: bool, info: Result<PackageInfo, String>, existing: Vec<App>, same: SameName, launcher: bool },
    Found { items: Vec<(Found, bool)>, launcher: bool },
    IsoChoose { insp: iso::Inspection, choice: usize, prefix: String, title: String, launcher: bool },
    IsoPick { installed: iso::Installed, choice: usize },
    Uninstall { app: App, saves: bool, prefix: Option<(PathBuf, bool)>, delete_prefix: bool },
    RemoveVersion { app: App, slot: String, saves: bool },
    /// "Submit the last log to the developer": for a run that went wrong without a crash notice, with what the player
    /// says happened.
    SubmitLog { app: App, log: PathBuf, note: String },
    /// Export as standalone: what to include, before choosing the folder.
    Export { app: App, saves: bool, block_net: bool },
    /// Export to .appx: whether to carry its frameworks (found when the dialog opened), before choosing the file.
    ExportAppx { app: App, frameworks: bool, extras: Vec<(String, u64)> },
    /// Everything that can be done with a game, for the keyboard and controllers (see game_menu.rs).
    GameMenu { app: App },
    AddVersionChoice,
    Rename { name: String, text: String },
    /// `section`: the one shown (SECTIONS).
    Settings { custom: String, use_custom: bool, section: usize },
    /// Pogue's first start, once it has installed itself: what to show and how to run (welcome.rs).
    Welcome(Box<super::welcome::WelcomeForm>),
    SelfUpdate(crate::github::Release),
    ConfirmRemoveSelf,
    /// A game that would show web pages, offered the runner with Wine Gecko (once: it's remembered as asked).
    GeckoOffer { apps: Vec<App> },
    /// File types a newly added app (version) also opens: which to hand over to it.
    FileTypes { conflicts: Vec<(crate::assoc::Conflict, bool)> },
    /// A Windows game to add: from its installer, its program or its folder (windows.rs).
    AddWindows(super::windows::WinForm),
    /// Which of what a Windows installer installed is the game.
    WinPick { found: crate::wingames::Installed, choice: usize },
    /// Several Windows games' programs and folders dropped at once: each added as its own game (windows.rs).
    AddMany { rows: Vec<super::windows::ManyRow>, launcher: bool },
    /// A .pogue bundle's games, to add: each ticked or not, with the name it gets.
    ImportBundle { path: PathBuf, manifest: crate::bundle::Manifest, rows: Vec<(bool, String)>, launcher: bool },
    /// Removing a game that isn't a UWP app: a Windows game set up here, or a launcher's game.
    RemoveOther { app: App, delete_prefix: bool },
}

pub fn iso_choose(insp: iso::Inspection) -> Dialog {
    let title = insp.label.replace('_', " ");
    // the shared prefix a Windows game goes in (the retro one for a Windows 3.x or DOS installer), as for one added
    // from its program
    let prefix = insp.installers.first().map(|e| super::windows::new_prefix_for(&title, e))
        .unwrap_or_else(|| paths::default_prefix().to_string_lossy().to_string());
    Dialog::IsoChoose { insp, choice: 0, prefix, title, launcher: true }
}

pub fn export_appx(app: &App) -> Dialog {
    let extras: Vec<(String, u64)> = crate::appx::frameworks_of(app).iter().map(|x| (x.label(), x.size())).collect();
    Dialog::ExportAppx { app: app.clone(), frameworks: !extras.is_empty(), extras }
}

pub fn uninstall(gui: &Gui, app: &App) -> Dialog {
    if !app.is_uwp() {
        return Dialog::RemoveOther { app: app.clone(), delete_prefix: false };
    }
    // the game's own prefix: one the GUI made for an ISO install, or the Lutris-style one its files are in
    let created = gui.state.created_prefixes.get(&app.name).cloned();
    let prefix = created.clone().map(|p| (p, true)).or_else(|| app.source_prefix().map(|p| (p, false)))
        .filter(|(p, _)| gui.deletable_prefix(app, p));
    Dialog::Uninstall { app: app.clone(), saves: false, prefix, delete_prefix: false }
}

pub(super) enum Outcome {
    Keep,
    Close,
}

/// The settings window's sections: icon and name.
pub const SECTIONS: [(&str, &str); 6] = [
    ("⚙", "General"),
    ("🎮", "Xbox Live"),
    ("🍷", "Runner"),
    ("⟳", "Updates"),
    ("🔗", "Files and links"),
    ("ℹ", "About"),
];

fn modal(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut egui::Ui) -> Outcome) -> bool {
    let mut close = false;
    // closed by its buttons or Escape (not by a click beside it: that loses what was typed)
    egui::Modal::new(egui::Id::new(id)).show(ctx, |ui| {
        egui::Frame::default().inner_margin(egui::Margin::symmetric(14, 12)).show(ui, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 8.0;
            if let Outcome::Close = add(ui) {
                close = true;
            }
        });
    });
    close || ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

impl Gui {
    /// The slot and data folder to set a package up with, given the versions of it set up already: nothing special for a
    /// new app or for the first version's replacement, the version's own for a new version.
    pub(super) fn plan_setup(&self, existing: &[App], name: &str, version: &str, same: Option<SameName>) -> (Option<String>, Option<PathBuf>) {
        let target = |a: &App| (a.home.as_ref().and(a.slot.clone()), a.home.clone());
        if existing.is_empty() {
            return (None, None);
        }
        match same.unwrap_or(SameName::AddVersion) {
            SameName::Replace(i) => existing.get(i).map(target).unwrap_or((None, None)),
            SameName::AddVersion => {
                let id = format!("{name}@{}", install::slot_for(version));
                match existing.iter().find(|a| a.id() == id) {
                    Some(a) => target(a),
                    None => install::new_version(name, version),
                }
            }
        }
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialog.take() else { return };
        let close = match &mut d {
            Dialog::Install { path, is_file, info, existing, same, launcher } => {
                let (path, is_file) = (path.clone(), *is_file);
                modal(ctx, "install", 480.0, |ui| self.install_dialog(ui, &path, is_file, info, existing, same, launcher))
            }
            Dialog::Found { items, launcher } => modal(ctx, "found", 560.0, |ui| self.found_dialog(ui, items, launcher)),
            Dialog::AddMany { rows, launcher } => modal(ctx, "addmany", 620.0, |ui| self.add_many_dialog(ui, rows, launcher)),
            Dialog::ImportBundle { path, manifest, rows, launcher } =>
                modal(ctx, "importbundle", 620.0, |ui| self.import_bundle_dialog(ui, path, manifest, rows, launcher)),
            Dialog::IsoChoose { insp, choice, prefix, title, launcher } => {
                let insp = insp.clone();
                let close = modal(ctx, "iso", 520.0, |ui| self.iso_choose_dialog(ui, &insp, choice, prefix, title, launcher));
                if close && self.dialog.is_none() && !self.iso_job_started {
                    // cancelled: let go of the disc
                    iso::unmount(&insp.mount);
                    self.forget_mount(&insp.mount);
                }
                self.iso_job_started = false;
                close
            }
            Dialog::IsoPick { installed, choice } => {
                let inst = installed.clone();
                modal(ctx, "isopick", 520.0, |ui| self.iso_pick_dialog(ui, &inst, choice))
            }
            Dialog::Uninstall { app, saves, prefix, delete_prefix } => {
                let app = app.clone();
                let prefix = prefix.clone();
                modal(ctx, "uninstall", 500.0, |ui| self.uninstall_dialog(ui, &app, saves, prefix, delete_prefix))
            }
            Dialog::RemoveVersion { app, slot, saves } => {
                let (app, slot) = (app.clone(), slot.clone());
                modal(ctx, "rmver", 440.0, |ui| {
                    ui.heading(format!("Remove version {slot}?"));
                    ui.label(format!("This removes the copy of {} {slot} that wine-pogue unpacked, if there is one. A folder you set it up from is left alone.", self.title_of(&app)));
                    super::check(ui, saves, format!("Also delete the saves and settings of version {slot}"));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Remove").color(super::theme::red(ui))).clicked() {
                            self.remove_version(&app, slot.clone(), *saves);
                            return Outcome::Close;
                        }
                        if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
                    }).inner
                })
            }
            Dialog::SubmitLog { app, log, note } => {
                let (app, log) = (app.clone(), log.clone());
                modal(ctx, "submitlog", 480.0, |ui| {
                    ui.heading(format!("Send the last log of {}?", self.title_of(&app)));
                    ui.label("For a game that went wrong without an error: it stopped, froze, showed nothing or misbehaved. \
                              Pogue's developer gets the log of its last run with the versions of Pogue, wine-pogue and the game, \
                              and what the computer has (system, graphics, desktop). Your user name is taken out.");
                    ui.add_space(4.0);
                    ui.label("What happened? (optional)");
                    ui.add(egui::TextEdit::multiline(note).desired_rows(4).desired_width(f32::INFINITY)
                        .hint_text("e.g. a black screen after the intro; it closes when I press Continue"));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Send").clicked() {
                            let wine = self.rt.wine_version().unwrap_or_else(|| "?".into());
                            crate::crash_report::submit_with(&app, &wine, &log, crate::crash_report::Kind::Log, note);
                            self.banner(Level::Info, "Thanks: the log has been sent.");
                            return Outcome::Close;
                        }
                        if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
                    }).inner
                })
            }
            Dialog::Export { app, saves, block_net } => {
                let app = app.clone();
                modal(ctx, "export", 480.0, |ui| {
                    let title = match &app.slot { Some(_) => format!("{} {}", self.title_of(&app), app.version.as_deref().unwrap_or("")), None => self.title_of(&app) };
                    ui.heading(format!("Export {}", title.trim()));
                    ui.label("Copies the game, Wine and everything they need into a folder of their own, to play without Pogue \
                              or move to another computer. A folder named after the game is made where you choose.");
                    ui.add_space(6.0);
                    super::check(ui, saves, "Include its saves and settings")
                        .on_hover_text("The app's data folder (LocalState and the rest). Without it the copy starts as if new.");
                    super::check(ui, block_net, "Block all network access")
                        .on_hover_text("Nothing beyond the computer is reachable: no internet, no LAN games. BLOCK_NET in game.conf changes it later.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Choose a folder and export…").clicked() {
                            self.pick(Pick::ExportFolder { id: app.id(), saves: *saves, block_net: *block_net });
                            return Outcome::Close;
                        }
                        if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
                    }).inner
                })
            }
            Dialog::GameMenu { app } => {
                // the app as the library has it now (an option or launcher changed since the menu opened)
                let app = self.apps.iter().find(|a| a.id() == app.id()).cloned().unwrap_or_else(|| app.clone());
                let max_h = ctx.screen_rect().height() * 0.7;
                modal(ctx, "gamemenu", 380.0, |ui| {
                    ui.heading(self.title_of(&app));
                    if let Some(v) = self.version_label(&app) {
                        ui.dim(format!("Version {v}"));
                    }
                    let done = egui::ScrollArea::vertical().drag_to_scroll(false).max_height(max_h).auto_shrink([false, true]).show(ui, |ui| super::in_view(ui, |ui| {
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| self.game_actions(ui, &app, false)).inner
                    })).inner;
                    ui.add_space(4.0);
                    ui.dim("Arrows or a controller to move, Enter or A to choose, Escape or B to close.");
                    if done || ui.button("Close").clicked() { Outcome::Close } else { Outcome::Keep }
                })
            }
            Dialog::ExportAppx { app, frameworks, extras } => {
                let app = app.clone();
                let extras = extras.clone();
                modal(ctx, "exportappx", 480.0, |ui| {
                    let title = match &app.slot { Some(_) => format!("{} {}", self.title_of(&app), app.version.as_deref().unwrap_or("")), None => self.title_of(&app) };
                    ui.heading(format!("Export {} to .appx", title.trim()));
                    ui.label("Packs the game's package folder into one package file again, to keep or install on another computer. \
                              Pogue and wine-pogue install it as it is. It isn't signed: Windows only installs it once you sign it yourself.");
                    ui.add_space(6.0);
                    if extras.is_empty() {
                        ui.dim("It uses no framework packages (VCLibs, .NET Native, WinUI) that wine-pogue has.");
                    } else {
                        let size: u64 = extras.iter().map(|(_, s)| s).sum();
                        super::check(ui, frameworks, format!("Include the frameworks it uses ({})", util::human_size(size)))
                            .on_hover_text("Put inside the package, in its redist folder, where wine-pogue takes them from on install: \
                                            it then sets the game up with no downloads. Windows ignores the folder.");
                        ui.indent("fw", |ui| {
                            for (name, _) in &extras {
                                ui.dim(name);
                            }
                        });
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Choose where to save it…").clicked() {
                            self.pick(Pick::ExportAppx { id: app.id(), frameworks: *frameworks, file_name: crate::appx::file_name(&app) });
                            return Outcome::Close;
                        }
                        if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
                    }).inner
                })
            }
            Dialog::FileTypes { conflicts } => modal(ctx, "filetypes", 500.0, |ui| self.file_types_dialog(ui, conflicts)),
            Dialog::AddWindows(form) => modal(ctx, "addwindows", 520.0, |ui| self.add_windows_dialog(ui, form)),
            Dialog::WinPick { found, choice } => modal(ctx, "winpick", 540.0, |ui| self.win_pick_dialog(ui, found, choice)),
            Dialog::RemoveOther { app, delete_prefix } => {
                let app = app.clone();
                modal(ctx, "removeother", 500.0, |ui| self.remove_other_dialog(ui, &app, delete_prefix))
            }
            Dialog::AddVersionChoice => {
                modal(ctx, "addver", 420.0, |ui| {
                    ui.heading("Add a version");
                    ui.label("Choose another version of this app. It is kept beside the others, with saves, settings and logs of its own.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("A package file…").clicked() {
                            self.pick(Pick::AddVersionFile);
                            return Outcome::Close;
                        }
                        if ui.button("A package folder…").clicked() {
                            self.pick(Pick::AddVersionFolder);
                            return Outcome::Close;
                        }
                        if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
                    }).inner
                })
            }
            Dialog::Rename { name, text } => {
                let name = name.clone();
                modal(ctx, "rename", 380.0, |ui| {
                    ui.heading("Rename");
                    let r = ui.text_edit_singleline(text);
                    super::text_nav(ui, &r, text);
                    // the field to start with; the arrows can leave it for the buttons
                    if ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                    ui.dim("Only the name shown here changes.");
                    ui.horizontal(|ui| {
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui.button("Save").clicked() || enter {
                            let t = text.trim().to_string();
                            if t.is_empty() { self.state.renamed.remove(&name); } else { self.state.renamed.insert(name.clone(), t); }
                            self.state.save();
                            return Outcome::Close;
                        }
                        if ui.button("Use the app's own name").clicked() {
                            self.state.renamed.remove(&name);
                            self.state.save();
                            return Outcome::Close;
                        }
                        if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
                    }).inner
                })
            }
            Dialog::Settings { custom, use_custom, section } => {
                let close = modal(ctx, "settings", 760.0, |ui| self.settings_dialog(ui, custom, use_custom, section));
                // Escape: what was ticked is kept (a runtime folder typed in only takes with Done)
                if close {
                    self.settings.save();
                }
                close
            }
            Dialog::Welcome(form) => modal(ctx, "welcome", 600.0, |ui| self.welcome_dialog(ui, form)),
            Dialog::SelfUpdate(rel) => {
                let rel = rel.clone();
                modal(ctx, "selfupdate", 480.0, |ui| {
                    ui.heading(format!("Pogue {} is available", rel.tag_name.trim_start_matches('v')));
                    ui.label(format!("You have {}.", selfinstall::VERSION));
                    if let Some(body) = rel.body.as_ref().filter(|b| !b.trim().is_empty()) {
                        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(220.0).show(ui, |ui| super::in_view(ui, |ui| {
                            ui.add(egui::Label::new(body.as_str()).wrap());
                        }));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Update and restart").bold()).clicked() {
                            self.update_self(rel.clone());
                            return Outcome::Close;
                        }
                        if ui.button("Not now").clicked() {
                            return Outcome::Close;
                        }
                        if ui.button("Skip this version").clicked() {
                            self.settings.skipped_self_version = Some(rel.tag_name.clone());
                            self.settings.save();
                            return Outcome::Close;
                        }
                        Outcome::Keep
                    }).inner
                })
            }
            Dialog::GeckoOffer { apps } => {
                let apps = apps.clone();
                modal(ctx, "gecko", 480.0, |ui| {
                    let titles: Vec<String> = apps.iter().map(|a| self.title_of(a)).collect();
                    let (title, one) = (crate::util::and_list(&titles), apps.len() == 1);
                    let have = crate::runtime::RunnerKind::Gecko.installed();
                    ui.heading(format!("Web views for {title}?"));
                    ui.label(format!("{title} {} web pages inside the game (ads, news, sign-in or help pages). The standard runner \
                                      leaves them empty; the runner with Wine Gecko shows them{}.", if one { "shows" } else { "show" },
                                     if have { "" } else { ". It is a download of its own, about 210 MB more" }));
                    ui.dim(if one { "This can be changed later in the game's Options (Runner)." } else { "This can be changed later in each game's Options (Runner)." });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let yes = match (have, one) {
                            (true, true) => "Use it for this game",
                            (true, false) => "Use it for these games",
                            (false, true) => "Download it and use it for this game",
                            (false, false) => "Download it and use it for these games",
                        };
                        if ui.button(RichText::new(yes).strong()).clicked() {
                            for app in &apps {
                                self.use_runner(app, crate::runtime::RunnerKind::Gecko);
                            }
                            return Outcome::Close;
                        }
                        if ui.button("No thanks").clicked() { Outcome::Close } else { Outcome::Keep }
                    }).inner
                })
            }
            Dialog::ConfirmRemoveSelf => modal(ctx, "rmself", 440.0, |ui| {
                ui.heading("Remove Pogue from this computer?");
                ui.label("This removes its menu entry, file associations and its copy in ~/.local/share/pogue/bin. \
                          Your games, their saves and wine-pogue stay; launchers made for games keep needing it, so remove those first if you won't reinstall. \
                          Starting Pogue again installs it again.");
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Remove").color(super::theme::red(ui))).clicked() {
                        match selfinstall::uninstall() {
                            Ok(()) => self.banner(Level::Info, "Pogue is no longer in the menu. This window keeps running until you close it."),
                            Err(e) => self.banner(Level::Error, e),
                        }
                        return Outcome::Close;
                    }
                    if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
                }).inner
            }),
        };
        if !close && self.dialog.is_none() {
            self.dialog = Some(d);
        }
        // the next question waiting
        if self.dialog.is_none() {
            self.dialog = self.asks.pop_front();
        }
    }

    fn forget_mount(&mut self, m: &iso::Mount) {
        let r = m.record();
        self.state.mounts.retain(|x| x != &r);
        self.state.save();
    }

    #[allow(clippy::too_many_arguments)]
    fn install_dialog(&mut self, ui: &mut egui::Ui, path: &PathBuf, is_file: bool, info: &Result<PackageInfo, String>, existing: &[App],
                      same: &mut SameName, launcher: &mut bool) -> Outcome {
        ui.heading("Install");
        let info = match info {
            Ok(i) => i.clone(),
            Err(e) => {
                ui.colored_label(super::theme::red(ui), e);
                return if ui.button("Close").clicked() { Outcome::Close } else { Outcome::Keep };
            }
        };
        ui.label(RichText::new(&info.display_name).size(18.0).title());
        ui.label(format!("{} {}", info.name, info.version));
        ui.add(egui::Label::new(RichText::new(path.display().to_string()).color(super::theme::dim(ui))).truncate());
        if is_file {
            ui.dim("The package is unpacked once into wine-pogue's packages folder; the file itself isn't changed.");
        } else {
            ui.dim("The folder is used where it is, only linked into the prefix, never changed: keep it there.");
        }
        let slot = install::slot_for(&info.version);
        if let Some(first) = existing.first() {
            ui.add_space(6.0);
            let ver = |a: &App| a.version.clone().unwrap_or_else(|| "?".into());
            let has_slot = existing.iter().any(|a| a.id() == format!("{}@{slot}", info.name));
            ui.label(if existing.len() == 1 { format!("{} is set up already (version {}).", self.title_of(first), ver(first)) }
                     else { format!("{} is set up already, in {} versions.", self.title_of(first), existing.len()) });
            for (i, a) in existing.iter().enumerate() {
                ui.radio_value(same, SameName::Replace(i), format!("Update {} to this one, keeping its saves", ver(a)));
            }
            ui.radio_value(same, SameName::AddVersion, if has_slot { format!("Set up version {slot} again from this") }
                                                       else { format!("Add it as a new version, {slot}, ready beside the others: its own prefix, saves, settings and logs") });
            if *same == SameName::AddVersion && !has_slot {
                ui.dim("A new version is set up once, now, in a prefix of its own (a few hundred MB), so it starts without any setup.");
            }
        }
        if existing.is_empty() || matches!(*same, SameName::Replace(i) if existing.get(i).map(|a| a.home.is_none()).unwrap_or(true)) {
            super::check(ui, launcher, "Add a launcher to the applications menu and the desktop");
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Install").bold()).clicked() {
                let (slot, home) = self.plan_setup(existing, &info.name, &info.version, Some(*same));
                self.settings.install_launcher = *launcher;
                self.settings.save();
                let id = self.queue_setup(path.clone(), info.name.clone(), slot, home, *launcher, None);
                self.install_banner(id, &info.display_name, &info.version);
                return Outcome::Close;
            }
            if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    fn found_dialog(&mut self, ui: &mut egui::Ui, items: &mut [(Found, bool)], launcher: &mut bool) -> Outcome {
        ui.heading("Games found on this PC");
        ui.label("These aren't set up yet. Their files stay where they are and are only linked.");
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(320.0).show(ui, |ui| super::in_view(ui, |ui| {
            for (f, on) in items.iter_mut() {
                let other = self.apps.iter().find(|a| a.name == f.info.name).map(|a| self.title_of(a));
                let label = match &other {
                    Some(t) => format!("{} {} — another version of {t}", f.info.display_name, f.info.version),
                    None => format!("{} {}", f.info.display_name, f.info.version),
                };
                super::check(ui, on, label);
                ui.add(egui::Label::new(RichText::new(f.dir.display().to_string()).color(super::theme::dim(ui)).size(11.5)).truncate());
            }
        }));
        ui.dim("Another version of an app set up is added beside it, ready to play, with its own saves.");
        super::check(ui, launcher, "Add launchers to the applications menu and the desktop");
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let n = items.iter().filter(|(_, on)| *on).count();
            if ui.add_enabled(n > 0, egui::Button::new(RichText::new(format!("Add {n}")).bold())).clicked() {
                let mut seen = std::collections::HashSet::new();
                for (f, on) in items.iter() {
                    if !*on {
                        continue;
                    }
                    let mut existing: Vec<App> = self.apps.iter().filter(|a| a.name == f.info.name).cloned().collect();
                    if !seen.insert(f.info.name.clone()) && existing.is_empty() {
                        existing.push(App { name: f.info.name.clone(), ..Default::default() }); // the one queued just before it
                    }
                    let (slot, home) = self.plan_setup(&existing, &f.info.name, &f.info.version, Some(SameName::AddVersion));
                    let id = self.queue_setup(f.dir.clone(), f.info.name.clone(), slot, home, *launcher, None);
                    self.install_banner(id, &f.info.display_name, &f.info.version);
                }
                return Outcome::Close;
            }
            if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    #[allow(clippy::too_many_arguments)]
    fn iso_choose_dialog(&mut self, ui: &mut egui::Ui, insp: &iso::Inspection, choice: &mut usize, prefix: &mut String, title: &mut String,
                         launcher: &mut bool) -> Outcome {
        ui.heading(format!("Install from {}", insp.mount.iso.file_name().unwrap_or_default().to_string_lossy()));
        if !insp.packages.is_empty() || !insp.folders.is_empty() {
            ui.label("The disc holds a UWP package:");
            for (p, info) in &insp.packages {
                if ui.button(format!("Install {} {} (package file)", info.display_name, info.version)).clicked() {
                    self.iso_install_package(insp, p.clone(), info.clone(), false, *launcher);
                    return Outcome::Close;
                }
            }
            for (d, info) in &insp.folders {
                if ui.button(format!("Copy {} {} to ~/Games/Pogue and install it", info.display_name, info.version)).clicked() {
                    self.iso_install_package(insp, d.clone(), info.clone(), true, *launcher);
                    return Outcome::Close;
                }
            }
            ui.separator();
        }
        if !insp.installers.is_empty() {
            ui.label("Run its installer, then set up what it installs:");
            let was = *choice;
            egui::ComboBox::from_id_salt("exe").width(440.0)
                .selected_text(insp.installers.get(*choice).and_then(|p| p.strip_prefix(&insp.mount.dir).ok()).map(|p| p.display().to_string()).unwrap_or_default())
                .show_ui(ui, |ui| {
                    for (i, p) in insp.installers.iter().enumerate() {
                        ui.selectable_value(choice, i, p.strip_prefix(&insp.mount.dir).unwrap_or(p).display().to_string());
                    }
                });
            // another installer: the shared prefix for its kind, chosen behind the scenes
            if *choice != was {
                if let Some(e) = insp.installers.get(*choice) {
                    *prefix = super::windows::new_prefix_for(title, e);
                }
            }
            ui.horizontal(|ui| {
                ui.label("Game");
                let r = ui.text_edit_singleline(title);
                super::text_nav(ui, &r, title);
            });
            super::check(ui, launcher, "Add a launcher to the applications menu and the desktop");
            ui.dim("The installer opens in its own window. Install to its suggested folder; the game is found afterwards.");
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if !insp.installers.is_empty() && ui.button(RichText::new("Run the installer").bold()).clicked() {
                let exe = insp.installers[*choice].clone();
                let rt = self.rt.clone();
                let i2 = insp.clone();
                let p = PathBuf::from(prefix.trim());
                let t = title.clone();
                let l = *launcher;
                self.iso_job_started = true;
                self.jobs.queue(format!("Installing {t} from its disc"), move |ctx| iso::run_installer(ctx, &rt, &i2, &exe, &p, &t, l));
                if !paths::is_shared_prefix(Path::new(prefix.trim())) {
                    self.state.created_prefixes.insert(format!("pending:{}", prefix.trim()), PathBuf::from(prefix.trim()));
                    self.state.save();
                }
                return Outcome::Close;
            }
            if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    fn iso_install_package(&mut self, insp: &iso::Inspection, src: PathBuf, info: PackageInfo, copy: bool, launcher: bool) {
        let rt = self.rt.clone();
        let i2 = insp.clone();
        self.iso_job_started = true;
        let existing: Vec<App> = self.apps.iter().filter(|a| a.name == info.name).cloned().collect();
        let (slot, home) = self.plan_setup(&existing, &info.name, &info.version, Some(SameName::AddVersion));
        self.jobs.queue(format!("Installing {} from its disc", info.display_name), move |ctx| {
            let r = (|| -> Result<String, String> {
                let path = if copy {
                    let dest = paths::games_dir().join(util::slug(&info.display_name)).join(format!("{}_{}", info.name, info.version));
                    ctx.step(format!("Copying the package to {}", dest.display()));
                    install::copy_dir(ctx, &src, &dest)?;
                    dest
                } else {
                    src.clone()
                };
                install::setup(ctx, &rt, &path, &info.name, slot, home, launcher, None)
            })();
            iso::unmount(&i2.mount);
            r
        });
    }

    fn iso_pick_dialog(&mut self, ui: &mut egui::Ui, inst: &iso::Installed, choice: &mut usize) -> Outcome {
        ui.heading(format!("Set up {}", inst.title));
        self.state.created_prefixes.retain(|k, _| !k.starts_with("pending:"));
        if inst.candidates.is_empty() && inst.programs.is_empty() {
            ui.label("The installer finished, but nothing it installed was found in its prefix: no UWP package (a folder with \
                      AppxManifest.xml), no new shortcut. Choose its folder.");
        } else {
            ui.label("Found in the installer's prefix:");
            let n = inst.candidates.len();
            for (i, c) in inst.candidates.iter().enumerate() {
                ui.radio_value(choice, i, format!("{} {} (from {})", c.info.display_name, c.info.version, c.how));
                ui.add(egui::Label::new(RichText::new(c.dir.display().to_string()).color(super::theme::dim(ui)).size(11.5)).truncate());
            }
            for (i, p) in inst.programs.iter().enumerate() {
                ui.radio_value(choice, n + i, format!("{} (a Windows game, from {})", p.name, p.how));
                ui.add(egui::Label::new(RichText::new(p.exe.display().to_string()).color(super::theme::dim(ui)).size(11.5)).truncate());
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if let Some(p) = choice.checked_sub(inst.candidates.len()).and_then(|i| inst.programs.get(i)) {
                if ui.button(RichText::new("Add it").bold()).clicked() {
                    // the name chosen for the game goes to the likeliest program (the game); another one it installed
                    // (a tool, an editor) keeps its own
                    let first = *choice == inst.candidates.len();
                    let title = if first || inst.programs.len() == 1 { inst.title.clone() } else { p.name.clone() };
                    let g = crate::wingames::WinGame { id: crate::wingames::new_id(&title), title, exe: p.exe.clone(), args: p.args.clone(),
                                                       workdir: p.workdir.clone(), prefix: inst.prefix.clone(),
                                                       created_prefix: !paths::is_shared_prefix(&inst.prefix),
                                                       // its disc, there as D: whenever it starts (wingames::run)
                                                       cd_image: inst.image.to_string_lossy().to_string(), ..Default::default() };
                    self.queue_win_add(g, inst.launcher);
                    return Outcome::Close;
                }
            }
            if let Some(c) = inst.candidates.get(*choice) {
                if ui.button(RichText::new("Set it up").bold()).clicked() {
                    let existing: Vec<App> = self.apps.iter().filter(|a| a.name == c.info.name).cloned().collect();
                    let (slot, home) = self.plan_setup(&existing, &c.info.name, &c.info.version, Some(SameName::AddVersion));
                    // a Store app copies its package: it never needs the disc again
                    crate::iso::forget_disc(&inst.image);
                    if !paths::is_shared_prefix(&inst.prefix) {
                        self.state.created_prefixes.insert(c.info.name.clone(), inst.prefix.clone());
                        self.state.save();
                    }
                    let id = self.queue_setup(c.dir.clone(), c.info.name.clone(), slot, home, inst.launcher, None);
                    self.install_banner(id, &c.info.display_name, &c.info.version);
                    return Outcome::Close;
                }
            }
            if ui.button("Choose a package folder…").clicked() {
                self.pick(Pick::InstalledFolder(inst.clone()));
                return Outcome::Close;
            }
            if ui.button("Choose a program…").on_hover_text("For a regular Windows game: its .exe").clicked() {
                let w = crate::wingames::Installed { title: inst.title.clone(), prefix: inst.prefix.clone(), programs: inst.programs.clone(),
                                                     runner: crate::wingames::Runner::WinePogue, launcher: inst.launcher,
                                                     created: !paths::is_shared_prefix(&inst.prefix),
                                                     cd_image: inst.image.to_string_lossy().to_string() };
                self.pick(Pick::WinProgramIn(w));
                return Outcome::Close;
            }
            if ui.button("Cancel").clicked() {
                crate::iso::forget_disc(&inst.image);
                if !paths::is_shared_prefix(&inst.prefix) {
                    self.banner(Level::Info, format!("The installer's prefix is still in {}; delete it if you don't need it.", inst.prefix.display()));
                }
                return Outcome::Close;
            }
            Outcome::Keep
        }).inner
    }

    fn uninstall_dialog(&mut self, ui: &mut egui::Ui, app: &App, saves: &mut bool, prefix: Option<(PathBuf, bool)>, delete_prefix: &mut bool) -> Outcome {
        let title = self.title_of(app);
        ui.heading(format!("Uninstall {title}?"));
        ui.label("Removes what wine-pogue set up for it: its links in the prefix, its registrations, launchers, settings, and the copies it unpacked from package files.");
        if let Some(src) = &app.source {
            if prefix.is_none() && !src.starts_with(paths::uwp_data()) {
                ui.label(RichText::new(format!("Its files in {} are left alone.", src.display())).color(super::theme::dim(ui)));
            }
        }
        let versions = if app.home.is_some() { 1 } else { app.versions.len() };
        super::check(ui, saves, if versions > 1 { format!("Also delete the saves and settings of all {versions} versions") } else { "Also delete its saves and settings".into() });
        if let Some((p, created)) = &prefix {
            let size = self.sizes.get(p).map(util::human_size).unwrap_or_else(|| "counting…".into());
            super::check(ui, delete_prefix, format!("Also delete the game's own prefix, with its files ({size})"));
            ui.add(egui::Label::new(RichText::new(p.display().to_string()).color(super::theme::dim(ui)).size(11.5)).truncate());
            if !created && *delete_prefix {
                ui.colored_label(super::theme::warn(ui), "Pogue didn't make this prefix (Lutris may have): anything else installed in it goes too.");
            }
        }
        let in_steam = self.steam_state(app);
        if in_steam {
            ui.label("Its Steam shortcut is removed too (Steam must be closed).");
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.is_running(app), egui::Button::new(RichText::new("Uninstall").color(super::theme::red(ui)))).clicked() {
                let p = if *delete_prefix { prefix.as_ref().map(|(p, _)| p.clone()) } else { None };
                self.uninstall(app.clone(), *saves, p, in_steam);
                return Outcome::Close;
            }
            if ui.button("Cancel").clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    fn file_types_dialog(&mut self, ui: &mut egui::Ui, conflicts: &mut [(crate::assoc::Conflict, bool)]) -> Outcome {
        ui.heading("Which version opens these files?");
        ui.label("A game you added opens file types that another one opens already. Tick the ones the new one should open instead; the rest stay as they are. You can change any of them later in Settings.");
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(300.0).show(ui, |ui| super::in_view(ui, |ui| {
            let mut last = String::new();
            for (c, take) in conflicts.iter_mut() {
                let head = format!("{} instead of {}", c.new_label, c.owner_label);
                if head != last {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&head).bold());
                    last = head;
                }
                let what = if crate::assoc::is_scheme(&c.key) { format!("{}// links", c.key) } else { format!("{} files", c.key) };
                super::check(ui, take, what);
            }
        }));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Apply").bold()).clicked() {
                for (c, take) in conflicts.iter() {
                    if *take {
                        self.state.file_owners.insert(c.key.clone(), c.new_id.clone());
                    }
                }
                self.state.save();
                self.apply_file_types();
                return Outcome::Close;
            }
            if ui.button("Keep them all as they are").clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    fn file_types_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Windows programs").bold());
        let before = self.settings.wine_default;
        super::check(ui, &mut self.settings.wine_default, "Open Windows programs (.exe, .msi) with wine-pogue");
        ui.dim("Double-clicking one on the desktop runs it with wine-pogue's Wine, in a Wine prefix kept for these \
                (~/.local/share/pogue/prefixes/default).");
        if before != self.settings.wine_default {
            self.settings.save();
            selfinstall::set_wine_default(self.settings.wine_default);
        }
        ui.add_space(10.0);
        ui.label(RichText::new("File types and links").bold());
        ui.dim("Games that open files or links (a save file, a game's own link scheme) can be the desktop's app for them.");
        let before = self.settings.register_file_types;
        super::check(ui, &mut self.settings.register_file_types, "Open them with their apps from the desktop");
        if before != self.settings.register_file_types {
            self.settings.save();
            self.apply_file_types();
        }
        if self.handled.is_empty() {
            ui.dim("None of your apps declares file types or links.");
            return;
        }
        ui.dim("What each app's manifest says it opens. The app starts with the file or link, as it does on Windows.");
        let handled = self.handled.clone();
        let known = self.known_types.clone();
        let mut changed = false;
        // the list takes the rest of the section's height (the settings' own scroll area is its clip)
        let rest = (ui.clip_rect().bottom() - ui.cursor().top() - 14.0).max(170.0);
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(rest).auto_shrink([false, true]).id_salt("filetypes").show(ui, |ui| super::in_view(ui, |ui| {
            egui::Grid::new("filetypes_grid").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                for (key, h) in &handled {
                    let name = if crate::assoc::is_scheme(key) { format!("{key}//") } else { key.clone() };
                    let tip = if known.as_ref().map(|k| k.knows(key)).unwrap_or(false) { format!("{} (your desktop opens this already)", h.description) } else { h.description.clone() };
                    ui.label(RichText::new(name).monospace()).on_hover_text(tip);
                    let cur = self.state.file_owners.get(key).cloned().unwrap_or_default();
                    let cur_label = h.decls.iter().find(|d| d.app_id == cur).map(|d| d.label.clone()).unwrap_or_else(|| "Nobody".into());
                    let mut chosen = cur.clone();
                    egui::ComboBox::from_id_salt(("owner", key)).selected_text(cur_label).width(260.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut chosen, String::new(), "Nobody (leave it to the desktop)");
                        for d in &h.decls {
                            ui.selectable_value(&mut chosen, d.app_id.clone(), &d.label);
                        }
                    });
                    if chosen != cur {
                        self.state.file_owners.insert(key.clone(), chosen);
                        changed = true;
                    }
                    ui.end_row();
                }
            });
        }));
        if changed {
            self.state.save();
            self.apply_file_types();
        }
        ui.add_space(6.0);
    }

    fn sources_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Games from other launchers").bold());
        ui.dim("Tick a launcher to show the games it has installed in the library, kept up to date by themselves. They start through the launcher, without its window.");
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            for s in crate::others::Source::LAUNCHERS {
                let n = self.other_apps.iter().filter(|a| a.other_source() == Some(s)).count();
                let mut on = self.settings.sources_on.iter().any(|o| o == s.key());
                let label = if on && n > 0 { format!("{} ({n})", s.label()) } else { s.label().to_string() };
                if super::check(ui, &mut on, label).changed() {
                    self.settings.sources_on.retain(|o| o != s.key());
                    if on {
                        self.settings.sources_on.push(s.key().to_string());
                    }
                    changed = true;
                }
            }
        });
        if changed {
            self.settings.save();
            self.scan_others();
        }
        ui.add_space(6.0);
    }

    fn settings_dialog(&mut self, ui: &mut egui::Ui, custom: &mut String, use_custom: &mut bool, section: &mut usize) -> Outcome {
        // a close button at the top right, as Done
        let close = ui.horizontal(|ui| {
            ui.heading("Settings");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| super::close_button(ui, "Close the settings").clicked()).inner
        }).inner;
        if close {
            return self.settings_done(custom, use_custom);
        }
        // another section: a controller's shoulder buttons, Ctrl+Tab (nav.rs), Ctrl+Page Up and Down
        let (prev, next) = ui.ctx().input_mut(|i| (i.consume_key(egui::Modifiers::COMMAND, egui::Key::PageUp),
                                                   i.consume_key(egui::Modifiers::COMMAND, egui::Key::PageDown)));
        let step = std::mem::take(&mut self.settings_step) + next as i32 - prev as i32;
        let mut focus_section = false;
        if step != 0 {
            *section = (*section as i32 + step).rem_euclid(SECTIONS.len() as i32) as usize;
            focus_section = true;
        }

        // the sections on the left, the one chosen on the right. Keyboard and controller order: the sections down to
        // the chosen one, its settings, then the sections after it; a section the arrows (or Tab) reach is shown, so
        // Down goes through every setting in turn and Up through the sections
        let height = (ui.ctx().screen_rect().height() - 170.0).clamp(160.0, 560.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
        let list_w = 180.0;
        let list_rect = egui::Rect::from_min_size(rect.min, egui::vec2(list_w, height));
        // the settings well clear of the line between: 28 points on its right
        let body_rect = egui::Rect::from_min_max(egui::pos2(rect.min.x + list_w + 40.0, rect.min.y), rect.max);
        ui.painter().vline(rect.min.x + list_w + 12.0, rect.y_range(), ui.visuals().widgets.noninteractive.bg_stroke);
        let mut list = ui.new_child(egui::UiBuilder::new().max_rect(list_rect).layout(egui::Layout::top_down_justified(egui::Align::Min)));
        list.spacing_mut().item_spacing.y = 4.0;
        let chosen = *section;
        let mut picked = None;
        // the arrows or Tab (not a click) moved onto another section: it's shown
        let by_keys = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::new(super::FOCUS_MOVED))).unwrap_or(false);
        let mut tab = |list: &mut egui::Ui, i: usize| {
            let (icon, name) = SECTIONS[i];
            let r = list.add(egui::Button::new(RichText::new(format!("{icon}  {name}")).size(15.0)).selected(i == chosen)
                .frame(i == chosen).min_size(egui::vec2(list_w, 34.0)));
            if focus_section && i == chosen {
                r.request_focus();
            }
            if r.clicked() || (by_keys && r.has_focus() && i != chosen) {
                picked = Some(i);
            }
        };
        for i in 0..=chosen {
            tab(&mut list, i);
        }
        let mut body = ui.new_child(egui::UiBuilder::new().max_rect(body_rect).layout(egui::Layout::top_down(egui::Align::Min)));
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(height).auto_shrink([false, false]).id_salt(("settings_scroll", chosen))
            .show(&mut body, |ui| super::in_view(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                match chosen {
                    0 => self.general_settings(ui),
                    1 => self.xbox_settings(ui),
                    2 => self.runner_settings(ui, custom, use_custom),
                    3 => self.update_settings(ui),
                    4 => self.file_types_settings(ui),
                    _ => self.about_settings(ui),
                }
            }));
        for i in chosen + 1..SECTIONS.len() {
            tab(&mut list, i);
        }
        if let Some(i) = picked {
            *section = i;
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Done").bold()).clicked() {
                return self.settings_done(custom, use_custom);
            }
            ui.dim("Shoulder buttons or Ctrl+Tab: another section");
            Outcome::Keep
        }).inner
    }

    fn general_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Appearance").bold());
        let before = self.settings.theme;
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.settings.theme, crate::settings::Theme::System, "Follow the desktop");
            ui.radio_value(&mut self.settings.theme, crate::settings::Theme::Light, "Light");
            ui.radio_value(&mut self.settings.theme, crate::settings::Theme::Dark, "Dark");
        });
        if before != self.settings.theme {
            super::apply_theme(ui.ctx(), self.settings.theme);
            self.settings.save();
        }
        super::check(ui, &mut self.settings.backdrop_art, "Show the selected game's artwork behind the library");
        super::check(ui, &mut self.settings.live_tiles, "Live tiles")
            .on_hover_text("Cards show what UWP apps put on their tiles, as the Start menu would: their news, weather, \
                            messages and badges, turning over every few seconds. Off: the app's logo.");
        ui.add_enabled_ui(self.settings.live_tiles, |ui| {
            ui.indent("tile-web", |ui| {
                super::check(ui, &mut self.settings.tile_web, "Fetch tile updates from the web")
                    .on_hover_text("Some apps give their tiles a web address to update from, every half hour or more. While Pogue is \
                                    open it fetches them (once when it starts, then at the interval the app asked for), and \
                                    the pictures tiles show from the web. Off: tiles show only what the apps sent themselves.");
            });
        });
        super::check(ui, &mut self.settings.reduce_motion, "Reduce motion")
            .on_hover_text("Tiles change without sliding.");
        ui.add_space(6.0);
        ui.label(RichText::new("Library and playing").bold());
        super::check(ui, &mut self.settings.show_hidden, "Show hidden apps in the library");
        super::check(ui, &mut self.settings.install_launcher, "Add new games to the applications menu")
            .on_hover_text("The choice the install dialog starts with");
        super::check(ui, &mut self.settings.minimize_while_playing, "Minimise while a game runs")
            .on_hover_text("Off, Pogue stays behind the game, with no glimpse of the desktop while it starts or closes. \
                            Either way it comes to the front again when the game closes.");
        super::check(ui, &mut self.settings.fullscreen_games, "Start games fullscreen while Pogue is fullscreen")
            .on_hover_text("Whatever a game's own \"Run in a window\" says. Menu launchers and Steam still use the game's own setting.");
        ui.add_space(6.0);
        self.location_settings(ui);
        ui.add_space(6.0);
        ui.label(RichText::new("Problem reports").bold());
        if super::check(ui, &mut self.settings.auto_submit_reports, "Send crash reports to the developer automatically").changed() {
            self.settings.save();
        }
        ui.add_space(6.0);
        self.sources_settings(ui);
    }

    /// The offline Xbox player every game sees: name, picture, and what games may do (parental controls).
    fn xbox_settings(&mut self, ui: &mut egui::Ui) {
        ui.dim("Games see you signed in to Xbox Live as this player. Nothing reaches Microsoft: wine-pogue answers for Xbox Live itself. Used from each game's next start.");
        ui.label(RichText::new("Gamertag").bold());
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.settings.gamertag).desired_width(260.0).char_limit(15)
                .hint_text(crate::util::default_gamertag()).roomy());
            super::text_nav(ui, &r, &self.settings.gamertag);
            if r.lost_focus() {
                self.settings.save();
            }
            ui.dim("Empty: your first name");
        });
        ui.label(RichText::new("Profile picture").bold());
        ui.horizontal(|ui| {
            if let Some(p) = self.settings.gamerpic_file() {
                let (r, _) = ui.allocate_exact_size(egui::vec2(96.0, 96.0), egui::Sense::hover());
                egui::Image::new(super::file_uri(&p)).corner_radius(8.0).paint_at(ui, r);
            }
            ui.vertical(|ui| {
                if ui.button("Choose a picture…").clicked() {
                    self.pick(Pick::Gamerpic);
                }
                if self.settings.gamerpic.is_some() && ui.button("Use Pogue's logo").clicked() {
                    if let Some(p) = self.settings.gamerpic.take() {
                        ui.ctx().forget_image(&super::file_uri(&p));
                        let _ = std::fs::remove_file(&p);
                    }
                    self.settings.save();
                }
                ui.dim(if self.settings.gamerpic.is_some() { "Your picture, made square." } else { "Pogue's logo, until you choose one." });
            });
        });
        ui.add_space(6.0);
        ui.label(RichText::new("Parental controls").bold());
        ui.dim("What games may do online. Games that check Xbox Live's privileges (most do) follow these: switched off, they act as for a child's account.");
        for p in crate::settings::PRIVILEGES {
            let mut allowed = !self.settings.denied.iter().any(|d| d == p.key);
            if super::check(ui, &mut allowed, p.label).on_hover_text(p.about).changed() {
                self.settings.denied.retain(|d| d != p.key);
                if !allowed {
                    self.settings.denied.push(p.key.to_string());
                }
                self.settings.save();
            }
        }
        ui.horizontal(|ui| {
            if ui.small_button("Allow everything").clicked() {
                self.settings.denied.clear();
                self.settings.save();
            }
            if ui.small_button("Allow nothing").clicked() {
                self.settings.denied = crate::settings::PRIVILEGES.iter().map(|p| p.key.to_string()).collect();
                self.settings.save();
            }
        });
    }

    fn update_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Pogue").bold());
        super::check(ui, &mut self.settings.auto_update_self, "Install new versions of Pogue and restart into them");
        ui.dim("Off: you're asked first. Updates are looked for when Pogue (or a game from its launchers) starts.");
        ui.label(RichText::new("wine-pogue").bold());
        if crate::runtime::custom_dir(&self.settings).is_some() {
            ui.dim("Your own wine-pogue folder is in use (the Runner section): Pogue never updates it.");
        }
        super::check(ui, &mut self.settings.auto_update_runtime, "Install wine-pogue updates automatically")
            .on_hover_text("New releases download in the background and are put in place once no game is running.");
        super::check(ui, &mut self.settings.update_prefixes_now, "After wine-pogue is updated, update every game's prefix at once")
            .on_hover_text("Off: each game's prefix is updated as it next starts, which makes that start slower once. On: all of them are updated right after the update.");
        ui.add_space(6.0);
        ui.label(RichText::new("Pre-releases").bold());
        let before = self.settings.prereleases;
        super::check(ui, &mut self.settings.prereleases, "Update to pre-releases of Pogue and wine-pogue too")
            .on_hover_text("Test versions, published before a release: newer, but they may have problems. Off again, you stay on the version you have until a release is newer.");
        if before != self.settings.prereleases {
            self.settings.save();
        }
        ui.add_space(6.0);
        ui.label(format!("Pogue {} · {}", selfinstall::VERSION, self.rt_version.as_ref().map(|v| format!("wine-{v}")).unwrap_or_else(|| "wine-pogue not installed".into())));
        ui.horizontal(|ui| {
            let checking = self.checking_for_updates();
            if ui.add_enabled(!checking, egui::Button::new("Check for updates")).on_hover_text("Look for new versions of Pogue and wine-pogue now").clicked() {
                self.settings.save();
                self.check_for_updates();
            }
            if checking {
                ui.spinner();
                ui.dim("Checking…");
            }
        });
        if let Some(r) = self.check_result.clone() {
            if r.error {
                ui.colored_label(super::theme::warn(ui), &r.text);
            } else {
                ui.label(&r.text);
            }
            ui.horizontal(|ui| {
                if let Some(rel) = r.pogue {
                    if ui.button(format!("Update Pogue to {}", rel.tag_name)).clicked() {
                        self.update_self(rel);
                        self.check_result = None;
                    }
                }
                if let Some(rel) = r.wine {
                    if ui.button(format!("Update to wine-{}", rel.tag_name)).clicked() {
                        let kinds = crate::runtime::outdated(&self.settings, &rel);
                        self.update_runners_in_background(rel, kinds);
                        if let Some(c) = self.check_result.as_mut() {
                            c.wine = None;
                        }
                    }
                }
            });
        }
    }

    fn about_settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(88.0, 88.0), egui::Sense::hover());
            egui::Image::new(egui::load::SizedTexture::new(self.logo.id(), egui::vec2(88.0, 88.0))).paint_at(ui, r);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.add_space(10.0);
                ui.label(RichText::new("Pogue").title().size(24.0));
                ui.label(format!("Version {}", selfinstall::VERSION));
                ui.dim("by Geoff Woollams");
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.hyperlink_to("Pogue on GitHub", "https://github.com/geoffwoollams/pogue");
            ui.dim("·");
            ui.hyperlink_to("wine-pogue on GitHub", "https://github.com/geoffwoollams/wine-pogue");
        });
        ui.add_space(4.0);
        ui.label(format!("wine-pogue: {} ({})", self.rt_version.as_ref().map(|v| format!("wine-{v}")).unwrap_or_else(|| "not installed".into()), self.rt.dir.display()));
        ui.dim(format!("Pogue is installed in {}.", paths::installed_exe().parent().map(|p| p.display().to_string()).unwrap_or_default()));
        if selfinstall::is_installed() && ui.button("Remove Pogue from this computer…").clicked() {
            self.dialog = Some(Dialog::ConfirmRemoveSelf);
        }
    }

    /// wine-pogue: the runner games use unless they choose another, the other types to download, or a folder of one's own.
    fn runner_settings(&mut self, ui: &mut egui::Ui, custom: &mut String, use_custom: &mut bool) {
        use crate::runtime::{self, RunnerKind};
        ui.label(RichText::new("The Wine games run on").bold());
        ui.radio_value(use_custom, false, "Runners downloaded by Pogue");
        ui.add_enabled_ui(!*use_custom, |ui| {
            ui.indent("runners", |ui| {
                ui.dim("Games run on the default runner unless one is chosen for them (a game's Options).");
                let busy: Vec<String> = self.jobs.list.iter()
                    .filter(|j| matches!(j.state, crate::jobs::JobState::Queued | crate::jobs::JobState::Running))
                    .map(|j| j.title.clone()).collect();
                for k in RunnerKind::ALL {
                    let rt = runtime::Runtime::runner(k);
                    ui.horizontal(|ui| {
                        let before = self.settings.default_runner;
                        ui.radio_value(&mut self.settings.default_runner, k, k.label()).on_hover_text(k.about());
                        if before != self.settings.default_runner && !k.installed() {
                            self.download_runner(k);
                        }
                        let downloading = busy.contains(&super::download_title(k)) || self.runtime_job.is_some() || self.bg_runtime_job.is_some();
                        if rt.installed() {
                            ui.dim(rt.installed_tag().unwrap_or_default());
                            if self.settings.default_runner != k && ui.small_button("Remove").on_hover_text(format!("Delete {} ({}). Games set to it use the default.", k.asset_name(), rt.dir.display())).clicked() {
                                if let Err(e) = runtime::remove(k) {
                                    self.banner(Level::Error, e);
                                }
                            }
                        } else if downloading {
                            ui.dim("downloading…");
                        } else if ui.small_button("Download").on_hover_text(k.about()).clicked() {
                            self.download_runner(k);
                        }
                    });
                }
            });
        });
        ui.radio_value(use_custom, true, "A folder of my own, for every game, never updated: a runner, or a wine-pogue checkout with its own build");
        ui.add_enabled_ui(*use_custom, |ui| {
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(custom).desired_width(360.0).hint_text("~/src/wine-pogue").roomy());
                super::text_nav(ui, &r, custom);
                if ui.button("Browse…").clicked() {
                    self.pick(Pick::RuntimeFolder);
                }
            });
        });
        ui.label(format!("In use: {} ({})", self.rt.dir.display(), self.rt_version.as_ref().map(|v| format!("wine-{v}")).unwrap_or_else(|| "not installed".into())));
    }

    /// Done (or the close button): the runtime folder chosen is checked and used, and everything saved.
    fn settings_done(&mut self, custom: &mut String, use_custom: &mut bool) -> Outcome {
        let new_custom = if *use_custom && !custom.trim().is_empty() {
            let c = custom.trim();
            let p = if let Some(rest) = c.strip_prefix("~/") { paths::home().join(rest) } else { PathBuf::from(c) };
            if let Err(e) = crate::runtime::usable_folder(&p) {
                self.banner(Level::Warning, e);
                return Outcome::Keep;
            }
            Some(p)
        } else {
            None
        };
        let changed = new_custom != self.settings.custom_runtime || self.rt.kind != Some(self.settings.default_runner);
        self.settings.custom_runtime = new_custom;
        self.settings.save();
        if changed {
            self.rt = crate::runtime::Runtime::current(&self.settings);
            self.rt_version = self.rt.wine_version();
            self.apps.clear();
            self.reload_apps(None);
            self.start_checks();
        }
        Outcome::Close
    }
}

