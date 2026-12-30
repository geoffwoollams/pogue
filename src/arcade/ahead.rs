//! PlayStation 3 games made ready before a visitor comes: the first start of one translates its programs for this computer's processor,
//! which takes minutes. While nobody has a session each is started where nobody sees or hears it, and ended once that is done.
//!
//! A game runs in a process of its own (`--make-ready`) and in a data folder that is thrown away. Only what was translated goes from
//! there to the console's own, from which every visitor's begins. When somebody comes it is killed: each file is whole or not there, and
//! the next time goes on from them. What came from another station is tried in a folder of its own, and none of it gets out of there
//! before the game came to a good start with it.
//!
//! What it makes depends on the processor and not on the graphics card, so the desk can give it to all stations with the same one
//! (shaders.rs). It is a program that is run as it is: it is only ever taken from here, never from a visitor's session.
use super::{held, ready, shaders};
use crate::consoles::{self, read_json, write_json, Console, Known, Options, Players};
use crate::settings::Settings;
use crate::{downloads, instances, ps3, util};
use pogue_arcade_protocol::shaders::{fits, Shades};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::BufRead;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const C: Console = Console::Ps3;
/// Where what was translated is, in the folder of the console's data.
const CACHE: &str = "cache/rpcs3/cache";
/// Nothing is made when the disk is as full as this.
const SPARE: u64 = 8 << 30;
/// For so long it is left to another station that makes the same, in seconds.
const PATIENCE: u64 = 12 * 3600;

/// How `--make-ready` ends.
const READY: i32 = 0;
/// There is no display here on which it could be started.
const NOWHERE: i32 = 3;
/// It was ready, and the game crashed right after that.
const CRASHED: i32 = 4;
/// What the desk has for it couldn't be put there, which is no fault of the game.
const NOT_LAID: i32 = 5;

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Done {
    games: BTreeMap<String, Made>,
    /// What comes from each desk.
    coming: BTreeMap<String, BTreeSet<String>>,
    /// Since when that is known, whichever desk said so first.
    since: BTreeMap<String, u64>,
    /// What came from other stations and is among the console's own files now, by the game.
    laid: BTreeMap<String, Laid>,
}
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
struct Made {
    of: String,
    failed: u32,
}
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
struct Laid {
    fits: String,
    /// By their places in the folder of the console's data.
    files: BTreeSet<String>,
}

fn file() -> PathBuf {
    shaders::folder().join("ahead.json")
}
/// Another thread writes to it too.
static FILE: Mutex<()> = Mutex::new(());
fn change<R>(f: impl FnOnce(&mut Done) -> R) -> R {
    let _one = held(&FILE);
    let mut d: Done = read_json(&file());
    let r = f(&mut d);
    if let Err(e) = write_json(&file(), &d) {
        eprintln!("pogue: arcade mode: {e}");
    }
    r
}

/// Every game is looked at anew.
pub fn again() {
    change(|d| d.games.clear());
}

/// What another station makes and gives, as this desk says again and again.
pub fn coming(desk: &str, all: &[String]) {
    let all: BTreeSet<String> = all.iter().cloned().collect();
    if read_json::<Done>(&file()).coming.get(desk).map_or(all.is_empty(), |c| *c == all) {
        return;
    }
    change(|d| d.comes(desk, all, util::now()));
    ready::again(false);
}

/// What came from other stations for these isn't to be used any more.
pub fn anew(fits: &[String]) {
    if read_json::<Done>(&file()).laid.values().any(|l| fits.contains(&l.fits)) {
        change(|d| d.take_back(&|_, l| fits.contains(&l.fits)));
        ready::again(false);
    }
}

impl Done {
    fn comes(&mut self, desk: &str, all: BTreeSet<String>, now: u64) {
        all.iter().for_each(|f| { self.since.entry(f.clone()).or_insert(now); });
        if all.is_empty() { self.coming.remove(desk) } else { self.coming.insert(desk.into(), all) };
    }
    /// Another station makes it, and it isn't too long since that was first said.
    fn awaits(&self, fits: &str, now: u64) -> bool {
        self.coming.values().any(|c| c.contains(fits)) && self.since.get(fits).is_some_and(|t| now.saturating_sub(*t) < PATIENCE)
    }
    /// Removes what came from other stations and `which` says. Another game may have been made ready with it: all are looked at anew.
    fn take_back(&mut self, which: &dyn Fn(&str, &Laid) -> bool) {
        let n = self.laid.len();
        self.laid.retain(|id, l| {
            let goes = which(id, l);
            if goes {
                // (what is being made has the same files in a folder of its own, and would bring them back)
                for at in [C.data(), scratch(false).join("data"), scratch(true).join("data")] {
                    l.files.iter().filter(|p| is_translated(p)).for_each(|p| { let _ = std::fs::remove_file(at.join(p)); });
                }
            }
            !goes
        });
        if self.laid.len() != n {
            self.games.clear();
            ps3::none_is_ready(C);
        }
    }
}

/// Removes what other stations gave for the game with this number, and doesn't take the same again. False: there is nothing.
fn take_back_of(shades: Option<&Shades>, title: &str) -> bool {
    let is = |l: &Laid| l.files.iter().any(|p| is_of(p, title));
    let fits: Vec<String> = read_json::<Done>(&file()).laid.into_values().filter(|l| is(l)).map(|l| l.fits).collect();
    for f in &fits {
        if let Some((s, sha)) = shades.and_then(|s| Some((s, s.has(f)?))) {
            s.set_aside(f, &sha);
        }
    }
    if !fits.is_empty() {
        change(|d| d.take_back(&|_, l| is(l)));
    }
    !fits.is_empty()
}

/// Which version of what they run on the console's files were translated with: the files don't say.
fn translated_with() -> PathBuf {
    C.data().join("cache/translated-with")
}
/// After an update of that nothing older stays, as it would be taken for the new one's. What was made since the update is its own.
fn only_of_this_version() {
    let Some(is) = C.version() else { return };
    if std::fs::read_to_string(translated_with()).is_ok_and(|was| was == is) {
        return;
    }
    let _ = std::fs::remove_dir_all(shaders::folder().join("ahead"));
    let mut all = Vec::new();
    shaders::below(&C.data(), &C.data().join(CACHE), &mut all, 6);
    let since = ps3::installed_at(C);
    let is_new = |f: &Path| f.metadata().and_then(|m| m.modified()).ok().zip(since).is_some_and(|(made, since)| made > since);
    all.retain(|f| is_translated(&f.0) && !is_new(&f.1));
    let gone = all.iter().all(|f| std::fs::remove_file(&f.1).is_ok());
    if !all.is_empty() {
        ps3::none_is_ready(C);
        change(|d| (d.games, d.laid) = Default::default());
    }
    let noted = std::fs::create_dir_all(C.data().join("cache")).and_then(|()| std::fs::write(translated_with(), &is));
    if let Err(e) = noted.and(if gone { Ok(()) } else { Err(std::io::Error::other("something older can't be removed")) }) {
        eprintln!("pogue: arcade mode: {}: {e}", translated_with().display());
        let _ = std::fs::remove_file(translated_with());
    }
}

/// The processor, as far as what is translated for one can run on another.
fn processor() -> String {
    // (tests: a file that says which it is)
    if let Some(f) = std::env::var_os("POGUE_TEST_PROCESSOR") {
        return std::fs::read_to_string(f).unwrap_or_default();
    }
    static IS: OnceLock<String> = OnceLock::new();
    IS.get_or_init(|| processor_in(&std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default())).clone()
}
fn processor_in(info: &str) -> String {
    let find = |name: &str| info.lines().filter_map(|l| l.split_once(':')).find(|l| l.0.trim() == name).map_or("", |l| l.1.trim());
    // (only what programs can use: the rest changes with Linux)
    let mut can: Vec<&str> = find("flags").split(' ').filter(|f| {
        ["sse", "ssse", "avx", "bmi", "fma", "sha", "amx", "tsx"].iter().any(|s| f.starts_with(s))
            || ["pni", "abm", "adx", "aes", "vaes", "pclmulqdq", "vpclmulqdq", "f16c", "gfni", "movbe", "popcnt", "xop", "rtm", "hle", "clwb", "movdiri", "movdir64b", "waitpkg"].contains(f)
    }).collect();
    can.sort_unstable();
    [find("vendor_id"), find("cpu family"), find("model"), &can.join(" ")].join("|")
}

/// What it fits when this game is made ready here. None: it isn't one that can be, or not here.
pub fn fits_of(id: &str) -> Option<String> {
    let native = id.split_once(':').filter(|i| i.0 == C.source().key())?.1;
    fits_known(id, C.games().get(native)?)
}
fn fits_known(id: &str, k: &Known) -> Option<String> {
    let cpu = Some(processor()).filter(|p| !p.trim_matches('|').is_empty())?;
    let mut parts = vec!["made ready".to_string(), std::env::consts::ARCH.into(), cpu, id.into()];
    parts.extend(ps3::made_ready_with(C, id.split_once(':')?.1, k));
    Some(fits(&parts.iter().map(String::as_str).collect::<Vec<_>>()))
}

/// What was translated, by its place in the folder of the console's data.
fn is_translated(place: &str) -> bool {
    let name = place.rsplit('/').next().unwrap_or_default();
    place.strip_prefix(CACHE).is_some_and(|r| r.starts_with('/')) && place.contains("/ppu-") && !place.contains("/shaders_cache/") && name.starts_with('v') && name.ends_with(".obj.gz")
}
/// Whether it is this game's alone (by its number). The console's own programs are translated once for all games, and each station does
/// that itself: a game that doesn't use one of them can't show that it is good.
fn is_of(place: &str, title: &str) -> bool {
    is_translated(place) && !title.is_empty() && !title.starts_with("ppu-") && place[CACHE.len() + 1..].split('/').next() == Some(title)
}
/// All of a game's below a data folder.
fn translated(data: &Path, title: &str) -> Vec<(String, PathBuf)> {
    let mut all = Vec::new();
    shaders::below(data, &data.join(CACHE), &mut all, 6);
    all.retain(|(p, _)| is_of(p, title));
    all
}

struct Game {
    id: String,
    native: String,
    title: String,
    k: Known,
    fits: String,
    of: String,
}

fn all() -> Vec<Game> {
    use std::os::unix::fs::MetadataExt;
    if !C.installed() {
        return vec![];
    }
    let known = C.games();
    super::contents::all().into_iter().filter_map(|a| {
        let id = a.id();
        let native = id.strip_prefix(C.source().key())?.strip_prefix(':')?.to_string();
        let k = known.get(&native).filter(|k| k.path.exists() && k.playable != Some(false))?.clone();
        let fits = fits_known(&id, &k)?;
        let m = k.path.metadata().ok()?;
        let of = format!("{fits} {} {} {}", m.mtime(), m.len(), k.path.display());
        Some(Game { title: super::contents::title(&a), id, native, k, fits, of })
    }).collect()
}

impl Game {
    fn is_done(&self, d: &Done) -> bool {
        d.games.get(&self.id).is_some_and(|m| m.of == self.of && (m.failed == 0 || m.failed >= 2))
    }
    fn failed(&self, d: &Done) -> bool {
        d.games.get(&self.id).is_some_and(|m| m.of == self.of && m.failed >= 2)
    }
    fn comes(&self, d: &Done) -> bool {
        d.awaits(&self.fits, util::now())
    }

    /// Makes what is missing. `lent`: the checksum of what the desk has for it, which is tried, or nothing. None: it was cut short,
    /// and goes on another time.
    fn make(&self, lent: &str, goes_on: &dyn Fn(&Done) -> bool) -> Option<i32> {
        // (this computer may have been turned off in the middle of the last one)
        bring();
        let _ = std::fs::remove_dir_all(scratch(true));
        let exe = crate::selfinstall::exe_path()?;
        let mut cmd = Command::new(exe);
        cmd.arg("--make-ready").arg(&self.id).arg(lent).stdin(Stdio::null()).stdout(Stdio::null()).process_group(0);
        ends_with_us(&mut cmd);
        let r = match cmd.spawn() {
            Ok(mut child) => watch(&mut child, goes_on),
            Err(e) => {
                eprintln!("pogue: arcade mode: {}: {e}", self.title);
                Some(1)
            }
        };
        // (as far as it came. With another station's it isn't known yet whether that is any good)
        if lent.is_empty() {
            bring();
        } else if r != Some(READY) {
            let _ = std::fs::remove_dir_all(scratch(true));
        }
        r
    }

    /// The game came to a good start with what another station made: now it is one of the console's own. False: it was taken back
    /// meanwhile.
    fn accept(&self, s: &Shades, lent: &str) -> bool {
        let good = change(|d| {
            let Some((pack, _)) = s.lent(&self.fits).filter(|x| x.1 == lent) else { return false };
            let given: BTreeSet<&str> = pack.places().filter_map(|p| p.strip_prefix("own/")).collect();
            let new = moves(true).into_iter().map(|m| m.0).filter(|p| given.contains(p.as_str()));
            let l = d.laid.entry(self.id.clone()).or_default();
            l.fits = self.fits.clone();
            l.files.extend(new);
            // (noted first: this computer may be turned off in the middle)
            if let Err(e) = write_json(&file(), d) {
                eprintln!("pogue: arcade mode: {e}");
                return false;
            }
            move_in(true);
            true
        });
        let _ = std::fs::remove_dir_all(scratch(true));
        good
    }

    /// What there is here is kept for the desk, if that wants it: but for what others gave for other games.
    fn give(&self, s: &Shades) {
        if s.collects() && !s.has_made(&self.fits) {
            // (another one with the same number, such as a second copy)
            let laid = read_json::<Done>(&file()).laid;
            let others: BTreeSet<&String> = laid.iter().filter(|l| *l.0 != self.id).flat_map(|l| &l.1.files).collect();
            let files: Vec<_> = translated(&C.data(), &self.k.title_id).into_iter().filter(|f| !others.contains(&f.0)).map(|(p, f)| (format!("own/{p}"), f)).collect();
            if let Err(e) = s.keep(&self.fits, &files) {
                eprintln!("pogue: arcade mode: {}: {e}", self.title);
            }
        }
    }
}

/// Moves what was translated here to the console's own data, and throws away the rest.
fn bring() {
    // (not while something is taken back)
    let _one = held(&FILE);
    move_in(false);
    let _ = std::fs::remove_dir_all(scratch(false));
}

/// What is to be moved from what was tried or made here: each by its place in the folder of the console's data, where it is, and where
/// it goes. What was tried never takes the place of anything.
fn moves(tried: bool) -> Vec<(String, PathBuf, PathBuf)> {
    use std::os::unix::fs::MetadataExt;
    let place = scratch(tried);
    let mut all = Vec::new();
    shaders::below(&place.join("data"), &place.join("data").join(CACHE), &mut all, 6);
    // (most are the same file. Another one was made in place of one that was no good)
    let is = |p: &Path| p.metadata().ok().filter(|m| m.len() > 0).map(|m| (m.dev(), m.ino()));
    all.into_iter().filter(|f| is_translated(&f.0)).map(|(p, from)| {
        let to = C.data().join(&p);
        (p, from, to)
    }).filter(|(_, from, to)| is(from).is_some() && if tried { is(to).is_none() } else { is(from) != is(to) }).collect()
}

fn move_in(tried: bool) {
    for (_, from, to) in moves(tried) {
        let _ = std::fs::create_dir_all(to.parent().unwrap_or(&to));
        if let Err(e) = std::fs::rename(&from, &to) {
            eprintln!("pogue: arcade mode: {}: {e}", to.display());
        }
    }
}

/// `tried`: where what came from another station is tried.
fn scratch(tried: bool) -> PathBuf {
    shaders::folder().join("ahead").join(if tried { "tried" } else { "own" })
}

/// Waits for its end, and kills it with all it started once it isn't to go on.
fn watch(child: &mut Child, goes_on: &dyn Fn(&Done) -> bool) -> Option<i32> {
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return Some(s.code().unwrap_or(1)),
            Err(_) => return Some(1),
            Ok(None) => {}
        }
        if !goes_on(&read_json(&file())) {
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// It is killed when the thread that starts it ends, and so when this process does.
fn ends_with_us(cmd: &mut Command) {
    // SAFETY: one call that may be made between fork and exec
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
}

/// Set once it turned out that nothing can be started unseen here.
static NOT_HERE: AtomicBool = AtomicBool::new(false);

/// Makes one game after another ready, after everything else is. `quiet`: nobody comes, and nothing else is done here. False: it was
/// cut short.
pub fn round(quiet: &dyn Fn() -> bool, changed: &dyn Fn()) -> bool {
    let quiet = || quiet() && ready::work().is_some();
    if NOT_HERE.load(Ordering::SeqCst) {
        return true;
    }
    if !quiet() {
        return false;
    }
    let (games, shades) = (all(), shaders::shades());
    let before = ready::now();
    let tell = |d: &Done, at: Option<&Game>| {
        let left = games.iter().filter(|g| !g.is_done(d)).count();
        let mut failed = before.failed.clone();
        failed.extend(games.iter().filter(|g| g.failed(d)).map(|g| g.title.clone()));
        ready::show(ready::Progress { done: before.done + games.len() - left, of: before.of + games.len(), working: at.is_some(), title: at.map(|g| g.title.clone()), failed });
        changed();
    };
    let look = || -> Done { read_json(&file()) };
    if games.is_empty() {
        return true;
    }
    only_of_this_version();
    change(|d| {
        d.games.retain(|id, _| games.iter().any(|g| g.id == *id));
        d.since.retain(|f, _| games.iter().any(|g| g.fits == *f));
        // (what it was for is no longer so: another update of the game, or other patches)
        if d.laid.iter().any(|(id, l)| !games.iter().any(|g| g.id == *id && g.fits == l.fits)) {
            d.take_back(&|id, l| !games.iter().any(|g| g.id == id && g.fits == l.fits));
        }
    });
    let mut made = 0;
    for _ in 0..2 {
        for g in &games {
            let d = look();
            let there = || shades.as_ref().and_then(|s| s.has(&g.fits)).unwrap_or_default();
            let lent = there();
            if g.is_done(&d) {
                if let Some(s) = shades.as_ref().filter(|_| !g.failed(&d)) {
                    g.give(s);
                }
                continue;
            }
            // (once it came there is nothing to wait for)
            if lent.is_empty() && g.comes(&d) || downloads::free_space(&C.dir()).is_some_and(|f| f < SPARE) {
                continue;
            }
            if !quiet() {
                return false;
            }
            tell(&d, Some(g));
            // (what comes from the desk meanwhile is tried first)
            let mut end = g.make(&lent, &|d| quiet() && there() == lent && (!lent.is_empty() || !g.comes(d)));
            if end == Some(NOWHERE) {
                eprintln!("pogue: arcade mode: PlayStation 3 games can't be made ready before they are played: there is no X11 display");
                NOT_HERE.store(true, Ordering::SeqCst);
                break;
            }
            if end == Some(NOT_LAID) {
                continue;
            }
            if !lent.is_empty() && !matches!(end, None | Some(READY)) {
                // it may not be to blame, but it is made here from now on
                shades.iter().for_each(|s| s.set_aside(&g.fits, &lent));
                continue;
            }
            if !lent.is_empty() && end == Some(READY) && !shades.as_ref().is_some_and(|s| g.accept(s, &lent)) {
                end = None;
            }
            if end.is_none() {
                tell(&look(), None);
                return false;
            }
            // (what another station gave for it before, or for a second copy of it, may be to blame: once more without that)
            if end != Some(READY) && take_back_of(shades.as_ref(), &g.k.title_id) {
                ready::again(false);
                continue;
            }
            // (it crashes in a window that nobody sees, or without somebody who plays: what it needs was made)
            let good = matches!(end, Some(READY | CRASHED));
            change(|d| {
                let m = d.games.entry(g.id.clone()).or_default();
                m.failed = if good { 0 } else if m.of == g.of { m.failed + 1 } else { 1 };
                m.of = g.of.clone();
            });
            if good {
                made += 1;
                ps3::is_ready(C, &g.native);
                shades.iter().for_each(|s| g.give(s));
            } else if g.failed(&look()) {
                eprintln!("pogue: arcade mode: {} couldn't be made ready", g.title);
            }
        }
        if NOT_HERE.load(Ordering::SeqCst) {
            ready::show(before);
            return true;
        }
    }
    let d = look();
    tell(&d, None);
    if made > 0 {
        let failed: Vec<String> = games.iter().filter(|g| g.failed(&d)).map(|g| g.title.clone()).take(20).collect();
        super::log::tell(super::log::What::GamesReady { count: made, failed });
    }
    true
}

// ----------------------------------------------------------------------------------------------------- in the process for one game

/// `--make-ready ID CHECKSUM`: with what the desk has for it, which has this checksum, or with nothing.
pub fn run(id: &str, lent: &str) -> i32 {
    match make(id, lent) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("pogue: arcade mode: {id} can't be made ready: {}", crate::i18n::to_english(&e));
            1
        }
    }
}

fn make(id: &str, lent: &str) -> Result<i32, String> {
    let native = id.strip_prefix(C.source().key()).and_then(|i| i.strip_prefix(':')).ok_or("no such game")?; // not translated: for the log
    let k = C.games().remove(native).ok_or("no such game")?; // not translated: for the log
    let Some(mut nowhere) = Nowhere::new() else { return Ok(NOWHERE) };
    // (all of it may wait for whatever else this computer does)
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 19) };
    let data = scratch(!lent.is_empty()).join("data");
    let fits = fits_known(id, &k);
    let k = instances::aside(C, &k, &data).map_err(|e| format!("{}: {e}", data.display()))?;
    if !lent.is_empty() {
        // (only what is missing: what was made here stays)
        let is_there = |f: &PathBuf| f.metadata().is_ok_and(|m| m.len() > 0);
        let to = |p: &str| p.strip_prefix("own/").filter(|p| is_of(p, &k.title_id)).map(|p| data.join(p)).filter(|f| !is_there(f));
        let pack = fits.and_then(|f| shaders::shades()?.lent(&f)).filter(|x| x.1 == lent).map(|x| x.0);
        match pack.filter(|p| shaders::has_room(&data, p)).map(|p| p.unpack(&to)) {
            Some(Ok(_)) => {}
            r => {
                eprintln!("pogue: arcade mode: {id}: what another station made for it can't be put there: {}", r.map_or("it is gone, or there is no room".into(), |r| r.err().map_or_else(String::new, |e| e.to_string())));
                return Ok(NOT_LAID);
            }
        }
    }
    let (settings, options) = (Settings::load(), Options::load(C, native));
    let mut cmd = C.command();
    cmd.env(consoles::Runner::data_var(C.runner()), &data).env("POGUE_WINDOW_PARENT", nowhere.window.to_string()).env("SDL_VIDEO_DRIVER", "x11");
    cmd.args(consoles::launch_args(C, &k, &C.in_force(&options, C.setting_size(&settings), None), &Players::default(), true));
    cmd.args(C.runner().for_every_game(&settings).into_iter().flat_map(|s| ["--set".to_string(), s])).args(C.runner().start_with(C, &k, &options)?);
    // without a sound, a network, or a controller that somebody holds
    cmd.args(["--set", "volume=0", "--set", "lan_play=off", instances::ONLY_PLAYERS]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    ends_with_us(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let (tell, told) = mpsc::channel();
    let out = child.stdout.take().ok_or("no output")?; // not translated: for the log
    std::thread::spawn(move || std::io::BufReader::new(out).lines().map_while(Result::ok).try_for_each(|l| tell.send(l)));
    let r = follow(&mut child, &told, &mut || nowhere.mind());
    let _ = child.kill();
    let _ = child.wait();
    r
}

/// After this long without another word it is ready: it is translated in several parts.
const SETTLED: Duration = Duration::from_secs(5);
/// Nothing is said at all when there is nothing to do.
const SILENT: Duration = Duration::from_secs(90);
/// A hundredth of a large game can take a slow computer minutes.
const STUCK: Duration = Duration::from_secs(1800);

fn follow(child: &mut Child, told: &mpsc::Receiver<String>, mind: &mut dyn FnMut()) -> Result<i32, String> {
    let (mut heard, mut over, mut any, mut why) = (Instant::now(), false, false, String::new());
    loop {
        // (each line, before its end is looked at)
        let gone = child.try_wait().map_err(|e| e.to_string())?;
        while let Ok(l) = told.recv_timeout(Duration::from_millis(if gone.is_some() { 300 } else { 20 })) {
            if let Some(p) = consoles::progress_line(&l) {
                (heard, over, any) = (Instant::now(), p.is_none(), true);
            } else if l.contains("\"error\"") {
                why = l;
            }
        }
        if let Some(s) = gone {
            return match s.success() {
                true if over => Ok(READY),
                _ if over && why.is_empty() => Ok(CRASHED),
                _ => Err(if why.is_empty() { format!("it ended with {s}") } else { why }), // not translated: for the log
            };
        }
        match heard.elapsed() {
            t if over && t > SETTLED || !any && t > SILENT => return Ok(READY),
            t if t > STUCK => return Err("it doesn't go on".into()), // not translated: for the log
            _ => mind(),
        }
    }
}

/// A window that nobody sees, for the game's to be in: it has no shape, and is far outside of the screens. (One that isn't shown at all
/// won't do: X11 has errors for what programs do to their windows in such a one.)
struct Nowhere {
    conn: x11rb::rust_connection::RustConnection,
    window: u32,
    /// Where the keyboard was.
    before: (x11rb::protocol::xproto::InputFocus, u32),
}

impl Nowhere {
    fn new() -> Option<Nowhere> {
        use x11rb::connection::Connection;
        use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
        use x11rb::protocol::xproto::*;
        let (conn, n) = x11rb::connect(None).ok()?;
        let (screen, window) = (conn.setup().roots[n].clone(), conn.generate_id().ok()?);
        let focus = conn.get_input_focus().ok()?.reply().ok()?;
        conn.create_window(0, window, screen.root, -20000, -20000, 640, 360, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new().override_redirect(1)).ok()?.check().ok()?;
        for kind in [SK::BOUNDING, SK::INPUT] {
            conn.shape_rectangles(SO::SET, kind, ClipOrdering::UNSORTED, window, 0, 0, &[]).ok()?.check().ok()?;
        }
        conn.map_window(window).ok()?;
        conn.configure_window(window, &ConfigureWindowAux::new().stack_mode(StackMode::BELOW)).ok()?.check().ok()?;
        Some(Nowhere { conn, window, before: (focus.revert_to, focus.focus) })
    }

    /// The runner takes the keyboard as it opens its window: it goes back at once to where it was.
    fn mind(&mut self) {
        use x11rb::protocol::xproto::*;
        let Some(now) = self.conn.get_input_focus().ok().and_then(|c| c.reply().ok()) else { return };
        let inside = |w: u32| w == self.window || self.conn.query_tree(self.window).ok().and_then(|c| c.reply().ok()).is_some_and(|t| t.children.contains(&w));
        if now.focus > 1 && inside(now.focus) {
            let _ = self.conn.set_input_focus(self.before.0, self.before.1, x11rb::CURRENT_TIME).map(|c| c.check());
        } else {
            self.before = (now.revert_to, now.focus);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_counts_of_a_processor() {
        let of = |model: &str, flags: &str| processor_in(&format!("processor\t: 0\nvendor_id\t: GenuineIntel\ncpu family\t: 6\nmodel\t\t: {model}\nmodel name\t: Some\nflags\t\t: {flags}\n\nprocessor\t: 1\n"));
        assert_eq!(of("1", "fpu avx2 sse4_1 aes md_clear"), "GenuineIntel|6|1|aes avx2 sse4_1");
        // the order, and what Linux adds, say nothing
        assert_eq!(of("1", "sse4_1 aes avx2 new_mitigation"), of("1", "fpu avx2 sse4_1 aes"));
        assert_ne!(of("1", "avx2"), of("2", "avx2"));
        assert_ne!(of("1", "avx2"), of("1", "avx2 avx512f"));
    }

    #[test]
    fn who_waits_for_it() {
        let mut d = Done::default();
        let all = |f: &[&str]| f.iter().map(|f| f.to_string()).collect::<BTreeSet<_>>();
        d.comes("one", all(&["a"]), 1000);
        // another desk that says something else, or nothing, begins no new time
        d.comes("two", all(&["b"]), 2000);
        d.comes("one", all(&["a", "b"]), 3000);
        d.comes("two", all(&[]), 4000);
        assert!(d.awaits("a", 999 + PATIENCE) && !d.awaits("a", 1000 + PATIENCE) && d.awaits("b", 1999 + PATIENCE) && !d.awaits("b", 2000 + PATIENCE));
        d.comes("one", all(&["b"]), 5000);
        d.comes("two", all(&["a"]), 6000);
        assert!(!d.awaits("a", 1000 + PATIENCE) && d.awaits("a", 6000));
        d.comes("two", all(&[]), 7000);
        assert!(!d.awaits("a", 7000) && !d.awaits("c", 7000));
    }

    #[test]
    fn what_was_translated() {
        let is = |p: &str| is_translated(&format!("{CACHE}/{p}"));
        assert!(is("BLES00001/ppu-abc-EBOOT.BIN/v9-kusa-1-raptorlake.obj.gz") && is("ppu-abc-libfs.sprx/v9-kusa-1.obj.gz"));
        assert!(!is("BLES00001/ppu-abc-EBOOT.BIN/shaders_cache/raw/v1.obj.gz") && !is("BLES00001/ppu-abc-EBOOT.BIN/spu-safe.dat") && !is("x/v9.obj.gz"));
        assert!(!is("BLES00001/ppu-abc-EBOOT.BIN/＄v9-kusa-1.obj.gz.53XA.tmp"));
        assert!(!is_translated("rpcs3/dev_hdd0/game/ppu-1/v1.obj.gz"));
    }
}
