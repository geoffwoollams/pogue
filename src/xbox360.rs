//! Xbox 360 games (disc images, game folders and packages), run by xenia-pogue. What is the same for every console is in
//! consoles.rs.
//!
//! `downloads_xenia.txt` in xenia-pogue's repository lists the program and `patches`: the game patches xenia's community
//! keeps (a higher frame rate, no motion blur ...), from their own repository. `pogue-patches` are Pogue's own, from pogue-data: in a
//! folder of their own, since the other is replaced as a whole.
use crate::consoles::{detect, extras, last_line, title_key, Console, Extra, Known, Options, Part, Patch, Runner, RUNTIME};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub struct XeniaPogue;

/// The names of the patches in a folder's files for this edition of this game.
fn patch_names(folder: &Path, title_id: &str, hash: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let of_title = |f: &std::fs::DirEntry| f.file_name().to_string_lossy().to_ascii_uppercase().starts_with(&title_id.to_ascii_uppercase());
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten().filter(of_title) {
        let text = std::fs::read_to_string(file.path()).unwrap_or_default();
        // what is before the first patch says which editions it is for: one checksum or a list of them
        let (head, patches) = text.split_once("[[patch]]").unwrap_or((&text, ""));
        let hashes: String = head.lines().filter(|l| !l.trim_start().starts_with('#')).map(|l| l.split('#').next().unwrap_or_default()).collect();
        if !hash.is_empty() && hashes.to_ascii_uppercase().contains(&format!("\"{}\"", hash.to_ascii_uppercase())) {
            names.extend(patches.lines().filter_map(|l| l.trim().strip_prefix("name")?.trim_start().strip_prefix('=')?.trim().strip_prefix('"')?.split_once('"').map(|n| n.0.to_string())));
        }
    }
    names
}

/// Where what no player owns is, and in a game's folder there its extra content and its updates.
const EVERYBODYS: &str = "content/0000000000000000";
const SAVE: &str = "00000001";
const EXTRA: &str = "00000002";
const UPDATE: &str = "000B0000";

impl Runner for XeniaPogue {
    fn program(&self) -> &'static str {
        "xenia-pogue"
    }
    fn data_var(&self) -> &'static str {
        "XENIA_POGUE_DATA"
    }
    fn list_url(&self) -> &'static str {
        "https://raw.githubusercontent.com/geoffwoollams/xenia-pogue/main/downloads_xenia.txt"
    }
    fn list_var(&self) -> &'static str {
        "POGUE_TEST_XBOX360_LIST"
    }
    fn parts(&self) -> &'static [Part] {
        // (of the patches' whole repository, only its folder of patches)
        const PARTS: [Part; 3] = [
            Part { name: RUNTIME, size: 7_000_000, into: "runtime", only: None, optional: false, given: None },
            Part { name: "patches", size: 340_000, into: "data/patches", only: Some(("*/patches/*.patch.toml", 2)), optional: true, given: None },
            Part { name: "pogue-patches", size: 2_000, into: "data/pogue-patches", only: Some(("xbox360/*.patch.toml", 1)), optional: true, given: None },
        ];
        &PARTS
    }

    /// Its last message, which is one of a few or somebody else's.
    fn why(&self, said: &str) -> String {
        let console = Console::Xbox360.name();
        let line = last_line(self.program(), said);
        if let Some(n) = line.strip_prefix("disc ").and_then(|l| l.strip_suffix(" of the game is missing")) {
            return t!("it asks for disc {n}, which isn't in the library: add it to this game by dropping it on Pogue", n);
        }
        match line {
            "the game crashed" => t!("the game crashed").into(),
            "the game could not be started" => t!("the game couldn't be started: its files may be damaged or incomplete").into(),
            "the game's files are missing" => t!("its files aren't where they were").into(),
            "no Xbox 360 game was found there" => t!("no {console} game was found in it", console),
            "the graphics card or the sound could not be used" => t!("the graphics card can't run it: {console} games need Vulkan", console),
            other => other.to_string(),
        }
    }

    fn extras(&self, c: Console, place: &Path) -> Result<Vec<Extra>, String> {
        Ok(described(extras::content(c, place, None)?))
    }
    fn takes_update(&self, c: Console, k: &Known, e: &Extra) -> Option<extras::Takes> {
        extras::fits(c, k, e)
    }

    /// Its extra content and updates, from where they are.
    fn start_with(&self, c: Console, k: &Known, _: &Options) -> Result<Vec<OsString>, String> {
        Ok(extras::given(c, k))
    }

    /// The discs of one game, dropped one by one, are one game. Two games with one title id are two.
    fn keep(&self, all: &mut BTreeMap<String, Known>, mut k: Known) -> String {
        let Some((id, fit)) = its_place(all, &k, &|p| p.is_file()) else {
            let id = free_id(all, &k);
            all.insert(id.clone(), k);
            return id;
        };
        if fit == Fit::Disc {
            k = with_discs(&all[&id], &k, true, &|p| p.is_file());
        }
        all.insert(id.clone(), k);
        id
    }

    fn settings(&self, o: &Options) -> Vec<String> {
        let mut s = Vec::new();
        if o.resolution > 0 && self.resolutions().iter().any(|r| r.0 == o.resolution) {
            s.extend(["x", "y"].map(|a| format!("draw_resolution_scale_{a}={}", o.resolution)));
        }
        for (on, setting) in [(o.sharp, "anisotropic_override=5"), (o.frame_rate, "fps_overlay=true"),
                              (!o.vibration, "vibration=false"), (o.full_games, "license_mask=1")] {
            if on {
                s.push(setting.to_string());
            }
        }
        s
    }
    fn resolutions(&self) -> &'static [(u8, &'static str)] {
        &[(0, n!("Automatic")), (1, n!("Console's own, 720p (fastest)")), (2, "2x (1440p)"), (3, "3x (2160p)")]
    }

    fn mark_own(&self, c: Console, k: &Known, patches: &mut [Patch]) {
        let named = |folder: &str| patch_names(&c.data().join(folder), &k.title_id, &k.hash);
        // (of two with one name, xenia-pogue lists the community's)
        let (own, theirs) = (named("pogue-patches"), named("patches"));
        for p in patches {
            p.own = own.contains(&p.name) && !theirs.contains(&p.name);
        }
    }

    fn patches_of(&self, k: &Known) -> Option<Vec<OsString>> {
        (!k.hash.is_empty()).then(|| vec![k.title_id.clone().into(), k.hash.clone().into()])
    }

    fn is_heavy(&self) -> bool {
        true
    }
    fn linked(&self) -> &'static [&'static str] {
        &["patches", "pogue-patches"]
    }
    fn copied(&self) -> &'static [&'static str] {
        &["cache_host"]
    }
    fn passing(&self) -> &'static [&'static str] {
        &["cache"]
    }

    /// Its updates and extra content: a game only reads them.
    fn fill(&self, main: &Path, own: &Path, k: &Known) -> std::io::Result<()> {
        self.installed(main, k).iter().try_for_each(|f| crate::instances::renew(f, &own.join(f.strip_prefix(main).unwrap_or(f)), |_| true))
    }

    /// The saves only: what was downloaded for the game is beside them.
    fn kept(&self, _: Console, data: &Path, k: &Known) -> Vec<String> {
        let games = entries(&data.join("content")).into_iter().flat_map(|player| folders_of(&player, k));
        crate::consoles::within(data, games.map(|g| g.join(SAVE)).filter(|d| d.is_dir()).collect())
    }

    /// Its updates and extra content. They are everybody's, in the folder of no player.
    fn goes_along(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        fn look(dir: &Path, data: &Path, all: &mut Vec<PathBuf>) {
            for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                match f.file_type() {
                    Ok(t) if t.is_dir() => look(&f.path(), data, all),
                    Ok(t) if t.is_file() => all.extend(f.path().strip_prefix(data).map(Path::to_path_buf)),
                    _ => {}
                }
            }
        }
        let mut all = Vec::new();
        for f in std::fs::read_dir(data.join(EVERYBODYS)).into_iter().flatten().flatten().filter(|f| f.file_name().eq_ignore_ascii_case(&k.title_id)) {
            look(&f.path(), data, &mut all);
        }
        all.retain(|f| self.takes_in(f));
        all
    }
    fn is_place_of(&self, place: &Path, id: &str) -> bool {
        place.strip_prefix(EVERYBODYS).is_ok_and(|r| r.iter().next().is_some_and(|t| t.eq_ignore_ascii_case(id)))
    }
    fn takes_in(&self, place: &Path) -> bool {
        let Ok(rest) = place.strip_prefix(EVERYBODYS) else { return false };
        let parts: Vec<_> = rest.iter().filter_map(|p| p.to_str()).collect();
        let (title, kind) = match parts.as_slice() {
            [title, "Headers", kind, _] | [title, kind, _, ..] => (title, kind),
            _ => return false,
        };
        title.len() == 8 && title.chars().all(|c| c.is_ascii_hexdigit()) && [EXTRA, UPDATE].iter().any(|k| k.eq_ignore_ascii_case(kind))
    }

    /// Its updates and extra content, as gone with the game only when the player wants that.
    fn installed(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        folders_of(&data.join(EVERYBODYS), k).into_iter()
            .flat_map(|g| ["", "Headers"].into_iter().flat_map(move |h| { let g = g.clone(); [EXTRA, UPDATE].map(|t| g.join(h).join(t)) }))
            .filter(|f| f.is_dir()).collect()
    }

    /// A folder for each player, with one for each game in it. What no player owns is there too, without its updates and
    /// extra content: they aren't progress.
    fn saves(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        let nobodys = data.join(EVERYBODYS);
        entries(&data.join("content")).into_iter().flat_map(|player| {
            let games = folders_of(&player, k);
            if player != nobodys {
                return games;
            }
            // (what is said about each package is in a folder of its own)
            let all = games.iter().flat_map(|g| entries(g).into_iter().filter(|f| !is(f, "Headers")).chain(entries(&g.join("Headers"))));
            all.filter(|f| !is(f, EXTRA) && !is(f, UPDATE)).collect()
        }).collect()
    }
}

fn described(all: Vec<extras::Content>) -> Vec<Extra> {
    all.into_iter().map(|x| {
        let kind = if x.kind == "update" { UPDATE } else { EXTRA };
        let known = x.whole && !x.file.is_empty();
        Extra { place: if known { format!("{EVERYBODYS}/{}/{kind}/{}", x.title_id, x.file) } else { String::new() },
                disk: x.path.metadata().map_or(0, |m| m.dev()), part: x.offset.map(|at| (at, x.size)), inside: x.inside,
                path: x.path, kind: x.kind, title_id: x.title_id, name: x.name, game: x.game, ..Default::default() }
    }).collect()
}

// ------------------------------------------------------------------------------------------- discs that only install content

/// Whether a disc is only there to install extra content for a game: it starts the same program, but isn't a copy of the
/// game's disc, and of the two only it has some.
fn installs_for(k: &Known, game: &Known) -> bool {
    let one = |k: &Known| k.disc_count < 2 && !k.hash.is_empty() && !k.media_id.is_empty();
    one(k) && one(game) && title_key(k) == title_key(game) && k.hash == game.hash && !k.media_id.eq_ignore_ascii_case(&game.media_id)
        && k.disc_extras > Some(0) && game.disc_extras == Some(0)
}

/// Take the discs that only install extra content out of what was found. Alone such a disc can't be told from a game, and
/// is one in the library until its game comes, which takes its place (`Fit::Installer`): it is among them then, too.
pub fn installers(c: Console, some: &mut Vec<Known>) -> Vec<PathBuf> {
    know_media(c, some);
    let (all, known, found) = (c.games(), c.known_extras(), some.clone());
    let mut discs = Vec::new();
    some.retain(|k| {
        // (one that is known as such stays that, also while its game isn't here)
        let is = k.disc_extras > Some(0) && (known.iter().any(|e| is_on(e, k)) || found.iter().chain(all.values()).any(|g| installs_for(k, g)));
        if is {
            discs.push(k.path.clone());
        }
        !is
    });
    for o in all.values().filter(|o| some.iter().any(|k| installs_for(o, k))) {
        if !discs.contains(&o.path) {
            discs.push(o.path.clone());
        }
    }
    discs
}

/// Whether some extra content is on this disc: in its image, or in its folder if it is unpacked.
fn is_on(e: &Extra, disc: &Known) -> bool {
    let of_folder = || disc.path.parent().filter(|_| disc.path.extension().is_some_and(|x| x.eq_ignore_ascii_case("xex")))
        .and_then(|d| e.path.strip_prefix(d).ok()?.iter().next()).is_some_and(|f| f.eq_ignore_ascii_case("content"));
    e.path == disc.path || of_folder()
}

/// Ask about the games of the library from before this was known of them, where one that was found may belong to them.
fn know_media(c: Console, some: &[Known]) {
    let may = |o: &Known| o.disc_extras.is_none() && some.iter().any(|k| k.disc_extras.is_some() && k.path != o.path && k.hash == o.hash && title_key(k) == title_key(o));
    let todo: Vec<(String, Known)> = c.games().into_iter().filter(|(_, o)| may(o)).collect();
    // (a runner that is asked about a disk that doesn't answer never ends)
    let there = crate::reach::look(&todo.iter().map(|(_, o)| o.path.clone()).collect::<Vec<_>>(), crate::reach::How::patient());
    for (id, o) in todo.into_iter().filter(|(_, o)| there.get(&o.path).is_some_and(|a| a.as_ref().is_ok_and(|a| a.here))) {
        let Some(now) = c.info(&o.path).ok().and_then(|all| all.into_iter().find(|k| k.path == o.path && k.hash == o.hash)) else { continue };
        let _ = c.change(&id, |k| if k.path == o.path { (k.media_id, k.disc_extras) = (now.media_id, now.disc_extras) });
    }
}

/// The extra content on a disc.
pub fn extras_on(c: Console, disc: &Path) -> Result<Vec<Extra>, String> {
    Ok(described(extras::content_in(c, disc, None, true)?))
}

// ------------------------------------------------------------------------------------------------- which files are one game

/// What a game that was found is to one in the library.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fit {
    Same,
    /// It has a disc, or discs, of that game.
    Disc,
    /// The one in the library only installs extra content for it.
    Installer,
}

fn files(k: &Known) -> Vec<PathBuf> {
    if k.discs.is_empty() { vec![k.path.clone()] } else { k.discs.clone() }
}

/// Its discs with their numbers, as far as its runner said those.
fn numbered(k: &Known) -> Option<BTreeMap<u32, PathBuf>> {
    let files = files(k);
    (files.len() == k.disc_numbers.len()).then(|| k.disc_numbers.iter().copied().zip(files).collect())
}

/// A title id isn't one game's alone: some have one with another game, or with another edition. Discs of a set say so.
fn fit(old: &Known, k: &Known, here: &dyn Fn(&Path) -> bool) -> Option<Fit> {
    if files(old).contains(&k.path) {
        // (one of several that comes again takes the place of none of the others)
        return Some(if files(k).len().max(files(old).len()) > 1 { Fit::Disc } else { Fit::Same });
    }
    if installs_for(old, k) {
        return Some(Fit::Installer);
    }
    let Some(new) = numbered(k) else {
        // (an older runner, which doesn't say)
        return Some(if old.hash != k.hash && here(&old.path) { Fit::Disc } else { Fit::Same });
    };
    let Some(there) = numbered(old) else {
        return if k.disc_count > 1 { Some(Fit::Disc) } else { (old.hash == k.hash).then_some(Fit::Same) };
    };
    if k.disc_count < 2 {
        return (old.disc_count < 2 && old.hash == k.hash).then_some(Fit::Same);
    }
    let first = |all: &BTreeMap<u32, PathBuf>| all.keys().next().copied();
    let another = first(&new) == first(&there) && old.hash != k.hash;
    (old.disc_count == k.disc_count && !another).then_some(Fit::Disc)
}

/// The game in the library that it is, or is a disc of.
fn its_place(all: &BTreeMap<String, Known>, k: &Known, here: &dyn Fn(&Path) -> bool) -> Option<(String, Fit)> {
    let key = title_key(k);
    let fits: Vec<(&String, &Known, Fit)> = all.iter().filter(|(_, o)| title_key(o) == key).filter_map(|(id, o)| Some((id, o, fit(o, k, here)?))).collect();
    let best = fits.iter().find(|(_, o, _)| files(o).contains(&k.path)).or(fits.iter().find(|f| f.2 == Fit::Same)).or(fits.first())?;
    Some((best.0.clone(), best.2))
}

fn free_id(all: &BTreeMap<String, Known>, k: &Known) -> String {
    let first = title_key(k);
    std::iter::once(first.clone()).chain((2..).map(|n| format!("{first}-{n}"))).find(|id| !all.contains_key(id)).unwrap_or(first)
}

/// A game with the discs of both, in their order. `new`: of a disc that both have, the second's is taken.
fn with_discs(old: &Known, k: &Known, new: bool, here: &dyn Fn(&Path) -> bool) -> Known {
    let (Some(mut discs), Some(more)) = (numbered(old), numbered(k)) else {
        let mut discs = files(old);
        discs.extend(files(k).into_iter().filter(|d| !files(old).contains(d)));
        return Known { discs, disc_numbers: Vec::new(), ..old.clone() };
    };
    for (n, p) in more {
        if new || !discs.get(&n).is_some_and(|d| here(d)) {
            discs.insert(n, p);
        }
    }
    let path = discs.values().find(|p| here(p)).or(discs.values().next()).unwrap_or(&k.path).clone();
    let hash = if path == k.path { &k.hash } else { &old.hash }.clone();
    let (disc_numbers, discs) = discs.into_iter().unzip();
    Known { path, hash, discs, disc_numbers, icon: old.icon.clone().or(k.icon.clone()), ..old.clone() }
}

/// A game that was found in a library folder, among those there are: `join` of the other consoles'.
pub fn join(all: &mut BTreeMap<String, Known>, k: Known, here: &dyn Fn(&str, &Path) -> bool) -> (String, bool) {
    let there = |p: &Path| p.exists() && detect::content_of(p).is_none();
    let Some((id, fit)) = its_place(all, &k, &there) else {
        let id = free_id(all, &k);
        all.insert(id.clone(), k);
        return (id, true);
    };
    let old = all[&id].clone();
    // (the folders know of a game's first file whether it is only away)
    let here = |p: &Path| if p == old.path { here(&id, p) && detect::content_of(p).is_none() } else { there(p) };
    let now = match fit {
        Fit::Disc => with_discs(&old, &k, false, &here),
        Fit::Same if files(&old).iter().any(|p| here(p)) => return (id, false),
        Fit::Same | Fit::Installer => Known { icon: k.icon.clone().or(old.icon.clone()), ..k },
    };
    all.insert(id.clone(), now);
    (id, false)
}

/// What a game is called by among those that were taken out of the library: another with its title id isn't it.
pub fn out_as(k: &Known) -> String {
    let base = title_key(k);
    if k.disc_count < 2 && !k.disc_numbers.is_empty() && !k.hash.is_empty() { format!("{base}.{}", k.hash) } else { base }
}

/// Ask about the discs of games from before their numbers were known: those with several files, which may be several games,
/// and those with one of these title ids. Whether any game was more than one.
pub fn sort_out(c: Console, ids: &[String]) -> bool {
    let unknown = |k: &Known| k.disc_numbers.is_empty() && (k.discs.len() > 1 || ids.iter().any(|t| t.eq_ignore_ascii_case(&k.title_id)));
    let todo: Vec<(String, Known)> = c.games().into_iter().filter(|(_, k)| unknown(k)).collect();
    if todo.is_empty() || !c.installed() {
        return false;
    }
    let all: Vec<PathBuf> = todo.iter().flat_map(|(_, k)| files(k)).collect();
    // (a runner that is asked about a disk that doesn't answer never ends)
    let there = crate::reach::look(&all, crate::reach::How::patient());
    let mut parted = false;
    for (id, k) in todo {
        let its = files(&k);
        if !its.iter().all(|p| there.get(p).is_some_and(|a| a.as_ref().is_ok_and(|a| a.here))) {
            continue;
        }
        let found: Vec<Known> = its.iter().filter_map(|p| c.info(p).ok()?.into_iter().find(|f| f.path == *p)).collect();
        if found.len() != its.len() || found.iter().any(|f| f.disc_numbers.is_empty()) {
            continue;
        }
        let _one = crate::consoles::lock_games();
        let Ok(mut all) = c.games_to_change() else { return parted };
        if all.get(&id) != Some(&k) {
            continue;
        }
        let before = all.clone();
        part(&mut all, &id, found);
        if crate::consoles::write_json(&c.games_file(), &all).is_err() {
            continue;
        }
        parted |= all.len() > before.len();
        // (its launcher may have another's name)
        let of = |id: &String| format!("{}:{id}", c.source().key());
        if all.len() > before.len() && crate::others::launcher_file(&of(&id)).exists() {
            for (i, k) in all.iter().filter(|(i, _)| **i == id || !before.contains_key(*i)) {
                let _ = crate::others::write_launcher(&of(i), &k.name, k.icon.as_deref());
            }
        }
        if let Some(i) = k.icon.as_ref().filter(|i| all.values().all(|k| k.icon.as_ref() != Some(i))) {
            let _ = std::fs::remove_file(i);
        }
    }
    parted
}

/// The same for the whole library, once with each runner and list of games: a disk may be away, or the runner too old to tell.
pub fn part_games() -> bool {
    type Stamp = Option<(u64, i64, i64)>;
    static LAST: std::sync::Mutex<Option<(Stamp, Stamp)>> = std::sync::Mutex::new(None);
    let c = Console::Xbox360;
    // (every version of a runner's program has the same date)
    let of = |p: &Path| p.metadata().ok().map(|m| (m.ino(), m.ctime(), m.ctime_nsec()));
    let now = Some((of(&c.binary()), of(&c.games_file())));
    if std::mem::replace(&mut *LAST.lock().unwrap_or_else(|e| e.into_inner()), now) == now {
        return false;
    }
    let parted = sort_out(c, &[]);
    if parted {
        c.ask_about_updates();
    }
    parted
}

/// One game of the library as these, which are its files: the one it was begun with keeps its place.
fn part(all: &mut BTreeMap<String, Known>, id: &str, mut found: Vec<Known>) {
    let Some(old) = all.remove(id) else { return };
    let first = found.iter().position(|f| f.hash == old.hash && !f.hash.is_empty()).or(found.iter().position(|f| f.path == old.path)).unwrap_or(0);
    let k = found.remove(first);
    // (its name and picture may be another's of them)
    all.insert(id.to_string(), Known { icon: k.icon.clone().or(old.icon), ..k });
    for k in found {
        join(all, k, &|_, p| p.exists());
    }
}

/// A game as it is from each of its discs: itself, for one with a single file.
pub fn by_disc(k: &Known) -> Vec<Known> {
    match numbered(k).filter(|d| d.len() > 1) {
        Some(discs) => discs.into_values().map(|path| Known { path, ..k.clone() }).collect(),
        None => vec![k.clone()],
    }
}

/// The game started from another of its discs.
pub fn on_disc(k: &Known, n: u32) -> Option<PathBuf> {
    numbered(k)?.remove(&n)
}
/// The discs it can be started from besides the one it starts from by itself.
pub fn other_discs(k: &Known) -> Vec<u32> {
    numbered(k).filter(|d| d.len() > 1).into_iter().flatten().filter(|(_, p)| *p != k.path).map(|(n, _)| n).collect()
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

fn is(f: &Path, name: &str) -> bool {
    f.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name))
}

/// The game's folders in a player's.
fn folders_of(player: &Path, k: &Known) -> Vec<PathBuf> {
    entries(player).into_iter().filter(|g| g.file_name().is_some_and(|n| n.eq_ignore_ascii_case(&k.title_id))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_as_the_runner_describes_it() {
        let k: Vec<Known> = serde_json::from_str(r#"[{"path":"/g/WET","name":"WET","title_id":"425307DB","media_id":"1","hash":"9A08","icon":null,"discs":[]}]"#).unwrap();
        assert_eq!(XeniaPogue.keep(&mut BTreeMap::new(), k[0].clone()), "425307db");
        assert_eq!(Options::default().patches.len() + XeniaPogue.settings(&Options::default()).len(), 1);
        assert!(XeniaPogue.settings(&serde_json::from_str::<Options>(r#"{"full_games":false}"#).unwrap()).is_empty());
        let o: Options = serde_json::from_str(r#"{"resolution":2,"sharp":true,"frame_rate":true,"vibration":false,"full_games":true}"#).unwrap();
        assert_eq!(XeniaPogue.settings(&o), ["draw_resolution_scale_x=2", "draw_resolution_scale_y=2", "anisotropic_override=5", "fps_overlay=true", "vibration=false", "license_mask=1"]);
        // options kept by a Pogue without these
        assert!(serde_json::from_str::<Options>(r#"{"windowed":true}"#).unwrap().vibration);
        assert_eq!(title_key(&Known { name: "My Game".into(), title_id: "00000000".into(), ..Default::default() }), crate::util::slug("My Game"));
    }

    #[test]
    fn a_disc_that_installs_content_is_no_game() {
        let d = std::env::temp_dir().join(format!("pogue-xbox360-installs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let disc = |file: &str, media: &str, extras: Option<u32>| {
            std::fs::write(d.join(file), file).unwrap();
            Known { path: d.join(file), name: file.into(), title_id: "4D530001".into(), hash: "9A08".into(), media_id: media.into(), disc_extras: extras,
                    discs: vec![d.join(file)], disc_numbers: vec![1], disc_count: 1, ..Default::default() }
        };
        let (plays, installs, copy) = (disc("plays", "0A", Some(0)), disc("installs", "0B", Some(2)), disc("copy", "0a", Some(0)));
        assert!(installs_for(&installs, &plays) && !installs_for(&plays, &installs) && !installs_for(&copy, &plays));
        for other in [Known { hash: "9A09".into(), ..installs.clone() }, Known { disc_count: 2, ..installs.clone() }, Known { title_id: "4D530002".into(), ..installs.clone() },
                      Known { media_id: "0A".into(), ..installs.clone() }, Known { media_id: String::new(), ..installs.clone() }, Known { disc_extras: None, ..installs.clone() }] {
            assert!(!installs_for(&other, &plays), "{other:?}");
        }
        // (a runner that doesn't say, and a game that has some on its own disc)
        assert!([None, Some(1)].iter().all(|n| !installs_for(&installs, &Known { disc_extras: *n, ..plays.clone() })));
        // the game takes the place of the disc that came first, whose file is there, and a copy that of nothing
        for dropped in [true, false] {
            let add = |all: &mut BTreeMap<String, Known>, k: &Known| if dropped { XeniaPogue.keep(all, k.clone()) } else { join(all, k.clone(), &|_, p| p.exists()).0 };
            let mut all = BTreeMap::new();
            for k in [&installs, &plays] {
                assert_eq!((add(&mut all, k).as_str(), &all["4d530001"].path, all.len()), ("4d530001", &k.path, 1));
            }
            add(&mut all, &copy);
            assert_eq!((all.len(), all["4d530001"].path == plays.path), (1, !dropped));
        }
        // what is on a disc: in its image, or in the folder of an unpacked one
        let of = |path: &str| Extra { path: path.into(), ..Default::default() };
        let at = |path: &str| Known { path: path.into(), ..Default::default() };
        assert!(is_on(&of("/g/a.iso"), &at("/g/a.iso")) && is_on(&of("/g/a/Content/0/pack"), &at("/g/a/default.xex")));
        assert!(!is_on(&of("/g/b.iso"), &at("/g/a.iso")) && !is_on(&of("/g/a/dlc/pack"), &at("/g/a/default.xex")) && !is_on(&of("/g/content/pack"), &at("/g/a.iso")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn one_title_id_can_be_several_games() {
        let d = std::env::temp_dir().join(format!("pogue-xbox360-discs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // (a file is named as its program's checksum here)
        let game = |file: &str, n: u32, count: u32| {
            std::fs::write(d.join(file), file).unwrap();
            Known { path: d.join(file), name: file.into(), title_id: "4D530001".into(), hash: file.into(), discs: vec![d.join(file)], disc_numbers: vec![n], disc_count: count, ..Default::default() }
        };
        let here = |_: &str, p: &Path| p.exists();
        let seen = |all: &BTreeMap<String, Known>| all.iter().map(|(id, k)| format!("{id} {} {:?}", k.name, k.disc_numbers)).collect::<Vec<_>>();
        for dropped in [true, false] {
            let add = |all: &mut BTreeMap<String, Known>, k: Known| if dropped { XeniaPogue.keep(all, k) } else { join(all, k, &here).0 };
            // two games, whichever comes first, and each again
            let mut all = BTreeMap::new();
            for (k, id) in [(game("a", 1, 1), "4d530001"), (game("b", 1, 1), "4d530001-2"), (game("a", 1, 1), "4d530001"), (game("b", 1, 1), "4d530001-2"), (game("old", 0, 0), "4d530001-3")] {
                assert_eq!(add(&mut all, k), id);
            }
            // two discs, the second first, and another edition's first
            let mut all = BTreeMap::new();
            for k in [game("two", 2, 2), game("one", 1, 2), game("one", 1, 2), game("another", 1, 2), game("single", 1, 1)] {
                add(&mut all, k);
            }
            assert_eq!(seen(&all), ["4d530001 two [1, 2]", "4d530001-2 another [1]", "4d530001-3 single [1]"]);
            let k = &all["4d530001"];
            assert_eq!((k.path.clone(), k.hash.as_str(), other_discs(k), on_disc(k, 2), on_disc(k, 3)), (d.join("one"), "one", vec![2], Some(d.join("two")), None));
            assert!(other_discs(&all["4d530001-3"]).is_empty());
        }
        // one that was moved is the same, and one that came where another was isn't
        let mut all = BTreeMap::new();
        join(&mut all, game("a", 1, 1), &here);
        std::fs::remove_file(d.join("a")).unwrap();
        let moved = Known { hash: "a".into(), ..game("elsewhere", 1, 1) };
        assert_eq!(join(&mut all, moved, &here), ("4d530001".into(), false));
        std::fs::remove_file(d.join("elsewhere")).unwrap();
        assert_eq!(join(&mut all, game("b", 1, 1), &here), ("4d530001-2".into(), true));
        // two that an earlier Pogue took for discs of one, and two that are
        for (all_of, now) in [(vec![game("a", 1, 1), game("b", 1, 1)], vec!["4d530001 b [1]", "4d530001-2 a [1]"]), (vec![game("one", 1, 2), game("two", 2, 2)], vec!["4d530001 two [1, 2]"])] {
            let old = Known { discs: all_of.iter().map(|k| k.path.clone()).collect(), disc_numbers: Vec::new(), disc_count: 0, ..all_of[1].clone() };
            let mut all = BTreeMap::from([("4d530001".to_string(), old)]);
            part(&mut all, "4d530001", all_of);
            assert_eq!(seen(&all), now);
        }
        // only the one that was taken out stays out, but all of a set
        assert!(out_as(&game("a", 1, 1)) != out_as(&game("b", 1, 1)) && out_as(&game("one", 1, 2)) == out_as(&game("two", 2, 2)));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_it_says_went_wrong() {
        assert_eq!(XeniaPogue.why("i> starting\nxenia-pogue: the game crashed\n"), "the game crashed");
        assert!(XeniaPogue.why("xenia-pogue: disc 2 of the game is missing").contains("disc 2"));
        assert_eq!(XeniaPogue.why("nothing of its own"), "");
    }

    #[test]
    fn saves_are_not_extra_content() {
        let d = std::env::temp_dir().join(format!("pogue-xbox360-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for f in ["E030000000000001/425307DB/00000001/save", "E030000000000001/000000B0/00000001/save", "0000000000000000/425307db/00000001/save",
            "0000000000000000/425307db/00000002/extra", "0000000000000000/425307db/000B0000/update", "0000000000000000/425307db/Headers/00000002/extra.header",
            "0000000000000000/425307db/Headers/00000001/save.header"] {
            std::fs::create_dir_all(d.join("content").join(f)).unwrap();
        }
        let k = Known { title_id: "425307DB".into(), ..Default::default() };
        let seen = |mut all: Vec<PathBuf>| { all.sort(); crate::consoles::within(&d.join("content"), all) };
        assert_eq!(seen(XeniaPogue.saves(&d, &k)), ["0000000000000000/425307db/00000001", "0000000000000000/425307db/Headers/00000001", "E030000000000001/425307DB"]);
        let mut kept = XeniaPogue.kept(Console::Xbox360, &d, &k);
        kept.sort();
        assert_eq!(kept, ["content/0000000000000000/425307db/00000001", "content/E030000000000001/425307DB/00000001"]);
        assert_eq!(seen(XeniaPogue.installed(&d, &k)), ["00000002", "000B0000", "Headers/00000002"].map(|f| format!("0000000000000000/425307db/{f}")));
        // another player's console has the content too, and none of the saves
        let own = d.join("own");
        for f in ["00000001/save", "00000002/extra"] {
            std::fs::write(d.join("content/0000000000000000/425307db").join(f).join("x"), "x").unwrap();
        }
        XeniaPogue.fill(&d, &own, &k).unwrap();
        assert!(own.join("content/0000000000000000/425307db/00000002/extra/x").is_file());
        assert!(!own.join("content/0000000000000000/425307db/00000001").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
