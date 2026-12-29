//! The files that Pogue put somewhere itself when it unpacked, received or installed a game: a list for each such folder. What
//! is on it is the game's, also once it has been changed; what isn't was put there by somebody else, or by the game. A list that
//! is missing, damaged or about another folder says nothing, and never that everything is the game's.
use super::own::is_kept_by_people;
use super::world::{id, is_general, is_link, trail};
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// One thing in a folder, as it was then.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
enum Item {
    Folder,
    /// Where it leads.
    Link(String),
    /// Its size and its time (seconds since 1970).
    File(u64, i64),
}

/// Which folder it was, where the drive can tell: its number there, and when it was made.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct Made {
    inode: u64,
    created: u64,
}

#[derive(Serialize, Deserialize, Clone)]
struct List {
    folder: String,
    made: Option<Made>,
    /// The folder was made for one game: an archive may have had several in it.
    one: bool,
    /// It has what was new after an installer: that may be somebody else's too.
    #[serde(default)]
    by_installer: bool,
    /// By their place in the folder.
    items: BTreeMap<String, Item>,
    /// When each file was last changed in any way, by the drive: that can't be set back, as its time can. Older lists have none.
    #[serde(default)]
    changed: BTreeMap<String, Changed>,
}

/// Seconds and nanoseconds since 1970.
type Changed = (i64, i64);

/// A folder with its list.
pub struct Noted {
    pub folder: PathBuf,
    pub one: bool,
    pub by_installer: bool,
    items: BTreeMap<String, Item>,
    changed: BTreeMap<String, Changed>,
}

/// (a name need not be text)
fn encoded(p: &Path) -> String {
    p.as_os_str().as_bytes().iter().map(|b| if (0x20..0x7f).contains(b) && *b != b'%' { (*b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn home() -> PathBuf {
    paths::gui_data().join("put-there")
}

fn file(folder: &str) -> PathBuf {
    let name: String = Sha256::digest(folder.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect();
    home().join(format!("{name}.json"))
}

fn item(p: &Path) -> Option<Item> {
    item_of(p, &p.symlink_metadata().ok()?)
}

fn item_of(p: &Path, m: &std::fs::Metadata) -> Option<Item> {
    Some(match m.file_type() {
        t if t.is_dir() => Item::Folder,
        t if t.is_file() => Item::File(m.len(), m.mtime()),
        t if t.is_symlink() => Item::Link(encoded(&std::fs::read_link(p).ok()?)),
        _ => return None,
    })
}

fn made(d: &Path) -> Option<Made> {
    let m = d.symlink_metadata().ok()?;
    let created = m.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64;
    Some(Made { inode: m.ino(), created })
}

impl List {
    /// The list of the folder that is at this place now.
    fn of(d: &Path) -> Option<List> {
        let folder = encoded(d);
        let list: List = serde_json::from_slice(&std::fs::read(file(&folder)).ok()?).ok()?;
        if list.folder != folder || !d.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return None;
        }
        list.is_about(d).then_some(list)
    }

    /// Whether this is still the folder that was noted.
    fn is_about(&self, d: &Path) -> bool {
        match &self.made {
            // (some drives number their folders anew each time they are connected)
            Some(m) => made(d).is_some_and(|n| n == *m || n.created == m.created && self.is_like(d)),
            // (nothing says when it was made, and the number may be another folder's by now)
            None => self.is_like(d),
        }
    }

    /// Whether at least half of what was noted is in it as it was.
    fn is_like(&self, d: &Path) -> bool {
        let files: Vec<_> = self.items.iter().filter(|(_, i)| matches!(i, Item::File(..))).collect();
        let as_noted = files.iter().filter(|(r, i)| at(d, r).and_then(|p| item(&p)).as_ref() == Some(i)).count();
        as_noted > 0 && as_noted * 2 >= files.len()
    }

    fn write(&self) {
        let r = serde_json::to_vec(self).map_err(std::io::Error::from).and_then(|d| util::write_atomic(&file(&self.folder), &d));
        if let Err(e) = r {
            eprintln!("pogue: {}: {e}", self.folder);
            // (an older one would be about another folder)
            let _ = std::fs::remove_file(file(&self.folder));
        }
    }

    fn put(&mut self, d: &Path, names: &[PathBuf]) {
        for r in names {
            // (nothing behind a link: that is elsewhere)
            let behind = r.ancestors().skip(1).filter(|a| !a.as_os_str().is_empty()).any(|a| is_link(&d.join(a)));
            for r in r.ancestors().filter(|r| !behind && !r.as_os_str().is_empty()) {
                let p = d.join(r);
                let Ok(m) = p.symlink_metadata() else { continue };
                if let Some(i) = item_of(&p, &m) {
                    if matches!(i, Item::File(..)) {
                        self.changed.insert(encoded(r), (m.ctime(), m.ctime_nsec()));
                    }
                    self.items.insert(encoded(r), i);
                }
            }
        }
    }
}

/// The place of an item of a list.
fn at(d: &Path, rel: &str) -> Option<PathBuf> {
    let (mut out, b, mut i) = (Vec::new(), rel.as_bytes(), 0);
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(rel.get(i + 1..i + 3)?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Some(d.join(std::ffi::OsStr::from_bytes(&out)))
}

/// The folders that have a list, there or not: (the list, the folder). Only the start of each list is read, which says that.
fn folders() -> impl Iterator<Item = (PathBuf, PathBuf)> {
    std::fs::read_dir(home()).into_iter().flatten().flatten().filter_map(|e| {
        let mut head = Vec::new();
        std::fs::File::open(e.path()).ok()?.take(16 << 10).read_to_end(&mut head).ok()?;
        let name = serde_json::Deserializer::from_slice(head.strip_prefix(b"{\"folder\":")?).into_iter::<String>().next()?.ok()?;
        Some((e.path(), at(Path::new("/"), &name)?))
    })
}

/// Forget the lists of folders that have been gone for long: one may only have been put elsewhere for a while. An empty file
/// beside the list is from when its folder was first found missing.
fn tidy() {
    const LONG: Duration = Duration::from_secs(90 * 24 * 3600);
    for (list, d) in folders() {
        let missing = list.with_extension("missing");
        if d.symlink_metadata().is_ok() {
            let _ = std::fs::remove_file(missing);
        } else if d.parent().is_some_and(Path::is_dir) {
            match missing.metadata().and_then(|m| m.modified()) {
                Err(_) => drop(std::fs::write(missing, "")),
                Ok(t) if t.elapsed().is_ok_and(|t| t > LONG) => {
                    let _ = std::fs::remove_file(list).and_then(|()| std::fs::remove_file(missing));
                }
                Ok(_) => {}
            }
        }
    }
}

/// Everything in a folder by its place in it. None: not all of it can be read, or another drive is in it.
pub fn all_in(d: &Path) -> Option<Vec<PathBuf>> {
    let all = super::own::walk(d, &BTreeSet::new())?;
    Some(all.into_iter().skip(1).filter_map(|(p, _)| p.strip_prefix(d).ok().map(Path::to_path_buf)).collect())
}

/// Note what Pogue has put into a folder that it has just made for this. `one`: for one game only.
pub fn note(d: &Path, names: &[PathBuf], one: bool) {
    put_down(d, names, one, false);
}

fn put_down(d: &Path, names: &[PathBuf], one: bool, by_installer: bool) {
    let at = trail(d).1;
    if cfg!(test) || id(&at).is_none() {
        return;
    }
    let _one = util::alone("put-there");
    tidy();
    let mut list = List { folder: encoded(&at), made: made(&at), one, by_installer, items: BTreeMap::new(), changed: BTreeMap::new() };
    list.put(&at, names);
    list.write();
}

/// Note what Pogue has put into a folder that is there for more than that. `start`: also when it has no list yet.
pub fn add(d: &Path, names: &[PathBuf], start: bool) {
    let at = trail(d).1;
    if cfg!(test) || names.is_empty() || id(&at).is_none() {
        return;
    }
    let _one = util::alone("put-there");
    let new = || List { folder: encoded(&at), made: made(&at), one: false, by_installer: false, items: BTreeMap::new(), changed: BTreeMap::new() };
    if let Some(mut list) = List::of(&at).or_else(|| start.then(new)) {
        list.put(&at, names);
        list.write();
    }
}

/// Run something of Pogue's own that changes how files in this folder may be used, and nothing in them: those that were as they
/// were put there still are.
pub fn unchanged(d: &Path, change: impl FnOnce()) {
    let _one = util::alone("put-there");
    let noted = Noted::around(&trail(d).1);
    let were: Vec<String> = noted.iter().flat_map(|n| n.items.keys().filter(|r| at(&n.folder, r).is_some_and(|p| n.is_surely_as_put(&p))).cloned()).collect();
    change();
    if let Some((n, mut list)) = noted.and_then(|n| List::of(&n.folder).map(|l| (n, l))) {
        for r in were {
            let Some(p) = at(&n.folder, &r) else { continue };
            if let Some(m) = p.symlink_metadata().ok().filter(|m| m.is_file() && item_of(&p, m).as_ref() == n.items.get(&r)) {
                list.changed.insert(r, (m.ctime(), m.ctime_nsec()));
            }
        }
        list.write();
    }
}

impl Noted {
    /// This very folder's.
    pub fn of(d: &Path) -> Option<Noted> {
        List::of(d).filter(|l| !l.items.is_empty()).map(|l| Noted { folder: d.into(), one: l.one, by_installer: l.by_installer, items: l.items, changed: l.changed })
    }

    /// The nearest folder with a list that this place is, or is in.
    pub fn around(p: &Path) -> Option<Noted> {
        p.ancestors().find_map(Noted::of)
    }

    /// Those in this folder, itself among them.
    pub fn within(d: &Path) -> Vec<Noted> {
        folders().map(|x| x.1).filter(|f| f.starts_with(d)).filter_map(|f| Noted::of(&f)).collect()
    }

    /// Whether Pogue put this there: the same kind of thing is still there under that name.
    pub fn has(&self, p: &Path) -> bool {
        let noted = p.strip_prefix(&self.folder).ok().and_then(|r| self.items.get(&encoded(r)));
        noted.is_some_and(|i| match (i, item(p)) {
            (Item::File(..), Some(Item::File(..))) | (Item::Folder, Some(Item::Folder)) => true,
            (Item::Link(a), Some(Item::Link(b))) => *a == b,
            _ => false,
        })
    }

    /// Whether it is also as it was then: a file that somebody has written into since has another size or time, or was changed
    /// later. (Some drives keep only the one time, which may be an earlier one.)
    pub fn is_as_put(&self, p: &Path) -> bool {
        self.compared(p).is_some_and(|c| c.is_none_or(|(now, then)| now <= then))
    }

    /// The same without any doubt, for what is deleted for good.
    pub fn is_surely_as_put(&self, p: &Path) -> bool {
        self.compared(p).is_some_and(|c| c.is_some_and(|(now, then)| now == then))
    }

    /// Whether the list says of each file when it was changed.
    pub fn is_sure(&self) -> bool {
        self.items.iter().all(|(r, i)| !matches!(i, Item::File(..)) || self.changed.contains_key(r))
    }

    /// For what has the size and time that it had: when it was changed, now and then, if the list says so. (Folders and links
    /// have nothing in them that could be lost.)
    fn compared(&self, p: &Path) -> Option<Option<(Changed, Changed)>> {
        let r = encoded(p.strip_prefix(&self.folder).ok()?);
        let m = p.symlink_metadata().ok()?;
        if item_of(p, &m).as_ref() != Some(self.items.get(&r)?) {
            return None;
        }
        Some(if m.is_file() { self.changed.get(&r).map(|then| ((m.ctime(), m.ctime_nsec()), *then)) } else { Some(((0, 0), (0, 0))) })
    }
}

/// What an installer is about to change: the folders with a list in this prefix, with what is in them.
pub struct Before(Vec<(PathBuf, BTreeSet<PathBuf>)>);

/// None: a game is running, and may write there too.
pub fn before(prefix: &Path) -> Option<Before> {
    let c = trail(&prefix.join("drive_c")).1;
    crate::play::all_alive().is_empty().then(|| Before(Noted::within(&c).into_iter().filter_map(|n| Some((n.folder.clone(), all_in(&n.folder)?.into_iter().collect()))).collect()))
}

impl Before {
    /// The installer is done. `new`: the folders that weren't there before.
    pub fn after(self, new: Vec<PathBuf>) {
        if !crate::play::all_alive().is_empty() {
            return;
        }
        // (C:\Games, or Program Files: more games come into it)
        for d in new.into_iter().filter(|d| !is_general(&trail(d).1)) {
            if let Some(all) = all_in(&d) {
                put_down(&d, &all, false, true);
            }
        }
        for (d, had) in self.0 {
            // (what the player may have put into an older game's folder meanwhile isn't the installer's)
            let now: Vec<PathBuf> = all_in(&d).unwrap_or_default().into_iter().filter(|p| !had.contains(p) && !is_kept_by_people(p)).collect();
            add(&d, &now, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a drive that doesn't say when a folder was made, it is known by what is in it.
    #[test]
    fn a_folder_with_no_time() {
        let d = std::env::temp_dir().canonicalize().unwrap().join(format!("pogue-noted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a é%")).unwrap();
        let names = ["1", "2", "3", "a é%/4"].map(PathBuf::from);
        names.iter().for_each(|n| std::fs::write(d.join(n), "x").unwrap());
        let mut list = List { folder: encoded(&d), made: None, one: true, by_installer: false, items: BTreeMap::new(), changed: BTreeMap::new() };
        list.put(&d, &names);
        assert_eq!(list.items.len(), 5);
        let noted = Noted { folder: d.clone(), one: true, by_installer: false, items: list.items.clone(), changed: list.changed.clone() };
        assert!(list.is_about(&d) && noted.has(&d.join("a é%/4")) && noted.has(&d.join("a é%")) && !noted.has(&d.join("5")));
        assert!(noted.is_sure() && noted.is_surely_as_put(&d.join("1")));
        // (a drive that keeps only one time; and an older list)
        let with = |changed: BTreeMap<String, Changed>| Noted { folder: d.clone(), one: true, by_installer: false, items: list.items.clone(), changed };
        let (one_time, old) = (with(list.changed.iter().map(|(r, t)| (r.clone(), (t.0 + 5, 0))).collect()), with(BTreeMap::new()));
        assert!(one_time.is_as_put(&d.join("1")) && !one_time.is_surely_as_put(&d.join("1")));
        assert!(old.is_as_put(&d.join("1")) && !old.is_surely_as_put(&d.join("1")) && !old.is_sure());
        // two of four are others by now, then three
        // (the same where the drive gave it another number)
        let mut other = list.clone();
        other.made = made(&d).map(|m| Made { inode: m.inode + 1, ..m });
        for (n, is) in [("1", true), ("2", true), ("3", false)] {
            std::fs::write(d.join(n), "somebody else's").unwrap();
            assert_eq!((list.is_about(&d), other.is_about(&d)), (is, is), "{n}");
            assert!(noted.has(&d.join(n)) && !noted.is_as_put(&d.join(n)));
        }
        // (one that has become something else isn't what was put there)
        std::fs::remove_file(d.join("1")).unwrap();
        std::os::unix::fs::symlink("2", d.join("1")).unwrap();
        assert!(!noted.has(&d.join("1")));
        list.made = made(&d).map(|m| Made { created: m.created + 1, ..m });
        assert!(list.made.is_none() || !list.is_about(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
