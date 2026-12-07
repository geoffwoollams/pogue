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

#[derive(Clone, Default)]
pub struct Tints {
    /// Per logo: its colour for the light theme, and for the dark one.
    known: Arc<Mutex<HashMap<PathBuf, [Option<[u8; 3]>; 2]>>>,
    asked: Arc<Mutex<std::collections::HashSet<PathBuf>>>,
    /// The colours kept on disk between runs, by logo, its time and size and the tile colour (read when first needed).
    saved: Arc<Mutex<Option<HashMap<String, [Option<[u8; 3]>; 2]>>>>,
}

fn cache_file() -> PathBuf {
    crate::paths::gui_cache().join("tints.json")
}

/// A logo as it is now: a changed file (a new version's) is worked out again.
fn cache_key(p: &Path, bg: Option<[u8; 3]>) -> String {
    let m = std::fs::metadata(p).ok();
    let time = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    format!("{}|{time}|{}|{bg:?}", p.display(), m.map(|m| m.len()).unwrap_or(0))
}

/// The image the library shows for the app (its icon): the larger tiles can be other artwork altogether.
fn logo(a: &App) -> Option<&PathBuf> {
    [&a.icon, &a.square_image].into_iter().flatten().find(|p| p.is_file())
}

impl Tints {
    /// Work out the colours of these apps' logos in the background (each once).
    pub fn compute(&self, apps: &[App], wake: impl Fn() + Send + 'static) {
        let todo: Vec<(PathBuf, Option<[u8; 3]>)> = {
            let mut asked = self.asked.lock().unwrap();
            apps.iter().filter_map(|a| logo(a).map(|p| (p.clone(), a.background())))
                .filter(|(p, _)| asked.insert(p.clone()))
                .collect()
        };
        if todo.is_empty() {
            return;
        }
        // the colours worked out before (Pogue's last runs), for logos that haven't changed since: at once
        let mut saved = self.saved.lock().unwrap();
        if saved.is_none() {
            *saved = Some(std::fs::read(cache_file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default());
        }
        let disk = saved.as_ref().unwrap();
        let mut left = Vec::new();
        {
            let mut known = self.known.lock().unwrap();
            for (p, bg) in todo {
                match disk.get(&cache_key(&p, bg)) {
                    Some(c) => { known.insert(p, *c); }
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
                let c = [color_of(&p, bg, false), color_of(&p, bg, true)];
                known.lock().unwrap().insert(p.clone(), c);
                new.push((cache_key(&p, bg), c));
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
        let known = logo(a).and_then(|p| self.known.lock().unwrap().get(p).copied());
        let c = match known {
            Some(c) => c[dark as usize],
            None => a.background().filter(|&[r, g, b]| !excluded([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0], dark)),
        };
        c.map(|[r, g, b]| Color32::from_rgb(r, g, b))
    }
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

/// The logo's colour for a theme (see the module's notes), composited on `bg` where it is transparent.
pub fn color_of(path: &Path, bg: Option<[u8; 3]>, dark: bool) -> Option<[u8; 3]> {
    let img = image::open(path).ok()?.into_rgba8();
    let img = if img.width() > 96 || img.height() > 96 { image::imageops::thumbnail(&img, 96, 96) } else { img };
    pixels_color(img.pixels().map(|p| p.0), bg, dark)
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
