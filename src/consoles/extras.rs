//! Extra content and updates for a console's games, which are files of their own: they stay where the player has them, and are
//! given to their game each time it starts. Here is the list of those that are known, in `extras.json` of the console's folder.
use super::{detect, lock_games, read_json, write_json, Console, Known};
use crate::jobs::Ctx;
use crate::reach::{self, How, Not};
use crate::util;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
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
    /// How the ids of the games start that it is for, when that isn't `title_id`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub games: Vec<String>,
    #[serde(deserialize_with = "crate::util::mended")]
    pub name: String,
    /// That game's name, when it says that.
    #[serde(deserialize_with = "crate::util::mended")]
    pub game: String,
    /// Where a runner has it when it isn't the player's own file or folder: a path in the data folder.
    pub place: String,
    /// The disk it is on.
    pub disk: u64,
    /// Of one that is a file on a disc, whose image `path` is: which one, and where in the image it starts and how long it is, if
    /// it lies there in one piece. An image can have several.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub inside: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<(u64, u64)>,
    /// The games, by where they are, that were asked whether they take this update, and their answers. (Two can have one id.)
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub answers: BTreeMap<PathBuf, Takes>,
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
    /// These games would take it, but have one that was made for their very edition (`settle`).
    #[serde(skip)]
    pub gives_way: Vec<PathBuf>,
}

impl Extra {
    /// The same file, or the same one on a disc.
    pub fn is(&self, o: &Extra) -> bool {
        self.path == o.path && self.inside == o.inside
    }
    pub fn is_for(&self, k: &Known) -> bool {
        if self.games.is_empty() {
            return self.title_id.eq_ignore_ascii_case(&k.title_id);
        }
        self.games.iter().any(|g| starts_as(&k.title_id, g))
    }
    /// The id that its game goes by as long as that isn't here. (A Wii's content has an id of its own; of several games, the first.)
    pub fn game_id(&self) -> &str {
        self.games.first().unwrap_or(&self.title_id)
    }
    pub fn is_update(&self) -> bool {
        self.kind == "update"
    }
    pub fn title(&self) -> String {
        match self.name.trim() {
            "" if self.is_update() => t!("Update ({title})", title = self.game_title()),
            "" => self.title_id.clone(),
            name => name.into(),
        }
    }
    /// Its game's name, as far as it says one.
    pub fn game_title(&self) -> &str {
        [self.game.as_str(), self.game_id()].into_iter().find(|n| !n.trim().is_empty()).map_or("", |n| n.trim())
    }
    /// This copy of the game doesn't take it.
    pub fn is_refused_by(&self, k: &Known) -> bool {
        matches!(self.answers.get(&k.path), Some(Takes::No | Takes::NotNewer)) || self.gives_way.contains(&k.path)
    }
    /// The game that it is used with, or else one that it is for.
    fn game_in<'a>(&self, all: &'a [Known]) -> Option<&'a Known> {
        let its = || all.iter().filter(|k| self.is_for(k));
        its().find(|k| !self.is_refused_by(k)).or_else(|| its().next())
    }
    /// What to say once it is known.
    fn added(&self, all: &[Known]) -> String {
        let name = self.title();
        match self.game_in(all) {
            Some(k) if self.is_refused_by(k) && self.answers.get(&k.path) == Some(&Takes::NotNewer) => t!("{name} is no newer than {title}: the game starts without it", name, title = k.name),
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
    let quiet = |e: &Extra| !e.gives_way.is_empty() && e.game_in(&games).is_some_and(|k| e.is_refused_by(k))
        && now.iter().any(|o| o.answers.values().any(|a| *a == Takes::Exact) && o.title_id.eq_ignore_ascii_case(&e.title_id) && found.iter().any(|f| f.is(o)));
    let (mut said, mut odd): (Vec<String>, Vec<String>) = Default::default();
    let mut away = std::collections::HashSet::new();
    for e in found {
        let e = now.iter().find(|n| n.is(e)).unwrap_or(e);
        // (nor is a game that isn't here named for every edition)
        if quiet(e) || e.is_update() && !games.iter().any(|k| e.is_for(k)) && !away.insert(e.title_id.to_lowercase()) {
            continue;
        }
        let line = e.added(&games);
        if !said.contains(&line) {
            // (what isn't as expected is worth a line, however many there are)
            if e.game_in(&games).is_none_or(|k| e.is_refused_by(k)) {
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
    let its = |e: &Extra| e.answers.get(&k.path).filter(|_| e.is_update() && e.is_for(k)).copied();
    if all.iter().any(|e| its(e) == Some(Takes::Exact) && !e.gone) {
        all.iter_mut().filter(|e| its(e).is_some_and(|a| a != Takes::Exact)).for_each(|e| e.gives_way.push(k.path.clone()));
    }
}

/// Extra content or an update, as a runner describes it.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Content {
    pub kind: String,
    pub title_id: String,
    pub games: Vec<String>,
    #[serde(deserialize_with = "crate::util::mended")]
    pub name: String,
    #[serde(deserialize_with = "crate::util::mended")]
    pub game: String,
    pub path: PathBuf,
    /// As in `Extra`, and where it starts there.
    pub inside: String,
    pub offset: Option<u64>,
    pub file: String,
    pub size: u64,
    pub whole: bool,
    pub fits: String,
    /// Made for that very edition of the game, when the runner says so.
    pub exact: bool,
    pub why: String,
}

/// What is at a place, and whether it fits the game that is at another. (An older runner doesn't know the command.)
pub fn content(c: Console, place: &Path, game: Option<&Path>) -> Result<Vec<Content>, String> {
    content_in(c, place, game, false)
}

/// The same; `disc`: the place is a disc, and what is on it counts.
pub fn content_in(c: Console, place: &Path, game: Option<&Path>, disc: bool) -> Result<Vec<Content>, String> {
    let mut cmd = c.command();
    cmd.args(["content", "list"]).arg(place);
    if disc {
        cmd.arg("--discs");
    }
    if let Some(g) = game {
        cmd.arg("--game").arg(g);
    }
    c.ask(&mut cmd)
}

/// The runner that is here doesn't know of extra content.
fn too_old(c: Console) -> String {
    t!("what {console} games run on has to be updated first: add it again after that", console = c.name())
}

/// Whether a game takes an update.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum Takes {
    /// It was made for its very edition: others that fit give way to it.
    Exact,
    Yes,
    /// The game is as new.
    NotNewer,
    /// It was made for another edition.
    No,
}

pub fn fits(c: Console, k: &Known, e: &Extra) -> Option<Takes> {
    let all = content_in(c, &e.path, Some(&k.path), !e.inside.is_empty()).ok()?;
    let x = all.iter().find(|x| x.inside == e.inside)?;
    match x.fits.as_str() {
        "yes" if x.exact => Some(Takes::Exact),
        "yes" => Some(Takes::Yes),
        "no" if x.why == "not-newer" => Some(Takes::NotNewer),
        "no" => Some(Takes::No),
        _ => None,
    }
}

/// What a game is started with: each from where it is.
pub fn given(c: Console, k: &Known) -> Vec<OsString> {
    // (a disc is given once, for all that is on it)
    let mut paths: Vec<PathBuf> = Vec::new();
    for e in c.extras_to_start(k) {
        if !paths.contains(&e.path) {
            paths.push(e.path);
        }
    }
    paths.into_iter().flat_map(|p| ["--content".into(), p.into()]).collect()
}

// Consoles whose runners use them from anywhere, and have no place of their own for them: what comes with a game from
// another computer is in `dlc/<the game>/` of the data folder, as the player's own are elsewhere.
const DLC: &str = "dlc";

/// Those at a place.
pub fn anywhere(c: Console, place: &Path) -> Result<Vec<Extra>, String> {
    use std::os::unix::fs::MetadataExt;
    let plain = |s: &str| !s.is_empty() && !s.starts_with('.') && !s.contains('/');
    Ok(content(c, place, None)?.into_iter().map(|x| {
        let of = if x.games.is_empty() { x.title_id.clone() } else { x.games.join("-") };
        let known = x.whole && plain(&x.file) && plain(&of);
        // (two with the same name are two, unless they are the same)
        Extra { place: if known { format!("{DLC}/{of}/{}-{}/{}", x.kind, x.size, x.file) } else { String::new() },
                disk: x.path.metadata().map_or(0, |m| m.dev()), path: x.path, kind: x.kind, title_id: x.title_id, games: x.games, name: x.name, game: x.game, ..Default::default() }
    }).collect())
}

/// Whether a place in the data folder is one of theirs, and this game's.
pub fn is_dlc(place: &Path) -> bool {
    place.strip_prefix(DLC).is_ok_and(|r| r.components().count() >= 3)
}
pub fn is_dlc_of(place: &Path, id: &str) -> bool {
    let of = place.strip_prefix(DLC).ok().and_then(|r| r.iter().next()?.to_str());
    of.is_some_and(|all| all.split('-').any(|g| g.eq_ignore_ascii_case(id) || g.len() == 4 && starts_as(id, g)))
}

/// Put what came with a game there, and keep it for the game.
pub fn take_in(c: Console, from: &Path, files: &[PathBuf], data: &Path) -> Result<(), String> {
    files.iter().filter(|f| data.join(f).symlink_metadata().is_err()).try_for_each(|f| super::move_in(&from.join(f), &data.join(f)))?;
    let mut places: Vec<PathBuf> = files.iter().map(|f| f.iter().take(3).collect()).collect();
    places.dedup();
    for p in places {
        // (they stay there: the same again, with a newer runner, is all it takes)
        let found = anywhere(c, &data.join(p)).map_err(|_| too_old(c))?;
        c.keep_extras(&found.into_iter().filter(|e| !e.place.is_empty()).collect::<Vec<_>>())?;
    }
    Ok(())
}

/// What came with this game and no other, to go with it when the player wants that.
pub fn came_with(data: &Path, k: &Known) -> Vec<PathBuf> {
    let all = std::fs::read_dir(data.join(DLC)).into_iter().flatten().flatten().map(|e| e.path());
    all.filter(|p| !file_name(p).contains('-') && is_dlc_of(&Path::new(DLC).join(file_name(p)), &k.title_id)).collect()
}

/// (an id, or how it starts)
fn starts_as(id: &str, start: &str) -> bool {
    !start.is_empty() && id.get(..start.len()).is_some_and(|i| i.eq_ignore_ascii_case(start))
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
        let there = |e: &Extra| all.iter().any(|o| o.there && o.place.eq_ignore_ascii_case(&e.place)) || self.own_data().join(&e.place).exists();
        let mut names: Vec<String> = all.iter().filter(|e| !e.there && !e.without && !there(e)).map(|e| e.title()).collect();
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

    /// Things were moved or copied: those that are kept by where they were are kept by where they are now.
    pub fn moved(self, now: &dyn Fn(&Path) -> Option<PathBuf>) -> Result<(), String> {
        let _one = lock_games();
        let mut all: Vec<Extra> = util::json_to_change(&self.extras_file())?;
        let before = all.clone();
        for e in &mut all {
            if let Some(to) = now(&e.path) {
                e.path = to;
                e.disk = e.path.metadata().map_or(0, |m| std::os::unix::fs::MetadataExt::dev(&m));
            }
            e.answers = std::mem::take(&mut e.answers).into_iter().map(|(p, a)| (now(&p).unwrap_or(p), a)).collect();
        }
        if all != before { write_json(&self.extras_file(), &all) } else { Ok(()) }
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
            match all.iter_mut().find(|a| a.is(e)) {
                Some(a) if a.place == e.place => *a = Extra { answers: std::mem::take(&mut a.answers), ..e.clone() },
                Some(a) => *a = e.clone(),
                None => all.push(e.clone()),
            }
        }
        // (nor is what another disc had that was there before)
        all.retain(|a| match found.iter().any(|e| e.path == a.path) {
            true => a.inside.is_empty() || found.iter().any(|e| e.is(a)),
            false => !gone.contains(&a.path),
        });
        if all != before { write_json(&self.extras_file(), &all) } else { Ok(()) }
    }

    /// Ask the games that weren't asked yet whether they take their updates, which are made for one edition of a game each.
    pub(crate) fn ask_about_updates(self) {
        let games = self.games();
        let waits = |e: &Extra, k: &Known| e.is_update() && e.is_for(k) && !e.answers.contains_key(&k.path);
        // (a runner that is asked about a disk that doesn't answer never ends)
        // (a disc that a game is started from may take another than its first does)
        let copies: Vec<Known> = games.values().flat_map(crate::xbox360::by_disc).collect();
        let all = self.all_extras();
        for (e, k) in all.iter().filter(|e| e.there).flat_map(|e| copies.iter().filter(move |k| waits(e, k)).map(move |k| (e, k))) {
            let Some(takes) = self.runner().takes_update(self, k, e) else { continue };
            let _one = lock_games();
            let Ok(mut all) = util::json_to_change::<Vec<Extra>>(&self.extras_file()) else { return };
            if let Some(a) = all.iter_mut().find(|a| a.is(e)) {
                // (of a game that is there no longer)
                a.answers.retain(|p, _| copies.iter().any(|k| k.path == *p));
                a.answers.insert(k.path.clone(), takes);
                let _ = write_json(&self.extras_file(), &all);
            }
        }
    }

    /// Those at a place, kept. `alone`: there is no game with them.
    pub(super) fn take_extras(self, ctx: &Ctx, place: &Path, alone: bool, failed: &mut Vec<String>) -> Vec<Extra> {
        let all = self.runner().extras(self, place).unwrap_or_else(|_| {
            if alone && detect::has_extras(self, place) {
                failed.push(t!("{name}: {message}", name = file_name(place), message = too_old(self)));
            }
            Vec::new()
        });
        self.take_these(ctx, all, failed)
    }

    /// Those on a disc that only installs them, kept.
    pub(super) fn take_extras_on(self, ctx: &Ctx, disc: &Path, failed: &mut Vec<String>) -> Vec<Extra> {
        match crate::xbox360::extras_on(self, disc) {
            Ok(all) => self.take_these(ctx, all, failed),
            Err(e) => {
                failed.push(t!("{name}: {message}", name = file_name(disc), message = e));
                Vec::new()
            }
        }
    }

    fn take_these(self, ctx: &Ctx, all: Vec<Extra>, failed: &mut Vec<String>) -> Vec<Extra> {
        let (good, bad): (Vec<Extra>, Vec<Extra>) = all.into_iter().partition(|e| !e.place.is_empty());
        let mut bad: Vec<String> = bad.iter().map(|e| t!("{name}: {message}", name = file_name(&e.path), message = t!("its files are damaged or incomplete"))).collect();
        bad.dedup();
        failed.extend(bad);
        if let Err(e) = self.keep_extras(&good) {
            ctx.warning(e.clone());
            failed.push(e);
            return Vec::new();
        }
        self.are_no_games(&good);
        good
    }

    /// An earlier Pogue took some of them for games.
    fn are_no_games(self, extras: &[Extra]) {
        let _one = lock_games();
        let Ok(mut all) = self.games_to_change() else { return };
        let before = all.len();
        all.retain(|id, k| {
            let is = extras.iter().any(|e| k.path == e.path || k.path.parent() == Some(&e.path) && detect::content_of(&k.path).is_some());
            if is {
                crate::others::remove_launcher(&format!("{}:{id}", self.source().key()));
            }
            !is
        });
        if all.len() != before {
            let _ = write_json(&self.games_file(), &all);
        }
    }

    /// What the player should know about a game's.
    pub fn extra_notes(self, k: &Known) -> Vec<String> {
        let (mut used, mut away, mut unfit, mut older) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let all = self.extras_of(k);
        // (what is there in another place isn't missing)
        let there = |e: &Extra| e.there || e.unsure || all.iter().any(|o| o.there && o.place.eq_ignore_ascii_case(&e.place));
        for e in &all {
            let to = if e.is_refused_by(k) { if e.answers.get(&k.path) == Some(&Takes::NotNewer) { &mut older } else { &mut unfit } } else if there(e) { &mut used } else { &mut away };
            let name = e.title();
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
        [&mut unfit, &mut older].into_iter().for_each(|all| all.retain(|n| !used.contains(n)));
        if !unfit.is_empty() {
            notes.push(t!("Made for another edition of the game, and not used: {names}", names = unfit.join(", ")));
        }
        if !older.is_empty() {
            notes.push(t!("No newer than the game, and not used: {names}", names = older.join(", ")));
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

#[cfg(test)]
mod name_tests {
    use super::*;

    /// A name that a file on the disk has wrongly is read rightly, from a runner and from what was kept.
    #[test]
    fn names_are_read_as_they_were_meant() {
        let wrong = "Brick Kingdom\u{c2}\u{ae}";
        let json = serde_json::json!({"name": wrong, "game": wrong, "title_id": "1", "kind": "update"}).to_string();
        let e: Extra = serde_json::from_str(&json).unwrap();
        let c: Content = serde_json::from_str(&json).unwrap();
        let k: Known = serde_json::from_str(&json).unwrap();
        assert_eq!([&e.name, &e.game, &c.name, &c.game, &k.name], ["Brick Kingdom®"; 5]);
    }
}
