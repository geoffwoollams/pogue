//! The first start's short tutorial, before the welcome screen (so the downloads it starts are well on their way by
//! then): two animated pages, how to close a game (the title bar that slides down from the top of the screen) and how
//! to open its menu (Shift+Esc, or View and B on a controller). "Don't show this again" starts ticked: unticked, it
//! shows again at the next start. Settings (About) shows it again on request.
use super::dialogs::Outcome;
use super::fonts::Weight;
use super::{theme, Gui};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Stroke, Vec2};

pub struct TutorialForm {
    pub page: usize,
    pub dont_show: bool,
    /// Open the welcome screen after it (the first start).
    pub then_welcome: bool,
    /// When the page was shown (its animation starts again on each page).
    started: Option<f64>,
}

impl TutorialForm {
    pub fn new(then_welcome: bool) -> Self {
        TutorialForm { page: 0, dont_show: true, then_welcome, started: None }
    }
}

const PAGES: usize = 2;
/// One round of a page's animation, in seconds.
const LOOP: f64 = 5.0;


/// 0..1 of the way from `a` to `b` seconds into the loop, eased.
fn phase(t: f64, a: f64, b: f64) -> f32 {
    let x = ((t - a) / (b - a)).clamp(0.0, 1.0) as f32;
    x * x * (3.0 - 2.0 * x)
}

fn lerp(a: Pos2, b: Pos2, f: f32) -> Pos2 {
    a + (b - a) * f
}

/// A mouse pointer at `p`.
fn pointer(p: &egui::Painter, at: Pos2) {
    let pts = [at, at + Vec2::new(0.0, 18.0), at + Vec2::new(4.5, 14.0), at + Vec2::new(8.5, 21.0), at + Vec2::new(11.0, 19.5),
               at + Vec2::new(7.0, 12.5), at + Vec2::new(12.5, 12.5)];
    p.add(egui::Shape::convex_polygon(pts.to_vec(), Color32::WHITE, Stroke::new(1.2, Color32::BLACK)));
}

/// A key cap with `label`, pressed (lit) or not.
fn key(p: &egui::Painter, rect: Rect, label: &str, pressed: bool, accent: Color32) {
    let fill = if pressed { accent } else { Color32::from_gray(52) };
    let off = if pressed { 2.0 } else { 0.0 };
    p.rect_filled(rect.translate(Vec2::new(0.0, 4.0)), 8.0, Color32::from_gray(20));
    p.rect_filled(rect.translate(Vec2::new(0.0, off)), 8.0, fill);
    p.text(rect.center() + Vec2::new(0.0, off), egui::Align2::CENTER_CENTER, label, FontId::proportional(18.0), Color32::WHITE);
}

/// Page 1: a game fills the screen; the pointer goes to the top, then down onto the small tab that shows there; the
/// title bar slides down, and the pointer closes the game with it.
fn close_animation(ui: &mut egui::Ui, t: f64, still: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 230.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let screen = rect.shrink2(Vec2::new(40.0, 6.0));
    // a game's picture: sky, hills
    p.rect_filled(screen, 8.0, Color32::from_rgb(70, 130, 200));
    let ground = Rect::from_min_max(Pos2::new(screen.left(), screen.bottom() - 70.0), screen.max);
    p.rect_filled(ground, egui::CornerRadius { nw: 0, ne: 0, sw: 8, se: 8 }, Color32::from_rgb(70, 150, 80));
    p.circle_filled(Pos2::new(screen.left() + 70.0, screen.top() + 60.0), 22.0, Color32::from_rgb(250, 220, 90));
    p.rect_stroke(screen, 8.0, Stroke::new(3.0, Color32::from_gray(25)), egui::StrokeKind::Outside);
    let t = if still { 3.6 } else { t };
    // the pointer: from the middle to the top, onto the tab, then (once the bar is down) to its close button
    let middle = screen.center();
    let top = Pos2::new(screen.center().x + 40.0, screen.top() + 2.0);
    let bar_h = 34.0;
    let close = Pos2::new(screen.right() - 22.0, screen.top() + bar_h / 2.0 - 4.0);
    let on_tab = Pos2::new(screen.center().x + 6.0, screen.top() + 8.0);
    let tab = phase(t, 1.1, 1.3);
    let down = phase(t, 2.1, 2.5);
    let at = if t < 1.4 { lerp(middle, top, phase(t, 0.2, 0.9)) } else if t < 2.4 { lerp(top, on_tab, phase(t, 1.5, 1.9)) }
        else { lerp(on_tab, close, phase(t, 2.6, 3.4)) };
    if tab > 0.0 && down < 1.0 {
        // (wine-pogue's: dark, narrower at the foot, with a light arrow down)
        let (c, w, h) = (screen.center().x, 36.0, 14.0);
        let y = screen.top();
        let foot = [Pos2::new(c - w, y), Pos2::new(c + w, y), Pos2::new(c + w, y + h - 5.0), Pos2::new(c + w - 5.0, y + h),
                    Pos2::new(c - w + 5.0, y + h), Pos2::new(c - w, y + h - 5.0)];
        p.add(egui::Shape::convex_polygon(foot.to_vec(), Color32::from_gray(32).gamma_multiply(tab), Stroke::new(1.0, Color32::from_gray(128).gamma_multiply(tab))));
        let arrow = Stroke::new(1.8, Color32::WHITE.gamma_multiply(tab));
        p.line_segment([Pos2::new(c - 5.0, y + 4.0), Pos2::new(c, y + 9.0)], arrow);
        p.line_segment([Pos2::new(c, y + 9.0), Pos2::new(c + 5.0, y + 4.0)], arrow);
    }
    if down > 0.0 {
        let bar = Rect::from_min_size(Pos2::new(screen.left(), screen.top() - bar_h + bar_h * down), Vec2::new(screen.width(), bar_h));
        let bar = bar.intersect(screen);
        p.rect_filled(bar, egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, Color32::from_gray(32));
        let y = bar.center().y;
        p.text(Pos2::new(screen.left() + 14.0, y), egui::Align2::LEFT_CENTER, t!("Your game"), FontId::proportional(15.0), Color32::WHITE);
        let hover = t > 3.4;
        let pressed = t > 3.6 && t < 3.9;
        let cr = Rect::from_center_size(Pos2::new(screen.right() - 22.0, y), Vec2::new(44.0, bar.height()));
        if hover {
            p.rect_filled(cr, egui::CornerRadius { nw: 0, ne: 8, sw: 0, se: 0 },
                          if pressed { Color32::from_rgb(160, 20, 20) } else { Color32::from_rgb(210, 40, 40) });
        }
        // minimise, maximise, close: drawn, not glyphs (fonts differ in which they have)
        let w = Stroke::new(1.6, Color32::WHITE);
        let c = |i: f32| Pos2::new(screen.right() - 22.0 - 44.0 * i, y);
        let m = c(2.0);
        p.line_segment([m + Vec2::new(-6.0, 0.0), m + Vec2::new(6.0, 0.0)], w);
        p.rect_stroke(Rect::from_center_size(c(1.0), Vec2::splat(11.0)), 1.0, w, egui::StrokeKind::Inside);
        let x = c(0.0);
        p.line_segment([x + Vec2::new(-6.0, -6.0), x + Vec2::new(6.0, 6.0)], w);
        p.line_segment([x + Vec2::new(-6.0, 6.0), x + Vec2::new(6.0, -6.0)], w);
    }
    // the game closing: the picture fades out
    let gone = phase(t, 3.9, 4.3) * (1.0 - phase(t, 4.7, 5.0));
    if gone > 0.0 {
        p.rect_filled(screen, 8.0, ui.visuals().panel_fill.gamma_multiply(gone));
    }
    pointer(&p, at);
    if !still {
        ui.ctx().request_repaint();
    }
}

/// Page 2: Shift+Esc on a keyboard, View and B on a controller; wine-pogue's in-game menu slides in over the game
/// (drawn as the real one is: a slanted panel on the left, an accent line along its edge), Resume is chosen, and it
/// slides away again.
fn menu_animation(ui: &mut egui::Ui, t: f64, still: bool) {
    // the screen in it: smaller in a low window, so that the buttons below stay in view
    let sw = (ui.available_width() - 80.0).min(450.0).min((ui.ctx().screen_rect().height() - 430.0).max(150.0) * 16.0 / 9.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), sw * 9.0 / 16.0 + 77.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let accent = Color32::from_rgb(0x4a, 0xa3, 0xff);
    let t = if still { 2.4 } else { t };
    let pressed = t > 0.6 && t < 1.3;
    // the keys, side by side: Shift + Esc, and a controller's View + B
    let ky = rect.top() + 30.0;
    let kx = rect.center().x - 150.0;
    super::mirror::unturned(&p, Rect::from_center_size(Pos2::new(kx, ky), Vec2::new(170.0, 48.0)), || {
        key(&p, Rect::from_center_size(Pos2::new(kx - 46.0, ky), Vec2::new(74.0, 40.0)), "Shift", pressed, accent);
        p.text(Pos2::new(kx, ky), egui::Align2::CENTER_CENTER, "+", FontId::proportional(20.0), ui.visuals().text_color());
        key(&p, Rect::from_center_size(Pos2::new(kx + 42.0, ky), Vec2::new(54.0, 40.0)), "Esc", pressed, accent);
    });
    p.text(Pos2::new(rect.center().x, ky), egui::Align2::CENTER_CENTER, t!("or"), FontId::proportional(15.0), theme::dim(ui));
    let cx = rect.center().x + 150.0;
    let body = Rect::from_center_size(Pos2::new(cx, ky + 2.0), Vec2::new(130.0, 56.0));
    super::mirror::unturned(&p, body, || {
        p.rect_filled(body, 26.0, Color32::from_gray(58));
        p.circle_filled(Pos2::new(body.left() + 26.0, body.center().y + 4.0), 10.0, Color32::from_gray(35));
        let view = Rect::from_center_size(Pos2::new(cx - 12.0, body.center().y - 8.0), Vec2::new(13.0, 9.0));
        p.rect_filled(view.expand(4.0), 5.0, if pressed { accent } else { Color32::from_gray(40) });
        p.rect_stroke(view.translate(Vec2::new(-1.5, -1.5)), 1.0, Stroke::new(1.3, Color32::WHITE), egui::StrokeKind::Inside);
        p.rect_stroke(view.translate(Vec2::new(1.5, 1.5)), 1.0, Stroke::new(1.3, Color32::WHITE), egui::StrokeKind::Inside);
        let b = Pos2::new(body.right() - 20.0, body.center().y - 2.0);
        for (pos, c) in [(Pos2::new(b.x - 17.0, b.y), Color32::from_rgb(60, 110, 210)), (Pos2::new(b.x - 8.5, b.y - 12.0), Color32::from_rgb(220, 180, 40)),
                         (Pos2::new(b.x - 8.5, b.y + 12.0), Color32::from_rgb(60, 170, 70))] {
            p.circle_filled(pos, 6.0, c.gamma_multiply(0.7));
        }
        p.circle_filled(b, if pressed { 10.0 } else { 8.5 }, if pressed { Color32::from_rgb(235, 60, 60) } else { Color32::from_rgb(180, 40, 40) });
        p.text(b, egui::Align2::CENTER_CENTER, "B", FontId::proportional(11.0), Color32::WHITE);
    });

    // the screen: a game, then the menu over it
    let screen = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 72.0 + sw * 9.0 / 32.0), Vec2::new(sw, sw * 9.0 / 16.0));
    let sp = ui.painter_at(screen);
    sp.rect_filled(screen, 0.0, Color32::from_rgb(70, 130, 200));
    sp.rect_filled(Rect::from_min_max(Pos2::new(screen.left(), screen.bottom() - screen.height() * 0.3), screen.max), 0.0, Color32::from_rgb(70, 150, 80));
    sp.circle_filled(Pos2::new(screen.right() - 60.0, screen.top() + 45.0), 18.0, Color32::from_rgb(250, 220, 90));
    // in (0.25 s, as it fades in for real), Resume chosen, out
    let open = phase(t, 0.9, 1.2) * (1.0 - phase(t, 3.9, 4.2));
    if open > 0.0 {
        let (w, h) = (screen.width(), screen.height());
        let slide = -(1.0 - open) * w * 0.5;
        let edge = |y: f32| screen.left() + slide + w * 0.44 - w * 0.10 * (y - screen.top()) / h;
        // the tint over the game, the panel, its accent line
        sp.rect_filled(screen, 0.0, Color32::from_black_alpha((150.0 * open) as u8));
        let (top, bottom) = (screen.top(), screen.bottom());
        sp.add(egui::Shape::convex_polygon(vec![Pos2::new(screen.left(), top), Pos2::new(edge(top), top), Pos2::new(edge(bottom), bottom),
                                                Pos2::new(screen.left(), bottom)], Color32::from_rgba_unmultiplied(13, 18, 32, 235), Stroke::NONE));
        let line = w * 0.01;
        sp.add(egui::Shape::convex_polygon(vec![Pos2::new(edge(top), top), Pos2::new(edge(top) + line, top), Pos2::new(edge(bottom) + line, bottom),
                                                Pos2::new(edge(bottom), bottom)], accent.gamma_multiply(0.8), Stroke::NONE));
        // the game's icon and name, the items, the hints
        let k = h / 720.0;
        let x0 = screen.left() + slide;
        let icon = Rect::from_min_size(Pos2::new(x0 + 78.0 * k, top + 95.0 * k), Vec2::splat(132.0 * k));
        sp.rect_filled(icon, 2.0, Color32::from_rgb(70, 150, 80));
        sp.rect_filled(Rect::from_min_max(icon.min, Pos2::new(icon.right(), icon.top() + icon.height() * 0.3)), 2.0, Color32::from_rgb(110, 190, 90));
        sp.text(Pos2::new(x0 + 78.0 * k, top + 251.0 * k), egui::Align2::LEFT_CENTER, t!("Your game · Paused"),
                FontId::proportional(18.0 * k), Color32::from_white_alpha(170));
        let chosen = t > 3.4 && t < 3.6;
        for (i, item) in [t!("Resume"), t!("Keyboard"), t!("Volume"), t!("Screenshot"), t!("Achievements"), t!("Quit Game")].iter().enumerate() {
            let y = top + (296.0 + 56.0 * i as f32) * k;
            let row = Rect::from_min_max(Pos2::new(x0 + 60.0 * k, y), Pos2::new(edge(y + 48.0 * k) - 40.0 * k, y + 48.0 * k));
            if i == 0 {
                let fill = if chosen { accent.gamma_multiply(0.9) } else { accent.gamma_multiply(0.45) };
                sp.rect_filled(row, 0.0, fill);
                sp.rect_filled(Rect::from_min_size(row.min, Vec2::new((5.0 * k).max(2.0), row.height())), 0.0, accent);
            }
            sp.text(Pos2::new(row.left() + 24.0 * k, row.center().y), egui::Align2::LEFT_CENTER, *item,
                    FontId::proportional(28.0 * k), Color32::from_white_alpha(if i == 0 { 255 } else { 215 }));
        }
        sp.text(Pos2::new(x0 + 60.0 * k, bottom - 40.0 * k), egui::Align2::LEFT_CENTER, t!("A Select   B Resume"),
                FontId::proportional(15.0 * k), Color32::from_white_alpha(150));
    }
    p.rect_stroke(screen, 2.0, Stroke::new(3.0, Color32::from_gray(25)), egui::StrokeKind::Outside);
    if !still {
        ui.ctx().request_repaint();
    }
}

impl Gui {
    pub(super) fn tutorial_dialog(&mut self, ui: &mut egui::Ui, f: &mut TutorialForm) -> Outcome {
        let now = ui.input(|i| i.time);
        let started = *f.started.get_or_insert(now);
        let t = (now - started) % LOOP;
        // (a test's screenshot, POGUE_TEST_TUTORIAL, shows the still picture too)
        let still = self.settings.reduce_motion || std::env::var_os("POGUE_TEST_TUTORIAL").is_some();
        let (fill, _, text) = theme::banner(ui, super::Level::Info);
        egui::Frame::default().fill(fill).corner_radius(12.0).inner_margin(egui::Margin::symmetric(18, 14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(t!("Two things worth knowing")).title().size(theme::HEADING).color(text));
            ui.label(RichText::new(t!("Step {n} of {all}", n = f.page + 1, all = PAGES)).color(text.gamma_multiply(0.85)));
        });
        // (in a low window; the buttons stay in sight)
        theme::scrolls(ui, f32::INFINITY, |ui| match f.page {
            0 => {
                ui.label(RichText::new(t!("Closing a game")).bold().size(theme::TITLE));
                // (as the game's window is)
                let area = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 230.0));
                super::mirror::unturned(&ui.painter().clone(), area, || close_animation(ui, t, still));
                ui.label(t!("Games fill the whole screen, without a title bar. Move the pointer to the very top of the screen, \
                             then down onto the small tab that appears there, and the title bar slides down: close the game there, or make it a window or minimise it."));
            }
            _ => {
                ui.label(RichText::new(t!("The in-game menu")).bold().size(theme::TITLE));
                menu_animation(ui, t, still);
                ui.label(t!("Press Shift+Esc, or View and B together on a controller (Create and Circle on a PlayStation \
                             controller), to pause the game and open its menu: the on-screen keyboard, volume, screenshots, \
                             achievements, or quit the game. B or Esc goes back to the game."));
            }
        });
        ui.add_space(6.0);
        let mut out = Outcome::Keep;
        ui.horizontal(|ui| {
            super::check(ui, &mut f.dont_show, t!("Don't show this again"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let last = f.page + 1 >= PAGES;
                let next = ui.button(RichText::new(if last { t!("Done") } else { t!("Next") }).bold().size(theme::LARGE));
                if f.page == 0 && f.started == Some(now) {
                    next.request_focus();
                }
                if next.clicked() {
                    if last {
                        out = Outcome::Close;
                    } else {
                        f.page += 1;
                        f.started = None;
                    }
                }
                if f.page > 0 && ui.button(t!("Back")).clicked() {
                    f.page -= 1;
                    f.started = None;
                }
                if !last && ui.button(t!("Skip")).clicked() {
                    out = Outcome::Close;
                }
            });
        });
        out
    }

    /// The tutorial closed (Done, Skip or Escape): remembered unless "Don't show this again" was unticked, then the
    /// first start's welcome screen.
    pub(super) fn tutorial_done(&mut self, f: &TutorialForm) {
        self.state.tutorial_done = f.dont_show;
        self.state.save();
        if f.then_welcome {
            self.dialog = Some(super::dialogs::Dialog::Welcome(Box::new(super::welcome::WelcomeForm::new(&self.settings, self.wake()))));
        }
    }
}
