//! The folder new games go into: what is sent from another computer, Store packages and what an arcade's desk sends. It is
//! ~/Games/Pogue unless the player chose another one. Choosing one moves nothing: games stay where they are, and Pogue
//! goes on knowing the folders used before.
use crate::paths;
use crate::settings::Settings;
use std::path::{Component, Path, PathBuf};

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Every folder games were ever put into: today's first, and always the default one.
pub fn all_of(s: &Settings) -> Vec<PathBuf> {
    let mut all = Vec::new();
    for d in s.games_folder.iter().cloned().chain([paths::default_games_dir()]).chain(s.games_folders_before.iter().cloned()) {
        if d.is_absolute() && !all.contains(&d) {
            all.push(d);
        }
    }
    all
}

pub fn all() -> Vec<PathBuf> {
    all_of(&Settings::load())
}

/// Use another folder from now on (None: the default one).
pub fn choose(s: &mut Settings, dir: Option<PathBuf>) {
    let dir = dir.filter(|d| real(d) != real(&paths::default_games_dir()));
    if let Some(was) = s.games_folder.take().filter(|w| Some(w) != dir.as_ref()) {
        s.games_folders_before.retain(|b| *b != was);
        s.games_folders_before.push(was);
    }
    s.games_folder_disk = dir.as_deref().and_then(mount_of);
    s.games_folder = dir;
}

/// Whether games can be put into this folder now. One the player chose is never made anew: when it isn't there, its disk
/// isn't, and the empty folder a disk is put in is no place for them either.
pub fn ready(base: &Path) -> Result<(), String> {
    if base == paths::default_games_dir() {
        return Ok(());
    }
    let s = Settings::load();
    let empty = || std::fs::read_dir(base).is_ok_and(|mut d| d.next().is_none());
    let unplugged = || s.games_folder.as_deref() == Some(base) && s.games_folder_disk.as_ref().is_some_and(|d| !mounts().contains(d));
    if !base.is_dir() || empty() && unplugged() {
        return Err(t!("{folder} isn't there at the moment. Connect its disk, or choose another folder for new games in Settings.", folder = base.display()));
    }
    Ok(())
}

/// Where the disks are.
pub fn mounts() -> Vec<PathBuf> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    text.lines().filter_map(|l| l.split(' ').nth(4))
        .map(|m| PathBuf::from(m.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\"))).collect()
}

/// The place of the disk a folder is on (None: the system's own).
fn mount_of(p: &Path) -> Option<PathBuf> {
    let p = real(p);
    mounts().into_iter().filter(|m| m.parent().is_some() && p.starts_with(m)).max_by_key(|m| m.components().count())
}

/// The names from one of the folders of games down to a place in it, and that folder.
fn within(all: &[PathBuf], p: &Path) -> Option<(PathBuf, Vec<PathBuf>)> {
    all.iter().flat_map(|d| [d.clone(), real(d)]).filter_map(|d| {
        let names = p.strip_prefix(&d).ok()?.components().map(|c| matches!(c, Component::Normal(_)).then(|| PathBuf::from(c.as_os_str()))).collect::<Option<Vec<_>>>()?;
        Some((d, names))
    }).min_by_key(|(_, names)| names.len())
}

/// The folder a game was put into, in the folder of games `p` is in.
pub fn game_folder(p: &Path) -> Option<PathBuf> {
    folder_in(&all(), p)
}

fn folder_in(all: &[PathBuf], p: &Path) -> Option<PathBuf> {
    let (top, names) = within(all, p)?;
    names.first().map(|n| top.join(n))
}

/// Whether a folder is something put into a folder of games: never one of those itself, nor what holds one.
pub fn is_in_one(p: &Path) -> bool {
    let all = all();
    let p = real(p);
    folder_in(&all, &p).is_some_and(|top| p.starts_with(real(&top))) && !all.iter().any(|d| real(d).starts_with(&p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_from_before_stay_known() {
        let mut s = Settings::default();
        let default = paths::default_games_dir();
        assert_eq!(all_of(&s), [default.clone()]);
        let (a, b) = (PathBuf::from("/nowhere/a"), PathBuf::from("/nowhere/b"));
        choose(&mut s, Some(a.clone()));
        choose(&mut s, Some(b.clone()));
        assert_eq!(all_of(&s), [b.clone(), default.clone(), a.clone()]);
        choose(&mut s, Some(default.clone()));
        assert_eq!((s.games_folder.clone(), all_of(&s)), (None, vec![default.clone(), a.clone(), b.clone()]));
        choose(&mut s, Some(a.clone()));
        choose(&mut s, None);
        assert_eq!(all_of(&s), [default, b, a]);
    }

    #[test]
    fn a_games_own_folder() {
        let all = [PathBuf::from("/nowhere/games"), PathBuf::from("/nowhere/games/inner")];
        let of = |p: &str| folder_in(&all, Path::new(p));
        assert_eq!(of("/nowhere/games/kites/bin/kites.exe"), Some("/nowhere/games/kites".into()));
        assert_eq!(of("/nowhere/games/inner/kites/a"), Some("/nowhere/games/inner/kites".into()));
        assert_eq!((of("/nowhere/games"), of("/nowhere/other/x"), of("/nowhere/games/../x")), (None, None, None));
    }
}
