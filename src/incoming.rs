//! Archives that are dropped: what is in them goes into the folder of games by itself, by what it is for and its game. A game
//! goes to <console>/<title>. Its updates and extra content go to Updates and DLC in its folder, if it is in the library with a
//! folder of its own; else to <console>/Updates/<title> and <console>/DLC/<title>. The archive stays. Nothing in one is ever
//! run, and one with something to install is left to the player.
use crate::consoles::{detect, extras::Extra, Console, Known};
use crate::jobs::Ctx;
use crate::runtime::Runtime;
use crate::wingames::{self, GameKind};
use crate::{archives, dosgame, folders, gamesdir, knownapps, removal, util};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

const UPDATES: &str = "Updates";
const EXTRA: &str = "DLC";

/// Whether an archive is taken by itself: its folder is there, and nothing in it has to be installed first.
pub fn takes(p: &Path) -> bool {
    gamesdir::ready(&crate::settings::Settings::load().games_dir()).is_ok() && !archives::is_to_install(p)
}

/// What became of an archive that was unpacked.
#[derive(Default)]
struct Put {
    /// Updates and extra content that came out of the archive.
    extras: Vec<Come>,
    /// Folders with games, and what they are for (as the consoles' folders are called).
    games: Vec<(PathBuf, Option<&'static str>)>,
    /// Games that are in the library already.
    known: Vec<String>,
    /// There were links that lead out of it.
    links: bool,
    /// Folders with programs that stayed beside a console's game.
    beside: Vec<PathBuf>,
    /// The image of a disk that its game was taken out of.
    left: Option<String>,
    /// Files that stayed in the archive, since the library has the game that is with them.
    rest: Vec<String>,
}

/// An update or some extra content that came out of an archive.
struct Come {
    console: Console,
    /// The folder of its kind that it was put into, and where it is now.
    home: PathBuf,
    at: PathBuf,
    /// As its runner told of it.
    extra: Extra,
    /// It wasn't there before.
    new: bool,
}

/// Where the updates and the extra content of each game go, by the folder of their kind and the game.
type Homes = HashMap<(PathBuf, String), PathBuf>;

/// Unpack these, and add what is in them. `done` is told of each that isn't needed any more, with the folder the player has
/// to say more about, if there is one.
pub fn take(ctx: &Ctx, rt: &Runtime, next: &mut dyn FnMut() -> Option<PathBuf>, done: &dyn Fn(&Path, Option<PathBuf>)) -> Result<String, String> {
    let base = crate::settings::Settings::load().games_dir();
    gamesdir::ready(&base)?;
    std::fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
    let homes = std::cell::RefCell::new(Homes::new());
    let (mut said, mut failed, mut places): (Vec<String>, Vec<String>, Vec<PathBuf>) = Default::default();
    // (how many there were, and those of which nothing is needed any more)
    let (mut n, mut free): (usize, Vec<String>) = Default::default();
    let mut extras: BTreeMap<&str, (Console, Vec<PathBuf>)> = BTreeMap::new();
    // (they go into their games' folders once the games are in the library)
    let mut came: Vec<Come> = Vec::new();
    // (the one that was being unpacked as the player stopped it, and where one went of which that is said by itself)
    let (mut stopped, mut told) = (None, None);
    while let Some(p) = next() {
        // (nobody else takes what is only half there)
        let _putting = gamesdir::putting();
        let hint = folders::console_of(&p).filter(|h| !h.is_empty());
        let name = file_name(&p);
        n += 1;
        let put = match archives::unpack_in(ctx, &p, &base, &|from, name, cut| sort(ctx, &base, from, name, hint, &mut homes.borrow_mut()).map(|put| Put { links: put.links || cut, ..put })) {
            Ok(put) => put,
            Err(_) if ctx.cancelled() => {
                stopped = Some(name);
                break;
            }
            Err(e) => {
                failed.push(t!("{name}: {message}", name, message = e));
                continue;
            }
        };
        said.extend(put.known.iter().map(|title| t!("{title} is in the library already.", title).to_string()));
        // (nothing was taken out of it if the library has the game)
        said.extend(put.left.as_ref().filter(|_| put.known.is_empty()).map(|image| t!("The game was taken out of the disk image {image}. The image isn't kept with it, so keep the archive if you want that too.", image).to_string()));
        said.extend(put.beside.iter().map(|d| t!("There are also programs in {folder}.", folder = util::short(d)).to_string()));
        if put.links {
            said.push(t!("Links in {name} that lead to somewhere else were left out.", name).to_string());
        }
        if !put.rest.is_empty() {
            said.push(t!("Not unpacked from {name}: {files}", name, files = some(&put.rest)).to_string());
        }
        // (it can go only if all of it is somewhere else)
        let whole = !put.links && put.left.is_none() && put.rest.is_empty();
        came.extend(put.extras);
        let mut open = None;
        for (dir, what) in put.games {
            let nobodys = what.is_none();
            match folders::add_unpacked(ctx, rt, &dir, what.unwrap_or("-")) { // not translated: no folder's name
                Ok(Some(s)) => said.push(s),
                // (the player says what is to be done with it, as with any folder)
                // (nothing in it is anything Pogue knows: where it is has to be enough)
                Ok(None) if nobodys && matches!(detect::look(&dir), detect::Seen::Other) => {}
                Ok(None) => open = Some(dir.clone()),
                Err(e) => failed.push(e),
            }
            if nobodys {
                said.push(t!("{name} went to {folder}: it isn't clear what it is for.", name, folder = util::short(&dir)).to_string());
                told = Some(dir.clone());
            }
            places.push(dir);
        }
        if whole {
            free.push(name);
        }
        done(&p, open);
    }
    {
        let _putting = gamesdir::putting();
        let settings = crate::settings::Settings::load();
        let roots: Vec<PathBuf> = gamesdir::all_of(&settings).into_iter().chain(settings.library_folders.iter().cloned()).collect();
        let games: Vec<(Console, Known)> = Console::ALL.iter().flat_map(|c| c.games().into_values().map(|k| (*c, k))).collect();
        let mut emptied: Vec<(Console, PathBuf)> = Vec::new();
        for e in came {
            let file = match into_game(ctx, &e, &roots, &games) {
                Some(to) => {
                    emptied.extend(e.at.parent().map(|p| (e.console, p.to_path_buf())));
                    places.extend(to.parent().map(Path::to_path_buf));
                    to
                }
                None => {
                    places.push(e.home);
                    e.at
                }
            };
            extras.entry(e.console.source().key()).or_insert((e.console, Vec::new())).1.push(file);
        }
        for (c, dir) in &emptied {
            tidy(*c, std::iter::once(dir));
        }
    }
    for (c, mut files) in extras.into_values() {
        files.sort();
        files.dedup();
        said.push(c.add(ctx, &files, false).unwrap_or_else(|e| e));
    }
    // (one folder isn't named twice)
    let twice = told.is_some_and(|t| places == [t]);
    if !places.is_empty() && !twice {
        let folder = util::short(&common(&places));
        said.insert(0, match (n, free.is_empty()) {
            (1, false) => t!("It is unpacked in {folder}: the archive isn't needed any more, and can be deleted or moved.", folder),
            (1, true) => t!("It is unpacked in {folder}.", folder),
            _ => t!("Unpacked in {folder}.", folder),
        }.to_string());
    }
    if !free.is_empty() && (n > 1 || places.is_empty() || twice) {
        said.push(t!("Not needed any more, and can be deleted or moved: {names}", names = some(&free)).to_string());
    }
    // (the player knows why)
    if ctx.cancelled() {
        said.push(match stopped {
            Some(name) if n > 1 => t!("{name}: {message}", name, message = t!("Cancelled")).to_string(),
            _ => t!("Cancelled").to_string(),
        });
    }
    if said.is_empty() {
        return Err(failed.join("\n"));
    }
    if !failed.is_empty() {
        ctx.warning(failed.join("\n"));
        said.extend(failed);
    }
    Ok(said.join("\n"))
}

/// The first of these names.
fn some(names: &[String]) -> String {
    const NAMED: usize = 12;
    names.iter().take(NAMED).cloned().chain((names.len() > NAMED).then(|| "…".to_string())).collect::<Vec<_>>().join(", ")
}

/// The console's folder for updates and extra content. (Of Nintendo's, only the Wii's games have some.)
fn home_for(c: Console, base: &Path) -> PathBuf {
    gamesdir::place(base, gamesdir::of_console(c, if c == Console::Nintendo { "wii" } else { "" }, ""))
}

/// The folder of a game of the library that is its own and can be written to, if its runner and Pogue look for updates and
/// extra content in it. `roots`: the folders of games and of the library. `games`: those of the library.
fn own_folder(c: Console, k: &Known, roots: &[PathBuf], games: &[(Console, Known)]) -> Option<PathBuf> {
    let name = file_name(&k.path);
    // (an Xbox or PSP game's folder with its program in it: their runners list nothing that is in it)
    if c == Console::Xbox && has_ext(&k.path, "xbe") || c == Console::Psp && name.eq_ignore_ascii_case("EBOOT.PBP") || crate::bundle::is_inside(c, k) {
        return None;
    }
    let dir = k.path.parent()?;
    // (one file directly in a console's folder, or a folder of many games, is no game's own folder)
    let below = roots.iter().any(|r| dir.starts_with(r) && dir != r);
    if !below || removal::is_shared_folder(dir) || dir.file_name().is_none_or(gamesdir::is_for_many) || !k.path.is_file() {
        return None;
    }
    let id = c.base(k);
    if games.iter().any(|(of, o)| o.path.starts_with(dir) && (*of != c || c.base(o) != id)) {
        return None;
    }
    let writable = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(dir.as_os_str()))
        .is_ok_and(|p| unsafe { libc::access(p.as_ptr(), libc::W_OK) } == 0);
    writable.then(|| dir.to_path_buf())
}

/// Move an update or some extra content that just came into its game's folder, if that has one. Says where it is then.
fn into_game(ctx: &Ctx, e: &Come, roots: &[PathBuf], games: &[(Console, Known)]) -> Option<PathBuf> {
    if !e.new {
        return None;
    }
    let dir = games.iter().filter(|(c, k)| *c == e.console && e.extra.is_for(k)).find_map(|(c, k)| own_folder(*c, k, roots, games))?;
    // (as it lay in the folder for its game: <kind>/<title>/…)
    let rel: PathBuf = e.at.strip_prefix(&e.home).ok()?.components().skip(1).collect();
    if rel.as_os_str().is_empty() {
        return None;
    }
    let to = move_to(ctx, &e.at, &dir.join(file_name(&e.home)), &rel, &mut Vec::new()).ok()?;
    // (the same was there already, or it was copied to another disk)
    // (only once the copy is on the disk)
    if e.at.symlink_metadata().is_ok() && util::sync(&to).is_ok() {
        let _ = if e.at.is_dir() { std::fs::remove_dir_all(&e.at) } else { std::fs::remove_file(&e.at) };
    }
    Some(to)
}

/// Some were taken out of these folders: those that archives are unpacked to and that are empty now go too.
pub fn tidy<'a>(c: Console, from: impl Iterator<Item = &'a PathBuf>) {
    let place = home_for(c, &crate::settings::Settings::load().games_dir());
    let homes: Vec<PathBuf> = [UPDATES, EXTRA].iter().filter_map(|k| place.join(k).canonicalize().ok()).collect();
    let games = crate::settings::Settings::load().games_dir().canonicalize().unwrap_or_default();
    for d in from {
        // (also those in a game's folder: <game>/Updates and <game>/DLC)
        let in_one = |a: &&Path| homes.iter().any(|h| a.starts_with(h))
            || a.starts_with(&games) && a.strip_prefix(&games).is_ok_and(|r| r.components().any(|c| [UPDATES, EXTRA].iter().any(|k| c.as_os_str() == *k)));
        // (one with something in it isn't removed by this)
        let _ = d.ancestors().take_while(in_one).try_for_each(std::fs::remove_dir);
    }
}

/// The folder all of these are in, or the only one.
fn common(all: &[PathBuf]) -> PathBuf {
    let mut it = all.iter();
    let first = it.next().cloned().unwrap_or_default();
    it.fold(first, |a, b| a.components().zip(b.components()).take_while(|(x, y)| x == y).map(|(x, _)| x).collect())
}

/// Put what was unpacked in a folder where it belongs: all of it, or nothing. `name`: what the archive, or the only folder in
/// it, is called; `hint`: the console's folder the archive is in.
fn sort(ctx: &Ctx, base: &Path, from: &Path, name: &str, hint: Option<&'static str>, homes: &mut Homes) -> Result<Put, String> {
    // (as the runners write it)
    let from = &from.canonicalize().map_err(|e| archives::plain(&e, from))?;
    // (a folder that everything is in has its name again: for some consoles it says what is in it. `all`: with that folder)
    let (all, from) = &if archives::is_unpacking(from) { (from.clone(), from.clone()) } else {
        let all = from.with_file_name(format!("{}-in", file_name(from)));
        let own = all.join(if name.is_empty() { "in" } else { name });
        let bad = |e: std::io::Error| archives::plain(&e, &own);
        std::fs::create_dir(&all).map_err(bad)?;
        std::fs::rename(from, &own).map_err(bad)?;
        (all, own)
    };
    let mut put = Put::default();
    let mut together: Option<PathBuf> = None;
    let mut moved = Moved { new: Vec::new(), base };
    let seen = match detect::look(all) {
        detect::Seen::Games(all) => all,
        _ => Vec::new(),
    };
    // (a whole DOS hard disk with a game: the game alone is wanted, and what is beside it. If there is more, all of it)
    let programs = if seen.is_empty() { wingames::programs_in(from) } else { Vec::new() };
    if let Some(disk) = Some(()).filter(|()| seen.is_empty() && programs.iter().all(|p| GameKind::of(p) == GameKind::Dos)).and_then(|()| dosgame::disk_in(from)) {
        let files = files_in(from);
        let own = all.join(".pogue-one");
        let alone = dosgame::take_out(ctx, &disk, &own)? && programs.is_empty();
        // (what only tells a MiSTer how to use the image goes with that)
        let mister = files.iter().any(|f| has_ext(f, "mgl"));
        let of_image = |f: &Path| f == disk || mister && (has_ext(f, "mgl") || has_ext(f, "cfg") && f.parent().is_some_and(|d| file_name(d).eq_ignore_ascii_case("config")));
        for f in files.into_iter().filter(|f| !(alone && of_image(f))) {
            let rel = f.strip_prefix(disk.parent().unwrap_or(from)).or(f.strip_prefix(from)).unwrap_or(&f).to_path_buf();
            move_to(ctx, &f, &own, &rel, &mut Vec::new())?;
        }
        if alone {
            put.left = Some(file_name(&disk));
        }
        let title = wingames::title_from_folder(Path::new(name));
        let place = gamesdir::place(base, Some(gamesdir::DOS));
        match folders::clear_program(&own, gamesdir::DOS).and_then(|exe| in_library(ctx, &own, &exe)) {
            Some(there) => put.known.push(there),
            None => {
                let dir = settle(ctx, &own, &place, &title, name, true, &mut put.links)?.0;
                put.games.push((dir, Some(gamesdir::DOS)));
            }
        }
        return Ok(put);
    }
    if !seen.is_empty() && seen.iter().all(|c| c.installed()) {
        let asked = seen[0].name();
        let (mut found, mut why): (Vec<(Console, Known)>, Option<String>) = (Vec::new(), None);
        for c in seen {
            match c.info(all) {
                Ok(its) => found.extend(its.into_iter().map(|k| (c, k))),
                Err(e) => why = Some(e),
            }
            let mut its = c.runner().extras(c, all).unwrap_or_else(|_| {
                why = Some(t!("what {console} games run on has to be updated first: add it again after that", console = c.name()).into());
                Vec::new()
            });
            // (which one is damaged is said when its game is added)
            if its.iter().any(|e| e.place.is_empty()) {
                why = Some(t!("its files are damaged or incomplete").into());
                continue;
            }
            // (a folder can have an update and extra content in it: it is an update's)
            its.sort_by_key(|e| !e.is_update());
            let mut taken: Vec<&Path> = Vec::new();
            for e in &its {
                if taken.iter().any(|t| e.path.starts_with(t)) || found.iter().any(|(_, k)| k.discs.iter().chain([&k.path]).any(|p| p.starts_with(&e.path))) {
                    continue;
                }
                // (what it leads to is in there too, and found by itself)
                if e.path.is_symlink() {
                    put.links = true;
                    continue;
                }
                if e.path.is_dir() {
                    put.links |= archives::tidy(&e.path)?;
                }
                let kind = if e.is_update() { UPDATES } else { EXTRA };
                let home = home_for(c, base).join(kind);
                let folder = home_of(c, &home, e, &its, &found, homes);
                let rel = e.path.strip_prefix(all).map_err(|_| e.path.display().to_string())?;
                // (never the game's folder itself: the next one is to be beside it)
                let rel = if rel.as_os_str().is_empty() { PathBuf::from(folder_name(name, "in")) } else { rel.to_path_buf() };
                let before = moved.new.len();
                let at = move_to(ctx, &e.path, &folder, &rel, &mut moved.new)?;
                taken.push(&e.path);
                put.extras.push(Come { console: c, home, at, extra: e.clone(), new: moved.new.len() > before });
                together.get_or_insert(folder);
            }
        }
        if !found.is_empty() {
            games(ctx, base, from, name, found, &mut put, &mut moved)?;
        } else if let Some(e) = why {
            return Err(e);
        } else if let Some(folder) = together {
            // (whatever else there is stays with them)
            for f in files_in(all) {
                let rel = f.strip_prefix(all).unwrap_or(&f).to_path_buf();
                move_to(ctx, &f, &folder, &rel, &mut moved.new)?;
            }
        } else {
            return Err(t!("no {console} game was found in it", console = asked).to_string());
        }
        moved.new.clear();
        return Ok(put);
    }
    // a console's game whose runner isn't here yet, or one that only its runner knows
    let (what, title) = if let [c] = seen[..] {
        (hint.or(gamesdir::of_console(c, "", "")), wingames::title_from_folder(Path::new(name)))
    } else if let Some((c, k)) = crate::consoles::who_knows(from, false)
        .filter(|(c, k)| seen.is_empty() && c.installed() && (*c != Console::Linux || !k.engine.is_empty() || hint == Some(gamesdir::LINUX))) {
        (gamesdir::of_console(c, &k.system, &k.path.to_string_lossy()), title_of(&k, from, name))
    } else if let Some(exe) = folders::clear_program(from, hint.unwrap_or(gamesdir::WINDOWS)) {
        return program(ctx, base, from, name, hint, &exe, &mut put).map(|_| put);
    } else {
        // (which program is the game isn't clear, but the likeliest is one of its kind)
        let program = wingames::programs_in(from).into_iter().next().map(|p| gamesdir::of_windows(GameKind::of(&p)));
        let disc = || (seen.is_empty() && left_in(from).iter().any(|f| folders::is_pc_disc(f))).then_some(gamesdir::WINDOWS);
        (hint.or(program).or_else(disc), wingames::title_from_folder(Path::new(name)))
    };
    let dir = settle(ctx, from, &gamesdir::place(base, what), &title, name, true, &mut put.links)?.0;
    put.games.push((dir, what));
    Ok(put)
}

/// A folder with a Windows or DOS game goes to those, unless the library has it. Returns the folder made for it, if one was.
fn program(ctx: &Ctx, base: &Path, from: &Path, name: &str, hint: Option<&'static str>, exe: &Path, put: &mut Put) -> Result<Option<PathBuf>, String> {
    if let Some(title) = in_library(ctx, from, exe) {
        put.known.push(title);
        return Ok(None);
    }
    let title = knownapps::title_for(&knownapps::load(), exe).unwrap_or_else(|| wingames::title_from_folder(Path::new(name)));
    let kind = gamesdir::of_windows(GameKind::of(exe));
    let what = Some(hint.filter(|h| kind == gamesdir::WINDOWS && *h == gamesdir::WINDOWS_9X).unwrap_or(kind));
    let (dir, is_new) = settle(ctx, from, &gamesdir::place(base, what), &title, name, true, &mut put.links)?;
    put.games.push((dir.clone(), what));
    Ok(is_new.then_some(dir))
}

/// The game of the library that this folder is a copy of, wherever that one is: it has all the files, with the same in them.
fn in_library(ctx: &Ctx, from: &Path, exe: &Path) -> Option<String> {
    let rel = exe.strip_prefix(from).ok()?;
    wingames::load_all().into_iter().find(|g| {
        let Some(dir) = g.exe.ancestors().nth(rel.components().count()) else { return false };
        dir.join(rel) == g.exe && same_file(ctx, exe, &g.exe) && has_all(ctx, dir, from)
    }).map(|g| g.title)
}

/// Whether a folder has all that this copy of it has, with the same in every file.
fn has_all(ctx: &Ctx, there: &Path, copy: &Path) -> bool {
    let all: Vec<(PathBuf, PathBuf)> = files_in(copy).into_iter().map(|f| (there.join(f.strip_prefix(copy).unwrap_or(&f)), f)).collect();
    // (their sizes first: reading takes its time)
    all.iter().all(|(b, a)| size(b).is_some() && size(a) == size(b)) && all.iter().all(|(b, a)| same_file(ctx, a, b))
}

fn size(p: &Path) -> Option<u64> {
    p.metadata().ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// The games of consoles among it: each into a folder of its own, if they can be told apart.
fn games(ctx: &Ctx, base: &Path, from: &Path, name: &str, found: Vec<(Console, Known)>, put: &mut Put, moved: &mut Moved) -> Result<(), String> {
    // (a folder with a game for Windows or DOS that is beside them comes first; what isn't clear stays, and isn't one game's)
    let mut unclear: Vec<PathBuf> = Vec::new();
    let used: Vec<PathBuf> = found.iter().flat_map(|(_, k)| k.discs.iter().chain([&k.path])).cloned().collect();
    if !used.iter().any(|p| from.starts_with(p)) {
        for d in std::fs::read_dir(from).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| d.is_dir() && !d.is_symlink()) {
            let about = ["bonus", "crack", "docs", "driver", "drivers", "emulator", "extra", "extras", "manual", "software", "tool", "tools", "utilities", "utils"];
            if used.iter().any(|p| p.starts_with(&d)) || about.contains(&file_name(&d).to_lowercase().as_str()) || wingames::programs_in(&d).is_empty() {
                continue;
            }
            let Some(exe) = folders::clear_program(&d, gamesdir::WINDOWS) else {
                unclear.push(d);
                continue;
            };
            let n = put.games.len();
            let made = program(ctx, base, &d, &file_name(&d), None, &exe, put)?;
            if put.games.len() == n {
                // (the library's: this copy of it isn't anybody else's)
                std::fs::remove_dir_all(&d).map_err(|e| archives::plain(&e, &d))?;
            }
            // (one that was there before isn't taken away after an error)
            moved.new.extend(made);
        }
    }
    // (the discs of one game are one)
    let mut each: Vec<(Console, String, Vec<Known>)> = Vec::new();
    for (c, k) in found {
        let id = c.base(&k);
        match each.iter_mut().find(|e| e.0 == c && e.1 == id) {
            Some(e) => e.2.push(k),
            None => each.push((c, id, vec![k])),
        }
    }
    let place = |c: Console, k: &Known| gamesdir::of_console(c, &k.system, &k.path.to_string_lossy());
    let title = |all: &[Known]| title_of(&all[0], from, name);
    // (where the library has a game, and where it is here)
    let mut both: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut here = |c: Console, all: &[Known]| {
        let games = c.games();
        all.iter().all(|k| games.values().find(|b| is_same(ctx, b, k)).is_some_and(|b| {
            both.extend(b.path.parent().zip(k.path.parent()).map(|(b, k)| (b.to_path_buf(), k.to_path_buf())));
            true
        }))
    };
    let known: Vec<bool> = each.iter().map(|(c, _, all)| here(*c, all)).collect();
    if known.iter().all(|k| *k) {
        put.known.extend(each.iter().map(|e| title(&e.2)));
        // (the library has the game, but not these: the player says which program is the game)
        for d in unclear {
            let what = wingames::programs_in(&d).first().map(|p| gamesdir::of_windows(GameKind::of(p)));
            let name = file_name(&d);
            let (dir, is_new) = settle(ctx, &d, &gamesdir::place(base, what), &wingames::title_from_folder(Path::new(&name)), &name, true, &mut put.links)?;
            if is_new {
                moved.new.push(dir.clone());
            }
            put.games.push((dir, what));
        }
        let its: Vec<PathBuf> = each.iter().flat_map(|e| &e.2).flat_map(files_of).collect();
        // (what is beside the game there too isn't left out)
        let has = |f: &Path| both.iter().any(|(there, own)| f.strip_prefix(own).is_ok_and(|r| size(&there.join(r)) == size(f) && same_file(ctx, f, &there.join(r))));
        let rest = files_in(from).into_iter().filter(|f| !its.iter().any(|i| f.starts_with(i)) && !has(f));
        put.rest.extend(rest.map(|f| f.strip_prefix(from).unwrap_or(&f).to_string_lossy().to_string()));
        return Ok(());
    }
    let parts: Vec<Vec<PathBuf>> = if each.len() > 1 { apart(from, &each) } else { Vec::new() };
    if parts.is_empty() {
        let mut what = each.iter().map(|(c, _, all)| place(*c, &all[0]));
        let first = what.next().flatten();
        let what = first.filter(|_| what.all(|w| w == first));
        let title = if let [one] = &each[..] { title(&one.2) } else { wingames::title_from_folder(Path::new(name)) };
        // (programs that are in no folder of a game's own: loose ones are named by the folder they are all in)
        let top = |p: &Path| p.strip_prefix(from).ok().and_then(|r| r.components().next()).map(|c| from.join(c));
        let beside: std::collections::BTreeSet<PathBuf> = if used.iter().any(|p| from.starts_with(p)) { Default::default() } else {
            wingames::programs_in(from).iter().filter_map(|p| top(p)).filter(|t| !t.is_dir() || !used.iter().any(|u| u.starts_with(t)))
                .map(|t| if t.is_dir() { PathBuf::from(file_name(&t)) } else { PathBuf::new() }).collect()
        };
        let dir = settle(ctx, from, &gamesdir::place(base, what), &title, name, each.len() == 1 && unclear.is_empty(), &mut put.links)?.0;
        put.beside.extend(beside.iter().map(|b| if b.as_os_str().is_empty() { dir.clone() } else { dir.join(b) }));
        put.games.push((dir, what));
        return Ok(());
    }
    // (words and pictures about them go with each)
    let about: Vec<PathBuf> = files_in(from).into_iter().filter(|f| !parts.iter().flatten().any(|t| f.starts_with(t))).collect();
    for (((c, _, all), files), _) in each.iter().zip(parts).zip(known).filter_map(|(e, known)| if known { put.known.push(title(&e.0.2)); None } else { Some((e, ())) }) {
        let what = place(*c, &all[0]);
        let own = match &files[..] {
            // (a folder that is the game's alone is its folder)
            [d] if d.is_dir() => d.clone(),
            // (gathered first, so that it comes all at once)
            _ => {
                let own = from.join(format!(".pogue-one-{}", archives::random()));
                let bad = |e: std::io::Error| archives::plain(&e, &own);
                std::fs::create_dir(&own).map_err(bad)?;
                files.iter().try_for_each(|f| std::fs::rename(f, own.join(f.file_name().unwrap_or_default()))).map_err(bad)?;
                own
            }
        };
        for f in &about {
            let to = own.join(f.strip_prefix(from).unwrap_or(f));
            if to.symlink_metadata().is_err() {
                std::fs::create_dir_all(to.parent().unwrap_or(&own)).and_then(|()| archives::copy(ctx, f, &to)).map_err(|e| archives::plain(&e, &to))?;
            }
        }
        let (dir, is_new) = settle(ctx, &own, &gamesdir::place(base, what), &title(all), name, true, &mut put.links)?;
        if is_new {
            moved.new.push(dir.clone());
        }
        put.games.push((dir, what));
    }
    Ok(())
}

/// What belongs to each of these games, when that can be told and nothing else is there. Empty: it can't.
fn apart(from: &Path, each: &[(Console, String, Vec<Known>)]) -> Vec<Vec<PathBuf>> {
    let top = |p: &Path| p.strip_prefix(from).ok().and_then(|r| r.components().next()).map(|c| from.join(c));
    let tops: Vec<Vec<PathBuf>> = each.iter().map(|e| {
        let mut all: Vec<PathBuf> = e.2.iter().flat_map(|k| discs_of(k).into_iter().flat_map(|d| with_parts(&d))).filter_map(|f| top(&f)).collect();
        all.sort();
        all.dedup();
        all
    }).collect();
    let all: Vec<&PathBuf> = tops.iter().flatten().collect();
    let unique: std::collections::HashSet<&PathBuf> = all.iter().copied().collect();
    let rest = left_in(from).into_iter().any(|f| !all.iter().any(|t| f.starts_with(t)));
    if tops.iter().any(Vec::is_empty) || unique.len() != all.len() || rest { Vec::new() } else { tops }
}

fn discs_of(k: &Known) -> Vec<PathBuf> {
    if k.discs.is_empty() { vec![k.path.clone()] } else { k.discs.clone() }
}

/// A game's file with those it names, or has beside it.
fn with_parts(f: &Path) -> Vec<PathBuf> {
    // (a package of an Xbox 360 has its files in a folder beside it)
    let data = f.with_file_name(format!("{}.data", file_name(f)));
    detect::parts(f).0.into_iter().chain([f.to_path_buf()]).chain(data.is_dir().then_some(data)).collect()
}

/// The files and folders that are a game's: a program's are all in its folder.
fn files_of(k: &Known) -> Vec<PathBuf> {
    discs_of(k).iter().flat_map(|d| match d.parent() {
        Some(own) if !d.is_dir() && detect::is_program_name(&file_name(d)) => vec![own.to_path_buf()],
        _ => with_parts(d),
    }).collect()
}

/// Whether this is a copy of a game of the library whose files are there, with the same in each.
fn is_same(ctx: &Ctx, b: &Known, k: &Known) -> bool {
    // (its number and version are those of a changed copy too: only its files can tell)
    let one = |there: &Path, d: &Path| match (there.parent(), d.parent()) {
        _ if d.is_dir() => there.is_dir() && has_all(ctx, there, d),
        (Some(there), Some(own)) if detect::is_program_name(&file_name(d)) => has_all(ctx, there, own),
        (Some(at), Some(own)) => size(there).is_some() && size(there) == size(d) && same_file(ctx, there, d) && with_parts(d).iter().filter(|p| *p != d).all(|p| {
            let its = at.join(p.strip_prefix(own).unwrap_or(p));
            if p.is_dir() { has_all(ctx, &its, p) } else { size(&its).is_some() && size(&its) == size(p) && same_file(ctx, &its, p) }
        }),
        _ => false,
    };
    let there = || b.discs.iter().chain([&b.path]);
    b.title_id == k.title_id && (!k.title_id.is_empty() || b.name == k.name) && b.hash == k.hash && b.version == k.version && discs_of(k).iter().all(|d| there().any(|t| one(t, d)))
}

/// What a game is called. (One that goes by its folder's name has that of the archive: the folder has none yet.)
fn title_of(k: &Known, from: &Path, name: &str) -> String {
    let title = k.name.trim();
    if title.is_empty() || title.contains(&file_name(from)) { wingames::title_from_folder(Path::new(name)) } else { title.to_string() }
}

fn has_ext(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// All files in a folder and those in it.
fn files_in(from: &Path) -> Vec<PathBuf> {
    removal::all_in(from).unwrap_or_default().into_iter().map(|f| from.join(f)).filter(|f| f.symlink_metadata().is_ok_and(|m| m.is_file())).collect()
}

/// The files in a folder that aren't only words and pictures about it.
fn left_in(from: &Path) -> Vec<PathBuf> {
    let text = |f: &Path| f.extension().is_some_and(|e| ["txt", "nfo", "url", "htm", "html", "jpg", "png", "sfv", "md5"].iter().any(|t| e.eq_ignore_ascii_case(t)));
    removal::all_in(from).unwrap_or_default().into_iter().map(|f| from.join(f)).filter(|f| !f.is_dir() && !text(f)).collect()
}

/// Put a folder into another, under this title. One that is there and has the same in it is used, any other stays, and this
/// one gets a number. Whether it is new is said too.
fn settle(ctx: &Ctx, from: &Path, home: &Path, title: &str, name: &str, one: bool, cut: &mut bool) -> Result<(PathBuf, bool), String> {
    std::fs::create_dir_all(home).map_err(|e| archives::plain(&e, home))?;
    // (a link to what was beside it would lead into somebody else's files there)
    *cut |= archives::tidy(from)?;
    let title = match folder_name(title, "") {
        t if t.is_empty() => folder_name(name, "Game"), // not translated: a folder's name
        t => t,
    };
    let taken = gamesdir::is_for_many(title.as_ref()) || [UPDATES, EXTRA].iter().any(|t| title.eq_ignore_ascii_case(t));
    let title = if taken { format!("{title} game") } else { title };
    // (another edition of a game there is called as its archive: "Kites (French)" says more than "Kites (2)")
    let edition = Some(folder_name(name, "")).filter(|n| one && n.len() > title.len() && wingames::title_from_folder(n.as_ref()) == title);
    let there = |t: &String| (1u32..).map(|n| home.join(numbered(t, n))).take_while(|d| d.symlink_metadata().is_ok()).find(|d| same_game(ctx, from, d));
    if let Some(there) = there(&title).or_else(|| there(edition.as_ref()?)) {
        return Ok((there, false));
    }
    if ctx.cancelled() {
        return Err(t!("cancelled").into());
    }
    let title = edition.filter(|_| home.join(&title).symlink_metadata().is_ok()).unwrap_or(title);
    Ok((archives::settle(ctx, from, home, &title, one)?, true))
}

fn numbered(name: &str, n: u32) -> String {
    if n == 1 { name.to_string() } else { format!("{name} ({n})") }
}

/// The folder a game's updates or extra content are in: those of one game are together, whatever each of them calls it.
fn home_of(c: Console, home: &Path, e: &Extra, all: &[Extra], found: &[(Console, Known)], homes: &mut Homes) -> PathBuf {
    homes.entry((home.to_path_buf(), e.game_id().to_lowercase())).or_insert_with(|| {
        let before = c.all_extras().into_iter().filter(|b| b.game_id().eq_ignore_ascii_case(e.game_id()))
            .find_map(|b| Some(home.join(b.path.strip_prefix(home).ok()?.components().next()?)));
        before.unwrap_or_else(|| {
            // (the shortest: others have a language in it, as "Kites [DE]")
            let own = || all.iter().filter(|o| o.game_id() == e.game_id()).map(game_of).min_by_key(|t| (*t == e.game_id(), t.len()));
            let games = c.games();
            let title = games.values().chain(found.iter().filter(|f| f.0 == c).map(|f| &f.1)).filter(|k| !k.name.trim().is_empty()).find(|k| e.is_for(k)).map(|k| k.name.as_str()).or_else(own).unwrap_or(e.game_id());
            home.join(folder_name(title, e.game_id()))
        })
    }).clone()
}

/// What was moved, which goes again unless all of it came through.
struct Moved<'a> {
    new: Vec<PathBuf>,
    base: &'a Path,
}

impl Drop for Moved<'_> {
    fn drop(&mut self) {
        for f in &self.new {
            let _ = if f.is_dir() { std::fs::remove_dir_all(f) } else { std::fs::remove_file(f) };
            // (and the folders made for it, as far as they are empty; never the consoles')
            let _ = f.ancestors().skip(1).take_while(|d| *d != self.base && d.parent() != Some(self.base)).try_for_each(std::fs::remove_dir);
        }
    }
}

/// Move a file or folder, noting it if it is new, and say where it is. Nothing that is there is replaced: the same isn't kept
/// twice, and another one of that name goes beside it.
fn move_to(ctx: &Ctx, file: &Path, folder: &Path, rel: &Path, new: &mut Vec<PathBuf>) -> Result<PathBuf, String> {
    for n in 1u32.. {
        let to = if n == 1 { folder.join(rel) } else { folder.join(n.to_string()).join(rel) };
        if to.symlink_metadata().is_ok() {
            if same(ctx, file, &to) {
                return Ok(to);
            }
            continue;
        }
        if ctx.cancelled() {
            return Err(t!("cancelled").into());
        }
        std::fs::create_dir_all(to.parent().unwrap_or(folder)).map_err(|e| archives::plain(&e, &to))?;
        new.push(to.clone());
        archives::bring(ctx, file, &to)?;
        return Ok(to);
    }
    unreachable!()
}

/// Whether two files, or folders, have the same in them.
fn same(ctx: &Ctx, a: &Path, b: &Path) -> bool {
    alike(ctx, a, b, &|_| false)
}

/// The same for a game's folder: one that is there may have updates and extra content in it since.
fn same_game(ctx: &Ctx, new: &Path, there: &Path) -> bool {
    alike(ctx, new, there, &|f| f.components().next().is_some_and(|c| [UPDATES, EXTRA].iter().any(|k| c.as_os_str() == *k && !new.join(k).exists())))
}

fn alike(ctx: &Ctx, a: &Path, b: &Path, besides: &dyn Fn(&Path) -> bool) -> bool {
    let list = |d: &Path| removal::all_in(d).map(|mut l| { l.retain(|f| !besides(f)); l.sort(); l });
    let kind = |p: &Path| p.symlink_metadata().ok().map(|m| (m.is_dir(), m.is_file(), if m.is_file() { m.len() } else { 0 }));
    let files = match (kind(a), kind(b)) {
        (Some((true, ..)), Some((true, ..))) => {
            let Some(l) = list(a).filter(|l| list(b).as_ref() == Some(l)) else { return false };
            l.into_iter().map(|f| (a.join(&f), b.join(&f))).collect()
        }
        _ => vec![(a.to_path_buf(), b.to_path_buf())],
    };
    // (their sizes first: reading takes its time)
    files.iter().all(|(a, b)| kind(a).is_some_and(|k| k.0 || k.1) && kind(a) == kind(b)) && files.iter().filter(|f| f.0.is_file()).all(|(a, b)| same_file(ctx, a, b))
}

fn same_file(ctx: &Ctx, a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(mut a), Ok(mut b)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let (mut x, mut y) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        // (what asked ends then too)
        if ctx.cancelled() {
            return false;
        }
        let Ok(n) = a.read(&mut x) else { return false };
        if n == 0 {
            return true;
        }
        if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
            return false;
        }
    }
}

/// The game's name; many say it only in their own ("Kites Title Update #3").
fn game_of(e: &Extra) -> &str {
    if !e.game.trim().is_empty() {
        return e.game_title();
    }
    let lower = e.name.to_ascii_lowercase();
    lower.find("title update").map(|at| e.name[..at].trim_matches(|c: char| " -:(".contains(c))).filter(|n| !n.is_empty()).unwrap_or(e.game_id())
}

/// A title as a folder's name, on any disk.
fn folder_name(title: &str, id: &str) -> String {
    let name: String = title.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).take(80).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.trim_matches(|c: char| c == '.' || c == ' ');
    if name.is_empty() { id.to_string() } else { name.to_string() }
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_as_folders() {
        assert_eq!(["Kites: The \"Game\"?", "../..", " A/B\\C ", "Zoë's 風", "", "..."].map(|t| folder_name(t, "4D530001")),
                   ["Kites The Game", "4D530001", "A B C", "Zoë's 風", "4D530001", "4D530001"]);
    }

    #[test]
    fn titles_from_names() {
        let of = |game: &str, name: &str| game_of(&Extra { game: game.into(), name: name.into(), title_id: "4D530001".into(), ..Default::default() }).to_string();
        assert_eq!([of("Kites", "x"), of("", "Kites II - Title Update #3"), of("", "Title Update 1"), of("", "Kites 3")], ["Kites", "Kites II", "4D530001", "4D530001"]);
    }

    #[test]
    fn nothing_there_is_replaced() {
        let d = std::env::temp_dir().join(format!("pogue-updates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let put = |what: &str| {
            std::fs::write(d.join("new"), what).unwrap();
            move_to(&Ctx::quiet(), &d.join("new"), &d.join("Kites"), Path::new("TU 1/a"), &mut Vec::new()).unwrap();
        };
        ["one", "two", "one", "two"].iter().for_each(|w| put(w));
        let read = |f: &str| std::fs::read_to_string(d.join("Kites").join(f)).unwrap();
        assert_eq!((read("TU 1/a"), read("2/TU 1/a"), d.join("Kites/3").exists()), ("one".into(), "two".into(), false));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn updates_into_their_games_own_folder() {
        let d = std::env::temp_dir().join(format!("pogue-into-game-{}", std::process::id())).canonicalize().unwrap_or_else(|_| {
            let d = std::env::temp_dir().join(format!("pogue-into-game-{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            d.canonicalize().unwrap()
        });
        let games = d.join("Games");
        let put = |p: &str| {
            let p = games.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "x").unwrap();
            p
        };
        let roots = vec![games.clone()];
        let game = |c: Console, path: &str| (c, Known { path: put(path), title_id: "4D530001".into(), ..Default::default() });
        let come = |c: Console, name: &str| {
            let home = games.join("Xbox 360/Updates");
            let at = put(&format!("Xbox 360/Updates/{name}"));
            Come { console: c, home, at, extra: Extra { title_id: "4D530001".into(), kind: "update".into(), ..Default::default() }, new: true }
        };
        let ctx = Ctx::quiet();

        // with its game, in a folder of the game's own
        let library = [game(Console::Xbox360, "Xbox 360/Kites/default.xex")];
        let to = into_game(&ctx, &come(Console::Xbox360, "Kites/TU 1"), &roots, &library).unwrap();
        assert_eq!(to, games.join("Xbox 360/Kites/Updates/TU 1"));
        assert!(to.is_file() && !games.join("Xbox 360/Updates/Kites/TU 1").exists());
        // the same again isn't kept twice
        let again = come(Console::Xbox360, "Kites/TU 1");
        assert_eq!(into_game(&ctx, &again, &roots, &library).unwrap(), to);
        assert!(!again.at.exists());

        // without its game: stays
        let alone = come(Console::Xbox360, "Boats/TU 1");
        assert_eq!(into_game(&ctx, &alone, &roots, &[]), None);
        assert!(alone.at.is_file());
        // one that was there before this archive stays too
        let old = Come { new: false, ..come(Console::Xbox360, "Kites/TU 2") };
        assert_eq!(into_game(&ctx, &old, &roots, &library), None);

        // a game that is one file directly in its console's folder has no folder of its own
        let loose = [game(Console::Xbox360, "Xbox 360/Loose.iso")];
        assert_eq!(own_folder(Console::Xbox360, &loose[0].1, &roots, &loose), None);
        // nor one that shares its folder with another game
        let two = [game(Console::Xbox360, "Xbox 360/Two/a.iso"), (Console::Xbox360, Known { path: put("Xbox 360/Two/b.iso"), title_id: "4D530002".into(), ..Default::default() })];
        assert_eq!(own_folder(Console::Xbox360, &two[0].1, &roots, &two), None);
        // runners that list nothing in a game's folder
        for (c, path) in [(Console::Xbox, "Xbox/Kites/default.xbe"), (Console::Psp, "PSP/Kites/PSP_GAME/SYSDIR/EBOOT.PBP")] {
            let g = game(c, path);
            assert_eq!(own_folder(c, &g.1, &roots, std::slice::from_ref(&g)), None, "{path}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_game_with_updates_in_it_is_still_the_same_game() {
        let d = std::env::temp_dir().join(format!("pogue-same-game-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for f in ["new/a", "there/a", "there/Updates/TU 1", "there/DLC/x"] {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), "x").unwrap();
        }
        assert!(same_game(&Ctx::quiet(), &d.join("new"), &d.join("there")));
        assert!(!same(&Ctx::quiet(), &d.join("new"), &d.join("there")));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
