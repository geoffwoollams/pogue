//! The selected game's artwork behind the sidebar: blurred, faint, fading out toward the bottom, and
//! cross-fading from one game's to the next. The blurring is done once per image, away from the UI thread.
use crate::apps::App;
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// How long one game's artwork takes to give way to the next's.
const FADE: f64 = 0.45;
/// The width the artwork is blurred at: the GPU stretches it smoothly over the window.
const WIDTH: u32 = 192;

/// How many are kept.
const MOST: usize = 24;

/// An artwork for the light and for the dark theme: only as dark or as light as what is written on it allows.
type Both = [TextureHandle; 2];

#[derive(Default)]
pub struct Art {
    /// Blurred images from the loader threads, not yet textures (None: couldn't be read).
    done: Arc<Mutex<HashMap<PathBuf, Option<[ColorImage; 2]>>>>,
    asked: HashSet<PathBuf>,
    textures: HashMap<PathBuf, Option<Both>>,
    /// The artwork shown (or fading in), and the one it is replacing.
    cur: Option<(PathBuf, Both)>,
    prev: Option<Both>,
    /// The artwork wanted: the selected game's.
    want: Option<PathBuf>,
    since: f64,
}

/// The image the backdrop is made from: wide artwork (Steam's hero image for preference), else the splash screen.
/// Logos and icons aren't used: blurred, they're only a blot.
pub fn source(a: &App) -> Option<PathBuf> {
    let hero = a.wide_image.as_ref().and_then(|w| {
        let name = w.file_name()?.to_str()?;
        name.contains("header").then(|| w.with_file_name(name.replace("library_header", "library_hero").replace("header", "library_hero")))
    });
    let found = [hero.as_ref(), a.wide_image.as_ref(), a.splash_image.as_ref()].into_iter().flatten().find(|p| p.is_file()).cloned();
    found
}

fn blurred(path: &Path) -> Option<[ColorImage; 2]> {
    let img = image::open(path).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let small = image::imageops::resize(&img, WIDTH, ((h as f32 * WIDTH as f32 / w as f32).round() as u32).max(1),
                                        image::imageops::FilterType::Triangle);
    let soft = image::imageops::blur(&small, 4.0);
    let size = [soft.width() as usize, soft.height() as usize];
    Some([false, true].map(|dark| {
        let pixels = soft.pixels().map(|p| {
            let c = super::theme::backdrop(Color32::from_rgb(p[0], p[1], p[2]), dark);
            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), p[3])
        }).collect();
        ColorImage { size, pixels }
    }))
}

impl Art {
    /// Each frame: take in finished images, and move to the artwork of `want` (the selected game's) once it's ready.
    pub fn update(&mut self, ctx: &egui::Context, want: Option<PathBuf>, wake: impl Fn() + Send + 'static) {
        let finished: Vec<(PathBuf, Option<[ColorImage; 2]>)> = self.done.lock().unwrap().drain().collect();
        for (p, img) in finished {
            let tex = img.map(|both| both.map(|i| ctx.load_texture(format!("backdrop:{}", p.display()), i, TextureOptions::LINEAR)));
            self.textures.insert(p, tex);
        }
        if want != self.want {
            self.want = want.clone();
            // (a long walk through the library doesn't keep them all: they are quickly made again)
            if self.textures.len() >= MOST {
                self.textures.retain(|p, _| want.as_ref() == Some(p) || self.cur.as_ref().is_some_and(|c| c.0 == *p));
                self.asked.retain(|p| self.textures.contains_key(p));
            }
            if let Some(p) = want.as_ref().filter(|p| !self.textures.contains_key(*p) && self.asked.insert((*p).clone())) {
                let (p, done) = (p.clone(), self.done.clone());
                std::thread::spawn(move || {
                    let img = blurred(&p);
                    done.lock().unwrap().insert(p, img);
                    wake();
                });
            }
        }
        // switch once the wanted artwork is ready (or there is none)
        let ready = match &self.want {
            None => Some(None),
            Some(p) => self.textures.get(p).map(|t| t.clone().map(|t| (p.clone(), t))),
        };
        if let Some(next) = ready {
            if next.as_ref().map(|n| &n.0) != self.cur.as_ref().map(|c| &c.0) {
                let now = ctx.input(|i| i.time);
                // mid-fade, the one more visible now is the one that fades out
                let t = self.progress(now);
                self.prev = if t >= 0.5 { self.cur.take().map(|c| c.1) } else { self.prev.take() };
                self.cur = next;
                self.since = now;
            }
        }
        if self.progress(ctx.input(|i| i.time)) < 1.0 {
            ctx.request_repaint();
        }
    }

    fn progress(&self, now: f64) -> f32 {
        let t = ((now - self.since) / FADE).clamp(0.0, 1.0) as f32;
        t * t * (3.0 - 2.0 * t)
    }

    /// Paints the artwork over `rect` (the sidebar), clipped to the painter's.
    pub fn paint(&self, painter: &egui::Painter, rect: Rect, dark: bool, now: f64) {
        let strength = if dark { 0.5 } else { 0.45 };
        let t = self.progress(now);
        if let Some(p) = &self.prev {
            paint_one(painter, rect, &p[dark as usize], strength * (1.0 - t));
        }
        if let Some((_, c)) = &self.cur {
            paint_one(painter, rect, &c[dark as usize], strength * t);
        }
    }
}

/// One image filling `rect` (cropped to keep its shape, its top kept), at `alpha` at the top and fading to nothing near
/// the bottom.
fn paint_one(painter: &egui::Painter, rect: Rect, tex: &TextureHandle, alpha: f32) {
    if alpha <= 0.004 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let [w, h] = tex.size();
    let (ia, ra) = (w as f32 / h as f32, rect.width() / rect.height());
    // the part of the image that covers the rectangle
    let (u0, u1, v0, v1) = if ia > ra {
        let k = ra / ia;
        ((1.0 - k) / 2.0, (1.0 + k) / 2.0, 0.0, 1.0)
    } else {
        let k = ia / ra;
        (0.0, 1.0, (1.0 - k) * 0.25, (1.0 - k) * 0.25 + k)
    };
    let mut mesh = egui::Mesh::with_texture(tex.id());
    // three rows: full at the top, under half by 60% of the way down, nothing at the bottom
    for (f, a) in [(0.0, alpha), (0.6, alpha * 0.4), (1.0, 0.0)] {
        let y = rect.top() + rect.height() * f;
        let v = v0 + (v1 - v0) * f;
        let c = Color32::WHITE.gamma_multiply(a);
        mesh.vertices.push(egui::epaint::Vertex { pos: Pos2::new(rect.left(), y), uv: Pos2::new(u0, v), color: c });
        mesh.vertices.push(egui::epaint::Vertex { pos: Pos2::new(rect.right(), y), uv: Pos2::new(u1, v), color: c });
    }
    for i in [0u32, 2] {
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 3, i + 2);
    }
    painter.add(mesh);
}
