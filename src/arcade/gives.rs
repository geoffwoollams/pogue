//! What this Pogue has that others need, for the owner's desk to fetch: the games, what they run on as its makers published it,
//! and the owner's own files for consoles. Only what the desk asks for is given, and only from Pogue's own folders.
//!
//! What was unpacked and not kept as it came is named, but can't be given: nobody could compare it with anything.
use super::files::{helper, list_at, store};
use super::updates::Between;
use crate::consoles::{detect, read_json, write_json, Console, RUNTIME};
use crate::downloads::Installed;
use crate::jobs::{self, Ctx, Event};
use crate::runtime::{Runtime, RunnerKind};
use crate::settings::Settings;
use crate::{android, bundle, given, knownapps, paths, play, ps2, ps3, runners, selfinstall, setup};
use pogue_arcade_protocol::message::{Give, GiveKind, Why};
use pogue_arcade_protocol::pull::{Given, Gives, Giving};
use pogue_arcade_protocol::update::sha256_unless;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

struct Station {
    between: Arc<Between>,
}

pub fn options(between: Arc<Between>) -> Giving {
    Giving { dir: super::dir().join("gives"), with: Arc::new(Station { between }) }
}

impl Gives for Station {
    fn list(&self, stop: &dyn Fn() -> bool) -> Option<Vec<Given>> {
        all(stop)
    }
    /// The owner is there, or a game runs: one that changes would be packed half old and half new.
    fn busy(&self) -> bool {
        self.between.busy.load(Ordering::SeqCst) || jobs::QUEUE_BUSY.load(Ordering::SeqCst) || !play::all_alive().is_empty()
    }
    fn make(&self, name: &str, to: &Path, progress: &dyn Fn(u8), stop: &dyn Fn() -> bool) -> Result<(), Why> {
        make(name, to, progress, stop)
    }
}

/// The checksums of files that no list names, so that each is read once: by path, with its size and time.
#[derive(Serialize, Deserialize, Default, PartialEq, Clone)]
#[serde(default)]
struct Sum {
    size: u64,
    at: u128,
    sha256: String,
}

struct Found<'a> {
    out: Vec<Given>,
    stop: &'a dyn Fn() -> bool,
    sums: BTreeMap<PathBuf, Sum>,
}

impl Found<'_> {
    fn add(&mut self, kind: GiveKind, name: &str, version: &str, sha256: &str, path: Option<PathBuf>) -> &mut Give {
        let size = path.as_ref().and_then(|p| p.metadata().ok()).map_or(0, |m| m.len());
        let path = path.filter(|_| size > 0);
        let give = Give { kind, name: name.into(), version: version.into(), size, sha256: if path.is_some() { sha256.into() } else { String::new() }, ..Give::default() };
        self.out.push(Given { give, path });
        &mut self.out.last_mut().expect("just added").give
    }

    fn sum(&mut self, f: &Path) -> Option<String> {
        let m = f.metadata().ok().filter(|m| m.is_file())?;
        let at = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
        if let Some(s) = self.sums.get(f).filter(|s| s.size == m.len() && s.at == at) {
            return Some(s.sha256.clone());
        }
        let sha256 = sha256_unless(f, self.stop).ok()?.0;
        self.sums.insert(f.into(), Sum { size: m.len(), at, sha256: sha256.clone() });
        Some(sha256)
    }

    /// One that has no checksum here yet; nothing when it isn't there.
    fn read(&mut self, kind: GiveKind, name: &str, version: &str, f: PathBuf) -> Option<&mut Give> {
        let sum = self.sum(&f)?;
        Some(self.add(kind, name, version, &sum, Some(f)))
    }
}

/// Where a published file is, as it came. (The desk compares it.)
fn kept(sha256: &str, cache: &Path) -> Option<PathBuf> {
    [given::dir(), cache.into()].into_iter().map(|d| d.join(sha256)).find(|f| f.is_file())
}

/// None: `stop` said so. What was read by then is remembered.
pub fn all(stop: &dyn Fn() -> bool) -> Option<Vec<Given>> {
    let mut f = Found { out: things(stop), stop, sums: BTreeMap::new() };
    games(&mut f);
    (!stop()).then_some(f.out)
}

/// All of it but the games: for other computers of the same home too (net/parts.rs).
pub(crate) fn things(stop: &dyn Fn() -> bool) -> Vec<Given> {
    let file = super::dir().join("gives.json");
    let mut f = Found { out: Vec::new(), stop, sums: read_json(&file) };
    let before = f.sums.clone();
    f.sums.retain(|p, _| p.is_file());
    let kept_by_name = given::all();
    if let Some(exe) = selfinstall::exe_path() {
        f.read(GiveKind::File, "pogue", selfinstall::VERSION, exe);
    }
    // the lists first: the rest is compared with them
    for name in std::iter::once("downloads.txt").chain([runners::LIST_FILE, android::LIST_FILE]).chain(Console::ALL.into_iter().map(|c| c.list_file())) {
        if let Some(at) = list_at(name) {
            f.read(GiveKind::File, &format!("list/{name}"), "", at);
        }
    }
    f.read(GiveKind::File, "knownapps", "", knownapps::file());
    for sum in knownapps::pictures() {
        let at = knownapps::picture_at(&sum);
        if at.is_file() {
            f.add(GiveKind::File, &format!("art/{sum}"), "", &sum, Some(at));
        }
    }
    let font = crate::ui::cjk_download();
    if font.is_file() {
        f.add(GiveKind::File, "font/cjk", "1", crate::ui::CJK_SHA256, Some(font));
    }
    wine(&mut f, &kept_by_name);
    for (p, i) in runners::Family::ALL.into_iter().flat_map(runners::parts_here) {
        f.add(GiveKind::File, &format!("{}{}", runners::PLACE, p.name), &i.version, &i.sha256, kept(&i.sha256, &runners::cache()));
    }
    for (e, at) in android::parts_here() {
        f.add(GiveKind::File, &format!("{}{}", android::PLACE, e.name), &e.version, &e.sha256, at);
    }
    for c in Console::ALL.into_iter().take_while(|_| !stop()) {
        console(&mut f, c, &kept_by_name);
    }
    if f.sums != before {
        if let Err(e) = write_json(&file, &f.sums) {
            eprintln!("pogue: arcade mode: {e}");
        }
    }
    f.out
}

fn wine(f: &mut Found, kept_by_name: &BTreeMap<String, given::Kept>) {
    let of = |name: &str, version: &str| kept_by_name.get(name).filter(|k| k.version == version).map(|k| (k.sha256.clone(), given::dir().join(&k.sha256)));
    let rt = Runtime::runner(RunnerKind::Main);
    let Some(tag) = rt.installed().then(|| rt.installed_tag()).flatten() else { return };
    let mut one = |name: &str, version: String, other: Option<(String, PathBuf)>| {
        let (sum, at) = of(name, &version).or(other).filter(|k| k.1.is_file()).unzip();
        f.add(GiveKind::File, name, &version, &sum.unwrap_or_default(), at);
    };
    one("wine-pogue", tag, None);
    // (the runner has one of its own)
    if let Some(v) = setup::later_electron() {
        one("electron", v, None);
    }
    if let Some(v) = setup::dosbox_version() {
        // (where win16rt keeps it)
        let at = paths::cache_home().join("wine/win16").join(format!("wine-pogue-{v}.tar.xz"));
        let listed = std::fs::read_to_string(list_at("downloads.txt").unwrap_or_default()).ok()
            .and_then(|t| crate::downloads::parse(&t, "999", false).into_iter().find(|e| e.name == "dosbox-x" && e.version == v));
        one("dosbox-x", v, listed.map(|e| (e.sha256, at)));
    }
    let lines = |args: &[&OsStr]| -> Vec<Vec<String>> {
        let out = helper(args).filter(|o| o.status.success());
        out.map(|o| String::from_utf8_lossy(&o.stdout).lines().map(|l| l.split('\t').map(String::from).collect()).collect()).unwrap_or_default()
    };
    let store = store();
    let here: Vec<String> = lines(&["--table".as_ref(), store.as_os_str()]).into_iter().filter(|l| l.len() == 4 && l[3] == "1").map(|mut l| l.swap_remove(0)).collect();
    let mut args: Vec<&OsStr> = vec!["--files".as_ref(), store.as_os_str()];
    args.extend(here.iter().map(OsStr::new));
    for l in lines(&args).into_iter().filter(|l| l.len() == 4) {
        f.add(GiveKind::File, &l[0], &l[1], &l[2], Some(PathBuf::from(&l[3])).filter(|_| !l[3].is_empty()));
    }
}

fn console(f: &mut Found, c: Console, kept_by_name: &BTreeMap<String, given::Kept>) {
    let have = Installed::load(c.dir());
    for (name, i) in have.parts.iter().filter(|(n, _)| c.has_program() || *n != RUNTIME) {
        f.add(GiveKind::File, &c.named(name), &i.version, &i.sha256, kept(&i.sha256, &c.cache()));
    }
    // (what lies ready for the first game)
    for e in c.list_here().iter().filter(|e| have.parts.get(&e.name).is_none_or(|i| i.sha256 != e.sha256)) {
        if let Some(at) = kept(&e.sha256, &c.cache()) {
            f.add(GiveKind::File, &c.named(&e.name), &e.version, &e.sha256, Some(at));
        }
    }
    let key = c.source().key();
    let plain = |s: &str| s.trim_start_matches('.').chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect::<String>();
    if c == Console::Ps2 {
        for b in ps2::all_bios() {
            let file = ps2::bios_file(&b);
            if let Some(g) = f.read(GiveKind::Own, &format!("{key}/{}", plain(&b.file)), "", file) {
                g.title = b.name;
            }
        }
        // (those that wait for the first game)
        let brought = std::fs::read_dir(ps2::brought()).into_iter().flatten().flatten().map(|e| e.path());
        for file in brought.filter(|p| detect::look(p) == detect::Seen::Bios).collect::<Vec<_>>() {
            let name = file.file_name().unwrap_or_default().to_string_lossy().to_string();
            if let Some(g) = f.read(GiveKind::Own, &format!("{key}/{}", plain(&name)), "", file) {
                g.title = name;
            }
        }
    }
    if c == Console::Ps3 {
        for what in ["settings", "patches"] {
            if let Some(at) = ps3::left_of_desk(&format!("ps3-{what}")) {
                f.read(GiveKind::File, &format!("live/ps3-{what}"), "", at);
            }
        }
        let Some(v) = c.has_program().then(|| c.system_software()).flatten() else { return };
        let own = kept_by_name.get(ps3::OWN_SOFTWARE).filter(|k| k.version == v);
        if own.is_some() || have.parts.get("firmware").is_none_or(|p| p.version != v) {
            let sum = own.map(|k| k.sha256.clone()).unwrap_or_default();
            let at = Some(given::dir().join(&sum)).filter(|p| own.is_some() && p.is_file());
            f.add(GiveKind::Own, &format!("{key}/PS3UPDAT.PUP"), &v, &sum, at).title.clone_from(&v);
        }
    }
}

fn games(f: &mut Found) {
    for a in crate::net::lobby::library().iter().filter(|a| crate::playable::why(a).is_none()).take_while(|_| !(f.stop)()) {
        let Some((_, why)) = bundle::for_stations(a) else { continue };
        f.out.push(Given {
            give: Give {
                kind: GiveKind::Game, name: a.id(), title: super::contents::title(a), runs_on: if bundle::is_system(a) { "system".into() } else { super::contents::kind(a) },
                // (none: it can't be packed)
                size: if why.is_none() { bundle::size(a).max(1) } else { 0 }, ..Give::default()
            },
            path: None,
        });
    }
}

fn make(id: &str, to: &Path, progress: &dyn Fn(u8), stop: &dyn Fn() -> bool) -> Result<(), Why> {
    let a = crate::net::lobby::library().into_iter().find(|a| a.id() == id && bundle::can_export(a)).ok_or(Why::Gone)?;
    let rt = Runtime::current(&Settings::load());
    let (tx, rx) = std::sync::mpsc::channel();
    let stopped = Arc::new(AtomicBool::new(false));
    let ctx = Ctx::watched(tx, stopped.clone());
    let done = std::thread::scope(|s| {
        let work = s.spawn(move || bundle::export(&ctx, &rt, &[a], to, bundle::Options::STATIONS));
        while !work.is_finished() {
            if stop() {
                stopped.store(true, Ordering::SeqCst);
            }
            for (_, e) in rx.try_iter() {
                if let Event::Progress(Some(p)) = e {
                    progress((p * 100.0) as u8);
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        work.join()
    });
    match done {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => {
            let _ = std::fs::remove_file(to);
            if !stop() {
                eprintln!("pogue: arcade mode: {id}: {}", crate::i18n::to_english(&e));
            }
            Err(if bundle::free_space(to.parent().unwrap_or(to)).is_some_and(|f| f < 1 << 30) { Why::NoRoom } else { Why::NotInstalled })
        }
        Err(_) => Err(Why::NotInstalled),
    }
}
