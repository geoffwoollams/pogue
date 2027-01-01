//! An app's add-ons (DLC) as the Microsoft Store's public catalogue lists them (the runner's `wine Game.exe --list-dlc
//! --json`), cached per package under Pogue's cache folder and fetched again on request.
//!
//! Free add-ons are reported as owned unless the player turned them off (the settings file's UWP_DLC_OFF).
//! Users can also manually add any add-on codes, including paid ones, through the app's settings.
//! Entries wine-pogue's defaults for the app list are kept as they are (hidden add-ons the catalogue doesn't show).
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::runtime::Runtime;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Addon {
    pub store_id: String,
    #[serde(default)]
    pub token: String,
    /// Durable, Consumable or Bundle.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    pub price: Option<f64>,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub free: bool,
    #[serde(default)]
    pub contains: Vec<String>,
}

impl Addon {
    /// Something a game can be told it owns.
    pub fn reportable(&self) -> bool {
        !self.token.is_empty()
    }
    /// Its WINE_APP_STORE_PACKAGES entry.
    pub fn entry(&self) -> String {
        let kind = if self.kind == "Consumable" { "Consumable" } else { "Durable" };
        format!("{}:{}:{kind}", self.store_id, self.token)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Catalogue {
    #[serde(default)]
    pub store_id: String,
    #[serde(default)]
    pub addons: Vec<Addon>,
    /// When it was fetched (seconds since 1970).
    #[serde(default)]
    pub fetched: u64,
    /// From Pogue's list of games (knownapps.json), the Store not answering.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_list: bool,
}

impl Catalogue {
    pub fn find(&self, store_id: &str) -> Option<&Addon> {
        self.addons.iter().find(|a| a.store_id.eq_ignore_ascii_case(store_id))
    }
    /// The free add-ons a game is told it owns: every free one the player didn't turn off.
    pub fn free_on(&self, off: &[String]) -> Vec<String> {
        self.addons.iter()
            .filter(|a| a.free && a.reportable() && !off.iter().any(|o| o.eq_ignore_ascii_case(&a.store_id)))
            .map(Addon::entry)
            .collect()
    }
    /// Whether the catalogue says this entry's add-on costs money.
    pub fn is_paid(&self, entry: &str) -> bool {
        self.find(store_id_of(entry)).map(|a| !a.free).unwrap_or(false)
    }
}

/// The Store ID of a `StoreId:InAppOfferToken:Kind` entry.
pub fn store_id_of(entry: &str) -> &str {
    entry.split(':').next().unwrap_or("").trim()
}

pub fn cache_file(name: &str) -> PathBuf {
    paths::gui_cache().join("dlc").join(format!("{name}.json"))
}

/// The cached catalogue of a package, if it was fetched before.
pub fn cached(name: &str) -> Option<Catalogue> {
    serde_json::from_slice(&std::fs::read(cache_file(name)).ok()?).ok()
}

/// Has the Store's own catalogue of the package been fetched (not only the list's)?
fn store_cached(name: &str) -> bool {
    cached(name).is_some_and(|c| !c.from_list) || (cache_file(name).exists() && cached(name).is_none())
}

/// What a fetch runs: the game's executable in its prefix, and the Store ID wine-pogue's conf or defaults give it.
#[derive(Debug, Clone)]
pub struct Target {
    pub exe: PathBuf,
    pub prefix: PathBuf,
    pub store_id: Option<String>,
}

impl Target {
    /// The app's executable (its manifest's) in its prefix, with the Store ID wine-pogue's conf or defaults give it.
    pub fn for_app(rt: &Runtime, app: &crate::apps::App) -> Target {
        // the app list knows the executable; a launch (--run) reads it from the manifest
        let exe = app.executable.clone().or_else(|| crate::uwp::package_info(rt, &app.app_dir).ok().map(|(_, e)| e))
            .and_then(|e| in_package(&app.app_dir, &e))
            .unwrap_or_default();
        let store_id = crate::export::conf_vars(rt, &app.name).get("WINE_APP_STORE_ID").cloned()
            .or_else(|| crate::export::defaults_vars(rt, &app.name).get("WINE_APP_STORE_ID").cloned())
            .filter(|s| !s.trim().is_empty());
        Target { exe, prefix: app.prefix.clone(), store_id }
    }
}

/// A manifest's program in its package's folder, matched regardless of case. None for a path that could lead out of it
/// (an absolute one, or one with a `..`).
fn in_package(dir: &std::path::Path, program: &str) -> Option<PathBuf> {
    let relative = program.replace('\\', "/");
    if relative.starts_with('/') || relative.split('/').any(|p| p == "..") {
        return None;
    }
    Some(crate::util::find_case_insensitive(dir, &relative).unwrap_or_else(|| dir.join(relative)))
}

/// Marks a failed fetch (offline, or a package the Store doesn't know), so launches don't retry it more than once a day.
fn failed_file(name: &str) -> PathBuf {
    cache_file(name).with_extension("failed")
}

fn mark_failed(name: &str) {
    let file = failed_file(name);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, b"");
}

/// Did a fetch fail in the last day? Then neither a launch nor the background tries again before then.
fn failed_recently(name: &str) -> bool {
    std::fs::metadata(failed_file(name)).and_then(|m| m.modified()).ok()
        .and_then(|t| t.elapsed().ok()).map(|age| age.as_secs() < 24 * 3600).unwrap_or(false)
}

/// How long a launch waits for a first fetch before the game starts without it (the fetch still finishes and is
/// cached for the next launch).
const FIRST_FETCH_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Before a UWP game's launch: when its add-ons were never fetched, fetch them now, so its free ones are on from its
/// first launch (games set up before Pogue listed add-ons, or never opened in Options). Returns the catalogue if it
/// came in time.
pub fn fetch_if_missing(rt: &Runtime, app: &crate::apps::App) -> Option<Catalogue> {
    if let Some(c) = cached(&app.name) {
        return Some(c);
    }
    if !app.is_uwp() || failed_recently(&app.name) || !runner_lists_dlc(rt) {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let (rt, name, target) = (rt.clone(), app.name.clone(), Target::for_app(rt, app));
    std::thread::spawn(move || { let _ = tx.send(fetch(&rt, &name, &target).ok()); });
    let until = std::time::Instant::now() + FIRST_FETCH_WAIT;
    while !crate::play::stop_requested() && std::time::Instant::now() < until {
        match rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            r => return r.ok().flatten(),
        }
    }
    None
}

/// Whether the runner's Wine knows `--list-dlc` (wine-pogue's ntdll patch): an older one would start the game instead.
pub fn runner_lists_dlc(rt: &Runtime) -> bool {
    let ntdll = rt.wine_bin().parent().map(|r| r.join(format!("lib/wine/{}-unix/ntdll.so", crate::arch::Arch::HERE.name()))).unwrap_or_default();
    std::fs::read(ntdll).map(|b| b.windows(10).any(|w| w == b"--list-dlc")).unwrap_or(false)
}

/// Ask the catalogue through the runner (`wine Game.exe --list-dlc --json`: Wine prints the list and exits without
/// starting the game) and cache what it says.
pub fn fetch(rt: &Runtime, name: &str, target: &Target) -> Result<Catalogue, String> {
    fetch_store(rt, name, target).or_else(|e| {
        // the Store didn't answer: the add-ons Pogue's list of games keeps for it, if it keeps any, cached like the
        // Store's (marked from_list: the background asks the Store again once a day has passed)
        let cat = crate::knownapps::addons_for(name).ok_or(e)?;
        let _ = save(name, &cat);
        Ok(cat)
    })
}

/// What another computer knew about an app that came from there, if nothing is known here.
pub fn came_along(name: &str, cat: &Catalogue) {
    if !store_cached(name) {
        let _ = save(name, cat);
    }
}

fn save(name: &str, cat: &Catalogue) -> Result<(), String> {
    let file = cache_file(name);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    crate::util::write_atomic(&file, serde_json::to_string_pretty(cat).unwrap_or_default().as_bytes())
        .map_err(|e| format!("{}: {e}", file.display()))
}

fn fetch_store(rt: &Runtime, name: &str, target: &Target) -> Result<Catalogue, String> {
    crate::arcade::files::online()?;
    if !runner_lists_dlc(rt) {
        return Err(t!("this runner can't list add-ons yet: update it to the newest wine-pogue").into());
    }
    // never anything but the game's own program: Wine would open a folder in Explorer, or run something else
    if !target.exe.is_file() {
        return Err(t!("the game's program isn't in its package").into());
    }
    let mut cmd = rt.wine_cmd("wine", &target.prefix);
    if let Some(id) = &target.store_id {
        cmd.env("WINE_APP_STORE_ID", id);
    }
    if let Some(dir) = target.exe.parent() {
        cmd.current_dir(dir);
    }
    let out = cmd.arg(&target.exe).args(["--list-dlc", "--json"])
        .stdin(std::process::Stdio::null()).output().map_err(|e| t!("couldn't run Wine: {e}", e))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let json = text.find('{').map(|i| &text[i..]).unwrap_or("");
    if !out.status.success() || json.is_empty() {
        mark_failed(name);
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty() && !l.contains("MESA") && !l.starts_with("pci id"))
            .unwrap_or(t!("no message"));
        return Err(last.trim().to_string());
    }
    let mut cat: Catalogue = serde_json::from_str(json).map_err(|e| {
        mark_failed(name);
        t!("the Store's add-on list couldn't be read: {e}", e)
    })?;
    cat.fetched = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let _ = std::fs::remove_file(failed_file(name));
    save(name, &cat)?;
    Ok(cat)
}

/// The add-ons a game gets beyond wine-pogue's defaults: free ones not turned off, then manually entered ones.
pub fn extra_entries(cat: Option<&Catalogue>, typed: &str, off: &[String]) -> Vec<String> {
    let mut out: Vec<String> = cat.map(|c| c.free_on(off)).unwrap_or_default();
    for e in typed.split(|c| c == '\n' || c == ';').map(str::trim).filter(|e| !e.is_empty()) {
        if out.iter().any(|o| store_id_of(o).eq_ignore_ascii_case(store_id_of(e))) {
            continue;
        }
        out.push(e.to_string());
    }
    out
}

/// The whole WINE_APP_STORE_PACKAGES a game starts with: wine-pogue's defaults for it, then `extra_entries`.
pub fn merge(defaults: &str, extra: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    for e in defaults.split(';').map(str::trim).filter(|e| !e.is_empty()).map(String::from).chain(extra.iter().cloned()) {
        if !out.iter().any(|o| store_id_of(o).eq_ignore_ascii_case(store_id_of(&e))) {
            out.push(e);
        }
    }
    out.join(";")
}

/// What the UI knows of each package's catalogue: fetched in the background, one fetch at a time per package.
#[derive(Debug, Clone)]
pub enum State {
    /// Being fetched: the list fetched before, if any, is shown meanwhile.
    Fetching(Option<Catalogue>),
    Ready(Catalogue),
    Failed(String),
}

#[derive(Clone, Default)]
pub struct Store(Arc<Mutex<HashMap<String, State>>>, Arc<Mutex<Prefetch>>);

/// The games whose add-ons the background fetches, one after another, and whether it is running.
#[derive(Default)]
struct Prefetch {
    queue: Vec<crate::apps::App>,
    running: bool,
}

impl Store {
    /// The package's catalogue: the cached one, else a fetch started in the background (the UI repaints when it ends).
    pub fn get(&self, rt: &Runtime, name: &str, target: impl FnOnce() -> Target, ctx: &eframe::egui::Context) -> State {
        let mut map = self.0.lock().unwrap();
        if let Some(s) = map.get(name) {
            return s.clone();
        }
        if let Some(c) = cached(name) {
            map.insert(name.to_string(), State::Ready(c.clone()));
            return State::Ready(c);
        }
        drop(map);
        self.refresh(rt, name, target(), ctx);
        State::Fetching(None)
    }

    /// Fetch the add-ons of the UWP games that never had them fetched, in the background, one game at a time (when the
    /// library is read: at start, and after an install). A cached list is never fetched again here: only the refresh
    /// button does that. A fetch that failed waits a day.
    pub fn prefetch(&self, rt: &Runtime, apps: &[crate::apps::App], ctx: &eframe::egui::Context) {
        let todo: Vec<crate::apps::App> = apps.iter()
            .filter(|a| a.is_uwp() && !a.broken() && !store_cached(&a.name) && !failed_recently(&a.name))
            .cloned().collect();
        if todo.is_empty() || !runner_lists_dlc(rt) {
            return;
        }
        {
            let mut p = self.1.lock().unwrap();
            for a in todo {
                if !p.queue.iter().any(|q| q.name == a.name) {
                    p.queue.push(a);
                }
            }
            if p.running {
                return;
            }
            p.running = true;
        }
        let (me, rt, ctx) = (self.clone(), rt.clone(), ctx.clone());
        std::thread::spawn(move || loop {
            let app = {
                let mut p = me.1.lock().unwrap();
                if p.queue.is_empty() {
                    p.running = false;
                    return;
                }
                p.queue.remove(0)
            };
            // fetched meanwhile (the add-ons were opened, or a launch did it)
            if store_cached(&app.name) {
                continue;
            }
            {
                let mut map = me.0.lock().unwrap();
                if matches!(map.get(&app.name), Some(State::Fetching(_) | State::Ready(_) | State::Failed(_))) {
                    continue;
                }
                map.insert(app.name.clone(), State::Fetching(None));
            }
            let state = match fetch(&rt, &app.name, &Target::for_app(&rt, &app)) {
                Ok(c) => State::Ready(c),
                Err(e) => State::Failed(e),
            };
            me.0.lock().unwrap().insert(app.name.clone(), state);
            ctx.request_repaint();
        });
    }

    /// Fetch the package's catalogue again, in the background.
    pub fn refresh(&self, rt: &Runtime, name: &str, target: Target, ctx: &eframe::egui::Context) {
        let shown = {
            let mut map = self.0.lock().unwrap();
            let shown = match map.get(name) {
                Some(State::Fetching(_)) => return,
                Some(State::Ready(c)) => Some(c.clone()),
                _ => cached(name),
            };
            map.insert(name.to_string(), State::Fetching(shown.clone()));
            shown
        };
        let (me, rt, name, ctx) = (self.clone(), rt.clone(), name.to_string(), ctx.clone());
        std::thread::spawn(move || {
            // a failed refresh keeps showing what was fetched before
            let state = match (fetch(&rt, &name, &target), shown) {
                (Ok(c), _) => State::Ready(c),
                (Err(_), Some(c)) => State::Ready(c),
                (Err(e), None) => State::Failed(e),
            };
            me.0.lock().unwrap().insert(name, state);
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addon(id: &str, token: &str, kind: &str, price: Option<f64>) -> Addon {
        Addon { store_id: id.into(), token: token.into(), kind: kind.into(), title: id.into(), price, currency: "USD".into(),
                free: price == Some(0.0), contains: vec![] }
    }

    fn cat() -> Catalogue {
        Catalogue { store_id: "9APP".into(), fetched: 0, from_list: false, addons: vec![
            addon("9FREE", "Free One", "Durable", Some(0.0)),
            addon("9COIN", "Coins", "Consumable", Some(0.0)),
            addon("9PAID", "Paid One", "Durable", Some(5.99)),
            addon("9PASS", "", "Bundle", Some(0.0)),
            addon("9GONE", "Gone", "Durable", None),
        ] }
    }

    #[test]
    fn a_manifests_program_stays_in_its_package() {
        let dir = std::path::Path::new("/nowhere/package");
        assert_eq!(in_package(dir, "Bin\\Game.exe"), Some(dir.join("Bin/Game.exe")));
        for bad in ["..\\Game.exe", "Bin/../../x", "/usr/bin/env", "\\x.exe"] {
            assert_eq!(in_package(dir, bad), None, "{bad}");
        }
    }

    #[test]
    fn reads_uwptool_list_dlc_json() {
        // wine-pogue's uwptool.py list-dlc 9NBLGGH5WMKM --json, as the Store's catalogue gave it
        let c: Catalogue = serde_json::from_str(include_str!("testdata/list-dlc-halo-wars-2.json")).unwrap();
        assert_eq!(c.store_id, "9NBLGGH5WMKM");
        assert_eq!(c.free_on(&[]), vec!["9NBLGGH4TQPB:Pre-Order Leader 1:Durable"]);
        assert!(c.is_paid("9NBLGGH4TQDD:Hollywood:Durable"));
        assert!(c.addons.iter().any(|a| a.kind == "Bundle" && !a.reportable() && !a.contains.is_empty()));
        // not sold any more: no price, so never on
        assert!(c.addons.iter().any(|a| a.price.is_none() && !a.free));
    }

    #[test]
    fn free_ones_are_on_unless_turned_off() {
        assert_eq!(cat().free_on(&[]), vec!["9FREE:Free One:Durable", "9COIN:Coins:Consumable"]);
        assert_eq!(cat().free_on(&["9free".into()]), vec!["9COIN:Coins:Consumable"]);
    }

    #[test]
    fn extra_entries_allows_paid_codes() {
        let c: Catalogue = serde_json::from_str(
            include_str!("testdata/list-dlc-halo-wars-2.json")
        ).unwrap();

        let entries = extra_entries(
            Some(&c),
            "9NBLGGH4TQDD:Hollywood:Durable",
            &[],
        );

        assert!(entries.iter().any(|e|
            e.eq_ignore_ascii_case("9NBLGGH4TQDD:Hollywood:Durable")
        ));
    }

    #[test]
    fn merge_keeps_the_defaults_first_and_drops_repeats() {
        let m = merge("9A:A:Durable;9FREE:Free One:Durable", &["9FREE:Free One:Durable".into(), "9B:B:Consumable".into()]);
        assert_eq!(m, "9A:A:Durable;9FREE:Free One:Durable;9B:B:Consumable");
    }

    #[test]
    fn extra_entries_works_without_catalogue() {
        let entries = extra_entries(
            None,
            "9PAID:Paid One:Durable\n9OTHER:Other:Consumable",
            &[],
        );

        assert_eq!(entries, vec![
            "9PAID:Paid One:Durable",
            "9OTHER:Other:Consumable",
        ]);
    }
}
