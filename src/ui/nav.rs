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
/// How long after the controller's input Steam's keys for it are dropped.
const PAD_ECHO: Duration = Duration::from_millis(200);
const REPEAT_DELAY: Duration = Duration::from_millis(380);
const REPEAT_EVERY: Duration = Duration::from_millis(110);

fn key_of(d: Dir) -> Key {
    match d {
        Dir::Up => Key::ArrowUp,
        Dir::Down => Key::ArrowDown,
        Dir::Left => super::mirror::key(Key::ArrowLeft),
        Dir::Right => super::mirror::key(Key::ArrowRight),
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

/// For a text field: is its cursor at the end an arrow leaves it by (Left at its start, Right at its end, Up on its
/// first line, Down on its last)? None when it isn't a text field (or isn't known: see TextInfo).
fn text_edge(ctx: &egui::Context, id: egui::Id, key: Key) -> Option<bool> {
    let info = ctx.data(|d| d.get_temp::<super::TextInfo>(id))?;
    let state = egui::TextEdit::load_state(ctx, id)?;
    // a field just focused has no cursor yet: it goes to the end
    let c = match state.cursor.char_range() {
        Some(r) if r.primary != r.secondary => return Some(false), // text is selected: the arrows are for that
        Some(r) => r.primary.index,
        None => info.len,
    };
    Some(match key {
        Key::ArrowLeft | Key::ArrowRight => {
            if (key == Key::ArrowLeft) != info.against { c == 0 } else { c >= info.len }
        }
        Key::ArrowUp => c <= info.first_line_end,
        Key::ArrowDown => c >= info.last_line_start && !info.own_down,
        _ => false,
    })
}

impl Gui {
    /// What the controllers did since the last frame, as keys (only while the window has the focus: a game being
    /// played has the controller then).
    pub(super) fn pad_input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        crate::controllers::window(raw.focused);
        let now = Instant::now();
        let events: Vec<PadEvent> = std::iter::from_fn(|| self.pad_rx.try_recv().ok()).filter(|_| raw.focused).collect();
        if !events.is_empty() {
            self.pad_last = Some(now);
        }
        // Steam's desktop controller layout (the Steam Deck's desktop mode) types keys for the controller as well (the
        // arrows, Enter for A, Escape for B), a little after the controller's own input: those keys are dropped, so
        // each press moves once. A keyboard used with the controller untouched still types.
        let steam_keys = self.pad_held.is_some() || self.pad_last.is_some_and(|t| now.duration_since(t) < PAD_ECHO);
        if steam_keys {
            raw.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
        }
        for e in events {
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
                PadEvent::Press(Button::ZoomOut) => self.pad_zoom -= 1,
                PadEvent::Press(Button::ZoomIn) => self.pad_zoom += 1,
            }
        }
        if !raw.focused {
            self.pad_held = None;
        }
        if matches!(self.dialog, Some(super::dialogs::Dialog::Settings { .. })) {
            // Ctrl+Tab and Ctrl+Shift+Tab: another settings section (Tab alone moves between the controls)
            raw.events.retain(|e| match e {
                egui::Event::Key { key: Key::Tab, pressed, modifiers, .. } if modifiers.ctrl => {
                    if *pressed {
                        self.settings_step += if modifiers.shift { -1 } else { 1 };
                    }
                    false
                }
                _ => true,
            });
        }
        if self.dialog.is_some() {
            // in a dialog (the game menu too) the arrows go through its controls in the order they're shown, as Tab
            // does: Down and Right to the next, Up and Left to the one before. egui's own guess at the nearest control
            // that way can skip around. A text field keeps the arrows that move its cursor.
            let focused = ctx.memory(|m| m.focused());
            for e in &mut raw.events {
                if let egui::Event::Key { key, modifiers, .. } = e {
                    if !modifiers.is_none() || !matches!(key, Key::ArrowUp | Key::ArrowLeft | Key::ArrowDown | Key::ArrowRight) {
                        continue;
                    }
                    if focused.and_then(|f| text_edge(ctx, f, *key)) == Some(false) {
                        continue;
                    }
                    let back = matches!(key, Key::ArrowUp | Key::ArrowLeft);
                    *key = Key::Tab;
                    modifiers.shift = back;
                }
            }
        } else if !self.output_arrows(ctx, raw) && !self.top_bar_arrows(ctx, raw) {
            self.release_arrows(ctx, raw);
        }
        if let Some((d, next)) = &mut self.pad_held {
            if now >= *next {
                push_key(raw, key_of(*d));
                *next = now + REPEAT_EVERY;
            }
            ctx.request_repaint_after(next.saturating_duration_since(now));
        }
    }

    /// In a job's output, Left and Right go between its two buttons, Up and Down through its lines. True when the focus is there.
    fn output_arrows(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) -> bool {
        let Some(buttons) = self.output_keys.filter(|_| self.output_job.is_some()) else { return false };
        let Some(mut at) = ctx.memory(|m| m.focused()).and_then(|f| buttons.iter().position(|b| *b == f)) else { return false };
        raw.events.retain(|e| {
            let egui::Event::Key { key, pressed, modifiers, .. } = e else { return true };
            if !modifiers.is_none() {
                return true;
            }
            let lines = match key {
                Key::ArrowLeft | Key::ArrowRight => 0.0,
                Key::ArrowUp => 3.0,
                Key::ArrowDown => -3.0,
                Key::PageUp => 15.0,
                Key::PageDown => -15.0,
                _ => return true,
            };
            if *pressed && lines == 0.0 {
                at = 1 - at;
            } else if *pressed {
                self.output_scroll += lines;
            }
            false
        });
        ctx.memory_mut(|m| m.request_focus(buttons[at]));
        true
    }

    /// Back from the top bar to the games, the selected one in view (the first result if the search hid it).
    pub(super) fn back_to_games(&mut self) {
        let visible: Vec<String> = self.visible_apps().iter().map(|a| a.id()).collect();
        if !self.selected.as_ref().map(|s| visible.contains(s)).unwrap_or(false) {
            self.selected = visible.first().cloned();
        }
        self.scroll.reveal(super::scroll::Reveal::Glide);
    }

    /// To the first button of a library that shows no games: with the next picture, or this press would go on to the one after it.
    fn into_empty(&mut self, ctx: &egui::Context) {
        self.to_empty = self.empty_first;
        ctx.request_repaint();
    }

    /// In the top bar the arrows go along it, left to right as it's laid out (the search's cursor first moves through
    /// its text), and Down goes back to the games. Done before egui reads the keys, whose own guess at the nearest
    /// control can land elsewhere. True when the focus is in the top bar.
    fn top_bar_arrows(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) -> bool {
        if self.dialog.is_some() || ctx.memory(|m| m.any_popup_open()) {
            return false;
        }
        let Some(f) = ctx.memory(|m| m.focused()) else { return false };
        let Some(i) = self.top_items.iter().position(|x| *x == f) else { return false };
        // a text field: only from its ends
        let cursor = egui::TextEdit::load_state(ctx, f).and_then(|s| s.cursor.char_range()).filter(|r| r.primary == r.secondary).map(|r| r.primary.index);
        let info = ctx.data(|d| d.get_temp::<super::TextInfo>(f));
        let len = info.map(|t| t.len);
        // a field just focused has no cursor yet: it goes to the end
        let cursor = cursor.or(len);
        let text = egui::TextEdit::load_state(ctx, f).is_some();
        // each arrow in turn (several can come in one frame); None: back to the games
        let mut pos = Some(i);
        let mut moved = false;
        raw.events.retain(|e| {
            let egui::Event::Key { key, pressed, modifiers, .. } = e else { return true };
            if !modifiers.is_none() || !matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown) {
                return true;
            }
            let Some(p) = pos else { return true }; // already back in the games: the rest are theirs
            // the search's cursor moves through its text first, until the focus has moved off it
            let in_text = text && p == i && !moved;
            let at_start = !in_text || cursor == Some(0);
            let at_end = !in_text || (cursor.is_some() && cursor == len);
            let (at_start, at_end) = if info.is_some_and(|t| t.against) { (at_end, at_start) } else { (at_start, at_end) };
            let next = match key {
                Key::ArrowLeft if at_start => Some(p.saturating_sub(1)),
                Key::ArrowRight if at_end => Some((p + 1).min(self.top_items.len() - 1)),
                Key::ArrowDown => None,
                Key::ArrowUp => Some(p),
                _ => return true, // moves the cursor in the text
            };
            if *pressed {
                pos = next;
                moved = true;
            }
            false
        });
        if moved {
            match pos {
                Some(p) => ctx.memory_mut(|m| m.request_focus(self.top_items[p])),
                None => {
                    ctx.memory_mut(|m| m.surrender_focus(f));
                    self.back_to_games();
                    self.into_empty(ctx);
                }
            }
        }
        true
    }

    /// A text field claims the arrows (to move its cursor). At its ends they leave it instead, for the nearest control
    /// that way: Left at its start, Right at its end, Up on its first line, Down on its last. Set before egui reads this
    /// frame's keys.
    fn release_arrows(&self, ctx: &egui::Context, raw: &egui::RawInput) {
        let Some(id) = ctx.memory(|m| m.focused()) else { return };
        let (mut h, mut v) = (false, false);
        for e in &raw.events {
            if let egui::Event::Key { key, pressed: true, modifiers, .. } = e {
                if modifiers.is_none() && text_edge(ctx, id, *key) == Some(true) {
                    match key {
                        Key::ArrowLeft | Key::ArrowRight => h = true,
                        _ => v = true,
                    }
                }
            }
        }
        if h || v {
            let filter = egui::EventFilter { horizontal_arrows: !h, vertical_arrows: !v, tab: false, escape: false };
            ctx.memory_mut(|m| m.set_focus_lock_filter(id, filter));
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
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::B)) {
            self.toggle_sidebar();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
            self.read_again();
        }
        // the grid's zoom: Ctrl with - and + (or =) and 0, Ctrl with the mouse wheel, a controller's shoulder buttons
        let pad_zoom = std::mem::take(&mut self.pad_zoom);
        if matches!(self.dialog, Some(super::dialogs::Dialog::Settings { .. })) {
            self.settings_step += pad_zoom;
        }
        if self.dialog.is_none() && !ctx.memory(|m| m.any_popup_open()) {
            for _ in 0..pad_zoom.abs() {
                self.zoom_step(pad_zoom.signum());
            }
            let (out, inn, reset, wheel) = ctx.input_mut(|i| (
                i.consume_key(Modifiers::COMMAND, Key::Minus),
                i.consume_key(Modifiers::COMMAND, Key::Plus) || i.consume_key(Modifiers::COMMAND, Key::Equals)
                    || i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Equals),
                i.consume_key(Modifiers::COMMAND, Key::Num0),
                i.zoom_delta()));
            if out {
                self.zoom_step(-1);
            }
            if inn {
                self.zoom_step(1);
            }
            if reset {
                self.zoom_step(0);
            }
            if (wheel - 1.0).abs() > 0.001 && self.settings.view == crate::settings::ViewMode::Grid {
                self.set_zoom(self.zoom() * wheel);
            }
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
        if self.output_job.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.output_job = None;
            return;
        }
        let search_id = egui::Id::new(super::SEARCH_ID);
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            ctx.memory_mut(|m| m.request_focus(search_id));
            return;
        }
        // a text field has the keys (egui's wants_keyboard_input is any focused widget)
        let focused = ctx.memory(|m| m.focused());
        if focused.map(|f| egui::TextEdit::load_state(ctx, f).is_some()).unwrap_or(false) {
            return;
        }

        if pad_menu
            || (focused.is_none() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space)))
            || ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F10))
        {
            self.open_game_menu();
            return;
        }

        // a control in the top bar keeps its keys (Enter presses it)
        if focused.map(|f| self.top_items.contains(&f)).unwrap_or(false) {
            return;
        }

        let shown = self.shown().len();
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
                to = Some(shown.saturating_sub(1));
            }
        });
        if (step.is_some() || to.is_some()) && shown > 0 {
            let ids: Vec<String> = self.visible_apps().iter().map(|a| a.id()).collect();
            // the arrows are for the library: a button the mouse or Tab left focused lets go of them
            if let Some(f) = focused {
                ctx.memory_mut(|m| m.surrender_focus(f));
            }
            let cur = self.selected.as_ref().and_then(|s| ids.iter().position(|i| i == s));
            // up from the first row: the top bar, at the search
            if to.is_none() && step == Some(-cols) && cur.map(|c| c < cols as usize).unwrap_or(true) {
                ctx.memory_mut(|m| m.request_focus(search_id));
                return;
            }
            let next = match to {
                Some(t) => t,
                None => moved(cur, step.unwrap_or(0), cols as usize, ids.len()),
            };
            self.selected = Some(ids[next].clone());
            self.settings.last_selected = self.selected.clone();
            self.scroll.reveal(super::scroll::Reveal::Glide);
            return;
        }
        // (without games the arrows are for the buttons there: from the first on, egui goes to the nearest)
        if step.is_some() && focused.is_none() {
            self.into_empty(ctx);
        }
        if focused.is_some() {
            return; // Enter presses the focused button
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            // (never one that the search or the filter hides)
            match self.selected_app().cloned().filter(|a| self.visible_apps().iter().any(|v| v.id() == a.id())) {
                Some(a) => self.play(&a),
                None if !self.visible_apps().is_empty() => self.back_to_games(),
                None => {}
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
