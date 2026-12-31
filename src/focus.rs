//! Bringing a running game's window to the front (Focus, beside Stop, `pogue --focus`, and once when a game starts):
//! after it was minimised, hidden behind other windows, or left behind the desktop's panel. Games are X11 windows
//! (Wine's, also under XWayland), so the game's windows are found from their _NET_WM_PID among the window manager's
//! list, and the topmost is activated with _NET_ACTIVE_WINDOW as a pager would (source 2), which window managers
//! honour from another program and which also restores a minimised window. It is checked, and asked again, until the
//! window manager says the window is the active one.
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt, CreateWindowAux, EventMask, StackMode, Window, WindowClass};
use x11rb::rust_connection::RustConnection;

/// A process's process group, and whether it runs in Wine prefix `prefix`.
pub fn pgid_of(pid: u32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // pid (comm) state ppid pgrp ...: after the last ')', as comm may hold spaces and parentheses
    stat.rsplit_once(')')?.1.split_whitespace().nth(2)?.parse().ok()
}

pub fn in_prefix(pid: u32, prefix: &std::path::Path) -> bool {
    let Ok(env) = std::fs::read(format!("/proc/{pid}/environ")) else { return false };
    let want = format!("WINEPREFIX={}", prefix.display());
    env.split(|&b| b == 0).any(|v| v == want.as_bytes() || v == format!("{want}/").as_bytes())
}

/// The game: its process group, and its prefix for the windows of a Wine process it handed its program to (Windows 3.x
/// and DOS games share one winevdm in their prefix, which may have been started by an earlier game).
pub struct Game<'a> {
    pub pgid: i32,
    pub prefix: Option<&'a std::path::Path>,
}

struct X {
    conn: RustConnection,
    root: Window,
    stacking: u32,
    active: u32,
    wm_pid: u32,
}

impl X {
    fn connect() -> Option<X> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[screen].root;
        let atom = |n: &str| conn.intern_atom(false, n.as_bytes()).ok()?.reply().ok().map(|r| r.atom);
        let (stacking, active, wm_pid) = (atom("_NET_CLIENT_LIST_STACKING")?, atom("_NET_ACTIVE_WINDOW")?, atom("_NET_WM_PID")?);
        Some(X { conn, root, stacking, active, wm_pid })
    }

    fn window_list(&self, root_prop: u32) -> Vec<Window> {
        self.conn.get_property(false, self.root, root_prop, AtomEnum::WINDOW, 0, 4096).ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }

    fn pid(&self, w: Window) -> Option<u32> {
        self.conn.get_property(false, w, self.wm_pid, AtomEnum::CARDINAL, 0, 1).ok()?.reply().ok()?.value32()?.next()
    }

    /// The game's topmost window: its process group's, or else its prefix's (not another running game's).
    fn game_window(&self, game: &Game, others: &[i32]) -> Option<Window> {
        let windows = self.window_list(self.stacking);
        let owned: Vec<(Window, u32)> = windows.iter().filter_map(|&w| Some((w, self.pid(w)?))).collect();
        if let Some(&(w, _)) = owned.iter().rev().find(|(_, p)| pgid_of(*p) == Some(game.pgid)) {
            return Some(w);
        }
        let prefix = game.prefix?;
        owned.iter().rev()
            .find(|(_, p)| in_prefix(*p, prefix) && !pgid_of(*p).is_some_and(|g| others.contains(&g)))
            .map(|&(w, _)| w)
    }

    fn active_window(&self) -> Option<Window> {
        self.window_list(self.active).first().copied()
    }

    fn ask_to_close(&self, theirs: impl Fn(i32) -> bool) -> Option<bool> {
        let atom = |n: &str| self.conn.intern_atom(false, n.as_bytes()).ok()?.reply().ok().map(|r| r.atom);
        let (protocols, delete) = (atom("WM_PROTOCOLS")?, atom("WM_DELETE_WINDOW")?);
        let mut windows = self.window_list(self.stacking);
        if windows.is_empty() {
            // no window manager that lists them: they are the screen's own
            windows = self.conn.query_tree(self.root).ok()?.reply().ok()?.children;
        }
        let closes = |w: Window| {
            let r = self.conn.get_property(false, w, protocols, AtomEnum::ATOM, 0, 32).ok()?.reply().ok()?;
            let found = r.value32()?.any(|a| a == delete);
            Some(found)
        };
        let mut asked = false;
        for w in windows {
            if self.pid(w).is_some_and(|p| theirs(p as i32)) && closes(w) == Some(true) {
                let event = ClientMessageEvent::new(32, w, protocols, [delete, x11rb::CURRENT_TIME, 0, 0, 0]);
                asked |= self.conn.send_event(false, w, EventMask::NO_EVENT, event).is_ok();
            }
        }
        // (an answer means that the server has them all, before this connection goes)
        self.conn.get_input_focus().ok()?.reply().ok()?;
        Some(asked)
    }

    /// The freedesktop.org startup notification's "remove", in pieces of 20 bytes, the last with a zero at its end.
    fn say_started(&self, id: &str) -> Option<()> {
        let atom = |n: &str| self.conn.intern_atom(false, n.as_bytes()).ok()?.reply().ok().map(|r| r.atom);
        let (mut kind, more) = (atom("_NET_STARTUP_INFO_BEGIN")?, atom("_NET_STARTUP_INFO")?);
        let w = self.conn.generate_id().ok()?;
        self.conn.create_window(0, w, self.root, -100, -100, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new().override_redirect(1)).ok()?;
        let text = format!("remove: ID=\"{}\"\0", id.replace('\\', "\\\\").replace('"', "\\\""));
        for part in text.as_bytes().chunks(20) {
            let mut data = [0u8; 20];
            data[..part.len()].copy_from_slice(part);
            self.conn.send_event(false, self.root, EventMask::PROPERTY_CHANGE, ClientMessageEvent::new(8, w, kind, data)).ok()?;
            kind = more;
        }
        // (an answer means that the server has them all, before this connection goes)
        self.conn.get_input_focus().ok()?.reply().ok()?;
        Some(())
    }

    fn activate(&self, w: Window) {
        let event = ClientMessageEvent::new(32, w, self.active, [2u32, 0, 0, 0, 0]);
        let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, event);
        let _ = self.conn.configure_window(w, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let _ = self.conn.flush();
    }
}

static STARTED_AS: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// What the desktop calls this start of Pogue, kept for `started`: nothing that Pogue starts is that one.
pub fn keep_start() {
    *STARTED_AS.lock().unwrap() = std::env::var("DESKTOP_STARTUP_ID").ok().filter(|id| !id.is_empty());
    std::env::remove_var("DESKTOP_STARTUP_ID");
}

/// Tell the desktop that what it started is there. Until then it shows it as starting, and GNOME has no icon for it in its dock.
pub fn started() {
    let Some(id) = STARTED_AS.lock().unwrap().take() else { return };
    let _ = X::connect().and_then(|x| x.say_started(&id));
}

/// Ask the windows of these processes to close, as their X button would, so that a game can save. Whether there was one to ask.
pub fn ask_to_close(theirs: impl Fn(i32) -> bool) -> bool {
    X::connect().and_then(|x| x.ask_to_close(theirs)).unwrap_or(false)
}

/// Bring the game's window to the front, and wait (up to `wait`) until the window manager has made it the active
/// window, asking again every 150 ms. Whether it is active. `others`: the process groups of other running games.
pub fn focus_game(game: &Game, others: &[i32], wait: Duration) -> bool {
    let Some(x) = X::connect() else { return false };
    let until = Instant::now() + wait;
    loop {
        if let Some(w) = x.game_window(game, others) {
            if x.active_window() == Some(w) {
                return true;
            }
            x.activate(w);
            let asked = Instant::now();
            while asked.elapsed() < Duration::from_millis(150) {
                std::thread::sleep(Duration::from_millis(15));
                if x.active_window() == Some(w) {
                    return true;
                }
            }
        } else {
            std::thread::sleep(Duration::from_millis(50));
        }
        if Instant::now() >= until {
            return false;
        }
    }
}
