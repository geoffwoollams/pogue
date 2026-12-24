//! Games of the consoles, each played by a runner of its own: one program that shows only the game's window, downloaded
//! ahead of time (ui/ready.rs). What is the same for all of them is here; what is a console's own is in its `Runner`
//! (xbox360.rs, xbox.rs, psx.rs, ps2.rs, ps3.rs), and which console a file is for is told by consoles/detect.rs.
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
/// The keyboard among the controllers.
pub const KEYBOARD: &str = "keyboard";

// ----------------------------------------------------------------------------------------------------------- the consoles

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Console {
    Xbox360,
    /// The original one.
    Xbox,
    /// The first PlayStation.
    Psx,
    Ps2,
    Ps3,
}

impl Console {
    pub const ALL: [Console; 5] = [Console::Xbox360, Console::Xbox, Console::Psx, Console::Ps2, Console::Ps3];

    /// Its name, the same in every language.
    pub fn name(self) -> &'static str {
        match self {
            Console::Xbox360 => "Xbox 360",
            Console::Xbox => "Xbox",
            Console::Psx => "PlayStation",
            Console::Ps2 => "PlayStation 2",
            Console::Ps3 => "PlayStation 3",
        }
    }
    pub fn source(self) -> Source {
        match self {
            Console::Xbox360 => Source::Xbox360,
            Console::Xbox => Source::Xbox,
            Console::Psx => Source::Psx,
            Console::Ps2 => Source::Ps2,
            Console::Ps3 => Source::Ps3,
        }
    }
    pub fn of(s: Source) -> Option<Console> {
        Console::ALL.into_iter().find(|c| c.source() == s)
    }
    pub fn runner(self) -> &'static dyn Runner {
        match self {
            Console::Xbox360 => &crate::xbox360::XeniaPogue,
            Console::Xbox => &crate::xbox::XboxPogue,
            Console::Psx => &crate::psx::PsxPogue,
            Console::Ps2 => &crate::ps2::Ps2Pogue,
            Console::Ps3 => &crate::ps3::Ps3Pogue,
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
    /// The names a game's options offer for its picture's size: 0 is automatic. Empty when it is among the `choices`.
    fn resolutions(&self) -> &'static [(u8, &'static str)] {
        &[]
    }
    /// What else a game's options offer, in the order they are shown.
    fn choices(&self) -> &'static [Choice] {
        &[]
    }
    /// What Pogue's own settings change, for every game.
    fn for_every_game(&self, _: &crate::settings::Settings) -> Vec<String> {
        Vec::new()
    }
    /// How many players can be chosen.
    fn players(&self) -> u8 {
        4
    }
    /// How many consoles can play together at one computer (instances.rs), and whether that asks so much of it that the
    /// player has to want it.
    fn most_instances(&self) -> usize {
        crate::instances::MOST
    }
    fn is_heavy(&self) -> bool {
        false
    }
    /// What another player's console has from the first one's data folder: folders that are only read, or can be used by
    /// several at once, are links; caches that can't are copied once. The rest is its own.
    fn linked(&self) -> &'static [&'static str] {
        &[]
    }
    fn copied(&self) -> &'static [&'static str] {
        &[]
    }
    /// More that has to be there before it starts. The first one isn't running.
    fn fill(&self, _main: &Path, _own: &Path, _k: &Known) -> std::io::Result<()> {
        Ok(())
    }
    /// What the players should know before they start this game together. `main`: the first one's data folder.
    fn before_several(&self, _main: &Path, _k: &Known) -> Option<String> {
        None
    }
    /// Large folders that games make again by themselves: another player's console keeps them only while it runs.
    fn passing(&self) -> &'static [&'static str] {
        &[]
    }
    /// `info` gives a game's picture.
    fn has_icons(&self) -> bool {
        true
    }
    /// What `patches` is asked with, for a game that can have some.
    fn patches_of(&self, k: &Known) -> Option<Vec<std::ffi::OsString>>;
    /// A patch that isn't there any more keeps a game from starting: left out first.
    fn strict_patches(&self) -> bool {
        false
    }
    /// How long a game may take to close before it is killed.
    fn stop_wait(&self) -> Duration {
        Duration::from_secs(8)
    }
    /// Some of its patches count by themselves.
    fn has_fixes(&self) -> bool {
        false
    }
    /// The folders a game's saves are in, among the runner's own files.
    fn saves(&self, data: &Path, k: &Known) -> Vec<PathBuf>;
    /// Whether what a game is called by there can name folders to delete.
    fn names_folders(&self, k: &Known) -> bool {
        k.title_id.len() == 8 && k.title_id.chars().all(|c| c.is_ascii_hexdigit())
    }
    /// What a game put on the console's hard disk besides its saves, and what is made again when it isn't there.
    fn installed(&self, _data: &Path, _k: &Known) -> Vec<PathBuf> {
        Vec::new()
    }
    fn leftovers(&self, _data: &Path, _k: &Known) -> Vec<PathBuf> {
        Vec::new()
    }
    /// A place given to `add` that isn't a game but something the console needs: what to say once it was taken.
    fn take(&self, _: &Ctx, _: Console, _place: &Path) -> Option<Result<String, String>> {
        None
    }
    /// A game that was found, before it is kept: installed first, if it has to be. None: it isn't one of its own.
    fn prepare(&self, _: &Ctx, _: Console, k: Known) -> Result<Option<Known>, String> {
        Ok(Some(k))
    }
    /// After games from these places were added: what to say about what they need.
    fn after_adding(&self, _: &Ctx, _: Console, _places: &[PathBuf]) -> Option<String> {
        None
    }
    /// Get again what its makers change often, when it is old (or `now`). What is here stays when that can't be done.
    fn refresh(&self, _: Console, _now: bool) -> Result<(), String> {
        Ok(())
    }
    /// What a game is started with besides its options; an error keeps it from starting.
    fn start_with(&self, _: Console, _: &Known, _: &Options) -> Result<Vec<std::ffi::OsString>, String> {
        Ok(Vec::new())
    }
    /// A game was played, and wrote this.
    fn played(&self, _: Console, _id: &str, _said: &str) {}
    /// What the player should know about a game before it is started.
    fn notes(&self, _: Console, _id: &str, _: &Known) -> Vec<String> {
        Vec::new()
    }
}

/// One of a game's options, as its runner's `--set` takes it.
pub struct Choice {
    pub set: &'static str,
    /// Its name and what it does, to be translated.
    pub name: &'static str,
    pub about: &'static str,
    /// The values and what they are called, the runner's own default first. `ON` and `OFF` are a box to tick.
    pub values: &'static [(&'static str, &'static str)],
    pub when: When,
}

pub const ON: &[(&str, &str)] = &[("on", ""), ("off", "")];
pub const OFF: &[(&str, &str)] = &[("off", ""), ("on", "")];

/// Which games have a choice.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum When {
    Always,
    /// Rarely wanted: folded away.
    More,
    /// Only European games.
    Europe,
    /// Those the runner says it does something in.
    Offered,
}

impl Choice {
    pub fn is_switch(&self) -> bool {
        self.values[0].1.is_empty()
    }
    pub fn is_for(&self, k: &Known, offered: &[String]) -> bool {
        match self.when {
            When::Always | When::More => true,
            When::Europe => k.region == "Europe",
            When::Offered => offered.iter().any(|o| o == self.set),
        }
    }
    /// The value chosen for it (one that isn't there any more is the default).
    pub fn value(&self, o: &Options) -> &'static str {
        o.set.get(self.set).and_then(|v| self.values.iter().find(|x| x.0 == v)).unwrap_or(&self.values[0]).0
    }
    pub fn choose(&self, o: &mut Options, value: &str) {
        if value == self.values[0].0 {
            o.set.remove(self.set);
        } else {
            o.set.insert(self.set.to_string(), value.to_string());
        }
    }
}

/// What the choices change with `--set`: only what isn't as the runner has it.
pub fn chosen(choices: &[Choice], o: &Options) -> Vec<String> {
    choices.iter().map(|c| (c, c.value(o))).filter(|(c, v)| *v != c.values[0].0).map(|(c, v)| format!("{}={v}", c.set)).collect()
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
    /// Not unpacked, but given to this command of the program's, which puts it in place.
    pub given: Option<&'static str>,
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
    pub fn dir(self) -> PathBuf {
        paths::gui_data().join(self.source().key())
    }
    fn binary(self) -> PathBuf {
        self.dir().join(RUNTIME).join(self.runner().program())
    }
    /// The runner's own files: saves, patches, shaders and its log.
    pub fn data(self) -> PathBuf {
        self.dir().join("data")
    }
    pub fn cache(self) -> PathBuf {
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
        let room = ROOM.max(3 * self.runner().parts().iter().map(|p| p.size).sum::<u64>());
        if first && free_space(&self.dir()).is_some_and(|f| f < room) {
            return Err(t!("there isn't enough room in {folder}: {console} games need {size} free to set up", folder = self.dir().display(), console, size = util::human_size(room)));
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
            ctx.step(if p.given.is_some() { t!("Downloading the {console}'s own software from Sony ({size})", console, size = util::human_size(p.size)) } else { t!("Downloading ({size})", size = util::human_size(all)) });
            let got = fetch(ctx, e, &self.cache(), self.test_list().is_some(), &mut |n| ctx.progress(Some(((done + n.min(p.size)) as f32 / all as f32).min(1.0))))
                .and_then(|f| {
                    if let Some(command) = p.given {
                        ctx.step(t!("Installing the {console}'s own software", console));
                        self.ask_with_progress::<serde_json::Value>(ctx, self.command().arg(command).arg(&f).arg("--progress"))?;
                        let _ = std::fs::remove_file(f);
                        return have.set(e);
                    }
                    put(&f, &self.dir().join(p.into), if p.name == RUNTIME { self.runner().program() } else { "" }, p.only)?;
                    let _ = std::fs::remove_file(f);
                    have.set(e)
                });
            match got {
                // (what is here already stays, and games play without it)
                Err(why) if p.optional && !ctx.cancelled() => {
                    ctx.line(why);
                    ctx.warning(t!("The game patches can't be downloaded at the moment"));
                }
                other => other?,
            }
            done += p.size;
        }
        // (what couldn't be got is tried again later)
        if let Err(e) = self.runner().refresh(self, first) {
            ctx.warning(e);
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
    pub fn command(self) -> Command {
        let mut c = Command::new(self.binary());
        util::restore_env(&mut c).env(self.runner().data_var(), self.data());
        c
    }

    /// What the runner said went wrong, for the player.
    fn why(self, said: &str) -> String {
        Some(self.runner().why(said)).filter(|w| !w.is_empty()).unwrap_or_else(|| t!("it gave no reason").into())
    }

    /// The same for a game that ended with an error; `crashed`: by a signal.
    pub fn why_it_ended(self, said: &str, crashed: bool) -> String {
        if crashed && self.runner().why(said).is_empty() { t!("the game crashed").into() } else { self.why(said) }
    }

    /// What the runner printed (JSON).
    pub fn ask<T: serde::de::DeserializeOwned>(self, cmd: &mut Command) -> Result<T, String> {
        let out = cmd.stdin(Stdio::null()).output().map_err(|e| t!("couldn't start {command}: {error}", command = self.binary().display(), error = e))?;
        if !out.status.success() {
            return Err(self.why(&[out.stdout, out.stderr].map(|o| String::from_utf8_lossy(&o).to_string()).join("\n")));
        }
        serde_json::from_slice(&out.stdout).map_err(|e| format!("{}: {e}", self.runner().program())) // not translated: a program's name and the error
    }

    /// The same for something that takes a while: how far it is comes in lines of {"progress": ...} before the answer.
    pub fn ask_with_progress<T: serde::de::DeserializeOwned>(self, ctx: &Ctx, cmd: &mut Command) -> Result<T, String> {
        use std::io::{BufRead, Read};
        let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
            .map_err(|e| t!("couldn't start {command}: {error}", command = self.binary().display(), error = e))?;
        let mut stderr = child.stderr.take().unwrap();
        let errors = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = stderr.read_to_end(&mut b);
            String::from_utf8_lossy(&b).to_string()
        });
        let mut said = String::new();
        for line in std::io::BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
            if ctx.cancelled() {
                let _ = child.kill();
            }
            match progress_line(&line) {
                Some(p) => ctx.progress(p),
                None => said += &(line + "\n"),
            }
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        let errors = errors.join().unwrap_or_default();
        if ctx.cancelled() {
            return Err(crate::downloads::stopped());
        }
        if !status.success() {
            return Err(self.why(&(said + &errors)));
        }
        serde_json::from_str(&said).map_err(|e| format!("{}: {e}", self.runner().program())) // not translated: a program's name and the error
    }
}

/// {"progress": {"done": 3, "total": 10}} is how far something is, and {"progress": null} its end.
pub fn progress_line(line: &str) -> Option<Option<f32>> {
    let json: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let p = json.as_object()?.get("progress")?;
    Some(p["done"].as_f64().zip(p["total"].as_f64()).filter(|(_, t)| *t > 0.0).map(|(d, t)| (d / t).clamp(0.0, 1.0) as f32))
}

// ----------------------------------------------------------------------------------------------------------- the games

/// A game as its runner describes it, and as Pogue keeps it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(default)]
pub struct Known {
    pub path: PathBuf,
    pub name: String,
    #[serde(alias = "id")]
    pub title_id: String,
    /// Xbox 360: the program's own checksum, which patches go by.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hash: String,
    /// The original Xbox: the edition of the game.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "edition")]
    pub version: Option<u32>,
    pub icon: Option<PathBuf>,
    /// Every disc of a game on several.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub discs: Vec<PathBuf>,
    /// The PlayStations: how many discs the game has.
    #[serde(skip_serializing_if = "is_zero")]
    pub disc_count: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub region: String,
    /// The first one: a copy-protected game without the small file it needs beside it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_sbi: bool,
    /// The third: what it is ("disc", "image", "installed", "package"), its name in other languages, and what an
    /// encrypted image's key is ("missing", "invalid").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(skip_serializing)]
    pub names: BTreeMap<String, String>,
    #[serde(skip_serializing)]
    pub key: String,
    #[serde(skip_serializing)]
    pub playable: Option<bool>,
}

/// (another console's runner has something else under that name)
fn edition<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_u64().and_then(|n| n.try_into().ok()))
}

fn is_zero(n: &u32) -> bool {
    *n == 0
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

pub fn write_json(file: &Path, what: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(what).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(file.parent().unwrap_or(file)).and_then(|_| util::write_atomic(file, &json)).map_err(|e| format!("{}: {e}", file.display()))
}

pub fn read_json<T: serde::de::DeserializeOwned + Default>(file: &Path) -> T {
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
            // (a CD's image is in the files its .cue names)
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cue")) {
                return detect::cue_files(p).iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
            }
            // (an Xbox 360 package's data is in a folder beside it)
            let mut data = p.clone().into_os_string();
            data.push(".data");
            p.metadata().map(|m| m.len()).unwrap_or(0) + crate::saves::size_and_newest(Path::new(&data)).0
        };
        Some(if k.discs.is_empty() { of(&k.path) } else { k.discs.iter().map(of).sum() }).filter(|s| *s > 0)
    }

    /// Add the games at these places (each a file, or a folder with some in it) to the library.
    pub fn add(self, ctx: &Ctx, places: &[PathBuf], launcher: bool) -> Result<String, String> {
        let (mut added, mut failed, mut taken): (Vec<Game>, Vec<String>, Vec<String>) = Default::default();
        for (i, p) in places.iter().enumerate() {
            let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            ctx.step(t!("Looking at {name}", name));
            ctx.progress((places.len() > 1).then(|| i as f32 / places.len() as f32));
            let place = p.canonicalize().unwrap_or_else(|_| p.clone());
            match self.runner().take(ctx, self, &place) {
                Some(Ok(what)) => {
                    taken.push(what);
                    continue;
                }
                Some(Err(e)) => {
                    failed.push(t!("{name}: {message}", name, message = e));
                    continue;
                }
                None => {}
            }
            let found: Vec<Known> = match self.info(&place) {
                Ok(f) => f,
                Err(e) => {
                    failed.push(t!("{name}: {message}", name, message = e));
                    continue;
                }
            };
            if found.is_empty() {
                failed.push(t!("{name}: {message}", name, message = t!("no {console} game was found in it", console = self.name())));
            }
            let mut some = Vec::new();
            for mut k in found {
                if k.name.trim().is_empty() {
                    k.name = name.clone();
                }
                let title = k.name.clone();
                match self.runner().prepare(ctx, self, k) {
                    Ok(Some(k)) => some.push(k),
                    Ok(None) => taken.push(t!("{title} is installed", title)),
                    Err(e) => failed.push(t!("{name}: {message}", name = title, message = e)),
                }
            }
            let mut all = self.games();
            for k in some {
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
        if !added.is_empty() {
            taken.extend(self.runner().after_adding(ctx, self, places));
        }
        for what in &taken {
            ctx.line(what.clone());
        }
        let done = match (added.as_slice(), failed.is_empty()) {
            ([], true) if !taken.is_empty() => return Ok(taken.join("\n")),
            ([], _) => Err(failed.join("\n")),
            (_, false) => {
                ctx.warning(failed.join("\n"));
                Ok(t!("Some games were added, but not all: {why}", why = failed.join("; ")))
            }
            ([one], _) => Ok(t!("{title} is in your library", title = one.title)),
            (more, _) => Ok(tn!(more.len(), "{n} game is in your library", "{n} games are in your library")),
        };
        done.map(|d| std::iter::once(d).chain(taken).collect::<Vec<_>>().join("\n"))
    }

    /// The games at a place, as the runner describes them.
    pub fn info(self, place: &Path) -> Result<Vec<Known>, String> {
        let mut cmd = self.command();
        cmd.arg("info").arg(place);
        if self.runner().has_icons() {
            cmd.arg("--icons").arg(self.dir().join("icons"));
        }
        self.ask(&mut cmd)
    }

    pub fn known(self, id: &str) -> Option<Known> {
        self.games().remove(id)
    }

    /// How much room a game takes on the console's hard disk, besides its saves.
    pub fn installed_size(self, id: &str) -> Option<u64> {
        let k = self.known(id).filter(|k| self.runner().names_folders(k))?;
        let all = self.all_data().into_iter().flat_map(|d| self.runner().installed(&d, &k));
        Some(crate::instances::size_of(all)).filter(|s| *s > 0)
    }

    pub fn notes(self, id: &str) -> Vec<String> {
        self.known(id).map(|k| self.runner().notes(self, id, &k)).unwrap_or_default()
    }

    /// Take a game out of the library. Its files stay; its saves, and what it installed, go if the player wants them to.
    pub fn remove(self, id: &str, saves: bool, installed: bool) -> Result<(), String> {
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
        crate::instances::Seats::forget(self, id);
        // (another copy of the game in the library has the same saves)
        if self.runner().names_folders(&k) && all.values().all(|o| o.title_id != k.title_id) {
            let r = self.runner();
            for data in self.all_data() {
                let mut go = r.leftovers(&data, &k);
                go.extend(if saves { r.saves(&data, &k) } else { Vec::new() });
                go.extend(if installed { r.installed(&data, &k) } else { Vec::new() });
                for f in go.iter().filter(|f| f.exists()) {
                    std::fs::remove_dir_all(f).map_err(|e| format!("{}: {e}", f.display()))?;
                }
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
    /// A plain fix, which counts unless the player turns it off.
    pub default: bool,
    /// Of those with the same one (unless it is empty), only one can be on.
    pub group: String,
    /// What can be chosen in it.
    pub values: Vec<PatchValue>,
}

/// A number in a patch that the player can change, or choose from a few.
#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(default)]
pub struct PatchValue {
    pub name: String,
    pub default: f64,
    pub whole: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub choices: Vec<PatchChoice>,
}
#[derive(Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(default)]
pub struct PatchChoice {
    pub name: String,
    pub value: f64,
}

/// What there is for one game besides the options every game has.
#[derive(Clone, Debug, Default)]
pub struct Extras {
    pub patches: Vec<Patch>,
    /// The versions of the game there are patches for, when there are none for the one here.
    pub patched_versions: Vec<String>,
    pub offered: Vec<String>,
    pub known: Known,
}

/// A game's options in the sidebar. Not every console has all of them.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Options {
    /// The patches turned on, by name.
    pub patches: BTreeSet<String>,
    /// Those that count by themselves, and were turned off.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub no_patches: BTreeSet<String>,
    /// What was chosen in them, where it isn't as the patch has it: a number, or a choice's name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub patch_values: BTreeMap<String, BTreeMap<String, String>>,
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
    /// The PlayStations: what isn't as the runner has it by itself, of its `choices`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub set: BTreeMap<String, String>,
    /// The PlayStation 3: without the settings made for the game.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_advice: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { patches: BTreeSet::new(), no_patches: BTreeSet::new(), patch_values: BTreeMap::new(), windowed: false, resolution: 0, frame_rate: false, vibration: true, sharp: false, full_games: true,
                  widescreen: false, fast_loading: false, set: BTreeMap::new(), no_advice: false }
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
    pub fn has(&self, p: &Patch) -> bool {
        self.patches.contains(&p.name) || p.default && !self.no_patches.contains(&p.name)
    }
    /// Turn a patch on or off: only what isn't as the patch has it is kept.
    pub fn turn(&mut self, p: &Patch, on: bool) {
        self.patches.remove(&p.name);
        self.no_patches.remove(&p.name);
        if on != p.default {
            if on { &mut self.patches } else { &mut self.no_patches }.insert(p.name.clone());
        }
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
    /// The patches there are for a game, which the player turns on one by one, and which of the choices that not every
    /// game has do something in it.
    pub fn extras(self, id: &str) -> Extras {
        let Some(k) = self.known(id) else { return Extras::default() };
        let patches = self.patches_for(&k);
        let none = patches.as_ref().is_some_and(|p| p.is_empty());
        let patched_versions = if self == Console::Ps3 && none { crate::ps3::patched_versions(&k) } else { Vec::new() };
        Extras { patches: patches.unwrap_or_default(), patched_versions, offered: self.offered(&k), known: k }
    }

    fn offered(self, k: &Known) -> Vec<String> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Has {
            patches: Vec<String>,
        }
        if !self.installed() || self.runner().choices().iter().all(|c| c.when != When::Offered) {
            return Vec::new();
        }
        let has: Vec<Has> = self.ask(self.command().arg("info").arg(&k.path)).unwrap_or_default();
        has.into_iter().next().unwrap_or_default().patches
    }

    /// None: it couldn't be asked.
    fn patches_for(self, k: &Known) -> Option<Vec<Patch>> {
        let what = self.runner().patches_of(k).filter(|_| self.installed())?;
        let mut all: Vec<Patch> = self.ask(self.command().arg("patches").args(what)).ok()?;
        // two shapes of the picture contradict each other, and ps2-pogue doesn't say so
        for p in all.iter_mut().filter(|p| self == Console::Ps2 && p.kind == "widescreen" && p.group.is_empty()) {
            p.group = p.kind.clone();
        }
        Some(all)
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

/// Who plays with what, for every game of a console: a controller's id (or the keyboard) and its player. What isn't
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
        self.0.get(device).copied().filter(|p| (1..=8).contains(p)).unwrap_or(1)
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
    /// Player 1 with this, and nobody else.
    pub fn only(device: &str) -> Players {
        Players([(device.to_string(), 1)].into())
    }
    fn args(&self) -> Vec<String> {
        self.0.keys().flat_map(|d| ["--player".to_string(), format!("{d}={}", self.of(d))]).collect()
    }
}

// ------------------------------------------------------------------------------------------------------------- playing

/// `fullscreen`: started from a full screen library, so full screen whatever its own option says (as Windows games are).
pub fn launch_args(c: Console, k: &Known, o: &Options, players: &Players, fullscreen: bool) -> Vec<std::ffi::OsString> {
    let mut a: Vec<std::ffi::OsString> = vec!["launch".into(), k.path.clone().into(), "--title".into(), k.name.clone().into()];
    for d in &k.discs {
        a.extend(["--disc".into(), d.into()]);
    }
    for p in &o.patches {
        a.extend(["--patch".into(), p.into()]);
        for (name, value) in o.patch_values.get(p).into_iter().flatten() {
            a.extend(["--patch-value".into(), format!("{name}={value}").into()]);
        }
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

/// The player's name, as Windows games see it.
pub fn gamertag() -> String {
    named(&crate::settings::Settings::load())
}

fn named(s: &crate::settings::Settings) -> String {
    Some(util::clean_gamertag(&s.gamertag)).filter(|n| !n.is_empty()).unwrap_or_else(util::default_gamertag)
}

/// The runner's title bar and menu (pogue-overlay), as Pogue is set up: the game's picture, the player's name and
/// picture, and the language. A variable that is set already wins.
pub fn overlay_env(k: &Known) -> Vec<(&'static str, String)> {
    let s = crate::settings::Settings::load();
    let name = named(&s);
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
    if c.runner().has_fixes() || c.runner().strict_patches() && !options.patches.is_empty() {
        if let Some(there) = c.patches_for(&k) {
            options.patches = there.iter().filter(|p| options.has(p)).map(|p| p.name.clone()).collect();
        }
    }
    let settings = crate::settings::Settings::load();
    let for_all = c.runner().for_every_game(&settings).into_iter().chain(crate::instances::peers_set(c, &settings));
    let mut more: Vec<std::ffi::OsString> = for_all.flat_map(|s| ["--set".into(), s.into()]).collect();
    match c.runner().start_with(c, &k, &options) {
        Ok(a) => more.extend(a),
        Err(e) => return session.failed(1, e, None),
    }
    // (got while it plays, for its next start)
    std::thread::spawn(move || c.runner().refresh(c, false));
    if let Some(at) = crate::instances::asked_for() {
        return crate::instances::run(c, &g.id, g.native_id(), &k, &options, &more, at, session);
    }
    let (log, file) = play::new_log(&g.id);
    let mut cmd = c.command();
    let fullscreen = std::env::var(play::FULLSCREEN_VAR).as_deref() == Ok("1");
    cmd.args(launch_args(c, &k, &options, &Players::load(c), fullscreen)).args(more);
    if let Some(name) = crate::instances::name_set(c, 1) {
        cmd.args(["--set", &name]);
    }
    cmd.envs(overlay_env(&k)).stdin(Stdio::null()).process_group(0);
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
            Some(t) if t.elapsed() > c.runner().stop_wait() => {
                let _ = child.kill();
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let stopped = stopping.is_some();
    let wrote = std::fs::read(&log).map(|l| String::from_utf8_lossy(&l).to_string()).unwrap_or_default();
    c.runner().played(c, g.native_id(), &wrote);
    if exit != 0 && !stopped {
        return session.failed(exit, c.why_it_ended(&wrote, crashed), Some(log));
    }
    session.finish(if stopped { 0 } else { exit }, stopped, Some(log), None, None)
}

/// The code of the error in what a runner printed: {"error": {"code": ..., "message": ...}}, among whatever else was said.
pub fn error_code(said: &str) -> Option<String> {
    let at = said.rmatch_indices("\"error\"").find_map(|(i, _)| said[..i].rfind('{'))?;
    let json: serde_json::Value = serde_json::Deserializer::from_str(&said[at..]).into_iter().next()?.ok()?;
    Some(json["error"]["code"].as_str()?.to_string())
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
        let mut o = Options { patches: ["60 FPS".to_string()].into(), windowed: true, ..Default::default() };
        let args = |c, full| launch_args(c, &k, &o, &Players::default(), full);
        assert_eq!(args(Console::Xbox360, false), ["launch", "/g/WET", "--title", "WET", "--patch", "60 FPS", "--set", "license_mask=1", "--windowed"]);
        assert_eq!(args(Console::Xbox360, true).last().unwrap(), "license_mask=1");
        assert_eq!(args(Console::Xbox, false), ["launch", "/g/WET", "--title", "WET", "--patch", "60 FPS", "--set", "language=en", "--windowed"]);
        // what was chosen in a patch comes after it, and only when it is on
        o.patch_values = [("60 FPS", "50"), ("Off", "1")].map(|(p, v)| (p.to_string(), [("Speed".to_string(), v.to_string())].into())).into();
        assert_eq!(launch_args(Console::Ps3, &k, &o, &Players::default(), true)[4..], ["--patch", "60 FPS", "--patch-value", "Speed=50"]);
    }

    #[test]
    fn fixes_count_by_themselves() {
        let (fix, cheat) = (Patch { name: "Fix".into(), default: true, ..Default::default() }, Patch { name: "Cheat".into(), ..Default::default() });
        let mut o = Options::default();
        assert!(o.has(&fix) && !o.has(&cheat));
        o.turn(&fix, false);
        o.turn(&cheat, true);
        assert!(!o.has(&fix) && o.has(&cheat));
        o.turn(&fix, true);
        o.turn(&cheat, false);
        assert_eq!(o, Options::default());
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
            assert!(c.list_file().ends_with(".txt") && c.runner().resolutions().first().is_none_or(|r| r.0 == 0));
        }
    }
}
