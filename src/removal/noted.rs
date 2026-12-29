//! The files that Pogue put somewhere itself when it unpacked, received or installed a game: a list for each such folder. What
//! is on it is the game's, also once it has been changed; what isn't was put there by somebody else, or by the game. A list that
//! is missing, damaged or about another folder says nothing, and never that everything is the game's.
use super::world::{id, is_general, is_link, trail};
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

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
    /// By their place in the folder.
    items: BTreeMap<String, Item>,
}

/// A folder with its list.
pub struct Noted {
    pub folder: PathBuf,
    pub one: bool,
    items: BTreeMap<String, Item>,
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
    let m = p.symlink_metadata().ok()?;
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
            Some(m) => made(d).as_ref() == Some(m),
            // (nothing says when it was made, and the number may be another folder's by now: it is known by what is in it)
            None => {
                let files: Vec<_> = self.items.iter().filter(|(_, i)| matches!(i, Item::File(..))).collect();
                let as_noted = files.iter().filter(|(r, i)| at(d, r).and_then(|p| item(&p)).as_ref() == Some(i)).count();
                as_noted > 0 && as_noted * 2 >= files.len()
            }
        }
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
                if let Some(i) = item(&d.join(r)) {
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

/// Forget the lists of folders that are gone (not of those on a drive that isn't there).
fn tidy() {
    for e in std::fs::read_dir(home()).into_iter().flatten().flatten() {
        let folder = std::fs::read(e.path()).ok().and_then(|d| serde_json::from_slice::<List>(&d).ok()).and_then(|l| at(Path::new("/"), &l.folder));
        if folder.is_some_and(|d| d.symlink_metadata().is_err() && d.parent().is_some_and(Path::is_dir)) {
            let _ = std::fs::remove_file(e.path());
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
    let at = trail(d).1;
    if cfg!(test) || id(&at).is_none() {
        return;
    }
    let _one = util::alone("put-there");
    tidy();
    let mut list = List { folder: encoded(&at), made: made(&at), one, items: BTreeMap::new() };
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
    let new = || List { folder: encoded(&at), made: made(&at), one: false, items: BTreeMap::new() };
    if let Some(mut list) = List::of(&at).or_else(|| start.then(new)) {
        list.put(&at, names);
        list.write();
    }
}

impl Noted {
    fn of(d: &Path) -> Option<Noted> {
        List::of(d).filter(|l| !l.items.is_empty()).map(|l| Noted { folder: d.into(), one: l.one, items: l.items })
    }

    /// The nearest folder with a list that this place is, or is in.
    pub fn around(p: &Path) -> Option<Noted> {
        p.ancestors().find_map(Noted::of)
    }

    /// Those in this folder, itself among them.
    pub fn within(d: &Path) -> Vec<Noted> {
        let lists = std::fs::read_dir(home()).into_iter().flatten().flatten().filter_map(|e| serde_json::from_slice::<List>(&std::fs::read(e.path()).ok()?).ok());
        lists.filter_map(|l| at(Path::new("/"), &l.folder)).filter(|f| f.starts_with(d)).filter_map(|f| Noted::of(&f)).collect()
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
                note(&d, &all, false);
            }
        }
        for (d, had) in self.0 {
            let now: Vec<PathBuf> = all_in(&d).unwrap_or_default().into_iter().filter(|p| !had.contains(p)).collect();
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
        let mut list = List { folder: encoded(&d), made: None, one: true, items: BTreeMap::new() };
        list.put(&d, &names);
        assert_eq!(list.items.len(), 5);
        let noted = Noted { folder: d.clone(), one: true, items: list.items.clone() };
        assert!(list.is_about(&d) && noted.has(&d.join("a é%/4")) && noted.has(&d.join("a é%")) && !noted.has(&d.join("5")));
        // two of four are others by now, then three
        for (n, is) in [("1", true), ("2", true), ("3", false)] {
            std::fs::write(d.join(n), "somebody else's").unwrap();
            assert_eq!(list.is_about(&d), is, "{n}");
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
