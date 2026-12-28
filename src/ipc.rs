//! One Pogue window at a time: a second start (opening a package file from the file manager, say) hands its
//! files to the running one over a Unix socket and exits.
use crate::paths;
use std::ffi::OsString;
use std::io::{BufRead, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Mutex;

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
pub fn late() -> Option<Result<Vec<OsString>, ()>> {
    let late = LATE.lock().unwrap().take()?;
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
    let mut msg = String::from("SHOW\n");
    if let Some(id) = select {
        msg += &format!("SELECT\t{id}\n");
    }
    for f in files {
        // (a line each: a name with a line break in it can't be told)
        let f = f.display().to_string();
        if !f.contains('\n') {
            msg += &format!("OPEN\t{f}\n");
        }
    }
    s.write_all(msg.as_bytes()).is_ok()
}

/// End the running instance; true if there is one.
pub fn quit() -> bool {
    UnixStream::connect(paths::runtime_socket()).is_ok_and(|mut s| s.write_all(b"QUIT\n").is_ok())
}

/// Tell the running instance that something was added or set by this one.
pub fn changed() {
    let _ = UnixStream::connect(paths::runtime_socket()).and_then(|mut s| s.write_all(b"CHANGED\n"));
}

pub fn listen(tx: Sender<Message>, wake: impl Fn() + Send + 'static) {
    let path = paths::runtime_socket();
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let _ = std::fs::remove_file(&path); // nobody answered on it: a leftover
    let Ok(listener) = UnixListener::bind(&path) else { return };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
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
                if !pass(&tx, m) {
                    return;
                }
                wake();
            }
            if !open.is_empty() {
                if !pass(&tx, Message::Open(open)) {
                    return;
                }
                wake();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_comes_while_the_window_closes_is_kept() {
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(pass(&tx, Message::Show));
        assert!(matches!(rx.try_recv(), Ok(Message::Show)));
        assert!(late().is_none());
        // one the window hadn't looked at, and two after it
        assert!(pass(&tx, Message::Show));
        window_gone(&rx);
        drop(rx);
        assert!(pass(&tx, Message::Select("7".into())) && pass(&tx, Message::Open(vec!["/a b".into()])));
        assert_eq!(late(), Some(Ok(vec!["pogue://show/7".into(), "/a b".into()])));
        let (tx, rx) = std::sync::mpsc::channel();
        window_gone(&rx);
        assert!(late().is_none());
        window_gone(&rx);
        assert!(pass(&tx, Message::Show) && pass(&tx, Message::Quit));
        assert_eq!(late(), Some(Err(())));
    }
}
