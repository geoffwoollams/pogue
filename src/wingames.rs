//! Regular Windows games and apps (not UWP): set up from an installer (.exe or .msi), an install disc, a folder they
//! are installed in, or the game's program itself (Windows 3.x and DOS ones too: Wine runs those with winevdm, the DOS
//! ones in DOSBox), each in a Wine prefix of its own, and run with wine-pogue's Wine
//! (with its DXVK and vkd3d-proton for Direct3D 10 to 12), or with plain Wine, GE-Proton (runners.rs) or umu-run when chosen.
//!
//! Each one is a file in ~/.local/share/pogue/windows/<id>.json, its icon (taken from its program) beside it.
use crate::jobs::{Ctx, UiEvent};
use crate::runners::{self, prefix::Home, Family};
use crate::runtime::Runtime;
use crate::netlimit::{self, Net, On};
use crate::{controllers, lnk, paths, play, procs, util};
use serde::{Deserialize, Serialize};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Runner {
    /// None chosen: what stands for that is up to runners.rs.
    #[default]
    Default,
    /// wine-pogue's own Wine build, with DXVK and vkd3d-proton put in the prefix ("WineUwp" in games saved before 0.5).
    WinePogue,
    /// umu-run: Proton, as Steam runs Windows games (it sets the prefix up itself, and downloads Proton the first time).
    Umu,
    /// One that Pogue downloads for whoever wants it, whichever version of it is here.
    Other(Family),
}

/// What a game's file calls wine-pogue where it was chosen (`runner_family`) or begun on (`began_on`).
pub const OURS: &str = "wine-pogue";

/// A game's file names a family beside `runner`, which is wine-pogue then: a Pogue that doesn't know families reads it too,
/// and plays the game on that. Without a family nothing was chosen.
mod saved_runner {
    use super::{Family, Runner, OURS};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize, Default)]
    enum Known {
        #[default]
        #[serde(alias = "WineUwp")]
        WinePogue,
        Umu,
    }
    #[derive(Serialize, Deserialize)]
    struct Saved {
        #[serde(default)]
        runner: Known,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        runner_family: Option<String>,
    }

    pub fn serialize<S: Serializer>(r: &Runner, s: S) -> Result<S::Ok, S::Error> {
        Saved { runner: if *r == Runner::Umu { Known::Umu } else { Known::WinePogue },
                runner_family: match r {
                    Runner::WinePogue => Some(OURS.into()),
                    _ => r.family().map(|f| f.key().into()),
                } }.serialize(s)
    }
    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<Runner, D::Error> {
        let s = Saved::deserialize(d)?;
        let family = s.runner_family.as_deref();
        Ok(match (family.and_then(Family::from_key), s.runner) {
            (Some(f), _) => Runner::Other(f),
            (None, Known::Umu) => Runner::Umu,
            (None, Known::WinePogue) if family == Some(OURS) => Runner::WinePogue,
            (None, Known::WinePogue) => Runner::Default,
        })
    }
}

impl Runner {
    pub fn family(self) -> Option<Family> {
        match self {
            Runner::Other(f) => Some(f),
            _ => None,
        }
    }
    /// The game's prefix is wine-pogue's: all but Umu's, which is Proton's own.
    pub fn on_ours(self) -> bool {
        self != Runner::Umu
    }
    pub fn label(self) -> &'static str {
        match self {
            Runner::WinePogue | Runner::Default => t!("wine-pogue's Wine"),
            Runner::Other(f) => f.name(),
            Runner::Umu => "Proton (umu-run)",
        }
    }
}

/// What kind of game it is, shown in the library ("Windows 3.x game"): found from its program's headers when it's
/// added (or first loaded, for games added before), and saved with it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameKind {
    Windows,
    Win3x,
    Dos,
    /// A whole Windows installation, booted in DOSBox-X (guestos.rs): its settings are `WinGame::os`.
    Os(crate::guestos::OsVersion),
}

impl GameKind {
    pub fn label(self) -> &'static str {
        match self {
            GameKind::Windows => n!("Windows game"),
            GameKind::Win3x => n!("Windows 3.x game"),
            GameKind::Dos => n!("DOS game"),
            GameKind::Os(v) => v.label(),
        }
    }
    /// From a program's headers.
    pub fn of(exe: &Path) -> GameKind {
        match crate::peicon::kind(exe) {
            crate::peicon::ExeKind::Win16 => GameKind::Win3x,
            crate::peicon::ExeKind::Dos => GameKind::Dos,
            _ => GameKind::Windows,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct WinGame {
    pub id: String,
    pub title: String,
    /// The program to run (a Linux path).
    pub exe: PathBuf,
    /// Its arguments, as one line (split like a shell would, without expansion).
    pub args: String,
    /// The folder it starts in: the program's own unless a shortcut said otherwise.
    pub workdir: Option<PathBuf>,
    pub prefix: PathBuf,
    /// Pogue made the prefix: removing the game may offer to delete it.
    pub created_prefix: bool,
    #[serde(flatten, with = "saved_runner")]
    pub runner: Runner,
    /// The runner it began on without one chosen for it (a family's key, or OURS): it stays there, whatever the default is later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub began_on: Option<String>,
    pub mangohud: bool,
    pub gamemode: bool,
    pub dxvk_hud: bool,
    /// Other environment variables, NAME=value, one per line.
    pub env: String,
    /// What it may reach, where it isn't as in Settings.
    #[serde(flatten, with = "crate::netlimit::saved")]
    pub net: Option<Net>,
    /// Windows, Windows 3.x or DOS: none until it's found from the program (when saved, or loaded).
    pub kind: Option<GameKind>,
    /// How DOSBox runs it (DOS games only).
    pub dos: DosSettings,
    /// Its controller layout's changes from wine-pogue's (DOS and Windows 3.x games): input -> action, given to
    /// winevdm as WINE_PAD_MAP.
    pub controls: std::collections::BTreeMap<String, String>,
    /// Its CD as an image (DOS and Windows 3.x games): a .cue or .iso, or several for its discs; empty to look for
    /// them in its folder (cd_images). Given to wine-pogue as WINE_CD_IMAGE: DOSBox mounts it as D:, and Windows 3.x
    /// games play its CD music.
    pub cd_image: String,
    /// Windows 3.x games: keep the window at the game's original size and scale it up as a whole when it's enlarged or
    /// full screen, rather than letting the game maximise its window and draw in its top left corner (WINE_WIN16_SCALE).
    /// None for wine-pogue's choice, on for the games in KEEP_SIZE_GAMES.
    pub keep_size: Option<bool>,
    /// Windows 3.x games: how many screen pixels each of a resizable game's pixels takes in full screen (Scale, 0.25 to
    /// 5 in steps of 0.25; WINE_WIN16_ZOOM). None for Auto (1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f32>,
    /// Windows 3.x games: start in a window rather than full screen (WINE_WIN16_FULLSCREEN not set). DOS games have
    /// theirs in `dos`.
    pub windowed: bool,
    /// The mouse pointer over its windows (WINE_POINTER; not for DOS games, which DOSBox draws).
    pub pointer: crate::apps::Pointer,
    /// Windows games: where they have wine-pogue's title bar (WINE_OVERLAY_BAR). The other kinds have one of their own.
    pub title_bar: crate::apps::TitleBar,
    /// Windows games: the Windows version it's told it runs on (WINE_WINVER: "win95", "winxp" ...; knownapps_schema::
    /// WINVER). None for Wine's own (Windows 10): a game of the 95 era may refuse that, as an NT version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub winver: Option<String>,
    /// Windows games: shown on a 256-colour palette display (WINE_256COLORS=1), as games that draw through their own
    /// palette need (Myst32: wrong colours, a box around its pointer and trails where it moved without it).
    #[serde(default)]
    pub colors256: bool,
    /// Windows games: wine-pogue's offline Steam is turned off (WINE_UWP_STEAM_FAKE=0), for a game run through a real
    /// Steam client (steam.exe in its prefix): the game then finds that Steam and nothing of wine-pogue's stands in.
    #[serde(default)]
    pub real_steam: bool,
    /// Windows games: DirectX June 2010 DLLs put in its prefix as native ones, a comma-separated list ("d3dx9_43,
    /// xactengine3_7"): for a game that needs one Wine has none of (vcredist.rs).
    #[serde(default)]
    pub directx: String,
    /// Its program's SHA-256 (with the file's size and time), to find it in knownapps.json.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe_hash: Option<crate::knownapps::ExeHash>,
    /// A whole Windows installation booted in DOSBox-X (guestos.rs): its disk and PC. `exe` is its disk too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<crate::guestos::OsSettings>,
    /// What knownapps.json put in for it, so a newer list changes only what the player hasn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known: Option<crate::knownapps::Known>,
    /// Its icon is knownapps.json's, or one the player chose; None: its program's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_from: Option<crate::knownapps::IconFrom>,
}

/// The Windows 3.x games that keep their original size by default, as in wine-pogue's user.exe16: they let their window
/// be maximised but go on drawing at their original size.
pub const KEEP_SIZE_GAMES: &[&str] = &["CHIPS", "JEZZBALL", "TETRAVEX", "TRIPEAKS", "TUTSTOMB"];

/// Whether a Windows 3.x program keeps its original size when nothing is chosen for it.
pub fn keep_size_default(exe: &std::path::Path) -> bool {
    let stem = exe.file_stem().map(|s| s.to_string_lossy().to_uppercase()).unwrap_or_default();
    KEEP_SIZE_GAMES.contains(&stem.as_str())
}

/// A DOS game's DOSBox settings, given to wine-pogue's winevdm as WINEDOSBOX_* variables for its start only. Each is
/// empty (or off) for winevdm's own choice.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct DosSettings {
    /// The emulated PC's speed, a DOSBox cycles setting (WINEDOSBOX_CYCLES): empty for winevdm's, from the program's date.
    pub cycles: String,
    /// The OpenGL shader (WINEDOSBOX_SHADER): empty for wine-pogue's CRT look, "none" for sharp pixels.
    pub shader: String,
    /// Start in a window rather than full screen (WINEDOSBOX_WINDOWED).
    pub windowed: bool,
    /// IPX network play (WINEDOSBOX_IPX): empty for none, "server", or "<host>[:<port>]" to join one.
    pub ipx: String,
    /// DOSBox's own window rather than wine-pogue's title bar window (WINE_WIN16_FRAME=system).
    pub system_frame: bool,
    /// Frames shown as soon as they're drawn rather than in step with the display (WINEDOSBOX_VSYNC=0).
    pub no_vsync: bool,
    /// The controller as its keys only, no joystick for the game (WINEDOSBOX_JOYSTICK=0): for games that read the
    /// joystick while played with the keyboard (One Must Fall 2097), where a button's key would stand down.
    pub keys_only: bool,
}

/// A whole Windows' picture when none is chosen: sharp pixels, for its desktop's small text (DOS games' is the CRT).
pub const OS_SHADER: &str = "none";

pub use crate::knownapps_schema::{pad_default, DOS_SHADERS, DOS_SPEEDS, PAD_CHORD, PAD_INPUTS, PAD_KEYS, PAD_STICKS};

impl DosSettings {
    /// The variables for winevdm, for this game's start only.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        let mut v = Vec::new();
        let clean = |s: &str| s.trim().replace(['\r', '\n'], " ");
        if !self.cycles.trim().is_empty() {
            v.push(("WINEDOSBOX_CYCLES", clean(&self.cycles)));
        }
        if !self.shader.trim().is_empty() {
            v.push(("WINEDOSBOX_SHADER", clean(&self.shader)));
        }
        if self.windowed {
            v.push(("WINEDOSBOX_WINDOWED", "1".into()));
        }
        if !self.ipx.trim().is_empty() {
            v.push(("WINEDOSBOX_IPX", clean(&self.ipx)));
        }
        if self.system_frame {
            v.push(("WINE_WIN16_FRAME", "system".into()));
        }
        if self.no_vsync {
            v.push(("WINEDOSBOX_VSYNC", "0".into()));
        }
        if self.keys_only {
            v.push(("WINEDOSBOX_JOYSTICK", "0".into()));
        }
        v
    }
}

/// WINE_PAD_MAP for a game's layout changes (empty: wine-pogue's layout). The D-pad is four keys to winevdm. A button
/// pressing several keys together has them joined by "+" ("a=ctrl+alt").
pub fn pad_map_env(controls: &std::collections::BTreeMap<String, String>) -> String {
    let mut out: Vec<String> = Vec::new();
    for (k, v) in controls {
        let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric());
        if !ok(k) || !v.split('+').all(ok) {
            continue;
        }
        if k == "dpad" {
            let keys = match v.as_str() {
                "wasd" => ["w", "s", "a", "d"],
                "none" => ["none"; 4],
                _ => ["up", "down", "left", "right"],
            };
            for (dir, key) in ["up", "down", "left", "right"].iter().zip(keys) {
                out.push(format!("{dir}={key}"));
            }
        } else {
            out.push(format!("{k}={v}"));
        }
    }
    out.join(" ")
}

/// The CD images a game uses: those chosen, or else the .cue sheets in its program's folder (their .bin files
/// beside them), or else its .iso or .chd images; sorted by name, so the first disc is first.
pub fn cd_images(g: &WinGame) -> Vec<PathBuf> {
    if !g.cd_image.trim().is_empty() {
        return g.cd_image.split(';').map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect();
    }
    let Some(dir) = g.exe.parent() else { return Vec::new() };
    // (a disk that may not answer isn't asked)
    if there(g) != Some(true) {
        return Vec::new();
    }
    let mut found: Vec<PathBuf> = Vec::new();
    // (only DOSBox reads the last)
    for ext in ["cue", "iso", "chd"].into_iter().take(if g.kind() == GameKind::Dos { 3 } else { 2 }) {
        found = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().map(|e| e.eq_ignore_ascii_case(ext)).unwrap_or(false))
            .collect();
        if !found.is_empty() {
            break;
        }
    }
    found.sort();
    found
}

pub fn dir() -> PathBuf {
    paths::gui_data().join("windows")
}

impl WinGame {
    fn file(&self) -> PathBuf {
        dir().join(format!("{}.json", self.id))
    }
    pub fn icon(&self) -> PathBuf {
        dir().join(format!("{}.png", self.id))
    }
    /// A cover (the library's tile) and a wide banner (the sidebar), when knownapps.json has them.
    pub fn cover(&self) -> PathBuf {
        dir().join(format!("{}.cover.png", self.id))
    }
    pub fn wide(&self) -> PathBuf {
        dir().join(format!("{}.wide.png", self.id))
    }
    pub fn kind(&self) -> GameKind {
        if let Some(v) = self.os.as_ref().and_then(|o| o.version) {
            return GameKind::Os(v);
        }
        self.kind.unwrap_or_else(|| GameKind::of(&self.exe))
    }
    /// A whole Windows booted in DOSBox-X, and which.
    pub fn guest_os(&self) -> Option<(crate::guestos::OsVersion, &crate::guestos::OsSettings)> {
        let os = self.os.as_ref()?;
        Some((os.version?, os))
    }
    /// The same with its files where they may be written to: a test game's are copied.
    #[cfg(feature = "dev")]
    fn in_own(&self) -> Result<WinGame, String> {
        let mut g = self.clone();
        match &mut g.os {
            None => g.exe = crate::dev::own_program(&g.exe)?,
            // (one whose Windows is still to be installed has a new disk)
            Some(os) if os.install.is_some() => {}
            Some(os) => {
                let to = crate::dev::own_program(&os.disk)?;
                if g.exe == os.disk {
                    g.exe = to.clone();
                }
                os.disk = to;
            }
        }
        if let Some(d) = g.workdir.as_mut().filter(|d| d.is_absolute()) {
            *d = crate::dev::own_program(d)?;
        }
        Ok(g)
    }
    /// Whether all that it writes to is PogueDev's.
    #[cfg(feature = "dev")]
    fn only_in_own(&self) -> Result<(), String> {
        let os = self.os.iter().flat_map(|o| std::iter::once(o.disk.as_path()).chain(o.dos.as_ref().map(|d| d.disk.as_path())));
        crate::dev::check([self.exe.as_path(), &self.prefix].into_iter().chain(self.workdir.as_deref()).chain(os))
    }
    pub fn save(&self) -> Result<(), String> {
        #[cfg(feature = "dev")]
        self.only_in_own()?;
        let mut g = self.clone();
        g.kind = Some(self.kind());
        // (noted as it started, maybe since this one was read)
        if g.began_on.is_none() {
            // (read as it is: one without a kind would be saved again on its way)
            g.began_on = std::fs::read(self.file()).ok().and_then(|d| serde_json::from_slice::<WinGame>(&d).ok()).and_then(|g| g.began_on);
        }
        let data = serde_json::to_vec_pretty(&g).map_err(|e| e.to_string())?;
        util::write_atomic(&self.file(), &data).map_err(|e| t!("couldn't save {file}: {e}", file = self.file().display(), e))
    }
    pub fn remove(&self) {
        let _ = std::fs::remove_file(self.file());
        let _ = std::fs::remove_file(self.icon());
        let _ = std::fs::remove_file(self.cover());
        let _ = std::fs::remove_file(self.wide());
    }
    /// Whether the disk of a booted Windows is a folder, as far as that is known.
    pub fn disk_is_folder(&self) -> bool {
        let Some(os) = &self.os else { return false };
        if AS_WRITTEN.get() { os.disk.is_dir() } else { crate::playable::is_folder(&format!("win:{}", self.id), &os.disk) == Some(true) }
    }
    pub fn workdir(&self) -> PathBuf {
        self.workdir.clone().filter(|d| d.is_dir()).or_else(|| self.exe.parent().map(Path::to_path_buf)).unwrap_or_else(paths::home)
    }
    /// The folder its files are in: the top folder of its install inside the prefix, or the folder its program is in
    /// (a booted Windows': its C: folder, or the folder its disk image is in).
    pub fn install_dir(&self) -> PathBuf {
        if let Some((_, os)) = self.guest_os() {
            return if self.disk_is_folder() { os.disk.clone() } else { os.disk.parent().map(Path::to_path_buf).unwrap_or_default() };
        }
        let c = self.prefix.join("drive_c");
        if let Ok(rel) = self.exe.strip_prefix(&c) {
            let parts: Vec<_> = rel.components().collect();
            // drive_c/Program Files/<Game>/..., drive_c/Games/<Game>/..., drive_c/<Game>/...
            let take = match parts.first().map(|p| p.as_os_str().to_string_lossy().to_lowercase()) {
                Some(f) if f.starts_with("program files") || f == "games" || f == "gog games" || f == "users" => 2,
                _ => 1,
            };
            if parts.len() > take {
                return parts[..take].iter().fold(c, |p, x| p.join(x));
            }
        }
        self.exe.parent().map(Path::to_path_buf).unwrap_or_default()
    }
}

pub fn load(id: &str) -> Option<WinGame> {
    let data = std::fs::read(dir().join(format!("{id}.json"))).ok()?;
    serde_json::from_slice::<WinGame>(&data).ok().filter(|g| g.id == id).map(with_kind)
}

thread_local! {
    static AS_WRITTEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Do something with the games where they are said to be: one whose folder is gone isn't looked for elsewhere, as what is
/// found may be a copy.
pub fn as_written<T>(what: impl FnOnce() -> T) -> T {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            AS_WRITTEN.set(self.0);
        }
    }
    let _back = Back(AS_WRITTEN.replace(true));
    what()
}

/// Whether a game's program is there, without asking a disk that may not answer (removal.rs asks them all first).
fn there(g: &WinGame) -> Option<bool> {
    if AS_WRITTEN.get() { Some(g.exe.exists()) } else { crate::playable::is_there(&format!("win:{}", g.id), &g.exe) }
}

/// A game saved before games had a kind gets it from its program, saved so it's only looked for once.
fn with_kind(mut g: WinGame) -> WinGame {
    let there = if g.os.is_none() && !(AS_WRITTEN.get() && g.kind.is_some()) { there(&g) } else { None };
    if there == Some(false) && !AS_WRITTEN.get() {
        if crate::playable::is_followed() {
            // (the window doesn't wait for that)
            let mut g = g.clone();
            let _ = std::thread::Builder::new().name("moved".into()).spawn(move || {
                let old = g.exe.clone();
                if !find_moved(&mut g) {
                    return;
                }
                // (the search takes a while: what was changed meanwhile stays, and a removed game stays removed)
                let Some(mut now) = as_written(|| load(&g.id)) else { return };
                if !now.exe.is_file() && moved_to(&mut now, &old, &g.exe) && now.save().is_ok() {
                    crate::playable::news();
                }
            });
        } else if find_moved(&mut g) {
            let _ = g.save();
        }
    }
    if g.kind.is_none() && g.os.is_none() && there.is_some() && g.exe.is_file() {
        g.kind = Some(g.kind());
        let _ = g.save();
    }
    g
}

/// A game whose program is gone from where it was added: the same program (its name, size and SHA-256) looked for under
/// the nearest folder of its old path that's still there, a few folders deep, as when its folder was moved into another
/// one beside it. Its working folder follows it. Looked for once per game while Pogue runs.
fn find_moved(g: &mut WinGame) -> bool {
    static TRIED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let Some(hash) = g.exe_hash.clone().filter(|h| !h.sha256.is_empty()) else { return false };
    let Some(name) = g.exe.file_name().map(|n| n.to_string_lossy().to_lowercase()) else { return false };
    {
        let mut tried = TRIED.lock().unwrap_or_else(|e| e.into_inner());
        if tried.contains(&g.id) {
            return false;
        }
        tried.push(g.id.clone());
    }
    let home = paths::home();
    let Some(root) = g.exe.ancestors().skip(1).find(|d| d.is_dir()) else { return false };
    // not the whole home folder or anything above it
    if !root.starts_with(&home) || root == home {
        return false;
    }
    let mut seen = 0usize;
    let mut stack = vec![(root.to_path_buf(), 0u32)];
    while let Some((dir, depth)) = stack.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            seen += 1;
            if seen > 50_000 {
                return false;
            }
            let p = e.path();
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                if depth < 5 {
                    stack.push((p, depth + 1));
                }
            } else if t.is_file()
                && e.file_name().to_string_lossy().to_lowercase() == name
                && e.metadata().is_ok_and(|m| m.len() == hash.size)
                && crate::github::sha256_file(&p).is_ok_and(|s| s.eq_ignore_ascii_case(&hash.sha256))
            {
                eprintln!("{}: its program moved to {}", g.title, p.display());
                let old = g.exe.clone();
                return moved_to(g, &old, &p);
            }
        }
    }
    false
}

/// The game's program is at `new` now, its working folder with it. False: the game no longer has the program that was at `old`.
fn moved_to(g: &mut WinGame, old: &Path, new: &Path) -> bool {
    if g.exe != old {
        return false;
    }
    if let (Some(w), Some(old_dir), Some(new_dir)) = (g.workdir.as_ref(), old.parent(), new.parent()) {
        if let Ok(rest) = w.strip_prefix(old_dir) {
            g.workdir = Some(new_dir.join(rest));
        }
    }
    g.exe = new.to_path_buf();
    true
}

/// A picture the player chose as the game's icon, saved as a PNG (no bigger than 256 pixels): never replaced by
/// knownapps.json's.
pub fn set_user_icon(g: &mut WinGame, picture: &Path) -> Result<(), String> {
    let img = image::open(picture).map_err(|e| t!("{file} isn't a picture Pogue can read: {e}", file = picture.display(), e))?;
    let img = if img.width() > 256 || img.height() > 256 { img.resize(256, 256, image::imageops::FilterType::Lanczos3) } else { img };
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
    util::write_atomic(&g.icon(), &png).map_err(|e| e.to_string())?;
    g.icon_from = Some(crate::knownapps::IconFrom::User);
    g.save()
}

/// Its icon back from knownapps.json, or else its program.
pub fn reset_icon(g: &mut WinGame) -> Result<(), String> {
    g.icon_from = None;
    if let Some(k) = g.known.as_mut() {
        k.art.remove("icon");
    }
    program_icon(g);
    crate::knownapps::update_game(&crate::knownapps::load(), g);
    g.save()
}

/// The game's icon from its program again, after knownapps.json's or the player's.
pub fn program_icon(g: &WinGame) {
    if let Some((version, os)) = g.guest_os() {
        let found = crate::guestos::Found { version, disk: os.disk.clone(), windir: if os.windir.is_empty() { "WINDOWS".into() } else { os.windir.clone() } };
        if !crate::guestos::save_icon(&found, &g.icon()) {
            let _ = std::fs::remove_file(g.icon());
        }
    } else if let Some(png) = crate::gameicon::find(&g.exe) {
        let _ = util::write_atomic(&g.icon(), &png);
    } else {
        let _ = std::fs::remove_file(g.icon());
    }
}

pub fn load_all() -> Vec<WinGame> {
    let mut out: Vec<WinGame> = std::fs::read_dir(dir()).into_iter().flatten().flatten()
        .filter(|e| e.path().extension().map(|x| x == "json").unwrap_or(false))
        .filter_map(|e| serde_json::from_slice::<WinGame>(&std::fs::read(e.path()).ok()?).ok())
        .filter(|g| !g.id.is_empty())
        .map(with_kind)
        .collect();
    out.sort_by_key(|g| g.title.to_lowercase());
    out
}

/// An id for a new game: its title's slug, made unique.
pub fn new_id(title: &str) -> String {
    let base = util::slug(title);
    let mut id = base.clone();
    let mut n = 2;
    while dir().join(format!("{id}.json")).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// umu-run, on the PATH or Lutris's copy.
pub fn umu() -> Option<PathBuf> {
    util::which("umu-run").or_else(|| {
        [paths::desktop_data_home().join("lutris/runtime/umu/umu-run"), paths::home().join(".var/app/net.lutris.Lutris/data/lutris/runtime/umu/umu-run")]
            .into_iter().find(|p| util::is_executable(p))
    })
}

/// Split an argument line at spaces, keeping what is in quotes together, without expanding anything. A backslash only
/// escapes a quote or a space (Windows paths are full of them).
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut any = false;
    let mut quote: Option<char> = None;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, '\'' | '"') => { quote = Some(c); any = true; }
            (Some(q), _) if c == q => quote = None,
            (None | Some('"'), '\\') if matches!(chars.clone().next(), Some('"' | '\'' | ' ')) => {
                cur.extend(chars.next());
            }
            (None, c) if c.is_whitespace() => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            (_, c) => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Is this a program Pogue can set up as a Windows (or DOS) game, or an installer for one?
pub fn is_windows_program(p: &Path) -> bool {
    p.extension().map(|e| ["exe", "msi", "bat", "com"].iter().any(|x| e.eq_ignore_ascii_case(x))).unwrap_or(false)
}

/// Does the name say installer (setup.exe, the GOG installer setup_game_1.0.exe, an .msi)?
pub fn looks_like_installer(p: &Path) -> bool {
    let n = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    n.ends_with(".msi") || n.contains("setup") || n.contains("install") || n.starts_with("unarc") || n.contains("_installer")
}

/// The prefix a path is inside of (…/<prefix>/drive_c/…), if any.
pub fn prefix_of(p: &Path) -> Option<PathBuf> {
    let mut d = p;
    while let Some(parent) = d.parent() {
        if d.file_name().map(|n| n == "drive_c").unwrap_or(false) && parent.join("system.reg").exists() {
            return Some(parent.to_path_buf());
        }
        d = parent;
    }
    None
}

fn wine_env(c: &mut Command, rt: &Runtime, prefix: &Path) {
    let bin = rt.wine_bin();
    util::restore_env(c);
    c.env("WINEPREFIX", prefix)
        .env("WINEARCH", "win64")
        .env("WINEDEBUG", std::env::var("WINEDEBUG").unwrap_or_else(|_| "-all".into()))
        // no Linux menu entries for what installers add; no Mono download prompt
        .env("WINEDLLOVERRIDES", rt.setup_overrides())
        .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()));
    rt.tool_env(c);
}

/// A Windows program the desktop opened (`pogue --wine`): started with wine-pogue's Wine in the desktop's prefix
/// (paths::default_prefix, made now the first time, with DXVK and vkd3d-proton), not waited for.
pub fn open_with_wine(rt: &Runtime, file: &Path, args: &[String]) -> Result<(), String> {
    if !rt.installed() {
        return Err(t!("wine-pogue isn't installed yet: open Pogue once to set it up.").into());
    }
    let file = std::fs::canonicalize(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let prefix = paths::default_prefix();
    if !prefix.join("system.reg").exists() {
        std::fs::create_dir_all(&prefix).map_err(|e| e.to_string())?;
        let mut c = Command::new(rt.wine_bin().join("wineboot"));
        c.arg("-i");
        wine_env(&mut c, rt, &prefix);
        if !crate::runtime::set_up(rt, &prefix, || crate::runtime::run_in(rt, &prefix, &mut c)) {
            return Err(t!("couldn't create the Wine prefix {prefix}", prefix = prefix.display()));
        }
    }
    crate::uwp::complete_prefix(rt, &prefix);
    let _ = install_d3d(None, rt, &prefix);
    let mut c = Command::new(rt.wine_bin().join("wine"));
    wine_env(&mut c, rt, &prefix);
    c.args(["start", "/unix"]).arg(&file).args(args)
        .current_dir(file.parent().unwrap_or(Path::new("/")))
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let dos = file.extension().is_some_and(|e| ["exe", "com"].iter().any(|x| e.eq_ignore_ascii_case(x))) && GameKind::of(&file) != GameKind::Windows;
    let level = Net::of(None, None, if dos { On::Dos } else { On::WinePogue });
    let net = netlimit::on_wine_pogue(&mut c, rt, level, false);
    if !netlimit::server_fits(&prefix, net) {
        return Err(netlimit::other_level());
    }
    if net == Net::Internet {
        return Err(t!("couldn't start Wine: {e}", e = c.exec()));
    }
    // (this process answers for it, so it stays until all of it has ended)
    netlimit::spawn(c, net).and_then(|mut c| c.wait()).map_err(|e| netlimit::why(net, &e, || t!("couldn't start Wine: {e}", e)))?;
    netlimit::over(None);
    Ok(())
}

/// Whether umu-run has the runtime it starts games in: it downloads it at its first start.
fn umu_has_runtime() -> bool {
    std::fs::read_dir(paths::home().join(".local/share/umu")).into_iter().flatten().flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with("steamrt") && e.path().join("mtree.txt.gz").is_file())
}

fn umu_env(c: &mut Command, prefix: &Path) {
    util::restore_env(c);
    c.env("WINEPREFIX", prefix).env("GAMEID", "umu-default").env("PROTON_VERB", "waitforexitandrun");
}

/// The DLLs that give Direct3D 10, 11 and 12 Vulkan (DXVK, vkd3d-proton), from a wine-pogue release's build: 64-bit,
/// 32-bit. A runner has none to copy: its own dxgi, d3d11, d3d10core, d3d12 and d3d12core (in lib/wine) are DXVK's and
/// vkd3d-proton's, so a prefix gets them without copies.
fn d3d_dlls(rt: &Runtime) -> [Vec<PathBuf>; 2] {
    let b = rt.root.join("build");
    let names64 = [b.join("dxvk/dxgi.dll"), b.join("dxvk/d3d11.dll"), b.join("dxvk/d3d10core.dll"),
                   b.join("components/d3d12.dll"), b.join("components/d3d12core.dll")];
    let names32 = [b.join("dxvk32/dxgi.dll"), b.join("dxvk32/d3d11.dll"), b.join("dxvk32/d3d10core.dll"),
                   b.join("components/i386/d3d12.dll"), b.join("components/i386/d3d12core.dll")];
    [names64.into_iter().filter(|p| p.is_file()).collect(), names32.into_iter().filter(|p| p.is_file()).collect()]
}

/// Put DXVK and vkd3d-proton into the prefix (again when Wine put its own back, or they changed), and tell Wine to use
/// them. Quick when they're there already.
pub fn install_d3d(ctx: Option<&Ctx>, rt: &Runtime, prefix: &Path) -> Result<(), String> {
    let win = prefix.join("drive_c/windows");
    let [d64, d32] = d3d_dlls(rt);
    // a prefix Lutris or the like made may have its own DXVK: that one is left alone, unless Pogue put it there
    let marker = prefix.join("drive_c/.uwp-launcher-d3d");
    let ours = marker.exists();
    let mut changed = false;
    for (dlls, sys) in [(d64, win.join("system32")), (d32, win.join("syswow64"))] {
        if !sys.is_dir() {
            continue;
        }
        for dll in dlls {
            let dest = sys.join(dll.file_name().unwrap());
            let same = dest.metadata().ok().map(|m| m.len()) == dll.metadata().ok().map(|m| m.len());
            if !same && (ours || !dest.exists() || is_wine_builtin(&dest)) {
                let _ = std::fs::write(&marker, b"");
                std::fs::copy(&dll, &dest).map_err(|e| t!("couldn't copy {file} into the prefix: {e}", file = dll.display(), e))?;
                changed = true;
            }
        }
    }
    let reg = std::fs::read_to_string(prefix.join("user.reg")).unwrap_or_default();
    if changed || (marker.exists() && !reg.contains("\"d3d12core\"=\"native\"")) {
        if let Some(ctx) = ctx {
            ctx.step(t!("Putting DXVK and vkd3d-proton (Direct3D 10 to 12 on Vulkan) in the prefix"));
        }
        let mut text = String::from("REGEDIT4\n\n[HKEY_CURRENT_USER\\Software\\Wine\\DllOverrides]\n");
        for d in ["dxgi", "d3d11", "d3d10core", "d3d12", "d3d12core"] {
            text += &format!("\"{d}\"=\"native\"\n");
        }
        let file = prefix.join("drive_c/uwp-launcher-d3d.reg");
        std::fs::write(&file, text).map_err(|e| e.to_string())?;
        let mut c = Command::new(rt.wine_bin().join("wine"));
        c.args(["regedit", "/S", "C:\\uwp-launcher-d3d.reg"]);
        wine_env(&mut c, rt, prefix);
        let ok = match ctx {
            Some(ctx) => ctx.run(&mut c).map(|rc| rc == 0).unwrap_or(false),
            None => c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false),
        };
        let mut w = Command::new(rt.wine_bin().join("wineserver"));
        w.arg("-w");
        wine_env(&mut w, rt, prefix);
        let _ = w.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        let _ = std::fs::remove_file(&file);
        if !ok {
            return Err(t!("couldn't set the Direct3D DLL overrides in the prefix").into());
        }
    }
    Ok(())
}

/// Is this one of Wine's own placeholder DLLs (which a native one replaces), rather than a real one?
pub(crate) fn is_wine_builtin(dll: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 0x80];
    let n = std::fs::File::open(dll).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    head[..n].windows(5).any(|w| w == b"Wine ")
}

/// Make the prefix if it isn't there yet (wine-pogue's Wine; umu-run makes its own when the game first starts).
pub fn ensure_prefix(ctx: &Ctx, rt: &Runtime, prefix: &Path, runner: Runner) -> Result<(), String> {
    make_prefix(ctx, rt, prefix, runner, false)
}

/// As ensure_prefix with wine-pogue's Wine, without the window Wine shows while it sets up a prefix (a prefix made ahead
/// of time, with no game waiting for it: setup.rs).
pub fn ensure_prefix_quietly(ctx: &Ctx, rt: &Runtime, prefix: &Path) -> Result<(), String> {
    make_prefix(ctx, rt, prefix, Runner::WinePogue, true)
}

/// A Wine program run in a prefix with the environment games get.
pub fn wine_command(rt: &Runtime, prefix: &Path) -> Command {
    let mut c = Command::new(rt.wine_bin().join("wine"));
    wine_env(&mut c, rt, prefix);
    c
}

pub(crate) fn make_prefix(ctx: &Ctx, rt: &Runtime, prefix: &Path, runner: Runner, quiet: bool) -> Result<(), String> {
    #[cfg(feature = "dev")]
    crate::dev::check([prefix])?;
    if runner == Runner::Umu {
        return std::fs::create_dir_all(prefix).map_err(|e| e.to_string());
    }
    if !rt.installed() {
        return Err(t!("wine-pogue isn't installed yet: it is, once Pogue has set it up").into());
    }
    // (games are found and added before the window has made a runner of the build here)
    if paths::DEV {
        rt.stage_dev(ctx)?;
    }
    if !prefix.join("system.reg").exists() {
        ctx.step(t!("Creating the Wine prefix {prefix}", prefix = prefix.display()));
        std::fs::create_dir_all(prefix).map_err(|e| e.to_string())?;
        let mut c = Command::new(rt.wine_bin().join("wineboot"));
        c.arg("-i");
        wine_env(&mut c, rt, prefix);
        if quiet {
            // wine-pogue 12.0-rc1-pogue15 and later: no "configuration is being updated" window
            c.env("WINEBOOT_HIDE_DIALOG", "1");
        }
        let mut ran = Ok(());
        crate::runtime::set_up(rt, prefix, || {
            ran = ctx.run_ok(&mut c, "wineboot");
            ran.is_ok()
        });
        ran?;
    }
    crate::uwp::complete_prefix(rt, prefix);
    install_d3d(Some(ctx), rt, prefix)
}

pub fn check_32bit(rt: &Runtime, exe: &Path, runner: Runner) -> Result<(), String> {
    let kind = crate::peicon::kind(exe);
    if runner.on_ours() && kind.is_retro() && !rt.has_32bit() {
        let (file, version) = (exe.file_name().unwrap_or_default().to_string_lossy(), rt.wine_version().unwrap_or_else(|| "?".into()));
        return Err(if kind == crate::peicon::ExeKind::Dos {
            t!("{file} is a DOS program, which Wine runs with its 32-bit side, and this wine-pogue ({version}) has none (the \
                64-bit only runner?). It needs wine-pogue: check for updates in Settings.", file, version)
        } else {
            t!("{file} is a Windows 3.x program, which Wine runs with its 32-bit side, and this wine-pogue ({version}) has none \
                (the 64-bit only runner?). It needs wine-pogue: check for updates in Settings.", file, version)
        });
    }
    if runner == Runner::WinePogue && crate::iso::pe_is_32bit(exe) && !rt.wine_bin().join("../lib/wine/i386-windows/ntdll.dll").exists() {
        return Err(t!("{file} is a 32-bit program, and this wine-pogue ({version}) can't run 32-bit programs: wine-uwp 11.22-uwp7 \
                       and later can. Update wine-pogue (Settings), or choose Proton (umu-run).",
                      file = exe.file_name().unwrap_or_default().to_string_lossy(), version = rt.wine_version().unwrap_or_else(|| "?".into())));
    }
    Ok(())
}

/// A program an installer installed (or one found in a folder), for choosing which is the game.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub exe: PathBuf,
    /// The shortcut's name, or the program's.
    pub name: String,
    pub args: String,
    pub workdir: Option<PathBuf>,
    /// How it was found, for the dialog.
    pub how: String,
}

/// What an installer installed, for choosing the game.
#[derive(Clone, Debug)]
pub struct Installed {
    pub title: String,
    pub prefix: PathBuf,
    pub programs: Vec<Program>,
    pub runner: Runner,
    /// The one the installer ran on, where none was chosen (`WinGame::began_on`).
    pub began_on: Option<String>,
    pub launcher: bool,
    /// Pogue made the prefix for this installer.
    pub created: bool,
    /// Installed from this disc image: the game gets it as its CD (`WinGame::cd_image`).
    pub cd_image: String,
}

/// Programs that are rarely the game: uninstallers, redistributables, crash reporters, updaters, helpers.
pub fn is_helper(exe: &Path) -> bool {
    let n = exe.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let p = exe.to_string_lossy().to_lowercase();
    ["unins", "uninst", "setup", "install", "redist", "vcredist", "vc_redist", "dxsetup", "dotnet", "crash", "report", "update",
     "patch", "helper", "unitycrash", "ue4prereq", "prereq", "easyanticheat_setup", "cefprocess", "webhelper", "dxwebsetup",
     "oalinst", "physx", "touchup", "cleanup", "register", "activation", "quicksfv", "notification_helper"]
        .iter().any(|w| n.contains(w))
        // DOS games' own: the DOS extender, help and order-form programs beside them
        || ["dos4gw", "dos4g", "dos32a", "pmodew", "cwsdpmi", "helpme", "help", "readme", "order", "orderfrm", "catalog", "vendor", "info"]
            .contains(&exe.file_stem().unwrap_or_default().to_string_lossy().to_lowercase().as_str())
        || p.contains("/_commonredist/") || p.contains("/redist/") || p.contains("/directx/") || p.contains("/__installer/")
        || p.contains("/windows/system32/") || p.contains("/windows/syswow64/") || p.contains("/support/")
}

fn walk(dir: &Path, depth: usize, f: &mut dyn FnMut(&Path)) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => {
                if depth > 0 {
                    walk(&p, depth - 1, f)
                }
            }
            Ok(t) if t.is_file() => f(&p),
            _ => {}
        }
    }
}

/// The programs in a folder (.exe, and .com for DOS games), the likeliest game first: one named like the folder
/// (STUNTS.COM in "Stunts 1.1", not its bigger LOAD.EXE; MaxPayne3.exe in "Max Payne 3"), then by depth, then size
/// (the game is usually the biggest program near the top), helpers last.
pub fn programs_in(dir: &Path) -> Vec<PathBuf> {
    let alnum = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let title = title_from_folder(dir);
    let (whole, words): (String, Vec<String>) = (alnum(&title), title.split_whitespace().map(alnum).collect());
    let named = |p: &Path| {
        let stem = alnum(&p.file_stem().unwrap_or_default().to_string_lossy());
        stem.len() >= 3 && (stem == whole || words.contains(&stem))
    };
    let mut found: Vec<(bool, bool, usize, std::cmp::Reverse<u64>, PathBuf)> = Vec::new();
    walk(dir, 4, &mut |p| {
        if p.extension().map(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("com")).unwrap_or(false) {
            let depth = p.strip_prefix(dir).map(|r| r.components().count()).unwrap_or(9);
            let size = p.metadata().map(|m| m.len()).unwrap_or(0);
            found.push((is_helper(p), !named(p), depth.min(3), std::cmp::Reverse(size), p.to_path_buf()));
        }
    });
    found.sort();
    found.into_iter().map(|f| f.4).collect()
}

/// Shortcuts and top folders of a prefix, before an installer runs: what is new afterwards is what it installed.
#[derive(Default)]
pub struct Snapshot {
    links: std::collections::BTreeSet<PathBuf>,
    top: std::collections::BTreeSet<PathBuf>,
}

impl Snapshot {
    /// The folders that weren't there `before`.
    pub fn new_folders(&self, before: &Snapshot) -> Vec<PathBuf> {
        self.top.difference(&before.top).cloned().collect()
    }
}

fn link_dirs(prefix: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(prefix.join("drive_c/users")) {
        for e in rd.flatten() {
            v.push(e.path().join("Desktop"));
            v.push(e.path().join("AppData/Roaming/Microsoft/Windows/Start Menu"));
            v.push(e.path().join("Start Menu"));
        }
    }
    v.push(prefix.join("drive_c/ProgramData/Microsoft/Windows/Start Menu"));
    v
}

fn top_dirs(prefix: &Path) -> std::collections::BTreeSet<PathBuf> {
    let mut s = std::collections::BTreeSet::new();
    let c = prefix.join("drive_c");
    for base in [c.clone(), c.join("Program Files"), c.join("Program Files (x86)"), c.join("Games"), c.join("GOG Games")] {
        for e in std::fs::read_dir(&base).into_iter().flatten().flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                s.insert(e.path());
            }
        }
    }
    s
}

pub fn snapshot(prefix: &Path) -> Snapshot {
    let mut s = Snapshot::default();
    for d in link_dirs(prefix) {
        walk(&d, 4, &mut |p| {
            if p.extension().map(|e| e.eq_ignore_ascii_case("lnk")).unwrap_or(false) {
                s.links.insert(p.to_path_buf());
            }
        });
    }
    s.top = top_dirs(prefix);
    s
}

/// The programs an installer added to the prefix, likeliest first: its new shortcuts' targets, then programs in the
/// folders it made.
pub fn detect(prefix: &Path, before: &Snapshot) -> Vec<Program> {
    let after = snapshot(prefix);
    let mut out: Vec<Program> = Vec::new();
    let mut links: Vec<&PathBuf> = after.links.difference(&before.links).collect();
    // desktop shortcuts first: an installer puts the game there, and its tools only in the menu
    links.sort_by_key(|l| !l.to_string_lossy().contains("/Desktop/"));
    for l in links {
        let Ok(data) = std::fs::read(l) else { continue };
        let Some(link) = lnk::parse(&data) else { continue };
        let fname = l.file_name().unwrap_or_default().to_string_lossy().trim_end_matches(".lnk").to_string();
        if lnk::is_not_the_game(&fname, &link) {
            continue;
        }
        // its real path (not through dosdevices/c:), to be told apart from Windows' folder and found once
        let Some(exe) = link.target.as_deref().and_then(|t| crate::iso::unix_path(prefix, t)).map(|p| std::fs::canonicalize(&p).unwrap_or(p)) else { continue };
        if !exe.is_file() || !exe.extension().map(|e| e.eq_ignore_ascii_case("exe")).unwrap_or(false) || is_helper(&exe) {
            continue;
        }
        // Windows' own folder holds no game: QuickTime for Windows and other runtimes put their tools there
        if exe.starts_with(std::fs::canonicalize(prefix.join("drive_c/windows")).unwrap_or_else(|_| prefix.join("drive_c/windows"))) {
            continue;
        }
        if out.iter().any(|p| p.exe == exe) {
            continue;
        }
        let workdir = link.working_dir.as_deref().and_then(|w| crate::iso::unix_path(prefix, w)).filter(|w| w.is_dir());
        out.push(Program { exe, name: fname.clone(), args: link.arguments.clone().unwrap_or_default(), workdir,
                           how: t!("the shortcut \"{name}\"", name = fname) });
    }
    for t in after.top.difference(&before.top) {
        let folder = t.file_name().unwrap_or_default().to_string_lossy().to_string();
        for exe in programs_in(t).into_iter().filter(|e| !is_helper(e)).take(4).map(|e| std::fs::canonicalize(&e).unwrap_or(e)) {
            if out.iter().any(|p| p.exe == exe) {
                continue;
            }
            out.push(Program { name: title_from_exe(&exe), exe, args: String::new(), workdir: None,
                               how: t!("the new folder {folder}", folder) });
        }
    }
    // the likeliest first (a sort that keeps desktop shortcuts ahead otherwise): in a folder the installer made, named
    // like that folder (Myst32\myst32.exe
    // before Myst32\making32.exe, and both before what another installer it ran put elsewhere)
    let new_top: Vec<PathBuf> = after.top.difference(&before.top).map(|t| std::fs::canonicalize(t).unwrap_or_else(|_| t.clone())).collect();
    let alnum = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    out.sort_by_key(|p| {
        let top = new_top.iter().find(|t| p.exe.starts_with(t));
        let named = top.is_some_and(|t| alnum(&title_from_folder(t)) == alnum(&p.exe.file_stem().unwrap_or_default().to_string_lossy()));
        (top.is_none(), !named)
    });
    out
}

/// The programs of a folder that an installer was asked into: after those its shortcuts name in it, before what it put elsewhere.
fn installed_in(folder: &Path, found: &mut Vec<Program>) {
    let real = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    for exe in programs_in(folder).into_iter().filter(|e| !is_helper(e)).take(4).map(|e| std::fs::canonicalize(&e).unwrap_or(e)) {
        if !found.iter().any(|p| p.exe == exe) {
            let name = folder.file_name().unwrap_or_default().to_string_lossy().to_string();
            found.push(Program { name: title_from_exe(&exe), exe, args: String::new(), workdir: None, how: t!("the new folder {folder}", folder = name) });
        }
    }
    found.sort_by_key(|p| !p.exe.starts_with(&real));
}

/// A folder's name as a game's name, without the notes archives add in brackets: "Doom (1993)(Id Software)(Rev)" and
/// "Tyrian [v2.1]" are "Doom" and "Tyrian".
pub fn title_from_folder(dir: &Path) -> String {
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut t = name.trim().to_string();
    loop {
        let open = match t.chars().last() { Some(')') => '(', Some(']') => '[', _ => break };
        match t.rfind(open) {
            Some(i) if i > 0 => t = t[..i].trim_end().to_string(),
            _ => break,
        }
    }
    if t.is_empty() { name } else { t }
}

/// A folder with no program but installers (setup.exe, install.exe, an .msi; never an uninstaller): its game has to
/// be installed before it can be played. The installer to run, if so.
pub fn installer_only(programs: &[PathBuf]) -> Option<PathBuf> {
    let uninstaller = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase().starts_with("unins");
    if programs.is_empty() || !programs.iter().all(|p| looks_like_installer(p) && !uninstaller(p)) {
        return None;
    }
    programs.first().cloned()
}

/// A title for a program: a Windows 3.x program's own name for itself; else its folder's name when the program's own
/// is something like game.exe or a code name.
pub fn title_from_exe(exe: &Path) -> String {
    if crate::peicon::kind(exe) == crate::peicon::ExeKind::Win16 {
        if let Some(t) = crate::peicon::win16_title(exe) {
            return t;
        }
    }
    let stem = exe.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let parent = exe.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let generic = ["game", "launcher", "start", "play", "run", "main", "win64", "win32", "x64", "bin", "binaries"];
    let lower = stem.to_lowercase();
    if generic.iter().any(|g| lower == *g || lower.ends_with("-win64-shipping") || lower.ends_with("_x64")) && !parent.is_empty()
        && !generic.contains(&parent.to_lowercase().as_str()) {
        return parent;
    }
    stem
}

/// Run an installer (an .exe or .msi) in the prefix, making it first, and find what it installed.
/// `title`: the game it is for, to ask it into the folder of games (installdir.rs); None: it installs where it chooses.
pub fn run_installer(ctx: &Ctx, rt: &Runtime, installer: &Path, prefix: &Path, runner: Runner, title: Option<&str>) -> Result<Vec<Program>, String> {
    check_32bit(rt, installer, runner)?;
    ensure_prefix(ctx, rt, prefix, runner)?;
    let other = match runner {
        // (DOS and Windows 3.x are wine-pogue's)
        Runner::Other(f) if f.installed() && GameKind::of(installer) == GameKind::Windows => Some((f, runners::prefix::home(f, prefix))),
        _ => None,
    };
    if let Some((f, home)) = &other {
        ctx.step(t!("Making a prefix for {runner}", runner = f.name()));
        home.ready(*f)?;
    }
    let runner = if other.is_none() && runner != Runner::Umu { Runner::WinePogue } else { runner };
    let before = snapshot(prefix);
    let noted = crate::removal::before(prefix);
    // a Windows 3.x setup runs from a drive of its own: given its long Z:\home\... folder, the Entertainment Packs'
    // decompressor installs nothing and their setup still says it is complete
    let drive = (runner == Runner::WinePogue && crate::peicon::kind(installer) == crate::peicon::ExeKind::Win16)
        .then(|| setup_drive(prefix, installer))
        .flatten();
    // (Windows games into the folder of games, by the drive Z: of the prefix it installs into)
    let installs_into = other.as_ref().map_or_else(|| prefix.to_path_buf(), |(_, home)| home.prefix());
    let known: Vec<String> = load_all().into_iter().map(|g| g.title).collect();
    let into = title.filter(|_| drive.is_none() && GameKind::of(installer) == GameKind::Windows && installs_into.join("dosdevices/z:").exists())
        .filter(|t| !crate::installdir::adds_to_one(installer, t, &installs_into, &known))
        .and_then(|t| crate::installdir::target(installer, t));
    let msi = installer.extension().map(|e| e.eq_ignore_ascii_case("msi")).unwrap_or(false);
    ctx.step(t!("Installer running: finish it in its own window ({file})", file = installer.file_name().unwrap_or_default().to_string_lossy()));
    let mut c = match runner {
        Runner::WinePogue | Runner::Default => {
            let mut c = Command::new(rt.wine_bin().join("wine"));
            wine_env(&mut c, rt, prefix);
            c
        }
        Runner::Umu => {
            let mut c = Command::new(umu().ok_or(t!("umu-run isn't installed"))?);
            umu_env(&mut c, prefix);
            c
        }
        Runner::Other(_) => {
            let (f, home) = other.as_ref().expect("set above");
            // (its own folder first, and the one the game is to go into: it may be on a disk the container doesn't show)
            let into = into.as_ref().and_then(|(folder, _)| folder.parent());
            let open: Vec<PathBuf> = installer.parent().into_iter().chain(into).map(Path::to_path_buf).collect();
            runners::command(*f, home, &[], &open)?
        }
    };
    if msi {
        c.args(["msiexec", "/i"]);
    }
    match &drive {
        Some((_, path)) => c.arg(path),
        None => c.arg(installer),
    };
    let _putting = into.as_ref().and_then(|_| crate::gamesdir::putting());
    if let Some((_, args)) = &into {
        c.args(args);
    }
    c.current_dir(installer.parent().unwrap_or(Path::new("/")));
    let rc = ctx.run(&mut c);
    if rc.is_err() {
        if let Some((d, _)) = &drive {
            d.remove();
        }
    }
    let rc = rc?;
    ctx.step(t!("Waiting for the installer's programs to finish"));
    match &other {
        Some((_, home)) => {
            wait_prefix(rt, &home.prefix(), runner, None);
            home.share();
        }
        None => wait_prefix(rt, prefix, runner, None),
    }
    if let Some((d, _)) = &drive {
        d.remove();
    }
    ctx.step(t!("Looking for what it installed"));
    let mut found = detect(prefix, &before);
    let into = into.map(|(folder, _)| folder).filter(|f| {
        crate::installdir::drop_if_bare(f);
        f.is_dir()
    });
    if let Some(folder) = &into {
        installed_in(folder, &mut found);
    }
    if let Some(n) = noted {
        let mut new = snapshot(prefix).new_folders(&before);
        new.extend(into);
        n.after(new);
    }
    if rc != 0 && found.is_empty() {
        return Err(t!("the installer didn't run to the end (exit status {rc}); its notice's Output button shows what it said", rc));
    }
    if rc != 0 {
        ctx.warning(t!("the installer exited with status {rc}", rc));
    }
    Ok(found)
}

/// A drive of a 16-bit installer's own: its link in dosdevices and the folder it shows, removed once the installer is done.
struct SetupDrive {
    link: PathBuf,
    dir: PathBuf,
}

impl SetupDrive {
    fn remove(&self) {
        let _ = std::fs::remove_file(&self.link);
        // holds only links: removing it leaves the installer's files alone
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A drive letter in the prefix for a 16-bit installer, from S: on (the first one free), and the installer's path on it.
/// The drive shows the installer's folder as a folder of its own, beside its sibling folders (DISK1, DISK2, ...) for
/// setups that ask for their next disk: Microsoft's setup toolkit refuses to copy from a drive's root ("Tried to create
/// an invalid path"). Folder names that aren't valid MS-DOS names are left out, the installer's own becomes SETUP.
fn setup_drive(prefix: &Path, installer: &Path) -> Option<(SetupDrive, String)> {
    let folder = installer.parent()?;
    let dos = prefix.join("dosdevices");
    std::fs::create_dir_all(&dos).ok()?;
    let letter = ('s'..='y').find(|letter| dos.join(format!("{letter}:")).symlink_metadata().is_err())?;
    let drive = SetupDrive { link: dos.join(format!("{letter}:")), dir: prefix.join(format!("pogue-setup-{letter}")) };
    let _ = std::fs::remove_dir_all(&drive.dir);
    std::fs::create_dir(&drive.dir).ok()?;
    let own = folder.file_name().and_then(dos_name).unwrap_or_else(|| "SETUP".into());
    if std::os::unix::fs::symlink(folder, drive.dir.join(&own)).is_err() {
        drive.remove();
        return None;
    }
    let mut taken = vec![own.clone()];
    if let Some(Ok(entries)) = folder.parent().map(std::fs::read_dir) {
        for entry in entries.flatten().take(64) {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(dos_name) else { continue };
            if path != folder && path.is_dir() && !taken.contains(&name) {
                let _ = std::os::unix::fs::symlink(&path, drive.dir.join(&name));
                taken.push(name);
            }
        }
    }
    if std::os::unix::fs::symlink(&drive.dir, &drive.link).is_err() {
        drive.remove();
        return None;
    }
    let file = installer.file_name()?.to_string_lossy().into_owned();
    Some((drive, format!("{}:\\{own}\\{file}", letter.to_ascii_uppercase())))
}

/// A file name as MS-DOS writes it (8.3, upper case), or None when it isn't one.
fn dos_name(name: &std::ffi::OsStr) -> Option<String> {
    let name = name.to_str()?;
    let (base, ext) = name.split_once('.').unwrap_or((name, ""));
    let ok = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "_-!#$%&'()@^{}~".contains(c));
    (!base.is_empty() && base.len() <= 8 && ext.len() <= 3 && ok(base) && ok(ext)).then(|| name.to_ascii_uppercase())
}

/// Wait until nothing runs in the prefix any more (or until `stop` says so).
fn wait_prefix(rt: &Runtime, prefix: &Path, runner: Runner, mut stop: Option<&mut dyn FnMut() -> bool>) {
    match runner {
        Runner::WinePogue | Runner::Default => {
            let mut c = Command::new(rt.wine_bin().join("wineserver"));
            c.arg("-w");
            wine_env(&mut c, rt, prefix);
            let Ok(mut child) = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return };
            loop {
                if let Ok(Some(_)) | Err(_) = child.try_wait() {
                    return;
                }
                if stop.as_mut().is_some_and(|s| s()) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }
        Runner::Umu | Runner::Other(_) => {
            let m = procs::Matcher { prefix: Some(prefix.to_path_buf()), ..Default::default() };
            let mut quiet = 0;
            loop {
                if stop.as_mut().is_some_and(|s| s()) {
                    return;
                }
                quiet = if m.find(&procs::scan()).is_empty() { quiet + 1 } else { 0 };
                if quiet >= 3 {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
    }
}

/// Save a program's own icon as a PNG, if it has one.
pub fn save_icon(exe: &Path, dest: &Path) -> bool {
    crate::gameicon::find(exe).is_some_and(|png| util::write_atomic(dest, &png).is_ok())
}

/// What the desktop knows a game's window by, as the program that runs it is told. A game whose window has a picture of its
/// own needs nothing.
fn window_env(g: &WinGame) -> Vec<(&'static str, String)> {
    let id = format!("win:{}", g.id);
    if crate::arcade::is_on() {
        return Vec::new();
    }
    let title = crate::settings::State::load().renamed.remove(&id).unwrap_or_else(|| g.title.clone());
    let icon = g.icon();
    if matches!(g.kind(), GameKind::Dos | GameKind::Os(_)) {
        // (DOSBox-X's window, whichever game is in it)
        let Some(name) = crate::others::window_id(&id, &title, Some(&icon)) else { return Vec::new() };
        let vars = ["SDL_VIDEO_X11_WMCLASS", "SDL_VIDEO_WAYLAND_WMCLASS"].into_iter().filter(|k| std::env::var_os(k).is_none());
        return vars.map(|k| (k, name.clone())).collect();
    }
    if icon.is_file() {
        crate::others::remove_window_entry(&id);
    } else {
        crate::others::window_id(&id, &title, None);
    }
    Vec::new()
}

/// A new game's prefix, chosen for it: one of its own when Settings ask for that; else the shared retro one for a
/// Windows 3.x or DOS program, or the shared default one (what the desktop runs Windows programs in too). Store apps have
/// theirs chosen as they are set up (uwp.rs).
pub fn new_prefix_for(own: bool, title: &str, exe: &Path) -> PathBuf {
    if own {
        return paths::new_app_prefix(&new_id(title), &[]);
    }
    if crate::peicon::kind(exe).is_retro() { paths::retro_prefix() } else { paths::default_prefix() }
}

/// Add the game in a folder that was found where such games go (`console`: that folder's name), quietly. Its id, and its
/// name if it is new: none of either for one the player took out of the library.
pub fn add_found(rt: &Runtime, dir: &Path, console: &str) -> Result<(Option<String>, Option<String>), String> {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let dir = real(dir);
    #[cfg(feature = "dev")]
    let dir = crate::dev::own_place(&dir, console)?;
    if let Some(g) = load_all().into_iter().find(|g| real(&g.exe).starts_with(&dir)) {
        return Ok((Some(format!("win:{}", g.id)), None));
    }
    let exe = crate::folders::clear_program(&dir, console).ok_or_else(|| t!("There's no Windows program (.exe) in {folder}.", folder = dir.display()))?;
    if crate::folders::Kept::load().has(crate::folders::WIN, &exe.to_string_lossy()) {
        return Ok((None, None));
    }
    let title = crate::knownapps::title_for(&crate::knownapps::load(), &exe).unwrap_or_else(|| title_from_folder(&dir));
    let prefix = new_prefix_for(crate::settings::Settings::load().own_prefixes, &title, &exe);
    let created_prefix = !paths::is_shared_prefix(&prefix) && !prefix.join("system.reg").exists();
    let old = console == crate::gamesdir::WINDOWS_9X && GameKind::of(&exe) == GameKind::Windows;
    let args = crate::dosgame::arguments(&dir, &exe);
    let g = WinGame { id: new_id(&title), title: title.clone(), exe, args, prefix, created_prefix, winver: old.then(|| "win98".into()), ..Default::default() };
    add(&Ctx::quiet(), rt, &g, false)?;
    Ok((Some(format!("win:{}", g.id)), Some(load(&g.id).map_or(title, |g| g.title))))
}

/// Set a game up: its prefix (with DXVK), its icon, its file. The library shows it once this is done.
pub fn add(ctx: &Ctx, rt: &Runtime, g: &WinGame, launcher: bool) -> Result<String, String> {
    #[cfg(feature = "dev")]
    let g = &g.in_own()?;
    if g.os.is_some() {
        return add_os(ctx, rt, g, launcher);
    }
    if !g.exe.is_file() {
        return Err(t!("{file} doesn't exist", file = g.exe.display()));
    }
    check_32bit(rt, &g.exe, runners::effective(g))?;
    ensure_prefix(ctx, rt, &g.prefix, g.runner)?;
    ctx.step(t!("Taking its icon from its program"));
    if !save_icon(&g.exe, &g.icon()) {
        ctx.line(t!("(the program has no icon of its own)"));
    }
    if crate::peicon::kind(&g.exe) == crate::peicon::ExeKind::Dos && g.runner.on_ours() && Runtime::dosbox().is_none() {
        ctx.warning(t!("Wine runs DOS programs in DOSBox, which isn't installed: install DOSBox-X, DOSBox Staging or DOSBox to play it"));
    }
    // a game knownapps.json knows: its name, options and pictures
    let mut g = g.clone();
    // a screen saver started with no arguments only shows its settings: /s shows the saver itself
    if g.args.is_empty() && g.exe.extension().is_some_and(|e| e.eq_ignore_ascii_case("scr")) {
        g.args = "/s".into();
    }
    let known_before = g.known.as_ref().map(|k| k.id.clone());
    crate::knownapps::update_game(&crate::knownapps::load(), &mut g);
    if g.known.as_ref().is_some_and(|k| known_before.as_ref() != Some(&k.id)) {
        ctx.line(t!("(a known game: {title} has its name, options and pictures from Pogue's list of games)", title = g.title));
    }
    let g = &g;
    g.save()?;
    crate::folders::Kept::back(crate::folders::WIN, &g.exe);
    if launcher {
        let icon = g.icon();
        if let Err(e) = crate::others::write_launcher(&format!("win:{}", g.id), &g.title, icon.is_file().then_some(icon.as_path())) {
            ctx.warning(t!("no menu launcher: {e}", e));
        }
    }
    ctx.ui(UiEvent::RefreshApps { select: Some(format!("win:{}", g.id)) });
    Ok(t!("{title} is in the library", title = g.title))
}

/// A whole Windows to boot (guestos.rs): the prefix winevdm runs in, its icon (from its Explorer or Program Manager),
/// its file. Nothing is written to its disk.
fn add_os(ctx: &Ctx, rt: &Runtime, g: &WinGame, launcher: bool) -> Result<String, String> {
    let Some((version, os)) = g.guest_os() else { return Err(t!("{title} isn't a Windows installation", title = g.title)) };
    if !os.disk.exists() {
        return Err(t!("{file} doesn't exist", file = os.disk.display()));
    }
    check_boot(rt)?;
    check_version(rt, version)?;
    ensure_prefix(ctx, rt, &g.prefix, Runner::WinePogue)?;
    ctx.step(t!("Taking its icon from its Windows"));
    let found = crate::guestos::Found { version, disk: os.disk.clone(), windir: if os.windir.is_empty() { "WINDOWS".into() } else { os.windir.clone() } };
    if !crate::guestos::save_icon(&found, &g.icon()) {
        ctx.line(t!("(no icon found in it)"));
    }
    g.save()?;
    if launcher {
        let icon = g.icon();
        if let Err(e) = crate::others::write_launcher(&format!("win:{}", g.id), &g.title, icon.is_file().then_some(icon.as_path())) {
            ctx.warning(t!("no menu launcher: {e}", e));
        }
    }
    ctx.ui(UiEvent::RefreshApps { select: Some(format!("win:{}", g.id)) });
    Ok(t!("{title} is in the library", title = g.title))
}

/// A Windows to install from its media (guestsetup.rs) as a game in the library: its C: made ready (Windows 3.x's
/// disks copied onto it; 9x and NT's answer file written), its drivers downloaded; its first start installs it.
/// `disks`: Windows 3.x's setup disks; `answers`: 9x's MSBATCH.INF, NT's UNATTEND.TXT.
pub fn add_os_install(ctx: &Ctx, rt: &Runtime, g: &WinGame, launcher: bool, disks: &[PathBuf], answers: &str) -> Result<String, String> {
    let Some((version, os)) = g.guest_os() else { return Err(t!("{title} isn't a Windows installation", title = g.title)) };
    let Some(install) = os.install.clone() else { return Err(t!("{title} isn't a Windows installation", title = g.title)) };
    check_install(rt)?;
    check_version(rt, version)?;
    ensure_prefix(ctx, rt, &g.prefix, Runner::WinePogue)?;
    if !version.image_only() {
        ctx.step(t!("Copying Windows' setup disks into one folder"));
        let n = crate::guestsetup::copy_disks(disks, &os.disk.join(&install.setup_dir))?;
        ctx.line(tn!(n, "{n} file copied", "{n} files copied"));
        // 3.1's answer file (SETUP /H:POGUE.SHH)
        if !answers.is_empty() {
            crate::util::write_atomic(&os.disk.join(&install.setup_dir).join("POGUE.SHH"), answers.as_bytes()).map_err(|e| e.to_string())?;
        }
        if !crate::guestsetup::drivers_plan(version).is_empty() && !crate::guestsetup::have_drivers() {
            ctx.step(t!("Downloading the drivers Pogue puts into it"));
            let mut c = wine_command(rt, &g.prefix);
            c.args([r"C:\windows\syswow64\win16rt.exe", "--drivers"]);
            // Creative's sound driver missing (an older wine-pogue, or a failed download) leaves Windows' own
            let _ = ctx.run(&mut c);
            if !crate::guestsetup::have_s3() {
                ctx.warning(t!("warning: its display driver couldn't be downloaded: it starts with Windows' VGA driver"));
            }
        }
    } else if !install.files.as_os_str().is_empty() {
        // (NT 3.1's has none: winevdm makes its floppy images there)
        std::fs::create_dir_all(&install.files).map_err(|e| format!("{}: {e}", install.files.display()))?;
        if let Some(name) = crate::guestsetup::answer_name(version).filter(|_| !answers.is_empty()) {
            crate::util::write_atomic(&install.files.join(name), answers.as_bytes()).map_err(|e| e.to_string())?;
        }
    }
    if let Some(dir) = os.disk.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    g.save()?;
    if launcher {
        if let Err(e) = crate::others::write_launcher(&format!("win:{}", g.id), &g.title, None) {
            ctx.warning(t!("no menu launcher: {e}", e));
        }
    }
    ctx.ui(UiEvent::RefreshApps { select: Some(format!("win:{}", g.id)) });
    Ok(t!("{title} is in the library: start it to install Windows", title = g.title))
}

/// Whether this wine-pogue can install a whole Windows from its media (winevdm's WINEDOSBOX_BOOT_SETUP).
pub fn check_install(rt: &Runtime) -> Result<(), String> {
    check_boot(rt)?;
    let vdm = std::fs::read(rt.lib_wine("i386-windows/winevdm.exe")).unwrap_or_default();
    if !vdm.windows(21).any(|w| w == b"WINEDOSBOX_BOOT_SETUP") {
        let version = rt.wine_version().unwrap_or_else(|| "?".into());
        return Err(t!("This wine-pogue ({version}) can't install Windows yet: update wine-pogue (Settings).", version));
    }
    Ok(())
}

/// Whether this wine-pogue's winevdm boots this Windows: Windows 1.x and 2.x came later than the others (winevdm's
/// "early" ones, with their serial mouse), and Windows NT later still (its PC's I/O without ISA delays, "iodelay16=0").
pub fn check_version(rt: &Runtime, version: crate::guestos::OsVersion) -> Result<(), String> {
    let marker: &[u8] = if version.is_early() {
        b"serial1=serialmouse"
    } else if version.is_nt() {
        b"iodelay16=0"
    } else {
        return Ok(());
    };
    let vdm = std::fs::read(rt.lib_wine("i386-windows/winevdm.exe")).unwrap_or_default();
    if !vdm.windows(marker.len()).any(|w| w == marker) {
        let wine = rt.wine_version().unwrap_or_else(|| "?".into());
        return Err(t!("This wine-pogue ({version}) can't boot {windows} yet: update wine-pogue (Settings).", version = wine,
                      windows = crate::i18n::tr(version.label())));
    }
    Ok(())
}

/// Tunes a Windows in the library for Pogue (guestsetup::tune), with Windows 3.1's drivers (downloaded first when
/// they aren't yet), and saves it.
pub fn tune_os(ctx: &Ctx, rt: &Runtime, id: &str) -> Result<String, String> {
    let mut g = load(id).ok_or_else(|| t!("{id} isn't in the library", id))?;
    let Some((version, _)) = g.guest_os() else { return Err(t!("{title} isn't a Windows installation", title = g.title)) };
    if play::running(&format!("win:{id}")).is_some() {
        return Err(t!("{title} is running: shut it down first", title = g.title));
    }
    let folder = g.os.as_ref().is_some_and(|o| o.disk.is_dir());
    if folder && !crate::guestsetup::drivers_plan(version).is_empty() && !crate::guestsetup::have_drivers() && rt.has_32bit() {
        ctx.step(t!("Downloading the drivers Pogue puts into it"));
        ensure_prefix(ctx, rt, &g.prefix, Runner::WinePogue)?;
        let mut c = wine_command(rt, &g.prefix);
        c.args([r"C:\windows\syswow64\win16rt.exe", "--drivers"]);
        let _ = ctx.run(&mut c);
        if !crate::guestsetup::have_s3() {
            ctx.warning(t!("warning: its display driver couldn't be downloaded"));
        }
    }
    ctx.step(t!("Tuning {title}", title = g.title));
    let Some(os) = g.os.as_mut() else { return Err(t!("{title} isn't a Windows installation", title = g.title)) };
    for d in crate::guestsetup::tune(version, os)? {
        ctx.line(d);
    }
    match crate::guestsetup::drivers(version, os) {
        Ok(done) => done.into_iter().for_each(|d| ctx.line(d)),
        Err(e) => ctx.warning(e),
    }
    g.save()?;
    ctx.ui(UiEvent::RefreshApps { select: Some(format!("win:{id}")) });
    Ok(t!("{title} is tuned for Pogue", title = g.title))
}

/// Once the run that installs a Windows ends with it there: it boots as any other from then on, its answer file
/// (with its product key) is deleted, it is tuned for Pogue and gets its drivers, and its icon. What was done, for
/// the log.
pub fn finish_install(g: &mut WinGame) -> Vec<String> {
    let mut out = Vec::new();
    let Some((version, _)) = g.guest_os() else { return out };
    let Some(os) = g.os.as_mut() else { return out };
    if os.install.is_none() || !crate::guestsetup::installed(os) {
        return out;
    }
    if let Some(i) = os.install.take() {
        if !i.files.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&i.files);
        }
    }
    // the folder its setup put it in (Windows/386's WIN386, or one the player typed)
    if let Some((_, windir)) = crate::guestsetup::open_system_dir(os) {
        os.windir = if windir.eq_ignore_ascii_case("windows") { String::new() } else { windir };
    }
    match crate::guestsetup::tune(version, os) {
        Ok(done) => out.extend(done),
        Err(e) => out.push(format!("tuning: {e}")),
    }
    match crate::guestsetup::drivers(version, os) {
        Ok(done) => out.extend(done),
        Err(e) => out.push(format!("drivers: {e}")),
    }
    let found = crate::guestos::Found { version, disk: os.disk.clone(), windir: if os.windir.is_empty() { "WINDOWS".into() } else { os.windir.clone() } };
    let _ = crate::guestos::save_icon(&found, &g.icon());
    if let Err(e) = g.save() {
        out.push(e);
    }
    out
}

/// A whole Windows found in a folder or disk image as a game in the library, in the shared retro prefix (winevdm runs
/// there; Windows' own files are on its disk).
pub fn os_game(found: &crate::guestos::Found, title: &str) -> WinGame {
    let windir = if found.windir.eq_ignore_ascii_case("windows") { String::new() } else { found.windir.clone() };
    let os = crate::guestos::OsSettings { version: Some(found.version), disk: found.disk.clone(), windir, ..Default::default() };
    WinGame { id: new_id(title), title: title.to_string(), exe: found.disk.clone(), prefix: paths::retro_prefix(),
              kind: Some(GameKind::Os(found.version)), os: Some(os), ..Default::default() }
}

/// Whether this wine-pogue can boot a whole Windows: a winevdm with `--boot`, and its 32-bit side (winevdm is 32-bit).
pub fn check_boot(rt: &Runtime) -> Result<(), String> {
    let version = rt.wine_version().unwrap_or_else(|| "?".into());
    if !rt.has_32bit() {
        return Err(t!("Booting Windows needs wine-pogue's 32-bit side, which this wine-pogue ({version}) lacks (the 64-bit only runner?). \
                       It needs wine-pogue: check for updates in Settings.", version));
    }
    let vdm = std::fs::read(rt.lib_wine("i386-windows/winevdm.exe")).unwrap_or_default();
    if !vdm.windows(15).any(|w| w == b"WINEDOSBOX_BOOT") {
        return Err(t!("This wine-pogue ({version}) can't boot a whole Windows yet: update wine-pogue (Settings).", version));
    }
    // (wine-pogue downloads its own when it is needed; no other DOSBox boots them)
    if !Runtime::has_dosbox_download() && Runtime::dosbox().is_none_or(|d| d.file_name() != Some("dosbox-x".as_ref())) {
        return Err(t!("A whole Windows needs DOSBox-X, and wine-pogue has none for ARM64 computers yet: install the DOSBox-X package of your Linux distribution, if it has one.").into());
    }
    Ok(())
}

/// The file Pogue writes to ask a booted Windows to shut down ("shutdown") or to force quit it ("force"), which winevdm
/// reads (WINEDOSBOX_STOP_FILE).
pub fn stop_file(key: &str) -> PathBuf {
    // (the game reads it, and has it by its name)
    let dir = if crate::arcade::is_on() { crate::arcade::play_dir() } else { paths::play_dir() };
    dir.join(format!("{key}.stop"))
}

/// The `--run` mode's work for a whole Windows: `winevdm --boot` with its settings, waited for. Stop asks Windows to
/// shut down (again each time it is asked), and never ends it: Force quit (play::force_stop) does, when the player
/// chooses it.
fn run_os(rt: &Runtime, g: &WinGame, key: &str, session: play::Session) -> play::Outcome {
    let fail = |session: play::Session, e: String| session.failed(127, e, None);
    let Some((version, os)) = g.guest_os() else { return fail(session, t!("{title} isn't a Windows installation", title = g.title)) };
    if !rt.installed() {
        return fail(session, t!("wine-pogue isn't installed: open Pogue once to set it up").into());
    }
    if let Err(e) = check_boot(rt).and_then(|_| check_version(rt, version)) {
        return fail(session, e);
    }
    let installing = os.install.is_some();
    if installing {
        if let Err(e) = check_install(rt) {
            return fail(session, e);
        }
    }
    // a disk image being installed onto is made by its first start
    if !os.disk.exists() && !(installing && version.image_only()) {
        return fail(session, t!("{file} isn't there any more: was it moved?", file = os.disk.display()));
    }
    if version.image_only() && os.disk.is_dir() {
        return fail(session, t!("{title} boots from a hard disk image only", title = g.title));
    }
    let (log, file) = play::new_log(key);
    let note = |lines: &[String]| {
        play::add_to_log(&log, &lines.iter().map(|l| format!("pogue: {l}")).collect::<Vec<_>>());
    };
    // Windows/386 in 386 mode: MS-DOS and its folder on a hard disk image made now, copied back when it ends
    let dos386 = match os.dos.as_ref().filter(|_| crate::dosboot::is_win386(os)) {
        Some(dos) => match crate::dosboot::prepare(&g.id, os, dos) {
            Ok((image, lines)) => {
                note(&lines);
                Some(image)
            }
            Err(e) => return session.failed(1, e, Some(log)),
        },
        None => None,
    };
    let stop = stop_file(key);
    // (the same file for this process, which can't write to it by its name in a visitor's view)
    let to_stop = crate::arcade::layer::real(stop.clone());
    let _ = std::fs::remove_file(&to_stop);
    if !crate::uwp::ready_prefix(rt, &g.prefix) {
        return session.finish(-1, true, Some(log), None, None);
    }
    let mut cmd = wine_command(rt, &g.prefix);
    let logo = crate::covericon::or_own(Some(&g.icon()), &format!("win:{}", g.id), &g.title);
    cmd.envs(crate::play::overlay_env(&g.title, logo.as_deref()));
    cmd.envs(window_env(&g));
    let fullscreen = std::env::var(crate::play::FULLSCREEN_VAR).as_deref() == Ok("1");
    cmd.envs(boot_env(g, version, os, fullscreen));
    if let Some(image) = &dos386 {
        cmd.env("WINEDOSBOX_BOOT_DISK", image);
    }
    cmd.env("WINEDOSBOX_STOP_FILE", &stop);
    // winevdm is 32-bit: Windows' 32-bit folder
    cmd.args(["C:\\windows\\syswow64\\winevdm.exe", "--boot"]).current_dir(install_dir_or_home(g)).stdin(Stdio::null());
    match file.and_then(|f| Some((f.try_clone().ok()?, f))) {
        Some((a, b)) => { cmd.stdout(a).stderr(b); }
        None => { cmd.stdout(Stdio::null()).stderr(Stdio::null()); }
    }
    cmd.process_group(0);
    let net = netlimit::on_wine_pogue(&mut cmd, rt, Net::of(g.net, None, On::Dos), true);
    if !netlimit::server_fits(&g.prefix, net) {
        return fail(session, netlimit::other_level());
    }
    let mut child = match netlimit::spawn(cmd, net) {
        Ok(c) => c,
        Err(e) => return fail(session, netlimit::why(net, &e, || t!("couldn't start Wine: {e}", e))),
    };
    let pgid = child.id() as i32;
    session.started_os(pgid, &g.prefix, rt.wine_bin().join("wineserver"));
    let mut asked = 0;
    let status = loop {
        let stops = play::stop_count();
        if stops != asked {
            asked = stops;
            let _ = std::fs::write(&to_stop, "shutdown");
            session.shutting_down();
        }
        match child.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or(-1),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(250)),
            Err(_) => break -1,
        }
    };
    let _ = std::fs::remove_file(&to_stop);
    let stopped = asked > 0;
    if let Some(image) = &dos386 {
        match crate::dosboot::sync_back(image, &os.disk) {
            Ok(done) => note(&done.into_iter().map(|d| format!("copied back: {d}")).collect::<Vec<_>>()),
            // kept: copied back before its next start
            Err(e) => note(&[format!("couldn't copy back what Windows changed (tried again at its next start): {e}")]),
        }
    }
    if let Some(done) = crate::guestsetup::after_run(os) {
        note(&[done]);
    }
    if installing {
        // installed now: tuned, with its drivers (written to its log)
        if let Some(mut fresh) = load(&g.id) {
            note(&finish_install(&mut fresh));
        }
    }
    let error = (status != 0).then(|| last_error(&log)).flatten();
    session.finish(status, stopped, Some(log), None, error)
}

fn install_dir_or_home(g: &WinGame) -> PathBuf {
    Some(g.install_dir()).filter(|d| d.is_dir()).unwrap_or_else(paths::home)
}

/// The `--run` mode's work for a Windows game: start it, wait for it and everything it started to close, record it.
pub fn run(rt: &Runtime, g: &WinGame, key: &str) -> play::Outcome {
    let session = match play::begin(key, &g.title) {
        Ok(s) => s,
        Err(o) => return o,
    };
    #[cfg(feature = "dev")]
    if let Err(e) = g.only_in_own() {
        return session.failed(127, e, None);
    }
    if g.os.is_some() {
        return run_os(rt, g, key, session);
    }
    let copy = match controllers::player() {
        1 => None,
        _ if !rt.installed() => return session.failed(127, t!("wine-pogue isn't installed: open Pogue once to set it up").into(), None),
        n => match crate::copies::ready(rt, g, n) {
            Ok(g) => Some(g),
            Err(e) => return session.failed(127, e, None),
        },
    };
    let g = copy.as_ref().unwrap_or(g);
    let _held = controllers::hold();
    crate::runtime::wait_for_prefix(&g.prefix);
    let fail = |session: play::Session, e: String| session.failed(127, e, None);
    if let Err(e) = check_32bit(rt, &g.exe, runners::effective(g)) {
        return fail(session, e);
    }
    let host = g.dos.ipx.trim().split(':').next().unwrap_or_default();
    if g.kind() != GameKind::Windows && host.parse::<std::net::Ipv4Addr>().is_ok_and(|a| a.is_private() || a.is_link_local()) {
        if let Some(why) = netlimit::too_far(&g.title, Net::of(g.net, None, On::Dos)) {
            return fail(session, why);
        }
    }
    if !g.exe.is_file() {
        return fail(session, t!("{file} isn't there any more: was the game moved or uninstalled?", file = g.exe.display()));
    }
    let (log, file) = play::new_log(key);
    let mut managed = false;
    let runner = runners::effective(g);
    // (it stays on this one; in an arcade nothing of a session is kept)
    if g.runner == Runner::Default && g.began_on.is_none() && g.kind() == GameKind::Windows && !crate::arcade::is_on() {
        if let Some(mut now) = load(&g.id) {
            now.began_on = Some(runner.family().map_or(OURS, Family::key).into());
            if let Err(e) = now.save() {
                eprintln!("pogue: {e}");
            }
        }
    }
    if let Some(f) = runners::chosen(g).filter(|_| runner == Runner::WinePogue) {
        eprintln!("pogue: {} isn't here for {}: it runs with wine-pogue", f.name(), g.title); // not translated: for the log
    }
    // (another family has a prefix of its own)
    let home = match runner {
        Runner::Other(f) => {
            let home = runners::prefix::home(f, &g.prefix);
            // (the game's own comes first: it is where its files and saves are kept)
            if !g.prefix.join("system.reg").exists() && rt.installed() {
                if let Err(e) = make_prefix(&Ctx::quiet(), rt, &g.prefix, Runner::WinePogue, true) {
                    return fail(session, e);
                }
            }
            if !cd_images(g).is_empty() && rt.installed() {
                cd_drive(rt, &g.prefix);
            }
            if let Err(e) = home.ready(f) {
                return fail(session, e);
            }
            Some(home)
        }
        _ => None,
    };
    let prefix = home.as_ref().map_or_else(|| g.prefix.clone(), Home::prefix);
    let wrap = || {
        let mut wrap: Vec<String> = Vec::new();
        if g.mangohud && util::have("mangohud") { wrap.push("mangohud".into()) }
        if g.gamemode && !crate::arcade::keeper::instead(true) && util::have("gamemoderun") { wrap.push("gamemoderun".into()) }
        wrap
    };
    let mut cmd = match runner {
        Runner::WinePogue | Runner::Default => {
            if !rt.installed() {
                return fail(session, t!("wine-pogue isn't installed: open Pogue once to set it up").into());
            }
            if !crate::uwp::ready_prefix(rt, &g.prefix) {
                return session.finish(-1, true, Some(log), None, None);
            }
            let _ = install_d3d(None, rt, &g.prefix);
            managed = crate::vcredist::install_for(rt, &g.exe, &g.prefix, &g.directx);
            if !managed && crate::vcredist::own_dotnet(&g.exe) {
                managed = true;
                // (the update Wine would make at this start asks to install Mono, with .NET not turned off)
                if crate::runtime::is_behind(rt, &g.prefix) {
                    crate::runtime::update_prefix(rt, &g.prefix);
                }
            }
            let mut wrap = wrap();
            wrap.push(rt.wine_bin().join("wine").to_string_lossy().to_string());
            let mut c = Command::new(&wrap[0]);
            c.args(&wrap[1..]);
            wine_env(&mut c, rt, &g.prefix);
            c
        }
        Runner::Umu => {
            let Some(umu) = umu() else { return fail(session, t!("umu-run isn't installed (it comes with Lutris, or as the umu-launcher package)").into()) };
            let mut wrap = wrap();
            wrap.push(umu.to_string_lossy().to_string());
            let mut c = Command::new(&wrap[0]);
            c.args(&wrap[1..]);
            umu_env(&mut c, &g.prefix);
            c
        }
        Runner::Other(f) => {
            let open: Vec<PathBuf> = [g.install_dir(), g.workdir()].into_iter().chain(cd_images(g).iter().filter_map(|i| i.parent().map(Path::to_path_buf))).collect();
            match runners::command(f, home.as_ref().expect("made above"), &wrap(), &open) {
                Ok(c) => c,
                Err(e) => return fail(session, e),
            }
        }
    };
    if managed {
        // a .NET program: Wine Mono is in its prefix now, or it has a .NET of its own
        cmd.env("WINEDLLOVERRIDES", if rt.has_web() { "winemenubuilder.exe=d" } else { "winemenubuilder.exe=d;mshtml=d" });
    }
    let logo = crate::covericon::or_own(Some(&g.icon()), &format!("win:{}", g.id), &g.title);
    cmd.envs(crate::play::overlay_env(&g.title, logo.as_deref()));
    cmd.envs(window_env(&g));
    let fullscreen = std::env::var(crate::play::FULLSCREEN_VAR).as_deref() == Ok("1");
    let images: Vec<String> = cd_images(&g).iter().map(|p| p.to_string_lossy().to_string()).filter(|p| !p.contains(';')).collect();
    cmd.envs(play_env(g, fullscreen, &images));
    if g.exe.extension().map(|e| e.eq_ignore_ascii_case("bat")).unwrap_or(false) {
        cmd.args(["cmd", "/c"]);
    }
    let seen = |p: PathBuf| home.as_ref().map_or_else(|| p.clone(), |h| h.seen(&p));
    cmd.arg(seen(g.exe.clone())).args(split_args(&g.args)).current_dir(seen(g.workdir())).stdin(Stdio::null());
    match file.and_then(|f| Some((f.try_clone().ok()?, f))) {
        Some((a, b)) => { cmd.stdout(a).stderr(b); }
        None => { cmd.stdout(Stdio::null()).stderr(Stdio::null()); }
    }
    // a Windows game installed from a disc: its disc in the prefix's CD drive (D:) while it plays, taken out after
    let _disc = match (g.kind(), runner, cd_images(&g).first()) {
        (GameKind::Windows, Runner::WinePogue | Runner::Other(_), Some(image)) => {
            if home.is_none() {
                cd_drive(rt, &g.prefix);
            }
            match crate::iso::insert_disc(&prefix, image, &g.title) {
                Ok(d) => Some(d),
                Err(e) => return fail(session, e),
            }
        }
        _ => None,
    };
    cmd.process_group(0);
    let run = std::process::id() as i32;
    cmd.env(play::GAME_VAR, run.to_string());
    let net = Net::of(g.net, None, On::with(g, runner));
    let net = match runner {
        Runner::WinePogue | Runner::Default => netlimit::on_wine_pogue(&mut cmd, rt, net, g.kind() != GameKind::Windows),
        // (what it runs games in is only there after its first start, and it looks for a newer one at each)
        Runner::Umu if net != Net::Internet => {
            if !umu_has_runtime() {
                return fail(session, t!("umu-run still has to download what it runs games in. Start the game once with \"Internet\" as its network setting, then limit it.").into());
            }
            cmd.env("UMU_RUNTIME_UPDATE", "0");
            net
        }
        _ => net,
    };
    if !netlimit::server_fits(&prefix, net) {
        return fail(session, netlimit::other_level());
    }
    let mut child = match netlimit::spawn(cmd, net) {
        Ok(c) => c,
        Err(e) => return fail(session, netlimit::why(net, &e, || t!("couldn't start Wine: {e}", e))),
    };
    let pgid = child.id() as i32;
    match runner {
        Runner::WinePogue | Runner::Default => session.started(pgid, Some(&prefix), Some(rt.wine_bin().join("wineserver"))),
        Runner::Umu => session.started(pgid, Some(&prefix), None),
        // (Proton's runs in a container)
        Runner::Other(f) => session.started(pgid, Some(&prefix), runners::wineserver(f).filter(|_| f == Family::Wine)),
    }
    let mut closing = play::Closing::default();
    // (closing DOSBox's window saves nothing in a DOS game)
    let ask = || g.kind() != GameKind::Dos && play::ask_to_close(pgid, &prefix);
    let stop_all = |rt: &Runtime| {
        if play::end_beside_others(run, pgid, &prefix) {
            return;
        }
        unsafe { libc::kill(-pgid, libc::SIGTERM) };
        match runner {
            Runner::Other(f) => home.iter().for_each(|h| runners::kill(f, h)),
            Runner::WinePogue | Runner::Default => rt.kill_prefix(&g.prefix),
            Runner::Umu => {
                let m = procs::Matcher { prefix: Some(g.prefix.clone()), ..Default::default() };
                procs::signal(&m.find(&procs::scan()), libc::SIGKILL);
            }
        }
    };
    let status = loop {
        if closing.end_now(&session, ask) {
            stop_all(rt);
        }
        match child.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or(-1),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(250)),
            Err(_) => break -1,
        }
    };
    // a launcher that starts the game and exits: the game runs on in the prefix until it closes. Once its own processes
    // are gone the library shows Play again, while the prefix shuts down (wineserver -w, below)
    if !closing.ended() && runner == Runner::WinePogue {
        play::wait_game_gone(pgid, || {
            if closing.end_now(&session, ask) {
                stop_all(rt);
            }
        });
        session.game_exited();
    }
    if !closing.ended() {
        let mut left = play::LeftToOthers::default();
        wait_prefix(rt, &prefix, runner, Some(&mut || closing.end_now(&session, ask) || left.now(run, pgid, &prefix)));
        if closing.ended() {
            stop_all(rt);
        }
    }
    if let Some(h) = &home {
        h.settle();
    }
    let stopped = play::stop_requested();
    let error = (!stopped && status != 0).then(|| last_error(&log)).flatten();
    session.finish(status, stopped, Some(log), None, error)
}

/// The variables a Windows, Windows 3.x or DOS game starts with: its options, its CD `images` and its own lines.
pub(crate) fn play_env(g: &WinGame, fullscreen: bool, images: &[String]) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = Vec::new();
    let mut set = |k: &str, v: String| env.push((k.to_string(), v));
    if g.dxvk_hud {
        set("DXVK_HUD", "fps".into());
    }
    // a DOS game's DOSBox settings (its own environment variables below still win)
    if g.kind() == GameKind::Dos {
        for (k, v) in g.dos.env() {
            // started from a fullscreen library: fullscreen whatever the game's own "Start in a window" says
            if fullscreen && k == "WINEDOSBOX_WINDOWED" {
                continue;
            }
            set(k, v);
        }
    }
    if g.kind() != GameKind::Dos {
        set("WINE_POINTER", g.pointer.key().into());
    }
    if let Some(v) = g.title_bar.var().filter(|_| g.kind() == GameKind::Windows) {
        set("WINE_OVERLAY_BAR", v.into());
    }
    if g.real_steam && g.kind() == GameKind::Windows {
        set("WINE_UWP_STEAM_FAKE", "0".into());
    }
    let colors256 = g.colors256 && g.kind() == GameKind::Windows;
    if colors256 {
        // drawn for a 640x480 screen in 256 colours (Myst32): a palette display, the mode change it asks for accepted
        // without changing the screen, and its window scaled up as a whole as a Windows 3.x game's, full screen
        set("WINE_256COLORS", "1".into());
        set("WINE_SCALE_GAME", "1".into());
        set("WINE_EMULATE_MODESET", "2".into());
        set("WINE_WIN16_FULLSCREEN", "1".into());
        if let Some(zoom) = g.zoom {
            set("WINE_WIN16_ZOOM", format!("{zoom}"));
        }
    }
    if let Some(v) = g.winver.as_deref().filter(|v| crate::knownapps_schema::WINVER.iter().any(|(k, _)| k == v)) {
        set("WINE_WINVER", v.into());
        // a game of Windows 95, 98 or ME may ask for a screen mode the screen lacks: emulated, its picture scaled
        if matches!(v, "win95" | "win98" | "winme") && !colors256 {
            set("WINE_EMULATE_MODESET", "1".into());
        }
    }
    // full screen unless the game starts in a window (a full screen library starts it full screen whatever it says)
    if g.kind() == GameKind::Win3x {
        if fullscreen || !g.windowed {
            set("WINE_WIN16_FULLSCREEN", "1".into());
        }
        if let Some(keep) = g.keep_size {
            set("WINE_WIN16_SCALE", if keep { "1" } else { "0" }.into());
        }
        if let Some(zoom) = g.zoom {
            set("WINE_WIN16_ZOOM", format!("{zoom}"));
        }
    }
    if matches!(g.kind(), GameKind::Dos | GameKind::Win3x) {
        if !images.is_empty() {
            set("WINE_CD_IMAGE", images.join(";"));
        }
        let map = pad_map_env(&g.controls);
        if !map.is_empty() {
            set("WINE_PAD_MAP", map);
        }
    }
    env.extend(own_env(&g.env));
    env
}

/// A game's "other environment variables" lines.
fn own_env(lines: &str) -> Vec<(String, String)> {
    lines.lines().filter_map(|line| line.trim().split_once('=')).filter_map(|(k, v)| {
        let k = k.trim().trim_start_matches("export ").trim();
        (!k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then(|| (k.to_string(), v.trim().to_string()))
    }).collect()
}

/// The variables a booted Windows starts with (without its stop file).
pub(crate) fn boot_env(g: &WinGame, version: crate::guestos::OsVersion, os: &crate::guestos::OsSettings, fullscreen: bool) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = os.env(version).into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let mut set = |k: &str, v: String| env.push((k.to_string(), v));
    if g.dos.shader.trim().is_empty() {
        set("WINEDOSBOX_SHADER", OS_SHADER.into());
    }
    // 3.x's VGA driver (setup, and its first start) froze the picture in step with the display (X11), and NT 3.x's S3
    // driver left most of it undrawn; 3.0 has only its VGA driver, which froze its desktop half drawn
    let unsynced = matches!(version, crate::guestos::OsVersion::WinNt31 | crate::guestos::OsVersion::WinNt351 | crate::guestos::OsVersion::Win30);
    if (!version.image_only() && os.install.is_some()) || unsynced {
        set("WINEDOSBOX_VSYNC", "0".into());
    }
    for (k, v) in g.dos.env() {
        // the look and window only: the PC is the Windows' own
        if (k == "WINEDOSBOX_WINDOWED" && fullscreen) || matches!(k, "WINEDOSBOX_IPX" | "WINE_WIN16_FRAME" | "WINEDOSBOX_JOYSTICK") {
            continue;
        }
        set(k, v);
    }
    let images: Vec<String> = g.cd_image.split(';').map(str::trim).filter(|s| !s.is_empty() && !s.contains(';')).map(String::from).collect();
    if !images.is_empty() {
        set("WINE_CD_IMAGE", images.join(";"));
    }
    let map = pad_map_env(&g.controls);
    if !map.is_empty() {
        set("WINE_PAD_MAP", map);
    }
    env.extend(own_env(&g.env));
    env
}

/// The prefix's D: is a CD drive for Wine (the drive type installers and games check), set once.
pub(crate) fn cd_drive(rt: &Runtime, prefix: &Path) {
    let set = std::fs::read_to_string(prefix.join("user.reg")).is_ok_and(|r| r.contains("\"d:\"=\"cdrom\""));
    if set {
        return;
    }
    let mut c = Command::new(rt.wine_bin().join("wine"));
    c.args(["reg", "add", "HKCU\\Software\\Wine\\Drives", "/v", "d:", "/d", "cdrom", "/f"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    wine_env(&mut c, rt, prefix);
    let _ = c.status();
}

/// The likeliest reason in a Wine log for a game that didn't start.
fn last_error(log: &Path) -> Option<String> {
    let text = play::read_log(log)?;
    text.lines().rev().map(str::trim).find(|l| {
        let l = l.to_lowercase();
        l.contains("could not load") || l.contains("not found") || l.contains("cannot find") || l.starts_with("err:")
            || l.starts_with("winevdm:")
    }).map(|l| l.chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn dos_names() {
        let n = |s: &str| super::dos_name(std::ffi::OsStr::new(s));
        assert_eq!(n("disk1").as_deref(), Some("DISK1"));
        assert_eq!(n("SETUP.EXE").as_deref(), Some("SETUP.EXE"));
        assert_eq!(n("Windows Entertainment Pack"), None);
        assert_eq!(n("longername1"), None);
        assert_eq!(n("a.b.c"), None);
        assert_eq!(n(".hidden"), None);
    }

    /// What detect finds in a prefix an installer ran in, its state before taken as everything older than SINCE (a
    /// Unix time): POGUE_PREFIX=<prefix> SINCE=<time> cargo test -- --ignored detect_in_prefix --nocapture
    #[test]
    #[ignore]
    fn detect_in_prefix() {
        let prefix = std::path::PathBuf::from(std::env::var("POGUE_PREFIX").expect("POGUE_PREFIX"));
        let since: u64 = std::env::var("SINCE").expect("SINCE").parse().unwrap();
        let born = |p: &std::path::Path| p.metadata().and_then(|m| m.created()).map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()).unwrap_or(0);
        let mut before = super::snapshot(&prefix);
        before.links.retain(|l| born(l) < since);
        before.top.retain(|t| born(t) < since);
        for p in super::detect(&prefix, &before) {
            println!("{} | {} | {}", p.name, p.exe.display(), p.how);
        }
    }

    use super::*;

    #[test]
    fn a_moved_program_takes_its_working_folder() {
        let mut g: WinGame = serde_json::from_str(r#"{"id":"x","title":"X","exe":"/g/old/bin/x.exe","workdir":"/g/old/bin/data","args":"-w"}"#).unwrap();
        let (old, new) = (PathBuf::from("/g/old/bin/x.exe"), PathBuf::from("/g/new/x.exe"));
        assert!(moved_to(&mut g, &old, &new));
        assert_eq!((&g.exe, g.workdir.as_deref()), (&new, Some(Path::new("/g/new/data"))));
        // one that was given another program meanwhile keeps it
        assert!(!moved_to(&mut g, &old, Path::new("/g/else/x.exe")));
        assert_eq!(g.exe, new);
    }

    #[test]
    fn dos_settings_env() {
        assert!(DosSettings::default().env().is_empty());
        let d = DosSettings { cycles: " auto 4000 limit 80000\n".into(), shader: "none".into(), windowed: true, ipx: "10.0.0.2:213".into(), system_frame: true, no_vsync: false, keys_only: true };
        assert_eq!(d.env(), vec![("WINEDOSBOX_CYCLES", "auto 4000 limit 80000".to_string()), ("WINEDOSBOX_SHADER", "none".into()),
                                 ("WINEDOSBOX_WINDOWED", "1".into()), ("WINEDOSBOX_IPX", "10.0.0.2:213".into()), ("WINE_WIN16_FRAME", "system".into()),
                                 ("WINEDOSBOX_JOYSTICK", "0".into())]);
        // a game saved before DOS settings existed loads with the defaults
        let g: WinGame = serde_json::from_str(r#"{"id":"x","title":"X","exe":"/x.exe"}"#).unwrap();
        assert_eq!(g.dos, DosSettings::default());
    }

    #[test]
    fn pad_map_chords() {
        let mut c = std::collections::BTreeMap::new();
        c.insert("a".to_string(), "ctrl+alt".to_string());
        c.insert("y".to_string(), "enter+alt".to_string());
        c.insert("b".to_string(), "ctrl+".to_string()); // an empty key: not passed on
        c.insert("x".to_string(), "space".to_string());
        assert_eq!(pad_map_env(&c), "a=ctrl+alt x=space y=enter+alt");
    }

    #[test]
    fn args() {
        assert_eq!(split_args("-windowed \"C:\\Program Files\\x\" 'a b' c\\ d"),
                   vec!["-windowed", "C:\\Program Files\\x", "a b", "c d"]);
        assert_eq!(split_args(""), Vec::<String>::new());
        assert_eq!(split_args("\"\""), vec![""]);
    }

    #[test]
    fn helpers_and_titles() {
        assert!(is_helper(Path::new("/g/unins000.exe")));
        assert!(is_helper(Path::new("/g/_CommonRedist/x/game.exe")) || is_helper(Path::new("/g/_commonredist/x/game.exe")));
        assert!(!is_helper(Path::new("/g/Max Payne 3/MaxPayne3.exe")));
        assert_eq!(title_from_exe(Path::new("/g/Northgard/Northgard.exe")), "Northgard");
        assert_eq!(title_from_exe(Path::new("/g/Cult of the Lamb/game.exe")), "Cult of the Lamb");
        assert!(looks_like_installer(Path::new("/d/setup_witcher_3.exe")));
        assert!(!looks_like_installer(Path::new("/d/witcher3.exe")));
    }

    #[test]
    fn install_dirs() {
        let g = WinGame { prefix: "/p".into(), exe: "/p/drive_c/Program Files/Studio/Game/bin/x.exe".into(), ..Default::default() };
        assert_eq!(g.install_dir(), PathBuf::from("/p/drive_c/Program Files/Studio"));
        assert_eq!(title_from_folder(Path::new("/g/Doom (1993)(Id Software)(Rev)")), "Doom");
        assert_eq!(title_from_folder(Path::new("/g/Commander Keen 4 Secret Of The Oracle (1991)(Apogee Software Ltd)")), "Commander Keen 4 Secret Of The Oracle");
        assert_eq!(title_from_folder(Path::new("/g/Tyrian [v2.1]")), "Tyrian");
        assert_eq!(title_from_folder(Path::new("/g/(Untitled)")), "(Untitled)");
        assert_eq!(installer_only(&["/g/omf/install.exe".into()]), Some(PathBuf::from("/g/omf/install.exe")));
        assert_eq!(installer_only(&["/g/omf/install.exe".into(), "/g/omf/omf.exe".into()]), None);
        assert_eq!(installer_only(&["/g/x/uninstall.exe".into()]), None);
        assert!(is_helper(Path::new("/g/omf/DOS4GW.EXE")) && is_helper(Path::new("/g/omf/ORDER.EXE")) && !is_helper(Path::new("/g/omf/OMF.EXE")));
        assert!(!is_helper(Path::new("/g/x/BORDER.EXE")));
        let d = std::env::temp_dir().join(format!("pogue-test-stunts-{}", std::process::id())).join("Stunts 1.1 (1990)(Broderbund Software Inc)");
        std::fs::create_dir_all(&d).unwrap();
        for (n, len) in [("load.exe", 20829), ("setup.exe", 15065), ("st.com", 208), ("stunts.com", 758), ("stunts_k.exe", 5411)] {
            std::fs::write(d.join(n), vec![0u8; len]).unwrap();
        }
        let names: Vec<String> = programs_in(&d).iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(names[0], "stunts.com");
        assert_eq!(names.last().unwrap(), "setup.exe");
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
        let g = WinGame { prefix: "/p".into(), exe: "/p/drive_c/Games/Max Payne 3/x.exe".into(), ..Default::default() };
        assert_eq!(g.install_dir(), PathBuf::from("/p/drive_c/Games/Max Payne 3"));
        let g = WinGame { prefix: "/p".into(), exe: "/home/u/Games/Thing/x.exe".into(), ..Default::default() };
        assert_eq!(g.install_dir(), PathBuf::from("/home/u/Games/Thing"));
    }

    #[test]
    fn real_steam_turns_the_offline_one_off() {
        let g = WinGame { exe: "/g/x/game.exe".into(), ..Default::default() };
        // the title bar: wine-pogue's own way, and turned off
        let bar = |g: &WinGame| play_env(g, false, &[]).into_iter().find(|(k, _)| k == "WINE_OVERLAY_BAR").map(|(_, v)| v);
        assert_eq!((bar(&g), bar(&WinGame { title_bar: crate::apps::TitleBar::Off, ..g.clone() })), (None, Some("0".into())));
        assert!(!play_env(&g, false, &[]).iter().any(|(k, _)| k == "WINE_UWP_STEAM_FAKE"));
        let g = WinGame { real_steam: true, ..g };
        assert!(play_env(&g, false, &[]).contains(&("WINE_UWP_STEAM_FAKE".to_string(), "0".to_string())));
    }
}
