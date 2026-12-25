//! Each app's own colour, from its logo: what the library's background, its card and the sidebar are shaded with.
//!
//! The colour is the logo's most common vivid hue (a hue histogram weighted by saturation and brightness), not a plain
//! average, which turns a red and green logo brown. A logo drawn on the manifest's tile colour is read on that colour.
//! Grey logos give a grey: the shading then stays neutral. Black and near-black are left out in the dark theme, and
//! white and near-white in the light one: they're the theme's own background, not the logo's colour. So each logo has a
//! colour for each theme.
use crate::apps::App;
use eframe::egui::{self, Color32, Pos2, Rect};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What Pogue knows of an image: its colour per theme (light, dark), whether it is a picture, and its colours' range.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Look {
    pub tint: [Option<[u8; 3]>; 2],
    /// Solid all over, edge to edge (Minecraft's grass block, Halo Wars 2's box art): shown full size, with no tile behind
    /// it. A glyph on a transparent background (Calculator's, Camera's) is drawn on its tile colour instead.
    pub picture: bool,
    /// Its brightest and its darkest coloured pixels (not white, black or grey), or twice its average colour when it
    /// has hardly any, for a gradient behind it (`widen` them).
    pub range: Option<([u8; 3], [u8; 3])>,
}

#[derive(Clone, Default)]
pub struct Tints {
    /// Per image: what it looks like.
    known: Arc<Mutex<HashMap<PathBuf, Look>>>,
    asked: Arc<Mutex<std::collections::HashSet<PathBuf>>>,
    /// What is kept on disk between runs, by image, its time and size and the tile colour (read when first needed).
    saved: Arc<Mutex<Option<HashMap<String, Look>>>>,
}

fn cache_file() -> PathBuf {
    crate::paths::gui_cache().join("looks.json")
}

/// An image as it is now: a changed file (a new version's) is worked out again.
fn cache_key(p: &Path, bg: Option<[u8; 3]>) -> String {
    let m = std::fs::metadata(p).ok();
    let time = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    // v2: a colourless image's range is its average (v1 had none)
    format!("v2|{}|{time}|{}|{bg:?}", p.display(), m.map(|m| m.len()).unwrap_or(0))
}

/// The image the library shows for the app (its icon): the larger tiles can be other artwork altogether.
impl Tints {
    /// A picture replaced under the same file name: worked out again the next time it's asked for.
    pub fn forget(&self, p: &std::path::Path) {
        self.known.lock().unwrap().remove(p);
        self.asked.lock().unwrap().remove(p);
    }
}

pub fn logo(a: &App) -> Option<&PathBuf> {
    [&a.icon, &a.square_image].into_iter().flatten().find(|p| p.is_file())
}

/// The artwork at the top of the sidebar: the wide tile, the splash screen, the square tile or the icon.
pub fn sidebar_art(a: &App) -> Option<&PathBuf> {
    a.wide_image.as_ref().or(a.splash_image.as_ref()).or(a.square_image.as_ref()).or(a.icon.as_ref())
}

impl Tints {
    /// Work out how these apps' logos and sidebar artwork look, in the background (each once).
    pub fn compute(&self, apps: &[App], wake: impl Fn() + Send + 'static) {
        let todo: Vec<(PathBuf, Option<[u8; 3]>)> = {
            let mut asked = self.asked.lock().unwrap();
            apps.iter()
                .flat_map(|a| [logo(a).map(|p| (p.clone(), a.background())), sidebar_art(a).filter(|p| Some(*p) != logo(a)).map(|p| (p.clone(), None))])
                .flatten()
                .filter(|(p, _)| asked.insert(p.clone()))
                .collect()
        };
        if todo.is_empty() {
            return;
        }
        // what was worked out before (Pogue's last runs), for images that haven't changed since: at once
        let mut saved = self.saved.lock().unwrap();
        if saved.is_none() {
            let _ = std::fs::remove_file(crate::paths::gui_cache().join("tints.json"));
            *saved = Some(std::fs::read(cache_file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default());
        }
        let disk = saved.as_ref().unwrap();
        let mut left = Vec::new();
        {
            let mut known = self.known.lock().unwrap();
            for (p, bg) in todo {
                match disk.get(&cache_key(&p, bg)) {
                    Some(l) => { known.insert(p, *l); }
                    None => left.push((p, bg)),
                }
            }
        }
        drop(saved);
        if left.is_empty() {
            return;
        }
        let (known, saved) = (self.known.clone(), self.saved.clone());
        std::thread::spawn(move || {
            let mut new = Vec::new();
            for (p, bg) in left {
                let l = look_of(&p, bg).unwrap_or_default();
                known.lock().unwrap().insert(p.clone(), l);
                new.push((cache_key(&p, bg), l));
            }
            wake();
            let mut saved = saved.lock().unwrap();
            let disk = saved.get_or_insert_with(HashMap::new);
            disk.extend(new);
            if let Ok(data) = serde_json::to_vec(&*disk) {
                let _ = std::fs::create_dir_all(crate::paths::gui_cache());
                let _ = crate::util::write_atomic(&cache_file(), &data);
            }
        });
    }

    /// The app's colour for the theme, once known: its logo's, else its tile colour (unless that is the theme's black or
    /// white).
    pub fn of(&self, a: &App, dark: bool) -> Option<Color32> {
        let known = {
            let known = self.known.lock().unwrap();
            // (the disk is asked only about those it isn't known of yet: this runs for each card, at each frame)
            [&a.icon, &a.square_image].into_iter().flatten().find(|p| known.contains_key(*p) || p.is_file()).and_then(|p| known.get(p).map(|l| l.tint))
        };
        let c = match known {
            Some(c) => c[dark as usize],
            None => a.background().filter(|&[r, g, b]| !excluded([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0], dark)),
        };
        c.map(|[r, g, b]| Color32::from_rgb(r, g, b))
    }

    /// How an image looks, once worked out.
    pub fn look(&self, p: &Path) -> Option<Look> {
        self.known.lock().unwrap().get(p).copied()
    }
}

/// How the image at `path` looks (see `Look`); its colours read on `bg` where it is transparent.
pub fn look_of(path: &Path, bg: Option<[u8; 3]>) -> Option<Look> {
    let img = image::open(path).ok()?.into_rgba8();
    let img = if img.width() > 96 || img.height() > 96 { image::imageops::thumbnail(&img, 96, 96) } else { img };
    let px: Vec<[u8; 4]> = img.pixels().map(|p| p.0).collect();
    Some(Look {
        tint: [pixels_color(px.iter().copied(), bg, false), pixels_color(px.iter().copied(), bg, true)],
        picture: is_picture(&px, img.width() as usize),
        range: color_range(&px),
    })
}

/// Solid edge to edge: what is opaque covers nearly the whole image, with hardly a gap in it.
fn is_picture(px: &[[u8; 4]], w: usize) -> bool {
    if w == 0 || px.is_empty() {
        return false;
    }
    let h = px.len() / w;
    let (mut x0, mut y0, mut x1, mut y1, mut n) = (w, h, 0, 0, 0usize);
    for (i, p) in px.iter().enumerate() {
        if p[3] > 200 {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            n += 1;
        }
    }
    if n == 0 {
        return false;
    }
    let bbox = (x1 - x0 + 1) * (y1 - y0 + 1);
    bbox as f32 >= px.len() as f32 * 0.95 && n as f32 >= bbox as f32 * 0.95
}

/// The brightest and the darkest of the image's coloured pixels (a tenth in from each end, so a stray pixel doesn't
/// decide), leaving out white, black and greys; None for a grey image.
fn color_range(px: &[[u8; 4]]) -> Option<([u8; 3], [u8; 3])> {
    let luma = |c: &[u8; 3]| 0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32;
    let mut coloured: Vec<[u8; 3]> = px.iter().filter(|p| p[3] > 160).map(|p| [p[0], p[1], p[2]])
        .filter(|c| {
            let (_, s, v) = hsv(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
            s > 0.2 && v > 0.12 && !(v > 0.92 && s < 0.25)
        })
        .collect();
    let opaque: Vec<[u8; 3]> = px.iter().filter(|p| p[3] > 160).map(|p| [p[0], p[1], p[2]]).collect();
    if coloured.len() < 8 || coloured.len() * 50 < opaque.len() {
        // hardly any colour (a black and white icon, as Minesweeper 3.0's): its average, which widen() spreads into a
        // lighter and a darker shade
        if opaque.is_empty() {
            return None;
        }
        let avg = (0..3).map(|i| (opaque.iter().map(|c| c[i] as u32).sum::<u32>() / opaque.len() as u32) as u8).collect::<Vec<_>>();
        let avg = [avg[0], avg[1], avg[2]];
        return Some((avg, avg));
    }
    coloured.sort_by(|a, b| luma(a).total_cmp(&luma(b)));
    let n = coloured.len();
    Some((coloured[n - 1 - n / 10], coloured[n / 10]))
}

/// Two colours pushed apart, lighter and darker, when they are too close for a gradient between them to show (a logo
/// in one colour, as Kye's green): the closer they are, the further.
pub fn widen(bright: [u8; 3], dark: [u8; 3]) -> ([u8; 3], [u8; 3]) {
    let luma = |c: [u8; 3]| 0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32;
    let apart = luma(bright) - luma(dark);
    const ENOUGH: f32 = 70.0;
    if apart >= ENOUGH {
        return (bright, dark);
    }
    let k = (ENOUGH - apart) / ENOUGH;
    let to = |c: [u8; 3], end: f32, t: f32| c.map(|x| (x as f32 + (end - x as f32) * t).round() as u8);
    (to(bright, 255.0, 0.35 * k), to(dark, 0.0, 0.5 * k))
}

fn hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 { 0.0 } else if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    (h / 6.0, if max == 0.0 { 0.0 } else { d / max }, max)
}

/// Near-black in the dark theme, near-white in the light one: never the colour picked.
fn excluded(c: [f32; 3], dark: bool) -> bool {
    let (_, s, v) = hsv(c[0], c[1], c[2]);
    if dark { v < 0.16 } else { v > 0.86 && s < 0.12 }
}

fn pixels_color(pixels: impl Iterator<Item = [u8; 4]>, bg: Option<[u8; 3]>, dark: bool) -> Option<[u8; 3]> {
    const BINS: usize = 36;
    let mut hist = [0f32; BINS];
    let mut px: Vec<([f32; 3], usize, f32)> = Vec::new();
    let (mut sum, mut total) = ([0f32; 3], 0f32);
    for [r, g, b, a] in pixels {
        let mut a = a as f32 / 255.0;
        let mut c = [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0];
        if let Some(bg) = bg {
            for i in 0..3 {
                c[i] = c[i] * a + bg[i] as f32 / 255.0 * (1.0 - a);
            }
            a = 1.0;
        }
        if a < 0.4 || excluded(c, dark) {
            continue;
        }
        for i in 0..3 {
            sum[i] += c[i] * a;
        }
        total += a;
        let (h, s, v) = hsv(c[0], c[1], c[2]);
        let w = a * (s * v).powf(1.5);
        if w > 0.01 {
            let bin = ((h * BINS as f32) as usize).min(BINS - 1);
            hist[bin] += w;
            px.push((c, bin, w));
        }
    }
    if total == 0.0 {
        return None;
    }
    let chroma: f32 = hist.iter().sum();
    // hardly any colour: the plain average, a grey
    if chroma < total * 0.04 {
        let avg = sum.map(|s| (s / total * 255.0).round() as u8);
        return Some(avg);
    }
    let around = |i: usize| hist[(i + BINS - 1) % BINS] + hist[i] + hist[(i + 1) % BINS];
    let peak = (0..BINS).max_by(|&a, &b| around(a).total_cmp(&around(b)))?;
    let near = |bin: usize| { let d = (bin as i32 - peak as i32).rem_euclid(BINS as i32); d <= 1 || d == BINS as i32 - 1 };
    let (mut c, mut w) = ([0f32; 3], 0f32);
    for (p, _, pw) in px.iter().filter(|(_, b, _)| near(*b)) {
        for i in 0..3 {
            c[i] += p[i] * pw;
        }
        w += pw;
    }
    Some(c.map(|x| (x / w * 255.0).round().clamp(0.0, 255.0) as u8))
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// A colour bright and saturated enough to show as a tint, but never glaring: logos are often near-white or near-black.
pub fn tame(c: Color32, dark: bool) -> Color32 {
    let (h, s, v) = hsv(c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0);
    let s = s.min(0.85);
    let v = if dark { v.clamp(0.45, 0.9) } else { v.clamp(0.35, 0.85) };
    let hsva = egui::ecolor::Hsva::new(h, s, v, 1.0);
    Color32::from(hsva)
}

/// A rectangle shaded from `top_left` (strongest), through `top_right`, to `bottom` along its lower edge. At `reach` of
/// the height down, `hold` of the top colours is left.
pub fn gradient(painter: &egui::Painter, rect: Rect, top_left: Color32, top_right: Color32, bottom: Color32, reach: f32, hold: f32) {
    let mut mesh = egui::Mesh::default();
    let mut v = |p: Pos2, c: Color32| mesh.colored_vertex(p, c);
    // a middle row eases the fade (a straight two-colour blend looks banded at the top)
    let mid_y = rect.top() + rect.height() * reach;
    v(rect.left_top(), top_left);
    v(rect.right_top(), top_right);
    v(Pos2::new(rect.left(), mid_y), mix(bottom, top_left, hold));
    v(Pos2::new(rect.right(), mid_y), mix(bottom, top_right, hold * 0.85));
    v(rect.left_bottom(), bottom);
    v(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    mesh.add_triangle(2, 3, 4);
    mesh.add_triangle(3, 5, 4);
    painter.add(mesh);
}

/// A rounded rectangle shaded on the slant, from `from` in its top left corner to `to` in its bottom right one.
pub fn angled(painter: &egui::Painter, rect: Rect, radius: f32, from: Color32, to: Color32) {
    let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    // the outline: each corner's quarter circle, clockwise from the top left
    let corners = [(rect.left() + r, rect.top() + r, 180.0f32), (rect.right() - r, rect.top() + r, 270.0),
                   (rect.right() - r, rect.bottom() - r, 0.0), (rect.left() + r, rect.bottom() - r, 90.0)];
    let mut outline = Vec::new();
    for (cx, cy, start) in corners {
        for i in 0..=6 {
            let a = (start + 90.0 * i as f32 / 6.0).to_radians();
            outline.push(Pos2::new(cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    let d = rect.max - rect.min;
    let at = |p: Pos2| {
        let t = ((p - rect.min).dot(d) / d.length_sq()).clamp(0.0, 1.0);
        Color32::from_rgba_premultiplied(
            (from.r() as f32 + (to.r() as f32 - from.r() as f32) * t) as u8,
            (from.g() as f32 + (to.g() as f32 - from.g() as f32) * t) as u8,
            (from.b() as f32 + (to.b() as f32 - from.b() as f32) * t) as u8, 255)
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), at(rect.center()));
    for p in &outline {
        mesh.colored_vertex(*p, at(*p));
    }
    let n = outline.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    painter.add(mesh);
}

/// Eases a shown colour toward a target over about a third of a second; true while it is still moving.
pub fn ease(shown: &mut [f32; 3], target: Color32, dt: f32) -> bool {
    let t = [target.r() as f32, target.g() as f32, target.b() as f32];
    let k = 1.0 - (-dt * 12.0).exp();
    let mut moving = false;
    for i in 0..3 {
        shown[i] += (t[i] - shown[i]) * k;
        if (t[i] - shown[i]).abs() > 0.5 {
            moving = true;
        } else {
            shown[i] = t[i];
        }
    }
    moving
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_and_glyphs() {
        // a solid square edge to edge; the same with a transparent ring round a smaller glyph
        let solid = vec![[200, 40, 40, 255]; 100];
        assert!(is_picture(&solid, 10));
        let glyph: Vec<[u8; 4]> = (0..100).map(|i| if (2..8).contains(&(i % 10)) && (2..8).contains(&(i / 10)) { [255, 255, 255, 255] } else { [0, 0, 0, 0] }).collect();
        assert!(!is_picture(&glyph, 10));
        // a ring: edge to edge but hollow
        let ring: Vec<[u8; 4]> = (0..100).map(|i| if (3..7).contains(&(i % 10)) && (3..7).contains(&(i / 10)) { [0, 0, 0, 0] } else { [9, 9, 200, 255] }).collect();
        assert!(!is_picture(&ring, 10));
    }

    #[test]
    fn colour_range_leaves_out_white_black_and_grey_unless_there_is_nothing_else() {
        let mut p = vec![[255, 255, 255, 255]; 50];
        p.extend(vec![[0, 0, 0, 255]; 50]);
        p.extend(vec![[128, 128, 128, 255]; 50]);
        assert_eq!(color_range(&p), Some(([127, 127, 127], [127, 127, 127])));
        let (b, d) = widen([127, 127, 127], [127, 127, 127]);
        assert!(b[0] > 160 && d[0] < 80, "{b:?} {d:?}");
        assert_eq!(color_range(&[[0, 0, 0, 0]; 4]), None);
        p.extend(vec![[250, 160, 40, 255]; 30]);
        p.extend(vec![[80, 20, 120, 255]; 30]);
        assert_eq!(color_range(&p), Some(([250, 160, 40], [80, 20, 120])));
        // one colour: pushed apart into a lighter and a darker green
        let (b, d) = color_range(&vec![[0, 200, 0, 255]; 40]).map(|(b, d)| widen(b, d)).unwrap();
        assert!(b[0] > 50 && b[1] > 200 && d[1] < 120 && d[0] == 0, "{b:?} {d:?}");
    }

    #[test]
    fn picks_the_main_hue() {
        // mostly red with some green and a lot of transparent
        let mut p = vec![[0, 0, 0, 0]; 100];
        p.extend(vec![[220, 30, 30, 255]; 60]);
        p.extend(vec![[30, 200, 40, 255]; 25]);
        let c = pixels_color(p.into_iter(), None, true).unwrap();
        assert!(c[0] > 180 && c[1] < 60, "{c:?}");
        // white glyph on a blue tile
        let mut p = vec![[255, 255, 255, 255]; 40];
        p.extend(vec![[0, 0, 0, 0]; 60]);
        let c = pixels_color(p.into_iter(), Some([0, 90, 200]), true).unwrap();
        assert_eq!(c, [0, 90, 200]);
        // grey stays grey
        let c = pixels_color(vec![[128, 128, 128, 255]; 10].into_iter(), None, true).unwrap();
        assert_eq!(c, [128, 128, 128]);
        // a dark blue logo mostly drawn in black: blue in the dark theme, where black is left out
        let mut p = vec![[0, 0, 0, 255]; 80];
        p.extend(vec![[20, 20, 20, 255]; 40]);
        p.extend(vec![[30, 60, 160, 255]; 10]);
        let c = pixels_color(p.clone().into_iter(), None, true).unwrap();
        assert_eq!(c, [30, 60, 160]);
        // white with a little grey: the grey in the light theme, where white is left out; all black: nothing in the dark
        let mut p = vec![[255, 255, 255, 255]; 80];
        p.extend(vec![[120, 120, 120, 255]; 10]);
        assert_eq!(pixels_color(p.into_iter(), None, false).unwrap(), [120, 120, 120]);
        assert_eq!(pixels_color(vec![[5, 5, 5, 255]; 10].into_iter(), None, true), None);
    }
}
