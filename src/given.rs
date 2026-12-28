//! What was downloaded for games to run on, kept as it came (`~/.cache/pogue/given`): a Pogue on the same network that lacks
//! it can be given it, and compare it with the checksum that is published. Of each thing only the one in use is kept.
//! Everything here can be deleted: it is downloaded again if it is needed.
use crate::github;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::cell::Cell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Kept {
    pub version: String,
    pub sha256: String,
}

static ONE: Mutex<()> = Mutex::new(());

pub fn dir() -> PathBuf {
    crate::paths::gui_cache().join("given")
}

fn list(dir: &Path) -> BTreeMap<String, Kept> {
    crate::consoles::read_json(&dir.join("kept.json"))
}

thread_local! {
    /// What is put in place now came from the owner's desk, which has it.
    static DESKS: Cell<bool> = const { Cell::new(false) };
}
/// The checksums of what the desk gave when this process asked for it.
static FROM_DESK: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Do this with files that the owner's desk sent, or that another Pogue packed: they aren't kept here too.
pub fn from_desk<T>(f: impl FnOnce() -> T) -> T {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            DESKS.set(self.0);
        }
    }
    let _back = Back(DESKS.replace(true));
    f()
}
pub fn came_from_desk(sha256: &str) {
    FROM_DESK.lock().unwrap_or_else(|e| e.into_inner()).push(sha256.into());
}

fn is_desks(sha256: &str) -> bool {
    DESKS.get() || FROM_DESK.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|s| s == sha256)
}

/// Take over a downloaded file that has done its work. The one there was under this name before goes.
pub fn keep(name: &str, version: &str, sha256: &str, file: &Path) {
    let kept = !is_desks(sha256) && put(&dir(), name, version, sha256, file).map_err(|e| eprintln!("pogue: {name}: {e}")).is_ok(); // not translated: for the log
    if !kept {
        let _ = std::fs::remove_file(file);
    } else if !name.starts_with(PACKED) {
        // (what others can compare is better than that)
        forget(&format!("{PACKED}{name}"));
    }
}

/// Before the names of what was packed here again, as it wasn't kept as it came.
pub const PACKED: &str = "packed/";

/// Held while something here is changed.
fn alone() -> (std::sync::MutexGuard<'static, ()>, Option<crate::util::Alone>) {
    (ONE.lock().unwrap_or_else(|e| e.into_inner()), crate::util::alone("given"))
}

fn put(dir: &Path, name: &str, version: &str, sha256: &str, file: &Path) -> Result<(), String> {
    let _one = alone();
    put_alone(dir, name, version, sha256, file)
}

fn put_alone(dir: &Path, name: &str, version: &str, sha256: &str, file: &Path) -> Result<(), String> {
    let to = dir.join(sha256);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if file != to {
        crate::consoles::move_in(file, &to)?;
        let _ = std::fs::remove_file(file);
    }
    let mut all = list(dir);
    let before = all.insert(name.into(), Kept { version: version.into(), sha256: sha256.into() });
    crate::consoles::write_json(&dir.join("kept.json"), &all)?;
    if let Some(b) = before.filter(|b| all.values().all(|k| k.sha256 != b.sha256)) {
        let _ = std::fs::remove_file(dir.join(b.sha256));
    }
    Ok(())
}

/// The same with a file that stays where it is.
pub fn keep_copy(name: &str, version: &str, file: &Path) {
    let go = || -> Result<(), String> {
        std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
        let _one = alone();
        let copy = dir().join(".copy");
        let done = std::fs::copy(file, &copy).map_err(|e| e.to_string()).and_then(|_| github::sha256_file(&copy))
            .and_then(|sum| if is_desks(&sum) { Ok(()) } else { put_alone(&dir(), name, version, &sum, &copy) });
        let _ = std::fs::remove_file(&copy);
        done
    };
    if let Err(e) = go() {
        eprintln!("pogue: {name}: {e}"); // not translated: for the log
    }
}

/// Copies packed here are large, and quickly packed again: they go once nobody has taken one for a while.
const PACKED_FOR: Duration = Duration::from_secs(30 * 60);
/// How many use them now, when the last one was done, and whether something waits to remove them.
static PACKED_USE: Mutex<(usize, Option<Instant>, bool)> = Mutex::new((0, None, false));

pub struct UsesPacked(());

/// Those packed here stay as long as this is held, and a while longer.
pub fn uses_packed() -> UsesPacked {
    PACKED_USE.lock().unwrap_or_else(|e| e.into_inner()).0 += 1;
    UsesPacked(())
}

impl Drop for UsesPacked {
    fn drop(&mut self) {
        let mut u = PACKED_USE.lock().unwrap_or_else(|e| e.into_inner());
        (u.0, u.1) = (u.0 - 1, Some(Instant::now()));
        if !std::mem::replace(&mut u.2, true) {
            std::thread::spawn(remove_packed);
        }
    }
}

fn remove_packed() {
    // for testing (debug builds): the while in seconds
    #[cfg(debug_assertions)]
    let long = std::env::var("POGUE_TEST_PACKED_FOR").ok().and_then(|v| v.parse().ok()).map(Duration::from_secs).unwrap_or(PACKED_FOR);
    #[cfg(not(debug_assertions))]
    let long = PACKED_FOR;
    loop {
        std::thread::sleep((long / 10).max(Duration::from_millis(100)));
        let mut u = PACKED_USE.lock().unwrap_or_else(|e| e.into_inner());
        if u.0 == 0 && u.1.is_none_or(|t| t.elapsed() >= long) {
            // (held meanwhile: nobody begins to use one that goes)
            all().keys().filter(|n| n.starts_with(PACKED)).for_each(|n| forget(n));
            u.2 = false;
            return;
        }
    }
}

/// It isn't used here any more.
pub fn forget(name: &str) {
    let _one = alone();
    let d = dir();
    let mut all = list(&d);
    let Some(k) = all.remove(name) else { return };
    if crate::consoles::write_json(&d.join("kept.json"), &all).is_ok() && all.values().all(|o| o.sha256 != k.sha256) {
        let _ = std::fs::remove_file(d.join(k.sha256));
    }
}

/// The one that is kept under this name.
pub fn of(name: &str) -> Option<(Kept, PathBuf)> {
    let k = list(&dir()).remove(name)?;
    let f = whole(&k.sha256)?;
    Some((k, f))
}

/// All that is kept, by name.
pub fn all() -> BTreeMap<String, Kept> {
    list(&dir())
}

/// A kept file by its checksum, compared with it.
pub fn whole(sha256: &str) -> Option<PathBuf> {
    whole_in(&dir(), sha256)
}

fn whole_in(dir: &Path, sha256: &str) -> Option<PathBuf> {
    let f = dir.join(github::parse_sha256(sha256)?);
    (f.is_file() && github::sha256_file(&f).is_ok_and(|s| s == sha256)).then_some(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_is_kept() {
        let d = std::env::temp_dir().join(format!("pogue-given-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let give = |name: &str, text: &str| {
            let (f, sum) = (d.join("came"), github::sha256_of(text.as_bytes()));
            std::fs::write(&f, text).unwrap();
            put(&d.join("kept"), name, text, &sum, &f).unwrap();
            assert!(!f.exists());
            sum
        };
        let whole = |sum: &str| whole_in(&d.join("kept"), sum).is_some();
        // under two names it goes with the last of them
        let one = give("a", "one");
        give("b", "one");
        let two = give("a", "two");
        assert!(whole(&one) && whole(&two) && list(&d.join("kept"))["a"].version == "two");
        give("b", "two");
        assert!(!whole(&one));
        // one that was changed isn't given
        std::fs::write(d.join("kept").join(&two), "tampered").unwrap();
        assert!(!whole(&two) && !whole("../kept.json"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
