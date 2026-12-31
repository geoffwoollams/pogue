//! Downloadable content and updates that are here without the game they are for: one entry in the library for each such game,
//! which can't be played (playable.rs) until the game itself is there. It is called what the game will be, so the game takes
//! its place. One the player removed, or whose game they removed, stays out until some of its content is added again.
use crate::consoles::{read_json, write_json, Console, Extra, Known};
use crate::others::Game;
use crate::paths;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;

/// What the game of one is called by, as when it is there itself. (All that a Wii's says is how the game's id starts.)
fn game_of(c: Console, e: &Extra) -> String {
    c.base(&Known { title_id: e.game_id().into(), name: e.game.clone(), ..Default::default() })
}

/// The games' entries for these, without the games that were taken out of the library.
fn entries(c: Console, all: &[Extra], out: &BTreeSet<(String, String)>) -> Vec<Game> {
    let mut games: BTreeMap<String, Vec<Extra>> = BTreeMap::new();
    // (one that doesn't say whose it is belongs to nothing)
    let key = c.source().key();
    let mut all: Vec<(String, &Extra)> = all.iter().filter(|e| !e.title_id.trim().is_empty()).map(|e| (game_of(c, e), e)).filter(|(id, _)| !out.contains(&(key.to_string(), id.clone()))).collect();
    // (what several games share is in one entry, and that is another's of theirs if there is one)
    all.sort_by_key(|(_, e)| e.games.len());
    for (id, e) in all {
        let its = e.games.iter().map(|g| game_of(c, &Extra { games: vec![g.clone()], ..e.clone() })).find(|g| games.contains_key(g));
        let of = games.entry(its.unwrap_or(id)).or_default();
        if !of.iter().any(|o| o.is(e)) {
            of.push(e.clone());
        }
    }
    // (the only ones of these with such are the Wii's)
    let system = if c == Console::Nintendo { "wii" } else { "" };
    games.into_iter().map(|(id, mut extras)| {
        extras.sort_by_cached_key(|e| (e.title().to_lowercase(), e.path.clone()));
        let name = extras.iter().map(|e| e.game.trim()).find(|n| !n.is_empty());
        let title = name.map_or_else(|| t!("Unknown game ({id})", id = extras[0].game_id()), str::to_string);
        let dir = extras[0].path.parent().map(PathBuf::from);
        Game { extras, dir, ..c.to_game(&id, &Known { name: title, system: system.into(), ..Default::default() }) }
    }).collect()
}

/// The entries of every console.
pub fn scan() -> Vec<Game> {
    let out = Out::load().0;
    Console::ALL.into_iter().flat_map(|c| {
        entries(c, &c.extras_without_game(), &out)
    }).collect()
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

/// The player took this game, or its entry, out of the library, and these are its extra content and updates.
pub fn put_out(c: Console, base: &str, its: &[Extra]) {
    let ids: BTreeSet<String> = its.iter().map(|e| game_of(c, e)).chain([base.to_string()]).collect();
    Out::change(|all| {
        let before = all.len();
        all.extend(ids.into_iter().map(|id| (c.source().key().to_string(), id)));
        all.len() != before
    });
}

/// The player lets all come back.
pub fn all_back() {
    Out::change(|all| !std::mem::take(all).is_empty());
}

/// Some was added for these games that wasn't here before: they may have an entry again.
pub fn back(c: Console, new: &[Extra]) {
    if !new.is_empty() {
        let key = c.source().key();
        let games: BTreeSet<String> = new.iter().map(|e| game_of(c, e)).collect();
        Out::change(|all| {
            let before = all.len();
            all.retain(|(k, id)| k != key || !games.contains(id));
            all.len() != before
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extra(path: &str, id: &str, name: &str, game: &str) -> Extra {
        Extra { path: path.into(), kind: "dlc".into(), title_id: id.into(), name: name.into(), game: game.into(), ..Default::default() }
    }

    #[test]
    fn one_entry_for_each_game_that_is_not_there() {
        let c = Console::Xbox360;
        let all = [extra("/g/b", "425307DB", "Second Island", ""), extra("/g/a", "425307db", "First Island", "Paper Boats"), extra("/g/a", "425307DB", "First Island", "Paper Boats"),
            extra("/g/c", "415607E6", " ", ""), extra("/g/d", "", "Nobody's", "Kites")];
        let got = entries(c, &all, &BTreeSet::new());
        assert_eq!(got.iter().map(|g| (g.id.as_str(), g.title.as_str())).collect::<Vec<_>>(),
            [("xbox360:415607e6", "Unknown game (415607E6)"), ("xbox360:425307db", "Paper Boats")]);
        assert_eq!(got[1].extras.iter().map(Extra::title).collect::<Vec<_>>(), ["First Island", "Second Island"]);
        assert_eq!(got[0].extras[0].title(), "415607E6");
        // the game is called the same
        let game = Known { title_id: "425307DB".into(), name: "Paper Boats".into(), ..Default::default() };
        assert_eq!(c.base(&game), "425307db");
        assert_eq!(entries(c, &all, &[("xbox360".into(), c.base(&game))].into()).len(), 1);
        // a Wii's says how the game's id starts; what is for several is in the entry that one of them has
        let c = Console::Nintendo;
        let of = |path: &str, games: &[&str]| Extra { games: games.iter().map(|g| g.to_string()).collect(), ..extra(path, "sZAE", path, "") };
        let all = [of("/g/a", &["SZAE", "SZBE"]), of("/g/b", &["SZBE"]), of("/g/c", &["WTSP"])];
        let is = |out: &[(&str, &str)]| {
            let out = out.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
            entries(c, &all, &out).iter().map(|g| (g.id.clone(), g.title.clone(), g.extras.len())).collect::<Vec<_>>()
        };
        let one = |id: &str, name: &str, n| (format!("gamecube:{id}"), format!("Unknown game ({name})"), n);
        assert_eq!(is(&[]), [one("szbe", "SZAE", 2), one("wtsp", "WTSP", 1)]);
        assert_eq!(is(&[("gamecube", "szae"), ("gamecube", "szbe")]), [one("wtsp", "WTSP", 1)]);
        assert_eq!(is(&[("gamecube", "szbe")])[0], one("szae", "SZAE", 1));
        // taken out, they stay out, until the player lets all come back
        assert_eq!(entries(Console::Nintendo, &all, &Out::load().0).len(), 2);
        put_out(Console::Nintendo, "szbe", &all[..2]);
        assert_eq!(entries(Console::Nintendo, &all, &Out::load().0).iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["gamecube:wtsp"]);
        all_back();
        assert_eq!(entries(Console::Nintendo, &all, &Out::load().0).len(), 2);
        let _ = std::fs::remove_file(file());
        // and it can't be played
        let apps: Vec<crate::apps::App> = got.iter().map(crate::others::to_app).collect();
        assert!(apps.iter().all(|a| crate::playable::why(a) == Some(crate::playable::Why::Extras)));
    }
}
