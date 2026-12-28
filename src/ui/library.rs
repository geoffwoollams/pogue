//! The library: every app as a card (grid) or a row (list).
use super::Dim;
use super::fonts::{self, Weight};
use super::{file_uri, tint, Gui};
use crate::apps::App;
use crate::settings::ViewMode;
use crate::util;
use eframe::egui::{self, Color32, Rect, Sense, Vec2};

const CARD: Vec2 = Vec2::new(156.0, 212.0);
/// A row's height in the list.
const ROW: f32 = 52.0;
/// The room round the tile inside its card: a thin frame of the card's own colour.
const PAD: f32 = 3.0;
/// What a selected card draws outside its place: it grows, and has an outline and a shadow.
const MARGIN: f32 = 40.0;
const TILE: f32 = CARD.x - 2.0 * PAD;
/// The card sizes the zoom buttons, keys and controller step through (the slider goes anywhere between).
pub(super) const ZOOMS: [f32; 8] = [0.6, 0.7, 0.8, 0.9, 1.0, 1.15, 1.3, 1.5];

/// A card's size at a zoom: the tile scales with it, the text under it more gently (so it stays readable small and
/// doesn't shout large).
/// The two smallest card sizes: the name may take two lines, and there's no status line.
fn card_size(z: f32) -> Vec2 {
    let t = z.sqrt();
    // room under the tile for the name, on up to two lines
    Vec2::new(CARD.x * z, (PAD + TILE) * z + 48.0 * t)
}

/// How far a card or row is into being pointed at and being selected, each easing in and out over a moment.
/// Keyed on the game, not the place, so a re-sort doesn't set it off.
fn eased(ui: &egui::Ui, a: &App, resp: &egui::Response, selected: bool) -> (f32, f32) {
    let ctx = ui.ctx();
    let id = egui::Id::new(("item-ease", a.id()));
    let hover = ctx.animate_bool_with_time(id.with("hover"), resp.hovered(), 0.12);
    let sel = ctx.animate_bool_with_time(id.with("selected"), selected, 0.18);
    (hover, sel)
}

fn selected_now(g: &Gui, a: &App) -> bool {
    g.selected.as_deref().is_some_and(|s| a.is(s))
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

impl Gui {
    pub(super) fn zoom(&self) -> f32 {
        self.settings.grid_zoom.clamp(ZOOMS[0], ZOOMS[ZOOMS.len() - 1])
    }

    /// Sets the grid's zoom (saved), keeping the selected game in view.
    pub(super) fn set_zoom(&mut self, z: f32) {
        let z = z.clamp(ZOOMS[0], ZOOMS[ZOOMS.len() - 1]);
        if (z - self.settings.grid_zoom).abs() > 0.001 {
            self.settings.grid_zoom = z;
            self.settings.save();
            self.scroll_to_selected = true;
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

    /// The colour the window is shaded with eases toward the selected app's.
    pub(super) fn ease_shade(&mut self, ctx: &egui::Context) {
        let style = ctx.style();
        let (dark, base) = (style.visuals.dark_mode, style.visuals.panel_fill);
        let target = self.selected_app().and_then(|a| self.tints.of(a, dark)).map(|c| tint::tame(c, dark)).unwrap_or(base);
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

    /// The background of the library and the sidebar, one gradient across both: the selected app's colour in the
    /// top left, fading to near black (or white). Each panel paints it clipped to itself, so there's no seam.
    pub(super) fn backdrop(&self, ui: &egui::Ui) {
        let v = ui.visuals();
        let s = self.shade();
        let (tl, tr, bottom) = if v.dark_mode {
            (tint::mix(v.panel_fill, s, 0.72), tint::mix(v.panel_fill, s, 0.46), Color32::from_gray(12))
        } else {
            (tint::mix(Color32::WHITE, s, 0.50), tint::mix(Color32::WHITE, s, 0.30), Color32::WHITE)
        };
        // the colour holds most of the way down, fading to black (or white) only near the bottom
        tint::gradient(ui.painter(), self.content_rect, tl, tr, bottom, 0.75, 0.68);
        self.art.paint(ui.painter(), self.content_rect, v.dark_mode, ui.input(|i| i.time));
    }

    pub(super) fn library(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::central_panel(&ctx.style()).fill(Color32::TRANSPARENT);
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            self.backdrop(ui);
            if !self.rt.installed() && self.apps.is_empty() {
                // while it downloads, the Updating popup says so
                if self.runtime_job.is_none() {
                    ui.vertical_centered(|ui| {
                        ui.add_space((ui.available_height() * 0.4).max(20.0));
                        ui.label(egui::RichText::new(t!("wine-pogue isn't installed yet.")).size(16.0));
                        if self.arcade.is_none() {
                            ui.add_space(8.0);
                            ui.label(t!("No internet here? Another computer in your home that has Pogue can give this one its games, and what they run on."));
                            if ui.add(egui::Button::new(t!("Get it from another computer…")).min_size(egui::vec2(320.0, 32.0))).clicked() {
                                self.open_family();
                            }
                        }
                    });
                }
                return;
            }
            if let Some(e) = &self.apps_error {
                ui.colored_label(super::theme::red(ui), t!("Couldn't read the library: {e}", e));
            }
            self.folders_line(ui);
            let apps = self.shown();
            if apps.is_empty() {
                if self.apps_loading {
                    ui.centered_and_justified(|ui| super::shade::turning(ui, None));
                } else {
                    self.empty_state(ui);
                }
                return;
            }
            // what isn't on the screen is only room, but for the game to scroll to and the one whose menu is open
            let to = self.selected.clone().filter(|_| self.scroll_to_selected);
            let menu = self.menu_open.take();
            let kept: Vec<usize> = apps.iter().enumerate().filter(|(_, i)| self.apps.get(**i).is_some_and(|a| [&to, &menu].into_iter().flatten().any(|id| a.is(id))))
                .map(|(at, _)| at).collect();
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                ui.add_space(6.0);
                match self.settings.view {
                    ViewMode::Grid => {
                        let size = card_size(self.zoom());
                        let (avail, card) = (ui.available_width(), size.x);
                        self.grid_cols = (((avail + 12.0) / (card + 13.0)).floor() as usize).max(1);
                        // the columns that fit, in the middle (the last row fills from the left, as in any grid)
                        let cols = self.grid_cols.min(apps.len().max(1));
                        // (a pixel a card to spare: egui rounds each card to whole pixels, which could wrap the last one)
                        let width = cols as f32 * (card + 1.0) + (cols as f32 - 1.0) * 12.0;
                        ui.horizontal(|ui| {
                            ui.add_space(((avail - width) / 2.0).max(0.0));
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                                for (n, row) in apps.chunks(cols).enumerate() {
                                    if !near(ui, size.y) && !kept.iter().any(|at| at / cols == n) {
                                        ui.allocate_space(egui::vec2(width, size.y));
                                        continue;
                                    }
                                    ui.horizontal(|ui| {
                                        for i in row {
                                            if let Some(a) = self.apps.get(*i).cloned() {
                                                self.card(ui, &a);
                                            }
                                        }
                                    });
                                }
                            });
                        });
                    }
                    ViewMode::List => {
                        for (at, i) in apps.iter().enumerate() {
                            if !near(ui, ROW) && !kept.contains(&at) {
                                ui.allocate_space(egui::vec2(ui.available_width(), ROW));
                            } else if let Some(a) = self.apps.get(*i).cloned() {
                                self.row(ui, &a);
                            }
                        }
                    }
                }
                self.scroll_to_selected = false;
            });
        });
    }

    fn empty_state(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(80.0);
            ui.label(egui::RichText::new(t!("No games yet")).size(22.0).title());
            ui.label(t!("Install a UWP app or game, add a Windows game, or add the UWP games already on this PC. \
                      Games from Steam, Lutris, Heroic and Bottles can show here too: tick them in Settings."));
            ui.add_space(16.0);
            if ui.add(egui::Button::new(t!("Choose a folder with games…")).min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.pick(super::Pick::LibraryFolder);
            }
            if ui.add(egui::Button::new(t!("Install from a package file (.appx, .msix)…")).min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.pick(super::Pick::Package);
            }
            if ui.add(egui::Button::new(t!("Add an unpacked package folder…")).min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.pick(super::Pick::Folder);
            }
            if ui.add(egui::Button::new(t!("Install from a disc image…")).min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.pick(super::Pick::Iso);
            }
            if ui.add(egui::Button::new(t!("Look for UWP games already on this PC")).min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.scan_existing();
            }
            if self.arcade.is_none() && ui.add(egui::Button::new(t!("Get games from another computer in your home…")).min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.open_family();
            }
            ui.add_space(6.0);
            if ui.add(egui::Button::new(t!("Add a Windows game: run its installer…")).min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.pick(super::Pick::WinInstaller);
            }
            if ui.add(egui::Button::new(t!("Add a Windows game: its installed folder…")).min_size(egui::vec2(320.0, 32.0))).clicked() {
                self.pick(super::Pick::WinFolder);
            }
            ui.add_space(10.0);
            ui.dim(t!("You can also drop a package file, a Windows installer or program, a Linux, Android or console game, a folder or a disc image (.iso, .cue/.bin, .mdf/.mds, .ccd/.img, .nrg) on this window."));
        });
    }

    fn tile_color(ui: &egui::Ui, a: &App) -> Color32 {
        match a.background() {
            Some([r, g, b]) => Color32::from_rgb(r, g, b),
            None => super::theme::tile(ui),
        }
    }

    /// The app's icon in `rect`: a picture (solid edge to edge: Minecraft's, Halo Wars 2's) fills it, with no tile
    /// colour round it; a glyph on a transparent background (Calculator's, Camera's) sits on the tile colour with a
    /// little room round it, a Windows game's icon (Windows 3.x ones are small pixel art) with hardly any. Without a tile
    /// colour of its own, a glyph sits on a gradient of its own colours.
    /// Drawn with `p`, so a live tile sliding between it and a notification keeps it inside the card.
    pub(super) fn paint_icon(&self, ui: &egui::Ui, p: &egui::Painter, a: &App, rect: Rect, rounding: f32) {
        let Some(icon) = &a.icon else {
            p.rect_filled(rect, rounding, Self::tile_color(ui, a));
            let letter = a.title().chars().next().unwrap_or('?').to_uppercase().to_string();
            p.text(rect.center(), egui::Align2::CENTER_CENTER, letter, egui::FontId::new(rect.height() * 0.45, fonts::title_family()), ui.visuals().strong_text_color());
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
        if a.broken() {
            return (t!("Package folder missing").into(), super::theme::red(ui));
        }
        if self.is_running(a) {
            return (t!("Running").into(), super::theme::ok(ui));
        }
        if let Some(away) = self.folders.missing(&a.id()) {
            return (if away { t!("Its folder is away") } else { t!("Its files are gone") }.into(), super::theme::warn(ui));
        }
        if self.starting.contains_key(&a.play_key()) {
            return (t!("Starting…").into(), super::theme::accent(ui));
        }
        let rec = self.records.get(&a.play_key()).cloned().unwrap_or_default();
        if rec.last_played > 0 {
            (t!("Opened {when}", when = util::human_when(rec.last_played)), super::theme::dim(ui))
        } else {
            (t!("Not opened yet").to_string(), super::theme::dim(ui))
        }
    }

    fn card(&mut self, ui: &mut egui::Ui, a: &App) {
        // clickable but not in the Tab order: the arrows move through the games (nav.rs)
        let (z, t) = (self.zoom(), self.zoom().sqrt());
        let (rect, resp) = ui.allocate_exact_size(card_size(z), Sense::CLICK);
        if selected_now(self, a) && self.scroll_to_selected {
            ui.scroll_to_rect(rect, None);
        }
        if !ui.is_rect_visible(rect.expand(MARGIN)) {
            self.preload(ui, a);
            self.item_interaction(&resp, a);
            return;
        }
        let selected = self.selected.as_deref() == Some(a.id().as_str()) || self.picked.contains(&a.id());
        let (hover, sel) = eased(ui, a, &resp, selected);
        let v = ui.visuals();
        // the selected card stands out whatever the backdrop (which takes on its colour): a little bigger, lifted on a
        // dark shadow, with a white outline and a fine dark ring outside it; easing in
        let rect = rect.expand(5.0 * sel);
        if sel > 0.0 {
            let lift = egui::epaint::Shadow { offset: [0, 6], blur: 24, spread: 2, color: Color32::from_black_alpha((200.0 * sel) as u8) };
            ui.painter().add(lift.as_shape(rect, 0.0));
        }
        // square corners; the card takes on its app's colour: faintly, more when pointed at, most when selected; each
        // change eases in
        let base = if v.dark_mode { v.faint_bg_color } else { Color32::from_gray(250) };
        match self.tint_of(ui, a) {
            Some(t) => {
                let k = 0.14 + 0.10 * hover.max(sel) + 0.10 * sel;
                ui.painter().rect_filled(rect, 0.0, tint::mix(base, t, k));
            }
            None => {
                let plain = tint::mix(tint::mix(base, v.widgets.hovered.bg_fill, hover), v.selection.bg_fill.gamma_multiply(0.6), sel);
                ui.painter().rect_filled(rect, 0.0, plain);
            }
        }
        // the icon in a frame of the card's colour, growing with the card
        let tile = Rect::from_min_size(rect.min + egui::vec2(PAD * z, PAD * z), Vec2::splat(rect.width() - 2.0 * PAD * z));
        if !self.paint_live_tile(ui, a, tile) {
            self.paint_icon(ui, ui.painter(), a, tile, 0.0);
        }
        // its files aren't there: under a veil
        if self.folders.missing(&a.id()).is_some() {
            ui.painter().rect_filled(tile, 0.0, ui.visuals().panel_fill.gamma_multiply(0.65));
        }
        // pointed at: the same outline, thinner, without growing
        let pointed = hover * (1.0 - sel);
        if pointed > 0.0 {
            ui.painter().rect_stroke(rect, 0.0, egui::Stroke::new(2.0, Color32::WHITE.gamma_multiply(pointed * 0.85)), egui::StrokeKind::Outside);
            ui.painter().rect_stroke(rect.expand(2.0), 0.0, egui::Stroke::new(1.0, Color32::from_black_alpha((120.0 * pointed) as u8)), egui::StrokeKind::Outside);
        }
        if sel > 0.0 {
            ui.painter().rect_stroke(rect, 0.0, egui::Stroke::new(3.0, Color32::WHITE.gamma_multiply(sel)), egui::StrokeKind::Outside);
            ui.painter().rect_stroke(rect.expand(3.0), 0.0, egui::Stroke::new(1.0, Color32::from_black_alpha((160.0 * sel) as u8)), egui::StrokeKind::Outside);
        }
        if self.is_running(a) {
            ui.painter().circle_filled(tile.right_top() + egui::vec2(-10.0, 10.0), 6.0, Color32::from_rgb(90, 210, 110));
        }
        // the name, on up to two lines, inside the card with a little room either side (when it was last opened is in
        // the sidebar and the list view)
        // a name too long for two lines a little smaller first (cut short only if it still doesn't fit), and one
        // line in the middle of the two lines' space
        let room = rect.width() - 14.0;
        let lay = |size: f32| {
            let font = egui::FontId::new(size * t, fonts::medium_family());
            let mut job = egui::text::LayoutJob::single_section(self.title_of(a), egui::TextFormat::simple(font, ui.visuals().strong_text_color()));
            job.wrap = egui::text::TextWrapping { max_width: room, max_rows: 2, break_anywhere: false, overflow_character: Some('…') };
            job.halign = egui::Align::Center;
            ui.fonts(|f| f.layout_job(job))
        };
        let mut galley = lay(14.0);
        if galley.elided {
            galley = lay(12.0);
        }
        let band = 2.0 * ui.fonts(|f| f.row_height(&egui::FontId::new(14.0 * t, fonts::medium_family())));
        let y = tile.bottom() + 8.0 * t + ((band - galley.size().y) / 2.0).max(0.0);
        ui.painter().galley(egui::pos2(rect.center().x, y), galley, Color32::WHITE);
        self.item_interaction(&resp, a);
    }

    fn row(&mut self, ui: &mut egui::Ui, a: &App) {
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, ROW), Sense::CLICK);
        if selected_now(self, a) && self.scroll_to_selected {
            ui.scroll_to_rect(rect, None);
        }
        if !ui.is_rect_visible(rect) {
            self.preload(ui, a);
            self.item_interaction(&resp, a);
            return;
        }
        let selected = self.selected.as_deref() == Some(a.id().as_str()) || self.picked.contains(&a.id());
        let (hover, sel) = eased(ui, a, &resp, selected);
        let v = ui.visuals();
        let t = self.tint_of(ui, a);
        let shown = hover.max(sel);
        if shown > 0.0 {
            let bg = match t {
                Some(t) => tint::mix(if v.dark_mode { v.faint_bg_color } else { Color32::from_gray(250) }, t, 0.2 + 0.12 * sel),
                None => tint::mix(v.widgets.hovered.bg_fill, v.selection.bg_fill.gamma_multiply(0.6), sel),
            };
            ui.painter().rect_filled(rect, 6.0, bg.gamma_multiply(shown));
        }
        if let Some(t) = t {
            // a strip of the app's colour at the row's start
            let bar = Rect::from_min_size(rect.min + egui::vec2(0.0, 8.0), egui::vec2(3.0, rect.height() - 16.0));
            ui.painter().rect_filled(bar, 1.5, t);
        }
        let icon = Rect::from_min_size(rect.min + egui::vec2(10.0, 6.0), Vec2::splat(40.0));
        self.paint_icon(ui, ui.painter(), a, icon, 5.0);
        if self.folders.missing(&a.id()).is_some() {
            ui.painter().rect_filled(icon, 5.0, ui.visuals().panel_fill.gamma_multiply(0.65));
        }
        let x = icon.right() + 12.0;
        // the name and the line under it stop short of the status and play time on the right
        let room = (rect.right() - 170.0 - x).max(60.0);
        let font = egui::FontId::new(15.0, fonts::medium_family());
        let title = fit(ui, &self.title_of(a), &font, room);
        ui.painter().text(egui::pos2(x, rect.top() + 8.0), egui::Align2::LEFT_TOP, title, font, ui.visuals().strong_text_color());
        let sub = match self.version_label(a) {
            Some(v) => t!("Version {v} · {publisher}", v, publisher = a.publisher.as_deref().unwrap_or(&a.name)),
            None if !a.is_uwp() => a.publisher.clone().unwrap_or_default(),
            None => format!("{} · {}", a.publisher.as_deref().unwrap_or(&a.name), a.version.as_deref().unwrap_or("?")),
        };
        let font = egui::FontId::proportional(12.0);
        let sub = fit(ui, &sub, &font, room);
        ui.painter().text(egui::pos2(x, rect.top() + 29.0), egui::Align2::LEFT_TOP, sub, font, super::theme::dim(ui));
        let (status, color) = self.status_line(ui, a);
        let rec = self.records.get(&a.play_key()).cloned().unwrap_or_default();
        let color = if sel > 0.5 { ui.visuals().strong_text_color() } else { color };
        ui.painter().text(egui::pos2(rect.right() - 12.0, rect.top() + 9.0), egui::Align2::RIGHT_TOP, status, egui::FontId::proportional(12.5), color);
        ui.painter().text(egui::pos2(rect.right() - 12.0, rect.top() + 29.0), egui::Align2::RIGHT_TOP, util::human_duration(rec.seconds),
                          egui::FontId::proportional(12.0), super::theme::dim(ui));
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
        if resp.double_clicked() && !a.broken() && self.first_click.as_deref() == Some(a.id().as_str()) {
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
            // several games picked, this one among them: what can be done with all of them
            let ids = self.bundle_ids(&a2.id());
            if ids.len() > 1 {
                ui.label(egui::RichText::new(tn!(ids.len(), "{n} game picked", "{n} games picked")).strong());
                if ui.button(t!("Export as a .pogue bundle…")).on_hover_text(t!("One file with these games, their pictures and settings, \
                                          to add them to Pogue on another computer")).clicked() {
                    self.ask_bundle_file(ids.clone());
                    ui.close_menu();
                }
                let sendable = self.arcade.is_none() && ids.iter().all(|id| self.apps.iter().any(|a| a.id() == *id && crate::bundle::can_export(a)));
                if sendable && ui.button(t!("Send to another Pogue…")).on_hover_text(t!("These games, their pictures and settings, to Pogue on another \
                                          computer on this network")).clicked() {
                    self.ask_send(ids.clone(), false);
                    ui.close_menu();
                }
                let with_saves = sendable && ids.iter().all(|id| self.apps.iter().any(|a| a.id() == *id && crate::bundle::can_bundle(a)));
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
