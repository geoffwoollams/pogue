//! Live tiles on the cards: what an app put on its tile (tiles.rs), drawn as Windows' Start menu draws a medium tile,
//! and moving as it does: new content slides up into place, peek tiles slide between their picture and their text, a
//! queue of notifications turns over every few seconds (each card at its own moment), and the badge sits in the corner.
//! With "Reduce motion" the changes happen without sliding.
use super::fonts;
use super::{file_uri, Gui};
use crate::apps::App;
use crate::tiles::{Align, Block, Branding, Content, Picture, Stacking, Subgroup, Text};
use eframe::egui::{self, epaint, Color32, Pos2, Rect, Vec2};
use std::collections::HashSet;

/// Windows' tile colour for apps whose tiles are transparent: its default accent blue.
const ACCENT: Color32 = Color32::from_rgb(0, 99, 177);
/// How long a slide takes.
const SLIDE: f64 = 0.6;
/// A peek tile: its picture shows this long, then its text, each in turn.
const PEEK_PICTURE: f64 = 4.0;
const PEEK_TEXT: f64 = 4.8;
/// What stands for the app's icon among the contents a card slides between.
const ICON: &str = "\u{0}icon";

/// A card's tile as it moves: what it shows, what it is sliding away from, and its own clock.
#[derive(Default)]
pub(super) struct Anim {
    current: String,
    prev: Option<String>,
    since: f64,
    /// When its queue started turning over (a new notification starts it again, newest first).
    base: f64,
    known: HashSet<String>,
    /// Its own offset, so cards don't all move at once (0 to 1).
    offset: f64,
    /// The pass it was last drawn in.
    drawn: u64,
}

fn ease(p: f64) -> f32 {
    let p = p.clamp(0.0, 1.0);
    // ease-out cubic: quick at first, settling into place
    (1.0 - (1.0 - p).powi(3)) as f32
}

/// A card's own fraction (0 to 1), from its id.
fn offset_of(id: &str) -> f64 {
    let h = id.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    (h % 10007) as f64 / 10007.0
}

/// A badge's glyph, by its name, or its number (99+ past 99).
fn badge_text(v: &str) -> Option<(String, Option<Color32>)> {
    if let Ok(n) = v.trim().parse::<u64>() {
        return (n > 0).then(|| (if n > 99 { "99+".to_string() } else { n.to_string() }, None));
    }
    let (g, c) = match v.trim().to_ascii_lowercase().as_str() {
        "activity" => ("🔄", None),
        "alarm" => ("⏰", None),
        "alert" => ("🔔", None),
        "attention" => ("❗", None),
        "available" => ("⏺", Some(Color32::from_rgb(110, 220, 110))),
        "away" => ("🕓", None),
        "busy" => ("⛔", None),
        "error" => ("✖", None),
        "newmessage" => ("✉", None),
        "paused" => ("⏸", None),
        "playing" => ("▶", None),
        "unavailable" => ("🚫", None),
        _ => return None,
    };
    Some((g.to_string(), c))
}

/// Where a picture is drawn from: its part of the texture so it covers `rect`, cut to fit.
fn cover_uv(size: Vec2, rect: Rect) -> Rect {
    if size.x <= 0.0 || size.y <= 0.0 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let s = (rect.width() / size.x).max(rect.height() / size.y);
    let (u, v) = (rect.width() / (size.x * s), rect.height() / (size.y * s));
    Rect::from_center_size(Pos2::new(0.5, 0.5), Vec2::new(u, v))
}

impl Gui {
    /// A tile's picture, loaded: its texture and size; None while it loads or when there's none.
    fn tile_picture(&mut self, ui: &egui::Ui, a: &App, src: &str) -> Option<(egui::TextureId, Vec2)> {
        let file = match self.tiles.picture(a, src, self.settings.tile_web) {
            Picture::File(f) => f,
            Picture::Pending => {
                self.tile_wake = self.tile_wake.min(0.5);
                return None;
            }
            Picture::None => return None,
        };
        match ui.ctx().try_load_texture(&file_uri(&file), egui::TextureOptions::LINEAR, egui::SizeHint::default()) {
            Ok(egui::load::TexturePoll::Ready { texture }) => Some((texture.id, texture.size)),
            Ok(egui::load::TexturePoll::Pending { .. }) => {
                self.tile_wake = self.tile_wake.min(0.1);
                None
            }
            Err(_) => None,
        }
    }

    /// A picture covering `rect` (cut to fit), or in a circle.
    fn paint_picture(&mut self, ui: &egui::Ui, p: &egui::Painter, a: &App, src: &str, rect: Rect, circle: bool, tint: Color32) {
        let Some((id, size)) = self.tile_picture(ui, a, src) else { return };
        let uv = cover_uv(size, rect);
        if !circle {
            p.image(id, rect, uv, tint);
            return;
        }
        let mut mesh = epaint::Mesh::with_texture(id);
        let (c, r) = (rect.center(), rect.width().min(rect.height()) / 2.0);
        let uvc = uv.center();
        mesh.colored_vertex(c, tint);
        mesh.vertices[0].uv = uvc;
        const N: u32 = 48;
        for i in 0..=N {
            let ang = i as f32 / N as f32 * std::f32::consts::TAU;
            let (s, co) = ang.sin_cos();
            let pos = c + Vec2::new(co, s) * r;
            let uvp = uvc + Vec2::new(co * uv.width() / 2.0, s * uv.height() / 2.0);
            mesh.vertices.push(epaint::Vertex { pos, uv: uvp, color: tint });
            if i > 0 {
                mesh.add_triangle(0, i, i + 1);
            }
        }
        p.add(egui::Shape::mesh(mesh));
    }

    fn text_galley(ui: &egui::Ui, t: &Text, k: f32, width: f32, color: Color32) -> std::sync::Arc<egui::Galley> {
        let family = if t.style.strong { fonts::strong_family() } else { egui::FontFamily::Proportional };
        let color = if t.style.subtle { color.gamma_multiply(0.62) } else { color };
        let mut job = egui::text::LayoutJob::single_section(t.text.clone(), egui::TextFormat::simple(egui::FontId::new(t.style.size * k, family), color));
        job.wrap = egui::text::TextWrapping {
            max_width: width.max(1.0),
            max_rows: if t.wrap { t.max_lines.unwrap_or(usize::MAX) } else { 1 },
            break_anywhere: false,
            overflow_character: Some('…'),
        };
        job.halign = match t.align {
            Align::Left => egui::Align::LEFT,
            Align::Center => egui::Align::Center,
            Align::Right => egui::Align::RIGHT,
        };
        ui.fonts(|f| f.layout_job(job))
    }

    /// The blocks of a tile laid out down `area` (from its top), drawn when `p` is given; their height.
    fn tile_blocks(&mut self, ui: &egui::Ui, p: Option<&egui::Painter>, a: &App, blocks: &[Block], area: Rect, k: f32) -> f32 {
        let mut y = area.top();
        for (i, b) in blocks.iter().enumerate() {
            match b {
                Block::Text(t) => {
                    if t.text.is_empty() {
                        continue;
                    }
                    let g = Self::text_galley(ui, t, k, area.width(), Color32::WHITE);
                    // the large styles sit tighter, as Windows draws them
                    let tight = if t.style.size >= 30.0 { -0.12 * t.style.size * k } else { 0.0 };
                    if i == 0 {
                        y += tight * 0.5;
                    }
                    if let Some(p) = p {
                        let x = match t.align {
                            Align::Left => area.left(),
                            Align::Center => area.center().x,
                            Align::Right => area.right(),
                        };
                        p.galley(Pos2::new(x, y), g.clone(), Color32::WHITE);
                    }
                    y += g.size().y + tight;
                }
                Block::Image(img) => {
                    let w = area.width();
                    let size = self.tile_picture(ui, a, &img.src).map(|(_, s)| s).unwrap_or(Vec2::splat(1.0));
                    let h = if img.circle { w } else { (w * size.y / size.x.max(1.0)).min(area.height().max(w)) };
                    if i > 0 {
                        y += 4.0 * k;
                    }
                    if let Some(p) = p {
                        let r = Rect::from_min_size(Pos2::new(area.left(), y), Vec2::new(w, h));
                        self.paint_picture(ui, p, a, &img.src.clone(), r, img.circle, Color32::WHITE);
                    }
                    y += h + 4.0 * k;
                }
                Block::Group(subs) => {
                    y += self.tile_group(ui, p, a, subs, Rect::from_min_max(Pos2::new(area.left(), y), area.max), k);
                }
            }
        }
        y - area.top()
    }

    fn tile_group(&mut self, ui: &egui::Ui, p: Option<&egui::Painter>, a: &App, subs: &[Subgroup], area: Rect, k: f32) -> f32 {
        let gap = 8.0 * k;
        let given: Vec<f32> = subs.iter().filter_map(|s| s.weight).collect();
        let missing = subs.len() - given.len();
        let fill = if given.is_empty() { 1.0 } else { ((100.0 - given.iter().sum::<f32>()) / missing.max(1) as f32).max(given.iter().sum::<f32>() / given.len() as f32 * 0.5) };
        let weights: Vec<f32> = subs.iter().map(|s| s.weight.unwrap_or(fill)).collect();
        let total: f32 = weights.iter().sum::<f32>().max(0.001);
        let room = area.width() - gap * (subs.len().saturating_sub(1)) as f32;
        let mut x = area.left();
        let rects: Vec<Rect> = weights.iter().map(|w| {
            let r = Rect::from_min_max(Pos2::new(x, area.top()), Pos2::new(x + room * w / total, area.bottom()));
            x = r.right() + gap;
            r
        }).collect();
        let heights: Vec<f32> = subs.iter().zip(&rects).map(|(s, r)| self.tile_blocks(ui, None, a, &s.blocks, *r, k)).collect();
        let h = heights.iter().cloned().fold(0.0, f32::max);
        if let Some(p) = p {
            for ((s, r), sh) in subs.iter().zip(&rects).zip(&heights) {
                let dy = match s.stacking {
                    Stacking::Top => 0.0,
                    Stacking::Center => (h - sh) / 2.0,
                    Stacking::Bottom => h - sh,
                };
                self.tile_blocks(ui, Some(p), a, &s.blocks, r.translate(Vec2::new(0.0, dy)), k);
            }
        }
        h
    }

    /// One face of a tile: its background, picture, darkening and content.
    fn tile_face(&mut self, ui: &egui::Ui, p: &egui::Painter, a: &App, c: &Content, rect: Rect, k: f32, bg: Color32, branding_room: f32) {
        p.rect_filled(rect, 0.0, bg);
        if let Some(src) = &c.background {
            self.paint_picture(ui, p, a, &src.clone(), rect, false, Color32::WHITE);
            if c.overlay > 0.0 {
                p.rect_filled(rect, 0.0, Color32::from_black_alpha((c.overlay * 255.0) as u8));
            }
        }
        if !c.collection.is_empty() {
            let pics = c.collection.clone();
            let n = pics.len().min(4);
            let cells: Vec<Rect> = if n == 1 {
                vec![rect]
            } else {
                let half = rect.size() / 2.0;
                (0..4).map(|i| Rect::from_min_size(rect.min + Vec2::new((i % 2) as f32 * half.x, (i / 2) as f32 * half.y), half)).collect()
            };
            for (src, cell) in pics.iter().zip(cells) {
                self.paint_picture(ui, p, a, src, cell, false, Color32::WHITE);
            }
        }
        let pad = 8.0 * k;
        let area = Rect::from_min_max(rect.min + Vec2::splat(pad), Pos2::new(rect.right() - pad, rect.bottom() - pad - branding_room));
        let h = self.tile_blocks(ui, None, a, &c.blocks, area, k);
        let top = match c.stacking {
            Stacking::Top => area.top(),
            Stacking::Center => area.center().y - h / 2.0,
            Stacking::Bottom => area.bottom() - h,
        };
        // text on a picture with no darkening of the tile's own: a soft shade behind it, as the band is
        if !c.band && h > 0.0 && c.overlay < 0.3 && (c.background.is_some() || !c.collection.is_empty()) {
            let (t, b) = ((top - 12.0 * k).max(rect.top()), if c.stacking == Stacking::Bottom { rect.bottom() } else { (top + h + 12.0 * k).min(rect.bottom()) });
            shade(p, Rect::from_min_max(Pos2::new(rect.left(), t), Pos2::new(rect.right(), b)), 12.0 * k, if c.stacking == Stacking::Bottom { 0.0 } else { 12.0 * k }, 150);
        }
        if c.band && h > 0.0 {
            let band = Rect::from_min_max(Pos2::new(rect.left(), top - 6.0 * k), Pos2::new(rect.right(), rect.bottom()));
            p.rect_filled(band, 0.0, Color32::from_black_alpha(150));
        }
        let clip = p.clip_rect().intersect(rect);
        let inner = p.with_clip_rect(clip);
        self.tile_blocks(ui, Some(&inner), a, &c.blocks, Rect::from_min_max(Pos2::new(area.left(), top), Pos2::new(area.right(), area.bottom().max(top + h))), k);
    }

    /// The name and logo at the bottom, and the badge in the corner.
    fn tile_branding(&mut self, ui: &egui::Ui, p: &egui::Painter, a: &App, c: Option<&Content>, badge: Option<&str>, rect: Rect, k: f32, shaded: bool) {
        let pad = 8.0 * k;
        let branding = c.map_or(Branding::None, |c| c.branding);
        let mut x = rect.left() + pad;
        let base = rect.bottom() - 6.0 * k;
        if shaded && (badge.is_some() || branding != Branding::None) {
            let h = 30.0 * k;
            shade(p, Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - h), rect.max), h, 0.0, 140);
        }
        if matches!(branding, Branding::Logo | Branding::NameAndLogo) {
            if let Some(icon) = &a.icon {
                let r = Rect::from_min_size(Pos2::new(x, base - 18.0 * k), Vec2::splat(18.0 * k));
                super::library::paint_image(ui, p, &egui::Image::new(file_uri(icon)).maintain_aspect_ratio(true), r);
                x = r.right() + 6.0 * k;
            }
        }
        let mut right = rect.right() - pad;
        if let Some((text, color)) = badge.and_then(badge_text) {
            let font = egui::FontId::new(15.0 * k, fonts::strong_family());
            let g = ui.fonts(|f| f.layout_no_wrap(text, font, color.unwrap_or(Color32::WHITE)));
            let pos = Pos2::new(right - g.size().x, base - g.size().y + 1.0 * k);
            // a faint shadow keeps it readable on a light picture
            p.galley(pos + Vec2::splat(1.0), g.clone(), Color32::from_black_alpha(140));
            p.galley(pos, g.clone(), Color32::WHITE);
            right = pos.x - 6.0 * k;
        }
        if matches!(branding, Branding::Name | Branding::NameAndLogo) {
            let name = c.and_then(|c| c.display_name.clone()).unwrap_or_else(|| self.title_of(a));
            let font = egui::FontId::new(12.0 * k, egui::FontFamily::Proportional);
            let mut job = egui::text::LayoutJob::single_section(name, egui::TextFormat::simple(font, Color32::WHITE));
            job.wrap = egui::text::TextWrapping { max_width: (right - x).max(1.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
            let g = ui.fonts(|f| f.layout_job(job));
            p.galley(Pos2::new(x, base - g.size().y), g, Color32::WHITE);
        }
    }

    /// A whole tile showing one notification (or the icon), with the badge; `shift`: how far a peek tile has slid from
    /// its picture to its text (0 to 1).
    fn tile_content(&mut self, ui: &egui::Ui, p: &egui::Painter, a: &App, key: &str, rect: Rect, badge: Option<&str>, shift: f32) {
        let k = rect.width() / 150.0;
        let bg = a.background().map(|[r, g, b]| Color32::from_rgb(r, g, b)).unwrap_or(ACCENT);
        if key == ICON {
            self.paint_icon(ui, p, a, rect, 0.0);
            if badge.is_some() {
                self.tile_branding(ui, p, a, None, badge, rect, k, false);
            }
            return;
        }
        let names = self.tile_names(a);
        let content = self.tiles.content(key, &names);
        let Some(c) = content.as_ref().as_ref() else {
            self.paint_icon(ui, p, a, rect, 0.0);
            return;
        };
        let room = if c.branding == Branding::None && badge.is_none() { 0.0 } else { 22.0 * k };
        if c.peek.is_empty() {
            self.tile_face(ui, p, a, c, rect, k, bg, room);
        } else {
            // the picture above the text, the tile sliding between them
            let h = rect.height();
            let pic = rect.translate(Vec2::new(0.0, -shift * h));
            let text = rect.translate(Vec2::new(0.0, (1.0 - shift) * h));
            if shift < 1.0 {
                p.rect_filled(pic, 0.0, bg);
                let peek = c.peek.clone();
                if peek.len() == 1 {
                    self.paint_picture(ui, p, a, &peek[0], pic, false, Color32::WHITE);
                } else {
                    let collection = Content { collection: peek, blocks: Vec::new(), background: None, peek: Vec::new(), ..c.clone() };
                    self.tile_face(ui, p, a, &collection, pic, k, bg, 0.0);
                }
            }
            if shift > 0.0 {
                self.tile_face(ui, p, a, c, text, k, bg, room);
            }
        }
        // a picture under the name: shaded at the bottom so it reads
        let shaded = c.background.is_some() || !c.collection.is_empty() || (!c.peek.is_empty() && shift < 0.5);
        self.tile_branding(ui, p, a, Some(c), badge, rect, k, shaded);
    }

    /// What a tile's text may be that just repeats the app's name.
    fn tile_names(&self, a: &App) -> Vec<String> {
        vec![self.title_of(a), a.title().to_string(), a.name.clone()]
    }

    /// Draws an app's live tile on its card; false when it has none (the card shows its icon then).
    pub(super) fn paint_live_tile(&mut self, ui: &egui::Ui, a: &App, rect: Rect) -> bool {
        if !self.settings.live_tiles || !a.is_uwp() {
            return false;
        }
        let id = a.id();
        let t = ui.input(|i| i.time);
        let still = self.settings.reduce_motion;
        let shown = self.tiles.shown(a);
        // newest first: the queue turns over from the latest
        let names = self.tile_names(a);
        let keys: Vec<&str> = match &shown {
            Some(s) if !s.notes.is_empty() => s.notes.iter().rev().map(|n| n.xml.as_str())
                .filter(|x| self.tiles.content(x, &names).is_some()).collect(),
            _ => Vec::new(),
        };
        let badge = shown.as_ref().and_then(|s| s.badge.clone());
        let anim = self.tile_anim.entry(id.clone()).or_insert_with(|| {
            let offset = offset_of(&id);
            Anim { current: String::new(), prev: None, since: 0.0, base: t - offset * 7.0, known: HashSet::new(), offset, drawn: 0 }
        });
        // back on the screen (scrolled to, a search cleared): what changed meanwhile is there already
        let pass = ui.ctx().cumulative_pass_nr();
        let back = std::mem::replace(&mut anim.drawn, pass) + 1 < pass;
        if keys.is_empty() {
            // the icon: what a tile slides away from when its first notification comes
            anim.current = ICON.to_string();
            anim.prev = None;
            anim.known.clear();
            if badge.is_none() {
                return false;
            }
        } else {
            let newest = keys[0];
            if !anim.known.contains(newest) && !anim.known.is_empty() {
                anim.base = t;
            }
            if !keys.iter().all(|k| anim.known.contains(*k)) || !anim.known.iter().all(|k| keys.contains(&k.as_str())) {
                anim.known = keys.iter().map(|k| k.to_string()).collect();
            }
        }
        let period = 6.0 + anim.offset * 2.5;
        let index = if keys.len() > 1 { ((t - anim.base) / period).floor().max(0.0) as usize % keys.len() } else { 0 };
        let target = keys.get(index).copied().unwrap_or(ICON);
        if anim.current != target {
            if !anim.current.is_empty() && !still && !back {
                anim.prev = Some(std::mem::take(&mut anim.current));
                anim.since = t;
            }
            anim.current = target.to_string();
        }
        let progress = t - anim.since;
        if progress >= SLIDE {
            anim.prev = None;
        }
        let (prev, current, offset) = (anim.prev.clone(), anim.current.clone(), anim.offset);
        // when it next moves by itself
        let mut wake = if keys.len() > 1 { period - (t - anim.base).rem_euclid(period) } else { f64::MAX };
        // a peek tile's slide between picture and text
        let cycle = PEEK_PICTURE + SLIDE + PEEK_TEXT + SLIDE;
        let phase = (t + offset * cycle).rem_euclid(cycle);
        let has_peek = |s: &mut Self, key: &str| s.tiles.content(key, &names).as_ref().as_ref().is_some_and(|c| !c.peek.is_empty());
        let shift = if !has_peek(self, &current) {
            0.0
        } else if still {
            // without motion: the picture, then the text, each for half the time
            wake = wake.min(if phase < cycle / 2.0 { cycle / 2.0 - phase } else { cycle - phase });
            if phase < cycle / 2.0 { 0.0 } else { 1.0 }
        } else if phase < PEEK_PICTURE {
            wake = wake.min(PEEK_PICTURE - phase);
            0.0
        } else if phase < PEEK_PICTURE + SLIDE {
            wake = 0.0;
            ease((phase - PEEK_PICTURE) / SLIDE)
        } else if phase < PEEK_PICTURE + SLIDE + PEEK_TEXT {
            wake = wake.min(PEEK_PICTURE + SLIDE + PEEK_TEXT - phase);
            1.0
        } else {
            wake = 0.0;
            1.0 - ease((phase - PEEK_PICTURE - SLIDE - PEEK_TEXT) / SLIDE)
        };
        let painter = ui.painter().with_clip_rect(ui.painter().clip_rect().intersect(rect));
        match prev {
            Some(prev) => {
                // the new content slides up into place, pushing the old out of the top
                let s = ease(progress / SLIDE);
                let h = rect.height();
                self.tile_content(ui, &painter, a, &prev, rect.translate(Vec2::new(0.0, -s * h)), badge.as_deref(), 0.0);
                self.tile_content(ui, &painter, a, &current, rect.translate(Vec2::new(0.0, (1.0 - s) * h)), badge.as_deref(), shift);
                wake = 0.0;
            }
            None => self.tile_content(ui, &painter, a, &current, rect, badge.as_deref(), shift),
        }
        self.tile_wake = self.tile_wake.min(wake);
        true
    }
}

/// A black shade over `rect` that fades in over `up` at the top and out over `down` at the bottom (a `down` of 0 stays solid
/// to the bottom edge), `alpha` at the most.
fn shade(p: &egui::Painter, rect: Rect, up: f32, down: f32, alpha: u8) {
    let clear = Color32::from_black_alpha(0);
    let dark = Color32::from_black_alpha(alpha);
    let mut mesh = egui::Mesh::default();
    let mut row = |y: f32, c: Color32| {
        let i = mesh.vertices.len() as u32;
        for x in [rect.left(), rect.right()] {
            mesh.vertices.push(egui::epaint::Vertex { pos: Pos2::new(x, y), uv: egui::epaint::WHITE_UV, color: c });
        }
        i
    };
    let up = up.min(rect.height() / 2.0);
    let down = down.min(rect.height() / 2.0);
    let rows = [(rect.top(), clear), (rect.top() + up, dark), (rect.bottom() - down, dark), (rect.bottom(), if down > 0.0 { clear } else { dark })];
    let ids: Vec<u32> = rows.iter().map(|(y, c)| row(*y, *c)).collect();
    for w in ids.windows(2) {
        mesh.indices.extend([w[0], w[0] + 1, w[1], w[0] + 1, w[1] + 1, w[1]]);
    }
    p.add(egui::Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges() {
        assert_eq!(badge_text("7").unwrap().0, "7");
        assert_eq!(badge_text("150").unwrap().0, "99+");
        assert!(badge_text("0").is_none());
        assert!(badge_text("alert").is_some());
        assert!(badge_text("nonsense").is_none());
    }

    #[test]
    fn covering() {
        // a wide picture in a square: its middle
        let uv = cover_uv(Vec2::new(200.0, 100.0), Rect::from_min_size(Pos2::ZERO, Vec2::splat(50.0)));
        assert!((uv.width() - 0.5).abs() < 1e-4 && (uv.height() - 1.0).abs() < 1e-4);
        assert!((uv.center().x - 0.5).abs() < 1e-4);
    }
}

#[cfg(test)]
mod glyph_tests {
    /// Every badge glyph is in the fonts Pogue draws with, so none shows as an empty box.
    #[test]
    fn badge_glyphs_exist() {
        use eframe::egui::FontId;
        let f = eframe::egui::epaint::text::Fonts::new(1.0, 2048, crate::ui::plain_fonts());
        for v in ["activity", "alarm", "alert", "attention", "available", "away", "busy", "error",
                  "newMessage", "paused", "playing", "unavailable"] {
            let (g, _) = super::badge_text(v).unwrap();
            for c in g.chars() {
                assert!(f.has_glyph(&FontId::proportional(12.0), c), "{v}: {c}");
            }
        }
    }
}
