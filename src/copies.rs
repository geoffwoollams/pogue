//! A Windows game once more at the same time, for player 2: a lasting Wine prefix of its own, with its own registry, users and
//! saves. The programs on the first one's C: drive are seen in it through links. The game's own folder is there itself, as many
//! games write beside their program: its small files as copies, the large ones as links.
use crate::consoles::{read_json, write_json};
use crate::jobs::Ctx;
use crate::runners;
use crate::runtime::Runtime;
use crate::wingames::{self, Runner, WinGame};
use crate::controllers;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Files of the game up to this size are copied.
const SMALL: u64 = 8 << 20;
/// The room a new prefix takes.
const PREFIX: u64 = 2_100_000_000;
/// What was copied, in the prefix.
const LIST: &str = "pogue-copied.json";

/// A file as it was copied: its size, and when it was written.
type Stamp = (u64, i64, i64);

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Copied(BTreeMap<PathBuf, Stamp>);

fn stamp(p: &Path) -> Option<Stamp> {
    p.symlink_metadata().ok().filter(|m| m.is_file()).map(|m| (m.len(), m.mtime(), m.mtime_nsec()))
}

/// The game as this player has it: its prefix is there, with what it needs from the first one's.
pub fn ready(rt: &Runtime, g: &WinGame, player: usize) -> Result<WinGame, String> {
    let to = controllers::prefix_of(&g.id, player);
    crate::runtime::wait_for_prefix(&to);
    let bad = |e: std::io::Error| t!("its files couldn't be made ready: {error}", error = e);
    if !to.join("system.reg").exists() {
        std::fs::create_dir_all(&to).map_err(bad)?;
        crate::instances::room_for(PREFIX, &to)?;
        wingames::make_prefix(&Ctx::quiet(), rt, &to, Runner::WinePogue, true)?;
    }
    let (from_c, to_c) = (g.prefix.join("drive_c"), to.join("drive_c"));
    let folder = own_folder(g);
    lend(&from_c, &to_c, folder.as_deref(), true).map_err(bad)?;
    // (what is for everybody on the computer is each one's own too)
    let shared = Some(from_c.join("ProgramData")).filter(|d| d.is_dir());
    let all: Vec<(PathBuf, PathBuf)> = shared.into_iter().chain(folder).filter_map(|f| Some((f.clone(), to_c.join(f.strip_prefix(&from_c).ok()?)))).collect();
    let mut list: Copied = read_json(&to.join(LIST));
    let need = all.iter().map(|(f, t)| missing(f, t)).sum();
    crate::instances::room_for(need, &to)?;
    let done = all.iter().try_for_each(|(f, t)| mirror(f, t, &to, &mut list.0));
    write_json(&to.join(LIST), &list)?;
    done.map_err(bad)?;
    runners::prefix::programs_registry(&g.prefix, &to);
    let there = |p: &Path| p.strip_prefix(&from_c).map_or_else(|_| p.to_path_buf(), |r| to_c.join(r));
    Ok(WinGame { exe: there(&g.exe), workdir: g.workdir.as_deref().map(there), prefix: to.clone(), ..g.clone() })
}

/// The game's own folder on its C: drive. None: it is elsewhere, or not in one.
fn own_folder(g: &WinGame) -> Option<PathBuf> {
    let c = g.prefix.join("drive_c");
    let rest = g.exe.strip_prefix(&c).ok()?;
    let top = rest.components().next()?.as_os_str().to_string_lossy().to_lowercase();
    // (one in a user's folder has more than the game around it)
    let folder = if top == "users" { g.exe.parent()?.to_path_buf() } else { g.install_dir() };
    (folder != c && folder.starts_with(&c) && folder.is_dir() && g.exe.starts_with(&folder)).then_some(folder)
}

/// Links in `ours` to what `theirs` has, but for the game's folder, and what every prefix has for itself.
fn lend(theirs: &Path, ours: &Path, game: Option<&Path>, top: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(ours)?;
    for e in std::fs::read_dir(ours)?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_symlink())) {
        // (what it led to was uninstalled)
        if std::fs::read_link(e.path()).is_ok_and(|to| to.starts_with(theirs) && to.symlink_metadata().is_err()) {
            std::fs::remove_file(e.path())?;
        }
    }
    let here: Vec<(String, PathBuf)> = std::fs::read_dir(ours)?.flatten().map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path())).collect();
    for e in std::fs::read_dir(theirs).into_iter().flatten().flatten() {
        let (from, name) = (e.path(), e.file_name().to_string_lossy().to_lowercase());
        let own = ["windows", "users", "programdata"].contains(&name.as_str()) || name.starts_with(".uwp-launcher") || name.starts_with("uwp-launcher");
        if top && own || game == Some(&from) {
            continue;
        }
        let at = here.iter().find(|h| h.0 == name).map(|h| h.1.clone());
        let is_folder = |p: &Path| p.symlink_metadata().is_ok_and(|m| m.is_dir());
        match at {
            None if game.is_some_and(|g| g.starts_with(&from)) => lend(&from, &ours.join(e.file_name()), game, false)?,
            None => symlink(&from, ours.join(e.file_name()))?,
            Some(at) if is_folder(&at) && is_folder(&from) => lend(&from, &at, game, false)?,
            Some(_) => {}
        }
    }
    Ok(())
}

/// How much `mirror` has to copy.
fn missing(from: &Path, to: &Path) -> u64 {
    std::fs::read_dir(from).into_iter().flatten().flatten().map(|e| {
        let at = to.join(e.file_name());
        match e.metadata() {
            Ok(m) if m.is_dir() => missing(&e.path(), &at),
            Ok(m) if m.is_file() && m.len() <= SMALL && at.symlink_metadata().is_err() => m.len(),
            _ => 0,
        }
    }).sum()
}

/// `to` has what is in `from`. What was written there since stays as it is; `list` says what was copied, by its place in `top`.
fn mirror(from: &Path, to: &Path, top: &Path, list: &mut BTreeMap<PathBuf, Stamp>) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let (from, to) = (e.path(), to.join(e.file_name()));
        let m = from.symlink_metadata()?;
        if m.is_dir() {
            if to.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
                continue;
            }
            mirror(&from, &to, top, list)?;
        } else if m.is_symlink() || m.len() > SMALL {
            let place = to.strip_prefix(top).unwrap_or(&to).to_path_buf();
            if to.symlink_metadata().is_err() {
                symlink(&from, &to)?;
            } else if list.get(&place).is_some_and(|was| stamp(&to) == Some(*was)) {
                // (a copy made when it was small, unchanged since: the link takes its place)
                let new = to.with_file_name(format!(".pogue-copied.{}", std::process::id()));
                let _ = std::fs::remove_file(&new);
                symlink(&from, &new)?;
                std::fs::rename(&new, &to)?;
                list.remove(&place);
            }
        } else if let Some(is) = stamp(&from) {
            let place = to.strip_prefix(top).unwrap_or(&to).to_path_buf();
            let was = list.get(&place).copied();
            // (a file it deleted stays away, and one it changed stays its own)
            let its_own = if was.is_some() { stamp(&to) != was } else { to.symlink_metadata().is_ok() };
            if its_own || was == Some(is) {
                continue;
            }
            let new = to.with_file_name(format!(".pogue-copied.{}", std::process::id()));
            std::fs::copy(&from, &new)?;
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(m.mode() | 0o600))?;
            std::fs::File::options().write(true).open(&new)?.set_modified(m.modified()?)?;
            std::fs::rename(&new, &to)?;
            list.insert(place, is);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_has_the_game_and_its_own_saves() {
        let d = std::env::temp_dir().join(format!("pogue-copies-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (a, b) = (d.join("a/drive_c"), d.join("b/drive_c"));
        let write = |p: PathBuf, text: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let read = |p: PathBuf| std::fs::read_to_string(p).unwrap_or_default();
        for f in ["windows/a", "users/kim/save", "Program Files/Kites/kites.exe", "Program Files/Kites/data/one", "Program Files/Other/o.exe", "Tools/t.exe"] {
            write(a.join(f), "a");
        }
        write(b.join("Program Files/Common Files/x"), "b");
        write(b.join("windows/a"), "b");
        let big = a.join("Program Files/Kites/big");
        std::fs::File::create(&big).unwrap().set_len(SMALL + 1).unwrap();
        let game = a.join("Program Files/Kites");
        let g = WinGame { prefix: d.join("a"), exe: game.join("kites.exe"), ..Default::default() };
        assert_eq!(own_folder(&g), Some(game.clone()));
        let mut list = BTreeMap::new();
        let mut again = || {
            lend(&a, &b, Some(&game), true).unwrap();
            mirror(&game, &b.join("Program Files/Kites"), &d.join("b"), &mut list).unwrap();
        };
        again();
        let its = b.join("Program Files/Kites");
        assert!(its.symlink_metadata().unwrap().is_dir() && its.join("kites.exe").symlink_metadata().unwrap().is_file());
        assert_eq!(std::fs::read_link(its.join("big")).unwrap(), big);
        assert_eq!(std::fs::read_link(b.join("Tools")).unwrap(), a.join("Tools"));
        assert_eq!(std::fs::read_link(b.join("Program Files/Other")).unwrap(), a.join("Program Files/Other"));
        assert!(read(b.join("windows/a")) == "b" && !b.join("users/kim").exists());
        // each writes its own
        write(its.join("save"), "two");
        write(its.join("data/one"), "two");
        std::fs::remove_file(its.join("kites.exe")).unwrap();
        write(game.join("save"), "one");
        write(game.join("data/one"), "one, longer");
        write(game.join("data/new"), "n");
        std::fs::remove_dir_all(a.join("Tools")).unwrap();
        again();
        assert_eq!((read(its.join("save")), read(its.join("data/one")), read(its.join("data/new"))), ("two".into(), "two".into(), "n".into()));
        assert!(!its.join("kites.exe").exists() && b.join("Tools").symlink_metadata().is_err());
        assert_eq!((read(game.join("save")), read(game.join("data/one"))), ("one".into(), "one, longer".into()));
        // an update of the game comes to it
        write(game.join("data/new"), "newer");
        again();
        assert_eq!(read(its.join("data/new")), "newer");
        // one grown large is linked where the copy was left as it was, not where it was changed
        for f in ["data/new", "data/one"] {
            std::fs::OpenOptions::new().write(true).open(game.join(f)).unwrap().set_len(SMALL + 1).unwrap();
        }
        again();
        assert_eq!(std::fs::read_link(its.join("data/new")).unwrap(), game.join("data/new"));
        assert!(its.join("data/one").symlink_metadata().unwrap().is_file() && read(its.join("data/one")) == "two");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
