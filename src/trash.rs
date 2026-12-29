//! The desktop's Trash, by the freedesktop specification: what is put there can be put back by any file manager. Something is
//! only ever renamed into a Trash on its own drive, never copied, and never deleted instead: where that can't be done it
//! stays where it is.
use crate::{gamesdir, paths, play, util};
use std::ffi::{CString, OsStr, OsString};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

type Io<T> = std::io::Result<T>;

/// One Trash. `top`: the drive's, whose files are written down by their place on that drive.
struct Bin {
    dir: PathBuf,
    top: Option<PathBuf>,
}

fn me() -> u32 {
    unsafe { libc::geteuid() }
}

fn other(e: impl Into<String>) -> std::io::Error {
    std::io::Error::other(e.into())
}

/// A folder only for this user: there, or made now. Never a link, nor somebody else's.
fn private(d: &Path) -> Io<()> {
    match std::fs::DirBuilder::new().mode(0o700).create(d) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let m = d.symlink_metadata()?;
    if m.is_dir() && m.uid() == me() { Ok(()) } else { Err(other(d.display().to_string())) }
}

/// The user's own Trash, which is for what is on the same drive.
fn at_home() -> Io<Bin> {
    let dir = paths::desktop_data_home().join("Trash");
    if !dir.is_dir() {
        std::fs::create_dir_all(paths::desktop_data_home())?;
        private(&dir)?;
    }
    Ok(Bin { dir, top: None })
}

/// Those at the top of a drive: in the one its owner made for everybody, if that is safe to use, else the user's own.
fn on_drive(top: &Path) -> Vec<Io<Bin>> {
    let all = top.join(".Trash");
    let shared = all.symlink_metadata().is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0).then(|| all.join(me().to_string()));
    shared.into_iter().chain([top.join(format!(".Trash-{}", me()))])
        .map(|dir| private(&dir).map(|()| Bin { dir, top: Some(top.into()) })).collect()
}

/// The top of the drive something is on.
fn top_of(p: &Path) -> Option<PathBuf> {
    gamesdir::mounts().into_iter().filter(|m| p.starts_with(m) && m != p).max_by_key(|m| m.components().count())
}

fn encoded(p: &Path) -> String {
    p.as_os_str().as_bytes().iter().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => (*b as char).to_string(),
        b => format!("%{b:02X}"),
    }).collect()
}

/// The nth name for something in a Trash that has others of the same name: "kites.2.iso".
fn nth(name: &OsStr, n: u32, is_dir: bool) -> OsString {
    // (room for ".trashinfo" and the number, in what a file's name may take)
    let cut = |b: &[u8], most: usize| b[..b.len().min(most)].to_vec();
    let b = name.as_bytes();
    if n == 1 && b.len() <= 240 {
        return name.into();
    }
    let dot = b.iter().rposition(|c| *c == b'.').filter(|i| *i > 0 && !is_dir && b.len() - i < 20).unwrap_or(b.len());
    let mut out = cut(&b[..dot], 210);
    if n > 1 {
        out.extend(format!(".{n}").bytes());
    }
    out.extend(&b[dot..]);
    OsString::from_vec(out)
}

/// Rename, never over something that is there.
fn rename_new(from: (&std::fs::File, &OsStr), to: (&std::fs::File, &OsStr)) -> Io<()> {
    let c = |s: &OsStr| CString::new(s.as_bytes()).map_err(|e| other(e.to_string()));
    let (a, b) = (c(from.1)?, c(to.1)?);
    let call = |flags| match unsafe { libc::renameat2(from.0.as_raw_fd(), a.as_ptr(), to.0.as_raw_fd(), b.as_ptr(), flags) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    };
    match call(libc::RENAME_NOREPLACE) {
        // (a file system that doesn't know how: the name was taken by its .trashinfo, which every Trash respects)
        Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP)) => {
            let mut m = std::mem::MaybeUninit::<libc::stat>::uninit();
            if unsafe { libc::fstatat(to.0.as_raw_fd(), b.as_ptr(), m.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } == 0 {
                return Err(std::io::Error::from_raw_os_error(libc::EEXIST));
            }
            call(0)
        }
        r => r,
    }
}

fn folder(d: &Path) -> Io<std::fs::File> {
    std::fs::File::options().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(d)
}

/// What a name in an open folder is now.
fn there(d: &std::fs::File, name: &OsStr) -> Option<(u64, u64)> {
    let name = CString::new(name.as_bytes()).ok()?;
    let mut m = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstatat(d.as_raw_fd(), name.as_ptr(), m.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return None;
    }
    let m = unsafe { m.assume_init() };
    #[allow(clippy::unnecessary_cast)]
    Some((m.st_dev as u64, m.st_ino as u64))
}

impl Bin {
    /// Put something in it that is this file or folder (device and inode), and nothing else that has its name by now.
    fn take(&self, p: &Path, is: (u64, u64)) -> Io<PathBuf> {
        let (files, info) = (self.dir.join("files"), self.dir.join("info"));
        for d in [&files, &info] {
            private(d)?;
        }
        let name = p.file_name().ok_or_else(|| other(p.display().to_string()))?;
        let (from, to) = (folder(p.parent().unwrap_or(Path::new("/")))?, folder(&files)?);
        let is_dir = p.symlink_metadata()?.is_dir();
        let was = match &self.top {
            Some(top) => p.strip_prefix(top).map_err(|e| other(e.to_string()))?,
            None => p,
        };
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", encoded(was), play::local_time_of(util::now(), "%Y-%m-%dT%H:%M:%S"));
        for n in 1..10_000 {
            let new = nth(name, n, is_dir);
            let mut about = new.clone();
            about.push(".trashinfo");
            let about = info.join(about);
            // (this takes the name)
            let mut f = match std::fs::File::options().write(true).create_new(true).mode(0o600).open(&about) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                f => f?,
            };
            let moved = f.write_all(text.as_bytes()).and_then(|()| f.sync_all()).and_then(|()| {
                if there(&from, name) != Some(is) {
                    return Err(other(t!("it has changed meanwhile")));
                }
                match rename_new((&from, name), (&to, &new)) {
                    // (a folder that can't be written to, as from a CD, can't be moved to another one either)
                    Err(e) if is_dir && e.kind() == std::io::ErrorKind::PermissionDenied => {
                        let mode = p.symlink_metadata()?.permissions().mode();
                        if mode & 0o200 != 0 {
                            return Err(e);
                        }
                        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode | 0o200))?;
                        let r = rename_new((&from, name), (&to, &new));
                        let at = if r.is_ok() { files.join(&new) } else { p.to_path_buf() };
                        let _ = std::fs::set_permissions(at, std::fs::Permissions::from_mode(mode));
                        r
                    }
                    r => r,
                }
            });
            match moved {
                Ok(()) if there(&to, &new) == Some(is) => return Ok(files.join(new)),
                Ok(()) => {
                    // something else took its place at the last moment: back with it
                    if rename_new((&to, &new), (&from, name)).is_ok() {
                        let _ = std::fs::remove_file(&about);
                    }
                    return Err(other(t!("it has changed meanwhile")));
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&about);
                    if e.raw_os_error() != Some(libc::EEXIST) {
                        return Err(e);
                    }
                }
            }
        }
        Err(other(files.display().to_string()))
    }
}

/// Put a file, a folder with all that is in it, or a link itself in the Trash. `is`: its device and inode. Where it is then;
/// or why it is where it was.
pub fn put(p: &Path, is: (u64, u64)) -> Result<PathBuf, String> {
    let dev = |d: &Path| d.metadata().ok().map(|m| m.dev());
    let other_drive = |e: &std::io::Error| e.raw_os_error() == Some(libc::EXDEV);
    if paths::desktop_data_home().ancestors().find_map(dev) == Some(is.0) {
        match at_home().and_then(|b| b.take(p, is)) {
            // (another drive after all: one is mounted twice, or a part of it)
            Err(e) if other_drive(&e) => {}
            r => return r.map_err(|e| e.to_string()),
        }
    }
    let mut why = None;
    for bin in top_of(p).filter(|t| dev(t) == Some(is.0)).iter().flat_map(|t| on_drive(t)) {
        match bin.and_then(|b| b.take(p, is)) {
            Ok(at) => return Ok(at),
            Err(e) => why = Some(e),
        }
    }
    let none = t!("there is no Trash on its drive");
    Err(why.filter(|e| !other_drive(e)).map_or_else(|| none.to_string(), |e| format!("{none} ({e})")))
}

/// The same for something Pogue has just made.
pub fn put_new(p: &Path) -> Result<PathBuf, String> {
    let m = p.symlink_metadata().map_err(|e| e.to_string())?;
    put(p, (m.dev(), m.ino()))
}

/// Delete a file for good that `put_new` has just put there, as it wasn't needed after all.
pub fn take_out(at: &Path) -> Io<()> {
    std::fs::remove_file(at)?;
    let mut about = at.file_name().unwrap_or_default().to_os_string();
    about.push(".trashinfo");
    match at.parent().and_then(Path::parent) {
        Some(bin) => std::fs::remove_file(bin.join("info").join(about)),
        None => Ok(()),
    }
}

/// Whether something is in a Trash already, or has the user's own in it, by whatever links either is reached.
pub fn is_around_one(p: &Path) -> bool {
    let (at, bin) = (resolved(p), resolved(&paths::desktop_data_home().join("Trash")));
    at.starts_with(&bin) || bin.starts_with(&at) || at.components().any(|c| is_named_so(&c.as_os_str().to_string_lossy()))
}

/// (a drive's)
pub fn is_named_so(name: &str) -> bool {
    name == ".Trash" || name.strip_prefix(".Trash-").is_some_and(|u| u.chars().all(|c| c.is_ascii_digit()))
}

/// With the links of all that is there resolved (but not its own).
fn resolved(p: &Path) -> PathBuf {
    let up = p.parent().map(|d| d.canonicalize().unwrap_or_else(|_| if d == Path::new("/") { d.into() } else { resolved(d) }));
    let at = up.unwrap_or_default().join(p.file_name().unwrap_or_default());
    // (the Trash itself may be a link)
    if at.file_name().is_some_and(|n| n == "Trash") { at.canonicalize().unwrap_or(at) } else { at }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_in_the_trash() {
        assert_eq!(nth("kites.iso".as_ref(), 1, false), "kites.iso");
        assert_eq!(nth("kites.iso".as_ref(), 2, false), "kites.2.iso");
        assert_eq!(nth("Kites 1.2".as_ref(), 2, true), "Kites 1.2.2");
        assert_eq!(nth(".kites".as_ref(), 3, false), ".kites.3");
        assert!(nth("k".repeat(255).as_ref(), 2, false).len() <= 240);
        assert_eq!(encoded(Path::new("/a b/ü%")), "/a%20b/%C3%BC%25");
    }

    /// A drive's own Trash: the one for everybody only as the specification wants it.
    #[test]
    fn on_a_drive() {
        let top = std::env::temp_dir().canonicalize().unwrap().join(format!("pogue-trash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(top.join("away")).unwrap();
        let used = || on_drive(&top).into_iter().flatten().map(|b| b.dir.strip_prefix(&top).unwrap().to_path_buf()).next().unwrap();
        let own = PathBuf::from(format!(".Trash-{}", me()));
        assert_eq!(used(), own);
        // a link, and a folder that isn't sticky: not used
        std::os::unix::fs::symlink("away", top.join(".Trash")).unwrap();
        assert_eq!(used(), own);
        std::fs::remove_file(top.join(".Trash")).unwrap();
        std::fs::create_dir(top.join(".Trash")).unwrap();
        assert_eq!(used(), own);
        std::fs::set_permissions(top.join(".Trash"), std::fs::Permissions::from_mode(0o1777)).unwrap();
        assert_eq!(used(), Path::new(".Trash").join(me().to_string()));
        // the user's own is a link: neither
        std::fs::remove_dir_all(top.join(".Trash")).unwrap();
        std::fs::remove_dir_all(top.join(&own)).unwrap();
        std::os::unix::fs::symlink("away", top.join(&own)).unwrap();
        assert!(on_drive(&top).into_iter().all(|b| b.is_err()));
        // names by their place on the drive, and one that is taken
        std::fs::remove_file(top.join(&own)).unwrap();
        let bin = || on_drive(&top).remove(0).unwrap();
        for i in 1..3 {
            std::fs::create_dir(top.join("Kites é")).unwrap();
            let m = top.join("Kites é").metadata().unwrap();
            bin().take(&top.join("Kites é"), (m.dev(), m.ino())).unwrap();
            let name = if i == 1 { "Kites é".to_string() } else { format!("Kites é.{i}") };
            assert!(top.join(&own).join("files").join(&name).is_dir());
            let about = std::fs::read_to_string(top.join(&own).join("info").join(format!("{name}.trashinfo"))).unwrap();
            assert!(about.starts_with("[Trash Info]\nPath=Kites%20%C3%A9\nDeletionDate=20"), "{about}");
        }
        // what isn't the same any more stays
        std::fs::create_dir(top.join("Kites é")).unwrap();
        assert!(bin().take(&top.join("Kites é"), (0, 0)).is_err());
        assert!(top.join("Kites é").is_dir() && std::fs::read_dir(top.join(&own).join("info")).unwrap().count() == 2);
        std::fs::remove_dir_all(&top).unwrap();
    }
}
