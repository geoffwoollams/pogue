//! The library: every app as a card (grid) or a row (list).
use super::fonts::{self, Weight};
use super::scroll::Places;
use super::{file_uri, theme, tint, Dim, Gui};
use crate::apps::App;
use crate::playable;
use crate::settings::ViewMode;
use crate::util;
use eframe::egui::{self, Color32, Rect, Sense, Vec2};

const CARD: Vec2 = Vec2::new(156.0, 212.0);
/// A row's height in the list.
const ROW: f32 = 58.0;
/// The room round the tile inside its card: a thin frame of the card's own colour.
const PAD: f32 = 3.0;
/// What a selected card draws outside its place: it grows, and has an outline and a shadow.
const MARGIN: f32 = 40.0;
/// Between the cards.
const GAP: f32 = 20.0;
/// How much larger the selected card is on each side, and each of several that are picked: those keep clear of each other.
const GROWN: f32 = 14.0;
const PICKED: f32 = 5.0;
/// The selected card's frame.
const FRAME: f32 = 3.0;
/// Around all the cards, so that nothing of a selected one is cut off.
const AROUND: f32 = GROWN + FRAME + 9.0;
const TILE: f32 = CARD.x - 2.0 * PAD;
/// The card sizes the zoom buttons, keys and controller step through (the slider goes anywhere between).
pub(super) const ZOOMS: [f32; 8] = [0.6, 0.7, 0.8, 0.9, 1.0, 1.15, 1.3, 1.5];

/// A card's size at a zoom: the tile scales with it, the text under it more gently (so it stays readable small and
/// doesn't shout large).
/// The two smallest card sizes: the name may take two lines, and there's no status line.
fn card_size(z: f32) -> Vec2 {
    let t = z.sqrt();
    // room under the tile for the name, on up to two lines
    Vec2::new(CARD.x * z, (PAD + TILE) * z + 50.0 * t)
}

/// How far a card or row is into being pointed at and being selected, each easing in and out over a moment.
/// Keyed on the game, not the place, so a re-sort doesn't set it off. `still`: at once.
fn eased(ui: &egui::Ui, a: &App, resp: &egui::Response, selected: bool, still: bool) -> (f32, f32) {
    let over = |secs: f32| if still { 0.0 } else { secs };
    let ctx = ui.ctx();
    let id = egui::Id::new(("item-ease", a.id()));
    let hover = ctx.animate_bool_with_time(id.with("hover"), resp.hovered(), over(0.12));
    let sel = ctx.animate_bool_with_time(id.with("selected"), selected, over(0.18));
    (hover, sel)
}

/// Notes where the first and the second row start (`n`: the row about to be laid out).
fn row_at(ui: &egui::Ui, rows: &mut (Option<f32>, Option<f32>), n: usize) {
    match n {
        0 => rows.0 = Some(ui.cursor().top()),
        1 => rows.1 = Some(ui.cursor().top()),
        _ => {}
    }
}

/// Whether what comes next in `ui`, `height` high, is on the screen or less than its own height away from it.
fn near(ui: &egui::Ui, height: f32) -> bool {
    let (top, clip) = (ui.cursor().top(), ui.clip_rect());
    top + 2.0 * height > clip.top() && top - height < clip.bottom()
}

/// `s` as it fits in `width` drawn in `font`: whole, or cut short with an ellipsis.
pub(super) fn fit(ui: &egui::Ui, s: &str, font: &egui::FontId, width: f32) -> String {
    let wide = |t: &str| ui.fonts(|f| f.layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE).size().x);
    if wide(s) <= width {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    // the most characters that fit with the ellipsis after them
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let t: String = chars[..mid].iter().collect();
        if wide(&format!("{}…", t.trim_end())) <= width { lo = mid } else { hi = mid - 1 }
    }
    let t: String = chars[..lo].iter().collect();
    format!("{}…", t.trim_end())
}

/// A selected card (or one that was, a moment ago), painted after the others.
struct Lifted {
    app: App,
    rect: Rect,
    hover: f32,
    sel: f32,
}

impl Lifted {
    /// What it throws on the cards beside it: a dark shadow and a blue glow.
    fn light(&self, ui: &egui::Ui) {
        let blue = theme::selected(ui);
        for (down, blur, spread, color) in [(6, 24, 2, Color32::from_black_alpha((200.0 * self.sel) as u8)),
                                            (0, 34, 8, blue.gamma_multiply(0.60 * self.sel)), (0, 14, 4, blue.gamma_multiply(0.62 * self.sel))] {
            ui.painter().add(egui::epaint::Shadow { offset: [0, down], blur, spread, color }.as_shape(self.rect, 0.0));
        }
    }
}

impl Gui {
    pub(super) fn zoom(&self) -> f32 {
        self.settings.grid_zoom.clamp(ZOOMS[0], ZOOMS[ZOOMS.len() - 1])
    }

    /// Sets the grid's zoom (saved).
    pub(super) fn set_zoom(&mut self, z: f32) {
        let z = z.clamp(ZOOMS[0], ZOOMS[ZOOMS.len() - 1]);
        if (z - self.settings.grid_zoom).abs() > 0.001 {
            self.settings.grid_zoom = z;
            self.settings.save();
        }
    }

    /// One step smaller (-1) or larger (1), or back to the usual size (0).
    pub(super) fn zoom_step(&mut self, dir: i32) {
        let z = self.zoom();
        let next = match dir {
            0 => 1.0,
            d if d < 0 => ZOOMS.iter().rev().copied().find(|&s| s < z - 0.01).unwrap_or(ZOOMS[0]),
            _ => ZOOMS.iter().copied().find(|&s| s > z + 0.01).unwrap_or(ZOOMS[ZOOMS.len() - 1]),
        };
        self.set_zoom(next);
    }

    /// The sidebar's colour eases toward the selected app's (or the window's own, as Settings says).
    pub(super) fn ease_shade(&mut self, ctx: &egui::Context) {
        let style = ctx.style();
        let (dark, base) = (style.visuals.dark_mode, style.visuals.panel_fill);
        let target = self.selected_app().filter(|_| self.settings.backdrop_art).and_then(|a| self.tints.of(a, dark)).map(|c| tint::tame(c, dark)).unwrap_or(base);
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        if tint::ease(&mut self.shade, target, dt) {
            ctx.request_repaint();
        }
    }

    pub(super) fn shade(&self) -> Color32 {
        Color32::from_rgb(self.shade[0] as u8, self.shade[1] as u8, self.shade[2] as u8)
    }

    /// An app's colour, made fit for tinting with.
    pub(super) fn tint_of(&self, ui: &egui::Ui, a: &App) -> Option<Color32> {
        let dark = ui.visuals().dark_mode;
        self.tints.of(a, dark).map(|c| tint::tame(c, dark))
    }

    /// The background of the sidebar: the selected app's colour, strongest in the top left, and its artwork.
    pub(super) fn backdrop(&self, ui: &egui::Ui, area: Rect) {
        let v = ui.visuals();
        let (left, right) = if v.dark_mode { (0.80, 0.54) } else { (0.58, 0.38) };
        // (never so much of it that what is written there can't be read)
        let [left, right] = [left, right].map(|k| theme::backdrop(tint::mix(v.panel_fill, self.shade(), k), v.dark_mode));
        tint::gradient(ui.painter(), area, left, right, tint::mix(left, right, 0.5));
        self.art.paint(ui.painter(), area, v.dark_mode, ui.input(|i| i.time));
    }

    pub(super) fn library(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::default().inner_margin(egui::Margin { left: 9, right: 1, top: 4, bottom: 4 });
        egui::CentralPanel::default().frame(frame.fill(ctx.style().visuals.panel_fill)).show(ctx, |ui| {
            self.empty_first = None;
            // (what floats over the foot of the library covers none of what there is to do in it)
            let under = self.notices_high + if self.notices_high > 0.0 { 32.0 } else { 0.0 };
            if !self.rt.installed() && self.apps.is_empty() {
                // while it downloads, the Updating popup says so
                if self.runtime_job.is_none() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(((ui.available_height() - under) * 0.4).max(20.0));
                        ui.label(egui::RichText::new(t!("wine-pogue isn't installed yet.")).size(theme::LARGE));
                        if self.arcade.is_none() {
                            ui.add_space(8.0);
                            ui.label(t!("No internet here? Another computer in your home that has Pogue can give this one its games, and what they run on."));
                            let get = ui.add(egui::Button::new(t!("Get it from another computer…")).min_size(egui::vec2(theme::WIDE, theme::HIGH)));
                            self.empty_first = Some(get.id);
                            if get.clicked() {
                                self.open_family();
                            }
                        }
                    });
                }
                return;
            }
            if let Some(e) = &self.apps_error {
                ui.colored_label(theme::red(ui), t!("Couldn't read the library: {e}", e));
            }
            self.folders_line(ui);
            let apps = self.shown();
            if apps.is_empty() {
                if self.apps_loading {
                    ui.centered_and_justified(|ui| super::shade::turning(ui, None));
                } else if self.apps.is_empty() || !self.looked_for() {
                    self.empty_state(ui, under);
                } else {
                    self.none_found(ui);
                }
                return;
            }
            // what isn't on the screen is only room, but for the game whose menu is open
            let menu = self.menu_open.take();
            let kept: Vec<usize> = apps.iter().enumerate().filter(|(_, i)| self.apps.get(**i).is_some_and(|a| menu.as_deref().is_some_and(|id| a.is(id))))
                .map(|(at, _)| at).collect();
            // where it is scrolled to is kept here (scroll.rs)
            let mut held = self.scroll.begin(ui);
            let view = held.view;
            let shown = egui::ScrollArea::vertical().auto_shrink([false; 2]).vertical_scroll_offset(held.offset).show(ui, |ui| {
                self.scroll.dragged(ui, &mut held);
                // where the first row starts and the second, and how high and how many a row
                let mut rows = (None, None);
                let (high, per_row, margin) = match self.settings.view {
                    ViewMode::Grid => (card_size(self.zoom()).y, 0, AROUND),
                    ViewMode::List => (ROW, 1, 0.0),
                };
                let mut per_row = per_row;
                match self.settings.view {
                    ViewMode::Grid => {
                        let size = card_size(self.zoom());
                        let (avail, card) = (ui.available_width(), size.x);
                        self.grid_cols = (((avail - 2.0 * (GROWN + FRAME) + GAP) / (card + GAP + 1.0)).floor() as usize).max(1);
                        ui.add_space(AROUND);
                        // the columns that fit, in the middle (the last row fills from the left, as in any grid)
                        let cols = self.grid_cols.min(apps.len().max(1));
                        per_row = cols;
                        // (a pixel a card to spare: egui rounds each card to whole pixels, which could wrap the last one)
                        let width = cols as f32 * (card + 1.0) + (cols as f32 - 1.0) * GAP;
                        // (above the cards beside them)
                        let mut lifted = Vec::new();
                        ui.horizontal(|ui| {
                            ui.add_space(((avail - width) / 2.0).max(0.0));
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
                                for (n, row) in apps.chunks(cols).enumerate() {
                                    row_at(ui, &mut rows, n);
                                    if !near(ui, size.y) && !kept.iter().any(|at| at / cols == n) {
                                        ui.allocate_space(egui::vec2(width, size.y));
                                        continue;
                                    }
                                    ui.horizontal(|ui| {
                                        for i in row {
                                            if let Some(a) = self.apps.get(*i).cloned() {
                                                lifted.extend(self.card(ui, a));
                                            }
                                        }
                                    });
                                }
                            });
                        });
                        for l in &lifted {
                            l.light(ui);
                        }
                        for l in &lifted {
                            self.paint_card(ui, &l.app, l.rect, l.hover, l.sel);
                        }
                        ui.add_space(AROUND);
                    }
                    ViewMode::List => {
                        ui.add_space(6.0);
                        for (at, i) in apps.iter().enumerate() {
                            row_at(ui, &mut rows, at);
                            if !near(ui, ROW) && !kept.contains(&at) {
                                ui.allocate_space(egui::vec2(ui.available_width(), ROW));
                            } else if let Some(a) = self.apps.get(*i).cloned() {
                                self.row(ui, &a);
                            }
                        }
                    }
                }
                let top = ui.min_rect().top();
                let lead = rows.0.unwrap_or(top) - top;
                let places = Places {
                    lead,
                    // (one row: nothing goes by what the next would be)
                    pitch: rows.1.zip(rows.0).map_or(high + ui.spacing().item_spacing.y.max(margin), |(b, a)| b - a),
                    high,
                    per_row,
                    view,
                    content: ui.min_rect().height(),
                    margin,
                };
                let selected = self.selected.as_ref().and_then(|s| apps.iter().position(|i| self.apps.get(*i).is_some_and(|a| a.is(s))));
                let list = self.shown_rev();
                let still = self.settings.reduce_motion;
                let id = |at: usize| self.apps.get(apps[at]).map(App::id).unwrap_or_default();
                let find = |id: &str| apps.iter().position(|i| self.apps.get(*i).is_some_and(|a| a.is(id)));
                self.scroll.arrange(places, list, apps.len(), selected, still, id, find);
                self.scroll.arranged(ui, &mut held);
            });
            self.scroll.end(&held, shown.state.offset.y);
        });
    }

    /// Whether only some of the games are asked for.
    fn looked_for(&self) -> bool {
        !self.search.is_empty() || self.settings.filter != Default::default() || self.settings.filter_only.is_some()
    }

    /// There are games, but none like those that are looked for.
    fn none_found(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(80.0);
            let text = if self.search.is_empty() { t!("There are no games of this kind here.") } else { t!("No game matches your search.") };
            ui.label(egui::RichText::new(text).size(theme::SUBTITLE));
            ui.add_space(8.0);
            let all = ui.button(t!("Show all games"));
            self.empty_first = Some(all.id);
            if all.clicked() {
                self.search.clear();
                (self.settings.filter, self.settings.filter_only) = Default::default();
                self.settings.save();
            }
        });
    }

    fn empty_state(&mut self, ui: &mut egui::Ui, under: f32) {
        use super::Pick;
        let scan = t!("Look for UWP games already on this PC");
        // (each with what is chosen for it)
        let mut ways = vec![
            (t!("Choose a folder with games…"), Some(Pick::LibraryFolder)),
            (t!("Install from a package file (.appx, .msix)…"), Some(Pick::Package)),
            (t!("Add an unpacked package folder…"), Some(Pick::Folder)),
            (t!("Install from a disc image…"), Some(Pick::Iso)),
            (scan, None),
        ];
        if self.arcade.is_none() {
            ways.push((t!("Get games from another computer in your home…"), None));
        }
        ways.push((t!("Add a Windows game: run its installer…"), Some(Pick::WinInstaller)));
        ways.push((t!("Add a Windows game: its installed folder…"), Some(Pick::WinFolder)));
        let font = egui::TextStyle::Button.resolve(ui.style());
        let widest = ways.iter().map(|(text, _)| ui.painter().layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x).fold(0.0, f32::max);
        let size = egui::vec2((widest.ceil() + 2.0 * theme::BUTTON_PAD.x).max(theme::WIDE), theme::HIGH);
        // (higher up where the room for it is small, and scrolled where that isn't enough)
        let room = (ui.available_height() - under).max(120.0);
        let above = (room - self.empty_high).clamp(12.0, 80.0);
        egui::ScrollArea::vertical().auto_shrink([false; 2]).max_height(room).drag_to_scroll(false).show(ui, |ui| super::in_view(ui, |ui| ui.vertical_centered(|ui| {
            ui.set_max_width(ui.available_width().min(640.0));
            ui.add_space(above);
            let top = ui.cursor().min.y;
            ui.label(egui::RichText::new(t!("No games yet")).size(theme::HEADING).title());
            ui.label(t!("Add games for Windows, consoles, Linux, Android and DOS, and Store (UWP) apps. \
                      Games from Steam, Lutris, Heroic and Bottles can show here too: tick them in Settings."));
            ui.add_space(16.0);
            for (text, pick) in ways {
                let r = ui.add(egui::Button::new(text).min_size(size));
                self.empty_first.get_or_insert(r.id);
                if r.clicked() {
                    match pick {
                        Some(p) => self.pick(p),
                        None if text == scan => self.scan_existing(),
                        None => self.open_family(),
                    }
                }
            }
            ui.add_space(10.0);
            ui.dim(t!("You can also drop a package file, a Windows installer or program, a Linux, Android or console game, a folder or a disc image (.iso, .cue/.bin, .mdf/.mds, .ccd/.img, .nrg) on this window."));
            self.empty_high = ui.cursor().min.y - top;
        })));
    }

    fn tile_color(ui: &egui::Ui, a: &App) -> Color32 {
        match a.background() {
            Some([r, g, b]) => Color32::from_rgb(r, g, b),
            None => theme::tile(ui),
        }
    }

    /// The app's icon in `rect`: a picture (solid edge to edge: Minecraft's, Halo Wars 2's) fills it, with no tile
    /// colour round it; a glyph on a transparent background (Calculator's, Camera's) sits on the tile colour with a
    /// little room round it, a Windows game's icon (Windows 3.x ones are small pixel art) with hardly any. Without a tile
    /// colour of its own, a glyph sits on a gradient of its own colours.
    /// Drawn with `p`, so a live tile sliding between it and a notification keeps it inside the card.
    pub(super) fn paint_icon(&self, ui: &egui::Ui, p: &egui::Painter, a: &App, rect: Rect, rounding: f32) {
        let Some(icon) = &a.icon else {
            self.paint_cover(ui, p, a, rect, rounding);
            return;
        };
        let image = egui::Image::new(file_uri(icon)).maintain_aspect_ratio(true);
        if self.tints.look(icon).is_some_and(|l| l.picture) {
            paint_image(ui, p, &image.corner_radius(rounding), rect);
            return;
        }
        // its own tile colour (Calculator's blue); without one, the gradient between its brightest and darkest colours
        // the sidebar uses, instead of a plain grey
        match self.tints.look(icon).and_then(|l| l.range).filter(|_| a.background().is_none()) {
            Some((bright, dark)) => {
                let ([r1, g1, b1], [r2, g2, b2]) = tint::widen(bright, dark);
                tint::angled(p, rect, rounding, Color32::from_rgb(r1, g1, b1), Color32::from_rgb(r2, g2, b2));
            }
            None => { p.rect_filled(rect, rounding, Self::tile_color(ui, a)); }
        }
        let room = if a.other_source() == Some(crate::others::Source::Windows) { 0.04 } else { 0.08 };
        paint_image(ui, p, &image, rect.shrink(rect.width() * room));
    }

    /// The picture of a game just off the screen, there when it is scrolled to.
    fn preload(&self, ui: &egui::Ui, a: &App) {
        if let Some(icon) = &a.icon {
            let _ = egui::Image::new(file_uri(icon)).load_for_size(ui.ctx(), Vec2::splat(TILE));
        }
    }

    fn status_line(&self, ui: &egui::Ui, a: &App) -> (String, Color32) {
        if self.is_running(a) {
            return (t!("Running").into(), theme::ok(ui));
        }
        if let Some(why) = playable::why(a) {
            return (why.short().into(), theme::warn(ui));
        }
        if self.starting.contains_key(&a.play_key()) {
            return (t!("Starting…").into(), theme::accent(ui));
        }
        let rec = self.records.get(&a.play_key()).cloned().unwrap_or_default();
        if rec.last_played > 0 {
            (t!("Opened {when}", when = util::human_when(rec.last_played)), theme::dim(ui))
        } else {
            (t!("Not opened yet").to_string(), theme::dim(ui))
        }
    }

    /// A game in the grid. One that is selected isn't painted yet: it goes above the others.
    fn card(&mut self, ui: &mut egui::Ui, app: App) -> Option<Lifted> {
        let a = &app;
        // clickable but not in the Tab order: the arrows move through the games (nav.rs)
        let (rect, resp) = ui.allocate_exact_size(card_size(self.zoom()), Sense::CLICK);
        if !ui.is_rect_visible(rect.expand(MARGIN)) {
            self.preload(ui, a);
            self.item_interaction(&resp, a);
            return None;
        }
        let selected = self.selected.as_deref() == Some(a.id().as_str()) || self.picked.contains(&a.id());
        let (hover, sel) = eased(ui, a, &resp, selected, self.settings.reduce_motion);
        self.item_interaction(&resp, a);
        if sel == 0.0 {
            self.paint_card(ui, a, rect, hover, sel);
            return None;
        }
        let grown = if self.picked.len() > 1 { PICKED } else { GROWN };
        let grown = ui.ctx().animate_value_with_time(egui::Id::new("card-grown"), grown, if self.settings.reduce_motion { 0.0 } else { 0.18 });
        Some(Lifted { rect: rect.expand(grown * sel), app, hover, sel })
    }

    fn paint_card(&mut self, ui: &egui::Ui, a: &App, rect: Rect, hover: f32, sel: f32) {
        let (z, t) = (self.zoom(), self.zoom().sqrt());
        let v = ui.visuals();
        // square corners; the card takes on its app's colour: faintly, more when pointed at, most when selected; each
        // change eases in
        let base = theme::card(ui);
        let off = playable::why(a).filter(|_| !self.is_running(a));
        let ink = if off.is_some() { theme::dim(ui) } else { v.strong_text_color() };
        let fill = match self.tint_of(ui, a).filter(|_| off.is_none()) {
            Some(t) => tint::mix(base, t, 0.14 + 0.10 * hover.max(sel) + 0.10 * sel),
            None => tint::mix(tint::mix(base, v.widgets.hovered.weak_bg_fill, hover), v.selection.bg_fill, sel),
        };
        let edge = theme::card_edge(ui, 1.0 - sel);
        if let Some((shadow, _)) = edge {
            ui.painter().add(shadow.as_shape(rect, 0.0));
        }
        ui.painter().rect_filled(rect, 0.0, theme::behind(fill, ink));
        if let Some((_, line)) = edge {
            ui.painter().rect_stroke(rect, 0.0, line, egui::StrokeKind::Outside);
        }
        // the icon in a frame of the card's colour, growing with the card
        let tile = Rect::from_min_size(rect.min + egui::vec2(PAD * z, PAD * z), Vec2::splat(rect.width() - 2.0 * PAD * z));
        if !self.paint_live_tile(ui, a, tile) {
            self.paint_icon(ui, ui.painter(), a, tile, 0.0);
        }
        // it can't be played: under a veil, and why in a few words at its foot
        if let Some(why) = off {
            ui.painter().rect_filled(tile, 0.0, theme::veil(ui));
            let font = egui::FontId::new(theme::SMALL * t, fonts::medium_family());
            let high = ui.fonts(|f| f.row_height(&font)) + 8.0 * t;
            let foot = Rect::from_min_max(egui::pos2(tile.left(), tile.bottom() - high), tile.max);
            ui.painter().rect_filled(foot, 0.0, base);
            let text = fit(ui, why.short(), &font, foot.width() - 8.0);
            ui.painter().text(foot.center(), egui::Align2::CENTER_CENTER, text, font, theme::warn(ui));
        }
        // the frame of the selected one; pointed at: a thinner one, without growing
        let (frame, blue) = (FRAME * sel, theme::selected(ui));
        if frame > 0.0 {
            ui.painter().rect_stroke(rect, 0.0, egui::Stroke::new(frame, blue), egui::StrokeKind::Outside);
        } else if hover > 0.0 {
            ui.painter().rect_stroke(rect, 0.0, egui::Stroke::new(2.0, blue.gamma_multiply(0.7 * hover)), egui::StrokeKind::Outside);
        }
        if self.is_running(a) {
            ui.painter().circle_filled(tile.right_top() + egui::vec2(-10.0, 10.0), 6.0, theme::RUNS);
        }
        // the name, on up to two lines, inside the card with a little room either side (when it was last opened is in
        // the sidebar and the list view)
        // a name too long for two lines a little smaller first (cut short only if it still doesn't fit), and one
        // line in the middle of the two lines' space
        // (as wide as when it isn't selected, so that the lines stay the same)
        let room = card_size(z).x - 14.0;
        let lay = |size: f32| {
            let font = egui::FontId::new(size * t, fonts::medium_family());
            let mut job = egui::text::LayoutJob::single_section(self.title_of(a), egui::TextFormat::simple(font, ink));
            job.wrap = egui::text::TextWrapping { max_width: room, max_rows: 2, break_anywhere: false, overflow_character: Some('…') };
            job.halign = egui::Align::Center;
            ui.fonts(|f| f.layout_job(job))
        };
        let mut galley = lay(theme::CARD_NAME);
        if galley.elided {
            galley = lay(theme::SMALL);
        }
        let band = 2.0 * ui.fonts(|f| f.row_height(&egui::FontId::new(theme::CARD_NAME * t, fonts::medium_family())));
        let y = tile.bottom() + 8.0 * t + ((band - galley.size().y) / 2.0).max(0.0);
        ui.painter().galley(egui::pos2(rect.center().x, y), galley, Color32::WHITE);
    }

    fn row(&mut self, ui: &mut egui::Ui, a: &App) {
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, ROW), Sense::CLICK);
        if !ui.is_rect_visible(rect) {
            self.preload(ui, a);
            self.item_interaction(&resp, a);
            return;
        }
        let selected = self.selected.as_deref() == Some(a.id().as_str()) || self.picked.contains(&a.id());
        let (hover, sel) = eased(ui, a, &resp, selected, self.settings.reduce_motion);
        let v = ui.visuals();
        let off = playable::why(a).is_some() && !self.is_running(a);
        let t = self.tint_of(ui, a).filter(|_| !off);
        let shown = hover.max(sel);
        if shown > 0.0 {
            let bg = match t {
                Some(t) => tint::mix(theme::card(ui), t, 0.2 + 0.12 * sel),
                None => tint::mix(v.widgets.hovered.weak_bg_fill, v.selection.bg_fill, sel),
            };
            let bg = theme::behind(bg, theme::dim(ui));
            ui.painter().rect_filled(rect, 0.0, bg.gamma_multiply(shown));
        }
        if let Some(t) = t {
            // a strip of the app's colour at the row's start
            let bar = Rect::from_min_size(rect.min + egui::vec2(0.0, 8.0), egui::vec2(3.0, rect.height() - 16.0));
            ui.painter().rect_filled(bar, 0.0, t);
        }
        if sel > 0.0 {
            ui.painter().rect_stroke(rect, 0.0, egui::Stroke::new(FRAME * sel, theme::selected(ui)), egui::StrokeKind::Inside);
        }
        let icon = Rect::from_min_size(rect.min + egui::vec2(12.0, 9.0), Vec2::splat(40.0));
        self.paint_icon(ui, ui.painter(), a, icon, 0.0);
        if off {
            ui.painter().rect_filled(icon, 0.0, theme::veil(ui));
        }
        let x = icon.right() + 14.0;
        // the name and the line under it stop short of the status and play time on the right
        let room = (rect.right() - 190.0 - x).max(60.0);
        let font = egui::FontId::new(theme::BODY, fonts::medium_family());
        let title = fit(ui, &self.title_of(a), &font, room);
        ui.painter().text(egui::pos2(x, rect.top() + 9.0), egui::Align2::LEFT_TOP, title, font, if off { theme::dim(ui) } else { ui.visuals().strong_text_color() });
        let sub = match self.version_label(a) {
            Some(v) => t!("Version {v} · {publisher}", v, publisher = a.publisher.as_deref().unwrap_or(&a.name)),
            None if !a.is_uwp() => a.publisher.clone().unwrap_or_default(),
            None => format!("{} · {}", a.publisher.as_deref().unwrap_or(&a.name), a.version.as_deref().unwrap_or("?")),
        };
        let font = egui::FontId::proportional(theme::SMALL);
        let sub = fit(ui, &sub, &font, room);
        ui.painter().text(egui::pos2(x, rect.top() + 32.0), egui::Align2::LEFT_TOP, sub, font, theme::dim(ui));
        let (status, color) = self.status_line(ui, a);
        let rec = self.records.get(&a.play_key()).cloned().unwrap_or_default();
        let color = if sel > 0.5 { ui.visuals().strong_text_color() } else { color };
        ui.painter().text(egui::pos2(rect.right() - 14.0, rect.top() + 10.0), egui::Align2::RIGHT_TOP, status, egui::FontId::proportional(theme::NOTE), color);
        ui.painter().text(egui::pos2(rect.right() - 14.0, rect.top() + 32.0), egui::Align2::RIGHT_TOP, util::human_duration(rec.seconds),
                          egui::FontId::proportional(theme::SMALL), theme::dim(ui));
        self.item_interaction(&resp, a);
    }

    fn item_interaction(&mut self, resp: &egui::Response, a: &App) {
        let ctrl = resp.ctx.input(|i| i.modifiers.command);
        if resp.clicked() && ctrl {
            // Ctrl+click picks several games (for a .pogue bundle): the one selected before is picked first
            if self.picked.is_empty() {
                if let Some(s) = self.selected.clone().filter(|s| *s != a.id()) {
                    self.picked.push(s);
                }
            }
            match self.picked.iter().position(|p| *p == a.id()) {
                Some(i) => { self.picked.remove(i); }
                None => self.picked.push(a.id()),
            }
        } else if resp.clicked() {
            self.picked.clear();
        }
        if resp.clicked() {
            self.selected = Some(a.id());
            self.settings.last_selected = Some(a.id());
            self.settings.save();
        }
        // both clicks on this game: not the first on another one that moved away under the pointer
        if resp.double_clicked() && self.first_click.as_deref() == Some(a.id().as_str()) {
            self.play(a);
        }
        if resp.clicked() {
            self.first_click = Some(a.id());
        }
        if !(resp.secondary_clicked() || resp.context_menu_opened()) {
            return;
        }
        let a2 = a.clone();
        let menu = resp.context_menu(|ui| {
            theme::menu(ui);
            // several games picked, this one among them: what can be done with all of them
            let ids = self.bundle_ids(&a2.id());
            if ids.len() > 1 {
                ui.label(egui::RichText::new(tn!(ids.len(), "{n} game picked", "{n} games picked")).strong());
                let on = ids.iter().all(|id| self.apps.iter().any(|a| a.id() == *id && playable::why(a).is_none()));
                if ui.add_enabled(on, egui::Button::new(t!("Export as a .pogue bundle…"))).on_hover_text(t!("One file with these games, their pictures and settings, \
                                          to add them to Pogue on another computer")).clicked() {
                    self.ask_bundle_file(ids.clone());
                    ui.close_menu();
                }
                let sendable = on && self.arcade.is_none() && ids.iter().all(|id| self.apps.iter().any(|a| a.id() == *id && crate::bundle::can_export(a)));
                if sendable && ui.button(t!("Send to another Pogue…")).on_hover_text(t!("These games, their pictures and settings, to Pogue on another \
                                          computer on this network")).clicked() {
                    self.ask_send(ids.clone(), false);
                    ui.close_menu();
                }
                let with_saves = sendable && ids.iter().all(|id| self.apps.iter().any(|a| a.id() == *id && crate::bundle::has_saves_to_send(a)));
                if with_saves && ui.button(t!("Send saves to another Pogue…")).clicked() {
                    self.ask_send(ids, true);
                    ui.close_menu();
                }
                if ui.button(t!("Clear the picks")).clicked() {
                    self.picked.clear();
                    ui.close_menu();
                }
                return;
            }
            if self.game_actions(ui, &a2, true) {
                ui.close_menu();
            }
        });
        if menu.is_some() {
            self.menu_open = Some(a.id());
        }
    }
}

/// A picture drawn in `rect` with the painter given (and its clip), once loaded.
pub(super) fn paint_image(ui: &egui::Ui, p: &egui::Painter, image: &egui::Image, rect: Rect) {
    if let Ok(egui::load::TexturePoll::Ready { texture }) = image.load_for_size(ui.ctx(), rect.size()) {
        egui::widgets::paint_texture_at(p, rect, image.image_options(), &texture);
    }
}
