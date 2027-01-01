//! Receiving games from another Pogue. The listener answers only local addresses, few at a time; each connection is
//! greeted, encrypted, and its offer read and checked (no more than an offer may hold) before the player is asked.
//! Accepted, the transfer runs as a job (`run`): pairing when the sender isn't trusted, then the files, each written
//! into ~/.local/share/pogue/incoming/<transfer> and checked against its SHA-256. A transfer cut off waits there for the
//! sender to come back (the files that arrived are kept, and the one cut off is taken up where it stopped). Once
//! every file is there, the games are set up from that folder as from a .pogue bundle (bundle::import_from).
use super::identity::{self, hex, unhex, Identity};
use crate::arch::Arch;
use super::parts::{self, Sifted, Stages};
use super::proto::{self, Decision, FileEntry, Hello, Msg, Offer, Want};
use super::wire::{Channel, Frame};
use super::{clean_name, clean_title, ways, Event, Pace};
use crate::bundle::SavesPolicy;
use crate::jobs::{Ctx, UiEvent};
use crate::consoles::Console;
use crate::paths;
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, Read, Seek, Write};
use std::net::{SocketAddr, TcpListener};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A sender's chunk of a file, before compression: at most this many bytes come out of one compressed frame.
pub const CHUNK: usize = 256 << 10;
/// How long a transfer cut off waits for the sender to come back.
const RESUME_WAIT: Duration = Duration::from_secs(300);
/// How long the player has to answer an offer.
const ANSWER_WAIT: Duration = Duration::from_secs(600);
/// Room that has to stay free beside what is received.
pub const SPARE: u64 = 512 << 20;
/// Connections being greeted at once, and from one address.
const MAX_CONNECTIONS: usize = 48;
const MAX_FROM_ONE: usize = 6;

/// An accepted connection, waiting for the player's answer (or for its job).
pub struct Session {
    pub ch: Channel,
    pub hello: Hello,
}

/// A transfer offered, as the player is asked about it.
pub struct Incoming {
    pub transfer: String,
    /// The sender: its computer's name and its key's fingerprint.
    pub name: String,
    pub id: String,
    pub trusted: bool,
    pub offer: Offer,
    /// Each game's picture (RGBA, width, height), and the game here it is (its library id), with its saves' newest
    /// file's time.
    pub icons: Vec<Option<(Vec<u8>, u32, u32)>>,
    pub here: Vec<Option<String>>,
    pub saves_here: Vec<Option<u64>>,
    /// What the games run on that this computer hasn't, and the sender can send.
    pub parts: Sifted,
    /// Taken by the answer: the connection.
    pub session: Arc<Mutex<Option<Session>>>,
    /// A transfer taken up again: what was chosen when it was accepted.
    pub resume: Option<Stored>,
}

/// What the player chose.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Choice {
    pub games: Vec<(String, Want)>,
    /// The name each game gets, by id.
    pub titles: BTreeMap<String, String>,
    pub saves: SavesPolicy,
    /// Where games in a folder of their own go.
    pub base: PathBuf,
    /// What comes along (parts.rs).
    pub parts: Vec<proto::Part>,
    pub launcher: bool,
    /// Trust the sender for good once paired.
    pub trust: bool,
}

/// A transfer accepted, kept with what arrived: the sender's key and what was chosen, to take it up again.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Stored {
    pub transfer: String,
    pub key: String,
    pub name: String,
    pub choice: Choice,
    pub offer: Offer,
    pub time: u64,
}

pub fn incoming_dir() -> PathBuf {
    paths::gui_data().join("incoming")
}

fn valid_transfer(t: &str) -> bool {
    t.len() == 32 && t.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn stored(transfer: &str) -> Option<Stored> {
    if !valid_transfer(transfer) {
        return None;
    }
    let d = std::fs::read(incoming_dir().join(transfer).join("transfer.json")).ok()?;
    serde_json::from_slice(&d).ok()
}

/// Transfers cut off and never taken up again, a week on: removed (when Pogue starts).
pub fn clean_old() {
    let Ok(rd) = std::fs::read_dir(incoming_dir()) else { return };
    for e in rd.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(7 * 86400));
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Transfers cancelled (here or by the sender) while Pogue runs: refused if they come back.
static CANCELLED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Jobs waiting for their sender to come back, by transfer.
static WAITING: Mutex<Option<HashMap<String, Sender<Session>>>> = Mutex::new(None);
/// Transfers with a job receiving them, or setting up what came.
static ACTIVE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A transfer's place in ACTIVE, for as long as this is there.
#[derive(Debug)]
pub struct Active(String);

impl Active {
    fn new(transfer: &str) -> Arc<Active> {
        ACTIVE.lock().unwrap().push(transfer.into());
        Arc::new(Active(transfer.into()))
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        let mut all = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = all.iter().position(|t| *t == self.0) {
            all.remove(i);
        }
    }
}
/// Offers being asked about (by the sender's fingerprint), and senders declined lately (fingerprint or address), and
/// when offers came lately.
static ASKING: Mutex<Vec<String>> = Mutex::new(Vec::new());
static MUTED: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
static RECENT: Mutex<Vec<Instant>> = Mutex::new(Vec::new());

pub fn cancelled(transfer: &str) {
    CANCELLED.lock().unwrap().push(transfer.to_string());
}

/// A sender declined: its next offers are refused for a minute.
pub fn mute(id: &str, ip: Option<std::net::IpAddr>) {
    let mut m = MUTED.lock().unwrap();
    m.push((id.to_string(), Instant::now()));
    if let Some(ip) = ip {
        m.push((ip.to_string(), Instant::now()));
    }
}

pub(super) fn muted(id: &str, ip: &str) -> bool {
    let mut m = MUTED.lock().unwrap();
    m.retain(|(_, t)| t.elapsed() < Duration::from_secs(60));
    m.iter().any(|(k, _)| k == id || k == ip)
}

pub fn done_asking(id: &str) {
    ASKING.lock().unwrap().retain(|x| x != id);
}

/// A place among those asking, given up when dropped (`keep`: it stays until `done_asking`).
struct Asking(String);

impl Asking {
    fn keep(self) {
        std::mem::forget(self);
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        done_asking(&self.0);
    }
}

/// A place for somebody who wants to ask the player here something, unless they aren't let to: too many ask, or this one
/// was declined a moment ago, or is ignored.
fn may_ask(id: &str, ip: &str) -> Option<Asking> {
    let mut recent = RECENT.lock().unwrap();
    recent.retain(|t| t.elapsed() < Duration::from_secs(60));
    let mut asking = ASKING.lock().unwrap();
    if muted(id, ip) || super::ignore::is_ignored(id) || recent.len() >= 10 || asking.len() >= 3 || asking.iter().any(|a| a == id) {
        return None;
    }
    recent.push(Instant::now());
    asking.push(id.to_string());
    Some(Asking(id.to_string()))
}

/// Why somebody isn't let to (that they are ignored isn't told).
fn not_now(id: &str, ip: &str, me: &str) -> String {
    if muted(id, ip) && !super::ignore::is_ignored(id) {
        return t!("your last offer was declined: try again in a minute").into();
    }
    t!("{name} is busy: try again in a minute", name = me)
}

/// Listen for other Pogues: on PORT if it's free, else any port. Returns the port.
pub fn listen(id: Identity, hub: Arc<super::lobby::Hub>, stop: Arc<AtomicBool>, events: Sender<Event>, wake: Arc<dyn Fn() + Send + Sync>) -> Result<u16, String> {
    let l = TcpListener::bind(SocketAddr::from(([0u16; 8], ways().port)))
        .or_else(|_| TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], ways().port))))
        .or_else(|_| TcpListener::bind(SocketAddr::from(([0u16; 8], 0))))
        .or_else(|_| TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], 0))))
        .map_err(|e| t!("Couldn't listen for other Pogues: {error}", error = e))?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    let open = Arc::new(AtomicUsize::new(0));
    let per_ip: Arc<Mutex<HashMap<std::net::IpAddr, usize>>> = Arc::new(Mutex::new(HashMap::new()));
    std::thread::Builder::new().name("pogue-listen".into()).spawn(move || {
        for s in l.incoming() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let Ok(s) = s else { continue };
            let Ok(peer) = s.peer_addr() else { continue };
            // only computers on a local network, and only a few at a time
            if !super::reach::near(peer.ip()) || open.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                continue;
            }
            {
                let mut m = per_ip.lock().unwrap();
                let n = m.entry(peer.ip()).or_insert(0);
                if *n >= MAX_FROM_ONE {
                    continue;
                }
                *n += 1;
            }
            open.fetch_add(1, Ordering::SeqCst);
            let hub = hub.clone();
            let (id, events, wake, open, per_ip) = (id.clone(), events.clone(), wake.clone(), open.clone(), per_ip.clone());
            std::thread::spawn(move || {
                if let Err(e) = answer(s, &id, &hub, &events, &*wake) {
                    eprintln!("pogue: network: {peer}: {e}");
                }
                open.fetch_sub(1, Ordering::SeqCst);
                let mut m = per_ip.lock().unwrap();
                if let Some(n) = m.get_mut(&peer.ip()) {
                    *n = n.saturating_sub(1);
                    if *n == 0 {
                        m.remove(&peer.ip());
                    }
                }
            });
        }
    }).map_err(|e| e.to_string())?;
    Ok(port)
}

/// This computer's Hello.
pub fn my_hello(name: &str, trusted: bool) -> Hello {
    let own_dosbox = crate::runtime::Runtime::dosbox().is_some();
    Hello {
        proto: proto::PROTOCOL,
        min_proto: proto::MIN_PROTOCOL,
        pogue: crate::selfinstall::VERSION.into(),
        name: name.to_string(),
        caps: caps().into_iter().map(String::from).collect(),
        trusted,
        runners: crate::runtime::installed_kinds().into_iter().map(|k| k.key().to_string()).collect(),
        dosbox: own_dosbox,
        arch: Arch::HERE.name().into(),
    }
}

fn caps() -> Vec<&'static str> {
    let arcade = crate::arcade::is_on();
    let mut all: Vec<&str> = proto::CAPS.iter().copied().filter(|c| !arcade || *c != proto::LIBRARY && *c != proto::SOURCE).chain(arcade.then_some(proto::ARCADE)).collect();
    if !super::source::gives() {
        all.retain(|c| *c != proto::SOURCE);
    }
    // for testing (debug builds): a Pogue from before something was there
    if cfg!(debug_assertions) {
        if let Ok(without) = std::env::var("POGUE_TEST_WITHOUT") {
            all.retain(|c| *c != without);
        }
    }
    all
}

/// Whether two Hellos have a protocol version in common.
pub fn compatible(a: &Hello, b: &Hello) -> bool {
    a.proto >= b.min_proto && b.proto >= a.min_proto
}

fn decline(ch: &mut Channel, reason: &str) -> Result<(), String> {
    ch.send_json(&Msg::Decision(Decision { accept: false, reason: reason.to_string(), ..Default::default() }))
}

/// A connection: greeted, its offer read and checked, and the player asked (or a transfer cut off taken up again).
fn answer(s: std::net::TcpStream, id: &Identity, hub: &Arc<super::lobby::Hub>, events: &Sender<Event>, wake: &(dyn Fn() + Send + Sync)) -> Result<(), String> {
    let ip = s.peer_addr().map(|a| a.ip()).ok();
    let mut ch = Channel::accept(s, id, Duration::from_secs(15))?;
    // (a stranger that sends a byte now and then doesn't keep the others waiting)
    ch.all_within(Some(Duration::from_secs(15)));
    let theirs = match ch.recv_json::<Msg>(proto::HELLO_LIMIT)? {
        Msg::Hello(h) => h,
        _ => return Err("no hello".into()),
    };
    let settings = crate::settings::Settings::load();
    let offers = settings.takes_offers();
    let (seen, gives) = (offers || settings.visible_to_players(), super::source::gives());
    if !seen && !gives {
        return Err("not accepting".into());
    }
    let trusted = identity::is_trusted(&ch.remote);
    // (who only asks for files, or finds nothing else here, isn't told whose computer this is)
    let files_only = !seen || theirs.name.is_empty() && theirs.can(proto::SOURCE) && theirs.caps.len() == 1;
    if files_only && !gives {
        return Err("not handing anything on".into());
    }
    let mine = if files_only {
        Hello { name: String::new(), trusted: false, runners: Vec::new(), dosbox: false, caps: vec![proto::SOURCE.into()], ..my_hello("", false) }
    } else {
        my_hello(&super::shown_name(&settings), trusted)
    };
    ch.send_json(&Msg::Hello(mine.clone()))?;
    if !compatible(&mine, &theirs) {
        return Err(t!("{name}'s Pogue is too new for this one: update Pogue", name = clean_name(&theirs.name)));
    }
    ch.all_within(Some(Duration::from_secs(if files_only { 15 } else { 120 })));
    let first = ch.recv_json::<Msg>(if files_only { proto::SMALL_LIMIT } else { proto::OFFER_LIMIT })?;
    ch.all_within(None);
    let offer = match first {
        m if super::source::giving::is_about(&m) => return if gives { super::source::giving::answer(ch, m) } else { Err("not handing anything on".into()) },
        _ if files_only => return Err("not accepting".into()),
        Msg::Offer(o) if offers => o,
        // (neither is there in arcade mode, on either side)
        m if super::family::is_about(&m) && !crate::arcade::is_on() && !theirs.can(proto::ARCADE) => return match m {
            Msg::Connect if offers => asked_to_connect(ch, theirs, hub, &mine.name, events, wake),
            Msg::Connect => decline(&mut ch, ""),
            m if offers || matches!(m, Msg::Disconnect) => super::family::answer(hub, ch, &theirs, m),
            // (for players only: the libraries are shut, but nothing has ended)
            _ => Err("not accepting".into()),
        },
        m => return if settings.visible_to_players() && theirs.can(proto::ARCADE) == crate::arcade::is_on() { super::lobby::answer(hub, ch, m) } else { Err("no offer".into()) },
    };
    let fp = identity::fingerprint(&ch.remote);
    let name = clean_name(&theirs.name);
    let ip_s = ip.map(|i| i.to_string()).unwrap_or_default();
    if !valid_transfer(&offer.transfer) {
        return decline(&mut ch, "a transfer that can't be read");
    }
    if CANCELLED.lock().unwrap().contains(&offer.transfer) {
        return decline(&mut ch, &t!("the transfer was cancelled"));
    }
    // a transfer cut off, from the same sender: taken up again without asking
    let cut_off = |ch: &Channel| stored(&offer.transfer).filter(|s| s.key == hex(&ch.remote));
    if cut_off(&ch).is_some() {
        // its job is still here: handed over once it notices the connection it had is gone
        let start = Instant::now();
        loop {
            let waiting = WAITING.lock().unwrap().as_mut().and_then(|m| m.remove(&offer.transfer));
            if let Some(job) = waiting {
                let _ = job.send(Session { ch, hello: theirs });
                return Ok(());
            }
            if !ACTIVE.lock().unwrap().contains(&offer.transfer) {
                break;
            }
            if start.elapsed() > Duration::from_secs(120) {
                return decline(&mut ch, &t!("the transfer is still going"));
            }
            std::thread::sleep(Duration::from_millis(300));
            if start.elapsed().as_millis() % 5000 < 300 {
                ch.send_json(&Msg::Wait)?;
            }
        }
    }
    // (not one that was set up meanwhile)
    if let Some(st) = cut_off(&ch) {
        let inc = check(offer, &name, trusted, &fp).map(|mut i| {
            // (as it was accepted)
            i.offer = st.offer.clone();
            i.resume = Some(st);
            i
        });
        let inc = match inc {
            Ok(i) => i,
            Err(e) => return decline(&mut ch, &e),
        };
        *inc.session.lock().unwrap() = Some(Session { ch, hello: theirs });
        let _ = events.send(Event::Resume(Box::new(inc)));
        wake();
        return Ok(());
    }
    let Some(place) = may_ask(&fp, &ip_s) else { return decline(&mut ch, &not_now(&fp, &ip_s, &mine.name)) };
    let mut inc = match check(offer, &name, trusted, &fp) {
        Ok(i) => i,
        Err(e) => return decline(&mut ch, &e),
    };
    // (this may take some seconds)
    ch.send_json(&Msg::Wait)?;
    let kinds: Vec<_> = inc.offer.games.iter().zip(&inc.here).filter(|(_, here)| here.is_none()).map(|(g, _)| (g.kind.clone(), console_of(g))).collect();
    let offered = std::mem::take(&mut inc.offer.parts);
    if inc.offer.what == "games" && !kinds.is_empty() {
        inc.parts = parts::sift(offered, &kinds);
    }
    let transfer = inc.transfer.clone();
    let session = inc.session.clone();
    *session.lock().unwrap() = Some(Session { ch, hello: theirs });
    place.keep();
    let _ = events.send(Event::Offer(Box::new(inc)));
    wake();
    wait_for_answer(&session, &fp, || {
        let _ = events.send(Event::OfferGone(transfer.clone()));
        wake();
    })
}

/// Until the player answers: "wait" now and then, which also finds out when the other side has gone (`gone`).
fn wait_for_answer(session: &Mutex<Option<Session>>, fp: &str, on_gone: impl Fn()) -> Result<(), String> {
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(5));
        let mut s = session.lock().unwrap();
        let Some(sess) = s.as_mut() else { return Ok(()) };
        let gone = start.elapsed() > ANSWER_WAIT || sess.ch.send_json(&Msg::Wait).is_err();
        if gone {
            if start.elapsed() > ANSWER_WAIT {
                let _ = decline(&mut sess.ch, &t!("no one answered"));
            }
            *s = None;
            done_asking(fp);
            on_gone();
            return Ok(());
        }
    }
}

/// Another computer wants to be connected with this one (family.rs): the player is asked.
fn asked_to_connect(mut ch: Channel, theirs: Hello, hub: &super::lobby::Hub, me: &str, events: &Sender<Event>, wake: &(dyn Fn() + Send + Sync)) -> Result<(), String> {
    let fp = identity::fingerprint(&ch.remote);
    let ip = ch.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
    let Some(place) = hub.family.can_ask().then(|| may_ask(&fp, &ip)).flatten() else { return decline(&mut ch, &not_now(&fp, &ip, me)) };
    ch.send_json(&Msg::Wait)?;
    let name = clean_name(&theirs.name);
    let asked = super::family::Asked { key: hex(&identity::random::<16>()), name: if name.is_empty() { identity::short(&fp) } else { name }, id: fp.clone(),
                                       session: Arc::new(Mutex::new(Some(Session { ch, hello: theirs }))) };
    let (session, key) = (asked.session.clone(), asked.key.clone());
    place.keep();
    let _ = events.send(Event::Connect(asked));
    wake();
    wait_for_answer(&session, &fp, || {
        let _ = events.send(Event::ConnectGone(key.clone()));
        wake();
    })
}

fn console_of(g: &proto::OfferGame) -> Option<Console> {
    crate::others::Source::from_key(g.console.as_deref()?).and_then(Console::of)
}

/// A game here that an offered one is: the same Store package, or a Windows game with the same program (by its
/// SHA-256, or its name and the game's name).
fn here_as(g: &proto::OfferGame, apps: &[crate::apps::App], win: &[crate::wingames::WinGame]) -> Option<String> {
    if g.kind == "console" {
        let c = console_of(g)?;
        return c.games().into_iter().find(|(_, k)| !g.key.is_empty() && c.base(k) == g.key && k.version == g.edition).map(|(id, _)| format!("{}:{id}", c.source().key()));
    }
    if g.kind == "store" {
        let pkg = g.package.as_deref()?;
        return apps.iter().find(|a| a.is_uwp() && a.slot.is_none() && a.error.is_none() && a.name == pkg).map(|a| a.id());
    }
    let norm = crate::saves::norm;
    win.iter().find(|w| {
        let same_hash = matches!((&g.exe_sha256, &w.exe_hash), (Some(a), Some(b)) if a.eq_ignore_ascii_case(&b.sha256));
        let exe = w.exe.file_name().map(|n| n.to_string_lossy().to_lowercase());
        same_hash || (norm(&w.title) == norm(&g.title) && exe.is_some() && exe == g.exe.as_ref().map(|e| e.to_lowercase()))
    }).map(|w| format!("win:{}", w.id))
}

/// The newest file's time of a game's saves here.
fn saves_newest(id: &str, apps: &[crate::apps::App]) -> Option<u64> {
    if let Some(w) = id.strip_prefix("win:").and_then(crate::wingames::load) {
        let n = crate::saves::find(&w).iter().map(|s| crate::saves::size_and_newest(&s.path).1).max()?;
        return (n > 0).then_some(n);
    }
    if let Some((c, id)) = id.split_once(':').and_then(|(s, id)| Some((Console::of(crate::others::Source::from_key(s)?)?, id))) {
        return crate::bundle::newest_progress(c, id);
    }
    let a = apps.iter().find(|a| a.id() == id)?;
    let (size, newest) = crate::saves::size_and_newest(&a.data_dir);
    (size > 0).then_some(newest)
}

/// A picture from an offer: a PNG no bigger than allowed, decoded with limits.
pub(super) fn icon(hexed: &str) -> Option<(Vec<u8>, u32, u32)> {
    if hexed.is_empty() || hexed.len() > 2 * proto::ICON_BYTES {
        return None;
    }
    let png = unhex(hexed)?;
    let mut r = image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(proto::ICON_SIDE);
    limits.max_image_height = Some(proto::ICON_SIDE);
    limits.max_alloc = Some(4 << 20);
    r.limits(limits);
    let img = r.decode().ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

const KINDS: &[&str] = &["windows", "win3x", "dos", "store", "console"];

/// An offer checked: no more games than allowed, names and kinds that can be shown, pictures that decode; what's here
/// already found.
fn check(mut offer: Offer, name: &str, trusted: bool, fp: &str) -> Result<Incoming, String> {
    if offer.games.is_empty() || offer.games.len() > proto::MAX_GAMES {
        return Err(tn!(offer.games.len(), "an offer of {n} game", "an offer of {n} games"));
    }
    if offer.what != "games" && offer.what != "saves" {
        return Err(t!("an offer this Pogue doesn't understand: update Pogue").into());
    }
    let mut ids = HashSet::new();
    for g in &mut offer.games {
        g.title = clean_title(&g.title);
        if g.title.is_empty() || g.id.is_empty() || g.id.len() > 200 || !ids.insert(g.id.clone()) || !KINDS.contains(&g.kind.as_str())
            || g.id.chars().any(|c| c.is_control() || c == '/' || c == '\\') {
            return Err(t!("an offer that can't be read").into());
        }
        if g.kind == "console" && console_of(g).is_none() {
            return Err(t!("{title} is for a console this Pogue doesn't know: update Pogue", title = g.title));
        }
        g.package = g.package.take().map(|p| clean_title(&p)).filter(|p| !p.is_empty() && !p.contains('/'));
        g.exe = g.exe.take().map(|e| clean_title(&e));
    }
    let settings = crate::settings::Settings::load();
    let rt = crate::runtime::Runtime::current(&settings);
    let apps = crate::apps::load(&rt).unwrap_or_default();
    let win = crate::wingames::load_all();
    let here: Vec<Option<String>> = offer.games.iter().map(|g| here_as(g, &apps, &win)).collect();
    for (g, here) in offer.games.iter_mut().zip(&here) {
        if g.saves > 0 && here.as_deref().is_some_and(crate::bundle::keeps_saves_elsewhere) {
            (g.saves, g.saves_stay) = (0, "here".into());
        }
    }
    let saves_here = here.iter().map(|h| h.as_ref().and_then(|id| saves_newest(id, &apps))).collect();
    let icons = offer.games.iter().map(|g| icon(&g.icon)).collect();
    for g in &mut offer.games {
        g.icon.clear();
    }
    Ok(Incoming { transfer: offer.transfer.clone(), name: if name.is_empty() { identity::short(fp) } else { name.to_string() },
                  id: fp.to_string(), trusted, offer, icons, here, saves_here, parts: Sifted::default(),
                  session: Arc::new(Mutex::new(None)), resume: None })
}

// ------------------------------------------------------------------------------------------------------------ the job

/// Paths a sent file may have: the bundle's own folders, and what games run on.
const TOPS: &[&str] = &["folders", "games", "store", parts::DIR];

/// A file list checked: every path safe, under the bundle's folders, once, never inside a file; no more bytes than
/// what was accepted could hold; the manifest's games those accepted.
fn check_files(files: &[FileEntry], m: &crate::bundle::Manifest, allowed: u64, choice: &Choice) -> Result<(), String> {
    if files.len() > proto::MAX_FILES {
        return Err(t!("too many files").into());
    }
    let mut seen = HashSet::new();
    let mut is_file = HashSet::new();
    let mut total = 0u64;
    for f in files {
        let ok = f.p.len() <= 4096 && !f.p.contains('\0') && crate::bundle::safe_relative(&f.p).is_some()
            && f.p.split('/').all(|c| !c.is_empty() && c.len() <= 255)
            && TOPS.contains(&f.p.split('/').next().unwrap_or(""));
        let along = f.p.split('/').next() == Some(parts::DIR);
        if !ok || along && (f.d || !parts::is_agreed(&f.p, f.s, &choice.parts)) || !seen.insert(f.p.as_str()) {
            return Err(t!("a file that can't be put anywhere safe: {file}", file = f.p.chars().take(200).collect::<String>()));
        }
        if !f.d {
            is_file.insert(f.p.as_str());
            total = total.saturating_add(f.s);
        }
    }
    for f in files {
        let mut p = f.p.as_str();
        while let Some((up, _)) = p.rsplit_once('/') {
            if is_file.contains(up) {
                return Err(t!("a file that can't be put anywhere safe: {file}", file = f.p.chars().take(200).collect::<String>()));
            }
            p = up;
        }
    }
    let slack = (allowed / 50).max(256 << 20);
    if total > allowed.saturating_add(slack) {
        return Err(t!("more was sent ({sent}) than was offered ({offered})", sent = crate::util::human_size(total),
                      offered = crate::util::human_size(allowed)));
    }
    if m.runner.is_some() || m.dosbox.is_some() {
        return Err(t!("The other computer sent something it shouldn't have").into());
    }
    // the games set up are those accepted, put only where games go
    for g in &m.games {
        let want = choice.games.iter().find(|(id, _)| *id == g.id).map(|(_, w)| *w);
        if !matches!(want, Some(Want::All | Want::Saves)) {
            return Err(t!("a game that wasn't accepted").into());
        }
        if g.saves.iter().any(|s| crate::bundle::safe_save_place(&s.place).is_none()) {
            return Err(t!("saves that would go outside the game's places").into());
        }
    }
    for f in &m.folders {
        if let Some(c) = &f.drive_c {
            let first = c.split('/').next().unwrap_or("").to_lowercase();
            if crate::bundle::safe_relative(c).is_none() || ["windows", "users", "programdata", ""].contains(&first.as_str()) {
                return Err(t!("a game that would go among Windows' own files").into());
            }
        }
    }
    Ok(())
}

/// The bytes what was accepted can take.
pub(super) fn accepted_size(offer: &Offer, choice: &Choice) -> u64 {
    let mut n = 0u64;
    for g in &offer.games {
        match choice.games.iter().find(|(id, _)| *id == g.id).map(|(_, w)| *w) {
            Some(Want::All) => n = n.saturating_add(g.size).saturating_add(g.saves),
            Some(Want::Saves) => n = n.saturating_add(g.saves),
            _ => {}
        }
    }
    n.saturating_add(parts::size_of(&choice.parts))
}

fn free_space(p: &Path) -> Option<u64> {
    let c = std::ffi::CString::new(p.to_string_lossy().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

/// A file being received.
struct Open {
    i: usize,
    f: std::fs::File,
    hash: sha2::Sha256,
    at: u64,
}

/// The transfer's folder, its files and its record of those that arrived ("done.log": index, size, time, path).
struct Staging {
    dir: PathBuf,
    done: HashSet<String>,
}

impl Staging {
    fn files(&self) -> PathBuf {
        self.dir.join("files")
    }
    fn path(&self, p: &str) -> PathBuf {
        self.files().join(p)
    }
    fn load(dir: PathBuf, files: &[FileEntry]) -> Staging {
        let mut done = HashSet::new();
        if let Ok(f) = std::fs::File::open(dir.join("done.log")) {
            for line in std::io::BufReader::new(f).lines().map_while(Result::ok) {
                done.insert(line);
            }
        }
        let st = Staging { dir, done };
        // only those still there, as they were listed
        let keep: HashSet<String> = files.iter().filter(|f| !f.d).map(|f| Self::key(f))
            .filter(|k| st.done.contains(k)).collect();
        Staging { done: keep, ..st }
    }
    fn key(f: &FileEntry) -> String {
        format!("{} {} {}", f.s, f.t, f.p)
    }
    fn mark(&mut self, f: &FileEntry) -> Result<(), String> {
        let k = Self::key(f);
        let mut log = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("done.log")).map_err(|e| e.to_string())?;
        writeln!(log, "{k}").map_err(|e| e.to_string())?;
        self.done.insert(k);
        Ok(())
    }
    fn is_done(&self, f: &FileEntry) -> bool {
        self.done.contains(&Self::key(f)) && std::fs::symlink_metadata(self.path(&f.p)).is_ok_and(|m| m.is_file() && m.len() == f.s)
    }
}

/// Make a folder inside the staging folder, refusing any link on the way (none is ever made there).
fn make_dirs(base: &Path, rel: &str) -> Result<PathBuf, String> {
    let mut p = base.to_path_buf();
    for c in rel.split('/') {
        p.push(c);
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(t!("{path}: a folder is in the way", path = p.display())),
            Err(_) => std::fs::create_dir(&p).map_err(|e| format!("{}: {e}", p.display()))?,
        }
    }
    Ok(p)
}

fn open_for(st: &Staging, f: &FileEntry, from: u64) -> Result<(std::fs::File, sha2::Sha256), String> {
    let path = st.path(&f.p);
    if let Some((up, _)) = f.p.rsplit_once('/') {
        make_dirs(&st.files(), up)?;
    }
    let mut file = std::fs::OpenOptions::new().read(true).write(true).create(true).mode(0o600)
        .custom_flags(libc::O_NOFOLLOW).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let have = file.metadata().map(|m| m.len()).unwrap_or(0);
    if from > have {
        return Err(t!("the file to go on with isn't as far as that: {file}", file = f.p));
    }
    file.set_len(from).map_err(|e| e.to_string())?;
    // what's there already counts toward its SHA-256
    let mut hash = sha2::Sha256::new();
    file.rewind().map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 1 << 20];
    let mut left = from;
    while left > 0 {
        let k = file.read(&mut buf[..(left.min(1 << 20) as usize)]).map_err(|e| e.to_string())?;
        if k == 0 {
            break;
        }
        hash.update(&buf[..k]);
        left -= k as u64;
    }
    file.seek(std::io::SeekFrom::Start(from)).map_err(|e| e.to_string())?;
    Ok((file, hash))
}

/// What the receiving job reports to the window during pairing.
fn paired(ctx: &Ctx, transfer: &str, ok: bool, tries: u32) {
    ctx.ui(UiEvent::NetPaired { transfer: transfer.to_string(), ok, tries });
}

/// The pairing, on the receiving side: up to three tries of the code shown here.
pub(super) fn pair_receiver(ctx: &Ctx, ch: &mut Channel, id: &Identity, code: &str, inc_name: &str, transfer: &str, trust: bool) -> Result<(), String> {
    let mut tries = 3u32;
    ch.set_timeout(Duration::from_secs(600));
    loop {
        let theirs = match ch.recv_json::<Msg>(proto::SMALL_LIMIT)? {
            Msg::Pake { msg } => unhex(&msg).ok_or("a pairing message that can't be read")?,
            Msg::Cancel { reason } => return Err(t!("{name} cancelled: {reason}", name = inc_name, reason = clean_title(&reason))),
            _ => return Err("pairing expected".into()),
        };
        let (pake, mine) = super::pair::start(code, false, &ch.remote, &id.public);
        ch.send_json(&Msg::Pake { msg: hex(&mine) })?;
        let keys = pake.finish(&theirs);
        let proof = match ch.recv_json::<Msg>(proto::SMALL_LIMIT)? {
            Msg::Proof { mac } => unhex(&mac).unwrap_or_default(),
            Msg::Cancel { reason } => return Err(t!("{name} cancelled: {reason}", name = inc_name, reason = clean_title(&reason))),
            _ => return Err("a pairing proof expected".into()),
        };
        let hash = ch.hash.clone();
        match keys {
            Ok(k) if k.check(&hash, &proof) => {
                if trust {
                    identity::trust(&ch.remote, inc_name);
                }
                ch.send_json(&Msg::Paired { ok: true, mac: hex(&k.proof(&hash)), tries, trust })?;
                paired(ctx, transfer, true, tries);
                ch.set_timeout(Duration::from_secs(60));
                return Ok(());
            }
            _ => {
                tries -= 1;
                ch.send_json(&Msg::Paired { ok: false, mac: String::new(), tries, trust: false })?;
                paired(ctx, transfer, false, tries);
                if tries == 0 {
                    return Err(t!("the pairing code was typed wrong three times").into());
                }
            }
        }
    }
}

/// Receive an accepted transfer, then hand its games to the window to set up. `stored`: taken up again (the sender
/// was told yes already).
pub fn run(ctx: &Ctx, id: Identity, inc: IncomingInfo, session: Session, choice: Choice, code: Option<String>) -> Result<String, String> {
    let transfer = inc.transfer.clone();
    let r = run_inner(ctx, &id, &inc, session, &choice, code, Active::new(&transfer));
    if r.is_err() && !ctx.cancelled() && CANCELLED.lock().unwrap().contains(&transfer) {
        // (`take_over`: the new transfer says how it goes)
        ctx.ui(UiEvent::NetTakenOver);
        return Ok(String::new());
    }
    if r.is_err() {
        let gone = ctx.cancelled() || stored(&transfer).is_none();
        if gone {
            cancelled(&transfer);
            let _ = std::fs::remove_dir_all(incoming_dir().join(&transfer));
        }
    }
    done_asking(&inc.id);
    r
}

/// What a job keeps of an offer (the connection apart).
#[derive(Clone)]
pub struct IncomingInfo {
    pub transfer: String,
    pub name: String,
    pub id: String,
    pub trusted: bool,
    pub offer: Offer,
    pub resumed: bool,
}

impl Incoming {
    pub fn info(&self) -> IncomingInfo {
        IncomingInfo { transfer: self.transfer.clone(), name: self.name.clone(), id: self.id.clone(), trusted: self.trusted,
                       offer: self.offer.clone(), resumed: self.resume.is_some() }
    }
}

fn run_inner(ctx: &Ctx, id: &Identity, inc: &IncomingInfo, session: Session, choice: &Choice, code: Option<String>, active: Arc<Active>) -> Result<String, String> {
    let Session { mut ch, hello } = session;
    let transfer = &inc.transfer;
    let dir = incoming_dir().join(transfer);
    let decision = Decision { accept: true, pair: !inc.resumed && !inc.trusted, games: choice.games.clone(),
                              parts: choice.parts.iter().map(|p| p.sha256.clone()).collect(), ..Default::default() };
    ch.set_timeout(Duration::from_secs(60));
    ch.send_json(&Msg::Decision(decision.clone()))?;
    if decision.pair {
        ctx.step(t!("Waiting for the code to be typed on {name}", name = inc.name));
        let code = code.ok_or("no pairing code")?;
        pair_receiver(ctx, &mut ch, id, &code, &inc.name, transfer, choice.trust)?;
    }
    take_over(transfer, &hex(&ch.remote), &inc.offer, choice);
    // kept, so a transfer cut off can be taken up again
    std::fs::create_dir_all(dir.join("files")).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    let st = Stored { transfer: transfer.clone(), key: hex(&ch.remote), name: inc.name.clone(), choice: choice.clone(), offer: inc.offer.clone(),
                      time: super::now() };
    crate::util::write_atomic(&dir.join("transfer.json"), &serde_json::to_vec_pretty(&st).map_err(|e| e.to_string())?)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let allowed = accepted_size(&inc.offer, choice);
    let mut ch = Some(ch);
    let mut hello = hello;
    let mut tries = 0;
    loop {
        if ctx.cancelled() {
            if let Some(c) = ch.as_mut() {
                let _ = c.send_json(&Msg::Cancel { reason: t!("cancelled on the other computer").into() });
            }
            return Err(t!("Cancelled").into());
        }
        let mut c = match ch.take() {
            Some(c) => c,
            None => wait_for_sender(ctx, transfer, &inc.name, &mut hello)?,
        };
        match receive_files(ctx, &mut c, inc, choice, allowed, &dir) {
            Ok(manifest) => {
                ctx.step(t!("Setting up what {name} sent", name = inc.name));
                ctx.ui(UiEvent::NetReceived(Box::new(Received { dir: dir.clone(), manifest, choice: choice.clone(), from: inc.name.clone(), active: Some(active) })));
                let n = choice.games.iter().filter(|(_, w)| *w == Want::All).count();
                if n == 0 && choice.games.iter().any(|(_, w)| *w == Want::Saves) {
                    return Ok(t!("Received saves from {name}", name = inc.name));
                }
                return Ok(tn!(n, "Received {n} game from {name}", "Received {n} games from {name}", name = inc.name));
            }
            Err(Stop::Fatal(e)) => {
                let _ = c.send_json(&Msg::Cancel { reason: e.clone() });
                let _ = std::fs::remove_dir_all(&dir);
                return Err(e);
            }
            Err(Stop::Cancelled(e)) => {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(e);
            }
            // (no answer to an offer)
            Err(Stop::Shut(_)) => {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(t!("The other computer sent something it shouldn't have").into());
            }
            Err(Stop::Cut(e)) => {
                tries += 1;
                ctx.line(format!("The connection was cut off: {e}"));
                if tries > 20 {
                    return Err(t!("the connection to {name} kept being cut off", name = inc.name));
                }
                ctx.progress(None);
                // (it may be closed, and send the same as something new: `take_over`)
                done_asking(&inc.id);
                // the sender comes back, saying the offer again: it's told yes, and goes on
                let mut c = wait_for_sender(ctx, transfer, &inc.name, &mut hello)?;
                let d = Decision { pair: false, ..decision.clone() };
                c.send_json(&Msg::Decision(d))?;
                ch = Some(c);
            }
        }
    }
}

/// What arrived, for the window to set up.
#[derive(Debug, Clone)]
pub struct Received {
    pub dir: PathBuf,
    pub manifest: crate::bundle::Manifest,
    pub choice: Choice,
    pub from: String,
    /// Nobody else takes the files away until they are set up.
    pub active: Option<Arc<Active>>,
}

pub(super) enum Stop {
    /// The connection dropped: the sender may come back.
    Cut(String),
    /// Something wrong with what was sent: the transfer ends.
    Fatal(String),
    /// Cancelled, here or there.
    Cancelled(String),
    /// A shared library's game that isn't given any more (family.rs).
    Shut(super::family::Shut),
}

/// The same games were sent once before by the same computer, and it was closed, or gave up, on the way: what arrived then is
/// this transfer's now, and nothing waits for the rest any more.
fn take_over(transfer: &str, key: &str, offer: &Offer, choice: &Choice) {
    // (what goes where in the bundle is as the games offered and those taken are. What they run on doesn't matter: some of it
    // may have come here in another way since, and each has its checksum for a name)
    let what = |o: &Offer, c: &Choice| (o.what.clone(), o.games.iter().map(|g| (g.id.clone(), g.kind.clone())).collect::<Vec<_>>(), c.games.clone());
    let same = |s: &Stored| s.transfer != transfer && s.key == key && what(&s.offer, &s.choice) == what(offer, choice);
    let mut old: Vec<Stored> = std::fs::read_dir(incoming_dir()).into_iter().flatten().flatten().filter_map(|e| stored(e.file_name().to_str()?)).filter(same).collect();
    old.sort_by_key(|s| std::cmp::Reverse(s.time));
    let to = incoming_dir().join(transfer);
    for s in old {
        let waited = WAITING.lock().unwrap().as_mut().is_some_and(|m| m.remove(&s.transfer).is_some());
        if !waited && ACTIVE.lock().unwrap().contains(&s.transfer) {
            continue;
        }
        cancelled(&s.transfer);
        let from = incoming_dir().join(&s.transfer);
        if !to.join("files").exists() && std::fs::create_dir_all(&to).is_ok() && std::fs::rename(from.join("files"), to.join("files")).is_ok() {
            let _ = std::fs::rename(from.join("done.log"), to.join("done.log"));
        }
        let _ = std::fs::remove_dir_all(from);
    }
}

/// What an earlier try left that isn't in this list of files.
fn sweep(st: &Staging, files: &[FileEntry]) {
    let listed: HashSet<&str> = files.iter().map(|f| f.p.as_str()).collect();
    for (p, name) in crate::bundle::files_in(&st.files()) {
        if !listed.contains(name.as_str()) {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn wait_for_sender(ctx: &Ctx, transfer: &str, name: &str, _hello: &mut Hello) -> Result<Channel, String> {
    ctx.step(t!("Waiting for {name} to come back", name = name));
    let (tx, rx): (Sender<Session>, Receiver<Session>) = std::sync::mpsc::channel();
    WAITING.lock().unwrap().get_or_insert_with(HashMap::new).insert(transfer.to_string(), tx);
    let start = Instant::now();
    let r = loop {
        if ctx.cancelled() {
            break Err(t!("Cancelled").to_string());
        }
        match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(mut s) => {
                s.ch.set_timeout(Duration::from_secs(60));
                break Ok(s.ch);
            }
            // (`take_over`)
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break Err(t!("Cancelled").to_string()),
            Err(_) if start.elapsed() > RESUME_WAIT => break Err(t!("{name} didn't come back", name = name)),
            Err(_) => {}
        }
    };
    if let Some(m) = WAITING.lock().unwrap().as_mut() {
        m.remove(transfer);
    }
    r
}

pub(super) fn receive_files(ctx: &Ctx, ch: &mut Channel, inc: &IncomingInfo, choice: &Choice, allowed: u64, dir: &Path)
                 -> Result<crate::bundle::Manifest, Stop> {
    let cut = |e: String| Stop::Cut(e);
    ch.send_json(&Msg::Ready).map_err(cut)?;
    ctx.step(t!("Receiving from {name}", name = inc.name));
    let (manifest, files) = loop {
        match ch.recv_json::<Msg>(proto::FILES_LIMIT).map_err(cut)? {
            Msg::Files { manifest, files } => break (*manifest, files),
            Msg::Wait => continue,
            Msg::Cancel { reason } => return Err(Stop::Cancelled(t!("{name} cancelled: {reason}", name = inc.name, reason = clean_title(&reason)))),
            Msg::Shut { why } => return Err(Stop::Shut(why)),
            _ => return Err(Stop::Fatal("a file list expected".into())),
        }
    };
    check_files(&files, &manifest, allowed, choice).map_err(Stop::Fatal)?;
    let total: u64 = files.iter().filter(|f| !f.d).map(|f| f.s).fold(0, u64::saturating_add);
    let mut st = Staging::load(dir.to_path_buf(), &files);
    sweep(&st, &files);
    for f in files.iter().filter(|f| f.d) {
        make_dirs(&st.files(), &f.p).map_err(Stop::Fatal)?;
    }
    let mut done_list = Vec::new();
    let mut partial = Vec::new();
    for (i, f) in files.iter().enumerate() {
        if f.d {
            continue;
        }
        if st.is_done(f) {
            done_list.push(i as u32);
        } else if let Ok(m) = std::fs::symlink_metadata(st.path(&f.p)) {
            if m.is_file() && m.len() > 0 && m.len() < f.s {
                partial.push((i as u32, m.len()));
            }
        }
    }
    let need: u64 = files.iter().filter(|f| !f.d && !st.is_done(f)).map(|f| f.s).fold(0, u64::saturating_add).saturating_sub(partial.iter().map(|(_, n)| *n).sum());
    if let Some(free) = free_space(dir) {
        let need = need.saturating_add(SPARE);
        if free < need {
            return Err(Stop::Fatal(t!("there isn't enough room on {name}: {size} needed, {free} free", name = super::shown_name(&crate::settings::Settings::load()),
                                      size = crate::util::human_size(need), free = crate::util::human_size(free))));
        }
    }
    let mut got: u64 = files.iter().filter(|f| !f.d && st.is_done(f)).map(|f| f.s).sum::<u64>()
        + partial.iter().map(|(_, n)| *n).sum::<u64>();
    ch.send_json(&Msg::Have { done: done_list, partial }).map_err(cut)?;
    let mut pace = Pace::new(got, t!("Receiving from {name}", name = inc.name));
    let mut open: Option<Open> = None;
    let mut bad: Vec<u32> = Vec::new();
    let mut rounds = 0;
    let mut last = Instant::now();
    let mut zbuf = Vec::with_capacity(CHUNK);
    let mut unpacker = zstd::bulk::Decompressor::new().map_err(|e| Stop::Fatal(e.to_string()))?;
    let mut stages = Stages::new(&files, &manifest, &choice.parts);
    loop {
        if ctx.cancelled() {
            let _ = ch.send_json(&Msg::Cancel { reason: t!("cancelled on the other computer").into() });
            return Err(Stop::Cancelled(t!("Cancelled").into()));
        }
        match ch.recv(proto::SMALL_LIMIT).map_err(cut)? {
            Frame::Data { compressed, bytes } => {
                let Some(o) = open.as_mut() else { return Err(Stop::Fatal("file contents outside a file".into())) };
                let data: &[u8] = if compressed {
                    zbuf.clear();
                    // (as many bytes as it has room for at most)
                    unpacker.decompress_to_buffer(&bytes, &mut zbuf).map_err(|_| Stop::Fatal("contents that don't decompress".into()))?;
                    &zbuf
                } else {
                    &bytes
                };
                let f = &files[o.i];
                if o.at + data.len() as u64 > f.s {
                    return Err(Stop::Fatal(t!("more of {file} than its size", file = f.p)));
                }
                o.f.write_all(data).map_err(|e| Stop::Fatal(format!("{}: {e}", f.p)))?;
                o.hash.update(data);
                o.at += data.len() as u64;
                got += data.len() as u64;
                if last.elapsed() > Duration::from_millis(250) {
                    last = Instant::now();
                    pace.far(ctx, got, total);
                }
            }
            Frame::Json(b) => {
                let msg: Msg = serde_json::from_slice(&b).map_err(|e| Stop::Fatal(format!("a message that can't be read: {e}")))?;
                match msg {
                    Msg::File { i, from } => {
                        let f = files.get(i as usize).filter(|f| !f.d).ok_or_else(|| Stop::Fatal(t!("The other computer sent something it shouldn't have").into()))?;
                        if open.is_some() || from > f.s {
                            return Err(Stop::Fatal("a file started twice".into()));
                        }
                        if let Some((what, n, of)) = stages.next(i as usize) {
                            pace.step(ctx, t!("Receiving from {name} ({n} of {of}): {what}", what, name = inc.name, n, of));
                        }
                        // what was there of it counted already: less, if it starts again nearer the start
                        let there = std::fs::symlink_metadata(st.path(&f.p)).map(|m| m.len()).unwrap_or(0);
                        let (file, hash) = open_for(&st, f, from).map_err(Stop::Fatal)?;
                        got = got.saturating_sub(there.saturating_sub(from));
                        open = Some(Open { i: i as usize, f: file, hash, at: from });
                    }
                    Msg::End { i, sha256 } => {
                        let o = open.take().filter(|o| o.i == i as usize).ok_or_else(|| Stop::Fatal(t!("The other computer sent something it shouldn't have").into()))?;
                        let f = &files[o.i];
                        let sum = hex(&o.hash.finalize());
                        if o.at != f.s || !sum.eq_ignore_ascii_case(&sha256) {
                            drop(o.f);
                            let _ = std::fs::remove_file(st.path(&f.p));
                            got = got.saturating_sub(o.at);
                            ctx.line(format!("{} didn't arrive right: asking for it again", f.p));
                            bad.push(i);
                            continue;
                        }
                        let _ = o.f.set_permissions(std::fs::Permissions::from_mode((f.m & 0o777) | 0o600));
                        let _ = o.f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(f.t.max(0) as u64));
                        drop(o.f);
                        st.mark(f).map_err(Stop::Fatal)?;
                    }
                    Msg::Done => {
                        if open.is_some() {
                            return Err(Stop::Fatal("done in the middle of a file".into()));
                        }
                        // everything listed there, or asked for again (once)
                        let missing: Vec<u32> = files.iter().enumerate().filter(|(_, f)| !f.d && !st.is_done(f))
                            .map(|(i, _)| i as u32).filter(|i| !bad.contains(i)).collect();
                        bad.extend(missing);
                        bad.sort();
                        bad.dedup();
                        if !bad.is_empty() && rounds >= 2 {
                            return Err(Stop::Fatal(tn!(bad.len(), "{n} file didn't arrive right", "{n} files didn't arrive right")));
                        }
                        ch.send_json(&Msg::Verify { bad: bad.clone() }).map_err(cut)?;
                        if bad.is_empty() {
                            ctx.progress(Some(1.0));
                            return Ok(manifest);
                        }
                        rounds += 1;
                        bad.clear();
                    }
                    Msg::Cancel { reason } => {
                        return Err(Stop::Cancelled(t!("{name} cancelled: {reason}", name = inc.name, reason = clean_title(&reason))));
                    }
                    Msg::Wait | Msg::Unknown => {}
                    Msg::Shut { why } => return Err(Stop::Shut(why)),
                    _ => return Err(Stop::Fatal("a message out of place".into())),
                }
            }
        }
    }
}

/// Set up what arrived (a job in the queue, as it changes the prefixes), then remove the transfer's folder.
pub fn install(ctx: &Ctx, rt: &crate::runtime::Runtime, r: Received) -> Result<String, String> {
    // what they run on first: then nothing has to be downloaded for them
    let new_wine = r.choice.parts.iter().any(|p| p.name == "wine-pogue");
    let not = parts::put(ctx, &r.dir.join("files").join(parts::DIR), &r.choice.parts);
    if !r.choice.parts.is_empty() {
        ctx.ui(crate::jobs::UiEvent::ThingsCame);
    }
    if r.choice.games.is_empty() {
        let _ = std::fs::remove_dir_all(&r.dir);
        let text = t!("In place now: {what}", what = parts::names(&r.choice.parts));
        return if not.is_empty() { Ok(text) } else { Err(not.join("\n")) };
    }
    let mut src = crate::bundle::DirSource { root: r.dir.join("files") };
    let mut games: Vec<(String, String)> = Vec::new();
    let mut saves_for = BTreeMap::new();
    let settings = crate::settings::Settings::load();
    let rt_now = crate::runtime::Runtime::current(&settings);
    let rt = if new_wine { &rt_now } else { rt };
    let apps = crate::apps::load(&rt_now).unwrap_or_default();
    let win = crate::wingames::load_all();
    for (id, want) in &r.choice.games {
        let Some(item) = r.manifest.games.iter().find(|g| &g.id == id) else { continue };
        let title = r.choice.titles.get(id).cloned().map(|t| clean_title(&t)).filter(|t| !t.is_empty()).unwrap_or_else(|| clean_title(&item.title));
        match want {
            Want::All => games.push((id.clone(), title)),
            Want::Saves => {
                let og = r.choice_offer_game(id);
                if let Some(here) = og.and_then(|g| here_as(&g, &apps, &win)) {
                    saves_for.insert(id.clone(), here);
                    games.push((id.clone(), title));
                }
            }
            Want::None => {}
        }
    }
    let set_up: Vec<String> = apps.iter().filter(|a| a.is_uwp()).map(|a| a.name.clone()).collect();
    let base = if r.choice.base.as_os_str().is_empty() { paths::games_dir() } else { r.choice.base.clone() };
    let target = crate::bundle::Target { base, saves: r.choice.saves, saves_for, ..Default::default() };
    let res = crate::bundle::import_from(ctx, rt, &r.manifest, &mut src, &games, r.choice.launcher, &set_up, &target);
    if res.is_ok() {
        let _ = std::fs::remove_dir_all(&r.dir);
    }
    res
}

impl Received {
    fn choice_offer_game(&self, id: &str) -> Option<proto::OfferGame> {
        let st = stored(self.dir.file_name()?.to_str()?)?;
        st.offer.games.into_iter().find(|g| g.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fe(p: &str, s: u64) -> FileEntry {
        FileEntry { p: p.into(), s, m: 0o644, t: 0, d: false }
    }

    #[test]
    fn file_lists_are_checked() {
        let m = crate::bundle::Manifest::default();
        let c = Choice::default();
        assert!(check_files(&[fe("folders/0/game.exe", 10), fe("games/x/icon.png", 5)], &m, 100, &c).is_ok());
        for bad in ["../x", "/etc/passwd", "folders/../../x", "elsewhere/x", "folders//x", "folders/0/a\0b"] {
            assert!(check_files(&[fe(bad, 1)], &m, 100, &c).is_err(), "{bad}");
        }
        // twice, or a file inside a file
        assert!(check_files(&[fe("games/a", 1), fe("games/a", 1)], &m, 100, &c).is_err());
        assert!(check_files(&[fe("games/a", 1), fe("games/a/b", 1)], &m, 100, &c).is_err());
        // far more than offered
        assert!(check_files(&[fe("games/a", 10 << 30)], &m, 100, &c).is_err());
        // a game not accepted
        let mut m2 = crate::bundle::Manifest::default();
        m2.games.push(crate::bundle::Item { id: "x".into(), ..Default::default() });
        assert!(check_files(&[], &m2, 100, &c).is_err());
        let c2 = Choice { games: vec![("x".into(), Want::All)], ..Default::default() };
        assert!(check_files(&[], &m2, 100, &c2).is_ok());
        // saves outside the user's folders, a game among Windows' files
        m2.games[0].saves.push(crate::bundle::Saves { place: "../../windows/system32".into(), ..Default::default() });
        assert!(check_files(&[], &m2, 100, &c2).is_err());
        m2.games[0].saves[0].place = "AppData/Roaming/Game".into();
        assert!(check_files(&[], &m2, 100, &c2).is_ok());
        m2.folders.push(crate::bundle::Folder { drive_c: Some("windows/system32".into()), ..Default::default() });
        assert!(check_files(&[], &m2, 100, &c2).is_err());
    }

    #[test]
    fn a_place_to_ask_is_taken_at_once() {
        let first = may_ask("test-one", "").unwrap();
        assert!(may_ask("test-one", "").is_none());
        let others: Vec<_> = ["test-two", "test-three"].iter().map(|id| may_ask(id, "").unwrap()).collect();
        assert!(may_ask("test-four", "").is_none());
        drop(first);
        assert!(may_ask("test-four", "").is_some());
        drop(others);
    }

    #[test]
    fn pictures_are_checked() {
        let mut png = Vec::new();
        image::RgbaImage::new(16, 16).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert!(icon(&hex(&png)).is_some());
        let mut big = Vec::new();
        image::RgbaImage::new(2000, 10).write_to(&mut std::io::Cursor::new(&mut big), image::ImageFormat::Png).unwrap();
        assert!(icon(&hex(&big)).is_none());
        assert!(icon("zz").is_none());
        assert!(icon(&hex(b"not a png")).is_none());
    }
}
