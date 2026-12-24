//! Folder sizes, counted on a background thread so the sidebar never waits: links aren't followed (except the folder
//! itself, so a version slot's saves link is counted) and hard links are counted once.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

pub struct Sizes {
    done: Arc<Mutex<HashMap<PathBuf, u64>>>,
    asked: HashSet<PathBuf>,
    tx: Sender<PathBuf>,
}

impl Sizes {
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        let done: Arc<Mutex<HashMap<PathBuf, u64>>> = Arc::default();
        let (tx, rx) = channel::<PathBuf>();
        let d2 = done.clone();
        std::thread::Builder::new()
            .name("sizes".into())
            .spawn(move || {
                for p in rx {
                    let size = folder_size(&p);
                    d2.lock().unwrap().insert(p, size);
                    wake();
                }
            })
            .expect("size thread");
        Sizes { done, asked: HashSet::new(), tx }
    }

    /// The size if counted; otherwise asks for it.
    pub fn get(&mut self, p: &Path) -> Option<u64> {
        if let Some(s) = self.done.lock().unwrap().get(p) {
            return Some(*s);
        }
        if self.asked.insert(p.to_path_buf()) {
            let _ = self.tx.send(p.to_path_buf());
        }
        None
    }

    pub fn forget(&mut self) {
        self.done.lock().unwrap().clear();
        self.asked.clear();
    }
}

/// When something in a folder was last written, or the file itself, in seconds since 1970. No link is followed.
pub fn newest_in(p: &Path) -> i64 {
    use std::os::unix::fs::MetadataExt;
    let Ok(m) = p.symlink_metadata() else { return 0 };
    let inside = if m.is_dir() { std::fs::read_dir(p).ok() } else { None };
    inside.into_iter().flatten().flatten().map(|e| newest_in(&e.path())).max().unwrap_or(0).max(m.mtime())
}

pub fn folder_size(p: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let root = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let mut seen = HashSet::new();
    let mut total = 0u64;
    let mut stack = vec![root];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.path().symlink_metadata() else { continue };
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_dir() {
                stack.push(e.path());
            } else if m.nlink() <= 1 || seen.insert((m.dev(), m.ino())) {
                total += m.blocks() * 512;
            }
        }
    }
    total
}
