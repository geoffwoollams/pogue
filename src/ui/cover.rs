//! The cover drawn for a game without a picture: a colour of its own with faint rings, its title, and the logo of what
//! runs it. Too small for a title, only the colour and the logo.
//!
//! Outside Pogue's window the same is an icon: covericon.rs.
use super::{fonts, mirror, Gui};
use crate::apps::App;
use crate::covericon;
pub use crate::covericon::Logo;
use eframe::egui::{self, Color32, Galley, Rect, TextureHandle, TextureOptions, Vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// The logo's picture, read when first needed.
fn logo_texture(logo: Logo, ctx: &egui::Context) -> Option<TextureHandle> {
    texture(ctx, egui::Id::new(("cover-logo", logo)), || {
        let img = image::load_from_memory(logo.png()).ok()?.into_rgba8();
        Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img))
    })
}

fn texture(ctx: &egui::Context, id: egui::Id, make: impl FnOnce() -> Option<egui::ColorImage>) -> Option<TextureHandle> {
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return Some(t);
    }
    // (with smaller copies, so that a small logo isn't ragged)
    let options = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    let t = ctx.load_texture(format!("{id:?}"), make()?, options);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    Some(t)
}

// ------------------------------------------------------------------------------------------------------------- colours

/// A game's colour.
pub fn colour(title: &str) -> Color32 {
    let [r, g, b] = covericon::colour(title);
    Color32::from_rgb(r, g, b)
}

// -------------------------------------------------------------------------------------------------------------- places

/// Below this there is no reading a title: the logo in the middle.
const SMALL: f32 = 72.0;
/// The logo's side on a tile, of the tile's width.
const LOGO: f32 = 0.34;

/// Where the logo and the title go in a tile (as read from left to right).
#[derive(Debug)]
struct Places {
    logo: Rect,
    title: Option<Rect>,
    /// The size the title's letters go by.
    unit: f32,
}

fn places(tile: Rect) -> Places {
    let (w, h) = (tile.width(), tile.height());
    let unit = w.min(h);
    if unit < SMALL {
        return Places { logo: Rect::from_center_size(tile.center(), Vec2::splat(unit * 0.78)), title: None, unit };
    }
    let pad = (unit * 0.065).max(5.0);
    let inset = unit * 0.045;
    // a wide one (the sidebar's): the title beside the logo, else above it
    let wide = w > 1.35 * h;
    let side = if wide { (h * 0.55).min(w * LOGO) } else { w * LOGO };
    let logo = Rect::from_min_size(tile.max - Vec2::splat(side + inset), Vec2::splat(side));
    let max = if wide { egui::pos2(logo.left() - inset, tile.bottom() - pad) } else { egui::pos2(tile.right() - pad, logo.top() - unit * 0.015) };
    Places { logo, title: Some(Rect::from_min_max(tile.min + Vec2::splat(pad), max)), unit }
}

// --------------------------------------------------------------------------------------------------------------- title

/// The letters' sizes tried, of the tile's side, the largest first.
const SIZES: [f32; 5] = [0.16, 0.14, 0.124, 0.11, 0.096];
const LEAST: f32 = 9.5;
const ROWS: usize = 4;

/// Scripts whose words may be broken anywhere, or that don't part them with spaces.
fn no_spaces(c: char) -> bool {
    matches!(c, '\u{0E00}'..='\u{0EFF}' | '\u{1000}'..='\u{109F}' | '\u{1780}'..='\u{17FF}' | '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}' | '\u{20000}'..='\u{3FFFF}')
}

/// The title's letters at a size, in `width`.
fn job(title: &str, size: f32, width: f32, rows: usize, right: bool) -> egui::text::LayoutJob {
    let mut format = egui::TextFormat::simple(egui::FontId::new(size, fonts::title_family()), Color32::WHITE);
    // closer lines, where no marks above or below the letters need the room
    if title.chars().all(|c| c < '\u{0590}' || ('\u{2000}'..'\u{2190}').contains(&c)) {
        format.line_height = Some((size * 1.14).round());
    }
    let mut job = egui::text::LayoutJob::single_section(title.to_string(), format);
    job.wrap = egui::text::TextWrapping { max_width: width, max_rows: rows, break_anywhere: false, overflow_character: Some('…') };
    job.halign = if right { egui::Align::RIGHT } else { egui::Align::LEFT };
    job
}

fn fits(g: &Galley, area: Vec2) -> bool {
    !g.elided && g.rows.len() <= ROWS && g.size().y <= area.y + 0.5 && g.size().x <= area.x + 0.5
}

/// The largest size at which the title fits in `area` with no word broken; else the smallest, cut short.
fn search(lay: &dyn Fn(egui::text::LayoutJob) -> Arc<Galley>, title: &str, unit: f32, area: Vec2, right: bool) -> (f32, usize) {
    let size_at = |k: f32| (unit * k).max(LEAST).round();
    let longest = title.split_whitespace().filter(|w| !w.chars().any(no_spaces)).max_by_key(|w| w.chars().count());
    for k in SIZES {
        let size = size_at(k);
        let word_fits = longest.is_none_or(|w| lay(job(w, size, f32::INFINITY, 1, false)).size().x <= area.x);
        if word_fits && fits(&lay(job(title, size, area.x, usize::MAX, right)), area) {
            return (size, usize::MAX);
        }
    }
    let size = size_at(SIZES[SIZES.len() - 1]);
    let row = lay(job(title, size, f32::INFINITY, 1, false)).size().y.max(1.0);
    (size, ((area.y / row).floor() as usize).clamp(1, ROWS))
}

/// What was worked out for a title, its room and the screen's scale: the size, the rows, and how wide the title was
/// then (other fonts may have come since).
type Found = HashMap<(String, [u32; 4], bool), (f32, usize, f32)>;

thread_local! {
    static FOUND: RefCell<Found> = RefCell::default();
}

fn title_galley(lay: &dyn Fn(egui::text::LayoutJob) -> Arc<Galley>, scale: f32, title: &str, unit: f32, area: Vec2, right: bool) -> Arc<Galley> {
    let key = (title.to_string(), [unit.round() as u32, area.x.round() as u32, area.y.round() as u32, (scale * 100.0) as u32], right);
    let probe = lay(job(title, 10.0, f32::INFINITY, 1, false)).size().x;
    let known = FOUND.with(|f| f.borrow().get(&key).copied()).filter(|k| k.2 == probe);
    let (size, rows) = match known {
        Some((size, rows, _)) => (size, rows),
        None => {
            let (size, rows) = search(lay, title, unit, area, right);
            FOUND.with(|f| {
                let mut f = f.borrow_mut();
                if f.len() > 4000 {
                    f.clear();
                }
                f.insert(key, (size, rows, probe));
            });
            (size, rows)
        }
    };
    lay(job(title, size, area.x, rows, right))
}

// --------------------------------------------------------------------------------------------------------------- paint

const MASK: usize = 512;

/// The faint rings round a point near the bottom right corner, as a square picture.
fn rings() -> egui::ColorImage {
    let mut img = egui::ColorImage::new([MASK, MASK], Color32::TRANSPARENT);
    let (centre, half) = (0.882 * MASK as f32, 0.044 * MASK as f32);
    for (i, px) in img.pixels.iter_mut().enumerate() {
        let at = egui::vec2((i % MASK) as f32 + 0.5, (i / MASK) as f32 + 0.5) - Vec2::splat(centre);
        let r = at.length();
        let cover = [0.176, 0.365, 0.553, 0.741].iter().map(|k| (half - (r - k * MASK as f32).abs() + 0.5).clamp(0.0, 1.0)).fold(0.0, f32::max);
        // (white at this strength on the screen: Color32::from_white_alpha would make it much stronger)
        let a = (cover * 0.13 * 255.0).round() as u8;
        *px = Color32::from_rgba_premultiplied(a, a, a, a);
    }
    img
}

/// The cover in `rect`, drawn with `p`. `colour_by`: the game's own title, which the colour goes by.
pub fn paint(ui: &egui::Ui, p: &egui::Painter, rect: Rect, rounding: f32, title: &str, colour_by: &str, logo: Logo) {
    let corner = egui::CornerRadius::from(rounding);
    p.rect_filled(rect, corner, colour(colour_by));
    let at = places(rect);
    let picture = |texture: &TextureHandle, place: Rect, uv: Rect, corner| {
        let texture = egui::load::SizedTexture::new(texture.id(), texture.size_vec2());
        let image = egui::Image::new(texture).uv(uv).corner_radius(corner);
        egui::widgets::paint_texture_at(p, place, image.image_options(), &texture);
    };
    if at.title.is_some() {
        if let Some(t) = texture(ui.ctx(), egui::Id::new("cover-rings"), || Some(rings())) {
            // (a wider tile has them at its right end, larger than it is high)
            let (w, h) = (rect.width(), rect.height());
            let side = h.max(0.75 * w);
            let mut uv = Rect::from_min_max(egui::pos2(1.0 - w / side, 1.0 - h / side), egui::pos2(1.0, 1.0));
            // pictures aren't turned round where the rest is: the rings go with the logo
            if mirror::on() {
                std::mem::swap(&mut uv.min.x, &mut uv.max.x);
            }
            picture(&t, rect, uv, corner);
        }
    }
    if let Some(t) = logo_texture(logo, ui.ctx()) {
        picture(&t, at.logo, Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::CornerRadius::ZERO);
    }
    if let Some(area) = at.title {
        let right = mirror::on();
        let lay = |job| ui.fonts(|f| f.layout_job(job));
        let galley = title_galley(&lay, ui.ctx().pixels_per_point(), title, at.unit, area.size(), right);
        // (turned round, right aligned letters here are at the title's right on the screen)
        let x = if right { area.left() + galley.size().x } else { area.left() };
        p.with_clip_rect(p.clip_rect().intersect(rect)).galley(egui::pos2(x, area.top()), galley, Color32::WHITE);
    }
}

impl Gui {
    /// A game without a picture, in `rect`.
    pub(super) fn paint_cover(&self, ui: &egui::Ui, p: &egui::Painter, a: &App, rect: Rect, rounding: f32) {
        paint(ui, p, rect, rounding, &self.title_of(a), a.title(), Logo::of(a));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::covericon::COLOURS;

    fn luminance(c: [f32; 3]) -> f32 {
        let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let [r, g, b] = c.map(|v| linear(v / 255.0));
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    #[test]
    fn colours_stay_and_white_is_read_on_them() {
        // (what it is on one computer it is on every one)
        assert_eq!(colour("Kites"), Color32::from_rgb(0x5A, 0x62, 0x2A));
        let used: std::collections::HashSet<Color32> = (0..200).map(|i| colour(&format!("Game {i}"))).collect();
        assert_eq!(used.len(), COLOURS.len());
        for c in COLOURS {
            let c = c.map(f32::from);
            // also where a ring lies under the letters
            for under in [c, c.map(|v| v + (255.0 - v) * 0.13)] {
                let contrast = 1.05 / (luminance(under) + 0.05);
                assert!(contrast >= 4.5, "{under:?} {contrast}");
            }
        }
    }

    #[test]
    fn titles_fit_beside_the_logo() {
        let fonts = egui::epaint::text::Fonts::new(1.0, 4096, fonts::plain());
        let lay = |job| fonts.layout_job(job);
        let long = "The Extraordinarily Long and Winding Voyage of Several Paper Boats, Collected Edition with Everything";
        let titles = ["Kites", "Paper Boats", "Marbles III: The Return", "Supercalifragilisticexpialidocious", long,
                      "紙の船の長い長い旅とその後の物語", "สวนยามค่ำคืนและการเดินทางอันยาวนานของเรือกระดาษ", "سباق النجوم: العودة الكبرى إلى الديار"];
        for size in [Vec2::splat(90.0), Vec2::splat(150.0), Vec2::splat(225.0), Vec2::new(318.0, 148.0), Vec2::new(508.0, 220.0)] {
            let tile = Rect::from_min_size(egui::pos2(0.0, 0.0), size);
            let at = places(tile);
            let area = at.title.unwrap();
            assert!(!area.intersects(at.logo) && tile.contains_rect(area) && tile.contains_rect(at.logo), "{at:?}");
            for title in titles {
                let g = title_galley(&lay, 1.0, title, at.unit, area.size(), false);
                assert!(g.size().x <= area.width() + 0.5 && g.size().y <= area.height() + 0.5 && g.rows.len() <= ROWS,
                        "{title} {size:?} {:?} {:?}", g.size(), area.size());
            }
            // a short one whole and large, an endless one small and cut short
            let short = title_galley(&lay, 1.0, "Kites", at.unit, area.size(), false);
            let cut = title_galley(&lay, 1.0, &long.repeat(3), at.unit, area.size(), false);
            assert!(!short.elided && short.rows.len() == 1 && cut.elided, "{size:?}");
            assert!(short.job.sections[0].format.font_id.size >= cut.job.sections[0].format.font_id.size);
        }
        let small = places(Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::splat(40.0)));
        assert!(small.title.is_none() && small.logo.center() == egui::pos2(20.0, 20.0));
    }
}
