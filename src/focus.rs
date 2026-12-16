//! Bringing a running game's window to the front (Focus, beside Stop, `pogue --focus`, and once when a game starts):
//! after it was minimised, hidden behind other windows, or left behind the desktop's panel. Games are X11 windows
//! (Wine's, also under XWayland), so the game's windows are found from their _NET_WM_PID among the window manager's
//! list, and the topmost is activated with _NET_ACTIVE_WINDOW as a pager would (source 2), which window managers
//! honour from another program and which also restores a minimised window. It is checked, and asked again, until the
//! window manager says the window is the active one.
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt, EventMask, StackMode, Window};
use x11rb::rust_connection::RustConnection;

/// A process's process group, and whether it runs in Wine prefix `prefix`.
fn pgid_of(pid: u32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // pid (comm) state ppid pgrp ...: after the last ')', as comm may hold spaces and parentheses
    stat.rsplit_once(')')?.1.split_whitespace().nth(2)?.parse().ok()
}

fn in_prefix(pid: u32, prefix: &std::path::Path) -> bool {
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

    fn activate(&self, w: Window) {
        let event = ClientMessageEvent::new(32, w, self.active, [2u32, 0, 0, 0, 0]);
        let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, event);
        let _ = self.conn.configure_window(w, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let _ = self.conn.flush();
    }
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
