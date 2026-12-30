//! Updates while only Pogue's icon is there (background.rs): `pogue --quiet-updates look|prefixes`, started by the process that
//! stays, looks for new versions, puts in place what Settings allows, and brings the games' Wine prefixes up to date, all at low
//! priority and without a window or a word. A process of its own, so that what stays keeps small. It ends when nothing is left
//! to do, when Pogue is used for something else, or when the one that started it is gone; the rest is done another time.
//! What it says on its standard output, a line each: Line.
use crate::daily::{self, Found};
use crate::jobs::Ctx;
use crate::runtime::{self, Runtime};
use crate::settings::Settings;
use crate::{downloads, github, paths, play, selfinstall, util};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const ARG: &str = "--quiet-updates";

/// What the helper says.
#[derive(Debug, PartialEq, Clone)]
pub enum Line {
    /// Something new is there, by its name; and it is in place now.
    Found(String),
    Did(String),
    /// A new Pogue, downloaded and checked: its file, and its name.
    Ready(PathBuf, String),
    /// Nothing could be looked for.
    Offline,
    /// Pogue is used: the rest once it isn't.
    Later,
    /// All was done, or tried.
    End,
}

impl Line {
    fn text(&self) -> String {
        match self {
            Line::Found(n) => format!("found\t{n}"),
            Line::Did(n) => format!("did\t{n}"),
            Line::Ready(f, n) => format!("ready\t{n}\t{}", f.display()),
            Line::Offline => "offline".into(),
            Line::Later => "later".into(),
            Line::End => "end".into(),
        }
    }
    fn read(s: &str) -> Option<Line> {
        let mut p = s.splitn(3, '\t');
        Some(match (p.next()?, p.next(), p.next()) {
            ("found", Some(n), None) => Line::Found(n.into()),
            ("did", Some(n), None) => Line::Did(n.into()),
            ("ready", Some(n), Some(f)) => Line::Ready(f.into(), n.into()),
            ("offline", ..) => Line::Offline,
            ("later", ..) => Line::Later,
            ("end", ..) => Line::End,
            _ => return None,
        })
    }
}

fn say(l: Line) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{}", l.text()).and_then(|_| out.flush());
}

// ------------------------------------------------------------------------------------------------- what the window says of it

/// What was done and what failed, until the window has said it.
#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
#[serde(default)]
pub struct News {
    pub done: Vec<String>,
    /// What, and why.
    pub failed: Vec<(String, String)>,
}

fn news_file() -> PathBuf {
    paths::gui_data().join("quiet-updates.json")
}

fn note(f: impl FnOnce(&mut News)) {
    let mut n: News = crate::consoles::read_json(&news_file());
    f(&mut n);
    let _ = crate::consoles::write_json(&news_file(), &n);
}

fn did(name: &str) {
    note(|n| {
        n.failed.retain(|(w, _)| w != name);
        if !n.done.iter().any(|d| d == name) {
            n.done.push(name.into());
        }
    });
}

fn failed(name: &str, why: String) {
    eprintln!("pogue: {name}: {why}");
    note(|n| {
        n.failed.retain(|(w, _)| w != name);
        n.failed.push((name.into(), why));
    });
}

/// Said once.
pub fn news() -> Option<News> {
    let n: News = crate::consoles::read_json(&news_file());
    let _ = std::fs::remove_file(news_file());
    (n != News::default()).then_some(n)
}

// ------------------------------------------------------------------------------------------------ in the process that stays

/// The helper at work. Dropped, it is asked to leave off.
pub struct Work {
    child: std::process::Child,
}

impl Work {
    /// `heard` gets its lines, and None when it has ended.
    pub fn start(what: &str, heard: impl Fn(Option<Line>) + Send + 'static) -> Result<Work, String> {
        let exe = selfinstall::exe_path().ok_or("no path")?;
        let mut child = Command::new(exe).args([ARG, what]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        let out = child.stdout.take().ok_or("no output")?;
        std::thread::Builder::new().name("updates".into()).stack_size(128 << 10).spawn(move || {
            use std::io::BufRead;
            for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(l) = Line::read(&l) {
                    heard(Some(l));
                }
            }
            heard(None);
        }).map_err(|e| e.to_string())?;
        Ok(Work { child })
    }

    /// Once it has said that it ended.
    pub fn ended(mut self) {
        let _ = self.child.wait();
    }
}

/// Whether a prefix may still be behind this runner: until it was gone through once.
pub fn prefixes_wait() -> bool {
    let settings = Settings::load();
    let Some(rt) = quiet_runner(&settings) else { return false };
    gone_through_with(&settings, &rt).is_some_and(|w| std::fs::read_to_string(gone_through()).ok().is_none_or(|t| t.trim() != w))
}

/// With a prefix for each game there can be very many: each is brought up to date as its game starts. Not so where Settings asks
/// for all of them at once.
fn only_shared(s: &Settings) -> bool {
    s.own_prefixes && !s.update_prefixes_now
}

/// What is noted once all that are updated here were: the runner, and whether it was only the shared ones.
fn gone_through_with(s: &Settings, rt: &Runtime) -> Option<String> {
    runtime::made_with(rt).map(|m| if only_shared(s) { format!("{m} shared") } else { m.to_string() })
}

fn gone_through() -> PathBuf {
    paths::gui_data().join("prefixes-updated")
}

/// The runner whose prefixes are brought up to date here: none with a folder of the player's own, or if Settings says that
/// updates aren't made by themselves.
fn quiet_runner(s: &Settings) -> Option<Runtime> {
    (s.auto_update_runtime && runtime::custom_dir(s).is_none()).then(|| Runtime::current(s)).filter(|rt| rt.installed())
}

/// Nothing of Pogue's runs: no game, nothing on one of its runners, and no other copy of it that updates.
pub fn nothing_runs() -> bool {
    if !play::others_running().is_empty() || runtime::update_in_progress().is_some() {
        return false;
    }
    let real = |d: PathBuf| std::fs::canonicalize(&d).unwrap_or(d);
    let mut dirs = vec![real(paths::runners()), real(crate::runners::dir())];
    dirs.extend(crate::consoles::Console::ALL.into_iter().filter(|c| c.installed()).map(|c| real(c.dir())));
    !crate::procs::programs().iter().any(|e| dirs.iter().any(|d| e.starts_with(d)))
}

// ------------------------------------------------------------------------------------------------------------ a new Pogue

/// Where a new Pogue says that it is there, beside the icon.
const TRIAL: &str = "POGUE_TRIAL";
/// How long it has for that.
const MOST: Duration = Duration::from_secs(60);

fn given_up() -> PathBuf {
    paths::gui_data().join("quiet-given-up")
}

/// The new Pogue, started by the one before it: it has its icon now.
pub fn works() {
    if let Some(f) = std::env::var_os(TRIAL) {
        std::env::remove_var(TRIAL);
        let _ = std::fs::write(f, "");
    }
}

/// Start the new Pogue in place of this one, whose icon is gone already. Ok: it runs, and is where this one was. Err: this one
/// is to go on.
pub fn change_places(new: &Path, name: &str) -> Result<(), String> {
    let r = try_places(new);
    match &r {
        Ok(()) => did(name),
        Err(e) => {
            let _ = std::fs::remove_file(new);
            // (it isn't tried again by itself, only when somebody asks for it)
            let _ = util::write_atomic(&given_up(), name.as_bytes());
            failed(name, e.clone());
        }
    }
    r
}

fn try_places(new: &Path) -> Result<(), String> {
    let exe = selfinstall::exe_path().ok_or("no path")?;
    let sign = paths::runtime_socket().with_file_name(format!("{}-new.{}", paths::ID, std::process::id()));
    let _ = std::fs::remove_file(&sign);
    let mut child = util::restore_env(&mut Command::new(new)).arg("--background").env(TRIAL, &sign).stdin(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let most = if cfg!(debug_assertions) { std::env::var("POGUE_TEST_TRIAL_SECS").ok().and_then(|s| s.parse().ok()).map_or(MOST, Duration::from_secs) } else { MOST };
    let end = Instant::now() + most;
    let r = loop {
        if sign.exists() {
            // (it runs from its file, wherever that is)
            break util::switch(&[(new, &exe)]).map_err(|e| e.to_string());
        }
        if let Ok(Some(s)) = child.try_wait() {
            break Err(t!("it ended at the start ({status})", status = s));
        }
        if Instant::now() > end {
            break Err(t!("it didn't start").into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = std::fs::remove_file(&sign);
    if r.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    r
}

// ------------------------------------------------------------------------------------------------------------- the helper

/// Why it leaves off.
enum Stop {
    Later,
    Gone,
}

struct Helper {
    ctx: Ctx,
    gone: Arc<AtomicBool>,
}

pub fn main(what: &str) -> i32 {
    // (arcade mode has its own updates, from the owner's desk)
    if crate::arcade::is_on() || util::game_mode() {
        return 0;
    }
    behind_everything_else();
    // nothing started here can have a window (and with no name at all, a program tries wayland-0)
    std::env::remove_var("DISPLAY");
    std::env::set_var("WAYLAND_DISPLAY", "/nonexistent");
    let gone = Arc::new(AtomicBool::new(false));
    let g = gone.clone();
    std::thread::spawn(move || {
        // (nothing is ever sent: it ends when the other side does)
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        g.store(true, Ordering::SeqCst);
    });
    let h = Helper { ctx: Ctx::quiet().with_cancel(gone.clone()), gone };
    // (a new Pogue does the rest itself, once it is in place)
    let r = match if what == "look" { h.look() } else { Ok(false) } {
        Ok(true) => Ok(()),
        Ok(false) => h.prefixes(),
        Err(e) => Err(e),
    };
    match r {
        Ok(()) => say(Line::End),
        Err(Stop::Later) => say(Line::Later),
        Err(Stop::Gone) => {}
    }
    0
}

/// Everything else that wants the processor or the disk comes first, for this and what it starts.
fn behind_everything_else() {
    const WHO_PROCESS: libc::c_int = 1;
    const BEST_EFFORT_LAST: libc::c_int = 2 << 13 | 7;
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 19);
        libc::syscall(libc::SYS_ioprio_set, WHO_PROCESS, 0, BEST_EFFORT_LAST);
    }
}

impl Helper {
    fn go_on(&self) -> Result<(), Stop> {
        if self.gone.load(Ordering::SeqCst) {
            Err(Stop::Gone)
        } else if !nothing_runs() {
            Err(Stop::Later)
        } else {
            Ok(())
        }
    }

    /// One thing to put in place, unless Pogue is used now.
    fn put(&self, name: &str, work: impl FnOnce(&Ctx) -> Result<String, String>) -> Result<(), Stop> {
        self.go_on()?;
        match work(&self.ctx) {
            Ok(_) => {
                did(name);
                say(Line::Did(name.into()));
            }
            // (it was asked to leave off)
            Err(_) if self.gone.load(Ordering::SeqCst) => return Err(Stop::Gone),
            Err(e) => failed(name, e),
        }
        Ok(())
    }

    /// Look, and update what games run on. Pogue itself comes first, as a new one may handle the rest in another way: true when
    /// it is there to change places with, and nothing else was touched.
    fn look(&self) -> Result<bool, Stop> {
        let settings = Settings::load();
        let found: Found = match daily::find(&settings) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("pogue: looking for updates: {e}");
                say(Line::Offline);
                return Ok(false);
            }
        };
        for n in found.names() {
            say(Line::Found(n));
        }
        let tried = std::fs::read_to_string(given_up()).unwrap_or_default();
        if let Some(r) = found.pogue.as_ref().filter(|r| settings.auto_update_self && tried != daily::pogue_name(r)) {
            if self.pogue(r)? {
                return Ok(true);
            }
        }
        if settings.auto_update_runtime {
            // (the first one is the window's to fetch)
            if let Some(r) = found.wine.as_ref().filter(|_| !runtime::installed_kinds().is_empty()) {
                self.put(&daily::wine_name(r), |ctx| {
                    room(&paths::runners(), runtime::asset_size(r))?;
                    runtime::install_quietly(ctx, r)
                })?;
            }
            if runtime::custom_dir(&settings).is_none() {
                self.go_on()?;
                crate::setup::update_electron(&Runtime::current(&settings));
            }
            if found.android {
                self.put(t!("What Android games run on"), crate::android::set_up)?;
            }
            for c in &found.consoles {
                self.put(&daily::console_name(*c), |ctx| c.set_up(ctx))?;
            }
        }
        // (the default one that isn't here yet was asked for)
        for f in found.runners.iter().filter(|f| settings.auto_update_runtime || !f.installed()) {
            self.put(f.name(), |ctx| crate::runners::set_up(ctx, *f))?;
        }
        Ok(false)
    }

    /// Whether the new one was fetched.
    fn pogue(&self, r: &github::Release) -> Result<bool, Stop> {
        self.go_on()?;
        let name = daily::pogue_name(r);
        let fetched = selfinstall::exe_path().and_then(|e| Some(e.parent()?.to_path_buf())).ok_or("no folder".to_string()).and_then(|dir| {
            let new = dir.join(".pogue.quiet");
            let _ = std::fs::remove_file(&new);
            let done = room(&dir, 0).and_then(|_| selfinstall::fetch_update(r, &new, &|| self.gone.load(Ordering::SeqCst), |_| {}))
                .and_then(|_| selfinstall::says(&new, r.tag_name.trim_start_matches('v')));
            if done.is_err() {
                let _ = std::fs::remove_file(&new);
                let _ = std::fs::remove_file(new.with_extension("part"));
            }
            done.map(|_| new)
        });
        match fetched {
            Ok(new) => {
                say(Line::Ready(new, name));
                Ok(true)
            }
            Err(_) if self.gone.load(Ordering::SeqCst) => Err(Stop::Gone),
            Err(e) => {
                failed(&name, e);
                Ok(false)
            }
        }
    }

    /// The games' prefixes, one after the other. Each is finished once it was begun: a game that starts in it meanwhile waits.
    fn prefixes(&self) -> Result<(), Stop> {
        let settings = Settings::load();
        let Some(rt) = quiet_runner(&settings) else { return Ok(()) };
        // (one from before Wine could do it without its window: that is seen as the game starts, as ever)
        if !runtime::updates_unseen(&rt) {
            return Ok(());
        }
        for p in runtime::behind(&settings, &rt).into_iter().filter(|p| !only_shared(&settings) || paths::is_shared_prefix(p)) {
            let one = runtime::PrefixLock::take(&p);
            // (a game that starts now has said so, or sees the lock)
            self.go_on()?;
            if !runtime::update_prefix(&rt, &p) {
                eprintln!("pogue: {}: it couldn't be updated", p.display());
            }
            drop(one);
        }
        if let Some(w) = gone_through_with(&settings, &rt) {
            let _ = util::write_atomic(&gone_through(), w.as_bytes());
        }
        Ok(())
    }
}

/// Whether there is room for a download of this size with what is in it, and some left for everything else.
fn room(dir: &Path, size: u64) -> Result<(), String> {
    // (an .xz archive is several times its size unpacked, and what was there stays until then)
    let need = size.saturating_mul(8) + (512 << 20);
    match downloads::free_space(dir) {
        Some(f) if f < need => Err(t!("there isn't enough room in {folder}: it needs {size}", folder = dir.display(), size = util::human_size(need))),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_understood() {
        for l in [Line::Found("wine-1".into()), Line::Did("What a\u{e9} runs on".into()), Line::Ready("/a b/.pogue.quiet".into(), "Pogue 9".into()), Line::Offline, Line::Later, Line::End] {
            assert_eq!(Line::read(&l.text()), Some(l));
        }
        assert_eq!((Line::read("something else"), Line::read("found")), (None, None));
    }
}
