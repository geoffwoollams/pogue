//! Analytics: off unless the player turns it on (Settings, or the first start's page). Each time Pogue opens it sends,
//! in the background and ignoring any failure as crash reports do, what helps decide what to work on next:
//! - this machine's id: a SHA-256 of "pogue:" and /etc/machine-id, never the machine id itself (crash reports carry the
//!   same id, so a crash can be matched with the rest);
//! - the system (diag.rs's: the OS, kernel, graphics drivers and other versions, the kind of device, screens,
//!   controllers, the session, gamescope and Xwayland, languages), with the home folder written ~;
//! - Pogue's settings that differ from their defaults (not the window's place, the gamertag, picture or location);
//! - each game set up in Pogue itself (Store apps and the Windows, Windows 3.x and DOS games added here, not other
//!   launchers' games): its name and the name the player gave it, its program's SHA-256, how often and how long it was
//!   played and when last, how its last run ended, its runner, and its settings that differ from their defaults.
//!
//! When nothing changed since the last time (within a week), only a ping is sent: the id and the versions.
//! Everything is English (never t!): it is read by the developer.
use crate::apps::App;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Where analytics are sent: a POST of JSON (see `body`), next to the crash reports' collector.
pub const URL: &str = "https://geoffwoollams.com/pogue_analytics.php";

/// The body's version (the collector reads its fields by it).
const VERSION: u32 = 1;

/// A ping instead of the whole body when nothing changed, unless the last whole one is older than this.
const RESEND_SECONDS: u64 = 7 * 24 * 3600;

/// This machine's id for reports: a SHA-256 of "pogue:" and the machine id (/etc/machine-id, systemd's), so it is the
/// same for every Pogue on the machine and stays after Pogue is reinstalled, yet doesn't give the machine id away.
/// Without one, a random id Pogue keeps.
pub fn machine_id() -> String {
    let id = ["/etc/machine-id", "/var/lib/dbus/machine-id"].iter()
        .map(|p| std::fs::read_to_string(p).unwrap_or_default().trim().to_string()).find(|s| s.len() >= 16);
    let id = id.unwrap_or_else(|| {
        let f = crate::paths::gui_config().join("machine-id");
        if let Some(s) = std::fs::read_to_string(&f).ok().map(|s| s.trim().to_string()).filter(|s| s.len() >= 16) {
            return s;
        }
        let mut h = Sha256::new();
        h.update(format!("{:?}{}{:?}", std::time::SystemTime::now(), std::process::id(), std::thread::current().id()));
        let s = hex(&h.finalize());
        let _ = std::fs::create_dir_all(crate::paths::gui_config());
        let _ = std::fs::write(&f, &s);
        s
    });
    let mut h = Sha256::new();
    h.update(b"pogue:");
    h.update(id.as_bytes());
    hex(&h.finalize())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The keys of Pogue's settings never sent: the window, what was open, and what is personal.
const PRIVATE_SETTINGS: &[&str] = &["window_size", "window_pos", "window_ppp", "maximized", "last_selected", "gamertag", "gamerpic",
    "mc_skin", "mc_skin_model",
    "location", "location_cleared", "lan_peers", "net_anyway", "library_folders", "games_folder", "games_folder_disk", "games_folders_before", "network_name", "skipped_self_version", "options_open", "launchers_open", "permissions_open", "addons_open",
    "dos_open", "controls_open", "players_open", "sidebar_hidden", "hidden"];

/// `v`'s keys whose values differ from `default`'s (both objects), less `skip`.
fn changed(v: &Value, default: &Value, skip: &[&str]) -> Value {
    let mut out = serde_json::Map::new();
    if let (Some(v), Some(d)) = (v.as_object(), default.as_object()) {
        for (k, x) in v {
            if !skip.contains(&k.as_str()) && d.get(k) != Some(x) {
                out.insert(k.clone(), x.clone());
            }
        }
    }
    Value::Object(out)
}

/// Pogue's settings that differ from their defaults.
fn settings_changed() -> Value {
    let s = crate::settings::Settings::load();
    let mut v = changed(&serde_json::to_value(&s).unwrap_or_default(), &serde_json::to_value(crate::settings::Settings::default()).unwrap_or_default(),
        PRIVATE_SETTINGS);
    if let Some(p) = v.get("custom_runtime").and_then(|p| p.as_str()).map(crate::diag::scrub) {
        v["custom_runtime"] = json!(p);
    }
    if !s.library_folders.is_empty() {
        v["library_folder_count"] = json!(s.library_folders.len());
    }
    if !s.hidden.is_empty() {
        v["hidden_games"] = json!(s.hidden.len());
    }
    v
}

/// The keys of a Windows game's settings that say which game it is rather than how it's set (sent apart, or not at all).
const WIN_IDENTITY: &[&str] = &["id", "title", "exe", "args", "workdir", "prefix", "created_prefix", "kind", "exe_hash", "known", "icon_from", "cd_image"];

/// A game's settings without where its files are and which computer it plays with.
fn leave_out_places(v: &mut Value) {
    if let Some(os) = v.get_mut("os").and_then(|o| o.as_object_mut()) {
        ["disk", "install", "dos"].iter().for_each(|k| { os.remove(*k); });
    }
    if let Some(ipx) = v.get_mut("dos").and_then(|d| d.get_mut("ipx")) {
        *ipx = json!(ipx.as_str().is_some_and(|s| !s.trim().is_empty()));
    }
}

/// A report's game without where it is (folders' paths, free space and file systems), which isn't wanted here.
fn leave_out_folders(g: &mut Value) {
    if let Some(o) = g.as_object_mut() {
        ["folder", "prefix", "runner_prefix", "package", "last_good"].iter().for_each(|k| { o.remove(*k); });
    }
    if let Some(r) = g.get_mut("runner").and_then(|r| r.as_object_mut()) {
        r.remove("folder");
    }
}

/// The games set up in Pogue itself: the Store apps, and the Windows, 3.x and DOS games added here.
fn games() -> Vec<App> {
    let mut out = crate::apps::Cached::load().uwp;
    out.extend(crate::wingames::load_all().iter().map(crate::others::from_wingame).map(|g| crate::others::to_app(&g)));
    out
}

/// A program's SHA-256, kept by its size and change time so each start doesn't read every game again.
fn program_cached(app: &App, cache: &mut serde_json::Map<String, Value>) -> Value {
    let Some(exe) = crate::diag::main_program(app).filter(|p| p.is_file()) else { return Value::Null };
    let meta = exe.metadata().ok();
    let stamp = format!("{}:{}", meta.as_ref().map(|m| m.len()).unwrap_or(0),
        meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0));
    let key = exe.to_string_lossy().to_string();
    if let Some(v) = cache.get(&key).filter(|v| v["stamp"] == json!(stamp)) {
        return v["program"].clone();
    }
    let v = crate::diag::program(app);
    cache.insert(key, json!({ "stamp": stamp, "program": v }));
    v
}

fn game(app: &App, cache: &mut serde_json::Map<String, Value>) -> Value {
    let mut g = crate::diag::game(app);
    leave_out_folders(&mut g);
    match &app.other {
        None => {
            let default = crate::diag::uwp_settings(app, &crate::apps::AppOptions::default());
            g["settings"] = changed(&g["settings"], &default, &["exe", "env"]);
            let o = crate::apps::AppOptions::load_with_defaults(&app.settings_file, false, false);
            if o.exe.as_deref().is_some_and(|e| !e.trim().is_empty()) {
                g["settings"]["exe"] = json!(o.exe);
            }
            if !o.extra.trim().is_empty() {
                g["settings"]["env"] = crate::diag::uwp_settings(app, &o)["env"].clone();
            }
        }
        Some(other) => {
            if let Some(w) = crate::wingames::load(other.native_id()) {
                let mut v = changed(&serde_json::to_value(&w).unwrap_or_default(), &serde_json::to_value(crate::wingames::WinGame::default()).unwrap_or_default(),
                    WIN_IDENTITY);
                if v.get("env").is_some() {
                    v["env"] = json!(w.env.lines().filter_map(|l| l.split_once('=').map(|(k, _)| k.trim().to_string())).collect::<Vec<_>>());
                }
                leave_out_places(&mut v);
                g["settings"] = v;
                g["program_type"] = json!(format!("{:?}", crate::peicon::kind(&w.exe)));
            }
        }
    }
    let rec = crate::play::record(&app.play_key());
    g["title"] = json!(app.title());
    g["custom_title"] = json!(crate::diag::custom_title(app));
    g["package"] = json!(app.name);
    g["version"] = json!(app.version.clone().unwrap_or_default());
    g["slot"] = json!(app.slot.clone().unwrap_or_default());
    g["program"] = program_cached(app, cache);
    g["play"] = json!({ "sessions": rec.sessions, "seconds": rec.seconds, "last_played": rec.last_played });
    g
}

/// What is sent: see the top of this file.
pub fn body() -> Value {
    let settings = crate::settings::Settings::load();
    let cache_file = cache_dir().join("analytics-programs.json");
    let mut cache: serde_json::Map<String, Value> = std::fs::read(&cache_file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    let games: Vec<Value> = games().iter().map(|a| game(a, &mut cache)).collect();
    if let Ok(d) = serde_json::to_vec(&cache) {
        let _ = crate::util::write_atomic(&cache_file, &d);
    }
    let mut system = crate::diag::system();
    // what changes from one start to the next on its own, so it isn't seen as a change
    if let Some(o) = system.as_object_mut() {
        o.remove("ram_available_mb");
    }
    json!({
        "analytics_version": VERSION,
        "machine_id": machine_id(),
        "pogue": crate::selfinstall::VERSION,
        "wine_pogue": crate::runtime::Runtime::current(&settings).wine_version().unwrap_or_default(),
        "language": crate::i18n::current().code,
        "system": system,
        "settings": settings_changed(),
        "games": games,
    })
}

fn cache_dir() -> PathBuf {
    crate::paths::gui_cache()
}

fn last_file() -> PathBuf {
    cache_dir().join("analytics-last.json")
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// What to send now: the whole body, or a ping when it is the same as the last one sent (within RESEND_SECONDS); and
/// the body's hash, kept once it's sent.
fn to_send(body: &Value, last: &Path) -> (Value, String) {
    let hash = hex(&Sha256::digest(serde_json::to_vec(body).unwrap_or_default()));
    let prev: Value = std::fs::read(last).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    let same = prev["hash"] == json!(hash) && prev["at"].as_u64().is_some_and(|t| now().saturating_sub(t) < RESEND_SECONDS);
    if same {
        let ping = json!({ "analytics_version": VERSION, "ping": true, "machine_id": body["machine_id"], "pogue": body["pogue"],
                           "wine_pogue": body["wine_pogue"] });
        (ping, hash)
    } else {
        (body.clone(), hash)
    }
}

/// Send analytics, in the background, when the player turned them on. Failures are ignored.
pub fn send_if_on() {
    if crate::paths::DEV || !crate::settings::Settings::load().analytics || std::env::var_os("POGUE_TEST_SCREENSHOT").is_some() {
        return;
    }
    std::thread::spawn(|| {
        let body = body();
        let last = last_file();
        let (send, hash) = to_send(&body, &last);
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(30))
            .user_agent(concat!("pogue/", env!("CARGO_PKG_VERSION")))
            .try_proxy_from_env(true)
            .build();
        if agent.post(URL).send_json(send).is_ok() {
            let _ = crate::util::write_atomic(&last, &serde_json::to_vec(&json!({ "hash": hash, "at": now() })).unwrap_or_default());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_is_a_hash() {
        let id = machine_id();
        assert_eq!(id.len(), 64);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
        let raw = std::fs::read_to_string("/etc/machine-id").unwrap_or_default();
        assert!(raw.trim().is_empty() || !id.contains(raw.trim()));
        assert_eq!(id, machine_id());
    }

    #[test]
    fn nothing_says_where_or_who() {
        let w = crate::wingames::WinGame {
            os: Some(crate::guestos::OsSettings { disk: "/SECRET/c.img".into(), ..Default::default() }),
            dos: crate::wingames::DosSettings { ipx: "SECRET.example:213".into(), windowed: true, ..Default::default() },
            ..Default::default()
        };
        let mut v = serde_json::to_value(&w).unwrap();
        assert!(v.to_string().contains("SECRET"));
        leave_out_places(&mut v);
        assert!(!v.to_string().contains("SECRET"));
        assert_eq!((&v["dos"]["ipx"], &v["dos"]["windowed"]), (&json!(true), &json!(true)));
        let s = crate::settings::Settings { library_folders: vec!["/SECRET".into()], games_folder: Some("/SECRET".into()), games_folder_disk: Some("/SECRET".into()), games_folders_before: vec!["/SECRET".into()], network_name: "SECRET".into(), lan_peers: "SECRET".into(), gamertag: "SECRET".into(), ..Default::default() };
        let v = changed(&serde_json::to_value(&s).unwrap(), &serde_json::to_value(crate::settings::Settings::default()).unwrap(), PRIVATE_SETTINGS);
        assert_eq!(v, json!({}));
    }

    #[test]
    fn no_folders_of_a_game() {
        let folder = json!({ "path": "/SECRET", "free_mb": 5 });
        let mut g = json!({ "kind": "x", "folder": folder, "prefix": folder, "runner_prefix": folder, "package": {}, "last_good": {},
                            "runner": { "kind": "k", "version": "1", "folder": "/SECRET" } });
        leave_out_folders(&mut g);
        assert_eq!(g, json!({ "kind": "x", "runner": { "kind": "k", "version": "1" } }));
    }

    #[test]
    fn only_changes_are_sent() {
        let v = json!({ "a": 1, "b": 2, "window_size": [1, 2] });
        let d = json!({ "a": 1, "b": 3, "window_size": null });
        assert_eq!(changed(&v, &d, PRIVATE_SETTINGS), json!({ "b": 2 }));
    }

    #[test]
    fn a_ping_when_nothing_changed() {
        let dir = std::env::temp_dir().join(format!("pogue-analytics-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let last = dir.join("last.json");
        let body = json!({ "machine_id": "x", "pogue": "1", "wine_pogue": "w", "games": [] });
        let (send, hash) = to_send(&body, &last);
        assert!(send.get("games").is_some());
        std::fs::write(&last, serde_json::to_vec(&json!({ "hash": hash, "at": now() })).unwrap()).unwrap();
        let (send, _) = to_send(&body, &last);
        assert_eq!(send["ping"], true);
        assert!(send.get("games").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
