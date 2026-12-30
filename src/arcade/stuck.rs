//! The desk closes a game that hangs: only that game, with everything it started, while the session goes on. Nothing here waits
//! for the window, which a full-screen game may be holding up.
use super::{dir, held, log, Now, GAME_VAR, ID_VAR};
use crate::{play, procs};
use pogue_arcade_protocol::events::Closed;
use pogue_arcade_protocol::message::Running;
use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// So long until what was killed has to be gone.
const KILLED: Duration = Duration::from_secs(5);
/// How long a note that a game is being closed counts, should whoever wrote it be gone.
const NOTED: Duration = Duration::from_secs(30);

/// Those being closed now.
static CLOSING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
/// Which games have processes, when that was looked for, and in which session.
static LOOKED: Mutex<Option<(Instant, String, BTreeSet<String>)>> = Mutex::new(None);

fn note(id: &str) -> PathBuf {
    dir().join("closing").join(id)
}

/// Whether a game is being closed: it isn't held still then, even at a locked computer, or it couldn't end by itself.
pub fn closing(id: &str) -> bool {
    note(id).metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default() < NOTED)
}

/// The games that run. One whose `--run` process died is among them as long as anything of it is there.
pub fn running() -> Vec<Running> {
    let session = Now::read().session;
    if session.is_empty() {
        return Vec::new();
    }
    let mut ids: BTreeSet<String> = play::all_alive().into_iter().collect();
    // (looking through all processes takes a while, and the desk asks again and again)
    let mut looked = held(&LOOKED);
    if looked.as_ref().is_none_or(|l| l.1 != session || l.0.elapsed() > Duration::from_secs(5)) {
        let found = procs::scan().into_iter().filter(|p| p.var(GAME_VAR) == Some(&session)).filter_map(|p| p.var(ID_VAR).map(String::from)).collect();
        *looked = Some((Instant::now(), session, found));
    }
    ids.extend(looked.iter().flat_map(|l| l.2.iter().cloned()));
    drop(looked);
    let closing = held(&CLOSING).clone();
    ids.into_iter().map(|id| Running { title: title(&id), closing: closing.contains(&id), id }).collect()
}

fn title(id: &str) -> String {
    static KNOWN: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    if let Some(t) = held(&KNOWN).get(id) {
        return t.clone();
    }
    let t = log::title(id).or_else(|| super::contents::games().into_iter().find(|g| g.id == id).map(|g| g.title)).unwrap_or_else(|| id.to_string());
    held(&KNOWN).insert(id.to_string(), t.clone());
    t
}

/// Close this one, or all for an empty id. Returns at once.
pub fn close(id: &str, by: &str) {
    let session = Now::read().session;
    for r in running().into_iter().filter(|r| id.is_empty() || r.id == id) {
        if !held(&CLOSING).insert(r.id.clone()) {
            continue;
        }
        let (session, by) = (session.clone(), by.to_string());
        std::thread::spawn(move || {
            let how = std::panic::catch_unwind(|| end(&session, &r.id)).unwrap_or(Closed::Not);
            let _ = std::fs::remove_file(note(&r.id));
            *held(&LOOKED) = None;
            held(&CLOSING).remove(&r.id);
            log::tell(log::What::GameClosed { game: r.title, how, by });
        });
    }
}

/// The processes of one game, by number and when each began: a number may be somebody else's a moment later.
#[derive(Default)]
struct Its(BTreeMap<i32, u64>);

/// A process's parent, and when it began. None: it is gone, or only waits to be cleared away.
fn stat(pid: i32) -> Option<(i32, u64)> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // (its name, in brackets, may have anything in it)
    let f: Vec<&str> = s.rsplit_once(')')?.1.split_whitespace().collect();
    (*f.first()? != "Z").then_some(())?;
    Some((f.get(1)?.parse().ok()?, f.get(19)?.parse().ok()?))
}

impl Its {
    /// Those that say whose they are, and whatever these started, which may have forgotten it. What was seen once stays known.
    fn look(&mut self, session: &str, id: &str) {
        self.0.retain(|pid, began| stat(*pid).is_some_and(|s| s.1 == *began));
        let there = || -> BTreeMap<i32, (i32, u64)> {
            std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).filter_map(|p| Some((p, stat(p)?))).collect()
        };
        // (before and after its variables are read: else they may have been another's of the same number)
        let before = there();
        let named: Vec<i32> = procs::scan().into_iter().filter(|p| p.var(GAME_VAR) == Some(session) && p.var(ID_VAR) == Some(id)).map(|p| p.pid).collect();
        let all = there();
        for p in named {
            if let Some((_, began)) = all.get(&p).filter(|a| before.get(&p).is_some_and(|b| b.1 == a.1)) {
                self.0.insert(p, *began);
            }
        }
        let me = std::process::id() as i32;
        loop {
            let more: Vec<_> = all.iter().filter(|(p, (parent, _))| **p != me && self.0.contains_key(parent) && !self.0.contains_key(p)).collect();
            if more.is_empty() {
                break;
            }
            more.into_iter().for_each(|(p, (_, began))| { self.0.insert(*p, *began); });
        }
    }
    fn signal(&self, sig: i32) {
        for (pid, began) in &self.0 {
            // held on to first, and then looked at: whatever has its number later isn't meant
            let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, *pid, 0) } as i32;
            if fd < 0 {
                continue;
            }
            let fd = unsafe { OwnedFd::from_raw_fd(fd) };
            if stat(*pid).is_some_and(|s| s.1 == *began) {
                unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd.as_raw_fd(), sig, std::ptr::null::<libc::siginfo_t>(), 0) };
            }
        }
    }
}

fn end(session: &str, id: &str) -> Closed {
    let mut its = Its::default();
    let _ = std::fs::create_dir_all(dir().join("closing"));
    let _ = std::fs::write(note(id), "");
    its.look(session, id);
    let first = play::alive_pid(id);
    // (the visitor started it anew while something of it was still ending: that one stays)
    let again = || play::alive_pid(id).is_some_and(|p| Some(p) != first);
    if let Some(pid) = first {
        unsafe { libc::kill(pid, libc::SIGTERM) };
        let until = Instant::now() + play::asked_for(id);
        while Instant::now() < until {
            // (again and again: another game's process may have held it still at the same moment)
            its.signal(libc::SIGCONT);
            std::thread::sleep(Duration::from_millis(200));
            its.look(session, id);
            if again() || its.0.is_empty() && play::alive_pid(id).is_none() {
                return Closed::Itself;
            }
        }
    }
    // the game first, so that nothing that hangs is waited for; then its `--run` process, with the time that was played
    let run = play::alive_pid(id);
    let until = Instant::now() + KILLED;
    loop {
        let of_run = run.and_then(|r| its.0.remove(&r).map(|b| (r, b)));
        its.signal(libc::SIGKILL);
        its.0.extend(of_run);
        if run.is_some() {
            play::force_stop(id);
        }
        its.signal(libc::SIGKILL);
        std::thread::sleep(Duration::from_millis(150));
        its.look(session, id);
        if again() || its.0.is_empty() && play::alive_pid(id).is_none() {
            log::killed(id);
            super::shaders::hung(session, id);
            return Closed::Force;
        }
        if Instant::now() > until {
            return Closed::Not;
        }
    }
}
