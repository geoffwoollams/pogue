//! Games of the consoles, each played by a runner of its own: one program that shows only the game's window, downloaded
//! ahead of time (ui/ready.rs). What is the same for all of them is here; what is a console's own is in its `Runner`
//! (xbox360.rs, xbox.rs), and which console a file is for is told by consoles/detect.rs.
//!
//! What a runner needs is in a list in its repository (downloads.rs reads it): its `runtime`, the program itself,
//! unpacked into `runtime/` in the console's folder, and for some more.
//!
//! Games stay where they are: Pogue keeps a list of them (`games.json`), with the name and picture the game itself has.
use crate::arch::Arch;
use crate::downloads::{entry, fetch, free_space, parse, Entry, Installed};
use crate::jobs::Ctx;
use crate::others::{Game, Source};
use crate::{github, paths, play, util};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub mod detect;

/// The part of a runner's list that is the program itself.
pub const RUNTIME: &str = "runtime";
/// Room for the downloads and what is unpacked from them.
const ROOM: u64 = 200_000_000;
/// What stops a game that doesn't close.
const STOP_WAIT: Duration = Duration::from_secs(8);
/// How many players a console has.
pub const PLAYERS: u8 = 4;
/// The keyboard among the controllers.
pub const KEYBOARD: &str = "keyboard";

// ----------------------------------------------------------------------------------------------------------- the consoles

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Console {
    Xbox360,
    /// The original one.
    Xbox,
}

impl Console {
    pub const ALL: [Console; 2] = [Console::Xbox360, Console::Xbox];

    /// Its name, the same in every language.
    pub fn name(self) -> &'static str {
        match self {
            Console::Xbox360 => "Xbox 360",
            Console::Xbox => "Xbox",
        }
    }
    pub fn source(self) -> Source {
        match self {
            Console::Xbox360 => Source::Xbox360,
            Console::Xbox => Source::Xbox,
        }
    }
    pub fn of(s: Source) -> Option<Console> {
        Console::ALL.into_iter().find(|c| c.source() == s)
    }
    pub fn runner(self) -> &'static dyn Runner {
        match self {
            Console::Xbox360 => &crate::xbox360::XeniaPogue,
            Console::Xbox => &crate::xbox::XboxPogue,
        }
    }
}

/// What is a console's own.
pub trait Runner: Sync {
    /// The program's name, which starts its messages too.
    fn program(&self) -> &'static str;
    /// The variable that says where its files go.
    fn data_var(&self) -> &'static str;
    /// The list of what is downloaded, and the variable that names another one for testing (a file or an address),
    /// whose own sources may be files and plain http.
    fn list_url(&self) -> &'static str;
    fn list_var(&self) -> &'static str;
    /// What is downloaded, the runtime first.
    fn parts(&self) -> &'static [Part];
    /// It may have nothing to download yet: not started without a look at the list first, and nothing is said then.
    fn may_not_be_out(&self) -> bool {
        false
    }
    /// What it said went wrong, for the player ("" when it said nothing).
    fn why(&self, said: &str) -> String;
    /// Put a game that was found among those here: what it is called there.
    fn keep(&self, all: &mut BTreeMap<String, Known>, k: Known) -> String;
    /// What the options change with `--set`.
    fn settings(&self, o: &Options) -> Vec<String>;
    /// The names a game's options offer for its picture's size: 0 is automatic.
    fn resolutions(&self) -> &'static [(u8, &'static str)];
    /// What `patches` is asked with, for a game that can have some.
    fn patches_of(&self, k: &Known) -> Option<Vec<std::ffi::OsString>>;
    /// A patch that isn't there any more keeps a game from starting: left out first.
    fn strict_patches(&self) -> bool {
        false
    }
    /// The folders a game's saves are in, among the runner's own files.
    fn saves(&self, data: &Path, k: &Known) -> Vec<PathBuf>;
}

/// A line of a runner's list.
pub struct Part {
    pub name: &'static str,
    /// About how much is downloaded.
    pub size: u64,
    /// Its folder in the console's.
    pub into: &'static str,
    /// Of the archive, only the files like this, without the first folders of their paths.
    pub only: Option<(&'static str, u32)>,
    /// Games play without it.
    pub optional: bool,
}

/// What a game is called by: the console's own number for it, or its name when it has none.
pub fn title_key(k: &Known) -> String {
    let id = k.title_id.to_lowercase();
    if id.len() == 8 && id.chars().all(|c| c.is_ascii_hexdigit()) && id != "00000000" { id } else { util::slug(&k.name) }
}

/// The consoles whose list had no runner for this kind of computer when it was last looked at.
static NONE_FOR_HERE: [AtomicBool; Console::ALL.len()] = [const { AtomicBool::new(false) }; Console::ALL.len()];

/// What the player is told when what these games run on isn't made for this kind of computer.
pub fn not_made_for_here(console: &str) -> String {
    t!("{console} games can't be played on this computer yet: what they run on isn't made for {arch} processors.", console, arch = Arch::HERE.label())
}

// -------------------------------------------------------------------------------------------------------------- places

impl Console {
    fn dir(self) -> PathBuf {
        paths::gui_data().join(self.source().key())
    }
    fn binary(self) -> PathBuf {
        self.dir().join(RUNTIME).join(self.runner().program())
    }
    /// The runner's own files: saves, patches, shaders and its log.
    fn data(self) -> PathBuf {
        self.dir().join("data")
    }
    fn cache(self) -> PathBuf {
        paths::gui_cache().join(self.source().key())
    }
    /// What the list is called where the offline installer leaves it.
    fn list_file(self) -> &'static str {
        self.runner().list_url().rsplit('/').next().unwrap_or_default()
    }

    /// Why its games can't be played on this computer, if they can't: its list, when last looked at, had no runner for
    /// this kind of computer.
    pub fn unsupported(self) -> Option<String> {
        (NONE_FOR_HERE[self as usize].load(Ordering::Relaxed) && !self.installed()).then(|| not_made_for_here(self.name()))
    }
    /// It may have nothing to download yet, here: looked up first.
    pub fn may_not_be_out(self) -> bool {
        self.runner().may_not_be_out() || Arch::HERE != Arch::X86_64
    }

    /// Its program is there, and for this kind of computer (not one in a home folder copied from another).
    fn program_here(self) -> bool {
        self.binary().is_file() && Arch::of_program(&self.binary()).is_none_or(|a| a == Arch::HERE)
    }
    pub fn installed(self) -> bool {
        self.program_here() && Installed::load(self.dir()).ready
    }

    /// The runner's version, for reports.
    pub fn version(self) -> Option<String> {
        Installed::load(self.dir()).parts.get(RUNTIME).map(|p| p.version.clone())
    }
}

// ---------------------------------------------------------------------------------------------------------- downloading

impl Console {
    fn test_list(self) -> Option<String> {
        std::env::var(self.runner().list_var()).ok().filter(|v| !v.is_empty())
    }

    fn read_list(self, text: &str) -> Vec<Entry> {
        parse(text, crate::selfinstall::VERSION, self.test_list().is_some())
    }

    /// The list as it is online now; None when there is none, or it has no program in it for this Pogue.
    fn online_list(self) -> Result<Option<Vec<Entry>>, String> {
        let at = self.test_list();
        let text = match &at {
            Some(p) if !p.contains("://") => match std::fs::read_to_string(p) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                r => Some(r.map_err(|e| format!("{p}: {e}"))?),
            },
            _ => github::fetch_text_if_there(at.as_deref().unwrap_or(self.runner().list_url()))?,
        };
        let list = text.map(|t| self.read_list(&t)).filter(|l| entry(l, RUNTIME).is_ok());
        NONE_FOR_HERE[self as usize].store(Arch::HERE != Arch::X86_64 && list.is_none(), Ordering::Relaxed);
        Ok(list)
    }

    /// The list the offline installer left, if its files are there (or in place) too.
    fn offline_list(self) -> Option<Vec<Entry>> {
        let list = self.read_list(&std::fs::read_to_string(self.cache().join(self.list_file())).ok()?);
        let have = Installed::load(self.dir());
        entry(&list, RUNTIME).ok()?;
        list.iter().all(|e| have.has(e) || self.cache().join(&e.sha256).is_file()).then_some(list)
    }

    /// There is something to download (looked up, for a runner that may not be out yet).
    pub fn is_out(self) -> bool {
        !self.may_not_be_out() || self.offline_list().is_some() || matches!(self.online_list(), Ok(Some(_)))
    }

    /// About how much is downloaded for its games (nothing, when the offline installer left it here).
    pub fn download_size(self) -> u64 {
        if self.offline_list().is_some() { 0 } else { self.runner().parts().iter().map(|p| p.size).sum() }
    }

    /// Download and put in place what its games need, or what is newer than what's here.
    pub fn set_up(self, ctx: &Ctx) -> Result<String, String> {
        let console = self.name();
        let first = !self.installed();
        ctx.step(t!("Looking for what to download"));
        if first && free_space(&self.dir()).is_some_and(|f| f < ROOM) {
            return Err(t!("there isn't enough room in {folder}: {console} games need {size} free to set up", folder = self.dir().display(), console, size = util::human_size(ROOM)));
        }
        let list = match if first { self.offline_list() } else { None } {
            Some(l) => l,
            None => self.online_list().map_err(|e| t!("couldn't get the list of downloads: {e}", e))?
                .ok_or_else(|| self.unsupported().unwrap_or_else(|| t!("what {console} games run on can't be downloaded at the moment: try again later", console)))?,
        };
        let mut have = Installed::load(self.dir());
        if !self.program_here() {
            have.parts.remove(RUNTIME);
        }
        let todo: Vec<(&Part, &Entry)> = self.runner().parts().iter().filter_map(|p| Some((p, entry(&list, p.name).ok()?))).filter(|(_, e)| !have.has(e)).collect();
        let all = todo.iter().map(|(p, _)| p.size).sum::<u64>().max(1);
        let mut done = 0;
        for (p, e) in todo {
            ctx.step(t!("Downloading ({size})", size = util::human_size(all)));
            let got = fetch(ctx, e, &self.cache(), self.test_list().is_some(), &mut |n| ctx.progress(Some(((done + n.min(p.size)) as f32 / all as f32).min(1.0))))
                .and_then(|f| {
                    put(&f, &self.dir().join(p.into), if p.name == RUNTIME { self.runner().program() } else { "" }, p.only)?;
                    let _ = std::fs::remove_file(f);
                    have.set(e)
                });
            match got {
                Err(why) if p.optional && !ctx.cancelled() => ctx.warning(why),
                other => other?,
            }
            done += p.size;
        }
        if !have.ready {
            have.ready = true;
            have.save()?;
        }
        Ok(if first { t!("{console} games are ready to be added", console) } else { t!("What {console} games run on is up to date", console) })
    }

    /// Whether something newer than what is in place is out.
    pub fn outdated(self) -> Result<bool, String> {
        let have = Installed::load(self.dir());
        Ok(self.online_list()?.is_some_and(|l| l.iter().any(|e| !have.has(e))))
    }
}

/// Unpack an archive (or `only` a part of it) over the folder `to`; `program` must be in it. A game
/// that is running keeps the files it has open.
fn put(archive: &Path, to: &Path, program: &str, only: Option<(&str, u32)>) -> Result<(), String> {
    let beside = |what: &str| to.with_file_name(format!(".{}.{what}.{}", to.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    let (new, old) = (beside("new"), beside("old"));
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(|e| format!("{}: {e}", new.display()))?;
    let r = (|| {
        let mut tar = Command::new("tar");
        tar.arg("-xf").arg(archive).arg("-C").arg(&new).args(["--no-same-owner"]);
        if let Some((files, strip)) = only {
            tar.args([&format!("--strip-components={strip}"), "--wildcards", files]);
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

impl Console {
    fn command(self) -> Command {
        let mut c = Command::new(self.binary());
        util::restore_env(&mut c).env(self.runner().data_var(), self.data());
        c
    }

    /// What the runner said went wrong, for the player.
    fn why(self, said: &str) -> String {
        Some(self.runner().why(said)).filter(|w| !w.is_empty()).unwrap_or_else(|| t!("it gave no reason").into())
    }

    /// What the runner printed (JSON).
    fn ask<T: serde::de::DeserializeOwned>(self, cmd: &mut Command) -> Result<T, String> {
        let out = cmd.stdin(Stdio::null()).output().map_err(|e| t!("couldn't start {command}: {error}", command = self.binary().display(), error = e))?;
        if !out.status.success() {
            return Err(self.why(&[out.stdout, out.stderr].map(|o| String::from_utf8_lossy(&o).to_string()).join("\n")));
        }
        serde_json::from_slice(&out.stdout).map_err(|e| format!("{}: {e}", self.runner().program())) // not translated: a program's name and the error
    }
}

// ----------------------------------------------------------------------------------------------------------- the games

/// A game as its runner describes it, and as Pogue keeps it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(default)]
pub struct Known {
    pub path: PathBuf,
    pub name: String,
    pub title_id: String,
    /// Xbox 360: the program's own checksum, which patches go by.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hash: String,
    /// The original Xbox: the edition of the game.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    pub icon: Option<PathBuf>,
    /// Every disc of a game on several.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub discs: Vec<PathBuf>,
}

impl Known {
    /// The folder of a game that isn't in one file.
    fn folder(&self) -> Option<&Path> {
        if self.path.is_dir() {
            return Some(&self.path);
        }
        self.path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("default.xex")).then(|| self.path.parent()).flatten()
    }
}

fn write_json(file: &Path, what: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(what).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(file.parent().unwrap_or(file)).and_then(|_| util::write_atomic(file, &json)).map_err(|e| format!("{}: {e}", file.display()))
}

fn read_json<T: serde::de::DeserializeOwned + Default>(file: &Path) -> T {
    std::fs::read(file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

impl Console {
    fn games_file(self) -> PathBuf {
        self.dir().join("games.json")
    }
    fn games(self) -> BTreeMap<String, Known> {
        read_json(&self.games_file())
    }

    fn to_game(self, id: &str, k: &Known) -> Game {
        Game {
            id: format!("{}:{id}", self.source().key()),
            source: self.source(),
            title: k.name.clone(),
            icon: k.icon.clone().filter(|i| i.is_file()),
            cover: None,
            wide: None,
            dir: k.folder().or(k.path.parent()).map(Path::to_path_buf),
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

    pub fn scan(self) -> Vec<Game> {
        self.games().iter().map(|(id, k)| self.to_game(id, k)).collect()
    }

    /// How much room a game's files take.
    pub fn size(self, id: &str) -> Option<u64> {
        let k = self.games().remove(id)?;
        if let Some(f) = k.folder() {
            return Some(crate::saves::size_and_newest(f).0).filter(|s| *s > 0);
        }
        let of = |p: &PathBuf| -> u64 {
            // (an Xbox 360 package's data is in a folder beside it)
            let mut data = p.clone().into_os_string();
            data.push(".data");
            p.metadata().map(|m| m.len()).unwrap_or(0) + crate::saves::size_and_newest(Path::new(&data)).0
        };
        Some(if k.discs.is_empty() { of(&k.path) } else { k.discs.iter().map(of).sum() }).filter(|s| *s > 0)
    }

    /// Add the games at these places (each a file, or a folder with some in it) to the library.
    pub fn add(self, ctx: &Ctx, places: &[PathBuf], launcher: bool) -> Result<String, String> {
        let (mut added, mut failed): (Vec<Game>, Vec<String>) = (Vec::new(), Vec::new());
        for (i, p) in places.iter().enumerate() {
            let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            ctx.step(t!("Looking at {name}", name));
            ctx.progress((places.len() > 1).then(|| i as f32 / places.len() as f32));
            let place = p.canonicalize().unwrap_or_else(|_| p.clone());
            let found: Vec<Known> = match self.ask(self.command().arg("info").arg(&place).arg("--icons").arg(self.dir().join("icons"))) {
                Ok(f) => f,
                Err(e) => {
                    failed.push(t!("{name}: {message}", name, message = e));
                    continue;
                }
            };
            if found.is_empty() {
                failed.push(t!("{name}: {message}", name, message = t!("no {console} game was found in it", console = self.name())));
            }
            let mut all = self.games();
            for mut k in found {
                if k.name.trim().is_empty() {
                    k.name = name.clone();
                }
                let id = self.runner().keep(&mut all, k);
                let game = self.to_game(&id, &all[&id]);
                added.retain(|g| g.id != game.id);
                added.push(game);
            }
            write_json(&self.games_file(), &all)?;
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
    pub fn remove(self, id: &str, saves: bool) -> Result<(), String> {
        let mut all = self.games();
        let Some(k) = all.remove(id) else { return Ok(()) };
        write_json(&self.games_file(), &all)?;
        if let Some(i) = k.icon.as_ref().filter(|i| all.values().all(|o| o.icon.as_ref() != Some(i))) {
            let _ = std::fs::remove_file(i);
        }
        let game = format!("{}:{id}", self.source().key());
        crate::others::remove_launcher(&game);
        let _ = std::fs::remove_file(paths::play_dir().join(format!("{game}.json")));
        let mut options = Options::all(self);
        if options.remove(id).is_some() {
            Options::save_all(self, &options)?;
        }
        // (another copy of the game in the library has the same saves)
        if saves && k.title_id.len() == 8 && k.title_id.chars().all(|c| c.is_ascii_hexdigit()) && all.values().all(|o| o.title_id != k.title_id) {
            for f in self.runner().saves(&self.data(), &k) {
                std::fs::remove_dir_all(&f).map_err(|e| format!("{}: {e}", f.display()))?;
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------------------- options

/// A patch or cheat made for this very edition of a game.
#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(default)]
pub struct Patch {
    pub name: String,
    pub description: String,
    pub author: String,
    /// What it is for: "widescreen", "frame rate", "picture", "fix", "cheat" or "other"; "" from a runner that doesn't say.
    pub kind: String,
}

/// A game's options in the sidebar. Not every console has all of them.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Options {
    /// The patches turned on, by name.
    pub patches: BTreeSet<String>,
    pub windowed: bool,
    /// Times the console's resolution; 0: by the graphics card, which the runner decides.
    pub resolution: u8,
    pub frame_rate: bool,
    pub vibration: bool,
    /// Xbox 360: textures seen at an angle kept sharp (anisotropic filtering).
    pub sharp: bool,
    /// Xbox 360: arcade games that would start as a trial start as the full game.
    pub full_games: bool,
    /// The original Xbox: games are told the television is wide.
    pub widescreen: bool,
    /// The original Xbox: the disc is read faster than the console's drive could.
    pub fast_loading: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { patches: BTreeSet::new(), windowed: false, resolution: 0, frame_rate: false, vibration: true, sharp: false, full_games: true,
                  widescreen: false, fast_loading: false }
    }
}

impl Options {
    fn file(c: Console) -> PathBuf {
        c.dir().join("options.json")
    }
    fn all(c: Console) -> BTreeMap<String, Options> {
        read_json(&Self::file(c))
    }
    fn save_all(c: Console, all: &BTreeMap<String, Options>) -> Result<(), String> {
        write_json(&Self::file(c), all)
    }
    pub fn load(c: Console, id: &str) -> Options {
        Self::all(c).remove(id).unwrap_or_default()
    }
    pub fn save(&self, c: Console, id: &str) -> Result<(), String> {
        let mut all = Self::all(c);
        if *self == Options::default() {
            all.remove(id);
        } else {
            all.insert(id.to_string(), self.clone());
        }
        Self::save_all(c, &all)
    }
}

impl Console {
    /// The patches there are for a game, which the player turns on one by one.
    pub fn patches(self, id: &str) -> Vec<Patch> {
        self.games().get(id).and_then(|k| self.patches_for(k)).unwrap_or_default()
    }

    /// None: it couldn't be asked.
    fn patches_for(self, k: &Known) -> Option<Vec<Patch>> {
        let what = self.runner().patches_of(k).filter(|_| self.installed())?;
        self.ask(self.command().arg("patches").args(what)).ok()
    }
}

// ------------------------------------------------------------------------------------------------------------- players

/// A controller plugged in now.
#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Controller {
    pub id: String,
    pub name: String,
}

impl Console {
    pub fn controllers(self) -> Vec<Controller> {
        if !self.installed() {
            return Vec::new();
        }
        self.ask(self.command().arg("controllers")).unwrap_or_default()
    }
}

/// Who plays with what, for every game of a console: a controller's id (or the keyboard) and its player, 1 to 4. What isn't
/// in it is player 1's.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct Players(BTreeMap<String, u8>);

impl Players {
    fn file(c: Console) -> PathBuf {
        c.dir().join("players.json")
    }
    pub fn load(c: Console) -> Players {
        read_json(&Self::file(c))
    }
    pub fn save(&self, c: Console) -> Result<(), String> {
        write_json(&Self::file(c), self)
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
fn launch_args(c: Console, k: &Known, o: &Options, players: &Players, fullscreen: bool) -> Vec<std::ffi::OsString> {
    let mut a: Vec<std::ffi::OsString> = vec!["launch".into(), k.path.clone().into(), "--title".into(), k.name.clone().into()];
    for d in &k.discs {
        a.extend(["--disc".into(), d.into()]);
    }
    for p in &o.patches {
        a.extend(["--patch".into(), p.into()]);
    }
    for s in c.runner().settings(o) {
        a.extend(["--set".into(), s.into()]);
    }
    a.extend(players.args().into_iter().map(Into::into));
    if o.windowed && !fullscreen {
        a.push("--windowed".into());
    }
    a
}

/// The runner's title bar and menu (pogue-overlay), as Pogue is set up: the game's picture, the player's name and
/// picture, and the language. A variable that is set already wins.
fn overlay_env(k: &Known) -> Vec<(&'static str, String)> {
    let s = crate::settings::Settings::load();
    let name = Some(util::clean_gamertag(&s.gamertag)).filter(|n| !n.is_empty()).unwrap_or_else(util::default_gamertag);
    let mut vars = vec![("POGUE_OVERLAY_LANGUAGE", crate::i18n::current().code.to_string()), ("POGUE_OVERLAY_GAMERTAG", name)];
    let file = |p: Option<PathBuf>| p.filter(|p| p.is_file()).map(|p| p.to_string_lossy().to_string());
    vars.extend(file(k.icon.clone()).map(|i| ("POGUE_OVERLAY_ICON", i)));
    vars.extend(file(s.gamerpic_file()).map(|i| ("POGUE_OVERLAY_GAMERPIC", i)));
    if s.reduce_motion {
        vars.push(("POGUE_OVERLAY_MOTION", "0".into()));
    }
    vars.retain(|(k, _)| std::env::var_os(k).is_none());
    vars
}

/// Play a game from `--run`.
pub fn run(c: Console, g: &Game) -> play::Outcome {
    let session = match play::begin(&g.id, &g.title) {
        Ok(s) => s,
        Err(o) => return o,
    };
    let Some(k) = c.games().remove(g.native_id()) else {
        return session.failed(1, t!("it isn't in the library any more").into(), None);
    };
    if !c.installed() {
        if !c.is_out() && c.unsupported().is_some() {
            return session.failed(1, not_made_for_here(c.name()), None);
        }
        return session.failed(1, t!("what {console} games run on isn't here: open Pogue and start it from there", console = c.name()), None);
    }
    if !k.path.exists() {
        return session.failed(1, t!("its files aren't where they were: {path}", path = k.path.display()), None);
    }
    let mut options = Options::load(c, g.native_id());
    if c.runner().strict_patches() && !options.patches.is_empty() {
        if let Some(there) = c.patches_for(&k) {
            options.patches.retain(|p| there.iter().any(|t| t.name == *p));
        }
    }
    let (log, file) = play::new_log(&g.id);
    let mut cmd = c.command();
    let fullscreen = std::env::var(play::FULLSCREEN_VAR).as_deref() == Ok("1");
    cmd.args(launch_args(c, &k, &options, &Players::load(c), fullscreen)).envs(overlay_env(&k)).stdin(Stdio::null()).process_group(0);
    match file.and_then(|f| Some((f.try_clone().ok()?, f))) {
        Some((a, b)) => { cmd.stdout(a).stderr(b); }
        None => { cmd.stdout(Stdio::null()).stderr(Stdio::null()); }
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return session.failed(127, t!("couldn't start {command}: {error}", command = c.binary().display(), error = e), Some(log)),
    };
    session.started(child.id() as i32, None, None);
    let mut stopping: Option<Instant> = None;
    let mut crashed = false;
    let exit = loop {
        match child.try_wait() {
            Ok(Some(s)) => {
                crashed = s.signal().is_some();
                break s.code().unwrap_or(-1);
            }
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
        let said = c.runner().why(&std::fs::read_to_string(&log).unwrap_or_default());
        let why = if said.is_empty() && crashed { t!("the game crashed").into() } else if said.is_empty() { t!("it gave no reason").into() } else { said };
        return session.failed(exit, why, Some(log));
    }
    session.finish(if stopped { 0 } else { exit }, stopped, Some(log), None, None)
}

/// The last line a runner wrote about itself: what comes after its name.
pub fn last_line<'a>(program: &str, said: &'a str) -> &'a str {
    said.lines().rev().find_map(|l| l.trim().strip_prefix(program)?.strip_prefix(": ")).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn how_a_game_is_started() {
        let k = Known { path: "/g/WET".into(), name: "WET".into(), title_id: "425307DB".into(), hash: "9A08".into(), ..Default::default() };
        let g = Console::Xbox360.to_game("425307db", &k);
        assert_eq!((g.id.as_str(), g.native_id(), g.is_own()), ("xbox360:425307db", "425307db", true));
        let o = Options { patches: ["60 FPS".to_string()].into(), windowed: true, ..Default::default() };
        let args = |c, full| launch_args(c, &k, &o, &Players::default(), full);
        assert_eq!(args(Console::Xbox360, false), ["launch", "/g/WET", "--title", "WET", "--patch", "60 FPS", "--set", "license_mask=1", "--windowed"]);
        assert_eq!(args(Console::Xbox360, true).last().unwrap(), "license_mask=1");
        assert_eq!(args(Console::Xbox, false), ["launch", "/g/WET", "--title", "WET", "--patch", "60 FPS", "--set", "language=en", "--windowed"]);
    }

    #[test]
    fn a_games_place() {
        let d = std::env::temp_dir().join(format!("pogue-consoles-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Game")).unwrap();
        let of = |p: PathBuf| Console::Xbox.to_game("1", &Known { path: p, ..Default::default() }).dir.unwrap();
        assert_eq!((of(d.join("Game")), of(d.join("Game.iso")), of(d.join("Game/default.xex"))), (d.join("Game"), d.clone(), d.join("Game")));
        std::fs::remove_dir_all(&d).unwrap();
        for c in Console::ALL {
            assert_eq!((Console::of(c.source()), c.runner().parts()[0].name), (Some(c), RUNTIME));
            assert!(c.list_file().ends_with(".txt") && c.runner().resolutions()[0].0 == 0);
        }
    }
}
