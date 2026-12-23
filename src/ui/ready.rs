//! Everything Pogue plays games with, downloaded ahead of time so that any game starts at once: wine-pogue (mod.rs starts
//! that one), what old and newer Windows games need (setup.rs), and what the consoles' and Android games run on. Nothing is
//! asked: it starts with Pogue, in the background, and what couldn't be downloaded is tried again at the next start.
//! One card over the library's foot shows how far each of them is (the welcome screen has the same in it), small if the
//! player folds it, and gone once all of it is there.
use super::fonts::Weight;
use super::{theme, Gui};
use crate::jobs::{Job, JobState};
use crate::consoles::Console;
use crate::{android, setup};
use std::sync::{Arc, Mutex};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke, Vec2};

/// How long the card stays once everything is there.
const STAY: f64 = 6.0;
const TILE: f32 = 116.0;
/// The card at its widest, with room for a tile more when there is another kind of game.
pub(super) const CARD: f32 = Kind::ALL.len() as f32 * 144.0;
const RING: f32 = 27.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Windows,
    Retro,
    Modern,
    /// Both the original's and the Xbox 360's.
    Xbox,
    Android,
}

impl Kind {
    const ALL: [Kind; 5] = [Kind::Windows, Kind::Retro, Kind::Modern, Kind::Xbox, Kind::Android];

    fn name(self) -> &'static str {
        match self {
            Kind::Windows => t!("Windows games"),
            Kind::Retro => t!("Retro games"),
            Kind::Modern => t!("Modern games"),
            Kind::Xbox => t!("Xbox games"),
            Kind::Android => t!("Android games"),
        }
    }

    /// Its share of the whole: about how many MB it is to download.
    fn weight(self) -> f32 {
        match self {
            Kind::Windows => 250.0,
            Kind::Retro => 40.0,
            Kind::Modern => 640.0,
            Kind::Xbox => 13.0,
            Kind::Android => 570.0,
        }
    }

    /// The consoles whose games it is for.
    fn consoles(self) -> &'static [Console] {
        match self {
            Kind::Xbox => &[Console::Xbox360, Console::Xbox],
            _ => &[],
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Now {
    Waiting,
    /// How far (None: not known yet) and what is being done.
    Busy(Option<f32>, String),
    Done,
    Failed(String),
    /// This computer can't run them, and why.
    Never(String),
}

#[derive(Default)]
pub(super) struct Ready {
    /// Tried since Pogue started (or since Try again).
    tried: bool,
    /// Something was missing: the card shows.
    showing: bool,
    small: bool,
    /// The furthest the whole got: it never goes back (a step whose progress isn't known counts as nothing).
    furthest: f32,
    /// How far the modern games' downloads were last said to be: each file's start says nothing.
    modern: Option<f32>,
    done_at: Option<f64>,
    setup: Option<usize>,
    /// Each console's.
    consoles: [Option<usize>; Console::ALL.len()],
    /// The consoles whose runner was looked for and is there to be downloaded.
    out: Arc<Mutex<Vec<Console>>>,
    android: Option<usize>,
    /// Whether there is an Android for this computer, once it was looked up.
    android_out: Arc<Mutex<Option<bool>>>,
    /// Why Android games can't run here, looked up once.
    no_android: Option<Option<String>>,
}

impl Gui {
    /// Start what isn't here yet. Called with every frame: it does something once, when wine-pogue is there.
    pub(super) fn get_ready(&mut self) {
        if std::env::var_os("POGUE_TEST_READY").is_some() {
            self.ready.showing = !self.ready.tried;
            return;
        }
        // (a test's screenshot downloads nothing)
        if std::env::var_os("POGUE_TEST_SCREENSHOT").is_some() {
            return;
        }
        self.ready.showing |= self.runtime_job.is_some() && !self.rt.installed();
        let out = std::mem::take(&mut *self.ready.out.lock().unwrap());
        for c in out {
            self.console_get_ready(c);
        }
        let android = self.ready.android_out.lock().unwrap().take();
        if let Some(out) = android {
            self.ready.no_android = None;
            if out {
                self.android_begin();
            }
        }
        if self.ready.tried || self.runtime_job.is_some() || (!self.rt.installed() && self.rt.managed()) {
            return;
        }
        self.ready.tried = true;
        self.first_setup();
        for c in Console::ALL.into_iter().filter(|c| !c.installed()) {
            if !c.may_not_be_out() {
                self.console_get_ready(c);
                continue;
            }
            // (nothing is shown for one that can't be downloaded yet)
            let (out, wake) = (self.ready.out.clone(), self.wake());
            std::thread::spawn(move || if c.is_out() {
                out.lock().unwrap().push(c);
                wake();
            });
        }
        if crate::arch::Arch::HERE == crate::arch::Arch::X86_64 {
            self.android_begin();
        } else if !android::installed() {
            let (out, wake) = (self.ready.android_out.clone(), self.wake());
            std::thread::spawn(move || {
                *out.lock().unwrap() = Some(android::is_out());
                wake();
            });
        }
    }

    fn android_begin(&mut self) {
        if !android::installed() && self.no_android().is_none() {
            self.ready.showing = true;
            self.android_get_ready();
            self.ready.android = self.android_job();
        }
    }

    fn console_get_ready(&mut self, c: Console) {
        if !c.installed() {
            self.ready.showing = true;
            self.console_set_up(c);
            self.ready.consoles[c as usize] = self.console_job(c);
        }
    }

    /// The first setup's job, started by first_setup.
    pub(super) fn ready_setup(&mut self, job: usize) {
        self.ready.setup = Some(job);
        // (after a wine-pogue update it only fetches what is new: a notice says so, not the card)
        self.ready.showing |= !self.state.first_setup_done;
    }

    /// A game is waiting for one of the downloads: the card is opened again.
    pub(super) fn show_ready(&mut self) {
        self.ready.small = false;
    }

    /// The jobs the card shows: they have no notice of their own.
    pub(super) fn ready_jobs(&self) -> Vec<usize> {
        let r = &self.ready;
        if !r.showing {
            return Vec::new();
        }
        [r.setup, r.android].into_iter().chain(r.consoles).flatten().collect()
    }

    fn no_android(&mut self) -> Option<String> {
        self.ready.no_android.get_or_insert_with(android::unsupported).clone()
    }

    fn job(&self, id: Option<usize>) -> Option<&Job> {
        id.and_then(|id| self.jobs.list.iter().find(|j| j.id == id))
    }

    fn how_far(&mut self) -> Vec<(Kind, Now)> {
        // for a test's screenshot: busy, failed or done
        if let Ok(show) = std::env::var("POGUE_TEST_READY") {
            let busy = |p: f32| Now::Busy(Some(p), String::new());
            return Kind::ALL.into_iter().zip(match show.as_str() {
                "done" => [Now::Done, Now::Done, Now::Done, Now::Done, Now::Never(String::new())],
                "failed" => [Now::Done, Now::Done, Now::Failed(String::new()), Now::Done, Now::Failed(String::new())],
                _ => [Now::Done, Now::Busy(None, String::new()), Now::Waiting, Now::Done, busy(0.42)],
            }).collect();
        }
        let no_android = self.no_android();
        let of = |j: Option<&Job>, here: bool| match j.map(|j| (&j.state, j)) {
            _ if here => Now::Done,
            Some((JobState::Running, j)) => Now::Busy(j.progress, j.step.clone()),
            Some((JobState::Failed(e), _)) => Now::Failed(e.clone()),
            _ => Now::Waiting,
        };
        let setup = self.job(self.ready.setup);
        let part = |p: setup::Part| match setup {
            _ if self.setup_done() => Now::Done,
            Some(j) => match j.state {
                JobState::Running if j.stage == p as usize => Now::Busy(j.progress, j.step.clone()),
                JobState::Queued => Now::Waiting,
                JobState::Running if j.stage < p as usize => Now::Waiting,
                JobState::Failed(_) if j.stage > p as usize => Now::Done,
                JobState::Failed(ref e) => Now::Failed(e.clone()),
                _ => j.warnings.iter().find(|w| *w == p.failed()).map_or(Now::Done, |w| Now::Failed(w.clone())),
            },
            None => Now::Waiting,
        };
        let mut modern = part(setup::Part::Modern);
        if let Now::Busy(far, _) = &mut modern {
            *far = far.or(self.ready.modern);
        }
        let windows = of(self.job(self.runtime_job.as_ref().map(|(id, _)| *id)), self.rt.installed());
        let consoles = |k: Kind| together(k.consoles().iter().filter(|c| !c.may_not_be_out() || c.installed() || c.unsupported().is_some() || self.ready.consoles[**c as usize].is_some())
            .map(|c| c.unsupported().map_or_else(|| of(self.job(self.ready.consoles[*c as usize]), c.installed()), Now::Never)).collect());
        let all = vec![
            (Kind::Windows, windows),
            (Kind::Retro, part(setup::Part::Retro)),
            (Kind::Modern, modern.clone()),
            (Kind::Xbox, consoles(Kind::Xbox)),
            (Kind::Android, match no_android {
                Some(why) if !android::installed() => Now::Never(why),
                _ => of(self.job(self.ready.android), android::installed()),
            }),
        ];
        if let Now::Busy(far, _) = modern {
            self.ready.modern = far;
        }
        all
    }

    pub(super) fn ready_shows(&self) -> bool {
        self.ready.showing
    }

    /// The card over the library's foot.
    pub(super) fn ready_card(&mut self, ui: &mut egui::Ui) {
        if !self.ready.showing {
            return;
        }
        let all = self.how_far();
        let now = ui.input(|i| i.time);
        let busy = all.iter().any(|(_, n)| matches!(n, Now::Waiting | Now::Busy(..)));
        let failed = all.iter().any(|(_, n)| matches!(n, Now::Failed(_)));
        if !busy && !failed {
            let since = *self.ready.done_at.get_or_insert(now);
            if now - since > STAY {
                self.ready.showing = false;
                return;
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
        }
        // (nothing runs any more, and something is missing: seen even if the card was folded)
        let small = self.ready.small && busy;
        self.ready.furthest = self.ready.furthest.max(whole(&all));
        let whole = self.ready.furthest;
        let (fill, edge, text) = theme::banner(ui, if failed && !busy { super::Level::Warning } else { super::Level::Info });
        let fold = |ui: &mut egui::Ui, label: &str, hover: &str| ui.add(egui::Button::new(label).min_size(egui::vec2(34.0, 26.0))).on_hover_text(hover).clicked();
        if small {
            ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                let r = egui::Frame::default().fill(fill).stroke(Stroke::new(1.0, edge)).corner_radius(18.0).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
                    ui.set_max_width(220.0);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::hover());
                        ring(ui, r.center(), 9.0, 3.0, Some(whole), text);
                        ui.label(RichText::new(t!("Downloading: {percent}%", percent = (whole * 100.0) as u32)).color(text));
                    });
                }).response.interact(egui::Sense::click()).on_hover_text(t!("Show the downloads"));
                if r.clicked() {
                    self.ready.small = false;
                }
            });
            return;
        }
        let (mut close, mut again) = (false, false);
        egui::Frame::default().fill(fill).stroke(Stroke::new(1.0, edge)).corner_radius(12.0).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if busy {
                        close = fold(ui, "–", t!("Make this smaller: it goes on in the background"));
                        ui.label(RichText::new(format!("{}%", (whole * 100.0) as u32)).title().size(18.0).color(text));
                    } else {
                        close = super::close_button(ui, t!("Dismiss")).clicked();
                        again = failed && ui.button(t!("Try again")).clicked();
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let title = if busy { t!("Getting Pogue ready for every kind of game") } else if failed { t!("Some downloads didn't finish") } else { t!("Everything is ready to play") };
                        ui.add(egui::Label::new(RichText::new(title).title().size(17.0).color(text)).truncate().selectable(false));
                    });
                });
            });
            if busy || failed {
                let about = if busy { t!("You can play and add games meanwhile. This is done once.") } else { t!("Pogue also tries again the next time it starts.") };
                ui.add(egui::Label::new(RichText::new(about).color(text.gamma_multiply(0.8))).wrap().selectable(false));
            }
            ui.add_space(8.0);
            self.ready_tiles(ui, &all, text);
        });
        if again {
            // (what is here already isn't downloaded again)
            self.ready = Ready { no_android: self.ready.no_android.clone(), showing: true, ..Default::default() };
        } else if close && busy {
            self.ready.small = true;
        } else if close {
            self.ready.showing = false;
        }
        ui.add_space(6.0);
    }

    /// The same without the card, in the welcome screen and the first start's popup.
    pub(super) fn ready_inline(&mut self, ui: &mut egui::Ui) {
        if !self.ready.showing {
            return;
        }
        let all = self.how_far();
        ui.add_space(6.0);
        let text = ui.visuals().text_color();
        self.ready_tiles(ui, &all, text);
    }

    fn ready_tiles(&mut self, ui: &mut egui::Ui, all: &[(Kind, Now)], text: Color32) {
        let gap = 6.0;
        let columns = columns(((ui.available_width() + gap) / (TILE * 0.86 + gap)) as usize, all.len());
        let width = (ui.available_width() - gap * (columns - 1) as f32) / columns as f32;
        ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
        let mut output = None;
        for row in all.chunks(columns) {
            ui.horizontal(|ui| {
                for (k, n) in row {
                    if tile(ui, *k, n, width, text).clicked() {
                        output = match k {
                            Kind::Windows => self.runtime_job.as_ref().map(|(id, _)| *id),
                            Kind::Retro | Kind::Modern => self.ready.setup,
                            Kind::Xbox => {
                                let jobs = || k.consoles().iter().filter_map(|c| self.ready.consoles[*c as usize]);
                                // (the one that has something to say)
                                jobs().find(|id| self.job(Some(*id)).is_some_and(|j| !matches!(j.state, JobState::Done(_)))).or(jobs().last())
                            }
                            Kind::Android => self.ready.android,
                        };
                    }
                }
            });
        }
        if output.is_some() && self.job(output).is_some() {
            self.output_job = output;
        }
    }

    /// Whether the first setup has gone through for this wine-pogue version.
    pub(super) fn setup_done(&self) -> bool {
        self.state.first_setup_done && self.state.first_setup_for.is_some() && self.state.first_setup_for == self.rt.wine_version()
    }
}

/// How many tiles go in a row where `room` fit: as many in each row as can be, not one left over by itself.
fn columns(room: usize, all: usize) -> usize {
    all.div_ceil(all.div_ceil(room.clamp(1, all)))
}

/// What is going on with several that share a tile.
fn together(mut parts: Vec<Now>) -> Now {
    // (one that this computer can't run says so only when it is the only one)
    if parts.iter().any(|n| !matches!(n, Now::Never(_))) {
        parts.retain(|n| !matches!(n, Now::Never(_)));
    }
    let far = parts.iter().map(|n| match n {
        Now::Done => 1.0,
        Now::Busy(p, _) => p.unwrap_or(0.0),
        _ => 0.0,
    }).sum::<f32>() / parts.len().max(1) as f32;
    let busy = parts.iter().find(|n| matches!(n, Now::Busy(..)));
    match busy {
        Some(Now::Busy(p, step)) => Now::Busy(p.map(|_| far).or((far > 0.0).then_some(far)), step.clone()),
        _ if parts.contains(&Now::Waiting) => Now::Waiting,
        _ => parts.into_iter().find(|n| *n != Now::Done).unwrap_or(Now::Done),
    }
}

/// All of it as one, by how much there is to download of each.
fn whole(all: &[(Kind, Now)]) -> f32 {
    let (mut got, mut of) = (0.0, 0.0);
    for (k, n) in all {
        if matches!(n, Now::Never(_)) {
            continue;
        }
        of += k.weight();
        got += k.weight() * match n {
            Now::Done => 1.0,
            Now::Busy(p, _) => p.unwrap_or(0.0),
            _ => 0.0,
        };
    }
    if of > 0.0 { got / of } else { 1.0 }
}

/// One kind of game: its picture in a ring that fills, its name, and what is going on.
fn tile(ui: &mut egui::Ui, kind: Kind, now: &Now, width: f32, text: Color32) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(width, TILE), egui::Sense::click());
    let p = ui.painter_at(rect);
    let strength = if matches!(now, Now::Waiting | Now::Never(_)) { 0.5 } else { 1.0 };
    p.rect_filled(rect, 10.0, text.gamma_multiply(if r.hovered() { 0.14 } else { 0.07 }));
    let c = egui::pos2(rect.center().x, rect.top() + 12.0 + RING);
    let colour = match now {
        Now::Done => theme::ok(ui),
        Now::Failed(_) => theme::red(ui),
        _ => theme::accent(ui),
    };
    // (full once it is done, filling the last of the way rather than jumping there)
    let far = match now { Now::Done => Some(1.0), Now::Busy(p, _) => *p, Now::Failed(_) => Some(1.0), _ => Some(0.0) };
    let shown = far.map(|f| ui.ctx().animate_value_with_time(ui.id().with(("ready", kind.name())), f, 0.4));
    ring(ui, c, RING, 4.0, shown, colour);
    picture(&p, kind, c, text.gamma_multiply(strength));
    if *now == Now::Done {
        let b = c + egui::vec2(RING * 0.75, RING * 0.75);
        p.circle_filled(b, 9.0, colour);
        let dark = if ui.visuals().dark_mode { Color32::from_gray(20) } else { Color32::WHITE };
        p.line(vec![b + egui::vec2(-4.0, 0.0), b + egui::vec2(-1.0, 3.2), b + egui::vec2(4.2, -3.2)], Stroke::new(2.0, dark));
    }
    let line = |y: f32, s: &str, size: f32, color: Color32, family: egui::FontFamily| {
        let room = width - 8.0;
        let fit = |size: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), egui::FontId::new(size, family.clone()), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room);
            ui.fonts(|f| f.layout_job(job))
        };
        // a long name in some languages: smaller first, cut only if that isn't enough
        let whole = ui.fonts(|f| f.layout_no_wrap(s.to_string(), egui::FontId::new(size, family.clone()), color)).size().x;
        let g = fit((size * (room / whole).min(1.0)).max(10.0).min(size));
        p.galley(egui::pos2(rect.center().x - g.size().x / 2.0, rect.top() + y), g, color);
    };
    let status = match now {
        Now::Waiting => t!("Waiting").to_string(),
        Now::Busy(Some(f), _) => format!("{}%", (f * 100.0) as u32),
        Now::Busy(None, _) => t!("Working…").to_string(),
        Now::Done => t!("Ready").to_string(),
        Now::Failed(_) => t!("Not downloaded").to_string(),
        Now::Never(_) => t!("Not on this computer").to_string(),
    };
    line(76.0, kind.name(), 13.5, text.gamma_multiply(strength.max(0.75)), super::fonts::title_family());
    line(95.0, &status, 12.0, text.gamma_multiply(0.75), egui::FontFamily::Proportional);
    let hover = match now {
        Now::Busy(_, step) => step.as_str(),
        Now::Failed(why) | Now::Never(why) => why.as_str(),
        _ => "",
    };
    if hover.is_empty() { r } else { r.on_hover_text(hover) }
}

/// A ring filled clockwise from the top; `far` None: an arc going round.
fn ring(ui: &egui::Ui, c: Pos2, radius: f32, thick: f32, far: Option<f32>, colour: Color32) {
    use std::f32::consts::TAU;
    let p = ui.painter();
    p.circle_stroke(c, radius, Stroke::new(thick, colour.gamma_multiply(0.22)));
    let (from, len) = match far {
        Some(f) => (0.0, f.clamp(0.0, 1.0)),
        None => {
            ui.ctx().request_repaint();
            ((ui.input(|i| i.time) * 0.8).fract() as f32, 0.25)
        }
    };
    if len <= 0.0 {
        return;
    }
    let steps = (len * 64.0).ceil().max(2.0) as usize;
    let at = |i: usize| {
        let a = (from + len * i as f32 / steps as f32 - 0.25) * TAU;
        c + radius * egui::vec2(a.cos(), a.sin())
    };
    p.add(egui::Shape::line((0..=steps).map(at).collect(), Stroke::new(thick, colour)));
}

/// What stands for each kind of game, about 24 points across.
fn picture(p: &egui::Painter, kind: Kind, c: Pos2, colour: Color32) {
    let at = |x: f32, y: f32| c + egui::vec2(x, y);
    let block = |x0: f32, y0: f32, x1: f32, y1: f32, round: f32| { p.rect_filled(Rect::from_min_max(at(x0, y0), at(x1, y1)), round, colour); };
    let line = |a: Pos2, b: Pos2, w: f32| { p.line_segment([a, b], Stroke::new(w, colour)); };
    let clear = |r: Rect, round: f32| { p.rect_filled(r, round, Color32::from_black_alpha(120)); };
    match kind {
        // four panes
        Kind::Windows => for (x, y) in [(-10.0, -10.0), (1.0, -10.0), (-10.0, 1.0), (1.0, 1.0)] {
            block(x, y, x + 9.0, y + 9.0, 1.0);
        },
        // a floppy disk
        Kind::Retro => {
            block(-10.0, -10.0, 10.0, 10.0, 2.0);
            clear(Rect::from_min_max(at(-5.0, -10.0), at(5.0, -3.0)), 0.0);
            clear(Rect::from_min_max(at(-6.5, 1.0), at(6.5, 10.0)), 0.0);
        }
        // a gamepad
        Kind::Modern => {
            block(-12.0, -6.0, 12.0, 4.0, 5.0);
            p.circle_filled(at(-9.0, 4.0), 4.5, colour);
            p.circle_filled(at(9.0, 4.0), 4.5, colour);
            clear(Rect::from_center_size(at(-6.0, -1.0), egui::vec2(6.0, 2.0)), 0.0);
            clear(Rect::from_center_size(at(-6.0, -1.0), egui::vec2(2.0, 6.0)), 0.0);
            p.circle_filled(at(5.0, 0.5), 1.4, Color32::from_black_alpha(120));
            p.circle_filled(at(8.0, -2.5), 1.4, Color32::from_black_alpha(120));
        }
        // a disc
        Kind::Xbox => {
            p.circle_filled(c, 11.0, colour);
            p.circle_stroke(c, 6.0, Stroke::new(1.0, Color32::from_black_alpha(90)));
            p.circle_filled(c, 3.0, Color32::from_black_alpha(140));
        }
        // a phone
        Kind::Android => {
            block(-7.0, -12.0, 7.0, 12.0, 3.0);
            clear(Rect::from_min_max(at(-5.0, -9.0), at(5.0, 7.0)), 1.0);
            line(at(-2.0, 9.5), at(2.0, 9.5), 1.2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_goes_by_size() {
        let of = |n: [Now; 5]| whole(&Kind::ALL.into_iter().zip(n).collect::<Vec<_>>());
        let wait = || Now::Waiting;
        assert_eq!(of([wait(), wait(), wait(), wait(), wait()]), 0.0);
        assert_eq!(of([Now::Done, Now::Done, Now::Done, Now::Done, Now::Done]), 1.0);
        // what this computer can't run isn't waited for
        assert_eq!(of([Now::Done, Now::Done, Now::Done, Now::Done, Now::Never(String::new())]), 1.0);
        let small = of([wait(), wait(), wait(), Now::Done, wait()]);
        let half = of([wait(), wait(), Now::Busy(Some(0.5), String::new()), wait(), wait()]);
        assert!(small < 0.01 && half > 0.2 && half < 0.25);
    }

    #[test]
    fn rows_are_even() {
        assert_eq!((columns(9, 5), columns(5, 5), columns(5, 6), columns(4, 6), columns(3, 7), columns(2, 5), columns(0, 5)), (5, 5, 3, 3, 3, 2, 1));
    }

    #[test]
    fn two_consoles_in_one_tile() {
        let busy = |p: Option<f32>| Now::Busy(p, "x".into());
        assert_eq!(together(vec![Now::Done]), Now::Done);
        assert_eq!(together(vec![Now::Done, Now::Done]), Now::Done);
        assert_eq!(together(vec![Now::Done, busy(None)]), busy(Some(0.5)));
        assert_eq!(together(vec![Now::Waiting, busy(None)]), busy(None));
        assert_eq!(together(vec![Now::Done, busy(Some(0.5))]), busy(Some(0.75)));
        assert_eq!(together(vec![Now::Done, Now::Failed("why".into())]), Now::Failed("why".into()));
        assert_eq!(together(vec![Now::Waiting, Now::Failed("why".into())]), Now::Waiting);
    }
}
