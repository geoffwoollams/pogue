//! Earlier saves: after a game has ended and its saves have changed, a copy of them is kept, and the player can go back
//! to one. Each history has a folder with an index and the files' contents, packed and named by what is in them, so that
//! what is the same in several copies is there once.
//!
//! A history is of some "units" (files or folders) in a `base` folder: a console's memory card, a Store app's own folders.
//! Going back replaces only the units that are in the copy, after what is there now was copied too.
use crate::consoles::{read_json, write_json};
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How many copies stay: the newest, the last of each of the newest days and months it was played, and those the player
/// keeps. Beyond this much room the oldest go, but never the newest few.
const NEWEST: usize = 10;
const DAYS: usize = 14;
const MONTHS: usize = 12;
const ROOM: u64 = 1 << 30;
const ALWAYS: usize = 3;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Entry {
    /// From the base folder.
    pub path: String,
    pub size: u64,
    /// When it was changed, in nanoseconds.
    pub time: i64,
    pub sha256: String,
    /// The room it takes, packed.
    #[serde(default)]
    pub packed: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
pub enum Why {
    #[default]
    Played,
    /// Made before going back to an older one.
    WentBack,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Copy {
    pub id: u64,
    /// Seconds since 1970.
    pub at: u64,
    pub why: Why,
    pub pinned: bool,
    pub units: Vec<String>,
    pub folders: Vec<String>,
    pub files: Vec<Entry>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Index {
    pub copies: Vec<Copy>,
    /// The copy that is the same as what is there now, as far as is known.
    pub current: u64,
    /// Why there is none of the last time it was played.
    pub failed: Option<String>,
}

/// A game's history, or a console's for the memory cards its games share.
#[derive(Clone, Debug, PartialEq)]
pub struct History {
    dir: PathBuf,
}

fn top() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("pogue-histories-{}", std::process::id()));
    }
    paths::gui_data().join("history")
}

fn folder_name(key: &str) -> String {
    let name: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || "._-:#+@".contains(c) { c } else { '_' }).collect();
    // (never a hidden folder, nor the one above)
    name.trim_start_matches('.').chars().take(180).collect()
}

/// Held by one process at a time: a history while it changes, and a base folder while saves are put back in it.
pub(crate) struct Lock(#[allow(dead_code)] std::fs::File);

impl Lock {
    fn of(file: PathBuf) -> Result<Lock, String> {
        std::fs::create_dir_all(file.parent().unwrap_or(&file)).map_err(|e| e.to_string())?;
        let f = std::fs::File::options().create(true).truncate(false).write(true).open(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        loop {
            if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Ok(Lock(f));
            }
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::Interrupted {
                return Err(e.to_string());
            }
        }
    }
    pub(crate) fn base(base: &Path) -> Result<Lock, String> {
        let hash = hex(&Sha256::digest(base.as_os_str().as_encoded_bytes()));
        Lock::of(top().join("locks").join(&hash[..16]))
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// A path that stays inside the folder it is put after.
pub fn is_inside(p: &str) -> bool {
    !p.is_empty() && Path::new(p).components().all(|c| matches!(c, Component::Normal(_)))
}

/// What is on the disk now.
#[derive(Default)]
struct Now {
    units: Vec<String>,
    folders: Vec<String>,
    /// (path, size, time)
    files: Vec<(String, u64, i64)>,
}

fn time_of(m: &std::fs::Metadata) -> i64 {
    use std::os::unix::fs::MetadataExt;
    m.mtime().saturating_mul(1_000_000_000).saturating_add(m.mtime_nsec())
}

/// The units that are there, with all that is in them. Links are left out, and so is what they lead to.
fn on_disk(base: &Path, units: &[String]) -> std::io::Result<Now> {
    fn walk(base: &Path, rel: &str, now: &mut Now) -> std::io::Result<()> {
        let p = base.join(rel);
        let m = p.symlink_metadata()?;
        if m.is_file() {
            now.files.push((rel.to_string(), m.len(), time_of(&m)));
        } else if m.is_dir() {
            now.folders.push(rel.to_string());
            let mut names = Vec::new();
            for e in std::fs::read_dir(&p)? {
                // (a name that isn't text can't be kept in the index)
                names.extend(e?.file_name().into_string().ok());
            }
            names.sort();
            for n in names {
                walk(base, &format!("{rel}/{n}"), now)?;
            }
        }
        Ok(())
    }
    let mut now = Now::default();
    for u in units.iter().filter(|u| is_inside(u)) {
        // (a link on the way would lead out of the folder)
        let mut way = base.to_path_buf();
        let direct = Path::new(u).components().all(|c| {
            way.push(c);
            way.symlink_metadata().is_ok_and(|m| !m.is_symlink())
        });
        if direct && !now.units.contains(u) {
            walk(base, u, &mut now)?;
            now.units.push(u.clone());
        }
    }
    Ok(now)
}

/// The local day and month of a time.
fn day(at: u64) -> (i32, i32, i32) {
    let t = at as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    (tm.tm_year, tm.tm_mon, tm.tm_mday)
}

/// The copies that stay, of these from the oldest to the newest.
fn staying(copies: &[Copy], day: impl Fn(u64) -> (i32, i32, i32), room: u64) -> Vec<bool> {
    let n = copies.len();
    let mut stay: Vec<bool> = copies.iter().enumerate().map(|(i, c)| c.pinned || i + NEWEST >= n).collect();
    let (mut days, mut months) = (BTreeSet::new(), BTreeSet::new());
    for (i, c) in copies.iter().enumerate().rev() {
        let (y, m, d) = day(c.at);
        if days.len() < DAYS && days.insert((y, m, d)) || months.len() < MONTHS && months.insert((y, m)) {
            stay[i] = true;
        }
    }
    let taken = |stay: &[bool]| -> u64 {
        let files: BTreeMap<&str, u64> = copies.iter().zip(stay).filter(|c| *c.1).flat_map(|c| &c.0.files).map(|f| (f.sha256.as_str(), f.packed)).collect();
        files.values().sum()
    };
    while taken(&stay) > room {
        let Some(oldest) = (0..n.saturating_sub(ALWAYS)).find(|i| stay[*i] && !copies[*i].pinned) else { break };
        stay[oldest] = false;
    }
    stay
}

impl History {
    /// `key`: the game's, as its play record has it, or a console's own for shared cards. `player`: 1, or who has another console.
    pub fn of(key: &str, player: usize) -> History {
        let key = if player > 1 { format!("{key}#{player}") } else { key.to_string() };
        History { dir: top().join(folder_name(&key)) }
    }
    fn index_file(&self) -> PathBuf {
        self.dir.join("index.json")
    }
    pub fn load(&self) -> Index {
        read_json(&self.index_file())
    }
    /// The index, to change and write it again.
    fn load_to_change(&self) -> Result<Index, String> {
        util::json_to_change(&self.index_file())
    }
    fn save(&self, i: &Index) -> Result<(), String> {
        write_safely(&self.index_file(), i)
    }
    fn contents(&self) -> PathBuf {
        self.dir.join("files")
    }
    fn lock(&self) -> Result<Lock, String> {
        let name = self.dir.file_name().unwrap_or_default().to_string_lossy().to_string();
        Lock::of(top().join("locks").join(name))
    }
    /// Let go of all copies in a way of the caller's.
    pub fn give(&self, take: &dyn Fn(&Path) -> Result<(), String>) -> Result<(), String> {
        let _one = self.lock()?;
        if self.dir.symlink_metadata().is_ok() { take(&self.dir) } else { Ok(()) }
    }
    pub fn pin(&self, id: u64, on: bool) -> Result<(), String> {
        let _one = self.lock()?;
        let mut i = self.load_to_change()?;
        i.copies.iter_mut().filter(|c| c.id == id).for_each(|c| c.pinned = on);
        self.save(&i)
    }

    /// Which of these ids (of folders many apps' saves are in) are the game's. Looking for them in its files takes long:
    /// each is looked for once.
    pub fn own_ids(&self, all: HashSet<String>, look: impl FnOnce(HashSet<String>) -> HashSet<String>) -> HashSet<String> {
        let file = self.dir.join("ids.json");
        let mut known: BTreeMap<String, bool> = read_json(&file);
        let new: HashSet<String> = all.into_iter().filter(|i| !known.contains_key(i)).collect();
        if !new.is_empty() {
            let own = look(new.clone());
            known.extend(new.into_iter().map(|i| (i.clone(), own.contains(&i))));
            let _ = write_json(&file, &known);
        }
        known.into_iter().filter(|k| k.1).map(|k| k.0).collect()
    }

    /// Keep a copy of what is there now, if it isn't what was copied last. True when there is a new one.
    pub fn take(&self, base: &Path, units: &[String]) -> Result<bool, String> {
        let _one = self.lock()?;
        let taken = self.copy(base, units, Why::Played, None);
        if let Err(e) = &taken {
            if let Ok(mut i) = self.load_to_change() {
                i.failed = Some(e.clone());
                let _ = self.save(&i);
            }
        }
        taken
    }

    fn copy(&self, base: &Path, units: &[String], why: Why, spare: Option<u64>) -> Result<bool, String> {
        let fail = |e: std::io::Error| e.to_string();
        let now = on_disk(base, units).map_err(fail)?;
        if now.files.is_empty() {
            return Ok(false);
        }
        let size: u64 = now.files.iter().map(|f| f.1).sum();
        if size > ROOM {
            return Err(t!("the saves are too large to keep copies of ({size})", size = util::human_size(size)));
        }
        let mut index = self.load_to_change()?;
        let last = index.copies.iter().find(|c| c.id == index.current).cloned().unwrap_or_default();
        let known: BTreeMap<&str, &Entry> = last.files.iter().map(|f| (f.path.as_str(), f)).collect();
        let same = |f: &(String, u64, i64)| known.get(f.0.as_str()).is_some_and(|k| (k.size, k.time) == (f.1, f.2));
        if now.files.len() == last.files.len() && now.files.iter().all(same) && now.units == last.units {
            if index.failed.take().is_some() {
                self.save(&index)?;
            }
            return Ok(false);
        }
        std::fs::create_dir_all(self.contents()).map_err(fail)?;
        let mut files = Vec::new();
        for f in &now.files {
            files.push(match known.get(f.0.as_str()).filter(|_| same(f)) {
                Some(k) => (*k).clone(),
                None => {
                    let (sha256, size, packed) = self.pack(&base.join(&f.0))?;
                    Entry { path: f.0.clone(), size, time: f.2, sha256, packed }
                }
            });
        }
        let what = |files: &[Entry]| files.iter().map(|f| (f.path.clone(), f.sha256.clone())).collect::<Vec<_>>();
        index.failed = None;
        if what(&files) == what(&last.files) && now.units == last.units {
            // (written again with the same in them)
            index.copies.iter_mut().filter(|c| c.id == last.id).for_each(|c| c.files = files.clone());
            self.save(&index)?;
            return Ok(false);
        }
        let id = index.copies.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        index.copies.push(Copy { id, at: util::now(), why, pinned: false, units: now.units, folders: now.folders, files });
        index.current = id;
        let mut stay = staying(&index.copies, day, ROOM);
        for (s, c) in stay.iter_mut().zip(&index.copies) {
            *s |= Some(c.id) == spare;
        }
        let mut stay = stay.into_iter();
        index.copies.retain(|_| stay.next().unwrap_or(true));
        self.save(&index)?;
        self.clean(&index);
        Ok(true)
    }

    /// Put a file's contents among the others: its name there, its size, and the room it takes.
    fn pack(&self, file: &Path) -> Result<(String, u64, u64), String> {
        let new = self.contents().join(format!("new-{}", std::process::id()));
        let done = (|| -> std::io::Result<(String, u64)> {
            let mut from = std::fs::File::open(file)?;
            let mut to = zstd::Encoder::new(std::fs::File::create(&new)?, 3)?;
            let (mut hash, mut size, mut part) = (Sha256::new(), 0u64, vec![0u8; 256 << 10]);
            loop {
                let n = from.read(&mut part)?;
                if n == 0 {
                    break;
                }
                hash.update(&part[..n]);
                to.write_all(&part[..n])?;
                size += n as u64;
            }
            to.finish()?.sync_all()?;
            Ok((hex(&hash.finalize()), size))
        })();
        let (sha, size) = done.map_err(|e| {
            let _ = std::fs::remove_file(&new);
            format!("{}: {e}", file.display())
        })?;
        let to = self.contents().join(&sha);
        // (the newest one written stays: an older one may have been damaged since)
        std::fs::rename(&new, &to).map_err(|e| e.to_string())?;
        Ok((sha, size, to.metadata().map_or(0, |m| m.len())))
    }

    /// Contents no copy has any more.
    fn clean(&self, index: &Index) {
        // (those of an index that was damaged can still be saved by hand, for a month)
        let damaged = |e: std::fs::DirEntry| e.file_name().to_string_lossy().strip_prefix("index.json.damaged-")
            .is_some_and(|t| t.parse::<u64>().is_ok_and(|t| util::now().saturating_sub(t) < 30 * 24 * 3600));
        if std::fs::read_dir(&self.dir).into_iter().flatten().flatten().any(damaged) {
            return;
        }
        let used: HashSet<&str> = index.copies.iter().flat_map(|c| &c.files).map(|f| f.sha256.as_str()).collect();
        for e in std::fs::read_dir(self.contents()).into_iter().flatten().flatten() {
            if !used.contains(e.file_name().to_string_lossy().as_ref()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// Put the saves of a copy back. `busy` is asked once nothing can start any more: whether something that uses them runs.
    /// What was there is a copy of its own afterwards.
    pub fn go_back(&self, base: &Path, units: &[String], id: u64, busy: impl Fn() -> bool) -> Result<(), String> {
        let _hold = Lock::base(base)?;
        let _one = self.lock()?;
        if busy() {
            return Err(t!("close the game first").into());
        }
        recover(base)?;
        let copy = self.load().copies.into_iter().find(|c| c.id == id).ok_or_else(|| t!("this copy isn't there any more").to_string())?;
        if copy.units.is_empty() || !copy.units.iter().chain(&copy.folders).chain(copy.files.iter().map(|f| &f.path)).all(|p| is_inside(p)) {
            return Err(t!("this copy is damaged").into());
        }
        // (what the copy has may be more than is looked for today)
        let mut all = units.to_vec();
        all.extend(copy.units.iter().filter(|u| !units.contains(u)).cloned());
        self.copy(base, &all, Why::WentBack, Some(id)).map_err(|e| t!("what is there now couldn't be copied first: {e}", e))?;

        let work = work_folder(base);
        let done = self.unpack(&copy, &work.join("new")).and_then(|_| swap(base, &work, &copy.units));
        if done.is_err() {
            // (before anything was moved, or with everything moved back)
            if !work.join(PLAN).exists() {
                let _ = std::fs::remove_dir_all(&work);
            }
            return done;
        }
        let _ = std::fs::remove_dir_all(&work);
        let mut index = self.load_to_change()?;
        index.current = id;
        self.save(&index)
    }

    fn unpack(&self, copy: &Copy, to: &Path) -> Result<(), String> {
        let fail = |e: std::io::Error| e.to_string();
        std::fs::create_dir_all(to).map_err(fail)?;
        for f in &copy.folders {
            std::fs::create_dir_all(to.join(f)).map_err(fail)?;
        }
        for f in &copy.files {
            let p = to.join(&f.path);
            std::fs::create_dir_all(p.parent().unwrap_or(to)).map_err(fail)?;
            let packed = std::fs::File::open(self.contents().join(&f.sha256)).map_err(|_| t!("this copy is damaged").to_string())?;
            let mut from = zstd::Decoder::new(packed).map_err(fail)?.take(f.size + 1);
            let mut out = std::fs::File::create(&p).map_err(fail)?;
            let (mut hash, mut size, mut part) = (Sha256::new(), 0u64, vec![0u8; 256 << 10]);
            loop {
                let n = from.read(&mut part).map_err(|_| t!("this copy is damaged").to_string())?;
                if n == 0 {
                    break;
                }
                hash.update(&part[..n]);
                out.write_all(&part[..n]).map_err(fail)?;
                size += n as u64;
            }
            if size != f.size || hex(&hash.finalize()) != f.sha256 {
                return Err(t!("this copy is damaged").into());
            }
            let _ = out.set_modified(SystemTime::UNIX_EPOCH + Duration::from_nanos(f.time.max(0) as u64));
            out.sync_all().map_err(fail)?;
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------ putting saves back

const PLAN: &str = "plan.json";

fn write_safely(file: &Path, what: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(what).map_err(|e| e.to_string())?;
    util::write_safely(file, &json).map_err(|e| format!("{}: {e}", file.display()))
}

fn work_folder(base: &Path) -> PathBuf {
    base.join(".pogue-earlier-saves")
}

fn exists(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// Put `work/new`'s units in the place of the ones there, which go to `work/old`. All of them, or none: the plan is there
/// while it isn't finished, and says what `recover` has to put back.
fn swap(base: &Path, work: &Path, units: &[String]) -> Result<(), String> {
    let old = |i: usize| work.join("old").join(i.to_string());
    std::fs::create_dir_all(work.join("old")).map_err(|e| e.to_string())?;
    write_safely(&work.join(PLAN), &units.to_vec())?;
    let done = (|| -> std::io::Result<()> {
        for (i, u) in units.iter().enumerate() {
            let (place, new) = (base.join(u), work.join("new").join(u));
            if exists(&place) {
                std::fs::rename(&place, old(i))?;
            } else {
                std::fs::create_dir_all(place.parent().unwrap_or(base))?;
            }
            std::fs::rename(&new, &place)?;
            links_back(&old(i), &place)?;
        }
        Ok(())
    })();
    match done {
        Ok(()) => std::fs::remove_file(work.join(PLAN)).map_err(|e| e.to_string()),
        Err(e) => {
            recover(base)?;
            Err(e.to_string())
        }
    }
}

/// Links aren't in a copy: they stay as they were.
fn links_back(old: &Path, new: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(old).into_iter().flatten().flatten() {
        let (from, to) = (e.path(), new.join(e.file_name()));
        match e.file_type() {
            Ok(t) if t.is_symlink() && !exists(&to) && new.is_dir() => std::os::unix::fs::symlink(std::fs::read_link(&from)?, &to)?,
            Ok(t) if t.is_dir() && to.is_dir() => links_back(&from, &to)?,
            _ => {}
        }
    }
    Ok(())
}

/// Finish what was cut short (Pogue was killed, the power went): the saves are again what they were before.
fn recover(base: &Path) -> Result<(), String> {
    let work = work_folder(base);
    if !work.is_dir() {
        return Ok(());
    }
    if work.join(PLAN).is_file() {
        let units: Vec<String> = std::fs::read(work.join(PLAN)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        if units.is_empty() && std::fs::read_dir(work.join("old")).is_ok_and(|mut d| d.next().is_some()) {
            // (what is in there are the only saves: they are never thrown away)
            let kept = base.join(format!(".pogue-earlier-saves-kept-{}", util::now()));
            return Err(match std::fs::rename(&work, &kept) {
                Ok(()) => format!("the plan can't be read: what was moved away is in {}", kept.display()),
                Err(e) => e.to_string(),
            });
        }
        for (i, u) in units.iter().enumerate().filter(|(_, u)| is_inside(u)) {
            let (old, place) = (work.join("old").join(i.to_string()), base.join(u));
            if exists(&old) {
                if exists(&place) {
                    // (out of the way first: it is in the history)
                    std::fs::rename(&place, work.join(format!("undone-{i}"))).map_err(|e| e.to_string())?;
                }
                std::fs::rename(&old, &place).map_err(|e| e.to_string())?;
            } else if !exists(&work.join("new").join(u)) && exists(&place) {
                // there was none before
                std::fs::rename(&place, work.join(format!("undone-{i}"))).map_err(|e| e.to_string())?;
            }
        }
        std::fs::remove_file(work.join(PLAN)).map_err(|e| e.to_string())?;
    }
    std::fs::remove_dir_all(&work).map_err(|e| e.to_string())
}

/// Before a game starts that has its saves in `base`: waits until saves have been put back there, and finishes what was cut short.
pub fn ready(base: &Path) {
    if !base.is_dir() {
        return;
    }
    if let Ok(_hold) = Lock::base(base) {
        if let Err(e) = recover(base) {
            eprintln!("pogue: earlier saves in {}: {e}", base.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("pogue-history-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(d.join("base")).unwrap();
            Dir(d)
        }
        fn base(&self) -> PathBuf {
            self.0.join("base")
        }
        fn write(&self, name: &str, what: &str) {
            let p = self.base().join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, what).unwrap();
        }
        fn read(&self, name: &str) -> Option<String> {
            std::fs::read_to_string(self.base().join(name)).ok()
        }
        fn history(&self) -> History {
            History { dir: self.0.join("history") }
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn units(all: &[&str]) -> Vec<String> {
        all.iter().map(|u| u.to_string()).collect()
    }

    /// A copy of one file of `packed` bytes.
    fn copy(id: u64, at: u64, packed: u64) -> Copy {
        Copy { id, at, files: vec![Entry { sha256: id.to_string(), packed, ..Default::default() }], ..Default::default() }
    }

    /// (days of 24 hours and months of 30 days, whatever the computer's clock is)
    fn plain(at: u64) -> (i32, i32, i32) {
        let d = (at / 86400) as i32;
        (0, d / 30, d % 30)
    }

    #[test]
    fn which_copies_stay() {
        // played three times a day for two years, thinned out after each
        let mut all: Vec<Copy> = Vec::new();
        for n in 0..730 * 3 {
            all.push(copy(n, n * 28800 + 100, 1));
            let mut stay = staying(&all, plain, ROOM).into_iter();
            all.retain(|_| stay.next().unwrap());
            assert!(all.len() <= NEWEST + DAYS + MONTHS);
        }
        let days: Vec<u64> = all.iter().map(|c| c.at / 86400).collect();
        // the ten newest, the last of each day before those, and the last of each month before those
        assert_eq!(all.iter().rev().take(NEWEST).map(|c| c.id).collect::<Vec<_>>(), (2180..2190).rev().collect::<Vec<_>>());
        assert!((716..730).all(|d| all.iter().any(|c| c.id == d * 3 + 2)), "{days:?}");
        assert!((13..24).all(|m| all.iter().any(|c| c.id == (m * 30 + 29) * 3 + 2 || m == 24)), "{days:?}");
        // a game that is played once a year keeps its copies too: days it was played count, not days
        let rare: Vec<Copy> = (0..14).map(|y| copy(y, y * 360 * 86400, 1)).collect();
        assert!(staying(&rare, plain, ROOM).iter().all(|s| *s));
    }

    #[test]
    fn room_and_pins() {
        let mut all: Vec<Copy> = (0..8).map(|n| copy(n, n * 86400, 100)).collect();
        assert_eq!(staying(&all, plain, 450), [false, false, false, false, true, true, true, true]);
        all[1].pinned = true;
        assert_eq!(staying(&all, plain, 450), [false, true, false, false, false, true, true, true]);
        // the newest stay however large they are
        assert_eq!(staying(&all, plain, 10), [false, true, false, false, false, true, true, true]);
        // the same file in every copy takes its room once
        all.iter_mut().for_each(|c| c.files[0].sha256 = "same".into());
        assert!(staying(&all, plain, 100).iter().all(|s| *s));
        // an old one that is pinned stays among many
        let mut many: Vec<Copy> = (0..100).map(|n| copy(n, n, 1)).collect();
        many[3].pinned = true;
        let stay = staying(&many, plain, ROOM);
        assert!(stay[3] && !stay[4] && stay[90] && !stay[89]);
    }

    #[test]
    fn there_and_back() {
        let d = Dir::new("back");
        let (h, b, u) = (d.history(), d.base(), units(&["cards/ID", "udata", "gone", "../out", "/etc"]));
        assert_eq!(h.take(&b, &u), Ok(false));
        d.write("cards/ID/card1.mcd", "first");
        d.write("cards/ID/deep/er.txt", "same");
        std::fs::create_dir_all(b.join("cards/ID/empty")).unwrap();
        d.write("cards/OTHER/card1.mcd", "not this game's");
        assert_eq!(h.take(&b, &u), Ok(true));
        // nothing changed, and written again with the same in it
        assert_eq!(h.take(&b, &u), Ok(false));
        d.write("cards/ID/card1.mcd", "first");
        assert_eq!((h.take(&b, &u), h.load().copies.len()), (Ok(false), 1));
        d.write("cards/ID/card1.mcd", "second");
        d.write("cards/ID/new.txt", "new");
        d.write("udata/x", "later");
        std::os::unix::fs::symlink("/nowhere", b.join("cards/ID/link")).unwrap();
        assert_eq!(h.take(&b, &u), Ok(true));
        let i = h.load();
        assert_eq!((i.copies.len(), i.copies[1].files.len(), std::fs::read_dir(h.contents()).unwrap().count()), (2, 4, 5));
        d.write("cards/ID/card1.mcd", "third, never copied");

        // busy: nothing happens
        assert!(h.go_back(&b, &u, 1, || true).is_err());
        assert_eq!(d.read("cards/ID/card1.mcd").unwrap(), "third, never copied");
        h.go_back(&b, &u, 1, || false).unwrap();
        assert_eq!(d.read("cards/ID/card1.mcd").unwrap(), "first");
        assert!(d.read("cards/ID/new.txt").is_none() && b.join("cards/ID/empty").is_dir() && b.join("cards/ID/link").is_symlink());
        // what isn't in the copy is as it was
        assert_eq!((d.read("udata/x").unwrap(), d.read("cards/OTHER/card1.mcd").unwrap()), ("later".into(), "not this game's".into()));
        assert!(!work_folder(&b).exists());
        // and what was there can be had again
        let i = h.load();
        assert_eq!((i.copies.len(), i.copies[2].why, i.current), (3, Why::WentBack, 1));
        assert_eq!(h.take(&b, &units(&["cards/ID"])), Ok(false));
        h.go_back(&b, &u, 3, || false).unwrap();
        assert_eq!(d.read("cards/ID/card1.mcd").unwrap(), "third, never copied");
        assert_eq!(d.read("cards/ID/new.txt").unwrap(), "new");
        // twice in a row
        h.go_back(&b, &u, 1, || false).unwrap();
        h.go_back(&b, &u, 1, || false).unwrap();
        assert_eq!(d.read("cards/ID/card1.mcd").unwrap(), "first");
    }

    #[test]
    fn a_damaged_copy_changes_nothing() {
        let d = Dir::new("damaged");
        let (h, b, u) = (d.history(), d.base(), units(&["card"]));
        d.write("card/a", "one");
        h.take(&b, &u).unwrap();
        d.write("card/a", "two!");
        h.take(&b, &u).unwrap();
        let first = h.contents().join(&h.load().copies[0].files[0].sha256);
        for broken in [&b"not packed"[..], &zstd::encode_all(&b"oth"[..], 3).unwrap(), &zstd::encode_all(&[0u8; 100_000][..], 3).unwrap()] {
            std::fs::write(&first, broken).unwrap();
            assert!(h.go_back(&b, &u, 1, || false).is_err());
            assert_eq!(d.read("card/a").unwrap(), "two!");
        }
        std::fs::remove_file(&first).unwrap();
        assert!(h.go_back(&b, &u, 1, || false).is_err() && h.go_back(&b, &u, 77, || false).is_err());
        assert_eq!((d.read("card/a").unwrap(), work_folder(&b).exists()), ("two!".into(), false));
        // an index that leads elsewhere
        let mut i = h.load();
        i.copies[0].files[0].path = "../../out".into();
        h.save(&i).unwrap();
        assert!(h.go_back(&b, &u, 1, || false).is_err() && !d.0.join("out").exists());
    }

    #[test]
    fn cut_short_at_every_step() {
        // two units, one of which wasn't there; stopped after each step of putting them back
        for steps in 0..=4 {
            let d = Dir::new(&format!("cut{steps}"));
            let (b, w) = (d.base(), work_folder(&d.base()));
            d.write("a/f", "now");
            d.write(".pogue-earlier-saves/new/a/f", "then");
            d.write(".pogue-earlier-saves/new/b/f", "then");
            std::fs::create_dir_all(w.join("old")).unwrap();
            write_json(&w.join(PLAN), &units(&["a", "b"])).unwrap();
            let all: [&dyn Fn(); 4] = [&|| std::fs::rename(b.join("a"), w.join("old/0")).unwrap(), &|| std::fs::rename(w.join("new/a"), b.join("a")).unwrap(),
                                       &|| std::fs::rename(w.join("new/b"), b.join("b")).unwrap(), &|| std::fs::remove_file(w.join(PLAN)).unwrap()];
            all.iter().take(steps).for_each(|s| s());
            ready(&b);
            let done = steps == 4;
            assert_eq!((d.read("a/f").as_deref(), d.read("b/f").is_some(), w.exists()), (Some(if done { "then" } else { "now" }), done, false), "{steps}");
        }
    }

    #[test]
    fn a_plan_that_cant_be_read_throws_nothing_away() {
        let d = Dir::new("noplan");
        let (b, w) = (d.base(), work_folder(&d.base()));
        d.write(".pogue-earlier-saves/old/0/f", "now");
        std::fs::write(w.join(PLAN), "").unwrap();
        ready(&b);
        assert!(!w.exists());
        let kept = std::fs::read_dir(&b).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with(".pogue-earlier-saves-kept-")).unwrap();
        assert_eq!(std::fs::read_to_string(kept.path().join("old/0/f")).unwrap(), "now");
    }

    #[test]
    fn a_damaged_index_loses_no_copies() {
        let d = Dir::new("damaged-index");
        let (h, b, u) = (d.history(), d.base(), units(&["a"]));
        d.write("a/f", "one");
        h.take(&b, &u).unwrap();
        let files = || std::fs::read_dir(h.contents()).unwrap().count();
        assert_eq!(files(), 1);
        std::fs::write(h.index_file(), "{\"copies\": [{\"why\": \"SomethingNew").unwrap();
        d.write("a/f", "two, longer");
        assert!(h.take(&b, &u).unwrap());
        assert_eq!((h.load().copies.len(), files()), (1, 2));
        let kept = std::fs::read_dir(&h.dir).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with("index.json.damaged-")).unwrap();
        // a month later only what the index names is left
        std::fs::rename(kept.path(), h.dir.join("index.json.damaged-1000")).unwrap();
        d.write("a/f", "three, longer");
        assert!(h.take(&b, &u).unwrap());
        assert_eq!((h.load().copies.len(), files()), (2, 2));
        // one that can't be read just now stays as it is
        std::fs::remove_file(h.index_file()).unwrap();
        std::fs::create_dir(h.index_file()).unwrap();
        d.write("a/f", "four, longer still");
        assert!(h.take(&b, &u).is_err() && h.index_file().is_dir());
    }

    #[test]
    fn a_folder_that_cant_be_written() {
        let d = Dir::new("full");
        let (h, b, u) = (d.history(), d.base(), units(&["a", "z/deep"]));
        d.write("a/f", "one");
        d.write("z/deep/f", "one");
        h.take(&b, &u).unwrap();
        d.write("a/f", "two");
        d.write("z/deep/f", "two");
        h.take(&b, &u).unwrap();
        // the second unit can't be moved: the first goes back to what it was
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(b.join("z"), std::fs::Permissions::from_mode(0o500)).unwrap();
        // (some may write everywhere)
        let closed = std::fs::write(b.join("z/try"), "").is_err();
        let r = h.go_back(&b, &u, 1, || false);
        std::fs::set_permissions(b.join("z"), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(r.is_err(), closed);
        if r.is_err() {
            assert_eq!((d.read("a/f").unwrap(), d.read("z/deep/f").unwrap(), work_folder(&b).exists()), ("two".into(), "two".into(), false));
        }
        // no room for the history: the game's saves are as they were, and why is told
        std::fs::remove_dir_all(h.contents()).unwrap();
        std::fs::write(h.contents(), "a file in the way").unwrap();
        d.write("a/f", "three");
        assert!(h.take(&b, &u).is_err() && h.load().failed.is_some());
        assert_eq!(d.read("a/f").unwrap(), "three");
    }

    #[test]
    fn names_of_histories() {
        assert_eq!(folder_name("psx:slus-00594"), "psx:slus-00594");
        assert_eq!(folder_name("../../x y/z"), "_.._x_y_z");
        assert!(!is_inside("") && !is_inside("a/../b") && !is_inside("/a") && is_inside("a/b") && !is_inside("./a"));
        assert_ne!(History::of("a", 1), History::of("a", 2));
    }
}
