//! Android games in the library: adding them (the first one downloads what they run on: the popup), playing one, their
//! options in the sidebar and uninstalling them. The work is android.rs's.
use super::notes::About;
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::{Dim, Gui, Level};
use crate::android::{self, Options};
use crate::apps::App;
use crate::jobs::JobState;
use eframe::egui::{self, RichText};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Android games being added, and what is done for them now.
#[derive(Default)]
pub(super) struct AndroidUi {
    /// Files to install once what they need is there, and a game to play then.
    files: Vec<PathBuf>,
    play: Option<String>,
    job: Option<(usize, Doing)>,
    /// The game whose options the sidebar shows: its package name, its options, and what allows it the internet again, if the
    /// player keeps it from that with waydroid-pogue itself (looked up in the background).
    edit: Option<(String, Options, Arc<Mutex<Option<String>>>)>,
    files_shown: FilesShown,
}

/// What Settings says of games' files in the file manager.
#[derive(Default)]
struct FilesShown {
    /// The pass that showed it last: it is looked up again when it comes back.
    pass: u64,
    /// Whether they open with Pogue, and their icons, if there is something here that draws them.
    now: Arc<Mutex<Option<(bool, Option<android::Icons>)>>>,
    job: Option<usize>,
}

impl AndroidUi {
    pub(super) fn forget(&mut self) {
        self.edit = None;
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Doing {
    /// Downloading what games run on (the first time, an update).
    SetUp,
    /// The one-time system changes, with the player's password.
    Allow,
}

impl Gui {
    /// Android games opened (dropped, picked or given to Pogue): installed, once what they run on is there: it is downloaded first if it isn't.
    pub(super) fn add_android(&mut self, files: Vec<PathBuf>) {
        if self.android.job.is_some() {
            self.android.files.extend(files); // they go on by themselves after it
            self.show_ready();
            return;
        }
        if android::installed() {
            self.android.files.extend(files);
            self.android_go_on();
            return;
        }
        if let Some(why) = android::unsupported() {
            self.banner(About::Topic("android"), Level::Warning, why);
            return;
        }
        // (they go on by themselves after it)
        self.android.files.extend(files);
        self.android_get_ready();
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
                self.banner(About::Topic("android"), Level::Error, t!("Android games can't run: {e}", e));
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

    fn android_set_up(&mut self, title: String) {
        if self.android.job.is_none() {
            let id = self.jobs.spawn_cancellable(title, android::set_up);
            self.android.job = Some((id, Doing::SetUp));
        }
    }

    pub(super) fn android_job(&self) -> Option<usize> {
        self.android.job.as_ref().map(|(id, _)| *id)
    }

    /// What Android games run on, before the first of them.
    pub(super) fn android_get_ready(&mut self) {
        self.android_set_up(t!("Getting ready for Android games").into());
    }

    /// Bring what Android games run on up to date, in the background: put in place once none of them is running.
    pub(super) fn android_update(&mut self) {
        let before = self.android_job();
        self.android_set_up(t!("Updating what Android games run on").into());
        self.ready.available.android = false;
        if let Some(id) = self.android_job().filter(|_| before.is_none()) {
            self.show_update(|r| r.android = Some(id));
        }
    }

    /// Settings: whether games' files open with Pogue, and have their own icons, in file managers.
    pub(super) fn android_files_settings(&mut self, ui: &mut egui::Ui) {
        if crate::paths::DEV {
            return;
        }
        let working = self.android.files_shown.job.is_some_and(|id| self.jobs.list.iter().any(|j| j.id == id && matches!(j.state, JobState::Queued | JobState::Running)));
        let (pass, wake) = (ui.ctx().cumulative_pass_nr(), self.wake());
        let shown = &mut self.android.files_shown;
        let done = !working && shown.job.take().is_some();
        if done || pass > shown.pass + 1 {
            let now = shown.now.clone();
            std::thread::spawn(move || {
                let found = (crate::selfinstall::opens_android_games(), android::icons());
                *now.lock().unwrap() = Some(found);
                wake();
            });
        }
        shown.pass = pass;
        let now = *shown.now.lock().unwrap();
        super::theme::headline(ui, t!("Android games"));
        let Some((opens, icons)) = now else {
            super::shade::turning(ui, None);
            return;
        };
        let row = |ui: &mut egui::Ui, what: &str, on: bool| ui.horizontal_wrapped(|ui| {
            ui.label(what);
            ui.dim(if on { t!("On") } else { t!("Off") });
            // (one that is greyed out meanwhile would lose the focus)
            ui.button(if on { t!("Set up again") } else { t!("Set up") }).clicked() && !working
        }).inner;
        let mut job = None;
        if row(ui, t!("Open Android games with Pogue"), opens) {
            job = Some(self.jobs.spawn(t!("Open Android games with Pogue"), |_| {
                crate::selfinstall::open_android_games()?;
                Ok(t!("Android games open with Pogue now").into())
            }));
        }
        ui.dim(t!("Double-clicking an .apk, .xapk, .apks or .apkm plays the game, and adds it to the library first if it isn't there."));
        ui.add_space(4.0);
        match icons {
            Some(i) => {
                if row(ui, t!("Show games' own icons in the file manager"), i.shown && !i.setup) {
                    job = Some(self.jobs.spawn(t!("Show games' own icons in the file manager"), android::show_icons));
                }
                if i.setup {
                    ui.dim(t!("GNOME's file manager needs one change for this that only an administrator can make. Your desktop asks for your password then; Pogue never sees it."));
                }
            }
            None => {
                ui.label(t!("Show games' own icons in the file manager"));
                ui.dim(t!("This needs the newest version of what Android games run on. Pogue downloads it by itself, or with Check for updates."));
            }
        }
        if job.is_some() {
            self.android.files_shown.job = job;
        }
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
            self.banner(About::Topic("android"), Level::Warning, why);
            return false;
        }
        if let Some(why) = android::busy(&app.id()) {
            self.banner(About::Game(app.play_key()), Level::Warning, t!("{title} can't start: {why}.", title = self.title_of(app), why));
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
        super::theme::buttons(ui, |ui| {
            if ui.button(RichText::new(t!("Continue")).bold()).clicked() {
                self.android.files.extend(files.iter().cloned());
                self.android.play = play.clone();
                let id = self.jobs.spawn(t!("Setting up this computer for Android games"), android::allow);
                self.android.job = Some((id, Doing::Allow));
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        })
    }

    /// Uninstall's question: the game always goes, its saves if the player wants that.
    pub(super) fn android_remove_dialog(&mut self, ui: &mut egui::Ui, app: &App, saves: &mut bool) -> Outcome {
        let title = self.title_of(app);
        ui.heading(t!("Uninstall {title}?", title));
        ui.label(t!("The game is deleted from this computer."));
        super::check(ui, saves, t!("Also move its saves to the Trash"));
        if *saves {
            ui.dim(t!("The space is free once the Trash is emptied."));
        } else {
            ui.dim(t!("Its saves are kept, and are there again once you install it again."));
        }
        super::theme::buttons(ui, |ui| {
            let running = self.is_running(app);
            if ui.add_enabled(!running, egui::Button::new(RichText::new(t!("Uninstall")).color(super::theme::red(ui))))
                .on_disabled_hover_text(t!("Close the game first")).clicked() {
                self.remove_android(app, *saves);
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() { Outcome::Close } else { Outcome::Keep }
        })
    }

    fn remove_android(&mut self, app: &App, saves: bool) {
        let (id, title) = (app.id(), self.title_of(app));
        let steam = self.steam_state(app).then(|| app.clone());
        self.jobs.spawn_cancellable(t!("Removing {title}", title), move |ctx| {
            let done = android::uninstall(ctx, &id, &title, saves)?;
            if let Some(e) = steam.and_then(|a| crate::steam::remove(&a).err()) {
                ctx.warning(t!("{title} is still in Steam: {e}", title, e));
            }
            Ok(done)
        });
    }

    /// An Android game's options (the sidebar's, and the game menu's): saved as they change.
    pub(super) fn android_options_ui(&mut self, ui: &mut egui::Ui, app: &App) {
        let Some(package) = app.other.as_ref().map(|g| g.native_id().to_string()) else { return };
        if self.android.edit.as_ref().is_none_or(|(p, ..)| *p != package) {
            let kept_out = Arc::new(Mutex::new(None));
            let (to, game, wake) = (kept_out.clone(), package.clone(), self.wake());
            std::thread::spawn(move || {
                let found = android::kept_out_elsewhere(&game);
                *to.lock().unwrap() = found;
                wake();
            });
            self.android.edit = Some((package.clone(), Options::load(&package), kept_out));
        }
        let all = self.settings.net_on(crate::netlimit::On::Android);
        let Some((_, o, kept_out)) = self.android.edit.as_mut() else { return };
        let mut failed = None;
        if super::check(ui, &mut o.windowed, t!("Start in a window"))
            .on_hover_text(t!("Start in a window instead of full screen. In full screen, move the mouse to the top of the screen for the game's title bar.")).changed() {
            failed = o.save(&package).err();
        }
        if super::net_choice(ui, &mut o.net, None, all) {
            failed = o.save(&package).err().or(failed);
            android::keep_out_soon();
        }
        let kept_out = kept_out.lock().unwrap().clone();
        self.controller_ui(ui, app);
        if let Some(command) = kept_out {
            ui.colored_label(super::theme::warn(ui), t!("waydroid-pogue itself keeps this game from the internet, so it has no network whatever you choose here. This command allows it again: {command}", command));
        }
        if let Some(e) = failed {
            self.banner(About::Options(package.to_string()), Level::Error, t!("Couldn't save the options: {e}", e));
        }
    }
}
