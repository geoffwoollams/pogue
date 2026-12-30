//! Getting the games ready before a visitor comes: while nobody has a session, every prefix is brought up to date with the Wine
//! there is now, and gets what the first start of its games would put in, so that no visitor waits for that. What each
//! session begins from is the prefix as it is then.
//!
//! One prefix after another; when somebody gets time, the one at hand is finished and the rest waits for the next quiet moment.
//! A game's start waits for that one (`wait`), as a prefix half done must not be played from.
use super::updates::Between;
use crate::apps::App;
use crate::consoles::{read_json, write_json};
use crate::runtime::{self, Runtime};
use crate::settings::Settings;
use crate::wingames::{self, GameKind, WinGame};
use crate::{jobs, play, runners};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Held while something is put in place here: a game from the desk, an update, or a prefix.
static WORK: Mutex<()> = Mutex::new(());

/// None: somebody else is at it.
pub fn work() -> Option<MutexGuard<'static, ()>> {
    match WORK.try_lock() {
        Ok(g) => Some(g),
        Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// How far it is, in games.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub done: usize,
    pub of: usize,
    /// It is at it now.
    pub working: bool,
    /// The one it is at, by its name.
    pub title: Option<String>,
    /// By their names: those it didn't work for, twice.
    pub failed: Vec<String>,
}

static PROGRESS: Mutex<Progress> = Mutex::new(Progress { done: 0, of: 0, working: false, title: None, failed: Vec::new() });
/// Something changed: look again soon.
static AGAIN: AtomicBool = AtomicBool::new(true);

fn progress() -> MutexGuard<'static, Progress> {
    PROGRESS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What is done after this module's part (ahead.rs).
pub fn show(p: Progress) {
    *progress() = p;
}

pub fn now() -> Progress {
    progress().clone()
}

/// Look at every game anew. `all`: also those that are ready as far as is known.
pub fn again(all: bool) {
    if all {
        let _ = std::fs::remove_file(file());
        super::ahead::again();
    }
    AGAIN.store(true, Ordering::SeqCst);
}

/// What was done: for each game, what it was made ready for. Kept by the games' ids.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Done {
    games: BTreeMap<String, Made>,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
struct Made {
    of: String,
    /// How often it was tried in vain.
    failed: u32,
}

fn file() -> PathBuf {
    super::dir().join("ready.json")
}
fn lock_file() -> PathBuf {
    super::dir().join("ready.lock")
}

/// A game with a prefix to get ready.
struct Todo {
    id: String,
    title: String,
    prefix: PathBuf,
    rt: Runtime,
    windows: Option<WinGame>,
    /// Another one when it has to be made ready anew.
    of: String,
}

fn todo(settings: &Settings, apps: &[App]) -> Vec<Todo> {
    use std::os::unix::fs::MetadataExt;
    let when = |p: &Path| p.metadata().map_or(0, |m| m.mtime());
    apps.iter().filter_map(|a| {
        let windows = match a.id().strip_prefix("win:") {
            Some(id) => Some(wingames::load(id).filter(|g| g.os.is_none() && g.runner.on_ours())?),
            None if a.is_uwp() => None,
            None => return None,
        };
        let (prefix, rt, what) = match &windows {
            Some(g) => {
                let other = runners::effective(g).family().map(|f| format!(" {} {}", f.key(), f.version().unwrap_or_default())).unwrap_or_default();
                (g.prefix.clone(), Runtime::current(settings), format!("{} {} {} {}{other}", when(&g.exe), g.exe.display(), g.directx, super::files::stamp()))
            }
            None => (a.prefix.clone(), play::runner_for(settings, a), String::new()),
        };
        if !rt.installed() || !prefix.join("system.reg").is_file() {
            return None;
        }
        let of = format!("{} {} {} {what}", rt.installed_tag().unwrap_or_default(), when(&rt.root.join("share/wine/wine.inf")), prefix.display());
        Some(Todo { id: a.id(), title: super::contents::title(a), prefix, rt, windows, of })
    }).collect()
}

impl Todo {
    fn is_ready(&self, done: &Done) -> bool {
        done.games.get(&self.id).is_some_and(|m| m.of == self.of && (m.failed >= 2 || m.failed == 0 && !runtime::is_behind(&self.rt, &self.prefix)))
    }

    /// What its first start would do, but for starting it.
    fn make(&self) -> bool {
        if runtime::is_behind(&self.rt, &self.prefix) && !runtime::update_prefix(&self.rt, &self.prefix) {
            return false;
        }
        crate::uwp::complete_prefix(&self.rt, &self.prefix);
        match &self.windows {
            Some(g) => {
                let d3d = wingames::install_d3d(None, &self.rt, &g.prefix);
                crate::vcredist::install_for(&self.rt, &g.exe, &g.prefix, &g.directx);
                if g.kind() == GameKind::Windows && !wingames::cd_images(g).is_empty() {
                    wingames::cd_drive(&self.rt, &g.prefix);
                }
                self.wait_quiet();
                let other = runners::effective(g).family().map(|f| runners::prefix::home(f, &g.prefix).ready(f).map_err(|e| eprintln!("pogue: arcade mode: {}: {e}", g.title))); // not translated: for the log
                d3d.is_ok() && !matches!(other, Some(Err(())))
            }
            None => true,
        }
    }

    /// Wine writes the registry when its last program is gone.
    fn wait_quiet(&self) {
        use std::process::Stdio;
        let _ = self.rt.wine_cmd("wineserver", &self.prefix).arg("-w").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// The lock on the prefix at hand. It ends with this process, however that does.
fn hold() -> Option<std::fs::File> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::options().create(true).truncate(false).write(true).open(lock_file()).ok()?;
    (unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0).then_some(f)
}

/// In a game's `--run` process: wait until no prefix is half done. What it was at takes seconds, or a minute.
pub fn wait() {
    use std::os::fd::AsRawFd;
    let Ok(f) = std::fs::File::open(lock_file()) else { return };
    let until = Instant::now() + Duration::from_secs(180);
    while unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } != 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The library's thread for it. `free`: nobody has a session. `changed`: the locked screen is drawn again.
pub fn mind(between: &Between, free: &dyn Fn() -> bool, ends: &dyn Fn() -> bool, changed: &dyn Fn()) {
    let mut looked: Option<Instant> = None;
    while !ends() {
        std::thread::sleep(Duration::from_millis(500));
        let quiet = || free() && !ends() && !between.busy.load(Ordering::SeqCst) && !jobs::QUEUE_BUSY.load(Ordering::SeqCst)
            && runtime::update_in_progress().is_none() && play::all_alive().is_empty();
        // (now and then by itself: the owner may have changed something)
        if !quiet() || !AGAIN.load(Ordering::SeqCst) && looked.is_some_and(|t| t.elapsed() < Duration::from_secs(300)) {
            continue;
        }
        let Some(work) = work() else { continue };
        AGAIN.store(false, Ordering::SeqCst);
        looked = Some(Instant::now());
        if !round(&quiet, changed) {
            AGAIN.store(true, Ordering::SeqCst);
        }
        // (minutes for each game: whoever has something to put in place needn't wait for that)
        drop(work);
        if !super::ahead::round(&quiet, changed) {
            AGAIN.store(true, Ordering::SeqCst);
        }
        progress().working = false;
        changed();
    }
}

/// Whether nothing is left to do.
fn round(quiet: &dyn Fn() -> bool, changed: &dyn Fn()) -> bool {
    let settings = Settings::load();
    super::files::settle(&Runtime::current(&settings));
    let all = todo(&settings, &super::contents::all());
    let mut done: Done = read_json(&file());
    done.games.retain(|id, _| all.iter().any(|t| t.id == *id));
    let mut left: Vec<&Todo> = all.iter().filter(|t| !t.is_ready(&done)).collect();
    let anew: Vec<String> = left.iter().map(|t| t.id.clone()).collect();
    // the games of one prefix after each other
    left.sort_by(|a, b| a.prefix.cmp(&b.prefix));
    let failed = |done: &Done| all.iter().filter(|t| done.games.get(&t.id).is_some_and(|m| m.of == t.of && m.failed >= 2)).map(|t| t.title.clone()).collect::<Vec<_>>();
    let tell = |left: usize, done: &Done, title: Option<&String>| {
        *progress() = Progress { done: all.len() - left, of: all.len(), working: left > 0, title: title.cloned(), failed: failed(done) };
        changed();
    };
    tell(left.len(), &done, None);
    let mut made = 0;
    // twice, those that fail
    for _ in 0..2 {
        for t in std::mem::take(&mut left) {
            if !quiet() {
                return false;
            }
            progress().title = Some(t.title.clone());
            let ok = match std::fs::create_dir_all(super::dir()).ok().and_then(|()| hold()) {
                Some(_held) => t.make(),
                None => false,
            };
            let m = done.games.entry(t.id.clone()).or_default();
            *m = Made { failed: if ok { 0 } else if m.of == t.of { m.failed + 1 } else { 1 }, of: t.of.clone() };
            if m.failed == 1 {
                left.push(t);
            } else if m.failed > 1 {
                eprintln!("pogue: arcade mode: {} couldn't be made ready", t.title);
            }
            if let Err(e) = write_json(&file(), &done) {
                eprintln!("pogue: arcade mode: {e}");
            }
            let still = all.iter().filter(|t| !t.is_ready(&done)).count();
            made += ok as u64;
            tell(still, &done, None);
        }
    }
    if made > 0 || all.iter().any(|t| anew.contains(&t.id) && done.games.get(&t.id).is_some_and(|m| m.failed > 0)) {
        super::log::tell(super::log::What::GamesReady { count: made, failed: failed(&done).into_iter().take(20).collect() });
    }
    true
}
