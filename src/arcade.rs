//! Arcade mode: for places where many people play at one computer and one owner minds it. The computer is locked until the
//! owner gives time, from the control app (Pogue Manager, whose protocol crate keeps the time and the session and tells
//! `Mode` below what to do) or here with the owner's code.
//!
//! What each visitor's games write goes into a folder of the session (`sessions/<id>`), never into the owner's own, and is
//! destroyed with the session. A console's runner is given a data folder there, as another player's is (instances.rs), but
//! with copies in place of links, so that nothing a visitor's game does reaches the owner's files. Games that keep their
//! saves elsewhere (Windows games, in their prefix) get a layer over the owner's files (layer.rs).
//!
//! Three processes have a part in it: the library (the lock screen, and `Mode`), the `--run` process of the game, and the
//! game. The library writes `now.json`: which session it is, and until when it may play. The `--run` process reads it: it
//! starts nothing without a session, and pauses the game while it is locked and when the time is over, whatever has
//! become of the library.
pub mod ahead;
pub mod contents;
pub mod cover;
pub mod desk;
pub mod files;
pub mod gives;
pub mod keeper;
pub mod layer;
pub mod log;
pub mod own;
pub mod ready;
pub mod saves;
pub mod session;
pub mod setup;
pub mod shaders;
pub mod stuck;
pub mod touched;
pub mod updates;

use crate::consoles::{read_json, write_json, Console};
use crate::net::lobby::Hub;
use crate::{paths, play, procs};
use pogue_arcade_protocol::code::{Code, Wrong};
use pogue_arcade_protocol::message::{NotReady, Player, Preparing, State, Value};
use pogue_arcade_protocol::station::{Arcade, Came, Here, How, NotKept, Options, Saved, Station};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

/// Set for a visitor's game and all that it starts: how its processes are found.
const GAME_VAR: &str = "POGUE_ARCADE_GAME";
/// And which game it is.
const ID_VAR: &str = "POGUE_ARCADE_ID";
/// The in-game menu shows the time left from this file (pogue-overlay).
pub const TIME_LEFT_VAR: &str = "POGUE_OVERLAY_TIME_LEFT";

// ---------------------------------------------------------------------------------------------------------- where it is

/// What the owner set, and the protocol's own files. Not there in a game's view (layer.rs).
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
/// `play_dir` for Pogue itself, also where a game can't write to it.
pub fn own_play_dir() -> PathBuf {
    layer::real(play_dir())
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
    shaders::spoiled();
    let json = crate::crash_report::to_send(app, wine, o.log.as_deref().unwrap_or(Path::new("")));
    if let Err(e) = keeper::report(app.title(), o.crash.is_some(), json.to_string()) {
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
    /// Games they don't get to see.
    pub hidden: Vec<String>,
    /// The owner's own words on the locked screen, by `LOCK_TEXTS`; Pogue's where there are none.
    pub texts: std::collections::BTreeMap<String, String>,
    /// This computer's page in Pogue Manager, for the QR code on the locked screen. Pogue never opens it.
    pub page: String,
    /// Visitors see those at the other computers in arcade mode, and play together with them.
    pub together: bool,
    /// A new visitor isn't asked for a name.
    pub names_not_asked: bool,
    /// It may download what games run on itself while no desk answers.
    pub own_downloads: bool,
    /// The locked screen doesn't say that saves can be kept.
    pub keep_not_asked: bool,
    /// So many minutes after its time ran out a session is closed; 0: never. None: as nobody has set it.
    pub close_after: Option<u32>,
}

/// The heading, and what is below it when nobody is here, when the time is over, when it was locked, and after a restart; and
/// what tells a visitor whose time is over that their saves can be kept.
pub const LOCK_TEXTS: [&str; 6] = ["title", "free", "time_up", "locked", "restarted", "keep"];
pub use pogue_arcade_protocol::station::MOST_CLOSE_AFTER as CLOSE_AFTER_MAX;
/// The longest address of a page: a longer one makes a code too fine for a phone.
pub const PAGE_MAX: usize = 200;
/// The longest of them, in characters.
pub const LOCK_TEXT_MAX: usize = 200;

impl Config {
    fn file() -> PathBuf {
        config_dir().join("pogue.json")
    }
    pub fn load() -> Config {
        if let Some((c, _)) = BEFORE.get() {
            return c.clone();
        }
        Self::read(&Self::file())
    }
    /// None yet is the default. One that is there but can't be read (empty, damaged) counts as on: a computer in arcade mode
    /// stays locked, and what is saved next keeps it so.
    fn read(file: &Path) -> Config {
        match std::fs::read(file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            read => read.ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_else(|| Config { on: true, ..Default::default() }),
        }
    }
    pub fn closes_after(&self) -> u32 {
        self.close_after.unwrap_or(3).min(CLOSE_AFTER_MAX)
    }
    pub fn save(&self) -> Result<(), String> {
        self.write(&Self::file())
    }
    /// On the disk before it takes the old one's place: the power may go at any time.
    fn write(&self, file: &Path) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        crate::util::write_safely(file, &json).map_err(|e| format!("{}: {e}", file.display()))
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
            Place::Layer => layer::works().is_ok(),
            Place::No => false,
        };
        allowed && !self.hidden.iter().any(|h| h == id)
    }
}

/// Where a visitor's saves of a game go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Into the session's folder: its console has one there.
    Own,
    /// Into the session's folder too, as all that it writes anywhere (layer.rs).
    Layer,
    /// It can't be paused or ended from here: another launcher's, or Android's.
    No,
}

pub fn place_of(id: &str) -> Place {
    use crate::others::Source;
    match crate::others::source_of(id) {
        Some(Source::Linux) => linux_place(Console::Linux.known(id.split_once(':').map_or("", |i| i.1)).as_ref()),
        Some(s) if Console::of(s).is_some() => Place::Own,
        None | Some(Source::Windows) => Place::Layer,
        Some(_) => Place::No,
    }
}

/// A Linux game in a folder may write beside itself, whatever home it is given (Ren'Py's do). An AppImage can't, as long as
/// it has no folder for that beside it.
fn linux_place(k: Option<&crate::consoles::Known>) -> Place {
    let beside = |p: &Path, what: &str| p.with_file_name(format!("{}.{what}", p.file_name().unwrap_or_default().to_string_lossy())).exists();
    match k {
        Some(k) if k.kind == "appimage" && !beside(&k.path, "home") && !beside(&k.path, "config") => Place::Own,
        _ => Place::Layer,
    }
}

// ------------------------------------------------------------------------------------------------------------ on or off

static ON: AtomicU8 = AtomicU8::new(2);

/// The owner uses the whole of Pogue here.
pub static OWNER_HERE: AtomicBool = AtomicBool::new(false);

/// What the owner set, and whether there is a desk, as it was before this process went into a game's view.
static BEFORE: OnceLock<(Config, bool)> = OnceLock::new();

/// Whether a desk has this computer, or it waits for one (setup.rs). That can give it the owner's code, too.
pub fn has_desk() -> bool {
    if let Some((_, desk)) = BEFORE.get() {
        return *desk;
    }
    station_dir().join("setup.json").is_file() || !read_json::<Vec<serde_json::Value>>(&station_dir().join("owners.json")).is_empty()
}

/// Whether it is on, as the files say now.
pub fn is_set_up() -> bool {
    // (in a game's view there is only this)
    layer::is_hidden(&config_dir()) || Config::load().on && (code().is_set() || has_desk())
}

/// Whether arcade mode is on. It needs a code or a desk: with neither nobody could open it, and it is off.
pub fn is_on() -> bool {
    match ON.load(Ordering::Relaxed) {
        2 => {
            let on = is_set_up();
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
    for f in [now_file(), visitor_file(), time_left_file()] {
        let _ = std::fs::remove_file(f);
    }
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
    /// It is over, and its games are being ended: they are awake for that, though it is locked.
    ending: bool,
    /// Its visitor takes a break, and the games go on behind the locked screen until then (`clock`). The library says so
    /// again and again: they stand still soon after it is gone.
    away: u64,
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
    /// Whether its games are to stand still.
    fn stands(&self) -> bool {
        self.playing().is_none() && !self.ending && (self.away <= clock() || self.boot != boot())
    }
}

/// Whether a visitor may play now.
pub fn is_playing() -> bool {
    Now::read().playing().is_some()
}

// ------------------------------------------------------------------------------------------------------- who the visitor is

/// Who plays in this session. It goes with it, and never into the owner's settings.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
struct Visitor {
    session: String,
    /// What others see; empty: nobody chose one.
    name: String,
    /// What games get: letters and digits, as they take them.
    in_games: String,
    /// They haven't been asked yet.
    asks: bool,
    /// The desk chose it, and it stays.
    fixed: bool,
    /// What they chose to read; empty: the computer's own.
    language: String,
}

/// What the name is for others, and for games when that is another.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    pub name: String,
    pub in_games: String,
}

fn visitor_file() -> PathBuf {
    dir().join("visitor.json")
}

/// The one whose session it is, if there is one.
fn who() -> Option<Visitor> {
    let session = is_on().then(|| Now::read().session).filter(|s| !s.is_empty())?;
    let v: Visitor = read_json(&visitor_file());
    Some(if v.session == session { v } else { Visitor { session, ..Default::default() } })
}

/// A name for whoever sits at this computer, that games take: "Table 5".
pub fn suggested_name() -> String {
    let called = Config::load().called();
    Some(crate::util::clean_gamertag(&called)).filter(|n| !n.is_empty()).unwrap_or_else(|| crate::util::clean_gamertag(&format!("Station {called}")))
}

/// What the player here is called in games in arcade mode, when it isn't as the settings have it (`set`).
pub fn player_name(set: &str) -> Option<String> {
    if !is_on() {
        return None;
    }
    let v = who();
    match v.filter(|v| !v.in_games.is_empty() || v.asks) {
        Some(v) if !v.in_games.is_empty() => Some(v.in_games),
        // (the owner's gamertag isn't theirs)
        Some(_) => Some(suggested_name()),
        None => set.is_empty().then(suggested_name),
    }
}

/// What others see, when the visitor has a name of their own.
pub fn shown_name() -> Option<String> {
    who().map(|v| v.name).filter(|n| !n.is_empty())
}

/// Whether the visitor is still to be asked for a name.
pub fn asks_name() -> bool {
    who().is_some_and(|v| v.asks) && !Config::load().names_not_asked
}

/// The language of the visitor, when they chose one: the computer's own comes back with the end of their session.
pub fn language() -> Option<String> {
    who().map(|v| v.language).filter(|l| crate::i18n::LANGUAGES.iter().any(|k| k.code == l))
}
/// The language to show everything in, where the settings have this one.
pub fn language_or(set: Option<&str>) -> Option<String> {
    language().or_else(|| set.map(String::from))
}
/// Empty: the computer's own.
pub fn speak(language: &str) {
    let Some(v) = who() else { return };
    if let Err(e) = write_json(&visitor_file(), &Visitor { language: language.into(), ..v }) {
        eprintln!("pogue: arcade mode: {e}");
    }
}

/// Whether the desk chose the name for good.
pub fn name_is_fixed() -> bool {
    who().is_some_and(|v| v.fixed)
}

/// What becomes of a name typed when these are taken nearby.
pub fn name_from(typed: &str, taken: &[String]) -> Named {
    use crate::util::{clean_gamertag, clean_gamertag_shown, GAMERTAG_MAX};
    let (own, typed) = (suggested_name(), &visible(typed));
    // (signs and emoji alone are a name too)
    let readable = Some(clean_gamertag_shown(typed)).filter(|n| !n.is_empty()).unwrap_or_else(|| typed.chars().take(GAMERTAG_MAX).collect::<String>().trim_end().to_string());
    let (name, in_games) = if readable.is_empty() { (own.clone(), own) } else {
        (readable, Some(clean_gamertag(typed)).filter(|n| !n.is_empty()).unwrap_or(own))
    };
    let taken: Vec<(String, String)> = taken.iter().map(|t| (t.to_lowercase(), clean_gamertag(t).to_lowercase())).collect();
    (1..100).map(|n| {
        if n == 1 {
            return Named { name: name.clone(), in_games: in_games.clone() };
        }
        let end = format!(" {n}");
        let short: String = name.chars().take(GAMERTAG_MAX - end.len()).collect();
        let mut bytes = String::new();
        in_games.chars().take_while(|c| bytes.len() + c.len_utf8() + end.len() <= GAMERTAG_MAX && { bytes.push(*c); true }).for_each(drop);
        Named { name: short.trim_end().to_string() + &end, in_games: bytes.trim_end().to_string() + &end }
    }).find(|n| !taken.iter().any(|t| t.0 == n.name.to_lowercase() || t.1 == n.in_games.to_lowercase()))
        .unwrap_or(Named { name, in_games })
}

/// Without what can't be seen, or turns the text around it. Nothing when nothing is left to see.
fn visible(typed: &str) -> String {
    let unseen = |c: char| matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}' | '\u{200c}' | '\u{200e}' | '\u{200f}'
        | '\u{2028}' | '\u{2029}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}');
    let all: String = crate::net::clean_name(typed).chars().filter(|c| !unseen(*c)).collect();
    // (these only join others, or change how they look)
    if all.chars().all(|c| c.is_whitespace() || matches!(c, '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{300}'..='\u{36f}')) { String::new() } else { all.trim().to_string() }
}

/// Who plays, as the desk is told: kept here, as it asks all the time.
static PLAYER: Mutex<Option<Player>> = Mutex::new(None);
fn know_player() {
    let is = who().map(|v| Player { name: crate::net::lobby::player_name(&crate::settings::Settings::load()), asks: v.asks && !Config::load().names_not_asked, fixed: v.fixed });
    *held(&PLAYER) = is;
}

/// The name the desk gave a visitor who had one, until the window has told them.
static BY_DESK: Mutex<Option<String>> = Mutex::new(None);
pub fn renamed_by_desk() -> Option<String> {
    held(&BY_DESK).take()
}

/// Give the visitor a name for their session. `fixed`: from the desk, and whether it stays. What it became; None: there is no
/// session, or the name isn't the visitor's to change.
pub fn name_visitor(typed: &str, taken: &[String], fixed: Option<bool>) -> Option<Named> {
    // (the window and the desk, at once)
    static ONE: Mutex<()> = Mutex::new(());
    let _one = held(&ONE);
    let v = who().filter(|v| !v.fixed || fixed.is_some())?;
    let shown = || crate::net::lobby::player_name(&crate::settings::Settings::load());
    let from = shown();
    // (as it is: nobody else has it)
    let same = !v.name.is_empty() && typed.trim() == v.name;
    let named = if same { Named { name: v.name, in_games: v.in_games } } else { name_from(typed, taken) };
    let new = Visitor { session: v.session, name: named.name.clone(), in_games: named.in_games.clone(), asks: false, fixed: fixed.unwrap_or(v.fixed), language: v.language };
    if let Err(e) = write_json(&visitor_file(), &new) {
        eprintln!("pogue: arcade mode: {e}");
        return None;
    }
    let to = shown();
    if from != to {
        if fixed.is_some() && !v.asks {
            *held(&BY_DESK) = Some(to.clone());
        }
        log::tell(log::What::Renamed { from, to, by_desk: fixed.is_some() });
    }
    log::player();
    Some(named)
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
    std::env::set_var(ID_VAR, id);
    std::env::set_var(TIME_LEFT_VAR, time_left_file());
    // (wine-pogue brings DOSBox-X and Electron up to date by itself at a start: here the owner's desk does)
    if files::from() {
        std::env::set_var("WINE_NO_RUNTIME_DOWNLOADS", "1");
    }
    ready::wait();
    saves::plays(&folder, id);
    links_lead_nowhere();
    let lent = shaders::lend(&folder, id);
    // (before the first thread)
    if place_of(id) == Place::Layer {
        // (a Linux game's own home is there)
        let home = crate::others::source_of(id).and_then(Console::of).map(|c| folder.join(c.source().key()));
        let own: Vec<_> = lent.into_iter().chain(home).chain([files::wanted_in(&folder)]).collect();
        let _ = BEFORE.set((Config::load(), has_desk()));
        layer::enter(&folder, id, &places_of(id), &own).map_err(|e| t!("what you do in this game couldn't be kept apart from the computer's own files: {error}", error = e))?;
    }
    let _ = VISITOR.set(folder);
    std::thread::spawn(move || mind(&session));
    Ok(())
}

/// Where the files of a game are.
fn places_of(id: &str) -> Vec<PathBuf> {
    use crate::others::Source;
    let native = id.split_once(':').map_or("", |i| i.1);
    match crate::others::source_of(id) {
        Some(Source::Linux) => Console::Linux.known(native).into_iter().flat_map(|k| [Some(k.path), k.within]).flatten().collect(),
        Some(_) => crate::wingames::load(native).map(|g| {
            let more = g.os.as_ref().map(|o| o.disk.clone());
            [g.install_dir(), g.workdir(), g.exe, g.prefix].into_iter().chain(more).collect()
        }).unwrap_or_default(),
        None => crate::run_mode::quick_app(id).map(|a| [a.prefix, a.app_dir].into_iter().chain(a.source).collect()).unwrap_or_default(),
    }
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

/// Looking through all processes takes a while: where it is done again and again, it is so often.
const LOOKS_EVERY: Duration = Duration::from_secs(1);

/// Whether to look now, which is noted.
fn due(looked: &mut Option<Instant>) -> bool {
    let due = looked.is_none_or(|t| t.elapsed() >= LOOKS_EVERY);
    if due {
        *looked = Some(Instant::now());
    }
    due
}

/// Pause the game while the computer is locked.
fn mind(session: &str) {
    let mut paused = false;
    let mut looked = None;
    loop {
        let now = Now::read();
        if now.session != session {
            // it was ended, and the library closes the game, which has to be awake for that
            if std::mem::take(&mut paused) {
                signal(session, libc::SIGCONT);
            }
        } else if now.stands() {
            // (at once, then again and again: something may have been starting)
            if !paused {
                looked = None;
            }
            if due(&mut looked) {
                hold(session);
            }
            if !std::mem::replace(&mut paused, true) {
                log::tell(log::What::Paused);
            }
        } else if std::mem::take(&mut paused) {
            signal(session, libc::SIGCONT);
            if !now.ending {
                log::tell(log::What::Resumed);
            }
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

/// Hold a session's games still, but for one that is being closed.
fn hold(session: &str) {
    let all: Vec<i32> = procs::scan().into_iter().filter(|p| p.var(GAME_VAR) == Some(session) && p.comm != "wineserver" && !is_run(p.pid))
        .filter(|p| !p.var(ID_VAR).is_some_and(stuck::closing)).map(|p| p.pid).collect();
    procs::signal(&all, libc::SIGSTOP);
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
    /// A customer's session is over, and what they saved is being kept.
    pub keeping: bool,
    /// All is there for the visitor, who can be asked for a name now.
    pub asks: bool,
    /// It was unlocked: the game is to be brought back to the front.
    pub back: bool,
    /// It is locked as the visitor takes a break: the games go on.
    pub away: bool,
    /// When each game was last played by this customer, here or anywhere, in seconds since 1970.
    pub played: Played,
}

/// The question for a visitor's name is gone after a minute (visitor.rs); if it isn't, the session begins all the same.
const NAME_TAKES: Duration = Duration::from_secs(65);

/// The library's side: what the protocol crate calls.
struct Side {
    shown: Arc<Mutex<Shown>>,
    wake: Box<dyn Fn() + Send + Sync>,
    cover: cover::Cover,
    hub: Option<Arc<Hub>>,
    /// Whether visitors are asked for a name.
    asks: bool,
    /// The number of the session's last `prepare`.
    preparing: Arc<AtomicU64>,
    /// The time, once it is there.
    time: Arc<OnceLock<Weak<Arcade>>>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The time, which is still being started when what was cut off before a restart is carried out.
fn started(time: &OnceLock<Weak<Arcade>>) -> Option<Arc<Arcade>> {
    let until = Instant::now() + Duration::from_secs(20);
    while time.get().is_none() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    time.get().and_then(Weak::upgrade)
}

impl Station for Side {
    fn begin(&self, session: &str, fresh: bool) {
        // a customer's session that is still here was never ended: what they saved is kept before it is thrown away
        let left = others(&sessions(), session);
        if let Some(a) = (!left.is_empty()).then(|| started(&self.time)).flatten() {
            for old in left.iter().filter(|old| a.customer(old).is_some()) {
                keep(&a, old);
            }
        }
        begin(session, fresh);
        log::player();
        held(&self.shown).session = Some(session.to_string());
    }
    fn end(&self, session: &str) {
        if let Some(h) = &self.hub {
            h.visitor_gone();
        }
        let a = started(&self.time);
        if let Some(a) = a.as_ref().filter(|a| a.customer(session).is_some()) {
            held(&self.shown).keeping = true;
            (self.wake)();
            finish(session, ENDS_IN);
            // (nothing more is written while the saves are read)
            close_games(session);
            keep(a, session);
        }
        // (without the time there is no saying what is to be kept: the folder waits for the next start)
        if a.is_some() { end(session) } else { close_games(session) }
        log::player();
        let mut s = held(&self.shown);
        (s.session, s.message, s.game, s.keeping, s.asks, s.away) = (None, None, None, false, false, false);
        s.played.clear();
        drop(s);
        (self.wake)();
    }
    fn lock(&self, why: State) {
        let mut s = held(&self.shown);
        (s.locked, s.away) = (Some(why), false);
        Now { until: 0, away: 0, ..Now::read() }.write();
        drop(s);
        self.cover.show();
        (self.wake)();
    }
    fn away(&self) {
        let mut s = held(&self.shown);
        (s.locked, s.away) = (Some(State::Locked), true);
        Now { until: 0, boot: boot(), away: clock() + AWAY_FOR, ..Now::read() }.write();
        drop(s);
        self.cover.show();
        (self.wake)();
    }
    fn accounts(&self) -> bool {
        true
    }
    fn running(&self) -> Option<Vec<pogue_arcade_protocol::message::Running>> {
        Some(stuck::running())
    }
    fn close_game(&self, id: &str, by: &str) {
        stuck::close(id, by);
    }
    fn untouched(&self) -> Option<Duration> {
        touched::ago()
    }
    fn idle(&self, secs: u64) {
        if secs == 0 {
            return self.cover.untell();
        }
        self.cover.tell(tn!(secs, "Is anybody there? You will be logged off in {n} second. Press any button to go on.", "Is anybody there? You will be logged off in {n} seconds. Press any button to go on."), Duration::from_secs(secs));
    }
    fn unlock(&self) {
        let mut s = held(&self.shown);
        (s.locked, s.away) = (None, false);
        s.back = true;
        drop(s);
        self.cover.hide();
        (self.wake)();
    }
    fn warn(&self, minutes: u64) {
        self.cover.tell(tn!(minutes, "{n} minute left: save now", "{n} minutes left: save now"), Duration::from_secs(12));
    }
    fn message(&self, text: &str) {
        held(&self.shown).message = Some((text.to_string(), Instant::now()));
        self.cover.tell(text.to_string(), Duration::from_secs(20));
        (self.wake)();
    }
    fn game(&self) -> Option<String> {
        held(&self.shown).game.clone()
    }
    fn player(&self) -> Option<Player> {
        held(&PLAYER).clone()
    }
    fn rename(&self, name: &str, fixed: bool) -> Result<String, String> {
        let taken = self.hub.as_ref().map(|h| h.names()).unwrap_or_default();
        let named = name_visitor(name, &taken, Some(fixed)).ok_or("there is no session")?; // not translated: for the log
        (self.wake)();
        Ok(named.name)
    }
    fn prepares(&self) -> bool {
        true
    }
    fn prepare(&self, session: &str, how: How) {
        let (session, time, asks, shown) = (session.to_string(), self.time.clone(), self.asks, self.shown.clone());
        // (a second one, when the first didn't work or something changed)
        let mine = self.preparing.fetch_add(1, Ordering::SeqCst) + 1;
        let preparing = self.preparing.clone();
        std::thread::spawn(move || {
            let is_here = || preparing.load(Ordering::SeqCst) == mine && Now::read().session == session;
            // (after a restart this comes while the time is still being started)
            let Some(a) = started(&time) else { return };
            static ONE: Mutex<()> = Mutex::new(());
            {
                let _one = held(&ONE);
                if !is_here() {
                    return;
                }
                if let Some(c) = a.customer(&session) {
                    called_before(&c);
                    held(&shown).played = played_before(&c);
                    // (its games haven't been played yet)
                    saves::afresh(&session);
                    if let Err(e) = saves_in(&session, &c.saves, how == How::Without, &mut |percent| {
                        a.preparing(&session, Preparing { percent: Some(percent), ..Default::default() });
                    }) {
                        eprintln!("pogue: arcade mode: the customer's saves: {e}");
                        let why = match e.kind() {
                            std::io::ErrorKind::InvalidData => NotReady::Damaged,
                            std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => NotReady::NoRoom,
                            _ => NotReady::Failed,
                        };
                        saves::afresh(&session);
                        return a.preparing(&session, Preparing { failed: Some(why), ..Default::default() });
                    }
                }
            }
            // (a prefix that is half done: a game would wait for it)
            ready::wait();
            // the question for their name comes before the time runs
            held(&shown).asks = true;
            let asked = Instant::now();
            while asks && is_here() && asks_name() && asked.elapsed() < NAME_TAKES {
                std::thread::sleep(Duration::from_millis(100));
            }
            if is_here() {
                a.session_ready(&session);
            }
        });
    }
    fn customers(&self) -> bool {
        true
    }
    fn collect(&self, session: &str) {
        let (session, time) = (session.to_string(), self.time.clone());
        std::thread::spawn(move || time.get().and_then(Weak::upgrade).iter().for_each(|a| keep(a, &session)));
    }
    fn get_games_ready(&self) {
        ready::again(true);
    }
    fn games_ready(&self) -> Option<pogue_arcade_protocol::message::GamesReady> {
        let p = ready::now();
        Some(pogue_arcade_protocol::message::GamesReady { done: p.done as u32, of: p.of as u32, waits: !p.working && p.done < p.of, title: p.title, failed: p.failed })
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
    /// `wake` draws the library again. `hub`: where the visitor plays together with others. `asks`: there is a
    /// window that asks visitors for a name.
    pub fn start(hub: Option<Arc<Hub>>, asks: bool, wake: impl Fn() + Send + Sync + 'static) -> Mode {
        log::tell(log::What::Started);
        log::player();
        // (locked until the crate says otherwise)
        let shown = Arc::new(Mutex::new(Shown { locked: Some(State::Free), ..Default::default() }));
        Now { until: 0, ..Now::read() }.write();
        let wake = Arc::new(wake);
        let drawn = wake.clone();
        let (wakes, wakes_too, between) = (wake.clone(), wake.clone(), Arc::new(updates::Between::default()));
        let cover = cover::Cover::new();
        let time = Arc::new(OnceLock::new());
        #[cfg(debug_assertions)]
        let seen = hub.clone();
        let side = Side { shown: shown.clone(), wake: Box::new(move || wakes()), cover: cover.clone(), hub, asks, preparing: Default::default(), time: time.clone() };
        let mut o = Options::new(station_dir(), &Config::load().called(), env!("CARGO_PKG_VERSION"));
        // (tests, which may not find or be found by a real one)
        if let Some(p) = std::env::var("POGUE_TEST_ARCADE_PORT").ok().and_then(|p| p.parse().ok()) {
            (o.port, o.announce) = (p, false);
        }
        o.updates = Some(updates::options(between.clone(), move || wake()));
        o.files = Some(files::options(between.clone()));
        o.contents = Some(contents::options(between.clone(), move || wakes_too()));
        o.gives = Some(gives::options(between.clone()));
        o.shaders = Some(shaders::options());
        shaders::keep_gathered();
        o.has_code = Some(Arc::new(|| code().is_set()));
        o.close_after = Some(Arc::new(|| Config::load().closes_after()));
        let arcade = Arcade::start(o, Arc::new(side)).map(Arc::new);
        if let Ok(a) = &arcade {
            let _ = time.set(Arc::downgrade(a));
        }
        let ends = Arc::new(AtomicBool::new(false));
        match &arcade {
            Ok(a) => {
                touched::listen();
                updates::works();
                let (free, over, with) = (shown.clone(), ends.clone(), between.clone());
                std::thread::spawn(move || {
                    let free = || { let s = held(&free); s.locked.is_some() && s.session.is_none() };
                    ready::mind(&with, &free, &|| over.load(Ordering::Relaxed), &*drawn);
                });
                let (asked, plays, over, says) = (a.clone(), shown.clone(), ends.clone(), cover.clone());
                std::thread::spawn(move || files::mind(&asked, &|| held(&plays).locked.is_none(), &|t| says.tell(t, Duration::from_secs(12)), &over));
                let (keeps, plays, over) = (a.clone(), shown.clone(), ends.clone());
                std::thread::spawn(move || {
                    let mut k = Keeps::default();
                    while !over.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(1000));
                        k.mind(&keeps, &plays);
                    }
                });
                let (a, shown, ends) = (a.clone(), shown.clone(), ends.clone());
                std::thread::spawn(move || {
                    let mut alone = Alone::default();
                    let mut desks = has_desk();
                    while !ends.load(Ordering::Relaxed) {
                        // (the first desk hears whose doings the next ones are)
                        if !std::mem::replace(&mut desks, has_desk()) && desks {
                            log::player();
                        }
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
            let names = move || seen.as_ref().map(|h| h.names()).unwrap_or_default();
            std::thread::spawn(move || while let Ok(lines) = std::fs::read_to_string(&pipe) {
                lines.lines().for_each(|l| eprintln!("order {l}: {}", order(&a, &shown, &names(), l)));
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

/// The games go on in a break for so long after the library last said so, in milliseconds.
const AWAY_FOR: u64 = 5000;

/// Tell the games until when they may play. Not while it is locked: `lock` has the last word.
fn tick(a: &Arcade, shown: &Mutex<Shown>) {
    let status = a.status();
    let s = held(shown);
    if s.away {
        let was = Now::read();
        if was.away < clock() + AWAY_FOR / 2 {
            Now { away: clock() + AWAY_FOR, ..was }.write();
        }
        return;
    }
    let (None, State::Playing, Some(session)) = (s.locked, status.state, status.session) else { return };
    let was = Now::read();
    // (without a limit that is always far away)
    let far = was.until > clock() + 24 * 3600 * 1000;
    let until = if status.unlimited && far { was.until } else { clock() + status.left_secs * 1000 };
    let left = if status.unlimited { "unlimited".to_string() } else { until.to_string() };
    // (the seconds left are whole ones)
    if was.session != session.id || was.until.abs_diff(until) > 1500 || was.boot != boot() {
        Now { session: session.id, boot: boot(), until, ..Default::default() }.write();
        let _ = crate::util::write_atomic(&time_left_file(), left.as_bytes());
    } else if status.unlimited != std::fs::read_to_string(time_left_file()).is_ok_and(|t| t == "unlimited") {
        // (a time that is as far away)
        let _ = crate::util::write_atomic(&time_left_file(), left.as_bytes());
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
        let Some(session) = s.session.filter(|_| s.locked.is_some() && Now::read().stands()) else {
            // (it goes on, or `end` has closed it)
            if let Some(session) = self.held.take() {
                signal(&session, libc::SIGCONT);
            }
            return;
        };
        if !due(&mut self.looked) {
            return;
        }
        let all: Vec<i32> = procs::scan().into_iter().filter(|p| p.var(GAME_VAR) == Some(&session) && p.comm != "wineserver" && !p.var(ID_VAR).is_some_and(stuck::closing)).map(|p| p.pid).collect();
        if !all.is_empty() && !all.iter().any(|p| is_run(*p)) {
            procs::signal(&all, libc::SIGSTOP);
            self.held = Some(session);
        }
    }
}

// ------------------------------------------------------------------------------------------------------------- sessions

/// The other sessions that have folders here.
fn others(sessions: &Path, session: &str) -> Vec<String> {
    std::fs::read_dir(sessions).into_iter().flatten().flatten().filter_map(|f| f.file_name().into_string().ok())
        .filter(|n| n != session && session_dir(n).is_some()).collect()
}

/// A session's folder under a name that is no session's, before it is deleted: one that is half gone is never read for saves.
fn thrown_away(folder: &Path) -> PathBuf {
    let to = folder.with_extension("gone");
    if std::fs::rename(folder, &to).is_ok() { to } else { folder.to_path_buf() }
}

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
    if read_json::<Visitor>(&visitor_file()).session != session {
        let v = Visitor { session: session.into(), asks: !Config::load().names_not_asked, ..Default::default() };
        if let Err(e) = write_json(&visitor_file(), &v) {
            eprintln!("pogue: arcade mode: {e}");
        }
    }
    Now { session: session.into(), ..Default::default() }.write();
}

/// How long the games of a customer have to save and end when their session is over.
const ENDS_IN: Duration = Duration::from_secs(20);

/// What a customer called themself last time, as long as the desk calls them the same as then.
const CALLED: &str = "called";
const CALLED_BY_DESK: &str = "called_by_desk";
fn called_before(c: &Here) {
    let text = |n: &str| match c.settings.get(n) {
        Some(Value::Text(t)) => t.clone(),
        _ => String::new(),
    };
    let own = text(CALLED);
    if !own.is_empty() && text(CALLED_BY_DESK) == c.name && !name_is_fixed() {
        name_visitor(&own, &[], None);
    }
    speak(&text(LANGUAGE));
}
const LANGUAGE: &str = "language";

/// When games were last played, by their names in Pogue.
pub type Played = std::collections::BTreeMap<String, u64>;
const PLAYED: &str = "played";
/// So many of them are remembered, the last ones.
const PLAYED_MOST: usize = 200;

fn played_before(c: &Here) -> Played {
    match c.settings.get(PLAYED) {
        Some(Value::Text(t)) => serde_json::from_str(t).unwrap_or_default(),
        _ => Played::new(),
    }
}
/// With what was played in this session.
pub fn played(before: &Played) -> Played {
    let mut all = before.clone();
    for (id, at) in play::last_played().into_iter().filter(|p| p.1 > 0) {
        let was = all.entry(id).or_default();
        *was = at.max(*was);
    }
    all
}
fn played_text(all: Played) -> String {
    let mut all: Vec<(String, u64)> = all.into_iter().collect();
    all.sort_by_key(|p| std::cmp::Reverse(p.1));
    all.truncate(PLAYED_MOST);
    serde_json::to_string(&all.into_iter().collect::<Played>()).unwrap_or_default()
}

/// What the customer of this session is called now, if it isn't what the desk calls them.
fn chosen(c: &Here) -> std::collections::BTreeMap<String, Value> {
    let mut all: std::collections::BTreeMap<String, Value> = match shown_name().filter(|n| *n != c.name && !name_is_fixed()) {
        Some(n) => [(CALLED.to_string(), Value::Text(n)), (CALLED_BY_DESK.to_string(), Value::Text(c.name.clone()))].into(),
        None => Default::default(),
    };
    all.extend(language().map(|l| (LANGUAGE.to_string(), Value::Text(l))));
    let played = played(&played_before(c));
    if !played.is_empty() {
        all.insert(PLAYED.into(), Value::Text(played_text(played)));
    }
    all
}

/// Put what the desk had of a customer in place, and say how far it is. `without`: what can't be used is left out.
fn saves_in(session: &str, all: &[Came], without: bool, tell: &mut dyn FnMut(u8)) -> std::io::Result<()> {
    let size = |c: &Came| c.files.iter().map(|f| f.file.metadata().map_or(0, |m| m.len())).sum::<u64>();
    let of = all.iter().map(size).sum::<u64>().max(1);
    let (mut done, mut said) = (0u64, 0);
    for c in all {
        // (as much as the owner allowed: the crate has looked)
        let r = saves::put(session, c, pogue_arcade_protocol::saves::MOST_EVER, &mut |n| {
            done += n;
            let percent = (done.saturating_mul(100) / of).min(100) as u8;
            if percent > said {
                said = percent;
                tell(percent);
            }
        });
        match r {
            Err(e) if without => eprintln!("pogue: arcade mode: the saves of {}: {e}", c.game),
            r => drop(r?),
        }
    }
    Ok(())
}

/// Keep what the customer of this session has saved by now, for the desk.
fn keep(a: &Arcade, session: &str) {
    if let Some(c) = a.customer(session).filter(|_| Now::read().session == session) {
        if let Err(NotKept::Failed(e)) = a.keep_settings(session, &chosen(&c)) {
            eprintln!("pogue: arcade mode: what the customer chose: {e}");
        }
    }
    saves::collect(session, &mut |id, title, made_with, root| {
        match a.keep_saves(session, &Saved { game: id.into(), title: title.into(), made_with: made_with.into() }, root) {
            Ok(now) => {
                if !now.left_out.is_empty() {
                    eprintln!("pogue: arcade mode: of the saves of {id} {} files were left out", now.left_out.len());
                }
                true
            }
            Err(NotKept::Visitor) => true,
            Err(NotKept::Failed(e)) => {
                eprintln!("pogue: arcade mode: the saves of {id}: {e}");
                false
            }
            Err(e) => {
                let why = if e == NotKept::NoRoom { "no room on the disk" } else { "too large" }; // not translated: for the desk's log
                log::tell(log::What::SavesNotKept { game: title.into(), why: why.into() });
                true
            }
        }
    });
}

/// Of a customer who plays: kept when a game ends, and now and then.
#[derive(Default)]
struct Keeps {
    running: Vec<String>,
    looked: Option<Instant>,
}

impl Keeps {
    fn mind(&mut self, a: &Arcade, shown: &Mutex<Shown>) {
        let (session, locked) = { let s = held(shown); (s.session.clone(), s.locked) };
        // (while it is made ready there is nothing, and at its end it is kept anyway)
        let Some(session) = session.filter(|_| !matches!(locked, Some(State::Preparing | State::Free))) else { return *self = Self::default() };
        let now = play::all_alive();
        let ended = std::mem::replace(&mut self.running, now.clone()).iter().any(|k| !now.contains(k));
        let due = !self.running.is_empty() && locked.is_none() && self.looked.get_or_insert_with(Instant::now).elapsed() > KEEPS_EVERY;
        if (ended || due) && a.customer(&session).is_some() {
            self.looked = Some(Instant::now());
            keep(a, &session);
        }
    }
}
const KEEPS_EVERY: Duration = Duration::from_secs(180);

/// End the games of a locked session the way the player would, so that they save what they save then. What still runs after
/// `within` is closed by `end`.
pub fn finish(session: &str, within: Duration) {
    let now = Now::read();
    if now.session != session || now.playing().is_some() {
        return;
    }
    Now { ending: true, ..now }.write();
    signal(session, libc::SIGCONT);
    let ends: Vec<_> = play::all_alive().into_iter().map(|k| std::thread::spawn(move || play::stop_and_wait(&k))).collect();
    let until = Instant::now() + within;
    while Instant::now() < until && !(ends.iter().all(|e| e.is_finished()) && games(session).is_empty()) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// End a session: its games are closed first, or they would write their saves again.
fn end(session: &str) {
    // (an end that is carried out again after a restart may find another session's there)
    if Now::read().session == session {
        let _ = std::fs::remove_file(now_file());
    }
    if read_json::<Visitor>(&visitor_file()).session == session {
        let _ = std::fs::remove_file(visitor_file());
    }
    close_games(session);
    let Some(folder) = session_dir(session) else { return };
    shaders::gather(&folder);
    let folder = thrown_away(&folder);
    let until = Instant::now() + Duration::from_secs(5);
    while folder.symlink_metadata().is_ok() && Instant::now() < until {
        remove(&folder);
        if folder.symlink_metadata().is_ok() {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    shaders::keep_gathered();
}

fn is_folder(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_dir())
}

/// Delete something directly in arcade mode's own folder; a link itself, never what it leads to.
fn remove(p: &Path) {
    let ours = p.parent().is_some_and(|d| d == sessions() || d == dir());
    match p.symlink_metadata() {
        Ok(m) if ours && m.is_dir() => { let _ = layer::delete(p); }
        Ok(_) if ours => { let _ = std::fs::remove_file(p); }
        _ => {}
    }
}

/// Close the games of a session. What they write is thrown away in any case.
fn close_games(session: &str) {
    signal(session, libc::SIGCONT);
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
    // and what no longer says whose it is
    for all in [false, true] {
        let left = layer::inside(|p| !all && is_run(p));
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
pub fn order(a: &Arcade, shown: &Mutex<Shown>, taken: &[String], line: &str) -> String {
    use pogue_arcade_protocol::message::Command;
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    let secs = if rest == "unlimited" { pogue_arcade_protocol::message::UNLIMITED } else { rest.parse().unwrap_or(0) };
    let c = match word {
        "new" => Command::NewSession { secs },
        "time" => Command::AddTime { secs },
        "set" => Command::SetTime { secs },
        "lock" => Command::Lock,
        "unlock" => Command::Unlock,
        "off" => Command::LogOff,
        // (as a visitor does)
        "login" => {
            use pogue_arcade_protocol::message::{Secret, Wish};
            let (login, pin) = rest.split_once(' ').unwrap_or((rest, ""));
            let Some(id) = a.ask_desk(Wish::LogIn { login: Secret(login.into()), pin: Secret(pin.into()), code: None }) else { return "no".into() };
            let until = Instant::now() + Duration::from_secs(20);
            while a.said(&id).is_none() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
            return format!("{:?}", a.said(&id));
        }
        "played" => return serde_json::json!(held(shown).played).to_string(),
        "speaks" => return language().unwrap_or_default(),
        "break" => Command::Pause,
        "back" => return format!("{:?}", a.resume(rest)),
        "language" => { speak(rest); return "ok".into() }
        "end" => Command::EndSession,
        "close" => Command::CloseGame { game: rest.into(), by: String::new() },
        "running" => return serde_json::json!(stuck::running().iter().map(|r| (&r.id, &r.title)).collect::<Vec<_>>()).to_string(),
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
        "ready" => return serde_json::json!({ "done": ready::now().done, "of": ready::now().of, "failed": ready::now().failed, "working": ready::now().working }).to_string(),
        // (the state of shared files, and a file asked for as a game does)
        "files" => return a.files().map_or("none".into(), |f| format!("{:?} {} {} {}", f.step, f.done, f.not, f.of)),
        "get" => return format!("{:?}", files::get(rest, &dir().join("got"), &|| false, &mut |_| {})),
        "get-ready" => { ready::again(true); return "ok".into() }
        // (what games get, besides the console's own settings)
        "env" => return serde_json::json!(crate::settings::Settings::load().xbox_env().into_iter().collect::<std::collections::BTreeMap<_, _>>()).to_string(),
        "port" => return a.port().to_string(),
        "check" => return format!("{:?}", check_code(rest)),
        "name" => {
            return name_visitor(rest, taken, None).map_or("no".into(), |n| format!("{} / {}", n.name, n.in_games));
        }
        // (as the desk does)
        "rename" | "rename-fixed" => return name_visitor(rest, taken, Some(word == "rename-fixed")).map_or("no".into(), |n| format!("{} / {}", n.name, n.in_games)),
        "who" => return serde_json::json!({ "name": crate::net::lobby::player_name(&crate::settings::Settings::load()), "in_games": crate::consoles::gamertag(), "asks": asks_name(), "fixed": name_is_fixed() }).to_string(),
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

/// An order is taken before it is carried out: wait until games may start in the session there is now.
fn under_way(a: &Arcade, shown: &Mutex<Shown>) {
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        let Some(id) = a.status().session.map(|s| s.id) else { return };
        let there = Some(held(shown)).is_some_and(|s| s.locked.is_none() && s.session.as_ref() == Some(&id));
        if there && Now::read().playing() == Some(id.as_str()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `pogue --test-arcade CODE`: a station without a window, which takes its orders from standard input.
pub fn in_terminal(new_code: Option<&str>) -> i32 {
    if let Err(e) = turn_on(new_code) {
        eprintln!("{e}");
        return 1;
    }
    let mode = Mode::start(None, false, || {});
    let Ok(a) = &mode.arcade else { return 1 };
    println!("ready");
    for line in std::io::stdin().lines().map_while(Result::ok) {
        let said = order(a, &mode.shown, &[], &line);
        if said == "ok" && matches!(line.split(' ').next(), Some("new" | "unlock")) {
            under_way(a, &mode.shown);
        }
        println!("{said}");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_visitors_may_play() {
        let c = Config { hidden: vec!["psp:x".into()], ..Default::default() };
        assert!(c.offers("nds:a") && !c.offers("psp:x"));
        assert!(place_of("win:other") == Place::Layer && place_of("Some.App") == Place::Layer);
        // nothing of other launchers and Android
        assert!(!c.offers("steam:1") && !c.offers("android:a"));
    }

    #[test]
    fn a_linux_game_that_may_write_beside_itself() {
        let dir = std::env::temp_dir().join(format!("pogue-beside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let game = |kind: &str| crate::consoles::Known { kind: kind.into(), path: dir.join("A Game.AppImage"), ..Default::default() };
        assert_eq!(linux_place(Some(&game("appimage"))), Place::Own);
        assert_eq!(linux_place(Some(&game("program"))), Place::Layer);
        assert_eq!(linux_place(Some(&game("script"))), Place::Layer);
        assert_eq!(linux_place(None), Place::Layer);
        std::fs::create_dir_all(dir.join("A Game.AppImage.home")).unwrap();
        assert_eq!(linux_place(Some(&game("appimage"))), Place::Layer);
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
    fn what_becomes_of_a_name() {
        let of = |typed: &str, taken: &[&str]| {
            let n = name_from(typed, &taken.iter().map(|t| t.to_string()).collect::<Vec<_>>());
            assert!(n.in_games.len() <= crate::util::GAMERTAG_MAX && !n.in_games.is_empty() && n.name.chars().count() <= crate::util::GAMERTAG_MAX && !n.name.is_empty(), "{typed}: {n:?}");
            (n.name, n.in_games)
        };
        let own = suggested_name();
        let both = |a: &str| (a.to_string(), a.to_string());
        assert_eq!(of("A", &[]), both("A"));
        assert_eq!(of(&"Moana".repeat(8), &[]), both("MoanaMoanaMoana"));
        // others see it as it is, games only what they take
        assert_eq!(of("\u{1f600}\u{1f3ae}", &[]), ("\u{1f600}\u{1f3ae}".into(), own.clone()));
        assert_eq!(of("さくらちゃんです", &[]), ("さくらちゃんです".into(), "さくらちゃ".into()));
        assert_eq!(of("محمد عبد الله", &[]), ("محمد عبد الله".into(), "محمد عبد".into()));
        assert_eq!(of("1337", &[]), ("1337".into(), own.clone()));
        // nothing to see is no name
        for none in ["", "    ", "\n\t\0", "\u{202e}\u{200b}", "\u{3164}", "\u{200d}\u{fe0f}"] {
            assert_eq!(of(none, &[]), (own.clone(), own.clone()), "{none:?}");
        }
        assert_eq!(of("Ev\u{202e}il\n", &[]), both("Evil"));
        assert_eq!(of("Alex", &["ALEX"]), both("Alex 2"));
        assert_eq!(of("alex", &["Alex", "Alex 2", "Kiri"]), both("alex 3"));
        assert_eq!(of("MoanaMoanaMoana", &["moanamoanamoana"]), both("MoanaMoanaMoa 2"));
        assert_eq!(of("\u{1f600}", &["\u{1f600}"]).0, "\u{1f600} 2");
        // two that differ only where games cut them off
        assert_eq!(of("Александра", &["Александр"]), ("Александра 2".into(), "Алекса 2".into()));
    }

    #[test]
    fn a_session_is_a_folder_of_its_own() {
        for bad in ["", "..", "a/b", "../x", "/etc", ".", "a b"] {
            assert_eq!(session_dir(bad), None, "{bad}");
        }
        assert_eq!(session_dir("a1b2").unwrap().parent().unwrap(), sessions());
    }

    #[test]
    fn a_damaged_config_leaves_it_locked() {
        let dir = std::env::temp_dir().join(format!("pogue-arcade-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("pogue.json");
        // none yet
        assert_eq!(Config::read(&file), Config::default());
        let c = Config { name: "PC 4".into(), ..Default::default() };
        c.write(&file).unwrap();
        assert_eq!(Config::read(&file), c);
        for bad in ["", "{", "null", "{\"on\": 3}", "\0\0\0"] {
            std::fs::write(&file, bad).unwrap();
            assert!(Config::read(&file).on, "{bad:?}");
        }
        // one that can't be read
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(Config::read(&file).on);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn processes_are_looked_through_now_and_then() {
        let mut looked = None;
        assert!(due(&mut looked) && !due(&mut looked));
        looked = Instant::now().checked_sub(LOOKS_EVERY);
        assert!(due(&mut looked) && !due(&mut looked));
    }

    #[test]
    fn a_session_that_was_not_ended_is_found() {
        let dir = std::env::temp_dir().join(format!("pogue-arcade-left-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for f in ["old1/layers", "now2", "half3"] {
            std::fs::create_dir_all(dir.join(f)).unwrap();
        }
        let gone = thrown_away(&dir.join("half3"));
        assert!(gone.is_dir() && !dir.join("half3").exists());
        // the one that begins and the ones that are being thrown away are not among them
        assert_eq!(others(&dir, "now2"), ["old1"]);
        assert!(dir.join("old1/layers").is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn who_may_play_now() {
        let now = Now { session: "ab".into(), boot: boot(), until: clock() + 60_000, ..Default::default() };
        assert_eq!(now.playing(), Some("ab"));
        assert_eq!(Now { until: 0, ..now.clone() }.playing(), None);
        // the time of before the computer was started again is no time
        assert_eq!(Now { boot: "other".into(), ..now.clone() }.playing(), None);
        assert_eq!(Now { session: "../ab".into(), ..now }.playing(), None);
        assert_eq!(Now::default().playing(), None);
        // in a break the games go on, and nothing new is started
        let away = Now { session: "ab".into(), boot: boot(), away: clock() + 60_000, ..Default::default() };
        assert!(away.playing().is_none() && !away.stands());
        assert!(Now { away: clock().saturating_sub(1), ..away.clone() }.stands() && Now { boot: "other".into(), ..away }.stands());
    }
}
