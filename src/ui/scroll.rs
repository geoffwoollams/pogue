//! Where a list of games is scrolled to: the library's cards or rows, and arcade mode's cards. All rows are as high as each
//! other, so where any game is follows from its place in the list, whether or not it was painted. The place is kept when
//! the list or the layout changes, and the selected game is brought into view by a movement of its own.
//!
//! In a frame: `begin`, then in egui's scroll area (given `Held::offset` to show) `dragged`, the games, and `arranged`;
//! after it, `end`.

use eframe::egui::{self, Rect};

/// How stiffly the view is drawn to where it goes (per second): more when it's far behind, up to STIFFEST.
const STIFF: f32 = 22.0;
const CATCH_UP: f32 = 120.0;
const STIFFEST: f32 = 45.0;

/// Where the rows are, as laid out now.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Places {
    /// Where the first row starts, from the top of what scrolls.
    pub lead: f32,
    /// From one row's top to the next one's.
    pub pitch: f32,
    pub high: f32,
    pub per_row: usize,
    /// How high the view is, and all that scrolls in it.
    pub view: f32,
    pub content: f32,
    /// The room left round a row that is brought into view.
    pub margin: f32,
}

impl Places {
    fn top(&self, at: usize) -> f32 {
        self.lead + (at / self.per_row.max(1)) as f32 * self.pitch
    }

    /// The same places as `was`, where what was measured differs by no more than a measurement does: rows measured off a
    /// screen that is scrolled by fractions of a point aren't exactly as far apart each time.
    fn steadied(mut self, was: Option<&Places>) -> Places {
        // (egui lays out on a grid of 32nds of a point)
        for v in [&mut self.lead, &mut self.pitch, &mut self.view, &mut self.content] {
            *v = (*v * 32.0).round() / 32.0;
        }
        if let Some(w) = was {
            for (v, old) in [(&mut self.lead, w.lead), (&mut self.pitch, w.pitch), (&mut self.view, w.view), (&mut self.content, w.content)] {
                if (*v - old).abs() < 0.1 {
                    *v = old;
                }
            }
        }
        self
    }

    fn end(&self) -> f32 {
        (self.content - self.view).max(0.0)
    }

    /// The offset nearest to `from` that shows the whole of the game at `at` (its top, if the view is too low for it).
    fn showing(&self, from: f32, at: usize) -> f32 {
        let high = self.top(at) - self.margin;
        let low = (self.top(at) + self.high + self.margin - self.view).min(high);
        from.clamp(low, high).clamp(0.0, self.end())
    }

    fn in_view(&self, top: f32, offset: f32) -> bool {
        let middle = top + self.high / 2.0 - offset;
        (0.0..=self.view).contains(&middle)
    }
}

/// How the selected game is to be shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reveal {
    /// Moving there, no further than needed.
    Glide,
    /// At once, in the middle: when the list is first shown.
    Start,
}

/// The list as it was last laid out, to keep the place by.
struct Was {
    places: Places,
    list: u64,
    /// Games and where their rows started: the selected one, and those on the screen.
    selected: Option<(String, f32)>,
    seen: Vec<(String, f32)>,
}

/// What a frame's calls hand on to each other.
pub struct Held {
    /// What the scroll area is to show.
    pub offset: f32,
    /// Where the area is on the screen, and how high.
    area: Rect,
    pub view: f32,
    seen: f32,
    moved: bool,
}

#[derive(Default)]
pub struct Scroll {
    pub offset: f32,
    speed: f32,
    goal: Option<f32>,
    reveal: Option<Reveal>,
    /// When it last moved.
    at: Option<f64>,
    was: Option<Was>,
}

impl Scroll {
    pub fn reveal(&mut self, how: Reveal) {
        // (what is still to be shown for the first time stays so)
        if self.reveal != Some(Reveal::Start) || how == Reveal::Start {
            self.reveal = Some(how);
        }
    }

    /// The player scrolled (the wheel, the bar, a finger): the view is theirs.
    pub fn user(&mut self, offset: f32) {
        self.offset = offset.max(0.0);
        self.stop();
        self.reveal = None;
    }

    /// A press in the list ends a movement where it is.
    pub fn stop(&mut self) {
        (self.goal, self.at, self.speed) = (None, None, 0.0);
    }

    pub fn moving(&self) -> bool {
        self.goal.is_some()
    }

    /// Before the scroll area that takes the rest of `ui`.
    pub fn begin(&mut self, ui: &egui::Ui) -> Held {
        let area = ui.available_rect_before_wrap();
        if ui.rect_contains_pointer(area) && ui.input(|i| i.pointer.any_pressed()) {
            self.stop();
        }
        let offset = self.step(ui.input(|i| i.time));
        Held { offset, area, view: ui.available_height(), seen: offset, moved: false }
    }

    /// First in the scroll area: a finger dragging the games has moved them already.
    pub fn dragged(&mut self, ui: &egui::Ui, held: &mut Held) {
        held.seen = held.area.top() - ui.min_rect().top();
        if (held.seen - held.offset).abs() > 1.0 {
            self.user(held.seen);
        }
    }

    /// Last in the scroll area, after `arrange`: what was just painted may belong somewhere else, and is then laid out
    /// once more before it is shown.
    pub fn arranged(&mut self, ui: &egui::Ui, held: &mut Held) {
        if (self.offset - held.seen).abs() > 0.5 {
            held.moved = true;
            ui.ctx().request_discard("a list keeps its place");
            ui.ctx().request_repaint();
        }
        if self.moving() {
            ui.ctx().request_repaint();
        }
    }

    /// After the scroll area, which shows `offset` now: the wheel and the scroll bar act after the games are laid out.
    pub fn end(&mut self, held: &Held, offset: f32) {
        if !held.moved && (offset.max(0.0) - self.offset.max(0.0)).abs() > 1.0 {
            self.user(offset);
        }
    }

    /// Moves on to the time `now`, and gives the offset to lay out with. The same time again changes nothing.
    pub fn step(&mut self, now: f64) -> f32 {
        let Some(goal) = self.goal else { return self.offset };
        let dt = self.at.map_or(1.0 / 60.0, |t| (now - t).clamp(0.0, 0.05)) as f32;
        if dt <= 0.0 {
            return self.offset;
        }
        let view = self.was.as_ref().map_or(600.0, |w| w.places.view).max(1.0);
        let far = self.offset - goal;
        // a damped spring, worked out exactly: it keeps its speed when the goal moves, and doesn't depend on the frame rate
        let stiff = (STIFF + CATCH_UP * far.abs() / view).min(STIFFEST);
        let t = (self.speed + stiff * far) * dt;
        let fade = (-stiff * dt).exp();
        self.speed = (self.speed - stiff * t) * fade;
        let left = (far + t) * fade;
        if left * far <= 0.0 || (left.abs() < 0.5 && self.speed.abs() < 20.0) {
            self.offset = goal;
            self.stop();
        } else {
            self.offset = goal + left;
            self.at = Some(now);
        }
        self.offset
    }

    /// After a layout: `list` changes with the games shown or their order, `selected` is the selected game's place among
    /// the `count` shown, `id` names the game at a place and `find` gives a game's place. `still`: no movement.
    /// `offset` is then where the view has to be.
    pub fn arrange(&mut self, places: Places, list: u64, count: usize, selected: Option<usize>, still: bool, id: impl Fn(usize) -> String,
                   find: impl Fn(&str) -> Option<usize>) {
        let places = places.steadied(self.was.as_ref().map(|w| &w.places));
        let end = places.end();
        if let Some(was) = self.was.as_ref().filter(|w| w.places != places || w.list != list) {
            let before = self.offset;
            let held = was.selected.as_ref().filter(|(_, top)| self.goal.is_some() || was.places.in_view(*top, before))
                .and_then(|(id, top)| Some((find(id)?, *top - before)));
            self.offset = match held {
                // the selected game stays where it was on the screen, as far as the ends of the list let it
                Some((at, y)) => {
                    let to = (places.top(at) - y).clamp(0.0, end);
                    if self.goal.is_some() { to } else { places.showing(to, at) }
                }
                // at the very top stays at the very top
                None if before <= 0.5 => 0.0,
                // or else what is on the screen stays
                None => was.seen.iter().find_map(|(id, top)| Some((places.top(find(id)?) - (*top - before)).clamp(0.0, end))).unwrap_or(before.min(end)),
            };
            let moved = self.offset - before;
            self.goal = self.goal.map(|g| (g + moved).clamp(0.0, end));
        }
        self.offset = self.offset.clamp(0.0, end);
        if let (Some(how), Some(at)) = (self.reveal, selected) {
            self.reveal = None;
            match how {
                Reveal::Start => {
                    self.stop();
                    self.offset = (places.top(at) + places.high / 2.0 - places.view / 2.0).clamp(0.0, end);
                }
                Reveal::Glide => {
                    // (from where it is going already: a held key doesn't stop at each row)
                    let to = places.showing(self.goal.unwrap_or(self.offset), at);
                    if still {
                        self.stop();
                        self.offset = to;
                    } else if (to - self.offset).abs() > 0.5 {
                        self.goal = Some(to);
                    } else {
                        self.stop();
                    }
                }
            }
        }
        let first = ((self.offset - places.lead - places.high) / places.pitch.max(1.0)).ceil().max(0.0) as usize * places.per_row.max(1);
        let rows = (places.view / places.pitch.max(1.0)).ceil() as usize + 1;
        self.was = Some(Was {
            places,
            list,
            selected: selected.map(|at| (id(at), places.top(at))),
            seen: (first..count).take(rows * places.per_row.max(1)).map(|at| (id(at), places.top(at))).collect(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of 100 in a view of 500.
    fn places(count: usize, per_row: usize) -> Places {
        Places { lead: 10.0, pitch: 100.0, high: 90.0, per_row, view: 500.0, content: 20.0 + count.div_ceil(per_row) as f32 * 100.0, margin: 5.0 }
    }

    fn lay(s: &mut Scroll, names: &[String], per_row: usize, selected: &str, list: u64) {
        let at = names.iter().position(|n| n == selected);
        s.arrange(places(names.len(), per_row), list, names.len(), at, false, |i| names[i].clone(), |id| names.iter().position(|n| n == id));
    }

    fn names(of: std::ops::Range<usize>) -> Vec<String> {
        of.map(|i| format!("game {i:04}")).collect()
    }

    fn top(s: &Scroll, names: &[String], per_row: usize, which: &str) -> f32 {
        places(names.len(), per_row).top(names.iter().position(|n| n == which).unwrap()) - s.offset
    }

    fn shows(s: &Scroll, names: &[String], per_row: usize, which: &str) -> bool {
        let y = top(s, names, per_row, which);
        y >= 0.0 && y + 90.0 <= 500.0
    }

    #[test]
    fn selected_stays_while_the_list_grows_and_widens() {
        let mut s = Scroll::default();
        s.reveal(Reveal::Start);
        let few = names(200..300);
        lay(&mut s, &few, 1, "game 0250", 1);
        assert!(shows(&s, &few, 1, "game 0250"));
        let y = top(&s, &few, 1, "game 0250");
        // games before and after it come
        let many = names(0..600);
        lay(&mut s, &many, 1, "game 0250", 2);
        assert_eq!(top(&s, &many, 1, "game 0250"), y);
        // the window grows: more columns, less to scroll
        lay(&mut s, &many, 6, "game 0250", 2);
        assert!(shows(&s, &many, 6, "game 0250"));
        assert!(!s.moving());
    }

    #[test]
    fn a_measurement_that_wavers_moves_nothing() {
        let mut s = Scroll::default();
        let list = names(0..500);
        let lay = |s: &mut Scroll, by: f32| {
            let p = Places { pitch: 100.0 + by, lead: 10.0 - by, ..places(list.len(), 1) };
            s.arrange(p, 1, list.len(), Some(400), false, |i| list[i].clone(), |id| list.iter().position(|n| n == id));
        };
        s.reveal(Reveal::Start);
        lay(&mut s, 0.0);
        let at = s.offset;
        for by in [0.014, -0.012, 0.016, -0.015] {
            lay(&mut s, by);
            assert_eq!(s.offset, at, "{by}");
        }
    }

    #[test]
    fn a_player_who_scrolled_away_keeps_what_is_shown() {
        let mut s = Scroll::default();
        let list = names(100..400);
        lay(&mut s, &list, 1, "game 0100", 1);
        s.user(12_345.0);
        lay(&mut s, &list, 1, "game 0100", 1);
        let seen = "game 0224";
        let y = top(&s, &list, 1, seen);
        let more = names(0..500);
        lay(&mut s, &more, 1, "game 0100", 2);
        assert_eq!(top(&s, &more, 1, seen), y);
    }

    #[test]
    fn a_list_at_its_top_stays_there_unless_the_selected_game_is_shown() {
        let mut s = Scroll::default();
        let list = names(100..400);
        lay(&mut s, &list, 1, "game 0300", 1);
        lay(&mut s, &names(0..400), 1, "game 0300", 2);
        assert_eq!(s.offset, 0.0);
    }

    /// Steps at 60 frames a second until it stands, giving every offset.
    fn run(s: &mut Scroll, now: &mut f64) -> Vec<f32> {
        let mut all = vec![s.offset];
        while s.moving() {
            *now += 1.0 / 60.0;
            all.push(s.step(*now));
            assert!(all.len() < 600, "it never arrives");
        }
        all
    }

    #[test]
    fn a_glide_never_jumps_and_ends_exactly() {
        let (mut s, mut now) = (Scroll::default(), 0.0);
        let list = names(0..600);
        lay(&mut s, &list, 1, "game 0000", 1);
        // a key held down: the next row every few frames
        let mut all = vec![s.offset];
        for i in 1..80 {
            s.reveal(Reveal::Glide);
            lay(&mut s, &list, 1, &list[i], 1);
            for _ in 0..3 {
                now += 1.0 / 60.0;
                all.push(s.step(now));
            }
            // (never far behind the selected game)
            assert!(i < 10 || top(&s, &list, 1, &list[i]) < 500.0 + 250.0, "row {i} is {} below", top(&s, &list, 1, &list[i]));
        }
        all.extend(run(&mut s, &mut now));
        assert!(all.windows(2).all(|w| w[1] >= w[0] && w[1] - w[0] < 120.0), "{all:?}");
        assert_eq!(s.offset, places(600, 1).showing(0.0, 79));
        // a long way: still a movement, and soon over
        s.reveal(Reveal::Glide);
        lay(&mut s, &list, 1, "game 0599", 1);
        let all = run(&mut s, &mut now);
        assert!(all.len() > 8 && all.len() < 90, "{}", all.len());
        assert_eq!(s.offset, places(600, 1).showing(0.0, 599).max(s.offset));
    }

    #[test]
    fn without_motion_it_is_there_at_once() {
        let mut s = Scroll::default();
        let list = names(0..600);
        lay(&mut s, &list, 1, "game 0000", 1);
        s.reveal(Reveal::Glide);
        s.arrange(places(600, 1), 1, 600, Some(300), true, |i| list[i].clone(), |id| list.iter().position(|n| n == id));
        assert!(!s.moving() && shows(&s, &list, 1, "game 0300"));
    }
}
