//! Games of the consoles, each played by a runner of its own: one program that shows only the game's window, downloaded
//! ahead of time (ui/ready.rs). What is the same for all of them is here; what is a console's own is in its `Runner`
//! (xbox360.rs, xbox.rs, psx.rs, ps2.rs, ps3.rs), and which console a file is for is told by consoles/detect.rs.
//!
//! What a runner needs is in a list in its repository (downloads.rs reads it): its `runtime`, the program itself,
//! unpacked into `runtime/` in the console's folder, and for some more.
//!
//! Games stay where they are: Pogue keeps a list of them (`games.json`), with the name and picture the game itself has.
pub use extras::Extra;
use crate::arch::Arch;
use crate::downloads::{entry, free_space, parse, Entry, Installed};
use crate::downloads::newer::Update;
use crate::jobs::Ctx;
use crate::netlimit::{self, Net};
use crate::others::{Game, Source};
use crate::{controllers, github, paths, play, util};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub mod detect;
pub mod extras;
pub mod system;
pub use system::System;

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
    /// The GameCube and the Wii.
    Nintendo,
    Psp,
    Dreamcast,
    Nds,
    /// What came on cartridges: the NES to the Nintendo 64, the Game Boys, the Master System and the Mega Drive.
    Cartridge,
    /// Classic adventures.
    Adventure,
    Flash,
    Linux,
}

impl Console {
    pub const ALL: [Console; 13] = [Console::Xbox360, Console::Xbox, Console::Psx, Console::Ps2, Console::Ps3, Console::Nintendo, Console::Psp, Console::Dreamcast,
                                    Console::Nds, Console::Cartridge, Console::Adventure, Console::Flash, Console::Linux];

    /// Its name by itself, as in a list. (name() is worded to stand before "game".)
    pub fn label(self) -> &'static str {
        match self {
            Console::Nintendo => t!("GameCube and Wii"),
            _ => self.name(),
        }
    }

    /// Its name, as in "{console} games".
    pub fn name(self) -> &'static str {
        match self {
            Console::Xbox360 => "Xbox 360",
            Console::Xbox => "Xbox",
            Console::Psx => "PlayStation",
            Console::Ps2 => "PlayStation 2",
            Console::Ps3 => "PlayStation 3",
            Console::Nintendo => t!("GameCube or Wii"),
            Console::Psp => "PSP",
            Console::Dreamcast => "Dreamcast",
            Console::Nds => "Nintendo DS",
            Console::Cartridge => t!("Nintendo or Sega"),
            Console::Adventure => t!("classic adventure"),
            Console::Flash => "Flash",
            Console::Linux => "Linux",
        }
    }
    pub fn source(self) -> Source {
        match self {
            Console::Xbox360 => Source::Xbox360,
            Console::Xbox => Source::Xbox,
            Console::Psx => Source::Psx,
            Console::Ps2 => Source::Ps2,
            Console::Ps3 => Source::Ps3,
            Console::Nintendo => Source::Nintendo,
            Console::Psp => Source::Psp,
            Console::Dreamcast => Source::Dreamcast,
            Console::Nds => Source::Nds,
            Console::Cartridge => Source::Cartridge,
            Console::Adventure => Source::Adventure,
            Console::Flash => Source::Flash,
            Console::Linux => Source::Linux,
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
            Console::Nintendo => &crate::standard::NINTENDO,
            Console::Psp => &crate::standard::PSP,
            Console::Dreamcast => &crate::standard::DREAMCAST,
            Console::Nds => &crate::standard::NDS,
            Console::Cartridge => &crate::standard::CARTRIDGE,
            Console::Adventure => &crate::standard::ADVENTURE,
            Console::Flash => &crate::standard::FLASH,
            Console::Linux => &crate::standard::LINUX,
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
    /// How long a game may take to close before it is killed. (Runners end one that doesn't within a few seconds, but on a
    /// busy computer their own process can take longer to go.)
    fn stop_wait(&self) -> Duration {
        Duration::from_secs(15)
    }
    /// Say which of a game's patches are Pogue's own rather than from elsewhere.
    fn mark_own(&self, _: Console, _: &Known, _: &mut [Patch]) {}
    /// Some of its patches count by themselves.
    fn has_fixes(&self) -> bool {
        false
    }
    /// The folders a game's saves are in, among the runner's own files.
    fn saves(&self, data: &Path, k: &Known) -> Vec<PathBuf>;
    /// The files and folders with a game's progress, for its earlier saves: from the data folder. Never saved states, nor
    /// what other games have in the same file.
    fn kept(&self, _: Console, data: &Path, k: &Known) -> Vec<String> {
        within(data, self.saves(data, k))
    }
    /// The same of what all its games share.
    fn shared(&self) -> &'static [&'static str] {
        &[]
    }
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
    /// Of what is on the console's hard disk, the files that go along when the game goes to another computer, as paths in
    /// the data folder: its updates and extra content, and the game itself if it is there. Only what is known to have been
    /// installed, never what a game or a player wrote there.
    fn goes_along(&self, _data: &Path, _k: &Known) -> Vec<PathBuf> {
        Vec::new()
    }
    /// Whether a file from another computer may be put at this place in the data folder.
    fn takes_in(&self, _place: &Path) -> bool {
        false
    }
    /// Whether such a place is one of this game's (its id), and no other's.
    fn is_place_of(&self, _place: &Path, _id: &str) -> bool {
        false
    }
    /// Put what came with a game (`files`, in the folder `from`) into the data folder. What is there already stays.
    fn take_in(&self, _: Console, from: &Path, files: &[PathBuf], data: &Path) -> Result<(), String> {
        files.iter().filter(|f| data.join(f).symlink_metadata().is_err()).try_for_each(|f| move_in(&from.join(f), &data.join(f)))
    }
    /// A place given to `add` that isn't a game but something the console needs: what to say once it was taken.
    fn take(&self, _: &Ctx, _: Console, _place: &Path) -> Option<Result<String, String>> {
        None
    }
    /// The extra content and updates at a place, for games that are elsewhere. A damaged one has no `place`. An error: the
    /// runner that is here is too old to know them.
    fn extras(&self, _: Console, _place: &Path) -> Result<Vec<Extra>, String> {
        Ok(Vec::new())
    }
    /// Whether this copy of a game takes an update. None: that can't be told.
    fn takes_update(&self, _: Console, _: &Known, _: &Extra) -> Option<extras::Takes> {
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
    /// Only the games of one of the consoles it plays, by its key.
    System(&'static str),
    /// Rarely wanted, and only for the games of these.
    MoreOf(&'static [&'static str]),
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
            When::System(s) => k.system == s,
            When::MoreOf(all) => all.contains(&k.system.as_str()),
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

/// A game's earlier saves (or those of what the console's games share), and where they are put back.
#[derive(Clone)]
pub struct Kept {
    pub history: crate::history::History,
    pub base: PathBuf,
    pub units: Vec<String>,
    pub shared: bool,
    pub player: usize,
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
    pub fn binary(self) -> PathBuf {
        self.dir().join(RUNTIME).join(self.runner().program())
    }
    /// The runner's own files: saves, patches, shaders and its log.
    pub fn data(self) -> PathBuf {
        self.place().join("data")
    }
    /// Where the data folders are: the player's, or in arcade mode the visitor's.
    pub fn place(self) -> PathBuf {
        crate::arcade::visitor().map_or_else(|| self.dir(), |v| v.join(self.source().key()))
    }
    pub fn cache(self) -> PathBuf {
        paths::gui_cache().join(self.source().key())
    }
    /// What the list is called where the offline installer leaves it.
    pub fn list_file(self) -> &'static str {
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
    pub fn has_program(self) -> bool {
        self.program_here()
    }
    fn program_here(self) -> bool {
        self.binary().is_file() && Arch::of_program(&self.binary()).is_none_or(|a| a == Arch::HERE)
    }
    pub fn installed(self) -> bool {
        self.program_here() && Installed::load(self.dir()).ready
    }

    /// The version of the console's own software that is in place.
    pub fn system_software(self) -> Option<String> {
        let command = self.runner().parts().iter().find_map(|p| p.given)?;
        let v = self.ask::<serde_json::Value>(self.command().arg(command)).ok()?;
        v["version"].as_str().filter(|v| !v.is_empty()).map(str::to_string)
    }

    /// The runner's version, for reports.
    pub fn version(self) -> Option<String> {
        Installed::load(self.dir()).parts.get(RUNTIME).map(|p| p.version.clone())
    }
}

// ---------------------------------------------------------------------------------------------------------- downloading

/// The versions of the game patches that pogue-data names, over those in the runners' own lists: newer ones need no
/// release of a runner or of Pogue. Lines as in downloads.rs, each name after its console's ("xbox360/patches").
pub const PINS_FILE: &str = "downloads_patches.txt";
const PINS_URL: &str = "https://raw.githubusercontent.com/geoffwoollams/pogue-data/main/downloads_patches.txt";
const PINS_VAR: &str = "POGUE_TEST_PATCHES_LIST";

/// A console's list with what `pins` has for it after it, where the last line of a name is the one that counts. Only patches:
/// the programs stay their runner's.
fn with_pins(mut list: String, pins: &str, console: &str) -> String {
    for line in pins.lines().map(str::trim) {
        let Some(line) = line.strip_prefix(console).and_then(|l| l.strip_prefix('/')) else { continue };
        if line.split_whitespace().next().is_some_and(|name| name.ends_with("patches")) {
            if !list.ends_with('\n') {
                list.push('\n');
            }
            list.push_str(line);
            list.push('\n');
        }
    }
    list
}

/// The pins as they are online, or as last seen when they can't be asked for: else older patches would take the place of
/// newer ones. A test of a runner's list gets none, unless it names its own.
fn pins(testing_the_list: bool) -> String {
    let test = std::env::var(PINS_VAR).ok().filter(|v| !v.is_empty());
    match &test {
        Some(p) if !p.contains("://") => return std::fs::read_to_string(p).unwrap_or_default(),
        None if testing_the_list => return String::new(),
        _ => {}
    }
    let kept = paths::gui_cache().join(PINS_FILE);
    match test.as_deref().map_or_else(|| crate::net::signed::list(PINS_URL), github::fetch_text_if_there) {
        Ok(text) => {
            let text = text.unwrap_or_default();
            let _ = std::fs::create_dir_all(paths::gui_cache()).and_then(|()| crate::util::write_atomic(&kept, text.as_bytes()));
            text
        }
        Err(_) => std::fs::read_to_string(kept).unwrap_or_default(),
    }
}

impl Console {
    fn test_list(self) -> Option<String> {
        std::env::var(self.runner().list_var()).ok().filter(|v| !v.is_empty())
    }

    fn read_list(self, text: &str) -> Vec<Entry> {
        parse(text, crate::selfinstall::version(), self.test_list().is_some() || std::env::var_os(PINS_VAR).is_some())
    }

    /// The list as it is online now; None when there is none, or it has no program in it for this Pogue.
    pub fn online_list(self) -> Result<Option<Vec<Entry>>, String> {
        let at = self.test_list();
        let text = match &at {
            Some(p) if !p.contains("://") => match std::fs::read_to_string(p) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                r => Some(r.map_err(|e| format!("{p}: {e}"))?),
            },
            // (the owner's desk leaves it, in arcade mode)
            None if crate::arcade::files::from() => std::fs::read_to_string(self.cache().join(self.list_file())).ok(),
            _ => match at.as_deref().map_or_else(|| crate::net::signed::list(self.runner().list_url()), github::fetch_text_if_there) {
                // (a build from this computer needs no list)
                Err(_) if crate::paths::DEV => std::fs::read_to_string(self.cache().join(self.list_file())).ok(),
                r => r?,
            },
        };
        // (one that an arcade's desk left has them already)
        let text = match text {
            Some(t) if !crate::arcade::files::from() && self.runner().parts().iter().any(|p| p.name.ends_with("patches")) => Some(with_pins(t, &pins(at.is_some()), self.source().key())),
            t => t,
        };
        let list = text.as_ref().map(|t| self.read_list(t));
        #[cfg(feature = "dev")]
        let list = Some(crate::dev::builds::with_local(self.source().key(), list.unwrap_or_default()));
        let list = list.filter(|l| entry(l, RUNTIME).is_ok());
        // (for when there is no internet)
        if let (Some(t), Some(_), false) = (&text, &list, crate::arcade::files::from()) {
            let _ = std::fs::create_dir_all(self.cache()).and_then(|()| crate::util::write_atomic(&self.cache().join(self.list_file()), t.as_bytes()));
        }
        NONE_FOR_HERE[self as usize].store(Arch::HERE != Arch::X86_64 && list.is_none(), Ordering::Relaxed);
        Ok(list)
    }

    /// The list the offline installer or an arcade's desk left.
    pub fn list_here(self) -> Vec<Entry> {
        std::fs::read_to_string(self.cache().join(self.list_file())).map(|t| self.read_list(&t)).unwrap_or_default()
    }

    /// What a part of it is called among those of all consoles: "psp/runtime".
    pub fn named(self, part: &str) -> String {
        format!("{}/{part}", self.source().key())
    }

    /// Whether this is its list.
    pub fn reads(self, text: &str) -> bool {
        entry(&self.read_list(text), RUNTIME).is_ok()
    }

    /// The list the offline installer left, if its files are there (or in place) too.
    fn offline_list(self) -> Option<Vec<Entry>> {
        let list = self.list_here();
        let have = Installed::load(self.dir());
        entry(&list, RUNTIME).ok()?;
        list.iter().all(|e| have.has(e) || self.cache().join(&e.sha256).is_file()).then_some(list)
    }

    /// There is something to download (looked up, for a runner that may not be out yet).
    pub fn is_out(self) -> bool {
        !self.may_not_be_out() || self.offline_list().is_some() || matches!(self.online_list(), Ok(Some(_)))
    }

    /// The same, or it couldn't be looked up: trying to download it says why, and it is tried again.
    pub fn may_be_out(self) -> bool {
        !self.may_not_be_out() || self.offline_list().is_some() || !matches!(self.online_list(), Ok(None))
    }

    /// About how much is downloaded for its games (nothing, when the offline installer left it here).
    pub fn download_size(self) -> u64 {
        if self.offline_list().is_some() { 0 } else { self.runner().parts().iter().map(|p| p.size).sum() }
    }

    /// The names of what an arcade's desk may send for it: all but what comes from the console's own maker.
    pub fn from_desk_parts(self) -> impl Iterator<Item = &'static str> {
        self.runner().parts().iter().filter(|p| p.given.is_none()).map(|p| p.name)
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
            // (the newest list that is here, when somebody near may have what it names)
            None => self.online_list().or_else(|e| Some(self.list_here()).filter(|l| !l.is_empty() && crate::net::source::may_give()).map(Some).ok_or(e))
                .map_err(|e| t!("couldn't get the list of downloads: {e}", e))?
                .ok_or_else(|| self.unsupported().unwrap_or_else(|| t!("what {console} games run on can't be downloaded at the moment: try again later", console)))?,
        };
        self.put_in_place(ctx, &list, first)?;
        // (what couldn't be got is tried again later)
        if let Err(e) = self.runner().refresh(self, first) {
            ctx.warning(e);
        }
        Ok(if first { t!("{console} games are ready to be added", console) } else { t!("What {console} games run on is up to date", console) })
    }

    /// Put in place what is in the list and not here yet, each part whole or not at all. `whole`: the list has all there is.
    pub fn put_in_place(self, ctx: &Ctx, list: &[Entry], whole: bool) -> Result<(), String> {
        let console = self.name();
        let _one = util::alone_unless(self.source().key(), &|| ctx.cancelled()).or_else(|e| {
            ctx.line(e);
            Ok::<_, String>(None)
        })?;
        if ctx.cancelled() {
            return Err(crate::downloads::stopped());
        }
        let mut have = Installed::load(self.dir());
        if !self.program_here() {
            have.parts.remove(RUNTIME);
        }
        let (stop, cache) = (|| ctx.cancelled(), self.cache());
        let todo: Vec<(&Part, &Entry, String)> = self.runner().parts().iter().filter_map(|p| Some((p, entry(list, p.name).ok()?, self.named(p.name)))).filter(|(_, e, _)| !have.has(e)).collect();
        if !todo.is_empty() {
            ctx.step(t!("Downloading ({size})", size = util::human_size(todo.iter().map(|(p, ..)| p.size).sum())));
        }
        let ways: Vec<Update> = todo.iter().map(|(p, e, name)| Update::look(&stop, name, e, &cache, p.size, Vec::new())).collect();
        let mut all = ways.iter().map(Update::size).sum::<u64>().max(1);
        let mut done = 0;
        for ((p, e, name), way) in todo.iter().zip(ways) {
            let mut size = way.size();
            let step = |all: u64| ctx.step(if p.given.is_some() { t!("Downloading the {console}'s own software from Sony ({size})", console, size = util::human_size(p.size)) } else { t!("Downloading ({size})", size = util::human_size(all)) });
            step(all);
            let got = way.fetch(&stop, &|l| ctx.line(l), self.test_list().is_some(), &mut |n, of| {
                if of != size.max(1) {
                    (all, size) = ((all - size.min(all) + of).max(1), of);
                    step(all);
                }
                ctx.progress(Some(((done + n.min(size)) as f32 / all as f32).min(1.0)));
            })
                .and_then(|got| {
                    let f = &got.file;
                    if let Some(command) = p.given {
                        // (a newer one that the player brought stays)
                        if self.system_software().is_some_and(|v| crate::github::newer(&v, &e.version)) {
                            let _ = std::fs::remove_file(f);
                            return have.set(e);
                        }
                        ctx.step(t!("Installing the {console}'s own software", console));
                        self.ask_with_progress::<serde_json::Value>(ctx, self.command().arg(command).arg(f).arg("--progress"))?;
                        got.keep(name, e);
                        return have.set(e);
                    }
                    put(f, &self.dir().join(p.into), if p.name == RUNTIME { self.runner().program() } else { "" }, p.only)?;
                    got.keep(name, e);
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
            done += size;
        }
        if !have.ready && (whole || self.runner().parts().iter().all(|p| p.optional || have.parts.contains_key(p.name))) {
            have.ready = true;
            have.save()?;
        }
        Ok(())
    }

    /// Whether something newer than what is in place is out.
    pub fn outdated(self) -> Result<bool, String> {
        crate::net::signed::asked()?;
        let have = Installed::load(self.dir());
        Ok(self.online_list()?.is_some_and(|l| l.iter().any(|e| !have.has(e))))
    }
}

/// Unpack an archive (or `only` a part of it) over the folder `to`; `program` must be in it. A game
/// that is running keeps the files it has open.
fn put(archive: &Path, to: &Path, program: &str, only: Option<(&str, u32)>) -> Result<(), String> {
    let new = to.with_file_name(format!(".{}.new.{}", to.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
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
        util::put_in_place(&new, to).map_err(|e| format!("{}: {e}", to.display()))
    })();
    let _ = std::fs::remove_dir_all(&new);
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
        use std::os::unix::process::CommandExt;
        use std::sync::mpsc::RecvTimeoutError;
        // (a group of its own: what it starts is ended with it)
        let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn()
            .map_err(|e| t!("couldn't start {command}: {error}", command = self.binary().display(), error = e))?;
        let mut stderr = child.stderr.take().unwrap();
        let errors = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = stderr.read_to_end(&mut b);
            String::from_utf8_lossy(&b).to_string()
        });
        let mut said = String::new();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || std::io::BufReader::new(out).lines().map_while(Result::ok).try_for_each(|l| tx.send(l)));
        // Cancel is looked for also while the runner says nothing
        let end = |child: &mut std::process::Child| {
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
            Err(crate::downloads::stopped())
        };
        loop {
            if ctx.cancelled() {
                return end(&mut child);
            }
            match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(line) => match progress_line(&line) {
                    Some(p) => ctx.progress(p),
                    None => said += &(line + "\n"),
                },
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        let status = loop {
            if ctx.cancelled() {
                return end(&mut child);
            }
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(s) => break s,
                None => std::thread::sleep(std::time::Duration::from_millis(50)),
            }
        };
        let errors = errors.join().unwrap_or_default();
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
    #[serde(deserialize_with = "crate::util::mended")]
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
    /// The Xbox 360: which disc each of those is. (0: it doesn't say. None at all: its runner didn't.)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disc_numbers: Vec<u32>,
    /// The PlayStations and the Xbox 360: how many discs the game has.
    #[serde(skip_serializing_if = "is_zero")]
    pub disc_count: u32,
    /// The Xbox 360: which pressing of the game its disc is, and how much extra content that disc has (an older runner doesn't say).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub media_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disc_extras: Option<u32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub region: String,
    /// Of an adventure: how far it can be played.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub support: String,
    /// What a game was made with, as far as it is known.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub engine: String,
    /// What it was made for, from a runner that plays the games of several consoles.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    /// The first one: a copy-protected game without the small file it needs beside it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_sbi: bool,
    /// The third: what it is ("disc", "image", "installed", "package"), its name in other languages, and what an
    /// encrypted image's key is ("missing", "invalid").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// Linux games: whether its file may be run as a program, and whether the player has said that it may.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub allowed: bool,
    /// Linux games: the folder that was added, when this was the only game in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub within: Option<PathBuf>,
    #[serde(skip_serializing, deserialize_with = "mended_names")]
    pub names: BTreeMap<String, String>,
    #[serde(skip_serializing)]
    pub key: String,
    #[serde(skip_serializing)]
    pub playable: Option<bool>,
}

fn mended_names<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeMap<String, String>, D::Error> {
    let all = BTreeMap::<String, String>::deserialize(d)?;
    Ok(all.into_iter().map(|(k, v)| (k, util::unmangled(&v).unwrap_or(v))).collect())
}

/// (another console's runner has something else under that name)
fn edition<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_u64().and_then(|n| n.try_into().ok()))
}

/// A file that goes to another computer with a game: its place in the data folder there, and which part of the file here it is
/// (where that starts, and how long it is), if not all of it.
pub struct Along {
    pub file: PathBuf,
    pub place: String,
    pub part: Option<(u64, u64)>,
}

impl Along {
    pub fn size(&self) -> u64 {
        let there = self.file.metadata().map_or(0, |m| m.len());
        self.part.map_or(there, |(_, n)| n.min(there))
    }
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl Known {
    /// The folder of a game that isn't in one file.
    pub(crate) fn folder(&self) -> Option<&Path> {
        self.folder_if(self.path.is_dir())
    }
    fn folder_if(&self, is_folder: bool) -> Option<&Path> {
        if is_folder {
            return Some(&self.path);
        }
        self.path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("default.xex")).then(|| self.path.parent()).flatten()
    }
}

/// Move a file to its place, over one that is there.
pub fn move_in(from: &Path, to: &Path) -> Result<(), String> {
    let bad = |e: std::io::Error| format!("{}: {e}", to.display());
    std::fs::create_dir_all(to.parent().unwrap_or(Path::new("/"))).map_err(bad)?;
    std::fs::rename(from, to).or_else(|_| std::fs::copy(from, to).map(|_| ())).map_err(bad)
}

/// Paths as they are from this folder.
pub fn within(data: &Path, all: Vec<PathBuf>) -> Vec<String> {
    all.iter().filter_map(|p| Some(p.strip_prefix(data).ok()?.to_str()?.to_string())).collect()
}

/// What plays such games, if it is here: nothing in these files or folders says by itself what they are.
fn to_ask(p: &Path) -> Vec<Console> {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut all = if p.is_dir() {
        // (a program for Windows among them is a Windows game, unless it is an adventure)
        let windows = std::fs::read_dir(p).into_iter().flatten().flatten().any(|e| crate::wingames::is_windows_program(&e.path()));
        if windows { vec![Console::Adventure] } else { vec![Console::Adventure, Console::Linux] }
    } else if ext == "7z" {
        vec![Console::Cartridge, Console::Nds]
    } else {
        let mut start = [0u8; 4];
        let read = p.is_file() && std::fs::File::open(p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut start)).is_ok();
        // (a program, or GOG's and other shops' installers and start scripts)
        if read && (&start == b"\x7fELF" || start.starts_with(b"#!") && ["", "sh"].contains(&ext.as_str())) { vec![Console::Linux] } else { Vec::new() }
    };
    all.retain(|c| c.installed());
    all
}

/// Whether there is something to ask about this, which takes a moment.
pub fn may_know(p: &Path) -> bool {
    !to_ask(p).is_empty()
}

/// The console that knows this file or folder, and what it says of it. `itself`: not the games in the folders below it.
pub fn who_knows(p: &Path, itself: bool) -> Option<(Console, Known)> {
    let real = p.canonicalize().ok()?;
    to_ask(p).into_iter().find_map(|c| {
        let all = c.info(&real).ok()?;
        let fits = |k: &Known| (k.path.starts_with(&real) && !itself || k.path == real) && !["unsupported", "unknown"].contains(&k.support.as_str());
        Some((c, all.into_iter().find(fits)?))
    })
}

/// Which of those that are asked are here, for whoever remembers their answers.
pub fn askable() -> u32 {
    [Console::Adventure, Console::Linux, Console::Cartridge, Console::Nds].iter().enumerate().map(|(i, c)| u32::from(c.installed()) << i).sum()
}

/// Held while a list of games is read, changed and written: games are added by several threads.
/// Another copy of Pogue may add some at the same time, too.
pub(crate) fn lock_games() -> (std::sync::MutexGuard<'static, ()>, Option<util::Alone>) {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    (ONE.lock().unwrap_or_else(|e| e.into_inner()), util::alone("games"))
}

/// Whether two files are copies of the same disc: as large, and the same in a few places.
fn same_disc(a: &Path, b: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let data = |p: &Path| if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cue")) { detect::cue_files(p).into_iter().next() } else { Some(p.to_path_buf()) };
    let (Some(a), Some(b)) = (data(a), data(b)) else { return false };
    let size = |p: &Path| p.metadata().ok().filter(|m| m.is_file()).map(|m| m.len());
    let Some(len) = size(&a).filter(|l| size(&b) == Some(*l)) else { return false };
    let (Ok(mut a), Ok(mut b)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let mut part = |at: u64| {
        let read = |f: &mut std::fs::File| {
            let mut out = Vec::new();
            f.seek(SeekFrom::Start(at)).and_then(|_| f.take(64 << 10).read_to_end(&mut out)).ok().map(|_| out)
        };
        read(&mut a).is_some_and(|x| read(&mut b) == Some(x))
    };
    (0..16).all(|n| part(len / 16 * n))
}

pub fn write_json(file: &Path, what: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(what).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(file.parent().unwrap_or(file)).and_then(|_| util::write_atomic(file, &json)).map_err(|e| format!("{}: {e}", file.display()))
}

pub fn read_json<T: serde::de::DeserializeOwned + Default>(file: &Path) -> T {
    std::fs::read(file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

impl Console {
    pub(crate) fn games_file(self) -> PathBuf {
        self.dir().join("games.json")
    }
    pub fn games(self) -> BTreeMap<String, Known> {
        self.games_kept().as_ref().clone()
    }

    /// The same, read again only when the file is another one: it is asked for once for each game of a library.
    fn games_kept(self) -> Arc<BTreeMap<String, Known>> {
        use std::os::unix::fs::MetadataExt;
        type Kept = ((u64, u64, i64, i64), Arc<BTreeMap<String, Known>>);
        static KEPT: Mutex<BTreeMap<PathBuf, Kept>> = Mutex::new(BTreeMap::new());
        let file = self.games_file();
        let Ok(m) = std::fs::metadata(&file) else { return Default::default() };
        let stamp = (m.ino(), m.len(), m.ctime(), m.ctime_nsec());
        if let Some((_, games)) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).get(&file).filter(|k| k.0 == stamp) {
            return games.clone();
        }
        let games: Arc<BTreeMap<String, Known>> = Arc::new(read_json(&file));
        // (one written just now may be written again without its time telling)
        let old = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).is_ok_and(|n| n.as_secs() as i64 - m.ctime() > 2);
        if old {
            KEPT.lock().unwrap_or_else(|e| e.into_inner()).insert(file, (stamp, games.clone()));
        }
        games
    }

    /// The games, to change and write them again.
    /// The same for who has to know whether that is all of them: an error if the list can't be read.
    pub(crate) fn games_read(self) -> Result<BTreeMap<String, Known>, ()> {
        match std::fs::read(self.games_file()) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            d => serde_json::from_slice(&d.map_err(|_| ())?).map_err(|_| ()),
        }
    }

    pub(crate) fn games_to_change(self) -> Result<BTreeMap<String, Known>, String> {
        util::json_to_change(&self.games_file())
    }

    pub fn to_game(self, id: &str, k: &Known) -> Game {
        let id = format!("{}:{id}", self.source().key());
        // (what may not answer isn't asked whether it is a folder)
        let is_folder = crate::playable::is_folder(&id, &k.path).unwrap_or_else(|| k.path.extension().is_none());
        Game {
            id,
            source: self.source(),
            title: k.name.clone(),
            icon: k.icon.clone().filter(|i| i.is_file()),
            cover: None,
            wide: None,
            dir: k.folder_if(is_folder).or(k.path.parent()).map(Path::to_path_buf),
            prefix: None,
            launch: Vec::new(),
            uninstall: None,
            open_launcher: None,
            matcher: Default::default(),
            kind: None,
            system: System::from_key(&k.system),
            known: None,
            version: None,
            extras: Vec::new(),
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

    /// Where a game is played from: Linux's write beside themselves, the others' files are only read.
    #[cfg(feature = "dev")]
    fn own_place(self, place: &Path) -> Result<PathBuf, String> {
        match self {
            Console::Linux if place.is_file() => crate::dev::own_program(place),
            Console::Linux => crate::dev::own_place(place, crate::gamesdir::LINUX),
            _ => Ok(place.to_path_buf()),
        }
    }

    /// Add the games at these places (each a file, or a folder with some in it) to the library.
    pub fn add(self, ctx: &Ctx, places: &[PathBuf], launcher: bool) -> Result<String, String> {
        let (mut added, mut failed, mut taken): (Vec<Game>, Vec<String>, Vec<String>) = Default::default();
        let mut extras: Vec<Extra> = Vec::new();
        for (i, p) in places.iter().enumerate() {
            if i > 0 && ctx.cancelled() {
                break;
            }
            let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            ctx.step(t!("Looking at {name}", name));
            ctx.progress((places.len() > 1).then(|| i as f32 / places.len() as f32));
            let place = p.canonicalize().unwrap_or_else(|_| p.clone());
            #[cfg(feature = "dev")]
            let place = match self.own_place(&place) {
                Ok(p) => p,
                Err(e) => {
                    failed.push(format!("{name}: {e}")); // not translated: PogueDev's
                    continue;
                }
            };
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
            let wrong = failed.len();
            let more = self.take_extras(ctx, &place, found.is_empty(), &mut failed);
            // (the player wants these, also when they were here before)
            crate::extras::back(self, &more);
            if found.is_empty() && more.is_empty() && failed.len() == wrong {
                failed.push(t!("{name}: {message}", name, message = t!("no {console} game was found in it", console = self.name())));
            }
            extras.extend(more);
            let mut some = Vec::new();
            let alone = found.len() == 1 && self == Console::Linux && place.is_dir();
            for mut k in found {
                k.within = alone.then(|| place.clone());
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
            self.sort_out(&some);
            let discs = self.installers(&mut some);
            let one = lock_games();
            let mut all = self.games_to_change()?;
            for k in some {
                let out = [self.base(&k), self.out_as(&k)];
                crate::folders::Kept::change(|kept| kept.removed.retain(|r| r.0 != self.source().key() || !out.contains(&r.1)));
                let id = self.runner().keep(&mut all, k);
                let game = self.to_game(&id, &all[&id]);
                added.retain(|g| g.id != game.id);
                added.push(game);
            }
            write_json(&self.games_file(), &all)?;
            drop(one);
            for d in discs {
                let more = self.take_extras_on(ctx, &d, &mut failed);
                crate::extras::back(self, &more);
                extras.extend(more);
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
        self.ask_about_updates();
        taken.extend(extras::added(self, &extras));
        for what in &taken {
            ctx.line(what.clone());
        }
        let done = match (added.as_slice(), failed.is_empty()) {
            ([], true) if !taken.is_empty() => return Ok(taken.join("\n")),
            // (with what was taken all the same)
            ([], _) => Err(failed.iter().chain(&taken).cloned().collect::<Vec<_>>().join("\n")),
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
        let mut all: Vec<Known> = match self.ask(&mut cmd) {
            // (most say so as an error: what else is there may still be of use)
            Err(e) if e == t!("no {console} game was found in it", console = self.name()) => Vec::new(),
            all => all?,
        };
        // (an older runner may take extra content for a game)
        all.retain(|k| detect::content_of(&k.path).or_else(|| detect::content_of(&k.path.join("default.xbe"))).is_none());
        if self == Console::Adventure {
            // (the versions a folder may be, the likeliest first)
            let mut seen = std::collections::HashSet::new();
            all.retain(|k| seen.insert(k.path.clone()));
        }
        Ok(all)
    }

    /// Its games' ids and files.
    pub fn places(self) -> Vec<(String, PathBuf)> {
        self.games().into_iter().map(|(id, k)| (format!("{}:{id}", self.source().key()), k.path)).collect()
    }

    /// The same with every disc of each.
    pub fn places_of_discs(self) -> BTreeMap<String, Vec<PathBuf>> {
        self.games().into_iter().map(|(id, k)| (format!("{}:{id}", self.source().key()), if k.discs.is_empty() { vec![k.path] } else { k.discs })).collect()
    }

    /// What a game is called by when no other is in the library.
    pub fn base(self, k: &Known) -> String {
        self.runner().keep(&mut BTreeMap::new(), k.clone())
    }

    /// Add what was found in a library folder, quietly: a game that is there already stays as it is, unless its file is
    /// gone or this is another of its discs, and one the player took out stays out. `each` gets what became of every
    /// place, and the names of the new games.
    pub fn add_found(self, places: &[PathBuf], each: &mut dyn FnMut(crate::folders::Took, Vec<String>)) {
        let key = self.source().key();
        for p in places {
            let place = p.canonicalize().unwrap_or_else(|_| p.clone());
            let (mut ids, mut new, mut failed) = (Vec::new(), Vec::new(), None);
            #[cfg(feature = "dev")]
            let place = match self.own_place(&place) {
                Ok(p) => p,
                Err(e) => {
                    each(crate::folders::Took { place: p.clone(), ids, failed: Some(e), extra: false }, new);
                    continue;
                }
            };
            let found = self.info(&place);
            // (a game's own folder may have some beside its program)
            let of_folder = place.parent().filter(|_| place.file_name().is_some_and(|n| detect::is_program_name(&n.to_string_lossy())));
            let mut wrong = Vec::new();
            let before = self.known_extras();
            let extras = self.take_extras(&Ctx::quiet(), of_folder.unwrap_or(&place), found.as_ref().is_ok_and(|f| f.is_empty()), &mut wrong);
            if found.as_ref().is_ok_and(|f| f.is_empty()) && !wrong.is_empty() {
                failed = Some(wrong.remove(0));
            } else if found.as_ref().is_ok_and(|f| f.is_empty()) && extras.is_empty() {
                failed = Some(t!("no {console} game was found in it", console = self.name()).to_string());
            }
            let fresh: Vec<Extra> = extras.iter().filter(|e| !before.iter().any(|b| b.path == e.path || b.place == e.place)).cloned().collect();
            crate::extras::back(self, &fresh);
            let mut extra = !extras.is_empty() && found.as_ref().is_ok_and(|f| f.is_empty());
            let mut found = found.unwrap_or_else(|e| {
                failed = Some(e);
                Vec::new()
            });
            // (nothing comes back with a game that the player took out)
            let mut left: Vec<Known> = found.clone();
            let out = crate::folders::Kept::load();
            left.retain(|k| !out.has(key, &self.base(k)) && !out.has(key, &self.out_as(k)));
            let discs = self.installers(&mut left);
            found.retain(|k| !discs.contains(&k.path));
            let alone = found.len() == 1 && self == Console::Linux && place.is_dir();
            for mut k in found {
                k.within = alone.then(|| place.clone());
                if k.name.trim().is_empty() {
                    k.name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
                }
                let k = match self.runner().prepare(&Ctx::quiet(), self, k) {
                    Ok(Some(k)) => k,
                    Ok(None) => continue,
                    Err(e) => {
                        failed = Some(e);
                        continue;
                    }
                };
                let kept = crate::folders::Kept::load();
                if kept.has(key, &self.base(&k)) || kept.has(key, &self.out_as(&k)) {
                    continue;
                }
                let name = k.name.clone();
                self.sort_out(std::slice::from_ref(&k));
                let _one = lock_games();
                let mut all = match self.games_to_change() {
                    Ok(all) => all,
                    Err(e) => {
                        failed = Some(e);
                        continue;
                    }
                };
                let before = all.clone();
                let (id, is_new) = self.join(&mut all, k, &|id, p| crate::folders::is_there(&format!("{key}:{id}"), p));
                if all != before {
                    if let Err(e) = write_json(&self.games_file(), &all) {
                        failed = Some(e);
                        continue;
                    }
                }
                ids.push(format!("{key}:{id}"));
                new.extend(is_new.then_some(name));
            }
            for d in discs {
                let mut wrong = Vec::new();
                let on_it = self.take_extras_on(&Ctx::quiet(), &d, &mut wrong);
                let fresh: Vec<Extra> = on_it.iter().filter(|e| !before.iter().any(|b| b.is(e) || b.place == e.place)).cloned().collect();
                crate::extras::back(self, &fresh);
                if ids.is_empty() {
                    extra |= !on_it.is_empty();
                    failed = failed.or(wrong.into_iter().next());
                } else if d != place {
                    // (it was a game until now)
                    each(crate::folders::Took { place: d, ids: Vec::new(), failed: wrong.into_iter().next(), extra: true }, Vec::new());
                }
            }
            each(crate::folders::Took { place: p.clone(), ids, failed, extra }, new);
        }
        self.ask_about_updates();
    }

    /// What a game is called by among those the player took out.
    fn out_as(self, k: &Known) -> String {
        if self == Console::Xbox360 { crate::xbox360::out_as(k) } else { self.base(k) }
    }

    /// Before these are put among the games there are: which discs those with their ids are.
    fn sort_out(self, with: &[Known]) {
        if self == Console::Xbox360 && !with.is_empty() {
            crate::xbox360::sort_out(self, &with.iter().map(|k| k.title_id.clone()).collect::<Vec<_>>());
        }
    }

    /// Those of these that aren't games, but discs that only install extra content for one.
    fn installers(self, some: &mut Vec<Known>) -> Vec<PathBuf> {
        if self == Console::Xbox360 && !some.is_empty() { crate::xbox360::installers(self, some) } else { Vec::new() }
    }

    /// Put a game that was found among those there are. Its id, and whether it is new. `there`: whether a game's file is.
    fn join(self, all: &mut BTreeMap<String, Known>, mut k: Known, there: &dyn Fn(&str, &Path) -> bool) -> (String, bool) {
        if self == Console::Xbox360 {
            return crate::xbox360::join(all, k, there);
        }
        let base = self.base(&k);
        let files = |k: &Known| if k.discs.is_empty() { vec![k.path.clone()] } else { k.discs.clone() };
        // (the original Xbox's games come in editions, which are games of their own)
        let same: Vec<String> = all.iter().filter(|(_, o)| self.base(o) == base && (self != Console::Xbox || o.version == k.version)).map(|(id, _)| id.clone()).collect();
        let Some(id) = same.iter().find(|id| files(&all[*id]).contains(&k.path)).or(same.first()).cloned() else {
            return (self.runner().keep(all, k), true);
        };
        let old = all[&id].clone();
        // (`there` knows of a game's first file only)
        // (nor is extra content a game, as an earlier Pogue thought)
        let is_here = |f: &PathBuf| if *f == old.path { there(&id, f) && detect::content_of(f).is_none() } else { f.exists() };
        let (here, gone): (Vec<PathBuf>, Vec<PathBuf>) = files(&old).into_iter().partition(is_here);
        if here.is_empty() {
            k.icon = k.icon.or(old.icon);
            all.insert(id.clone(), k);
            return (id, false);
        }
        let new: Vec<PathBuf> = files(&k).into_iter().filter(|f| !here.contains(f) && !here.iter().any(|h| same_disc(h, f))).collect();
        if !new.is_empty() && k.disc_count > 1 {
            // (one that was moved takes the place of the one that is gone)
            let moved = |g: &&PathBuf| new.iter().any(|n| n.file_name() == g.file_name());
            let mut discs: Vec<PathBuf> = here.iter().chain(gone.iter().filter(|g| !moved(g))).chain(&new).cloned().collect();
            discs.sort_by_key(|d| d.file_name().map(|n| n.to_string_lossy().to_lowercase()));
            let mut o = old.clone();
            o.disc_count = o.disc_count.max(k.disc_count);
            o.path = discs.iter().find(|d| !gone.contains(d)).unwrap_or(&discs[0]).clone();
            o.discs = discs;
            all.insert(id.clone(), o);
        } else if !here.contains(&old.path) {
            all.insert(id.clone(), Known { path: here[0].clone(), ..old });
        }
        (id, false)
    }

    /// Whether the player has to say first that this program from a file may run.
    pub fn asks_first(self, id: &str) -> bool {
        self == Console::Linux && self.known(id).is_some_and(|k| k.executable == Some(false) && !k.allowed)
    }

    pub fn allow(self, id: &str) -> Result<(), String> {
        let _one = lock_games();
        let mut all = self.games_to_change()?;
        if let Some(k) = all.get_mut(id) {
            k.allowed = true;
            // (one that was sent has no program in its folder that may be run, and it may start others)
            if let Some(d) = &k.within {
                crate::removal::unchanged(d, || crate::bundle::let_programs_run(d));
            }
        }
        write_json(&self.games_file(), &all)
    }

    pub fn known(self, id: &str) -> Option<Known> {
        self.games_kept().get(id).cloned()
    }

    /// Whose earlier saves there are of a game: a history, where it is, what is in it, and whether all games share it.
    pub fn histories(self, id: &str, k: &Known, player: usize) -> Vec<Kept> {
        let r = self.runner();
        let base = self.data_of(player);
        let mut all = Vec::new();
        if r.names_folders(k) {
            all.push(Kept { history: crate::history::History::of(id, player), units: r.kept(self, &base, k), base: base.clone(), shared: false, player });
        }
        if !r.shared().is_empty() {
            let units = r.shared().iter().map(|s| s.to_string()).collect();
            all.push(Kept { history: crate::history::History::of(&format!("{}+shared", self.source().key()), player), units, base, shared: true, player });
        }
        all
    }

    /// After a game has ended: its saves are copied, if they changed.
    pub fn keep_saves(self, id: &str, k: &Known, players: usize) {
        (1..=players).for_each(|n| self.keep_saves_of(id, k, n));
    }

    /// The same for one player.
    pub fn keep_saves_of(self, id: &str, k: &Known, player: usize) {
        for h in self.histories(id, k, player) {
            if let Err(e) = h.history.take(&h.base, &h.units) {
                eprintln!("pogue: the saves weren't copied: {e}");
            }
        }
    }

    /// The data folder that is the owner's, also while a visitor plays.
    pub fn own_data(self) -> PathBuf {
        self.dir().join("data")
    }

    /// What goes along from the console's hard disk when a game goes to another computer.
    pub fn goes_along(self, k: &Known) -> Vec<Along> {
        let data = self.own_data();
        if !self.runner().names_folders(k) {
            return Vec::new();
        }
        let real = data.canonicalize().unwrap_or_default();
        let whole = |(file, place): (PathBuf, String)| Along { file, place, part: None };
        let mut all: Vec<Along> = self.runner().goes_along(&data, k).into_iter().filter(|p| self.takes_in(p)).filter_map(|p| {
            let f = data.join(&p);
            // (no link, and in no folder that is one)
            let its_own = f.canonicalize().is_ok_and(|f| f == real.join(&p) && f.is_file());
            its_own.then(|| Some(whole((f, p.to_str()?.to_string()))))?
        }).collect();
        // (those that are files of the player's are installed there)
        for e in self.extras_to_start(k) {
            if self.takes_in(Path::new(&e.place)) && !all.iter().any(|a| a.place.eq_ignore_ascii_case(&e.place)) {
                match e.path.is_dir() {
                    true => all.extend(crate::bundle::files_in(&e.path).into_iter().map(|(p, r)| whole((p, format!("{}/{r}", e.place))))),
                    // (of a disc, only what is known to lie on it in one piece)
                    false if !e.inside.is_empty() => all.extend(e.part.map(|part| Along { file: e.path, place: e.place, part: Some(part) })),
                    false => all.push(whole((e.path, e.place))),
                }
            }
        }
        all
    }

    /// Whether a game's file may go to, or come from, another computer at this place in the data folder.
    pub fn takes_in(self, place: &Path) -> bool {
        place.components().all(|c| matches!(c, std::path::Component::Normal(_))) && self.runner().takes_in(place)
    }

    /// Put what came with a game from another computer on the console's hard disk: `files`, in the folder `from`. `ids`: what
    /// the game itself says it is. Nothing comes for any other.
    pub fn take_in(self, from: &Path, files: &[PathBuf], ids: &[String]) -> Result<(), String> {
        if let Some(f) = files.iter().find(|f| !self.takes_in(f) || !ids.iter().any(|id| self.runner().is_place_of(f, id))) {
            return Err(t!("a file that can't be put anywhere safe: {file}", file = f.display()));
        }
        self.runner().take_in(self, from, files, &self.own_data())
    }

    /// The game whose file this is.
    pub fn game_at(self, path: &Path) -> Option<String> {
        self.games().into_iter().find(|(_, k)| k.path == path).map(|(id, _)| id)
    }

    /// Change what is kept about a game.
    pub fn change(self, id: &str, how: impl FnOnce(&mut Known)) -> Result<(), String> {
        let _one = lock_games();
        let mut all = self.games_to_change()?;
        let Some(k) = all.get_mut(id) else { return Ok(()) };
        how(k);
        write_json(&self.games_file(), &all)
    }

    /// How much room a game takes on the console's hard disk, besides its saves.
    pub fn installed_size(self, id: &str) -> Option<u64> {
        let k = self.known(id).filter(|k| self.runner().names_folders(k))?;
        let all = self.all_data().into_iter().flat_map(|d| self.runner().installed(&d, &k));
        Some(crate::instances::size_of(all)).filter(|s| *s > 0)
    }

    pub fn notes(self, id: &str) -> Vec<String> {
        self.known(id).map(|k| self.runner().notes(self, id, &k).into_iter().chain(self.extra_notes(&k)).collect()).unwrap_or_default()
    }

    /// The saves that are here of a game which isn't in the library.
    pub fn saves_of_title(self, title_id: &str) -> Vec<PathBuf> {
        let k = Known { title_id: title_id.into(), ..Default::default() };
        if !self.runner().names_folders(&k) {
            return Vec::new();
        }
        self.all_data().iter().flat_map(|d| self.runner().saves(d, &k)).filter(|p| p.exists()).collect()
    }

    /// Take a game out of the library. Its files stay; its saves, and what it installed, go if the player wants them to, in the
    /// way `take` has: to the Trash, or deleted.
    /// An error means that it is still there. What couldn't be deleted of it is returned, once it is out.
    pub fn remove(self, id: &str, saves: bool, installed: bool, take: &dyn Fn(&Path) -> Result<(), String>) -> Result<Vec<String>, String> {
        let one = lock_games();
        let mut all = self.games_to_change()?;
        let Some(k) = all.remove(id) else { return Ok(Vec::new()) };
        write_json(&self.games_file(), &all)?;
        drop(one);
        let mut left = Vec::new();
        crate::extras::put_out(self, &self.base(&k), &self.known_extras().into_iter().filter(|e| e.is_for(&k)).collect::<Vec<_>>());
        // (a library folder that has it doesn't bring it back)
        let settings = crate::settings::Settings::load();
        if settings.watch_games_folder || !settings.library_folders.is_empty() {
            crate::folders::Kept::change(|kept| {
                kept.removed.insert((self.source().key().into(), self.out_as(&k), k.name.clone()));
            });
        }
        if let Some(i) = k.icon.as_ref().filter(|i| all.values().all(|o| o.icon.as_ref() != Some(i))) {
            let _ = std::fs::remove_file(i);
        }
        let game = format!("{}:{id}", self.source().key());
        crate::others::remove_launcher(&game);
        let _ = std::fs::remove_file(paths::play_dir().join(format!("{game}.json")));
        let mut options = Options::all(self);
        if options.remove(id).is_some() {
            left.extend(Options::save_all(self, &options).err());
        }
        crate::instances::Seats::forget(self, id);
        controllers::Choice::forget(&game);
        (2..=crate::instances::MOST).for_each(|n| drop(std::fs::remove_file(paths::play_dir().join(format!("{}.json", controllers::key_of(&game, n))))));
        if saves {
            left.extend((1..=self.all_data().len()).filter_map(|n| crate::history::History::of(&game, n).give(take).err()));
        }
        if self == Console::Linux && all.values().all(|o| o.path != k.path) {
            self.all_data().iter().for_each(|d| forget_unpacked(&d.join("unpacked"), &k.path));
        }
        // (another copy of the game in the library has the same saves)
        if self.runner().names_folders(&k) && all.values().all(|o| o.title_id != k.title_id) {
            let r = self.runner();
            for data in self.all_data() {
                left.extend(r.leftovers(&data, &k).iter().filter_map(|f| util::delete(f).err()));
                let mut go = Vec::new();
                go.extend(if saves { r.saves(&data, &k) } else { Vec::new() });
                go.extend(if installed { r.installed(&data, &k) } else { Vec::new() });
                left.extend(go.iter().filter(|f| f.exists()).filter_map(|f| take(f).err()));
            }
        }
        Ok(left)
    }
}

/// Removes what linux-pogue unpacked of an AppImage, or of those in this folder: `<mark>.from` says whose the folders `<mark>-…` are.
fn forget_unpacked(all: &Path, game: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let there = || std::fs::read_dir(all).into_iter().flatten().flatten().map(|e| e.path());
    for from in there().filter(|p| p.extension().is_some_and(|e| e == "from")) {
        let whose = std::fs::read(&from).unwrap_or_default();
        let whose = whose.split(|b| *b == 0).next().unwrap_or_default();
        let Some(mark) = from.file_stem().and_then(|m| m.to_str()).filter(|_| Path::new(std::ffi::OsStr::from_bytes(whose)).starts_with(game)) else { continue };
        let its = |p: &PathBuf| p.file_name().and_then(|n| n.to_str()?.strip_prefix(mark)).is_some_and(|rest| rest.starts_with('-'));
        // (one that is left is still known as its, and goes once the AppImage does)
        if there().filter(its).all(|p| std::fs::remove_dir_all(p).is_ok()) {
            let _ = std::fs::remove_file(&from);
        }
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
    /// The names of those that can't be on together with it.
    pub clashes: Vec<String>,
    /// What can be chosen in it.
    pub values: Vec<PatchValue>,
    /// One of Pogue's own (`Runner::mark_own`).
    #[serde(skip)]
    pub own: bool,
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

impl PatchValue {
    /// `v` as `Options::patch_values` keeps it: a choice's name, or a number in its range. None: it can't be chosen.
    fn takes(&self, v: &str) -> Option<String> {
        if !self.choices.is_empty() {
            return self.choices.iter().any(|c| c.name == v).then(|| v.to_string());
        }
        let n: f64 = v.trim().parse().ok().filter(|n: &f64| n.is_finite() && (!self.whole || n.fract() == 0.0))?;
        (self.min.is_none_or(|m| n >= m) && self.max.is_none_or(|m| n <= m)).then(|| n.to_string())
    }
}

/// What both levels allow.
fn tighter(a: Net, b: Net) -> Net {
    match (a, b) {
        _ if a == b => a,
        (Net::Internet, x) | (x, Net::Internet) => x,
        _ => Net::None,
    }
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
    /// Xbox and Xbox 360: times the console's resolution. 0: as the console's setting; `AUTOMATIC`: by the graphics card,
    /// which the runner decides. (The others have theirs in `set`; see `Console::own_size`.)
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
    /// What it may reach, where it isn't as in Settings.
    #[serde(flatten, with = "crate::netlimit::saved")]
    pub net: Option<Net>,
    /// Saved since there is a setting for each console. Not in what was saved before (`brought_up`).
    #[serde(default)]
    pub per_console: bool,
}

/// `Options::resolution`: Automatic, whatever the console's setting is.
pub const AUTOMATIC: u8 = 255;
/// What the list of known games says of a game's patches: None for off, else on, with these values.
pub type ListedPatches = BTreeMap<String, Option<BTreeMap<String, String>>>;
const NUMBERS: [&str; 11] = ["auto", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10"];

impl Default for Options {
    fn default() -> Self {
        Options { patches: BTreeSet::new(), no_patches: BTreeSet::new(), patch_values: BTreeMap::new(), windowed: false, resolution: 0, frame_rate: false, vibration: true, sharp: false, full_games: true,
                  widescreen: false, fast_loading: false, set: BTreeMap::new(), no_advice: false, net: None, per_console: true }
    }
}

impl Options {
    fn file(c: Console) -> PathBuf {
        c.dir().join("options.json")
    }
    fn all(c: Console) -> BTreeMap<String, Options> {
        util::read_options(&Self::file(c))
    }
    fn save_all(c: Console, all: &BTreeMap<String, Options>) -> Result<(), String> {
        util::write_options(&Self::file(c), all)
    }
    /// Whether what was chosen for this game can be read.
    pub fn check(c: Console, id: &str) -> Result<(), String> {
        util::check_options::<Options>(&Self::file(c), id)
    }
    pub fn load(c: Console, id: &str) -> Options {
        match Self::changed(c, id) {
            // (no level of its own: as it starts)
            Some(mut o) => {
                o.net = o.net.or_else(|| Self::listed_net(c, id));
                o
            }
            None => Self::to_start_with(c, id),
        }
    }
    /// How a game is set up, if somebody changed something.
    pub fn changed(c: Console, id: &str) -> Option<Options> {
        Self::all(c).remove(id).map(|o| if o.per_console { o } else { o.brought_up(&Self::to_start_with(c, id)) })
    }
    /// What was saved before there was a setting for each console. A size nobody chose follows that setting; where the
    /// list of known games has one (`listed`), Automatic was the player's choice over it, and stays.
    pub fn brought_up(mut self, listed: &Options) -> Options {
        if !self.per_console {
            if self.resolution == 0 && listed.resolution != 0 {
                self.resolution = AUTOMATIC;
            }
            if listed.set.contains_key("resolution") {
                self.set.entry("resolution".into()).or_insert_with(|| "auto".into());
            }
            self.per_console = true;
        }
        self
    }
    /// How they are until the player changes one: the list of known games may have something for it.
    fn to_start_with(c: Console, id: &str) -> Options {
        let db = crate::knownapps::load();
        let mut o = crate::knownapps::console_options(&db, c, id);
        o.net = o.net.map(|n| Self::within_settings(c, n));
        let patches = crate::knownapps::listed_patches(&db, c, id);
        if !patches.is_empty() {
            // (not known yet: they stay by name, and are put in properly once they are)
            if let Some(all) = c.patches_known(id).filter(|a| !a.is_empty()) {
                o.put_listed(&patches, &all);
            }
        }
        o
    }
    /// The level the list has for a game, never more than Settings allow.
    fn listed_net(c: Console, id: &str) -> Option<Net> {
        crate::knownapps::console_options(&crate::knownapps::load(), c, id).net.map(|n| Self::within_settings(c, n))
    }
    fn within_settings(c: Console, listed: Net) -> Net {
        tighter(listed, crate::settings::Settings::load().net_on(netlimit::On::Console(c)))
    }
    /// The list's patches, put on a game that has only what is on by itself: turned on and off as by the player (what
    /// changes the same thing goes off), in the order of their names. Names and values the game's patches don't have are
    /// left out.
    pub fn put_listed(&mut self, listed: &ListedPatches, all: &[Patch]) {
        self.patches.clear();
        self.no_patches.clear();
        self.patch_values.clear();
        let every: Vec<&Patch> = all.iter().collect();
        for (name, say) in listed {
            let Some(p) = all.iter().find(|p| p.name == *name) else { continue };
            self.choose(p, &every, say.is_some());
            let values: BTreeMap<String, String> = say.iter().flatten().filter_map(|(n, v)| Some((n.clone(), p.values.iter().find(|x| x.name == *n)?.takes(v)?))).collect();
            if !values.is_empty() {
                // (a value is given to the runner only with its patch named, one on by itself too)
                self.patches.insert(name.clone());
                self.patch_values.insert(name.clone(), values);
            }
        }
    }
    pub fn has(&self, p: &Patch) -> bool {
        self.patches.contains(&p.name) || p.default && !self.no_patches.contains(&p.name)
    }
    /// The player turns one of `all` on or off: what changes the same thing goes off for it.
    pub fn choose(&mut self, p: &Patch, all: &[&Patch], on: bool) {
        for other in all.iter().filter(|x| on && x.name != p.name) {
            if !p.group.is_empty() && other.group == p.group || p.clashes.contains(&other.name) {
                self.turn(other, false);
            }
        }
        self.turn(p, on);
    }
    /// Turn a patch on or off: only what isn't as the patch has it is kept.
    pub fn turn(&mut self, p: &Patch, on: bool) {
        self.patches.remove(&p.name);
        self.no_patches.remove(&p.name);
        if on != p.default {
            if on { &mut self.patches } else { &mut self.no_patches }.insert(p.name.clone());
        }
    }
    /// Without the names and values that the game's patches don't have.
    pub fn only_of(&mut self, all: &[Patch]) {
        let there = |n: &String| all.iter().any(|p| p.name == *n);
        self.patches.retain(there);
        self.no_patches.retain(there);
        for (name, values) in &mut self.patch_values {
            let p = all.iter().find(|p| p.name == *name);
            values.retain(|n, v| p.and_then(|p| p.values.iter().find(|x| x.name == *n)).is_some_and(|x| x.takes(v).is_some()));
        }
        self.patch_values.retain(|_, values| !values.is_empty());
    }
    pub fn save(&self, c: Console, id: &str) -> Result<(), String> {
        Self::check(c, id)?;
        let mut all = Self::all(c);
        let (mut start, mut kept) = (Self::to_start_with(c, id), self.clone());
        // (a level that is the list's isn't kept: it goes on following the list and Settings)
        if kept.net == start.net {
            kept.net = None;
        }
        start.net = None;
        if kept == start {
            all.remove(id);
        } else {
            all.insert(id.to_string(), kept);
        }
        Self::save_all(c, &all)
    }
}

impl Console {
    /// The sizes its games' pictures can be chosen in, and what they are called, "auto" first. Empty: they are drawn
    /// as they were.
    pub fn sizes(self) -> Vec<(&'static str, &'static str)> {
        let numbered: Vec<_> = self.runner().resolutions().iter().filter_map(|(n, name)| Some((*NUMBERS.get(*n as usize)?, *name))).collect();
        if !numbered.is_empty() {
            return numbered;
        }
        self.runner().choices().iter().find(|x| x.set == "resolution").map_or_else(Vec::new, |x| x.values.to_vec())
    }

    /// The size these options name themselves ("auto": Automatic). None: as the console's setting.
    pub fn own_size(self, o: &Options) -> Option<&'static str> {
        let chosen = if self.runner().resolutions().is_empty() {
            o.set.get("resolution").map(String::as_str)
        } else {
            match o.resolution {
                0 => None,
                AUTOMATIC => Some("auto"),
                n => NUMBERS.get(n as usize).copied(),
            }
        };
        chosen.and_then(|v| self.sizes().iter().find(|s| s.0 == v).map(|s| s.0))
    }

    pub fn set_own_size(self, o: &mut Options, size: Option<&str>) {
        if !self.runner().resolutions().is_empty() {
            o.resolution = match size {
                None => 0,
                Some("auto") => AUTOMATIC,
                Some(n) => n.parse().unwrap_or(0),
            };
        } else if let Some(v) = size {
            o.set.insert("resolution".into(), v.into());
        } else {
            o.set.remove("resolution");
        }
    }

    /// The console's setting, for every game that has no size of its own.
    pub fn setting_size(self, s: &crate::settings::Settings) -> &'static str {
        let chosen = s.console_resolutions.get(self.source().key());
        self.sizes().iter().find(|x| Some(x.0) == chosen.map(String::as_str)).map_or("auto", |x| x.0)
    }

    pub fn set_setting_size(self, s: &mut crate::settings::Settings, size: &str) {
        if size == "auto" {
            s.console_resolutions.remove(self.source().key());
        } else {
            s.console_resolutions.insert(self.source().key().into(), size.into());
        }
    }

    /// The options as the runner gets them: the size is the game's own (or the list's), else the console's setting,
    /// else left to the runner. `fit`: the size that fills a player's part of a screen. It is taken where the size is
    /// Automatic, and the console's setting is never made larger than it.
    pub fn in_force(self, o: &Options, setting: &str, fit: Option<&str>) -> Options {
        let number = |v: &str| v.parse::<f32>().unwrap_or(f32::MAX);
        let size = match self.own_size(o) {
            Some("auto") => fit.unwrap_or("auto"),
            Some(n) => n,
            None => match fit {
                Some(f) if number(f) < number(setting) => f,
                _ => setting,
            },
        };
        let mut o = o.clone();
        // (to a runner nothing is Automatic)
        self.set_own_size(&mut o, Some(size).filter(|v| *v != "auto"));
        o
    }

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

    /// A game's patches, as asked within the last minute, else asked now. None: they can't be asked.
    pub fn patches_known(self, id: &str) -> Option<Vec<Patch>> {
        type Asked = BTreeMap<(usize, PathBuf), (Instant, Vec<Patch>)>;
        static ASKED: Mutex<Asked> = Mutex::new(BTreeMap::new());
        if !self.installed() {
            return None;
        }
        let k = self.known(id)?;
        let key = (self as usize, k.path.clone());
        if let Some((at, all)) = ASKED.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            if at.elapsed() < Duration::from_secs(60) {
                return Some(all.clone());
            }
        }
        let all = self.patches_for(&k)?;
        ASKED.lock().unwrap_or_else(|e| e.into_inner()).insert(key, (Instant::now(), all.clone()));
        Some(all)
    }

    /// None: it couldn't be asked.
    fn patches_for(self, k: &Known) -> Option<Vec<Patch>> {
        let what = self.runner().patches_of(k).filter(|_| self.installed())?;
        let mut all: Vec<Patch> = self.ask(self.command().arg("patches").args(what)).ok()?;
        // two shapes of the picture contradict each other, and ps2-pogue doesn't say so
        for p in all.iter_mut().filter(|p| self == Console::Ps2 && p.kind == "widescreen" && p.group.is_empty()) {
            p.group = p.kind.clone();
        }
        self.runner().mark_own(self, k, &mut all);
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
    /// Player 1 with the controller this start was given, and with the keyboard unless that is another player's.
    fn given(&self, device: &str) -> Players {
        let mut to = Players::only(device);
        if device != KEYBOARD {
            to.0.insert(KEYBOARD.into(), self.of(KEYBOARD));
        }
        to
    }
    fn args(&self) -> Vec<String> {
        self.0.keys().flat_map(|d| ["--player".to_string(), format!("{d}={}", self.of(d))]).collect()
    }
}

// ------------------------------------------------------------------------------------------------------------- playing

/// `fullscreen`: started from a full screen library, so full screen whatever its own option says (as Windows games are).
pub fn launch_args(c: Console, k: &Known, o: &Options, players: &Players, fullscreen: bool) -> Vec<std::ffi::OsString> {
    let mut a: Vec<std::ffi::OsString> = vec!["launch".into(), k.path.clone().into(), "--title".into(), k.name.clone().into()];
    match c {
        // (a folder can have several)
        Console::Adventure => a.extend(["--game".into(), k.title_id.clone().into()]),
        Console::Linux if k.allowed => a.push("--allow-run".into()),
        _ => {}
    }
    for d in &k.discs {
        a.extend(["--disc".into(), d.into()]);
    }
    for p in &o.patches {
        a.extend(["--patch".into(), p.into()]);
        for (name, value) in o.patch_values.get(p).into_iter().flatten() {
            a.extend(["--patch-value".into(), format!("{name}={value}").into()]);
        }
    }
    if c == Console::Xbox360 { // (its runner turns those on that count by themselves)
        a.extend(o.no_patches.iter().flat_map(|p| ["--no-patch".into(), p.into()]));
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
    Some(s.player_name()).filter(|n| !n.is_empty()).unwrap_or_else(util::default_gamertag)
}

/// The runner's title bar and menu (pogue-overlay), as Pogue is set up: the game's picture, the player's name and
/// picture, and the language. A variable that is set already wins.
pub fn overlay_env(c: Console, id: &str, k: &Known) -> Vec<(&'static str, String)> {
    let game = format!("{}:{id}", c.source().key());
    let mut vars = overlay_env_of(crate::covericon::or_own(k.icon.as_deref(), &game, &k.name));
    let title = crate::settings::State::load().renamed.remove(&game).unwrap_or_else(|| k.name.clone());
    // (a station shows one game at a time, and has no taskbar)
    if !crate::arcade::is_on() && std::env::var_os("POGUE_OVERLAY_APP_ID").is_none() {
        vars.extend(crate::others::window_id(&game, &title, k.icon.as_deref()).map(|w| ("POGUE_OVERLAY_APP_ID", w)));
    }
    vars
}

/// The same for a game of any kind with this picture.
pub fn overlay_env_of(icon: Option<PathBuf>) -> Vec<(&'static str, String)> {
    let s = crate::settings::Settings::load();
    let name = named(&s);
    let mut vars = vec![("POGUE_OVERLAY_LANGUAGE", crate::i18n::current().code.to_string()), ("POGUE_OVERLAY_GAMERTAG", name)];
    let file = |p: Option<PathBuf>| p.filter(|p| p.is_file()).map(|p| p.to_string_lossy().to_string());
    vars.extend(file(icon).map(|i| ("POGUE_OVERLAY_ICON", i)));
    vars.extend(file(s.gamerpic_file()).map(|i| ("POGUE_OVERLAY_GAMERPIC", i)));
    if s.reduce_motion {
        vars.push(("POGUE_OVERLAY_MOTION", "0".into()));
    }
    vars.retain(|(k, _)| std::env::var_os(k).is_none());
    vars
}

/// The disc `--run` was asked to start the game from, when that isn't the one it starts from by itself.
pub const DISC_VAR: &str = "POGUE_START_DISC";
fn disc_asked_for() -> Option<u32> {
    std::env::var(DISC_VAR).ok()?.parse().ok()
}

/// Play a game from `--run`.
pub fn run(c: Console, g: &Game) -> play::Outcome {
    let (key, player) = (controllers::key(&g.id), controllers::player());
    let session = match play::begin(&key, &g.title) {
        Ok(s) => s,
        Err(o) => return o,
    };
    let Some(mut k) = c.games().remove(g.native_id()) else {
        return session.failed(1, t!("it isn't in the library any more").into(), None);
    };
    if !c.installed() {
        if !c.is_out() && c.unsupported().is_some() {
            return session.failed(1, not_made_for_here(c.name()), None);
        }
        return session.failed(1, t!("what {console} games run on isn't here: open Pogue and start it from there", console = c.name()), None);
    }
    let on = disc_asked_for().map_or_else(|| k.path.clone(), |n| crate::xbox360::on_disc(&k, n).unwrap_or_default());
    if !on.exists() {
        return session.failed(1, t!("its files aren't where they were: {path}", path = on.display()), None);
    }
    #[cfg(feature = "dev")]
    if let Err(e) = crate::dev::check((c == Console::Linux).then_some(k.path.as_path())) {
        return session.failed(1, e, None);
    }
    if let Err(e) = Options::check(c, g.native_id()) {
        return session.failed(1, e, None);
    }
    // (whoever plays at a station doesn't know what the owner has)
    let missing = if crate::arcade::is_on() { Vec::new() } else { c.missing_extras(&k) };
    if !missing.is_empty() {
        // (a save made with them may need them)
        let several = crate::instances::asked_for().is_some();
        let players = if several { 1..=c.all_data().len().max(1) } else { player..=player };
        if players.into_iter().any(|n| !c.runner().kept(c, &c.data_of(n), &k).is_empty()) {
            return session.asks(missing, several);
        }
        c.go_without_extras(&k);
        session.without(&missing);
    }
    let mut options = Options::load(c, g.native_id());
    let listed = crate::knownapps::listed_patches(&crate::knownapps::load(), c, g.native_id());
    let rebuilt = c.runner().has_fixes() || c.runner().strict_patches() && !options.patches.is_empty();
    if rebuilt || !listed.is_empty() {
        if let Some(there) = c.patches_for(&k) {
            if rebuilt {
                options.patches = there.iter().filter(|p| options.has(p)).map(|p| p.name.clone()).collect();
            }
            // (the list's names and values may have been kept while the runner's weren't known)
            if !listed.is_empty() && !there.is_empty() {
                options.only_of(&there);
            }
        }
    }
    let settings = crate::settings::Settings::load();
    let for_all = c.runner().for_every_game(&settings).into_iter().chain(crate::instances::peers_set(c, &settings));
    let mut more: Vec<std::ffi::OsString> = for_all.flat_map(|s| ["--set".into(), s.into()]).collect();
    k.path = on;
    match c.runner().start_with(c, &k, &options) {
        Ok(a) => more.extend(a),
        Err(e) => return session.failed(1, e, None),
    }
    let (net, internet) = crate::netlimit::for_console(c, options.net, &settings);
    more.extend(internet.into_iter().flat_map(|s| ["--set".into(), s.into()]));
    if net != Net::Internet && c == Console::Linux && crate::instances::knows(c, "appimage") {
        // (they mount themselves with a program that has to become root, which nothing limited can)
        more.extend(["--set".into(), "appimage=unpack".into()]);
    }
    if crate::arcade::visitor().is_some() {
        if let Err(e) = crate::instances::for_a_visitor(c, &k) {
            return session.failed(1, t!("its files couldn't be made ready: {error}", error = e), None);
        }
        if c == Console::Linux && crate::arcade::place_of(&g.id) == crate::arcade::Place::Own {
            // (whatever the owner chose for it)
            more.extend(["--set".into(), "home=own".into()]);
        }
        crate::arcade::shaders::lend_own(c);
    } else {
        c.all_data().iter().for_each(|d| crate::history::ready(d));
    }
    // (got while it plays, for its next start)
    if !crate::arcade::is_on() {
        std::thread::spawn(move || c.runner().refresh(c, false));
    }
    if let Some(at) = crate::instances::asked_for() {
        return crate::instances::run(c, &g.id, g.native_id(), &k, &options, &more, at, session);
    }
    let mut own = None;
    if player > 1 {
        match crate::instances::for_player(c, &key, g.native_id(), &k, player) {
            Ok((data, game)) => (own, k) = (Some(data), game),
            Err(e) => return session.failed(1, e, None),
        }
    }
    let (log, file) = play::new_log(&key);
    let mut cmd = c.command();
    if let Some(data) = &own {
        cmd.env(c.runner().data_var(), data);
    }
    // (the data folder this run has: its runner writes its log there)
    let data = own.unwrap_or_else(|| c.data());
    let fullscreen = std::env::var(play::FULLSCREEN_VAR).as_deref() == Ok("1") && !controllers::windowed();
    options.windowed |= controllers::windowed();
    let given = controllers::given();
    let players = given.as_ref().map_or_else(|| Players::load(c), |id| Players::load(c).given(id));
    cmd.args(launch_args(c, &k, &c.in_force(&options, c.setting_size(&settings), None), &players, fullscreen)).args(more);
    if given.is_some() {
        cmd.arg(crate::instances::ONLY_PLAYERS);
    }
    if let Some(name) = crate::instances::name_set(c, player) {
        cmd.args(["--set", &name]);
    }
    let mut overlay = overlay_env(c, g.native_id(), &k);
    if player > 1 {
        // (the picture and the name are player 1's)
        overlay.retain(|(n, _)| !matches!(*n, "POGUE_OVERLAY_GAMERTAG" | "POGUE_OVERLAY_GAMERPIC"));
        overlay.push(("POGUE_OVERLAY_GAMERTAG", t!("Player {n}", n = player)));
    }
    cmd.envs(overlay).stdin(Stdio::null()).process_group(0);
    match file.and_then(|f| Some((f.try_clone().ok()?, f))) {
        Some((a, b)) => { cmd.stdout(a).stderr(b); }
        None => { cmd.stdout(Stdio::null()).stderr(Stdio::null()); }
    }
    let since = std::time::SystemTime::now();
    let mut child = match netlimit::spawn(cmd, net) {
        Ok(c) => c,
        Err(e) => return session.failed(127, netlimit::why(net, &e, || t!("couldn't start {command}: {error}", command = c.binary().display(), error = e)), Some(log)),
    };
    session.started(child.id() as i32, None, None);
    let mut stopping: Option<Instant> = None;
    let mut ended: Option<Instant> = None;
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
        // (it is as good as gone a moment later)
        match play::ended_but_there(child.id() as i32) {
            Some(s) if ended.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(2) => {
                crashed = s.signal().is_some();
                break s.code().unwrap_or(-1);
            }
            Some(_) => {}
            None => ended = None,
        }
        match stopping {
            None if play::stop_requested() => {
                stopping = Some(Instant::now());
                unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
            }
            Some(t) if t.elapsed() > c.runner().stop_wait() => {
                // (with what it started)
                unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let stopped = stopping.is_some();
    let wrote = play::read_log(&log).unwrap_or_default();
    play::keep_runner_log(&data, &log, since);
    c.runner().played(c, g.native_id(), &wrote);
    session.game_exited();
    if crate::arcade::visitor().is_none() {
        c.keep_saves_of(&g.id, &k, player);
    }
    if exit != 0 && !stopped {
        return session.failed(exit, c.why_it_ended(&wrote, crashed), Some(log));
    }
    if exit == 0 {
        crate::arcade::shaders::ended(c);
    }
    session.finish(if stopped { 0 } else { exit }, stopped, Some(log), None, None)
}

/// The code of the error in what a runner printed: {"error": {"code": ..., "message": ...}}, among whatever else was said.
pub fn error_code(said: &str) -> Option<String> {
    let at = said.rmatch_indices("\"error\"").find_map(|(i, _)| said[..i].rfind('{'))?;
    let json: serde_json::Value = serde_json::Deserializer::from_str(&said[at..]).into_iter().next()?.ok()?;
    Some(json["error"]["code"].as_str()?.to_string())
}

/// What a runner printed, without that error.
pub fn without_error(said: &str) -> String {
    let at = said.rmatch_indices("\"error\"").find_map(|(i, _)| said[..i].rfind('{'));
    let Some((before, json)) = at.map(|at| said.split_at(at)) else { return said.into() };
    let mut all = serde_json::Deserializer::from_str(json).into_iter::<serde_json::Value>();
    match all.next() {
        Some(Ok(_)) => format!("{}{}", before.trim_end(), &json[all.byte_offset()..]).trim().into(),
        _ => said.into(),
    }
}

/// The last line a runner wrote about itself: what comes after its name.
pub fn last_line<'a>(program: &str, said: &'a str) -> &'a str {
    said.lines().rev().find_map(|l| l.trim().strip_prefix(program)?.strip_prefix(": ")).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_runner_can_be_cancelled() {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ctx = Ctx::quiet().with_cancel(cancel.clone());
        let later = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        let began = std::time::Instant::now();
        // (the sleep it starts holds its output open, and is ended with it)
        let r = Console::Xbox360.ask_with_progress::<serde_json::Value>(&ctx, Command::new("sh").args(["-c", "sleep 30; echo {}"]));
        assert_eq!(r.unwrap_err(), crate::downloads::stopped());
        assert!(began.elapsed() < std::time::Duration::from_secs(10));
        later.join().unwrap();
    }

    #[test]
    fn an_error_for_pogue() {
        let said = "linux-pogue: it may not run {yet}\n{\n  \"error\": {\n    \"code\": \"not-executable\",\n    \"message\": \"x\"\n  }\n}\n";
        assert_eq!((error_code(said).as_deref(), without_error(said).as_str()), (Some("not-executable"), "linux-pogue: it may not run {yet}"));
        assert_eq!(without_error("an \"error\" { of a game"), "an \"error\" { of a game");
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
    fn a_runner_is_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("pogue-console-put-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let to = d.join("in/runtime");
        let archive = |is: &str| {
            let (from, tar) = (d.join("from"), d.join(format!("{is}.tar")));
            std::fs::create_dir_all(&from).unwrap();
            std::fs::write(from.join("is"), is).unwrap();
            std::fs::write(from.join("play"), "").unwrap();
            std::fs::set_permissions(from.join("play"), std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(Command::new("tar").arg("-cf").arg(&tar).arg("-C").arg(&from).args(["is", "play"]).status().unwrap().success());
            tar
        };
        let (old, new) = (archive("old"), archive("new"));
        std::fs::create_dir_all(d.join("in")).unwrap();
        put(&old, &to, "play", None).unwrap();
        // (one without its program changes nothing)
        assert!(put(&new, &to, "other", None).is_err());
        util::switching::check(&to, "is", "old", "new", &|| put(&new, &to, "play", None));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_lists_patches_are_put_in_as_the_player_would() {
        let patch = |name: &str, default: bool, group: &str| Patch { name: name.into(), default, group: group.into(), ..Default::default() };
        let number = PatchValue { name: "fov".into(), default: 60.0, whole: true, min: Some(30.0), max: Some(120.0), choices: Vec::new() };
        let shape = PatchValue { name: "shape".into(), choices: vec![PatchChoice { name: "Wide".into(), value: 1.0 }], ..Default::default() };
        let all = [patch("16:9", true, "shape"), patch("21:9", false, "shape"), Patch { values: vec![number, shape], ..patch("View", false, "") },
                   Patch { clashes: vec!["Fix".into()], ..patch("60 FPS", false, "") }, patch("Fix", true, ""), patch("Other", true, "")];
        let say = |v: &[(&str, &str)]| Some(v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<BTreeMap<_, _>>());
        let listed: ListedPatches = [("21:9".to_string(), say(&[])), ("60 FPS".to_string(), say(&[])), ("Other".to_string(), None),
                                     ("View".to_string(), say(&[("fov", "90"), ("shape", "Tall"), ("none", "1")])), ("Gone".to_string(), say(&[]))].into();
        let mut o = Options { patches: ["Gone".to_string()].into(), ..Default::default() };
        o.put_listed(&listed, &all);
        let on: Vec<&str> = all.iter().filter(|p| o.has(p)).map(|p| p.name.as_str()).collect();
        assert_eq!(on, ["21:9", "View", "60 FPS"]);
        assert_eq!(o.patch_values, [("View".to_string(), [("fov".to_string(), "90".to_string())].into())].into());
        assert!(!o.patches.contains("Gone") && !o.no_patches.contains("Gone"));
        // on what is on by itself, and off what is off: nothing
        let mut o = Options::default();
        o.put_listed(&[("Fix".to_string(), say(&[])), ("21:9".to_string(), None)].into(), &all);
        assert_eq!(o, Options::default());
        // out of range, and not whole
        for v in ["200", "60.5", "nan", "x"] {
            o.put_listed(&[("View".to_string(), say(&[("fov", v)]))].into(), &all);
            assert!(o.patch_values.is_empty(), "{v}");
        }
        // what was kept by name before they were known
        let mut o = Options { patches: ["View".to_string(), "Gone".to_string()].into(), patch_values: [("View".to_string(), [("fov".to_string(), "900".to_string())].into())].into(), ..Default::default() };
        o.only_of(&all);
        assert!(o.patches.len() == 1 && o.patch_values.is_empty());
    }

    #[test]
    fn the_level_of_the_list_only_limits() {
        for a in Net::ALL {
            assert_eq!((tighter(a, Net::Internet), tighter(Net::Internet, a), tighter(a, Net::None), tighter(a, a)), (a, a, Net::None, a));
        }
        assert_eq!((tighter(Net::Lan, Net::Remote), tighter(Net::Remote, Net::Lan)), (Net::None, Net::None));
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
        // a fix that was turned off
        o.no_patches.insert("Fix".into());
        assert_eq!(launch_args(Console::Xbox360, &k, &o, &Players::default(), true)[6..], ["--patch-value", "Speed=50", "--no-patch", "Fix", "--set", "license_mask=1"]);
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
    fn pogue_data_pins_the_patches_and_nothing_else() {
        let list = "runtime 1 aa 0 https://a\npatches old bb 0 https://b";
        let pins = "# comment\nxbox360/patches new cc 0 https://c\nxbox360/runtime 2 dd 0 https://d\nps2/patches other ee 0 https://e\n";
        assert_eq!(with_pins(list.into(), pins, "xbox360"), format!("{list}\npatches new cc 0 https://c\n"));
        assert_eq!(with_pins(list.into(), pins, "xbox"), list);
    }

    #[test]
    fn patches_that_clash_are_never_on_together() {
        let patch = |name: &str, group: &str, clashes: &[&str]| Patch { name: name.into(), group: group.into(), clashes: clashes.iter().map(|c| c.to_string()).collect(), ..Default::default() };
        let all = [patch("60 FPS", "", &["Unlocked FPS"]), patch("Unlocked FPS", "", &["60 FPS"]), patch("Light", "", &[]), patch("16:9", "wide", &[]), patch("21:9", "wide", &[])];
        let all: Vec<&Patch> = all.iter().collect();
        let mut o = Options::default();
        let mut choose = |n: usize, on| {
            o.choose(all[n], &all, on);
            o.patches.iter().cloned().collect::<Vec<_>>().join(", ")
        };
        assert_eq!((choose(0, true), choose(2, true)), ("60 FPS".into(), "60 FPS, Light".into()));
        assert_eq!((choose(1, true), choose(0, false)), ("Light, Unlocked FPS".into(), "Light, Unlocked FPS".into()));
        assert_eq!((choose(3, true), choose(4, true)), ("16:9, Light, Unlocked FPS".into(), "21:9, Light, Unlocked FPS".into()));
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

    /// What a runner is given about the size of the picture.
    fn size_set(c: Console, o: &Options) -> Vec<String> {
        c.runner().settings(o).into_iter().filter(|s| s.contains("resolution")).collect()
    }

    fn given(c: Console, size: &str) -> Vec<String> {
        match c {
            Console::Xbox360 => vec![format!("draw_resolution_scale_x={size}"), format!("draw_resolution_scale_y={size}")],
            _ => vec![format!("resolution={size}")],
        }
    }

    const WITH_SIZES: [Console; 9] = [Console::Xbox360, Console::Xbox, Console::Psx, Console::Ps2, Console::Ps3, Console::Nintendo, Console::Psp,
                                      Console::Dreamcast, Console::Nds];

    #[test]
    fn a_games_size_goes_before_the_consoles_setting() {
        assert_eq!(Console::ALL.into_iter().filter(|c| !c.sizes().is_empty()).collect::<Vec<_>>().len(), WITH_SIZES.len());
        for c in WITH_SIZES {
            let sizes = c.sizes();
            assert!(sizes[0].0 == "auto" && sizes[1].0 == "1" && sizes[1].1.starts_with("Console's own") && sizes[1].1.ends_with("(fastest)"), "{sizes:?}");
            let mut s = crate::settings::Settings::default();
            let mut o = Options::default();
            let now = |o: &Options, s: &crate::settings::Settings| size_set(c, &c.in_force(o, c.setting_size(s), None));
            // nothing chosen anywhere: the runner decides
            assert!(c.own_size(&o).is_none() && now(&o, &s).is_empty(), "{c:?}");
            c.set_setting_size(&mut s, "1");
            assert_eq!((c.setting_size(&s), now(&o, &s)), ("1", given(c, "1")), "{c:?}");
            // the game's own, Automatic too
            c.set_own_size(&mut o, Some("2"));
            assert_eq!((c.own_size(&o), now(&o, &s)), (Some("2"), given(c, "2")), "{c:?}");
            c.set_own_size(&mut o, Some("auto"));
            assert!(c.own_size(&o) == Some("auto") && now(&o, &s).is_empty(), "{c:?}");
            c.set_own_size(&mut o, None);
            assert_eq!((&o, now(&o, &s)), (&Options::default(), given(c, "1")), "{c:?}");
            // one that isn't offered any more counts as none
            s.console_resolutions.insert(c.source().key().into(), "99".into());
            assert!(c.setting_size(&s) == "auto" && now(&o, &s).is_empty(), "{c:?}");
            c.set_setting_size(&mut s, "auto");
            assert!(s.console_resolutions.is_empty());
        }
        // one console's setting is no other's
        let mut s = crate::settings::Settings::default();
        Console::Xbox.set_setting_size(&mut s, "1");
        assert_eq!((Console::Xbox360.setting_size(&s), Console::Xbox.setting_size(&s)), ("auto", "1"));
    }

    #[test]
    fn what_was_unpacked_goes_with_its_game() {
        let all = std::env::temp_dir().join(format!("pogue-unpacked-{}", std::process::id()));
        for (mark, whose) in [("00a1", "/games/Kye.AppImage"), ("00a2", "/games/Kites/Kites.AppImage"), ("00a3", "/games/Kye.AppImage.old")] {
            std::fs::create_dir_all(all.join(format!("{mark}-5-6/usr"))).unwrap();
            std::fs::write(all.join(format!("{mark}.from")), format!("{whose}\x0042")).unwrap();
        }
        let left = || {
            let mut n: Vec<_> = std::fs::read_dir(&all).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            n.sort();
            n.join(" ")
        };
        forget_unpacked(&all, Path::new("/games/Kye.AppImage"));
        assert_eq!(left(), "00a2-5-6 00a2.from 00a3-5-6 00a3.from");
        forget_unpacked(&all, Path::new("/games/Kites"));
        assert_eq!(left(), "00a3-5-6 00a3.from");
        std::fs::remove_dir_all(&all).unwrap();
        forget_unpacked(&all, Path::new("/games"));
    }

    #[test]
    fn sizes_saved_before_there_were_console_settings() {
        let read = |j: &str| serde_json::from_str::<Options>(j).unwrap();
        let plain = Options::default();
        for c in WITH_SIZES {
            let now = |o: Options| c.own_size(&o);
            // 0, or nothing at all: as the console's setting, Automatic as long as that is left alone
            for j in ["{}", r#"{"resolution":0,"windowed":true}"#] {
                let old = read(j);
                assert!(!old.per_console);
                assert_eq!(now(old.brought_up(&plain)), None, "{c:?} {j}");
            }
            // over a size of the list's, it was Automatic that was chosen
            let mut listed = Options::default();
            c.set_own_size(&mut listed, Some("2"));
            assert_eq!(now(read(r#"{"resolution":0,"windowed":true}"#).brought_up(&listed)), Some("auto"), "{c:?}");
            // what is saved now says what it means, and is left as it is
            let new = serde_json::to_string(&Options { windowed: true, ..Default::default() }).unwrap();
            assert_eq!(now(read(&new).brought_up(&listed)), None, "{c:?}");
        }
        // a size stays a size
        assert_eq!(Console::Xbox.own_size(&read(r#"{"resolution":3}"#).brought_up(&plain)), Some("3"));
        assert_eq!(Console::Ps3.own_size(&read(r#"{"set":{"resolution":"1.5"}}"#).brought_up(&plain)), Some("1.5"));
    }

    #[test]
    fn found_games_join_those_there_are() {
        let d = std::env::temp_dir().join(format!("pogue-join-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("b")).unwrap();
        let file = |n: &str, what: &[u8]| {
            std::fs::write(d.join(n), what).unwrap();
            d.join(n)
        };
        let game = |path: &Path, count: u32| Known { path: path.into(), name: "A Game".into(), title_id: "SLUS-00001".into(), disc_count: count, ..Default::default() };
        let there = |_: &str, p: &Path| p.exists();
        let c = Console::Psx;
        let mut all = BTreeMap::new();
        let (one, copy, two) = (file("G (Disc 1).chd", b"first"), file("b/other name.chd", b"first"), file("G (Disc 2).chd", b"secnd"));
        let (id, new) = c.join(&mut all, game(&one, 2), &there);
        assert!(new && id == "slus-00001");
        // the same again, and a copy of it elsewhere
        let before = all.clone();
        assert_eq!(c.join(&mut all, game(&one, 2), &there), (id.clone(), false));
        assert_eq!(c.join(&mut all, game(&copy, 2), &there), (id.clone(), false));
        assert_eq!(all, before);
        // its second disc
        c.join(&mut all, game(&two, 2), &there);
        assert_eq!((all[&id].discs.clone(), &all[&id].path), (vec![one.clone(), two.clone()], &one));
        // the first was moved to another folder
        let moved = d.join("b/G (Disc 1).chd");
        std::fs::rename(&one, &moved).unwrap();
        c.join(&mut all, game(&moved, 2), &there);
        assert_eq!((all[&id].discs.clone(), &all[&id].path), (vec![moved.clone(), two.clone()], &moved));
        // all of it is gone, and the copy is found
        std::fs::remove_file(&moved).unwrap();
        std::fs::remove_file(&two).unwrap();
        c.join(&mut all, game(&copy, 2), &there);
        assert_eq!((all.len(), &all[&id].path), (1, &copy));
        // a game on one disc never changes places with its copy
        let mut all = BTreeMap::new();
        let again = file("again.chd", b"another dump");
        c.join(&mut all, game(&copy, 1), &there);
        c.join(&mut all, game(&again, 1), &there);
        assert_eq!((all.len(), &all[&id].path), (1, &copy));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn what_is_kept_of_each_consoles_saves() {
        let d = std::env::temp_dir().join(format!("pogue-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let xuid = "B13EBABEBABEBABE";
        for f in ["cards/SLUS-00001/card1.mcd", "cards/SLUS-00001/card1.ps2.before", "cards/shared/card1.mcd", "cards/SLUS-00002/card1.mcd", "states/SLUS-00001/slot1.state",
                  "rpcs3/dev_hdd0/home/00000001/savedata/BLUS00001-SAVE/PARAM.SFO", "rpcs3/dev_hdd0/home/00000001/savedata/BLUS00002/x", "rpcs3/dev_hdd0/game/BLUS00001/EBOOT.BIN",
                  "hdd/Partition1/UDATA/4d530003/a", "hdd/Partition1/TDATA/4d530003/b", "hdd/eeprom.bin", "states/4d530003.1/s",
                  &format!("content/{xuid}/4D530003/00000001/save"), &format!("content/{xuid}/4D530003/00000002/addon"), &format!("content/{xuid}/4D530004/00000001/save")] {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let kept = |c: Console, id: &str| {
            let mut all = c.runner().kept(c, &d, &Known { title_id: id.into(), ..Default::default() });
            all.sort();
            all
        };
        assert_eq!(kept(Console::Psx, "SLUS-00001"), ["cards/SLUS-00001/card1.mcd"]);
        assert_eq!(kept(Console::Ps2, "SLUS-00001"), ["cards/SLUS-00001/card1.mcd"]);
        assert_eq!(kept(Console::Ps3, "BLUS00001"), ["rpcs3/dev_hdd0/home/00000001/savedata/BLUS00001-SAVE"]);
        assert_eq!(kept(Console::Xbox, "4D530003"), ["hdd/Partition1/TDATA/4d530003", "hdd/Partition1/UDATA/4d530003"]);
        assert_eq!(kept(Console::Xbox360, "4D530003"), [format!("content/{xuid}/4D530003/00000001")]);
        // a cache isn't progress, however it is called
        std::fs::File::create(d.join("hdd/Partition1/TDATA/4d530003/cache")).unwrap().set_len(65 << 20).unwrap();
        assert_eq!(kept(Console::Xbox, "4D530003"), ["hdd/Partition1/UDATA/4d530003"]);
        // a game without a number of its own has no folder that is only its
        let k = Known { name: "A Game".into(), title_id: "../x".into(), ..Default::default() };
        assert!(Console::Psx.histories("psx:a-game", &k, 1).iter().all(|h| h.shared) && Console::Xbox.histories("xbox:a-game", &k, 1).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
