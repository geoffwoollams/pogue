//! Which controller is for which start of a game. pogue-controllers has the rule that Pogue's window and all of its runners
//! keep to: a controller that a start was given is that start's, whatever window is in front, and all others are for the
//! window used last.
//!
//! What a game's options say is in a file of its own (`controllers.json`), which older versions of Pogue leave alone. The
//! consoles' and Android's runners are told which controller it is; Wine and DOSBox-X ask the rule, so for these the `--run`
//! process gives it, for as long as the game runs.
//!
//! The same game can run once more at the same time, for player 2, with data of its own: `--player 2`. That is a `--run`
//! process like any other, whose running marker, record and logs are the game's with `+2` after its name.
use crate::apps::App;
use crate::consoles::{read_json, write_json, Console, Controller, KEYBOARD};
use crate::others::Source;
use crate::runners;
use crate::runtime::Runtime;
use crate::settings::Settings;
use crate::wingames::{self, GameKind, Runner};
use crate::{gamepad, paths, play};
use pogue_controllers::{Answer, Controllers};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Set for a runner when Pogue's own window keeps to the rule, and hears nothing that is for a game.
const KEPT_VAR: &str = "POGUE_CONTROLLERS";
/// The name of one start of a game, for all programs that belong to it.
pub const START_VAR: &str = "POGUE_START";
/// Set when the Xbox or PS button also opens the in-game menu while Steam runs.
const HOME_VAR: &str = "POGUE_OVERLAY_HOME_WITH_STEAM";

// --------------------------------------------------------------------------------------------------- what a game runs on

/// What a game runs on, as far as controllers go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum On {
    Console(Console),
    Android,
    /// Windows games and Store apps, on wine-pogue.
    Windows,
    /// DOS games, which wine-pogue has DOSBox-X for.
    Dos,
}

/// What this game runs on. None: on something that knows nothing of controllers.
pub fn on(app: &App) -> Option<On> {
    if app.is_uwp() {
        return Some(On::Windows);
    }
    let g = app.other.as_ref()?;
    match g.source {
        Source::Android => Some(On::Android),
        Source::Windows => {
            let g = wingames::load(g.native_id()).filter(|g| g.os.is_none() && runners::effective(g) == Runner::WinePogue)?;
            Some(if g.kind() == GameKind::Dos { On::Dos } else { On::Windows })
        }
        s => Console::of(s).map(On::Console),
    }
}

impl On {
    /// Whether what is here can keep a controller to one start. (Asks its program: not for the window's own thread.)
    pub fn can(self, app: &App) -> bool {
        match self {
            On::Console(c) => c.installed() && crate::instances::knows(c, crate::instances::ONLY_PLAYERS) && has_the_rule(&c.binary()),
            On::Android => crate::android::installed() && crate::android::knows_controllers(),
            On::Windows => runtime_of(app).knows_controllers(),
            On::Dos => runtime_of(app).dosbox_knows_controllers(),
        }
    }

    /// Whether the same game can run once more beside itself, with data of its own, each in its own window.
    pub fn can_twice(self, app: &App) -> bool {
        match self {
            // (asked as the window for several players opens: instances::not_yet)
            On::Console(c) => c.most_instances(&Settings::load()) > 1,
            On::Android => self.can(app) && crate::android::knows_a_second(),
            On::Windows => !app.is_uwp() && self.can(app) && app.other.as_ref().and_then(|g| wingames::load(g.native_id())).is_some_and(|g| g.kind() == GameKind::Windows),
            On::Dos => false,
        }
    }

    /// How many times it can run at once.
    pub fn most_copies(self) -> usize {
        if let On::Console(c) = self { c.most_instances(&Settings::load()) } else { 2 }
    }

    /// The controllers plugged in, by the ids this takes.
    pub fn plugged(self) -> Vec<Controller> {
        match self {
            On::Console(c) => c.controllers(),
            On::Android => crate::android::controllers(),
            On::Windows | On::Dos => {
                let (all, there) = (Controllers::alone(), gamepad::devices());
                all.plugged(&there);
                there.iter().filter_map(|d| Some(Controller { id: all.id(d)?, name: gamepad::name(d) })).collect()
            }
        }
    }
}

fn runtime_of(app: &App) -> Runtime {
    let settings = Settings::load();
    if app.is_uwp() { play::runner_for(&settings, app) } else { Runtime::current(&settings) }
}

/// Whether a runner was built with the rule in it: it has the name of the folder that all of them share. Remembered for as
/// long as it is the same file.
fn has_the_rule(program: &Path) -> bool {
    type Known = (PathBuf, u64, Option<std::time::SystemTime>);
    static LAST: std::sync::Mutex<Vec<(Known, bool)>> = std::sync::Mutex::new(Vec::new());
    let Ok(m) = std::fs::metadata(program) else { return false };
    let is = (program.to_path_buf(), m.len(), m.modified().ok());
    if let Some((_, has)) = LAST.lock().unwrap().iter().find(|k| k.0 == is) {
        return *has;
    }
    const SAYS: &[u8] = b"pogue-controllers";
    let has = std::fs::read(program).is_ok_and(|p| p.windows(SAYS.len()).any(|w| w == SAYS));
    let mut last = LAST.lock().unwrap();
    last.retain(|k| k.0 .0 != is.0);
    last.push((is, has));
    has
}

// ------------------------------------------------------------------------------------------------------ what was chosen

/// What a game's options say.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Choice {
    /// None: whichever is for it. Its name is kept for when it isn't plugged in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub controller: Option<Chosen>,
    /// Several players: each in a window of their own.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub windows: bool,
    /// What each of several players has, where a console's list doesn't say it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<Option<String>>,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Chosen {
    pub id: String,
    pub name: String,
}

impl Choice {
    fn file() -> PathBuf {
        paths::gui_data().join("controllers.json")
    }
    fn all() -> BTreeMap<String, Choice> {
        read_json(&Self::file())
    }
    /// `key`: the game's, as its play record has it.
    pub fn load(key: &str) -> Choice {
        Self::all().remove(key).unwrap_or_default()
    }
    pub fn save(&self, key: &str) -> Result<(), String> {
        let mut all = Self::all();
        if *self == Choice::default() {
            all.remove(key);
        } else {
            all.insert(key.to_string(), self.clone());
        }
        write_json(&Self::file(), &all)
    }
    /// The game is gone.
    pub fn forget(key: &str) {
        if Self::all().contains_key(key) {
            let _ = Choice::default().save(key);
        }
    }
}

// ------------------------------------------------------------------------------------------------------------ one start

/// What `--run` was asked for beside the game.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Asked {
    pub controller: Option<String>,
    /// 2: the game once more, with data of its own.
    pub player: usize,
    /// In a window, whatever its options say.
    pub windowed: bool,
}

static ASKED: OnceLock<Asked> = OnceLock::new();
/// The controller of this start, once it is known.
static GIVEN: OnceLock<Given> = OnceLock::new();

#[derive(Default, Clone, Debug, PartialEq)]
struct Given {
    chosen: Option<Chosen>,
    missing: bool,
}

thread_local! {
    static AS_PLAYER: Cell<usize> = const { Cell::new(0) };
}

/// Whose copy of the game this is about: 1, or 2 for the one that runs beside it.
pub fn player() -> usize {
    match AS_PLAYER.get() {
        0 => ASKED.get().map_or(1, |a| a.player.max(1)),
        n => n,
    }
}

/// Do something with a player's own copy.
pub fn as_player<T>(n: usize, what: impl FnOnce() -> T) -> T {
    let before = AS_PLAYER.replace(n);
    let done = what();
    AS_PLAYER.set(before);
    done
}

/// What a game's running marker, record and logs are named by, for this player's copy.
pub fn key(game: &str) -> String {
    key_of(game, player())
}

pub fn key_of(game: &str, player: usize) -> String {
    if player < 2 { game.to_string() } else { format!("{game}+{player}") }
}

/// The game and the player such a name is of.
pub fn game_of(key: &str) -> (&str, usize) {
    let is = |n: &str| n.parse().ok().filter(|n| (2..=crate::instances::MOST).contains(n));
    key.rsplit_once('+').and_then(|(game, n)| Some((game, is(n)?))).unwrap_or((key, 1))
}

/// Whether this start is to be in a window.
pub fn windowed() -> bool {
    ASKED.get().is_some_and(|a| a.windowed)
}

/// Whether the Xbox or PS button opens the in-game menu while Steam runs too. In Steam's gaming mode it is always Steam's.
fn home_button() {
    if crate::settings::Settings::load().home_with_steam && !crate::util::game_mode() {
        std::env::set_var(HOME_VAR, "1");
    } else {
        std::env::remove_var(HOME_VAR);
    }
}

/// What `pogue --run` starts is a start of its own. Where the rule can't be kept to, everything is as without it.
pub fn enter(asked: Asked) {
    let _ = ASKED.set(asked);
    home_button();
    std::env::remove_var(START_VAR);
    if Controllers::new(None).fd().is_none() {
        std::env::remove_var(KEPT_VAR);
        return;
    }
    std::env::set_var(KEPT_VAR, "1");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    std::env::set_var(START_VAR, format!("pogue-{}-{now:x}", std::process::id()));
}

/// This start's name, if it has one.
pub fn start_name() -> Option<String> {
    std::env::var(START_VAR).ok().filter(|n| !n.is_empty())
}

/// The name of one of several players' starts.
pub fn start_of(player: usize) -> Option<String> {
    Some(format!("{}-{player}", start_name()?))
}

/// The controller this start gets, looked up once: the one asked for, or else the one in the game's options. An error is for
/// whoever typed it.
pub fn look_up(app: &App) -> Result<(), String> {
    let asked = ASKED.get().cloned().unwrap_or_default();
    let chosen = Choice::load(&app.play_key()).controller.filter(|_| asked.player < 2);
    let is = match (asked.controller, chosen) {
        (None, None) => Given::default(),
        (Some(want), _) => {
            let on = on(app).filter(|o| o.can(app)).ok_or("what this game runs on can't keep a controller to one start of it")?; // not translated: the command line's
            named(&want, if want == KEYBOARD { Vec::new() } else { on.plugged() })?
        }
        (None, Some(c)) => match on(app).filter(|o| o.can(app)) {
            Some(on) => Given { missing: on.plugged().iter().all(|p| p.id != c.id), chosen: Some(c) },
            None => Given::default(),
        },
    };
    let _ = GIVEN.set(is);
    Ok(())
}

/// The controller that was typed: an id, or the name of one that is plugged in.
fn named(want: &str, plugged: Vec<Controller>) -> Result<Given, String> {
    if want == KEYBOARD {
        return Ok(Given { chosen: Some(Chosen { id: KEYBOARD.into(), name: KEYBOARD.into() }), missing: false });
    }
    let found = plugged.iter().find(|p| p.id == want).or_else(|| plugged.iter().find(|p| p.name.to_lowercase() == want.to_lowercase()));
    if let Some(p) = found {
        return Ok(Given { chosen: Some(Chosen { id: p.id.clone(), name: p.name.clone() }), missing: false });
    }
    // (one that will be plugged in later is waited for)
    let (guid, nth) = want.split_once('#').unwrap_or((want, "2"));
    if guid.len() == 32 && guid.chars().all(|c| c.is_ascii_hexdigit()) && nth.parse::<u32>().is_ok_and(|n| n > 1) {
        return Ok(Given { chosen: Some(Chosen { id: want.into(), name: want.into() }), missing: true });
    }
    let all: Vec<String> = plugged.iter().map(|p| format!("\n  {}  {}", p.id, p.name)).collect();
    Err(format!("no controller {want}. Plugged in:{}", if all.is_empty() { " none".into() } else { all.concat() })) // not translated: the command line's
}

/// The id of the controller this start was given (`keyboard`: none, only that).
pub fn given() -> Option<String> {
    Some(GIVEN.get()?.chosen.as_ref()?.id.clone())
}

/// The name of the one it waits for, as it isn't plugged in.
pub fn waits_for() -> Option<String> {
    GIVEN.get().filter(|g| g.missing).and_then(|g| g.chosen.as_ref()).map(|c| c.name.clone())
}

/// Holds the controller of a game whose runner only asks whose they are.
pub struct Held(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        // (its note goes with it)
        self.1.take().map(std::thread::JoinHandle::join);
    }
}

/// Give this start its controller, until what is returned goes. None: it was given none, or that can't be done here.
pub fn hold() -> Option<Held> {
    let ids: Vec<String> = given().into_iter().collect();
    if ids.is_empty() || start_name().is_none() {
        return None;
    }
    let all = Controllers::new(None);
    all.fd()?;
    all.give(Some(&ids));
    let mut changes = gamepad::Changes::new();
    let mut before = gamepad::devices();
    all.plugged(&before);
    let over = Arc::new(AtomicBool::new(false));
    let is_over = over.clone();
    let holds = std::thread::spawn(move || {
        // (one that comes back is nobody's for a moment, which is long enough for this to see it)
        while !is_over.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
            // (opening every controller takes a while: only when /dev/input has changed, or now and then)
            if changes.due() {
                let now = gamepad::devices();
                if now != before {
                    all.plugged(&now);
                    before = now;
                }
            }
            all.changed();
        }
    });
    Some(Held(over, Some(holds)))
}

// ------------------------------------------------------------------------------------------------------ Pogue's window

/// Pogue's own window among all of these programs.
fn own() -> &'static Controllers {
    static OWN: OnceLock<Controllers> = OnceLock::new();
    OWN.get_or_init(|| {
        let all = Controllers::new(None);
        // (whatever game started this Pogue)
        all.start(None);
        all
    })
}

/// Pogue's window is in front, or no longer.
pub fn window(front: bool) {
    static LAST: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if *last != Some(front) {
        *last = Some(front);
        own().window(Some(front));
    }
}

/// Whether a controller is for Pogue's window now.
pub fn is_ours(device: &Path) -> bool {
    own().changed();
    own().mine(device)
}

/// Whether a controller is for this running game now. One that Pogue knows no start of, from an older version, has them all.
pub fn is_for(key: &str, device: &Path) -> bool {
    let Some(name) = play::start_name(key) else { return true };
    own().changed();
    // (each of several players has a start of their own)
    let each = (1..=crate::instances::MOST).map(|n| format!("{name}-{n}"));
    let is = |n: &str| own().ask(Some(n), device) == Answer::Yes;
    if play::is_for_several(key) { each.into_iter().any(|n| is(&n)) } else { is(&name) }
}

// ----------------------------------------------------------------------------------------- a Windows game's second copy

/// Where the Wine prefixes of the second copies are.
pub fn copies() -> PathBuf {
    paths::gui_data().join("players")
}

/// The Wine prefix of a player's own copy of a Windows game.
pub fn prefix_of(id: &str, player: usize) -> PathBuf {
    copies().join(format!("{id}-{player}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_for_each_copy() {
        assert_eq!((key_of("win:a", 1), key_of("win:a", 2)), ("win:a".into(), "win:a+2".into()));
        assert_eq!((game_of("win:a+2"), game_of("win:a"), game_of("linux:a+b"), game_of("linux:a+9")), (("win:a", 2), ("win:a", 1), ("linux:a+b", 1), ("linux:a+9", 1)));
        assert_eq!((player(), as_player(2, || key("x")), player()), (1, "x+2".into(), 1));
    }

    #[test]
    fn the_controller_that_was_typed() {
        let id = "030000005e0400008e02000014010000";
        let there = || vec![Controller { id: id.into(), name: "Pad".into() }, Controller { id: format!("{id}#2"), name: "Pad".into() }];
        let of = |w: &str| named(w, there()).map(|g| (g.chosen.unwrap().id, g.missing));
        assert_eq!(of(&format!("{id}#2")), Ok((format!("{id}#2"), false)));
        assert_eq!(of("pad"), Ok((id.into(), false)));
        assert_eq!(of(&format!("{id}#3")), Ok((format!("{id}#3"), true)));
        assert_eq!(of("keyboard"), Ok(("keyboard".into(), false)));
        assert!(of("another").unwrap_err().contains(id) && of(&format!("{id}#x")).is_err());
    }
}
