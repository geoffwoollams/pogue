//! Moving through the library without a mouse: the keyboard, and controllers (gamepad.rs) turned into keys.
//!
//! In the library the arrows (or the D-pad and left stick) move the selection, Enter (A) plays, Space or Shift+F10 (X, Y,
//! Start) opens the game menu, Escape (B) clears the search, F11 (Select) switches fullscreen, Ctrl+F or typing
//! searches. In dialogs and the game menu, the arrows and Tab move between their buttons and Enter (A) presses one.
use super::Gui;
use crate::gamepad::{Button, Dir, PadEvent};
use eframe::egui::{self, Key, Modifiers};
use std::time::{Duration, Instant};

/// A held direction repeats after this, then this often.
const REPEAT_DELAY: Duration = Duration::from_millis(380);
const REPEAT_EVERY: Duration = Duration::from_millis(110);

fn key_of(d: Dir) -> Key {
    match d {
        Dir::Up => Key::ArrowUp,
        Dir::Down => Key::ArrowDown,
        Dir::Left => Key::ArrowLeft,
        Dir::Right => Key::ArrowRight,
    }
}

fn push_key(raw: &mut egui::RawInput, key: Key) {
    for pressed in [true, false] {
        raw.events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
    }
}

/// Where a step (±1 across, ±columns down and up, or a page of rows) from `cur` lands among `len` games: nothing selected
/// starts at the first; left of the first stays; up from the first row stays in its column; past the end is the last.
fn moved(cur: Option<usize>, step: isize, cols: usize, len: usize) -> usize {
    let Some(c) = cur else { return 0 };
    let n = c as isize + step;
    if n < 0 {
        if step.unsigned_abs() == 1 { c } else { c % cols.max(1) }
    } else {
        (n as usize).min(len.saturating_sub(1))
    }
}

impl Gui {
    /// What the controllers did since the last frame, as keys (only while the window has the focus: a game being
    /// played has the controller then).
    pub(super) fn pad_input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let now = Instant::now();
        while let Ok(e) = self.pad_rx.try_recv() {
            if !raw.focused {
                continue;
            }
            match e {
                PadEvent::Dir(d) => {
                    self.pad_held = d.map(|d| (d, now + REPEAT_DELAY));
                    if let Some(d) = d {
                        push_key(raw, key_of(d));
                    }
                }
                PadEvent::Press(Button::Accept) => push_key(raw, Key::Enter),
                PadEvent::Press(Button::Back) => push_key(raw, Key::Escape),
                PadEvent::Press(Button::Menu) => self.pad_menu = true,
                PadEvent::Press(Button::View) => self.pad_view = true,
            }
        }
        if !raw.focused {
            self.pad_held = None;
        }
        // in a dialog with nothing focused yet the arrows find nothing to move from: they start at its first control
        if self.dialog.is_some() && ctx.memory(|m| m.focused().is_none()) {
            for e in &mut raw.events {
                if let egui::Event::Key { key, modifiers, .. } = e {
                    let back = matches!(key, Key::ArrowUp | Key::ArrowLeft);
                    if matches!(key, Key::ArrowUp | Key::ArrowLeft | Key::ArrowDown | Key::ArrowRight) {
                        *key = Key::Tab;
                        modifiers.shift = back;
                    }
                }
            }
        }
        if let Some((d, next)) = &mut self.pad_held {
            if now >= *next {
                push_key(raw, key_of(*d));
                *next = now + REPEAT_EVERY;
            }
            ctx.request_repaint_after(next.saturating_duration_since(now));
        }
    }

    pub(super) fn toggle_fullscreen(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!self.fullscreen));
    }

    /// The library's keys, before the panels are drawn.
    pub(super) fn nav_keys(&mut self, ctx: &egui::Context) {
        let pad_menu = std::mem::take(&mut self.pad_menu);
        if std::mem::take(&mut self.pad_view) || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F11)) {
            self.toggle_fullscreen(ctx);
        }
        if self.updating() || self.frames <= 5 {
            return;
        }
        if self.dialog.is_some() {
            // a controller's menu button closes the game menu again
            if pad_menu && matches!(self.dialog, Some(super::dialogs::Dialog::GameMenu { .. })) {
                self.dialog = None;
            }
            return;
        }
        if ctx.memory(|m| m.any_popup_open()) {
            return;
        }
        let search_id = egui::Id::new(super::SEARCH_ID);
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            ctx.memory_mut(|m| m.request_focus(search_id));
            return;
        }
        // a text field has the keys
        if ctx.wants_keyboard_input() {
            return;
        }
        let focused = ctx.memory(|m| m.focused());
        if pad_menu
            || (focused.is_none() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space)))
            || ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F10))
        {
            self.open_game_menu();
            return;
        }

        let ids: Vec<String> = self.visible_apps().iter().map(|a| a.id()).collect();
        let cols = match self.settings.view {
            crate::settings::ViewMode::Grid => self.grid_cols.max(1),
            crate::settings::ViewMode::List => 1,
        } as isize;
        let page = cols * 3;
        let mut step: Option<isize> = None;
        let mut to: Option<usize> = None;
        ctx.input_mut(|i| {
            for (k, s) in [(Key::ArrowLeft, -1), (Key::ArrowRight, 1), (Key::ArrowUp, -cols), (Key::ArrowDown, cols),
                           (Key::PageUp, -page), (Key::PageDown, page)] {
                if i.consume_key(Modifiers::NONE, k) {
                    step = Some(s);
                }
            }
            if i.consume_key(Modifiers::NONE, Key::Home) {
                to = Some(0);
            }
            if i.consume_key(Modifiers::NONE, Key::End) {
                to = Some(ids.len().saturating_sub(1));
            }
        });
        if (step.is_some() || to.is_some()) && !ids.is_empty() {
            // the arrows are for the library: a button the mouse or Tab left focused lets go of them
            if let Some(f) = focused {
                ctx.memory_mut(|m| m.surrender_focus(f));
            }
            let cur = self.selected.as_ref().and_then(|s| ids.iter().position(|i| i == s));
            let next = match to {
                Some(t) => t,
                None => moved(cur, step.unwrap_or(0), cols as usize, ids.len()),
            };
            self.selected = Some(ids[next].clone());
            self.settings.last_selected = self.selected.clone();
            self.scroll_to_selected = true;
            return;
        }
        if focused.is_some() {
            return; // Enter presses the focused button
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            if let Some(a) = self.selected_app().cloned() {
                if !a.broken() {
                    self.play(&a);
                }
            }
            return;
        }
        if !self.search.is_empty() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.search.clear();
            return;
        }
        // typing searches: the search field takes the focus now, so it gets this frame's text itself, after what's there
        let typed = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(t) if !t.trim().is_empty())));
        if typed && !ctx.input(|i| i.modifiers.command || i.modifiers.alt) {
            ctx.memory_mut(|m| m.request_focus(search_id));
            let mut state = egui::TextEdit::load_state(ctx, search_id).unwrap_or_default();
            let end = egui::text::CCursor::new(self.search.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ctx, search_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::moved;

    #[test]
    fn moving_through_the_grid() {
        // 14 games, 6 to a row
        assert_eq!(moved(None, 1, 6, 14), 0);
        assert_eq!(moved(Some(0), -1, 6, 14), 0);
        assert_eq!(moved(Some(3), 1, 6, 14), 4);
        assert_eq!(moved(Some(3), 6, 6, 14), 9);
        assert_eq!(moved(Some(9), 6, 6, 14), 13); // down past the last row: the last game
        assert_eq!(moved(Some(4), -6, 6, 14), 4); // up from the first row stays
        assert_eq!(moved(Some(10), -18, 6, 14), 4); // a page up past the top: the first row, same column
        assert_eq!(moved(Some(13), 1, 6, 14), 13);
    }
}
