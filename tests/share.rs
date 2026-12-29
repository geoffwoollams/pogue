//! `pogue --share-screens` with small stand-ins for the runners, on a hidden X server with one to three screens.
//! Without Xvfb nothing is tested.
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

mod common;
use common::ours;

type Part = (i32, i32, u32, u32);

/// Not a test: the stand-in, this same program started with POGUE_WINDOW_PARENT. It makes its window as a runner does,
/// writes keys, clicks and moves of the mouse to NAME.log, and at SIGTERM "saves" for a moment (or not at all: STUCK).
#[test]
fn stand_in() {
    let Some(parent) = std::env::var("POGUE_WINDOW_PARENT").ok().and_then(|p| p.parse::<u32>().ok()) else { return };
    let (name, dir) = (std::env::var("NAME").unwrap(), PathBuf::from(std::env::var("DIR").unwrap()));
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    extern "C" fn asked(_: i32) {
        ASKED.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    unsafe { libc::signal(libc::SIGTERM, asked as *const () as libc::sighandler_t) };
    std::fs::write(dir.join(format!("{name}.pid")), std::process::id().to_string()).unwrap();
    let (conn, n) = x11rb::connect(None).unwrap();
    let root = conn.setup().roots[n].root;
    let w = conn.generate_id().unwrap();
    let events = EventMask::KEY_PRESS | EventMask::POINTER_MOTION | EventMask::BUTTON_PRESS;
    conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, w, root, 7, 9, 320, 240, 0, WindowClass::INPUT_OUTPUT, 0,
        &CreateWindowAux::new().background_pixel(0x4060a0).event_mask(events)).unwrap();
    conn.change_property8(PropMode::REPLACE, w, AtomEnum::WM_NAME, AtomEnum::STRING, name.as_bytes()).unwrap();
    conn.reparent_window(w, parent, 0, 0).unwrap();
    conn.map_window(w).unwrap();
    // what a runner could do though it shouldn't
    conn.configure_window(w, &ConfigureWindowAux::new().x(50).width(123)).unwrap();
    conn.flush().unwrap();
    let mut log = String::new();
    loop {
        // (without the display there is no point in staying)
        while let Some(event) = conn.poll_for_event().unwrap_or_else(|_| std::process::exit(3)) {
            match event {
                Event::KeyPress(_) => log += "key\n",
                Event::MotionNotify(_) => log += "mouse\n",
                Event::ButtonPress(_) => log += "click\n",
                _ => continue,
            }
            std::fs::write(dir.join(format!("{name}.log")), &log).unwrap();
        }
        if ASKED.load(std::sync::atomic::Ordering::SeqCst) && std::env::var_os("STUCK").is_none() {
            std::thread::sleep(Duration::from_millis(200));
            std::fs::write(dir.join(format!("{name}.saved")), "").unwrap();
            std::process::exit(0);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// An X server of the test's own, its screens, and a helper in it.
struct Desk {
    server: Child,
    display: String,
    conn: RustConnection,
    root: Window,
    dir: PathBuf,
    helper: Option<Child>,
    /// The point on the screen that is filled first.
    at: Option<(i32, i32)>,
    /// The display the helper is given instead of the server's own.
    through: Option<String>,
}

impl Desk {
    fn new(name: &str) -> Option<Desk> {
        let dir = std::env::temp_dir().join(format!("pogue-share-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut server = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "4000x1200x24", "-nolisten", "tcp", "-noreset"])
            .stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
            .map_err(|e| eprintln!("not tested, no Xvfb: {e}")).ok()?;
        let (mut number, mut byte) = (String::new(), [0]);
        let out = server.stdout.as_mut().unwrap();
        while out.read(&mut byte).unwrap() == 1 && byte[0] != b'\n' {
            number.push(byte[0] as char);
        }
        let display = format!(":{number}");
        let (conn, n) = x11rb::connect(Some(&display)).unwrap();
        let root = conn.setup().roots[n].root;
        Some(Desk { server, display, conn, root, dir, helper: None, at: None, through: None })
    }

    /// A screen; the first one takes the server's only output, so that there is none beside those of the test.
    fn plug(&self, name: &str, part: Part, primary: bool) {
        let outputs = if primary { self.conn.randr_get_screen_resources(self.root).unwrap().reply().unwrap().outputs } else { vec![] };
        let info = randr::MonitorInfo {
            name: self.atom(name), primary, automatic: false, x: part.0 as i16, y: part.1 as i16, width: part.2 as u16, height: part.3 as u16,
            width_in_millimeters: 300, height_in_millimeters: 200, outputs,
        };
        self.conn.randr_set_monitor(self.root, info).unwrap().check().unwrap();
    }

    fn unplug(&self, name: &str) {
        self.conn.randr_delete_monitor(self.root, self.atom(name)).unwrap().check().unwrap();
    }

    fn atom(&self, name: &str) -> u32 {
        self.conn.intern_atom(false, name.as_bytes()).unwrap().reply().unwrap().atom
    }

    fn start(&mut self, count: usize, spread: bool, keyboard: Option<usize>, wait: u64, stuck: Option<usize>) {
        let me = std::env::current_exe().unwrap();
        let instances: Vec<_> = (0..count).map(|i| {
            let mut env = serde_json::json!({ "NAME": format!("game{i}"), "DIR": self.dir, "DISPLAY": self.display });
            if stuck == Some(i) {
                env["STUCK"] = "1".into();
            }
            serde_json::json!({ "command": [me, "--exact", "stand_in", "--nocapture"], "env": env, "keyboard": keyboard == Some(i),
                                "stdout": self.dir.join(format!("game{i}.out")) })
        }).collect();
        let spec = self.dir.join("spec.json");
        std::fs::write(&spec, serde_json::json!({ "instances": instances, "spread": spread, "wait": wait, "title": "Test", "at": self.at }).to_string()).unwrap();
        self.helper = Some(Command::new(env!("CARGO_BIN_EXE_pogue")).arg("--share-screens").arg(&spec)
            .env("DISPLAY", self.through.as_ref().unwrap_or(&self.display)).env_remove("WAYLAND_DISPLAY").env_remove("XAUTHORITY").env("XDG_RUNTIME_DIR", &self.dir)
            .stdout(std::fs::File::create(self.dir.join("told")).unwrap()).spawn().unwrap());
    }

    /// The stand-ins' windows that can be seen, by name, with their places on the desktop.
    fn seen(&self) -> Vec<(String, Window, Part)> {
        fn walk(d: &Desk, w: Window, found: &mut Vec<(String, Window, Part)>) -> Option<()> {
            for w in d.conn.query_tree(w).ok()?.reply().ok()?.children {
                let _ = walk(d, w, found);
                let Some(name) = d.conn.get_property(false, w, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 99).ok()?.reply().ok() else { continue };
                let name = String::from_utf8_lossy(&name.value).into_owned();
                let Some(shown) = d.conn.get_window_attributes(w).ok()?.reply().ok() else { continue };
                if name.starts_with("game") && shown.map_state == MapState::VIEWABLE {
                    let Some(size) = d.conn.get_geometry(w).ok()?.reply().ok() else { continue };
                    let Some(at) = d.conn.translate_coordinates(w, d.root, 0, 0).ok()?.reply().ok() else { continue };
                    found.push((name, w, (at.dst_x.into(), at.dst_y.into(), size.width.into(), size.height.into())));
                }
            }
            Some(())
        }
        let mut found = vec![];
        walk(self, self.root, &mut found);
        found.sort();
        found
    }

    /// Wait until exactly these can be seen, in these places.
    fn expect(&self, want: &[(usize, Part)]) {
        let want: Vec<_> = want.iter().map(|(i, p)| (format!("game{i}"), *p)).collect();
        self.until(&format!("{want:?}"), || self.seen().into_iter().map(|(n, _, p)| (n, p)).collect::<Vec<_>>() == want);
        // and it stays so
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(self.seen().into_iter().map(|(n, _, p)| (n, p)).collect::<Vec<_>>(), want);
    }

    fn until(&self, what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(15), "not in 15 s: {what}; seen: {:?}", self.seen());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn window(&self, i: usize) -> Window {
        self.seen().into_iter().find(|s| s.0 == format!("game{i}")).unwrap().1
    }

    fn focus(&self) -> Window {
        self.conn.get_input_focus().unwrap().reply().unwrap().focus
    }

    fn signal(&self, i: usize, signal: i32) {
        let pid: i32 = std::fs::read_to_string(self.dir.join(format!("game{i}.pid"))).unwrap().parse().unwrap();
        unsafe { libc::kill(pid, signal) };
    }

    fn log(&self, i: usize) -> String {
        std::fs::read_to_string(self.dir.join(format!("game{i}.log"))).unwrap_or_default()
    }

    fn saved(&self, i: usize) -> bool {
        self.dir.join(format!("game{i}.saved")).exists()
    }

    fn input(&self, kind: u8, detail: u8, x: i16, y: i16) {
        self.conn.xtest_fake_input(kind, detail, 0, self.root, x, y, 0).unwrap().check().unwrap();
    }

    /// The helper's exit status, and what it told about each end.
    fn over(&mut self) -> (Option<i32>, Vec<serde_json::Value>) {
        let start = Instant::now();
        let mut helper = self.helper.take().unwrap();
        let status = loop {
            if let Some(status) = helper.try_wait().unwrap() {
                break status;
            }
            if start.elapsed() > Duration::from_secs(15) {
                let _ = helper.kill();
                panic!("the helper is still there");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let told = std::fs::read_to_string(self.dir.join("told")).unwrap();
        (status.code().or(status.signal().map(|s| -s)), told.lines().map(|l| serde_json::from_str(l).unwrap()).filter(|l: &serde_json::Value| l["started"].is_null()).collect())
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        if let Some(mut helper) = self.helper.take() {
            let _ = helper.kill();
            let _ = helper.wait();
        }
        // without their server the stand-ins that are left end too
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const A: Part = (0, 0, 1920, 1080);
const B: Part = (1920, 0, 1280, 720);
const C: Part = (3200, 0, 800, 600);

/// The parts of a screen, as the layouts are described.
fn parts(s: Part, n: usize) -> Vec<Part> {
    let (x, y, w, h) = (s.0, s.1, s.2 / 2, s.3 / 2);
    let (right, below) = (x + w as i32, y + h as i32);
    match n {
        0 => vec![],
        1 => vec![s],
        2 => vec![(x, y, w, s.3), (right, y, w, s.3)],
        3 => vec![(x, y, w, h), (right, y, w, h), (x + w as i32 / 2, below, w, h)],
        _ => vec![(x, y, w, h), (right, y, w, h), (x, below, w, h), (right, below, w, h)],
    }
}

/// 1 to 4 instances on `screens`, which then quit one after another, the first one first or the last one.
fn quitting(name: &str, screens: &[Part], first_first: bool) {
    for count in 1..=4 {
        let Some(mut desk) = Desk::new(&format!("{name}{count}")) else { return };
        for (i, s) in screens.iter().enumerate() {
            desk.plug(["A", "B", "C"][i], *s, i == 0);
        }
        // the screen of each instance: the first screens get one more
        let mut left: Vec<(usize, usize)> = vec![];
        for s in 0..screens.len() {
            for _ in 0..count / screens.len() + usize::from(s < count % screens.len()) {
                left.push((left.len(), s));
            }
        }
        desk.start(count, true, None, 5, None);
        while !left.is_empty() {
            let mut want = vec![];
            for (s, screen) in screens.iter().enumerate() {
                let here: Vec<usize> = left.iter().filter(|l| l.1 == s).map(|l| l.0).collect();
                want.extend(here.iter().copied().zip(parts(*screen, here.len())));
            }
            desk.expect(&want);
            let (gone, _) = left.remove(if first_first { 0 } else { left.len() - 1 });
            desk.signal(gone, libc::SIGTERM);
        }
        let (status, told) = desk.over();
        assert_eq!((status, told.len()), (Some(0), count));
        assert!((0..count).all(|i| desk.saved(i)));
    }
}

#[test]
fn one_screen() {
    quitting("one", &[A], true);
}

#[test]
fn two_screens() {
    quitting("two", &[A, B], true);
}

#[test]
fn three_screens() {
    quitting("three", &[A, B, C], false);
}

#[test]
fn a_crash_takes_no_other_along() {
    let Some(mut desk) = Desk::new("crash") else { return };
    desk.plug("A", A, true);
    desk.plug("B", B, false);
    // not spread: all on the primary screen
    desk.start(3, false, None, 5, None);
    let all = parts(A, 3);
    desk.expect(&[(0, all[0]), (1, all[1]), (2, all[2])]);
    let told = std::fs::read_to_string(desk.dir.join("told")).unwrap();
    let pid: u32 = std::fs::read_to_string(desk.dir.join("game1.pid")).unwrap().parse().unwrap();
    assert!(told.contains(&serde_json::json!({ "started": 1, "pid": pid }).to_string()), "{told}");
    desk.signal(1, libc::SIGKILL);
    let two = parts(A, 2);
    desk.expect(&[(0, two[0]), (2, two[1])]);
    desk.signal(0, libc::SIGABRT);
    desk.expect(&[(2, A)]);
    desk.signal(2, libc::SIGTERM);
    let (status, told) = desk.over();
    assert_eq!(status, Some(1));
    assert_eq!(told[0], serde_json::json!({ "instance": 1, "code": null, "signal": libc::SIGKILL }));
    assert_eq!(told[2], serde_json::json!({ "instance": 2, "code": 0, "signal": null }));
}

#[test]
fn keyboard_and_mouse() {
    let Some(mut desk) = Desk::new("keyboard") else { return };
    desk.plug("A", A, true);
    desk.plug("B", B, false);
    desk.start(4, true, Some(1), 5, None);
    let (a, b) = (parts(A, 2), parts(B, 2));
    desk.expect(&[(0, a[0]), (1, a[1]), (2, b[0]), (3, b[1])]);
    let player = desk.window(1);
    desk.until("the player's focus", || desk.focus() == player);
    // another instance or another screen takes it: it comes back
    for taken in [desk.window(0), desk.window(3)] {
        desk.conn.set_input_focus(InputFocus::PARENT, taken, x11rb::CURRENT_TIME).unwrap().check().unwrap();
        desk.until("the focus is back", || desk.focus() == player);
    }
    // the mouse over the others, clicking, and a key
    for x in [100, 200, 2000, 3000] {
        desk.input(MOTION_NOTIFY_EVENT, 0, x, 100);
        desk.input(BUTTON_PRESS_EVENT, 1, 0, 0);
        desk.input(BUTTON_RELEASE_EVENT, 1, 0, 0);
    }
    desk.input(KEY_PRESS_EVENT, 38, 0, 0);
    desk.input(KEY_RELEASE_EVENT, 38, 0, 0);
    desk.until("the key", || desk.log(1).contains("key"));
    for x in [1000, 1100] {
        desk.input(MOTION_NOTIFY_EVENT, 0, x, 100);
    }
    desk.until("the mouse", || desk.log(1).contains("mouse"));
    assert_eq!([0, 2, 3].map(|i| desk.log(i)), ["", "", ""]);
    // without its player the keyboard is nobody's
    desk.signal(1, libc::SIGTERM);
    desk.expect(&[(0, A), (2, b[0]), (3, b[1])]);
    desk.input(KEY_PRESS_EVENT, 38, 0, 0);
    desk.input(KEY_RELEASE_EVENT, 38, 0, 0);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!([0, 2, 3].map(|i| desk.log(i)), ["", "", ""]);
    unsafe { libc::kill(desk.helper.as_ref().unwrap().id() as i32, libc::SIGTERM) };
    assert_eq!(desk.over().0, Some(0));
}

#[test]
fn closing_asks_and_then_insists() {
    let Some(mut desk) = Desk::new("closing") else { return };
    desk.plug("A", A, true);
    desk.start(2, true, None, 1, Some(1));
    let two = parts(A, 2);
    desk.expect(&[(0, two[0]), (1, two[1])]);
    // as a window manager closes a window
    let cover = desk.conn.query_tree(desk.root).unwrap().reply().unwrap().children.into_iter().find(|&w| {
        desk.conn.get_property(false, w, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 99).unwrap().reply().is_ok_and(|r| r.value.starts_with(b"pogue"))
    }).unwrap();
    let close = ClientMessageEvent::new(32, cover, desk.atom("WM_PROTOCOLS"), [desk.atom("WM_DELETE_WINDOW"), 0, 0, 0, 0]);
    desk.conn.send_event(false, cover, EventMask::NO_EVENT, close).unwrap().check().unwrap();
    let (status, told) = desk.over();
    assert_eq!(status, Some(1));
    assert!(desk.saved(0) && !desk.saved(1));
    assert_eq!(told[1], serde_json::json!({ "instance": 1, "code": null, "signal": libc::SIGKILL }));
}

#[test]
fn screens_come_and_go() {
    let Some(mut desk) = Desk::new("screens") else { return };
    desk.plug("A", A, true);
    desk.plug("B", B, false);
    desk.start(3, true, Some(2), 5, None);
    let a = parts(A, 2);
    desk.expect(&[(0, a[0]), (1, a[1]), (2, B)]);
    let before = desk.window(2);
    desk.unplug("B");
    let three = parts(A, 3);
    desk.expect(&[(0, three[0]), (1, three[1]), (2, three[2])]);
    desk.until("the player's focus", || desk.focus() == before);
    desk.plug("B", C, false);
    desk.expect(&[(0, a[0]), (1, a[1]), (2, C)]);
    assert_eq!(desk.window(2), before);
    desk.until("the player's focus", || desk.focus() == before);
    unsafe { libc::kill(desk.helper.as_ref().unwrap().id() as i32, libc::SIGTERM) };
    assert_eq!(desk.over().0, Some(0));
    assert!((0..3).all(|i| desk.saved(i)));
}

/// A small window manager: it shows, places and stacks windows as asked, and gives the focus to the one asked for.
fn window_manager(display: &str) {
    let (conn, n) = x11rb::connect(Some(display)).unwrap();
    let root = conn.setup().roots[n].root;
    let atom = |name: &str| conn.intern_atom(false, name.as_bytes()).unwrap().reply().unwrap().atom;
    let (check, active) = (atom("_NET_SUPPORTING_WM_CHECK"), atom("_NET_ACTIVE_WINDOW"));
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_REDIRECT)).unwrap().check().unwrap();
    conn.change_property32(PropMode::REPLACE, root, check, AtomEnum::WINDOW, &[root]).unwrap().check().unwrap();
    std::thread::spawn(move || {
        while let Ok(event) = conn.wait_for_event() {
            let _ = match event {
                Event::MapRequest(e) => conn.map_window(e.window).map(drop),
                Event::ConfigureRequest(e) => conn.configure_window(e.window, &ConfigureWindowAux::from_configure_request(&e)).map(drop),
                Event::ClientMessage(e) if e.type_ == active => conn.set_input_focus(InputFocus::PARENT, e.window, x11rb::CURRENT_TIME).map(drop),
                _ => Ok(()),
            };
            let _ = conn.flush();
        }
    });
}

#[test]
fn with_a_window_manager() {
    let Some(mut desk) = Desk::new("managed") else { return };
    window_manager(&desk.display);
    desk.plug("A", A, true);
    desk.plug("B", B, false);
    desk.start(2, true, Some(0), 5, None);
    desk.expect(&[(0, A), (1, B)]);
    let cover = |i: usize| {
        let mut w = desk.window(i);
        loop {
            let tree = desk.conn.query_tree(w).unwrap().reply().unwrap();
            if tree.parent == desk.root {
                return w;
            }
            w = tree.parent;
        }
    };
    let focus = |w: Window| desk.conn.set_input_focus(InputFocus::PARENT, w, x11rb::CURRENT_TIME).unwrap().check().unwrap();
    focus(cover(0));
    desk.until("the player's focus", || desk.focus() == desk.window(0));

    // a window moved to the wrong screen goes back
    desk.conn.configure_window(cover(1), &ConfigureWindowAux::new().x(0).y(0)).unwrap().check().unwrap();
    desk.until("moved", || desk.seen()[1].2.0 == 0);
    desk.expect(&[(0, A), (1, B)]);

    // another program's window in front of both; with one of ours chosen again, the other comes along
    let other = desk.conn.generate_id().unwrap();
    desk.conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, other, desk.root, 0, 0, 900, 200, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new()).unwrap();
    desk.conn.map_window(other).unwrap().check().unwrap();
    let height = |w: Window| desk.conn.query_tree(desk.root).unwrap().reply().unwrap().children.iter().position(|&c| c == w).unwrap();
    desk.until("another window", || desk.conn.get_window_attributes(other).unwrap().reply().unwrap().map_state == MapState::VIEWABLE);
    focus(other);
    std::thread::sleep(Duration::from_millis(300));
    assert!(desk.focus() == other && height(other) > height(cover(1)));
    focus(cover(0));
    desk.until("both in front", || height(cover(1)) > height(other) && desk.focus() == desk.window(0));

    // the focus is taken as the screens change
    focus(other);
    desk.unplug("B");
    let two = parts(A, 2);
    desk.expect(&[(0, two[0]), (1, two[1])]);
    desk.until("the player's focus", || desk.focus() == desk.window(0));

    // but not by somebody later
    std::thread::sleep(Duration::from_millis(3500));
    focus(other);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(desk.focus(), other);
    for i in 0..2 {
        desk.signal(i, libc::SIGTERM);
    }
    assert_eq!(desk.over().0, Some(0));
}

/// The window that was in use before has the focus again at the end, unless another one was chosen meanwhile.
#[test]
fn the_window_from_before() {
    for chosen in [false, true] {
        let Some(mut desk) = Desk::new(if chosen { "chosen" } else { "before" }) else { return };
        window_manager(&desk.display);
        desk.plug("A", A, true);
        let window = || {
            let w = desk.conn.generate_id().unwrap();
            desk.conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, w, desk.root, 0, 0, 900, 200, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new()).unwrap();
            desk.conn.map_window(w).unwrap().check().unwrap();
            desk.until("a window", || desk.conn.get_window_attributes(w).unwrap().reply().unwrap().map_state == MapState::VIEWABLE);
            w
        };
        let (before, other) = (window(), window());
        let active = desk.conn.intern_atom(false, b"_NET_ACTIVE_WINDOW").unwrap().reply().unwrap().atom;
        desk.conn.change_property32(PropMode::REPLACE, desk.root, active, AtomEnum::WINDOW, &[before]).unwrap().check().unwrap();
        desk.start(2, true, Some(0), 5, None);
        let two = parts(A, 2);
        desk.expect(&[(0, two[0]), (1, two[1])]);
        let focus = |w: Window| desk.conn.set_input_focus(InputFocus::PARENT, w, x11rb::CURRENT_TIME).unwrap().check().unwrap();
        focus(desk.window(0));
        std::thread::sleep(Duration::from_millis(300));
        if chosen {
            focus(other);
            std::thread::sleep(Duration::from_millis(300));
        }
        desk.signal(0, libc::SIGTERM);
        desk.signal(1, libc::SIGTERM);
        assert_eq!(desk.over().0, Some(0));
        let last = if chosen { other } else { before };
        desk.until("the focus", || desk.focus() == last);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(desk.focus(), last);
    }
}

#[test]
fn a_helper_that_is_killed() {
    let Some(mut desk) = Desk::new("killed") else { return };
    desk.plug("A", A, true);
    desk.start(2, true, None, 5, None);
    let two = parts(A, 2);
    desk.expect(&[(0, two[0]), (1, two[1])]);
    unsafe { libc::kill(desk.helper.as_ref().unwrap().id() as i32, libc::SIGKILL) };
    desk.over();
    desk.until("both saved", || desk.saved(0) && desk.saved(1));
}

#[test]
fn the_screen_a_point_is_on() {
    let Some(mut desk) = Desk::new("point") else { return };
    desk.plug("A", A, true);
    desk.plug("B", B, false);
    desk.at = Some((B.0 + 5, 5));
    desk.start(1, false, None, 5, None);
    desk.expect(&[(0, B)]);
    desk.signal(0, libc::SIGTERM);
    assert_eq!(desk.over().0, Some(0));
}

#[test]
fn a_display_that_goes_away() {
    let Some(mut desk) = Desk::new("display") else { return };
    desk.plug("A", A, true);
    desk.start(2, true, None, 5, None);
    let two = parts(A, 2);
    desk.expect(&[(0, two[0]), (1, two[1])]);
    desk.server.kill().unwrap();
    // it waits for both before it ends
    let (status, told) = desk.over();
    assert_eq!((status, told.len()), (Some(1), 2));
}

#[test]
fn what_cannot_be_started() {
    let Some(desk) = Desk::new("not") else { return };
    desk.plug("A", A, true);
    let run = |spec: &str| {
        let file = desk.dir.join("spec.json");
        std::fs::write(&file, spec).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_pogue")).arg("--share-screens").arg(&file).env("DISPLAY", &desk.display)
            .env_remove("WAYLAND_DISPLAY").env_remove("XAUTHORITY").output().unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap())
    };
    // both outputs in one file, after what was there
    let log = desk.dir.join("log");
    std::fs::write(&log, "before\n").unwrap();
    let both = serde_json::json!({ "instances": [{ "stdout": log, "stderr": log, "command": ["sh", "-c", "echo one; echo two >&2; echo three"] }] });
    assert_eq!(run(&both.to_string()).0, Some(0));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "before\none\ntwo\nthree\n");
    assert_eq!(run("{}").0, Some(2));
    assert_eq!(run(r#"{"instances":[]}"#).0, Some(2));
    assert_eq!(run(r#"{"instances":[{"command":["/nonexistent"]}]}"#), (Some(1), "{\"code\":null,\"instance\":0,\"signal\":null}\n".into()));
}

/// A way to the X server that can keep a question back: between its asking and its answer anything can happen then.
struct Between {
    display: String,
    /// Keep the next question of this kind back.
    kind: Arc<AtomicU8>,
    /// One is kept back.
    kept: Receiver<()>,
    go_on: Sender<()>,
}

impl Between {
    fn new(server: &str) -> Between {
        // a display's number is its port's without 6000, so not every free port is one
        let ways = TcpListener::bind("127.0.0.1:0").unwrap();
        let display = format!("127.0.0.1:{}", ways.local_addr().unwrap().port() - 6000);
        let socket = format!("/tmp/.X11-unix/X{}", server.trim_start_matches(':'));
        let kind = Arc::new(AtomicU8::new(0));
        let (tell, kept) = channel();
        let (go_on, wait) = channel();
        let wanted = kind.clone();
        std::thread::spawn(move || {
            let (client, _) = ways.accept().unwrap();
            client.set_nodelay(true).unwrap();
            let server = UnixStream::connect(socket).unwrap();
            let (mut from, mut to) = (server.try_clone().unwrap(), client.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut from, &mut to);
                let _ = to.shutdown(std::net::Shutdown::Both);
            });
            let _ = Between::pass_on(client, &server, &wanted, &tell, &wait);
            let _ = server.shutdown(std::net::Shutdown::Both);
        });
        Between { display, kind, kept, go_on }
    }

    fn pass_on(mut client: TcpStream, mut server: &UnixStream, wanted: &AtomicU8, tell: &Sender<()>, wait: &Receiver<()>) -> std::io::Result<()> {
        // the greeting: the lengths of a name and of a key, each filled up to four bytes
        let mut head = [0; 12];
        client.read_exact(&mut head)?;
        let long = |i: usize| usize::from(u16::from_ne_bytes([head[i], head[i + 1]])).next_multiple_of(4);
        let mut rest = vec![0; long(6) + long(8)];
        client.read_exact(&mut rest)?;
        server.write_all(&[&head[..], &rest].concat())?;
        loop {
            // a question: its kind, and its length in fours, or 0 and the length after it
            let mut question = vec![0; 4];
            client.read_exact(&mut question)?;
            let mut long = u32::from(u16::from_ne_bytes([question[2], question[3]]));
            if long == 0 {
                question.resize(8, 0);
                client.read_exact(&mut question[4..])?;
                long = u32::from_ne_bytes(question[4..].try_into().unwrap());
            }
            let read = question.len();
            question.resize(long as usize * 4, 0);
            client.read_exact(&mut question[read..])?;
            if wanted.compare_exchange(question[0], 0, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                let _ = tell.send(());
                let _ = wait.recv();
            }
            server.write_all(&question)?;
        }
    }
}

/// A game's window that comes while the helper waits for the answer to a question of its own: nothing else tells it of
/// the window afterwards, and the game would wait for ever.
#[test]
fn a_window_between_question_and_answer() {
    let Some(mut desk) = Desk::new("between") else { return };
    let between = Between::new(&desk.display);
    desk.through = Some(between.display.clone());
    desk.plug("A", A, true);
    desk.start(1, true, None, 5, None);
    desk.expect(&[(0, A)]);
    let tree = |w| desk.conn.query_tree(w).unwrap().reply().unwrap();
    let slot = tree(desk.window(0)).parent;
    let mut cover = slot;
    while tree(cover).parent != desk.root {
        cover = tree(cover).parent;
    }
    // everything the helper has put off is done
    std::thread::sleep(Duration::from_millis(2500));
    // word that the cover may have moved: a while later the helper asks where it is, and has nothing else to do then
    between.kind.store(TRANSLATE_COORDINATES_REQUEST, Ordering::SeqCst);
    let moved = ConfigureNotifyEvent {
        response_type: CONFIGURE_NOTIFY_EVENT, sequence: 0, event: cover, window: cover, above_sibling: x11rb::NONE,
        x: 0, y: 0, width: A.2 as u16, height: A.3 as u16, border_width: 0, override_redirect: false,
    };
    desk.conn.send_event(false, cover, EventMask::STRUCTURE_NOTIFY, moved).unwrap().check().unwrap();
    between.kept.recv_timeout(Duration::from_secs(10)).expect("the helper asks where the cover is");
    let w = desk.conn.generate_id().unwrap();
    desk.conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, w, slot, 0, 0, 320, 240, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new()).unwrap();
    desk.conn.change_property8(PropMode::REPLACE, w, AtomEnum::WM_NAME, AtomEnum::STRING, b"game1").unwrap();
    desk.conn.map_window(w).unwrap().check().unwrap();
    // the server has sent word of it by now, so that comes before the answer
    between.go_on.send(()).unwrap();
    desk.expect(&[(0, A), (1, A)]);
}

/// A screen comes back, and its cover is shown before the game is in it: black, whether the game draws or not.
#[test]
fn a_cover_is_shown_first() {
    let Some(mut desk) = Desk::new("first") else { return };
    desk.plug("A", A, true);
    desk.plug("B", B, false);
    let (conn, n) = x11rb::connect(Some(&desk.display)).unwrap();
    let root = conn.setup().roots[n].root;
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_REDIRECT)).unwrap().check().unwrap();
    let (tell, covers) = channel();
    std::thread::spawn(move || {
        // a window manager that takes its time; it says what is shown in each window before that is
        while let Ok(event) = conn.wait_for_event() {
            if let Event::MapRequest(e) = event {
                std::thread::sleep(Duration::from_millis(300));
                let Some(tree) = conn.query_tree(e.window).ok().and_then(|t| t.reply().ok()) else { continue };
                let shown = |w: &Window| conn.get_window_attributes(*w).ok().and_then(|a| a.reply().ok()).is_some_and(|a| a.map_state != MapState::UNMAPPED);
                let _ = tell.send(tree.children.iter().filter(|w| shown(w)).count());
                let _ = conn.map_window(e.window);
            } else if let Event::ConfigureRequest(e) = event {
                let _ = conn.configure_window(e.window, &ConfigureWindowAux::from_configure_request(&e));
            }
            let _ = conn.flush();
        }
    });
    desk.start(2, true, None, 5, None);
    desk.expect(&[(0, A), (1, B)]);
    desk.unplug("B");
    let two = parts(A, 2);
    desk.expect(&[(0, two[0]), (1, two[1])]);
    desk.plug("B", B, false);
    desk.expect(&[(0, A), (1, B)]);
    assert_eq!(covers.try_iter().collect::<Vec<_>>(), [0, 0, 0]);
}
