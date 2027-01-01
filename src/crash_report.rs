//! Problem reports: the text "Copy problem report" puts on the clipboard, and "Submit Report" on a crash notice, which
//! sends it to Pogue's crash report collector. Sending happens on a thread of its own, and whatever goes wrong with it
//! (no network, a TLS error, 403, 404, a server error, a timeout) is ignored: nothing about it is ever shown.
use crate::apps::App;
use crate::diag;
use std::path::Path;

/// Where "Submit Report" sends crash reports: a POST of JSON (see `submit`).
pub const URL: &str = "https://geoffwoollams.com/pogue_crash_report.php";

pub fn tail(p: &Path, n: usize) -> String {
    // (a line has 5000 letters at most in what is read of it: a log may be any size, and any bytes)
    let Ok((all, end, _)) = diag::read_ends(p, 0, n * 5000) else { return String::new() };
    let t = String::from_utf8_lossy(end.as_deref().unwrap_or(&all));
    let l: Vec<&str> = t.lines().collect();
    l[l.len().saturating_sub(n)..].join("\n")
}

/// winedbg's crash file, cut to what helps: the registers and the whole backtrace (its top frames name the cause), the
/// module list, the threads of the crashed process only (the `<==` one), and the system information. A plain tail cut
/// off a big app's top frames: Paint 3D's 200 modules and 300 threads filled it (crash report 13).
fn backtrace(t: &str) -> String {
    const HEAD: usize = 600;
    let lines: Vec<&str> = t.lines().collect();
    let at = |name: &str| lines.iter().position(|l| *l == name);
    let (modules, threads, system) = (at("Modules:"), at("Threads:"), at("System information:"));
    let head_end = modules.or(threads).or(system).unwrap_or(lines.len());
    let mut out: Vec<&str> = lines[..head_end.min(HEAD)].to_vec();
    if head_end > HEAD {
        out.push("...");
    }
    if let Some(m) = modules {
        out.extend(&lines[m..threads.or(system).unwrap_or(lines.len()).max(m)]);
    }
    if let Some(th) = threads {
        let end = system.unwrap_or(lines.len()).max(th);
        out.push(lines[th]);
        // a process line starts without a tab, its threads with one; keep the block holding the crashed thread
        let mut block: Vec<&str> = Vec::new();
        let mut keep = false;
        for l in &lines[th + 1..end] {
            if !l.starts_with('\t') && !l.starts_with("process") {
                if keep {
                    break;
                }
                block.clear();
            }
            keep |= l.contains("<==");
            block.push(l);
        }
        if keep {
            if let Some(h) = lines[th + 1..end].iter().find(|l| l.starts_with("process")) {
                out.push(h);
            }
            out.extend(block.iter().filter(|l| !l.starts_with("process")));
        }
    }
    if let Some(sy) = system {
        out.extend(&lines[sy..]);
    }
    out.join("\n")
}

/// The report on `app`'s run whose log is `log`: the versions, the system, the end of the log, of a console runner's own
/// log (the log's `.runner.txt`) and, after a crash, of its backtrace (the log's `.crash.txt`). What "Copy problem
/// report" copies; a submitted report sends the details (diag.rs) and the whole logs besides.
pub fn text(app: &App, wine: &str, log: &Path) -> String {
    let gpus = diag::gpus();
    let gpu = gpus.iter().map(|g| format!("{} ({})", g.get("deviceName").cloned().unwrap_or_default(), diag::driver_of(g)))
        .collect::<Vec<_>>().join("; ");
    let session = match (std::env::var("XDG_SESSION_TYPE").unwrap_or_default(), std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()) {
        (t, d) if d.is_empty() => t,
        (t, d) => format!("{t}, {d}"),
    };
    let x11 = diag::x11_display().1;
    // what runs it: a console's runner, else wine-pogue
    let on = app.other.as_ref().and_then(|g| crate::consoles::Console::of(g.source)).map_or_else(
        || format!("wine-pogue {wine}"),
        |c| format!("{} {}", c.runner().program(), c.version().unwrap_or_else(|| "?".into())));
    let mut r = format!("App: {} ({}) {}{}\nPogue {}, {on}\nSystem: {}\nGPU: {}\nSession: {}\nX11: {x11}\n\nEnd of {}:\n```\n{}\n```\n",
                        app.title(), app.name, app.version.as_deref().unwrap_or("?"),
                        app.slot.as_ref().map(|s| format!(" (slot {s})")).unwrap_or_default(),
                        crate::selfinstall::VERSION, diag::os_name(), gpu, session,
                        log.file_name().unwrap_or_default().to_string_lossy(), tail(log, 200));
    let runner = crate::play::runner_log(log);
    if diag::read_ends(&runner, 0, 0).is_ok() {
        r += &format!("\nEnd of the runner's log ({}):\n```\n{}\n```\n", runner.file_name().unwrap_or_default().to_string_lossy(), tail(&runner, 200));
    }
    let crash = log.with_extension("crash.txt");
    if let Some(t) = crate::play::read_log(&crash) {
        r += &format!("\nCrash backtrace:\n```\n{}\n```\n", backtrace(&t));
    }
    diag::scrub(&r)
}

/// The JSON a report is sent as is kept under this (the collector takes 8 MB): long logs are cut harder until it fits.
const MAX_BODY: usize = 7_600_000;
/// The same for one kept for the owner's desk in arcade mode, which takes 4 MB.
const MAX_KEPT: usize = 3_800_000;

/// How much of a long log is tried: its first and its last bytes, less while it doesn't fit.
const CUTS: [(usize, usize); 5] = [(1 << 20, 7 << 20), (512 << 10, 3 << 20), (256 << 10, 1 << 20), (128 << 10, 256 << 10), (32 << 10, 64 << 10)];

/// A log as a report carries it (diag::log_gz).
type Packed = Option<(String, usize, bool)>;

/// A log, and what it came to at each cut tried so far: compressing megabytes is done once.
struct Ladder {
    log: std::path::PathBuf,
    tried: Vec<Packed>,
}

impl Ladder {
    fn new(log: &Path) -> Ladder {
        Ladder { log: log.into(), tried: Vec::new() }
    }

    /// The log cut as little as lets its compressed form stay within `room`.
    fn packed(&mut self, room: usize) -> Packed {
        for (i, &(head, tail)) in CUTS.iter().enumerate() {
            if self.tried.len() == i {
                self.tried.push(diag::log_gz(&self.log, head, tail));
            }
            if let Some(p) = self.tried[i].as_ref().filter(|p| p.0.len() <= room) {
                return Some(p.clone());
            }
        }
        None
    }
}

/// A run log smaller than this says little: the runner's own comes first when there isn't room for both.
const TINY_LOG: u64 = 4 << 10;

/// The run's log and the console runner's own, in the `room` they have between them: one that is small leaves the other
/// the rest. When only one can go, the run's, unless it says next to nothing.
fn both_logs(log: &mut Ladder, runner: &mut Ladder, room: usize) -> (Packed, Packed) {
    let len = |p: &Packed| p.as_ref().map_or(0, |p| p.0.len());
    let (mut a, mut r) = (log.packed(room), runner.packed(room));
    if len(&a) + len(&r) > room {
        if len(&r) <= room / 2 {
            a = log.packed(room - len(&r));
        } else {
            if len(&a) > room / 2 {
                a = log.packed(room / 2);
            }
            r = runner.packed(room - len(&a));
        }
    }
    if a.is_none() || r.is_none() {
        if diag::read_ends(&log.log, 0, 0).is_ok_and(|(_, _, size)| size >= TINY_LOG) {
            a = log.packed(room);
            r = runner.packed(room - len(&a));
        } else {
            r = runner.packed(room);
            a = log.packed(room - len(&r));
        }
    }
    (a, r)
}

/// Add the logs to a report and keep it under `max` bytes, as the collector refuses a larger one whole: the list of the
/// game's files goes before a log does, and the text is cut if the rest alone is too much.
fn fit(b: &mut serde_json::Value, log: &Path, max: usize) {
    let runner = crate::play::runner_log(log);
    let (mut a, mut r) = (Ladder::new(log), Ladder::new(&runner));
    let size = |b: &serde_json::Value| serde_json::to_vec(b).map_or(0, |v| v.len());
    // (their names and numbers take a little besides)
    const NAMES: usize = 200;
    let (mut run, mut own) = both_logs(&mut a, &mut r, max.saturating_sub(size(b) + NAMES));
    let left_out = |p: &Packed, f: &Path| p.is_none() && diag::read_ends(f, 0, 0).is_ok();
    if (size(b) + NAMES > max || left_out(&run, log) || left_out(&own, &runner)) && b["files"]["list"].as_array().is_some_and(|l| !l.is_empty()) {
        b["files"]["list"] = serde_json::json!([]);
        b["files"]["list_dropped"] = true.into();
        (run, own) = both_logs(&mut a, &mut r, max.saturating_sub(size(b) + NAMES));
    }
    if size(b) + NAMES > max {
        b["files"] = serde_json::json!({ "list_dropped": true });
        // the start of the text and its end, less of them until it fits
        let all: Vec<char> = b["report"].as_str().unwrap_or_default().chars().collect();
        let mut keep = all.len();
        while size(b) + NAMES > max && keep > 0 {
            keep /= 2;
            b["report"] = all[..keep / 2].iter().chain(&all[all.len() - keep / 2..]).collect::<String>().into();
        }
        (run, own) = both_logs(&mut a, &mut r, max.saturating_sub(size(b) + NAMES));
    }
    for (name, p) in [("log", run), ("runner_log", own)] {
        if let Some((gz, size, cut)) = p {
            b[format!("{name}_gz")] = gz.into();
            b[format!("{name}_bytes")] = size.into();
            b[format!("{name}_cut")] = cut.into();
        }
    }
}

/// The report's version: 2 adds system, game, files and log_gz to the fields of 1; 3 adds kind and note; 4 adds
/// custom_title (the name the player gave the game, "" for its own) and program (its program's name, size and SHA-256);
/// 5 adds machine_id (analytics.rs's, the same one analytics send) and system's device, screens, versions, os_release
/// and languages; 6 adds runner_log_gz, runner_log_bytes and runner_log_cut (a console runner's own log, as log_gz and
/// its two), and game.settings.options and listed_patches for console games.
const REPORT_VERSION: u32 = 6;

/// Why a report was sent: a crash notice's "Submit Report", or a player sending the last log of a run that went wrong
/// without one ("Submit the last log to the developer").
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Crash,
    Log,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Crash => "crash",
            Kind::Log => "log",
        }
    }
}

/// What a submitted report carries: its text, the details (diag.rs) and the whole logs, compressed, in under `max` bytes.
fn body(app: &App, wine: &str, report: &str, log: &Path, kind: Kind, note: &str, max: usize) -> serde_json::Value {
    let mut b = serde_json::json!({
        "report_version": REPORT_VERSION,
        "machine_id": crate::analytics::machine_id(),
        "kind": kind.as_str(),
        "note": diag::scrub(note.trim()),
        "pogue": crate::selfinstall::VERSION,
        "wine_pogue": wine,
        "app": app.title(),
        "custom_title": diag::custom_title(app),
        "program": diag::program(app),
        "package": app.name,
        "app_version": app.version.clone().unwrap_or_default(),
        "slot": app.slot.clone().unwrap_or_default(),
        "os": diag::os_name(),
        "report": report,
        "system": diag::system(),
        "game": diag::game(app),
        "files": diag::files(app),
    });
    fit(&mut b, log, max);
    b
}

/// For testing (--test-report): what a report on `app` sends, without the logs themselves (only their compressed sizes).
pub fn preview(app: &App, wine: &str, log: &Path) -> serde_json::Value {
    let mut b = body(app, wine, &text(app, wine, log), log, Kind::Crash, "", MAX_BODY);
    // POGUE_TEST_REPORT_FULL=1 keeps the logs, to send the body to a test receiver
    for name in ["log_gz", "runner_log_gz"] {
        if let Some(gz) = b.get(name).and_then(|v| v.as_str()).map(str::len).filter(|_| std::env::var_os("POGUE_TEST_REPORT_FULL").is_none()) {
            b[name] = format!("<{gz} bytes of base64>").into();
        }
    }
    b
}

/// The report on a crash, as it is sent: arcade mode keeps it for the owner's desk instead (arcade.rs).
pub fn to_send(app: &App, wine: &str, log: &Path) -> serde_json::Value {
    body(app, wine, &text(app, wine, log), log, Kind::Crash, "", MAX_KEPT)
}

/// Send the report on `app`'s run (its log `log`) in the background. Its outcome is ignored; the handle lets a caller
/// that is about to exit wait for it to finish (it gives up after two minutes).
pub fn submit(app: &App, wine: &str, log: &Path) -> std::thread::JoinHandle<()> {
    submit_with(app, wine, log, Kind::Crash, "")
}

/// `submit`, saying why it is sent, with what the player wrote about it (`note`, may be empty). Never in arcade mode: only
/// the owner's desk sends reports then.
pub fn submit_with(app: &App, wine: &str, log: &Path, kind: Kind, note: &str) -> std::thread::JoinHandle<()> {
    let (app, wine, log, note) = (app.clone(), wine.to_string(), log.to_path_buf(), note.to_string());
    std::thread::spawn(move || {
        if crate::paths::DEV || crate::arcade::is_on() {
            return;
        }
        let report = text(&app, &wine, &log);
        let body = body(&app, &wine, &report, &log, kind, &note, MAX_BODY);
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(10))
            // (megabytes, over a slow line)
            .timeout(std::time::Duration::from_secs(120))
            .user_agent(concat!("pogue/", env!("CARGO_PKG_VERSION")))
            .try_proxy_from_env(true)
            .build();
        let _ = agent.post(URL).send_json(body);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backtrace_keeps_top_frames() {
        let mut t = String::from("Unhandled exception: page fault\nBacktrace:\n");
        for i in 0..80 {
            t += &format!("  {i} 0x1 in app (+0x{i:x})\n");
        }
        t += "0x1 app+0x1: movq (%rcx), %rax\nModules:\nModule  Address\nPE  1-2  Deferred  app\nThreads:\n";
        t += "process  tid      prio    name (all IDs are in hex)\n00000020 (D) C:\\app.exe\n\t00000024    1 <== \n\t00000028    0\n";
        for p in 0..200 {
            t += &format!("{p:08x} other.exe\n\t{p:08x}    0\n");
        }
        t += "System information:\n    Wine build: wine-x\n";
        let b = backtrace(&t);
        assert!(b.contains("  0 0x1 in app (+0x0)") && b.contains("  79 0x1"));
        assert!(b.contains("PE  1-2  Deferred  app") && b.contains("C:\\app.exe") && b.contains("00000028"));
        assert!(!b.contains("other.exe") && b.ends_with("    Wine build: wine-x"));
        // a file without the sections (winedbg could not attach) is kept as it is
        assert_eq!(backtrace("Can't attach process 0020: error 5"), "Can't attach process 0020: error 5");
    }

    /// Letters that hardly compress.
    fn noise(bytes: usize, mut seed: u64) -> Vec<u8> {
        (0..bytes).map(|i| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            if i % 80 == 79 { b'\n' } else { 33 + (seed % 94) as u8 }
        }).collect()
    }

    /// What a log in a report unpacks to.
    fn unpacked(b: &serde_json::Value, name: &str) -> String {
        use std::io::Read;
        const T: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let (mut bytes, mut n, mut bits) = (Vec::new(), 0u32, 0);
        for c in b[name].as_str().unwrap().chars().filter(|c| *c != '=') {
            n = n << 6 | T.find(c).unwrap() as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                bytes.push((n >> bits) as u8);
            }
        }
        let mut s = String::new();
        flate2::read::GzDecoder::new(&bytes[..]).read_to_string(&mut s).unwrap();
        s
    }

    #[test]
    fn two_logs_share_the_room() {
        let dir = std::env::temp_dir().join(format!("pogue-report-logs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("run-x-1.log");
        let runner = crate::play::runner_log(&log);
        assert_eq!(runner, dir.join("run-x-1.runner.txt"));
        let app = App::default();
        let sent = |max: usize| {
            let t = text(&app, "?", &log);
            let b = body(&app, "?", &t, &log, Kind::Crash, "", max);
            assert!(serde_json::to_vec(&b).unwrap().len() <= max);
            b
        };
        // an empty run log: the runner's has the room, and its end is in the text
        std::fs::write(&log, "").unwrap();
        let home = crate::paths::home().display().to_string();
        std::fs::write(&runner, [noise(3 << 20, 1), format!("\n{home}/made-up.iso\nthe runner's last line\n").into_bytes()].concat()).unwrap();
        assert!(text(&app, "?", &log).contains("End of the runner's log (run-x-1.runner.txt):"));
        let b = sent(MAX_BODY);
        assert_eq!((&b["log_bytes"], &b["runner_log_cut"]), (&0.into(), &false.into()));
        assert_eq!(b["runner_log_bytes"].as_u64(), std::fs::metadata(&runner).ok().map(|m| m.len()));
        let got = unpacked(&b, "runner_log_gz");
        assert!(got.ends_with("~/made-up.iso\nthe runner's last line\n") && !got.contains(&format!("{home}/")));
        // both too long for the room: both are there, cut, with their ends
        std::fs::write(&log, [noise(9 << 20, 2), b"the run's last line\n".to_vec()].concat()).unwrap();
        std::fs::write(&runner, [noise(9 << 20, 3), b"the runner's last line\n".to_vec()].concat()).unwrap();
        for max in [MAX_BODY, MAX_KEPT] {
            let b = sent(max);
            assert_eq!((&b["log_cut"], &b["runner_log_cut"]), (&true.into(), &true.into()));
            assert!(unpacked(&b, "log_gz").ends_with("the run's last line\n"));
            assert!(unpacked(&b, "runner_log_gz").ends_with("the runner's last line\n"));
        }
        // a small run log leaves the runner's what it doesn't need
        std::fs::write(&log, "short\n").unwrap();
        let b = sent(MAX_BODY);
        assert_eq!(unpacked(&b, "log_gz"), "short\n");
        assert!(b["runner_log_gz"].as_str().unwrap().len() > MAX_BODY / 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_report_is_never_too_large() {
        let dir = std::env::temp_dir().join(format!("pogue-report-large-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("run-x-1.log");
        let runner = crate::play::runner_log(&log);
        // letters that hardly compress
        let random = |mut seed: u64| -> Vec<u8> {
            (0..64 << 20).map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 24) as u8 & 0x7f
            }).collect()
        };
        std::fs::write(&log, random(4)).unwrap();
        std::fs::write(&runner, random(5)).unwrap();
        let report = |files: usize, text: usize| {
            let list: Vec<_> = (0..files).map(|i| serde_json::json!({ "name": format!("made-up-{i}.dll"), "size": i, "sha256": "0".repeat(64) })).collect();
            serde_json::json!({ "report": "r".repeat(text), "system": { "os": "x" }, "game": { "kind": "x" }, "files": { "status": "no block map", "list": list } })
        };
        let size = |b: &serde_json::Value| serde_json::to_vec(b).unwrap().len();
        // a list of 2 MB, one far over the limit, and a text over it too
        for (max, files, text, kept) in [(MAX_KEPT, 16_000, 100, true), (MAX_KEPT, 80_000, 100, false), (MAX_BODY, 16_000, 9 << 20, false)] {
            let mut b = report(files, text);
            fit(&mut b, &log, max);
            assert!(size(&b) <= max, "{} > {max}", size(&b));
            assert!(b["report"].is_string() && b["system"]["os"] == "x" && b["game"]["kind"] == "x");
            assert_eq!(b["files"]["list_dropped"].as_bool().unwrap_or(false), !kept);
            assert!(b["log_gz"].is_string() && b["runner_log_gz"].is_string());
        }
        // room for one only: the run's log, or the runner's when the run's says nothing
        let both = |room| both_logs(&mut Ladder::new(&log), &mut Ladder::new(&runner), room);
        let (a, r) = both(140_000);
        assert!(a.is_some() && r.is_none());
        std::fs::write(&log, "short\n").unwrap();
        let (a, r) = both(140_000);
        assert!(a.is_some() && r.is_some_and(|r| r.0.len() + a.unwrap().0.len() <= 140_000));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failures_stay_quiet() {
        // a server that refuses the connection: submit still finishes, without a panic or anything shown
        let app = App::default();
        let dir = std::env::temp_dir().join(format!("pogue-report-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("run.log");
        std::fs::write(&log, "line\n").unwrap();
        let t = text(&app, "12.0-rc1-pogue13", &log);
        assert!(t.contains("wine-pogue 12.0-rc1-pogue13") && t.contains("line"));
        let b = body(&app, "12.0-rc1-pogue13", &t, &log, Kind::Log, "  black screen after the intro \n", MAX_BODY);
        assert_eq!(b["wine_pogue"], "12.0-rc1-pogue13");
        assert_eq!(b["report"], t.as_str());
        assert_eq!(b["report_version"], 6);
        assert!(b.get("runner_log_gz").is_none() && !t.contains("runner's log"));
        assert_eq!(b["machine_id"].as_str().map(str::len), Some(64));
        assert!(b["custom_title"].is_string() && b["program"].is_null());
        assert_eq!(b["kind"], "log");
        assert_eq!(b["note"], "black screen after the intro");
        assert_eq!(b["log_bytes"], 5);
        assert!(b["system"]["kernel"].is_string() && b["game"]["last_run"].is_object());
        let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(2)).build();
        assert!(agent.post("http://127.0.0.1:9/pogue_crash_report.php").send_json(b).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
