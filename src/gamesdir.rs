//! The folder new games go into: what is sent from another computer, Store packages and what an arcade's desk sends. It is
//! ~/Games/Pogue unless the player chose another one. Choosing one moves nothing: games stay where they are, and Pogue
//! goes on knowing the folders used before.
//!
//! In it is a folder for each console, or other thing a game was made for: Pogue puts games into them, and what the player
//! puts there is found (folders.rs). They are made once.
use crate::consoles::{Console, System};
use crate::guestos::OsVersion;
use crate::paths;
use crate::settings::Settings;
use crate::wingames::GameKind;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

pub const WINDOWS: &str = "Windows";
pub const WINDOWS_3X: &str = "Windows 3.x";
pub const WINDOWS_9X: &str = "Windows 9x";
pub const DOS: &str = "DOS";
pub const STORE: &str = "Windows Store";
pub const ADVENTURES: &str = "Classic Adventures";
pub const LINUX: &str = "Linux";
/// For what can't be told what it was made for. It is made when something comes into it.
pub const UNKNOWN: &str = "Unknown";

/// The same in every language: other programs, and copies of the folder, find them by their names.
pub const FOLDERS: [&str; 28] = ["Android", ADVENTURES, DOS, "Dreamcast", "Flash", "Game Boy", "Game Boy Advance", "Game Boy Color", "GameCube", LINUX, "Master System",
                                 "Mega Drive", "NES", "Nintendo 64", "Nintendo DS", "PlayStation", "PlayStation 2", "PlayStation 3", "PSP", "Shockwave", "SNES", "Wii",
                                 WINDOWS, WINDOWS_3X, WINDOWS_9X, STORE, "Xbox", "Xbox 360"];

fn of_system(s: System) -> &'static str {
    match s {
        System::Nes => "NES",
        System::Snes => "SNES",
        System::N64 => "Nintendo 64",
        System::GameCube => "GameCube",
        System::Wii => "Wii",
        System::GameBoy => "Game Boy",
        System::GameBoyColor => "Game Boy Color",
        System::GameBoyAdvance => "Game Boy Advance",
        System::Nds => "Nintendo DS",
        System::MasterSystem => "Master System",
        System::MegaDrive => "Mega Drive",
        System::Dreamcast => "Dreamcast",
        System::Psp => "PSP",
        System::Adventure => ADVENTURES,
        System::Flash => "Flash",
        System::Shockwave => "Shockwave",
        System::Linux => LINUX,
    }
}

/// The folder for a console's game. `system`: what its runner says it was made for; `file`: its file, for one whose runner
/// didn't. None: that can't be told.
pub fn of_console(c: Console, system: &str, file: &str) -> Option<&'static str> {
    if let Some(s) = System::from_key(system).filter(|s| s.console() == c) {
        return Some(of_system(s));
    }
    let ext = Path::new(file).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    Some(match (c, ext.as_str()) {
        (Console::Xbox360, _) => "Xbox 360",
        (Console::Xbox, _) => "Xbox",
        (Console::Psx, _) => "PlayStation",
        (Console::Ps2, _) => "PlayStation 2",
        (Console::Ps3, _) => "PlayStation 3",
        (Console::Psp, _) => "PSP",
        (Console::Dreamcast, _) => "Dreamcast",
        (Console::Nds, _) => "Nintendo DS",
        (Console::Adventure, _) => ADVENTURES,
        (Console::Linux, _) => LINUX,
        (Console::Flash, "dcr" | "dir" | "dxr") => "Shockwave",
        (Console::Flash, _) => "Flash",
        (Console::Nintendo, "wbfs" | "wad") => "Wii",
        (Console::Nintendo, "gcm") => "GameCube",
        (Console::Cartridge, "nes") => "NES",
        (Console::Cartridge, "sfc" | "smc") => "SNES",
        (Console::Cartridge, "z64" | "n64" | "v64") => "Nintendo 64",
        (Console::Cartridge, "gb") => "Game Boy",
        (Console::Cartridge, "gbc") => "Game Boy Color",
        (Console::Cartridge, "gba") => "Game Boy Advance",
        (Console::Cartridge, "sms") => "Master System",
        (Console::Cartridge, "md" | "gen" | "smd") => "Mega Drive",
        (Console::Nintendo | Console::Cartridge, _) => return None,
    })
}

pub fn of_windows(k: GameKind) -> &'static str {
    match k {
        GameKind::Dos => DOS,
        GameKind::Win3x | GameKind::Os(OsVersion::Win1 | OsVersion::Win2 | OsVersion::Win30 | OsVersion::Win31) => WINDOWS_3X,
        GameKind::Os(OsVersion::Win95 | OsVersion::Win98 | OsVersion::Win98Se | OsVersion::WinMe) => WINDOWS_9X,
        GameKind::Windows | GameKind::Os(_) => WINDOWS,
    }
}

/// The console's folder this name is, however it is written.
pub fn named(name: &std::ffi::OsStr) -> Option<&'static str> {
    FOLDERS.into_iter().find(|f| name.eq_ignore_ascii_case(f))
}

/// Whether it is the name of one of the folders games are put into.
pub fn is_for_many(name: &std::ffi::OsStr) -> bool {
    named(name).is_some() || name.eq_ignore_ascii_case(UNKNOWN)
}

/// The console's folder in a folder of games: the one there is, whatever its capitals.
fn folder_of(games: &Path, name: &str) -> PathBuf {
    let exact = games.join(name);
    if exact.symlink_metadata().is_ok() {
        return exact;
    }
    let there = std::fs::read_dir(games).into_iter().flatten().flatten().map(|e| e.path());
    there.filter(|p| p.is_dir()).find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name))).unwrap_or(exact)
}

/// Every place in a folder of games that is a console's, there or not.
fn consoles_in(games: &Path) -> Vec<PathBuf> {
    let there = std::fs::read_dir(games).into_iter().flatten().flatten().filter(|e| is_for_many(&e.file_name())).map(|e| e.path());
    let mut all: Vec<PathBuf> = FOLDERS.iter().chain([&UNKNOWN]).map(|f| games.join(f)).collect();
    all.extend(there.filter(|p| !all.contains(p)).collect::<Vec<_>>());
    all
}

/// Every folder that is for many games: those of games, and the consoles' in them.
pub fn shared_of(s: &Settings) -> Vec<PathBuf> {
    all_of(s).into_iter().flat_map(|d| consoles_in(&d).into_iter().chain([d])).collect()
}

/// A file that says: what is in this folder isn't for the library.
pub const PASSED_OVER: &str = ".pogue-ignore";

pub fn is_passed_over(dir: &Path) -> bool {
    dir.join(PASSED_OVER).symlink_metadata().is_ok()
}

/// Where a game for this console goes: into its folder if `base` is a folder of games, not one chosen just for it. One for
/// which that can't be told goes into the folder for those, never beside them.
pub fn place(base: &Path, console: Option<&str>) -> PathBuf {
    if all().iter().any(|d| real(d) == real(base)) { folder_of(base, console.unwrap_or(UNKNOWN)) } else { base.to_path_buf() }
}

/// Make the consoles' folders in a folder of games, those that weren't made there before: one the player deleted stays
/// away. What can't be made is no error, and is tried again another time.
pub fn make(games: &Path) {
    use crate::consoles::{read_json, write_json};
    if ready(games).is_err() {
        return;
    }
    #[cfg(feature = "dev")]
    crate::dev::take_for_games(games);
    let file = paths::gui_data().join("folders/made.json");
    let _one = crate::util::alone("console-folders");
    let mut made: BTreeMap<PathBuf, BTreeSet<String>> = read_json(&file);
    let mine = made.entry(games.to_path_buf()).or_default();
    let before = mine.len();
    for f in FOLDERS {
        if !mine.contains(f) && (folder_of(games, f).is_dir() || std::fs::create_dir_all(games.join(f)).is_ok()) {
            mine.insert(f.into());
        }
    }
    if mine.len() != before {
        let _ = write_json(&file, &made);
    }
}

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
    #[cfg(feature = "dev")]
    if let Some(d) = &dir {
        crate::dev::take_for_games(d);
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

fn coming() -> Option<std::fs::File> {
    let at = paths::gui_data().join("locks/games-coming");
    std::fs::create_dir_all(at.parent()?).ok()?;
    std::fs::File::options().create(true).truncate(false).write(true).open(at).ok()
}

/// Held while Pogue puts games into folders, which others may be doing too: what is there isn't looked at until it is done.
/// It ends with the process, however that does.
pub fn putting() -> Option<std::fs::File> {
    use std::os::fd::AsRawFd;
    coming().filter(|f| unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_SH) } == 0)
}

pub fn is_being_put() -> bool {
    use std::os::fd::AsRawFd;
    coming().is_some_and(|f| unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EWOULDBLOCK))
}

/// Where the disks are.
pub fn mounts() -> Vec<PathBuf> {
    crate::reach::mounts(&String::from_utf8_lossy(&std::fs::read("/proc/self/mountinfo").unwrap_or_default())).into_iter().map(|m| m.at).collect()
}

/// The place of the disk a folder is on (None: the system's own).
fn mount_of(p: &Path) -> Option<PathBuf> {
    let p = real(p);
    mounts().into_iter().filter(|m| m.parent().is_some() && p.starts_with(m)).max_by_key(|m| m.components().count())
}

/// The folder a game was put into, in the folder of games `p` is in or a console's there.
pub fn game_folder(p: &Path) -> Option<PathBuf> {
    folder_in(&shared_of(&Settings::load()), p)
}

fn folder_in(all: &[PathBuf], p: &Path) -> Option<PathBuf> {
    // (the innermost of them)
    let (top, names) = all.iter().flat_map(|d| [d.clone(), real(d)]).filter_map(|d| {
        let names = p.strip_prefix(&d).ok()?.components().map(|c| matches!(c, Component::Normal(_)).then(|| PathBuf::from(c.as_os_str()))).collect::<Option<Vec<_>>>()?;
        Some((d, names))
    }).min_by_key(|(_, names)| names.len())?;
    names.first().map(|n| top.join(n))
}

/// Whether a folder is something put into a folder of games: never one of those itself or a console's in it, nor what
/// holds one.
pub fn is_in_one(p: &Path) -> bool {
    let all = shared_of(&Settings::load());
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
        // a console's folder is nobody's own
        let all: Vec<PathBuf> = consoles_in(&all[0]).into_iter().chain(all).collect();
        let of = |p: &str| folder_in(&all, Path::new(p));
        assert_eq!((of("/nowhere/games/Wii"), of("/nowhere/games/Wii/Kites/a.iso")), (None, Some("/nowhere/games/Wii/Kites".into())));
        assert_eq!(of("/nowhere/games/Wii Kites/a.iso"), Some("/nowhere/games/Wii Kites".into()));
    }

    #[test]
    fn a_folder_for_every_console() {
        for s in System::ALL {
            assert!(FOLDERS.contains(&of_console(s.console(), s.key(), "").unwrap()), "{s:?}");
        }
        for c in Console::ALL {
            let f = of_console(c, "", "");
            assert!(f.map_or(matches!(c, Console::Nintendo | Console::Cartridge), |f| FOLDERS.contains(&f)), "{c:?}");
        }
        assert_eq!((of_console(Console::Nintendo, "", "a.WBFS"), of_console(Console::Nintendo, "nes", "a.rvz")), (Some("Wii"), None));
        assert_eq!((of_windows(GameKind::Os(OsVersion::WinMe)), of_windows(GameKind::Os(OsVersion::Win31)), of_windows(GameKind::Dos)), (WINDOWS_9X, WINDOWS_3X, DOS));
        let mut sorted = FOLDERS;
        sorted.sort_by_key(|f| f.to_lowercase());
        sorted.windows(2).for_each(|w| assert_ne!(w[0].to_lowercase(), w[1].to_lowercase()));
    }

    #[test]
    fn a_folder_that_is_there_is_used() {
        let d = std::env::temp_dir().join(format!("pogue-gamesdir-{}", std::process::id()));
        std::fs::create_dir_all(d.join("gamecube")).unwrap();
        assert_eq!((folder_of(&d, "GameCube"), folder_of(&d, "Wii")), (d.join("gamecube"), d.join("Wii")));
        assert!(consoles_in(&d).contains(&d.join("gamecube")) && consoles_in(&d).contains(&d.join("GameCube")));
        // (one chosen for a single game isn't given folders)
        assert_eq!(place(&d, Some("Wii")), d);
        std::fs::remove_dir_all(d).unwrap();
    }
}
