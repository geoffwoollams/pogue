//! Finding other Pogues: mDNS (`_pogue._tcp.local.`, with the identity's fingerprint, the computer's name and the
//! protocol version in its TXT record), and a small UDP broadcast every few seconds for networks that drop multicast.
//! Only local addresses are listened to; Pogues found by their broadcasts are forgotten when they stop.
use super::{clean_name, Event, Peer, BROADCAST_PORT};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SERVICE: &str = "_pogue._tcp.local.";
/// A Pogue found only by broadcasts is forgotten this long after its last.
const BROADCAST_TTL: Duration = Duration::from_secs(40);
const BROADCAST_EVERY: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Announce {
    pogue: u32,
    id: String,
    name: String,
    port: u16,
    v: String,
    /// Somebody plays here and shows it, and whether games can be sent here (unless said, as Pogues from before it was).
    player: bool,
    #[serde(default = "yes")]
    offers: bool,
    /// In arcade mode: only computers that are too see its player.
    arcade: bool,
    /// Sent to this computer alone, by one its broadcasts may not reach: answered with the same.
    ask: bool,
}

fn yes() -> bool {
    true
}

/// What this Pogue says of itself.
#[derive(Clone, Copy)]
pub struct Shown {
    pub offers: bool,
    pub player: bool,
    /// Neither, but the computers connected with this one find it (family.rs).
    pub family: bool,
}

pub struct Discovery {
    mdns: Option<mdns_sd::ServiceDaemon>,
}

impl Discovery {
    pub fn start(fingerprint: &str, name: &str, port: Option<u16>, shown: Shown, peers: Arc<Mutex<Vec<Peer>>>, stop: Arc<AtomicBool>,
                 events: Sender<Event>, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Discovery, String> {
        let me = fingerprint.to_string();
        let changed = {
            let (events, wake) = (events.clone(), wake.clone());
            Arc::new(move || {
                let _ = events.send(Event::Peers);
                wake();
            })
        };
        let mdns = match mdns_sd::ServiceDaemon::new() {
            Ok(d) => {
                if let Some(port) = port {
                    let host = format!("pogue-{}.local.", &me[..12]);
                    let props = [("id", me.as_str()), ("name", name), ("v", &super::proto::PROTOCOL.to_string()),
                                 ("pogue", crate::selfinstall::VERSION), ("player", if shown.player { "1" } else { "0" }),
                                 ("offers", if shown.offers { "1" } else { "0" }), ("arcade", if crate::arcade::is_on() { "1" } else { "0" })];
                    // an instance name unique on the network: the computer's name and the start of the fingerprint
                    let instance = format!("{} ({})", name, &me[..8]);
                    match mdns_sd::ServiceInfo::new(SERVICE, &instance, &host, "", port, &props[..]) {
                        Ok(info) => {
                            if let Err(e) = d.register(info.enable_addr_auto()) {
                                eprintln!("pogue: mDNS: couldn't announce: {e}");
                            }
                        }
                        Err(e) => eprintln!("pogue: mDNS: {e}"),
                    }
                }
                match d.browse(SERVICE) {
                    Ok(rx) => {
                        let (peers, me, changed, stop) = (peers.clone(), me.clone(), changed.clone(), stop.clone());
                        std::thread::Builder::new().name("mdns".into()).spawn(move || {
                            while !stop.load(Ordering::SeqCst) {
                                // (it ends with the daemon, at once)
                                let ev = match rx.recv_timeout(Duration::from_secs(60)) {
                                    Ok(ev) => ev,
                                    Err(_) if rx.is_disconnected() => break,
                                    Err(_) => continue,
                                };
                                match ev {
                                    mdns_sd::ServiceEvent::ServiceResolved(s) => {
                                        let id = s.txt_properties.get_property_val_str("id").unwrap_or("").to_string();
                                        let name = clean_name(s.txt_properties.get_property_val_str("name").unwrap_or(""));
                                        let v = clean_name(s.txt_properties.get_property_val_str("pogue").unwrap_or(""));
                                        let addrs: Vec<SocketAddr> = s.addresses.iter().filter(|a| super::reach::near(a.to_ip_addr())).map(|a| at(a, s.port)).collect();
                                        if valid_id(&id) && id != me && !addrs.is_empty() {
                                            let says = |k| s.txt_properties.get_property_val_str(k).map(|v| v == "1");
                                            let new = found(&peers, Peer { id, name, addrs, pogue: v, seen: Instant::now(), mdns: true,
                                                                 player: says("player").unwrap_or(false), offers: says("offers").unwrap_or(true),
                                                                 arcade: says("arcade").unwrap_or(false) });
                                            if new {
                                                changed();
                                            }
                                        }
                                    }
                                    mdns_sd::ServiceEvent::ServiceRemoved(_, full) => {
                                        // the fullname has the start of the fingerprint in brackets
                                        let gone = full.rsplit_once('(').map(|(_, r)| r.chars().take(8).collect::<String>()).unwrap_or_default();
                                        if gone.len() == 8 {
                                            peers.lock().unwrap().retain(|p| !(p.mdns && p.id.starts_with(&gone)));
                                            changed();
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }).ok();
                    }
                    Err(e) => eprintln!("pogue: mDNS: couldn't look for others: {e}"),
                }
                Some(d)
            }
            Err(e) => {
                eprintln!("pogue: mDNS: {e}");
                None
            }
        };
        broadcast(me, name.to_string(), port, shown, peers, stop, changed);
        Ok(Discovery { mdns })
    }

    pub fn stop(self) {
        if let Some(d) = self.mdns {
            let _ = d.shutdown();
        }
        // the one who listens for broadcasts hears that it is over, and lets go of the port
        if let Ok(s) = UdpSocket::bind("127.0.0.1:0") {
            let _ = s.send_to(b"", SocketAddr::from(([127, 0, 0, 1], BROADCAST_PORT)));
        }
    }
}

/// Where a Pogue is. (An address of a single cable or network says nothing without the interface it is on.)
fn at(a: &mdns_sd::ScopedIp, port: u16) -> SocketAddr {
    match a {
        mdns_sd::ScopedIp::V6(v) if v.addr().segments()[0] & 0xffc0 == 0xfe80 => std::net::SocketAddrV6::new(*v.addr(), port, 0, v.scope_id().index).into(),
        a => SocketAddr::new(a.to_ip_addr(), port),
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// A Pogue found (again): its addresses and name brought up to date. Whether anything but the time is new.
fn found(peers: &Mutex<Vec<Peer>>, p: Peer) -> bool {
    let mut list = peers.lock().unwrap();
    match list.iter_mut().find(|x| x.id == p.id) {
        Some(x) => {
            let says = |x: &Peer| (x.addrs.clone(), x.name.clone(), x.pogue.clone(), x.player, x.offers, x.arcade, x.mdns);
            let before = says(x);
            for a in &p.addrs {
                if !x.addrs.contains(a) {
                    x.addrs.insert(0, *a);
                }
            }
            x.addrs.truncate(8);
            if !p.name.is_empty() {
                x.name = p.name;
            }
            if !p.pogue.is_empty() {
                x.pogue = p.pogue;
            }
            x.seen = p.seen;
            x.player = p.player;
            x.offers = p.offers;
            x.arcade = p.arcade;
            x.mdns |= p.mdns;
            says(x) != before
        }
        None => {
            let room = list.len() < 64;
            if room {
                list.push(p);
            }
            room
        }
    }
}

/// The broadcast addresses of this computer's networks (IPv4), and 255.255.255.255.
fn broadcast_addrs() -> Vec<Ipv4Addr> {
    let mut out = vec![Ipv4Addr::BROADCAST];
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return out;
        }
        let mut p = ifap;
        while !p.is_null() {
            let ifa = &*p;
            if !ifa.ifa_addr.is_null() && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET && ifa.ifa_flags & libc::IFF_BROADCAST as u32 != 0
                && !ifa.ifa_ifu.is_null() {
                let b = &*(ifa.ifa_ifu as *const libc::sockaddr_in);
                let ip = Ipv4Addr::from(u32::from_be(b.sin_addr.s_addr));
                if !out.contains(&ip) {
                    out.push(ip);
                }
            }
            p = ifa.ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    out
}

fn broadcast(me: String, name: String, port: Option<u16>, shown: Shown, peers: Arc<Mutex<Vec<Peer>>>, stop: Arc<AtomicBool>,
             changed: Arc<dyn Fn() + Send + Sync>) {
    let sock = match UdpSocket::bind(SocketAddr::from(([0, 0, 0, 0], BROADCAST_PORT))).or_else(|_| UdpSocket::bind("0.0.0.0:0")) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("pogue: broadcast: {e}");
            return;
        }
    };
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(BROADCAST_EVERY));
    let listening = sock.local_addr().map(|a| a.port() == BROADCAST_PORT).unwrap_or(false);
    let me2 = me.clone();
    let send = sock.try_clone().ok();
    let announce = move |ask: bool| Announce { pogue: super::proto::PROTOCOL, id: me2.clone(), name: name.clone(), port: port.unwrap_or(0),
                                               v: crate::selfinstall::VERSION.into(), player: shown.player, offers: shown.offers, arcade: crate::arcade::is_on(), ask };
    let msg = serde_json::to_vec(&announce(false)).unwrap_or_default();
    // (those a broadcast doesn't reach, one by one)
    if let Some(s) = send.as_ref().and_then(|s| s.try_clone().ok()) {
        let msg = serde_json::to_vec(&announce(true)).unwrap_or_default();
        super::reach::start(stop.clone(), move |ip| {
            if port.is_some() && ip.is_ipv4() {
                let _ = s.send_to(&msg, SocketAddr::from((ip, BROADCAST_PORT)));
            }
        });
    }
    std::thread::Builder::new().name("pogue-broadcast".into()).spawn(move || {
        let mut answered: std::collections::HashMap<IpAddr, Instant> = Default::default();
        let mut last = Instant::now() - BROADCAST_EVERY;
        let mut buf = [0u8; 1500];
        while !stop.load(Ordering::SeqCst) {
            if port.is_some() && last.elapsed() >= BROADCAST_EVERY {
                last = Instant::now();
                if let Some(s) = &send {
                    for b in broadcast_addrs() {
                        let _ = s.send_to(&msg, SocketAddr::from((b, BROADCAST_PORT)));
                    }
                }
            }
            if listening {
                if let Ok((n, from)) = sock.recv_from(&mut buf) {
                    if !super::reach::near(from.ip()) {
                        continue;
                    }
                    if let Ok(a) = serde_json::from_slice::<Announce>(&buf[..n]) {
                        if a.pogue >= 1 && valid_id(&a.id) && a.id != me && a.port != 0 {
                            let new = found(&peers, Peer { id: a.id, name: clean_name(&a.name), addrs: vec![SocketAddr::new(from.ip(), a.port)],
                                                 pogue: clean_name(&a.v), seen: Instant::now(), mdns: false, player: a.player, offers: a.offers, arcade: a.arcade });
                            answered.retain(|_, t| t.elapsed() < Duration::from_secs(5));
                            if a.ask && port.is_some() && answered.len() < 256 && !answered.contains_key(&from.ip()) {
                                answered.insert(from.ip(), Instant::now());
                                if let Some(s) = &send {
                                    let _ = s.send_to(&msg, SocketAddr::new(from.ip(), BROADCAST_PORT));
                                }
                            }
                            if new {
                                changed();
                            }
                        }
                    }
                }
            } else {
                std::thread::sleep(Duration::from_secs(1));
            }
            // those found only by broadcast that went quiet
            let mut list = peers.lock().unwrap();
            let before = list.len();
            list.retain(|p| p.mdns || p.seen.elapsed() < BROADCAST_TTL);
            if list.len() != before {
                drop(list);
                changed();
            }
        }
    }).ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_announcement_is_no_news() {
        let peers = Mutex::new(Vec::new());
        let peer = |name: &str, last: u8, seen| Peer { id: "ab".into(), name: name.into(), addrs: vec![SocketAddr::from(([192, 0, 2, last], 47624))], pogue: "1".into(),
                                                       seen, mdns: false, player: false, offers: true, arcade: false };
        let now = Instant::now();
        assert!(found(&peers, peer("One", 1, now)));
        let later = now + Duration::from_secs(5);
        assert!(!found(&peers, peer("One", 1, later)));
        assert_eq!(peers.lock().unwrap()[0].seen, later);
        assert!(found(&peers, peer("Two", 1, later)));
        assert!(found(&peers, peer("Two", 2, later)));
        assert!(!found(&peers, peer("Two", 1, later)));
    }
}
