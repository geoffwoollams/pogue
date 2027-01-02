//! Everything that can be done with a game, in one list: the library's right-click menu, and the game menu window that
//! the keyboard (Space, Shift+F10) and a controller (X, Y or Start) open, moved through with the arrows and Enter.
use super::notes::About;
use super::Dim;
use super::dialogs::Dialog;
use super::{Gui, Level, Pick};
use crate::apps::{App, AppOptions};
use crate::{play, playable, steam, util};
use eframe::egui;

/// The options a game menu can switch: the sidebar has the rest (environment variables, add-ons).
pub fn option_checks(ui: &mut egui::Ui, opts: &mut AppOptions, all: crate::netlimit::Net) {
    let mangohud = super::have(ui.ctx(), "mangohud");
    let gamemode = super::have(ui.ctx(), "gamemoderun");
    super::check(ui, &mut opts.windowed, t!("Start in a window"))
        .on_hover_text(t!("Games start full screen: this starts it in a window instead. Its title bar's button switches either way."));
    super::check(ui, &mut opts.dxvk_hud, t!("Show the frame rate (DXVK)"));
    super::pointer_choice(ui, &mut opts.pointer);
    super::check(ui, &mut opts.offline, t!("Report no internet connection to the app"))
        .on_hover_text(t!("The app is told it's offline, but can still connect"));
    let suggested = opts.net_suggested();
    super::net_choice(ui, &mut opts.net, suggested, all);
    super::check(ui, &mut opts.block_ads, t!("Block ads"))
        .on_hover_text(t!("Ad servers can't be reached, so the app's ads don't load (as when offline)"));
    let mut phone = opts.phone.unwrap_or(opts.phone_default);
    if super::check(ui, &mut phone, t!("Phone window (Windows 10 Mobile)"))
        .on_hover_text(t!("A portrait phone-sized window whose title bar is the phone's status bar, and the app is told it runs on a \
                        phone. On by itself for Windows Phone 8.1 and Windows 10 Mobile apps."))
        .changed() {
        opts.phone = (phone != opts.phone_default).then_some(phone);
    }
    ui.add_enabled(mangohud || opts.mangohud, super::Check::new(&mut opts.mangohud, t!("MangoHud overlay")))
        .on_disabled_hover_text(t!("MangoHud isn't installed"));
    ui.add_enabled(gamemode || opts.gamemode, super::Check::new(&mut opts.gamemode, t!("GameMode")))
        .on_disabled_hover_text(t!("GameMode (gamemoderun) isn't installed"));
}

/// A Store app, or a Windows game Pogue installed itself; a launcher's games need their launcher, and an Android game
/// its Android (1.3 GB, with this computer's system set up for it), which no folder of its own can carry.
pub(super) fn can_export(app: &crate::apps::App) -> bool {
    app.is_uwp() || app.other_source() == Some(crate::others::Source::Windows)
}

impl Gui {
    /// Save the app's options if they changed (they are saved as they change).
    pub(super) fn commit_options(&mut self) {
        let Some((file, opts, saved)) = self.options.as_mut() else { return };
        if opts == saved {
            return;
        }
        let about = About::Options(file.display().to_string());
        match opts.save(file) {
            Ok(()) => {
                *saved = opts.clone();
                self.withdraw(&about);
            }
            Err(e) => {
                let msg = t!("Couldn't save the options: {error}", error = e);
                self.banner(about, Level::Error, msg);
            }
        }
    }

    /// Open the game menu window for the selected game.
    pub(super) fn open_game_menu(&mut self) {
        if let Some(a) = self.selected_app().cloned() {
            self.menu_focus_first = true;
            self.dialog = Some(Dialog::GameMenu { app: a });
        }
    }

    fn turn_hidden(&mut self, a: &App) {
        let hidden = self.settings.hidden.contains(&a.id());
        if hidden { self.settings.hidden.retain(|n| n != &a.id()) } else { self.settings.hidden.push(a.id()) }
        self.settings.save();
    }

    /// The game's actions. In the right-click menu (`popup`) the options are a submenu; in the game menu window they
    /// are listed, and the first entry takes the keyboard focus. True once an action ran that closes the menu.
    pub(super) fn game_actions(&mut self, ui: &mut egui::Ui, a: &App, popup: bool) -> bool {
        let mut focus_first = !popup && std::mem::take(&mut self.menu_focus_first);
        let mut item = |ui: &mut egui::Ui, enabled: bool, text: &str| -> bool {
            let r = ui.add_enabled(enabled, egui::Button::new(text));
            if focus_first && enabled {
                r.request_focus();
                focus_first = false;
            }
            if r.gained_focus() {
                r.scroll_to_me(None);
            }
            r.clicked()
        };
        let section = |ui: &mut egui::Ui, text: &str| {
            if !popup {
                ui.add_space(4.0);
                ui.dim(text);
            } else {
                ui.separator();
            }
        };

        self.look_at_pads(a);
        // (what can't be played has no files that could be opened or sent, either)
        let why = playable::why(a);
        let on = why.is_none();
        if why == Some(playable::Why::Extras) {
            let hidden = self.settings.hidden.contains(&a.id());
            if item(ui, true, if hidden { t!("Show in the library") } else { t!("Hide from the library") }) {
                self.turn_hidden(a);
                return true;
            }
            if item(ui, true, t!("Details…")) {
                self.dialog = Some(self.details_dialog_for(a));
                return true;
            }
            if item(ui, true, t!("Remove…")) {
                self.dialog = Some(super::dialogs::uninstall(self, a));
                return true;
            }
            return false;
        }
        if !a.broken() {
            for (n, key) in self.copies_running(a) {
                if item(ui, true, &t!("■  Stop player {n}'s game", n)) {
                    play::stop(&key);
                    return true;
                }
            }
            if self.is_running(a) {
                if a.other_source() != Some(crate::others::Source::Android) && item(ui, true, t!("⬈  Focus")) {
                    let key = a.play_key();
                    std::thread::spawn(move || play::focus(&key));
                    return true;
                }
                // a booted Windows shuts down, and is offered Force quit when it hasn't after a while
                let key = a.play_key();
                match play::stop_state(&key) {
                    play::StopState::ForceQuit => {
                        if item(ui, true, t!("■  Force quit")) {
                            play::force_quit(&key);
                            return true;
                        }
                    }
                    state => {
                        // NT's logon asks for Ctrl+Alt+Del, which the desktop would take for itself
                        if state == play::StopState::Stop && play::is_booted_windows(&key) && item(ui, true, t!("Press Ctrl+Alt+Del")) {
                            play::ctrl_alt_del(&key);
                            return true;
                        }
                        if item(ui, true, match state {
                            play::StopState::ShuttingDown => t!("Shutting down…"),
                            play::StopState::Closing => t!("Closing…"),
                            _ => t!("■  Stop"),
                        }) {
                            play::stop(&key);
                            return true;
                        }
                    }
                }
            } else if item(ui, on && !self.starting.contains_key(&a.play_key()), t!("▶  Play")) {
                self.play(a);
                return true;
            } else if let Some(n) = super::consoles::discs_of(a).into_iter().find(|n| item(ui, on && !self.starting.contains_key(&a.play_key()), &t!("Start disc {n}", n))) {
                self.start_disc(a, n);
                return true;
            } else if self.offers_several(a) && item(ui, on && !self.starting.contains_key(&a.play_key()), t!("Several players…")) {
                self.ask_several(a);
                return true;
            }
        }

        // versions
        if a.home.is_none() && a.versions.len() > 1 && !a.broken() {
            section(ui, t!("Versions"));
            let running = self.is_running(a);
            for v in a.versions.iter().filter(|v| !v.active) {
                if item(ui, v.available && !running, &t!("Switch to version {version}", version = v.slot)) {
                    self.switch_version(a, &v.slot);
                    return true;
                }
            }
            for v in a.versions.iter().filter(|v| !v.active) {
                if item(ui, true, &t!("Remove version {version}…", version = v.slot)) {
                    self.dialog = Some(Dialog::RemoveVersion { boxes: super::removal::Boxes::new(self, a, Some(&v.slot)), app: a.clone(), slot: v.slot.clone() });
                    return true;
                }
            }
        }
        if !a.broken() && a.is_uwp() && item(ui, true, t!("Add a version…")) {
            self.selected = Some(a.id());
            self.dialog = Some(Dialog::AddVersionChoice);
            return true;
        }

        // options
        if a.other_source() == Some(crate::others::Source::Windows) {
            if popup {
                ui.menu_button(t!("Options"), |ui| {
                    super::theme::options(ui, |ui| {
                        self.win_options_ui(ui, a, false);
                        ui.dim(t!("More in the sidebar."));
                    });
                });
            } else {
                section(ui, t!("Options"));
                self.win_options_ui(ui, a, false);
            }
        }
        if a.other_source() == Some(crate::others::Source::Android) {
            if popup {
                ui.menu_button(t!("Options"), |ui| {
                    super::theme::options(ui, |ui| self.android_options_ui(ui, a));
                });
            } else {
                section(ui, t!("Options"));
                self.android_options_ui(ui, a);
            }
        }
        if self.launcher_unlimited(a) {
            section(ui, t!("Options"));
            self.net_anyway_ui(ui, a);
        }
        if let Some(console) = super::consoles::console_of(a) {
            if popup {
                ui.menu_button(t!("Options"), |ui| {
                    super::theme::options(ui, |ui| self.console_options_ui(ui, console, a));
                });
            } else {
                section(ui, t!("Options"));
                self.console_options_ui(ui, console, a);
            }
        }
        let all = self.settings.net_on(crate::netlimit::On::WinePogue);
        if !a.broken() && a.is_uwp() {
            let title = if a.slot.is_some() { t!("Options for version {version}", version = a.slot.as_deref().unwrap_or("")) } else { t!("Options").into() };
            if popup {
                ui.menu_button(title, |ui| {
                    super::theme::options(ui, |ui| {
                        option_checks(ui, &mut self.options_for(a).1, all);
                        self.controller_ui(ui, a);
                        ui.dim(t!("More in the sidebar."));
                    });
                });
            } else {
                section(ui, &title);
                option_checks(ui, &mut self.options_for(a).1, all);
                self.controller_ui(ui, a);
            }
            self.commit_options();
        }

        // folders and logs
        section(ui, t!("Files"));
        if let Some(src) = &a.source {
            if item(ui, on, t!("Open the game's files")) {
                util::open_path(src);
                return true;
            }
        }
        if a.is_uwp() && item(ui, true, t!("Open the saves folder")) {
            let _ = std::fs::create_dir_all(&a.data_dir);
            util::open_path(&a.data_dir);
            return true;
        }
        if let Some((log, crash)) = self.latest_log(a) {
            if item(ui, true, t!("View the last log")) {
                util::open_path(&log);
                return true;
            }
            if let Some(c) = crash {
                if item(ui, true, t!("View the crash backtrace")) {
                    util::open_path(&c);
                    return true;
                }
            }
            if item(ui, true, t!("Copy a problem report")) {
                ui.ctx().copy_text(self.problem_report(a, &log));
                self.banner(About::Topic("clipboard"), Level::Info, t!("The problem report is on the clipboard."));
                return true;
            }
            if !crate::arcade::is_on() && item(ui, true, t!("Submit the last log to the developer…")) {
                self.dialog = Some(Dialog::SubmitLog { app: a.clone(), log, note: String::new() });
                return true;
            }
        }
        if !self.missing_frameworks(a).is_empty() {
            if item(ui, true, t!("Import missing frameworks from a file…")) {
                self.pick(Pick::FrameworkFile(a.name.clone()));
                return true;
            }
            if item(ui, true, t!("Import missing frameworks from a folder…")) {
                self.pick(Pick::FrameworkFolder(a.name.clone()));
                return true;
            }
        }

        // launchers
        if !a.broken() {
            section(ui, t!("Launchers"));
            if a.home.is_none() {
                let has = a.launcher.is_some();
                let text = match (a.is_uwp(), has) {
                    (true, true) => t!("Remove the menu and desktop launcher"),
                    (true, false) => t!("Add a menu and desktop launcher"),
                    (false, true) => t!("Remove the menu launcher"),
                    (false, false) => t!("Add a menu launcher"),
                };
                if item(ui, true, text) {
                    self.set_launcher(a, !has);
                    return true;
                }
            }
            if steam::available() && a.other_source() != Some(crate::others::Source::Steam) {
                let in_steam = self.steam_state(a);
                if item(ui, true, if in_steam { t!("Remove from Steam") } else { t!("Add to Steam") }) {
                    self.toggle_steam(a);
                    return true;
                }
            }
        }

        // the rest
        section(ui, t!("Manage"));
        if item(ui, true, t!("Details…")) {
            self.dialog = Some(self.details_dialog_for(a));
            return true;
        }
        if item(ui, true, t!("Rename…")) {
            self.dialog = Some(Dialog::Rename { name: a.name.clone(), text: self.title_of(a) });
            return true;
        }
        if let Some((label, cmd)) = a.other.as_ref().and_then(|g| g.open_launcher.clone().map(|c| (g.source.label(), c))) {
            if item(ui, true, &t!("Open in {launcher}", launcher = label)) {
                if let Err(e) = crate::others::spawn_detached(&cmd) {
                    self.banner(About::Of("launcher", a.id()), Level::Warning, e);
                }
                return true;
            }
        }
        if !a.broken() && can_export(a) && item(ui, on && !self.is_running(a), t!("Export as standalone…")) {
            let net = self.export_net(a);
            self.dialog = Some(Dialog::Export { app: a.clone(), saves: true, net, appimage: false });
            return true;
        }
        if crate::bundle::can_export(a) && item(ui, on && !self.is_running(a), t!("Export as a .pogue bundle…")) {
            self.ask_bundle_file(vec![a.id()]);
            return true;
        }
        if self.can_invite(a) && item(ui, true, t!("Play with others nearby…")) {
            self.open_nearby(Some(a.id()));
            return true;
        }
        if self.arcade.is_none() && crate::bundle::can_export(a) && item(ui, on && !self.is_running(a), t!("Send to another Pogue…")) {
            self.ask_send(vec![a.id()], false);
            return true;
        }
        if self.arcade.is_none() && crate::bundle::has_saves_to_send(a) && item(ui, !self.is_running(a), t!("Send saves to another Pogue…")) {
            self.ask_send(vec![a.id()], true);
            return true;
        }
        if !a.broken() && a.is_uwp() && a.source.is_some() && item(ui, on, t!("Export to .appx…")) {
            self.dialog = Some(super::dialogs::export_appx(a));
            return true;
        }
        let hidden = self.settings.hidden.contains(&a.id());
        if item(ui, true, if hidden { t!("Show in the library") } else { t!("Hide from the library") }) {
            self.turn_hidden(a);
            return true;
        }
        if item(ui, true, if a.other_source() == Some(crate::others::Source::Windows) || super::consoles::console_of(a).is_some() { t!("Remove…") } else { t!("Uninstall…") }) {
            self.dialog = Some(super::dialogs::uninstall(self, a));
            return true;
        }
        false
    }
}
