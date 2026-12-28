//! What a game runs on, sent along with it: the runner, Microsoft's runtimes, a console's own software. They go as their
//! makers publish them, so that the receiver can compare each with the checksum in its own lists: one that is another is
//! refused, and without a list and the internet the player is told so in the question before anything is sent. What is there
//! already is never replaced. A BIOS is in no list: the console's runner says whether it is one.
//!
//! They are called what an arcade's desk calls them (arcade/files.rs), with an owner's BIOS under "own/".
use super::proto::{self, Part};
use crate::apps::App;
use crate::arcade::files;
use crate::arch::Arch;
use crate::consoles::{Console, RUNTIME};
use crate::downloads::{self, Entry, Installed};
use crate::jobs::Ctx;
use crate::runtime::{self, Runtime, RunnerKind};
use crate::wingames::GameKind;
use crate::{given, github, knownapps, ps2, runners, setup, util};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

const WINE: &str = "wine-pogue";
const DOSBOX: &str = "dosbox-x";
const LIST: &str = "list/downloads.txt";
/// Where wine-pogue's list of downloads is (as in uwptool.py).
const LIST_URLS: [&str; 2] = ["https://raw.githubusercontent.com/geoffwoollams/pogue-data/main/downloads.txt",
                              "https://raw.githubusercontent.com/geoffwoollams/wine-pogue/main/downloads.txt"];
/// An offer with more of them isn't one of Pogue's.
const MOST: usize = 300;
/// How long a list is waited for before a question is asked.
const PATIENCE: Duration = Duration::from_secs(12);

/// The folder they are in, among a transfer's files.
pub const DIR: &str = "parts";

fn within<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(f()));
    rx.recv_timeout(PATIENCE).ok()
}

/// What a file is, for its order and its name.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum What {
    List,
    Wine,
    DosBox,
    /// wine-pogue puts it where it belongs.
    Runtime,
    /// Another runner for Windows games.
    Runner,
    Console(usize),
    Own,
    Art,
}

fn what(name: &str) -> What {
    match name.split_once('/') {
        Some(("list", _)) => What::List,
        Some(("own", _)) => What::Own,
        Some(("art", _)) => What::Art,
        Some(("runner", _)) => What::Runner,
        None if name == WINE => What::Wine,
        None if name == DOSBOX => What::DosBox,
        _ => match files::of_console(name) {
            Some((c, _)) => What::Console(c as usize),
            None => What::Runtime,
        },
    }
}

/// One of those that only a newer Pogue knows (proto::RUNNERS).
pub fn is_a_runner(p: &Part) -> bool {
    what(&p.name) == What::Runner
}

fn runners_part(p: &Part) -> Option<&'static runners::Part> {
    p.name.strip_prefix(runners::PLACE).and_then(runners::part)
}

/// What the player reads for these files, with how much each is, in the order they come.
pub fn shown(parts: &[Part]) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = Vec::new();
    for p in in_order(parts) {
        let name = label(p);
        match out.iter_mut().find(|(n, _)| *n == name) {
            Some((_, size)) => *size = size.saturating_add(p.size),
            None => out.push((name, p.size)),
        }
    }
    out
}

fn in_order(parts: &[Part]) -> Vec<&Part> {
    let mut all: Vec<&Part> = parts.iter().collect();
    all.sort_by_key(|p| what(&p.name));
    all
}

pub fn label(p: &Part) -> String {
    match what(&p.name) {
        What::List | What::Wine => t!("What Windows games run on").into(),
        What::DosBox => t!("What DOS games run on").into(),
        What::Runtime => t!("What the game needs from Microsoft and others").into(),
        What::Runner => {
            let of = runners_part(p).and_then(|part| runners::Family::ALL.into_iter().find(|f| f.parts().iter().any(|q| q.name == part.name)));
            of.map(|f| f.name().to_string()).unwrap_or_default()
        }
        What::Own => t!("The PlayStation 2's BIOS").into(),
        What::Art => t!("Pictures").into(),
        What::Console(_) => match files::of_console(&p.name) {
            Some((c, part)) if c.runner().parts().iter().any(|q| q.name == part && q.given.is_some()) => t!("The {console}'s own software", console = c.name()),
            Some((c, _)) => t!("What {console} games run on", console = c.name()),
            None => String::new(),
        },
    }
}

// ------------------------------------------------------------------------------------------------------------ the sender

enum From {
    Kept(PathBuf),
    /// wine-pogue's release.
    Release(String),
    Listed(Entry),
    /// uwptool.py gets it.
    Tool,
}

/// Something a game runs on, and where it is.
pub struct Have {
    pub part: Part,
    from: From,
}

fn len(p: &Path) -> u64 {
    p.metadata().map_or(0, |m| m.len())
}

fn have(name: &str, version: &str, sha256: &str, about: u64, from: From) -> Have {
    let size = if let From::Kept(f) = &from { len(f) } else { about };
    Have { part: Part { name: name.into(), version: version.into(), sha256: sha256.into(), size, arch: Arch::HERE.name().into(), title: String::new() }, from }
}

/// What these games run on, as it is here. (What was put in place before Pogue kept such files is downloaded again.)
pub fn needed(apps: &[App]) -> Vec<Have> {
    let mut out = Vec::new();
    let (mut wine, mut dosbox) = (false, false);
    let mut names: BTreeSet<String> = BTreeSet::new();
    let mut consoles: Vec<(Console, crate::consoles::Known)> = Vec::new();
    let mut pictures: BTreeSet<String> = BTreeSet::new();
    let known = knownapps::load();
    let mut others: BTreeSet<runners::Family> = BTreeSet::new();
    for a in apps {
        if a.is_uwp() {
            wine = true;
            names.extend(lines(&["--needs".as_ref(), a.app_dir.as_os_str()]));
            pictures.extend(known.find_package(&a.name, a.family.as_deref()).into_iter().flat_map(knownapps::pictures_of));
        } else if let Some(g) = a.id().strip_prefix("win:").and_then(crate::wingames::load) {
            wine = true;
            others.extend(runners::effective(&g).family());
            match g.kind() {
                GameKind::Dos => dosbox = true,
                GameKind::Win3x => names.extend(lines(&["--table".as_ref(), files::store().as_os_str()]).into_iter()
                                                .filter_map(|l| l.split('\t').next().filter(|n| !n.contains('/')).map(String::from))),
                GameKind::Windows => names.extend(crate::vcredist::needed(&g.exe, &g.directx)),
                GameKind::Os(_) => {}
            }
        } else if let Some((c, k)) = crate::bundle::console_game(a) {
            pictures.extend(known.find_game(&a.name).into_iter().flat_map(knownapps::pictures_of));
            consoles.push((c, k));
        }
    }
    if wine {
        let rt = Runtime::runner(RunnerKind::Main);
        if let Some(tag) = rt.installed().then(|| rt.installed_tag()).flatten() {
            match given::of(WINE).filter(|(k, _)| k.version == tag) {
                Some((k, f)) => out.push(have(WINE, &tag, &k.sha256, 0, From::Kept(f))),
                None => {
                    let t = tag.clone();
                    if let Some(Ok(Some(r))) = within(move || runtime::published(&t)) {
                        out.push(have(WINE, &tag, &r.sha256, r.size, From::Release(r.url)));
                    }
                }
            }
        }
        if let Some(f) = files::list_at("downloads.txt").filter(|f| files::reads("downloads.txt", f)) {
            if let Ok(sum) = github::sha256_file(&f) {
                out.push(have(LIST, "", &sum, 0, From::Kept(f)));
            }
        }
    }
    if let Some(version) = setup::dosbox_version().filter(|_| dosbox) {
        let listed = wine_list(false).into_iter().find(|e| e.name == DOSBOX && e.version == version);
        match (given::of(DOSBOX).filter(|(k, _)| k.version == version), listed) {
            (Some((k, f)), _) => out.push(have(DOSBOX, &version, &k.sha256, 0, From::Kept(f))),
            (None, Some(e)) => out.push(have(DOSBOX, &version, &e.sha256.clone(), 33_000_000, From::Listed(e))),
            _ => {}
        }
    }
    if !names.is_empty() {
        let store = files::store();
        let mut args: Vec<&OsStr> = vec!["--files".as_ref(), store.as_os_str()];
        args.extend(names.iter().map(OsStr::new));
        for l in lines(&args) {
            if let [name, version, sum, at] = l.split('\t').collect::<Vec<_>>()[..] {
                out.push(have(name, version, sum, 0, if at.is_empty() { From::Tool } else { From::Kept(at.into()) }));
            }
        }
    }
    let list = if others.is_empty() { Vec::new() } else { runners::list_here() };
    for (p, i) in others.into_iter().flat_map(runners::parts_here) {
        let from = given::whole(&i.sha256).map(From::Kept).or_else(|| list.iter().find(|e| e.name == p.name && e.sha256 == i.sha256).cloned().map(From::Listed));
        out.extend(from.map(|f| have(&format!("{}{}", runners::PLACE, p.name), &i.version, &i.sha256, p.size, f)));
    }
    let mut seen = Vec::new();
    for (c, _) in &consoles {
        if seen.contains(c) {
            continue;
        }
        seen.push(*c);
        let (inst, list) = (Installed::load(c.dir()), c.list_here());
        for p in c.runner().parts() {
            let Some(i) = inst.parts.get(p.name) else { continue };
            let from = given::whole(&i.sha256).map(From::Kept)
                .or_else(|| list.iter().find(|e| e.name == p.name && e.sha256 == i.sha256).cloned().map(From::Listed));
            out.extend(from.map(|f| have(&c.named(p.name), &i.version, &i.sha256, p.size, f)));
        }
    }
    let regions: Vec<&str> = consoles.iter().filter(|(c, _)| *c == Console::Ps2).map(|(_, k)| k.region.as_str()).collect();
    if !regions.is_empty() {
        let all = ps2::all_bios();
        // (one is enough for every game; the one of the first game's region is what it was made for)
        let mine = regions.iter().find_map(|r| all.iter().find(|b| !r.is_empty() && b.name.starts_with(r))).or(all.first());
        for f in mine.and_then(|b| std::fs::read_dir(ps2::bios_file(b).parent()?).ok()).into_iter().flatten().flatten().map(|f| f.path()) {
            if let (Some(name), Ok(sum)) = (f.file_name().and_then(|n| n.to_str()), github::sha256_file(&f)) {
                let name: String = name.trim_start_matches('.').chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
                let mut h = have(&format!("own/ps2/{name}"), "", &sum, 0, From::Kept(f.clone()));
                h.part.title = mine.map(|b| b.name.clone()).unwrap_or_default();
                h.part.arch.clear();
                out.push(h);
            }
        }
    }
    for sum in pictures {
        let f = knownapps::picture_at(&sum);
        if f.is_file() {
            let mut h = have(&format!("art/{sum}"), "", &sum, 0, From::Kept(f));
            h.part.arch.clear();
            out.push(h);
        }
    }
    // (one that couldn't be asked for wouldn't be taken)
    out.retain(|h| is_sound(&h.part));
    out.truncate(MOST);
    out
}

/// What desk_tool.py says, by line.
fn lines(args: &[&OsStr]) -> Vec<String> {
    files::helper(args).filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).lines().map(String::from).collect()).unwrap_or_default()
}

/// The files the receiver asked for, by their checksums, those that aren't here downloaded. One that can't be had stays
/// behind: the receiver gets it itself, if it can.
pub fn gather(ctx: &Ctx, all: &[Have], wanted: &[String]) -> Vec<(PathBuf, Part)> {
    let mut out: Vec<(PathBuf, Part)> = Vec::new();
    for h in all.iter().filter(|h| wanted.contains(&h.part.sha256)) {
        let p = &h.part;
        if out.iter().any(|(_, o)| o.sha256 == p.sha256) {
            continue;
        }
        let got = match &h.from {
            From::Kept(f) => Ok(f.clone()),
            _ if ctx.cancelled() => break,
            from => {
                ctx.step(t!("Getting: {what}", what = label(p)));
                get(ctx, p, from)
            }
        };
        match got {
            Ok(f) => out.push((f, p.clone())),
            Err(e) => ctx.line(format!("{} isn't sent: {e}", p.name)),
        }
    }
    ctx.progress(None);
    out.sort_by_key(|(_, p)| what(&p.name));
    out
}

/// The same while the receiver is told to wait: it may take a while.
pub(super) fn gather_for(ctx: &Ctx, ch: &mut super::wire::Channel, all: &[Have], wanted: &[String]) -> Vec<(PathBuf, Part)> {
    std::thread::scope(|s| {
        let work = s.spawn(|| gather(ctx, all, wanted));
        let mut said = std::time::Instant::now();
        while !work.is_finished() {
            std::thread::sleep(Duration::from_millis(20));
            if said.elapsed() > Duration::from_secs(5) {
                said = std::time::Instant::now();
                // (a line that is cut is noticed when the files go)
                let _ = ch.send_json(&proto::Msg::Wait);
            }
        }
        work.join().unwrap_or_default()
    })
}

/// These files as the first of a transfer.
pub(super) fn put_first(plan: &mut crate::bundle::Plan, files: Vec<(PathBuf, Part)>) -> Vec<Part> {
    plan.entries.splice(0..0, files.iter().map(|(f, p)| (crate::bundle::Entry::File(f.clone()), format!("{DIR}/{}", p.sha256))));
    files.into_iter().map(|(_, p)| p).collect()
}

fn get(ctx: &Ctx, p: &Part, from: &From) -> Result<PathBuf, String> {
    let file = given::dir().join(&p.sha256);
    match from {
        From::Kept(f) => return Ok(f.clone()),
        From::Release(url) => {
            let part = given::dir().join(format!(".{}.{}", p.sha256, std::process::id()));
            github::download(url, &part, |f, _| ctx.progress(f))?;
            let right = github::sha256_file(&part)? == p.sha256;
            if right { std::fs::rename(&part, &file) } else { std::fs::remove_file(&part) }.map_err(|e| e.to_string())?;
        }
        From::Listed(e) => {
            let about = p.size.max(1);
            let testing = e.sources.iter().any(|s| !s.contains("://"));
            downloads::fetch(ctx, e, &given::dir(), testing, &mut |n| ctx.progress(Some((n as f32 / about as f32).min(1.0))))?;
        }
        From::Tool => {
            files::helper(&["--get".as_ref(), p.name.as_ref()]).filter(|o| o.status.success()).ok_or("it can't be downloaded")?;
        }
    }
    given::whole(&p.sha256).ok_or("it is another file")?;
    given::keep(&p.name, &p.version, &p.sha256, &file);
    Ok(file)
}

// ---------------------------------------------------------------------------------------------------------- the receiver

/// What is taken of what was offered.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Sifted {
    pub take: Vec<Part>,
    /// Those of them that nothing here could be compared with, by their checksums.
    pub unchecked: Vec<String>,
    /// Not what their makers publish.
    pub refused: Vec<Part>,
}

impl Sifted {
    pub fn size(&self) -> u64 {
        self.take.iter().fold(0, |n, p| n.saturating_add(p.size))
    }
    /// What the player reads for those that can't be checked.
    pub fn names_unchecked(&self) -> String {
        let all: Vec<Part> = self.take.iter().filter(|p| self.unchecked.contains(&p.sha256)).cloned().collect();
        names(&all)
    }
    pub fn names_refused(&self) -> String {
        names(&self.refused)
    }
}

fn names(parts: &[Part]) -> String {
    shown(parts).into_iter().map(|(n, _)| n).collect::<Vec<_>>().join(", ")
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Verdict {
    Listed,
    /// Nothing here says what it should be.
    Unknown,
    Another,
    NoUse,
}

/// A name with nothing in it that leads anywhere, and a checksum.
pub fn is_sound(p: &Part) -> bool {
    let plain = |s: &str| !s.is_empty() && s.len() <= 120 && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || " ._-+()[]".contains(c));
    p.name.split('/').all(plain) && p.name.split('/').count() <= 4 && (p.version.is_empty() || plain(&p.version))
        && github::parse_sha256(&p.sha256).as_deref() == Some(p.sha256.as_str())
}

/// Look through what is offered with games of these kinds (and consoles): what is here already, and what isn't what it
/// should be, is left out. This asks the internet, and may take some seconds.
pub fn sift(offered: Vec<Part>, games: &[(String, Option<Console>)]) -> Sifted {
    let mut out = Sifted::default();
    let wine_games = games.iter().any(|(k, _)| k != "console");
    let mut lists = Lists::default();
    let has_wine = runtime::installed_kinds().into_iter().any(|k| k.complete());
    let mut seen = std::collections::HashSet::new();
    for mut p in offered.into_iter().take(MOST) {
        p.title = super::clean_name(&p.title);
        // (each once: looking one up may ask the internet)
        if !seen.insert((p.name.clone(), p.arch.clone(), p.sha256.clone())) || !is_sound(&p) || !p.arch.is_empty() && p.arch != Arch::HERE.name() || out.take.iter().any(|o| o.name == p.name || o.sha256 == p.sha256) {
            continue;
        }
        let verdict = match what(&p.name) {
            What::List | What::Wine | What::DosBox | What::Runtime | What::Runner if !wine_games => Verdict::NoUse,
            What::List if p.name != LIST || p.size > files::LARGEST_LIST => Verdict::NoUse,
            What::List => if lists.wine().is_empty() { Verdict::Unknown } else { Verdict::NoUse },
            What::Wine if has_wine => Verdict::NoUse,
            What::Wine => {
                let tag = p.version.clone();
                match within(move || runtime::published(&tag)) {
                    Some(Ok(Some(r))) if r.sha256 == p.sha256 => Verdict::Listed,
                    Some(Ok(_)) => Verdict::Another,
                    _ => Verdict::Unknown,
                }
            }
            What::DosBox if Runtime::dosbox().is_some() => Verdict::NoUse,
            What::DosBox => lists.wines(&p),
            What::Runtime => lists.runtime(&p),
            What::Runner => match runners_part(&p) {
                Some(part) if runners::exist_here() && runners::place(part.name).is_none() => lists.runner(part.name, &p),
                _ => Verdict::NoUse,
            },
            What::Console(_) => {
                let Some((c, part)) = files::of_console(&p.name).filter(|(c, _)| games.iter().any(|g| g.1 == Some(*c))) else { continue };
                if lacks(c, part) { lists.console(c, part, &p) } else { Verdict::NoUse }
            }
            What::Own => {
                let wanted = p.name.split('/').count() == 3 && p.name.starts_with("own/ps2/") && p.size <= 16 << 20
                    && games.iter().any(|g| g.1 == Some(Console::Ps2)) && ps2::all_bios().is_empty();
                if wanted { Verdict::Listed } else { Verdict::NoUse }
            }
            What::Art => {
                let new = p.size <= 16 << 20 && lists.art().contains(&p.sha256) && !knownapps::picture_at(&p.sha256).is_file();
                if new { Verdict::Listed } else { Verdict::NoUse }
            }
        };
        match verdict {
            Verdict::NoUse => continue,
            Verdict::Another => {
                out.refused.push(p);
                continue;
            }
            Verdict::Unknown => out.unchecked.push(p.sha256.clone()),
            Verdict::Listed => {}
        }
        out.take.push(p);
    }
    out
}

/// Whether something of this name is here already, or lies ready: then nothing is put in its place.
pub fn is_in_place(p: &Part) -> bool {
    match what(&p.name) {
        What::Wine => runtime::installed_kinds().into_iter().any(|k| k.complete()),
        What::DosBox => Runtime::dosbox().is_some(),
        What::Runtime => lines(&["--table".as_ref(), files::store().as_os_str()]).iter().any(|l| l.starts_with(&format!("{}\t", p.name)) && l.ends_with("\t1")),
        What::Runner => runners_part(p).is_some_and(|part| runners::place(part.name).is_some()),
        What::Console(_) => files::of_console(&p.name).is_some_and(|(c, part)| !lacks(c, part) || c.cache().join(&p.sha256).is_file()),
        What::Art => knownapps::picture_at(&p.sha256).is_file(),
        What::List | What::Own => false,
    }
}

/// Whether a console has nothing yet of what this part is.
fn lacks(c: Console, part: &str) -> bool {
    let known = c.unsupported().is_none() && c.runner().parts().iter().any(|p| p.name == part);
    known && if part == RUNTIME { !c.has_program() } else { !Installed::load(c.dir()).parts.contains_key(part) }
}

/// The lists here, each looked for once.
#[derive(Default)]
struct Lists {
    wine: Option<Vec<Entry>>,
    table: Option<Vec<(String, String, bool)>>,
    consoles: Vec<(Console, Vec<Entry>)>,
    art: Option<std::collections::HashSet<String>>,
    /// The list of the other runners was asked for, and whether it came.
    runners: Option<bool>,
}

fn same(sum: Option<&str>, p: &Part) -> Verdict {
    match sum {
        Some(s) if s == p.sha256 => Verdict::Listed,
        Some(_) => Verdict::Another,
        None => Verdict::Unknown,
    }
}

impl Lists {
    fn wine(&mut self) -> &[Entry] {
        self.wine.get_or_insert_with(|| within(|| wine_list(true)).unwrap_or_else(|| wine_list(false)))
    }
    fn wines(&mut self, p: &Part) -> Verdict {
        let sum = self.wine().iter().find(|e| e.name == p.name).map(|e| e.sha256.clone());
        // (a list that hasn't got it isn't a yes)
        if sum.is_none() && !self.wine().is_empty() { Verdict::Another } else { same(sum.as_deref(), p) }
    }
    /// What wine-pogue here says, or its list where there is none yet.
    fn runtime(&mut self, p: &Part) -> Verdict {
        self.wine();
        let table = self.table.get_or_insert_with(|| {
            files::look_again();
            lines(&["--table".as_ref(), files::store().as_os_str()]).iter().filter_map(|l| match l.split('\t').collect::<Vec<_>>()[..] {
                [name, _, sum, here] => Some((name.to_string(), sum.to_string(), here == "1")),
                _ => None,
            }).collect()
        });
        match table.iter().find(|t| t.0 == p.name) {
            Some((_, _, true)) => return Verdict::NoUse,
            Some((_, sum, _)) => return same(Some(sum), p),
            None if !table.is_empty() => return Verdict::NoUse,
            None => {}
        }
        // (the runner that comes knows it, and is asked before it is put in place)
        let list = self.wine();
        match list.iter().find(|e| e.name == p.name) {
            Some(e) => same(Some(&e.sha256), p),
            None if list.is_empty() => Verdict::Unknown,
            None => Verdict::Listed,
        }
    }
    /// (the one there may not be the newest: the list has those before it too)
    fn runner(&mut self, name: &str, p: &Part) -> Verdict {
        if runners::knows(name, &p.sha256) {
            return Verdict::Listed;
        }
        let asked = *self.runners.get_or_insert_with(|| within(runners::online_list).is_some_and(|l| l.is_ok()));
        match runners::knows(name, &p.sha256) {
            true => Verdict::Listed,
            false if asked => Verdict::Another,
            false => Verdict::Unknown,
        }
    }
    fn console(&mut self, c: Console, part: &str, p: &Part) -> Verdict {
        if !self.consoles.iter().any(|(k, _)| *k == c) {
            let list = within(move || c.online_list()).and_then(Result::ok).flatten().unwrap_or_else(|| c.list_here());
            self.consoles.push((c, list));
        }
        let list = self.consoles.iter().find(|(k, _)| *k == c).map(|(_, l)| l.as_slice()).unwrap_or_default();
        let sum = list.iter().find(|e| e.name == part).map(|e| e.sha256.as_str());
        if sum.is_none() && !list.is_empty() { Verdict::Another } else { same(sum, p) }
    }
    fn art(&mut self) -> &std::collections::HashSet<String> {
        self.art.get_or_insert_with(knownapps::pictures)
    }
}

/// wine-pogue's list of downloads, got anew when it is a day old.
fn wine_list(online: bool) -> Vec<Entry> {
    let Some(at) = files::list_at("downloads.txt") else { return Vec::new() };
    let read = || std::fs::read_to_string(&at).map(|t| downloads::parse(&t, "999", false)).unwrap_or_default();
    let fresh = at.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a < Duration::from_secs(86400));
    if online && !(fresh && !read().is_empty()) {
        let own = std::env::var("WINE_POGUE_DOWNLOADS_URL").ok().filter(|u| !u.is_empty());
        let urls: Vec<&str> = own.as_deref().map_or(LIST_URLS.to_vec(), |u| vec![u]);
        if let Some(text) = urls.iter().find_map(|u| github::fetch_text(u).ok()).filter(|t| !downloads::parse(t, "999", false).is_empty()) {
            let _ = std::fs::create_dir_all(at.parent().unwrap_or(Path::new("/"))).and_then(|()| util::write_atomic(&at, text.as_bytes()));
        }
    }
    read()
}

/// Put in place what came, before the games. What doesn't fit is said, and left out: a game's own set-up gets it then, where
/// it can. `dir`: where each lies under its checksum. Why what didn't fit didn't.
pub fn put(ctx: &Ctx, dir: &Path, parts: &[Part]) -> Vec<String> {
    let mut not = Vec::new();
    let mut warn = |why: String| {
        not.push(why.clone());
        ctx.warning(why);
    };
    let all: Vec<&Part> = in_order(parts).into_iter().filter(|p| dir.join(&p.sha256).is_file()).collect();
    let mut own = Vec::new();
    let mut of_consoles: Vec<(Console, Vec<(Entry, PathBuf)>)> = Vec::new();
    for p in all {
        let file = dir.join(&p.sha256);
        if !github::sha256_file(&file).is_ok_and(|s| s == p.sha256) {
            warn(t!("This didn't arrive right: {what}", what = label(p)));
            continue;
        }
        let done = match what(&p.name) {
            What::Own => {
                own.push((p, file));
                continue;
            }
            What::Console(_) => {
                if let Some((c, part)) = files::of_console(&p.name).filter(|(c, part)| lacks(*c, part)) {
                    let e = Entry { name: part.into(), version: p.version.clone(), sha256: p.sha256.clone(), sources: Vec::new() };
                    match of_consoles.iter_mut().find(|(k, _)| *k == c) {
                        Some((_, l)) => l.push((e, file)),
                        None => of_consoles.push((c, vec![(e, file)])),
                    }
                }
                continue;
            }
            w => {
                ctx.step(t!("Putting in place: {what}", what = label(p)));
                put_one(ctx, w, p, &file)
            }
        };
        if let Err(e) = done {
            warn(t!("This couldn't be put in place: {what} ({error})", what = label(p), error = e));
        }
    }
    for (c, list) in of_consoles {
        ctx.step(t!("Putting in place: {what}", what = t!("What {console} games run on", console = c.name())));
        let laid = std::fs::create_dir_all(c.cache()).map_err(|e| e.to_string())
            .and_then(|()| list.iter().try_for_each(|(e, f)| crate::consoles::move_in(f, &c.cache().join(&e.sha256))));
        let entries: Vec<Entry> = list.into_iter().map(|(e, _)| e).collect();
        if let Err(e) = laid.and_then(|()| c.put_in_place(ctx, &entries, false)) {
            warn(t!("This couldn't be put in place: {what} ({error})", what = t!("What {console} games run on", console = c.name()), error = e));
        }
    }
    if !own.is_empty() && ps2::all_bios().is_empty() {
        if let Err(e) = put_bios(ctx, &own) {
            warn(t!("This couldn't be put in place: {what} ({error})", what = t!("The PlayStation 2's BIOS"), error = e));
        }
    }
    not
}

fn put_one(ctx: &Ctx, w: What, p: &Part, file: &Path) -> Result<(), String> {
    let copy = |to: PathBuf| {
        std::fs::create_dir_all(to.parent().unwrap_or(Path::new("/"))).and_then(|()| std::fs::copy(file, &to)).map(|_| ()).map_err(|e| format!("{}: {e}", to.display())) // not translated: a path and the system's error
    };
    match w {
        What::List => {
            let to = files::list_at("downloads.txt").filter(|_| wine_list(false).is_empty() && files::reads("downloads.txt", file));
            to.map_or(Ok(()), copy)?;
            files::look_again();
        }
        What::Wine => {
            if !runtime::installed_kinds().into_iter().any(|k| k.complete()) {
                runtime::install_archive(ctx, &p.version, file)?;
                ctx.ui(crate::jobs::UiEvent::RuntimeReady);
                given::keep(&p.name, &p.version, &p.sha256, file);
            }
            files::look_again();
        }
        What::DosBox => {
            if Runtime::dosbox().is_none() {
                setup::install_dosbox(&p.version, file)?;
                given::keep(&p.name, &p.version, &p.sha256, file);
            }
        }
        What::Runtime => {
            // (it takes only what its own list has)
            let out = files::helper(&["--put".as_ref(), p.name.as_ref(), file.as_os_str(), files::store().as_os_str()]).ok_or_else(|| t!("wine-pogue isn't installed").to_string())?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or_default().to_string());
            }
            if p.name.starts_with("framework/") {
                given::keep(&p.name, &p.version, &p.sha256, file);
            }
        }
        What::Runner => {
            let part = runners_part(p).ok_or("no such part")?; // not translated: for the log
            if runners::place(part.name).is_none() {
                let e = Entry { name: part.name.into(), version: p.version.clone(), sha256: p.sha256.clone(), sources: Vec::new() };
                runners::put(ctx, &e, file)?;
                given::keep(&p.name, &p.version, &p.sha256, file);
            }
        }
        What::Art => {
            let mut head = [0; 8];
            let read = std::fs::File::open(file).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head));
            if read.is_ok() && knownapps::is_picture(&head) {
                copy(knownapps::picture_at(&p.sha256))?;
            }
        }
        What::Console(_) | What::Own => {}
    }
    Ok(())
}

/// A BIOS, with the files that belong to it: looked at by the console's runner in a folder of its own.
fn put_bios(ctx: &Ctx, own: &[(&Part, PathBuf)]) -> Result<(), String> {
    let c = Console::Ps2;
    if !c.has_program() {
        c.set_up(ctx)?;
    }
    let dir = c.dir().join(format!(".from-another.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let r = std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|()| {
        for (p, f) in own {
            let name = p.name.rsplit('/').next().unwrap_or("file");
            std::fs::copy(f, dir.join(name)).map_err(|e| e.to_string())?;
        }
        ps2::take_bios(&dir).map(|_| ())
    });
    let _ = std::fs::remove_dir_all(&dir);
    r
}

/// Bytes of the files asked for.
pub fn size_of(parts: &[Part]) -> u64 {
    parts.iter().fold(0, |n, p| n.saturating_add(p.size))
}

/// A list of files checked against what was agreed: whether this path is one of them.
pub fn is_agreed(path: &str, size: u64, parts: &[Part]) -> bool {
    let Some(sum) = path.strip_prefix(DIR).and_then(|p| p.strip_prefix('/')) else { return false };
    parts.iter().any(|p| p.sha256 == sum && (p.size == 0 && size <= proto::LARGEST_PART || size <= p.size.saturating_mul(2).max(64 << 20)))
}

/// What a transfer is made of, for the player to follow at both ends: what games run on, then each game.
pub struct Stages {
    names: Vec<String>,
    of: Vec<usize>,
    now: Option<usize>,
}

impl Stages {
    pub fn new(files: &[proto::FileEntry], m: &crate::bundle::Manifest, parts: &[Part]) -> Stages {
        let mut s = Stages { names: Vec::new(), of: Vec::new(), now: None };
        let sums: std::collections::HashMap<&str, String> = parts.iter().map(|p| (p.sha256.as_str(), label(p))).collect();
        for f in files {
            let (top, rest) = f.p.split_once('/').unwrap_or((&f.p, ""));
            let game = || m.games.iter().find(|g| {
                f.p.starts_with(&g.dir) && !g.dir.is_empty() || g.folder.and_then(|i| m.folders.get(i)).is_some_and(|d| f.p.starts_with(&d.dir))
            }).map(|g| super::clean_title(&g.title));
            let name = if top == DIR { sums.get(rest).cloned() } else { game() }.unwrap_or_default();
            // (they come one after the other, so the last one is nearly always it)
            let at = s.names.iter().rposition(|n| *n == name).unwrap_or_else(|| {
                s.names.push(name);
                s.names.len() - 1
            });
            s.of.push(at);
        }
        s
    }

    /// This file is next: what to tell the player, if something new begins with it.
    pub fn next(&mut self, file: usize) -> Option<(&str, usize, usize)> {
        let at = *self.of.get(file)?;
        let new = self.now.replace(at) != Some(at);
        (new && !self.names[at].is_empty()).then(|| (self.names[at].as_str(), at + 1, self.names.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &str) -> Part {
        Part { name: name.into(), version: "v1".into(), sha256: "ab".repeat(32), size: 10, ..Default::default() }
    }

    #[test]
    fn names_from_others_lead_nowhere() {
        for good in ["wine-pogue", "psp/runtime", "framework/Microsoft.VCLibs.140.00/x64", "own/ps2/scph 1.bin", "vb3run.exe"] {
            assert!(is_sound(&part(good)), "{good}");
        }
        for bad in ["", "own/ps2/../../x", "/etc/passwd", "own//x", "own/ps2/.hidden", "a/b/c/d/e", "own/ps2/a\nb", "own/ps2/a\\b"] {
            assert!(!is_sound(&part(bad)), "{bad}");
        }
        assert!(!is_sound(&Part { version: "../../x".into(), ..part("wine-pogue") }));
        assert!(!is_sound(&Part { sha256: "../x".into(), ..part("wine-pogue") }) && !is_sound(&Part { sha256: "AB".repeat(32), ..part("wine-pogue") }));
    }

    /// The other runners are told from the rest by their names, so that they go to no Pogue that would take them for wine-pogue's.
    #[test]
    fn other_runners_are_known_as_such() {
        for name in ["runner/wine", "runner/ge-proton", "runner/steamrt4", "runner/what-is-this"] {
            assert!(is_a_runner(&part(name)) && is_sound(&part(name)), "{name}");
        }
        assert!(!["wine-pogue", "vb3run.exe", "psp/runtime"].iter().any(|n| is_a_runner(&part(n))));
        assert_eq!((label(&part("runner/wine")).as_str(), label(&part("runner/steamrt4")).as_str()), ("Wine", "GE-Proton"));
        // one that no Pogue here knows is no use, whatever is said of it
        assert!(runners_part(&part("runner/what-is-this")).is_none() && runners_part(&part("wine")).is_none());
    }

    #[test]
    fn only_what_was_agreed_comes() {
        let all = [part("psp/runtime")];
        let sum = "ab".repeat(32);
        assert!(is_agreed(&format!("parts/{sum}"), 10, &all));
        assert!(!is_agreed(&format!("parts/{}", "cd".repeat(32)), 10, &all) && !is_agreed(&format!("parts/{sum}"), 1 << 30, &all));
        assert!(!is_agreed("parts", 1, &all) && !is_agreed(&format!("parts/{sum}/x"), 1, &all));
    }

    #[test]
    fn they_are_put_in_order_and_added_up() {
        let all = [part("psp/data"), part("framework/A/x64"), part("list/downloads.txt"), part("psp/runtime"), part("wine-pogue")];
        assert_eq!(in_order(&all).iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["list/downloads.txt", "wine-pogue", "framework/A/x64", "psp/data", "psp/runtime"]);
        assert_eq!(shown(&all).iter().map(|s| s.1).collect::<Vec<_>>(), [20, 10, 20]);
    }
}
