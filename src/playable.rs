//! Whether a game of the library can be played, and if not, why: the one answer that the library, the sidebar, Play, arcade
//! mode and other computers go by.
//!
//! For what is in a library folder that folder's own thread knows (folders.rs). The other games are looked for here, with a
//! thread for each disk or share they are on, as one that doesn't answer stops whatever asks it something. A disk is asked
//! when the library or what is mounted changes, or when the system tells of a change beside one of its games, and at no
//! other time: it may be asleep. The window itself never asks.
use crate::apps::App;
use crate::consoles::{read_json, write_json};
use crate::{folders, paths};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// After this long without an answer a disk or share is taken to be away. (One that was asleep has started by then.)
const PATIENCE: Duration = Duration::from_secs(15);
/// A whole folder is looked through: that may take a while.
const LONG: Duration = Duration::from_secs(300);
/// After the last change that was told of, before looking: files come in many.
const QUIET: Duration = Duration::from_secs(1);
/// How often a share is asked again at most when the player comes back to the window: nobody tells of changes there.
const NETWORK: Duration = Duration::from_secs(600);
/// While a game is played nothing is looked at.
const PLAYING: Duration = Duration::from_secs(15);

/// Why a game can't be played.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Why {
    /// The whole folder, disk or share it is on isn't there at the moment.
    Away,
    /// Its files aren't where they were.
    Gone,
    /// The same for a Store app's package.
    Package,
    /// Only downloadable content or an update of it is here.
    Extras,
}

impl Why {
    /// In a word or two.
    pub fn short(self) -> &'static str {
        match self {
            Why::Away => t!("Its folder is away"),
            Why::Gone => t!("Its files are gone"),
            Why::Package => t!("Package folder missing"),
            Why::Extras => t!("Needs the main game"),
        }
    }
    /// And what to do about it.
    pub fn text(self) -> &'static str {
        match self {
            Why::Away => t!("The folder it's in isn't there at the moment. Connect its disk or network share to play it."),
            Why::Gone => t!("Its files aren't in their folder any more. Put them back to play it, or remove it from the library."),
            Why::Package => t!("The package folder it was set up from is gone. Set it up again from where it is now, or remove it."),
            Why::Extras => t!("Only extra content for this game is here. Add the game itself to play it."),
        }
    }
    /// It is expected back: it stays where it is among the others.
    pub fn keeps_its_place(self) -> bool {
        self == Why::Away
    }
}

/// Why a game can't be played now; None: it can be, as far as is known.
pub fn why(a: &App) -> Option<Why> {
    if a.other.as_ref().is_some_and(|g| !g.extras.is_empty()) {
        return Some(Why::Extras);
    }
    match known(&a.id()) {
        Some(Why::Gone) if a.is_uwp() => Some(Why::Package),
        None if a.broken() => Some(Why::Package),
        w => w,
    }
}

fn known(id: &str) -> Option<Why> {
    let a = answers();
    if a.silent.contains(id) {
        return Some(Why::Away);
    }
    if let Some(w) = a.others.get(id) {
        return *w;
    }
    folders::missing(id).map(|away| if away { Why::Away } else { Why::Gone }).or_else(|| a.before.get(id).copied())
}

/// Whether a game's file, at `path`, is there, without asking its disk: None when its disk is away or hasn't answered yet, which
/// is told of as a change when it does. (A command has nobody else to ask, and asks; so does who wants to know of a game that
/// isn't followed, as another launcher's.)
pub fn is_there(id: &str, path: &Path) -> Option<bool> {
    if EAR.get().is_none() {
        return Some(path.exists());
    }
    let mut a = answers();
    if a.silent.contains(id) {
        return None;
    }
    match a.others.get(id) {
        Some(None) => return Some(true),
        Some(Some(Why::Away)) => return None,
        Some(Some(_)) => return Some(false),
        None => {}
    }
    if a.is_open(id) {
        a.wanted.insert(id.into());
        return None;
    }
    let inside = a.inside.contains(id);
    drop(a);
    if inside { folders::found(id, path) } else { Some(path.exists()) }
}

/// Whether there will be an answer about this game, as far as is known.
pub fn is_asked_for(id: &str) -> bool {
    let a = answers();
    EAR.get().is_some() && !a.silent.contains(id) && a.is_open(id)
}

/// Whether that answer comes from a library folder's thread, which may be the one that wants to know.
pub fn is_asked_by_folder(id: &str) -> bool {
    answers().in_folders.contains(id)
}

/// Whether its disk hasn't answered, now or yet: whoever asks it for more could wait for good.
pub fn may_wait(id: &str) -> bool {
    answers().silent.contains(id) || is_asked_for(id)
}

/// Whether a Store app's package folder was found.
pub fn is_back(a: &App) -> bool {
    matches!(answers().others.get(&a.id()), Some(None))
}

/// Goes up whenever an answer is another one.
pub fn changes() -> u64 {
    CHANGES.load(SeqCst)
}

#[derive(Default)]
struct Answers {
    /// Of the games that are looked for here.
    others: HashMap<String, Option<Why>>,
    /// The games on what doesn't answer.
    silent: HashSet<String>,
    /// How it was the last time, for those there is no answer about yet.
    before: HashMap<String, Why>,
    /// The games that are looked for here or in a library folder, once that is known.
    of: Option<HashSet<String>>,
    /// Those of them in a library folder.
    in_folders: HashSet<String>,
    /// Those a library folder's thread has looked for.
    inside: HashSet<String>,
    /// Those somebody wanted to know of before there was an answer.
    wanted: HashSet<String>,
}

impl Answers {
    /// Whether it is followed, or may be, and there is no answer yet.
    fn is_open(&self, id: &str) -> bool {
        let is_own = || id.starts_with("win:") || crate::consoles::Console::ALL.iter().any(|c| id.strip_prefix(c.source().key()).is_some_and(|r| r.starts_with(':')));
        self.of.as_ref().map_or_else(is_own, |all| all.contains(id)) && !self.others.contains_key(id) && !self.inside.contains(id)
    }
}

static CHANGES: AtomicU64 = AtomicU64::new(1);
static ANSWERS: OnceLock<Mutex<Answers>> = OnceLock::new();

fn answers() -> MutexGuard<'static, Answers> {
    ANSWERS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A library folder's thread has looked: `inside` are the games in it, `new` whether it says something else than before.
pub fn folder_answered<'a>(inside: impl Iterator<Item = &'a String>, new: bool) {
    let mut a = answers();
    let mut old = false;
    for id in inside {
        old |= a.before.remove(id).is_some() | a.wanted.remove(id);
        a.inside.insert(id.clone());
    }
    drop(a);
    if new || old {
        CHANGES.fetch_add(1, SeqCst);
        say(Say::Keep);
    }
}

// ------------------------------------------------------------------------------------------------- waiting for an answer

struct Asked {
    since: Instant,
    most: Duration,
    /// A library folder, or the number of a disk's thread.
    of: Of,
    silent: bool,
}

#[derive(Clone, PartialEq, Debug)]
enum Of {
    Folder(PathBuf),
    Disk(u64),
}

static ASKED: Mutex<BTreeMap<u64, Asked>> = Mutex::new(BTreeMap::new());

fn asked() -> MutexGuard<'static, BTreeMap<u64, Asked>> {
    ASKED.lock().unwrap_or_else(|e| e.into_inner())
}

fn number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, SeqCst)
}

/// A disk or share is being asked something, until this is dropped.
pub struct Asking(u64);

/// `long`: the whole folder is looked through.
pub fn asking(folder: &Path, long: bool) -> Asking {
    Asking::new(Of::Folder(folder.into()), if long { LONG } else { PATIENCE })
}

impl Asking {
    fn new(of: Of, most: Duration) -> Asking {
        #[cfg(debug_assertions)]
        let most = std::env::var("POGUE_TEST_PATIENCE").ok().and_then(|s| s.parse().ok()).map_or(most, Duration::from_secs);
        let n = number();
        asked().insert(n, Asked { since: Instant::now(), most, of, silent: false });
        say(Say::Wait);
        Asking(n)
    }
    /// It has answered, and is asked the next thing.
    pub fn next(&self) {
        let was = asked().get_mut(&self.0).is_some_and(|a| {
            a.since = Instant::now();
            std::mem::take(&mut a.silent)
        });
        if was {
            say(Say::Wait);
        }
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        let was = asked().remove(&self.0).is_some_and(|a| a.silent);
        if was {
            say(Say::Wait);
        }
    }
}

// --------------------------------------------------------------------------------------------------------------- mounts

#[derive(Clone, PartialEq, Debug)]
struct Mount {
    id: u64,
    at: PathBuf,
    network: bool,
}

/// What is mounted (/proc/self/mountinfo), in its order.
fn mounts(text: &str) -> Vec<Mount> {
    text.lines().filter_map(|l| {
        let mut f = l.split(' ');
        let (id, at) = (f.next()?.parse().ok()?, unescaped(f.nth(3)?));
        let kind = l.split_once(" - ")?.1.split(' ').next()?;
        let network = kind.starts_with("nfs") || kind.starts_with("fuse.") || ["cifs", "smb3", "smbfs", "9p", "afs", "ceph", "autofs"].contains(&kind);
        Some(Mount { id, at, network })
    }).collect()
}

/// Spaces and the like are written "\040".
fn unescaped(s: &str) -> PathBuf {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        match b.get(i + 1..i + 4).filter(|_| b[i] == b'\\').and_then(|o| u8::from_str_radix(std::str::from_utf8(o).ok()?, 8).ok()) {
            Some(c) => {
                out.push(c);
                i += 4;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    OsStr::from_bytes(&out).into()
}

/// The one a path is on (of several at one place the last, which hides the others).
fn mount_of<'a>(p: &Path, all: &'a [Mount]) -> Option<&'a Mount> {
    all.iter().filter(|m| p.starts_with(&m.at)).max_by_key(|m| m.at.as_os_str().len())
}

/// Where the system mounts disks by itself, or by its list.
fn listed_mounts(fstab: &str) -> Vec<PathBuf> {
    fstab.lines().map(str::trim).filter(|l| !l.starts_with('#')).filter_map(|l| l.split_whitespace().nth(1)).map(unescaped)
        .filter(|p| p.is_absolute() && *p != Path::new("/")).collect()
}

/// Where a path leads, without asking any disk but the one with the player's home: links are followed until another begins.
fn leads_to(path: &Path, all: &[Mount], home: &Path, link: &mut dyn FnMut(&Path) -> Option<PathBuf>) -> PathBuf {
    let (mut at, mut links) = (PathBuf::from("/"), 0);
    let parts = |p: &Path| p.components().filter(|c| matches!(c, Component::Normal(_) | Component::ParentDir)).map(|c| c.as_os_str().to_os_string()).collect::<VecDeque<_>>();
    let mut todo = parts(path);
    while let Some(c) = todo.pop_front() {
        if c == ".." {
            at.pop();
            continue;
        }
        at.push(c);
        if mount_of(&at, all).is_some_and(|m| !home.starts_with(&m.at)) {
            at.extend(&todo);
            return at;
        }
        if let Some(to) = link(&at).filter(|_| links < 40) {
            links += 1;
            at.pop();
            if to.is_absolute() {
                at = "/".into();
            }
            let mut more = parts(&to);
            more.append(&mut todo);
            todo = more;
        }
    }
    at
}

/// Whether what isn't there is on a disk or share that is away, or else is gone. `was_on`: where that was mounted when the
/// game was last seen.
fn is_away(path: &Path, all: &[Mount], was_on: Option<&Path>, listed: &[PathBuf]) -> bool {
    let now = mount_of(path, all).map_or(Path::new("/"), |m| &m.at);
    if was_on.into_iter().chain(listed.iter().map(PathBuf::as_path)).any(|w| path.starts_with(w) && !now.starts_with(w)) {
        return true;
    }
    // (shares the desktop connects are folders in one place)
    let parts: Vec<Component> = path.components().collect();
    if let Some(i) = parts.iter().position(|c| c.as_os_str() == "gvfs").filter(|i| *i == 4 && path.starts_with("/run/user")) {
        return !parts.iter().take(i + 2).collect::<PathBuf>().exists();
    }
    // disks are mounted in these: what is left of one that is away is nothing, or an empty folder
    let Some(place) = ["/run/media", "/media", "/mnt"].iter().map(Path::new).find(|b| path.starts_with(b) && !(now.starts_with(b) && now != *b)) else { return false };
    let left = path.ancestors().skip(1).find(|d| d.is_dir()).unwrap_or(Path::new("/"));
    let users = left.parent() == Some(place) && place != Path::new("/mnt") && left.file_name() == paths::home().file_name();
    place.starts_with(left) || users || std::fs::read_dir(left).is_ok_and(|mut d| d.next().is_none())
}

// ------------------------------------------------------------------------------------------------------- a disk's thread

#[derive(Clone, PartialEq, Debug)]
struct Item {
    id: String,
    /// Where its path leads, as far as that is known.
    path: PathBuf,
    was_on: Option<PathBuf>,
}

#[derive(Clone)]
struct Job {
    items: Vec<Item>,
    /// What is mounted, and what could be.
    mounts: Arc<Vec<Mount>>,
    listed: Arc<Vec<PathBuf>>,
}

struct Disk {
    number: u64,
    mount: Mount,
    items: Vec<Item>,
    say: Sender<Job>,
    wake: UnixStream,
    looked: Instant,
}

impl Disk {
    fn new(mount: Mount) -> std::io::Result<Disk> {
        let (wake, woken) = pair()?;
        let (say, heard) = channel();
        let (number, root) = (number(), mount.at.clone());
        std::thread::Builder::new().name("disk".into()).spawn(move || watch(number, &root, heard, woken))?;
        Ok(Disk { number, mount, items: Vec::new(), say, wake, looked: Instant::now() })
    }
    fn look(&mut self, job: Job) {
        self.looked = Instant::now();
        self.items.clone_from(&job.items);
        let _ = self.say.send(job);
        let _ = (&self.wake).write(&[1]);
    }
}

fn pair() -> std::io::Result<(UnixStream, UnixStream)> {
    let (a, b) = UnixStream::pair()?;
    a.set_nonblocking(true)?;
    b.set_nonblocking(true)?;
    Ok((a, b))
}

/// Everything that was said, read away. False: whoever says it is gone.
fn read_away(mut s: &UnixStream) -> bool {
    let mut b = [0u8; 256];
    loop {
        match s.read(&mut b) {
            Ok(0) => return false,
            Ok(_) => {}
            Err(e) => return e.kind() == ErrorKind::WouldBlock,
        }
    }
}

/// Until one of these has something, or this much time is over.
fn wait(fds: [(i32, i16); 2], most: Option<Duration>) -> [bool; 2] {
    let mut fds = fds.map(|(fd, events)| libc::pollfd { fd, events, revents: 0 });
    let most = most.map_or(-1, |m| m.as_millis().min(i32::MAX as u128 - 1) as i32 + 1);
    unsafe { libc::poll(fds.as_mut_ptr(), 2, most) };
    fds.map(|f| f.revents != 0)
}

fn watch(number: u64, root: &Path, heard: Receiver<Job>, woken: UnixStream) {
    let mut changes = Beside::new();
    let mut job: Option<Job> = None;
    let mut due = false;
    loop {
        let fds = [(woken.as_raw_fd(), libc::POLLIN), (changes.as_ref().map_or(-1, |c| c.fd.as_raw_fd()), libc::POLLIN)];
        let [said, changed] = wait(fds, due.then_some(PLAYING));
        if said {
            if !read_away(&woken) {
                return;
            }
            if let Some(j) = heard.try_iter().last() {
                (job, due) = (Some(j), true);
            }
        }
        if changed && changes.as_mut().is_some_and(|c| c.any()) {
            due = true;
            let since = Instant::now();
            while since.elapsed() < 10 * QUIET && wait([(-1, 0), fds[1]], Some(QUIET))[1] {
                changes.as_mut().map(|c| c.any());
            }
        }
        let Some(j) = job.as_ref().filter(|_| due && !folders::is_playing()) else { continue };
        due = false;
        let asking = Asking::new(Of::Disk(number), PATIENCE);
        if let Some(c) = &mut changes {
            c.follow(root, &j.items, &asking);
        }
        let all: Vec<(String, Option<Why>)> = j.items.iter().map(|i| {
            asking.next();
            (i.id.clone(), look(i, j))
        }).collect();
        drop(asking);
        say(Say::Answer(number, all));
    }
}

fn look(i: &Item, j: &Job) -> Option<Why> {
    #[cfg(debug_assertions)]
    silent_for_testing(&i.path);
    match std::fs::metadata(&i.path) {
        Ok(_) => None,
        Err(e) if [ErrorKind::NotFound, ErrorKind::NotADirectory].contains(&e.kind()) => {
            Some(if is_away(&i.path, &j.mounts, i.was_on.as_deref(), &j.listed) { Why::Away } else { Why::Gone })
        }
        // (it is there, and may be another's: starting it says more)
        Err(e) if e.kind() == ErrorKind::PermissionDenied => None,
        Err(_) => Some(Why::Away),
    }
}

/// POGUE_TEST_SILENT names a folder that doesn't answer as long as there is a file `<folder>.silent`.
#[cfg(debug_assertions)]
pub fn silent_for_testing(p: &Path) {
    let Some(d) = std::env::var_os("POGUE_TEST_SILENT").filter(|d| p.starts_with(d)) else { return };
    let mut mark = d;
    mark.push(".silent");
    while Path::new(&mark).exists() {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// What the system tells of the names that lead to the games (inotify), and of nothing else in those folders.
struct Beside {
    fd: OwnedFd,
    names: HashMap<i32, HashSet<OsString>>,
}

impl Beside {
    fn new() -> Option<Beside> {
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        (fd >= 0).then(|| Beside { fd: unsafe { OwnedFd::from_raw_fd(fd) }, names: HashMap::new() })
    }

    /// The outer folders first: what comes into one later is told of by it.
    fn follow(&mut self, root: &Path, items: &[Item], asking: &Asking) {
        let mut dirs: BTreeMap<&Path, HashSet<OsString>> = BTreeMap::new();
        for i in items {
            for p in i.path.ancestors() {
                let (Some(d), Some(n)) = (p.parent().filter(|d| d.starts_with(root)), p.file_name()) else { break };
                if !dirs.entry(d).or_default().insert(n.to_os_string()) {
                    break;
                }
            }
        }
        let mut names: HashMap<i32, HashSet<OsString>> = HashMap::new();
        let what = libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_DELETE | libc::IN_ONLYDIR;
        for (d, n) in dirs {
            asking.next();
            #[cfg(debug_assertions)]
            silent_for_testing(d);
            let Ok(c) = std::ffi::CString::new(d.as_os_str().as_bytes()) else { continue };
            let w = unsafe { libc::inotify_add_watch(self.fd.as_raw_fd(), c.as_ptr(), what) };
            if w >= 0 {
                names.entry(w).or_default().extend(n);
            }
        }
        for w in self.names.keys().filter(|w| !names.contains_key(w)) {
            unsafe { libc::inotify_rm_watch(self.fd.as_raw_fd(), *w) };
        }
        self.names = names;
    }

    /// Whether one of the names has come or gone: everything told of is read.
    fn any(&mut self) -> bool {
        let mut b = [0u8; 8192];
        let mut some = false;
        loop {
            let n = unsafe { libc::read(self.fd.as_raw_fd(), b.as_mut_ptr().cast(), b.len()) };
            if n <= 0 {
                return some;
            }
            let mut at = 0;
            while at + 16 <= n as usize {
                let of = |i: usize| u32::from_ne_bytes(b[at + i..at + i + 4].try_into().unwrap_or_default());
                let (w, mask, long) = (of(0) as i32, of(4), of(12) as usize);
                let name = b.get(at + 16..at + 16 + long).unwrap_or_default().split(|c| *c == 0).next().unwrap_or_default();
                // (there were more than it can hold)
                some |= mask & libc::IN_Q_OVERFLOW != 0 || self.names.get(&w).is_some_and(|all| all.contains(OsStr::from_bytes(name)));
                at += 16 + long;
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------- the one that knows all

enum Say {
    /// The library may have changed: the folders with a thread of their own, and the Store apps' packages.
    Follow(Vec<PathBuf>, Vec<(String, PathBuf)>),
    /// Look again: at the disk this game is on, or all of them.
    Look(Option<String>),
    /// At shares that weren't asked for a while.
    Network,
    Answer(u64, Vec<(String, Option<Why>)>),
    /// Something is being asked, or has answered after all.
    Wait,
    /// What is known goes into its file.
    Keep,
}

struct Ear {
    say: Sender<Say>,
    wake: UnixStream,
}

static EAR: OnceLock<Ear> = OnceLock::new();

fn say(what: Say) {
    if let Some(e) = EAR.get() {
        let _ = e.say.send(what);
        let _ = (&e.wake).write(&[1]);
    }
}

/// `told` is called whenever an answer is another one.
pub fn start(told: impl Fn() + Send + 'static) {
    let Ok((wake, woken)) = pair() else { return };
    let (tx, heard) = channel();
    if EAR.set(Ear { say: tx, wake }).is_err() {
        return;
    }
    let kept: Kept = read_json(&file());
    answers().before = kept.why.clone().into_iter().collect();
    let written = kept.clone();
    let all = All { heard, woken, told: Box::new(told), kept, written, disks: BTreeMap::new(), mounted: Vec::new(), listed: Default::default(), mounts: Default::default(),
        folders: Vec::new(), store: Vec::new(), inside: Vec::new() };
    let _ = std::thread::Builder::new().name("playable".into()).spawn(move || all.run());
}

pub fn follow(folders: Vec<PathBuf>, store: Vec<(String, PathBuf)>) {
    say(Say::Follow(folders, store));
}

/// Look again at the disk a game is on (None: at all of them).
pub fn look_again(id: Option<&str>) {
    say(Say::Look(id.map(str::to_string)));
}

pub fn look_at_shares() {
    say(Say::Network);
}

/// For commands: the answers about these, once there are some (or a disk doesn't give one).
pub fn wait_for(apps: &[App]) {
    start(|| {});
    follow(Vec::new(), packages(apps));
    let since = Instant::now();
    let there = || {
        let a = answers();
        a.of.as_ref().is_some_and(|all| all.iter().all(|id| !a.is_open(id) || a.silent.contains(id)))
    };
    while !there() && since.elapsed() < 2 * PATIENCE {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The Store apps' package folders.
pub fn packages(apps: &[App]) -> Vec<(String, PathBuf)> {
    apps.iter().filter(|a| a.is_uwp()).filter_map(|a| Some((a.id(), a.source.clone()?))).collect()
}

/// What is remembered: why games couldn't be played, and where the disks they were on are mounted.
#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
#[serde(default)]
struct Kept {
    why: BTreeMap<String, Why>,
    on: BTreeMap<String, PathBuf>,
}

fn file() -> PathBuf {
    paths::gui_cache().join("playable.json")
}

struct All {
    heard: Receiver<Say>,
    woken: UnixStream,
    told: Box<dyn Fn() + Send>,
    kept: Kept,
    written: Kept,
    disks: BTreeMap<PathBuf, Disk>,
    mounted: Vec<u8>,
    mounts: Arc<Vec<Mount>>,
    listed: Arc<Vec<PathBuf>>,
    folders: Vec<PathBuf>,
    store: Vec<(String, PathBuf)>,
    /// The games in library folders, and which.
    inside: Vec<(String, PathBuf)>,
}

impl All {
    fn run(mut self) {
        let mut table = std::fs::File::open("/proc/self/mountinfo").ok();
        self.read_mounts(&mut table);
        loop {
            let fd = table.as_ref().map_or(-1, |t| t.as_raw_fd());
            let [other, _] = wait([(fd, libc::POLLPRI), (self.woken.as_raw_fd(), libc::POLLIN)], self.patience());
            read_away(&self.woken);
            let said: Vec<Say> = self.heard.try_iter().collect();
            let mut again = other && self.read_mounts(&mut table);
            for s in said {
                match s {
                    Say::Follow(folders, store) => {
                        (self.folders, self.store) = (folders, store);
                        again = true;
                    }
                    Say::Look(id) => {
                        self.share_out();
                        let one = |d: &Disk| id.as_ref().is_none_or(|id| d.items.iter().any(|i| i.id == *id));
                        self.ask(&one);
                    }
                    Say::Network => self.ask(&|d| d.mount.network && d.looked.elapsed() > NETWORK),
                    Say::Answer(number, all) => self.answered(number, all),
                    Say::Wait | Say::Keep => {}
                }
            }
            if again {
                self.share_out();
            }
            self.who_is_silent();
            self.keep();
        }
    }

    /// Whether something else is mounted now.
    fn read_mounts(&mut self, table: &mut Option<std::fs::File>) -> bool {
        use std::io::Seek;
        let mut text = Vec::new();
        let Some(t) = table else { return false };
        if t.rewind().and_then(|()| t.read_to_end(&mut text)).is_err() {
            // (never again: it would be asked without end)
            *table = None;
            return false;
        }
        if text == self.mounted {
            return false;
        }
        self.mounts = Arc::new(mounts(&String::from_utf8_lossy(&text)));
        self.listed = Arc::new(listed_mounts(&std::fs::read_to_string("/etc/fstab").unwrap_or_default()));
        self.mounted = text;
        true
    }

    fn job(&self, items: Vec<Item>) -> Job {
        Job { items, mounts: self.mounts.clone(), listed: self.listed.clone() }
    }

    fn ask(&mut self, which: &dyn Fn(&Disk) -> bool) {
        let (mounts, listed) = (self.mounts.clone(), self.listed.clone());
        for d in self.disks.values_mut().filter(|d| which(d)) {
            d.look(Job { items: d.items.clone(), mounts: mounts.clone(), listed: listed.clone() });
        }
    }

    /// Give each disk its games. Only those with others than before are asked.
    fn share_out(&mut self) {
        let home = paths::home();
        let mut links: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
        let mut link = |p: &Path| links.entry(p.into()).or_insert_with(|| std::fs::read_link(p).ok()).clone();
        let folders: Vec<(PathBuf, PathBuf)> = self.folders.iter().map(|f| (f.clone(), leads_to(f, &self.mounts, &home, &mut link))).collect();
        let mut disks: BTreeMap<PathBuf, (Mount, Vec<Item>)> = BTreeMap::new();
        self.inside.clear();
        for (id, path) in folders::library().into_iter().chain(self.store.iter().cloned()).filter(|g| g.1.is_absolute()) {
            let to = leads_to(&path, &self.mounts, &home, &mut link);
            if let Some((f, _)) = folders.iter().find(|(f, real)| path.starts_with(f) || to.starts_with(real)) {
                self.inside.push((id, f.clone()));
                continue;
            }
            let mount = mount_of(&to, &self.mounts).cloned().unwrap_or(Mount { id: 0, at: "/".into(), network: false });
            let was_on = self.kept.on.get(&id).cloned();
            disks.entry(mount.at.clone()).or_insert_with(|| (mount, Vec::new())).1.push(Item { id, path: to, was_on });
        }
        self.disks.retain(|at, d| disks.get(at).is_some_and(|(m, _)| *m == d.mount));
        for (at, (mount, items)) in &disks {
            if !self.disks.contains_key(at) {
                let Ok(d) = Disk::new(mount.clone()) else { continue };
                self.disks.insert(at.clone(), d);
            }
            let job = self.job(items.clone());
            // (where one was last seen is no reason to look for it)
            let same = |a: &[Item], b: &[Item]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (&a.id, &a.path) == (&b.id, &b.path));
            if let Some(d) = self.disks.get_mut(at).filter(|d| !same(&d.items, items)) {
                d.look(job);
            }
        }
        let here: HashSet<&String> = disks.values().flat_map(|(_, items)| items).map(|i| &i.id).collect();
        let mut a = answers();
        a.of = Some(here.iter().map(|id| id.to_string()).chain(self.inside.iter().map(|i| i.0.clone())).collect());
        let inside: HashSet<String> = self.inside.iter().map(|i| i.0.clone()).collect();
        a.inside.retain(|id| inside.contains(id));
        a.in_folders = inside;
        let before = a.others.len();
        a.others.retain(|id, _| here.contains(id));
        let changed = a.others.len() != before;
        drop(a);
        if changed {
            self.tell();
        }
        let all: BTreeSet<&String> = here.into_iter().chain(self.inside.iter().map(|i| &i.0)).collect();
        self.kept.on.retain(|id, _| all.contains(id));
    }

    fn answered(&mut self, number: u64, all: Vec<(String, Option<Why>)>) {
        let Some(d) = self.disks.values().find(|d| d.number == number) else { return };
        // (what was asked for meanwhile is answered next)
        let its: HashSet<&String> = d.items.iter().map(|i| &i.id).collect();
        let elsewhere = !paths::home().starts_with(&d.mount.at);
        let mut a = answers();
        let mut changed = false;
        for (id, why) in all.into_iter().filter(|(id, _)| its.contains(id)) {
            if why.is_none() {
                if elsewhere { self.kept.on.insert(id.clone(), d.mount.at.clone()) } else { self.kept.on.remove(&id) };
            }
            let (was, wanted) = (a.before.remove(&id), a.wanted.remove(&id));
            let was = a.others.insert(id, why).unwrap_or(was);
            changed |= was != why || wanted;
        }
        drop(a);
        if changed {
            self.tell();
        }
    }

    /// Until when an answer is waited for.
    fn patience(&self) -> Option<Duration> {
        asked().values().filter(|a| !a.silent).map(|a| (a.since + a.most).saturating_duration_since(Instant::now())).min()
    }

    fn who_is_silent(&mut self) {
        let mut all = asked();
        // (a disk that isn't there any more is nobody's)
        all.values_mut().filter(|a| a.since.elapsed() >= a.most).for_each(|a| a.silent = true);
        let of: Vec<Of> = all.values().filter(|a| a.silent).map(|a| a.of.clone()).collect();
        drop(all);
        let silent: HashSet<String> = of.iter().flat_map(|of| match of {
            Of::Folder(f) => self.inside.iter().filter(|i| i.1 == *f).map(|i| i.0.clone()).collect::<Vec<_>>(),
            Of::Disk(n) => self.disks.values().filter(|d| d.number == *n).flat_map(|d| d.items.iter().map(|i| i.id.clone())).collect(),
        }).collect();
        let mut a = answers();
        if a.silent != silent {
            a.silent = silent;
            drop(a);
            self.tell();
        }
    }

    fn tell(&self) {
        CHANGES.fetch_add(1, SeqCst);
        (self.told)();
    }

    fn keep(&mut self) {
        if answers().of.is_none() {
            return;
        }
        let all = self.inside.iter().map(|i| &i.0).chain(self.disks.values().flat_map(|d| d.items.iter().map(|i| &i.id)));
        self.kept.why = all.filter_map(|id| Some((id.clone(), known(id)?))).collect();
        if self.kept != self.written {
            let _ = write_json(&file(), &self.kept);
            self.written.clone_from(&self.kept);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "22 1 0:21 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n\
        30 22 0:30 / /home rw - btrfs /dev/sda2 rw\n\
        40 22 8:17 / /run/media/player/My\\040Disk rw shared:9 - fuseblk /dev/sdb1 rw\n\
        41 22 0:50 / /mnt/nas rw - nfs4 nas:/games rw\n";

    #[test]
    fn what_is_mounted_where() {
        let all = mounts(TABLE);
        let on = |p: &str| mount_of(Path::new(p), &all).map(|m| (m.at.to_str().unwrap().to_string(), m.network)).unwrap();
        assert_eq!(on("/home/player/Games/a.iso"), ("/home".into(), false));
        assert_eq!(on("/run/media/player/My Disk/a.iso"), ("/run/media/player/My Disk".into(), false));
        assert_eq!(on("/mnt/nas/a.iso"), ("/mnt/nas".into(), true));
        assert_eq!(on("/mnt/nas2/a.iso"), ("/".into(), false));
        assert_eq!(listed_mounts("# /dev/x /old ext4\nUUID=1 / ext4 defaults 0 1\nUUID=2 /srv/my\\040games ext4\nUUID=3 none swap\n"), [Path::new("/srv/my games")]);
    }

    /// The disks behind links are found out without a question to any of them.
    #[test]
    fn links_are_followed_up_to_another_disk() {
        let all = mounts(TABLE);
        let mut asked = Vec::new();
        let mut to = |p: &str| leads_to(Path::new(p), &all, Path::new("/home/player"), &mut |p| {
            asked.push(p.to_path_buf());
            match p.to_str().unwrap() {
                "/home/player/Games" => Some("../../mnt/nas/Games".into()),
                "/home/player/loop" => Some("loop".into()),
                "/home/player/more" => Some("Games/more".into()),
                _ => None,
            }
        });
        assert_eq!(to("/home/player/Games/x/a.iso"), Path::new("/mnt/nas/Games/x/a.iso"));
        assert_eq!(to("/home/player/more/a.iso"), Path::new("/mnt/nas/Games/more/a.iso"));
        assert_eq!(to("/home/player/b.iso"), Path::new("/home/player/b.iso"));
        assert_eq!(to("/run/media/player/My Disk/c.iso"), Path::new("/run/media/player/My Disk/c.iso"));
        to("/home/player/loop/d.iso");
        assert!(!asked.iter().any(|p| p.starts_with("/mnt/nas") || p.starts_with("/run/media/player/My Disk")), "{asked:?}");
    }

    #[test]
    fn away_or_gone() {
        let all = mounts(TABLE);
        let away = |p: &str, was: Option<&str>| is_away(Path::new(p), &all, was.map(Path::new), &["/srv/games".into()]);
        // in the home, and on a disk that is there
        assert!(!away("/home/player/Games/a.iso", None));
        assert!(!away("/run/media/player/My Disk/a.iso", Some("/run/media/player/My Disk")));
        assert!(!away("/mnt/nas/a.iso", Some("/mnt/nas")));
        // where disks are mounted, where the system's list has one, and where one was
        assert!(away("/run/media/player/Other/a.iso", None));
        assert!(away("/srv/games/a.iso", None));
        assert!(away("/data/a.iso", Some("/data")));
        assert!(!away("/data/a.iso", None));
    }

    #[test]
    fn only_the_names_that_lead_to_a_game_count() {
        let d = std::env::temp_dir().join(format!("pogue-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::write(d.join("a/b/game.iso"), "x").unwrap();
        let mut b = Beside::new().unwrap();
        let items = [Item { id: "x".into(), path: d.join("a/b/game.iso"), was_on: None }];
        let asking = Asking::new(Of::Disk(0), PATIENCE);
        b.follow(&d, &items, &asking);
        std::fs::write(d.join("a/b/other"), "x").unwrap();
        std::fs::write(d.join("c"), "x").unwrap();
        assert!(!b.any());
        std::fs::rename(d.join("a"), d.join("away")).unwrap();
        assert!(b.any());
        b.follow(&d, &items, &asking);
        std::fs::rename(d.join("away"), d.join("a")).unwrap();
        assert!(b.any());
        b.follow(&d, &items, &asking);
        std::fs::remove_file(d.join("a/b/game.iso")).unwrap();
        assert!(b.any() && !b.any());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
