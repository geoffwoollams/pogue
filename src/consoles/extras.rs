//! Extra content and updates for a console's games, which are files of their own: they stay where the player has them, and are
//! given to their game each time it starts. Here is the list of those that are known, in `extras.json` of the console's folder.
use super::{detect, lock_games, read_json, write_json, Console, Known};
use crate::jobs::Ctx;
use crate::util;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One of them, as its runner describes it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Extra {
    pub path: PathBuf,
    /// "dlc" or "update".
    pub kind: String,
    /// The game it is for.
    pub title_id: String,
    pub name: String,
    /// That game's name, when it says that.
    pub game: String,
    /// Where a runner puts it on the console's hard disk: a path in the data folder.
    pub place: String,
    /// The disk it is on.
    pub disk: u64,
    /// The copy of the game that was asked whether it takes this update, and its answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked: Option<PathBuf>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unfit: bool,
}

impl Extra {
    pub fn is_for(&self, k: &Known) -> bool {
        self.title_id.eq_ignore_ascii_case(&k.title_id)
    }
    pub fn is_update(&self) -> bool {
        self.kind == "update"
    }
    pub fn title(&self) -> &str {
        [&self.name, &self.title_id].into_iter().find(|n| !n.trim().is_empty()).map_or("", |n| n.trim())
    }
    /// Its game's name, as far as it says one.
    pub fn game_title(&self) -> &str {
        [&self.game, &self.title_id].into_iter().find(|n| !n.trim().is_empty()).map_or("", |n| n.trim())
    }
    /// This copy of the game doesn't take it.
    pub fn is_refused_by(&self, k: &Known) -> bool {
        self.unfit && self.asked.as_ref() == Some(&k.path)
    }
    fn is_there(&self) -> bool {
        !crate::folders::is_away(&self.path) && self.path.is_file()
    }
    /// The player deleted it, or moved it: the disk it was on is there without it. (One that is away comes back.)
    fn is_gone(&self) -> bool {
        use std::os::unix::fs::MetadataExt;
        let disk = || self.path.ancestors().find_map(|a| a.metadata().ok()).map(|m| m.dev());
        self.disk != 0 && !self.is_there() && !crate::folders::is_away(&self.path) && disk() == Some(self.disk)
    }

    /// What to say once it is known.
    fn added(&self, all: &[Known]) -> String {
        let name = self.title();
        match all.iter().find(|k| self.is_for(k)) {
            Some(k) if self.is_refused_by(k) => t!("{name} was made for another edition of {title}: the game starts without it", name, title = k.name),
            Some(k) => t!("{name} is added to {title}", name, title = k.name),
            None => t!("{name} is added, but its game isn't in your library yet: {title}", name, title = self.game_title()),
        }
    }
}

/// So many are named one by one, more are counted.
const NAMED: usize = 8;

/// What to say about those that were added.
pub fn added(c: Console, found: &[Extra]) -> Vec<String> {
    let games: Vec<Known> = c.games().into_values().collect();
    // (as it is now: its game may have been asked since)
    let now = c.all_extras();
    let mut said: Vec<String> = Vec::new();
    for e in found {
        let line = now.iter().find(|n| n.path == e.path).unwrap_or(e).added(&games);
        if !said.contains(&line) {
            said.push(line);
        }
    }
    if said.len() > NAMED {
        let all = said.len();
        // (what isn't as expected is worth a line)
        let odd = |e: &&Extra| games.iter().find(|k| e.is_for(k)).is_none_or(|k| e.is_refused_by(k));
        let mut some: Vec<String> = found.iter().filter_map(|e| now.iter().find(|n| n.path == e.path)).filter(odd).take(NAMED).map(|e| e.added(&games)).collect();
        some.dedup();
        some.insert(0, tn!(all, "{n} update or extra content file was added", "{n} updates and extra content files were added"));
        return some;
    }
    said
}

impl Console {
    fn extras_file(self) -> PathBuf {
        self.dir().join("extras.json")
    }

    /// Every one that is known, whether its game is in the library or not, and its disk there or not.
    pub fn all_extras(self) -> Vec<Extra> {
        read_json::<Vec<Extra>>(&self.extras_file()).into_iter().filter(|e| !e.is_gone()).collect()
    }

    /// Those of a game.
    pub fn extras_of(self, k: &Known) -> Vec<Extra> {
        self.all_extras().into_iter().filter(|e| e.is_for(k)).collect()
    }

    /// Those whose game isn't in the library.
    pub fn extras_without_game(self) -> Vec<Extra> {
        let games = self.games();
        self.all_extras().into_iter().filter(|e| !games.values().any(|k| e.is_for(k))).collect()
    }

    /// Those a game is started with: the ones it takes and whose files are there.
    pub fn extras_to_start(self, k: &Known) -> Vec<Extra> {
        let mut all: Vec<Extra> = self.extras_of(k).into_iter().filter(|e| !e.is_refused_by(k) && e.is_there()).collect();
        // (the same content in two places counts once)
        let mut places = std::collections::HashSet::new();
        all.retain(|e| places.insert(e.place.to_lowercase()));
        all
    }

    /// Keep these too. One that is known already is brought up to date.
    pub(super) fn keep_extras(self, found: &[Extra]) -> Result<(), String> {
        if found.is_empty() {
            return Ok(());
        }
        let _one = lock_games();
        let mut all: Vec<Extra> = util::json_to_change(&self.extras_file())?;
        let before = all.clone();
        for e in found {
            match all.iter_mut().find(|a| a.path == e.path) {
                Some(a) if a.place == e.place => *a = Extra { asked: a.asked.take(), unfit: a.unfit, ..e.clone() },
                Some(a) => *a = e.clone(),
                None => all.push(e.clone()),
            }
        }
        // (one that was moved: the same content is where it was no longer)
        all.retain(|a| found.iter().any(|e| e.path == a.path) || !found.iter().any(|e| e.place == a.place) || a.is_there());
        if all != before { write_json(&self.extras_file(), &all) } else { Ok(()) }
    }

    /// Ask the games that weren't asked yet whether they take their updates, which are made for one edition of a game each.
    pub(super) fn ask_about_updates(self) {
        let games = self.games();
        let waits = |e: &Extra, k: &Known| e.is_update() && e.is_for(k) && e.asked.as_ref() != Some(&k.path);
        for e in self.all_extras() {
            let Some(k) = games.values().find(|k| e.is_for(k)).filter(|k| waits(&e, k)) else { continue };
            let Some(takes) = self.runner().takes_update(self, k, &e) else { continue };
            let _one = lock_games();
            let Ok(mut all) = util::json_to_change::<Vec<Extra>>(&self.extras_file()) else { return };
            if let Some(a) = all.iter_mut().find(|a| a.path == e.path) {
                (a.asked, a.unfit) = (Some(k.path.clone()), !takes);
                let _ = write_json(&self.extras_file(), &all);
            }
        }
    }

    /// Those at a place, kept. `alone`: there is no game with them.
    pub(super) fn take_extras(self, ctx: &Ctx, place: &Path, alone: bool, failed: &mut Vec<String>) -> Vec<Extra> {
        let all = self.runner().extras(self, place).unwrap_or_else(|_| {
            if alone && detect::has_extras(place) {
                failed.push(t!("{name}: {message}", name = file_name(place), message = t!("what {console} games run on has to be updated first: add it again after that", console = self.name())));
            }
            Vec::new()
        });
        let (good, bad): (Vec<Extra>, Vec<Extra>) = all.into_iter().partition(|e| !e.place.is_empty());
        failed.extend(bad.iter().map(|e| t!("{name}: {message}", name = file_name(&e.path), message = t!("its files are damaged or incomplete"))));
        if let Err(e) = self.keep_extras(&good) {
            ctx.warning(e.clone());
            failed.push(e);
            return Vec::new();
        }
        good
    }

    /// What the player should know about a game's.
    pub fn extra_notes(self, k: &Known) -> Vec<String> {
        let (mut used, mut away, mut unfit) = (Vec::new(), Vec::new(), Vec::new());
        for e in self.extras_of(k) {
            let to = if e.is_refused_by(k) { &mut unfit } else if e.is_there() { &mut used } else { &mut away };
            let name = e.title().to_string();
            if !to.contains(&name) {
                to.push(name);
            }
        }
        let mut notes = Vec::new();
        if !used.is_empty() {
            notes.push(t!("Updates and extra content: {names}", names = used.join(", ")));
        }
        if !away.is_empty() {
            notes.push(t!("These aren't where they were, and the game starts without them: {names}", names = away.join(", ")));
        }
        if !unfit.is_empty() {
            notes.push(t!("Made for another edition of the game, and not used: {names}", names = unfit.join(", ")));
        }
        notes
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_string()
}
