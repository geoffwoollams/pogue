//! Starting games, stopping them, and keeping play time.
//!
//! Every start goes through `wine-uwp-gui --run <package>`, from the library, a launcher or Steam alike. That process
//! starts the runner's Wine on the app in a process group of its own, writes a running marker (~/.local/share/wine-uwp-gui/play/<key>.running,
//! holding its pid) and, when the game exits, adds the session to the app's play record. Stopping a game is a SIGTERM
//! to that process, which stops the game's process group and the prefix's wineserver, then records the time.
use crate::apps::App;
use crate::runtime::Runtime;
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct Record {
    pub seconds: u64,
    pub last_played: u64,
    pub sessions: u64,
    pub last_exit: Option<i32>,
    pub last_log: Option<PathBuf>,
    pub last_crash: Option<PathBuf>,
    pub last_error: Option<String>,
    pub last_stopped: bool,
}

fn record_path(key: &str) -> PathBuf {
    paths::play_dir().join(format!("{key}.json"))
}
fn marker_path(key: &str) -> PathBuf {
    paths::play_dir().join(format!("{key}.running"))
}

pub fn record(key: &str) -> Record {
    std::fs::read(record_path(key)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

fn save_record(key: &str, r: &Record) {
    if let Ok(d) = serde_json::to_vec_pretty(r) {
        let _ = util::write_atomic(&record_path(key), &d);
    }
}

fn alive(pid: i32) -> bool {
    pid > 0 && unsafe { libc::kill(pid, 0) } == 0
}

/// The pid of the --run process of a running game, if it is running.
pub fn running(key: &str) -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(marker_path(key)).ok()?.trim().parse().ok()?;
    if alive(pid) {
        Some(pid)
    } else {
        let _ = std::fs::remove_file(marker_path(key));
        None
    }
}

/// The keys of every game running now.
pub fn all_running() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(paths::play_dir()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if let Some(key) = n.strip_suffix(".running") {
                if running(key).is_some() {
                    out.push(key.to_string());
                }
            }
        }
    }
    out
}

/// Ask a running game to stop.
pub fn stop(key: &str) {
    if let Some(pid) = running(key) {
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
}

/// Start a game from the GUI: a detached `--run` process, so it keeps running (and keeps time) if the GUI closes.
/// Start a game from the library. `fullscreen`: fullscreen whatever its own "Run in a window" says (the library is
/// fullscreen): its settings file leaves WINE_CORE_WINDOWED unset when UWP_GUI_FULLSCREEN=1 (apps.rs).
pub fn start(app: &App, fullscreen: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    if fullscreen {
        cmd.env(FULLSCREEN_VAR, "1");
    } else {
        cmd.env_remove(FULLSCREEN_VAR);
    }
    util::restore_env(&mut cmd)
        .args(["--run", &app.id(), "--from-gui"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("couldn't start {}: {e}", app.title()))
}

use std::os::unix::process::CommandExt;

pub const FULLSCREEN_VAR: &str = "UWP_GUI_FULLSCREEN";

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn on_term(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

pub struct Outcome {
    pub exit: i32,
    pub seconds: u64,
    pub stopped: bool,
    pub log: Option<PathBuf>,
    pub crash: Option<PathBuf>,
    pub error: Option<String>,
}

/// A game being played from `--run`: its running marker is written, and SIGTERM (Stop) sets stop_requested.
pub struct Session {
    key: String,
    start: u64,
}

/// Start a session for `key`, unless the game is running already.
pub fn begin(key: &str, title: &str) -> Result<Session, Outcome> {
    let _ = std::fs::create_dir_all(paths::play_dir());
    if let Some(pid) = running(key) {
        return Err(Outcome { exit: 1, seconds: 0, stopped: false, log: None, crash: None,
                             error: Some(format!("{title} is already running (process {pid})")) });
    }
    let _ = std::fs::write(marker_path(key), format!("{}\n", std::process::id()));
    unsafe {
        libc::signal(libc::SIGTERM, on_term as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_term as libc::sighandler_t);
        libc::signal(libc::SIGHUP, on_term as libc::sighandler_t);
    }
    Ok(Session { key: key.to_string(), start: util::now() })
}

/// Stop was asked for (SIGTERM from the library, or the terminal's Ctrl+C).
pub fn stop_requested() -> bool {
    STOP.load(Ordering::SeqCst)
}

impl Session {
    /// The game ended: add the session to its play record and remove the running marker.
    pub fn finish(self, exit: i32, stopped: bool, log: Option<PathBuf>, crash: Option<PathBuf>, error: Option<String>) -> Outcome {
        let seconds = util::now().saturating_sub(self.start);
        let mut r = record(&self.key);
        r.seconds += seconds;
        r.last_played = self.start;
        r.sessions += 1;
        r.last_exit = Some(exit);
        r.last_log = log.clone();
        r.last_crash = crash.clone();
        r.last_error = error.clone();
        r.last_stopped = stopped;
        save_record(&self.key, &r);
        let _ = std::fs::remove_file(marker_path(&self.key));
        Outcome { exit, seconds, stopped, log, crash, error }
    }

    /// It never started: nothing is counted, only the marker removed.
    pub fn abandon(self) {
        let _ = std::fs::remove_file(marker_path(&self.key));
    }

    /// It didn't start, for this reason: no time is counted, but the reason is kept for the library to show.
    pub fn failed(self, exit: i32, error: String, log: Option<PathBuf>) -> Outcome {
        let mut r = record(&self.key);
        r.last_exit = Some(exit);
        r.last_log = log.clone();
        r.last_crash = None;
        r.last_error = Some(error.clone());
        r.last_stopped = false;
        save_record(&self.key, &r);
        let _ = std::fs::remove_file(marker_path(&self.key));
        Outcome { exit, seconds: 0, stopped: false, log, crash: None, error: Some(error) }
    }
}

/// Where the logs of games that aren't UWP apps (Windows games, other launchers') go.
pub fn own_logs() -> PathBuf {
    paths::gui_data().join("logs")
}

/// A new log file for a game's start, `run-<key>-<time>.log`; the oldest beyond eight are removed.
pub fn new_log(key: &str) -> (PathBuf, Option<std::fs::File>) {
    let dir = own_logs();
    let _ = std::fs::create_dir_all(&dir);
    let stem = format!("run-{key}-");
    let mut old: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&stem))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    old.sort();
    while old.len() >= 8 {
        let _ = std::fs::remove_file(old.remove(0).1);
    }
    let p = dir.join(format!("{stem}{}.log", util::now()));
    let f = std::fs::File::create(&p).ok();
    (p, f)
}

/// The --run mode's work: run the game to the end and record it (run-app.sh's work, with the runner's Wine).
pub fn run_game(rt: &Runtime, app: &App, open: Option<&str>) -> Outcome {
    let key = app.play_key();
    let session = match begin(&key, app.title()) {
        Ok(s) => s,
        Err(o) => return o,
    };
    // a settings file from before UWP_GUI_FULLSCREEN: written again, so it can make way for it
    if std::env::var_os(FULLSCREEN_VAR).is_some() {
        if let Ok(text) = std::fs::read_to_string(&app.settings_file) {
            if text.lines().any(|l| l.trim() == "export WINE_CORE_WINDOWED=1") {
                let _ = crate::export::app_options(rt, app).save(&app.settings_file);
            }
        }
    }
    let prepared = match prepare(rt, app, open) {
        Ok(p) => p,
        Err(e) => return session.failed(1, e, None),
    };
    let Prepared { mut cmd, log } = prepared;
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return session.failed(127, format!("couldn't start Wine: {e}"), Some(log)),
    };
    let pgid = child.id() as i32;
    let mut stopped = false;
    let status = loop {
        if stop_requested() && !stopped {
            stopped = true;
            unsafe { libc::kill(-pgid, libc::SIGTERM) };
            rt.kill_prefix(&app.prefix);
        }
        match child.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or_else(|| 128 + std::os::unix::process::ExitStatusExt::signal(&s).unwrap_or(0)),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(250)),
            Err(_) => break -1,
        }
    };
    // let the prefix shut down first, so the exit line is the log's last (Stop ends it at once)
    let mut ws = rt.wine_cmd("wineserver", &app.prefix);
    if let Ok(mut w) = ws.arg("-w").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        loop {
            if stop_requested() && !stopped {
                stopped = true;
                rt.kill_prefix(&app.prefix);
            }
            match w.try_wait() {
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(250)),
                _ => break,
            }
        }
    }
    let _ = std::fs::OpenOptions::new().append(true).open(&log)
        .and_then(|mut f| writeln!(f, "=== process exited with status {status} at {} ===", local_time("%H:%M:%S")));
    let mut crash = None;
    let crash_src = app.prefix.join("drive_c/crash.txt");
    if crash_src.is_file() {
        let to = log.with_extension("crash.txt");
        if std::fs::copy(&crash_src, &to).is_ok() {
            crash = Some(to);
        }
    }
    prune_logs(&format!("run-{key}-"));
    let error = (status != 0 && !stopped).then(|| last_wine_message(&log)).flatten();
    session.finish(status, stopped, Some(log), crash, error)
}

struct Prepared {
    cmd: Command,
    log: PathBuf,
}

/// The runner for a game: its own choice (its settings file), else the default; a 32-bit game never gets the 64-bit-only
/// runner when another one is installed.
pub fn runner_for(settings: &crate::settings::Settings, app: &App) -> Runtime {
    let want = crate::apps::AppOptions::load_with_defaults(&app.settings_file, false, false).runner;
    let rt = Runtime::choose(settings, want);
    if !rt.has_32bit() && rt.kind.is_some() && is_x86(app) {
        if let Some(k) = crate::runtime::installed_kinds().into_iter().find(|k| *k != crate::runtime::RunnerKind::Only64) {
            return Runtime::runner(k);
        }
    }
    rt
}

/// A 32-bit (x86) package.
fn is_x86(app: &App) -> bool {
    std::fs::read_to_string(app.app_dir.join("AppxManifest.xml")).ok()
        .and_then(|x| util::xml_attr(&crate::manifest::strip_comments(&x), "Identity", "ProcessorArchitecture"))
        .map(|a| a.eq_ignore_ascii_case("x86"))
        .unwrap_or(false)
}

/// Everything before Wine starts: the prefix brought up to date, the environment (the app's defaults, its conf, the
/// user's settings file), the log.
fn prepare(rt: &Runtime, app: &App, open: Option<&str>) -> Result<Prepared, String> {
    if !rt.installed() {
        return Err("wine-uwp isn't installed: open Pogue once, it downloads the runner".into());
    }
    rt.stage_dev_quietly()?;
    if !rt.wine().is_file() {
        return Err(format!("no Wine in {}", rt.root.display()));
    }
    if !app.app_dir.is_dir() {
        return Err(format!("{} is not set up in {}", app.name, app.prefix.display()));
    }
    if is_x86(app) && !rt.has_32bit() {
        return Err(format!("{} is a 32-bit game and the 64-bit-only runner can't run it: download the standard runner in Settings", app.title()));
    }
    let (_, exe) = crate::uwp::package_info(rt, &app.app_dir)?;
    // a Wine update of the prefix puts the MUI time zone names back, which breaks IL2CPP apps
    let _ = crate::uwp::strip_timezone_mui(rt, &app.prefix);
    crate::uwp::gecko_prefix(rt, &app.prefix);

    // the environment: Wine's, then wine-uwp's defaults for the app (which Wine would apply itself: set here first, so the
    // settings file can add to them, as to the add-ons list), then the app's conf and the user's settings file, in bash
    let logs = paths::uwp_logs();
    let mut env = Command::new("bash");
    util::restore_env(&mut env);
    rt.wine_env(&mut env, &app.prefix);
    env.env("WINEDLLOVERRIDES", std::env::var("UWP_DLLOVERRIDES").unwrap_or_else(|_| "winemenubuilder.exe=d;mscoree=d".into()))
        .env("WINEDEBUG", std::env::var("WINEDEBUG").unwrap_or_else(|_| "err+all,fixme-all".into()))
        .env("DXVK_LOG_LEVEL", std::env::var("DXVK_LOG_LEVEL").unwrap_or_else(|_| "warn".into()))
        .env("DXVK_LOG_PATH", &logs);
    if let Some(o) = open {
        // the file or link the app was asked to open (a file type it registered): Wine passes it to the app's Activated
        env.env("UWP_OPEN_FILE", o);
    }
    for (k, v) in crate::export::defaults_vars(rt, &app.name) {
        if std::env::var_os(&k).is_none() {
            env.env(k, v);
        }
    }
    let conf = crate::export::conf_text(rt, &app.name).unwrap_or_default();
    let out = env
        .args(["-c", r#"PREFIX="$1"; { eval "$2"; } </dev/null >&2; if [ -f "$3" ]; then source "$3" </dev/null >&2; fi; env -0"#, "bash"])
        .arg(&app.prefix).arg(&conf).arg(&app.settings_file)
        .stdin(Stdio::null()).stderr(Stdio::piped()).output()
        .map_err(|e| format!("couldn't run bash: {e}"))?;
    if !out.status.success() {
        return Err(format!("{} has an error: {}", app.settings_file.display(), String::from_utf8_lossy(&out.stderr).trim()));
    }
    let vars: Vec<(String, String)> = out.stdout.split(|b| *b == 0)
        .filter_map(|kv| { let s = String::from_utf8_lossy(kv); s.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())) })
        .filter(|(k, _)| !matches!(k.as_str(), "_" | "SHLVL" | "OLDPWD" | "PWD"))
        .collect();
    let wrapper: Vec<String> = vars.iter().find(|(k, _)| k == "UWP_WRAPPER").map(|(_, v)| v.split_whitespace().map(String::from).collect()).unwrap_or_default();

    std::fs::create_dir_all(&logs).map_err(|e| format!("{}: {e}", logs.display()))?;
    let log = logs.join(format!("run-{}-{}.log", app.play_key(), local_time("%Y%m%d-%H%M%S")));
    let _ = std::fs::remove_file(logs.join("latest.log"));
    let _ = std::os::unix::fs::symlink(&log, logs.join("latest.log"));
    let _ = std::fs::remove_file(app.prefix.join("drive_c/crash.txt"));
    // everything appends: wineserver inherits the handle and may keep writing after the app exits
    let f = std::fs::OpenOptions::new().create(true).append(true).open(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    let f2 = f.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = match wrapper.split_first() {
        Some((w, rest)) => {
            let mut c = Command::new(w);
            c.args(rest).arg(rt.wine());
            c
        }
        None => Command::new(rt.wine()),
    };
    cmd.arg(&exe)
        .current_dir(&app.app_dir)
        .env_clear()
        .envs(vars)
        .stdin(Stdio::null())
        .stdout(f)
        .stderr(f2)
        .process_group(0);
    Ok(Prepared { cmd, log })
}

/// The time now, formatted with strftime.
fn local_time(fmt: &str) -> String {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let mut buf = [0u8; 64];
        let f = std::ffi::CString::new(fmt).unwrap_or_default();
        let n = libc::strftime(buf.as_mut_ptr() as *mut libc::c_char, buf.len(), f.as_ptr(), &tm);
        String::from_utf8_lossy(&buf[..n]).to_string()
    }
}

/// Keep the newest 8 logs and backtraces of an app (version).
fn prune_logs(stem: &str) {
    for ext in [".log", ".crash.txt"] {
        let mut found: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(paths::uwp_logs()).into_iter().flatten().flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                n.starts_with(stem) && n[stem.len()..].starts_with(|c: char| c.is_ascii_digit()) && n.ends_with(ext)
                    && (ext == ".crash.txt" || !n.ends_with(".crash.txt"))
            })
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, p) in found.into_iter().skip(8) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// What Wine said about why an app can't start ("wine: ... needs the framework package ..."), from its log.
fn last_wine_message(log: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(log).ok()?;
    text.lines().rev()
        .find(|l| l.starts_with("wine: ") && !l.starts_with("wine: preparing"))
        .map(|l| l.trim_start_matches("wine: ").to_string())
}

/// Wait until no game is running (a runtime update replaces the Wine they run on). A game being started by this
/// process (--run, staging a newer wine-uwp build before Wine starts) isn't waited for: it would wait for itself.
pub fn wait_until_idle(ctx: &crate::jobs::Ctx) {
    let own = std::process::id() as i32;
    let mut said = false;
    loop {
        let running: Vec<String> = all_running().into_iter().filter(|k| running(k) != Some(own)).collect();
        if running.is_empty() {
            return;
        }
        if !said {
            ctx.step(format!("Waiting for {} to close", running.join(", ")));
            said = true;
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}
