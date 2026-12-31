//! Pogue without its window: what is left of it, and that it brings itself, wine-pogue and the games' prefixes up to date without
//! a window and without taking the focus. Made-up releases come from a server in the test, scripts stand in for Wine, and the
//! display is one of the test's own. Without Xvfb or dbus-daemon nothing is tested.
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

mod common;
use common::ours;

/// In place of Wine: it notes whose prefix is brought up to date, takes as long as "slow" is there, and plays a game until it is told to stop.
const WINE: &str = r#"#!/bin/bash
me=$(basename "$0")
if [ "$me $1" = "wineboot -i" ]; then
  [ "$WINEBOOT_HIDE_DIALOG" = 1 ] && [ "$(nice)" != 19 -o -z "$DISPLAY" ] || echo "a window" >> "$HOME/updates"
  stat -c %Y "$(dirname "$0")/../share/wine/wine.inf" > "$WINEPREFIX/.update-timestamp"
  echo "begin $(basename "$WINEPREFIX") $(nice)" >> "$HOME/updates"
  while [ -e "$HOME/slow" ]; do sleep 0.05; done
  echo "end $(basename "$WINEPREFIX")" >> "$HOME/updates"
  exit 0
fi
case "$me" in wineserver|wineboot) exit 0 ;; esac
[ "$1" = cmd ] && shift 2
# (Wine sees to a prefix that is behind as a program starts in it)
[ "$(cat "$WINEPREFIX/.update-timestamp")" = "$(stat -c %Y "$(dirname "$0")/../share/wine/wine.inf")" ] || WINEBOOT_HIDE_DIALOG=1 "$(dirname "$0")/wineboot" -i
exec bash "$@"
"#;
const GAME: &str = "echo \"game $(cat \"$WINEPREFIX/.update-timestamp\")\" >> \"$HOME/updates\"\ntrap 'exit 0' TERM\nwhile [ ! -e \"$HOME/over\" ]; do sleep 0.05; done\n";

fn program(file: &Path, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(40);
    while !done() {
        assert!(Instant::now() < until, "waited in vain: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ------------------------------------------------------------------------------------------------- somebody who types

/// A window that has the focus, with somebody typing in it, and all that happens on the display meanwhile.
struct Eye {
    server: Option<Child>,
    display: String,
    mine: Window,
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Vec<String>>>,
    typed: Arc<AtomicUsize>,
    came: Arc<AtomicUsize>,
    work: Option<std::thread::JoinHandle<()>>,
}

impl Eye {
    fn new() -> Option<Eye> {
        // (a display that is there: of a Wayland desktop, say)
        if let Ok(display) = std::env::var("POGUE_TEST_REAL_DISPLAY") {
            return Some(Eye::at(display, None));
        }
        let mut server = Command::new("Xvfb").args(["-displayfd", "1", "-screen", "0", "1280x800x24", "-nolisten", "tcp"])
            .stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| eprintln!("no Xvfb here: nothing was tested")).ok()?;
        let mut n = String::new();
        BufReader::new(server.stdout.take().unwrap()).read_line(&mut n).unwrap();
        Some(Eye::at(format!(":{}", n.trim()), Some(server)))
    }

    fn at(display: String, server: Option<Child>) -> Eye {
        let (conn, s) = x11rb::connect(Some(&display)).unwrap();
        let root = conn.setup().roots[s].root;
        let mine = window(&conn, root);
        conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY)).unwrap();
        conn.sync_all();
        conn.set_input_focus(InputFocus::PARENT, mine, x11rb::CURRENT_TIME).unwrap();
        conn.sync_all();
        while conn.poll_for_event().unwrap().is_some() {}
        let (stop, seen, typed, came) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (stop2, seen2, typed2, came2) = (stop.clone(), seen.clone(), typed.clone(), came.clone());
        let work = std::thread::spawn(move || {
            while !stop2.load(Ordering::SeqCst) {
                conn.xtest_fake_input(2, 38, 0, x11rb::NONE, 0, 0, 0).unwrap();
                conn.xtest_fake_input(3, 38, 0, x11rb::NONE, 0, 0, 0).unwrap();
                conn.sync_all();
                typed2.fetch_add(1, Ordering::SeqCst);
                while let Some(e) = conn.poll_for_event().unwrap() {
                    match e {
                        Event::KeyPress(_) => { came2.fetch_add(1, Ordering::SeqCst); }
                        Event::MapNotify(m) if m.window != mine => seen2.lock().unwrap().push(format!("a window: {}", m.window)),
                        Event::FocusOut(_) => seen2.lock().unwrap().push("the focus went".into()),
                        _ => {}
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        Eye { server, display, mine, stop, seen, typed, came, work: Some(work) }
    }

    /// The focus goes to the one who types again, and what was typed elsewhere doesn't count.
    fn back(&self) {
        let (conn, _) = x11rb::connect(Some(&self.display)).unwrap();
        conn.set_input_focus(InputFocus::PARENT, self.mine, x11rb::CURRENT_TIME).unwrap();
        conn.sync_all();
        std::thread::sleep(Duration::from_millis(100));
        self.seen.lock().unwrap().clear();
        let typed = self.typed.load(Ordering::SeqCst);
        self.came.store(typed, Ordering::SeqCst);
    }

    /// Nothing was seen until now, though it would have been.
    fn nothing(&self) {
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(*self.seen.lock().unwrap(), Vec::<String>::new());
        let (typed, came) = (self.typed.load(Ordering::SeqCst), self.came.load(Ordering::SeqCst));
        assert!(typed > 10 && typed.abs_diff(came) <= 1, "{came} of {typed} keys came");
        let (conn, s) = x11rb::connect(Some(&self.display)).unwrap();
        let w = window(&conn, conn.setup().roots[s].root);
        conn.set_input_focus(InputFocus::PARENT, w, x11rb::CURRENT_TIME).unwrap();
        conn.sync_all();
        wait("a window is seen", || self.seen.lock().unwrap().len() >= 2);
    }
}

trait Sync {
    fn sync_all(&self);
}
impl Sync for RustConnection {
    fn sync_all(&self) {
        self.get_input_focus().unwrap().reply().unwrap();
    }
}

fn window(conn: &RustConnection, root: Window) -> Window {
    let w = conn.generate_id().unwrap();
    conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, w, root, 0, 0, 300, 200, 0, WindowClass::INPUT_OUTPUT, 0,
        &CreateWindowAux::new().event_mask(EventMask::KEY_PRESS | EventMask::FOCUS_CHANGE)).unwrap();
    conn.map_window(w).unwrap();
    conn.sync_all();
    w
}

impl Drop for Eye {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.work.take().map(|w| w.join());
        if let Some(mut s) = self.server.take() {
            let _ = s.kill();
            let _ = s.wait();
        }
    }
}

// ------------------------------------------------------------------------------------------------- where releases are

#[derive(Default)]
struct Shelf {
    files: HashMap<String, Vec<u8>>,
    /// How often each was asked for.
    asked: HashMap<String, usize>,
}

struct World {
    dir: PathBuf,
    bus: Child,
    eye: Eye,
    port: u16,
    shelf: Arc<Mutex<Shelf>>,
    first: Option<Child>,
}

impl World {
    fn new(name: &str) -> Option<World> {
        let eye = Eye::new()?;
        let dir = std::env::temp_dir().join(format!("pogue-tray-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["run", "real", ".config/pogue", ".local/share/pogue/bin", "srv"].map(|d| ours(d)) {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::set_permissions(dir.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let conf = dir.join("bus.conf");
        std::fs::write(&conf, format!(r#"<busconfig><type>session</type><listen>unix:path={}</listen><policy context="default"><allow send_destination="*" eavesdrop="true"/>
            <allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#, dir.join("run/bus").display())).unwrap();
        let Ok(bus) = Command::new("dbus-daemon").arg("--nofork").arg(format!("--config-file={}", conf.display())).stderr(Stdio::null()).spawn() else {
            eprintln!("no dbus-daemon here: nothing was tested");
            return None;
        };
        wait("the bus", || dir.join("run/bus").exists());
        // (without what is only for debugging, as it is copied about)
        let exe = dir.join(ours(".local/share/pogue/bin/pogue"));
        if !Command::new("strip").arg("-o").arg(&exe).arg(env!("CARGO_BIN_EXE_pogue")).status().is_ok_and(|s| s.success()) {
            std::fs::copy(env!("CARGO_BIN_EXE_pogue"), &exe).unwrap();
        }
        // what "new" ones run
        std::fs::hard_link(&exe, dir.join("real/pogue")).unwrap();
        let shelf: Arc<Mutex<Shelf>> = Default::default();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let s2 = shelf.clone();
        std::thread::spawn(move || for mut c in listener.incoming().flatten() {
            let mut line = String::new();
            let mut r = BufReader::new(c.try_clone().unwrap());
            let _ = r.read_line(&mut line);
            let mut rest = String::new();
            while r.read_line(&mut rest).is_ok_and(|n| n > 2) {
                rest.clear();
            }
            let path = line.split(' ').nth(1).unwrap_or("").to_string();
            let mut s = s2.lock().unwrap();
            *s.asked.entry(path.clone()).or_default() += 1;
            let _ = match s.files.get(&path) {
                Some(f) => write!(c, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", f.len()).and_then(|_| c.write_all(f)),
                None => write!(c, "HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"),
            };
        });
        let w = World { dir, bus, eye, port, shelf, first: None };
        w.settings("");
        w.release("pogue", "v0.0.1", "pogue-x86_64", b"", 0);
        w.release("wine-pogue", "0.1-pogue1", "wine-pogue-runner-x86_64.tar.xz", b"", 0);
        Some(w)
    }

    fn data(&self, f: &str) -> PathBuf {
        self.dir.join(ours(&format!(".local/share/pogue/{f}")))
    }

    /// Settings that a player changed.
    fn settings(&self, more: &str) {
        std::fs::write(self.dir.join(ours(".config/pogue/settings.json")), format!(r#"{{"gamertag":"Ana","network_visible":false{more}}}"#)).unwrap();
    }

    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(self.data("bin/pogue"));
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.dir).env("XDG_RUNTIME_DIR", self.dir.join("run")).env("LANG", "C")
            .env("DISPLAY", &self.eye.display).env("POGUE_NO_FOCUS", "1").env("POGUE_TEST_ARCADE_PORT", "0").env("POGUE_TEST_TOLD", self.dir.join("told"))
            .env("POGUE_TEST_GITHUB", format!("http://127.0.0.1:{}", self.port)).env("POGUE_TEST_FASTER", "60000").env("POGUE_TEST_TRIAL_SECS", "5").stdin(Stdio::null());
        for k in ["WAYLAND_DISPLAY", "VK_DRIVER_FILES"] {
            if let Ok(v) = std::env::var(k) {
                c.env(k, v);
            }
        }
        c
    }

    fn start(&mut self) {
        self.first = Some(self.pogue(&["--background"]).spawn().unwrap());
        wait("it is there", || self.there());
    }

    /// The first one ends by itself: whether all was well.
    fn ended(&mut self) -> bool {
        let (mut first, mut how) = (self.first.take().unwrap(), None);
        let until = Instant::now() + Duration::from_secs(40);
        while how.is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
            how = first.try_wait().unwrap();
        }
        if how.is_none() {
            self.first = Some(first);
        }
        how.expect("it doesn't end").success()
    }

    /// Its window on the display, once it is there.
    fn window(&mut self, conn: &impl x11rb::connection::Connection, root: u32) -> u32 {
        let until = Instant::now() + Duration::from_secs(40);
        loop {
            let window = conn.query_tree(root).unwrap().reply().unwrap().children.into_iter().find(|c| {
                conn.get_property(false, *c, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 64).unwrap().reply().is_ok_and(|p| p.value.windows(5).any(|v| v == b"pogue"))
                    && conn.get_window_attributes(*c).unwrap().reply().is_ok_and(|a| a.map_state == MapState::VIEWABLE)
            });
            if let Some(w) = window {
                return w;
            }
            assert!(Instant::now() < until, "no window: {:?}, it listens: {}, it ended: {:?}", self.running(), self.there(), self.first.as_mut().map(|c| c.try_wait()));
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn there(&self) -> bool {
        UnixStream::connect(self.dir.join(ours("run/pogue.sock"))).is_ok()
    }

    /// This home's processes with this argument.
    fn processes(&self, arg: &str) -> Vec<i32> {
        std::fs::read_dir("/proc").unwrap().flatten().filter_map(|e| e.file_name().to_string_lossy().parse::<i32>().ok()).filter(|p| {
            std::fs::read_link(format!("/proc/{p}/exe")).is_ok_and(|e| e.starts_with(&self.dir))
                && std::fs::read(format!("/proc/{p}/cmdline")).is_ok_and(|c| c.split(|b| *b == 0).any(|a| a == arg.as_bytes()))
        }).collect()
    }

    /// Every process of this home, as it was started.
    fn running(&self) -> Vec<String> {
        std::fs::read_dir("/proc").unwrap().flatten().filter(|e| std::fs::read_link(e.path().join("exe")).is_ok_and(|p| p.starts_with(&self.dir)))
            .map(|e| format!("{} {}", e.file_name().display(), String::from_utf8_lossy(&std::fs::read(e.path().join("cmdline")).unwrap_or_default()).replace('\0', " "))).collect()
    }

    fn put(&self, path: &str, what: &[u8]) {
        self.shelf.lock().unwrap().files.insert(path.into(), what.into());
    }

    fn asked(&self, path: &str) -> usize {
        self.shelf.lock().unwrap().asked.get(path).copied().unwrap_or(0)
    }

    /// The newest release of a repository, with one file. `size`: what it says that is.
    fn release(&self, repo: &str, tag: &str, name: &str, file: &[u8], size: u64) {
        let at = format!("http://127.0.0.1:{}/{repo}/{tag}", self.port);
        self.put(&format!("/{repo}/{tag}/{name}"), file);
        let mut sum = Command::new("sha256sum").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        sum.stdin.take().unwrap().write_all(file).unwrap();
        self.put(&format!("/{repo}/{tag}/{name}.sha256"), &sum.wait_with_output().unwrap().stdout);
        let release = serde_json::json!({ "tag_name": tag, "assets": [{ "name": name, "browser_download_url": format!("{at}/{name}"), "size": size },
            { "name": format!("{name}.sha256"), "browser_download_url": format!("{at}/{name}.sha256") }] });
        self.put(&format!("/repos/geoffwoollams/{repo}/releases/latest"), release.to_string().as_bytes());
    }

    /// A new Pogue that says it is this version, and then does `then`.
    fn new_pogue(&self, version: &str, then: &str) {
        let text = format!("#!/bin/sh\n[ \"$1\" = --version ] && {{ echo pogue {version}; exit; }}\necho \"{version} $*\" >> \"$HOME/tries\"\n{then}\n");
        self.release("pogue", &format!("v{version}"), "pogue-x86_64", text.as_bytes(), text.len() as u64);
    }

    fn runner(&self, to: &Path, time: &str) {
        for p in ["wine", "wineserver", "wineboot"] {
            program(&to.join("bin").join(p), WINE);
        }
        program(&to.join("share/wine/uwp/uwptool.py"), "");
        program(&to.join("share/wine/wine.inf"), "");
        assert!(Command::new("touch").args(["-d", time]).arg(to.join("share/wine/wine.inf")).status().unwrap().success());
        let word: Vec<u8> = "xxWINEBOOT_HIDE_DIALOGxx".encode_utf16().flat_map(u16::to_le_bytes).collect();
        std::fs::create_dir_all(to.join("lib/wine/x86_64-windows")).unwrap();
        std::fs::write(to.join("lib/wine/x86_64-windows/wineboot.exe"), word).unwrap();
    }

    /// Where a game is: "shared" in the prefix for all of them, each other one in its own.
    fn prefix(&self, name: &str) -> PathBuf {
        self.data(if name == "shared" { "prefixes" } else { "prefixes/apps" }).join(if name == "shared" { "default" } else { name })
    }

    /// wine-pogue is here, with a game in each of these prefixes, all up to date.
    fn wine(&self, names: &[&str]) {
        let to = self.data("runners/wine-pogue");
        self.runner(&to, "@1000000000");
        std::fs::write(to.join("INSTALLED_TAG"), "12.0-pogue1\n").unwrap();
        std::fs::create_dir_all(self.data("windows")).unwrap();
        for n in names {
            let prefix = self.prefix(n);
            let exe = prefix.join("drive_c/game.bat");
            std::fs::create_dir_all(prefix.join("drive_c/windows")).unwrap();
            std::fs::write(prefix.join("system.reg"), "").unwrap();
            std::fs::write(prefix.join(".update-timestamp"), "1000000000\n").unwrap();
            std::fs::write(&exe, GAME).unwrap();
            let game = serde_json::json!({ "id": n, "title": n, "exe": exe, "prefix": prefix, "kind": "Windows", "runner": "WinePogue" });
            std::fs::write(self.data("windows").join(format!("{n}.json")), game.to_string()).unwrap();
        }
    }

    fn new_wine(&self, tag: &str) {
        let top = self.dir.join("srv").join(format!("wine-{tag}"));
        self.runner(&top, "@1500000000");
        let tar = self.dir.join("srv/wine.tar.xz");
        assert!(Command::new("tar").arg("-cJf").arg(&tar).arg("-C").arg(self.dir.join("srv")).arg(format!("wine-{tag}")).status().unwrap().success());
        let file = std::fs::read(&tar).unwrap();
        self.release("wine-pogue", tag, "wine-pogue-x86_64.tar.xz", &file, file.len() as u64);
    }

    fn tag(&self) -> String {
        std::fs::read_to_string(self.data("runners/wine-pogue/INSTALLED_TAG")).unwrap_or_default().trim().into()
    }

    fn updates(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("updates")).unwrap_or_default().lines().map(str::to_string).collect()
    }

    fn current(&self, name: &str) -> bool {
        let p = self.prefix(name);
        std::fs::read_to_string(p.join(".update-timestamp")).is_ok_and(|t| t.trim() == "1500000000") && !p.join(".pogue-updating").exists()
    }

    fn news(&self) -> String {
        std::fs::read_to_string(self.data("quiet-updates.json")).unwrap_or_default()
    }

    fn play(&self, name: &str) -> Child {
        self.pogue(&["--run", &format!("win:{name}"), "--from-gui"]).spawn().unwrap()
    }

    /// A few looks later.
    fn later(&self) {
        let asked = self.asked("/repos/geoffwoollams/pogue/releases/latest");
        wait("another look", || self.asked("/repos/geoffwoollams/pogue/releases/latest") > asked + 1);
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::write(self.dir.join("over"), "");
        let _ = std::fs::remove_file(self.dir.join("slow"));
        let _ = self.pogue(&["--quit"]).status();
        let end = Instant::now() + Duration::from_secs(5);
        while (self.there() || !self.processes("--quiet-updates").is_empty()) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        for p in self.processes("--background") {
            unsafe { libc::kill(p, libc::SIGKILL) };
        }
        if let Some(mut c) = self.first.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = self.bus.kill();
        let _ = self.bus.wait();
        if !(std::thread::panicking() && std::env::var_os("POGUE_TEST_KEEP").is_some()) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// The ports a process has open.
fn ports(pid: i32) -> usize {
    let own: Vec<String> = std::fs::read_dir(format!("/proc/{pid}/fd")).unwrap().flatten().filter_map(|f| std::fs::read_link(f.path()).ok())
        .filter_map(|l| l.to_string_lossy().strip_prefix("socket:[").map(|s| s.trim_end_matches(']').to_string())).collect();
    ["tcp", "tcp6", "udp", "udp6", "raw", "raw6"].iter().filter_map(|t| std::fs::read_to_string(format!("/proc/{pid}/net/{t}")).ok())
        .map(|t| t.lines().skip(1).filter(|l| l.split_whitespace().nth(9).is_some_and(|i| own.iter().any(|o| o == i))).count()).sum()
}

// ----------------------------------------------------------------------------------------------------------------- the tests

#[test]
fn nobody_hears_of_a_player_who_is_not_shown() {
    let Some(mut w) = World::new("ports") else { return };
    w.settings(r#","auto_update_self":false,"auto_update_runtime":false"#);
    w.start();
    let pid = w.processes("--background")[0];
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(ports(pid), 0);
    assert!(w.pogue(&["--quit"]).status().unwrap().success());
    wait("it is gone", || !w.there());
    w.ended();
    // (and one who is)
    w.settings(r#","player_visible":true,"auto_update_self":false,"auto_update_runtime":false"#);
    w.start();
    let pid = w.processes("--background")[0];
    wait("it listens", || ports(pid) > 0);
    // a player who wants it to end with its window
    assert!(w.pogue(&["--quit"]).status().unwrap().success());
    w.ended();
    w.settings(r#","keep_running":false"#);
    assert!(w.pogue(&["--background"]).status().unwrap().success());
    assert!(!w.there());
    w.eye.nothing();
}

/// The icon is there with the window as it is without it, unless the player doesn't want it or visitors use the computer.
#[test]
fn the_icon_is_there_while_the_window_is() {
    let Some(mut w) = World::new("icon") else { return };
    let bus = zbus::blocking::connection::Builder::address(format!("unix:path={}", w.dir.join("run/bus").display()).as_str()).unwrap().build().unwrap();
    let (conn, s) = x11rb::connect(Some(&w.eye.display)).unwrap();
    let root = conn.setup().roots[s].root;
    let atom = |n: &str| conn.intern_atom(false, n.as_bytes()).unwrap().reply().unwrap().atom;
    for (more, arcade, there) in [("", false, true), (r#","tray_icon":false"#, false, false), ("", true, false)] {
        w.settings(&format!(r#"{more},"auto_update_self":false,"auto_update_runtime":false"#));
        std::fs::create_dir_all(w.dir.join(ours(".config/pogue/arcade"))).unwrap();
        if arcade {
            assert_eq!(w.pogue(&["--test-arcade", "2468"]).status().unwrap().code(), Some(0));
        }
        let child = w.pogue(&[]).env("POGUE_TEST_FASTER", "1").env("LIBGL_ALWAYS_SOFTWARE", "1").env("ALL_PROXY", "http://127.0.0.1:9").spawn().unwrap();
        let pid = child.id();
        w.first = Some(child);
        let start = format!("org.kde.StatusNotifierItem-{pid}-");
        let named = || zbus::blocking::fdo::DBusProxy::new(&bus).unwrap().list_names().unwrap().into_iter().map(|n| n.to_string()).find(|n| n.starts_with(&start));
        let icon = || named().is_some();
        let window = w.window(&conn, root);
        if there {
            wait("the icon", icon);
        }
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!(icon(), there, "{more} {arcade}");
        if arcade {
            let mut c = w.first.take().unwrap();
            c.kill().unwrap();
            c.wait().unwrap();
            continue;
        }
        let name = named().unwrap_or_default();
        if there {
            // a click on it leaves the window as it is
            let item = zbus::blocking::Proxy::new(&bus, name.as_str(), "/StatusNotifierItem", "org.kde.StatusNotifierItem").unwrap();
            item.call_method("Activate", &(0i32, 0i32)).unwrap();
            std::thread::sleep(Duration::from_secs(1));
            assert!(conn.get_window_attributes(window).unwrap().reply().is_ok_and(|a| a.map_state == MapState::VIEWABLE));
        }
        // closed, Pogue goes on without its window, and with or without the icon as before
        let e = ClientMessageEvent::new(32, window, atom("WM_PROTOCOLS"), [atom("WM_DELETE_WINDOW"), x11rb::CURRENT_TIME, 0, 0, 0]);
        conn.send_event(false, window, EventMask::NO_EVENT, e).unwrap();
        conn.sync_all();
        wait("the window is gone", || w.processes("--background") == [pid as i32] && w.there());
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(icon(), there);
        if there {
            // (called the same, GNOME takes it away with the one before)
            assert_ne!(named().unwrap(), name);
            let name = named().unwrap();
            // "Quit" in its menu
            let menu = zbus::blocking::Proxy::new(&bus, name.as_str(), "/MenuBar", "com.canonical.dbusmenu").unwrap();
            // (it may be gone before it answers)
            if let Err(e) = menu.call_method("Event", &(8i32, "clicked", zbus::zvariant::Value::from(0i32), 0u32)) {
                assert!(e.to_string().contains("NoReply"), "{e}");
            }
        } else {
            assert!(w.pogue(&["--quit"]).status().unwrap().success());
        }
        assert!(w.ended());
        assert!(!w.there());
    }
}

/// Minimised, the window stays; closed, it leaves the small process.
#[test]
fn a_window_that_goes_leaves_the_icon() {
    let Some(mut w) = World::new("window") else { return };
    w.settings(r#","auto_update_self":false,"auto_update_runtime":false"#);
    let (conn, s) = x11rb::connect(Some(&w.eye.display)).unwrap();
    let root = conn.setup().roots[s].root;
    let atom = |n: &str| conn.intern_atom(false, n.as_bytes()).unwrap().reply().unwrap().atom;
    for (minimised, stays) in [(false, true), (true, true), (false, false)] {
        let mut c = w.pogue(&[]);
        // (nothing of the internet's either)
        if !stays {
            // (as in Steam's Game Mode)
            c.env("XDG_CURRENT_DESKTOP", "gamescope");
        }
        c.env("POGUE_TEST_FASTER", "1").env("LIBGL_ALWAYS_SOFTWARE", "1").env("ALL_PROXY", "http://127.0.0.1:9");
        let child = c.spawn().unwrap();
        let pid = child.id() as i32;
        w.first = Some(child);
        let window = w.window(&conn, root);
        // (what the window manager does while it opens isn't the player's)
        std::thread::sleep(Duration::from_secs(4));
        assert_eq!(w.processes("--background"), Vec::<i32>::new());
        if minimised {
            conn.change_property32(PropMode::REPLACE, window, atom("_NET_WM_STATE"), AtomEnum::ATOM, &[atom("_NET_WM_STATE_HIDDEN")]).unwrap();
            conn.sync_all();
            std::thread::sleep(Duration::from_secs(3));
            assert!(conn.get_window_attributes(window).unwrap().reply().is_ok() && w.processes("--background").is_empty());
        }
        {
            let e = ClientMessageEvent::new(32, window, atom("WM_PROTOCOLS"), [atom("WM_DELETE_WINDOW"), x11rb::CURRENT_TIME, 0, 0, 0]);
            conn.send_event(false, window, EventMask::NO_EVENT, e).unwrap();
        }
        conn.sync_all();
        if !stays {
            assert!(w.ended());
            assert!(!w.there() && w.processes("--background").is_empty());
            continue;
        }
        wait("only the icon is left", || w.processes("--background") == [pid] && w.there());
        assert!(conn.get_window_attributes(window).unwrap().reply().is_err());
        assert!(w.pogue(&["--quit"]).status().unwrap().success());
        w.ended();
    }
}

/// Whatever comes while the window becomes the small process, or that one the window, is heard: there is always one Pogue, and
/// `--quit` ends it.
#[test]
fn nothing_is_lost_between_two_of_them() {
    let Some(mut w) = World::new("between") else { return };
    w.settings(r#","auto_update_self":false,"auto_update_runtime":false"#);
    let (conn, s) = x11rb::connect(Some(&w.eye.display)).unwrap();
    let root = conn.setup().roots[s].root;
    let atom = |n: &str| conn.intern_atom(false, n.as_bytes()).unwrap().reply().unwrap().atom;
    let pogue = |w: &World, args: &[&str]| {
        let mut c = w.pogue(args);
        c.env("POGUE_TEST_FASTER", "1").env("LIBGL_ALWAYS_SOFTWARE", "1").env("ALL_PROXY", "http://127.0.0.1:9");
        c
    };
    let close = |window: u32| {
        let e = ClientMessageEvent::new(32, window, atom("WM_PROTOCOLS"), [atom("WM_DELETE_WINDOW"), x11rb::CURRENT_TIME, 0, 0, 0]);
        conn.send_event(false, window, EventMask::NO_EVENT, e).unwrap();
        conn.sync_all();
    };
    // (from the moment the display has lost the window, which is a little before the one program becomes the other)
    let gone = |window: u32| wait("the window goes", || conn.get_window_attributes(window).unwrap().reply().is_err());
    for after in [0, 5, 15, 40, 100, 250] {
        let child = pogue(&w, &[]).spawn().unwrap();
        let pid = child.id() as i32;
        w.first = Some(child);
        let window = w.window(&conn, root);
        std::thread::sleep(Duration::from_secs(1));
        close(window);
        gone(window);
        std::thread::sleep(Duration::from_millis(after));
        // another start brings the window back, and is no second Pogue
        let mut second = pogue(&w, &["pogue://show/win:kites"]).spawn().unwrap();
        let mut over = None;
        wait("the second start is over", || { over = second.try_wait().unwrap(); over.is_some() });
        assert!(over.unwrap().success());
        eprintln!("the second start, after {after} ms");
        let window = w.window(&conn, root);
        assert!(w.first.as_mut().unwrap().try_wait().unwrap().is_none() && std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| !c.ends_with(b"--background\0")), "{after}");
        std::thread::sleep(Duration::from_secs(1));
        close(window);
        gone(window);
        std::thread::sleep(Duration::from_millis(after));
        assert!(w.pogue(&["--quit"]).status().unwrap().success(), "{after}");
        // (it has waited for that)
        assert!(w.first.as_mut().unwrap().try_wait().unwrap().is_some(), "{after}");
        assert!(w.ended() && !w.there(), "{after}");
    }
    // nobody there is as good; one that doesn't answer isn't
    assert!(w.pogue(&["--quit"]).status().unwrap().success());
    w.start();
    let pid = w.first.as_ref().unwrap().id() as i32;
    unsafe { libc::kill(pid, libc::SIGSTOP) };
    assert_eq!(w.pogue(&["--quit"]).env("POGUE_TEST_QUIT_SECS", "2").status().unwrap().code(), Some(1));
    unsafe { libc::kill(pid, libc::SIGCONT) };
    // (it hears it now)
    assert!(w.ended());
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev never updates by itself")]
fn a_new_pogue_takes_its_place() {
    let Some(mut w) = World::new("self") else { return };
    let exe = w.data("bin/pogue");
    let old = std::fs::metadata(&exe).unwrap().len();
    // one that ends at once, and one that never gets anywhere: tried once each
    w.new_pogue("90.1.0", "exit 1");
    w.start();
    wait("the first", || w.news().contains("90.1.0"));
    w.later();
    w.new_pogue("90.2.0", "exec sleep 60");
    wait("the second", || w.news().contains("90.2.0"));
    w.later();
    assert!(w.there() && std::fs::metadata(&exe).unwrap().len() == old && !w.data("bin/.pogue.quiet").exists());
    assert_eq!(std::fs::read_to_string(w.dir.join("tries")).unwrap(), "90.1.0 --background\n90.2.0 --background\n");
    // one that isn't what it says, and one that was damaged on its way
    w.release("pogue", "v90.3.0", "pogue-x86_64", b"#!/bin/sh\necho pogue 1.0.0\n", 9);
    wait("the third", || w.news().contains("90.3.0"));
    w.new_pogue("90.4.0", "exit 1");
    w.put("/pogue/v90.4.0/pogue-x86_64", b"something else");
    wait("the fourth", || w.news().contains("90.4.0"));
    assert!(w.there() && std::fs::metadata(&exe).unwrap().len() == old && !std::fs::read_to_string(w.dir.join("tries")).unwrap().contains("90.4.0"));
    // skipped by the player, and switched off
    w.settings(r#","skipped_self_version":"v91.0.0""#);
    w.new_pogue("91.0.0", "exit 1");
    w.later();
    w.settings(r#","auto_update_self":false"#);
    w.later();
    assert!(!std::fs::read_to_string(w.dir.join("tries")).unwrap().contains("91.0.0") && w.asked("/pogue/v91.0.0/pogue-x86_64") == 0);
    // a good one
    // (what runs then is this version still, and would do it again)
    let off = &ours(r#"echo '{"network_visible":false,"auto_update_self":false}' > "$HOME/.config/pogue/settings.json""#);
    w.new_pogue("92.0.0", &format!("{off}\nexec {} \"$@\"", w.dir.join("real/pogue").display()));
    w.settings("");
    wait("the new one", || std::fs::metadata(&exe).unwrap().len() < 1000);
    wait("the old one is gone", || w.first.as_mut().unwrap().try_wait().unwrap().is_some());
    let said = Command::new(&exe).arg("--version").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&said.stdout), "pogue 92.0.0\n");
    assert_eq!(w.processes("--background").len(), 1);
    assert!(w.there() && !w.data("bin/.pogue.quiet").exists() && w.news().contains("Pogue 92.0.0"));
    w.eye.nothing();
}

/// The packed file of a release that has one, and the small one that makes the new Pogue from the one that runs.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev never updates by itself")]
fn a_new_pogue_comes_small() {
    use common::releases::{delta, sum};
    let Some(mut w) = World::new("small") else { return };
    let exe = w.data("bin/pogue");
    let own = std::fs::read(&exe).unwrap();
    w.start();
    // `more`: other files of the release, and what its list says of them
    let release = |version: &str, new: &[u8], more: &[(&str, &[u8])]| {
        let (tag, name) = (format!("v{version}"), "pogue-x86_64");
        let at = |f: &str| format!("/geoffwoollams/pogue/releases/download/{tag}/{f}");
        let mut assets = Vec::new();
        let mut sums = String::new();
        for (f, data) in [(name, new)].iter().chain(more) {
            w.put(&at(f), data);
            sums += &format!("{}  {f}\n", sum(data));
            assets.push(serde_json::json!({ "name": f, "browser_download_url": format!("http://127.0.0.1:{}{}", w.port, at(f)), "size": data.len() }));
        }
        for (f, text) in [("SHA256SUMS".to_string(), sums), (format!("{name}.sha256"), format!("{}  {name}\n", sum(new)))] {
            w.put(&at(&f), text.as_bytes());
            assets.push(serde_json::json!({ "name": f, "browser_download_url": format!("http://127.0.0.1:{}{}", w.port, at(&f)), "size": 100 }));
        }
        w.put("/repos/geoffwoollams/pogue/releases/latest", serde_json::json!({ "tag_name": tag, "assets": assets }).to_string().as_bytes());
        [name.to_string(), format!("{name}.xz"), format!("{name}.from-v{}.delta", env!("CARGO_PKG_VERSION"))].map(|f| at(&f))
    };
    let program = |version: &str, then: &str| [format!("#!/bin/sh\n[ \"$1\" = --version ] && {{ echo pogue {version}; exit; }}\necho \"{version}\" >> \"$HOME/tries\"\n{then}\nexit\n").as_bytes(), &own].concat();
    let first = program("91.0.0", "exit 1");
    std::fs::write(w.dir.join("new"), &first).unwrap();
    let packed = Command::new("xz").args(["-0", "-T0", "-c"]).arg(w.dir.join("new")).output().unwrap().stdout;
    let files = release("91.0.0", &first, &[("pogue-x86_64.xz", &packed)]);
    // (what runs then is this version still, and would do it again)
    let off = &ours(r#"echo '{"network_visible":false,"auto_update_self":false}' > "$HOME/.config/pogue/settings.json""#);
    let second = program("92.0.0", &format!("{off}\nexec {} \"$@\"", w.dir.join("real/pogue").display()));
    let small = delta((concat!("v", env!("CARGO_PKG_VERSION")), "v92.0.0"), &own, &second);
    assert!(small.len() < 5000);
    let next = || release("92.0.0", &second, &[("pogue-x86_64.xz", &packed), (&format!("pogue-x86_64.from-v{}.delta", env!("CARGO_PKG_VERSION")), &small)]);
    wait("the packed one", || w.news().contains("91.0.0"));
    // (on a busy computer the next look may be due before the first one is over: it gets it once more)
    assert_eq!(files.each_ref().map(|f| w.asked(f) > 0), [false, true, false]);
    let files = next();
    wait("the new one", || std::fs::metadata(&exe).unwrap().len() == second.len() as u64);
    wait("the old one is gone", || w.first.as_mut().unwrap().try_wait().unwrap().is_some());
    assert!(std::fs::read(&exe).unwrap() == second);
    // (the first of these is asked how large it is)
    assert_eq!((w.asked(&files[1]), w.asked(&files[0]) <= 1, w.asked(&files[2]) >= 1), (0, true, true));
    assert_eq!(std::fs::read_to_string(w.dir.join("tries")).unwrap(), "91.0.0\n92.0.0\n");
    assert!(std::fs::read_dir(w.data("given")).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().starts_with('.')));
    w.eye.nothing();
}

/// Without a window, with one, and before a game that Steam starts: nothing that games run on is touched before the new Pogue is
/// there, and that one then does it.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev never updates by itself")]
fn a_new_pogue_comes_before_what_games_run_on() {
    for (name, args) in [("quiet", ["--background"].as_slice()), ("window", &[]), ("steam", &["--run", "win:kites"])] {
        let Some(mut w) = World::new(&format!("order-{name}")) else { return };
        w.wine(&["kites"]);
        std::fs::write(w.data("state.json"), r#"{"tutorial_done":true}"#).unwrap();
        w.new_wine("12.0-pogue2");
        // (what runs then is this version still, and would do it again)
        let off = &ours(r#"echo '{"gamertag":"Ana","network_visible":false,"auto_update_self":false,"skipped_self_version":"v92.0.0"}' > "$HOME/.config/pogue/settings.json""#);
        let tag = &ours("cat \"$HOME/.local/share/pogue/runners/wine-pogue/INSTALLED_TAG\" >> \"$HOME/first\"");
        w.new_pogue("92.0.0", &format!("{tag}\n{off}\nexec {} \"$@\"", w.dir.join("real/pogue").display()));
        w.first = Some(w.pogue(args).env("LIBGL_ALWAYS_SOFTWARE", "1").env_remove("WAYLAND_DISPLAY").spawn().unwrap());
        wait(&format!("the new Pogue, {name}"), || std::fs::read_to_string(w.dir.join("first")).is_ok_and(|t| t.ends_with('\n')));
        assert_eq!(std::fs::read_to_string(w.dir.join("first")).unwrap(), "12.0-pogue1\n", "{name}");
        wait(&format!("the new wine-pogue, {name}"), || w.tag() == "12.0-pogue2");
        assert_eq!(std::fs::read_to_string(w.dir.join("tries")).unwrap().lines().count(), 1, "{name}");
        std::fs::write(w.dir.join("over"), "").unwrap();
    }
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev never updates by itself")]
fn wine_pogue_and_the_prefixes_are_updated() {
    let Some(mut w) = World::new("wine") else { return };
    w.wine(&["kites", "boats", "trains"]);
    // somebody plays: nothing happens until that is over
    let mut game = w.play("kites");
    wait("the game runs", || w.updates() == ["game 1000000000"]);
    w.new_wine("12.0-pogue2");
    w.start();
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!((w.tag().as_str(), w.updates().len()), ("12.0-pogue1", 1));
    // nor while a setup runs
    let setup = w.data("runners/wine-pogue/bin/setup");
    std::fs::copy("/bin/bash", &setup).unwrap();
    let mut setup = Command::new(setup).args(["-c", "read"]).stdin(Stdio::piped()).spawn().unwrap();
    std::fs::write(w.dir.join("over"), "").unwrap();
    game.wait().unwrap();
    std::fs::remove_file(w.dir.join("over")).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!((w.tag().as_str(), w.updates().len()), ("12.0-pogue1", 1));
    std::fs::write(w.dir.join("slow"), "").unwrap();
    setup.kill().unwrap();
    setup.wait().unwrap();
    wait("the first prefix", || w.updates().len() == 2);
    assert_eq!(w.tag(), "12.0-pogue2");
    let first = w.updates()[1].split(' ').nth(1).unwrap().to_string();
    assert!(w.updates()[1].ends_with(" 19"), "{:?}", w.updates());
    // a game in this very prefix waits for it, and the others for the game
    let mut game = w.play(&first);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(w.updates().len(), 2);
    std::fs::remove_file(w.dir.join("slow")).unwrap();
    wait("the game runs", || w.updates().last().is_some_and(|l| l == "game 1500000000"));
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(w.updates()[2..], [format!("end {first}"), "game 1500000000".into()]);
    std::fs::write(w.dir.join("slow"), "").unwrap();
    std::fs::write(w.dir.join("over"), "").unwrap();
    game.wait().unwrap();
    // it is killed in the middle of the next one, and goes on with that
    wait("the second prefix", || w.updates().len() == 5);
    let second = w.updates()[4].split(' ').nth(1).unwrap().to_string();
    let helper = w.processes("--quiet-updates");
    assert_eq!(helper.len(), 1);
    unsafe { libc::kill(helper[0], libc::SIGKILL) };
    assert!(!w.current(&second));
    std::fs::remove_file(w.dir.join("slow")).unwrap();
    wait("all of them", || ["kites", "boats", "trains"].iter().all(|n| w.current(n)));
    assert_eq!(w.updates().iter().filter(|l| l.starts_with(&format!("begin {second} "))).count(), 2);
    assert!(!w.updates().iter().any(|l| l == "a window"));
    w.later();
    let n = w.updates().len();
    w.later();
    assert_eq!(w.updates().len(), n, "done once");
    assert!(w.news().contains("wine-12.0-pogue2") && w.there());
    assert!(!std::fs::read_dir(w.dir.join(ours(".cache/pogue"))).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("runner-download")));
    w.eye.nothing();
}

/// With a prefix for each game, only the ones they share are updated beforehand; the others as their game starts, or all where
/// Settings asks for that.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev never updates by itself")]
fn a_games_own_prefix_waits_for_its_game() {
    let Some(mut w) = World::new("own") else { return };
    w.wine(&["shared", "kites", "boats"]);
    let saves = ["kites", "boats"].map(|n| (n, w.prefix(n).join("drive_c/save")));
    saves.iter().for_each(|(n, save)| std::fs::write(save, n).unwrap());
    w.settings(r#","own_prefixes":true"#);
    w.new_wine("12.0-pogue2");
    w.first = Some(w.pogue(&["--background"]).spawn().unwrap());
    wait("the shared one", || w.current("shared"));
    w.later();
    w.later();
    let begun = || w.updates().iter().filter(|l| l.starts_with("begin ")).count();
    assert!(begun() == 1 && !w.current("kites") && !w.current("boats"), "{:?}", w.updates());
    // one of them starts: that one is brought up to date first, and nothing else
    let mut game = w.play("kites");
    wait("the game runs", || w.updates().last().is_some_and(|l| l == "game 1500000000"));
    std::fs::write(w.dir.join("over"), "").unwrap();
    game.wait().unwrap();
    w.later();
    assert!(begun() == 2 && w.current("kites") && !w.current("boats"), "{:?}", w.updates());
    // all at once is asked for: also after the shared ones were gone through
    w.settings(r#","own_prefixes":true,"update_prefixes_now":true"#);
    wait("the last one", || w.current("boats"));
    assert_eq!(begun(), 3);
    assert!(saves.iter().all(|(n, save)| std::fs::read_to_string(save).unwrap() == *n));
    // (only who waits for a game sees Wine's window that says so)
    let all = w.updates();
    let shown: Vec<_> = all.windows(2).filter(|l| l[0] == "a window").map(|l| l[1].as_str()).collect();
    assert_eq!(shown, ["begin kites 0"], "{all:?}");
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev never updates by itself")]
fn what_goes_wrong_leaves_everything_as_it_was() {
    let Some(mut w) = World::new("wrong") else { return };
    w.wine(&["kites"]);
    // switched off
    w.settings(r#","auto_update_runtime":false,"auto_update_self":false"#);
    w.new_wine("12.0-pogue2");
    w.start();
    w.later();
    assert_eq!((w.asked("/wine-pogue/12.0-pogue2/wine-pogue-x86_64.tar.xz"), w.tag().as_str(), w.news().as_str()), (0, "12.0-pogue1", ""));
    // a version of Pogue's that the player didn't want
    w.new_pogue("0.9.1", "exit 1");
    w.settings(r#","auto_update_runtime":false,"skipped_self_version":"v0.9.1""#);
    w.later();
    assert_eq!((w.asked("/pogue/v0.9.1/pogue-x86_64"), w.news().as_str()), (0, ""));
    w.release("pogue", "v0.0.1", "pogue-x86_64", b"", 0);
    // damaged on its way
    w.put("/wine-pogue/12.0-pogue2/wine-pogue-x86_64.tar.xz", b"half of it");
    w.settings("");
    wait("it is told", || w.news().contains("wine-12.0-pogue2"));
    // no room for it
    w.release("wine-pogue", "12.0-pogue3", "wine-pogue-x86_64.tar.xz", b"x", 1 << 58);
    wait("it is told", || w.news().contains("wine-12.0-pogue3"));
    assert_eq!(w.asked("/wine-pogue/12.0-pogue3/wine-pogue-x86_64.tar.xz"), 0);
    // nothing answers
    let all = std::mem::take(&mut w.shelf.lock().unwrap().files);
    w.later();
    assert!(w.there() && w.tag() == "12.0-pogue1" && w.updates().is_empty());
    let left: Vec<_> = std::fs::read_dir(w.data("runners")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["wine-pogue"]);
    // and then it goes on
    w.shelf.lock().unwrap().files = all;
    w.new_wine("12.0-pogue4");
    wait("the new one", || w.tag() == "12.0-pogue4" && w.current("kites"));
    let mut said = String::new();
    let _ = std::fs::File::open(w.data("quiet-updates.json")).and_then(|mut f| f.read_to_string(&mut said));
    assert!(said.contains("wine-12.0-pogue4"), "{said}");
    w.eye.nothing();
}

/// The same with a real wine-pogue (POGUE_TEST_REAL_RUNNER, its archive), a small Windows program (POGUE_TEST_REAL_GAME) and a
/// real Pogue of a newer version (POGUE_TEST_REAL_POGUE and _VERSION).
#[test]
#[ignore = "needs a runner"]
fn with_a_real_wine() {
    let var = |n: &str| std::env::var(format!("POGUE_TEST_REAL_{n}")).unwrap();
    let Some(mut w) = World::new("real") else { return };
    let to = w.data("runners/wine-pogue");
    std::fs::create_dir_all(&to).unwrap();
    assert!(Command::new("tar").arg("-xJf").arg(var("RUNNER")).arg("-C").arg(&to).arg("--strip-components=1").status().unwrap().success());
    std::fs::write(to.join("INSTALLED_TAG"), "12.0-rc3-pogue1\n").unwrap();
    // (an older one: what a prefix was made with is this file's time)
    assert!(Command::new("touch").args(["-d", "2026-06-01"]).arg(to.join("share/wine/wine.inf")).status().unwrap().success());
    let names = ["kites", "boats", "trains"];
    std::fs::create_dir_all(w.data("windows")).unwrap();
    let begun = Instant::now();
    let made: Vec<Child> = names.iter().map(|n| {
        let prefix = w.data("prefixes/apps").join(n);
        std::fs::create_dir_all(&prefix).unwrap();
        let mut c = w.pogue(&[]);
        let env: Vec<_> = c.get_envs().filter_map(|(k, v)| Some((k.to_owned(), v?.to_owned()))).collect();
        c = Command::new(to.join("bin/wineboot"));
        c.arg("-u").env_clear().envs(env).env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY").env("WINEPREFIX", &prefix).env("WINEBOOT_HIDE_DIALOG", "1").env("WINEDLLOVERRIDES", "mscoree,mshtml=");
        c.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
    }).collect();
    made.into_iter().for_each(|mut c| assert!(c.wait().unwrap().success()));
    let apps = w.data("prefixes/apps");
    let stamp = |n: &str| apps.join(n).join(".update-timestamp");
    for n in names {
        let prefix = w.data("prefixes/apps").join(n);
        wait("the registry is written", || prefix.join("system.reg").exists());
        let exe = prefix.join("drive_c/game.exe");
        std::fs::copy(var("GAME"), &exe).unwrap();
        let game = serde_json::json!({ "id": n, "title": n, "exe": exe, "prefix": prefix, "kind": "Windows", "runner": "WinePogue" });
        std::fs::write(w.data("windows").join(format!("{n}.json")), game.to_string()).unwrap();
    }
    std::thread::sleep(Duration::from_secs(3));
    let old = || names.iter().for_each(|n| std::fs::write(stamp(n), "1000000000\n").unwrap());
    let inf = to.join("share/wine/wine.inf");
    let time = || std::fs::metadata(&inf).map(|m| std::os::unix::fs::MetadataExt::mtime(&m).to_string()).unwrap_or_default();
    let done = |n: &str| std::fs::read_to_string(stamp(n)).is_ok_and(|t| t.trim() == time()) && !stamp(n).with_file_name(".pogue-updating").exists();
    assert!(names.iter().all(|n| done(n)));
    eprintln!("made: {:?}", begun.elapsed());
    let file = std::fs::read(var("RUNNER")).unwrap();
    w.release("wine-pogue", "12.0-rc3-pogue2", "wine-pogue-runner-x86_64.tar.xz", &file, file.len() as u64);
    w.first = Some(w.pogue(&["--background"]).spawn().unwrap());
    let begun = Instant::now();
    let long = |what: &str, done: &dyn Fn() -> bool| {
        while !done() {
            assert!(begun.elapsed() < Duration::from_secs(400), "waited in vain: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!("{what}: {:?}", begun.elapsed());
    };
    long("the runner", &|| w.tag() == "12.0-rc3-pogue2");
    for n in 1..=3 {
        long(&format!("{n} prefixes"), &|| names.iter().filter(|n| done(n)).count() >= n);
    }
    // Pogue itself killed in the middle of one, then started again; and a game that starts in the middle of the next
    std::thread::sleep(Duration::from_secs(2));
    assert!(w.pogue(&["--quit"]).status().unwrap().success());
    w.ended();
    old();
    std::fs::remove_file(w.data("prefixes-updated")).unwrap();
    w.first = Some(w.pogue(&["--background"]).spawn().unwrap());
    let at = || names.iter().copied().find(|n| stamp(n).with_file_name(".pogue-updating").exists());
    long("one is begun", &|| at().is_some());
    let first = at().unwrap();
    std::thread::sleep(Duration::from_millis(700));
    for p in w.processes("--background").into_iter().chain(w.processes("--quiet-updates")) {
        unsafe { libc::kill(p, libc::SIGKILL) };
    }
    w.ended();
    w.first = Some(w.pogue(&["--background"]).spawn().unwrap());
    long("the next is begun", &|| at().is_some_and(|n| n != first));
    assert!(done(first));
    let own = at().unwrap();
    // (from here a window is the game's)
    assert_eq!(*w.eye.seen.lock().unwrap(), Vec::<String>::new());
    let began = Instant::now();
    let mut game = w.play(own);
    let runs = || std::fs::read_dir("/proc").unwrap().flatten().any(|e| std::fs::read(e.path().join("cmdline")).is_ok_and(|c| String::from_utf8_lossy(&c).to_lowercase().contains("game.exe"))
        && std::fs::read(e.path().join("environ")).is_ok_and(|c| String::from_utf8_lossy(&c).contains(&*w.dir.to_string_lossy())) && !std::fs::read_link(e.path().join("exe")).is_ok_and(|x| x.ends_with("pogue")));
    long("the game runs", &runs);
    eprintln!("the game started after {:?}", began.elapsed());
    assert!(done(own));
    std::thread::sleep(Duration::from_secs(3));
    assert!(runs() && at().is_none() && names.iter().filter(|n| done(n)).count() == 2);
    unsafe { libc::kill(game.id() as i32, libc::SIGTERM) };
    game.wait().unwrap();
    wait("the game is over", || !runs());
    eprintln!("seen while the game ran: {:?}", std::mem::take(&mut *w.eye.seen.lock().unwrap()));
    w.eye.back();
    long("all of them", &|| names.iter().all(|n| done(n)));
    let new = std::fs::read(var("POGUE")).unwrap();
    w.release("pogue", &format!("v{}", var("VERSION")), "pogue-x86_64", &new, new.len() as u64);
    let version = || String::from_utf8_lossy(&Command::new(w.data("bin/pogue")).arg("--version").output().unwrap().stdout).trim().to_string();
    long("the new Pogue", &|| version() == format!("pogue {}", var("VERSION")) && w.processes("--background").len() == 1 && w.there());
    w.eye.nothing();
}
