//! Moving or copying a game into the folder of games so that nothing is lost, whenever it stops. On the same disk it is renamed.
//! Otherwise it is copied to a name aside in the folder it goes to, what was written is compared with the original, and only
//! then renamed into place; and only then, for a move, is the original deleted, file by file of what was copied. Nothing that
//! is there is written over. Links are copied as links: none is followed.
use crate::jobs::Ctx;
use crate::{archives, util};
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// What is to go.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// A game's own folder, which becomes the folder it goes into.
    Folder(PathBuf),
    /// A game's files, which go into a folder of their own as they lie below `base`.
    Files { base: PathBuf, files: Vec<PathBuf> },
}

impl What {
    pub fn base(&self) -> &Path {
        match self {
            What::Folder(d) => d,
            What::Files { base, .. } => base,
        }
    }

    /// Bytes in it (links count for nothing).
    pub fn size(&self) -> u64 {
        fn of(p: &Path) -> u64 {
            let Ok(m) = p.symlink_metadata() else { return 0 };
            if m.is_dir() {
                std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| of(&e.path())).sum()
            } else if m.is_file() {
                m.len()
            } else {
                0
            }
        }
        match self {
            What::Folder(d) => of(d),
            What::Files { files, .. } => files.iter().map(|f| of(f)).sum(),
        }
    }

    /// Whether the originals can all be deleted, so that a move can be one.
    pub fn can_delete(&self) -> bool {
        fn writable(d: &Path) -> bool {
            let Ok(c) = std::ffi::CString::new(d.as_os_str().as_bytes()) else { return false };
            unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
        }
        fn folders(d: &Path) -> bool {
            writable(d) && std::fs::read_dir(d).is_ok_and(|r| r.flatten().all(|e| !e.file_type().is_ok_and(|t| t.is_dir()) || folders(&e.path())))
        }
        match self {
            What::Folder(d) => d.parent().is_some_and(writable) && folders(d),
            What::Files { files, .. } => files.iter().all(|f| f.parent().is_some_and(writable)),
        }
    }
}

/// Where it all is now.
#[derive(Clone, Debug, Default)]
pub struct Done {
    /// The folder it is in.
    pub folder: PathBuf,
    /// Originals that stayed although it was to be a move: they couldn't be deleted, or there was more in the folder by then.
    pub left: Vec<PathBuf>,
    /// Renamed: the originals are no longer anywhere else.
    pub moved: bool,
}

impl Done {
    /// Where something that was at `old` is now.
    pub fn now(&self, what: &What, old: &Path) -> Option<PathBuf> {
        old.strip_prefix(what.base()).ok().map(|r| if r.as_os_str().is_empty() { self.folder.clone() } else { self.folder.join(r) })
    }
}

#[cfg(test)]
thread_local! {
    /// A step at which the next transfer on this thread fails, as a disk that is pulled out would make it.
    pub static FAIL_AT: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

fn step(_at: &'static str) -> Result<(), String> {
    #[cfg(test)]
    if FAIL_AT.with(|f| f.get()) == Some(_at) {
        return Err(format!("stopped at {_at}"));
    }
    Ok(())
}

/// Rename, never over something that is there.
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(std::io::Error::from);
    let (a, b) = (c(from)?, c(to)?);
    let call = |flags| match unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), flags) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    };
    match call(libc::RENAME_NOREPLACE) {
        // (a file system that doesn't know how)
        Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP)) => {
            if to.symlink_metadata().is_ok() {
                return Err(std::io::Error::from_raw_os_error(libc::EEXIST));
            }
            call(0)
        }
        r => r,
    }
}

/// `name` in `into`, or the next one like it that nothing has.
pub fn free_name(into: &Path, name: &str) -> PathBuf {
    let first = into.join(name);
    std::iter::once(first.clone()).chain((2u32..).map(|n| into.join(format!("{name} ({n})")))).find(|p| p.symlink_metadata().is_err()).unwrap_or(first)
}

/// Give `from` the first free name like `name` in `into`.
fn into_place(from: &Path, into: &Path, name: &str) -> std::io::Result<PathBuf> {
    loop {
        let to = free_name(into, name);
        match rename_new(from, &to) {
            // (somebody else took it just now)
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            r => return r.map(|()| to),
        }
    }
}

/// A folder aside in `into`, for what isn't all there yet.
fn aside(into: &Path) -> std::io::Result<PathBuf> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    loop {
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = into.join(format!(".pogue-coming-{}-{n}", std::process::id()));
        match std::fs::create_dir(&d) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            r => return r.map(|()| d),
        }
    }
}

/// Everything of `what`, by its place below the base: folders before what is in them.
fn list(what: &What) -> std::io::Result<Vec<(PathBuf, std::fs::Metadata)>> {
    fn walk(p: &Path, rel: &Path, out: &mut Vec<(PathBuf, std::fs::Metadata)>) -> std::io::Result<()> {
        let m = p.symlink_metadata()?;
        let dir = m.is_dir();
        out.push((rel.to_path_buf(), m));
        if dir {
            let mut names: Vec<OsString> = std::fs::read_dir(p)?.map(|e| e.map(|e| e.file_name())).collect::<std::io::Result<_>>()?;
            names.sort();
            for n in names {
                walk(&p.join(&n), &rel.join(&n), out)?;
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    match what {
        What::Folder(d) => walk(d, Path::new(""), &mut out)?,
        What::Files { base, files } => {
            let mut made = std::collections::BTreeSet::new();
            for f in files {
                let rel = f.strip_prefix(base).map_err(std::io::Error::other)?;
                // (the folders between them)
                let above: Vec<&Path> = rel.ancestors().skip(1).filter(|a| !a.as_os_str().is_empty()).collect();
                for a in above.into_iter().rev() {
                    if made.insert(a.to_path_buf()) {
                        out.push((a.to_path_buf(), base.join(a).symlink_metadata()?));
                    }
                }
                walk(f, rel, &mut out)?;
            }
        }
    }
    Ok(out)
}

fn same(a: &Path, b: &Path, stop: &dyn Fn() -> bool) -> std::io::Result<bool> {
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    // (read from the disk, as far as the system lets itself be told)
    unsafe { libc::posix_fadvise(std::os::fd::AsRawFd::as_raw_fd(&b), 0, 0, libc::POSIX_FADV_DONTNEED) };
    let (mut x, mut y) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    let fill = |f: &mut std::fs::File, buf: &mut [u8]| {
        let mut n = 0;
        while n < buf.len() {
            match f.read(&mut buf[n..])? {
                0 => break,
                got => n += got,
            }
        }
        Ok::<_, std::io::Error>(n)
    };
    loop {
        if stop() {
            return Err(std::io::Error::other("cancelled"));
        }
        let (n, m) = (fill(&mut a, &mut x)?, fill(&mut b, &mut y)?);
        if n != m || x[..n] != y[..m] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
    }
}

/// Copy all of it below `to` (which is there), and compare. `at` counts the bytes done, twice each: written and compared.
fn copy_checked(ctx: &Ctx, base: &Path, all: &[(PathBuf, std::fs::Metadata)], to: &Path, total: u64) -> Result<(), String> {
    let stop = || ctx.cancelled();
    let mut done = 0u64;
    let mut shown = 0;
    let mut say = |done: u64| {
        let now = (done.saturating_mul(100) / (2 * total).max(1)).min(100);
        if now != shown {
            shown = now;
            ctx.progress(Some(now as f32 / 100.0));
        }
    };
    for (rel, m) in all.iter().filter(|(r, _)| !r.as_os_str().is_empty()) {
        let (from, out) = (base.join(rel), to.join(rel));
        if stop() {
            return Err(t!("cancelled").into());
        }
        let plain = |e: std::io::Error| archives::plain(&e, &out);
        if m.is_dir() {
            std::fs::create_dir(&out).map_err(plain)?;
        } else if m.is_file() || m.is_symlink() {
            step("copying")?;
            archives::copy(ctx, &from, &out).map_err(plain)?;
            done += if m.is_file() { m.len() } else { 0 };
            say(done);
        } else {
            return Err(t!("{name} isn't a file or a folder.", name = util::short(&from)));
        }
    }
    // (on the disk before it is compared: what is compared is then read back from there, not from memory)
    step("syncing")?;
    util::sync(to).map_err(|e| archives::plain(&e, to))?;
    for (rel, m) in all {
        let (from, out) = (base.join(rel), to.join(rel));
        step("comparing")?;
        let good = if m.is_symlink() {
            std::fs::read_link(&from).ok() == std::fs::read_link(&out).ok()
        } else if m.is_file() {
            let good = same(&from, &out, &stop).map_err(|e| if stop() { t!("cancelled").into() } else { archives::plain(&e, &from) })?;
            done += m.len();
            say(done);
            good
        } else {
            true
        };
        if !good {
            return Err(t!("The copy of {name} isn't the same as the original, so nothing was changed.", name = util::short(&from)));
        }
    }
    // (folders get their times back once nothing more is written in them)
    for (rel, m) in all.iter().rev().filter(|(r, m)| m.is_dir() && !r.as_os_str().is_empty()) {
        let _ = std::fs::set_permissions(to.join(rel), m.permissions());
        let _ = std::fs::File::open(to.join(rel)).and_then(|d| m.modified().and_then(|t| d.set_modified(t)));
    }
    Ok(())
}

/// Delete what was copied, and no more: files that came meanwhile stay, and their folders with them.
fn delete(what: &What, all: &[(PathBuf, std::fs::Metadata)]) -> Vec<PathBuf> {
    let base = what.base();
    let mut left = Vec::new();
    for (rel, m) in all.iter().rev() {
        let p = base.join(rel);
        let gone = match p.symlink_metadata() {
            // (changed since it was compared)
            Ok(now) if !m.is_dir() && (now.len() != m.len() || now.mtime() != m.mtime() || now.ino() != m.ino()) => false,
            Ok(_) if m.is_dir() => matches!(what, What::Files { .. }) || std::fs::remove_dir(&p).is_ok(),
            Ok(_) => std::fs::remove_file(&p).is_ok(),
            Err(_) => true,
        };
        if !gone {
            left.push(p);
        }
    }
    left
}

/// Put `what` into a folder called `name` (or the next such name that is free) in `into`, which is made if it isn't there.
/// `moving`: the originals are to go.
pub fn bring(ctx: &Ctx, what: &What, into: &Path, name: &str, moving: bool) -> Result<Done, String> {
    // (a link would arrive pointing nowhere, or at nothing of the game's)
    let linked = match what {
        What::Folder(d) => (!d.symlink_metadata().is_ok_and(|m| m.is_dir())).then_some(d),
        What::Files { files, .. } => files.iter().find(|f| f.is_symlink()),
    };
    if let Some(p) = linked {
        return Err(t!("{name} isn't a file or a folder.", name = util::short(p)));
    }
    std::fs::create_dir_all(into).map_err(|e| archives::plain(&e, into))?;
    let dev = |p: &Path| p.symlink_metadata().map(|m| m.dev()).ok();
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if matches!(what, What::Folder(d) if real(into).starts_with(real(d))) {
        return Err(t!("A folder can't be put into itself.").into());
    }
    let renames = moving && match what {
        What::Folder(d) => dev(d) == dev(into),
        What::Files { files, .. } => files.iter().all(|f| dev(f) == dev(into)),
    };
    if renames {
        match rename(what, into, name) {
            // (two mounts of one disk: copied after all)
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {}
            r => return r.map(|folder| Done { folder, left: Vec::new(), moved: true }).map_err(|e| archives::plain(&e, what.base())),
        }
    }
    let all = list(what).map_err(|e| archives::plain(&e, what.base()))?;
    let total: u64 = all.iter().filter(|(_, m)| m.is_file()).map(|(_, m)| m.len()).sum();
    let free = crate::bundle::free_space(into).unwrap_or(u64::MAX);
    if total.saturating_add(64 << 20) > free {
        return Err(t!("There isn't room: it takes about {size}, and {free} are free.", size = util::human_size(total), free = util::human_size(free)));
    }
    let coming = aside(into).map_err(|e| archives::plain(&e, into))?;
    let done = copy_checked(ctx, what.base(), &all, &coming, total).and_then(|()| {
        step("placing")?;
        into_place(&coming, into, name).map_err(|e| archives::plain(&e, &coming))
    });
    let folder = match done {
        Ok(f) => f,
        Err(e) => {
            remove_all(&coming);
            return Err(e);
        }
    };
    // (the copy is whole and in its place: from here on nothing is undone. Its new name is on the disk before an original goes,
    // with the folders it is in; if that can't be told, every original stays)
    let left = match moving {
        true if step("settling").is_err() || util::sync(&folder).is_err() => match what {
            What::Folder(d) => vec![d.clone()],
            What::Files { files, .. } => files.clone(),
        },
        true => delete(what, &all),
        false => Vec::new(),
    };
    Ok(Done { folder, left, moved: false })
}

/// Delete a folder Pogue made itself, whatever the permissions that were copied into it.
fn remove_all(d: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fn open(d: &Path) {
        if d.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
            std::fs::read_dir(d).into_iter().flatten().flatten().for_each(|e| open(&e.path()));
        }
    }
    open(d);
    let _ = std::fs::remove_dir_all(d);
}

fn rename(what: &What, into: &Path, name: &str) -> std::io::Result<PathBuf> {
    let stopped = |e: String| std::io::Error::other(e);
    match what {
        What::Folder(d) => {
            step("renaming").map_err(stopped)?;
            into_place(d, into, name)
        }
        What::Files { base, files } => {
            let coming = aside(into)?;
            let mut done: Vec<(&Path, PathBuf)> = Vec::new();
            let r = files.iter().try_for_each(|f| {
                let to = coming.join(f.strip_prefix(base).map_err(std::io::Error::other)?);
                std::fs::create_dir_all(to.parent().unwrap_or(&coming))?;
                step("renaming").map_err(stopped)?;
                rename_new(f, &to)?;
                done.push((f, to));
                Ok(())
            }).and_then(|()| into_place(&coming, into, name));
            if r.is_err() {
                for (from, to) in done.into_iter().rev() {
                    let _ = rename_new(&to, from);
                }
                // (only if nothing is in it any more)
                remove_empty(&coming);
            }
            r
        }
    }
}

fn remove_empty(d: &Path) {
    std::fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).for_each(|e| remove_empty(&e.path()));
    let _ = std::fs::remove_dir(d);
}

/// Whether a name can be a folder's, and what it becomes if not.
pub fn name_for(title: &str) -> String {
    // (also what Windows' file systems can't have in a name: a USB stick, a Windows disk, and an installer's folder)
    let n: String = title.chars().map(|c| if "/\\:?*\"<>|".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = n.trim_start_matches('.').trim();
    let n: String = n.chars().take(100).collect();
    let n = n.trim_end_matches(['.', ' ']);
    if n.is_empty() { "Game".into() } else { OsStr::new(n).to_string_lossy().into_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(at: &Path, name: &str) -> PathBuf {
        let d = at.join(format!("pogue-transfer-{name}-{}", std::process::id()));
        remove_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(p: &Path, what: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, what).unwrap();
    }

    fn ctx() -> Ctx {
        Ctx::quiet()
    }

    /// What is in a folder, by name and content.
    fn tree(d: &Path) -> Vec<String> {
        fn walk(d: &Path, top: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                let rel = p.strip_prefix(top).unwrap().to_string_lossy().to_string();
                if e.file_type().unwrap().is_symlink() {
                    out.push(format!("{rel} -> {}", std::fs::read_link(&p).unwrap().display()));
                } else if p.is_dir() {
                    out.push(format!("{rel}/"));
                    walk(&p, top, out);
                } else {
                    out.push(format!("{rel}={}", std::fs::read_to_string(&p).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(d, d, &mut out);
        out.sort();
        out
    }

    /// A game's folder, with a link out of it and one within.
    fn game(d: &Path) -> PathBuf {
        let g = d.join("here/Kites");
        put(&g.join("kites.exe"), "run");
        put(&g.join("data/level 1"), "one");
        put(&d.join("secret"), "not the game's");
        std::os::unix::fs::symlink("../../secret", g.join("out")).unwrap();
        std::os::unix::fs::symlink("kites.exe", g.join("in")).unwrap();
        g
    }

    /// Another disk than the temporary folder's, if this computer has one to write to.
    fn other_disk(d: &Path, name: &str) -> Option<PathBuf> {
        let shm = Path::new("/dev/shm");
        (shm.is_dir() && shm.metadata().unwrap().dev() != d.metadata().unwrap().dev()).then(|| scratch(shm, name))
    }

    #[test]
    fn a_folder_is_renamed_and_never_over_another() {
        let d = scratch(&std::env::temp_dir(), "rename");
        let g = game(&d);
        let games = d.join("games/DOS");
        put(&games.join("Kites/other"), "another game");
        let what = What::Folder(g.clone());
        let before = tree(&g);
        let done = bring(&ctx(), &what, &games, "Kites", true).unwrap();
        assert_eq!((done.folder.clone(), done.moved, done.left.len()), (games.join("Kites (2)"), true, 0));
        assert_eq!(tree(&done.folder), before);
        assert!(!g.exists() && d.join("secret").is_file());
        assert_eq!(tree(&games.join("Kites")), ["other=another game"]);
        assert_eq!(done.now(&what, &g.join("kites.exe")), Some(games.join("Kites (2)/kites.exe")));
        remove_all(&d);
    }

    #[test]
    fn a_copy_leaves_the_original() {
        let d = scratch(&std::env::temp_dir(), "copy");
        let g = game(&d);
        let before = tree(&g);
        let done = bring(&ctx(), &What::Folder(g.clone()), &d.join("games"), "Kites", false).unwrap();
        assert_eq!((tree(&g), tree(&done.folder)), (before.clone(), before));
        assert!(!done.moved);
        remove_all(&d);
    }

    #[test]
    fn a_disc_goes_with_its_tracks_and_nothing_else() {
        let d = scratch(&std::env::temp_dir(), "disc");
        for (f, what) in [("here/a.cue", "c"), ("here/a.bin", "b"), ("here/tracks/a.wav", "w"), ("here/b.iso", "other")] {
            put(&d.join(f), what);
        }
        let what = What::Files { base: d.join("here"), files: ["a.cue", "a.bin", "tracks/a.wav"].iter().map(|f| d.join("here").join(f)).collect() };
        assert_eq!(what.size(), 3);
        let done = bring(&ctx(), &what, &d.join("games"), "A", true).unwrap();
        assert_eq!(tree(&done.folder), ["a.bin=b", "a.cue=c", "tracks/", "tracks/a.wav=w"]);
        assert_eq!(tree(&d.join("here")), ["b.iso=other", "tracks/"]);
        remove_all(&d);
    }

    #[test]
    fn a_move_that_fails_in_the_middle_loses_nothing() {
        let d = scratch(&std::env::temp_dir(), "fail-move");
        let other = other_disk(&d, "fail-shm");
        for f in ["here/a.cue", "here/a.bin"] {
            put(&d.join(f), f);
        }
        let what = What::Files { base: d.join("here"), files: vec![d.join("here/a.cue"), d.join("here/a.bin")] };
        let before = tree(&d.join("here"));
        FAIL_AT.with(|f| f.set(Some("renaming")));
        assert!(bring(&ctx(), &what, &d.join("games"), "A", true).is_err());
        FAIL_AT.with(|f| f.set(None));
        assert_eq!((tree(&d.join("here")), tree(&d.join("games"))), (before.clone(), vec![]));
        if let Some(o) = other {
            for at in ["copying", "syncing", "comparing", "placing"] {
                FAIL_AT.with(|f| f.set(Some(at)));
                assert!(bring(&ctx(), &what, &o, "A", true).is_err(), "{at}");
                FAIL_AT.with(|f| f.set(None));
                assert_eq!((tree(&d.join("here")), tree(&o)), (before.clone(), vec![]), "{at}");
            }
            remove_all(&o);
        }
        remove_all(&d);
    }

    #[test]
    fn a_copy_that_fails_or_is_cancelled_leaves_nothing_half_there() {
        let d = scratch(&std::env::temp_dir(), "fail-copy");
        let g = game(&d);
        let before = tree(&g);
        for at in ["copying", "comparing", "placing"] {
            FAIL_AT.with(|f| f.set(Some(at)));
            assert!(bring(&ctx(), &What::Folder(g.clone()), &d.join("games"), "Kites", false).is_err(), "{at}");
            FAIL_AT.with(|f| f.set(None));
            assert_eq!((tree(&g), tree(&d.join("games"))), (before.clone(), vec![]), "{at}");
        }
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        assert!(bring(&ctx().with_cancel(stop), &What::Folder(g.clone()), &d.join("games"), "Kites", false).is_err());
        assert_eq!((tree(&g), tree(&d.join("games"))), (before, vec![]));
        remove_all(&d);
    }

    #[test]
    fn to_another_disk_a_move_copies_and_then_deletes() {
        let d = scratch(&std::env::temp_dir(), "disks");
        let Some(o) = other_disk(&d, "disks-shm") else { return remove_all(&d) };
        let g = game(&d);
        let before = tree(&g);
        let done = bring(&ctx(), &What::Folder(g.clone()), &o, "Kites", true).unwrap();
        assert_eq!((done.moved, done.left.len(), tree(&done.folder)), (false, 0, before));
        assert!(!g.exists() && d.join("secret").is_file());
        remove_all(&o);
        remove_all(&d);
    }

    #[test]
    fn nothing_is_deleted_if_the_disk_cant_be_told_to_keep_the_copy() {
        let d = scratch(&std::env::temp_dir(), "settle");
        let Some(o) = other_disk(&d, "settle-shm") else { return remove_all(&d) };
        let g = game(&d);
        let before = tree(&g);
        FAIL_AT.with(|f| f.set(Some("settling")));
        let done = bring(&ctx(), &What::Folder(g.clone()), &o, "Kites", true).unwrap();
        FAIL_AT.with(|f| f.set(None));
        assert_eq!((done.left.clone(), tree(&g), tree(&done.folder)), (vec![g.clone()], before.clone(), before));
        remove_all(&o);
        remove_all(&d);
    }

    #[test]
    fn a_link_isnt_moved_in_a_games_place() {
        let d = scratch(&std::env::temp_dir(), "link");
        let g = game(&d);
        std::os::unix::fs::symlink(&g, d.join("also")).unwrap();
        std::os::unix::fs::symlink(g.join("kites.exe"), d.join("rom")).unwrap();
        for what in [What::Folder(d.join("also")), What::Files { base: d.clone(), files: vec![d.join("rom")] }] {
            assert!(bring(&ctx(), &what, &d.join("games"), "Kites", true).is_err());
        }
        assert!(d.join("also").is_symlink() && d.join("rom").is_symlink() && !d.join("games").exists());
        remove_all(&d);
    }

    #[test]
    fn read_only_originals_can_only_be_copied() {
        use std::os::unix::fs::PermissionsExt;
        let d = scratch(&std::env::temp_dir(), "ro");
        let g = game(&d);
        assert!(What::Folder(g.clone()).can_delete());
        std::fs::set_permissions(g.join("data"), std::fs::Permissions::from_mode(0o500)).unwrap();
        // (root may write anywhere)
        if unsafe { libc::geteuid() } != 0 {
            assert!(!What::Folder(g.clone()).can_delete());
        }
        remove_all(&d);
        assert_eq!(name_for("  .A/B\u{1}: C?*\"<>| D. . "), "A B C D");
        assert_eq!(name_for("..."), "Game");
    }
}
