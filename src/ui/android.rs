//! Android games in the library: adding them (the first one downloads what they run on: the popup), playing one, their
//! options in the sidebar and uninstalling them. The work is android.rs's.
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::{Dim, Gui, Level};
use crate::android::{self, Options};
use crate::apps::App;
use crate::jobs::JobState;
use crate::util;
use eframe::egui::{self, RichText};
use std::path::PathBuf;

/// Android games being added, and what is done for them now.
#[derive(Default)]
pub(super) struct AndroidUi {
    /// Files to install once what they need is there, and a game to play then.
    files: Vec<PathBuf>,
    play: Option<String>,
    job: Option<(usize, Doing)>,
    /// The game whose options the sidebar shows: its package name, its options, and whether web pages are supported.
    edit: Option<(String, Options, bool)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Doing {
    /// Downloading what games run on (the first time, web pages, an update).
    SetUp,
    /// The one-time system changes, with the player's password.
    Allow,
}

impl Gui {
    /// Android games opened (dropped, picked or given to Pogue): installed, after the popup when they are the first.
    pub(super) fn add_android(&mut self, files: Vec<PathBuf>) {
        if self.android.job.is_some() {
            self.android.files.extend(files); // they go on by themselves after it
            return;
        }
        if android::installed() {
            self.android.files.extend(files);
            self.android_go_on();
            return;
        }
        if let Some(why) = android::unsupported() {
            self.banner(Level::Warning, why);
            return;
        }
        // more of them while the popup is open, or waits for another question
        if let Some(Dialog::AndroidFirst { files: f, .. }) = self.dialog.iter_mut().chain(self.asks.iter_mut()).find(|d| matches!(d, Dialog::AndroidFirst { .. })) {
            f.extend(files);
            return;
        }
        self.ask(Dialog::AndroidFirst { files, webview: false, sizes: [android::download_size(false), android::download_size(true)] });
    }

    /// What was asked for, now that nothing is in its way: the games installed, or the one to play started.
    fn android_go_on(&mut self) {
        let (files, play) = (std::mem::take(&mut self.android.files), self.android.play.take());
        if files.is_empty() && play.is_none() {
            return;
        }
        match android::check() {
            Ok(c) if !c.setup.is_empty() => {
                self.ask(Dialog::AndroidAllow { needs: c.setup, files, play });
                return;
            }
            Ok(_) => {}
            Err(e) => {
                self.banner(Level::Error, t!("Android games can't run: {e}", e));
                return;
            }
        }
        if !files.is_empty() {
            let title = match files.as_slice() {
                [one] => t!("Installing {title}", title = one.file_name().unwrap_or_default().to_string_lossy()),
                more => tn!(more.len(), "Installing {n} Android game", "Installing {n} Android games"),
            };
            let launcher = self.settings.install_launcher;
            self.jobs.spawn_cancellable(title, move |ctx| android::install(ctx, &files, launcher));
        }
        if let Some(app) = play.and_then(|id| self.apps.iter().find(|a| a.id() == id).cloned()) {
            self.play(&app);
        }
    }

    fn android_set_up(&mut self, title: String, webview: bool) {
        if self.android.job.is_none() {
            let id = self.jobs.spawn_cancellable(title, move |ctx| android::set_up(ctx, webview));
            self.android.job = Some((id, Doing::SetUp));
        }
    }

    /// What Android games run on, before the first of them.
    pub(super) fn android_get_ready(&mut self) {
        self.android_set_up(t!("Getting ready for Android games").into(), false);
    }

    /// Bring what Android games run on up to date, in the background: put in place once none of them is running.
    pub(super) fn android_update(&mut self) {
        self.android_set_up(t!("Updating what Android games run on").into(), false);
    }

    /// The job for Android games finished: on to what waited for it.
    pub(super) fn android_poll(&mut self) {
        let Some((id, doing)) = self.android.job else { return };
        let ok = match self.jobs.list.iter().find(|j| j.id == id).map(|j| &j.state) {
            Some(JobState::Queued | JobState::Running) => return,
            Some(JobState::Done(_)) => true,
            _ => false,
        };
        self.android.job = None;
        self.android.edit = None;
        // (an update that failed leaves the games on what was there)
        if ok || (doing == Doing::SetUp && android::installed()) {
            self.android_go_on();
        } else {
            self.android.files.clear();
            self.android.play = None;
        }
    }

    /// Before an Android game starts: whether it can. If not, why is shown, or the one-time changes offered.
    pub(super) fn android_can_play(&mut self, app: &App) -> bool {
        if let Some(why) = android::unsupported() {
            self.banner(Level::Warning, why);
            return false;
        }
        if let Some(why) = android::busy(&app.id()) {
            self.banner(Level::Warning, t!("{title} can't start: {why}.", title = self.title_of(app), why));
            return false;
        }
        if let Ok(c) = android::check() {
            if !c.setup.is_empty() {
                self.ask(Dialog::AndroidAllow { needs: c.setup, files: Vec::new(), play: Some(app.id()) });
                return false;
            }
        }
        true
    }

    /// The first Android game: what is downloaded for it, and whether web pages are wanted too.
    pub(super) fn android_first_dialog(&mut self, ui: &mut egui::Ui, files: &[PathBuf], webview: &mut bool, sizes: [u64; 2]) -> Outcome {
        ui.heading(t!("Your first Android game"));
        for f in files.iter().take(6) {
            ui.add(egui::Label::new(RichText::new(f.file_name().unwrap_or_default().to_string_lossy()).bold()).truncate());
        }
        if files.len() > 6 {
            let n = files.len() - 6;
            ui.dim(tn!(n, "and {n} more", "and {n} more"));
        }
        ui.label(t!("Android games run on a small Android of their own, made for Pogue. You only ever see the game: \
                     Android starts and stops with it. Pogue has to download it once."));
        let size = sizes[*webview as usize];
        if size == 0 {
            ui.label(t!("Everything it needs is on this computer already: there's nothing to download."));
        } else {
            ui.label(RichText::new(t!("Download: about {size}. On the disk: about {disk}.", size = util::human_size(size),
                                      disk = util::human_size(if *webview { 1_800_000_000 } else { 1_400_000_000 }))).bold());
        }
        ui.add_space(4.0);
        super::check(ui, webview, t!("Web pages too (about {size} more)", size = util::human_size(android::webview_size())));
        ui.dim(t!("For games that show web pages, such as news, help or signing in. Most don't need it, and you can add it later in a game's Options."));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let yes = if size == 0 { t!("Set it up and install") } else { t!("Download and install") };
            if ui.button(RichText::new(yes).bold()).clicked() {
                self.android.files.extend(files.iter().cloned());
                self.android_set_up(t!("Getting ready for Android games").into(), *webview);
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    /// What has to change in the system once, and why, before the desktop asks for the password.
    pub(super) fn android_allow_dialog(&mut self, ui: &mut egui::Ui, needs: &[String], files: &[PathBuf], play: &Option<String>) -> Outcome {
        ui.heading(t!("One more step for Android games"));
        ui.label(tn!(needs.len(), "Your computer needs one change that only an administrator can make:",
                     "Your computer needs {n} changes that only an administrator can make:"));
        for n in needs {
            ui.horizontal_top(|ui| {
                ui.label("•");
                ui.add(egui::Label::new(android::need_about(n)).wrap());
            });
        }
        ui.dim(t!("This is done once. Your desktop asks for your password next; Pogue never sees it."));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new(t!("Continue")).bold()).clicked() {
                self.android.files.extend(files.iter().cloned());
                self.android.play = play.clone();
                let id = self.jobs.spawn(t!("Setting up this computer for Android games"), android::allow);
                self.android.job = Some((id, Doing::Allow));
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    /// Uninstall's question: its saves go with it.
    pub(super) fn android_remove_dialog(&mut self, ui: &mut egui::Ui, app: &App) -> Outcome {
        let title = self.title_of(app);
        ui.heading(t!("Uninstall {title}?", title));
        ui.label(t!("The game and its saves are deleted from this computer. This can't be undone."));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let running = self.is_running(app);
            if ui.add_enabled(!running, egui::Button::new(RichText::new(t!("Uninstall")).color(super::theme::red(ui))))
                .on_disabled_hover_text(t!("Close the game first")).clicked() {
                self.remove_android(app);
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        }).inner
    }

    fn remove_android(&mut self, app: &App) {
        let (id, title) = (app.id(), self.title_of(app));
        let steam = if self.steam_state(app) { crate::steam::remove(app).err() } else { None };
        if let Some(e) = steam {
            self.banner(Level::Warning, t!("{title} is still in Steam: {e}", title, e));
        }
        self.state.renamed.remove(&app.name);
        self.state.save();
        self.settings.hidden.retain(|h| h != &id);
        self.settings.save();
        self.android.edit = None;
        self.jobs.spawn_cancellable(t!("Removing {title}", title), move |ctx| android::uninstall(ctx, &id, &title));
    }

    /// An Android game's options (the sidebar's, and the game menu's): saved as they change.
    pub(super) fn android_options_ui(&mut self, ui: &mut egui::Ui, app: &App) {
        let Some(package) = app.other.as_ref().map(|g| g.native_id().to_string()) else { return };
        if self.android.edit.as_ref().is_none_or(|(p, ..)| *p != package) {
            self.android.edit = Some((package.clone(), Options::load(&package), android::has_webview()));
        }
        let Some((_, o, webview)) = self.android.edit.as_mut() else { return };
        let mut failed = None;
        if super::check(ui, &mut o.windowed, t!("Start in a window"))
            .on_hover_text(t!("Start in a window instead of full screen. In full screen, move the mouse to the top of the screen for the game's title bar.")).changed() {
            failed = o.save(&package).err();
        }
        if super::check(ui, &mut o.block_net, t!("Block internet"))
            .on_hover_text(t!("The game starts without any network: no ads, no online play and nothing sent. For a running game, it counts from its next start.")).changed() {
            failed = o.save(&package).err().or(failed);
        }
        let webview = *webview;
        if let Some(e) = failed {
            self.banner(Level::Error, t!("Couldn't save the options: {e}", e));
        }
        if !webview {
            let size = util::human_size(android::webview_size());
            if ui.add_enabled(self.android.job.is_none(), egui::Button::new(t!("Add support for web pages…")))
                .on_hover_text(t!("For games that show web pages, such as news, help or signing in: a download of about {size}, for every Android game", size)).clicked() {
                self.android_set_up(t!("Adding web pages to Android games").into(), true);
            }
        }
    }
}
