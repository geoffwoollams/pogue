//! The GUI's settings (~/.config/wine-uwp-gui/settings.json) and state (~/.local/share/wine-uwp-gui/state.json).
use crate::runtime::RunnerKind;
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum ViewMode {
    #[default]
    Grid,
    List,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Theme {
    /// Light or dark as the desktop is.
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum SortBy {
    #[default]
    Name,
    LastPlayed,
    PlayTime,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    /// Use this wine-uwp folder (a runner folder, or a git checkout with its own build) instead of the downloaded
    /// runners, for every game, and never update it.
    pub custom_runtime: Option<PathBuf>,
    /// The runner games use unless they choose another (runtime.rs).
    pub default_runner: RunnerKind,
    /// Download new versions of Pogue and restart into them without asking.
    pub auto_update_self: bool,
    pub skipped_self_version: Option<String>,
    pub auto_update_runtime: bool,
    /// After wine-uwp is updated, bring every game's prefix up to date at once (behind the Updating overlay). Off:
    /// Wine does it for each game as it next starts.
    pub update_prefixes_now: bool,
    pub view: ViewMode,
    pub sort: SortBy,
    /// Package names hidden from the library.
    pub hidden: Vec<String>,
    pub show_hidden: bool,
    pub install_launcher: bool,
    /// Register the file types and links apps open with the desktop.
    pub register_file_types: bool,
    pub theme: Theme,
    /// How big the grid's cards are (1: their usual size).
    pub grid_zoom: f32,
    /// The selected game's artwork, blurred, behind the library.
    pub backdrop_art: bool,
    /// The app selected when the window was last closed.
    pub last_selected: Option<String>,
    /// The window's size (points) when it was last closed.
    pub window_size: Option<[f32; 2]>,
    /// The window was maximised when it was last closed.
    pub maximized: bool,
    /// It was fullscreen.
    pub fullscreen: bool,
    /// Minimise the window while a game started from it runs (it comes to the front again when the game closes either
    /// way). Off: it stays behind the game, as Steam's Big Picture does, with no glimpse of the desktop in between.
    pub minimize_while_playing: bool,
    /// While the window is fullscreen, start every game fullscreen, whatever its own "Run in a window" says.
    pub fullscreen_games: bool,
    /// The sidebar's Options and Launchers sections open (the same for every app).
    pub options_open: bool,
    pub launchers_open: bool,
    /// Launchers whose games are shown in the library ("steam", "lutris", "heroic", "bottles"): none until chosen.
    pub sources_on: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            custom_runtime: None,
            default_runner: RunnerKind::Normal,
            auto_update_self: true,
            skipped_self_version: None,
            auto_update_runtime: true,
            update_prefixes_now: false,
            view: ViewMode::Grid,
            sort: SortBy::Name,
            hidden: Vec::new(),
            show_hidden: false,
            install_launcher: true,
            register_file_types: true,
            theme: Theme::System,
            grid_zoom: 1.0,
            backdrop_art: true,
            last_selected: None,
            window_size: None,
            maximized: false,
            fullscreen: false,
            minimize_while_playing: false,
            fullscreen_games: true,
            options_open: false,
            launchers_open: false,
            sources_on: Vec::new(),
        }
    }
}

impl Settings {
    fn path() -> PathBuf {
        paths::gui_config().join("settings.json")
    }
    pub fn load() -> Self {
        std::fs::read(Self::path()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(data) = serde_json::to_vec_pretty(self) {
            let _ = util::write_atomic(&Self::path(), &data);
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct State {
    /// Prefixes the GUI created to run an installer in (ISO installs), by package name: uninstall may offer to delete them.
    pub created_prefixes: BTreeMap<String, PathBuf>,
    /// Loop devices and mount points the GUI set up for an ISO, cleaned up on the next start if the GUI died first.
    pub mounts: Vec<String>,
    /// Display names the user chose, by package name.
    pub renamed: BTreeMap<String, String>,
    /// Which app (version, by id) opens each file type (".mcpack") and scheme ("minecraft:"); "" is nobody.
    pub file_owners: BTreeMap<String, String>,
    /// Apps (versions) whose file types were already looked at: only a newly added one is asked about.
    pub assoc_seen: std::collections::BTreeSet<String>,
    /// Games (package names) already offered the runner with Wine Gecko: offered once, a "no" remembered.
    pub gecko_offered: std::collections::BTreeSet<String>,
    /// Whether a package uses web views, by "<package>@<version>": read once per version (gecko.rs).
    pub web_views: BTreeMap<String, bool>,
}

impl State {
    fn path() -> PathBuf {
        paths::gui_data().join("state.json")
    }
    pub fn load() -> Self {
        std::fs::read(Self::path()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(data) = serde_json::to_vec_pretty(self) {
            let _ = util::write_atomic(&Self::path(), &data);
        }
    }
}
