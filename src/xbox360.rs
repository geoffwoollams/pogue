//! Xbox 360 games (disc images, game folders and packages), run by xenia-pogue: one program that shows only the game's
//! window. Pogue downloads it ahead of time (ui/ready.rs).
//!
//! What it needs is listed in `downloads_xenia.txt` in xenia-pogue's repository (downloads.rs reads it):
//! - `runtime`: the program itself, unpacked into `runtime/` in Pogue's Xbox 360 folder;
//! - `patches`: the game patches xenia's community keeps (a higher frame rate, no motion blur ...), from their own
//!   repository; games play without them too.
//!
//! Games stay where they are: Pogue keeps a list of them (`games.json`), with the name and picture the game itself has.
use crate::downloads::{entry, fetch, free_space, parse, Entry, Installed};
use crate::jobs::Ctx;
use crate::others::{Game, Source};
use crate::{github, paths, play, util};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const LIST_URL: &str = "https://raw.githubusercontent.com/geoffwoollams/xenia-pogue/master/downloads_xenia.txt";
const LIST_FILE: &str = "downloads_xenia.txt";
/// For testing: another list (a file or an address), whose own sources may be files and plain http.
const LIST_VAR: &str = "POGUE_TEST_XBOX360_LIST";
const RUNTIME: &str = "runtime";
const PATCHES: &str = "patches";
/// Room for the downloads and what is unpacked from them.
const ROOM: u64 = 200_000_000;
/// What stops a game that doesn't close.
const STOP_WAIT: Duration = Duration::from_secs(8);
/// How many players a console has.
pub const PLAYERS: u8 = 4;
/// The keyboard among the controllers.
pub const KEYBOARD: &str = "keyboard";

// -------------------------------------------------------------------------------------------------------------- places

fn dir() -> PathBuf {
    paths::gui_data().join("xbox360")
}
fn binary() -> PathBuf {
    dir().join("runtime").join("xenia-pogue")
}
/// The runner's own files: saves, profiles, shaders, patches and its log.
fn data() -> PathBuf {
    dir().join("data")
}
fn cache() -> PathBuf {
    paths::gui_cache().join("xbox360")
}

pub fn installed() -> bool {
    binary().is_file() && Installed::load(dir()).ready
}

/// The runner's version, for reports.
pub fn version() -> Option<String> {
    Installed::load(dir()).parts.get(RUNTIME).map(|p| p.version.clone())
}

// ------------------------------------------------------------------------------------------------ what is a game's file

/// An Xbox 360 game, or a folder with some in it. Read from the files themselves, as an .iso may be anything.
pub fn is_game(p: &Path) -> bool {
    // (a package's own data, in a folder beside it, isn't one)
    if p.is_dir() { !p.extension().is_some_and(|e| e == "data") && has_games(p, 6, &mut 4000) } else { is_game_file(p) }
}

fn is_game_file(p: &Path) -> bool {
    let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    name == "default.xex" || is_package(p) || (name.ends_with(".iso") && is_disc(p))
}

/// `left`: how many more files and folders are looked at.
fn has_games(dir: &Path, depth: u32, left: &mut u32) -> bool {
    let mut folders = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if *left == 0 {
            return false;
        }
        *left -= 1;
        let (path, name) = (e.path(), e.file_name().to_string_lossy().to_lowercase());
        match e.file_type() {
            // (a package's own data)
            Ok(t) if t.is_dir() => if depth > 0 && !name.ends_with(".data") { folders.push(path) },
            Ok(_) if is_game_file(&path) => return true,
            _ => {}
        }
    }
    folders.iter().any(|f| has_games(f, depth - 1, left))
}

/// A package of the console's own: signed by a console, by Xbox Live or by Microsoft.
fn is_package(p: &Path) -> bool {
    // (they have no extension: only those files are opened)
    let mut magic = [0u8; 4];
    p.extension().is_none() && std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut magic)).is_ok() && matches!(&magic, b"CON " | b"LIVE" | b"PIRS")
}

/// A disc image with the console's file system, which starts at one of these places.
fn is_disc(p: &Path) -> bool {
    const MAGIC: &[u8; 20] = b"MICROSOFT*XBOX*MEDIA";
    let Ok(mut f) = std::fs::File::open(p) else { return false };
    [0u64, 0xFB20, 0x20600, 0x2080000, 0xFD90000].into_iter().any(|at| {
        let mut found = [0u8; 20];
        f.seek(SeekFrom::Start(at + 0x10000)).and_then(|_| f.read_exact(&mut found)).is_ok() && &found == MAGIC
    })
}

// ---------------------------------------------------------------------------------------------------------- downloading

fn test_list() -> Option<String> {
    std::env::var(LIST_VAR).ok().filter(|v| !v.is_empty())
}

fn read_list(text: &str) -> Vec<Entry> {
    parse(text, crate::selfinstall::VERSION, test_list().is_some())
}

/// The list as it is online now.
fn online_list() -> Result<Vec<Entry>, String> {
    let at = test_list();
    let text = match &at {
        Some(p) if !p.contains("://") => std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?,
        _ => github::fetch_text(at.as_deref().unwrap_or(LIST_URL))?,
    };
    let list = read_list(&text);
    entry(&list, RUNTIME)?;
    Ok(list)
}

/// The list the offline installer left, if its files are there (or in place) too.
fn offline_list() -> Option<Vec<Entry>> {
    let list = read_list(&std::fs::read_to_string(cache().join(LIST_FILE)).ok()?);
    let have = Installed::load(dir());
    entry(&list, RUNTIME).ok()?;
    list.iter().all(|e| have.has(e) || cache().join(&e.sha256).is_file()).then_some(list)
}

/// About how much is downloaded for Xbox 360 games (nothing, when the offline installer left it here).
pub fn download_size() -> u64 {
    if offline_list().is_some() { 0 } else { about_size(RUNTIME) + about_size(PATCHES) }
}

fn about_size(name: &str) -> u64 {
    match name {
        RUNTIME => 7_000_000,
        _ => 340_000,
    }
}

/// Download and put in place what Xbox 360 games need, or what is newer than what's here.
pub fn set_up(ctx: &Ctx) -> Result<String, String> {
    let first = !installed();
    ctx.step(t!("Looking for what to download"));
    if first && free_space(&dir()).is_some_and(|f| f < ROOM) {
        return Err(t!("there isn't enough room in {folder}: Xbox 360 games need {size} free to set up", folder = dir().display(), size = util::human_size(ROOM)));
    }
    let list = match if first { offline_list() } else { None } {
        Some(l) => l,
        None => online_list().map_err(|e| t!("couldn't get the list of downloads: {e}", e))?,
    };
    let mut have = Installed::load(dir());
    if !binary().is_file() {
        have.parts.remove(RUNTIME);
    }
    let todo: Vec<&Entry> = [RUNTIME, PATCHES].iter().filter_map(|n| entry(&list, n).ok()).filter(|e| !have.has(e)).collect();
    let all = todo.iter().map(|e| about_size(&e.name)).sum::<u64>().max(1);
    let mut done = 0;
    for e in todo {
        ctx.step(t!("Downloading ({size})", size = util::human_size(all)));
        let size = about_size(&e.name);
        let got = fetch(ctx, e, &cache(), test_list().is_some(), &mut |n| ctx.progress(Some(((done + n.min(size)) as f32 / all as f32).min(1.0))))
            .and_then(|f| {
                if e.name == RUNTIME { put(&f, &dir().join("runtime"), "xenia-pogue", 0)? } else { put(&f, &data().join("patches"), "", 2)? }
                let _ = std::fs::remove_file(f);
                have.set(e)
            });
        match got {
            // games play without the patches, which come from somebody else's repository
            Err(why) if e.name == PATCHES && !ctx.cancelled() => ctx.warning(why),
            other => other?,
        }
        done += size;
    }
    if !have.ready {
        have.ready = true;
        have.save()?;
    }
    Ok(if first { t!("Xbox 360 games are ready to be added").into() } else { t!("What Xbox 360 games run on is up to date").into() })
}

/// Whether something newer than what is in place is out.
pub fn outdated() -> Result<bool, String> {
    let have = Installed::load(dir());
    Ok(online_list()?.iter().any(|e| !have.has(e)))
}

/// Unpack an archive over the folder `to`, without the first `strip` folders of its paths; `program` must be in it. A game
/// that is running keeps the files it has open.
fn put(archive: &Path, to: &Path, program: &str, strip: u32) -> Result<(), String> {
    let beside = |what: &str| to.with_file_name(format!(".{}.{what}.{}", to.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    let (new, old) = (beside("new"), beside("old"));
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(|e| format!("{}: {e}", new.display()))?;
    let r = (|| {
        let mut tar = Command::new("tar");
        tar.arg("-xf").arg(archive).arg("-C").arg(&new).args(["--no-same-owner", &format!("--strip-components={strip}")]);
        if strip > 0 {
            // of a whole repository, only its folder of patches
            tar.args(["--wildcards", "*/patches/*.patch.toml"]);
        }
        let out = tar.stdin(Stdio::null()).output().map_err(|e| t!("couldn't start {command}: {error}", command = "tar", error = e))?;
        if !out.status.success() || !(program.is_empty() || util::is_executable(&new.join(program))) {
            return Err(t!("couldn't unpack {file}: {e}", file = archive.display(), e = String::from_utf8_lossy(&out.stderr).trim()));
        }
        if to.exists() {
            std::fs::rename(to, &old).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&new, to).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_dir_all(&new);
    let _ = std::fs::remove_dir_all(&old);
    r
}

// ------------------------------------------------------------------------------------------------------------- calling

fn command() -> Command {
    let mut c = Command::new(binary());
    util::restore_env(&mut c).env("XENIA_POGUE_DATA", data());
    c
}

/// The runner's last message, for the player: what it says of itself after its name.
fn last_message(stderr: &str) -> String {
    let line = stderr.lines().rev().find_map(|l| l.trim().strip_prefix("xenia-pogue: ")).unwrap_or("");
    if let Some(n) = line.strip_prefix("disc ").and_then(|l| l.strip_suffix(" of the game is missing")) {
        return t!("it asks for disc {n}, which isn't in the library: add it to this game by dropping it on Pogue", n);
    }
    match line {
        "the game crashed" => t!("the game crashed").into(),
        "the game could not be started" => t!("the game couldn't be started: its files may be damaged or incomplete").into(),
        "the game's files are missing" => t!("its files aren't where they were").into(),
        "the graphics card or the sound could not be used" => t!("the graphics card can't run it: Xbox 360 games need Vulkan").into(),
        "" => t!("it gave no reason").into(),
        other => other.to_string(),
    }
}

/// What the runner printed (JSON).
fn ask<T: serde::de::DeserializeOwned>(cmd: &mut Command) -> Result<T, String> {
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| t!("couldn't start {command}: {error}", command = binary().display(), error = e))?;
    if !out.status.success() {
        return Err(last_message(&String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("xenia-pogue: {e}")) // not translated: a program's name and the error
}

// ----------------------------------------------------------------------------------------------------------- the games

/// A game as the runner describes it, and as Pogue keeps it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(default)]
struct Known {
    path: PathBuf,
    name: String,
    title_id: String,
    /// The program's own checksum, which patches go by.
    hash: String,
    icon: Option<PathBuf>,
    /// Every disc of a game on several.
    discs: Vec<PathBuf>,
}

fn games_file() -> PathBuf {
    dir().join("games.json")
}

fn load() -> BTreeMap<String, Known> {
    std::fs::read(games_file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

fn save(all: &BTreeMap<String, Known>) -> Result<(), String> {
    write_json(&games_file(), all)
}

fn write_json(file: &Path, what: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(what).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir()).and_then(|_| util::write_atomic(file, &json)).map_err(|e| format!("{}: {e}", file.display()))
}

/// What Pogue calls it: the console's own number for the game.
fn key(k: &Known) -> String {
    let id = k.title_id.to_lowercase();
    if id.len() == 8 && id.chars().all(|c| c.is_ascii_hexdigit()) && id != "00000000" { id } else { util::slug(&k.name) }
}

fn to_game(id: &str, k: &Known) -> Game {
    Game {
        id: format!("{}:{id}", Source::Xbox360.key()),
        source: Source::Xbox360,
        title: k.name.clone(),
        icon: k.icon.clone().filter(|i| i.is_file()),
        cover: None,
        wide: None,
        dir: k.path.parent().map(Path::to_path_buf),
        prefix: None,
        launch: Vec::new(),
        uninstall: None,
        open_launcher: None,
        matcher: Default::default(),
        kind: None,
        known: None,
        version: None,
    }
}

pub fn scan() -> Vec<Game> {
    load().iter().map(|(id, k)| to_game(id, k)).collect()
}

/// How much room a game's files take.
pub fn size(id: &str) -> Option<u64> {
    let k = load().remove(id)?;
    let of = |p: &PathBuf| -> u64 {
        if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("default.xex")) {
            return crate::saves::size_and_newest(p.parent().unwrap_or(p)).0;
        }
        // (a package's data is in a folder beside it)
        let mut data = p.clone().into_os_string();
        data.push(".data");
        p.metadata().map(|m| m.len()).unwrap_or(0) + crate::saves::size_and_newest(Path::new(&data)).0
    };
    Some(if k.discs.is_empty() { of(&k.path) } else { k.discs.iter().map(of).sum() }).filter(|s| *s > 0)
}

/// Add the games at these places (each an image, a package or a folder of them) to the library.
pub fn add(ctx: &Ctx, places: &[PathBuf], launcher: bool) -> Result<String, String> {
    let (mut added, mut failed): (Vec<Game>, Vec<String>) = (Vec::new(), Vec::new());
    for (i, p) in places.iter().enumerate() {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
        ctx.step(t!("Looking at {name}", name));
        ctx.progress((places.len() > 1).then(|| i as f32 / places.len() as f32));
        let place = p.canonicalize().unwrap_or_else(|_| p.clone());
        let found: Vec<Known> = match ask(command().arg("info").arg(&place).arg("--icons").arg(dir().join("icons"))) {
            Ok(f) => f,
            Err(e) => {
                failed.push(t!("{name}: {message}", name, message = e));
                continue;
            }
        };
        if found.is_empty() {
            failed.push(t!("{name}: {message}", name, message = t!("no Xbox 360 game was found in it")));
        }
        let mut all = load();
        for mut k in found {
            if k.name.trim().is_empty() {
                k.name = name.clone();
            }
            let id = key(&k);
            // the discs of one game, dropped one by one
            if let Some(before) = all.get(&id).filter(|b| b.path != k.path && b.path.is_file() && b.hash != k.hash) {
                let mut discs = if before.discs.is_empty() { vec![before.path.clone()] } else { before.discs.clone() };
                discs.extend(if k.discs.is_empty() { vec![k.path.clone()] } else { k.discs.clone() }.into_iter().filter(|d| !before.discs.contains(d)));
                k = Known { discs, ..before.clone() };
            }
            added.retain(|g| g.id != to_game(&id, &k).id);
            added.push(to_game(&id, &k));
            all.insert(id, k);
        }
        save(&all)?;
        if ctx.cancelled() {
            break;
        }
    }
    for g in added.iter().filter(|_| launcher) {
        if let Err(e) = crate::others::write_launcher(&g.id, &g.title, g.icon.as_deref()) {
            ctx.warning(e);
        }
    }
    if let Some(g) = added.last() {
        ctx.ui(crate::jobs::UiEvent::RefreshApps { select: Some(g.id.clone()) });
    }
    match (added.as_slice(), failed.is_empty()) {
        ([], _) => Err(failed.join("\n")),
        (_, false) => {
            ctx.warning(failed.join("\n"));
            Ok(t!("Some games were added, but not all: {why}", why = failed.join("; ")))
        }
        ([one], _) => Ok(t!("{title} is in your library", title = one.title)),
        (more, _) => Ok(tn!(more.len(), "{n} game is in your library", "{n} games are in your library")),
    }
}

/// Take a game out of the library. Its files stay; its saves go if the player wants them to.
pub fn remove(id: &str, saves: bool) -> Result<(), String> {
    let mut all = load();
    let Some(k) = all.remove(id) else { return Ok(()) };
    save(&all)?;
    if let Some(i) = &k.icon {
        let _ = std::fs::remove_file(i);
    }
    let game = format!("{}:{id}", Source::Xbox360.key());
    crate::others::remove_launcher(&game);
    let _ = std::fs::remove_file(paths::play_dir().join(format!("{game}.json")));
    let mut options = Options::all();
    if options.remove(id).is_some() {
        Options::save_all(&options)?;
    }
    if saves && k.title_id.len() == 8 {
        // a folder for each player, with one for each game in it
        for player in std::fs::read_dir(data().join("content")).into_iter().flatten().flatten() {
            for game in std::fs::read_dir(player.path()).into_iter().flatten().flatten() {
                if game.file_name().to_string_lossy().eq_ignore_ascii_case(&k.title_id) {
                    std::fs::remove_dir_all(game.path()).map_err(|e| format!("{}: {e}", game.path().display()))?;
                }
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------------------- options

/// A patch made for this very build of a game.
#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Patch {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
}

/// The patches there are for a game, which the player turns on one by one.
pub fn patches(id: &str) -> Vec<Patch> {
    let Some(k) = load().remove(id) else { return Vec::new() };
    if !installed() || k.hash.is_empty() {
        return Vec::new();
    }
    ask(command().arg("patches").arg(&k.title_id).arg(&k.hash)).unwrap_or_default()
}

/// A game's options in the sidebar.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Options {
    /// The patches turned on, by name.
    pub patches: BTreeSet<String>,
    pub windowed: bool,
    /// Times the console's resolution (1280x720); 0: by the graphics card, which the runner decides.
    pub resolution: u8,
    /// Textures seen at an angle kept sharp (anisotropic filtering).
    pub sharp: bool,
    pub frame_rate: bool,
    pub vibration: bool,
    /// Arcade games that would start as a trial start as the full game.
    pub full_games: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { patches: BTreeSet::new(), windowed: false, resolution: 0, sharp: false, frame_rate: false, vibration: true, full_games: true }
    }
}

/// The highest `resolution`.
pub const MOST_RESOLUTION: u8 = 3;

impl Options {
    /// What changes the runner's own settings (the rest are the runner's options).
    fn settings(&self) -> Vec<String> {
        let mut s = Vec::new();
        if (1..=MOST_RESOLUTION).contains(&self.resolution) {
            s.extend(["x", "y"].map(|a| format!("draw_resolution_scale_{a}={}", self.resolution)));
        }
        for (on, setting) in [(self.sharp, "anisotropic_override=5"), (self.frame_rate, "fps_overlay=true"),
                              (!self.vibration, "vibration=false"), (self.full_games, "license_mask=1")] {
            if on {
                s.push(setting.to_string());
            }
        }
        s
    }

    fn file() -> PathBuf {
        dir().join("options.json")
    }
    fn all() -> BTreeMap<String, Options> {
        std::fs::read(Self::file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }
    fn save_all(all: &BTreeMap<String, Options>) -> Result<(), String> {
        write_json(&Self::file(), all)
    }
    pub fn load(id: &str) -> Options {
        Self::all().remove(id).unwrap_or_default()
    }
    pub fn save(&self, id: &str) -> Result<(), String> {
        let mut all = Self::all();
        if *self == Options::default() {
            all.remove(id);
        } else {
            all.insert(id.to_string(), self.clone());
        }
        Self::save_all(&all)
    }
}

// ------------------------------------------------------------------------------------------------------------- players

/// A controller plugged in now.
#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Controller {
    pub id: String,
    pub name: String,
}

pub fn controllers() -> Vec<Controller> {
    if !installed() {
        return Vec::new();
    }
    ask(command().arg("controllers")).unwrap_or_default()
}

/// Who plays with what, for every Xbox 360 game: a controller's id (or the keyboard) and its player, 1 to 4. What isn't
/// in it is player 1's.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct Players(BTreeMap<String, u8>);

impl Players {
    fn file() -> PathBuf {
        dir().join("players.json")
    }
    pub fn load() -> Players {
        std::fs::read(Self::file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }
    pub fn save(&self) -> Result<(), String> {
        write_json(&Self::file(), self)
    }
    pub fn of(&self, device: &str) -> u8 {
        self.0.get(device).copied().filter(|p| (1..=PLAYERS).contains(p)).unwrap_or(1)
    }
    pub fn give(&mut self, device: &str, player: u8) {
        if player == 1 {
            self.0.remove(device);
        } else {
            self.0.insert(device.to_string(), player);
        }
    }
    pub fn is_default(&self) -> bool {
        self.0.is_empty()
    }
    fn args(&self) -> Vec<String> {
        self.0.keys().flat_map(|d| ["--player".to_string(), format!("{d}={}", self.of(d))]).collect()
    }
}

// ------------------------------------------------------------------------------------------------------------- playing

/// `fullscreen`: started from a full screen library, so full screen whatever its own option says (as Windows games are).
fn launch_args(k: &Known, o: &Options, players: &Players, fullscreen: bool) -> Vec<std::ffi::OsString> {
    let mut a: Vec<std::ffi::OsString> = vec!["launch".into(), k.path.clone().into(), "--title".into(), k.name.clone().into()];
    for d in &k.discs {
        a.extend(["--disc".into(), d.into()]);
    }
    for p in &o.patches {
        a.extend(["--patch".into(), p.into()]);
    }
    for s in o.settings() {
        a.extend(["--set".into(), s.into()]);
    }
    a.extend(players.args().into_iter().map(Into::into));
    if o.windowed && !fullscreen {
        a.push("--windowed".into());
    }
    a
}

/// Play a game from `--run`.
pub fn run(g: &Game) -> play::Outcome {
    let session = match play::begin(&g.id, &g.title) {
        Ok(s) => s,
        Err(o) => return o,
    };
    let Some(k) = load().remove(g.native_id()) else {
        return session.failed(1, t!("it isn't in the library any more").into(), None);
    };
    if !installed() {
        return session.failed(1, t!("what Xbox 360 games run on isn't here: open Pogue and start it from there").into(), None);
    }
    if !k.path.exists() {
        return session.failed(1, t!("its files aren't where they were: {path}", path = k.path.display()), None);
    }
    let (log, file) = play::new_log(&g.id);
    let mut cmd = command();
    let fullscreen = std::env::var(play::FULLSCREEN_VAR).as_deref() == Ok("1");
    cmd.args(launch_args(&k, &Options::load(g.native_id()), &Players::load(), fullscreen)).stdin(Stdio::null()).process_group(0);
    match file.and_then(|f| Some((f.try_clone().ok()?, f))) {
        Some((a, b)) => { cmd.stdout(a).stderr(b); }
        None => { cmd.stdout(Stdio::null()).stderr(Stdio::null()); }
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return session.failed(127, t!("couldn't start {command}: {error}", command = binary().display(), error = e), Some(log)),
    };
    session.started(child.id() as i32, None, None);
    let mut stopping: Option<Instant> = None;
    let exit = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or(-1),
            Err(_) => break -1,
            Ok(None) => {}
        }
        match stopping {
            None if play::stop_requested() => {
                stopping = Some(Instant::now());
                unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
            }
            Some(t) if t.elapsed() > STOP_WAIT => {
                let _ = child.kill();
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let stopped = stopping.is_some();
    if exit != 0 && !stopped {
        let why = last_message(&std::fs::read_to_string(&log).unwrap_or_default());
        return session.failed(exit, why, Some(log));
    }
    session.finish(if stopped { 0 } else { exit }, stopped, Some(log), None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_are_told_by_their_files() {
        let t = std::env::temp_dir().join(format!("pogue-360-{}", std::process::id()));
        let god = t.join("WET/425307DB/00007000");
        std::fs::create_dir_all(god.join("F5D5.data")).unwrap();
        assert!(!is_game(&t));
        std::fs::write(god.join("F5D5.data/Data0000"), b"LIVE of something else").unwrap();
        assert!(!is_game(&t));
        std::fs::write(god.join("F5D5"), b"LIVE and the rest").unwrap();
        assert!(is_game(&t) && is_game(&god.join("F5D5")) && !is_game(&god.join("F5D5.data")));
        let iso = t.join("a.iso");
        std::fs::write(&iso, vec![0u8; 0x10100]).unwrap();
        assert!(!is_game(&iso));
        let mut disc = vec![0u8; 0x10100];
        disc[0x10000..0x10014].copy_from_slice(b"MICROSOFT*XBOX*MEDIA");
        std::fs::write(&iso, disc).unwrap();
        assert!(is_game(&iso));
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn who_plays_with_what() {
        let mut p = Players::default();
        assert_eq!((p.of("x"), p.args().len(), p.is_default()), (1, 0, true));
        p.give("0300#2", 2);
        p.give(KEYBOARD, 3);
        p.give(KEYBOARD, 1);
        assert_eq!(p.args(), ["--player", "0300#2=2"]);
        assert_eq!(serde_json::to_string(&p).unwrap(), r#"{"0300#2":2}"#);
        assert_eq!(serde_json::from_str::<Players>(r#"{"a":9}"#).unwrap().of("a"), 1);
    }

    #[test]
    fn a_game_as_the_runner_describes_it() {
        let k: Vec<Known> = serde_json::from_str(r#"[{"path":"/g/WET","name":"WET","title_id":"425307DB","media_id":"1","hash":"9A08","icon":null,"discs":[]}]"#).unwrap();
        assert_eq!(key(&k[0]), "425307db");
        let g = to_game(&key(&k[0]), &k[0]);
        assert_eq!((g.id.as_str(), g.native_id(), g.is_own()), ("xbox360:425307db", "425307db", true));
        let o = Options { patches: ["60 FPS".to_string()].into(), windowed: true, ..Default::default() };
        assert_eq!(launch_args(&k[0], &o, &Players::default(), false), ["launch", "/g/WET", "--title", "WET", "--patch", "60 FPS", "--set", "license_mask=1", "--windowed"]);
        assert_eq!(launch_args(&k[0], &o, &Players::default(), true).last().unwrap(), "license_mask=1");
        assert_eq!(Options::default().settings(), ["license_mask=1"]);
        assert!(serde_json::from_str::<Options>(r#"{"full_games":false}"#).unwrap().settings().is_empty());
        let o: Options = serde_json::from_str(r#"{"resolution":2,"sharp":true,"frame_rate":true,"vibration":false,"full_games":true}"#).unwrap();
        assert_eq!(o.settings(), ["draw_resolution_scale_x=2", "draw_resolution_scale_y=2", "anisotropic_override=5", "fps_overlay=true", "vibration=false", "license_mask=1"]);
        // options kept by a Pogue without these
        assert!(serde_json::from_str::<Options>(r#"{"windowed":true}"#).unwrap().vibration);
        assert_eq!(key(&Known { name: "My Game".into(), title_id: "00000000".into(), ..Default::default() }), util::slug("My Game"));
    }
}
