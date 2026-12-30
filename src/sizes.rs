//! Folder sizes, counted on a background thread so the sidebar never waits: links aren't followed (except the folder
//! itself, so a version slot's saves link is counted) and hard links are counted once.
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

/// What was counted, and whether it has to be counted again: until that is done, what was known stays.
pub struct Counts<K, V>(HashMap<K, Count<V>>);

struct Count<V> {
    known: Option<V>,
    old: bool,
    counting: bool,
}

impl<K, V> Default for Counts<K, V> {
    fn default() -> Self {
        Counts(HashMap::new())
    }
}

impl<K: Eq + Hash, V: Copy> Counts<K, V> {
    /// What is known, and whether the caller has to count it now.
    pub fn get(&mut self, k: K) -> (Option<V>, bool) {
        let c = self.0.entry(k).or_insert(Count { known: None, old: true, counting: false });
        let now = c.old && !c.counting;
        if now {
            (c.old, c.counting) = (false, true);
        }
        (c.known, now)
    }
    pub fn counted(&mut self, k: K, v: V) {
        let c = self.0.entry(k).or_insert(Count { known: None, old: false, counting: false });
        (c.known, c.counting) = (Some(v), false);
    }
    /// All of it may have changed.
    pub fn count_again(&mut self) {
        self.0.values_mut().for_each(|c| c.old = true);
    }
}

pub struct Sizes {
    known: Arc<Mutex<Counts<PathBuf, u64>>>,
    tx: Sender<PathBuf>,
}

impl Sizes {
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        let known: Arc<Mutex<Counts<PathBuf, u64>>> = Arc::default();
        let (tx, rx) = channel::<PathBuf>();
        let k2 = known.clone();
        std::thread::Builder::new()
            .name("sizes".into())
            .spawn(move || {
                for p in rx {
                    let size = folder_size(&p);
                    k2.lock().unwrap().counted(p, size);
                    wake();
                }
            })
            .expect("size thread");
        Sizes { known, tx }
    }

    /// The size as last counted; asks for it when it isn't known, or may have changed.
    pub fn get(&mut self, p: &Path) -> Option<u64> {
        let (known, count) = self.known.lock().unwrap().get(p.to_path_buf());
        if count {
            let _ = self.tx.send(p.to_path_buf());
        }
        known
    }

    pub fn count_again(&mut self) {
        self.known.lock().unwrap().count_again();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_counted_stays_until_it_is_counted_again() {
        let mut c: Counts<&str, u64> = Counts::default();
        assert_eq!(c.get("a"), (None, true));
        assert_eq!(c.get("a"), (None, false));
        c.counted("a", 5);
        assert_eq!(c.get("a"), (Some(5), false));
        c.count_again();
        assert_eq!(c.get("a"), (Some(5), true));
        // (changes while it is counted: once more, after that)
        c.count_again();
        assert_eq!(c.get("a"), (Some(5), false));
        c.counted("a", 6);
        assert_eq!(c.get("a"), (Some(6), true));
        c.counted("a", 7);
        assert_eq!(c.get("a"), (Some(7), false));
    }
}
