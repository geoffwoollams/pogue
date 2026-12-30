//! Whether files are there, without waiting for a disk that doesn't answer: a network share whose computer is gone keeps
//! whoever asks waiting, for minutes or for good. Each disk is asked by a thread of its own, and one that is still waited for
//! isn't asked again.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// What was seen where a file should be.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct At {
    pub here: bool,
    /// The disk it is on, or would be.
    pub disk: u64,
    /// It isn't there, and other files are beside where it was.
    pub beside: bool,
}

fn at(p: &Path) -> At {
    if let Ok(m) = p.metadata() {
        return At { here: m.is_file(), disk: m.dev(), beside: false };
    }
    At { here: false, disk: p.ancestors().skip(1).find_map(|a| a.metadata().ok()).map_or(0, |m| m.dev()),
         beside: p.parent().and_then(|d| std::fs::read_dir(d).ok()).is_some_and(|mut d| d.next().is_some()) }
}

/// The disks that didn't answer in time, and still haven't.
static SILENT: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

fn silent<T>(f: impl FnOnce(&mut HashSet<PathBuf>) -> T) -> T {
    f(SILENT.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// What is at each of these places. Those on a disk that doesn't answer in this time are left out.
pub fn look(paths: &[PathBuf], patience: Duration) -> HashMap<PathBuf, At> {
    look_with(paths, patience, &crate::gamesdir::mounts(), at)
}

fn look_with(paths: &[PathBuf], patience: Duration, mounts: &[PathBuf], at: fn(&Path) -> At) -> HashMap<PathBuf, At> {
    let mut disks: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for p in paths {
        let disk = mounts.iter().filter(|m| p.starts_with(m)).max_by_key(|m| m.components().count());
        disks.entry(disk.cloned().unwrap_or_default()).or_default().push(p.clone());
    }
    let until = Instant::now() + patience;
    let (tx, rx) = mpsc::channel();
    // (whether each is done, and whether it is waited for)
    let mut asked: Vec<(PathBuf, Arc<Mutex<(bool, bool)>>)> = Vec::new();
    for (disk, files) in disks {
        if silent(|s| s.contains(&disk)) {
            continue;
        }
        let state = Arc::new(Mutex::new((false, true)));
        let (tx, mine, name) = (tx.clone(), state.clone(), disk.clone());
        let started = std::thread::Builder::new().name("reach".into()).spawn(move || {
            for p in files {
                let a = at(&p);
                let _ = tx.send((p, a));
            }
            let mut s = mine.lock().unwrap_or_else(|e| e.into_inner());
            s.0 = true;
            if !s.1 {
                silent(|all| all.remove(&name));
            }
        });
        if started.is_ok() {
            asked.push((disk, state));
        }
    }
    drop(tx);
    let mut all = HashMap::new();
    while let Ok((p, a)) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
        all.insert(p, a);
    }
    for (disk, state) in asked {
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        if !s.0 {
            s.1 = false;
            silent(|all| all.insert(disk));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_that_doesnt_answer_keeps_nobody_waiting() {
        fn slow(p: &Path) -> At {
            if p.starts_with("/reach/dead") {
                std::thread::sleep(Duration::from_millis(1500));
            }
            At { here: true, ..Default::default() }
        }
        let mounts = ["/", "/reach/dead", "/reach/there"].map(PathBuf::from);
        let files = ["/reach/dead/a", "/reach/there/b", "/reach/c", "/reach/dead/d"].map(PathBuf::from);
        let ask = |ms| {
            let since = Instant::now();
            let mut all: Vec<_> = look_with(&files, Duration::from_millis(ms), &mounts, slow).into_keys().collect();
            all.sort();
            (all, since.elapsed())
        };
        let (all, took) = ask(300);
        assert_eq!(all, [files[2].clone(), files[1].clone()]);
        assert!(took < Duration::from_millis(1200), "{took:?}");
        // it isn't waited for again
        let (all, took) = ask(10_000);
        assert!(all.len() == 2 && took < Duration::from_millis(1000), "{took:?}");
        // until it has answered
        std::thread::sleep(Duration::from_millis(3500));
        assert_eq!(ask(10_000).0.len(), 4);
    }
}
