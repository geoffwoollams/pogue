//! One UWP Launcher window at a time: a second start (opening a package file from the file manager, say) hands its
//! files to the running one over a Unix socket and exits.
use crate::paths;
use std::io::{BufRead, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::Sender;

pub enum Message {
    Show,
    Open(PathBuf),
}

/// Send the files to a running instance; true if there is one.
pub fn forward(files: &[PathBuf]) -> bool {
    let Ok(mut s) = UnixStream::connect(paths::runtime_socket()) else { return false };
    let mut msg = String::from("SHOW\n");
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
            for line in std::io::BufReader::new(stream).lines().map_while(Result::ok) {
                let m = if line == "SHOW" {
                    Message::Show
                } else if let Some(p) = line.strip_prefix("OPEN\t") {
                    Message::Open(PathBuf::from(p))
                } else {
                    continue;
                };
                if tx.send(m).is_err() {
                    return;
                }
                wake();
            }
        }
    });
}
