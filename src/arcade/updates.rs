//! Updates in arcade mode come from the owner's desk: this says what is here (its parts, by the names the desk knows), and puts
//! in place what the desk sent, with the same code as Pogue's own updates. The protocol crate has received and checked the
//! files, and calls `install` when nobody plays.
//!
//! A new Pogue is on trial until it runs arcade mode: the old program, kept beside it, starts it (`supervise`), and puts itself
//! back when it doesn't get that far twice. A new one that is started by anybody else meanwhile hands over to that one first.
use crate::consoles::{read_json, write_json, Console};
use crate::downloads::{Entry, Installed};
use crate::jobs::{self, Ctx};
use crate::runtime::{self, Runtime};
use crate::settings::Settings;
use crate::{knownapps, play, selfinstall, setup, util};
use pogue_arcade_protocol::message::{Item, Part};
use pogue_arcade_protocol::update::{Outcome, Ready, Updates, Updating};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Whether updates come from a desk only: arcade mode is on, and an app is paired or waited for.
pub fn from_desk() -> bool {
    super::is_on() && super::has_desk()
}

/// What the library and the installing have to know of each other.
#[derive(Default)]
pub struct Between {
    /// The owner uses Pogue here, or a job runs: not now.
    pub busy: AtomicBool,
    /// Something was put in place: the library reads it again.
    pub news: AtomicBool,
    /// The desk changed settings: the window takes them over.
    pub settings: AtomicBool,
}

pub struct Desk {
    between: Arc<Between>,
    wake: Box<dyn Fn() + Send + Sync>,
}

pub fn options(between: Arc<Between>, wake: impl Fn() + Send + Sync + 'static) -> Updating {
    Updating { dir: super::dir().join("updates"), with: Arc::new(Desk { between, wake: Box::new(wake) }) }
}

/// The version of this Pogue.
fn version() -> String {
    // (for tests: one program that is several versions)
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("POGUE_TEST_VERSION") {
        return v;
    }
    selfinstall::VERSION.into()
}

fn settled() -> (Settings, Runtime) {
    let s = Settings::load();
    let rt = Runtime::current(&s);
    (s, rt)
}

impl Updates for Desk {
    fn parts(&self) -> Vec<Part> {
        let part = |name: &str, version: Option<String>| Part { name: name.into(), version: version.unwrap_or_default(), sha256: String::new() };
        let mut all = Vec::new();
        if selfinstall::can_self_update() {
            all.push(part("pogue", Some(version())));
        }
        let (settings, rt) = settled();
        if runtime::custom_dir(&settings).is_none() {
            all.push(part("wine-pogue", rt.installed().then(|| rt.installed_tag()).flatten()));
            all.push(part("electron", setup::electron_version(&rt)));
            all.push(part("dosbox-x", setup::dosbox_version()));
        }
        let list = knownapps::sha256();
        all.push(Part { name: "knownapps".into(), version: list.as_deref().map(|s| s[..12].to_string()).unwrap_or_default(), sha256: list.unwrap_or_default() });
        for c in Console::ALL {
            let have = Installed::load(c.dir());
            all.extend(c.from_desk_parts().map(|name| {
                let p = have.parts.get(name).filter(|_| c.has_program() || name != crate::consoles::RUNTIME).cloned().unwrap_or_default();
                Part { name: format!("{}/{name}", c.source().key()), version: p.version, sha256: p.sha256 }
            }));
        }
        all
    }

    fn room(&self, items: &[Item]) -> u64 {
        // (an .xz archive is several times its size unpacked, and what was there stays until then)
        items.iter().map(|i| i.size).sum::<u64>().saturating_mul(8)
    }

    fn install(&self, files: &[Ready]) -> Outcome {
        if self.between.busy.load(Ordering::SeqCst) || jobs::QUEUE_BUSY.load(Ordering::SeqCst) || runtime::update_in_progress().is_some() || !play::all_alive().is_empty() {
            return Outcome::Later;
        }
        let Some(_work) = super::ready::work() else { return Outcome::Later };
        super::ready::again(false);
        let mut done: Vec<Console> = Vec::new();
        for f in files.iter().filter(|f| f.item.part != "pogue") {
            let r = match f.item.part.split_once('/') {
                // (a console's parts together, at the first of them)
                Some((key, _)) => match Console::ALL.into_iter().find(|c| c.source().key() == key) {
                    Some(c) if done.contains(&c) => Ok(()),
                    Some(c) => {
                        done.push(c);
                        console(c, files)
                    }
                    None => Err("no such part".into()), // not translated: for the log
                },
                None => one(&f.item, &f.file),
            };
            self.between.news.store(true, Ordering::SeqCst);
            (self.wake)();
            if let Err(e) = r {
                return Outcome::Failed(format!("{}: {e}", f.item.part)); // not translated: for the log
            }
        }
        match files.iter().find(|f| f.item.part == "pogue") {
            Some(f) => Outcome::Failed(pogue(&f.item, &f.file)),
            None => Outcome::Done,
        }
    }
}

fn one(item: &Item, file: &Path) -> Result<(), String> {
    let ctx = Ctx::quiet();
    let (_, rt) = settled();
    match item.part.as_str() {
        "wine-pogue" => runtime::install_archive(&ctx, &item.version, file).map(|_| ()),
        "knownapps" => knownapps::take(&std::fs::read(file).map_err(|e| e.to_string())?).map(|_| ()),
        "electron" => setup::install_electron(&rt, &item.version, file),
        "dosbox-x" => setup::install_dosbox(&item.version, file),
        _ => Err("no such part".into()), // not translated: for the log
    }
}

fn console(c: Console, files: &[Ready]) -> Result<(), String> {
    let mut list = Vec::new();
    for f in files {
        let Some(name) = f.item.part.strip_prefix(c.source().key()).and_then(|n| n.strip_prefix('/')) else { continue };
        list.push(Entry { name: name.into(), version: f.item.version.clone(), sha256: f.item.sha256.clone(), sources: Vec::new() });
        // where its own downloads are, before they are unpacked
        let to = c.cache().join(&f.item.sha256);
        std::fs::create_dir_all(c.cache()).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&to);
        std::fs::hard_link(&f.file, &to).or_else(|_| std::fs::copy(&f.file, &to).map(|_| ())).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    let r = c.put_in_place(&Ctx::quiet(), &list, false);
    for e in &list {
        let _ = std::fs::remove_file(c.cache().join(&e.sha256));
    }
    r
}

// ---------------------------------------------------------------------------------------------------------- Pogue itself

/// A new Pogue that hasn't shown yet that it works.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Trial {
    exe: PathBuf,
    /// The old one.
    before: PathBuf,
}

const TRIED: &str = "POGUE_ARCADE_TRIAL";
/// How long a new Pogue has to run arcade mode, each time.
const MOST: Duration = Duration::from_secs(120);

fn trial_file() -> PathBuf {
    super::dir().join("trial.json")
}

fn trial() -> Option<Trial> {
    Some(read_json::<Trial>(&trial_file())).filter(|t| t.exe.is_absolute() && t.before.is_file())
}

/// What a Pogue that starts another in its place gives it: nothing, but in tests without a window.
fn args() -> Vec<OsString> {
    let all: Vec<OsString> = std::env::args_os().skip(1).collect();
    if all.first().is_some_and(|a| a == "--test-arcade") { all } else { Vec::new() }
}

/// Whether the program says it is this version.
fn says(program: &Path, version: &str) -> Result<(), String> {
    let mut tries = 0;
    let mut child = loop {
        match Command::new(program).arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
            // (just written: another thread that starts something may have it open for a moment)
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            r => break r.map_err(|e| e.to_string())?,
        }
    };
    let end = Instant::now() + Duration::from_secs(20);
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err("it doesn't say its version".into()); // not translated: for the log
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if said == format!("pogue {version}") { Ok(()) } else { Err(format!("it says it is {said:?}")) } // not translated: for the log
}

/// Put a new Pogue in place, and end in favour of it. It returns only when that can't be done: why.
fn pogue(item: &Item, file: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let go = || -> Result<Trial, String> {
        let exe = selfinstall::exe_path().ok_or("no path")?;
        let dir = exe.parent().ok_or("no folder")?;
        let (new, before) = (dir.join(".pogue.desk"), dir.join(".pogue.before"));
        let there = (|| {
            std::fs::copy(file, &new).map_err(|e| e.to_string())?;
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
            if crate::arch::Arch::of_program(&new).is_some_and(|a| a != crate::arch::Arch::HERE) {
                return Err("it is for other computers".into()); // not translated: for the log
            }
            says(&new, &item.version)?;
            std::fs::File::open(&new).and_then(|f| f.sync_all()).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&before);
            std::fs::hard_link(&exe, &before).or_else(|_| std::fs::copy(&exe, &before).map(|_| ())).map_err(|e| e.to_string())
        })();
        if let Err(e) = there {
            let _ = std::fs::remove_file(&new);
            return Err(e);
        }
        let t = Trial { exe, before };
        // (the trial first: a new one that nobody watches is never there)
        write_json(&trial_file(), &t)?;
        if let Err(e) = std::fs::rename(&new, &t.exe) {
            let _ = std::fs::remove_file(trial_file());
            return Err(e.to_string());
        }
        Ok(t)
    };
    match go() {
        Ok(t) => {
            let e = util::restore_env(&mut Command::new(&t.before)).arg("--arcade-new").args(args()).exec();
            go_back(&t);
            format!("pogue: {e}")
        }
        Err(e) => format!("pogue: {e}"),
    }
}

/// Held by the one that watches a trial, as long as it runs.
fn watch() -> Option<std::fs::File> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(trial_file()).ok()?;
    (unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(f)
}

fn go_back(t: &Trial) {
    if let Err(e) = std::fs::rename(&t.before, &t.exe) {
        eprintln!("pogue: {}: {e}", t.exe.display());
    }
    let _ = std::fs::remove_file(trial_file());
}

/// `pogue --arcade-new`, the old Pogue: start the new one, and stay in its place for what started this one.
pub fn supervise() -> i32 {
    let args: Vec<OsString> = std::env::args_os().skip(2).collect();
    let Some(t) = trial() else { return 1 };
    let _watched = watch();
    // (for tests)
    let most = if cfg!(debug_assertions) { std::env::var("POGUE_TEST_TRIAL_SECS").ok().and_then(|s| s.parse().ok()).map_or(MOST, Duration::from_secs) } else { MOST };
    for _ in 0..2 {
        let mut child = match Command::new(&t.exe).args(&args).env(TRIED, "1").spawn() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("pogue: the new version doesn't start: {e}");
                continue;
            }
        };
        let end = Instant::now() + most;
        loop {
            let ended = child.try_wait().ok().flatten();
            if !trial_file().exists() {
                let how = ended.map_or_else(|| child.wait(), Ok);
                return how.ok().and_then(|s| s.code()).unwrap_or(1);
            }
            if ended.is_some() {
                break;
            }
            if Instant::now() > end {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        eprintln!("pogue: the new version didn't get as far as arcade mode");
    }
    go_back(&t);
    let e = Command::new(&t.exe).args(&args).exec();
    eprintln!("pogue: {}: {e}", t.exe.display());
    1
}

/// At the start of a Pogue with a window: one on trial that nobody watches (the computer was started again) hands over.
pub fn at_start() {
    if std::env::var_os(TRIED).is_some() {
        std::env::remove_var(TRIED);
    } else if let Some(t) = trial().filter(|_| watch().is_some()) {
        let e = Command::new(&t.before).arg("--arcade-new").args(args()).exec();
        eprintln!("pogue: {}: {e}", t.before.display());
    }
}

/// Arcade mode runs: this Pogue stays.
pub fn works() {
    let t: Trial = read_json(&trial_file());
    if std::fs::remove_file(trial_file()).is_ok() && t.before.is_file() {
        let _ = std::fs::remove_file(t.before);
    }
}
