//! What happens at this computer, told to the owner's desk (Pogue Manager) for its log: which games are played, and who
//! invites whom. Never what is typed, nor files, addresses or the code. Outside arcade mode nothing is kept.
//!
//! Each thing is told once, by the computer where somebody did it. A game's start and end are told by its `--run` process,
//! or by the library when it has to kill that one: a file for each running game says what is still to be told.
use super::{boot, dir, is_on, station_dir};
use crate::consoles::{read_json, write_json};
use crate::{play, util};
use pogue_arcade_protocol::events;
pub use pogue_arcade_protocol::events::What;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// A game that ends before this didn't start.
const STARTS_IN: Duration = Duration::from_secs(3);
/// Who else is in the lobby the game was started from, a name a line.
pub const WITH_VAR: &str = "POGUE_ARCADE_WITH";

pub fn tell(what: What) {
    if !is_on() {
        return;
    }
    // (for tests: every line, in order)
    #[cfg(debug_assertions)]
    if let Some(f) = std::env::var_os("POGUE_TEST_TOLD") {
        use std::io::Write;
        let line = serde_json::to_string(&what).unwrap_or_default() + "\n";
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(f).and_then(|mut f| f.write_all(line.as_bytes()));
    }
    // (names are only kept for a desk to fetch)
    if !super::has_desk() {
        return;
    }
    if let Err(e) = super::keeper::event(what) {
        eprintln!("pogue: arcade mode: {e}");
    }
}

/// Whose doings the next ones are, as others see them; and for the desk, which asks often, who that is.
pub fn player() {
    super::know_player();
    if is_on() && super::has_desk() {
        let name = crate::net::lobby::player_name(&crate::settings::Settings::load());
        if let Err(e) = events::player(&station_dir(), &name) {
            eprintln!("pogue: arcade mode: {e}");
        }
    }
}

// ----------------------------------------------------------------------------------------------------------------- games

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Game {
    title: String,
    kind: String,
    with: Vec<String>,
    /// When it started, and in which start of the computer.
    start: u64,
    boot: String,
    /// The desk knows that it started.
    told: bool,
}

/// The game of this `--run` process, its key once it is running, and whether it is over.
static MINE: Mutex<Option<(Game, Option<String>, bool)>> = Mutex::new(None);

fn mine() -> MutexGuard<'static, Option<(Game, Option<String>, bool)>> {
    MINE.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn running() -> PathBuf {
    dir().join("running")
}
fn file(key: &str) -> PathBuf {
    super::layer::real(running()).join(format!("{key}.json"))
}

impl Game {
    fn launched(&mut self) {
        if !std::mem::replace(&mut self.told, true) {
            tell(What::Launched { game: self.title.clone(), kind: self.kind.clone(), with: self.with.clone() });
        }
    }
    fn ended(mut self) {
        self.launched();
        tell(What::Ended { game: self.title, kind: self.kind, secs: util::now().saturating_sub(self.start) });
    }
}

/// What a game that runs is called.
pub fn title(key: &str) -> Option<String> {
    Some(read_json::<Game>(&file(key)).title).filter(|t| !t.is_empty())
}

/// What this `--run` process is about to start.
pub fn starts(a: &crate::apps::App) {
    if is_on() {
        let with = std::env::var(WITH_VAR).unwrap_or_default().lines().map(String::from).collect();
        *mine() = Some((Game { title: super::contents::title(a), kind: super::contents::kind(a), with, ..Default::default() }, None, false));
    }
}

/// It runs.
pub fn started(key: &str) {
    let mut m = mine();
    let Some((g, k @ None, _)) = m.as_mut() else { return };
    *k = Some(key.into());
    (g.start, g.boot) = (util::now(), boot());
    let _ = std::fs::create_dir_all(super::layer::real(running()));
    let _ = write_json(&file(key), g);
    let key = key.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(STARTS_IN);
        if let Some((g, _, false)) = mine().as_mut() {
            g.launched();
            let _ = write_json(&file(&key), g);
        }
    });
}

/// It is over. `failed`: not as it should be.
pub fn over(o: &play::Outcome, failed: bool) {
    let mut m = mine();
    let Some((g, key, over @ false)) = m.as_mut() else { return };
    *over = true;
    let (game, kind) = (g.title.clone(), g.kind.clone());
    match (failed, key.is_some()) {
        (true, true) if g.told || o.crash.is_some() => tell(What::Crashed { game, kind }),
        (true, _) => tell(What::NotStarted { game, kind }),
        (false, true) => g.clone().ended(),
        (false, false) => {}
    }
    // (last: whoever kills this process looks whether it is still there)
    if let Some(k) = key {
        let _ = std::fs::remove_file(file(k));
    }
}

/// The game's `--run` process was killed, or died: what it didn't tell any more.
pub fn killed(key: &str) {
    let f = file(key);
    if !is_on() || !f.is_file() {
        return;
    }
    let g: Game = read_json(&f);
    if std::fs::remove_file(&f).is_ok() && g.boot == boot() && !g.title.is_empty() {
        g.ended();
    }
}

/// None is running any more.
pub fn all_over() {
    for f in std::fs::read_dir(running()).into_iter().flatten().flatten() {
        if let Some(key) = f.file_name().to_string_lossy().strip_suffix(".json") {
            killed(key);
        }
    }
}
