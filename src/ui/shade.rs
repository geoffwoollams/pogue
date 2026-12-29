//! Shading: the top bar gets a darker band along its foot and the sidebar one along its left edge; and the ring that turns
//! while something goes on.
use eframe::egui::{self, Color32, Rect};

/// A band of `deep` (a dark shade of the bar's colour) along the foot of `rect` (the top bar), painted under its controls:
/// no higher than the room below them, so the bar looks no higher than it is. A fine line of it along the foot.
pub fn bar_foot(rect: Rect, deep: Color32) -> egui::Shape {
    let top = rect.bottom() - f32::from(super::theme::BAR_PAD.bottom) - 2.0;
    let mut mesh = egui::Mesh::default();
    let clear = Color32::TRANSPARENT;
    let line_color = deep;
    let deep = deep.gamma_multiply(0.4);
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
    let size = ui.spacing().interact_size.y.min(22.0);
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
