//! Whether files are there, without waiting for a disk that doesn't answer: a network share whose computer is gone keeps
//! whoever asks waiting, for minutes or for good. Each disk is asked by a thread of its own, and one that was waited for in
//! vain isn't asked again before it has answered, unless the player wants it.
use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// How long a disk is given for one answer: one that was asleep has started by then.
pub fn patience() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(s) = std::env::var("POGUE_TEST_PATIENCE").ok().and_then(|s| s.parse().ok()) {
        return Duration::from_secs(s);
    }
    Duration::from_secs(15)
}

/// How disks are asked.
#[derive(Clone, Copy)]
pub struct How {
    /// One that gives no answer to one question for this long doesn't answer. (One that is only slow may take as long as it
    /// needs for all of them.)
    pub patience: Duration,
    /// Whoever asks has no more time than this for all of it.
    pub most: Option<Duration>,
    /// The player wants it: what is only mounted when it is asked for is mounted.
    pub wakes: bool,
    /// A disk that hasn't answered yet is given that time once more.
    pub again: bool,
}

impl How {
    pub fn patient() -> How {
        How { patience: patience(), most: None, wakes: false, again: false }
    }
    pub fn at_most(most: Duration) -> How {
        How { most: Some(most), ..How::patient() }
    }
    pub fn by_player() -> How {
        How { wakes: true, again: true, ..How::patient() }
    }
}

/// Why there is no answer about a place.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Not {
    /// Its disk gives none.
    Silent,
    /// It is on a share that is mounted when it is asked for, and isn't now.
    Asleep,
    /// There was no more time.
    Slow,
}

/// What was seen where a file should be.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct At {
    pub here: bool,
    /// The disk it is on, or would be.
    pub disk: u64,
    /// It isn't there, and other files are beside where it was.
    pub beside: bool,
}

fn at(p: &Path) -> At {
    if let Ok(m) = p.metadata() {
        return At { here: m.is_file() || m.is_dir(), disk: m.dev(), beside: false };
    }
    let disk = p.ancestors().skip(1).find_map(|a| { beat(); a.metadata().ok() }).map_or(0, |m| m.dev());
    beat();
    At { here: false, disk, beside: p.parent().and_then(|d| std::fs::read_dir(d).ok()).is_some_and(|mut d| d.next().is_some()) }
}

/// A disk, by where and as what it is mounted: one that is connected anew is another.
type Disk = (PathBuf, u64);

/// The disks that somebody stopped waiting for, with when they gave their last answer.
static STUCK: Mutex<BTreeMap<Disk, Instant>> = Mutex::new(BTreeMap::new());
/// Told when one of them has answered.
static BACK: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

fn stuck() -> MutexGuard<'static, BTreeMap<Disk, Instant>> {
    STUCK.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn when_back(told: impl Fn() + Send + Sync + 'static) {
    let _ = BACK.set(Box::new(told));
}

/// Whether every disk that is mounted answers: who has to look at all of them would wait for good for one that doesn't.
pub fn all_answer() -> bool {
    let mut all = true;
    each(&now().into_iter().map(|m| m.at).collect::<Vec<_>>(), How::patient(), |_, p| p.metadata().is_ok(), |_, a| all &= a != Err(Not::Silent));
    all
}

/// What is at each of these places, of those there is an answer about, and why there is none about the others.
pub fn look(paths: &[PathBuf], how: How) -> HashMap<PathBuf, Result<At, Not>> {
    let mut all = HashMap::new();
    each(paths, how, |_, p| at(p), |p, a| { all.insert(p, a); });
    all
}

/// Ask one place.
pub fn ask<T: Send + 'static>(path: &Path, how: How, what: impl Fn(&Path) -> T + Send + Sync + 'static) -> Result<T, Not> {
    let mut found = Err(Not::Slow);
    each(&[path.to_path_buf()], how, move |p, _| what(p), |_, a| found = a);
    found
}

/// The device a folder is on: None if it isn't there.
pub fn device(folder: &Path, how: How) -> Result<Option<u64>, Not> {
    ask(folder, how, |p| p.metadata().ok().map(|m| m.dev()))
}

/// What is known of a place without waiting for it, for the window (which looks again soon): None until its disk has said
/// something. Asked again when nobody has wanted to know for a while.
pub fn soon<T: Clone + Send + 'static>(what: &'static str, path: &Path, ask_it: impl Fn(&Path) -> T + Send + Sync + 'static) -> Option<T> {
    /// What was said, when it was wanted last, and when it was asked.
    type Known = HashMap<(&'static str, PathBuf), (Option<Box<dyn Any + Send>>, Instant, Instant)>;
    const WHILE: Duration = Duration::from_secs(20);
    static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();
    let known = || KNOWN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let (key, now) = ((what, path.to_path_buf()), Instant::now());
    let mut all = known();
    let is_new = !all.contains_key(&key);
    let (last, wanted, asked) = all.entry(key.clone()).or_insert((None, now, now));
    let last = last.as_ref().and_then(|l| l.downcast_ref::<T>()).cloned();
    if is_new || now - *wanted > WHILE || last.is_none() && now - *asked > WHILE {
        *asked = now;
        std::thread::spawn(move || if let Ok(a) = ask(&key.1.clone(), How::patient(), ask_it) {
            known().insert(key, (Some(Box::new(a)), Instant::now(), now));
        });
    }
    *wanted = now;
    last
}

/// Ask about each of these places, on a thread for each disk (`ask` gets it, and where it leads). `got` gets each answer when
/// it comes, or why there is none.
pub fn each<T: Send + 'static>(paths: &[PathBuf], how: How, ask: impl Fn(&Path, &Path) -> T + Send + Sync + 'static, got: impl FnMut(PathBuf, Result<T, Not>)) {
    let mut links = Links::now();
    let places: BTreeMap<PathBuf, PathBuf> = paths.iter().map(|p| (p.clone(), links.lead(p))).collect();
    each_with(places, how, links.mounts, ask, got);
}

/// When a disk gave its last answer to one that asks. Whoever asked may not wait any more.
struct Beat {
    disk: Disk,
    at: Mutex<(Instant, bool)>,
}

thread_local! {
    static BEAT: RefCell<Option<Arc<Beat>>> = const { RefCell::new(None) };
}

/// For what asks a disk more than one question: it has answered another one.
pub fn beat() {
    BEAT.with_borrow(|b| b.as_ref().map(|b| b.answered()));
}

impl Beat {
    /// Whether it is still waited for.
    fn answered(&self) -> bool {
        let mut at = self.at.lock().unwrap_or_else(|e| e.into_inner());
        at.0 = Instant::now();
        let waited = at.1;
        let back = stuck().remove(&self.disk).is_some();
        drop(at);
        if back {
            if let Some(told) = BACK.get() {
                told();
            }
        }
        waited
    }
    fn last(&self) -> Instant {
        self.at.lock().unwrap_or_else(|e| e.into_inner()).0
    }
    /// Nobody waits any more. (What it does last says whether it is stuck.)
    fn let_go(&self) {
        let mut at = self.at.lock().unwrap_or_else(|e| e.into_inner());
        at.1 = false;
        let mut all = stuck();
        let since = all.entry(self.disk.clone()).or_insert(at.0);
        *since = at.0.min(*since);
    }
}

/// A question: the place, where it leads as far as is known, and from how many disks it was sent on to another.
type Question = (PathBuf, PathBuf, u8);

enum Said<T> {
    Answer(PathBuf, T),
    /// It is on another disk.
    Leads(Question),
}

/// One disk that is asked.
struct Asked {
    beat: Arc<Beat>,
    questions: mpsc::Sender<Question>,
    open: HashSet<PathBuf>,
    given_up: bool,
}

fn each_with<T: Send + 'static>(places: BTreeMap<PathBuf, PathBuf>, how: How, mounts: Vec<Mount>, ask: impl Fn(&Path, &Path) -> T + Send + Sync + 'static,
                                mut got: impl FnMut(PathBuf, Result<T, Not>)) {
    let until = how.most.map(|m| Instant::now() + m);
    let (mounts, ask) = (Arc::new(mounts), Arc::new(ask));
    let (tx, rx) = mpsc::channel();
    let mut disks: BTreeMap<Disk, Asked> = BTreeMap::new();
    let mut todo: VecDeque<Question> = places.into_iter().map(|(p, to)| (p, to, 0)).collect();
    loop {
        while let Some(q) = todo.pop_front() {
            let mount = mount_of(&q.1, &mounts);
            if mount.is_some_and(|m| m.on_demand) && !how.wakes {
                got(q.0, Err(Not::Asleep));
                continue;
            }
            let disk = mount.map(Mount::disk).unwrap_or_default();
            if !disks.contains_key(&disk) {
                // (not waited for once more for as long as it has said nothing already)
                let silent = stuck().get(&disk).map(|s| s.elapsed()).filter(|s| !how.again && *s >= how.most.map_or(how.patience, |m| m.min(how.patience)));
                if let Some(s) = silent {
                    got(q.0, Err(if s >= how.patience { Not::Silent } else { Not::Slow }));
                    continue;
                }
                let beat = Arc::new(Beat { disk: disk.clone(), at: Mutex::new((Instant::now(), true)) });
                let (questions, asked) = mpsc::channel();
                let (tx, ask, mounts, mine) = (tx.clone(), ask.clone(), mounts.clone(), beat.clone());
                if std::thread::Builder::new().name("reach".into()).spawn(move || answer(asked, &mounts, mine, &*ask, &tx)).is_err() {
                    got(q.0, Err(Not::Slow));
                    continue;
                }
                disks.insert(disk.clone(), Asked { beat, questions, open: HashSet::new(), given_up: false });
            }
            let Some(d) = disks.get_mut(&disk) else { continue };
            if d.given_up {
                got(q.0, Err(Not::Silent));
                continue;
            }
            if d.open.is_empty() {
                d.beat.at.lock().unwrap_or_else(|e| e.into_inner()).0 = Instant::now();
            }
            d.open.insert(q.0.clone());
            let _ = d.questions.send(q);
        }
        let waited = disks.values().filter(|d| !d.open.is_empty()).map(|d| d.beat.last() + how.patience).min();
        let Some(next) = waited.map(|w| until.map_or(w, |u| u.min(w))) else { break };
        match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok((disk, said)) => {
                let Some(d) = disks.get_mut(&disk) else { continue };
                match said {
                    Said::Answer(p, a) if d.open.remove(&p) => got(p, Ok(a)),
                    Said::Leads(q) if d.open.remove(&q.0) => todo.push_back(q),
                    // (it was given up)
                    _ => {}
                }
            }
            Err(_) => {
                let over = until.is_some_and(|u| u <= Instant::now());
                for d in disks.values_mut().filter(|d| !d.open.is_empty()) {
                    let silent = d.beat.last().elapsed() >= how.patience;
                    if silent || over {
                        d.given_up = true;
                        d.beat.let_go();
                        d.open.drain().for_each(|p| got(p, Err(if silent { Not::Silent } else { Not::Slow })));
                    }
                }
            }
        }
    }
}

/// One disk's thread: what is asked of it, one after the other, for as long as anybody waits.
fn answer<T>(questions: mpsc::Receiver<Question>, mounts: &[Mount], beat: Arc<Beat>, ask: &dyn Fn(&Path, &Path) -> T, tx: &mpsc::Sender<(Disk, Said<T>)>) {
    BEAT.set(Some(beat.clone()));
    let home = crate::paths::home();
    let mut links = HashMap::new();
    for (p, to, hops) in questions {
        // (a link on this disk may lead to another, which has to answer for itself)
        let to = if hops >= MOST_LINKS { to } else {
            leads_to(&to, mounts, &home, Some(&beat.disk), &mut |l| links.entry(l.to_path_buf()).or_insert_with(|| {
                #[cfg(debug_assertions)]
                testing(l, false);
                let to = std::fs::read_link(l).ok();
                beat.answered();
                to
            }).clone())
        };
        let said = if hops < MOST_LINKS && mount_of(&to, mounts).map(Mount::disk).unwrap_or_default() != beat.disk {
            Said::Leads((p, to, hops + 1))
        } else {
            #[cfg(debug_assertions)]
            testing(&to, true);
            let a = ask(&p, &to);
            Said::Answer(p, a)
        };
        if !beat.answered() || tx.send((beat.disk.clone(), said)).is_err() {
            return;
        }
    }
}

const MOST_LINKS: u8 = 40;

#[derive(Clone, PartialEq, Debug)]
pub struct Mount {
    /// Another one each time.
    pub id: u64,
    pub at: PathBuf,
    pub network: bool,
    /// Nothing yet, but what mounts a share here as soon as somebody asks for it.
    pub on_demand: bool,
}

impl Mount {
    fn disk(&self) -> Disk {
        (self.at.clone(), self.id)
    }
}

/// What is mounted now, as the system says it. (POGUE_TEST_MOUNTS: a file that says it.)
pub fn table() -> String {
    #[cfg(debug_assertions)]
    if let Some(f) = std::env::var_os("POGUE_TEST_MOUNTS") {
        return std::fs::read_to_string(f).unwrap_or_default();
    }
    String::from_utf8_lossy(&std::fs::read("/proc/self/mountinfo").unwrap_or_default()).into()
}

pub fn now() -> Vec<Mount> {
    mounts(&table())
}

/// What is mounted (/proc/self/mountinfo), in its order.
pub fn mounts(text: &str) -> Vec<Mount> {
    text.lines().filter_map(|l| {
        let mut f = l.split(' ');
        let (id, at) = (f.next()?.parse().ok()?, unescaped(f.nth(3)?));
        let kind = l.split_once(" - ")?.1.split(' ').next()?;
        let network = kind.starts_with("nfs") || kind.starts_with("fuse.") || ["cifs", "smb3", "smbfs", "9p", "afs", "ceph", "autofs"].contains(&kind);
        Some(Mount { id, at, network, on_demand: kind == "autofs" })
    }).collect()
}

/// Spaces and the like are written "\040".
pub fn unescaped(s: &str) -> PathBuf {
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
pub fn mount_of<'a>(p: &Path, all: &'a [Mount]) -> Option<&'a Mount> {
    all.iter().filter(|m| p.starts_with(&m.at)).max_by_key(|m| m.at.as_os_str().len())
}

/// Where a path leads, without asking any disk but the one with the player's home, and `mine`: links are followed until another
/// begins.
fn leads_to(path: &Path, all: &[Mount], home: &Path, mine: Option<&Disk>, link: &mut dyn FnMut(&Path) -> Option<PathBuf>) -> PathBuf {
    let (mut at, mut links) = (PathBuf::from("/"), 0);
    let parts = |p: &Path| p.components().filter(|c| matches!(c, Component::Normal(_) | Component::ParentDir)).map(|c| c.as_os_str().to_os_string()).collect::<VecDeque<_>>();
    let mut todo = parts(path);
    while let Some(c) = todo.pop_front() {
        if c == ".." {
            at.pop();
            continue;
        }
        at.push(c);
        // (what `mine` is mounted in needn't be asked)
        if mine.is_some_and(|m| m.0.starts_with(&at)) && todo.front().is_some_and(|c| c != "..") {
            continue;
        }
        if mount_of(&at, all).is_some_and(|m| !home.starts_with(&m.at) && mine != Some(&m.disk())) {
            at.extend(&todo);
            return at;
        }
        if let Some(to) = link(&at).filter(|_| links < MOST_LINKS) {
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

/// Where paths lead as far as that can be told without asking another disk than the player's home is on, each link looked at
/// once.
pub struct Links {
    pub mounts: Vec<Mount>,
    seen: HashMap<PathBuf, Option<PathBuf>>,
}

impl Links {
    pub fn now() -> Links {
        Links { mounts: now(), seen: HashMap::new() }
    }
    pub fn lead(&mut self, path: &Path) -> PathBuf {
        leads_to(path, &self.mounts, &crate::paths::home(), None, &mut |p| self.seen.entry(p.into()).or_insert_with(|| std::fs::read_link(p).ok()).clone())
    }
}

/// POGUE_TEST_SILENT names a folder that doesn't answer as long as there is a file `<folder>.silent`, POGUE_TEST_SLOW one where
/// each question takes a while ("<milliseconds>:<folder>").
#[cfg(debug_assertions)]
fn testing(p: &Path, question: bool) {
    if let Some(d) = std::env::var_os("POGUE_TEST_SILENT").filter(|d| p.starts_with(d)) {
        let mut mark = d;
        mark.push(".silent");
        while Path::new(&mark).exists() {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    if let Some((ms, _)) = std::env::var("POGUE_TEST_SLOW").ok().as_deref().and_then(|s| s.split_once(':')).filter(|(_, d)| question && p.starts_with(d)) {
        std::thread::sleep(Duration::from_millis(ms.parse().unwrap_or(0)));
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
    }

    /// The disks behind links are found out without a question to any of them.
    #[test]
    fn links_are_followed_up_to_another_disk() {
        let all = mounts(TABLE);
        let mut asked = Vec::new();
        let mut to = |p: &str, mine: Option<&str>| {
            let mine = mine.and_then(|m| all.iter().find(|x| x.at == Path::new(m))).map(Mount::disk);
            leads_to(Path::new(p), &all, Path::new("/home/player"), mine.as_ref(), &mut |p| {
                asked.push(p.to_path_buf());
                match p.to_str().unwrap() {
                    "/home/player/Games" => Some("../../mnt/nas/Games".into()),
                    "/home/player/loop" => Some("loop".into()),
                    "/home/player/more" => Some("Games/more".into()),
                    "/run/media/player/My Disk/share" => Some("/home/player/Games".into()),
                    _ => None,
                }
            })
        };
        assert_eq!(to("/home/player/Games/x/a.iso", None), Path::new("/mnt/nas/Games/x/a.iso"));
        assert_eq!(to("/home/player/more/a.iso", None), Path::new("/mnt/nas/Games/more/a.iso"));
        assert_eq!(to("/home/player/b.iso", None), Path::new("/home/player/b.iso"));
        assert_eq!(to("/run/media/player/My Disk/share/c.iso", None), Path::new("/run/media/player/My Disk/share/c.iso"));
        to("/home/player/loop/d.iso", None);
        // (a disk's own thread asks that one too, and still none of the others)
        assert_eq!(to("/run/media/player/My Disk/share/c.iso", Some("/run/media/player/My Disk")), Path::new("/mnt/nas/Games/c.iso"));
        assert!(!asked.iter().any(|p| p.starts_with("/mnt/nas")), "{asked:?}");
    }

    type Got = Vec<(PathBuf, Result<(), Not>)>;

    fn asked(all: &[Mount], files: &[&str], how: How, ask: impl Fn(&Path) + Send + Sync + 'static) -> (Got, Duration) {
        let (since, mut got) = (Instant::now(), Got::new());
        each_with(files.iter().map(|f| (f.into(), f.into())).collect(), how, all.to_vec(), move |_, p| ask(p), |p, a| got.push((p, a)));
        got.sort_by(|a, b| a.0.cmp(&b.0));
        (got, since.elapsed())
    }

    fn mounted(at: &[&str]) -> Vec<Mount> {
        at.iter().map(|at| Mount { id: 0, at: at.into(), network: false, on_demand: false }).collect()
    }

    const fn how(ms: u64) -> How {
        How { patience: Duration::from_millis(ms), most: None, wakes: false, again: false }
    }

    #[test]
    fn a_disk_that_doesnt_answer_keeps_nobody_waiting() {
        let mut all = mounted(&["/", "/reach/dead", "/reach/there"]);
        let ask = |all: &[Mount], how| {
            let (got, took) = asked(all, &["/reach/c", "/reach/dead/a", "/reach/dead/d", "/reach/there/b"], how, |p| if p.starts_with("/reach/dead") { std::thread::sleep(Duration::from_millis(2500)) });
            (got.into_iter().map(|g| g.1).collect::<Vec<_>>(), took)
        };
        let silent = [Ok(()), Err(Not::Silent), Err(Not::Silent), Ok(())];
        let (got, took) = ask(&all, how(1000));
        assert_eq!(got, silent);
        assert!(took < Duration::from_millis(2400), "{took:?}");
        // it isn't waited for again
        let (got, took) = ask(&all, how(1000));
        assert_eq!(got, silent);
        assert!(took < Duration::from_millis(900), "{took:?}");
        // but when the player wants it, and by who has more time than it had
        assert_eq!(ask(&all, How { again: true, ..how(20_000) }).0, [Ok(()); 4]);
        // nor is one that was connected anew
        assert_eq!(ask(&all, how(1000)).0, silent);
        all.iter_mut().for_each(|m| m.id += 1);
        assert_eq!(ask(&all, how(20_000)).0, [Ok(()); 4]);
    }

    /// Only one question that gets no answer counts, not how long all of them take.
    #[test]
    fn a_slow_disk_is_no_silent_one() {
        let files: Vec<String> = (0..30).map(|i| format!("/reach/slow/{i}")).collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let all = mounted(&["/", "/reach/slow"]);
        let slow = |_: &Path| std::thread::sleep(Duration::from_millis(100));
        let (got, took) = asked(&all, &files, how(1500), slow);
        assert!(got.len() == 30 && got.iter().all(|g| g.1.is_ok()) && took > Duration::from_millis(2900), "{took:?} {got:?}");
        // nor when whoever asks has no time for all of it
        let (got, _) = asked(&all, &files, How { most: Some(Duration::from_millis(500)), ..how(1500) }, slow);
        assert!(got.iter().any(|g| g.1.is_ok()) && got.iter().any(|g| g.1 == Err(Not::Slow)) && !got.iter().any(|g| g.1 == Err(Not::Silent)), "{got:?}");
        // one question may have several parts
        let parts = |_: &Path| (0..4).for_each(|_| { std::thread::sleep(Duration::from_millis(500)); beat() });
        assert_eq!(asked(&all, &["/reach/slow/a"], how(1500), parts).0[0].1, Ok(()));
    }

    /// A link that leads to another disk is that one's to answer.
    #[test]
    fn a_link_to_another_disk_is_asked_there() {
        let d = std::env::temp_dir().join(format!("pogue-reach-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        [d.join("good"), d.join("dead")].iter().for_each(|d| std::fs::create_dir_all(d).unwrap());
        std::os::unix::fs::symlink(d.join("dead"), d.join("good/link")).unwrap();
        let [good, dead] = ["good", "dead"].map(|n| d.join(n).to_string_lossy().to_string());
        let all = mounted(&["/", &good, &dead]);
        let files = [format!("{good}/a"), format!("{good}/link/b"), format!("{good}/z")];
        let (got, _) = asked(&all, &files.each_ref().map(String::as_str), how(700), move |p| if p.starts_with(&dead) { std::thread::sleep(Duration::from_millis(2000)) });
        assert_eq!(got.iter().map(|g| g.1).collect::<Vec<_>>(), [Ok(()), Err(Not::Silent), Ok(())]);
        assert!(stuck().keys().all(|k| k.0 != d.join("good")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_share_that_is_mounted_when_asked_for_is_left_alone() {
        let mut all = mounted(&["/", "/reach/auto"]);
        all[1].on_demand = true;
        let ask = |all: &[Mount], how| asked(all, &["/reach/auto/a"], how, |_| ()).0[0].1;
        assert_eq!(ask(&all, how(1000)), Err(Not::Asleep));
        assert_eq!(ask(&all, How { wakes: true, ..how(1000) }), Ok(()));
        // (with the share there)
        all.extend(mounted(&["/reach/auto"]));
        assert_eq!(ask(&all, how(1000)), Ok(()));
    }
}
