//! "Internet only, no local": what is on the internet, and what is this computer's or in a network it is in.
//!
//! An address is on the internet when it is a public one and the kernel sends it the default way: the route it finds is 0.0.0.0/0 or
//! ::/0, or one of the two halves many VPNs put over it (0.0.0.0/1 and 128.0.0.0/1). One with a way of its own leads to a network
//! somebody set up, such as a VPN that links computers, whatever its addresses look like. The kernel is asked, as it alone knows
//! which rules and tables count; what it said is kept until the routes or addresses change.
//!
//! Two things here are let through: the name servers in use, for looking up names, and what the game itself listens on.
//!
//! What comes in is seen to where a socket is bound or listens: it gets a filter that drops what a local address sent, before
//! the game hears of it. A connection that is accepted there has the same one. So accept and receiving wait for nobody.
use super::{bits, filters, Attached};
use std::collections::HashMap;
use std::io::{self, BufRead};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

/// The ports names are looked up at (DNS, and DNS over TLS).
const NAMES: [u16; 2] = [53, 853];

// -------------------------------------------------------------------------------------------------------------- the rules

/// Never on the internet, whatever the routes say.
fn is_private(a: IpAddr) -> bool {
    match a {
        IpAddr::V4(a) => {
            let o = a.octets();
            o[0] == 0 || a.is_loopback() || a.is_private() || a.is_link_local() || a.is_multicast() || a.is_broadcast() || o[0] == 100 && o[1] & 0xc0 == 64
        }
        IpAddr::V6(a) => a.is_unspecified() || a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local() || a.is_multicast() || a.segments()[0] & 0xffc0 == 0xfec0,
    }
}

/// The networks of `is_private`, for the filter of what comes in (this computer's own come before it there).
const PRIVATE4: [([u8; 4], u32); 7] = [([10, 0, 0, 0], 8), ([172, 16, 0, 0], 12), ([192, 168, 0, 0], 16), ([169, 254, 0, 0], 16), ([100, 64, 0, 0], 10), ([224, 0, 0, 0], 4), ([0, 0, 0, 0], 8)];
const PRIVATE6: [(u16, u32); 3] = [(0xfc00, 7), (0xfe80, 9), (0xff00, 8)];

/// The IPv4 address that an IPv6 one stands for: 64:ff9b::/96 (NAT64), 2002::/16 (6to4), ::/96.
fn inside(a: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = a.segments();
    let of = |high: u16, low: u16| Some(Ipv4Addr::from(u32::from(high) << 16 | u32::from(low)));
    match s {
        [0x64, 0xff9b, 0, 0, 0, 0, h, l] => of(h, l),
        [0x2002, h, l, ..] => of(h, l),
        [0, 0, 0, 0, 0, 0, h, l] if h != 0 => of(h, l),
        _ => None,
    }
}

/// This computer, as a program names it: also with no address at all.
pub(super) fn is_here(a: IpAddr) -> bool {
    a.is_loopback() || a.is_unspecified()
}

// ------------------------------------------------------------------------------------------------------------ the routes

/// What the kernel would do with an address, or a route it has.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Route {
    to: IpAddr,
    long: u32,
    table: u32,
    /// To another computer, rather than to this one, to everybody, or nowhere.
    leads: bool,
}

/// A question to the kernel about its routes.
struct Routes(OwnedFd);

const NEW_ROUTE: u16 = 24;
const GET_ROUTE: u16 = 26;
/// The route itself is told, not only what comes of it.
const FIB_MATCH: u32 = 0x2000;

impl Routes {
    fn open() -> io::Result<Routes> {
        unsafe {
            let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, libc::NETLINK_ROUTE);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let most = libc::timeval { tv_sec: 2, tv_usec: 0 };
            libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_RCVTIMEO, (&raw const most).cast(), size_of_val(&most) as u32);
            Ok(Routes(OwnedFd::from_raw_fd(fd)))
        }
    }

    /// The routes that answer: the one for this address, or with `all` every one of its kind.
    fn ask(&self, a: IpAddr, all: bool) -> io::Result<Vec<Route>> {
        let (family, octets) = match a {
            IpAddr::V4(a) => (libc::AF_INET as u8, a.octets().to_vec()),
            IpAddr::V6(a) => (libc::AF_INET6 as u8, a.octets().to_vec()),
        };
        let mut m = Vec::with_capacity(64);
        let long = if all { 28 } else { 32 + octets.len() };
        m.extend((long as u32).to_ne_bytes());
        m.extend(GET_ROUTE.to_ne_bytes());
        m.extend((1u16 | if all { 0x300 } else { 0 }).to_ne_bytes()); // NLM_F_REQUEST, NLM_F_DUMP
        m.extend([0; 8]);
        m.extend([family, if all { 0 } else { octets.len() as u8 * 8 }, 0, 0, 0, 0, 0, 0]);
        m.extend(if all { 0 } else { FIB_MATCH }.to_ne_bytes());
        if !all {
            m.extend((4 + octets.len() as u16).to_ne_bytes());
            m.extend(1u16.to_ne_bytes()); // RTA_DST
            m.extend(octets);
        }
        let fd = self.0.as_raw_fd();
        // (what an earlier question that gave up is still answered with)
        let mut b = vec![0u8; 64 << 10];
        while unsafe { libc::recv(fd, b.as_mut_ptr().cast(), b.len(), libc::MSG_DONTWAIT) } > 0 {}
        if unsafe { libc::send(fd, m.as_ptr().cast(), m.len(), 0) } != m.len() as isize {
            return Err(io::Error::last_os_error());
        }
        let mut found = Vec::new();
        loop {
            let n = unsafe { libc::recv(fd, b.as_mut_ptr().cast(), b.len(), 0) };
            if n <= 0 {
                match io::Error::last_os_error() {
                    e if n < 0 && e.kind() == io::ErrorKind::Interrupted => continue,
                    e => return Err(e),
                }
            }
            let mut rest = &b[..n as usize];
            while let Some((kind, body, next)) = message(rest) {
                match kind {
                    NEW_ROUTE => found.extend(route(body)),
                    3 => return Ok(found), // NLMSG_DONE
                    2 => return match body.get(..4).map_or(0, |e| i32::from_ne_bytes(e.try_into().unwrap_or_default())) { // NLMSG_ERROR
                        0 => Ok(found),
                        e => Err(io::Error::from_raw_os_error(-e)),
                    },
                    _ => {}
                }
                rest = next;
            }
            if !all {
                return Ok(found);
            }
        }
    }
}

/// The first of the messages in `b`: its kind, what is in it, and the rest.
fn message(b: &[u8]) -> Option<(u16, &[u8], &[u8])> {
    let long = u32::from_ne_bytes(b.get(..4)?.try_into().ok()?) as usize;
    let body = b.get(16..long)?;
    Some((u16::from_ne_bytes(b[4..6].try_into().ok()?), body, b.get(long.next_multiple_of(4)..).unwrap_or_default()))
}

fn route(b: &[u8]) -> Option<Route> {
    let six = match i32::from(*b.first()?) {
        libc::AF_INET => false,
        libc::AF_INET6 => true,
        _ => return None,
    };
    let (long, mut table, kind) = (u32::from(b[1]), u32::from(*b.get(4)?), *b.get(7)?);
    let mut to: IpAddr = if six { Ipv6Addr::UNSPECIFIED.into() } else { Ipv4Addr::UNSPECIFIED.into() };
    let mut rest = b.get(12..)?;
    while rest.len() >= 4 {
        let (n, what) = (u16::from_ne_bytes([rest[0], rest[1]]) as usize, u16::from_ne_bytes([rest[2], rest[3]]) & 0x3fff);
        let Some(v) = rest.get(4..n) else { break };
        match what {
            1 if six => to = <[u8; 16]>::try_from(v).ok()?.into(),
            1 => to = <[u8; 4]>::try_from(v).ok()?.into(),
            15 => table = u32::from_ne_bytes(v.try_into().ok()?),
            _ => {}
        }
        rest = rest.get(n.next_multiple_of(4)..).unwrap_or_default();
    }
    Some(Route { to, long, table, leads: kind == 1 })
}

/// Whether both halves of all addresses have a route in this table, which together are a default one.
fn halves(all: &[Route], table: u32, six: bool) -> bool {
    [false, true].into_iter().all(|high| all.iter().any(|r| r.leads && r.long == 1 && r.table == table && r.to.is_ipv6() == six && (bits(r.to).0 >> (bits(r.to).1 - 1) == 1) == high))
}

// -------------------------------------------------------------------------------------------------------- the name servers

/// The name servers in use.
#[derive(Default)]
struct Servers {
    all: Vec<IpAddr>,
    /// The files they are from, as they were read.
    read: Vec<Option<(u64, i64, i64)>>,
}

/// The second is what systemd-resolved asks, for a program that asks there itself.
const SERVERS: [&str; 2] = ["/etc/resolv.conf", "/run/systemd/resolve/resolv.conf"];

fn server_files() -> Vec<std::path::PathBuf> {
    #[cfg(test)]
    if let Some(f) = std::env::var_os(tests::SERVERS_VAR) {
        return vec![f.into()];
    }
    SERVERS.map(Into::into).into()
}

impl Servers {
    /// Whether they are other ones than before.
    fn look(&mut self) -> bool {
        use std::os::unix::fs::MetadataExt;
        let files = server_files();
        let now: Vec<_> = files.iter().map(|f| std::fs::metadata(f).ok().map(|m| (m.ino(), m.mtime(), m.mtime_nsec()))).collect();
        if now == self.read {
            return false;
        }
        self.read = now;
        let mut all: Vec<IpAddr> = files.iter().filter_map(|f| std::fs::read(f).ok()).flat_map(|t| servers(&String::from_utf8_lossy(&t))).collect();
        if all.is_empty() {
            all.push(Ipv4Addr::LOCALHOST.into()); // (what is asked where none is named)
        }
        all.push(Ipv4Addr::new(127, 0, 0, 53).into());
        all.sort();
        all.dedup();
        let other = all != self.all;
        self.all = all;
        other
    }
}

fn servers(text: &str) -> Vec<IpAddr> {
    text.lines().filter_map(|l| {
        let mut w = l.split_whitespace();
        (w.next()? == "nameserver").then(|| w.next()?.split('%').next()?.parse::<IpAddr>().ok()).flatten().map(|a| a.to_canonical())
    }).collect()
}

// ------------------------------------------------------------------------------------------------------- what comes in

const PASS: u32 = u32::MAX;
/// Where the address layer begins, for a filter.
const NET: u32 = libc::SKF_NET_OFF as u32;

/// A filter for a socket: what these networks and the private ones send is dropped, but for this computer itself and the answers of
/// the name servers.
fn incoming(nets: &[Attached], servers: &[IpAddr]) -> Vec<libc::sock_filter> {
    const WORD: u32 = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    const HALF: u32 = libc::BPF_LD | libc::BPF_H | libc::BPF_ABS;
    const BYTE: u32 = libc::BPF_LD | libc::BPF_B | libc::BPF_ABS;
    const AND: u32 = libc::BPF_ALU | libc::BPF_AND | libc::BPF_K;
    const IS: u32 = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    const GO: u32 = libc::BPF_JMP | libc::BPF_JA;
    const RETURN: u32 = libc::BPF_RET | libc::BPF_K;
    let op = |code: u32, k: u32, jt: u8, jf: u8| libc::sock_filter { code: code as u16, jt, jf, k };
    // `then` when what was sent comes from this network
    let from = |part: &mut Vec<libc::sock_filter>, n: &Attached, then: &[libc::sock_filter]| {
        let (a, wide) = bits(n.0);
        let (at, words) = if wide == 32 { (NET.wrapping_add(12), 1) } else { (NET.wrapping_add(8), 4) };
        let mut tests = Vec::new();
        for i in 0..words {
            let here = n.1.saturating_sub(32 * i).min(32);
            if here == 0 {
                break;
            }
            let mask = u32::MAX << (32 - here);
            tests.push((at.wrapping_add(4 * i), mask, (a >> (wide - 32 * (i + 1))) as u32 & mask));
        }
        let mut left = tests.iter().map(|t| if t.1 == u32::MAX { 2 } else { 3 }).sum::<usize>() + then.len();
        for (at, mask, is) in tests {
            part.push(op(WORD, at, 0, 0));
            left -= 1;
            if mask != u32::MAX {
                part.push(op(AND, mask, 0, 0));
                left -= 1;
            }
            left -= 1;
            part.push(op(IS, is, 0, left as u8));
        }
        part.extend(then);
    };
    let (pass, drop) = ([op(RETURN, PASS, 0, 0)], [op(RETURN, 0, 0, 0)]);
    // (a socket's filter sees what is sent from its ports on)
    let answers = [op(HALF, 0, 0, 0), op(IS, NAMES[0].into(), 1, 0), op(IS, NAMES[1].into(), 0, 1), pass[0]];
    let part = |six: bool| {
        let mut p = Vec::new();
        from(&mut p, &if six { Attached(Ipv6Addr::LOCALHOST.into(), 128) } else { Attached(Ipv4Addr::LOCALHOST.into(), 8) }, &pass);
        for s in servers.iter().filter(|s| s.is_ipv6() == six) {
            from(&mut p, &Attached(*s, if six { 128 } else { 32 }), &answers);
        }
        let private: Vec<Attached> = if six { PRIVATE6.map(|(a, n)| Attached(Ipv6Addr::new(a, 0, 0, 0, 0, 0, 0, 0).into(), n)).into() } else { PRIVATE4.map(|(a, n)| Attached(a.into(), n)).into() };
        private.iter().chain(nets.iter().filter(|n| n.0.is_ipv6() == six && n.1 > 0)).for_each(|n| from(&mut p, n, &drop));
        p.push(pass[0]);
        p
    };
    let (four, six) = (part(false), part(true));
    let mut all = vec![op(BYTE, NET, 0, 0), op(AND, 0xf0, 0, 0), op(IS, 0x60, 0, 1), op(GO, four.len() as u32, 0, 0)];
    all.extend(four);
    all.extend(six);
    all
}

fn option(s: &OwnedFd, name: i32) -> Option<i32> {
    let (mut v, mut n) = (0i32, 4u32);
    (unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, name, (&raw mut v).cast(), &mut n) } == 0).then_some(v)
}

/// How many steps the filter of a socket has.
fn steps(s: &OwnedFd) -> u32 {
    let mut n = 0u32;
    // (SO_GET_FILTER, which with no room for it only tells how long it is)
    if unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_ATTACH_FILTER, std::ptr::null_mut(), &mut n) } == 0 { n } else { 0 }
}

fn is_network(s: &OwnedFd) -> bool {
    matches!(option(s, libc::SO_DOMAIN), Some(libc::AF_INET | libc::AF_INET6))
}

// ------------------------------------------------------------------------------------------------------ the game's programs

/// A socket (or another file) of one of the game's programs, as it has it itself.
fn taken(thread: u32, fd: i32) -> io::Result<OwnedFd> {
    let status = std::fs::read_to_string(format!("/proc/{thread}/status"))?;
    let program: i32 = status.lines().find_map(|l| l.strip_prefix("Tgid:")?.trim().parse().ok()).ok_or(io::ErrorKind::NotFound)?;
    unsafe {
        let p = libc::syscall(libc::SYS_pidfd_open, program, 0);
        if p < 0 {
            return Err(io::Error::last_os_error());
        }
        let p = OwnedFd::from_raw_fd(p as i32);
        let f = libc::syscall(libc::SYS_pidfd_getfd, p.as_raw_fd(), fd, 0);
        if f < 0 { Err(io::Error::last_os_error()) } else { Ok(OwnedFd::from_raw_fd(f as i32)) }
    }
}

/// All that descends from this process and is limited.
fn programs() -> Vec<u32> {
    let parents: HashMap<u32, u32> = std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| {
        let pid: u32 = e.file_name().to_str()?.parse().ok()?;
        let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
        // (the name before it can have anything in it, brackets too)
        let after = &stat[stat.iter().rposition(|b| *b == b')')? + 1..];
        Some((pid, std::str::from_utf8(after).ok()?.split_whitespace().nth(1)?.parse().ok()?))
    }).collect();
    let me = std::process::id();
    let own = std::fs::read_to_string("/proc/self/status").ok().and_then(|s| filters(&s)).unwrap_or(0);
    let ours = |pid: u32| std::iter::successors(Some(pid), |p| parents.get(p).copied()).skip(1).take(parents.len()).any(|p| p == me);
    parents.keys().copied().filter(|p| ours(*p))
        // (an older Linux doesn't count them)
        .filter(|p| std::fs::read_to_string(format!("/proc/{p}/status")).is_ok_and(|s| filters(&s).is_none_or(|n| n > own))).collect()
}

/// The sockets a program has: the number it has each under, and which it is.
fn sockets(pid: u32) -> impl Iterator<Item = (i32, u64)> {
    std::fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten().filter_map(|e| {
        let to = std::fs::read_link(e.path()).ok()?;
        Some((e.file_name().to_str()?.parse().ok()?, to.to_str()?.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok()?))
    })
}

/// An address as /proc/net has it.
fn written(t: &str) -> Option<(IpAddr, u16)> {
    let (a, port) = t.split_once(':')?;
    let words: Option<Vec<[u8; 4]>> = a.as_bytes().chunks(8).map(|c| Some(u32::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()?.to_ne_bytes())).collect();
    let words = words?;
    let a: IpAddr = match words.len() {
        1 => words[0].into(),
        4 => <[u8; 16]>::try_from(words.concat()).ok()?.into(),
        _ => return None,
    };
    Some((a, u16::from_str_radix(port, 16).ok()?))
}

/// The sockets that hear what is sent to this port of this computer.
fn hearing(to: IpAddr, port: u16, datagrams: bool) -> io::Result<Vec<u64>> {
    let to = match to {
        IpAddr::V4(a) if a.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(a) if a.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        a => a,
    };
    let table = |file: &str| -> io::Result<Vec<(IpAddr, u64)>> {
        let mut all = Vec::new();
        let f = match std::fs::File::open(format!("/proc/net/{file}")) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(all), // (no IPv6)
            Err(e) => return Err(e),
        };
        for l in io::BufReader::with_capacity(32 << 10, f).lines().skip(1) {
            let l = l?;
            let w: Vec<&str> = l.split_whitespace().collect();
            let (Some((a, p)), Some(state), Some(id)) = (w.get(1).and_then(|a| written(a)), w.get(3), w.get(9).and_then(|i| i.parse().ok())) else { continue };
            // (those that listen come first)
            if !datagrams && *state != "0A" {
                break;
            }
            if p == port && (!datagrams || *state == "07") {
                all.push((a, id));
            }
        }
        Ok(all)
    };
    let (four, six) = if datagrams { ("udp", "udp6") } else { ("tcp", "tcp6") };
    let mut there = if to.is_ipv4() { table(four)? } else { Vec::new() };
    // (one for IPv6 hears IPv4 too, unless it doesn't want to)
    if !there.iter().any(|(a, _)| *a == to || a.is_unspecified()) {
        there = table(six)?;
    }
    // (one for just this address comes before one for all)
    let exact: Vec<u64> = there.iter().filter(|(a, _)| a.to_canonical() == to).map(|t| t.1).collect();
    Ok(if exact.is_empty() { there.iter().filter(|(a, _)| a.is_unspecified()).map(|t| t.1).collect() } else { exact })
}

// ----------------------------------------------------------------------------------------------------------- the answers

/// More addresses than any game has at once, server lists too.
const KEPT: usize = 8192;
/// How long it counts who listens at a port, as another program could take it later. When one of the game's own begins to listen,
/// it is asked again at once.
const HEARD: Duration = Duration::from_secs(1);
const UNHEARD: Duration = Duration::from_millis(100);
/// The most steps a filter for what comes in can have (4096 for Linux, and an older one has room for about this many).
const STEPS: usize = 1500;

pub(super) struct Remote {
    routes: Routes,
    nets: Vec<Attached>,
    /// Asked for only where it is needed.
    all: Option<Vec<Route>>,
    known: HashMap<IpAddr, bool>,
    /// What is known counts until something changes: not where that isn't heard.
    keep: bool,
    servers: Servers,
    /// By port, and whether for datagrams.
    ports: HashMap<(IpAddr, u16, bool), (Result<(), i32>, Instant)>,
    /// Which of the game's programs had a socket that was looked for last.
    last: Option<u32>,
    filter: Option<Vec<libc::sock_filter>>,
    told: bool,
}

const REFUSED: Result<(), i32> = Err(libc::ENETUNREACH);

impl Remote {
    pub fn new(nets: Vec<Attached>, keep: bool) -> io::Result<Remote> {
        let mut r = Remote { routes: Routes::open()?, nets: Vec::new(), all: None, known: HashMap::new(), keep, servers: Servers::default(), ports: HashMap::new(), last: None, filter: None, told: false };
        r.servers.look();
        r.set_nets(nets);
        Ok(r)
    }

    /// (one address of a home's IPv6 network may be all that this computer is told: the whole network is local)
    fn set_nets(&mut self, nets: Vec<Attached>) {
        self.nets = nets.into_iter().filter(|n| !n.0.is_loopback()).map(|n| if n.0.is_ipv6() { Attached(n.0, n.1.min(64)) } else { n }).collect();
    }

    /// The networks of this computer, or its routes, are other ones now.
    pub fn changed(&mut self, nets: Vec<Attached>) {
        self.set_nets(nets);
        self.known.clear();
        self.all = None;
        self.servers.look();
        self.refilter();
    }

    /// What this process says once in the game's log.
    fn tell(&mut self, what: &str, e: &io::Error) {
        if !std::mem::replace(&mut self.told, true) {
            eprintln!("pogue: {what}: {e}"); // not translated: for the log
        }
    }

    /// Whether something may be sent there, or what the call fails with. `who` has the socket, as this number.
    pub fn may_reach(&mut self, a: IpAddr, port: u16, who: u32, fd: i32) -> Result<(), i32> {
        let a = a.to_canonical();
        if NAMES.contains(&port) {
            if self.servers.look() {
                self.refilter();
            }
            if self.servers.all.contains(&a) {
                return Ok(());
            }
        }
        if is_here(a) {
            return self.is_ours(a, port, who, fd);
        }
        if !self.keep {
            self.known.clear();
            self.all = None;
            self.set_nets(super::attached());
        }
        if let Some(good) = self.known.get(&a) {
            return if *good { Ok(()) } else { REFUSED };
        }
        let good = self.on_the_internet(a);
        if self.known.len() >= KEPT {
            self.known.clear();
        }
        self.known.insert(a, good);
        if good { Ok(()) } else { REFUSED }
    }

    fn is_local(&self, a: IpAddr) -> bool {
        is_private(a) || self.nets.iter().any(|n| n.has(a))
    }

    fn on_the_internet(&mut self, a: IpAddr) -> bool {
        if self.is_local(a) {
            return false;
        }
        if let IpAddr::V6(six) = a {
            // (there needn't be a way for the IPv4 address by itself)
            if inside(six).is_some_and(|v4| self.is_local(v4.into()) || self.way(v4.into()) == Some(false)) {
                return false;
            }
        }
        self.way(a) == Some(true)
    }

    /// Whether an address goes the default way, rather than one of its own. None: it goes nowhere.
    fn way(&mut self, a: IpAddr) -> Option<bool> {
        let r = *self.routes.ask(a, false).ok()?.first()?;
        Some(r.leads && match r.long {
            0 => true,
            1 => {
                if self.all.is_none() {
                    self.all = Some(self.every());
                }
                halves(self.all.as_deref().unwrap_or_default(), r.table, a.is_ipv6())
            }
            _ => false,
        })
    }

    fn every(&self) -> Vec<Route> {
        [IpAddr::from(Ipv4Addr::UNSPECIFIED), Ipv6Addr::UNSPECIFIED.into()].into_iter().flat_map(|a| self.routes.ask(a, true).unwrap_or_default()).collect()
    }

    /// Whether the game itself listens there. Where nobody does, that is what the call fails with, as it would without a limit.
    fn is_ours(&mut self, a: IpAddr, port: u16, who: u32, fd: i32) -> Result<(), i32> {
        let datagrams = match taken(who, fd).map(|s| option(&s, libc::SO_TYPE)) {
            Ok(t) => t != Some(libc::SOCK_STREAM),
            // (no socket: the kernel says so itself)
            Err(e) if e.raw_os_error() == Some(libc::EBADF) => return Ok(()),
            Err(e) => {
                self.tell("what the game sends to this computer can't be looked at, and is refused", &e);
                return REFUSED;
            }
        };
        let key = (a, port, datagrams);
        if let Some((said, at)) = self.ports.get(&key) {
            if at.elapsed() < if said.is_ok() { HEARD } else { UNHEARD } {
                return *said;
            }
        }
        let said = match hearing(a, port, datagrams) {
            Ok(all) if all.is_empty() => Err(libc::ECONNREFUSED),
            Ok(all) if all.iter().all(|s| self.has(*s, who)) => Ok(()),
            _ => REFUSED,
        };
        if self.ports.len() >= KEPT {
            self.ports.clear();
        }
        self.ports.insert(key, (said, Instant::now()));
        said
    }

    /// Whether one of the game's programs has this socket.
    fn has(&mut self, socket: u64, who: u32) -> bool {
        let there = |pid: &u32| sockets(*pid).any(|s| s.1 == socket);
        if there(&who) {
            return true;
        }
        let all = programs();
        self.last = self.last.filter(|p| all.contains(p) && there(p)).or_else(|| all.iter().copied().find(|p| there(p)));
        self.last.is_some()
    }

    // what comes in ----------------------------------------------------------------------------------------------------

    /// A socket is about to be bound, or to listen: from now on it doesn't hear local addresses. Whether that is so.
    pub fn guard(&mut self, who: u32, fd: i32) -> bool {
        self.ports.clear();
        let s = match taken(who, fd) {
            Ok(s) if !is_network(&s) => return true,
            Ok(s) => s,
            // (no socket: the kernel says so itself)
            Err(e) if e.raw_os_error() == Some(libc::EBADF) => return true,
            Err(e) => {
                self.tell("the game may not listen, as what it hears can't be limited", &e);
                return false;
            }
        };
        if self.servers.look() {
            self.refilter();
        }
        if !self.keep {
            self.filter = None;
        }
        match self.filter_on(&s) {
            Ok(()) => true,
            Err(e) => {
                self.tell("the game may not listen, as what it hears couldn't be limited", &e);
                false
            }
        }
    }

    fn filter_on(&mut self, s: &OwnedFd) -> io::Result<()> {
        if self.filter.is_none() {
            self.filter = Some(self.incoming());
        }
        let f = self.filter.as_mut().expect("made above");
        let program = libc::sock_fprog { len: f.len() as u16, filter: f.as_mut_ptr() };
        match unsafe { libc::setsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_ATTACH_FILTER, (&raw const program).cast(), size_of_val(&program) as u32) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    fn incoming(&mut self) -> Vec<libc::sock_filter> {
        if !self.keep {
            self.set_nets(super::attached());
        }
        let mut nets = self.nets.clone();
        // those with a way of their own, where it is in use: the widest first, and none twice
        let mut ways: Vec<Route> = self.every().into_iter().filter(|r| r.leads && r.long > 0 && !is_private(r.to)).collect();
        ways.sort_by_key(|r| r.long);
        let mut left_out = 0;
        for r in ways {
            if nets.iter().any(|n| n.1 <= r.long && n.has(r.to)) || self.way(r.to) != Some(false) {
                continue;
            }
            // (up to nine steps each)
            if nets.len() * 9 > STEPS {
                left_out += 1;
                continue;
            }
            nets.push(Attached(r.to, r.long));
        }
        if left_out > 0 {
            self.tell("there are too many routes to keep all of their networks from connecting to the game", &io::Error::other(format!("{left_out} are left out"))); // not translated: for the log
        }
        incoming(&nets, &self.servers.all)
    }

    /// The sockets that were seen to get the filter that counts now, if it is another one.
    fn refilter(&mut self) {
        let Some(was) = self.filter.take() else { return };
        let now = self.incoming();
        let same = was.len() == now.len() && was.iter().zip(&now).all(|(a, b)| (a.code, a.jt, a.jf, a.k) == (b.code, b.jt, b.jf, b.k));
        self.filter = Some(now);
        if same {
            return;
        }
        let mut done = std::collections::HashSet::new();
        for pid in programs() {
            for (fd, id) in sockets(pid) {
                if !done.insert(id) {
                    continue;
                }
                if let Ok(s) = taken(pid, fd) {
                    if is_network(&s) && steps(&s) > 0 {
                        if let Err(e) = self.filter_on(&s) {
                            self.tell("the networks changed, and what the game hears couldn't be limited anew", &e);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{over, spawn, Net};
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

    /// For testing: a file with name servers in place of the system's.
    pub const SERVERS_VAR: &str = "POGUE_TEST_SERVERS";

    #[test]
    fn addresses_that_are_never_on_the_internet() {
        let is = |a: &str| is_private(a.parse().unwrap());
        for a in ["10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.3.4", "100.64.0.1", "100.127.255.255", "224.0.0.251", "239.255.255.250", "255.255.255.255", "0.1.2.3", "127.0.0.1",
                  "fe80::1", "fec0::1", "fd00::1", "fc00::1", "ff02::fb", "::1", "::"] {
            assert!(is(a), "{a}");
        }
        for a in ["1.1.1.1", "172.15.255.255", "172.32.0.0", "100.63.255.255", "100.128.0.0", "192.167.1.1", "25.1.2.3", "2606:4700::1111", "64:ff9b::808:808", "2001:db8::1"] {
            assert!(!is(a), "{a}");
        }
        let v4 = |a: &str| inside(a.parse().unwrap()).map(|a| a.to_string());
        assert_eq!((v4("64:ff9b::c0a8:701").as_deref(), v4("2002:c0a8:701::1").as_deref(), v4("::10.1.2.3").as_deref()), (Some("192.168.7.1"), Some("192.168.7.1"), Some("10.1.2.3")));
        assert_eq!((v4("::1"), v4("2001:db8::1")), (None, None));
    }

    #[test]
    fn what_the_system_says() {
        assert_eq!(servers("# x\nnameserver 192.168.1.1\nsearch home\n nameserver fe80::1%eth0 \nnameserver\nnameserver x\noptions edns0\n"), ["192.168.1.1".parse::<IpAddr>().unwrap(), "fe80::1".parse().unwrap()]);
        assert_eq!(written("0100007F:1F90"), Some(("127.0.0.1".parse().unwrap(), 8080)));
        assert_eq!(written("00000000000000000000000001000000:0035"), Some(("::1".parse().unwrap(), 53)));
        assert!(written("0100007F").is_none() && written("x:02").is_none());
        let r = |to: &str, long, table| Route { to: to.parse().unwrap(), long, table, leads: true };
        let all = [r("0.0.0.0", 1, 254), r("128.0.0.0", 1, 7), r("::", 1, 254), r("8000::", 1, 254)];
        assert!(!halves(&all, 254, false) && !halves(&all, 7, false) && halves(&all, 254, true));
        assert!(halves(&[all[0], r("128.0.0.0", 1, 254)], 254, false));
    }

    /// What is asked for until it is `right`, or what it is still after a few seconds.
    #[track_caller]
    fn becomes<T: PartialEq + std::fmt::Debug>(right: T, mut ask: impl FnMut() -> T) {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let now = ask();
            if now == right || Instant::now() > end {
                return assert_eq!(now, right);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Who listens here is found, for each kind of address. (The kernel's list can miss one, or have one twice, while
    /// other sockets come and go.)
    #[test]
    fn who_hears() {
        let id = |s: &dyn AsRawFd| -> u64 {
            std::fs::read_link(format!("/proc/self/fd/{}", s.as_raw_fd())).unwrap().to_str().unwrap().trim_matches(|c: char| !c.is_ascii_digit()).parse().unwrap()
        };
        let all = |a: &str, port, datagrams| hearing(a.parse().unwrap(), port, datagrams).unwrap();
        let (t, u) = (TcpListener::bind("127.0.0.1:0").unwrap(), UdpSocket::bind("0.0.0.0:0").unwrap());
        let (tp, up) = (t.local_addr().unwrap().port(), u.local_addr().unwrap().port());
        becomes((vec![id(&t)], vec![id(&t)], vec![]), || (all("127.0.0.1", tp, false), all("0.0.0.0", tp, false), all("127.0.0.2", tp, false)));
        becomes((vec![id(&u)], vec![id(&u)]), || (all("127.0.0.1", up, true), all("127.3.0.1", up, true)));
        if let Ok(six) = TcpListener::bind("[::]:0") {
            let p = six.local_addr().unwrap().port();
            becomes((vec![id(&six)], vec![id(&six)]), || (all("127.0.0.1", p, false), all("::1", p, false)));
        }
    }

    // ------------------------------------------------------------------------------------ a game in networks made up for it

    /// Not a test: a game that does what it is told, a line each, and says how it went.
    #[test]
    #[ignore]
    fn game() {
        let said = |r: io::Result<()>| match r {
            Ok(()) => "yes".to_string(),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => "yes".into(),
            Err(e) => match e.raw_os_error() {
                Some(libc::ENETUNREACH) => "no".into(),
                Some(libc::ECONNREFUSED) => "nobody".into(),
                _ => format!("{e}"),
            },
        };
        let any = |a: &SocketAddr| if a.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
        let (mut tcp, mut udp, mut others) = (Vec::new(), Vec::new(), Vec::new());
        for l in io::stdin().lines() {
            let l = l.unwrap();
            let w: Vec<&str> = l.split(' ').collect();
            let to = || w[1].parse::<SocketAddr>().unwrap();
            let answer = match w[0] {
                "tcp" => said(TcpStream::connect_timeout(&to(), Duration::from_millis(150)).map(drop)),
                "udp" => said(UdpSocket::bind(any(&to())).unwrap().send_to(b"x", to()).map(drop)),
                // (connected first, as most games do)
                "udp-to" => { let s = UdpSocket::bind(any(&to())).unwrap(); said(s.connect(to()).and_then(|()| s.send(b"x").map(drop))) }
                "all" => { let s = UdpSocket::bind("0.0.0.0:0").unwrap(); s.set_broadcast(true).unwrap(); said(s.send_to(b"x", to()).map(drop)) }
                "hear" => {
                    let (t, u) = (TcpListener::bind(to()).unwrap(), UdpSocket::bind(to()).unwrap());
                    t.set_nonblocking(true).unwrap();
                    u.set_nonblocking(true).unwrap();
                    tcp.push(t);
                    udp.push(u);
                    "yes".into()
                }
                // another of its programs listens
                "other" => {
                    let t = TcpListener::bind(to()).unwrap();
                    others.push(Command::new("sleep").arg("60").stdin(Stdio::from(OwnedFd::from(t))).stdout(Stdio::null()).spawn().unwrap());
                    "yes".into()
                }
                // who was heard since the last time
                "heard" => {
                    let mut who: Vec<String> = tcp.iter().flat_map(|t| std::iter::from_fn(|| t.accept().ok())).map(|(_, a)| format!("tcp:{}", a.ip().to_canonical())).collect();
                    let mut b = [0; 2000];
                    who.extend(udp.iter().flat_map(|u| std::iter::from_fn(|| u.recv_from(&mut b).ok()).collect::<Vec<_>>()).map(|(_, a)| format!("udp:{}", a.ip().to_canonical())));
                    who.sort();
                    who.join(" ")
                }
                // (a computer elsewhere: from one of its addresses)
                "from" => {
                    let (from, to) = (w[1].parse::<SocketAddr>().unwrap(), w[2].parse::<SocketAddr>().unwrap());
                    UdpSocket::bind(from).unwrap().send_to(b"x", to).unwrap();
                    said(connect_from(from, to))
                }
                w => panic!("{w}"),
            };
            println!("\n> {answer}");
        }
        others.iter_mut().for_each(|c| drop(c.kill().and_then(|()| c.wait())));
    }

    fn connect_from(from: SocketAddr, to: SocketAddr) -> io::Result<()> {
        let sock = |a: SocketAddr| -> Vec<u8> {
            let mut b = (if a.is_ipv4() { libc::AF_INET } else { libc::AF_INET6 } as u16).to_ne_bytes().to_vec();
            b.extend(a.port().to_be_bytes());
            match a.ip() {
                IpAddr::V4(a) => { b.extend(a.octets()); b.extend([0; 8]) }
                IpAddr::V6(a) => { b.extend([0; 4]); b.extend(a.octets()); b.extend([0; 4]) }
            }
            b
        };
        unsafe {
            let s = OwnedFd::from_raw_fd(libc::socket(if to.is_ipv4() { libc::AF_INET } else { libc::AF_INET6 }, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0));
            let most = libc::timeval { tv_sec: 0, tv_usec: 400_000 };
            libc::setsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_SNDTIMEO, (&raw const most).cast(), size_of_val(&most) as u32);
            let (from, to) = (sock(from), sock(to));
            assert_eq!(libc::bind(s.as_raw_fd(), from.as_ptr().cast(), from.len() as u32), 0);
            match libc::connect(s.as_raw_fd(), to.as_ptr().cast(), to.len() as u32) {
                0 => Ok(()),
                // (nothing answers)
                _ if io::Error::last_os_error().raw_os_error() == Some(libc::EINPROGRESS) => Err(io::Error::from_raw_os_error(libc::ENETUNREACH)),
                _ => Err(io::Error::last_os_error()),
            }
        }
    }

    fn this_test(name: &str) -> Vec<std::ffi::OsString> {
        let mut c: Vec<std::ffi::OsString> = vec![std::env::current_exe().unwrap().into()];
        c.extend(["--ignored", "--exact", &format!("netlimit::remote::tests::{name}"), "--nocapture"].map(Into::into));
        c
    }

    struct Told(Child, ChildStdin, io::BufReader<ChildStdout>);

    impl Told {
        fn start(before: &[&str], start: impl FnOnce(Command) -> io::Result<Child>) -> Told {
            let line: Vec<std::ffi::OsString> = before.iter().map(Into::into).chain(this_test("game")).collect();
            let mut c = Command::new(&line[0]);
            c.args(&line[1..]).stdin(Stdio::piped()).stdout(Stdio::piped());
            let mut c = start(c).unwrap();
            let (i, o) = (c.stdin.take().unwrap(), io::BufReader::new(c.stdout.take().unwrap()));
            Told(c, i, o)
        }
        fn ask(&mut self, what: &str) -> String {
            writeln!(self.1, "{what}").unwrap();
            loop {
                let mut l = String::new();
                assert_ne!(self.2.read_line(&mut l).unwrap(), 0, "{what}: it ended");
                if let Some(a) = l.strip_prefix("> ") {
                    return a.trim().to_string();
                }
            }
        }
        #[track_caller]
        fn is(&mut self, answer: &str, what: &str, all: &[&str]) {
            for a in all {
                assert_eq!(self.ask(&format!("{what} {a}")), answer, "{what} {a}");
            }
        }
        fn end(mut self) {
            drop(self.1);
            let mut rest = String::new();
            self.2.read_to_string(&mut rest).unwrap();
            assert!(self.0.wait().unwrap().success(), "{rest}");
        }
    }

    fn ip(what: &str) {
        let o = Command::new("ip").args(what.split(' ')).output().unwrap();
        assert!(o.status.success(), "ip {what}: {}", String::from_utf8_lossy(&o.stderr));
        // (the kernel says it at once; the one that answers has to have a turn)
        std::thread::sleep(Duration::from_millis(30));
    }

    /// Not a test by itself: in networks of its own, which `made_up_networks` gives it.
    #[test]
    #[ignore]
    fn networks() {
        let names = std::env::temp_dir().join(format!("pogue-servers-{}", std::process::id()));
        std::fs::write(&names, "nameserver 192.168.7.1\n").unwrap();
        std::env::set_var(SERVERS_VAR, &names);
        ip("link set lo up");
        // a home with IPv4 and a public IPv6 prefix; its router is the rest of the internet too
        let mut router = Told::start(&["unshare", "-n"], |mut c| c.spawn());
        router.is("yes", "hear", &["0.0.0.0:0"]);
        let there = |what: &str| {
            let o = Command::new("nsenter").args(["-t", &router.0.id().to_string(), "-n", "ip"]).args(what.split(' ')).output().unwrap();
            assert!(o.status.success(), "ip {what}: {}", String::from_utf8_lossy(&o.stderr));
        };
        ip("link add home0 type veth peer name router0");
        ip(&format!("link set router0 netns {}", router.0.id()));
        there("link set lo up");
        for a in ["192.168.7.1/24", "192.168.7.5/24", "198.51.100.9/32", "2001:db8:7::1/64", "2001:db8:99::9/128"] {
            there(&format!("addr add {a} dev router0{}", if a.contains(':') { " nodad" } else { "" }));
        }
        there("link set router0 up");
        ip("addr add 192.168.7.2/24 dev home0");
        ip("addr add 2001:db8:7::2/64 dev home0 nodad");
        ip("link set home0 up");
        ip("route add default via 192.168.7.1");
        ip("route add default via 2001:db8:7::1");
        ip("link add vpn0 type dummy");
        ip("link add link0 type dummy");

        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let others = format!("127.0.0.1:{}", other.local_addr().unwrap().port());
        let other6 = UdpSocket::bind("[::]:0").unwrap();
        let others6 = other6.local_addr().unwrap().port();
        let mut g = Told::start(&[], |c| spawn(c, Net::Remote));
        let public = ["198.51.100.9:7", "8.8.8.8:443", "[2001:db8:99::9]:7", "[::ffff:8.8.8.8]:7", "[64:ff9b::808:808]:7", "[2002:808:808::1]:7"];
        let local = ["192.168.7.1:7", "192.168.7.2:7", "192.168.7.77:7", "10.1.2.3:7", "172.20.1.1:7", "169.254.1.1:7", "100.64.3.4:7", "0.1.2.3:7", "[2001:db8:7::1]:7", "[2001:db8:7::2]:7", "[2001:db8:7::77]:7",
                     "[fd00::1]:7", "[fe80::1]:7", "[::ffff:192.168.7.1]:7", "[64:ff9b::c0a8:701]:7", "[2002:c0a8:701::1]:7"];
        let everywhere = |g: &mut Told| {
            for how in ["udp", "udp-to"] {
                g.is("yes", how, &public);
            }
            for how in ["tcp", "udp", "udp-to"] {
                g.is("no", how, &local);
            }
            g.is("no", "all", &["255.255.255.255:7", "192.168.7.255:7", "224.0.0.251:5353", "239.255.255.250:1900"]);
            g.is("no", "udp", &["[ff02::fb]:5353"]);
        };
        everywhere(&mut g);
        // (nothing listens there, and the router says so)
        g.is("nobody", "tcp", &public[..1]);

        // names
        for how in ["tcp", "udp"] {
            assert_ne!((g.ask(&format!("{how} 192.168.7.1:53")), g.ask(&format!("{how} 192.168.7.1:853"))), ("no".into(), "no".into()));
            g.is("no", how, &["192.168.7.5:53", "192.168.7.1:54"]);
        }
        g.is("yes", "udp", &["127.0.0.53:53"]);
        std::fs::write(&names, "nameserver 192.168.7.5\nnameserver 2001:db8:7::1\n").unwrap();
        g.is("yes", "udp", &["192.168.7.5:53", "[2001:db8:7::1]:53"]);
        g.is("no", "udp", &["192.168.7.1:53"]);

        // this computer: what the game has itself, and what others have
        let own = "[::]:4100";
        g.is("yes", "hear", &[own]);
        for how in ["tcp", "udp", "udp-to"] {
            g.is("yes", how, &["127.0.0.1:4100", "[::1]:4100", "0.0.0.0:4100"]);
            g.is("no", how, &["192.168.7.2:4100"]);
        }
        g.is("tcp:127.0.0.1 tcp:127.0.0.1 tcp:::1 udp:127.0.0.1 udp:127.0.0.1 udp:127.0.0.1 udp:127.0.0.1 udp:::1 udp:::1", "heard", &[""]);
        g.is("no", "tcp", &[&others]);
        g.is("nobody", "tcp", &["127.0.0.1:4101", "[::1]:4101"]);
        g.is("no", "udp", &[&format!("[::1]:{others6}"), &format!("127.0.0.1:{others6}")]);
        g.is("yes", "other", &["127.0.0.1:4102"]);
        g.is("yes", "tcp", &["127.0.0.1:4102"]);

        // what comes in
        let come = |router: &mut Told, from: &str, to: &str| router.ask(&format!("from {from} {to}"));
        let (home, home6) = ("192.168.7.2:4100", "[2001:db8:7::2]:4100");
        for from in ["192.168.7.1:0", "192.168.7.5:0"] {
            assert_eq!(come(&mut router, from, home), "no", "{from}");
        }
        assert_eq!(come(&mut router, "[2001:db8:7::1]:0", home6), "no");
        assert_eq!(g.ask("heard "), "");
        assert_eq!((come(&mut router, "198.51.100.9:0", home), come(&mut router, "[2001:db8:99::9]:0", home6)), ("yes".into(), "yes".into()));
        assert_eq!(g.ask("heard "), "tcp:198.51.100.9 tcp:2001:db8:99::9 udp:198.51.100.9 udp:2001:db8:99::9");
        // (a name server's answer, and nothing else it sends)
        router.ask("from 192.168.7.5:53 192.168.7.2:4100");
        assert_eq!(g.ask("heard "), "tcp:192.168.7.5 udp:192.168.7.5");

        // a VPN for the internet comes, with two halves; one half alone is a way of its own
        ip("addr add 10.9.0.2/24 dev vpn0");
        ip("link set vpn0 up");
        ip("route add 203.0.113.7/32 via 192.168.7.1");
        ip("route add 0.0.0.0/1 dev vpn0");
        g.is("no", "udp", &["8.8.8.8:443"]);
        g.is("yes", "udp", &["198.51.100.9:7"]);
        ip("route add 128.0.0.0/1 dev vpn0");
        everywhere(&mut g);
        g.is("no", "udp", &["203.0.113.7:7", "10.9.0.1:7"]);
        // it goes again
        ip("link set vpn0 down");
        everywhere(&mut g);
        g.is("no", "udp", &["203.0.113.7:7"]);
        ip("route del 203.0.113.7/32");
        g.is("yes", "udp", &["203.0.113.7:7"]);

        // and one with a table and rules of its own
        ip("link set vpn0 up");
        ip("route add default dev vpn0 table 51820");
        ip("rule add not fwmark 51820 table 51820");
        ip("rule add table main suppress_prefixlength 0");
        everywhere(&mut g);
        g.is("no", "udp", &["10.9.0.1:7"]);
        ip("rule del not fwmark 51820 table 51820");
        ip("rule del table main suppress_prefixlength 0");

        // a VPN that links computers, by itself and with the internet through it
        for exit in [false, true] {
            ip("addr add 100.101.1.2/32 dev link0");
            ip("addr add 25.1.2.3/8 dev link0");
            ip("addr add fd7a:115c:a1e0::2/128 dev link0 nodad");
            ip("link set link0 up");
            ip("route add 100.64.0.0/10 dev link0 table 52");
            ip("route add 203.0.113.0/24 dev link0 table 52");
            ip("route add 2001:db8:55::/48 dev link0 table 52");
            if exit {
                ip("route add default dev link0 table 52");
            }
            ip("rule add table 52 pref 5270");
            ip("-6 rule add table 52 pref 5270");
            everywhere(&mut g);
            g.is("no", "udp", &["25.9.9.9:7", "100.101.1.2:7", "100.101.7.7:7", "203.0.113.9:7", "[2001:db8:55::9]:7", "[fd7a:115c:a1e0::9]:7"]);
            ip("rule del table 52 pref 5270");
            ip("-6 rule del table 52 pref 5270");
            ip("link set link0 down");
            ip("addr flush dev link0");
            g.is("yes", "udp", &["25.9.9.9:7", "203.0.113.9:7", "[2001:db8:55::9]:7"]);
        }

        // what was on the internet gets a way of its own: it isn't heard any more either, by what listened before
        ip("route add 198.51.100.0/24 via 192.168.7.1");
        g.is("no", "udp", &["198.51.100.9:7"]);
        // (each socket is told in its turn)
        becomes(("no".into(), String::new()), || (come(&mut router, "198.51.100.9:0", home), g.ask("heard ")));
        ip("route del 198.51.100.0/24");
        becomes(("yes".into(), "tcp:198.51.100.9 udp:198.51.100.9".into()), || (come(&mut router, "198.51.100.9:0", home), g.ask("heard ")));

        // only this computer's own address is told, and the rest of the home is reached by the router
        ip("addr del 2001:db8:7::2/64 dev home0");
        ip("addr add 2001:db8:7::2/128 dev home0 nodad");
        g.is("no", "udp", &["[2001:db8:7::77]:7"]);

        // no way at all
        ip("link set home0 down");
        g.is("no", "udp", &["8.8.8.8:7"]);
        g.is("yes", "tcp", &["127.0.0.1:4100"]);
        g.end();
        router.end();
        assert!(over(Some(Duration::from_secs(10))));
        let _ = std::fs::remove_file(names);
    }

    #[test]
    fn made_up_networks() {
        let can = |c: &str, a: &[&str]| Command::new(c).args(a).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        if !can("unshare", &["-rn", "true"]) || !can("ip", &["-V"]) || !can("nsenter", &["-V"]) {
            return eprintln!("left out: this computer gives a test no networks of its own");
        }
        let o = Command::new("unshare").arg("-rn").args(this_test("networks")).output().unwrap();
        assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    }
}
