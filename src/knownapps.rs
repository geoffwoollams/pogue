//! Known games: knownapps.json, kept in the pogue-data repository on GitHub, lists games with what Pogue
//! should know about them: their name (GAUNTLET.EXE is "Gauntlet II"), their options (a DOS game's PC speed, its
//! controller layout, a Store app's phone mode ...), notes shown in the sidebar, and their pictures (an icon for DOS
//! games, which have none). Windows, Windows 3.x and DOS games are found in it by their program's SHA-256, Store
//! (UWP) apps by their package name, and consoles' games by what Pogue calls them ("psp:ulus10160"). It's fetched each time the library opens (kept in ~/.cache/pogue/knownapps.json
//! for when it can't be), and every game is matched against it, as is each one added: names, defaults and art reach
//! players without a Pogue release.
//!
//! A known game's values only fill in what the player hasn't chosen: each game remembers what was put in for it
//! (`WinGame::known`, and for a Store app a file in ~/.local/share/pogue/known), and a value is changed again (by a
//! newer list) only while it is still the one put in. The name a player gives a game (Rename) is kept apart and always
//! wins; an icon they chose is never replaced.
//!
//! The file:
//! ```json
//! { "format": 1,
//!   "apps": [ { "id": "gauntlet-2", "title": "Gauntlet II", "sha256": ["<the program's SHA-256>", ...],
//!               "icon": { "file": "art/gauntlet-ii.png", "sha256": "...", "background": "#000000", "align": "bottom" },
//!               "notes": [ { "text": "Press F1 for the controls.", "level": "info" } ],
//!               "options": { "dos": { "cycles": "auto 4000 limit 80000" }, "controls": { "a": "space" } } },
//!             { "id": "minecraft", "package": ["Microsoft.MinecraftUWP"], "options": { "windowed": true } } ] }
//! ```
//! Values from the list that would make Linux or another program load code from somewhere (LD_PRELOAD, PATH ...) are
//! never used: see `UNSAFE_ENV`.
use crate::apps::{App, AppOptions};
use crate::netlimit::Net;
use crate::runtime::Runtime;
use crate::wingames::{self, WinGame};
use crate::{github, paths, util};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const URL: &str = "https://raw.githubusercontent.com/geoffwoollams/pogue-data/main/knownapps.json";

/// The format this Pogue reads; a file of a newer one is not used.
const FORMAT: u32 = 1;

/// Options set field by field.
const NESTED: &[&str] = &["dos", "controls"];

/// The options a known Windows game may set (knownapps_schema::FIELDS): a game's own fields (the rest are this PC's:
/// its prefix, its program's path ...).
fn win_options() -> Vec<&'static str> {
    crate::knownapps_schema::option_keys(false)
}

/// The options a known Store app may set (AppOptions).
fn uwp_options() -> Vec<&'static str> {
    crate::knownapps_schema::option_keys(true)
}

/// Programs hashed while a dialog waits for a name, up to this size (bigger ones are matched once added).
const QUICK_HASH_MAX: u64 = 64 << 20;

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct Db {
    pub format: u32,
    pub apps: Vec<Entry>,
}

#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub title: Option<String>,
    /// A Windows, Windows 3.x or DOS game: its program's SHA-256, one per release of it.
    pub sha256: Vec<String>,
    /// A Store app: its package name (Microsoft.MinecraftUWP) or family name (with the publisher's hash).
    pub package: Vec<String>,
    /// A console's game, classic adventure, Flash or Linux game: Pogue's name for each release of it ("psp:ulus10160").
    pub game: Vec<String>,
    /// The oldest Pogue that can use the entry ("0.7.0").
    pub min_pogue: Option<String>,
    pub icon: Option<Art>,
    pub cover: Option<Art>,
    pub wide: Option<Art>,
    /// Shown in the game's sidebar.
    pub notes: Vec<Note>,
    pub options: Map<String, Value>,
    /// A Store app's Store ID (9WZDNCRFHVNP), and its free add-ons as the Microsoft Store's catalogue listed them: used when
    /// the Store can't be asked (offline, an old package it no longer knows, or its servers gone).
    pub store_id: Option<String>,
    pub addons: Vec<crate::dlc::Addon>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Art {
    /// A PNG file, relative to knownapps.json.
    pub file: String,
    pub sha256: String,
    /// What fills the rest of a picture that isn't the shape it's shown in (an icon is square, a cover 2:3):
    /// "#rrggbb" or "#rrggbbaa"; none for transparent.
    #[serde(default)]
    pub background: Option<String>,
    /// Where the picture sits in that shape: center (the default), top, bottom, left, right, or two of them
    /// ("bottom left").
    #[serde(default)]
    pub align: Option<String>,
}

impl Art {
    /// What the picture put in was made from: a change to any of it makes it again.
    fn key(&self) -> String {
        format!("{}|{}|{}", self.sha256.trim().to_lowercase(), self.background.as_deref().unwrap_or("").trim().to_lowercase(),
                self.align.as_deref().unwrap_or("").trim().to_lowercase())
    }
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum Note {
    Text(String),
    Full {
        text: String,
        /// info (the default) or warning.
        #[serde(default)]
        level: Option<String>,
    },
}

impl Note {
    pub fn text(&self) -> &str {
        match self {
            Note::Text(t) | Note::Full { text: t, .. } => t,
        }
    }
    pub fn warning(&self) -> bool {
        matches!(self, Note::Full { level: Some(l), .. } if l.eq_ignore_ascii_case("warning"))
    }
}

/// A program's SHA-256, kept with its size and modification time so it is only counted again when the file changes.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ExeHash {
    pub sha256: String,
    pub size: u64,
    pub mtime: i64,
}

/// What a known game put into a game: the entry, and each value as it was put in ("dos.cycles", "title" ...).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Known {
    pub id: String,
    pub applied: BTreeMap<String, Value>,
    /// What each picture put in was made from (icon, cover, wide: Art::key).
    pub art: BTreeMap<String, String>,
}

/// Where a game's icon came from, when it isn't its program's.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum IconFrom {
    /// knownapps.json's.
    Known,
    /// The player chose it: never replaced.
    User,
}

/// Where the list is, once it is here.
pub fn file() -> PathBuf {
    cache_file()
}
fn cache_file() -> PathBuf {
    paths::gui_cache().join("knownapps.json")
}

fn art_dir() -> PathBuf {
    paths::gui_cache().join("known-art")
}

/// Where what was put into each Store app is remembered.
fn uwp_dir() -> PathBuf {
    paths::gui_data().join("known")
}

/// Where the list comes from: POGUE_KNOWNAPPS_URL (an https:// address, or a file to try changes with) or GitHub.
fn source() -> String {
    std::env::var("POGUE_KNOWNAPPS_URL").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| URL.to_string())
}

fn is_url(s: &str) -> bool {
    s.starts_with("https://") || s.starts_with("http://")
}

/// Fetch knownapps.json again, keeping it in the cache when it reads as one. Whether it changed.
pub fn fetch() -> Result<bool, String> {
    let src = source();
    // (the signed list has it whole)
    if src == URL && crate::net::signed::rules() {
        return match crate::net::signed::list(URL)? {
            Some(text) => take(text.as_bytes()),
            None => Ok(false),
        };
    }
    let data = if is_url(&src) {
        crate::arcade::files::online()?;
        // a fresh copy (raw.githubusercontent.com caches for minutes; the query changes every hour)
        let url = format!("{src}?h={}", util::now() / 3600);
        let mut req = github::agent(&url).get(&url).timeout(std::time::Duration::from_secs(15));
        // GitHub's ETag for a file is its SHA-256: unchanged since the copy here, it answers 304 and sends nothing
        if let Ok(sha) = github::sha256_file(&cache_file()) {
            req = req.set("If-None-Match", &format!("\"{sha}\""));
        }
        let resp = req.call().map_err(|e| e.to_string())?;
        if resp.status() == 304 {
            return Ok(false);
        }
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(resp.into_reader(), 8 << 20), &mut buf).map_err(|e| e.to_string())?;
        buf
    } else {
        std::fs::read(&src).map_err(|e| format!("{src}: {e}"))? // not translated: a path and the error
    };
    take(&data)
}

/// The SHA-256 of the list that is here.
pub fn sha256() -> Option<String> {
    github::sha256_file(&cache_file()).ok()
}

/// Keep a new list, when it reads as one. Whether it is another one than was here.
pub fn take(data: &[u8]) -> Result<bool, String> {
    let db: Db = serde_json::from_slice(data).map_err(|e| t!("knownapps.json doesn't read: {e}", e))?;
    if db.format > FORMAT {
        return Err(t!("knownapps.json is format {format}, newer than this Pogue reads", format = db.format));
    }
    util::write_if_changed(&cache_file(), data).map_err(|e| e.to_string())
}

/// The list as last fetched (empty without one). Kept: it is read again when the file is another one.
pub fn load() -> Arc<Db> {
    use std::os::unix::fs::MetadataExt;
    type Stamp = (PathBuf, u64, u64, i64, i64);
    static LAST: std::sync::Mutex<Option<(Stamp, Arc<Db>)>> = std::sync::Mutex::new(None);
    let file = cache_file();
    let Some(stamp) = std::fs::metadata(&file).ok().map(|m| (file, m.ino(), m.len(), m.ctime(), m.ctime_nsec())) else { return Default::default() };
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, db)) = last.as_ref().filter(|l| l.0 == stamp) {
        return db.clone();
    }
    let db = Arc::new(read_list());
    *last = Some((stamp, db.clone()));
    db
}

fn read_list() -> Db {
    let Ok(data) = std::fs::read(cache_file()) else { return Db::default() };
    let Ok(mut db) = serde_json::from_slice::<Db>(&data) else { return Db::default() };
    if db.format > FORMAT {
        return Db::default();
    }
    db.apps.retain(|e| !e.id.is_empty() && e.min_pogue.as_deref().is_none_or(version_ok));
    for e in &mut db.apps {
        e.sha256.iter_mut().for_each(|h| *h = h.trim().to_lowercase());
    }
    db
}

/// Whether this Pogue is `min` or newer.
fn version_ok(min: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.trim().trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    parse(crate::selfinstall::version()) >= parse(min)
}

impl Db {
    /// A Windows game's entry, by its program's SHA-256.
    pub fn find(&self, sha256: &str) -> Option<&Entry> {
        self.apps.iter().find(|e| e.sha256.iter().any(|h| h == sha256))
    }
    /// A Store app's entry, by its package name or family name.
    pub fn find_package(&self, name: &str, family: Option<&str>) -> Option<&Entry> {
        self.apps.iter().find(|e| e.package.iter().any(|p| p.trim().eq_ignore_ascii_case(name)
            || family.is_some_and(|f| p.trim().eq_ignore_ascii_case(f))))
    }
    /// A console's game, by Pogue's name for it.
    pub fn find_game(&self, key: &str) -> Option<&Entry> {
        self.apps.iter().find(|e| e.game.iter().any(|g| g.trim().eq_ignore_ascii_case(key)))
    }
    pub fn by_id(&self, id: &str) -> Option<&Entry> {
        self.apps.iter().find(|e| e.id == id)
    }
}

fn file_stamp(p: &Path) -> Option<(u64, i64)> {
    let meta = std::fs::metadata(p).ok()?;
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
    Some((meta.len(), mtime))
}

/// The program's SHA-256, counted again only when its size or time changed. Whether it was (the game should be saved).
pub fn hash_exe(g: &mut WinGame) -> bool {
    // a whole Windows' disk image (gigabytes) is no program to look for
    if g.os.is_some() {
        return false;
    }
    let Some((size, mtime)) = file_stamp(&g.exe) else { return false };
    if g.exe_hash.as_ref().is_some_and(|h| h.size == size && h.mtime == mtime && !h.sha256.is_empty()) {
        return false;
    }
    match github::sha256_file(&g.exe) {
        Ok(sha256) => {
            g.exe_hash = Some(ExeHash { sha256, size, mtime });
            true
        }
        Err(_) => false,
    }
}

/// A program's name in the list, for a dialog offering it (the Add dialog's Name): only a program small enough to
/// hash at once; each one hashed once while Pogue runs.
pub fn title_for(db: &Db, exe: &Path) -> Option<String> {
    known_entry(db, exe)?.title.clone().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// The list's entry for a program, if it knows it: only a program small enough to hash at once; each one hashed once
/// while Pogue runs.
pub fn known_entry<'a>(db: &'a Db, exe: &Path) -> Option<&'a Entry> {
    static HASHES: std::sync::Mutex<BTreeMap<PathBuf, (u64, i64, String)>> = std::sync::Mutex::new(BTreeMap::new());
    if db.apps.is_empty() {
        return None;
    }
    let (size, mtime) = file_stamp(exe)?;
    if size > QUICK_HASH_MAX {
        return None;
    }
    let mut hashes = HASHES.lock().ok()?;
    let sha = match hashes.get(exe) {
        Some((s, m, h)) if *s == size && *m == mtime => h.clone(),
        _ => {
            let h = github::sha256_file(exe).ok()?;
            hashes.insert(exe.to_path_buf(), (size, mtime, h.clone()));
            h
        }
    };
    db.find(&sha)
}

// ------------------------------------------------------------------------------------------------------ safety

pub use crate::knownapps_schema::env_name_safe;

/// The list's variables (NAME=value lines) without the unsafe ones.
fn safe_env(text: &str) -> String {
    text.lines().filter(|l| l.split_once('=').is_some_and(|(k, _)| env_name_safe(k))).collect::<Vec<_>>().join("\n")
}

/// The list's options, made safe: unsafe variables dropped, and a Store app's program only a path inside its package.
fn safe_options(mut want: BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    if let Some(Value::String(env)) = want.get("env") {
        let s = safe_env(env);
        want.insert("env".into(), Value::String(s));
    }
    if let Some(Value::String(exe)) = want.get("exe") {
        let e = exe.replace('/', "\\");
        if e.starts_with('\\') || e.contains(':') || e.split('\\').any(|p| p == "..") {
            want.remove("exe");
        }
    }
    want
}

// --------------------------------------------------------------------------------------------- putting values in

/// Options as "key" or "dos.key" -> value, for the keys an entry may set (and `title`).
fn flatten(v: &Value, allowed: &[&str]) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let Some(obj) = v.as_object() else { return out };
    for (k, v) in obj {
        if k == "title" || allowed.contains(&k.as_str()) {
            match (NESTED.contains(&k.as_str()), v.as_object()) {
                (true, Some(inner)) => {
                    for (ik, iv) in inner {
                        out.insert(format!("{k}.{ik}"), iv.clone());
                    }
                }
                (true, None) => {}
                (false, _) => {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
    }
    out
}

/// Set a flattened key in a game's JSON; null takes a controller mapping out.
fn set(obj: &mut Map<String, Value>, key: &str, v: Value) {
    match key.split_once('.') {
        Some((outer, inner)) => {
            let m = obj.entry(outer.to_string()).or_insert_with(|| Value::Object(Map::new()));
            if !m.is_object() {
                *m = Value::Object(Map::new());
            }
            let m = m.as_object_mut().unwrap();
            if v.is_null() && outer == "controls" {
                m.remove(inner);
            } else {
                m.insert(inner.to_string(), v);
            }
        }
        None => {
            obj.insert(key.to_string(), v);
        }
    }
}

/// What to change: for each key the entry sets (`want`) or set before (`prev`), whether it is still untouched (the
/// value put in, Pogue's own default, the entry's own value, or for the name, one Pogue made up) and so changes to the
/// entry's value (or back to the default when the entry no longer sets it). The changes, and the keys now the list's.
fn merge(cur: &BTreeMap<String, Value>, defaults: &BTreeMap<String, Value>, want: &BTreeMap<String, Value>,
         prev: &Known, title_auto: bool) -> (Vec<(String, Value)>, Vec<String>) {
    let keys: std::collections::BTreeSet<&String> = want.keys().chain(prev.applied.keys()).collect();
    let (mut changes, mut ours) = (Vec::new(), Vec::new());
    for key in keys {
        let now = cur.get(key).cloned().unwrap_or(Value::Null);
        let default = defaults.get(key).cloned().unwrap_or(Value::Null);
        let untouched = match prev.applied.get(key) {
            Some(p) => *p == now,
            None => want.get(key) == Some(&now) || if key == "title" { title_auto } else { now == default },
        };
        if !untouched {
            continue;
        }
        match want.get(key) {
            Some(v) => {
                changes.push((key.clone(), v.clone()));
                ours.push(key.clone());
            }
            // a value no longer listed goes back to the default (a name stays)
            None if key != "title" => changes.push((key.clone(), default)),
            None => {}
        }
    }
    (changes, ours)
}

/// An entry's values as flattened options, its name among them.
fn wanted(entry: Option<&Entry>, allowed: &[&str]) -> BTreeMap<String, Value> {
    let mut want = entry.map(|e| flatten(&Value::Object(e.options.clone()), allowed)).unwrap_or_default();
    // (wine-pogue asked for by the name it had before there were others: chosen, not the default)
    if want.get("runner").is_some_and(|r| r == "WinePogue") && allowed.contains(&"runner_family") {
        want.entry("runner_family".into()).or_insert_with(|| Value::String(wingames::OURS.into()));
    }
    want.remove("title");
    if let Some(t) = entry.and_then(|e| e.title.as_ref()).filter(|t| !t.trim().is_empty()) {
        want.insert("title".into(), Value::String(t.trim().to_string()));
    }
    safe_options(want)
}

/// Whether a game's name is still the one Pogue made up from its program (so a known name may replace it).
fn title_is_auto(g: &WinGame) -> bool {
    let norm = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let t = norm(&g.title);
    t.is_empty() || [wingames::title_from_exe(&g.exe), g.exe.file_stem().unwrap_or_default().to_string_lossy().to_string(),
        g.exe.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default()]
        .iter().any(|a| norm(a) == t)
}

/// Put an entry's values into a game (None: the game matches no entry, so what an entry put in before goes back to
/// the defaults), leaving what the player changed. Whether anything changed.
pub fn apply(g: &mut WinGame, entry: Option<&Entry>) -> bool {
    if entry.is_none() && g.known.is_none() {
        return false;
    }
    let before = g.clone();
    let prev = g.known.take().unwrap_or_default();
    let Ok(Value::Object(mut obj)) = serde_json::to_value(&*g) else { return false };
    let cur = flatten(&Value::Object(obj.clone()), &win_options());
    let defaults = flatten(&serde_json::to_value(WinGame::default()).unwrap_or_default(), &win_options());
    let want = wanted(entry, &win_options());
    let (changes, ours) = merge(&cur, &defaults, &want, &prev, title_is_auto(g));
    for (k, v) in changes {
        set(&mut obj, &k, v);
    }
    // read back as a game, so the values are kept as a game keeps them (2 as 2.0 ...); an entry with a value of the
    // wrong kind changes nothing
    let Ok(mut new) = serde_json::from_value::<WinGame>(Value::Object(obj)) else {
        *g = before;
        return false;
    };
    let now = flatten(&serde_json::to_value(&new).unwrap_or_default(), &win_options());
    if let Some(e) = entry {
        let applied = ours.into_iter().filter_map(|k| now.get(&k).cloned().map(|v| (k, v))).collect();
        new.known = Some(Known { id: e.id.clone(), applied, art: prev.art.clone() });
    }
    // the identity and this PC's own fields are never an entry's
    new.id = before.id.clone();
    new.exe = before.exe.clone();
    new.prefix = before.prefix.clone();
    *g = new;
    *g != before
}

// ---------------------------------------------------------------------------------------------------- pictures

/// The URL (or file) of a picture beside knownapps.json.
fn art_source(file: &str) -> String {
    let src = source();
    match src.rfind('/') {
        Some(i) => format!("{}/{}", &src[..i], file.trim_start_matches('/')),
        None => file.to_string(),
    }
}

/// Where a picture is kept once it is here.
pub fn picture_at(sha: &str) -> PathBuf {
    art_dir().join(format!("{sha}.png"))
}

/// Whether a file that begins like this is one.
pub fn is_picture(head: &[u8]) -> bool {
    head.starts_with(b"\x89PNG") || head.starts_with(b"\xFF\xD8\xFF")
}

/// The checksums of every picture in the list.
pub fn pictures() -> std::collections::HashSet<String> {
    load().apps.iter().flat_map(pictures_of).collect()
}

/// The checksums of one entry's pictures.
pub fn pictures_of(e: &Entry) -> Vec<String> {
    [&e.icon, &e.cover, &e.wide].into_iter().flatten().map(|a| a.sha256.trim().to_lowercase()).filter(|s| github::parse_sha256(s).as_ref() == Some(s)).collect()
}

/// A known game's picture as published, downloaded once into the cache and checked against its SHA-256.
fn art_file(art: &Art) -> Option<PathBuf> {
    let sha = art.sha256.trim().to_lowercase();
    if sha.len() != 64 || !sha.chars().all(|c| c.is_ascii_hexdigit()) || art.file.contains("..") {
        return None;
    }
    let dest = picture_at(&sha);
    if dest.is_file() {
        return Some(dest);
    }
    let src = art_source(&art.file);
    // its own name: two games downloading the same picture at once don't write one file
    static PART: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = PART.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = art_dir().join(format!("{sha}.{}-{n}.part", std::process::id()));
    std::fs::create_dir_all(art_dir()).ok()?;
    if is_url(&src) {
        // the picture's hash in the address: a picture replaced under the same name is fetched new, not as
        // raw.githubusercontent.com cached the old one for a few minutes
        github::download(&format!("{src}?{}", &sha[..12]), &tmp, |_, _| {}).ok()
            .or_else(|| crate::net::source::together::picture(&sha, &tmp).then_some(()))?;
    } else {
        std::fs::copy(&src, &tmp).ok()?;
    }
    // PNG, or JPEG (covers and banners, which are smaller as JPEG)
    let head = std::fs::read(&tmp).ok()?;
    if github::sha256_file(&tmp).ok()? != sha || !is_picture(&head) {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    std::fs::rename(&tmp, &dest).ok()?;
    Some(dest)
}

/// A known picture made ready (downloaded, shaped) and written to `dest`.
fn put_art(what: &str, art: &Art, dest: &Path) -> bool {
    let Some(file) = art_file(art) else { return false };
    let Some(png) = std::fs::read(&file).ok().and_then(|d| crate::known_art::compose(&d, crate::knownapps_schema::art_aspect(what), art.background.as_deref(), art.align.as_deref())) else {
        return false;
    };
    util::write_if_changed(dest, &png).is_ok()
}

/// Put a known game's pictures beside the game: its icon (unless the player chose one), its cover and banner.
/// Whether any changed.
fn apply_art(g: &mut WinGame, entry: Option<&Entry>) -> bool {
    let mut changed = false;
    let pics: [(&str, Option<&Art>, PathBuf); 3] = [
        ("icon", entry.and_then(|e| e.icon.as_ref()), g.icon()),
        ("cover", entry.and_then(|e| e.cover.as_ref()), g.cover()),
        ("wide", entry.and_then(|e| e.wide.as_ref()), g.wide()),
    ];
    for (what, art, dest) in pics {
        if what == "icon" && g.icon_from == Some(IconFrom::User) {
            continue;
        }
        let had = g.known.as_ref().and_then(|k| k.art.get(what).cloned());
        // put in before, but gone since, or the icon written over with the DOS games' one (older Pogues did, when
        // a scan of the games read one just before its icon was put in): put in again
        let lost = !dest.is_file() || (what == "icon" && std::fs::read(&dest).is_ok_and(|d| d == crate::icon::dos_png()));
        match art {
            Some(art) if had.as_deref() != Some(&art.key()) || lost => {
                if put_art(what, art, &dest) {
                    if let Some(k) = g.known.as_mut() {
                        k.art.insert(what.into(), art.key());
                    }
                    if what == "icon" {
                        g.icon_from = Some(IconFrom::Known);
                    }
                    changed = true;
                }
            }
            Some(_) => {}
            None if had.is_some() => {
                // no longer listed: the cover and banner go, the icon is the program's again
                if let Some(k) = g.known.as_mut() {
                    k.art.remove(what);
                }
                if what == "icon" {
                    g.icon_from = None;
                    wingames::program_icon(g);
                } else {
                    let _ = std::fs::remove_file(&dest);
                }
                changed = true;
            }
            None => {}
        }
    }
    changed
}

/// Match a game against the list and put its entry's values and pictures in. Whether the game changed (it isn't
/// saved here).
pub fn update_game(db: &Db, g: &mut WinGame) -> bool {
    // a whole Windows: its version's own pictures, built into Pogue
    if g.os.is_some() {
        return crate::guestos::put_art(g);
    }
    let mut changed = hash_exe(g);
    let entry = g.exe_hash.as_ref().and_then(|h| db.find(&h.sha256));
    let had_art = g.known.as_ref().is_some_and(|k| !k.art.is_empty());
    changed |= apply(g, entry);
    if entry.is_some() {
        return changed | apply_art(g, entry);
    }
    // it matches nothing (any more): what was put in for it goes, its pictures too
    if had_art || g.icon_from == Some(IconFrom::Known) {
        if g.icon_from == Some(IconFrom::Known) {
            g.icon_from = None;
            wingames::program_icon(g);
        }
        let _ = std::fs::remove_file(g.cover());
        let _ = std::fs::remove_file(g.wide());
        changed = true;
    }
    changed
}

// --------------------------------------------------------------------------------------------------- Store apps

/// A Store app's options, flattened as the list writes them.
fn uwp_flat(o: &AppOptions) -> BTreeMap<String, Value> {
    let mut m = BTreeMap::new();
    for (k, v) in [("windowed", o.windowed), ("mangohud", o.mangohud), ("gamemode", o.gamemode), ("dxvk_hud", o.dxvk_hud),
                   ("offline", o.offline), ("block_net", o.block_net()), ("block_ads", o.block_ads)] {
        m.insert(k.to_string(), Value::Bool(v));
    }
    m.insert("phone".into(), o.phone.map(Value::Bool).unwrap_or(Value::Null));
    m.insert("exe".into(), o.exe.clone().map(Value::String).unwrap_or(Value::Null));
    m.insert("pointer".into(), Value::String(o.pointer.key().into()));
    m.insert("env".into(), Value::String(o.extra.clone()));
    m
}

/// Set flattened values in a Store app's options; None when one is of the wrong kind.
fn uwp_set(o: &mut AppOptions, changes: &[(String, Value)]) -> Option<()> {
    for (k, v) in changes {
        let b = || v.as_bool();
        match k.as_str() {
            "windowed" => o.windowed = b()?,
            "mangohud" => o.mangohud = b()?,
            "gamemode" => o.gamemode = b()?,
            "dxvk_hud" => o.dxvk_hud = b()?,
            "offline" => o.offline = b()?,
            "block_net" => o.set_block_net(b()?),
            "block_ads" => o.block_ads = b()?,
            "phone" => o.phone = if v.is_null() { None } else { Some(b()?) },
            "exe" => o.exe = if v.is_null() { None } else { Some(v.as_str()?.to_string()) },
            "pointer" => o.pointer = crate::apps::Pointer::from_key(v.as_str()?)?,
            "env" => o.extra = v.as_str()?.to_string(),
            _ => {}
        }
    }
    Some(())
}

fn uwp_record(name: &str) -> PathBuf {
    uwp_dir().join(format!("{}.json", util::slug(name)))
}

/// Where what the list put in for a Store app is recorded (a .pogue bundle carries it).
pub fn record_file(name: &str) -> Option<PathBuf> {
    Some(uwp_record(name))
}

fn load_record(name: &str) -> Option<Known> {
    serde_json::from_slice(&std::fs::read(uwp_record(name)).ok()?).ok()
}

/// Put an entry's options into a Store app's settings file, leaving what the player changed. Whether any changed.
fn apply_uwp(rt: &Runtime, app: &App, entry: Option<&Entry>) -> bool {
    let prev = load_record(&app.name);
    if entry.is_none() && prev.is_none() {
        return false;
    }
    let prev = prev.unwrap_or_default();
    let mut o = crate::export::app_options(rt, app);
    let cur = uwp_flat(&o);
    let defaults = uwp_flat(&AppOptions { offline: o.offline_default,
                                          offline_default: o.offline_default, block_net_default: o.block_net_default, ..Default::default() });
    let mut want = wanted(entry, &uwp_options());
    // a Store app's name is the list's whenever it has one (decorate): never written into the app
    want.remove("title");
    let (changes, ours) = merge(&cur, &defaults, &want, &prev, false);
    let before = o.clone();
    if uwp_set(&mut o, &changes).is_none() {
        return false;
    }
    let now = uwp_flat(&o);
    let mut changed = false;
    if o != before {
        changed = o.save(&app.settings_file).is_ok();
    }
    match entry {
        Some(e) => {
            let applied = ours.into_iter().filter_map(|k| now.get(&k).cloned().map(|v| (k, v))).collect();
            let rec = Known { id: e.id.clone(), applied, art: BTreeMap::new() };
            if let Ok(data) = serde_json::to_vec_pretty(&rec) {
                let _ = util::write_if_changed(&uwp_record(&app.name), &data);
            }
        }
        None => {
            let _ = std::fs::remove_file(uwp_record(&app.name));
        }
    }
    changed
}

/// Where a Store app's known picture is kept, made from its key.
fn uwp_art_path(what: &str, art: &Art) -> PathBuf {
    let h: String = Sha256::digest(art.key().as_bytes()).iter().take(10).map(|b| format!("{b:02x}")).collect();
    art_dir().join(format!("{what}-{h}.png"))
}

/// The list's name, pictures and entry for the Store apps it knows (the library shows those), from the list as last
/// fetched: pictures only once they're downloaded (refresh does that).
pub fn decorate(db: &Db, apps: &mut [App]) {
    // (the first entry with a name is the one, as in find_game and find_package)
    let index = |names: fn(&Entry) -> &Vec<String>| {
        let mut at: HashMap<String, usize> = HashMap::new();
        for (i, e) in db.apps.iter().enumerate() {
            names(e).iter().for_each(|n| { at.entry(n.trim().to_ascii_lowercase()).or_insert(i); });
        }
        at
    };
    let (games, packages) = (index(|e| &e.game), index(|e| &e.package));
    let at = |list: &HashMap<String, usize>, name: &str| list.get(&name.to_ascii_lowercase()).copied();
    for a in apps.iter_mut() {
        let console = a.other.as_ref().is_some_and(|g| crate::consoles::Console::of(g.source).is_some());
        let found = if console { at(&games, &a.name) } else { [Some(a.name.as_str()), a.family.as_deref()].into_iter().flatten().filter_map(|n| at(&packages, n)).min() };
        let Some(e) = found.map(|i| &db.apps[i]) else { continue };
        a.known = Some(e.id.clone());
        if let Some(t) = e.title.as_ref().filter(|t| !t.trim().is_empty()) {
            a.display_name = Some(t.trim().to_string());
        }
        for (what, art) in [("icon", &e.icon), ("cover", &e.cover), ("wide", &e.wide)] {
            let Some(art) = art else { continue };
            let p = uwp_art_path(what, art);
            if p.is_file() {
                match what {
                    "icon" => a.icon = Some(p),
                    "cover" => a.cover = Some(p),
                    _ => a.wide_image = Some(p),
                }
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------------ refresh

/// What `refresh` reports when Store apps changed.
pub const UWP_CHANGED: &str = "\u{0}uwp";

/// Fetch the list, then match every game set up here against it: the Windows games, and the Store apps (when
/// wine-pogue is installed). Each game that changes is reported as it does (its id, or `UWP_CHANGED` for the Store
/// apps), so the library shows it at once. Whether anything changed, the list itself included.
pub fn refresh(rt: &Runtime, report: impl Fn(Vec<String>) + Sync) -> bool {
    // a changed list may change what the library shows (a Store app's name) without changing a game
    // (in arcade mode the owner's desk sends it, but for the first one before there is a desk)
    let fetched = if crate::arcade::is_on() && (cache_file().is_file() || crate::arcade::updates::from_desk()) { Ok(false) } else { fetch() };
    // a new list: what the library shows from it (Store apps' names) is read again
    if let Ok(true) = fetched {
        report(Vec::new());
    }
    let db = load();
    // six games at a time, each shown as soon as its pictures are in: one after another, a library's pictures took
    // minutes, showed only at the end, and closing Pogue meanwhile left the rest without
    let todo = std::sync::Mutex::new(wingames::load_all());
    let changed = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| loop {
                let Some(mut g) = todo.lock().unwrap().pop() else { break };
                // (what doesn't answer can't be looked at)
                if g.os.is_none() && !crate::folders::is_there(&format!("win:{}", g.id), &g.exe) {
                    continue;
                }
                let before = serde_json::to_value(&g).ok();
                let (mut title, mut icon) = (g.title.clone(), g.icon_from);
                if !update_game(&db, &mut g) {
                    continue;
                }
                // (its pictures may have taken minutes: what the player changed meanwhile stays, and a game removed is gone)
                let Some(mut now) = wingames::load(&g.id) else { continue };
                if serde_json::to_value(&now).ok() != before {
                    (title, icon) = (now.title.clone(), now.icon_from);
                    update_game(&db, &mut now);
                    g = now;
                }
                let _ = g.save();
                changed.store(true, std::sync::atomic::Ordering::Relaxed);
                // its menu entry, when it has one, gets the new name and icon
                let id = format!("win:{}", g.id);
                if (g.title != title || g.icon_from != icon) && crate::others::launcher_file(&id).is_file() {
                    let icon = g.icon();
                    let _ = crate::others::write_launcher(&id, &g.title, icon.is_file().then_some(icon.as_path()));
                }
                report(vec![g.id.clone()]);
            });
        }
    });
    let mut any = changed.into_inner() || *fetched.as_ref().unwrap_or(&false);
    let mut new = false;
    for c in crate::consoles::Console::ALL {
        for id in c.games().keys() {
            new |= fetch_art(db.find_game(&format!("{}:{id}", c.source().key())));
        }
    }
    if new {
        report(Vec::new());
        any = true;
    }
    if rt.installed() {
        if let Ok(apps) = crate::apps::load(rt) {
            let mut uwp = false;
            for a in apps.iter().filter(|a| a.error.is_none()) {
                uwp |= match_uwp(rt, &db, a);
            }
            if uwp {
                report(vec![UWP_CHANGED.into()]);
            }
            any |= uwp;
        }
    }
    // pictures the list no longer has (one changed or taken out): only with this start's list, never from a list
    // that couldn't be fetched
    if fetched.is_ok() && !db.apps.is_empty() {
        let names: Vec<String> = std::fs::read_dir(art_dir()).into_iter().flatten().flatten()
            .map(|e| e.file_name().to_string_lossy().to_string()).collect();
        for n in stale_art(&db, &names) {
            let _ = std::fs::remove_file(art_dir().join(n));
        }
    }
    any
}

/// What the list sets for a console's game: how its options are until the player changes one. Only what the player could
/// choose too. `net` is as the list says it, and patches by name only: `Options::to_start_with` keeps the level within
/// Settings', and puts the patches in as the runner has them.
pub fn console_options(db: &Db, c: crate::consoles::Console, id: &str) -> crate::consoles::Options {
    let mut o = crate::consoles::Options::default();
    let Some(e) = db.find_game(&format!("{}:{id}", c.source().key())) else { return o };
    o.windowed = e.options.get("windowed").and_then(Value::as_bool).unwrap_or(o.windowed);
    if let Some(r) = e.options.get("resolution").and_then(Value::as_f64).filter(|r| c.runner().resolutions().iter().any(|x| x.0 as f64 == *r)) {
        o.resolution = r as u8;
    }
    for (name, value) in e.options.get("set").and_then(Value::as_str).unwrap_or_default().lines().filter_map(|l| l.trim().split_once('=')) {
        if let Some(x) = c.runner().choices().iter().find(|x| x.set == name && x.values.iter().any(|v| v.0 == value)) {
            // (a size is the game's own even when it is Automatic: it goes before the console's setting)
            if x.set == "resolution" {
                o.set.insert(x.set.into(), value.into());
            } else {
                x.choose(&mut o, value);
            }
        }
    }
    for &key in console_offers(c).map_or(&[][..], |x| x.switches) {
        if let (Some(field), Some(on)) = (switch(&mut o, key), e.options.get(key).and_then(Value::as_bool)) {
            *field = on;
        }
    }
    o.net = e.options.get("net").and_then(Value::as_str).filter(|n| crate::knownapps_schema::LISTED_NET.iter().any(|x| x.0 == *n)).and_then(Net::from_key);
    for (name, values) in listed_patches(db, c, id) {
        match values {
            Some(v) => {
                if !v.is_empty() {
                    o.patch_values.insert(name.clone(), v);
                }
                o.patches.insert(name);
            }
            None => drop(o.no_patches.insert(name)),
        }
    }
    o
}

fn console_offers(c: crate::consoles::Console) -> Option<&'static crate::knownapps_schema::Offers> {
    crate::knownapps_schema::offers(c.source().key())
}

/// The option one of `knownapps_schema::SWITCHES` names.
fn switch<'a>(o: &'a mut crate::consoles::Options, key: &str) -> Option<&'a mut bool> {
    Some(match key {
        "frame_rate" => &mut o.frame_rate,
        "vibration" => &mut o.vibration,
        "sharp" => &mut o.sharp,
        "full_games" => &mut o.full_games,
        "widescreen" => &mut o.widescreen,
        "fast_loading" => &mut o.fast_loading,
        "no_advice" => &mut o.no_advice,
        _ => return None,
    })
}

/// What the list says of a console game's patches, by name: None for off, else on, with these values.
pub fn listed_patches(db: &Db, c: crate::consoles::Console, id: &str) -> crate::consoles::ListedPatches {
    let mut out = BTreeMap::new();
    let entry = db.find_game(&format!("{}:{id}", c.source().key())).filter(|_| console_offers(c).is_some_and(|x| x.patches));
    for (name, say) in entry.and_then(|e| e.options.get("patches")).and_then(Value::as_object).into_iter().flatten() {
        let say = match say {
            Value::Bool(false) => None,
            Value::Bool(true) => Some(BTreeMap::new()),
            Value::Object(values) => Some(values.iter().filter_map(|(k, v)| match v {
                Value::String(s) => Some((k.clone(), s.clone())),
                Value::Number(n) => Some((k.clone(), n.to_string())),
                _ => None,
            }).collect()),
            _ => continue,
        };
        out.insert(name.clone(), say);
    }
    out
}

/// A game's options as the list writes them: what isn't as a new game has it. `patches`: those there are for the game,
/// where known (which tell of a value whether its patch is on by itself).
fn console_values(c: crate::consoles::Console, o: &crate::consoles::Options, patches: &[crate::consoles::Patch]) -> Map<String, Value> {
    let mut m = Map::new();
    if o.windowed {
        m.insert("windowed".into(), true.into());
    }
    if o.resolution != 0 && o.resolution != crate::consoles::AUTOMATIC {
        m.insert("resolution".into(), o.resolution.into());
    }
    if !o.set.is_empty() {
        m.insert("set".into(), o.set.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n").into());
    }
    let (mut now, mut plain) = (o.clone(), crate::consoles::Options::default());
    for &key in console_offers(c).map_or(&[][..], |x| x.switches) {
        if let (Some(a), Some(b)) = (switch(&mut now, key), switch(&mut plain, key)) {
            if *a != *b {
                m.insert(key.into(), (*a).into());
            }
        }
    }
    if let Some(n) = o.net.filter(|n| *n != Net::Internet) {
        m.insert("net".into(), n.key().into());
    }
    let mut all = Map::new();
    for name in &o.patches {
        all.insert(name.clone(), true.into());
    }
    // (values alone are of a patch that is on by itself; one that was turned off again leaves them behind)
    for (name, values) in &o.patch_values {
        if !values.is_empty() && (o.patches.contains(name) || patches.iter().any(|p| p.default && p.name == *name)) {
            all.insert(name.clone(), serde_json::to_value(values).unwrap_or_default());
        }
    }
    for name in &o.no_patches {
        all.insert(name.clone(), false.into());
    }
    if !all.is_empty() && console_offers(c).is_some_and(|x| x.patches) {
        m.insert("patches".into(), Value::Object(all));
    }
    m
}

/// A console game's options as the editor imports them. One nobody changed is as the list has it; of a changed one the
/// network is the player's own choice, else the list's.
fn console_game_values(db: &Db, c: crate::consoles::Console, id: &str) -> Map<String, Value> {
    let listed = console_options(db, c, id);
    let Some(changed) = crate::consoles::Options::changed(c, id) else { return console_values(c, &listed, &[]) };
    let patches = if changed.patch_values.is_empty() { Vec::new() } else { c.patches_known(id).unwrap_or_default() };
    let net = changed.net.or(listed.net);
    console_values(c, &crate::consoles::Options { net, ..changed }, &patches)
}

/// The pictures of an entry of a Store app or a console's game, downloaded. Whether there are new ones.
fn fetch_art(entry: Option<&Entry>) -> bool {
    let mut any = false;
    for (what, art) in entry.iter().flat_map(|e| [("icon", &e.icon), ("cover", &e.cover), ("wide", &e.wide)]) {
        if let Some(art) = art {
            let p = uwp_art_path(what, art);
            if !p.is_file() && put_art(what, art, &p) {
                any = true;
            }
        }
    }
    any
}

/// Match a Store app against the list: its options, and its pictures downloaded. Whether anything changed.
fn match_uwp(rt: &Runtime, db: &Db, a: &App) -> bool {
    let entry = db.find_package(&a.name, a.family.as_deref());
    let any = apply_uwp(rt, a, entry);
    fetch_art(entry) || any
}

/// A Store app just set up (every version of it), matched against the list as last fetched, as a Windows game is
/// when it's added: its options and pictures from the start, not from Pogue's next start. Its entry's id, if any.
pub fn match_set_up(rt: &Runtime, name: &str) -> Option<String> {
    let db = load();
    let apps = crate::apps::load(rt).ok()?;
    let mut id = None;
    for a in apps.iter().filter(|a| a.error.is_none() && a.name == name) {
        match_uwp(rt, &db, a);
        id = id.or_else(|| db.find_package(&a.name, a.family.as_deref()).map(|e| e.id.clone()));
    }
    id
}

/// The files of the pictures' cache (`names`) the list no longer uses: downloads (`<sha256>.png`) of pictures it no
/// longer has, Store apps' shaped copies (`<what>-<hash>.png`) of pictures or shapes it no longer has, and downloads
/// left unfinished (`.part`).
fn stale_art(db: &Db, names: &[String]) -> Vec<String> {
    let mut keep = std::collections::HashSet::new();
    for e in &db.apps {
        for (what, art) in [("icon", &e.icon), ("cover", &e.cover), ("wide", &e.wide)] {
            if let Some(art) = art {
                keep.insert(format!("{}.png", art.sha256.trim().to_lowercase()));
                if let Some(n) = uwp_art_path(what, art).file_name() {
                    keep.insert(n.to_string_lossy().to_string());
                }
            }
        }
    }
    names.iter().filter(|n| (n.ends_with(".png") || n.ends_with(".part")) && !keep.contains(n.as_str())).cloned().collect()
}

/// Whether a flattened key ("dos.cycles", "controls.a") is an option the list may set for these games.
fn listed_key(key: &str, store: bool) -> bool {
    use crate::knownapps_schema::{Kind, FIELDS};
    FIELDS.iter().any(|f| f.is_for(store)
        && (f.key == key || (matches!(f.kind, Kind::Controls) && key.starts_with("controls."))))
}

/// A Windows game's options as the list writes them: the ones it sets differently from a new game.
fn win_values(g: &WinGame) -> Map<String, Value> {
    let full = serde_json::to_value(g).unwrap_or_default();
    let defaults = flatten(&serde_json::to_value(WinGame::default()).unwrap_or_default(), &win_options());
    let mut options = Map::new();
    for (k, v) in flatten(&full, &win_options()) {
        if k != "title" && listed_key(&k, false) && defaults.get(&k).unwrap_or(&Value::Null) != &v && !v.is_null() {
            set(&mut options, &k, v);
        }
    }
    options
}

/// A Store app's options as the list writes them: the ones it sets differently from wine-pogue's defaults for it.
fn uwp_values(rt: &Runtime, app: &App) -> Map<String, Value> {
    let o = crate::export::app_options(rt, app);
    let defaults = uwp_flat(&AppOptions { offline: o.offline_default,
                                          offline_default: o.offline_default, block_net_default: o.block_net_default, ..Default::default() });
    uwp_flat(&o).into_iter().filter(|(k, v)| defaults.get(k).unwrap_or(&Value::Null) != v && listed_key(k, true)).collect()
}

/// `pogue --known-entry <program>`: a knownapps.json entry for a game as it is set up here (or a program), with its
/// SHA-256, name and options, to paste into the list.
pub fn entry_for(what: &str) -> Result<String, String> {
    let g = wingames::load(what.strip_prefix("win:").unwrap_or(what)).or_else(|| {
        let exe = std::fs::canonicalize(what).ok()?;
        wingames::load_all().into_iter().find(|g| std::fs::canonicalize(&g.exe).ok().as_ref() == Some(&exe))
            .or_else(|| Some(WinGame { title: wingames::title_from_exe(&exe), exe, ..Default::default() }))
    }).ok_or_else(|| format!("{what}: no such game or program"))?; // not translated: a developer's command line (--known-entry)
    let sha = github::sha256_file(&g.exe)?;
    let options = win_values(&g);
    let id = util::slug(&g.title);
    let mut e = Map::new();
    e.insert("id".into(), Value::String(id.clone()));
    e.insert("title".into(), Value::String(g.title.clone()));
    e.insert("exe".into(), Value::String(g.exe.file_name().unwrap_or_default().to_string_lossy().to_string()));
    e.insert("sha256".into(), Value::Array(vec![Value::String(sha)]));
    if g.icon_from == Some(IconFrom::User) && g.icon().is_file() {
        let sha = github::sha256_file(&g.icon())?;
        e.insert("icon".into(), serde_json::json!({ "file": format!("art/{id}.png"), "sha256": sha }));
    }
    if !options.is_empty() {
        e.insert("options".into(), Value::Object(options));
    }
    serde_json::to_string_pretty(&Value::Object(e)).map_err(|e| e.to_string())
}

/// The add-ons the list keeps for a Store app, as a catalogue (`from_list`), if it keeps any.
pub fn addons_for(name: &str) -> Option<crate::dlc::Catalogue> {
    let db = load();
    let e = db.find_package(name, None)?;
    if e.addons.is_empty() {
        return None;
    }
    // only free ones belong in the list; one marked otherwise is left out (Wine can't check a purchase)
    let addons: Vec<crate::dlc::Addon> = e.addons.iter().filter(|a| a.free && a.reportable()).cloned().collect();
    if addons.is_empty() {
        return None;
    }
    Some(crate::dlc::Catalogue { store_id: e.store_id.clone().unwrap_or_default(), addons, fetched: 0, from_list: true })
}

/// `pogue --known-games`: every game set up here as the list's editor imports it (tools/known-editor), as JSON: for
/// each, its kind, name (`title_auto`: one Pogue made up from its program), the options it sets as the list writes them, the entry it matched (`known`), and what finds it
/// in the list: a Windows game's program (`exe`, `sha256`) and the icon the player chose (`icon`, a path), a Store app's
/// package name and family, and the add-ons the Microsoft Store listed for it (`store_id`, `addons`).
pub fn games_for_list(rt: &Runtime) -> String {
    let mut out = Vec::new();
    for mut g in wingames::load_all() {
        hash_exe(&mut g);
        let kind = match g.kind {
            Some(wingames::GameKind::Dos) => "dos",
            Some(wingames::GameKind::Win3x) => "win3x",
            _ => "windows",
        };
        let mut e = serde_json::json!({ "kind": kind, "id": format!("win:{}", g.id), "title": g.title, "exe": g.exe,
                                        "title_auto": title_is_auto(&g), "options": win_values(&g) });
        if let Some(h) = &g.exe_hash {
            e["sha256"] = Value::String(h.sha256.clone());
        }
        if let Some(k) = &g.known {
            e["known"] = Value::String(k.id.clone());
        }
        if g.icon_from == Some(IconFrom::User) && g.icon().is_file() {
            e["icon"] = serde_json::to_value(g.icon()).unwrap_or_default();
        }
        out.push(e);
    }
    let db = load();
    for c in crate::consoles::Console::ALL {
        for (id, k) in c.games() {
            let key = format!("{}:{id}", c.source().key());
            let mut e = serde_json::json!({ "kind": "console", "id": key, "game": key, "title": k.name, "title_auto": true,
                                            "options": console_game_values(&db, c, &id) });
            if let Some(known) = db.find_game(&key) {
                e["known"] = Value::String(known.id.clone());
            }
            out.push(e);
        }
    }
    if rt.installed() {
        for a in crate::apps::load(rt).unwrap_or_default().iter().filter(|a| a.error.is_none() && a.other.is_none()) {
            let mut e = serde_json::json!({ "kind": "store", "id": a.name, "title": a.title(), "package": a.name,
                                            "options": uwp_values(rt, a) });
            if let Some(f) = &a.family {
                e["family"] = Value::String(f.clone());
            }
            if let Some(k) = load_record(&a.name) {
                e["known"] = Value::String(k.id);
            }
            // the free add-ons the Store listed (the ones a game gets; not those that came from the list itself)
            if let Some(c) = crate::dlc::cached(&a.name).filter(|c| !c.from_list) {
                let free: Vec<&crate::dlc::Addon> = c.addons.iter().filter(|a| a.free && a.reportable()).collect();
                if !free.is_empty() {
                    if !c.store_id.is_empty() {
                        e["store_id"] = Value::String(c.store_id.clone());
                    }
                    e["addons"] = serde_json::to_value(&free).unwrap_or_default();
                }
            }
            out.push(e);
        }
    }
    serde_json::to_string_pretty(&Value::Array(out)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> WinGame {
        WinGame { id: "gauntlet2".into(), title: "GAUNTLET2".into(), exe: "/g/GAUNTLET/GAUNTLET2.EXE".into(), ..Default::default() }
    }

    fn entry(json: &str) -> Entry {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn what_the_list_sets_for_a_console_game() {
        use crate::consoles::{Console, Options};
        let e = entry(r#"{"id":"x","game":["PSP:ULUS10160"],"options":{"windowed":true,"resolution":200,"set":"transparency=exact\nnobody=1\nvsync=what"}}"#);
        let db = Db { format: 1, apps: vec![e] };
        let o = console_options(&db, Console::Psp, "ulus10160");
        assert!(o.windowed && o.resolution == 0);
        // only what the player could choose
        let could = |k: &str, v: &str| Console::Psp.runner().choices().iter().any(|x| x.set == k && x.values.iter().any(|y| y.0 == v));
        assert!(o.set.iter().all(|(k, v)| could(k, v)));
        assert_eq!(console_options(&db, Console::Psp, "other"), Options::default());
        assert_eq!(console_options(&db, Console::Nds, "ulus10160"), Options::default());
        assert!(option_keys_are_apart());
    }

    fn option_keys_are_apart() -> bool {
        !win_options().contains(&"set") && !uwp_options().contains(&"set") && !win_options().contains(&"resolution")
    }

    #[test]
    fn values_for_the_list() {
        let mut g = game();
        g.windowed = true;
        g.keep_size = Some(false);
        g.dos.ipx = "server".into();
        g.controls.insert("a".into(), "ctrl+alt".into());
        assert_eq!(Value::Object(win_values(&g)), serde_json::json!({ "windowed": true, "keep_size": false, "controls": { "a": "ctrl+alt" } }));
    }

    #[test]
    fn fills_in_a_new_game() {
        let mut g = game();
        let e = entry(r#"{"id":"gauntlet-2","title":"Gauntlet II","sha256":["ab"],"options":{"dos":{"cycles":"max"},"controls":{"a":"space"},"zoom":2,"prefix":"/x"}}"#);
        assert!(apply(&mut g, Some(&e)));
        assert_eq!(g.title, "Gauntlet II");
        assert_eq!(g.dos.cycles, "max");
        assert_eq!(g.controls.get("a").map(String::as_str), Some("space"));
        assert_eq!(g.zoom, Some(2.0));
        assert_eq!(g.prefix, PathBuf::new());
        assert_eq!(g.pointer, crate::apps::Pointer::Idle);
        let shown = entry(r#"{"id":"x","title":"X","options":{"pointer":"shown"}}"#);
        let mut h = game();
        assert!(apply(&mut h, Some(&shown)));
        assert_eq!(h.pointer, crate::apps::Pointer::Shown);
        // every choice of the title bar that the editor offers is one of the game's
        for (key, _) in crate::knownapps_schema::TITLE_BAR {
            let mut h = game();
            apply(&mut h, Some(&entry(&format!(r#"{{"id":"x","title":"X","options":{{"title_bar":"{key}"}}}}"#))));
            assert_eq!(serde_json::to_value(h.title_bar).unwrap(), *key);
        }
        // a value it doesn't know changes nothing
        let mut h = game();
        assert!(!apply(&mut h, Some(&entry(r#"{"id":"x","options":{"pointer":"blinking"}}"#))) || h.pointer == crate::apps::Pointer::Idle);
        // the same again changes nothing
        assert!(!apply(&mut g, Some(&e)));
    }

    #[test]
    fn a_name_filled_in_when_added_is_the_lists() {
        let mut g = game();
        g.title = "Gauntlet 2".into();
        apply(&mut g, Some(&entry(r#"{"id":"x","title":"Gauntlet 2"}"#)));
        apply(&mut g, Some(&entry(r#"{"id":"x","title":"Gauntlet II"}"#)));
        assert_eq!(g.title, "Gauntlet II");
    }

    #[test]
    fn keeps_what_the_player_chose() {
        let mut g = game();
        g.dos.shader = "none".into();
        let e = entry(r#"{"id":"x","options":{"dos":{"shader":"crt","cycles":"max"}}}"#);
        apply(&mut g, Some(&e));
        assert_eq!(g.dos.shader, "none");
        assert_eq!(g.dos.cycles, "max");
        // the player changes the speed; a newer list changes it too: the player's stays
        g.dos.cycles = "fixed 300".into();
        let e2 = entry(r#"{"id":"x","options":{"dos":{"cycles":"auto"}}}"#);
        apply(&mut g, Some(&e2));
        assert_eq!(g.dos.cycles, "fixed 300");
    }

    #[test]
    fn follows_a_newer_list() {
        let mut g = game();
        apply(&mut g, Some(&entry(r#"{"id":"x","title":"Gauntlet 2","options":{"dos":{"cycles":"max"},"env":"A=1"}}"#)));
        apply(&mut g, Some(&entry(r#"{"id":"x","title":"Gauntlet II","options":{"dos":{"cycles":"auto"}}}"#)));
        assert_eq!(g.title, "Gauntlet II");
        assert_eq!(g.dos.cycles, "auto");
        // no longer listed: back to the default
        assert_eq!(g.env, "");
        // and when the game matches nothing any more, everything put in goes
        apply(&mut g, None);
        assert_eq!(g.dos.cycles, "");
        assert!(g.known.is_none());
        assert_eq!(g.title, "Gauntlet II");
    }

    #[test]
    fn renamed_games_keep_their_name() {
        let mut g = game();
        g.title = "My Gauntlet".into();
        apply(&mut g, Some(&entry(r#"{"id":"x","title":"Gauntlet II"}"#)));
        assert_eq!(g.title, "My Gauntlet");
    }

    #[test]
    fn wrong_kinds_change_nothing() {
        let mut g = game();
        assert!(!apply(&mut g, Some(&entry(r#"{"id":"x","title":"Gauntlet II","options":{"zoom":"big"}}"#))));
        assert_eq!(g.title, "GAUNTLET2");
    }

    #[test]
    fn unsafe_variables_are_dropped() {
        let mut g = game();
        apply(&mut g, Some(&entry(r#"{"id":"x","options":{"env":"LD_PRELOAD=/tmp/x.so\nWINEDLLOVERRIDES=ddraw=n,b\nPATH=/tmp\nDXVK_HUD=fps\nld_library_path=/x\nXDG_DATA_HOME=/x"}}"#)));
        assert_eq!(g.env, "WINEDLLOVERRIDES=ddraw=n,b\nDXVK_HUD=fps");
        assert!(env_name_safe("SDL_GAMECONTROLLERCONFIG") && env_name_safe("PROTON_USE_WINED3D") && env_name_safe("__GL_SYNC_TO_VBLANK"));
        assert!(!env_name_safe("export LD_AUDIT") && !env_name_safe("BASH_ENV") && !env_name_safe("PYTHONPATH"));
        let w = safe_options(BTreeMap::from([("exe".to_string(), Value::String("..\\..\\x.exe".into()))]));
        assert!(w.get("exe").is_none());
    }

    #[test]
    fn store_app_options() {
        let mut o = AppOptions::default();
        let want = safe_options(flatten(&serde_json::json!({ "phone": true, "runner": "64only", "windowed": true }), &uwp_options()));
        let (changes, ours) = merge(&uwp_flat(&o), &uwp_flat(&AppOptions::default()), &want, &Known::default(), false);
        uwp_set(&mut o, &changes).unwrap();
        // a runner isn't an option any more: wine-pogue has one
        assert_eq!((o.phone, o.runner, o.windowed), (Some(true), None, true));
        assert_eq!(ours.len(), 2);
        let db: Db = serde_json::from_str(r#"{"format":1,"apps":[{"id":"mc","package":["Microsoft.MinecraftUWP"],"notes":["Hi",{"text":"Careful","level":"warning"}]}]}"#).unwrap();
        let e = db.find_package("microsoft.minecraftuwp", None).unwrap();
        assert!(!e.notes[0].warning() && e.notes[1].warning() && e.notes[1].text() == "Careful");
        assert!(db.find_package("Other", Some("Microsoft.MinecraftUWP")).is_some());
    }

    #[test]
    fn old_pictures_go() {
        let art = |sha: &str, bg: Option<&str>| Some(Art { file: "art/x.png".into(), sha256: sha.into(), background: bg.map(String::from), align: None });
        let a = "a".repeat(64);
        let db = Db { format: 1, apps: vec![Entry { id: "x".into(), icon: art(&a, Some("#000000")), ..Default::default() }] };
        let shaped = uwp_art_path("icon", db.apps[0].icon.as_ref().unwrap()).file_name().unwrap().to_string_lossy().to_string();
        // its icon changed (a new picture, and a new background on the old one)
        let old_shaped = uwp_art_path("icon", art(&a, None).as_ref().unwrap()).file_name().unwrap().to_string_lossy().to_string();
        let names: Vec<String> = vec![format!("{a}.png"), shaped.clone(), format!("{}.png", "b".repeat(64)), old_shaped.clone(), "c.part".into(), "notes.txt".into()];
        let mut gone = stale_art(&db, &names);
        gone.sort();
        let mut want = vec![format!("{}.png", "b".repeat(64)), old_shaped, "c.part".to_string()];
        want.sort();
        assert_eq!(gone, want);
    }

    #[test]
    fn pictures_take_their_shape() {
        let src = image::RgbaImage::from_pixel(4, 2, image::Rgba([255, 0, 0, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(src).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let out = image::load_from_memory(&crate::known_art::compose(&png, Some((1, 1)), Some("#a8a8a8"), Some("bottom")).unwrap()).unwrap().to_rgba8();
        assert_eq!(out.dimensions(), (4, 4));
        assert_eq!(out.get_pixel(0, 0).0, [0xa8, 0xa8, 0xa8, 255]);
        assert_eq!(out.get_pixel(0, 3).0, [255, 0, 0, 255]);
        let centred = image::load_from_memory(&crate::known_art::compose(&png, Some((1, 1)), Some("000000"), None).unwrap()).unwrap().to_rgba8();
        assert_eq!((centred.get_pixel(0, 0).0, centred.get_pixel(0, 1).0, centred.get_pixel(0, 3).0), ([0, 0, 0, 255], [255, 0, 0, 255], [0, 0, 0, 255]));
        // already square, no colour: as it is
        assert_eq!(crate::known_art::compose(&png, None, None, None).unwrap(), png);
    }

    #[test]
    fn a_listed_size_goes_before_the_consoles_setting() {
        use crate::consoles::Console;
        let entry = |options: &str| Db { format: 1, apps: vec![entry(&format!(r#"{{"id":"x","game":["PSP:ULUS10160","XBOX:ulus10160"],"options":{options}}}"#))] };
        let size = |c: Console, db: &Db| {
            let o = console_options(db, c, "ulus10160");
            (c.own_size(&o), c.own_size(&c.in_force(&o, "1", None)))
        };
        assert_eq!(size(Console::Psp, &entry(r#"{"set":"resolution=3"}"#)), (Some("3"), Some("3")));
        assert_eq!(size(Console::Psp, &entry(r#"{"set":"resolution=auto"}"#)), (Some("auto"), None));
        assert_eq!(size(Console::Xbox, &entry(r#"{"resolution":2}"#)), (Some("2"), Some("2")));
        assert_eq!(size(Console::Xbox, &entry(r#"{"windowed":true}"#)), (None, Some("1")));
        // Automatic has no number in the list
        let auto = crate::consoles::Options { resolution: crate::consoles::AUTOMATIC, ..Default::default() };
        assert!(!console_values(Console::Xbox, &auto, &[]).contains_key("resolution"));
    }

    /// Every option the list's editor offers (knownapps_schema::FIELDS) is a game's or Store app's own setting.
    #[test]
    fn schema_matches_the_games() {
        use crate::knownapps_schema::{For, FIELDS};
        let g = serde_json::to_value(WinGame { zoom: Some(1.0), winver: Some("win95".into()),
                                                  runner: wingames::Runner::Other(crate::runners::Family::Wine), ..Default::default() }).unwrap();
        let store = uwp_flat(&AppOptions::default());
        let options = serde_json::to_value(crate::consoles::Options { windowed: true, set: [("a".to_string(), "b".to_string())].into(), no_advice: true, net: Some(Net::Lan), ..Default::default() }).unwrap();
        for f in FIELDS {
            if f.games.contains(&For::Store) {
                assert!(store.contains_key(f.key), "{} isn't a Store app option", f.key);
            } else if f.games.contains(&For::Console) {
                // (`set` is written as lines, and read into the options' own map)
                assert!(options.get(f.key).is_some(), "{} isn't a console option", f.key);
            } else {
                let v = f.key.split('.').try_fold(&g, |v, k| v.get(k));
                assert!(v.is_some(), "{} isn't a WinGame field", f.key);
            }
        }
    }

    /// The list can choose another runner, in a way that a Pogue from before them reads as wine-pogue's.
    #[test]
    fn a_known_game_chooses_another_runner() {
        use crate::runners::Family;
        let of = |v: serde_json::Value| Entry { id: "g".into(), options: v.as_object().unwrap().clone(), ..Default::default() };
        let mut g = game();
        apply(&mut g, Some(&of(serde_json::json!({ "runner_family": "ge-proton" }))));
        assert_eq!(g.runner, wingames::Runner::Other(Family::GeProton));
        let written = win_values(&g);
        assert_eq!((written.get("runner_family"), written.get("runner")), (Some(&Value::String("ge-proton".into())), None));
        // one that this Pogue doesn't know is wine-pogue's too
        let mut g = game();
        apply(&mut g, Some(&of(serde_json::json!({ "runner_family": "another", "dxvk_hud": true }))));
        assert!(g.runner == wingames::Runner::Default && g.dxvk_hud);
        // wine-pogue, asked for by either of its names
        for ours in [serde_json::json!({ "runner": "WinePogue" }), serde_json::json!({ "runner_family": "wine-pogue" })] {
            let mut g = game();
            apply(&mut g, Some(&of(ours)));
            assert_eq!(g.runner, wingames::Runner::WinePogue);
        }
    }

    /// The editor's table of what each console offers is what the runners have.
    #[test]
    fn schema_matches_the_consoles() {
        use crate::consoles::{Console, Known, Options};
        use crate::knownapps_schema::{Kind, CONSOLES, FIELDS, SWITCHES};
        assert_eq!(CONSOLES.len(), Console::ALL.len());
        for c in Console::ALL {
            let (r, x) = (c.runner(), console_offers(c).unwrap_or_else(|| panic!("{c:?} isn't in CONSOLES")));
            let real: Vec<_> = r.choices().iter().map(|x| (x.set, x.name, x.values)).collect();
            let told: Vec<_> = x.choices.iter().map(|x| (x.set, x.label, x.values)).collect();
            assert_eq!(real, told, "{c:?}: choices");
            assert_eq!(r.resolutions(), x.resolutions, "{c:?}: resolutions");
            let known = Known { hash: "x".into(), ..Default::default() };
            assert_eq!(r.patches_of(&known).is_some(), x.patches, "{c:?}: patches");
            for &key in SWITCHES {
                let mut o = Options::default();
                let field = switch(&mut o, key).unwrap();
                *field = !*field;
                // (the settings made for a game aren't said with --set)
                let offered = if key == "no_advice" { c == Console::Ps3 } else { r.settings(&o) != r.settings(&Options::default()) };
                assert_eq!(x.switches.contains(&key), offered, "{c:?}: {key}");
            }
        }
        for key in SWITCHES {
            assert!(FIELDS.iter().any(|f| f.key == *key && matches!(f.kind, Kind::Bool)), "{key}");
        }
    }

    fn listed(options: serde_json::Value) -> Db {
        let games: Vec<String> = crate::consoles::Console::ALL.iter().map(|c| format!("{}:g", c.source().key())).collect();
        Db { format: 1, apps: vec![entry(&serde_json::json!({ "id": "x", "game": games, "options": options }).to_string())] }
    }

    #[test]
    fn the_list_sets_what_a_console_offers() {
        use crate::consoles::{Console, Options};
        let every = serde_json::json!({ "frame_rate": true, "vibration": false, "sharp": true, "full_games": false, "widescreen": true,
                                        "fast_loading": true, "no_advice": true });
        let db = listed(every.clone());
        for c in Console::ALL {
            let mut o = console_options(&db, c, "g");
            let offered = console_offers(c).unwrap().switches;
            for &key in crate::knownapps_schema::SWITCHES {
                let default = *switch(&mut Options::default(), key).unwrap();
                let want = if offered.contains(&key) { every[key].as_bool().unwrap() } else { default };
                assert_eq!(*switch(&mut o, key).unwrap(), want, "{c:?}: {key}");
            }
        }
        // left out, or not true or false: as Pogue has it
        let o = console_options(&listed(serde_json::json!({ "vibration": "no", "full_games": null })), Console::Xbox360, "g");
        assert_eq!(o, Options::default());
        let o = console_options(&listed(serde_json::json!({ "vibration": true, "full_games": true })), Console::Xbox360, "g");
        assert_eq!(o, Options::default());
    }

    #[test]
    fn the_list_only_limits_the_network() {
        use crate::consoles::Console;
        let net = |v: &str| console_options(&listed(serde_json::json!({ "net": v })), Console::Psp, "g").net;
        assert_eq!((net("none"), net("lan"), net("remote")), (Some(Net::None), Some(Net::Lan), Some(Net::Remote)));
        assert_eq!((net("internet"), net("all")), (None, None));
    }

    #[test]
    fn listed_patches_are_read() {
        use crate::consoles::Console;
        let db = listed(serde_json::json!({ "patches": { "B": { "fov": 90, "shape": "Wide", "x": true }, "A": false, "C": true, "D": 1 } }));
        let got = listed_patches(&db, Console::Ps2, "g");
        assert_eq!(got.keys().collect::<Vec<_>>(), ["A", "B", "C"]);
        assert_eq!(got["A"], None);
        assert_eq!(got["B"], Some([("fov".to_string(), "90".to_string()), ("shape".to_string(), "Wide".to_string())].into()));
        // a console without patches has none
        assert!(listed_patches(&db, Console::Psx, "g").is_empty() && console_options(&db, Console::Psx, "g").patches.is_empty());
        // by name, until the runner's are known
        let o = console_options(&db, Console::Xbox360, "g");
        assert!(o.patches.contains("B") && o.patches.contains("C") && o.no_patches.contains("A") && o.patch_values["B"]["fov"] == "90");
    }

    #[test]
    fn console_options_go_there_and_back() {
        use crate::consoles::{Console, Options};
        for c in Console::ALL {
            let offers = console_offers(c).unwrap();
            let mut o = Options { windowed: true, net: Some(Net::Lan), ..Default::default() };
            for &key in offers.switches {
                let field = switch(&mut o, key).unwrap();
                *field = !*field;
            }
            if let Some(r) = offers.resolutions.last() {
                o.resolution = r.0;
            }
            for x in offers.choices {
                o.set.insert(x.set.into(), x.values.last().unwrap().0.into());
            }
            if offers.patches {
                o.patches.insert("60 FPS".into());
                o.no_patches.insert("Fix".into());
                o.patch_values.insert("60 FPS".into(), [("n".to_string(), "2".to_string())].into());
            }
            let written = console_values(c, &o, &[]);
            let read = console_options(&listed(Value::Object(written.clone())), c, "g");
            assert_eq!(read, o, "{c:?}: {written:?}");
        }
        assert!(console_values(Console::Xbox360, &Options::default(), &[]).is_empty());
        // values without their patch on: it was turned off again, unless it is on by itself
        let o = Options { patch_values: [("P".to_string(), [("n".to_string(), "2".to_string())].into())].into(), ..Default::default() };
        assert!(console_values(Console::Ps2, &o, &[]).is_empty());
        let p = crate::consoles::Patch { name: "P".into(), default: true, ..Default::default() };
        assert_eq!(console_values(Console::Ps2, &o, &[p])["patches"], serde_json::json!({ "P": { "n": "2" } }));
    }

    #[test]
    fn versions() {
        assert!(version_ok("0.0.1"));
        assert!(!version_ok("999.0"));
    }
}
