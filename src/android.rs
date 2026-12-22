//! Android games (.apk, .xapk, .apks, .apkm), run by waydroid-pogue: a small Android of its own that shows only the
//! game's window and stops when the game ends. Nothing of it is downloaded before the first Android game is added.
//!
//! What it needs is listed in `downloads_waydroid.txt` in waydroid-pogue's repository (one line each: name, version,
//! SHA-256, the oldest Pogue it is for, where it is), the last line of a name that this Pogue can use winning:
//! - `runtime`: the program itself, unpacked into `runtime/` in Pogue's Android folder (always the same path: a
//!   computer's AppArmor profile, made by its `setup`, names it);
//! - `system`, `vendor`: Android's images, unpacked into its own folder's `images/` and, by itself, on its next start
//!   into `rootfs/`: the images go then;
//! - `addon/...`: the ARM translator this computer's processor needs, and WebView if the player wants it.
//!
//! Every download is kept by its SHA-256 in `~/.cache/pogue/android/` until it is in place: one interrupted carries on
//! from there, and the offline installer puts all of them there beforehand (with the list), so no internet is needed.
//!
//! Only one Android runs at a time. Whoever starts it (a game, an install, an uninstall, an update being put in
//! place) holds `lock` in Pogue's Android folder, which goes with the process.
use crate::jobs::Ctx;
use crate::others::{Game, Source};
use crate::{github, paths, play, util};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const EXTENSIONS: [&str; 4] = ["apk", "xapk", "apks", "apkm"];

const LIST_URL: &str = "https://raw.githubusercontent.com/geoffwoollams/waydroid-pogue/master/downloads_waydroid.txt";
const LIST_FILE: &str = "downloads_waydroid.txt";
/// For testing: another list (a file or an address), whose own sources may be files and plain http.
const LIST_VAR: &str = "POGUE_TEST_ANDROID_LIST";
/// For testing: another folder for the runtime's own files.
const HOME_VAR: &str = "WAYDROID_POGUE_HOME";
const WEBVIEW: &str = "addon/webview";
/// Room for the downloads, the images and what is unpacked from them, together.
const ROOM: u64 = 3_300_000_000;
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
/// The runtime's own files: images, add-ons, the games and their saves.
fn home() -> PathBuf {
    std::env::var_os(HOME_VAR).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| paths::data_home().join("waydroid-pogue"))
}
fn cache() -> PathBuf {
    paths::gui_cache().join("android")
}

// ----------------------------------------------------------------------------------------------------- what's in place

/// What is in place, by its name in the list.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
struct Installed {
    parts: BTreeMap<String, Part>,
    /// Everything needed was put in place once.
    ready: bool,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
struct Part {
    version: String,
    sha256: String,
}

impl Installed {
    fn file() -> PathBuf {
        dir().join("installed.json")
    }
    fn load() -> Installed {
        std::fs::read(Self::file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }
    fn save(&self) -> Result<(), String> {
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(dir()).and_then(|_| util::write_atomic(&Self::file(), &data)).map_err(|e| format!("{}: {e}", Self::file().display()))
    }
    fn has(&self, e: &Entry) -> bool {
        self.parts.get(&e.name).is_some_and(|p| p.sha256 == e.sha256)
    }
    fn set(&mut self, e: &Entry) -> Result<(), String> {
        self.parts.insert(e.name.clone(), Part { version: e.version.clone(), sha256: e.sha256.clone() });
        self.save()
    }
}

/// Android games can be installed and played (what they need was downloaded and put in place).
pub fn installed() -> bool {
    binary().is_file() && Installed::load().ready
}

/// The runtime's version, for reports.
pub fn version() -> Option<String> {
    Installed::load().parts.get("runtime").map(|p| p.version.clone())
}

pub fn has_webview() -> bool {
    Installed::load().parts.contains_key(WEBVIEW)
}

// ------------------------------------------------------------------------------------------------------------ the list

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    name: String,
    version: String,
    sha256: String,
    sources: Vec<String>,
}

/// The list's entries for a Pogue of this version: for each name, the last line it can use.
fn parse(text: &str, pogue: &str, testing: bool) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let [name, version, sha256, min, sources @ ..] = f.as_slice() else { continue };
        let sources: Vec<String> = sources.iter().filter(|s| testing || s.starts_with("https://")).map(|s| s.to_string()).collect();
        if github::parse_sha256(sha256).is_none() || github::newer(min, pogue) {
            continue;
        }
        out.retain(|e| e.name != *name);
        out.push(Entry { name: name.to_string(), version: version.to_string(), sha256: sha256.to_lowercase(), sources });
    }
    out
}

fn entry<'a>(list: &'a [Entry], name: &str) -> Result<&'a Entry, String> {
    list.iter().find(|e| e.name == name).ok_or_else(|| t!("the list of downloads has no {name} for this Pogue", name))
}

fn test_list() -> Option<String> {
    std::env::var(LIST_VAR).ok().filter(|v| !v.is_empty())
}

fn read_list(text: &str) -> Vec<Entry> {
    parse(text, crate::selfinstall::VERSION, test_list().is_some())
}

/// The list as it is online now.
fn online_list() -> Result<Vec<Entry>, String> {
    let at = test_list();
    let text = match &at {
        Some(p) if !p.contains("://") => std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?,
        _ => github::fetch_text(at.as_deref().unwrap_or(LIST_URL))?,
    };
    let list = read_list(&text);
    entry(&list, "runtime")?;
    Ok(list)
}

/// The list the offline installer left, if every file it needs for these names is there (or in place) too.
fn offline_list(webview: bool) -> Option<Vec<Entry>> {
    let list = read_list(&std::fs::read_to_string(cache().join(LIST_FILE)).ok()?);
    let have = Installed::load();
    let whole = needed(translator_guess(), webview).iter()
        .all(|n| entry(&list, n).is_ok_and(|e| have.has(e) || cache().join(&e.sha256).is_file()));
    whole.then_some(list)
}

/// The same for the first set-up with WebView, when the files left there are all but WebView's: only that is downloaded.
fn offline_list_but_webview() -> Option<Vec<Entry>> {
    offline_list(false).filter(|l| entry(l, WEBVIEW).is_ok())
}

/// The names in the list that games need here.
fn needed(translator: &str, webview: bool) -> Vec<&'static str> {
    let mut v = vec!["runtime", "system", "vendor"];
    v.extend(translator_files(translator));
    if webview {
        v.push(WEBVIEW);
    }
    v
}

fn translator_files(translator: &str) -> &'static [&'static str] {
    match translator {
        "ndk" => &["addon/ndk"],
        // the ICU libraries laid over the translator's own: in this order
        _ => &["addon/houdini", "addon/icu70-arm"],
    }
}

/// Which ARM translator the runtime will ask for, before it is there to say so: Google's for AMD's processors only
/// (its licence), Intel's for the rest.
fn translator_guess() -> &'static str {
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    if info.lines().any(|l| l.starts_with("vendor_id") && l.contains("AuthenticAMD")) { "ndk" } else { "houdini" }
}

/// About how big each download is: the list doesn't say.
fn about_size(name: &str) -> u64 {
    match name {
        "runtime" => 1_100_000,
        "system" => 233_000_000,
        "vendor" => 97_500_000,
        "addon/houdini" => 75_200_000,
        "addon/icu70-arm" => 3_700_000,
        "addon/ndk" => 17_900_000,
        WEBVIEW => 157_100_000,
        _ => 50_000_000,
    }
}

/// About how much adding the first Android game downloads (nothing, when the offline installer left it all here).
pub fn download_size(webview: bool) -> u64 {
    if offline_list(webview).is_some() {
        return 0;
    }
    if webview && offline_list_but_webview().is_some() {
        return webview_size();
    }
    needed(translator_guess(), webview).iter().map(|n| about_size(n)).sum()
}

pub fn webview_size() -> u64 {
    about_size(WEBVIEW)
}

// ---------------------------------------------------------------------------------------------------------- downloading

fn stopped() -> String {
    t!("cancelled: what was downloaded is kept, and carries on from there next time").to_string()
}

/// The file with this entry's checksum: the one here already, or downloaded from the first source that gives it. One
/// cut short carries on where it stopped. `progress` gets the bytes there so far.
fn fetch(ctx: &Ctx, e: &Entry, progress: &mut dyn FnMut(u64)) -> Result<PathBuf, String> {
    let dest = cache().join(&e.sha256);
    if dest.is_file() {
        if github::sha256_file(&dest)? == e.sha256 {
            return Ok(dest);
        }
        let _ = std::fs::remove_file(&dest);
    }
    std::fs::create_dir_all(cache()).map_err(|err| format!("{}: {err}", cache().display()))?;
    let part = cache().join(format!("{}.part", e.sha256));
    let mut why = t!("nowhere to download it from").to_string();
    for url in &e.sources {
        // a line dropped a few times over a big file: carried on each time
        for attempt in 0..4 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_secs(if test_list().is_some() { 0 } else { attempt * 2 }));
            }
            if ctx.cancelled() {
                return Err(stopped());
            }
            let before = part.metadata().map(|m| m.len()).unwrap_or(0);
            match fetch_from(ctx, url, &part, progress) {
                Ok(()) => {
                    if github::sha256_file(&part)? == e.sha256 {
                        std::fs::rename(&part, &dest).map_err(|err| format!("{}: {err}", dest.display()))?;
                        return Ok(dest);
                    }
                    // not the right file, or carried on from another one: from the start once, then the next source
                    let _ = std::fs::remove_file(&part);
                    why = t!("{url}: not the right file (its SHA-256 doesn't match)", url);
                    if before == 0 {
                        break;
                    }
                }
                Err(_) if ctx.cancelled() => return Err(stopped()),
                Err(err) => {
                    why = err;
                    // nothing came this time: another try gives the same
                    if part.metadata().map(|m| m.len()).unwrap_or(0) == before {
                        break;
                    }
                }
            }
            ctx.line(why.clone());
        }
    }
    Err(t!("couldn't download {name}: {why}", name = e.name, why))
}

/// Download `url` to `part`, after what `part` has already.
fn fetch_from(ctx: &Ctx, url: &str, part: &Path, progress: &mut dyn FnMut(u64)) -> Result<(), String> {
    ctx.line(url);
    let mut have = part.metadata().map(|m| m.len()).unwrap_or(0);
    let mut reader: Box<dyn Read> = if let Some(p) = Path::new(url).is_absolute().then(|| Path::new(url)) {
        have = 0;
        let file = std::fs::File::open(p).map_err(|e| format!("{url}: {e}"))?; // not translated: a file's path and the system's error
        Box::new(file)
    } else {
        let mut req = github::agent().get(url);
        if have > 0 {
            req = req.set("Range", &format!("bytes={have}-"));
        }
        match req.call() {
            Ok(r) => {
                if r.status() != 206 {
                    have = 0; // the whole file again
                }
                Box::new(r.into_reader())
            }
            // everything was here already
            Err(ureq::Error::Status(416, _)) if have > 0 => return Ok(()),
            Err(e) => return Err(t!("download failed: {url}: {e}", url, e)),
        }
    };
    let mut out = std::fs::OpenOptions::new().create(true).write(true).append(have > 0).truncate(have == 0).open(part)
        .map_err(|e| format!("{}: {e}", part.display()))?;
    let mut buf = vec![0u8; 1 << 16];
    let mut last = Instant::now();
    progress(have);
    loop {
        if ctx.cancelled() {
            return Err(stopped());
        }
        let n = reader.read(&mut buf).map_err(|e| t!("download interrupted: {e}", e))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).map_err(|e| format!("{}: {e}", part.display()))?;
        have += n as u64;
        if last.elapsed().as_millis() > 100 {
            progress(have);
            last = Instant::now();
        }
    }
    progress(have);
    Ok(())
}

fn free_space(p: &Path) -> Option<u64> {
    let there = p.ancestors().find(|a| a.exists())?;
    let c = std::ffi::CString::new(there.as_os_str().as_encoded_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

/// Download and put in place what Android games need, or what is newer than what's here. `webview`: that too (it
/// stays once it is there). Games keep starting while it downloads; it is put in place once none is running.
pub fn set_up(ctx: &Ctx, webview: bool) -> Result<String, String> {
    let first = !installed();
    let webview = webview || has_webview();
    ctx.step(t!("Looking for what to download"));
    if first && free_space(&home()).is_some_and(|f| f < ROOM) {
        return Err(t!("there isn't enough room in {folder}: Android games need {size} free to set up", folder = home().display(), size = util::human_size(ROOM)));
    }
    // what the offline installer left comes first, except to look for something newer
    let offline = if first || !has_webview() && webview { offline_list(webview) } else { None };
    let but_webview = if first && webview && offline.is_none() { offline_list_but_webview() } else { None };
    let webview_only = but_webview.is_some();
    let list = match offline.or(but_webview) {
        Some(l) => l,
        None => online_list().map_err(|e| t!("couldn't get the list of downloads: {e}", e))?,
    };
    // the runtime says which translator this processor needs
    let guess = needed(translator_guess(), webview);
    let here = |e: &Entry| cache().join(&e.sha256).is_file();
    let total = |names: &[&str], have: &Installed| -> u64 {
        names.iter().filter_map(|n| entry(&list, n).ok()).filter(|e| !have.has(e) && !here(e)).map(|e| about_size(&e.name)).sum::<u64>().max(1)
    };
    let mut have = Installed::load();
    if !binary().is_file() {
        have.parts.remove("runtime");
    }
    if !first && !images_there() {
        have.parts.retain(|k, _| k != "system" && k != "vendor");
    }
    let mut all = total(&guess, &have);
    let mut done = 0u64;
    let mut get = |name: &str, all: u64| -> Result<PathBuf, String> {
        let e = entry(&list, name)?;
        ctx.step(t!("Downloading ({size})", size = util::human_size(all)));
        let size = if here(e) { 0 } else { about_size(name) };
        let f = fetch(ctx, e, &mut |n| ctx.progress(Some(((done + n.min(size)) as f32 / all as f32).min(1.0))))?;
        done += size;
        Ok(f)
    };
    let runtime = entry(&list, "runtime")?;
    if first && !have.has(runtime) {
        let f = get("runtime", all)?;
        let _lock = lock_waiting(ctx)?;
        put_runtime(&f)?;
        have.set(runtime)?;
        let _ = std::fs::remove_file(f);
    }
    let names = needed(&check()?.translator, webview);
    if names != guess {
        all = total(&names, &have).max(1);
    }
    let mut files: BTreeMap<&str, PathBuf> = BTreeMap::new();
    let mut todo: Vec<&str> = names.iter().copied().filter(|n| entry(&list, n).map_or(true, |e| !have.has(e))).collect();
    // an add-on made of two files is made from both again
    let translator = translator_files(&check()?.translator);
    if translator.iter().any(|n| todo.contains(n)) {
        for n in translator {
            if !todo.contains(n) {
                todo.push(n);
            }
        }
    }
    for n in &todo {
        match get(n, all) {
            Ok(f) => { files.insert(n, f); }
            // (no internet, and all the rest is here: games can be played, and it can be added later)
            Err(e) if webview_only && *n == WEBVIEW && !ctx.cancelled() => {
                ctx.warning(t!("Web pages couldn't be added: {e}. You can add them later in a game's Options.", e));
            }
            Err(e) => return Err(e),
        }
    }
    if !todo.is_empty() {
        let _lock = lock_waiting(ctx)?;
        let _ = std::fs::create_dir_all(home());
        // the runtime and the images belong together (one of another release hangs at the start): everything is unpacked
        // before any of it changes places, so that a cancelled or failed update leaves what was there
        let images: Vec<&str> = ["system", "vendor"].into_iter().filter(|n| files.contains_key(n)).collect();
        let image = |n: &str| home().join("images").join(format!("{n}.img"));
        let unpacked = images.iter().try_for_each(|n| {
            ctx.step(t!("Unpacking"));
            unpack_image(ctx, &files[n], &image(n).with_extension("img.new"))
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
            if let Some(f) = files.get("runtime") {
                put_runtime(f)?;
            }
            for n in &images {
                std::fs::rename(image(n).with_extension("img.new"), image(n)).map_err(|e| format!("{}: {e}", image(n).display()))?;
            }
            for n in images.iter().copied().chain(files.contains_key("runtime").then_some("runtime")) {
                have.set(entry(&list, n)?)?;
            }
            have.ready = was;
            have.save()?;
        }
        let mut add = |names: &[&str]| -> Result<(), String> {
            let zips: Vec<&PathBuf> = names.iter().filter_map(|n| files.get(n)).collect();
            if zips.is_empty() {
                return Ok(());
            }
            ctx.step(t!("Unpacking"));
            ctx.progress(None);
            let addon = names[0].trim_start_matches("addon/");
            let mut args = vec!["addon".as_ref(), "add".as_ref(), addon.as_ref()];
            args.extend(zips.iter().map(|z| z.as_os_str()));
            call(ctx, &args, false)?;
            for n in names {
                have.set(entry(&list, n)?)?;
            }
            Ok(())
        };
        add(translator)?;
        add(&[WEBVIEW])?;
    }
    if !have.ready {
        have.ready = true;
        have.save()?;
    }
    for f in files.values() {
        let _ = std::fs::remove_file(f);
    }
    look_again(ctx);
    // what an older list's downloads left half done
    for e in std::fs::read_dir(cache()).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "part")) {
        let _ = std::fs::remove_file(e.path());
    }
    Ok(if first { t!("Android games are ready to be added").into() } else if webview && todo == [WEBVIEW] { t!("Android games can show web pages now").into() }
       else { t!("What Android games run on is up to date").into() })
}

/// Games installed with an earlier waydroid-pogue, before it kept a list of them (apps.json): Android is asked for it, once.
fn look_again(ctx: &Ctx) {
    if !home().join("data").is_dir() || home().join("apps.json").exists() || !check().is_ok_and(|c| c.setup.is_empty()) {
        return;
    }
    let Ok(_lock) = lock_waiting(ctx) else { return };
    ctx.step(t!("Looking for Android games installed before"));
    ctx.progress(None);
    let r = call(ctx, &["apps".as_ref(), "--refresh".as_ref()], true);
    stop_android();
    match r {
        Ok(_) => ctx.ui(crate::jobs::UiEvent::RefreshApps { select: None }),
        Err(e) => ctx.warning(e),
    }
}

/// Whether something newer than what is in place is out.
pub fn outdated() -> Result<bool, String> {
    let have = Installed::load();
    Ok(online_list()?.iter().any(|e| have.parts.contains_key(&e.name) && !have.has(e)))
}

/// Unpack the runtime's archive over the one there, at the same path.
fn put_runtime(archive: &Path) -> Result<(), String> {
    let new = dir().join(format!(".runtime.new.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(|e| format!("{}: {e}", new.display()))?;
    let r = (|| {
        let out = Command::new("tar").arg("-xJf").arg(archive).arg("-C").arg(&new).arg("--no-same-owner").stdin(Stdio::null()).output()
            .map_err(|e| t!("couldn't start {command}: {error}", command = "tar", error = e))?;
        if !out.status.success() || !util::is_executable(&new.join("waydroid-pogue")) {
            return Err(t!("couldn't unpack {file}: {e}", file = archive.display(), e = String::from_utf8_lossy(&out.stderr).trim()));
        }
        let to = dir().join("runtime");
        let old = dir().join(".runtime.old");
        let _ = std::fs::remove_dir_all(&old);
        if to.exists() {
            std::fs::rename(&to, &old).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&new, &to).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&new);
    r
}

/// Unpack an image (with the system's xz: they are packed with its x86 filter) into this file.
fn unpack_image(ctx: &Ctx, xz: &Path, to: &Path) -> Result<(), String> {
    let folder = to.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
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
            ctx.progress(Some((m.len() as f32 / all.max(1) as f32).min(1.0)));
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
    wayland: Option<String>,
}

pub fn check() -> Result<Check, String> {
    let out = command().arg("check").stdin(Stdio::null()).output().map_err(|e| t!("couldn't start {command}: {error}", command = binary().display(), error = e))?;
    if !out.status.success() {
        return Err(last_message(&String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("waydroid-pogue check: {e}")) // not translated: a program's name and the error
}

/// Why Android games can't run on this desktop, if they can't.
pub fn unsupported() -> Option<String> {
    // the library itself runs under XWayland, its Wayland display put aside (main.rs)
    let wayland = ["UWP_GUI_SAVED_WAYLAND_DISPLAY", "WAYLAND_DISPLAY"].iter().any(|v| std::env::var_os(v).is_some_and(|d| !d.is_empty()))
        || std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| Path::new(&d).join("wayland-0").exists());
    if !wayland {
        return Some(t!("Android games need a Wayland desktop, and this one is X11. Choose a Wayland session when you log in to play them.").to_string());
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

fn command() -> Command {
    let mut c = Command::new(binary());
    util::restore_env(&mut c).env(HOME_VAR, home());
    c
}

/// The runtime's last message, for the player: what it says of itself after its name.
fn last_message(stderr: &str) -> String {
    let line = stderr.lines().rev().map(str::trim).find(|l| l.starts_with("waydroid-pogue: "))
        .or_else(|| stderr.lines().rev().map(str::trim).find(|l| !l.is_empty())).unwrap_or("");
    explain(line.trim_start_matches("waydroid-pogue: "))
}

/// The runtime's last words when a game crashed, and when it did for want of WebView.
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
        t!("it crashed because it needs support for web pages: add that in the game's Options, then play it again").into()
    } else if e == CRASHED {
        t!("it crashed").into()
    } else if has("INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
        t!("the version installed is signed by somebody else: uninstall it first (its saves go too)").into()
    } else if has("INSTALL_FAILED_VERSION_DOWNGRADE") {
        t!("a newer version is installed: uninstall it first (its saves go too)").into()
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
/// is stopped if the player cancels.
fn call(ctx: &Ctx, args: &[&std::ffi::OsStr], android: bool) -> Result<String, String> {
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
            stop_android();
            let _ = child.kill();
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

fn stop_android() {
    if binary().is_file() {
        let _ = command().arg("stop").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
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
        if let Some(_lock) = try_lock() {
            stop_android();
        }
    }
}

/// Android running for `key` goes too when it is killed (play.rs).
pub fn force_stop(key: &str) {
    if crate::others::source_of(key) == Some(Source::Android) {
        stop_android();
    }
}

// ------------------------------------------------------------------------------------------------------ one at a time

pub struct Lock(#[allow(dead_code)] std::fs::File);

/// Android for this process alone, until the lock is dropped.
fn try_lock() -> Option<Lock> {
    let _ = std::fs::create_dir_all(dir());
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir().join("lock")).ok()?;
    (unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(Lock(f))
}

/// The Android game being played, other than `id`: its id.
fn playing(id: &str) -> Option<String> {
    play::all_running().into_iter().find(|k| k != id && crate::others::source_of(k) == Some(Source::Android))
}

/// Why another Android game can't start now, if it can't.
pub fn busy(id: &str) -> Option<String> {
    other_playing(id).or_else(|| try_lock().is_none().then(working))
}

fn other_playing(id: &str) -> Option<String> {
    let other = playing(id)?;
    let title = find(&other).map(|g| g.title).unwrap_or(other);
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

fn lock_waiting(ctx: &Ctx) -> Result<Lock, String> {
    let mut said = false;
    loop {
        if let Some(l) = try_lock() {
            return Ok(l);
        }
        if ctx.cancelled() {
            return Err(t!("cancelled").into());
        }
        if !said {
            said = true;
            ctx.progress(None);
            ctx.step(match playing("").and_then(|k| find(&k)) {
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
        known: None,
        version: Some(l.version).filter(|v| !v.is_empty()),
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
    if !installed() {
        return Vec::new();
    }
    let out = command().arg("apps").stdin(Stdio::null()).stderr(Stdio::null()).output();
    out.ok().filter(|o| o.status.success()).and_then(|o| read_games(&String::from_utf8_lossy(&o.stdout)).ok()).unwrap_or_default()
}

pub fn find(id: &str) -> Option<Game> {
    scan().into_iter().find(|g| g.id == id)
}

/// Install these files, each a game (a bundle's parts are one). What came of it: the games installed, and what went wrong
/// with the others, by file name.
pub fn install(ctx: &Ctx, files: &[PathBuf], launcher: bool) -> Result<String, String> {
    let _lock = lock_waiting(ctx)?;
    stop_android(); // one left by a Pogue that was killed
    let (mut games, mut failed): (Vec<Game>, Vec<String>) = (Vec::new(), Vec::new());
    for (i, f) in files.iter().enumerate() {
        let name = f.file_name().unwrap_or_default().to_string_lossy().to_string();
        ctx.step(t!("Installing {title}", title = name));
        ctx.progress((files.len() > 1).then(|| i as f32 / files.len() as f32));
        match call(ctx, &["install".as_ref(), f.as_os_str()], true).and_then(|out| read_games(&out)) {
            Ok(g) => games.extend(g),
            Err(e) => failed.push(t!("{name}: {message}", name, message = e)),
        }
        if ctx.cancelled() {
            break;
        }
    }
    stop_android();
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
    if !failed.is_empty() {
        return Err(failed.join("; "));
    }
    let titles = util::and_list(&games.iter().map(|g| g.title.clone()).collect::<Vec<_>>());
    Ok(tn!(games.len(), "{titles} is installed.", "{titles} are installed.", titles))
}

/// Uninstall a game, its saves with it, and what Pogue kept of it.
pub fn uninstall(ctx: &Ctx, id: &str, title: &str) -> Result<String, String> {
    let _lock = lock_waiting(ctx)?;
    stop_android();
    let package = id.split_once(':').map(|x| x.1).filter(|p| safe_package(p)).ok_or_else(|| id.to_string())?;
    ctx.step(t!("Removing {title}", title));
    let r = call(ctx, &["uninstall".as_ref(), package.as_ref()], true);
    stop_android();
    r?;
    drop_images();
    crate::others::remove_launcher(id);
    let _ = std::fs::remove_file(paths::play_dir().join(format!("{id}.json")));
    let mut all = Options::all();
    if all.remove(package).is_some() {
        let _ = Options::save_all(&all);
    }
    ctx.ui(crate::jobs::UiEvent::RefreshApps { select: None });
    Ok(t!("{title} is removed", title))
}

// ------------------------------------------------------------------------------------------------------------- options

/// A game's options in the sidebar.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Options {
    pub block_net: bool,
    /// Start in a window rather than full screen.
    pub windowed: bool,
}

impl Options {
    fn file() -> PathBuf {
        dir().join("options.json")
    }
    fn all() -> BTreeMap<String, Options> {
        std::fs::read(Self::file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }
    fn save_all(all: &BTreeMap<String, Options>) -> Result<(), String> {
        let data = serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(dir()).and_then(|_| util::write_atomic(&Self::file(), &data)).map_err(|e| e.to_string())
    }
    /// The options of the game with this package name.
    pub fn load(package: &str) -> Options {
        Self::all().remove(package).unwrap_or_default()
    }
    pub fn save(&self, package: &str) -> Result<(), String> {
        let mut all = Self::all();
        if *self == Options::default() {
            all.remove(package);
        } else {
            all.insert(package.to_string(), self.clone());
        }
        Self::save_all(&all)
    }
}

// ------------------------------------------------------------------------------------------------------------- playing

/// Play a game from `--run`: Android starts, shows it, and stops when it ends.
pub fn run(g: &Game) -> play::Outcome {
    let session = match play::begin(&g.id, &g.title) {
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
    match check() {
        Ok(c) if !c.setup.is_empty() => {
            return session.failed(1, t!("this computer has to be set up for Android games first: open Pogue and start it from there").into(), None);
        }
        Ok(c) if c.wayland.is_none() => {
            return session.failed(1, t!("Pogue couldn't reach the Wayland desktop to show it on").into(), None);
        }
        Ok(_) => {}
        Err(e) => return session.failed(1, e, None),
    }
    stop_android(); // one left by a Pogue that was killed
    let (log, file) = play::new_log(&g.id);
    let mut cmd = command();
    cmd.arg("launch").arg(g.native_id()).stdin(Stdio::null()).process_group(0);
    let o = Options::load(g.native_id());
    if o.block_net {
        cmd.arg("--no-network");
    }
    // (started from a full screen library: full screen whatever the game's own option says, as Windows games are)
    if o.windowed && std::env::var(play::FULLSCREEN_VAR).as_deref() != Ok("1") {
        cmd.arg("--windowed");
    }
    match file.and_then(|f| Some((f.try_clone().ok()?, f))) {
        Some((a, b)) => { cmd.stdout(a).stderr(b); }
        None => { cmd.stdout(Stdio::null()).stderr(Stdio::null()); }
    }
    let started = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return session.failed(127, t!("couldn't start {command}: {error}", command = binary().display(), error = e), Some(log)),
    };
    session.started(child.id() as i32, None, None);
    let mut stopping: Option<Instant> = None;
    let exit = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or(-1),
            Err(_) => break -1,
            Ok(None) => {}
        }
        match stopping {
            None if play::stop_requested() => {
                stopping = Some(Instant::now());
                stop_android();
            }
            Some(t) if t.elapsed() > STOP_WAIT => {
                let _ = child.kill();
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let stopped = stopping.is_some();
    if exit != 0 {
        stop_android();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files() {
        assert!(["a.apk", "B.XAPK", "c.apks", "d.ApkM"].iter().all(|f| is_game_file(Path::new(f))));
        assert!(!is_game_file(Path::new("a.appx")) && !is_game_file(Path::new("apk")));
    }

    #[test]
    fn the_last_line_this_pogue_can_use() {
        let (a, b, c) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
        let text = format!("# comment\n\nsystem v1 {a} 0 https://x/1\nsystem v2 {b} 0.8.0 https://x/2 http://plain/2\nsystem v3 {c} 9.0 https://x/3\n\
                            vendor v1 nothash 0 https://x/v\nshort v1\n");
        let l = parse(&text, "0.8.0", false);
        assert_eq!(l, vec![Entry { name: "system".into(), version: "v2".into(), sha256: b, sources: vec!["https://x/2".into()] }]);
        assert_eq!(parse(&text, "0.7.0", false)[0].version, "v1");
        assert_eq!(parse(&text, "0.8.0", true)[0].sources.len(), 2);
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
        assert_eq!(needed("ndk", false), ["runtime", "system", "vendor", "addon/ndk"]);
        assert_eq!(needed("houdini", true), ["runtime", "system", "vendor", "addon/houdini", "addon/icu70-arm", "addon/webview"]);
    }

    #[test]
    fn reasons() {
        assert_eq!(last_message("Android booted\nwaydroid-pogue: starting networking (pasta): no\n"), "starting networking (pasta): no");
        assert!(crash("waydroid-pogue: Android booted\nwaydroid-pogue: the game crashed: it needs WebView\n").unwrap().contains("web pages"));
        assert_eq!(crash("waydroid-pogue: the game crashed\nwaydroid-pogue: Android stopped\n").as_deref(), Some("it crashed"));
        assert_eq!(crash("the game crashed\nwaydroid-pogue: com.a.b did not start"), None);
        assert!(last_message("waydroid-pogue: installing x: install failed: Failure [INSTALL_FAILED_VERSION_DOWNGRADE: y]").contains("newer version"));
    }
}
