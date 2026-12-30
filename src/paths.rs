//! Where things live, and which Pogue this is: a build with the feature `dev` is another program than Pogue, with everything of
//! its own (dev.rs).
use std::path::{Path, PathBuf};

pub const DEV: bool = cfg!(feature = "dev");
/// What it is called, for people and for the desktop, and its installed program.
pub const NAME: &str = if DEV { "PogueDev" } else { "Pogue" };
pub const ID: &str = if DEV { "pogue-dev" } else { "pogue" };
pub const PROGRAM: &str = if DEV { "PogueDev" } else { "pogue" };

/// In the process that copies a game from the regular Pogue, which can only read: the folders are that one's.
#[cfg(feature = "dev")]
pub static AS_REGULAR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn has_own() -> bool {
    #[cfg(feature = "dev")]
    return !AS_REGULAR.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(feature = "dev"))]
    false
}

pub fn home() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    // (a unit test makes nothing in the real one)
    #[cfg(test)]
    let home = if tests::may_use(&home) { home } else { std::env::temp_dir().join(format!("{ID}-unit-tests")) };
    home
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(var) {
        #[cfg(test)]
        Some(v) if !tests::may_use(Path::new(&v)) => home().join(fallback),
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => home().join(fallback),
    }
}

/// The folder of that kind that this Pogue and all it starts use.
fn own(var: &str, fallback: &str) -> PathBuf {
    let dir = xdg(var, fallback);
    // (what this one has started has it in its environment already)
    if has_own() && !dir.ends_with(ID) { dir.join(ID) } else { dir }
}
/// The desktop's, and other programs'.
fn desktops(var: &str, fallback: &str) -> PathBuf {
    let dir = xdg(var, fallback);
    if DEV && dir.ends_with(ID) { dir.parent().map(Path::to_path_buf).unwrap_or(dir) } else { dir }
}

pub fn data_home() -> PathBuf {
    own("XDG_DATA_HOME", ".local/share")
}
pub fn config_home() -> PathBuf {
    own("XDG_CONFIG_HOME", ".config")
}
pub fn cache_home() -> PathBuf {
    own("XDG_CACHE_HOME", ".cache")
}
pub fn desktop_data_home() -> PathBuf {
    desktops("XDG_DATA_HOME", ".local/share")
}
pub fn desktop_config_home() -> PathBuf {
    desktops("XDG_CONFIG_HOME", ".config")
}
pub fn desktop_cache_home() -> PathBuf {
    desktops("XDG_CACHE_HOME", ".cache")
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
    let dirs = std::fs::read_to_string(desktop_config_home().join("user-dirs.dirs")).unwrap_or_default();
    let named = dirs.lines().find_map(|l| Some(l.trim().strip_prefix("XDG_DOWNLOAD_DIR=")?.trim_matches('"').replace("$HOME", &home().to_string_lossy())));
    named.map(PathBuf::from).filter(|p| p.is_absolute() && *p != home()).unwrap_or_else(|| home().join("Downloads"))
}
pub fn installed_exe() -> PathBuf {
    gui_data().join("bin").join(PROGRAM)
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
        return crate::arcade::own_play_dir();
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
    games_root().join(if has_own() { NAME } else { "Pogue" })
}
/// ~/Games, where launchers keep their games: searched for games already on this PC.
pub fn games_root() -> PathBuf {
    home().join("Games")
}
/// Where Pogue and wine-pogue are downloaded to.
pub fn fetched() -> PathBuf {
    gui_cache().join("downloads")
}

pub fn runtime_socket() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(gui_cache);
    dir.join(format!("{ID}.sock"))
}

/// The binary launchers and Steam shortcuts should run: the installed copy if there is one, else this one.
pub fn launcher_exe() -> PathBuf {
    let installed = installed_exe();
    if installed.exists() {
        return installed;
    }
    crate::selfinstall::exe_path().unwrap_or(installed)
}

/// Every place this Pogue uses of its own, by what it is for: what a second one beside it may not share.
#[cfg(any(test, feature = "dev"))]
pub fn every() -> std::collections::BTreeMap<&'static str, PathBuf> {
    let mut all: std::collections::BTreeMap<&'static str, PathBuf> = [
        ("data", gui_data()), ("settings", crate::settings::Settings::path()), ("cache", gui_cache()), ("program", installed_exe()),
        ("wine-pogue", runners()), ("wine-pogue's data", uwp_data()), ("logs", uwp_logs()), ("games", default_games_dir()),
        ("prefix: default", default_prefix()), ("prefix: Store apps", uwp_prefix()), ("prefix: DOS", retro_prefix()), ("prefixes", app_prefixes()),
        ("versions", versions_home()), ("socket", runtime_socket()), ("lobby socket", runtime_socket().with_file_name(format!("{ID}-lobby.json"))),
        ("games' menu entries", applications()), ("menu entry", crate::selfinstall::desktop_file()), ("icon", crate::selfinstall::icon_file()),
        ("kinds of files", crate::selfinstall::mime_file()), ("Android's program", gui_data().join("android")), ("Android's games", crate::android::home()),
    ].into();
    for c in crate::consoles::Console::ALL {
        let key = c.source().key();
        let named = |what: &str| -> &'static str { format!("{key}: {what}").leak() };
        all.extend([(named("program"), c.dir()), (named("saves and settings"), c.data()), (named("cache"), c.cache())]);
    }
    all
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A home folder, or one of the desktop's, that a test was given: made for it, or one that isn't there.
    pub fn may_use(p: &Path) -> bool {
        p == Path::new("/home/player") || p.starts_with(std::env::temp_dir()) && p != std::env::temp_dir()
    }

    #[test]
    fn nothing_is_made_in_the_real_home() {
        // (the sockets are where the desktop says, and only named here)
        let all = every().into_iter().filter(|(name, _)| !name.contains("socket")).map(|p| p.1);
        for p in all.chain([home(), desktop_data_home(), desktop_config_home(), desktop_cache_home()]) {
            assert!(p.starts_with(std::env::temp_dir()), "{}", p.display());
        }
    }

    /// What each of the two uses, from a home folder without anything set.
    #[test]
    fn a_place_for_each() {
        let r = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "paths::tests::said", "--nocapture", "--include-ignored"])
            .env_clear().env("HOME", "/home/player").env("XDG_RUNTIME_DIR", "/run/user/1").output().unwrap();
        let said = String::from_utf8_lossy(&r.stdout).to_string();
        let all: Vec<(String, String)> = said.lines().filter_map(|l| l.split_once("PLACE ")?.1.split_once('\t').map(|(n, p)| (n.to_string(), p.to_string()))).collect();
        assert!(all.len() > 50, "{said}");
        let regular = ["/home/player/.local/share/pogue", "/home/player/.config/pogue/", "/home/player/.cache/pogue", "/home/player/.local/share/wine-pogue",
            "/home/player/.local/share/waydroid-pogue", "/home/player/Games/Pogue", "/run/user/1/pogue.sock", "/run/user/1/pogue-lobby.json",
            "/home/player/.local/share/applications", "/home/player/.local/share/icons/hicolor/256x256/apps/pogue.png", "/home/player/.local/share/mime/packages/pogue.xml"];
        let devs = ["/home/player/.local/share/pogue-dev/", "/home/player/.config/pogue-dev/", "/home/player/.cache/pogue-dev/", "/home/player/Games/PogueDev",
            "/run/user/1/pogue-dev.sock", "/run/user/1/pogue-dev-lobby.json", "/home/player/.local/share/applications/pogue-dev.desktop",
            "/home/player/.local/share/icons/hicolor/256x256/apps/pogue-dev.png"];
        // (a folder's name is all of a part of the path: pogue-dev isn't in pogue)
        let within = |p: &str, d: &str| Path::new(p).starts_with(d.trim_end_matches('/'));
        for (name, p) in &all {
            println!("{name}: {p}");
            if DEV {
                assert!(devs.iter().any(|d| within(p, d)), "{name} isn't PogueDev's: {p}");
                let shared = p.ends_with("pogue-dev.desktop");
                assert!(!regular.iter().any(|d| within(p, d)) || shared, "{name} is the regular one's: {p}");
            } else {
                assert!(regular.iter().any(|d| within(p, d)), "{name}: {p}");
                assert!(!p.to_lowercase().replace('-', "").contains("poguedev"), "{name}: {p}");
            }
        }
    }

    #[test]
    #[ignore]
    fn said() {
        for (name, p) in every() {
            println!("PLACE {name}\t{}", p.display());
        }
    }
}
