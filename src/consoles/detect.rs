//! Which console a file or a folder has games for, told by what is in it and never by its name: an .iso can be either
//! Xbox's, any PlayStation's, another console's or a PC's, and so can a .chd. Only a few small parts are read, and nothing
//! in them is trusted: they may be cut short, damaged or made to do harm.
//!
//! Another console is a line in `file`, its images' extensions in `IMAGES`, and `BY_PROGRAM` when its games come as folders.
//! Cartridges and the like, one file each, are told by system.rs.
//!
//! What a console needs of the player's is told here too: a PlayStation 2's BIOS, and a PlayStation 3's software.
use super::system::{self, System};
use super::Console;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// What was found.
#[derive(Clone, PartialEq, Debug)]
pub enum Seen {
    /// Games for these consoles (a folder can have some for several).
    Games(Vec<Console>),
    /// A console's disc, with its list of files cut off or damaged.
    Damaged,
    /// A console's disc without a game.
    Empty,
    /// No game, but the BIOS of a PlayStation 2 (or a folder with one).
    Bios,
    /// The PlayStation 3's own software (PS3UPDAT.PUP).
    Firmware,
    /// Nothing of a console's.
    Other,
}

/// A game's program, by its name in the folder or on the disc and how it starts. A disc with both is the newer
/// console's, whose games may have older ones' programs among their files.
const BY_PROGRAM: [(&str, &[u8], Console); 2] = [("default.xex", b"XEX", Console::Xbox360), ("default.xbe", b"XBEH", Console::Xbox)];

/// In a folder, only files with one of these names are opened as disc images.
const IMAGES: [&str; 16] = ["iso", "xiso", "cci", "chd", "cue", "bin", "img", "mds", "mdf", "m3u", "pbp", "cso", "zso", "pkg", "edat", "xbx"];
/// How deep, and at how many files and folders, a folder is looked through.
pub const DEEPEST: u32 = 12;
pub const MOST_FILES: u32 = 50_000;
/// Below this many folders, how many are looked at has a limit of its own: something very deep keeps no game from being found
/// that isn't.
const DEEP: u32 = 8;
const MOST_DEEP: u32 = 10_000;

/// How many more files and folders are looked at: those that aren't deep, and those that are.
pub struct Left([u32; 2]);

impl Left {
    pub fn all() -> Left {
        Left([MOST_FILES, MOST_DEEP])
    }
    /// One more in a folder with `depth` more below it, unless that was all.
    pub fn take(&mut self, depth: u32) -> bool {
        let left = &mut self.0[usize::from(DEEPEST - depth > DEEP)];
        let some = *left > 0;
        *left = left.saturating_sub(1);
        some
    }
}
/// How many files of a folder are looked at for a BIOS, and how large one is.
const MOST_BIOS: u32 = 200;
const BIOS_SIZE: std::ops::RangeInclusive<u64> = 1 << 20..=16 << 20;
/// The largest .cue or .m3u that is read: they have a line or a few for each track or disc.
const MOST_TEXT: u64 = 1 << 20;

pub fn look(p: &Path) -> Seen {
    if !p.is_dir() {
        return match file(p) {
            Seen::Other if is_bios(p) => Seen::Bios,
            seen => seen,
        };
    }
    // (a package's own data, in a folder beside it, isn't a game)
    let mut found = Vec::new();
    if !is_package_data(p) {
        folder(p, DEEPEST, &mut Left::all(), &mut found);
    }
    if !found.is_empty() {
        Seen::Games(found)
    } else if bios_in(p, 3, &mut MOST_BIOS.clone()) {
        Seen::Bios
    } else {
        Seen::Other
    }
}

fn file(p: &Path) -> Seen {
    // (a pipe or a device would never end)
    if !p.is_file() {
        return Seen::Other;
    }
    // files that only name others
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ext == "gdi" {
        return gdi_tracks(p).iter().any(|t| File::open(t).is_ok_and(|mut f| is_dreamcast(&mut f, &[(0, 2352, 16), (0, 2048, 0)])))
            .then(|| Seen::Games(vec![Console::Dreamcast])).unwrap_or(Seen::Other);
    }
    if ["cue", "mds", "m3u"].contains(&ext.as_str()) {
        if p.metadata().map_or(true, |m| m.len() > MOST_TEXT) {
            return Seen::Other;
        }
        if ext == "m3u" {
            // (its first disc, beside it or below it)
            let text = std::fs::read(p).unwrap_or_default();
            let first = String::from_utf8_lossy(&text).lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).map(|l| p.with_file_name(l));
            return first.filter(|f| f.extension().is_none_or(|e| !e.eq_ignore_ascii_case("m3u"))).map_or(Seen::Other, |f| file(&f));
        }
        // (its game is in the last of its tracks, on the part ordinary drives can't read)
        if ext == "cue" && cue_files(p).iter().any(|t| File::open(t).is_ok_and(|mut f| is_dreamcast(&mut f, &LAYOUTS))) {
            return Seen::Games(vec![Console::Dreamcast]);
        }
        let Ok(t) = crate::disc::track(p) else { return Seen::Other };
        return File::open(&t.file).map_or(Seen::Other, |mut f| playstation_disc(&mut f, &[(t.start, t.stride, t.offset)]));
    }
    if let Some(c) = program(p) {
        return Seen::Games(vec![c]);
    }
    if let Some(c) = content_of(p) {
        return Seen::Games(vec![c]);
    }
    let Ok(mut f) = File::open(p) else { return Seen::Other };
    let size = f.metadata().map_or(0, |m| m.len());
    let mut start = [0u8; 124];
    let got = f.by_ref().take(start.len() as u64).read(&mut start).unwrap_or(0);
    match &start {
        // a package of the Xbox 360's own, signed by a console, by Xbox Live or by Microsoft (they have no extension)
        s if [&b"CON "[..], b"LIVE", b"PIRS"].contains(&&s[..4]) && (p.extension().is_none() || is_extra(&mut f)) => Seen::Games(vec![Console::Xbox360]),
        // a compressed image only the original Xbox has: its header's size, the size of its sectors and its version
        s if s.starts_with(b"CCIM") && u32_at(s, 4) == Some(32) && u32_at(s, 24) == Some(2048) && s[28] == 1 => Seen::Games(vec![Console::Xbox]),
        // (the library that unpacks these gives up on some damaged ones with a panic)
        s if got == s.len() && s.starts_with(b"MComprHD") => {
            std::panic::catch_unwind(|| Chd::open(f, s).map(|mut c| if c.is_gd_rom() { Seen::Games(vec![Console::Dreamcast]) } else { any_disc(&mut c) }))
                .ok().flatten().unwrap_or(Seen::Other)
        }
        // (Nintendo's discs have another kind of file with this start)
        s if s.starts_with(b"CISO") && u32_at(s, 4).is_some_and(|n| n >= 0x8000) => by_system(system::tell(&mut f, size)),
        // compressed images of the PlayStation 2's, and of a handheld's
        s if s.starts_with(b"CISO") || s.starts_with(b"ZISO") => Packed::open(f, s).map_or(Seen::Other, |mut c| any_disc(&mut c)),
        // a PlayStation game as Sony's shop sold it for its handheld, or one of the handheld's own
        s if s.starts_with(b"\0PBP") => {
            let mut disc = [0u8; 12];
            let there = u32_at(s, 36).is_some_and(|at| Disc::read(&mut f, at.into(), &mut disc).is_some());
            if there && [b"PSISOIMG0000", b"PSTITLEIMG00"].contains(&&disc) { Seen::Games(vec![Console::Psx]) } else { Seen::Games(vec![Console::Psp]) }
        }
        // a package for the PlayStation 3 (its other kind is for handhelds)
        s if s.starts_with(b"\x7fPKG") && s[6..8] == [0, 1] => Seen::Games(vec![Console::Ps3]),
        s if s.starts_with(b"SCEUF\0\0\0") => Seen::Firmware,
        // a program for the PlayStation's handheld, as the shop packed it
        s if s.starts_with(b"~PSP") => Seen::Games(vec![Console::Psp]),
        s if s.starts_with(b"PK\x03\x04") => by_system(zipped(&f)),
        _ if system::is_cdi(&mut f, size) => Seen::Games(vec![Console::Dreamcast]),
        _ => match system::tell(&mut f, size) {
            None => any_disc(&mut f),
            it => by_system(it),
        },
    }
}

fn by_system(s: Option<System>) -> Seen {
    s.map_or(Seen::Other, |s| Seen::Games(vec![s.console()]))
}

/// The largest cartridge there was has 64 MB, and the marks are within its first 5.
const MOST_ZIPPED: u64 = 5 << 20;

impl Disc for (Vec<u8>, u64) {
    fn read(&mut self, at: u64, buf: &mut [u8]) -> Option<()> {
        let at = usize::try_from(at).ok()?;
        buf.copy_from_slice(self.0.get(at..at.checked_add(buf.len())?)?);
        Some(())
    }
}

/// A cartridge's file in a .zip of its own: there may be a text beside it, and nothing else.
fn zipped(f: &File) -> Option<System> {
    let mut z = zip::ZipArchive::new(f).ok().filter(|z| z.len() <= 8)?;
    let mut found = None;
    for i in 0..z.len() {
        let e = z.by_index(i).ok()?;
        let ext = Path::new(&*e.name().ok()?).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ["txt", "nfo", "diz", "htm", "html"].contains(&ext.as_str()) || e.is_dir() {
            continue;
        }
        if found.is_some() || !(system::FILES.contains(&ext.as_str()) || ext == "bin") || ext == "zip" {
            return None;
        }
        let size = e.size();
        let mut start = Vec::new();
        e.take(MOST_ZIPPED).read_to_end(&mut start).ok()?;
        // (discs and films aren't played out of a .zip)
        found = Some(system::tell(&mut (start, size), size).filter(|s| matches!(s.console(), Console::Cartridge | Console::Nds))?);
    }
    found
}

fn is_dreamcast(d: &mut dyn Disc, layouts: &[(u64, u64, u64)]) -> bool {
    layouts.iter().any(|(start, _, skip)| {
        let mut b = [0u8; 15];
        d.read(start + skip, &mut b).is_some() && &b == system::DREAMCAST
    })
}

/// The files a .gdi names that are there.
fn gdi_tracks(p: &Path) -> Vec<PathBuf> {
    let small = p.metadata().is_ok_and(|m| m.is_file() && m.len() <= MOST_TEXT);
    let text = small.then(|| std::fs::read(p).ok()).flatten().unwrap_or_default();
    system::gdi_files(&String::from_utf8_lossy(&text)).iter().filter_map(|n| crate::disc::find_in(p.parent()?, n)).collect()
}

fn any_disc(d: &mut dyn Disc) -> Seen {
    match xbox_disc(d) {
        Seen::Other => playstation_disc(d, &LAYOUTS),
        seen => seen,
    }
}

/// A single game: a file, or a PlayStation 3 game's folder. Unlike `look`, nothing is searched for in other folders.
pub fn one(p: &Path) -> Seen {
    if p.is_dir() {
        return if is_ps3_folder(p) { Seen::Games(vec![Console::Ps3]) } else { Seen::Other };
    }
    match file(p) {
        Seen::Other if is_bios(p) => Seen::Bios,
        seen => seen,
    }
}

/// Whether a file with this name can be a game of a console's, as far as its name says.
pub fn worth_opening(name: &str) -> bool {
    Path::new(name).extension().is_none_or(|e| IMAGES.iter().chain(&system::FILES).any(|i| e.eq_ignore_ascii_case(i))) || is_package_name(name)
}

/// What a disc or a cartridge that is a file says it was made for, if it says.
pub fn system_of(file: &Path) -> Option<system::System> {
    let mut f = file.is_file().then(|| File::open(file).ok()).flatten()?;
    let size = f.metadata().map_or(0, |m| m.len());
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| system::tell(&mut f, size))).ok().flatten()
}

/// Whether a file is called what the Xbox 360 calls its packages: updates (TU_1AB2345_0000004000000.0000000000081), and the
/// others by a long number. Many have a dot in them that starts no extension.
pub fn is_package_name(name: &str) -> bool {
    let name = Path::new(name).file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
    let numbers = |s: &str, least: usize| s.len() >= least && s.chars().all(|c| c.is_ascii_alphanumeric()) && s.chars().filter(|c| c.is_ascii_digit()).count() * 2 >= s.len();
    let update = name.strip_prefix("tu").is_some_and(|r| r.starts_with(|c: char| c == '_' || c.is_ascii_digit()));
    update && (ext.is_empty() || numbers(ext, 8)) || ext.is_empty() && stem.len() >= 20 && stem.chars().all(|c| c.is_ascii_hexdigit())
}

/// The names of the programs that make a folder a game's.
pub fn is_program_name(name: &str) -> bool {
    BY_PROGRAM.iter().any(|b| name.eq_ignore_ascii_case(b.0))
}

/// The files that belong to this one (a CD's tracks to its .cue, a set's discs to its .m3u), and whether it names some
/// that aren't here.
pub fn parts(p: &Path) -> (Vec<PathBuf>, bool) {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let text = || {
        let small = p.metadata().is_ok_and(|m| m.is_file() && m.len() <= MOST_TEXT);
        String::from_utf8_lossy(&small.then(|| std::fs::read(p).ok()).flatten().unwrap_or_default()).to_string()
    };
    match ext.as_str() {
        "cue" => {
            let mut named: Vec<String> = text().lines().filter_map(crate::disc::cue_file).collect();
            named.dedup();
            let found = cue_files(p);
            let missing = found.len() < named.len();
            (found, missing)
        }
        "m3u" => {
            let (mut found, mut missing) = (Vec::new(), false);
            for l in text().lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
                // (only beside it or below it, and never another list)
                let f = p.with_file_name("").join(l);
                let inside = Path::new(l).components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir));
                if !inside || f.extension().is_some_and(|e| e.eq_ignore_ascii_case("m3u")) {
                    continue;
                }
                if !f.is_file() {
                    missing = true;
                    continue;
                }
                let (more, without) = parts(&f);
                missing |= without;
                found.push(f);
                found.extend(more);
            }
            (found, missing)
        }
        "gdi" => {
            let named = system::gdi_files(&text()).len();
            let found = gdi_tracks(p);
            let missing = found.len() < named;
            (found, missing)
        }
        "mds" | "ccd" => match crate::disc::track(p) {
            Ok(t) => (vec![t.file], false),
            Err(_) => (Vec::new(), true),
        },
        _ => (Vec::new(), false),
    }
}

/// The files a .cue names that are there: a CD's data and its music.
pub fn cue_files(cue: &Path) -> Vec<PathBuf> {
    if !cue.metadata().is_ok_and(|m| m.is_file() && m.len() <= MOST_TEXT) {
        return Vec::new();
    }
    let text = std::fs::read(cue).unwrap_or_default();
    let mut all: Vec<PathBuf> = String::from_utf8_lossy(&text).lines().filter_map(crate::disc::cue_file)
        .filter_map(|name| crate::disc::find_in(cue.parent()?, &name)).collect();
    all.dedup();
    all
}

/// The folder of a PlayStation 3 game: a disc's, or an installed game's.
fn is_ps3_folder(p: &Path) -> bool {
    let sfo = |p: PathBuf| {
        let mut start = [0u8; 4];
        p.is_file() && File::open(p).and_then(|mut f| f.read_exact(&mut start)).is_ok() && &start == b"\0PSF"
    };
    sfo(p.join("PS3_GAME/PARAM.SFO")) || p.join("PS3_DISC.SFB").is_file() || (sfo(p.join("PARAM.SFO")) && p.join("USRDIR/EBOOT.BIN").is_file())
}

/// The main file of a PlayStation 2's BIOS, by the list of its parts that is near its start. (Whether it is whole, and
/// which one, ps2-pogue says.)
fn is_bios(p: &Path) -> bool {
    if !p.metadata().is_ok_and(|m| m.is_file() && BIOS_SIZE.contains(&m.len())) {
        return false;
    }
    let mut start = Vec::new();
    let read = File::open(p).and_then(|f| f.take(256 << 10).read_to_end(&mut start));
    read.is_ok() && start.chunks_exact(16).enumerate().any(|(n, c)| {
        let named = |i: usize, name: &[u8]| start.get((n + i) * 16..).is_some_and(|s| s.starts_with(name));
        c.starts_with(b"RESET\0\0\0\0\0") && named(1, b"ROMDIR\0") && named(3, b"ROMVER\0")
    })
}

fn bios_in(dir: &Path, depth: u32, left: &mut u32) -> bool {
    let mut folders = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if *left == 0 {
            return false;
        }
        *left -= 1;
        match e.file_type() {
            Ok(t) if t.is_dir() => folders.push(e.path()),
            Ok(_) if is_bios(&e.path()) => return true,
            _ => {}
        }
    }
    depth > 0 && folders.iter().any(|f| bios_in(f, depth - 1, left))
}

/// A game's program itself, in its folder.
fn program(p: &Path) -> Option<Console> {
    let name = p.file_name()?.to_string_lossy().to_lowercase();
    let (_, magic, console) = BY_PROGRAM.iter().find(|b| b.0 == name)?;
    let mut start = vec![0u8; magic.len()];
    File::open(p).and_then(|mut f| f.read_exact(&mut start)).ok()?;
    (start == *magic).then_some(*console)
}

fn is_package_data(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("data"))
}

fn folder(dir: &Path, depth: u32, left: &mut Left, found: &mut Vec<Console>) {
    if is_ps3_folder(dir) {
        add(found, Console::Ps3);
        return;
    }
    let (mut folders, mut files): (Vec<PathBuf>, Vec<PathBuf>) = Default::default();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if !left.take(depth) {
            break;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => folders.push(e.path()),
            Ok(_) => files.push(e.path()),
            _ => {}
        }
    }
    // a game's own folder: the rest in it is its files
    let own: Vec<Console> = files.iter().filter(|p| p.is_file()).filter_map(|p| program(p)).collect();
    if let Some((.., c)) = BY_PROGRAM.iter().find(|b| own.contains(&b.2)) {
        add(found, *c);
        return;
    }
    // (a CD's music, and its data, are looked at with the .cue that names them)
    let list = |p: &PathBuf| p.extension().is_some_and(|e| ["cue", "gdi"].iter().any(|l| e.eq_ignore_ascii_case(l)));
    let parts: std::collections::HashSet<PathBuf> = files.iter().filter(|p| list(p) && matches!(file(p), Seen::Games(_))).flat_map(|p| parts(p).0).collect();
    for p in files.iter().filter(|p| worth_opening(&p.to_string_lossy())).filter(|p| !parts.contains(p.as_path())) {
        if found.len() == Console::ALL.len() {
            return;
        }
        if let Seen::Games(all) = file(p) {
            all.into_iter().for_each(|c| add(found, c));
        }
    }
    for f in folders.iter().filter(|f| depth > 0 && !is_package_data(f)) {
        if found.len() == Console::ALL.len() || left.0[0] == 0 {
            return;
        }
        folder(f, depth - 1, left, found);
    }
}

fn add(found: &mut Vec<Console>, c: Console) {
    if !found.contains(&c) {
        found.push(c);
    }
}

// ------------------------------------------------------------------------------------------------- what is on a disc

/// Whether a package of the Xbox 360's is extra content or an update, by the type in its header: an update's name can have
/// a dot in it.
fn is_extra(f: &mut File) -> bool {
    let mut kind = [0u8; 4];
    f.seek(SeekFrom::Start(0x344)).and_then(|_| f.read_exact(&mut kind)).is_ok() && [2, 0xB0000].contains(&u32::from_be_bytes(kind))
}

/// Whether this is extra content or an update for a console's games, or a folder with some. (A folder of the Xbox 360's has
/// only packages.)
pub fn has_extras(c: Console, p: &Path) -> bool {
    if c != Console::Xbox360 {
        return if p.is_dir() { crate::bundle::files_in(p).iter().any(|(f, _)| content_of(f) == Some(c)) } else { content_of(p) == Some(c) };
    }
    p.is_dir() || File::open(p).is_ok_and(|mut f| is_extra(&mut f))
}

/// The console for whose games this file is extra content or an update, or the part of a folder with some that says so: the
/// original Xbox's, the PlayStation handheld's and the Wii's. (The Xbox 360's have no name to go by.)
pub fn content_of(p: &Path) -> Option<Console> {
    let name = p.file_name()?.to_string_lossy().to_lowercase();
    let starts = |at: u64, magic: &[u8]| {
        let mut b = vec![0u8; magic.len()];
        p.is_file() && File::open(p).ok().and_then(|mut f| Disc::read(&mut f, at, &mut b)).is_some() && b == magic
    };
    match name.rsplit_once('.')?.1 {
        "xbx" => (name == ABOUT_CONTENT && starts(0x14, b"XCSF")).then_some(Console::Xbox),
        // (an update has the name of a game's program)
        "xbe" => (name == "default.xbe" && p.parent().and_then(|d| d.file_name()).is_some_and(|d| d.eq_ignore_ascii_case("$u")) && starts(0, b"XBEH")).then_some(Console::Xbox),
        "pbp" => (["pboot.pbp", "param.pbp"].contains(&name.as_str()) && starts(0, b"\0PBP")).then_some(Console::Psp),
        "edat" => starts(0, b"\0PSPEDAT").then_some(Console::Psp),
        "pkg" => is_psp_package(p).then_some(Console::Psp),
        "wad" => (wad_kind(p) == Some(0x10005)).then_some(Console::Nintendo),
        _ => None,
    }
}

/// What describes extra content of the original Xbox's, in its folder.
const ABOUT_CONTENT: &str = "contentmeta.xbx";

/// Whether a file with this name says what the whole folder is that it is in.
pub fn is_of_folder(name: &str) -> bool {
    [ABOUT_CONTENT, "pboot.pbp", "param.pbp"].iter().any(|n| name.eq_ignore_ascii_case(n))
}

/// A package for the PlayStation's handheld: there are others with this start, for other consoles.
fn is_psp_package(p: &Path) -> bool {
    let look = || {
        let mut f = File::open(p).ok().filter(|_| p.is_file())?;
        let mut head = [0u8; 0xE8];
        Disc::read(&mut f, 0, &mut head)?;
        let be = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        if !head.starts_with(b"\x7fPKG") || head[6..8] != [0, 2] || head[0xE7] & 7 != 1 {
            return None;
        }
        // (a list of what is said about it: a number, a size and that many bytes)
        let mut at = u64::from(be(&head[8..]));
        for _ in 0..be(&head[12..]).min(64) {
            let mut one = [0u8; 12];
            Disc::read(&mut f, at, &mut one)?;
            if be(&one) == 2 {
                return Some(be(&one[8..]) == 7);
            }
            at += 8 + u64::from(be(&one[4..]));
        }
        None
    };
    look() == Some(true)
}

/// What kind of thing a Wii's .wad is: the first half of its title's number.
fn wad_kind(p: &Path) -> Option<u32> {
    let mut f = File::open(p).ok().filter(|_| p.is_file())?;
    let mut head = [0u8; 32];
    Disc::read(&mut f, 0, &mut head)?;
    let be = |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    if be(0) != 32 || !(head[4..].starts_with(b"Is") || head[4..].starts_with(b"ib")) {
        return None;
    }
    let before: u64 = [8, 12, 16].iter().map(|at| u64::from(be(*at)).next_multiple_of(64)).sum();
    let mut kind = [0u8; 4];
    Disc::read(&mut f, 64 + before + 0x18C, &mut kind)?;
    Some(u32::from_be_bytes(kind))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// A disc image's bytes, however they are stored.
pub(super) trait Disc {
    fn read(&mut self, at: u64, buf: &mut [u8]) -> Option<()>;
}

impl Disc for File {
    fn read(&mut self, at: u64, buf: &mut [u8]) -> Option<()> {
        self.seek(SeekFrom::Start(at)).ok()?;
        self.read_exact(buf).ok()
    }
}

const SECTOR: u64 = 2048;
/// The largest list of files in a disc's top folder that is read: a disc's has a few dozen.
const MOST_NAMES: u32 = 1 << 20;

/// A disc of either Xbox: they have the same file system, and differ in the program they start.
fn xbox_disc(d: &mut dyn Disc) -> Seen {
    const MAGIC: &[u8; 20] = b"MICROSOFT*XBOX*MEDIA";
    // where the game's part starts: at once when it is all there is, else after the part for DVD players, whose size
    // differs between the original Xbox's discs and the Xbox 360's three kinds (and two places tools put it)
    for start in [0u64, 0x18300000, 0xFD90000, 0x2080000, 0x20600, 0xFB20] {
        let mut head = [0u8; 28];
        if d.read(start + 32 * SECTOR, &mut head).is_none() || &head[..20] != MAGIC {
            continue;
        }
        let (Some(sector), Some(size)) = (u32_at(&head, 20), u32_at(&head, 24)) else { continue };
        if size == 0 {
            return Seen::Empty;
        }
        if size > MOST_NAMES {
            return Seen::Damaged;
        }
        let mut list = vec![0u8; size as usize];
        if d.read(start + u64::from(sector) * SECTOR, &mut list).is_none() {
            return Seen::Damaged;
        }
        let names = names(&list);
        return match BY_PROGRAM.iter().find(|b| names.iter().any(|n| n.eq_ignore_ascii_case(b.0.as_bytes()))) {
            Some((.., c)) => Seen::Games(vec![*c]),
            None if names.is_empty() => Seen::Damaged,
            None => Seen::Empty,
        };
    }
    Seen::Other
}

/// The names in a folder's list on the disc: a tree, whose entries say where the next ones are.
fn names(list: &[u8]) -> Vec<&[u8]> {
    let mut found = Vec::new();
    let mut todo = vec![0usize];
    let mut seen = std::collections::HashSet::new();
    while let Some(at) = todo.pop() {
        // (an entry can point back at one before it)
        if !seen.insert(at) {
            continue;
        }
        let Some(e) = list.get(at..at + 14) else { continue };
        let Some(name) = list.get(at + 14..at + 14 + usize::from(e[13])) else { continue };
        // (what fills up a sector)
        if e[..4] == [0xFF; 4] || name.is_empty() {
            continue;
        }
        found.push(name);
        todo.extend([[e[0], e[1]], [e[2], e[3]]].map(|n| usize::from(u16::from_le_bytes(n)) * 4).into_iter().filter(|n| *n > 0));
    }
    found
}

/// How a disc's sectors can be stored: the size of each, and where its 2048 bytes of data start in it. Plain ones, a CD's
/// whole ones in their two kinds, and those with what a CD keeps beside each sector (as every .chd of a CD has).
const LAYOUTS: [(u64, u64, u64); 7] = [(0, 2048, 0), (0, 2352, 24), (0, 2352, 16), (0, 2448, 24), (0, 2448, 16), (0, 2448, 0), (0, 2336, 8)];

/// A disc of any PlayStation. All three have a PC's file system (ISO 9660): the first one's and the second's say in
/// SYSTEM.CNF what they start, `BOOT` or `BOOT2`, and the third's have a folder for the game.
fn playstation_disc(d: &mut dyn Disc, layouts: &[(u64, u64, u64)]) -> Seen {
    for (start, stride, skip) in layouts {
        let mut read = |first: u32, size: u32| -> Option<Vec<u8>> {
            let mut out = Vec::new();
            for n in 0..u64::from(size.div_ceil(SECTOR as u32)) {
                let mut one = [0u8; SECTOR as usize];
                d.read(start + (u64::from(first) + n) * stride + skip, &mut one)?;
                out.extend(one);
            }
            out.truncate(size as usize);
            Some(out)
        };
        let Some(about) = read(16, SECTOR as u32).filter(|a| a.starts_with(b"\x01CD001")) else { continue };
        // (a PC's disc, damaged or not, is somebody else's)
        let marked = about[8..].starts_with(b"PLAYSTATION");
        let or_other = |s: Seen| if marked { s } else { Seen::Other };
        let (Some(folder), Some(size)) = (u32_at(&about, 158), u32_at(&about, 166)) else { return Seen::Other };
        let Some(list) = Some(size).filter(|s| (1..=MOST_NAMES).contains(s)).and_then(|s| read(folder, s)) else { return or_other(Seen::Damaged) };
        let files = iso_names(&list);
        let find = |name: &str| files.iter().find(|f| f.0.eq_ignore_ascii_case(name));
        if find("PS3_GAME").is_some() || find("PS3_DISC.SFB").is_some() {
            return Seen::Games(vec![Console::Ps3]);
        }
        if find("PSP_GAME").is_some() {
            return Seen::Games(vec![Console::Psp]);
        }
        if let Some((_, at, size)) = find("SYSTEM.CNF") {
            let Some(text) = read(*at, (*size).min(SECTOR as u32)) else { return or_other(Seen::Damaged) };
            let text = String::from_utf8_lossy(&text).to_uppercase();
            let starts = |what: &str| text.lines().filter_map(|l| l.split_once('=')).any(|(k, v)| k.trim() == what && v.contains("CDROM"));
            if starts("BOOT2") {
                return Seen::Games(vec![Console::Ps2]);
            }
            if starts("BOOT") {
                return Seen::Games(vec![Console::Psx]);
            }
        }
        if marked && find("PSX.EXE").is_some() {
            return Seen::Games(vec![Console::Psx]);
        }
        return or_other(if files.is_empty() { Seen::Damaged } else { Seen::Empty });
    }
    Seen::Other
}

/// The files and folders in a folder's list on such a disc: the name (without its version), where it is and its size.
fn iso_names(list: &[u8]) -> Vec<(String, u32, u32)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < list.len() {
        let len = usize::from(list[at]);
        // (the rest of a sector is left empty when the next one doesn't fit in it)
        if len == 0 {
            at = (at / SECTOR as usize + 1) * SECTOR as usize;
            continue;
        }
        let Some(e) = list.get(at..at + len).filter(|e| e.len() > 33) else { break };
        at += len;
        let Some(name) = e.get(33..33 + usize::from(e[32])).filter(|n| n.len() > 1) else { continue };
        let name = String::from_utf8_lossy(name);
        if let (Some(first), Some(size)) = (u32_at(e, 2), u32_at(e, 10)) {
            found.push((name.split(';').next().unwrap_or("").to_string(), first, size));
        }
    }
    found
}

/// The most parts a compressed image is cut into: 32 GB in the 4 KB chdman makes them for a DVD.
const MOST_PARTS: u64 = 8 << 20;

/// A disc image compressed by MAME's chdman.
struct Chd {
    chd: chd::Chd<File>,
    hunk: u64,
    /// The part read last.
    last: Option<(u64, Vec<u8>)>,
}

impl Chd {
    /// `head`: how the file starts. Its sizes are checked before anything is made as large as they say.
    fn open(f: File, head: &[u8; 124]) -> Option<Chd> {
        let be = |at: usize, n: usize| head[at..at + n].iter().fold(0u64, |v, b| v << 8 | u64::from(*b));
        let (length, version, size, hunk) = (be(8, 4), be(12, 4), be(32, 8), be(56, 4));
        if length != 124 || version != 5 || !(512..=1 << 20).contains(&hunk) || size / hunk > MOST_PARTS {
            return None;
        }
        Some(Chd { chd: chd::Chd::open(f, None).ok()?, hunk, last: None })
    }

    /// The discs only the Dreamcast had, by the kind of list of its tracks.
    fn is_gd_rom(&mut self) -> bool {
        use chd::metadata::MetadataTag;
        self.chd.metadata_refs().take(4).any(|m| [*b"CHGD", *b"CHGT"].contains(&m.metatag().to_be_bytes()))
    }
}

impl Disc for Chd {
    fn read(&mut self, at: u64, buf: &mut [u8]) -> Option<()> {
        let mut done = 0;
        while done < buf.len() {
            let (n, from) = ((at + done as u64) / self.hunk, ((at + done as u64) % self.hunk) as usize);
            if self.last.as_ref().is_none_or(|l| l.0 != n) {
                let (mut packed, mut out) = (Vec::new(), self.chd.get_hunksized_buffer());
                self.chd.hunk(u32::try_from(n).ok()?).ok()?.read_hunk_in(&mut packed, &mut out).ok()?;
                self.last = Some((n, out));
            }
            let part = self.last.as_ref()?.1.get(from..).filter(|p| !p.is_empty())?;
            let len = part.len().min(buf.len() - done);
            buf[done..done + len].copy_from_slice(&part[..len]);
            done += len;
        }
        Some(())
    }
}

/// A disc image packed in blocks (.cso, .zso): a list says where each starts.
struct Packed {
    f: File,
    lz4: bool,
    size: u64,
    block: u64,
    shift: u32,
    last: Option<(u64, Vec<u8>)>,
}

impl Packed {
    fn open(f: File, head: &[u8; 124]) -> Option<Packed> {
        let (size, block, version, shift) = (u64::from(u32_at(head, 8)?) | u64::from(u32_at(head, 12)?) << 32, u64::from(u32_at(head, 16)?), head[20], u32::from(head[21]));
        let good = version <= 1 && shift < 12 && block.is_power_of_two() && (2048..=1 << 20).contains(&block) && size / block <= MOST_PARTS;
        good.then_some(Packed { f, lz4: head[0] == b'Z', size, block, shift, last: None })
    }

    fn unpack(&mut self, n: u64) -> Option<Vec<u8>> {
        let mut at = [0u8; 8];
        Disc::read(&mut self.f, 24 + n * 4, &mut at)?;
        let (this, next) = (u32_at(&at, 0)?, u32_at(&at, 4)?);
        let place = |v: u32| u64::from(v & 0x7FFF_FFFF) << self.shift;
        let len = place(next).checked_sub(place(this)).filter(|l| *l <= self.block * 2)?;
        let mut packed = vec![0u8; len as usize];
        // (the last block may end before the next one's place)
        self.f.seek(SeekFrom::Start(place(this))).ok()?;
        let got = self.f.by_ref().take(len).read(&mut packed).ok()?;
        packed.truncate(got);
        if this & 0x8000_0000 != 0 {
            return Some(packed);
        }
        if self.lz4 {
            return unpack_lz4(&packed, self.block as usize);
        }
        let mut out = Vec::new();
        flate2::read::DeflateDecoder::new(&packed[..]).take(self.block).read_to_end(&mut out).ok()?;
        Some(out)
    }
}

impl Disc for Packed {
    fn read(&mut self, at: u64, buf: &mut [u8]) -> Option<()> {
        let mut done = 0;
        while done < buf.len() {
            let pos = at.checked_add(done as u64).filter(|p| *p < self.size)?;
            let (n, from) = (pos / self.block, (pos % self.block) as usize);
            if self.last.as_ref().is_none_or(|l| l.0 != n) {
                self.last = Some((n, self.unpack(n)?));
            }
            let part = self.last.as_ref()?.1.get(from..).filter(|p| !p.is_empty())?;
            let len = part.len().min(buf.len() - done);
            buf[done..done + len].copy_from_slice(&part[..len]);
            done += len;
        }
        Some(())
    }
}

/// One LZ4 block, up to `most` bytes of it.
fn unpack_lz4(packed: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    let mut from = packed.iter().copied();
    let long = |from: &mut dyn Iterator<Item = u8>, n: u8| -> Option<usize> {
        let mut len = usize::from(n);
        while n == 15 {
            let more = from.next()?;
            len += usize::from(more);
            if more != 255 {
                break;
            }
        }
        Some(len)
    };
    while let Some(token) = from.next() {
        let plain = long(&mut from, token >> 4)?;
        let before = out.len();
        out.extend(from.by_ref().take(plain));
        if out.len() - before != plain {
            return None;
        }
        if out.len() >= most {
            break;
        }
        let Some(low) = from.next() else { break };
        let back = usize::from(u16::from_le_bytes([low, from.next()?]));
        let again = long(&mut from, token & 15)? + 4;
        let start = out.len().checked_sub(back).filter(|_| back > 0)?;
        for i in 0..again.min(most - out.len()) {
            out.push(out[start + i]);
        }
        if out.len() >= most {
            break;
        }
    }
    out.truncate(most);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A folder of its own for each test.
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("pogue-detect-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
        fn write(&self, name: &str, what: &[u8]) -> PathBuf {
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, what).unwrap();
            p
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A disc's game part with these files in its top folder, each the right-hand side of the one before.
    fn disc(files: &[&str]) -> Vec<u8> {
        let mut list = Vec::new();
        for (i, f) in files.iter().enumerate() {
            let size = (14 + f.len()).next_multiple_of(4);
            let next = if i + 1 < files.len() { (list.len() + size) / 4 } else { 0 };
            let start = list.len();
            list.extend([0u8, 0]);
            list.extend((next as u16).to_le_bytes());
            list.extend([40u32, 100].map(u32::to_le_bytes).concat());
            list.extend([0x80, f.len() as u8]);
            list.extend(f.as_bytes());
            list.resize(start + size, 0xFF);
        }
        list.resize(2048, 0xFF);
        let mut d = vec![0u8; 0x10000];
        d.extend(b"MICROSOFT*XBOX*MEDIA");
        d.extend([33u32, 2048].map(u32::to_le_bytes).concat());
        d.resize(33 * 2048, 0);
        d.extend(list);
        d.resize(42 * 2048, 0);
        d
    }

    fn games(all: &[Console]) -> Seen {
        Seen::Games(all.to_vec())
    }

    #[test]
    fn what_is_deep_keeps_nothing_from_being_found() {
        let d = std::env::temp_dir().join(format!("pogue-detect-deep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let deep = d.join("a/2/3/4/5/6/7/8/9");
        std::fs::create_dir_all(&deep).unwrap();
        (0..20).for_each(|i| std::fs::write(deep.join(format!("{i}.txt")), "").unwrap());
        std::fs::write(d.join("a/2/3/4/5/6/7/8/game.chd"), include_bytes!("../testdata/psx.chd")).unwrap();
        // (eight folders, the ninth and the game)
        for (left, seen) in [([10, 5], vec![Console::Psx]), ([10, 0], vec![Console::Psx]), ([7, 50], vec![])] {
            let mut found = Vec::new();
            folder(&d, DEEPEST, &mut Left(left), &mut found);
            assert_eq!(found, seen, "{left:?}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_same_disc_for_either_console() {
        let d = Dir::new("discs");
        for (files, console) in [(&["media", "default.xbe"][..], Console::Xbox), (&["AvatarAssetPack", "Default.XEX", "zz"], Console::Xbox360),
                                 (&["default.xbe", "default.xex"], Console::Xbox360)] {
            // only its game part, and a full disc of each kind, whatever they are called
            for start in [0u64, 0x18300000, 0xFD90000, 0x2080000] {
                let p = d.0.join("game.iso");
                let mut f = File::create(&p).unwrap();
                f.seek(SeekFrom::Start(start)).unwrap();
                f.write_all(&disc(files)).unwrap();
                assert_eq!(look(&p), games(&[console]), "{files:?} at {start:#x}");
            }
        }
        assert_eq!(look(&d.write("no name", &disc(&["default.xbe"]))), games(&[Console::Xbox]));
        assert_eq!(look(&d.write("video.iso", &disc(&["readme.txt"]))), Seen::Empty);
    }

    #[test]
    fn a_playstation_disc_is_no_xbox_ones() {
        let d = Dir::new("playstation");
        // the mark of its 17th sector, for sectors of 2048 bytes (.iso) and whole ones of 2352 (.bin), with a disc's rest
        // after it and an Xbox program's name among its files
        for (name, sector, skip) in [("a.iso", 2048usize, 0usize), ("a.bin", 2352, 24), ("a.img", 2352, 16)] {
            let mut b = vec![0u8; sector * 400];
            b[16 * sector + skip..][..19].copy_from_slice(b"\x01CD001\x01\0PLAYSTATION");
            b[23 * sector + skip..][..11].copy_from_slice(b"default.xbe");
            assert_eq!(look(&d.write(name, &b)), Seen::Damaged, "{name}");
        }
        assert_eq!(look(&d.write("a.cue", b"FILE \"a.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n")), Seen::Damaged);
        assert_eq!(look(&d.0), Seen::Other);
    }

    #[test]
    fn broken_and_hostile_discs() {
        let d = Dir::new("broken");
        let whole = disc(&["a", "default.xbe"]);
        for len in [0, 3, 0x10000, 0x10013, 0x1001B] {
            assert_eq!(look(&d.write("cut.iso", &whole[..len])), Seen::Other, "{len}");
        }
        for len in [0x1001C, 33 * 2048, 33 * 2048 + 40, 34 * 2048 - 1] {
            assert_eq!(look(&d.write("cut.iso", &whole[..len])), Seen::Damaged, "{len}");
        }
        // a list that never ends, one far away, one too large, and ones that say nothing or point back at themselves
        for (at, what) in [(0x10014, u32::MAX), (0x10018, u32::MAX), (0x10018, MOST_NAMES + 1)] {
            let mut b = whole.clone();
            b[at..at + 4].copy_from_slice(&what.to_le_bytes());
            assert_eq!(look(&d.write("a.iso", &b)), Seen::Damaged);
        }
        let list = 33 * 2048;
        for (what, seen) in [(0u8, Seen::Damaged), (0xFF, Seen::Damaged), (1, Seen::Empty)] {
            let mut b = whole.clone();
            b[list..list + 2048].fill(what);
            assert_eq!(look(&d.write("a.iso", &b)), seen, "{what}");
        }
        // nothing in it makes it stop, whatever it is
        let mut r = 12345u64;
        for n in 0..300 {
            let mut b = whole.clone();
            for x in &mut b[if n % 2 == 0 { list } else { 0x10014 }..list + 200] {
                r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *x = (r >> 40) as u8;
            }
            look(&d.write("a.iso", &b));
        }
    }

    #[test]
    fn folders_and_loose_files() {
        let d = Dir::new("folders");
        assert_eq!(look(&d.0), Seen::Other);
        assert_eq!(look(&d.0.join("not there")), Seen::Other);
        let xbe = d.write("one/Game/Default.xbe", b"XBEH and the rest");
        assert_eq!((look(&xbe), look(&d.0)), (games(&[Console::Xbox]), games(&[Console::Xbox])));
        // named as a game's program, and something else
        assert_eq!(look(&d.write("two/default.xex", b"MZ")), Seen::Other);
        d.write("three/default.xex", b"XEX2 and the rest");
        // what is in a game's folder is its own
        d.write("three/videos/default.xbe", b"XBEH");
        assert_eq!(look(&d.0.join("three")), games(&[Console::Xbox360]));
        assert_eq!(look(&d.0).sorted(), games(&[Console::Xbox360, Console::Xbox]));
        // a package, and its data beside it
        let god = d.0.join("WET/425307DB/00007000");
        d.write("WET/425307DB/00007000/F5D5.data/Data0000", b"LIVE of something else");
        assert_eq!(look(&d.0.join("WET")), Seen::Other);
        d.write("WET/425307DB/00007000/F5D5", b"LIVE and the rest");
        assert_eq!((look(&d.0.join("WET")), look(&god.join("F5D5")), look(&god.join("F5D5.data"))), (games(&[Console::Xbox360]), games(&[Console::Xbox360]), Seen::Other));
        assert_eq!(look(&d.write("LIVE.txt", b"LIVE and the rest")), Seen::Other);
        // an update, whose name has a dot in it
        let mut update = b"LIVE".to_vec();
        update.resize(0x344, 0);
        assert_eq!(look(&d.write("short.00000001", &update)), Seen::Other);
        update.extend([0, 0xB, 0, 0]);
        assert_eq!(look(&d.write("TU_1.00000001", &update)), games(&[Console::Xbox360]));
        assert!(["TU_1AL621R_0000004000000.0000000000081", "tu00000001_00000000", "F5D5A1B2C3D4E5F6A7B8C9D0E1F2A3B4C5D6E7F842", "a/TU_1AL621R_0000008000000.00000000000G2"].iter().all(|n| is_package_name(n)));
        assert!(!["Tunic.exe", "tu_readme.txt", "notes", "deadbeef", "Tulips"].iter().any(|n| is_package_name(n)));
        // a folder of images of both, and one that is neither's
        for (n, f) in [("a.iso", "default.xbe"), ("b.ISO", "default.xex")] {
            d.write(&format!("images/{n}"), &disc(&[f]));
        }
        d.write("images/c.iso", &[0; 0x20000]);
        assert_eq!(look(&d.0.join("images")).sorted(), games(&[Console::Xbox360, Console::Xbox]));
        // a pipe never answers
        let pipe = std::ffi::CString::new(d.0.join("pipe/x.iso").to_str().unwrap()).unwrap();
        std::fs::create_dir_all(d.0.join("pipe")).unwrap();
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        assert_eq!((look(&d.0.join("pipe")), look(&d.0.join("pipe/x.iso"))), (Seen::Other, Seen::Other));
        // a link back to a folder it is in
        std::os::unix::fs::symlink(&d.0, d.0.join("images/again")).unwrap();
        assert_eq!(look(&d.0.join("pipe")), Seen::Other);
    }

    impl Seen {
        fn sorted(self) -> Seen {
            match self {
                Seen::Games(mut g) => {
                    g.sort_by_key(|c| *c as usize);
                    Seen::Games(g)
                }
                s => s,
            }
        }
    }

    /// A disc with a PC's file system and these files in its top folder; `marked` as a PlayStation's.
    fn iso(marked: bool, files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut b = vec![0u8; 2048 * (21 + files.len().max(1))];
        b[16 * 2048..][..7].copy_from_slice(b"\x01CD001\x01");
        if marked {
            b[16 * 2048 + 8..][..11].copy_from_slice(b"PLAYSTATION");
        }
        b[16 * 2048 + 158..][..4].copy_from_slice(&20u32.to_le_bytes());
        b[16 * 2048 + 166..][..4].copy_from_slice(&2048u32.to_le_bytes());
        // (a folder's list starts with itself and the one above, named 0 and 1)
        let mut list = Vec::new();
        for (i, (name, what)) in [("\0", &[][..]), ("\x01", &[][..])].iter().chain(files).enumerate() {
            let mut e = vec![0u8; (33 + name.len()).next_multiple_of(2)];
            e[0] = e.len() as u8;
            let at = if i < 2 { 20 } else { 19 + i as u32 };
            e[2..6].copy_from_slice(&at.to_le_bytes());
            e[10..14].copy_from_slice(&(what.len() as u32).to_le_bytes());
            e[32] = name.len() as u8;
            e[33..33 + name.len()].copy_from_slice(name.as_bytes());
            list.extend(e);
            b[at as usize * 2048..][..what.len()].copy_from_slice(what);
        }
        b[20 * 2048..][..list.len()].copy_from_slice(&list);
        b
    }

    const ONE: &[(&str, &[u8])] = &[("SYSTEM.CNF;1", b"BOOT = cdrom:\\SLUS_000.01;1\r\nTCB = 4\r\n")];
    const TWO: &[(&str, &[u8])] = &[("DEFAULT.XBE;1", b"XBEH"), ("SYSTEM.CNF;1", b"boot2=cdrom0:\\SLUS_200.01;1\r\nVER = 1.00\r\n")];
    const THREE: &[(&str, &[u8])] = &[("PS3_DISC.SFB", b".SFB"), ("PS3_GAME", b"")];

    /// Its sectors, each with this much before its data and after it.
    fn sectors(iso: &[u8], before: usize, after: usize) -> Vec<u8> {
        iso.chunks(2048).flat_map(|s| [vec![0; before], s.to_vec(), vec![0; after]].concat()).collect()
    }

    #[test]
    fn each_playstation_by_its_disc() {
        let d = Dir::new("playstations");
        for (files, c) in [(ONE, Console::Psx), (TWO, Console::Ps2), (THREE, Console::Ps3)] {
            // whatever they are called, marked or not, and however the sectors are stored
            for (name, before, after) in [("a.iso", 0, 0), ("a.bin", 24, 280), ("a.img", 16, 288), ("a.mdf", 24, 376), ("a", 8, 280)] {
                assert_eq!(look(&d.write(name, &sectors(&iso(true, files), before, after))), games(&[c]), "{name}");
                assert_eq!(look(&d.write(name, &sectors(&iso(false, files), before, after))), games(&[c]), "{name}");
            }
        }
        // the first ones have only their program, a disc without a game, and a PC's
        assert_eq!(look(&d.write("a.iso", &iso(true, &[("PSX.EXE;1", b"PS-X EXE")]))), games(&[Console::Psx]));
        assert_eq!(look(&d.write("a.iso", &iso(true, &[("README.TXT;1", b"")]))), Seen::Empty);
        for pc in [&[("SETUP.EXE;1", &b"MZ"[..]), ("DEFAULT.XBE;1", b"XBEH")][..], &[("SYSTEM.CNF;1", b"something = else")], &[("PSX.EXE;1", b"MZ")]] {
            assert_eq!(look(&d.write("a.iso", &iso(false, pc))), Seen::Other);
        }
    }

    #[test]
    fn a_cd_and_the_files_that_name_it() {
        let d = Dir::new("cd");
        // (its music is in files of their own, and names are often written another way than the files)
        let bin = d.write("Game (Track 1).BIN", &sectors(&iso(true, ONE), 24, 280));
        let music = d.write("Game (Track 2).bin", &[0; 2352]);
        let cue = d.write("Game.cue", b"FILE \"game (track 1).bin\" BINARY\r\n  TRACK 01 MODE2/2352\r\n    INDEX 01 00:00:00\r\nFILE \"Game (Track 2).bin\" BINARY\r\n  TRACK 02 AUDIO\r\n    INDEX 01 00:02:00\r\nFILE \"gone.bin\" BINARY\r\n");
        assert_eq!((look(&cue), look(&bin), look(&music)), (games(&[Console::Psx]), games(&[Console::Psx]), Seen::Other));
        assert_eq!(cue_files(&cue), [bin, music]);
        assert_eq!(look(&d.write("Game.m3u", b"# discs\nGame.cue\n")), games(&[Console::Psx]));
        assert_eq!(look(&d.write("again.m3u", b"again.m3u")), Seen::Other);
        assert_eq!(look(&d.write("none.cue", b"FILE \"gone.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n")), Seen::Other);
        assert!(cue_files(&d.write("far.cue", b"FILE \"/etc/passwd\" BINARY\nFILE \"../../x\" BINARY\n")).is_empty());
        assert_eq!(look(&d.0), games(&[Console::Psx]));
    }

    #[test]
    fn packed_playstation_discs() {
        let d = Dir::new("packed");
        // made by chdman, `createcd` and `createdvd`
        let (one, two) = (include_bytes!("../testdata/psx.chd"), include_bytes!("../testdata/ps2.chd"));
        assert_eq!((look(&d.write("a.chd", one)), look(&d.write("b.chd", two))), (games(&[Console::Psx]), games(&[Console::Ps2])));
        for at in (0..one.len()).step_by(3) {
            let mut b = one.to_vec();
            b[at] ^= 0xFF;
            look(&d.write("a.chd", &b));
            look(&d.write("a.chd", &one[..at]));
        }
        // blocks packed, and blocks left as they are
        let plain = iso(true, TWO);
        for (magic, pack) in [(b"CISO", true), (b"CISO", false), (b"ZISO", true), (b"ZISO", false)] {
            let blocks: Vec<Vec<u8>> = plain.chunks(2048).map(|c| match (pack, magic) {
                (false, _) => c.to_vec(),
                (true, b"CISO") => {
                    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                    z.write_all(c).unwrap();
                    z.finish().unwrap()
                }
                // (an LZ4 block of nothing but plain bytes, and one that repeats)
                _ if c.iter().all(|b| *b == 0) => [&[0x1F, 0, 1, 0][..], &[255; 7], &[243 + 1 - 1]].concat(),
                _ => [&[0xF0][..], &[255; 7], &[248], c].concat(),
            }).collect();
            let mut f = magic.to_vec();
            f.extend(24u32.to_le_bytes());
            f.extend((plain.len() as u64).to_le_bytes());
            f.extend(2048u32.to_le_bytes());
            f.extend([1, 0, 0, 0]);
            let mut at = 24 + 4 * (blocks.len() + 1);
            for b in blocks.iter().chain([&Vec::new()]) {
                f.extend((at as u32 | if pack { 0 } else { 1 << 31 }).to_le_bytes());
                at += b.len();
            }
            f.extend(blocks.concat());
            f.resize(f.len().max(200), 0);
            assert_eq!(look(&d.write("a.cso", &f)), games(&[Console::Ps2]), "{} {pack}", String::from_utf8_lossy(magic));
            for at in 0..f.len().min(3000) {
                let mut b = f.clone();
                b[at] ^= 0xFF;
                look(&d.write("a.cso", &b));
            }
        }
        assert_eq!(unpack_lz4(&[0x10, b'a', 5, 0], 10), None);
        assert_eq!(unpack_lz4(&[0x12, b'a', 1, 0], 10).unwrap(), b"aaaaaaa");
        // what Sony's shop sold for its handheld: a game of the first PlayStation, and one of its own
        for (inside, seen) in [(b"PSISOIMG0000", games(&[Console::Psx])), (b"NPUMDIMG    ", games(&[Console::Psp]))] {
            let mut p = b"\0PBP".to_vec();
            p.resize(200, 0);
            p[36..40].copy_from_slice(&150u32.to_le_bytes());
            p[150..162].copy_from_slice(inside);
            assert_eq!(look(&d.write("EBOOT.PBP", &p)), seen);
        }
    }

    #[test]
    fn playstation_3_folders_and_packages() {
        let d = Dir::new("ps3");
        d.write("Game/PS3_GAME/PARAM.SFO", b"\0PSF and more");
        d.write("Game/PS3_GAME/USRDIR/default.xbe", b"XBEH");
        assert_eq!((look(&d.0.join("Game")), look(&d.0)), (games(&[Console::Ps3]), games(&[Console::Ps3])));
        d.write("BCUS98362/PARAM.SFO", b"\0PSF");
        assert_eq!(look(&d.0.join("BCUS98362")), Seen::Other);
        d.write("BCUS98362/USRDIR/EBOOT.BIN", b"SCE");
        assert_eq!(look(&d.0.join("BCUS98362")), games(&[Console::Ps3]));
        let package = |kind: u8| [&b"\x7fPKG\x80\0\0"[..], &[kind], &[0; 200]].concat();
        assert_eq!((look(&d.write("a.pkg", &package(1))), look(&d.write("b.pkg", &package(2)))), (games(&[Console::Ps3]), Seen::Other));
        assert_eq!(look(&d.write("PS3UPDAT.PUP", &[&b"SCEUF\0\0\0"[..], &[0; 200]].concat())), Seen::Firmware);
        assert_eq!(look(&d.write("c.pkg", b"\x7fPKG")), Seen::Other);
        // folders of several consoles' games
        d.write("all/a.iso", &iso(true, TWO));
        d.write("all/one/a.bin", &sectors(&iso(true, ONE), 24, 280));
        d.write("all/b.iso", &disc(&["default.xbe"]));
        d.write("all/three/PS3_DISC.SFB", b".SFB");
        assert_eq!(look(&d.0.join("all")).sorted(), games(&[Console::Xbox, Console::Psx, Console::Ps2, Console::Ps3]));
    }

    #[test]
    fn a_playstation_2s_bios() {
        let d = Dir::new("bios");
        let mut b = vec![0u8; 4 << 20];
        for (i, name) in ["RESET", "ROMDIR", "EXTINFO", "ROMVER"].iter().enumerate() {
            b[0x2700 + i * 16..][..name.len()].copy_from_slice(name.as_bytes());
        }
        // (whatever it is called)
        assert_eq!((look(&d.write("in/scph.bin", &b)), look(&d.0)), (Seen::Bios, Seen::Bios));
        d.write("in/game.iso", &iso(true, TWO));
        assert_eq!(look(&d.0), games(&[Console::Ps2]));
        assert_eq!(look(&d.write("short.bin", &b[..100_000])), Seen::Other);
        b[0x2730] = b'X';
        assert_eq!(look(&d.write("other.bin", &b)), Seen::Other);
    }

    #[test]
    fn hostile_playstation_discs() {
        let d = Dir::new("hostile");
        let whole = iso(true, TWO);
        for len in [16 * 2048 + 100, 20 * 2048, 20 * 2048 + 100, 21 * 2048, 22 * 2048 + 5] {
            assert!(matches!(look(&d.write("a.iso", &whole[..len])), Seen::Damaged | Seen::Other), "{len}");
        }
        let mut r = 777u64;
        for n in 0..300 {
            let mut b = whole.clone();
            let (from, len) = [(16 * 2048 + 150, 30), (20 * 2048, 300), (22 * 2048, 40)][n % 3];
            for x in &mut b[from..from + len] {
                r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *x = (r >> 40) as u8;
            }
            look(&d.write("a.iso", &b));
        }
    }

    #[test]
    fn compressed_images() {
        // made by `chdman createdvd` from disc()'s images, and a PlayStation's without its list of files
        let (xbox, xbox360, other) = (include_bytes!("../testdata/xbox.chd"), include_bytes!("../testdata/xbox360.chd"), include_bytes!("../testdata/other.chd"));
        let d = Dir::new("chd");
        assert_eq!(look(&d.write("a.chd", xbox)), games(&[Console::Xbox]));
        assert_eq!(look(&d.write("a.chd", xbox360)), games(&[Console::Xbox360]));
        assert_eq!(look(&d.write("a.chd", other)), Seen::Damaged);
        // cut short anywhere, sizes that can't be, and any byte wrong
        for len in 0..xbox.len() {
            look(&d.write("a.chd", &xbox[..len]));
        }
        for at in 0..xbox.len() {
            for with in [0u8, 0x7F, 0xFF] {
                let mut b = xbox.to_vec();
                b[at] = with;
                look(&d.write("a.chd", &b));
            }
        }
        let mut cci = b"CCIM".to_vec();
        cci.extend([32u32, 0, 0, 0, 0, 2048, 1].map(u32::to_le_bytes).concat());
        assert_eq!(look(&d.write("a.cci", &cci)), games(&[Console::Xbox]));
        assert_eq!(look(&d.write("a.cci", b"CCIM")), Seen::Other);
    }

    #[test]
    fn handhelds_discs_and_programs() {
        let d = Dir::new("handheld");
        let mut pbp = vec![0u8; 64];
        pbp[..4].copy_from_slice(b"\0PBP");
        pbp[36..40].copy_from_slice(&40u32.to_le_bytes());
        pbp[40..52].copy_from_slice(b"NPUMDIMG\0\0\0\0");
        pbp.resize(200, 0);
        for (name, what) in [("a.iso", iso(false, &[("PSP_GAME", b"")])), ("b.pbp", pbp.clone()), ("c.prx", [&b"~PSP"[..], &[0; 200]].concat())] {
            assert_eq!(look(&d.write(name, &what)), games(&[Console::Psp]), "{name}");
        }
        pbp[40..52].copy_from_slice(b"PSISOIMG0000");
        assert_eq!(look(&d.write("d.pbp", &pbp)), games(&[Console::Psx]));
        assert_eq!(look(&d.write("e.iso", &iso(false, &[("SOMETHING", b"")]))), Seen::Other);
    }

    #[test]
    fn dreamcast_discs() {
        let d = Dir::new("dreamcast");
        let mut raw = vec![0u8; 4704];
        raw[16..31].copy_from_slice(system::DREAMCAST);
        d.write("track01.bin", &[0; 4704]);
        d.write("track02.raw", &[0; 4704]);
        d.write("track03.bin", &raw);
        let gdi = d.write("disc.gdi", b"3\n1 0 4 2352 track01.bin 0\n2 756 0 2352 track02.raw 0\n3 45000 4 2352 track03.bin 0\n");
        assert_eq!(look(&gdi), games(&[Console::Dreamcast]));
        assert_eq!((parts(&gdi).0.len(), parts(&gdi).1), (3, false));
        // (its tracks aren't games of their own)
        assert_eq!(look(&d.0), games(&[Console::Dreamcast]));
        std::fs::remove_file(d.0.join("track02.raw")).unwrap();
        assert_eq!((parts(&gdi).0.len(), parts(&gdi).1), (2, true));
        let cue = d.write("cd/disc.cue", b"FILE \"a.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\nFILE \"b.bin\" BINARY\n  TRACK 02 MODE1/2352\n    INDEX 01 00:00:00\n");
        d.write("cd/a.bin", &[0; 4704]);
        d.write("cd/b.bin", &raw);
        assert_eq!(look(&cue), games(&[Console::Dreamcast]));
        assert_eq!(look(&d.write("e/empty.gdi", b"3\n1 0 4 2352 no.bin 0\n")), Seen::Other);
    }

    #[test]
    fn cartridges_in_a_zip() {
        let d = Dir::new("zip");
        let zip = |files: &[(&str, &[u8])]| {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for (n, what) in files {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(what).unwrap();
            }
            z.finish().unwrap().into_inner()
        };
        let mut nes = b"NES\x1a\x02".to_vec();
        nes.resize(40976, 0);
        assert_eq!(look(&d.write("a.zip", &zip(&[("a game.nes", &nes), ("read me.txt", b"x")]))), games(&[Console::Cartridge]));
        assert_eq!(look(&d.write("a.nes", &nes)), games(&[Console::Cartridge]));
        // what else is in one is a PC's, and so is a film
        for (name, what) in [("b.zip", zip(&[("a.nes", &nes), ("setup.exe", b"MZ")])), ("c.zip", zip(&[("a.nes", &nes), ("b.nes", &nes)])), ("d.zip", zip(&[("film.swf", b"FWS\x08aaaaaaaaaaaaaaaaaaa")])),
                             ("e.zip", zip(&[])), ("f.zip", b"PK\x03\x04 cut".to_vec())] {
            assert_eq!(look(&d.write(name, &what)), Seen::Other, "{name}");
        }
    }
}
