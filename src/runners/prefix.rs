//! The prefixes the other runners work in. A game's own prefix is wine-pogue's, and no other Wine is ever started in it: each
//! family has one of its own beside it, made by it, in which the same C: drive is seen. The folders of the user, the programs
//! and everything else on C: are links to the game's own prefix, so that a game finds its files and its saves whatever it
//! runs on, and everything that looks for them there still does; only `C:\windows` and the registry are the family's own.
//!
//! What a program puts on C: in a place that isn't a link yet is moved to the game's prefix once it has ended (`share`). What
//! the registry of the game's prefix has of the programs installed there is added to the family's (`registry`), never the
//! other way round. Deleting a family's prefix leaves the game's as it is.
use super::Family;
use crate::consoles::{read_json, write_json};
use crate::downloads::Installed;
use crate::{github, paths, procs, saves, util};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// A family's place for one of the games' prefixes: Proton keeps files of its own beside the prefix.
#[derive(Clone, Debug, PartialEq)]
pub struct Home {
    pub dir: PathBuf,
    /// The games' prefix.
    pub of: PathBuf,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Made {
    of: PathBuf,
    /// The top of the drive that one is on, if that isn't the system's own.
    disk: PathBuf,
    /// The version it was made with, or brought up to date.
    version: String,
    /// What the runner itself put on C:, in small letters: that isn't the games'.
    own: BTreeSet<String>,
}

/// Names of old in a user's folder, which Proton makes links of its own.
const OLD_NAMES: [&str; 3] = ["my documents", "application data", "local settings"];

fn all() -> PathBuf {
    paths::gui_data().join("runner-prefixes")
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Where a family's prefix for this one is, or would be.
pub fn home(f: Family, of: &Path) -> Home {
    let of = real(of);
    let sum = github::sha256_of(of.as_os_str().as_encoded_bytes());
    let name = util::slug(&of.file_name().unwrap_or_default().to_string_lossy());
    Home { dir: all().join(f.key()).join(format!("{name}-{}", &sum[..12])), of }
}

/// The prefix a game runs in now.
pub fn runs_in(g: &crate::wingames::WinGame) -> PathBuf {
    let other = super::effective(g).family().map(|f| home(f, &g.prefix)).filter(|h| h.made().is_some());
    other.map_or_else(|| g.prefix.clone(), |h| h.prefix())
}

/// The top of the drive a prefix is on. Empty: the system's own.
fn disk_of(p: &Path) -> PathBuf {
    crate::gamesdir::mounts().into_iter().filter(|m| p.starts_with(m) && m.components().count() > 1).max_by_key(|m| m.components().count()).unwrap_or_default()
}

/// The families' prefixes for games' prefixes that are gone go too: `take` moves them to the Trash, as what a game put on C:
/// may not have been moved from there yet. `used`: whether a game still has that prefix. `gone`: what went just now.
pub fn sweep(gone: &[PathBuf], used: &dyn Fn(&Path) -> bool, take: &dyn Fn(&Path) -> Result<(), String>) {
    let mounts = crate::gamesdir::mounts();
    for f in Family::ALL {
        for e in std::fs::read_dir(all().join(f.key())).into_iter().flatten().flatten() {
            let made = read_json::<Made>(&e.path().join("made.json"));
            let of = made.of;
            // (one on a disk that isn't there now comes back: its place is empty, or not there either)
            let is_away = !made.disk.as_os_str().is_empty() && !mounts.contains(&made.disk);
            let has_others = of.parent().and_then(|d| std::fs::read_dir(d).ok()).is_some_and(|mut d| d.next().is_some());
            let is_gone = of.is_absolute() && of.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) && (gone.contains(&of) || has_others && !is_away);
            if is_gone && !used(&of) {
                if let Err(why) = take(&e.path()) {
                    eprintln!("pogue: {}: {why}", e.path().display());
                }
            }
        }
    }
}

impl Home {
    pub fn prefix(&self) -> PathBuf {
        self.dir.join("pfx")
    }

    fn made(&self) -> Option<Made> {
        Some(read_json::<Made>(&self.dir.join("made.json"))).filter(|m| !m.version.is_empty() && self.prefix().join("system.reg").is_file())
    }

    /// Everything that runs in it.
    pub fn programs(&self) -> Vec<i32> {
        let p = self.prefix();
        procs::scan().iter().filter(|x| x.var("WINEPREFIX").is_some_and(|w| Path::new(w).components().eq(p.components()))).map(|x| x.pid).collect()
    }

    /// The same path as a program in the prefix gets it: on its own C: drive, for what lies on the games'.
    pub fn seen(&self, p: &Path) -> PathBuf {
        let on = |c: PathBuf| p.strip_prefix(c).ok().map(|r| self.prefix().join("drive_c").join(r)).filter(|p| p.exists());
        on(self.of.join("drive_c")).unwrap_or_else(|| p.to_path_buf())
    }

    /// Make it, or bring it up to date with the runner and with what is in the games' prefix now.
    pub fn ready(&self, f: Family) -> Result<(), String> {
        let bad = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
        std::fs::create_dir_all(&self.dir).map_err(|e| bad(&self.dir, e))?;
        let at = self.dir.join("lock");
        let lock = std::fs::File::options().create(true).truncate(false).write(true).open(&at).map_err(|e| bad(&at, e))?;
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) };
        // (another game in it: it was made ready for that one)
        if self.made().is_some() && !self.programs().is_empty() {
            return Ok(());
        }
        let version = Installed::load(super::dir()).parts.get(f.parts()[0].name).map(|p| p.version.clone()).unwrap_or_default();
        let made = self.made();
        if made.as_ref().is_none_or(|m| m.version != version) {
            if made.is_some() {
                self.share();
            } else {
                // (half made, if anything)
                let _ = std::fs::remove_file(self.dir.join("made.json"));
                for old in ["pfx", "version", "tracked_files", "config_info"] {
                    let p = self.dir.join(old);
                    let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
                }
            }
            self.boot(f)?;
            let mut m = made.unwrap_or_default();
            self.list(&mut m.own);
            if m.version.is_empty() {
                self.adopt(f).map_err(|e| bad(&self.prefix(), e))?;
            }
            (m.of, m.disk, m.version) = (self.of.clone(), disk_of(&self.of), version);
            self.untrack();
            write_json(&self.dir.join("made.json"), &m)?;
        }
        self.share();
        self.registry();
        Ok(())
    }

    /// The runner makes the prefix, or updates it.
    fn boot(&self, f: Family) -> Result<(), String> {
        std::fs::create_dir_all(self.prefix()).map_err(|e| format!("{}: {e}", self.prefix().display()))?;
        let mut c = super::command(f, self, &[], &[])?;
        match f {
            // (it would ask to download .NET and a browser's engine)
            Family::Wine => c.args(["wineboot", "-u"]).env("WINEDLLOVERRIDES", "winemenubuilder.exe=d;mscoree,mshtml="),
            Family::GeProton => c.args(["cmd", "/c", "exit"]),
        };
        let out = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output().map_err(|e| t!("couldn't start Wine: {e}", e))?;
        // the registry is written once its last program is gone
        let end = Instant::now() + Duration::from_secs(60);
        while !self.programs().is_empty() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(200));
        }
        super::kill(f, self);
        if !self.prefix().join("system.reg").is_file() || !self.prefix().join("drive_c/windows").is_dir() {
            eprintln!("{}", String::from_utf8_lossy(&out.stderr).trim());
            return Err(t!("couldn't create the Wine prefix {prefix}", prefix = self.prefix().display()));
        }
        Ok(())
    }

    /// What is on C: now, but for links and Windows itself, is the runner's own.
    fn list(&self, own: &mut BTreeSet<String>) {
        fn walk(d: &Path, rel: &str, own: &mut BTreeSet<String>) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let Ok(t) = e.file_type() else { continue };
                let name = format!("{rel}{}", e.file_name().to_string_lossy().to_lowercase());
                if t.is_symlink() || name == "windows" {
                    continue;
                }
                if t.is_dir() {
                    walk(&e.path(), &format!("{name}/"), own);
                }
                own.insert(name);
            }
        }
        walk(&self.prefix().join("drive_c"), "", own);
    }

    /// Folders of the games' C: drive and of this one that belong together: the user's has another name in Proton.
    fn pairs(&self) -> Vec<(PathBuf, PathBuf)> {
        let (theirs, ours) = (self.of.join("drive_c"), self.prefix().join("drive_c"));
        let mut all = vec![(theirs.join("ProgramData"), ours.join("ProgramData")), (theirs.join("users/Public"), ours.join("users/Public"))];
        let proton = ours.join("users/steamuser");
        let ours = if proton.is_dir() { proton } else { ours.join("users").join(std::env::var("USER").unwrap_or_default()) };
        if let Some(u) = saves::user_dir(&self.of) {
            all.push((u, ours));
        }
        all
    }

    /// A new prefix: its folders of the user and of what is for everybody are empty but for what Wine makes. They become links.
    fn adopt(&self, _f: Family) -> std::io::Result<()> {
        for (theirs, ours) in self.pairs() {
            if !theirs.is_dir() {
                continue;
            }
            // (links in it are deleted themselves, not what they lead to)
            let _ = std::fs::remove_dir_all(&ours);
            std::fs::create_dir_all(&ours)?;
        }
        // the name the user has in the games' prefix may be in what they noted
        if let Some(u) = saves::user_dir(&self.of) {
            let at = self.prefix().join("drive_c/users").join(u.file_name().unwrap_or_default());
            if at.symlink_metadata().is_err() {
                std::os::unix::fs::symlink(&u, &at)?;
            }
        }
        Ok(())
    }

    /// Proton deletes what it noted here when it makes a prefix anew: nothing that may be a link to the games' files.
    fn untrack(&self) {
        let f = self.dir.join("tracked_files");
        if let Ok(t) = std::fs::read_to_string(&f) {
            let left: String = t.lines().filter(|l| l.trim_start_matches('/').starts_with("drive_c/windows/")).map(|l| format!("{l}\n")).collect();
            let _ = util::write_atomic(&f, left.as_bytes());
        }
    }

    /// Both C: drives show the same: links to what is in the games' prefix, and what a program put here is moved there. Only
    /// while nothing runs in it.
    pub fn share(&self) {
        let own = read_json::<Made>(&self.dir.join("made.json")).own;
        for (theirs, ours) in self.pairs() {
            join(&theirs, &ours, "", &|n| OLD_NAMES.contains(&n), &|n| OLD_NAMES.contains(&n));
        }
        let (theirs, ours) = (self.of.join("drive_c"), self.prefix().join("drive_c"));
        // (Pogue's own notes in a prefix, too)
        let not = |n: &str| ["windows", "users", "programdata"].contains(&n) || n.starts_with(".uwp-launcher") || n.starts_with("uwp-launcher");
        join(&theirs, &ours, "", &not, &|n| own.contains(n));
        for e in std::fs::read_dir(self.of.join("dosdevices")).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let at = self.prefix().join("dosdevices").join(&name);
            if name.len() == 2 && name.ends_with(':') && at.symlink_metadata().is_err() {
                if let Ok(to) = std::fs::read_link(e.path()) {
                    let _ = std::os::unix::fs::symlink(to, at);
                }
            }
        }
    }

    /// After a game: Wine's own programs end by themselves a moment after the last of the game's.
    pub fn settle(&self) {
        let end = Instant::now() + Duration::from_secs(10);
        while !self.programs().is_empty() {
            if Instant::now() > end {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        self.share();
    }

    fn registry(&self) {
        programs_registry(&self.of, &self.prefix());
    }
}

/// What the programs in the prefix `of` have in its registry goes into that of `to`, where that has nothing of that name.
pub fn programs_registry(of: &Path, to: &Path) {
    for f in ["system.reg", "user.reg"] {
        let read = |p: PathBuf| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let (theirs, mine) = (read(of.join(f)), read(to.join(f)));
        let more = missing(&theirs, &mine);
        if !mine.is_empty() && !more.is_empty() {
            if let Err(e) = util::write_atomic(&to.join(f), format!("{}\n{more}", mine.trim_end_matches('\n')).as_bytes()) {
                eprintln!("pogue: {}: {e}", to.join(f).display());
            }
        }
    }
}

/// A key of the registry that a program made, not Windows.
fn is_a_programs(key: &str) -> bool {
    let lower = key.to_lowercase();
    let Some(rest) = lower.strip_prefix("software\\") else { return false };
    let rest = rest.strip_prefix("wow6432node\\").unwrap_or(rest);
    const LISTS: [&str; 5] = ["microsoft\\windows\\currentversion\\app paths\\", "microsoft\\windows\\currentversion\\uninstall\\", "microsoft\\microsoft games\\",
                              "microsoft\\games\\", "wine\\drives"];
    let first = rest.split('\\').next().unwrap_or_default();
    LISTS.iter().any(|l| rest.starts_with(l))
        || !first.is_empty() && !["microsoft", "classes", "wine", "policies", "clients", "registeredapplications", "odbc", "khronos", "wow6432node", "wine-pogue", "pogue"].contains(&first)
}

/// The programs' sections in `theirs` that aren't in `mine`, as they are written in such a file.
fn missing(theirs: &str, mine: &str) -> String {
    use crate::arcade::saves::sections_of;
    let here = sections_of(mine, &is_a_programs);
    sections_of(theirs, &is_a_programs).into_iter().filter(|(k, (_, lines))| !here.contains_key(k) && !lines.is_empty())
        .map(|(_, (head, lines))| format!("\n{head} 1\n{}\n", lines.join("\n"))).collect()
}

/// Two folders become one to look at: `ours` gets links to what `theirs` has, and what is only in `ours`, `theirs`. `leave`:
/// what stays out of it, `own`: what of `ours` stays where it is, by its path from the first of these folders, in small letters.
fn join(theirs: &Path, ours: &Path, rel: &str, leave: &dyn Fn(&str) -> bool, own: &dyn Fn(&str) -> bool) {
    let list = |d: &Path| -> Vec<(String, PathBuf)> {
        std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path())).collect()
    };
    if !theirs.is_dir() || !ours.is_dir() {
        return;
    }
    let is_folder = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_dir());
    let is_link = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_symlink());
    let there = list(theirs);
    for (name, at) in list(ours) {
        let path = format!("{rel}{name}");
        if is_link(&at) {
            // (what it led to is gone)
            if std::fs::read_link(&at).is_ok_and(|to| to.starts_with(theirs) && to.symlink_metadata().is_err()) {
                let _ = std::fs::remove_file(&at);
            }
        } else if !leave(&path) && !own(&path) && !there.iter().any(|t| t.0 == name) {
            let to = theirs.join(at.file_name().unwrap_or_default());
            match carry(&at, &to) {
                Ok(()) => {
                    let _ = std::os::unix::fs::symlink(&to, &at);
                }
                Err(e) => eprintln!("pogue: {}: {e}", to.display()),
            }
        }
    }
    let here = list(ours);
    for (name, from) in there {
        let path = format!("{rel}{name}");
        if leave(&path) {
            continue;
        }
        match here.iter().find(|h| h.0 == name) {
            Some((_, at)) if is_folder(at) && is_folder(&from) => join(&from, at, &format!("{path}/"), leave, own),
            Some(_) => {}
            None => {
                let _ = std::os::unix::fs::symlink(&from, ours.join(from.file_name().unwrap_or_default()));
            }
        }
    }
}

/// Move a file or a folder, to another disk too. What is there is never written over.
fn carry(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.symlink_metadata().is_ok() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let new = to.with_file_name(format!(".pogue-carried.{}", std::process::id()));
    let copied = std::process::Command::new("cp").args(["-a", "--"]).arg(from).arg(&new).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
    let done = if copied.success() { std::fs::rename(&new, to) } else { Err(std::io::Error::other("cp")) };
    let gone = |p: &Path| if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
    if done.is_err() {
        let _ = gone(&new);
        return done;
    }
    gone(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn both_drives_show_the_same() {
        let d = real(&std::env::temp_dir()).join(format!("pogue-prefixes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let h = Home { dir: d.join("family"), of: d.join("game") };
        let user = std::env::var("USER").unwrap_or_else(|_| "player".into());
        let (theirs, ours) = (h.of.join("drive_c"), h.prefix().join("drive_c"));
        for (f, text) in [("windows/win.ini", "pogue"), ("Program Files/Game/game.exe", "MZ"), ("Program Files/Common Files/Wine/a.dll", "pogue"), ("Program Files/Common Files/Game/b.dll", "b"),
                          ("ProgramData/Game/all", "a"), ("users/Public/Documents/p", "p"), (".uwp-launcher-d3d", "")] {
            write(&theirs.join(f), text);
        }
        write(&theirs.join(format!("users/{user}/AppData/Roaming/Game/save")), "1");
        for (f, text) in [("windows/win.ini", "family"), ("Program Files/Common Files/Wine/a.dll", "family"), ("ProgramData/Microsoft/x", ""), ("users/steamuser/AppData/Local/y", ""),
                          ("vrclient/v.dll", "v")] {
            write(&ours.join(f), text);
        }
        let mut m = Made { of: h.of.clone(), version: "1".into(), ..Default::default() };
        h.list(&mut m.own);
        h.adopt(Family::GeProton).unwrap();
        write_json(&h.dir.join("made.json"), &m).unwrap();
        h.share();
        let read = |p: PathBuf| std::fs::read_to_string(p).unwrap_or_default();
        // the game's files and saves are the same ones, Windows itself isn't
        assert_eq!(read(ours.join("Program Files/Game/game.exe")), "MZ");
        assert_eq!(read(ours.join("Program Files/Common Files/Game/b.dll")), "b");
        assert_eq!((read(ours.join("Program Files/Common Files/Wine/a.dll")), read(ours.join("windows/win.ini"))), ("family".into(), "family".into()));
        assert_eq!((read(ours.join("ProgramData/Game/all")), read(ours.join("users/Public/Documents/p"))), ("a".into(), "p".into()));
        assert_eq!(read(ours.join("users/steamuser/AppData/Roaming/Game/save")), "1");
        if saves::user_dir(&h.of).is_some_and(|u| u.ends_with(&user)) {
            assert_eq!(read(ours.join(format!("users/{user}/AppData/Roaming/Game/save"))), "1");
        }
        assert!(ours.join(".uwp-launcher-d3d").symlink_metadata().is_err());
        // what a game writes in new places comes to its own prefix, the runner's own things don't
        for f in ["SAVES/one", "Program Files/New/n.exe", "ProgramData/New/x", "users/steamuser/Saved Games/s"] {
            write(&ours.join(f), "new");
        }
        std::fs::write(ours.join("users/steamuser/AppData/Roaming/Game/save"), "2").unwrap();
        h.share();
        for f in ["SAVES/one".to_string(), "Program Files/New/n.exe".into(), "ProgramData/New/x".into(), format!("users/{user}/Saved Games/s")] {
            assert_eq!(read(theirs.join(&f)), "new", "{f}");
        }
        assert_eq!(read(ours.join("SAVES/one")), "new");
        assert_eq!(read(theirs.join(format!("users/{user}/AppData/Roaming/Game/save"))), "2");
        assert!(!theirs.join("vrclient").exists() && read(theirs.join("windows/win.ini")) == "pogue" && read(theirs.join("Program Files/Common Files/Wine/a.dll")) == "pogue");
        // a game that is uninstalled leaves no link, and the family's prefix can go without taking anything along
        std::fs::remove_dir_all(theirs.join("Program Files/Game")).unwrap();
        h.share();
        assert!(ours.join("Program Files/Game").symlink_metadata().is_err());
        std::fs::remove_dir_all(&h.dir).unwrap();
        assert_eq!(read(theirs.join("SAVES/one")), "new");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_the_programs_keys_are_taken_over() {
        let theirs = "WINE REGISTRY Version 2\n\n[Software\\\\Some Company\\\\Game] 1700000000\n#time=1\n\"Path\"=\"C:\\\\Game\"\n\n[Software\\\\Classes\\\\.x] 1\n@=\"y\"\n\n\
                      [Software\\\\Wow6432Node\\\\GOG.com\\\\1] 1\n\"a\"=hex:00,\\\n  01\n\n[Software\\\\Wine\\\\DllOverrides] 1\n\"dxgi\"=\"native\"\n\n[Software\\\\Wine\\\\Drives] 1\n\"d:\"=\"cdrom\"\n\n\
                      [Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Uninstall\\\\Game] 1\n\"b\"=dword:00000001\n\n[Software\\\\Microsoft\\\\Direct3D] 1\n\"c\"=\"d\"\n";
        let mine = "WINE REGISTRY Version 2\n\n[Software\\\\some company\\\\game] 5\n\"Path\"=\"kept\"\n";
        let more = missing(theirs, mine);
        assert_eq!(more, "\n[Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Uninstall\\\\Game] 1\n\"b\"=dword:00000001\n\n[Software\\\\Wine\\\\Drives] 1\n\"d:\"=\"cdrom\"\n\n\
                          [Software\\\\Wow6432Node\\\\GOG.com\\\\1] 1\n\"a\"=hex:00,\\\n  01\n");
        assert!(missing(theirs, &format!("{mine}{more}")).is_empty());
    }
}
