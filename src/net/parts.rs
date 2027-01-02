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
use crate::setup::DOSBOX_SIZE;
use crate::wingames::GameKind;
use super::signed;
use crate::{given, github, knownapps, ps2, runners, setup, util};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

const WINE: &str = "wine-pogue";
const DOSBOX: &str = "dosbox-x";
const LIST: &str = "list/downloads.txt";
const KNOWN: &str = "knownapps";
const ELECTRON: &str = "electron";
/// The BIOS files, and a PlayStation 3's own software that its player brought.
const OWN_PS2: &str = "own/ps2/";
const OWN_PS3: &str = "own/ps3/PS3UPDAT.PUP";
/// Where wine-pogue's list of downloads is (as in uwptool.py).
const LIST_URLS: [&str; 3] = ["https://raw.githubusercontent.com/geoffwoollams/pogue-data/main/downloads.txt",
                              "https://raw.githubusercontent.com/geoffwoollams/pogue/main/backup/downloads.txt",
                              "https://raw.githubusercontent.com/geoffwoollams/wine-pogue/main/downloads.txt"];
/// An offer with more of them isn't one of Pogue's; everything there is may be more, with the known games' pictures.
const MOST: usize = 300;
const MOST_THINGS: usize = 5000;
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
    /// A newer one than wine-pogue has.
    Electron,
    /// Another runner for Windows games.
    Runner,
    Console(usize),
    /// What a console's runner looks up by itself, now and then.
    Live,
    Android,
    Own,
    Font,
    /// The known games' names, and their pictures.
    Known,
    Art,
}

fn what(name: &str) -> What {
    match name.split_once('/') {
        Some(("list", _)) => What::List,
        Some(("own", _)) => What::Own,
        Some(("art", _)) => What::Art,
        Some(("runner", _)) => What::Runner,
        Some(("live", _)) => What::Live,
        Some(("android", _)) => What::Android,
        Some(("font", _)) => What::Font,
        None if name == KNOWN => What::Known,
        None if name == ELECTRON => What::Electron,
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
    for p in in_order(parts).into_iter().filter(|p| !is_a_list(p)) {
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

/// A console's, Android's or the other runners': nothing the player is told about.
fn is_a_list(p: &Part) -> bool {
    p.name != LIST && what(&p.name) == What::List
}

pub fn label(p: &Part) -> String {
    match what(&p.name) {
        What::Android => t!("What Android games run on").into(),
        What::Live => t!("What {console} games run on", console = Console::Ps3.name()),
        What::Font => t!("Letters for Chinese, Japanese and Korean").into(),
        What::Known => t!("Names and pictures of known games").into(),
        What::Own if p.name == OWN_PS3 => t!("The {console}'s own software", console = Console::Ps3.name()),
        What::List | What::Wine | What::Electron => t!("What Windows games run on").into(),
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
    /// What is installed, packed again: its maker's own file can't be had.
    Packed,
    Nowhere,
}

/// Something a game runs on, and where it is.
pub struct Have {
    pub part: Part,
    from: From,
}

impl Have {
    /// Its maker's own file isn't here, and can be had.
    pub fn can_be_fetched(&self) -> bool {
        matches!(self.from, From::Release(_) | From::Listed(_) | From::Tool) && what(&self.part.name) != What::Own && is_sound(&self.part)
    }
}

/// Get it, for others to have.
pub fn fetch(ctx: &Ctx, h: &Have) -> Result<(), String> {
    get(ctx, &h.part, &h.from).map(|_| ())
}

fn len(p: &Path) -> u64 {
    p.metadata().map_or(0, |m| m.len())
}

fn have(name: &str, version: &str, sha256: &str, about: u64, from: From) -> Have {
    let size = if let From::Kept(f) = &from { len(f) } else { about };
    Have { part: Part { name: name.into(), version: version.into(), sha256: sha256.into(), size, arch: Arch::HERE.name().into(), ..Part::default() }, from }
}

/// A list of downloads, for others to compare with.
fn have_list(file: &str) -> Option<Have> {
    let at = files::list_at(file).filter(|f| files::reads(file, f))?;
    Some(have(&format!("list/{file}"), "", &github::sha256_file(&at).ok()?, 0, From::Kept(at)))
}

/// What these games run on, as it is here. (What was put in place before Pogue kept such files is downloaded again.)
pub fn needed(apps: &[App]) -> Vec<Have> {
    let mut out = all_needed(apps);
    // (one that couldn't be asked for wouldn't be taken)
    out.retain(|h| is_sound(&h.part));
    out.truncate(MOST);
    out
}

/// The same with those whose own file can't be had here: they have no checksum yet.
fn all_needed(apps: &[App]) -> Vec<Have> {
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
                    match within(move || runtime::published(&t)) {
                        Some(Ok(Some(r))) => out.push(have(WINE, &tag, &r.sha256, r.size, From::Release(r.url))),
                        _ => out.push(have(WINE, &tag, "", WINE_SIZE, From::Packed)),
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
            (None, Some(e)) => out.push(have(DOSBOX, &version, &e.sha256.clone(), DOSBOX_SIZE, From::Listed(e))),
            _ => out.push(have(DOSBOX, &version, "", DOSBOX_SIZE, From::Packed)),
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
    out
}

/// About how large they are to download.
const WINE_SIZE: u64 = 250_000_000;

/// Whether there is internet here: what Pogue's lists come from answers.
fn internet() -> bool {
    static LAST: std::sync::Mutex<Option<(std::time::Instant, bool)>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    match *last {
        Some((at, is)) if at.elapsed() < Duration::from_secs(60) => is,
        _ => {
            let url = LIST_URLS[0].to_string();
            // (a test's network has a server of its own)
            #[cfg(debug_assertions)]
            let url = std::env::var("POGUE_TEST_INTERNET").unwrap_or(url);
            // (the second copy of the first, where that one is gone)
            let second = (url == LIST_URLS[0]).then(|| LIST_URLS[1].to_string());
            let is = within(move || github::fetch_text(&url).is_ok() || second.is_some_and(|u| github::fetch_text(&u).is_ok())) == Some(true);
            *last = Some((std::time::Instant::now(), is));
            is
        }
    }
}

/// Everything here that games run on, as arcade/gives.rs lists it for a desk, and where each can be had from.
pub fn things() -> Vec<Have> {
    use pogue_arcade_protocol::message::GiveKind;
    let online = internet();
    let wines = wine_list(false);
    let runners_list = runners::list_here();
    let android = crate::android::list_here();
    crate::arcade::gives::things(&|| false).into_iter().filter_map(|g| {
        let (give, path) = (g.give, g.path);
        let name = match give.kind {
            GiveKind::File => give.name,
            GiveKind::Own => format!("own/{}", give.name),
            _ => return None,
        };
        let kind = what(&name);
        if name == "pogue" {
            return None;
        }
        let from_list = |list: &[Entry], part: &str| list.iter().find(|e| online && e.name == part && e.version == give.version && !e.sources.is_empty()).cloned();
        let (sum, size, from) = match path {
            Some(f) => (give.sha256, 0, From::Kept(f)),
            None => match kind {
                What::Wine => match online.then(|| give.version.clone()).and_then(|t| within(move || runtime::published(&t))) {
                    Some(Ok(Some(r))) => (r.sha256, r.size, From::Release(r.url)),
                    _ => (String::new(), WINE_SIZE, From::Packed),
                },
                What::DosBox => from_list(&wines, DOSBOX).map_or((String::new(), DOSBOX_SIZE, From::Packed), |e| (e.sha256.clone(), DOSBOX_SIZE, From::Listed(e))),
                What::Runtime => (sum_of(&name), 0, if online { From::Tool } else { From::Nowhere }),
                What::Runner => {
                    let part = name.strip_prefix(runners::PLACE).and_then(runners::part)?;
                    from_list(&runners_list, part.name).map_or((String::new(), part.size, From::Packed), |e| (e.sha256.clone(), part.size, From::Listed(e)))
                }
                What::Console(_) => {
                    let (c, part) = files::of_console(&name)?;
                    let p = c.runner().parts().iter().find(|p| p.name == part)?;
                    let lacks = if is_only_the_makers(p) { From::Packed } else { From::Nowhere };
                    from_list(&c.list_here(), part).map_or((String::new(), p.size, lacks), |e| (e.sha256.clone(), p.size, From::Listed(e)))
                }
                What::Android => {
                    let part = name.strip_prefix(crate::android::PLACE)?;
                    let size = crate::android::about_size(part);
                    from_list(&android, part).map_or((String::new(), size, From::Nowhere), |e| (e.sha256.clone(), size, From::Listed(e)))
                }
                What::Own => (String::new(), 0, From::Nowhere),
                // (wine-pogue has one of its own; the rest is always whole)
                _ => return None,
            },
        };
        let mut h = have(&name, &give.version, &sum, size, from);
        // (what isn't needed isn't missed)
        if matches!(h.from, From::Nowhere) && is_optional(&name) {
            return None;
        }
        h.part.title = give.title;
        if matches!(kind, What::Own | What::Art | What::Font | What::Known | What::List | What::Live) {
            h.part.arch.clear();
        }
        Some(h)
    }).take(MOST_THINGS).collect()
}

/// A runtime's checksum in wine-pogue's own table.
fn sum_of(name: &str) -> String {
    lines(&["--table".as_ref(), files::store().as_os_str()]).iter()
        .find_map(|l| l.split('\t').collect::<Vec<_>>().get(..3).filter(|c| c[0] == name).map(|c| c[2].to_string())).unwrap_or_default()
}

/// The checksums of all that wine-pogue downloads, as it says itself.
pub fn published_runtimes() -> Vec<String> {
    lines(&["--table".as_ref(), files::store().as_os_str()]).iter().filter_map(|l| l.split('\t').nth(2).map(String::from)).collect()
}

/// Of what is kept as it came, only what is in use now stays (given.rs).
pub fn tidy_kept(young: Duration) {
    use pogue_arcade_protocol::message::GiveKind;
    let table: Vec<(String, String, bool)> = lines(&["--table".as_ref(), files::store().as_os_str()]).iter()
        .filter_map(|l| match l.split('\t').collect::<Vec<_>>()[..] {
            [name, _, sum, here] => Some((name.to_string(), sum.to_string(), here == "1")),
            _ => None,
        }).collect();
    let things: Vec<_> = crate::arcade::gives::things(&|| false).into_iter().map(|g| g.give).collect();
    let tag = Runtime::runner(RunnerKind::Main).installed_tag();
    let in_place: BTreeSet<(String, String)> = things.iter().filter(|g| g.kind == GiveKind::File).map(|g| (g.name.clone(), g.version.clone())).collect();
    let stays = |name: &str, k: &given::Kept| match what(name) {
        // (it has no published file to know it by)
        _ if !k.contents.is_empty() && in_place.contains(&(name.to_string(), k.version.clone())) => true,
        _ if name == "pogue" => !github::newer(crate::selfinstall::VERSION, &k.version),
        // (it waits for its turn to be put in place)
        What::Wine => tag.as_ref().is_none_or(|t| github::runtime_newer(&k.version, t)),
        // (without wine-pogue nobody knows; and one stays until the newer one is in place)
        What::Electron | What::DosBox => table.is_empty(),
        What::Runtime => table.is_empty() || table.iter().any(|t| t.0 == name && !t.2),
        _ => false,
    };
    // (framework packages alone come without a name: the others keep the names they have)
    let used: Vec<(String, String, String)> = things.into_iter().filter(|g| !g.sha256.is_empty()).filter(|g| matches!(g.kind, GiveKind::File | GiveKind::Own))
        .map(|g| (g.sha256, if g.kind == GiveKind::Own { format!("own/{}", g.name) } else { g.name }, g.version)).collect();
    if table.is_empty() && given::dir().join("kept.json").exists() {
        // (nor what the files without a name are)
        let names: BTreeSet<String> = given::all().into_values().map(|k| k.sha256).collect();
        let nameless = std::fs::read_dir(given::dir()).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().to_string())
            .any(|n| github::parse_sha256(&n).as_ref() == Some(&n) && !names.contains(&n));
        if nameless && files::store().is_dir() {
            return;
        }
    }
    given::tidy(&used, &stays, young);
}

/// What another computer sees of them: the known games' pictures are one with their list.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Thing {
    pub name: String,
    /// About how many bytes.
    pub size: u64,
    /// False: it is there, but its file can't be had.
    pub can: bool,
    /// Which BIOS it is.
    pub title: String,
}

pub fn shown_to_others(all: &[Have]) -> Vec<Thing> {
    let pictures = all.iter().filter(|h| what(&h.part.name) == What::Art).fold(0u64, |n, h| n.saturating_add(h.part.size));
    all.iter().filter(|h| what(&h.part.name) != What::Art).map(|h| Thing {
        name: h.part.name.clone(), title: h.part.title.clone(), can: !matches!(h.from, From::Nowhere),
        size: h.part.size.saturating_add(if h.part.name == KNOWN { pictures } else { 0 }),
    }).collect()
}

/// Those of them that go under these names, with the lists that others compare them with.
pub fn chosen(all: Vec<Have>, names: &[String]) -> Vec<Have> {
    let known = names.iter().any(|n| n == KNOWN);
    let mut out: Vec<Have> = all.into_iter().filter(|h| names.contains(&h.part.name) || known && what(&h.part.name) == What::Art).collect();
    add_lists(&mut out);
    out
}

fn add_lists(all: &mut Vec<Have>) {
    let lists: BTreeSet<&str> = all.iter().filter_map(|h| match what(&h.part.name) {
        What::Wine | What::DosBox | What::Runtime | What::Electron => Some("downloads.txt"),
        What::Runner => Some(runners::LIST_FILE),
        What::Android => Some(crate::android::LIST_FILE),
        What::Console(_) => files::of_console(&h.part.name).map(|(c, _)| c.list_file()),
        _ => None,
    }).collect();
    let new: Vec<Have> = lists.into_iter().filter(|l| !all.iter().any(|h| h.part.name.strip_prefix("list/") == Some(l))).filter_map(have_list).collect();
    all.extend(new);
}

/// What these games run on, for a computer that may have no internet: with the lists, and without what is there (`has`).
pub fn needed_there(apps: &[App], has: &[String]) -> Vec<Have> {
    let mut all = all_needed(apps);
    all.retain(|h| !is_among(has, &h.part.name));
    add_lists(&mut all);
    all.retain(|h| !is_among(has, &h.part.name));
    all
}

/// Every one of them so that it can be offered: what has no file of its maker's here is packed, also where that file can't be
/// downloaded now. With what can't be had, for the other side to be told.
pub fn with_packed(ctx: &Ctx, all: Vec<Have>) -> (Vec<Have>, Vec<Part>) {
    let (mut out, mut not) = (Vec::new(), Vec::new());
    // (looked up only for one that would have to be downloaded)
    let mut online = None;
    for mut h in all {
        if ctx.cancelled() {
            break;
        }
        let listed = matches!(h.from, From::Listed(_));
        let far = listed || matches!(h.from, From::Tool);
        if far && !*online.get_or_insert_with(internet) {
            // (a test's files are here)
            let near = matches!(&h.from, From::Listed(e) if e.sources.iter().any(|s| s.starts_with('/')));
            if !near {
                h.from = if listed && can_pack(&h.part.name) { From::Packed } else { From::Nowhere };
            }
        }
        if matches!(h.from, From::Packed) {
            match pack(ctx, &h.part) {
                Ok((sum, f)) => {
                    h = Have { part: Part { size: len(&f), sha256: sum, packed: true, ..h.part }, from: From::Kept(f) };
                }
                Err(e) => {
                    eprintln!("pogue: {} can't be packed: {e}", h.part.name);
                    h.from = From::Nowhere;
                }
            }
        }
        if matches!(h.from, From::Nowhere) && is_optional(&h.part.name) {
            continue;
        }
        if matches!(h.from, From::Nowhere) || !is_sound(&h.part) {
            not.push(h.part);
        } else {
            out.push(h);
        }
    }
    (out, not)
}

/// Whether what is there of a console's part is as its maker made it: a player has patches of their own beside others.
fn is_only_the_makers(p: &crate::consoles::Part) -> bool {
    p.name == RUNTIME && p.given.is_none()
}

/// What a console can do without.
fn is_optional(name: &str) -> bool {
    files::of_console(name).is_some_and(|(c, part)| c.runner().parts().iter().any(|p| p.name == part && p.optional))
}

fn can_pack(name: &str) -> bool {
    match what(name) {
        What::Wine | What::DosBox | What::Runner => true,
        What::Console(_) => files::of_console(name).is_some_and(|(c, part)| c.runner().parts().iter().any(|p| p.name == part && is_only_the_makers(p))),
        _ => false,
    }
}

/// What is installed as an archive like its maker's, kept for the next one who needs it.
fn pack(ctx: &Ctx, p: &Part) -> Result<(String, PathBuf), String> {
    // (one at a time: another computer may ask for the same)
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let kept = format!("{}{}", given::PACKED, p.name);
    if let Some((k, f)) = given::of(&kept).filter(|(k, _)| k.version == p.version) {
        return Ok((k.sha256, f));
    }
    // the folder, and what it is called in the archive (as many folders deep as the archive's own)
    let (dir, inside) = match what(&p.name) {
        What::Wine => (Runtime::runner(RunnerKind::Main).root, WINE),
        What::DosBox => (setup::dosbox(), DOSBOX),
        What::Runner => (runners_part(p).and_then(|q| runners::place(q.name)).ok_or("it isn't here")?, "runner"),
        What::Console(_) => {
            let (c, part) = files::of_console(&p.name).ok_or("no such console")?;
            let q = c.runner().parts().iter().find(|q| q.name == part && is_only_the_makers(q)).ok_or("no such part")?;
            (c.dir().join(q.into), "")
        }
        _ => return Err("it can't be".into()),
    };
    // (nobody puts another one there meanwhile)
    let console = || files::of_console(&p.name).map(|(c, _)| c);
    let _still: Option<Box<dyn std::any::Any>> = match what(&p.name) {
        What::Runner => Some(Box::new(runners::alone()?)),
        What::Console(_) => console().and_then(|c| crate::util::alone_unless(c.source().key(), &|| ctx.cancelled()).ok()?).map(|l| Box::new(l) as _),
        _ => crate::util::alone_unless(if inside == DOSBOX { "dosbox-x" } else { "wine-pogue" }, &|| ctx.cancelled()).ok().flatten().map(|l| Box::new(l) as _),
    };
    if ctx.cancelled() {
        return Err("it was stopped".into());
    }
    let version = match what(&p.name) {
        What::Wine => Runtime::runner(RunnerKind::Main).installed_tag(),
        What::DosBox => setup::dosbox_version(),
        What::Runner => runners_part(p).and_then(|q| Installed::load(runners::dir()).parts.get(q.name).map(|i| i.version.clone())),
        _ => console().and_then(|c| Installed::load(c.dir()).parts.get(RUNTIME).map(|i| i.version.clone())),
    };
    if version.is_some_and(|v| v != p.version) {
        return Err("another one was put in place meanwhile".into());
    }
    if !dir.is_dir() || dir.is_symlink() {
        return Err(format!("{}: it isn't there", dir.display())); // not translated: for the log
    }
    ctx.step(t!("Getting: {what}", what = label(p)));
    let need = crate::sizes::folder_size(&dir);
    if downloads::free_space(&paths_of_given()).is_some_and(|free| free < need.saturating_add(1 << 30)) {
        return Err("there isn't room".into());
    }
    let out = given::dir().join(format!(".packed.{}", std::process::id()));
    std::fs::create_dir_all(given::dir()).map_err(|e| e.to_string())?;
    let r = (|| {
        let mut tar = std::process::Command::new("nice");
        // (nobody's name or number goes along)
        tar.args(["tar", "--sort=name", "--owner=0", "--group=0", "--numeric-owner", "-cf"]).arg(&out).arg("-C").arg(&dir);
        tar.args(["--anchored", "--no-wildcards", "--exclude=./user_settings.py"]);
        for link in leading_out(&dir) {
            tar.arg(std::ffi::OsString::from_iter(["--exclude=./".as_ref(), link.as_os_str()]));
        }
        if !inside.is_empty() {
            tar.arg(format!("--transform=flags=rh;s,^\\.,{inside},"));
        }
        ctx.run_ok(tar.arg("."), "tar")?;
        let sum = github::sha256_file(&out)?;
        given::keep(&kept, &p.version, &sum, &out);
        given::whole(&sum).map(|f| (sum, f)).ok_or_else(|| "it wasn't kept".to_string()) // not translated: for the log
    })();
    let _ = std::fs::remove_file(&out);
    r
}

/// The links in a folder that lead to something else on this computer, by their places in it. ("/" itself says nothing, and
/// is what a Wine prefix has as its Z:.)
fn leading_out(dir: &Path) -> Vec<PathBuf> {
    let (mut out, mut todo) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(at) = todo.pop() {
        for f in std::fs::read_dir(dir.join(&at)).into_iter().flatten().flatten() {
            let place = at.join(f.file_name());
            match f.file_type() {
                Ok(t) if t.is_dir() => todo.push(place),
                Ok(t) if t.is_symlink() => {
                    let to = std::fs::read_link(f.path()).unwrap_or_default();
                    let mut deep = at.iter().count();
                    let stays = to == Path::new("/") || to.components().all(|c| match c {
                        std::path::Component::Normal(_) => { deep += 1; true }
                        std::path::Component::ParentDir if deep > 0 => { deep -= 1; true }
                        c => c == std::path::Component::CurDir,
                    });
                    if !stays {
                        out.push(place);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// The folder what is kept lies in, or the first one above it that is there.
fn paths_of_given() -> PathBuf {
    let d = given::dir();
    d.ancestors().find(|a| a.is_dir()).map(Path::to_path_buf).unwrap_or(d)
}

/// The names of all that is in place here, for one who would send it.
pub fn in_place() -> Vec<String> {
    let mut out: Vec<String> = lines(&["--table".as_ref(), files::store().as_os_str()]).iter()
        .filter(|l| l.ends_with("\t1")).filter_map(|l| l.split('\t').next().map(String::from)).collect();
    let mut add = |yes: bool, name: String| if yes { out.push(name) };
    add(runtime::installed_kinds().into_iter().any(|k| k.complete()), WINE.into());
    add(Runtime::dosbox().is_some(), DOSBOX.into());
    add(!wine_list(false).is_empty(), LIST.into());
    add(knownapps::file().is_file(), KNOWN.into());
    add(crate::ui::cjk_download().is_file(), "font/cjk".into());
    if let Some(v) = setup::later_electron() {
        add(!v.is_empty(), ELECTRON.into());
    }
    for name in ["wine", "ge-proton", "steamrt4"] {
        add(runners::place(name).is_some(), format!("{}{name}", runners::PLACE));
    }
    add(runners::cache().join(runners::LIST_FILE).is_file(), format!("list/{}", runners::LIST_FILE));
    add(crate::android::list_at().is_file(), format!("list/{}", crate::android::LIST_FILE));
    for (e, _) in crate::android::parts_here() {
        add(true, format!("{}{}", crate::android::PLACE, e.name));
    }
    for c in Console::ALL {
        add(!c.list_here().is_empty(), format!("list/{}", c.list_file()));
        for p in c.runner().parts() {
            add(!lacks(c, p.name), c.named(p.name));
        }
    }
    add(!ps2::all_bios().is_empty(), OWN_PS2.into());
    add(Console::Ps3.has_program() && Console::Ps3.system_software().is_some(), OWN_PS3.into());
    for w in ["ps3-settings", "ps3-patches"] {
        add(crate::ps3::left_of_desk(w).is_some_and(|f| f.is_file()), format!("live/{w}"));
    }
    out
}

/// Whether something of this name is among those (`in_place`).
pub fn is_among(here: &[String], name: &str) -> bool {
    here.iter().any(|h| h == name) || name.starts_with(OWN_PS2) && here.iter().any(|h| h == OWN_PS2)
}

/// Things that are taken together, for the player to choose: what they are, and all there is of it.
pub struct Group {
    pub label: String,
    pub things: Vec<Thing>,
}

pub fn groups(all: &[Thing]) -> Vec<Group> {
    let as_part = |t: &Thing| Part { name: t.name.clone(), ..Default::default() };
    let mut sorted: Vec<&Thing> = all.iter().filter(|t| !is_a_list(&as_part(t))).collect();
    sorted.sort_by_key(|t| what(&t.name));
    let mut out: Vec<Group> = Vec::new();
    for t in sorted {
        // (what the first setup downloads goes with wine-pogue, which puts it in place)
        let label = if what(&t.name) == What::Runtime { label(&Part { name: WINE.into(), ..Default::default() }) } else { label(&as_part(t)) };
        match out.iter_mut().find(|g| g.label == label) {
            Some(g) => g.things.push(t.clone()),
            None => out.push(Group { label, things: vec![t.clone()] }),
        }
    }
    out
}

/// What has to come too, so that these can be put in place here.
pub fn with_what_they_need(names: &mut Vec<String>, all: &[Thing], here: &[String]) {
    let mut more: BTreeSet<String> = BTreeSet::new();
    for n in names.iter() {
        match what(n) {
            What::Runtime | What::Electron => { more.insert(WINE.into()); }
            What::Console(_) => more.extend(files::of_console(n).map(|(c, _)| c.named(RUNTIME))),
            What::Own if n == OWN_PS3 => { more.insert(Console::Ps3.named(RUNTIME)); }
            What::Own => more.extend(all.iter().filter(|t| t.name.starts_with("ps2/")).map(|t| t.name.clone())),
            What::Live => { more.insert(Console::Ps3.named(RUNTIME)); }
            _ => {}
        }
    }
    names.extend(more.into_iter().filter(|m| all.iter().any(|t| t.can && t.name == *m) && !is_among(here, m)));
    names.sort();
    names.dedup();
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
            let (e, about) = (Entry { name: p.name.clone(), version: p.version.clone(), sha256: p.sha256.clone(), sources: vec![url.clone()], inside: crate::downloads::Inside::Unknown }, p.size.max(1));
            downloads::fetch(ctx, &e, &given::dir(), false, &mut |n| ctx.progress(Some((n as f32 / about as f32).min(1.0))))?;
        }
        From::Listed(e) => {
            let about = p.size.max(1);
            let testing = e.sources.iter().any(|s| !s.starts_with("https://"));
            downloads::fetch(ctx, e, &given::dir(), testing, &mut |n| ctx.progress(Some((n as f32 / about as f32).min(1.0))))?;
        }
        From::Tool => {
            use super::source::taking::{Else, Round};
            let mut round = Round::ask(std::slice::from_ref(&p.sha256));
            let near = downloads::fetch_near(&mut round, &p.sha256, &given::dir(), Else::Internet, &|| ctx.cancelled(), &mut |_| {}).is_ok();
            let _ = near || std::fs::remove_file(given::dir().join(format!("{}.part", p.sha256))).is_ok();
            near.then_some(()).or_else(|| files::helper(&["--get".as_ref(), p.name.as_ref()]).filter(|o| o.status.success()).map(|_| ())).ok_or("it can't be downloaded")?;
        }
        From::Packed | From::Nowhere => {}
    }
    if matches!(from, From::Packed | From::Nowhere) {
        return Err("it can't be had".into());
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
    /// Without those that can't be checked.
    pub fn without_unchecked(mut self) -> Vec<Part> {
        self.take.retain(|p| !self.unchecked.contains(&p.sha256));
        self.take
    }
}

pub fn names(parts: &[Part]) -> String {
    // (the known games' name says already that they have pictures)
    let known = parts.iter().any(|p| what(&p.name) == What::Known);
    let all: Vec<Part> = parts.iter().filter(|p| !known || what(&p.name) != What::Art).cloned().collect();
    shown(&all).into_iter().map(|(n, _)| n).collect::<Vec<_>>().join(", ")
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
    sift_for(offered, Some(games))
}

/// The same with what the player chose without a game (`games`: None).
pub fn sift_for(offered: Vec<Part>, games: Option<&[(String, Option<Console>)]>) -> Sifted {
    let mut out = Sifted::default();
    let (all, games) = (games.is_none(), games.unwrap_or_default());
    let wine_games = all || games.iter().any(|(k, _)| k != "console");
    let of_console = |c: Console| all || games.iter().any(|g| g.1 == Some(c));
    let mut lists = Lists::default();
    let has_wine = runtime::installed_kinds().into_iter().any(|k| k.complete());
    let mut seen = std::collections::HashSet::new();
    for mut p in offered.into_iter().take(if all { MOST_THINGS } else { MOST }) {
        p.title = super::clean_name(&p.title);
        // (each once: looking one up may ask the internet)
        if !seen.insert((p.name.clone(), p.arch.clone(), p.sha256.clone())) || !is_sound(&p) || !p.arch.is_empty() && p.arch != Arch::HERE.name() || out.take.iter().any(|o| o.name == p.name || o.sha256 == p.sha256) {
            continue;
        }
        let verdict = match what(&p.name) {
            // (its maker's own is to be had)
            _ if p.packed && lists.online() => Verdict::Another,
            _ if p.packed && !can_pack(&p.name) => Verdict::NoUse,
            What::List if p.name != LIST && p.size <= files::LARGEST_LIST => lists.list(&p, all, &of_console),
            What::List | What::Wine | What::DosBox | What::Runtime | What::Runner if !wine_games => Verdict::NoUse,
            What::List if p.name != LIST || p.size > files::LARGEST_LIST => Verdict::NoUse,
            What::List => if lists.wine().is_empty() { Verdict::Unknown } else { Verdict::NoUse },
            What::Wine if has_wine => Verdict::NoUse,
            What::Wine => {
                let tag = p.version.clone();
                match lists.ask(move || runtime::published(&tag)) {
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
                let Some((c, part)) = files::of_console(&p.name).filter(|(c, _)| of_console(*c)) else { continue };
                if lacks(c, part) { lists.console(c, part, &p) } else { Verdict::NoUse }
            }
            What::Own if p.name == OWN_PS3 => {
                let c = Console::Ps3;
                if of_console(c) && c.unsupported().is_none() && c.system_software().is_none() { Verdict::Listed } else { Verdict::NoUse }
            }
            What::Electron => {
                let newer = all && setup::later_electron().is_none_or(|v| github::newer(&p.version, &v));
                if newer { lists.electron(&p) } else { Verdict::NoUse }
            }
            What::Live if all && p.size <= crate::ps3::MOST => {
                let new = p.name.split_once('/').and_then(|(_, w)| crate::ps3::left_of_desk(w)).is_some_and(|f| !f.is_file()) && crate::ps3::advice_from().is_none();
                if new { Verdict::Unknown } else { Verdict::NoUse }
            }
            What::Android if all => lists.android(&p),
            What::Font if all && p.sha256 == crate::ui::CJK_SHA256 && !crate::ui::cjk_download().is_file() => Verdict::Listed,
            What::Known if all && p.size <= files::LARGEST_LIST && !knownapps::file().is_file() => {
                lists.known_comes = true;
                Verdict::Unknown
            }
            What::Live | What::Android | What::Font | What::Known => Verdict::NoUse,
            What::Art if lists.known_comes && p.size <= 16 << 20 => if knownapps::picture_at(&p.sha256).is_file() { Verdict::NoUse } else { Verdict::Unknown },
            What::Own => {
                let wanted = p.name.split('/').count() == 3 && p.name.starts_with(OWN_PS2) && p.size <= 16 << 20
                    && of_console(Console::Ps2) && ps2::all_bios().is_empty();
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
    // (nothing is asked for lists alone)
    let only_lists = out.take.iter().filter(|p| out.unchecked.contains(&p.sha256)).all(is_a_list);
    if only_lists {
        let unchecked = std::mem::take(&mut out.unchecked);
        out.take.retain(|p| !unchecked.contains(&p.sha256));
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
        What::Android => crate::android::is_here(&p.sha256),
        What::Font => crate::ui::cjk_download().is_file(),
        What::Electron => setup::later_electron().is_some_and(|v| !github::newer(&p.version, &v)),
        What::List | What::Own | What::Live | What::Known => false,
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
    android: Option<bool>,
    online: Option<bool>,
    /// Nothing answered in time: the internet isn't waited for again.
    silent: bool,
    /// The list of the known games comes along: pictures are compared with it once it is here.
    known_comes: bool,
}

fn same(sum: Option<&str>, p: &Part) -> Verdict {
    match sum {
        Some(s) if s == p.sha256 => Verdict::Listed,
        Some(_) => Verdict::Another,
        None => Verdict::Unknown,
    }
}

impl Lists {
    fn ask<T: Send + 'static>(&mut self, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let r = if self.silent { None } else { within(f) };
        self.silent |= r.is_none();
        r
    }
    fn online(&mut self) -> bool {
        *self.online.get_or_insert_with(internet)
    }
    /// One that is here stays: only the internet brings another.
    fn list(&mut self, p: &Part, all: bool, of_console: &dyn Fn(Console) -> bool) -> Verdict {
        let Some(at) = p.name.strip_prefix("list/").and_then(files::list_at) else { return Verdict::NoUse };
        let file = p.name.strip_prefix("list/").unwrap_or_default();
        let wanted = match Console::ALL.into_iter().find(|c| c.list_file() == file) {
            Some(c) => {
                let wanted = of_console(c);
                if wanted {
                    self.console_list(c);
                }
                wanted
            }
            None if file == runners::LIST_FILE => {
                self.runners_list();
                true
            }
            None => {
                if all {
                    self.android_list();
                }
                all
            }
        };
        if wanted && !at.is_file() { Verdict::Unknown } else { Verdict::NoUse }
    }
    fn wine(&mut self) -> &[Entry] {
        if self.wine.is_none() {
            self.wine = Some(self.ask(|| wine_list(true)).unwrap_or_else(|| wine_list(false)));
        }
        self.wine.as_deref().unwrap_or_default()
    }
    fn electron(&mut self, p: &Part) -> Verdict {
        let of: Vec<&str> = self.wine().iter().filter(|e| e.name == "electron/x64").map(|e| e.sha256.as_str()).collect();
        if of.is_empty() { Verdict::Unknown } else if of.contains(&p.sha256.as_str()) { Verdict::Listed } else { Verdict::Another }
    }
    fn android_list(&mut self) -> bool {
        if self.android.is_none() {
            self.android = Some(self.ask(crate::android::look_up).unwrap_or(false));
        }
        self.android == Some(true)
    }
    fn android(&mut self, p: &Part) -> Verdict {
        if crate::android::is_here(&p.sha256) || crate::android::installed() {
            return Verdict::NoUse;
        }
        self.android_list();
        match crate::android::knows(&p.sha256) {
            true => Verdict::Listed,
            false if crate::android::list_at().is_file() => Verdict::Another,
            false => Verdict::Unknown,
        }
    }
    fn runners_list(&mut self) -> bool {
        if self.runners.is_none() {
            self.runners = Some(self.ask(runners::online_list).is_some_and(|l| l.is_ok()));
        }
        self.runners == Some(true)
    }
    fn console_list(&mut self, c: Console) -> &[Entry] {
        if !self.consoles.iter().any(|(k, _)| *k == c) {
            let list = self.ask(move || c.online_list()).and_then(Result::ok).flatten().unwrap_or_else(|| c.list_here());
            self.consoles.push((c, list));
        }
        self.consoles.iter().find(|(k, _)| *k == c).map(|(_, l)| l.as_slice()).unwrap_or_default()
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
        let asked = self.runners_list();
        match runners::knows(name, &p.sha256) {
            true => Verdict::Listed,
            false if asked => Verdict::Another,
            false => Verdict::Unknown,
        }
    }
    fn console(&mut self, c: Console, part: &str, p: &Part) -> Verdict {
        let list = self.console_list(c);
        let sum = list.iter().find(|e| e.name == part).map(|e| e.sha256.as_str());
        if sum.is_none() && !list.is_empty() { Verdict::Another } else { same(sum, p) }
    }
    fn art(&mut self) -> &std::collections::HashSet<String> {
        self.art.get_or_insert_with(knownapps::pictures)
    }
}

/// wine-pogue's list of downloads, got anew when it is a day old.
fn wine_list(online: bool) -> Vec<Entry> {
    wine_list_for("999", online)
}

/// The same for one wine-pogue release, by its number: as win16rt and uwptool.py read it.
fn wine_list_for(pogue: &str, online: bool) -> Vec<Entry> {
    let Some(at) = files::list_at("downloads.txt") else { return Vec::new() };
    // (a test's files aren't at https addresses)
    let testing = cfg!(debug_assertions) && std::env::var_os("POGUE_TEST_GITHUB").is_some();
    let read = || std::fs::read_to_string(&at).map(|t| downloads::parse(&t, pogue, testing)).unwrap_or_default();
    let fresh = at.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a < Duration::from_secs(86400));
    if online && !(fresh && !read().is_empty()) {
        let own = std::env::var("WINE_POGUE_DOWNLOADS_URL").ok().filter(|u| !u.is_empty());
        let urls: Vec<&str> = own.as_deref().map_or(LIST_URLS.to_vec(), |u| vec![u]);
        // (both are the same list, and the signed one has it once)
        let text = if own.is_none() && signed::rules() { signed::list(LIST_URLS[0]).ok().flatten() } else { urls.iter().find_map(|u| github::fetch_text(u).ok()) };
        if let Some(text) = text.filter(|t| !downloads::parse(t, "999", false).is_empty()) {
            let _ = std::fs::create_dir_all(at.parent().unwrap_or(Path::new("/"))).and_then(|()| util::write_atomic(&at, text.as_bytes()));
        }
    }
    read()
}

/// The DOSBox-X its newest list names for the wine-pogue that is here.
pub fn listed_dosbox() -> Option<Entry> {
    let tag = Runtime::runner(RunnerKind::Main).wine_version().unwrap_or_default();
    wine_list_for(github::pogue_number(&tag), true).into_iter().find(|e| e.name == DOSBOX)
}

/// What wine-pogue would download for itself now, its DOSBox-X and a newer Electron, as its newest list says.
pub fn lacking_runtimes() -> Vec<Part> {
    let list = wine_list(true);
    files::look_again();
    let part = |name: &str, version: &str, sha256: &str| Part { name: name.into(), version: version.into(), sha256: sha256.into(), arch: Arch::HERE.name().into(), ..Part::default() };
    let mut out: Vec<Part> = lines(&["--table".as_ref(), files::store().as_os_str()]).iter().filter_map(|l| match l.split('\t').collect::<Vec<_>>()[..] {
        [name, version, sum, "0"] => Some(part(name, version, sum)),
        _ => None,
    }).collect();
    if let Some(e) = list.iter().find(|e| e.name == DOSBOX && Runtime::dosbox().is_none()) {
        out.push(part(DOSBOX, &e.version, &e.sha256));
    }
    let electron = (Arch::HERE == Arch::X86_64).then(|| list.iter().filter(|e| e.name == "electron/x64").reduce(|a, b| if github::newer(&b.version, &a.version) { b } else { a })).flatten();
    if let Some(e) = electron.filter(|e| setup::electron_version(&Runtime::runner(RunnerKind::Main)).is_none_or(|v| github::newer(&e.version, &v))) {
        out.push(part(ELECTRON, &e.version, &e.sha256));
    }
    out.retain(is_sound);
    out
}

/// What is in the lists here and isn't needed until a game asks for it: the other runners, letters, the known games' pictures.
pub fn lacking() -> Vec<Part> {
    let mut out = Vec::new();
    if runners::exist_here() {
        for e in runners::list_here().into_iter().filter(|e| runners::part(&e.name).is_some() && runners::place(&e.name).is_none()) {
            out.push(Part { name: format!("{}{}", runners::PLACE, e.name), version: e.version, sha256: e.sha256, arch: Arch::HERE.name().into(), ..Part::default() });
        }
    }
    if !crate::ui::cjk_download().is_file() {
        out.push(Part { name: "font/cjk".into(), version: "1".into(), sha256: crate::ui::CJK_SHA256.into(), ..Part::default() });
    }
    // (with the internet each comes with its game)
    if !internet() {
        let art = knownapps::pictures().into_iter().filter(|s| !knownapps::picture_at(s).is_file());
        out.extend(art.map(|s| Part { name: format!("art/{s}"), sha256: s, ..Part::default() }));
    }
    out.retain(is_sound);
    out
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
    let (mut own, mut own_ps3, mut android) = (Vec::new(), None, false);
    let mut of_consoles: Vec<(Console, Vec<(Entry, PathBuf, bool)>)> = Vec::new();
    for p in all {
        let file = dir.join(&p.sha256);
        if !github::sha256_file(&file).is_ok_and(|s| s == p.sha256) {
            warn(t!("This didn't arrive right: {what}", what = label(p)));
            continue;
        }
        let done = match what(&p.name) {
            What::Own if p.name == OWN_PS3 => {
                own_ps3 = Some(file);
                continue;
            }
            What::Own => {
                own.push((p, file));
                continue;
            }
            // (once there is a program that reads it)
            What::Live => continue,
            What::Console(_) => {
                if let Some((c, part)) = files::of_console(&p.name).filter(|(c, part)| lacks(*c, part)) {
                    let e = Entry { name: part.into(), version: p.version.clone(), sha256: p.sha256.clone(), sources: Vec::new(), inside: crate::downloads::Inside::Unknown };
                    match of_consoles.iter_mut().find(|(k, _)| *k == c) {
                        Some((_, l)) => l.push((e, file, p.packed)),
                        None => of_consoles.push((c, vec![(e, file, p.packed)])),
                    }
                }
                continue;
            }
            w => {
                ctx.step(t!("Putting in place: {what}", what = label(p)));
                android |= w == What::Android;
                // (what another Pogue packed isn't its maker's file: large, and no use to others)
                if p.packed { given::from_desk(|| put_one(ctx, w, p, &file)) } else { put_one(ctx, w, p, &file) }
            }
        };
        if let Err(e) = done {
            warn(t!("This couldn't be put in place: {what} ({error})", what = label(p), error = e));
        }
    }
    for (c, list) in of_consoles {
        ctx.step(t!("Putting in place: {what}", what = t!("What {console} games run on", console = c.name())));
        let laid = std::fs::create_dir_all(c.cache()).map_err(|e| e.to_string())
            .and_then(|()| list.iter().try_for_each(|(e, f, _)| crate::consoles::move_in(f, &c.cache().join(&e.sha256))));
        let packed: Vec<String> = list.iter().filter(|l| l.2).map(|l| c.named(&l.0.name)).collect();
        let entries: Vec<Entry> = list.into_iter().map(|(e, ..)| e).collect();
        if let Err(e) = laid.and_then(|()| c.put_in_place(ctx, &entries, false)) {
            warn(t!("This couldn't be put in place: {what} ({error})", what = t!("What {console} games run on", console = c.name()), error = e));
        }
        packed.iter().for_each(|n| given::forget(n));
    }
    if let Some(f) = own_ps3 {
        if let Err(e) = put_firmware(ctx, &f) {
            warn(t!("This couldn't be put in place: {what} ({error})", what = t!("The {console}'s own software", console = Console::Ps3.name()), error = e));
        }
    }
    for p in parts.iter().filter(|p| what(&p.name) == What::Live && dir.join(&p.sha256).is_file()) {
        // (it is looked up again when there is internet)
        if let Err(e) = laid(p, &dir.join(&p.sha256)) {
            ctx.line(format!("{}: {e}", p.name));
        }
    }
    // (each of its files lies ready: unpacked once all are there)
    if android && crate::android::all_there() && !crate::android::installed() && crate::android::unsupported().is_none() {
        if let Err(e) = crate::android::set_up(ctx) {
            warn(t!("This couldn't be put in place: {what} ({error})", what = t!("What Android games run on"), error = e));
        }
    }
    if !own.is_empty() && ps2::all_bios().is_empty() {
        if let Err(e) = put_bios(ctx, &own) {
            warn(t!("This couldn't be put in place: {what} ({error})", what = t!("The PlayStation 2's BIOS"), error = e));
        }
    }
    not
}

/// Where arcade/files.rs puts it.
fn laid(p: &Part, file: &Path) -> Result<(), String> {
    use pogue_arcade_protocol::{files::Put, message::{FileKind, SharedFile}};
    let f = SharedFile { sha256: p.sha256.clone(), size: len(file), name: p.name.clone(), version: p.version.clone(), kind: FileKind::Published };
    match files::take(&f, file) {
        Put::Done => Ok(()),
        Put::NoRoom => Err(t!("there isn't enough room").into()),
        Put::Later => Err("something else has to come first".into()),
        Put::Wrong(e) | Put::Failed(e) => Err(e),
    }
}

/// A PlayStation 3's own software, looked at by the console's runner.
fn put_firmware(ctx: &Ctx, file: &Path) -> Result<(), String> {
    let c = Console::Ps3;
    if !c.has_program() {
        return Err(t!("what {console} games run on isn't here", console = c.name()));
    }
    if crate::consoles::detect::look(file) != crate::consoles::detect::Seen::Firmware {
        return Err(t!("the file isn't what it should be").into());
    }
    c.runner().take(ctx, c, file).unwrap_or_else(|| Err(t!("the file isn't what it should be").into())).map(|_| ())
}

fn put_one(ctx: &Ctx, w: What, p: &Part, file: &Path) -> Result<(), String> {
    let copy = |to: PathBuf| {
        std::fs::create_dir_all(to.parent().unwrap_or(Path::new("/"))).and_then(|()| std::fs::copy(file, &to)).map(|_| ()).map_err(|e| format!("{}: {e}", to.display())) // not translated: a path and the system's error
    };
    match w {
        What::List if p.name != LIST => {
            // (one that is here stays)
            if p.name.strip_prefix("list/").and_then(files::list_at).is_some_and(|f| !f.is_file()) {
                laid(p, file)?;
            }
        }
        What::Font | What::Android => laid(p, file)?,
        What::Known => {
            if !knownapps::file().is_file() {
                knownapps::take(&std::fs::read(file).map_err(|e| e.to_string())?)?;
            }
        }
        What::Electron => {
            let rt = Runtime::runner(RunnerKind::Main);
            setup::install_electron(&rt, &p.version, file)?;
            given::keep(&p.name, &p.version, &p.sha256, file);
        }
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
                let e = Entry { name: part.name.into(), version: p.version.clone(), sha256: p.sha256.clone(), sources: Vec::new(), inside: crate::downloads::Inside::Unknown };
                runners::put(ctx, &e, file)?;
                given::keep(&p.name, &p.version, &p.sha256, file);
            }
        }
        What::Art => {
            let mut head = [0; 8];
            let read = std::fs::File::open(file).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head));
            // (one that came without a list to compare it with belongs to the list that came with it)
            if read.is_ok() && knownapps::is_picture(&head) && knownapps::pictures().contains(&p.sha256) {
                copy(knownapps::picture_at(&p.sha256))?;
            }
        }
        What::Console(_) | What::Own | What::Live => {}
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

    fn thing(name: &str) -> Thing {
        Thing { name: name.into(), size: 10, can: true, title: String::new() }
    }

    /// Lists aren't shown, and what the first setup downloads is one with wine-pogue.
    #[test]
    fn things_are_shown_by_kind() {
        let g = groups(&["psp/runtime", "list/downloads_psp.txt", "framework/A/x64", "wine-pogue", "runner/ge-proton", "runner/steamrt4"].map(thing));
        let all: Vec<Vec<&str>> = g.iter().map(|g| g.things.iter().map(|t| t.name.as_str()).collect()).collect();
        assert!(!all.concat().contains(&"list/downloads_psp.txt"));
        assert_eq!((all.len(), all.concat().len()), (3, 5), "{all:?}");
        assert!(g.iter().any(|g| g.label == "What Windows games run on" && g.things.len() == 2));
        assert!(g.iter().any(|g| g.label == "GE-Proton" && g.things.len() == 2));
    }

    #[test]
    fn what_is_needed_first_comes_too() {
        let all = ["wine-pogue", "framework/A/x64", "ps2/runtime"].map(thing);
        let with = |name: &str, all: &[Thing], here: &[&str]| {
            let mut names = vec![name.to_string()];
            with_what_they_need(&mut names, all, &here.iter().map(|h| h.to_string()).collect::<Vec<_>>());
            names
        };
        assert_eq!(with("framework/A/x64", &all, &[]), ["framework/A/x64", "wine-pogue"]);
        // not what is here, nor what can't come
        assert_eq!(with("framework/A/x64", &all, &["wine-pogue"]), ["framework/A/x64"]);
        assert_eq!(with("framework/A/x64", &[Thing { can: false, ..thing("wine-pogue") }], &[]), ["framework/A/x64"]);
        assert_eq!(with("own/ps2/bios.bin", &all, &[]), ["own/ps2/bios.bin", "ps2/runtime"]);
    }

    #[test]
    fn pictures_are_named_once() {
        assert_eq!(names(&[part("knownapps"), part("art/1.png")]), "Names and pictures of known games");
        assert_eq!(names(&[part("art/1.png")]), "Pictures");
    }

    #[test]
    fn links_that_lead_away_stay_here() {
        let dir = std::env::temp_dir().join(format!("pogue-links-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        for (to, at) in [("../c", "a/b/in"), ("../../..", "a/b/out"), ("/etc/passwd", "a/file"), ("/", "z"), ("b/../../a", "a/round"), ("..", "up")] {
            std::os::unix::fs::symlink(to, dir.join(at)).unwrap();
        }
        let mut out = leading_out(&dir);
        out.sort();
        assert_eq!(out, ["a/b/out", "a/file", "up"].map(PathBuf::from));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Only what is installed as it came can be packed again: a player has patches of their own beside others.
    #[test]
    fn only_programs_are_packed_again() {
        assert!(["wine-pogue", "psp/runtime", "ps2/runtime"].into_iter().all(can_pack));
        assert!(!["own/ps2/bios.bin", "framework/A/x64", "list/downloads_psp.txt", "ps2/patches", "xbox360/patches", "ps3/patches", "ps3/firmware"].into_iter().any(can_pack));
    }
}
