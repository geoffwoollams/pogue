//! Games from other launchers (Steam, Lutris, Heroic, Bottles) and the Windows games Pogue set up itself
//! (wingames.rs), shown in the library beside the UWP apps. The list is read from the launchers' own files each time
//! the library is, and again every half minute, so it follows what is installed without importing anything.
//!
//! A launcher's game is started through that launcher, without its window (`steam -silent`, `lutris lutris:rungame/…`,
//! `heroic --no-gui`, `bottles-cli run`), from `pogue --run <id>` like every game, which finds the game's
//! processes to know when it runs and closes (procs.rs), so play time counts and Stop works.
use crate::apps::App;
use crate::procs::{self, Matcher};
use crate::yaml::{self, Yaml};
use crate::{paths, play, util, wingames};
use std::collections::HashMap;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Source {
    Steam,
    Lutris,
    Heroic,
    Bottles,
    /// Set up by Pogue itself (wingames.rs).
    Windows,
    /// Set up by Pogue too (android.rs).
    Android,
    /// And the consoles' (consoles.rs).
    Xbox360,
    Xbox,
    Psx,
    Ps2,
    Ps3,
    Nintendo,
    Psp,
    Dreamcast,
    Nds,
    Cartridge,
    Adventure,
    Flash,
    Linux,
}

impl Source {
    pub const LAUNCHERS: [Source; 4] = [Source::Steam, Source::Lutris, Source::Heroic, Source::Bottles];

    pub fn is_launcher(self) -> bool {
        Source::LAUNCHERS.contains(&self)
    }
    pub fn label(self) -> &'static str {
        match self {
            Source::Steam => "Steam",
            Source::Lutris => "Lutris",
            Source::Heroic => "Heroic",
            Source::Bottles => "Bottles",
            Source::Windows => n!("Windows game"),
            Source::Android => n!("Android game"),
            Source::Xbox360 => n!("Xbox 360 game"),
            Source::Xbox => n!("Xbox game"),
            Source::Psx => n!("PlayStation game"),
            Source::Ps2 => n!("PlayStation 2 game"),
            Source::Ps3 => n!("PlayStation 3 game"),
            Source::Nintendo => n!("GameCube or Wii game"),
            Source::Psp => n!("PSP game"),
            Source::Dreamcast => n!("Dreamcast game"),
            Source::Nds => n!("Nintendo DS game"),
            Source::Cartridge => n!("Nintendo or Sega game"),
            Source::Adventure => n!("Classic adventure"),
            Source::Flash => n!("Flash game"),
            Source::Linux => n!("Linux game"),
        }
    }
    /// The id prefix, and the name in settings.
    pub fn key(self) -> &'static str {
        match self {
            Source::Steam => "steam",
            Source::Lutris => "lutris",
            Source::Heroic => "heroic",
            Source::Bottles => "bottles",
            Source::Windows => "win",
            Source::Android => "android",
            Source::Xbox360 => "xbox360",
            Source::Xbox => "xbox",
            Source::Psx => "psx",
            Source::Ps2 => "ps2",
            Source::Ps3 => "ps3",
            Source::Nintendo => "gamecube",
            Source::Psp => "psp",
            Source::Dreamcast => "dreamcast",
            Source::Nds => "nds",
            Source::Cartridge => "cartridge",
            Source::Adventure => "adventure",
            Source::Flash => "flash",
            Source::Linux => "linux",
        }
    }
    pub(crate) fn from_key(k: &str) -> Option<Source> {
        Source::LAUNCHERS.into_iter().chain([Source::Windows, Source::Android]).chain(crate::consoles::Console::ALL.map(|c| c.source())).find(|s| s.key() == k)
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Game {
    /// "<source>:<the launcher's id>": "steam:13210", "lutris:max-payne-3", "win:northgard".
    pub id: String,
    pub source: Source,
    pub title: String,
    /// Square-ish art for the library's tile, a cover, and a wide banner for the sidebar.
    pub icon: Option<PathBuf>,
    pub cover: Option<PathBuf>,
    pub wide: Option<PathBuf>,
    /// The folder its files are in.
    pub dir: Option<PathBuf>,
    pub prefix: Option<PathBuf>,
    /// The command that starts it through its launcher (empty for Pogue's own Windows games).
    pub launch: Vec<String>,
    /// The command that uninstalls it in its launcher, when the launcher has one; else the launcher's window.
    pub uninstall: Option<Vec<String>>,
    pub open_launcher: Option<Vec<String>>,
    pub matcher: Matcher,
    /// A Windows game set up here: Windows, Windows 3.x or DOS.
    #[serde(default)]
    pub kind: Option<wingames::GameKind>,
    /// What it was made for, where its source plays the games of several consoles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<crate::consoles::System>,
    /// Its entry in Pogue's list of known games.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known: Option<String>,
    /// An Android game's version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The game itself isn't here: only these are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<crate::consoles::Extra>,
}

impl Game {
    pub fn is_windows(&self) -> bool {
        self.source == Source::Windows
    }
    /// Set up by Pogue, not found in another launcher.
    pub fn is_own(&self) -> bool {
        matches!(self.source, Source::Windows | Source::Android) || crate::consoles::Console::of(self.source).is_some()
    }
    /// "Steam", or for a game set up here, "Windows game", "Windows 3.x game" or "DOS game".
    pub fn label(&self) -> &'static str {
        match (self.source, self.kind) {
            (Source::Windows, Some(k)) => k.label(),
            (s, _) => self.system.map_or(s.label(), |y| y.label()),
        }
    }
    /// The id within its source: the Steam app id, the Lutris slug, …
    pub fn native_id(&self) -> &str {
        self.id.split_once(':').map(|(_, r)| r).unwrap_or(&self.id)
    }
}

pub fn source_of(id: &str) -> Option<Source> {
    Source::from_key(id.split_once(':')?.0)
}

fn first_file(cands: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    cands.into_iter().find(|p| p.is_file())
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The command for a launcher: its own program for a native install, its Flatpak for one in ~/.var/app.
fn launcher_cmd(native: &str, flatpak: &str, from_flatpak: bool, flatpak_command: Option<&str>) -> Option<Vec<String>> {
    if !from_flatpak {
        return util::have(native).then(|| vec![native.to_string()]);
    }
    let installed = [paths::home().join(".local/share/flatpak/app").join(flatpak), PathBuf::from("/var/lib/flatpak/app").join(flatpak)]
        .iter().any(|p| p.is_dir());
    if !installed || !util::have("flatpak") {
        return None;
    }
    let mut v = vec!["flatpak".to_string(), "run".to_string()];
    if let Some(c) = flatpak_command {
        v.push(format!("--command={c}"));
    }
    v.push(flatpak.to_string());
    Some(v)
}

fn with(mut base: Vec<String>, more: &[&str]) -> Vec<String> {
    base.extend(more.iter().map(|s| s.to_string()));
    base
}

// ---------------------------------------------------------------------------------------------------------------- Steam

/// Steam's text VDF (appmanifest_*.acf, libraryfolders.vdf), read into the same tree as YAML.
pub fn vdf(text: &str) -> Yaml {
    fn tokens(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    let mut s = String::new();
                    while let Some(c) = chars.next() {
                        match c {
                            '\\' => if let Some(n) = chars.next() { s.push(match n { 'n' => '\n', 't' => '\t', o => o }) },
                            '"' => break,
                            c => s.push(c),
                        }
                    }
                    out.push(format!("\"{s}"));
                }
                '{' | '}' => out.push(c.to_string()),
                '/' if chars.peek() == Some(&'/') => {
                    for c in chars.by_ref() {
                        if c == '\n' {
                            break;
                        }
                    }
                }
                c if c.is_whitespace() => {}
                c => {
                    let mut s = c.to_string();
                    while let Some(&n) = chars.peek() {
                        if n.is_whitespace() || n == '{' || n == '}' || n == '"' {
                            break;
                        }
                        s.push(n);
                        chars.next();
                    }
                    out.push(format!("\"{s}"));
                }
            }
        }
        out
    }
    fn map(t: &[String], i: &mut usize) -> Yaml {
        let mut out = Vec::new();
        while *i < t.len() {
            if t[*i] == "}" {
                *i += 1;
                break;
            }
            let key = t[*i].trim_start_matches('"').to_string();
            *i += 1;
            match t.get(*i).map(String::as_str) {
                Some("{") => {
                    *i += 1;
                    out.push((key, map(t, i)));
                }
                Some(v) if v.starts_with('"') => {
                    out.push((key, Yaml::Str(v[1..].to_string())));
                    *i += 1;
                }
                _ => break,
            }
        }
        Yaml::Map(out)
    }
    let t = tokens(text);
    let mut i = 0;
    map(&t, &mut i)
}

/// Case-insensitive lookup, as Steam's keys vary in case.
fn vget<'a>(y: &'a Yaml, key: &str) -> Option<&'a Yaml> {
    y.entries().iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)
}

pub(crate) fn steam_roots() -> Vec<(PathBuf, bool)> {
    let home = paths::home();
    let mut out: Vec<(PathBuf, bool)> = Vec::new();
    for (r, flatpak) in [(home.join(".steam/steam"), false), (home.join(".local/share/Steam"), false), (home.join(".steam/root"), false),
                         (home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"), true),
                         (home.join(".var/app/com.valvesoftware.Steam/data/Steam"), true)] {
        if let Ok(c) = std::fs::canonicalize(&r) {
            if c.join("steamapps").is_dir() && !out.iter().any(|(o, _)| o == &c) {
                out.push((c, flatpak));
            }
        }
    }
    out
}

/// Steam's own programs, which it installs like games: Proton, its runtimes, the common redistributables.
fn steam_tool(appid: &str, name: &str) -> bool {
    let n = name.to_lowercase();
    appid == "228980" || n.starts_with("proton") || n.starts_with("steam linux runtime") || n.starts_with("steamworks")
        || n.starts_with("steamvr") || n.contains("dedicated server") || n.ends_with(" sdk") || n.ends_with(" sdk base")
}

fn scan_steam() -> Vec<Game> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (root, flatpak) in steam_roots() {
        let mut libs = vec![root.clone()];
        if let Ok(t) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
            let y = vdf(&t);
            if let Some(lf) = vget(&y, "libraryfolders") {
                for (_, entry) in lf.entries() {
                    if let Some(p) = vget(entry, "path").and_then(Yaml::str) {
                        let p = canon(Path::new(p));
                        if !libs.contains(&p) {
                            libs.push(p);
                        }
                    }
                }
            }
        }
        // without its program (an unusual install), through the desktop's handler for steam:// links
        let steam = launcher_cmd("steam", "com.valvesoftware.Steam", flatpak, None);
        let steam_url = |url: String, silent: bool| match &steam {
            Some(s) if silent => with(s.clone(), &["-silent", &url]),
            Some(s) => with(s.clone(), &[&url]),
            None => vec!["xdg-open".to_string(), url],
        };
        let cache = root.join("appcache/librarycache");
        for lib in libs {
            let apps = lib.join("steamapps");
            for e in std::fs::read_dir(&apps).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if !(n.starts_with("appmanifest_") && n.ends_with(".acf")) {
                    continue;
                }
                let Ok(t) = std::fs::read_to_string(e.path()) else { continue };
                let y = vdf(&t);
                let Some(st) = vget(&y, "AppState") else { continue };
                let get = |k: &str| vget(st, k).and_then(Yaml::str).unwrap_or("").to_string();
                let (appid, name, installdir) = (get("appid"), get("name"), get("installdir"));
                let flags: u32 = get("StateFlags").parse().unwrap_or(0);
                // 4: fully installed (it may be updating as well)
                if appid.is_empty() || name.is_empty() || flags & 4 == 0 || steam_tool(&appid, &name) || !seen.insert(appid.clone()) {
                    continue;
                }
                let dir = apps.join("common").join(&installdir);
                // the artwork: <appid>_<name> (older Steam), <appid>/<name>, or <appid>/<hash>/<name> (newer)
                let sub: Vec<PathBuf> = std::fs::read_dir(cache.join(&appid)).into_iter().flatten().flatten()
                    .map(|e| e.path()).filter(|p| p.is_dir()).collect();
                let art = |names: &[&str]| first_file(names.iter().flat_map(|n| {
                    [cache.join(&appid).join(n), cache.join(format!("{appid}_{n}"))].into_iter().chain(sub.iter().map(move |d| d.join(n)))
                }));
                let cover = art(&["library_600x900.jpg", "library_600x900_2x.jpg", "library_capsule.jpg"]);
                let wide = art(&["header.jpg", "library_header.jpg", "library_hero.jpg"]);
                let logo = art(&["logo.png"]);
                out.push(Game {
                    id: format!("steam:{appid}"),
                    source: Source::Steam,
                    title: name,
                    icon: cover.clone().or_else(|| logo.clone()).or_else(|| wide.clone()),
                    cover,
                    wide,
                    dir: Some(dir.clone()),
                    prefix: Some(apps.join("compatdata").join(&appid).join("pfx")).filter(|p| p.is_dir()),
                    launch: steam_url(format!("steam://rungameid/{appid}"), true),
                    uninstall: Some(steam_url(format!("steam://uninstall/{appid}"), false)),
                    open_launcher: Some(steam_url(format!("steam://nav/games/details/{appid}"), false)),
                    matcher: Matcher {
                        env: ["SteamAppId", "SteamGameId", "STEAM_COMPAT_APP_ID"].iter().map(|k| (k.to_string(), appid.clone())).collect(),
                        dirs: vec![dir],
                        ..Default::default()
                    },
                    kind: None,
                    system: None,
                    known: None, version: None, extras: Vec::new(),
                });
            }
        }
    }
    out
}

// --------------------------------------------------------------------------------------------------------------- Lutris

/// Lutris's installed games from its database (pga.db), read with Python's sqlite3, which Lutris itself needs:
/// (id, name, slug, runner, config file name). None when it can't be read.
fn lutris_db(db: &Path) -> Option<Vec<(i64, String, String, String, String)>> {
    const SCRIPT: &str = "import sqlite3,json,sys\n\
        c=sqlite3.connect(sys.argv[1])\n\
        hidden=set()\n\
        try:\n  hidden={r[0] for r in c.execute(\"select gc.game_id from games_categories gc join categories c on c.id=gc.category_id where c.name='.hidden'\")}\n\
        except Exception: pass\n\
        print(json.dumps([r for r in c.execute('select id,name,slug,runner,configpath from games where installed=1') if r[0] not in hidden]))\n";
    if !db.is_file() {
        return None;
    }
    let out = Command::new("python3").arg("-I").arg("-c").arg(SCRIPT).arg(db).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let rows: Vec<(i64, Option<String>, Option<String>, Option<String>, Option<String>)> = serde_json::from_slice(&out.stdout).ok()?;
    Some(rows.into_iter().map(|(id, n, s, r, c)| (id, n.unwrap_or_default(), s.unwrap_or_default(), r.unwrap_or_default(), c.unwrap_or_default())).collect())
}

fn scan_lutris() -> Vec<Game> {
    let home = paths::home();
    let data = paths::desktop_data_home();
    let flat = home.join(".var/app/net.lutris.Lutris");
    let mut out: Vec<Game> = Vec::new();
    // (data folder: pga.db, art; the folders of its game files; Flatpak)
    let places = [(data.join("lutris"), vec![data.join("lutris/games"), paths::desktop_config_home().join("lutris/games")], false),
                  (flat.join("data/lutris"), vec![flat.join("data/lutris/games"), flat.join("config/lutris/games")], true)];
    for (art_dir, game_dirs, flatpak) in places {
        if !game_dirs.iter().any(|d| d.is_dir()) {
            continue;
        }
        let lutris = launcher_cmd("lutris", "net.lutris.Lutris", flatpak, None);
        // what a Flatpak Lutris that's gone left behind
        if flatpak && lutris.is_none() {
            continue;
        }
        let config = |name: &str| game_dirs.iter().map(|d| d.join(format!("{name}.yml"))).find(|p| p.is_file())
            .and_then(|p| std::fs::read_to_string(p).ok()).map(|t| yaml::parse(&t));
        // (database id, name, slug, game file); without the database, the game files alone
        let mut games: Vec<(Option<i64>, String, String, Option<Yaml>)> = Vec::new();
        match lutris_db(&art_dir.join("pga.db")) {
            Some(rows) => {
                for (id, name, slug, runner, cfg) in rows {
                    // Lutris's Steam games are in Steam's list already
                    if runner == "steam" || name.is_empty() {
                        continue;
                    }
                    // without its game file Lutris can't start it either
                    let Some(y) = config(&cfg) else { continue };
                    games.push((Some(id), name, slug, Some(y)));
                }
            }
            None => {
                let mut files: Vec<PathBuf> = game_dirs.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
                    .filter(|p| p.extension().map(|e| e == "yml").unwrap_or(false)).collect();
                files.sort();
                for f in files {
                    let Ok(t) = std::fs::read_to_string(&f) else { continue };
                    let y = yaml::parse(&t);
                    let Some(name) = y.text(&["name"]) else { continue };
                    if y.get("steam").is_some() && y.text(&["game", "exe"]).is_none() {
                        continue;
                    }
                    let stem = f.file_stem().unwrap_or_default().to_string_lossy().to_string();
                    let slug = y.text(&["game_slug"]).unwrap_or_else(|| stem.rsplit_once('-').map(|(a, _)| a.to_string()).unwrap_or(stem.clone()));
                    games.push((None, name, slug, Some(y)));
                }
            }
        }
        for (db_id, name, slug, y) in games {
            let y = y.unwrap_or(Yaml::Map(Vec::new()));
            let prefix = y.text(&["game", "prefix"]).map(PathBuf::from);
            let workdir = y.text(&["game", "working_dir"]).map(PathBuf::from);
            let exe = y.text(&["game", "exe"]).map(|e| {
                let p = PathBuf::from(&e);
                if p.is_absolute() { p } else { workdir.clone().or_else(|| prefix.clone()).unwrap_or_default().join(p) }
            });
            // a game whose files are gone (Lutris keeps the file of an uninstalled game for a while)
            if let Some(e) = &exe {
                if e.is_absolute() && !e.exists() {
                    continue;
                }
            }
            let key = if out.iter().any(|g| g.native_id() == slug) { format!("{slug}-{}", db_id.unwrap_or(0)) } else { slug.clone() };
            if out.iter().any(|g| g.native_id() == key) {
                continue;
            }
            let hint = exe.as_ref().and_then(|e| e.parent()).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string());
            let native = prefix.is_none();
            let icons = [home.join(".local/share/icons/hicolor/128x128/apps"), flat.join("data/icons/hicolor/128x128/apps")];
            let cover = first_file([art_dir.join("coverart").join(format!("{slug}.jpg")), paths::desktop_cache_home().join("lutris/coverart").join(format!("{slug}.jpg"))]);
            let uri = match db_id { Some(id) => format!("lutris:rungameid/{id}"), None => format!("lutris:rungame/{slug}") };
            out.push(Game {
                id: format!("lutris:{key}"),
                source: Source::Lutris,
                title: name,
                icon: first_file(icons.iter().map(|d| d.join(format!("lutris_{slug}.png")))).or_else(|| cover.clone())
                    .or_else(|| crate::gameicon::of_other(&format!("lutris:{key}"), exe.as_ref()?, &art_cache().join(format!("lutris-{key}.png")))),
                cover,
                wide: first_file([art_dir.join("banners").join(format!("{slug}.jpg")), paths::desktop_cache_home().join("lutris/banners").join(format!("{slug}.jpg"))]),
                dir: prefix.clone().or_else(|| exe.as_ref().and_then(|e| e.parent().map(Path::to_path_buf))),
                prefix: prefix.clone(),
                launch: match &lutris {
                    Some(l) => with(l.clone(), &[&uri]),
                    None => vec!["xdg-open".into(), uri],
                },
                uninstall: None,
                open_launcher: lutris.clone(),
                matcher: {
                    let mut m = Matcher { prefix, hint, ..Default::default() };
                    if let Some((exe, dir)) = exe.as_ref().filter(|_| native).and_then(|e| Some((e, e.parent()?))) {
                        m.folder(dir, Some(exe), &home);
                    }
                    m
                },
                kind: None,
                system: None,
                known: None, version: None, extras: Vec::new(),
            });
        }
    }
    out
}

// --------------------------------------------------------------------------------------------------------------- Heroic

fn json(p: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

fn art_cache() -> PathBuf {
    paths::gui_cache().join("art")
}

/// The cached copy of a picture on the web (Heroic only keeps links), fetched in the background when missing.
fn cached_art(url: Option<&str>, name: &str, todo: &mut Vec<(String, PathBuf)>) -> Option<PathBuf> {
    let url = url.filter(|u| u.starts_with("https://"))?;
    let ext = if url.contains(".png") { "png" } else { "jpg" };
    let p = art_cache().join(format!("{}.{ext}", util::slug(name)));
    if p.is_file() {
        return Some(p);
    }
    todo.push((url.to_string(), p));
    None
}

fn fetch_art(todo: Vec<(String, PathBuf)>) {
    if todo.is_empty() || crate::arcade::files::online().is_err() {
        return;
    }
    // (one at a time: the next look at the launchers asks for what is still missing)
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        struct Done;
        impl Drop for Done {
            fn drop(&mut self) {
                BUSY.store(false, Ordering::SeqCst);
            }
        }
        let _done = Done;
        for (url, dest) in todo {
            // (tried again another day)
            let failed = dest.with_extension("failed");
            let day = std::time::Duration::from_secs(24 * 3600);
            if failed.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < day)) {
                continue;
            }
            let tmp = dest.with_extension("part");
            let ok = crate::github::download(&url, &tmp, |_, _| {}).is_ok()
                && image::ImageReader::open(&tmp).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.into_dimensions().ok()).is_some();
            if ok {
                let _ = std::fs::rename(&tmp, &dest);
            } else {
                let _ = std::fs::remove_file(&tmp);
                let _ = std::fs::write(&failed, b"");
            }
        }
    });
}

fn scan_heroic(todo: &mut Vec<(String, PathBuf)>) -> Vec<Game> {
    let home = paths::home();
    let mut out: Vec<Game> = Vec::new();
    for (root, flatpak) in [(paths::desktop_config_home().join("heroic"), false), (home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"), true)] {
        if !root.is_dir() {
            continue;
        }
        let heroic = launcher_cmd("heroic", "com.heroicgameslauncher.hgl", flatpak, None);
        // (runner, app name, title, install folder, executable, art)
        let mut found: Vec<(&str, String, String, PathBuf, Option<PathBuf>, Option<String>, Option<String>)> = Vec::new();
        // the store libraries: titles and art by app name
        let mut lib: std::collections::HashMap<String, serde_json::Value> = Default::default();
        for (file, key) in [("store_cache/legendary_library.json", "library"), ("store_cache/gog_library.json", "games"),
                            ("gog_store/library.json", "games"), ("store_cache/nile_library.json", "library")] {
            if let Some(v) = json(&root.join(file)) {
                for g in v.get(key).and_then(|l| l.as_array()).into_iter().flatten() {
                    if let Some(a) = g.get("app_name").and_then(|a| a.as_str()) {
                        lib.entry(a.to_string()).or_insert_with(|| g.clone());
                    }
                }
            }
        }
        let s = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string).filter(|x| !x.is_empty());
        // Epic (legendary)
        for file in [root.join("legendaryConfig/legendary/installed.json"), paths::desktop_config_home().join("legendary/installed.json")] {
            if let Some(serde_json::Value::Object(m)) = json(&file) {
                for (app, g) in m {
                    if g.get("is_dlc").and_then(|d| d.as_bool()).unwrap_or(false) {
                        continue;
                    }
                    let Some(path) = s(&g, "install_path") else { continue };
                    let exe = s(&g, "executable").map(|e| Path::new(&path).join(e.replace('\\', "/")));
                    let l = lib.get(&app);
                    found.push(("legendary", app.clone(), s(&g, "title").unwrap_or(app.clone()), path.into(), exe,
                                l.and_then(|l| s(l, "art_square")), l.and_then(|l| s(l, "art_cover"))));
                }
                break;
            }
        }
        // GOG
        if let Some(v) = json(&root.join("gog_store/installed.json")) {
            for g in v.get("installed").and_then(|l| l.as_array()).into_iter().flatten() {
                if g.get("is_dlc").and_then(|d| d.as_bool()).unwrap_or(false) {
                    continue;
                }
                let (Some(app), Some(path)) = (s(g, "appName"), s(g, "install_path")) else { continue };
                let l = lib.get(&app);
                let title = l.and_then(|l| s(l, "title")).unwrap_or_else(|| Path::new(&path).file_name().unwrap_or_default().to_string_lossy().to_string());
                found.push(("gog", app, title, path.into(), None, l.and_then(|l| s(l, "art_square")), l.and_then(|l| s(l, "art_cover"))));
            }
        }
        // Amazon (nile)
        if let Some(serde_json::Value::Array(list)) = json(&root.join("nile_config/nile/installed.json")) {
            for g in &list {
                let (Some(app), Some(path)) = (s(g, "id"), s(g, "path")) else { continue };
                let l = lib.get(&app);
                let title = l.and_then(|l| s(l, "title")).unwrap_or_else(|| Path::new(&path).file_name().unwrap_or_default().to_string_lossy().to_string());
                found.push(("nile", app, title, path.into(), None, l.and_then(|l| s(l, "art_square")), l.and_then(|l| s(l, "art_cover"))));
            }
        }
        // added by hand
        if let Some(v) = json(&root.join("sideload_apps/library.json")) {
            for g in v.get("games").and_then(|l| l.as_array()).into_iter().flatten() {
                if !g.get("is_installed").and_then(|d| d.as_bool()).unwrap_or(true) {
                    continue;
                }
                let (Some(app), Some(title)) = (s(g, "app_name"), s(g, "title")) else { continue };
                let exe = g.get("install").and_then(|i| s(i, "executable")).map(PathBuf::from);
                let dir = exe.as_ref().and_then(|e| e.parent().map(Path::to_path_buf)).or_else(|| s(g, "folder_name").map(PathBuf::from)).unwrap_or_default();
                found.push(("sideload", app, title, dir, exe, s(g, "art_square"), s(g, "art_cover")));
            }
        }
        for (runner, app, title, dir, exe, square, cover) in found {
            if out.iter().any(|g| g.native_id() == format!("{runner}:{app}")) {
                continue;
            }
            let prefix = json(&root.join("GamesConfig").join(format!("{app}.json")))
                .and_then(|v| v.get(&app).and_then(|c| c.get("winePrefix")).and_then(|p| p.as_str()).map(PathBuf::from))
                .map(|p| if p.join("pfx").is_dir() { p.join("pfx") } else { p })
                .filter(|p| p.join("drive_c").is_dir());
            let url = format!("heroic://launch?appName={app}&runner={runner}");
            let launch = match &heroic {
                Some(h) => with(h.clone(), &["--no-gui", &url]),
                None => vec!["xdg-open".into(), url],
            };
            let square = cached_art(square.as_deref(), &format!("heroic-{app}-square"), todo);
            let cover = cached_art(cover.as_deref(), &format!("heroic-{app}-cover"), todo);
            let hint = dir.file_name().map(|n| n.to_string_lossy().to_string());
            out.push(Game {
                id: format!("heroic:{runner}:{app}"),
                source: Source::Heroic,
                title,
                icon: square.clone().or_else(|| cover.clone()),
                cover: square,
                wide: cover,
                dir: Some(dir.clone()).filter(|d| !d.as_os_str().is_empty()),
                prefix: prefix.clone(),
                launch,
                uninstall: None,
                open_launcher: heroic.clone(),
                matcher: {
                    let mut m = Matcher { prefix, hint, ..Default::default() };
                    let own = if dir.as_os_str().is_empty() { exe.as_ref().and_then(|e| e.parent()) } else { Some(dir.as_path()) };
                    if let Some(own) = own {
                        m.folder(own, exe.as_deref(), &home);
                    }
                    m
                },
                kind: None,
                system: None,
                known: None, version: None, extras: Vec::new(),
            });
        }
    }
    out
}

// -------------------------------------------------------------------------------------------------------------- Bottles

fn scan_bottles() -> Vec<Game> {
    let home = paths::home();
    let mut out = Vec::new();
    for (root, flatpak) in [(paths::desktop_data_home().join("bottles/bottles"), false), (home.join(".var/app/com.usebottles.bottles/data/bottles/bottles"), true)] {
        let Some(cli) = launcher_cmd("bottles-cli", "com.usebottles.bottles", flatpak, Some("bottles-cli")) else { continue };
        let gui = launcher_cmd("bottles", "com.usebottles.bottles", flatpak, None);
        let mut bottles: Vec<PathBuf> = std::fs::read_dir(&root).into_iter().flatten().flatten().map(|e| e.path()).collect();
        bottles.sort();
        for b in bottles {
            let Ok(t) = std::fs::read_to_string(b.join("bottle.yml")) else { continue };
            let y = yaml::parse(&t);
            let bottle = y.text(&["Name"]).unwrap_or_else(|| b.file_name().unwrap_or_default().to_string_lossy().to_string());
            let Some(progs) = y.get("External_Programs") else { continue };
            for (key, p) in progs.entries() {
                if p.text(&["removed"]).as_deref() == Some("true") {
                    continue;
                }
                let Some(name) = p.text(&["name"]) else { continue };
                let path = p.text(&["path"]).map(|x| {
                    if x.contains(":\\") { crate::iso::unix_path(&b, &x).unwrap_or_else(|| PathBuf::from(x)) } else { PathBuf::from(x) }
                });
                let id = format!("bottles:{}:{}", util::slug(&bottle), util::slug(key));
                let icon = path.as_ref().filter(|p| p.is_file()).and_then(|exe| {
                    let dest = art_cache().join(format!("{}.png", util::slug(&id)));
                    crate::gameicon::of_other(&id, exe, &dest)
                });
                let hint = path.as_ref().and_then(|e| e.parent()).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string());
                out.push(Game {
                    id,
                    source: Source::Bottles,
                    title: name.clone(),
                    icon,
                    cover: None,
                    wide: None,
                    dir: path.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)),
                    prefix: Some(b.clone()),
                    launch: with(cli.clone(), &["run", "-b", &bottle, "-p", &name]),
                    uninstall: None,
                    open_launcher: gui.clone(),
                    matcher: Matcher { prefix: Some(b.clone()), hint, ..Default::default() },
                    kind: None,
                    system: None,
                    known: None, version: None, extras: Vec::new(),
                });
            }
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------------ Windows (ours)

pub fn from_wingame(g: &wingames::WinGame) -> Game {
    let icon = g.icon();
    let (cover, wide) = (g.cover(), g.wide());
    Game {
        id: format!("win:{}", g.id),
        source: Source::Windows,
        title: g.title.clone(),
        icon: (!crate::gameicon::is_missing(g)).then_some(icon),
        cover: cover.is_file().then_some(cover),
        wide: wide.is_file().then_some(wide),
        dir: Some(g.install_dir()),
        prefix: Some(g.prefix.clone()),
        launch: Vec::new(),
        uninstall: None,
        open_launcher: None,
        matcher: Matcher { prefix: Some(crate::runners::prefix::runs_in(g)), hint: g.exe.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()), ..Default::default() },
        kind: Some(g.kind()),
        system: None,
        known: g.known.as_ref().map(|k| k.id.clone()),
        version: None,
        extras: Vec::new(),
    }
}

// ---------------------------------------------------------------------------------------------------------------- all

/// Every game of these sources (the launchers switched on in Settings, and Pogue's own Windows games).
pub fn scan(shown: &[String]) -> Vec<Game> {
    let mut todo = Vec::new();
    let mut out: Vec<Game> = wingames::load_all().iter().map(from_wingame).collect();
    out.extend(crate::android::scan());
    out.extend(crate::consoles::Console::ALL.into_iter().flat_map(|c| c.scan()));
    out.extend(crate::extras::scan());
    out.extend(launchers_games(shown, &mut todo));
    fetch_art(todo);
    let had: HashMap<String, PathBuf> = {
        let mut all = out.clone();
        or_last("icons", move || {
            crate::gameicon::fill_others(&mut all);
            all.into_iter().filter_map(|g| Some((g.id, g.icon?))).collect()
        })
    };
    out.iter_mut().filter(|g| g.icon.is_none()).for_each(|g| g.icon = had.get(&g.id).cloned());
    out
}

/// What this finds on whatever disks it has to look at. If one keeps it waiting for too long, that is what it found the last
/// time, until it has come back: then the library is read again.
fn or_last<T: Clone + Default + Send + 'static>(what: &'static str, find: impl FnOnce() -> T + Send + 'static) -> T {
    // (what was found, and whether it is being looked for)
    type Last = HashMap<&'static str, (Option<Box<dyn std::any::Any + Send>>, bool)>;
    static LAST: OnceLock<Mutex<Last>> = OnceLock::new();
    if !crate::playable::is_followed() {
        return find();
    }
    let all = || LAST.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let last = move || all().get(what).and_then(|l| l.0.as_ref()?.downcast_ref::<T>().cloned()).unwrap_or_default();
    if std::mem::replace(&mut all().entry(what).or_default().1, true) {
        return last();
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name(what.into()).spawn(move || {
        // (a damaged file must not leave it waited for)
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(find)).unwrap_or_else(|_| last());
        all().insert(what, (Some(Box::new(found)), false));
        if tx.send(()).is_err() {
            crate::playable::news();
        }
    });
    let _ = rx.recv_timeout(crate::reach::patience());
    last()
}

/// The other launchers' games alone, with no picture fetched.
pub fn scan_launchers(shown: &[String]) -> Vec<Game> {
    launchers_games(shown, &mut Vec::new())
}

fn launchers_games(shown: &[String], todo: &mut Vec<(String, PathBuf)>) -> Vec<Game> {
    let on = |s: Source| shown.iter().any(|o| o == s.key());
    let mut out = Vec::new();
    if on(Source::Steam) { out.extend(or_last("steam", scan_steam)) }
    if on(Source::Lutris) { out.extend(or_last("lutris", scan_lutris)) }
    if on(Source::Heroic) {
        let (games, art) = or_last("heroic", || {
            let mut art = Vec::new();
            (scan_heroic(&mut art), art)
        });
        out.extend(games);
        todo.extend(art);
    }
    if on(Source::Bottles) { out.extend(or_last("bottles", scan_bottles)) }
    out
}

/// How many games each launcher has installed here, for those with any (the first start's choice of what to show).
pub fn launcher_counts() -> Vec<(Source, usize)> {
    let mut todo = Vec::new();
    [(Source::Steam, scan_steam()), (Source::Lutris, scan_lutris()), (Source::Heroic, scan_heroic(&mut todo)), (Source::Bottles, scan_bottles())]
        .into_iter().map(|(s, g)| (s, g.len())).filter(|x| x.1 > 0).collect()
}

/// One game by its id (for `--run`), whether or not its launcher is shown in the library.
pub fn find(id: &str) -> Option<Game> {
    let mut todo = Vec::new();
    let list = match source_of(id)? {
        Source::Windows => return wingames::load(id.strip_prefix("win:")?).map(|g| from_wingame(&g)),
        Source::Android => crate::android::scan(),
        s if crate::consoles::Console::of(s).is_some() => crate::consoles::Console::of(s)?.scan().into_iter().chain(crate::extras::scan()).collect(),
        Source::Steam => scan_steam(),
        Source::Lutris => scan_lutris(),
        Source::Heroic => scan_heroic(&mut todo),
        Source::Bottles => scan_bottles(),
        _ => return None,
    };
    list.into_iter().find(|g| g.id == id)
}

/// The game as a library entry.
pub fn to_app(g: &Game) -> App {
    App {
        name: g.id.clone(),
        display_name: Some(g.title.clone()),
        version: g.version.clone(),
        publisher: Some(crate::i18n::tr(g.label()).to_string()),
        icon: g.icon.clone(),
        square_image: g.cover.clone(),
        cover: g.cover.clone(),
        wide_image: g.wide.clone(),
        source: g.dir.clone(),
        prefix: g.prefix.clone().unwrap_or_default(),
        own_prefix: g.prefix.is_some(),
        launcher: Some(launcher_file(&g.id)).filter(|f| f.is_file()),
        other: Some(Box::new(g.clone())),
        known: g.known.clone(),
        ..Default::default()
    }
}

/// Two editions of a game that are called the same, as the discs of two languages are: what is in brackets in the names of their
/// files or folders tells them apart. `named`: the player gave it its name.
pub fn tell_apart(all: &mut [App], named: impl Fn(&App) -> bool) {
    tell_apart_by(all, named, |a| match a.other.as_ref()? {
        g if g.source == Source::Windows => wingames::load(g.native_id()).map(|g| g.exe),
        g => crate::consoles::Console::of(g.source).and_then(|c| c.known(g.native_id())).map(|k| k.path),
    })
}

fn tell_apart_by(all: &mut [App], named: impl Fn(&App) -> bool, file: impl Fn(&App) -> Option<PathBuf>) {
    let mut same: std::collections::BTreeMap<(String, String), Vec<usize>> = Default::default();
    for (i, a) in all.iter().enumerate() {
        if let Some(g) = a.other.as_ref().filter(|g| g.is_own() && g.extras.is_empty() && !named(a)) {
            same.entry((g.source.key().to_string(), a.title().to_lowercase())).or_default().push(i);
        }
    }
    for its in same.into_values().filter(|s| s.len() > 1) {
        let marks: Vec<String> = its.iter().map(|i| file(&all[*i]).map(|p| edition(&p)).unwrap_or_default()).collect();
        if marks.iter().all(|m| *m == marks[0]) {
            continue;
        }
        for (i, mark) in its.into_iter().zip(marks).filter(|(_, m)| !m.is_empty()) {
            let title = all[i].title();
            if !title.ends_with(&mark) {
                all[i].display_name = Some(format!("{title} {mark}"));
            }
        }
    }
}

/// What is in brackets at the end of a file's name, or of the folder it is in: "(German)".
fn edition(p: &Path) -> String {
    let of = |name: String| name.strip_prefix(&wingames::title_from_folder(Path::new(&name))).map(|m| m.trim().to_string()).unwrap_or_default();
    let stem = p.file_stem().map(|n| n.to_string_lossy().to_string());
    let folders = p.ancestors().skip(1).take(2).filter_map(|d| d.file_name()).map(|n| n.to_string_lossy().to_string());
    stem.into_iter().chain(folders).map(of).find(|m| !m.is_empty()).unwrap_or_default()
}

// ----------------------------------------------------------------------------------------------------------- launchers

pub fn launcher_file(id: &str) -> PathBuf {
    paths::applications().join(format!("pogue-{}.desktop", util::slug(id)))
}

/// What Wine calls a Windows game's window: its program, in small letters. The desktop shows the game's name and picture with the
/// window by it, so there is none when another game's program is called the same.
fn window_class(id: &str) -> Option<String> {
    let class = |g: &wingames::WinGame| Some(g.exe.file_name()?.to_str()?.to_lowercase()).filter(|n| n.ends_with(".exe"));
    // (Android's windows are named by the game's package)
    if let Some(package) = id.strip_prefix("android:") {
        return Some(format!("waydroid.{package}")).filter(|c| !c.contains(char::is_control));
    }
    let id = id.strip_prefix("win:")?;
    let own = class(&wingames::load(id)?)?;
    // (as written: what is looked at is the program's name, which a folder that is gone doesn't change)
    (!wingames::as_written(wingames::load_all).iter().any(|g| g.id != id && class(g).as_ref() == Some(&own))).then_some(own)
}

/// A menu entry that starts the game through `pogue --run`, so its play time counts.
pub fn write_launcher(id: &str, title: &str, icon: Option<&Path>) -> Result<(), String> {
    let exe = crate::selfinstall::exec_quote(&paths::launcher_exe().to_string_lossy());
    let entry = format!("[Desktop Entry]\nType=Application\nName={}\nExec={exe} --run {}\nIcon={}\nTerminal=false\nCategories=Game;\n\
                         Comment=Played with Pogue\n{}",
                        title.replace(char::is_control, " "), crate::selfinstall::exec_quote(id), crate::covericon::or_own(icon, id, title).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| "applications-games".into()),
                        window_class(id).map(|c| format!("StartupWMClass={c}\n")).unwrap_or_default());
    let file = launcher_file(id);
    util::write_atomic(&file, entry.as_bytes()).map_err(|e| e.to_string())?;
    may_start_it(&file);
    remove_window_entry(id);
    let _ = util::reap(Command::new("update-desktop-database").arg(paths::applications()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn());
    Ok(())
}

/// A game's entry in the menu shows this picture from now on, if it has one.
pub fn launcher_icon(id: &str, icon: &Path) {
    let file = launcher_file(id);
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    let line = format!("Icon={}", icon.display());
    let new: Vec<&str> = text.lines().map(|l| if l.starts_with("Icon=") { line.as_str() } else { l }).collect();
    let _ = util::write_if_changed(&file, (new.join("\n") + "\n").as_bytes());
    may_start_it(&file);
}

/// An entry made when a game had no picture, with the icon made for it.
pub(crate) fn with_picture(text: &str) -> Option<String> {
    let value = |k: &str| text.lines().find_map(|l| l.strip_prefix(k));
    let id = value("Exec=")?.split_once(" --run ")?.1.trim().trim_matches('"').to_string();
    let icon = (value("Icon=")? == "applications-games").then(|| crate::covericon::of_id(&id, value("Name=").unwrap_or_default()))??;
    Some(text.replacen("Icon=applications-games", &format!("Icon={}", icon.display()), 1))
}

/// A copy of an entry that is put on the desktop starts without the desktop asking whether to trust it: Plasma goes by this.
pub(crate) fn may_start_it(file: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755));
}

pub fn remove_launcher(id: &str) {
    let _ = std::fs::remove_file(launcher_file(id));
    remove_window_entry(id);
}

pub fn remove_window_entry(id: &str) {
    let _ = std::fs::remove_file(window_entry(id));
}

/// The entry of a game that isn't in the menu: desktops take a window's name and picture from one.
fn window_entry(id: &str) -> PathBuf {
    paths::applications().join(format!("pogue-window-{}.desktop", util::slug(id)))
}

/// What the desktop is to know a game's window by: its entry in the menu, or else one that no menu shows, made here.
pub fn window_id(id: &str, title: &str, icon: Option<&Path>) -> Option<String> {
    let mut file = launcher_file(id);
    if !file.is_file() {
        file = window_entry(id);
        let exe = crate::selfinstall::exec_quote(&paths::launcher_exe().to_string_lossy());
        let icon = crate::covericon::or_own(icon, id, title).unwrap_or_else(crate::selfinstall::icon_file);
        let entry = format!("[Desktop Entry]\nType=Application\nName={}\nExec={exe} --run {}\nIcon={}\nTerminal=false\nNoDisplay=true\n{}",
                            title.replace(char::is_control, " "), crate::selfinstall::exec_quote(id), icon.display(),
                            window_class(id).map(|c| format!("StartupWMClass={c}\n")).unwrap_or_default());
        util::write_if_changed(&file, entry.as_bytes()).ok()?;
    }
    Some(file.file_stem()?.to_string_lossy().to_string())
}

/// Run a launcher's command (to uninstall a game in it, or show its window), detached.
pub fn spawn_detached(argv: &[String]) -> Result<(), String> {
    let (first, rest) = argv.split_first().ok_or(t!("nothing to run"))?;
    util::desktop_env(&mut Command::new(first)).args(rest).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .process_group(0).spawn().map_or_else(Err, |c| util::reap(Ok(c))).map_err(|e| t!("couldn't run {program}: {e}", program = first, e))
}

// ---------------------------------------------------------------------------------------------------------------- run

/// How long a launcher may take to start its game (Steam may update it first).
const START_WAIT: u64 = 600;

/// A launcher starts its games itself, so nothing limits what they reach: with a limit in Settings only those start that the player
/// let start all the same.
pub fn may_start(g: &Game, s: &crate::settings::Settings) -> bool {
    s.games_net == crate::netlimit::Net::Internet || s.net_anyway.contains(&g.id)
}

pub fn not_limited(g: &Game, net: crate::netlimit::Net) -> String {
    t!("{launcher} starts this game itself, so Pogue can't limit what it reaches in the network. In Settings, games are limited to: {limit}.",
       launcher = crate::i18n::tr(g.source.label()), limit = crate::i18n::tr(net.label()))
}

/// The `--run` mode's work for a launcher's game: ask the launcher to start it, then follow the game's processes until
/// they have all closed, and record the time.
pub fn run(g: &Game) -> play::Outcome {
    let session = match play::begin(&g.id, &g.title) {
        Ok(s) => s,
        Err(o) => return o,
    };
    let settings = crate::settings::Settings::load();
    if !may_start(g, &settings) {
        return session.failed(1, format!("{} {}", not_limited(g, settings.games_net), t!("In its options in Pogue you can let it start all the same.")), None);
    }
    let (log, file) = play::new_log(&g.id);
    let Some((first, rest)) = g.launch.split_first() else {
        session.abandon();
        return play::Outcome { exit: 1, seconds: 0, stopped: false, log: None, crash: None, error: Some(t!("nothing starts it").into()) };
    };
    let mut cmd = Command::new(first);
    util::desktop_env(&mut cmd).args(rest).stdin(Stdio::null()).process_group(0);
    // Steam's client stays running when it was started for the game: its own log is its own business
    match file.filter(|_| g.source != Source::Steam).and_then(|f| Some((f.try_clone().ok()?, f))) {
        Some((a, b)) => { cmd.stdout(a).stderr(b); }
        None => { cmd.stdout(Stdio::null()).stderr(Stdio::null()); }
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return session.failed(127, t!("couldn't start {launcher}: {e}", launcher = crate::i18n::tr(g.source.label()), e), Some(log)),
    };
    session.started(child.id() as i32, None, None);
    let started = std::time::Instant::now();
    let mut seen = false;
    let mut quiet = 0;
    let mut launcher_exit: Option<i32> = None;
    let mut stopped = false;
    loop {
        if launcher_exit.is_none() {
            if let Ok(Some(s)) = child.try_wait() {
                launcher_exit = Some(s.code().unwrap_or(-1));
            }
        }
        let procs = procs::scan();
        let pids = g.matcher.find(&procs);
        if play::stop_requested() && !stopped {
            stopped = true;
            // its windows are asked to close first, so that it can save
            let mut closing = play::Closing::default();
            // (all processes are read only every third time round: gone twice in a row is over)
            let (mut gone, mut round) = (0, 0);
            while !closing.end_now(&session, || crate::focus::ask_to_close(|p| pids.contains(&p))) && gone < 2 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                round += 1;
                if round % 3 == 0 {
                    gone = if g.matcher.find(&procs::scan()).is_empty() { gone + 1 } else { 0 };
                }
            }
            if !closing.ended() {
                break;
            }
            let pids = g.matcher.find(&procs::scan());
            procs::signal(&pids, libc::SIGTERM);
            if launcher_exit.is_none() && g.source != Source::Steam {
                unsafe { libc::kill(-(child.id() as i32), libc::SIGTERM) };
            }
            // (three seconds to end by themselves; over when they have been gone for two looks in a row. One still being
            // started may come in that time)
            let (asked, mut gone) = (std::time::Instant::now(), 0);
            while (pids.is_empty() || gone < 2) && asked.elapsed() < std::time::Duration::from_secs(3) {
                std::thread::sleep(std::time::Duration::from_millis(300));
                gone = if g.matcher.find(&procs::scan()).is_empty() { gone + 1 } else { 0 };
            }
            let procs = procs::scan();
            // (the prefix's own wineserver, found while what names it still runs)
            let servers: Vec<_> = g.matcher.prefixes(&procs).into_iter().map(|p| (procs::wineserver_of(&procs, &p).unwrap_or_else(|| "wineserver".into()), p)).collect();
            procs::signal(&g.matcher.find(&procs), libc::SIGKILL);
            for (server, p) in servers {
                let _ = Command::new(server).arg("-k").env("WINEPREFIX", p).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
            }
            break;
        }
        if !pids.is_empty() {
            seen = true;
            quiet = 0;
        } else if seen {
            // closed: but a game that restarts itself (a launcher into the game) is gone for a moment
            quiet += 1;
            if quiet >= 4 {
                break;
            }
        } else {
            let waited = started.elapsed().as_secs();
            // the launcher gave up, or the game never showed
            if let Some(rc) = launcher_exit.filter(|rc| *rc != 0 && g.source != Source::Steam) {
                if waited > 3 {
                    let _ = rc;
                    break;
                }
            }
            if waited > START_WAIT || (launcher_exit.is_some() && g.source != Source::Steam && waited > 120) {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    if !seen && !stopped {
        let why = match launcher_exit {
            Some(rc) if rc != 0 => t!("{launcher} couldn't start it (exit status {rc}): its output is in the log",
                                      launcher = crate::i18n::tr(g.source.label()), rc),
            _ => t!("{launcher} didn't start it, or it closed at once", launcher = crate::i18n::tr(g.source.label())),
        };
        return session.failed(launcher_exit.unwrap_or(1).max(1), why, Some(log));
    }
    session.finish(0, stopped, Some(log), None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_from_before_gets_the_icon_made_for_its_game() {
        let old = "[Desktop Entry]\nName=Kites\nExec=\"/opt/pogue\" --run \"psp:no-such-game\"\nIcon=applications-games\nTerminal=false\n";
        let new = with_picture(old).unwrap();
        assert!(new.contains("/covers/ppsspp-5a622a.png\n") && new.ends_with("Terminal=false\n"), "{new}");
        assert_eq!(with_picture(&new), None);
        assert_eq!(with_picture("[Desktop Entry]\nExec=/opt/pogue\nIcon=applications-games\n"), None);
    }

    #[test]
    fn a_games_window_is_known_by_its_entry() {
        let (id, icon) = ("psx:window-entry-test", std::env::temp_dir());
        let name = window_id(id, "Harbour\nLights", Some(&icon)).unwrap();
        assert_eq!(name, "pogue-window-psx-window-entry-test");
        let file = paths::applications().join(format!("{name}.desktop"));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\nName=Harbour Lights\n") && text.contains("\nNoDisplay=true\n") && text.contains(" --run "), "{text}");
        remove_launcher(id);
        assert!(!file.exists());
    }

    #[test]
    fn two_editions_are_told_apart() {
        let game = |id: &str, source, title: &str| to_app(&Game { id: id.into(), source, title: title.into(), icon: None, cover: None, wide: None, dir: None, prefix: None, launch: vec![], uninstall: None,
            open_launcher: None, matcher: Default::default(), kind: None, system: None, known: None, version: None, extras: vec![] });
        let mut all = vec![game("win:a", Source::Windows, "Kites"), game("win:b", Source::Windows, "Kites"), game("win:c", Source::Windows, "Boats"), game("win:d", Source::Windows, "Boats"),
                           game("win:e", Source::Windows, "Ponds"), game("win:f", Source::Windows, "Ponds"), game("win:g", Source::Windows, "Hills")];
        let at = |a: &App| Some(PathBuf::from(match a.name.as_str() {
            "win:a" => "/g/Kites (German)/kites.exe",
            "win:b" => "/g/Kites (1999)(French)/bin/kites.exe",
            "win:c" => "/g/Boats/boats.exe",
            "win:d" => "/g/Boats [v2]/boats.exe",
            "win:g" => "/g/Hills (German)/hills.exe",
            _ => "/g/x/ponds.exe",
        }));
        tell_apart_by(&mut all, |_| false, at);
        assert_eq!(all.iter().map(App::title).collect::<Vec<_>>(), ["Kites (German)", "Kites (1999)(French)", "Boats", "Boats [v2]", "Ponds", "Ponds", "Hills"]);
        // one that the player named is left alone, and then the other needs nothing
        let mut all = vec![game("win:a", Source::Windows, "Kites"), game("win:b", Source::Windows, "Kites")];
        tell_apart_by(&mut all, |a| a.name == "win:a", at);
        assert_eq!(all[1].title(), "Kites");
    }

    #[test]
    fn steam_vdf() {
        let y = vdf("\"AppState\"\n{\n\t\"appid\"\t\t\"13210\"\n\t\"name\"\t\t\"Unreal Tournament 3: Black Edition\"\n\t\"StateFlags\"\t\t\"4\"\n\
                     \t\"installdir\"\t\t\"Unreal Tournament 3\"\n\t\"InstalledDepots\"\n\t{\n\t\t\"13211\"\n\t\t{\n\t\t\t\"manifest\"\t\t\"1\"\n\t\t}\n\t}\n\
                     \t\"UserConfig\" { \"language\" \"english\" } // a comment\n}\n");
        let st = vget(&y, "appstate").unwrap();
        assert_eq!(vget(st, "name").and_then(Yaml::str), Some("Unreal Tournament 3: Black Edition"));
        assert_eq!(vget(st, "installdir").and_then(Yaml::str), Some("Unreal Tournament 3"));
        assert_eq!(st.path(&["UserConfig", "language"]).and_then(Yaml::str), Some("english"));
        assert_eq!(st.path(&["InstalledDepots", "13211", "manifest"]).and_then(Yaml::str), Some("1"));
    }

    #[test]
    fn tools() {
        assert!(steam_tool("1493710", "Proton Experimental"));
        assert!(steam_tool("1070560", "Steam Linux Runtime 1.0 (scout)"));
        assert!(!steam_tool("13210", "Unreal Tournament 3: Black Edition"));
    }

    #[test]
    fn sources() {
        assert_eq!(source_of("steam:13210"), Some(Source::Steam));
        assert_eq!(source_of("heroic:legendary:Fortnite"), Some(Source::Heroic));
        assert_eq!(source_of("Microsoft.HoganThreshold"), None);
    }
}
