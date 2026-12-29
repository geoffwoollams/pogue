//! What games run on, from one Pogue to the next: before Pogue downloads a file that its makers publish, it asks the other Pogues
//! on the network for the one with this SHA-256, and only then the internet. Nobody is asked and nothing has to be paired, as
//! nobody has to be believed: what comes counts only once its checksum is the one from a list that was fetched from its makers,
//! or that is signed (signed.rs).
//!
//! What is handed on (`giving`): files as they were published, by their checksums, and the signed list. Never anything of the
//! player's: no games, saves, names, settings or BIOS files, nothing they brought or packed themselves, and no list of what
//! is here. One that asks learns whether this computer has a file whose checksum it knows.
//!
//! Settings, Network has one switch for both directions. In arcade mode there is neither.
use super::identity::Identity;
use crate::settings::Settings;
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub mod giving;
pub mod taking;
pub mod together;
#[cfg(test)]
mod tests;

pub use taking::{get, Not};

/// Whether this Pogue asks others for what games run on.
pub fn is_on() -> bool {
    // (what is built and tested on its own has nobody to ask)
    #[cfg(debug_assertions)]
    if std::env::var_os("POGUE_TEST_ALONE").is_some() {
        return false;
    }
    #[cfg(test)]
    return tests::ON.load(std::sync::atomic::Ordering::SeqCst);
    #[cfg(not(test))]
    may_be(&Settings::load(), crate::arcade::is_on())
}

fn may_be(s: &Settings, arcade: bool) -> bool {
    s.network_pass_on && !arcade
}

/// Whether it hands them on too: never where others aren't to find this computer. Then nothing listens here, and nobody is answered.
pub fn gives() -> bool {
    #[cfg(test)]
    return is_on();
    #[cfg(not(test))]
    (is_on() && may_be_found(&Settings::load()))
}

pub fn may_be_found(s: &Settings) -> bool {
    s.network_visible
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A Pogue that hands them on.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Near {
    /// Its key's fingerprint: one that answers with another key isn't asked.
    pub id: String,
    pub addrs: Vec<SocketAddr>,
}

struct Heard {
    near: Near,
    at: Instant,
    /// Its broadcasts were never heard: mDNS says when it is gone.
    mdns: bool,
    /// Where it was found to be the one it is announced as.
    good: Option<SocketAddr>,
}

impl Heard {
    fn near(&self) -> Near {
        let mut n = self.near.clone();
        if let Some(g) = self.good {
            n.addrs.retain(|a| *a != g);
            n.addrs.insert(0, g);
        }
        n
    }
}

#[derive(Default)]
struct Around {
    /// Since when this process hears of others by itself.
    since: Option<Instant>,
    list: Vec<Heard>,
    /// When what was heard was last written down for Pogue's other processes, and whether there is something new.
    noted: Option<Instant>,
    new: bool,
    /// When somebody was last looked for without that, and who was there.
    looked: Option<(Instant, Vec<Near>)>,
}

static AROUND: Mutex<Around> = Mutex::new(Around { since: None, list: Vec::new(), noted: None, new: false, looked: None });

const MOST: usize = 64;
/// How many at one address are believed (several Pogues on one computer are rare).
const MOST_AT_ONE: usize = 4;
/// One that is only heard now and then is gone after this long.
const QUIET: Duration = Duration::from_secs(40);
/// How long others have to answer, and how long it is taken as said that nobody did.
const ANSWER: Duration = Duration::from_millis(1200);
const NOBODY: Duration = Duration::from_secs(60);
/// (Each announces itself every five seconds.)
const PATIENCE: Duration = Duration::from_secs(7);
const NOTE_EVERY: Duration = Duration::from_secs(20);

fn file() -> PathBuf {
    paths::gui_cache().join("around.json")
}

/// The network side runs here now, or no longer does.
pub(super) fn listens(yes: bool) {
    *held(&AROUND) = Around { since: yes.then(Instant::now), new: yes, ..Default::default() };
    let _ = std::fs::remove_file(file());
}

pub(super) fn heard(id: &str, addrs: &[SocketAddr], mdns: bool) {
    let addrs: Vec<SocketAddr> = addrs.iter().filter(|a| !a.ip().is_loopback() && !a.ip().is_unspecified()).copied().collect();
    let mut a = held(&AROUND);
    if a.since.is_none() || addrs.is_empty() {
        return;
    }
    let before = a.list.iter().find(|h| h.near.id == id).map(|h| h.near.addrs.clone());
    let at_one = |x: &SocketAddr| a.list.iter().filter(|h| h.near.id != id && h.near.addrs.iter().any(|y| y.ip() == x.ip())).count();
    if addrs.iter().any(|x| at_one(x) >= MOST_AT_ONE) {
        return;
    }
    // (with too many it is the one that was silent longest, and never proved to be anybody, that goes)
    if a.list.len() >= MOST && !a.list.iter().any(|h| h.near.id == id) {
        if let Some(i) = (0..a.list.len()).filter(|i| a.list[*i].good.is_none()).min_by_key(|i| a.list[*i].at) {
            a.list.remove(i);
        }
    }
    let room = a.list.len() < MOST;
    match a.list.iter_mut().find(|h| h.near.id == id) {
        Some(h) => {
            // (one port at each address: the last one it told)
            for x in &addrs {
                if !h.near.addrs.contains(x) {
                    h.near.addrs.retain(|y| y.ip() != x.ip());
                    h.near.addrs.insert(0, *x);
                }
            }
            h.near.addrs.truncate(8);
            (h.at, h.mdns) = (Instant::now(), h.mdns && mdns);
        }
        None if room => a.list.push(Heard { near: Near { id: id.into(), addrs: addrs.iter().take(8).copied().collect() }, at: Instant::now(), mdns, good: None }),
        None => return,
    }
    a.new |= a.list.iter().find(|h| h.near.id == id).map(|h| h.near.addrs.clone()) != before;
}

/// It answered there, with the right key.
fn is_at(id: &str, at: SocketAddr) {
    if let Some(h) = held(&AROUND).list.iter_mut().find(|h| h.near.id == id) {
        h.good = Some(at);
    }
}

/// It said good-bye (by the start of its ID).
pub(super) fn gone(id: &str) {
    let mut a = held(&AROUND);
    let before = a.list.len();
    a.list.retain(|h| !h.near.id.starts_with(id));
    a.new |= a.list.len() != before;
}

/// Now and then: what was heard is written down for what else of Pogue runs here.
pub(super) fn note() {
    let mut a = held(&AROUND);
    if a.since.is_none() {
        return;
    }
    // (that nobody is there is written down only once everybody has had the time to announce itself: until then who wants to know
    // asks for itself)
    if a.list.is_empty() && a.since.is_some_and(|t| t.elapsed() < PATIENCE) {
        return;
    }
    let before = a.list.len();
    a.list.retain(|h| h.mdns || h.at.elapsed() < QUIET);
    a.new |= a.list.len() != before;
    let least = if a.new { Duration::from_secs(1) } else { NOTE_EVERY };
    if a.noted.is_some_and(|t| t.elapsed() < least) {
        return;
    }
    (a.new, a.noted) = (false, Some(Instant::now()));
    let list: Vec<Near> = a.list.iter().map(Heard::near).collect();
    drop(a);
    if let Ok(json) = serde_json::to_vec(&list) {
        let _ = util::write_atomic(&file(), &json);
    }
}

/// Who may be asked. Without anybody there this takes no time that is noticed: mostly somebody listens all along (here, or in
/// the Pogue beside the clock, which writes it down), else they are asked once, for a moment.
pub fn around() -> Vec<Near> {
    if !is_on() {
        return Vec::new();
    }
    let me = own_id();
    let without_me = |mut l: Vec<Near>| {
        l.retain(|n| Some(&n.id) != me.as_ref());
        l
    };
    loop {
        let a = held(&AROUND);
        let Some(since) = a.since else { break };
        if !a.list.is_empty() || since.elapsed() >= ANSWER {
            return without_me(a.list.iter().map(Heard::near).collect());
        }
        drop(a);
        std::thread::sleep(Duration::from_millis(50));
    }
    let fresh = file().metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < 2 * NOTE_EVERY + Duration::from_secs(10));
    if fresh {
        if let Some(l) = std::fs::read(file()).ok().and_then(|d| serde_json::from_slice::<Vec<Near>>(&d).ok()) {
            return without_me(l);
        }
    }
    if let Some((_, l)) = held(&AROUND).looked.as_ref().filter(|(t, _)| t.elapsed() < NOBODY) {
        return l.clone();
    }
    let l: Vec<Near> = without_me(super::discover::look_once(ANSWER).into_iter().map(|(id, at)| Near { id, addrs: vec![at] }).collect());
    held(&AROUND).looked = Some((Instant::now(), l.clone()));
    l
}

fn own_id() -> Option<String> {
    Identity::load().ok().map(|i| i.fingerprint())
}

/// The same with more patience, for a first start that has nobody else to ask: up to a few seconds for the first one to answer.
fn wait_for_somebody(stop: &dyn Fn() -> bool) -> bool {
    let end = Instant::now() + PATIENCE;
    while is_on() && !stop() {
        if !around().is_empty() {
            return true;
        }
        if Instant::now() > end {
            break;
        }
        // (asked again, not taken as said)
        held(&AROUND).looked = None;
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// Whether a list that is here will do while the internet can't be asked for a newer one: somebody may have its files.
pub fn may_give() -> bool {
    !around().is_empty()
}

/// What this Pogue does for others while its network side runs.
pub(super) fn begin(stop: std::sync::Arc<AtomicBool>) {
    listens(true);
    giving::keep_ready(stop.clone());
    together::keep_whole(stop);
}

pub(super) fn end() {
    if held(&AROUND).since.is_some() {
        listens(false);
    }
}
