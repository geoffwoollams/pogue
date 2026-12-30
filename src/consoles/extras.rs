//! Extra content and updates for a console's games, which are files of their own: they stay where the player has them, and are
//! given to their game each time it starts. Here is the list of those that are known, in `extras.json` of the console's folder.
use super::{detect, lock_games, read_json, write_json, Console, Known};
use crate::jobs::Ctx;
use crate::reach::{self, How, Not};
use crate::util;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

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
    /// It was made for that very edition of the game.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exact: bool,
    /// The game was started without it, since it is away: the player knows.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub without: bool,
    /// Whether its file is there now (`seen`).
    #[serde(skip)]
    pub there: bool,
    /// That isn't known: its disk hasn't answered yet.
    #[serde(skip)]
    pub unsure: bool,
    /// The player deleted it, or moved it. (One whose disk is away comes back.)
    #[serde(skip)]
    pub gone: bool,
    /// The game would take it, but has one that was made for its very edition (`settle`).
    #[serde(skip)]
    pub gives_way: bool,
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
        (self.unfit || self.gives_way) && self.asked.as_ref() == Some(&k.path)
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
    let mut now = c.all_extras();
    games.iter().for_each(|k| settle(&mut now, k));
    // (of an update that came for several editions, the one that is used matters)
    let quiet = |e: &Extra| e.gives_way
        && now.iter().any(|o| o.exact && o.title_id.eq_ignore_ascii_case(&e.title_id) && found.iter().any(|f| f.path == o.path));
    let (mut said, mut odd): (Vec<String>, Vec<String>) = Default::default();
    let mut away = std::collections::HashSet::new();
    for e in found {
        let e = now.iter().find(|n| n.path == e.path).unwrap_or(e);
        // (nor is a game that isn't here named for every edition)
        if quiet(e) || e.is_update() && !games.iter().any(|k| e.is_for(k)) && !away.insert(e.title_id.to_lowercase()) {
            continue;
        }
        let line = e.added(&games);
        if !said.contains(&line) {
            // (what isn't as expected is worth a line, however many there are)
            if games.iter().find(|k| e.is_for(k)).is_none_or(|k| e.is_refused_by(k)) {
                odd.push(line.clone());
            }
            said.push(line);
        }
    }
    if said.len() > NAMED {
        let all = found.len();
        odd.truncate(NAMED);
        odd.insert(0, tn!(all, "{n} update or extra content file was added", "{n} updates and extra content files were added"));
        return odd;
    }
    said
}

/// Where one of the updates was made for this very copy of the game, those for other editions aren't used.
fn settle(all: &mut [Extra], k: &Known) {
    let its = |e: &Extra| e.is_update() && e.is_for(k) && e.asked.as_ref() == Some(&k.path);
    if all.iter().any(|e| its(e) && e.exact && !e.gone) {
        all.iter_mut().filter(|e| its(e) && !e.exact).for_each(|e| e.gives_way = true);
    }
}

impl Console {
    fn extras_file(self) -> PathBuf {
        self.dir().join("extras.json")
    }

    /// Every one that is known, whether its game is in the library or not, and its disk there or not.
    pub fn all_extras(self) -> Vec<Extra> {
        seen(read_json(&self.extras_file()), How::at_most(GLANCE)).into_iter().filter(|e| !e.gone).collect()
    }

    /// The same, without a look at whether they are there.
    pub fn known_extras(self) -> Vec<Extra> {
        read_json(&self.extras_file())
    }

    /// Those whose game isn't in the library.
    pub fn extras_without_game(self) -> Vec<Extra> {
        let games = self.games();
        self.all_extras().into_iter().filter(|e| !games.values().any(|k| e.is_for(k))).collect()
    }

    /// Those of a game.
    pub fn extras_of(self, k: &Known) -> Vec<Extra> {
        let mut all: Vec<Extra> = self.all_extras().into_iter().filter(|e| e.is_for(k)).collect();
        settle(&mut all, k);
        all
    }

    /// Those a game is started with: the ones it takes and whose files are there.
    pub fn extras_to_start(self, k: &Known) -> Vec<Extra> {
        let its = read_json::<Vec<Extra>>(&self.extras_file()).into_iter().filter(|e| e.is_for(k) && !e.is_refused_by(k)).collect();
        let mut all = seen(its, START);
        settle(&mut all, k);
        all.retain(|e| e.there && !e.is_refused_by(k));
        // (the same content in two places counts once)
        let mut places = std::collections::HashSet::new();
        all.retain(|e| places.insert(e.place.to_lowercase()));
        all
    }

    /// Those a game was started with before and now can't be, by their names, as long as the player doesn't know. One that is
    /// there in another place, or installed, isn't missing.
    pub fn missing_extras(self, k: &Known) -> Vec<String> {
        let all: Vec<Extra> = read_json::<Vec<Extra>>(&self.extras_file()).into_iter().filter(|e| e.is_for(k) && !e.is_refused_by(k)).collect();
        if all.is_empty() {
            return Vec::new();
        }
        let mut all = seen(all, START);
        settle(&mut all, k);
        all.retain(|e| !e.is_refused_by(k));
        // (one that is back can be missed again)
        if all.iter().any(|e| e.there && e.without) {
            self.change_extras(k, |a| if all.iter().any(|e| e.there && e.path == a.path) { a.without = false });
        }
        let there = |e: &Extra| all.iter().any(|o| o.there && o.place.eq_ignore_ascii_case(&e.place)) || self.own_data().join(&e.place).is_file();
        let mut names: Vec<String> = all.iter().filter(|e| !e.there && !e.without && !there(e)).map(|e| e.title().to_string()).collect();
        names.dedup();
        names
    }

    /// The player knows that a game starts without those that aren't there.
    pub fn go_without_extras(self, k: &Known) {
        let its = read_json::<Vec<Extra>>(&self.extras_file()).into_iter().filter(|e| e.is_for(k)).collect();
        let not_there: Vec<PathBuf> = seen(its, START).into_iter().filter(|e| !e.there && !e.unsure).map(|e| e.path).collect();
        self.change_extras(k, |a| a.without |= not_there.contains(&a.path));
    }

    fn change_extras(self, k: &Known, how: impl Fn(&mut Extra)) {
        let _one = lock_games();
        let Ok(mut all) = util::json_to_change::<Vec<Extra>>(&self.extras_file()) else { return };
        all.iter_mut().filter(|e| e.is_for(k)).for_each(how);
        let _ = write_json(&self.extras_file(), &all);
    }

    /// These are gone for good.
    pub fn forget_extras(self, paths: &[PathBuf]) {
        let _one = lock_games();
        let Ok(mut all) = util::json_to_change::<Vec<Extra>>(&self.extras_file()) else { return };
        let before = all.len();
        // (written down by the way the player has to it, which may lead through a link; others' disks aren't asked)
        let real = |p: &Path| Some(p.parent()?.canonicalize().ok()?.join(p.file_name()?));
        all.retain(|e| !paths.iter().any(|p| p.file_name() == e.path.file_name() && (*p == e.path || real(&e.path).as_ref() == Some(p))));
        if all.len() != before {
            let _ = write_json(&self.extras_file(), &all);
        }
    }

    /// Keep these too. One that is known already is brought up to date.
    pub(super) fn keep_extras(self, found: &[Extra]) -> Result<(), String> {
        if found.is_empty() {
            return Ok(());
        }
        // (one that was moved: the same content is where it was no longer. Looked at first: a disk may take its time)
        let before = seen(read_json(&self.extras_file()), How::at_most(GLANCE));
        let gone: Vec<PathBuf> = before.into_iter().filter(|a| a.gone && found.iter().any(|e| e.place == a.place)).map(|a| a.path).collect();
        let _one = lock_games();
        let mut all: Vec<Extra> = util::json_to_change(&self.extras_file())?;
        let before = all.clone();
        for e in found {
            match all.iter_mut().find(|a| a.path == e.path) {
                Some(a) if a.place == e.place => *a = Extra { asked: a.asked.take(), unfit: a.unfit, exact: a.exact, ..e.clone() },
                Some(a) => *a = e.clone(),
                None => all.push(e.clone()),
            }
        }
        all.retain(|a| found.iter().any(|e| e.path == a.path) || !gone.contains(&a.path));
        if all != before { write_json(&self.extras_file(), &all) } else { Ok(()) }
    }

    /// Ask the games that weren't asked yet whether they take their updates, which are made for one edition of a game each.
    pub(super) fn ask_about_updates(self) {
        let games = self.games();
        let waits = |e: &Extra, k: &Known| e.is_update() && e.is_for(k) && e.asked.as_ref() != Some(&k.path);
        // (a runner that is asked about a disk that doesn't answer never ends)
        for e in self.all_extras().into_iter().filter(|e| e.there) {
            let Some(k) = games.values().find(|k| e.is_for(k)).filter(|k| waits(&e, k)) else { continue };
            let Some((takes, exact)) = self.runner().takes_update(self, k, &e) else { continue };
            let _one = lock_games();
            let Ok(mut all) = util::json_to_change::<Vec<Extra>>(&self.extras_file()) else { return };
            if let Some(a) = all.iter_mut().find(|a| a.path == e.path) {
                (a.asked, a.unfit, a.exact) = (Some(k.path.clone()), !takes, exact);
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
        let all = self.extras_of(k);
        // (what is there in another place isn't missing)
        let there = |e: &Extra| e.there || e.unsure || all.iter().any(|o| o.there && o.place.eq_ignore_ascii_case(&e.place));
        for e in &all {
            let to = if e.is_refused_by(k) { &mut unfit } else if there(e) { &mut used } else { &mut away };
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
        // (editions of the one that is used have its name)
        unfit.retain(|n| !used.contains(n));
        if !unfit.is_empty() {
            notes.push(t!("Made for another edition of the game, and not used: {names}", names = unfit.join(", ")));
        }
        notes
    }
}

/// How long disks are given to say whether files are there: for the library, and before a game starts (one that was asleep
/// takes a few seconds).
const GLANCE: Duration = Duration::from_secs(2);
const START: How = How { patience: Duration::from_secs(8), most: None, wakes: true, again: false };

/// These, with whether their files are there now.
fn seen(mut all: Vec<Extra>, how: How) -> Vec<Extra> {
    let ask: Vec<PathBuf> = all.iter().map(|e| e.path.clone()).filter(|p| !crate::folders::is_away(p)).collect();
    let at = reach::look(&ask, how);
    for e in &mut all {
        let at = at.get(&e.path);
        e.unsure = matches!(at, Some(Err(Not::Slow | Not::Asleep)));
        let at = at.and_then(|a| a.as_ref().ok());
        e.there = at.is_some_and(|a| a.here);
        e.gone = at.is_some_and(|a| !a.here && (a.beside || e.disk != 0 && a.disk == e.disk));
    }
    all
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_string()
}
