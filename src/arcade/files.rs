//! What games run on comes from the owner's desk in arcade mode: the desk downloads each file once for all its computers. This says
//! which of them are here, and puts what came where Pogue and wine-pogue look before they download anything.
//!
//! While a desk has this computer, nothing is downloaded by itself. What is missing when a game starts is asked for by its
//! checksum in the folder `wanted`, from whatever process needs it (`get` here, desk_tool.py for wine-pogue); the library
//! passes that on (`mind`), and lays the file beside it. Only files of the lists that are here are asked for or taken.
use super::updates::{from_desk, Between};
use super::Config;
use crate::consoles::Console;
use crate::downloads::{self, Entry, Installed};
use crate::jobs::Ctx;
use crate::runtime::Runtime;
use crate::settings::Settings;
use crate::{android, github, knownapps, paths, play, ps3, runners, util};
use pogue_arcade_protocol::files::{Asked, Files, Keeping, Look, Put};
use pogue_arcade_protocol::message::{FileKind, OwnFile, SharedFile, Step};
use pogue_arcade_protocol::station::Arcade;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// wine-pogue's own list of downloads.
const WINES: &str = "downloads.txt";
pub(crate) const LARGEST_LIST: u64 = 16 << 20;

/// Where this process asks: for a visitor's game in the session, as it can't write anywhere else.
fn wanted() -> PathBuf {
    let session = std::env::var(super::GAME_VAR).ok().and_then(|s| super::session_dir(&s));
    session.map(|s| wanted_in(&s)).filter(|w| w.is_dir()).unwrap_or_else(|| super::dir().join("wanted"))
}
pub fn wanted_in(session: &Path) -> PathBuf {
    session.join("wanted")
}
/// All the places where somebody may ask now, for the library.
fn asked_in() -> Vec<PathBuf> {
    let session = super::session_dir(&super::Now::read().session).map(|s| wanted_in(&s)).filter(|w| w.is_dir());
    [super::dir().join("wanted")].into_iter().chain(session).filter(|w| super::is_folder(w)).collect()
}

// (a visitor's game writes in its folder of these: whatever is there may be a trap for the library, which is outside its layer)

/// The most that is read of an answer.
const MOST_SAID: u64 = 500;

/// A file by itself: no link, pipe or folder.
fn is_file(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_file())
}

/// The files that are in a folder where somebody asks.
fn entries(place: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(place).into_iter().flatten().flatten().filter(|f| f.file_type().is_ok_and(|t| t.is_file())).map(|f| f.path())
}

/// The answer that is there, if it is a file; never more than `MOST_SAID` of it.
fn said_in(answer: &Path) -> Option<Vec<u8>> {
    // (not through a link, nor waiting for a pipe)
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(answer).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut said = Vec::new();
    f.take(MOST_SAID).read_to_end(&mut said).ok()?;
    Some(said)
}

/// Take away what is at this name and isn't a file.
fn clear(p: &Path) {
    match p.symlink_metadata() {
        Ok(m) if m.is_dir() => { let _ = std::fs::remove_dir_all(p); }
        Ok(m) if !m.is_file() => { let _ = std::fs::remove_file(p); }
        _ => {}
    }
}

fn answer(at: &Path, said: &str) {
    clear(at);
    if said_in(at).as_deref() != Some(said.as_bytes()) {
        let _ = util::write_atomic(at, said.as_bytes());
    }
}

/// Lay a file beside what asks for it. A copy, never a link to it: what a game writes into its own must not reach the one
/// that is put in place.
fn lay(file: &Path, ask: &Path) -> std::io::Result<()> {
    let (new, to) = (ask.with_extension("part"), ask.with_extension("file"));
    clear(&new);
    let _ = std::fs::remove_file(&new);
    // (a new file, and nothing that a link leads to)
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).open(&new)?;
    std::io::copy(&mut std::fs::File::open(file)?, &mut out)?;
    clear(&to);
    std::fs::rename(&new, &to)
}

/// Whether what Pogue would download comes from the desk now. Not for an owner who uses Pogue here.
pub fn from() -> bool {
    from_desk() && !super::OWNER_HERE.load(Ordering::SeqCst)
}

/// Before anything is read from the internet that isn't for the player to see.
pub fn online() -> Result<(), String> {
    if from() { Err(t!("this comes from the owner's desk here").into()) } else { Ok(()) }
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// -------------------------------------------------------------------------------------------------- wine-pogue's helper

/// uwptool.py with the desk in place of the internet, to be started as that is. None: as it is.
pub fn tool(real: &Path, c: &mut Command) -> Option<PathBuf> {
    if !from() {
        return None;
    }
    let mine = write_tool()?;
    c.env("POGUE_UWPTOOL", real).env("POGUE_WANTED", wanted()).env("WINE_NO_RUNTIME_DOWNLOADS", "1");
    if Config::load().own_downloads {
        c.env("POGUE_OWN_DOWNLOADS", "1");
    }
    Some(mine)
}

/// The same without a desk: what it downloads is kept as it came, where its own store has it unpacked only.
pub fn keeping_tool(real: &Path, c: &mut Command) -> Option<PathBuf> {
    let mine = write_tool()?;
    c.env("POGUE_UWPTOOL", real).env("POGUE_KEEP", crate::given::dir());
    Some(mine)
}

fn write_tool() -> Option<PathBuf> {
    let f = super::dir().join("desk_tool.py");
    let text = include_bytes!("desk_tool.py");
    if std::fs::read(&f).is_ok_and(|t| t == text) {
        return Some(f);
    }
    std::fs::create_dir_all(super::dir()).and_then(|()| util::write_atomic(&f, text)).map_err(|e| eprintln!("pogue: arcade mode: {}: {e}", f.display())).ok()?;
    Some(f)
}

pub(crate) fn helper(args: &[&std::ffi::OsStr]) -> Option<std::process::Output> {
    let rt = Runtime::current(&Settings::load());
    let mut c = Command::new("python3");
    c.arg("-I").arg(write_tool()?).args(args).env("POGUE_UWPTOOL", rt.tool()).env("POGUE_KEEP", crate::given::dir()).stdin(Stdio::null());
    rt.installed().then(|| c.output().ok()).flatten()
}

pub(crate) fn store() -> PathBuf {
    paths::uwp_data().join("frameworks")
}

// ------------------------------------------------------------------------------------------------ which files there are

/// What the lists here name.
#[derive(Default)]
struct Known {
    /// wine-pogue's, by name: the checksum, and whether it is here. None: there is no wine-pogue yet to say so.
    wines: Option<BTreeMap<String, (String, bool)>>,
    art: HashSet<String>,
}

static KNOWN: Mutex<Option<(Instant, Known)>> = Mutex::new(None);
/// Lists that are to come: until then nobody knows whether a file is in them.
static COMING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn known<T>(f: impl FnOnce(&mut Known) -> T) -> T {
    let mut k = held(&KNOWN);
    if k.as_ref().is_none_or(|k| k.0.elapsed() > Duration::from_secs(60)) {
        let out = helper(&["--table".as_ref(), store().as_os_str()]).filter(|o| o.status.success());
        let wines = out.map(|o| String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| match l.split('\t').collect::<Vec<_>>()[..] {
            [name, _, sum, here] => Some((name.to_string(), (sum.to_string(), here == "1"))),
            _ => None,
        }).collect());
        *k = Some((Instant::now(), Known { wines, art: knownapps::pictures() }));
    }
    f(&mut k.as_mut().expect("just looked").1)
}

pub(crate) fn look_again() {
    *held(&KNOWN) = None;
}

/// The console a file is for, and its name in that one's list.
pub(crate) fn of_console(name: &str) -> Option<(Console, &str)> {
    let (key, part) = name.split_once('/')?;
    Some((Console::ALL.into_iter().find(|c| c.source().key() == key)?, part))
}

/// Where a list belongs.
pub(crate) fn list_at(file: &str) -> Option<PathBuf> {
    if file == WINES {
        return Some(paths::cache_home().join("wine-pogue").join(WINES));
    }
    if file == runners::LIST_FILE {
        return Some(runners::cache().join(file));
    }
    if file == android::LIST_FILE {
        return Some(android::list_at());
    }
    Console::ALL.into_iter().find(|c| c.list_file() == file).map(|c| c.cache().join(file))
}

/// Whether a list that is to come may change what is known of a file.
fn may_come(list: &str) -> bool {
    held(&COMING).contains(list)
}

/// Only what the console's maker gives: the rest comes as updates.
fn makers(c: Console, part: &str) -> Option<Entry> {
    c.runner().parts().iter().find(|p| p.name == part && p.given.is_some())?;
    c.list_here().into_iter().find(|e| e.name == part)
}

/// Whether the lists here have a file with this checksum.
fn is_listed(sum: &str) -> bool {
    sum == crate::ui::CJK_SHA256 || known(|k| k.art.contains(sum) || k.wines.iter().flatten().any(|(_, w)| w.0 == sum))
        || Console::ALL.into_iter().any(|c| c.list_here().iter().any(|e| e.sha256 == sum)) || runners::list_here().iter().any(|e| e.sha256 == sum)
}

fn look(f: &SharedFile) -> Look {
    if f.kind == FileKind::Own {
        return super::own::look(f);
    }
    if f.kind == FileKind::Shaders {
        return super::shaders::look(f);
    }
    if f.kind != FileKind::Published {
        return Look::NoUse;
    }
    let here = |yes: bool| if yes { Look::Here } else { Look::Lacking };
    let is = |p: PathBuf| github::sha256_file(&p).is_ok_and(|s| s == f.sha256);
    match f.name.split_once('/') {
        Some(("list", file)) => match list_at(file) {
            Some(p) if is(p.clone()) => {
                held(&COMING).remove(file);
                Look::Here
            }
            Some(_) => {
                held(&COMING).insert(file.into());
                Look::Lacking
            }
            None => Look::NoUse,
        },
        Some(("live", what)) => ps3::left_of_desk(what).map_or(Look::NoUse, |p| here(is(p))),
        Some(("font", "cjk")) if f.sha256 == crate::ui::CJK_SHA256 => here(crate::ui::cjk_download().is_file()),
        Some(("font", _)) => Look::NoUse,
        Some(("art", _)) if known(|k| k.art.contains(&f.sha256)) => here(knownapps::picture_at(&f.sha256).is_file()),
        Some(("art", _)) => Look::NoUse,
        Some(("android", _)) if android::knows(&f.sha256) => here(android::is_here(&f.sha256)),
        Some(("android", _)) if may_come(android::LIST_FILE) => Look::Lacking,
        Some(("android", _)) => Look::NoUse,
        Some(("runner", part)) => match runners::at_station(part, &f.sha256) {
            Some(is) => here(is),
            None if may_come(runners::LIST_FILE) => Look::Lacking,
            None => Look::NoUse,
        },
        _ => match of_console(&f.name) {
            Some((c, part)) => match makers(c, part) {
                Some(e) if e.sha256 == f.sha256 => here(Installed::load(c.dir()).has(&e)),
                _ if may_come(c.list_file()) => Look::Lacking,
                _ => Look::NoUse,
            },
            None => known(|k| match &k.wines {
                None => Look::Lacking,
                Some(w) => match w.get(&f.name) {
                    Some((sum, is)) if *sum == f.sha256 => here(*is),
                    _ if may_come(WINES) => Look::Lacking,
                    _ => Look::NoUse,
                },
            }),
        },
    }
}

// -------------------------------------------------------------------------------------------------- putting them in place

pub(crate) fn take(f: &SharedFile, file: &Path) -> Put {
    if f.kind == FileKind::Own {
        return super::own::take(f, file);
    }
    if f.kind == FileKind::Shaders {
        return super::shaders::take(f, file);
    }
    // (what somebody waits for is laid there first: where it belongs is out of the reach of a game's own view)
    for ask in asked_in().into_iter().map(|w| w.join(&f.sha256)).filter(|a| is_file(a) && is_fresh(a) && is_listed(&f.sha256)) {
        if let Err(e) = lay(file, &ask) {
            eprintln!("pogue: arcade mode: {}: {e}", ask.display());
        }
    }
    let copy = |to: PathBuf| match copy(file, &to) {
        Ok(()) => Put::Done,
        Err(e) if e.raw_os_error() == Some(libc::ENOSPC) => Put::NoRoom,
        Err(e) => Put::Failed(format!("{}: {e}", to.display())), // not translated: for the log
    };
    let wrong = |why: &str| Put::Wrong(why.into());
    match f.name.split_once('/') {
        Some(("list", name)) => {
            let Some(to) = list_at(name) else { return wrong("no such list") };
            held(&COMING).remove(name);
            if !reads(name, file) {
                return wrong("it doesn't read as a list");
            }
            let done = copy(to);
            look_again();
            done
        }
        Some(("live", what)) => match ps3::left_of_desk(what) {
            Some(_) if !Console::Ps3.has_program() => Put::Later,
            Some(to) if file.metadata().is_ok_and(|m| m.len() <= ps3::MOST) => {
                let done = copy(to);
                match ps3::use_left(what) {
                    Err(e) if done == Put::Done => Put::Wrong(e),
                    _ => done,
                }
            }
            _ => wrong("no such file"),
        },
        Some(("font", _)) => copy(crate::ui::cjk_download()),
        Some(("art", _)) => {
            let mut head = [0; 8];
            let read = std::fs::File::open(file).and_then(|mut f| f.read_exact(&mut head));
            if read.is_ok() && knownapps::is_picture(&head) { copy(knownapps::picture_at(&f.sha256)) } else { wrong("no picture") }
        }
        Some(("android", _)) if may_come(android::LIST_FILE) => Put::Later,
        Some(("android", _)) if !android::knows(&f.sha256) => wrong("it isn't in the list here"),
        Some(("android", _)) => android::lay(&f.sha256, file).map_or_else(Put::Failed, |()| Put::Done),
        Some(("runner", part)) => runner(part, f, file),
        _ => match of_console(&f.name) {
            Some((c, part)) => makers_file(c, part, f, file),
            None => wines_file(f, file),
        },
    }
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to.parent().unwrap_or(Path::new("/")))?;
    let new = to.with_file_name(format!(".{}.desk", to.file_name().unwrap_or_default().to_string_lossy()));
    std::fs::rename(from, &new).or_else(|_| std::fs::copy(from, &new).map(|_| ()))?;
    std::fs::rename(&new, to).inspect_err(|_| { let _ = std::fs::remove_file(&new); })
}

pub(crate) fn reads(name: &str, file: &Path) -> bool {
    if file.metadata().map_or(true, |m| m.len() > LARGEST_LIST) {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(file) else { return false };
    match Console::ALL.into_iter().find(|c| c.list_file() == name) {
        _ if name == runners::LIST_FILE => runners::reads(&text),
        _ if name == android::LIST_FILE => android::reads(&text),
        Some(c) => c.reads(&text),
        None => !downloads::parse(&text, "999", false).is_empty(),
    }
}

fn runner(part: &str, f: &SharedFile, file: &Path) -> Put {
    if may_come(runners::LIST_FILE) {
        return Put::Later;
    }
    if runners::at_station(part, &f.sha256).is_none() {
        return Put::Wrong("it isn't in the list here, or no game uses it".into()); // not translated: for the log
    }
    let e = Entry { name: part.into(), version: f.version.clone(), sha256: f.sha256.clone(), sources: Vec::new(), inside: crate::downloads::Inside::Unknown };
    if downloads::free_space(&runners::dir()).zip(runners::part(part)).is_some_and(|(free, p)| free < p.disk) {
        return Put::NoRoom;
    }
    match runners::put(&Ctx::quiet(), &e, file) {
        Ok(()) => Put::Done,
        Err(e) => Put::Failed(e),
    }
}

fn makers_file(c: Console, part: &str, f: &SharedFile, file: &Path) -> Put {
    if may_come(c.list_file()) || !c.has_program() || !play::all_alive().is_empty() {
        return Put::Later;
    }
    let Some(e) = makers(c, part).filter(|e| e.sha256 == f.sha256) else { return Put::Wrong("it isn't in the list here".into()) }; // not translated: for the log
    let at = c.cache().join(&e.sha256);
    if let Err(e) = copy(file, &at) {
        return Put::Failed(format!("{}: {e}", at.display())); // not translated: for the log
    }
    let done = c.put_in_place(&Ctx::quiet(), &[e], false);
    let _ = std::fs::remove_file(&at);
    match done {
        Ok(()) => Put::Done,
        Err(e) => Put::Failed(e),
    }
}

fn wines_file(f: &SharedFile, file: &Path) -> Put {
    let sum = known(|k| k.wines.as_ref().map(|w| w.get(&f.name).map(|w| w.0.clone())));
    match sum {
        // (no wine-pogue yet, or its new list is still to come)
        None => return Put::Later,
        Some(s) if s.as_ref() != Some(&f.sha256) => {
            return if may_come(WINES) { Put::Later } else { Put::Wrong("it isn't in the list here".into()) }; // not translated: for the log
        }
        _ => {}
    }
    let Some(out) = helper(&["--put".as_ref(), f.name.as_ref(), file.as_os_str(), store().as_os_str()]) else { return Put::Later };
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or_default().to_string();
        return if said.contains("No space left") { Put::NoRoom } else { Put::Failed(said) };
    }
    known(|k| if let Some(w) = k.wines.as_mut().and_then(|w| w.get_mut(&f.name)) { w.1 = true });
    if !f.name.contains('/') {
        // (they are unpacked at the next quiet moment)
        let _ = std::fs::write(new_win16(), b"");
    }
    Put::Done
}

/// Windows 3.x runtimes came that aren't in their prefix yet.
fn new_win16() -> PathBuf {
    super::dir().join("new-win16")
}

/// Before the games are made ready: what came for all of them.
pub fn settle(rt: &Runtime) {
    let prefix = paths::retro_prefix();
    if new_win16().is_file() && rt.installed() && rt.has_32bit() && prefix.join("system.reg").is_file() {
        let mut c = crate::wingames::wine_command(rt, &prefix);
        c.args([r"C:\windows\syswow64\win16rt.exe", "--all"]).env("WINE_NO_RUNTIME_DOWNLOADS", "1");
        // (what still lacks makes it fail, and comes later)
        let _ = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        let _ = std::fs::remove_file(new_win16());
    }
}

/// Another one when something came that a game's prefix may be given.
pub fn stamp() -> String {
    let count = |d: &str| std::fs::read_dir(store().join(d)).map_or(0, |d| d.count());
    ["vcredist", "vb", "physx", "mono", "directx"].map(|d| count(d).to_string()).join(" ")
}

struct Desk {
    between: Arc<Between>,
}

impl Files for Desk {
    fn look(&self, file: &SharedFile) -> Look {
        look(file)
    }
    fn take(&self, file: &SharedFile, path: &Path) -> Put {
        let done = crate::given::from_desk(|| take(file, path));
        if done == Put::Done && file.name.starts_with("art/") {
            self.between.news.store(true, Ordering::SeqCst);
        }
        done
    }
    fn own(&self) -> Vec<OwnFile> {
        super::own::all()
    }
}

pub fn options(between: Arc<Between>) -> Keeping {
    Keeping { dir: super::dir().join("files"), with: Arc::new(Desk { between }) }
}

// ------------------------------------------------------------------------------------------------------ what a game waits for

/// Whoever asks says so again and again.
fn is_fresh(ask: &Path) -> bool {
    age(ask).is_some_and(|a| a < Duration::from_secs(5))
}
fn age(p: &Path) -> Option<Duration> {
    Some(p.symlink_metadata().ok()?.modified().ok()?.elapsed().unwrap_or_default())
}

/// The library's part: pass on what is asked for. `playing`: a visitor sees `tell`.
pub fn mind(a: &Arcade, playing: &dyn Fn() -> bool, tell: &dyn Fn(String), ends: &AtomicBool) {
    // (asked for by a Pogue that is gone)
    let _ = std::fs::remove_dir_all(wanted());
    let mut told: Option<Instant> = None;
    let mut coming = false;
    let mut laid: BTreeMap<PathBuf, Instant> = BTreeMap::new();
    let mut asked: BTreeSet<String> = BTreeSet::new();
    while !ends.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(300));
        let now = a.files().is_some_and(|f| f.of > 0 && f.step != Step::Done);
        if std::mem::replace(&mut coming, now) && !now {
            super::ready::again(false);
        }
        let mut waits = false;
        let places = asked_in();
        asked.retain(|s| places.iter().any(|w| w.join(s).exists()));
        for f in places.iter().flat_map(|w| entries(w)) {
            let Some(sum) = f.file_name().and_then(|n| n.to_str()).filter(|n| github::parse_sha256(n).as_deref() == Some(n)) else {
                // an answer that nobody waits for any more
                if laid.entry(f.clone()).or_insert_with(Instant::now).elapsed() > Duration::from_secs(60) && !is_fresh(&f.with_extension("")) {
                    let _ = std::fs::remove_file(&f);
                    laid.remove(&f);
                }
                continue;
            };
            if !is_fresh(&f) {
                let _ = std::fs::remove_file(&f);
                asked.remove(sum);
                continue;
            }
            let said = if !is_listed(sum) { "no such file".into() } else {
                // (asking anew takes back the desk's no)
                if asked.insert(sum.to_string()) || !matches!(a.asked_file(sum), Asked::Not(_)) {
                    a.ask_file(sum);
                }
                match a.asked_file(sum) {
                    Asked::Not(why) => format!("no: {why:?}"),
                    Asked::Coming { have, size } => format!("coming {have} {size}"),
                    Asked::Done => "coming".into(),
                    Asked::Waiting | Asked::No => "waiting".into(),
                }
            };
            waits |= !said.starts_with("no");
            answer(&f.with_extension("said"), &said);
        }
        if waits && playing() && told.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
            told = Some(Instant::now());
            tell(t!("Getting a file from the desk…").into());
        }
        if !waits {
            told = None;
        }
    }
}

/// Why a file didn't come.
#[derive(Debug, PartialEq)]
pub enum Not {
    /// The desk hasn't got it, or it couldn't be written.
    Here(String),
    /// Nobody answers: this computer may get it itself, where the owner allows that.
    Away,
    Stopped,
}

/// Get a file from the desk: from any process, as desk_tool.py does.
pub fn get(sum: &str, to: &Path, stopped: &dyn Fn() -> bool, progress: &mut dyn FnMut(u64)) -> Result<(), Not> {
    let ask = wanted().join(sum);
    let (begun, mut moved, mut last) = (Instant::now(), Instant::now(), String::new());
    let failed = |e: std::io::Error| Not::Here(e.to_string());
    let done = loop {
        if stopped() {
            break Err(Not::Stopped);
        }
        if let Err(e) = std::fs::create_dir_all(wanted()).and_then(|()| std::fs::write(&ask, b"")) {
            break Err(failed(e));
        }
        if ask.with_extension("file").is_file() {
            break std::fs::copy(ask.with_extension("file"), to).map(|_| ()).map_err(failed);
        }
        let said = std::fs::read_to_string(ask.with_extension("said")).unwrap_or_default();
        if said != last {
            (last, moved) = (said.clone(), Instant::now());
        }
        let quiet = moved.elapsed().as_secs();
        match said.split(' ').next().unwrap_or_default() {
            "" if begun.elapsed().as_secs() > 10 => break Err(Not::Away),
            "waiting" if quiet > 60 => break Err(Not::Away),
            "coming" if quiet > 120 => break Err(Not::Away),
            "coming" => progress(said.split(' ').nth(1).and_then(|n| n.parse().ok()).unwrap_or(0)),
            w if w.starts_with("no") => break Err(Not::Here(said)),
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(300));
    };
    let _ = std::fs::remove_file(&ask);
    done
}

/// Whether this computer may download a file that its desk couldn't be asked for.
pub fn may_itself() -> bool {
    Config::load().own_downloads
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The offline installer gets the same files: what Pogue looks for and the installer doesn't have is forgotten there.
    #[test]
    fn the_offline_installer_has_them_too() {
        let script = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/make-offline.sh")).unwrap();
        for c in Console::ALL {
            let (key, list) = (c.source().key(), c.list_file());
            assert!([format!("runner_downloads {key} {list} "), format!("\"{key} {list} ")].iter().any(|s| script.contains(s)), "{key}: not packed");
            assert!(script.contains(&format!("{key}/{list}")), "{key}: not put in place");
        }
        assert!(script.contains("desk_tool.table(uwptool)"), "wine-pogue's downloads");
        assert!(script.contains("knownapps.json") && script.contains("CJK_SHA256") && script.contains("downloads_waydroid.txt"));
        for what in ["settings", "patches"] {
            assert!(script.contains(&format!("live {what} ")) && ps3::left_of_desk(&format!("ps3-{what}")).is_some());
        }
    }

    #[test]
    fn only_what_has_a_place_here() {
        let of = |name: &str, kind| look(&SharedFile { sha256: "a".repeat(64), size: 1, name: name.into(), version: String::new(), kind });
        for name in ["list/../../x", "list/downloads_nothing.txt", "font/cjk", "font/../x", "art/../../x.png", "live/ps3-other", "ps3/runtime", "ps3/../x"] {
            assert_eq!(of(name, FileKind::Published), Look::NoUse, "{name}");
        }
        assert_eq!(of("list/downloads.txt", FileKind::Unknown), Look::NoUse);
    }

    #[test]
    fn what_a_game_plants_where_it_asks_leads_nowhere() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!("pogue-wanted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let place = dir.join("wanted");
        std::fs::create_dir_all(place.join("folder")).unwrap();
        let (victim, ask) = (dir.join("victim"), place.join("a"));
        std::fs::write(&victim, "mine").unwrap();
        std::fs::write(&ask, "").unwrap();
        symlink(&victim, place.join("link")).unwrap();
        assert_eq!(entries(&place).collect::<Vec<_>>(), [ask.clone()]);
        assert!(!is_file(&place.join("link")) && !is_file(&place.join("folder")));

        // answers: not through a link, not from a pipe, and only so much
        let said = ask.with_extension("said");
        symlink("/dev/zero", &said).unwrap();
        assert_eq!(said_in(&said), None);
        answer(&said, "waiting");
        assert!(is_file(&said) && said_in(&said).unwrap() == b"waiting");
        std::fs::remove_file(&said).unwrap();
        symlink(&victim, &said).unwrap();
        answer(&said, "waiting");
        assert!(is_file(&said));
        std::fs::remove_file(&said).unwrap();
        let name = std::ffi::CString::new(said.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert_eq!(said_in(&said), None);
        answer(&said, "coming");
        assert_eq!(said_in(&said).unwrap(), b"coming");
        std::fs::remove_file(&said).unwrap();
        std::fs::create_dir_all(said.join("in")).unwrap();
        answer(&said, "coming");
        assert!(is_file(&said));
        std::fs::write(&said, vec![b'x'; 100_000]).unwrap();
        assert_eq!(said_in(&said).unwrap().len() as u64, MOST_SAID);

        // the file that is laid there
        let file = dir.join("came");
        std::fs::write(&file, "the file").unwrap();
        symlink(&victim, ask.with_extension("part")).unwrap();
        symlink(&victim, ask.with_extension("file")).unwrap();
        lay(&file, &ask).unwrap();
        assert!(is_file(&ask.with_extension("file")));
        std::fs::write(ask.with_extension("file"), "the game's").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "the file");
        std::fs::remove_file(ask.with_extension("file")).unwrap();
        std::fs::create_dir_all(ask.with_extension("file").join("in")).unwrap();
        lay(&file, &ask).unwrap();
        assert_eq!(std::fs::read_to_string(ask.with_extension("file")).unwrap(), "the file");
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "mine");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_is_known_by_its_own_name() {
        let ps3 = Console::Ps3;
        assert_eq!(of_console("ps3/firmware"), Some((ps3, "firmware")));
        assert_eq!(of_console("vcredist/2010/x86"), None);
        assert!(makers(ps3, "runtime").is_none());
    }
}
