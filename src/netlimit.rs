//! What a game may reach: everything, only the internet (remote.rs), only the local network, or only this computer.
//!
//! A game that is limited starts under a seccomp filter: the calls that name an address (connect, sendto, sendmsg, sendmmsg) wait
//! for an answer from this process, which looks at the address and lets the call go on or refuses it at once ("network
//! unreachable"). Nothing else a game does is slower, nothing needs root, and all that the game starts is limited with it.
//! Incoming connections are left alone but with "Internet only, no local", and so are sockets that aren't the network's.
//!
//! The filter needs no_new_privs, so programs that become root when they start can't inside it (fusermount: consoles.rs unpacks
//! AppImages for it).
use crate::apps::App;
use crate::consoles::Console;
use crate::others::Source;
use crate::runtime::Runtime;
use crate::settings::Settings;
use crate::wingames::{GameKind, Runner, WinGame};
use serde::{Deserialize, Serialize};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

mod remote;
use remote::Remote;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Net {
    #[default]
    Internet,
    /// Only what is on the internet: neither this computer nor its networks, VPNs that link computers among them.
    Remote,
    /// This computer, the networks it is in, and VPNs.
    Lan,
    /// Only this computer.
    None,
}

/// Set for what runs limited, with the key of its level: a Wine that is there already can be told from one of another level.
pub const VAR: &str = "POGUE_NET";

impl Net {
    pub const ALL: [Net; 4] = [Net::Internet, Net::Remote, Net::Lan, Net::None];

    pub fn key(self) -> &'static str {
        match self {
            Net::Internet => "internet",
            Net::Remote => "remote",
            Net::Lan => "lan",
            Net::None => "none",
        }
    }
    pub fn from_key(k: &str) -> Option<Net> {
        Net::ALL.into_iter().find(|n| n.key() == k)
    }
    pub fn label(self) -> &'static str {
        match self {
            Net::Internet => n!("Internet"),
            Net::Remote => n!("Internet only, no local"),
            Net::Lan => n!("Local network only"),
            Net::None => n!("No network"),
        }
    }
    /// What it means, in a line.
    pub fn about(self) -> &'static str {
        match self {
            Net::Internet => n!("Games can use the internet and the local network."),
            Net::Remote => n!("Games can use the internet, but reach nothing else on this computer, in your network or in a VPN that links computers."),
            Net::Lan => n!("Games reach other computers in your network and in a VPN, but nothing on the internet."),
            Net::None => n!("Games reach nothing outside this computer: no internet and no LAN games."),
        }
    }
    /// A game's level: its own, else what is suggested for it, else the setting for what it runs on, else the one for all.
    pub fn of(own: Option<Net>, suggested: Option<Net>, on: On) -> Net {
        own.or(suggested).unwrap_or_else(|| Settings::load().net_on(on))
    }
}

/// What games run on, each with a level of its own in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    /// Store apps, and the Windows games that run on it.
    WinePogue,
    Other(crate::runners::Family),
    Umu,
    /// DOS and Windows 3.x games, and whole Windows installations.
    Dos,
    Android,
    Console(Console),
}

impl On {
    pub fn all() -> impl Iterator<Item = On> {
        [On::WinePogue].into_iter().chain(crate::runners::Family::ALL.map(On::Other)).chain([On::Umu, On::Dos, On::Android]).chain(Console::ALL.map(On::Console))
    }
    /// What it is called in Pogue's settings.
    pub fn key(self) -> &'static str {
        match self {
            On::WinePogue => crate::wingames::OURS,
            On::Other(f) => f.key(),
            On::Umu => "umu",
            On::Dos => "dos",
            On::Android => "android",
            On::Console(c) => c.source().key(),
        }
    }
    pub fn from_key(k: &str) -> Option<On> {
        On::all().find(|o| o.key() == k)
    }
    pub fn label(self) -> &'static str {
        match self {
            On::WinePogue => "wine-pogue",
            On::Other(f) => f.name(),
            On::Umu => crate::i18n::tr(Runner::Umu.label()),
            On::Dos => t!("DOS and old Windows"),
            On::Android => t!("Android"),
            On::Console(Console::Adventure) => crate::consoles::System::Adventure.name(),
            On::Console(c) => c.label(),
        }
    }
    /// What its games may reach where nothing was chosen for it, with this for all games. Those of the Xbox 360 and the PlayStation 3
    /// are on the internet only where that was asked for: their servers are gone, and few ask for others.
    pub fn usual(self, all: Net) -> Net {
        match (self, all) {
            (On::Console(Console::Xbox360 | Console::Ps3), Net::Internet) => Net::Lan,
            (On::Console(Console::Xbox360 | Console::Ps3), Net::Remote) => Net::None,
            _ => all,
        }
    }
    /// Whether it is on this computer.
    pub fn is_here(self) -> bool {
        match self {
            On::WinePogue | On::Dos => Runtime::current(&Settings::load()).installed(),
            On::Other(f) => f.installed(),
            On::Umu => crate::wingames::umu().is_some(),
            On::Android => crate::android::installed(),
            On::Console(c) => c.installed(),
        }
    }
    /// What this game runs on, with this runner.
    pub fn with(g: &WinGame, runner: Runner) -> On {
        match runner {
            _ if g.os.is_some() || g.kind() != GameKind::Windows => On::Dos,
            Runner::Umu => On::Umu,
            Runner::Other(f) => On::Other(f),
            Runner::WinePogue | Runner::Default => On::WinePogue,
        }
    }
    pub fn of_game(g: &WinGame) -> On {
        On::with(g, crate::runners::effective(g))
    }
}

/// A game's level as it is saved in its options, as `net`. An older Pogue doesn't know "remote", and would let the game reach more:
/// it finds the level it knows that allows no more, and the word itself is beside it, as `net_level`. For a field that is `flatten`.
pub mod saved {
    use super::Net;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    /// The word for an older Pogue, and what it stands for.
    pub fn words(n: Net) -> (&'static str, Option<&'static str>) {
        match n {
            Net::Remote => (Net::None.key(), Some(n.key())),
            _ => (n.key(), None),
        }
    }
    /// The level these stand for. (Beside another word it was left there by a Pogue that doesn't know it, and what that wrote is newer.)
    pub fn level(word: &str, beside: Option<&str>) -> Option<Net> {
        let n = Net::from_key(word)?;
        Some(beside.filter(|_| n == Net::None).and_then(Net::from_key).unwrap_or(n))
    }

    #[derive(Serialize, Deserialize, Default)]
    #[serde(default)]
    struct Words {
        #[serde(skip_serializing_if = "Option::is_none")]
        net: Option<serde_json::Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        net_level: Option<serde_json::Value>,
    }
    pub fn serialize<S: Serializer>(n: &Option<Net>, s: S) -> Result<S::Ok, S::Error> {
        let (net, beside) = n.map(words).unzip();
        Words { net: net.map(Into::into), net_level: beside.flatten().map(Into::into) }.serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Net>, D::Error> {
        let w = Words::deserialize(d)?;
        // (a word is a newer Pogue's; anything else is damage, where the game may have been limited)
        Ok(match w.net {
            Some(serde_json::Value::String(k)) => level(&k, w.net_level.as_ref().and_then(|b| b.as_str())),
            None | Some(serde_json::Value::Null) => None,
            _ => Some(Net::None),
        })
    }
}

/// The same for the setting for all games, `games_net`: without one that can be read there is an error.
pub mod saved_all {
    use super::{saved, Net};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Words {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        games_net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        games_net_level: Option<serde_json::Value>,
    }
    pub fn serialize<S: Serializer>(n: &Net, s: S) -> Result<S::Ok, S::Error> {
        let (word, beside) = saved::words(*n);
        Words { games_net: Some(word.into()), games_net_level: beside.map(Into::into) }.serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Net, D::Error> {
        let w = Words::deserialize(d)?;
        let Some(word) = w.games_net else { return Ok(Net::default()) };
        saved::level(&word, w.games_net_level.as_ref().and_then(|b| b.as_str())).ok_or_else(|| serde::de::Error::custom("no level of the network")) // not translated: never shown
    }
}

/// And for those for what games run on, `runners_net`, each as a word.
pub mod saved_runners {
    use super::{saved, Net};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    #[derive(Serialize, Deserialize)]
    struct Words {
        #[serde(default)]
        runners_net: BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        runners_net_level: BTreeMap<String, serde_json::Value>,
    }
    pub fn serialize<S: Serializer>(all: &BTreeMap<String, String>, s: S) -> Result<S::Ok, S::Error> {
        let mut w = Words { runners_net: all.clone(), runners_net_level: BTreeMap::new() };
        for (on, word) in &mut w.runners_net {
            if let Some((older, Some(beside))) = Net::from_key(word).map(saved::words) {
                *word = older.into();
                w.runners_net_level.insert(on.clone(), beside.into());
            }
        }
        w.serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, String>, D::Error> {
        let mut w = Words::deserialize(d)?;
        for (on, word) in &mut w.runners_net {
            if let Some(n) = saved::level(word, w.runners_net_level.get(on).and_then(|b| b.as_str())) {
                *word = n.key().into();
            }
        }
        Ok(w.runners_net)
    }
}

// --------------------------------------------------------------------------------------------------------- Wine's side

/// What wine-pogue reads: "lan" for the local network only, "remote" for the internet only.
pub const WINE_NET: &str = "WINE_UWP_NET";
/// And for no network at all, for longer.
pub const WINE_BLOCK_NET: &str = "WINE_UWP_BLOCK_NET";

/// Tells wine-pogue what a game may reach. What comes back is what the filter still has to see to: a wine-pogue that knows the
/// level limits each of its programs by itself, but not DOSBox (`native`), which isn't one of them.
pub fn on_wine_pogue(cmd: &mut Command, rt: &Runtime, net: Net, native: bool) -> Net {
    let itself = match net {
        Net::Internet => return net,
        Net::Remote | Net::Lan => {
            cmd.env(WINE_NET, net.key());
            if net == Net::Remote {
                // (this one wins, and an older Pogue is told of it: `saved`)
                cmd.env_remove(WINE_BLOCK_NET);
            }
            rt.knows_net(net)
        }
        Net::None => {
            cmd.env(WINE_BLOCK_NET, "1");
            true
        }
    };
    if itself && !native { Net::Internet } else { net }
}

/// The level that a prefix's wineserver was started with, if one runs. It makes the connections of all that runs in the prefix.
fn server_level(prefix: &Path) -> Option<Net> {
    let prefix = prefix.canonicalize().unwrap_or_else(|_| prefix.into());
    let me = unsafe { libc::getuid() };
    std::fs::read_dir("/proc").ok()?.flatten().filter(|e| e.file_name().as_encoded_bytes()[0].is_ascii_digit()).find_map(|e| {
        use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
        let at = e.path();
        if e.metadata().ok()?.uid() != me || !std::fs::read_to_string(at.join("comm")).ok()?.starts_with("wineserver") {
            return None;
        }
        let env = std::fs::read(at.join("environ")).ok()?;
        let var = |k: &str| env.split(|b| *b == 0).find_map(|v| v.strip_prefix(k.as_bytes())?.strip_prefix(b"=").map(<[u8]>::to_vec));
        let its = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(&var("WINEPREFIX")?));
        (its.canonicalize().unwrap_or(its) == prefix).then(|| var(VAR).and_then(|v| Net::from_key(std::str::from_utf8(&v).ok()?)).unwrap_or_default())
    })
}

/// Waits for a wineserver that is about to end and was started with another level than `net`: it would go on connecting as it was
/// told. False when it stays, as another game runs in the prefix.
pub fn server_fits(prefix: &Path, net: Net) -> bool {
    let begun = Instant::now();
    while server_level(prefix).is_some_and(|n| n != net) {
        if begun.elapsed() > Duration::from_secs(12) || crate::play::stop_requested() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

/// Why a game wasn't started: `usual`, unless it is the limit that couldn't be made.
pub fn why(net: Net, e: &io::Error, usual: impl FnOnce() -> String) -> String {
    match e.get_ref().and_then(|e| e.downcast_ref::<NoFilter>()) {
        Some(NoFilter(e)) if net != Net::Internet => t!("This computer's Linux can't limit what a game reaches ({e}), so the game wasn't started. Choose \"Internet\" as its network setting to play it.", e),
        _ => usual(),
    }
}

/// Why a game doesn't start when `server_fits` said no.
pub fn other_level() -> String {
    t!("Another game in the same prefix is running with another network setting. Close it first, or give both the same setting.").into()
}

/// What a console's game is started with: its level, and what is said to the runner of it. One that stays off the internet by itself
/// until it is told otherwise isn't limited for that, unless a limit was chosen.
pub fn for_console(c: Console, own: Option<Net>, s: &Settings) -> (Net, Option<&'static str>) {
    let on = On::Console(c);
    let net = own.unwrap_or_else(|| s.net_on(on));
    if on.usual(Net::Internet) == Net::Internet {
        return (net, None);
    }
    match net {
        Net::Internet | Net::Remote => (net, crate::instances::knows(c, "internet").then_some("internet=on")),
        Net::Lan if own.or(s.runner_net(on)).is_none() && s.games_net == Net::Internet => (Net::Internet, None),
        _ => (net, None),
    }
}

/// Why a game can't meet others in the local network, if its level keeps it from that.
pub fn too_far(title: &str, net: Net) -> Option<String> {
    matches!(net, Net::Remote | Net::None).then(|| t!("{title} can't play with other computers in your network: its network setting is \"{level}\". Choose \"Internet\" or \"Local network only\" for it first.", title, level = crate::i18n::tr(net.label())))
}

/// The same for a game of the library, whatever it runs on.
pub fn not_nearby(a: &App) -> Option<String> {
    let net = match a.other.as_deref() {
        None => {
            let own = crate::export::app_options(&Runtime::current(&Settings::load()), a);
            Net::of(own.net, own.net_suggested(), On::WinePogue)
        }
        Some(g) if g.source == Source::Android => Net::of(crate::android::Options::load(g.native_id()).net, None, On::Android),
        Some(g) if g.source == Source::Windows => {
            let g = crate::wingames::load(g.native_id())?;
            Net::of(g.net, None, On::of_game(&g))
        }
        // (a launcher starts its games without a limit)
        Some(g) => {
            let c = Console::of(g.source)?;
            Net::of(crate::consoles::Options::load(c, g.native_id()).net, None, On::Console(c))
        }
    };
    too_far(a.title(), net)
}

// ------------------------------------------------------------------------------------------------------------- addresses

/// An address of one of this computer's interfaces, and how many bits of it are the network's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Attached(IpAddr, u32);

fn bits(a: IpAddr) -> (u128, u32) {
    match a {
        IpAddr::V4(a) => (u32::from(a).into(), 32),
        IpAddr::V6(a) => (a.into(), 128),
    }
}

impl Attached {
    fn has(&self, a: IpAddr) -> bool {
        let ((net, long), (a, other)) = (bits(self.0), bits(a));
        // (a network of everything is no network)
        long == other && self.1 > 0 && (net ^ a) >> (long - self.1.min(long)) == 0
    }
}

fn may_reach(net: Net, a: IpAddr, attached: &[Attached]) -> bool {
    let a = a.to_canonical();
    if net == Net::Internet || a.is_loopback() || a.is_unspecified() {
        return true;
    }
    // (Remote asks elsewhere)
    net == Net::Lan && (match a {
        IpAddr::V4(a) => {
            let o = a.octets();
            a.is_private() || a.is_link_local() || a.is_multicast() || a.is_broadcast() || o[0] == 100 && o[1] & 0xc0 == 64
        }
        IpAddr::V6(a) => a.is_unique_local() || a.is_unicast_link_local() || a.is_multicast(),
    } || attached.iter().any(|n| n.has(a)))
}

/// The networks this computer is in.
fn attached() -> Vec<Attached> {
    let mut all = Vec::new();
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return all;
        }
        let ip = |p: *const libc::sockaddr| -> Option<IpAddr> {
            if p.is_null() {
                return None;
            }
            match (*p).sa_family as i32 {
                libc::AF_INET => Some(Ipv4Addr::from(u32::from_be((*p.cast::<libc::sockaddr_in>()).sin_addr.s_addr)).into()),
                libc::AF_INET6 => Some(Ipv6Addr::from((*p.cast::<libc::sockaddr_in6>()).sin6_addr.s6_addr).into()),
                _ => None,
            }
        };
        let mut at = list;
        while !at.is_null() {
            if let (Some(a), Some(mask)) = (ip((*at).ifa_addr), ip((*at).ifa_netmask)) {
                all.push(Attached(a, bits(mask).0.count_ones()));
            }
            at = (*at).ifa_next;
        }
        libc::freeifaddrs(list);
    }
    all
}

/// Says when an address of this computer comes or goes, and with `routes` when a route or a rule does.
fn changes(routes: bool) -> io::Result<OwnedFd> {
    const RULES6: i32 = 1 << (19 - 1); // RTNLGRP_IPV6_RULE
    unsafe {
        let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, libc::NETLINK_ROUTE);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = OwnedFd::from_raw_fd(fd);
        let mut a: libc::sockaddr_nl = std::mem::zeroed();
        a.nl_family = libc::AF_NETLINK as _;
        a.nl_groups = (libc::RTMGRP_IPV4_IFADDR | libc::RTMGRP_IPV6_IFADDR) as u32;
        if routes {
            a.nl_groups |= (libc::RTMGRP_LINK | libc::RTMGRP_IPV4_ROUTE | libc::RTMGRP_IPV4_RULE | libc::RTMGRP_IPV6_ROUTE | RULES6) as u32;
        }
        if libc::bind(fd.as_raw_fd(), (&raw const a).cast(), std::mem::size_of_val(&a) as u32) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(fd)
    }
}

// ------------------------------------------------------------------------------------------------------------ the filter

/// The calls that are looked at, as each kind of program numbers them.
struct Calls {
    arch: u32,
    connect: u32,
    sendto: u32,
    sendmsg: u32,
    sendmmsg: u32,
    bind: u32,
    listen: u32,
    /// The one call for all of them that 32-bit programs have on x86.
    socketcall: Option<u32>,
    /// Bytes in a pointer.
    pointer: usize,
}

#[cfg(target_arch = "x86_64")]
const CALLS: [Calls; 2] = [
    Calls { arch: 0xc000_003e, connect: 42, sendto: 44, sendmsg: 46, sendmmsg: 307, bind: 49, listen: 50, socketcall: None, pointer: 8 },
    Calls { arch: 0x4000_0003, connect: 362, sendto: 369, sendmsg: 370, sendmmsg: 345, bind: 361, listen: 363, socketcall: Some(102), pointer: 4 },
];
#[cfg(target_arch = "aarch64")]
const CALLS: [Calls; 2] = [
    Calls { arch: 0xc000_00b7, connect: 203, sendto: 206, sendmsg: 211, sendmmsg: 269, bind: 200, listen: 201, socketcall: None, pointer: 8 },
    Calls { arch: 0x4000_0028, connect: 283, sendto: 290, sendmsg: 296, sendmmsg: 374, bind: 282, listen: 284, socketcall: None, pointer: 4 },
];
/// The same number everywhere. What goes through it never gets here: programs do without it when it isn't there.
const IO_URING_SETUP: u32 = 425;
/// socketcall's names for connect, sendto, sendmsg and sendmmsg, and for bind and listen.
const SOCKETCALLS: [u32; 6] = [3, 11, 16, 20, 2, 4];
/// How many of the calls only matter where what comes in is limited too.
const FOR_INCOMING: usize = 2;
/// Calls of the x32 kind, which nobody uses, have this in their number.
const X32: u32 = 0x4000_0000;

/// `incoming`: bind and listen are asked about too.
fn filter(incoming: bool) -> Vec<libc::sock_filter> {
    const LOAD: u32 = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    const IS: u32 = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    const LEAST: u32 = libc::BPF_JMP | libc::BPF_JGE | libc::BPF_K;
    const RETURN: u32 = libc::BPF_RET | libc::BPF_K;
    const NOT_THERE: u32 = libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32;
    let op = |code: u32, k: u32, jt: u8, jf: u8| libc::sock_filter { code: code as u16, jt, jf, k };
    let argument = |n: u32, half: u32| 16 + 8 * n + 4 * half;
    let mut all = vec![op(LOAD, 4, 0, 0)];
    for c in &CALLS {
        let mut part = vec![op(LOAD, 0, 0, 0)];
        // each: this answer when it is that call
        let answer = |part: &mut Vec<_>, n: u32, what: u32| part.extend([op(IS, n, 0, 1), op(RETURN, what, 0, 0)]);
        if cfg!(target_arch = "x86_64") && c.pointer == 8 {
            part.extend([op(LEAST, X32, 0, 1), op(RETURN, NOT_THERE, 0, 0)]);
        }
        for n in [c.connect, c.sendmsg, c.sendmmsg].into_iter().chain([c.bind, c.listen].into_iter().filter(|_| incoming)) {
            answer(&mut part, n, libc::SECCOMP_RET_USER_NOTIF);
        }
        answer(&mut part, IO_URING_SETUP, NOT_THERE);
        if let Some(n) = c.socketcall {
            let asked = &SOCKETCALLS[..SOCKETCALLS.len() - if incoming { 0 } else { FOR_INCOMING }];
            part.extend([op(IS, n, 0, 2 + 2 * asked.len() as u8), op(LOAD, argument(0, 0), 0, 0)]);
            asked.iter().for_each(|n| answer(&mut part, *n, libc::SECCOMP_RET_USER_NOTIF));
            part.push(op(RETURN, libc::SECCOMP_RET_ALLOW, 0, 0));
        }
        // (without an address it goes where the socket is connected to: what most games send goes on without waiting)
        part.extend([op(IS, c.sendto, 1, 0), op(RETURN, libc::SECCOMP_RET_ALLOW, 0, 0),
                     op(LOAD, argument(4, 0), 0, 0), op(IS, 0, 0, 2), op(LOAD, argument(4, 1), 0, 0), op(IS, 0, 1, 0),
                     op(RETURN, libc::SECCOMP_RET_USER_NOTIF, 0, 0), op(RETURN, libc::SECCOMP_RET_ALLOW, 0, 0)]);
        all.push(op(IS, c.arch, 0, part.len() as u8));
        all.extend(part);
    }
    all.push(op(RETURN, NOT_THERE, 0, 0));
    all
}

/// The filter couldn't be set up, and why.
#[derive(Debug)]
struct NoFilter(io::Error);

impl std::fmt::Display for NoFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for NoFilter {}

/// Limits the calling thread and all it starts, for good; the calls are answered through what comes back.
fn limit_this_thread(net: Net) -> io::Result<OwnedFd> {
    /// (a signal then doesn't take back a call that is being looked at: from Linux 5.19)
    const WAIT_KILLABLE_RECV: libc::c_ulong = 1 << 5;
    let mut f = filter(net == Net::Remote);
    let program = libc::sock_fprog { len: f.len() as u16, filter: f.as_mut_ptr() };
    let set = |flags: libc::c_ulong| unsafe { libc::syscall(libc::SYS_seccomp, libc::SECCOMP_SET_MODE_FILTER as libc::c_ulong, flags, &raw const program) };
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(io::Error::last_os_error());
        }
        let listener = libc::SECCOMP_FILTER_FLAG_NEW_LISTENER as libc::c_ulong;
        let mut fd = set(listener | WAIT_KILLABLE_RECV);
        if fd < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL) {
            fd = set(listener);
        }
        if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(OwnedFd::from_raw_fd(fd as RawFd)) }
    }
}

// ------------------------------------------------------------------------------------------------------------- answering

/// A call as the kernel hands it over (struct seccomp_notif).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Asked {
    id: u64,
    pid: u32,
    flags: u32,
    nr: i32,
    arch: u32,
    at: u64,
    args: [u64; 6],
}

#[repr(C)]
struct Answer {
    id: u64,
    val: i64,
    error: i32,
    flags: u32,
}

const RECV: u64 = 0xc050_2100;
const SEND: u64 = 0xc018_2101;
const CONTINUE: u32 = 1;

fn read(pid: u32, at: u64, to: &mut [u8]) -> io::Result<()> {
    let ours = libc::iovec { iov_base: to.as_mut_ptr().cast(), iov_len: to.len() };
    let theirs = libc::iovec { iov_base: at as *mut _, iov_len: to.len() };
    match unsafe { libc::process_vm_readv(pid as i32, &ours, 1, &theirs, 1, 0) } {
        n if n == to.len() as isize => Ok(()),
        n if n < 0 => Err(io::Error::last_os_error()),
        _ => Err(io::Error::from_raw_os_error(libc::EFAULT)),
    }
}

/// The address and the port in a sockaddr; None: not the network's. `sending`: one without a family is taken for IPv4 there, while for connect it
/// means to end the connection.
fn address(a: &[u8], sending: bool) -> Option<(IpAddr, u16)> {
    let family = u16::from_ne_bytes(a.get(..2)?.try_into().ok()?) as i32;
    let port = || Some(u16::from_be_bytes(a.get(2..4)?.try_into().ok()?));
    match family {
        libc::AF_INET6 => Some((<[u8; 16]>::try_from(a.get(8..24)?).ok()?.into(), port()?)),
        f if f == libc::AF_INET || sending && f == libc::AF_UNSPEC => Some((<[u8; 4]>::try_from(a.get(4..8)?).ok()?.into(), port()?)),
        _ => None,
    }
}

/// What a call is about.
#[derive(Default)]
struct Named {
    /// Where it sends to or connects with.
    to: Vec<(IpAddr, u16)>,
    socket: i32,
    /// The socket gets an address of its own, or listens.
    hears: bool,
}

fn named(q: &Asked) -> io::Result<Named> {
    let Some(c) = CALLS.iter().find(|c| c.arch == q.arch) else { return Ok(Named::default()) };
    let number = |at: u64, size: usize| -> io::Result<u64> {
        let mut b = [0; 8];
        read(q.pid, at, &mut b[..size])?;
        Ok(u64::from_le_bytes(b))
    };
    let one = |at: u64, long: u64, sending: bool| -> io::Result<Option<(IpAddr, u16)>> {
        let mut b = vec![0; long.min(28) as usize];
        if at == 0 || b.is_empty() {
            return Ok(None);
        }
        read(q.pid, at, &mut b)?;
        Ok(address(&b, sending))
    };
    let message = |at: u64| -> io::Result<Option<(IpAddr, u16)>> {
        let name = number(at, c.pointer)?;
        if name == 0 { Ok(None) } else { one(name, number(at + c.pointer as u64, 4)?, true) }
    };
    let messages = |at: u64, n: u64| -> io::Result<Vec<(IpAddr, u16)>> {
        let each = if c.pointer == 8 { 64 } else { 32 };
        (0..n.min(1024)).filter_map(|i| message(at + i * each).transpose()).collect()
    };
    let (nr, mut a) = (q.nr as u32, q.args);
    let mut what = [c.connect, c.sendto, c.sendmsg, c.sendmmsg, c.bind, c.listen].iter().position(|n| *n == nr);
    if c.socketcall == Some(nr) {
        what = SOCKETCALLS.iter().position(|n| u64::from(*n) == a[0]);
        let mut b = vec![0; 4 * what.map_or(0, |w| [3, 6, 3, 4, 3, 2][w])];
        read(q.pid, a[1], &mut b)?;
        for (a, b) in a.iter_mut().zip(b.chunks_exact(4)) {
            *a = u32::from_le_bytes(b.try_into().unwrap_or_default()).into();
        }
    }
    let long = |n: u64| n & 0xffff_ffff;
    let to = match what {
        Some(0) => one(a[1], long(a[2]), false)?.into_iter().collect(),
        Some(1) => one(a[4], long(a[5]), true)?.into_iter().collect(),
        Some(2) => message(a[1])?.into_iter().collect(),
        Some(3) => messages(a[1], long(a[2]))?,
        _ => vec![],
    };
    let hears = match what {
        // (nothing else's address matters: most of them are for sockets between programs)
        Some(4) => one(a[1], long(a[2]), true)?.is_some(),
        Some(5) => true,
        _ => false,
    };
    Ok(Named { to, socket: a[0] as i32, hears })
}

/// Answer until nothing that is limited runs any more.
fn answer(calls: OwnedFd, net: Net) {
    // (heard before they are read, so that none is missed in between)
    let changes = changes(net == Net::Remote).ok();
    let mut nets = attached();
    let mut remote = (net == Net::Remote).then(|| Remote::new(nets.clone(), changes.is_some()));
    if let Some(Err(e)) = &remote {
        eprintln!("pogue: the kernel can't be asked about its routes, so the game reaches nothing: {e}"); // not translated: for the log
    }
    let mut told = false;
    loop {
        let mut fds = [calls.as_raw_fd(), changes.as_ref().map_or(-1, |c| c.as_raw_fd())].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            continue;
        }
        if fds[1].revents != 0 {
            let mut b = [0u8; 8192];
            while unsafe { libc::recv(fds[1].fd, b.as_mut_ptr().cast(), b.len(), 0) } > 0 {}
            nets = attached();
            if let Some(Ok(r)) = &mut remote {
                r.changed(nets.clone());
            }
        }
        if fds[0].revents & libc::POLLIN != 0 {
            let mut q = Asked::default();
            if unsafe { libc::ioctl(calls.as_raw_fd(), RECV as _, &raw mut q) } != 0 {
                continue; // (a signal, or it is gone)
            }
            let said = match (named(&q), &mut remote) {
                (Ok(n), None) => if n.to.into_iter().all(|(a, _)| may_reach(net, a, &nets)) { Ok(()) } else { Err(libc::ENETUNREACH) },
                (Ok(n), Some(Ok(r))) if n.hears => if r.guard(q.pid, n.socket) { Ok(()) } else { Err(libc::EACCES) },
                (Ok(n), Some(Ok(r))) => n.to.into_iter().try_for_each(|(a, port)| r.may_reach(a, port, q.pid, n.socket)),
                (Ok(n), Some(Err(_))) => if n.to.is_empty() && !n.hears { Ok(()) } else { Err(libc::ENETUNREACH) },
                // (a pointer to nowhere: the kernel says so itself)
                (Err(e), _) if e.raw_os_error() == Some(libc::EFAULT) => Ok(()),
                (Err(e), _) => {
                    if !std::mem::replace(&mut told, true) {
                        eprintln!("pogue: what process {} sends can't be looked at, and is refused: {e}", q.pid); // not translated: for the log
                    }
                    Err(libc::ENETUNREACH)
                }
            };
            let a = match said {
                Ok(()) => Answer { id: q.id, val: 0, error: 0, flags: CONTINUE },
                Err(e) => Answer { id: q.id, val: 0, error: -e, flags: 0 },
            };
            unsafe { libc::ioctl(calls.as_raw_fd(), SEND as _, &raw const a) };
        } else if fds[0].revents != 0 {
            return;
        }
    }
}

// -------------------------------------------------------------------------------------------------------------- starting

/// The children started here, which are waited for where they were started.
static OURS: Mutex<Vec<i32>> = Mutex::new(Vec::new());
static CHILD_ENDED: AtomicI32 = AtomicI32::new(-1);
/// Those that answer, each until nothing it is asked by runs any more.
static ANSWERING: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

extern "C" fn on_child(_: libc::c_int) {
    let fd = CHILD_ENDED.load(Ordering::Relaxed);
    unsafe {
        let e = *libc::__errno_location();
        libc::write(fd, [1u64].as_ptr().cast(), 8);
        *libc::__errno_location() = e;
    }
}

/// How many filters a process is under (one that has ended too).
fn filters(status: &str) -> Option<u32> {
    status.lines().find_map(|l| l.strip_prefix("Seccomp_filters:"))?.trim().parse().ok()
}

/// What a game leaves behind (its wineserver, a program whose launcher has ended) becomes this process's child: only what
/// descends from it may be looked at where Yama is on, as on most systems. Each is let go when it ends, or it would still count as
/// running.
fn adopt() -> io::Result<()> {
    static DONE: Mutex<bool> = Mutex::new(false);
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    if *done {
        return Ok(());
    }
    unsafe {
        let fd = libc::eventfd(0, libc::EFD_CLOEXEC);
        if fd < 0 || libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) != 0 {
            return Err(io::Error::last_os_error());
        }
        CHILD_ENDED.store(fd, Ordering::Relaxed);
        let mut a: libc::sigaction = std::mem::zeroed();
        a.sa_sigaction = on_child as extern "C" fn(libc::c_int) as usize;
        a.sa_flags = libc::SA_RESTART | libc::SA_NOCLDSTOP;
        libc::sigaction(libc::SIGCHLD, &a, std::ptr::null_mut());
        std::thread::spawn(move || loop {
            let mut n = 0u64;
            if libc::read(fd, (&raw mut n).cast(), 8) == 8 {
                let ours = OURS.lock().unwrap_or_else(|e| e.into_inner());
                orphans().into_iter().filter(|p| !ours.contains(p)).for_each(|p| {
                    libc::waitpid(p, std::ptr::null_mut(), libc::WNOHANG);
                });
                drop(ours);
                // (all of /proc was looked through: what ends meanwhile is counted up, and taken together)
                std::thread::sleep(Duration::from_millis(250));
            }
        });
    }
    *done = true;
    Ok(())
}

/// This process's children that have ended and were limited, which only what a game started is.
fn orphans() -> Vec<i32> {
    let me = std::process::id().to_string();
    let own = std::fs::read_to_string("/proc/self/status").ok().and_then(|s| filters(&s)).unwrap_or(0);
    let ended = |pid: i32| {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let field = |k: &str| status.lines().find_map(|l| l.strip_prefix(k)).map(str::trim);
        (field("PPid:")? == me && field("State:")?.starts_with('Z') && filters(&status)? > own).then_some(pid)
    };
    std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| ended(e.file_name().to_str()?.parse().ok()?)).collect()
}

/// Start a game with no more of the network than this. Its child is this process's as with `spawn`, and is waited for as ever;
/// this process has to stay for as long as the game does (without it, whatever would be asked is refused).
pub fn spawn(mut cmd: Command, net: Net) -> io::Result<Child> {
    if net == Net::Internet {
        return cmd.spawn();
    }
    cmd.env(VAR, net.key());
    adopt()?;
    let (tell, told) = mpsc::channel();
    let (hand, taken) = mpsc::channel();
    let answers = std::thread::Builder::new().name("network".into()).spawn(move || {
        if let Ok(calls) = taken.recv() {
            answer(calls, net);
        }
    })?;
    ANSWERING.lock().unwrap_or_else(|e| e.into_inner()).push(answers);
    // a thread of its own is limited, and what it starts with it: the rest of Pogue isn't
    std::thread::Builder::new().name("limited".into()).spawn(move || {
        let mut start = || {
            let _ = hand.send(limit_this_thread(net).map_err(|e| io::Error::other(NoFilter(e)))?);
            let mut ours = OURS.lock().unwrap_or_else(|e| e.into_inner());
            let child = cmd.spawn()?;
            ours.push(child.id() as i32);
            Ok(child)
        };
        let child = start();
        let pid = child.as_ref().ok().map(Child::id);
        let _ = tell.send(child);
        // (a program may have asked to end when the thread that started it does. It is left there for whoever waits for it)
        if let Some(pid) = pid {
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            while unsafe { libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOWAIT) } != 0
                && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {}
        }
    })?;
    told.recv().unwrap_or_else(|_| Err(io::ErrorKind::BrokenPipe.into()))
}

/// Whether all that was started limited has ended, waiting for this long at most: Wine still saves a moment after its game.
pub fn over(most: Option<Duration>) -> bool {
    let begun = Instant::now();
    loop {
        if ANSWERING.lock().unwrap_or_else(|e| e.into_inner()).iter().all(|t| t.is_finished()) {
            return true;
        }
        if most.is_some_and(|m| begun.elapsed() > m) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;
    use std::process::Stdio;

    #[test]
    fn what_each_level_reaches() {
        let nets = [Attached("203.0.113.5".parse().unwrap(), 24), Attached("2001:db8:7::2".parse().unwrap(), 64), Attached("0.0.0.0".parse().unwrap(), 0)];
        let may = |net, a: &str| may_reach(net, a.parse().unwrap(), &nets);
        for a in ["127.0.0.1", "127.9.9.9", "::1", "0.0.0.0", "::", "::ffff:127.0.0.1"] {
            assert!(Net::ALL.into_iter().all(|n| may(n, a)), "{a}");
        }
        for a in ["10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.3.4", "100.64.0.1", "100.127.255.255", "224.0.0.251", "239.255.255.250", "255.255.255.255",
                  "fe80::1", "fd00::1", "fc00::1", "ff02::fb", "::ffff:192.168.1.1", "203.0.113.200", "2001:db8:7::99", "::ffff:203.0.113.9"] {
            assert!(may(Net::Lan, a) && may(Net::Internet, a) && !may(Net::None, a), "{a}");
        }
        for a in ["1.1.1.1", "172.15.255.255", "172.32.0.0", "100.63.255.255", "100.128.0.0", "192.167.1.1", "169.253.1.1", "203.0.114.1", "2001:db8:8::1", "2606:4700::1111", "::ffff:8.8.8.8",
                  "fec0::1", "64:ff9b::808:808"] {
            assert!(!may(Net::Lan, a) && may(Net::Internet, a) && !may(Net::None, a), "{a}");
        }
        assert!(attached().iter().any(|a| a.0.is_loopback()));
    }

    #[test]
    fn addresses_as_programs_write_them() {
        let four = |family: u16| [&family.to_ne_bytes()[..], &[0, 9, 192, 0, 2, 1], &[0; 8]].concat();
        let told: (IpAddr, u16) = ("192.0.2.1".parse().unwrap(), 9);
        assert_eq!(address(&four(libc::AF_INET as u16), false), Some(told));
        assert_eq!((address(&four(0), true), address(&four(0), false)), (Some(told), None));
        assert_eq!(address(&four(libc::AF_UNIX as u16), true), None);
        assert_eq!((address(&four(libc::AF_INET as u16)[..6], true), address(&[2], true), address(&[], true)), (None, None, None));
    }

    /// Not a test: what the one below starts limited.
    #[test]
    #[ignore]
    fn inside() {
        let refused = |a: &str| UdpSocket::bind("0.0.0.0:0").unwrap().send_to(b"x", (a, 9)).err().and_then(|e| e.raw_os_error()) == Some(libc::ENETUNREACH);
        assert!(refused("192.0.2.1") && !refused("127.0.0.1"));
        assert_eq!(std::env::var(VAR).as_deref(), Ok("none"));
        assert!(refused("10.0.0.1"));
        // what it leaves behind is limited too, and doesn't stay a zombie
        Command::new("sh").args(["-c", "sleep 0.3 & echo $!"]).status().unwrap();
        std::process::exit(7);
    }

    #[test]
    fn a_limited_program() {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--ignored", "--exact", "netlimit::tests::inside", "--nocapture"]).stdout(Stdio::piped());
        let begun = Instant::now();
        let out = spawn(c, Net::None).unwrap().wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).to_string();
        assert_eq!(out.status.code(), Some(7), "{said}");
        let left: i32 = said.lines().find_map(|l| l.trim().parse().ok()).unwrap();
        assert!(over(Some(Duration::from_secs(20))) && begun.elapsed() < Duration::from_secs(20));
        let there = || std::path::Path::new(&format!("/proc/{left}")).exists();
        while there() && begun.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!there());
        // and this process isn't
        assert!(std::fs::read_to_string("/proc/thread-self/status").unwrap().contains("NoNewPrivs:\t0"));
        assert!(matches!(spawn(Command::new("/nonexistent"), Net::Lan), Err(e) if e.kind() == io::ErrorKind::NotFound));
    }

    #[test]
    fn choices_as_saved() {
        #[derive(Serialize, Deserialize)]
        struct Has {
            #[serde(flatten, with = "saved")]
            net: Option<Net>,
        }
        /// As a Pogue has it that doesn't know "remote".
        #[derive(Deserialize)]
        struct Had {
            net: Option<String>,
        }
        let read = |t: &str| serde_json::from_str::<Has>(t).unwrap().net;
        assert_eq!((read("{}"), read(r#"{"net":"lan"}"#), read(r#"{"net":"tomorrow"}"#), read(r#"{"net":null}"#)), (None, Some(Net::Lan), None, None));
        assert_eq!(read(r#"{"net":5}"#), Some(Net::None));
        assert_eq!(serde_json::to_string(&Has { net: Some(Net::None) }).unwrap(), r#"{"net":"none"}"#);
        assert_eq!(serde_json::to_string(&Has { net: None }).unwrap(), "{}");
        // one that an older Pogue would take for no choice: for that it is no network
        let t = serde_json::to_string(&Has { net: Some(Net::Remote) }).unwrap();
        assert_eq!((serde_json::from_str::<Had>(&t).unwrap().net.as_deref(), read(&t)), (Some("none"), Some(Net::Remote)));
        assert_eq!((read(r#"{"net":"remote"}"#), read(r#"{"net":"none","net_level":"tomorrow"}"#)), (Some(Net::Remote), Some(Net::None)));
        // (changed since, by one that left the other word there)
        assert_eq!((read(r#"{"net":"lan","net_level":"remote"}"#), read(r#"{"net_level":"remote"}"#)), (Some(Net::Lan), None));
        // the settings of a Pogue from before there was this, and of a newer one
        let s: Settings = serde_json::from_str(r#"{"lan_peers":"a"}"#).unwrap();
        assert!(s.games_net == Net::Internet && s.net_anyway.is_empty());
        let s: Settings = Settings::read(br#"{"lan_peers":"a","games_net":"tomorrow","runners_net":{"psx":"lan"}}"#);
        assert!(s.games_net == Net::None && s.lan_peers == "a" && s.net_on(On::Console(Console::Psx)) == Net::Lan);
        let mut s = Settings { games_net: Net::Remote, lan_peers: "a".into(), ..Default::default() };
        s.set_runner_net(On::Android, Some(Net::Remote));
        s.set_runner_net(On::Dos, Some(Net::Internet));
        s.runners_net.insert("toaster".into(), "tomorrow".into());
        let t = serde_json::to_vec(&s).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&t).unwrap();
        assert_eq!((&v["games_net"], &v["games_net_level"]), (&"none".into(), &"remote".into()));
        assert_eq!(v["runners_net"], serde_json::json!({ "android": "none", "dos": "internet", "toaster": "tomorrow" }));
        assert_eq!(v["runners_net_level"], serde_json::json!({ "android": "remote" }));
        let back = Settings::read(&t);
        assert!(back.games_net == Net::Remote && back.runners_net == s.runners_net && back.lan_peers == "a" && back.net_on(On::Umu) == Net::Remote && back.net_on(On::Dos) == Net::Internet);
        let v = serde_json::to_value(Settings::default()).unwrap();
        assert!(v["games_net"] == "internet" && v["runners_net"] == serde_json::json!({}) && v.get("games_net_level").is_none() && v.get("runners_net_level").is_none());
        // the Xbox 360's are on the internet only where that was asked for
        let xbox = |all, runner, own| {
            let mut s = Settings { games_net: all, ..Default::default() };
            s.set_runner_net(On::Console(Console::Xbox360), runner);
            (s.net_on(On::Console(Console::Xbox360)), for_console(Console::Xbox360, own, &s).0)
        };
        assert_eq!((xbox(Net::Internet, None, None), xbox(Net::Internet, Some(Net::Lan), None)), ((Net::Lan, Net::Internet), (Net::Lan, Net::Lan)));
        assert_eq!((xbox(Net::Remote, None, None), xbox(Net::Lan, None, None)), ((Net::None, Net::None), (Net::Lan, Net::Lan)));
        assert_eq!((xbox(Net::None, Some(Net::Internet), None), xbox(Net::Internet, None, Some(Net::Remote))), ((Net::Internet, Net::Internet), (Net::Lan, Net::Remote)));
        assert_eq!((xbox(Net::Internet, None, Some(Net::Lan)), for_console(Console::Psx, None, &Settings::default())), ((Net::Lan, Net::Lan), (Net::Internet, None)));
        // and so are the PlayStation 3's
        assert_eq!((Settings::default().net_on(On::Console(Console::Ps3)), for_console(Console::Ps3, None, &Settings::default())), (Net::Lan, (Net::Internet, None)));
        // each has a name of its own
        let keys: std::collections::BTreeSet<_> = On::all().map(On::key).collect();
        assert_eq!(keys.len(), On::all().count());
        assert!(On::all().all(|o| On::from_key(o.key()) == Some(o)));
    }
}
