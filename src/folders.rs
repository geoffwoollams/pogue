//! Library folders: folders of the player's choice whose games are in the library by themselves. Each has a thread of
//! its own, as a network share that doesn't answer stops whatever asks it something.
//!
//! A look goes over names, sizes and dates. A file is opened only when it is new or has changed, and what it turned out to
//! be is remembered. What just runs is added; what has to be installed first is listed for the player to choose. Nothing
//! is ever taken out of the library here: a folder that is away, or a file that is gone, is only said to be.
//!
//! The folder new games go into is looked through the same way (gamesdir.rs): the consoles' folders in it are as many
//! library folders, and what Pogue itself is putting there is left alone until it is done.
//!
//! A copy under way isn't taken for a game: what belongs together (a disc's files, an unpacked game's folder) has to have
//! been quiet for a while, and nobody may have it open to write to it.
use crate::consoles::{self, detect, read_json, write_json, Console};
use crate::{archives, gamesdir, install, paths, play, playable, reach, wingames};
use serde::{Deserialize, Serialize};
use std::ops::Bound;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// How deep, and at how many files and folders, a folder is looked through.
const DEEPEST: u32 = detect::DEEPEST;
pub const MOST: u32 = detect::MOST_FILES;
/// A file whose date is older than this isn't being written any more. A newer one is left until two looks, `AGAIN` apart,
/// find it the same.
const SETTLED: i64 = 60;
const AGAIN: Duration = Duration::from_secs(10);
/// A file that a program is still writing to is asked for again after this long at most.
const ASK: i64 = 120;
/// What a download that isn't finished is called. One this old that nobody writes to has been given up.
const PARTIAL: [&str; 11] = ["part", "partial", "crdownload", "tmp", "temp", "download", "opdownload", "filepart", "aria2", "!ut", "!qb"];
const GIVEN_UP: i64 = 15 * 60;
/// At how many files is looked for whether a folder has arrived.
const WHOLE: usize = 5000;
/// How often is looked whether the folder is there, and again at what a network folder has: the system says nothing of
/// changes another computer makes.
const THERE: Duration = Duration::from_secs(15);
/// The same for one that is away: it should be there soon after its disk is.
const BACK: Duration = Duration::from_secs(4);
const NETWORK: Duration = Duration::from_secs(600);
/// And at every other one: a change may have been missed.
const SELDOM: Duration = Duration::from_secs(1800);
/// After the last change that was told of, before looking: files come in many.
const QUIET: Duration = Duration::from_secs(2);
/// What is remembered is from another way of telling games apart: looked at again. Raise it with every kind of game that
/// is recognised newly.
const EDITION: u32 = 7;

/// ... and by what is here to be asked.
fn edition() -> u32 {
    EDITION << 8 | crate::consoles::askable()
}

pub const WIN: &str = "win:";
/// Folders whose games are a folder with a program each.
const PROGRAMS: [&str; 4] = [gamesdir::WINDOWS, gamesdir::WINDOWS_3X, gamesdir::WINDOWS_9X, gamesdir::DOS];

/// What a file or folder is.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub enum What {
    /// Not looked at yet: it may still be being written.
    Fresh,
    Nothing,
    /// A game for the console with this key, or a folder with one for Windows or DOS (`WIN` and the name of the folder in the
    /// folder of games that says which).
    Game(String),
    /// A PlayStation 2's BIOS.
    Bios,
    /// Something that has to be installed: a package, or a PC's disc.
    Install,
    /// A console's disc that is cut short or has no game.
    Damaged,
}

/// One thing in a folder, as it was when it was last looked at.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Place {
    pub what: What,
    /// Its own size and date, and with those of the files that belong to it.
    own: (u64, i64),
    whole: (u64, i64),
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parts: Vec<PathBuf>,
    /// It names files that aren't here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    missing: bool,
    /// It was given to the library, which made these games of it (their ids), or said why not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    done: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed: Option<String>,
    /// An update or extra content for a game that is somewhere else.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    extra: bool,
}

/// What is remembered of a folder.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
struct Memory {
    edition: u32,
    root: PathBuf,
    /// The disk it was on: an empty folder on another one is where a disk would be.
    device: u64,
    places: BTreeMap<PathBuf, Place>,
    /// What is arriving: how it was, and since when it has been so.
    arriving: BTreeMap<PathBuf, (u64, i64)>,
    /// Folders with programs that have arrived, and their dates then.
    whole: BTreeMap<PathBuf, (u64, i64)>,
    /// What can be installed, as the list shows it.
    install: Vec<PathBuf>,
    more: bool,
    /// What Xbox 360 games ran on when their copies here were last given to the library.
    copies: String,
}

/// What a thread tells about its folder after each look.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Status {
    /// None until the first look is over.
    pub here: Option<bool>,
    /// Games for the library, by their console's key.
    pub games: Vec<(PathBuf, String)>,
    pub bios: Vec<PathBuf>,
    pub install: Vec<PathBuf>,
    /// The library's games (by id) whose files are in this folder and aren't there now.
    pub missing: HashSet<String>,
    pub failed: Vec<(PathBuf, String)>,
    /// How many games it has, and whether there was more than is looked through.
    pub count: usize,
    pub more: bool,
    /// The system doesn't tell of changes in it.
    pub network: bool,
}

/// What the library did with a place.
#[derive(Clone, PartialEq, Debug)]
pub struct Took {
    pub place: PathBuf,
    pub ids: Vec<String>,
    pub failed: Option<String>,
    /// There was no game, only updates or extra content for some.
    pub extra: bool,
}

enum Say {
    Look(bool),
    Took(Took),
    /// Games the player had taken out may come back.
    Forgot,
}

// ------------------------------------------------------------------------------------------------------------ a look

/// What a file or a game's folder is. This is the only place where one is opened. `console`: the console's folder it is in,
/// "" for one directly in the folder of games.
pub(crate) fn judge(p: &Path, console: Option<&str>) -> What {
    let of_name = |f: fn(&Path) -> bool| f(p) && p.is_file();
    if of_name(crate::android::is_game_file) || of_name(install::is_package_file) || of_name(crate::bundle::is_bundle) {
        return What::Install;
    }
    // (an unpacked package; where Windows games are kept, the player says it is one of those)
    if p.is_dir() && !console.is_some_and(|c| PROGRAMS.contains(&c)) && crate::store_games::look(p).is_some() {
        return What::Install;
    }
    match detect::one(p) {
        // (these are unpacked to the console's hard disk: gigabytes, which is the player's to say)
        detect::Seen::Games(all) if has_ext(p, "pkg") && !all.contains(&Console::Psp) => What::Install,
        detect::Seen::Games(all) => all.first().map_or(What::Nothing, |c| What::Game(c.source().key().into())),
        detect::Seen::Bios => What::Bios,
        detect::Seen::Damaged | detect::Seen::Empty => What::Damaged,
        detect::Seen::Firmware => What::Nothing,
        detect::Seen::Other if is_pc_disc(p) => What::Install,
        // (the player says what it is by where they put it)
        detect::Seen::Other if p.is_dir() && console.is_some_and(|c| PROGRAMS.contains(&c)) => match clear_program(p, console.unwrap_or_default()) {
            Some(_) => What::Game(format!("{WIN}{}", console.unwrap_or_default())),
            None => What::Install,
        },
        detect::Seen::Other if p.is_dir() || has_ext(p, "7z") => match consoles::who_knows(p, true) {
            // (any program is one of Linux's: what isn't surely a game is only offered)
            Some((Console::Linux, k)) if k.engine.is_empty() && console != Some(gamesdir::LINUX) => What::Install,
            Some((c, _)) => What::Game(c.source().key().into()),
            None if archives::is_archive(p) && archives::has_game(p, console) => What::Install,
            None => What::Nothing,
        },
        detect::Seen::Other if archives::is_archive(p) && archives::has_game(p, console) => What::Install,
        detect::Seen::Other => What::Nothing,
    }
}

/// The one program in a folder that can only be its game: the kind of program its console's folder is for, no helper or
/// installer, and no other like it. Nothing is run to find out.
pub fn clear_program(dir: &Path, console: &str) -> Option<PathBuf> {
    use crate::peicon::{kind, ExeKind};
    let has = |n: &str| dir.join(n).is_file();
    // (packages and whole Windowses are set up in another way)
    if ["AppxManifest.xml", "AppxBundleManifest.xml", "MicrosoftGame.config"].iter().any(|n| has(n)) || crate::guestos::detect_folder(dir).is_some()
        || crate::guestsetup::detect_media(dir).is_some() || wingames::prefix_of(&dir.join("x")).is_some() {
        return None;
    }
    let wanted = match console {
        gamesdir::DOS => ExeKind::Dos,
        gamesdir::WINDOWS_3X => ExeKind::Win16,
        _ => ExeKind::Windows,
    };
    let all: Vec<(PathBuf, ExeKind)> = wingames::programs_in(dir).into_iter().filter(|p| !wingames::is_helper(p) && !wingames::looks_like_installer(p))
        .map(|p| (kind(&p), p)).filter(|(k, _)| *k != ExeKind::Other).map(|(k, p)| (p, k)).collect();
    // (one in the wrong folder is still what it is)
    let mut fit: Vec<PathBuf> = all.iter().filter(|(_, k)| *k == wanted).map(|(p, _)| p.clone()).collect();
    if fit.is_empty() {
        fit = all.into_iter().map(|(p, _)| p).collect();
    }
    if fit.len() > 1 {
        let db = crate::knownapps::load();
        let known: Vec<PathBuf> = fit.iter().filter(|p| crate::knownapps::known_entry(&db, p).is_some()).cloned().collect();
        // (a DOS game often has programs for its sound and its maps beside it)
        let dos = || if fit.iter().all(|p| kind(p) == ExeKind::Dos) { crate::dosgame::clear(dir, &fit) } else { None };
        fit = if known.is_empty() { dos().into_iter().collect() } else { known };
    }
    (fit.len() == 1).then(|| fit.remove(0))
}

/// Add games of one kind (a console's key, or `WIN` and its folder) that were found, quietly. `each` gets what became of
/// every place, and the names of the new games.
pub fn add(rt: &crate::runtime::Runtime, key: &str, places: &[PathBuf], each: &mut dyn FnMut(Took, Vec<String>)) {
    if let Some(console) = key.strip_prefix(WIN) {
        // (on the first start they are found before the window has made a runner of the build here)
        let runner = if crate::paths::DEV { rt.stage_dev_quietly() } else { Ok(()) };
        for p in places {
            let (ids, new, failed) = match runner.clone().and_then(|()| wingames::add_found(rt, p, console)) {
                Ok((id, new)) => (id.into_iter().collect(), new.into_iter().collect(), None),
                Err(e) => (Vec::new(), Vec::new(), Some(e)),
            };
            each(Took { place: p.clone(), ids, failed, extra: false }, new);
        }
    } else if let Some(c) = crate::others::Source::from_key(key).and_then(Console::of) {
        c.add_found(places, each);
    }
}

/// What else a folder with consoles' games has, for the player to be offered: Windows and Android games, packages, archives
/// and the like. And the games only those that play them know, by their console.
pub fn beside_consoles(dir: &Path) -> (Vec<PathBuf>, Vec<(Console, PathBuf)>) {
    let mut mem = Memory { edition: edition(), ..Default::default() };
    // (it was given as it is: nothing in it is waited for)
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) + GIVEN_UP;
    let mut careful = |p: &Path, console: Option<&str>| std::panic::catch_unwind(|| judge(p, console)).unwrap_or(What::Nothing);
    let scope = Scope { games: None, mine: None, skip: scope(dir).skip };
    if look(&mut mem, dir, now, &scope, &mut careful).is_err() {
        return Default::default();
    }
    let asked = mem.places.into_iter().filter_map(|(p, x)| match x.what {
        What::Game(k) => Some((crate::others::Source::from_key(&k).and_then(Console::of).filter(|c| [Console::Adventure, Console::Linux].contains(c))?, p)),
        _ => None,
    }).collect();
    // (a console's package that is installed by hand is given to its console with the rest)
    (mem.install.into_iter().filter(|p| !matches!(detect::one(p), detect::Seen::Games(_))).collect(), asked)
}

/// Add what was just unpacked. None: the player has to say what is to be done with it.
pub fn add_unpacked(ctx: &crate::jobs::Ctx, rt: &crate::runtime::Runtime, dir: &Path, console: &str) -> Result<Option<String>, String> {
    let programs = PROGRAMS.contains(&console);
    if let detect::Seen::Games(all) = detect::look(dir) {
        if all.iter().any(|c| !c.installed()) {
            return Ok(None);
        }
        let (mut said, mut failed) = (Vec::new(), Vec::new());
        for c in all {
            match c.add(ctx, &[dir.to_path_buf()], false) {
                Ok(s) => said.push(s),
                Err(e) => failed.push(e),
            }
        }
        if said.is_empty() {
            return Err(failed.join("\n"));
        }
        said.extend(failed);
        let (more, asked) = beside_consoles(dir);
        if !more.is_empty() || !asked.is_empty() {
            ctx.ui(crate::jobs::UiEvent::Beside { more, asked });
        }
        return Ok(Some(said.join("\n")));
    }
    if !programs {
        if let Some((c, k)) = consoles::who_knows(dir, false).filter(|(c, k)| *c != Console::Linux || !k.engine.is_empty() || console == gamesdir::LINUX).filter(|(c, _)| c.installed()) {
            let place = if k.path.starts_with(dir) && k.path.is_dir() { k.path } else { dir.to_path_buf() };
            return c.add(ctx, &[place], false).map(Some);
        }
    }
    let kind = if programs { console } else { gamesdir::WINDOWS };
    if rt.installed() && clear_program(dir, kind).is_some() && (programs || console.is_empty() || console == gamesdir::STORE) {
        let title = |new: Option<String>| new.unwrap_or_else(|| wingames::title_from_folder(dir));
        let (id, new) = wingames::add_found(rt, dir, kind)?;
        ctx.ui(crate::jobs::UiEvent::RefreshApps { select: id });
        return Ok(Some(t!("{title} is in the library", title = title(new)).into()));
    }
    Ok(None)
}

/// The console's folder something is in, "" for one directly in the folder of games.
pub fn console_of(p: &Path) -> Option<&'static str> {
    let s = crate::settings::Settings::load();
    let games = s.games_dir().canonicalize().ok()?;
    let p = p.canonicalize().ok()?;
    if let Ok(r) = p.strip_prefix(&games) {
        return Some(r.components().next().and_then(|c| gamesdir::named(c.as_os_str())).unwrap_or(""));
    }
    #[cfg(feature = "dev")]
    if let Some(c) = crate::dev::console_in_test_games(&p) {
        return Some(c);
    }
    // (one that is a link)
    gamesdir::shared_of(&s).into_iter().filter(|d| d.parent() == Some(&s.games_dir())).find(|d| d.canonicalize().is_ok_and(|d| p.starts_with(d))).and_then(|d| gamesdir::named(d.file_name()?))
}

/// A disc with something to install or start on it: not a film's, nor a Linux's.
pub fn is_pc_disc(p: &Path) -> bool {
    if !["iso", "cue", "mds", "ccd"].iter().any(|e| has_ext(p, e)) {
        return false;
    }
    let listing = crate::disc::track(p).and_then(crate::disc::Reader::open).and_then(|mut r| crate::disc::list(&mut r));
    listing.is_ok_and(|l| l.entries.iter().any(|e| {
        let name = e.path.to_string_lossy().to_lowercase();
        !name.contains('/') && (name == "autorun.inf" || is_exe(&name) || install::is_package_file(Path::new(&name)))
    }))
}

fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn is_exe(name: &str) -> bool {
    ["exe", "msi", "com"].iter().any(|e| has_ext(Path::new(name), e))
}

fn stamp(m: &std::fs::Metadata) -> (u64, i64) {
    (m.len(), m.mtime())
}

/// When a file last changed in any way. Copying programs give a copy the date of what they copied, but can't this one.
fn touched(m: &std::fs::Metadata) -> i64 {
    m.mtime().max(m.ctime())
}

fn is_partial(name: &str) -> bool {
    PARTIAL.iter().any(|e| has_ext(Path::new(name), e))
}

/// Whether a program has this file open to write to it. (Where that can't be asked, as on a network's or for somebody else's
/// file: no.)
fn is_written_to(p: &Path) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    let Ok(f) = std::fs::File::options().read(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOATIME).open(p)
        .or_else(|_| std::fs::File::options().read(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(p)) else { return false };
    let fd = f.as_raw_fd();
    const F_SETSIG: libc::c_int = 10;
    unsafe {
        // (somebody may want to write in the moment it is held: the signal that says so is one that is ignored)
        if libc::fcntl(fd, F_SETSIG, libc::SIGURG) != 0 {
            return false;
        }
        if libc::fcntl(fd, libc::F_SETLEASE, libc::F_RDLCK) == 0 {
            libc::fcntl(fd, libc::F_SETLEASE, libc::F_UNLCK);
            return false;
        }
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EAGAIN)
}

/// The start of a name that the files of one game share: "Kites (Disc 1).cue" and "Kites (Track 2).bin".
fn kin(name: &str) -> String {
    let n = name.to_lowercase();
    let cut = ["(", "[", ".", " disc", " disk", " cd", " track"].iter().filter_map(|c| n.find(c)).filter(|i| *i > 0).min().unwrap_or(n.len());
    n[..cut].trim_end_matches([' ', '_', '-']).to_string()
}

/// The files in a folder and those below it, without following links.
fn tree(dir: &Path) -> Vec<PathBuf> {
    let (mut todo, mut all) = (vec![dir.to_path_buf()], Vec::new());
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => todo.push(e.path()),
                Ok(_) => all.push(e.path()),
                _ => {}
            }
            if all.len() + todo.len() > WHOLE {
                return all;
            }
        }
    }
    all
}

/// The folder new games go into, and what in the watched ones isn't looked at.
#[derive(Default)]
struct Scope {
    games: Option<PathBuf>,
    /// The one new games go into, which is looked through whatever a file in it says.
    mine: Option<PathBuf>,
    /// Other watched folders, and those of games the library has.
    skip: HashSet<PathBuf>,
}

/// The files that name others come first, so that those are known to belong to them.
fn rank(p: &Path) -> u8 {
    match p.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("m3u") => 0,
        Some("cue" | "mds" | "ccd") => 1,
        _ => 2,
    }
}

struct Walk<'a> {
    old: &'a Memory,
    judge: &'a mut dyn FnMut(&Path, Option<&str>) -> What,
    scope: &'a Scope,
    now: i64,
    places: BTreeMap<PathBuf, Place>,
    dirs: Vec<PathBuf>,
    left: detect::Left,
    more: bool,
    /// Something may still be being written: look again after so many seconds.
    again: Option<i64>,
    arriving: BTreeMap<PathBuf, (u64, i64)>,
    whole: BTreeMap<PathBuf, (u64, i64)>,
    /// The folder's files that are being looked at, whether it is one of many games, and the console's folder it is in.
    beside: Vec<PathBuf>,
    many: bool,
    console: Option<&'static str>,
    /// There is something to ask about folders.
    asks: bool,
    /// Folders of Pogue's own, which are nobody's games.
    own: Vec<PathBuf>,
}

/// What was in a folder and those below it.
#[derive(Default)]
struct Below {
    games: bool,
    install: Vec<PathBuf>,
}

impl Walk<'_> {
    fn look_again(&mut self, after: i64) {
        self.again = Some(self.again.map_or(after, |a| a.min(after)));
    }

    /// Whether files that belong together are all there and done being written. `what`: what they are.
    fn arrived(&mut self, what: &Path, files: &[PathBuf]) -> bool {
        use std::hash::{Hash, Hasher};
        let mut all: Vec<(&PathBuf, std::fs::Metadata)> = files.iter().filter_map(|p| Some((p, p.metadata().ok()?))).collect();
        all.sort_by_key(|(p, m)| (std::cmp::Reverse(touched(m)), p.as_path().to_path_buf()));
        let mut sum = std::hash::DefaultHasher::new();
        all.iter().for_each(|(p, m)| (p, stamp(m), touched(m)).hash(&mut sum));
        let sum = sum.finish();
        // (one that hasn't changed since the look before is done being written, whatever its clock says)
        let since = self.old.arriving.get(what).filter(|a| a.0 == sum).map_or(self.now, |a| a.1);
        let same_for = self.now.abs_diff(since) as i64;
        let quiet = all.first().is_none_or(|(_, m)| self.now - touched(m) > SETTLED) || same_for >= AGAIN.as_secs() as i64;
        let coming = |(p, m): &(&PathBuf, std::fs::Metadata)| {
            let partial = p.file_name().is_some_and(|n| is_partial(&n.to_string_lossy()));
            partial && self.now - touched(m) < GIVEN_UP
        };
        // (a copy that is slow, or waits, is the one that was written last)
        let done = quiet && !all.iter().any(coming) && !all.iter().take(20).any(|(p, _)| is_written_to(p));
        if !done {
            self.arriving.insert(what.to_path_buf(), (sum, since));
            self.look_again((same_for / 2).clamp(AGAIN.as_secs() as i64, ASK));
        }
        done
    }

    /// The files that belong to one that was found, or to a folder.
    fn belonging(&self, p: &Path) -> Vec<PathBuf> {
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
        if p.is_dir() {
            return tree(p);
        }
        if detect::is_program_name(&name(p)) {
            return tree(p.parent().unwrap_or(p));
        }
        if detect::is_of_folder(&name(p)) {
            return tree(p.parent().unwrap_or(p));
        }
        let mine = kin(&name(p));
        self.beside.iter().filter(|b| b.as_path() == p || !self.many || kin(&name(b)) == mine).cloned().collect()
    }

    /// The same for a game's folder, asked for only until it has.
    fn has_arrived(&mut self, dir: &Path) -> bool {
        let Ok(m) = dir.metadata() else { return false };
        let done = self.old.whole.get(dir) == Some(&stamp(&m)) || self.arrived(dir, &tree(dir));
        if done {
            self.whole.insert(dir.to_path_buf(), stamp(&m));
        }
        done
    }

    /// What a place is, opened only if it isn't what it was.
    fn place(&mut self, p: &Path, own: (u64, i64)) -> &Place {
        // (asked for already, on this same look)
        if self.places.get(p).is_some_and(|x| x.own == own) {
            return &self.places[p];
        }
        let before = self.old.places.get(p);
        let (parts, missing) = match before {
            Some(b) if b.own == own && !b.missing => (b.parts.clone(), false),
            _ if rank(p) < 2 => detect::parts(p),
            _ => Default::default(),
        };
        let whole = parts.iter().filter_map(|f| f.metadata().ok()).map(|m| stamp(&m)).fold(own, |a, b| (a.0 + b.0, a.1.max(b.1)));
        let new = match before {
            Some(b) if b.whole == whole && b.parts == parts && b.missing == missing && b.what != What::Fresh => b.clone(),
            _ => {
                let mut all = self.belonging(p);
                all.extend(parts.iter().cloned());
                let what = if self.arrived(p, &all) { (self.judge)(p, self.console) } else { What::Fresh };
                Place { what, own, whole, parts, missing, done: false, ids: Vec::new(), failed: None, extra: false }
            }
        };
        self.places.insert(p.to_path_buf(), new);
        &self.places[p]
    }

    fn folder(&mut self, dir: &Path, depth: u32, top: bool) -> Below {
        let mut below = Below::default();
        let Ok(list) = std::fs::read_dir(dir) else { return below };
        // a folder of many games, one of which this isn't
        let is_games = self.scope.games.as_deref() == Some(dir);
        let of_games = dir.parent().is_some_and(|up| self.scope.games.as_deref() == Some(up));
        if is_games {
            self.console = Some("");
        } else if let Some(c) = dir.file_name().filter(|_| of_games).and_then(gamesdir::named) {
            self.console = Some(c);
        }
        let of_console = of_games && self.console.is_some_and(|c| !c.is_empty());
        let programs_here = self.console.is_some_and(|c| PROGRAMS.contains(&c));
        // (as good as directly in the folder of games)
        let unknown = of_games && dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case(gamesdir::UNKNOWN));
        let top = top || is_games || of_console || unknown;
        self.dirs.push(dir.to_path_buf());
        let (mut folders, mut files): (Vec<PathBuf>, Vec<PathBuf>) = Default::default();
        for e in list.flatten() {
            if !self.left.take(depth) {
                self.more = true;
                break;
            }
            // (hidden ones, and what systems and copying programs keep beside files)
            let name = e.file_name().to_string_lossy().to_string();
            // (an original Xbox keeps a game's extra content and updates in folders with these names)
            let content = ["$c", "$u"].iter().any(|n| name.eq_ignore_ascii_case(n));
            if name.starts_with(['.', '$']) && !content || ["system volume information", "lost+found"].contains(&name.to_lowercase().as_str()) {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => folders.push(e.path()),
                // (a console's folder may be a link to where there is room for it)
                Ok(t) if t.is_symlink() && is_games && gamesdir::named(&e.file_name()).is_some() && self.leads_elsewhere(&e.path()) => folders.push(e.path()),
                Ok(_) => files.push(e.path()),
                _ => {}
            }
        }
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let has = |all: &[PathBuf], n: &str| all.iter().find(|p| name(p) == n).cloned();
        // another program's: Wine's drives, and Steam's games (which the library has from Steam)
        if has(&folders, "drive_c").is_some() || has(&folders, "steamapps").is_some() {
            return below;
        }
        // a PlayStation 3 game's folder, by the file that says so
        let marker = has(&folders, "ps3_game").map(|d| d.join("PARAM.SFO")).filter(|f| f.is_file()).or(has(&files, "ps3_disc.sfb"))
            .or(has(&files, "param.sfo").filter(|_| has(&folders, "usrdir").is_some()));
        if let Some(m) = marker.and_then(|m| m.metadata().ok()) {
            if matches!(self.place(dir, stamp(&m)).what, What::Game(_) | What::Fresh) {
                below.games = true;
                return below;
            }
        }
        // an unpacked Store package: one thing, whatever is in it
        if !is_games && !of_console && !programs_here && crate::store_games::is_package_folder(&files, &folders) {
            if !self.has_arrived(dir) {
                return below;
            }
            if let Ok(m) = dir.metadata() {
                if self.place(dir, stamp(&m)).what == What::Install {
                    below.install.push(dir.to_path_buf());
                    return below;
                }
            }
        }
        // (what is below a folder follows it in the map)
        let below_here = self.old.places.range::<Path, _>((Bound::Included(dir), Bound::Unbounded)).take_while(|(p, _)| p.starts_with(dir));
        self.many = top || { below_here }.any(|(p, x)| matches!(x.what, What::Game(_)) && p.parent() == Some(dir));
        self.beside = files.clone();
        files.sort_by_key(|p| (rank(p), !detect::is_program_name(&name(p)), p.clone()));
        // an Xbox game's folder: the rest in it is its own
        for p in files.iter().filter(|p| detect::is_program_name(&name(p))) {
            let Some(m) = p.metadata().ok().filter(|m| m.is_file()) else { continue };
            if matches!(self.place(p, stamp(&m)).what, What::Game(_) | What::Fresh) {
                // (the updates and extra content that are kept in it are looked for all the same)
                let console = self.console;
                for f in folders.iter().filter(|f| depth > 0 && ["updates", "dlc"].contains(&name(f).as_str())) {
                    self.folder(f, depth - 1, false);
                    self.console = console;
                }
                below.games = true;
                return below;
            }
        }
        // an adventure's or a Linux game's folder, which only what plays them knows
        let mut asks = !top && self.asks && !files.is_empty() && !programs_here;
        if let Some(m) = asks.then(|| dir.metadata().ok()).flatten() {
            // (one that has consoles' games is a collection)
            asks = !files.iter().any(|p| !has_ext(p, "bin") && !has_ext(p, "img") && p.extension().is_some() && detect::worth_opening(&name(p)) && matches!(p.metadata().map(|m| self.place(p, stamp(&m)).what.clone()), Ok(What::Game(_))));
            if asks {
                match self.place(dir, stamp(&m)).what {
                    What::Game(_) | What::Fresh => {
                        below.games = true;
                        return below;
                    }
                    What::Install => {
                        below.install.push(dir.to_path_buf());
                        return below;
                    }
                    _ => {}
                }
            }
        }
        let mut owned: HashSet<PathBuf> = HashSet::new();
        for p in &files {
            let n = name(p);
            if owned.contains(p) || detect::is_program_name(&n) {
                continue;
            }
            let installs = crate::android::is_game_file(p) || install::is_package_file(p) || crate::bundle::is_bundle(p);
            if !installs && !has_ext(p, "ccd") && !archives::is_archive(p) && !detect::worth_opening(&n) {
                continue;
            }
            let Some(m) = p.metadata().ok().filter(|m| m.is_file()) else { continue };
            let it = self.place(p, stamp(&m));
            match it.what {
                What::Nothing => continue,
                What::Game(_) => below.games = true,
                What::Install => below.install.push(p.clone()),
                _ => {}
            }
            owned.extend(it.parts.iter().cloned());
        }
        // (a track looked at before its .cue came belongs to it now)
        for p in &owned {
            self.places.remove(p);
        }
        let console = self.console;
        for f in folders.iter().filter(|f| !has_ext(f, "data")) {
            if depth == 0 {
                self.more = true;
                break;
            }
            if self.own.contains(f) || self.scope.skip.contains(f) || gamesdir::is_passed_over(f) && self.scope.mine.as_deref() != Some(f) {
                continue;
            }
            let mut b = self.folder(f, depth - 1, false);
            self.console = console;
            // a folder with a program in it, put where such games go
            if let (true, true, false, [only]) = (of_console, programs_here, b.games, b.install.as_slice()) {
                if let (Ok(m), Ok(own), true) = (f.metadata(), only.metadata(), only.is_dir()) {
                    let both = (stamp(&m).0 + stamp(&own).0, stamp(&m).1.max(stamp(&own).1));
                    match self.place(f, both).what {
                        What::Game(_) => b = Below { games: true, ..Default::default() },
                        What::Fresh => b.install.clear(),
                        _ => b.install = vec![f.clone()],
                    }
                }
            }
            // (what is in one console's folder says nothing about what is beside it)
            below.games |= b.games && !(is_games && f.file_name().and_then(gamesdir::named).is_some());
            below.install.extend(b.install);
        }
        let mut programs: Vec<&PathBuf> = files.iter().filter(|p| is_exe(&name(p)) && !name(p).starts_with("unins")).collect();
        if top || below.games {
            // (each for itself)
            self.many = true;
            self.beside = files.clone();
            programs.retain(|p| {
                let known = p.metadata().ok().map(|m| stamp(&m));
                let done = known.is_some() && self.old.whole.get(*p) == known.as_ref() || self.arrived(p, &self.belonging(p));
                if let Some(k) = known.filter(|_| done) {
                    self.whole.insert(p.to_path_buf(), k);
                }
                done
            });
        } else if !programs.is_empty() && !self.has_arrived(dir) {
            programs.clear();
        }
        let installers: Vec<&PathBuf> = programs.iter().copied().filter(|p| wingames::looks_like_installer(p)).collect();
        // (setup.exe says nothing; setup_a_name_1.2.exe is a game's own)
        let named = |p: &Path| p.file_stem().is_some_and(|s| s.len() > 9);
        if top || below.games {
            // a program beside consoles' games is a tool; without them it is a game
            let some = if below.games { &installers } else { &programs };
            below.install.extend(some.iter().filter(|p| wingames::looks_like_installer(p) || !wingames::is_helper(p)).map(|p| p.to_path_buf()));
        } else if installers.len() + below.install.len() > 1 && !installers.is_empty() && installers.len() == programs.len() && installers.iter().all(|p| named(p)) {
            below.install.extend(installers.into_iter().cloned());
        } else if !programs.is_empty() {
            // a game's folder: what else is in it is its own
            below.install = vec![dir.to_path_buf()];
        }
        below
    }
}

impl Walk<'_> {
    /// Whether a link leads out of the folder of games, to one that isn't looked through already.
    fn leads_elsewhere(&self, link: &Path) -> bool {
        let (Ok(to), Some(games)) = (link.canonicalize(), &self.scope.games) else { return false };
        to.is_dir() && !to.starts_with(games) && !games.starts_with(&to) && !self.scope.skip.iter().any(|s| to.starts_with(s) || s.starts_with(&to)) && !self.dirs.contains(&to)
    }
}

/// The folder can't be read, or is where a disk would be.
struct Away;

struct Looked {
    dirs: Vec<PathBuf>,
    /// Something is still arriving: look again after so many seconds.
    again: Option<i64>,
}

fn look(mem: &mut Memory, root: &Path, now: i64, scope: &Scope, judge: &mut dyn FnMut(&Path, Option<&str>) -> What) -> Result<Looked, Away> {
    let real = root.canonicalize().map_err(|_| Away)?;
    let device = real.metadata().map_err(|_| Away)?.dev();
    let empty = std::fs::read_dir(&real).map_err(|_| Away)?.next().is_none();
    if empty && !mem.places.is_empty() && mem.device != device {
        return Err(Away);
    }
    if mem.edition != edition() {
        // (what the library did with them stays known)
        // (except for extra content that was taken for a game, and the game it may have been taken for)
        let wrong: HashSet<String> = mem.places.iter().filter(|(at, p)| p.done && !p.ids.is_empty() && detect::content_of(at).is_some()).flat_map(|(_, p)| p.ids.clone()).collect();
        mem.places.values_mut().filter(|p| !p.done || p.ids.iter().any(|id| wrong.contains(id))).for_each(|p| p.what = What::Fresh);
        mem.edition = edition();
    }
    let own = [paths::gui_data(), paths::uwp_data()].iter().filter_map(|p| p.canonicalize().ok()).collect();
    let mut w = Walk { old: mem, judge, scope, now, places: BTreeMap::new(), dirs: Vec::new(), left: detect::Left::all(), more: false, again: None, arriving: BTreeMap::new(),
                       whole: BTreeMap::new(), beside: Vec::new(), many: true, console: None, asks: edition() & 3 != 0, own };
    let below = w.folder(&real, DEEPEST, true);
    let (places, dirs, again, more, arriving, whole) = (w.places, w.dirs, w.again, w.more, w.arriving, w.whole);
    // (a disk that went away in the middle of it)
    if real.metadata().map_or(true, |m| m.dev() != device) {
        return Err(Away);
    }
    *mem = Memory { edition: edition(), root: real, device, places, arriving, whole, install: below.install, more, copies: std::mem::take(&mut mem.copies) };
    Ok(Looked { dirs, again })
}

// ------------------------------------------------------------------------------------------------- the player's choices

/// A game the player took out of the library, or things of the list they don't want to see.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Kept {
    /// (console's key, what the game is called by, its name). For one of Windows (`WIN`) or a Store app (`STORE`) it is
    /// called by where it is.
    pub removed: BTreeSet<(String, String, String)>,
    pub hidden: BTreeSet<PathBuf>,
    /// Store games that were installed by themselves, or tried to be, with their version: never by themselves again.
    pub tried: BTreeMap<PathBuf, String>,
    /// Those there was no room for, which has been said.
    pub no_room: BTreeSet<PathBuf>,
}

pub const STORE: &str = "store:";

static KEPT: Mutex<()> = Mutex::new(());

fn dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("pogue-folders-{}", std::process::id()));
    }
    paths::gui_data().join("folders")
}

impl Kept {
    pub fn load() -> Kept {
        read_json(&dir().join("kept.json"))
    }
    pub fn change(f: impl FnOnce(&mut Kept)) {
        let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let before = Kept::load();
        let mut k = before.clone();
        f(&mut k);
        if k != before {
            let _ = write_json(&dir().join("kept.json"), &k);
        }
    }
    /// A game's program or package stays where it was, and the game is out of the library.
    pub fn removed(key: &str, at: &Path, title: &str) {
        let s = crate::settings::Settings::load();
        let mut looked = s.library_folders.clone();
        looked.extend(s.watch_games_folder.then(|| s.games_dir()));
        // (its disk may be away: it doesn't bring the game back either)
        let lead = real(&looked.iter().cloned().chain([at.to_path_buf()]).collect::<Vec<_>>());
        let to = |p: &Path| lead.get(p).map_or_else(|| p.to_path_buf(), |r| r.0.clone());
        let at = to(at);
        if looked.iter().any(|d| at.starts_with(d) || at.starts_with(to(d))) {
            Kept::change(|k| {
                k.removed.insert((key.into(), at.to_string_lossy().into(), title.into()));
            });
        }
    }
    /// It is in the library again.
    pub fn back(key: &str, at: &Path) {
        let at = at.canonicalize().unwrap_or_else(|_| at.to_path_buf());
        Kept::change(|k| k.removed.retain(|r| r.0 != key || Path::new(&r.1) != at));
    }
    pub fn has(&self, console: &str, key: &str) -> bool {
        self.removed.iter().any(|r| r.0 == console && r.1 == key)
    }
}

/// The folders that are away, for the others' threads, with where they lead.
static AWAY: Mutex<BTreeMap<PathBuf, Vec<PathBuf>>> = Mutex::new(BTreeMap::new());

/// Whether this is in a library folder whose disk is away.
pub fn is_away(path: &Path) -> bool {
    AWAY.lock().unwrap_or_else(|e| e.into_inner()).values().flatten().any(|root| path.starts_with(root))
}

/// Whether a game's file is there. The answer about it is waited for, as its disk may be asleep: that is asked by others.
pub fn is_there(id: &str, path: &Path) -> bool {
    let since = Instant::now();
    while playable::is_asked_for(id) && since.elapsed() < Duration::from_secs(30) {
        if playable::is_asked_by_folder(id) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // (one that was added just now isn't known yet)
    !is_away(path) && playable::is_there(id, path).unwrap_or_else(|| reach::ask(path, reach::How::patient(), Path::exists) == Ok(true))
}

// ---------------------------------------------------------------------------------------------------------- the threads

/// A folder that is being kept an eye on. Letting go of it ends that.
pub struct Watched {
    pub root: PathBuf,
    /// It is being looked through because the player asked.
    looking: std::sync::Arc<std::sync::atomic::AtomicBool>,
    say: Sender<Say>,
    wake: UnixStream,
    pub status: Status,
}

impl Watched {
    /// `tell` gets this folder and its status after each look that changed it.
    /// `asked`: also of each look that was asked for.
    pub fn new(root: PathBuf, tell: impl Fn(PathBuf, Status) + Send + 'static) -> std::io::Result<Watched> {
        let (say, heard) = channel();
        let (wake, woken) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        woken.set_nonblocking(true)?;
        let at = root.clone();
        let looking = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let l = looking.clone();
        std::thread::Builder::new().name("folder".into()).spawn(move || Eye::new(at, heard, woken, l).watch(tell))?;
        Ok(Watched { root, looking, say, wake, status: Status::default() })
    }
    fn say(&self, what: Say) {
        let _ = self.say.send(what);
        // (when it is full, enough was said to wake it)
        let _ = (&self.wake).write(&[1]);
    }
    /// `by_player`: also at a share that is only mounted when it is asked for.
    pub fn look(&self, by_player: bool) {
        self.looking.store(true, SeqCst);
        self.say(Say::Look(by_player));
    }
    pub fn is_looking(&self) -> bool {
        self.looking.load(SeqCst)
    }
    pub fn took(&self, t: Took) {
        self.say(Say::Took(t));
    }
    pub fn forgot(&self) {
        self.say(Say::Forgot);
    }
}

/// What a folder's thread has.
struct Eye {
    root: PathBuf,
    heard: Receiver<Say>,
    woken: UnixStream,
    mem: Memory,
    changes: Option<Changes>,
    network: bool,
    looking: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The next question to its disk is the player's.
    by_player: bool,
    /// It is on a share that isn't mounted because nobody asks for it: its games are as they were.
    asleep: bool,
}

fn memory_file(root: &Path) -> PathBuf {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(root.as_os_str().as_encoded_bytes());
    dir().join(format!("{}.json", hash[..8].iter().map(|b| format!("{b:02x}")).collect::<String>()))
}

/// A folder the player doesn't want any more.
pub fn forget(root: &Path) {
    let _ = std::fs::remove_file(memory_file(root));
}

/// What the library's Windows games and Store apps are made of (their programs, discs and packages), with where that leads and
/// whether it is a folder: nothing of what isn't there, or on a disk that doesn't answer.
fn used() -> Vec<(PathBuf, Option<(PathBuf, bool)>)> {
    let mut all = Vec::new();
    for g in wingames::load_all() {
        all.extend(wingames::cd_images(&g));
        all.extend(g.os.iter().map(|o| o.disk.clone()));
        all.push(g.exe);
    }
    if !cfg!(test) {
        for home in std::iter::once(None).chain(crate::apps::version_homes().into_iter().map(Some)) {
            let d = crate::uwp::Data::of(home.as_deref());
            all.extend(d.list().iter().filter_map(|n| d.read_source(n)).map(|s| s.pkg_dir));
        }
        all.extend(crate::apps::Cached::load().uwp.into_iter().flat_map(|a| a.source.into_iter().chain(a.versions.into_iter().map(|v| v.source))));
    }
    all.retain(|p| p.is_absolute());
    let mut real = real(&all);
    all.into_iter().map(|p| { let r = real.remove(&p); (p, r) }).collect()
}

/// Where these lead, and whether that is a folder.
fn real(all: &[PathBuf]) -> HashMap<PathBuf, (PathBuf, bool)> {
    let mut found = HashMap::new();
    reach::each(all, reach::How::patient(), |_, p| p.canonicalize().ok().map(|p| { let d = p.is_dir(); (p, d) }), |p, r| found.extend(r.ok().flatten().map(|r| (p, r))));
    found
}

/// What is looked at in a folder, as it is now.
fn scope(root: &Path) -> Scope {
    if cfg!(test) {
        return Scope::default();
    }
    let s = crate::settings::Settings::load();
    let shared = gamesdir::shared_of(&s);
    let ask: Vec<PathBuf> = s.library_folders.iter().chain(&shared).cloned().chain([root.to_path_buf(), s.games_dir()]).collect();
    let lead = real(&ask);
    let to = |p: &Path| lead.get(p).map(|r| r.0.clone());
    let me = to(root);
    let mut skip: HashSet<PathBuf> = s.library_folders.iter().filter_map(|p| to(p)).filter(|p| Some(p) != me.as_ref()).collect();
    // (a game's own folder has thousands of files)
    for (p, lead) in used() {
        let is_dir = lead.as_ref().is_some_and(|l| l.1);
        let its = |p: PathBuf| if is_dir { Some(p) } else { p.parent().map(Path::to_path_buf) };
        skip.extend(lead.map(|l| l.0).into_iter().chain([p]).filter_map(its));
    }
    for d in shared.iter().filter_map(|p| to(p)).chain(me.clone()) {
        skip.remove(&d);
    }
    let games = to(&s.games_dir());
    let mine = games.clone();
    #[cfg(feature = "dev")]
    let games = if crate::dev::is_test_games(root) { me } else { games };
    Scope { games, mine, skip }
}

pub fn is_playing() -> bool {
    !cfg!(test) && !play::all_alive().is_empty()
}

fn is_being_put() -> bool {
    !cfg!(test) && gamesdir::is_being_put()
}

/// The library's own games whose files the player keeps: their ids and where they are.
pub fn library() -> Vec<(String, PathBuf)> {
    let consoles = Console::ALL.into_iter().flat_map(|c| c.places());
    consoles.chain(wingames::load_all().into_iter().map(|g| (format!("win:{}", g.id), g.exe))).collect()
}

impl Eye {
    fn new(root: PathBuf, heard: Receiver<Say>, woken: UnixStream, looking: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Eye {
        let mem: Memory = read_json(&memory_file(&root));
        Eye { root, heard, woken, mem, changes: Changes::new(), network: false, looking, by_player: false, asleep: false }
    }

    fn watch(mut self, tell: impl Fn(PathBuf, Status)) {
        let mut told = None;
        let mut first = true;
        let mut unread = false;
        loop {
            let before = self.mem.clone();
            let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            // (a damaged file must not end the thread)
            let mut careful = |p: &Path, console: Option<&str>| std::panic::catch_unwind(|| judge(p, console)).unwrap_or(What::Nothing);
            let asked = self.looking.load(SeqCst);
            // (also at the start: what couldn't be added may have been the disk being full, or a runner that wasn't here)
            if std::mem::take(&mut first) || asked {
                self.mem.places.values_mut().filter(|p| p.failed.is_some()).for_each(|p| (p.done, p.failed) = (false, None));
            }
            // what Pogue puts there itself is added by what puts it there
            let looked = if is_being_put() {
                None
            } else {
                // (one that doesn't answer isn't there)
                let looked = match self.device() {
                    Some(_) => look(&mut self.mem, &self.root, now, &scope(&self.root), &mut careful),
                    None => Err(Away),
                };
                if is_being_put() {
                    self.mem = before.clone();
                    None
                } else {
                    Some(looked)
                }
            };
            let Some(looked) = looked else {
                // (its orders wait in their channel)
                if !self.wait_for_others() {
                    return;
                }
                unread = true;
                continue;
            };
            let mut again = None;
            match &looked {
                Ok(l) => {
                    self.network = is_network(&self.mem.root) || !self.changes.as_mut().is_some_and(|c| c.follow(&l.dirs));
                    again = Some(match l.again {
                        Some(s) => Duration::from_secs(s as u64),
                        None if self.network => NETWORK,
                        None => SELDOM,
                    });
                }
                Err(Away) => {
                    if let Some(c) = &mut self.changes {
                        c.follow(&[]);
                    }
                }
            }
            let mut again = again.map(|a| Instant::now() + a);
            if asked {
                self.looking.store(false, SeqCst);
                told = None;
            }
            let mut here = looked.is_ok();
            // (written first: what was told of is known after a crash too)
            if self.mem != before {
                self.save();
            }
            self.tell(here, &mut told, &tell);
            // until something changes (not while a game is played: that has the computer to itself)
            let mut due = false;
            loop {
                if due && !is_playing() {
                    break;
                }
                let wait = {
                    let most = if here { THERE } else { BACK };
                    again.map_or(most, |a| a.saturating_duration_since(Instant::now()).min(most))
                };
                let (woken, changed) = self.wait(if unread { Duration::ZERO } else { wait });
                let woken = std::mem::take(&mut unread) || woken;
                if woken {
                    let (mut look, mut heard) = (false, false);
                    loop {
                        match self.heard.try_recv() {
                            Ok(Say::Look(by_player)) => {
                                look = true;
                                self.by_player |= by_player;
                            }
                            Ok(Say::Took(t)) => {
                                if let Some(p) = self.mem.places.get_mut(&t.place) {
                                    heard = true;
                                    (p.done, p.ids, p.failed, p.extra) = (true, t.ids, t.failed, t.extra);
                                }
                            }
                            Ok(Say::Forgot) => {
                                heard = true;
                                let there: HashSet<String> = library().into_iter().map(|g| g.0).collect();
                                for p in self.mem.places.values_mut().filter(|p| p.done && !p.ids.iter().any(|i| there.contains(i))) {
                                    p.done = false;
                                }
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => break,
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                        }
                    }
                    if heard {
                        self.save();
                        self.tell(here, &mut told, &tell);
                    }
                    if look {
                        break;
                    }
                }
                if changed {
                    // (a copy of many files is over when it has been quiet)
                    let since = Instant::now();
                    loop {
                        // (what is said meanwhile is read after the next look)
                        let (woken, more) = self.wait(QUIET);
                        unread |= woken;
                        if !more || since.elapsed() >= Duration::from_secs(30) {
                            break;
                        }
                    }
                    (due, again) = (true, None);
                    continue;
                }
                if again.is_some_and(|a| a <= Instant::now()) {
                    (due, again) = (true, None);
                    continue;
                }
                let device = self.device();
                if here && device != Some(self.mem.device) || !here && device.is_some_and(|d| d == self.mem.device || self.has_something()) {
                    break;
                }
                here = here && device.is_some();
            }
        }
    }

    /// Until nobody puts games into the folders any more. False: the window has let go of this one.
    fn wait_for_others(&mut self) -> bool {
        loop {
            // (whoever let go of it has closed the other end)
            if matches!((&self.woken).read(&mut [0u8; 1]), Ok(0)) {
                return false;
            }
            if !is_being_put() {
                return true;
            }
            self.wait(BACK);
        }
    }

    /// The device it is on, if it is there.
    fn device(&mut self) -> Option<u64> {
        let how = if std::mem::take(&mut self.by_player) { reach::How::by_player() } else { reach::How::patient() };
        let device = reach::device(&self.root, how);
        self.asleep = device == Err(reach::Not::Asleep);
        device.ok().flatten()
    }

    fn has_something(&self) -> bool {
        std::fs::read_dir(&self.root).is_ok_and(|mut d| d.next().is_some())
    }

    fn save(&self) {
        let _ = write_json(&memory_file(&self.root), &self.mem);
    }

    /// Until something is said or changes, or this much time is over.
    fn wait(&mut self, most: Duration) -> (bool, bool) {
        let fd = self.changes.as_ref().map_or(-1, |c| c.fd.as_raw_fd());
        let mut fds = [self.woken.as_raw_fd(), fd].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // (a negative one is left out)
        unsafe { libc::poll(fds.as_mut_ptr(), 2, most.as_millis() as i32 + 1) };
        let woken = fds[0].revents != 0;
        if woken {
            let mut b = [0u8; 256];
            while self.woken.read(&mut b).is_ok_and(|n| n == b.len()) {}
        }
        (woken, fds[1].revents != 0 && self.changes.as_mut().is_some_and(|c| c.any()))
    }

    fn tell(&mut self, here: bool, told: &mut Option<Status>, tell: &impl Fn(PathBuf, Status)) {
        let s = self.status(here);
        if told.as_ref() != Some(&s) {
            *told = Some(s.clone());
            tell(self.root.clone(), s);
        }
    }

    fn status(&mut self, here: bool) -> Status {
        let real = self.mem.root.clone();
        let library = library();
        let paths: HashMap<&str, &PathBuf> = library.iter().map(|g| (g.0.as_str(), &g.1)).collect();
        // (a game may be known by the folder's own name, or by where that leads)
        let names: Vec<PathBuf> = [self.root.clone(), reach::Links::now().lead(&self.root), real.clone()].into_iter().filter(|p| !p.as_os_str().is_empty()).collect();
        let is_in = |p: &PathBuf| names.iter().any(|n| p.starts_with(n));
        // (one of them may be a link to another disk)
        let mut found = HashMap::new();
        if here {
            let (mounts, names) = (reach::now(), names.clone());
            let away = move |p: &Path| !names.iter().any(|n| p.starts_with(n)) && playable::is_away(p, &mounts, None, &[]);
            let all: Vec<PathBuf> = library.iter().map(|g| g.1.clone()).filter(is_in).collect();
            reach::each(&all, reach::How::patient(), move |_, to| playable::look(to, &away), |p, a| { found.insert(p, a); });
        }
        let away = if self.asleep { Err(reach::Not::Asleep) } else { Ok(playable::Answer::Not(playable::Why::Away)) };
        let inside: Vec<(String, Result<playable::Answer, reach::Not>)> = library.iter().filter(|g| is_in(&g.1)).map(|(id, p)| (id.clone(), found.get(p).copied().unwrap_or(away))).collect();
        let missing: HashSet<String> = inside.iter().filter(|g| matches!(g.1, Ok(playable::Answer::Not(_)) | Err(reach::Not::Silent))).map(|g| g.0.clone()).collect();
        {
            let mut away = AWAY.lock().unwrap_or_else(|e| e.into_inner());
            if here || self.asleep { away.remove(&self.root) } else { away.insert(self.root.clone(), names.clone()) };
        }
        playable::folder_answered(&inside);
        if here {
            // a game whose file is gone, and of which there is another one here
            for (path, p) in self.mem.places.iter_mut().filter(|(_, p)| p.done && p.failed.is_none()) {
                let lost = |id: &String| paths.get(id.as_str()).is_some_and(|p| *p != path && !p.starts_with(path) && !is_there(id, p));
                if p.ids.iter().any(lost) {
                    p.done = false;
                }
            }
            // what an older runner couldn't tell from a copy of a game may be a disc with content for it
            if let Some(now) = Console::Xbox360.version().filter(|v| *v != self.mem.copies) {
                let games = Console::Xbox360.places_of_discs();
                for (path, p) in self.mem.places.iter_mut().filter(|(_, p)| p.done && p.failed.is_none()) {
                    p.done = !p.ids.iter().any(|id| games.get(id).is_some_and(|discs| !discs.iter().any(|d| d.starts_with(path))));
                }
                self.mem.copies = now;
            }
        }
        let is = |p: &Place| match &p.what {
            What::Game(c) => Some(c.clone()),
            _ => None,
        };
        // (what is in the library already isn't offered)
        let there: Vec<PathBuf> = used().into_iter().flat_map(|(p, l)| l.map(|l| l.0).into_iter().chain([p])).collect();
        // (nor what was taken out of it)
        let out: Vec<PathBuf> = Kept::load().removed.into_iter().filter(|r| [WIN, STORE].contains(&r.0.as_str())).map(|r| r.1.into()).collect();
        let is_known = |f: &Path| there.iter().any(|t| t.starts_with(f)) || out.iter().any(|t| t.starts_with(f) && t.exists());
        let set_up = library.iter().filter(|g| g.0.starts_with("win:") && is_in(&g.1)
            && !self.mem.places.iter().any(|(p, x)| matches!(x.what, What::Game(_)) && g.1.starts_with(p))).count();
        Status {
            here: Some(here),
            games: self.mem.places.iter().filter(|(_, p)| here && !p.done).filter_map(|(f, p)| Some((f.clone(), is(p)?))).collect(),
            bios: self.mem.places.iter().filter(|(_, p)| here && p.what == What::Bios).map(|(f, _)| f.clone()).collect(),
            install: self.mem.install.iter().filter(|f| here && !is_known(f)).cloned().collect(),
            missing,
            failed: self.mem.places.iter().filter_map(|(f, p)| Some((f.clone(), match &p.what {
                What::Damaged => t!("this disc image is damaged or incomplete, or has no game").into(),
                _ => p.failed.clone()?,
            }))).collect(),
            // (updates and extra content are no games)
            count: self.mem.places.values().filter(|p| is(p).is_some() && p.failed.is_none() && !p.extra).count() + set_up,
            more: self.mem.more,
            network: self.network,
        }
    }
}

impl Drop for Eye {
    fn drop(&mut self) {
        AWAY.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.root);
    }
}

/// Changes in it made elsewhere aren't told of here.
fn is_network(p: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()) else { return true };
    let mut s: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut s) } != 0 {
        return true;
    }
    // NFS, SMB in its three kinds, FUSE (sshfs and others), 9P, AFS, Ceph
    [0x6969, 0x517B, 0xFF53_4D42, 0xFE53_4D42, 0x6573_5546, 0x0102_1997, 0x5346_414F, 0x00C3_6400].contains(&(s.f_type as u32))
}

/// What the system tells of changes in folders of this computer (inotify).
struct Changes {
    fd: std::os::fd::OwnedFd,
    dirs: BTreeMap<PathBuf, i32>,
}

impl Changes {
    fn new() -> Option<Changes> {
        use std::os::fd::FromRawFd;
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        (fd >= 0).then(|| Changes { fd: unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) }, dirs: BTreeMap::new() })
    }

    /// Be told of changes in these, and in no others. False when the system has no room for that many.
    fn follow(&mut self, dirs: &[PathBuf]) -> bool {
        let wanted: BTreeSet<&PathBuf> = dirs.iter().collect();
        self.dirs.retain(|d, w| {
            let keep = wanted.contains(d);
            if !keep {
                unsafe { libc::inotify_rm_watch(self.fd.as_raw_fd(), *w) };
            }
            keep
        });
        let what = libc::IN_CREATE | libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_DELETE | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF | libc::IN_ONLYDIR;
        for d in dirs {
            // (asked for again too: a folder removed and made anew has lost its own)
            let Ok(c) = std::ffi::CString::new(d.as_os_str().as_encoded_bytes()) else { continue };
            let w = unsafe { libc::inotify_add_watch(self.fd.as_raw_fd(), c.as_ptr(), what) };
            if w < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOSPC) {
                    return false;
                }
                continue;
            }
            self.dirs.insert(d.clone(), w);
        }
        true
    }

    /// Whether there was a change: everything told of is read.
    fn any(&mut self) -> bool {
        let mut b = [0u8; 8192];
        let mut some = false;
        loop {
            let n = unsafe { libc::read(self.fd.as_raw_fd(), b.as_mut_ptr().cast(), b.len()) };
            if n <= 0 {
                return some;
            }
            // (that one isn't followed any more is told too)
            let mut at = 0;
            while at + 16 <= n as usize {
                let mask = u32::from_ne_bytes(b[at + 4..at + 8].try_into().unwrap_or_default());
                some |= mask != libc::IN_IGNORED;
                at += 16 + u32::from_ne_bytes(b[at + 12..at + 16].try_into().unwrap_or_default()) as usize;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("pogue-library-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d.canonicalize().unwrap())
        }
        fn write(&self, name: &str, what: &[u8]) -> PathBuf {
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, what).unwrap();
            closed(&p);
            p
        }
    }
    /// Until nobody writes to a file that was closed here: what other tests start has it too, until it is their program.
    fn closed(p: &Path) {
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while is_written_to(p) {
            assert!(std::time::Instant::now() < end, "{} stays open", p.display());
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn now() -> i64 {
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() as i64
    }

    /// A look, `later` seconds from now, and the files it opened.
    fn looked(mem: &mut Memory, d: &Path, later: i64) -> Result<(bool, Vec<PathBuf>), Away> {
        let opened = RefCell::new(Vec::new());
        let l = look(mem, d, now() + later, &Scope::default(), &mut |p, c| {
            opened.borrow_mut().push(p.to_path_buf());
            judge(p, c)
        })?;
        Ok((l.again.is_some(), opened.into_inner()))
    }

    fn games(m: &Memory) -> Vec<(&Path, &str)> {
        m.places.iter().filter_map(|(p, x)| match &x.what {
            What::Game(c) => Some((p.as_path(), c.as_str())),
            _ => None,
        }).collect()
    }

    const PS1: &[u8] = include_bytes!("testdata/psx.chd");
    const PS2: &[u8] = include_bytes!("testdata/ps2.chd");

    #[test]
    fn found_once_and_opened_once() {
        let d = Dir::new("once");
        let (a, b) = (d.write("one/a.chd", PS1), d.write("b.CHD", PS2));
        d.write("notes.txt", b"nothing");
        let broken = d.write("broken.iso", b"nothing of anyone's");
        d.write(".hidden/c.chd", PS1);
        let xbe = d.write("Xbox/Game/default.xbe", b"XBEH and the rest");
        d.write("Xbox/Game/media/x.iso", PS1);
        let mut m = Memory::default();
        let (fresh, opened) = looked(&mut m, &d.0, 1000).ok().unwrap();
        assert!(!fresh && opened.len() == 4 && opened.contains(&broken), "{opened:?}");
        assert_eq!(games(&m), [(xbe.as_path(), "xbox"), (b.as_path(), "ps2"), (a.as_path(), "psx")]);
        // nothing changed: nothing is opened
        assert_eq!(looked(&mut m, &d.0, 2000).ok().unwrap().1, Vec::<PathBuf>::new());
        // one was moved, and only that one is looked at
        let c = d.0.join("moved.chd");
        std::fs::rename(&a, &c).unwrap();
        assert_eq!(looked(&mut m, &d.0, 3000).ok().unwrap().1, [c.clone()]);
        assert!(m.places.contains_key(&c) && !m.places.contains_key(&a));
        // what the library did is kept
        m.places.get_mut(&c).unwrap().done = true;
        looked(&mut m, &d.0, 4000).ok().unwrap();
        assert!(m.places[&c].done);
    }

    #[test]
    fn what_is_beside_consoles_games() {
        let d = Dir::new("beside");
        d.write("Consoles/a.chd", PS1);
        let mut update = b"LIVE".to_vec();
        update.resize(0x344, 0);
        update.extend([0, 0xB, 0, 0]);
        d.write("Consoles/more/TU_1.00000000000G1", &update);
        let (apk, exe) = (d.write("Phone/A game.apk", b"PK"), d.write("PC/Kites/Kites.exe", b"MZ"));
        let mut zip = zip::ZipWriter::new(std::fs::File::create(d.0.join("Consoles/b.zip")).unwrap());
        zip.start_file("x/TU_1.00000000000G2", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&update).unwrap();
        zip.finish().unwrap();
        d.write("Consoles/notes.txt", b"nothing");
        let (mut more, asked) = beside_consoles(&d.0);
        more.sort();
        assert_eq!((more, asked), (vec![d.0.join("Consoles/b.zip"), exe.parent().unwrap().to_path_buf(), apk], vec![]));
        // a game's own folder has nothing else
        d.write("Box/default.xbe", b"XBEH and the rest");
        d.write("Box/tool.exe", b"MZ");
        assert_eq!(beside_consoles(&d.0.join("Box")), (vec![], vec![]));
        // in a library folder, an update is its console's
        let mut m = Memory::default();
        looked(&mut m, &d.0.join("Consoles"), 1000).ok().unwrap();
        assert_eq!(games(&m), [(d.0.join("Consoles/a.chd").as_path(), "psx"), (d.0.join("Consoles/more/TU_1.00000000000G1").as_path(), "xbox360")]);
        assert_eq!(m.install, [d.0.join("Consoles/b.zip")]);
    }

    #[test]
    fn a_file_still_being_written_waits() {
        let d = Dir::new("written");
        let p = d.write("a.chd", &PS1[..200]);
        let mut m = Memory::default();
        assert_eq!(looked(&mut m, &d.0, 0).ok().unwrap(), (true, vec![]));
        assert_eq!(m.places[&p].what, What::Fresh);
        d.write("a.chd", PS1);
        assert_eq!(looked(&mut m, &d.0, 0).ok().unwrap(), (true, vec![]));
        // the same twice: whole, even if its clock is ahead of this one's
        assert_eq!(looked(&mut m, &d.0, -5000).ok().unwrap(), (false, vec![p.clone()]));
        assert_eq!(games(&m), [(p.as_path(), "psx")]);
        // an installer too
        d.write("setup_a_game_1.0.exe", b"MZ");
        assert!(looked(&mut m, &d.0, 0).ok().unwrap().0 && m.install.is_empty());
        assert!(!looked(&mut m, &d.0, 1000).ok().unwrap().0 && m.install.len() == 1);
    }

    #[test]
    fn a_copy_under_way() {
        let d = Dir::new("copy");
        let mut m = Memory::default();
        // as long as somebody has it open to write to it, however long nothing came
        let p = d.write("Slow/a.chd", PS1);
        let open = std::fs::File::options().append(true).open(&p).unwrap();
        for later in [0, 20, 1000, 5000] {
            assert_eq!(looked(&mut m, &d.0, later).ok().unwrap(), (true, vec![]), "{later}");
        }
        drop(open);
        closed(&p);
        assert_eq!(looked(&mut m, &d.0, 5020).ok().unwrap(), (false, vec![p.clone()]));
        // two looks one after the other say nothing yet: the player asks for them
        let q = d.write("b.chd", PS2);
        for later in [0, 1, 2, 3] {
            assert_eq!(looked(&mut m, &d.0, later).ok().unwrap(), (true, vec![]), "{later}");
        }
        assert_eq!(looked(&mut m, &d.0, 12).ok().unwrap(), (false, vec![q]));
        // a copy with the date of what it was copied from
        let old = d.write("c.chd", PS2);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)).unwrap();
        closed(&old);
        assert_eq!(looked(&mut m, &d.0, 0).ok().unwrap(), (true, vec![]));
        assert_eq!(looked(&mut m, &d.0, 10).ok().unwrap().1, [old]);
        // a download's own name, and the file it will be
        d.write("d.chd", PS2);
        let part = d.write("d.chd.part", b"");
        assert_eq!(looked(&mut m, &d.0, 100).ok().unwrap(), (true, vec![]));
        std::fs::remove_file(&part).unwrap();
        assert_eq!(looked(&mut m, &d.0, 200).ok().unwrap().1.len(), 1);
        // one given up long ago keeps nothing waiting
        d.write("e.chd.part", b"");
        d.write("e.chd", PS1);
        assert_eq!(looked(&mut m, &d.0, 2000).ok().unwrap().1.len(), 1);
    }

    /// What belongs together comes together.
    #[test]
    fn a_folder_arrives_as_a_whole() {
        let d = Dir::new("whole");
        let mut m = Memory::default();
        let xbe = d.write("Kites/default.xbe", b"XBEH and the rest");
        let slow = d.write("Kites/media/deep/a.bin", b"1");
        let track = d.write("Discs/Boats (Track 1).chd", PS1);
        let other = d.write("Discs/Boats.cue", b"");
        let (a, b) = (std::fs::File::options().append(true).open(&slow).unwrap(), std::fs::File::options().append(true).open(&other).unwrap());
        assert_eq!(looked(&mut m, &d.0, 1000).ok().unwrap(), (true, vec![]));
        drop(b);
        closed(&other);
        assert_eq!(looked(&mut m, &d.0, 1000).ok().unwrap(), (true, vec![other, track]));
        drop(a);
        closed(&slow);
        assert_eq!(looked(&mut m, &d.0, 1000).ok().unwrap(), (false, vec![xbe]));
        // a program's folder is no game to install before
        let exe = d.write("Shop/Game/game.exe", b"MZ");
        let pak = d.write("Shop/Game/data/big.pak", b"1");
        let open = std::fs::File::options().append(true).open(&pak).unwrap();
        assert!(looked(&mut m, &d.0, 1000).ok().unwrap().0 && m.install.is_empty());
        drop(open);
        closed(&pak);
        assert!(!looked(&mut m, &d.0, 1000).ok().unwrap().0 && m.install == [exe.parent().unwrap()]);
        assert_eq!((kin("Kites (Disc 1).cue"), kin("Kites disc 2.bin"), kin("KITES.iso.part")), ("kites".into(), "kites".into(), "kites".into()));
    }

    /// The folder for new games, with one for each console in it.
    #[test]
    fn the_consoles_folders() {
        let d = Dir::new("consoles");
        let elsewhere = Dir::new("consoles-elsewhere");
        let scope = Scope { games: Some(d.0.clone()), skip: [d.0.join("Windows/Mine")].into(), ..Default::default() };
        let right = d.write("PlayStation/a.chd", PS1);
        // in the wrong one, and in none
        let wrong = d.write("Wii/Kites/b.chd", PS2);
        let loose = d.write("c.chd", PS2);
        let linked = elsewhere.write("d.chd", PS1);
        std::os::unix::fs::symlink(&elsewhere.0, d.0.join("psp")).unwrap();
        // (no console's, so it isn't gone into)
        std::os::unix::fs::symlink(&elsewhere.0, d.0.join("others")).unwrap();
        d.write("Windows/Mine/mine.exe", b"MZ");
        d.write("Windows/Loose.exe", b"MZ");
        d.write("Boats/boats.exe", b"MZ");
        d.write("Some.exe", b"MZ");
        let mut m = Memory::default();
        let mut asked = Vec::new();
        look(&mut m, &d.0, now() + 1000, &scope, &mut |p, c| {
            // (what plays adventures may be here, and is asked about any folder)
            if !p.ends_with("Boats") {
                asked.push((p.to_path_buf(), c.unwrap_or_default().to_string()));
            }
            judge(p, c)
        }).ok().unwrap();
        let through = d.0.join("psp/d.chd");
        assert!(linked.exists());
        asked.sort();
        let of = |p: &PathBuf, c: &str| (p.clone(), c.to_string());
        assert_eq!(asked, [of(&right, "PlayStation"), of(&wrong, "Wii"), of(&loose, ""), of(&through, "PSP")]);
        assert_eq!(games(&m), [(right.as_path(), "psx"), (wrong.as_path(), "ps2"), (loose.as_path(), "ps2"), (through.as_path(), "psx")]);
        let mut install = m.install.clone();
        install.sort();
        assert_eq!(install, [d.0.join("Boats"), d.0.join("Windows/Loose.exe")]);
    }

    #[test]
    fn a_cds_tracks_are_the_cds() {
        let d = Dir::new("tracks");
        let bin = d.write("G (Track 1).bin", &[0; 4000]);
        let cue = d.write("G.cue", b"FILE \"G (Track 1).bin\" BINARY\n TRACK 01 MODE2/2352\n INDEX 01 00:00:00\nFILE \"G (Track 2).bin\" BINARY\n TRACK 02 AUDIO\n INDEX 01 00:00:00\n");
        let mut m = Memory::default();
        let mut game = |p: &Path, _: Option<&str>| if p == cue { What::Game("psx".into()) } else { panic!("{p:?} was opened") };
        look(&mut m, &d.0, now() + 1000, &Scope::default(), &mut game).ok().unwrap();
        assert!(m.places[&cue].missing && !m.places.contains_key(&bin));
        // its second track comes later: looked at again then
        d.write("G (Track 2).bin", &[0; 100]);
        let mut n = 0;
        look(&mut m, &d.0, now() + 2000, &Scope::default(), &mut |_, _| { n += 1; What::Game("psx".into()) }).ok().unwrap();
        assert_eq!((n, m.places.len(), m.places[&cue].missing, m.places[&cue].parts.len()), (1, 1, false, 2));
        // a list of discs has them all, and can't name files elsewhere
        let list = d.write("G.m3u", b"#x\nG.cue\n../../etc/passwd\n/etc/passwd\n");
        look(&mut m, &d.0, now() + 3000, &Scope::default(), &mut |_, _| What::Game("psx".into())).ok().unwrap();
        assert_eq!(m.places.keys().collect::<Vec<_>>(), [&list]);
        assert_eq!(m.places[&list].parts.len(), 3);
    }

    #[test]
    fn what_has_to_be_installed() {
        let d = Dir::new("install");
        let list = ["Some Game/Game.exe", "Some Game/tools/Editor.exe", "Some Game/setup.exe", "Old/SETUP.EXE", "Old/disk.dat",
                    "Shop/setup_first_game_1.0.exe", "Shop/setup_second_game_2.0.exe", "a.apk", "b.msix", "Loose.exe", "vcredist_x64.exe",
                    "PC/setup_third_game.exe", "PC/Fourth/fourth.exe",
                    "prefix/drive_c/Game/g.exe", "Steam/steamapps/common/x/x.exe", "movie.iso"];
        for f in list {
            d.write(f, b"MZ");
        }
        // a player's program beside a console's games is no game
        d.write("Discs/a.chd", PS1);
        d.write("Discs/player.exe", b"MZ");
        let mut m = Memory::default();
        looked(&mut m, &d.0, 1000).ok().unwrap();
        let mut got: Vec<String> = m.install.iter().map(|p| p.strip_prefix(&d.0).unwrap().display().to_string()).collect();
        got.sort();
        // (consoles' games are in there somewhere, so a loose program isn't taken for a game)
        assert_eq!(got, ["Old", "PC/Fourth", "PC/setup_third_game.exe", "Shop/setup_first_game_1.0.exe", "Shop/setup_second_game_2.0.exe", "Some Game", "a.apk", "b.msix"]);
        std::fs::remove_dir_all(d.0.join("Discs")).unwrap();
        looked(&mut m, &d.0, 2000).ok().unwrap();
        assert!(m.install.contains(&d.0.join("Loose.exe")) && !m.install.contains(&d.0.join("vcredist_x64.exe")));
    }

    #[test]
    fn a_folder_that_is_away_loses_nothing() {
        let d = Dir::new("away");
        let disk = d.0.join("disk");
        d.write("disk/a.chd", PS1);
        let mut m = Memory::default();
        looked(&mut m, &disk, 1000).ok().unwrap();
        let had = m.clone();
        std::fs::rename(&disk, d.0.join("elsewhere")).unwrap();
        assert!(looked(&mut m, &disk, 2000).is_err() && m == had);
        // the empty folder a disk is put in: on another device than the disk was
        std::fs::create_dir(&disk).unwrap();
        m.device += 1;
        let had = m.clone();
        assert!(looked(&mut m, &disk, 3000).is_err() && m == had);
        // emptied by the player: that is what it has now
        m.device -= 1;
        assert!(looked(&mut m, &disk, 4000).is_ok() && m.places.is_empty());
    }

    #[test]
    fn links_and_too_many_files() {
        let d = Dir::new("links");
        d.write("a.chd", PS1);
        std::os::unix::fs::symlink(&d.0, d.0.join("again")).unwrap();
        std::os::unix::fs::symlink("/nowhere/x.iso", d.0.join("gone.iso")).unwrap();
        let mut deep = d.0.clone();
        for _ in 0..DEEPEST {
            deep.push("d");
        }
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("b.chd"), PS1).unwrap();
        let mut m = Memory::default();
        looked(&mut m, &d.0, 1000).ok().unwrap();
        assert!(games(&m).len() == 2 && !m.more);
        assert_eq!(detect::look(&d.0.join("d")), detect::Seen::Games(vec![Console::Psx]));
        // (one folder more is too deep)
        std::fs::create_dir(deep.join("d")).unwrap();
        std::fs::write(deep.join("d/c.chd"), PS1).unwrap();
        looked(&mut m, &d.0, 2000).ok().unwrap();
        assert!(games(&m).len() == 2 && m.more);
    }

    #[test]
    fn told_of_changes_as_they_happen() {
        let d = Dir::new("told");
        d.write("a.chd", PS1);
        let (tx, rx) = channel();
        let w = Watched::new(d.0.clone(), move |_, s| {
            let _ = tx.send(s);
        }).unwrap();
        let first = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!((first.here, first.games.len()), (Some(true), 0));
        // (it was just written: it is taken at the next look, which a new file brings forward)
        let old = std::fs::File::options().write(true).open(d.0.join("a.chd")).unwrap();
        old.set_modified(SystemTime::now() - Duration::from_secs(500)).unwrap();
        drop(old);
        d.write("notes.txt", b"");
        let got = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(got.games, [(d.0.join("a.chd"), "psx".to_string())]);
        w.took(Took { place: d.0.join("a.chd"), ids: vec!["psx:x".into()], failed: None, extra: false });
        let done = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!((done.games.len(), done.count), (0, 1));
        let there = std::fs::read(memory_file(&d.0)).unwrap();
        assert!(String::from_utf8_lossy(&there).contains("psx:x"));
        // and away
        let to = d.0.with_extension("gone");
        std::fs::rename(&d.0, &to).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(20)).unwrap().here, Some(false));
        std::fs::rename(&to, &d.0).unwrap();
        let back = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!((back.here, back.games.len(), back.count), (Some(true), 0, 1));
        drop(w);
        forget(&d.0);
    }
}
