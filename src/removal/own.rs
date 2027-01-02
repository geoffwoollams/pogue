//! What is a game's own (`Own::proof`): the files that Pogue put there itself (`noted`), or a folder that is called like the
//! game's program, with everything else in it named to the player. That nothing strange was found is no proof.
use super::noted::Noted;
use super::world::{id, is_general, is_link, is_put_as_a_game, small, trail, Id};
use super::Why;
use crate::{saves, wingames};
use std::collections::BTreeSet;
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

// --------------------------------------------------------------------------------------------------------------- kinds

/// What a file is by its name, for saying what is in a folder.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    Document,
    Picture,
    Program,
    /// A disc's or a cartridge's image: a game.
    Disc,
    /// What people keep beside documents and pictures: films, music, archives, passwords.
    Kept,
    Other,
}

pub fn kind(p: &Path) -> Kind {
    let e = ext(p);
    let is = |of: &[&str]| of.contains(&e.as_str());
    if is(&["doc", "docx", "odt", "rtf", "pdf", "txt", "md", "tex", "epub", "xls", "xlsx", "ods", "csv", "ppt", "pptx", "odp", "pages", "numbers", "eml", "msg", "htm", "html"]) {
        Kind::Document
    } else if is(&["jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "webp", "heic", "svg", "psd", "xcf", "kra", "raw", "cr2", "nef", "arw", "dng"]) {
        Kind::Picture
    } else if is(&["exe", "com", "bat", "cmd", "scr", "msi", "sh", "appimage", "apk", "xex", "xbe", "x86_64", "x86"]) {
        Kind::Program
    } else if is(&["iso", "chd", "cue", "gdi", "cdi", "nrg", "mdf", "mds", "ccd", "rvz", "wbfs", "gcz", "gcm", "cso", "ciso", "pbp", "nes", "sfc", "smc", "z64", "n64", "v64",
        "gb", "gbc", "gba", "nds", "sms", "smd", "m3u"]) {
        Kind::Disc
    } else if is(&["zip", "7z", "rar", "tar", "gz", "xz", "bz2", "tgz", "zst", "mov", "mkv", "mp4", "m4v", "avi", "webm", "3gp", "mp3", "flac", "m4a", "opus", "kdbx", "kdb", "vcf", "ics", "mbox", "pst",
        "indd", "dwg", "blend"]) {
        Kind::Kept
    } else {
        Kind::Other
    }
}

/// Whether a file is of a kind that people have, and few games write.
pub fn is_kept_by_people(p: &Path) -> bool {
    matches!(kind(p), Kind::Document | Kind::Picture | Kind::Disc | Kind::Kept)
}

/// What people keep for themselves and no game brings: office documents, camera photos.
pub fn is_personal(p: &Path) -> bool {
    ["doc", "docx", "odt", "xls", "xlsx", "ods", "ppt", "pptx", "eml", "msg", "kdbx", "kdb", "vcf", "ics", "mbox", "pst"].contains(&ext(p).as_str()) || is_photo(&name_of(p))
}

/// A folder that is somebody's own by its name: a project's history, a launcher's games, a prefix, a Trash.
pub fn is_no_part(name: &str) -> bool {
    [".git", ".hg", ".svn", "steamapps", "drive_c"].contains(&name.to_lowercase().as_str()) || crate::trash::is_named_so(name)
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
    /// Its other prefix, which is no part of its files.
    pub not: BTreeSet<Id>,
    /// For DOS or an old Windows: it keeps its saves beside itself, with names of its own.
    pub old: bool,
    /// A Store package's folder may have its whole name: the name, the version, and whose it is.
    pub package: bool,
}

/// What of a folder goes, by what is known of it.
#[derive(Default, Debug)]
pub struct Proof {
    /// Goes too, though nothing but its place says that it is the game's: the window names it.
    pub also: Vec<PathBuf>,
    /// Files that aren't the game's.
    pub stays: Vec<PathBuf>,
    /// The same with the folders that have nothing else: what is left where it is.
    pub keep: Vec<PathBuf>,
}

impl Own {
    pub fn new(title: &str, program: &Path) -> Own {
        // (a game that is a folder: its name proves nothing about itself)
        let stem = if program.is_dir() { String::new() } else { program.file_stem().unwrap_or_default().to_string_lossy().to_string() };
        let mut names = vec![bare(&stem), saves::norm(&stem)];
        names.retain(|n| !says_nothing(n));
        names.dedup();
        Own { names, title: title.into(), program: program.into(), files: BTreeSet::from([trail(program).1]), ..Default::default() }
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
        self.names.iter().any(|c| {
            let (short, long) = if c.len() < n.len() { (c, &n) } else { (&n, c) };
            short.chars().count() >= 4 && long.strip_prefix(short.as_str()).is_some_and(|r| r.chars().count() <= 3 && !r.contains(|c: char| c.is_ascii_digit()))
        }) && !says_nothing(&n)
    }

    fn is_listed(&self, rel: &Path) -> bool {
        let r = small(rel);
        const PACKAGE: &[&str] = &["appxmanifest.xml", "appxblockmap.xml", "appxsignature.p7x", "[content_types].xml", "microsoft.system.package.metadata", "appxmetadata", "resources.pri"];
        !self.listed.is_empty() && (self.listed.contains(&r) || PACKAGE.contains(&r.split('/').next().unwrap_or_default()))
    }

    /// Whether this file is known to be the game's.
    fn knows(&self, d: &Path, p: &Path) -> bool {
        const BESIDE: &[&str] = &["exe", "com", "dll", "ini", "cfg", "dat", "ico", "pif", "pak", "hlp", "cnt", "pdb", "manifest", "config", "sh", "x86_64", "x86", "sbi"];
        let same = || p.parent() == Some(d) && BESIDE.contains(&ext(p).as_str())
            && p.file_stem().zip(self.program.file_stem()).is_some_and(|(a, b)| a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase());
        !is_link(p) && (self.files.contains(p) || same()) || p.strip_prefix(d).is_ok_and(|r| self.is_listed(r))
    }

    /// What of this folder (`place`) goes with the game, and what is to be said about it; or why nothing does.
    ///
    /// The files that Pogue put there are the game's: the rest stays, but for what the game makes itself. A folder with no list
    /// goes whole if it is called like the program, or lies where only games are put, and the window names what else is in it. In
    /// any other, every file has to be known.
    pub fn proof(&self, d: &Path) -> Result<Proof, Why> {
        let all = walk(d, &self.not).ok_or(Why::Unsure)?;
        let files: Vec<&PathBuf> = all.iter().filter(|x| !x.1).map(|x| &x.0).collect();
        let name = name_of(d);
        let on_c = d.ancestors().any(|a| a.file_name().is_some_and(|n| n == "drive_c"));
        let named = self.is_named(d) || on_c && self.is_nearly_called(&name);
        if let Some(list) = Noted::around(d).filter(|l| if self.program.is_file() { l.has(&trail(&self.program).1) } else { files.iter().any(|f| l.has(f)) }) {
            // (an archive, or an installer, may have brought several games)
            let others = if list.one { Vec::new() } else { self.others(d, files.iter().copied().filter(|f| list.has(f)), !on_c) };
            if !(named || on_c && self.is_called(&name)) && !others.is_empty() {
                return Err(Why::General);
            }
            let mut proof = self.by_list(d, &all, &list);
            proof.also.extend(others);
            proof.also.sort();
            proof.also.dedup();
            return Ok(proof);
        }
        let more: Vec<PathBuf> = files.iter().filter(|p| !self.knows(d, p)).map(|p| p.to_path_buf()).collect();
        let strange = all.iter().skip(1).any(|(p, is_dir)| *is_dir && is_no_part(&name_of(p)));
        if !strange && more.is_empty() {
            return Ok(Proof::default());
        }
        let put = !named && is_put_as_a_game(d);
        if strange || !self.others(d, more.iter(), put).is_empty() {
            return Err(Why::General);
        }
        if !(named || put || is_a_disc(d)) {
            return Err(Why::Unknown);
        }
        Ok(Proof { also: more, ..Default::default() })
    }

    /// The same for a folder that is extra content or an update, as its runner says: it goes whole, but not with a game in it.
    pub fn proof_of_extra(&self, d: &Path) -> Result<Proof, Why> {
        let all = walk(d, &self.not).ok_or(Why::Unsure)?;
        let strange = all.iter().skip(1).any(|(p, is_dir)| *is_dir && is_no_part(&name_of(p)));
        let files: Vec<&PathBuf> = all.iter().filter(|x| !x.1).map(|x| &x.0).collect();
        // (which end like the PSP's games)
        let is_psps = |p: &Path| ["PBOOT.PBP", "PARAM.PBP"].iter().any(|n| name_of(p).eq_ignore_ascii_case(n));
        if strange || files.iter().any(|p| self.files.contains(*p)) || !self.others(d, files.into_iter().filter(|p| !is_psps(p)), false).is_empty() {
            return Err(Why::General);
        }
        Ok(Proof::default())
    }

    /// Whether a folder has its program's name.
    fn is_named(&self, d: &Path) -> bool {
        let name = name_of(d);
        Own::is_one_of(if self.package { name.split('_').next().unwrap_or_default() } else { &name }, &self.names)
    }

    /// Whether a folder is a game's by more than what such are often called: by its program, by its list, or by where it is.
    pub fn is_a_games(&self, d: &Path) -> bool {
        self.is_named(d) || is_put_as_a_game(d) || Noted::of(d).is_some_and(|l| l.has(&trail(&self.program).1))
    }

    /// Those of these files that are another game's: a disc's image that isn't about this one, or a program in a folder that
    /// is neither a usual part of a game nor called like it. `beside`: also one right in the folder.
    fn others<'a>(&self, d: &Path, files: impl Iterator<Item = &'a PathBuf>, beside: bool) -> Vec<PathBuf> {
        const TOOLS: &[&str] = &["config", "settings", "setting", "options", "register", "test", "dos4gw", "cwsdpmi", "setsound", "sound", "server", "crashhandler"];
        let called = self.called();
        let is = |p: &Path| {
            let n = name_of(p);
            let s = stem(&n);
            let about = is_about(s, &called) || is_part(s);
            if self.files.contains(p) {
                return false;
            }
            if kind(p) == Kind::Disc {
                // ("Kites 3" is another game than "Kites")
                return !(is_part(s) || self.is_ours(s) || self.is_a_disc_of(s) && ["disc", "disk", "cd", "dvd", "track", "side"].iter().any(|w| saves::norm(s).contains(w)));
            }
            let folders = p.strip_prefix(d).ok().and_then(Path::parent).unwrap_or(Path::new(""));
            let own = folders.components().all(|c| c.as_os_str().to_str().is_some_and(|c| is_part(c) || c.chars().all(|c| c.is_ascii_digit()) || self.is_ours(c)));
            is_program(p, &n) && (!own || beside && folders.as_os_str().is_empty() && !about && !TOOLS.contains(&saves::norm(s).as_str()))
        };
        files.filter(|p| is(p)).cloned().collect()
    }

    /// In a folder with a list: what is on it goes, and what the game makes itself.
    fn by_list(&self, d: &Path, all: &[(PathBuf, bool)], list: &Noted) -> Proof {
        let mut out = Proof::default();
        let known = |p: &Path| list.has(p) || p.strip_prefix(d).is_ok_and(|r| self.is_listed(r));
        // (an old game's saves are called like its files: SAVEGAM0.CK4 beside GAMEMAPS.CK4)
        let old: BTreeSet<(&Path, String)> = all.iter().filter(|(p, is_dir)| self.old && !is_dir && !ext(p).is_empty() && known(p)).filter_map(|(p, _)| Some((p.parent()?, ext(p)))).collect();
        let mut goes = BTreeSet::new();
        for (p, _) in all.iter().filter(|x| !x.1) {
            // (one that has been written into since, or that the player may have put there while an installer was open)
            if list.has(p) && (!list.is_as_put(p) || list.by_installer && is_kept_by_people(p)) {
                out.also.push(p.clone());
            } else if !known(p) {
                let its = !is_link(p) && self.makes(d, p, list, &|p| p.parent().is_some_and(|d| old.contains(&(d, ext(p)))));
                if its { out.also.push(p.clone()) } else { out.stays.push(p.clone()) }
            }
            if out.stays.last() != Some(p) {
                goes.extend(p.ancestors().skip(1).take_while(|a| a.starts_with(d)).map(Path::to_path_buf));
            }
        }
        // (a folder with nothing of the game's in it stays whole)
        let whole = |p: &PathBuf| p.ancestors().take_while(|a| *a != d && a.starts_with(d) && !goes.contains(*a)).last().unwrap_or(p).to_path_buf();
        out.keep = out.stays.iter().map(whole).collect::<BTreeSet<_>>().into_iter().collect();
        out.keep.extend(all.iter().skip(1).filter(|(p, is_dir)| *is_dir && is_no_part(&name_of(p)) && !list.has(p)).map(|x| x.0.clone()));
        out
    }

    /// Whether a file that wasn't put there with the game is one that games make, in a place where they do.
    fn makes(&self, d: &Path, p: &Path, list: &Noted, like_its: &dyn Fn(&Path) -> bool) -> bool {
        const WRITTEN: &[&str] = &["save", "saves", "saved", "savegame", "savegames", "savedgame", "savedgames", "savedata", "savefiles", "gamesaves", "logs", "log", "cache", "crashes", "crashdumps",
            "config", "settings", "profiles"];
        const SHOTS: &[&str] = &["screenshots", "screenshot", "screens", "shots"];
        const MADE: &[&str] = &["sav", "save", "cfg", "ini", "log", "tmp", "dmp", "mdmp", "cache"];
        if p.strip_prefix(d).is_ok_and(|r| r.components().any(|c| is_no_part(&c.as_os_str().to_string_lossy()))) {
            return false;
        }
        let came = |f: &Path| f == list.folder || list.has(f);
        // (one of these in a folder that came with the game, not in one that somebody put there)
        let within = |of: &[&str]| p.ancestors().skip(1).take_while(|a| *a != d && a.starts_with(d)).any(|a| of.contains(&saves::norm(&name_of(a)).as_str()) && a.parent().is_some_and(came));
        let beside = || p.parent().is_some_and(came);
        match kind(p) {
            Kind::Other => within(WRITTEN) || beside() && (MADE.contains(&ext(p).as_str()) || like_its(p)),
            Kind::Picture => within(SHOTS) && !is_photo(&name_of(p)),
            _ => false,
        }
    }

    /// Whether a folder of saves that is called like the game is only its saves. `sure`: by what its program says, and not only by
    /// a title or a folder's name, which may be anything's: then nothing may be in it that a person would keep there.
    pub fn saves(&self, d: &Path, sure: bool) -> Result<(), Why> {
        let all = walk(d, &BTreeSet::new()).ok_or(Why::Unsure)?;
        let others = all.iter().skip(1).any(|(p, is_dir)| match kind(p) {
            _ if *is_dir => is_no_part(&name_of(p)),
            Kind::Disc => true,
            Kind::Program => is_program(p, &name_of(p)) || !sure,
            Kind::Other => !sure && is_link(p),
            _ => !sure || is_photo(&name_of(p)),
        });
        if others { Err(Why::General) } else { Ok(()) }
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

/// Whether everything in a prefix is Windows' own or the game's: no other program, and nothing of the player's. Then: what is in it
/// that is neither known to be Windows' nor in `mine`, the game's files and saves (their places).
pub fn is_all_its_own(prefix: &Path, own: &Own, company: &str, mine: &[PathBuf]) -> Option<Vec<PathBuf>> {
    const TOP: &[&str] = &["drive_c", "dosdevices", "system.reg", "user.reg", "userdef.reg", ".update-timestamp", "pfx.lock", "version", "tracked_files", "config_info", "winetricks.log", "creation_sync_guard", ".pogue"];
    // (what Windows, Wine and what games bring along put in the places programs use)
    const COMMON: &[&str] = &["microsoft", "microsoftcorporation", "microsoftgames", "windows", "windowsnt", "windowsmediaplayer", "internetexplorer", "commonfiles", "packagecache", "temp", "packages", "programs", "public",
        "default", "allusers", "application data", "applicationdata", "localsettings", "startmenu", "templates", "recent", "sendto", "nethood", "printhood", "cookies", "favorites", "links", "searches", "contacts",
        "desktop", "downloads", "documents", "mydocuments", "mygames", "savedgames", "music", "mymusic", "pictures", "mypictures", "videos", "myvideos", "local", "locallow", "roaming", "appdata", "history",
        "temporaryinternetfiles", "inetcache", "d3dscache", "crashdumps", "nvidia", "nvidiacorporation", "ageiatechnologies", "physx", "openal", "amd", "intel", "msbuild", "referenceassemblies", "dotnet", "wine", "mono",
        "gecko", "directx", "windowsapps", "uwp", "uninstallinformation", "gameexplorer", "windowspowershell", "3dobjects", "comms", "publishers", "virtualstore", "regid199106commicrosoft"];
    /// Where a user's own files are.
    const PERSONAL: &[&str] = &["documents", "mydocuments", "desktop", "downloads", "music", "mymusic", "pictures", "mypictures", "videos", "myvideos"];
    /// Whose folder it is that something is in.
    #[derive(Clone, Copy, PartialEq)]
    enum In {
        Windows,
        /// Written by Windows and installers, and by programs that have their files elsewhere.
        System,
        /// Called like the game: it may have any folder in it.
        Its,
        /// C:\Windows, which nobody could name the files of.
        Itself,
    }
    let called = own.called();
    let company = saves::norm(company);
    let is_mine = |p: &Path| mine.iter().any(|m| p.starts_with(m));
    let holds_mine = |p: &Path| mine.iter().any(|m| m.starts_with(p));
    // (nothing but empty folders)
    let empty = |d: &Path| walk(d, &BTreeSet::new()).is_some_and(|a| a.iter().all(|x| x.1));
    let mut also = Vec::new();
    let mut todo = vec![(prefix.to_path_buf(), 0, In::Windows)];
    while let Some((d, deep, whose)) = todo.pop() {
        let place = d.strip_prefix(prefix.join("drive_c")).map(small).unwrap_or_default();
        let in_users = place == "users" || place.starts_with("users/");
        let personal = deep == 1 || in_users && place.split('/').nth(2).is_some_and(|n| PERSONAL.contains(&saves::norm(n).as_str()));
        for e in std::fs::read_dir(&d).ok()? {
            let p = e.ok()?.path();
            let (n, norm) = (name_of(&p), saves::norm(&name_of(&p)));
            if is_mine(&p) {
                continue;
            }
            if deep == 0 {
                if !TOP.contains(&n.as_str()) {
                    return None;
                }
                if n == "drive_c" {
                    todo.push((p, 1, whose));
                }
                continue;
            }
            // (a link goes itself, and what it leads to isn't in here)
            if is_link(&p) {
                continue;
            }
            if !p.is_dir() {
                let (kind, about) = (kind(&p), is_about(stem(&n), &called));
                // (an installer's way to the game, and how a folder is shown)
                let shown = ["lnk", "url"].contains(&ext(&p).as_str()) || n.eq_ignore_ascii_case("desktop.ini");
                let system = matches!(whose, In::System | In::Itself);
                let bad = match kind {
                    _ if own.files.contains(&p) || shown => false,
                    _ if personal || is_photo(&n) => true,
                    Kind::Kept | Kind::Disc => true,
                    Kind::Document => !system || !["txt", "htm", "html", "rtf"].contains(&ext(&p).as_str()),
                    Kind::Picture => !system,
                    Kind::Program => !system && is_program(&p, &n) && !about,
                    Kind::Other => false,
                };
                if bad {
                    return None;
                }
                // (Wine's own programs)
                let of_wine = whose == In::Itself || whose == In::System && p.strip_prefix(prefix).is_ok_and(is_wines);
                if !shown && !own.files.contains(&p) && !of_wine {
                    also.push(p);
                }
                continue;
            }
            if is_no_part(&n) {
                return None;
            }
            if empty(&p) {
                continue;
            }
            const SYSTEM: &[&str] = &["microsoft", "temp", "commonfiles", "packagecache", "windowsnt", "internetexplorer", "windowsmediaplayer", "nvidiacorporation", "d3dscache", "crashdumps"];
            let next = match whose {
                _ if deep == 1 && norm == "windows" => In::Itself,
                In::Windows if SYSTEM.contains(&norm.as_str()) => In::System,
                In::Windows if own.is_called(&n) || own.is_ours(&n) => In::Its,
                w => w,
            };
            let passes = next != In::Windows || norm.starts_with("programfiles") || norm == "programdata" || norm == "users" || COMMON.contains(&norm.as_str()) || in_users && deep == 2 || holds_mine(&p)
                || !company.is_empty() && norm == company;
            if !passes {
                return None;
            }
            todo.push((p, deep + 1, next));
        }
    }
    Some(also)
}

/// Whether something in a prefix, by its place there, is what Wine makes itself: its registry and drives, and its programs in the
/// folders that it has for them.
pub fn is_wines(rel: &Path) -> bool {
    const WINDOWS: &[&str] = &["system32", "syswow64", "system", "fonts", "inf", "winsxs", "assembly", "help", "globalization", "resources", "microsoft.net", "mono", "gecko", "installer", "twain_32",
        "twain_64", "tasks", "logs"];
    const PROGRAMS: &[&str] = &["internet explorer", "windows media player", "windows nt"];
    let r = small(rel);
    let parts: Vec<&str> = r.split('/').collect();
    let its = matches!(kind(rel), Kind::Program | Kind::Other);
    match parts.as_slice() {
        ["system.reg" | "user.reg" | "userdef.reg" | ".update-timestamp"] | ["dosdevices", ..] => true,
        ["drive_c", "windows", n] => ["exe", "dll", "ini"].contains(&ext(Path::new(n)).as_str()),
        ["drive_c", "windows", d, ..] => WINDOWS.contains(d) && its,
        ["drive_c", p, "common files", "system" | "microsoft shared", _, ..] => p.starts_with("program files") && its,
        ["drive_c", p, d, _, ..] => p.starts_with("program files") && PROGRAMS.contains(d) && its,
        _ => false,
    }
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
