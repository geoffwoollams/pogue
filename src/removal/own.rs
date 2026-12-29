//! What is certainly a game's own. A folder is only when there is proof of it (`Own::proof`): it is called like the game,
//! Pogue made it for the game, or everything in it is known to be the game's. That nothing strange was found is no proof;
//! something strange takes the proof away, though.
use super::world::{id, is_general, is_link, small, trail, Id};
use super::Why;
use crate::{paths, saves, util, wingames};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

// --------------------------------------------------------------------------------------------------------------- lists

/// A list of discs or tracks is never bigger.
pub const MOST_LIST: u64 = 1 << 20;

pub fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn is_list(p: &Path) -> bool {
    ["m3u", "m3u8", "cue", "gdi", "ccd", "mds"].contains(&ext(p).as_str())
}

/// The files a list of discs or tracks names, wherever they are, and those of the lists it names.
pub fn listed(p: &Path, deep: u32) -> Vec<PathBuf> {
    let ext = ext(p);
    if !is_list(p) || !p.metadata().is_ok_and(|m| m.is_file() && m.len() < MOST_LIST) || deep == 0 {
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
    // (what these have beside them under the same name)
    let beside: &[&str] = match ext.as_str() {
        "mds" => &["mdf"],
        "ccd" => &["img", "sub"],
        _ => &[],
    };
    out.extend(std::fs::read_dir(from).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|f| f.file_stem().zip(p.file_stem()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b)) && beside.contains(&self::ext(f).as_str())));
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

// --------------------------------------------------------------------------------------------------------------- names

/// Names of folders that games have in theirs.
const PARTS: &[&str] = &["bin", "bin32", "bin64", "binaries", "win32", "win64", "windows", "linux", "linux32", "linux64", "x86", "x64", "x8664", "system", "system32", "release",
    "retail", "tools", "support", "redist", "redistributables", "commonredist", "installers", "installer", "setup", "install", "directx", "dotnet", "vcredist", "engine", "data",
    "base", "game", "main", "launcher", "editor", "editors", "sdk", "server", "dedicatedserver", "mods", "addons", "plugins", "patch", "patches", "update", "updates", "extras",
    "bonus", "goodies", "utilities", "utils", "dosbox", "scummvm", "python", "jre", "java", "runtime", "lib", "lib32", "lib64", "libs", "punkbuster", "pb", "gamespy",
    "easyanticheat", "battleye", "docs", "doc", "manual", "manuals", "help", "screenshots", "cd", "disc", "disk", "app", "resources", "content", "maps", "music", "sound", "sounds",
    "movies", "video", "videos", "graphics", "images", "textures", "fonts", "saves", "save", "audio", "www", "js", "img", "locales", "scripts", "shaders", "levels", "models"];

pub fn is_part(name: &str) -> bool {
    let n = saves::norm(name);
    PARTS.contains(&n.as_str()) || PARTS.contains(&n.trim_end_matches(|c: char| c.is_ascii_digit()))
}

/// Whether a name may be about something called one of these.
pub fn is_about(name: &str, called: &[String]) -> bool {
    let n = saves::norm(name);
    called.iter().any(|c| *c == n || n.len() >= 3 && c.len() >= 3 && (n.contains(c.as_str()) || c.contains(n.as_str())))
}

pub fn name_of(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_string()
}

fn stem(n: &str) -> &str {
    n.rsplit_once('.').map_or(n, |(s, _)| s)
}

/// A game's name without what says which edition or version it is: "Kites v1.2 (GOG)" and "Kites-1.2-win64" are "kites",
/// but "Kites 2" is another game.
pub fn bare(name: &str) -> String {
    const EDITIONS: &[&str] = &["goty", "gog", "steam", "win", "win32", "win64", "windows", "pc", "linux", "x64", "x86", "64bit", "32bit", "x8664", "portable", "deluxe", "gold", "complete",
        "definitive", "remastered", "enhanced", "edition", "demo", "beta", "alpha", "final", "release", "market", "usa", "europe", "japan", "world", "en", "eu", "us", "uk", "the"];
    let name = wingames::title_from_folder(Path::new(name.trim()));
    let words: Vec<&str> = name.split([' ', '_', '-']).filter(|w| !saves::norm(w).is_empty()).collect();
    let is_version = |w: &str| {
        let d = w.strip_prefix(['v', 'V']).unwrap_or(w);
        d.starts_with(|c: char| c.is_ascii_digit()) && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') && (d.len() < w.len() || d.contains('.'))
    };
    let mut keep = words.len();
    while keep > 1 && (is_version(words[keep - 1]) || EDITIONS.contains(&saves::norm(words[keep - 1]).as_str())) {
        keep -= 1;
    }
    let from = usize::from(keep > 1 && words[0].eq_ignore_ascii_case("the"));
    saves::norm(&words[from..keep].concat())
}

/// Whether a name could be any game's, or anything's.
pub fn says_nothing(n: &str) -> bool {
    n.chars().count() < 2 || is_part(n) || super::world::holds_many(n) || n.chars().all(|c| c.is_ascii_digit())
        || ["start", "play", "run", "default", "eboot", "autorun", "index", "client", "program", "application", "loader", "dosbox", "nw", "electron", "javaw"].contains(&n)
}

// ------------------------------------------------------------------------------------------------- folders Pogue made

/// The folders that Pogue made for one game, as they were then.
#[derive(Serialize, Deserialize, PartialEq, Clone, Copy)]
struct Made {
    inode: u64,
    created: Option<u64>,
}

fn made_file() -> PathBuf {
    paths::gui_data().join("made-folders.json")
}

fn as_made(d: &Path) -> Option<Made> {
    let m = d.symlink_metadata().ok().filter(|m| m.is_dir())?;
    let created = m.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|t| t.as_nanos() as u64);
    Some(Made { inode: m.ino(), created })
}

/// Note a folder that was just made for one game and nothing else.
pub fn note_made(d: &Path) {
    if cfg!(test) {
        return;
    }
    let at = trail(d).1;
    // (C:\\Games, or a prefix: more games come into it)
    if is_general(&at) {
        return;
    }
    let _one = util::alone("made-folders");
    let mut all = made();
    all.retain(|p, _| p.symlink_metadata().is_ok() || !p.parent().is_some_and(Path::is_dir));
    if let Some(m) = as_made(&at) {
        all.insert(at, m);
        let _ = util::write_atomic(&made_file(), &serde_json::to_vec_pretty(&all).unwrap_or_default());
    }
}

fn made() -> BTreeMap<PathBuf, Made> {
    std::fs::read(made_file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

/// Whether this folder is one of those, or in one.
fn was_made(d: &Path) -> bool {
    let all = made();
    d.ancestors().any(|a| all.get(a).is_some_and(|m| as_made(a) == Some(*m)))
}

// ---------------------------------------------------------------------------------------------------------- the proof

/// Everything in a folder, itself first: (where, whether it is a folder). None if not all of it can be seen, or another
/// drive is mounted in it. `but`: folders not to look in.
pub fn walk(d: &Path, but: &BTreeSet<Id>) -> Option<Vec<(PathBuf, bool)>> {
    let dev = d.symlink_metadata().ok()?.dev();
    if crate::gamesdir::mounts().iter().any(|m| m.starts_with(d) && m != d) {
        return None;
    }
    let (mut out, mut todo) = (vec![(d.to_path_buf(), true)], vec![d.to_path_buf()]);
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).ok()? {
            let p = e.ok()?.path();
            let m = p.symlink_metadata().ok()?;
            if but.contains(&(m.dev(), m.ino())) {
                continue;
            }
            if m.dev() != dev {
                return None;
            }
            if m.is_dir() {
                todo.push(p.clone());
            }
            out.push((p, m.is_dir()));
        }
    }
    Some(out)
}

/// A game, as far as it says what is its own.
#[derive(Default)]
pub struct Own {
    /// Its names, from what is in its files.
    pub names: Vec<String>,
    /// Its title: it may be from the folder's own name.
    pub title: String,
    /// Files that are its own.
    pub files: BTreeSet<PathBuf>,
    /// Files in the game's folder by their place in it, in small letters, that its package lists.
    pub listed: BTreeSet<String>,
    pub program: PathBuf,
    /// The prefix Pogue made for it alone.
    pub prefix: Option<PathBuf>,
    /// Its other prefix, which is no part of its files.
    pub not: BTreeSet<Id>,
    /// Its kind has one program, so that others there may be others' games.
    pub one_program: bool,
    /// A Store package's folder may have its whole name: the name, the version, and whose it is.
    pub package: bool,
}

impl Own {
    pub fn new(title: &str, program: &Path) -> Own {
        // (a game that is a folder: its name proves nothing about itself)
        let stem = if program.is_dir() { String::new() } else { program.file_stem().unwrap_or_default().to_string_lossy().to_string() };
        let mut names = vec![bare(&stem), saves::norm(&stem)];
        names.retain(|n| !says_nothing(n));
        names.dedup();
        Own { names, title: title.into(), program: program.into(), files: BTreeSet::from([trail(program).1]), one_program: true, ..Default::default() }
    }

    pub fn and_named(mut self, name: &str) -> Own {
        self.names.extend([bare(name), saves::norm(name)].into_iter().filter(|n| !says_nothing(n)));
        self
    }

    /// Everything it goes by.
    pub fn called(&self) -> Vec<String> {
        let mut all = self.names.clone();
        all.extend([bare(&self.title), saves::norm(&self.title)].into_iter().filter(|n| !says_nothing(n)));
        all.sort();
        all.dedup();
        all
    }

    /// Whether a name is one of the game's.
    fn is_one_of(name: &str, names: &[String]) -> bool {
        [bare(name), saves::norm(name)].iter().any(|n| !says_nothing(n) && names.contains(n))
    }

    /// Whether a disc's name is this game's: "Kites (Disc 2)".
    pub fn is_a_disc_of(&self, stem: &str) -> bool {
        let n = saves::norm(stem);
        self.is_called(stem) || self.called().iter().any(|c| c.chars().count() >= 3 && n.strip_prefix(c.as_str())
            .is_some_and(|r| ["disc", "disk", "cd", "dvd", "track", "side"].iter().any(|w| r.contains(w)) || r.chars().count() == 1))
    }

    pub fn is_called(&self, name: &str) -> bool {
        Own::is_one_of(name, &self.called())
    }

    /// The same for a folder on a C: drive, where names are cut or have a letter more (KEEN4 for KEEN4E.EXE).
    fn is_nearly_called(&self, name: &str) -> bool {
        let n = saves::norm(name);
        self.called().iter().any(|c| {
            let (short, long) = if c.len() < n.len() { (c, &n) } else { (&n, c) };
            short.chars().count() >= 4 && long.strip_prefix(short.as_str()).is_some_and(|r| r.chars().count() <= 3 && !r.contains(|c: char| c.is_ascii_digit()))
        }) && !says_nothing(&n)
    }

    fn is_listed(&self, rel: &Path) -> bool {
        let r = small(rel);
        const PACKAGE: &[&str] = &["appxmanifest.xml", "appxblockmap.xml", "appxsignature.p7x", "[content_types].xml", "microsoft.system.package.metadata", "appxmetadata", "resources.pri"];
        !self.listed.is_empty() && (self.listed.contains(&r) || PACKAGE.contains(&r.split('/').next().unwrap_or_default()))
    }

    /// Whether everything here is known to be the game's.
    fn knows_all(&self, d: &Path, all: &[(PathBuf, bool)]) -> bool {
        let stem = self.program.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
        const BESIDE: &[&str] = &["exe", "com", "dll", "ini", "cfg", "dat", "ico", "pif", "pak", "hlp", "cnt", "pdb", "manifest", "config", "sh", "x86_64", "x86", "sbi"];
        all.iter().filter(|(_, is_dir)| !is_dir).all(|(p, _)| {
            let same = p.parent() == Some(d) && p.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == stem) && BESIDE.contains(&ext(p).as_str());
            !is_link(p) && (same || self.files.contains(p)) || p.strip_prefix(d).is_ok_and(|r| self.is_listed(r))
        })
    }

    /// That this folder (`place`) is the game's own, with everything in it; or why that isn't certain.
    pub fn proof(&self, d: &Path) -> Result<(), Why> {
        let Some(all) = walk(d, &self.not) else { return Err(Why::Unsure) };
        if self.knows_all(d, &all) {
            return Ok(());
        }
        let mut name = name_of(d);
        if self.package {
            name.truncate(name.find('_').unwrap_or(name.len()));
        }
        let on_c = d.ancestors().any(|a| a.file_name().is_some_and(|n| n == "drive_c"));
        // (a prefix that is the game's alone has what its installer put there)
        let made = was_made(d) || self.prefix.as_ref().is_some_and(|p| d.starts_with(p.join("drive_c")));
        let by_name = Own::is_one_of(&name, &self.names) || on_c && self.is_nearly_called(&name);
        let by_title = self.is_called(&name);
        let disc = is_a_disc(d);
        if !(made || by_name || by_title || disc) || self.has_others(d, &all, made) {
            return Err(Why::General);
        }
        // (an archive may have had several games in it: another program beside its own may be one)
        if made && !on_c && !by_name && self.one_program && all.iter().any(|(p, is_dir)| !is_dir && self.is_another_program(d, p)) {
            return Err(Why::General);
        }
        // only its title is the folder's name, and may be from it: then every file has to be of a kind that programs have
        if !made && !by_name && !disc && !all.iter().filter(|x| !x.1).all(|(p, _)| self.is_programs(d, p)) {
            return Err(Why::General);
        }
        Ok(())
    }

    /// Whether this is a program right in the folder that doesn't say it belongs to the game.
    fn is_another_program(&self, d: &Path, p: &Path) -> bool {
        let n = name_of(p);
        let s = stem(&n);
        const TOOLS: &[&str] = &["config", "settings", "setting", "options", "register", "test", "dos4gw", "cwsdpmi", "setsound", "sound", "server", "crashhandler"];
        p.parent() == Some(d) && !self.files.contains(p) && is_program(p, &n) && !is_about(s, &self.called()) && !is_part(s) && !TOOLS.contains(&saves::norm(s).as_str())
    }

    /// Whether a folder that was made for a game has nothing in it that the player put there.
    pub fn is_untouched(&self, d: &Path) -> Result<(), Why> {
        let all = walk(d, &self.not).ok_or(Why::Unsure)?;
        if self.has_others(d, &all, true) { Err(Why::General) } else { Ok(()) }
    }

    fn is_programs(&self, d: &Path, p: &Path) -> bool {
        const KINDS: &[&str] = &["exe", "com", "bat", "dll", "so", "ini", "cfg", "conf", "dat", "data", "bin", "pak", "pk3", "pk4", "wad", "vpk", "ico", "icns", "lua", "py", "pyc", "pyo", "rpa",
            "rpyc", "rpy", "rgssad", "rgss3a", "rxdata", "rvdata", "rvdata2", "json", "js", "css", "xml", "manifest", "config", "ogg", "wav", "mid", "lib", "pdb", "fon", "ttf", "otf", "asar",
            "pck", "assets", "ress", "resource", "bundle", "unity3d", "cache", "cab", "msi", "inf", "drv", "vxd", "ocx", "hlp", "cnt", "sav", "log", "sh", "x86_64", "x86", "exp", "map", "lvl",
            "bmp", "tga", "dds", "shader", "fx", "glsl", "hlsl", "win", "love", "jar", "swf", "nexe", "wasm", "node", "ovl", "rsrc", "grp", "art", "idx", "db", "lang", "strings", "loc"];
        let first = p.strip_prefix(d).ok().filter(|r| r.components().count() > 1).and_then(|r| r.components().next()).map(|c| c.as_os_str().to_string_lossy().to_string());
        let n = name_of(p);
        KINDS.contains(&ext(p).as_str()) || is_paper(stem(&n)) || is_picture(stem(&n)) || first.is_some_and(|f| is_part(&f)) || self.files.contains(p)
    }

    /// Whether a folder has something of the player's, or another game, in it. `made`: by the game's installer, so that what
    /// is there in other ways than by its name isn't strange.
    fn has_others(&self, d: &Path, all: &[(PathBuf, bool)], made: bool) -> bool {
        const DISCS: &[&str] = &["iso", "chd", "cue", "gdi", "cdi", "nrg", "mdf", "mds", "ccd", "rvz", "wbfs", "gcz", "gcm", "cso", "ciso", "pbp", "nes", "sfc", "smc", "z64", "n64", "v64",
            "gb", "gbc", "gba", "nds", "sms", "smd", "m3u", "appimage", "apk", "pkg"];
        const LETTERS: &[&str] = &["docx", "odt", "xls", "xlsx", "ods", "pptx", "odp", "heic", "3gp", "kdbx", "kdb", "psd", "xcf", "kra", "tex", "eml", "msg", "mbox", "pst", "vcf", "ics", "one",
            "indd", "dwg", "blend", "raw", "cr2", "nef", "arw", "dng"];
        const FILMS: &[&str] = &["mov", "mkv", "mp4", "m4v", "avi", "mp3", "flac", "m4a"];
        const ARCHIVES: &[&str] = &["zip", "7z", "rar", "tar", "gz", "xz", "bz2", "tgz", "zst"];
        const PHOTOS: &[&str] = &["photos", "photo", "pictures", "mypictures", "camera", "cameraroll", "dcim", "documents", "mydocuments", "letters", "work", "private", "personal", "family", "backup", "backups"];
        let called = self.called();
        let about = |n: &str| is_about(n, &called) || is_part(n);
        for (p, is_dir) in all.iter().skip(1) {
            let (n, e) = (name_of(p), ext(p));
            let s = stem(&n).to_string();
            let rel = p.strip_prefix(d).unwrap_or(p);
            let (top, link) = (rel.components().count() == 1, is_link(p));
            if *is_dir {
                let own_name = saves::norm(&n);
                if ["dcim", "cameraroll"].contains(&own_name.as_str()) || top && PHOTOS.contains(&own_name.as_str()) || [".git", ".hg", ".svn", "steamapps", "drive_c"].contains(&n.to_lowercase().as_str()) {
                    return true;
                }
                continue;
            }
            if link || self.files.contains(p) || self.is_listed(rel) {
                continue;
            }
            if is_photo(&n) || LETTERS.contains(&e.as_str()) && !(is_about(&s, &called) && e != "kdbx") && !is_paper(&s) {
                return true;
            }
            if DISCS.contains(&e.as_str()) && !about(&s) && !made {
                return true;
            }
            if top && !made {
                let old = ["backup", "copy", "old"].iter().any(|w| saves::norm(&s).contains(w));
                if ARCHIVES.contains(&e.as_str()) && (!about(&s) || old) || FILMS.contains(&e.as_str()) && !about(&s)
                    || ["doc", "pdf", "rtf"].contains(&e.as_str()) && !about(&s) && !is_paper(&s) || ["jpg", "jpeg"].contains(&e.as_str()) && !about(&s) && !is_picture(&s) {
                    return true;
                }
            }
            // a program that is called like a folder it is in, which isn't this game's: another game
            if self.one_program && is_program(p, &n) || DISCS.contains(&e.as_str()) {
                let in_these = rel.parent().into_iter().flat_map(|r| r.components()).map(|c| c.as_os_str().to_string_lossy().to_string());
                for f in in_these.filter(|f| !is_part(f) && !self.is_ours(f)) {
                    if is_about(&s, &[saves::norm(&f)]) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Whether a folder in the game's may be more of it: "Kites Editor", but not "Kites 2".
    fn is_ours(&self, name: &str) -> bool {
        let n = saves::norm(name);
        self.is_called(name) || self.called().iter().any(|c| c.chars().count() >= 3 && n.strip_prefix(c.as_str()).is_some_and(|r| !r.contains(|c: char| c.is_ascii_digit())))
    }
}

fn is_program(p: &Path, n: &str) -> bool {
    match ext(p).as_str() {
        "exe" | "com" | "scr" | "bat" => !wingames::is_helper(p) && !wingames::looks_like_installer(p),
        "xex" | "xbe" | "x86_64" | "x86" => true,
        "sh" => !["install", "uninstall", "setup"].contains(&stem(n).to_lowercase().as_str()),
        _ => false,
    }
}

/// (a camera's names)
fn is_photo(n: &str) -> bool {
    let l = n.to_lowercase();
    let e = l.rsplit_once('.').map(|x| x.1).unwrap_or_default();
    ["jpg", "jpeg", "heic", "png"].contains(&e) && (["img_", "dsc", "pxl_", "dcim"].iter().any(|c| l.starts_with(c)) || l.starts_with("20") && l.bytes().take(8).all(|b| b.is_ascii_digit()))
}

fn is_picture(n: &str) -> bool {
    ["icon", "cover", "splash", "logo", "title", "back", "background", "screenshot", "folder", "banner", "poster", "front", "box"].iter().any(|w| saves::norm(n).contains(w))
}

fn is_paper(n: &str) -> bool {
    ["manual", "readme", "guide", "help", "licen", "eula", "reference", "map", "quick", "note", "install", "credits", "story", "changelog", "copying"].iter().any(|w| saves::norm(n).contains(w))
}

/// Whether a folder is laid out as a PlayStation 3's disc, and has nothing else in it.
fn is_a_disc(d: &Path) -> bool {
    let all: Vec<String> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| name_of(&e.path()).to_uppercase()).collect();
    all.iter().any(|n| n == "PS3_GAME") && all.iter().all(|n| ["PS3_GAME", "PS3_UPDATE", "PS3_EXTRA", "PS3_CONTENT", "PS3_DISC.SFB", "PS3_VPRM"].contains(&n.as_str()) || n.starts_with("PS3_GM"))
}

/// What a Store package says is in it (its block map), in small letters.
pub fn package_files(d: &Path) -> BTreeSet<String> {
    let map = crate::tiles::find_ci(d, "AppxBlockMap.xml").filter(|p| p.metadata().is_ok_and(|m| m.len() < 64 << 20));
    let text = map.and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    text.split("<File ").skip(1).filter_map(|t| t.split_once("Name=\"")?.1.split_once('"').map(|x| x.0))
        .map(|n| n.replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\"").replace('\\', "/").to_lowercase()).collect()
}

// -------------------------------------------------------------------------------------------------- the whole prefix

/// Whether everything in a prefix is Windows' own or the game's: no other program, and nothing another program keeps there.
/// `mine`: the game's files and saves (their places).
pub fn is_all_its_own(prefix: &Path, own: &Own, company: &str, mine: &[PathBuf]) -> bool {
    const TOP: &[&str] = &["drive_c", "dosdevices", "system.reg", "user.reg", "userdef.reg", ".update-timestamp", "pfx.lock", "version", "tracked_files", "config_info", "winetricks.log", "creation_sync_guard", ".pogue"];
    // (what Windows, Wine and what games bring along put in the places programs use)
    const COMMON: &[&str] = &["microsoft", "microsoftcorporation", "microsoftgames", "windows", "windowsnt", "windowsmediaplayer", "internetexplorer", "commonfiles", "packagecache", "temp", "packages", "programs", "public",
        "default", "allusers", "application data", "applicationdata", "localsettings", "startmenu", "templates", "recent", "sendto", "nethood", "printhood", "cookies", "favorites", "links", "searches", "contacts",
        "desktop", "downloads", "documents", "mydocuments", "mygames", "savedgames", "music", "mymusic", "pictures", "mypictures", "videos", "myvideos", "local", "locallow", "roaming", "appdata", "history",
        "temporaryinternetfiles", "inetcache", "d3dscache", "crashdumps", "nvidia", "nvidiacorporation", "ageiatechnologies", "physx", "openal", "amd", "intel", "msbuild", "referenceassemblies", "dotnet", "wine", "mono",
        "gecko", "directx", "windowsapps", "uwp", "uninstallinformation", "gameexplorer", "windowspowershell", "3dobjects", "comms", "publishers", "virtualstore", "regid199106commicrosoft"];
    let called = own.called();
    let company = saves::norm(company);
    let is_mine = |p: &Path| mine.iter().any(|m| p.starts_with(m));
    let holds_mine = |p: &Path| mine.iter().any(|m| m.starts_with(p));
    // (nothing but empty folders)
    let empty = |d: &Path| walk(d, &BTreeSet::new()).is_some_and(|a| a.iter().all(|x| x.1));
    let mut todo = vec![(prefix.to_path_buf(), 0)];
    while let Some((d, deep)) = todo.pop() {
        let Ok(all) = std::fs::read_dir(&d) else { return false };
        let in_users = d.strip_prefix(prefix.join("drive_c/users")).is_ok();
        for e in all {
            let Ok(p) = e.map(|e| e.path()) else { return false };
            let (n, norm) = (name_of(&p), saves::norm(&name_of(&p)));
            if is_mine(&p) {
                continue;
            }
            if deep == 0 {
                if !TOP.contains(&n.as_str()) {
                    return false;
                }
                if n == "drive_c" {
                    todo.push((p, 1));
                }
                continue;
            }
            // (a link goes itself, and what it leads to isn't in here)
            if is_link(&p) {
                continue;
            }
            if !p.is_dir() {
                let personal = ["docx", "odt", "doc", "xlsx", "xls", "ods", "pdf", "txt", "rtf", "jpg", "jpeg", "png", "mp3", "mp4", "zip", "7z", "rar", "kdbx", "psd"].contains(&ext(&p).as_str());
                if is_photo(&n) || is_program(&p, &n) && !own.files.contains(&p) && !is_about(stem(&n), &called) || personal && !is_paper(stem(&n)) && !is_about(stem(&n), &called) {
                    return false;
                }
                continue;
            }
            if deep == 1 && norm == "windows" || own.is_called(&n) || own.is_ours(&n) || empty(&p) {
                continue;
            }
            if ["microsoft", "temp", "commonfiles", "packagecache", "windowsnt", "internetexplorer", "windowsmediaplayer", "nvidiacorporation", "d3dscache", "crashdumps"].contains(&norm.as_str()) {
                continue;
            }
            let passes = norm.starts_with("programfiles") || norm == "programdata" || norm == "users" || COMMON.contains(&norm.as_str()) || in_users && deep == 2 || holds_mine(&p) || !company.is_empty() && norm == company;
            if !passes {
                return false;
            }
            // (its package's own data has the name of its family)
            todo.push((p, deep + 1));
        }
    }
    true
}

/// Whether a folder on the way to a game's program is the game's own by its name, or the next one is only a part of
/// something (`bin`). What is loose in it says nothing: a company's folder has a readme too.
pub fn is_the_games(d: &Path, last: &Path, own: &Own) -> bool {
    let next = last.strip_prefix(d).ok().and_then(|r| r.components().next()).map(|c| c.as_os_str().to_string_lossy().to_string());
    own.is_called(&name_of(d)) || next.is_none_or(|n| is_part(&n))
}

/// Outside a prefix: the folder called like the game that its program is in a part of (Kites/bin/kites.exe).
pub fn named_around(last: &Path, own: &Own) -> Option<PathBuf> {
    let mut d = last;
    while !own.is_called(&name_of(d)) {
        if !is_part(&name_of(d)) || is_general(&trail(d).1) && !is_part(&name_of(d)) {
            return None;
        }
        d = d.parent()?;
    }
    (!is_general(&trail(d).1) && id(d).is_some()).then(|| d.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_without_its_version() {
        for n in ["Kites", "Kites v1.2 (GOG)", "Kites-1.2-win64", "KITES [v2.1]", "Kites Gold Edition", "The Kites", "Kites_1.0.0.0_x64"] {
            assert_eq!(bare(n), "kites", "{n}");
        }
        for (n, is) in [("Kites 2", "kites2"), ("Kites 2 v1.1", "kites2"), ("1942", "1942"), ("Windows", "windows"), ("凧", "凧")] {
            assert_eq!(bare(n), is);
        }
        let own = Own::new("My own title", Path::new("/d/kites.exe"));
        assert!(own.is_called("Kites (1993)") && !own.is_called("Kites 2") && !own.is_called("Boats"));
        assert!(own.is_ours("KitesEditor") && !own.is_ours("Kites2") && !own.is_ours("Boats"));
        // names that say nothing prove nothing
        assert!(!Own::new("Games", Path::new("/d/game.exe")).is_called("Game") && !Own::new("Stuff", Path::new("/d/run.exe")).is_called("Stuff"));
        let keen = Own::new("Keen", Path::new("/c/KEEN4E.EXE"));
        assert!(keen.is_nearly_called("KEEN4") && !keen.is_nearly_called("KEEN5") && !Own::new("Keen", Path::new("/c/keen.exe")).is_nearly_called("KEEN4"));
    }
}
