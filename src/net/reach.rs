//! Pogues beyond this network's broadcasts: over VPNs that carry none (Tailscale's devices, tunnels to a small network),
//! and the computers the player named for playing over the network. They are greeted one by one, with what is otherwise
//! broadcast. Also which addresses Pogue answers at all: those of these, and of the networks this computer is on.
use super::is_local;
use std::collections::{BTreeSet, HashMap};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

/// The most addresses of a tunnel's network that are greeted one by one, those greeted as often as named computers, and
/// how many a second.
const SWEEP: u32 = 1024;
const FEW: u32 = 16;
const A_SECOND: u32 = 200;
/// The most devices and names, and of Tailscale's answer.
const MOST: usize = 1024;
const STATUS_BYTES: u64 = 16 << 20;
const OFTEN: Duration = Duration::from_secs(15);
const SELDOM: Duration = Duration::from_secs(300);

/// First address and mask.
type Range = (u32, u32);

#[derive(Default, Clone, PartialEq, Debug)]
struct Known {
    /// Named by the player, and Tailscale's devices.
    each: BTreeSet<IpAddr>,
    /// Networks through a tunnel, and those this computer has an address in.
    tunnels: BTreeSet<Range>,
    own: BTreeSet<Range>,
    own6: BTreeSet<(u128, u128)>,
}

static KNOWN: RwLock<Option<Known>> = RwLock::new(None);

/// Whether Pogue talks to this address: one on a local network, one this computer shares a network with, or one the
/// player named.
pub fn near(ip: IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(v) => v.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        _ => ip,
    };
    is_local(ip) || KNOWN.read().unwrap().as_ref().is_some_and(|k| k.has(ip))
}

impl Known {
    fn has(&self, ip: IpAddr) -> bool {
        self.each.contains(&ip) || match ip {
            IpAddr::V4(v) => self.tunnels.iter().chain(&self.own).any(|(first, mask)| u32::from(v) & mask == *first),
            IpAddr::V6(v) => self.own6.iter().any(|(first, mask)| u128::from(v) & mask == *first),
        }
    }
}

/// This computer's networks: (its networks, those of IPv6, the names of interfaces that carry no broadcasts).
fn interfaces() -> (BTreeSet<Range>, BTreeSet<(u128, u128)>, BTreeSet<String>) {
    let (mut own, mut own6, mut silent) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    unsafe {
        let mut all: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut all) != 0 {
            return (own, own6, silent);
        }
        let mut p = all;
        while !p.is_null() {
            let i = &*p;
            p = i.ifa_next;
            let up = i.ifa_flags & libc::IFF_UP as u32 != 0;
            if !up || i.ifa_flags & libc::IFF_LOOPBACK as u32 != 0 {
                continue;
            }
            if i.ifa_flags & libc::IFF_BROADCAST as u32 == 0 {
                silent.insert(std::ffi::CStr::from_ptr(i.ifa_name).to_string_lossy().to_string());
            }
            if i.ifa_addr.is_null() || i.ifa_netmask.is_null() {
                continue;
            }
            match (*i.ifa_addr).sa_family as i32 {
                libc::AF_INET => {
                    let a = u32::from_be((*(i.ifa_addr as *const libc::sockaddr_in)).sin_addr.s_addr);
                    let m = u32::from_be((*(i.ifa_netmask as *const libc::sockaddr_in)).sin_addr.s_addr);
                    // (never a whole half of the internet)
                    if m.leading_ones() >= 16 {
                        own.insert((a & m, m));
                    }
                }
                libc::AF_INET6 => {
                    let a = u128::from_be_bytes((*(i.ifa_addr as *const libc::sockaddr_in6)).sin6_addr.s6_addr);
                    let m = u128::from_be_bytes((*(i.ifa_netmask as *const libc::sockaddr_in6)).sin6_addr.s6_addr);
                    if m.leading_ones() >= 48 {
                        own6.insert((a & m, m));
                    }
                }
                _ => {}
            }
        }
        libc::freeifaddrs(all);
    }
    (own, own6, silent)
}

/// The networks routed through these interfaces, from /proc/net/route: those small enough to greet everybody in them.
fn routes(text: &str, through: &BTreeSet<String>) -> BTreeSet<Range> {
    text.lines().skip(1).filter_map(|l| {
        let c: Vec<&str> = l.split_whitespace().collect();
        let hex = |i: usize| c.get(i).and_then(|v| u32::from_str_radix(v, 16).ok()).map(u32::from_be);
        let (first, mask) = (hex(1)?, hex(7)?);
        (through.contains(*c.first()?) && u32::MAX - mask < SWEEP && first != 0).then_some((first & mask, mask))
    }).collect()
}

/// The devices of Tailscale's network that are there now, from its answer.
fn devices(status: &serde_json::Value) -> BTreeSet<IpAddr> {
    let Some(peers) = status["Peer"].as_object() else { return BTreeSet::new() };
    peers.values().filter(|p| p["Online"].as_bool() == Some(true))
        .flat_map(|p| p["TailscaleIPs"].as_array().into_iter().flatten().filter_map(|a| a.as_str()?.parse::<IpAddr>().ok()))
        .take(MOST).collect()
}

fn tailscale() -> BTreeSet<IpAddr> {
    let ask = || -> Option<serde_json::Value> {
        let mut s = std::os::unix::net::UnixStream::connect("/run/tailscale/tailscaled.sock").ok()?;
        s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        s.write_all(b"GET /localapi/v0/status HTTP/1.0\r\nHost: local-tailscaled.sock\r\n\r\n").ok()?;
        let mut said = Vec::new();
        s.take(STATUS_BYTES).read_to_end(&mut said).ok()?;
        let body = said.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
        serde_json::from_slice(&said[body..]).ok()
    };
    ask().map(|v| devices(&v)).unwrap_or_default()
}

/// The addresses of the computers the player named (a port there is a game's, not Pogue's).
fn named(list: &str) -> BTreeSet<IpAddr> {
    let Ok(list) = crate::instances::peers(list) else { return BTreeSet::new() };
    list.split(',').filter(|n| !n.is_empty()).take(64).flat_map(|n| {
        let host = n.split(':').next().unwrap_or(n).to_string();
        (host, 0u16).to_socket_addrs().map(|a| a.map(|a| a.ip()).collect::<Vec<_>>()).unwrap_or_default()
    }).take(MOST).collect()
}

fn look() -> Known {
    let (own, own6, silent) = interfaces();
    let tunnels = routes(&std::fs::read_to_string("/proc/net/route").unwrap_or_default(), &silent);
    let mut each = named(&crate::settings::Settings::load().lan_peers);
    each.extend(tailscale());
    Known { each, tunnels, own, own6 }
}

/// Greet everybody who doesn't hear the broadcasts, now and then, until `stop`. Nothing is sent when there is nobody
/// (`greet` is given an address).
pub fn start(stop: Arc<AtomicBool>, greet: impl Fn(IpAddr) + Send + 'static) {
    let _ = std::thread::Builder::new().name("pogue-reach".into()).spawn(move || {
        let mut swept: HashMap<Range, Instant> = HashMap::new();
        while !stop.load(Ordering::SeqCst) {
            let k = look();
            *KNOWN.write().unwrap() = Some(k.clone());
            for ip in &k.each {
                greet(*ip);
            }
            for r in &k.tunnels {
                let size = u32::MAX - r.1 + 1;
                let due = if size <= FEW { OFTEN } else { SELDOM };
                if swept.get(r).is_some_and(|t| t.elapsed() < due) {
                    continue;
                }
                swept.insert(*r, Instant::now());
                for n in 0..size {
                    greet(IpAddr::V4(Ipv4Addr::from(r.0 + n)));
                    if n % 20 == 19 {
                        std::thread::sleep(Duration::from_millis(20_000 / A_SECOND as u64));
                    }
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                }
            }
            for _ in 0..OFTEN.as_secs() / 5 {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tunnels_to_small_networks_are_found() {
        let text = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n\
                    eth0\t00000000\t0100A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
                    wg0\t0005630A\t00000000\t0001\t0\t0\t0\t00FFFFFF\t0\t0\t0\n\
                    wg0\t0000640A\t00000000\t0001\t0\t0\t0\t0000FFFF\t0\t0\t0\n\
                    eth0\t0000A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\n";
        let r = routes(text, &["wg0".to_string()].into());
        assert_eq!(r, [(u32::from(Ipv4Addr::new(10, 99, 5, 0)), 0xffff_ff00)].into());
        let k = Known { tunnels: r, ..Default::default() };
        assert!(k.has("10.99.5.7".parse().unwrap()) && !k.has("10.99.6.7".parse().unwrap()));
    }

    #[test]
    fn only_devices_that_are_there() {
        let v = serde_json::json!({"Peer": {"a": {"Online": true, "TailscaleIPs": ["100.64.0.2", "fd7a::2"]},
                                            "b": {"Online": false, "TailscaleIPs": ["100.64.0.3"]}, "c": {"Online": true, "TailscaleIPs": [3, "x"]}}});
        assert_eq!(devices(&v), ["100.64.0.2".parse().unwrap(), "fd7a::2".parse().unwrap()].into());
        assert!(devices(&serde_json::json!([1])).is_empty());
        assert!(!near("100.64.0.2".parse().unwrap()) && !near("8.8.8.8".parse().unwrap()));
    }
}
