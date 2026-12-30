//! A newer release of something that is here already: made from what is kept of the old one by the small files its releases have
//! (delta.rs), where there are any; else all of it, from another Pogue on the network or the internet. Whoever wants a file
//! that Pogue's own repositories publish gets it here, and puts it in place whichever way it came.
//!
//! What a delta makes is what is in the published file, not that file itself: it is kept packed (given.rs), for the next one.
//! Nothing that goes wrong with a delta is the player's business: the log has it, and all of it is downloaded.
use super::{fetch_as, fetch_near, free_space, stopped, Entry, Inside, Near, Turn};
use crate::delta::{self, Address, Contents, Delta, Not, Step};
use crate::given::{self, Kept};
use crate::net::source::{self, taking::{Else, Round}};
use crate::{github, util};
use std::cell::Cell;
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const OWNER: &str = "https://github.com/geoffwoollams/";
const SUMS: &str = "SHA256SUMS";
/// Deltas larger than this come after somebody near who has all of it.
const LARGE: u64 = 50 << 20;
/// What stays free on the disk.
const FREE: u64 = 512 << 20;
/// How long all questions about the deltas of one file may take together, and how long one of them, or another file that is only
/// the shorter way, may be silent.
pub(super) const PATIENCE: Duration = Duration::from_secs(10);
type Stop<'a> = &'a dyn Fn() -> bool;
/// Gets how much came so far, and of how much: that is more once it turns out that all of it has to come.
type Progress<'a> = &'a mut dyn FnMut(u64, u64);

/// Something of an older release that is here.
pub struct Start {
    pub version: String,
    pub file: PathBuf,
    pub is: Is,
}

pub enum Is {
    /// The file as it was published, with this checksum (empty: not known).
    Published(String),
    /// What was in it, packed by Pogue.
    Contents,
    /// Whatever it is: the delta says whether it is the right one.
    Unknown,
}

pub struct Update<'a> {
    /// What it is kept as.
    name: &'a str,
    e: &'a Entry,
    cache: &'a Path,
    given: PathBuf,
    /// About how large all of it is.
    about: u64,
    at: Option<Address>,
    /// The checksum of what is in the file, once its release was asked for it.
    contents: Option<String>,
    way: Option<Way>,
    /// The same file packed, where it is published so too: its address and size.
    packed: Option<(String, u64)>,
    free: fn(&Path) -> Option<u64>,
    /// Whether others on the network are asked.
    near: Near,
    /// What is left of PATIENCE.
    left: Cell<Duration>,
}

struct Way {
    start: Start,
    /// Each with its size. None: the start is what is wanted.
    steps: Vec<(Step, u64)>,
}

impl Way {
    fn size(&self) -> u64 {
        self.steps.iter().map(|s| s.1).sum()
    }
}

/// How the addresses of Pogue's own repositories begin.
fn owners() -> Vec<String> {
    #[allow(unused_mut)]
    let mut all = vec![OWNER.to_string()];
    #[cfg(debug_assertions)]
    all.extend(std::env::var("POGUE_TEST_GITHUB").ok().map(|a| format!("{a}/geoffwoollams/")));
    #[cfg(test)]
    all.extend(tests::SERVED.get().cloned());
    all
}

/// Ask for something, unless `stop` says so first.
fn asked<T: Send + 'static>(stop: Stop, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(f()));
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(t) => return Some(t),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !stop() => {}
            Err(_) => return None,
        }
    }
}

/// Servers that kept a question or a delta waiting for too long: for a while only whole files are got from them.
static SLOW: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
/// How long an answer counts, and that there was none.
const FRESH: Duration = Duration::from_secs(300);

fn server(url: &str) -> &str {
    // (the tests' releases are all at one address: each repository counts as a server)
    if let Some((repository, _)) = url.split_once("/releases/").filter(|_| cfg!(test)) {
        return repository;
    }
    url.splitn(4, '/').nth(2).unwrap_or_default()
}

fn is_slow(url: &str) -> bool {
    SLOW.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(s, t)| s == server(url) && t.elapsed() < FRESH)
}

fn slow(url: &str) {
    eprintln!("pogue: {}: no answer in time", server(url)); // not translated: for the log
    let mut slow = SLOW.lock().unwrap_or_else(|e| e.into_inner());
    slow.retain(|(s, _)| s != server(url));
    slow.push((server(url).into(), Instant::now()));
}

/// Whether a download that failed did so because nothing came any more since then: its server counts as slow.
pub(super) fn was_silent(url: &str, since: Instant) -> bool {
    let silent = since.elapsed() >= PATIENCE;
    if silent {
        slow(url);
    }
    silent
}

/// Ask a server something, for as long as is `left`.
fn asked_within<T: Send + 'static>(left: &Cell<Duration>, stop: Stop, url: &str, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    if left.get().is_zero() || is_slow(url) {
        return None;
    }
    let began = Instant::now();
    let answer = asked(&|| stop() || began.elapsed() >= left.get(), f);
    left.set(left.get().saturating_sub(began.elapsed()));
    if answer.is_none() && left.get().is_zero() {
        slow(url);
    }
    answer
}

/// A release's list of checksums, asked for once in a while: several files may be of one release.
fn sums_of(at: &Address, tag: &str, left: &Cell<Duration>, stop: Stop) -> Option<String> {
    static ASKED: Mutex<Option<HashMap<String, (Instant, Option<String>)>>> = Mutex::new(None);
    let url = at.url(tag, SUMS);
    if let Some((_, text)) = ASKED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|a| a.get(&url)).filter(|a| a.0.elapsed() < FRESH) {
        return text.clone();
    }
    let from = url.clone();
    // (without internet it isn't waited for again with each file)
    let text = asked_within(left, stop, &url, move || github::fetch_text_if_there(&from))?.unwrap_or_else(|e| {
        eprintln!("pogue: {e}");
        None
    }).filter(|t| t.len() < 1 << 20);
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(url, (Instant::now(), text.clone()));
    text
}

/// How large each of these files is, asked for all at once.
fn sizes_of(urls: Vec<String>, left: &Cell<Duration>, stop: Stop) -> Option<Vec<Option<u64>>> {
    let first = urls.first()?.clone();
    asked_within(left, stop, &first, move || {
        let all: Vec<_> = urls.into_iter().map(|u| std::thread::spawn(move || github::size_of(&u))).collect();
        all.into_iter().map(|t| t.join().ok().flatten()).collect()
    })
}

impl<'a> Update<'a> {
    /// See what there is to do for this file. `about`: how large all of it is. `more`: what else its delta may start from.
    pub fn look(stop: Stop, name: &'a str, e: &'a Entry, cache: &'a Path, about: u64, more: Vec<Start>) -> Update<'a> {
        Update::look_in(given::dir(), free_space, stop, name, e, cache, about, more)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn look_in(given: PathBuf, free: fn(&Path) -> Option<u64>, stop: Stop, name: &'a str, e: &'a Entry, cache: &'a Path, about: u64, more: Vec<Start>) -> Update<'a> {
        let at = owners().iter().find_map(|o| e.sources.iter().find_map(|s| Address::of(s, o)));
        let mut u = Update { name, e, cache, given, about, at, contents: None, way: None, packed: None, free, near: Near::First, left: Cell::new(PATIENCE) };
        // (it lies ready, or the owner's desk has it)
        if cache.join(&e.sha256).is_file() || crate::arcade::files::from() {
            return u;
        }
        u.way = u.there().or_else(|| u.way_from(more, stop));
        u
    }

    /// It is kept already, though not as it was published.
    fn there(&self) -> Option<Way> {
        let (k, file) = given::here(&self.given, self.name).filter(|(k, _)| k.sha256 == self.e.sha256 && !k.contents.is_empty() && self.may_be(&k.contents))?;
        Some(Way { start: Start { version: k.version, file, is: Is::Contents }, steps: Vec::new() })
    }

    fn way_from(&mut self, more: Vec<Start>, stop: Stop) -> Option<Way> {
        let at = self.at.clone()?;
        let mut starts: Vec<Start> = given::here(&self.given, self.name).map(|(k, file)| {
            Start { version: k.version, file, is: if k.contents.is_empty() { Is::Published(k.sha256) } else { Is::Contents } }
        }).into_iter().chain(more).collect();
        starts.retain(|s| !s.version.is_empty() && s.file.is_file());
        if starts.is_empty() {
            return None;
        }
        self.know_contents(stop)?;
        let here: Vec<String> = starts.iter().map(|s| s.version.clone()).collect();
        let steps = delta::steps(&at, &here, &mut |tag| sums_of(&at, tag, &self.left, stop))?;
        let i = here.iter().position(|v| steps[0].from == *v || steps[0].from.strip_prefix('v') == Some(v))?;
        let urls = steps.iter().map(|s| at.url(&s.to, &s.file)).chain([at.url(&at.tag, &at.file)]).collect();
        let mut sizes = sizes_of(urls, &self.left, stop)?;
        let all = sizes.pop()?.unwrap_or(self.about);
        let way = Way { start: starts.swap_remove(i), steps: steps.into_iter().zip(sizes).map(|(s, n)| Some((s, n?))).collect::<Option<_>>()? };
        (way.size() <= all / 2).then_some(way)
    }

    /// Whether the file may have contents with this checksum, as far as its list says.
    fn may_be(&self, contents: &str) -> bool {
        match &self.e.inside {
            Inside::Release => true,
            Inside::Listed(c) => c == contents,
            Inside::Unknown => false,
        }
    }

    /// What is in the file, as its release says: only when that says the same of the file itself as is known already, and the
    /// list that has the file's checksum says the same of what is in it.
    pub(crate) fn know_contents(&mut self, stop: Stop) -> Option<String> {
        if self.contents.is_none() {
            let at = self.at.as_ref()?;
            // (what isn't packed is what is in it)
            let plain = at.contents() == at.file;
            if !plain && self.e.inside == Inside::Unknown {
                return None;
            }
            let sums = sums_of(at, &at.tag, &self.left, stop)?;
            if delta::sum_in(&sums, &at.file)? != self.e.sha256 {
                return None;
            }
            if plain {
                self.contents = Some(self.e.sha256.clone());
            } else {
                let c = delta::contents_in(&sums, &self.e.sha256)?;
                if !self.may_be(c) {
                    eprintln!("pogue: {}: its release says that something else is in it than the list does", at.file); // not translated: for the log
                    return None;
                }
                self.contents = Some(c.into());
            }
        }
        self.contents.clone()
    }

    /// It is published packed too, for those who download all of it.
    pub fn or_packed(mut self, url: &str, size: u64) -> Update<'a> {
        self.way = self.way.filter(|w| w.size() <= size);
        self.packed = Some((url.into(), size));
        self
    }

    /// How much there is to download, as far as is known now.
    pub fn size(&self) -> u64 {
        match (&self.way, &self.packed) {
            (Some(w), _) => w.size(),
            (None, Some((_, size))) => *size,
            _ => self.about,
        }
    }

    /// The same only when it can be made from what is here: whoever else gets it does all of the rest.
    pub fn only_from_here(mut self, stop: Stop, say: &dyn Fn(String), progress: Progress) -> Option<Got> {
        let way = self.way.take()?;
        self.from_deltas(way, stop, say, progress).map_err(|e| if let Not::Wrong(e) = e {
            eprintln!("pogue: {}: no delta: {e}", self.name); // not translated: for the log
        }).ok()
    }

    /// Get it.
    pub fn fetch(mut self, stop: Stop, say: &dyn Fn(String), testing: bool, progress: Progress) -> Result<Got, String> {
        let mut asked_near = false;
        if let Some(way) = self.way.take() {
            if way.size() > LARGE {
                asked_near = true;
                if let Some(got) = self.from_near(stop, progress)? {
                    return Ok(got);
                }
            }
            match self.from_deltas(way, stop, say, progress) {
                Ok(got) => return Ok(got),
                Err(Not::Stopped) => return Err(stopped()),
                Err(Not::Wrong(_)) if stop() => return Err(stopped()),
                Err(Not::Wrong(e)) => eprintln!("pogue: {}: no delta: {e}", self.name), // not translated: for the log
            }
        }
        // (somebody may have what is in it, which only its release can vouch for)
        if !asked_near && self.at.is_some() && !crate::arcade::files::from() && !self.cache.join(&self.e.sha256).is_file() && self.near == Near::First && source::may_give() && self.know_contents(stop).is_some() {
            asked_near = true;
            if let Some(got) = self.from_near(stop, progress)? {
                return Ok(got);
            }
        }
        if stop() {
            return Err(stopped());
        }
        let near = if asked_near { Near::Last } else { self.near };
        if let Some((url, size)) = self.packed.take().filter(|_| !crate::arcade::files::from()) {
            if near == Near::First && source::may_give() {
                if let Some(got) = self.from_near(stop, progress)? {
                    return Ok(got);
                }
            }
            match self.from_packed(&url, size, stop, progress) {
                Ok(got) => return Ok(got),
                Err(_) if stop() => return Err(stopped()),
                Err(e) => eprintln!("pogue: {}: {e}", self.name),
            }
        }
        let about = self.about.max(1);
        fetch_as(stop, say, self.e, self.cache, testing, near, None, &mut |n| progress(n, about)).map(Got::published)
    }

    fn from_deltas(&self, way: Way, stop: Stop, say: &dyn Fn(String), progress: Progress) -> Result<Got, Not> {
        let bad = |e: std::io::Error| Not::Wrong(e.to_string());
        std::fs::create_dir_all(self.cache).and_then(|()| std::fs::create_dir_all(&self.given)).map_err(bad)?;
        let Some(_turn) = Turn::wait(self.cache.join(format!(".{}.lock", self.e.sha256)), stop) else { return Err(Not::Stopped) };
        // (another Pogue may just have made it)
        let way = self.there().unwrap_or(way);
        let size = way.size();
        let of = size.max(1);
        // (that it is made takes about as long as downloading so much more)
        let share = size as f64 / (size as f64 + self.about.max(1) as f64 * 0.4);
        let work = Work::new(&self.given);
        if way.steps.is_empty() {
            let sum = given::here(&self.given, self.name).map(|(k, _)| k.contents).unwrap_or_default();
            self.has_room(0, way.start.file.metadata().map_err(bad)?.len().saturating_mul(4))?;
            let is = delta::unpack(&way.start.file, &mut File::create(&work.new).map_err(bad)?, delta::LARGEST, stop, &mut |_| {})?;
            return if is.sha256 == sum { Ok(Got { file: work.keep_new(), how: How::There, used: Vec::new() }) } else { Err(Not::Wrong("what is kept was changed".into())) };
        }
        let (at, contents) = (self.at.as_ref().ok_or_else(|| Not::Wrong("no address".into()))?, self.contents.as_ref().ok_or_else(|| Not::Wrong("no checksum".into()))?);
        let mut done = 0;
        let mut files = Used(Vec::new(), false);
        for (s, n) in &way.steps {
            let e = Entry { name: s.file.clone(), version: s.to.clone(), sha256: s.sha256.clone(), sources: vec![at.url(&s.to, &s.file)], inside: Inside::Unknown };
            let f = fetch_as(stop, say, &e, self.cache, false, Near::Never, Some(*n), &mut |n| progress((((done + n) as f64 * share) as u64).min(of), of))
                .map_err(|e| if stop() { Not::Stopped } else { Not::Wrong(crate::i18n::to_english(&e)) });
            // (stopped, those that are here lie ready for the next time)
            files.1 = f == Err(Not::Stopped);
            if matches!(f, Err(Not::Wrong(_))) {
                let _ = std::fs::remove_file(self.cache.join(format!("{}.part", s.sha256)));
            }
            files.0.push(f?);
            done += n;
        }
        let r = self.make(&way, &files.0, contents, &work, stop, &mut |part| progress(((of as f64 * (share + (1.0 - share) * part)) as u64).min(of), of));
        files.1 = r == Err(Not::Stopped);
        r?;
        files.1 = true;
        let used = std::mem::take(&mut files.0);
        if *contents == self.e.sha256 {
            let to = self.cache.join(contents);
            std::fs::rename(&work.new, &to).or_else(|_| std::fs::copy(&work.new, &to).map(|_| ())).map_err(bad)?;
            used.iter().for_each(|f| drop(std::fs::remove_file(f)));
            return Ok(Got::published(to));
        }
        let packing = Packing::begin(&work.new, &self.given, contents);
        Ok(Got { file: work.keep_new(), how: How::Made { contents: contents.clone(), packing }, used })
    }

    /// The new contents in the folder for work, one delta after the other.
    fn make(&self, way: &Way, files: &[PathBuf], contents: &str, work: &Work, stop: Stop, progress: &mut dyn FnMut(f64)) -> Result<(), Not> {
        let bad = |e: std::io::Error| Not::Wrong(e.to_string());
        let wrong = |what: &str| Err(Not::Wrong(what.into()));
        let deltas = files.iter().map(|f| Delta::open(f)).collect::<Result<Vec<_>, _>>()?;
        if deltas.iter().zip(&way.steps).any(|(d, (s, _))| d.from != s.from || d.to != s.to) || deltas.windows(2).any(|w| w[0].new != w[1].old) {
            return wrong("the deltas don't belong together");
        }
        let (Some(first), Some(last)) = (deltas.first(), deltas.last()) else { return wrong("no deltas") };
        if last.new.sha256 != contents {
            return wrong("it makes something else than the release has");
        }
        // (what is made is unpacked once more, or packed)
        self.has_room(deltas.iter().map(|d| d.old.size + d.new.size).max().unwrap_or(0), last.new.size)?;
        let all = (first.old.size + deltas.iter().map(|d| d.new.size).sum::<u64>()).max(1) as f64;
        let start = self.unpacked(&way.start, &first.old, work, stop, &mut |n| progress(n as f64 / all))?;
        let (mut done, mut old) = (first.old.size, start);
        for (i, d) in deltas.iter().enumerate() {
            if i > 0 {
                std::fs::rename(&work.new, &work.old).map_err(bad)?;
                old = File::open(&work.old).map_err(bad)?;
            }
            d.apply(&old, &mut File::create(&work.new).map_err(bad)?, stop, &mut |n| progress((done + n) as f64 / all))?;
            done += d.new.size;
        }
        Ok(())
    }

    /// The old contents, compared with what they have to be.
    fn unpacked(&self, start: &Start, is: &Contents, work: &Work, stop: Stop, done: &mut dyn FnMut(u64)) -> Result<File, Not> {
        let bad = |e: std::io::Error| Not::Wrong(e.to_string());
        let changed = || Not::Wrong("what is kept of the old one was changed".into());
        let file = File::open(&start.file).map_err(bad)?;
        let packed = self.at.as_ref().is_some_and(|a| a.file.ends_with(".xz"));
        let found = match &start.is {
            Is::Published(sum) if packed => {
                if !sum.is_empty() && delta::look(&file, stop)?.sha256 != *sum {
                    return Err(changed());
                }
                delta::unpack_xz(&start.file, &mut File::create(&work.old).map_err(bad)?, is.size, stop, done)?
            }
            Is::Contents => delta::unpack(&start.file, &mut File::create(&work.old).map_err(bad)?, is.size, stop, done)?,
            _ => {
                let found = delta::look(&file, stop)?;
                return if found == *is { Ok(file) } else { Err(changed()) };
            }
        };
        if found == *is { File::open(&work.old).map_err(bad) } else { Err(changed()) }
    }

    fn has_room(&self, work: u64, new: u64) -> Result<(), Not> {
        let need = work.saturating_add(new).saturating_add(FREE);
        if (self.free)(&self.given).is_some_and(|free| free < need) { Err(Not::Wrong("there isn't room".into())) } else { Ok(()) }
    }

    /// All of it from another Pogue: as it is published, or else what is in it.
    fn from_near(&mut self, stop: Stop, progress: Progress) -> Result<Option<Got>, String> {
        let sha256 = &self.e.sha256;
        let contents = self.contents.clone().filter(|c| c != sha256);
        let mut round = Round::ask(&std::iter::once(sha256.clone()).chain(contents.clone()).collect::<Vec<_>>());
        self.from_these(&mut round, contents, stop, progress)
    }

    pub(crate) fn from_these(&self, round: &mut Round, contents: Option<String>, stop: Stop, progress: Progress) -> Result<Option<Got>, String> {
        let sha256 = &self.e.sha256;
        if round.has(sha256) {
            let of = round.size(sha256).unwrap_or(self.about).max(1);
            match fetch_near(round, sha256, self.cache, Else::Internet, stop, &mut |n| progress(n, of)) {
                Ok(f) => return Ok(Some(Got::published(f))),
                Err(source::Not::Stopped) => return Err(stopped()),
                Err(source::Not::Here) => {}
            }
        }
        let Some(contents) = contents.filter(|c| round.has(c)) else { return Ok(None) };
        // (nobody knows yet how much it is: about as much as is always reckoned with for an .xz)
        if self.has_room(0, self.about.saturating_mul(8)).is_err() || std::fs::create_dir_all(self.cache).and_then(|()| std::fs::create_dir_all(&self.given)).is_err() {
            return Ok(None);
        }
        let Some(_turn) = Turn::wait(self.cache.join(format!(".{contents}.lock")), stop) else { return Err(stopped()) };
        let (work, part) = (Work::new(&self.given), self.cache.join(format!("{contents}.zst.part")));
        let most = self.about.saturating_mul(20).clamp(64 << 20, delta::LARGEST);
        // (however it is packed, it counts by what is in it)
        let is_it = |f: &Path| match File::create(&work.new).map_err(|e| Not::Wrong(e.to_string())).and_then(|mut out| delta::unpack(f, &mut out, most, stop, &mut |_| {})) {
            Ok(c) => Ok(c.sha256 == contents),
            Err(Not::Stopped) => Err(stopped()),
            Err(Not::Wrong(e)) => if (self.free)(&self.given).is_some_and(|f| f < 64 << 20) { Err(e) } else { Ok(false) },
        };
        let of = round.size(&contents).unwrap_or(self.about).max(1);
        match round.get_if(&contents, &part, Else::Internet, stop, &mut |n| progress(n, of), &is_it) {
            Ok(()) => Ok(Some(Got { file: work.keep_new(), how: How::Came { contents, packed: part }, used: Vec::new() })),
            Err(_) if stop() => Err(stopped()),
            Err(_) => Ok(None),
        }
    }

    /// All of it, as the smaller file that has it packed.
    fn from_packed(&self, url: &str, size: u64, stop: Stop, progress: Progress) -> Result<Got, String> {
        let bad = |e: std::io::Error| e.to_string();
        if self.cache.join(&self.e.sha256).is_file() || !delta::has_xz() {
            return Err("the plain file is taken".into());
        }
        if is_slow(url) {
            return Err("its server is slow".into());
        }
        let Some(_turn) = Turn::wait(self.cache.join(format!(".{}.lock", self.e.sha256)), stop) else { return Err(stopped()) };
        std::fs::create_dir_all(self.cache).and_then(|()| std::fs::create_dir_all(&self.given)).map_err(bad)?;
        let work = Work::new(&self.given);
        let (came, last) = (AtomicU64::new(0), Cell::new(Instant::now()));
        let enough = || {
            last.set(Instant::now());
            stop() || came.load(Ordering::Relaxed) > size
        };
        github::download_until(url, &work.old, PATIENCE, &enough, |_, n| {
            came.store(n, Ordering::Relaxed);
            progress(n.min(size), size.max(1));
        }).inspect_err(|_| drop(was_silent(url, last.get())))?;
        if came.load(Ordering::Relaxed) > size {
            return Err("more came than its release says".into());
        }
        let is = delta::unpack_xz(&work.old, &mut File::create(&work.new).map_err(bad)?, self.about, stop, &mut |_| {}).map_err(|e| format!("{e:?}"))?; // not translated: for the log
        if is.sha256 != self.e.sha256 {
            return Err("what is packed is another file".into());
        }
        let to = self.cache.join(&self.e.sha256);
        std::fs::rename(&work.new, &to).or_else(|_| std::fs::copy(&work.new, &to).map(|_| ())).map_err(bad)?;
        Ok(Got::published(to))
    }
}

/// Downloaded deltas: they go, unless they may be used once more.
struct Used(Vec<PathBuf>, bool);

impl Drop for Used {
    fn drop(&mut self) {
        if !self.1 {
            self.0.iter().for_each(|f| drop(std::fs::remove_file(f)));
        }
    }
}

/// Two large files while something is made, beside what is kept: that is never in memory. They go with this.
struct Work {
    old: PathBuf,
    new: PathBuf,
}

const WORK: &str = ".delta.";

/// The work of a Pogue that was ended in the middle of it.
pub fn remove_leftovers(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().to_string();
        if name.strip_prefix(WORK).and_then(|n| n.split('.').next()?.parse().ok()).is_some_and(|pid: i32| pid != std::process::id() as i32 && !util::is_alive(pid)) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

impl Work {
    fn new(dir: &Path) -> Work {
        remove_leftovers(dir);
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let at = |what: &str, n: u64| dir.join(format!("{WORK}{}.{n}.{what}", std::process::id()));
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        Work { old: at("old", n), new: at("new", n) }
    }
    /// The new one stays, for its next owner to remove.
    fn keep_new(mut self) -> PathBuf {
        std::mem::take(&mut self.new)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.old.with_extension("part"));
        for f in [&self.old, &self.new].into_iter().filter(|f| !f.as_os_str().is_empty()) {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// Contents being packed while they are put in place.
struct Packing {
    to: PathBuf,
    leave: Arc<AtomicBool>,
    work: Option<JoinHandle<Result<Contents, Not>>>,
}

impl Packing {
    fn begin(contents: &Path, dir: &Path, sum: &str) -> Option<Packing> {
        // (opened now: it may be moved meanwhile)
        let file = File::open(contents).ok()?;
        let to = dir.join(format!("{WORK}{}.{}.packed", std::process::id(), &sum[..16]));
        let leave = Arc::new(AtomicBool::new(false));
        let (at, stop) = (to.clone(), leave.clone());
        let work = std::thread::spawn(move || delta::pack(&file, &at, &|| stop.load(Ordering::Relaxed)));
        Some(Packing { to, leave, work: Some(work) })
    }
    fn end(&mut self) -> Option<Contents> {
        self.work.take()?.join().ok()?.ok()
    }
}

impl Drop for Packing {
    fn drop(&mut self) {
        self.leave.store(true, Ordering::Relaxed);
        if self.work.is_some() {
            self.end();
        }
        let _ = std::fs::remove_file(&self.to);
    }
}

enum How {
    Published,
    /// By a delta.
    Made { contents: String, packing: Option<Packing> },
    /// From another Pogue, packed.
    Came { contents: String, packed: PathBuf },
    /// It is kept already.
    There,
}

/// What came, or was made: `file` is the published one, or what was in that. Once it is in place, `keep`: else it goes, but for a
/// published file.
pub struct Got {
    /// (Whoever moves it says where to.)
    pub file: PathBuf,
    how: How,
    used: Vec<PathBuf>,
}

impl Got {
    pub fn published(file: PathBuf) -> Got {
        Got { file, how: How::Published, used: Vec::new() }
    }
    /// Whether it is unpacked already, where the published file is an .xz.
    pub fn is_contents(&self) -> bool {
        !matches!(self.how, How::Published)
    }

    /// It was made here, and `keep` packs it.
    pub fn is_to_pack(&self) -> bool {
        matches!(self.how, How::Made { packing: Some(_), .. })
    }

    /// It is in place: kept for others, and for the next delta.
    pub fn keep(self, name: &str, e: &Entry) {
        self.keep_in(&given::dir(), name, e);
    }

    pub(crate) fn keep_in(mut self, dir: &Path, name: &str, e: &Entry) {
        let kept = |contents: &str| Kept { version: e.version.clone(), sha256: e.sha256.clone(), contents: contents.into() };
        match std::mem::replace(&mut self.how, How::There) {
            How::Published => {
                given::keep_file(dir, name, &e.version, &e.sha256, &self.file);
                self.file = PathBuf::new();
            }
            How::Made { contents, packing } => if let Some(mut p) = packing {
                match p.end() {
                    Some(c) if c.sha256 == contents => given::keep_contents(dir, name, &kept(&contents), &p.to),
                    _ => eprintln!("pogue: {name}: it couldn't be kept"), // not translated: for the log
                }
            },
            How::Came { contents, packed } => given::keep_contents(dir, name, &kept(&contents), &packed),
            How::There => {}
        }
        self.used.drain(..).for_each(|f| drop(std::fs::remove_file(f)));
    }
}

impl Drop for Got {
    fn drop(&mut self) {
        if self.is_contents() && !self.file.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::delta::tests::{bytes, delta, sum, Dir};
    use std::cell::Cell;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::OnceLock;

    /// Where made-up releases are, as an owner's address.
    pub static SERVED: OnceLock<String> = OnceLock::new();
    static FILES: Mutex<Vec<(String, Vec<u8>)>> = Mutex::new(Vec::new());
    static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// A file is there from now on; what it was asked for is in ASKED, as "GET repository/TAG/FILE".
    pub fn serve(repository: &str, tag: &str, file: &str, data: &[u8]) -> String {
        let owner = SERVED.get_or_init(|| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}/me/", l.local_addr().unwrap());
            std::thread::spawn(move || for s in l.incoming().flatten() {
                std::thread::spawn(move || answer(s));
            });
            base
        });
        let mut files = FILES.lock().unwrap();
        let at = format!("{repository}/{tag}/{file}");
        files.retain(|f| f.0 != at);
        files.push((at, data.to_vec()));
        format!("{owner}{repository}/releases/download/{tag}/{file}")
    }

    fn answer(mut s: std::net::TcpStream) {
        let (mut r, mut head) = (BufReader::new(s.try_clone().unwrap()), String::new());
        while r.read_line(&mut head).is_ok_and(|n| n > 2) {}
        let mut words = head.split_whitespace();
        let (how, at) = (words.next().unwrap_or_default(), words.next().unwrap_or_default().trim_start_matches("/me/").replace("releases/download/", ""));
        ASKED.lock().unwrap().push(format!("{how} {at}"));
        let from: usize = head.lines().find_map(|l| l.strip_prefix("Range: bytes=")?.trim_end_matches('-').parse().ok()).unwrap_or(0);
        let Some(body) = FILES.lock().unwrap().iter().find(|f| f.0 == at).map(|f| f.1.clone()) else {
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        };
        let body = &body[from.min(body.len())..];
        // (one that says less than it sends)
        let says = if at.ends_with(".delta") && at.starts_with("liar") && how == "HEAD" { 100 } else { body.len() };
        let _ = write!(s, "HTTP/1.1 {}\r\nContent-Length: {says}\r\nConnection: close\r\n\r\n", if from > 0 { "206 Partial Content" } else { "200 OK" });
        if how == "HEAD" {
            return;
        }
        // (one that goes silent in the middle, and one that takes its time)
        let half = body.len() / 2;
        if at.starts_with("silent") && (at.ends_with(".delta") || at.ends_with("packed.xz")) {
            let _ = s.write_all(&body[..half]);
            std::thread::sleep(Duration::from_secs(40));
        } else if at.starts_with("steady") && at.ends_with(".delta") {
            for piece in body.chunks(body.len().div_ceil(5)) {
                let _ = s.write_all(piece);
                std::thread::sleep(Duration::from_secs(3));
            }
        } else {
            let _ = s.write_all(body);
        }
    }

    pub fn xz(data: &[u8]) -> Vec<u8> {
        let mut c = std::process::Command::new("xz").args(["-1", "-c"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let (mut to, data) = (c.stdin.take().unwrap(), data.to_vec());
        let feed = std::thread::spawn(move || to.write_all(&data));
        let mut out = Vec::new();
        c.stdout.take().unwrap().read_to_end(&mut out).unwrap();
        feed.join().unwrap().unwrap();
        assert!(c.wait().unwrap().success());
        out
    }

    /// Releases of one file, each like the one before: its contents and the published file of each.
    pub struct Releases {
        pub repository: String,
        pub file: String,
        pub contents: Vec<Vec<u8>>,
        pub files: Vec<Vec<u8>>,
    }

    impl Releases {
        pub fn new(repository: &str, file: &str, n: usize) -> Releases {
            let mut contents = vec![bytes(repository.len() as u32 + 7, 400_000)];
            for i in 1..n {
                let mut c = contents[i - 1].clone();
                c.splice(380_000..380_020, bytes(i as u32 + 90, 3000));
                contents.push(c);
            }
            let files: Vec<Vec<u8>> = contents.iter().map(|c| if file.ends_with(".xz") { xz(c) } else { c.clone() }).collect();
            let r = Releases { repository: repository.into(), file: file.into(), contents, files };
            for i in 0..n {
                r.serve(i, &mut |_, _| {});
            }
            r
        }
        pub fn tag(&self, i: usize) -> String {
            format!("{}{}", self.repository, i + 1)
        }
        fn packed(&self) -> bool {
            self.file.ends_with(".xz")
        }
        fn stem(&self) -> &str {
            self.file.trim_end_matches(".xz").trim_end_matches(".tar")
        }
        /// One release, its delta and its list changed by `spoil` before they are there.
        fn serve(&self, i: usize, spoil: &mut dyn FnMut(&mut Vec<u8>, &mut String)) {
            let mut sums = format!("{}  {}\n", sum(&self.files[i]), self.file);
            if self.packed() {
                sums += &format!("#contents {} {}\n", sum(&self.files[i]), sum(&self.contents[i]));
            }
            if i > 0 {
                let name = format!("{}.from-{}.delta", self.stem(), self.tag(i - 1));
                let mut d = delta((&self.tag(i - 1), &self.tag(i)), &self.contents[i - 1], &self.contents[i]);
                let mut none = String::new();
                spoil(&mut d, &mut none);
                serve(&self.repository, &self.tag(i), &name, &d);
                sums += &format!("{}  {name}\n", sum(&d));
            }
            spoil(&mut Vec::new(), &mut sums);
            serve(&self.repository, &self.tag(i), SUMS, sums.as_bytes());
            serve(&self.repository, &self.tag(i), &self.file, &self.files[i]);
        }
        pub fn entry(&self, i: usize) -> Entry {
            let at = serve(&self.repository, &self.tag(i), &self.file, &self.files[i]);
            Entry { name: "runtime".into(), version: self.tag(i), sha256: sum(&self.files[i]), sources: vec![at], inside: Inside::Listed(sum(&self.contents[i])) }
        }
        /// Kept as it is after a full download.
        pub fn keep(&self, d: &Dir, i: usize) {
            let _ = std::fs::remove_dir_all(d.0.join("given"));
            let e = self.entry(i);
            Got::published(d.file("came", &self.files[i])).keep_in(&d.0.join("given"), "x", &e);
        }
        fn asked(&self) -> Vec<String> {
            let begins = format!(" {}/", self.repository);
            ASKED.lock().unwrap().iter().filter(|a| a.contains(&begins)).map(|a| a.replace(&begins, " ")).collect()
        }
        fn got(&self, what: &str) -> usize {
            self.asked().iter().filter(|a| **a == format!("GET {what}")).count()
        }
    }

    fn plenty(_: &Path) -> Option<u64> {
        Some(100 << 30)
    }

    fn update<'a>(d: &'a Dir, e: &'a Entry, cache: &'a Path, about: usize) -> Update<'a> {
        let mut u = Update::look_in(d.0.join("given"), plenty, &|| false, "x", e, cache, about as u64, Vec::new());
        u.near = Near::Never;
        u
    }

    fn fetched(u: Update) -> Result<Got, String> {
        let mut last = (0, 0);
        u.fetch(&|| false, &|_| {}, false, &mut |n, of| {
            assert!(n <= of && (of != last.1 || n >= last.0), "{n} of {of} after {last:?}");
            last = (n, of);
        })
    }

    /// Nothing is left of the work, in either folder.
    fn is_clean(d: &Dir) -> bool {
        let names = |f: &str| std::fs::read_dir(d.0.join(f)).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().to_string()).collect::<Vec<_>>();
        let left: Vec<String> = names("given").into_iter().filter(|n| n.starts_with('.')).chain(names("cache")).collect();
        if !left.is_empty() {
            println!("left: {left:?}");
        }
        left.is_empty()
    }

    #[test]
    fn each_kind_of_file_by_one_delta_or_several() {
        for (name, file) in [("tars", "tars-x86_64.tar.xz"), ("images", "system.img.xz"), ("plain", "plain-x86_64")] {
            let (d, r) = (Dir::new(name), Releases::new(name, file, 5));
            let cache = d.0.join("cache");
            r.keep(&d, 0);
            // from the published file, from what the delta made, and over two releases
            for to in [1, 2, 4] {
                let e = r.entry(to);
                let u = update(&d, &e, &cache, r.files[to].len());
                assert!(u.size() < r.files[to].len() as u64 / 5, "{} of {}", u.size(), r.files[to].len());
                let got = fetched(u).unwrap();
                assert!(std::fs::read(&got.file).unwrap() == r.contents[to] && got.is_contents() == r.packed());
                got.keep_in(&d.0.join("given"), "x", &e);
                let (k, at) = given::here(&d.0.join("given"), "x").unwrap();
                assert_eq!((k.version, k.sha256, k.contents), (r.tag(to), e.sha256.clone(), if r.packed() { sum(&r.contents[to]) } else { String::new() }));
                assert_eq!(r.got(&format!("{}/{file}", r.tag(to))), 0, "{:?}", r.asked());
                assert!(is_clean(&d) && std::fs::read_dir(d.0.join("given")).unwrap().count() == 2);
                assert_eq!(at.file_name().unwrap().to_string_lossy().ends_with(".zst"), r.packed());
            }
            // what is kept already, wanted once more: nothing is asked for
            let (e, before) = (r.entry(4), r.asked().len());
            if r.packed() {
                let u = update(&d, &e, &cache, r.files[4].len());
                assert_eq!(u.size(), 0);
                let got = fetched(u).unwrap();
                assert!(std::fs::read(&got.file).unwrap() == r.contents[4]);
                got.keep_in(&d.0.join("given"), "x", &e);
                assert!(r.asked().len() == before && is_clean(&d) && given::here(&d.0.join("given"), "x").is_some());
            }
        }
    }

    /// All of it comes, as if there were no deltas, and nothing is left of what was tried.
    fn comes_whole(d: &Dir, r: &Releases, to: usize, why: &str) {
        let (e, cache) = (r.entry(to), d.0.join("cache"));
        let _ = std::fs::remove_dir_all(&cache);
        let got = fetched(update(d, &e, &cache, r.files[to].len())).unwrap();
        assert!(!got.is_contents() && got.file == cache.join(&e.sha256) && std::fs::read(&got.file).unwrap() == r.files[to], "{why}");
        got.keep_in(&d.0.join("given"), "x", &e);
        assert!(is_clean(d) && given::here(&d.0.join("given"), "x").unwrap().0.contents.is_empty(), "{why}");
    }

    #[test]
    fn a_release_without_deltas_comes_whole() {
        // none has a list, as all of them were
        let (d, r) = (Dir::new("older"), Releases::new("older", "older.tar.xz", 3));
        FILES.lock().unwrap().retain(|f| !(f.0.starts_with("older/") && (f.0.ends_with(SUMS) || f.0.ends_with(".delta"))));
        r.keep(&d, 1);
        comes_whole(&d, &r, 2, "no list");
        assert!(!r.asked().iter().any(|a| a.ends_with(".delta")));
        // nothing is kept: nothing but the file is asked for
        let _ = std::fs::remove_dir_all(d.0.join("given"));
        let before = r.asked().len();
        comes_whole(&d, &r, 2, "nothing kept");
        assert_eq!(r.asked()[before..], ["GET older3/older.tar.xz"]);
        // a release in the middle has none
        let (d, r) = (Dir::new("gap"), Releases::new("gap", "gap.tar.xz", 4));
        serve("gap", "gap3", SUMS, format!("{}  gap.tar.xz\n", sum(&r.files[2])).as_bytes());
        r.keep(&d, 0);
        comes_whole(&d, &r, 3, "a gap");
        // what is somebody else's isn't looked at
        assert!(owners().iter().all(|o| Address::of("https://github.com/other/x/releases/download/x1/x.tar.xz", o).is_none()));
    }

    #[test]
    fn a_bad_delta_is_as_none() {
        type Spoil = fn(&mut Vec<u8>, &mut String);
        let flip: Spoil = |d, _| if let Some(b) = d.last_mut() { *b ^= 1 };
        let cut: Spoil = |d, _| d.truncate(d.len() / 2);
        let rubbish: Spoil = |d, _| if !d.is_empty() { *d = bytes(5, 3000) };
        let another: Spoil = |d, _| if !d.is_empty() { *d = delta(("damaged1", "damaged2"), &bytes(1, 9000), &bytes(2, 9000)) };
        let tags: Spoil = |d, _| if !d.is_empty() { *d = String::from_utf8_lossy(&d[..40]).replacen("x1\n", "x0\n", 1).into_bytes().into_iter().chain(d[40..].iter().copied()).collect() };
        let list: Spoil = |_, s| *s = s.replace("  damaged-x86_64.tar.xz", "0 damaged-x86_64.tar.xz");
        let other_sum: Spoil = |_, s| *s = s.lines().map(|l| if l.ends_with(".delta") { format!("{}{}\n", "0".repeat(64), &l[64..]) } else { format!("{l}\n") }).collect();
        let other_contents: Spoil = |_, s| *s = s.lines().map(|l| if l.starts_with('#') { format!("{}{}\n", &l[..l.len() - 64], "0".repeat(64)) } else { format!("{l}\n") }).collect();
        let no_contents: Spoil = |_, s| *s = s.lines().filter(|l| !l.starts_with('#')).map(|l| format!("{l}\n")).collect();
        let two_contents: Spoil = |_, s| if let Some(l) = s.lines().find(|l| l.starts_with('#')).map(String::from) { *s += &format!("{}{}\n", &l[..l.len() - 64], "0".repeat(64)) };
        let large: Spoil = |d, _| if !d.is_empty() { d.resize(390_000, 0) };
        for (i, (why, spoil)) in [("a byte", flip), ("cut", cut), ("rubbish", rubbish), ("another", another), ("other tags", tags), ("the list", list), ("its checksum", other_sum),
                                  ("other contents", other_contents), ("no contents", no_contents), ("two contents", two_contents), ("too large to be of use", large)].into_iter().enumerate() {
            // (what a release's list says is remembered: each has a repository of its own)
            let mut r = Releases::new("damaged", "damaged-x86_64.tar.xz", 2);
            r.repository = format!("damaged{}x", (b'a' + i as u8) as char);
            let real = r.repository.clone();
            let mut spoil_it = |d: &mut Vec<u8>, s: &mut String| spoil(d, s);
            r.serve(1, &mut spoil_it);
            let d = Dir::new(&real);
            r.keep(&d, 0);
            comes_whole(&d, &r, 1, why);
        }
        // more comes than was said
        let (d, r) = (Dir::new("liar"), Releases::new("liar", "liar.tar.xz", 2));
        r.keep(&d, 0);
        comes_whole(&d, &r, 1, "more than it said");
        assert_eq!(r.got("liar2/liar.from-liar1.delta"), 1);
    }

    /// Somebody who can change a release, but not the list, puts something else into its delta: nobody gets that.
    #[test]
    fn the_list_vouches_for_what_is_in_a_file() {
        let (d, r) = (Dir::new("vouch"), Releases::new("vouch", "vouch.tar.xz", 2));
        let (mut evil, cache) = (r.contents[1].clone(), d.0.join("cache"));
        evil.splice(390_000..390_010, bytes(77, 500));
        let small = delta(("vouch1", "vouch2"), &r.contents[0], &evil);
        serve("vouch", "vouch2", "vouch.from-vouch1.delta", &small);
        serve("vouch", "vouch2", SUMS, format!("{0}  vouch.tar.xz\n#contents {0} {1}\n{2}  vouch.from-vouch1.delta\n", sum(&r.files[1]), sum(&evil), sum(&small)).as_bytes());
        let about = 2 * r.files[1].len();
        let mut e = r.entry(1);
        for (says, takes) in [(Inside::Listed(sum(&r.contents[1])), false), (Inside::Unknown, false), (Inside::Listed("0".repeat(64)), false), (Inside::Release, true)] {
            r.keep(&d, 0);
            e.inside = says;
            let mut u = update(&d, &e, &cache, about);
            assert_eq!(u.know_contents(&|| false), takes.then(|| sum(&evil)), "{:?}", e.inside);
            let got = fetched(u).unwrap();
            assert!(std::fs::read(&got.file).unwrap() == if takes { evil.clone() } else { r.files[1].clone() }, "{:?}", e.inside);
            got.keep_in(&d.0.join("given"), "x", &e);
        }
        // what is kept as made counts only where the list says the same
        assert!(update(&d, &e, &cache, about).way.is_some_and(|w| w.steps.is_empty()));
        for says in [Inside::Unknown, Inside::Listed(sum(&r.contents[1]))] {
            e.inside = says;
            assert!(update(&d, &e, &cache, about).way.is_none());
        }
    }

    /// What is only the shorter way is given up once nothing came for a while, and not tried again there; what keeps coming isn't.
    #[test]
    fn silent_in_the_middle() {
        let go = |name: &str, kept: bool, packed: bool| {
            let (d, r) = (Dir::new(name), Releases::new(name, &format!("{name}-x86_64"), 2));
            let (e, cache, begun) = (r.entry(1), d.0.join("cache"), Instant::now());
            if kept {
                r.keep(&d, 0);
            }
            let mut u = update(&d, &e, &cache, r.files[1].len());
            assert_eq!(u.way.is_some(), kept, "{name}");
            if packed {
                let xz = xz(&r.files[1]);
                u = u.or_packed(&serve(name, &r.tag(1), "packed.xz", &xz), xz.len() as u64);
            }
            let got = fetched(u).unwrap();
            assert!(std::fs::read(&got.file).unwrap() == r.files[1], "{name}");
            got.keep_in(&d.0.join("given"), "x", &e);
            assert!(is_clean(&d), "{name}");
            let got: Vec<String> = r.asked().into_iter().filter(|a| a.starts_with("GET") && !a.ends_with(SUMS)).map(|a| a.rsplit('.').next().unwrap().to_string()).collect();
            // (from the same start again: what a slow server may have is as if it weren't there)
            if kept {
                r.keep(&d, 0);
            }
            let u = update(&d, &e, &cache, r.files[1].len());
            (begun.elapsed().as_secs(), got, u.way.is_some())
        };
        std::thread::scope(|s| {
            let [delta, both, packed, steady] = [("silenta", true, false), ("silentb", true, true), ("silentc", false, true), ("steady", true, false)].map(|(n, k, p)| s.spawn(move || go(n, k, p)));
            let (took, got, way) = delta.join().unwrap();
            assert!((10..20).contains(&took) && got.len() == 2 && got[0] == "delta" && !way, "{took} {got:?}");
            // (the packed one isn't even tried)
            let (took, got, _) = both.join().unwrap();
            assert!((10..20).contains(&took) && got.len() == 2 && got[0] == "delta" && got[1] != "xz", "{took} {got:?}");
            let (took, got, _) = packed.join().unwrap();
            assert!((10..20).contains(&took) && got.len() == 2 && got[0] == "xz", "{took} {got:?}");
            let (took, got, way) = steady.join().unwrap();
            assert!(took >= 12 && got == ["delta"] && way, "{took} {got:?}");
        });
    }

    #[test]
    fn a_slow_server_is_asked_once() {
        let (left, begun) = (Cell::new(Duration::from_millis(600)), Instant::now());
        let quick = |left: &Cell<Duration>, server: &str| asked_within(left, &|| false, server, || 5);
        // (what it takes counts for all of them together)
        assert!(asked_within(&left, &|| false, "http://slow/a", || std::thread::sleep(Duration::from_millis(200))).is_some() && left.get() <= Duration::from_millis(400));
        assert!(asked_within(&left, &|| false, "http://slow/b", || std::thread::sleep(Duration::from_secs(20))).is_none() && left.get().is_zero());
        assert!(begun.elapsed() < Duration::from_secs(10));
        let fresh = Cell::new(PATIENCE);
        assert_eq!((quick(&left, "http://other/a"), quick(&fresh, "http://slow/c"), quick(&fresh, "http://other/a")), (None, None, Some(5)));
        // one that the player stopped isn't slow
        assert!(asked_within(&fresh, &|| true, "http://stopped/a", || std::thread::sleep(Duration::from_secs(20))).is_none());
        assert_eq!(quick(&fresh, "http://stopped/b"), Some(5));
    }

    #[test]
    fn what_is_kept_is_gone_or_another() {
        let (d, r) = (Dir::new("kept"), Releases::new("kept", "kept.tar.xz", 3));
        let given = d.0.join("given");
        r.keep(&d, 0);
        std::fs::remove_file(given::here(&given, "x").unwrap().1).unwrap();
        comes_whole(&d, &r, 1, "gone");
        r.keep(&d, 0);
        std::fs::write(given::here(&given, "x").unwrap().1, xz(b"something else")).unwrap();
        comes_whole(&d, &r, 1, "another");
        // the same with what a delta made
        for text in [&b"rubbish"[..], &[]] {
            r.keep(&d, 0);
            let (e, cache) = (r.entry(1), d.0.join("cache"));
            fetched(update(&d, &e, &cache, r.files[1].len())).unwrap().keep_in(&given, "x", &e);
            let at = given::here(&given, "x").unwrap().1;
            assert!(at.to_string_lossy().ends_with(".zst"));
            std::fs::write(&at, text).unwrap();
            comes_whole(&d, &r, 2, "changed");
        }
    }

    #[test]
    fn without_room_it_isn_t_tried() {
        let (d, r) = (Dir::new("room"), Releases::new("room", "room.tar.xz", 2));
        r.keep(&d, 0);
        let (e, cache) = (r.entry(1), d.0.join("cache"));
        let mut u = update(&d, &e, &cache, r.files[1].len());
        u.free = |_| Some(FREE + 1_000_000);
        let got = fetched(u).unwrap();
        assert!(!got.is_contents() && std::fs::read(&got.file).unwrap() == r.files[1]);
        drop(got);
        assert!(std::fs::read_dir(d.0.join("given")).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().starts_with('.')));
    }

    /// Stopped at any point, what was there is there still, and the next time it goes on.
    #[test]
    fn stopped_at_any_point() {
        let (d, r) = (Dir::new("stopped"), Releases::new("stopped", "stopped.tar.xz", 3));
        r.keep(&d, 0);
        let (e, cache, given) = (r.entry(2), d.0.join("cache"), d.0.join("given"));
        let before = given::here(&given, "x").unwrap();
        let mut stopped_at = 0;
        for n in 0.. {
            let left = Cell::new(n);
            let stop = || left.replace((left.get() - 1).max(-1)) <= 0;
            let u = update(&d, &e, &cache, r.files[2].len());
            assert!(u.size() < 100_000);
            match u.fetch(&stop, &|_| {}, false, &mut |_, _| {}) {
                Ok(got) => {
                    assert!(std::fs::read(&got.file).unwrap() == r.contents[2]);
                    // (not put in place after all)
                    drop(got);
                    break;
                }
                Err(why) => assert_eq!(why, stopped()),
            }
            stopped_at += 1;
            assert!(given::here(&given, "x").unwrap() == before && before.1.is_file());
            assert!(std::fs::read_dir(&given).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().starts_with('.')), "{n}");
        }
        assert!(stopped_at > 8, "{stopped_at}");
        assert_eq!((r.got("stopped3/stopped.tar.xz"), given::here(&given, "x").unwrap() == before), (0, true));
        assert!(std::fs::read_dir(&given).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().starts_with('.')));
        // while it is looked up, too
        let long = Instant::now();
        assert!(asked(&|| true, || std::thread::sleep(Duration::from_secs(5))).is_none() && long.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn two_at_once() {
        let (d, r) = (Dir::new("two"), Releases::new("two", "two.tar.xz", 3));
        r.keep(&d, 0);
        let (e, cache) = (r.entry(2), d.0.join("cache"));
        std::thread::scope(|s| for _ in 0..4 {
            s.spawn(|| {
                let got = fetched(update(&d, &e, &cache, r.files[2].len())).unwrap();
                assert!(std::fs::read(&got.file).unwrap() == if got.is_contents() { r.contents[2].clone() } else { r.files[2].clone() });
                got.keep_in(&d.0.join("given"), "x", &e);
            });
        });
        let (k, _) = given::here(&d.0.join("given"), "x").unwrap();
        assert!(k.version == "two3" && is_clean(&d));
    }

    /// A program that is published packed too, with a delta that starts from the program itself.
    #[test]
    fn a_program_and_its_packed_file() {
        let (d, r) = (Dir::new("program"), Releases::new("program", "program-x86_64", 3));
        let (e, cache) = (r.entry(1), d.0.join("cache"));
        let packed = serve("program", "program2", "program-x86_64.xz", &xz(&r.contents[1]));
        let look = |start: Option<PathBuf>| {
            let more = start.into_iter().map(|file| Start { version: "program1".into(), file, is: Is::Unknown }).collect();
            let mut u = Update::look_in(d.0.join("given"), plenty, &|| false, "x", &e, &cache, r.files[1].len() as u64, more);
            u.near = Near::Never;
            u
        };
        let came = |u: Update| {
            let got = fetched(u).unwrap();
            assert!(got.file == cache.join(&e.sha256) && !got.is_contents() && std::fs::read(&got.file).unwrap() == r.contents[1]);
            std::fs::remove_file(&got.file).unwrap();
            assert!(is_clean(&d));
            // (nor is there a folder for it the next time)
            std::fs::remove_dir_all(&cache).unwrap();
        };
        let whole = || r.got("program2/program-x86_64");
        let own = d.file("own", &r.contents[0]);
        came(look(Some(own.clone())).or_packed(&packed, 300_000));
        assert_eq!((whole(), r.got("program2/program-x86_64.xz")), (0, 0));
        // one that somebody built: the packed file, and where that isn't right the plain one
        std::fs::write(&own, bytes(1, 1000)).unwrap();
        came(look(Some(own.clone())).or_packed(&packed, 500_000));
        assert_eq!((whole(), r.got("program2/program-x86_64.xz")), (0, 1));
        came(look(None).or_packed(&packed, 500_000));
        came(look(None).or_packed(&packed, 1000));
        assert_eq!(whole(), 1);
        for bad in [xz(b"another program"), b"rubbish".to_vec(), xz(&vec![0; 5_000_000])] {
            serve("program", "program2", "program-x86_64.xz", &bad);
            let before = whole();
            came(look(None).or_packed(&packed, 500_000));
            assert_eq!(whole(), before + 1);
        }
    }
}
