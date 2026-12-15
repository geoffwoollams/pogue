//! One Pogue window at a time: a second start (opening a package file from the file manager, say) hands its
//! files to the running one over a Unix socket and exits.
use crate::paths;
use std::io::{BufRead, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::Sender;

pub enum Message {
    Show,
    /// Files and folders given to another Pogue together: opened together, as if dropped at once.
    Open(Vec<PathBuf>),
    /// Select a game (by its app id): a pogue://show link.
    Select(String),
}

/// Send the files to a running instance; true if there is one.
pub fn forward(files: &[PathBuf], select: Option<&str>) -> bool {
    let Ok(mut s) = UnixStream::connect(paths::runtime_socket()) else { return false };
    let mut msg = String::from("SHOW\n");
    if let Some(id) = select {
        msg += &format!("SELECT\t{id}\n");
    }
    for f in files {
        msg += &format!("OPEN\t{}\n", f.display());
    }
    s.write_all(msg.as_bytes()).is_ok()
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
                } else if let Some(id) = line.strip_prefix("SELECT\t") {
                    Message::Select(id.to_string())
                } else if let Some(p) = line.strip_prefix("OPEN\t") {
                    open.push(PathBuf::from(p));
                    continue;
                } else {
                    continue;
                };
                if tx.send(m).is_err() {
                    return;
                }
                wake();
            }
            if !open.is_empty() {
                if tx.send(Message::Open(open)).is_err() {
                    return;
                }
                wake();
            }
        }
    });
}
