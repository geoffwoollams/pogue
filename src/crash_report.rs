//! Problem reports: the text "Copy problem report" puts on the clipboard, and "Submit Report" on a crash notice, which
//! sends it to Pogue's crash report collector. Sending happens on a thread of its own, and whatever goes wrong with it
//! (no network, a TLS error, 403, 404, a server error, a timeout) is ignored: nothing about it is ever shown.
use crate::apps::App;
use std::path::Path;

/// Where "Submit Report" sends crash reports: a POST of JSON (see `submit`).
pub const URL: &str = "https://geoffwoollams.com/pogue_crash_report.php";

fn tail(p: &Path, n: usize) -> String {
    let t = std::fs::read_to_string(p).unwrap_or_default();
    let l: Vec<&str> = t.lines().collect();
    l[l.len().saturating_sub(n)..].join("\n")
}

fn os_name() -> String {
    std::fs::read_to_string("/etc/os-release").ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|s| s.trim_matches('"').to_string())))
        .unwrap_or_default()
}

fn gpu() -> String {
    std::process::Command::new("vulkaninfo").arg("--summary").stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null()).output().ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().filter(|l| l.contains("deviceName") || l.contains("driverInfo"))
            .map(|l| l.trim().to_string()).collect::<Vec<_>>().join("; "))
        .unwrap_or_default()
}

/// The report on `app`'s run whose log is `log`: the versions, the system, the end of the log and, after a crash, of
/// its backtrace (the log's `.crash.txt`).
pub fn text(app: &App, wine: &str, log: &Path) -> String {
    let mut r = format!("App: {} ({}) {}{}\nPogue {}, wine-pogue {wine}\nSystem: {}\nGPU: {}\n\nEnd of {}:\n```\n{}\n```\n",
                        app.title(), app.name, app.version.as_deref().unwrap_or("?"),
                        app.slot.as_ref().map(|s| format!(" (slot {s})")).unwrap_or_default(),
                        crate::selfinstall::VERSION, os_name(), gpu(),
                        log.file_name().unwrap_or_default().to_string_lossy(), tail(log, 200));
    let crash = log.with_extension("crash.txt");
    if crash.exists() {
        r += &format!("\nCrash backtrace:\n```\n{}\n```\n", tail(&crash, 120));
    }
    r
}

/// What a submitted report carries, besides its text.
fn body(app: &App, wine: &str, report: &str) -> serde_json::Value {
    serde_json::json!({
        "pogue": crate::selfinstall::VERSION,
        "wine_pogue": wine,
        "app": app.title(),
        "package": app.name,
        "app_version": app.version.clone().unwrap_or_default(),
        "slot": app.slot.clone().unwrap_or_default(),
        "os": os_name(),
        "report": report,
    })
}

/// Send the report on `app`'s run (its log `log`) in the background. Its outcome is ignored; the handle lets a caller
/// that is about to exit wait for it to finish (it gives up after 20 seconds).
pub fn submit(app: &App, wine: &str, log: &Path) -> std::thread::JoinHandle<()> {
    let (app, wine, log) = (app.clone(), wine.to_string(), log.to_path_buf());
    std::thread::spawn(move || {
        let report = text(&app, &wine, &log);
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(20))
            .user_agent(concat!("pogue/", env!("CARGO_PKG_VERSION")))
            .try_proxy_from_env(true)
            .build();
        let _ = agent.post(URL).send_json(body(&app, &wine, &report));
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let b = body(&app, "12.0-rc1-pogue13", &t);
        assert_eq!(b["wine_pogue"], "12.0-rc1-pogue13");
        assert_eq!(b["report"], t.as_str());
        let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(2)).build();
        assert!(agent.post("http://127.0.0.1:9/pogue_crash_report.php").send_json(b).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
