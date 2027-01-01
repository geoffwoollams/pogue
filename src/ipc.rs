//! One Pogue window at a time: a second start (opening a package file from the file manager, say) hands its
//! files to the running one over a Unix socket and exits.
//!
//! When Pogue becomes another program (its window the small process beside the clock, that one the window, either a new version),
//! the socket goes with it: what comes in between waits there, and is heard by what comes after.
use crate::paths;
use std::ffi::OsString;
use std::io::{BufRead, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub enum Message {
    Show,
    /// Files and folders given to another Pogue together: opened together, as if dropped at once.
    Open(Vec<PathBuf>),
    /// Select a game (by its app id): a pogue://show link.
    Select(String),
    /// `pogue --quit`.
    Quit,
    /// Another Pogue changed what is here.
    Changed,
}

/// What still came while the window was closing, for what comes after it. None: the window hears it itself.
static LATE: Mutex<Option<Vec<Message>>> = Mutex::new(None);

/// The window is going, and hears nothing any more. `rest`: what it hasn't looked at yet.
pub fn window_gone(rest: &Receiver<Message>) {
    // (locked first: what comes meanwhile waits, and is then kept)
    let mut late = LATE.lock().unwrap();
    late.get_or_insert_with(Vec::new).extend(rest.try_iter());
}

/// What came too late for the window. None: nothing. Err: `pogue --quit`. Ok: Pogue was started again, with these arguments.
/// `stays`: another program follows this one (`goes_along`), and hears what comes from now on.
pub fn late(stays: bool) -> Option<Result<Vec<OsString>, ()>> {
    if stays { hold() } else { end() }
    let mut late = LATE.lock().unwrap().take()?;
    late.retain(|m| !matches!(m, Message::Changed));
    if late.iter().any(|m| matches!(m, Message::Quit)) {
        return Some(Err(()));
    }
    (!late.is_empty()).then(|| Ok(late.into_iter().flat_map(Message::args).collect()))
}

impl Message {
    /// The same for a Pogue that is started with it.
    pub fn args(self) -> Vec<OsString> {
        match self {
            Message::Open(files) => files.into_iter().map(PathBuf::into_os_string).collect(),
            Message::Select(id) => vec![format!("pogue://show/{id}").into()],
            Message::Show | Message::Quit | Message::Changed => Vec::new(),
        }
    }
}

/// To the window, or kept if it is gone. False: nobody is there.
fn pass(tx: &Sender<Message>, m: Message) -> bool {
    match &mut *LATE.lock().unwrap() {
        Some(late) => {
            late.push(m);
            true
        }
        None => tx.send(m).is_ok(),
    }
}

/// Send the files to a running instance; true if there is one.
pub fn forward(files: &[PathBuf], select: Option<&str>) -> bool {
    let Ok(mut s) = UnixStream::connect(paths::runtime_socket()) else { return false };
    s.write_all(message(files, select).as_bytes()).is_ok()
}

/// What `forward` says, a line for each.
fn message(files: &[PathBuf], select: Option<&str>) -> String {
    let mut msg = String::from("SHOW\n");
    // (one with a line break or a tab in it would be read as more than it is)
    if let Some(id) = select.filter(|id| !id.contains(char::is_control)) {
        msg += &format!("SELECT\t{id}\n");
    }
    for f in files {
        // (a line each: a name with a line break in it can't be told)
        let f = f.display().to_string();
        if !f.contains('\n') {
            msg += &format!("OPEN\t{f}\n");
        }
    }
    msg
}

/// The same before a new version takes the window's place.
pub fn before_restart() -> Option<Result<Vec<OsString>, ()>> {
    OURS.lock().unwrap().as_ref()?;
    LATE.lock().unwrap().get_or_insert_with(Vec::new);
    late(true)
}

/// Ask the running instance to end; true if there is one.
pub fn ask_to_quit() -> bool {
    UnixStream::connect(paths::runtime_socket()).is_ok_and(|mut s| s.write_all(b"QUIT\n").is_ok())
}

/// How long `pogue --quit` waits: it may have to tell others first, or to end what it was in the middle of.
const QUIT_WAIT: Duration = Duration::from_secs(20);

/// End the running instance, and wait until it is gone. False: it is still there.
pub fn quit() -> bool {
    let most = if cfg!(debug_assertions) { std::env::var("POGUE_TEST_QUIT_SECS").ok().and_then(|s| s.parse().ok()).map_or(QUIT_WAIT, Duration::from_secs) } else { QUIT_WAIT };
    let until = Instant::now() + most;
    let mut gone = None;
    // (once more: a new version may have taken its place meanwhile)
    while let Ok(mut s) = UnixStream::connect(paths::runtime_socket()) {
        let pid = peer(&s);
        if pid.is_some() && pid == gone {
            // (a program that it started has the socket still)
            return true;
        }
        let _ = s.write_all(b"QUIT\n");
        let ended = match pid {
            Some(pid) => ends(pid, until),
            None => {
                std::thread::sleep(Duration::from_millis(100));
                Instant::now() < until
            }
        };
        if !ended {
            return false;
        }
        gone = pid;
    }
    true
}

/// The process that listens at the other end.
fn peer(s: &UnixStream) -> Option<i32> {
    let mut c = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let r = unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut c).cast(), &mut len) };
    (r == 0 && c.pid > 0).then_some(c.pid)
}

fn ends(pid: i32, until: Instant) -> bool {
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as RawFd;
    if fd < 0 {
        // it has ended already, or this Linux is older than that
        while unsafe { libc::kill(pid, 0) } == 0 {
            if Instant::now() > until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        return true;
    }
    let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
    ready(fd.as_raw_fd(), Some(until.saturating_duration_since(Instant::now())))
}

/// Wait until there is something to read. None: for as long as it takes.
fn ready(fd: RawFd, most: Option<Duration>) -> bool {
    let until = most.map(|m| Instant::now() + m);
    loop {
        let left = until.map_or(-1, |u| u.saturating_duration_since(Instant::now()).as_millis() as i32);
        let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        match unsafe { libc::poll(&mut p, 1, left) } {
            0 => return false,
            n if n > 0 => return true,
            _ if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
            _ => return false,
        }
    }
}

/// Tell the running instance that something was added or set by this one.
pub fn changed() {
    let _ = UnixStream::connect(paths::runtime_socket()).and_then(|mut s| s.write_all(b"CHANGED\n"));
}

pub fn listen(tx: Sender<Message>, wake: impl Fn() + Send + 'static) {
    hear(move |m| {
        let there = pass(&tx, m);
        if there {
            wake();
        }
        there
    });
}

/// Give everything that comes to `take`, which says whether anybody still listens to it.
pub fn hear(take: impl Fn(Message) -> bool + Send + 'static) {
    let Some((listener, file)) = HANDED.lock().unwrap().take().or_else(bind) else { return };
    let fd = listener.as_raw_fd();
    *OURS.lock().unwrap() = Some(Ours { listener, file, take: Box::new(take), held: false });
    std::thread::spawn(move || {
        while ready(fd, None) {
            match &*OURS.lock().unwrap() {
                Some(o) if !o.held => {
                    if !o.next() {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                _ => return,
            }
        }
    });
}

/// The socket this Pogue listens on.
struct Ours {
    listener: UnixListener,
    /// Its file: another Pogue may have put its own there since.
    file: File,
    take: Box<dyn Fn(Message) -> bool + Send>,
    /// Nothing is taken from it any more.
    held: bool,
}

/// A file's device and number on it.
type File = (u64, u64);

static OURS: Mutex<Option<Ours>> = Mutex::new(None);
/// The one the Pogue before this had.
static HANDED: Mutex<Option<(UnixListener, File)>> = Mutex::new(None);
const HANDED_VAR: &str = "POGUE_SOCKET";

fn file(p: &Path) -> Option<File> {
    std::fs::symlink_metadata(p).ok().map(|m| (m.dev(), m.ino()))
}

fn bind() -> Option<(UnixListener, File)> {
    let path = paths::runtime_socket();
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    // (in one step, so that there is always one: the one before is a leftover, or gives up its place)
    let new = path.with_file_name(format!("{}-{}.sock", paths::ID, std::process::id()));
    let _ = std::fs::remove_file(&new);
    let listener = UnixListener::bind(&new).ok()?;
    let _ = listener.set_nonblocking(true);
    let at = file(&new)?;
    if std::fs::rename(&new, &path).is_err() {
        let _ = std::fs::remove_file(&new);
        return None;
    }
    Some((listener, at))
}

impl Ours {
    /// Take what one other Pogue says. False: there is none.
    fn next(&self) -> bool {
        let Ok((stream, _)) = self.listener.accept() else { return false };
        let _ = stream.set_nonblocking(false);
        // (one that says nothing keeps nobody from ending)
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut open = Vec::new();
        for line in std::io::BufReader::new(stream).lines().map_while(Result::ok) {
            let m = if line == "SHOW" {
                Message::Show
            } else if line == "QUIT" {
                Message::Quit
            } else if line == "CHANGED" {
                Message::Changed
            } else if let Some(id) = line.strip_prefix("SELECT\t") {
                Message::Select(id.to_string())
            } else if let Some(p) = line.strip_prefix("OPEN\t") {
                open.push(PathBuf::from(p));
                continue;
            } else {
                continue;
            };
            let quits = matches!(m, Message::Quit);
            (self.take)(m);
            if quits {
                // (who says that waits for the end, with this open)
                break;
            }
        }
        if !open.is_empty() {
            (self.take)(Message::Open(open));
        }
        true
    }
}

/// Take what has come so far, and nothing from then on: that waits for the program this one becomes.
pub fn hold() {
    if let Some(o) = &mut *OURS.lock().unwrap() {
        o.held = true;
        while o.next() {}
    }
}

/// This Pogue ends: whoever starts one from now on finds none.
pub fn end() {
    if let Some(o) = &mut *OURS.lock().unwrap() {
        let path = paths::runtime_socket();
        if file(&path) == Some(o.file) {
            let _ = std::fs::remove_file(path);
        }
        o.held = true;
        while o.next() {}
    }
}

/// The program that `cmd` makes of this one gets the socket too, once nothing is taken from it any more (`hold`).
pub fn goes_along(cmd: &mut Command, exe: &Path) {
    let ours = OURS.lock().unwrap();
    let Some(o) = ours.as_ref().filter(|o| o.held && knows_it(exe)) else { return };
    let fd = o.listener.as_raw_fd();
    unsafe { libc::fcntl(fd, libc::F_SETFD, 0) };
    cmd.env(HANDED_VAR, format!("{} {fd} {} {}", std::process::id(), o.file.0, o.file.1));
}

/// Whether that program is this one, or not an older one, which wouldn't look for the socket.
fn knows_it(exe: &Path) -> bool {
    let same = |a: &Path, b: &Path| std::fs::metadata(a).ok().zip(std::fs::metadata(b).ok()).is_some_and(|(a, b)| (a.dev(), a.ino()) == (b.dev(), b.ino()));
    same(exe, Path::new("/proc/self/exe")) || crate::selfinstall::installed_version(exe).is_some_and(|v| !crate::github::newer(crate::selfinstall::VERSION, &v))
}

/// Take the socket over from the program this process was before. Before anything else is started, which would have it too.
pub fn take_over() {
    let Ok(v) = std::env::var(HANDED_VAR) else { return };
    std::env::remove_var(HANDED_VAR);
    let v: Vec<u64> = v.split(' ').map_while(|n| n.parse().ok()).collect();
    let [pid, fd, dev, ino] = v[..] else { return };
    let mut listens: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    let fd = fd as RawFd;
    if pid != std::process::id() as u64 || unsafe { libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_ACCEPTCONN, (&raw mut listens).cast(), &mut len) } != 0 || listens != 1 {
        return;
    }
    unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    let listener = unsafe { UnixListener::from_raw_fd(fd) };
    if file(&paths::runtime_socket()) == Some((dev, ino)) {
        *HANDED.lock().unwrap() = Some((listener, (dev, ino)));
    }
}

/// Whether this process has the socket already, so nobody else is to be asked.
pub fn took_over() -> bool {
    HANDED.lock().unwrap().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_has_no_lines_of_its_own_making() {
        let files = [PathBuf::from("/a b"), PathBuf::from("/x\nQUIT")];
        assert_eq!(message(&files, Some("kye")), "SHOW\nSELECT\tkye\nOPEN\t/a b\n");
        for id in ["kye\nQUIT", "kye\r", "a\tb"] {
            assert_eq!(message(&[], Some(id)), "SHOW\n");
        }
    }

    #[test]
    fn what_comes_while_the_window_closes_is_kept() {
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(pass(&tx, Message::Show));
        assert!(matches!(rx.try_recv(), Ok(Message::Show)));
        assert!(late(true).is_none());
        // one the window hadn't looked at, and two after it
        assert!(pass(&tx, Message::Show));
        window_gone(&rx);
        drop(rx);
        assert!(pass(&tx, Message::Select("7".into())) && pass(&tx, Message::Open(vec!["/a b".into()])));
        assert_eq!(late(true), Some(Ok(vec!["pogue://show/7".into(), "/a b".into()])));
        let (tx, rx) = std::sync::mpsc::channel();
        window_gone(&rx);
        assert!(late(true).is_none());
        window_gone(&rx);
        assert!(pass(&tx, Message::Show) && pass(&tx, Message::Quit));
        assert_eq!(late(true), Some(Err(())));
        // (what changed is seen by whatever comes next)
        window_gone(&rx);
        assert!(pass(&tx, Message::Changed));
        assert_eq!(late(true), None);
    }
}
