//! Android games (.apk, .xapk, .apks, .apkm), run by waydroid-pogue: a small Android of its own that shows only the
//! game's window and stops when the game ends. Pogue downloads it ahead of time (ui/ready.rs).
//!
//! What it needs is listed in `downloads_waydroid.txt` in waydroid-pogue's repository (one line each: name, version,
//! SHA-256, the oldest Pogue it is for, where it is), the last line of a name that this Pogue can use winning:
//! - `runtime`: the program itself, unpacked into `runtime/` in Pogue's Android folder (always the same path: a
//!   computer's AppArmor profile, made by its `setup`, names it);
//! - `system`, `vendor`: Android's images, unpacked into its own folder's `images/` and, by itself, on its next start
//!   into `rootfs/`: the images go then;
//! - `addon/...`: the ARM translator this computer's processor needs.
//!
//! Every download is kept by its SHA-256 in `~/.cache/pogue/android/` until it is in place: one interrupted carries on
//! from there, and the offline installer puts all of them there beforehand (with the list), so no internet is needed.
//!
//! Only one Android runs at a time. Whoever starts it (a game, an install, an uninstall, an update being put in
//! place) holds `lock` in Pogue's Android folder, which goes with the process.
use crate::arch::Arch;
use crate::downloads::{entry, fetch, free_space, parse, stopped, Entry, Installed};
use crate::downloads::newer::{Got, Update};
use crate::jobs::Ctx;
use crate::netlimit::{Net, On};
use crate::others::{Game, Source};
use crate::{controllers, github, given, paths, play, util};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::{BufRead, Read};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The list had no waydroid-pogue, or no Android, for this kind of computer when it was last looked at.
static NONE_FOR_HERE: AtomicBool = AtomicBool::new(false);

pub const EXTENSIONS: [&str; 4] = ["apk", "xapk", "apks", "apkm"];

const LIST_URL: &str = "https://raw.githubusercontent.com/geoffwoollams/waydroid-pogue/main/downloads_waydroid.txt";
pub const LIST_FILE: &str = "downloads_waydroid.txt";
/// Before the names of its parts, among those of everything else.
pub const PLACE: &str = "android/";
/// For testing: another list (a file or an address), whose own sources may be files and plain http.
const LIST_VAR: &str = "POGUE_TEST_ANDROID_LIST";
/// For testing: another folder for the runtime's own files.
const HOME_VAR: &str = "WAYDROID_POGUE_HOME";
/// The home whose Android system player 2's Android uses.
const SYSTEM_VAR: &str = "WAYDROID_POGUE_SYSTEM";
/// Room for the downloads, the images and what is unpacked from them, together.
const ROOM: u64 = 3_600_000_000;
/// What stops a game that doesn't close.
const STOP_WAIT: Duration = Duration::from_secs(8);

pub fn is_game_file(p: &Path) -> bool {
    p.extension().is_some_and(|e| EXTENSIONS.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

// -------------------------------------------------------------------------------------------------------------- places

fn dir() -> PathBuf {
    paths::gui_data().join("android")
}
fn binary() -> PathBuf {
    dir().join("runtime").join("waydroid-pogue")
}
/// The runtime's own files: images, add-ons, the games and their saves. Player 2's Android has the games and saves only.
pub fn home() -> PathBuf {
    home_of(controllers::player())
}
fn home_of(player: usize) -> PathBuf {
    let first = std::env::var_os(HOME_VAR).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| paths::data_home().join("waydroid-pogue"));
    if player < 2 {
        return first;
    }
    let mut own = first.into_os_string();
    own.push(format!("-{player}"));
    own.into()
}
/// Whether player 2 has an Android.
fn has_a_second() -> bool {
    home_of(2).join("data").exists()
}
fn cache() -> PathBuf {
    paths::gui_cache().join("android")
}

// ----------------------------------------------------------------------------------------------------- what's in place

/// The runtime is there, and for this kind of computer (not one in a home folder copied from another).
pub fn program_here() -> bool {
    // (one that shares its run folder could take or stop the regular Pogue's Android)
    #[cfg(feature = "dev")]
    if !keeps_apart(&binary()) {
        return false;
    }
    binary().is_file() && Arch::of_program(&binary()).is_none_or(|a| a == Arch::HERE)
}

/// Whether a waydroid-pogue has a run folder for each home, by what it says when there is another.
#[cfg(feature = "dev")]
fn keeps_apart(program: &Path) -> bool {
    const SAYS: &[u8] = b"another Android is open";
    // (a test's is a script)
    std::fs::read(program).is_ok_and(|p| p.starts_with(b"#!") || p.windows(SAYS.len()).any(|w| w == SAYS))
}

/// Android games can be installed and played (what they need was downloaded and put in place).
pub fn installed() -> bool {
    program_here() && Installed::load(dir()).ready
}

/// The runtime's version, for reports.
pub fn version() -> Option<String> {
    Installed::load(dir()).parts.get("runtime").map(|p| p.version.clone())
}

/// The version of everything in place, for reports.
pub fn parts() -> BTreeMap<String, String> {
    Installed::load(dir()).parts.into_iter().map(|(name, p)| (name, p.version)).collect()
}

// ------------------------------------------------------------------------------------------------------------ the list

fn test_list() -> Option<String> {
    std::env::var(LIST_VAR).ok().filter(|v| !v.is_empty())
}

fn read_list(text: &str) -> Vec<Entry> {
    parse(text, crate::selfinstall::version(), test_list().is_some())
}

/// The list as it is online now.
fn online_list() -> Result<Vec<Entry>, String> {
    online_text().map(|l| l.1)
}
fn online_text() -> Result<(String, Vec<Entry>), String> {
    let at = test_list();
    let text = match &at {
        Some(p) if !p.contains("://") => std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?,
        Some(u) => github::fetch_text(u)?,
        None if crate::net::signed::rules() => crate::net::signed::list(LIST_URL)?.ok_or_else(|| format!("{LIST_URL}: it isn't in the signed list"))?, // not translated: only the address and the error
        None => github::fetch_text(LIST_URL)?,
    };
    let list = read_list(&text);
    #[cfg(feature = "dev")]
    let list = crate::dev::builds::with_local(crate::dev::builds::ANDROID, list);
    if Arch::HERE != Arch::X86_64 {
        let none = needed(translator_guess()).iter().any(|n| entry(&list, n).is_err());
        NONE_FOR_HERE.store(none, Ordering::Relaxed);
        if none {
            return Err(crate::consoles::not_made_for_here("Android"));
        }
    }
    entry(&list, "runtime")?;
    Ok((text, list))
}

/// The list the offline installer left, if every file it needs is there (or in place) too.
fn offline_list() -> Option<Vec<Entry>> {
    let list = read_list(&std::fs::read_to_string(cache().join(LIST_FILE)).ok()?);
    let have = Installed::load(dir());
    let whole = needed(translator_guess()).iter()
        .all(|n| entry(&list, n).is_ok_and(|e| have.has(e) || cache().join(&e.sha256).is_file()));
    whole.then_some(list)
}

/// What a part of it is called among what Pogue keeps: "android/system".
fn named(part: &str) -> String {
    format!("{PLACE}{part}")
}

/// Where its list is kept, for a computer that gets everything from another one.
pub fn list_at() -> PathBuf {
    cache().join(LIST_FILE)
}
/// Whether a text is such a list.
pub fn reads(text: &str) -> bool {
    entry(&read_list(text), "runtime").is_ok()
}
/// What the list here names.
pub fn list_here() -> Vec<Entry> {
    std::fs::read_to_string(list_at()).map(|t| read_list(&t)).unwrap_or_default()
}
/// Every part that is in place, or waits here as it was downloaded, and where it is so; none when it wasn't kept.
pub fn parts_here() -> Vec<(Entry, Option<PathBuf>)> {
    let mut all: Vec<Entry> = Installed::load(dir()).parts.into_iter()
        .map(|(name, p)| Entry { name, version: p.version, sha256: p.sha256, sources: Vec::new(), inside: crate::downloads::Inside::Unknown }).collect();
    for e in list_here() {
        if cache().join(&e.sha256).is_file() && all.iter().all(|a| a.sha256 != e.sha256) {
            all.push(e);
        }
    }
    all.into_iter().map(|e| {
        let at = [given::dir(), cache()].into_iter().map(|d| d.join(&e.sha256)).find(|f| f.is_file());
        (e, at)
    }).collect()
}
/// Ask for the list as it is online now, and keep it. Whether it came.
pub fn look_up() -> bool {
    online_text().is_ok_and(|(text, _)| std::fs::create_dir_all(cache()).and_then(|()| util::write_atomic(&list_at(), text.as_bytes())).is_ok())
}
/// Whether all its games need is in place, or lies ready.
pub fn all_there() -> bool {
    installed() || offline_list().is_some()
}
/// Whether a part of the list is in place here, or lies ready.
pub fn is_here(sha256: &str) -> bool {
    Installed::load(dir()).parts.values().any(|p| p.sha256 == sha256) || cache().join(sha256).is_file()
}
/// Whether the list here has this file.
pub fn knows(sha256: &str) -> bool {
    list_here().iter().any(|e| e.sha256 == sha256)
}
/// Lay a checked file of the list where the first Android game looks for it.
pub fn lay(sha256: &str, file: &Path) -> Result<(), String> {
    std::fs::create_dir_all(cache()).map_err(|e| format!("{}: {e}", cache().display()))?;
    crate::consoles::move_in(file, &cache().join(sha256))
}

/// Whether there is an Android to download for this computer: on an ARM64 one, looked up.
pub fn is_out() -> bool {
    Arch::HERE == Arch::X86_64 || offline_list().is_some() || online_list().is_ok() || !NONE_FOR_HERE.load(Ordering::Relaxed)
}

/// The names in the list that games need here.
fn needed(translator: &str) -> Vec<&'static str> {
    let mut v = vec!["runtime", "system", "vendor"];
    v.extend(translator_files(translator));
    v
}

fn translator_files(translator: &str) -> &'static [&'static str] {
    match translator {
        // (ARM64 computers run ARM games as they are)
        _ if Arch::HERE == Arch::Aarch64 => &[],
        "ndk" => &["addon/ndk"],
        _ => &["addon/houdini"],
    }
}

/// Which ARM translator the runtime will ask for, before it is there to say so: Google's for AMD's processors only
/// (its licence), Intel's for the rest.
fn translator_guess() -> &'static str {
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    if info.lines().any(|l| l.starts_with("vendor_id") && l.contains("AuthenticAMD")) { "ndk" } else { "houdini" }
}

/// About how big each download is: the list doesn't say.
pub(crate) fn about_size(name: &str) -> u64 {
    match name {
        "runtime" => 13_500_000,
        "system" => 345_000_000,
        "vendor" => 97_500_000,
        "addon/houdini" => 75_200_000,
        "addon/ndk" => 17_900_000,
        _ => 50_000_000,
    }
}

// ---------------------------------------------------------------------------------------------------------- downloading

/// Android itself, which is unpacked once it is here.
const IMAGES: [&str; 2] = ["system", "vendor"];
/// The part of the progress bar that is the downloads, when there is something to unpack after them.
const DOWNLOADING: f32 = 0.85;

/// The newest list there is, and its text where it came from the internet.
fn newest_list() -> Result<(Option<String>, Vec<Entry>), String> {
    // (the one that is here, when somebody near may have what it names)
    online_text().map(|(t, l)| (Some(t), l)).or_else(|e| Some(list_here()).filter(|l| !l.is_empty() && crate::net::source::may_give()).map(|l| (None, l)).ok_or(e))
        .map_err(|e| none_for_here().unwrap_or_else(|| t!("couldn't get the list of downloads: {e}", e)))
}

/// How much there is to download before the first game. 0: all of it lies ready.
pub fn download_size() -> Result<u64, String> {
    if offline_list().is_some() {
        return Ok(0);
    }
    let (list, have, at) = (newest_list()?.1, Installed::load(dir()), cache());
    let missing: Vec<&Entry> = needed(translator_guess()).iter().filter_map(|n| entry(&list, n).ok()).filter(|e| !have.has(e) && !at.join(&e.sha256).is_file()).collect();
    let sizes = std::thread::scope(|s| {
        let asked: Vec<_> = missing.iter().map(|e| s.spawn(|| e.sources.iter().find_map(|u| if u.contains("://") { github::size_of(u) } else { size_here(u) }))).collect();
        asked.into_iter().map(|t| t.join().ok().flatten()).collect::<Vec<_>>()
    });
    Ok(missing.iter().zip(sizes).map(|(e, size)| size.unwrap_or_else(|| about_size(&e.name))).sum())
}

fn size_here(file: &str) -> Option<u64> {
    Some(std::fs::metadata(file).ok()?.len())
}

/// What is downloaded and unpacked is one process's business at a time. None: cancelled.
fn turn_to_set_up(ctx: &Ctx) -> Option<Option<util::Alone>> {
    let said = Cell::new(false);
    let waits = || {
        if !said.replace(true) {
            ctx.progress(None);
            ctx.step(t!("Waiting for the job before it"));
        }
        ctx.cancelled()
    };
    match util::alone_unless(SETTING_UP, &waits) {
        Ok(None) => None,
        Ok(turn) => Some(turn),
        Err(e) => {
            ctx.line(e);
            Some(None)
        }
    }
}
const SETTING_UP: &str = "android-setup";

/// Whether a Pogue is at that now.
pub fn is_being_set_up() -> bool {
    matches!(util::alone_unless(SETTING_UP, &|| true), Ok(None))
}

/// Download and put in place what Android games need, or what is newer than what's here, or missing from it. Games
/// keep starting while it downloads; it is put in place once none is running.
pub fn set_up(ctx: &Ctx) -> Result<String, String> {
    let was = installed();
    let Some(_turn) = turn_to_set_up(ctx) else { return Err(t!("cancelled").into()) };
    let first = !installed();
    if !was && !first {
        // (another Pogue did it meanwhile)
        return Ok(t!("Android games are ready to be added").into());
    }
    ctx.step(t!("Looking for what to download"));
    if first && free_space(&home()).is_some_and(|f| f < ROOM) {
        return Err(t!("there isn't enough room in {folder}: Android games need {size} free to set up", folder = home().display(), size = util::human_size(ROOM)));
    }
    // what the offline installer left comes first, except to look for something newer
    let offline = if first || incomplete() { offline_list() } else { None };
    let (text, list) = match offline {
        Some(l) => (None, l),
        None => newest_list()?,
    };
    // the runtime says which translator this processor needs
    let guess = needed(translator_guess());
    let here = |e: &Entry| cache().join(&e.sha256).is_file();
    let (stop, at) = (|| ctx.cancelled(), cache());
    // how each comes, looked up once, and how much that is
    let kept_as: BTreeMap<&str, String> = list.iter().map(|e| (e.name.as_str(), named(&e.name))).collect();
    let ways: RefCell<BTreeMap<&str, Update>> = RefCell::default();
    let size_of = |e: &'_ Entry| -> u64 {
        if here(e) {
            return 0;
        }
        let Some((name, e)) = kept_as.get_key_value(e.name.as_str()).and_then(|(n, name)| Some((name, entry(&list, n).ok()?))) else { return 0 };
        ways.borrow_mut().entry(e.name.as_str()).or_insert_with(|| Update::look(&stop, name, e, &at, about_size(&e.name), Vec::new())).size()
    };
    let total = |names: &[&str], have: &Installed| -> u64 {
        names.iter().filter_map(|n| entry(&list, n).ok()).filter(|e| !have.has(e)).map(size_of).sum::<u64>().max(1)
    };
    let mut have = Installed::load(dir());
    if !program_here() {
        have.parts.remove("runtime");
    }
    if !first && !images_there() {
        have.parts.retain(|k, _| k != "system" && k != "vendor");
    }
    let about = guess.iter().filter_map(|n| entry(&list, n).ok()).filter(|e| !have.has(e) && !here(e)).map(|e| about_size(&e.name)).sum::<u64>();
    if about > 0 {
        ctx.step(t!("Downloading ({size})", size = util::human_size(about)));
    }
    let all = Cell::new(total(&guess, &have));
    // one bar for all of it: the downloads, and then what unpacking the images takes
    let share = |names: &[&str], have: &Installed, all: u64| -> f32 {
        if IMAGES.iter().any(|i| names.contains(i) && entry(&list, i).is_ok_and(|e| !have.has(e))) { if all > 1 { DOWNLOADING } else { 0.0 } } else { 1.0 }
    };
    let mut downloading = share(&guess, &have, all.get());
    let mut done = 0u64;
    let mut get = |name: &str, downloading: f32| -> Result<Got, String> {
        let e = entry(&list, name)?;
        let step = || ctx.step(t!("Downloading ({size})", size = util::human_size(all.get())));
        step();
        let mut size = size_of(e);
        let way = ways.borrow_mut().remove(name);
        let got = match way {
            // (it lies ready)
            None => fetch(ctx, e, &cache(), test_list().is_some(), &mut |_| {}).map(Got::published)?,
            Some(way) => way.fetch(&stop, &|l| ctx.line(l), test_list().is_some(), &mut |n, of| {
                if of != size.max(1) {
                    all.set((all.get() - size.min(all.get()) + of).max(1));
                    size = of;
                    step();
                }
                ctx.progress(Some(((done + n.min(size)) as f32 / all.get() as f32).min(1.0) * downloading));
            })?,
        };
        done += size;
        Ok(got)
    };
    let runtime = entry(&list, "runtime")?;
    let before = if have.has(runtime) { 0 } else { size_of(runtime) };
    if first && !have.has(runtime) {
        let got = get("runtime", downloading)?;
        let _lock = lock_waiting(ctx)?;
        put_runtime(&got.file)?;
        have.set(runtime)?;
        got.keep(&named("runtime"), runtime);
    }
    let names = needed(&check()?.translator);
    if names != guess {
        // (what is here by now stays counted)
        all.set(total(&names, &have) + if first { before } else { 0 });
        downloading = share(&names, &have, all.get());
    }
    let mut files: BTreeMap<&str, Got> = BTreeMap::new();
    let todo: Vec<&str> = names.iter().copied().filter(|n| entry(&list, n).map_or(true, |e| !have.has(e))).collect();
    for n in &todo {
        files.insert(n, get(n, downloading)?);
    }
    if !todo.is_empty() {
        let _lock = lock_waiting(ctx)?;
        let _ = std::fs::create_dir_all(home());
        // the runtime and the images belong together (one of another release hangs at the start): everything is unpacked
        // before any of it changes places, so that a cancelled or failed update leaves what was there
        let images: Vec<&str> = IMAGES.into_iter().filter(|n| files.contains_key(n)).collect();
        let image = |n: &str| home().join("images").join(format!("{n}.img"));
        if !images.is_empty() {
            ctx.step(t!("Unpacking"));
        }
        let packed = images.iter().map(|n| about_size(n)).sum::<u64>().max(1) as f32;
        let mut unpacked_before = 0u64;
        let unpacked = images.iter().try_for_each(|n| {
            let Some(got) = files.get_mut(n) else { return Ok(()) };
            let r = unpack_image(ctx, got, &image(n).with_extension("img.new"), &|part| {
                downloading + (1.0 - downloading) * (unpacked_before as f32 + about_size(n) as f32 * part) / packed
            });
            unpacked_before += about_size(n);
            r
        });
        if let Err(e) = unpacked {
            for n in &images {
                let _ = std::fs::remove_file(image(n).with_extension("img.new"));
            }
            return Err(e);
        }
        if !images.is_empty() || files.contains_key("runtime") {
            // stopped from here on (a power cut), it counts as not set up, and is done again
            let was = have.ready;
            have.ready = false;
            have.parts.retain(|k, _| !files.contains_key(k.as_str()));
            have.save()?;
            if let Some(got) = files.get("runtime") {
                put_runtime(&got.file)?;
            }
            let places: Vec<(PathBuf, PathBuf)> = images.iter().map(|n| (image(n).with_extension("img.new"), image(n))).collect();
            util::switch(&places.iter().map(|(new, to)| (new.as_path(), to.as_path())).collect::<Vec<_>>()).map_err(|e| format!("{}: {e}", home().join("images").display()))?;
            for n in images.iter().copied().chain(files.contains_key("runtime").then_some("runtime")) {
                have.set(entry(&list, n)?)?;
            }
            have.ready = was;
            have.save()?;
        }
        for (n, zip) in files.iter().filter(|(n, _)| n.starts_with("addon/")) {
            ctx.step(t!("Unpacking"));
            make_room(&home(), n.trim_start_matches("addon/"))?;
            call(ctx, &["addon".as_ref(), "add".as_ref(), n.trim_start_matches("addon/").as_ref(), zip.file.as_os_str()], false)?;
            have.set(entry(&list, n)?)?;
        }
    }
    if !have.ready {
        have.ready = true;
        have.save()?;
    }
    for (n, got) in files {
        got.keep(&named(n), entry(&list, n)?);
    }
    // (what is kept is compared with it, here and at other computers)
    if let Some(t) = text {
        let _ = std::fs::create_dir_all(cache()).and_then(|()| util::write_atomic(&list_at(), t.as_bytes()));
    }
    look_again(ctx);
    icons_at_start();
    // what an older list's downloads left half done
    for e in std::fs::read_dir(cache()).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "part")) {
        let _ = std::fs::remove_file(e.path());
    }
    Ok(if first { t!("Android games are ready to be added").into() } else { t!("What Android games run on is up to date").into() })
}

/// Games installed with an earlier waydroid-pogue, before it kept a list of them (apps.json): Android is asked for it, once.
fn look_again(ctx: &Ctx) {
    if !home().join("data").is_dir() || home().join("apps.json").exists() || !check().is_ok_and(|c| c.setup.is_empty()) {
        return;
    }
    let Ok(_lock) = lock_waiting(ctx) else { return };
    // (the next time, then)
    if !stop_unused() {
        return;
    }
    ctx.step(t!("Looking for Android games installed before"));
    ctx.progress(None);
    let r = call(ctx, &["apps".as_ref(), "--refresh".as_ref()], true);
    stop_unused();
    match r {
        Ok(_) => ctx.ui(crate::jobs::UiEvent::RefreshApps { select: None }),
        Err(e) => ctx.warning(e),
    }
}

/// The names in the list that games need here, as the runtime says once it is there.
fn needed_now() -> Vec<&'static str> {
    needed(&check().map(|c| c.translator).unwrap_or_else(|_| translator_guess().into()))
}

/// Something games need isn't in place: set up by a Pogue that didn't need it yet.
fn incomplete() -> bool {
    let have = Installed::load(dir());
    needed_now().iter().any(|n| !have.parts.contains_key(*n))
}

/// Whether something games need is newer than what is in place, or missing from it.
pub fn outdated() -> Result<bool, String> {
    if incomplete() && offline_list().is_some() {
        return Ok(true);
    }
    crate::net::signed::asked()?;
    let (have, list) = (Installed::load(dir()), online_list()?);
    Ok(needed_now().iter().any(|n| entry(&list, n).is_ok_and(|e| !have.has(e))))
}

/// An add-on that can't be deleted (an early waydroid-pogue, started as root, left it) would keep a new one from its place.
/// It can't even be moved to another folder, but the folder it is in can: that is set aside, and the other add-ons come back.
fn make_room(home: &Path, name: &str) -> Result<(), String> {
    fn stuck(dir: &Path) -> bool {
        let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) else { return true };
        let shut = unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) != 0 };
        shut || std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| e.file_type().is_ok_and(|t| t.is_dir()) && stuck(&e.path()))
    }
    let all = home.join("addons");
    if !all.join(name).is_dir() || !stuck(&all.join(name)) {
        return Ok(());
    }
    let bad = |e: std::io::Error| format!("{}: {e}", all.display());
    let aside = (1..).map(|n| home.join(format!("addons.old.{n}"))).find(|p| !p.exists()).unwrap();
    std::fs::rename(&all, &aside).map_err(bad)?;
    std::fs::create_dir(&all).map_err(bad)?;
    for e in std::fs::read_dir(&aside).map_err(bad)?.flatten().filter(|e| e.file_name() != name) {
        let _ = std::fs::rename(e.path(), all.join(e.file_name()));
    }
    // (as much of it as can be)
    let _ = std::fs::remove_dir_all(&aside);
    Ok(())
}

/// Unpack the runtime's archive over the one there, at the same path.
fn put_runtime(archive: &Path) -> Result<(), String> {
    let new = dir().join(format!(".runtime.new.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(|e| format!("{}: {e}", new.display()))?;
    let r = (|| {
        let out = Command::new("tar").arg("-xf").arg(archive).arg("-C").arg(&new).arg("--no-same-owner").stdin(Stdio::null()).output()
            .map_err(|e| t!("couldn't start {command}: {error}", command = "tar", error = e))?;
        if !out.status.success() || !util::is_executable(&new.join("waydroid-pogue")) {
            return Err(t!("couldn't unpack {file}: {e}", file = archive.display(), e = String::from_utf8_lossy(&out.stderr).trim()));
        }
        #[cfg(feature = "dev")]
        if !keeps_apart(&new.join("waydroid-pogue")) {
            return Err("this waydroid-pogue can't be used beside the regular Pogue's: a newer one is needed".into()); // not translated: PogueDev's
        }
        let to = dir().join("runtime");
        util::put_in_place(&new, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        // (an older Pogue that was ended may have left it)
        let _ = std::fs::remove_dir_all(dir().join(".runtime.old"));
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&new);
    r
}

/// Put a build from this computer in place. The images stay.
#[cfg(feature = "dev")]
pub fn put_local(ctx: &Ctx, e: &Entry, archive: &Path) -> Result<(), String> {
    let _lock = lock_waiting(ctx)?;
    put_runtime(archive)?;
    Installed::load(dir()).set(e)
}

/// Unpack an image (with the system's xz: they are packed with its x86 filter) into this file.
/// `overall`: how far everything is when this one is so far.
fn unpack_image(ctx: &Ctx, got: &mut Got, to: &Path, overall: &dyn Fn(f32) -> f32) -> Result<(), String> {
    let folder = to.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    if got.is_contents() {
        // (made from the one before: it is the image itself)
        crate::consoles::move_in(&got.file, to)?;
        got.file = PathBuf::new();
        return Ok(());
    }
    let xz = &got.file;
    let failed = |e: String| t!("couldn't unpack {file}: {e}", file = xz.display(), e);
    // the size it unpacks to, for the progress ("totals" line: streams, blocks, compressed, uncompressed)
    let size = Command::new("xz").args(["--robot", "--list"]).arg(xz).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().find(|l| l.starts_with("totals")).and_then(|l| l.split('\t').nth(4)?.parse::<u64>().ok()));
    let out = std::fs::File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut child = Command::new("xz").arg("-dc").arg("-T0").arg(xz).stdin(Stdio::null()).stdout(out).stderr(Stdio::piped()).spawn()
        .map_err(|e| failed(e.to_string()))?;
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        if ctx.cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(stopped());
        }
        if let (Some(all), Ok(m)) = (size, to.metadata()) {
            ctx.progress(Some(overall((m.len() as f32 / all.max(1) as f32).min(1.0))));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !status.success() {
        let mut e = String::new();
        let _ = child.stderr.take().map(|mut s| s.read_to_string(&mut e));
        return Err(failed(e.trim().to_string()));
    }
    Ok(())
}

/// The images, or what Android unpacked from them on its first start.
fn images_there() -> bool {
    check().map(|c| c.images).unwrap_or(false)
}

/// Android started: the images are unpacked, and not needed any more (1.3 GB). Only while the lock is held, right after
/// a start: a newer image put there since would be one not unpacked yet.
fn drop_images() {
    for n in ["system", "vendor"] {
        if home().join("rootfs").join(format!("{n}.stamp")).is_file() {
            let _ = std::fs::remove_file(home().join("images").join(format!("{n}.img")));
        }
    }
}

// -------------------------------------------------------------------------------------------------------- the computer

/// What the runtime says of this computer (its `check`).
#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Check {
    /// One-time system changes still missing: `binder`, `user-ids`, `user-namespaces`, `gpu`.
    pub setup: Vec<String>,
    translator: String,
    images: bool,
    /// Where games would show: `wayland` or `x11`. A runtime from before it knew X11 only says where Wayland is.
    display: Option<String>,
    wayland: Option<String>,
}

pub fn check() -> Result<Check, String> {
    let out = command().arg("check").stdin(Stdio::null()).output().map_err(|e| t!("couldn't start {command}: {error}", command = binary().display(), error = e))?;
    if !out.status.success() {
        return Err(last_message(&String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("waydroid-pogue check: {e}")) // not translated: a program's name and the error
}

fn none_for_here() -> Option<String> {
    (NONE_FOR_HERE.load(Ordering::Relaxed) && !installed()).then(|| crate::consoles::not_made_for_here("Android"))
}

/// Why Android games can't run on this computer, if they can't.
pub fn unsupported() -> Option<String> {
    if let Some(why) = none_for_here() {
        return Some(why);
    }
    let missing = crate::deps::android();
    if missing.is_empty() {
        return None;
    }
    let list = util::and_list(&missing.iter().map(|m| m.what.to_string()).collect::<Vec<_>>());
    Some(match crate::deps::install_command(&missing) {
        Some(command) => t!("Android games need {list}, which this computer doesn't have. Install it with: {command}", list, command),
        None => t!("Android games need {list}, which this computer doesn't have.", list),
    })
}

/// What a missing system change is for, in plain words.
pub fn need_about(need: &str) -> String {
    match need {
        "binder" => t!("Turn on the part of Linux that Android programs talk to each other with (binder).").into(),
        "user-ids" => t!("Give your account spare user numbers, which keep Android games apart from your own files.").into(),
        "user-namespaces" => t!("Let the program that runs Android games keep them in a space of their own.").into(),
        "gpu" => t!("Let Android games use the graphics card.").into(),
        other => other.to_string(),
    }
}

/// Make the one-time system changes: the desktop asks for the player's password.
pub fn allow(ctx: &Ctx) -> Result<String, String> {
    // (the system has one rule for this, which names the programs it is for: the regular one's would lose it)
    let rule = std::fs::read_to_string("/etc/apparmor.d/waydroid-pogue");
    if paths::DEV && rule.is_ok_and(|r| !r.contains(&*binary().to_string_lossy())) {
        return Err(format!("/etc/apparmor.d/waydroid-pogue is the regular Pogue's: allow {} there by hand", binary().display())); // not translated: PogueDev's
    }
    ctx.step(t!("Waiting for your password"));
    let mut cmd = Command::new("pkexec");
    util::restore_env(&mut cmd).arg(binary()).arg("setup");
    let rc = ctx.run(&mut cmd)?;
    // pkexec's own: 126 the password window was closed, 127 not allowed (or there is none)
    if rc == 126 || rc == 127 {
        return Err(t!("the computer wasn't allowed to be set up for Android games").into());
    }
    let left = check()?.setup;
    if rc != 0 || !left.is_empty() {
        return Err(t!("the computer couldn't be set up for Android games ({left}): see Output", left = left.join(", ")));
    }
    Ok(t!("This computer is set up for Android games").into())
}

// ------------------------------------------------------------------------------------------------------------- calling

/// Who calls the runtime: what a Pogue that was killed left behind doesn't count as a game outside Pogue (`stop --unused`).
const BY_VAR: &str = "WAYDROID_POGUE_BY";

fn command() -> Command {
    let mut c = Command::new(binary());
    util::restore_env(&mut c).env(HOME_VAR, home()).env(BY_VAR, "pogue").env_remove(SYSTEM_VAR);
    if controllers::player() > 1 {
        c.env(SYSTEM_VAR, home_of(1));
    }
    c
}

/// The runtime's last message, for the player: what it says of itself after its name.
fn last_message(stderr: &str) -> String {
    let line = stderr.lines().rev().map(str::trim).find(|l| l.starts_with("waydroid-pogue: "))
        .or_else(|| stderr.lines().rev().map(str::trim).find(|l| !l.is_empty())).unwrap_or("");
    explain(line.trim_start_matches("waydroid-pogue: "))
}

/// The runtime's last words when a game crashed, and when it did for want of WebView (which only an incomplete set-up lacks).
const CRASHED: &str = "the game crashed";
const CRASHED_WEBVIEW: &str = "the game crashed: it needs WebView";

/// Why the game crashed, if this log of its run says it did.
fn crash(log: &str) -> Option<String> {
    log.lines().rev().filter_map(|l| l.trim().strip_prefix("waydroid-pogue: ")).find(|l| [CRASHED, CRASHED_WEBVIEW].contains(l)).map(explain)
}

/// The runtime's and Android's own reasons, in plain words.
fn explain(e: &str) -> String {
    let has = |s: &str| e.contains(s);
    if e == CRASHED_WEBVIEW {
        t!("it crashed because what Android games run on is incomplete: Pogue's next update puts that right, or Check for updates in Settings does it now").into()
    } else if e == CRASHED {
        t!("it crashed").into()
    } else if has("INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
        t!("the version installed is signed by somebody else: uninstall it first").into()
    } else if has("INSTALL_FAILED_VERSION_DOWNGRADE") {
        t!("a newer version is installed: uninstall it first").into()
    } else if has("INSTALL_FAILED_NO_MATCHING_ABIS") {
        t!("it isn't made for this kind of processor").into()
    } else if has("INSTALL_FAILED_OLDER_SDK") {
        t!("it needs a newer Android than Android 13").into()
    } else if has("INSTALL_FAILED_MISSING_SPLIT") {
        t!("this file is only a part of the game: use its .xapk, .apks or .apkm").into()
    } else if has("INSTALL_FAILED_INSUFFICIENT_STORAGE") {
        t!("there isn't enough room on the disk").into()
    } else if has("INSTALL_PARSE_FAILED") {
        t!("the file is damaged, or isn't an Android game").into()
    } else if e.is_empty() {
        t!("it gave no reason").into()
    } else {
        e.to_string()
    }
}

/// Run the runtime, its messages in the job's output: what it printed (its JSON). `android`: it starts Android, which
/// is stopped if the player cancels. That one has no network, as the games in it may go online by themselves.
fn call(ctx: &Ctx, args: &[&std::ffi::OsStr], android: bool) -> Result<String, String> {
    if android {
        call_one(ctx, &["start".as_ref(), "--no-network".as_ref()], true)?;
    }
    call_one(ctx, args, android)
}

fn call_one(ctx: &Ctx, args: &[&std::ffi::OsStr], android: bool) -> Result<String, String> {
    let mut cmd = command();
    cmd.args(args);
    ctx.line(format!("$ {}", crate::jobs::describe(&cmd)));
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|e| t!("couldn't start {command}: {error}", command = binary().display(), error = e))?;
    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let said = std::thread::spawn(move || { let mut s = String::new(); let _ = std::io::BufReader::new(out).read_to_string(&mut s); s });
    let c = ctx.clone();
    let messages = std::thread::spawn(move || {
        let mut all = String::new();
        for l in std::io::BufReader::new(err).lines().map_while(Result::ok) {
            c.line(l.clone());
            all += &l;
            all.push('\n');
        }
        all
    });
    WORKING.store(android, Ordering::SeqCst);
    let mut cancelled = false;
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        if android && ctx.cancelled() && !cancelled {
            cancelled = true;
            // (it first: while it is there it could start Android again)
            let _ = child.kill();
            let _ = child.wait();
            stop_unused();
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    WORKING.store(false, Ordering::SeqCst);
    let (said, messages) = (said.join().unwrap_or_default(), messages.join().unwrap_or_default());
    if cancelled {
        return Err(t!("cancelled").into());
    }
    if !status.success() {
        return Err(last_message(&messages));
    }
    Ok(said)
}

/// Stop Android before Pogue starts it (one left by a Pogue that was killed) and when Pogue is done with it. False: a
/// waydroid-pogue that isn't Pogue's plays or installs with it, and it stays. (An older runtime can't tell, and stops it.)
fn stop_unused() -> bool {
    const IN_USE: i32 = 3;
    !binary().is_file() || command().args(["stop", "--unused"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map_or(true, |s| s.code() != Some(IN_USE))
}

fn in_use() -> String {
    t!("an Android game that was started outside Pogue is running: close it first").to_string()
}

fn stop_android() {
    if binary().is_file() {
        let _ = command().arg("stop").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// Delete all of Android's games and its unpacked system, whose files are its own users'. For starting PogueDev over.
#[cfg(feature = "dev")]
pub fn purge() -> Result<(), String> {
    let at = home();
    if !own_home() {
        // (a link: it is deleted itself)
        return Ok(());
    }
    for e in std::fs::read_dir(&at).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_symlink())) {
        std::fs::remove_file(e.path()).map_err(|err| format!("{}: {err}", e.path().display()))?;
    }
    if !at.join("data").exists() && !at.join("rootfs").exists() {
        return Ok(());
    }
    let out = command().arg("purge").stdin(Stdio::null()).output().map_err(|e| format!("Android's games can't be deleted without its program: {e}"))?; // not translated: PogueDev's
    if out.status.success() { Ok(()) } else { Err(last_message(&String::from_utf8_lossy(&out.stderr))) }
}

/// Whether Android's files are really in PogueDev's folder, and not in one a link leads to.
#[cfg(feature = "dev")]
fn own_home() -> bool {
    let (at, data) = (home(), paths::data_home());
    let inside = data.canonicalize().ok().zip(at.canonicalize().ok()).is_some_and(|(d, a)| a.starts_with(d));
    inside && at.symlink_metadata().is_ok_and(|m| m.is_dir())
}

#[cfg(feature = "dev")]
pub fn stop_quietly() {
    if own_home() {
        stop_android();
    }
}

/// Android was started for an install or uninstall that hasn't finished.
static WORKING: AtomicBool = AtomicBool::new(false);

/// Pogue closes: an install or uninstall that is still going ends with it.
pub fn stop_unfinished() {
    if WORKING.load(Ordering::SeqCst) {
        stop_android();
    }
}

/// An Android left running by a Pogue that ended before it could stop it: stopped, unless it is in use.
pub fn stop_leftover() {
    if installed() {
        for n in if has_a_second() { 1..=2 } else { 1..=1 } {
            controllers::as_player(n, || if let Some(_lock) = try_lock() {
                stop_unused();
            });
        }
    }
}

/// Android running for `key` goes too when it is killed (play.rs).
pub fn force_stop(key: &str) {
    if crate::others::source_of(key) == Some(Source::Android) {
        controllers::as_player(controllers::game_of(key).1, stop_android);
    }
}

// ------------------------------------------------------------------------------------------------------ one at a time

pub struct Lock(#[allow(dead_code)] std::fs::File);

/// Every player's Android, for what changes the program or the games.
fn try_all() -> Option<(Lock, Lock)> {
    Some((controllers::as_player(1, try_lock)?, controllers::as_player(2, try_lock)?))
}

/// The player's Android for this process alone, until the lock is dropped.
fn try_lock() -> Option<Lock> {
    let _ = std::fs::create_dir_all(dir());
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir().join(match controllers::player() { 1 => "lock".to_string(), n => format!("lock-{n}") })).ok()?;
    (unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(Lock(f))
}

/// The Android game being played, other than `id`: its id.
fn playing(id: &str) -> Option<String> {
    let id = controllers::key(id);
    play::all_running().into_iter().find(|k| *k != id && controllers::game_of(k).1 == controllers::player() && crate::others::source_of(k) == Some(Source::Android))
}

/// Why another Android game can't start now, if it can't.
pub fn busy(id: &str) -> Option<String> {
    other_playing(id).or_else(|| try_lock().is_none().then(working))
}

fn other_playing(id: &str) -> Option<String> {
    let other = playing(id)?;
    let title = controllers::as_player(1, || find(controllers::game_of(&other).0)).map(|g| g.title).unwrap_or(other);
    Some(t!("only one Android game can run at a time: close {title} first", title))
}

fn working() -> String {
    t!("Pogue is adding, removing or updating Android games: wait until that is done").to_string()
}

/// The lock, for a game: whoever only looked at whether it is free lets it go at once.
fn lock_soon() -> Option<Lock> {
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        match try_lock() {
            None if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            l => return l,
        }
    }
}

fn lock_waiting(ctx: &Ctx) -> Result<(Lock, Lock), String> {
    let mut said = false;
    loop {
        if let Some(l) = try_all() {
            return Ok(l);
        }
        if ctx.cancelled() {
            return Err(t!("cancelled").into());
        }
        if !said {
            said = true;
            ctx.progress(None);
            ctx.step(match [1, 2].into_iter().find_map(|n| controllers::as_player(n, || playing(""))).and_then(|k| find(controllers::game_of(&k).0)) {
                Some(g) => t!("Waiting for {title} to close", title = g.title),
                None => t!("Waiting for the job before it").to_string(),
            });
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

// --------------------------------------------------------------------------------------------------------- the games

/// A game as the runtime lists it.
#[derive(Deserialize, Debug, Clone, PartialEq)]
struct Listed {
    package: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    icon: Option<PathBuf>,
}

fn to_game(l: Listed) -> Game {
    Game {
        id: format!("{}:{}", Source::Android.key(), l.package),
        source: Source::Android,
        title: if l.label.trim().is_empty() { l.package.clone() } else { l.label.trim().to_string() },
        icon: l.icon.filter(|i| i.is_file()),
        cover: None,
        wide: None,
        dir: None,
        prefix: None,
        launch: Vec::new(),
        uninstall: None,
        open_launcher: None,
        matcher: Default::default(),
        kind: None,
        system: None,
        known: None,
        version: Some(l.version).filter(|v| !v.is_empty()),
        extras: Vec::new(),
    }
}

fn read_games(json: &str) -> Result<Vec<Game>, String> {
    let list: Vec<Listed> = serde_json::from_str(json).map_err(|e| format!("waydroid-pogue: {e}"))?; // not translated: a program's name and the error
    Ok(list.into_iter().filter(|l| safe_package(&l.package)).map(to_game).collect())
}

/// An Android package name, which goes into file names and commands.
fn safe_package(p: &str) -> bool {
    p.starts_with(|c: char| c.is_ascii_alphabetic()) && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_') && !p.contains("..")
}

/// The Android games installed (Android isn't started for it).
pub fn scan() -> Vec<Game> {
    scan_now().unwrap_or_default()
}

/// The same, or why they can't be told.
fn scan_now() -> Result<Vec<Game>, String> {
    if !installed() {
        return Ok(Vec::new());
    }
    let o = command().arg("apps").stdin(Stdio::null()).output()
        .map_err(|e| t!("couldn't start {command}: {error}", command = binary().display(), error = e))?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).trim().lines().last().unwrap_or("waydroid-pogue").to_string());
    }
    read_games(&String::from_utf8_lossy(&o.stdout))
}

pub fn find(id: &str) -> Option<Game> {
    scan().into_iter().find(|g| g.id == id)
}

/// Install these files, each a game (a bundle's parts are one). What came of it: the games installed, and what went wrong
/// with the others, by file name.
pub fn install(ctx: &Ctx, files: &[PathBuf], launcher: bool) -> Result<String, String> {
    let (games, failed) = install_games(ctx, files, launcher, None)?;
    if !failed.is_empty() {
        return Err(failed.into_iter().map(|(name, e)| t!("{name}: {message}", name, message = e)).collect::<Vec<_>>().join("; "));
    }
    let titles = util::and_list(&games.iter().map(|g| g.title.clone()).collect::<Vec<_>>());
    Ok(tn!(games.len(), "{titles} is installed.", "{titles} are installed.", titles))
}

/// The same: the games, and each file that couldn't be installed with why. `step`: what is said while each is, if not its name.
pub fn install_games(ctx: &Ctx, files: &[PathBuf], launcher: bool, step: Option<&str>) -> Result<(Vec<Game>, Vec<(String, String)>), String> {
    let _lock = lock_waiting(ctx)?;
    if !stop_unused() {
        return Err(in_use());
    }
    // (those that are here have newer saves than what was kept: not knowing them, nothing is installed)
    let before: Vec<String> = scan_now()?.into_iter().map(|g| g.id).collect();
    let (mut games, mut failed): (Vec<Game>, Vec<(String, String)>) = (Vec::new(), Vec::new());
    for (i, f) in files.iter().enumerate() {
        let name = f.file_name().unwrap_or_default().to_string_lossy().to_string();
        ctx.step(step.map_or_else(|| t!("Installing {title}", title = name), str::to_string));
        ctx.progress((files.len() > 1).then(|| i as f32 / files.len() as f32));
        match Plain::of(f).and_then(|f| call(ctx, &["install".as_ref(), f.path.as_os_str()], true)).and_then(|out| read_games(&out)) {
            Ok(g) => games.extend(g),
            Err(e) => failed.push((name, e)),
        }
        if ctx.cancelled() {
            break;
        }
    }
    // (not over those of a game that was there, and only once: later ones would be lost. So this can't be cancelled)
    let ctx = &ctx.clone().with_cancel(Default::default());
    for g in games.iter().filter(|g| !before.contains(&g.id)) {
        let kept = kept_saves(g.native_id());
        let r = put_saves_back(ctx, g.native_id(), &g.title);
        if let Ok(Some(file)) = &r {
            ctx.warning(t!("{title} has saves already, so those from before stay in {file}.", title = g.title, file = file.display()));
        }
        if let Err(e) = r {
            let _ = std::fs::write(kept.with_extension("failed"), "");
            ctx.warning(t!("{title} is installed, but its saves from before couldn't be put back: {e}. They are in {file}, and Pogue tries again the next time the game is uninstalled and installed.", title = g.title, e, file = kept.display()));
        }
    }
    stop_unused();
    if !games.is_empty() {
        drop_images();
    }
    for g in &games {
        if launcher {
            if let Err(e) = crate::others::write_launcher(&g.id, &g.title, g.icon.as_deref()) {
                ctx.warning(e);
            }
        }
    }
    if let Some(g) = games.last() {
        ctx.ui(crate::jobs::UiEvent::RefreshApps { select: Some(g.id.clone()) });
    }
    Ok((games, failed))
}

/// Where the saves of a game are that was uninstalled without them.
fn kept_saves(package: &str) -> PathBuf {
    let of = match controllers::player() { 1 => "kept".to_string(), n => format!("kept-{n}") };
    dir().join(of).join(format!("{package}.zip"))
}

/// Another name for kept saves that aren't put back by themselves.
fn aside(kept: &Path) -> PathBuf {
    // (not with_extension: a package's name has dots)
    let name = kept.file_name().unwrap_or_default().to_string_lossy().trim_end_matches(".zip").to_string();
    (2..).map(|n| kept.with_file_name(format!("{name}-{n}.zip"))).find(|p| !p.exists()).unwrap_or_default()
}

/// Of a backup (`waydroid-pogue backup`): the game itself, which any copy of it has, rather than something of the player's.
fn is_the_games(name: &str) -> bool {
    name.starts_with("apk/") || name.starts_with("obb/")
}

/// A backup made of parts of others: from each file what `which` says. It is there whole, or not at all.
fn join_backups(from: &[(&Path, fn(&str) -> bool)], to: &Path) -> Result<(), String> {
    let part = to.with_extension("part");
    let writing = |e: &dyn std::fmt::Display| format!("{}: {e}", to.display());
    let r = (|| {
        let mut out = zip::ZipWriter::new(std::fs::File::create(&part).map_err(|e| writing(&e))?);
        for (file, which) in from {
            let reading = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
            let mut zip = open_backup(file)?;
            for i in 0..zip.len() {
                {
                    let mut e = zip.by_index(i).map_err(|e| reading(&e))?;
                    if !which(&e.name().map_err(|e| reading(&e))?) {
                        continue;
                    }
                    // (copied as it is packed, so whether it can be unpacked has to be tried)
                    std::io::copy(&mut e, &mut std::io::sink()).map_err(|e| reading(&e))?;
                }
                let e = zip.by_index_raw(i).map_err(|e| reading(&e))?;
                out.raw_copy_file(e).map_err(|e| writing(&e))?;
            }
        }
        out.finish().map_err(|e| writing(&e))?.sync_all().map_err(|e| writing(&e))?;
        std::fs::rename(&part, to).map_err(|e| writing(&e))
    })();
    r.inspect_err(|_| drop(std::fs::remove_file(&part)))
}

fn open_backup(file: &Path) -> Result<zip::ZipArchive<std::io::BufReader<std::fs::File>>, String> {
    let bad = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(file).map_err(|e| bad(&e))?)).map_err(|e| bad(&e))
}

/// The player's files in a backup, with their size and checksum. Each was read to its end.
fn saves_in(backup: &Path) -> Result<BTreeMap<String, (u64, u32)>, String> {
    let bad = |e: &dyn std::fmt::Display| format!("{}: {e}", backup.display());
    let mut zip = open_backup(backup)?;
    let mut all = BTreeMap::new();
    for i in 0..zip.len() {
        let mut e = zip.by_index(i).map_err(|e| bad(&e))?;
        let name = e.name().map_err(|e| bad(&e))?.to_string();
        if name != "backup.json" && !name.ends_with('/') && !is_the_games(&name) {
            std::io::copy(&mut e, &mut std::io::sink()).map_err(|e| bad(&e))?;
            all.insert(name, (e.size(), e.crc32()));
        }
    }
    Ok(all)
}

/// All files with kept saves of a game: the one for its next install, and those set aside.
fn all_kept(package: &str) -> Vec<PathBuf> {
    let kept = kept_saves(package);
    let is_its = |n: &str| n.strip_prefix(package).and_then(|r| r.strip_suffix(".zip"))
        .is_some_and(|r| r.is_empty() || r.strip_prefix('-').is_some_and(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit())));
    let mut all: Vec<PathBuf> = std::fs::read_dir(kept.parent().unwrap_or(Path::new("/"))).into_iter().flatten().flatten()
        .filter(|e| is_its(&e.file_name().to_string_lossy())).map(|e| e.path()).collect();
    all.sort();
    all
}

/// What was done with a game's saves before it is uninstalled.
#[derive(Default)]
struct Kept {
    /// The new file with them, in the Trash or not; none for a game without any.
    copy: Option<PathBuf>,
    in_trash: bool,
    /// An older one that made room for it: from where to where.
    moved: Option<(PathBuf, PathBuf)>,
    /// The mark that the older one couldn't be put back, if it had one.
    failed: Option<PathBuf>,
}

/// Before a game is uninstalled: its saves, which are inside the Android, in a file of their own that was read again whole. For
/// when it is installed again, or (`trash`) in the Trash. Put back from there, it is where the next install looks for it.
fn keep_saves(ctx: &Ctx, package: &str, trash: bool) -> Result<Kept, String> {
    let kept = kept_saves(package);
    std::fs::create_dir_all(kept.parent().unwrap_or(Path::new("/"))).map_err(|e| format!("{}: {e}", kept.display()))?;
    let whole = kept.with_extension("whole");
    let _ = std::fs::remove_file(&whole);
    let mut done = Kept::default();
    let r = call(ctx, &["backup".as_ref(), package.as_ref(), whole.as_os_str()], false).and_then(|_| {
        let saves = saves_in(&whole)?;
        if saves.is_empty() {
            return Ok(());
        }
        // (those from before that couldn't be put back are the player's, as long as the game wasn't played without them)
        let failed = kept.with_extension("failed");
        let played = paths::play_dir().join(format!("{}.json", controllers::key(&format!("android:{package}")))).exists();
        let to = if !trash && kept.exists() && failed.exists() && !played { aside(&kept) } else { kept.clone() };
        if to == kept && kept.exists() {
            let old = aside(&kept);
            std::fs::rename(&kept, &old).map_err(|e| format!("{}: {e}", old.display()))?;
            done.moved = Some((kept.clone(), old));
        }
        if to == kept {
            done.failed = std::fs::remove_file(&failed).is_ok().then_some(failed);
        }
        join_backups(&[(&whole, |n| !is_the_games(n))], &to)?;
        done.copy = Some(to.clone());
        if saves_in(&to)? != saves {
            return Err(format!("{}: {}", to.display(), t!("it has changed meanwhile")));
        }
        if trash {
            done.copy = Some(crate::trash::put_new(&to)?);
            done.in_trash = true;
        }
        Ok(())
    });
    let _ = std::fs::remove_file(&whole);
    match r {
        Ok(()) => Ok(done),
        // (nothing was uninstalled)
        Err(e) => {
            done.undo();
            Err(e)
        }
    }
}

impl Kept {
    /// The game is still there with all its saves: everything as it was before.
    fn undo(self) {
        if let Some(copy) = &self.copy {
            let gone = if self.in_trash { crate::trash::take_out(copy) } else { std::fs::remove_file(copy) };
            if gone.is_err() {
                return;
            }
        }
        if let Some((from, to)) = &self.moved {
            if from.exists() || std::fs::rename(to, from).is_err() {
                return;
            }
        }
        if let Some(failed) = &self.failed {
            let _ = std::fs::write(failed, "");
        }
    }

    /// The same after an uninstall that failed, which may have got as far as the saves: only if they are all still there.
    fn undo_if_there(self, ctx: &Ctx, package: &str) {
        let Some(copy) = &self.copy else { return };
        let now = kept_saves(package).with_extension("whole");
        let _ = std::fs::remove_file(&now);
        let there = call(ctx, &["backup".as_ref(), package.as_ref(), now.as_os_str()], false).and_then(|_| saves_in(&now));
        let _ = std::fs::remove_file(&now);
        if let (Ok(there), Ok(copied)) = (there, saves_in(copy)) {
            if copied.iter().all(|(n, is)| there.get(n) == Some(is)) {
                self.undo();
            }
        }
    }
}

/// After a game was installed: the saves that were kept when it was uninstalled. The runtime takes them with the game, so
/// they go to it with the one that is there now. If that has saves of its own, these are set aside: where they are then.
fn put_saves_back(ctx: &Ctx, package: &str, title: &str) -> Result<Option<PathBuf>, String> {
    let kept = kept_saves(package);
    if !safe_package(package) || !kept.is_file() {
        return Ok(None);
    }
    ctx.step(t!("Putting back {title}'s saves", title));
    let (whole, both) = (kept.with_extension("whole"), kept.with_extension("both"));
    let clean = || [&whole, &both].into_iter().for_each(|f| drop(std::fs::remove_file(f)));
    clean();
    let r = call(ctx, &["backup".as_ref(), package.as_ref(), whole.as_os_str()], true).and_then(|_| {
        if !saves_in(&whole)?.is_empty() {
            let to = aside(&kept);
            return std::fs::rename(&kept, &to).map(|()| Some(to)).map_err(|e| format!("{}: {e}", kept.display()));
        }
        join_backups(&[(&kept, |n| !is_the_games(n)), (&whole, is_the_games)], &both)?;
        call(ctx, &["restore".as_ref(), both.as_os_str()], true).map(|_| None)
    });
    clean();
    if let Some(aside) = r? {
        return Ok(Some(aside));
    }
    let _ = std::fs::remove_file(&kept);
    let _ = std::fs::remove_file(kept.with_extension("failed"));
    Ok(None)
}

/// Uninstall a game, and what Pogue kept of it. `saves`: they go to the Trash, else they are kept for when it is installed again.
pub fn uninstall(ctx: &Ctx, id: &str, title: &str, saves: bool) -> Result<String, String> {
    let _lock = lock_waiting(ctx)?;
    if !stop_unused() {
        return Err(in_use());
    }
    let package = id.split_once(':').map(|x| x.1).filter(|p| safe_package(p)).ok_or_else(|| id.to_string())?;
    out_of_the_second(ctx, package, saves).map_err(|e| t!("{title} wasn't uninstalled, because its saves couldn't be kept: {e}", title, e))?;
    ctx.step(t!("Removing {title}", title));
    let kept = keep_saves(ctx, package, saves).map_err(|e| t!("{title} wasn't uninstalled, because its saves couldn't be kept: {e}", title, e))?;
    if ctx.cancelled() {
        kept.undo();
        return Err(t!("cancelled").into());
    }
    take_out(ctx, package, saves, kept)?;
    ctx.ui(crate::jobs::UiEvent::Removed { id: id.into(), name: id.into() });
    drop_images();
    crate::others::remove_launcher(id);
    for n in 1..=2 {
        let _ = std::fs::remove_file(paths::play_dir().join(format!("{}.json", controllers::key_of(id, n))));
    }
    controllers::Choice::forget(id);
    let mut all = Options::all();
    if all.remove(package).is_some() {
        let _ = Options::save_all(&all);
    }
    ctx.ui(crate::jobs::UiEvent::RefreshApps { select: None });
    Ok(t!("{title} is removed", title))
}

/// The game goes out of this player's Android, once its saves are `kept`.
fn take_out(ctx: &Ctx, package: &str, saves: bool, kept: Kept) -> Result<(), String> {
    let r = call(ctx, &["uninstall".as_ref(), package.as_ref()], true);
    stop_unused();
    if let Err(e) = r {
        kept.undo_if_there(ctx, package);
        return Err(e);
    }
    // its saves from before too, which the next install would bring back
    if saves {
        for old in all_kept(package) {
            if let Err(e) = crate::trash::put_new(&old) {
                ctx.warning(t!("{folder} couldn't be moved to the Trash and stays: {e}", folder = old.display(), e));
            }
        }
        if !kept_saves(package).exists() {
            let _ = std::fs::remove_file(kept_saves(package).with_extension("failed"));
        }
    }
    Ok(())
}

/// The same in player 2's Android, if the game is there: its saves are kept, or go to the Trash, by themselves. An Android
/// without games goes as a whole.
fn out_of_the_second(ctx: &Ctx, package: &str, saves: bool) -> Result<(), String> {
    controllers::as_player(2, || {
        if !has_a_second() && all_kept(package).is_empty() {
            return Ok(());
        }
        if !stop_unused() {
            return Err(in_use());
        }
        let there = if has_a_second() { scan_now()? } else { Vec::new() };
        if there.iter().any(|g| g.native_id() == package) {
            let kept = keep_saves(ctx, package, saves)?;
            take_out(ctx, package, saves, kept)?;
        } else if saves {
            for old in all_kept(package) {
                crate::trash::put_new(&old)?;
            }
        }
        if has_a_second() && scan_now()?.is_empty() {
            // (most of its files are its own users': the runtime deletes them)
            call(ctx, &["purge".as_ref()], false)?;
            let _ = std::fs::remove_dir_all(home());
        }
        Ok(())
    })
}

// ------------------------------------------------------------------------------------------------------------- options

/// A game's options in the sidebar.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Options {
    /// No network at all: as an older Pogue has it, and kept as `net` says (`settled`).
    block_net: bool,
    /// What it may reach, where it isn't as in Settings.
    #[serde(flatten, with = "crate::netlimit::saved")]
    pub net: Option<Net>,
    /// Start in a window rather than full screen.
    pub windowed: bool,
}

impl Options {
    fn file() -> PathBuf {
        dir().join("options.json")
    }
    fn all() -> BTreeMap<String, Options> {
        util::read_options(&Self::file())
    }
    fn save_all(all: &BTreeMap<String, Options>) -> Result<(), String> {
        util::write_options(&Self::file(), all)
    }
    /// Whether what was chosen for this game can be read.
    pub fn check(package: &str) -> Result<(), String> {
        util::check_options::<Options>(&Self::file(), package)
    }
    /// The options of the game with this package name.
    pub fn load(package: &str) -> Options {
        Self::all().remove(package).unwrap_or_default().settled()
    }
    /// (an older Pogue only knows whether there is no network: what it says about that is newer)
    fn settled(mut self) -> Options {
        if self.block_net {
            // (beside "remote" too, which an older Pogue doesn't know)
            self.net = self.net.filter(|n| *n == Net::Remote).or(Some(Net::None));
        } else if self.net == Some(Net::None) {
            self.net = None;
        }
        self
    }
    pub fn save(&self, package: &str) -> Result<(), String> {
        Self::check(package)?;
        let mut all = Self::all();
        if self.net.is_none() && !self.windowed {
            all.remove(package);
        } else {
            all.insert(package.to_string(), Options { block_net: matches!(self.net, Some(Net::None | Net::Remote)), ..self.clone() });
        }
        Self::save_all(&all)
    }
}

// ------------------------------------------------------------------------------------------------------------- playing

/// The option that keeps Android to the local network (waydroid-pogue from its sixth release).
const LOCAL_NETWORK: &str = "--local-network";

/// And the one that keeps it to the internet.
const INTERNET_ONLY: &str = "--internet-only";

/// Whether the Android support that is here has it.
pub fn knows_local_network() -> bool {
    help_has(LOCAL_NETWORK)
}

/// The same for the other one, which it says in its version.
fn knows_internet_only() -> bool {
    runtime_can("internet-only")
}

/// Whether the runtime that is here says that it has this.
fn runtime_can(what: &str) -> bool {
    command().args(["version", "--json"]).stdin(Stdio::null()).output().is_ok_and(|o| can(&o.stdout, what))
}

fn can(said: &[u8], what: &str) -> bool {
    serde_json::from_slice::<serde_json::Value>(said).is_ok_and(|v| v["can"].as_array().is_some_and(|all| all.iter().any(|c| c == what)))
}

fn too_old_for(net: Net) -> String {
    t!("What Android games run on can't limit a game to \"{level}\" yet. Update it in Settings, under Updates, or choose another network setting for this game.", level = crate::i18n::tr(net.label()))
}

/// Whether it keeps a controller to one start.
pub fn knows_controllers() -> bool {
    help_has("--controller")
}

/// The controllers plugged in, by the ids it takes.
pub fn controllers() -> Vec<crate::consoles::Controller> {
    let out = command().arg("controllers").stdin(Stdio::null()).output();
    out.ok().filter(|o| o.status.success()).and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default()
}

/// Whether a second Android can run beside the first, with games and saves of its own. (An older one only says its version.)
pub fn knows_a_second() -> bool {
    let said = command().args(["version", "--json"]).stdin(Stdio::null()).output().map(|o| o.stdout).unwrap_or_default();
    ["second-home", "with", "install-from"].iter().all(|w| can(&said, w))
}

/// Player 2's Android has the game as the first one has it, and the saves that were kept from before.
fn ready_for_the_second(g: &Game) -> Result<(), String> {
    let (ctx, package) = (Ctx::quiet(), g.native_id());
    // (both were started, and the first one is the one that unpacks Android)
    let unpacked = || IMAGES.iter().all(|n| home_of(1).join("rootfs").join(format!("{n}.stamp")).is_file());
    while !unpacked() && play::running(&g.id).is_some() && !play::stop_requested() {
        std::thread::sleep(Duration::from_millis(250));
    }
    let was_there = has_a_second() && scan_now()?.iter().any(|o| o.id == g.id);
    call(&ctx, &["install".as_ref(), "--from".as_ref(), home_of(1).as_os_str(), package.as_ref()], false)?;
    if !was_there {
        if let Err(e) = put_saves_back(&ctx, package, &g.title) {
            eprintln!("pogue: player 2's saves of {package} couldn't be put back: {e}");
        }
    }
    Ok(())
}

/// Whether it keeps games from the network by name, one at a time.
fn knows_names() -> bool {
    help_has("disablenet")
}

fn help_has(word: &str) -> bool {
    command().arg("--help").stdin(Stdio::null()).output()
        .is_ok_and(|o| [&o.stdout, &o.stderr].into_iter().any(|t| String::from_utf8_lossy(t).contains(word)))
}

/// What the runtime has for one game.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Access {
    Enabled,
    Disabled,
    /// As for all of its games.
    Default,
}

/// An installed game as the runtime lists it with its access.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Reach {
    package: String,
    internet: Access,
    internet_allowed: bool,
}

fn reaches() -> Result<Vec<Reach>, String> {
    let out = command().args(["packages", "--json"]).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(last_message(&String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("waydroid-pogue: {e}")) // not translated: a program's name and the error
}

/// The games Pogue keeps from the network by name, each with what the runtime had for it before. What the player told the runtime
/// itself isn't among them, and Pogue never takes that back.
fn kept_out() -> BTreeMap<String, Access> {
    std::fs::read(kept_out_file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}
fn kept_out_file() -> PathBuf {
    dir().join("kept-out.json")
}

/// Android runs as a whole: while one game is played online, others could go online by themselves. So each that may not use the
/// internet is kept from it by name, whichever is played. Gives those that the player keeps from it with the runtime itself.
/// `playing`: the game that is started, when Android as a whole is kept to what it may reach.
fn keep_out(playing: Option<&str>) -> Result<Vec<String>, String> {
    let _alone = util::alone("android-kept-out");
    let (all, options) = (crate::settings::Settings::load().net_on(On::Android), Options::all());
    let may = |p: &str| playing == Some(p) || Options::check(p).is_ok() && options.get(p).and_then(|o| o.clone().settled().net).unwrap_or(all) == Net::Internet;
    let mut kept = kept_out();
    // (nothing to do, for most players)
    if all == Net::Internet && kept.is_empty() && !Options::file().exists() || !knows_names() {
        return Ok(Vec::new());
    }
    let games: Vec<Reach> = reaches()?.into_iter().filter(|g| safe_package(&g.package)).collect();
    let save = |kept: &BTreeMap<String, Access>| crate::consoles::write_json(&kept_out_file(), kept);
    let tell = |what: &str, package: &str| {
        let out = command().args([what, package]).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(()) } else { Err(last_message(&String::from_utf8_lossy(&out.stderr))) }
    };
    let was = kept.clone();
    kept.retain(|p, _| games.iter().any(|g| g.package == *p));
    let mut players = Vec::new();
    for g in &games {
        let ours = kept.get(&g.package).copied();
        match (may(&g.package), g.internet_allowed) {
            (false, true) => {
                // (noted first: one that is noted and isn't kept out is put right the next time)
                kept.insert(g.package.clone(), g.internet);
                save(&kept)?;
                tell("disablenet", &g.package)?;
            }
            (_, false) if ours.is_none() => players.push(g.package.clone()),
            (true, _) => if let Some(before) = ours {
                if g.internet == Access::Disabled {
                    tell(if before == Access::Enabled { "enablenet" } else { "defaultnet" }, &g.package)?;
                }
                kept.remove(&g.package);
                save(&kept)?;
            },
            _ => {}
        }
    }
    if kept != was {
        save(&kept)?;
    }
    Ok(players)
}

/// The same in the background, after a setting changed: a game that is played now, or an Android it runs beside, hears of it too.
pub fn keep_out_soon() {
    std::thread::spawn(|| {
        if installed() {
            if let Err(e) = keep_out(None) {
                eprintln!("pogue: Android's games and the network: {e}");
            }
        }
    });
}

/// What allows this game the internet again, where the player keeps it from that with the runtime itself.
pub fn kept_out_elsewhere(package: &str) -> Option<String> {
    if !installed() || !knows_names() || kept_out().contains_key(package) || reaches().ok()?.iter().find(|g| g.package == package)?.internet_allowed {
        return None;
    }
    let at = if paths::DEV { format!("{HOME_VAR}={} ", util::short(&home())) } else { String::new() };
    Some(format!("{at}{} enablenet {package}", util::short(&binary())))
}

/// Play a game from `--run`: Android starts, shows it, and stops when it ends.
/// `up`: told once the game is on the screen.
pub fn run(g: &Game, up: Option<&dyn Fn()>) -> play::Outcome {
    let session = match play::begin(&controllers::key(&g.id), &g.title) {
        Ok(s) => s,
        Err(o) => return o,
    };
    if let Some(why) = other_playing(&g.id) {
        return session.failed(1, why, None);
    }
    let Some(_lock) = lock_soon() else {
        return session.failed(1, working(), None);
    };
    if let Some(why) = unsupported() {
        return session.failed(1, why, None);
    }
    match controllers::as_player(1, check) {
        Ok(c) if !c.setup.is_empty() => {
            return session.failed(1, t!("this computer has to be set up for Android games first: open Pogue and start it from there").into(), None);
        }
        Ok(c) if c.display.is_none() && c.wayland.is_none() => {
            return session.failed(1, t!("Pogue couldn't reach the desktop to show it on").into(), None);
        }
        Ok(_) => {}
        Err(e) => return session.failed(1, e, None),
    }
    if !stop_unused() {
        return session.failed(1, in_use(), None);
    }
    let (log, file) = play::new_log(&controllers::key(&g.id));
    let mut cmd = command();
    cmd.arg("launch").arg(g.native_id()).stdin(Stdio::null()).process_group(0);
    cmd.envs(crate::consoles::overlay_env_of(crate::covericon::or_own(g.icon.as_deref(), &g.id, &g.title)));
    // the desktop finds the game's name and picture by its window
    if !crate::arcade::is_on() {
        crate::others::window_id(&g.id, &g.title, g.icon.as_deref());
    }
    if let Err(e) = Options::check(g.native_id()) {
        return session.failed(1, e, None);
    }
    let o = Options::load(g.native_id());
    let mut net = Net::of(o.net, None, On::Android);
    match net {
        Net::Lan if !knows_local_network() => return session.failed(1, too_old_for(net), None),
        Net::Remote if !knows_internet_only() => return session.failed(1, too_old_for(net), None),
        _ => {}
    }
    // (the second Android is told what the first one's games may do as it gets the game)
    match controllers::as_player(1, || keep_out((net == Net::Remote).then(|| g.native_id()))) {
        // (an option counts for more than what the player told the runtime itself)
        Ok(players) if matches!(net, Net::Lan | Net::Remote) && players.iter().any(|p| p == g.native_id()) => net = Net::None,
        Err(e) if net != Net::None => {
            let why = t!("Other Android games that may not use the internet couldn't be kept from it, so this game wasn't started: {e}", e);
            return session.failed(1, why, None);
        }
        _ => {}
    }
    match net {
        Net::Internet => {}
        Net::Remote => { cmd.arg(INTERNET_ONLY); }
        Net::Lan => { cmd.arg(LOCAL_NETWORK); }
        Net::None => { cmd.arg("--no-network"); }
    }
    if let Some(id) = controllers::given().filter(|id| id != crate::consoles::KEYBOARD) {
        cmd.arg("--controller").arg(id);
    }
    if controllers::player() > 1 {
        if let Err(e) = ready_for_the_second(g) {
            stop_unused();
            return session.failed(1, e, None);
        }
        if matches!(net, Net::Internet | Net::Lan) {
            // (the two find each other as on one local network)
            cmd.arg("--with").arg(home_of(1));
        } else {
            eprintln!("pogue: with this network setting the two players' games can't find each other");
        }
    }
    // (started from a full screen library: full screen whatever the game's own option says, as Windows games are)
    if controllers::windowed() || o.windowed && std::env::var(play::FULLSCREEN_VAR).as_deref() != Ok("1") {
        cmd.arg("--windowed");
    }
    match file.and_then(|f| Some((f.try_clone().ok()?, f))) {
        Some((a, b)) => { cmd.stdout(a).stderr(b); }
        None => { cmd.stdout(Stdio::null()).stderr(Stdio::null()); }
    }
    if play::stop_requested() {
        if controllers::player() > 1 {
            stop_unused();
        }
        return session.finish(0, true, None, None, None);
    }
    let started = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return session.failed(127, t!("couldn't start {command}: {error}", command = binary().display(), error = e), Some(log)),
    };
    session.started(child.id() as i32, None, None);
    let mut stopping: Option<Instant> = None;
    let mut up = up;
    let is_up = || std::fs::read_to_string(&log).is_ok_and(|l| is_up(&l, g.native_id()));
    let exit = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or(-1),
            Err(_) => break -1,
            Ok(None) => {}
        }
        match stopping {
            None if play::stop_requested() => {
                stopping = Some(Instant::now());
                if is_up() {
                    stop_android();
                } else {
                    // (an Android stopped now could be one that `launch` hasn't started yet: it ends that by itself, or is ended
                    // at once and leaves it to be stopped below)
                    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
                }
            }
            Some(t) if t.elapsed() > STOP_WAIT => {
                let _ = child.kill();
            }
            _ => {}
        }
        if up.is_some() && is_up() {
            if let Some(tell) = up.take() {
                tell();
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let stopped = stopping.is_some();
    // (player 2's was started before the game, to put it there: it doesn't end with it)
    if exit != 0 || controllers::player() > 1 {
        stop_unused();
    } else {
        drop_images();
    }
    if exit != 0 && !stopped {
        let said = String::from_utf8_lossy(&std::fs::read(&log).unwrap_or_default()).to_string();
        // it crashed, however long it was played: that time counts
        if let Some(why) = crash(&said) {
            return session.finish(exit, false, Some(log), None, Some(why));
        }
        // it never got going: say why, in its own words
        if started.elapsed() < Duration::from_secs(20) {
            return session.failed(exit, last_message(&said), Some(log));
        }
    }
    session.finish(if stopped { 0 } else { exit }, stopped, Some(log), None, None)
}

/// Whether the runtime says in this log that the game is on the screen.
fn is_up(log: &str, package: &str) -> bool {
    log.lines().any(|l| l.trim().strip_prefix("waydroid-pogue: ").and_then(|l| l.strip_prefix(package)).is_some_and(|l| l.starts_with(" launched ")))
}

// ----------------------------------------------------------------------------------------------- games in the file manager

/// What there is to do with a game's file.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Plan {
    Install,
    Update,
    /// This version is installed.
    Play,
    /// A newer one is.
    Keep,
    /// It can't update the one that is installed: it isn't signed, or somebody else signed it.
    Unsigned,
    OtherMakers,
}

/// A game's file, as the runtime sees it. The package may be empty.
#[derive(Deserialize, Debug)]
pub struct About {
    pub package: String,
    pub plan: Plan,
}

/// A game's file by a name that the runtime can take: a link to it, for as long as this is there, where its own isn't UTF-8.
struct Plain {
    path: PathBuf,
    folder: Option<PathBuf>,
}

impl Plain {
    fn of(file: &Path) -> Result<Plain, String> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if file.to_str().is_some() {
            return Ok(Plain { path: file.to_path_buf(), folder: None });
        }
        let folder = cache().join(format!("file-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let mut path = folder.join("game");
        if let Some(kind) = file.extension().and_then(|e| e.to_str()) {
            path.set_extension(kind);
        }
        let plain = Plain { path, folder: Some(folder.clone()) };
        // (one of a Pogue that was killed)
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).and_then(|()| std::os::unix::fs::symlink(std::path::absolute(file)?, &plain.path))
            .map_err(|e| format!("{}: {e}", folder.display()))?;
        Ok(plain)
    }
}

impl Drop for Plain {
    fn drop(&mut self) {
        if let Some(folder) = &self.folder {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// None: an older runtime can't tell, or this one couldn't. (Installing the file says why, if it can't be.)
pub fn about(file: &Path) -> Option<About> {
    if !runtime_can("about") {
        return None;
    }
    let file = Plain::of(file).map_err(|e| eprintln!("pogue: {e}")).ok()?;
    let out = command().arg("about").arg(&file.path).stdin(Stdio::null()).output().ok()?;
    if !out.status.success() {
        eprintln!("pogue: {}", String::from_utf8_lossy(&out.stderr).trim());
        return None;
    }
    let about: About = serde_json::from_slice(&out.stdout).map_err(|e| eprintln!("pogue: waydroid-pogue about: {e}")).ok()?;
    Some(about).filter(|a| a.package.is_empty() || safe_package(&a.package))
}

/// The runtime's small window, which counts as one of Pogue's. None: an older one has none.
pub fn window() -> Option<Command> {
    if !program_here() || !runtime_can("window") {
        return None;
    }
    let mut c = command();
    c.args(["window", "--class", crate::selfinstall::APP_ID]);
    let icon = crate::selfinstall::icon_file();
    if icon.is_file() {
        c.arg("--icon").arg(icon);
    }
    Some(c)
}

/// The games' own icons in file managers.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Icons {
    pub shown: bool,
    /// GNOME's file manager needs `allow` for them.
    pub setup: bool,
}

/// None: there is no runtime here that draws them.
pub fn icons() -> Option<Icons> {
    if paths::DEV || !program_here() || !runtime_can("icons") {
        return None;
    }
    let out = command().arg("icons").stdin(Stdio::null()).output().ok().filter(|o| o.status.success())?;
    serde_json::from_slice(&out.stdout).ok()
}

/// Have file managers show them, if they don't. Nobody is asked for a password for it.
pub fn icons_at_start() {
    if !crate::arcade::is_on() && icons().is_some_and(|i| !i.shown) {
        if let Err(e) = set_icons(true) {
            eprintln!("pogue: Android games' icons: {e}");
        }
    }
}

fn set_icons(on: bool) -> Result<(), String> {
    let out = command().args(["icons", if on { "--register" } else { "--unregister" }]).stdin(Stdio::null()).output()
        .map_err(|e| t!("couldn't start {command}: {error}", command = binary().display(), error = e))?;
    if out.status.success() { Ok(()) } else { Err(last_message(&String::from_utf8_lossy(&out.stderr))) }
}

/// The same because the player wants it: with the password, where GNOME's file manager needs that.
pub fn show_icons(ctx: &Ctx) -> Result<String, String> {
    set_icons(true)?;
    if icons().is_some_and(|i| i.setup) {
        allow(ctx)?;
        set_icons(true)?;
        if icons().is_some_and(|i| i.setup) {
            return Err(t!("the computer couldn't be set up for Android games ({left}): see Output", left = "icons"));
        }
    }
    Ok(t!("File managers show Android games' own icons").into())
}

/// Pogue goes from this computer.
pub fn forget_icons() {
    if icons().is_some() {
        if let Err(e) = set_icons(false) {
            eprintln!("pogue: Android games' icons: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files() {
        assert!(["a.apk", "B.XAPK", "c.apks", "d.ApkM"].iter().all(|f| is_game_file(Path::new(f))));
        assert!(!is_game_file(Path::new("a.appx")) && !is_game_file(Path::new("apk")));
    }

    #[test]
    fn network_choices() {
        let read = |t: &str| serde_json::from_str::<Options>(t).unwrap().settled().net;
        assert_eq!(read(r#"{"block_net":true,"windowed":true}"#), Some(Net::None));
        assert_eq!(read(r#"{"block_net":false,"windowed":true}"#), None);
        assert_eq!(read(r#"{"block_net":false,"net":"lan"}"#), Some(Net::Lan));
        // an older Pogue changed it since
        assert_eq!(read(r#"{"block_net":true,"net":"lan"}"#), Some(Net::None));
        assert_eq!(read(r#"{"block_net":false,"net":"none"}"#), None);
        assert_eq!(read(r#"{"net":"something new"}"#), None);
        // one that an older Pogue takes for no network
        let o = Options { net: Some(Net::Remote), block_net: true, windowed: true };
        let t = serde_json::to_string(&o).unwrap();
        assert!(t.contains(r#""block_net":true"#) && t.contains(r#""net":"none""#));
        assert_eq!(read(&t), Some(Net::Remote));
        assert_eq!(read(r#"{"block_net":false,"net":"none","net_level":"remote"}"#), Some(Net::Remote));
        assert!(can(br#"{"version":"9","can":["a","internet-only"]}"#, "internet-only") && !can(br#"{"version":"9"}"#, "internet-only") && !can(b"9", "internet-only"));
    }

    #[test]
    fn files_as_the_runtime_sees_them() {
        let plan = |w: &str| serde_json::from_str::<About>(&format!(r#"{{"package":"org.x","plan":"{w}"}}"#)).map(|a| a.plan).ok();
        assert_eq!(["install", "update", "play", "keep", "unsigned", "other-makers", "something new"].map(plan),
            [Some(Plan::Install), Some(Plan::Update), Some(Plan::Play), Some(Plan::Keep), Some(Plan::Unsigned), Some(Plan::OtherMakers), None]);
        assert!(is_up("waydroid-pogue: Android booted\nwaydroid-pogue: org.x launched 812 ms after the request\n", "org.x"));
        assert!(!is_up("waydroid-pogue: org.x.y launched 812 ms after the request\n", "org.x") && !is_up("org.x launched 1 ms", "org.x"));
    }

    #[test]
    fn games_as_the_runtime_lists_them() {
        let l = read_games(r#"[{"package":"com.GeoffWoollams.Kye","label":" Kye ","version":"3.1.0014","icon":"/nowhere.png","updated":5},
            {"package":"../x","label":"no","version":"1","icon":null}]"#).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].id.as_str(), l[0].title.as_str(), l[0].version.as_deref()), ("android:com.GeoffWoollams.Kye", "Kye", Some("3.1.0014")));
        assert!(l[0].icon.is_none() && l[0].is_own() && l[0].native_id() == "com.GeoffWoollams.Kye");
        assert!(!safe_package("a..b") && !safe_package("-x") && !safe_package("") && safe_package("org.a_b.C1"));
    }

    #[test]
    fn what_a_processor_needs() {
        assert_eq!(needed("ndk"), ["runtime", "system", "vendor", "addon/ndk"]);
        assert_eq!(needed("houdini"), ["runtime", "system", "vendor", "addon/houdini"]);
    }

    #[test]
    fn reasons() {
        assert_eq!(last_message("Android booted\nwaydroid-pogue: starting networking (pasta): no\n"), "starting networking (pasta): no");
        assert!(crash("waydroid-pogue: Android booted\nwaydroid-pogue: the game crashed: it needs WebView\n").unwrap().contains("incomplete"));
        assert_eq!(crash("waydroid-pogue: the game crashed\nwaydroid-pogue: Android stopped\n").as_deref(), Some("it crashed"));
        assert_eq!(crash("the game crashed\nwaydroid-pogue: com.a.b did not start"), None);
        assert!(last_message("waydroid-pogue: installing x: install failed: Failure [INSTALL_FAILED_VERSION_DOWNGRADE: y]").contains("newer version"));
    }
}
