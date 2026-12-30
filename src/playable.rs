//! Whether a game of the library can be played, and if not, why: the one answer that the library, the sidebar, Play, arcade
//! mode and other computers go by.
//!
//! For what is in a library folder that folder's own thread says it (folders.rs). The other games are looked for here, by
//! asking the disk or share they are on (reach.rs) when the library or what is mounted changes, or when the system tells of a
//! change beside one of its games, and at no other time: it may be asleep. The window itself never asks. Until there is an answer
//! a game stays as it was.
use crate::apps::App;
use crate::consoles::{read_json, write_json};
use crate::reach::{beat, mount_of, mounts, unescaped, How, Links, Mount, Not};
use crate::{folders, paths, reach};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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

/// After the last change that was told of, before looking: files come in many.
const QUIET: Duration = Duration::from_secs(1);
/// How often a share is asked again at most when the player comes back to the window: nobody tells of changes there.
const NETWORK: Duration = Duration::from_secs(600);
/// While a game is played nothing is looked at.
const PLAYING: Duration = Duration::from_secs(15);
/// How often the window is told of answers at most, and a disk that takes longer than `SLOW` for one has a break after it.
const TELL: Duration = Duration::from_millis(200);
const SLOW: Duration = Duration::from_millis(20);
/// A disk that stopped answering again is given this long before it is asked once more, then twice that, up to the longest.
const PAUSE: Duration = Duration::from_secs(15);
const LONGEST: Duration = Duration::from_secs(300);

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
    match answers().known(&a.id()) {
        Some(Why::Gone) if a.is_uwp() => Some(Why::Package),
        None if a.broken() => Some(Why::Package),
        w => w,
    }
}

/// Whether a game's file, at `path`, is there, without asking its disk: None when that is away or hasn't answered yet, which is
/// told of as a change when it does. (A command has nobody else to ask, and asks; so does who wants to know of a game that
/// is another launcher's.)
pub fn is_there(id: &str, path: &Path) -> Option<bool> {
    if EAR.get().is_none() || !is_own(id) {
        return Some(path.exists());
    }
    let a = answers();
    match a.all.get(id) {
        _ if a.asleep.contains(id) => None,
        Some(Some(Why::Away)) => None,
        Some(why) => Some(why.is_none()),
        None => None,
    }
}

/// The same for whether that is a folder.
pub fn is_folder(id: &str, path: &Path) -> Option<bool> {
    if EAR.get().is_none() || !is_own(id) {
        return Some(path.is_dir());
    }
    let a = answers();
    matches!(a.all.get(id), Some(None)).then(|| a.folders.contains(id))
}

/// Whether answers come by themselves, as with the window open.
pub fn is_followed() -> bool {
    EAR.get().is_some()
}

/// Whether Pogue has this game itself.
fn is_own(id: &str) -> bool {
    id.starts_with(folders::WIN) || id.split_once(':').is_some_and(|(k, _)| crate::consoles::Console::ALL.iter().any(|c| c.source().key() == k))
}

/// Whether there will be an answer about this game, as far as is known.
pub fn is_asked_for(id: &str) -> bool {
    EAR.get().is_some() && answers().is_open(id)
}

/// Whether that answer comes from a library folder's thread, which may be the one that wants to know.
pub fn is_asked_by_folder(id: &str) -> bool {
    answers().in_folders.contains(id)
}

/// Whether a Store app's package folder was found.
pub fn is_back(a: &App) -> bool {
    matches!(answers().all.get(&a.id()), Some(None))
}

/// Goes up whenever an answer is another one, or the first.
pub fn changes() -> u64 {
    CHANGES.load(SeqCst)
}

#[derive(Default)]
struct Answers {
    all: HashMap<String, Option<Why>>,
    /// How it was the last time, for those there is no answer about yet.
    before: HashMap<String, Why>,
    /// The games that are followed, once that is known.
    of: Option<HashSet<String>>,
    /// Those of them in a library folder.
    in_folders: HashSet<String>,
    /// Those that are a folder.
    folders: HashSet<String>,
    /// Those on a share that is only mounted when it is asked for, and isn't now: they are as they were.
    asleep: HashSet<String>,
}

/// What a game's disk said about it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Answer {
    Here { folder: bool },
    Not(Why),
}

impl Answers {
    fn known(&self, id: &str) -> Option<Why> {
        self.all.get(id).copied().unwrap_or_else(|| self.before.get(id).copied())
    }
    /// Whether it is followed, or may be, and there is no answer yet.
    fn is_open(&self, id: &str) -> bool {
        !self.all.contains_key(id) && !self.asleep.contains(id) && self.of.as_ref().map_or_else(|| is_own(id), |all| all.contains(id))
    }
    /// Whether that is news.
    fn put(&mut self, id: &str, answer: Result<Answer, Not>) -> bool {
        let why = match answer {
            Ok(Answer::Here { folder }) => {
                let news = if folder { self.folders.insert(id.into()) } else { self.folders.remove(id) };
                self.asleep.remove(id);
                self.before.remove(id);
                return self.all.insert(id.into(), None) != Some(None) || news;
            }
            Ok(Answer::Not(why)) => why,
            Err(Not::Silent) => Why::Away,
            Err(Not::Asleep) => return self.asleep.insert(id.into()),
            Err(Not::Slow) => return false,
        };
        self.asleep.remove(id);
        self.before.remove(id);
        self.all.insert(id.into(), Some(why)) != Some(Some(why))
    }
}

static CHANGES: AtomicU64 = AtomicU64::new(1);
static ANSWERS: OnceLock<Mutex<Answers>> = OnceLock::new();

fn answers() -> MutexGuard<'static, Answers> {
    ANSWERS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A library folder's thread has looked for the games in it.
pub fn folder_answered(all: &[(String, Result<Answer, Not>)]) {
    let mut a = answers();
    let news = all.iter().filter(|(id, why)| a.put(id, *why)).count() > 0;
    drop(a);
    if news {
        say(Say::Told);
    }
}

/// Something about the games in the library has changed that was found out meanwhile: it is read again.
pub fn news() {
    say(Say::Told);
}

/// Ask about one game now, whatever was known of it: the player wants to play it. This waits for its disk.
pub fn ask_now(a: &App) -> Option<Why> {
    if a.other.as_ref().is_some_and(|g| !g.extras.is_empty()) {
        return Some(Why::Extras);
    }
    let id = a.id();
    let path = match &a.other {
        None => a.source.clone(),
        Some(g) if g.is_windows() => crate::wingames::load(g.native_id()).map(|g| g.exe),
        Some(_) => crate::bundle::console_game(a).map(|(_, k)| k.path),
    };
    let Some(path) = path.filter(|p| p.is_absolute()) else { return why(a) };
    let kept: Kept = read_json(&file());
    let (all, listed) = (reach::now(), listed());
    let mut found = Err(Not::Slow);
    reach::each(&[path], How::by_player(), move |_, to| look(to, |p| is_away(p, &all, kept.on.get(&id).map(PathBuf::as_path), &listed)), |_, a| found = a);
    folder_answered(&[(a.id(), found)]);
    let why = match found {
        Ok(Answer::Here { .. }) | Err(Not::Slow | Not::Asleep) => None,
        Ok(Answer::Not(why)) => Some(why),
        Err(Not::Silent) => Some(Why::Away),
    };
    why.map(|w| if w == Why::Gone && a.is_uwp() { Why::Package } else { w })
}

// --------------------------------------------------------------------------------------------------------------- one disk

/// Where the system mounts disks by itself, or by its list.
fn listed_mounts(fstab: &str) -> Vec<PathBuf> {
    fstab.lines().map(str::trim).filter(|l| !l.starts_with('#')).filter_map(|l| l.split_whitespace().nth(1)).map(unescaped)
        .filter(|p| p.is_absolute() && *p != Path::new("/")).collect()
}

fn listed() -> Vec<PathBuf> {
    listed_mounts(&std::fs::read_to_string("/etc/fstab").unwrap_or_default())
}

/// Whether what isn't there is on a disk or share that is away, or else is gone. `was_on`: where that was mounted when the
/// game was last seen.
pub fn is_away(path: &Path, all: &[Mount], was_on: Option<&Path>, listed: &[PathBuf]) -> bool {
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
    let left = path.ancestors().skip(1).find(|d| { beat(); d.is_dir() }).unwrap_or(Path::new("/"));
    let users = left.parent() == Some(place) && place != Path::new("/mnt") && left.file_name() == paths::home().file_name();
    place.starts_with(left) || users || std::fs::read_dir(left).is_ok_and(|mut d| d.next().is_none())
}

/// A game that is looked for.
#[derive(Clone, PartialEq, Debug)]
struct Item {
    id: String,
    path: PathBuf,
}

struct Disk {
    mount: Mount,
    items: Vec<Item>,
    /// By whom its answers come: those of one that it took the place of don't count.
    round: u64,
    /// When it is to be asked, and whether the player wants that.
    due: Option<Instant>,
    by_player: bool,
    /// It is being asked, since when.
    asking: Option<Instant>,
    asked: Option<Instant>,
    /// How many times one after the other something gave no answer: it is asked again when it does.
    silent: u32,
}

/// `is_away`: whether what isn't there is on a disk that isn't either.
pub fn look(at: &Path, is_away: impl Fn(&Path) -> bool) -> Answer {
    match std::fs::metadata(at) {
        Ok(m) => Answer::Here { folder: m.is_dir() },
        Err(e) if [ErrorKind::NotFound, ErrorKind::NotADirectory].contains(&e.kind()) => {
            beat();
            Answer::Not(if is_away(at) { Why::Away } else { Why::Gone })
        }
        // (it is there, and may be another's: starting it says more)
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Answer::Here { folder: false },
        Err(_) => Answer::Not(Why::Away),
    }
}

impl Disk {
    /// It answers again. (One that does so only now and then is asked less and less.)
    fn ask_again(&mut self) {
        let wait = if self.silent < 2 { Duration::ZERO } else { LONGEST.min(PAUSE * 2u32.saturating_pow(self.silent - 2)) };
        self.due = Some(Instant::now() + wait);
    }
}

/// The names that lead to the games, and the disk each is on, by the number the system has for their folder.
type Names = Mutex<HashMap<i32, (PathBuf, HashSet<OsString>)>>;

/// What the system tells of those names (inotify), and of nothing else in their folders.
#[derive(Clone)]
struct Beside {
    fd: Arc<OwnedFd>,
    names: Arc<Names>,
}

impl Beside {
    fn new() -> Option<Beside> {
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        (fd >= 0).then(|| Beside { fd: Arc::new(unsafe { OwnedFd::from_raw_fd(fd) }), names: Arc::default() })
    }

    /// The outer folders first: what comes into one later is told of by it.
    fn follow(&self, disk: &Path, path: &Path) {
        let what = libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_DELETE | libc::IN_ONLYDIR;
        let all: Vec<&Path> = path.ancestors().take_while(|p| p.starts_with(disk) && *p != disk).collect();
        for p in all.into_iter().rev() {
            let (Some(d), Some(n)) = (p.parent(), p.file_name()) else { return };
            let Ok(c) = std::ffi::CString::new(d.as_os_str().as_bytes()) else { return };
            let w = unsafe { libc::inotify_add_watch(self.fd.as_raw_fd(), c.as_ptr(), what) };
            beat();
            if w >= 0 {
                self.names.lock().unwrap_or_else(|e| e.into_inner()).entry(w).or_insert_with(|| (disk.into(), HashSet::new())).1.insert(n.into());
            }
        }
    }

    /// The disks on which some of the names have come or gone (None: there was more than could be told). All of it is read.
    fn told(&self) -> BTreeSet<Option<PathBuf>> {
        let mut b = [0u8; 8192];
        let mut disks = BTreeSet::new();
        loop {
            let n = unsafe { libc::read(self.fd.as_raw_fd(), b.as_mut_ptr().cast(), b.len()) };
            if n <= 0 {
                return disks;
            }
            let mut names = self.names.lock().unwrap_or_else(|e| e.into_inner());
            let mut at = 0;
            while at + 16 <= n as usize {
                let of = |i: usize| u32::from_ne_bytes(b[at + i..at + i + 4].try_into().unwrap_or_default());
                let (w, mask, long) = (of(0) as i32, of(4), of(12) as usize);
                let name = b.get(at + 16..at + 16 + long).unwrap_or_default().split(|c| *c == 0).next().unwrap_or_default();
                if mask & libc::IN_Q_OVERFLOW != 0 {
                    disks.insert(None);
                } else if mask & libc::IN_IGNORED != 0 {
                    names.remove(&w);
                } else if let Some((disk, _)) = names.get(&w).filter(|(_, all)| all.contains(OsStr::from_bytes(name))) {
                    disks.insert(Some(disk.clone()));
                }
                at += 16 + long;
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------- the one that knows all

enum Say {
    /// The library may have changed: the folders with a thread of their own, and the Store apps' packages.
    Follow(Vec<PathBuf>, Vec<(String, PathBuf)>),
    /// The player wants all of them to be looked at again.
    Look,
    /// At shares that weren't asked for a while.
    Shares,
    /// One that didn't answer has.
    Back,
    /// There are other answers, or something else that the library should know.
    Told,
    /// A disk's answer about these games, and the disk they turned out to be on.
    Answer(PathBuf, u64, Vec<String>, Result<(Answer, PathBuf), Not>),
    /// That was all of them, and whether some got none.
    Asked(PathBuf, u64, bool),
}

struct Ear {
    say: Sender<Say>,
    wake: UnixStream,
}

static EAR: OnceLock<Ear> = OnceLock::new();

fn say(what: Say) {
    if let Some(e) = EAR.get() {
        let _ = e.say.send(what);
        // (when it is full, enough was said to wake it)
        let _ = (&e.wake).write(&[1]);
    }
}

/// `told` is called whenever an answer is another one.
pub fn start(told: impl Fn() + Send + 'static) {
    let Ok((wake, woken)) = UnixStream::pair() else { return };
    if wake.set_nonblocking(true).and(woken.set_nonblocking(true)).is_err() {
        return;
    }
    let (say_it, heard) = channel();
    if EAR.set(Ear { say: say_it, wake }).is_err() {
        return;
    }
    reach::when_back(|| say(Say::Back));
    let kept: Kept = read_json(&file());
    answers().before = kept.why.clone().into_iter().collect();
    let all = All { heard, woken, told: Box::new(told), written: kept.clone(), kept, disks: BTreeMap::new(), table: String::new(), mounts: Vec::new(), listed: Vec::new(),
        folders: Vec::new(), store: Vec::new(), beside: Beside::new(), back: None, round: 0, news: None };
    let _ = std::thread::Builder::new().name("playable".into()).spawn(move || all.run());
}

pub fn follow(folders: Vec<PathBuf>, store: Vec<(String, PathBuf)>) {
    say(Say::Follow(folders, store));
}

/// The player wants everything to be looked at again.
pub fn look_again() {
    say(Say::Look);
}

pub fn look_at_shares() {
    say(Say::Shares);
}

/// For commands: the answers about these, once there are some.
pub fn wait_for(apps: &[App]) {
    start(|| {});
    follow(Vec::new(), packages(apps));
    let since = Instant::now();
    let there = || {
        let a = answers();
        a.of.as_ref().is_some_and(|all| all.iter().all(|id| !a.is_open(id)))
    };
    while !there() && since.elapsed() < 2 * reach::patience() {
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
    /// What is mounted, as the system says it and as it is read, and what could be.
    table: String,
    mounts: Vec<Mount>,
    listed: Vec<PathBuf>,
    folders: Vec<PathBuf>,
    store: Vec<(String, PathBuf)>,
    beside: Option<Beside>,
    /// When one that gave no answer did.
    back: Option<Instant>,
    /// Counts the disks.
    round: u64,
    /// When the window is told that there are other answers.
    news: Option<Instant>,
}

impl All {
    fn run(mut self) {
        let mut table = std::fs::File::open("/proc/self/mountinfo").ok();
        self.read_mounts();
        loop {
            let fds = [table.as_ref().map(|t| t.as_raw_fd()), Some(self.woken.as_raw_fd()), self.beside.as_ref().map(|b| b.fd.as_raw_fd())];
            let mut fds = fds.map(|fd| libc::pollfd { fd: fd.unwrap_or(-1), events: libc::POLLIN, revents: 0 });
            // (a table can always be read: another one is told of by this)
            fds[0].events = libc::POLLPRI;
            let next = self.disks.values().filter(|d| d.asking.is_none()).filter_map(|d| d.due).chain(self.news).min();
            let most = next.map_or(-1, |n| n.saturating_duration_since(Instant::now()).as_millis() as i32 + 1);
            unsafe { libc::poll(fds.as_mut_ptr(), 3, most) };
            let mut again = false;
            if fds[0].revents != 0 || cfg!(debug_assertions) && std::env::var_os("POGUE_TEST_MOUNTS").is_some() {
                use std::io::Seek;
                // (one that can't be read would be asked for without end)
                if table.as_mut().is_some_and(|t| t.rewind().and_then(|()| t.read_to_end(&mut Vec::new())).is_err()) {
                    table = None;
                }
                again = self.read_mounts();
            }
            while matches!((&self.woken).read(&mut [0u8; 256]), Ok(n) if n > 0) {}
            for s in self.heard.try_iter().collect::<Vec<_>>() {
                match s {
                    Say::Follow(folders, store) => {
                        (self.folders, self.store) = (folders, store);
                        again = true;
                    }
                    // (links may lead elsewhere now)
                    Say::Look => {
                        self.share_out();
                        self.disks.values_mut().for_each(|d| d.by_player = true);
                        self.ask_at(Duration::ZERO, |_| true);
                    }
                    Say::Shares => self.ask_at(Duration::ZERO, |d| d.mount.network && d.asked.is_none_or(|a| a.elapsed() > NETWORK)),
                    Say::Back => {
                        self.back = Some(Instant::now());
                        self.disks.values_mut().filter(|d| d.silent > 0).for_each(Disk::ask_again);
                    }
                    Say::Told => self.tell_soon(),
                    Say::Answer(at, round, ids, found) => self.answered(&at, round, &ids, found),
                    Say::Asked(at, round, silent) => {
                        if let Some(d) = self.disks.get_mut(&at).filter(|d| d.round == round) {
                            let since = d.asking.take();
                            d.asked = Some(Instant::now());
                            d.silent = if silent { d.silent + 1 } else { 0 };
                            // (it answered just now, before anybody here knew that it didn't)
                            if silent && self.back >= since {
                                d.ask_again();
                            }
                        }
                    }
                }
            }
            if again {
                self.share_out();
            }
            let told = self.beside.as_ref().map(|b| b.told()).unwrap_or_default();
            if !told.is_empty() {
                self.ask_at(QUIET, |d| told.contains(&None) || told.contains(&Some(d.mount.at.clone())));
            }
            self.ask();
            if self.news.is_some_and(|n| n <= Instant::now()) {
                self.news = None;
                CHANGES.fetch_add(1, SeqCst);
                (self.told)();
            }
            if self.news.is_none() {
                self.keep();
            }
        }
    }

    /// Whether something else is mounted now.
    fn read_mounts(&mut self) -> bool {
        let text = reach::table();
        self.mounts = mounts(&text);
        self.listed = listed();
        std::mem::replace(&mut self.table, text) != self.table
    }

    fn tell_soon(&mut self) {
        self.news.get_or_insert_with(|| Instant::now() + TELL);
    }

    fn ask_at(&mut self, wait: Duration, which: impl Fn(&Disk) -> bool) {
        for d in self.disks.values_mut().filter(|d| which(d)) {
            d.due = Some(Instant::now() + wait);
        }
    }

    /// Give each disk its games. Only those with others than before are asked.
    fn share_out(&mut self) {
        let mut links = Links::now();
        links.mounts.clone_from(&self.mounts);
        let folders: Vec<(PathBuf, PathBuf)> = self.folders.iter().map(|f| (f.clone(), links.lead(f))).collect();
        let mut disks: BTreeMap<PathBuf, (Mount, Vec<Item>)> = BTreeMap::new();
        let (mut of, mut in_folders) = (HashSet::new(), HashSet::new());
        for (id, path) in folders::library().into_iter().chain(self.store.iter().cloned()).filter(|g| g.1.is_absolute()) {
            of.insert(id.clone());
            // (as the folder's own thread tells them, folders.rs)
            if folders.iter().any(|(f, lead)| path.starts_with(f) || path.starts_with(lead)) {
                in_folders.insert(id);
                continue;
            }
            let mount = mount_of(&links.lead(&path), &self.mounts).cloned().unwrap_or(Mount { id: 0, at: "/".into(), network: false, on_demand: false });
            disks.entry(mount.at.clone()).or_insert_with(|| (mount, Vec::new())).1.push(Item { id, path });
        }
        self.disks.retain(|at, _| disks.contains_key(at));
        for (at, (mount, items)) in disks {
            if self.disks.get(&at).is_none_or(|d| d.mount != mount || d.items != items) {
                self.round += 1;
                let asked = self.disks.get(&at).and_then(|d| d.asked);
                self.disks.insert(at, Disk { mount, items, round: self.round, due: Some(Instant::now()), by_player: false, asking: None, asked, silent: 0 });
            }
        }
        self.kept.on.retain(|id, _| of.contains(id));
        let mut a = answers();
        a.all.retain(|id, _| of.contains(id));
        a.folders.retain(|id| of.contains(id));
        a.asleep.retain(|id| of.contains(id));
        (a.of, a.in_folders) = (Some(of), in_folders);
    }

    /// Ask the disks that are due, each on a thread of its own: some take long, or never answer.
    fn ask(&mut self) {
        let is_due = |d: &Disk| d.asking.is_none() && d.due.is_some_and(|t| t <= Instant::now());
        if !self.disks.values().any(is_due) {
            return;
        }
        // (the first look, and what the player wants, can't wait until a game is over)
        let playing = folders::is_playing();
        for (at, d) in self.disks.iter_mut().filter(|(_, d)| is_due(d)) {
            if playing && d.asked.is_some() && !d.by_player {
                d.due = Some(Instant::now() + PLAYING);
                continue;
            }
            d.due = None;
            let how = if std::mem::take(&mut d.by_player) { How::by_player() } else { How::patient() };
            let mut games: HashMap<PathBuf, Vec<String>> = HashMap::new();
            d.items.iter().for_each(|i| games.entry(i.path.clone()).or_default().push(i.id.clone()));
            let paths: Vec<PathBuf> = games.keys().cloned().collect();
            let was_on: HashMap<PathBuf, PathBuf> = games.iter().filter_map(|(p, ids)| Some((p.clone(), ids.iter().find_map(|id| self.kept.on.get(id))?.clone()))).collect();
            let (all, listed, beside, at, round) = (self.mounts.clone(), self.listed.clone(), self.beside.clone(), at.clone(), d.round);
            let ask = move |p: &Path, to: &Path| {
                let since = Instant::now();
                let disk = mount_of(to, &all).map_or(Path::new("/"), |m| &m.at);
                if let Some(b) = &beside {
                    b.follow(disk, to);
                }
                let found = look(to, |to| is_away(to, &all, was_on.get(p).map(PathBuf::as_path), &listed));
                // (others want something of it too)
                let took = since.elapsed();
                if took > SLOW {
                    beat();
                    std::thread::sleep(took.min(Duration::from_secs(1)));
                }
                (found, disk.to_path_buf())
            };
            let asked = std::thread::Builder::new().name("playable-ask".into()).spawn(move || {
                let mut silent = false;
                reach::each(&paths, how, ask, |p, found| {
                    silent |= found == Err(Not::Silent);
                    say(Say::Answer(at.clone(), round, games.remove(&p).unwrap_or_default(), found));
                });
                say(Say::Asked(at, round, silent));
            });
            d.asking = asked.is_ok().then(Instant::now);
        }
    }

    fn answered(&mut self, at: &Path, round: u64, ids: &[String], found: Result<(Answer, PathBuf), Not>) {
        if self.disks.get(at).is_none_or(|d| d.round != round) {
            return;
        }
        if let Ok((Answer::Here { .. }, disk)) = &found {
            for id in ids {
                if paths::home().starts_with(disk) { self.kept.on.remove(id) } else { self.kept.on.insert(id.clone(), disk.clone()) };
            }
        }
        let found = found.map(|f| f.0);
        let mut a = answers();
        let news = ids.iter().filter(|id| a.put(id, found)).count() > 0;
        drop(a);
        if news {
            self.tell_soon();
        }
    }

    fn keep(&mut self) {
        let a = answers();
        let Some(of) = &a.of else { return };
        self.kept.why = of.iter().filter_map(|id| Some((id.clone(), a.known(id)?))).collect();
        drop(a);
        if self.kept != self.written {
            let _ = write_json(&file(), &self.kept);
            self.written.clone_from(&self.kept);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn away_or_gone() {
        let all = mounts("22 1 0:21 / / rw - ext4 /dev/sda1 rw\n30 22 0:30 / /home rw - btrfs /dev/sda2 rw\n\
            40 22 8:17 / /run/media/player/My\\040Disk rw - fuseblk /dev/sdb1 rw\n41 22 0:50 / /mnt/nas rw - nfs4 nas:/games rw\n");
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
        assert_eq!(listed_mounts("# /dev/x /old ext4\nUUID=1 / ext4 defaults 0 1\nUUID=2 /srv/my\\040games ext4\nUUID=3 none swap\n"), [Path::new("/srv/my games")]);
    }

    #[test]
    fn only_the_names_that_lead_to_a_game_count() {
        let d = std::env::temp_dir().join(format!("pogue-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        let game = d.join("a/b/game.iso");
        std::fs::write(&game, "x").unwrap();
        let b = Beside::new().unwrap();
        let any = || b.told() == [Some(d.clone())].into();
        b.follow(&d, &game);
        std::fs::write(d.join("a/b/other"), "x").unwrap();
        std::fs::write(d.join("c"), "x").unwrap();
        assert!(!any());
        std::fs::rename(d.join("a"), d.join("away")).unwrap();
        assert!(any());
        b.follow(&d, &game);
        std::fs::rename(d.join("away"), d.join("a")).unwrap();
        assert!(any());
        b.follow(&d, &game);
        std::fs::remove_file(&game).unwrap();
        assert!(any() && !any());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
