//! The GUI's settings (~/.config/pogue/settings.json) and state (~/.local/share/pogue/state.json).
use crate::netlimit::{Net, On};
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

/// Which games the library shows. (The aliases are the choices there were before: settings may still name them.)
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum GameFilter {
    #[default]
    All,
    /// Everything of Windows set up here: Store (UWP) apps, Windows and DOS games, and whole old Windows installations.
    #[serde(alias = "Uwp", alias = "Win32", alias = "Bit16", alias = "Modern", alias = "Retro")]
    Windows,
    /// The original Xbox's and the Xbox 360's.
    #[serde(alias = "Xbox360")]
    Xbox,
    /// Every PlayStation's.
    #[serde(alias = "Psx", alias = "Ps2", alias = "Ps3")]
    PlayStation,
    /// Nintendo's consoles, those at the television and those in the hand.
    Nintendo,
    Sega,
    /// Classic adventures, and games made for web pages.
    Adventures,
    Linux,
    Android,
    /// Other launchers' (Steam, Lutris, Heroic, Bottles).
    External,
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
    /// Use this wine-pogue folder (a runner folder, or a git checkout with its own build) instead of the downloaded
    /// runners, for every game, and never update it.
    pub custom_runtime: Option<PathBuf>,
    /// Download new versions of Pogue and restart into them without asking.
    pub auto_update_self: bool,
    pub skipped_self_version: Option<String>,
    pub auto_update_runtime: bool,
    /// After wine-pogue is updated, bring every game's prefix up to date at once (behind the Updating overlay). Off:
    /// Wine does it for each game as it next starts.
    pub update_prefixes_now: bool,
    /// A newly added game or app gets a prefix of its own (prefixes/apps/) instead of a shared one.
    pub own_prefixes: bool,
    /// Windows games without a runner of their own choice begin on GE-Proton, once it is here, rather than on wine-pogue
    /// (runners.rs, stands_for).
    pub ge_proton_by_default: bool,
    pub view: ViewMode,
    pub sort: SortBy,
    /// The top bar's filter.
    pub filter: GameFilter,
    /// Of those, only the ones made for this (`made_for`'s key).
    pub filter_only: Option<String>,
    /// Package names hidden from the library.
    pub hidden: Vec<String>,
    pub show_hidden: bool,
    pub install_launcher: bool,
    /// Register the file types and links apps open with the desktop.
    pub register_file_types: bool,
    /// wine-pogue is the desktop's app for Windows programs (.exe, .msi, …), run in the prefixes/default prefix.
    pub wine_default: bool,
    pub theme: Theme,
    /// How big the grid's cards are (1: their usual size).
    pub grid_zoom: f32,
    /// The sidebar takes the selected game's colours, and its artwork, blurred.
    pub backdrop_art: bool,
    /// Live tiles: the cards show what UWP apps put on their Start tiles (tiles.rs).
    pub live_tiles: bool,
    /// Fetch the web addresses apps give their tiles and badges to update from (and the pictures tiles show from the web).
    pub tile_web: bool,
    /// Tiles change without sliding (and anything else that moves, where it can).
    pub reduce_motion: bool,
    /// What happens to a game that is given to Pogue and isn't in its folder of games.
    pub bring_in: crate::bringin::How,
    /// The app selected when the window was last closed.
    pub last_selected: Option<String>,
    /// The window's size (points) when it was last closed.
    pub window_size: Option<[f32; 2]>,
    /// The window's top-left corner (points) when it was last closed, and the scale (pixels per point) it had then.
    pub window_pos: Option<[f32; 2]>,
    pub window_ppp: Option<f32>,
    /// The window was maximised when it was last closed.
    pub maximized: bool,
    /// It was fullscreen.
    pub fullscreen: bool,
    /// Minimise the window while a game started from it runs (it comes to the front again when the game closes either
    /// way). Off: it stays behind the game, as Steam's Big Picture does, with no glimpse of the desktop in between.
    pub minimize_while_playing: bool,
    /// The Xbox or PS button also opens the in-game menu while Steam runs, which has a menu of its own for it.
    pub home_with_steam: bool,
    /// While the window is fullscreen, start every game fullscreen, whatever its own "Start in a window" says.
    pub fullscreen_games: bool,
    /// When a game crashes or fails to start, send its problem report to Pogue's developer without asking.
    pub auto_submit_reports: bool,
    /// The sidebar's Options and Launchers sections open (the same for every app).
    pub options_open: bool,
    pub launchers_open: bool,
    /// The sidebar's Permissions section (what a UWP app's manifest says it may do) open.
    pub permissions_open: bool,
    /// The sidebar's Add-ons (DLC) section open.
    pub addons_open: bool,
    /// A DOS game's DOS settings section open.
    pub dos_open: bool,
    /// The sidebar's Controller section is open (DOS and Windows 3.x games).
    pub controls_open: bool,
    /// The sidebar's Players section is open (the consoles' games).
    pub players_open: bool,
    /// The sidebar folded away (the toggle on its edge, or Ctrl+B): the library takes the whole width.
    pub sidebar_hidden: bool,
    /// Launchers whose games are shown in the library ("steam", "lutris", "heroic", "bottles"): none until chosen.
    pub sources_on: Vec<String>,
    /// Folders whose games are in the library by themselves (folders.rs).
    pub library_folders: Vec<PathBuf>,
    /// Where new games go (gamesdir.rs), if not into the default folder; the disk it is on, by its place; and the folders
    /// used before.
    pub games_folder: Option<PathBuf>,
    pub games_folder_disk: Option<PathBuf>,
    pub games_folders_before: Vec<PathBuf>,
    /// What is put into it by hand is added to the library, as from the folders above.
    pub watch_games_folder: bool,
    /// The player name games see (WINE_UWP_GAMERTAG): empty for wine-pogue's own (the first name of the account).
    pub gamertag: String,
    /// The gamer picture games see (WINE_UWP_GAMERPIC): Pogue's copy of the picture chosen, or None for Pogue's logo.
    pub gamerpic: Option<PathBuf>,
    /// The Minecraft skin (WINE_UWP_MC_SKIN): Pogue's copy of the PNG chosen, or None for none.
    pub mc_skin: Option<PathBuf>,
    /// The skin's arms (WINE_UWP_MC_SKIN_MODEL).
    pub mc_skin_model: crate::skin::Model,
    /// The size of the pictures of each console's games, by the console's key, where it isn't Automatic.
    pub console_resolutions: std::collections::BTreeMap<String, String>,
    /// PlayStation games run on the graphics card that saves power, on a computer with two.
    pub playstation_saves_power: bool,
    /// The PlayStation 3: circle confirms, as on Japanese consoles.
    pub playstation_circle: bool,
    /// Several instances of a console's game at one computer are spread evenly over its screens. Off: all of them share
    /// the screen Pogue is on.
    pub spread_instances: bool,
    /// Xbox 360 and PlayStation 3 games can be started for several players too.
    pub heavy_instances: bool,
    /// Computers the consoles' games look for besides those they find by themselves, as the player typed them.
    pub lan_peers: String,
    /// What games may reach (netlimit.rs), where a game has no choice of its own.
    #[serde(flatten, with = "crate::netlimit::saved_all")]
    pub games_net: Net,
    /// The same for the games on one runner, by its key (netlimit::On), where it isn't as for all. As text: a word that only a
    /// newer Pogue knows stays there, and is no choice here.
    #[serde(flatten, with = "crate::netlimit::saved_runners")]
    pub runners_net: BTreeMap<String, String>,
    /// The games of other launchers, by id, that start although `games_net` can't be kept to in them.
    pub net_anyway: std::collections::BTreeSet<String>,
    /// Parental controls: the Xbox Live privileges switched off (Privilege keys), taken away in every game.
    pub denied: Vec<String>,
    /// Update to pre-releases of wine-pogue and Pogue too.
    pub prereleases: bool,
    /// Where the player is, which games get as their location: found when Pogue starts while there is none
    /// (unless the player cleared it), or chosen in Settings.
    pub location: Option<crate::location::Location>,
    /// The player cleared the location: games get none (Windows' location off), and it isn't looked for again.
    pub location_cleared: bool,
    /// The language Pogue is shown in (i18n.rs's code); None: the OS's.
    pub language: Option<String>,
    /// Send analytics each time Pogue opens (analytics.rs). Off unless the player turns it on.
    pub analytics: bool,
    /// Other Pogues on the network can find this one and offer it games (net.rs): on unless turned off.
    pub network_visible: bool,
    /// The name other Pogues list this computer by: empty for its host name.
    pub network_name: String,
    /// What games run on is handed to other Pogues on the network, and taken from them (net/source.rs): on unless turned off.
    pub network_pass_on: bool,
    /// Others on the network see that this player is there and what they play, and can invite them (net/lobby.rs): off until
    /// the player turns it on. Asked once, when "Playing nearby" is opened first.
    pub player_visible: bool,
    pub player_visible_asked: bool,
    /// Invites wait without a word.
    pub do_not_disturb: bool,
    /// Closing or minimising the window leaves Pogue there without it (background.rs); whether it was said that the desktop has
    /// no place for its icon.
    pub keep_running: bool,
    pub keep_running_told: bool,
    /// Pogue's icon beside the clock, with its window and without.
    pub tray_icon: bool,
    /// Started at the login without its window, while it stays without one at all.
    pub login_quiet: bool,
    /// The file is there and couldn't be read: these are the defaults, never written over it.
    #[serde(skip)]
    pub unread: bool,
}

/// Parental controls: what a game may do, as groups of Xbox Live privileges (wine-pogue's WINE_UWP_XBL_DENY).
pub struct Privilege {
    pub key: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub ids: &'static [u32],
}

pub const PRIVILEGES: &[Privilege] = &[
    Privilege { key: "multiplayer", label: n!("Play multiplayer games"), about: n!("Online and LAN multiplayer sessions"), ids: &[254] },
    Privilege { key: "parties", label: n!("Join parties"), about: n!("Party chat and joining friends' parties"), ids: &[203] },
    Privilege { key: "chat", label: n!("Chat with other players"), about: n!("Text and voice chat, in games and outside them"), ids: &[252, 205, 206] },
    Privilege { key: "video", label: n!("Video chat"), about: n!("Video communications"), ids: &[235] },
    Privilege { key: "ugc", label: n!("See content other players made"), about: n!("User-created levels, worlds, skins and mods"), ids: &[247] },
    Privilege { key: "purchases", label: n!("Buy content"), about: n!("Purchases in games and add-ons"), ids: &[245, 214, 219] },
    Privilege { key: "friends", label: n!("Add friends"), about: n!("Sending and accepting friend requests"), ids: &[255, 197] },
    Privilege { key: "profiles", label: n!("See other players' profiles"), about: n!("Viewing other players' profiles and gamercards"), ids: &[249] },
    Privilege { key: "sharing", label: n!("Share and broadcast"), about: n!("Sharing clips and screenshots, social networks and broadcasting"), ids: &[211, 220, 190, 198, 199] },
];

impl Settings {
    /// WINE_UWP_XBL_DENY for the privileges switched off: None when everything is allowed.
    pub fn xbl_deny(&self) -> Option<String> {
        let ids: Vec<String> = PRIVILEGES.iter().filter(|p| self.denied.iter().any(|d| d == p.key))
            .flat_map(|p| p.ids.iter().map(|i| i.to_string())).collect();
        (!ids.is_empty()).then(|| ids.join(" "))
    }

    /// Whether others on the network see this player (in arcade mode: visitors, if its owner allows that).
    pub fn visible_to_players(&self) -> bool {
        if crate::arcade::is_on() { crate::arcade::Config::load().together } else { self.player_visible }
    }

    /// Whether other Pogues may offer games to this one (never in arcade mode: what is there comes from the owner's desk).
    pub fn takes_offers(&self) -> bool {
        self.network_visible && !crate::arcade::is_on()
    }

    /// The player's name for games and others, as chosen; empty: none was.
    pub fn player_name(&self) -> String {
        let set = util::clean_gamertag(&self.gamertag);
        crate::arcade::player_name(&set).unwrap_or(set)
    }

    /// The gamer picture file games get: the one chosen, else Pogue's logo (in Pogue's data folder, written again when
    /// the logo changes).
    pub fn gamerpic_file(&self) -> Option<PathBuf> {
        if let Some(p) = self.gamerpic.as_ref().filter(|p| p.is_file()) {
            return Some(p.clone());
        }
        let logo = paths::gui_data().join("gamerpic-pogue.png");
        let _ = std::fs::create_dir_all(paths::gui_data());
        util::write_if_changed(&logo, &crate::icon::png()).ok()?;
        Some(logo)
    }

    /// The Minecraft skin games get, when one is chosen and still there.
    pub fn skin_file(&self) -> Option<PathBuf> {
        self.mc_skin.clone().filter(|p| p.is_absolute() && p.is_file())
    }

    /// The variables Pogue gives every game, for Xbox Live and the location (its own settings file can still set them).
    pub fn xbox_env(&self) -> Vec<(&'static str, String)> {
        let mut v = Vec::new();
        if let Some(l) = &self.location {
            v.push(("WINE_UWP_LOCATION", l.env()));
        }
        let gamertag = self.player_name();
        if !gamertag.is_empty() {
            v.push(("WINE_UWP_GAMERTAG", gamertag));
        }
        // (the player's ID comes from the name, and saves that stay here from the ID: it is the owner's, whoever plays)
        if crate::arcade::is_on() {
            let own = util::clean_gamertag(&self.gamertag);
            if let Some(id) = Some(own).filter(|o| !o.is_empty()).or_else(util::account_name) {
                v.push(("WINE_UWP_ID_NAME", id));
            }
        }
        if let Some(p) = self.gamerpic_file() {
            v.push(("WINE_UWP_GAMERPIC", p.to_string_lossy().into_owned()));
        }
        if let Some(p) = self.skin_file() {
            v.push(("WINE_UWP_MC_SKIN", p.to_string_lossy().into_owned()));
            v.push(("WINE_UWP_MC_SKIN_MODEL", self.mc_skin_model.key().to_string()));
        }
        if let Some(d) = self.xbl_deny() {
            v.push(("WINE_UWP_XBL_DENY", d));
        }
        v
    }
}

/// Make a picture into the gamer picture: square (the middle of it), 424 pixels, PNG, in Pogue's settings folder.
pub fn import_gamerpic(src: &std::path::Path) -> Result<PathBuf, String> {
    let img = image::open(src).map_err(|e| t!("{file} isn't a picture Pogue can read: {e}", file = src.display(), e))?;
    let side = img.width().min(img.height());
    let sq = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side)
        .resize_exact(424, 424, image::imageops::FilterType::Lanczos3);
    let dest = paths::gui_config().join("gamerpic.png");
    let _ = std::fs::create_dir_all(paths::gui_config());
    let tmp = dest.with_extension("png.new");
    sq.save_with_format(&tmp, image::ImageFormat::Png).map_err(|e| t!("couldn't save the picture: {e}", e))?;
    std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            custom_runtime: None,
            auto_update_self: true,
            skipped_self_version: None,
            auto_update_runtime: true,
            update_prefixes_now: false,
            own_prefixes: false,
            ge_proton_by_default: false,
            view: ViewMode::Grid,
            sort: SortBy::Name,
            filter: GameFilter::All,
            filter_only: None,
            hidden: Vec::new(),
            show_hidden: false,
            install_launcher: true,
            register_file_types: true,
            wine_default: false,
            theme: Theme::System,
            grid_zoom: 1.0,
            backdrop_art: true,
            live_tiles: true,
            tile_web: true,
            reduce_motion: false,
            bring_in: Default::default(),
            last_selected: None,
            window_size: None,
            window_pos: None,
            window_ppp: None,
            maximized: false,
            fullscreen: false,
            minimize_while_playing: false,
            home_with_steam: false,
            fullscreen_games: true,
            auto_submit_reports: false,
            options_open: false,
            launchers_open: false,
            permissions_open: false,
            addons_open: true,
            dos_open: false,
            controls_open: false,
            players_open: false,
            sidebar_hidden: false,
            sources_on: Vec::new(),
            library_folders: Vec::new(),
            games_folder: None,
            games_folder_disk: None,
            games_folders_before: Vec::new(),
            watch_games_folder: true,
            gamertag: String::new(),
            gamerpic: None,
            mc_skin: None,
            mc_skin_model: Default::default(),
            console_resolutions: Default::default(),
            playstation_saves_power: false,
            playstation_circle: false,
            spread_instances: true,
            heavy_instances: false,
            lan_peers: String::new(),
            games_net: Default::default(),
            runners_net: Default::default(),
            net_anyway: Default::default(),
            denied: Vec::new(),
            prereleases: false,
            location: None,
            location_cleared: false,
            language: None,
            analytics: false,
            network_visible: true,
            network_name: String::new(),
            network_pass_on: true,
            player_visible: false,
            player_visible_asked: false,
            do_not_disturb: false,
            keep_running: true,
            keep_running_told: false,
            tray_icon: true,
            login_quiet: true,
            unread: false,
        }
    }
}

impl Settings {
    /// The folder new games go into.
    pub fn games_dir(&self) -> PathBuf {
        let chosen = self.games_folder.clone().filter(|d| d.is_absolute());
        #[cfg(feature = "dev")]
        let chosen = chosen.filter(|d| crate::dev::may_have_games(d));
        chosen.unwrap_or_else(paths::default_games_dir)
    }
    pub fn path() -> PathBuf {
        paths::gui_config().join("settings.json")
    }
    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }
    fn load_from(path: &std::path::Path) -> Self {
        match std::fs::read(path) {
            Ok(d) => Self::read(&d),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                eprintln!("pogue: {}: {e}", path.display());
                Settings { games_net: Net::None, unread: true, ..Default::default() }
            }
            // the first start: maximised, or fullscreen on a Steam Deck (or in gamescope); after that the window opens
            // as it was last closed (ui::window_state keeps both)
            Err(_) => {
                let couch = util::couch();
                Settings { maximized: !couch, fullscreen: couch, ..Default::default() }
            }
        }
    }
    /// Where it can't be read what games may reach, they reach nothing until somebody chooses again: they may have been limited.
    pub fn read(data: &[u8]) -> Settings {
        let mut s: Settings = util::json_settings(&Self::path(), data);
        let net = |k: &str, good: fn(serde_json::Value) -> bool| match serde_json::from_slice(data) {
            Ok(serde_json::Value::Object(mut all)) => all.remove(k).is_none_or(good),
            _ => false,
        };
        if !net("games_net", |v| serde_json::from_value::<Net>(v).is_ok()) || !net("runners_net", |v| serde_json::from_value::<BTreeMap<String, String>>(v).is_ok()) {
            s.games_net = Net::None;
        }
        s
    }
    pub fn save(&self) {
        self.save_to(&Self::path());
    }
    fn save_to(&self, path: &std::path::Path) {
        if self.unread {
            return;
        }
        if let Ok(data) = serde_json::to_vec_pretty(self) {
            let _ = util::write_atomic(path, &data);
        }
    }

    /// The choice made for the games on this runner, if there is one.
    pub fn runner_net(&self, on: On) -> Option<Net> {
        self.runners_net.get(on.key()).and_then(|k| Net::from_key(k))
    }
    pub fn set_runner_net(&mut self, on: On, net: Option<Net>) {
        match net {
            Some(n) => drop(self.runners_net.insert(on.key().into(), n.key().into())),
            None => drop(self.runners_net.remove(on.key())),
        }
    }
    /// What the games on it may reach without a choice of their own.
    pub fn net_on(&self, on: On) -> Net {
        self.runner_net(on).unwrap_or_else(|| on.usual(self.games_net))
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
    /// Every game's ID for pogue:// links ("minecraft"), by app id (links.rs).
    pub game_ids: BTreeMap<String, String>,
    /// The first setup (setup.rs: both prefixes made, every runtime and framework downloaded) went through.
    pub first_setup_done: bool,
    /// The wine-pogue version it last went through with: a new one may download more, so it runs again for it.
    pub first_setup_for: Option<String>,
    /// All of it came from another computer but the video encoder, which only its maker gives: got at a later start.
    pub encoder_later: bool,
    /// This computer began without anything, and hasn't looked yet what else others here have for it (net/source.rs).
    pub ask_for_the_rest: bool,
    /// The first start's tutorial was seen with "Don't show this again" ticked.
    pub tutorial_done: bool,
    /// Who sent a game that came with an invite, by app id.
    pub received_from: BTreeMap<String, String>,
    /// The file is there and couldn't be read: these are the defaults, never written over it.
    #[serde(skip)]
    pub unread: bool,
}

impl State {
    fn path() -> PathBuf {
        paths::gui_data().join("state.json")
    }
    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }
    fn load_from(path: &std::path::Path) -> Self {
        match std::fs::read(path) {
            Ok(d) => util::json_settings(path, &d),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                eprintln!("pogue: {}: {e}", path.display());
                State { unread: true, ..Default::default() }
            }
            Err(_) => State::default(),
        }
    }
    pub fn save(&self) {
        self.save_to(&Self::path());
    }
    fn save_to(&self, path: &std::path::Path) {
        if self.unread {
            return;
        }
        if let Ok(data) = serde_json::to_vec_pretty(self) {
            let _ = util::write_atomic(path, &data);
        }
    }
}

impl GameFilter {
    /// The filter menu's choices: the filter, its name, and what it shows.
    pub const CHOICES: [(GameFilter, &'static str, &'static str); 10] = [
        (GameFilter::All, n!("All"), n!("Every game in the library")),
        (GameFilter::Windows, "Windows", n!("Windows and DOS games, Store apps, and old Windows installations")),
        (GameFilter::Xbox, n!("Xbox"), n!("Original Xbox and Xbox 360 games set up in Pogue")),
        (GameFilter::PlayStation, "PlayStation", n!("Games for every PlayStation, set up in Pogue")),
        (GameFilter::Nintendo, "Nintendo", n!("Games for Nintendo's consoles, set up in Pogue")),
        (GameFilter::Sega, "Sega", n!("Games for Sega's consoles, set up in Pogue")),
        (GameFilter::Adventures, n!("Adventures and Flash"), n!("Classic adventures and Flash games set up in Pogue")),
        (GameFilter::Linux, "Linux", n!("Linux games set up in Pogue")),
        (GameFilter::Android, n!("Android"), n!("Android games set up in Pogue")),
        (GameFilter::External, n!("External"), n!("Other launchers' games: Steam, Lutris, Heroic and Bottles")),
    ];

    /// Does the library show this app with this filter?
    pub fn shows(self, a: &crate::apps::App) -> bool {
        self == GameFilter::All || self == GameFilter::of_app(a)
    }

    pub fn of_app(a: &crate::apps::App) -> GameFilter {
        a.other.as_deref().map_or(GameFilter::Windows, |g| GameFilter::of(Some(g.source), g.system))
    }

    /// The console a game was made for, for a filter that has several: its key, and its name.
    pub fn made_for(a: &crate::apps::App) -> Option<(&'static str, &'static str)> {
        let g = a.other.as_deref()?;
        let c = crate::consoles::Console::of(g.source)?;
        Some(g.system.map_or((g.source.key(), c.name()), |s| (s.key(), s.name())))
    }

    /// The one choice besides All that shows this game (None: a Store app).
    fn of(source: Option<crate::others::Source>, system: Option<crate::consoles::System>) -> GameFilter {
        use crate::{consoles::System, others::Source};
        let Some(source) = source else { return GameFilter::Windows };
        match source {
            Source::Windows => GameFilter::Windows,
            Source::Android => GameFilter::Android,
            Source::Xbox | Source::Xbox360 => GameFilter::Xbox,
            Source::Psx | Source::Ps2 | Source::Ps3 | Source::Psp => GameFilter::PlayStation,
            Source::Cartridge if matches!(system, Some(System::MasterSystem | System::MegaDrive)) => GameFilter::Sega,
            Source::Nintendo | Source::Nds | Source::Cartridge => GameFilter::Nintendo,
            Source::Dreamcast => GameFilter::Sega,
            Source::Adventure | Source::Flash => GameFilter::Adventures,
            Source::Linux => GameFilter::Linux,
            Source::Steam | Source::Lutris | Source::Heroic | Source::Bottles => GameFilter::External,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::others::Source;

    #[test]
    fn what_cant_be_read_is_not_written_over() {
        let d = std::env::temp_dir().join(format!("pogue-unread-{}", std::process::id()));
        // (a folder in the file's place can't be read as a file)
        std::fs::create_dir_all(d.join("there")).unwrap();
        let (there, out) = (d.join("there"), d.join("out.json"));
        let s = Settings::load_from(&there);
        assert!(s.unread && s.games_net == Net::None);
        s.clone().save_to(&out);
        State::load_from(&there).save_to(&out);
        assert!(!out.exists());
        // none yet is another matter
        let state = State::load_from(&out);
        assert!(!state.unread);
        state.save_to(&out);
        assert!(out.is_file() && !State::load_from(&out).unread);
        let _ = std::fs::remove_file(&out);
        let s = Settings::load_from(&out);
        assert!(!s.unread);
        s.save_to(&out);
        assert!(out.is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn filters_from_before_are_kept() {
        for (was, now) in [("All", GameFilter::All), ("Uwp", GameFilter::Windows), ("Win32", GameFilter::Windows), ("Bit16", GameFilter::Windows), ("Modern", GameFilter::Windows),
                           ("Retro", GameFilter::Windows), ("Android", GameFilter::Android), ("Xbox", GameFilter::Xbox), ("Xbox360", GameFilter::Xbox), ("Psx", GameFilter::PlayStation),
                           ("Ps2", GameFilter::PlayStation), ("Ps3", GameFilter::PlayStation), ("External", GameFilter::External)] {
            let s: Settings = serde_json::from_str(&format!(r#"{{"filter": "{was}"}}"#)).unwrap();
            assert_eq!(s.filter, now, "{was}");
        }
    }

    #[test]
    fn each_game_has_its_filter() {
        let of = |source| GameFilter::of(Some(source), None);
        assert_eq!((GameFilter::of(None, None), of(Source::Windows)), (GameFilter::Windows, GameFilter::Windows));
        assert_eq!((of(Source::Xbox), of(Source::Xbox360)), (GameFilter::Xbox, GameFilter::Xbox));
        for s in [Source::Psx, Source::Ps2, Source::Ps3, Source::Psp] {
            assert_eq!(of(s), GameFilter::PlayStation);
        }
        assert_eq!(of(Source::Android), GameFilter::Android);
        for s in crate::consoles::System::ALL {
            let f = GameFilter::of(Some(s.console().source()), Some(s));
            assert!(f != GameFilter::All && f != GameFilter::External && GameFilter::CHOICES.iter().any(|c| c.0 == f), "{s:?}");
        }
        let cartridge = |s| GameFilter::of(Some(Source::Cartridge), Some(s));
        assert_eq!((cartridge(crate::consoles::System::Nes), cartridge(crate::consoles::System::MegaDrive)), (GameFilter::Nintendo, GameFilter::Sega));
        assert_eq!((of(Source::Steam), of(Source::Lutris)), (GameFilter::External, GameFilter::External));
    }
}
