//! .pogue bundles: games copied from one computer's Pogue to another's, with their names, pictures, options and
//! controller layouts, as they were set up. A bundle is a zip file:
//!
//! ```text
//! pogue.json                 the manifest (Manifest): what is in it
//! folders/<n>/...            a Windows, Windows 3.x or DOS game's folder (shared by the games of one folder)
//! games/<id>/game.json       a Windows game's settings (wingames::WinGame), its paths relative to its folder
//! games/<id>/icon.png        its pictures (cover.png, wide.png), as the library showed them
//! store/<package>/package/   a Store app's package folder (with AppxManifest.xml)
//! store/<package>/settings.env  its options (the settings file Pogue keeps for it)
//! store/<package>/data/      its saves (its folder under AppData\Local\Packages)
//! store/<package>/known.json what Pogue's list of games put in for it
//! ```
//!
//! A console's game has its folder, or its files in one, in folders/<n>/, and what is on the console's own hard disk
//! (updates, extra content, or the game itself) in games/<n>/disk/, as in the runner's data folder; how it is set up is in
//! games/<n>/options.json. A whole Windows installation has its disk image, or its drive C, in folders/<n>/.
//! store/<package>/addons.json is what the Store said about a Store app's add-ons.
//!
//! A game installed into a prefix (C:\Program Files\<Game>) goes back to the same place in Pogue's prefix on the other
//! computer (Windows 3.x and DOS games: the one they share); a game in a folder of its own goes into the folder of games. Nothing
//! is replaced there: a folder already taken gets a number. Only the game's own folder travels, not the rest of its
//! prefix (the registry, other programs).
use crate::apps::App;
use crate::jobs::{Ctx, UiEvent};
use crate::runtime::Runtime;
use crate::wingames::{self, GameKind, Runner, WinGame};
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

pub(crate) mod clean;

pub const EXTENSION: &str = "pogue";
const MANIFEST: &str = "pogue.json";
const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Manifest {
    pub format: u32,
    /// The Pogue that made it ("Pogue 0.9.0").
    pub made_by: String,
    pub folders: Vec<Folder>,
    pub games: Vec<Item>,
    /// A wine-pogue runner for an older Pogue without it (over the network): its folder here, at runners/<kind>.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner: Option<Part>,
    /// The same with wine-pogue's DOSBox-X.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dosbox: Option<Part>,
}

/// Something sent beside the games: where it is in the bundle, what it is, how big.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Part {
    pub dir: String,
    /// A runner's type (wine-pogue; an older Pogue's may be gecko, normal or 64only).
    pub kind: String,
    pub version: String,
    pub size: u64,
}

/// A game's folder.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Folder {
    /// Where it is in the bundle ("folders/0/").
    pub dir: String,
    /// Its name (the folder made for it in the folder of games).
    pub name: String,
    /// Its place inside a prefix's C: drive ("Program Files/Game"), for a game installed in one.
    pub drive_c: Option<String>,
    pub size: u64,
    /// It is the game's whole prefix (a prefix of its own), its paths relative to it: it goes into a folder of its own,
    /// its Windows user's folder (`user`, the sending computer's) renamed for this one's, and the sending computer's home
    /// folder (`home`) in its registry made this one's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub prefix: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
}

/// A Windows game's saves folder.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Saves {
    /// Where it is in the bundle ("games/<id>/saves/0/").
    pub dir: String,
    /// Its place in the Windows user's folder ("AppData/Roaming/Studio/Game").
    pub place: String,
    pub size: u64,
    /// Its newest file's time (seconds since 1970).
    pub newest: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Item {
    /// windows, win3x, dos, system (a whole Windows installation), store or console.
    pub kind: String,
    pub title: String,
    /// The game's id in the library it came from (a Store app's: its package name).
    pub id: String,
    /// Where it is in the bundle ("games/<id>/", "store/<package>/").
    pub dir: String,
    /// A Windows game's folder (an index in `folders`).
    pub folder: Option<usize>,
    /// A Store app's package name and version.
    pub package: Option<String>,
    pub version: Option<String>,
    /// A console's game (kind "console"): which console, and its file in its folder ("" when the folder is the game).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub console: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file: String,
    /// What it was made for, as its runner says it ("wii"), when the console plays the games of several.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    /// `file` is on the console's own hard disk (games/<n>/disk/).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub on_disk: bool,
    /// The player gave it this name.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub renamed: bool,
    /// Bytes it takes (its folder's included).
    pub size: u64,
    /// A Windows game's saves folders (sent over the network when asked for). A Store app's are its data/ folder.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub saves: Vec<Saves>,
    /// A console's game's saves and saved states (sent over the network when asked for).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
}

/// What a player reached in a console's game, in the folder saves/ of its own, laid out as in the console's data folder.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Progress {
    pub size: u64,
    /// Its newest file's time (seconds since 1970).
    pub newest: u64,
    /// The version of the console's runner there: only that one can load its saved states.
    pub made_with: String,
}

impl Item {
    /// The console whose game it is, if Pogue knows it.
    pub fn console(&self) -> Option<crate::consoles::Console> {
        self.console.as_deref().and_then(crate::others::Source::from_key).and_then(crate::consoles::Console::of)
    }

    /// The console's folder it goes into (gamesdir.rs). `g`: a Windows game's settings, if they were read.
    pub fn place(&self, g: Option<&WinGame>) -> Option<&'static str> {
        use crate::gamesdir;
        match self.kind.as_str() {
            "console" => gamesdir::of_console(self.console()?, &self.system, &self.file),
            "store" => Some(gamesdir::STORE),
            "win3x" => Some(gamesdir::WINDOWS_3X),
            "dos" => Some(gamesdir::DOS),
            "system" => g.map(|g| gamesdir::of_windows(g.kind())),
            _ => Some(gamesdir::WINDOWS),
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self.kind.as_str() {
            "console" => self.console().map_or(n!("Game"), |c| c.source().label()),
            "store" => n!("Store app"),
            "win3x" => n!("Windows 3.x game"),
            "dos" => n!("DOS game"),
            "system" => n!("Whole Windows installation"),
            _ => n!("Windows game"),
        }
    }
}

pub fn is_bundle(p: &Path) -> bool {
    p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// Can this game go in a bundle? Windows games Pogue set up and Store apps (not another launcher's games).
pub fn can_bundle(a: &App) -> bool {
    !a.broken() && (a.is_uwp() || a.other_source() == Some(crate::others::Source::Windows))
}

/// Can it be saved as a .pogue file? Those, and consoles' games that are on a disc or in a file.
pub fn can_export(a: &App) -> bool {
    can_bundle(a) || !a.broken() && console_game(a).is_some_and(|(c, k)| can_travel(c, &k).is_ok())
}

/// Can its saves be sent without it?
pub fn has_saves_to_send(a: &App) -> bool {
    can_bundle(a) || !a.broken() && console_game(a).is_some_and(|(c, k)| saves_stay(c, &k, a.id().split_once(':').map_or("", |i| i.1)).is_empty())
}

/// Why a console's game's saves aren't sent, for `why_saves_stay`. Empty: they are.
fn saves_stay(c: crate::consoles::Console, k: &crate::consoles::Known, id: &str) -> &'static str {
    use crate::consoles::Console;
    let chosen = |set: &str, value: &str| crate::consoles::Options::load(c, id).set.get(set).is_some_and(|v| v == value);
    if chosen("memory_cards", "shared") || chosen("memory_card", "shared") {
        "card"
    } else if c == Console::Xbox360 || c == Console::Linux && !chosen("home", "own") || !c.runner().names_folders(k) {
        // (an Xbox 360's are in the folder of a player's profile, which is another one on every computer)
        "here"
    } else {
        ""
    }
}

/// The same of a game in the library.
pub fn saves_that_stay(a: &App) -> &'static str {
    console_game(a).map_or("", |(c, k)| saves_stay(c, &k, a.id().split_once(':').map_or("", |i| i.1)))
}

/// Whether a console's game in the library (by its id there) has its saves where Pogue doesn't put any.
pub(crate) fn keeps_saves_elsewhere(id: &str) -> bool {
    id.split_once(':').and_then(|(s, id)| {
        let c = crate::consoles::Console::of(crate::others::Source::from_key(s)?)?;
        Some(saves_stay(c, &c.known(id)?, id) == "here")
    }).unwrap_or(false)
}

/// What the player is told of it.
pub fn why_saves_stay(why: &str) -> Option<&'static str> {
    match why {
        "card" => Some(n!("Its saves aren't sent: they are on the memory card that all games share.")),
        "here" => Some(n!("Its saves aren't sent: Pogue can't move them to another computer.")),
        _ => None,
    }
}

/// How a game goes to arcade mode's stations: whether with all that its installer did (None: that isn't a question for it),
/// and why it can't. None for a game that is another launcher's.
pub fn for_stations(a: &App) -> Option<(Option<bool>, Option<String>)> {
    if let Some((c, k)) = console_game(a) {
        return Some((None, can_travel(c, &k).err()));
    }
    if !can_bundle(a) {
        return None;
    }
    match a.id().strip_prefix("win:").and_then(wingames::load) {
        Some(g) if g.os.is_some() => Some((None, system_disk(&g).err())),
        Some(g) => Some((Some(own_prefix(&g)), None)),
        None => Some((Some(true), None)),
    }
}

/// Whether it is a whole Windows of its own.
pub fn is_system(a: &App) -> bool {
    a.id().strip_prefix("win:").and_then(wingames::load).is_some_and(|g| g.os.is_some())
}

/// Bytes a game takes, about.
pub fn size(a: &App) -> u64 {
    let of = |p: &Path| if p.is_dir() { crate::sizes::folder_size(p) } else { p.metadata().map_or(0, |m| m.len()) };
    if let Some((c, k)) = console_game(a) {
        let disk: u64 = c.goes_along(&k).iter().map(|a| a.size()).sum();
        return disk + if is_inside(c, &k) {
            0
        } else if let Some(d) = k.path.is_dir().then_some(&k.path).or(linux_folder(c, &k).as_ref()) {
            of(d)
        } else {
            game_files(&k).iter().map(|(p, _)| of(p)).sum()
        };
    }
    match a.id().strip_prefix("win:").and_then(wingames::load) {
        Some(g) if g.os.is_some() => of(&g.os.unwrap_or_default().disk),
        Some(g) => of(&if own_prefix(&g) { g.prefix.clone() } else { game_root(&g) }),
        None => of(&a.app_dir),
    }
}

/// Another text once the game's files, or how it is set up, are no longer as they were.
pub fn changed(a: &App) -> String {
    let (mut files, mut set) = (Vec::new(), vec![crate::arcade::contents::title(a)]);
    if let Some((c, k)) = console_game(a) {
        files.extend(c.goes_along(&k).into_iter().map(|a| a.file));
        if !is_inside(c, &k) {
            match k.path.is_dir().then(|| k.path.clone()).or_else(|| linux_folder(c, &k)) {
                Some(d) => files.push(d),
                None => files.extend(game_files(&k).into_iter().map(|(p, _)| p)),
            }
        }
        let options = a.id().split_once(':').and_then(|(_, id)| crate::consoles::Options::changed(c, id));
        set.extend(options.and_then(|o| serde_json::to_string(&o).ok()));
    } else if let Some(g) = a.id().strip_prefix("win:").and_then(wingames::load) {
        // (what Wine itself writes in the prefix at each start isn't looked at)
        files.push(g.os.as_ref().map_or_else(|| game_root(&g), |os| os.disk.clone()));
        files.extend([g.icon(), g.cover(), g.wide()]);
        set.extend(serde_json::to_string(&g).ok());
    } else {
        files.push(a.app_dir.clone());
        set.extend(std::fs::read_to_string(&a.settings_file).ok());
    }
    let newest = files.iter().map(|f| crate::sizes::newest_in(f)).max().unwrap_or(0);
    format!("{newest}-{}", &crate::github::sha256_of(set.join("\n").as_bytes())[..8])
}

/// A console's game, and what is known of it.
pub(crate) fn console_game(a: &App) -> Option<(crate::consoles::Console, crate::consoles::Known)> {
    let g = a.other.as_ref()?;
    let c = crate::consoles::Console::of(g.source)?;
    Some((c, c.known(g.native_id())?))
}

/// Whether a game is on the console's own hard disk.
pub(crate) fn is_inside(c: crate::consoles::Console, k: &crate::consoles::Known) -> bool {
    std::fs::canonicalize(c.own_data()).ok().is_some_and(|d| std::fs::canonicalize(&k.path).is_ok_and(|p| p.starts_with(d)))
}

/// The folder of a Linux game that isn't one file: the one that was added, if that can only be the game's.
pub(crate) fn linux_folder(c: crate::consoles::Console, k: &crate::consoles::Known) -> Option<PathBuf> {
    if c != crate::consoles::Console::Linux || k.kind == "appimage" {
        return None;
    }
    let d = k.within.clone().filter(|d| k.path.starts_with(d) && d.components().count() > 2)?;
    let home = paths::home();
    let settings = crate::settings::Settings::load();
    let shared = [home.clone(), home.join("Desktop"), paths::downloads(), paths::games_root()].into_iter()
        .chain(crate::gamesdir::shared_of(&settings)).chain(settings.library_folders);
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (d, home) = (real(&d), real(&home));
    let too_wide = home.starts_with(&d) || shared.into_iter().any(|s| real(&s) == d);
    (!too_wide).then_some(d)
}

/// Whether a console's game can go to another computer, or why it can't.
fn can_travel(c: crate::consoles::Console, k: &crate::consoles::Known) -> Result<(), String> {
    use crate::consoles::Console;
    if c == Console::Ps3 && crate::ps3::has_key(&c.own_data(), k) {
        return Err(t!("It needs the licence or key it has on this computer, which isn't sent").into());
    }
    if is_inside(c, k) || ["installed", "package"].contains(&k.kind.as_str()) {
        let along = c.goes_along(k);
        if !along.iter().any(|a| a.file.starts_with(&k.path)) {
            return Err(t!("It is installed on the console, and only games on a disc or in a file can be sent").into());
        }
    }
    if c == Console::Linux && k.kind != "appimage" && !k.path.is_dir() && linux_folder(c, k).is_none() {
        return Err(t!("Pogue only knows its program: add the game's whole folder, and it can be sent").into());
    }
    Ok(())
}

/// The disk of a whole Windows installation, if it can go to the owner's other computers.
fn system_disk(g: &WinGame) -> Result<PathBuf, String> {
    let os = g.os.clone().unwrap_or_default();
    if os.install.is_some() {
        return Err(t!("{title} isn't installed yet", title = g.title));
    }
    if !os.disk.exists() || os.disk.components().count() < 3 || paths::home().starts_with(&os.disk) {
        return Err(t!("{title}'s files aren't there", title = g.title));
    }
    Ok(os.disk)
}

/// Programs in the folder of a Linux game may be run: the player trusts it.
pub(crate) fn let_programs_run(dir: &Path) {
    for (f, _) in files_in(dir) {
        let mut start = [0u8; 4];
        let program = File::open(&f).and_then(|mut f| f.read_exact(&mut start)).is_ok() && (&start == b"\x7fELF" || start.starts_with(b"#!"));
        // (never through a link: it can lead anywhere)
        let Ok(m) = std::fs::symlink_metadata(&f) else { continue };
        if program && m.is_file() && m.permissions().mode() & 0o100 == 0 {
            let _ = std::fs::set_permissions(&f, std::fs::Permissions::from_mode(m.permissions().mode() | 0o111));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------- export

/// The folder a Windows game's files are in: its install folder inside a prefix, or the folder its program is in
/// (widened to hold its starting folder and CD images when they are beside it).
pub(crate) fn game_root(g: &WinGame) -> PathBuf {
    let root = g.install_dir();
    if g.exe.starts_with(g.prefix.join("drive_c")) {
        return root;
    }
    let mut root = root;
    let near: Vec<PathBuf> = g.workdir.iter().cloned().chain(wingames::cd_images(g)).collect();
    for p in near {
        while !p.starts_with(&root) {
            match root.parent() {
                Some(up) => root = up.to_path_buf(),
                None => break,
            }
        }
    }
    // never more than the game: not the home folder, ~/Games, the folder of games or the file system's top
    let shared = crate::gamesdir::shared_of(&crate::settings::Settings::load());
    let too_wide = |p: &Path| p.components().count() < 3 || p == paths::home() || p == paths::games_root() || shared.iter().any(|s| s.starts_with(p));
    if too_wide(&root) { g.install_dir() } else { root }
}

/// A path relative to the game's folder, as text with / (None when it is outside).
fn relative(p: &Path, root: &Path) -> Option<String> {
    p.strip_prefix(root).ok().map(|r| r.to_string_lossy().to_string())
}

/// A game's settings as they go in the bundle: its paths relative to its folder, nothing of this computer's.
fn portable(g: &WinGame, root: &Path) -> WinGame {
    let mut p = g.clone();
    p.exe = relative(&g.exe, root).map(PathBuf::from).unwrap_or_else(|| g.exe.file_name().map(PathBuf::from).unwrap_or_default());
    p.workdir = g.workdir.as_ref().and_then(|w| relative(w, root)).map(PathBuf::from);
    p.cd_image = g.cd_image.split(';').map(str::trim).filter(|s| !s.is_empty())
        .filter_map(|c| relative(Path::new(c), root)).collect::<Vec<_>>().join(";");
    p.prefix = PathBuf::new();
    p.created_prefix = false;
    p
}

/// Every file under a folder (links to files followed, links to folders left out), with its path in the folder.
pub(crate) fn files_in(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    fn walk(dir: &Path, rel: &str, out: &mut Vec<(PathBuf, String)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
            if meta.is_dir() {
                walk(&p, &r, out);
            } else if meta.is_file() || (meta.file_type().is_symlink() && p.is_file()) {
                out.push((p, r));
            }
        }
    }
    // the folder itself may be a link (C:\UWP\<package>)
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    walk(&dir, "", &mut out);
    out
}

fn size_of(files: &[(PathBuf, String)]) -> u64 {
    files.iter().filter_map(|(p, _)| std::fs::metadata(p).ok()).map(|m| m.len()).sum()
}

/// What goes in the bundle: (file on disk, bytes or an empty folder; path in the bundle).
pub(crate) enum Entry {
    File(PathBuf),
    /// A part of a file: where it starts, and how long it is.
    Part(PathBuf, u64, u64),
    Bytes(Vec<u8>),
    /// An empty folder (one Wine links to the home folder's, a temporary files' folder).
    Dir,
}

impl Entry {
    fn size(&self) -> u64 {
        match self {
            Entry::File(p) => std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
            Entry::Part(.., size) => *size,
            Entry::Bytes(b) => b.len() as u64,
            Entry::Dir => 0,
        }
    }
}

/// The games' files and the manifest, before they are written (or sent).
#[derive(Default)]
pub(crate) struct Plan {
    pub manifest: Manifest,
    pub entries: Vec<(Entry, String)>,
}

/// What a plan carries.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Options {
    /// Saves: a Store app's data folder, a Windows game's saves folders.
    pub saves: bool,
    /// A Windows game with a prefix of its own goes with the whole prefix (its registry and settings), not its folder only.
    pub prefixes: bool,
    /// Only the saves: the games are on the other side already.
    pub saves_only: bool,
    /// Nothing of the person whose Pogue it comes from goes along (clean.rs): for the stations of an owner.
    pub clean: bool,
    /// Whole Windows installations too: only for the stations of their owner.
    pub systems: bool,
    /// With `saves`, those of consoles' games too.
    pub console_saves: bool,
}

impl Options {
    /// A .pogue bundle: the Store apps' saves, the Windows games' folders.
    pub const BUNDLE: Options = Options { saves: true, prefixes: false, saves_only: false, clean: false, systems: false, console_saves: false };
    /// What the owner's desk gives arcade mode's stations.
    pub const STATIONS: Options = Options { saves: false, prefixes: true, saves_only: false, clean: true, systems: true, console_saves: false };
}

impl Plan {
    fn add_dir(&mut self, dir: &Path, into: &str) -> u64 {
        let files = files_in(dir);
        let size = size_of(&files);
        for (p, r) in files {
            self.entries.push((Entry::File(p), format!("{into}{r}")));
        }
        size
    }
    fn add_file(&mut self, p: &Path, into: String) -> u64 {
        if !p.is_file() {
            return 0;
        }
        let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        self.entries.push((Entry::File(p.to_path_buf()), into));
        size
    }

    fn add_part_of(&mut self, p: &Path, at: u64, size: u64, into: String) -> u64 {
        self.entries.push((Entry::Part(p.to_path_buf(), at, size), into));
        size
    }

    fn add_prefix_clean(&mut self, g: &WinGame, into: &str, leave: &[PathBuf], who: &clean::Who) -> u64 {
        clean::add_prefix(self, &g.prefix, into, &[g.install_dir()], leave, who)
    }

    /// A whole prefix: everything but dosdevices (Wine makes it again) and temporary files; links to files followed,
    /// links to folders (Wine's to the home folder's Documents, Desktop ...) empty folders; the folders in `leave`
    /// (saves sent apart, or not at all) empty.
    fn add_prefix(&mut self, prefix: &Path, into: &str, leave: &[PathBuf]) -> u64 {
        let mut size = 0;
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let leave: Vec<PathBuf> = leave.iter().map(|p| canon(p)).collect();
        fn walk(plan: &mut Plan, dir: &Path, rel: &str, into: &str, leave: &[PathBuf], size: &mut u64, depth: usize) {
            let Ok(rd) = std::fs::read_dir(dir) else { return };
            let mut entries: Vec<_> = rd.flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
                let lower = r.to_lowercase();
                if lower == "dosdevices" || lower == "drive_c/windows/temp" || lower.ends_with("/appdata/local/temp")
                    || (lower.starts_with("drive_c/users/") && lower.split('/').count() == 4 && name.eq_ignore_ascii_case("temp")) {
                    if lower != "dosdevices" {
                        plan.entries.push((Entry::Dir, format!("{into}{r}")));
                    }
                    continue;
                }
                let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
                if meta.file_type().is_symlink() {
                    if p.is_file() {
                        *size += std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        plan.entries.push((Entry::File(p), format!("{into}{r}")));
                    } else if p.is_dir() {
                        plan.entries.push((Entry::Dir, format!("{into}{r}")));
                    }
                } else if meta.is_dir() {
                    if depth > 64 || leave.iter().any(|l| *l == p) {
                        plan.entries.push((Entry::Dir, format!("{into}{r}")));
                    } else {
                        plan.entries.push((Entry::Dir, format!("{into}{r}")));
                        walk(plan, &p, &r, into, leave, size, depth + 1);
                    }
                } else if meta.is_file() {
                    *size += meta.len();
                    plan.entries.push((Entry::File(p), format!("{into}{r}")));
                }
            }
        }
        walk(self, &canon(prefix), "", into, &leave, &mut size, 0);
        size
    }
}

/// Whether a Windows game has a prefix of its own: not one of Pogue's shared ones, its program inside it, and no other
/// game set up in Pogue in it.
pub(crate) fn own_prefix(g: &WinGame) -> bool {
    if g.prefix.as_os_str().is_empty() || paths::is_shared_prefix(&g.prefix) || !g.exe.starts_with(g.prefix.join("drive_c"))
        || !g.prefix.join("system.reg").is_file() {
        return false;
    }
    !wingames::load_all().iter().any(|o| o.id != g.id && o.prefix == g.prefix)
}

/// The games to bundle (or send), and the apps they are.
pub(crate) fn plan(rt: &Runtime, apps: &[App], opts: Options) -> Result<Plan, String> {
    let mut plan = Plan::default();
    let mut roots: Vec<PathBuf> = Vec::new();
    let renamed = crate::settings::State::load().renamed;
    for a in apps {
        if let Some(id) = a.id().strip_prefix("win:") {
            let g = wingames::load(id).ok_or_else(|| t!("{title} isn't set up any more", title = a.title()))?;
            if g.os.is_some() {
                // (with all that was ever done in it, and the key it was installed with)
                if !opts.systems {
                    return Err(t!("{title} is a whole Windows installation: only Pogue Manager can take it, for your own computers.", title = g.title));
                }
                plan_system(&mut plan, &g)?;
                roots.push(g.os.unwrap_or_default().disk);
                continue;
            }
            if !g.exe.is_file() {
                return Err(t!("{title}'s program, {file}, isn't there", title = g.title, file = g.exe.display()));
            }
            let dir = format!("games/{}/", g.id);
            let kind = match g.kind() {
                GameKind::Dos => "dos",
                GameKind::Win3x => "win3x",
                GameKind::Windows | GameKind::Os(_) => "windows",
            };
            // its saves folders: sent apart, put back into the Windows user's folder of the prefix it goes into
            let found = if kind == "windows" && (opts.saves || opts.prefixes || opts.clean) { crate::saves::find(&g) } else { Vec::new() };
            let mut saves = Vec::new();
            let mut saves_size = 0;
            if opts.saves {
                for (i, s) in found.iter().enumerate() {
                    let sdir = format!("{dir}saves/{i}/");
                    let size = plan.add_dir(&s.path, &sdir);
                    let (_, newest) = crate::saves::size_and_newest(&s.path);
                    saves_size += size;
                    saves.push(Saves { dir: sdir, place: s.place.clone(), size, newest });
                }
            }
            if opts.saves_only {
                plan.manifest.games.push(Item { kind: kind.into(), title: g.title.clone(), id: g.id.clone(), dir, size: saves_size,
                                                saves, ..Default::default() });
                continue;
            }
            let whole = opts.prefixes && own_prefix(&g);
            let root = if whole { g.prefix.clone() } else { game_root(&g) };
            let folder = match roots.iter().position(|r| *r == root) {
                Some(i) => i,
                None => {
                    let i = roots.len();
                    let fdir = format!("folders/{i}/");
                    let leave: Vec<PathBuf> = found.iter().map(|s| s.path.clone()).collect();
                    let user = crate::saves::user_dir(&g.prefix).and_then(|u| u.file_name().map(|n| n.to_string_lossy().to_string()));
                    let mut f = if whole && opts.clean {
                        let who = clean::Who::of(user.as_deref().unwrap_or_default());
                        let size = plan.add_prefix_clean(&g, &fdir, &leave, &who);
                        Folder { dir: fdir, size, prefix: true, user: Some(clean::USER.into()), home: Some(clean::HOME.into()), ..Default::default() }
                    } else if whole {
                        let size = plan.add_prefix(&root, &fdir, &leave);
                        Folder { dir: fdir, size, prefix: true, user, home: Some(paths::home().to_string_lossy().to_string()), ..Default::default() }
                    } else {
                        let from = plan.entries.len();
                        let mut size = plan.add_dir(&root, &fdir);
                        if opts.clean {
                            // (saves in the game's own folder too)
                            let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
                            let leave: Vec<PathBuf> = leave.iter().map(|p| real(p)).collect();
                            // (of this folder only: the same saves may be in the plan already, to be sent)
                            plan.entries.retain(|(e, name)| !(name.starts_with(&fdir) && matches!(e, Entry::File(p) if leave.iter().any(|l| p.starts_with(l)))));
                            clean::files(&mut plan, from, &clean::Who::of(user.as_deref().unwrap_or_default()));
                            size = plan.entries[from..].iter().map(|(e, _)| e.size()).sum();
                        }
                        let theirs = |r: &Path| user.as_ref().filter(|_| opts.clean).and_then(|u| r.strip_prefix(Path::new("users").join(u)).ok().map(|r| Path::new("users").join(clean::USER).join(r)));
                        let drive_c = root.strip_prefix(g.prefix.join("drive_c")).ok().map(|r| theirs(r).unwrap_or_else(|| r.to_path_buf()).to_string_lossy().to_string());
                        Folder { dir: fdir, size, drive_c, ..Default::default() }
                    };
                    f.name = root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| util::slug(&g.title));
                    plan.manifest.folders.push(f);
                    roots.push(root.clone());
                    i
                }
            };
            let mut settings = portable(&g, &root);
            if opts.clean {
                let user = crate::saves::user_dir(&g.prefix);
                let theirs = |p: &Path| user.as_ref().and_then(|u| root.join(p).strip_prefix(u).ok().map(|r| Path::new("drive_c/users").join(clean::USER).join(r)));
                settings.exe = theirs(&settings.exe).filter(|_| whole).unwrap_or(settings.exe);
                settings.workdir = settings.workdir.map(|w| theirs(&w).filter(|_| whole).unwrap_or(w));
            }
            let json = serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?;
            plan.entries.push((Entry::Bytes(json), format!("{dir}game.json")));
            let mut size = saves_size;
            for (file, name) in [(g.icon(), "icon.png"), (g.cover(), "cover.png"), (g.wide(), "wide.png")] {
                size += plan.add_file(&file, format!("{dir}{name}"));
            }
            plan.manifest.games.push(Item { kind: kind.into(), title: g.title.clone(), id: g.id.clone(), dir, folder: Some(folder),
                                            size: size + plan.manifest.folders[folder].size, saves, ..Default::default() });
        } else if a.is_uwp() {
            let dir = format!("store/{}/", a.name);
            let title = renamed.get(&a.name).cloned().unwrap_or_else(|| a.title().to_string());
            let mut size = 0;
            if opts.saves && a.data_dir.is_dir() {
                size += plan.add_dir(&a.data_dir, &format!("{dir}data/"));
            }
            if opts.saves_only {
                plan.manifest.games.push(Item { kind: "store".into(), title, id: a.name.clone(), dir, package: Some(a.name.clone()),
                                                version: a.version.clone(), size, ..Default::default() });
                continue;
            }
            let pkg = std::fs::canonicalize(&a.app_dir).unwrap_or_else(|_| a.app_dir.clone());
            if !pkg.join("AppxManifest.xml").is_file() && !pkg.join("appxmanifest.xml").is_file() {
                return Err(t!("{title}'s package folder ({folder}) has no AppxManifest.xml", title = a.title(), folder = pkg.display()));
            }
            size += plan.add_dir(&pkg, &format!("{dir}package/"));
            size += plan.add_file(&a.settings_file, format!("{dir}settings.env"));
            if let Some(rec) = crate::knownapps::record_file(&a.name).filter(|p| p.is_file()) {
                size += plan.add_file(&rec, format!("{dir}known.json"));
            }
            // (a computer without internet can't ask the Store)
            size += plan.add_file(&crate::dlc::cache_file(&a.name), format!("{dir}addons.json"));
            let _ = rt;
            plan.manifest.games.push(Item { kind: "store".into(), title, id: a.name.clone(), dir,
                                            package: Some(a.name.clone()), version: a.version.clone(), size, ..Default::default() });
        } else if let Some((c, k)) = console_game(a) {
            plan_console(&mut plan, a, c, &k, opts)?;
            while roots.len() < plan.manifest.folders.len() {
                roots.push(k.path.clone());
            }
        }
    }
    plan.manifest.format = FORMAT;
    plan.manifest.made_by = format!("Pogue {}", crate::selfinstall::VERSION);
    Ok(plan)
}

/// A runner's or DOSBox-X's folder sent along with the games.
pub(crate) fn add_part(plan: &mut Plan, dir: &Path, into: &str, kind: &str, version: &str) -> Part {
    let size = plan.add_dir(dir, into);
    Part { dir: into.to_string(), kind: kind.to_string(), version: version.to_string(), size }
}

/// Pack the games into a .pogue bundle at `dest`. Pictures and the like are stored as they are; the rest compressed.
pub(crate) fn export(ctx: &Ctx, rt: &Runtime, apps: &[App], dest: &Path, options: Options) -> Result<String, String> {
    ctx.step(t!("Gathering the games' files"));
    let plan = plan(rt, apps, options)?;
    let total: u64 = plan.entries.iter().map(|(e, _)| e.size()).sum::<u64>().max(1);
    let n = plan.manifest.games.len();
    ctx.line(tn!(n, "{n} game, {size}", "{n} games, {size}", size = util::human_size(total)));
    if let Some(free) = free_space(dest.parent().unwrap_or(Path::new("/"))) {
        if free < total / 2 {
            return Err(t!("there's only {free} free where the bundle goes ({size} of games to pack)", free = util::human_size(free),
                          size = util::human_size(total)));
        }
    }
    let tmp = dest.with_extension("pogue.part");
    let r = (|| -> Result<(), String> {
        let f = File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        let mut z = zip::ZipWriter::new(std::io::BufWriter::new(f));
        let opts = |mode: u32, deflate: bool| zip::write::SimpleFileOptions::default()
            .compression_method(if deflate { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored })
            .large_file(true).unix_permissions(mode);
        let manifest = serde_json::to_vec_pretty(&plan.manifest).map_err(|e| e.to_string())?;
        z.start_file(MANIFEST, opts(0o644, true)).map_err(|e| e.to_string())?;
        z.write_all(&manifest).map_err(|e| e.to_string())?;
        ctx.step(t!("Packing"));
        let mut done = 0u64;
        let mut buf = vec![0u8; 1 << 20];
        for (entry, name) in &plan.entries {
            match entry {
                Entry::Bytes(b) => {
                    z.start_file(name, opts(0o644, true)).map_err(|e| e.to_string())?;
                    z.write_all(b).map_err(|e| e.to_string())?;
                }
                Entry::Dir => {
                    z.add_directory(name, opts(0o755, false)).map_err(|e| e.to_string())?;
                }
                Entry::File(p) | Entry::Part(p, ..) => {
                    let mut f = File::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
                    let meta = f.metadata().map_err(|e| format!("{}: {e}", p.display()))?;
                    let mut o = opts(meta.permissions().mode() & 0o777, compressible(p));
                    if let Some(t) = meta.modified().ok().and_then(zip_time) {
                        o = o.last_modified_time(t);
                    }
                    z.start_file(name, o).map_err(|e| e.to_string())?;
                    let mut f: Box<dyn Read> = match entry {
                        Entry::Part(_, at, size) => {
                            f.seek(SeekFrom::Start(*at)).map_err(|e| format!("{}: {e}", p.display()))?;
                            Box::new(f.take(*size))
                        }
                        _ => Box::new(f),
                    };
                    loop {
                        let k = f.read(&mut buf).map_err(|e| format!("{}: {e}", p.display()))?;
                        if k == 0 {
                            break;
                        }
                        z.write_all(&buf[..k]).map_err(|e| format!("{}: {e}", tmp.display()))?;
                        done += k as u64;
                        ctx.progress(Some(done as f32 / total as f32));
                    }
                }
            }
        }
        let w = z.finish().map_err(|e| e.to_string())?;
        w.into_inner().map_err(|e| e.to_string())?.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, dest).map_err(|e| format!("{}: {e}", dest.display()))
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r?;
    let size = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    Ok(tn!(n, "Saved {file} ({size}, {n} game)", "Saved {file} ({size}, {n} games)", file = dest.display(), size = util::human_size(size)))
}

/// One game and nothing else of the player's, to give to somebody they play with: its own files, without saves, a
/// console's system software or keys. An error says why it can't be given.
pub(crate) fn plan_to_give(rt: &Runtime, a: &App) -> Result<Plan, String> {
    if !goes_along(a) {
        return Err(t!("Only games set up in Pogue itself can be sent").into());
    }
    let mut plan = plan(rt, std::slice::from_ref(a), Options { saves: false, prefixes: true, saves_only: false, clean: true, systems: false, console_saves: false })?;
    no_links(&mut plan, std::slice::from_ref(a));
    let size = plan.entries.iter().map(|(e, _)| e.size()).sum();
    for n in plan.manifest.folders.iter_mut().map(|f| &mut f.size).chain(plan.manifest.games.iter_mut().map(|g| &mut g.size)) {
        *n = size;
    }
    plan.manifest.format = FORMAT;
    plan.manifest.made_by = format!("Pogue {}", crate::selfinstall::VERSION);
    Ok(plan)
}

/// Whether `plan` has something for it.
pub(crate) fn goes_along(a: &App) -> bool {
    can_bundle(a) || !a.broken() && console_game(a).is_some()
}

/// A link in a game's folder can lead anywhere: left out, but for a Linux game's libraries, which have links beside them.
pub(crate) fn no_links(plan: &mut Plan, apps: &[App]) {
    let linux: Vec<PathBuf> = apps.iter().filter_map(console_game).filter_map(|(c, k)| linux_folder(c, &k)).collect();
    let within = |p: &Path| std::fs::canonicalize(p).is_ok_and(|p| linux.iter().any(|d| p.starts_with(d)));
    plan.entries.retain(|(e, _)| !matches!(e, Entry::File(p) if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) && !within(p)));
}

/// A console's game: its folder, or its files with those they name.
fn plan_console(plan: &mut Plan, a: &App, c: crate::consoles::Console, k: &crate::consoles::Known, opts: Options) -> Result<(), String> {
    if !opts.saves_only {
        can_travel(c, k)?;
    }
    let slug = util::slug(a.title());
    let title = crate::settings::State::load().renamed.remove(&a.name);
    let mut item = Item { kind: "console".into(), title: title.clone().unwrap_or_else(|| a.title().to_string()), renamed: title.is_some(),
                          console: Some(c.source().key().into()), system: k.system.clone(), ..Default::default() };
    let n = plan.manifest.games.len();
    // (saves on their own may be sent beside other games)
    item.dir = if opts.saves_only { format!("games/{n}-saves/") } else { format!("games/{n}/") };
    item.id = if plan.manifest.games.iter().any(|g| g.id == slug) { format!("{slug}-{n}") } else { slug };
    if opts.saves && opts.console_saves && saves_that_stay(a) != "here" {
        item.progress = add_progress(plan, c, k, &format!("{}saves/", item.dir), saves_that_stay(a) == "card");
        item.size += item.progress.as_ref().map_or(0, |p| p.size);
    }
    if opts.saves_only {
        plan.manifest.games.push(item);
        return Ok(());
    }
    for a in c.goes_along(k) {
        let into = format!("{}disk/{}", item.dir, a.place);
        item.size += match a.part {
            Some((at, size)) => plan.add_part_of(&a.file, at, size, into),
            None => plan.add_file(&a.file, into),
        };
    }
    if let Some(o) = a.id().split_once(':').and_then(|(_, id)| crate::consoles::Options::changed(c, id)) {
        plan.entries.push((Entry::Bytes(serde_json::to_vec_pretty(&o).map_err(|e| e.to_string())?), format!("{}options.json", item.dir)));
    }
    if is_inside(c, k) {
        let data = std::fs::canonicalize(c.own_data()).unwrap_or_default();
        item.file = std::fs::canonicalize(&k.path).ok().and_then(|p| relative(&p, &data)).unwrap_or_default();
        item.on_disk = true;
        plan.manifest.games.push(item);
        return Ok(());
    }
    let linux = linux_folder(c, k);
    let is_folder = k.path.is_dir() || linux.is_some();
    let top = linux.clone().unwrap_or_else(|| k.path.clone());
    let i = plan.manifest.folders.len();
    let dir = format!("folders/{i}/");
    let size = if is_folder {
        let from = plan.entries.len();
        plan.add_dir(&top, &dir);
        // (some keep their saves beside themselves)
        let saves = if linux.is_some() { crate::standard::LINUX.beside(k, &top) } else { Vec::new() };
        plan.entries.retain(|(e, name)| !(name.starts_with(&dir) && matches!(e, Entry::File(p) if saves.iter().any(|s| p.starts_with(s)))));
        plan.entries[from.min(plan.entries.len())..].iter().map(|(e, _)| e.size()).sum()
    } else {
        let files = game_files(k);
        if files.is_empty() {
            return Err(t!("{title}'s files aren't there", title = a.title()));
        }
        files.iter().map(|(p, name)| plan.add_file(p, format!("{dir}{name}"))).sum()
    };
    let name = if is_folder { top.file_name() } else { top.file_stem() };
    plan.manifest.folders.push(Folder { dir, name: name.unwrap_or_default().to_string_lossy().to_string(), size, ..Default::default() });
    item.file = match &linux {
        Some(d) => std::fs::canonicalize(k.path.parent().unwrap_or(d)).ok().map(|p| p.join(k.path.file_name().unwrap_or_default()))
            .and_then(|p| relative(&p, d)).unwrap_or_default(),
        None if is_folder => String::new(),
        None => k.path.file_name().unwrap_or_default().to_string_lossy().to_string(),
    };
    item.folder = Some(i);
    item.size += size;
    plan.manifest.games.push(item);
    Ok(())
}

/// A console's game's saves and saved states. `states`: only those.
fn add_progress(plan: &mut Plan, c: crate::consoles::Console, k: &crate::consoles::Known, into: &str, states: bool) -> Option<Progress> {
    use crate::arcade::saves::{units, version_of};
    let data = c.own_data();
    let mut p = Progress { made_with: version_of(c), ..Default::default() };
    for u in units(c, &data, k).into_iter().filter(|u| !states || is_state(u)) {
        let at = data.join(&u);
        let all = if at.is_dir() { files_in(&at).into_iter().map(|(f, r)| (f, format!("{into}{u}/{r}"))).collect() } else { vec![(at, format!("{into}{u}"))] };
        for (f, name) in all {
            let Some(m) = f.symlink_metadata().ok().filter(|m| m.is_file()) else { continue };
            p.newest = p.newest.max(m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs()));
            p.size += plan.add_file(&f, name);
        }
    }
    (p.size > 0).then_some(p)
}

fn is_state(unit: &str) -> bool {
    unit.starts_with("states/")
}

/// Whether it is a console's game with saves that are sent.
pub fn has_progress(a: &App) -> bool {
    has_saves_to_send(a) && a.id().split_once(':').is_some_and(|(_, id)| console_game(a).is_some_and(|(c, _)| newest_progress(c, id).is_some()))
}

/// The time of the newest of a console's game's saves here (seconds since 1970).
pub(crate) fn newest_progress(c: crate::consoles::Console, id: &str) -> Option<u64> {
    let mut found = Plan::default();
    add_progress(&mut found, c, &c.known(id)?, "", false).map(|p| p.newest)
}

/// A whole Windows installation: its disk image, or the folder that is its drive C.
fn plan_system(plan: &mut Plan, g: &WinGame) -> Result<(), String> {
    let disk = system_disk(g)?;
    let i = plan.manifest.folders.len();
    let (fdir, dir) = (format!("folders/{i}/"), format!("games/{}/", g.id));
    let file = if disk.is_dir() { String::new() } else { disk.file_name().unwrap_or_default().to_string_lossy().to_string() };
    let size = if disk.is_dir() { plan.add_dir(&disk, &fdir) } else { plan.add_file(&disk, format!("{fdir}{file}")) };
    let mut p = portable(g, &disk);
    p.exe = PathBuf::from(&file);
    p.workdir = None;
    p.cd_image.clear();
    if let Some(os) = &mut p.os {
        os.disk = PathBuf::from(&file);
        if let Some(dos) = &mut os.dos {
            plan.add_file(&dos.disk, format!("{dir}msdos.img"));
            dos.disk = PathBuf::new();
        }
    }
    plan.entries.push((Entry::Bytes(serde_json::to_vec_pretty(&p).map_err(|e| e.to_string())?), format!("{dir}game.json")));
    for (file, name) in [(g.icon(), "icon.png"), (g.cover(), "cover.png"), (g.wide(), "wide.png")] {
        plan.add_file(&file, format!("{dir}{name}"));
    }
    plan.manifest.folders.push(Folder { dir: fdir, name: util::slug(&g.title), size, ..Default::default() });
    plan.manifest.games.push(Item { kind: "system".into(), title: g.title.clone(), id: g.id.clone(), dir, folder: Some(i), size, ..Default::default() });
    Ok(())
}

/// The files of a game that isn't a folder, with their names: all of its discs, and what a disc's file names or has beside
/// it under the same name. Never one from another folder, nor one with a key.
pub(crate) fn game_files(k: &crate::consoles::Known) -> Vec<(PathBuf, String)> {
    use crate::consoles::detect::cue_files;
    let mut todo: Vec<PathBuf> = if k.discs.is_empty() { vec![k.path.clone()] } else { k.discs.clone() };
    let home = k.path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut out: Vec<(PathBuf, String)> = Vec::new();
    while let Some(p) = todo.pop() {
        let Some(name) = p.strip_prefix(&home).ok().and_then(|r| r.to_str()).filter(|r| safe_relative(r).is_some()).map(str::to_string) else { continue };
        if out.len() > 500 || !p.is_file() || out.iter().any(|(o, _)| *o == p) {
            continue;
        }
        out.push((p.clone(), name));
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let lines = || -> Vec<String> {
            let small = p.metadata().is_ok_and(|m| m.len() < 1 << 20);
            if small { String::from_utf8_lossy(&std::fs::read(&p).unwrap_or_default()).lines().map(|l| l.trim().to_string()).collect() } else { Vec::new() }
        };
        let at = p.parent().unwrap_or(&home).to_path_buf();
        match ext.as_str() {
            "cue" => todo.extend(cue_files(&p)),
            "m3u" => todo.extend(lines().iter().filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(|l| crate::disc::find_in(&at, l))),
            // (a track's line: its number, place, kind, sector size, file and offset)
            "gdi" => todo.extend(lines().iter().skip(1).filter_map(|l| {
                let name = match l.split_once('"') {
                    Some((_, rest)) => rest.split('"').next()?.to_string(),
                    None => l.split_whitespace().nth(4)?.to_string(),
                };
                crate::disc::find_in(&at, &name)
            })),
            _ => {}
        }
        for beside in match ext.as_str() {
            "cue" => &["sbi"][..],
            "mds" => &["mdf"],
            "ccd" => &["img", "sub"],
            _ => &[],
        } {
            let there = std::fs::read_dir(&at).into_iter().flatten().flatten().map(|e| e.path());
            todo.extend(there.filter(|f| f.file_stem() == p.file_stem() && f.extension().is_some_and(|e| e.eq_ignore_ascii_case(beside))));
        }
        // (an Xbox 360 package's data is in a folder beside it)
        let mut data = p.clone().into_os_string();
        data.push(".data");
        let data = PathBuf::from(data);
        if data.is_dir() {
            let dir = data.strip_prefix(&home).map(|r| r.to_string_lossy().to_string()).unwrap_or_default();
            out.extend(files_in(&data).into_iter().map(|(f, r)| (f, format!("{dir}/{r}"))));
        }
    }
    out
}

/// A console's game that somebody sent, put in a folder of its own and into the library.
#[allow(clippy::too_many_arguments)]
fn put_console(ctx: &Ctx, src: &mut dyn Source, m: &Manifest, item: &Item, title: &str, target: &Target, launcher: bool, done: &mut u64, total: u64) -> Result<(), String> {
    let folder = item.folder.and_then(|f| m.folders.get(f));
    let Some(c) = item.console().filter(|_| folder.is_some() || item.on_disk) else {
        return Err(t!("{title} is for a console this Pogue doesn't know: update Pogue", title));
    };
    ctx.step(t!("Unpacking {title}", title));
    let came = OnDisk::unpack(ctx, src, c, item, done, total)?;
    let bad = || t!("a file that can't be put anywhere safe: {file}", file = item.file);
    let Some(folder) = folder else {
        let place = safe_relative(&item.file).filter(|p| c.takes_in(&p.join("x"))).ok_or_else(bad)?;
        if !c.installed() {
            c.set_up(ctx)?;
        }
        came.put(c, &came.part.join(&place))?;
        let place = c.own_data().join(place);
        target.made(item, &place, false);
        c.add(ctx, std::slice::from_ref(&place), launcher)?;
        settle(src, c, item, title, &place, None)?;
        return c.game_at(&std::fs::canonicalize(&place).unwrap_or(place)).map_or(Ok(()), |id| put_progress(ctx, src, c, &id, item, title, target, done, total).map(|_| ()));
    };
    let to = new_folder(&target.base, target.place(item, None).join(util::slug(title)))?;
    target.made(item, &to, true);
    unpack_noted(ctx, src, &folder.dir, &to, m.games.iter().filter(|g| g.folder == item.folder).count() == 1, done, total)?;
    if c == crate::consoles::Console::Linux {
        // (the player is asked whether they trust it, as with one they downloaded)
        crate::removal::unchanged(&to, || for (f, _) in files_in(&to) {
            let _ = std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644));
        });
    }
    let place = match item.file.as_str() {
        "" => to.clone(),
        f => to.join(safe_relative(f).ok_or_else(bad)?),
    };
    let added = (|| {
        if !c.installed() {
            c.set_up(ctx)?;
        }
        came.put(c, &place)?;
        c.add(ctx, std::slice::from_ref(&place), launcher)?;
        settle(src, c, item, title, &place, Some(&to))?;
        c.game_at(&std::fs::canonicalize(&place).unwrap_or(place)).map_or(Ok(()), |id| put_progress(ctx, src, c, &id, item, title, target, done, total).map(|_| ()))
    })();
    if added.is_err() {
        // (its files stay: the player has waited for them)
        ctx.line(format!("{} is in {}", title, to.display()));
    }
    added
}

/// The saves and saved states that came for a console's game, put where it keeps them. What is there already is never lost: it
/// stays, or goes to a backup folder first. Whether any were for this game; if not, why is among the notes.
#[allow(clippy::too_many_arguments)]
fn put_progress(ctx: &Ctx, src: &mut dyn Source, c: crate::consoles::Console, id: &str, item: &Item, title: &str, target: &Target, done: &mut u64, total: u64)
                -> Result<bool, String> {
    use crate::arcade::saves::{units, version_of};
    let (Some(p), Some(k)) = (&item.progress, c.known(id)) else { return Ok(false) };
    let note = |text: String| target.made.borrow_mut().notes.push(text);
    if let Some(why) = why_saves_stay("here").filter(|_| saves_stay(c, &k, id) == "here") {
        note(t!("{name}: {message}", name = title, message = crate::i18n::tr(why)));
        return Ok(false);
    }
    let from = format!("{}saves/", item.dir);
    is_there(src, &from, title)?;
    ctx.step(t!("Putting back {title}'s saves", title));
    if !c.installed() {
        c.set_up(ctx)?;
    }
    let data = c.own_data();
    std::fs::create_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
    // (no game starts there meanwhile)
    let _held = crate::history::Lock::base(&data)?;
    if crate::play::running(&format!("{}:{id}", c.source().key())).is_some() {
        note(t!("{name}: {message}", name = title, message = t!("close the game first")));
        return Ok(false);
    }
    let part = data.join(".coming-saves");
    let _ = std::fs::remove_dir_all(&part);
    let keep = free_folder(backup_folder(title));
    let r = src.unpack(ctx, &from, &part, Put::All, done, total).and_then(|()| {
        // (nothing but what is this game's gets out of that folder)
        let came: Vec<String> = units(c, &part, &k).into_iter().filter(|u| part.join(u).symlink_metadata().is_ok()).collect();
        let fits = |u: &String| !is_state(u) || p.made_with == version_of(c);
        if !came.iter().all(fits) {
            note(t!("{title}'s save states were left out: they need the version of the {console} runner that they were made with", title, console = c.name()));
        }
        if saves_stay(c, &k, id) == "card" && came.iter().any(|u| !is_state(u)) {
            note(t!("{title} uses the memory card that all games share here. The saves that came are on its own card: choose that in the game's options.", title));
        }
        came.iter().filter(|u| fits(u)).try_for_each(|u| put_unit(ctx, &part.join(u), &data.join(u), target.saves, &keep.join(u)))?;
        Ok(came.iter().any(fits))
    });
    let _ = std::fs::remove_dir_all(&part);
    if has_files(&keep) {
        target.made.borrow_mut().aside.push((title.into(), keep));
    }
    r
}

/// A file or folder of saves put in its place. `keep`: where what is there goes, if it does.
fn put_unit(ctx: &Ctx, from: &Path, to: &Path, policy: SavesPolicy, keep: &Path) -> Result<(), String> {
    let move_all = |only_newer: bool| {
        let all = if from.is_dir() { files_in(from).into_iter().map(|(f, r)| (f, to.join(&r), keep.join(r))).collect() } else { vec![(from.to_path_buf(), to.to_path_buf(), keep.to_path_buf())] };
        for (f, to, keep) in all {
            if let Ok(there) = to.symlink_metadata() {
                if only_newer && matches!((there.modified(), f.metadata().and_then(|m| m.modified())), (Ok(a), Ok(b)) if a >= b) {
                    continue;
                }
                set_aside(ctx, &to, &keep)?;
            }
            crate::consoles::move_in(&f, &to)?;
        }
        Ok(())
    };
    match policy {
        _ if !to.is_file() && !has_files(to) => move_all(false),
        SavesPolicy::Skip => {
            ctx.line(format!("Kept the saves in {}", to.display()));
            Ok(())
        }
        SavesPolicy::Newer => move_all(true),
        SavesPolicy::Replace => set_aside(ctx, to, keep).and_then(|()| move_all(false)),
    }
}

/// What came for the console's own hard disk, in a folder of its own until it was looked through.
struct OnDisk {
    part: PathBuf,
    files: Vec<PathBuf>,
}

impl OnDisk {
    fn unpack(ctx: &Ctx, src: &mut dyn Source, c: crate::consoles::Console, item: &Item, done: &mut u64, total: u64) -> Result<OnDisk, String> {
        let data = c.own_data();
        std::fs::create_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
        let mut it = OnDisk { part: data.join(".coming"), files: Vec::new() };
        let _ = std::fs::remove_dir_all(&it.part);
        let from = format!("{}disk/", item.dir);
        if src.has(&from) {
            src.unpack(ctx, &from, &it.part, Put::All, done, total)?;
        }
        it.files = files_in(&it.part).into_iter().map(|(_, r)| PathBuf::from(r)).collect();
        match it.files.iter().find(|f| !c.takes_in(f)) {
            Some(f) => Err(t!("a file that can't be put anywhere safe: {file}", file = f.display())),
            None => Ok(it),
        }
    }

    /// Put it where it belongs, for the game at `game` only.
    fn put(&self, c: crate::consoles::Console, game: &Path) -> Result<(), String> {
        if self.files.is_empty() {
            return Ok(());
        }
        let ids: Vec<String> = c.info(game)?.into_iter().map(|k| k.title_id).collect();
        let data = c.own_data();
        // (one that is there already may be another copy's, and stays as it is)
        let new: Vec<PathBuf> = self.files.iter().filter(|f| data.join(f).symlink_metadata().is_err()).cloned().collect();
        let r = c.take_in(&self.part, &self.files, &ids);
        crate::removal::add(&data, &new, true);
        r
    }
}

impl Drop for OnDisk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.part);
    }
}

/// A console's game that came is as it was over there: its name, if somebody gave it one, and how it is set up. `whole`: the
/// folder that is all its own.
fn settle(src: &mut dyn Source, c: crate::consoles::Console, item: &Item, title: &str, place: &Path, whole: Option<&Path>) -> Result<(), String> {
    let real = std::fs::canonicalize(place).unwrap_or_else(|_| place.to_path_buf());
    let Some(id) = c.game_at(&real) else { return Ok(()) };
    c.change(&id, |k| {
        // (a Linux game may have been named after its folder, which is another one here)
        if (item.renamed || title != item.title || c == crate::consoles::Console::Linux) && !title.trim().is_empty() {
            k.name = title.to_string();
        }
        if c == crate::consoles::Console::Linux && k.kind != "appimage" {
            k.within = whole.map(|d| std::fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf()));
        }
    })?;
    if let Some(o) = src.entry(&format!("{}options.json", item.dir)).and_then(|o| serde_json::from_slice::<crate::consoles::Options>(&o).ok()) {
        o.save(c, &id)?;
    }
    Ok(())
}

/// A file's time as a zip keeps it (local time, to two seconds; none before 1980).
fn zip_time(t: std::time::SystemTime) -> Option<zip::DateTime> {
    let secs = t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return None;
    }
    zip::DateTime::from_date_and_time((tm.tm_year + 1900) as u16, (tm.tm_mon + 1) as u8, tm.tm_mday as u8,
                                      tm.tm_hour as u8, tm.tm_min as u8, tm.tm_sec.min(59) as u8).ok()
}

/// A zip time as a file's (local time).
pub(crate) fn file_time(d: zip::DateTime) -> Option<std::time::SystemTime> {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = d.year() as i32 - 1900;
    tm.tm_mon = d.month() as i32 - 1;
    tm.tm_mday = d.day() as i32;
    tm.tm_hour = d.hour() as i32;
    tm.tm_min = d.minute() as i32;
    tm.tm_sec = d.second() as i32;
    tm.tm_isdst = -1;
    let secs = unsafe { libc::mktime(&mut tm) };
    (secs > 0).then(|| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs as u64))
}

/// Files already compressed (pictures, sound, video, archives) are stored, not compressed again.
fn compressible(p: &Path) -> bool {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "ogg" | "mp3" | "mp4" | "webm" | "wmv" | "bik" | "bk2" | "zip" | "7z" | "rar"
                            | "gz" | "xz" | "cab" | "pak" | "appx" | "msix" | "xnb" | "wma" | "m4a" | "opus" | "flac")
}

pub(crate) fn free_space(p: &Path) -> Option<u64> {
    let c = std::ffi::CString::new(p.to_string_lossy().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

// ---------------------------------------------------------------------------------------------------------------- import

/// What a bundle holds, from its manifest.
pub fn read(path: &Path) -> Result<Manifest, String> {
    let f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut z = zip::ZipArchive::new(f).map_err(|_| t!("{file} isn't a Pogue bundle", file = path.display()))?;
    let mut text = String::new();
    z.by_name(MANIFEST).map_err(|_| t!("{file} isn't a Pogue bundle (it has no {manifest})", file = path.display(), manifest = MANIFEST))?
        .take(MOST_OF_AN_ENTRY).read_to_string(&mut text).map_err(|e| e.to_string())?;
    let m: Manifest = serde_json::from_str(&text)
        .map_err(|e| t!("{file}'s {manifest} can't be read: {e}", file = path.display(), manifest = MANIFEST, e))?;
    if m.format > FORMAT {
        return Err(t!("{file} was made by a newer Pogue ({version}): update Pogue to open it", file = path.display(), version = m.made_by));
    }
    Ok(m)
}

/// Where a Store app of a bundle goes.
fn package_folder(base: &Path, folder: &Path, title: &str, name: &str, version: &str) -> Result<PathBuf, String> {
    if !crate::uwp::safe_name(name) {
        return Err(t!("not a package name: '{name}'", name));
    }
    new_folder(base, folder.join(util::slug(title)).join(format!("{name}_{}", crate::install::slot_for(version))))
}

/// A folder that isn't there yet: `want`, else "<want> (2)" and so on.
fn free_folder(want: PathBuf) -> PathBuf {
    let taken = |p: &Path| p.symlink_metadata().is_ok() && std::fs::read_dir(p).map(|mut d| d.next().is_some()).unwrap_or(true);
    if !taken(&want) {
        return want;
    }
    let name = want.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    (2..).map(|n| want.with_file_name(format!("{name} ({n})"))).find(|p| !taken(p)).unwrap()
}

/// The same, and made at once: another copy of Pogue that adds a game at this moment takes another one.
fn new_folder(base: &Path, want: PathBuf) -> Result<PathBuf, String> {
    crate::gamesdir::ready(base)?;
    let bad = |e: std::io::Error| format!("{}: {e}", want.display());
    std::fs::create_dir_all(want.parent().unwrap_or(Path::new("/"))).map_err(bad)?;
    let name = want.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    for n in 1u32.. {
        let to = if n == 1 { want.clone() } else { want.with_file_name(format!("{name} ({n})")) };
        match std::fs::create_dir(&to) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(bad(e)),
        }
    }
    unreachable!()
}

/// A path inside the bundle, safe to put under a folder (no "..", no absolute path).
pub(crate) fn safe_relative(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    p.components().all(|c| matches!(c, Component::Normal(_))).then(|| p.to_path_buf())
}

/// A Windows game's saves folder as it may be put into the user's folder: a folder inside Documents, Saved Games or
/// AppData's Roaming, Local or LocalLow, never one of those itself, and nothing the Start menu runs from.
pub(crate) fn safe_save_place(place: &str) -> Option<PathBuf> {
    let p = safe_relative(place)?;
    let parts: Vec<String> = p.iter().map(|c| c.to_string_lossy().to_lowercase()).collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let inside = match parts.as_slice() {
        ["documents", "my games", rest @ ..] => !rest.is_empty(),
        ["documents" | "saved games", rest @ ..] => !rest.is_empty(),
        ["appdata", "roaming" | "local" | "locallow", rest @ ..] => !rest.is_empty(),
        _ => false,
    };
    // (nor a folder the Start menu is in)
    let menu = matches!(parts.as_slice(), ["appdata", "roaming", "microsoft"] | ["appdata", "roaming", "microsoft", "windows"]
                        | ["appdata", "roaming", "microsoft", "windows", "start menu", ..]);
    (inside && !menu && !parts.contains(&"startup")).then_some(p)
}

/// How files already where a bundle's go are treated.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Put {
    /// Written over.
    All,
    /// Written over only by newer ones.
    Newer,
}

/// What to do with saves where the game already has some.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum SavesPolicy {
    /// The ones there are moved to a backup folder first (~/.local/share/pogue/save-backups).
    #[default]
    Replace,
    /// Each file the newer of the two.
    Newer,
    /// The ones there are kept: the saves sent are left out.
    Skip,
}

/// Where a bundle's files come from: a .pogue file, or a folder (a transfer from another Pogue, checked file by file).
pub(crate) trait Source {
    /// A small file's contents.
    fn entry(&mut self, name: &str) -> Option<Vec<u8>>;
    /// What it has under `prefix`, by its place there.
    fn names(&self, prefix: &str) -> Vec<PathBuf>;
    /// Whether it has anything there.
    fn has(&self, prefix: &str) -> bool;
    /// Put everything under `prefix` into `dest`.
    fn unpack(&mut self, ctx: &Ctx, prefix: &str, dest: &Path, put: Put, done: &mut u64, total: u64) -> Result<(), String>;
}

/// An error unless the bundle has what its list says.
fn is_there(src: &dyn Source, prefix: &str, title: &str) -> Result<(), String> {
    if src.has(prefix) { Ok(()) } else { Err(t!("{title}'s folder isn't in the bundle", title)) }
}

/// Unpack a game into the folder just made for it (`one`: for this game only), and note what came with it: what somebody puts
/// there, now or later, isn't the game's. What came is noted also when not all did.
fn unpack_noted(ctx: &Ctx, src: &mut dyn Source, prefix: &str, to: &Path, one: bool, done: &mut u64, total: u64) -> Result<Vec<PathBuf>, String> {
    let names = src.names(prefix);
    let r = src.unpack(ctx, prefix, to, Put::All, done, total);
    crate::removal::note(to, &names, one);
    r.map(|()| names)
}

/// Whether `out` is to be written, as `put` says, by a file of this time.
fn wanted(out: &Path, put: Put, time: Option<std::time::SystemTime>) -> bool {
    match (put, std::fs::metadata(out).ok().and_then(|m| m.modified().ok()), time) {
        (Put::Newer, Some(have), Some(new)) => new > have,
        _ => true,
    }
}

/// The largest file of a bundle that is read into memory (its lists and settings; the games' own are unpacked).
const MOST_OF_AN_ENTRY: u64 = 64 << 20;

struct ZipSource(zip::ZipArchive<File>);

impl Source for ZipSource {
    fn entry(&mut self, name: &str) -> Option<Vec<u8>> {
        let mut f = self.0.by_name(name).ok()?;
        let mut v = Vec::new();
        (&mut f).take(MOST_OF_AN_ENTRY + 1).read_to_end(&mut v).ok()?;
        (v.len() as u64 <= MOST_OF_AN_ENTRY).then_some(v)
    }

    fn names(&self, prefix: &str) -> Vec<PathBuf> {
        (0..self.0.len()).filter_map(|i| safe_relative(self.0.name_for_index(i)?.ok()?.strip_prefix(prefix)?)).collect()
    }

    fn has(&self, prefix: &str) -> bool {
        (0..self.0.len()).any(|i| self.0.name_for_index(i).and_then(|n| n.ok()).is_some_and(|n| n.starts_with(prefix)))
    }

    fn unpack(&mut self, ctx: &Ctx, prefix: &str, dest: &Path, put: Put, done: &mut u64, total: u64) -> Result<(), String> {
        let z = &mut self.0;
        std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        let mut buf = vec![0u8; 1 << 20];
        for i in 0..z.len() {
            // (by its name first: opening one reads the archive, and a bundle may have many for other games)
            let Some(rel) = z.name_for_index(i).and_then(|n| n.ok()).and_then(|n| safe_relative(n.strip_prefix(prefix)?)) else { continue };
            if rel.as_os_str().is_empty() {
                continue;
            }
            let mut f = z.by_index(i).map_err(|e| e.to_string())?;
            let out = dest.join(&rel);
            if f.is_dir() {
                std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
                continue;
            }
            if let Some(d) = out.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            let mode = f.unix_mode().map(|m| m & 0o777).unwrap_or(0o644) | 0o600;
            let time = f.last_modified().and_then(file_time);
            if !wanted(&out, put, time) {
                *done = done.saturating_add(f.size());
                continue;
            }
            let mut w = File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
            // (never more than it says it is, nor all of them much more than the list says)
            let mut left = f.size();
            loop {
                let k = f.read(&mut buf).map_err(|e| format!("{}: {e}", rel.display()))?;
                if k == 0 {
                    break;
                }
                left = left.checked_sub(k as u64).ok_or_else(|| t!("more of {file} than its size", file = rel.display()))?;
                let most = total.saturating_add((total / 50).max(256 << 20));
                if done.saturating_add(k as u64) > most {
                    return Err(t!("more was sent ({sent}) than was offered ({offered})", sent = util::human_size(done.saturating_add(k as u64)),
                                  offered = util::human_size(total)));
                }
                w.write_all(&buf[..k]).map_err(|e| format!("{}: {e}", out.display()))?;
                *done += k as u64;
                ctx.progress(Some(*done as f32 / total.max(1) as f32));
            }
            if let Some(t) = time {
                let _ = w.set_modified(t);
            }
            let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode));
        }
        Ok(())
    }
}

/// A bundle laid out in a folder: what another Pogue sent, every file already checked. Its files are moved into place.
pub(crate) struct DirSource {
    pub root: PathBuf,
}

impl Source for DirSource {
    fn entry(&mut self, name: &str) -> Option<Vec<u8>> {
        let rel = safe_relative(name)?;
        let p = self.root.join(rel);
        let m = std::fs::symlink_metadata(&p).ok()?;
        (m.is_file() && m.len() <= MOST_OF_AN_ENTRY).then(|| std::fs::read(&p).ok()).flatten()
    }

    fn names(&self, prefix: &str) -> Vec<PathBuf> {
        safe_relative(prefix.trim_end_matches('/')).and_then(|rel| crate::removal::all_in(&self.root.join(rel))).unwrap_or_default()
    }

    fn has(&self, prefix: &str) -> bool {
        safe_relative(prefix.trim_end_matches('/')).is_some_and(|rel| self.root.join(rel).is_dir())
    }

    fn unpack(&mut self, ctx: &Ctx, prefix: &str, dest: &Path, put: Put, done: &mut u64, total: u64) -> Result<(), String> {
        let Some(rel) = safe_relative(prefix.trim_end_matches('/')) else { return Ok(()) };
        let from = self.root.join(rel);
        // (first: nothing is made for what isn't there)
        std::fs::read_dir(&from).map_err(|e| format!("{}: {e}", from.display()))?;
        std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        fn walk(ctx: &Ctx, from: &Path, to: &Path, put: Put, done: &mut u64, total: u64) -> Result<(), String> {
            let rd = std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
            for e in rd.flatten() {
                let p = e.path();
                let out = to.join(e.file_name());
                // only what this Pogue wrote there: folders and files, never a link
                let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
                if meta.is_dir() {
                    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
                    walk(ctx, &p, &out, put, done, total)?;
                } else if meta.is_file() {
                    *done += meta.len();
                    if !wanted(&out, put, meta.modified().ok()) {
                        continue;
                    }
                    if std::fs::symlink_metadata(&out).is_ok_and(|m| m.is_dir()) {
                        return Err(t!("{path}: a folder is in the way", path = out.display()));
                    }
                    if std::fs::rename(&p, &out).is_err() {
                        // another file system: copied
                        std::fs::copy(&p, &out).map_err(|e| format!("{}: {e}", out.display()))?;
                        if let Ok(t) = meta.modified() {
                            let _ = File::options().write(true).open(&out).and_then(|f| f.set_modified(t));
                        }
                        let _ = std::fs::remove_file(&p);
                    }
                    ctx.progress(Some(*done as f32 / total.max(1) as f32));
                }
            }
            Ok(())
        }
        walk(ctx, &from, dest, put, done, total)
    }
}

/// What to import: the bundle's games by their `id`, with the name each is to have.
pub struct Import {
    pub path: PathBuf,
    pub games: Vec<(String, String)>,
    pub launcher: bool,
    /// Store apps already set up here (by package name): left out.
    pub set_up: Vec<String>,
}

/// Where and how a bundle's games are set up.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    /// Where games in a folder of their own (and Store apps' packages, and prefixes of their own) go: the folder of games.
    pub base: PathBuf,
    /// What to do with saves where the game has some already.
    pub saves: SavesPolicy,
    /// Games only their saves came for: the bundle's id -> the game here (its library id).
    pub saves_for: BTreeMap<String, String>,
    /// Each game in a prefix of its own, whatever Settings says.
    pub own_prefixes: bool,
    /// What this very import has made, also when it fails.
    pub made: std::cell::RefCell<Made>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Made {
    /// New folders, which are nobody else's.
    pub folders: Vec<PathBuf>,
    /// Where each game is, by the bundle's id.
    pub places: Vec<(String, PathBuf)>,
    /// What the player is told of it besides.
    pub notes: Vec<String>,
    /// Saves that had to make room, though nobody was asked: the game's name, and where they are now.
    pub aside: Vec<(String, PathBuf)>,
}

impl Target {
    /// Where the folder for this game is made.
    fn place(&self, item: &Item, g: Option<&WinGame>) -> PathBuf {
        crate::gamesdir::place(&self.base, item.place(g))
    }

    fn made(&self, item: &Item, folder: &Path, new: bool) {
        let mut m = self.made.borrow_mut();
        if new {
            m.folders.push(folder.into());
        }
        m.places.push((item.id.clone(), folder.into()));
    }
}

impl Default for Target {
    fn default() -> Self {
        Target { base: paths::games_dir(), saves: SavesPolicy::Replace, saves_for: BTreeMap::new(), own_prefixes: false, made: Default::default() }
    }
}

/// Set the chosen games of a bundle up here.
pub fn import(ctx: &Ctx, rt: &Runtime, req: Import) -> Result<String, String> {
    let m = read(&req.path)?;
    let f = File::open(&req.path).map_err(|e| format!("{}: {e}", req.path.display()))?;
    let mut src = ZipSource(zip::ZipArchive::new(f).map_err(|e| e.to_string())?);
    import_from(ctx, rt, &m, &mut src, &req.games, req.launcher, &req.set_up, &Target::default())
}

/// Unpack a whole bundle into a new folder, without any saves in it, for `import_from` to move its games from there. While
/// `stop` says no.
pub(crate) fn unpack_without_saves(path: &Path, m: &Manifest, to: &Path, stop: &dyn Fn() -> bool) -> Result<(), String> {
    let f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let saves: Vec<String> = m.games.iter().flat_map(|g| g.saves.iter().map(|s| s.dir.clone()).chain([format!("{}saves/", g.dir), format!("{}data/", g.dir)])).collect();
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut buf = vec![0u8; 1 << 20];
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().map_err(|e| e.to_string())?.into_owned();
        if saves.iter().any(|s| name.starts_with(s.as_str())) {
            continue;
        }
        let Some(rel) = safe_relative(&name) else { return Err(format!("{name} leads out of the folder")) }; // not translated: for the log
        let out = to.join(rel);
        let bad = |e: std::io::Error| format!("{}: {e}", out.display());
        if f.is_dir() {
            std::fs::create_dir_all(&out).map_err(bad)?;
            continue;
        }
        std::fs::create_dir_all(out.parent().unwrap_or(to)).map_err(bad)?;
        let (mode, time) = (f.unix_mode().map_or(0o644, |m| m & 0o777) | 0o600, f.last_modified().and_then(file_time));
        let mut w = File::options().write(true).create_new(true).open(&out).map_err(bad)?;
        // (never more than it says it is: the room was counted by that)
        let mut left = f.size();
        loop {
            if stop() {
                return Err("stopped".into()); // not translated: for the log
            }
            let n = f.read(&mut buf).map_err(|e| format!("{name}: {e}"))?; // not translated: for the log
            if n == 0 {
                break;
            }
            left = left.checked_sub(n as u64).ok_or("a file is larger than it says")?;
            w.write_all(&buf[..n]).map_err(bad)?;
        }
        if let Some(t) = time {
            let _ = w.set_modified(t);
        }
        let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode));
    }
    Ok(())
}

/// Bytes a bundle's files take unpacked.
pub(crate) fn unpacked_size(path: &Path) -> Result<u64, String> {
    let f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    (0..z.len()).try_fold(0u64, |n, i| Ok(n.saturating_add(z.by_index_raw(i).map_err(|e| e.to_string())?.size())))
}

/// Whether a folder has any file in it.
fn has_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).map(|mut d| d.next().is_some()).unwrap_or(false)
}

/// Where the saves a game had go before others take their place.
fn backup_folder(title: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    paths::gui_data().join("save-backups").join(util::slug(title)).join(stamp.to_string())
}

/// Saves moved to their backup.
fn set_aside(ctx: &Ctx, from: &Path, keep: &Path) -> Result<(), String> {
    let _ = std::fs::create_dir_all(keep.parent().unwrap_or(Path::new("/")));
    if std::fs::rename(from, keep).is_err() {
        let c = std::process::Command::new("cp").arg("-a").arg(from).arg(keep).status();
        if !c.is_ok_and(|s| s.success()) {
            return Err(t!("couldn't back up the saves in {folder}", folder = from.display()));
        }
        if from.is_dir() { std::fs::remove_dir_all(from) } else { std::fs::remove_file(from) }.map_err(|e| format!("{}: {e}", from.display()))?;
    }
    ctx.line(format!("The saves that were in {} are in {}", from.display(), keep.display()));
    Ok(())
}

/// Saves put where a game keeps them, as `target` says when it has some already. `backup`: the game's name, for its
/// backup folder.
#[allow(clippy::too_many_arguments)]
fn put_saves(ctx: &Ctx, src: &mut dyn Source, from: &str, to: &Path, target: &Target, backup: &str, done: &mut u64, total: u64)
             -> Result<(), String> {
    is_there(src, from, backup)?;
    if !has_files(to) {
        return src.unpack(ctx, from, to, Put::All, done, total);
    }
    match target.saves {
        SavesPolicy::Skip => {
            ctx.line(format!("Kept the saves in {}", to.display()));
            Ok(())
        }
        SavesPolicy::Newer => src.unpack(ctx, from, to, Put::Newer, done, total),
        SavesPolicy::Replace => {
            // the folder's place under the game's backup folder, so two folders of the same name don't meet
            let folder = backup_folder(backup);
            let keep = free_folder(folder.join(to.file_name().unwrap_or_default()));
            let real = std::fs::canonicalize(to).unwrap_or_else(|_| to.to_path_buf());
            set_aside(ctx, &real, &keep)?;
            target.made.borrow_mut().aside.push((backup.into(), folder));
            src.unpack(ctx, from, &real, Put::All, done, total)
        }
    }
}

/// The folder of a prefix's Windows user for this computer (made if it isn't there).
fn this_user_dir(prefix: &Path) -> PathBuf {
    let me = std::env::var("USER").ok().filter(|u| !u.is_empty() && !u.contains('/')).unwrap_or_else(|| "player".into());
    prefix.join("drive_c/users").join(me)
}

/// A place on drive C: from another computer; in a user's folder there, it is in this computer's user's here.
fn for_this_user(place: &Path) -> PathBuf {
    let parts: Vec<_> = place.iter().collect();
    match parts.as_slice() {
        [users, user, rest @ ..] if users.eq_ignore_ascii_case("users") && !user.eq_ignore_ascii_case("public") && !rest.is_empty() =>
            Path::new("users").join(this_user_dir(Path::new("")).file_name().unwrap_or_default()).join(rest.iter().collect::<PathBuf>()),
        _ => place.to_path_buf(),
    }
}

/// A Windows game's saves folders put into its prefix's user folder.
fn put_win_saves(ctx: &Ctx, src: &mut dyn Source, item: &Item, prefix: &Path, target: &Target, done: &mut u64, total: u64)
                 -> Result<(), String> {
    if item.saves.is_empty() {
        return Ok(());
    }
    ctx.step(t!("Putting back {title}'s saves", title = item.title));
    let user = this_user_dir(prefix);
    for s in &item.saves {
        let Some(place) = safe_save_place(&s.place) else { continue };
        // (an empty folder isn't sent)
        if s.size > 0 || src.has(&s.dir) {
            put_saves(ctx, src, &s.dir, &user.join(place), target, &item.title, done, total)?;
        }
    }
    Ok(())
}

/// A whole prefix from another computer made this one's: its Windows user's folder renamed for this computer's user,
/// and the other computer's user and home folder in its registry made this one's.
fn adopt_prefix(prefix: &Path, user: Option<&str>, home: Option<&str>) {
    let mine = this_user_dir(prefix);
    let me = mine.file_name().unwrap_or_default().to_string_lossy().to_string();
    let from = user.filter(|u| safe_relative(u).is_some_and(|p| p.components().count() == 1)).unwrap_or_default();
    if !from.is_empty() && from != me {
        let theirs = prefix.join("drive_c/users").join(from);
        if theirs.is_dir() && !mine.exists() {
            let _ = std::fs::rename(&theirs, &mine);
        }
    }
    let my_home = paths::home().to_string_lossy().trim_end_matches('/').to_string();
    let their_home = home.map(|h| h.trim_end_matches('/').to_string()).filter(|h| h.starts_with('/') && h.len() > 1);
    for f in ["system.reg", "user.reg", "userdef.reg"] {
        let p = prefix.join(f);
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let mut new = crate::export::rename_user_in_reg(&text, from, &me);
        if let Some(h) = &their_home {
            if *h != my_home {
                new = new.replace(&format!("Z:{}", h.replace('/', "\\\\")), &format!("Z:{}", my_home.replace('/', "\\\\")));
            }
        }
        if new != text {
            let _ = util::write_atomic(&p, new.as_bytes());
        }
    }
}

/// A Store app's settings file as another computer had it, written to `file` as Pogue writes it itself: bash reads it,
/// so nothing of the other's text goes in as it came. `here`: the options it has on this computer, whose network settings
/// stay. What was left out is returned.
fn foreign_options(text: &[u8], file: &Path, app_dir: &Path, here: &crate::apps::AppOptions) -> std::io::Result<Vec<String>> {
    let text = String::from_utf8_lossy(text);
    let dir = file.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(dir)?;
    // (read only, never by bash)
    let theirs = file.with_extension("env.bundle");
    util::write_atomic(&theirs, text.as_bytes())?;
    let mut o = crate::apps::AppOptions::load_with_defaults(&theirs, here.offline_default, here.block_net_default);
    let _ = std::fs::remove_file(&theirs);
    let mut dropped: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#') && !l.contains('='))
        .map(|l| l.chars().take(80).collect()).collect();
    if o.net.is_some() {
        dropped.push("the network settings".into());
    }
    o.net = here.net;
    // (reading it already leaves out one that leads elsewhere)
    let named = text.lines().any(|l| l.trim().trim_start_matches("export ").starts_with("UWP_EXE="));
    o.exe = o.exe.take().filter(|exe| safe_relative(&exe.replace('\\', "/")).is_some()
        && util::find_case_insensitive(app_dir, exe).is_some_and(|p| p.is_file()));
    if named && o.exe.is_none() {
        dropped.push("UWP_EXE".into());
    }
    let (extra, unsafe_ones) = safe_env(&o.extra);
    o.extra = extra;
    dropped.extend(unsafe_ones);
    o.save(file)?;
    Ok(dropped)
}

/// Another computer's NAME=value lines without those that may not be set from outside, and the names left out. (The
/// network's settings are this computer's own.)
fn safe_env(lines: &str) -> (String, Vec<String>) {
    let (mut kept, mut dropped) = (Vec::new(), Vec::new());
    for line in lines.lines() {
        let Some((k, _)) = line.trim().split_once('=') else { continue };
        let k = k.trim().trim_start_matches("export ").trim();
        if crate::knownapps_schema::env_name_safe(k) && k != crate::netlimit::WINE_NET && k != crate::netlimit::WINE_BLOCK_NET {
            kept.push(line);
        } else {
            dropped.push(k.chars().take(80).collect());
        }
    }
    (kept.join("\n"), dropped)
}

/// Set the chosen games up here from a bundle's files.
#[allow(clippy::too_many_arguments)]
pub(crate) fn import_from(ctx: &Ctx, rt: &Runtime, m: &Manifest, src: &mut dyn Source, games: &[(String, String)], launcher: bool,
                          set_up: &[String], target: &Target) -> Result<String, String> {
    let chosen: Vec<(&Item, &String)> = games.iter()
        .filter_map(|(id, title)| m.games.iter().find(|g| &g.id == id).map(|g| (g, title))).collect();
    let total: u64 = chosen.iter().map(|(g, _)| g.size).fold(0, u64::saturating_add);
    let mut done = 0u64;
    let _putting = crate::gamesdir::putting();
    // a folder several games share is unpacked once
    let own_prefixes = target.own_prefixes || crate::settings::Settings::load().own_prefixes;
    let mut own_of = std::collections::HashMap::new();
    let mut unpacked: BTreeMap<usize, PathBuf> = BTreeMap::new();
    let (mut added, mut saved) = (Vec::new(), Vec::new());
    let mut select = None;
    let apps_here = || crate::apps::load(rt).unwrap_or_default();
    for (item, title) in chosen {
        // only its saves, for the game here
        if let Some(here) = target.saves_for.get(&item.id) {
            let asked = target.made.borrow().aside.len();
            let mut put = true;
            if let Some(id) = here.strip_prefix("win:") {
                let g = wingames::load(id).ok_or_else(|| t!("{title} isn't set up here any more", title))?;
                put_win_saves(ctx, src, item, &g.prefix, target, &mut done, total)?;
            } else if let Some((c, id)) = here.split_once(':').and_then(|(s, id)| Some((crate::consoles::Console::of(crate::others::Source::from_key(s)?)?, id))) {
                put = put_progress(ctx, src, c, id, item, title, target, &mut done, total)?;
            } else if let Some(app) = apps_here().into_iter().find(|a| a.id() == *here) {
                ctx.step(t!("Putting back {title}'s saves", title));
                let data = std::fs::canonicalize(&app.data_dir).unwrap_or(app.data_dir.clone());
                put_saves(ctx, src, &format!("{}data/", item.dir), &data, target, title, &mut done, total)?;
            }
            target.made.borrow_mut().aside.truncate(asked);
            select = Some(here.clone());
            if put {
                saved.push(title.clone());
            }
            continue;
        }
        if item.kind == "console" {
            put_console(ctx, src, m, item, title, target, launcher, &mut done, total)?;
            added.push(title.clone());
            continue;
        }
        if item.kind == "store" {
            let name = item.package.clone().unwrap_or_else(|| item.id.clone());
            if set_up.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                ctx.warning(t!("{title} is set up here already: left as it is", title));
                continue;
            }
            let pkg = package_folder(&target.base, &target.place(item, None), title, &name, item.version.as_deref().unwrap_or("0"))?;
            target.made(item, &pkg, true);
            ctx.step(t!("Unpacking {title}", title));
            unpack_noted(ctx, src, &format!("{}package/", item.dir), &pkg, true, &mut done, total)?;
            let how = crate::uwp::Setup { path: pkg, shortcut: launcher, own_prefix: own_prefixes, download: true, ..Default::default() };
            crate::install::set_up(ctx, rt, &name, None, how)?;
            // its options, saves and what the list put in, as they were
            let app = apps_here().into_iter().find(|a| a.name == name && a.slot.is_none() && a.error.is_none());
            if let Some(app) = app {
                if let Some(env) = src.entry(&format!("{}settings.env", item.dir)) {
                    if let Some(d) = app.settings_file.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    let here = crate::export::app_options(rt, &app);
                    let dropped = foreign_options(&env, &app.settings_file, &app.app_dir, &here)
                        .map_err(|e| format!("{}: {e}", app.settings_file.display()))?;
                    if !dropped.is_empty() {
                        ctx.line(format!("Left out of {title}'s options: {}", dropped.join(", ")));
                    }
                }
                if let Some(list) = src.entry(&format!("{}addons.json", item.dir)).and_then(|l| serde_json::from_slice::<crate::dlc::Catalogue>(&l).ok()) {
                    crate::dlc::came_along(&name, &list);
                }
                if let Some(rec) = src.entry(&format!("{}known.json", item.dir)) {
                    if let Some(p) = crate::knownapps::record_file(&name) {
                        let _ = std::fs::create_dir_all(p.parent().unwrap_or(Path::new("/")));
                        let _ = util::write_atomic(&p, &rec);
                    }
                }
                let from = format!("{}data/", item.dir);
                if !app.data_dir.as_os_str().is_empty() && src.has(&from) {
                    ctx.step(t!("Putting back {title}'s saves", title));
                    let data = std::fs::canonicalize(&app.data_dir).unwrap_or(app.data_dir.clone());
                    put_saves(ctx, src, &from, &data, target, title, &mut done, total)?;
                }
                if *title != app.title() {
                    ctx.ui(UiEvent::Renamed { name: name.clone(), title: title.clone() });
                }
                select = Some(app.id());
            }
            added.push(title.clone());
            continue;
        }
        // a Windows, Windows 3.x or DOS game
        let json = src.entry(&format!("{}game.json", item.dir)).ok_or_else(|| t!("{title}'s settings aren't in the bundle", title))?;
        let mut g: WinGame = serde_json::from_slice(&json).map_err(|e| t!("{title}'s settings can't be read: {e}", title, e))?;
        let retro = matches!(g.kind, Some(GameKind::Dos | GameKind::Win3x | GameKind::Os(_)));
        // its program, starting folder and CD images are in its folder, as they were sent
        let inside = |p: &Path| p.to_str().and_then(safe_relative);
        if inside(&g.exe).is_none() {
            return Err(t!("{title}'s program isn't in the bundle ({file})", title, file = g.exe.display()));
        }
        g.workdir = g.workdir.take().filter(|w| inside(w).is_some());
        g.cd_image = g.cd_image.split(';').map(str::trim).filter(|c| safe_relative(c).is_some()).collect::<Vec<_>>().join(";");
        let (env, dropped) = safe_env(&g.env);
        if !dropped.is_empty() {
            ctx.line(format!("Left out of {title}'s variables: {}", dropped.join(", ")));
        }
        g.env = env;
        // what it may reach is as for any game added here
        g.net = None;
        let fi = item.folder.ok_or_else(|| t!("{title} has no folder in the bundle", title))?;
        let folder = m.folders.get(fi).ok_or_else(|| t!("{title}'s folder isn't in the bundle", title))?;
        // Settings' "Each app gets its own prefix": one for the games of a folder, which stay together
        let own = own_prefixes && !folder.prefix;
        let shared = if own {
            own_of.entry(fi).or_insert_with(|| paths::new_app_prefix(&util::slug(title), &[])).clone()
        } else if retro {
            paths::retro_prefix()
        } else {
            paths::default_prefix()
        };
        let name = safe_relative(&folder.name).filter(|p| p.components().count() == 1).unwrap_or_else(|| PathBuf::from(util::slug(title)));
        let root = match unpacked.get(&fi) {
            Some(r) => {
                target.made(item, r, false);
                r.clone()
            }
            None => {
                let root = if folder.prefix {
                    new_folder(&target.base, target.place(item, Some(&g)).join(&name))?
                } else {
                    let root = match folder.drive_c.as_deref().and_then(safe_relative) {
                        Some(rel) => free_folder(shared.join("drive_c").join(for_this_user(&rel))),
                        None => new_folder(&target.base, target.place(item, Some(&g)).join(&name))?,
                    };
                    if g.runner.on_ours() || wingames::umu().is_none() {
                        wingames::ensure_prefix(ctx, rt, &shared, Runner::WinePogue)?;
                    }
                    std::fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
                    root
                };
                target.made(item, &root, true);
                ctx.step(t!("Unpacking {title} into {folder}", title, folder = root.display()));
                let one = m.games.iter().filter(|g| g.folder == Some(fi)).count() == 1;
                let names = unpack_noted(ctx, src, &folder.dir, &root, one, &mut done, total)?;
                if folder.prefix {
                    adopt_prefix(&root, folder.user.as_deref(), folder.home.as_deref());
                    // (its user has another name now)
                    let here = names.iter().filter_map(|n| Some(Path::new("drive_c").join(for_this_user(n.strip_prefix("drive_c").ok()?))));
                    crate::removal::add(&root, &here.collect::<Vec<_>>(), false);
                }
                unpacked.insert(fi, root.clone());
                root
            }
        };
        let prefix = if folder.prefix { root.clone() } else { shared };
        g.id = wingames::new_id(title);
        g.title = title.clone();
        let here = |p: PathBuf| match p.strip_prefix("drive_c") {
            Ok(place) if folder.prefix => root.join("drive_c").join(for_this_user(place)),
            _ => root.join(p),
        };
        // (a whole Windows of version 3 or older is its folder)
        g.exe = if g.os.is_some() && g.exe.as_os_str().is_empty() { root.clone() } else { here(g.exe) };
        if let Some(os) = &mut g.os {
            os.disk = g.exe.clone();
            os.install = None;
            if let Some(dos) = &mut os.dos {
                dos.disk = crate::dosboot::dos_copy(&g.id);
                let floppy = src.entry(&format!("{}msdos.img", item.dir)).unwrap_or_default();
                std::fs::create_dir_all(dos.disk.parent().unwrap_or(&root)).and_then(|_| util::write_atomic(&dos.disk, &floppy))
                    .map_err(|e| format!("{}: {e}", dos.disk.display()))?;
            }
        }
        g.workdir = g.workdir.take().map(here);
        g.cd_image = g.cd_image.split(';').filter(|s| !s.is_empty())
            .map(|c| root.join(c).to_string_lossy().to_string()).collect::<Vec<_>>().join(";");
        g.prefix = prefix.clone();
        // a prefix of its own Pogue put here: removing the game may offer to delete it
        g.created_prefix = folder.prefix || own;
        if g.runner == Runner::Umu && wingames::umu().is_none() {
            ctx.warning(t!("{title} ran with Proton (umu-run), which isn't installed here: it runs with wine-pogue's Wine", title));
            g.runner = Runner::WinePogue;
        }
        // (it is remembered: once that runner is here, the game runs on it)
        if let Some(f) = crate::runners::chosen(&g).filter(|f| !f.installed()) {
            ctx.warning(t!("{title} is set to run with {runner}, which isn't here: until you download it in Settings, it runs with wine-pogue's Wine", title, runner = f.name()));
        }
        g.exe_hash = None;
        if !(g.exe.is_file() || g.os.is_some() && g.exe.is_dir()) || !g.exe.starts_with(&root) {
            return Err(t!("{title}'s program isn't in the bundle ({file})", title, file = g.exe.display()));
        }
        put_win_saves(ctx, src, item, &prefix, target, &mut done, total)?;
        // the list's pictures and options where the game has none of its own, then the pictures it came with
        crate::knownapps::update_game(&crate::knownapps::load(), &mut g);
        let mut pictures = false;
        for (name, file) in [("icon.png", g.icon()), ("cover.png", g.cover()), ("wide.png", g.wide())] {
            if let Some(png) = src.entry(&format!("{}{name}", item.dir)) {
                util::write_atomic(&file, &png).map_err(|e| format!("{}: {e}", file.display()))?;
                pictures |= name == "icon.png";
            }
        }
        if !pictures && g.os.is_none() {
            let _ = wingames::save_icon(rt, &g.exe, &g.icon());
        }
        g.save()?;
        if launcher {
            let icon = g.icon();
            if let Err(e) = crate::others::write_launcher(&format!("win:{}", g.id), &g.title, icon.is_file().then_some(icon.as_path())) {
                ctx.warning(t!("no menu launcher: {e}", e));
            }
        }
        select = Some(format!("win:{}", g.id));
        added.push(title.clone());
    }
    ctx.ui(UiEvent::RefreshApps { select });
    let Made { mut notes, aside, .. } = target.made.borrow().clone();
    let mut told = std::collections::HashSet::new();
    notes.extend(aside.iter().filter(|a| told.insert(*a)).map(|(title, folder)| t!("The saves of {title} that were here before are now in {folder}", title, folder = folder.display())));
    let games = match added.len() {
        0 if saved.is_empty() && !notes.is_empty() => return Err(notes.join("\n")),
        0 if saved.is_empty() => return Err(t!("nothing was added").into()),
        0 => None,
        1 => Some(t!("{title} is in the library", title = added[0])),
        n => Some(tn!(n, "{n} game is in the library: {titles}", "{n} games are in the library: {titles}", titles = added.join(", "))),
    };
    let saves = (!saved.is_empty()).then(|| t!("Saves in place: {titles}", titles = saved.join(", ")));
    Ok(games.into_iter().chain(saves).chain(notes).collect::<Vec<_>>().join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_travel_relative() {
        let g = WinGame { id: "stunts".into(), title: "Stunts".into(), exe: "/home/x/Games/Stunts/bin/STUNTS.EXE".into(),
                          workdir: Some("/home/x/Games/Stunts".into()), cd_image: "/home/x/Games/Stunts/cd.cue".into(),
                          prefix: "/home/x/.local/share/pogue/prefixes/retro".into(), created_prefix: true, ..Default::default() };
        let root = game_root(&g);
        assert_eq!(root, PathBuf::from("/home/x/Games/Stunts"));
        let p = portable(&g, &root);
        assert_eq!(p.exe, PathBuf::from("bin/STUNTS.EXE"));
        assert_eq!(p.workdir, Some(PathBuf::from("")));
        assert_eq!(p.cd_image, "cd.cue");
        assert_eq!(p.prefix, PathBuf::new());
        // installed in a prefix: its folder there
        let g = WinGame { exe: "/p/drive_c/Program Files/Game/Bin/game.exe".into(), prefix: "/p".into(), ..Default::default() };
        assert_eq!(game_root(&g), PathBuf::from("/p/drive_c/Program Files/Game"));
    }

    #[test]
    fn saves_go_only_in_the_users_own_folders() {
        for ok in ["Documents/Kites", "documents/My Games/Kites", "Saved Games/Kites", "AppData/Roaming/Studio", "AppData/LocalLow/Studio/Game",
                   "AppData/Roaming/Microsoft/Kites"] {
            assert!(safe_save_place(ok).is_some(), "{ok}");
        }
        for bad in ["Documents", "Documents/My Games", "Saved Games", "AppData", "AppData/Roaming", "appdata/local", "Desktop/x", "DocumentsX/a",
                    "../Documents/x", "/Documents/x", "AppData/Roaming/Microsoft", "AppData/Roaming/microsoft/WINDOWS",
                    "AppData/Roaming/Microsoft/Windows/Start Menu", "appdata/roaming/Microsoft/Windows/start menu/Programs",
                    "Documents/x/StartUp"] {
            assert!(safe_save_place(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_sent_settings_file_runs_nothing() {
        let d = std::env::temp_dir().join(format!("pogue-bundle-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let pkg = d.join("pkg");
        std::fs::create_dir_all(pkg.join("Bin")).unwrap();
        std::fs::write(pkg.join("Bin/Game.exe"), "x").unwrap();
        let file = d.join("apps/x.env");
        let mark = d.join("ran");
        let m = mark.display();
        let text = format!("touch {m}\nexport FOO=$(touch {m})\nexport BAR=\"`touch {m}`\"\nexport BAZ='a'; touch {m}; '\'\n\
                            export LD_PRELOAD=/x.so\nexport WINE_UWP_BLOCK_NET=0\n$(touch {m})=1\nUWP_EXE='..\\x.exe'\n\
                            export WINE_APP_STORE_PACKAGES=\"$(touch {m})\"\nexport UWP_WRAPPER='mangohud; touch {m}'\n");
        let here = crate::apps::AppOptions { net: Some(crate::netlimit::Net::None), ..Default::default() };
        let dropped = foreign_options(text.as_bytes(), &file, &pkg, &here).unwrap();
        assert!(dropped.iter().any(|d| d == "LD_PRELOAD") && dropped.iter().any(|d| d == "UWP_EXE"), "{dropped:?}");
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(!written.contains("LD_PRELOAD") && written.contains("export WINE_UWP_BLOCK_NET=1"));
        assert!(std::process::Command::new("bash").args(["-c", "source \"$1\"", "bash"]).arg(&file).status().unwrap().success());
        assert!(!mark.exists());
        // a program in the package, and starting in a window, stay
        let here = crate::apps::AppOptions::default();
        let o = crate::apps::AppOptions { windowed: true, exe: Some("Bin\\Game.exe".into()), ..Default::default() };
        o.save(&file).unwrap();
        let text = std::fs::read(&file).unwrap();
        assert!(foreign_options(&text, &file, &pkg, &here).unwrap().is_empty());
        assert_eq!(crate::apps::AppOptions::load(&file), o);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_file_larger_than_it_says_stops_the_unpacking() {
        let d = std::env::temp_dir().join(format!("pogue-bundle-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("a.zip");
        let mut w = zip::ZipWriter::new(File::create(&path).unwrap());
        w.start_file("g/file", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        w.write_all(&[7u8; 1000]).unwrap();
        w.finish().unwrap();
        // the size its central directory gives made smaller
        let mut bytes = std::fs::read(&path).unwrap();
        let at = bytes.windows(4).position(|x| x == b"PK\x01\x02").unwrap() + 24;
        bytes[at..at + 4].copy_from_slice(&10u32.to_le_bytes());
        std::fs::write(&path, bytes).unwrap();
        let mut src = ZipSource(zip::ZipArchive::new(File::open(&path).unwrap()).unwrap());
        let mut done = 0;
        assert!(src.unpack(&Ctx::quiet(), "g/", &d.join("out"), Put::All, &mut done, 1000).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn unsafe_names_are_refused() {
        assert!(safe_relative("a/b.txt").is_some());
        assert!(safe_relative("../x").is_none());
        assert!(safe_relative("/etc/passwd").is_none());
        assert!(safe_relative("a/../../x").is_none());
    }

    #[test]
    fn a_store_apps_folder_is_in_the_games_folder() {
        let base = std::env::temp_dir().join(format!("pogue-bundle-names-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        assert_eq!(package_folder(&base, &base, "My Game", "Some.Game", "1.2.3.4").unwrap(), base.join(util::slug("My Game")).join("Some.Game_1.2.3.4"));
        for name in ["../../x", "/x", "", ".", "..", "a/b"] {
            assert!(package_folder(&base, &base, "My Game", name, "1").is_err(), "{name}");
        }
        for version in ["/../../x", "../x", "..", ""] {
            let p = package_folder(&base, &base, "My Game", "Some.Game", version).unwrap();
            assert_eq!(p.parent(), Some(base.join(util::slug("My Game")).as_path()), "{version}");
        }
    }

    #[test]
    fn bundles_round_trip() {
        let tmp = std::env::temp_dir().join(format!("pogue-bundle-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let src = tmp.join("src/Game");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("GAME.EXE"), b"MZ").unwrap();
        std::fs::write(src.join("sub/data.png"), b"png").unwrap();
        let mut plan = Plan::default();
        plan.add_dir(&src, "folders/0/");
        let names: Vec<&str> = plan.entries.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(names, ["folders/0/GAME.EXE", "folders/0/sub/data.png"]);
        assert_eq!(free_folder(src.clone()), tmp.join("src/Game (2)"));
        assert_eq!(free_folder(tmp.join("src/Other")), tmp.join("src/Other"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A .zip of these files, its lists of them changed by `change` (the start of each is given).
    fn odd_zip(at: &Path, files: &[(&str, &[u8])], change: impl Fn(&mut [u8])) {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(text).unwrap();
        }
        let mut b = z.finish().unwrap().into_inner();
        for i in 0..b.len() - 4 {
            if b[i..].starts_with(b"PK\x01\x02") {
                change(&mut b[i..]);
            }
        }
        std::fs::write(at, b).unwrap();
    }

    /// What was sent isn't there any more: an error, and the saves here stay where they are.
    #[test]
    fn saves_that_are_gone() {
        let tmp = std::env::temp_dir().join(format!("pogue-bundle-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("here")).unwrap();
        std::fs::write(tmp.join("here/slot1.sav"), "mine").unwrap();
        let mut src = DirSource { root: tmp.join("files") };
        let target = Target { saves: SavesPolicy::Replace, ..Default::default() };
        assert!(put_saves(&Ctx::quiet(), &mut src, "games/x/saves/0/", &tmp.join("here"), &target, "Kites", &mut 0, 1).is_err());
        assert_eq!(std::fs::read_to_string(tmp.join("here/slot1.sav")).unwrap(), "mine");
        assert!(src.unpack(&Ctx::quiet(), "games/x/saves/0/", &tmp.join("there"), Put::All, &mut 0, 1).is_err());
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn odd_archives_do_no_harm() {
        let tmp = std::env::temp_dir().join(format!("pogue-bundle-odd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let (file, to) = (tmp.join("odd.pogue"), tmp.join("in/to"));
        let ctx = Ctx::quiet();
        let open = |f: &Path| ZipSource(zip::ZipArchive::new(File::open(f).unwrap()).unwrap());
        let unpack = |f: &Path| {
            let _ = std::fs::remove_dir_all(&to);
            open(f).unpack(&ctx, "g/", &to, Put::All, &mut 0, 1)
        };
        // names that lead elsewhere are left out, or the whole of it is refused
        odd_zip(&file, &[("g/a", b"a"), ("g/../../out", b"x"), ("g//out", b"x"), ("../out", b"x")], |_| {});
        unpack(&file).unwrap();
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(tmp.join("in")).unwrap().count(), 1);
        assert!(unpack_without_saves(&file, &Manifest::default(), &tmp.join("whole"), &|| false).is_err());
        assert!(!tmp.join("out").exists());
        // more in a file than it says
        odd_zip(&file, &[("g/a", &[7; 5000])], |list| list[24..28].copy_from_slice(&10u32.to_le_bytes()));
        assert_eq!(unpacked_size(&file).unwrap(), 10);
        assert!(unpack(&file).is_err());
        assert!(std::fs::metadata(to.join("a")).unwrap().len() <= 10);
        assert!(unpack_without_saves(&file, &Manifest::default(), &tmp.join("larger"), &|| false).is_err());
        // names in another alphabet, said to be in UTF-8 or not
        odd_zip(&file, &[("g/caf\u{e9}", b"a")], |list| list[9] &= !8);
        unpack(&file).unwrap();
        assert!(to.join("caf\u{e9}").exists());
        // locked with a password, or packed in a way that isn't known: an error
        odd_zip(&file, &[("g/a", b"a")], |list| list[8] |= 1);
        assert!(unpack(&file).is_err());
        odd_zip(&file, &[("g/a", b"a")], |list| list[10] = 9);
        assert!(unpack(&file).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Lists that are broken, or nested so deeply that reading them could use up the stack: refused, and the next is read.
    #[test]
    fn a_broken_list_is_refused() {
        let file = std::env::temp_dir().join(format!("pogue-bundle-list-{}.pogue", std::process::id()));
        let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        // (each layer a text of its own inside the one around it)
        let mut layers = "1".to_string();
        for _ in 0..400 {
            let text = deep(120).replacen("[]", &format!("[{layers}]"), 1).replace('\\', "\\u005c").replace('"', "\\u0022");
            layers = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
        }
        let read_list = |list: &str| {
            odd_zip(&file, &[(MANIFEST, list.as_bytes())], |_| {});
            read(&file)
        };
        for bad in ["", "{", "[", r#"{"games":[}"#, "{\"\u{e9}", r#"{"format":true}"#, &deep(100_000), &format!(r#"{{"games":{}}}"#, deep(100_000)),
                    &format!(r#"{{"games":{layers}}}"#), &format!(r#"{{"made_by":{layers}}}"#)] {
            assert!(read_list(bad).is_err(), "{bad:.60}");
        }
        // (what isn't known is passed over, as a newer Pogue's)
        assert!(read_list(&layers).unwrap().games.is_empty());
        assert_eq!(read_list(r#"{"format":1,"games":[{"title":"One"}]}"#).unwrap().games[0].title, "One");
        let _ = std::fs::remove_file(&file);
    }

    /// Many ends, each naming the same long list, which breaks off: looked through once.
    #[test]
    fn an_archive_made_to_keep_it_busy_is_refused_at_once() {
        let file = std::env::temp_dir().join(format!("pogue-bundle-busy-{}.pogue", std::process::id()));
        const FILES: u16 = 20_000;
        let mut b = vec![b'x'];
        for _ in 0..FILES {
            b.extend_from_slice(b"PK\x01\x02");
            b.extend_from_slice(&[0; 42]);
        }
        let size = b.len() as u32 - 1;
        b.extend_from_slice(&[0; 46]);
        for _ in 0..1000 {
            b.extend_from_slice(b"PK\x05\x06\0\0\0\0");
            b.extend_from_slice(&[(FILES + 1).to_le_bytes(); 2].concat());
            b.extend_from_slice(&[size.to_le_bytes(), 1u32.to_le_bytes()].concat());
            b.extend_from_slice(&[0; 2]);
        }
        std::fs::write(&file, b).unwrap();
        let begun = std::time::Instant::now();
        assert!(read(&file).is_err());
        assert!(begun.elapsed().as_secs() < 5, "{:?}", begun.elapsed());
        let _ = std::fs::remove_file(&file);
    }
}
