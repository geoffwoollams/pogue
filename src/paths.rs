//! Where things live. See docs/plan.md, "Where things live".
use std::path::PathBuf;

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

/// The GUI's own data: the installed binary, the wine-uwp runners, play records, state.
pub fn gui_data() -> PathBuf {
    data_home().join("wine-uwp-gui")
}
pub fn gui_config() -> PathBuf {
    config_home().join("wine-uwp-gui")
}
pub fn gui_cache() -> PathBuf {
    cache_home().join("wine-uwp-gui")
}
pub fn installed_exe() -> PathBuf {
    gui_data().join("bin").join("wine-uwp-gui")
}
/// Where UWP Launcher kept wine-uwp's full release and scripts before the runners (removed once a runner is installed).
pub fn managed_runtime() -> PathBuf {
    gui_data().join("wine-uwp")
}
/// The wine-uwp runners UWP Launcher downloads, one folder per type (normal, gecko, 64only), and `dev`: a runner staged
/// from a wine-uwp checkout chosen in Settings.
pub fn runners() -> PathBuf {
    gui_data().join("runners")
}
pub fn play_dir() -> PathBuf {
    gui_data().join("play")
}
/// wine-uwp's data folder (prefix, logs, packages): shared with the command-line scripts.
pub fn uwp_data() -> PathBuf {
    match std::env::var_os("UWP_DATA_DIR") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => data_home().join("wine-uwp"),
    }
}
/// Where the versions of an app kept ready beside the first one live: one wine-uwp data folder (with its own prefix)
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
pub fn games_dir() -> PathBuf {
    home().join("Games")
}
pub fn runtime_socket() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(gui_cache);
    dir.join("wine-uwp-gui.sock")
}

/// The binary launchers and Steam shortcuts should run: the installed copy if there is one, else this one.
pub fn launcher_exe() -> PathBuf {
    let installed = installed_exe();
    if installed.exists() {
        return installed;
    }
    std::env::current_exe().unwrap_or(installed)
}
