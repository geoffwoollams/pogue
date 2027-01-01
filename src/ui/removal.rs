//! The boxes of every window that removes a game: its files, its saves, and a console's game's updates and extra content
//! (removal.rs), all off when it opens.
use super::{Dim, Gui};
use crate::apps::App;
use crate::removal::{self, Choice, Kind, Offer, Ticked, Why};
use crate::util;
use eframe::egui::{self, RichText};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Boxes {
    pub ticked: Ticked,
    /// What each would take, as the window shows it.
    offer: Option<Arc<Offer>>,
    /// What was found since, looked for in the background: as the window opens, and again while files are gone.
    found: Arc<Mutex<Option<Offer>>>,
    look: Box<dyn Fn() + Send + Sync>,
    looking: bool,
    looked: Instant,
}

impl Boxes {
    /// `slot`: only this version of a Store app.
    pub fn new(gui: &Gui, app: &App, slot: Option<&str>) -> Boxes {
        let found: Arc<Mutex<Option<Offer>>> = Default::default();
        let (to, wake, app, slot) = (found.clone(), Arc::new(gui.wake()), app.clone(), slot.map(str::to_string));
        let look = Box::new(move || {
            let (to, wake, app, slot) = (to.clone(), wake.clone(), app.clone(), slot.clone());
            std::thread::spawn(move || {
                let found = removal::offer(&app, slot.as_deref());
                *to.lock().unwrap() = Some(found);
                wake();
            });
        });
        look();
        Boxes { ticked: Ticked::default(), offer: None, found, look, looking: true, looked: Instant::now() }
    }

    /// What was found is shown from here on, and a box that isn't about the same any more is no longer ticked. Files that weren't
    /// there may be back, as when their disk is plugged in while the window is open: one look at a time, and a while between them.
    fn look_again(&mut self, ctx: &egui::Context) {
        const EVERY: Duration = Duration::from_secs(3);
        if let Some(new) = self.found.lock().unwrap().take() {
            if let Some(before) = &self.offer {
                self.ticked = new.still(before, self.ticked);
            }
            self.offer = Some(Arc::new(new));
            (self.looking, self.looked) = (false, Instant::now());
        }
        let gone = self.offer.as_ref().is_some_and(|o| [&o.files, &o.saves, &o.extras].iter().any(|c| c.why == Some(Why::Gone)));
        if self.looking || !gone {
            return;
        }
        if self.looked.elapsed() >= EVERY {
            self.looking = true;
            (self.look)();
        } else {
            ctx.request_repaint_after(EVERY.saturating_sub(self.looked.elapsed()));
        }
    }
}

/// How many files of which kind these are, and what the first are called: what people keep comes first.
fn counted(files: &[PathBuf]) -> Option<(String, String)> {
    const NAMES: usize = 4;
    let kind = |p: &PathBuf| match removal::kind(p) {
        Kind::Document => 0,
        Kind::Picture => 1,
        Kind::Program => 2,
        // (named before what only games have)
        Kind::Kept | Kind::Disc => 3,
        Kind::Other => 4,
    };
    let mut n = [0usize; 4];
    files.iter().for_each(|p| n[kind(p).min(3)] += 1);
    let said = [
        tn!(n[0], "{n} document", "{n} documents"),
        tn!(n[1], "{n} picture", "{n} pictures"),
        tn!(n[2], "{n} program", "{n} programs"),
        tn!(n[3], "{n} other file", "{n} other files"),
    ];
    let what: Vec<String> = said.into_iter().zip(n).filter(|(_, n)| *n > 0).map(|x| x.0).collect();
    let mut first: Vec<(usize, &PathBuf)> = files.iter().map(|p| (kind(p), p)).collect();
    first.sort();
    let mut names: Vec<String> = first.iter().take(NAMES).map(|(_, p)| p.file_name().unwrap_or_default().to_string_lossy().to_string()).collect();
    names.extend((files.len() > NAMES).then(|| "…".to_string()));
    (!files.is_empty()).then(|| (what.join(", "), names.join(", ")))
}

/// counted(), which sorts all the files, as of lately.
fn summed(ctx: &egui::Context, files: &[PathBuf]) -> Option<(String, String)> {
    super::lately(ctx, ("counted", files.as_ptr() as usize, files.len()), || counted(files))
}

/// The folders and files a box is about, or why it can't be ticked.
fn about(ui: &mut egui::Ui, c: &Choice, title: &str, what: &str) {
    /// (then the list scrolls)
    const MOST: usize = 4;
    if c.why.is_none() && c.go.is_empty() {
        return;
    }
    ui.indent("about", |ui| {
        if let Some(why) = &c.why {
            ui.dim(why.text(title));
            return;
        }
        let list = |ui: &mut egui::Ui| for t in &c.go {
            // (whole: the end of a path says the most)
            ui.add(egui::Label::new(RichText::new(t.path.display().to_string()).color(super::theme::dim(ui)).size(super::theme::SMALL)).wrap());
            if t.link {
                ui.dim(t!("It is a link: only the link goes, not what it leads to."));
            }
        };
        if c.go.len() <= MOST {
            list(ui);
        } else {
            egui::ScrollArea::vertical().id_salt(what).max_height(110.0).auto_shrink([false, true]).show(ui, list);
        }
        if let Some((what, names)) = summed(ui.ctx(), &c.also) {
            ui.dim(t!("Also in it: {what} ({names})", what, names));
        }
        if let Some((what, names)) = summed(ui.ctx(), &c.stays) {
            ui.dim(t!("It didn't come with the game, so it stays: {what} ({names})", what, names));
        }
    });
}

impl Gui {
    /// `saves`: what the second box says.
    pub(super) fn removal_boxes(&mut self, ui: &mut egui::Ui, title: &str, boxes: &mut Boxes, saves: &str) {
        boxes.look_again(ui.ctx());
        let offer = boxes.offer.clone();
        let there = offer.is_some();
        let o = offer.unwrap_or_default();
        let on = &mut boxes.ticked;
        if !o.files.hidden {
            // (a game with no folder of its own in its prefix: that goes whole, or not at all)
            let alone = !o.files.go.is_empty() || o.files.why.is_some();
            let can = there && o.files.can() && (alone || on.saves);
            on.files &= can;
            let size = if alone { o.files_size(*on) } else { o.whole.as_ref().map_or(0, |w| w.size) };
            let size = if there { util::human_size(size) } else { t!("counting…").to_string() };
            ui.add_enabled_ui(can, |ui| super::check(ui, &mut on.files, if o.files.why.is_some() { t!("Also move the game's files to the Trash").to_string() }
                                                                       else { t!("Also move the game's files to the Trash ({size})", size) }));
            about(ui, &o.files, title, "files");
            if on.files && !on.saves && o.maybe_inside {
                ui.dim(t!("Some games keep saves among their files: those go too."));
            }
        }
        if !o.saves.hidden {
            let can = there && o.saves.can();
            on.saves &= can;
            ui.add_enabled_ui(can, |ui| super::check(ui, &mut on.saves, saves));
            about(ui, &o.saves, title, "saves");
        }
        let (n, size) = (o.extras.go.len(), util::human_size(o.extras.size()));
        on.extras &= o.extras.can() && n > 0;
        if n > 0 {
            ui.add_enabled_ui(o.extras.can(), |ui| super::check(ui, &mut on.extras, tn!(n, "Also move {n} update or extra content file to the Trash ({size})", "Also move {n} updates and extra content files to the Trash ({size})", size)));
        }
        about(ui, &o.extras, title, "extras");
        // (before anything is ticked: with both boxes the whole prefix goes)
        if let Some((what, names)) = summed(ui.ctx(), &o.also) {
            ui.dim(t!("If its whole Wine prefix goes, this goes too: {what} ({names})", what, names));
        }
        if there && o.none_found {
            ui.indent("none", |ui| ui.dim(removal::Why::NoSaves.text(title)));
        }
        if let Some(w) = o.whole.as_ref().filter(|_| o.takes_all(*on)) {
            ui.label(t!("Its whole Wine prefix goes, with everything in it: {folder} ({size})", folder = w.path.display(), size = util::human_size(w.size)));
        }
        if on.files || on.saves || on.extras || on.installed {
            ui.dim(t!("The space is free once the Trash is emptied."));
        }
    }

    pub(super) fn remove_game(&mut self, app: &App, slot: Option<&str>, boxes: &Boxes) {
        let (title, ticked) = (self.title_of(app), boxes.ticked);
        let shown = boxes.offer.as_deref().cloned().unwrap_or_default();
        let (rt, app, slot) = (self.rt.clone(), app.clone(), slot.map(str::to_string));
        let from_steam = slot.is_none() && self.steam_state(&app);
        self.in_steam.remove(&app.id());
        let name = match &slot {
            Some(slot) => t!("Removing version {slot} of {title}", slot, title),
            None => t!("Removing {title}", title),
        };
        let store = app.is_uwp();
        let work = move |ctx: &crate::jobs::Ctx| removal::run(ctx, &rt, &app, slot.as_deref(), &title, ticked, &shown, from_steam);
        // (one that moves files waits for what is being installed)
        if store || ticked != Ticked::default() { self.jobs.queue(name, work) } else { self.jobs.spawn(name, work) };
    }

    /// A game is out of the library: what is kept about it here goes.
    pub(super) fn game_removed(&mut self, id: &str, name: &str) {
        if !self.apps.iter().any(|o| o.name == name && o.id() != id) {
            self.state.created_prefixes.remove(name);
            self.state.renamed.remove(name);
            self.state.save();
        }
        if crate::others::source_of(id).is_some() {
            self.settings.hidden.retain(|h| h != id);
            self.settings.save();
        }
        self.in_steam.remove(id);
        self.folders_reread();
        self.consoles.iter_mut().for_each(|c| c.forget());
        self.win_edit = None;
        self.android.forget();
    }

    /// For testing (POGUE_TEST_TICKED=files,saves,extras): the window with its boxes ticked.
    pub(super) fn boxes_for_test(&self, app: &App) -> Boxes {
        let mut b = Boxes::new(self, app, None);
        let on = std::env::var("POGUE_TEST_TICKED").unwrap_or_default();
        if !on.is_empty() {
            b.offer = Some(Arc::new(removal::offer(app, None)));
        }
        (b.ticked.files, b.ticked.saves, b.ticked.extras) = (on.contains("files"), on.contains("saves"), on.contains("extras"));
        b
    }
}
