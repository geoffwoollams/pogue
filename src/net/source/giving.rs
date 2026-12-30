//! Handing files on. What is handed on is written down beforehand in a table, by checksum: a stranger's question never makes
//! this computer read, pack or compare anything, and never names a path. A few get something at once, each only while it takes
//! what it is sent, and while somebody plays here it goes slowly.
use super::super::proto::{self, Msg};
use super::super::signed;
use super::super::wire::{Channel, Frame};
use super::held;
use crate::consoles::Console;
use crate::downloads;
use crate::{given, github, knownapps, paths, play, runners};
use pogue_arcade_protocol::message::GiveKind;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek};
use std::net::IpAddr;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Who is answered at once, in all and from one address, and how many of them are sent a file at once.
const MOST_ASKING: usize = 12;
const MOST_FROM_ONE: usize = 4;
const MOST_SENDING: usize = 4;
const MOST_SENDING_ONE: usize = 2;
/// How many files are asked for at once, and how many questions there are on one connection.
pub const MOST_SUMS: usize = 500;
const MOST_QUESTIONS: usize = 20_000;
/// How long the next question is waited for, a connection lasts, and a file that nobody takes is held out.
const IDLE: Duration = Duration::from_secs(20);
const LONGEST: Duration = Duration::from_secs(2 * 3600);
/// One that only asks, and takes no file for so long, is done.
const NO_USE: Duration = Duration::from_secs(60);
const STUCK: Duration = if cfg!(test) { Duration::from_secs(1) } else { Duration::from_secs(20) };
/// One that takes less than this a second, over so long, isn't sent more.
const LEAST: u64 = 32 << 10;
/// The same while others can't be served for it.
const LEAST_FULL: u64 = 256 << 10;
const OVER: Duration = if cfg!(test) { Duration::from_secs(1) } else { Duration::from_secs(30) };
/// While somebody plays here: this much a second to all of them together.
const GENTLE: u64 = 3 << 20;
const PIECE: usize = 60 << 10;

/// A file as it was when it was written down.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    path: PathBuf,
    size: u64,
    ino: u64,
    /// (a file system may give a new file the number of the one that was deleted just before)
    changed: Option<SystemTime>,
}

impl Item {
    fn of(path: &Path) -> Option<Item> {
        let m = std::fs::symlink_metadata(path).ok().filter(|m| m.is_file() && m.len() > 0)?;
        Some(Item { path: path.into(), size: m.len(), ino: m.ino(), changed: m.modified().ok() })
    }
    /// Opened, if it is still that file: never through a link, and nothing that blocks.
    fn open(&self) -> Option<std::fs::File> {
        let f = std::fs::File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&self.path).ok()?;
        let m = f.metadata().ok().filter(|m| m.is_file())?;
        (m.len() == self.size && m.ino() == self.ino && m.modified().ok() == self.changed).then_some(f)
    }
}

static TABLE: Mutex<Option<Arc<HashMap<String, Item>>>> = Mutex::new(None);

/// The table made now, and again whenever something here may have changed.
pub(super) fn keep_ready(stop: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new().name("pogue-gives".into()).spawn(move || {
        let mut last = None;
        while !stop.load(Ordering::SeqCst) {
            let now = marks();
            // (the first time also while somebody plays: it is small work)
            if last.as_ref() != Some(&now) && (last.is_none() || play::all_alive().is_empty()) {
                let t = table();
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                *held(&TABLE) = Some(Arc::new(t));
                last = Some(now);
            }
            for _ in 0..40 {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    });
}

/// When the lists and folders that say what is here last changed.
fn marks() -> Vec<Option<SystemTime>> {
    let mut at = vec![given::dir().join("kept.json"), given::dir(), knownapps::file(), paths::uwp_data().join("frameworks"), crate::ui::cjk_download(),
                      runners::dir().join("installed.json")];
    at.extend(knownapps::picture_at("x").parent().map(Path::to_path_buf));
    at.extend(LISTS.iter().copied().chain(Console::ALL.into_iter().map(|c| c.list_file())).filter_map(crate::arcade::files::list_at));
    at.extend(Console::ALL.into_iter().map(|c| c.dir().join("installed.json")));
    at.iter().map(|p| p.metadata().and_then(|m| m.modified()).ok()).collect()
}

const LISTS: [&str; 3] = ["downloads.txt", runners::LIST_FILE, crate::android::LIST_FILE];

/// What the lists here name, whoever they are for: a file is handed on because its makers publish it, not because it is here.
fn listed() -> HashSet<String> {
    let mut all: HashSet<String> = HashSet::from([crate::ui::CJK_SHA256.to_string()]);
    for at in LISTS.iter().copied().chain(Console::ALL.into_iter().map(|c| c.list_file())).filter_map(crate::arcade::files::list_at) {
        all.extend(std::fs::read_to_string(at).unwrap_or_default().lines().filter_map(|l| github::parse_sha256(l.split_whitespace().nth(2)?)));
    }
    all.extend(runners::list_here().into_iter().map(|e| e.sha256));
    all.extend(knownapps::pictures());
    all.extend(super::super::parts::published_runtimes());
    if let Some(l) = signed::here() {
        all.extend(l.files.iter().map(|f| f.sha256.clone()));
    }
    all
}

/// Whose files are never handed on, whatever they are called: the player's own, and what was packed here.
fn is_private(name: &str) -> bool {
    name.starts_with("own/") || name.starts_with(given::PACKED) || name.starts_with("live/") || name.starts_with("list/") || name == "knownapps"
}

fn table() -> HashMap<String, Item> {
    let listed = listed();
    let kept = given::all();
    let mut out = HashMap::new();
    let mut add = |sum: &str, at: &Path| {
        if let Some(i) = Item::of(at).filter(|_| github::parse_sha256(sum).as_deref() == Some(sum)) {
            out.entry(sum.to_string()).or_insert(i);
        }
    };
    // (a release's checksum is published beside it, in no list)
    for (_, k) in kept.iter().filter(|(n, k)| !is_private(n) && (listed.contains(&k.sha256) || matches!(n.as_str(), "pogue" | "wine-pogue"))) {
        add(&k.sha256, &given::dir().join(&k.sha256));
    }
    // (made from the one before by a delta: what is in a published file, by the checksum of that, which its release has too)
    for (_, k, at) in given::contents(&given::dir()).iter().filter(|(n, k, _)| !is_private(n) && (listed.contains(&k.sha256) || n == "wine-pogue")) {
        add(&k.contents, at);
    }
    // (what the player brought themselves may be just the file its makers publish)
    for f in std::fs::read_dir(given::dir()).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().to_string();
        if listed.contains(&name) {
            add(&name, &f.path());
        }
    }
    // (the pictures here tell which games are, unless all of them are here)
    let pictures = knownapps::pictures().iter().all(|s| knownapps::picture_at(s).is_file());
    for g in crate::arcade::gives::things(&|| false) {
        if let Some(at) = g.path.filter(|_| (pictures || !g.give.name.starts_with("art/")) && g.give.kind == GiveKind::File && !is_private(&g.give.name) && listed.contains(&g.give.sha256)) {
            add(&g.give.sha256, &at);
        }
    }
    out
}

/// This Pogue's own file, once it is known to be the released one.
pub(super) fn keep_pogue(sha256: &str) {
    let version = crate::selfinstall::VERSION;
    if given::all().get("pogue").is_some_and(|k| k.version == version) {
        return;
    }
    if let Some(exe) = crate::selfinstall::exe_path().filter(|e| github::sha256_file(e).is_ok_and(|s| s == sha256)) {
        given::keep_copy("pogue", version, &exe);
    }
}

// --------------------------------------------------------------------------------------------------------- one who asks

static ASKING: Mutex<BTreeMap<IpAddr, usize>> = Mutex::new(BTreeMap::new());
static SENDING: Mutex<Vec<IpAddr>> = Mutex::new(Vec::new());

struct Asker(IpAddr);

impl Asker {
    fn new(ip: IpAddr) -> Option<Asker> {
        let mut a = held(&ASKING);
        if a.values().sum::<usize>() >= MOST_ASKING || a.get(&ip).is_some_and(|n| *n >= MOST_FROM_ONE) {
            return None;
        }
        *a.entry(ip).or_default() += 1;
        Some(Asker(ip))
    }
}

impl Drop for Asker {
    fn drop(&mut self) {
        let mut a = held(&ASKING);
        if let Some(n) = a.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                a.remove(&self.0);
            }
        }
    }
}

struct Sending(IpAddr);

impl Sending {
    fn new(ip: IpAddr) -> Option<Sending> {
        let mut all = held(&SENDING);
        (all.len() < MOST_SENDING && all.iter().filter(|a| **a == ip).count() < MOST_SENDING_ONE).then(|| {
            all.push(ip);
            Sending(ip)
        })
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        let mut all = held(&SENDING);
        if let Some(i) = all.iter().position(|a| *a == self.0) {
            all.remove(i);
        }
    }
}

/// Whether files are handed on, looked at now and then.
fn is_on() -> bool {
    static LAST: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut l = held(&LAST);
    match *l {
        Some((t, is)) if t.elapsed() < Duration::from_secs(1) => is,
        _ => {
            let is = super::gives();
            *l = Some((Instant::now(), is));
            is
        }
    }
}

/// Whether somebody plays here, looked at now and then.
fn playing() -> bool {
    static LAST: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut l = held(&LAST);
    match *l {
        Some((t, is)) if t.elapsed() < Duration::from_secs(3) => is,
        _ => {
            let is = !play::all_alive().is_empty();
            *l = Some((Instant::now(), is));
            is
        }
    }
}

/// All of them share what may go while somebody plays. How long to wait before so many bytes more go.
fn pace(bytes: u64) -> Duration {
    static NEXT: Mutex<Option<Instant>> = Mutex::new(None);
    let mut next = held(&NEXT);
    if !playing() {
        *next = None;
        return Duration::ZERO;
    }
    let now = Instant::now();
    let at = next.filter(|n| *n > now).unwrap_or(now);
    *next = Some(at + Duration::from_secs_f64(bytes as f64 / GENTLE as f64));
    at - now
}

/// Whether this is one of the questions that are answered here.
pub fn is_about(m: &Msg) -> bool {
    matches!(m, Msg::Has { .. } | Msg::Hand { .. } | Msg::Signed { .. })
}

/// Answer one who asks for files, until they are through.
pub fn answer(mut ch: Channel, first: Msg) -> Result<(), String> {
    let ip = ch.peer_addr().ok_or("no address")?.ip();
    let _asker = Asker::new(ip).ok_or("too many ask at once")?;
    ch.set_timeout(STUCK);
    let begun = Instant::now();
    let mut took = Instant::now();
    let mut next = Some(first);
    for _ in 0..MOST_QUESTIONS {
        let m = match next.take() {
            Some(m) => m,
            None => {
                // (what comes next may take longer than taking what is sent)
                ch.set_timeout(IDLE);
                ch.all_within(Some(IDLE));
                let came = ch.recv(proto::SMALL_LIMIT);
                ch.set_timeout(STUCK);
                match came {
                    Ok(Frame::Json(b)) => serde_json::from_slice(&b).map_err(|_| "a message that can't be read")?,
                    Ok(Frame::Data { .. }) => return Err("data where a question was expected".into()),
                    // (they have what they came for)
                    Err(_) => return Ok(()),
                }
            }
        };
        if begun.elapsed() > LONGEST || took.elapsed() > NO_USE || !is_on() {
            return Ok(());
        }
        let table = held(&TABLE).clone().unwrap_or_default();
        match m {
            Msg::Has { sums } => {
                if sums.len() > MOST_SUMS {
                    return Err("too many at once".into());
                }
                let of = |(i, s): (usize, &String)| table.get(s).map(|t| (i as u32, t.size));
                ch.send_json(&Msg::Held { held: sums.iter().enumerate().filter_map(of).collect() })?;
            }
            Msg::Hand { sha256, from } => {
                let item = table.get(&sha256).filter(|i| from <= i.size);
                let sending = item.and_then(|_| Sending::new(ip));
                let file = item.filter(|_| sending.is_some()).and_then(|i| {
                    let mut f = i.open()?;
                    f.seek(std::io::SeekFrom::Start(from)).ok()?;
                    Some((f, i.size))
                });
                match file {
                    Some((f, size)) => send(&mut ch, f, from, size, begun)?,
                    None => ch.send_json(&Msg::Lacks { later: item.is_some() && sending.is_none() })?,
                }
                took = Instant::now();
            }
            Msg::Signed { after } => {
                let newer = signed::here().is_some_and(|l| l.number > after);
                let sending = newer.then(|| Sending::new(ip)).flatten();
                match sending.as_ref().and_then(|_| signed::text()) {
                    Some(t) => send(&mut ch, std::io::Cursor::new(&t), 0, t.len() as u64, begun)?,
                    None => ch.send_json(&Msg::Lacks { later: newer && sending.is_none() })?,
                }
            }
            // (of a later Pogue: it asks something else then)
            Msg::Unknown => ch.send_json(&Msg::Lacks { later: false })?,
            _ => return Err("something else than a question".into()),
        }
    }
    Ok(())
}

fn send(ch: &mut Channel, mut from: impl Read, at: u64, size: u64, begun: Instant) -> Result<(), String> {
    ch.send_json(&Msg::Comes { size })?;
    let mut left = size - at;
    let mut buf = vec![0u8; PIECE];
    // (what they take in a while, without the time this side held back)
    let (mut since, mut bytes, mut waited) = (Instant::now(), 0u64, Duration::ZERO);
    while left > 0 {
        // (switched off meanwhile: it ends at once)
        if !is_on() {
            return Err("not handing anything on".into());
        }
        let want = left.min(PIECE as u64) as usize;
        from.read_exact(&mut buf[..want]).map_err(|_| "the file changed meanwhile")?;
        let wait = pace(want as u64);
        if !wait.is_zero() {
            // (never so long that they take it for the end)
            std::thread::sleep(wait.min(Duration::from_secs(5)));
            waited += wait;
        }
        ch.send_data(&buf[..want], false)?;
        left -= want as u64;
        bytes += want as u64;
        let took = since.elapsed().saturating_sub(waited);
        if took > OVER {
            let least = if held(&SENDING).len() >= MOST_SENDING && !playing() { LEAST_FULL } else { LEAST };
            if bytes < least * took.as_secs() || begun.elapsed() > LONGEST {
                return Err("it takes too little".into());
            }
            (since, bytes, waited) = (Instant::now(), 0, Duration::ZERO);
        }
    }
    Ok(())
}

/// Bytes free where files are kept, for the ones that are fetched for others.
pub(super) fn room() -> u64 {
    downloads::free_space(&given::dir()).unwrap_or(0)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Something more for a test to hand on.
    pub fn have(sum: &str, file: &Path) {
        let mut t = held(&TABLE);
        let mut all = t.as_deref().cloned().unwrap_or_default();
        all.insert(sum.into(), Item::of(file).unwrap());
        *t = Some(Arc::new(all));
    }

    #[test]
    fn the_players_own_is_private() {
        for n in ["own/ps2/bios.bin", "own/ps3", "packed/wine-pogue", "live/ps3-settings", "list/downloads.txt", "knownapps"] {
            assert!(is_private(n), "{n}");
        }
        assert!(!is_private("ps3/firmware") && !is_private("wine-pogue") && !is_private("framework/x/x64"));
    }

    #[test]
    fn only_the_file_that_was_written_down_is_opened() {
        let d = std::env::temp_dir().join(format!("pogue-giving-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (f, secret) = (d.join("file"), d.join("secret"));
        std::fs::write(&f, "12345").unwrap();
        std::fs::write(&secret, "54321").unwrap();
        let i = Item::of(&f).unwrap();
        assert!(i.open().is_some());
        // a link in its place, another file, one that grew, and a pipe
        std::fs::remove_file(&f).unwrap();
        std::os::unix::fs::symlink(&secret, &f).unwrap();
        assert!(i.open().is_none() && Item::of(&f).is_none());
        std::fs::remove_file(&f).unwrap();
        std::fs::rename(&secret, &f).unwrap();
        assert!(i.open().is_none());
        let i = Item::of(&f).unwrap();
        std::fs::write(&f, "123456").unwrap();
        assert!(i.open().is_none());
        std::fs::remove_file(&f).unwrap();
        let c = std::ffi::CString::new(f.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(i.open().is_none() && Item::of(&f).is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_few_at_once() {
        let _one = super::super::tests::one();
        let ip = |n: u8| IpAddr::from([192, 0, 2, n]);
        let one: Vec<_> = (0..MOST_FROM_ONE + 3).filter_map(|_| Asker::new(ip(1))).collect();
        assert_eq!(one.len(), MOST_FROM_ONE);
        // one computer doesn't keep the others out
        let others: Vec<_> = (2..100).filter_map(|n| Asker::new(ip(n))).collect();
        assert_eq!(others.len(), MOST_ASKING - MOST_FROM_ONE);
        drop((one, others));
        assert!(held(&ASKING).is_empty() && Asker::new(ip(1)).is_some());
        assert_eq!((0..10).filter_map(|n| Sending::new(ip(n))).collect::<Vec<_>>().len(), MOST_SENDING);
        assert!(held(&SENDING).is_empty());
    }
}
