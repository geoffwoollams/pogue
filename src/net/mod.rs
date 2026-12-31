//! Sending games to other Pogues on the local network ("Send to another Pogue").
//!
//! While Pogue is open (and Settings, Network allows it) it announces itself on the network, over mDNS
//! (`_pogue._tcp`) and a UDP broadcast for networks that drop multicast, and listens for other Pogues on TCP. Others
//! are listed by their computer's name. A transfer is offered with nothing but the games' names, kinds, sizes and
//! small pictures; the receiving Pogue asks its player, and reads nothing more until they accept. The first time a
//! computer sends, the player there reads a pairing code to the sender's (pair.rs), unless it was trusted for good.
//! Everything is encrypted (wire.rs) and every file checked against its SHA-256 before the games are set up from it
//! (bundle.rs, as a .pogue bundle's). What's said is in proto.rs. Computers connected with each other once (family.rs) see
//! each other's libraries and get games from them without anybody being asked.
pub mod discover;
pub mod family;
pub mod identity;
pub mod ignore;
pub mod pair;
pub mod proto;
pub mod lobby;
pub mod parts;
pub mod reach;
pub mod receive;
pub mod send;
pub mod signed;
pub mod source;
pub mod wire;
#[cfg(debug_assertions)]
pub mod cli;

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The TCP port Pogue listens on, when it's free (else any: discovery says which).
pub const PORT: u16 = 47624;
/// The UDP port of the broadcast announcements.
pub const BROADCAST_PORT: u16 = 47625;

/// Those, and what tells Pogues from others. PogueDev has ones of its own, so that no Pogue finds or understands it, unless that
/// is switched on (dev.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ways {
    pub port: u16,
    pub broadcast: u16,
    pub service: &'static str,
    pub prologue: &'static [u8],
}

const POGUES: Ways = Ways { port: PORT, broadcast: BROADCAST_PORT, service: "_pogue._tcp.local.", prologue: b"pogue-net/1" };

pub fn ways() -> Ways {
    #[cfg(feature = "dev")]
    if !crate::dev::on_network() {
        return Ways { port: PORT + 10, broadcast: BROADCAST_PORT + 10, service: "_poguedev._tcp.local.", prologue: b"poguedev-net/1" };
    }
    POGUES
}

/// Another Pogue on the network.
#[derive(Clone, Debug)]
pub struct Peer {
    /// Its identity key's fingerprint.
    pub id: String,
    pub name: String,
    pub addrs: Vec<SocketAddr>,
    pub pogue: String,
    pub seen: Instant,
    /// Found by mDNS (kept until it says it's gone), else by its broadcasts (kept while they come).
    pub mdns: bool,
    /// Its player is shown to others (lobby.rs), and games can be sent to it.
    pub player: bool,
    pub offers: bool,
    /// It is in arcade mode.
    pub arcade: bool,
}

/// A name from the network, made safe to show: no control characters, at most 64 characters.
pub fn clean_name(s: &str) -> String {
    let t: String = s.chars().filter(|c| !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(64).collect();
    t.trim().to_string()
}

/// A title from the network, made safe to show.
pub fn clean_title(s: &str) -> String {
    let t: String = s.chars().filter(|c| !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(200).collect();
    t.trim().to_string()
}

/// This computer's name: the one set in Settings, else its host name.
pub fn computer_name(settings: &crate::settings::Settings) -> String {
    let set = clean_name(&settings.network_name);
    if !set.is_empty() {
        return set;
    }
    let mut buf = [0u8; 256];
    let host = if unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) } == 0 {
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).to_string()
    } else {
        String::new()
    };
    let host = clean_name(host.split('.').next().unwrap_or(""));
    if host.is_empty() { "Pogue".into() } else { host }
}

/// The name others see: the computer's where games can be sent to it, else its player's alone.
pub fn shown_name(settings: &crate::settings::Settings) -> String {
    // (visitors come and go)
    if crate::arcade::is_on() {
        return clean_name(&crate::arcade::Config::load().called());
    }
    if settings.network_visible { computer_name(settings) } else { lobby::player_name(settings) }
}

/// How a transfer comes along: what is under way, how far it is, and the time that is left.
pub(super) struct Pace {
    step: String,
    begun: std::time::Instant,
    /// Bytes that were there already then.
    from: u64,
    said: std::time::Instant,
}

impl Pace {
    fn new(from: u64, step: String) -> Pace {
        let now = std::time::Instant::now();
        Pace { step, begun: now, from, said: now }
    }
    fn step(&mut self, ctx: &crate::jobs::Ctx, step: String) {
        ctx.step(step.as_str());
        self.step = step;
    }
    fn far(&mut self, ctx: &crate::jobs::Ctx, done: u64, total: u64) {
        ctx.progress(Some((done as f64 / total.max(1) as f64).min(1.0) as f32));
        let (since, came) = (self.begun.elapsed().as_secs_f64(), done.saturating_sub(self.from));
        if since > 5.0 && came > 0 && self.said.elapsed().as_secs() >= 2 {
            self.said = std::time::Instant::now();
            let left = total.saturating_sub(done) as f64 * since / came as f64;
            ctx.step_now(format!("{} · {}", self.step, crate::ui::time_left(left as u64)));
        }
    }
}

/// Whether an address is on a local network: a private, link-local or loopback one (see reach.rs for those besides).
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local() || v.is_loopback(),
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return is_local(IpAddr::V4(v4));
            }
            let seg = v.segments()[0];
            v.is_loopback() || (seg & 0xfe00) == 0xfc00 || (seg & 0xffc0) == 0xfe80
        }
    }
}

/// What the network side tells the window.
pub enum Event {
    /// The Pogues found changed.
    Peers,
    /// A transfer offered: the player is asked.
    Offer(Box<receive::Incoming>),
    /// A transfer cut off is being taken up again (accepted before): carried on without asking.
    Resume(Box<receive::Incoming>),
    /// An offer went away before it was answered (the sender cancelled, or the connection dropped).
    OfferGone(String),
    /// Another computer wants to be connected with this one: the player is asked.
    Connect(family::Asked),
    /// It went away before it was answered.
    ConnectGone(String),
}

/// The network side: the listener and discovery, while running.
pub struct Service {
    pub id: identity::Identity,
    pub peers: Arc<Mutex<Vec<Peer>>>,
    pub events: std::sync::mpsc::Receiver<Event>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    discovery: Option<discover::Discovery>,
    pub port: u16,
    pub error: Option<String>,
}

impl Service {
    /// Start listening and announcing what is `shown`, or only looking for others.
    pub fn start(name: &str, shown: discover::Shown, hub: &Arc<lobby::Hub>, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Service, String> {
        let id = identity::Identity::load()?;
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let peers = Arc::new(Mutex::new(Vec::new()));
        let mut port = 0;
        hub.connected(id.clone(), peers.clone(), wake.clone());
        // (what an earlier run packed for others goes too, after a while)
        drop(crate::given::uses_packed());
        let mut error = None;
        if shown.seen() {
            match receive::listen(id.clone(), hub.clone(), stop.clone(), tx.clone(), wake.clone()) {
                Ok(p) => port = p,
                Err(e) => error = Some(e),
            }
        }
        if shown.gives && port != 0 {
            source::begin(stop.clone());
        }
        let discovery = discover::Discovery::start(&id.fingerprint(), name, (port != 0).then_some(port), shown, peers.clone(), stop.clone(),
                                                   tx, wake).map_err(|e| error.get_or_insert(e).clone()).ok();
        Ok(Service { id, peers, events: rx, stop, discovery, port, error })
    }

    /// The Pogues found, by name.
    pub fn peers(&self) -> Vec<Peer> {
        let mut v = self.peers.lock().unwrap().clone();
        v.sort_by_key(|p| p.name.to_lowercase());
        v
    }

    pub fn stop(&mut self) {
        if !self.stop.swap(true, std::sync::atomic::Ordering::SeqCst) {
            source::end();
        }
        if let Some(d) = self.discovery.take() {
            d.stop();
        }
        // wake the listener so it sees it's to stop
        if self.port != 0 {
            let _ = std::net::TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(300));
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Seconds since 1970.
pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pogue_dev_is_on_its_own() {
        let w = ways();
        assert_eq!(w == POGUES, !crate::paths::DEV);
        assert_eq!((POGUES.port, POGUES.broadcast, POGUES.service, POGUES.prologue), (PORT, BROADCAST_PORT, "_pogue._tcp.local.", &b"pogue-net/1"[..]));
        if crate::paths::DEV {
            let all = [POGUES.port, POGUES.broadcast];
            assert!(!all.contains(&w.port) && !all.contains(&w.broadcast) && w.service != POGUES.service && w.prologue != POGUES.prologue);
        }
    }

    #[test]
    fn only_local_networks() {
        for a in ["192.168.1.5", "10.0.0.2", "172.16.4.1", "169.254.3.3", "127.0.0.1", "fe80::1", "fd00::5", "::1", "::ffff:192.168.0.2"] {
            assert!(is_local(a.parse().unwrap()), "{a}");
        }
        for a in ["8.8.8.8", "100.64.0.1", "2001:db8::1", "::ffff:1.1.1.1", "172.32.0.1"] {
            assert!(!is_local(a.parse().unwrap()), "{a}");
        }
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Desk\u{202e}top\n "), "Desktop");
        assert_eq!(clean_name(&"x".repeat(100)).len(), 64);
    }
}
