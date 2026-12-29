//! Up to four console games sharing one screen, or spread over several (`pogue --share-screens SPEC`).
//!
//! Each screen in use gets one full-screen X11 window (under XWayland too: Wayland lets no program place its windows).
//! In it every instance has a black slot of its own, which its runner is told of (POGUE_WINDOW_PARENT) and makes its
//! window a child of. This process is the slots' window manager: it maps the runner's window, keeps it as large as its
//! slot, and lays the slots out anew when an instance ends or a screen changes. A runner keeps its slot throughout.
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// The most instances there are layouts for.
pub const MOST: usize = 4;

/// What to start and where, as JSON.
#[derive(Deserialize, Debug, Clone)]
pub struct Spec {
    pub instances: Vec<Instance>,
    /// Spread them evenly over the screens; else all share one.
    #[serde(default)]
    pub spread: bool,
    /// The screen (its name, as "DP-1") that is filled first, or shared. Unknown or missing: the primary one.
    #[serde(default)]
    pub screen: Option<String>,
    /// Without a known name: the screen this point of the X11 desktop is on.
    #[serde(default)]
    pub at: Option<(i32, i32)>,
    /// Only these screens; empty: every one.
    #[serde(default)]
    pub screens: Vec<String>,
    /// The windows' title.
    #[serde(default)]
    pub title: String,
    /// The seconds the instances have to end when they are asked to, before they are killed.
    #[serde(default = "default_wait")]
    pub wait: u64,
}

fn default_wait() -> u64 {
    20
}

#[derive(Deserialize, Debug, Clone, Default)]
pub struct Instance {
    /// The program and its arguments.
    pub command: Vec<String>,
    /// Added to the environment; null takes a variable out.
    #[serde(default)]
    pub env: BTreeMap<String, Option<String>>,
    #[serde(default)]
    pub dir: Option<PathBuf>,
    /// Files its output is added to, which may be one and the same; without them, where this process's goes.
    #[serde(default)]
    pub stdout: Option<PathBuf>,
    #[serde(default)]
    pub stderr: Option<PathBuf>,
    /// Its player has the keyboard and mouse. At most one instance's.
    #[serde(default)]
    pub keyboard: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    fn holds(&self, (x, y): (i32, i32)) -> bool {
        (self.x..self.x + self.w as i32).contains(&x) && (self.y..self.y + self.h as i32).contains(&y)
    }

    /// The same but for a few pixels: with fractional scaling window managers round places and sizes.
    fn about(&self, other: &Rect) -> bool {
        let near = |a: i32, b: i32| (a - b).abs() <= 4;
        near(self.x, other.x) && near(self.y, other.y) && near(self.w as i32, other.w as i32) && near(self.h as i32, other.h as i32)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub name: String,
    pub rect: Rect,
}

/// The parts of a screen of `w` x `h` for `n` instances.
pub fn layout(n: usize, w: u32, h: u32) -> Vec<Rect> {
    let (left, top) = (w / 2, h / 2);
    let (right, below) = (w - left, h - top);
    let quarter = |x: u32, y: u32, w: u32, h: u32| Rect { x: x as i32, y: y as i32, w: w.max(1), h: h.max(1) };
    match n {
        0 => vec![],
        1 => vec![quarter(0, 0, w, h)],
        2 => vec![quarter(0, 0, left, h), quarter(left, 0, right, h)],
        3 => vec![quarter(0, 0, left, top), quarter(left, 0, right, top), quarter((w - left) / 2, top, left, below)],
        _ => vec![quarter(0, 0, left, top), quarter(left, 0, right, top), quarter(0, top, left, below), quarter(left, top, right, below)],
    }
}

/// How many of `n` instances each of `screens` screens gets: as even as possible, the first ones one more.
pub fn spread(n: usize, screens: usize) -> Vec<usize> {
    (0..screens).map(|i| n / screens + usize::from(i < n % screens)).collect()
}

/// The screens in the order they are filled: `first`, then from left to right.
fn in_order(mut screens: Vec<Screen>, first: Option<&str>, only: &[String]) -> Vec<Screen> {
    if screens.iter().any(|s| only.contains(&s.name)) {
        screens.retain(|s| only.contains(&s.name));
    }
    screens.sort_by_key(|s| (Some(s.name.as_str()) != first, s.rect.x, s.rect.y));
    screens
}

/// The screen each instance is on: its own, or, while that is gone, the one with the fewest instances.
fn places(homes: &[Option<&str>], screens: &[Screen]) -> Vec<Option<String>> {
    let mut on: Vec<Option<String>> = homes.iter()
        .map(|h| h.filter(|h| screens.iter().any(|s| s.name == *h)).map(str::to_string)).collect();
    for i in 0..homes.len() {
        if homes[i].is_some() && on[i].is_none() {
            on[i] = screens.iter().min_by_key(|s| on.iter().flatten().filter(|n| **n == s.name).count()).map(|s| s.name.clone());
        }
    }
    on
}

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        WM_PROTOCOLS, WM_DELETE_WINDOW, UTF8_STRING, _NET_WM_NAME, _NET_WM_PID, _NET_WM_STATE, _NET_WM_STATE_FULLSCREEN,
        _NET_WM_BYPASS_COMPOSITOR, _NET_ACTIVE_WINDOW, _NET_SUPPORTING_WM_CHECK, _MOTIF_WM_HINTS, WM_CLIENT_LEADER,
    }
}

/// An instance: its process, and its slot with the windows its runner put in it.
struct Running {
    child: Child,
    slot: Window,
    /// The screen it was started on, and the one it is on now.
    home: String,
    on: String,
    keyboard: bool,
    windows: Vec<Window>,
    rect: Rect,
}

/// A screen's full-screen window.
struct Cover {
    screen: Screen,
    window: Window,
    /// Its size as the window manager made it.
    size: (u32, u32),
    /// How often it was found in another place than the screen's.
    astray: u32,
    /// It was there once by itself, and so is black. A desktop that puts the picture together shows what is behind a
    /// window in which nothing was drawn yet, and a cover quite under a game that stands still is such a window.
    shown: bool,
}

struct Share {
    conn: RustConnection,
    root: Window,
    atoms: Atoms,
    spec: Spec,
    no_cursor: Cursor,
    /// Never shown: what makes the covers windows of one program.
    leader: Window,
    /// The window that was in use before, which gets the keyboard's focus back at the end.
    before: Option<Window>,
    covers: Vec<Cover>,
    running: BTreeMap<usize, Running>,
    ended_badly: bool,
    /// The keyboard's focus is in one of our windows; when it left them; until when it is asked back.
    ours: bool,
    lost: Option<Instant>,
    win_back: Option<Instant>,
    /// When to look at the screens, at the covers' places and at the keyboard's focus again, and to kill what is left.
    look_at_screens: Option<Instant>,
    look_at_covers: Option<Instant>,
    look_at_focus: Option<Instant>,
    kill_at: Option<Instant>,
}

type Fail = Box<dyn std::error::Error>;

/// Run what `spec` (a file, or - for stdin) says until the last instance has ended. 0: all ended well, 1: one didn't, 2:
/// nothing could be started. Each start and end is told on stdout, one line of JSON.
pub fn main(spec: &str) -> i32 {
    match read(spec).and_then(run) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("share-screens: {e}"); // not translated: a log
            2
        }
    }
}

fn read(spec: &str) -> Result<Spec, Fail> {
    let mut text = String::new();
    if spec == "-" {
        std::io::stdin().read_to_string(&mut text)?;
    } else {
        text = std::fs::read_to_string(spec)?;
    }
    let spec: Spec = serde_json::from_str(&text)?;
    if spec.instances.is_empty() || spec.instances.len() > MOST {
        return Err(format!("{} instances, 1 to {MOST} can share screens", spec.instances.len()).into()); // not translated: a log
    }
    if spec.instances.iter().any(|i| i.command.is_empty()) {
        return Err("an instance without a command".into());
    }
    if spec.instances.iter().filter(|i| i.keyboard).count() > 1 {
        return Err("two instances with the keyboard".into());
    }
    Ok(spec)
}

fn run(spec: Spec) -> Result<i32, Fail> {
    let signals = Signals::new()?;
    let mut share = Share::new(spec)?;
    share.start()?;
    if let Err(e) = share.serve(&signals) {
        // without its display nothing can be shown any more: what runs is ended, which writes its saves
        eprintln!("share-screens: {e}"); // not translated: a log
        share.ended_badly = true;
        share.stop();
        while !share.running.is_empty() {
            if share.kill_at.is_some_and(|t| t <= Instant::now()) {
                share.kill();
            }
            share.reap();
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    Ok(i32::from(share.ended_badly))
}

/// The signals this process waits for, as a file to poll. Instances get none of it (`command`).
struct Signals(OwnedFd);

impl Signals {
    fn new() -> std::io::Result<Signals> {
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for signal in [libc::SIGCHLD, libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                libc::sigaddset(&mut set, signal);
            }
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            let fd = libc::signalfd(-1, &set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK);
            if fd < 0 { Err(std::io::Error::last_os_error()) } else { Ok(Signals(OwnedFd::from_raw_fd(fd))) }
        }
    }

    /// Wait until `x` can be read, a signal came or it is `until`; the signals.
    fn wait(&self, x: RawFd, until: Option<Instant>) -> std::io::Result<Vec<i32>> {
        let mut fds = [x, self.0.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        let time = until.map_or(-1, |t| t.saturating_duration_since(Instant::now()).as_millis() as i32 + 1);
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, time) } < 0 {
            let e = std::io::Error::last_os_error();
            return if e.kind() == std::io::ErrorKind::Interrupted { Ok(vec![]) } else { Err(e) };
        }
        let mut came = vec![];
        let size = std::mem::size_of::<libc::signalfd_siginfo>();
        loop {
            let mut info: libc::signalfd_siginfo = unsafe { std::mem::zeroed() };
            if unsafe { libc::read(self.0.as_raw_fd(), (&raw mut info).cast(), size) } != size as isize {
                return Ok(came);
            }
            came.push(info.ssi_signo as i32);
        }
    }
}

impl Share {
    /// Until the last instance has ended.
    fn serve(&mut self, signals: &Signals) -> Result<(), Fail> {
        while !self.running.is_empty() {
            let mut next = self.timers();
            self.conn.flush()?;
            // poll doesn't know of events that were read already, along with an answer the timers waited for: they come
            // before it, and nothing is asked between the last look for one and the wait
            while let Some(event) = self.conn.poll_for_event()? {
                self.event(event);
                // what that sent goes out, and what it put off is counted, on another round
                next = Some(Instant::now());
            }
            for signal in signals.wait(self.conn.stream().as_raw_fd(), next)? {
                match signal {
                    libc::SIGCHLD => self.reap(),
                    _ => self.stop(),
                }
            }
        }
        Ok(())
    }

    fn new(spec: Spec) -> Result<Share, Fail> {
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots[screen].root;
        let atoms = Atoms::new(&conn)?.reply()?;
        conn.randr_query_version(1, 5)?.reply()?;
        conn.shape_query_version()?.reply()?;
        conn.randr_select_input(root, randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::CRTC_CHANGE | randr::NotifyMask::OUTPUT_CHANGE)?;
        conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY))?;
        let (dot, no_cursor) = (conn.generate_id()?, conn.generate_id()?);
        conn.create_pixmap(1, dot, root, 1, 1)?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, dot, &CreateGCAux::new().foreground(0))?;
        conn.poly_fill_rectangle(dot, gc, &[Rectangle { x: 0, y: 0, width: 1, height: 1 }])?;
        conn.create_cursor(no_cursor, dot, dot, 0, 0, 0, 0, 0, 0, 0, 0)?;
        conn.free_gc(gc)?;
        conn.free_pixmap(dot)?;
        let leader = conn.generate_id()?;
        conn.create_window(0, leader, root, -1, -1, 1, 1, 0, WindowClass::INPUT_ONLY, x11rb::COPY_FROM_PARENT, &CreateWindowAux::new())?;
        conn.change_property32(PropMode::REPLACE, leader, atoms.WM_CLIENT_LEADER, AtomEnum::WINDOW, &[leader])?;
        let before = conn.get_property(false, root, atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW, 0, 1)?.reply()?;
        let before = before.value32().and_then(|mut v| v.next()).filter(|&w| w > 1);
        Ok(Share {
            conn, root, atoms, spec, no_cursor, leader, before, covers: vec![], running: BTreeMap::new(), ended_badly: false, ours: false, lost: None, win_back: None,
            look_at_screens: None, look_at_covers: None, look_at_focus: None, kill_at: None,
        })
    }

    /// The screens there are, the primary one first. A mirrored one counts once.
    fn screens(&self) -> Result<Vec<Screen>, Fail> {
        let mut monitors = self.conn.randr_get_monitors(self.root, true)?.reply()?.monitors;
        monitors.retain(|m| m.width > 0 && m.height > 0);
        monitors.sort_by_key(|m| !m.primary);
        let mut screens: Vec<Screen> = vec![];
        for m in monitors {
            let rect = Rect { x: m.x.into(), y: m.y.into(), w: m.width.into(), h: m.height.into() };
            if screens.iter().any(|s| s.rect == rect) {
                continue;
            }
            let name = self.conn.get_atom_name(m.name)?.reply()?.name;
            screens.push(Screen { name: String::from_utf8_lossy(&name).into_owned(), rect });
        }
        Ok(screens)
    }

    fn start(&mut self) -> Result<(), Fail> {
        let screens = self.screens()?;
        let first = self.spec.screen.clone().filter(|n| screens.iter().any(|s| s.name == *n))
            .or_else(|| screens.iter().find(|s| self.spec.at.is_some_and(|at| s.rect.holds(at))).map(|s| s.name.clone()))
            .or_else(|| screens.first().map(|s| s.name.clone()));
        let screens = in_order(screens, first.as_deref(), &self.spec.screens);
        if screens.is_empty() {
            return Err("no screen".into());
        }
        let count = self.spec.instances.len();
        let shares = if self.spec.spread { spread(count, screens.len()) } else { vec![count] };
        let homes: Vec<String> = shares.iter().zip(&screens).flat_map(|(&n, s)| vec![s.name.clone(); n]).collect();
        for screen in screens.iter().filter(|s| homes.contains(&s.name)) {
            self.cover(screen.clone())?;
        }
        for (i, home) in homes.into_iter().enumerate() {
            let instance = self.spec.instances[i].clone();
            let window = self.covers.iter().find(|c| c.screen.name == home).unwrap().window;
            let slot = self.slot(window, instance.keyboard)?;
            // the slot has to be there before a program is told of it
            self.conn.sync()?;
            match command(&instance, slot).and_then(|mut c| c.spawn()) {
                Ok(child) => {
                    say(serde_json::json!({ "started": i, "pid": child.id() }));
                    self.running.insert(i, Running {
                        child, slot, on: home.clone(), home, keyboard: instance.keyboard, windows: vec![], rect: Rect::default(),
                    });
                }
                Err(e) => {
                    self.ended_badly = true;
                    self.conn.destroy_window(slot)?;
                    eprintln!("share-screens: {}: {e}", instance.command[0]); // not translated: a log
                    tell(i, None);
                }
            }
        }
        self.drop_empty_covers();
        self.lay_out();
        Ok(())
    }

    /// A full-screen window on `screen`.
    fn cover(&mut self, screen: Screen) -> Result<(), Fail> {
        let (c, a, r) = (&self.conn, &self.atoms, screen.rect);
        let window = c.generate_id()?;
        let events = EventMask::STRUCTURE_NOTIFY | EventMask::FOCUS_CHANGE;
        c.create_window(x11rb::COPY_DEPTH_FROM_PARENT, window, self.root, r.x as i16, r.y as i16, r.w as u16, r.h as u16, 0,
            WindowClass::INPUT_OUTPUT, x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().background_pixel(c.setup().roots[0].black_pixel).cursor(self.no_cursor).event_mask(events))?;
        c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_CLASS, AtomEnum::STRING, format!("{0}\0{0}\0", crate::paths::ID).as_bytes())?;
        c.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, a.UTF8_STRING, self.spec.title.as_bytes())?;
        c.change_property8(PropMode::REPLACE, window, a._NET_WM_NAME, a.UTF8_STRING, self.spec.title.as_bytes())?;
        c.change_property32(PropMode::REPLACE, window, a.WM_PROTOCOLS, AtomEnum::ATOM, &[a.WM_DELETE_WINDOW])?;
        c.change_property32(PropMode::REPLACE, window, a._NET_WM_PID, AtomEnum::CARDINAL, &[std::process::id()])?;
        c.change_property32(PropMode::REPLACE, window, a._NET_WM_BYPASS_COMPOSITOR, AtomEnum::CARDINAL, &[1])?;
        // no border should it ever leave full screen
        c.change_property32(PropMode::REPLACE, window, a._MOTIF_WM_HINTS, a._MOTIF_WM_HINTS, &[2, 0, 0, 0, 0])?;
        c.change_property32(PropMode::REPLACE, window, a.WM_CLIENT_LEADER, AtomEnum::WINDOW, &[self.leader])?;
        // it takes the focus, and its group is the leader's
        c.change_property32(PropMode::REPLACE, window, AtomEnum::WM_HINTS, AtomEnum::WM_HINTS, &[1 | 64, 1, 0, 0, 0, 0, 0, 0, self.leader])?;
        // the place is the user's wish (USPosition, USSize): the window manager makes it full screen where it is
        let mut hints = [0u32; 18];
        hints[..5].copy_from_slice(&[3, r.x as u32, r.y as u32, r.w, r.h]);
        c.change_property32(PropMode::REPLACE, window, AtomEnum::WM_NORMAL_HINTS, AtomEnum::WM_SIZE_HINTS, &hints)?;
        c.change_property32(PropMode::REPLACE, window, a._NET_WM_STATE, AtomEnum::ATOM, &[a._NET_WM_STATE_FULLSCREEN])?;
        c.map_window(window)?;
        self.covers.push(Cover { size: (r.w, r.h), screen, window, astray: 0, shown: false });
        self.look_at_covers = soon(500);
        Ok(())
    }

    /// An instance's part of a screen, black until its runner's window is there.
    fn slot(&self, cover: Window, keyboard: bool) -> Result<Window, Fail> {
        let slot = self.conn.generate_id()?;
        self.conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, slot, cover, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().background_pixel(self.conn.setup().roots[0].black_pixel)
                .event_mask(EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY))?;
        if !keyboard {
            // the mouse goes through it to the cover, where it is hidden
            self.conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, slot, 0, 0, &[])?;
        }
        Ok(slot)
    }

    /// Give every instance its part of its screen.
    fn lay_out(&mut self) {
        for cover in &self.covers {
            let mut here: Vec<&mut Running> = self.running.values_mut().filter(|r| r.on == cover.screen.name).collect();
            let parts = layout(here.len(), cover.size.0, cover.size.1);
            for (r, part) in here.iter_mut().zip(parts) {
                if r.rect == part {
                    continue;
                }
                r.rect = part;
                let place = ConfigureWindowAux::new().x(part.x).y(part.y).width(part.w).height(part.h);
                let _ = self.conn.configure_window(r.slot, &place);
                for &w in &r.windows {
                    let _ = self.conn.configure_window(w, &filling(part));
                }
                if cover.shown {
                    let _ = self.conn.map_window(r.slot);
                }
            }
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::ClientMessage(e) if e.data.as_data32()[0] == self.atoms.WM_DELETE_WINDOW => self.stop(),
            Event::ConfigureNotify(e) if e.window == self.root => self.look_at_screens = soon(300),
            Event::ConfigureNotify(e) => {
                let size = (e.width.into(), e.height.into());
                if let Some(c) = self.covers.iter_mut().find(|c| c.window == e.window) {
                    // it may only have been moved: to another screen, as its own went
                    self.look_at_covers = soon(500);
                    if c.size != size {
                        c.size = size;
                        self.lay_out();
                    }
                }
            }
            // a runner's window in its slot: shown, moved or resized only as the slot has it
            Event::MapRequest(e) => {
                let Some(r) = self.running.values_mut().find(|r| r.slot == e.parent) else { return };
                if !r.windows.contains(&e.window) {
                    r.windows.push(e.window);
                    // should this process be killed, the window is the desktop's again instead of destroyed with the slot
                    let _ = self.conn.change_save_set(SetMode::INSERT, e.window);
                    let _ = self.conn.change_window_attributes(e.window, &ChangeWindowAttributesAux::new().event_mask(EventMask::FOCUS_CHANGE));
                }
                let _ = self.conn.configure_window(e.window, &filling(r.rect));
                let _ = self.conn.map_window(e.window);
                self.focus();
            }
            Event::ConfigureRequest(e) => {
                let Some(r) = self.running.values().find(|r| r.slot == e.parent) else { return };
                let _ = self.conn.configure_window(e.window, &filling(r.rect));
                let screen = self.covers.iter().find(|c| c.screen.name == r.on).map_or(Rect::default(), |c| c.screen.rect);
                // its size stays what it was, which no event tells it: a made one does, with its place on the desktop
                let told = ConfigureNotifyEvent {
                    response_type: CONFIGURE_NOTIFY_EVENT, sequence: 0, event: e.window, window: e.window, above_sibling: x11rb::NONE,
                    x: (screen.x + r.rect.x) as i16, y: (screen.y + r.rect.y) as i16, width: r.rect.w as u16, height: r.rect.h as u16, border_width: 0, override_redirect: false,
                };
                let _ = self.conn.send_event(false, e.window, EventMask::STRUCTURE_NOTIFY, told);
            }
            Event::DestroyNotify(DestroyNotifyEvent { window, .. }) | Event::ReparentNotify(ReparentNotifyEvent { window, .. }) => {
                if let Some(r) = self.running.values_mut().find(|r| r.windows.contains(&window)) {
                    if !matches!(event, Event::ReparentNotify(e) if e.parent == r.slot) {
                        r.windows.retain(|&w| w != window);
                    }
                }
            }
            Event::MapNotify(e) if self.covers.iter().any(|c| c.window == e.window && !c.shown) => {
                for c in self.covers.iter_mut().filter(|c| c.window == e.window) {
                    c.shown = true;
                    for r in self.running.values().filter(|r| r.on == c.screen.name) {
                        let _ = self.conn.map_window(r.slot);
                    }
                }
                self.focus();
            }
            Event::MapNotify(_) | Event::FocusIn(_) | Event::FocusOut(_) => self.focus(),
            Event::RandrNotify(_) | Event::RandrScreenChangeNotify(_) => self.look_at_screens = soon(300),
            _ => {}
        }
    }

    /// Do what is due; when the next is.
    fn timers(&mut self) -> Option<Instant> {
        let due = |t: &mut Option<Instant>| t.take_if(|t| *t <= Instant::now()).is_some();
        if due(&mut self.look_at_screens) {
            if let Err(e) = self.screens_changed() {
                eprintln!("share-screens: {e}"); // not translated: a log
            }
        }
        if due(&mut self.look_at_covers) {
            self.put_back_covers();
        }
        if due(&mut self.look_at_focus) {
            self.insist_on_focus();
        }
        if due(&mut self.kill_at) {
            self.kill();
        }
        let _ = self.conn.flush();
        [self.look_at_screens, self.look_at_covers, self.look_at_focus, self.kill_at].into_iter().flatten().min()
    }

    /// A screen was plugged in or out, or has another size. While an instance's is gone it is on another one.
    fn screens_changed(&mut self) -> Result<(), Fail> {
        let screens = self.screens()?;
        if screens.is_empty() {
            return Ok(()); // all asleep: they come back
        }
        // the desktop may take the focus as it makes its own windows anew
        if self.ours || self.lost.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            self.win_back = soon(3000);
        }
        self.look_at_covers = soon(500);
        for c in &mut self.covers {
            c.astray = 0;
        }
        let homes: Vec<Option<&str>> = self.running.values().map(|r| Some(r.home.as_str())).collect();
        let on = places(&homes, &screens);
        for screen in screens.iter().filter(|s| on.iter().flatten().any(|n| *n == s.name)) {
            match self.covers.iter_mut().find(|c| c.screen.name == screen.name) {
                Some(c) => {
                    if c.screen != *screen {
                        c.screen = screen.clone();
                        self.look_at_covers = soon(0);
                    }
                }
                None => self.cover(screen.clone())?,
            }
        }
        for (r, on) in self.running.values_mut().zip(on) {
            let Some(on) = on.filter(|on| *on != r.on) else { continue };
            let Some(cover) = self.covers.iter().find(|c| c.screen.name == on) else { continue };
            if !cover.shown {
                self.conn.unmap_window(r.slot)?;
            }
            self.conn.reparent_window(r.slot, cover.window, 0, 0)?;
            r.on = on;
            r.rect = Rect::default();
        }
        self.drop_empty_covers();
        self.lay_out();
        self.focus();
        Ok(())
    }

    /// A screen without instances is the desktop's again.
    fn drop_empty_covers(&mut self) {
        let (conn, running) = (&self.conn, &self.running);
        self.covers.retain(|c| {
            let used = running.values().any(|r| r.on == c.screen.name);
            if !used {
                let _ = conn.destroy_window(c.window);
            }
            used
        });
    }

    fn managed(&self) -> bool {
        self.conn.get_property(false, self.root, self.atoms._NET_SUPPORTING_WM_CHECK, AtomEnum::WINDOW, 0, 1).ok()
            .and_then(|c| c.reply().ok()).is_some_and(|r| r.value_len == 1)
    }

    fn full_screen(&self, window: Window) -> bool {
        self.conn.get_property(false, window, self.atoms._NET_WM_STATE, AtomEnum::ATOM, 0, 64).ok().and_then(|c| c.reply().ok())
            .is_some_and(|r| r.value32().is_some_and(|mut v| v.any(|a| a == self.atoms._NET_WM_STATE_FULLSCREEN)))
    }

    /// Covers that aren't where their screen is, or not full screen: a window manager may have put them on another one.
    fn put_back_covers(&mut self) {
        let managed = self.managed();
        let full: Vec<bool> = self.covers.iter().map(|c| !managed || self.full_screen(c.window)).collect();
        for (c, full) in self.covers.iter_mut().zip(full) {
            let want = c.screen.rect;
            let at = self.conn.translate_coordinates(c.window, self.root, 0, 0).ok().and_then(|r| r.reply().ok());
            let Some(at) = at else { continue };
            if want.about(&Rect { x: at.dst_x.into(), y: at.dst_y.into(), w: c.size.0, h: c.size.1 }) && full || c.astray >= 3 {
                continue;
            }
            c.astray += 1;
            self.look_at_covers = soon(700);
            let place = ConfigureWindowAux::new().x(want.x).y(want.y).width(want.w).height(want.h);
            // a full-screen window isn't moved, so it isn't one for a moment
            for on in [0, 1] {
                if managed {
                    let state = ClientMessageEvent::new(32, c.window, self.atoms._NET_WM_STATE, [on, self.atoms._NET_WM_STATE_FULLSCREEN, 0, 2, 0]);
                    let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, state);
                }
                if on == 0 {
                    let _ = self.conn.configure_window(c.window, &place);
                }
            }
        }
    }

    /// Where the keyboard goes: the keyboard player's instance, or nowhere (a cover). And the cover it is in.
    fn focus_target(&self) -> Option<(Window, Window)> {
        let player = self.running.values().find(|r| r.keyboard);
        let cover = self.covers.iter().find(|c| player.is_some_and(|r| r.on == c.screen.name)).or(self.covers.first())?.window;
        Some((player.and_then(|r| r.windows.last().copied()).unwrap_or(cover), cover))
    }

    fn focused(&self) -> Option<Window> {
        Some(self.conn.get_input_focus().ok()?.reply().ok()?.focus)
    }

    fn is_ours(&self, window: Window) -> bool {
        self.covers.iter().any(|c| c.window == window) || self.running.values().any(|r| r.slot == window || r.windows.contains(&window))
    }

    /// The keyboard is in one of our windows: put it in the right one. Another program's is left alone, but for a moment
    /// after a change of ours or of the screens.
    fn focus(&mut self) {
        let (Some((target, cover)), Some(now)) = (self.focus_target(), self.focused()) else { return };
        let (managed, before) = (self.managed(), self.ours);
        self.ours = self.is_ours(now);
        if !self.ours {
            if before {
                self.lost = Some(Instant::now());
            }
            if !managed && now <= 1 {
                // without a window manager nobody else gives it
                let _ = self.conn.set_input_focus(InputFocus::PARENT, target, x11rb::CURRENT_TIME);
            } else if managed && self.win_back.is_some_and(|t| t > Instant::now()) {
                self.ask_for_focus(cover);
            }
            return;
        }
        if !before && managed {
            // one was chosen, by Alt+Tab for example: the others come to the front with it
            for c in self.covers.iter().filter(|c| c.window != cover) {
                let _ = self.conn.configure_window(c.window, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
            }
        }
        if now == target {
            return;
        }
        if managed && now != cover && self.covers.iter().any(|c| c.window == now) {
            // another screen's window was clicked: the window manager is asked, and if that doesn't help it is taken
            self.ask_for_focus(cover);
        } else {
            let _ = self.conn.set_input_focus(InputFocus::PARENT, target, x11rb::CURRENT_TIME);
        }
    }

    fn ask_for_focus(&mut self, window: Window) {
        let ask = ClientMessageEvent::new(32, window, self.atoms._NET_ACTIVE_WINDOW, [2u32, 0, 0, 0, 0]);
        let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ask);
        self.look_at_focus = self.look_at_focus.or(soon(300));
    }

    fn insist_on_focus(&mut self) {
        let (Some((target, _)), Some(now)) = (self.focus_target(), self.focused()) else { return };
        if now != target && self.covers.iter().any(|c| c.window == now) {
            let _ = self.conn.set_input_focus(InputFocus::PARENT, target, x11rb::CURRENT_TIME);
        } else if !self.is_ours(now) {
            self.focus();
        }
    }

    /// Instances that have ended: the others of their screen get their place.
    fn reap(&mut self) {
        let over: Vec<(usize, ExitStatus)> = self.running.iter_mut()
            .filter_map(|(&i, r)| Some((i, r.child.try_wait().ok().flatten()?))).collect();
        if over.is_empty() {
            return;
        }
        // asked, as word of it may still be on its way; an instance's window leaves the focus to the slot it was in
        self.ours |= self.focused().is_some_and(|w| self.is_ours(w));
        if self.ours {
            self.win_back = soon(2000);
        }
        for (i, status) in over {
            let r = self.running.remove(&i).unwrap();
            self.ended_badly |= !status.success();
            let _ = self.conn.destroy_window(r.slot);
            tell(i, Some(status));
        }
        if self.running.is_empty() && (self.ours || self.win_back.is_some_and(|t| t > Instant::now())) {
            // left to itself, a window manager may choose none: KWin looks only on the screen the last one was on
            if let Some(before) = self.before {
                self.ask_for_focus(before);
            }
        }
        self.lay_out();
        self.drop_empty_covers();
        self.focus();
        let _ = self.conn.flush();
    }

    fn kill(&mut self) {
        for r in self.running.values_mut() {
            let _ = r.child.kill();
        }
    }

    /// Ask every instance to end, which writes its saves.
    fn stop(&mut self) {
        if self.kill_at.is_none() {
            self.kill_at = Some(Instant::now() + Duration::from_secs(self.spec.wait));
            for r in self.running.values() {
                unsafe { libc::kill(r.child.id() as i32, libc::SIGTERM) };
            }
        }
    }
}

fn soon(ms: u64) -> Option<Instant> {
    Some(Instant::now() + Duration::from_millis(ms))
}

fn filling(part: Rect) -> ConfigureWindowAux {
    ConfigureWindowAux::new().x(0).y(0).width(part.w).height(part.h).border_width(0)
}

fn tell(instance: usize, status: Option<ExitStatus>) {
    say(serde_json::json!({ "instance": instance, "code": status.and_then(|s| s.code()), "signal": status.and_then(|s| s.signal()) }));
}

fn say(line: serde_json::Value) {
    let _ = writeln!(std::io::stdout(), "{line}");
}

fn command(instance: &Instance, slot: Window) -> std::io::Result<Command> {
    let mut c = Command::new(&instance.command[0]);
    c.args(&instance.command[1..]).stdin(Stdio::null());
    c.env("POGUE_WINDOW_PARENT", slot.to_string()).env("SDL_VIDEO_DRIVER", "x11");
    // controllers are heard though the window hasn't the focus, and showing it doesn't take that
    c.env("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1").env("SDL_WINDOW_ACTIVATE_WHEN_SHOWN", "0");
    // gamescope's own way of showing Vulkan pictures doesn't hold a window within another back to the display's rate
    c.env("DISABLE_GAMESCOPE_WSI", "1");
    for (name, value) in &instance.env {
        match value {
            Some(v) => c.env(name, v),
            None => c.env_remove(name),
        };
    }
    if let Some(dir) = &instance.dir {
        c.current_dir(dir);
    }
    let file = |path: &Path| std::fs::File::options().append(true).create(true).open(path);
    let out = instance.stdout.as_deref().map(file).transpose()?;
    let err = match &instance.stderr {
        // one file for both, so that neither writes over the other
        Some(path) if instance.stdout.as_ref() == Some(path) => out.as_ref().map(|f| f.try_clone()).transpose()?,
        path => path.as_deref().map(file).transpose()?,
    };
    if let Some(out) = out {
        c.stdout(out);
    }
    if let Some(err) = err {
        c.stderr(err);
    }
    let parent = std::process::id() as i32;
    unsafe {
        c.pre_exec(move || {
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
            // asked to end if this process is killed, as nobody else would
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            if libc::getppid() != parent {
                libc::raise(libc::SIGTERM);
            }
            Ok(())
        });
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    fn screen(name: &str, x: i32) -> Screen {
        Screen { name: name.into(), rect: rect(x, 0, 1920, 1080) }
    }

    #[test]
    fn layouts() {
        assert_eq!(layout(0, 1920, 1080), vec![]);
        assert_eq!(layout(1, 1920, 1080), vec![rect(0, 0, 1920, 1080)]);
        assert_eq!(layout(2, 1920, 1080), vec![rect(0, 0, 960, 1080), rect(960, 0, 960, 1080)]);
        assert_eq!(layout(3, 1920, 1080), vec![rect(0, 0, 960, 540), rect(960, 0, 960, 540), rect(480, 540, 960, 540)]);
        assert_eq!(layout(4, 1920, 1080), vec![rect(0, 0, 960, 540), rect(960, 0, 960, 540), rect(0, 540, 960, 540), rect(960, 540, 960, 540)]);
        // every pixel of a screen with odd sides has one instance
        let parts = layout(4, 1367, 769);
        assert_eq!(parts.iter().map(|r| r.w * r.h).sum::<u32>(), 1367 * 769);
        assert_eq!(layout(2, 1367, 769), vec![rect(0, 0, 683, 769), rect(683, 0, 684, 769)]);
    }

    #[test]
    fn spreading() {
        assert_eq!(spread(2, 2), [1, 1]);
        assert_eq!(spread(3, 2), [2, 1]);
        assert_eq!(spread(4, 2), [2, 2]);
        assert_eq!(spread(4, 3), [2, 1, 1]);
        assert_eq!(spread(3, 3), [1, 1, 1]);
        assert_eq!(spread(2, 3), [1, 1, 0]);
        assert_eq!(spread(4, 1), [4]);
    }

    #[test]
    fn order_of_screens() {
        let names = |s: Vec<Screen>| s.into_iter().map(|s| s.name).collect::<Vec<_>>();
        let all = vec![screen("C", 3840), screen("A", 0), screen("B", 1920)];
        assert_eq!(names(in_order(all.clone(), Some("B"), &[])), ["B", "A", "C"]);
        assert_eq!(names(in_order(all.clone(), None, &["C".into(), "A".into()])), ["A", "C"]);
        assert_eq!(names(in_order(all, None, &["gone".into()])), ["A", "B", "C"]);
    }

    #[test]
    fn a_screen_that_is_gone() {
        let homes = [Some("A"), Some("A"), Some("B"), Some("C")];
        let on = |s: &[Screen]| places(&homes, s).into_iter().flatten().collect::<Vec<_>>().concat();
        assert_eq!(on(&[screen("A", 0), screen("B", 1920), screen("C", 3840)]), "AABC");
        assert_eq!(on(&[screen("A", 0), screen("B", 1920)]), "AABB");
        assert_eq!(on(&[screen("B", 0), screen("C", 1920)]), "BCBC");
        assert_eq!(on(&[screen("D", 0)]), "DDDD");
    }

    #[test]
    fn near_and_inside() {
        let r = rect(1920, 0, 2400, 1350);
        assert!(r.about(&rect(1921, 0, 2399, 1351)) && !r.about(&rect(0, 0, 2400, 1350)) && !r.about(&rect(1920, 0, 2400, 1300)));
        assert!(r.holds((1920, 0)) && !r.holds((1919, 5)) && !r.holds((2000, 1350)));
    }

    #[test]
    fn specs() {
        let s: Spec = serde_json::from_str(r#"{"instances":[{"command":["a"],"env":{"A":"1","B":null}},{"command":["b"],"keyboard":true}]}"#).unwrap();
        assert!(!s.spread && s.wait == 20 && s.screen.is_none() && s.instances[1].keyboard);
        assert_eq!(s.instances[0].env["B"], None);
    }
}
