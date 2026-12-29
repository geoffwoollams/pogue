//! Moving what goes to the Trash; and for games that a desk sent, deleting what came with them (`noted`) and is as it was then.
//! Whatever was decided before is looked at again here, right before each single move: that it is the same file or folder, that
//! nothing in it must stay, and that no other drive is mounted in it.
use super::noted::Noted;
use super::own::{is_wines, name_of, walk};
use super::world::{above, id, is_link, is_there, place, Id, World};
use super::Target;
use crate::trash;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, OsStr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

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
pub fn take(t: &Target, keep: &[PathBuf], w: &World) -> Result<(), String> {
    if !is_there(&t.path) {
        return Ok(());
    }
    same(&t.path, t.is, t.link)?;
    if w.keeps(&t.path, t.what).is_some() {
        return Err(changed());
    }
    let kept: Vec<Kept> = keep.iter().filter(|k| is_there(k)).map(|k| Kept { path: k.clone(), is: id(&place(k).unwrap_or_else(|| k.clone())), above: above(k) }).collect();
    if kept.iter().any(|k| k.is == Some(t.is)) {
        return Ok(());
    }
    // (by what it is in, not by its name: it may be reached through a link, or another mount)
    let inside: Vec<&Kept> = kept.iter().filter(|k| !t.link && (k.above.contains(&t.is) || k.path.starts_with(&t.path))).collect();
    if inside.is_empty() {
        return piece(&t.path, t.is, w);
    }
    let (mut parts, mut met) = (Vec::new(), BTreeSet::new());
    around(&t.path, &inside, &mut parts, &mut met)?;
    if !inside.iter().all(|k| k.is.is_some_and(|i| met.contains(&i)) || inside.iter().any(|o| o.is != k.is && o.is.is_some_and(|i| met.contains(&i) && k.above.contains(&i)))) {
        return Err(changed());
    }
    let mut failed = Ok(());
    for (p, is) in parts {
        if let Err(e) = same(&p, is, is_link(&p)).and_then(|()| piece(&p, is, w)) {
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
fn piece(p: &Path, is: Id, w: &World) -> Result<(), String> {
    if w.guards(is) {
        return Err(changed());
    }
    if p.is_dir() && !is_link(p) {
        let all = walk(p, &BTreeSet::new()).ok_or_else(|| t!("not all of it can be read, or another drive is in it").to_string())?;
        for (f, is_dir) in &all {
            // (another drive's Trash, when that drive was copied; the user's own is one that `keeps` knows)
            if w.guards(id(f).ok_or_else(changed)?) || *is_dir && trash::is_named_so(&name_of(f)) {
                return Err(changed());
            }
        }
    }
    same(p, is, is_link(p))?;
    trash::put(p, is).map(|_| ())
}

/// Something in the folders Pogue keeps for the games themselves (a console's saves, a Store app's data): to the Trash.
pub fn take_own(p: &Path, w: &World) -> Result<(), String> {
    let Some(at) = place(p) else { return Err(changed()) };
    match id(&at) {
        Some(is) => piece(&at, is, w),
        None => Ok(()),
    }
}

/// Delete for good what is in this folder (`place`), or this file, and is on the list of what Pogue put into the folder `list`,
/// as it was put there; then the folders that came with it and have nothing in them any more. One that has been changed since
/// goes to the Trash, and so does all of it where an older list can't tell. Everything else stays. `prefix`: it is a whole prefix
/// that came: Wine's own files at its top and its drives go too, and the rest to the Trash (games keep scores in Windows' folders).
pub fn delete_noted(at: &Path, list: &Path, prefix: bool, w: &World) -> Result<(), String> {
    let Some(list) = Noted::of(list).filter(|_| !is_link(at)) else { return Ok(()) };
    let all = if at.is_dir() { walk(at, &BTreeSet::new()).ok_or_else(|| t!("not all of it can be read, or another drive is in it").to_string())? } else { vec![(at.to_path_buf(), false)] };
    let (mut plan, mut other) = (BTreeMap::new(), Vec::new());
    let sure = list.is_sure();
    let wines = |p: &Path| prefix && !list.has(p) && p.strip_prefix(at).is_ok_and(|r| r.components().count() == 1 && is_wines(r) || r.starts_with("dosdevices") && is_link(p));
    for (p, is_dir) in &all {
        let i = id(p).ok_or_else(changed)?;
        let goes = sure && (list.is_surely_as_put(p) || list.folder == *p || wines(p));
        if !goes && !list.has(p) {
            continue;
        }
        if !is_dir && w.guards(i) {
            return Err(changed());
        }
        if goes {
            plan.insert(p.clone(), i);
        } else {
            other.push((p.clone(), i));
        }
    }
    if !sure {
        // (each folder with nothing else in it as a whole)
        let its = |p: &Path| list.has(p) || list.folder == p;
        let not_whole: BTreeSet<&Path> = all.iter().filter(|(p, _)| !its(p)).flat_map(|(p, _)| p.ancestors()).collect();
        let whole = |p: &Path| p.starts_with(at) && its(p) && !not_whole.contains(p);
        other = all.iter().filter(|(p, _)| whole(p) && !p.parent().is_some_and(whole)).map(|(p, _)| Ok((p.clone(), id(p).ok_or_else(changed)?))).collect::<Result<_, String>>()?;
    }
    let mut failed = Ok(());
    if !prefix {
        for (p, i) in other {
            if let Err(e) = piece(&p, i, w) {
                failed = failed.and(Err(format!("{}: {e}", p.display())));
            }
        }
    }
    // (and the folders those are in, up to this one)
    let around: BTreeSet<PathBuf> = plan.keys().flat_map(|p| p.ancestors().skip(1).take_while(|a| a.starts_with(at)).map(Path::to_path_buf)).collect();
    for d in around {
        plan.insert(d.clone(), id(&d).ok_or_else(changed)?);
    }
    if plan.contains_key(at) {
        delete(at, &plan).map_err(|e| e.to_string())?;
    }
    if prefix && is_there(at) {
        return piece(at, id(at).ok_or_else(changed)?, w);
    }
    failed
}

/// By open folders, so that nothing renamed meanwhile leads elsewhere, and only what was looked at.
fn delete(p: &Path, plan: &BTreeMap<PathBuf, Id>) -> std::io::Result<()> {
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
    /// `n` in the open folder `d` is what was at `p`.
    fn go(d: &OwnedFd, n: &OsStr, p: &Path, plan: &BTreeMap<PathBuf, Id>) -> std::io::Result<()> {
        let Some(was) = plan.get(p) else { return Ok(()) };
        let (is, mode) = stat(d, n)?;
        if is != *was {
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
                go(&fd, &n, &p.join(&n), plan)?;
            }
        }
        let flag = if is_dir { libc::AT_REMOVEDIR } else { 0 };
        if unsafe { libc::unlinkat(d.as_raw_fd(), name.as_ptr(), flag) } == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        // (somebody's files are in it: it stays with them)
        if is_dir && matches!(e.raw_os_error(), Some(libc::ENOTEMPTY | libc::EEXIST)) { Ok(()) } else { Err(e) }
    }
    let up = std::fs::File::options().read(true).custom_flags(libc::O_DIRECTORY).open(p.parent().unwrap_or(Path::new("/")))?;
    go(&up.into(), p.file_name().unwrap_or_default(), p, plan)
}
