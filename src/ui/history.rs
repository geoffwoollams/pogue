//! Earlier saves in the window: the list of a game's copies, going back to one, and keeping one for good. The work is
//! history.rs's.
use super::notes::About;
use super::theme::Listed;
use super::dialogs::{Dialog, Outcome};
use super::fonts::Weight;
use super::{Dim, Gui, Level};
use crate::apps::App;
use crate::history::{History, Index, Why};
use crate::{play, util};
use eframe::egui::{self, RichText};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// One history of a game's: its own saves, or the memory card all of a console's games share, of one player.
#[derive(Clone)]
struct Shown {
    label: Option<String>,
    history: History,
    base: PathBuf,
    units: Vec<String>,
    /// Of every game with this in its key, none may run.
    key: String,
    shared: bool,
    index: Index,
}

type Looked = Arc<Mutex<Option<Arc<Vec<Shown>>>>>;

pub struct Earlier {
    title: String,
    app: App,
    looked: Looked,
    chosen: usize,
    /// Going back runs, and how it ended.
    back: Option<Arc<Mutex<Option<Result<u64, String>>>>>,
}

fn look(app: &App) -> Vec<Shown> {
    let key = app.play_key();
    if let Some(c) = super::consoles::console_of(app) {
        let Some(g) = &app.other else { return Vec::new() };
        let Some(k) = c.known(g.native_id()) else { return Vec::new() };
        let players = (1..=crate::instances::MOST).filter(|n| *n == 1 || c.data_of(*n).is_dir());
        return players.flat_map(|n| c.histories(&key, &k, n)).map(|h| {
            let index = h.history.load();
            let label = match (h.shared, h.player) {
                (false, 1) => None,
                (true, 1) => Some(t!("The memory card all games share").to_string()),
                (false, n) => Some(t!("Player {n}", n)),
                (true, n) => Some(t!("Player {n}: the memory card all games share", n)),
            };
            let key = if h.shared { format!("{}:", c.source().key()) } else { key.clone() };
            Shown { label, history: h.history, base: h.base, units: h.units, key, shared: h.shared, index }
        }).filter(|s| s.label.is_none() || !s.index.copies.is_empty()).collect();
    }
    play::store_saves(app).map(|(history, base, units)| Shown { label: None, index: history.load(), history, base, units, key, shared: false }).into_iter().collect()
}

impl Shown {
    /// Something that uses these saves runs, or is still ending.
    fn busy(&self) -> bool {
        play::all_alive().iter().any(|k| if self.shared { k.starts_with(&self.key) } else { crate::controllers::game_of(k).0 == self.key })
    }
}

impl Gui {
    /// Whether a game's saves are copied after it was played.
    pub(super) fn keeps_saves(&self, app: &App) -> bool {
        app.is_uwp() || super::consoles::console_of(app).is_some()
    }

    pub(super) fn earlier_saves(&mut self, app: &App) {
        let e = Earlier { title: self.title_of(app), app: app.clone(), looked: Default::default(), chosen: 0, back: None };
        self.look_at_saves(&e);
        self.dialog = Some(Dialog::EarlierSaves(Box::new(e)));
    }

    fn look_at_saves(&self, e: &Earlier) {
        let (app, to, wake) = (e.app.clone(), e.looked.clone(), self.wake());
        std::thread::spawn(move || {
            let found = look(&app);
            *to.lock().unwrap() = Some(Arc::new(found));
            wake();
        });
    }

    pub(super) fn earlier_saves_dialog(&mut self, ui: &mut egui::Ui, e: &mut Earlier) -> Outcome {
        ui.heading(t!("Earlier saves of {title}", title = e.title));
        let ended = e.back.as_ref().and_then(|b| b.lock().unwrap().take());
        match ended {
            Some(Ok(at)) => {
                self.banner(About::Of("saves", e.title.clone()), Level::Success, t!("{title}: the saves are as they were on {date}", title = e.title, date = play::local_time_of(at, "%Y-%m-%d %H:%M")));
                return Outcome::Close;
            }
            Some(Err(why)) => {
                self.banner(About::Of("saves", e.title.clone()), Level::Error, t!("The saves couldn't be put back: {why}", why));
                return Outcome::Close;
            }
            None => {}
        }
        let looked = e.looked.lock().unwrap().clone();
        let Some(all) = looked else {
            super::shade::turning(ui, None);
            return if ui.button(t!("Close")).clicked() { Outcome::Close } else { Outcome::Keep };
        };
        if all.iter().filter(|s| !s.index.copies.is_empty()).count() > 1 || all.len() > 1 {
            let label = |s: &Shown| s.label.clone().unwrap_or_else(|| t!("This game's own").into());
            e.chosen = e.chosen.min(all.len() - 1);
            egui::ComboBox::from_id_salt("whose").width(super::theme::fits(ui, 380.0)).selected_text(label(&all[e.chosen])).list(ui, |ui| {
                for (i, s) in all.iter().enumerate() {
                    ui.selectable_value(&mut e.chosen, i, label(s));
                }
            });
        }
        let Some(s) = all.get(e.chosen) else {
            ui.label(t!("There are none yet. When a game has changed its saves, a copy of them is made after it has closed."));
            return if ui.button(t!("Close")).clicked() { Outcome::Close } else { Outcome::Keep };
        };
        if s.shared {
            ui.label(t!("Going back changes the saves of every game on this card."));
        }
        if s.index.copies.is_empty() {
            ui.label(t!("There are none yet. When a game has changed its saves, a copy of them is made after it has closed."));
        } else {
            ui.dim(t!("Pogue makes a copy when a game has closed and its saves have changed. What is there now is copied before you go back, so nothing is lost."));
        }
        if let Some(why) = &s.index.failed {
            ui.colored_label(super::theme::warn(ui), t!("No copy was made the last time: {why}", why));
        }
        let (busy, going) = (super::lately(ui.ctx(), ("saves busy", &s.key, s.shared), || s.busy()), e.back.is_some());
        let (mut to, mut pin) = (None, None);
        let height = (super::theme::room(ui.ctx()).y - 370.0).clamp(120.0, 400.0);
        egui::ScrollArea::vertical().drag_to_scroll(false).max_height(height).auto_shrink([false, true]).show(ui, |ui| super::in_view(ui, |ui| {
            for c in s.index.copies.iter().rev() {
                ui.push_id(c.id, |ui| ui.horizontal(|ui| {
                    let now = c.id == s.index.current;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let r = ui.add_enabled(!busy && !going && !now, egui::Button::new(t!("Go back to this")));
                        let r = if busy { r.on_disabled_hover_text(t!("Close the game first")) } else { r };
                        if r.clicked() {
                            to = Some((c.id, c.at));
                        }
                        let mut on = c.pinned;
                        if super::check(ui, &mut on, t!("Keep")).on_hover_text(t!("Older copies are deleted in time. One that is kept never is.")).changed() {
                            pin = Some((c.id, on));
                        }
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.add(egui::Label::new(RichText::new(play::local_time_of(c.at, "%Y-%m-%d %H:%M")).bold()).truncate());
                            let size = util::human_size(c.files.iter().map(|f| f.size).sum());
                            // (older ones: the date is above already)
                            let mut about = if util::now().saturating_sub(c.at) < 30 * 86400 { format!("{} · {size}", util::human_when(c.at)) } else { size };
                            if c.why == Why::WentBack {
                                about = format!("{about} · {}", t!("before going back"));
                            }
                            if now {
                                about = format!("{about} · {}", t!("the saves as they were last seen"));
                            }
                            ui.add(egui::Label::new(RichText::new(about).color(super::theme::dim(ui)).size(super::theme::SMALL)).truncate());
                        });
                    });
                }));
                ui.add_space(4.0);
            }
        }));
        if let Some((id, on)) = pin {
            if let Err(why) = s.history.pin(id, on) {
                self.banner(About::Of("saves", e.title.clone()), Level::Error, why);
            }
            if let Some(shown) = e.looked.lock().unwrap().as_mut().and_then(|l| Arc::make_mut(l).get_mut(e.chosen)) {
                shown.index = s.history.load();
            }
        }
        if let Some((id, at)) = to {
            let said = Arc::new(Mutex::new(None));
            let (tell, wake, s) = (said.clone(), self.wake(), s.clone());
            std::thread::spawn(move || {
                let done = s.history.go_back(&s.base, &s.units, id, || s.busy()).map(|_| at);
                *tell.lock().unwrap() = Some(done);
                wake();
            });
            e.back = Some(said);
        }
        super::theme::buttons(ui, |ui| {
            // (not in the middle of it: how it ends is told here)
            let close = ui.add_enabled(!going, egui::Button::new(t!("Close"))).clicked();
            if going {
                super::shade::turning(ui, None);
            }
            if close { Outcome::Close } else if going { Outcome::Hold } else { Outcome::Keep }
        })
    }
}
