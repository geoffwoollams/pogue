//! What goes with a game that is removed, when the player ticks its files or its saves too: which folders and files are its
//! own, and which must stay whatever is ticked. It goes to the desktop's Trash (trash.rs), and is never deleted instead.
//!
//! Something is offered only when it is the game's and nobody else's: there is proof of it (`own`; what is only likely the
//! game's by the place it is in is named in the window), and
//! no other game of the library or of another launcher is in it or uses it, nor is it a folder that isn't a game's (`world`).
//! Whatever can't be read, or isn't known, makes less be offered. One function decides (`offer_in`), when the window opens and
//! again right before anything goes (`remove`); what isn't the same any more stops it before anything was changed. One takes
//! (`taking::take`), and looks at each thing once more by itself. No link is followed: one that is a game's folder goes
//! itself, and what it leads to stays.
mod launchers;
mod noted;
mod own;
mod taking;
mod world;

use crate::apps::App;
use crate::bundle;
use crate::consoles::{Console, Extra, Known};
use crate::jobs::{Ctx, UiEvent};
use crate::others::Source;
use crate::runtime::Runtime;
use crate::settings::State;
use crate::wingames::{self, GameKind, WinGame};
use crate::{controllers, paths, play, saves, uwp};
pub use noted::{add, all_in, before, note, unchanged};
pub use own::{is_list, kind, listed, Kind};
use own::{Own, Proof};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use world::{id, is_general, is_link, is_nowhere, is_there, place, trail, Id, What, World};

/// Why something stays.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    /// This game uses it too.
    Used(String),
    /// It isn't only the game's.
    General,
    /// Nothing says whose all of it is.
    Unknown,
    Gone,
    NoSaves,
    /// The saves are in the game's own files.
    InFiles,
    /// Not all of the library could be read.
    Unsure,
}

impl Why {
    pub fn text(&self, title: &str) -> String {
        match self {
            Why::Used(other) => t!("{title} uses this too, so it stays.", title = other),
            Why::General => t!("Its folder isn't only this game's, so it stays.").into(),
            Why::Unknown => t!("Pogue can't tell whether everything in its folder is this game's, so it stays.").into(),
            Why::Gone => t!("{title}'s files aren't there", title),
            Why::NoSaves => t!("No saves were found.").into(),
            Why::InFiles => t!("Its saves are among its files and go with them.").into(),
            Why::Unsure => t!("Pogue couldn't read all of its library, so this stays.").into(),
        }
    }
}

/// Which entries of the library are the one being removed.
#[derive(Debug, Clone, PartialEq)]
enum Entry {
    Other(String),
    /// A Store app, in the data folder of a version of its own or the one for all: with every version kept there.
    Store { home: Option<PathBuf>, name: String },
    /// One version of those that isn't in use.
    Slot { name: String, slot: String },
}

/// Whether a folder has more than one game's things in it, as far as its name and place say. (For what is shown, not for what is deleted.)
pub fn is_shared_folder(d: &Path) -> bool {
    !World::looks_free(d)
}

// ------------------------------------------------------------------------------------------------------- what a game has

/// What is known of a Windows or DOS game.
fn own_of(g: &WinGame) -> Own {
    let mut own = Own { old: matches!(g.kind(), GameKind::Dos | GameKind::Win3x), ..Own::new(&g.title, &g.exe) };
    // (only the disc it was given: one that lies beside it may be another game's)
    own.files.extend(Some(g).filter(|g| !g.cd_image.trim().is_empty()).map(wingames::cd_images).unwrap_or_default().iter().map(|p| trail(p).1));
    own.not.extend(id(&trail(&g.prefix).1));
    own
}

/// The folder that is surely the game's whose program this is, and no more than that: for one that is to be moved as a whole.
/// None: the program lies among other things, or it can't be told what belongs to it.
pub fn games_own_folder(title: &str, program: &Path) -> Option<PathBuf> {
    let game = WinGame { exe: program.to_path_buf(), title: title.into(), ..Default::default() };
    let folder = own_folder(&game);
    if folder.as_os_str().is_empty() || is_shared_folder(&folder) {
        return None;
    }
    match Own::new(title, program).proof(&folder) {
        Ok(_) => Some(folder),
        // (not called like its program: a game all the same, if it looks like one and has nothing of the player's)
        Err(Why::Unknown) => {
            let all = own::walk(&folder, &Default::default())?;
            let ext = |p: &Path| own::ext(p);
            let game_like = all.iter().any(|(p, dir)| !dir && ["dll", "pak", "dat", "ini", "cfg", "ico", "bin", "big", "wad"].contains(&ext(p).as_str()))
                || all.iter().any(|(p, dir)| *dir && p.parent() == Some(&folder) && own::is_part(&own::name_of(p)));
            (game_like && !all.iter().any(|(p, dir)| !dir && own::is_personal(p))).then_some(folder)
        }
        Err(_) => None,
    }
}

/// Whether there are files in a folder that somebody keeps for themselves, or it can't all be looked through.
pub fn holds_personal(folder: &Path) -> bool {
    own::walk(folder, &Default::default()).is_none_or(|all| all.iter().any(|(p, dir)| !dir && own::is_personal(p)))
}

/// Whether another launcher's game is in this place, or this place in one's.
pub fn of_another_launcher(at: &Path) -> bool {
    World::of_launchers().used(at).is_some()
}

/// The folder that can only be this Windows or DOS game's: nearer to its program than `install_dir` where that one holds more.
fn own_folder(g: &WinGame) -> PathBuf {
    // (written down by another way than its prefix: ~/Games may be a link)
    let real = |p: &Path| trail(p).1;
    let mut g = std::borrow::Cow::Borrowed(g);
    if !g.exe.starts_with(&g.prefix) && g.exe.is_absolute() && real(&g.exe).starts_with(real(&g.prefix).join("drive_c")) {
        let (exe, prefix) = (real(&g.exe), real(&g.prefix));
        g = std::borrow::Cow::Owned(WinGame { exe, prefix, ..g.into_owned() });
    }
    let g = &*g;
    let Some(last) = g.exe.parent().map(Path::to_path_buf) else { return PathBuf::new() };
    let general = |d: &Path| is_general(&trail(d).1);
    let own = Own::new(&g.title, &g.exe);
    if !g.exe.starts_with(g.prefix.join("drive_c")) {
        // (it starts in a folder around its program's: a game with its program in a folder of its own)
        let around = g.workdir.clone().map(|w| if last.starts_with(&w) { w } else { real(&w) }).filter(|w| last.starts_with(w) && *w != last && w.is_absolute());
        return around.filter(|w| own.is_called(&own::name_of(w)) && World::is_free(w)).or_else(|| own::named_around(&last, &own).filter(|d| World::is_free(d))).unwrap_or(last);
    }
    let mut d = g.install_dir();
    while d != last && (general(&d) || !own::is_the_games(&d, &last, &own)) {
        match last.strip_prefix(&d).ok().and_then(|r| r.components().next()) {
            Some(next) => d = d.join(next),
            None => return last,
        }
    }
    d
}

/// The folders in a game's own one that say they are for saves, near its top.
/// None: not all of it can be read.
fn saves_inside(d: &Path) -> Option<Vec<PathBuf>> {
    fn look(d: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Option<()> {
        for e in std::fs::read_dir(d).ok()? {
            let e = e.ok()?;
            if !e.file_type().ok()?.is_dir() {
                continue;
            }
            let name = saves::norm(&e.file_name().to_string_lossy());
            if ["save", "saves", "saved", "savegame", "savegames", "savedgame", "savedgames", "savedata", "savefiles", "gamesaves"].contains(&name.as_str()) {
                out.push(e.path());
            } else if depth < 3 {
                look(&e.path(), depth + 1, out)?;
            }
        }
        Some(())
    }
    let mut out = Vec::new();
    // (a program alone has none in it)
    if d.is_dir() {
        look(d, 0, &mut out)?;
    }
    out.sort();
    Some(out)
}

/// The files and folders of a console's game: none for one that is on the console's own hard disk.
fn console_files(c: Console, k: &Known) -> Result<Vec<PathBuf>, Why> {
    if bundle::is_inside(c, k) {
        return Ok(Vec::new());
    }
    if c == Console::Linux && k.kind != "appimage" && !k.path.is_dir() {
        return match bundle::linux_folder(c, k) {
            Some(_) => Ok(k.within.iter().cloned().collect()),
            None => Err(Why::General),
        };
    }
    const TRACKS: &[&str] = &["bin", "img", "iso", "raw", "wav", "mp3", "ogg", "flac", "ape", "wv", "ecm", "sub", "sbi", "mdf", "chd", "cue", "ccd", "mds", "gdi", "cdi", "nrg"];
    let mut out: Vec<PathBuf> = Vec::new();
    for disc in if k.discs.is_empty() { vec![k.path.clone()] } else { k.discs.clone() } {
        let one = Known { path: disc, discs: Vec::new(), ..k.clone() };
        if let Some(d) = one.folder() {
            out.push(d.to_path_buf());
            continue;
        }
        let home = trail(one.path.parent().unwrap_or(Path::new("/"))).1;
        // (a list of discs may have been made by anybody, of anything)
        let of_discs = own::ext(&one.path).starts_with("m3u");
        let own = Own::new(&k.name, &one.path);
        for (f, _) in bundle::game_files(&one) {
            // (a package's folder goes whole; nothing that a link leads to somewhere else)
            let data = f.ancestors().skip(1).find(|a| a.extension().is_some_and(|e| e == "data") && a.parent() == one.path.parent());
            if f != one.path && data.is_none() {
                let stem = f.file_stem().unwrap_or_default().to_string_lossy();
                if !TRACKS.contains(&own::ext(&f).as_str()) || of_discs && !own.is_a_disc_of(&stem) {
                    return Err(Why::General);
                }
            }
            let f = data.map(Path::to_path_buf).unwrap_or(f);
            if place(&f).is_some_and(|p| p.starts_with(&home)) {
                out.push(f);
            }
        }
    }
    let mut seen = BTreeSet::new();
    out.retain(|p| seen.insert(p.clone()));
    Ok(out)
}

/// Something that goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Target {
    /// Where it is itself (`place`).
    pub path: PathBuf,
    pub size: u64,
    /// Only a link: what it leads to stays.
    pub link: bool,
    /// What it was when it was decided on.
    is: Id,
    what: What,
}

impl Target {
    fn of(path: PathBuf) -> Target {
        let (link, is) = (is_link(&path), id(&path).unwrap_or_default());
        let size = match path.symlink_metadata() {
            Ok(m) if m.is_file() => m.blocks() * 512,
            Ok(m) if m.is_dir() => crate::sizes::folder_size(&path),
            _ => 0,
        };
        Target { path, size, link, is, what: What::Any }
    }
}

/// One box of the window: what goes if it is ticked, or why it can't be.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Choice {
    pub go: Vec<Target>,
    pub why: Option<Why>,
    /// There is nothing to ask: it goes or stays in any case, or another box is about it.
    pub hidden: bool,
    /// Files in these that nothing but their place says are the game's: the player is told.
    pub also: Vec<PathBuf>,
    /// Files in these that aren't the game's.
    pub stays: Vec<PathBuf>,
    /// The same, for what is moved.
    keep: Vec<PathBuf>,
}

impl Choice {
    fn no(why: Why) -> Choice {
        Choice { why: Some(why), ..Default::default() }
    }
    pub fn can(&self) -> bool {
        self.why.is_none() && !self.hidden
    }
    pub fn size(&self) -> u64 {
        self.go.iter().map(|t| t.size).sum()
    }
}

/// What the window offers for a game.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Offer {
    pub files: Choice,
    pub saves: Choice,
    /// A console's game: its updates and extra content that aren't installed but used from where the player has them.
    pub extras: Choice,
    /// The prefix Pogue made for this game alone: it goes when nothing in it is to stay.
    pub whole: Option<Target>,
    /// What else is in the prefix that goes: nobody knows whose it is.
    pub also: Vec<PathBuf>,
    /// The saves can go with that prefix, and nothing in it is known to be some.
    pub none_found: bool,
    /// There may be saves among the files that nothing says are some.
    pub maybe_inside: bool,
    /// What stays also when a folder around it goes: saves that aren't ticked are added to these.
    keep: Vec<PathBuf>,
}

/// What was ticked.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Ticked {
    pub files: bool,
    pub saves: bool,
    pub extras: bool,
    /// A console's game: what it installed on the console's hard disk.
    pub installed: bool,
}

impl Offer {
    /// How much goes with the first box: not the saves and extra content in the game's folder, which have boxes of their own.
    pub fn files_size(&self, t: Ticked) -> u64 {
        let saves = self.saves.go.iter().filter(|_| !(t.saves && self.saves.can()));
        let inside = saves.chain(&self.extras.go).filter(|s| self.files.go.iter().any(|f| s.path != f.path && s.path.starts_with(&f.path)));
        self.files.size().saturating_sub(inside.map(|s| s.size).sum())
    }

    /// Whether the whole prefix goes.
    pub fn takes_all(&self, t: Ticked) -> bool {
        let files = t.files && self.files.can() || self.files.hidden;
        let saves = t.saves && self.saves.can() || self.saves.why == Some(Why::InFiles) && t.files;
        self.whole.is_some() && files && saves
    }

    /// What stays ticked when this is what is found after `before`: only a box that is about the very same, so that nothing goes
    /// that wasn't there to be seen when it was ticked.
    pub fn still(&self, before: &Offer, t: Ticked) -> Ticked {
        let targets = |t: &[Target]| t.iter().map(|t| (t.path.clone(), t.link, t.is)).collect::<BTreeSet<_>>();
        let set = |l: &[PathBuf]| l.iter().cloned().collect::<BTreeSet<_>>();
        let of = |c: &Choice| (targets(&c.go), c.why.clone(), c.hidden, set(&c.also), set(&c.stays), set(&c.keep));
        let prefix = |o: &Offer| (targets(o.whole.as_slice()), set(&o.also));
        let whole = prefix(self) == prefix(before);
        Ticked {
            files: t.files && whole && of(&self.files) == of(&before.files),
            saves: t.saves && whole && of(&self.saves) == of(&before.saves),
            extras: t.extras && of(&self.extras) == of(&before.extras),
            ..t
        }
    }

    /// What goes, and what stays in it.
    fn todo(&self, t: Ticked) -> (Vec<Target>, Vec<PathBuf>) {
        let whole = self.whole.clone().filter(|_| self.takes_all(t));
        let mut go: Vec<Target> = whole.iter().cloned().collect();
        let mut keep = self.keep.clone();
        if let Some(p) = self.whole.as_ref().filter(|_| whole.is_none()) {
            keep.push(p.path.clone());
        }
        if t.files && self.files.can() {
            go.extend(self.files.go.iter().cloned());
        }
        match t.saves && self.saves.can() {
            true => go.extend(self.saves.go.iter().cloned()),
            false => keep.extend(self.saves.go.iter().map(|s| s.path.clone())),
        }
        match t.extras && self.extras.can() {
            true => go.extend(self.extras.go.iter().cloned()),
            false => keep.extend(self.extras.go.iter().map(|e| e.path.clone())),
        }
        // (not twice what is in another that goes, unless it is in something there that stays)
        let mut once: Vec<Target> = Vec::new();
        for x in go {
            let within = |o: &Target| x.path.starts_with(&o.path) && !keep.iter().any(|k| *k != o.path && k.starts_with(&o.path) && x.path.starts_with(k));
            if !once.iter().any(within) {
                once.push(x);
            }
        }
        (once, keep)
    }
}

/// The boxes for these files and folders: all or none of them. `proof`: whether a folder is the game's own.
fn choice(w: &World, own: &Own, all: impl IntoIterator<Item = PathBuf>, proof: &dyn Fn(&Path) -> Result<Proof, Why>) -> Choice {
    let mut out = Choice::default();
    for p in all {
        let Some(at) = place(&p) else { return Choice::no(Why::General) };
        if !is_there(&at) {
            continue;
        }
        let what = if own.is_a_games(&at) { What::Game } else { What::Any };
        if let Some(why) = w.keeps(&at, what) {
            return Choice::no(why);
        }
        if !is_link(&at) && at.is_dir() {
            match proof(&at) {
                Err(why) => return Choice::no(why),
                Ok(p) => {
                    out.also.extend(p.also);
                    out.stays.extend(p.stays);
                    out.keep.extend(p.keep);
                }
            }
        }
        out.go.push(Target { what, ..Target::of(at) });
    }
    if out.go.is_empty() { Choice::no(Why::Gone) } else { out }
}

/// The game's prefix, if Pogue made it for the game and nobody else uses it.
fn own_prefix(w: &World, prefix: &Path, made_here: bool) -> Option<PathBuf> {
    let at = place(prefix)?;
    let ok = made_here && !is_link(&at) && at.starts_with(trail(&paths::home()).1) && at.join("drive_c").is_dir() && !paths::is_shared_prefix(&at) && w.keeps(&at, What::Prefix).is_none();
    ok.then_some(at)
}

/// The same, if it can go whole: nothing in it is another program's, or the player's.
/// With what is in it that is neither the game's nor Windows'.
fn whole_prefix(at: PathBuf, own: &Own, company: &str, mine: &[PathBuf]) -> Option<(Target, Vec<PathBuf>)> {
    own::is_all_its_own(&at, own, company, mine).map(|also| (Target { what: What::Prefix, ..Target::of(at) }, also))
}

fn entry(app: &App, slot: Option<&str>) -> Entry {
    match slot {
        Some(s) => Entry::Slot { name: app.name.clone(), slot: s.into() },
        None if app.is_uwp() => Entry::Store { home: app.home.clone(), name: app.name.clone() },
        None => Entry::Other(app.id()),
    }
}

/// What can go with a game. `slot`: only this version of a Store app. This reads folders, and may take a moment.
pub fn offer(app: &App, slot: Option<&str>) -> Offer {
    // (what is on a share that doesn't answer may be another's, which nobody can tell now)
    if !crate::reach::all_answer() {
        let none = |hidden| Choice { hidden, why: Some(Why::Unsure).filter(|_| !hidden), ..Default::default() };
        let alone = app.other.as_ref().is_some_and(|g| !g.extras.is_empty());
        return Offer { files: none(alone), saves: none(alone), extras: none(!alone), ..Default::default() };
    }
    wingames::as_written(|| offer_in(&World::now(&entry(app, slot)), app, slot))
}

fn offer_in(w: &World, app: &App, slot: Option<&str>) -> Offer {
    let Some(g) = &app.other else { return store(w, app, slot) };
    if g.source == Source::Windows {
        return wingames::load(g.native_id()).map(|g| windows(w, &g)).unwrap_or_default();
    }
    if let (Some(c), Some(e)) = (Console::of(g.source), g.extras.first()) {
        let none = || Choice { hidden: true, ..Default::default() };
        let saves = if c.saves_of_title(e.game_id()).is_empty() { none() } else { Choice::default() };
        return Offer { files: none(), saves, extras: extra_files(w, &g.title, &g.extras, &[]).0, ..Default::default() };
    }
    match bundle::console_game(app) {
        Some((c, k)) => console(w, c, g.native_id(), &k),
        // (Android's games are nowhere that Pogue could move them from)
        None => Offer { files: Choice { hidden: true, ..Default::default() }, ..Default::default() },
    }
}

/// The box for a game's updates and extra content that are used from where they are: not for those another game here has too. All
/// that doesn't go with this box stays, also in a folder that goes. And whether it can't be told of some whether it is there.
/// `game`: the files of the game itself.
fn extra_files(w: &World, title: &str, all: &[Extra], game: &[PathBuf]) -> (Choice, bool) {
    let gone = [std::io::ErrorKind::NotFound, std::io::ErrorKind::NotADirectory];
    let is_here = move |p: &Path| p.symlink_metadata().map_or_else(|e| gone.contains(&e.kind()).then_some(false), |_| Some(true));
    let mut here = BTreeMap::new();
    crate::reach::each(&all.iter().map(|e| e.path.clone()).collect::<Vec<_>>(), crate::reach::How::patient(), move |_, p| is_here(p), |p, a| { here.insert(p, a); });
    let (mut out, mut refused, mut why) = (Choice::default(), Vec::new(), None);
    let mut seen = BTreeSet::new();
    // (several can be on one disc)
    for e in all.iter().filter(|e| seen.insert(&e.path)) {
        out.keep.extend(stays(&e.path));
        match here.get(&e.path) {
            Some(Ok(Some(true))) => {}
            Some(Ok(Some(false))) => continue,
            // (a share of its own, which nobody has asked for: nothing of it is among the game's files)
            Some(Err(crate::reach::Not::Asleep)) => {
                why = why.or(Some(Why::Unsure));
                continue;
            }
            _ => return (Choice::no(Why::Unsure), true),
        }
        let own = Own { title: title.into(), files: game.iter().map(|p| trail(p).1).collect(), ..Default::default() };
        let one = choice(w, &own, [e.path.clone()], &|d| own.proof_of_extra(d));
        if one.why == Some(Why::Unsure) {
            return (Choice::no(Why::Unsure), true);
        }
        if one.why.is_some() {
            refused.extend(place(&e.path).map(Target::of));
            why = one.why;
            continue;
        }
        out.go.extend(one.go);
        out.also.extend(one.also);
        out.stays.extend(one.stays);
        out.keep.extend(one.keep);
    }
    if out.go.is_empty() {
        // (the window says why)
        (out.go, out.why) = (refused, why);
    } else {
        out.keep.retain(|k| !out.go.iter().any(|t| t.path == *k));
    }
    (out, false)
}

/// A place that stays, by the name it has here and by where that leads.
fn stays(p: &Path) -> impl Iterator<Item = PathBuf> {
    place(p).into_iter().chain([trail(p).1]).collect::<BTreeSet<_>>().into_iter()
}

fn windows(w: &World, g: &WinGame) -> Offer {
    let mut o = windows_own(w, g);
    // (the prefix of player 2's copy, which has nothing else in it that anybody made: it is all saves and links)
    let copy = controllers::prefix_of(&g.id, 2);
    if g.os.is_none() && crate::uwp::safe_name(&g.id) && copy.is_dir() && !is_link(&copy) && matches!(o.saves.why, None | Some(Why::NoSaves)) {
        if let Some(at) = place(&copy).filter(|at| w.keeps(at, What::Prefix).is_none()) {
            o.saves.why = None;
            o.saves.go.push(Target { what: What::Prefix, ..Target::of(at) });
        }
    }
    o
}

fn windows_own(w: &World, g: &WinGame) -> Offer {
    if let Some(os) = &g.os {
        // the disk, and the folder Pogue has for this Windows
        let own = crate::guestsetup::systems_dir().join(&g.id);
        let inside = place(&os.disk).zip(place(&own)).is_some_and(|(d, o)| d.starts_with(o));
        let own = Some(own).filter(|_| crate::uwp::safe_name(&g.id));
        let disk = Some(os.disk.clone()).filter(|_| !inside);
        // (a folder that is its drive C is the player's, with all that they have put there, unless Pogue made it)
        let theirs = Own { title: g.title.clone(), old: true, ..Default::default() };
        let systems = own.as_deref().and_then(place);
        let proof = |d: &Path| if systems.as_deref() == Some(d) { Ok(Proof::default()) } else { theirs.proof(d) };
        return Offer { files: choice(w, &theirs, disk.into_iter().chain(own), &proof), saves: Choice::no(Why::InFiles), ..Default::default() };
    }
    if is_nowhere(&g.prefix) {
        // (it may be in the game's folder, and couldn't be kept out of what goes)
        return Offer { files: Choice::no(Why::General), saves: Choice::no(Why::General), ..Default::default() };
    }
    let own = own_of(g);
    let alone = own_prefix(w, &g.prefix, g.created_prefix);
    let mut folder = own_folder(g);
    let mut files = choice(w, &own, [folder.clone()], &|d| own.proof(d));
    // (the folder Pogue made for it, or that was put into those for games, however its program lies in it)
    let exe = trail(&g.exe).1;
    let made = noted::Noted::around(&exe).map(|n| n.folder);
    let up = || exe.ancestors().skip(1).find(|a| world::is_put_as_a_game(a) || !own::is_part(&own::name_of(a)));
    let put = || up().filter(|a| !files.can() && world::is_put_as_a_game(a)).map(Path::to_path_buf);
    if let Some(d) = made.or_else(put).filter(|d| trail(&folder).1 != *d) {
        let c = choice(w, &own, [d.clone()], &|d| own.proof(d));
        if c.can() {
            (folder, files) = (d, c);
        }
    }
    let mut o = Offer { files, ..Default::default() };
    o.keep.extend(o.files.keep.iter().cloned());
    // (its folder's name says something about its saves only if the folder is its own)
    let named_by = if o.files.can() { folder.clone() } else { PathBuf::new() };
    let found = |g: &WinGame, folder: &Path| -> Vec<(PathBuf, bool)> {
        saves::named(g, folder).into_iter().filter(|(p, _)| !own::says_nothing(&saves::norm(&own::name_of(p)))).filter_map(|(p, sure)| Some((place(&p)?, sure))).collect()
    };
    let by_name = found(g, &named_by);
    let mut why = None;
    let mut its = Vec::new();
    for (p, sure) in by_name.into_iter().filter(|(p, _)| !(trail(&g.exe).1.starts_with(p) || o.files.go.iter().any(|f| f.path.starts_with(p)))) {
        match own.saves(&p, sure) {
            Ok(()) => its.push(p),
            Err(y) => {
                why = Some(y);
                o.keep.push(p);
            }
        }
    }
    let in_prefix = trail(&g.exe).1.starts_with(trail(&g.prefix).1);
    if let Some(at) = alone {
        let mut mine: Vec<PathBuf> = o.files.go.iter().filter(|t| !t.link).map(|t| t.path.clone()).chain(its.iter().cloned()).collect();
        mine.push(trail(&g.exe).1);
        let company = crate::peicon::version_strings(&g.exe, &["CompanyName"]).first().cloned().unwrap_or_default();
        (o.whole, o.also) = whole_prefix(at, &own, &company, &mine).map_or_else(Default::default, |(t, also)| (Some(t), also));
    }
    if o.whole.is_some() && in_prefix && (o.files.why == Some(Why::Gone) || o.files.why == Some(Why::General) && is_general(&trail(&folder).1)) {
        // no folder of its own in a prefix of its own: they go together, or not at all
        o.files = Choice::default();
    }
    // a prefix in the game's folder is no part of it (one that Pogue didn't make stays whatever is ticked)
    if !g.prefix.as_os_str().is_empty() && o.whole.is_none() {
        o.keep.extend(stays(&g.prefix));
    }
    if matches!(g.kind(), GameKind::Dos | GameKind::Win3x) {
        o.saves = Choice::no(Why::InFiles);
        return o;
    }
    o.maybe_inside = true;
    let home = [trail(&g.prefix).1, trail(&folder).1];
    let inside: Option<Vec<Vec<PathBuf>>> = o.files.go.iter().filter(|t| !t.link).map(|t| saves_inside(&t.path)).collect();
    if inside.is_none() {
        (o.files.why, why) = (Some(Why::Unsure), Some(Why::Unsure));
    }
    let inside = inside.into_iter().flatten().flatten();
    let exe = trail(&g.exe).0;
    let mut others: Vec<(String, PathBuf)> = Vec::new();
    for x in wingames::load_all().iter().filter(|x| x.id != g.id && x.os.is_none()) {
        others.extend(found(x, &own_folder(x)).into_iter().map(|(p, _)| (x.title.clone(), p)));
    }
    for (title, prefix) in &w.prefixes {
        if let Some(user) = saves::user_dir(prefix) {
            others.extend(saves::named_in(&user, &[saves::norm(title)]).iter().filter_map(|p| Some((title.clone(), place(p)?))));
        }
    }
    for p in its.iter().cloned().chain(inside) {
        // (a folder with the game itself in it isn't one of saves)
        if exe.iter().any(|e| e.starts_with(&p)) || o.files.go.iter().any(|f| f.path.starts_with(&p)) || o.saves.go.iter().any(|f| p.starts_with(&f.path))
            || o.keep.iter().any(|k| p.starts_with(k) && !its.contains(&p)) {
            continue;
        }
        // (the player's own Documents, which Wine gives a prefix, has more than saves)
        if !home.iter().any(|h| p.starts_with(h)) {
            why = Some(Why::General);
            o.keep.push(p);
            continue;
        }
        let both = others.iter().find(|(_, o)| o.starts_with(&p) || p.starts_with(o)).map(|(t, _)| Why::Used(t.clone()));
        match both.or_else(|| w.keeps(&p, What::Any)) {
            Some(y) => {
                why = Some(y);
                o.keep.push(p);
            }
            None => o.saves.go.push(Target::of(p)),
        }
    }
    // (another game's saves in it: it can't go whole)
    if o.whole.as_ref().is_some_and(|p| o.keep.iter().any(|k| k.starts_with(&p.path))) {
        (o.whole, o.also) = Default::default();
        o.keep.extend(stays(&g.prefix));
        if o.files.go.is_empty() && o.files.why.is_none() {
            o.files.why = Some(Why::General);
        }
    }
    if o.saves.go.is_empty() && (o.whole.is_none() || !o.files.can()) {
        o.saves.why = Some(why.unwrap_or(Why::NoSaves));
    }
    o.none_found = o.saves.go.is_empty() && o.saves.can();
    say_whats_in(&mut o);
    o
}

/// The window says what the folders of saves have in them, and of the files only how much goes.
fn say_whats_in(o: &mut Offer) {
    for t in o.files.go.iter_mut().filter(|t| !t.link) {
        t.size = t.size.saturating_sub(size_in(&t.path, o.keep.iter()));
    }
    let mut also = Vec::new();
    for t in o.saves.go.iter().filter(|t| !t.link) {
        let all = if t.path.is_dir() { own::walk(&t.path, &BTreeSet::new()).unwrap_or_default() } else { vec![(t.path.clone(), false)] };
        let stays = |p: &Path| o.keep.iter().any(|k| k.starts_with(&t.path) && p.starts_with(k));
        also.extend(all.into_iter().filter(|(p, is_dir)| !is_dir && !stays(p)).map(|x| x.0));
    }
    o.saves.also = also;
}

fn console(w: &World, c: Console, id: &str, k: &Known) -> Offer {
    let mut o = Offer::default();
    // (updates and extra content kept in its folder are no part of the game's files: they have a box of their own)
    let kept_inside: Vec<_> = c.known_extras().iter().filter(|e| k.path.parent().is_some_and(|d| e.path.starts_with(d) && e.path != d)).filter_map(|e| world::id(&trail(&e.path).1)).collect();
    o.files = if bundle::is_inside(c, k) {
        // (what the game installed is all there is of it, and has a box of its own)
        Choice { hidden: true, ..Default::default() }
    } else {
        let mut own = Own::new(&k.name, &k.path).and_named(&k.title_id);
        if c != Console::Linux && !(k.path.is_dir() && k.path.file_stem().is_some_and(|n| *n == *k.name)) {
            // (its name is from its disc or its files; one with no name there has its folder's)
            own = own.and_named(&k.name);
        }
        own.not.extend(kept_inside.iter().copied());
        match console_files(c, k) {
            Ok(all) => {
                // (what came with it in a folder of its own goes too)
                let made = noted::Noted::around(&trail(&k.path).1).filter(|n| n.one && all.iter().all(|f| trail(f).1.starts_with(&n.folder))).map(|n| n.folder);
                made.map(|d| choice(w, &own, [d], &|d| own.proof(d))).filter(Choice::can).unwrap_or_else(|| choice(w, &own, all, &|d| own.proof(d)))
            }
            Err(why) => Choice::no(why),
        }
    };
    // (what came with it from another computer is in the console's own folder, and has the box for what is installed)
    let own_data = c.own_data();
    // (another game with its id may have updates of its own)
    let others: Vec<Known> = c.games().into_iter().filter(|(i, _)| i != id).map(|(_, x)| x).collect();
    let is_anothers = |e: &Extra| e.is_refused_by(k) && others.iter().any(|x| e.is_for(x) && !e.is_refused_by(x));
    let its: Vec<Extra> = c.known_extras().into_iter().filter(|e| e.is_for(k) && !is_anothers(e) && !e.path.starts_with(&own_data)).collect();
    let game: Vec<PathBuf> = std::iter::once(&k.path).chain(&k.discs).cloned().collect();
    let unsure;
    (o.extras, unsure) = extra_files(w, &k.name, &its, &game);
    if unsure && !o.files.hidden {
        // (some of it may be among them)
        o.files = Choice::no(Why::Unsure);
    }
    o.keep.extend(o.files.keep.iter().chain(&o.extras.keep).cloned());
    if c == Console::Linux && o.files.can() {
        // (some keep their saves beside themselves)
        o.maybe_inside = true;
        for t in o.files.go.clone().iter().filter(|t| !t.link && t.path.is_dir()) {
            let within = |p: &PathBuf| p.starts_with(&t.path) && *p != t.path && is_there(p) && !trail(&k.path).0.iter().any(|e| e.starts_with(p));
            let inside = saves_inside(&t.path);
            if inside.is_none() {
                (o.files.why, o.saves.why) = (Some(Why::Unsure), Some(Why::Unsure));
            }
            let mut all: Vec<PathBuf> = crate::standard::LINUX.beside(k, &t.path).iter().chain(inside.iter().flatten()).filter_map(|p| place(p)).filter(within).collect();
            all.sort();
            all.dedup_by(|b, a| b.starts_with(&*a));
            o.saves.go.extend(all.into_iter().map(Target::of));
        }
    }
    say_whats_in(&mut o);
    // (those in the console's own folders are taken by Console::remove, which leaves them when another copy has the same)
    let same = c.games_read().unwrap_or_default().into_iter().find(|(i, x)| i != id && x.title_id == k.title_id);
    match same.filter(|_| c.runner().names_folders(k)) {
        Some((_, x)) => o.saves = Choice { why: Some(Why::Used(x.name)), ..o.saves },
        None if !c.runner().names_folders(k) && o.saves.go.is_empty() => o.saves.why = Some(Why::NoSaves),
        None => {}
    }
    o
}

fn store(w: &World, app: &App, slot: Option<&str>) -> Offer {
    let d = uwp::Data::of(app.home.as_deref());
    let mut from: Vec<PathBuf> = versions(&d, &app.name).into_iter().filter(|(s, _)| slot.is_none_or(|x| x == s)).map(|(_, p)| p).collect();
    if slot.is_none() {
        from.extend(d.read_source(&app.name).map(|s| s.pkg_dir).filter(|p| !p.as_os_str().is_empty()));
    }
    // what wine-pogue unpacked goes in any case
    let own = [paths::uwp_data(), paths::versions_home()].map(|p| trail(&p).1);
    from.retain(|p| !uwp::made_here(p) && !own.iter().any(|o| trail(p).1.starts_with(o)));
    from.sort();
    from.dedup();
    let made = (slot.is_none() && app.home.is_none()).then(|| {
        // the game's own prefix: one Pogue made for an installer, or gave the app
        State::load().created_prefixes.get(&app.name).cloned().or_else(|| app.prefix.starts_with(paths::app_prefixes()).then(|| app.prefix.clone()))
    }).flatten();
    let alone = made.and_then(|p| own_prefix(w, &p, true));
    let its = store_own(app);
    let package = |p: &PathBuf| ["AppxManifest.xml", "appxmanifest.xml"].iter().any(|m| p.join(m).is_file());
    let files = match from.is_empty() {
        true => Choice { hidden: true, ..Default::default() },
        false if from.iter().any(|p| p.is_dir() && !package(p)) || is_nowhere(&app.prefix) => Choice::no(Why::General),
        false => choice(w, &its, from, &|d| {
            let its = Own { listed: own::package_files(d), ..store_own(app) };
            its.proof(d)
        }),
    };
    let mut o = Offer { files, ..Default::default() };
    o.keep.extend(o.files.keep.iter().cloned());
    if let Some(home) = app.home.as_ref().filter(|_| slot.is_none()) {
        // (goes in any case)
        o.also = versions_prefix(app, home).unwrap_or_default();
    }
    if slot.is_none() && app.home.is_none() {
        let mut mine: Vec<PathBuf> = o.files.go.iter().filter(|t| !t.link).map(|t| t.path.clone()).collect();
        mine.extend([&app.data_dir, &app.app_dir].into_iter().filter(|p| !p.as_os_str().is_empty()).cloned());
        (o.whole, o.also) = alone.and_then(|p| whole_prefix(p, &its, "", &mine)).map_or_else(Default::default, |(t, also)| (Some(t), also));
        if o.whole.as_ref().is_some_and(|p| o.keep.iter().any(|k| k.starts_with(&p.path))) {
            (o.whole, o.also) = Default::default();
        }
        if o.whole.is_none() && !app.prefix.as_os_str().is_empty() {
            o.keep.extend(stays(&app.prefix));
        }
    }
    say_whats_in(&mut o);
    o
}

/// How much of a folder these have, those in it.
fn size_in<'a>(d: &Path, these: impl Iterator<Item = &'a PathBuf>) -> u64 {
    let all: BTreeSet<&PathBuf> = these.filter(|k| k.starts_with(d) && *k != d).collect();
    let outer = all.iter().filter(|k| !all.iter().any(|o| o != *k && k.starts_with(o)));
    outer.map(|k| Target::of(k.to_path_buf()).size).sum()
}

/// The prefix of a version that is kept beside the first, if it can go whole: with what is in it that nobody knows.
fn versions_prefix(app: &App, home: &Path) -> Option<Vec<PathBuf>> {
    let mine = [app.app_dir.clone(), app.data_dir.clone(), home.join("prefix/drive_c").join(uwp::APPS_DIR)];
    own::is_all_its_own(&home.join("prefix"), &store_own(app), "", &mine)
}

fn store_own(app: &App) -> Own {
    let short = app.name.rsplit('.').next().unwrap_or_default();
    Own { package: true, ..Default::default() }.and_named(&app.name).and_named(short).and_named(app.title())
}

/// The versions of a Store app that are kept beside the one in use, and where each is from.
fn versions(d: &uwp::Data, name: &str) -> Vec<(String, PathBuf)> {
    let all = std::fs::read_dir(d.versions().join(name)).into_iter().flatten().flatten();
    all.filter_map(|e| {
        let source = std::fs::read_to_string(e.path().join("source")).ok()?;
        Some((e.file_name().to_string_lossy().to_string(), PathBuf::from(source.lines().next()?.trim())))
    }).filter(|(_, s)| !s.as_os_str().is_empty()).collect()
}

// ------------------------------------------------------------------------------------------------------------- removing

/// The folders a Store app's package files were unpacked into in the folder of games, for a version or for all of it.
fn unpacked_for(d: &uwp::Data, name: &str, slot: Option<&str>) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = versions(d, name).into_iter().filter(|(s, _)| slot.is_none_or(|x| x == s)).map(|(_, p)| p).collect();
    if slot.is_none() {
        all.extend(d.read_source(name).map(|s| s.pkg_dir));
    }
    all.retain(|p| uwp::made_here(p));
    all
}

/// What goes with a game in any case, or with the box for what it installed, and is in folders Pogue has for the games.
fn in_any_case(app: &App, slot: Option<&str>, ticked: Ticked) -> Vec<PathBuf> {
    if let Some((c, k)) = bundle::console_game(app).filter(|_| ticked.installed) {
        return c.all_data().iter().flat_map(|d| c.runner().installed(d, &k)).collect();
    }
    if !app.is_uwp() {
        return Vec::new();
    }
    if let Some(home) = &app.home {
        return std::iter::once(home.clone()).chain(unpacked_for(&uwp::Data::home(home), &app.name, None)).collect();
    }
    let d = uwp::Data::main();
    let vers = d.versions().join(&app.name);
    // (also what was unpacked for it in the folder of games)
    let mut unpacked = unpacked_for(&d, &app.name, slot);
    unpacked.extend(match slot {
        Some(s) => vec![vers.join(s)],
        None => vec![d.packages().join(&app.name), vers, d.app_prefix(&app.name).join("drive_c").join(uwp::APPS_DIR).join(&app.name)],
    });
    unpacked
}

/// Remove a game from the library, and move what was ticked of what `shown` had to the Trash. Nothing is changed if that isn't
/// to go any more; once the game is out of the library, what couldn't be moved is said, and stays where it is.
#[allow(clippy::too_many_arguments)]
pub fn run(ctx: &Ctx, rt: &Runtime, app: &App, slot: Option<&str>, title: &str, ticked: Ticked, shown: &Offer, from_steam: bool) -> Result<String, String> {
    wingames::as_written(|| remove(ctx, rt, app, slot, title, ticked, shown, from_steam))
}

#[allow(clippy::too_many_arguments)]
fn remove(ctx: &Ctx, rt: &Runtime, app: &App, slot: Option<&str>, title: &str, ticked: Ticked, shown: &Offer, from_steam: bool) -> Result<String, String> {
    let console = app.other.as_ref().and_then(|g| Console::of(g.source));
    // (nobody starts it until it is gone)
    let key = slot.map_or_else(|| app.play_key(), |s| format!("{}@{s}", app.name));
    let turn = play::turn(&key, 20);
    // (nor once more for another player)
    let copies: Vec<String> = if app.other.is_some() { (2..=crate::instances::MOST).map(|n| controllers::key_of(&key, n)).collect() } else { Vec::new() };
    let _turns: Vec<_> = copies.iter().map(|k| play::turn(k, 20)).collect();
    let runs = || play::alive_pid(&key).is_some() || copies.iter().any(|k| play::alive_pid(k).is_some());
    if turn.is_none() || runs() {
        return Err(t!("{title} is running: close it first", title));
    }
    let takes = ticked != Ticked::default();
    let refuse = |why: &Why| Err(t!("Nothing was removed. {why}", why = why.text(title)));
    // (no lock can be made here: it could be started while its files go)
    if (takes || app.home.is_some()) && !matches!(turn, Some(Some(_))) {
        return refuse(&Why::Unsure);
    }
    let but = entry(app, slot);
    let (mut go, mut keep) = (Vec::new(), Vec::new());
    let mut world = None;
    if takes || app.is_uwp() {
        if !crate::reach::all_answer() {
            return refuse(&Why::Unsure);
        }
        let w = World::now(&but);
        for p in in_any_case(app, slot, ticked) {
            if let Some(other) = w.used(&trail(&p).1) {
                return refuse(&Why::Used(other));
            }
        }
        if w.unsure && (takes || app.home.is_some()) {
            return refuse(&Why::Unsure);
        }
        world = Some(w);
    }
    if let Some(w) = world.as_ref().filter(|_| ticked.files || ticked.saves || ticked.extras) {
        let now = offer_in(w, app, slot);
        if let Some(why) = [(ticked.files, &now.files), (ticked.saves, &now.saves), (ticked.extras, &now.extras)].into_iter().filter(|(on, _)| *on).find_map(|(_, c)| c.why.as_ref()) {
            // (the box can't have been ticked, unless that is new)
            return refuse(why);
        }
        (go, keep) = now.todo(ticked);
        let same = |t: &[Target]| t.iter().map(|t| (t.path.clone(), t.link, t.is)).collect::<BTreeSet<_>>();
        // (and nothing goes that the window didn't name)
        let named = |o: &Offer| [&o.also, &o.files.also, &o.files.stays, &o.saves.also, &o.extras.also, &o.extras.stays].map(|l| l.iter().cloned().collect::<BTreeSet<_>>());
        if same(&go) != same(&shown.todo(ticked).0) || named(&now) != named(shown) {
            return Err(t!("Nothing was removed: the game's folders have changed since you were asked. Try it again.").into());
        }
    }
    if runs() {
        return Err(t!("{title} is running: close it first", title));
    }
    if from_steam {
        if let Err(e) = crate::steam::remove(app) {
            ctx.warning(t!("{title} is still in Steam: {e}", title, e));
        }
    }

    // out of the library
    let id = app.id();
    let mut program = None;
    let mut left = Vec::new();
    let mut emptied: BTreeSet<PathBuf> = go.iter().filter(|t| t.link || !t.path.is_dir()).filter_map(|t| t.path.parent().map(Path::to_path_buf)).collect();
    // (extra content can be a folder, in some that are only about that: TDATA/54530010/$c)
    for t in shown.extras.go.iter().filter(|t| ticked.extras && !t.link && t.path.is_dir()) {
        let about = |d: &&Path| d.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('$') || n.eq_ignore_ascii_case("TDATA") || n.len() == 8 && n.chars().all(|c| c.is_ascii_hexdigit()));
        let up: Vec<&Path> = t.path.ancestors().skip(1).collect();
        let n = up.iter().take_while(|d| about(d)).count().max(1);
        emptied.extend(up.into_iter().take(n).map(Path::to_path_buf));
    }
    // (what is in the folders Pogue has for the games' own things: a console's saves, a Store app's)
    let trash = |p: &Path| -> Result<(), String> {
        let bad = |e: String| cant(p, &e);
        let w = world.as_ref().ok_or_else(|| bad(Why::Unsure.text(title)))?;
        taking::take_own(p, w).map_err(bad)
    };
    if let Some(c) = console {
        ctx.step(t!("Removing {title}", title));
        let native = app.other.as_ref().map(|g| g.native_id().to_string()).unwrap_or_default();
        if let Some((g, e)) = app.other.as_ref().and_then(|g| Some((g, g.extras.first()?))) {
            crate::extras::put_out(c, &native, &g.extras);
            left.extend(c.saves_of_title(e.game_id()).iter().filter(|_| ticked.saves).filter_map(|f| trash(f).err()));
        } else {
            let r = c.remove(&native, ticked.saves, ticked.installed, &trash);
            left = r.map_err(|e| t!("Couldn't remove {title}: {e}", title, e))?;
        }
        ctx.ui(UiEvent::Removed { id: id.clone(), name: app.name.clone() });
    } else if app.is_uwp() {
        store_out(ctx, rt, app, slot, title, ticked.saves, &trash, &mut left)?;
    } else {
        ctx.step(t!("Removing {title}", title));
        let g = app.other.as_ref().and_then(|g| wingames::load(g.native_id())).ok_or_else(|| t!("{title} isn't set up any more", title))?;
        crate::others::remove_launcher(&id);
        let images = wingames::cd_images(&g);
        g.remove();
        program = Some(g.exe.clone());
        // its disc's unpacked copy, unless another game uses that disc too
        images.iter().for_each(|i| crate::iso::forget_disc(i));
        if ticked.saves || shown.takes_all(ticked) {
            for k in std::iter::once(&id).chain(&copies) {
                let _ = std::fs::remove_file(paths::play_dir().join(format!("{k}.json")));
            }
        }
        controllers::Choice::forget(&id);
        ctx.ui(UiEvent::Removed { id: id.clone(), name: app.name.clone() });
    }

    // (a folder its uninstaller had emptied)
    if let Some(d) = program.as_deref().and_then(crate::installdir::games_folder_of) {
        crate::installdir::drop_if_bare(&d);
    }

    // (a folder that is looked through doesn't bring back what stays there)
    let stays: Vec<(&str, PathBuf)> = match () {
        _ if console.is_some() || slot.is_some() => Vec::new(),
        _ if app.is_uwp() => app.source.iter().map(|s| (crate::folders::STORE, s.clone())).collect(),
        _ => program.into_iter().map(|p| (crate::folders::WIN, p)).collect(),
    };

    // (nothing goes, and a share that doesn't answer isn't waited for)
    if go.is_empty() && !crate::reach::all_answer() {
        stays.iter().for_each(|(key, at)| crate::folders::Kept::removed(key, at, title));
        ctx.ui(UiEvent::RefreshApps { select: slot.map(|_| app.name.clone()) });
        return if left.is_empty() { Ok(t!("{title} is removed", title)) } else { Err(t!("{title} is removed, but not all of its files: {why}", title, why = left.join("; "))) };
    }

    // and what was ticked, by the library as it is without it
    let w = world.map_or_else(|| World::now(&but), |w| w.again(&but));
    for t in &go {
        ctx.step(t!("Moving {folder} to the Trash", folder = t.path.display()));
        if t.what == What::Prefix {
            rt.kill_prefix(&t.path);
        }
        if let Err(e) = taking::take(t, &keep, &w) {
            left.push(cant(&t.path, &e));
        }
    }
    if let Some(c) = console.filter(|_| ticked.extras) {
        c.forget_extras(&shown.extras.go.iter().map(|t| t.path.clone()).filter(|p| !is_there(p)).collect::<Vec<_>>());
        crate::incoming::tidy(c, emptied.iter());
    }
    // (an empty folder a file was in goes too, unless it is more than the game's)
    for d in emptied.into_iter().rev() {
        if w.keeps(&d, What::Any).is_none() && !is_link(&d) {
            let _ = std::fs::remove_dir(&d);
        }
    }
    for (key, at) in stays {
        crate::folders::Kept::removed(key, &at, title);
    }
    let gone: Vec<PathBuf> = go.iter().filter(|t| t.what == What::Prefix && !is_there(&t.path)).map(|t| t.path.clone()).collect();
    crate::runners::prefix::sweep(&gone, &|of| w.unsure || w.used(of).is_some(), &|p| taking::take_own(p, &w));
    ctx.ui(UiEvent::RefreshApps { select: slot.map(|_| app.name.clone()) });
    if !left.is_empty() {
        return Err(t!("{title} is removed, but not all of its files: {why}", title, why = left.join("; ")));
    }
    Ok(match slot {
        Some(slot) => t!("version {slot} is removed", slot),
        None => t!("{title} is removed", title),
    })
}

/// How the things of a game that came from a desk are taken: what came with it is deleted, as there it is the desk that has the
/// games; saves, and anything else, go to the Trash. `data`: the console's own folder, with the list of what came into that. An
/// error: it can't be told what others use.
pub fn clearing(app: &App, data: Option<PathBuf>) -> Result<impl Fn(&Path) -> Result<(), String>, String> {
    let w = wingames::as_written(|| World::now(&entry(app, None)));
    if w.unsure {
        return Err(Why::Unsure.text(""));
    }
    Ok(move |p: &Path| {
        let Some(at) = place(p).filter(|p| is_there(p)) else { return Ok(()) };
        data.as_ref().map_or(Ok(()), |d| taking::delete_noted(&at, &trail(d).1, false, &w)).and_then(|()| taking::take_own(&at, &w)).map_err(|e| cant(&at, &e))
    })
}

/// Delete what came with a game that is out of the library again from the folder that was made for it (`list`: the folder its
/// files were unpacked into, that one or in it; None: nobody noted which). What else is there stays. An error: all of it stays, as
/// Pogue has no list of it.
pub fn delete_made(rt: &Runtime, d: &Path, list: Option<&Path>) -> Result<(), String> {
    let Some(at) = place(d).filter(|p| is_there(p)) else { return Ok(()) };
    let w = wingames::as_written(|| World::now(&Entry::Other(String::new())));
    let list = list.map(|l| trail(l).1).filter(|l| noted::Noted::of(l).is_some());
    let prefix = list.as_ref() == Some(&at) && at.join("drive_c").is_dir();
    let what = if prefix { What::Prefix } else if list.is_some() { What::Game } else { What::Any };
    let stays = |y: Why| format!("{}: {}", at.display(), y.text(&own::name_of(&at)));
    if let Some(y) = w.keeps(&at, what) {
        return Err(stays(y));
    }
    let list = list.ok_or_else(|| stays(Why::Unknown))?;
    if prefix {
        rt.kill_prefix(&at);
    }
    let r = taking::delete_noted(&at, &list, prefix, &w);
    r.map_err(|e| format!("{}: {e}", at.display()))
}

fn cant(p: &Path, e: &str) -> String {
    t!("{folder} couldn't be moved to the Trash and stays: {e}", folder = p.display(), e)
}

/// What wine-pogue has of a Store app.
#[allow(clippy::too_many_arguments)]
fn store_out(ctx: &Ctx, rt: &Runtime, app: &App, slot: Option<&str>, title: &str, saves: bool, trash_always: &dyn Fn(&Path) -> Result<(), String>, left: &mut Vec<String>) -> Result<(), String> {
    let forget = |k: &str, left: &mut Vec<String>| {
        let _ = std::fs::remove_file(paths::play_dir().join(format!("{k}.json")));
        left.extend(crate::history::History::of(k, 1).give(trash_always).err());
    };
    let trash = Some(trash_always).filter(|_| saves);
    if let Some(slot) = slot {
        ctx.line(uwp::remove_slot(ctx, &uwp::Data::main(), &app.name, slot, trash, left)?);
        if saves {
            forget(&format!("{}@{slot}", app.name), left);
        }
        return Ok(());
    }
    if let Some(home) = &app.home {
        // a version kept ready beside the first: its data folder is its own, nothing else shares it
        ctx.step(t!("Removing its prefix"));
        rt.kill_prefix(&app.prefix);
        let rm = |p: PathBuf| match std::fs::remove_dir_all(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(t!("couldn't delete {folder}: {e}", folder = p.display(), e)),
            _ => Ok(()),
        };
        // (its entry first; and what the player may have put in its prefix is no part of it)
        let prefix = home.join("prefix");
        let whole = versions_prefix(app, home).is_some();
        // (read before the records of it go)
        let unpacked = unpacked_for(&uwp::Data::home(home), &app.name, None);
        rm(home.join("apps"))?;
        unpacked.iter().for_each(|p| uwp::remove_unpacked(ctx, p));
        if whole {
            left.extend(trash_always(&prefix).err());
        } else if is_there(&prefix) {
            left.extend(rm(prefix.join("drive_c").join(uwp::APPS_DIR).join(&app.name)).err());
            left.push(format!("{}: {}", prefix.display(), Why::General.text(title)));
        }
        left.extend(rm(home.join("packages")).err());
        for link in ["frameworks", "logs"] {
            let _ = std::fs::remove_file(home.join(link));
        }
        for v in std::fs::read_dir(home.join("versions").join(&app.name)).into_iter().flatten().flatten().map(|e| e.path()) {
            left.extend(rm(v.join(&app.name)).err());
            if let Some(trash) = trash {
                left.extend(trash(&v.join("data")).err());
                let _ = std::fs::remove_file(v.join("source"));
                let _ = std::fs::remove_dir(&v);
            }
        }
        if saves {
            forget(&app.play_key(), left);
            for d in [home.join("versions").join(&app.name), home.join("versions"), home.clone()] {
                let _ = std::fs::remove_dir(d);
            }
        }
    } else {
        ctx.step(t!("Removing {title}", title));
        ctx.line(uwp::remove(ctx, rt, &uwp::Data::main(), &app.name, trash, false, left)?);
        if saves {
            let slots = app.versions.iter().map(|v| format!("{}@{}", app.name, v.slot));
            for k in [app.play_key(), app.name.clone()].into_iter().chain(slots).collect::<BTreeSet<_>>() {
                forget(&k, left);
            }
        }
    }
    ctx.ui(UiEvent::Removed { id: app.id(), name: app.name.clone() });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_extra_versions_unpacked_package_goes_with_it() {
        let home = std::env::temp_dir().join(format!("pogue-extra-version-{}", std::process::id()));
        let (pkg, own) = (home.join("games/Boats 2.0"), home.join("games/Own"));
        let d = uwp::Data::home(&home.join("version"));
        std::fs::create_dir_all(d.sources()).unwrap();
        std::fs::write(d.source_file("Maker.Boats"), format!("{}\n", pkg.display())).unwrap();
        uwp::note_unpacked(&pkg, true);
        assert_eq!(unpacked_for(&d, "Maker.Boats", None), [pkg.clone()]);
        // (a folder Pogue didn't unpack is the player's)
        std::fs::write(d.source_file("Maker.Boats"), format!("{}\n", own.display())).unwrap();
        assert!(unpacked_for(&d, "Maker.Boats", None).is_empty());
        uwp::note_unpacked(&pkg, false);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_box_about_something_else_is_not_ticked_any_more() {
        let of = |all: &[&str]| Choice { go: all.iter().map(|p| Target { path: p.into(), ..Default::default() }).collect(), ..Default::default() };
        let all = Ticked { files: true, saves: true, extras: true, installed: true };
        let before = Offer { files: Choice::no(Why::Gone), saves: of(&["/p/Kites"]), extras: of(&["/d/1.wad"]), ..Default::default() };
        // nothing new, and a file that grew
        let mut same = before.clone();
        same.saves.go[0].size = 9;
        assert_eq!(same.still(&before, all), all);
        // the disk is back: what else it has wasn't there to be ticked
        let back = Offer { files: of(&["/d/Kites"]), extras: of(&["/d/1.wad", "/d/2.wad"]), ..before.clone() };
        assert_eq!(back.still(&before, all), Ticked { files: false, extras: false, ..all });
        let more = Offer { saves: of(&["/p/Kites", "/d/Kites/saves"]), ..before.clone() };
        assert_eq!(more.still(&before, all), Ticked { saves: false, ..all });
        // another file by the same name, and one that is only a link now
        let mut other = before.clone();
        other.extras.go[0].link = true;
        assert!(!other.still(&before, all).extras);
        // the whole prefix would go now
        let whole = Offer { whole: Some(Target { path: "/p".into(), ..Default::default() }), ..before.clone() };
        assert_eq!(whole.still(&before, all), Ticked { files: false, saves: false, ..all });
        // and nothing is ever ticked by itself
        assert_eq!(back.still(&before, Ticked::default()), Ticked::default());
    }
}
