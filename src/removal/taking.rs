//! Moving what goes to the Trash, or for a few things of Pogue's own, deleting it. Whatever was decided before is looked at
//! again here, right before each single move: that it is the same file or folder, that nothing in it must stay, and that no
//! other drive is mounted in it.
use super::own::walk;
use super::world::{above, id, is_link, is_there, place, Id, World};
use super::Target;
use crate::trash;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, OsStr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq)]
pub enum How {
    Trash,
    /// Only what isn't the player's choice: games the arcade put there itself.
    ForGood,
}

fn changed() -> String {
    t!("it has changed meanwhile").into()
}

/// Something that stays, by whatever name it is reached.
struct Kept {
    path: PathBuf,
    is: Option<Id>,
    above: BTreeSet<Id>,
}

/// Take what is at this place, but not what is in `keep`: around that, each part of it by itself.
pub fn take(t: &Target, keep: &[PathBuf], w: &World, how: How) -> Result<(), String> {
    if !is_there(&t.path) {
        return Ok(());
    }
    same(&t.path, t.is, t.link)?;
    if w.keeps(&t.path, t.prefix).is_some() {
        return Err(changed());
    }
    let kept: Vec<Kept> = keep.iter().filter(|k| is_there(k)).map(|k| Kept { path: k.clone(), is: id(&place(k).unwrap_or_else(|| k.clone())), above: above(k) }).collect();
    if kept.iter().any(|k| k.is == Some(t.is)) {
        return Ok(());
    }
    // (by what it is in, not by its name: it may be reached through a link, or another mount)
    let inside: Vec<&Kept> = kept.iter().filter(|k| !t.link && (k.above.contains(&t.is) || k.path.starts_with(&t.path))).collect();
    if inside.is_empty() {
        return piece(&t.path, t.is, w, how);
    }
    let (mut parts, mut met) = (Vec::new(), BTreeSet::new());
    around(&t.path, &inside, &mut parts, &mut met)?;
    if !inside.iter().all(|k| k.is.is_some_and(|i| met.contains(&i)) || inside.iter().any(|o| o.is != k.is && o.is.is_some_and(|i| met.contains(&i) && k.above.contains(&i)))) {
        return Err(changed());
    }
    let mut failed = Ok(());
    for (p, is) in parts {
        if let Err(e) = same(&p, is, is_link(&p)).and_then(|()| piece(&p, is, w, how)) {
            failed = failed.and(Err(format!("{}: {e}", p.display())));
        }
    }
    failed
}

/// Everything in a folder that isn't, nor holds, what stays.
fn around(d: &Path, kept: &[&Kept], parts: &mut Vec<(PathBuf, Id)>, met: &mut BTreeSet<Id>) -> Result<(), String> {
    for e in std::fs::read_dir(d).map_err(|e| e.to_string())? {
        let p = e.map_err(|e| e.to_string())?.path();
        let is = id(&p).ok_or_else(changed)?;
        if kept.iter().any(|k| k.is == Some(is)) {
            met.insert(is);
        } else if !is_link(&p) && kept.iter().any(|k| k.above.contains(&is)) {
            around(&p, kept, parts, met)?;
        } else if !kept.iter().any(|k| k.above.contains(&is)) {
            // (a link on the way to what stays: it stays too)
            parts.push((p, is));
        }
    }
    Ok(())
}

/// Still where it was, and what it was: no folder on the way became a link to somewhere else.
fn same(p: &Path, is: Id, link: bool) -> Result<(), String> {
    if place(p).as_deref() != Some(p) || is_link(p) != link || id(p) != Some(is) { Err(changed()) } else { Ok(()) }
}

/// One file, link or whole folder, with nothing in it that stays.
fn piece(p: &Path, is: Id, w: &World, how: How) -> Result<(), String> {
    if w.guards(is) {
        return Err(changed());
    }
    let mut plan = BTreeMap::from([(is, false)]);
    if p.is_dir() && !is_link(p) {
        let all = walk(p, &BTreeSet::new()).ok_or_else(|| t!("not all of it can be read, or another drive is in it").to_string())?;
        for (f, is_dir) in &all {
            let i = id(f).ok_or_else(changed)?;
            if w.guards(i) {
                return Err(changed());
            }
            plan.insert(i, *is_dir);
        }
    }
    same(p, is, is_link(p))?;
    match how {
        How::Trash => trash::put(p, is).map(|_| ()),
        How::ForGood => delete(p, &plan).map_err(|e| e.to_string()),
    }
}

/// Something in the folders Pogue keeps for the games themselves (a console's saves, a Store app's data): to the Trash.
pub fn take_own(p: &Path, w: &World) -> Result<(), String> {
    let Some(at) = place(p) else { return Err(changed()) };
    match id(&at) {
        Some(is) => piece(&at, is, w, How::Trash),
        None => Ok(()),
    }
}

/// Delete by open folders, so that nothing renamed meanwhile leads elsewhere, and only what was looked at.
fn delete(p: &Path, plan: &BTreeMap<Id, bool>) -> std::io::Result<()> {
    fn stat(d: &OwnedFd, n: &OsStr) -> std::io::Result<(Id, u32)> {
        let n = CString::new(n.as_bytes())?;
        let mut m = std::mem::MaybeUninit::<libc::stat>::uninit();
        if unsafe { libc::fstatat(d.as_raw_fd(), n.as_ptr(), m.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let m = unsafe { m.assume_init() };
        #[allow(clippy::unnecessary_cast)]
        Ok(((m.st_dev as u64, m.st_ino as u64), m.st_mode as u32))
    }
    fn go(d: &OwnedFd, n: &OsStr, plan: &BTreeMap<Id, bool>) -> std::io::Result<()> {
        let (is, mode) = stat(d, n)?;
        if !plan.contains_key(&is) {
            return Err(std::io::Error::other(changed()));
        }
        let name = CString::new(n.as_bytes())?;
        let is_dir = mode & libc::S_IFMT == libc::S_IFDIR;
        if is_dir {
            let fd = unsafe { libc::openat(d.as_raw_fd(), name.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let fd = unsafe { OwnedFd::from_raw_fd(fd) };
            // (folders copied from a CD can't be written to)
            if mode & 0o700 != 0o700 {
                unsafe { libc::fchmod(fd.as_raw_fd(), (mode & 0o7777 | 0o700) as libc::mode_t) };
            }
            let names: Vec<_> = std::fs::read_dir(format!("/proc/self/fd/{}", fd.as_raw_fd()))?.map(|e| e.map(|e| e.file_name())).collect::<std::io::Result<_>>()?;
            for n in names {
                go(&fd, &n, plan)?;
            }
        }
        let flag = if is_dir { libc::AT_REMOVEDIR } else { 0 };
        if unsafe { libc::unlinkat(d.as_raw_fd(), name.as_ptr(), flag) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }
    let up = std::fs::File::options().read(true).custom_flags(libc::O_DIRECTORY).open(p.parent().unwrap_or(Path::new("/")))?;
    go(&up.into(), p.file_name().unwrap_or_default(), plan)
}
