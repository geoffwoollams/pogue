//! What arcade mode shows over a game: that the computer is locked, how long there is left, and what the owner writes.
//! Plain X11 windows that no window manager places, which lie over full-screen windows too, under XWayland as well. The
//! library's own lock screen takes over as soon as it is in front.
use eframe::egui::epaint::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{epaint, Align, Color32, FontId, Galley};
use epaint::text::Fonts;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;

enum Order {
    Show,
    Hide,
    Tell(String, Duration),
    Untell,
}

/// Every call returns at once: a thread does it.
#[derive(Clone)]
pub struct Cover(Option<Sender<Order>>);

impl Cover {
    pub fn new() -> Cover {
        let Some(x) = X::connect() else { return Cover(None) };
        let (tx, rx) = channel();
        std::thread::spawn(move || x.work(rx));
        Cover(Some(tx))
    }
    fn order(&self, o: Order) {
        if let Some(tx) = &self.0 {
            let _ = tx.send(o);
        }
    }
    pub fn show(&self) {
        self.order(Order::Show);
    }
    pub fn hide(&self) {
        self.order(Order::Hide);
    }
    pub fn tell(&self, text: String, how_long: Duration) {
        self.order(Order::Tell(text, how_long));
    }
    /// What was told doesn't matter any more.
    pub fn untell(&self) {
        self.order(Order::Untell);
    }
}

const DARK: [u8; 3] = [18, 20, 28];
const PANEL: [u8; 3] = [32, 36, 50];
const EDGE: [u8; 3] = [240, 150, 60];

/// Where a screen is: x, y, width, height.
type Place = (i16, i16, u16, u16);

struct X {
    conn: RustConnection,
    screen: Screen,
    gc: Gcontext,
    active: Atom,
    wm: Atom,
}

impl X {
    fn connect() -> Option<X> {
        let (conn, n) = x11rb::connect(None).ok()?;
        let screen = conn.setup().roots.get(n)?.clone();
        let gc = conn.generate_id().ok()?;
        conn.create_gc(gc, screen.root, &CreateGCAux::new()).ok()?;
        let atom = |n: &[u8]| Some(conn.intern_atom(false, n).ok()?.reply().ok()?.atom);
        let (active, wm) = (atom(b"_NET_ACTIVE_WINDOW")?, atom(b"_NET_SUPPORTING_WM_CHECK")?);
        Some(X { conn, screen, gc, active, wm })
    }

    fn work(self, rx: Receiver<Order>) {
        let mut locked = false;
        let mut covers: Vec<(Place, Window)> = Vec::new();
        let mut notice: Option<(Window, Instant)> = None;
        loop {
            let wait = Duration::from_millis(if locked || notice.is_some() { 150 } else { 3_600_000 });
            match rx.recv_timeout(wait) {
                Ok(Order::Show) => {
                    locked = true;
                    // (what was said to the visitor who played)
                    if let Some((w, _)) = notice.take() {
                        self.close(w);
                    }
                }
                Ok(Order::Hide) => locked = false,
                Ok(Order::Untell) => if let Some((w, _)) = notice.take() {
                    self.close(w);
                },
                Ok(Order::Tell(text, how_long)) => {
                    if let Some((w, _)) = notice.take() {
                        self.close(w);
                    }
                    notice = self.notice(&text).map(|w| (w, Instant::now() + how_long));
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            // every screen but the one with the library's own lock screen
            let library = if locked { self.library_in_front() } else { None };
            let wanted: Vec<Place> = if locked && self.has_wm() { self.screens().into_iter().filter(|s| Some(*s) != library).collect() } else { Vec::new() };
            covers.retain(|(s, w)| wanted.contains(s) || {
                self.close(*w);
                false
            });
            for s in wanted {
                if !covers.iter().any(|c| c.0 == s) {
                    covers.extend(self.cover(s).map(|w| (s, w)));
                }
            }
            if notice.is_some_and(|(_, until)| Instant::now() >= until) {
                self.close(notice.take().unwrap().0);
            }
            // a game that comes to the front meanwhile goes under them
            for w in covers.iter().map(|c| c.1).chain(notice.map(|n| n.0)) {
                let _ = self.conn.configure_window(w, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
            }
            while let Ok(Some(_)) = self.conn.poll_for_event() {}
            if self.conn.flush().is_err() {
                return;
            }
            if locked && library.is_none() && !covers.is_empty() {
                // (as a pager asks: it works from behind another program)
                crate::focus::focus_game(&crate::focus::Game { pgid: unsafe { libc::getpgrp() }, prefix: None }, &[], Duration::from_millis(100));
            }
        }
    }

    fn window_property(&self, w: Window, what: Atom, kind: impl Into<Atom>) -> Option<u32> {
        self.conn.get_property(false, w, what, kind, 0, 1).ok()?.reply().ok()?.value32()?.next()
    }

    /// Without a window manager nothing says what is in front.
    fn has_wm(&self) -> bool {
        self.window_property(self.screen.root, self.wm, AtomEnum::WINDOW).is_some()
    }

    fn active(&self) -> Option<Window> {
        self.window_property(self.screen.root, self.active, AtomEnum::WINDOW).filter(|w| *w != 0)
    }

    /// The screen the library is on, when it is the window in front.
    fn library_in_front(&self) -> Option<Place> {
        let pid = self.conn.intern_atom(false, b"_NET_WM_PID").ok()?.reply().ok()?.atom;
        let w = self.active()?;
        (self.window_property(w, pid, AtomEnum::CARDINAL) == Some(std::process::id())).then(|| self.screen_of(w))?
    }

    /// The screen the middle of a window is on.
    fn screen_of(&self, w: Window) -> Option<Place> {
        let g = self.conn.get_geometry(w).ok()?.reply().ok()?;
        let at = self.conn.translate_coordinates(w, self.screen.root, 0, 0).ok()?.reply().ok()?;
        let (x, y) = (at.dst_x as i32 + g.width as i32 / 2, at.dst_y as i32 + g.height as i32 / 2);
        on(&self.screens(), x, y)
    }

    fn close(&self, w: Window) {
        let _ = self.conn.destroy_window(w);
        let _ = self.conn.flush();
    }

    /// The screens, the main one first.
    fn screens(&self) -> Vec<Place> {
        let mut all: Vec<_> = self.conn.randr_get_monitors(self.screen.root, true).ok().and_then(|c| c.reply().ok())
            .map(|r| r.monitors.iter().map(|m| (!m.primary, (m.x, m.y, m.width, m.height))).collect()).unwrap_or_default();
        all.sort_by_key(|m| m.0);
        if all.is_empty() {
            all.push((false, (0, 0, self.screen.width_in_pixels, self.screen.height_in_pixels)));
        }
        all.into_iter().map(|m| m.1).collect()
    }

    fn open(&self, x: i16, y: i16, w: u16, h: u16, colour: [u8; 3]) -> Option<Window> {
        let id = self.conn.generate_id().ok()?;
        let pixel = u32::from_be_bytes([0, colour[0], colour[1], colour[2]]);
        self.conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, id, self.screen.root, x, y, w, h, 0, WindowClass::INPUT_OUTPUT, x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().override_redirect(1).background_pixel(pixel)).ok()?;
        Some(id)
    }

    /// A screen covered, and why.
    fn cover(&self, (sx, sy, sw, sh): Place) -> Option<Window> {
        let w = self.open(sx, sy, sw, sh, DARK)?;
        self.conn.map_window(w).ok()?;
        let p = Picture::of(t!("This computer is locked"), 30.0 * sh as f32 / 1080.0 + 8.0, sw.saturating_sub(80) as u32, DARK, 0);
        self.put(w, &p, (sw as i32 - p.w as i32) as i16 / 2, (sh as i32 - p.h as i32) as i16 / 2);
        self.conn.flush().ok()?;
        Some(w)
    }

    /// A few words at the top of the screen with the game, which clicks go through.
    fn notice(&self, text: &str) -> Option<Window> {
        let (sx, sy, sw, sh) = self.active().and_then(|w| self.screen_of(w)).or(self.screens().first().copied())?;
        let k = (sh as f32 / 1080.0).max(0.7);
        let p = Picture::of(text, 24.0 * k, (sw as u32 * 6 / 10).max(200), PANEL, (18.0 * k) as u32);
        let w = self.open(sx + (sw as i32 - p.w as i32) as i16 / 2, sy + (40.0 * k) as i16, p.w as u16, p.h as u16, PANEL)?;
        let _ = self.conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, w, 0, 0, &[]);
        self.conn.map_window(w).ok()?;
        self.put(w, &p, 0, 0);
        self.conn.flush().ok()?;
        Some(w)
    }

    fn put(&self, w: Window, p: &Picture, x: i16, y: i16) {
        // (in strips: a request has a largest size)
        let row = p.w as usize * 4;
        let rows = (200_000 / row).max(1);
        for (n, strip) in p.data.chunks(row * rows).enumerate() {
            let _ = self.conn.put_image(ImageFormat::Z_PIXMAP, w, self.gc, p.w as u16, (strip.len() / row) as u16, x, y + (n * rows) as i16, 0, self.screen.root_depth, strip);
        }
    }
}

fn on(screens: &[Place], x: i32, y: i32) -> Option<Place> {
    screens.iter().copied().find(|s| (s.0 as i32..s.0 as i32 + s.2 as i32).contains(&x) && (s.1 as i32..s.1 as i32 + s.3 as i32).contains(&y))
}

/// Words drawn in white: blue, green, red and nothing for each dot, as X11 has them.
struct Picture {
    w: u32,
    h: u32,
    data: Vec<u8>,
}

impl Picture {
    /// `most`: how wide it may be. `edge`: the room around the words, with a coloured edge; 0 for none.
    fn of(text: &str, size: f32, most: u32, back: [u8; 3], edge: u32) -> Picture {
        // (laid out as in Pogue's window, a point being a dot)
        let fonts = Fonts::new(1.0, 4096, crate::ui::plain_fonts());
        let right_to_left = epaint::text::shaping::right_to_left();
        let high = (size * 1.35).ceil();
        let words = words(&fonts, text, size, most.saturating_sub(2 * edge) as f32);
        let (w, h) = (words.rect.width().max(1.0).ceil() as u32 + 2 * edge, high as u32 * words.rows.len() as u32 + 2 * edge);
        let mut data: Vec<u8> = [back[2], back[1], back[0], 0].repeat((w * h) as usize);
        let mut dot = |x: i32, y: i32, c: [u8; 3], a: f32| {
            if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                return;
            }
            let at = (y as u32 * w + x as u32) as usize * 4;
            for (i, c) in [c[2], c[1], c[0]].into_iter().enumerate() {
                data[at + i] = (data[at + i] as f32 * (1.0 - a) + c as f32 * a).round() as u8;
            }
        };
        if edge > 0 {
            for y in 0..h as i32 {
                let across = (edge as i32 / 4).max(3);
                (0..across).for_each(|x| dot(if right_to_left { w as i32 - 1 - x } else { x }, y, EDGE, 1.0));
            }
        }
        let letters = fonts.image();
        let middle = w as f32 / 2.0;
        let top = edge as f32 + (high - size) / 2.0;
        for row in &words.rows {
            for letter in row.visuals.mesh.vertices.chunks_exact(4) {
                // (a rectangle's first corner is its left top one, its last the right bottom one)
                let (from, to) = (&letter[0], &letter[3]);
                let left = if right_to_left { middle - to.pos.x } else { middle + from.pos.x }.round() as i32;
                let y = (top + from.pos.y).round() as i32;
                let u = from.uv.x.min(to.uv.x) as usize;
                for gy in 0..(to.uv.y - from.uv.y) as usize {
                    for gx in 0..(to.uv.x - from.uv.x).abs() as usize {
                        let a = letters.pixels[(from.uv.y as usize + gy) * letters.size[0] + u + gx];
                        dot(left + gx as i32, y + gy as i32, [255; 3], a.min(1.0));
                    }
                }
            }
        }
        Picture { w, h, data }
    }
}

/// Lines no wider than `most`, each in the middle around 0, with letters `size` dots high from the highest to the lowest.
fn words(fonts: &Fonts, text: &str, size: f32, most: f32) -> std::sync::Arc<Galley> {
    let em = 100.0 / fonts.row_height(&FontId::proportional(100.0));
    let format = TextFormat { line_height: Some((size * 1.35).ceil()), ..TextFormat::simple(FontId::proportional(size * em), Color32::WHITE) };
    let mut job = LayoutJob::single_section(text.trim_end().to_string(), format);
    job.halign = Align::Center;
    job.wrap = TextWrapping { max_width: most, max_rows: 8, break_anywhere: false, overflow_character: None };
    fonts.layout_job(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_screen() {
        let two = [(0, 0, 1920, 1080), (1920, 0, 1280, 1024)];
        assert_eq!(on(&two, 960, 540), Some(two[0]));
        assert_eq!(on(&two, 1920, 5), Some(two[1]));
        assert_eq!(on(&two, 4000, 5), None);
    }

    #[test]
    fn words_in_lines() {
        let fonts = Fonts::new(1.0, 4096, crate::ui::plain_fonts());
        let long = "Please come to the desk when you are done, there is a parcel for you";
        let lines = words(&fonts, long, 20.0, 200.0);
        assert!(lines.rows.len() > 2 && lines.rect.width() <= 200.0);
        assert_eq!(lines.rows.iter().map(|r| r.text()).collect::<String>(), long);
        // a word that is too long is cut
        assert!(words(&fonts, &"w".repeat(80), 20.0, 200.0).rect.width() <= 200.0);
        assert_eq!(words(&fonts, "", 20.0, 200.0).rows.len(), 1);
        let p = Picture::of("5 minutes left", 24.0, 600, PANEL, 18);
        assert_eq!(p.data.len(), (p.w * p.h * 4) as usize);
        assert!(p.w < 600 && p.data.chunks(4).any(|d| d[0] == 255));
    }
}
