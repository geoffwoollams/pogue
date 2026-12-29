//! What goes with a game that is removed, when the player ticks its files or its saves too: which folders and files are its
//! own, which must stay whatever is ticked, and the deleting itself.
//!
//! Nothing is deleted that another game of the library is in or uses, nor a folder that isn't a game's (`World`). That is
//! looked at when the window opens and again right before anything goes (`run`); what isn't the same any more stops it before
//! anything was changed. No link is followed: one that is a game's folder goes itself, and what it leads to stays.
use crate::apps::App;
use crate::bundle;
use crate::consoles::{Console, Known};
use crate::jobs::{Ctx, UiEvent};
use crate::others::Source;
use crate::runtime::Runtime;
use crate::settings::{Settings, State};
use crate::wingames::{self, GameKind, WinGame};
use crate::{paths, play, saves, uwp};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

// --------------------------------------------------------------------------------------------------------------- paths

/// Every place that is passed on the way to `p`, links and what they lead to among them, and where it ends.
fn trail(p: &Path) -> (Vec<PathBuf>, PathBuf) {
    let parts = |p: &Path| p.components().rev().map(|c| c.as_os_str().to_os_string()).collect::<Vec<OsString>>();
    let (mut todo, mut at, mut passed, mut links) = (parts(p), PathBuf::from("/"), Vec::new(), 0);
    while let Some(c) = todo.pop() {
        match Path::new(&c).components().next() {
            Some(Component::RootDir) => at = PathBuf::from("/"),
            Some(Component::ParentDir) => {
                at.pop();
            }
            Some(Component::Normal(n)) => {
                let next = at.join(n);
                passed.push(next.clone());
                match std::fs::read_link(&next) {
                    Ok(to) if links < 40 => {
                        links += 1;
                        todo.extend(parts(&to));
                    }
                    _ => at = next,
                }
            }
            _ => {}
        }
    }
    (passed, at)
}

/// Where something itself is: its folder's links resolved, not its own.
fn place(p: &Path) -> Option<PathBuf> {
    if !p.is_absolute() || p.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    Some(trail(p.parent()?).1.join(p.file_name()?))
}

/// Whether something is said about a place, but not which it is.
fn is_nowhere(p: &Path) -> bool {
    !p.as_os_str().is_empty() && place(p).is_none()
}

fn is_link(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink())
}

fn is_there(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// Whether `p` is `at` or in it, also under another name of the same folder: a drive where big and small letters are the
/// same, or a folder that is mounted in two places.
fn is_in(p: &Path, at: &Path) -> bool {
    let id = |p: &Path| p.symlink_metadata().ok().map(|m| (m.dev(), m.ino()));
    p.starts_with(at) || id(at).is_some_and(|it| p.ancestors().any(|a| id(a) == Some(it)))
}

fn small(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// Names of folders that hold games, or anything, and are none themselves (as `saves::norm` has them). The consoles' names
/// are too.
const HOLD_MANY: &[&str] = &["games", "mygames", "roms", "rom", "isos", "iso", "discs", "disks", "discimages", "images", "downloads", "desktop", "documents",
    "videos", "music", "pictures", "programs", "programfiles", "programfilesx86", "apps", "applications", "software", "tmp", "temp", "trash", "backup", "backups",
    "windows", "dos", "msdos", "linux", "android", "pc", "consoles", "emulation", "emulators", "misc", "storage", "media", "mnt", "share", "shared", "public", "home",
    "steam", "steamlibrary", "steamapps", "common", "epicgames", "goggames", "gog", "goggalaxy", "origingames", "eagames", "ubisoft", "ubisoftgamelauncher",
    "battlenet", "rockstargames", "amazongames", "heroic", "lutris", "bottles", "pogue", "prefixes", "uwp", "sega", "nintendo", "xbox360", "playstation",
    "ps1", "ps2", "ps3", "ds", "snes", "nes", "gba", "gbc", "gb", "n64", "genesis", "megadrive", "mastersystem", "gamegear", "scummvm", "flash", "wii"];

fn holds_many(name: &str) -> bool {
    let n = saves::norm(name);
    // ("Old Games", "My ROMs (new)")
    let words = ["games", "roms", "isos", "downloads", "backups", "emulators", "programs", "apps"];
    if name.split(|c: char| !c.is_alphanumeric()).any(|w| words.contains(&w.to_lowercase().as_str())) {
        return true;
    }
    HOLD_MANY.contains(&n.as_str()) || Console::ALL.iter().any(|c| n == saves::norm(c.source().key()) || n == saves::norm(c.label()))
}

/// Whether a place on a C: drive (in small letters, without the drive) is Windows' own, or for what several programs have.
fn windows_own(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
    let Some(last) = parts.last() else { return true };
    if parts[0] == "windows" || (holds_many(last) && parts[0] != "users") {
        return true;
    }
    if parts[0].starts_with("program files") || parts[0] == "programdata" {
        return parts.len() == 1 || ["common files", "microsoft", "internet explorer", "windows nt", "windows media player", "package cache"].contains(&parts[1]);
    }
    if parts[0] != "users" {
        return false;
    }
    let mine = parts.get(2..).unwrap_or_default();
    const USERS: &[&str] = &["appdata", "appdata/local", "appdata/roaming", "appdata/locallow", "appdata/local/programs", "appdata/local/packages", "documents/my games",
                             "my documents", "my documents/my games", "application data", "local settings", "local settings/application data", "saved games", "contacts",
                             "favorites", "links", "searches", "templates", "start menu", "public"];
    mine.is_empty() || USERS.contains(&mine.join("/").as_str()) || mine.contains(&"microsoft") || mine.contains(&"temp") || mine.len() == 1 && holds_many(last)
}

/// Why something at this place (its links resolved) isn't one game's, as far as its place and name say.
fn is_general(at: &Path) -> bool {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
    if at.components().count() < 3 {
        return true;
    }
    let parts: Vec<_> = at.components().collect();
    if let Some(i) = parts.iter().rposition(|c| c.as_os_str().eq_ignore_ascii_case("drive_c")) {
        return windows_own(&small(&parts[i + 1..].iter().collect::<PathBuf>()));
    }
    // (a prefix, or what Wine keeps in one)
    let real_dir = at.is_dir() && !is_link(at);
    if real_dir && at.join("drive_c").is_dir() || at.ancestors().skip(1).any(|a| a.join("drive_c").is_dir() && a.join("system.reg").exists()) {
        return true;
    }
    real_dir && holds_many(&name(at))
}

// ----------------------------------------------------------------------------------------------------------- the others

/// Why something stays.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    /// This game uses it too.
    Used(String),
    /// It isn't only the game's.
    General,
    Gone,
    NoSaves,
    /// The saves are in the game's own files.
    InFiles,
    /// Not all of the library could be read.
    Unsure,
}

impl Why {
    pub fn text(&self, title: &str) -> String {
        match self {
            Why::Used(other) => t!("{title} uses this too, so it stays.", title = other),
            Why::General => t!("Its folder isn't only this game's, so it stays.").into(),
            Why::Gone => t!("{title}'s files aren't there", title),
            Why::NoSaves => t!("No saves were found.").into(),
            Why::InFiles => t!("Its saves are among its files and go with them.").into(),
            Why::Unsure => t!("Pogue couldn't read all of its library, so this stays.").into(),
        }
    }
}

struct Use {
    title: String,
    passed: Vec<PathBuf>,
    at: PathBuf,
    /// A folder that is the other game's: nothing in it goes either.
    own: bool,
}

/// What must stay whatever is ticked: the other games', and the folders that are nobody's.
#[derive(Default)]
pub struct World {
    never: Vec<PathBuf>,
    /// Pogue's own folders, where only some places are games'.
    inside: Vec<PathBuf>,
    uses: Vec<Use>,
    unsure: bool,
}

/// Which entries of the library are the one being removed.
#[derive(Debug, Clone, PartialEq)]
enum Entry {
    Other(String),
    /// A Store app, in the data folder of a version of its own or the one for all: with every version kept there.
    Store { home: Option<PathBuf>, name: String },
    /// One version of those that isn't in use.
    Slot { name: String, slot: String },
}

impl World {
    fn never(&mut self, p: PathBuf) {
        if p.is_absolute() {
            let (passed, at) = trail(&p);
            self.never.extend(passed.into_iter().chain([at]));
        }
    }

    fn uses(&mut self, title: &str, p: &Path, own: bool) {
        if p.is_absolute() {
            let (passed, at) = trail(p);
            let own = own && !is_general(&at) && !self.never.iter().any(|n| n.starts_with(&at));
            self.uses.push(Use { title: title.into(), passed, at, own });
        } else if !p.as_os_str().is_empty() {
            // (from where, nobody knows)
            self.unsure = true;
        }
    }

    /// The folders that are nobody's.
    fn places(settings: &Settings) -> World {
        let mut w = World::default();
        let home = paths::home();
        let read = |config: PathBuf| std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
        let named = read(paths::desktop_config_home()) + "\n" + &if paths::DEV { read(paths::config_home()) } else { String::new() };
        let named = named.lines().filter_map(|l| Some(l.trim().strip_prefix("XDG_")?.split_once("_DIR=")?.1.trim_matches('"').replace("$HOME", &home.to_string_lossy())));
        for p in named.map(PathBuf::from).chain(["Desktop", "Downloads", "Documents", "Music", "Pictures", "Videos", "Public", "Templates"].map(|d| home.join(d)))
            .chain([home.clone(), paths::downloads(), paths::games_root(), paths::data_home(), paths::config_home(), paths::cache_home(),
                    paths::default_prefix(), paths::retro_prefix(), paths::uwp_prefix(), paths::app_prefixes(), crate::guestsetup::systems_dir(), paths::runners()])
            .chain(crate::gamesdir::shared_of(settings)).chain(settings.library_folders.iter().cloned()).chain(settings.custom_runtime.iter().cloned()) {
            w.never(p);
        }
        #[cfg(feature = "dev")]
        for p in crate::dev::never_deleted() {
            w.never(p);
        }
        for d in ["bin", "src", "code", "Code", "dev", "work", "projects", "Projects", "Nextcloud", "Dropbox", "OneDrive", "Sync", "snap"] {
            w.never(home.join(d));
        }
        // (what programs keep there)
        w.never.extend(std::fs::read_dir(trail(&home).1).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))));
        for p in [paths::gui_data(), paths::uwp_data(), paths::gui_config(), paths::gui_cache()] {
            w.never(p.clone());
            w.inside.push(trail(&p).1);
        }
        // every drive's top
        w.never.extend(crate::gamesdir::mounts());
        w
    }

    /// As it is now, without the game being removed.
    fn now(but: &Entry) -> World {
        // (a file that can't be read may name a library folder, or a launcher whose games are shown)
        let cut = match std::fs::read(paths::gui_config().join("settings.json")) {
            Ok(d) => serde_json::from_slice::<Settings>(&d).is_err(),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        };
        let settings = Settings::load();
        let mut w = World::places(&settings);
        w.unsure = cut;
        let renamed = State::load().renamed;
        let named = |id: &str, title: &str| renamed.get(id).cloned().unwrap_or_else(|| title.to_string());
        // Windows and DOS games
        for e in std::fs::read_dir(wingames::dir()).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")) {
            let Some(g) = std::fs::read(e.path()).ok().and_then(|d| serde_json::from_slice::<WinGame>(&d).ok()) else {
                w.unsure = true;
                continue;
            };
            let id = format!("win:{}", g.id);
            if *but == Entry::Other(id.clone()) {
                continue;
            }
            let title = named(&id, &g.title);
            w.uses(&title, &g.exe, false);
            w.uses(&title, &g.prefix, false);
            if g.os.is_none() {
                w.uses(&title, &own_folder(&g), true);
            }
            for p in g.workdir.iter().cloned().chain(wingames::cd_images(&g)).chain(started_with(&g)) {
                w.uses(&title, &p, false);
                listed(&p, 3).iter().for_each(|p| w.uses(&title, p, false));
            }
            if let Some(os) = &g.os {
                let is_dir = os.disk.is_dir();
                w.uses(&title, &os.disk, is_dir);
                if let Some(d) = &os.dos {
                    w.uses(&title, &d.disk, false);
                }
                w.uses(&title, &crate::guestsetup::systems_dir().join(&g.id), true);
            }
        }
        // the consoles'
        for c in Console::ALL {
            match c.games_read() {
                Err(()) => w.unsure = true,
                Ok(all) => for (id, k) in &all {
                    let id = format!("{}:{id}", c.source().key());
                    if *but == Entry::Other(id.clone()) {
                        continue;
                    }
                    let title = named(&id, &k.name);
                    for p in std::iter::once(&k.path).chain(&k.discs) {
                        w.uses(&title, p, false);
                        listed(p, 3).iter().for_each(|p| w.uses(&title, p, false));
                    }
                    for p in console_files(c, k).unwrap_or_default() {
                        w.uses(&title, &p, p.is_dir());
                    }
                }
            }
        }
        // Store apps, with every version of them
        let shown = crate::apps::Cached::load().uwp;
        for home in std::iter::once(None).chain(crate::apps::version_homes().into_iter().map(Some)) {
            let d = uwp::Data::of(home.as_deref());
            let mut names: BTreeSet<String> = d.list().into_iter().collect();
            for dir in [d.sources(), d.versions()] {
                for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    let n = e.file_name().to_string_lossy().to_string();
                    names.extend(if e.path().is_dir() { Some(n) } else { n.strip_suffix(".source").map(str::to_string) });
                }
            }
            for name in names {
                if *but == (Entry::Store { home: home.clone(), name: name.clone() }) {
                    continue;
                }
                let title = named(&name, shown.iter().find(|a| a.name == name).map_or(name.as_str(), |a| a.title()));
                if let Some(s) = d.read_source(&name) {
                    w.uses(&title, &s.pkg_dir, true);
                    if let Some(p) = &s.prefix {
                        w.uses(&title, p, false);
                    }
                } else if d.source_file(&name).symlink_metadata().is_ok() {
                    w.unsure = true;
                }
                w.unsure |= !slots_can_be_read(&d, &name);
                for (slot, source) in slots(&d, &name) {
                    if *but != (Entry::Slot { name: name.clone(), slot }) || home.is_some() {
                        w.uses(&title, &source, true);
                    }
                }
            }
        }
        // and what other launchers have, where the library shows it (not those that are this very app: Gui::rebuild_apps)
        let mine = match but {
            Entry::Store { home, name } => {
                let d = uwp::Data::of(home.as_deref());
                let s = d.read_source(name).unwrap_or_default();
                prefix_around(&s.pkg_dir).into_iter().chain(s.prefix).map(|p| trail(&p).1).collect()
            }
            _ => Vec::new(),
        };
        for g in crate::others::scan_launchers(&settings.sources_on) {
            if g.prefix.as_ref().is_some_and(|p| mine.contains(&trail(p).1)) {
                continue;
            }
            let title = named(&g.id, &g.title);
            if let Some(d) = &g.dir {
                w.uses(&title, d, true);
            }
            if let Some(p) = &g.prefix {
                w.uses(&title, p, false);
            }
        }
        w
    }

    /// Whether what is at this place (`place`) must stay. `prefix`: it is a whole prefix, one that Pogue made for the game.
    fn keeps(&self, at: &Path, prefix: bool) -> Option<Why> {
        if self.unsure {
            return Some(Why::Unsure);
        }
        #[cfg(feature = "dev")]
        if crate::dev::only_read(at) {
            return Some(Why::General);
        }
        if self.never.iter().any(|n| is_in(n, at)) || !prefix && is_general(at) || at.components().count() < 3 {
            return Some(Why::General);
        }
        if self.inside.iter().any(|d| is_in(at, d)) && !may_go_inside(at) {
            return Some(Why::General);
        }
        let other = self.uses.iter().find(|u| u.passed.iter().any(|p| is_in(p, at)) || u.own && is_in(at, &u.at))?;
        Some(Why::Used(other.title.clone()))
    }
}

/// The places among Pogue's own files that are one game's: its own prefix, what is on the C: drive of any, and a Windows.
fn may_go_inside(at: &Path) -> bool {
    let within = |d: PathBuf| at.strip_prefix(trail(&d).1).is_ok_and(|r| r.components().count() > 0);
    within(paths::app_prefixes()) || within(crate::guestsetup::systems_dir())
        || [paths::default_prefix(), paths::retro_prefix(), paths::uwp_prefix()].into_iter().any(|p| within(p.join("drive_c")))
}

/// Whether a folder has more than one game's things in it, as far as its name and place say.
pub fn is_shared_folder(d: &Path) -> bool {
    let at = trail(d).1;
    is_general(&at) || World::places(&Settings::load()).never.iter().any(|n| is_in(n, &at))
}

/// The files a list of discs or tracks names, wherever they are, and those of the lists it names.
fn listed(p: &Path, deep: u32) -> Vec<PathBuf> {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let is_list = ["m3u", "m3u8", "cue", "gdi", "ccd", "mds"].contains(&ext.as_str()) && p.metadata().is_ok_and(|m| m.is_file() && m.len() < 1 << 20);
    if !is_list || deep == 0 {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()).to_string();
    let quoted = |l: &str| l.split_once('"').and_then(|(_, r)| r.split_once('"')).map(|(n, _)| n.to_string());
    let names: Vec<String> = match ext.as_str() {
        "m3u" | "m3u8" => text.lines().map(|l| l.trim().trim_start_matches('\u{feff}').to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect(),
        "cue" => text.lines().map(str::trim).filter(|l| l.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file ")))
            .filter_map(|l| quoted(l).or_else(|| Some(l[5..].trim().rsplit_once(' ').map_or(&l[5..], |x| x.0).trim().to_string()))).collect(),
        "gdi" => text.lines().skip(1).filter_map(|l| quoted(l).or_else(|| l.split_whitespace().nth(4).map(str::to_string))).collect(),
        _ => Vec::new(),
    };
    let from = p.parent().unwrap_or(Path::new("/"));
    let mut out = crate::consoles::detect::parts(p).0;
    for n in names {
        // (from Windows, where capitals don't matter)
        let rest = Path::new(&n.replace('\\', "/")).to_path_buf();
        let start = if rest.is_absolute() { PathBuf::from("/") } else { from.to_path_buf() };
        let found = rest.components().try_fold(start, |d, c| match c {
            Component::ParentDir => Some(d.join("..")),
            Component::Normal(c) => crate::tiles::find_ci(&d, &c.to_string_lossy()),
            _ => Some(d),
        });
        out.extend(found);
    }
    out.sort();
    out.dedup();
    let more: Vec<PathBuf> = out.iter().filter(|o| *o != p).flat_map(|o| listed(o, deep - 1)).collect();
    out.extend(more);
    out
}

/// The files and folders a game is told of when it starts: in its arguments, and in the variables set for it.
fn started_with(g: &WinGame) -> Vec<PathBuf> {
    let from = g.workdir();
    let mut all = Vec::new();
    let words = wingames::split_args(&g.args).into_iter().chain(g.env.lines().filter_map(|l| Some(l.split_once('=')?.1.trim().trim_matches(['"', '\'']).to_string())));
    for word in words {
        // (-iwad=x.wad, /file:x.wad, and lists of several)
        let mut parts = vec![word.as_str()];
        parts.extend(word.split_once('=').map(|x| x.1));
        parts.extend(word.split([';', ',']));
        parts.extend(word.match_indices(':').filter(|(i, _)| *i > 1).map(|(i, _)| &word[i + 1..]));
        for p in parts.into_iter().map(|p| p.trim().trim_matches(['"', '\''])).filter(|p| p.len() > 1) {
            if let Some(p) = crate::iso::unix_path(&g.prefix, p) {
                all.push(p);
            } else if p.starts_with('/') && Path::new(p).components().count() > 2 {
                all.push(p.into());
            } else {
                let at = from.join(p.replace('\\', "/"));
                all.extend(is_there(&at).then_some(at));
            }
        }
    }
    all.retain(|p| p.is_absolute());
    all.sort();
    all.dedup();
    all
}

fn prefix_around(p: &Path) -> Option<PathBuf> {
    p.ancestors().find(|a| a.file_name().is_some_and(|n| n == "drive_c")).and_then(Path::parent).map(Path::to_path_buf)
}

/// The versions of a Store app that are kept beside the one in use, and where each is from.
fn slots(d: &uwp::Data, name: &str) -> Vec<(String, PathBuf)> {
    let all = std::fs::read_dir(d.versions().join(name)).into_iter().flatten().flatten();
    all.filter_map(|e| {
        let source = std::fs::read_to_string(e.path().join("source")).ok()?;
        Some((e.file_name().to_string_lossy().to_string(), PathBuf::from(source.lines().next()?.trim())))
    }).filter(|(_, s)| !s.as_os_str().is_empty()).collect()
}

fn slots_can_be_read(d: &uwp::Data, name: &str) -> bool {
    let sources = std::fs::read_dir(d.versions().join(name)).into_iter().flatten().flatten().map(|e| e.path().join("source"));
    sources.filter(|s| s.symlink_metadata().is_ok()).all(|s| std::fs::read_to_string(s).is_ok())
}

// ------------------------------------------------------------------------------------------------------- what a game has

/// Names of folders that games have in theirs.
const PARTS: &[&str] = &["bin", "bin32", "bin64", "binaries", "win32", "win64", "windows", "linux", "linux32", "linux64", "x86", "x64", "x8664", "system", "system32", "release",
    "retail", "tools", "support", "redist", "redistributables", "commonredist", "installers", "installer", "setup", "install", "directx", "dotnet", "vcredist", "engine", "data",
    "base", "game", "main", "launcher", "editor", "editors", "sdk", "server", "dedicatedserver", "mods", "addons", "plugins", "patch", "patches", "update", "updates", "extras",
    "bonus", "goodies", "utilities", "utils", "dosbox", "scummvm", "python", "jre", "java", "runtime", "lib", "lib32", "lib64", "libs", "punkbuster", "pb", "gamespy",
    "easyanticheat", "battleye", "docs", "doc", "manual", "manuals", "help", "screenshots", "cd", "disc", "disk", "app", "resources", "content", "maps", "music", "sound", "sounds",
    "movies", "video", "videos", "graphics", "images", "textures", "fonts", "saves", "save"];

fn is_part(name: &str) -> bool {
    let n = saves::norm(name);
    PARTS.contains(&n.as_str()) || PARTS.contains(&n.trim_end_matches(|c: char| c.is_ascii_digit()))
}

/// Whether a name may be about something called one of these.
fn is_about(name: &str, called: &[String]) -> bool {
    let n = saves::norm(name);
    called.iter().any(|c| *c == n || n.len() >= 3 && c.len() >= 3 && (n.contains(c.as_str()) || c.contains(n.as_str())))
}

/// Whether a folder has something of the player's, or another game, beside the one it is offered for. `called`: what the
/// game goes by. `programs`: its kind has one program, so that others there may be others' games.
fn has_others(d: &Path, called: &[String], programs: bool) -> bool {
    const DISCS: &[&str] = &["iso", "chd", "cue", "gdi", "cdi", "nrg", "mdf", "mds", "ccd", "rvz", "wbfs", "gcz", "gcm", "cso", "ciso", "pbp", "nes", "sfc", "smc", "z64", "n64", "v64",
        "gb", "gbc", "gba", "nds", "sms", "smd", "m3u", "appimage", "apk", "pkg"];
    const PERSONAL: &[&str] = &["docx", "odt", "xls", "xlsx", "ods", "pptx", "odp", "heic", "mov", "mkv", "mp4", "m4v", "3gp"];
    const PHOTOS: &[&str] = &["photos", "photo", "pictures", "mypictures", "camera", "cameraroll", "dcim", "documents", "mydocuments", "letters", "work", "private", "personal", "family"];
    let list = |d: &Path| -> Vec<(PathBuf, String, std::fs::FileType)> {
        std::fs::read_dir(d).into_iter().flatten().flatten().filter_map(|e| Some((e.path(), e.file_name().to_string_lossy().to_string(), e.file_type().ok()?))).collect()
    };
    let ext = |n: &str| n.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    let stem = |n: &str| n.rsplit_once('.').map_or(n, |(s, _)| s).to_string();
    let program = |p: &Path, n: &str| match ext(n).as_str() {
        "exe" | "com" | "scr" => !wingames::is_helper(p) && !wingames::looks_like_installer(p),
        "xex" | "xbe" | "x86_64" | "x86" => true,
        "sh" => !["install", "uninstall", "setup"].contains(&stem(n).to_lowercase().as_str()),
        _ => false,
    };
    // (a camera's names)
    let photo = |n: &str| {
        let l = n.to_lowercase();
        ["jpg", "jpeg", "heic", "png"].contains(&ext(n).as_str()) && (["img_", "dsc", "pxl_", "dcim"].iter().any(|c| l.starts_with(c)) || l.starts_with("20") && l.bytes().take(8).all(|b| b.is_ascii_digit()))
    };
    let own = d.file_name().is_some_and(|n| is_about(&n.to_string_lossy(), called));
    let about = |n: &str| is_about(n, called) || is_part(n);
    let picture = |n: &str| ["icon", "cover", "splash", "logo", "title", "back", "background", "screenshot", "folder", "banner", "poster", "front", "box"].iter().any(|w| saves::norm(n).contains(w));
    let paper = |n: &str| ["manual", "readme", "guide", "help", "licen", "eula", "reference", "map", "quick", "note", "install", "credits", "story"].iter().any(|w| saves::norm(n).contains(w));
    for (p, n, kind) in list(d) {
        let (e, s) = (ext(&n), stem(&n));
        if kind.is_file() {
            let mine = about(&s);
            if DISCS.contains(&e.as_str()) && !mine || PERSONAL.contains(&e.as_str()) && !mine && !paper(&s) || photo(&n)
                || ["doc", "pdf", "rtf"].contains(&e.as_str()) && !mine && !paper(&s) || ["jpg", "jpeg"].contains(&e.as_str()) && !mine && !picture(&s)
                || programs && !own && program(&p, &n) && !mine {
                return true;
            }
        } else if kind.is_dir() && !is_about(&n, called) {
            if PHOTOS.contains(&saves::norm(&n).as_str()) {
                return true;
            }
            let part = is_part(&n);
            for (p, f, _) in list(&p).into_iter().filter(|x| x.2.is_file()) {
                let named = is_about(&stem(&f), &[saves::norm(&n)]);
                // (in a folder that is this game's by its name, only a program called like its folder is another's)
                if photo(&f) || !part && (program(&p, &f) && (named || !own) || DISCS.contains(&ext(&f).as_str()) && !about(&stem(&f)) || ["docx", "odt", "xlsx"].contains(&ext(&f).as_str())) {
                    return true;
                }
            }
        }
    }
    false
}

/// What a game goes by, for telling what is its own.
fn called(title: &str, program: &Path) -> Vec<String> {
    let mut all = vec![saves::norm(title), saves::norm(&program.file_stem().unwrap_or_default().to_string_lossy())];
    all.retain(|n| n.len() >= 2 && !is_part(n));
    all
}

/// Nothing goes of folders that have more than the game in them.
fn only_its_own(c: Choice, called: &[String], programs: bool) -> Choice {
    let mixed = c.go.iter().any(|t| !t.link && t.path.is_dir() && has_others(&t.path, called, programs));
    if mixed { Choice::no(Why::General) } else { c }
}

/// Whether a folder on the way to a game's program is the game's own: it is called like the game, or the next one is only a
/// part of something (`bin`). What is loose in it says nothing: a company's folder has a readme too.
fn is_the_games(d: &Path, last: &Path, called: &[String]) -> bool {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
    let next = last.strip_prefix(d).ok().and_then(|r| r.components().next()).map(|c| c.as_os_str().to_string_lossy().to_string());
    called.contains(&saves::norm(&wingames::title_from_folder(d))) || called.contains(&saves::norm(&name(d))) || next.is_none_or(|n| is_part(&n))
}

/// The folder that can only be this Windows or DOS game's: nearer to its program than `install_dir` where that one holds more.
fn own_folder(g: &WinGame) -> PathBuf {
    // (written down by another way than its prefix: ~/Games may be a link)
    let real = |p: &Path| trail(p).1;
    let mut g = std::borrow::Cow::Borrowed(g);
    if !g.exe.starts_with(&g.prefix) && g.exe.is_absolute() && real(&g.exe).starts_with(real(&g.prefix).join("drive_c")) {
        let (exe, prefix) = (real(&g.exe), real(&g.prefix));
        g = std::borrow::Cow::Owned(WinGame { exe, prefix, ..g.into_owned() });
    }
    let g = &*g;
    let Some(last) = g.exe.parent().map(Path::to_path_buf) else { return PathBuf::new() };
    let c = g.prefix.join("drive_c");
    let general = |d: &Path| is_general(&trail(d).1);
    let called = called(&g.title, &g.exe);
    if !g.exe.starts_with(&c) {
        // (it starts in a folder around its program's: a game with its program in a folder of its own)
        let around = g.workdir.clone().map(|w| if last.starts_with(&w) { w } else { real(&w) }).filter(|w| last.starts_with(w) && *w != last && w.is_absolute());
        return around.filter(|w| !general(w) && is_the_games(w, &last, &called) && !World::places(&Settings::load()).never.iter().any(|n| n.starts_with(trail(w).1))).unwrap_or(last);
    }
    let mut d = g.install_dir();
    while d != last && (general(&d) || !is_the_games(&d, &last, &called)) {
        match last.strip_prefix(&d).ok().and_then(|r| r.components().next()) {
            Some(next) => d = d.join(next),
            None => return last,
        }
    }
    d
}

/// The folders in a game's own one that say they are for saves, near its top.
fn saves_inside(d: &Path) -> Vec<PathBuf> {
    fn look(d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
            let name = saves::norm(&e.file_name().to_string_lossy());
            if ["save", "saves", "saved", "savegame", "savegames", "savedgame", "savedgames", "savedata", "savefiles", "gamesaves"].contains(&name.as_str()) {
                out.push(e.path());
            } else if depth < 3 {
                look(&e.path(), depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    look(d, 0, &mut out);
    out.sort();
    out
}

/// The files and folders of a console's game: none for one that is on the console's own hard disk.
fn console_files(c: Console, k: &Known) -> Result<Vec<PathBuf>, Why> {
    if bundle::is_inside(c, k) {
        return Ok(Vec::new());
    }
    if c == Console::Linux && k.kind != "appimage" && !k.path.is_dir() {
        return match bundle::linux_folder(c, k) {
            Some(_) => Ok(k.within.iter().cloned().collect()),
            None => Err(Why::General),
        };
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for disc in if k.discs.is_empty() { vec![k.path.clone()] } else { k.discs.clone() } {
        let one = Known { path: disc, discs: Vec::new(), ..k.clone() };
        if let Some(d) = one.folder() {
            out.push(d.to_path_buf());
            continue;
        }
        let home = trail(one.path.parent().unwrap_or(Path::new("/"))).1;
        for (f, _) in bundle::game_files(&one) {
            // (a package's folder goes whole; nothing that a link leads to somewhere else)
            let data = f.ancestors().skip(1).find(|a| a.extension().is_some_and(|e| e == "data") && a.parent() == one.path.parent());
            let f = data.map(Path::to_path_buf).unwrap_or(f);
            if place(&f).is_some_and(|p| p.starts_with(&home)) {
                out.push(f);
            }
        }
    }
    let mut seen = BTreeSet::new();
    out.retain(|p| seen.insert(p.clone()));
    Ok(out)
}

/// Something that goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Target {
    /// Where it is itself (`place`).
    pub path: PathBuf,
    pub size: u64,
    /// Only a link: what it leads to stays.
    pub link: bool,
}

impl Target {
    fn of(path: PathBuf) -> Target {
        let link = is_link(&path);
        let size = match path.symlink_metadata() {
            Ok(m) if m.is_file() => m.blocks() * 512,
            Ok(m) if m.is_dir() => crate::sizes::folder_size(&path),
            _ => 0,
        };
        Target { path, size, link }
    }
}

/// One box of the window: what goes if it is ticked, or why it can't be.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Choice {
    pub go: Vec<Target>,
    pub why: Option<Why>,
    /// There is nothing to ask: it goes or stays in any case, or another box is about it.
    pub hidden: bool,
}

impl Choice {
    fn no(why: Why) -> Choice {
        Choice { why: Some(why), ..Default::default() }
    }
    pub fn can(&self) -> bool {
        self.why.is_none() && !self.hidden
    }
    pub fn size(&self) -> u64 {
        self.go.iter().map(|t| t.size).sum()
    }
}

/// What the window offers for a game.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Offer {
    pub files: Choice,
    pub saves: Choice,
    /// The prefix Pogue made for this game alone: it goes when nothing in it is to stay.
    pub whole: Option<Target>,
    /// The saves can go with that prefix, and nothing in it is known to be some.
    pub none_found: bool,
    /// There may be saves among the files that nothing says are some.
    pub maybe_inside: bool,
    /// What stays also when a folder around it goes: saves that aren't ticked are added to these.
    keep: Vec<PathBuf>,
}

/// What was ticked.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Ticked {
    pub files: bool,
    pub saves: bool,
    /// A console's game: what it installed on the console's hard disk.
    pub installed: bool,
}

impl Offer {
    /// Whether the whole prefix goes.
    pub fn takes_all(&self, t: Ticked) -> bool {
        let files = t.files && self.files.can() || self.files.hidden;
        let saves = t.saves && self.saves.can() || self.saves.why == Some(Why::InFiles) && t.files;
        self.whole.is_some() && files && saves
    }

    /// What goes, and what stays in it.
    fn todo(&self, t: Ticked) -> (Vec<Target>, Vec<PathBuf>) {
        let whole = self.whole.clone().filter(|_| self.takes_all(t));
        let mut go: Vec<Target> = whole.iter().cloned().collect();
        let mut keep = self.keep.clone();
        if let Some(p) = self.whole.as_ref().filter(|_| whole.is_none()) {
            keep.push(p.path.clone());
        }
        if t.files && self.files.can() {
            go.extend(self.files.go.iter().cloned());
        }
        match t.saves && self.saves.can() {
            true => go.extend(self.saves.go.iter().cloned()),
            false => keep.extend(self.saves.go.iter().map(|s| s.path.clone())),
        }
        // (not twice what is in another that goes, unless it is in something there that stays)
        let mut once: Vec<Target> = Vec::new();
        for x in go {
            let within = |o: &Target| x.path.starts_with(&o.path) && !keep.iter().any(|k| *k != o.path && k.starts_with(&o.path) && x.path.starts_with(k));
            if !once.iter().any(within) {
                once.push(x);
            }
        }
        (once, keep)
    }
}

/// The boxes for these files and folders: all or none of them.
fn choice(w: &World, all: impl IntoIterator<Item = PathBuf>) -> Choice {
    let mut go = Vec::new();
    for p in all {
        let Some(at) = place(&p) else { return Choice::no(Why::General) };
        if !is_there(&at) {
            continue;
        }
        if let Some(why) = w.keeps(&at, false) {
            return Choice::no(why);
        }
        go.push(Target::of(at));
    }
    if go.is_empty() { Choice::no(Why::Gone) } else { Choice { go, ..Default::default() } }
}

/// The game's prefix, if it can go whole.
fn whole_prefix(w: &World, prefix: &Path, made_here: bool) -> Option<Target> {
    let at = place(prefix)?;
    let ok = made_here && !is_link(&at) && at.starts_with(trail(&paths::home()).1) && at.join("drive_c").is_dir() && !paths::is_shared_prefix(&at) && w.keeps(&at, true).is_none();
    ok.then(|| Target::of(at))
}

fn entry(app: &App, slot: Option<&str>) -> Entry {
    match slot {
        Some(s) => Entry::Slot { name: app.name.clone(), slot: s.into() },
        None if app.is_uwp() => Entry::Store { home: app.home.clone(), name: app.name.clone() },
        None => Entry::Other(app.id()),
    }
}

/// What can go with a game. `slot`: only this version of a Store app. This reads folders, and may take a moment.
pub fn offer(app: &App, slot: Option<&str>) -> Offer {
    wingames::as_written(|| offer_in(&World::now(&entry(app, slot)), app, slot))
}

fn offer_in(w: &World, app: &App, slot: Option<&str>) -> Offer {
    let Some(g) = &app.other else { return store(w, app, slot) };
    if g.source == Source::Windows {
        return wingames::load(g.native_id()).map(|g| windows(w, &g)).unwrap_or_default();
    }
    match bundle::console_game(app) {
        Some((c, k)) => console(w, c, g.native_id(), &k),
        // (Android's games are nowhere that Pogue could delete them)
        None => Offer { files: Choice { hidden: true, ..Default::default() }, ..Default::default() },
    }
}

fn windows(w: &World, g: &WinGame) -> Offer {
    if let Some(os) = &g.os {
        // the disk, and the folder Pogue has for this Windows
        let own = crate::guestsetup::systems_dir().join(&g.id);
        let inside = place(&os.disk).zip(place(&own)).is_some_and(|(d, o)| d.starts_with(o));
        let own = Some(own).filter(|_| crate::uwp::safe_name(&g.id));
        let disk = Some(os.disk.clone()).filter(|_| !inside);
        return Offer { files: choice(w, disk.into_iter().chain(own)), saves: Choice::no(Why::InFiles), ..Default::default() };
    }
    if is_nowhere(&g.prefix) {
        // (it may be in the game's folder, and couldn't be kept out of what goes)
        return Offer { files: Choice::no(Why::General), saves: Choice::no(Why::General), ..Default::default() };
    }
    let folder = own_folder(g);
    let mut o = Offer { files: only_its_own(choice(w, [folder.clone()]), &called(&g.title, &g.exe), true), whole: whole_prefix(w, &g.prefix, g.created_prefix), ..Default::default() };
    if o.whole.is_some() && matches!(o.files.why, Some(Why::Gone | Why::General)) && g.exe.starts_with(&g.prefix) {
        // no folder of its own in a prefix of its own: they go together, or not at all
        o.files = Choice::default();
    }
    // a prefix in the game's folder is no part of it (one that Pogue didn't make stays whatever is ticked)
    if !g.prefix.as_os_str().is_empty() && o.whole.is_none() {
        o.keep.extend(place(&g.prefix));
    }
    if matches!(g.kind(), GameKind::Dos | GameKind::Win3x) {
        o.saves = Choice::no(Why::InFiles);
        return o;
    }
    o.maybe_inside = true;
    let home = [trail(&g.prefix).1, trail(&folder).1];
    let inside: Vec<PathBuf> = o.files.go.iter().filter(|t| !t.link).flat_map(|t| saves_inside(&t.path)).collect();
    let found = |g: &WinGame| -> Vec<PathBuf> { saves::named(g, &own_folder(g)).iter().filter_map(|p| place(p)).collect() };
    let exe = trail(&g.exe).0;
    let mut others: Vec<(String, PathBuf)> = Vec::new();
    for x in wingames::load_all().iter().filter(|x| x.id != g.id && x.os.is_none()) {
        others.extend(found(x).into_iter().map(|p| (x.title.clone(), p)));
    }
    for x in crate::others::scan_launchers(&Settings::load().sources_on) {
        if let Some(user) = x.prefix.as_ref().and_then(|p| saves::user_dir(p)) {
            others.extend(saves::named_in(&user, &[saves::norm(&x.title)]).iter().filter_map(|p| Some((x.title.clone(), place(p)?))));
        }
    }
    let mut why = None;
    for p in found(g).into_iter().chain(inside) {
        // (a folder with the game itself in it isn't one of saves)
        if exe.iter().any(|e| e.starts_with(&p)) || o.files.go.iter().any(|f| f.path.starts_with(&p)) || o.saves.go.iter().any(|f| p.starts_with(&f.path))
            || o.keep.iter().any(|k| p.starts_with(k) && !found(g).contains(&p)) {
            continue;
        }
        // (the player's own Documents, which Wine gives a prefix, has more than saves)
        if !home.iter().any(|h| p.starts_with(h)) {
            why = Some(Why::General);
            o.keep.push(p);
            continue;
        }
        let both = others.iter().find(|(_, o)| o.starts_with(&p) || p.starts_with(o)).map(|(t, _)| Why::Used(t.clone()));
        match both.or_else(|| w.keeps(&p, false)) {
            Some(y) => {
                why = Some(y);
                o.keep.push(p);
            }
            None => o.saves.go.push(Target::of(p)),
        }
    }
    // (another game's saves in it: it can't go whole)
    if o.whole.as_ref().is_some_and(|p| o.keep.iter().any(|k| k.starts_with(&p.path))) {
        o.whole = None;
        o.keep.extend(place(&g.prefix));
    }
    if o.saves.go.is_empty() && (o.whole.is_none() || !o.files.can()) {
        o.saves.why = Some(why.unwrap_or(Why::NoSaves));
    }
    o.none_found = o.saves.go.is_empty() && o.saves.can();
    o
}

fn console(w: &World, c: Console, id: &str, k: &Known) -> Offer {
    let mut o = Offer::default();
    o.files = if bundle::is_inside(c, k) {
        // (what the game installed is all there is of it, and has a box of its own)
        Choice { hidden: true, ..Default::default() }
    } else {
        match console_files(c, k) {
            // (an adventure has the programs that once ran it)
            Ok(all) => only_its_own(choice(w, all), &called(&k.name, &k.path), c != Console::Adventure),
            Err(why) => Choice::no(why),
        }
    };
    if c == Console::Linux && o.files.can() {
        // (some keep their saves beside themselves)
        o.maybe_inside = true;
        for t in o.files.go.clone().iter().filter(|t| !t.link && t.path.is_dir()) {
            let within = |p: &PathBuf| p.starts_with(&t.path) && *p != t.path && is_there(p) && !trail(&k.path).0.iter().any(|e| e.starts_with(p));
            let mut all: Vec<PathBuf> = crate::standard::LINUX.beside(k, &t.path).iter().chain(&saves_inside(&t.path)).filter_map(|p| place(p)).filter(within).collect();
            all.sort();
            all.dedup_by(|b, a| b.starts_with(&*a));
            o.saves.go.extend(all.into_iter().map(Target::of));
        }
    }
    // (those in the console's own folders are deleted by Console::remove, which leaves them when another copy has the same)
    let same = c.games_read().unwrap_or_default().into_iter().find(|(i, x)| i != id && x.title_id == k.title_id);
    match same.filter(|_| c.runner().names_folders(k)) {
        Some((_, x)) => o.saves = Choice { why: Some(Why::Used(x.name)), ..o.saves },
        None if !c.runner().names_folders(k) && o.saves.go.is_empty() => o.saves.why = Some(Why::NoSaves),
        None => {}
    }
    o
}

fn store(w: &World, app: &App, slot: Option<&str>) -> Offer {
    let d = uwp::Data::of(app.home.as_deref());
    let mut from: Vec<PathBuf> = slots(&d, &app.name).into_iter().filter(|(s, _)| slot.is_none_or(|x| x == s)).map(|(_, p)| p).collect();
    if slot.is_none() {
        from.extend(d.read_source(&app.name).map(|s| s.pkg_dir).filter(|p| !p.as_os_str().is_empty()));
    }
    // what wine-pogue unpacked goes in any case
    let own = [paths::uwp_data(), paths::versions_home()].map(|p| trail(&p).1);
    from.retain(|p| !own.iter().any(|o| trail(p).1.starts_with(o)));
    from.sort();
    from.dedup();
    let package = |p: &PathBuf| ["AppxManifest.xml", "appxmanifest.xml"].iter().any(|m| p.join(m).is_file());
    let files = match from.is_empty() {
        true => Choice { hidden: true, ..Default::default() },
        false if from.iter().any(|p| p.is_dir() && !package(p)) || is_nowhere(&app.prefix) => Choice::no(Why::General),
        false => choice(w, from),
    };
    let mut o = Offer { files, ..Default::default() };
    if slot.is_none() && app.home.is_none() {
        // the game's own prefix: one Pogue made for an installer, or gave the app
        let made = State::load().created_prefixes.get(&app.name).cloned().or_else(|| app.prefix.starts_with(paths::app_prefixes()).then(|| app.prefix.clone()));
        o.whole = made.and_then(|p| whole_prefix(w, &p, true));
        if o.whole.is_none() && !app.prefix.as_os_str().is_empty() {
            o.keep.extend(place(&app.prefix));
        }
    }
    o
}

// ------------------------------------------------------------------------------------------------------------- deleting

/// Delete what is at this place, but not what is in `keep`. Links in it are deleted, not followed.
fn delete(t: &Target, keep: &[PathBuf]) -> std::io::Result<()> {
    // (still where it was: no folder on the way became a link to somewhere else)
    if place(&t.path).as_ref() != Some(&t.path) || is_link(&t.path) != t.link {
        return Err(std::io::Error::other(t!("it has changed meanwhile").to_string()));
    }
    fn go(p: &Path, keep: &[PathBuf]) -> std::io::Result<()> {
        if keep.iter().any(|k| k == p) {
            return Ok(());
        }
        let m = match p.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            m => m?,
        };
        if !m.is_dir() {
            return std::fs::remove_file(p);
        }
        // (folders copied from a CD can't be written to)
        if m.permissions().mode() & 0o700 != 0o700 {
            let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(m.permissions().mode() | 0o700));
        }
        for e in std::fs::read_dir(p)? {
            go(&e?.path(), keep)?;
        }
        if keep.iter().any(|k| k.starts_with(p) && is_there(k)) { Ok(()) } else { std::fs::remove_dir(p) }
    }
    go(&t.path, keep)
}

/// Remove a game from the library, and what was ticked of what `shown` had. Nothing is changed if that isn't to be deleted
/// any more; once the game is out of the library, what can't be deleted is said.
pub fn run(ctx: &Ctx, rt: &Runtime, app: &App, slot: Option<&str>, title: &str, ticked: Ticked, shown: &Offer, from_steam: bool) -> Result<String, String> {
    wingames::as_written(|| remove(ctx, rt, app, slot, title, ticked, shown, from_steam))
}

#[allow(clippy::too_many_arguments)]
fn remove(ctx: &Ctx, rt: &Runtime, app: &App, slot: Option<&str>, title: &str, ticked: Ticked, shown: &Offer, from_steam: bool) -> Result<String, String> {
    let console = app.other.as_ref().and_then(|g| Console::of(g.source));
    // (nobody starts it until it is gone)
    let key = slot.map_or_else(|| app.play_key(), |s| format!("{}@{s}", app.name));
    let turn = play::turn(&key, 20);
    let runs = || play::alive_pid(&key).is_some();
    if turn.is_none() || runs() {
        return Err(t!("{title} is running: close it first", title));
    }
    let (mut go, mut keep) = (Vec::new(), Vec::new());
    let mut world = None;
    if ticked.files || ticked.saves {
        let w = World::now(&entry(app, slot));
        let now = offer_in(&w, app, slot);
        for why in [(ticked.files, &now.files), (ticked.saves, &now.saves)].into_iter().filter(|(on, _)| *on).filter_map(|(_, c)| c.why.as_ref()) {
            // (the box can't have been ticked, unless that is new)
            return Err(t!("Nothing was removed. {why}", why = why.text(title)));
        }
        (go, keep) = now.todo(ticked);
        let paths = |t: &[Target]| t.iter().map(|t| (t.path.clone(), t.link)).collect::<BTreeSet<_>>();
        if paths(&go) != paths(&shown.todo(ticked).0) {
            return Err(t!("Nothing was removed: the game's folders have changed since you were asked. Try it again.").into());
        }
        world = Some(w);
        if runs() {
            return Err(t!("{title} is running: close it first", title));
        }
    }
    if from_steam {
        if let Err(e) = crate::steam::remove(app) {
            ctx.warning(t!("{title} is still in Steam: {e}", title, e));
        }
    }

    // out of the library
    let id = app.id();
    let mut program = None;
    let mut left = Vec::new();
    let emptied: BTreeSet<PathBuf> = go.iter().filter(|t| t.link || !t.path.is_dir()).filter_map(|t| t.path.parent().map(Path::to_path_buf)).collect();
    if let Some(c) = console {
        ctx.step(t!("Removing {title}", title));
        let native = app.other.as_ref().map(|g| g.native_id().to_string()).unwrap_or_default();
        let r = c.remove(&native, ticked.saves, ticked.installed);
        left = r.map_err(|e| t!("Couldn't remove {title}: {e}", title, e))?;
        ctx.ui(UiEvent::Removed { id: id.clone(), name: app.name.clone() });
    } else if app.is_uwp() {
        store_out(ctx, rt, app, slot, title, ticked.saves)?;
    } else {
        ctx.step(t!("Removing {title}", title));
        let g = app.other.as_ref().and_then(|g| wingames::load(g.native_id())).ok_or_else(|| t!("{title} isn't set up any more", title))?;
        crate::others::remove_launcher(&id);
        let images = wingames::cd_images(&g);
        g.remove();
        program = Some(g.exe.clone());
        // its disc's unpacked copy, unless another game uses that disc too
        images.iter().for_each(|i| crate::iso::forget_disc(i));
        if ticked.saves || shown.takes_all(ticked) {
            let _ = std::fs::remove_file(paths::play_dir().join(format!("{id}.json")));
        }
        ctx.ui(UiEvent::Removed { id: id.clone(), name: app.name.clone() });
    }

    // (a folder that is looked through doesn't bring back what stays there)
    let stays: Vec<(&str, PathBuf)> = match () {
        _ if console.is_some() || slot.is_some() => Vec::new(),
        _ if app.is_uwp() => app.source.iter().map(|s| (crate::folders::STORE, s.clone())).collect(),
        _ => program.into_iter().map(|p| (crate::folders::WIN, p)).collect(),
    };

    // and what was ticked
    for t in &go {
        ctx.step(t!("Deleting {folder}", folder = t.path.display()));
        if t.path.join("drive_c").is_dir() && !t.link {
            rt.kill_prefix(&t.path);
        }
        if let Err(e) = delete(t, &keep) {
            left.push(t!("couldn't delete {folder}: {e}", folder = t.path.display(), e));
        }
    }
    // (an empty folder a file was in goes too, unless it is more than the game's)
    for d in emptied {
        if world.as_ref().is_some_and(|w| w.keeps(&d, false).is_none()) && !is_link(&d) {
            let _ = std::fs::remove_dir(&d);
        }
    }
    for (key, at) in stays {
        crate::folders::Kept::removed(key, &at, title);
    }
    crate::runners::prefix::sweep();
    ctx.ui(UiEvent::RefreshApps { select: slot.map(|_| app.name.clone()) });
    if !left.is_empty() {
        return Err(t!("{title} is removed, but not all of its files: {why}", title, why = left.join("; ")));
    }
    Ok(match slot {
        Some(slot) => t!("version {slot} is removed", slot),
        None => t!("{title} is removed", title),
    })
}

/// What wine-pogue has of a Store app.
fn store_out(ctx: &Ctx, rt: &Runtime, app: &App, slot: Option<&str>, title: &str, saves: bool) -> Result<(), String> {
    if let Some(slot) = slot {
        if saves {
            let _ = std::fs::remove_file(paths::play_dir().join(format!("{}@{slot}.json", app.name)));
            crate::history::History::of(&format!("{}@{slot}", app.name), 1).forget();
        }
        ctx.line(uwp::remove_slot(ctx, &uwp::Data::main(), &app.name, slot, saves)?);
        return Ok(());
    }
    if let Some(home) = &app.home {
        // a version kept ready beside the first: its data folder is its own, nothing else shares it
        ctx.step(t!("Removing its prefix"));
        rt.kill_prefix(&app.prefix);
        let rm = |p: PathBuf| match std::fs::remove_dir_all(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(t!("couldn't delete {folder}: {e}", folder = p.display(), e)),
            _ => Ok(()),
        };
        if saves {
            rm(home.clone())?;
            let _ = std::fs::remove_file(paths::play_dir().join(format!("{}.json", app.play_key())));
            crate::history::History::of(&app.play_key(), 1).forget();
        } else {
            // everything but its saves, which stay in versions/<package>/<slot>/data for a later install
            for d in ["prefix", "apps", "packages"] {
                rm(home.join(d))?;
            }
            for link in ["frameworks", "logs"] {
                let _ = std::fs::remove_file(home.join(link));
            }
            if let Some(slot) = &app.slot {
                rm(home.join("versions").join(&app.name).join(slot).join(&app.name))?;
            }
        }
    } else {
        ctx.step(t!("Removing {title}", title));
        ctx.line(uwp::remove(ctx, rt, &uwp::Data::main(), &app.name, saves, false)?);
        if saves {
            let slots = app.versions.iter().map(|v| format!("{}@{}", app.name, v.slot));
            for k in [app.play_key(), app.name.clone()].into_iter().chain(slots) {
                let _ = std::fs::remove_file(paths::play_dir().join(format!("{k}.json")));
                crate::history::History::of(&k, 1).forget();
            }
        }
    }
    ctx.ui(UiEvent::Removed { id: app.id(), name: app.name.clone() });
    Ok(())
}
