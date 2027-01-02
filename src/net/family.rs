//! Shared libraries: computers connected with each other once, with a code, see each other's games and get them at any time,
//! without anybody being asked at the other one.
//!
//! Who is connected is in ~/.config/pogue/network/connected.json, by their identity keys. It is a permission of its own:
//! a computer that is only trusted to send without a code (identity.rs) isn't in it. It holds both ways, and until either
//! side ends it: that stops what is under way at once, and the other side is told, or finds out when it next asks.
//!
//! Somebody who isn't connected gets the same answer whatever there is, and so does one who asks for a game that isn't
//! shared. A game is only ever named by the id it has in the list, which says nothing about where it is. What goes is
//! bundle::plan_to_give's, as with an invite (lobby.rs): never saves, names or play time. The list has the games that could
//! go and that the player hasn't hidden, and nothing about the others. Everything from the network is cleaned and bounded
//! before it is kept or shown. In arcade mode there is none of this, on either side.
use super::identity::{self, hex, unhex};
use super::lobby::{Game, Hub};
use super::parts;
use super::proto::{self, Hello, Msg, Part};
use super::receive::{self, Choice, IncomingInfo, Received, Session};
use super::wire::Channel;
use super::{clean_name, clean_title, now, Peer};
use crate::apps::App;
use crate::bundle;
use crate::jobs::{Ctx, Event as Said, UiEvent};
use crate::settings::Settings;
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The first Pogue with this.
pub const SINCE: &str = "0.9.2";

const MOST_GAMES: usize = 5000;
const SHELF_LIMIT: usize = 16 << 20;
/// Pictures asked for at once, and what they may take together.
const MOST_PICTURES: usize = 12;
const PICTURES_LIMIT: usize = 6 << 20;
const PICTURE_SIDE: u32 = 128;
/// Pictures kept while a library is looked at.
const KEPT_PICTURES: usize = 400;
/// Computers connected with this one.
const MOST_CONNECTED: usize = 32;
/// Lines one computer may look at the library on, and games given at once, each to another computer.
const MOST_LINES: usize = 2;
const MOST_GIVEN: usize = 3;
/// How long what is there is as it was last looked at, also while a game is played here, and for how long a game is as large.
const SHELF_LIFE: Duration = Duration::from_secs(30);
const SHELF_LIFE_PLAYING: Duration = Duration::from_secs(300);
const SIZE_LIFE: Duration = Duration::from_secs(900);
/// How often a library that is looked at is asked for again.
const ASK_AGAIN: Duration = Duration::from_secs(20);
/// How long a game goes on being asked for when the other computer is away.
const BACK_WITHIN: Duration = Duration::from_secs(300);
/// How long another computer may take to say what it wants of what it was told: a place is held for it meanwhile.
const ANSWER_WITHIN: Duration = Duration::from_secs(5 * 60);

/// A game somebody shares.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Shared {
    pub id: String,
    pub title: String,
    pub game: Game,
    /// About how many bytes.
    pub size: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Shelf {
    /// The computer's name.
    pub name: String,
    pub rev: String,
    /// None: it is the one the other side has already.
    pub games: Option<Vec<Shared>>,
}

/// What goes for a game, or for things without one.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct About {
    pub size: u64,
    /// What the game is called among its files.
    pub item: String,
    pub parts: Vec<Part>,
    /// What can't be given, though it is there.
    pub not: Vec<Part>,
}

/// Why something isn't given.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Shut {
    /// The two aren't connected.
    Stranger,
    /// No such game is shared.
    Gone,
    /// Somebody is playing it there.
    Playing,
    /// The player there stopped it a moment ago.
    Stopped,
    #[serde(other)]
    Other,
}

/// A computer connected with this one.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Connected {
    /// Its public key, in hex.
    pub key: String,
    pub name: String,
    /// When (seconds since 1970).
    pub since: u64,
    /// The player here takes from it also what nothing here can compare with the makers' lists, for lack of internet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchecked: bool,
}

impl Connected {
    pub fn id(&self) -> String {
        unhex(&self.key).map(|k| identity::fingerprint(&k)).unwrap_or_default()
    }
}

/// Somebody who wants to be connected with this computer.
pub struct Asked {
    /// Of this question, for the window.
    pub key: String,
    pub name: String,
    pub id: String,
    /// Taken by the answer: the connection.
    pub session: Arc<Mutex<Option<Session>>>,
}

/// A game somebody is copying from here.
#[derive(Clone)]
pub struct Giving {
    pub id: String,
    pub name: String,
    /// A game's; none: what games run on.
    pub title: String,
    /// It goes by now.
    pub begun: bool,
    pub progress: f32,
    stop: Arc<AtomicBool>,
}

/// How far a game is that is wanted from another computer.
#[derive(Clone, Debug, PartialEq)]
pub enum Getting {
    Waiting,
    Now(f32),
    /// It is all here, and is set up next.
    Arrived,
    Failed(String),
}

pub enum Happened {
    /// The other side ended it: its name.
    Ended(String),
}

#[derive(Default)]
struct State {
    /// Being connected with at the moment: neither asks the other before both know.
    pairing: Vec<String>,
    /// Not connected any more, whatever became of the file.
    ended: HashSet<String>,
    giving: Vec<Giving>,
    lines: HashMap<String, usize>,
    /// Whom the player here stopped a moment ago, and when each last asked for a game.
    stopped: HashMap<String, Instant>,
    asked: HashMap<String, Instant>,
    /// The computers games are being got from: one line to each at a time.
    calling: HashSet<String>,
    /// By the computer and the game's id there.
    getting: HashMap<(String, String), Getting>,
    arrived: Vec<(Game, String)>,
    happened: Vec<Happened>,
}

/// What could go, as last looked at.
#[derive(Default)]
struct Stock {
    made: Option<Instant>,
    games: Arc<Vec<(App, Shared)>>,
    sizes: HashMap<String, (Instant, u64)>,
}

/// How what games run on is called among what is being got.
pub const THINGS: &str = "things";

#[derive(Default)]
pub struct Family {
    state: Mutex<State>,
    stock: Mutex<Stock>,
    things: Mutex<Option<(Instant, Vec<parts::Thing>)>>,
    asks: AtomicBool,
}

fn file() -> PathBuf {
    paths::gui_config().join("network/connected.json")
}

fn read(file: &Path) -> Result<Vec<Connected>, String> {
    match std::fs::read(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        d => d.map_err(|e| e.to_string()).and_then(|d| serde_json::from_slice(&d).map_err(|e| e.to_string())).map_err(|e| format!("{}: {e}", file.display())),
    }
}

/// One written down, or taken out.
fn change(file: &Path, key: &str, to: Option<Connected>) -> Result<(), String> {
    alter(file, key, |_| to)
}

/// Something about one that is still connected: who was disconnected meanwhile stays so.
fn adjust(file: &Path, key: &str, f: impl FnOnce(&mut Connected)) -> Result<(), String> {
    alter(file, key, |c| c.map(|mut c| { f(&mut c); c }))
}

fn alter(file: &Path, key: &str, to: impl FnOnce(Option<Connected>) -> Option<Connected>) -> Result<(), String> {
    // (two at a time would undo each other's)
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let fail = |e: std::io::Error| format!("{}: {e}", file.display());
    let mut all: Vec<Connected> = util::json_to_change(file)?;
    let before = all.clone();
    let at = all.iter().position(|c| c.key == key);
    match (at, to(at.map(|at| all[at].clone()))) {
        (Some(at), Some(c)) => all[at] = c,
        (Some(at), None) => { all.remove(at); }
        (None, Some(_)) if all.len() >= MOST_CONNECTED => return Err(t!("Too many computers are connected already: disconnect one first.").into()),
        (None, Some(c)) => all.push(c),
        (None, None) => {}
    }
    if all == before {
        return Ok(());
    }
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("."))).map_err(fail)?;
    util::write_atomic(file, &serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?).map_err(fail)?;
    std::fs::set_permissions(file, std::os::unix::fs::PermissionsExt::from_mode(0o600)).map_err(fail)
}

/// Whether computers connected with this one are to find it, also while its window is closed. (The same with none connected:
/// that is nobody else's business.)
pub fn is_there(s: &Settings) -> bool {
    s.takes_offers()
}

/// How it is with a computer that takes something from here.
#[derive(PartialEq)]
enum Still {
    Connected,
    /// It isn't connected, or not any more.
    Stranger,
    /// Nothing is given at the moment, which ends nothing: other Pogues aren't to find this one, it is in arcade mode, or the
    /// list can't be read.
    Shut,
}

fn still(hub: &Hub, key: &str) -> Still {
    if !Settings::load().takes_offers() {
        return Still::Shut;
    }
    match hub.family.find(key) {
        Ok(Some(_)) => Still::Connected,
        Ok(None) => Still::Stranger,
        Err(_) => Still::Shut,
    }
}

/// Messages answered here.
pub(super) fn is_about(m: &Msg) -> bool {
    matches!(m, Msg::Connect | Msg::Library { .. } | Msg::Pictures { .. } | Msg::Take { .. } | Msg::Things | Msg::TakeThings { .. } | Msg::Disconnect)
}

impl Family {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Somebody is at a window here, and can be asked.
    pub fn set_can_ask(&self, on: bool) {
        self.asks.store(on, Ordering::SeqCst);
    }

    pub(super) fn can_ask(&self) -> bool {
        self.asks.load(Ordering::SeqCst)
    }

    /// The computers connected with this one, by name.
    pub fn list(&self) -> Vec<Connected> {
        if crate::arcade::is_on() {
            return Vec::new();
        }
        let mut all = read(&file()).unwrap_or_else(|e| { eprintln!("pogue: network: {e}"); Vec::new() });
        let s = self.lock();
        all.retain(|c| !s.ended.contains(&c.key));
        all.sort_by_key(|c| (c.name.to_lowercase(), c.key.clone()));
        all
    }

    /// (a list that can't be read isn't a no, nor is arcade mode: that would end it for good)
    fn find(&self, key: &str) -> Result<Option<Connected>, String> {
        if crate::arcade::is_on() {
            return Err("in arcade mode".into());
        }
        if self.lock().ended.contains(key) {
            return Ok(None);
        }
        Ok(read(&file())?.into_iter().find(|c| c.key == key))
    }

    /// Whether it is known to have ended.
    fn is_over(&self, key: &str) -> bool {
        matches!(self.find(key), Ok(None))
    }

    /// The same for somebody who may be being connected right now: until that is settled there is no answer.
    fn find_settled(&self, key: &str) -> Result<Option<Connected>, String> {
        let since = Instant::now();
        while self.lock().pairing.iter().any(|k| k == key) && since.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.find(key)
    }

    fn write_down(&self, key: &str, name: &str) -> Result<(), String> {
        let name = clean_name(name);
        let name = if name.is_empty() { unhex(key).map(|k| identity::short(&identity::fingerprint(&k))).unwrap_or_default() } else { name };
        change(&file(), key, Some(Connected { key: key.into(), name, since: now(), unchecked: false }))?;
        self.lock().ended.remove(key);
        Ok(())
    }

    /// Nothing goes either way any more, from now on.
    fn end(&self, key: &str) -> Result<(), String> {
        {
            let mut s = self.lock();
            s.ended.insert(key.into());
            let id = unhex(key).map(|k| identity::fingerprint(&k)).unwrap_or_default();
            s.giving.iter().filter(|g| g.id == id).for_each(|g| g.stop.store(true, Ordering::SeqCst));
        }
        change(&file(), key, None)
    }

    pub fn happened(&self) -> Vec<Happened> {
        std::mem::take(&mut self.lock().happened)
    }

    /// Games that came, and whose they were.
    pub fn arrived(&self) -> Vec<(Game, String)> {
        std::mem::take(&mut self.lock().arrived)
    }

    /// What others are copying from here at the moment.
    pub fn giving(&self) -> Vec<Giving> {
        self.lock().giving.clone()
    }

    /// The player here doesn't want it now: nothing more for that computer for a minute.
    pub fn stop_giving(&self, id: &str) {
        let mut s = self.lock();
        s.stopped.insert(id.into(), Instant::now());
        s.giving.iter().filter(|g| g.id == id).for_each(|g| g.stop.store(true, Ordering::SeqCst));
    }

    pub fn getting(&self, from: &str) -> HashMap<String, Getting> {
        self.lock().getting.iter().filter(|((c, _), _)| c == from).map(|((_, g), how)| (g.clone(), how.clone())).collect()
    }

    /// Nothing is being set up any more: what arrived is in the library, or can be got again.
    pub fn all_set_up(&self) {
        self.lock().getting.retain(|_, g| *g != Getting::Arrived);
    }

    fn set_getting(&self, from: &str, game: &str, how: Option<Getting>) {
        let at = (from.to_string(), game.to_string());
        let mut s = self.lock();
        match how {
            Some(h) => s.getting.insert(at, h),
            None => s.getting.remove(&at),
        };
    }
}

// ------------------------------------------------------------------------------------------------------------ connecting

/// How long the other side has to say that it has written this one down.
const TO_WRITE: Duration = Duration::from_secs(30);

struct Pairing<'a>(&'a Family, String);

impl<'a> Pairing<'a> {
    fn new(f: &'a Family, key: &str) -> Pairing<'a> {
        f.lock().pairing.push(key.into());
        Pairing(f, key.into())
    }
}

impl Drop for Pairing<'_> {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        if let Some(at) = s.pairing.iter().position(|k| *k == self.1) {
            s.pairing.remove(at);
        }
    }
}

/// Both write the other down, or neither: where only one could, the first question between them ends it there too.
fn settle(hub: &Hub, ch: &mut Channel, key: &str, name: &str, first: bool) -> Result<(), String> {
    let before = hub.family.find(key)?;
    hub.family.write_down(key, name)?;
    ch.set_timeout(TO_WRITE);
    let got = |ch: &mut Channel| match ch.recv_json::<Msg>(proto::SMALL_LIMIT)? {
        Msg::Got => Ok(()),
        _ => Err(t!("The other computer sent something it shouldn't have").to_string()),
    };
    let r = if first { ch.send_json(&Msg::Got).and_then(|_| got(ch)) } else { got(ch).and_then(|_| ch.send_json(&Msg::Got)) };
    if r.is_err() && before.is_none() {
        let _ = hub.family.end(key);
    }
    r
}

/// Ask another computer to be connected with this one: a job. Its player says yes there, and the code it shows is typed here.
pub fn connect(ctx: &Ctx, hub: &Arc<Hub>, peer: &Peer) -> Result<String, String> {
    use super::send::{self, Stop};
    let why = |s: Stop| match s { Stop::Fatal(e) | Stop::Cut(e) => e };
    let name = peer.name.clone();
    ctx.step(t!("Connecting to {name}", name));
    let me = hub.net().ok_or_else(|| t!("Pogue isn't on the network at the moment").to_string())?.0;
    let mut ch = call(hub, peer).map_err(|e| e.text(&name))?;
    ch.send_json(&Msg::Connect)?;
    ctx.step(t!("Waiting for somebody at {name} to say yes", name));
    let d = send::decision(ctx, &mut ch).map_err(why)?;
    if !d.accept {
        let reason = clean_title(&d.reason);
        return Err(if reason.is_empty() { t!("{name} declined", name).into() } else { t!("{name} declined: {reason}", name, reason).into() });
    }
    let key = hex(&ch.remote);
    let _pairing = Pairing::new(&hub.family, &key);
    // (it shows the code for as long)
    ch.set_timeout(Duration::from_secs(600));
    send::pair_sender(ctx, &mut ch, &me, &hex(&identity::random::<16>()), &name, false).map_err(why)?;
    settle(hub, &mut ch, &key, &name, true)?;
    Ok(t!("Connected with {name}: you see each other's games now.", name))
}

/// The player here said yes: the code is shown here, and typed at the other computer. A job.
pub fn accept(ctx: &Ctx, hub: &Arc<Hub>, key: &str, name: &str, session: Session, code: &str) -> Result<String, String> {
    let me = hub.net().ok_or_else(|| t!("Pogue isn't on the network at the moment").to_string())?.0;
    let mut ch = session.ch;
    receive::done_asking(&identity::fingerprint(&ch.remote));
    ch.set_timeout(Duration::from_secs(60));
    ch.send_json(&Msg::Decision(proto::Decision { accept: true, pair: true, ..Default::default() }))?;
    ctx.step(t!("Waiting for the code to be typed on {name}", name));
    let theirs = hex(&ch.remote);
    let _pairing = Pairing::new(&hub.family, &theirs);
    receive::pair_receiver(ctx, &mut ch, &me, code, name, key, false)?;
    if ctx.cancelled() || crate::arcade::is_on() {
        return Err(t!("Cancelled").into());
    }
    settle(hub, &mut ch, &theirs, name, false)?;
    Ok(t!("Connected with {name}: you see each other's games now.", name))
}

/// End it, on both sides: here at once, there when it can be told.
pub fn disconnect(hub: &Arc<Hub>, c: &Connected) -> Result<(), String> {
    let r = hub.family.end(&c.key);
    hub.wake();
    if let Some(peer) = hub.peer(&c.id()) {
        let hub = hub.clone();
        std::thread::spawn(move || {
            let said = call(&hub, &peer).map_err(|e| e.text(&peer.name)).and_then(|mut ch| ch.send_json(&Msg::Disconnect).and_then(|_| ch.recv_json::<Msg>(proto::SMALL_LIMIT)));
            if let Err(e) = said {
                eprintln!("pogue: network: {}: {e}", peer.name);
            }
        });
    }
    r
}

/// The other side ended it.
fn ended_there(hub: &Hub, key: &str) {
    if let Ok(Some(c)) = hub.family.find(key) {
        if let Err(e) = hub.family.end(key) {
            eprintln!("pogue: network: {e}");
        }
        hub.family.lock().happened.push(Happened::Ended(c.name));
        hub.wake();
    }
}

// --------------------------------------------------------------------------------------------------------------- calling

#[derive(Debug)]
enum Trouble {
    /// It can't be reached at the moment, or not any more: it may come back.
    Away(String),
    /// Its Pogue has no shared libraries.
    Old,
    Arcade,
    Shut(Shut),
    Wrong(String),
}

impl From<String> for Trouble {
    fn from(e: String) -> Self {
        Trouble::Away(e)
    }
}

impl Trouble {
    fn text(&self, name: &str) -> String {
        match self {
            Trouble::Away(e) | Trouble::Wrong(e) => e.clone(),
            Trouble::Old => t!("{name}'s Pogue is too old to share its library: it needs an update.", name),
            Trouble::Arcade => t!("{name} is in arcade mode, where libraries aren't shared.", name),
            Trouble::Shut(Shut::Stranger) => t!("{name} isn't connected with this computer any more.", name),
            Trouble::Shut(Shut::Playing) => t!("Somebody is playing it on {name} at the moment. Get it once they have finished.", name),
            Trouble::Shut(Shut::Stopped) => t!("Somebody at {name} stopped it. You can try again in a minute.", name),
            Trouble::Shut(Shut::Gone | Shut::Other) => t!("{name} doesn't share it any more.", name),
        }
    }
}

fn call(hub: &Hub, peer: &Peer) -> Result<Channel, Trouble> {
    if crate::arcade::is_on() {
        return Err(Trouble::Wrong(t!("In arcade mode games come and go through the owner's desk only.").into()));
    }
    let (me, _, _) = hub.net().ok_or_else(|| Trouble::Away(t!("Pogue isn't on the network at the moment").into()))?;
    let (ch, theirs) = super::send::connect(&me, peer, &super::shown_name(&Settings::load()))?;
    if theirs.can(proto::ARCADE) {
        return Err(Trouble::Arcade);
    }
    if !theirs.can(proto::LIBRARY) {
        return Err(Trouble::Old);
    }
    Ok(ch)
}

/// One of those connected with this computer, where it is now.
fn call_connected(hub: &Hub, c: &Connected) -> Result<Channel, Trouble> {
    if hub.family.find(&c.key)?.is_none() {
        return Err(Trouble::Shut(Shut::Stranger));
    }
    let peer = hub.peer(&c.id()).ok_or_else(|| Trouble::Away(t!("{name} can't be reached", name = c.name).into()))?;
    call(hub, &peer)
}

/// The next message that isn't Wait; what is shut is an error. `stop`: nobody waits for it any more.
fn answer_of(hub: &Hub, c: &Connected, ch: &mut Channel, limit: usize, stop: &dyn Fn() -> bool) -> Result<Msg, Trouble> {
    loop {
        match ch.recv_json::<Msg>(limit)? {
            Msg::Wait if stop() => return Err(Trouble::Away("given up here".into())),
            Msg::Wait => continue,
            Msg::Shut { why } => {
                if why == Shut::Stranger {
                    ended_there(hub, &c.key);
                }
                return Err(Trouble::Shut(why));
            }
            m => return Ok(m),
        }
    }
}

/// Something that may take a while, with the other side told to wait.
fn meanwhile<T: Send>(ch: &mut Channel, work: impl FnOnce() -> T + Send) -> Result<T, String> {
    std::thread::scope(|s| {
        let work = s.spawn(work);
        let mut said = Instant::now();
        while !work.is_finished() {
            std::thread::sleep(Duration::from_millis(10));
            if said.elapsed() > Duration::from_secs(5) {
                said = Instant::now();
                // (a line that is cut is noticed with what follows)
                let _ = ch.send_json(&Msg::Wait);
            }
        }
        work.join().map_err(|_| "it stopped unexpectedly".to_string())
    })
}

// ------------------------------------------------------------------------------------------------------- what is shared

/// A game's id for others: always the same, and nothing can be read from it.
fn id_of(a: &App) -> String {
    crate::github::sha256_of(format!("shared {}", a.id()).as_bytes())[..32].to_string()
}

/// Whether others see this game.
fn is_shared(a: &App, hidden: &[String]) -> bool {
    !hidden.contains(&a.id()) && crate::playable::why(a).is_none() && bundle::can_export(a) && !bundle::is_system(a)
}

/// All that is shared, the same as shortly before. What was hidden since isn't in it.
fn stock(hub: &Hub) -> Vec<(App, Shared)> {
    let mut stock = hub.family.stock.lock().unwrap_or_else(|e| e.into_inner());
    let life = if super::send::somebody_plays() { SHELF_LIFE_PLAYING } else { SHELF_LIFE };
    if stock.made.is_none_or(|t| t.elapsed() > life) {
        let hidden = Settings::load().hidden;
        let mut apps: Vec<App> = super::lobby::library().into_iter().filter(|a| is_shared(a, &hidden)).collect();
        // (of a Store app that is there in several versions the newest)
        apps.sort_by_cached_key(|a| std::cmp::Reverse(crate::assoc::version_key(a.version.as_deref().unwrap_or(""))));
        let mut seen = HashSet::new();
        apps.retain(|a| !a.is_uwp() || seen.insert(a.name.clone()));
        stock.sizes.retain(|_, (t, _)| t.elapsed() < SIZE_LIFE);
        let renamed = crate::settings::State::load().renamed;
        let mut games: Vec<(App, Shared)> = Vec::new();
        for a in apps {
            let Some(mut game) = Game::of(&a) else { continue };
            game.runner.clear();
            let size = stock.sizes.entry(a.id()).or_insert_with(|| (Instant::now(), bundle::size(&a))).1;
            // (one whose files aren't there at the moment)
            if size == 0 {
                continue;
            }
            let title = renamed.get(&a.name).cloned().unwrap_or_else(|| a.title().to_string());
            games.push((a.clone(), Shared { id: id_of(&a), title, game, size }));
        }
        games.sort_by_cached_key(|(_, g)| (g.title.to_lowercase(), g.id.clone()));
        games.truncate(MOST_GAMES);
        stock.games = Arc::new(games);
        stock.made = Some(Instant::now());
    }
    let games = stock.games.clone();
    drop(stock);
    let hidden = Settings::load().hidden;
    games.iter().filter(|(a, _)| !hidden.contains(&a.id())).cloned().collect()
}

fn shelf(hub: &Hub, seen: &str) -> Shelf {
    let games: Vec<Shared> = stock(hub).into_iter().map(|(_, g)| g).collect();
    let rev = crate::github::sha256_of(&serde_json::to_vec(&games).unwrap_or_default())[..32].to_string();
    Shelf { name: super::computer_name(&Settings::load()), games: (rev != seen).then_some(games), rev }
}

/// What games run on, as others see it.
fn things(hub: &Hub) -> Vec<parts::Thing> {
    let mut last = hub.family.things.lock().unwrap_or_else(|e| e.into_inner());
    let life = if super::send::somebody_plays() { SHELF_LIFE_PLAYING } else { SHELF_LIFE };
    match last.as_ref() {
        Some((at, all)) if at.elapsed() < life => all.clone(),
        _ => {
            let all = parts::shown_to_others(&parts::things());
            *last = Some((Instant::now(), all.clone()));
            all
        }
    }
}

/// A place taken by a computer that looks at the library; given back in the end.
struct Line<'a>(&'a Family, String);

impl<'a> Line<'a> {
    fn new(f: &'a Family, id: &str) -> Option<Line<'a>> {
        let mut s = f.lock();
        let n = s.lines.entry(id.into()).or_insert(0);
        if *n >= MOST_LINES {
            return None;
        }
        *n += 1;
        Some(Line(f, id.into()))
    }
}

impl Drop for Line<'_> {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        if let Some(n) = s.lines.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                s.lines.remove(&self.1);
            }
        }
    }
}

/// A connection that began with one of these messages, answered.
pub(super) fn answer(hub: &Arc<Hub>, mut ch: Channel, theirs: &Hello, mut msg: Msg) -> Result<(), String> {
    let key = hex(&ch.remote);
    let id = identity::fingerprint(&ch.remote);
    ch.set_timeout(Duration::from_secs(60));
    let mut line = None;
    loop {
        let start = Instant::now();
        // (each time: it may have ended meanwhile, or been shut)
        if !matches!(msg, Msg::Disconnect) && !Settings::load().takes_offers() {
            return Err("not accepting".into());
        }
        let Some(who) = hub.family.find_settled(&key)? else { return ch.send_json(&Msg::Shut { why: Shut::Stranger }) };
        match msg {
            Msg::Take { id: game, has } => return give(hub, ch, theirs, &who, What::Game(game, has)),
            Msg::TakeThings { names } => return give(hub, ch, theirs, &who, What::Things(names)),
            Msg::Disconnect => {
                ended_there(hub, &key);
                return ch.send_json(&Msg::Got);
            }
            _ => {}
        }
        if line.is_none() {
            line = Some(Line::new(&hub.family, &id).ok_or("too many lines")?);
        }
        match msg {
            Msg::Library { seen } => {
                let shelf = meanwhile(&mut ch, || shelf(hub, &seen))?;
                ch.send_json(&Msg::Shelf(shelf))?;
            }
            Msg::Things => {
                let same = theirs.same_kind(crate::arch::Arch::HERE);
                let things = meanwhile(&mut ch, || if same { things(hub) } else { Vec::new() })?;
                ch.send_json(&Msg::Stock { things })?;
            }
            Msg::Pictures { ids } => {
                let pictures = meanwhile(&mut ch, || {
                    let all = stock(hub);
                    let wanted: BTreeSet<&String> = ids.iter().take(MOST_PICTURES).collect();
                    wanted.into_iter().filter_map(|id| all.iter().find(|(_, g)| g.id == *id)).map(|(a, g)| {
                        (g.id.clone(), super::send::icon_of(a).map(|p| super::send::small_icon(&p)).unwrap_or_default())
                    }).collect()
                })?;
                ch.send_json(&Msg::Pictured { pictures })?;
            }
            _ => return Err("nothing to answer".into()),
        }
        msg = ch.recv_json::<Msg>(proto::SMALL_LIMIT)?;
        // (never faster than that, whatever the other side does)
        std::thread::sleep(Duration::from_millis(100).saturating_sub(start.elapsed()));
    }
}

// --------------------------------------------------------------------------------------------------------------- giving

/// A game being given, in the list of them as long as it is.
struct Given<'a>(&'a Hub, Arc<AtomicBool>);

impl Drop for Given<'_> {
    fn drop(&mut self) {
        self.0.family.lock().giving.retain(|g| !Arc::ptr_eq(&g.stop, &self.1));
        self.0.wake();
    }
}

/// What a computer connected with this one takes.
enum What {
    /// By its id, and what it runs on that is there already.
    Game(String, Vec<String>),
    /// What games run on, by its names.
    Things(Vec<String>),
}

fn give(hub: &Arc<Hub>, mut ch: Channel, theirs: &Hello, who: &Connected, what: What) -> Result<(), String> {
    let id = who.id();
    let shut = |ch: &mut Channel, why| ch.send_json(&Msg::Shut { why });
    // one after another, and not as fast as somebody can ask
    let last = hub.family.lock().asked.insert(id.clone(), Instant::now());
    if let Some(t) = last {
        std::thread::sleep(Duration::from_millis(500).saturating_sub(t.elapsed()));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = |s: &State| s.stopped.get(&id).is_some_and(|t| t.elapsed() < Duration::from_secs(60));
    let mut said = Instant::now();
    loop {
        {
            let mut s = hub.family.lock();
            if stopped(&s) {
                drop(s);
                return shut(&mut ch, Shut::Stopped);
            }
            // (a line from before that wasn't seen to end)
            s.giving.iter().filter(|g| g.id == id).for_each(|g| g.stop.store(true, Ordering::SeqCst));
            if s.giving.len() < MOST_GIVEN && !s.giving.iter().any(|g| g.id == id) {
                s.giving.push(Giving { id: id.clone(), name: who.name.clone(), title: String::new(), begun: false, progress: 0.0, stop: stop.clone() });
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
        if said.elapsed() > Duration::from_secs(5) {
            said = Instant::now();
            ch.send_json(&Msg::Wait)?;
        }
    }
    let _given = Given(hub, stop.clone());
    let _packed = crate::given::uses_packed();
    let playing = AtomicBool::new(false);
    // why it can't go on, if so
    let over = || match still(hub, &who.key) {
        Still::Stranger => Some(Ok(Shut::Stranger)),
        Still::Shut => Some(Err("not accepting any more".to_string())),
        _ if playing.load(Ordering::SeqCst) => Some(Ok(Shut::Playing)),
        _ if stopped(&hub.family.lock()) => Some(Ok(Shut::Stopped)),
        _ if stop.load(Ordering::SeqCst) => Some(Err("another line took its place".to_string())),
        _ => None,
    };
    let end = |ch: &mut Channel, why: Result<Shut, String>| why.and_then(|why| shut(ch, why));
    // (it may have ended before this one could be stopped)
    if let Some(why) = over() {
        return end(&mut ch, why);
    }
    let mut play_key = None;
    let same = theirs.same_kind(crate::arch::Arch::HERE);
    let begin = |title: String| {
        if let Some(g) = hub.family.lock().giving.iter_mut().find(|g| Arc::ptr_eq(&g.stop, &stop)) {
            (g.title, g.begun) = (title, true);
        }
        hub.wake();
    };
    let (quiet, _) = std::sync::mpsc::channel();
    let preparing = Ctx::watched(quiet, stop.clone());
    let (mut plan, (needed, not)) = match &what {
        What::Game(game, has) => {
            let Some((app, shared)) = meanwhile(&mut ch, || stock(hub).into_iter().find(|(_, g)| g.id == *game))? else { return shut(&mut ch, Shut::Gone) };
            if crate::play::all_running().contains(&app.play_key()) {
                return shut(&mut ch, Shut::Playing);
            }
            play_key = Some(app.play_key());
            begin(clean_title(&shared.title));
            let (plan, needed) = meanwhile(&mut ch, || {
                let needed = if same { parts::needed_there(std::slice::from_ref(&app), has) } else { Vec::new() };
                (super::lobby::plan(&app), parts::with_packed(&preparing, needed))
            })?;
            let Ok(plan) = plan.map_err(|e| eprintln!("pogue: network: {}: {}", shared.title, crate::i18n::to_english(&e))) else { return shut(&mut ch, Shut::Gone) };
            (plan, needed)
        }
        What::Things(names) => {
            begin(String::new());
            let needed = meanwhile(&mut ch, || parts::with_packed(&preparing, if same { parts::chosen(parts::things(), names) } else { Vec::new() }))?;
            (bundle::Plan::default(), needed)
        }
    };
    drop(preparing);
    // (somebody may have begun to play it since)
    let look = || if play_key.as_ref().is_some_and(|k| crate::play::all_running().contains(k)) {
        playing.store(true, Ordering::SeqCst);
    };
    look();
    if let Some(why) = over() {
        return end(&mut ch, why);
    }
    let (size, item) = plan.manifest.games.first().map(|g| (g.size.max(1), g.id.clone())).unwrap_or_default();
    ch.send_json(&Msg::About(About { size, item, parts: needed.iter().map(|h| h.part.clone()).collect(), not }))?;
    // (somebody may be asked there: it says so every few seconds)
    let asked = Instant::now();
    let wanted = loop {
        let msg = ch.recv_json::<Msg>(proto::OFFER_LIMIT)?;
        look();
        if let Some(why) = over() {
            return end(&mut ch, why);
        }
        match msg {
            Msg::Wait if asked.elapsed() > ANSWER_WITHIN => return Err("nobody answered there".into()),
            Msg::Wait => continue,
            Msg::Parts { wanted } => break wanted,
            Msg::Cancel { .. } => return Ok(()),
            _ => return Err("the parts wanted expected".into()),
        }
    };
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Said)>();
    let ctx = Ctx::watched(tx, stop.clone());
    let done = std::thread::scope(|s| {
        let (hub, stop, key, look, playing) = (hub.clone(), stop.clone(), who.key.clone(), &look, &playing);
        let mut looked = Instant::now();
        s.spawn(move || for (_, e) in rx {
            if let Said::Progress(p) = e {
                if let Some(g) = hub.family.lock().giving.iter_mut().find(|g| Arc::ptr_eq(&g.stop, &stop)) {
                    g.progress = p.unwrap_or(0.0).clamp(0.0, 1.0);
                }
                if looked.elapsed() > Duration::from_secs(1) {
                    looked = Instant::now();
                    look();
                }
                // (whoever changed the file, a setting, or turned arcade mode on)
                if playing.load(Ordering::SeqCst) || still(&hub, &key) != Still::Connected {
                    stop.store(true, Ordering::SeqCst);
                }
                hub.wake();
            }
        });
        let along = parts::gather_for(&ctx, &mut ch, &needed, &wanted);
        let along = parts::put_first(&mut plan, along);
        let files: Vec<proto::FileEntry> = plan.entries.iter().map(|(e, p)| super::send::entry_of(e, p)).collect();
        let done = super::send::send_files(&ctx, &mut ch, &plan, &files, &along, theirs.can("zstd"), true);
        drop(ctx);
        done
    });
    use super::send::Stop;
    match done {
        Ok(()) => Ok(()),
        Err(e) => match (over(), e) {
            (Some(why), _) => end(&mut ch, why),
            (None, Stop::Cut(e)) => Err(e),
            (None, Stop::Fatal(e)) => {
                let _ = ch.send_json(&Msg::Cancel { reason: e.clone() });
                Err(e)
            }
        },
    }
}

// ------------------------------------------------------------------------------------------------------- looking at one

#[derive(Clone, PartialEq, Debug)]
pub enum Standing {
    Looking,
    Here,
    /// It can't be reached, or won't have it: why. It is tried again.
    Trouble(String),
    /// The two aren't connected any more.
    Over,
}

/// A small picture: RGBA, and how large.
pub type Picture = Arc<(Vec<u8>, [usize; 2])>;

pub struct Seen {
    pub standing: Standing,
    pub games: Arc<Vec<Shared>>,
    rev: String,
    /// None: it has none, or one that can't be shown. The newest last.
    pictures: Vec<(String, Option<Picture>)>,
    wanted: Vec<String>,
    /// What games run on there, once it was asked for: with the names of what is here of it.
    things: Option<Arc<(Vec<parts::Thing>, Vec<String>)>>,
    things_wanted: bool,
}

impl Seen {
    fn new(standing: Standing, games: Vec<Shared>) -> Seen {
        Seen { standing, games: Arc::new(games), rev: String::new(), pictures: Vec::new(), wanted: Vec::new(), things: None, things_wanted: false }
    }
}

/// Another computer's library while it is looked at: until this goes.
pub struct Visit {
    pub who: Connected,
    seen: Arc<Mutex<Seen>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Visit {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Visit {
    pub fn begin(hub: &Arc<Hub>, who: Connected) -> Visit {
        let seen = Arc::new(Mutex::new(Seen::new(Standing::Looking, Vec::new())));
        let v = Visit { who: who.clone(), seen: seen.clone(), stop: Arc::default() };
        let (hub, stop) = (hub.clone(), v.stop.clone());
        std::thread::spawn(move || look(&hub, &who, &seen, &stop));
        v
    }

    /// For pictures of the window: one that shows these games, without another computer.
    #[cfg(debug_assertions)]
    pub fn made_up(name: &str, games: Vec<Shared>, things: Vec<parts::Thing>, here: Vec<String>) -> Visit {
        let seen = Seen { things: Some(Arc::new((things, here))), ..Seen::new(Standing::Here, sound(games)) };
        Visit { who: Connected { key: "00".repeat(32), name: name.into(), ..Default::default() }, stop: Arc::default(), seen: Arc::new(Mutex::new(seen)) }
    }

    fn lock(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn now(&self) -> (Standing, Arc<Vec<Shared>>) {
        let s = self.lock();
        (s.standing.clone(), s.games.clone())
    }

    /// What games run on there, and the names of what is here. None: it is being asked for.
    pub fn things(&self) -> Option<Arc<(Vec<parts::Thing>, Vec<String>)>> {
        let mut s = self.lock();
        s.things_wanted |= s.things.is_none();
        s.things.clone()
    }

    /// Some of it came: look again.
    pub fn things_changed(&self) {
        let mut s = self.lock();
        s.things_wanted |= s.things.is_some();
    }

    /// Whether the other computer has said that it has no picture of a game.
    pub fn has_none(&self, id: &str) -> bool {
        self.lock().pictures.iter().any(|(i, p)| i == id && p.is_none())
    }

    /// A game's picture, asked for when it isn't here yet.
    pub fn picture(&self, id: &str) -> Option<Picture> {
        let mut s = self.lock();
        if let Some((_, p)) = s.pictures.iter().find(|(i, _)| i == id) {
            return p.clone();
        }
        if !s.wanted.iter().any(|w| w == id) {
            s.wanted.push(id.into());
            // (those scrolled past long ago)
            let over = s.wanted.len().saturating_sub(4 * MOST_PICTURES);
            s.wanted.drain(..over);
        }
        None
    }
}

/// What came as a list: names that can be shown, kinds known here, each once, no more than a library has.
fn sound(games: Vec<Shared>) -> Vec<Shared> {
    let mut ids = HashSet::new();
    games.into_iter().take(MOST_GAMES).filter_map(|g| {
        let game = g.game.cleaned()?;
        let known = match game.kind.as_str() {
            "store" => !game.key.is_empty(),
            "windows" | "win3x" | "dos" => true,
            "console" => game.console().is_some(),
            _ => false,
        };
        let title = Some(clean_title(&g.title)).filter(|t| !t.is_empty()).unwrap_or_else(|| game.title.clone());
        (known && super::lobby::is_id(&g.id) && ids.insert(g.id.clone())).then_some(Shared { id: g.id, title, game, size: g.size.min(1 << 50) })
    }).collect()
}

fn sound_things(all: Vec<parts::Thing>) -> Vec<parts::Thing> {
    let mut seen = HashSet::new();
    all.into_iter().take(1000).filter(|t| {
        parts::is_sound(&Part { name: t.name.clone(), sha256: "0".repeat(64), ..Default::default() }) && seen.insert(t.name.clone())
    }).map(|t| parts::Thing { title: clean_name(&t.title), size: t.size.min(1 << 40), ..t }).collect()
}

fn look(hub: &Arc<Hub>, who: &Connected, seen: &Mutex<Seen>, stop: &AtomicBool) {
    let lock = || seen.lock().unwrap_or_else(|e| e.into_inner());
    let mut line: Option<Channel> = None;
    let mut asked: Option<Instant> = None;
    while !stop.load(Ordering::SeqCst) {
        let r = look_once(hub, who, seen, stop, &mut line, &mut asked);
        let Err(t) = r else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        (line, asked) = (None, None);
        let over = matches!(t, Trouble::Shut(Shut::Stranger));
        lock().standing = if over { Standing::Over } else { Standing::Trouble(t.text(&who.name)) };
        hub.wake();
        if over {
            return;
        }
        for _ in 0..20 {
            if !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn look_once(hub: &Arc<Hub>, who: &Connected, seen: &Mutex<Seen>, stop: &AtomicBool, line: &mut Option<Channel>, asked: &mut Option<Instant>) -> Result<(), Trouble> {
    let lock = || seen.lock().unwrap_or_else(|e| e.into_inner());
    let ch = match line {
        Some(ch) => ch,
        None => line.insert(call_connected(hub, who)?),
    };
    if asked.is_none_or(|t| t.elapsed() > ASK_AGAIN) {
        // (ended here meanwhile)
        if hub.family.find(&who.key)?.is_none() {
            return Err(Trouble::Shut(Shut::Stranger));
        }
        let rev = lock().rev.clone();
        ch.send_json(&Msg::Library { seen: rev })?;
        let Msg::Shelf(s) = answer_of(hub, who, ch, SHELF_LIMIT, &|| stop.load(Ordering::SeqCst))? else { return Err(Trouble::Wrong(t!("The other computer sent something it shouldn't have").into())) };
        *asked = Some(Instant::now());
        // (called something else since)
        let name = clean_name(&s.name);
        if !name.is_empty() && name != who.name && hub.family.find(&who.key).is_ok_and(|c| c.is_some_and(|c| c.name != name)) {
            let _ = adjust(&file(), &who.key, |c| c.name = name);
        }
        let mut now = lock();
        now.standing = Standing::Here;
        if let Some(games) = s.games {
            now.games = Arc::new(sound(games));
            now.rev = s.rev.chars().take(64).collect();
        }
        drop(now);
        hub.wake();
        return Ok(());
    }
    if lock().things_wanted {
        ch.send_json(&Msg::Things)?;
        let Msg::Stock { things } = answer_of(hub, who, ch, proto::OFFER_LIMIT, &|| stop.load(Ordering::SeqCst))? else { return Err(Trouble::Wrong(t!("The other computer sent something it shouldn't have").into())) };
        let all = (sound_things(things), parts::in_place());
        let mut s = lock();
        (s.things, s.things_wanted) = (Some(Arc::new(all)), false);
        drop(s);
        hub.wake();
        return Ok(());
    }
    let ids: Vec<String> = {
        let mut s = lock();
        let n = s.wanted.len().min(MOST_PICTURES);
        // (the last asked for are those on the screen)
        let at = s.wanted.len() - n;
        s.wanted.split_off(at)
    };
    if ids.is_empty() {
        return Ok(());
    }
    ch.send_json(&Msg::Pictures { ids: ids.clone() })?;
    let Msg::Pictured { pictures } = answer_of(hub, who, ch, PICTURES_LIMIT, &|| stop.load(Ordering::SeqCst))? else { return Err(Trouble::Wrong(t!("The other computer sent something it shouldn't have").into())) };
    let mut came: HashMap<String, Picture> = pictures.into_iter().take(MOST_PICTURES).filter_map(|(id, p)| {
        let (rgba, w, h) = receive::icon(&p).filter(|(_, w, h)| *w <= PICTURE_SIDE && *h <= PICTURE_SIDE)?;
        Some((id, Arc::new((rgba, [w as usize, h as usize]))))
    }).collect();
    let mut s = lock();
    s.pictures.extend(ids.into_iter().map(|id| { let p = came.remove(&id); (id, p) }));
    let over = s.pictures.len().saturating_sub(KEPT_PICTURES);
    s.pictures.drain(..over);
    drop(s);
    hub.wake();
    Ok(())
}

// ------------------------------------------------------------------------------------------------------------- getting

struct Calling<'a>(&'a Hub, &'a str);

impl Drop for Calling<'_> {
    fn drop(&mut self) {
        self.0.family.lock().calling.remove(self.1);
    }
}

/// How it ended, when something didn't come.
enum Not {
    /// The next one may.
    This(String),
    /// None of them.
    All(String),
}

#[derive(Clone, Copy)]
enum Wanted<'a> {
    Game(&'a Shared),
    /// What games run on, by name.
    Things(&'a [String]),
}

/// What the player said about what can't be checked, for one transfer.
type Answer = Mutex<Option<bool>>;

/// What was wanted from the same computer before comes first.
fn wait_for_the_line<'a>(ctx: &Ctx, hub: &'a Hub, from: &'a str) -> Option<Calling<'a>> {
    let mut told = false;
    while !hub.family.lock().calling.insert(from.to_string()) {
        if ctx.cancelled() {
            return None;
        }
        if !std::mem::replace(&mut told, true) {
            ctx.step(t!("Waiting for what you chose before"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Some(Calling(hub, from))
}

/// One of them, stopped when the job is or the two aren't connected any more. `on`: what it says meanwhile.
fn watch_one(ctx: &Ctx, hub: &Arc<Hub>, who: &Connected, w: Wanted, allowed: &Answer, on: &mut dyn FnMut(Said)) -> Result<(), Not> {
    let r = std::thread::scope(|s| {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let one = Ctx::watched(tx, stop.clone());
        let work = s.spawn(move || get_one(&one, hub, who, w, allowed));
        loop {
            let over = work.is_finished();
            rx.try_iter().for_each(|(_, e)| on(e));
            if over {
                break;
            }
            if ctx.cancelled() || crate::arcade::is_on() || hub.family.is_over(&who.key) {
                stop.store(true, Ordering::SeqCst);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        work.join().unwrap_or_else(|_| Err(Not::This(t!("the job stopped unexpectedly (a bug in Pogue)").into())))
    });
    match r {
        // (ended here: its job was only stopped)
        Err(_) if hub.family.is_over(&who.key) => Err(Not::All(Trouble::Shut(Shut::Stranger).text(&who.name))),
        r => r,
    }
}

/// Get games from a computer connected with this one, one after another: a job that can be stopped, and goes on after a
/// break. The window sets each up as it comes.
pub fn get(ctx: &Ctx, hub: &Arc<Hub>, who: &Connected, games: Vec<Shared>) -> Result<String, String> {
    let from = who.id();
    let games: Vec<Shared> = {
        let mut s = hub.family.lock();
        // (each once at a time)
        let new: Vec<Shared> = games.into_iter().filter(|g| matches!(s.getting.get(&(from.clone(), g.id.clone())), None | Some(Getting::Failed(_)))).collect();
        new.iter().for_each(|g| { s.getting.insert((from.clone(), g.id.clone()), Getting::Waiting); });
        new
    };
    let set = |g: &Shared, how: Option<Getting>| {
        hub.family.set_getting(&from, &g.id, how);
        hub.wake();
    };
    let Some(_calling) = wait_for_the_line(ctx, hub, &from) else {
        games.iter().for_each(|g| set(g, None));
        return Err(t!("Cancelled").into());
    };
    let allowed = Answer::default();
    let total = games.iter().fold(0u64, |n, g| n.saturating_add(g.size)).max(1);
    let (mut before, mut came, mut failed, mut left) = (0u64, 0, Vec::new(), Vec::new());
    for (n, g) in games.iter().enumerate() {
        let r = watch_one(ctx, hub, who, Wanted::Game(g), &allowed, &mut |e| match e {
            Said::Progress(p) => {
                let p = p.unwrap_or(0.0).clamp(0.0, 1.0);
                set(g, Some(Getting::Now(p)));
                ctx.progress(Some(((before as f64 + g.size as f64 * p as f64) / total as f64) as f32));
            }
            Said::Step(step) if games.len() > 1 => ctx.step(t!("{title} ({n} of {of}): {step}", title = g.title, n = n + 1, of = games.len(), step)),
            Said::Step(step) => ctx.step(step),
            Said::Line(l) if !l.starts_with("==> ") => ctx.line(l),
            Said::Warning(w) => left.push(w),
            Said::Ui(u) => ctx.ui(u),
            _ => {}
        });
        before = before.saturating_add(g.size);
        match r {
            Ok(()) => {
                came += 1;
                set(g, Some(Getting::Arrived));
            }
            Err(e) => {
                let (why, all) = match e {
                    Not::This(e) => (e, false),
                    Not::All(e) => (e, true),
                };
                if ctx.cancelled() {
                    games[n..].iter().for_each(|g| set(g, None));
                    return Err(t!("Cancelled").into());
                }
                // (when nothing more can come, that goes for the rest too)
                for g in &games[n..if all { games.len() } else { n + 1 }] {
                    set(g, Some(Getting::Failed(why.clone())));
                    ctx.line(format!("{}: {why}", clean_title(&g.title)));
                    failed.push((g.title.clone(), why.clone()));
                }
                if all {
                    break;
                }
            }
        }
    }
    left.sort();
    left.dedup();
    if !failed.is_empty() {
        left.iter().for_each(|w| ctx.line(w.clone()));
    }
    let text = match failed.into_iter().next() {
        None => tn!(came, "Received {n} game from {name}", "Received {n} games from {name}", name = who.name),
        Some((_, why)) if games.len() == 1 => return Err(why),
        Some((title, why)) => return Err(t!("{n} of {of} games came from {name}. {title} didn't: {reason}", n = came, of = games.len(), name = who.name, title, reason = why)),
    };
    // (whole sentences, one below the other)
    Ok(std::iter::once(text).chain(left).collect::<Vec<_>>().join("\n"))
}

/// Get some of what games run on, without a game: a job, as above.
pub fn get_things(ctx: &Ctx, hub: &Arc<Hub>, who: &Connected, names: &[String]) -> Result<String, String> {
    let from = who.id();
    let set = |how: Option<Getting>| {
        hub.family.set_getting(&from, THINGS, how);
        hub.wake();
    };
    set(Some(Getting::Waiting));
    let Some(_calling) = wait_for_the_line(ctx, hub, &from) else {
        set(None);
        return Err(t!("Cancelled").into());
    };
    let mut left = Vec::new();
    let r = watch_one(ctx, hub, who, Wanted::Things(names), &Answer::default(), &mut |e| match e {
        Said::Progress(p) => {
            set(Some(Getting::Now(p.unwrap_or(0.0).clamp(0.0, 1.0))));
            ctx.progress(p);
        }
        Said::Step(s) => ctx.step(s),
        Said::Line(l) if !l.starts_with("==> ") => ctx.line(l),
        Said::Warning(w) => left.push(w),
        Said::Ui(u) => ctx.ui(u),
        _ => {}
    });
    left.dedup();
    match r {
        Ok(()) => {
            set(Some(Getting::Arrived));
            let text = t!("Received from {name}, and put in place next", name = who.name);
            Ok(std::iter::once(text).chain(left).collect::<Vec<_>>().join("\n"))
        }
        Err(_) if ctx.cancelled() => {
            set(None);
            Err(t!("Cancelled").into())
        }
        Err(Not::This(e) | Not::All(e)) => {
            set(Some(Getting::Failed(e.clone())));
            Err(std::iter::once(e).chain(left).collect::<Vec<_>>().join("\n"))
        }
    }
}

fn get_one(ctx: &Ctx, hub: &Arc<Hub>, who: &Connected, w: Wanted, allowed: &Answer) -> Result<(), Not> {
    let id = who.id();
    // (always the same for this game: what has come of it is gone on from another time too)
    let what = match w { Wanted::Game(g) => g.id.clone(), Wanted::Things(names) => names.join(" ") };
    let transfer = crate::github::sha256_of(format!("library {id} {what}").as_bytes())[..32].to_string();
    let dir = receive::incoming_dir().join(&transfer);
    let clean = || {
        let _ = std::fs::remove_dir_all(&dir);
    };
    let cancelled = || {
        clean();
        Not::This(t!("Cancelled").into())
    };
    std::fs::create_dir_all(dir.join("files")).map_err(|e| Not::This(format!("{}: {e}", dir.display())))?;
    let _ = std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700));
    ctx.step(t!("Connecting to {name}", name = who.name));
    let mut agreed: Option<Vec<Part>> = None;
    let mut since = Instant::now();
    loop {
        if ctx.cancelled() {
            return Err(cancelled());
        }
        let (began, mut answered) = (Instant::now(), false);
        let trouble = match try_one(ctx, hub, who, w, &transfer, &dir, &mut agreed, &mut answered, allowed) {
            Ok(r) => {
                if let Wanted::Game(g) = w {
                    if let Err(e) = super::lobby::is_what_was_offered(&r.manifest, &g.game) {
                        eprintln!("pogue: network: {}: {e}", who.name);
                        clean();
                        return Err(Not::This(t!("What {name} sent isn't the game you chose.", name = who.name)));
                    }
                    hub.family.lock().arrived.push((g.game.clone(), who.name.clone()));
                }
                ctx.ui(UiEvent::NetReceived(Box::new(r)));
                return Ok(());
            }
            Err(_) if ctx.cancelled() => return Err(cancelled()),
            Err(t) => t,
        };
        // (it was there for a while: the time for it to come back begins again)
        if answered && began.elapsed() > Duration::from_secs(5) {
            since = Instant::now();
        }
        let text = trouble.text(&who.name);
        match trouble {
            Trouble::Away(_) if since.elapsed() > BACK_WITHIN => {
                return Err(Not::All(t!("{name} can't be reached any more. What came so far is kept: get the same again later, and it goes on from there.", name = who.name)));
            }
            Trouble::Away(e) => {
                ctx.line(format!("The connection was cut off: {e}"));
                ctx.step(t!("Connecting to {name} again", name = who.name));
                std::thread::sleep(Duration::from_secs(1));
            }
            // (what came of it is kept, as below)
            Trouble::Shut(Shut::Playing) => return Err(Not::This(text)),
            Trouble::Shut(Shut::Gone | Shut::Other) => {
                clean();
                return Err(Not::This(text));
            }
            // (kept for when it is wanted again)
            Trouble::Shut(Shut::Stopped) | Trouble::Arcade => return Err(Not::All(text)),
            Trouble::Shut(Shut::Stranger) | Trouble::Old => {
                clean();
                return Err(Not::All(text));
            }
            Trouble::Wrong(_) => {
                clean();
                return Err(Not::This(text));
            }
        }
    }
}

/// Whether the player here takes what can't be checked: asked once for a transfer, and a yes holds for this computer.
fn takes_unchecked(ctx: &Ctx, hub: &Hub, who: &Connected, what: &str, allowed: &Answer) -> bool {
    let mut said = allowed.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(yes) = *said {
        return yes;
    }
    let now = hub.family.find(&who.key).ok().flatten();
    if now.is_some_and(|c| c.unchecked) {
        return true;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let waits = Arc::new(());
    ctx.step(t!("Waiting for your answer"));
    ctx.ui(UiEvent::NetAskUnchecked { peer: who.name.clone(), what: what.into(), reply: tx, waits: Arc::downgrade(&waits) });
    let yes = loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(yes) => break yes,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !ctx.cancelled() => {}
            Err(_) => return false,
        }
    };
    *said = Some(yes);
    if yes {
        if let Err(e) = adjust(&file(), &who.key, |c| c.unchecked = true) {
            eprintln!("pogue: network: {e}");
        }
    }
    yes
}

/// One connection's worth of it.
#[allow(clippy::too_many_arguments)]
fn try_one(ctx: &Ctx, hub: &Arc<Hub>, who: &Connected, w: Wanted, transfer: &str, dir: &Path, agreed: &mut Option<Vec<Part>>, answered: &mut bool, allowed: &Answer)
           -> Result<Received, Trouble> {
    let odd = || Trouble::Wrong(t!("The other computer sent something it shouldn't have").into());
    let mut ch = call_connected(hub, who)?;
    ch.set_timeout(Duration::from_secs(60));
    let ask = match w {
        Wanted::Game(g) => Msg::Take { id: g.id.clone(), has: meanwhile(&mut ch, parts::in_place)? },
        Wanted::Things(names) => Msg::TakeThings { names: names.to_vec() },
    };
    ch.send_json(&ask)?;
    ctx.step(t!("Looking at what is needed"));
    let Msg::About(about) = answer_of(hub, who, &mut ch, proto::OFFER_LIMIT, &|| ctx.cancelled())? else { return Err(odd()) };
    *answered = true;
    match w {
        // (far more than the list said: what the player saw isn't what would come)
        Wanted::Game(g) if about.size > (g.size + g.size / 2).saturating_add(1 << 30) => {
            return Err(Trouble::Wrong(t!("What {name} sent isn't the game you chose.", name = who.name)));
        }
        Wanted::Things(_) if about.size > 0 => return Err(odd()),
        _ => {}
    }
    let cant = |what: String| t!("{name} can't give this: {what}. It didn't keep the files as they were downloaded, and couldn't get them again. Pogue downloads it once there's internet.", name = who.name, what);
    let along = match agreed {
        Some(a) => a.clone(),
        None => {
            let theirs = about.parts;
            let sifted = meanwhile(&mut ch, || match w {
                Wanted::Game(g) => parts::sift(theirs, &[(g.game.kind.clone(), g.game.console())]),
                Wanted::Things(_) => parts::sift_for(theirs, None),
            })?;
            let not = parts::names(&about.not.into_iter().take(300).collect::<Vec<_>>());
            if !not.is_empty() {
                ctx.warning(cant(not));
            }
            if !sifted.refused.is_empty() {
                ctx.warning(t!("Not taken from {name}, as it isn't what its makers publish: {what}. Pogue downloads it itself.", name = who.name, what = sifted.names_refused()));
            }
            let unchecked = sifted.names_unchecked();
            let take = if unchecked.is_empty() || meanwhile(&mut ch, || takes_unchecked(ctx, hub, who, &unchecked, allowed))? {
                sifted.take
            } else {
                ctx.warning(t!("Left out, as you chose: {what}. Pogue downloads it once there's internet.", what = unchecked));
                sifted.without_unchecked()
            };
            if ctx.cancelled() {
                return Err(Trouble::Wrong(t!("Cancelled").into()));
            }
            agreed.insert(take).clone()
        }
    };
    if matches!(w, Wanted::Things(_)) && along.is_empty() {
        let _ = ch.send_json(&Msg::Cancel { reason: String::new() });
        return Err(Trouble::Wrong(t!("Nothing came from {name}: there is nothing in it that this computer can use now.", name = who.name)));
    }
    ch.send_json(&Msg::Parts { wanted: along.iter().map(|p| p.sha256.clone()).collect() })?;
    let item = super::lobby::short(&about.item);
    let (games, choice) = match w {
        Wanted::Game(g) => (vec![proto::OfferGame { id: item.clone(), kind: g.game.kind.clone(), title: g.title.clone(), size: about.size, ..Default::default() }],
                            Choice { games: vec![(item.clone(), proto::Want::All)], titles: [(item, g.title.clone())].into(), base: paths::games_dir(), parts: along,
                                     launcher: Settings::load().install_launcher, ..Default::default() }),
        Wanted::Things(_) => (Vec::new(), Choice { parts: along, ..Default::default() }),
    };
    let offer = proto::Offer { transfer: transfer.into(), what: "games".into(), games, ..Default::default() };
    let info = IncomingInfo { transfer: transfer.into(), name: who.name.clone(), id: who.id(), trusted: false, offer: offer.clone(), resumed: false };
    let most = receive::accepted_size(&offer, &choice);
    match receive::receive_files(ctx, &mut ch, &info, &choice, most, dir) {
        Ok(manifest) => {
            let missing: Vec<Part> = choice.parts.iter().filter(|p| !dir.join("files").join(parts::DIR).join(&p.sha256).is_file()).cloned().collect();
            let names = parts::names(&missing);
            if !names.is_empty() {
                ctx.warning(cant(names));
            }
            Ok(Received { dir: dir.into(), manifest, choice, from: who.name.clone(), active: None })
        }
        Err(receive::Stop::Cut(e)) => Err(Trouble::Away(e)),
        Err(receive::Stop::Shut(why)) => {
            if why == Shut::Stranger {
                ended_there(hub, &who.key);
            }
            Err(Trouble::Shut(why))
        }
        Err(receive::Stop::Fatal(e)) => {
            let _ = ch.send_json(&Msg::Cancel { reason: e.clone() });
            Err(Trouble::Wrong(e))
        }
        Err(receive::Stop::Cancelled(e)) => Err(Trouble::Wrong(e)),
    }
}

/// For testing: a message as it stands, and what comes back.
#[cfg(debug_assertions)]
pub fn raw(hub: &Hub, peer: &Peer, msg: &str) -> Result<String, String> {
    let mut ch = call(hub, peer).map_err(|e| e.text(&peer.name))?;
    ch.send_json(&serde_json::from_str::<serde_json::Value>(msg).map_err(|e| e.to_string())?)?;
    loop {
        match ch.recv_json::<Msg>(SHELF_LIMIT)? {
            Msg::Wait => continue,
            m => return serde_json::to_string(&m).map_err(|e| e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(id: &str, title: &str, kind: &str) -> Shared {
        Shared { id: id.into(), title: title.into(), size: 5, game: Game { title: "Kites".into(), kind: kind.into(), key: "kites".into(), ..Default::default() } }
    }

    #[test]
    fn a_list_from_the_network_is_cleaned() {
        let id = |n: usize| format!("{n:032x}");
        let odd = "a\u{202e}b\u{0}\n\u{7}".to_string() + &"x".repeat(10_000);
        let bad = vec![shared("../../etc/passwd", "Path", "windows"), shared("", "None", "windows"), shared(&id(1), "Twice", "windows"), shared(&id(1), "Again", "windows"),
                       shared(&id(2), &odd, "windows"), shared(&id(3), "Unknown", "spaceship"), shared(&id(4), "Steam's", "steam"), shared(&id(5), "", "dos"),
                       Shared { size: u64::MAX, ..shared(&id(6), "Huge", "store") }, shared(&id(7), "No console", "console")];
        let s = sound(bad);
        assert_eq!(s.iter().map(|g| g.id.clone()).collect::<Vec<_>>(), [id(1), id(2), id(5), id(6)]);
        assert_eq!(s[0].title, "Twice");
        assert!(s[1].title.chars().count() <= 200 && !s[1].title.chars().any(|c| c.is_control() || c == '\u{202e}'), "{:?}", s[1].title);
        assert_eq!(s[2].title, "Kites");
        assert!(s[3].size <= 1 << 50);
        assert_eq!(sound((0..MOST_GAMES + 500).map(|n| shared(&id(n), "Kites", "windows")).collect()).len(), MOST_GAMES);
    }

    #[test]
    fn things_from_the_network_are_cleaned() {
        let thing = |name: &str| parts::Thing { name: name.into(), size: u64::MAX, can: true, title: "a\n\u{202e}b".into() };
        let s = sound_things(["wine-pogue", "../../x", "/etc/passwd", "wine-pogue", "psp/runtime"].map(thing).to_vec());
        assert_eq!(s.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["wine-pogue", "psp/runtime"]);
        assert!(s.iter().all(|t| t.size <= 1 << 40 && !t.title.chars().any(|c| c.is_control() || c == '\u{202e}')));
        assert!(sound_things((0..5000).map(|n| thing(&format!("psp/{n}"))).collect()).len() <= 1000);
    }

    #[test]
    fn the_list_of_computers_is_kept_and_private() {
        let dir = std::env::temp_dir().join(format!("pogue-connected-{}", std::process::id()));
        let file = dir.join("connected.json");
        let one = |n: usize| Connected { key: format!("{n:064x}"), name: format!("PC {n}"), since: 1, unchecked: false };
        assert_eq!(read(&file), Ok(vec![]));
        for n in 0..MOST_CONNECTED {
            change(&file, &one(n).key, Some(one(n))).unwrap();
        }
        assert!(change(&file, &one(99).key, Some(one(99))).is_err(), "too many");
        change(&file, &one(3).key, Some(Connected { name: "Other".into(), ..one(3) })).unwrap();
        change(&file, &one(0).key, None).unwrap();
        // an answer holds for the one computer, and connects nobody again
        adjust(&file, &one(4).key, |c| c.unchecked = true).unwrap();
        adjust(&file, &one(0).key, |c| c.unchecked = true).unwrap();
        assert_eq!(read(&file).unwrap().iter().filter(|c| c.unchecked).map(|c| c.key.clone()).collect::<Vec<_>>(), [one(4).key]);
        let all = read(&file).unwrap();
        assert_eq!((all.len(), all[2].name.as_str()), (MOST_CONNECTED - 1, "Other"));
        let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions());
        assert_eq!(mode & 0o777, 0o600);
        // what can't be read isn't taken for nobody, nor written over
        std::fs::write(&file, "{ broken").unwrap();
        assert!(read(&file).is_err());
        let _ = change(&file, &one(5).key, Some(one(5)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ended_at_once_and_what_goes_is_stopped() {
        let f = Family::default();
        let key = "ab".repeat(32);
        let id = Connected { key: key.clone(), ..Default::default() }.id();
        let (mine, other) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        for (id, stop) in [(id.clone(), &mine), ("another".to_string(), &other)] {
            f.lock().giving.push(Giving { id, name: "Ana".into(), title: "Kites".into(), begun: true, progress: 0.0, stop: stop.clone() });
        }
        f.stop_giving("another");
        assert!(!mine.load(Ordering::SeqCst) && other.load(Ordering::SeqCst) && f.lock().stopped.contains_key("another"));
        // (as `end` does before it touches the file)
        f.lock().ended.insert(key.clone());
        assert_eq!(f.find(&key), Ok(None));
    }

    #[test]
    fn only_so_many_lines_each() {
        let f = Family::default();
        let a = Line::new(&f, "ana");
        let b = Line::new(&f, "ana");
        assert!(a.is_some() && b.is_some() && Line::new(&f, "ana").is_none() && Line::new(&f, "ben").is_some());
        drop(a);
        assert!(Line::new(&f, "ana").is_some());
        drop(b);
        assert!(f.lock().lines.is_empty());
    }

    #[test]
    fn ids_say_nothing_and_stay() {
        let g = crate::wingames::WinGame { id: "kites".into(), title: "Kites".into(), ..Default::default() };
        let a = crate::others::to_app(&crate::others::from_wingame(&g));
        assert_eq!(id_of(&a), id_of(&a));
        assert!(super::super::lobby::is_id(&id_of(&a)) && !id_of(&a).contains("kites"));
        assert!(!is_shared(&a, &[a.id()]), "hidden");
    }
}
