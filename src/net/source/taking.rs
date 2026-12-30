//! Taking files from others. All that are there are asked at once for what is wanted, and it comes from one after the other: one
//! that is slow, goes away or sends something else is left alone, and the next one, or the internet, carries on where it
//! stopped. A file counts only whole and with its checksum; one that came from several is begun again from a single one if it
//! has another, so that the one that sent something wrong is known.
use super::super::identity::Identity;
use super::super::proto::{self, Hello, Msg};
use super::super::wire::{Channel, Frame};
use super::super::{reach, signed};
use super::giving::MOST_SUMS;
use super::{around, held, Near};
use crate::downloads;
use std::collections::HashMap;
use std::io::{Seek, Write};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long one may take to answer, and all of them together.
const CONNECT: Duration = Duration::from_millis(2000);
const ASK: Duration = Duration::from_millis(3000);
const ENOUGH: Duration = Duration::from_millis(300);
/// How long one that sends may say nothing.
const SILENT: Duration = if cfg!(test) { Duration::from_secs(1) } else { Duration::from_secs(10) };
/// The internet is mostly quicker than less than this a second, over so long. Without the internet nearly anything will do.
const QUICK: u64 = if cfg!(test) { 32 << 10 } else { 512 << 10 };
const ANY: u64 = 4 << 10;
const OVER: Duration = if cfg!(test) { Duration::from_millis(1500) } else { Duration::from_secs(8) };
const OVER_ANY: Duration = Duration::from_secs(60);
/// So long at most is one file tried for here while there is the internet, which goes on where this stopped.
const LONGEST: Duration = Duration::from_secs(600);
/// No file is larger, a picture no larger than this, and this much stays free.
pub const LARGEST: u64 = 2 << 30;
pub const PICTURE: u64 = 16 << 20;
const FREE: u64 = 1 << 30;
/// One that doesn't answer isn't asked again for a while; one that sent something wrong, for as long as Pogue runs.
const AWAY: Duration = Duration::from_secs(30);
/// One that went away in the middle of a file, or is too slow, comes last for longer.
const CUT: Duration = if cfg!(test) { AWAY } else { Duration::from_secs(600) };
/// How long one that serves others first is waited for in all, when there is nothing else.
const TURN: Duration = if cfg!(test) { Duration::from_secs(12) } else { Duration::from_secs(300) };
/// How many files this process gets at once.
const MOST_AT_ONCE: usize = 2;

/// By their IDs, and the addresses of those that sent something wrong (an ID is quickly made).
static LEFT_ALONE: Mutex<Vec<(String, Option<Instant>)>> = Mutex::new(Vec::new());
static NOW: Mutex<usize> = Mutex::new(0);

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Not {
    /// Nobody here has it, or could send it.
    Here,
    Stopped,
}

/// Whether there is something better than a slow computer here.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Else {
    Internet,
    Nothing,
}

fn leave_alone(id: &str, until: Option<Instant>) {
    let mut l = held(&LEFT_ALONE);
    l.retain(|(i, _)| i != id);
    l.push((id.into(), until));
}

/// It has just started again. (One that sent something wrong stays left alone.)
pub(in crate::net) fn is_back(id: &str) {
    held(&LEFT_ALONE).retain(|(i, t)| i != id || t.is_none());
}

/// `last`: there is nobody else to get it from, so only those that sent something wrong.
fn is_left_alone(n: &Near, last: bool) -> bool {
    let mut l = held(&LEFT_ALONE);
    l.retain(|(_, t)| t.is_none_or(|t| t > Instant::now()));
    let l: Vec<_> = l.iter().filter(|(_, t)| !last || t.is_none()).collect();
    l.iter().any(|(i, _)| *i == n.id) || !n.addrs.is_empty() && n.addrs.iter().all(|a| l.iter().any(|(i, _)| *i == a.ip().to_string()))
}

/// (Somebody else may have announced an address of its own under this one's name.)
fn is_bad_address(a: &SocketAddr) -> bool {
    held(&LEFT_ALONE).iter().any(|(i, _)| *i == a.ip().to_string())
}

struct Turn;

impl Turn {
    fn wait(stop: &dyn Fn() -> bool) -> Option<Turn> {
        loop {
            {
                let mut n = held(&NOW);
                if *n < MOST_AT_ONCE {
                    *n += 1;
                    return Some(Turn);
                }
            }
            if stop() {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *held(&NOW) -= 1;
    }
}

/// A connection to one that hands files on.
fn connect(id: &Identity, near: &Near, within: Duration) -> Result<Channel, String> {
    let mut why = "no address".to_string();
    for at in near.addrs.iter().filter(|a: &&SocketAddr| reach::near(a.ip()) && !is_bad_address(a)).take(4) {
        match Channel::connect(*at, id, within) {
            Ok(ch) if super::super::identity::fingerprint(&ch.remote) != near.id => why = "another computer than the one that was announced".into(),
            Ok(mut ch) => {
                // (no name, nor what runs here: this isn't about anybody)
                let mine = Hello { proto: proto::PROTOCOL, min_proto: proto::MIN_PROTOCOL, caps: vec![proto::SOURCE.into()], ..Default::default() };
                ch.all_within(Some(within));
                ch.send_json(&Msg::Hello(mine))?;
                super::is_at(&near.id, *at);
                return match ch.recv_json::<Msg>(proto::HELLO_LIMIT)? {
                    Msg::Hello(h) if h.can(proto::SOURCE) && !h.can(proto::ARCADE) => Ok(ch),
                    _ => Err("it doesn't hand files on".into()),
                };
            }
            Err(e) => why = e,
        }
    }
    Err(why)
}

struct Link {
    near: Near,
    /// None: it is made again for the next file.
    ch: Option<Channel>,
    held: HashMap<String, u64>,
    /// How long it was waited for already while it served others.
    waited: Duration,
}

/// Everybody here who has some of what is wanted.
pub struct Round {
    id: Identity,
    links: Vec<Link>,
    /// The internet didn't have it: those that were slow or away before are asked too, and may take longer to answer.
    last: bool,
}

enum Came {
    All,
    /// It hasn't got it (any more), or no hand free.
    Nothing { later: bool },
}

/// How a file didn't come.
enum Bad {
    Stopped,
    /// It has gone, or is too slow: what came is good as far as anybody knows.
    Away(String),
    /// The disk here, which another computer doesn't change.
    Disk(String),
}

impl Round {
    /// Ask all of them, at once.
    pub fn ask(sums: &[String]) -> Round {
        Round::ask_these(around(), sums, false)
    }

    fn ask_these(near: Vec<Near>, sums: &[String], last: bool) -> Round {
        // (nobody has to know who asks)
        match Identity::for_now() {
            Ok(id) => Round::ask_as(id, near, sums, last),
            Err(_) => Round { id: Identity { private: [0; 32], public: [0; 32] }, links: Vec::new(), last },
        }
    }

    pub(super) fn ask_as(id: Identity, near: Vec<Near>, sums: &[String], last: bool) -> Round {
        let patience = if last { 4 } else { 1 };
        let (tx, rx) = channel();
        let near: Vec<Near> = near.into_iter().filter(|n| !is_left_alone(n, last)).collect();
        for n in near {
            let (tx, id, sums) = (tx.clone(), id.clone(), sums.to_vec());
            std::thread::spawn(move || {
                let r = connect(&id, &n, CONNECT * patience).and_then(|mut ch| {
                    let mut held = HashMap::new();
                    for some in sums.chunks(MOST_SUMS) {
                        ch.all_within(Some(ASK * patience));
                        ch.send_json(&Msg::Has { sums: some.to_vec() })?;
                        let Msg::Held { held: h } = ch.recv_json(proto::SMALL_LIMIT)? else { return Err("not an answer".to_string()) };
                        held.extend(h.into_iter().filter(|(_, size)| (1..=LARGEST).contains(size)).filter_map(|(i, size)| Some((some.get(i as usize)?.clone(), size))));
                    }
                    ch.all_within(None);
                    ch.set_timeout(SILENT);
                    Ok(Link { near: n.clone(), ch: Some(ch), held, waited: Duration::ZERO })
                });
                if let Err(e) = &r {
                    leave_alone(&n.id, Some(Instant::now() + AWAY));
                    eprintln!("pogue: network: {}: {e}", super::super::identity::short(&n.id)); // not translated: for the log
                }
                let _ = tx.send(r.ok());
            });
        }
        drop(tx);
        let mut end = Instant::now() + ASK * patience * (1 + sums.len() as u32 / MOST_SUMS as u32);
        let mut links: Vec<Link> = Vec::new();
        loop {
            // (once all of it is found, one that is slow to answer isn't waited for)
            if !sums.is_empty() && sums.iter().all(|s| links.iter().any(|l| l.held.contains_key(s))) {
                end = end.min(Instant::now() + ENOUGH);
            }
            match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(Some(l)) if !l.held.is_empty() || sums.is_empty() => links.push(l),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            }
        }
        // (the quickest to answer first)
        Round { id, links, last }
    }

    pub fn has(&self, sum: &str) -> bool {
        self.links.iter().any(|l| l.held.contains_key(sum) && !is_left_alone(&l.near, self.last))
    }

    pub fn size(&self, sum: &str) -> Option<u64> {
        self.links.iter().find_map(|l| l.held.get(sum).copied())
    }

    /// Only those whose file is about this large count: anybody can say that it is another size.
    pub fn sized(&mut self, sum: &str, right: std::ops::RangeInclusive<u64>) {
        self.links.iter_mut().for_each(|l| l.held.retain(|s, size| s != sum || right.contains(size)));
    }

    /// The file with this checksum in `part`, after what is there already. `progress` gets the bytes there so far.
    pub fn get(&mut self, sum: &str, part: &Path, or: Else, stop: &dyn Fn() -> bool, progress: &mut dyn FnMut(u64)) -> Result<(), Not> {
        self.get_if(sum, part, or, stop, progress, &|f| crate::github::sha256_file(f).map(|s| s == sum))
    }

    /// The same where the checksum isn't that of the file itself: `is_it` says whether a whole one is right.
    pub fn get_if(&mut self, sum: &str, part: &Path, or: Else, stop: &dyn Fn() -> bool, progress: &mut dyn FnMut(u64), is_it: &dyn Fn(&Path) -> Result<bool, String>) -> Result<(), Not> {
        // (a connection may be used up, or idle for too long: then once more)
        let mut tries: Vec<usize> = (0..self.links.len()).filter(|i| self.links[*i].held.contains_key(sum)).collect();
        // (what is here already isn't thrown away because somebody says that all of it is less: the internet goes on with it, and
        // without that those who say so come last)
        let have = len(part);
        let less = |i: &usize| self.links[*i].held[sum] < have;
        if or == Else::Internet {
            tries.retain(|i| !less(i));
        }
        tries.sort_by_key(less);
        tries.truncate(6);
        if tries.is_empty() {
            return Err(Not::Here);
        }
        let Some(_turn) = Turn::wait(stop) else { return Err(Not::Stopped) };
        let end = (or == Else::Internet).then(|| Instant::now() + LONGEST);
        // (those that serve others first are waited for once nobody else has it)
        for waits in [false, true] {
            if waits && or == Else::Internet {
                break;
            }
            let mut later = Vec::new();
            for i in std::mem::take(&mut tries) {
                match self.get_from(i, sum, part, or, waits, end, stop, progress, is_it) {
                    Ok(One::All) => return Ok(()),
                    Ok(One::Later) => later.push(i),
                    Ok(One::Not) => {}
                    Err(e) => return Err(e),
                }
                if end.is_some_and(|e| Instant::now() > e) {
                    return Err(Not::Here);
                }
            }
            tries = later;
        }
        Err(Not::Here)
    }

    #[allow(clippy::too_many_arguments)]
    fn get_from(&mut self, i: usize, sum: &str, part: &Path, or: Else, waits: bool, end: Option<Instant>, stop: &dyn Fn() -> bool,
                progress: &mut dyn FnMut(u64), is_it: &dyn Fn(&Path) -> Result<bool, String>) -> Result<One, Not> {
        // whether all of what is in the file came from this one
        let (mut alone, mut tried) = (false, 0);
        while tried < 3 {
            tried += 1;
            let l = &mut self.links[i];
            if is_left_alone(&l.near, self.last) {
                break;
            }
            if stop() {
                return Err(Not::Stopped);
            }
            let fresh = l.ch.is_none();
            if fresh {
                l.ch = connect(&self.id, &l.near, if self.last { CONNECT * 4 } else { CONNECT }).ok().map(|mut ch| {
                    ch.set_timeout(SILENT);
                    ch
                });
            }
            let Some(ch) = l.ch.as_mut() else {
                leave_alone(&l.near.id, Some(Instant::now() + AWAY));
                break;
            };
            let before = len(part);
            // (more than all of it is begun again)
            alone |= before == 0 || before > l.held[sum];
            match hand(ch, sum, l.held[sum], part, or, end, stop, progress) {
                Ok(Came::All) => match is_it(part) {
                    Ok(true) => return Ok(One::All),
                    Ok(false) if alone => {
                        eprintln!("pogue: network: {} sent another file", super::super::identity::short(&l.near.id)); // not translated: for the log
                        leave_alone(&l.near.id, None);
                        if let Some(at) = ch.peer_addr() {
                            leave_alone(&at.ip().to_string(), None);
                        }
                        empty(part);
                    }
                    // (somebody before it may have sent it)
                    Ok(false) => empty(part),
                    Err(_) => return Err(Not::Here),
                },
                Ok(Came::Nothing { later: false }) => break,
                Ok(Came::Nothing { later: true }) => {
                    if !waits {
                        return Ok(One::Later);
                    }
                    if l.waited > TURN {
                        break;
                    }
                    tried -= 1;
                    l.waited += Duration::from_secs(1);
                    std::thread::sleep(Duration::from_secs(1));
                }
                Err(Bad::Stopped) => return Err(Not::Stopped),
                Err(Bad::Disk(e)) => {
                    eprintln!("pogue: {}: {e}", part.display()); // not translated: for the log
                    return Err(Not::Here);
                }
                Err(Bad::Away(e)) => {
                    l.ch = None;
                    // (one that was only idle for too long is asked once more)
                    let some = len(part) > before;
                    if fresh || some {
                        eprintln!("pogue: network: {}: {e}", super::super::identity::short(&l.near.id)); // not translated: for the log
                        leave_alone(&l.near.id, Some(Instant::now() + if some { CUT } else { AWAY }));
                        break;
                    }
                }
            }
        }
        Ok(One::Not)
    }
}

/// What one of them did about a file.
enum One {
    All,
    Later,
    Not,
}

fn len(p: &Path) -> u64 {
    std::fs::symlink_metadata(p).map_or(0, |m| m.len())
}

/// (Not removed: another process may have it open.)
fn empty(p: &Path) {
    let _ = std::fs::File::options().write(true).open(p).and_then(|f| f.set_len(0));
}

/// One file from one computer.
#[allow(clippy::too_many_arguments)]
fn hand(ch: &mut Channel, sum: &str, size: u64, part: &Path, or: Else, end: Option<Instant>, stop: &dyn Fn() -> bool, progress: &mut dyn FnMut(u64)) -> Result<Came, Bad> {
    let disk = |e: std::io::Error| Bad::Disk(e.to_string());
    let mut out = std::fs::File::options().create(true).truncate(false).write(true).open(part).map_err(disk)?;
    let mut have = out.metadata().map_err(disk)?.len();
    if have > size {
        out.set_len(0).map_err(disk)?;
        have = 0;
    }
    if downloads::free_space(part.parent().unwrap_or(Path::new("/"))).is_some_and(|free| free < size - have + FREE) {
        return Err(Bad::Disk("there isn't room".into()));
    }
    out.seek(std::io::SeekFrom::Start(have)).map_err(disk)?;
    let away = |e: String| if stop() { Bad::Stopped } else { Bad::Away(e) };
    ch.send_json(&Msg::Hand { sha256: sum.into(), from: have }).map_err(away)?;
    // (each message whole within this time: one that lets it trickle in is no use)
    ch.all_within(Some(SILENT));
    let comes = match ch.recv_unless(proto::SMALL_LIMIT, Some(stop)).map_err(away)? {
        Frame::Json(b) => serde_json::from_slice::<Msg>(&b).map_err(|e| Bad::Away(e.to_string()))?,
        Frame::Data { .. } => return Err(Bad::Away("not an answer".into())),
    };
    match comes {
        Msg::Comes { size: s } if s == size => {}
        Msg::Lacks { later } => return Ok(Came::Nothing { later }),
        _ => return Err(Bad::Away("not an answer".into())),
    }
    let (least, over) = if or == Else::Internet { (QUICK, OVER) } else { (ANY, OVER_ANY) };
    let (mut since, mut bytes, mut said) = (Instant::now(), 0u64, Instant::now());
    progress(have);
    while have < size {
        ch.all_within(Some(SILENT));
        if end.is_some_and(|e| Instant::now() > e) {
            return Err(Bad::Away("the internet may be quicker".into()));
        }
        let Frame::Data { bytes: b, compressed: false } = ch.recv_unless(proto::SMALL_LIMIT, Some(stop)).map_err(away)? else {
            return Err(Bad::Away("something else than the file".into()));
        };
        if b.is_empty() || b.len() as u64 > size - have {
            return Err(Bad::Away("more than the file".into()));
        }
        out.write_all(&b).map_err(disk)?;
        have += b.len() as u64;
        bytes += b.len() as u64;
        if said.elapsed() > Duration::from_millis(100) {
            progress(have);
            said = Instant::now();
        }
        if stop() {
            return Err(Bad::Stopped);
        }
        if since.elapsed() >= over {
            if (bytes as f64) < least as f64 * since.elapsed().as_secs_f64() {
                return Err(Bad::Away("it is too slow".into()));
            }
            (since, bytes) = (Instant::now(), 0);
        }
    }
    progress(have);
    Ok(Came::All)
}

/// The file with this checksum from whoever has it here, in `part`, whole and compared.
pub fn get(sum: &str, part: &Path, or: Else, stop: &dyn Fn() -> bool, progress: &mut dyn FnMut(u64)) -> Result<(), Not> {
    let near = around();
    if near.is_empty() {
        return Err(Not::Here);
    }
    Round::ask_these(near, &[sum.to_string()], or == Else::Nothing).get(sum, part, or, stop, progress)
}

/// The same with a picture.
pub fn get_picture(sum: &str, part: &Path) -> bool {
    let mut round = Round::ask(&[sum.to_string()]);
    round.sized(sum, 1..=PICTURE);
    round.get(sum, part, Else::Nothing, &|| false, &mut |_| {}).is_ok()
}

/// The newest signed list anybody has, kept if it is good. Whether there is one here now.
pub fn signed_list(stop: &dyn Fn() -> bool) -> bool {
    if signed::is_on() {
        for l in &mut Round::ask(&[]).links {
            let Some(ch) = l.ch.as_mut().filter(|_| !stop()) else { continue };
            let after = signed::here().map_or(0, |l| l.number);
            match list_from(ch, after, stop) {
                Ok(Some(text)) => if let Err(e) = signed::take(&text) {
                    eprintln!("pogue: network: {}: {e}", super::super::identity::short(&l.near.id));
                },
                Ok(None) => {}
                Err(e) => eprintln!("pogue: network: {}: {e}", super::super::identity::short(&l.near.id)),
            }
        }
    }
    signed::here().is_some()
}

fn list_from(ch: &mut Channel, after: u64, stop: &dyn Fn() -> bool) -> Result<Option<Vec<u8>>, String> {
    ch.all_within(Some(Duration::from_secs(60)));
    let end = Instant::now() + Duration::from_secs(20);
    let size = loop {
        ch.send_json(&Msg::Signed { after })?;
        match ch.recv_json::<Msg>(proto::SMALL_LIMIT)? {
            Msg::Comes { size } if size <= signed::MOST => break size,
            // (it serves others first)
            Msg::Lacks { later: true } if !stop() && Instant::now() < end => std::thread::sleep(Duration::from_secs(1)),
            Msg::Lacks { .. } => return Ok(None),
            _ => return Err("not an answer".into()),
        }
    };
    let mut text = Vec::new();
    while (text.len() as u64) < size {
        let Frame::Data { bytes, compressed: false } = ch.recv_unless(proto::SMALL_LIMIT, Some(stop))? else { return Err("something else than the list".into()) };
        if bytes.is_empty() || (text.len() + bytes.len()) as u64 > size {
            return Err("more than the list".into());
        }
        text.extend(bytes);
    }
    Ok(Some(text))
}
