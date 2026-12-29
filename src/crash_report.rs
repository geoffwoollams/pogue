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

/// The report on `app`'s run whose log is `log`: the versions, the system, the end of the log and, after a crash, of
/// its backtrace (the log's `.crash.txt`). What "Copy problem report" copies; a submitted report sends the details
/// (diag.rs) and the whole log besides.
pub fn text(app: &App, wine: &str, log: &Path) -> String {
    let gpus = diag::gpus();
    let gpu = gpus.iter().map(|g| format!("{} ({})", g.get("deviceName").cloned().unwrap_or_default(), diag::driver_of(g)))
        .collect::<Vec<_>>().join("; ");
    let session = match (std::env::var("XDG_SESSION_TYPE").unwrap_or_default(), std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()) {
        (t, d) if d.is_empty() => t,
        (t, d) => format!("{t}, {d}"),
    };
    let x11 = diag::x11_display().1;
    let mut r = format!("App: {} ({}) {}{}\nPogue {}, wine-pogue {wine}\nSystem: {}\nGPU: {}\nSession: {}\nX11: {x11}\n\nEnd of {}:\n```\n{}\n```\n",
                        app.title(), app.name, app.version.as_deref().unwrap_or("?"),
                        app.slot.as_ref().map(|s| format!(" (slot {s})")).unwrap_or_default(),
                        crate::selfinstall::VERSION, diag::os_name(), gpu, session,
                        log.file_name().unwrap_or_default().to_string_lossy(), tail(log, 200));
    let crash = log.with_extension("crash.txt");
    if crash.exists() {
        r += &format!("\nCrash backtrace:\n```\n{}\n```\n", backtrace(&String::from_utf8_lossy(&std::fs::read(&crash).unwrap_or_default())));
    }
    diag::scrub(&r)
}

/// The JSON a report is sent as is kept under this (the collector takes 4 MB): a long log is cut harder until it fits.
const MAX_BODY: usize = 3_800_000;

/// The report's version: 2 adds system, game, files and log_gz to the fields of 1; 3 adds kind and note; 4 adds
/// custom_title (the name the player gave the game, "" for its own) and program (its program's name, size and SHA-256);
/// 5 adds machine_id (analytics.rs's, the same one analytics send) and system's device, screens, versions, os_release
/// and languages.
const REPORT_VERSION: u32 = 5;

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

/// What a submitted report carries: its text, the details (diag.rs) and the whole log, compressed.
fn body(app: &App, wine: &str, report: &str, log: &Path, kind: Kind, note: &str) -> serde_json::Value {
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
    let base = serde_json::to_vec(&b).map(|v| v.len()).unwrap_or(0);
    // the first megabyte and the last 7 of a long log; less while it doesn't fit
    for (head, tail) in [(1 << 20, 7 << 20), (512 << 10, 3 << 20), (256 << 10, 1 << 20), (128 << 10, 256 << 10)] {
        if let Some((gz, size, cut)) = diag::log_gz(log, head, tail) {
            if base + gz.len() < MAX_BODY {
                b["log_gz"] = gz.into();
                b["log_bytes"] = size.into();
                b["log_cut"] = cut.into();
                break;
            }
        }
    }
    b
}

/// For testing (--test-report): what a report on `app` sends, without the log itself (only its compressed size).
pub fn preview(app: &App, wine: &str, log: &Path) -> serde_json::Value {
    let mut b = body(app, wine, &text(app, wine, log), log, Kind::Crash, "");
    // POGUE_TEST_REPORT_FULL=1 keeps the log, to send the body to a test receiver
    if let Some(gz) = b.get("log_gz").and_then(|v| v.as_str()).map(str::len).filter(|_| std::env::var_os("POGUE_TEST_REPORT_FULL").is_none()) {
        b["log_gz"] = format!("<{gz} bytes of base64>").into();
    }
    b
}

/// The report on a crash, as it is sent: arcade mode keeps it for the owner's desk instead (arcade.rs).
pub fn to_send(app: &App, wine: &str, log: &Path) -> serde_json::Value {
    body(app, wine, &text(app, wine, log), log, Kind::Crash, "")
}

/// Send the report on `app`'s run (its log `log`) in the background. Its outcome is ignored; the handle lets a caller
/// that is about to exit wait for it to finish (it gives up after 20 seconds).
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
        let body = body(&app, &wine, &report, &log, kind, &note);
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(20))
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
        let b = body(&app, "12.0-rc1-pogue13", &t, &log, Kind::Log, "  black screen after the intro \n");
        assert_eq!(b["wine_pogue"], "12.0-rc1-pogue13");
        assert_eq!(b["report"], t.as_str());
        assert_eq!(b["report_version"], 5);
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
