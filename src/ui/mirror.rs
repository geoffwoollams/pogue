//! The interface turned round for languages read from right to left. Everything is laid out from left to right as for the
//! others; epaint (vendor/epaint) turns the finished picture round, with its text still readable and its pictures as they
//! are, and here the mouse, the arrow keys and what the system is told are turned round to match.
use eframe::egui::{self, viewport::ResizeDirection, layers::ShapeIdx, CursorIcon, Event, Key, Rect, Shape};
use egui::epaint::text::shaping;

pub fn on() -> bool {
    shaping::right_to_left()
}

/// Before anything else looks at a frame's input.
pub fn input(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let known = egui::Id::new("mirror");
    if !ctx.data(|d| d.get_temp::<bool>(known).unwrap_or(false)) {
        ctx.data_mut(|d| d.insert_temp(known, true));
        ctx.on_end_pass("mirror", std::sync::Arc::new(output));
    }
    let width = raw.screen_rect.unwrap_or_else(|| ctx.screen_rect()).width();
    shaping::set_mirror_width(width);
    if !on() {
        return;
    }
    for e in &mut raw.events {
        match e {
            Event::PointerMoved(pos) | Event::PointerButton { pos, .. } | Event::Touch { pos, .. } => pos.x = width - pos.x,
            Event::MouseMoved(delta) | Event::MouseWheel { delta, .. } => delta.x = -delta.x,
            Event::Key { key, .. } => *key = self::key(*key),
            _ => {}
        }
    }
}

/// Draws something in `area` that looks the same whatever way the text is read: a controller, a keyboard's keys, a code that is
/// scanned, another program's window.
pub fn unturned<R>(p: &egui::Painter, area: Rect, draw: impl FnOnce() -> R) -> R {
    if !on() {
        return draw();
    }
    let from = p.add(Shape::Noop).0;
    let drawn = draw();
    let to = p.add(Shape::Noop).0;
    let both = area.min.x + area.max.x;
    p.ctx().graphics_mut(|g| {
        for i in from..to {
            g.entry(p.layer_id()).mutate_shape(ShapeIdx(i), |s| {
                if !s.clip_rect.contains_rect(area) {
                    s.clip_rect = turned(s.clip_rect, both);
                }
                turn(&mut s.shape, both);
            });
        }
    });
    drawn
}

fn turned(r: Rect, both: f32) -> Rect {
    Rect::from_x_y_ranges(both - r.max.x..=both - r.min.x, r.y_range())
}

/// Turns a shape round, so that what is at `x` is at `both - x`; its text and pictures keep being read as they are.
fn turn(shape: &mut Shape, both: f32) {
    let point = |p: &mut egui::Pos2| p.x = both - p.x;
    match shape {
        Shape::Noop | Shape::Callback(_) => {}
        Shape::Vec(all) => all.iter_mut().for_each(|s| turn(s, both)),
        Shape::Circle(c) => point(&mut c.center),
        Shape::Ellipse(e) => point(&mut e.center),
        Shape::LineSegment { points, .. } => points.iter_mut().for_each(point),
        Shape::Path(p) => p.points.iter_mut().for_each(point),
        Shape::QuadraticBezier(b) => b.points.iter_mut().for_each(point),
        Shape::CubicBezier(b) => b.points.iter_mut().for_each(point),
        Shape::Rect(r) => {
            r.rect = turned(r.rect, both);
            let c = &mut r.corner_radius;
            (c.nw, c.ne, c.sw, c.se) = (c.ne, c.nw, c.se, c.sw);
        }
        Shape::Text(t) => t.pos.x = both - t.pos.x - t.galley.rect.min.x - t.galley.rect.max.x,
        Shape::Mesh(mesh) => {
            let bounds = mesh.calc_bounds();
            let picture = mesh.texture_id != egui::TextureId::default();
            for v in &mut std::sync::Arc::make_mut(mesh).vertices {
                v.pos.x = if picture { v.pos.x + both - bounds.min.x - bounds.max.x } else { both - v.pos.x };
            }
        }
    }
}

/// What the system is told after a frame.
fn output(ctx: &egui::Context) {
    if !on() {
        return;
    }
    let width = ctx.screen_rect().width();
    ctx.output_mut(|o| {
        if let Some(ime) = &mut o.ime {
            ime.rect = turned(ime.rect, width);
            ime.cursor_rect = turned(ime.cursor_rect, width);
        }
        o.cursor_icon = match o.cursor_icon {
            CursorIcon::ResizeEast => CursorIcon::ResizeWest,
            CursorIcon::ResizeWest => CursorIcon::ResizeEast,
            CursorIcon::ResizeNorthEast => CursorIcon::ResizeNorthWest,
            CursorIcon::ResizeNorthWest => CursorIcon::ResizeNorthEast,
            CursorIcon::ResizeSouthEast => CursorIcon::ResizeSouthWest,
            CursorIcon::ResizeSouthWest => CursorIcon::ResizeSouthEast,
            CursorIcon::ResizeNeSw => CursorIcon::ResizeNwSe,
            CursorIcon::ResizeNwSe => CursorIcon::ResizeNeSw,
            other => other,
        };
    });
}

/// The arrow that goes the same way in the layout as this one does on the screen.
pub fn key(key: Key) -> Key {
    match key {
        Key::ArrowLeft if on() => Key::ArrowRight,
        Key::ArrowRight if on() => Key::ArrowLeft,
        other => other,
    }
}

/// The edge or corner of the window that is at this one of the layout.
pub fn edge(d: ResizeDirection) -> ResizeDirection {
    use ResizeDirection::*;
    match d {
        d if !on() => d,
        East => West,
        West => East,
        NorthEast => NorthWest,
        NorthWest => NorthEast,
        SouthEast => SouthWest,
        SouthWest => SouthEast,
        d => d,
    }
}
