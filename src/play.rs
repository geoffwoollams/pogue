//! Starting games, stopping them, and keeping play time.
//!
//! Every start goes through `pogue --run <package>`, from the library, a launcher or Steam alike. That process
//! starts the runner's Wine on the app in a process group of its own, writes a running marker (~/.local/share/pogue/play/<key>.running,
//! holding its pid, start time and, once Wine is started, the game's process group, prefix and wineserver) and, when the
//! game exits, adds the session to the app's play record. Stopping a game is a SIGTERM to that process, which asks the
//! game's windows to close, stops its process group and the prefix's wineserver if that wasn't enough (Closing), then
//! records the time; a game that hasn't closed after
//! STOP_GRACE is killed from the marker (process group, wineserver -k, the --run process) and recorded as stopped.
//! A marker whose process is gone, or isn't a Pogue --run process any more (a pid used again), is removed.
//!
//! A whole Windows booted in DOSBox-X (guestos.rs) is never killed by Stop: its disk could be damaged. Its marker says
//! so (`os=1`); Stop asks Windows to shut down (the --run process tells winevdm, again at each Stop), and the marker
//! says since when (`stopping=`). Once it has had SHUTDOWN_GRACE, the library offers Force quit (force_stop).
use crate::apps::App;
use crate::runtime::Runtime;
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Mutex;
use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct Record {
    pub seconds: u64,
    pub last_played: u64,
    pub sessions: u64,
    pub last_exit: Option<i32>,
    pub last_log: Option<PathBuf>,
    pub last_crash: Option<PathBuf>,
    pub last_error: Option<String>,
    pub last_stopped: bool,
    /// What to tell the player about the last run, which didn't fail: one of several instances ended early.
    pub last_note: Option<String>,
    /// It didn't start, since the player is to say first whether it may without these: updates and extra content that aren't
    /// where they were.
    pub last_asks: Option<Asks>,
    /// How long the last run lasted.
    pub last_seconds: u64,
    /// The last run that ended well (closed by itself without an error, or stopped, or played a while), for crash
    /// reports: a crash after one on another version points at what changed.
    pub last_good: Option<GoodRun>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Asks {
    pub names: Vec<String>,
    /// It was being started for several players.
    pub several: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct GoodRun {
    /// When it started (seconds since 1970), and how long it ran.
    pub at: u64,
    pub seconds: u64,
    pub pogue: String,
    /// The runner's release tag (or what its Wine says, for a folder of the user's own).
    pub wine: String,
}

/// The version of the Wine whose wineserver is `ws` (a runner's bin/wineserver): its release tag.
fn wine_of(ws: &std::path::Path) -> String {
    let root = ws.parent().and_then(|b| b.parent());
    root.and_then(|r| std::fs::read_to_string(r.join("INSTALLED_TAG")).ok()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
        .or_else(|| root.map(|r| format!("own folder {}", r.display())))
        .unwrap_or_default()
}

fn record_path(key: &str) -> PathBuf {
    paths::play_dir().join(format!("{key}.json"))
}
fn marker_path(key: &str) -> PathBuf {
    paths::play_dir().join(format!("{key}.running"))
}

pub fn record(key: &str) -> Record {
    record_in(&record_path(key))
}

fn record_in(file: &Path) -> Record {
    std::fs::read(file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

/// The games' play records and running markers, read again only when something in their folder changed: every record and
/// marker is made, replaced (by a rename) and removed there, which changes the folder's own date.
#[derive(Default)]
pub struct Records {
    dir: PathBuf,
    /// The folder's date when it was last read.
    date: Option<SystemTime>,
    /// Per game, the file its record was read from: its date, size and inode.
    files: HashMap<String, (SystemTime, u64, u64)>,
    all: HashMap<String, Record>,
    markers: Vec<String>,
    changes: u64,
}

impl Records {
    pub fn get(&self, key: &str) -> Option<&Record> {
        self.all.get(key)
    }

    /// Whether a start asked for at this time is over already, without having played: it says why, or asks something.
    pub fn is_over(&self, key: &str, since: SystemTime) -> bool {
        self.files.get(key).is_some_and(|f| f.0 >= since) && self.get(key).is_some_and(|r| r.last_asks.is_some() || r.last_error.is_some()) && alive_pid(key).is_none()
    }

    /// Goes up whenever a record changed.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    pub fn look(&mut self) {
        self.look_in(&paths::play_dir());
    }

    fn look_in(&mut self, dir: &Path) {
        let date = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
        // (another change just after the last look can have left the same date: dates are only so fine)
        let old = date.is_some_and(|d| SystemTime::now().duration_since(d).is_ok_and(|e| e > Duration::from_secs(3)));
        if self.dir == dir && date.is_some() && self.date == date {
            return;
        }
        if self.dir != dir {
            *self = Records { dir: dir.to_path_buf(), changes: self.changes + 1, ..Default::default() };
        }
        self.date = date.filter(|_| old);
        self.markers.clear();
        let mut there = HashMap::new();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if let Some(key) = n.strip_suffix(".running") {
                self.markers.push(key.to_string());
            } else if let Some((key, m)) = n.strip_suffix(".json").and_then(|k| Some((k, std::fs::metadata(e.path()).ok()?))) {
                let stamp = (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), m.ino());
                if self.files.get(key) != Some(&stamp) {
                    self.all.insert(key.to_string(), record_in(&e.path()));
                    self.changes += 1;
                }
                there.insert(key.to_string(), stamp);
            }
        }
        if self.all.len() != there.len() {
            self.all.retain(|k, _| there.contains_key(k));
            self.changes += 1;
        }
        self.files = there;
    }

    /// Like `all_running` and `all_alive`, of the markers there were at the last look.
    pub fn running(&self) -> Vec<String> {
        self.markers.iter().filter(|k| running(k).is_some()).cloned().collect()
    }
    pub fn alive(&self) -> Vec<String> {
        self.markers.iter().filter(|k| alive_pid(k).is_some()).cloned().collect()
    }
}

/// When each game was last played that has a record here.
pub fn last_played() -> Vec<(String, u64)> {
    let mut r = Records::default();
    r.look();
    r.all.into_iter().map(|(k, r)| (k, r.last_played)).collect()
}

fn save_record(key: &str, r: &Record) {
    if let Ok(d) = serde_json::to_vec_pretty(r) {
        let _ = util::write_atomic(&record_path(key), &d);
    }
}

fn alive(pid: i32) -> bool {
    pid > 0 && unsafe { libc::kill(pid, 0) } == 0
}

/// How long a game has to close by itself, and save, once Stop has asked its windows to.
pub const CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(7);
/// How long Stop waits for the --run process to end the game (CLOSE_WAIT, then a few seconds) before killing both.
pub const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(14);

/// The same for this game: a console's runner says how long its own take, and gets 2 seconds more to end them itself.
fn stop_grace(key: &str) -> std::time::Duration {
    use crate::consoles::Console;
    let console = Console::ALL.into_iter().find(|c| key.strip_prefix(c.source().key()).is_some_and(|k| k.starts_with(':')));
    console.map_or(STOP_GRACE, |c| c.runner().stop_wait() + std::time::Duration::from_secs(2))
}
/// How long a game that hangs is given when the owner's desk has it closed: a runner writes its saves then.
pub fn asked_for(key: &str) -> std::time::Duration {
    stop_grace(key).clamp(CLOSE_WAIT + std::time::Duration::from_secs(1), std::time::Duration::from_secs(10))
}
/// How long a start waits for the same game's previous run to finish shutting its prefix down.
const SHUTDOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(60);
/// How long a booted Windows has to shut down before Force quit is offered.
pub const SHUTDOWN_GRACE: u64 = 30;

/// A running marker: the --run process, when it started, and what to kill if it doesn't stop.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Marker {
    pub pid: i32,
    pub start: u64,
    pub pgid: i32,
    /// When the --run process and the first one of `pgid` began, as `began` says it; 0: not known.
    pub run_began: u64,
    pub group_began: u64,
    pub prefix: Option<PathBuf>,
    pub wineserver: Option<PathBuf>,
    /// A whole Windows booted in DOSBox-X: Stop asks it to shut down, and never kills it.
    pub os: bool,
    /// When it was asked to shut down, or a game's windows to close (seconds since 1970), 0 before.
    pub stopping: u64,
    /// When the game itself was gone and only Wine's own processes were left shutting down (seconds since 1970), 0
    /// before: the game counts as not running from then (`running()`), while the --run process lives on until the
    /// prefix has shut down and the session is recorded.
    pub exited: u64,
    /// What the controllers' rule knows this start by (controllers.rs).
    pub name: String,
    /// The controller it was given isn't plugged in: its name.
    pub waits: String,
    /// The updates and extra content it was started without, since they aren't where they were.
    pub without: String,
}

impl Marker {
    /// `key=value` lines; a marker from before them is the pid alone.
    pub fn parse(text: &str) -> Option<Marker> {
        let mut m = Marker::default();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            match line.split_once('=') {
                Some(("pid", v)) => m.pid = v.trim().parse().ok()?,
                Some(("start", v)) => m.start = v.trim().parse().unwrap_or(0),
                Some(("pgid", v)) => m.pgid = v.trim().parse().unwrap_or(0),
                Some(("run_began", v)) => m.run_began = v.trim().parse().unwrap_or(0),
                Some(("group_began", v)) => m.group_began = v.trim().parse().unwrap_or(0),
                Some(("prefix", v)) if !v.is_empty() => m.prefix = Some(PathBuf::from(v)),
                Some(("wineserver", v)) if !v.is_empty() => m.wineserver = Some(PathBuf::from(v)),
                Some(("os", v)) => m.os = v.trim() == "1",
                Some(("stopping", v)) => m.stopping = v.trim().parse().unwrap_or(0),
                Some(("exited", v)) => m.exited = v.trim().parse().unwrap_or(0),
                Some(("name", v)) => m.name = v.trim().to_string(),
                Some(("waits", v)) => m.waits = v.trim().to_string(),
                Some(("without", v)) => m.without = v.trim().to_string(),
                Some(_) => {}
                None => m.pid = line.parse().ok()?,
            }
        }
        (m.pid > 0).then_some(m)
    }

    fn text(&self) -> String {
        let mut t = format!("pid={}\nstart={}\npgid={}\n", self.pid, self.start, self.pgid);
        for (name, n) in [("run_began", self.run_began), ("group_began", self.group_began)].into_iter().filter(|n| n.1 > 0) {
            t += &format!("{name}={n}\n");
        }
        if let Some(p) = &self.prefix {
            t += &format!("prefix={}\n", p.display());
        }
        if let Some(w) = &self.wineserver {
            t += &format!("wineserver={}\n", w.display());
        }
        if self.os {
            t += "os=1\n";
        }
        if self.stopping > 0 {
            t += &format!("stopping={}\n", self.stopping);
        }
        if self.exited > 0 {
            t += &format!("exited={}\n", self.exited);
        }
        for (name, v) in [("name", &self.name), ("waits", &self.waits), ("without", &self.without)].into_iter().filter(|n| !n.1.is_empty()) {
            t += &format!("{name}={}\n", v.replace('\n', " "));
        }
        t
    }
}

/// Whether `pid` is a Pogue --run process, or one that plays a game's file (open_android.rs) (and not some other program given the pid of one that ended).
fn is_run_process(pid: i32) -> bool {
    if !alive(pid) {
        return false;
    }
    match std::fs::read(format!("/proc/{pid}/cmdline")) {
        Ok(cmdline) => cmdline.split(|b| *b == 0).any(|a| a == b"--run" || a == b"--android"),
        Err(_) => true,   // no /proc to ask: the pid alone
    }
}

fn read_marker(key: &str) -> Option<Marker> {
    Marker::parse(&std::fs::read_to_string(marker_path(key)).ok()?)
}

/// The marker of a game whose --run process is alive (still shutting down Wine, or not); a marker left by one that
/// isn't is removed.
fn live_marker(key: &str) -> Option<Marker> {
    let path = marker_path(key);
    if !path.exists() {
        return None;
    }
    match read_marker(key) {
        Some(m) if is_run_process(m.pid) => Some(m),
        _ => {
            let _ = std::fs::remove_file(path);
            None
        }
    }
}

/// The pid of the --run process of a running game, if it is running: a game whose own processes are gone (Wine is still
/// shutting its prefix down, see `alive_pid`) isn't. A marker left by a --run process that isn't is removed.
pub fn running(key: &str) -> Option<i32> {
    live_marker(key).filter(|m| m.exited == 0).map(|m| m.pid)
}

/// The pid of the --run process of a game that is running or whose prefix is still shutting down after it.
pub fn alive_pid(key: &str) -> Option<i32> {
    live_marker(key).map(|m| m.pid)
}

/// What the controllers' rule knows a running game's start by.
pub fn start_name(key: &str) -> Option<String> {
    read_marker(key).map(|m| m.name).filter(|n| !n.is_empty())
}

/// The controller a running game waits for: it was given that one, which isn't plugged in.
pub fn waits_for(key: &str) -> Option<String> {
    read_marker(key).map(|m| m.waits).filter(|n| !n.is_empty())
}

/// The updates and extra content a running game was started without.
pub fn without(key: &str) -> Option<String> {
    read_marker(key).map(|m| m.without).filter(|n| !n.is_empty())
}

/// Whether a running game was started for several players, side by side.
pub fn is_for_several(key: &str) -> bool {
    read_marker(key).is_some_and(|m| std::fs::read(format!("/proc/{}/cmdline", m.pgid)).is_ok_and(|c| c.split(|b| *b == 0).any(|a| a == b"--share-screens")))
}

/// A marker of this process, with what is known of its controllers.
fn new_marker(start: u64) -> Marker {
    let me = std::process::id() as i32;
    Marker { pid: me, start, run_began: began(me).unwrap_or(0), name: crate::controllers::start_name().unwrap_or_default(),
             waits: crate::controllers::waits_for().unwrap_or_default(), ..Default::default() }
}

/// Remove every running marker whose game isn't running (Pogue's start, after a crash or a reboot).
pub fn clear_stale_markers() {
    let _ = all_running();
}

/// The keys of every game running now.
pub fn all_running() -> Vec<String> {
    markers_where(|key| running(key).is_some())
}

/// The keys of every game running or whose prefix is still shutting down after it (its session isn't recorded yet).
pub fn all_alive() -> Vec<String> {
    markers_where(|key| alive_pid(key).is_some())
}

fn markers_where(f: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(paths::play_dir()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if let Some(key) = n.strip_suffix(".running") {
                if f(key) {
                    out.push(key.to_string());
                }
            }
        }
    }
    out
}

/// Bring a running game's window to the front (restoring it when minimised). Whether a window was found.
pub fn focus(key: &str) -> bool {
    let Some(m) = running(key).and_then(|_| read_marker(key)) else { return false };
    let others: Vec<i32> = all_running().iter().filter(|k| *k != key).filter_map(|k| read_marker(k)).map(|o| o.pgid).collect();
    crate::focus::focus_game(&crate::focus::Game { pgid: m.pgid, prefix: m.prefix.as_deref() }, &others,
                             std::time::Duration::from_secs(2))
}

/// Ask a running game to stop; if it hasn't after STOP_GRACE, kill it (from a thread: Stop doesn't wait). A booted
/// Windows is asked to shut down, and left to.
pub fn stop(key: &str) {
    if let Some(pid) = running(key).filter(|_| read_marker(key).is_some_and(|m| m.os)) {
        unsafe { libc::kill(pid, libc::SIGTERM) };
        return;
    }
    let key = key.to_string();
    std::thread::spawn(move || { stop_and_wait(&key); });
}

/// A booted Windows asked to shut down: since when (seconds since 1970).
pub fn shutdown_since(key: &str) -> Option<u64> {
    running(key)?;
    read_marker(key).filter(|m| m.os && m.stopping > 0).map(|m| m.stopping)
}

/// What a running game's Stop button does now: stop it, (a booted Windows) shut it down again while it does, or offer
/// Force quit once it has had SHUTDOWN_GRACE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopState {
    Stop,
    /// The game's windows were asked to close: another Stop ends it at once.
    Closing,
    ShuttingDown,
    ForceQuit,
}

pub fn stop_state(key: &str) -> StopState {
    match shutdown_since(key) {
        None if running(key).is_some() && read_marker(key).is_some_and(|m| !m.os && m.stopping > 0) => StopState::Closing,
        None => StopState::Stop,
        Some(t) if util::now().saturating_sub(t) >= SHUTDOWN_GRACE => StopState::ForceQuit,
        Some(_) => StopState::ShuttingDown,
    }
}

/// Whether a running game is a booted Windows (winevdm's DOSBox-X).
pub fn is_booted_windows(key: &str) -> bool {
    running(key).is_some() && read_marker(key).is_some_and(|m| m.os)
}

/// Press Ctrl+Alt+Del in a booted Windows (NT's logon asks for it; 9x's task list): winevdm has DOSBox-X press it.
pub fn ctrl_alt_del(key: &str) {
    if is_booted_windows(key) {
        let _ = std::fs::write(crate::wingames::stop_file(key), "ctrlaltdel");
    }
}

/// Force quit, from a thread: a booted Windows that didn't shut down, ended as a game that didn't stop is.
pub fn force_quit(key: &str) {
    let key = key.to_string();
    std::thread::spawn(move || {
        // winevdm ends DOSBox-X itself first; killed if it hasn't after a few seconds
        let _ = std::fs::write(crate::wingames::stop_file(&key), "force");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < until && running(&key).is_some() {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        if running(&key).is_some() {
            force_stop(&key);
        }
    });
}

/// The Wine a running game uses (beside its wineserver) when it has wine-pogue's in-game menu (pogueoverlay), and its
/// prefix.
fn menu_runner(key: &str) -> Option<(PathBuf, PathBuf, i32)> {
    let m = running(key).and_then(|_| read_marker(key))?;
    let (ws, prefix, pid) = (m.wineserver?, m.prefix?, m.pid);
    let bin = ws.parent()?;
    let root = bin.parent()?;
    let wine = bin.join("wine");
    let has = ["lib/wine", "lib64/wine"].iter()
        .any(|d| root.join(d).join(crate::arch::Arch::HERE.windows_dir()).join("pogueoverlay.exe").is_file());
    (has && wine.is_file()).then_some((wine, prefix, pid))
}

/// Whether a running game has wine-pogue's in-game menu: its runner is a wine-pogue with it.
pub fn has_menu(key: &str) -> bool {
    menu_runner(key).is_some()
}

/// Whether a running game's own menu quits it when View and B are held: wine-pogue's, or a console or Android runner's
/// (pogue-overlay). Stopping it here too would reach it while it saves.
pub fn quits_itself(key: &str) -> bool {
    use crate::consoles::Console;
    let android = crate::others::Source::Android.key();
    let runners = Console::ALL.into_iter().map(|c| c.source().key()).chain([android]);
    runners.into_iter().any(|r| key.strip_prefix(r).is_some_and(|k| k.starts_with(':'))) || has_menu(key)
}

/// Open wine-pogue's in-game menu over a running game (the controller's View and B): `pogueoverlay --open` in its
/// prefix, which asks the menu already running there (or starts it). False when its runner has no menu.
pub fn open_menu(key: &str) -> bool {
    ask_menu(key, "--open")
}

/// Have that menu quit the game (View and B held), for when it can't see the controller itself. A game whose menu is
/// turned off goes on, and so does one with an older wine-pogue.
pub fn quit_by_menu(key: &str) -> bool {
    ask_menu(key, "--quit")
}

fn ask_menu(key: &str, what: &str) -> bool {
    let Some((wine, prefix, pid)) = menu_runner(key) else { return false };
    let mut c = Command::new(&wine);
    util::restore_env(&mut c);
    crate::arcade::layer::join(&mut c, pid);
    c.args(["pogueoverlay.exe", what]).env("WINEPREFIX", &prefix).env("WINEDEBUG", "-all")
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    match c.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || { let _ = child.wait(); });
            true
        }
        Err(_) => false,
    }
}

/// wine-pogue's in-game menu (View and B, or Shift+Esc) for a game Pogue starts: the game's own picture above the
/// menu, and its name under it. Its texts, and wine-pogue's own messages, are in Pogue's language. A variable already set (by the player, or the game's settings file, sourced after
/// these) wins.
pub fn overlay_env(title: &str, logo: Option<&std::path::Path>) -> Vec<(&'static str, String)> {
    let mut vars = vec![("WINE_OVERLAY_TITLE", title.to_string()), ("WINE_UWP_LANGUAGE", crate::i18n::current().code.to_string())];
    if let Some(logo) = logo.filter(|p| p.is_file()) {
        vars.push(("WINE_OVERLAY_LOGO", logo.to_string_lossy().to_string()));
    }
    // Reduce motion: the menu doesn't slide in and out, and its stripes stay still
    if crate::settings::Settings::load().reduce_motion {
        vars.push(("WINE_OVERLAY_MOTION", "0".to_string()));
    }
    vars.retain(|(k, _)| std::env::var_os(k).is_none());
    vars
}

/// Stop a game and wait until it has: SIGTERM to its --run process, and after STOP_GRACE everything killed.
/// Returns whether a game was running.
pub fn stop_and_wait(key: &str) -> bool {
    let Some(pid) = running(key) else { return false };
    unsafe { libc::kill(pid, libc::SIGTERM) };
    // a booted Windows: waited for while it shuts down, never killed
    if read_marker(key).is_some_and(|m| m.os) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while std::time::Instant::now() < until && running(key) == Some(pid) {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        return true;
    }
    // (several players' games have longer, and are ended by the --run process itself)
    let grace = if is_for_several(key) { stop_grace(key).max(crate::instances::STOP_WAIT + std::time::Duration::from_secs(4)) } else { stop_grace(key) };
    let until = std::time::Instant::now() + grace;
    while std::time::Instant::now() < until {
        if running(key) != Some(pid) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    if running(key) == Some(pid) {
        force_stop(key);
    }
    true
}

/// Whether the process with the marker's number is still the --run process that wrote it.
fn is_its_run(m: &Marker) -> bool {
    is_run_process(m.pid) && (m.run_began == 0 || began(m.pid) == Some(m.run_began))
}

/// Whether the process group with the marker's number is still the game's: a number is given out again once nothing has it.
fn is_its_group(m: &Marker) -> bool {
    match began(m.pgid) {
        _ if m.group_began == 0 => true,   // from an older Pogue
        Some(b) => b == m.group_began,
        // its first process has ended: what that started is watched by the --run process as long as there is any of it
        None => is_its_run(m),
    }
}

/// When a process began, in the kernel's ticks since the computer was started; also of one that has ended and is still there.
fn began(pid: i32) -> Option<u64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    s.get(s.rfind(')')? + 1..)?.split_whitespace().nth(19)?.parse().ok()
}

/// Kill a game that didn't stop: its process group, its prefix's wineserver, the --run process; then record the
/// session as stopped and remove the marker.
pub fn force_stop(key: &str) {
    let Some(m) = read_marker(key) else { return };
    let group = if is_its_group(&m) { m.pgid } else { -1 };
    let shared = m.pgid > 0 && m.prefix.as_ref().is_some_and(|p| end_beside_others(m.pid, group, p));
    if !shared && m.pgid > 0 && is_its_group(&m) {
        unsafe { libc::kill(-m.pgid, libc::SIGKILL) };
    }
    if let (Some(ws), Some(prefix), false) = (&m.wineserver, &m.prefix, shared) {
        let mut c = Command::new(ws);
        util::restore_env(&mut c);
        crate::arcade::layer::join(&mut c, m.pid);
        let _ = c.arg("-k").env("WINEPREFIX", prefix).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    crate::android::force_stop(key);
    if is_its_run(&m) {
        unsafe { libc::kill(m.pid, libc::SIGKILL) };
    }
    let mut r = record(key);
    if m.start > 0 {
        r.seconds += util::now().saturating_sub(m.start);
        r.last_played = m.start;
        r.sessions += 1;
    }
    r.last_exit = Some(128 + libc::SIGKILL);
    r.last_seconds = if m.start > 0 { util::now().saturating_sub(m.start) } else { 0 };
    r.last_crash = None;
    r.last_error = None;
    r.last_stopped = true;
    save_record(key, &r);
    let _ = std::fs::remove_file(marker_path(key));
    // (once its process is gone, which may have been telling the owner's desk itself)
    let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while is_its_run(&m) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    crate::arcade::log::killed(key);
}

/// Start a game from the GUI: a detached `--run` process, so it keeps running (and keeps time) if the GUI closes.
/// Start a game from the library. `fullscreen`: fullscreen whatever its own "Start in a window" says (the library is
/// fullscreen): its settings file leaves WINE_CORE_WINDOWED unset when UWP_GUI_FULLSCREEN=1 (apps.rs).
/// `several`: for the players chosen for it (instances.rs), with where the library's window is. `disc`: from this one of its discs.
pub fn start(app: &App, fullscreen: bool, several: Option<Option<(i32, i32)>>, disc: Option<u32>) -> Result<(), String> {
    start_from(app, fullscreen, several, &[], &[], disc)
}

/// `with`: who else it starts for, from a lobby in arcade mode. `more`: options of `--run` (controllers.rs).
pub fn start_with(app: &App, fullscreen: bool, several: Option<Option<(i32, i32)>>, with: &[String], more: &[String]) -> Result<(), String> {
    start_from(app, fullscreen, several, with, more, None)
}

fn start_from(app: &App, fullscreen: bool, several: Option<Option<(i32, i32)>>, with: &[String], more: &[String], disc: Option<u32>) -> Result<(), String> {
    // exe_path: Pogue's file may have been replaced (an update, a new build) since it started
    let exe = crate::selfinstall::exe_path().ok_or_else(|| t!("couldn't find Pogue's own program file").to_string())?;
    let mut cmd = Command::new(exe);
    if with.is_empty() {
        cmd.env_remove(crate::arcade::log::WITH_VAR);
    } else {
        cmd.env(crate::arcade::log::WITH_VAR, with.join("\n"));
    }
    if fullscreen {
        cmd.env(FULLSCREEN_VAR, "1");
    } else {
        cmd.env_remove(FULLSCREEN_VAR);
    }
    match several {
        Some(at) => cmd.env(crate::instances::SEVERAL_VAR, at.map(|(x, y)| format!("{x},{y}")).unwrap_or_default()),
        None => cmd.env_remove(crate::instances::SEVERAL_VAR),
    };
    match disc {
        Some(n) => cmd.env(crate::consoles::DISC_VAR, n.to_string()),
        None => cmd.env_remove(crate::consoles::DISC_VAR),
    };
    util::restore_env(&mut cmd)
        .args(["--run", &app.id(), "--from-gui"])
        .args(more)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_or_else(Err, |c| util::reap(Ok(c)))
        .map_err(|e| t!("couldn't start {title}: {e}", title = app.title(), e))
}

use std::os::unix::process::CommandExt;

pub const FULLSCREEN_VAR: &str = "UWP_GUI_FULLSCREEN";

static STOP: AtomicBool = AtomicBool::new(false);
static STOPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
extern "C" fn on_term(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
    STOPS.fetch_add(1, Ordering::SeqCst);
}

/// How many times Stop was asked for (each one asks a booted Windows to shut down again).
pub fn stop_count() -> u32 {
    STOPS.load(Ordering::SeqCst)
}

pub struct Outcome {
    pub exit: i32,
    pub seconds: u64,
    pub stopped: bool,
    pub log: Option<PathBuf>,
    pub crash: Option<PathBuf>,
    pub error: Option<String>,
}

/// A game being played from `--run`: its running marker is written, and SIGTERM (Stop) sets stop_requested.
pub struct Session {
    key: String,
    start: u64,
    /// A controller's own keyboard (the Steam Deck's), held while the game runs (padkeys.rs).
    _pad_keys: crate::padkeys::Grab,
}

/// A game is started or removed by one at a time. None: somebody else has been at it for this many tenths of a second.
/// (Where no lock can be had it goes on without.)
pub fn turn(key: &str, tenths: u64) -> Option<Option<util::Alone>> {
    let until = std::time::Instant::now() + std::time::Duration::from_millis(tenths * 100);
    match util::alone_unless(&format!("game-{}", util::slug(key)), &|| std::time::Instant::now() > until) {
        Ok(Some(one)) => Some(Some(one)),
        Ok(None) => None,
        Err(e) => {
            eprintln!("pogue: {e}");
            Some(None)
        }
    }
}

/// Start a session for `key`, unless the game is running already.
pub fn begin(key: &str, title: &str) -> Result<Session, Outcome> {
    let _ = std::fs::create_dir_all(paths::play_dir());
    // (a game that is being removed has this to itself until it is gone)
    let Some(one) = turn(key, 10) else {
        return Err(Outcome { exit: 1, seconds: 0, stopped: false, log: None, crash: None, error: Some(t!("{title} is being removed", title)) });
    };
    if let Some(pid) = running(key) {
        return Err(Outcome { exit: 1, seconds: 0, stopped: false, log: None, crash: None,
                             error: Some(t!("{title} is already running (process {pid})", title, pid)) });
    }
    // the same game closed a moment ago and its prefix is still shutting down (its --run process records the session
    // and removes its marker when it has): wait for that, so the two never share a marker or race over the prefix
    let until = std::time::Instant::now() + SHUTDOWN_WAIT;
    while alive_pid(key).is_some_and(|pid| pid != std::process::id() as i32) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let mut r = record(key);
    if r.last_note.take().is_some() | r.last_asks.take().is_some() {
        save_record(key, &r);
    }
    let start = util::now();
    let marker = new_marker(start);
    let _ = util::write_atomic(&marker_path(key), marker.text().as_bytes());
    drop(one);
    if !crate::arcade::still_playing() {
        let _ = std::fs::remove_file(marker_path(key));
        return Err(Outcome { exit: 1, seconds: 0, stopped: false, log: None, crash: None, error: Some(t!("this computer is locked").into()) });
    }
    // a runner being replaced now (an update Pogue downloaded while the library stayed usable): this start waits for it,
    // its marker written, so the update either finished first or waits for this game
    while crate::runtime::update_in_progress().is_some() {
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    unsafe {
        libc::signal(libc::SIGTERM, on_term as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_term as libc::sighandler_t);
        libc::signal(libc::SIGHUP, on_term as libc::sighandler_t);
    }
    Ok(Session { key: key.to_string(), start, _pad_keys: crate::padkeys::grab() })
}

/// Have the game that this process starts, or plays, stop.
pub fn ask_to_stop() {
    on_term(libc::SIGTERM);
}

/// Stop was asked for (SIGTERM from the library, or the terminal's Ctrl+C).
pub fn stop_requested() -> bool {
    STOP.load(Ordering::SeqCst)
}

/// A game being stopped: its windows are asked to close first, so that it can save, and it is ended when it is still there
/// after CLOSE_WAIT, when Stop is asked for again, or when it has no window to ask.
#[derive(Default)]
pub struct Closing {
    asked: Option<(std::time::Instant, u32)>,
    ended: bool,
}

impl Closing {
    /// Looked at again and again while the game runs: true once, when it is to be ended now.
    pub fn end_now(&mut self, session: &Session, ask: impl FnOnce() -> bool) -> bool {
        self.next(stop_count(), CLOSE_WAIT, || {
            let asked = ask();
            if asked {
                session.shutting_down();
            }
            asked
        })
    }

    fn next(&mut self, stops: u32, wait: std::time::Duration, ask: impl FnOnce() -> bool) -> bool {
        if stops == 0 || self.ended {
            return false;
        }
        match self.asked {
            Some((at, then)) => self.ended = stops > then || at.elapsed() >= wait,
            None if ask() => self.asked = Some((std::time::Instant::now(), stops)),
            None => self.ended = true,
        }
        self.ended
    }

    pub fn ended(&self) -> bool {
        self.ended
    }
}

/// In the environment of all that a game under Wine starts: the process number of its --run. What has left its process group is
/// still known by it, and Wine's own background processes are the only ones that others may have started.
pub const GAME_VAR: &str = "POGUE_GAME";

/// The processes of a game under Wine that are its own, whatever else runs in its prefix: `run` is its --run process.
fn is_own(pid: i32, run: i32, pgid: i32) -> bool {
    pid == pgid || is_the_games(pid, pgid) || {
        let tag = format!("{GAME_VAR}={run}");
        std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|e| e.split(|b| *b == 0).any(|v| v == tag.as_bytes()))
            && crate::focus::pgid_of(pid as u32).is_some_and(|g| is_the_games(pid, g))
    }
}

fn own_processes(run: i32, pgid: i32) -> Vec<i32> {
    std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter(|p| is_own(*p, run, pgid) && !is_over(*p)).collect()
}

/// Ask the windows of a game under Wine to close: its own, and what else runs in its prefix when no other game does.
pub fn ask_to_close(pgid: i32, prefix: &std::path::Path) -> bool {
    let run = std::process::id() as i32;
    let alone = others_in(prefix, run).is_empty();
    crate::focus::ask_to_close(|pid| {
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let arg0 = String::from_utf8_lossy(cmdline.split(|b| *b == 0).next().unwrap_or(&[])).to_string();
        !is_wine_background(program_name(&arg0)) && (is_own(pid, run, pgid) || alone && crate::focus::in_prefix(pid as u32, prefix))
    })
}

/// End a game under Wine that shares its prefix with others that run now, and only that one: none of Wine's own processes there,
/// which are for all of them. False, with nothing done, when no other game runs there: then the prefix can be ended.
pub fn end_beside_others(run: i32, pgid: i32, prefix: &std::path::Path) -> bool {
    if others_in(prefix, run).is_empty() {
        return false;
    }
    // (again, for what it was just starting)
    for _ in 0..20 {
        let pids = own_processes(run, pgid);
        if pids.is_empty() {
            break;
        }
        crate::procs::signal(&pids, libc::SIGKILL);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    true
}

/// Looked at while a game's prefix shuts down: whether that is for others only, as the game is gone and all that still runs there
/// is other games' or Wine's own. (What nobody's is known to be may be the game's: it is waited for.)
#[derive(Default)]
pub struct LeftToOthers {
    quiet: u32,
    looked: Option<std::time::Instant>,
}

impl LeftToOthers {
    pub fn now(&mut self, run: i32, pgid: i32, prefix: &std::path::Path) -> bool {
        if self.looked.is_some_and(|l| l.elapsed() < std::time::Duration::from_millis(500)) {
            return false;
        }
        self.looked = Some(std::time::Instant::now());
        // (one of them may be about to start another)
        self.quiet = if only_others_left(run, pgid, prefix) { self.quiet + 1 } else { 0 };
        self.quiet >= 3
    }
}

fn only_others_left(run: i32, pgid: i32, prefix: &std::path::Path) -> bool {
    let others = others(prefix, run);
    if others.is_empty() || !own_processes(run, pgid).is_empty() {
        return false;
    }
    std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok())
        .filter(|p| crate::focus::in_prefix(*p as u32, prefix) && crate::focus::pgid_of(*p as u32).is_some_and(|g| is_the_games(*p, g)))
        .all(|p| others.iter().any(|m| is_own(p, m.pid, m.pgid)))
}

/// Whether a process has ended, and is only still there for its parent to see.
fn is_over(pid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| parse_stat(&s)).is_none_or(|(_, zombie)| zombie) || ended_but_there(pid).is_some()
}

impl Session {
    /// Wine (or the launcher) is started, in process group `pgid`: what Stop kills if the game doesn't close.
    pub fn started(&self, pgid: i32, prefix: Option<&std::path::Path>, wineserver: Option<PathBuf>) {
        let m = Marker { pgid, group_began: began(pgid).unwrap_or(0), prefix: prefix.map(|p| p.to_path_buf()), wineserver,
                         without: read_marker(&self.key).map(|m| m.without).unwrap_or_default(), ..new_marker(self.start) };
        let _ = util::write_atomic(&marker_path(&self.key), m.text().as_bytes());
        crate::arcade::log::started(&self.key);
        crate::arcade::keeper::runs_now(pgid);
        // the game's window to the front as soon as it is there: a full-screen game that starts while the library has
        // the focus can stay behind the desktop's panel (KDE keeps a full-screen window above it only while it is
        // active). Looked for every 50 ms for 30 seconds, and once it is active, done: a window the player chooses
        // later isn't taken away.
        if pgid > 0 && std::env::var_os("POGUE_NO_FOCUS").is_none() {
            let (key, prefix) = (self.key.clone(), prefix.map(|p| p.to_path_buf()));
            std::thread::spawn(move || {
                let others: Vec<i32> = all_running().iter().filter(|k| **k != key).filter_map(|k| read_marker(k)).map(|o| o.pgid).collect();
                crate::focus::focus_game(&crate::focus::Game { pgid, prefix: prefix.as_deref() }, &others,
                                         std::time::Duration::from_secs(30));
            });
        }
    }

    /// A booted Windows is started (winevdm, in process group `pgid`): Stop asks it to shut down rather than kill it.
    pub fn started_os(&self, pgid: i32, prefix: &std::path::Path, wineserver: PathBuf) {
        self.started(pgid, Some(prefix), Some(wineserver));
        if let Some(mut m) = read_marker(&self.key) {
            m.os = true;
            let _ = util::write_atomic(&marker_path(&self.key), m.text().as_bytes());
        }
    }

    /// The booted Windows was asked to shut down, or the game's windows to close: the marker says since when (the first time).
    pub fn shutting_down(&self) {
        if let Some(mut m) = read_marker(&self.key).filter(|m| m.stopping == 0) {
            m.stopping = util::now();
            let _ = util::write_atomic(&marker_path(&self.key), m.text().as_bytes());
        }
    }

    /// Remove this session's marker (not one a later start of the same game wrote after the wait in `begin` gave up).
    fn release(&self) {
        if read_marker(&self.key).is_none_or(|m| m.pid == std::process::id() as i32) {
            let _ = std::fs::remove_file(marker_path(&self.key));
        }
    }

    /// The game itself is gone and only Wine's own processes remain: the marker says so, and the game counts as not
    /// running (Play is back) while the prefix shuts down. A booted Windows is never marked: it stays until it has shut down.
    pub fn game_exited(&self) {
        if let Some(mut m) = read_marker(&self.key).filter(|m| !m.os && m.exited == 0 && m.pid == std::process::id() as i32) {
            m.exited = util::now();
            let _ = util::write_atomic(&marker_path(&self.key), m.text().as_bytes());
        }
    }

    /// The game ended: add the session to its play record and remove the running marker.
    pub fn finish(self, exit: i32, stopped: bool, log: Option<PathBuf>, crash: Option<PathBuf>, error: Option<String>) -> Outcome {
        let seconds = util::now().saturating_sub(self.start);
        let mut r = record(&self.key);
        // a run that ended well: closed by itself without an error or a backtrace (or stopped, or played a while
        // before it went wrong)
        if crash.is_none() && error.is_none() && (exit == 0 || stopped || seconds >= 120) {
            let wine = read_marker(&self.key).and_then(|m| m.wineserver).map(|w| wine_of(&w)).unwrap_or_default();
            r.last_good = Some(GoodRun { at: self.start, seconds, pogue: crate::selfinstall::VERSION.to_string(), wine });
        }
        r.last_seconds = seconds;
        r.seconds += seconds;
        r.last_played = self.start;
        r.sessions += 1;
        r.last_exit = Some(exit);
        r.last_log = log.clone();
        r.last_crash = crash.clone();
        r.last_error = error.clone();
        r.last_stopped = stopped;
        save_record(&self.key, &r);
        self.release();
        Outcome { exit, seconds, stopped, log, crash, error }
    }

    /// What to tell the player once it has ended, though it didn't fail.
    pub fn note(&self, what: String) {
        let mut r = record(&self.key);
        r.last_note = Some(what);
        save_record(&self.key, &r);
    }

    /// It is started without these: updates and extra content.
    pub fn without(&self, names: &[String]) {
        if let Some(mut m) = read_marker(&self.key) {
            m.without = names.join(", ");
            let _ = util::write_atomic(&marker_path(&self.key), m.text().as_bytes());
        }
    }

    /// It isn't started before the player has said whether it may without these.
    pub fn asks(self, names: Vec<String>, several: bool) -> Outcome {
        let mut r = record(&self.key);
        r.last_asks = Some(Asks { names, several });
        save_record(&self.key, &r);
        self.release();
        Outcome { exit: 1, seconds: 0, stopped: false, log: None, crash: None, error: None }
    }

    /// It never started: nothing is counted, only the marker removed.
    pub fn abandon(self) {
        self.release();
    }

    /// It didn't start, for this reason: no time is counted, but the reason is kept for the library to show.
    pub fn failed(self, exit: i32, error: String, log: Option<PathBuf>) -> Outcome {
        let mut r = record(&self.key);
        r.last_exit = Some(exit);
        r.last_seconds = 0;
        r.last_log = log.clone();
        r.last_crash = None;
        r.last_error = Some(error.clone());
        r.last_stopped = false;
        save_record(&self.key, &r);
        self.release();
        Outcome { exit, seconds: 0, stopped: false, log, crash: None, error: Some(error) }
    }
}

/// Where the logs of games that aren't UWP apps (Windows games, other launchers') go.
pub fn own_logs() -> PathBuf {
    paths::gui_data().join("logs")
}

/// The copy of a console runner's own log that is kept beside a run's log.
pub fn runner_log(log: &std::path::Path) -> PathBuf {
    log.with_extension("runner.txt")
}

/// More of a runner's log than its head and its tail together isn't kept: they are large with an emulator's in them.
const RUNNER_LOG_HEAD: usize = 1 << 20;
const RUNNER_LOG_TAIL: usize = 15 << 20;

/// Keep the `log.txt` the runner wrote in its data folder `data` beside the run's `log`, for reports. Only one written
/// since the run began (`since`): a runner that ended before it opened its log leaves the last game's there. Nothing is
/// said when it can't be done.
pub fn keep_runner_log(data: &std::path::Path, log: &std::path::Path, since: std::time::SystemTime) {
    let to = runner_log(log);
    let real = crate::arcade::layer::real(to.clone());
    let _ = std::fs::remove_file(&real);
    let own = data.join("log.txt");
    // (files are stamped by a clock that is a tick or so behind)
    let since = since - std::time::Duration::from_millis(50);
    if !open_log(&own).and_then(|f| f.metadata()?.modified()).is_ok_and(|t| t >= since) {
        return;
    }
    let Ok((first, last, _)) = crate::diag::read_ends(&own, RUNNER_LOG_HEAD, RUNNER_LOG_TAIL) else { return };
    let made = std::fs::OpenOptions::new().write(true).create_new(true).open(real);
    let _ = made.and_then(|mut f| {
        f.write_all(&first)?;
        if let Some(last) = last {
            f.write_all(b"\n\n[... the middle of the runner's log is left out ...]\n\n")?;
            f.write_all(&last)?;
        }
        keep_open(&to, &f);
        Ok(())
    });
}

/// A new log file for a game's start, `run-<key>-<time>.log`; the oldest beyond eight are removed, with what is kept
/// beside them.
pub fn new_log(key: &str) -> (PathBuf, Option<std::fs::File>) {
    let dir = crate::arcade::layer::real(own_logs());
    let _ = std::fs::create_dir_all(&dir);
    let stem = format!("run-{key}-");
    prune_own_logs(&dir, &stem);
    let name = format!("{stem}{}.log", util::now());
    let p = own_logs().join(&name);
    // appending: Wine's processes and Pogue write to it at once, each at the end, never over each other's lines
    let f = std::fs::OpenOptions::new().create(true).append(true).custom_flags(libc::O_NOFOLLOW).open(dir.join(name)).ok();
    if let Some(f) = &f {
        keep_open(&p, f);
    }
    (p, f)
}

/// Make room in `dir` for one more log of the game with this stem: the newest seven stay, each with what is beside it.
fn prune_own_logs(dir: &std::path::Path, stem: &str) {
    let mut old: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir).into_iter().flatten().flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            is_log_of(&n, stem) && n.ends_with(".log")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    old.sort();
    while old.len() >= 8 {
        let (_, p) = old.remove(0);
        for f in [runner_log(&p), p.with_extension("crash.txt"), p] {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// Whether a file is a log of the game with this stem: its time follows at once (not more of another game's id).
fn is_log_of(name: &str, stem: &str) -> bool {
    name.strip_prefix(stem).and_then(|rest| rest.split_once('.')).is_some_and(|(at, _)| !at.is_empty() && at.bytes().all(|b| b.is_ascii_digit()))
}

/// The logs this process made, by their names. The game may have put something else in their place since.
static LOGS: Mutex<Vec<(PathBuf, std::fs::File)>> = Mutex::new(Vec::new());

fn keep_open(p: &std::path::Path, f: &std::fs::File) {
    if let Ok(f) = f.try_clone() {
        let mut all = LOGS.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|l| l.0 != p);
        all.push((p.into(), f));
    }
}

/// A log to be read: the very file this process made, or else one by its name, if it is a file of this account and no link.
pub fn open_log(p: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::fd::AsRawFd;
    if let Some((_, f)) = LOGS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|l| l.0 == p) {
        return std::fs::File::open(format!("/proc/self/fd/{}", f.as_raw_fd()));
    }
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(p)?;
    let m = f.metadata()?;
    if !m.is_file() || m.uid() != unsafe { libc::geteuid() } {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok(f)
}

/// All that is in a log. Programs write bytes of any kind.
pub fn read_log(p: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let mut b = Vec::new();
    open_log(p).ok()?.read_to_end(&mut b).ok()?;
    Some(String::from_utf8_lossy(&b).into_owned())
}

/// Write lines of Pogue's own to a log this process made.
pub fn add_to_log(p: &std::path::Path, lines: &[String]) {
    if let Some((_, f)) = LOGS.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().find(|l| l.0 == p) {
        for l in lines {
            let _ = writeln!(f, "{l}");
        }
    }
}

/// Wine's own background processes (by program name, lower case): they run for as long as the prefix does.
const WINE_BACKGROUND: &[&str] = &["wineserver", "services.exe", "winedevice.exe", "plugplay.exe", "svchost.exe", "explorer.exe",
    "rpcss.exe", "wineboot.exe", "rundll32.exe", "conhost.exe", "pogueoverlay.exe", "wine", "wine64", "wine-preloader", "wine64-preloader"];

fn is_wine_background(name: &str) -> bool {
    WINE_BACKGROUND.contains(&name.to_ascii_lowercase().as_str())
}

/// The program name of a process's first argument: `C:\windows\system32\explorer.exe` -> `explorer.exe`.
fn program_name(arg0: &str) -> &str {
    arg0.rsplit(['\\', '/']).next().unwrap_or(arg0)
}

/// The process group of a /proc/<pid>/stat line, and whether the process is a zombie.
fn parse_stat(stat: &str) -> Option<(i32, bool)> {
    let rest = stat.get(stat.rfind(')')? + 1..)?;
    let mut f = rest.split_whitespace();
    let state = f.next()?;
    let _ppid = f.next()?;
    let pgrp = f.next()?.parse().ok()?;
    Some((pgrp, state == "Z"))
}

/// How a program ended that isn't gone yet, as `wait` will tell it: a graphics driver can hold on to it for a minute or two after
/// its last instruction, its saves long on the disk. None: it runs.
pub fn ended_but_there(pid: i32) -> Option<std::process::ExitStatus> {
    const EXITING: u32 = 0x4;
    let fields = |p: &std::path::Path| -> Option<Vec<String>> {
        let s = std::fs::read_to_string(p).ok()?;
        Some(s.get(s.rfind(')')? + 1..)?.split_whitespace().map(String::from).collect())
    };
    let base = PathBuf::from(format!("/proc/{pid}"));
    // (a program may go on when its first thread has ended)
    for t in std::fs::read_dir(base.join("task")).ok()?.flatten() {
        if fields(&t.path().join("stat")).is_some_and(|f| f.get(6).and_then(|n| n.parse::<u32>().ok()).is_none_or(|n| n & EXITING == 0)) {
            return None;
        }
    }
    let status = fields(&base.join("stat"))?.get(49)?.parse().ok()?;
    Some(std::os::unix::process::ExitStatusExt::from_raw(status))
}

/// Wait until the game's own processes are gone from its process group `pgid` (only Wine's background ones left, for a
/// moment: a launcher may start the game just as it exits). `on_stop` is called while it waits whenever Stop was asked.
pub fn wait_game_gone(pgid: i32, mut on_stop: impl FnMut()) {
    let mut quiet = 0;
    // (one that is known to be the game's is enough: the others needn't be looked for while it is there)
    let mut known: Option<i32> = None;
    loop {
        if stop_requested() {
            on_stop();
        }
        known = known.filter(|p| is_the_games(*p, pgid));
        if known.is_none() {
            match game_process(pgid) {
                Ok(found) => known = found,
                // where /proc can't be read the game is taken as running until the prefix is gone
                Err(_) => known = Some(0),
            }
        }
        quiet = if known.is_none() { quiet + 1 } else { 0 };
        if quiet >= 3 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// Whether this process is in the game's process group, still running, and none of Wine's own background ones: the game, or what
/// it started.
fn is_the_games(pid: i32, pgid: i32) -> bool {
    let Some((pgrp, zombie)) = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| parse_stat(&s)) else { return false };
    if pgrp != pgid || zombie || ended_but_there(pid).is_some() {
        return false;
    }
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let arg0 = String::from_utf8_lossy(cmdline.split(|b| *b == 0).next().unwrap_or(&[])).to_string();
    arg0.is_empty() || !is_wine_background(program_name(&arg0))
}

/// A process of the game's, if there is one.
fn game_process(pgid: i32) -> std::io::Result<Option<i32>> {
    Ok(std::fs::read_dir("/proc")?.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).find(|pid| is_the_games(*pid, pgid)))
}

/// The --run mode's work: run the game to the end and record it (with the runner's Wine; what wine-pogue's run-app.sh did before pogue15).
pub fn run_game(rt: &Runtime, app: &App, open: Option<&str>) -> Outcome {
    let key = app.play_key();
    let session = match begin(&key, app.title()) {
        Ok(s) => s,
        Err(o) => return o,
    };
    let _held = crate::controllers::hold();
    crate::runtime::wait_for_prefix(&app.prefix);
    // a settings file from before UWP_GUI_FULLSCREEN: written again, so it can make way for it
    if std::env::var_os(FULLSCREEN_VAR).is_some() {
        if let Ok(text) = std::fs::read_to_string(&app.settings_file) {
            if text.lines().any(|l| l.trim() == "export WINE_CORE_WINDOWED=1") {
                let _ = crate::export::app_options(rt, app).save(&app.settings_file);
            }
        }
    }
    let prepared = match prepare(rt, app, open) {
        Ok(Some(p)) => p,
        Ok(None) => return session.finish(-1, true, None, None, None),
        Err(e) => return session.failed(1, e, None),
    };
    let Prepared { mut cmd, log, net } = prepared;
    let run = std::process::id() as i32;
    cmd.env(GAME_VAR, run.to_string());
    let visitor = crate::arcade::visitor().is_some();
    if let Some((_, base, _)) = store_saves(app).filter(|_| !visitor) {
        crate::history::ready(&base);
    }
    if !crate::netlimit::server_fits(&app.prefix, net) {
        return session.failed(1, crate::netlimit::other_level(), None);
    }
    let mut child = match crate::netlimit::spawn(cmd, net) {
        Ok(c) => c,
        Err(e) => return session.failed(127, crate::netlimit::why(net, &e, || t!("couldn't start Wine: {e}", e)), Some(log)),
    };
    let pgid = child.id() as i32;
    session.started(pgid, Some(&app.prefix), Some(rt.wine_bin().join("wineserver")));
    let mut closing = Closing::default();
    let ask = || ask_to_close(pgid, &app.prefix);
    let status = loop {
        if closing.end_now(&session, ask) && !end_beside_others(run, pgid, &app.prefix) {
            unsafe { libc::kill(-pgid, libc::SIGTERM) };
            rt.kill_prefix(&app.prefix);
        }
        match child.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or_else(|| 128 + std::os::unix::process::ExitStatusExt::signal(&s).unwrap_or(0)),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(250)),
            Err(_) => break -1,
        }
    };
    // the game's own processes gone (a launcher stub's child exits while the game runs on in the prefix): only Wine's
    // background processes left means the game is over for the library, which shows Play while the prefix shuts down
    wait_game_gone(pgid, || {
        if closing.end_now(&session, ask) && !end_beside_others(run, pgid, &app.prefix) {
            rt.kill_prefix(&app.prefix);
        }
    });
    session.game_exited();
    // let the prefix shut down first, so the exit line is the log's last (Stop ends it at once)
    let mut ws = rt.wine_cmd("wineserver", &app.prefix);
    if let Ok(mut w) = ws.arg("-w").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        let mut left = LeftToOthers::default();
        loop {
            if closing.end_now(&session, ask) && !end_beside_others(run, pgid, &app.prefix) {
                rt.kill_prefix(&app.prefix);
            }
            let ended = stop_requested() && !others_in(&app.prefix, run).is_empty() && own_processes(run, pgid).is_empty();
            if ended || left.now(run, pgid, &app.prefix) {
                // (Wine goes on for the others)
                let _ = w.kill();
                let _ = w.wait();
                break;
            }
            match w.try_wait() {
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(250)),
                _ => break,
            }
        }
    }
    let stopped = stop_requested();
    add_to_log(&log, &[format!("=== process exited with status {status} at {} ===", local_time("%H:%M:%S"))]);
    let mut crash = None;
    let crash_src = app.prefix.join("drive_c/crash.txt");
    if let Ok(mut from) = open_log(&crash_src) {
        let to = log.with_extension("crash.txt");
        let _ = std::fs::remove_file(&to);
        let made = std::fs::OpenOptions::new().write(true).create_new(true).open(&to);
        if made.and_then(|mut f| { std::io::copy(&mut from, &mut f)?; keep_open(&to, &f); Ok(()) }).is_ok() {
            crash = Some(to);
        }
    }
    if let Some((h, base, units)) = store_saves(app).filter(|_| !visitor) {
        if let Err(e) = h.take(&base, &units) {
            eprintln!("pogue: the saves weren't copied: {e}");
        }
    }
    prune_logs(&format!("run-{key}-"));
    let error = (status != 0 && !stopped).then(|| no_dotnet(&log).or_else(|| last_wine_message(&log))).flatten();
    session.finish(status, stopped, Some(log), crash, error)
}

/// A Store app's earlier saves, the folder they are from, and what is copied of it: all the app's own folders but those for
/// temporary files, and what Xbox Live would keep for it.
pub fn store_saves(app: &App) -> Option<(crate::history::History, PathBuf, Vec<String>)> {
    const NOT_KEPT: [&str; 5] = ["tempstate", "localcache", "ac", "temp", "inetcache"];
    let data = app.data_dir.canonicalize().ok().filter(|d| d.is_dir())?;
    let history = crate::history::History::of(&app.play_key(), 1);
    let user = crate::saves::user_dir(&app.prefix).and_then(|u| u.canonicalize().ok()).filter(|u| data.starts_with(u));
    let base = user.clone().unwrap_or_else(|| data.clone());
    let own = std::fs::read_dir(&data).ok()?.flatten().map(|e| e.path());
    let mut units: Vec<PathBuf> = own.filter(|p| !NOT_KEPT.contains(&p.file_name().unwrap_or_default().to_string_lossy().to_lowercase().as_str())).collect();
    if let Some(store) = user.map(|u| u.join("AppData/Local/wine-pogue/titlestorage")).filter(|s| s.is_dir()) {
        let id = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let stored = crate::export::userfiles::stored(&store);
        let mine = history.own_ids(stored.iter().map(id).collect(), |new| crate::export::userfiles::named_in(&app.app_dir, new));
        units.extend(stored.into_iter().filter(|p| mine.contains(&id(p))));
    }
    units.sort();
    Some((history, base.clone(), crate::consoles::within(&base, units)))
}

struct Prepared {
    cmd: Command,
    log: PathBuf,
    /// What Pogue itself has to limit it to.
    net: crate::netlimit::Net,
}

/// The runner for a game (runtime.rs). In an installation yet to move to the one runner there is today, a game set to one of
/// the older types keeps it, but a 32-bit game never gets the 64-bit-only one when another is installed.
pub fn runner_for(settings: &crate::settings::Settings, app: &App) -> Runtime {
    let want = crate::apps::AppOptions::load_with_defaults(&app.settings_file, false, false).runner;
    let rt = Runtime::choose(settings, want);
    if !rt.has_32bit() && rt.kind.is_some() && is_x86(app) {
        if let Some(k) = crate::runtime::installed_kinds().into_iter().find(|k| *k != crate::runtime::RunnerKind::Only64) {
            return Runtime::runner(k);
        }
    }
    rt
}

/// A 32-bit (x86) package, or a neutral one whose .NET program runs as 32-bit (a Windows 8.x C# app preferring 32-bit).
fn is_x86(app: &App) -> bool {
    let Ok(manifest) = std::fs::read_to_string(app.app_dir.join("AppxManifest.xml")) else { return false };
    let manifest = crate::manifest::strip_comments(&manifest);
    if util::xml_attr(&manifest, "Identity", "ProcessorArchitecture").is_some_and(|a| a.eq_ignore_ascii_case("x86")) {
        return true;
    }
    util::xml_attr(&manifest, "Application", "Executable")
        .and_then(|e| util::find_case_insensitive(&app.app_dir, &e.replace('\\', "/")))
        .is_some_and(|exe| crate::iso::il_runs_32bit(&exe))
}

/// Everything before Wine starts: the prefix brought up to date, the environment (the app's defaults, its conf, the
/// user's settings file), the log. None: it was stopped meanwhile.
fn prepare(rt: &Runtime, app: &App, open: Option<&str>) -> Result<Option<Prepared>, String> {
    if !rt.installed() {
        return Err(t!("wine-pogue isn't installed: open Pogue once, it downloads the runner").into());
    }
    rt.stage_dev_quietly()?;
    if !rt.wine().is_file() {
        return Err(t!("no Wine in {folder}", folder = rt.root.display()));
    }
    if !app.app_dir.is_dir() {
        return Err(t!("{name} is not set up in {folder}", name = app.name, folder = app.prefix.display()));
    }
    if is_x86(app) && !rt.has_32bit() {
        return Err(t!("{title} is a 32-bit game and the 64-bit-only runner can't run it. It needs wine-pogue: check for updates in Settings.", title = app.title()));
    }
    let (_, exe) = crate::uwp::package_info(rt, &app.app_dir)?;
    // the program chosen in the game's Options instead of the manifest's
    let exe = match crate::apps::AppOptions::load_with_defaults(&app.settings_file, false, false).exe {
        Some(e) => {
            if !util::find_case_insensitive(&app.app_dir, &e).is_some_and(|p| p.is_file()) {
                return Err(t!("{program}, chosen in {title}'s Options to start instead of {exe}, isn't in its package any more", program = e, title = app.title(), exe));
            }
            e
        }
        None => exe,
    };
    if !crate::uwp::ready_prefix(rt, &app.prefix) {
        return Ok(None);
    }

    // the environment: Wine's, then wine-pogue's defaults for the app (which Wine would apply itself: set here first, so the
    // settings file can add to them, as to the add-ons list), then the app's conf and the user's settings file, in bash
    let logs = paths::uwp_logs();
    let mut env = Command::new("bash");
    util::restore_env(&mut env);
    rt.wine_env(&mut env, &app.prefix);
    env.env("WINEDLLOVERRIDES", std::env::var("UWP_DLLOVERRIDES").unwrap_or_else(|_| "winemenubuilder.exe=d;mscoree=d".into()))
        .env("WINEDEBUG", std::env::var("WINEDEBUG").unwrap_or_else(|_| "err+all,fixme-all".into()))
        .env("DXVK_LOG_LEVEL", std::env::var("DXVK_LOG_LEVEL").unwrap_or_else(|_| "warn".into()))
        .env("DXVK_LOG_PATH", &logs)
        // the pointer hidden until the mouse moves, unless the app's settings file says otherwise
        .env("WINE_POINTER", crate::apps::Pointer::default().key())
        // full screen even when the app last asked to launch windowed (wine-pogue's patch 0905); its settings file's
        // Start in a window (WINE_CORE_WINDOWED) still wins
        .env("WINE_CORE_FULLSCREEN", "1");
    if let Some(o) = open {
        // the file or link the app was asked to open (a file type it registered): Wine passes it to the app's Activated
        env.env("UWP_OPEN_FILE", o);
    }
    // the game's own picture: its square tile, else its wide tile, else its icon
    let logo = [&app.square_image, &app.wide_image, &app.icon].into_iter().flatten().find(|p| p.is_file());
    env.envs(overlay_env(app.title(), logo.map(|p| p.as_path())));
    // the player: name, picture, skin and parental controls (Settings' Player profile), which a game's own settings can still change
    for (k, v) in crate::settings::Settings::load().xbox_env() {
        if std::env::var_os(k).is_none() {
            env.env(k, v);
        }
    }
    for (k, v) in crate::export::defaults_vars(rt, &app.name) {
        if std::env::var_os(&k).is_none() {
            env.env(k, v);
        }
    }
    let conf = crate::export::conf_text(rt, &app.name).unwrap_or_default();
    // Pogue runs the conf itself (wine-pogue's own copy, or its builtin one for other runners): Wine doesn't again
    env.env("WINE_UWP_CONF_DONE", "1");
    let out = env
        .args(["-c", r#"PREFIX="$1"; { eval "$2"; } </dev/null >&2; if [ -f "$3" ]; then source "$3" </dev/null >&2; fi; env -0"#, "bash"])
        .arg(&app.prefix).arg(&conf).arg(&app.settings_file)
        .stdin(Stdio::null()).stderr(Stdio::piped()).output()
        .map_err(|e| t!("couldn't run bash: {e}", e))?;
    if std::fs::read_to_string(&app.settings_file).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound) {
        return Err(util::unreadable_options(&app.settings_file));
    }
    if !out.status.success() {
        return Err(t!("{file} has an error: {e}", file = app.settings_file.display(), e = String::from_utf8_lossy(&out.stderr).trim()));
    }
    let mut vars: Vec<(String, String)> = out.stdout.split(|b| *b == 0)
        .filter_map(|kv| { let s = String::from_utf8_lossy(kv); s.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())) })
        .filter(|(k, _)| !matches!(k.as_str(), "_" | "SHLVL" | "OLDPWD" | "PWD"))
        .collect();
    // the add-ons: wine-pogue's and the conf's as they are, then the Store's free ones not turned off and the ones typed in
    // that the catalogue doesn't say are paid (dlc.rs)
    let opts = crate::apps::AppOptions::load_with_defaults(&app.settings_file, false, false);
    let typed: Vec<&str> = opts.dlc.lines().map(crate::dlc::store_id_of).filter(|e| !e.is_empty()).collect();
    let current = vars.iter().find(|(k, _)| k == "WINE_APP_STORE_PACKAGES").map(|(_, v)| v.clone()).unwrap_or_default();
    let base: Vec<&str> = current.split(';').map(str::trim)
        .filter(|e| !e.is_empty() && !typed.iter().any(|t| t.eq_ignore_ascii_case(crate::dlc::store_id_of(e)))).collect();
    let extra = crate::dlc::extra_entries(crate::dlc::fetch_if_missing(rt, app).as_ref(), &opts.dlc, &opts.dlc_off);
    let packages = crate::dlc::merge(&base.join(";"), &extra);
    vars.retain(|(k, _)| k != "WINE_APP_STORE_PACKAGES");
    if !packages.is_empty() {
        vars.push(("WINE_APP_STORE_PACKAGES".into(), packages));
    }
    let mut wrapper: Vec<String> = vars.iter().find(|(k, _)| k == "UWP_WRAPPER").map(|(_, v)| v.split_whitespace().map(String::from).collect()).unwrap_or_default();
    if crate::arcade::keeper::instead(wrapper.iter().any(|w| w == "gamemoderun")) {
        wrapper.retain(|w| w != "gamemoderun");
    }

    std::fs::create_dir_all(&logs).map_err(|e| format!("{}: {e}", logs.display()))?;
    let log = logs.join(format!("run-{}-{}.log", app.play_key(), local_time("%Y%m%d-%H%M%S")));
    let _ = std::fs::remove_file(logs.join("latest.log"));
    let _ = std::os::unix::fs::symlink(&log, logs.join("latest.log"));
    let _ = std::fs::remove_file(app.prefix.join("drive_c/crash.txt"));
    // everything appends: wineserver inherits the handle and may keep writing after the app exits
    let f = std::fs::OpenOptions::new().create(true).append(true).custom_flags(libc::O_NOFOLLOW).open(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    keep_open(&log, &f);
    let f2 = f.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = match wrapper.split_first() {
        Some((w, rest)) => {
            let mut c = Command::new(w);
            c.args(rest).arg(rt.wine());
            c
        }
        None => Command::new(rt.wine()),
    };
    cmd.arg(&exe)
        .current_dir(&app.app_dir)
        .env_clear()
        .envs(vars)
        .stdin(Stdio::null())
        .stdout(f)
        .stderr(f2)
        .process_group(0);
    let own = crate::export::app_options(rt, app);
    let net = crate::netlimit::Net::of(own.net, own.net_suggested(), crate::netlimit::On::WinePogue);
    let left = crate::netlimit::on_wine_pogue(&mut cmd, rt, net, false);
    if net == crate::netlimit::Net::Remote && own.block_net_default {
        // (or wine-pogue would block it, as its defaults for the game say)
        cmd.env(crate::netlimit::WINE_BLOCK_NET, "0");
    }
    Ok(Some(Prepared { cmd, log, net: left }))
}

/// The time now, formatted with strftime.
fn local_time(fmt: &str) -> String {
    local_time_of(util::now(), fmt)
}

/// A time (seconds since 1970) here, written as strftime has it.
pub fn local_time_of(at: u64, fmt: &str) -> String {
    unsafe {
        let t = at as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let mut buf = [0u8; 64];
        let f = std::ffi::CString::new(fmt).unwrap_or_default();
        let n = libc::strftime(buf.as_mut_ptr() as *mut libc::c_char, buf.len(), f.as_ptr(), &tm);
        String::from_utf8_lossy(&buf[..n]).to_string()
    }
}

/// Keep the newest 8 logs and backtraces of an app (version).
fn prune_logs(stem: &str) {
    for ext in [".log", ".crash.txt"] {
        let mut found: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(paths::uwp_logs()).into_iter().flatten().flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with(stem) && n[stem.len()..].starts_with(|c: char| c.is_ascii_digit()) && n.ends_with(ext)
                    && (ext == ".crash.txt" || !n.ends_with(".crash.txt"))
            })
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, p) in found.into_iter().skip(8) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// The games that run in this prefix now, by their process groups, but for the one with this --run process.
pub fn others_in(prefix: &std::path::Path, own: i32) -> Vec<i32> {
    others(prefix, own).iter().map(|m| m.pgid).collect()
}

fn others(prefix: &std::path::Path, own: i32) -> Vec<Marker> {
    let real = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let prefix = real(prefix);
    all_running().iter().filter_map(|k| read_marker(k))
        .filter(|m| m.pid != own && m.pgid > 0 && m.prefix.as_ref().is_some_and(|p| real(p) == prefix)).collect()
}

/// What Wine said about why an app can't start ("wine: ... needs the framework package ..."), from its log.
fn last_wine_message(log: &std::path::Path) -> Option<String> {
    let text = read_log(log)?;
    text.lines().rev()
        .find(|l| l.starts_with("wine: ") && !l.starts_with("wine: preparing"))
        .map(|l| l.trim_start_matches("wine: ").to_string())
}

/// That the .NET an app can't start without couldn't be downloaded as it began (wine-pogue does that then, and tries it again at
/// the next start), from its log: "FAILED", what and why, with a tab between them.
fn no_dotnet(log: &std::path::Path) -> Option<String> {
    let text = read_log(log)?;
    let why = text.lines().find_map(|l| {
        let (what, why) = l.strip_prefix("FAILED\t")?.split_once('\t')?;
        (what.starts_with("Microsoft.NETCore.App/") || what.starts_with("WinMetadata/")).then_some(why)
    })?;
    // "<address>: <urlopen error [Errno -3] Temporary failure in name resolution>"
    let short = why.split_once("<urlopen error ").and_then(|(_, w)| w.split_once('>')).map_or(why, |(w, _)| w);
    let short = short.strip_prefix("[Errno ").and_then(|w| w.split_once("] ")).map_or(short, |(_, w)| w);
    Some(t!("couldn't download {name}: {why}", name = ".NET", why = short.trim().chars().take(200).collect::<String>()))
}

/// The games running now (or still shutting their prefix down), other than one this process started.
pub fn others_running() -> Vec<String> {
    let own = std::process::id() as i32;
    all_alive().into_iter().filter(|k| alive_pid(k) != Some(own)).collect()
}

/// Wait until no game is running (a runtime update replaces the Wine they run on). A game being started by this
/// process (--run, staging a newer wine-pogue build before Wine starts) isn't waited for: it would wait for itself.
pub fn wait_until_idle(ctx: &crate::jobs::Ctx) {
    let mut said = false;
    loop {
        let running = others_running();
        if running.is_empty() || ctx.cancelled() {
            return;
        }
        if !said {
            ctx.step(format!("Waiting for {} to close", running.join(", ")));
            said = true;
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runners_log_is_kept_when_it_is_this_runs() {
        use std::time::{Duration, SystemTime};
        let dir = std::env::temp_dir().join(format!("pogue-runner-log-{}", std::process::id()));
        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let log = dir.join("run-xbox360:made-up-1.log");
        let (kept, own) = (runner_log(&log), data.join("log.txt"));
        assert_eq!(kept, dir.join("run-xbox360:made-up-1.runner.txt"));
        let now = SystemTime::now();
        // none, then the last game's
        keep_runner_log(&data, &log, now);
        assert!(!kept.exists());
        std::fs::write(&own, "the last game's").unwrap();
        std::fs::File::options().write(true).open(&own).unwrap().set_modified(now - Duration::from_secs(60)).unwrap();
        keep_runner_log(&data, &log, now);
        assert!(!kept.exists());
        std::fs::write(&own, "this game's").unwrap();
        keep_runner_log(&data, &log, now);
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "this game's");
        // a long one: its first and last parts
        let mut long = vec![b'm'; 20 << 20];
        long[..5].copy_from_slice(b"first");
        let at = long.len() - 4;
        long[at..].copy_from_slice(b"last");
        std::fs::write(&own, long).unwrap();
        keep_runner_log(&data, &log, now);
        let got = std::fs::read(&kept).unwrap();
        assert!(got.len() > 16 << 20 && got.len() < (16 << 20) + 100);
        assert!(got.starts_with(b"first") && got.ends_with(b"last"));
        assert!(String::from_utf8_lossy(&got).contains("the middle of the runner's log is left out"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_logs_go_with_what_is_beside_them() {
        let dir = std::env::temp_dir().join(format!("pogue-prune-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let start = std::time::SystemTime::now() - std::time::Duration::from_secs(1000);
        for i in 0..10 {
            for ext in ["log", "runner.txt"] {
                let f = dir.join(format!("run-ps2:made-up-{i}.{ext}"));
                std::fs::write(&f, "x").unwrap();
                std::fs::File::options().write(true).open(&f).unwrap().set_modified(start + std::time::Duration::from_secs(i)).unwrap();
            }
        }
        prune_own_logs(&dir, "run-ps2:made-up-");
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        left.sort();
        let want: Vec<String> = (3..10).flat_map(|i| [format!("run-ps2:made-up-{i}.log"), format!("run-ps2:made-up-{i}.runner.txt")]).collect();
        assert_eq!(left, want);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_games_logs_are_its_own() {
        assert!(is_log_of("run-win:doom-1700000000.log", "run-win:doom-"));
        assert!(!is_log_of("run-win:doom-2-1700000000.log", "run-win:doom-"));
        assert!(!is_log_of("run-win:doom-two-1700000000.log", "run-win:doom-"));
        assert!(is_log_of("run-win:doom-2-1700000000.log", "run-win:doom-2-"));
    }

    #[test]
    fn a_program_that_ended_is_not_taken_for_one_that_runs() {
        use std::os::unix::process::ExitStatusExt;
        let mut c = Command::new("sh").args(["-c", "read x; exit 3"]).stdin(Stdio::piped()).spawn().unwrap();
        let pid = c.id() as i32;
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(ended_but_there(pid), None);
        // (nobody has waited for it: it is still there)
        drop(c.stdin.take());
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(ended_but_there(pid).and_then(|s| s.code()), Some(3));
        c.wait().unwrap();
        let mut c = Command::new("sleep").arg("60").spawn().unwrap();
        c.kill().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(ended_but_there(c.id() as i32).and_then(|s| s.signal()), Some(libc::SIGKILL));
        c.wait().unwrap();
        assert_eq!(ended_but_there(pid), None);
    }

    #[test]
    fn records_are_read_when_they_change() {
        let dir = std::env::temp_dir().join(format!("pogue-records-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let save = |k: &str, seconds: u64| util::write_atomic(&dir.join(format!("{k}.json")), &serde_json::to_vec(&Record { seconds, ..Default::default() }).unwrap()).unwrap();
        let seconds = |r: &Records, k: &str| r.get(k).map(|r| r.seconds);
        let mut r = Records::default();
        r.look_in(&dir);
        assert_eq!((seconds(&r, "a"), r.markers.len()), (None, 0));
        // changes one right after another, within one tick of the file system's clock
        for n in 1..20 {
            save("a", n);
            r.look_in(&dir);
            assert_eq!(seconds(&r, "a"), Some(n));
        }
        save("b", 5);
        std::fs::write(dir.join("a.running"), "").unwrap();
        r.look_in(&dir);
        assert_eq!((seconds(&r, "a"), seconds(&r, "b"), r.markers.clone()), (Some(19), Some(5), vec!["a".to_string()]));
        // nothing new: the same count, whether the folder is read again or not
        let n = r.changes();
        r.look_in(&dir);
        std::fs::File::open(&dir).unwrap().set_modified(SystemTime::now() - Duration::from_secs(60)).unwrap();
        r.look_in(&dir);
        r.look_in(&dir);
        assert!(r.date.is_some());
        assert_eq!(r.changes(), n);
        std::fs::remove_file(dir.join("b.json")).unwrap();
        std::fs::remove_file(dir.join("a.running")).unwrap();
        r.look_in(&dir);
        assert_eq!((seconds(&r, "a"), seconds(&r, "b"), r.markers.len()), (Some(19), None, 0));
        assert!(r.changes() > n);
        // another player's folder
        let other = dir.join("other");
        r.look_in(&other);
        assert_eq!(seconds(&r, "a"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_playstation_3_game_gets_longer_to_close() {
        let s = |k| stop_grace(k).as_secs();
        assert_eq!((s("ps3:bcus98362"), s("ps2:slus-20439"), s("xbox:4d530064"), s("some.app")), (32, 17, 17, 14));
    }

    #[test]
    fn a_game_is_asked_to_close_before_it_is_ended() {
        let long = Duration::from_secs(60);
        // nobody pressed Stop
        let mut c = Closing::default();
        assert!(!c.next(0, long, || panic!("asked")));
        // asked once, ended by a second Stop, and that once
        assert!(!c.next(1, long, || true) && !c.next(1, long, || panic!("asked again")) && !c.ended());
        assert!(c.next(2, long, || panic!("asked again")) && c.ended() && !c.next(3, long, || panic!("asked again")));
        // still there when its time is over
        let mut c = Closing::default();
        assert!(!c.next(1, Duration::ZERO, || true) && c.next(1, Duration::ZERO, || true));
        // nothing to ask
        assert!(Closing::default().next(1, long, || false));
    }

    #[test]
    fn marker_formats() {
        assert_eq!(Marker::parse("1234\n"), Some(Marker { pid: 1234, ..Default::default() }));
        let m = Marker { pid: 42, start: 1700000000, pgid: 43, prefix: Some("/p/x".into()), wineserver: Some("/w/wineserver".into()), ..Default::default() };
        assert_eq!(Marker::parse(&m.text()), Some(m));
        // a booted Windows, shutting down
        let m = Marker { pid: 42, start: 1700000000, pgid: 43, os: true, stopping: 1700000100, ..Default::default() };
        assert_eq!(Marker::parse(&m.text()), Some(m));
        // a game whose prefix is shutting down
        let m = Marker { pid: 42, start: 1700000000, pgid: 43, exited: 1700000100, ..Default::default() };
        assert_eq!(Marker::parse(&m.text()), Some(m));
        assert_eq!(Marker::parse("pid=7\n").map(|m| m.exited), Some(0));
        assert_eq!(Marker::parse("pid=0\n"), None);
        assert_eq!(Marker::parse(""), None);
        assert_eq!(Marker::parse("garbage\n"), None);
        assert_eq!(Marker::parse("pid=7\nfuture=1\n").map(|m| m.pid), Some(7));
    }

    #[test]
    fn only_the_games_own_group_is_ended() {
        use std::os::unix::process::CommandExt;
        let mut c = std::process::Command::new("sleep").arg("60").process_group(0).spawn().unwrap();
        let pgid = c.id() as i32;
        let its = Marker { pid: 1, pgid, group_began: began(pgid).unwrap(), ..Default::default() };
        assert!(its.group_began > 0 && is_its_group(&its));
        assert_eq!(Marker::parse(&its.text()), Some(its.clone()));
        // another has its number now
        assert!(!is_its_group(&Marker { group_began: its.group_began - 1, ..its.clone() }));
        // a marker of an older Pogue doesn't say
        assert!(is_its_group(&Marker { group_began: 0, ..its.clone() }));
        c.kill().unwrap();
        c.wait().unwrap();
        // nothing has it, and nobody watches it
        assert!(!is_its_group(&its));
        // this process is no --run process, whenever it began
        let me = std::process::id() as i32;
        assert!(!is_its_run(&Marker { pid: me, run_began: began(me).unwrap(), ..Default::default() }));
    }

    #[test]
    fn wine_background_names() {
        assert_eq!(program_name(r"C:\windows\system32\explorer.exe"), "explorer.exe");
        assert_eq!(program_name("/opt/wine/bin/wineserver"), "wineserver");
        assert!(is_wine_background(program_name(r"C:\windows\system32\Services.EXE")));
        assert!(is_wine_background(program_name("/x/bin/wineserver")));
        assert!(!is_wine_background(program_name(r"C:\windows\syswow64\winevdm.exe")));
        assert!(!is_wine_background(program_name("Minesweeper.exe")));
    }

    #[test]
    fn stat_parsing() {
        // the command may hold spaces and parentheses
        assert_eq!(parse_stat("123 (my (game) x) S 1 456 456 0 -1 0"), Some((456, false)));
        assert_eq!(parse_stat("123 (wine) Z 1 789 789 0"), Some((789, true)));
        assert_eq!(parse_stat("garbage"), None);
    }

    #[test]
    fn game_processes_of_a_group() {
        // this test's own process group holds the test binary, which isn't a Wine background process
        let pgid = unsafe { libc::getpgid(0) };
        let found = game_process(pgid).unwrap().unwrap();
        assert!(is_the_games(found, pgid) && !is_the_games(found, i32::MAX));
        assert_eq!(game_process(i32::MAX).unwrap(), None);
        wait_game_gone(i32::MAX, || ());
    }

    #[test]
    fn run_process_check() {
        // this test binary is alive but isn't a --run process; a pid that doesn't exist isn't either
        assert!(!is_run_process(std::process::id() as i32));
        assert!(!is_run_process(i32::MAX));
        assert!(!is_run_process(0));
    }

    #[test]
    fn what_is_kept_of_a_store_apps_saves() {
        let d = std::env::temp_dir().join(format!("pogue-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let user = d.join("prefix/drive_c/users/player");
        let store = "AppData/Local/wine-pogue/titlestorage/json/users/xuid_1/scids";
        for f in ["AppData/Local/Packages/A.Game_x/LocalState/save.dat", "AppData/Local/Packages/A.Game_x/Settings/settings.dat", "AppData/Local/Packages/A.Game_x/TempState/log",
                  "AppData/Local/Packages/A.Game_x/LocalCache/big", "AppData/Local/Packages/Other_x/LocalState/save.dat", &format!("{store}/aaaa-1/f"), &format!("{store}/bbbb-2/f")] {
            std::fs::create_dir_all(user.join(f).parent().unwrap()).unwrap();
            std::fs::write(user.join(f), b"x").unwrap();
        }
        std::fs::create_dir_all(d.join("app")).unwrap();
        std::fs::write(d.join("app/xboxservices.config"), b"{\"scid\": \"AAAA-1\"}").unwrap();
        let app = App { name: format!("Test.Kept{}", std::process::id()), prefix: d.join("prefix"), app_dir: d.join("app"), data_dir: user.join("AppData/Local/Packages/A.Game_x"), ..Default::default() };
        let (h, base, units) = store_saves(&app).unwrap();
        h.give(&util::delete).unwrap();
        assert_eq!(base, user.canonicalize().unwrap());
        assert_eq!(units, ["AppData/Local/Packages/A.Game_x/LocalState", "AppData/Local/Packages/A.Game_x/Settings", &format!("{store}/aaaa-1")]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
