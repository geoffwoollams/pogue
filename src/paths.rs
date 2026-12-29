//! Where things live.
use std::path::{Path, PathBuf};

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(var) {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => home().join(fallback),
    }
}

pub fn data_home() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}
pub fn config_home() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}
pub fn cache_home() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache")
}

/// The GUI's own data: the installed binary, the wine-pogue runners, play records, state. Pogue was called
/// pogue before 0.5: migrate.rs moves its folders from those names.
pub fn gui_data() -> PathBuf {
    data_home().join("pogue")
}
pub fn gui_config() -> PathBuf {
    config_home().join("pogue")
}
pub fn gui_cache() -> PathBuf {
    cache_home().join("pogue")
}
/// The player's Downloads folder, whatever the desktop calls it.
pub fn downloads() -> PathBuf {
    let dirs = std::fs::read_to_string(config_home().join("user-dirs.dirs")).unwrap_or_default();
    let named = dirs.lines().find_map(|l| Some(l.trim().strip_prefix("XDG_DOWNLOAD_DIR=")?.trim_matches('"').replace("$HOME", &home().to_string_lossy())));
    named.map(PathBuf::from).filter(|p| p.is_absolute() && *p != home()).unwrap_or_else(|| home().join("Downloads"))
}
pub fn installed_exe() -> PathBuf {
    gui_data().join("bin").join("pogue")
}
/// Where Pogue kept wine-pogue's full release and scripts before the runners (removed once a runner is installed; the
/// folder kept its old name).
pub fn managed_runtime() -> PathBuf {
    gui_data().join("wine-uwp")
}
/// The wine-pogue runner Pogue downloads (wine-pogue; an older release's gecko, normal and 64only until it has moved), and `dev`: a
/// runner staged from a wine-pogue checkout chosen in Settings.
pub fn runners() -> PathBuf {
    gui_data().join("runners")
}
pub fn play_dir() -> PathBuf {
    // (visitors' games have markers and records of their own)
    if crate::arcade::is_on() {
        return crate::arcade::play_dir();
    }
    gui_data().join("play")
}
/// wine-pogue's data folder (prefix, logs, packages): shared with the command-line scripts.
pub fn uwp_data() -> PathBuf {
    match std::env::var_os("UWP_DATA_DIR") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => data_home().join("wine-pogue"),
    }
}
/// Where the versions of an app kept ready beside the first one live: one wine-pogue data folder (with its own prefix)
/// for each, `<this>/<package>/<slot>/`, with its own prefix and records (uwp.rs: uwp::Data::home).
pub fn versions_home() -> PathBuf {
    gui_data().join("versions")
}
pub fn version_home(name: &str, slot: &str) -> PathBuf {
    versions_home().join(name).join(slot)
}
pub fn uwp_logs() -> PathBuf {
    match std::env::var_os("UWP_LOGS") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => uwp_data().join("logs"),
    }
}
pub fn applications() -> PathBuf {
    data_home().join("applications")
}
/// The Wine prefix Windows programs opened from the desktop run in, when wine-pogue is the desktop's Wine (Settings).
pub fn default_prefix() -> PathBuf {
    gui_data().join("prefixes/default")
}
/// The Wine prefix UWP apps share (their packages and frameworks registered in it); before Pogue 0.6.1 it was
/// wine-pogue's data folder's prefix, a link to here now (migrate::move_uwp_prefix).
pub fn uwp_prefix() -> PathBuf {
    gui_data().join("prefixes/uwp")
}
/// The Wine prefix Windows 3.x and DOS games share (they are small, and were made for one C: drive).
pub fn retro_prefix() -> PathBuf {
    gui_data().join("prefixes/retro")
}
/// The prefixes of games and apps given one each (Settings), one folder per app.
pub fn app_prefixes() -> PathBuf {
    gui_data().join("prefixes/apps")
}
/// A new prefix for the app `id` there: a number is added while the folder is taken (or in `taken`).
pub fn new_app_prefix(id: &str, taken: &[PathBuf]) -> PathBuf {
    let mut p = app_prefixes().join(id);
    let mut n = 2;
    while p.exists() || taken.contains(&p) {
        p = app_prefixes().join(format!("{id}-{n}"));
        n += 1;
    }
    p
}
/// Whether a prefix is one of Pogue's shared ones (default, retro, uwp): never a game's own, never deleted with one.
pub fn is_shared_prefix(p: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let p = canon(p);
    [default_prefix(), retro_prefix(), uwp_prefix()].iter().any(|k| canon(k) == p)
}
/// Where Pogue puts new games (a game's own prefix or folder): the folder chosen in Settings, or the default one.
pub fn games_dir() -> PathBuf {
    crate::settings::Settings::load().games_dir()
}
/// The default for it: ~/Games/Pogue, apart from the ~/Games/<game> folders of other launchers (Lutris, Heroic).
pub fn default_games_dir() -> PathBuf {
    games_root().join("Pogue")
}
/// ~/Games, where launchers keep their games: searched for games already on this PC.
pub fn games_root() -> PathBuf {
    home().join("Games")
}
pub fn runtime_socket() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(gui_cache);
    dir.join("pogue.sock")
}

/// The binary launchers and Steam shortcuts should run: the installed copy if there is one, else this one.
pub fn launcher_exe() -> PathBuf {
    let installed = installed_exe();
    if installed.exists() {
        return installed;
    }
    crate::selfinstall::exe_path().unwrap_or(installed)
}
