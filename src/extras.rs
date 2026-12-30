//! Downloadable content and updates that are here without the game they are for: one entry in the library for each such game,
//! which can't be played (playable.rs) until the game itself is there. It is called what the game will be, so the game takes
//! its place. One the player removed, or whose game they removed, stays out until some of its content is added again.
use crate::consoles::{read_json, write_json, Console, Known};
use crate::others::Game;
use crate::paths;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;

/// One of them, as a console's runner describes it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Extra {
    pub path: PathBuf,
    /// "dlc" or "update".
    pub kind: String,
    /// Its game's number.
    pub title_id: String,
    pub name: String,
    /// Its game's name, where it says that.
    pub game: String,
}

impl Extra {
    /// What it is called, for the player.
    pub fn title(&self) -> String {
        let file = || self.path.file_name().unwrap_or_default().to_string_lossy().to_string();
        Some(self.name.trim()).filter(|n| !n.is_empty()).map_or_else(file, str::to_string)
    }
    /// What its game is called by, as when it is there itself.
    fn of(&self, c: Console) -> String {
        c.base(&Known { title_id: self.title_id.clone(), name: self.game.clone(), ..Default::default() })
    }
}

/// The games' entries for these, without the games that are in the library (`there`) or were taken out of it (`out`).
fn entries(c: Console, all: &[Extra], there: &BTreeSet<String>, out: &BTreeSet<(String, String)>) -> Vec<Game> {
    let mut games: BTreeMap<String, Vec<Extra>> = BTreeMap::new();
    // (one that doesn't say whose it is belongs to nothing)
    for e in all.iter().filter(|e| !e.title_id.trim().is_empty()) {
        let of = games.entry(e.of(c)).or_default();
        if !of.iter().any(|o| o.path == e.path) {
            of.push(e.clone());
        }
    }
    let key = c.source().key();
    games.into_iter().filter(|(id, _)| !there.contains(id) && !out.contains(&(key.to_string(), id.clone()))).map(|(id, mut extras)| {
        extras.sort_by_cached_key(|e| (e.title().to_lowercase(), e.path.clone()));
        let name = extras.iter().map(|e| e.game.trim()).find(|n| !n.is_empty());
        let title = name.map_or_else(|| t!("Unknown game ({id})", id = extras[0].title_id), str::to_string);
        let dir = extras[0].path.parent().map(PathBuf::from);
        Game { extras, dir, ..c.to_game(&id, &Known { name: title, ..Default::default() }) }
    }).collect()
}

/// The entries of every console.
pub fn scan() -> Vec<Game> {
    let out = Out::load().0;
    Console::ALL.into_iter().flat_map(|c| {
        let all = all_of(c);
        if all.is_empty() {
            return Vec::new();
        }
        let there = c.games().values().map(|k| c.base(k)).collect();
        entries(c, &all, &there, &out)
    }).collect()
}

/// What is here of a console's.
fn all_of(_c: Console) -> Vec<Extra> {
    // (for testing: a file with a list for each console, by its key)
    #[cfg(debug_assertions)]
    if let Some(f) = std::env::var_os("POGUE_TEST_EXTRAS") {
        return read_json::<BTreeMap<String, Vec<Extra>>>(f.as_ref()).remove(_c.source().key()).unwrap_or_default();
    }
    Vec::new()
}

/// The games that get no entry: (console's key, what the game is called by).
#[derive(Serialize, Deserialize, Default)]
struct Out(BTreeSet<(String, String)>);

impl Out {
    fn load() -> Out {
        read_json(&file())
    }
    fn change(f: impl FnOnce(&mut BTreeSet<(String, String)>) -> bool) {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = Out::load();
        if f(&mut all.0) {
            let _ = write_json(&file(), &all);
        }
    }
}

fn file() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("pogue-extras-{}.json", std::process::id()));
    }
    paths::gui_data().join("folders").join("extras.json")
}

/// The player took this game, or its entry, out of the library.
pub fn put_out(c: Console, base: &str) {
    Out::change(|all| all.insert((c.source().key().into(), base.into())));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extra(path: &str, id: &str, name: &str, game: &str) -> Extra {
        Extra { path: path.into(), kind: "dlc".into(), title_id: id.into(), name: name.into(), game: game.into() }
    }

    #[test]
    fn one_entry_for_each_game_that_is_not_there() {
        let c = Console::Xbox360;
        let all = [extra("/g/b", "425307DB", "Second Island", ""), extra("/g/a", "425307db", "First Island", "Paper Boats"), extra("/g/a", "425307DB", "First Island", "Paper Boats"),
            extra("/g/c", "415607E6", " ", ""), extra("/g/d", "", "Nobody's", "Kites")];
        let (none, no) = (BTreeSet::new(), BTreeSet::new());
        let got = entries(c, &all, &none, &no);
        assert_eq!(got.iter().map(|g| (g.id.as_str(), g.title.as_str())).collect::<Vec<_>>(),
            [("xbox360:415607e6", "Unknown game (415607E6)"), ("xbox360:425307db", "Paper Boats")]);
        assert_eq!(got[1].extras.iter().map(Extra::title).collect::<Vec<_>>(), ["First Island", "Second Island"]);
        assert_eq!(got[0].extras[0].title(), "c");
        // the game is called the same
        let game = Known { title_id: "425307DB".into(), name: "Paper Boats".into(), ..Default::default() };
        assert_eq!(c.base(&game), "425307db");
        assert_eq!(entries(c, &all, &[c.base(&game)].into(), &no).len(), 1);
        assert_eq!(entries(c, &all, &none, &[("xbox360".into(), c.base(&game))].into()).len(), 1);
        // and it can't be played
        let apps: Vec<crate::apps::App> = got.iter().map(crate::others::to_app).collect();
        assert!(apps.iter().all(|a| crate::playable::why(a) == Some(crate::playable::Why::Extras)));
    }
}
