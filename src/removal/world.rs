//! What must stay whatever is ticked: what the other games of the library and of the other launchers are in or use, and the
//! folders that are nobody's. Whatever can't be read or understood of it makes everything unsure, and then nothing goes.
use super::own::{self, listed};
use super::{console_files, own_folder, Entry, Why};
use crate::consoles::{Console, Known};
use crate::settings::{Settings, State};
use crate::wingames::{self, WinGame};
use crate::{paths, saves, uwp};
use serde_json::Value;
use std::io::ErrorKind;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

// --------------------------------------------------------------------------------------------------------------- paths

/// A file or folder itself, by whatever name it is reached: its device and inode.
pub type Id = (u64, u64);

/// (of a link: its own)
pub fn id(p: &Path) -> Option<Id> {
    p.symlink_metadata().ok().map(|m| (m.dev(), m.ino()))
}

/// Every place that is passed on the way to `p`, links and what they lead to among them, and where it ends.
pub fn trail(p: &Path) -> (Vec<PathBuf>, PathBuf) {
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
pub fn place(p: &Path) -> Option<PathBuf> {
    if !p.is_absolute() || p.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    Some(trail(p.parent()?).1.join(p.file_name()?))
}

/// Whether something is said about a place, but not which it is.
pub fn is_nowhere(p: &Path) -> bool {
    !p.as_os_str().is_empty() && place(p).is_none()
}

pub fn is_link(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink())
}

/// Whether something is there, also when it can't be told what.
pub fn is_there(p: &Path) -> bool {
    !p.symlink_metadata().is_err_and(|e| [ErrorKind::NotFound, ErrorKind::NotADirectory].contains(&e.kind()))
}

/// All that a place is in, itself among it, by every way it is reached.
pub fn above(p: &Path) -> BTreeSet<Id> {
    let (passed, at) = trail(p);
    passed.iter().chain([&at]).flat_map(|p| p.ancestors()).filter_map(id).collect()
}

/// Whether `p` is `at` or in it, also under another name of the same folder: a drive where big and small letters are the
/// same, or a folder that is mounted in two places.
fn is_in(p: &Path, at: &Path) -> bool {
    p.starts_with(at) || id(at).is_some_and(|it| p.ancestors().any(|a| id(a) == Some(it)))
}

pub fn small(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// Names of folders that hold games, or anything, and are none themselves (as `saves::norm` has them). The consoles' names
/// are too.
const HOLD_MANY: &[&str] = &["games", "mygames", "roms", "rom", "isos", "iso", "discs", "disks", "discimages", "images", "downloads", "desktop", "documents",
    "videos", "music", "pictures", "programs", "programfiles", "programfilesx86", "apps", "applications", "software", "tmp", "temp", "trash", "backup", "backups",
    "windows", "dos", "msdos", "linux", "android", "pc", "consoles", "emulation", "emulators", "misc", "storage", "media", "mnt", "share", "shared", "public", "home",
    "steam", "steamlibrary", "steamapps", "common", "epicgames", "goggames", "gog", "goggalaxy", "origingames", "eagames", "ubisoft", "ubisoftgamelauncher",
    "battlenet", "rockstargames", "amazongames", "heroic", "lutris", "bottles", "pogue", "prefixes", "uwp", "sega", "nintendo", "xbox360", "playstation",
    "ps1", "ps2", "ps3", "ds", "snes", "nes", "gba", "gbc", "gb", "n64", "genesis", "megadrive", "mastersystem", "gamegear", "scummvm", "flash", "wii",
    "stuff", "things", "files", "myfiles", "data", "old", "new", "newfolder", "untitledfolder", "various", "other", "others", "collection", "archive", "archives",
    "unsorted", "sync", "projects", "work", "private", "personal", "photos", "camera", "books", "school"];

pub fn holds_many(name: &str) -> bool {
    let n = saves::norm(name);
    // ("Old Games", "My ROMs (new)")
    let words = ["games", "roms", "isos", "downloads", "backups", "emulators", "programs", "apps"];
    if name.split(|c: char| !c.is_alphanumeric()).any(|w| words.contains(&w.to_lowercase().as_str())) {
        return true;
    }
    HOLD_MANY.contains(&n.as_str()) || Console::ALL.iter().any(|c| n == saves::norm(c.source().key()) || n == saves::norm(c.label()))
}

/// The same for a folder that lies where only games are put: "California Games" is one, "Old Games" isn't.
fn holds_many_there(name: &str) -> bool {
    HOLD_MANY.contains(&saves::norm(name).as_str()) || Console::ALL.iter().any(|c| [c.source().key(), c.label()].iter().any(|k| saves::norm(k) == saves::norm(name)))
        || name.chars().count() < 2 || name.chars().any(|c| !c.is_ascii_digit()) && name.split(|c: char| !c.is_alphanumeric()).all(|w| w.chars().all(|c| c.is_ascii_digit()) || ["my", "the", "all", "of", "and"].contains(&w.to_lowercase().as_str()) || holds_many(w))
}

/// Whether a folder (`place`) lies directly in one of the consoles' folders of Pogue's own folders of games: it was put there as
/// a game.
pub fn is_put_as_a_game(at: &Path) -> bool {
    let Some(kind) = at.parent().filter(|k| k.file_name().is_some_and(|n| crate::gamesdir::is_for_many(n))) else { return false };
    !is_link(at) && !holds_many_there(&name(at)) && crate::gamesdir::all().iter().any(|g| kind.parent() == Some(trail(g).1.as_path()))
}

fn name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_string()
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
pub fn is_general(at: &Path) -> bool {
    is_general_place(at) || !at.components().any(|c| c.as_os_str().eq_ignore_ascii_case("drive_c")) && at.is_dir() && !is_link(at) && holds_many(&name(at))
}

/// The same without what its own name says, outside a prefix.
fn is_general_place(at: &Path) -> bool {
    if at.components().count() < 3 {
        return true;
    }
    let parts: Vec<_> = at.components().collect();
    if let Some(i) = parts.iter().rposition(|c| c.as_os_str().eq_ignore_ascii_case("drive_c")) {
        return windows_own(&small(&parts[i + 1..].iter().collect::<PathBuf>()));
    }
    // (a prefix, or what Wine keeps in one)
    let real_dir = at.is_dir() && !is_link(at);
    real_dir && at.join("drive_c").is_dir() || at.ancestors().skip(1).any(|a| a.join("drive_c").is_dir() && a.join("system.reg").exists())
}

/// What a place is known to be, when it is asked whether it must stay.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum What {
    #[default]
    Any,
    /// A folder that is a game's by more than its name: that may be one that such with many games have ("Summer Games").
    Game,
    /// A whole prefix, one that Pogue made for the game.
    Prefix,
}

/// The places among Pogue's own files that are one game's: its own prefix and its second copy's, what is on the C: drive of any, and a Windows.
fn may_go_inside(at: &Path) -> bool {
    let within = |d: PathBuf| at.strip_prefix(trail(&d).1).is_ok_and(|r| r.components().count() > 0);
    within(paths::app_prefixes()) || within(crate::guestsetup::systems_dir()) || within(crate::controllers::copies())
        || [paths::default_prefix(), paths::retro_prefix(), paths::uwp_prefix()].into_iter().any(|p| within(p.join("drive_c")))
}

// --------------------------------------------------------------------------------------------------------- what is named

/// The places a text names: on its lines, in quotes or not, as Linux or Windows has them. Where a name may end earlier (it
/// isn't quoted, and has a space in it), as much of it as is there.
pub fn named_in(text: &str, prefix: Option<&Path>) -> Vec<PathBuf> {
    let home = paths::home();
    let text = text.replace("\\\\", "\\").replace("\\/", "/").replace("file://", "").replace("%20", " ");
    let mut out = BTreeSet::new();
    for line in text.split(['\n', '\r', '\0', '\u{1}', '\u{2}', '\u{8}']) {
        let mut before = ' ';
        for (i, c) in line.char_indices() {
            let begins = !before.is_alphanumeric() && !['/', '\\', '.', '_', '-', '~', '}', ')'].contains(&before);
            let was = std::mem::replace(&mut before, c);
            if !begins {
                continue;
            }
            let rest = &line[i..];
            let rest = rest.split(['"', '<', '>', '|', ';', '\t']).next().unwrap_or_default();
            let rest = if was == '\'' { rest.split('\'').next().unwrap_or_default() } else { rest };
            let mut drive = rest.chars();
            let windows = drive.next().is_some_and(|c| c.is_ascii_alphabetic()) && drive.next() == Some(':') && matches!(drive.next(), Some('\\' | '/'));
            let place = |t: &str| -> Option<PathBuf> {
                if t.starts_with('/') {
                    return Some(t.into());
                }
                if let Some(r) = t.strip_prefix("~/").or(t.strip_prefix("$HOME/")).or(t.strip_prefix("${HOME}/")) {
                    return Some(home.join(r));
                }
                let there = prefix.and_then(|p| crate::iso::unix_path(p, t));
                there.or_else(|| t.strip_prefix(['z', 'Z']).map(|r| PathBuf::from(r[1..].replace('\\', "/"))))
            };
            if !windows && !["/", "~/", "$HOME/", "${HOME}/"].iter().any(|s| rest.starts_with(s)) {
                continue;
            }
            let (mut t, mut found) = (rest.trim_end(), None);
            for _ in 0..40 {
                if let Some(p) = place(t).filter(|p| is_there(p)) {
                    found = Some(p);
                    break;
                }
                let Some(end) = t.rfind([' ', ',', ':', '\'', '=', ')', ']', '}']).filter(|e| *e > 2) else { break };
                t = t[..end].trim_end();
            }
            out.extend(found.or_else(|| place(rest.trim_end())).filter(|p| p.components().count() > 2));
        }
    }
    out.into_iter().collect()
}

/// Every text in what a file of JSON says.
fn texts(v: &Value) -> Vec<&str> {
    match v {
        Value::String(s) => vec![s],
        Value::Array(a) => a.iter().flat_map(texts).collect(),
        Value::Object(o) => o.iter().flat_map(|(k, v)| std::iter::once(k.as_str()).chain(texts(v))).collect(),
        _ => Vec::new(),
    }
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

pub fn prefix_around(p: &Path) -> Option<PathBuf> {
    p.ancestors().find(|a| a.file_name().is_some_and(|n| n == "drive_c")).and_then(Path::parent).map(Path::to_path_buf)
}

// ----------------------------------------------------------------------------------------------------------- the others

struct Use {
    title: String,
    passed: Vec<PathBuf>,
    at: PathBuf,
    /// A folder that is the other game's: nothing in it goes either.
    own: bool,
    above: BTreeSet<Id>,
    is: Option<Id>,
}

/// What must stay whatever is ticked: the other games', and the folders that are nobody's.
#[derive(Default)]
pub struct World {
    never: Vec<PathBuf>,
    /// The same with all they are in, as they are on the disk.
    never_ids: BTreeSet<Id>,
    /// Pogue's own folders, where only some places are games'.
    inside: Vec<PathBuf>,
    uses: Vec<Use>,
    /// Not everything could be read, understood or placed.
    pub unsure: bool,
    /// The other launchers' prefixes, with whose they are.
    pub prefixes: Vec<(String, PathBuf)>,
    /// Prefixes the game being removed is in, which a launcher set up.
    mine: Vec<PathBuf>,
}

impl World {
    fn never(&mut self, p: PathBuf) {
        if p.is_absolute() {
            let (passed, at) = trail(&p);
            self.never_ids.extend(above(&p));
            self.never.extend(passed.into_iter().chain([at]));
        }
    }

    fn add(&mut self, title: &str, p: &Path, own: bool) {
        let (passed, at) = trail(p);
        self.uses.push(Use { title: title.into(), above: above(p), is: id(&at), passed, at, own });
    }

    pub fn uses(&mut self, title: &str, p: &Path, own: bool) {
        if p.is_absolute() {
            let at = trail(p).1;
            let own = own && !is_general(&at) && !self.never.iter().any(|n| n.starts_with(&at));
            self.add(title, p, own);
        } else if !p.as_os_str().is_empty() {
            // (from where, nobody knows)
            self.unsure = true;
        }
    }

    /// Everything in this folder is another launcher's, whatever it is.
    pub fn realm(&mut self, title: &str, p: &Path) {
        if is_there(p) {
            self.add(title, p, true);
        }
    }

    /// A prefix that is used, with what its drives are.
    pub fn uses_prefix(&mut self, title: &str, p: &Path, own: bool) {
        self.uses(title, p, own);
        for e in std::fs::read_dir(p.join("dosdevices")).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if n.len() == 2 && n.ends_with(':') && n != "c:" && n != "z:" {
                self.uses(title, &e.path(), false);
            }
        }
    }

    /// What is in a folder. One that isn't there has nothing; one that can't be read, or whose disk is away, may have anything.
    pub fn list(&mut self, d: &Path) -> Vec<PathBuf> {
        match std::fs::read_dir(d) {
            Ok(all) => all.filter_map(|e| e.map_err(|_| self.unsure = true).ok()).map(|e| e.path()).collect(),
            Err(e) => {
                self.unsure |= e.kind() != std::io::ErrorKind::NotFound || is_link(d);
                Vec::new()
            }
        }
    }

    pub fn read(&mut self, f: &Path) -> Option<Vec<u8>> {
        std::fs::read(f).map_err(|e| self.unsure |= e.kind() != std::io::ErrorKind::NotFound || is_link(f)).ok()
    }

    pub fn read_json(&mut self, f: &Path) -> Option<Value> {
        let v = self.read(f).map(|d| serde_json::from_slice::<Value>(&d));
        self.unsure |= matches!(v, Some(Err(_)));
        v?.ok()
    }

    /// The files that a list of discs or tracks names are used too.
    fn uses_listed(&mut self, title: &str, p: &Path) {
        if own::is_list(p) && p.is_file() && (std::fs::File::open(p).is_err() || p.metadata().is_ok_and(|m| m.len() >= own::MOST_LIST)) {
            self.unsure = true;
        }
        for f in listed(p, 3) {
            self.uses(title, &f, false);
        }
    }

    /// The folders that are nobody's.
    fn places(settings: &Settings) -> World {
        let mut w = World::places_at_home();
        for p in crate::gamesdir::shared_of(settings).into_iter().chain(settings.library_folders.iter().cloned()).chain(settings.custom_runtime.iter().cloned()) {
            w.never(p);
        }
        // every drive's top
        for p in crate::gamesdir::mounts() {
            w.never(p);
        }
        w
    }

    /// What the other launchers have, and nothing else.
    pub fn of_launchers() -> World {
        let mut w = World::default();
        w.launchers(&[], &|_, title| title.to_string());
        w
    }

    /// Those that aren't said in the settings and are no drives.
    fn places_at_home() -> World {
        let mut w = World::default();
        let home = paths::home();
        let mut named = String::new();
        for config in [Some(paths::desktop_config_home()), Some(paths::config_home()).filter(|_| paths::DEV)].into_iter().flatten() {
            named += &w.read(&config.join("user-dirs.dirs")).map(|d| String::from_utf8_lossy(&d).to_string() + "\n").unwrap_or_default();
        }
        let named = named.lines().filter_map(|l| Some(l.trim().strip_prefix("XDG_")?.split_once("_DIR=")?.1.trim_matches('"').replace("$HOME", &home.to_string_lossy())));
        for p in named.map(PathBuf::from).chain(["Desktop", "Downloads", "Documents", "Music", "Pictures", "Videos", "Public", "Templates"].map(|d| home.join(d)))
            .chain([home.clone(), paths::downloads(), paths::games_root(), paths::data_home(), paths::config_home(), paths::cache_home(),
                    paths::desktop_data_home(), paths::desktop_config_home(), paths::desktop_cache_home(),
                    paths::default_prefix(), paths::retro_prefix(), paths::uwp_prefix(), paths::app_prefixes(), crate::guestsetup::systems_dir(), paths::runners()]) {
            w.never(p);
        }
        #[cfg(feature = "dev")]
        for p in crate::dev::never_deleted() {
            w.never(p);
        }
        for d in ["bin", "src", "code", "Code", "dev", "work", "projects", "Projects", "Nextcloud", "Dropbox", "OneDrive", "Sync", "snap"] {
            w.never(home.join(d));
        }
        // (what programs keep there, and other people's homes)
        let real = trail(&home).1;
        let hidden: Vec<PathBuf> = w.list(&real).into_iter().filter(|p| p.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))).collect();
        let homes = real.parent().into_iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten()).map(|e| e.path()).filter(|_| paths::home().starts_with("/home"));
        for p in hidden.into_iter().chain(homes) {
            w.never(p);
        }
        for p in [paths::gui_data(), paths::uwp_data(), paths::gui_config(), paths::gui_cache()] {
            w.inside.push(trail(&p).1);
            w.never(p);
        }
        w
    }

    /// As it is now, without the game being removed.
    pub fn now(but: &Entry) -> World {
        // (not a launcher's entry that is this very app: Gui::rebuild_apps)
        let mine = match but {
            Entry::Store { home, name } => {
                let s = uwp::Data::of(home.as_deref()).read_source(name).unwrap_or_default();
                prefix_around(&s.pkg_dir).into_iter().chain(s.prefix).map(|p| trail(&p).1).collect()
            }
            _ => Vec::new(),
        };
        World::read_all(but, mine)
    }

    /// Once more, when the game may be out of the library already.
    pub fn again(&self, but: &Entry) -> World {
        World::read_all(but, self.mine.clone())
    }

    fn read_all(but: &Entry, mine: Vec<PathBuf>) -> World {
        let settings = Settings::load();
        let mut w = World::places(&settings);
        // (a file that can't be read may name a library folder)
        if let Some(d) = w.read(&paths::gui_config().join("settings.json")) {
            w.unsure |= serde_json::from_slice::<Settings>(&d).is_err();
        }
        let renamed = State::load().renamed;
        let named = |id: &str, title: &str| renamed.get(id).cloned().unwrap_or_else(|| title.to_string());
        w.windows_games(but, &named);
        w.consoles(but, &named);
        w.store_apps(but, &named);
        // and what other launchers have, shown in the library or not
        w.launchers(&mine, &named);
        w.mine = mine;
        w
    }

    fn windows_games(&mut self, but: &Entry, named: &dyn Fn(&str, &str) -> String) {
        for f in self.list(&wingames::dir()).into_iter().filter(|p| p.extension().is_some_and(|x| x == "json")) {
            let Some(v) = self.read_json(&f) else {
                // (gone since the folder was read, or unreadable: it had something to say)
                self.unsure = true;
                continue;
            };
            let Ok(g) = serde_json::from_value::<WinGame>(v.clone()) else {
                self.unsure = true;
                continue;
            };
            let id = format!("win:{}", g.id);
            if *but == Entry::Other(id.clone()) {
                continue;
            }
            // (one that says nothing of where it is may be of a Pogue that says it in another way)
            self.unsure |= g.id.is_empty() || g.exe.as_os_str().is_empty() && g.os.is_none();
            let title = named(&id, &g.title);
            self.uses(&title, &g.exe, false);
            self.uses_prefix(&title, &g.prefix, false);
            if g.os.is_none() {
                self.uses(&title, &own_folder(&g), true);
                self.linked_from(&title, &own_folder(&g), 3);
            }
            for p in g.workdir.iter().cloned().chain(wingames::cd_images(&g)).chain(started_with(&g)) {
                self.uses(&title, &p, false);
                self.uses_listed(&title, &p);
            }
            // (whatever else it names, also in what a newer Pogue wrote)
            for p in texts(&v).into_iter().flat_map(|t| named_in(t, Some(&g.prefix))) {
                self.uses(&title, &p, false);
            }
            if let Some(os) = &g.os {
                let is_dir = os.disk.is_dir();
                self.uses(&title, &os.disk, is_dir);
                if let Some(d) = &os.dos {
                    self.uses(&title, &d.disk, false);
                }
                self.uses(&title, &crate::guestsetup::systems_dir().join(&g.id), true);
            }
        }
    }

    /// What the links in another game's folder lead to, as deep as games have such.
    fn linked_from(&mut self, title: &str, d: &Path, deep: u32) {
        if is_general(&trail(d).1) {
            return;
        }
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_symlink() => self.uses(title, &e.path(), false),
                Ok(t) if t.is_dir() && deep > 0 => self.linked_from(title, &e.path(), deep - 1),
                _ => {}
            }
        }
    }

    fn consoles(&mut self, but: &Entry, named: &dyn Fn(&str, &str) -> String) {
        for c in Console::ALL {
            let Some(v) = self.read_json(&c.dir().join("games.json")) else { continue };
            let Ok(all) = serde_json::from_value::<std::collections::BTreeMap<String, Known>>(v.clone()) else {
                self.unsure = true;
                continue;
            };
            let extras: Vec<crate::consoles::Extra> = self.read_json(&c.dir().join("extras.json")).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
            for (n, k) in &all {
                let id = format!("{}:{n}", c.source().key());
                if *but == Entry::Other(id.clone()) {
                    continue;
                }
                self.unsure |= k.path.as_os_str().is_empty();
                let title = named(&id, &k.name);
                for p in std::iter::once(&k.path).chain(&k.discs) {
                    self.uses(&title, p, false);
                    self.uses_listed(&title, p);
                }
                for e in extras.iter().filter(|e| e.is_for(k) && !e.is_refused_by(k)) {
                    self.uses(&title, &e.path, e.path.is_dir());
                }
                for p in console_files(c, k).unwrap_or_default().iter().chain(&k.within) {
                    self.uses(&title, p, p.is_dir());
                    if p.is_dir() {
                        self.linked_from(&title, p, 3);
                    }
                }
                for p in v.get(n).map(texts).unwrap_or_default().into_iter().flat_map(|t| named_in(t, None)) {
                    self.uses(&title, &p, false);
                }
            }
        }
        // (a console this Pogue doesn't know, with games in the library of one that does)
        for d in self.list(&paths::gui_data()) {
            let known = d.file_name().is_some_and(|n| Console::ALL.iter().any(|c| n == c.source().key()));
            if !known && is_there(&d.join("games.json")) {
                let empty = self.read_json(&d.join("games.json")).is_some_and(|v| v.as_object().is_some_and(|o| o.is_empty()) || v.as_array().is_some_and(|a| a.is_empty()));
                self.unsure |= !empty;
            }
        }
    }

    /// Store apps, with every version of them.
    fn store_apps(&mut self, but: &Entry, named: &dyn Fn(&str, &str) -> String) {
        let shown = crate::apps::Cached::load().uwp;
        let mut homes = vec![None];
        for app in self.list(&paths::versions_home()).into_iter().filter(|p| p.is_dir()) {
            homes.extend(self.list(&app).into_iter().filter(|p| p.is_dir()).map(Some));
        }
        for home in homes {
            let d = uwp::Data::of(home.as_deref());
            let mut names = BTreeSet::new();
            for dir in [d.sources(), d.versions(), d.prefix.join("drive_c").join(uwp::APPS_DIR)] {
                for p in self.list(&dir) {
                    let n = p.file_name().unwrap_or_default().to_string_lossy().to_string();
                    names.extend(if p.is_dir() { Some(n) } else { n.strip_suffix(".source").map(str::to_string) });
                }
            }
            for name in names {
                if *but == (Entry::Store { home: home.clone(), name: name.clone() }) {
                    continue;
                }
                let title = named(&name, shown.iter().find(|a| a.name == name).map_or(name.as_str(), |a| a.title()));
                self.uses(&title, &d.app_dir(&name), true);
                self.uses(&title, &d.packages().join(&name), true);
                self.uses_prefix(&title, &d.app_prefix(&name), false);
                if let Some(s) = d.read_source(&name) {
                    self.uses(&title, &s.pkg_dir, true);
                } else if is_there(&d.source_file(&name)) {
                    self.unsure = true;
                }
                for (slot, source) in self.slots(&d, &name) {
                    if *but != (Entry::Slot { name: name.clone(), slot }) || home.is_some() {
                        self.uses(&title, &source, true);
                    }
                }
            }
        }
    }

    /// The versions of a Store app that are kept beside the one in use, and where each is from.
    fn slots(&mut self, d: &uwp::Data, name: &str) -> Vec<(String, PathBuf)> {
        let mut out = Vec::new();
        for v in self.list(&d.versions().join(name)) {
            let Some(text) = self.read(&v.join("source")) else { continue };
            match String::from_utf8(text) {
                Ok(t) => out.push((v.file_name().unwrap_or_default().to_string_lossy().to_string(), PathBuf::from(t.lines().next().unwrap_or_default().trim()))),
                Err(_) => self.unsure = true,
            }
        }
        out.retain(|(_, s)| !s.as_os_str().is_empty());
        out
    }

    /// Who uses what is at this place, or something in it.
    pub fn used(&self, at: &Path) -> Option<String> {
        let it = id(at);
        let in_these: BTreeSet<Id> = at.ancestors().filter_map(id).collect();
        let is = |u: &&Use| u.at.starts_with(at) || u.passed.iter().any(|p| p.starts_with(at)) || it.is_some_and(|it| u.above.contains(&it))
            || u.own && (at.starts_with(&u.at) || u.is.is_some_and(|i| in_these.contains(&i)));
        self.uses.iter().find(is).map(|u| u.title.clone())
    }

    /// Whether what is at this place (`place`) must stay.
    pub fn keeps(&self, at: &Path, what: What) -> Option<Why> {
        if self.unsure {
            return Some(Why::Unsure);
        }
        #[cfg(feature = "dev")]
        if crate::dev::only_read(at) {
            return Some(Why::General);
        }
        if self.never.iter().any(|n| n.starts_with(at)) || id(at).is_some_and(|i| self.never_ids.contains(&i))
            || match what { What::Any => is_general(at), What::Game => is_general_place(at), What::Prefix => false }
            || at.components().count() < 3 || crate::trash::is_around_one(at) {
            return Some(Why::General);
        }
        if self.inside.iter().any(|d| is_in(at, d)) && !may_go_inside(at) {
            return Some(Why::General);
        }
        self.used(at).map(Why::Used)
    }

    /// Whether this very file or folder is one that must stay, or has one in it that must.
    pub fn guards(&self, i: Id) -> bool {
        self.never_ids.contains(&i) || self.uses.iter().any(|u| u.above.contains(&i))
    }

    /// Whether no folder that is nobody's is in this one.
    pub fn is_free(d: &Path) -> bool {
        let at = trail(d).1;
        !is_general(&at) && {
            let w = World::places(&Settings::load());
            !w.never.iter().any(|n| n.starts_with(&at)) && !id(&at).is_some_and(|i| w.never_ids.contains(&i))
        }
    }

    /// The same, without asking other disks than the one it is on: one of them may not answer. Not enough to delete anything.
    pub fn looks_free(d: &Path) -> bool {
        let at = trail(d).1;
        let settings = Settings::load();
        let mut others = crate::gamesdir::all_of(&settings).into_iter().chain(settings.library_folders.iter().cloned())
            .chain(settings.custom_runtime.iter().cloned()).chain(crate::gamesdir::mounts());
        !is_general(&at) && !others.any(|n| n.starts_with(&at) || n.starts_with(d)) && {
            let w = World::places_at_home();
            !w.never.iter().any(|n| n.starts_with(&at)) && !id(&at).is_some_and(|i| w.never_ids.contains(&i))
        }
    }
}
