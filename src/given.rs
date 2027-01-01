//! What was downloaded for games to run on, kept as it came (`~/.local/share/pogue/given`): a Pogue on the same network that lacks
//! it can be given it, and compare it with the checksum that is published. Of each thing only the one in use is kept.
//! Everything here can be deleted: it is downloaded again (net/source.rs).
use crate::github;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::cell::Cell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Kept {
    pub version: String,
    /// The published file's.
    pub sha256: String,
    /// It was made from the one before it by a delta (delta.rs): what is kept isn't the published file, but what is in it, packed
    /// here. This is the checksum of that. (To a Pogue that doesn't know this, the file simply isn't here.)
    #[serde(skip_serializing_if = "String::is_empty")]
    pub contents: String,
}

impl Kept {
    /// What its file is called in the folder.
    fn file(&self) -> String {
        if self.contents.is_empty() { self.sha256.clone() } else { format!("{}{CONTENTS}", self.contents) }
    }
    fn is_sound(&self) -> bool {
        let is_sum = |s: &str| github::parse_sha256(s).as_deref() == Some(s);
        is_sum(&self.sha256) && (self.contents.is_empty() || is_sum(&self.contents))
    }
}

/// After the checksum in the name of a file with contents.
const CONTENTS: &str = ".zst";

static ONE: Mutex<()> = Mutex::new(());

pub fn dir() -> PathBuf {
    crate::paths::gui_data().join("given")
}

/// Where it was until 0.9.3, among what a clean-up of the computer deletes. (An older Pogue that is used again, and the offline
/// installer, put files there still.)
fn dir_before() -> PathBuf {
    crate::paths::gui_cache().join("given")
}

/// Take over what lies where it was before. On the same disk that is done at once, else in the background.
pub fn move_here() {
    let (old, new) = (dir_before(), dir());
    if old.is_symlink() || !old.is_dir() {
        return;
    }
    if !new.exists() {
        let _one = alone();
        if std::fs::create_dir_all(new.parent().unwrap_or(&new)).is_ok() && !new.exists() && std::fs::rename(&old, &new).is_ok() {
            return;
        }
    }
    std::thread::spawn(move || if let Err(e) = move_from(&old, &new) {
        eprintln!("pogue: {}: {e}", old.display()); // not translated: for the log
    });
}

/// One file after the other: what is stopped goes on the next time. Of what is in both the later one stays.
fn move_from(old: &Path, new: &Path) -> Result<(), String> {
    for f in std::fs::read_dir(new).into_iter().flatten().flatten() {
        // (a copy that was cut short)
        let left = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(3600));
        if left && f.file_name().to_string_lossy().starts_with('.') && f.path().is_file() {
            let _ = std::fs::remove_file(f.path());
        }
    }
    let at = |d: &Path| d.join("kept.json").metadata().and_then(|m| m.modified()).ok();
    let (theirs, later) = (list(old), at(old) > at(new));
    for (name, k) in theirs.iter().filter(|(n, _)| !n.starts_with(PACKED)) {
        let from = old.join(k.file());
        if !k.is_sound() || list(new).get(name).is_some_and(|mine| mine == k || !later) {
            continue;
        }
        if from.is_file() {
            room_for(new, &from)?;
            put(new, name, k, &from)?;
        } else if new.join(k.file()).is_file() {
            put(new, name, k, &new.join(k.file()))?;
        }
    }
    // (framework packages without a name)
    let named: Vec<String> = theirs.values().map(Kept::file).collect();
    for f in std::fs::read_dir(old).map_err(|e| e.to_string())?.flatten() {
        let name = f.file_name().to_string_lossy().to_string();
        if github::parse_sha256(&name).as_ref() == Some(&name) && !named.contains(&name) && f.file_type().is_ok_and(|t| t.is_file()) && !new.join(&name).exists() {
            room_for(new, &f.path())?;
            let _one = alone();
            std::fs::create_dir_all(new).map_err(|e| e.to_string())?;
            lay(&f.path(), &new.join(&name))?;
        }
    }
    std::fs::remove_dir_all(old).map_err(|e| e.to_string())
}

fn room_for(dir: &Path, file: &Path) -> Result<(), String> {
    let need = file.metadata().map_or(0, |m| m.len()) + (1 << 30);
    if crate::downloads::free_space(dir).is_some_and(|free| free < need) { Err("there isn't room".into()) } else { Ok(()) } // not translated: for the log
}

/// Whole or not at all, also from another disk.
fn lay(from: &Path, to: &Path) -> Result<(), String> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let new = to.with_file_name(format!(".{}.{}", to.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    let r = std::fs::copy(from, &new).and_then(|_| std::fs::rename(&new, to)).map_err(|e| format!("{}: {e}", to.display())); // not translated: a path and the system's error
    if r.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    r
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
    keep_file(&dir(), name, version, sha256, file);
}

pub fn keep_file(dir: &Path, name: &str, version: &str, sha256: &str, file: &Path) {
    let k = Kept { version: version.into(), sha256: sha256.into(), ..Kept::default() };
    let kept = !is_desks(sha256) && put(dir, name, &k, file).map_err(|e| eprintln!("pogue: {name}: {e}")).is_ok(); // not translated: for the log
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

/// The same with what is in a published file, packed (`delta::pack`): where there is no such file to keep.
pub fn keep_contents(dir: &Path, name: &str, k: &Kept, file: &Path) {
    let done = !is_desks(&k.sha256) && put(dir, name, k, file).map_err(|e| eprintln!("pogue: {name}: {e}")).is_ok(); // not translated: for the log
    if !done {
        let _ = std::fs::remove_file(file);
    }
}

fn put(dir: &Path, name: &str, k: &Kept, file: &Path) -> Result<(), String> {
    let _one = alone();
    put_alone(dir, name, k, file)
}

fn put_alone(dir: &Path, name: &str, k: &Kept, file: &Path) -> Result<(), String> {
    let to = dir.join(k.file());
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if file != to {
        lay(file, &to)?;
        let _ = std::fs::remove_file(file);
    }
    let mut all = list(dir);
    let before = all.insert(name.into(), k.clone());
    crate::consoles::write_json(&dir.join("kept.json"), &all)?;
    if let Some(b) = before.filter(|b| all.values().all(|k| k.file() != b.file())) {
        let _ = std::fs::remove_file(dir.join(b.file()));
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
            .and_then(|sum| if is_desks(&sum) { Ok(()) } else { put_alone(&dir(), name, &Kept { version: version.into(), sha256: sum, ..Kept::default() }, &copy) });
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
    if crate::consoles::write_json(&d.join("kept.json"), &all).is_ok() && all.values().all(|o| o.file() != k.file()) {
        let _ = std::fs::remove_file(d.join(k.file()));
    }
}

/// What is in use of what is kept: its checksum, name and version. Everything else that lies here for longer than `young` goes:
/// an older one that a newer one took the place of, what was removed from this computer, what no name leads to, and copies and
/// downloads that were cut short. `stays`: what nobody can judge now.
pub fn tidy(used: &[(String, String, String)], stays: &dyn Fn(&str, &Kept) -> bool, young: Duration) {
    tidy_in(&dir(), used, stays, young);
}

fn tidy_in(dir: &Path, used: &[(String, String, String)], stays: &dyn Fn(&str, &Kept) -> bool, young: Duration) {
    if dir.is_symlink() || !dir.is_dir() {
        return;
    }
    let _one = alone();
    let is_young = |f: &Path| f.symlink_metadata().and_then(|m| m.modified()).ok().is_some_and(|t| t.elapsed().map_or(true, |a| a < young));
    let before = list(dir);
    let mut all = before.clone();
    all.retain(|name, k| {
        let f = dir.join(k.file());
        let sound = k.is_sound() && f.is_file();
        sound && (name.starts_with(PACKED) || is_young(&f) || used.iter().any(|u| u.0 == k.sha256) || stays(name, k))
    });
    // (one that came without its name gets it, so that the next one takes its place)
    for (sum, name, version) in used {
        if !all.contains_key(name) && !all.values().any(|k| k.sha256 == *sum) && dir.join(sum).is_file() {
            all.insert(name.clone(), Kept { version: version.clone(), sha256: sum.clone(), ..Kept::default() });
        }
    }
    if all != before && crate::consoles::write_json(&dir.join("kept.json"), &all).is_err() {
        return;
    }
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().to_string();
        let plain = f.file_type().is_ok_and(|t| !t.is_dir());
        if plain && name != "kept.json" && !all.values().any(|k| k.file() == name) && !is_young(&f.path()) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Contents that are kept instead of a published file, by the name of that and its version.
pub fn has_contents(name: &str, version: &str) -> bool {
    contents(&dir()).iter().any(|(n, k, _)| n == name && k.version == version)
}

/// All of those, and where each is. (Compared with their checksums by whoever unpacks them.)
pub fn contents(dir: &Path) -> Vec<(String, Kept, PathBuf)> {
    list(dir).into_iter().filter(|(_, k)| !k.contents.is_empty() && k.is_sound()).map(|(n, k)| {
        let f = dir.join(k.file());
        (n, k, f)
    }).filter(|(.., f)| f.is_file()).collect()
}

/// What is kept under this name, of either kind, not compared with anything.
pub fn here(dir: &Path, name: &str) -> Option<(Kept, PathBuf)> {
    let k = list(dir).remove(name).filter(Kept::is_sound)?;
    let f = dir.join(k.file());
    f.is_file().then_some((k, f))
}

/// The published file that is kept under this name.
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
    (f.is_file() && checksum(&f).is_ok_and(|s| s == sha256)).then_some(f)
}

/// What says that a file is still the one it was: its size, when it was written, and its inode.
type Stamp = (u64, i64, i64, u64, u64);

/// The checksums of the files read so far: they are large, and asked for often.
static SUMS: Mutex<Option<HashMap<PathBuf, (Stamp, String)>>> = Mutex::new(None);

/// A file's SHA-256, read again only when the file has changed.
fn checksum(f: &Path) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;
    // (taken before it is read: what is written meanwhile is read again the next time)
    let m = f.metadata().map_err(|e| e.to_string())?;
    let stamp = (m.len(), m.mtime(), m.mtime_nsec(), m.dev(), m.ino());
    let sums = || SUMS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, sum)) = sums().get_or_insert_default().get(f).filter(|(s, _)| *s == stamp) {
        return Ok(sum.clone());
    }
    let sum = github::sha256_file(f)?;
    sums().get_or_insert_default().insert(f.to_path_buf(), (stamp, sum.clone()));
    Ok(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(version: &str, sha256: &str) -> Kept {
        Kept { version: version.into(), sha256: sha256.into(), ..Kept::default() }
    }

    /// What an older Pogue left in its place comes here, and what is here already gives way only to something later.
    #[test]
    fn it_moves_from_where_it_was() {
        let d = std::env::temp_dir().join(format!("pogue-given-moves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (old, new) = (d.join("cache/given"), d.join("data/given"));
        let give = |to: &Path, name: &str, text: &str| {
            let (f, sum) = (d.join("came"), github::sha256_of(text.as_bytes()));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(&f, text).unwrap();
            put(to, name, &k(text, &sum), &f).unwrap();
            sum
        };
        let mine = give(&new, "both", "mine");
        std::thread::sleep(Duration::from_millis(20));
        let theirs = give(&old, "both", "theirs");
        let (one, _) = (give(&old, "one", "same"), give(&old, "two", "same"));
        give(&old, "packed/x", "packed");
        std::fs::write(old.join("0".repeat(64)), "no name").unwrap();
        std::fs::write(old.join("rubbish"), "x").unwrap();
        move_from(&old, &new).unwrap();
        let all = list(&new);
        assert!(!old.exists() && all["both"].sha256 == theirs && !new.join(&mine).exists() && whole_in(&new, &theirs).is_some());
        assert!(all["one"].sha256 == one && all["two"].sha256 == one && whole_in(&new, &one).is_some());
        assert!(!all.contains_key("packed/x") && new.join("0".repeat(64)).is_file() && !new.join("rubbish").exists());
        // an older one there doesn't come over this
        give(&old, "both", "older");
        std::thread::sleep(Duration::from_millis(20));
        let last = give(&new, "both", "last");
        move_from(&old, &new).unwrap();
        assert_eq!(list(&new)["both"].sha256, last);
        // a list that leads elsewhere takes nothing along
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(d.join("cache/private"), "private").unwrap();
        std::fs::write(old.join("kept.json"), r#"{"x":{"version":"1","sha256":"../private"}}"#).unwrap();
        move_from(&old, &new).unwrap();
        assert!(d.join("cache/private").is_file() && !list(&new).contains_key("x"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// After some updates of everything, by every way a file comes here: one file for each thing, and nothing else.
    #[test]
    fn one_file_for_each_thing() {
        let d = std::env::temp_dir().join(format!("pogue-given-tidy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let dir = d.join("given");
        std::fs::create_dir_all(&dir).unwrap();
        let sum = |t: &str| github::sha256_of(t.as_bytes());
        let things = ["pogue", "wine-pogue", "electron", "dosbox-x", "framework/A.B/x64", "framework/A.B/x86", "psp/runtime", "ps3/firmware", "own/ps3", "runner/scummvm", "android/system"];
        let mut used = Vec::new();
        for version in ["1", "2", "3"] {
            used.clear();
            for name in things {
                let text = format!("{name} {version}");
                let f = d.join("came");
                std::fs::write(&f, &text).unwrap();
                // (every other update of the frameworks comes without a name, as they did)
                if name.starts_with("framework/") && version != "2" {
                    std::fs::rename(&f, dir.join(sum(&text))).unwrap();
                } else {
                    put(&dir, name, &k(version, &sum(&text)), &f).unwrap();
                }
                std::fs::write(dir.join(format!(".{}.77", sum(&text))), "cut sh").unwrap();
                std::fs::write(dir.join(format!("{}.part", sum(&text))), "cut sh").unwrap();
                used.push((sum(&text), name.to_string(), version.to_string()));
            }
        }
        std::fs::write(d.join("came"), "x").unwrap();
        put(&dir, "psp/gone", &k("1", &sum("x")), &d.join("came")).unwrap();
        std::fs::write(d.join("came"), "y").unwrap();
        put(&dir, "runner/unsure", &k("1", &sum("y")), &d.join("came")).unwrap();
        std::fs::write(dir.join(sum("nobody's")), "nobody's").unwrap();
        std::fs::write(dir.join(".x.lock"), "").unwrap();
        // while it is new nothing goes: it may be on its way to its place
        let count = || std::fs::read_dir(&dir).unwrap().count();
        let before = count();
        let unsure = |name: &str, _: &Kept| name == "runner/unsure";
        tidy_in(&dir, &used, &unsure, Duration::from_secs(3600));
        assert_eq!(count(), before);
        tidy_in(&dir, &used, &unsure, Duration::ZERO);
        let all = list(&dir);
        assert!(all.contains_key("runner/unsure") && !all.contains_key("psp/gone"));
        tidy_in(&dir, &used, &|_, _| false, Duration::ZERO);
        let all = list(&dir);
        assert!(all.len() == things.len() && things.iter().all(|n| all[*n].version == "3"), "{all:?}");
        let mut there: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.file_name().to_string_lossy().to_string()).collect();
        let mut right: Vec<String> = used.iter().map(|u| u.0.clone()).chain(["kept.json".to_string()]).collect();
        there.sort();
        right.sort();
        assert_eq!(there, right);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_the_newest_is_kept() {
        let d = std::env::temp_dir().join(format!("pogue-given-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let give = |name: &str, text: &str| {
            let (f, sum) = (d.join("came"), github::sha256_of(text.as_bytes()));
            std::fs::write(&f, text).unwrap();
            put(&d.join("kept"), name, &k(text, &sum), &f).unwrap();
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

    #[test]
    fn a_changed_file_is_read_again() {
        let d = std::env::temp_dir().join(format!("pogue-given-sums-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("file");
        std::fs::write(&f, "one").unwrap();
        assert_eq!(checksum(&f).unwrap(), github::sha256_of(b"one"));
        let written = f.metadata().unwrap().modified().unwrap();
        let set = |t| std::fs::File::options().write(true).open(&f).unwrap().set_modified(t).unwrap();
        // what looks the same isn't read again
        std::fs::write(&f, "two").unwrap();
        set(written);
        assert_eq!(checksum(&f).unwrap(), github::sha256_of(b"one"));
        // another time, or another size
        set(written + Duration::from_secs(1));
        assert_eq!(checksum(&f).unwrap(), github::sha256_of(b"two"));
        std::fs::write(&f, "three").unwrap();
        set(written + Duration::from_secs(1));
        assert_eq!(checksum(&f).unwrap(), github::sha256_of(b"three"));
        std::fs::remove_dir_all(&d).unwrap();
        assert!(checksum(&f).is_err());
    }

    /// Contents that a delta made lie beside the published files, and a Pogue that knows only those takes no harm from them.
    #[test]
    fn both_kinds_are_kept() {
        let d = std::env::temp_dir().join(format!("pogue-given-kinds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let dir = d.join("given");
        std::fs::create_dir_all(&d).unwrap();
        let sum = |t: &str| github::sha256_of(t.as_bytes());
        let came = |text: &str| {
            std::fs::write(d.join("came"), text).unwrap();
            d.join("came")
        };
        let made = |version: &str| Kept { version: version.into(), sha256: sum(&format!("{version}.xz")), contents: sum(version) };
        let files = || {
            let mut all: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.file_name().to_string_lossy().to_string()).filter(|n| n != "kept.json").collect();
            all.sort();
            all
        };
        put(&dir, "wine-pogue", &k("1", &sum("1.xz")), &came("1.xz")).unwrap();
        assert!(!std::fs::read_to_string(dir.join("kept.json")).unwrap().contains("contents"));
        // each takes the place of the one before, whichever kind that was
        keep_contents(&dir, "wine-pogue", &made("2"), &came("packed 2"));
        assert_eq!(files(), [made("2").file()]);
        keep_contents(&dir, "wine-pogue", &made("3"), &came("packed 3"));
        assert_eq!(files(), [made("3").file()]);
        assert!(contents(&dir).len() == 1 && here(&dir, "wine-pogue").unwrap().0 == made("3"));
        // nothing takes it for the published file
        assert!(whole_in(&dir, &made("3").sha256).is_none() && whole_in(&dir, &made("3").contents).is_none());
        // an older Pogue reads the list, finds no such file, and writes the list again without what it doesn't know
        #[derive(Serialize, Deserialize, Default)]
        #[serde(default)]
        struct Older {
            version: String,
            sha256: String,
        }
        let older: BTreeMap<String, Older> = crate::consoles::read_json(&dir.join("kept.json"));
        assert!(older["wine-pogue"].sha256 == made("3").sha256 && !dir.join(&older["wine-pogue"].sha256).exists());
        let before = std::fs::read(dir.join("kept.json")).unwrap();
        crate::consoles::write_json(&dir.join("kept.json"), &older).unwrap();
        assert!(here(&dir, "wine-pogue").is_none() && contents(&dir).is_empty());
        std::fs::write(dir.join("kept.json"), &before).unwrap();
        // it stays as long as it is said to be in use, and moves along with the rest
        let stays = |name: &str, k: &Kept| name == "wine-pogue" && k.version == "3";
        tidy_in(&dir, &[], &stays, Duration::ZERO);
        assert_eq!(files(), [made("3").file()]);
        let moved = d.join("moved");
        move_from(&dir, &moved).unwrap();
        assert!(!dir.exists() && here(&moved, "wine-pogue").unwrap().0 == made("3"));
        tidy_in(&moved, &[], &|_, _| false, Duration::ZERO);
        assert_eq!(std::fs::read_dir(&moved).unwrap().count(), 1);
        // a list that leads elsewhere
        std::fs::write(moved.join("kept.json"), format!(r#"{{"x":{{"version":"1","sha256":"{}","contents":"../private"}}}}"#, sum("x"))).unwrap();
        assert!(here(&moved, "x").is_none() && contents(&moved).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
