//! What a game's `--run` process has done outside the game's view of the disk (layer.rs): it keeps the events and reports for the
//! owner's desk, and asks the desktop's services for what games ask them for elsewhere, as a game in a layer doesn't reach them.
//!
//! A small process of its own, started before the view is made. It ends with the one that started it.
use super::{held, station_dir};
use pogue_arcade_protocol::{events, reports};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::os::fd::{FromRawFd, IntoRawFd};
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Serialize, Deserialize)]
enum Ask {
    Event(events::What),
    Report { title: String, crashed: bool, json: String },
    /// The game runs, as this process.
    Runs { pid: i32, gamemode: bool },
}
type Said = Result<(), String>;

/// The way to it, in the process that started it.
static KEEPER: OnceLock<Mutex<UnixStream>> = OnceLock::new();
/// The game is one with GameMode.
static GAMEMODE: AtomicBool = AtomicBool::new(false);

/// Start it: before the first thread, and before the view.
pub(super) fn start() -> io::Result<()> {
    let (ours, theirs) = UnixStream::pair()?;
    match unsafe { libc::fork() } {
        -1 => return Err(io::Error::last_os_error()),
        0 => unsafe {
            // (nobody's child: the game's process may wait for all of its own)
            match libc::fork() {
                0 => {}
                n => libc::_exit((n < 0) as i32),
            }
            libc::setsid();
            let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
            let fd = theirs.into_raw_fd();
            // (not the other end either, or it would never hear that this is over)
            if null < 0 || libc::dup2(null, 0) < 0 || libc::dup2(null, 1) < 0 || (fd != 3 && libc::dup2(fd, 3) < 0) {
                libc::_exit(1);
            }
            libc::syscall(libc::SYS_close_range, 4, libc::c_uint::MAX, 0);
            libc::fcntl(3, libc::F_SETFD, libc::FD_CLOEXEC);
            serve(UnixStream::from_raw_fd(3));
            libc::_exit(0)
        },
        child => {
            let mut status = 0;
            while unsafe { libc::waitpid(child, &mut status, 0) } < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {}
            if status != 0 {
                return Err(io::Error::other("no second process")); // not translated: for the log
            }
        }
    }
    let _ = KEEPER.set(Mutex::new(ours));
    Ok(())
}

fn send(s: &mut UnixStream, what: &impl Serialize) -> io::Result<()> {
    let b = serde_json::to_vec(what)?;
    s.write_all(&(b.len() as u32).to_ne_bytes())?;
    s.write_all(&b)
}
fn hear<T: for<'a> Deserialize<'a>>(s: &mut UnixStream) -> io::Result<T> {
    let mut n = [0; 4];
    s.read_exact(&mut n)?;
    let mut b = vec![0; u32::from_ne_bytes(n) as usize];
    s.read_exact(&mut b)?;
    Ok(serde_json::from_slice(&b)?)
}

fn serve(mut s: UnixStream) {
    while let Ok(ask) = hear::<Ask>(&mut s) {
        let said = match ask {
            Ask::Runs { pid, gamemode } => {
                // (the desktop may take its time)
                std::thread::spawn(move || runs(pid, gamemode));
                Ok(())
            }
            ask => keep(ask),
        };
        if send(&mut s, &said).is_err() {
            break;
        }
    }
}

fn keep(ask: Ask) -> Said {
    match ask {
        Ask::Event(what) => events::keep(&station_dir(), what),
        Ask::Report { title, crashed, json } => reports::keep(&station_dir(), &title, crashed, json.as_bytes()),
        Ask::Runs { .. } => Ok(()),
    }
}

/// The screen stays on until this process ends, and GameMode is on for as long as the game's does.
fn runs(pid: i32, gamemode: bool) {
    if gamemode {
        let _ = Command::new("gamemoded").arg(format!("-r{pid}")).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    const SAVER: &str = "org.freedesktop.ScreenSaver";
    let Ok(bus) = zbus::blocking::Connection::session() else { return };
    if bus.call_method(Some(SAVER), "/org/freedesktop/ScreenSaver", Some(SAVER), "Inhibit", &("Pogue", "A game is running")).is_ok() {
        // (it holds for as long as the connection does)
        std::mem::forget(bus);
    }
}

/// Have it done there, or here where nothing is hidden.
fn ask(what: Ask) -> Said {
    let Some(k) = KEEPER.get() else { return keep(what) };
    let mut k = held(k);
    send(&mut k, &what).and_then(|()| hear(&mut k)).map_err(|e| e.to_string())?
}

pub(super) fn event(what: events::What) -> Said {
    ask(Ask::Event(what))
}
pub(super) fn report(title: &str, crashed: bool, json: String) -> Said {
    ask(Ask::Report { title: title.into(), crashed, json })
}

/// Whether the game of this process doesn't reach the desktop's services. `gamemode`: it is to have GameMode then, once it runs.
pub fn instead(gamemode: bool) -> bool {
    let is = KEEPER.get().is_some();
    if is && gamemode {
        GAMEMODE.store(true, Ordering::Relaxed);
    }
    is
}

/// The game of this process runs.
pub fn runs_now(pid: i32) {
    if KEEPER.get().is_some() {
        let _ = ask(Ask::Runs { pid, gamemode: GAMEMODE.load(Ordering::Relaxed) });
    }
}
