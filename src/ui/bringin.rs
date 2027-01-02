//! What was given to Pogue and isn't in the folder of games yet: the player is asked whether it is moved there, copied there
//! or left where it is, that is done, and then it is added as it would have been.
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::theme::Dim;
use super::{theme, Gui};
use crate::bringin::{self, Hint, How, Item};
use crate::jobs::UiEvent;
use crate::transfer::{self, Done, What};
use crate::{gamesdir, util};
use eframe::egui::{self, RichText};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Where what was given is now; None: it isn't to be added, since it couldn't be brought.
pub type Places<'a> = dyn Fn(&Path) -> Option<PathBuf> + 'a;
type Then = Box<dyn FnOnce(&mut Gui, &Places)>;

/// Those that wait for an answer, or for their files.
#[derive(Default)]
pub struct Bringing {
    next: u64,
    waiting: HashMap<u64, Then>,
    /// Those of them whose question has been answered, and whose files are on their way.
    answered: HashSet<u64>,
}

/// What became of the items: where each is now, or nowhere new.
#[derive(Clone, Debug)]
pub struct Brought {
    pub items: Vec<Item>,
    pub done: Vec<Option<Done>>,
}

/// Where a path that was given is after all: what went along with an item went where it did.
fn place_in(b: &Brought, old: &Path) -> Option<PathBuf> {
    let real = bringin::canon(old);
    for (item, done) in b.items.iter().zip(&b.done) {
        let part = match &item.what {
            What::Folder(d) => real.starts_with(d),
            What::Files { files, .. } => files.contains(&real),
        };
        if part || item.given == old {
            return done.as_ref().and_then(|d| d.now(&item.what, &real));
        }
    }
    Some(old.to_path_buf())
}

impl Gui {
    /// Ask about what of these isn't in the folder of games, do as the player says, and then `then`, which gets where each is.
    pub(super) fn bring(&mut self, given: Vec<(PathBuf, Hint)>, then: impl FnOnce(&mut Gui, &Places) + 'static) {
        if self.for_visitors() {
            return then(self, &|p| Some(p.to_path_buf()));
        }
        self.bringing.next += 1;
        let id = self.bringing.next;
        self.bringing.waiting.insert(id, Box::new(then));
        let ctx = self.jobs.ctx();
        std::thread::spawn(move || {
            let mut items: Vec<Item> = Vec::new();
            for (p, hint) in given {
                let found = std::panic::catch_unwind(|| bringin::plan(&p, hint)).ok().flatten();
                if let Some(i) = found.filter(|i| !items.iter().any(|o| o.what == i.what)) {
                    items.push(i);
                }
            }
            ctx.ui(UiEvent::BringPlanned { id, items });
        });
    }

    pub(super) fn bring_planned(&mut self, id: u64, items: Vec<Item>) {
        let asked = items.is_empty() || items.iter().all(|i| i.first() == How::Keep && self.settings.bring_in == How::Keep);
        let every = self.settings.bring_in;
        if asked {
            return self.bring_answer(id, items, How::Keep);
        }
        if every != How::Ask && items.iter().all(|i| i.can(every)) {
            return self.bring_answer(id, items, every);
        }
        let how = [How::Move, How::Copy].into_iter().filter(|h| items.iter().all(|i| i.can(*h))).find(|h| items.iter().all(|i| i.first() == *h) || *h == How::Copy)
            .unwrap_or(How::Keep);
        self.ask(Dialog::BringIn { id, items, how, always: false });
    }

    pub(super) fn bring_answer(&mut self, id: u64, items: Vec<Item>, how: How) {
        if how == How::Keep || items.is_empty() {
            if let Some(then) = self.bringing.waiting.remove(&id) {
                then(self, &|p| Some(p.to_path_buf()));
            }
            return;
        }
        self.bringing.answered.insert(id);
        let moving = how == How::Move;
        let title = match items.as_slice() {
            [one] if moving => t!("Moving {title}", title = one.name),
            [one] => t!("Copying {title}", title = one.name),
            _ if moving => t!("Moving games to the games folder").into(),
            _ => t!("Copying games to the games folder").into(),
        };
        self.jobs.queue_cancellable(title, move |ctx| {
            // (what is put into the folders isn't looked at there until it is all in)
            let _putting = gamesdir::putting();
            let mut done: Vec<Option<Done>> = Vec::new();
            let mut wrong = Vec::new();
            for item in &items {
                if ctx.cancelled() {
                    done.push(None);
                    continue;
                }
                ctx.step(if moving { t!("Moving {title}", title = item.name) } else { t!("Copying {title}", title = item.name) });
                let r = match bringin::in_use(&item.what) {
                    Some(name) => Err(t!("{name} is running. Close it first.", name)),
                    None => transfer::bring(ctx, &item.what, &item.into, &item.name, moving),
                };
                done.push(match r {
                    Ok(d) => {
                        wrong.extend(bringin::relink(&[(item.what.clone(), Done { folder: d.folder.clone(), left: Vec::new(), moved: d.moved })]).err());
                        if !d.left.is_empty() {
                            wrong.push(t!("Some of {name} couldn't be deleted where it was: {folder}", name = item.name, folder = util::short(item.what.base())));
                        }
                        Some(d)
                    }
                    Err(e) => {
                        if !ctx.cancelled() {
                            wrong.push(format!("{}: {e}", item.name));
                        }
                        None
                    }
                });
            }
            let said = match done.iter().flatten().count() {
                1 => done.iter().flatten().next().map(|d| t!("It is in {folder}", folder = util::short(&d.folder))),
                _ => None,
            };
            ctx.ui(UiEvent::Brought { id, brought: Box::new(Brought { items, done }) });
            if !wrong.is_empty() {
                return Err(wrong.join("\n"));
            }
            if ctx.cancelled() {
                return Ok(t!("Cancelled").into());
            }
            Ok(said.unwrap_or_else(|| t!("The games are in the games folder").into()))
        });
    }

    pub(super) fn brought(&mut self, id: u64, b: Brought) {
        self.bringing.answered.remove(&id);
        if let Some(then) = self.bringing.waiting.remove(&id) {
            then(self, &|p| place_in(&b, p));
        }
        self.scan_others();
    }

    /// Whether it still waits: Escape closes its window without an answer.
    pub(super) fn bringing_still(&self, id: u64) -> bool {
        self.bringing.waiting.contains_key(&id) && !self.bringing.answered.contains(&id)
    }

    /// The player doesn't want any of it added.
    pub(super) fn bring_cancel(&mut self, id: u64) {
        self.bringing.waiting.remove(&id);
    }

    pub(super) fn bring_dialog(&mut self, ui: &mut egui::Ui, id: u64, items: &[Item], how: &mut How, always: &mut bool) -> Outcome {
        let n = items.len();
        ui.heading(tn!(n, "Where should this game go?", "Where should these games go?"));
        theme::scrolls(ui, 240.0, |ui| {
            for i in items {
                ui.add(egui::Label::new(RichText::new(&i.name).strong()).truncate());
                let from = match &i.what {
                    What::Folder(d) => t!("The folder {folder}, {size}", folder = util::short(d), size = util::human_size(i.size)),
                    What::Files { base, files } => tn!(files.len(), "{n} file in {folder}, {size}", "{n} files in {folder}, {size}",
                                                      folder = util::short(base), size = util::human_size(i.size)),
                };
                ui.dim(from);
                ui.dim(t!("To {folder}, where {free} are free", folder = util::short(&i.into.join(&i.name)), free = util::human_size(i.free)));
                ui.add_space(4.0);
            }
        });
        if n > 1 {
            let size = items.iter().fold(0u64, |s, i| s.saturating_add(i.size));
            ui.label(t!("{size} in all", size = util::human_size(size)));
        }
        ui.add_space(6.0);
        let all = |h: How| items.iter().all(|i| i.can(h));
        // (all of them on a copy's disk at once need room for all)
        let room = items.iter().filter(|i| !i.same_disk).fold(0u64, |s, i| s.saturating_add(i.size)) <= items.iter().map(|i| i.free).min().unwrap_or(0);
        let move_ok = all(How::Move) && room;
        let copy_ok = all(How::Copy) && items.iter().fold(0u64, |s, i| s.saturating_add(i.size)) <= items.iter().map(|i| i.free).min().unwrap_or(0);
        let first_copy = items.iter().any(|i| !i.same_disk);
        let mut order = [(How::Move, move_ok, t!("Move to Pogue's games folder")), (How::Copy, copy_ok, t!("Copy to Pogue's games folder"))];
        if first_copy {
            order.swap(0, 1);
        }
        for (h, ok, text) in order {
            ui.add_enabled_ui(ok, |ui| theme::radio(ui, how, h, text));
        }
        theme::radio(ui, how, How::Keep, if n == 1 { t!("Keep it where it is") } else { t!("Keep them where they are") });
        if items.iter().any(|i| !i.can_move) {
            ui.dim(t!("What can't be deleted where it is can't be moved."));
        }
        if !copy_ok && !move_ok {
            let size = items.iter().fold(0u64, |s, i| s.saturating_add(i.size));
            ui.colored_label(theme::red(ui), t!("There isn't room: it takes about {size}, and {free} are free.", size = util::human_size(size),
                                                  free = util::human_size(items.iter().map(|i| i.free).min().unwrap_or(0))));
        }
        if !(*how == How::Keep || *how == How::Move && move_ok || *how == How::Copy && copy_ok) {
            *how = How::Keep;
        }
        ui.add_space(6.0);
        super::check(ui, always, t!("Do this every time"));
        theme::buttons(ui, |ui| {
            if ui.button(RichText::new(t!("Continue")).bold()).clicked() || super::enter_confirms(ui) {
                if *always {
                    self.settings.bring_in = *how;
                    self.settings.save();
                }
                self.bring_answer(id, items.to_vec(), *how);
                return Outcome::Close;
            }
            if ui.button(t!("Cancel")).clicked() {
                self.bring_cancel(id);
                return Outcome::Close;
            }
            Outcome::Keep
        })
    }

    /// The setting, under Library.
    pub(super) fn bring_settings(&mut self, ui: &mut egui::Ui) {
        theme::headline(ui, t!("Games you add"));
        ui.dim(t!("What happens to a game you open or drop on Pogue that isn't in its games folder yet."));
        let was = self.settings.bring_in;
        for (how, text) in [(How::Ask, t!("Ask every time")), (How::Move, t!("Move it to Pogue's games folder")), (How::Copy, t!("Copy it to Pogue's games folder")),
                            (How::Keep, t!("Keep it where it is"))] {
            theme::radio(ui, &mut self.settings.bring_in, how, text);
        }
        if self.settings.bring_in != was {
            self.settings.save();
        }
        ui.add_space(10.0);
    }
}
