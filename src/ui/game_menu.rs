//! Everything that can be done with a game, in one list: the library's right-click menu, and the game menu window that
//! the keyboard (Space, Shift+F10) and a controller (X, Y or Start) open, moved through with the arrows and Enter.
use super::Dim;
use super::dialogs::Dialog;
use super::{Gui, Level, Pick};
use crate::apps::{App, AppOptions};
use crate::{play, steam, util};
use eframe::egui;

/// The options a game menu can switch: the sidebar has the rest (environment variables, add-ons).
pub fn option_checks(ui: &mut egui::Ui, opts: &mut AppOptions) {
    let mangohud = util::have("mangohud");
    let gamemode = util::have("gamemoderun");
    super::check(ui, &mut opts.windowed, "Start in a window")
        .on_hover_text("Games start full screen: this starts it in a window instead. Its title bar's button switches either way.");
    super::check(ui, &mut opts.dxvk_hud, "Show the frame rate (DXVK)");
    super::pointer_choice(ui, &mut opts.pointer);
    super::check(ui, &mut opts.offline, "Report no internet connection to the app")
        .on_hover_text("The app is told it's offline, but can still connect");
    super::check(ui, &mut opts.block_net, "Block all network access")
        .on_hover_text("Nothing beyond this computer is reachable: no internet, no LAN games");
    super::check(ui, &mut opts.block_ads, "Block ads")
        .on_hover_text("Ad servers can't be reached, so the app's ads don't load (as when offline)");
    let mut phone = opts.phone.unwrap_or(opts.phone_default);
    if super::check(ui, &mut phone, "Phone window (Windows 10 Mobile)")
        .on_hover_text("A portrait phone-sized window whose title bar is the phone's status bar, and the app is told it runs on a \
                        phone. On by itself for Windows Phone 8.1 and Windows 10 Mobile apps.")
        .changed() {
        opts.phone = (phone != opts.phone_default).then_some(phone);
    }
    ui.add_enabled(mangohud || opts.mangohud, super::Check(egui::Checkbox::new(&mut opts.mangohud, "MangoHud overlay")))
        .on_disabled_hover_text("MangoHud isn't installed");
    ui.add_enabled(gamemode || opts.gamemode, super::Check(egui::Checkbox::new(&mut opts.gamemode, "GameMode")))
        .on_disabled_hover_text("GameMode (gamemoderun) isn't installed");
}

impl Gui {
    /// Save the app's options if they changed (they are saved as they change).
    pub(super) fn commit_options(&mut self) {
        let Some((file, opts, saved)) = self.options.as_mut() else { return };
        if opts == saved {
            return;
        }
        match opts.save(file) {
            Ok(()) => *saved = opts.clone(),
            Err(e) => {
                let msg = format!("Couldn't save the options: {e}");
                self.banner(Level::Error, msg);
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

        if !a.broken() {
            if self.is_running(a) {
                if item(ui, true, "⬈  Focus") {
                    let key = a.play_key();
                    std::thread::spawn(move || play::focus(&key));
                    return true;
                }
                if item(ui, true, "■  Stop") {
                    play::stop(&a.play_key());
                    return true;
                }
            } else if item(ui, !self.starting.contains_key(&a.play_key()), "▶  Play") {
                self.play(a);
                return true;
            }
        }

        // versions
        if a.home.is_none() && a.versions.len() > 1 && !a.broken() {
            section(ui, "Versions");
            let running = self.is_running(a);
            for v in a.versions.iter().filter(|v| !v.active) {
                if item(ui, v.available && !running, &format!("Switch to version {}", v.slot)) {
                    self.switch_version(a, &v.slot);
                    return true;
                }
            }
            for v in a.versions.iter().filter(|v| !v.active) {
                if item(ui, true, &format!("Remove version {}…", v.slot)) {
                    self.dialog = Some(Dialog::RemoveVersion { app: a.clone(), slot: v.slot.clone(), saves: false });
                    return true;
                }
            }
        }
        if !a.broken() && a.is_uwp() && item(ui, true, "Add a version…") {
            self.selected = Some(a.id());
            self.dialog = Some(Dialog::AddVersionChoice);
            return true;
        }

        // options
        if a.other_source() == Some(crate::others::Source::Windows) {
            if popup {
                ui.menu_button("Options", |ui| {
                    self.win_options_ui(ui, a, false);
                    ui.dim("More in the sidebar.");
                });
            } else {
                section(ui, "Options");
                self.win_options_ui(ui, a, false);
            }
        }
        if !a.broken() && a.is_uwp() {
            let title = if a.slot.is_some() { format!("Options for version {}", a.slot.as_deref().unwrap_or("")) } else { "Options".into() };
            if popup {
                ui.menu_button(title, |ui| {
                    option_checks(ui, &mut self.options_for(a).1);
                    ui.dim("More in the sidebar.");
                });
            } else {
                section(ui, &title);
                option_checks(ui, &mut self.options_for(a).1);
            }
            self.commit_options();
        }

        // folders and logs
        section(ui, "Files");
        if let Some(src) = &a.source {
            if item(ui, true, "Open the game's files") {
                util::open_path(src);
                return true;
            }
        }
        if a.is_uwp() && item(ui, true, "Open the saves folder") {
            let _ = std::fs::create_dir_all(&a.data_dir);
            util::open_path(&a.data_dir);
            return true;
        }
        if let Some((log, crash)) = self.latest_log(a) {
            if item(ui, true, "View the last log") {
                util::open_path(&log);
                return true;
            }
            if let Some(c) = crash {
                if item(ui, true, "View the crash backtrace") {
                    util::open_path(&c);
                    return true;
                }
            }
            if item(ui, true, "Copy a problem report") {
                ui.ctx().copy_text(self.problem_report(a, &log));
                self.banner(Level::Info, "The problem report is on the clipboard.");
                return true;
            }
            if item(ui, true, "Submit the last log to the developer…") {
                self.dialog = Some(Dialog::SubmitLog { app: a.clone(), log, note: String::new() });
                return true;
            }
        }
        if !self.missing_frameworks(a).is_empty() {
            if item(ui, true, "Import missing frameworks from a file…") {
                self.pick(Pick::FrameworkFile(a.name.clone()));
                return true;
            }
            if item(ui, true, "Import missing frameworks from a folder…") {
                self.pick(Pick::FrameworkFolder(a.name.clone()));
                return true;
            }
        }

        // launchers
        if !a.broken() {
            section(ui, "Launchers");
            if a.home.is_none() {
                let has = a.launcher.is_some();
                let text = match (a.is_uwp(), has) {
                    (true, true) => "Remove the menu and desktop launcher",
                    (true, false) => "Add a menu and desktop launcher",
                    (false, true) => "Remove the menu launcher",
                    (false, false) => "Add a menu launcher",
                };
                if item(ui, true, text) {
                    self.set_launcher(a, !has);
                    return true;
                }
            }
            if steam::available() && a.other_source() != Some(crate::others::Source::Steam) {
                let in_steam = self.steam_state(a);
                if item(ui, true, if in_steam { "Remove from Steam" } else { "Add to Steam" }) {
                    self.toggle_steam(a);
                    return true;
                }
            }
        }

        // the rest
        section(ui, "Manage");
        if item(ui, true, "Rename…") {
            self.dialog = Some(Dialog::Rename { name: a.name.clone(), text: self.title_of(a) });
            return true;
        }
        if let Some((label, cmd)) = a.other.as_ref().and_then(|g| g.open_launcher.clone().map(|c| (g.source.label(), c))) {
            if item(ui, true, &format!("Open in {label}")) {
                if let Err(e) = crate::others::spawn_detached(&cmd) {
                    self.banner(Level::Warning, e);
                }
                return true;
            }
        }
        if !a.broken() && a.is_uwp() && item(ui, !self.is_running(a), "Export as standalone…") {
            let block_net = self.options_for(a).2.block_net;
            self.dialog = Some(Dialog::Export { app: a.clone(), saves: true, block_net });
            return true;
        }
        if crate::bundle::can_bundle(a) && item(ui, !self.is_running(a), "Export as a .pogue bundle…") {
            self.ask_bundle_file(vec![a.id()]);
            return true;
        }
        if !a.broken() && a.is_uwp() && a.source.is_some() && item(ui, true, "Export to .appx…") {
            self.dialog = Some(super::dialogs::export_appx(a));
            return true;
        }
        let hidden = self.settings.hidden.contains(&a.id());
        if item(ui, true, if hidden { "Show in the library" } else { "Hide from the library" }) {
            if hidden { self.settings.hidden.retain(|n| n != &a.id()) } else { self.settings.hidden.push(a.id()) }
            self.settings.save();
            return true;
        }
        if item(ui, true, if a.other_source() == Some(crate::others::Source::Windows) { "Remove…" } else { "Uninstall…" }) {
            self.dialog = Some(super::dialogs::uninstall(self, a));
            return true;
        }
        false
    }
}
