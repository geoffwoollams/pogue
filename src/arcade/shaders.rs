//! Shaders that games made, shared between the computers of one owner whose graphics cards and drivers are the same: the desk collects
//! them at some, and gives them to all that they fit (the protocol crate's shaders.rs). A visitor's session starts without anything,
//! so without this every visitor waits for the same shaders again, also at the same computer.
//!
//! What there is for a game is laid into the session's folder before it starts, and the drivers are told to look there. When the
//! session is over, and the desk wants that of this computer, what the game made there is kept. A game can't write to what is shared
//! (layer.rs): its `--run` process keeps a note on it in the session's folder, and the library looks at them. Nothing here may stop a
//! game: whatever goes wrong, it starts without.
use super::{dir, held};
use crate::consoles::{read_json, write_json, Console};
use crate::others::Source;
use crate::settings::Settings;
use crate::wingames::{self, Runner};
use crate::{runners, runtime::Runtime};
use pogue_arcade_protocol::files::{Look, Put};
use pogue_arcade_protocol::message::SharedFile;
use pogue_arcade_protocol::shaders::{fits, Cards, Fitting, Kind, Pack, Shades, Shading};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(super) fn folder() -> PathBuf {
    dir().join("shaders")
}
pub(super) fn shades() -> Option<Shades> {
    Shades::open(&folder()).map_err(|e| eprintln!("pogue: arcade mode: shaders: {e}")).ok()
}

// --------------------------------------------------------------------------------------------- which graphics card it is

/// A graphics card as its driver tells it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
struct Card {
    name: String,
    driver: String,
    /// All that has to be the same.
    is: Vec<String>,
}

/// What was found, and how the drivers' files were then.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
struct Found {
    files: String,
    cards: Vec<Card>,
}

fn found_file() -> PathBuf {
    folder().join("cards.json")
}
/// Tests: a file that says what the card is, "name|driver", in place of asking the drivers.
fn pretended() -> Option<String> {
    let f = std::env::var_os("POGUE_TEST_CARD")?;
    Some(std::fs::read_to_string(f).unwrap_or_default().trim().to_string())
}

/// Changes with every update of a graphics driver, and with the cards: cheap to look at again and again.
fn files() -> String {
    use std::os::unix::fs::MetadataExt;
    if let Some(p) = pretended() {
        return p;
    }
    let mut all = Vec::new();
    for d in ["/usr/share/vulkan/icd.d", "/usr/local/share/vulkan/icd.d", "/etc/vulkan/icd.d", "/usr/lib/x86_64-linux-gnu/GL/vulkan/icd.d", "/usr/lib/aarch64-linux-gnu/GL/vulkan/icd.d"] {
        for f in std::fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path()) {
            let library = std::fs::read(&f).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| Some(v["ICD"]["library_path"].as_str()?.to_string()));
            // (one without a folder is in one of the system's)
            let library = library.map(PathBuf::from).into_iter().flat_map(|l| {
                let dirs = ["/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu", "/usr/lib64", "/usr/lib", "/lib64"];
                if l.is_absolute() { vec![l] } else { dirs.iter().map(|d| Path::new(d).join(&l)).collect() }
            });
            // (when it was put there: the time a package gives it may be the same as before)
            for p in std::iter::once(f).chain(library) {
                all.extend(p.metadata().map(|m| format!("{} {} {} {}", p.display(), m.ino(), m.len(), m.ctime())));
            }
        }
    }
    all.extend(std::fs::read_to_string("/proc/driver/nvidia/version"));
    let mut cards: Vec<String> = std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten()
        .filter(|f| f.file_name().to_string_lossy().starts_with("renderD"))
        .map(|f| ["vendor", "device"].map(|n| std::fs::read_to_string(f.path().join("device").join(n)).unwrap_or_default()).concat()).collect();
    cards.sort();
    all.sort();
    all.extend(cards);
    fits(&all.iter().map(String::as_str).collect::<Vec<_>>())
}

/// The driver is asked in a process of its own: a broken one may crash or hang.
fn ask() -> Vec<Card> {
    if let Some(p) = pretended() {
        let (name, driver) = p.split_once('|').unwrap_or((&p, ""));
        return if p.is_empty() { vec![] } else { vec![Card { name: name.into(), driver: driver.into(), is: vec![p.clone()] }] };
    }
    let Some(exe) = crate::selfinstall::exe_path() else { return vec![] };
    let child = Command::new(exe).arg("--graphics-cards").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = child else { return vec![] };
    let until = Instant::now() + Duration::from_secs(20);
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() > until {
            let _ = child.kill();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut said = String::new();
    child.stdout.take().iter_mut().for_each(|o| { let _ = std::io::Read::read_to_string(o, &mut said); });
    said.lines().last().and_then(|l| serde_json::from_str(l).ok()).unwrap_or_default()
}

/// The cards as they are now. While nothing changed they aren't asked again.
fn found() -> Option<Found> {
    static LAST: Mutex<Option<(Instant, Found)>> = Mutex::new(None);
    let files = files();
    let mut last = held(&LAST);
    // (a driver that said nothing may only have to wait for the computer to be started again)
    let good = last.as_ref().is_some_and(|(at, f)| f.files == files && (!f.cards.is_empty() || at.elapsed() < Duration::from_secs(300)));
    if !good {
        let f = Found { cards: ask(), files };
        if let Err(e) = write_json(&found_file(), &f) {
            eprintln!("pogue: arcade mode: shaders: {e}");
        }
        *last = Some((Instant::now(), f));
    }
    last.as_ref().map(|l| l.1.clone()).filter(|f| !f.cards.is_empty())
}

fn kind_of(f: &Found) -> Kind {
    let join = |of: &dyn Fn(&Card) -> String| {
        let mut all: Vec<String> = f.cards.iter().map(of).collect();
        all.dedup();
        all.join(" + ")
    };
    let is: Vec<&str> = std::iter::once(std::env::consts::ARCH).chain(f.cards.iter().flat_map(|c| c.is.iter().map(String::as_str))).collect();
    Kind { id: fits(&is), card: join(&|c| c.name.clone()), driver: join(&|c| c.driver.clone()) }
}

/// For the process that asks the drivers: what they say, on one line.
pub fn print_cards() -> i32 {
    println!("{}", serde_json::to_string(&vulkan::cards().unwrap_or_default()).unwrap_or_default());
    0
}

/// As much of Vulkan as it takes to ask which cards there are.
mod vulkan {
    use super::*;

    #[repr(C)]
    struct AppInfo {
        kind: u32,
        next: *const c_void,
        name: *const c_char,
        version: u32,
        engine: *const c_char,
        engine_version: u32,
        api: u32,
    }
    #[repr(C)]
    struct Create {
        kind: u32,
        next: *const c_void,
        flags: u32,
        app: *const AppInfo,
        layers: u32,
        layer_names: *const *const c_char,
        extensions: u32,
        extension_names: *const *const c_char,
    }
    #[repr(C)]
    struct Driver {
        kind: u32,
        next: *mut c_void,
        id: u32,
        name: [u8; 256],
        info: [u8; 256],
        conformance: [u8; 4],
    }
    #[repr(C)]
    struct Properties {
        kind: u32,
        next: *mut c_void,
        api: u32,
        driver: u32,
        vendor: u32,
        device: u32,
        device_type: u32,
        name: [u8; 256],
        cache: [u8; 16],
        /// The limits and what follows them.
        rest: [u64; 256],
    }
    const API_1_2: u32 = (1 << 22) | (2 << 12);
    const CPU: u32 = 4;
    const NVIDIA: u32 = 4;
    type Handle = *mut c_void;

    fn text(b: &[u8]) -> String {
        CStr::from_bytes_until_nul(b).map(|s| s.to_string_lossy().trim().to_string()).unwrap_or_default()
    }

    pub fn cards() -> Option<Vec<Card>> {
        // SAFETY: the calls and their structures are those of Vulkan 1.2, and everything they are given lives until they return
        unsafe {
            let lib = [c"libvulkan.so.1", c"libvulkan.so"].iter().map(|n| libc::dlopen(n.as_ptr(), libc::RTLD_NOW)).find(|l| !l.is_null())?;
            let get = |n: &str| Some(libc::dlsym(lib, CString::new(n).ok()?.as_ptr())).filter(|p| !p.is_null());
            let create: extern "C" fn(*const Create, *const c_void, *mut Handle) -> i32 = std::mem::transmute(get("vkCreateInstance")?);
            let list: extern "C" fn(Handle, *mut u32, *mut Handle) -> i32 = std::mem::transmute(get("vkEnumeratePhysicalDevices")?);
            let ask: extern "C" fn(Handle, *mut Properties) = std::mem::transmute(get("vkGetPhysicalDeviceProperties2")?);
            let app = AppInfo { kind: 0, next: std::ptr::null(), name: c"pogue".as_ptr(), version: 1, engine: std::ptr::null(), engine_version: 0, api: API_1_2 };
            let info = Create { kind: 1, next: std::ptr::null(), flags: 0, app: &app, layers: 0, layer_names: std::ptr::null(), extensions: 0, extension_names: std::ptr::null() };
            let mut instance: Handle = std::ptr::null_mut();
            if create(&info, std::ptr::null(), &mut instance) != 0 {
                return None;
            }
            let mut n = 0;
            if list(instance, &mut n, std::ptr::null_mut()) != 0 {
                return None;
            }
            let mut all = vec![std::ptr::null_mut(); n as usize];
            if list(instance, &mut n, all.as_mut_ptr()) < 0 {
                return None;
            }
            all.truncate(n as usize);
            let mut cards: Vec<Card> = all.into_iter().filter_map(|d| {
                let mut driver = Driver { kind: 1_000_196_000, next: std::ptr::null_mut(), id: 0, name: [0; 256], info: [0; 256], conformance: [0; 4] };
                let mut p: Box<Properties> = Box::new(std::mem::zeroed());
                (p.kind, p.next) = (1_000_059_001, (&mut driver as *mut Driver).cast());
                ask(d, &mut *p);
                if p.device_type == CPU {
                    return None;
                }
                let (made_by, info) = (text(&driver.name), text(&driver.info));
                let mut is = vec![format!("{:x}:{:x}", p.vendor, p.device), driver.id.to_string(), p.driver.to_string(), info.clone()];
                // (Mesa's tells one build of the same version from another. NVIDIA's version is one build)
                if driver.id != NVIDIA {
                    is.push(p.cache.iter().map(|b| format!("{b:02x}")).collect());
                }
                let driver = if info.is_empty() { made_by } else if info.contains("Mesa") || made_by.is_empty() { info } else { format!("{made_by} {info}") };
                Some(Card { name: text(&p.name), driver, is })
            }).collect();
            cards.sort_by(|a, b| a.is.cmp(&b.is));
            Some(cards)
        }
    }
}

// ----------------------------------------------------------------------------------------------------- what fits a game

/// What a game runs on, with its version: something else may read another's shaders wrongly, or not at all. None: it isn't here.
fn runs_on(id: &str) -> Option<String> {
    let native = id.split_once(':').map_or("", |i| i.1);
    match crate::others::source_of(id) {
        None => {
            let app = crate::run_mode::quick_app(id)?;
            crate::play::runner_for(&Settings::load(), &app).wine_version()
        }
        Some(Source::Windows) => match runners::effective(&wingames::load(native)?) {
            Runner::Umu => Some("umu".into()),
            Runner::Other(f) => Some(format!("{} {}", f.key(), f.version()?)),
            _ => Runtime::current(&Settings::load()).wine_version(),
        },
        // (it can't keep any: its player may write no files)
        Some(Source::Flash | Source::Android) => None,
        Some(s) => Console::of(s)?.version(),
    }
}

fn fits_of(id: &str, kind: &Kind) -> Option<String> {
    Some(fits(&[&kind.id, id, &runs_on(id)?]))
}

struct Station;
impl Cards for Station {
    fn kind(&self) -> Option<Kind> {
        found().map(|f| kind_of(&f))
    }
    fn games(&self, kind: &Kind) -> Option<Vec<Fitting>> {
        let all: Vec<Fitting> = super::contents::all().into_iter().filter_map(|a| {
            let id = a.id();
            let title = super::contents::title(&a);
            let ahead = super::ahead::fits_of(&id).map(|fits| Fitting { fits, title: title.clone(), game: id.clone(), ahead: true });
            let own = fits_of(&id, kind).map(|fits| Fitting { fits, title, game: id, ahead: false });
            Some(own.into_iter().chain(ahead))
        }).flatten().collect();
        *held(&FIT) = Some(all.iter().map(|f| f.fits.clone()).collect());
        Some(all)
    }
    fn coming(&self, desk: &str, fits: Vec<String>) {
        // (what was made ready before a desk wanted it is given now, and not only at the next round)
        static WANTED: AtomicBool = AtomicBool::new(false);
        let wanted = shades().is_some_and(|s| s.collects());
        if WANTED.swap(wanted, Ordering::SeqCst) != wanted && wanted {
            super::ready::again(false);
        }
        super::ahead::coming(desk, &fits);
    }
    fn anew(&self, fits: &[String]) {
        super::ahead::anew(fits);
    }
}
/// What fits this computer, as was last seen.
static FIT: Mutex<Option<std::collections::HashSet<String>>> = Mutex::new(None);

pub fn options() -> Shading {
    Shading { dir: folder(), with: Arc::new(Station) }
}

/// Whether the desk's are of use here (files.rs).
pub fn look(f: &SharedFile) -> Look {
    let (Some(fits), Some(s)) = (f.name.strip_prefix("shaders/"), shades()) else { return Look::NoUse };
    match &*held(&FIT) {
        Some(all) if !all.contains(fits) => Look::NoUse,
        _ if s.is_bad(fits, &f.sha256) => Look::NoUse,
        _ if s.has(fits).as_ref() == Some(&f.sha256) => Look::Here,
        _ => Look::Lacking,
    }
}

pub fn take(f: &SharedFile, file: &Path) -> Put {
    let (Some(fits), Some(s)) = (f.name.strip_prefix("shaders/"), shades()) else { return Put::Wrong("no such file".into()) }; // not translated: for the log
    s.take(fits, &f.sha256, file).map_or_else(Put::Wrong, |()| {
        super::ready::again(false);
        Put::Done
    })
}

// ------------------------------------------------------------------------------------------------------- in the --run process

/// Of a game that is played in a session, in the session's folder.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct Note {
    game: String,
    fits: String,
    /// The checksum of what it was lent.
    lent: Option<String>,
    /// It came to a bad end: nothing it made is kept.
    bad: bool,
    /// And what it was lent was taken away from it since.
    cleared: bool,
    /// What the console's program wrote, in the folder of its data. Only once it ended as it should: some write at the end, and in place.
    own: BTreeSet<String>,
    console: String,
}

/// Where the note of this process's game is.
static NOTE: OnceLock<PathBuf> = OnceLock::new();

/// Those of a console's own files that are worth having: made of the game's shaders, for the card or for any. Only what is known by its
/// name, as there is more beside them: what is run as it is by the processor, and lists with the names of the owner's files.
fn is_own(c: Console, place: &str) -> bool {
    let all: Vec<&str> = place.split('/').collect();
    let hex = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit());
    let name = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric());
    let number = |s: &str, letters: usize| s.is_ascii() && s.len() == letters + 5 && s[..letters].bytes().all(|b| b.is_ascii_uppercase()) && s[letters..].bytes().all(|b| b.is_ascii_digit());
    match (c, &all[..]) {
        // (without this one it throws the others away)
        (Console::Nintendo, ["core", "Cache", "version"]) | (Console::Xbox, ["shaders", "version.txt"]) => true,
        (Console::Nintendo, ["core", "Cache", f]) => f.strip_suffix(".uidcache").is_some_and(|n| n.len() == 6 && name(n)),
        // (what has no number of its own is called ID- and the name of its file)
        (Console::Nintendo, ["core", "Cache", "Shaders", f]) => f.strip_suffix(".cache").is_some_and(|n| {
            let mut parts = n.split('-');
            matches!(parts.next(), Some("Vulkan" | "OpenGL")) && parts.all(|p| name(p) && p != "ID")
        }),
        (Console::Psp, ["memstick", "PSP", "SYSTEM", "CACHE", f]) => f.strip_suffix(".glshadercache").is_some_and(|n| n.len() <= 12 && name(n)),
        (Console::Ps2, ["core", "cache", f]) => f.rsplit_once('.').is_some_and(|(n, e)| {
            let rest = n.strip_prefix("vulkan_shaders").or(n.strip_prefix("vulkan_pipelines"));
            matches!(e, "idx" | "bin") && rest.is_some_and(|r| r.is_empty() || r.strip_prefix('_').is_some_and(|r| hex(r, 8)))
        }),
        (Console::Ps2, ["core", "cache", "gs_packs", game, f]) => {
            let known = *game == "_" || game.split_once('_').is_some_and(|(n, sum)| number(&n.replacen('-', "", 1), 4) && hex(sum, 8));
            let of = f.strip_suffix(".pack").and_then(|n| n.strip_prefix("vk_spirv_").or(n.strip_prefix("vk_keys_")));
            known && of.is_some_and(|n| n.split('_').all(|p| hex(p, 8)))
        }
        (Console::Xbox360, ["cache_host", "shaders", "local" | "shareable", f]) => f.split_once('.').is_some_and(|(n, e)| hex(n, 8) && (e == "xsh" || e == "vk.bin" || e.ends_with("vk.xpso"))),
        // (which crashed the driver here says nothing of another computer)
        (Console::Xbox, ["shaders", d, f]) => {
            let title = |n: &str| n == "legacy" || hex(n.strip_prefix("interpreters-").unwrap_or(n), 8);
            match *d {
                "hle_spirv" | "hle_spirv-vk11" => f.strip_suffix(".pack").is_some_and(title),
                "hle_pipeline_cache" => f.strip_suffix(".bin").is_some_and(title),
                "hle_pipelines" => f.strip_suffix(".bin").is_some_and(|n| n.split('-').all(name) && n.split('-').take(2).filter(|p| hex(p, 8)).count() == 2),
                _ => false,
            }
        }
        (Console::Ps3, ["cache", "rpcs3", "cache", game, program, "shaders_cache", rest @ ..]) => number(game, 4) && program.starts_with("ppu-") && match rest {
            ["raw", f] => f.rsplit_once('.').is_some_and(|(n, e)| matches!(e, "fp" | "vp") && n.len() <= 16 && n.bytes().all(|b| b.is_ascii_hexdigit())),
            ["pipelines", _, _, f] => f.strip_suffix(".bin").is_some_and(|n| n.split('+').count() == 4 && n.bytes().all(|b| b == b'+' || b.is_ascii_hexdigit())),
            _ => false,
        },
        _ => false,
    }
}
/// The folders in which they are.
fn own_dirs(c: Console) -> &'static [&'static str] {
    match c {
        Console::Nintendo => &["core/Cache"],
        Console::Psp => &["memstick/PSP/SYSTEM"],
        Console::Ps2 => &["core/cache"],
        Console::Xbox360 => &["cache_host/shaders"],
        Console::Xbox => &["shaders"],
        Console::Ps3 => &["cache/rpcs3/cache"],
        _ => &[],
    }
}

/// All files below a folder, by their places in it. Links aren't followed.
pub(super) fn below(root: &Path, dir: &Path, all: &mut Vec<(String, PathBuf)>, deep: usize) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (Ok(t), path) = (f.file_type(), f.path()) else { continue };
        if t.is_dir() && deep > 0 {
            below(root, &path, all, deep - 1);
        } else if t.is_file() && all.len() < 200_000 {
            if let Some(place) = path.strip_prefix(root).ok().and_then(|p| p.to_str()) {
                all.push((place.to_string(), path.clone()));
            }
        }
    }
}
/// `data`: where the console's data is below `root`. Nothing is followed from there on.
fn own_files(c: Console, root: &Path, data: &str) -> Vec<(String, PathBuf)> {
    let (mut all, at) = (Vec::new(), root.join(data));
    own_dirs(c).iter().filter(|d| is_below(root, &format!("{data}/{d}"))).for_each(|d| below(&at, &at.join(d), &mut all, 10));
    all.retain(|f| is_own(c, &f.0));
    all
}

/// Room for what is in a pack, and for the game after that.
pub(super) fn has_room(at: &Path, p: &Pack) -> bool {
    crate::downloads::free_space(at).is_none_or(|free| free > p.size() + (2 << 30))
}

/// How they were before this process's game started.
static BEFORE: OnceLock<Stamps> = OnceLock::new();
type Stamps = BTreeMap<String, (u64, Option<std::time::SystemTime>)>;
fn stamps(c: Console, data: &Path) -> Stamps {
    let Some((root, name)) = data.parent().zip(data.file_name().and_then(|n| n.to_str())) else { return Stamps::new() };
    own_files(c, root, name).into_iter().filter_map(|(p, f)| f.metadata().ok().map(|m| (p, (m.len(), m.modified().ok())))).collect()
}

/// The drivers' variables and which folder each has here.
const LOOK_HERE: [(&str, &str); 4] = [("MESA_SHADER_CACHE_DIR", "mesa"), ("__GL_SHADER_DISK_CACHE_PATH", "nvidia"), ("DXVK_SHADER_CACHE_PATH", "dxvk"), ("VKD3D_SHADER_CACHE_PATH", "vkd3d")];
/// Below the folder that Mesa and NVIDIA are given they make one of their own.
const MESAS: &str = "mesa/mesa_shader_cache";
const NVIDIAS: &str = "nvidia/GLCache";

fn place_in(dir: &Path, place: &str) -> Option<PathBuf> {
    let (first, rest) = place.split_once('/')?;
    Some(match first {
        "mesa" => dir.join(MESAS).join(rest),
        "nvidia" => dir.join(NVIDIAS).join(rest),
        "dxvk" | "vkd3d" => dir.join(first).join(rest),
        _ => return None,
    })
}

/// Set in a process that starts a game again without what it was lent.
static CLEAR: OnceLock<()> = OnceLock::new();

/// Before a visitor's game starts, on the process's only thread: what there is for it goes where its drivers look. `session`: the
/// session's folder. Gives the one that the game writes to.
pub fn lend(session: &Path, id: &str) -> Option<PathBuf> {
    // (what the library found, as long as the driver is still the same)
    let kind = Some(read_json::<Found>(&found_file())).filter(|f| !f.cards.is_empty() && f.files == files()).map(|f| kind_of(&f));
    let Some((shades, fits)) = kind.and_then(|k| fits_of(id, &k)).and_then(|f| Some((shades()?, f))) else { return None };
    let dir = session.join("shaders").join(&fits);
    let note = session.join("notes").join(format!("{fits}.json"));
    let mut n: Note = read_json(&note);
    let first = n.fits.is_empty();
    if first {
        n = Note { game: id.into(), fits: fits.clone(), ..Note::default() };
        if let Some((pack, sha)) = shades.lent(&fits) {
            if has_room(session, &pack) {
                match pack.unpack(&|p| place_in(&dir, p)) {
                    Ok(_) => n.lent = Some(sha),
                    Err(e) => eprintln!("pogue: arcade mode: shaders: {e}"),
                }
            }
        }
    } else if n.bad && !n.cleared {
        LOOK_HERE.iter().for_each(|(_, sub)| { let _ = std::fs::remove_dir_all(dir.join(sub)); });
        n.cleared = true;
        let _ = CLEAR.set(());
    }
    for (var, sub) in LOOK_HERE {
        // (who set one, set it for a reason)
        if std::env::var_os(var).is_none() && std::fs::create_dir_all(dir.join(sub)).is_ok() {
            std::env::set_var(var, dir.join(sub));
            match sub {
                "mesa" => std::env::set_var("MESA_DISK_CACHE_MULTI_FILE", "1"),
                "nvidia" => std::env::set_var("__GL_SHADER_DISK_CACHE_SKIP_CLEANUP", "1"),
                _ => {}
            }
        }
    }
    if note.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && write_json(&note, &n).is_ok() {
        let _ = NOTE.set(note);
    }
    Some(dir)
}

/// The note of this process's game, which it can write to also in the game's view.
fn my_note() -> Option<PathBuf> {
    NOTE.get().cloned().map(super::layer::real)
}

fn change(note: &Path, f: impl FnOnce(&mut Note)) {
    let mut n: Note = read_json(note);
    if !n.fits.is_empty() {
        f(&mut n);
        if let Err(e) = write_json(note, &n) {
            eprintln!("pogue: arcade mode: shaders: {e}");
        }
    }
}

/// The same for what a console's program keeps itself, once the folder of its data is there.
pub fn lend_own(c: Console) {
    let Some(note) = my_note() else { return };
    let data = c.data();
    let _ = BEFORE.set(stamps(c, &data));
    let n: Note = read_json(&note);
    let Some(sha) = n.lent.filter(|_| !own_dirs(c).is_empty()) else { return };
    let Some((pack, now)) = shades().and_then(|s| s.lent(&n.fits)) else { return };
    let to = |p: &str| p.strip_prefix("own/").filter(|p| is_own(c, p)).map(|p| data.join(p));
    // (it may have been replaced since: then the driver's go without these)
    if now != sha {
        return;
    }
    if n.bad {
        if CLEAR.get().is_some() {
            pack.places().filter_map(to).for_each(|f| { let _ = std::fs::remove_file(f); });
        }
    } else if has_room(&data, &pack) {
        if let Err(e) = pack.unpack(&to) {
            eprintln!("pogue: arcade mode: shaders: {e}");
        }
    }
}

/// The console's program has ended, as it should.
pub fn ended(c: Console) {
    let Some(note) = my_note() else { return };
    // (the rest is the owner's, or from another game of the same session)
    let mut own = stamps(c, &c.data());
    own.retain(|place, stamp| BEFORE.get().and_then(|b| b.get(place)) != Some(stamp));
    change(&note, |n| {
        n.own.extend(own.into_keys());
        n.console = c.source().key().into();
    });
}

/// The game of this process crashed or didn't start. What it was lent may have nothing to do with that, but it isn't lent again.
pub fn spoiled() {
    if let Some(n) = my_note() {
        change(&n, |n| n.bad = true);
    }
}

// --------------------------------------------------------------------------------------------------------- in the library

/// The notes on a session's games, which only their `--run` processes write.
fn notes(session: &Path) -> Vec<(PathBuf, Note)> {
    std::fs::read_dir(session.join("notes")).into_iter().flatten().flatten().map(|f| f.path()).filter_map(|f| {
        let n: Note = f.symlink_metadata().is_ok_and(|m| m.is_file()).then(|| read_json(&f))?;
        (!n.fits.is_empty() && f.file_stem().is_some_and(|x| x == n.fits.as_str())).then_some((f, n))
    }).collect()
}

/// Whether this is a folder below `root`, and nothing on the way there is a link.
fn is_below(root: &Path, place: &str) -> bool {
    let mut at = root.to_path_buf();
    place.split('/').all(|p| {
        at.push(p);
        super::is_folder(&at)
    })
}

/// What a game came to a bad end with isn't lent any more.
fn set_aside(n: &Note) {
    let Some((sha, s)) = n.lent.as_ref().filter(|_| n.bad).and_then(|l| Some((l, shades()?))) else { return };
    if s.has(&n.fits).as_ref() == Some(sha) {
        eprintln!("pogue: arcade mode: {} starts without shared shaders from now on: it came to a bad end with them", n.game);
        s.set_aside(&n.fits, sha);
    }
}

/// A game hung, and was closed by force.
pub fn hung(session: &str, id: &str) {
    let Some(folder) = super::session_dir(session) else { return };
    for (note, _) in notes(&folder).iter().filter(|n| n.1.game == id) {
        change(note, |n| n.bad = true);
        set_aside(&read_json(note));
    }
}

/// Where what the games of a session made waits to be kept, once the session is gone.
fn gathered() -> PathBuf {
    folder().join("gathered")
}

/// At the end of a session, when nothing of its games runs any more. The next visitor waits for this: what they made is only moved out
/// of the session's folder, if the desk wants it.
pub fn gather(session: &Path) {
    let all = notes(session);
    all.iter().for_each(|n| set_aside(&n.1));
    if all.is_empty() || !shades().is_some_and(|s| s.collects()) {
        return;
    }
    let to = gathered().join(session.file_name().unwrap_or_default());
    let _ = super::layer::delete(&to);
    let go = || -> std::io::Result<()> {
        std::fs::create_dir_all(&to)?;
        for (_, n) in all.iter().filter(|n| !n.1.bad) {
            // (a folder that no game has seen)
            let into = to.join(&n.fits);
            std::fs::create_dir_all(&into)?;
            let drivers = format!("shaders/{}", n.fits);
            if is_below(session, &drivers) {
                std::fs::rename(session.join(drivers), into.join("drivers"))?;
            }
            let Some(c) = Console::ALL.into_iter().find(|c| c.source().key() == n.console) else { continue };
            for (p, f) in own_files(c, session, &format!("{}/data", n.console)).into_iter().filter(|f| n.own.contains(&f.0)) {
                let to = into.join("own").join(p);
                std::fs::create_dir_all(to.parent().unwrap_or(&to))?;
                std::fs::rename(f, to)?;
            }
        }
        // (last: without them nothing of it is kept)
        std::fs::rename(session.join("notes"), to.join("notes"))
    };
    if let Err(e) = go() {
        eprintln!("pogue: arcade mode: shaders: {e}");
    }
}

/// Keeps for the desk what was gathered, on a thread of its own that leaves the computer to whatever else it does.
pub fn keep_gathered() {
    static ONE: Mutex<()> = Mutex::new(());
    if std::fs::read_dir(gathered()).is_ok_and(|mut d| d.next().is_some()) {
        std::thread::spawn(|| {
            // SAFETY: both are calls with numbers only, for this thread
            unsafe {
                libc::setpriority(libc::PRIO_PROCESS, 0, 19);
                libc::syscall(libc::SYS_ioprio_set, 1, 0, 3 << 13);
            }
            let _one = held(&ONE);
            for f in std::fs::read_dir(gathered()).into_iter().flatten().flatten() {
                keep(&f.path());
                if let Err(e) = super::layer::delete(&f.path()) {
                    eprintln!("pogue: arcade mode: shaders: {e}");
                }
            }
        });
    }
}

fn keep(session: &Path) {
    let (Some(s), Some(kind)) = (shades().filter(|s| s.collects()), found().map(|f| kind_of(&f))) else { return };
    for (_, n) in notes(session) {
        // (what it was lent may have been taken back meanwhile, and would be in it)
        if n.bad || n.lent.is_some() && s.has(&n.fits) != n.lent || fits_of(&n.game, &kind).as_ref() != Some(&n.fits) {
            continue;
        }
        let (dir, mut some) = (session.join(&n.fits), Vec::new());
        let drivers = dir.join("drivers");
        below(&drivers, &drivers, &mut some, 6);
        let mut all: Vec<(String, PathBuf)> = some.into_iter().filter_map(|(p, f)| {
            let (first, rest) = [("mesa", MESAS), ("nvidia", NVIDIAS), ("dxvk", "dxvk"), ("vkd3d", "vkd3d")].iter().find_map(|(first, at)| Some((first, p.strip_prefix(at)?.strip_prefix('/')?)))?;
            Some((format!("{first}/{rest}"), f))
        }).collect();
        if let Some(c) = Console::ALL.into_iter().find(|c| c.source().key() == n.console) {
            all.extend(own_files(c, &dir, "own").into_iter().map(|(p, f)| (format!("own/{p}"), f)));
        }
        if let Err(e) = s.keep(&n.fits, &all) {
            eprintln!("pogue: arcade mode: the shaders of {}: {e}", n.game);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_files_of_a_console() {
        let yes = [(Console::Nintendo, "core/Cache/version"), (Console::Nintendo, "core/Cache/GZZE99.uidcache"), (Console::Nintendo, "core/Cache/Shaders/Vulkan-uber-vs-2C6FFF40.cache"),
            (Console::Nintendo, "core/Cache/Shaders/Vulkan-specialized-ps-GZZE99-2C6FFF40.cache"), (Console::Nintendo, "core/Cache/Shaders/OpenGL-uber-pipeline-247FFF40.cache"),
            (Console::Psp, "memstick/PSP/SYSTEM/CACHE/ULUS99999.glshadercache"),
            (Console::Ps2, "core/cache/vulkan_shaders.idx"), (Console::Ps2, "core/cache/vulkan_pipelines_fe3ceb8f.bin"), (Console::Ps2, "core/cache/gs_packs/_/vk_spirv_4c1a5b18.pack"),
            (Console::Ps2, "core/cache/gs_packs/SLES-99903_FA1E2552/vk_keys_68949ef2_da108bc5.pack"),
            (Console::Xbox, "shaders/version.txt"), (Console::Xbox, "shaders/hle_spirv/legacy.pack"), (Console::Xbox, "shaders/hle_spirv-vk11/87654321.pack"), (Console::Xbox, "shaders/hle_spirv/interpreters-87654321.pack"),
            (Console::Xbox, "shaders/hle_pipeline_cache/87654321.bin"), (Console::Xbox, "shaders/hle_pipelines/87654321-00000000.bin"),
            (Console::Xbox360, "cache_host/shaders/local/12345678.vk.bin"), (Console::Xbox360, "cache_host/shaders/shareable/12345678.fbo.vk.xpso"), (Console::Xbox360, "cache_host/shaders/shareable/12345678.xsh"),
            (Console::Ps3, "cache/rpcs3/cache/BLES00001/ppu-1-EBOOT.BIN/shaders_cache/raw/1A2B.fp"),
            (Console::Ps3, "cache/rpcs3/cache/BLES00001/ppu-1-EBOOT.BIN/shaders_cache/pipelines/VK/v1.95/1A+2B+3C+4D.bin")];
        // never a save, code for the processor, or the name of a file of the owner's
        let no = [(Console::Nintendo, "core/GC/card.raw"), (Console::Nintendo, "core/Cache/gamelist.cache"), (Console::Nintendo, "core/Cache/Shaders/Vulkan-specialized-ps-ID-kites-2C6FFF40.cache"),
            (Console::Nintendo, "core/Cache/ID-kites.uidcache"), (Console::Nintendo, "core/Cache/GameCovers/GZZE99.png"),
            (Console::Psp, "memstick/PSP/SAVEDATA/x"), (Console::Ps2, "core/cache/gl_programs.bin"), (Console::Ps2, "core/cache/A game about kites.iso.index"), (Console::Ps2, "core/cache/gamelist.cache"),
            (Console::Ps2, "core/cache/vu_jit/packs/SLES-99903/vu1-0123.pack"), (Console::Ps2, "core/cache/gs_packs/kites_FA1E2552/vk_spirv_4c1a5b18.pack"),
            (Console::Xbox, "shaders/gpu_precision.txt"), (Console::Xbox, "shaders/hle_spirv/kites.pack"), (Console::Xbox360, "cache_host/shaders/local/kites.vk.bin"),
            (Console::Ps3, "cache/rpcs3/cache/BLES00001/ppu-1-EBOOT.BIN/v9-kusa-1.obj.gz"), (Console::Ps3, "cache/rpcs3/cache/BLES00001/spu-1.code"), (Console::Ps3, "cache/rpcs3/cache/BLES00001/ppu-1-EBOOT.BIN/shaders_cache/raw/x.obj.gz"),
            (Console::Nds, "shaders/x")];
        assert!(yes.iter().all(|(c, p)| is_own(*c, p) && pogue_arcade_protocol::shaders::is_place(&format!("own/{p}"))), "{:?}", yes.iter().find(|(c, p)| !is_own(*c, p)));
        assert_eq!(no.iter().find(|(c, p)| is_own(*c, p)), None);
    }

    #[test]
    fn where_they_go() {
        let at = |p| place_in(Path::new("/s"), p).map(|p| p.display().to_string()).unwrap_or_default();
        assert_eq!([at("mesa/ab/cd"), at("nvidia/a/b/c.bin"), at("dxvk/a.dxvk.lut"), at("own/x")], ["/s/mesa/mesa_shader_cache/ab/cd", "/s/nvidia/GLCache/a/b/c.bin", "/s/dxvk/a.dxvk.lut", ""]);
        let card = |d: &str| Card { name: "A".into(), driver: d.into(), is: vec!["10de:1".into(), d.into()] };
        let of = |c: &[Card]| kind_of(&Found { files: String::new(), cards: c.to_vec() });
        assert_ne!(of(&[card("1")]).id, of(&[card("2")]).id);
        assert_ne!(of(&[card("1")]).id, of(&[card("1"), card("1")]).id);
        assert_eq!((of(&[card("1"), card("2")]).card.as_str(), of(&[card("1"), card("2")]).driver.as_str()), ("A", "1 + 2"));
    }
}
