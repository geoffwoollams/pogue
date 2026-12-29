//! Live tiles: what each UWP app put on its Start tile and badge, shown on its card.
//!
//! wine-pogue saves every tile's state in the package's `Settings\tiles.xml` in the prefix
//! (`AppData/Local/Packages/<family>/Settings/tiles.xml`) on every change: the notifications shown (the queue), the
//! scheduled ones, the periodic URIs, the badge. Pogue reads it again whenever it changes, and while it is open does what
//! Windows does for a tile whose app isn't running: it delivers the scheduled notifications when their time comes, drops
//! expired ones, and (when allowed) fetches the periodic URIs at their interval and once at start, putting what they
//! return on the tile. No background service: nothing happens while Pogue is closed, and push notifications (which come
//! from Microsoft's servers) can't be had.
use crate::apps::App;
use crate::xml::{self, Element};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The most notifications a tile cycles through.
const QUEUE: usize = 5;
/// What a fetch may bring back: tile XML is small, pictures not much bigger.
const MAX_XML: u64 = 256 * 1024;
const MAX_PICTURE: u64 = 8 * 1024 * 1024;

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// One notification as saved: its tag, when it was put on the tile, when it expires, and its tile XML.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub tag: String,
    pub updated: i64,
    pub expires: Option<i64>,
    pub xml: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Periodic {
    pub uris: Vec<String>,
    pub minutes: u32,
    pub start: Option<i64>,
}

/// A tile as wine-pogue saved it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    pub queue: bool,
    pub cleared: i64,
    pub notes: Vec<Note>,
    /// Scheduled notifications: delivered at their time.
    pub scheduled: Vec<(i64, Note)>,
    pub periodic: Option<Periodic>,
    pub badge: Option<(String, i64, Option<i64>)>,
    pub badge_cleared: i64,
    pub badge_periodic: Option<Periodic>,
}

fn time_attr(e: &Element, name: &str) -> Option<i64> {
    e.attr(name).and_then(|v| v.trim().parse().ok())
}

/// The tiles of a package's tiles.xml: the app's ("") and its secondary tiles, by id.
pub fn parse_saved(text: &str) -> Result<HashMap<String, Saved>, String> {
    let root = xml::parse(text)?;
    let mut out = HashMap::new();
    for t in root.named("tile") {
        let mut s = Saved { cleared: time_attr(t, "cleared").unwrap_or(0), badge_cleared: time_attr(t, "badgecleared").unwrap_or(0), ..Default::default() };
        for e in t.elements() {
            let note = || Note {
                tag: e.attr("tag").unwrap_or("").to_string(),
                updated: time_attr(e, "updated").unwrap_or(0),
                expires: time_attr(e, "expires"),
                xml: e.text(),
            };
            match e.name.as_str() {
                "queue" => s.queue = e.attrs.iter().any(|(_, v)| v.trim() == "1"),
                "notification" => s.notes.push(note()),
                "scheduled" => {
                    let n = note();
                    s.scheduled.push((time_attr(e, "deliver").unwrap_or(0), Note { updated: time_attr(e, "deliver").unwrap_or(0), ..n }))
                }
                "periodic" => s.periodic = Some(Periodic {
                    uris: e.named("uri").map(|u| u.text().trim().to_string()).filter(|u| !u.is_empty()).collect(),
                    minutes: e.attr("minutes").and_then(|m| m.parse().ok()).unwrap_or(30),
                    start: time_attr(e, "start"),
                }),
                "badge" => {
                    if let Some(v) = e.attr("value").filter(|v| !v.is_empty()) {
                        s.badge = Some((v.to_string(), time_attr(e, "updated").unwrap_or(0), time_attr(e, "expires")));
                    }
                }
                "badgeperiodic" => {
                    if let Some(u) = e.attr("uri").filter(|u| !u.is_empty()) {
                        s.badge_periodic = Some(Periodic { uris: vec![u.to_string()], minutes: e.attr("minutes").and_then(|m| m.parse().ok()).unwrap_or(30),
                                                           start: time_attr(e, "start") });
                    }
                }
                _ => {}
            }
        }
        out.insert(t.attr("id").unwrap_or("").to_string(), s);
    }
    Ok(out)
}

/// What a periodic URI returned last: its tile (or badge) XML, when, and the X-WNS-Tag and X-WNS-Expires headers.
#[derive(Clone, Debug, Default)]
pub struct Fetched {
    pub at: i64,
    pub xml: String,
    pub tag: String,
    pub expires: Option<i64>,
}

/// What the tile shows now: the notifications in the order they came (the last is the newest) and the badge.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub notes: Vec<Note>,
    pub badge: Option<String>,
}

/// The tile at time `now`: what the app sent, the scheduled notifications that are due, and what the periodic URIs
/// returned, taken in the order they came, as Windows would have put them on the tile (one replacing the other, or with
/// the queue on, up to five, one with the same tag replacing its predecessor); without the expired ones.
pub fn shown(s: &Saved, fetched: &[Option<Fetched>], badge_fetched: Option<&Fetched>, now: i64) -> Shown {
    let mut events: Vec<Note> = s.notes.clone();
    events.extend(s.scheduled.iter().filter(|(t, _)| *t <= now).map(|(t, n)| Note { updated: *t, ..n.clone() }));
    for (i, f) in fetched.iter().enumerate() {
        if let Some(f) = f.as_ref().filter(|f| f.at > s.cleared) {
            // a batch's notifications stay apart in the queue: each its URI's tag unless the server named one
            let tag = if !f.tag.is_empty() { f.tag.clone() } else if fetched.len() > 1 { format!("periodic{i}") } else { String::new() };
            events.push(Note { tag, updated: f.at, expires: f.expires, xml: f.xml.clone() });
        }
    }
    events.sort_by_key(|n| n.updated);
    let mut q: Vec<Note> = Vec::new();
    for n in events {
        if !s.queue {
            q.clear();
        } else {
            if !n.tag.is_empty() {
                q.retain(|o| o.tag != n.tag);
            }
            if q.len() == QUEUE {
                q.remove(0);
            }
        }
        q.push(n);
    }
    q.retain(|n| n.expires.is_none_or(|e| e > now));
    let mut badge = s.badge.clone().filter(|(_, _, e)| e.is_none_or(|e| e > now));
    if let Some(f) = badge_fetched.filter(|f| f.at > s.badge_cleared && badge.as_ref().is_none_or(|(_, u, _)| f.at > *u)) {
        badge = badge_value(&f.xml).filter(|_| f.expires.is_none_or(|e| e > now)).map(|v| (v, f.at, f.expires));
    }
    Shown { notes: q, badge: badge.map(|(v, _, _)| v).filter(|v| v != "none" && v != "0") }
}

/// A badge's value from its XML (`<badge value="7"/>`).
pub fn badge_value(text: &str) -> Option<String> {
    let e = xml::parse(text).ok()?;
    e.name.eq_ignore_ascii_case("badge").then(|| e.attr("value").map(str::to_string)).flatten()
}

/// When the next scheduled notification or expiry changes the tile.
pub fn next_change(s: &Saved, fetched: &[Option<Fetched>], now: i64) -> Option<i64> {
    let sched = s.scheduled.iter().map(|(t, _)| *t);
    let exp = s.notes.iter().filter_map(|n| n.expires).chain(s.scheduled.iter().filter_map(|(_, n)| n.expires))
        .chain(fetched.iter().flatten().filter_map(|f| f.expires)).chain(s.badge.iter().filter_map(|b| b.2));
    sched.chain(exp).filter(|&t| t > now).min()
}

/// An HTTP date (RFC 1123, "Sun, 06 Nov 1994 08:49:37 GMT") as seconds since 1970.
pub fn http_date(s: &str) -> Option<i64> {
    let p: Vec<&str> = s.split(|c: char| c == ' ' || c == ',').filter(|p| !p.is_empty()).collect();
    let (d, m, y, hms) = match p.as_slice() {
        [_, d, m, y, hms, ..] => (*d, *m, *y, *hms),
        _ => return None,
    };
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|n| n.eq_ignore_ascii_case(m))? as i64 + 1;
    let (day, year): (i64, i64) = (d.parse().ok()?, y.parse().ok()?);
    let t: Vec<i64> = hms.split(':').filter_map(|v| v.parse().ok()).collect();
    if t.len() != 3 {
        return None;
    }
    // days since 1970 (the civil-from-days inverse)
    let (y, mo) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * mo + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + t[0] * 3600 + t[1] * 60 + t[2])
}

/// Where an app's package keeps its data in its prefix.
pub fn package_data(a: &App) -> Option<PathBuf> {
    let family = a.family.as_deref().filter(|f| !f.is_empty())?;
    Some(a.prefix.join("drive_c/users").join(crate::uwp::prefix_user()).join("AppData/Local/Packages").join(family))
}

fn tiles_file(a: &App) -> Option<PathBuf> {
    package_data(a).map(|d| d.join("Settings/tiles.xml"))
}

fn cache_dir() -> PathBuf {
    crate::paths::gui_cache().join("tiles")
}

fn hash(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let d = Sha256::digest(s.as_bytes());
    d.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// A file name in `dir`, whatever its case (packages come from Windows, where it doesn't matter).
pub fn find_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let p = dir.join(name);
    if p.exists() {
        return Some(p);
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path())
        .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(name)))
}

/// A package's file by its path in the package, as Windows' resource lookup finds it: the file itself, or the best
/// of its scale and target-size variants (Assets/Logo.png: Assets/Logo.scale-200.png, Assets/scale-200/Logo.png).
pub fn package_file(root: &Path, rel: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = rel.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
    let (name, dirs) = parts.split_last()?;
    let mut dir = root.to_path_buf();
    for d in dirs {
        if *d == ".." {
            return None;
        }
        dir = find_ci(&dir, d)?;
    }
    if let Some(p) = find_ci(&dir, name).filter(|p| p.is_file()) {
        return Some(p);
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let (stem, ext) = (stem.to_ascii_lowercase(), ext.to_ascii_lowercase());
    // scored variants: a larger scale or target size is better; high contrast and light theme ones aren't wanted
    let score = |qualifiers: &str| -> Option<i64> {
        let q = qualifiers.to_ascii_lowercase();
        if q.contains("contrast-") && !q.contains("contrast-standard") || q.contains("theme-light") || q.contains("altform-unplated") && false {
            return None;
        }
        let num = |key: &str| q.split(['_', '.', '-']).collect::<Vec<_>>().windows(2).find(|w| w[0] == key).and_then(|w| w[1].parse::<i64>().ok());
        Some(num("scale").unwrap_or(0).max(num("targetsize").unwrap_or(0)) + if q.contains("theme-dark") { 1 } else { 0 })
    };
    let mut best: Option<(i64, PathBuf)> = None;
    let mut consider = |path: PathBuf, q: &str| {
        if let Some(s) = score(q) {
            if best.as_ref().is_none_or(|(b, _)| s > *b) {
                best = Some((s, path));
            }
        }
    };
    for e in std::fs::read_dir(&dir).ok()?.flatten() {
        let p = e.path();
        let Some(n) = p.file_name().and_then(|n| n.to_str()).map(|n| n.to_ascii_lowercase()) else { continue };
        if p.is_file() {
            if let Some(q) = n.strip_prefix(&format!("{stem}.")).and_then(|r| r.strip_suffix(&format!(".{ext}"))) {
                consider(p.clone(), q);
            }
        } else if p.is_dir() && (n.starts_with("scale-") || n.starts_with("targetsize-") || n.contains("contrast") || n.starts_with("theme-")) {
            if let Some(f) = find_ci(&p, name).filter(|f| f.is_file()) {
                consider(f, &n);
            }
        }
    }
    best.map(|(_, p)| p)
}

/// A picture of a tile's, found: a file to show, a download not done yet, or nothing to show.
pub enum Picture {
    File(PathBuf),
    Pending,
    None,
}

struct Feed {
    /// The tiles.xml's modification time and size when read.
    stamp: Option<(SystemTime, u64)>,
    saved: Saved,
    /// What each periodic URI returned last, and the badge's.
    fetched: Vec<Option<Fetched>>,
    badge_fetched: Option<Fetched>,
    /// When the periodic URIs are next fetched (Instant: not affected by the clock changing).
    next_fetch: Option<Instant>,
    next_badge_fetch: Option<Instant>,
}

enum Done {
    Tile(String, usize, Option<Fetched>),
    Badge(String, Option<Fetched>),
    Picture(String, Option<PathBuf>),
}

/// The live tiles of the library's apps, kept up to date while Pogue runs.
pub struct Tiles {
    feeds: HashMap<String, Feed>,
    last_scan: Option<Instant>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Pictures downloaded (or being, or failed: tried again after a while).
    pictures: HashMap<String, (Option<PathBuf>, Instant)>,
    inflight: std::collections::HashSet<String>,
    downloads: usize,
    /// Parsed tile content, by its XML.
    pub(crate) parsed: HashMap<String, Arc<Option<Content>>>,
    /// The fetches made at start are done: the next ones wait for their interval.
    pub(crate) started: bool,
}

impl Tiles {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx) = channel();
        Tiles { feeds: HashMap::new(), last_scan: None, tx, rx, wake, pictures: HashMap::new(), inflight: Default::default(), downloads: 0, parsed: HashMap::new(), started: false }
    }

    /// Reads the tiles.xml files that changed (every couple of seconds), applies what the fetches brought, and starts the
    /// fetches that are due. `web`: the periodic URIs may be fetched.
    pub fn tick(&mut self, apps: &[App], web: bool) {
        while let Ok(d) = self.rx.try_recv() {
            match d {
                Done::Tile(id, i, f) => {
                    if let Some(feed) = self.feeds.get_mut(&id) {
                        if let (Some(f), Some(slot)) = (f, feed.fetched.get_mut(i)) {
                            *slot = Some(f);
                            save_fetched(&id, feed);
                        }
                    }
                }
                Done::Badge(id, f) => {
                    if let (Some(feed), Some(f)) = (self.feeds.get_mut(&id), f) {
                        feed.badge_fetched = Some(f);
                        save_fetched(&id, feed);
                    }
                }
                Done::Picture(url, p) => {
                    self.downloads = self.downloads.saturating_sub(1);
                    self.inflight.remove(&url);
                    self.pictures.insert(url, (p, Instant::now()));
                }
            }
        }
        if self.last_scan.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.last_scan = Some(Instant::now());
        let mut todo: Vec<(Done, String)> = Vec::new();
        for a in apps.iter().filter(|a| a.is_uwp() && !a.broken()) {
            let id = a.id();
            let Some(file) = tiles_file(a) else { continue };
            let stamp = std::fs::metadata(&file).ok().map(|m| (m.modified().unwrap_or(UNIX_EPOCH), m.len()));
            let feed = self.feeds.entry(id.clone()).or_insert_with(|| {
                // what was fetched before, with the URIs it came from, so the first read keeps it only if the app
                // still asks for the same ones
                let (fetched, badge_fetched, uris, badge_uris) = load_fetched(&id);
                let from = |u: Option<Vec<String>>| u.map(|uris| Periodic { uris, minutes: 0, start: None });
                let saved = Saved { periodic: from(uris), badge_periodic: from(badge_uris), ..Saved::default() };
                Feed { stamp: None, saved, fetched, badge_fetched, next_fetch: None, next_badge_fetch: None }
            });
            if feed.stamp != stamp {
                feed.stamp = stamp;
                let before = (feed.saved.periodic.clone(), feed.saved.badge_periodic.clone());
                feed.saved = stamp.and_then(|_| std::fs::read_to_string(&file).ok())
                    .and_then(|t| parse_saved(&t).ok()).and_then(|mut m| m.remove("")).unwrap_or_default();
                // the URIs changed: what the old ones returned goes, and the new ones are fetched now
                if before.0 != feed.saved.periodic {
                    let n = feed.saved.periodic.as_ref().map_or(0, |p| p.uris.len());
                    if before.0.as_ref().map(|p| &p.uris) != feed.saved.periodic.as_ref().map(|p| &p.uris) {
                        feed.fetched = vec![None; n];
                    }
                    feed.fetched.resize(n, None);
                    feed.next_fetch = None;
                }
                if before.1 != feed.saved.badge_periodic {
                    if before.1.as_ref().map(|p| &p.uris) != feed.saved.badge_periodic.as_ref().map(|p| &p.uris) {
                        feed.badge_fetched = None;
                    }
                    feed.next_badge_fetch = None;
                }
            }
            if !web {
                continue;
            }
            let t = now();
            if let Some(p) = feed.saved.periodic.clone() {
                let due = feed.next_fetch.is_none_or(|n| Instant::now() >= n);
                let started = p.start.is_none_or(|s| s <= t);
                if due && started {
                    // once at start (or as the URIs are set), then at the interval
                    feed.next_fetch = Some(Instant::now() + Duration::from_secs(p.minutes.max(30) as u64 * 60));
                    for (i, u) in p.uris.iter().enumerate() {
                        todo.push((Done::Tile(id.clone(), i, None), u.clone()));
                    }
                } else if !started && feed.next_fetch.is_none() {
                    feed.next_fetch = Some(Instant::now() + Duration::from_secs(p.start.unwrap_or(t).saturating_sub(t) as u64));
                }
            }
            if let Some(p) = feed.saved.badge_periodic.clone() {
                let due = feed.next_badge_fetch.is_none_or(|n| Instant::now() >= n);
                let started = p.start.is_none_or(|s| s <= t);
                if due && started {
                    feed.next_badge_fetch = Some(Instant::now() + Duration::from_secs(p.minutes.max(30) as u64 * 60));
                    if let Some(u) = p.uris.first() {
                        todo.push((Done::Badge(id.clone(), None), u.clone()));
                    }
                } else if !started && feed.next_badge_fetch.is_none() {
                    feed.next_badge_fetch = Some(Instant::now() + Duration::from_secs(p.start.unwrap_or(t).saturating_sub(t) as u64));
                }
            }
        }
        for (what, url) in todo {
            self.fetch(what, url);
        }
        self.started = true;
    }

    fn fetch(&self, what: Done, url: String) {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return;
        }
        let (tx, wake) = (self.tx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let got = fetch_xml(&url);
            let _ = tx.send(match what {
                Done::Tile(id, i, _) => Done::Tile(id, i, got),
                Done::Badge(id, _) => Done::Badge(id, got),
                d => d,
            });
            wake();
        });
    }

    /// What an app's tile shows now; None when it has never been given anything.
    pub fn shown(&self, a: &App) -> Option<Shown> {
        let f = self.feeds.get(&a.id())?;
        let s = shown(&f.saved, &f.fetched, f.badge_fetched.as_ref(), now());
        (!s.notes.is_empty() || s.badge.is_some()).then_some(s)
    }

    /// Seconds until something on a tile changes by itself (a scheduled notification, an expiry).
    pub fn next_change_in(&self) -> Option<i64> {
        let t = now();
        self.feeds.values().filter_map(|f| next_change(&f.saved, &f.fetched, t)).min().map(|n| n - t)
    }

    /// The tile content of a notification's XML, parsed once.
    /// `names`: what the app is called; a face whose text is only that is shown without it (or not at all).
    pub fn content(&mut self, xml: &str, names: &[String]) -> Arc<Option<Content>> {
        let key = format!("{}\u{1}{xml}", names.join("\u{0}"));
        if let Some(c) = self.parsed.get(&key) {
            return c.clone();
        }
        if self.parsed.len() > 400 {
            self.parsed.clear();
        }
        let c = Arc::new(xml::parse(xml).ok().and_then(|e| Content::from_tile(&e)).and_then(|c| c.without_name(names)));
        self.parsed.insert(key, c.clone());
        c
    }

    /// A picture of a tile's by its address: in the package (ms-appx:), the app's data (ms-appdata:), or on the web
    /// (downloaded once, kept in Pogue's cache).
    pub fn picture(&mut self, a: &App, src: &str, web: bool) -> Picture {
        let lower = src.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("ms-appx://") {
            // ms-appx:///path, or ms-appx://<package name>/path
            let path = &src["ms-appx://".len()..][rest.find('/').unwrap_or(0)..];
            return package_file(&a.app_dir, path).map_or(Picture::None, Picture::File);
        }
        if let Some(rest) = lower.strip_prefix("ms-appdata:///") {
            let (kind, path) = rest.split_once('/').unwrap_or((rest, ""));
            let folder = match kind {
                "local" => "LocalState",
                "roaming" => "RoamingState",
                "temp" => "TempState",
                _ => return Picture::None,
            };
            let path = &src[src.len() - path.len()..];
            return package_data(a).and_then(|d| package_file(&d.join(folder), path)).map_or(Picture::None, Picture::File);
        }
        if lower.starts_with("http://") || lower.starts_with("https://") {
            if let Some((p, when)) = self.pictures.get(src).cloned() {
                match p {
                    Some(p) => return Picture::File(p),
                    // failed: tried again after ten minutes
                    None if when.elapsed() < Duration::from_secs(600) => return Picture::None,
                    None => {
                        self.pictures.remove(src);
                    }
                }
            }
            let file = cache_dir().join("pictures").join(hash(src));
            if file.is_file() {
                self.pictures.insert(src.to_string(), (Some(file.clone()), Instant::now()));
                return Picture::File(file);
            }
            if !web {
                return Picture::None;
            }
            if self.inflight.contains(src) || self.downloads >= 4 {
                return Picture::Pending;
            }
            self.downloads += 1;
            self.inflight.insert(src.to_string());
            let (tx, wake, url) = (self.tx.clone(), self.wake.clone(), src.to_string());
            std::thread::spawn(move || {
                let got = fetch_picture(&url, &file);
                let _ = tx.send(Done::Picture(url, got));
                wake();
            });
            return Picture::Pending;
        }
        Picture::None
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).redirects(4).build()
}

pub fn fetch_xml(url: &str) -> Option<Fetched> {
    let r = agent().get(url).call().ok()?;
    let tag = r.header("X-WNS-Tag").unwrap_or("").to_string();
    let expires = r.header("X-WNS-Expires").and_then(http_date);
    let mut xml = String::new();
    r.into_reader().take(MAX_XML).read_to_string(&mut xml).ok()?;
    xml::parse(&xml).ok()?;
    Some(Fetched { at: now(), xml, tag, expires })
}

fn fetch_picture(url: &str, file: &Path) -> Option<PathBuf> {
    let r = agent().get(url).call().ok()?;
    let mut data = Vec::new();
    r.into_reader().take(MAX_PICTURE).read_to_end(&mut data).ok()?;
    image::guess_format(&data).ok()?;
    std::fs::create_dir_all(file.parent()?).ok()?;
    let tmp = file.with_extension("part");
    std::fs::write(&tmp, &data).ok()?;
    std::fs::rename(&tmp, file).ok()?;
    Some(file.to_path_buf())
}

/// What the periodic URIs returned, kept between runs (so a tile shows it before the first fetch).
fn fetched_file(id: &str) -> PathBuf {
    cache_dir().join("feeds").join(format!("{}.json", hash(id)))
}

fn to_json(f: &Fetched) -> serde_json::Value {
    serde_json::json!({ "at": f.at, "xml": f.xml, "tag": f.tag, "expires": f.expires })
}

fn from_json(v: &serde_json::Value) -> Option<Fetched> {
    Some(Fetched { at: v["at"].as_i64()?, xml: v["xml"].as_str()?.to_string(), tag: v["tag"].as_str().unwrap_or("").to_string(), expires: v["expires"].as_i64() })
}

fn save_fetched(id: &str, f: &Feed) {
    let v = serde_json::json!({
        "tile": f.fetched.iter().map(|x| x.as_ref().map(to_json).unwrap_or(serde_json::Value::Null)).collect::<Vec<_>>(),
        "badge": f.badge_fetched.as_ref().map(to_json),
        "uris": f.saved.periodic.as_ref().map(|p| &p.uris),
        "badge_uris": f.saved.badge_periodic.as_ref().map(|p| &p.uris),
    });
    let file = fetched_file(id);
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(file, v.to_string());
}

/// What was fetched for a package before (its tile URIs' results, the badge's) and the URIs it came from; results
/// whose URIs aren't known are dropped.
fn load_fetched(id: &str) -> (Vec<Option<Fetched>>, Option<Fetched>, Option<Vec<String>>, Option<Vec<String>>) {
    let Some(v) = std::fs::read_to_string(fetched_file(id)).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else {
        return (Vec::new(), None, None, None);
    };
    let uris = |k: &str| v[k].as_array().map(|a| a.iter().filter_map(|u| u.as_str().map(str::to_string)).collect::<Vec<_>>());
    let (u, bu) = (uris("uris"), uris("badge_uris"));
    let tiles = match &u {
        Some(_) => v["tile"].as_array().map(|a| a.iter().map(from_json).collect()).unwrap_or_default(),
        None => Vec::new(),
    };
    let badge = bu.as_ref().and_then(|_| from_json(&v["badge"]));
    (tiles, badge, u, bu)
}

// ---- tile content: what a notification's XML says to draw ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stacking {
    Top,
    Center,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Branding {
    None,
    Logo,
    Name,
    NameAndLogo,
}

/// A text style of adaptive tiles: its size at a 150-pixel tile, weight and whether it is subtle (dimmed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub size: f32,
    pub strong: bool,
    pub subtle: bool,
    pub numeral: bool,
}

impl Style {
    pub fn named(name: &str) -> Style {
        let n = name.to_ascii_lowercase();
        let subtle = n.ends_with("subtle");
        let numeral = n.contains("numeral");
        let base = n.trim_end_matches("subtle").trim_end_matches("numeral");
        let (size, strong) = match base {
            "body" => (15.0, false),
            "base" => (15.0, true),
            "subtitle" => (20.0, false),
            "title" => (24.0, false),
            "subheader" => (34.0, false),
            "header" => (46.0, false),
            _ => (12.0, false), // caption, and the default
        };
        Style { size, strong, subtle, numeral }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub text: String,
    pub style: Style,
    pub wrap: bool,
    pub max_lines: Option<usize>,
    pub align: Align,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub src: String,
    pub circle: bool,
    pub align: Align,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Subgroup {
    pub weight: Option<f32>,
    pub stacking: Stacking,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Text(Text),
    Image(Image),
    Group(Vec<Subgroup>),
}

/// One notification, laid out as a 150-pixel (medium) tile shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    pub branding: Branding,
    pub display_name: Option<String>,
    pub background: Option<String>,
    /// How much a background picture is darkened (0 to 1).
    pub overlay: f32,
    /// Peek templates: the picture (or pictures) the tile slides between with its text.
    pub peek: Vec<String>,
    pub stacking: Stacking,
    pub blocks: Vec<Block>,
    /// The text sits on a dark band at the bottom, over the picture (the ImageAndText templates).
    pub band: bool,
    /// The wide ImageCollection templates: one large picture and four small ones.
    pub collection: Vec<String>,
}

/// How a binding is chosen for a square card: the medium tile's first, then the large one (square too, so it scales to
/// the card); wide and small ones (and unknown templates) aren't drawn on it, as Windows shows a notification only on
/// tiles of a size it has content for (Weather's forecast comes for wide tiles only).
fn binding_rank(template: &str) -> u32 {
    let t = template.to_ascii_lowercase();
    if t == "tilemedium" || t.starts_with("tilesquare150x150") || (t.starts_with("tilesquare") && !t.starts_with("tilesquare310") && !t.starts_with("tilesquare71")) {
        0
    } else if t == "tilelarge" || t.starts_with("tilesquare310x310") {
        1
    } else if t == "tilewide" || t.starts_with("tilewide") {
        2
    } else {
        3
    }
}

/// A picture's address made whole: relative ones are in the package (or under the visual's baseUri).
fn whole_src(src: &str, base: &str) -> String {
    let s = src.trim();
    if s.contains("://") {
        return s.to_string();
    }
    let base = if base.is_empty() { "ms-appx:///" } else { base };
    let rel = s.trim_start_matches('/');
    if base.ends_with('/') { format!("{base}{rel}") } else { format!("{base}/{rel}") }
}

fn align_of(e: &Element) -> Align {
    match e.attr("hint-align").unwrap_or("").to_ascii_lowercase().as_str() {
        "center" => Align::Center,
        "right" => Align::Right,
        _ => Align::Left,
    }
}

fn stacking_of(e: &Element) -> Stacking {
    match e.attr("hint-textStacking").unwrap_or("").to_ascii_lowercase().as_str() {
        "center" => Stacking::Center,
        "bottom" => Stacking::Bottom,
        _ => Stacking::Top,
    }
}

fn adaptive_text(e: &Element) -> Text {
    Text {
        text: e.text().trim().to_string(),
        style: Style::named(e.attr("hint-style").unwrap_or("caption")),
        wrap: e.attr("hint-wrap").is_some_and(|v| v.eq_ignore_ascii_case("true")),
        max_lines: e.attr("hint-maxLines").and_then(|v| v.parse().ok()).filter(|&n| n > 0),
        align: align_of(e),
    }
}

fn adaptive_blocks(parent: &Element, base: &str) -> Vec<Block> {
    let mut out = Vec::new();
    for e in parent.elements() {
        match e.name.to_ascii_lowercase().as_str() {
            "text" => out.push(Block::Text(adaptive_text(e))),
            "image" if e.attr("placement").is_none_or(|p| p.eq_ignore_ascii_case("inline")) => {
                if let Some(src) = e.attr("src").filter(|s| !s.trim().is_empty()) {
                    out.push(Block::Image(Image { src: whole_src(src, base), circle: e.attr("hint-crop").is_some_and(|c| c.eq_ignore_ascii_case("circle")), align: align_of(e) }));
                }
            }
            "group" => {
                let subs: Vec<Subgroup> = e.named("subgroup").map(|s| Subgroup {
                    weight: s.attr("hint-weight").and_then(|w| w.parse().ok()).filter(|w: &f32| *w > 0.0),
                    stacking: stacking_of(s),
                    blocks: adaptive_blocks(s, base),
                }).collect();
                if !subs.is_empty() {
                    out.push(Block::Group(subs));
                }
            }
            _ => {}
        }
    }
    out
}

fn text_block(text: &str, style: &str, wrap: bool) -> Block {
    Block::Text(Text { text: text.trim().to_string(), style: Style::named(style), wrap, max_lines: None, align: Align::Left })
}

/// The texts of a legacy template as Windows lays them out: a heading or not, wrapped or one line each.
fn legacy_texts(kind: &str, wide: bool, texts: &[String]) -> Vec<Block> {
    let num: u32 = kind.chars().rev().take_while(|c| c.is_ascii_digit()).collect::<String>().chars().rev().collect::<String>().parse().unwrap_or(1);
    let (heading, wrap) = match (wide, num) {
        (false, 1) => (true, false),
        (false, 2) => (true, true),
        (false, 3) => (false, false),
        (false, _) => (false, true),
        (true, 1) | (true, 7) | (true, 8) | (true, 10) => (true, false),
        (true, 2) | (true, 9) => (true, true),
        (true, 3) => (false, true),
        (true, 4) => (false, true),
        _ => (false, false),
    };
    let mut out = Vec::new();
    for (i, t) in texts.iter().enumerate() {
        if t.trim().is_empty() {
            continue;
        }
        if i == 0 && heading {
            out.push(text_block(t, "subtitle", wrap && texts.len() == 1));
        } else if wide && num == 3 && i == 0 {
            out.push(text_block(t, "subtitle", true));
        } else {
            out.push(text_block(t, "body", wrap));
        }
    }
    out
}

fn legacy(binding: &Element, base: &str) -> Content {
    let template = binding.attr("template").unwrap_or("");
    let lower = template.to_ascii_lowercase();
    let wide = lower.starts_with("tilewide");
    let kind = ["tilesquare150x150", "tilesquare310x310", "tilesquare71x71", "tilewide310x150", "tilesquare", "tilewide"]
        .iter().find_map(|p| lower.strip_prefix(p)).unwrap_or(&lower).to_string();
    // by id, as the templates number them
    let mut texts: Vec<(u32, String)> = binding.named("text").enumerate()
        .map(|(i, t)| (t.attr("id").and_then(|v| v.parse().ok()).unwrap_or(i as u32 + 1), t.text())).collect();
    texts.sort_by_key(|t| t.0);
    let texts: Vec<String> = texts.into_iter().map(|t| t.1).collect();
    let mut images: Vec<(u32, String)> = binding.named("image").enumerate()
        .filter_map(|(i, e)| Some((e.attr("id").and_then(|v| v.parse().ok()).unwrap_or(i as u32 + 1), whole_src(e.attr("src").filter(|s| !s.trim().is_empty())?, base))))
        .collect();
    images.sort_by_key(|t| t.0);
    let images: Vec<String> = images.into_iter().map(|t| t.1).collect();
    let mut c = Content { branding: Branding::Name, display_name: None, background: None, overlay: 0.0, peek: Vec::new(), stacking: Stacking::Top,
                          blocks: Vec::new(), band: false, collection: Vec::new() };
    if kind.starts_with("peekimagecollection") {
        c.peek = images;
        c.blocks = legacy_texts(&kind, wide, &texts);
    } else if kind.starts_with("peekimage") {
        c.peek = images.into_iter().take(1).collect();
        c.blocks = legacy_texts(&kind, wide, &texts);
    } else if kind.starts_with("imagecollection") {
        c.collection = images;
        if !texts.is_empty() {
            c.band = true;
            c.stacking = Stacking::Bottom;
            c.blocks = texts.iter().map(|t| text_block(t, "caption", false)).collect();
        }
    } else if kind.starts_with("blockandtext") {
        let (left, block): (Vec<String>, Vec<String>) = if kind.ends_with("02") {
            (texts.iter().take(1).cloned().collect(), texts.iter().skip(1).cloned().collect())
        } else {
            (texts.iter().take(4).cloned().collect(), texts.iter().skip(4).cloned().collect())
        };
        let mut right = Vec::new();
        if let Some(b) = block.first() {
            right.push(text_block(b, "headerNumeral", false));
        }
        if let Some(b) = block.get(1) {
            right.push(text_block(b, "caption", true));
        }
        c.blocks = vec![Block::Group(vec![
            Subgroup { weight: Some(60.0), stacking: Stacking::Top, blocks: left.iter().map(|t| text_block(t, "caption", kind.ends_with("02"))).collect() },
            Subgroup { weight: Some(40.0), stacking: Stacking::Top, blocks: right },
        ])];
    } else if kind.starts_with("block") {
        if let Some(t) = texts.first() {
            c.blocks.push(text_block(t, "headerNumeral", false));
        }
        for t in texts.iter().skip(1) {
            c.blocks.push(text_block(t, "caption", true));
        }
    } else if kind.starts_with("smallimageandtext") {
        let mut right = legacy_texts(&kind, wide, &texts);
        if right.is_empty() {
            right.push(text_block("", "caption", false));
        }
        let left = images.first().map(|s| vec![Block::Image(Image { src: s.clone(), circle: false, align: Align::Left })]).unwrap_or_default();
        c.blocks = vec![Block::Group(vec![Subgroup { weight: Some(33.0), stacking: Stacking::Top, blocks: left },
                                          Subgroup { weight: Some(67.0), stacking: Stacking::Top, blocks: right }])];
    } else if kind.contains("image") {
        // Image, ImageAndText, and the large templates with a picture
        c.background = images.first().cloned();
        if !texts.is_empty() {
            c.band = true;
            c.stacking = Stacking::Bottom;
            c.blocks = texts.iter().filter(|t| !t.trim().is_empty()).map(|t| text_block(t, "caption", true)).collect();
        }
    } else {
        c.blocks = legacy_texts(&kind, wide, &texts);
    }
    c
}

fn branding_of(v: &str) -> Option<Branding> {
    Some(match v.to_ascii_lowercase().as_str() {
        "none" => Branding::None,
        "logo" => Branding::Logo,
        "name" => Branding::Name,
        "nameandlogo" => Branding::NameAndLogo,
        _ => return None,
    })
}

/// A name for comparing: letters and digits only, lower case.
fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn texts_of<'a>(blocks: &'a [Block], out: &mut Vec<&'a str>) {
    for b in blocks {
        match b {
            Block::Text(t) if !t.text.trim().is_empty() => out.push(&t.text),
            Block::Group(subs) => subs.iter().for_each(|s| texts_of(&s.blocks, out)),
            _ => {}
        }
    }
}

fn drop_texts(blocks: &mut Vec<Block>) {
    blocks.retain(|b| !matches!(b, Block::Text(_)));
    for b in blocks.iter_mut() {
        if let Block::Group(subs) = b {
            subs.iter_mut().for_each(|s| drop_texts(&mut s.blocks));
        }
    }
}

impl Content {
    /// Without its text when that is only the app's name (the tile's own name line says it already); None when nothing
    /// else is left to show.
    pub fn without_name(mut self, names: &[String]) -> Option<Content> {
        let mut texts = Vec::new();
        texts_of(&self.blocks, &mut texts);
        let mine: Vec<String> = names.iter().chain(self.display_name.iter()).map(|n| plain(n)).filter(|n| !n.is_empty()).collect();
        if !texts.is_empty() && texts.iter().all(|t| mine.contains(&plain(t))) {
            drop_texts(&mut self.blocks);
            // a group left with no text may still hold pictures; one that holds nothing goes
            self.blocks.retain(|b| !matches!(b, Block::Group(subs) if subs.iter().all(|s| s.blocks.is_empty())));
            self.band = false;
            self.stacking = Stacking::Top;
        }
        let empty = self.blocks.is_empty() && self.background.is_none() && self.peek.is_empty() && self.collection.is_empty();
        (!empty).then_some(self)
    }

    /// The content of tile XML (`<tile><visual><binding template="...">`) for a square tile; None when it has no binding
    /// one can show.
    pub fn from_tile(tile: &Element) -> Option<Content> {
        let visual = if tile.name.eq_ignore_ascii_case("visual") { tile } else { tile.first("visual")? };
        let binding = visual.named("binding").map(|b| (binding_rank(b.attr("template").unwrap_or("")), b))
            .filter(|(r, _)| *r <= 1).min_by_key(|(r, _)| *r).map(|(_, b)| b)?;
        let template = binding.attr("template").unwrap_or("");
        let base = binding.attr("baseUri").or(visual.attr("baseUri")).unwrap_or("");
        let adaptive = matches!(template.to_ascii_lowercase().as_str(), "tilemedium" | "tilewide" | "tilelarge" | "tilesmall");
        let mut c = if adaptive {
            let pic = |placement: &str| binding.named("image").find(|i| i.attr("placement").is_some_and(|p| p.eq_ignore_ascii_case(placement)))
                .and_then(|i| i.attr("src")).filter(|s| !s.trim().is_empty()).map(|s| whole_src(s, base));
            let background = pic("background");
            Content {
                branding: Branding::Name,
                display_name: None,
                // Windows darkens a background picture by 20% unless told
                overlay: binding.attr("hint-overlay").and_then(|o| o.parse::<f32>().ok()).map(|o| o / 100.0)
                    .unwrap_or(if background.is_some() { 0.2 } else { 0.0 }).clamp(0.0, 1.0),
                background,
                peek: pic("peek").into_iter().collect(),
                stacking: stacking_of(binding),
                blocks: adaptive_blocks(binding, base),
                band: false,
                collection: Vec::new(),
            }
        } else {
            legacy(binding, base)
        };
        if let Some(b) = binding.attr("branding").or(visual.attr("branding")).and_then(branding_of) {
            c.branding = b;
        }
        c.display_name = binding.attr("displayName").or(visual.attr("displayName")).map(str::to_string);
        let empty = c.blocks.is_empty() && c.background.is_none() && c.peek.is_empty() && c.collection.is_empty();
        (!empty).then_some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVED: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<tiles version="1">
  <tile id="" cleared="100">
    <queue square150x150="1" wide310x150="1" square310x310="1"/>
    <notification tag="a" updated="200">&lt;tile&gt;&lt;visual&gt;&lt;binding template="TileMedium"&gt;&lt;text&gt;A&lt;/text&gt;&lt;/binding&gt;&lt;/visual&gt;&lt;/tile&gt;</notification>
    <notification tag="b" updated="300" expires="1000">&lt;tile/&gt;</notification>
    <scheduled id="s" tag="a" deliver="500">&lt;tile&gt;S&lt;/tile&gt;</scheduled>
    <periodic minutes="60"><uri>http://x/tile.xml</uri></periodic>
    <badge value="7" updated="250"/>
    <badgeperiodic minutes="30" uri="http://x/badge.xml"/>
  </tile>
</tiles>"#;

    #[test]
    fn reads_the_saved_file() {
        let m = parse_saved(SAVED).unwrap();
        let s = &m[""];
        assert!(s.queue);
        assert_eq!(s.cleared, 100);
        assert_eq!(s.notes.len(), 2);
        assert_eq!(s.notes[1].expires, Some(1000));
        assert!(s.notes[0].xml.starts_with("<tile><visual>"));
        assert_eq!(s.scheduled[0].0, 500);
        assert_eq!(s.periodic.as_ref().unwrap().uris, vec!["http://x/tile.xml".to_string()]);
        assert_eq!(s.badge.as_ref().unwrap().0, "7");
        assert_eq!(s.badge_periodic.as_ref().unwrap().minutes, 30);
    }

    #[test]
    fn schedule_expiry_and_fetches() {
        let s = parse_saved(SAVED).unwrap().remove("").unwrap();
        // before the scheduled one: a and b
        let tags = |sh: &Shown| sh.notes.iter().map(|n| n.tag.clone()).collect::<Vec<_>>();
        assert_eq!(tags(&shown(&s, &[], None, 400)), vec!["a", "b"]);
        // it comes with tag a: replaces a, and is newest
        assert_eq!(tags(&shown(&s, &[], None, 600)), vec!["b", "a"]);
        assert_eq!(shown(&s, &[], None, 600).notes[1].xml, "<tile>S</tile>");
        // b expires
        assert_eq!(tags(&shown(&s, &[], None, 1200)), vec!["a"]);
        // a fetch after it all joins the queue; one from before the app cleared the tile doesn't
        let f = Fetched { at: 700, xml: "<tile/>".into(), tag: "web".into(), expires: None };
        assert_eq!(tags(&shown(&s, &[Some(f.clone())], None, 800)), vec!["b", "a", "web"]);
        assert_eq!(tags(&shown(&s, &[Some(Fetched { at: 50, ..f })], None, 800)), vec!["b", "a"]);
        // the badge: the newer one wins
        assert_eq!(shown(&s, &[], None, 800).badge.as_deref(), Some("7"));
        let b = Fetched { at: 900, xml: "<badge value=\"alert\"/>".into(), tag: String::new(), expires: None };
        assert_eq!(shown(&s, &[], Some(&b), 950).badge.as_deref(), Some("alert"));
        assert_eq!(next_change(&s, &[], 400), Some(500));
    }

    #[test]
    fn without_the_queue_the_last_one_shows() {
        let mut s = parse_saved(SAVED).unwrap().remove("").unwrap();
        s.queue = false;
        assert_eq!(shown(&s, &[], None, 600).notes.len(), 1);
    }

    #[test]
    fn http_dates() {
        assert_eq!(http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784111777));
        assert_eq!(http_date("nonsense"), None);
    }

    #[test]
    fn adaptive_and_legacy_content() {
        let t = xml::parse(r#"<tile><visual branding="nameAndLogo"><binding template="TileWide"><text>wide</text></binding>
            <binding template="TileMedium" hint-textStacking="center" hint-overlay="40"><image placement="background" src="Assets/a.png"/>
            <image placement="peek" src="ms-appdata:///local/p.png"/><text hint-style="titleSubtle" hint-align="center">21</text>
            <group><subgroup hint-weight="1"><image src="x.png" hint-crop="circle"/></subgroup><subgroup><text hint-wrap="true" hint-maxLines="2">hi</text></subgroup></group>
            </binding></visual></tile>"#).unwrap();
        let c = Content::from_tile(&t).unwrap();
        assert_eq!(c.branding, Branding::NameAndLogo);
        assert_eq!(c.background.as_deref(), Some("ms-appx:///Assets/a.png"));
        assert_eq!(c.peek, vec!["ms-appdata:///local/p.png".to_string()]);
        assert!((c.overlay - 0.4).abs() < 0.01);
        assert_eq!(c.stacking, Stacking::Center);
        let Block::Text(t0) = &c.blocks[0] else { panic!() };
        assert!(t0.style.subtle && t0.style.size == 24.0 && t0.align == Align::Center);
        let Block::Group(g) = &c.blocks[1] else { panic!() };
        let Block::Image(i) = &g[0].blocks[0] else { panic!() };
        assert!(i.circle);
        let Block::Text(t1) = &g[1].blocks[0] else { panic!() };
        assert_eq!((t1.wrap, t1.max_lines), (true, Some(2)));

        let t = xml::parse(r#"<tile><visual version="2"><binding template="TileSquare150x150PeekImageAndText01" fallback="TileSquarePeekImageAndText01">
            <image id="1" src="ms-appx:///p.png"/><text id="2">body</text><text id="1">Head</text></binding></visual></tile>"#).unwrap();
        let c = Content::from_tile(&t).unwrap();
        assert_eq!(c.peek.len(), 1);
        let Block::Text(h) = &c.blocks[0] else { panic!() };
        assert_eq!(h.text, "Head");
        assert_eq!(h.style.size, 20.0);

        let t = xml::parse(r#"<tile><visual><binding template="TileSquareBlock"><text id="1">42</text><text id="2">points</text></binding></visual></tile>"#).unwrap();
        let c = Content::from_tile(&t).unwrap();
        let Block::Text(b) = &c.blocks[0] else { panic!() };
        assert!(b.style.numeral && b.style.size == 46.0);
        assert!(Content::from_tile(&xml::parse("<tile><visual><binding template=\"TileMedium\"/></visual></tile>").unwrap()).is_none());
        // a notification for wide (or small) tiles only isn't drawn on the square card; a large one is
        let only = |t: &str| Content::from_tile(&xml::parse(&format!("<tile><visual><binding template=\"{t}\"><text>Fri Sat Sun</text></binding></visual></tile>")).unwrap());
        assert!(only("TileWide").is_none() && only("TileSmall").is_none() && only("TileWide310x150Text01").is_none());
        assert!(only("TileLarge").is_some() && only("TileMedium").is_some());
    }

    #[test]
    fn a_face_that_is_only_the_name_is_skipped() {
        let names = vec!["Microsoft Jigsaw".to_string()];
        let face = |x: &str| Content::from_tile(&xml::parse(x).unwrap()).and_then(|c| c.without_name(&names));
        // text only: dropped, whatever the case or punctuation
        assert!(face(r#"<tile><visual><binding template="TileMedium"><text>MICROSOFT  jigsaw!</text></binding></visual></tile>"#).is_none());
        // with a picture: the picture stays, the text goes
        let c = face(r#"<tile><visual><binding template="TileSquare150x150ImageAndText01"><image id="1" src="a.png"/><text id="1">Microsoft Jigsaw</text></binding></visual></tile>"#).unwrap();
        assert!(c.background.is_some() && c.blocks.is_empty() && !c.band);
        // other text stays, name included
        let c = face(r#"<tile><visual><binding template="TileMedium"><text>Microsoft Jigsaw</text><text>Daily puzzle</text></binding></visual></tile>"#).unwrap();
        assert_eq!(c.blocks.len(), 2);
    }

    #[test]
    fn package_files_by_scale() {
        let d = std::env::temp_dir().join(format!("pogue-tiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Assets/scale-400")).unwrap();
        for f in ["Assets/Logo.scale-100.png", "Assets/Logo.scale-200.png", "Assets/Logo.scale-200_contrast-high.png", "Assets/scale-400/Wide.png"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        assert_eq!(package_file(&d, "Assets/Logo.png"), Some(d.join("Assets/Logo.scale-200.png")));
        assert_eq!(package_file(&d, "assets\\logo.png"), Some(d.join("Assets/Logo.scale-200.png")));
        assert_eq!(package_file(&d, "Assets/Wide.png"), Some(d.join("Assets/scale-400/Wide.png")));
        assert_eq!(package_file(&d, "Assets/../../etc/passwd"), None);
        assert_eq!(package_file(&d, "Assets/None.png"), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
