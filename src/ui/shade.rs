//! Shading: buttons get a soft vertical gradient (lighter at the top, a little darker at the bottom) instead of a flat
//! fill, the top bar a darker band along its foot and the sidebar one along its left edge. egui draws buttons flat, so once a frame is laid out the rounded
//! rectangles filled with a button colour are given a gradient texture, which the fill colour tints.
use super::tint;
use eframe::egui::{self, epaint, Color32, Rect, TextureHandle};
use std::sync::Arc;

/// The fills of buttons drawn with colours of their own this frame (the notices'), besides the style's.
const EXTRA: &str = "shade_button_fills";

/// A white-to-grey gradient, top to bottom, that a button's fill multiplies.
pub fn texture(ctx: &egui::Context) -> TextureHandle {
    let n = 32;
    let pixels = (0..n).map(|i| {
        let t = i as f32 / (n - 1) as f32;
        // flat over the top third, then easing down
        let t = ((t - 0.3) / 0.7).max(0.0);
        let g = (255.0 - 34.0 * t * t.sqrt()).round() as u8;
        Color32::from_gray(g)
    }).collect();
    let img = egui::ColorImage { size: [1, n], pixels };
    ctx.load_texture("button_shade", img, egui::TextureOptions::LINEAR)
}

/// Buttons drawn this frame in `fills` that aren't the style's own widget colours (the notices' buttons) are shaded too.
pub fn also(ctx: &egui::Context, fills: &[Color32]) {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Color32>>(egui::Id::new(EXTRA)).extend_from_slice(fills));
}

/// Shade every button laid out this frame: called once everything is drawn.
pub fn buttons(ctx: &egui::Context, tex: &TextureHandle) {
    let style = ctx.style();
    let v = &style.visuals;
    let w = &v.widgets;
    let mut fills = vec![v.selection.bg_fill];
    for x in [&w.inactive, &w.hovered, &w.active, &w.open] {
        fills.push(x.weak_bg_fill);
        fills.push(x.bg_fill);
    }
    // the panels and windows are never mistaken for a button
    let never = [v.panel_fill, v.window_fill, v.extreme_bg_color, v.faint_bg_color, w.noninteractive.weak_bg_fill, w.noninteractive.bg_fill];
    fills.retain(|f| !never.contains(f));
    fills.extend(ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Vec<Color32>>(egui::Id::new(EXTRA)))));
    let brush = Arc::new(epaint::Brush { fill_texture_id: tex.id(), uv: Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)) });
    let dark = v.dark_mode;
    let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    ctx.graphics_mut(|g| {
        for layer in layers {
            let Some(list) = g.get_mut(layer) else { continue };
            let n = list.all_entries().len();
            for i in 0..n {
                list.mutate_shape(egui::layers::ShapeIdx(i), |cs| {
                    let epaint::Shape::Rect(r) = &mut cs.shape else { return };
                    let (wd, h) = (r.rect.width(), r.rect.height());
                    // a button's size and rounding: not slider rails, scroll bars, text selections or panels
                    if r.brush.is_some() || r.blur_width > 0.0 || r.fill.a() != 255 || r.corner_radius == egui::CornerRadius::ZERO
                        || !(12.0..=60.0).contains(&h) || wd < 14.0 || !fills.contains(&r.fill) {
                        return;
                    }
                    // a touch lighter, so the gradient darkens toward the foot rather than the whole button
                    r.fill = tint::mix(r.fill, Color32::WHITE, if dark { 0.07 } else { 0.35 });
                    r.brush = Some(brush.clone());
                    // (an outline can't be drawn together with a picture: it comes after it)
                    let line = std::mem::replace(&mut r.stroke, egui::Stroke::NONE);
                    if !line.is_empty() {
                        let outline = epaint::Shape::Rect(epaint::RectShape::stroke(r.rect, r.corner_radius, line, r.stroke_kind));
                        cs.shape = epaint::Shape::Vec(vec![epaint::Shape::Rect(r.clone()), outline]);
                    }
                });
            }
        }
    });
}

/// A band of `deep` (a dark shade of the bar's colour) along the foot of `rect` (the top bar), fading in from near its
/// top, painted under its controls, with a fine line of it along the foot.
pub fn bar_foot(rect: Rect, deep: Color32) -> egui::Shape {
    let top = rect.top() + rect.height() * 0.2;
    let mut mesh = egui::Mesh::default();
    let clear = Color32::TRANSPARENT;
    let line_color = deep;
    let deep = deep.gamma_multiply(0.6);
    mesh.colored_vertex(egui::pos2(rect.left(), top), clear);
    mesh.colored_vertex(egui::pos2(rect.right(), top), clear);
    mesh.colored_vertex(egui::pos2(rect.left(), rect.bottom()), deep);
    mesh.colored_vertex(egui::pos2(rect.right(), rect.bottom()), deep);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    // and a fine line along its foot
    let line = egui::Shape::line_segment([egui::pos2(rect.left(), rect.bottom() - 0.5), egui::pos2(rect.right(), rect.bottom() - 0.5)],
                                         egui::Stroke::new(1.0, line_color));
    egui::Shape::Vec(vec![egui::Shape::mesh(mesh), line])
}

/// The sidebar's left edge, as the top bar's foot: a fine line of `deep`, and a band of it fading out to the right over
/// `width` points, most of it gone in the first half, before the sidebar's text starts.
pub fn side_edge(rect: Rect, width: f32, deep: Color32) -> egui::Shape {
    let mut mesh = egui::Mesh::default();
    let band = deep.gamma_multiply(0.6);
    let steps = 6;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let c = band.gamma_multiply((1.0 - t) * (1.0 - t));
        let x = rect.left() + width * t;
        mesh.colored_vertex(egui::pos2(x, rect.top()), c);
        mesh.colored_vertex(egui::pos2(x, rect.bottom()), c);
    }
    for i in 0..steps as u32 {
        let k = i * 2;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 3, k + 2);
    }
    let line = egui::Shape::line_segment([egui::pos2(rect.left() + 0.5, rect.top()), egui::pos2(rect.left() + 0.5, rect.bottom())],
                                         egui::Stroke::new(1.0, deep));
    egui::Shape::Vec(vec![egui::Shape::mesh(mesh), line])
}

/// A ring that turns while something goes on, a step at a time: egui's own has the whole window drawn anew for every picture
/// of the screen, as long as a download takes. It turns slower still while another window is used, a game for example.
pub fn turning(ui: &mut egui::Ui, color: Option<egui::Color32>) -> egui::Response {
    const STEPS: f64 = 12.0;
    let every = if ui.input(|i| i.focused) { 0.1 } else { 0.5 };
    let size = ui.spacing().interact_size.y;
    let (rect, r) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(every));
        let color = color.unwrap_or(ui.visuals().strong_text_color());
        let start = (ui.input(|i| i.time) / every).floor() % STEPS / STEPS * std::f64::consts::TAU;
        let radius = rect.height() / 2.0 - 2.0;
        let ring = (0..=24).map(|n| {
            let (sin, cos) = (start + f64::from(n) / 24.0 * 0.75 * std::f64::consts::TAU).sin_cos();
            rect.center() + radius * egui::vec2(cos as f32, sin as f32)
        }).collect();
        ui.painter().add(egui::Shape::line(ring, egui::Stroke::new(3.0_f32, color)));
    }
    r
}
