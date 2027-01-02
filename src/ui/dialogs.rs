//! Dialogs: installing, ISO steps, uninstalling, versions, settings, self-install and self-update.
use super::notes::About;
use super::{theme, Dim, Listed};
use super::Roomy;
use super::fonts::Weight;
use super::removal::Boxes;
use super::{Gui, Level, Pick};
use crate::apps::App;
use crate::install::{self, Found, PackageInfo, SameName};
use crate::iso;
use crate::netlimit::Net;
use crate::{paths, selfinstall, util};
use eframe::egui::{self, RichText};
use std::path::{Path, PathBuf};

pub enum Dialog {
    Install { path: PathBuf, is_file: bool, info: Result<PackageInfo, String>, existing: Vec<App>, same: SameName, launcher: bool },
    Found { items: Vec<(Found, bool)>, launcher: bool },
    IsoChoose { insp: iso::Inspection, choice: usize, prefix: String, title: String, launcher: bool },
    IsoPick { installed: iso::Installed, choice: usize },
    Uninstall { app: App, boxes: Boxes },
    RemoveVersion { app: App, slot: String, boxes: Boxes },
    /// "Submit the last log to the developer": for a run that went wrong without a crash notice, with what the player
    /// says happened.
    SubmitLog { app: App, log: PathBuf, note: String },
    /// Export as standalone: what to include, before choosing the folder.
    Export { app: App, saves: bool, net: Option<Net>, appimage: bool },
    /// Export to .appx: whether to carry its frameworks (found when the dialog opened), before choosing the file.
    ExportAppx { app: App, frameworks: bool, extras: Vec<(String, u64)> },
    /// Everything that can be done with a game, for the keyboard and controllers (see game_menu.rs).
    GameMenu { app: App },
    AddVersionChoice,
    /// All that is known about a game (details.rs).
    Details(Box<super::details::Details>),
    Rename { name: String, text: String },
    /// `section`: the one shown (SECTIONS).
    Settings { section: usize },
    /// Pogue's first start, once it has installed itself: what to show and how to run (welcome.rs).
    Welcome(Box<super::welcome::WelcomeForm>),
    Tutorial(Box<super::tutorial::TutorialForm>),
    SelfUpdate(crate::github::Release),
    ConfirmRemoveSelf,
    /// What the library folders have to install, or (`hidden`) what was put away of it.
    FromFolders { hidden: bool },
    /// Archives that were opened, how much room each takes unpacked, and how much there is.
    Unpack { archives: Vec<(PathBuf, u64, Option<u64>)> },
    /// A game some of whose updates and extra content aren't there: whether it is started all the same.
    Without { app: App, asks: crate::play::Asks },
    /// A game's earlier saves, to go back to one (history.rs).
    EarlierSaves(Box<super::history::Earlier>),
    /// PlayStation 2 games need a BIOS from the player: asked for, and then this game (by its id) starts. `looked`: what
    /// the look in the Downloads folder said ("" for nothing).
    Bios { play: Option<String>, looked: std::sync::Arc<std::sync::Mutex<Option<String>>> },
    /// A Linux game whose file isn't a program yet: whether the player trusts it.
    Trust { app: App },
    /// A launcher's game while games are limited in Settings, which this one can't be: whether it starts all the same.
    NetAnyway { app: App },
    /// The system changes Android games need once, before the password is asked for; then these are installed, or this
    /// game (by its id) starts.
    AndroidAllow { needs: Vec<String>, files: Vec<PathBuf>, play: Option<String> },
    /// File types a newly added app (version) also opens: which to hand over to it.
    FileTypes { conflicts: Vec<(crate::assoc::Conflict, bool)> },
    /// A Windows game to add: from its installer, its program or its folder (windows.rs).
    AddWindows(super::windows::WinForm),
    /// A whole Windows installation to add, found in a folder or disk image (windows.rs, guestos.rs).
    AddOs { found: crate::guestos::Found, title: String, launcher: bool },
    /// Windows to install from its setup disks or CD (windows.rs, guestsetup.rs): its name in the library, the
    /// player's name and product key for 9x's setup.
    InstallOs { media: crate::guestsetup::Media, title: String, name: String, key: String, launcher: bool },
    /// Tuning a Windows in the library for Pogue, by its id.
    TuneOs { id: String },
    /// Which of what a Windows installer installed is the game.
    WinPick { found: crate::wingames::Installed, choice: usize },
    /// Several Windows games' programs and folders dropped at once: each added as its own game (windows.rs).
    AddMany { rows: Vec<super::windows::ManyRow>, launcher: bool },
    /// Games that were given and aren't in the folder of games: move, copy or keep (bringin.rs).
    BringIn { id: u64, items: Vec<crate::bringin::Item>, how: crate::bringin::How, always: bool },
    /// A .pogue bundle's games, to add: each ticked or not, with the name it gets.
    ImportBundle { path: PathBuf, manifest: crate::bundle::Manifest, rows: Vec<(bool, String)>, launcher: bool },
    /// Removing a game that isn't a UWP app: a Windows game set up here, or a launcher's game.
    /// A console's game for several players at this computer.
    Several(super::consoles::Several),
    RemoveOther { app: App, boxes: Boxes },
    /// The players on the network, and the lobby; `game` (its id): one is opened for it (nearby.rs).
    Nearby { game: Option<String> },
    /// The computers connected with this one, and their games (family.rs).
    Family { page: super::family::Page },
    /// Updates found while Pogue stayed open.
    UpdatesFound { what: Vec<String> },
    /// Sending games (by id) to another Pogue: with their saves, or only their saves; to which (its fingerprint).
    NetSend { ids: Vec<String>, saves: bool, saves_only: bool, peer: Option<String> },
}

pub fn iso_choose(insp: iso::Inspection, own: bool) -> Dialog {
    let title = insp.label.replace('_', " ");
    // the shared prefix a Windows game goes in (the retro one for a Windows 3.x or DOS installer), as for one added
    // from its program
    let prefix = insp.installers.first().map(|e| super::windows::new_prefix_for(own, &title, e))
        .unwrap_or_else(|| paths::default_prefix().to_string_lossy().to_string());
    Dialog::IsoChoose { insp, choice: 0, prefix, title, launcher: true }
}

pub fn export_appx(app: &App) -> Dialog {
    let extras: Vec<(String, u64)> = crate::appx::frameworks_of(app).iter().map(|x| (x.label(), x.size())).collect();
    Dialog::ExportAppx { app: app.clone(), frameworks: !extras.is_empty(), extras }
}

pub fn uninstall(gui: &Gui, app: &App) -> Dialog {
    let (app, boxes) = (app.clone(), Boxes::new(gui, app, None));
    if app.is_uwp() { Dialog::Uninstall { app, boxes } } else { Dialog::RemoveOther { app, boxes } }
}

pub(super) enum Outcome {
    Keep,
    /// Kept, and not to be closed just now: Escape does nothing.
    Hold,
    Close,
}

/// The settings window's sections: icon and name.
pub const SECTIONS: &[(&str, &str)] = &[
    ("⚙", n!("General")),
    ("📚", n!("Library")),
    ("👤", n!("Player profile")),
    ("⟳", n!("Updates")),
    ("🔗", n!("Files and links")),
    ("📡", n!("Network")),
    ("🎮", n!("Consoles")),
    ("🔧", n!("Advanced")),
    ("ℹ", n!("About")),
    #[cfg(feature = "dev")]
    ("🛠", "Development"),
];

/// What a dialog was like when last drawn: in which pass, whether a text field had the keys, and whether Escape has
/// taken them out of one.
#[derive(Clone, Copy)]
struct Keys {
    pass: u64,
    typing: bool,
    left: bool,
}

/// Whether Escape has taken the keys out of a text field of this dialog: it isn't given them again by itself.
fn left_field(ctx: &egui::Context, id: &str) -> bool {
    ctx.data_mut(|d| d.get_temp::<Keys>(egui::Id::new(("dialog keys", id)))).is_some_and(|k| k.left)
}

fn modal(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut egui::Ui) -> Outcome) -> bool {
    let (mut close, mut held) = (false, false);
    let key = egui::Id::new(("dialog keys", id));
    let pass = ctx.cumulative_pass_nr();
    let mut keys = ctx.data_mut(|d| d.get_temp::<Keys>(key)).filter(|k| k.pass + 1 >= pass).unwrap_or(Keys { pass, typing: false, left: false });
    let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    // Escape closes a list that is open or leaves a text field first (looked at before either has done so)
    let popup = ctx.memory(|m| m.any_popup_open());
    keys.pass = pass;
    keys.left |= escape && keys.typing;
    ctx.data_mut(|d| d.insert_temp(key, keys));
    // closed by its buttons or Escape (not by a click beside it: that loses what was typed)
    theme::modal(ctx, id, width, |ui| match add(ui) {
        Outcome::Close => close = true,
        Outcome::Hold => held = true,
        Outcome::Keep => {}
    });
    let typed = keys.typing;
    keys.typing = ctx.memory(|m| m.focused()).is_some_and(|f| egui::TextEdit::load_state(ctx, f).is_some());
    ctx.data_mut(|d| d.insert_temp(key, keys));
    if escape && popup {
        // (also one that is no longer drawn, which would keep Escape from ever closing the dialog)
        ctx.memory_mut(|m| m.close_popup());
    }
    let close = close || escape && !popup && !typed && !held;
    if close {
        ctx.data_mut(|d| d.remove::<Keys>(key));
    }
    close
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
                modal(ctx, "install", 520.0, |ui| self.install_dialog(ui, &path, is_file, info, existing, same, launcher))
            }
            Dialog::Found { items, launcher } => modal(ctx, "found", 620.0, |ui| self.found_dialog(ui, items, launcher)),
            Dialog::EarlierSaves(e) => modal(ctx, "earliersaves", 620.0, |ui| self.earlier_saves_dialog(ui, e)),
            Dialog::FromFolders { hidden } => modal(ctx, "fromfolders", 680.0, |ui| self.from_folders_dialog(ui, hidden)),
            Dialog::BringIn { id, items, how, always } => {
                let (id, items) = (*id, items.clone());
                let close = modal(ctx, "bringin", 580.0, |ui| self.bring_dialog(ui, id, &items, how, always));
                if close && self.bringing_still(id) {
                    self.bring_cancel(id);
                }
                close
            }
            Dialog::AddMany { rows, launcher } => modal(ctx, "addmany", 680.0, |ui| self.add_many_dialog(ui, rows, launcher)),
            Dialog::NetSend { ids, saves, saves_only, peer } => {
                let (ids, saves_only) = (ids.clone(), *saves_only);
                modal(ctx, "netsend", 580.0, |ui| self.send_dialog(ui, &ids, saves, saves_only, peer))
            }
            Dialog::ImportBundle { path, manifest, rows, launcher } =>
                modal(ctx, "importbundle", 680.0, |ui| self.import_bundle_dialog(ui, path, manifest, rows, launcher)),
            Dialog::IsoChoose { insp, choice, prefix, title, launcher } => {
                let insp = insp.clone();
                let close = modal(ctx, "iso", 580.0, |ui| self.iso_choose_dialog(ui, &insp, choice, prefix, title, launcher));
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
                modal(ctx, "isopick", 580.0, |ui| self.iso_pick_dialog(ui, &inst, choice))
            }
            Dialog::Uninstall { app, boxes } => {
                let app = app.clone();
                modal(ctx, "uninstall", 560.0, |ui| self.uninstall_dialog(ui, &app, boxes))
            }
            Dialog::RemoveVersion { app, slot, boxes } => {
                let (app, slot) = (app.clone(), slot.clone());
                modal(ctx, "rmver", 480.0, |ui| {
                    ui.heading(t!("Remove version {slot}?", slot));
                    let title = self.title_of(&app);
                    ui.label(t!("This removes the copy of {title} {slot} that wine-pogue unpacked, if there is one.", title, slot));
                    self.removal_boxes(ui, &title, boxes, &t!("Also move the saves and settings of version {slot} to the Trash", slot));
                    theme::buttons(ui, |ui| {
                        if ui.button(RichText::new(t!("Remove")).color(theme::red(ui))).clicked() {
                            self.remove_game(&app, Some(&slot), boxes);
                            return Outcome::Close;
                        }
                        if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
                    })
                })
            }
            Dialog::SubmitLog { app, log, note } => {
                let (app, log) = (app.clone(), log.clone());
                modal(ctx, "submitlog", 520.0, |ui| {
                    ui.heading(t!("Send the last log of {title}?", title = self.title_of(&app)));
                    ui.label(t!("For a game that went wrong without an error: it stopped, froze, showed nothing or misbehaved. \
                              Pogue's developer gets the log of its last run with the versions of Pogue, wine-pogue and the game, \
                              and what the computer has (system, graphics, desktop). Your user name is taken out."));
                    ui.add_space(4.0);
                    ui.label(t!("What happened? (optional)"));
                    ui.add(egui::TextEdit::multiline(note).desired_rows(4).desired_width(f32::INFINITY)
                        .hint_text(t!("e.g. a black screen after the intro; it closes when I press Continue")).roomy());
                    theme::buttons(ui, |ui| {
                        if ui.button(t!("Send")).clicked() {
                            let wine = self.rt.wine_version().unwrap_or_else(|| "?".into());
                            crate::crash_report::submit_with(&app, &wine, &log, crate::crash_report::Kind::Log, note);
                            self.banner(About::Topic("report"), Level::Info, t!("Thanks: the log has been sent."));
                            return Outcome::Close;
                        }
                        if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
                    })
                })
            }
            Dialog::Export { app, saves, net, appimage } => {
                let app = app.clone();
                modal(ctx, "export", 520.0, |ui| {
                    let title = match &app.slot { Some(_) => format!("{} {}", self.title_of(&app), app.version.as_deref().unwrap_or("")), None => self.title_of(&app) };
                    ui.heading(t!("Export {title}", title = title.trim()));
                    // only Store apps can be an AppImage: other games write beside their programs, which a read-only file
                    // can't take
                    let store = app.is_uwp();
                    ui.label(if *appimage {
                        t!("Copies the game, Wine and everything they need into one AppImage file, to play without Pogue \
                              or move to another computer. Its saves and options are kept in a folder beside it, made when it first runs.")
                    } else {
                        t!("Copies the game, Wine and everything they need into a folder of their own, to play without Pogue \
                              or move to another computer. A folder named after the game is made where you choose.")
                    });
                    ui.add_space(6.0);
                    super::check(ui, saves, t!("Include its saves and settings"))
                        .on_hover_text(t!("The app's data folder (LocalState and the rest). Without it the copy starts as if new."));
                    if let Some(n) = net {
                        let game = app.id().strip_prefix("win:").and_then(|id| super::lately(ui.ctx(), ("wingame", id), || crate::wingames::load(id)));
                        let (here, may) = game.map_or((*n, &Net::ALL[..]), |g| self.export_nets(&g));
                        theme::choices(ui, t!("Network"), t!("What the copy can reach. BLOCK_NET, LOCAL_NET and INTERNET_ONLY in game.conf change it later."), |ui| for each in may {
                            theme::radio(ui, n, *each, crate::i18n::tr(each.label())).on_hover_text(crate::i18n::tr(each.about()));
                        });
                        if !may.contains(&here) {
                            ui.dim(crate::export::whole_or_none());
                        }
                    }
                    if store {
                        super::check(ui, appimage, t!("Make one AppImage file"))
                            .on_hover_text(t!("One file to run, rather than a folder with start.sh, game.conf and the game's files in the open."));
                    }
                    theme::buttons(ui, |ui| {
                        if ui.button(t!("Choose a folder and export…")).clicked() {
                            self.pick(Pick::ExportFolder { id: app.id(), saves: *saves, net: *net, appimage: *appimage });
                            return Outcome::Close;
                        }
                        if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
                    })
                })
            }
            Dialog::GameMenu { app } => {
                // the app as the library has it now (an option or launcher changed since the menu opened)
                let app = self.apps.iter().find(|a| a.id() == app.id()).cloned().unwrap_or_else(|| app.clone());
                let max_h = ctx.screen_rect().height() * 0.7;
                modal(ctx, "gamemenu", 440.0, |ui| {
                    ui.heading(self.title_of(&app));
                    if let Some(v) = self.version_label(&app) {
                        ui.dim(t!("Version {v}", v));
                    }
                    let done = egui::ScrollArea::vertical().drag_to_scroll(false).max_height(max_h).auto_shrink([false, true]).show(ui, |ui| super::in_view(ui, |ui| {
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| self.game_actions(ui, &app, false)).inner
                    })).inner;
                    ui.add_space(4.0);
                    ui.dim(t!("Arrows or a controller to move, Enter or A to choose, Escape or B to close."));
                    if done || ui.button(t!("Close")).clicked() { Outcome::Close } else { Outcome::Keep }
                })
            }
            Dialog::ExportAppx { app, frameworks, extras } => {
                let app = app.clone();
                let extras = extras.clone();
                modal(ctx, "exportappx", 520.0, |ui| {
                    let title = match &app.slot { Some(_) => format!("{} {}", self.title_of(&app), app.version.as_deref().unwrap_or("")), None => self.title_of(&app) };
                    ui.heading(t!("Export {title} to .appx", title = title.trim()));
                    ui.label(t!("Packs the game's package folder into one package file again, to keep or install on another computer. \
                              Pogue and wine-pogue install it as it is. It isn't signed: Windows only installs it once you sign it yourself."));
                    ui.add_space(6.0);
                    if extras.is_empty() {
                        ui.dim(t!("It uses no framework packages (VCLibs, .NET Native, WinUI) that wine-pogue has."));
                    } else {
                        let size: u64 = extras.iter().map(|(_, s)| s).sum();
                        super::check(ui, frameworks, t!("Include the frameworks it uses ({size})", size = util::human_size(size)))
                            .on_hover_text(t!("Put inside the package, in its redist folder, where wine-pogue takes them from on install: \
                                            it then sets the game up with no downloads. Windows ignores the folder."));
                        ui.indent("fw", |ui| {
                            for (name, _) in &extras {
                                ui.dim(name);
                            }
                        });
                    }
                    theme::buttons(ui, |ui| {
                        if ui.button(t!("Choose where to save it…")).clicked() {
                            self.pick(Pick::ExportAppx { id: app.id(), frameworks: *frameworks, file_name: crate::appx::file_name(&app) });
                            return Outcome::Close;
                        }
                        if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
                    })
                })
            }
            Dialog::Details(d) => modal(ctx, "details", 680.0, |ui| if self.details_dialog(ui, d) { Outcome::Close } else { Outcome::Keep }),
            Dialog::FileTypes { conflicts } => modal(ctx, "filetypes", 560.0, |ui| self.file_types_dialog(ui, conflicts)),
            Dialog::AddWindows(form) => modal(ctx, "addwindows", 580.0, |ui| self.add_windows_dialog(ui, form)),
            Dialog::AddOs { found, title, launcher } => {
                let found = found.clone();
                modal(ctx, "addos", 580.0, |ui| self.add_os_dialog(ui, &found, title, launcher))
            }
            Dialog::InstallOs { media, title, name, key, launcher } => {
                let media = media.clone();
                modal(ctx, "installos", 600.0, |ui| self.install_os_dialog(ui, &media, title, name, key, launcher))
            }
            Dialog::TuneOs { id } => {
                let id = id.clone();
                modal(ctx, "tuneos", 580.0, |ui| self.tune_os_dialog(ui, &id))
            }
            Dialog::WinPick { found, choice } => modal(ctx, "winpick", 600.0, |ui| self.win_pick_dialog(ui, found, choice)),
            Dialog::RemoveOther { app, boxes } => {
                let app = app.clone();
                modal(ctx, "removeother", 560.0, |ui| self.remove_other_dialog(ui, &app, boxes))
            }
            Dialog::AddVersionChoice => {
                modal(ctx, "addver", 460.0, |ui| {
                    ui.heading(t!("Add a version"));
                    ui.label(t!("Choose another version of this app. It is kept beside the others, with saves, settings and logs of its own."));
                    theme::buttons(ui, |ui| {
                        if ui.button(t!("A package file…")).clicked() {
                            self.pick(Pick::AddVersionFile);
                            return Outcome::Close;
                        }
                        if ui.button(t!("A package folder…")).clicked() {
                            self.pick(Pick::AddVersionFolder);
                            return Outcome::Close;
                        }
                        if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
                    })
                })
            }
            Dialog::Rename { name, text } => {
                let name = name.clone();
                modal(ctx, "rename", 440.0, |ui| {
                    ui.heading(t!("Rename"));
                    let r = ui.add(egui::TextEdit::singleline(text).desired_width(f32::INFINITY).roomy());
                    super::text_nav(ui, &r, text);
                    // the field to start with; the arrows can leave it for the buttons
                    if ui.memory(|m| m.focused().is_none()) && !left_field(ui.ctx(), "rename") {
                        r.request_focus();
                    }
                    ui.dim(t!("Only the name shown here changes."));
                    theme::buttons(ui, |ui| {
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui.button(t!("Save")).clicked() || enter {
                            let t = text.trim().to_string();
                            if t.is_empty() { self.state.renamed.remove(&name); } else { self.state.renamed.insert(name.clone(), t); }
                            self.state.save();
                            self.rebuild_apps();
                            return Outcome::Close;
                        }
                        if ui.button(t!("Use the app's own name")).clicked() {
                            self.state.renamed.remove(&name);
                            self.state.save();
                            self.rebuild_apps();
                            return Outcome::Close;
                        }
                        if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
                    })
                })
            }
            Dialog::Family { page } => {
                let width = theme::room(ctx).x.min(680.0);
                modal(ctx, "family", width, |ui| self.family_dialog(ui, page))
            }
            Dialog::Nearby { game } => modal(ctx, "nearby", 620.0, |ui| self.nearby_dialog(ui, game)),
            Dialog::UpdatesFound { what } => modal(ctx, "updatesfound", 480.0, |ui| self.updates_dialog(ui, what)),
            Dialog::Settings { section } => {
                let close = modal(ctx, "settings", 860.0, |ui| self.settings_dialog(ui, section));
                // Escape: what was ticked is kept
                if close {
                    self.settings.save();
                }
                close
            }
            Dialog::Welcome(form) => modal(ctx, "welcome", 660.0, |ui| self.welcome_dialog(ui, form)),
            Dialog::Tutorial(form) => {
                let close = modal(ctx, "tutorial", 680.0, |ui| self.tutorial_dialog(ui, form));
                if close {
                    self.tutorial_done(form);
                }
                close
            }
            Dialog::SelfUpdate(rel) => {
                let rel = rel.clone();
                modal(ctx, "selfupdate", 520.0, |ui| {
                    ui.heading(t!("Pogue {version} is available", version = rel.tag_name.trim_start_matches('v')));
                    ui.label(t!("You have {version}.", version = selfinstall::version()));
                    if let Some(body) = rel.body.as_ref().filter(|b| !b.trim().is_empty()) {
                        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(220.0).show(ui, |ui| super::in_view(ui, |ui| {
                            super::markdown::show(ui, body);
                        }));
                    }
                    theme::buttons(ui, |ui| {
                        if ui.button(RichText::new(t!("Update and restart")).bold()).clicked() {
                            self.update_self(rel.clone());
                            return Outcome::Close;
                        }
                        if ui.button(t!("Not now")).clicked() {
                            return Outcome::Close;
                        }
                        if ui.button(t!("Skip this version")).clicked() {
                            self.settings.skipped_self_version = Some(rel.tag_name.clone());
                            self.settings.save();
                            return Outcome::Close;
                        }
                        Outcome::Keep
                    })
                })
            }
            Dialog::Without { app, asks } => modal(ctx, "without", 520.0, |ui| self.without_dialog(ui, app, asks)),
            Dialog::Unpack { archives } => modal(ctx, "unpack", 520.0, |ui| self.unpack_dialog(ui, archives)),
            Dialog::Several(s) => modal(ctx, "several", 520.0, |ui| self.several_dialog(ui, s)),
            Dialog::Bios { play, looked } => modal(ctx, "bios", 520.0, |ui| self.bios_dialog(ui, play, looked)),
            Dialog::Trust { app } => modal(ctx, "trust", 520.0, |ui| self.trust_dialog(ui, app)),
            Dialog::AndroidAllow { needs, files, play } => modal(ctx, "androidallow", 520.0, |ui| self.android_allow_dialog(ui, needs, files, play)),
            Dialog::NetAnyway { app } => modal(ctx, "netanyway", 520.0, |ui| {
                ui.heading(t!("Start {title} without a network limit?", title = self.title_of(app)));
                if let Some(g) = &app.other {
                    ui.label(crate::others::not_limited(g, self.settings.games_net));
                }
                ui.dim(t!("Your answer counts for this game from now on. Its options change it back."));
                theme::buttons(ui, |ui| {
                    if ui.button(t!("Start it")).clicked() {
                        self.settings.net_anyway.insert(app.id());
                        self.settings.save();
                        self.play(app);
                        return Outcome::Close;
                    }
                    if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
                })
            }),
            Dialog::ConfirmRemoveSelf => modal(ctx, "rmself", 480.0, |ui| {
                ui.heading(t!("Remove Pogue from this computer?"));
                ui.label(t!("This removes its menu entry, file associations and its copy in ~/.local/share/pogue/bin. \
                          Your games, their saves and wine-pogue stay; launchers made for games keep needing it, so remove those first if you won't reinstall. \
                          Starting Pogue again installs it again."));
                theme::buttons(ui, |ui| {
                    if ui.button(RichText::new(t!("Remove")).color(theme::red(ui))).clicked() {
                        match selfinstall::uninstall() {
                            Ok(()) => self.banner(About::Topic("pogue"), Level::Info, t!("Pogue is no longer in the menu. This window keeps running until you close it.")),
                            Err(e) => self.banner(About::Topic("pogue"), Level::Error, e),
                        }
                        return Outcome::Close;
                    }
                    if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
                })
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
        ui.heading(t!("Install"));
        let info = match info {
            Ok(i) => i.clone(),
            Err(e) => {
                ui.colored_label(theme::red(ui), e);
                return if theme::buttons(ui, |ui| ui.button(t!("Close")).clicked()) { Outcome::Close } else { Outcome::Keep };
            }
        };
        ui.label(RichText::new(&info.display_name).size(theme::TITLE).title());
        ui.label(format!("{} {}", info.name, info.version));
        ui.add(egui::Label::new(RichText::new(path.display().to_string()).color(theme::dim(ui))).truncate());
        if is_file {
            ui.dim(t!("The package is unpacked once into your games folder, under \"Windows Store\"; the file itself isn't changed."));
        } else if self.settings.bring_in == crate::bringin::How::Keep {
            // (else the player is asked about the folder next, or has said what happens to it)
            ui.dim(t!("The folder is used where it is, only linked into the prefix, never changed: keep it there."));
        }
        let slot = install::slot_for(&info.version);
        if let Some(first) = existing.first() {
            ui.add_space(6.0);
            let ver = |a: &App| a.version.clone().unwrap_or_else(|| "?".into());
            let has_slot = existing.iter().any(|a| a.id() == format!("{}@{slot}", info.name));
            ui.label(if existing.len() == 1 { t!("{title} is set up already (version {version}).", title = self.title_of(first), version = ver(first)) }
                     else { tn!(existing.len(), "{title} is set up already, in {n} version.", "{title} is set up already, in {n} versions.", title = self.title_of(first)) });
            for (i, a) in existing.iter().enumerate() {
                theme::radio(ui, same, SameName::Replace(i), t!("Update {version} to this one, keeping its saves", version = ver(a)));
            }
            theme::radio(ui, same, SameName::AddVersion, if has_slot { t!("Set up version {slot} again from this", slot) }
                                                       else { t!("Add it as a new version, {slot}, ready beside the others: its own prefix, saves, settings and logs", slot) });
            if *same == SameName::AddVersion && !has_slot {
                ui.dim(t!("A new version is set up once, now, in a prefix of its own (a few hundred MB), so it starts without any setup."));
            }
        }
        if existing.is_empty() || matches!(*same, SameName::Replace(i) if existing.get(i).map(|a| a.home.is_none()).unwrap_or(true)) {
            super::check(ui, launcher, t!("Add a launcher to the applications menu and the desktop"));
        }
        theme::buttons(ui, |ui| {
            if ui.button(RichText::new(t!("Install")).bold()).clicked() {
                self.settings.install_launcher = *launcher;
                self.settings.save();
                let (path, info, existing, same, launcher) = (path.clone(), info.clone(), existing.to_vec(), *same, *launcher);
                // (an unpacked package's folder may go to the folder of games first)
                let given = if is_file { Vec::new() } else { vec![(path.clone(), crate::bringin::Hint::Store)] };
                self.bring(given, move |gui, now| {
                    let Some(path) = now(&path) else { return };
                    let (slot, home) = gui.plan_setup(&existing, &info.name, &info.version, Some(same));
                    let id = gui.queue_setup(path, info.name.clone(), slot, home, launcher, None);
                    gui.install_banner(id, &info.display_name, &info.version);
                });
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        })
    }

    fn found_dialog(&mut self, ui: &mut egui::Ui, items: &mut [(Found, bool)], launcher: &mut bool) -> Outcome {
        ui.heading(t!("Games found on this PC"));
        ui.label(t!("These aren't set up yet. Their files stay where they are and are only linked."));
        theme::scrolls(ui, 320.0, |ui| {
            for (f, on) in items.iter_mut() {
                let other = self.apps.iter().find(|a| a.name == f.info.name).map(|a| self.title_of(a));
                let label = match &other {
                    Some(t) => t!("{name} {version} — another version of {title}", name = f.info.display_name, version = f.info.version, title = t),
                    None => format!("{} {}", f.info.display_name, f.info.version),
                };
                theme::with_path(ui, &f.dir, |ui| super::check(ui, on, label));
            }
        });
        ui.dim(t!("Another version of an app that is already set up is added beside it, ready to play, with its own saves."));
        super::check(ui, launcher, t!("Add launchers to the applications menu and the desktop"));
        theme::buttons(ui, |ui| {
            let n = items.iter().filter(|(_, on)| *on).count();
            if ui.add_enabled(n > 0, egui::Button::new(RichText::new(t!("Add {n}", n)).bold())).clicked() {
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
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn iso_choose_dialog(&mut self, ui: &mut egui::Ui, insp: &iso::Inspection, choice: &mut usize, prefix: &mut String, title: &mut String,
                         launcher: &mut bool) -> Outcome {
        ui.heading(t!("Install from {file}", file = insp.mount.iso.file_name().unwrap_or_default().to_string_lossy()));
        if !insp.packages.is_empty() || !insp.folders.is_empty() {
            ui.label(t!("The disc holds a UWP package:"));
            for (p, info) in &insp.packages {
                if ui.button(t!("Install {name} {version} (package file)", name = info.display_name, version = info.version)).clicked() {
                    self.iso_install_package(insp, p.clone(), info.clone(), false, *launcher);
                    return Outcome::Close;
                }
            }
            for (d, info) in &insp.folders {
                if ui.button(t!("Copy {name} {version} to your folder of games and install it", name = info.display_name, version = info.version)).clicked() {
                    self.iso_install_package(insp, d.clone(), info.clone(), true, *launcher);
                    return Outcome::Close;
                }
            }
            ui.separator();
        }
        if !insp.installers.is_empty() {
            ui.label(t!("Run its installer, then set up what it installs:"));
            let was = *choice;
            egui::ComboBox::from_id_salt("exe").width(theme::full(ui))
                .selected_text(insp.installers.get(*choice).and_then(|p| p.strip_prefix(&insp.mount.dir).ok()).map(|p| p.display().to_string()).unwrap_or_default())
                .list(ui, |ui| {
                    for (i, p) in insp.installers.iter().enumerate() {
                        ui.selectable_value(choice, i, p.strip_prefix(&insp.mount.dir).unwrap_or(p).display().to_string());
                    }
                });
            // another installer: the shared prefix for its kind, chosen behind the scenes
            if *choice != was {
                if let Some(e) = insp.installers.get(*choice) {
                    *prefix = super::windows::new_prefix_for(self.settings.own_prefixes, title, e);
                }
            }
            theme::named(ui, t!("Game"), "", |ui| {
                let r = ui.add(egui::TextEdit::singleline(title).desired_width(f32::INFINITY).roomy());
                super::text_nav(ui, &r, title);
            });
            super::check(ui, launcher, t!("Add a launcher to the applications menu and the desktop"));
            ui.dim(t!("The installer opens in its own window. Install to its suggested folder; the game is found afterwards."));
        }
        theme::buttons(ui, |ui| {
            if !insp.installers.is_empty() && ui.button(RichText::new(t!("Run the installer")).bold()).clicked() {
                let exe = insp.installers[*choice].clone();
                let rt = self.rt.clone();
                let i2 = insp.clone();
                let p = PathBuf::from(prefix.trim());
                let t = title.clone();
                let l = *launcher;
                self.iso_job_started = true;
                self.jobs.queue(t!("Installing {title} from its disc", title = t), move |ctx| iso::run_installer(ctx, &rt, &i2, &exe, &p, &t, l));
                if !paths::is_shared_prefix(Path::new(prefix.trim())) {
                    self.state.created_prefixes.insert(format!("pending:{}", prefix.trim()), PathBuf::from(prefix.trim()));
                    self.state.save();
                }
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        })
    }

    fn iso_install_package(&mut self, insp: &iso::Inspection, src: PathBuf, info: PackageInfo, copy: bool, launcher: bool) {
        let rt = self.rt.clone();
        let i2 = insp.clone();
        self.iso_job_started = true;
        let existing: Vec<App> = self.apps.iter().filter(|a| a.name == info.name).cloned().collect();
        let (slot, home) = self.plan_setup(&existing, &info.name, &info.version, Some(SameName::AddVersion));
        self.jobs.queue(t!("Installing {title} from its disc", title = info.display_name), move |ctx| {
            let r = (|| -> Result<String, String> {
                let path = if copy {
                    let dest = crate::gamesdir::place(&paths::games_dir(), Some(crate::gamesdir::STORE)).join(util::slug(&info.display_name)).join(format!("{}_{}", info.name, info.version));
                    crate::gamesdir::ready(&paths::games_dir())?;
                    let _putting = crate::gamesdir::putting();
                    ctx.step(t!("Copying the package to {folder}", folder = dest.display()));
                    install::copy_package(ctx, &src, &dest)?;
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
        ui.heading(t!("Set up {title}", title = inst.title));
        self.state.created_prefixes.retain(|k, _| !k.starts_with("pending:"));
        if inst.candidates.is_empty() && inst.programs.is_empty() {
            ui.label(t!("The installer finished, but nothing it installed was found in its prefix: no UWP package (a folder with \
                      AppxManifest.xml), no new shortcut. Choose its folder."));
        } else {
            ui.label(t!("Found in the installer's prefix:"));
            let n = inst.candidates.len();
            for (i, c) in inst.candidates.iter().enumerate() {
                theme::with_path(ui, &c.dir, |ui| theme::radio(ui, choice, i, t!("{name} {version} (from {how})", name = c.info.display_name, version = c.info.version, how = c.how)));
            }
            for (i, p) in inst.programs.iter().enumerate() {
                theme::with_path(ui, &p.exe, |ui| theme::radio(ui, choice, n + i, t!("{name} (a Windows game, from {how})", name = p.name, how = p.how)));
            }
        }
        theme::buttons(ui, |ui| {
            if let Some(p) = choice.checked_sub(inst.candidates.len()).and_then(|i| inst.programs.get(i)) {
                if ui.button(RichText::new(t!("Add it")).bold()).clicked() {
                    // the name chosen for the game goes to the likeliest program (the game); another one it installed
                    // (a tool, an editor) keeps its own
                    let first = *choice == inst.candidates.len();
                    let title = if first || inst.programs.len() == 1 { inst.title.clone() } else { p.name.clone() };
                    let g = crate::wingames::WinGame { id: crate::wingames::new_id(&title), title, exe: p.exe.clone(), args: p.args.clone(),
                                                       workdir: p.workdir.clone(), prefix: inst.prefix.clone(),
                                                       created_prefix: !paths::is_shared_prefix(&inst.prefix),
                                                       // its disc, there as D: whenever it starts (wingames::run)
                                                       cd_image: inst.image.to_string_lossy().to_string(), began_on: Some(crate::wingames::OURS.into()), ..Default::default() };
                    self.queue_win_add(g, inst.launcher);
                    return Outcome::Close;
                }
            }
            if let Some(c) = inst.candidates.get(*choice) {
                if ui.button(RichText::new(t!("Set it up")).bold()).clicked() {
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
            if ui.button(t!("Choose a package folder…")).clicked() {
                self.pick(Pick::InstalledFolder(inst.clone()));
                return Outcome::Close;
            }
            if ui.button(t!("Choose a program…")).on_hover_text(t!("For a regular Windows game: its .exe")).clicked() {
                let w = crate::wingames::Installed { title: inst.title.clone(), prefix: inst.prefix.clone(), programs: inst.programs.clone(),
                                                     // (a disc's installer runs on wine-pogue)
                                                     runner: crate::wingames::Runner::Default, began_on: Some(crate::wingames::OURS.into()), launcher: inst.launcher,
                                                     created: !paths::is_shared_prefix(&inst.prefix),
                                                     cd_image: inst.image.to_string_lossy().to_string() };
                self.pick(Pick::WinProgramIn(w));
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() {
                crate::iso::forget_disc(&inst.image);
                if !paths::is_shared_prefix(&inst.prefix) {
                    self.banner(About::File(inst.prefix.clone()), Level::Info, t!("The installer's prefix is still in {folder}; delete it if you don't need it.", folder = inst.prefix.display()));
                }
                return Outcome::Close;
            }
            Outcome::Keep
        })
    }

    fn uninstall_dialog(&mut self, ui: &mut egui::Ui, app: &App, boxes: &mut Boxes) -> Outcome {
        let title = self.title_of(app);
        ui.heading(t!("Uninstall {title}?", title));
        ui.label(t!("Removes what wine-pogue set up for it: its links in the prefix, its registrations, launchers, settings, and the copies it unpacked from package files."));
        let versions = if app.home.is_some() { 1 } else { app.versions.len() };
        let saves = if versions > 1 { tn!(versions, "Also move the saves and settings of all {n} version to the Trash", "Also move the saves and settings of all {n} versions to the Trash") }
                    else { t!("Also move its saves and settings to the Trash").to_string() };
        self.removal_boxes(ui, &title, boxes, &saves);
        if self.steam_state(app) {
            ui.label(t!("Its Steam shortcut is removed too (Steam must be closed)."));
        }
        ui.add_space(8.0);
        self.remove_buttons(ui, app, boxes, t!("Uninstall"))
    }

    /// The buttons of the windows that remove a whole game.
    pub(super) fn remove_buttons(&mut self, ui: &mut egui::Ui, app: &App, boxes: &Boxes, remove: &str) -> Outcome {
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.is_running(app), egui::Button::new(RichText::new(remove).color(theme::red(ui))))
                .on_disabled_hover_text(t!("Close the game first")).clicked() {
                self.remove_game(app, None, boxes);
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    fn file_types_dialog(&mut self, ui: &mut egui::Ui, conflicts: &mut [(crate::assoc::Conflict, bool)]) -> Outcome {
        ui.heading(t!("Which version opens these files?"));
        ui.label(t!("A game you added opens file types that another one opens already. Tick the ones the new one should open instead; the rest stay as they are. You can change any of them later in Settings."));
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(300.0).show(ui, |ui| super::in_view(ui, |ui| {
            let mut last = String::new();
            for (c, take) in conflicts.iter_mut() {
                let head = t!("{new} instead of {owner}", new = c.new_label, owner = c.owner_label);
                if head != last {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&head).bold());
                    last = head;
                }
                let what = if crate::assoc::is_scheme(&c.key) { t!("{scheme}// links", scheme = c.key) } else { t!("{extension} files", extension = c.key) };
                super::check(ui, take, what);
            }
        }));
        theme::buttons(ui, |ui| {
            if ui.button(RichText::new(t!("Apply")).bold()).clicked() {
                for (c, take) in conflicts.iter() {
                    if *take {
                        self.state.file_owners.insert(c.key.clone(), c.new_id.clone());
                    }
                }
                self.state.save();
                self.apply_file_types();
                return Outcome::Close;
            }
            if ui.button(t!("Keep them all as they are")).clicked() { Outcome::Close } else { Outcome::Keep }
        })
    }

    fn file_types_settings(&mut self, ui: &mut egui::Ui) {
        theme::headline(ui, t!("Windows programs"));
        let before = self.settings.wine_default;
        super::check(ui, &mut self.settings.wine_default, t!("Open Windows programs (.exe, .msi) with wine-pogue"));
        ui.dim(t!("Double-clicking one on the desktop runs it with wine-pogue's Wine, in a Wine prefix kept for these \
                (~/.local/share/pogue/prefixes/default)."));
        if before != self.settings.wine_default {
            self.settings.save();
            selfinstall::set_wine_default(self.settings.wine_default);
        }
        self.android_files_settings(ui);
        theme::headline(ui, t!("File types and links"));
        ui.dim(t!("Games that open files or links (a save file, a game's own link scheme) can be the desktop's app for them."));
        let before = self.settings.register_file_types;
        super::check(ui, &mut self.settings.register_file_types, t!("Open them with their apps from the desktop"));
        if before != self.settings.register_file_types {
            self.settings.save();
            self.apply_file_types();
        }
        if self.handled.is_empty() {
            ui.dim(t!("None of your apps declares file types or links."));
            return;
        }
        ui.dim(t!("What each app's manifest says it opens. The app starts with the file or link, as it does on Windows."));
        let handled = self.handled.clone();
        let known = self.known_types.clone();
        let mut changed = false;
        // the list takes the rest of the section's height (the settings' own scroll area is its clip)
        let rest = (ui.clip_rect().bottom() - ui.cursor().top() - 14.0).max(170.0);
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(rest).auto_shrink([false, true]).id_salt("filetypes").show(ui, |ui| super::in_view(ui, |ui| {
            egui::Grid::new("filetypes_grid").num_columns(2).spacing([14.0, 7.0]).show(ui, |ui| {
                for (key, h) in &handled {
                    let name = if crate::assoc::is_scheme(key) { format!("{key}//") } else { key.clone() };
                    let tip = if known.as_ref().map(|k| k.knows(key)).unwrap_or(false) { t!("{description} (another app opens this already)", description = h.description) } else { h.description.clone() };
                    ui.label(RichText::new(name).monospace()).on_hover_text(tip);
                    let cur = self.state.file_owners.get(key).cloned().unwrap_or_default();
                    let cur_label = h.decls.iter().find(|d| d.app_id == cur).map(|d| d.label.clone()).unwrap_or_else(|| t!("Nobody").into());
                    let mut chosen = cur.clone();
                    egui::ComboBox::from_id_salt(("owner", key)).selected_text(cur_label).width(theme::fits(ui, 260.0)).list(ui, |ui| {
                        ui.selectable_value(&mut chosen, String::new(), t!("Nobody (leave it to the desktop)"));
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

    pub(super) fn sources_settings(&mut self, ui: &mut egui::Ui) {
        theme::headline(ui, t!("Games from other launchers"));
        ui.dim(t!("Tick a launcher to show the games it has installed in the library: the list keeps itself up to date. They start through the launcher, without its window."));
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            for s in crate::others::Source::LAUNCHERS {
                let n = self.other_apps.iter().filter(|a| a.other_source() == Some(s)).count();
                let mut on = self.settings.sources_on.iter().any(|o| o == s.key());
                let label = if on && n > 0 { format!("{} ({n})", crate::i18n::tr(s.label())) } else { crate::i18n::tr(s.label()).to_string() };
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

    fn settings_dialog(&mut self, ui: &mut egui::Ui, section: &mut usize) -> Outcome {
        // a close button at the top right, as Done
        let close = ui.horizontal(|ui| {
            ui.heading(t!("Settings"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| super::close_button(ui, t!("Close the settings")).clicked()).inner
        }).inner;
        if close {
            return self.settings_done();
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
        let gap = ui.spacing().item_spacing.y;
        let height = (theme::room(ui.ctx()).y - 2.0 * theme::HIGH - 3.0 * gap - 4.0).clamp(160.0, 600.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
        // (as wide as the longest of their names)
        let font = egui::FontId::new(theme::LARGE, egui::TextStyle::Button.resolve(ui.style()).family);
        let width_of = |ui: &egui::Ui, text: &str| ui.painter().layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE).size().x;
        let icons = SECTIONS.iter().map(|(icon, _)| width_of(ui, icon)).fold(0.0, f32::max).ceil();
        let longest = SECTIONS.iter().map(|(_, name)| width_of(ui, crate::i18n::tr(name))).fold(0.0, f32::max);
        let list_w = (icons + 10.0 + longest.ceil() + 2.0 * theme::BUTTON_PAD.x + 1.0).clamp(206.0, 270.0);
        let list_rect = egui::Rect::from_min_size(rect.min, egui::vec2(list_w, height));
        // the settings well clear of the line between: 28 points on its right
        let body_rect = egui::Rect::from_min_max(egui::pos2(rect.min.x + list_w + 40.0, rect.min.y), rect.max);
        ui.painter().vline(rect.min.x + list_w + 12.0, rect.y_range(), ui.visuals().widgets.noninteractive.bg_stroke);
        let mut list = ui.new_child(egui::UiBuilder::new().max_rect(list_rect).layout(egui::Layout::top_down_justified(egui::Align::Min)));
        // (all of them, also in a low window)
        let high = (height / SECTIONS.len() as f32 - 4.0).min(42.0);
        list.spacing_mut().item_spacing.y = 4.0;
        list.spacing_mut().button_padding.y = 2.0;
        list.spacing_mut().interact_size.y = high;
        let chosen = *section;
        let mut picked = None;
        // the arrows or Tab (not a click) moved onto another section: it's shown
        let by_keys = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::new(super::FOCUS_MOVED))).unwrap_or(false);
        let mut tab = |list: &mut egui::Ui, i: usize| {
            let (icon, name) = SECTIONS[i];
            // (as wide without its frame as with it, so that the words stand under each other)
            if i != chosen {
                list.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
            }
            let r = list.add(theme::choice("", i == chosen).min_size(egui::vec2(list_w, high)));
            // (their pictures aren't all as wide: each in the middle of a column, and the names begin at one line)
            let name = crate::i18n::tr(name);
            r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, i == chosen, name));
            let color = if i == chosen { list.visuals().selection.stroke.color } else { list.style().interact(&r).text_color() };
            let (left, middle) = (r.rect.left() + theme::BUTTON_PAD.x, r.rect.center().y);
            list.painter().text(egui::pos2(left + icons / 2.0, middle), egui::Align2::CENTER_CENTER, icon, font.clone(), color);
            let mut text = egui::text::LayoutJob::simple_singleline(name.to_string(), font.clone(), color);
            text.wrap = egui::text::TextWrapping::truncate_at_width(r.rect.right() - left - icons - 10.0 - theme::BUTTON_PAD.x);
            let text = list.fonts(|f| f.layout_job(text));
            list.painter().galley(egui::pos2(left + icons + 10.0, middle - text.size().y / 2.0), text, color);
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
        // (for pictures of what is further down)
        let down = std::env::var("POGUE_TEST_SCROLL").ok().and_then(|v| v.parse::<f32>().ok());
        match down {
            Some(d) => egui::ScrollArea::vertical().vertical_scroll_offset(d),
            None => egui::ScrollArea::vertical(),
        }.drag_to_scroll(false).max_height(height).auto_shrink([false, false]).id_salt(("settings_scroll", chosen))
            .show(&mut body, |ui| super::in_view(ui, |ui| {
                match chosen {
                    0 => self.general_settings(ui),
                    1 => self.library_settings(ui),
                    2 => self.profile_settings(ui),
                    3 => self.update_settings(ui),
                    4 => self.file_types_settings(ui),
                    5 => self.network_settings(ui),
                    6 => self.playstation_settings(ui),
                    7 => self.advanced_settings(ui),
                    #[cfg(feature = "dev")]
                    9 => self.dev_settings(ui),
                    _ => self.about_settings(ui),
                }
            }));
        for i in chosen + 1..SECTIONS.len() {
            tab(&mut list, i);
        }
        if let Some(i) = picked {
            *section = i;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new(t!("Done")).bold()).clicked() {
                return self.settings_done();
            }
            ui.dim(t!("Shoulder buttons or Ctrl+Tab: another section"));
            Outcome::Keep
        }).inner
    }

    fn general_settings(&mut self, ui: &mut egui::Ui) {
        theme::headline(ui, t!("Language"));
        let before = self.settings.language.clone();
        let shown = |l: &crate::i18n::Language| if l.code == "en" { l.name.to_string() } else { format!("{} ({})", l.name, l.english) };
        let os = crate::i18n::os_language().and_then(|c| crate::i18n::LANGUAGES.iter().find(|l| l.code == c)).map(shown)
            .unwrap_or_else(|| "English".into()); // not translated: the language's own name
        let selected = match &self.settings.language {
            Some(c) => crate::i18n::LANGUAGES.iter().find(|l| &l.code == c).map(shown).unwrap_or_else(|| c.clone()),
            None => t!("The system's ({language})", language = os),
        };
        egui::ComboBox::from_id_salt("language").selected_text(selected).width(theme::fits(ui, 280.0)).list(ui, |ui| {
            ui.selectable_value(&mut self.settings.language, None, t!("The system's ({language})", language = os));
            for l in crate::i18n::LANGUAGES {
                ui.selectable_value(&mut self.settings.language, Some(l.code.to_string()), shown(l));
            }
        });
        if before != self.settings.language {
            crate::i18n::set(self.settings.language.as_deref());
            super::fonts::language_changed(ui.ctx());
            self.settings.save();
        }
        theme::headline(ui, t!("Appearance"));
        let before = self.settings.theme;
        ui.horizontal(|ui| {
            theme::radio(ui, &mut self.settings.theme, crate::settings::Theme::System, t!("Follow the desktop"));
            theme::radio(ui, &mut self.settings.theme, crate::settings::Theme::Light, t!("Light"));
            theme::radio(ui, &mut self.settings.theme, crate::settings::Theme::Dark, t!("Dark"));
        });
        if before != self.settings.theme {
            theme::choose(ui.ctx(), self.settings.theme);
            self.settings.save();
        }
        super::check(ui, &mut self.settings.backdrop_art, t!("Give the sidebar the selected game's colours"));
        super::check(ui, &mut self.settings.live_tiles, t!("Live tiles"))
            .on_hover_text(t!("Cards show what UWP apps put on their tiles, as the Start menu would: their news, weather, \
                            messages and badges, turning over every few seconds. Off: the app's logo."));
        ui.add_enabled_ui(self.settings.live_tiles, |ui| {
            ui.indent("tile-web", |ui| {
                super::check(ui, &mut self.settings.tile_web, t!("Fetch tile updates from the web"))
                    .on_hover_text(t!("Some apps give their tiles a web address to update from, every half hour or more. While Pogue is \
                                    open it fetches them (once when it starts, then at the interval the app asked for), and \
                                    the pictures tiles show from the web. Off: tiles show only what the apps sent themselves."));
            });
        });
        super::check(ui, &mut self.settings.reduce_motion, t!("Reduce motion"))
            .on_hover_text(t!("Tiles change without sliding."));
        theme::headline(ui, t!("Library and playing"));
        super::check(ui, &mut self.settings.show_hidden, t!("Show hidden apps in the library"));
        super::check(ui, &mut self.settings.install_launcher, t!("Add new games to the applications menu"))
            .on_hover_text(t!("The choice the install dialog starts with"));
        super::check(ui, &mut self.settings.own_prefixes, t!("Each app gets its own prefix"))
            .on_hover_text(t!("Games and apps added from now on each get a Wine prefix of their own, rather than sharing one. Each takes a few hundred MB more, and exports of them are cleaner."));
        if !self.settings.update_prefixes_now {
            ui.dim(t!("After a wine-pogue update, each game's prefix is updated the next time you start that game, so that start takes longer."));
        }
        super::check(ui, &mut self.settings.minimize_while_playing, t!("Minimise while a game runs"))
            .on_hover_text(t!("Off, Pogue stays behind the game, with no glimpse of the desktop while it starts or closes. \
                            Either way it comes to the front again when the game closes."));
        super::check(ui, &mut self.settings.home_with_steam, t!("The Xbox or PS button also opens the in-game menu when Steam is running"));
        super::check(ui, &mut self.settings.fullscreen_games, t!("Start games fullscreen while Pogue is fullscreen"))
            .on_hover_text(t!("Also games with \"Start in a window\" ticked. Menu launchers and Steam still use the game's own setting."));
        self.login_settings(ui);
        ui.add_space(6.0);
        self.location_settings(ui);
        theme::headline(ui, t!("Crash reports and analytics"));
        if crate::arcade::is_on() {
            ui.dim(t!("In arcade mode, crash reports go to Pogue Manager. From there you can send them to Pogue's developer."));
        } else if super::check(ui, &mut self.settings.auto_submit_reports, t!("Send crash reports to the developer automatically")).changed() {
            self.settings.save();
        }
        ui.horizontal(|ui| {
            if super::check(ui, &mut self.settings.analytics, t!("Send analytics each time Pogue opens"))
                .on_hover_text(analytics_about()).changed() {
                self.settings.save();
                crate::analytics::send_if_on();
            }
            if ui.button(t!("Show what's sent")).on_hover_text(t!("Opens what analytics would send now, in your text editor")).clicked() {
                show_analytics();
            }
        });
    }

    fn login_settings(&mut self, ui: &mut egui::Ui) {
        use crate::autostart::{self, PLAYER};
        // (arcade mode always does)
        if crate::arcade::is_on() || crate::util::game_mode() {
            return;
        }
        if super::check(ui, &mut self.settings.keep_running, t!("Keep running when closed"))
            .on_hover_text(t!("Pogue stays without its window, with an icon beside the clock where the desktop has a place for one: for updates, and for invites if other players see you. It uses very little then.")).changed() {
            self.settings.save();
        }
        if super::check(ui, &mut self.settings.tray_icon, t!("Show an icon beside the clock"))
            .on_hover_text(t!("Without it, start Pogue again to have its window back when it keeps running after you close it.")).changed() {
            self.settings.save();
        }
        let mut on = super::lately(ui.ctx(), "autostart", || autostart::is_on(PLAYER));
        if super::check(ui, &mut on, t!("Start Pogue when you log in")).changed() {
            if let Err(e) = autostart::set(PLAYER, on) {
                self.banner(About::Topic("autostart"), Level::Error, e);
            }
        }
        if on && crate::background::stays(&self.settings) {
            ui.indent("login-quiet", |ui| {
                if super::check(ui, &mut self.settings.login_quiet, t!("Without its window"))
                    .on_hover_text(t!("Pogue opens from its icon beside the clock, or when you start it.")).changed() {
                    self.settings.save();
                }
            });
        }
    }

    /// The offline Microsoft and Xbox player every game sees: name, picture, Minecraft skin, and what games may do
    /// (parental controls).
    fn profile_settings(&mut self, ui: &mut egui::Ui) {
        ui.dim(t!("Games see you signed in to this Microsoft and Xbox account. Nothing reaches Microsoft: wine-pogue answers for it. Used from each game's next start."));
        theme::headline(ui, t!("Gamertag"));
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.settings.gamertag).desired_width(260.0).char_limit(crate::util::GAMERTAG_MAX)
                .hint_text(crate::util::default_gamertag()).roomy());
            super::text_nav(ui, &r, &self.settings.gamertag);
            if r.lost_focus() {
                self.settings.save();
            }
            ui.dim(t!("Empty: your first name"));
        });
        ui.dim(t!("Your Microsoft account's display name and your Minecraft LAN name too: up to 15 letters, numbers and spaces, not starting with a number."));
        ui.dim(t!("Accented letters and other alphabets take more room, so fewer of them fit."));
        let typed = self.settings.gamertag.trim();
        let seen = crate::util::clean_gamertag(typed);
        if !typed.is_empty() && seen != typed {
            let name = if seen.is_empty() { crate::util::default_gamertag() } else { seen };
            ui.colored_label(theme::warn(ui), t!("Games will see {name}.", name));
        }
        theme::headline(ui, t!("Profile picture"));
        ui.horizontal(|ui| {
            if let Some(p) = self.settings.gamerpic_file() {
                let (r, _) = ui.allocate_exact_size(egui::vec2(96.0, 96.0), egui::Sense::hover());
                egui::Image::new(super::file_uri(&p)).corner_radius(8.0).paint_at(ui, r);
            }
            ui.vertical(|ui| {
                if ui.button(t!("Choose a picture…")).clicked() {
                    self.pick(Pick::Gamerpic);
                }
                if self.settings.gamerpic.is_some() && ui.button(t!("Use Pogue's logo")).clicked() {
                    if let Some(p) = self.settings.gamerpic.take() {
                        ui.ctx().forget_image(&super::file_uri(&p));
                        let _ = std::fs::remove_file(&p);
                    }
                    self.settings.save();
                }
                ui.dim(if self.settings.gamerpic.is_some() { t!("Your picture, made square.") } else { t!("Pogue's logo, until you choose one.") });
            });
        });
        ui.add_space(6.0);
        self.visible_settings(ui);
        self.skin_settings(ui);
        theme::headline(ui, t!("Parental controls"));
        ui.dim(t!("What games may do online. Games that check Xbox Live's privileges (most do) follow these: switched off, they act as for a child's account."));
        for p in crate::settings::PRIVILEGES {
            let mut allowed = !self.settings.denied.iter().any(|d| d == p.key);
            if super::check(ui, &mut allowed, crate::i18n::tr(p.label)).on_hover_text(crate::i18n::tr(p.about)).changed() {
                self.settings.denied.retain(|d| d != p.key);
                if !allowed {
                    self.settings.denied.push(p.key.to_string());
                }
                self.settings.save();
            }
        }
        ui.horizontal(|ui| {
            if ui.button(t!("Allow everything")).clicked() {
                self.settings.denied.clear();
                self.settings.save();
            }
            if ui.button(t!("Allow nothing")).clicked() {
                self.settings.denied = crate::settings::PRIVILEGES.iter().map(|p| p.key.to_string()).collect();
                self.settings.save();
            }
        });
    }

    /// The Minecraft skin: its picture from the front, choosing and removing it, and its arms.
    fn skin_settings(&mut self, ui: &mut egui::Ui) {
        theme::headline(ui, t!("Minecraft skin"));
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(96.0, 192.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 8.0, theme::tile(ui));
            if let Some(tex) = self.skin_preview(ui.ctx()) {
                // whole multiples of the skin's pixels, so they stay square
                let size = tex.size_vec2();
                let scale = (r.width() / size.x).min(r.height() / size.y).floor().max(1.0);
                let at = egui::Rect::from_center_size(r.center(), size * scale);
                ui.painter().image(tex.id(), at, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
            }
            ui.vertical(|ui| {
                if ui.button(t!("Choose a skin…")).clicked() {
                    self.pick(Pick::McSkin);
                }
                if self.settings.mc_skin.is_some() && ui.button(t!("Remove the skin")).clicked() {
                    if let Some(p) = self.settings.mc_skin.take() {
                        let _ = std::fs::remove_file(&p);
                    }
                    self.skin_texture = None;
                    self.settings.save();
                }
                if self.settings.skin_file().is_some() {
                    ui.horizontal(|ui| {
                        ui.label(t!("Arms:"));
                        let before = self.settings.mc_skin_model;
                        theme::radio(ui, &mut self.settings.mc_skin_model, crate::skin::Model::Classic, t!("Classic"));
                        theme::radio(ui, &mut self.settings.mc_skin_model, crate::skin::Model::Slim, t!("Slim"));
                        if before != self.settings.mc_skin_model {
                            self.settings.save();
                        }
                    });
                } else {
                    ui.dim(t!("No skin chosen: the game's own."));
                }
                ui.dim(t!("A PNG of 64×64, 64×32 or 128×128 pixels."));
            });
        });
    }

    /// The skin's front view as a texture, made again when the skin or its arms change.
    fn skin_preview(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let path = self.settings.skin_file()?;
        let model = self.settings.mc_skin_model;
        if self.skin_texture.as_ref().is_none_or(|(m, _)| *m != model) {
            let tex = crate::skin::read(&path).map(|skin| {
                let v = crate::skin::front_view(&skin, model);
                let size = [v.width() as usize, v.height() as usize];
                ctx.load_texture("skin-preview", egui::ColorImage::from_rgba_unmultiplied(size, v.as_raw()), egui::TextureOptions::NEAREST)
            });
            self.skin_texture = Some((model, tex));
        }
        self.skin_texture.as_ref().and_then(|(_, t)| t.clone())
    }

    fn update_settings(&mut self, ui: &mut egui::Ui) {
        if crate::arcade::is_on() {
            ui.label(t!("In arcade mode this computer only looks for updates when you press Check for updates. The control app installs them on every computer at once."));
            ui.add_space(6.0);
        }
        theme::headline(ui, "Pogue"); // not translated: product name
        super::check(ui, &mut self.settings.auto_update_self, t!("Install new versions of Pogue and restart into them"));
        if !crate::arcade::is_on() {
            ui.dim(t!("Off: you're asked first. Updates are looked for when Pogue (or a game from its launchers) starts, and once a day after that. While Pogue's window is open those are always offered first; while only its icon is there they are installed without a word."));
        }
        theme::headline(ui, "wine-pogue"); // not translated: product name
        if let Some(folder) = crate::runtime::custom_dir(&self.settings) {
            ui.dim(t!("Pogue uses your own wine-pogue folder and never updates it: {folder}", folder = folder.display()));
            // (not when WINE_UWP_DIR names it: that isn't Pogue's to change)
            if self.settings.custom_runtime.as_ref() == Some(&folder) && ui.button(t!("Use the downloaded wine-pogue instead")).clicked() {
                self.leave_custom_runtime();
            }
        }
        super::check(ui, &mut self.settings.auto_update_runtime, t!("Install wine-pogue updates automatically"))
            .on_hover_text(t!("New releases download in the background and are put in place once no game is running."));
        super::check(ui, &mut self.settings.update_prefixes_now, t!("After wine-pogue is updated, update every game's prefix at once"))
            .on_hover_text(format!("{}\n\n{}", t!("Off: each game's prefix is updated as it next starts, which makes that start slower once. On: all of them are updated right after the update. While only Pogue's icon is there they always are, one after the other, with everything else going first."),
                                   t!("While this is off and \"Each app gets its own prefix\" is on, only the prefixes that games share are updated without a game starting.")));
        theme::headline(ui, t!("Pre-releases"));
        let before = self.settings.prereleases;
        super::check(ui, &mut self.settings.prereleases, t!("Update to pre-releases of Pogue and wine-pogue too"))
            .on_hover_text(t!("Test versions, published before a release: newer, but they may have problems. Off again, you stay on the version you have until a release is newer."));
        if before != self.settings.prereleases {
            self.settings.save();
        }
        ui.add_space(6.0);
        ui.label(t!("Pogue {version} · {wine}", version = selfinstall::version(),
                    wine = self.rt_version.as_ref().map(|v| format!("wine-{v}")).unwrap_or_else(|| t!("wine-pogue not installed").into())));
        ui.horizontal(|ui| {
            let checking = self.checking_for_updates();
            if ui.add_enabled(!checking, egui::Button::new(t!("Check for updates"))).on_hover_text(t!("Look for new versions of Pogue and wine-pogue now")).clicked() {
                self.settings.save();
                self.check_for_updates();
            }
            if checking {
                super::shade::turning(ui, None);
                ui.dim(t!("Checking…"));
            }
        });
        theme::headline(ui, t!("What games run on"));
        self.updates_inline(ui);
        ui.add_space(6.0);
        self.runners_settings(ui);
        ui.add_space(6.0);
        if let Some(r) = self.check_result.clone() {
            if r.error {
                ui.colored_label(theme::warn(ui), &r.text);
            } else {
                ui.label(&r.text);
            }
            ui.horizontal(|ui| {
                if let Some(rel) = r.pogue {
                    if ui.button(t!("Update Pogue to {version}", version = rel.tag_name)).clicked() {
                        self.update_self(rel);
                        self.check_result = None;
                    }
                }
                if let Some(rel) = r.wine {
                    if ui.button(t!("Update to wine-{version}", version = rel.tag_name)).clicked() {
                        self.update_runner_in_background(rel);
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
                ui.label(RichText::new(paths::NAME).title().size(theme::BANNER));
                ui.label(t!("Version {v}", v = selfinstall::version()));
                ui.dim(t!("by {author}", author = "Geoff Woollams"));
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.hyperlink_to(t!("{product} on GitHub", product = "Pogue"), "https://github.com/geoffwoollams/pogue");
            ui.dim("·");
            if ui.link(t!("Show the tutorial again")).clicked() {
                self.asks.push_back(Dialog::Tutorial(Box::new(super::tutorial::TutorialForm::new(false))));
            }
            ui.dim("·");
            ui.hyperlink_to(t!("{product} on GitHub", product = "wine-pogue"), "https://github.com/geoffwoollams/wine-pogue");
        });
        ui.add_space(4.0);
        ui.label(t!("wine-pogue: {version} ({folder})", version = self.rt_version.as_ref().map(|v| format!("wine-{v}")).unwrap_or_else(|| t!("not installed").into()),
                    folder = self.rt.dir.display()));
        ui.dim(t!("Pogue is installed in {folder}.", folder = paths::installed_exe().parent().map(|p| p.display().to_string()).unwrap_or_default()));
        if selfinstall::is_installed() && ui.button(t!("Remove Pogue from this computer…")).clicked() {
            self.dialog = Some(Dialog::ConfirmRemoveSelf);
        }
    }

    /// Back from a wine-pogue folder of the player's own (`custom_runtime` in settings.json) to the one Pogue downloads.
    fn leave_custom_runtime(&mut self) {
        self.settings.custom_runtime = None;
        self.settings.save();
        self.rt = crate::runtime::Runtime::current(&self.settings);
        self.rt_version = self.rt.wine_version();
        self.apps.clear();
        self.apps_rev += 1;
        self.reload_apps(None);
        self.start_checks(true);
    }

    /// Done (or the close button): everything is saved.
    fn settings_done(&mut self) -> Outcome {
        self.settings.save();
        Outcome::Close
    }
}


/// What analytics send, for the player: the tooltip of their switch in Settings and on the first start's page.
pub fn analytics_about() -> String {
    t!("This computer (its kind, system, graphics drivers, screens and controllers), the settings you changed, and the games \
        set up in Pogue: their names, which version, how often and how long they were played, and how they last ran. Never \
        your name or files: your home folder is sent as ~, and this computer as a code made from its ID, not the ID itself. \
        It shows the developer what to fix and support next.").to_string()
}

/// Write what analytics would send now to a file and open it (in the background: the games' programs are read).
pub fn show_analytics() {
    std::thread::spawn(|| {
        let body = crate::analytics::body();
        let f = crate::paths::gui_cache().join("analytics-preview.json");
        if std::fs::write(&f, serde_json::to_string_pretty(&body).unwrap_or_default()).is_ok() {
            crate::util::open_path(&f);
        }
    });
}
