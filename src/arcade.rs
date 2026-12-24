//! Arcade mode: for places where many people play at one computer and one owner minds it. The computer is locked until the
//! owner gives time, from the control app (Pogue Manager, whose protocol crate keeps the time and the session and tells
//! `Mode` below what to do) or here with the owner's code.
//!
//! What each visitor's games write goes into a folder of the session (`sessions/<id>`), never into the owner's own, and is
//! destroyed with the session. A console's runner is given a data folder there, as another player's is (instances.rs), but
//! with copies in place of links, so that nothing a visitor's game does reaches the owner's files. Games that keep their
//! saves elsewhere (Windows games, in their prefix) are only there when the owner allows it for each.
//!
//! Three processes have a part in it: the library (the lock screen, and `Mode`), the `--run` process of the game, and the
//! game. The library writes `now.json`: which session it is, and until when it may play. The `--run` process reads it: it
//! starts nothing without a session, and pauses the game while it is locked and when the time is over, whatever has
//! become of the library.
pub mod contents;
pub mod cover;
mod events;
pub mod log;
pub mod session;
pub mod setup;
pub mod updates;

use crate::consoles::{read_json, write_json, Console};
use crate::net::lobby::Hub;
use crate::{paths, play, procs};
use pogue_arcade_protocol::code::{Code, Wrong};
use pogue_arcade_protocol::message::State;
use pogue_arcade_protocol::station::{Arcade, Options, Station};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Set for a visitor's game and all that it starts: how its processes are found.
const GAME_VAR: &str = "POGUE_ARCADE_GAME";
/// The in-game menu shows the time left from this file (pogue-overlay).
pub const TIME_LEFT_VAR: &str = "POGUE_OVERLAY_TIME_LEFT";
/// How long games that keep their saves have to end.
const END_WAIT: Duration = Duration::from_secs(25);

// ---------------------------------------------------------------------------------------------------------- where it is

/// What the owner set, and the protocol's own files.
pub fn config_dir() -> PathBuf {
    paths::gui_config().join("arcade")
}
fn dir() -> PathBuf {
    paths::gui_data().join("arcade")
}
fn sessions() -> PathBuf {
    dir().join("sessions")
}
fn now_file() -> PathBuf {
    dir().join("now.json")
}
/// When the visitor's time is over, for the in-game menu.
pub fn time_left_file() -> PathBuf {
    dir().join("time-left")
}
/// Markers and play records of visitors' games, in place of the owner's.
pub fn play_dir() -> PathBuf {
    dir().join("play")
}
fn session_dir(session: &str) -> Option<PathBuf> {
    (!session.is_empty() && session.len() <= 64 && session.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| sessions().join(session))
}

/// The protocol's own files.
fn station_dir() -> PathBuf {
    config_dir().join("station")
}

/// A game went wrong: the report on it waits for the owner's desk (Pogue Manager), which alone can send it to Pogue's
/// developer. From the game's own `--run` process, so that it is kept whatever becomes of the library.
pub fn keep_report(app: &crate::apps::App, wine: &str, o: &play::Outcome) {
    let json = crate::crash_report::to_send(app, wine, o.log.as_deref().unwrap_or(Path::new("")));
    if let Err(e) = pogue_arcade_protocol::reports::keep(&station_dir(), app.title(), o.crash.is_some(), json.to_string().as_bytes()) {
        eprintln!("pogue: {e}");
    }
}

/// The owner's code was typed here.
pub fn check_code(typed: &str) -> Result<(), Wrong> {
    let r = code().check(typed);
    if matches!(r, Err(Wrong::Code)) {
        log::tell(log::What::WrongCode);
    }
    r
}

pub fn code() -> Code {
    Code::new(config_dir().join("code"), Arc::new(pogue_arcade_protocol::clock::SystemClock::default()))
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Config {
    pub on: bool,
    /// What the control app calls this computer; empty: its host name.
    pub name: String,
    /// Games visitors may play though these keep their saves between them.
    pub keeps: Vec<String>,
    /// Games they don't get to see.
    pub hidden: Vec<String>,
    /// The owner's own words on the locked screen, by `LOCK_TEXTS`; Pogue's where there are none.
    pub texts: std::collections::BTreeMap<String, String>,
    /// This computer's page in Pogue Manager, for the QR code on the locked screen. Pogue never opens it.
    pub page: String,
    /// Visitors see those at the other computers in arcade mode, and play together with them.
    pub together: bool,
}

/// The heading, and what is below it when nobody is here, when the time is over, when it was locked, and after a restart.
pub const LOCK_TEXTS: [&str; 5] = ["title", "free", "time_up", "locked", "restarted"];
/// The longest address of a page: a longer one makes a code too fine for a phone.
pub const PAGE_MAX: usize = 200;
/// The longest of them, in characters.
pub const LOCK_TEXT_MAX: usize = 200;

impl Config {
    fn file() -> PathBuf {
        config_dir().join("pogue.json")
    }
    pub fn load() -> Config {
        read_json(&Self::file())
    }
    pub fn save(&self) -> Result<(), String> {
        std::fs::create_dir_all(config_dir()).map_err(|e| e.to_string())?;
        write_json(&Self::file(), self)
    }
    pub fn called(&self) -> String {
        let host = || std::fs::read_to_string("/proc/sys/kernel/hostname").map(|h| h.trim().to_string()).unwrap_or_default();
        Some(self.name.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(host)
    }
    /// False: that is no address of a page. Empty: none.
    pub fn set_page(&mut self, page: &str) -> bool {
        let host = page.strip_prefix("https://").or_else(|| page.strip_prefix("http://"));
        let good = page.is_empty() || page.len() <= PAGE_MAX && page.bytes().all(|b| b.is_ascii_graphic()) && host.is_some_and(|h| h.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '['));
        if good {
            self.page = page.into();
        }
        good
    }
    /// The owner's text for the locked screen, if there is one.
    pub fn text(&self, name: &str) -> Option<&str> {
        self.texts.get(name).map(String::as_str).filter(|t| !t.is_empty())
    }
    /// Empty: Pogue's own again.
    pub fn set_text(&mut self, name: &str, text: &str) {
        let text: String = text.split(char::is_control).collect::<Vec<_>>().join(" ").trim().chars().take(LOCK_TEXT_MAX).collect();
        if text.is_empty() {
            self.texts.remove(name);
        } else {
            self.texts.insert(name.into(), text);
        }
    }
    /// Whether visitors may play a game (Pogue's name for it).
    pub fn offers(&self, id: &str) -> bool {
        let allowed = match place_of(id) {
            Place::Own => true,
            Place::Kept => self.keeps.iter().any(|k| k == id),
            Place::No => false,
        };
        allowed && !self.hidden.iter().any(|h| h == id)
    }
}

/// Where a visitor's saves of a game go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Into the session's folder.
    Own,
    /// Where they always are, so the next visitor finds them.
    Kept,
    /// It can't be paused or ended from here: another launcher's, or Android's.
    No,
}

pub fn place_of(id: &str) -> Place {
    use crate::others::Source;
    match crate::others::source_of(id) {
        Some(Source::Linux) => linux_place(Console::Linux.known(id.split_once(':').map_or("", |i| i.1)).as_ref()),
        Some(s) if Console::of(s).is_some() => Place::Own,
        None | Some(Source::Windows) => Place::Kept,
        Some(_) => Place::No,
    }
}

/// A Linux game in a folder may write beside itself, whatever home it is given (Ren'Py's do). An AppImage can't, as long as
/// it has no folder for that beside it.
fn linux_place(k: Option<&crate::consoles::Known>) -> Place {
    let beside = |p: &Path, what: &str| p.with_file_name(format!("{}.{what}", p.file_name().unwrap_or_default().to_string_lossy())).exists();
    match k {
        Some(k) if k.kind == "appimage" && !beside(&k.path, "home") && !beside(&k.path, "config") => Place::Own,
        _ => Place::Kept,
    }
}

// ------------------------------------------------------------------------------------------------------------ on or off

static ON: AtomicU8 = AtomicU8::new(2);

/// The owner uses the whole of Pogue here.
pub static OWNER_HERE: AtomicBool = AtomicBool::new(false);

/// Whether a desk has this computer, or it waits for one (setup.rs). That can give it the owner's code, too.
pub fn has_desk() -> bool {
    station_dir().join("setup.json").is_file() || !read_json::<Vec<serde_json::Value>>(&station_dir().join("owners.json")).is_empty()
}

/// Whether arcade mode is on. It needs a code or a desk: with neither nobody could open it, and it is off.
pub fn is_on() -> bool {
    match ON.load(Ordering::Relaxed) {
        2 => {
            let on = Config::load().on && (code().is_set() || has_desk());
            ON.store(on as u8, Ordering::Relaxed);
            on
        }
        n => n == 1,
    }
}

/// `code`: the owner's, new or as it is.
pub fn turn_on(new_code: Option<&str>) -> Result<(), String> {
    if let Some(c) = new_code {
        std::fs::create_dir_all(config_dir()).map_err(|e| e.to_string())?;
        code().set(c)?;
    }
    if !code().is_set() && !has_desk() {
        return Err(t!("choose a code first").into());
    }
    let mut c = Config::load();
    c.on = true;
    c.save()?;
    start_at_login(true);
    ON.store(1, Ordering::Relaxed);
    Ok(())
}

pub fn turn_off() -> Result<(), String> {
    let mut c = Config::load();
    c.on = false;
    c.save()?;
    start_at_login(false);
    log::tell(log::What::Stopped);
    ON.store(0, Ordering::Relaxed);
    let _ = std::fs::remove_file(now_file());
    let _ = std::fs::remove_file(time_left_file());
    Ok(())
}

/// The desktop starts Pogue when the visitors' account logs in, so that a computer that was started again is locked.
fn start_at_login(on: bool) {
    if let Err(e) = crate::autostart::set(crate::autostart::ARCADE, on) {
        eprintln!("pogue: {e}");
    }
}

/// `pogue --arcade-reset`: for an owner who forgot the code. The desks go too, as one of them would have it locked again.
pub fn reset() -> Result<(), String> {
    code().remove()?;
    for f in ["owners.json", "setup.json"] {
        let f = station_dir().join(f);
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", f.display())),
            _ => {}
        }
    }
    turn_off()
}

// ------------------------------------------------------------------------------------------------------------- the time

/// Milliseconds since the computer started, sleep included: nobody can set this clock.
fn clock() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) };
    t.tv_sec as u64 * 1000 + t.tv_nsec as u64 / 1_000_000
}

fn boot() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default().trim().to_string()
}

/// What the games' processes go by.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Now {
    pub session: String,
    /// Which start of the computer `until` belongs to.
    boot: String,
    /// Until when it may play (`clock`); 0: it is locked.
    until: u64,
}

impl Now {
    fn read() -> Now {
        read_json(&now_file())
    }
    fn write(&self) {
        let _ = std::fs::create_dir_all(dir());
        let _ = write_json(&now_file(), self);
    }
    /// The session that may play now.
    fn playing(&self) -> Option<&str> {
        (session_dir(&self.session).is_some() && self.until > clock() && self.boot == boot()).then_some(self.session.as_str())
    }
}

/// Whether a visitor may play now.
pub fn is_playing() -> bool {
    Now::read().playing().is_some()
}

// ------------------------------------------------------------------------------------------------------- who the visitor is

/// The name a visitor chose. It goes with their session.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Visitor {
    session: String,
    name: String,
}

fn visitor_file() -> PathBuf {
    dir().join("visitor.json")
}

/// What the player here is called in arcade mode when it isn't as the settings have it (`set`): as the visitor chose, or
/// like the computer, as several of them play together.
pub fn player_name(set: &str) -> Option<String> {
    if !is_on() {
        return None;
    }
    let v: Visitor = read_json(&visitor_file());
    if !v.name.is_empty() && v.session == Now::read().session {
        return Some(v.name);
    }
    set.is_empty().then(|| crate::util::clean_gamertag(&Config::load().called())).filter(|n| !n.is_empty())
}

/// The visitor's name for this session, for others and for games; empty: none of their own.
pub fn name_visitor(typed: &str) {
    let session = Now::read().session;
    let of = || crate::net::lobby::player_name(&crate::settings::Settings::load());
    let from = of();
    if session.is_empty() || crate::util::clean_gamertag(typed) == from {
        return;
    }
    if let Err(e) = write_json(&visitor_file(), &Visitor { session, name: crate::util::clean_gamertag(typed) }) {
        eprintln!("pogue: arcade mode: {e}");
    }
    let to = of();
    if from != to {
        log::tell(log::What::Renamed { from, to });
        log::player();
    }
}

// ----------------------------------------------------------------------------------------------- in the --run process

static VISITOR: OnceLock<PathBuf> = OnceLock::new();

/// The folder of the session this process plays for; None outside arcade mode, and in the library.
pub fn visitor() -> Option<&'static Path> {
    VISITOR.get().map(PathBuf::as_path)
}

/// The first thing of a `--run` process: whose saves it plays with. An error for the player when it may not play.
pub fn enter(id: &str) -> Result<(), String> {
    if !is_on() {
        return Ok(());
    }
    if !Config::load().offers(id) {
        return Err(t!("this game isn't there in arcade mode").into());
    }
    // (just unlocked, the games hear of it a moment later: `tick`)
    let mut now = Now::read();
    for _ in 0..8 {
        if now.playing().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        now = Now::read();
    }
    let session = now.playing().ok_or_else(|| t!("this computer is locked").to_string())?.to_string();
    let folder = session_dir(&session).filter(|d| is_folder(d)).ok_or_else(|| t!("this computer is locked").to_string())?;
    std::env::set_var(GAME_VAR, &session);
    std::env::set_var(TIME_LEFT_VAR, time_left_file());
    // (wine-pogue brings DOSBox-X and Electron up to date by itself at a start: here the owner's desk does)
    if updates::from_desk() {
        std::env::set_var("WINE_NO_RUNTIME_DOWNLOADS", "1");
    }
    links_lead_nowhere();
    let _ = VISITOR.set(folder);
    std::thread::spawn(move || mind(&session));
    Ok(())
}

/// What opens a page or a folder on a desktop.
const OPENERS: &[&str] = &["xdg-open", "xdg-email", "open", "gio", "gvfs-open", "gnome-open", "kde-open", "kde-open5", "kde-open6", "kfmclient", "exo-open", "x-www-browser",
                           "www-browser", "sensible-browser", "firefox", "chromium", "chromium-browser", "google-chrome", "nautilus", "dolphin", "xdg-terminal-exec",
                           "x-terminal-emulator"];

/// A link in a visitor's game opens no browser, as that is a way out of Pogue: these programs do nothing for it.
fn links_lead_nowhere() {
    let dir = dir().join("nowhere");
    let made = std::fs::create_dir_all(&dir).is_ok() && OPENERS.iter().all(|o| {
        let f = dir.join(o);
        f.is_file() || (std::fs::write(&f, "#!/bin/sh\nexit 0\n").is_ok() && std::fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o755)).is_ok())
    });
    if !made {
        eprintln!("pogue: arcade mode: {}: couldn't be written", dir.display());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    if let Ok(p) = std::env::join_paths(std::iter::once(dir.clone()).chain(std::env::split_paths(&path))) {
        std::env::set_var("PATH", p);
    }
    std::env::set_var("BROWSER", dir.join("xdg-open"));
    // (nor by asking the desktop's services. On a normal desktop games need them, to keep the screen on)
    if std::env::var_os(session::INSIDE).is_some() {
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");
    }
}

/// Once the game's marker is written: whether it may still play. The library takes a session away first and looks for
/// markers then, so one of the two sees the other.
pub fn still_playing() -> bool {
    let Some(v) = visitor() else { return true };
    Now::read().playing().and_then(session_dir).is_some_and(|d| d == v)
}

/// Pause the game while the computer is locked.
fn mind(session: &str) {
    let mut paused = false;
    loop {
        let now = Now::read();
        if now.session != session {
            // it was ended, and the library closes the game, which has to be awake for that
            if std::mem::take(&mut paused) {
                signal(session, libc::SIGCONT);
            }
        } else if now.playing().is_none() {
            // (again and again: something may have been starting)
            signal(session, libc::SIGSTOP);
            if !std::mem::replace(&mut paused, true) {
                log::tell(log::What::Paused);
            }
        } else if std::mem::take(&mut paused) {
            signal(session, libc::SIGCONT);
            log::tell(log::What::Resumed);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// The processes of a session's games but not Pogue's own, nor Wine's server, which the others wait for.
fn games(session: &str) -> Vec<i32> {
    procs::scan().into_iter()
        .filter(|p| p.var(GAME_VAR) == Some(session))
        .filter(|p| p.comm != "wineserver" && !is_run(p.pid))
        .map(|p| p.pid).collect()
}

fn is_run(pid: i32) -> bool {
    std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| c.split(|b| *b == 0).any(|a| a == b"--run"))
}

fn signal(session: &str, sig: i32) {
    procs::signal(&games(session), sig);
}

// ------------------------------------------------------------------------------------------------------- in the library

/// What the lock screen shows.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    /// None: the visitor plays.
    pub locked: Option<State>,
    pub session: Option<String>,
    /// What the owner wrote last, and when it came.
    pub message: Option<(String, Instant)>,
    /// The game that runs, by name.
    pub game: Option<String>,
    /// It was unlocked: the game is to be brought back to the front.
    pub back: bool,
}

/// The library's side: what the protocol crate calls.
struct Side {
    shown: Arc<Mutex<Shown>>,
    wake: Box<dyn Fn() + Send + Sync>,
    cover: cover::Cover,
    hub: Option<Arc<Hub>>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Station for Side {
    fn begin(&self, session: &str, fresh: bool) {
        begin(session, fresh);
        log::player();
        held(&self.shown).session = Some(session.to_string());
    }
    fn end(&self, session: &str) {
        if let Some(h) = &self.hub {
            h.visitor_gone();
        }
        end(session);
        log::player();
        let mut s = held(&self.shown);
        (s.session, s.message, s.game) = (None, None, None);
        drop(s);
        (self.wake)();
    }
    fn lock(&self, why: State) {
        let mut s = held(&self.shown);
        s.locked = Some(why);
        Now { until: 0, ..Now::read() }.write();
        drop(s);
        self.cover.show();
        (self.wake)();
    }
    fn unlock(&self) {
        let mut s = held(&self.shown);
        s.locked = None;
        s.back = true;
        drop(s);
        self.cover.hide();
        (self.wake)();
    }
    fn warn(&self, minutes: u64) {
        self.cover.tell(tn!(minutes, "{n} minute left", "{n} minutes left"), Duration::from_secs(12));
    }
    fn message(&self, text: &str) {
        held(&self.shown).message = Some((text.to_string(), Instant::now()));
        self.cover.tell(text.to_string(), Duration::from_secs(20));
        (self.wake)();
    }
    fn game(&self) -> Option<String> {
        held(&self.shown).game.clone()
    }
    fn named(&self, name: &str) {
        let mut c = Config::load();
        c.name = name.to_string();
        if let Err(e) = c.save() {
            eprintln!("pogue: arcade mode: {e}");
        }
    }
    fn code(&self, new: &str) -> Result<(), String> {
        std::fs::create_dir_all(config_dir()).map_err(|e| e.to_string())?;
        code().set(new)?;
        (self.wake)();
        Ok(())
    }
}

/// Arcade mode as long as it is on.
pub struct Mode {
    pub shown: Arc<Mutex<Shown>>,
    /// The time and the owners' apps, or why there are none: then it stays locked.
    pub arcade: Result<Arc<Arcade>, String>,
    /// Between the library and what the desk's updates are installed with.
    pub between: Arc<updates::Between>,
    cover: cover::Cover,
    ends: Arc<AtomicBool>,
}

impl Drop for Mode {
    fn drop(&mut self) {
        self.ends.store(true, Ordering::Relaxed);
        log::tell(log::What::Stopped);
    }
}

impl Mode {
    /// `wake` draws the library again. `hub`: where the visitor plays together with others.
    pub fn start(hub: Option<Arc<Hub>>, wake: impl Fn() + Send + Sync + 'static) -> Mode {
        log::tell(log::What::Started);
        log::player();
        // (locked until the crate says otherwise)
        let shown = Arc::new(Mutex::new(Shown { locked: Some(State::Free), ..Default::default() }));
        Now { until: 0, ..Now::read() }.write();
        let wake = Arc::new(wake);
        let (wakes, wakes_too, between) = (wake.clone(), wake.clone(), Arc::new(updates::Between::default()));
        let cover = cover::Cover::new();
        let side = Side { shown: shown.clone(), wake: Box::new(move || wakes()), cover: cover.clone(), hub };
        let mut o = Options::new(station_dir(), &Config::load().called(), env!("CARGO_PKG_VERSION"));
        // (tests, which may not find or be found by a real one)
        if let Some(p) = std::env::var("POGUE_TEST_ARCADE_PORT").ok().and_then(|p| p.parse().ok()) {
            (o.port, o.announce) = (p, false);
        }
        o.updates = Some(updates::options(between.clone(), move || wake()));
        o.contents = Some(contents::options(between.clone(), move || wakes_too()));
        o.has_code = Some(Arc::new(|| code().is_set()));
        let arcade = Arcade::start(o, Arc::new(side)).map(Arc::new);
        let ends = Arc::new(AtomicBool::new(false));
        match &arcade {
            Ok(a) => {
                updates::works();
                let (a, shown, ends) = (a.clone(), shown.clone(), ends.clone());
                std::thread::spawn(move || {
                    let mut alone = Alone::default();
                    while !ends.load(Ordering::Relaxed) {
                        tick(&a, &shown);
                        alone.mind(&shown);
                        std::thread::sleep(Duration::from_millis(300));
                    }
                });
            }
            Err(e) => eprintln!("pogue: arcade mode: {e}"),
        }
        // (a pipe with orders for the open window: debug builds only)
        #[cfg(debug_assertions)]
        if let (Ok(a), Some(pipe)) = (&arcade, std::env::var_os("POGUE_TEST_ORDERS")) {
            let (a, shown) = (a.clone(), shown.clone());
            std::thread::spawn(move || while let Ok(lines) = std::fs::read_to_string(&pipe) {
                lines.lines().for_each(|l| eprintln!("order {l}: {}", order(&a, &shown, l)));
            });
        }
        Mode { shown, arcade, between, cover, ends }
    }

    pub fn now(&self) -> Shown {
        held(&self.shown).clone()
    }
    pub fn set_game(&self, name: Option<String>) {
        held(&self.shown).game = name;
    }
    /// Something for the visitor, over their game.
    pub fn tell(&self, text: String) {
        self.cover.tell(text, Duration::from_secs(12));
    }
    pub fn take_back(&self) -> bool {
        std::mem::take(&mut held(&self.shown).back)
    }
}

/// Tell the games until when they may play. Not while it is locked: `lock` has the last word.
fn tick(a: &Arcade, shown: &Mutex<Shown>) {
    let status = a.status();
    let s = held(shown);
    let (None, State::Playing, Some(session)) = (s.locked, status.state, status.session) else { return };
    let until = clock() + status.left_secs * 1000;
    let was = Now::read();
    // (the seconds left are whole ones)
    if was.session != session.id || was.until.abs_diff(until) > 1500 || was.boot != boot() {
        Now { session: session.id, boot: boot(), until }.write();
        let _ = crate::util::write_atomic(&time_left_file(), until.to_string().as_bytes());
    }
}

/// A game whose `--run` process died: the library holds it while it is locked, as that would have.
#[derive(Default)]
struct Alone {
    looked: Option<Instant>,
    /// The session whose game it stopped.
    held: Option<String>,
}

impl Alone {
    fn mind(&mut self, shown: &Mutex<Shown>) {
        let s = held(shown).clone();
        let Some(session) = s.session.filter(|_| s.locked.is_some()) else {
            // (it goes on, or `end` has closed it)
            if let Some(session) = self.held.take() {
                signal(&session, libc::SIGCONT);
            }
            return;
        };
        if self.looked.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.looked = Some(Instant::now());
        let all: Vec<i32> = procs::scan().into_iter().filter(|p| p.var(GAME_VAR) == Some(&session) && p.comm != "wineserver").map(|p| p.pid).collect();
        if !all.is_empty() && !all.iter().any(|p| is_run(*p)) {
            procs::signal(&all, libc::SIGSTOP);
            self.held = Some(session);
        }
    }
}

// ------------------------------------------------------------------------------------------------------------- sessions

/// Make a session's folder ready, and throw away any other's: a crash may have cut the end of one short.
fn begin(session: &str, fresh: bool) {
    let Some(folder) = session_dir(session) else { return };
    for f in std::fs::read_dir(sessions()).into_iter().flatten().flatten().filter(|f| f.file_name() != session) {
        remove(&f.path());
    }
    if fresh {
        remove(&play_dir());
        log::all_over();
    }
    if let Err(e) = std::fs::create_dir_all(&folder) {
        eprintln!("pogue: arcade mode: {}: {e}", folder.display());
    }
    Now { session: session.into(), ..Default::default() }.write();
}

/// End a session: its games are closed first, or they would write their saves again.
fn end(session: &str) {
    let _ = std::fs::remove_file(now_file());
    close_games(session);
    let Some(folder) = session_dir(session) else { return };
    let until = Instant::now() + Duration::from_secs(5);
    while folder.symlink_metadata().is_ok() && Instant::now() < until {
        remove(&folder);
        if folder.symlink_metadata().is_ok() {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

fn is_folder(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_dir())
}

/// Delete something directly in arcade mode's own folder; a link itself, never what it leads to.
fn remove(p: &Path) {
    let ours = p.parent().is_some_and(|d| d == sessions() || d == dir());
    match p.symlink_metadata() {
        Ok(m) if ours && m.is_dir() => { let _ = std::fs::remove_dir_all(p); }
        Ok(_) if ours => { let _ = std::fs::remove_file(p); }
        _ => {}
    }
}

/// Close the games of a session. One whose saves are kept is asked to; the others' are thrown away in any case.
fn close_games(session: &str) {
    signal(session, libc::SIGCONT);
    let until = Instant::now() + END_WAIT;
    let keys = play::all_alive();
    for k in keys.iter().filter(|k| place_of(k) == Place::Kept) {
        let k = k.clone();
        std::thread::spawn(move || play::stop_and_wait(&k));
    }
    for k in keys.iter().filter(|k| place_of(k) != Place::Kept) {
        play::force_stop(k);
    }
    while play::all_alive().iter().any(|k| place_of(k) == Place::Kept) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    play::all_alive().iter().for_each(|k| play::force_stop(k));
    // whatever they left behind, twice: one may have been starting another
    for _ in 0..2 {
        let left: Vec<i32> = procs::scan().into_iter().filter(|p| p.var(GAME_VAR) == Some(session)).map(|p| p.pid).collect();
        if left.is_empty() {
            break;
        }
        procs::signal(&left, libc::SIGKILL);
        std::thread::sleep(Duration::from_millis(150));
    }
    log::all_over();
}

/// For testing, an order in words: new, time, set or message with what they need, lock, unlock, end, pair (its code and port);
/// anything else tells how it is.
pub fn order(a: &Arcade, shown: &Mutex<Shown>, line: &str) -> String {
    use pogue_arcade_protocol::message::Command;
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    let secs = rest.parse().unwrap_or(0);
    let c = match word {
        "new" => Command::NewSession { secs },
        "time" => Command::AddTime { secs },
        "set" => Command::SetTime { secs },
        "lock" => Command::Lock,
        "unlock" => Command::Unlock,
        "end" => Command::EndSession,
        "message" => Command::Message { text: rest.into() },
        // (as the desk asks for them)
        "games" => return serde_json::json!(contents::games().iter().map(|g| (&g.id, &g.title, &g.kind, g.size, g.shown)).collect::<Vec<_>>()).to_string(),
        "install" => return format!("{:?}", contents::install(Path::new(rest), &|| false, &|| a.status().session.is_some())),
        "remove" => return format!("{:?}", contents::remove(rest)),
        "show" | "hide" => return format!("{:?}", contents::show(rest, word == "show")),
        "settings" => return format!("{:?}", contents::settings()),
        "setting" => {
            let (name, value) = rest.split_once('=').unwrap_or((rest, ""));
            let value = value.parse().map(pogue_arcade_protocol::message::Value::On).unwrap_or_else(|_| pogue_arcade_protocol::message::Value::Text(value.into()));
            return format!("{:?}", contents::set(&updates::Between::default(), name, &value));
        }
        "port" => return a.port().to_string(),
        "check" => return format!("{:?}", check_code(rest)),
        "name" => {
            name_visitor(rest);
            return "ok".into();
        }
        "pair" => return match a.start_pairing() {
            pogue_arcade_protocol::station::Pairing::Code { code, .. } => format!("{code} {}", a.port()),
            other => format!("{other:?}"),
        },
        _ => {
            let (s, now) = (a.status(), held(shown).clone());
            return serde_json::json!({ "state": s.state, "left": s.left_secs, "session": now.session, "locked": now.locked.is_some(), "game": now.game }).to_string();
        }
    };
    a.command(&c).map_or_else(|e| format!("{e:?}"), |()| "ok".into())
}

/// `pogue --test-arcade CODE`: a station without a window, which takes its orders from standard input.
pub fn in_terminal(new_code: Option<&str>) -> i32 {
    if let Err(e) = turn_on(new_code) {
        eprintln!("{e}");
        return 1;
    }
    let mode = Mode::start(None, || {});
    let Ok(a) = &mode.arcade else { return 1 };
    println!("ready");
    for line in std::io::stdin().lines().map_while(Result::ok) {
        println!("{}", order(a, &mode.shown, &line));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_visitors_may_play() {
        let c = Config { keeps: vec!["win:keen".into()], hidden: vec!["psp:x".into()], ..Default::default() };
        assert!(c.offers("nds:a") && c.offers("win:keen"));
        // one that keeps its saves only when the owner said so, and nothing of other launchers and Android
        assert!(!c.offers("win:other") && !c.offers("Some.App") && !c.offers("psp:x"));
        let all = Config { keeps: vec!["steam:1".into(), "android:a".into()], ..Default::default() };
        assert!(!all.offers("steam:1") && !all.offers("android:a"));
    }

    #[test]
    fn a_linux_game_that_may_write_beside_itself() {
        let dir = std::env::temp_dir().join(format!("pogue-beside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let game = |kind: &str| crate::consoles::Known { kind: kind.into(), path: dir.join("A Game.AppImage"), ..Default::default() };
        assert_eq!(linux_place(Some(&game("appimage"))), Place::Own);
        assert_eq!(linux_place(Some(&game("program"))), Place::Kept);
        assert_eq!(linux_place(Some(&game("script"))), Place::Kept);
        assert_eq!(linux_place(None), Place::Kept);
        std::fs::create_dir_all(dir.join("A Game.AppImage.home")).unwrap();
        assert_eq!(linux_place(Some(&game("appimage"))), Place::Kept);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!Config::default().offers("linux:nobody-has-this"));
    }

    #[test]
    fn only_a_page_is_drawn_as_a_code() {
        let mut c = Config::default();
        assert!(c.set_page("https://desk.example:5555/s/3f9a") && c.page.ends_with("3f9a"));
        for bad in ["desk.example", "javascript:alert(1)", "https://", "https:///x", "https://a b", "https://désk/", "file:///etc", &format!("https://a/{}", "x".repeat(PAGE_MAX))] {
            assert!(!c.set_page(bad), "{bad}");
        }
        assert!(c.page.ends_with("3f9a") && c.set_page("http://[fe80::1]:5555/") && c.set_page("") && c.page.is_empty());
    }

    #[test]
    fn a_session_is_a_folder_of_its_own() {
        for bad in ["", "..", "a/b", "../x", "/etc", ".", "a b"] {
            assert_eq!(session_dir(bad), None, "{bad}");
        }
        assert_eq!(session_dir("a1b2").unwrap().parent().unwrap(), sessions());
    }

    #[test]
    fn who_may_play_now() {
        let now = Now { session: "ab".into(), boot: boot(), until: clock() + 60_000 };
        assert_eq!(now.playing(), Some("ab"));
        assert_eq!(Now { until: 0, ..now.clone() }.playing(), None);
        // the time of before the computer was started again is no time
        assert_eq!(Now { boot: "other".into(), ..now.clone() }.playing(), None);
        assert_eq!(Now { session: "../ab".into(), ..now }.playing(), None);
        assert_eq!(Now::default().playing(), None);
    }
}
