//! Playing together ("Playing nearby"): who plays on the network and what, a lobby for a game, and invites that can carry
//! the game's files.
//!
//! Only a player who turned it on is shown, and only their gamertag, picture and the game they play. A lobby lives in the
//! Pogue that opened it: its guests ask how things are there, about twice a second, and say how they are themselves
//! (whether they are ready, have the game, and how far away they are). Pogue starts the game for everyone; the match itself
//! is made in the game's own menu.
//!
//! An invite has a key made for the one it is for: the game's files go to that computer (its identity, wire.rs) with that
//! key only, as long as the invite is open, and anybody else is told the same whether there is such a game or not. What
//! goes is bundle::plan_to_give's: never saves, a console's system software, or keys. Everything from the network is
//! cleaned and bounded before it is kept or shown.
use super::identity::{self, hex, Identity};
use super::proto::{self, Msg};
use super::wire::Channel;
use super::{clean_name, clean_title, now, Peer};
use crate::arcade::log::{self, What};
use crate::apps::App;
use crate::consoles::Console;
use crate::jobs::{Ctx, Event as Said, UiEvent};
use crate::others::Source;
use super::parts::{self, Sifted};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const MOST_GUESTS: usize = 15;
const MOST_INVITED: usize = 32;
/// Invites waiting for an answer here.
const MOST_WAITING: usize = 10;
/// Invites taken from one player, and from one address, in a minute.
const MOST_A_MINUTE: usize = 10;
/// An invite nobody used for this long is over (seconds).
const INVITE_LIFE: u64 = 3600;
/// A guest not heard of for this long is away, and then gone.
const AWAY: Duration = Duration::from_secs(6);
const GONE: Duration = Duration::from_secs(60);
/// How long a guest tries to come back to a lobby, and a download to go on.
const BACK_WITHIN: Duration = Duration::from_secs(40);
const DOWNLOAD_BACK_WITHIN: Duration = Duration::from_secs(300);
const PICTURE_SIDE: u32 = 96;
const PICTURE_BYTES: usize = 40 << 10;

/// A game, so that another computer knows its own copy.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Game {
    /// store, windows, win3x, dos, console, or a launcher's name.
    pub kind: String,
    pub console: Option<String>,
    /// What it is known by: a Store app's package, a console game's name there, a launcher's id.
    pub key: String,
    pub title: String,
    pub edition: Option<u32>,
    pub exe: Option<String>,
    pub exe_sha256: Option<String>,
    /// The version of what it runs on.
    pub runner: String,
}

/// What others see of a player.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Card {
    pub name: String,
    /// A small PNG, in hex, when it was asked for.
    pub picture: Option<String>,
    pub playing: Option<String>,
    /// Their open lobby, and its game.
    pub room: Option<(String, Game)>,
    /// Nobody is there: a computer in arcade mode that is locked.
    pub away: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct InviteSay {
    pub room: String,
    pub key: String,
    pub name: String,
    pub game: Game,
    /// The bytes of the game's files, when they can be had, and what the game is called among them.
    pub size: u64,
    pub item: String,
    pub icon: String,
    /// What the game runs on, as it can be sent along.
    pub parts: Vec<proto::Part>,
    /// And the other runners among that, which an older Pogue would take for something else.
    pub runners: Vec<proto::Part>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SeatSay {
    pub room: String,
    pub name: String,
    pub picture: Option<String>,
    /// How many play at this computer.
    pub players: u8,
    pub ready: bool,
    /// The game is in the library, and the version of what it runs on.
    pub here: bool,
    pub runner: String,
    /// How long the last answer took (thousandths of a second).
    pub delay: u32,
    /// Guests this computer doesn't find on the network (their ids).
    pub unseen: Vec<String>,
    pub leave: bool,
    /// The others' pictures are wanted too.
    pub pictures: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct RoomSay {
    /// Not: it is closed, or this guest isn't wanted.
    pub open: bool,
    pub game: Game,
    pub seats: Vec<SeatSeen>,
    /// How often it was started.
    pub started: u32,
}

/// Somebody in a lobby, as everybody there sees them. The first is the host.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SeatSeen {
    pub id: String,
    pub name: String,
    pub picture: Option<String>,
    pub players: u8,
    pub ready: bool,
    pub here: bool,
    pub runner: String,
    pub delay: u32,
    pub away: bool,
    pub unseen: Vec<String>,
}

/// A picture that was looked at: small enough, and one.
#[derive(Clone)]
pub struct Picture {
    hexed: String,
    pub rgba: Arc<Vec<u8>>,
    pub size: [usize; 2],
}

fn picture(hexed: &str) -> Option<Picture> {
    if hexed.len() > 2 * PICTURE_BYTES {
        return None;
    }
    let (rgba, w, h) = super::receive::icon(hexed)?;
    (w <= PICTURE_SIDE && h <= PICTURE_SIDE).then(|| Picture { hexed: hexed.to_string(), rgba: Arc::new(rgba), size: [w as usize, h as usize] })
}

pub(super) fn is_id(s: &str) -> bool {
    s.len() == 32 && s.chars().all(|c| c.is_ascii_digit() || matches!(c, 'a'..='f'))
}

fn new_id() -> String {
    hex(&identity::random::<16>())
}

pub(super) fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

impl Game {
    /// As the network gave it: names that can be shown, nothing long.
    pub(super) fn cleaned(mut self) -> Option<Game> {
        self.title = clean_title(&self.title);
        self.kind = short(&self.kind);
        self.key = short(&self.key);
        self.runner = clean_name(&self.runner);
        self.console = self.console.map(|c| short(&c));
        self.exe = self.exe.map(|e| clean_title(&e));
        self.exe_sha256 = self.exe_sha256.map(|e| short(&e));
        (!self.title.is_empty() && !self.kind.is_empty()).then_some(self)
    }

    pub fn of(a: &App) -> Option<Game> {
        if crate::playable::why(a).is_some() {
            return None;
        }
        let title = a.title().to_string();
        let norm = crate::saves::norm(&title);
        let wine = || crate::runtime::Runtime::current(&crate::settings::Settings::load()).wine_version().unwrap_or_default();
        if a.is_uwp() {
            return Some(Game { kind: "store".into(), key: a.name.clone(), title, runner: wine(), ..Default::default() });
        }
        let g = a.other.as_ref()?;
        if g.source == Source::Windows {
            let w = crate::wingames::load(g.native_id())?;
            let kind = match w.kind() {
                crate::wingames::GameKind::Dos => "dos",
                crate::wingames::GameKind::Win3x => "win3x",
                crate::wingames::GameKind::Windows => "windows",
                crate::wingames::GameKind::Os(_) => return None,
            };
            return Some(Game { kind: kind.into(), key: norm, title, exe: w.exe.file_name().map(|n| n.to_string_lossy().to_string()),
                               exe_sha256: w.exe_hash.map(|h| h.sha256), runner: wine(), ..Default::default() });
        }
        if let Some(c) = Console::of(g.source) {
            let k = c.known(g.native_id())?;
            return Some(Game { kind: "console".into(), console: Some(g.source.key().into()), key: c.base(&k), title, edition: k.version,
                               runner: c.version().unwrap_or_default(), ..Default::default() });
        }
        let key = if matches!(g.source, Source::Steam | Source::Android) { g.native_id().to_string() } else { norm };
        Some(Game { kind: g.source.key().into(), key, title, ..Default::default() })
    }

    /// Whether they are the same game.
    pub fn is(&self, o: &Game) -> bool {
        if self.kind != o.kind || self.console != o.console {
            return false;
        }
        match self.kind.as_str() {
            "windows" | "win3x" | "dos" => {
                let hash = matches!((&self.exe_sha256, &o.exe_sha256), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b));
                let exe = matches!((&self.exe, &o.exe), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b));
                hash || exe && crate::saves::norm(&self.title) == crate::saves::norm(&o.title)
            }
            _ => !self.key.is_empty() && self.key == o.key && self.edition == o.edition,
        }
    }

    /// Two are the same game (`is`) when they have one of these in common.
    fn marks(&self) -> Vec<String> {
        let of = format!("{}\n{}\n", self.kind, self.console.as_deref().unwrap_or_default());
        if matches!(self.kind.as_str(), "windows" | "win3x" | "dos") {
            let hash = self.exe_sha256.as_ref().map(|h| format!("{of}#{}", h.to_ascii_lowercase()));
            let exe = self.exe.as_ref().map(|e| format!("{of}{}\n{}", e.to_ascii_lowercase(), crate::saves::norm(&self.title)));
            return hash.into_iter().chain(exe).collect();
        }
        if self.key.is_empty() { Vec::new() } else { vec![format!("{of}{}\n{:?}", self.key, self.edition)] }
    }

    pub fn console(&self) -> Option<Console> {
        Source::from_key(self.console.as_deref()?).and_then(Console::of)
    }
}

/// The name others see of the player here.
pub fn player_name(s: &crate::settings::Settings) -> String {
    let name = crate::arcade::shown_name().unwrap_or_else(|| s.player_name());
    let name = clean_name(&if name.is_empty() { crate::util::default_gamertag() } else { name });
    if name.is_empty() { "Player".into() } else { name }
}

/// The picture others see, in hex; made again when it changes.
fn my_picture(s: &crate::settings::Settings) -> Option<String> {
    type Made = (std::path::PathBuf, Option<std::time::SystemTime>, Option<String>);
    static MADE: Mutex<Option<Made>> = Mutex::new(None);
    let file = s.gamerpic_file()?;
    let time = file.metadata().and_then(|m| m.modified()).ok();
    let mut made = MADE.lock().unwrap();
    if let Some((_, _, p)) = made.as_ref().filter(|(f, t, _)| *f == file && *t == time) {
        return p.clone();
    }
    let img = image::open(&file).ok()?.thumbnail(PICTURE_SIDE, PICTURE_SIDE).to_rgba8();
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    let p = (png.len() <= PICTURE_BYTES).then(|| hex(&png));
    *made = Some((file, time, p.clone()));
    p
}

/// Every game here, as the library has it.
pub fn library() -> Vec<App> {
    let settings = crate::settings::Settings::load();
    let mut all = crate::apps::load(&crate::runtime::Runtime::current(&settings)).unwrap_or_default();
    all.extend(crate::others::scan(&settings.sources_on).iter().map(crate::others::to_app));
    all
}

fn app(id: &str) -> Option<App> {
    match crate::others::source_of(id) {
        Some(_) => crate::others::find(id).map(|g| crate::others::to_app(&g)),
        None => library().into_iter().find(|a| a.id() == id),
    }
}

/// The game being played here.
fn playing() -> Option<String> {
    static LAST: Mutex<Option<(String, Option<String>)>> = Mutex::new(None);
    let key = crate::play::all_running().into_iter().next()?;
    let mut last = LAST.lock().unwrap();
    if last.as_ref().is_none_or(|(k, _)| *k != key) {
        let renamed = crate::settings::State::load().renamed;
        let title = library().iter().find(|a| a.play_key() == key).map(|a| renamed.get(&a.name).cloned().unwrap_or_else(|| a.title().to_string()));
        *last = Some((key, title));
    }
    last.as_ref()?.1.clone()
}

// ---------------------------------------------------------------------------------------------------------------- state

/// Somebody seen on the network.
#[derive(Clone)]
pub struct Seen {
    pub card: Card,
    pub picture: Option<Picture>,
    pub delay: u32,
    asked: Instant,
    answered: Option<Instant>,
    pictured: Option<Instant>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Answer {
    Sending,
    Waiting,
    Joined,
    Declined,
    /// It couldn't be sent, or was taken back.
    Failed(String),
    Over,
}

/// Somebody invited to the lobby here.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Invited {
    pub id: String,
    pub name: String,
    key: String,
    pub answer: Answer,
    used: u64,
    /// How far they are with the game's files.
    #[serde(skip)]
    pub download: Option<f32>,
    /// What is being sent, in words.
    #[serde(skip)]
    pub doing: String,
    #[serde(skip)]
    stop: Arc<AtomicBool>,
}

#[derive(Clone)]
struct Guest {
    id: String,
    say: SeatSay,
    picture: Option<Picture>,
    heard: Instant,
}

/// Whether the game's files can go with an invite.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Files {
    Looking,
    /// Their bytes, and what the game is called among them.
    Yes(u64, String),
    No(String),
}

/// The lobby opened here.
#[derive(Serialize, Deserialize, Clone)]
pub struct Host {
    pub room: String,
    pub game: Game,
    /// Its id in the library.
    pub app: String,
    pub players: u8,
    pub invited: Vec<Invited>,
    pub files: Files,
    /// What it runs on, as it can go along.
    #[serde(skip)]
    needed: Arc<Vec<parts::Have>>,
    started: u32,
    #[serde(skip)]
    guests: Vec<Guest>,
    /// Those sent away.
    unwanted: Vec<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Standing {
    Joining,
    In,
    /// Closed, or not reached any more: why.
    Out(String),
}

/// The lobby joined.
#[derive(Clone)]
pub struct Visit {
    pub host: Peer,
    pub room: String,
    pub game: Game,
    pub ready: bool,
    pub players: u8,
    pub seats: Vec<SeatSeen>,
    pub standing: Standing,
    started: Option<u32>,
    stop: Arc<AtomicBool>,
}

/// An invite that came.
#[derive(Serialize, Deserialize, Clone)]
pub struct Invitation {
    pub id: String,
    pub name: String,
    pub room: String,
    key: String,
    pub game: Game,
    pub size: u64,
    item: String,
    icon: String,
    /// What it runs on that is missing here and comes along. None: still being looked at.
    pub parts: Option<Sifted>,
    pub at: u64,
    /// The player was told.
    pub told: bool,
}

pub enum Happened {
    Invited(Box<Invitation>),
    /// The host starts the game for everyone: this game of the library.
    Start(String),
    /// The lobby joined is over: why.
    Out(String),
}

#[derive(Default)]
struct State {
    seen: HashMap<String, Seen>,
    host: Option<Host>,
    visit: Option<Visit>,
    invites: Vec<Invitation>,
    happened: Vec<Happened>,
    /// The library's games, by id, and how often they were told.
    mine: Vec<(String, Game)>,
    told: u64,
    pictures: HashMap<String, Picture>,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// What Pogue knows about playing together, for as long as it runs.
#[derive(Default)]
pub struct Hub {
    /// The computers connected with this one, and what goes between them (family.rs).
    pub family: super::family::Family,
    state: Mutex<State>,
    net: Mutex<Option<(Identity, Arc<Mutex<Vec<Peer>>>, Wake)>>,
}

/// What goes from the window to the process that stays when it is closed, and back.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct HandOver {
    host: Option<Host>,
    invites: Vec<Invitation>,
}

fn hand_over_file() -> std::path::PathBuf {
    crate::paths::runtime_socket().with_file_name(format!("{}-lobby.json", crate::paths::ID))
}

impl Hub {
    /// With what the Pogue before this one left for it.
    pub fn new() -> Arc<Hub> {
        let hub = Hub::default();
        let file = hand_over_file();
        if let Ok(d) = std::fs::read(&file) {
            let _ = std::fs::remove_file(&file);
            let h: HandOver = serde_json::from_slice(&d).unwrap_or_default();
            let mut s = hub.lock();
            s.host = h.host;
            s.invites = h.invites;
        }
        Arc::new(hub)
    }

    /// For the Pogue after this one.
    pub fn hand_over(&self) {
        let s = self.lock();
        if s.host.is_none() && s.invites.is_empty() {
            return;
        }
        let h = HandOver { host: s.host.clone(), invites: s.invites.clone() };
        let file = hand_over_file();
        if let Ok(d) = serde_json::to_vec(&h) {
            use std::os::unix::fs::OpenOptionsExt;
            let _ = std::fs::remove_file(&file);
            let _ = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).and_then(|mut f| std::io::Write::write_all(&mut f, &d));
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn connected(&self, id: Identity, peers: Arc<Mutex<Vec<Peer>>>, wake: Wake) {
        *self.net.lock().unwrap() = Some((id, peers, wake));
    }

    pub(super) fn net(&self) -> Option<(Identity, Arc<Mutex<Vec<Peer>>>, Wake)> {
        self.net.lock().unwrap().clone()
    }

    pub(super) fn wake(&self) {
        if let Some((_, _, wake)) = self.net() {
            wake();
        }
    }

    pub(super) fn peer(&self, id: &str) -> Option<Peer> {
        self.net()?.1.lock().unwrap().iter().find(|p| p.id == id).cloned()
    }

    pub fn happened(&self) -> Vec<Happened> {
        std::mem::take(&mut self.lock().happened)
    }

    /// The library's games, to know which of the others' are here.
    pub fn set_library(&self, apps: &[App]) {
        let mine = apps.iter().filter_map(|a| Some((a.id(), Game::of(a)?))).collect();
        let mut s = self.lock();
        s.mine = mine;
        s.told += 1;
        drop(s);
        self.wake();
    }

    /// The same game in the library here: its id and how it is here.
    pub fn mine(&self, g: &Game) -> Option<(String, Game)> {
        self.lock().mine.iter().find(|(_, m)| m.is(g)).cloned()
    }

    /// Which of these are in the library here, by their places in the list. The answer is another once `told_library` is.
    pub fn are_here<'a>(&self, games: impl Iterator<Item = &'a Game>) -> std::collections::HashSet<usize> {
        let s = self.lock();
        let mut known = std::collections::HashSet::new();
        s.mine.iter().for_each(|(_, m)| known.extend(m.marks()));
        games.enumerate().filter(|(_, g)| g.marks().iter().any(|m| known.contains(m))).map(|(n, _)| n).collect()
    }

    pub fn told_library(&self) -> u64 {
        self.lock().told
    }

    // ------------------------------------------------------------------------------------------------------- who is there

    /// Everybody who shows they are there, by name; those not asked for a while are asked again (`ask`).
    pub fn around(self: &Arc<Self>, ask: bool) -> Vec<(Peer, Seen)> {
        let Some((_, peers, _)) = self.net() else { return Vec::new() };
        let there: Vec<Peer> = peers.lock().unwrap().iter().filter(|p| p.player && p.arcade == crate::arcade::is_on()).cloned().collect();
        let mut out = Vec::new();
        let mut s = self.lock();
        s.seen.retain(|id, _| there.iter().any(|p| p.id == *id));
        for p in there {
            let old = s.seen.get(&p.id).cloned();
            if ask && old.as_ref().is_none_or(|o| o.asked.elapsed() > Duration::from_secs(5)) {
                let e = s.seen.entry(p.id.clone()).or_insert_with(|| Seen { card: Card::default(), picture: None, delay: 0, asked: Instant::now(), answered: None, pictured: None });
                e.asked = Instant::now();
                let picture = e.pictured.is_none_or(|t| t.elapsed() > Duration::from_secs(300));
                let (hub, peer) = (self.clone(), p.clone());
                std::thread::spawn(move || hub.ask_who(peer, picture));
            }
            if let Some(o) = old.filter(|o| !o.card.away && o.answered.is_some_and(|t| t.elapsed() < Duration::from_secs(60))) {
                out.push((p, o));
            }
        }
        out.sort_by_key(|(p, s)| (s.card.name.to_lowercase(), p.id.clone()));
        out
    }

    fn call(&self, peer: &Peer) -> Result<Channel, String> {
        let (id, _, _) = self.net().ok_or("no network")?;
        call_as(&id, peer, &super::shown_name(&crate::settings::Settings::load()))
    }

    fn ask_who(&self, peer: Peer, pic: bool) {
        let said = self.call(&peer).and_then(|mut ch| {
            let start = Instant::now();
            ch.send_json(&Msg::Who { picture: pic })?;
            match ch.recv_json::<Msg>(proto::OFFER_LIMIT)? {
                Msg::Card(c) => Ok((c, start.elapsed())),
                _ => Err("a card expected".into()),
            }
        });
        let (card, delay) = match said {
            Ok(s) => s,
            Err(e) => return eprintln!("pogue: network: {}: {e}", peer.name),
        };
        let shown = card.picture.as_deref().and_then(picture);
        let mut s = self.lock();
        if let Some(e) = s.seen.get_mut(&peer.id) {
            e.answered = Some(Instant::now());
            e.delay = delay.as_millis().min(60_000) as u32;
            if pic {
                e.pictured = Some(Instant::now());
                e.picture = shown;
            }
            let name = clean_name(&card.name);
            e.card = Card { name: if name.is_empty() { identity::short(&peer.id) } else { name }, picture: None,
                            playing: card.playing.map(|p| clean_title(&p)).filter(|p| !p.is_empty()),
                            room: card.room.and_then(|(id, g)| Some((is_id(&id).then_some(id)?, g.cleaned()?))), away: card.away };
        }
        drop(s);
        self.wake();
    }

    fn my_card(&self, picture: bool) -> Card {
        if !somebody_here() {
            return Card { away: true, ..Default::default() };
        }
        let settings = crate::settings::Settings::load();
        let room = self.lock().host.as_ref().map(|h| (h.room.clone(), h.game.clone()));
        Card { name: player_name(&settings), picture: picture.then(|| my_picture(&settings)).flatten(), playing: playing(), room, away: false }
    }

    // -------------------------------------------------------------------------------------------------------- hosting

    pub fn hosting(&self) -> Option<Host> {
        self.lock().host.clone()
    }

    /// Open a lobby for a game of the library (the one there was is closed).
    pub fn open(self: &Arc<Self>, a: &App) -> Result<(), String> {
        let game = Game::of(a).ok_or_else(|| t!("{title} can't be played together with others", title = a.title()).to_string())?;
        if let Some(why) = crate::netlimit::not_nearby(a) {
            return Err(why);
        }
        self.leave();
        self.close();
        let room = new_id();
        // (visitors copy no games: their owner does)
        let arcade = crate::arcade::is_on();
        let files = if arcade { Files::No(String::new()) } else { Files::Looking };
        log::tell(What::LobbyOpened { game: game.title.clone() });
        self.lock().host = Some(Host { room: room.clone(), game, app: a.id(), players: 1, invited: Vec::new(), files, needed: Arc::default(), started: 0,
                                       guests: Vec::new(), unwanted: Vec::new() });
        if arcade {
            return Ok(());
        }
        let (hub, a) = (self.clone(), a.clone());
        std::thread::spawn(move || {
            let (files, needed) = match plan(&a) {
                Ok(p) => (Files::Yes(p.manifest.games[0].size, p.manifest.games[0].id.clone()), parts::needed(std::slice::from_ref(&a))),
                Err(e) => (Files::No(e), Vec::new()),
            };
            if let Some(h) = hub.lock().host.as_mut().filter(|h| h.room == room) {
                h.files = files;
                h.needed = Arc::new(needed);
            }
            hub.wake();
        });
        Ok(())
    }

    pub fn close(&self) {
        let host = self.lock().host.take();
        if let Some(h) = host {
            let mut to = Vec::new();
            for i in h.invited {
                i.stop.store(true, Ordering::SeqCst);
                if i.answer == Answer::Waiting {
                    self.take_back(&i.id, &h.room, &i.key);
                    to.push(i.name);
                }
            }
            if !to.is_empty() {
                log::tell(What::Withdrawn { to, game: h.game.title.clone() });
            }
            log::tell(What::LobbyClosed { game: h.game.title });
        }
    }

    /// Pogue ends: the lobby is closed, and those invited are told.
    pub fn end(&self) {
        let waited = self.lock().host.as_ref().is_some_and(|h| h.invited.iter().any(|i| i.answer == Answer::Waiting));
        self.close();
        if waited {
            std::thread::sleep(Duration::from_millis(700));
        }
    }

    /// Tell somebody that their invite isn't open any more. When they can't be reached it runs out by itself.
    fn take_back(&self, id: &str, room: &str, key: &str) {
        let (Some(peer), Some((me, _, _))) = (self.peer(id), self.net()) else { return };
        let no = Msg::No { room: room.into(), key: key.into() };
        let name = super::shown_name(&crate::settings::Settings::load());
        std::thread::spawn(move || {
            let said = call_as(&me, &peer, &name).and_then(|mut ch| {
                ch.send_json(&no)?;
                ch.recv_json::<Msg>(proto::SMALL_LIMIT)
            });
            if let Err(e) = said {
                eprintln!("pogue: network: {}: {e}", peer.name);
            }
        });
    }

    pub fn set_players(&self, n: u8) {
        let mut s = self.lock();
        if let Some(h) = s.host.as_mut() {
            h.players = n;
        }
        if let Some(v) = s.visit.as_mut() {
            v.players = n;
        }
    }

    /// Everybody in the lobby here, the host first.
    pub fn seats(&self) -> Vec<SeatSeen> {
        // (the settings are read only where there is a lobby, and not while it is locked)
        if self.lock().host.is_none() {
            return Vec::new();
        }
        let settings = crate::settings::Settings::load();
        let me = self.net().map(|n| n.0.fingerprint()).unwrap_or_default();
        let mut s = self.lock();
        let Some(h) = s.host.as_mut() else { return Vec::new() };
        h.seats(&me, &settings, false)
    }

    /// Invite somebody to the lobby here, in the background.
    pub fn invite(self: &Arc<Self>, id: &str) {
        let Some(peer) = self.peer(id) else { return };
        let key = new_id();
        let room = {
            let mut s = self.lock();
            let name = s.seen.get(id).map(|s| s.card.name.clone()).unwrap_or_else(|| peer.name.clone());
            let Some(h) = s.host.as_mut() else { return };
            h.unwanted.retain(|u| u != id);
            if let Some(old) = h.invited.iter().position(|i| i.id == id) {
                h.invited.remove(old).stop.store(true, Ordering::SeqCst);
            }
            if h.invited.len() >= MOST_INVITED {
                return;
            }
            h.invited.push(Invited { id: id.into(), name, key: key.clone(), answer: Answer::Sending, used: now(), download: None, doing: String::new(), stop: Default::default() });
            h.room.clone()
        };
        let hub = self.clone();
        std::thread::spawn(move || {
            let r = hub.send_invite(&peer, &room, &key);
            // (taken back while it was on its way)
            let open = hub.lock().host.as_ref().is_some_and(|h| h.room == room && h.invited.iter().any(|i| i.key == key && i.answer != Answer::Over));
            if r.is_ok() && !open {
                hub.take_back(&peer.id, &room, &key);
            }
            let mut told = None;
            hub.change(&room, &key, |i| {
                told = (r.is_ok() && i.answer != Answer::Over).then(|| i.name.clone());
                if i.answer == Answer::Sending {
                    i.answer = r.map_or_else(Answer::Failed, |_| Answer::Waiting);
                }
            });
            if let (Some(name), Some(h)) = (told, hub.hosting().filter(|h| h.room == room)) {
                log::tell(What::Invited { to: vec![name], game: h.game.title });
            }
            hub.wake();
        });
    }

    fn send_invite(&self, peer: &Peer, room: &str, key: &str) -> Result<(), String> {
        let gone = || t!("the lobby is closed").to_string();
        // (its size says whether they have the room for it)
        let since = Instant::now();
        let (game, files, id, needed) = loop {
            let h = self.hosting().filter(|h| h.room == room).ok_or_else(gone)?;
            if h.files != Files::Looking || since.elapsed() > Duration::from_secs(120) {
                break (h.game, h.files, h.app, h.needed);
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let parts = if matches!(files, Files::Yes(..)) { needed.iter().map(|h| h.part.clone()).collect() } else { Vec::new() };
        let (runners, parts) = parts.into_iter().partition(parts::is_a_runner);
        let (size, item) = match files {
            Files::Yes(size, item) => (size.max(1), item),
            _ => (0, String::new()),
        };
        let icon = app(&id).and_then(|a| super::send::icon_of(&a)).map(|p| super::send::small_icon(&p)).unwrap_or_default();
        let name = player_name(&crate::settings::Settings::load());
        let mut ch = self.call(peer)?;
        ch.send_json(&Msg::Invite(InviteSay { room: room.into(), key: key.into(), name, game, size, item, icon, parts, runners }))?;
        match ch.recv_json::<Msg>(proto::SMALL_LIMIT)? {
            Msg::Got => Ok(()),
            _ => Err(t!("{name} can't be invited now", name = self.lock().seen.get(&peer.id).map(|s| s.card.name.clone()).unwrap_or_else(|| peer.name.clone()))),
        }
    }

    fn change(&self, room: &str, key: &str, f: impl FnOnce(&mut Invited)) {
        if let Some(i) = self.lock().host.as_mut().filter(|h| h.room == room).and_then(|h| h.invited.iter_mut().find(|i| i.key == key)) {
            f(i);
        }
    }

    /// Take an invite back: a download under way ends.
    pub fn uninvite(&self, id: &str) {
        let waited = {
            let mut s = self.lock();
            let Some(h) = s.host.as_mut() else { return };
            let Some(i) = h.invited.iter_mut().find(|i| i.id == id) else { return };
            i.stop.store(true, Ordering::SeqCst);
            i.download = None;
            let before = std::mem::replace(&mut i.answer, Answer::Over);
            (before == Answer::Waiting).then(|| (h.room.clone(), i.key.clone(), i.name.clone(), h.game.title.clone()))
        };
        if let Some((room, key, name, game)) = waited {
            log::tell(What::Withdrawn { to: vec![name], game });
            self.take_back(id, &room, &key);
        }
    }

    /// Send a guest away.
    pub fn send_away(&self, id: &str) {
        self.uninvite(id);
        let who = self.lock().host.as_mut().and_then(|h| {
            h.unwanted.push(id.to_string());
            let at = h.guests.iter().position(|g| g.id == id)?;
            Some((h.guests.remove(at).say.name, h.game.title.clone()))
        });
        if let Some((who, game)) = who {
            log::tell(What::Removed { who, game });
        }
    }

    /// Start the game for everyone. Its id in the library here.
    pub fn start(&self) -> Option<String> {
        let mut s = self.lock();
        let h = s.host.as_mut()?;
        h.started += 1;
        Some(h.app.clone())
    }

    /// Whether anybody here is downloading, or in a lobby: Pogue isn't restarted then.
    pub fn busy(&self) -> bool {
        if !self.family.giving().is_empty() {
            return true;
        }
        let s = self.lock();
        s.visit.as_ref().is_some_and(|v| !matches!(v.standing, Standing::Out(_)))
            || s.host.as_ref().is_some_and(|h| !h.guests.is_empty() || h.invited.iter().any(|i| i.download.is_some_and(|d| d < 1.0)))
    }

    // -------------------------------------------------------------------------------------------------------- answering

    /// A guest said how things are with them: how they are in the lobby.
    fn sit(&self, id: &str, say: SeatSay) -> RoomSay {
        let settings = crate::settings::Settings::load();
        let me = self.net().map(|n| n.0.fingerprint()).unwrap_or_default();
        let mut s = self.lock();
        let Some(h) = s.host.as_mut().filter(|h| h.room == say.room && !h.unwanted.iter().any(|u| u == id)) else { return RoomSay::default() };
        if say.leave {
            h.guests.retain(|g| g.id != id);
            drop(s);
            self.wake();
            return RoomSay::default();
        }
        let pictures = say.pictures;
        let clean = SeatSay { name: clean_name(&say.name), players: say.players.clamp(1, 8), runner: clean_name(&say.runner), delay: say.delay.min(60_000),
                              unseen: say.unseen.iter().filter(|u| is_id(u)).take(MOST_GUESTS).cloned().collect(), picture: None, ..say.clone() };
        let full = h.guests.len() >= MOST_GUESTS;
        let changed = match h.guests.iter_mut().find(|g| g.id == id) {
            Some(g) => {
                let same = (&g.say.name, g.say.ready, g.say.here, g.say.players) == (&clean.name, clean.ready, clean.here, clean.players);
                g.heard = Instant::now();
                g.say = clean;
                if let Some(p) = say.picture.as_deref() {
                    g.picture = picture(p);
                }
                !same
            }
            None if !full => {
                h.guests.push(Guest { id: id.into(), say: clean, picture: say.picture.as_deref().and_then(picture), heard: Instant::now() });
                true
            }
            None => return RoomSay::default(),
        };
        if let Some(i) = h.invited.iter_mut().find(|i| i.id == id && i.answer != Answer::Over) {
            i.answer = Answer::Joined;
            i.used = now();
        }
        let room = RoomSay { open: true, game: h.game.clone(), seats: h.seats(&me, &settings, pictures), started: h.started };
        drop(s);
        if changed {
            self.wake();
        }
        room
    }

    /// An invite came: kept, and the player told.
    fn invited(self: &Arc<Self>, id: &str, i: InviteSay) {
        let name = clean_name(&i.name);
        let Some(game) = i.game.cleaned().filter(|_| is_id(&i.room) && is_id(&i.key)) else { return };
        let icon = if super::receive::icon(&i.icon).is_some() { i.icon } else { String::new() };
        let new = Invitation { id: id.into(), name: if name.is_empty() { identity::short(id) } else { name }, room: i.room, key: i.key, game, size: i.size,
                               item: short(&i.item), icon, parts: None, at: now(), told: false };
        let (look, offered) = ((new.id.clone(), new.room.clone(), new.key.clone()), i.parts.into_iter().chain(i.runners.into_iter().filter(parts::is_a_runner)).collect());
        self.expire(|o| o.id == id);
        let mut s = self.lock();
        if s.invites.len() >= MOST_WAITING {
            return;
        }
        s.invites.push(new.clone());
        let game = new.game.clone();
        let here = s.mine.iter().any(|(_, m)| m.is(&game));
        s.happened.push(Happened::Invited(Box::new(new)));
        drop(s);
        self.wake();
        // (the lists it is compared with may have to be got first)
        let hub = self.clone();
        std::thread::spawn(move || {
            let sifted = if here || i.size == 0 || crate::arcade::is_on() { Sifted::default() } else { parts::sift(offered, &[(game.kind.clone(), game.console())]) };
            if let Some(i) = hub.lock().invites.iter_mut().find(|i| (&i.id, &i.room, &i.key) == (&look.0, &look.1, &look.2)) {
                i.parts = Some(sifted);
            }
            hub.wake();
        });
    }

    /// The game's files for somebody invited, on a connection they opened.
    fn give(self: &Arc<Self>, mut ch: Channel, id: &str, room: &str, key: &str, wanted: &[String]) -> Result<(), String> {
        let stop = Arc::new(AtomicBool::new(false));
        let found = {
            let mut s = self.lock();
            s.host.as_mut().filter(|h| h.room == room && matches!(h.files, Files::Yes(..))).and_then(|h| {
                let app = (h.app.clone(), h.needed.clone());
                let i = h.invited.iter_mut().find(|i| i.key == key && i.id == id && !matches!(i.answer, Answer::Over | Answer::Declined)
                                                      && now().saturating_sub(i.used) < INVITE_LIFE)?;
                // (a connection from before that wasn't seen to end)
                std::mem::replace(&mut i.stop, stop.clone()).store(true, Ordering::SeqCst);
                i.used = now();
                i.download = Some(i.download.filter(|d| *d < 1.0).unwrap_or(0.0));
                Some(app)
            })
        };
        // (the same to everybody else, whatever it is that isn't right)
        let refuse = |ch: &mut Channel| ch.send_json(&Msg::Cancel { reason: t!("this invite isn't open any more").into() });
        let Some((mut plan, needed)) = found.and_then(|(a, n)| Some((plan(&app(&a)?).ok()?, (a, n)))) else { return refuse(&mut ch) };
        let (tx, rx) = std::sync::mpsc::channel::<(usize, Said)>();
        let ctx = Ctx::watched(tx, stop.clone());
        let (hub, r, k, st) = (self.clone(), room.to_string(), key.to_string(), stop.clone());
        std::thread::spawn(move || for (_, e) in rx {
            hub.change(&r, &k, |i| if Arc::ptr_eq(&i.stop, &st) && i.download != Some(1.0) {
                i.used = now();
                match e {
                    // (whole only once everything was found right)
                    Said::Progress(p) => i.download = Some(p.unwrap_or(0.0).min(0.999)),
                    Said::Step(s) => i.doing = s,
                    _ => {}
                }
            });
            hub.wake();
        });
        ch.set_timeout(Duration::from_secs(60));
        // (a lobby that was handed over has forgotten them)
        let (game, mut needed) = needed;
        if needed.is_empty() && !wanted.is_empty() {
            needed = Arc::new(app(&game).map(|a| parts::needed(&[a])).unwrap_or_default());
        }
        let along = parts::gather_for(&ctx, &mut ch, &needed, wanted);
        let along = parts::put_first(&mut plan, along);
        let files: Vec<proto::FileEntry> = plan.entries.iter().map(|(e, p)| super::send::entry_of(e, p)).collect();
        let done = super::send::send_files(&ctx, &mut ch, &plan, &files, &along, true, true);
        if stop.load(Ordering::SeqCst) {
            let _ = refuse(&mut ch);
            return Ok(());
        }
        drop(ctx);
        self.change(room, key, |i| i.download = done.is_ok().then_some(1.0).or(i.download));
        self.wake();
        match done {
            Ok(()) => Ok(()),
            Err(super::send::Stop::Cut(e)) => Err(e),
            Err(super::send::Stop::Fatal(e)) => {
                self.change(room, key, |i| i.download = None);
                Err(e)
            }
        }
    }

    // ----------------------------------------------------------------------------------------------------------- invites

    /// The invites waiting here, the newest first.
    pub fn invites(&self) -> Vec<Invitation> {
        self.expire(|_| false);
        self.lock().invites.iter().rev().cloned().collect()
    }

    /// The invites that are too old go, and these.
    fn expire(&self, and: impl Fn(&Invitation) -> bool) -> Vec<Invitation> {
        let mut s = self.lock();
        let (gone, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut s.invites).into_iter().partition(|o| and(o) || now().saturating_sub(o.at) >= invite_life());
        s.invites = stay;
        drop(s);
        for i in &gone {
            log::tell(What::Expired { from: i.name.clone(), game: i.game.title.clone() });
        }
        gone
    }

    /// A computer in arcade mode: its visitor's session is over, and with it all they did with others.
    pub fn visitor_gone(&self) {
        for i in self.expire(|_| true) {
            self.take_back(&i.id, &i.room, &i.key);
        }
        self.close();
        self.leave();
        self.lock().happened.clear();
    }

    pub fn told(&self, room: &str) {
        if let Some(i) = self.lock().invites.iter_mut().find(|i| i.room == room) {
            i.told = true;
        }
    }

    fn take_invite(&self, room: &str) -> Option<Invitation> {
        let mut s = self.lock();
        let at = s.invites.iter().position(|i| i.room == room)?;
        Some(s.invites.remove(at))
    }

    /// "Not now".
    pub fn decline(self: &Arc<Self>, room: &str) {
        let Some(i) = self.take_invite(room) else { return };
        log::tell(What::Declined { from: i.name.clone(), game: i.game.title.clone() });
        let Some(peer) = self.peer(&i.id) else { return };
        let hub = self.clone();
        std::thread::spawn(move || {
            let _ = hub.call(&peer).and_then(|mut ch| ch.send_json(&Msg::No { room: i.room, key: i.key }).and_then(|_| ch.recv_json::<Msg>(proto::SMALL_LIMIT)));
        });
    }

    /// Nothing more from who sent this invite, for so many seconds or forever. The invite is declined.
    pub fn ignore(self: &Arc<Self>, room: &str, secs: Option<u64>) -> Result<(), String> {
        let Some(i) = self.invites().into_iter().find(|i| i.room == room) else { return Ok(()) };
        let r = super::ignore::add(&i.id, &i.name, secs);
        self.decline(room);
        r
    }

    /// Accept an invite: into the lobby. What it needs to get the game's files comes back.
    pub fn accept(self: &Arc<Self>, room: &str) -> Option<Invitation> {
        let i = self.take_invite(room)?;
        log::tell(What::Accepted { from: i.name.clone(), game: i.game.title.clone() });
        self.join(&i.id, &i.room, &i.game);
        Some(i)
    }

    // --------------------------------------------------------------------------------------------------------- a guest

    pub fn visiting(&self) -> Option<Visit> {
        self.lock().visit.clone()
    }

    /// What the others nearby are called.
    pub fn names(self: &Arc<Self>) -> Vec<String> {
        self.around(false).into_iter().filter(|(_, s)| !s.card.away).map(|(_, s)| s.card.name).filter(|n| !n.is_empty()).collect()
    }

    pub fn set_ready(&self, ready: bool) {
        if let Some(v) = self.lock().visit.as_mut() {
            v.ready = ready;
        }
    }

    pub fn leave(&self) {
        let visit = self.lock().visit.take();
        if let Some(v) = visit {
            v.stop.store(true, Ordering::SeqCst);
            if v.standing == Standing::In {
                log::tell(What::Left { host: v.host_name(), game: v.game.title });
            }
        }
    }

    /// Join somebody's lobby.
    pub fn join(self: &Arc<Self>, id: &str, room: &str, game: &Game) {
        let Some(host) = self.peer(id) else {
            self.lock().happened.push(Happened::Out(t!("They can't be found on the network any more.").into()));
            return;
        };
        self.leave();
        self.close();
        let stop = Arc::new(AtomicBool::new(false));
        self.lock().visit = Some(Visit { host, room: room.into(), game: game.clone(), ready: false, players: 1, seats: Vec::new(), standing: Standing::Joining,
                                         started: None, stop: stop.clone() });
        let hub = self.clone();
        std::thread::spawn(move || hub.stay(stop));
    }

    /// The lobby joined, as long as `stop` is the same visit's.
    fn at<T>(&self, stop: &Arc<AtomicBool>, f: impl FnOnce(&mut Visit) -> T) -> Option<T> {
        self.lock().visit.as_mut().filter(|v| Arc::ptr_eq(&v.stop, stop)).map(f)
    }

    fn stay(&self, stop: Arc<AtomicBool>) {
        let settings = crate::settings::Settings::load();
        let picture = my_picture(&settings);
        let mut line: Option<Channel> = None;
        let mut heard = Instant::now();
        let mut delay = 0;
        let mut known: Vec<String> = Vec::new();
        let out = |why: String| {
            let last = self.at(&stop, |v| v.standing = Standing::Out(why.clone())).is_some();
            if last {
                self.lock().happened.push(Happened::Out(why));
                self.wake();
            }
        };
        // (for leaving once it is no longer the one joined)
        let Some((id, room)) = self.at(&stop, |v| (v.host.id.clone(), v.room.clone())) else { return };
        loop {
            let leave = stop.load(Ordering::SeqCst);
            let Some(ch) = line.as_mut() else {
                if leave {
                    return;
                }
                let Some(peer) = self.at(&stop, |v| v.host.clone()) else { return };
                match self.call(&self.peer(&id).unwrap_or(peer)) {
                    Ok(ch) => {
                        line = Some(ch);
                        known.clear();
                    }
                    Err(e) if heard.elapsed() > BACK_WITHIN => return out(e),
                    Err(_) => std::thread::sleep(Duration::from_secs(1)),
                }
                continue;
            };
            let say = if leave { Some(SeatSay { room: room.clone(), leave: true, ..Default::default() }) } else {
                let there: Vec<String> = self.net().map(|n| n.1.lock().unwrap().iter().map(|p| p.id.clone()).collect()).unwrap_or_default();
                let me = self.net().map(|n| n.0.fingerprint()).unwrap_or_default();
                let game = self.at(&stop, |v| v.game.clone());
                let here = game.and_then(|g| self.mine(&g));
                // (a visitor in arcade mode may change it here)
                let name = player_name(&settings);
                self.at(&stop, |v| {
                    let unseen = v.seats.iter().skip(1).map(|s| s.id.clone()).filter(|i| *i != me && !there.contains(i)).collect();
                    let new = v.seats.iter().any(|s| !known.contains(&s.id)) || v.seats.is_empty();
                    v.ready &= here.is_some();
                    SeatSay { room: room.clone(), name, picture: known.is_empty().then(|| picture.clone()).flatten(), players: v.players, ready: v.ready,
                              here: here.is_some(), runner: here.map(|h| h.1.runner).unwrap_or_default(), delay, unseen, leave: false, pictures: new }
                })
            };
            let Some(say) = say else { return };
            let asked = say.pictures;
            let start = Instant::now();
            let said = ch.send_json(&Msg::Seat(say)).and_then(|_| ch.recv_json::<Msg>(proto::OFFER_LIMIT));
            if leave {
                return;
            }
            match said {
                Ok(Msg::Room(r)) if r.open => {
                    heard = Instant::now();
                    delay = start.elapsed().as_millis().min(60_000) as u32;
                    let changed = self.seated(&stop, r, asked, &mut known);
                    if changed {
                        self.wake();
                    }
                }
                Ok(_) => return out(t!("The lobby is closed.").into()),
                // (a host that answers a call may still not answer this)
                Err(e) => {
                    line = None;
                    if heard.elapsed() > BACK_WITHIN {
                        return out(e);
                    }
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    /// What the host said about the lobby, with everybody's pictures if they were `asked` for. `known` are those whose picture
    /// was: somebody new is asked for next time.
    fn seated(&self, stop: &Arc<AtomicBool>, r: RoomSay, asked: bool, known: &mut Vec<String>) -> bool {
        let mut state = self.lock();
        let s = &mut *state;
        let Some(v) = s.visit.as_mut().filter(|v| Arc::ptr_eq(&v.stop, stop)) else { return false };
        let mut seats = Vec::new();
        for (n, mut p) in r.seats.into_iter().take(MOST_GUESTS + 1).enumerate() {
            // (the host is who the connection says)
            if n == 0 {
                p.id = v.host.id.clone();
            }
            if !is_id(&p.id) {
                continue;
            }
            if let Some(pic) = p.picture.take().as_deref().and_then(picture) {
                s.pictures.insert(p.id.clone(), pic);
            }
            p.name = clean_name(&p.name);
            p.runner = clean_name(&p.runner);
            p.players = p.players.clamp(1, 8);
            p.unseen.retain(|u| is_id(u));
            p.unseen.truncate(MOST_GUESTS);
            seats.push(p);
        }
        let here = |id: &String| seats.iter().any(|s| s.id == *id);
        if asked {
            *known = seats.iter().map(|s| s.id.clone()).collect();
        } else {
            known.retain(here);
        }
        s.pictures.retain(|id, _| here(id));
        let was = (v.seats.len(), v.standing.clone(), v.seats.iter().map(|s| (s.name.clone(), s.ready, s.here, s.players, s.away)).collect::<Vec<_>>());
        v.seats = seats;
        v.standing = Standing::In;
        let joined = (was.1 == Standing::Joining).then(|| What::Joined { host: v.host_name(), game: v.game.title.clone() });
        let changed = was != (v.seats.len(), v.standing.clone(), v.seats.iter().map(|s| (s.name.clone(), s.ready, s.here, s.players, s.away)).collect());
        // (a guest who comes after the start waits for the next one)
        let start = v.started.is_some_and(|n| r.started > n);
        v.started = Some(r.started);
        if start && v.ready {
            let game = v.game.clone();
            if let Some((id, _)) = s.mine.iter().find(|(_, m)| m.is(&game)) {
                s.happened.push(Happened::Start(id.clone()));
            }
        }
        drop(state);
        if let Some(j) = joined {
            log::tell(j);
        }
        changed || start
    }

    /// The picture of somebody in a lobby.
    pub fn picture_of(&self, id: &str) -> Option<Picture> {
        let s = self.lock();
        let guest = s.host.as_ref().and_then(|h| h.guests.iter().find(|g| g.id == id)).and_then(|g| g.picture.clone());
        guest.or_else(|| s.pictures.get(id).cloned()).or_else(|| s.seen.get(id).and_then(|s| s.picture.clone()))
    }
}

impl Invitation {
    /// What comes with the game isn't known yet.
    pub fn looking(&self) -> bool {
        self.parts.is_none() && self.size > 0 && now().saturating_sub(self.at) < 60
    }
}

impl Visit {
    pub fn host_name(&self) -> String {
        self.seats.first().map_or(&self.host.name, |s| &s.name).clone()
    }
}

/// Whether an invite is taken: not from one who is muted or ignored, and only so many a minute from
/// one player, or from one address under whatever names.
fn lets_invite(id: &str, from: Option<IpAddr>) -> bool {
    static CAME: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
    let ip = from.map(|a| a.to_string()).unwrap_or_default();
    if super::receive::muted(id, "") || super::ignore::is_ignored(id) {
        return false;
    }
    let mut came = CAME.lock().unwrap();
    came.retain(|(_, t)| t.elapsed() < Duration::from_secs(60));
    let keys = [id, ip.as_str()];
    if keys.iter().any(|k| !k.is_empty() && came.iter().filter(|(c, _)| c == k).count() >= MOST_A_MINUTE) {
        return false;
    }
    came.extend(keys.map(|k| (k.to_string(), Instant::now())));
    true
}

/// Whether a player is here: always but at a locked computer in arcade mode.
fn somebody_here() -> bool {
    !crate::arcade::is_on() || crate::arcade::is_playing()
}

/// How long an invite is open, in seconds.
fn invite_life() -> u64 {
    #[cfg(debug_assertions)]
    if let Some(n) = std::env::var("POGUE_TEST_INVITE_LIFE").ok().and_then(|n| n.parse().ok()) {
        return n;
    }
    INVITE_LIFE
}

impl Host {
    fn seats(&mut self, me: &str, settings: &crate::settings::Settings, pictures: bool) -> Vec<SeatSeen> {
        self.guests.retain(|g| g.heard.elapsed() < GONE);
        let mine = SeatSeen { id: me.into(), name: player_name(settings), picture: pictures.then(|| my_picture(settings)).flatten(), players: self.players,
                              ready: true, here: true, runner: self.game.runner.clone(), ..Default::default() };
        std::iter::once(mine).chain(self.guests.iter().map(|g| SeatSeen {
            id: g.id.clone(), name: g.say.name.clone(), picture: if pictures { g.picture.as_ref().map(|p| p.hexed.clone()) } else { None },
            players: g.say.players, ready: g.say.ready, here: g.say.here, runner: g.say.runner.clone(), delay: g.say.delay,
            away: g.heard.elapsed() > AWAY, unseen: g.say.unseen.clone(),
        })).collect()
    }
}

pub(super) fn plan(a: &App) -> Result<crate::bundle::Plan, String> {
    let rt = crate::runtime::Runtime::current(&crate::settings::Settings::load());
    let p = crate::bundle::plan_to_give(&rt, a)?;
    if p.manifest.games.len() == 1 { Ok(p) } else { Err("not one game".into()) }
}

fn call_as(me: &Identity, peer: &Peer, name: &str) -> Result<Channel, String> {
    let (mut ch, theirs) = super::send::connect(me, peer, name)?;
    if theirs.can(proto::ARCADE) != crate::arcade::is_on() {
        return Err("only one of the two is in arcade mode".into()); // not translated: for the log
    }
    if !theirs.can("lobby") {
        return Err(t!("{name}'s Pogue is too old to play together with this one: it needs an update.", name = peer.name));
    }
    ch.set_timeout(Duration::from_secs(20));
    Ok(ch)
}

/// A connection that began with one of these messages, answered.
pub(super) fn answer(hub: &Arc<Hub>, mut ch: Channel, first: Msg) -> Result<(), String> {
    let id = identity::fingerprint(&ch.remote);
    ch.set_timeout(Duration::from_secs(20));
    match first {
        Msg::Who { picture } => ch.send_json(&Msg::Card(hub.my_card(picture))),
        Msg::Invite(i) if !somebody_here() => ch.send_json(&Msg::No { room: i.room, key: i.key }),
        Msg::Invite(i) => {
            let from = ch.peer_addr().map(|a| a.ip());
            if lets_invite(&id, from) {
                hub.invited(&id, i);
            }
            ch.send_json(&Msg::Got)
        }
        Msg::No { room, key } => {
            hub.change(&room, &key, |i| if i.id == id {
                i.answer = Answer::Declined;
                i.stop.store(true, Ordering::SeqCst);
            });
            // or it was their invite, taken back
            hub.lock().invites.retain(|i| i.id != id || i.room != room || i.key != key);
            hub.wake();
            ch.send_json(&Msg::Got)
        }
        Msg::Seat(mut say) => loop {
            let start = Instant::now();
            let room = hub.sit(&id, say);
            let open = room.open;
            ch.send_json(&Msg::Room(room))?;
            if !open {
                return Ok(());
            }
            say = match ch.recv_json::<Msg>(proto::ICON_BYTES)? {
                Msg::Seat(s) => s,
                _ => return Err("a seat expected".into()),
            };
            // (never faster than that, whatever the other side does)
            std::thread::sleep(Duration::from_millis(100).saturating_sub(start.elapsed()));
        },
        Msg::Fetch { room, key, parts } => hub.give(ch, &id, &room, &key, &parts),
        _ => Err("nothing to answer".into()),
    }
}

/// Get the files of a game somebody invited to: a job that can be stopped, and goes on after a break. The window sets the
/// game up from them.
pub fn fetch(ctx: &Ctx, hub: &Arc<Hub>, inv: &Invitation) -> Result<String, String> {
    use super::receive::{self, Choice, IncomingInfo, Received};
    let title = inv.game.title.clone();
    let dir = receive::incoming_dir().join(&inv.key);
    let offer = proto::Offer { transfer: inv.key.clone(), what: "games".into(),
                               games: vec![proto::OfferGame { id: inv.item.clone(), kind: inv.game.kind.clone(), title: title.clone(), size: inv.size, ..Default::default() }],
                               ..Default::default() };
    let info = IncomingInfo { transfer: inv.key.clone(), name: inv.name.clone(), id: inv.id.clone(), trusted: false, offer: offer.clone(), resumed: false };
    let choice = Choice { games: vec![(inv.item.clone(), proto::Want::All)], titles: [(inv.item.clone(), title.clone())].into(), base: crate::paths::games_dir(),
                          parts: inv.parts.clone().unwrap_or_default().take, launcher: crate::settings::Settings::load().install_launcher, ..Default::default() };
    let allowed = receive::accepted_size(&offer, &choice);
    std::fs::create_dir_all(dir.join("files")).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _ = std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let clean = || {
        let _ = std::fs::remove_dir_all(&dir);
    };
    let mut since = Instant::now();
    ctx.step(t!("Connecting to {name}", name = inv.name));
    let manifest = loop {
        if ctx.cancelled() {
            clean();
            return Err(t!("Cancelled").into());
        }
        let line = hub.peer(&inv.id).ok_or_else(|| t!("{name} can't be reached", name = inv.name)).and_then(|p| hub.call(&p));
        let mut ch = match line {
            Ok(ch) => ch,
            Err(e) if since.elapsed() > DOWNLOAD_BACK_WITHIN => {
                clean();
                return Err(e);
            }
            Err(_) => {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        ch.set_timeout(Duration::from_secs(60));
        let got = ch.send_json(&Msg::Fetch { room: inv.room.clone(), key: inv.key.clone(), parts: choice.parts.iter().map(|p| p.sha256.clone()).collect() }).map_err(receive::Stop::Cut)
            .and_then(|_| receive::receive_files(ctx, &mut ch, &info, &choice, allowed, &dir));
        match got {
            Ok(m) => break m,
            Err(receive::Stop::Cut(e)) => {
                ctx.line(format!("The connection was cut off: {e}"));
                ctx.step(t!("Connecting to {name} again", name = inv.name));
                since = Instant::now();
                std::thread::sleep(Duration::from_secs(1));
            }
            Err(receive::Stop::Fatal(e)) => {
                let _ = ch.send_json(&Msg::Cancel { reason: e.clone() });
                clean();
                return Err(e);
            }
            Err(receive::Stop::Cancelled(e)) => {
                clean();
                return Err(e);
            }
            Err(receive::Stop::Shut(_)) => {
                clean();
                return Err(t!("The other computer sent something it shouldn't have").into());
            }
        }
    };
    if let Err(e) = is_what_was_offered(&manifest, &inv.game) {
        clean();
        return Err(e);
    }
    ctx.step(t!("Setting up what {name} sent", name = inv.name));
    ctx.ui(UiEvent::NetReceived(Box::new(Received { dir, manifest, choice, from: inv.name.clone(), active: None })));
    Ok(t!("Received {title} from {name}", title, name = inv.name))
}

/// Only that one game, of the kind it was said to be, and nothing beside it.
pub(super) fn is_what_was_offered(m: &crate::bundle::Manifest, g: &Game) -> Result<(), String> {
    let one = m.games.len() == 1 && m.folders.len() <= 1 && m.runner.is_none() && m.dosbox.is_none();
    let same = m.games.iter().all(|i| i.kind == g.kind && i.console == g.console && i.saves.is_empty()
                                      && (i.kind != "store" || i.package.as_deref() == Some(g.key.as_str())));
    if one && same { Ok(()) } else { Err(t!("What was sent isn't the game of the invite.").into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> Game {
        Game { kind: "console".into(), console: Some("psp".into()), key: "kites".into(), title: "Kites".into(), runner: "1.0".into(), ..Default::default() }
    }

    fn hosting(guests: usize) -> (Hub, String) {
        let hub = Hub::default();
        let room = "a".repeat(32);
        hub.lock().host = Some(Host { room: room.clone(), game: game(), app: "psp:kites".into(), players: 1, invited: Vec::new(), files: Files::Yes(5, "kites".into()), needed: Arc::default(),
                                      started: 0, guests: Vec::new(), unwanted: Vec::new() });
        for n in 0..guests {
            assert!(hub.sit(&format!("{n:032x}"), SeatSay { room: room.clone(), ..Default::default() }).open == (n < MOST_GUESTS));
        }
        (hub, room)
    }

    #[test]
    fn the_logo_is_a_picture() {
        let img = image::load_from_memory(&crate::icon::png()).unwrap().thumbnail(PICTURE_SIDE, PICTURE_SIDE).to_rgba8();
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert!(png.len() <= PICTURE_BYTES, "{}", png.len());
        assert_eq!(picture(&hex(&png)).unwrap().size, [96, 96]);
        assert!(picture("zz").is_none() && picture("").is_none() && picture(&"0".repeat(3 * PICTURE_BYTES)).is_none());
    }

    /// Names, counts and sizes from somebody else's Pogue.
    #[test]
    fn what_comes_is_bounded() {
        let (hub, room) = hosting(40);
        assert_eq!(hub.lock().host.as_ref().unwrap().guests.len(), MOST_GUESTS);
        let id = format!("{:032x}", 0);
        let say = SeatSay { room, name: format!("Ev\u{202e}il\n{}", "x".repeat(900)), players: 200, delay: u32::MAX, unseen: vec!["../x".into(); 5000],
                            runner: "\x1b[31m9".into(), picture: Some("ff".repeat(100)), ready: true, ..Default::default() };
        let seen = hub.sit(&id, say).seats.remove(1);
        assert!(seen.name.starts_with("Evilxx") && seen.name.chars().count() <= 64 && seen.players == 8 && seen.delay == 60_000);
        assert!(seen.unseen.is_empty() && seen.runner == "[31m9" && seen.picture.is_none());
        // a lobby that isn't there, and one who was sent away
        assert!(!hub.sit(&id, SeatSay { room: "b".repeat(32), ..Default::default() }).open);
        hub.send_away(&id);
        assert!(!hub.sit(&id, SeatSay { room: "a".repeat(32), ..Default::default() }).open);
    }

    #[test]
    fn invites_are_checked_and_few() {
        let hub = Hub::new();
        let good = InviteSay { room: "a".repeat(32), key: "b".repeat(32), name: "Ana".into(), game: game(), size: 5, ..Default::default() };
        for bad in [InviteSay { room: "../../x".into(), ..good.clone() }, InviteSay { key: "B".repeat(32), ..good.clone() },
                    InviteSay { game: Game { title: "\n".into(), ..game() }, ..good.clone() }] {
            hub.invited("x", bad);
        }
        assert!(hub.invites().is_empty());
        for n in 0..50 {
            // (the same player again takes the place of the first)
            hub.invited(&format!("{:032x}", n / 2), good.clone());
        }
        assert_eq!(hub.invites().len(), MOST_WAITING);
    }

    #[test]
    fn invites_come_only_so_often() {
        let ip = |n: u8| Some(IpAddr::from([198, 51, 100, n]));
        let id = |n: u32| format!("{n:032x}");
        // one player, from wherever
        assert_eq!((0..50u8).filter(|n| lets_invite(&id(0xa000), ip(100 + n))).count(), MOST_A_MINUTE);
        // one address, under whatever names
        assert_eq!((0..50).filter(|n| lets_invite(&id(0xb000 + n), ip(1))).count(), MOST_A_MINUTE);
        assert!(lets_invite(&id(0xc000), ip(2)));
    }

    #[test]
    fn only_the_game_of_the_invite() {
        use crate::bundle::{Folder, Item, Manifest, Part, Saves};
        let item = || Item { kind: "console".into(), console: Some("psp".into()), ..Default::default() };
        let good = || Manifest { games: vec![item()], folders: vec![Folder::default()], ..Default::default() };
        assert!(is_what_was_offered(&good(), &game()).is_ok());
        for bad in [Manifest { games: vec![item(), item()], ..good() }, Manifest { games: vec![], ..good() }, Manifest { runner: Some(Part::default()), ..good() },
                    Manifest { games: vec![Item { console: Some("linux".into()), ..item() }], ..good() },
                    Manifest { games: vec![Item { kind: "windows".into(), console: None, ..item() }], ..good() },
                    Manifest { games: vec![Item { saves: vec![Saves::default()], ..item() }], ..good() }] {
            assert!(is_what_was_offered(&bad, &game()).is_err());
        }
    }

    #[test]
    fn the_same_game() {
        let g = game();
        assert!(g.is(&Game { title: "Other".into(), runner: "2".into(), ..game() }));
        assert!(!g.is(&Game { console: Some("nds".into()), ..game() }) && !g.is(&Game { edition: Some(2), ..game() }));
        let w = |exe: &str, hash: Option<&str>, title: &str| Game { kind: "windows".into(), exe: Some(exe.into()), exe_sha256: hash.map(str::to_string), title: title.into(), ..Default::default() };
        assert!(w("a.exe", Some("AB"), "One").is(&w("b.exe", Some("ab"), "Two")));
        for (a, b) in [(g.clone(), Game { edition: Some(2), ..game() }), (g.clone(), game()), (w("a.exe", Some("AB"), "One"), w("b.exe", Some("ab"), "Two")),
                       (w("A.exe", None, "The Game"), w("a.exe", Some("x"), "the game!")), (w("a.exe", None, "One"), w("a.exe", None, "Two")), (g.clone(), Game { key: String::new(), ..game() })] {
            assert_eq!(a.is(&b), a.marks().iter().any(|m| b.marks().contains(m)), "{a:?} {b:?}");
        }
        assert!(w("A.exe", None, "The Game").is(&w("a.exe", Some("x"), "the game!")) && !w("a.exe", None, "One").is(&w("a.exe", None, "Two")));
    }
}
