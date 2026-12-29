//! Starting PogueDev over, as it was on the first start or as it was saved. This deletes whole folders, so each is looked at
//! first: it is the one PogueDev has by its name, PogueDev made it (`MARK`), it is the player's, no link, nothing is mounted
//! in it, and nothing of the regular Pogue's is in it or around it. Links in it are deleted, never what they lead to.
use super::{regulars, MARK};
use crate::gamesdir::PASSED_OVER;
use crate::{android, paths, util};
use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The saved states.
pub fn folder() -> PathBuf {
    paths::data_home().join("states")
}

/// A folder of PogueDev's, and what in it stays whatever happens.
struct Own {
    name: &'static str,
    at: PathBuf,
    stays: &'static [&'static str],
}

/// What is saved and brought back. Android's games are in a system of their own that can't be copied: they stay as they are, and
/// the programs that were downloaded too.
fn saved() -> [Own; 3] {
    [Own { name: "data", at: paths::data_home(), stays: &[MARK, "states", "waydroid-pogue", "pogue/bin", "pogue/android"] },
     Own { name: "config", at: paths::config_home(), stays: &[MARK, "dev.json"] },
     Own { name: "games", at: paths::default_games_dir(), stays: &[MARK, PASSED_OVER] }]
}
fn all_own() -> [Own; 4] {
    [Own { name: "data", at: paths::data_home(), stays: &[MARK, "states", "pogue/bin"] },
     Own { name: "config", at: paths::config_home(), stays: &[MARK, "dev.json"] },
     Own { name: "cache", at: paths::cache_home(), stays: &[MARK] },
     Own { name: "games", at: paths::default_games_dir(), stays: &[MARK, PASSED_OVER] }]
}

impl Own {
    fn is_there(&self) -> bool {
        self.at.symlink_metadata().is_ok()
    }

    /// Where it really is, if it is surely PogueDev's.
    fn check(&self) -> Result<PathBuf, String> {
        let no = |why: &str| format!("{} is left alone: {why}", self.at.display());
        let named = if self.name == "games" { paths::NAME } else { paths::ID };
        let m = self.at.symlink_metadata().map_err(|e| no(&e.to_string()))?;
        if !m.is_dir() {
            return Err(no("it is a link, or no folder"));
        }
        if m.uid() != unsafe { libc::geteuid() } {
            return Err(no("it is somebody else's"));
        }
        let real = self.at.canonicalize().map_err(|e| no(&e.to_string()))?;
        if self.at.file_name() != Some(named.as_ref()) || real.file_name() != Some(named.as_ref()) {
            return Err(no("it has another name than PogueDev's"));
        }
        let mark = real.join(MARK);
        if !mark.symlink_metadata().is_ok_and(|m| m.is_file()) || std::fs::read_to_string(&mark).ok().as_deref() != Some(paths::ID) {
            return Err(no("PogueDev didn't make it"));
        }
        let near = |other: &Path| other.canonicalize().is_ok_and(|o| o.starts_with(&real) || real.starts_with(&o));
        if let Some(r) = regulars().iter().find(|r| near(r)) {
            return Err(no(&format!("the regular Pogue has {}", r.display())));
        }
        if paths::home().canonicalize().is_ok_and(|h| h.starts_with(&real)) {
            return Err(no("the home folder is in it"));
        }
        if let Some(m) = mounts().into_iter().find(|m| m.starts_with(&real)) {
            return Err(no(&format!("something is mounted on {}", m.display())));
        }
        Ok(real)
    }
}

fn mounts() -> Vec<PathBuf> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    text.lines().filter_map(|l| l.split(' ').nth(4)).map(|p| PathBuf::from(util::unescaped(p))).collect()
}

/// What a folder has but for what `stays`: whole files and folders, by their paths in it.
fn entries(root: &Path, stays: &[&str]) -> Result<Vec<PathBuf>, String> {
    fn go(root: &Path, at: &Path, stays: &[&str], out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for e in std::fs::read_dir(root.join(at))? {
            let e = e?;
            let rel = at.join(e.file_name());
            if stays.iter().any(|s| Path::new(s) == rel) {
                continue;
            }
            // (one with something in it that stays: gone through, unless it is a link)
            if e.file_type()?.is_dir() && stays.iter().any(|s| Path::new(s).starts_with(&rel)) {
                go(root, &rel, stays, out)?;
            } else {
                out.push(rel);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    go(root, Path::new(""), stays, &mut out).map_err(|e| format!("{}: {e}", root.display()))?;
    out.sort();
    Ok(out)
}

/// Delete a file, a link itself, or a folder with all in it.
fn delete(p: &Path) -> Result<(), String> {
    let gone = |r: std::io::Result<()>| match r {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    let once = || match p.symlink_metadata() {
        Ok(m) if m.is_dir() => gone(std::fs::remove_dir_all(p)),
        Ok(_) => gone(std::fs::remove_file(p)),
        Err(e) => gone(Err(e)),
    };
    once().or_else(|_| {
        // (a folder nothing may be deleted in)
        open_folders(p);
        once()
    }).map_err(|e| format!("{}: {e}", p.display()))
}

fn open_folders(p: &Path) {
    // (of a link this says that it is one, so nothing outside is reached)
    if !p.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return;
    }
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            open_folders(&e.path());
        }
    }
}

/// Nothing else of PogueDev's may run: its window, a game, a Wine server.
fn nothing_runs() -> Result<(), String> {
    if std::os::unix::net::UnixStream::connect(paths::runtime_socket()).is_ok() {
        return Err("PogueDev is open: close its window first".into());
    }
    let _ = android::stop_quietly();
    let own = [b"XDG_DATA_HOME=".to_vec(), std::os::unix::ffi::OsStrExt::as_bytes(paths::data_home().as_os_str()).to_vec()].concat();
    let me = std::process::id();
    let busy = |pid: u32| std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|env| env.split(|b| *b == 0).any(|v| v == own));
    let still = || std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_string_lossy().parse::<u32>().ok())
        .find(|p| *p != me && busy(*p));
    // (what a game leaves behind ends a moment later)
    for _ in 0..30 {
        if still().is_none() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let Some(pid) = still() else { return Ok(()) };
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
    Err(format!("{} of PogueDev is still running (process {pid}): close it first", name.trim()))
}

/// Everything PogueDev has, but its own program, what was chosen for it, and the saved states.
pub fn reset() -> Result<String, String> {
    nothing_runs()?;
    let own: Vec<(Own, PathBuf)> = all_own().into_iter().filter(Own::is_there).map(|o| o.check().map(|r| (o, r))).collect::<Result<_, _>>()?;
    // (its files belong to user numbers of its own, which only its program can delete)
    android::purge()?;
    for (o, root) in &own {
        for e in entries(root, o.stays)? {
            delete(&root.join(e))?;
        }
    }
    super::make_folders();
    Ok("PogueDev is as on its first start".into())
}

/// The place of a state, in the folder with them that is surely PogueDev's: a link in its place would lead elsewhere.
fn state(name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.starts_with('.') || name.len() >= 100 || name.contains(['/', '\0', '\n']) {
        return Err(format!("{name:?} can't be a state's name"));
    }
    let data = all_own().into_iter().next().ok_or("")?.check()?;
    let states = data.join("states");
    std::fs::create_dir_all(&states).map_err(|e| format!("{}: {e}", states.display()))?;
    if !states.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(format!("{} is left alone: it is a link", states.display()));
    }
    Ok(states.join(name))
}

pub fn all() -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(folder()).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect();
    all.sort();
    all
}

/// Copy these of a folder into another, links as links.
fn copy(from: &Path, what: &[PathBuf], to: &Path) -> Result<(), String> {
    for e in what {
        let at = to.join(e);
        std::fs::create_dir_all(at.parent().unwrap_or(to)).map_err(|e| format!("{}: {e}", at.display()))?;
        let out = Command::new("cp").args(["-a", "--reflink=auto", "-T", "--"]).arg(from.join(e)).arg(&at).output().map_err(|e| format!("cp: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
    }
    Ok(())
}

pub fn save(name: &str) -> Result<String, String> {
    let to = state(name)?;
    nothing_runs()?;
    let coming = to.with_file_name(format!(".new.{}", std::process::id()));
    let r = (|| {
        for o in saved().into_iter().filter(Own::is_there) {
            let root = o.check()?;
            let into = coming.join(o.name);
            std::fs::create_dir_all(&into).map_err(|e| format!("{}: {e}", into.display()))?;
            copy(&root, &entries(&root, o.stays)?, &into)?;
        }
        if to.symlink_metadata().is_ok() {
            delete(&to)?;
        }
        std::fs::rename(&coming, &to).map_err(|e| format!("{}: {e}", to.display()))
    })();
    if r.is_err() {
        let _ = delete(&coming);
    }
    r.map(|()| format!("saved as {name}"))
}

pub fn restore(name: &str) -> Result<String, String> {
    let from = state(name)?;
    if !from.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(format!("there is no state {name}"));
    }
    nothing_runs()?;
    // all is copied beside what is there first, so that a full disk changes nothing
    let mut ready = Vec::new();
    let r = (|| {
        for o in saved() {
            if !o.is_there() {
                super::mark(&o.at);
            }
            let root = o.check()?;
            let new = root.join(format!(".new.{}", std::process::id()));
            ready.push((o, root.clone(), new.clone()));
            let had = from.join(ready.last().map_or("", |r| r.0.name));
            let what = if had.is_dir() { entries(&had, &[])? } else { Vec::new() };
            std::fs::create_dir_all(&new).map_err(|e| format!("{}: {e}", new.display()))?;
            copy(&had, &what, &new)?;
        }
        Ok::<_, String>(())
    })();
    if let Err(e) = r {
        for (_, _, new) in &ready {
            let _ = delete(new);
        }
        return Err(e);
    }
    for (o, root, new) in &ready {
        let name = new.file_name().unwrap_or_default().to_string_lossy().to_string();
        let stays: Vec<&str> = o.stays.iter().copied().chain([name.as_str()]).collect();
        for e in entries(root, &stays)? {
            delete(&root.join(e))?;
        }
        merge(new, root)?;
        delete(new)?;
    }
    Ok(format!("PogueDev is as it was saved in {name}"))
}

/// Move what a folder has into another one, which has folders of the same names where something stayed.
fn merge(from: &Path, to: &Path) -> Result<(), String> {
    for e in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten() {
        let at = to.join(e.file_name());
        let both = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_dir());
        if both(&at) && both(&e.path()) {
            merge(&e.path(), &at)?;
        } else {
            std::fs::rename(e.path(), &at).map_err(|e| format!("{}: {e}", at.display()))?;
        }
    }
    Ok(())
}

pub fn forget(name: &str) -> Result<String, String> {
    let at = state(name)?;
    if !at.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(format!("there is no state {name}"));
    }
    delete(&at).map(|()| format!("{name} is gone"))
}

/// The same from the window: this process becomes the one that does it, and then PogueDev again, which says what came of it.
pub fn from_window(args: &[&str]) -> String {
    use std::os::unix::process::CommandExt;
    let Some(exe) = crate::selfinstall::exe_path() else { return "PogueDev's program isn't there".into() };
    let _ = std::fs::remove_file(paths::runtime_socket());
    let script = r#"said=$("$0" --dev "$@" 2>&1); POGUE_DEV_SAID="$said" exec "$0""#;
    util::desktop_env(Command::new("sh").args(["-c", script]).arg(exe).args(args)).exec().to_string()
}
