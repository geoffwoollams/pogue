//! The apps wine-pogue has set up (uwp.rs reads them: the list wine-pogue's player scripts, gone since pogue15, kept the same way), and their per-user settings
//! files.
use crate::runtime::{RunnerKind, Runtime};
use crate::netlimit::{self, Net};
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Version {
    pub slot: String,
    pub source: PathBuf,
    pub version: Option<String>,
    pub active: bool,
    pub data_dir: PathBuf,
    pub available: bool,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct App {
    pub name: String,
    pub version: Option<String>,
    pub display_name: Option<String>,
    pub publisher: Option<String>,
    pub description: Option<String>,
    pub background_color: Option<String>,
    pub executable: Option<String>,
    /// What the package is: the Windows it was made for and its code ("Windows 8.1, .NET (IL-only)"), from wine-pogue's
    /// uwptool.py (none from wine-pogue 12.0-rc1-pogue14 and older).
    pub kind: Option<String>,
    pub family: Option<String>,
    pub icon: Option<PathBuf>,
    pub square_image: Option<PathBuf>,
    /// A 2:3 cover (the known games list's): Steam's library grid picture, for a game added to Steam.
    pub cover: Option<PathBuf>,
    pub wide_image: Option<PathBuf>,
    pub splash_image: Option<PathBuf>,
    pub splash_color: Option<String>,
    pub dependencies: Vec<String>,
    pub prefix: PathBuf,
    pub own_prefix: bool,
    pub source: Option<PathBuf>,
    pub slot: Option<String>,
    pub app_dir: PathBuf,
    pub data_dir: PathBuf,
    pub launcher: Option<PathBuf>,
    pub settings_file: PathBuf,
    pub versions: Vec<Version>,
    /// For a version kept ready beside the first: its own wine-pogue data folder (UWP_DATA_DIR), with its own prefix.
    pub home: Option<PathBuf>,
    /// Set when the app's folder or manifest can't be read (its package folder was moved or deleted).
    pub error: Option<String>,
    /// Not a UWP app: a game from another launcher, or a Windows game Pogue set up itself (others.rs).
    pub other: Option<Box<crate::others::Game>>,
    /// Its entry in Pogue's list of known games (knownapps.rs), for its notes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub known: Option<String>,
}

impl App {
    pub fn title(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.name)
    }
    /// Play records and running markers are kept per version slot.
    pub fn play_key(&self) -> String {
        match &self.slot {
            Some(s) => format!("{}@{}", self.name, s),
            None => self.name.clone(),
        }
    }
    /// What tells this entry from the other versions of the same package: the package name, and the slot when it has one.
    pub fn id(&self) -> String {
        self.play_key()
    }
    /// Whether `id` is this one's.
    pub fn is(&self, id: &str) -> bool {
        match &self.slot {
            Some(s) => id.strip_prefix(self.name.as_str()).and_then(|r| r.strip_prefix('@')) == Some(s),
            None => self.name == id,
        }
    }
    pub fn broken(&self) -> bool {
        self.error.is_some()
    }
    /// A UWP app set up with wine-pogue (not a game from another launcher, nor a plain Windows game).
    pub fn is_uwp(&self) -> bool {
        self.other.is_none()
    }
    /// Where the game came from, when it isn't a UWP app.
    pub fn other_source(&self) -> Option<crate::others::Source> {
        self.other.as_ref().map(|g| g.source)
    }
    /// The prefix the package folder sits inside of (a Lutris install: ~/Games/<game>/drive_c/..., or an ISO install: <games>/<game>/drive_c/...), if any.
    pub fn source_prefix(&self) -> Option<PathBuf> {
        if self.other.is_some() {
            return None;
        }
        let src = self.source.as_ref()?;
        let mut p = src.as_path();
        while let Some(parent) = p.parent() {
            if p.file_name().map(|n| n == "drive_c").unwrap_or(false) {
                return Some(parent.to_path_buf());
            }
            p = parent;
        }
        None
    }
    /// The log name prefix of this app (version): run-<package>[@<slot>]-<time>.log.
    pub fn log_stem(&self) -> String {
        format!("run-{}-", self.play_key())
    }
    pub fn background(&self) -> Option<[u8; 3]> {
        parse_color(self.background_color.as_deref()?)
    }
}

pub fn parse_color(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// The data folders of the versions kept ready beside the first one.
pub fn version_homes() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for pkg in std::fs::read_dir(paths::versions_home()).into_iter().flatten().flatten() {
        for slot in std::fs::read_dir(pkg.path()).into_iter().flatten().flatten() {
            if slot.path().join("apps").is_dir() {
                out.push(slot.path());
            }
        }
    }
    out.sort();
    out
}

/// The library as it was last read (the UWP apps and the other launchers' games), shown at once when Pogue starts while
/// both are read again in the background: no entry pops in a moment after the rest.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Cached {
    pub uwp: Vec<App>,
    pub others: Vec<App>,
}

fn cache_file() -> PathBuf {
    paths::gui_cache().join("library.json")
}

impl Cached {
    pub fn load() -> Cached {
        std::fs::read(cache_file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }
    pub fn save(uwp: &[App], others: &[App]) {
        #[derive(Serialize)]
        struct Out<'a> {
            uwp: &'a [App],
            others: &'a [App],
        }
        if let Ok(data) = serde_json::to_vec(&Out { uwp, others }) {
            let _ = std::fs::create_dir_all(paths::gui_cache());
            let _ = util::write_atomic(&cache_file(), &data);
        }
    }
}

/// Two lists hold the same entries, field for field.
pub fn same(a: &[App], b: &[App]) -> bool {
    a == b
}

/// Framework packages an app may declare that it starts without, and that Pogue never asks for: the Store's services
/// (Microsoft.Services.Store.Engagement: feedback and notifications), which Wine has no Store to back.
pub const UNNEEDED_FRAMEWORKS: &[&str] = &["Microsoft.Services.Store.Engagement"];

pub fn framework_needed(name: &str) -> bool {
    !UNNEEDED_FRAMEWORKS.iter().any(|n| n.eq_ignore_ascii_case(name))
}

pub fn load(rt: &Runtime) -> Result<Vec<App>, String> {
    let mut apps = load_from(rt, None)?;
    for home in version_homes() {
        if let Ok(more) = load_from(rt, Some(&home)) {
            apps.extend(more.into_iter().map(|mut a| { a.home = Some(home.clone()); a }));
        }
    }
    crate::gameicon::fill_apps(&mut apps);
    apps.sort_by_key(|a| (a.title().to_lowercase(), a.version.clone().unwrap_or_default()));
    Ok(apps)
}

fn load_from(rt: &Runtime, home: Option<&Path>) -> Result<Vec<App>, String> {
    crate::uwp::list_json(rt, &crate::uwp::Data::of(home))
}

/// The newest log of an app (version), and its crash backtrace if it has one.
pub fn latest_log(logs: &Path, app: &App) -> Option<(PathBuf, Option<PathBuf>)> {
    let stem = app.log_stem();
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in std::fs::read_dir(logs).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with(&stem) || !name.ends_with(".log") {
            continue;
        }
        // "run-<pkg>-<digits>" only: run-Foo- must not match run-Foo-Bar-...
        if !name[stem.len()..].starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let t = entry.metadata().and_then(|m| m.modified()).ok()?;
        if best.as_ref().map(|(bt, _)| t > *bt).unwrap_or(true) {
            best = Some((t, entry.path()));
        }
    }
    let (_, log) = best?;
    let crash = log.with_extension("crash.txt");
    let crash = crash.exists().then_some(crash);
    Some((log, crash))
}

/// The mouse pointer over a game's windows (WINE_POINTER, wine-pogue's winex11): shown, hidden until the mouse moves
/// (and again once it rests a few seconds: out of the way of a controller), or never shown.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Pointer {
    Shown,
    #[default]
    Idle,
    Hidden,
}

impl Pointer {
    pub const ALL: [Pointer; 3] = [Pointer::Idle, Pointer::Shown, Pointer::Hidden];

    /// WINE_POINTER's value, and how the list writes it.
    pub fn key(self) -> &'static str {
        match self {
            Pointer::Shown => "shown",
            Pointer::Idle => "idle",
            Pointer::Hidden => "hidden",
        }
    }

    pub fn from_key(k: &str) -> Option<Pointer> {
        Pointer::ALL.into_iter().find(|p| p.key() == k)
    }

    pub fn label(self) -> &'static str {
        match self {
            Pointer::Shown => t!("Shown"),
            Pointer::Idle => t!("Hidden until the mouse moves"),
            Pointer::Hidden => t!("Always hidden"),
        }
    }
}

/// Where a regular Windows program has wine-pogue's title bar (WINE_OVERLAY_BAR): on its windows, over it when it is full
/// screen (at the top edge), both or neither.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TitleBar {
    #[default]
    Everywhere,
    Window,
    Fullscreen,
    Off,
}

impl TitleBar {
    pub const ALL: [TitleBar; 4] = [TitleBar::Everywhere, TitleBar::Window, TitleBar::Fullscreen, TitleBar::Off];

    /// WINE_OVERLAY_BAR's value. None: wine-pogue's own way.
    pub fn var(self) -> Option<&'static str> {
        match self {
            TitleBar::Everywhere => None,
            TitleBar::Window => Some("window"),
            TitleBar::Fullscreen => Some("fullscreen"),
            TitleBar::Off => Some("0"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TitleBar::Everywhere => t!("Everywhere"),
            TitleBar::Window => t!("Only in windows"),
            TitleBar::Fullscreen => t!("Only over full screen games"),
            TitleBar::Off => t!("Off"),
        }
    }
}

/// Settings for one app (version), kept in its wine-pogue settings file (read before every start, from the library,
/// launchers and Steam alike).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppOptions {
    pub windowed: bool,
    pub mangohud: bool,
    pub gamemode: bool,
    pub dxvk_hud: bool,
    /// Tell the app there's no internet connection (WINE_UWP_OFFLINE): it can still connect.
    pub offline: bool,
    /// What it may reach, chosen for this game (WINE_UWP_BLOCK_NET=1 for no network, and WINE_UWP_NET=lan or remote).
    pub net: Option<Net>,
    /// Ad servers don't resolve, so the app's ads don't load (WINE_UWP_BLOCK_ADS).
    pub block_ads: bool,
    /// Phone mode (WINE_UWP_PHONE): a portrait phone-sized window with Windows 10 Mobile's status bar, and the app told
    /// it runs on a phone. None: wine-pogue decides (on for Windows Phone 8.1 and Windows 10 Mobile apps: phone_default).
    pub phone: Option<bool>,
    /// Whether wine-pogue turns phone mode on for the app by itself (its kind): the UI shows it when `phone` is None.
    pub phone_default: bool,
    /// What wine-pogue's defaults for the app set for these two: the file only records a choice that differs.
    pub offline_default: bool,
    pub block_net_default: bool,
    /// Other variables, one NAME=value per line.
    pub extra: String,
    /// Extra free add-ons (DLC), one `StoreId:InAppOfferToken:Kind` per line. Added to the ones apps/<package>.defaults lists.
    pub dlc: String,
    /// The free add-ons from the Store's catalogue the player turned off, by Store ID (the others are on: dlc.rs).
    pub dlc_off: Vec<String>,
    /// The runner type chosen for this game in an older Pogue (UWP_RUNNER): kept as it is, and used only until the one
    /// runner is installed (runtime.rs).
    pub runner: Option<RunnerKind>,
    /// The program started instead of the one the manifest names (UWP_EXE): a path inside the package, as Windows
    /// writes it (`Bin\\Game.exe`).
    pub exe: Option<String>,
    /// The mouse pointer over its windows (WINE_POINTER): play.rs gives every app the default, the file only a change.
    pub pointer: Pointer,
}

/// What the settings file's WINE_APP_STORE_PACKAGES starts with, so it adds to the repository's list rather than replacing it.
const DLC_APPEND: &str = "${WINE_APP_STORE_PACKAGES:+$WINE_APP_STORE_PACKAGES;}";

const WINDOWED_LINE: &str = "[ \"${UWP_GUI_FULLSCREEN:-}\" = 1 ] || export WINE_CORE_WINDOWED=1";

const HEADER: &str = "# Written by Pogue, which reads it (with bash) before the game starts.";

impl AppOptions {
    #[cfg(test)]
    pub fn load(file: &Path) -> Self {
        Self::load_with_defaults(file, false, false)
    }

    /// The options in an app's settings file, with offline and network blocking as wine-pogue's defaults for the app set
    /// them when the file doesn't say.
    pub fn load_with_defaults(file: &Path, offline_default: bool, block_net_default: bool) -> Self {
        let mut o = AppOptions { offline: offline_default, offline_default, block_net_default, ..Default::default() };
        let Ok(text) = std::fs::read_to_string(file) else { return o };
        let mut extra = Vec::new();
        let (mut block, mut net) = (None, None);
        for line in text.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            if l == WINDOWED_LINE {
                o.windowed = true;
                continue;
            }
            let Some((k, v)) = l.strip_prefix("export ").unwrap_or(l).split_once('=') else { continue };
            let v = unquote(v);
            match k {
                "WINE_CORE_WINDOWED" => o.windowed = v == "1",
                "DXVK_HUD" if v == "fps" => o.dxvk_hud = true,
                "WINE_UWP_OFFLINE" => o.offline = !v.is_empty() && v != "0",
                "WINE_UWP_PHONE" if v == "1" || v == "0" => o.phone = Some(v == "1"),
                netlimit::WINE_BLOCK_NET => block = Some(!v.is_empty() && v != "0"),
                netlimit::WINE_NET => net = Net::from_key(&v),
                // a list of more ad servers stays among the other variables
                "WINE_UWP_BLOCK_ADS" if v == "1" || v == "0" => o.block_ads = v == "1",
                "UWP_RUNNER" => o.runner = RunnerKind::from_key(&v),
                "UWP_EXE" => o.exe = Some(v).filter(|v| !v.trim().is_empty() && in_package(v.trim())),
                "WINE_POINTER" if Pointer::from_key(&v).is_some() => o.pointer = Pointer::from_key(&v).unwrap_or_default(),
                "UWP_DLC_OFF" => o.dlc_off = v.split(';').map(str::trim).filter(|e| !e.is_empty()).map(String::from).collect(),
                "WINE_APP_STORE_PACKAGES" => {
                    let list = v.strip_prefix(DLC_APPEND).unwrap_or(&v);
                    o.dlc = list.split(';').map(str::trim).filter(|e| !e.is_empty()).collect::<Vec<_>>().join("\n");
                }
                "UWP_WRAPPER" => {
                    for w in v.split_whitespace() {
                        match w {
                            "mangohud" => o.mangohud = true,
                            "gamemoderun" => o.gamemode = true,
                            _ => {}
                        }
                    }
                }
                _ => extra.push(format!("{k}={v}")),
            }
        }
        o.extra = extra.join("\n");
        // ("remote" is beside a block, for the older Pogue that doesn't know it)
        // (not blocked, with nothing else said, is what an older Pogue wrote where wine-pogue blocks it by default)
        o.net = if net == Some(Net::Remote) { net } else if block == Some(true) { Some(Net::None) } else { net.or(block.map(|_| Net::Internet)) };
        o
    }

    /// Whether the game has no network at all, by itself or by wine-pogue's defaults for it.
    pub fn block_net(&self) -> bool {
        self.net.map_or(self.block_net_default, |n| n == Net::None)
    }
    pub fn set_block_net(&mut self, on: bool) {
        if on != self.block_net() {
            self.net = if on == self.block_net_default { None } else if on { Some(Net::None) } else { Some(Net::Internet) };
        }
    }
    /// What wine-pogue's defaults say about it.
    pub fn net_suggested(&self) -> Option<Net> {
        self.block_net_default.then_some(Net::None)
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let mut out = vec![HEADER.to_string()];
        if self.windowed {
            // in a window, unless Pogue starts it fullscreen (its window is fullscreen: play.rs)
            out.push(WINDOWED_LINE.into());
        }
        if self.dxvk_hud {
            out.push("export DXVK_HUD=fps".into());
        }
        if let Some(r) = self.runner {
            // read by Pogue, not Wine: not exported
            out.push(format!("UWP_RUNNER={}", r.key()));
        }
        if let Some(e) = self.exe.as_ref().filter(|e| !e.trim().is_empty()) {
            // read by Pogue too
            out.push(format!("UWP_EXE={}", util::shell_quote(e.trim())));
        }
        let off: Vec<&str> = self.dlc_off.iter().map(|e| e.trim()).filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric())).collect();
        if !off.is_empty() {
            // read by Pogue: the free add-ons turned off
            out.push(format!("UWP_DLC_OFF={}", util::shell_quote(&off.join(";"))));
        }
        if self.offline != self.offline_default {
            out.push(format!("export WINE_UWP_OFFLINE={}", if self.offline { 1 } else { 0 }));
        }
        if let Some(n) = self.net {
            out.push(format!("export {}={}", netlimit::WINE_BLOCK_NET, if matches!(n, Net::None | Net::Remote) { 1 } else { 0 }));
            if n != Net::None {
                out.push(format!("export {}={}", netlimit::WINE_NET, n.key()));
            }
        }
        if self.block_ads {
            out.push("export WINE_UWP_BLOCK_ADS=1".into());
        }
        if let Some(p) = self.phone {
            out.push(format!("export WINE_UWP_PHONE={}", if p { 1 } else { 0 }));
        }
        if self.pointer != Pointer::default() {
            out.push(format!("export WINE_POINTER={}", self.pointer.key()));
        }
        let dlc: Vec<String> = self.dlc.split(|c| c == '\n' || c == ';')
            .map(|e| e.chars().filter(|c| !matches!(c, '"' | '$' | '`' | '\\')).collect::<String>().trim().to_string())
            .filter(|e| !e.is_empty())
            .collect();
        if !dlc.is_empty() {
            out.push(format!("export WINE_APP_STORE_PACKAGES=\"{DLC_APPEND}{}\"", dlc.join(";")));
        }
        let mut wrap = Vec::new();
        if self.mangohud {
            wrap.push("mangohud");
        }
        if self.gamemode {
            wrap.push("gamemoderun");
        }
        if !wrap.is_empty() {
            out.push(format!("export UWP_WRAPPER={}", util::shell_quote(&wrap.join(" "))));
        }
        for line in self.extra.lines() {
            let Some((k, v)) = line.trim().split_once('=') else { continue };
            let k = k.trim().trim_start_matches("export ").trim();
            if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                out.push(format!("export {k}={}", util::shell_quote(v.trim())));
            }
        }
        if out.len() == 1 {
            // nothing set: no file, so wine-pogue's defaults for the app apply alone
            return match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        out.push(String::new());
        util::write_atomic(file, out.join("\n").as_bytes())
    }
}

/// A path that stays inside its package: relative (no drive either), and without `..`.
fn in_package(path: &str) -> bool {
    !path.starts_with(['\\', '/']) && path.as_bytes().get(1) != Some(&b':') && path.split(['\\', '/']).all(|p| p != "..")
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        return v[1..v.len() - 1].replace("'\\''", "'");
    }
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        return v[1..v.len() - 1].to_string();
    }
    v.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_chosen_stays_in_the_package() {
        let f = std::env::temp_dir().join(format!("pogue-exe-{}", std::process::id()));
        let exe = |v: &str| {
            std::fs::write(&f, format!("UWP_EXE={}\n", util::shell_quote(v))).unwrap();
            AppOptions::load(&f).exe
        };
        for good in ["Game.exe", "Bin\\Game.exe", "bin/My..Game.exe"] {
            assert_eq!(exe(good).as_deref(), Some(good));
        }
        for bad in ["..\\x.exe", "Bin/../../x.exe", "/usr/bin/x", "\\x.exe", "C:\\x.exe", " ../x"] {
            assert_eq!(exe(bad), None, "{bad}");
        }
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn cached_library_keeps_every_field() {
        let game = crate::others::Game {
            id: "steam:13210".into(), source: crate::others::Source::Steam, title: "Unreal".into(), icon: Some("/i.png".into()),
            cover: None, wide: None, dir: Some("/g".into()), prefix: None, launch: vec!["steam".into()], uninstall: None, system: Some(crate::consoles::System::Wii),
            open_launcher: None,
            matcher: crate::procs::Matcher { env: vec![("SteamAppId".into(), "13210".into())], ..Default::default() },
            kind: None, known: None, version: None, extras: Vec::new(),
        };
        let other = crate::others::to_app(&game);
        let uwp = App { name: "A.B".into(), slot: Some("2".into()), home: Some("/v/A.B/2".into()), dependencies: vec!["X".into()], ..Default::default() };
        let json = serde_json::to_vec(&serde_json::json!({ "uwp": [&uwp], "others": [&other] })).unwrap();
        let back: Cached = serde_json::from_slice(&json).unwrap();
        assert!(same(&back.uwp, &[uwp]) && same(&back.others, &[other]));
        assert_eq!(back.others[0].other.as_deref(), Some(&game));
        assert_eq!(back.uwp[0].home.as_deref(), Some(Path::new("/v/A.B/2")));
        assert!(!framework_needed("Microsoft.Services.Store.Engagement") && framework_needed("Microsoft.VCLibs.140.00"));
    }

    #[test]
    fn options_round_trip() {
        let dir = std::env::temp_dir().join(format!("uwp-opt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.env");
        let o = AppOptions { windowed: true, mangohud: true, gamemode: true, dxvk_hud: false, offline: true, net: Some(Net::Lan),
                             block_ads: true, extra: "FOO=bar baz\nQUOTE=it's".into(),
                             dlc: "9ABC:Token One:Durable\n9DEF:Coins:Consumable".into(), runner: Some(RunnerKind::Gecko),
                             exe: Some("Bin\\Game Launcher.exe".into()), dlc_off: vec!["9FREE".into(), "9COIN".into()],
                             phone: Some(true), pointer: Pointer::Hidden, ..Default::default() };
        o.save(&f).unwrap();
        assert_eq!(AppOptions::load(&f), o);
        assert!(std::fs::read_to_string(&f).unwrap().contains("export WINE_POINTER=hidden"));
        // the default pointer (hidden until the mouse moves) isn't written: play.rs gives it to every app
        AppOptions { pointer: Pointer::Idle, ..Default::default() }.save(&f).unwrap();
        assert!(!f.exists());
        AppOptions::default().save(&f).unwrap();
        assert!(!f.exists());
        // the app's conf blocks the network: turning it off is recorded, leaving it on isn't
        let off = AppOptions { net: Some(Net::Internet), block_net_default: true, offline_default: true, ..Default::default() };
        off.save(&f).unwrap();
        assert!(std::fs::read_to_string(&f).unwrap().contains("WINE_UWP_BLOCK_NET=0"));
        assert_eq!(AppOptions::load_with_defaults(&f, true, true), off);
        AppOptions { net: None, offline: true, ..off }.save(&f).unwrap();
        assert!(!f.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn network_levels() {
        let dir = tempfile_dir("net");
        let f = dir.join("x.env");
        let read = |text: &str, blocked: bool| {
            std::fs::write(&f, text).unwrap();
            AppOptions::load_with_defaults(&f, false, blocked)
        };
        // as an older Pogue left them
        assert_eq!(read("export WINE_UWP_BLOCK_NET=1\n", false).net, Some(Net::None));
        assert_eq!(read("export WINE_UWP_BLOCK_NET=0\n", true).net, Some(Net::Internet));
        let o = read("export WINE_CORE_WINDOWED=1\n", true);
        assert!(o.net.is_none() && o.block_net() && o.net_suggested() == Some(Net::None));
        // an older Pogue keeps the line it doesn't know, whatever it does with its own
        assert_eq!(read("export WINE_UWP_NET='lan'\n", false).net, Some(Net::Lan));
        assert_eq!(read("export WINE_UWP_NET='internet'\n", false).net, Some(Net::Internet));
        assert_eq!(read("export WINE_UWP_BLOCK_NET=1\nexport WINE_UWP_NET='lan'\n", false).net, Some(Net::None));
        for block in ["", "export WINE_UWP_BLOCK_NET=1\n", "export WINE_UWP_BLOCK_NET=0\n"] {
            assert_eq!(read(&format!("{block}export WINE_UWP_NET='remote'\n"), false).net, Some(Net::Remote));
        }
        for blocked in [false, true] {
            for net in std::iter::once(None).chain(Net::ALL.map(Some)) {
                let o = AppOptions { net, block_net_default: blocked, ..Default::default() };
                let _ = std::fs::remove_file(&f);
                o.save(&f).unwrap();
                assert_eq!(AppOptions::load_with_defaults(&f, false, blocked), o);
            }
        }
        // what the list of known games says is only about none
        let mut o = AppOptions { net: Some(Net::Lan), ..Default::default() };
        o.set_block_net(false);
        assert_eq!(o.net, Some(Net::Lan));
        o.set_block_net(true);
        assert_eq!(o.net, Some(Net::None));
        o.set_block_net(false);
        assert_eq!(o.net, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn tempfile_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("uwp-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn source_prefix() {
        let a = App { source: Some("/home/u/Games/halo-wars-2/drive_c/Games/Halo Wars 2".into()), ..Default::default() };
        assert_eq!(a.source_prefix(), Some(PathBuf::from("/home/u/Games/halo-wars-2")));
        let b = App { source: Some("/home/u/Games/UWP/x".into()), ..Default::default() };
        assert_eq!(b.source_prefix(), None);
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#102030"), Some([0x10, 0x20, 0x30]));
        assert_eq!(parse_color("transparent"), None);
    }
}
