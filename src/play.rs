//! Starting games, stopping them, and keeping play time.
//!
//! Every start goes through `wine-uwp-gui --run <package>`, from the library, a launcher or Steam alike. That process
//! runs run-app.sh in a process group of its own, writes a running marker (~/.local/share/wine-uwp-gui/play/<key>.running,
//! holding its pid) and, when the game exits, adds the session to the app's play record. Stopping a game is a SIGTERM
//! to that process, which stops the game's process group and the prefix's wineserver, then records the time.
use crate::apps::App;
use crate::runtime::Runtime;
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use std::io::BufRead;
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

/// Where the logs of games UWP Launcher starts itself (not through wine-uwp's run-app.sh) go.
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

/// The --run mode's work: run the game to the end and record it. `name` is a package name.
pub fn run_game(rt: &Runtime, app: &App, open: Option<&str>) -> Outcome {
    let key = app.play_key();
    let session = match begin(&key, app.title()) {
        Ok(s) => s,
        Err(o) => return o,
    };
    let mut log = None;
    let mut crash = None;
    let mut last_err = None;
    // a settings file from before UWP_GUI_FULLSCREEN: written again, so it can make way for it
    if std::env::var_os(FULLSCREEN_VAR).is_some() {
        if let Ok(text) = std::fs::read_to_string(&app.settings_file) {
            if text.lines().any(|l| l.trim() == "export WINE_CORE_WINDOWED=1") {
                let _ = crate::export::app_options(rt, app).save(&app.settings_file);
            }
        }
    }
    let mut cmd = rt.command_in(app.home.as_deref(), "run-app.sh");
    // the file or link the app was asked to open (a file type it registered): wine-uwp passes it on when it can
    if let Some(o) = open {
        cmd.env("UWP_OPEN_FILE", o);
    }
    let child = cmd
        .arg(&app.name)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            session.abandon();
            return Outcome { exit: 127, seconds: 0, stopped: false, log: None, crash: None,
                             error: Some(format!("couldn't run run-app.sh: {e}")) };
        }
    };
    let pgid = child.id() as i32;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    for stream in [child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
                   child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>)].into_iter().flatten() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stream).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
    }
    drop(tx);
    let mut stopped = false;
    let status = loop {
        while let Ok(line) = rx.try_recv() {
            if let Some(p) = line.strip_prefix("Logging to ") {
                log = Some(PathBuf::from(p.trim()));
            } else if let Some(p) = line.strip_prefix("Crash backtrace saved to ") {
                crash = Some(PathBuf::from(p.trim()));
            } else if let Some(e) = line.strip_prefix("error: ") {
                last_err = Some(e.to_string());
            }
        }
        if stop_requested() && !stopped {
            stopped = true;
            unsafe { libc::kill(-pgid, libc::SIGTERM) };
            rt.kill_prefix(&app.prefix);
        }
        match child.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or(-1),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(250)),
            Err(_) => break -1,
        }
    };
    while let Ok(line) = rx.recv_timeout(std::time::Duration::from_millis(200)) {
        if let Some(p) = line.strip_prefix("Crash backtrace saved to ") {
            crash = Some(PathBuf::from(p.trim()));
        } else if let Some(e) = line.strip_prefix("error: ") {
            last_err = Some(e.to_string());
        }
    }
    session.finish(status, stopped, log, crash, last_err)
}

/// Wait until no game is running (a runtime update replaces the Wine they run on).
pub fn wait_until_idle(ctx: &crate::jobs::Ctx) {
    let mut said = false;
    loop {
        let running = all_running();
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
