//! Finding other Pogues: mDNS (`_pogue._tcp.local.`, with the identity's fingerprint, the computer's name and the
//! protocol version in its TXT record), and a small UDP broadcast every few seconds for networks that drop multicast.
//! Only local addresses are listened to; Pogues found by their broadcasts are forgotten when they stop.
use super::{clean_name, is_local, Event, Peer, BROADCAST_PORT};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SERVICE: &str = "_pogue._tcp.local.";
/// A Pogue found only by broadcasts is forgotten this long after its last.
const BROADCAST_TTL: Duration = Duration::from_secs(20);
const BROADCAST_EVERY: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Announce {
    pogue: u32,
    id: String,
    name: String,
    port: u16,
    v: String,
}

pub struct Discovery {
    mdns: Option<mdns_sd::ServiceDaemon>,
}

impl Discovery {
    pub fn start(fingerprint: &str, name: &str, port: Option<u16>, peers: Arc<Mutex<Vec<Peer>>>, stop: Arc<AtomicBool>,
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
                                 ("pogue", crate::selfinstall::VERSION)];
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
                                let Ok(ev) = rx.recv_timeout(Duration::from_secs(1)) else { continue };
                                match ev {
                                    mdns_sd::ServiceEvent::ServiceResolved(s) => {
                                        let id = s.txt_properties.get_property_val_str("id").unwrap_or("").to_string();
                                        let name = clean_name(s.txt_properties.get_property_val_str("name").unwrap_or(""));
                                        let v = clean_name(s.txt_properties.get_property_val_str("pogue").unwrap_or(""));
                                        let addrs: Vec<SocketAddr> = s.addresses.iter().map(|a| a.to_ip_addr()).filter(|ip| is_local(*ip))
                                            .map(|ip| SocketAddr::new(ip, s.port)).collect();
                                        if valid_id(&id) && id != me && !addrs.is_empty() {
                                            found(&peers, Peer { id, name, addrs, pogue: v, seen: Instant::now(), mdns: true });
                                            changed();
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
        broadcast(me, name.to_string(), port, peers, stop, changed);
        Ok(Discovery { mdns })
    }

    pub fn stop(self) {
        if let Some(d) = self.mdns {
            let _ = d.shutdown();
        }
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// A Pogue found (again): its addresses and name brought up to date.
fn found(peers: &Mutex<Vec<Peer>>, p: Peer) {
    let mut list = peers.lock().unwrap();
    match list.iter_mut().find(|x| x.id == p.id) {
        Some(x) => {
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
            x.mdns |= p.mdns;
        }
        None => {
            if list.len() < 64 {
                list.push(p);
            }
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

fn broadcast(me: String, name: String, port: Option<u16>, peers: Arc<Mutex<Vec<Peer>>>, stop: Arc<AtomicBool>,
             changed: Arc<dyn Fn() + Send + Sync>) {
    let sock = match UdpSocket::bind(SocketAddr::from(([0, 0, 0, 0], BROADCAST_PORT))).or_else(|_| UdpSocket::bind("0.0.0.0:0")) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("pogue: broadcast: {e}");
            return;
        }
    };
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(1)));
    let listening = sock.local_addr().map(|a| a.port() == BROADCAST_PORT).unwrap_or(false);
    let me2 = me.clone();
    let send = sock.try_clone().ok();
    std::thread::Builder::new().name("pogue-broadcast".into()).spawn(move || {
        let msg = serde_json::to_vec(&Announce { pogue: super::proto::PROTOCOL, id: me2, name, port: port.unwrap_or(0),
                                                 v: crate::selfinstall::VERSION.into() }).unwrap_or_default();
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
                    if !is_local(from.ip()) {
                        continue;
                    }
                    if let Ok(a) = serde_json::from_slice::<Announce>(&buf[..n]) {
                        if a.pogue >= 1 && valid_id(&a.id) && a.id != me && a.port != 0 {
                            found(&peers, Peer { id: a.id, name: clean_name(&a.name), addrs: vec![SocketAddr::new(from.ip(), a.port)],
                                                 pogue: clean_name(&a.v), seen: Instant::now(), mdns: false });
                            changed();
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
    let _ = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
}
