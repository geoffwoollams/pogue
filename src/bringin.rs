//! What is given to Pogue by hand goes into the folder of games, if the player wants it there. Here is what goes with a game
//! (its file and all that belongs to it, or its folder), where to, and what is to be changed in the library for one that was
//! in it already. Whatever isn't surely the game's own stays where it is, and so does whatever something else goes by: a
//! game of a Wine prefix's or another launcher's.
use crate::consoles::{detect, Console, Known};
use crate::settings::Settings;
use crate::transfer::{self, Done, What};
use crate::{gamesdir, removal, uwp, wingames};
use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// What the player wants done.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum How {
    #[default]
    Ask,
    Move,
    Copy,
    Keep,
}

/// What is known of what was given.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hint {
    /// A console's game (also a Linux game, a classic adventure, a Flash game): a file or a folder.
    Console(Console),
    /// The program of a DOS or Windows game that runs as it is.
    Program,
    /// The folder of a DOS or Windows game that runs as it is.
    Folder,
    /// An unpacked Store package.
    Store,
}

/// Something that can go into the folder of games.
#[derive(Clone, Debug)]
pub struct Item {
    pub given: PathBuf,
    pub what: What,
    /// The folder of the folder of games it goes into, and its own in that.
    pub into: PathBuf,
    pub name: String,
    pub size: u64,
    pub same_disk: bool,
    /// The originals can be deleted.
    pub can_move: bool,
    pub free: u64,
}

/// What must be free beyond what is copied.
const SPARE: u64 = 64 << 20;

impl Item {
    fn fits(&self) -> bool {
        self.size.saturating_add(SPARE) <= self.free
    }

    pub fn can(&self, how: How) -> bool {
        match how {
            How::Ask => false,
            How::Move => self.can_move && (self.same_disk || self.fits()),
            How::Copy => self.fits(),
            How::Keep => true,
        }
    }

    /// What is offered first: on the same disk a move, which takes no room and no time.
    pub fn first(&self) -> How {
        match self {
            i if i.same_disk && i.can(How::Move) => How::Move,
            i if i.can(How::Copy) => How::Copy,
            _ => How::Keep,
        }
    }
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// A path without links on the way to it, as far as it is still there: one that has been moved is still found by its old name.
pub fn canon(p: &Path) -> PathBuf {
    p.ancestors().find_map(|a| Some(std::fs::canonicalize(a).ok()?.join(p.strip_prefix(a).ok()?)))
        .map_or_else(|| p.to_path_buf(), |c| c.components().collect())
}

/// Whether what would go is a link itself, or is reached through one below its base: it wouldn't arrive.
fn linked(what: &What) -> bool {
    match what {
        What::Folder(d) => d.is_symlink(),
        What::Files { base, files } => files.iter().any(|f| f.ancestors().take_while(|a| *a != base.as_path()).any(Path::is_symlink)),
    }
}

/// Whether something stays where it is without a question.
pub fn stays(p: &Path) -> bool {
    let p = real(p);
    let s = Settings::load();
    gamesdir::all_of(&s).into_iter().chain(s.library_folders.iter().cloned()).any(|d| p.starts_with(real(&d)))
        // (a prefix of Wine's: what is in it may be known to its registry)
        || p.ancestors().any(|a| a.file_name().is_some_and(|n| n == "drive_c") || a.join("system.reg").is_file())
        || p.components().any(|c| c.as_os_str().eq_ignore_ascii_case("steamapps"))
        || removal::of_another_launcher(&p)
}

/// A name without what says which of a game's discs it is: "Kites (Disc 2)" is "Kites".
fn without_disc(stem: &str) -> Option<String> {
    let l = stem.to_ascii_lowercase();
    for word in ["disc", "disk", "cd", "dvd", "side"] {
        let Some(at) = l.rfind(word) else { continue };
        let after = l[at + word.len()..].trim_start_matches([' ', '_', '-']);
        let digits = after.chars().take_while(|c| c.is_ascii_digit()).count();
        let n = if digits > 0 { digits } else { usize::from(after.len() == 1 || after[1.min(after.len())..].starts_with([')', ']', ' '])) };
        if n == 0 || (at > 0 && l.as_bytes()[at - 1].is_ascii_alphanumeric()) {
            continue;
        }
        let head = stem[..at].trim_end_matches(['(', '[', ' ', '_', '-']);
        let tail = after[n..].trim_start_matches([')', ']']);
        return Some(format!("{head}{}", &stem[stem.len() - tail.len()..]).trim().to_string());
    }
    None
}

/// Whether a list of discs or tracks names anything by its whole path, which would not go with it.
fn names_whole_paths(list: &Path) -> bool {
    removal::listed(list, 1).is_empty() && !detect::parts(list).0.is_empty() || std::fs::read_to_string(list).is_ok_and(|t| {
        t.lines().any(|l| {
            let l = l.trim().trim_start_matches("FILE ").trim_start_matches('"');
            l.starts_with('/') || l.starts_with('\\') || l.as_bytes().get(1..3).is_some_and(|b| b == b":\\" || b == b":/")
        })
    })
}

/// A disc's or a ROM's file with all that belongs to it: its tracks, and every disc of the game. None: not all of it is beside
/// it or below it, or some isn't there.
fn with_parts(file: &Path) -> Option<Vec<PathBuf>> {
    let dir = file.parent()?;
    let ext = |p: &Path| p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let beside: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    let mut main = file.to_path_buf();
    // (a track that was given: its list is the game)
    if ["bin", "img", "raw", "wav", "iso", "sub", "mdf"].contains(&ext(file).as_str()) {
        let lists = ["cue", "gdi", "mds", "ccd", "m3u"];
        if let Some(l) = beside.iter().find(|p| lists.contains(&ext(p).as_str()) && removal::listed(p, 1).iter().any(|t| t == file)) {
            main = l.clone();
        }
    }
    let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let mut mains = vec![main.clone()];
    // (every disc: those that are named alike but for their number)
    if ext(&main) != "m3u" {
        if let Some(name) = without_disc(&stem(&main)) {
            mains.extend(beside.iter().filter(|p| **p != main && ext(p) == ext(&main) && without_disc(&stem(p)).is_some_and(|n| n.eq_ignore_ascii_case(&name))).cloned());
        }
        // (a list of the discs, named like them)
        let name = without_disc(&stem(&main)).unwrap_or_else(|| stem(&main));
        if let Some(l) = beside.iter().find(|p| ext(p) == "m3u" && stem(p).eq_ignore_ascii_case(&name) && removal::listed(p, 1).contains(&main)) {
            mains.insert(0, l.clone());
        }
    }
    let mut all = BTreeSet::new();
    for m in &mains {
        all.insert(m.clone());
        let mut lists = vec![m.clone()];
        while let Some(l) = lists.pop() {
            let (parts, missing) = detect::parts(&l);
            if missing || removal::is_list(&l) && names_whole_paths(&l) {
                return None;
            }
            for p in parts.into_iter().chain(removal::listed(&l, 1)) {
                if all.insert(p.clone()) {
                    lists.push(p);
                }
            }
        }
        // (a disc's protection data or its key, beside it)
        all.extend(beside.iter().filter(|p| ["sbi", "sub", "dkey", "key"].contains(&ext(p).as_str()) && stem(p).eq_ignore_ascii_case(&stem(m))).cloned());
    }
    all.iter().all(|p| p.starts_with(dir) && !p.components().any(|c| c == std::path::Component::ParentDir) && p.is_file()).then(|| all.into_iter().collect())
}

/// Whether a folder is one game's of a console's: its program is in it, or the only disc in it.
fn is_one_games(dir: &Path) -> bool {
    let has = |n: &str| dir.join(n).is_file();
    if has("default.xex") || has("default.xbe") || has("EBOOT.PBP") || ["PS3_GAME", "PSP_GAME"].iter().any(|n| dir.join(n).is_dir())
        || detect::one(dir) == detect::Seen::Games(vec![Console::Ps3]) {
        return true;
    }
    let files: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    let discs: Vec<&PathBuf> = files.iter().filter(|p| removal::kind(p) == removal::Kind::Disc).collect();
    let Some(first) = discs.first() else { return false };
    let Some(parts) = with_parts(first) else { return false };
    discs.iter().all(|d| parts.contains(d)) && !files.iter().any(|f| removal::kind(f) == removal::Kind::Program)
}

/// What goes, the folder's name in the folder of games, and the console's or kind's folder.
fn unit(given: &Path, hint: Hint) -> Option<(What, String, &'static str)> {
    let name_of = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
    let own_folder = |d: &Path| (!removal::is_shared_folder(d)).then(|| d.to_path_buf());
    let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    match hint {
        Hint::Program => {
            let folder = removal::games_own_folder(&wingames::title_from_exe(given), given)?;
            let kind = wingames::GameKind::of(given);
            Some((What::Folder(folder.clone()), wingames::title_from_folder(&folder), gamesdir::of_windows(kind)))
        }
        Hint::Folder => {
            let folder = own_folder(given)?;
            // (documents or photos among it: more than a game is kept there)
            if removal::holds_personal(&folder) {
                return None;
            }
            let programs = wingames::programs_in(&folder);
            let kind = programs.first().map_or(wingames::GameKind::Windows, |p| wingames::GameKind::of(p));
            Some((What::Folder(folder.clone()), wingames::title_from_folder(&folder), gamesdir::of_windows(kind)))
        }
        Hint::Store => {
            let folder = own_folder(given)?;
            let name = crate::store_games::look(&folder).map_or_else(|| name_of(&folder), |g| g.info.display_name);
            Some((What::Folder(folder), name, gamesdir::STORE))
        }
        Hint::Console(c) => {
            let is_program = |p: &Path| detect::is_program_name(&name_of(p)) || name_of(p).eq_ignore_ascii_case("EBOOT.PBP");
            if given.is_dir() {
                let folder = own_folder(given)?;
                let loose = matches!(c, Console::Linux | Console::Adventure);
                // (documents or photos among it: more than a game is kept there)
                if loose && removal::holds_personal(&folder) || !loose && !is_one_games(&folder) {
                    return None;
                }
                let file = std::fs::read_dir(&folder).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string())
                    .find(|f| removal::kind(Path::new(f)) == removal::Kind::Disc || detect::is_program_name(f)).unwrap_or_default();
                let system = system_of(&folder.join(&file));
                return Some((What::Folder(folder.clone()), name_of(&folder), gamesdir::of_console(c, &system, &file).unwrap_or(gamesdir::UNKNOWN)));
            }
            if is_program(given) {
                return unit(given.parent()?, hint);
            }
            // (a Linux game's launcher: its whole folder, if that is surely its own; an AppImage is all of itself)
            if c == Console::Linux && !given.extension().is_some_and(|e| e.eq_ignore_ascii_case("appimage")) {
                let folder = removal::games_own_folder(&stem(given), given)?;
                return Some((What::Folder(folder.clone()), name_of(&folder), gamesdir::LINUX));
            }
            let files = with_parts(given)?;
            // (an Xbox 360 package's data is in a folder beside it, and a Flash or Shockwave game may load anything in its folder:
            // what goes with those can't be told, so they stay)
            let data = |f: &PathBuf| {
                let mut d = f.clone().into_os_string();
                d.push(".data");
                Path::new(&d).is_dir()
            };
            let more = || std::fs::read_dir(given.parent()?).ok().map(|r| r.flatten().any(|e| !files.contains(&e.path())));
            if files.iter().any(data) || c == Console::Flash && more() != Some(false) {
                return None;
            }
            let name = without_disc(&stem(given)).unwrap_or_else(|| stem(given));
            let folder = gamesdir::of_console(c, &system_of(given), &name_of(given)).unwrap_or(gamesdir::UNKNOWN);
            Some((What::Files { base: given.parent()?.to_path_buf(), files }, name, folder))
        }
    }
}

/// What a disc of Nintendo's says it was made for.
fn system_of(file: &Path) -> String {
    detect::system_of(file).map(|s| s.key().to_string()).unwrap_or_default()
}

/// What to ask about for something given; None: it stays where it is, and there is nothing to ask. Looks at files, so not on
/// the window's thread.
pub fn plan(given: &Path, hint: Hint) -> Option<Item> {
    let settings = Settings::load();
    let games = settings.games_dir();
    if !given.exists() || given.is_symlink() || stays(given) || gamesdir::ready(&games).is_err() {
        return None;
    }
    let (what, name, folder) = unit(given, hint)?;
    if linked(&what) {
        return None;
    }
    // (by their real names from now on, which the library's paths are compared with)
    let what = match what {
        What::Folder(d) => What::Folder(canon(&d)),
        What::Files { base, files } => {
            let to = canon(&base);
            let files = files.iter().map(|f| f.strip_prefix(&base).map_or_else(|_| canon(f), |r| to.join(r))).collect();
            What::Files { base: to, files }
        }
    };
    if stays(what.base()) && matches!(what, What::Folder(_)) || real(&games).starts_with(real(what.base())) && matches!(what, What::Folder(_)) {
        return None;
    }
    let into = gamesdir::place(&games, Some(folder));
    let existing = into.ancestors().find(|a| a.is_dir())?.to_path_buf();
    let dev = |p: &Path| p.metadata().map(|m| m.dev()).ok();
    let same_disk = dev(what.base()) == dev(&existing);
    #[cfg(feature = "dev")]
    let mine = !crate::dev::only_read(what.base());
    #[cfg(not(feature = "dev"))]
    let mine = true;
    let size = what.size();
    let can_move = mine && what.can_delete();
    Some(Item { given: given.to_path_buf(), name: transfer::name_for(&name), into, size, same_disk, can_move, free: crate::bundle::free_space(&existing).unwrap_or(0), what })
}

/// The name of a game that is running from what is to go.
pub fn in_use(what: &What) -> Option<String> {
    let inside = |p: &Path| {
        let p = canon(p);
        match what {
            What::Folder(d) => p.starts_with(d),
            What::Files { files, .. } => files.iter().any(|f| *f == p),
        }
    };
    let running = |key: &str| crate::play::alive_pid(key).is_some();
    if let Some(g) = wingames::load_all().into_iter().find(|g| inside(&g.exe) && running(&format!("win:{}", g.id))) {
        return Some(g.title);
    }
    for c in Console::ALL {
        if let Some((_, k)) = c.games().into_iter().find(|(id, k)| inside(&k.path) && running(&format!("{}:{id}", c.source().key()))) {
            return Some(k.name);
        }
    }
    let d = match what {
        What::Folder(d) => d,
        What::Files { .. } => return None,
    };
    let mut m = crate::procs::Matcher::default();
    m.folder(d, None, &crate::paths::home());
    (!m.find(&crate::procs::scan()).is_empty()).then(|| d.file_name().unwrap_or_default().to_string_lossy().to_string())
}

/// Where something the library knew by its old place is now.
pub fn now_at<'a>(done: &'a [(What, Done)]) -> impl Fn(&Path) -> Option<PathBuf> + 'a {
    move |old: &Path| {
        let old = &canon(old);
        done.iter().find_map(|(w, d)| match w {
            What::Folder(_) => d.now(w, old),
            What::Files { files, .. } => files.iter().any(|f| f == old).then(|| d.now(w, old)).flatten(),
        })
    }
}

/// A game already in the library from its old place keeps its entry, and with it its saves, settings and play time.
pub fn relink(done: &[(What, Done)]) -> Result<(), String> {
    let now = now_at(done);
    let change = |p: &mut PathBuf| match now(p) {
        Some(to) => {
            *p = to;
            true
        }
        None => false,
    };
    let mut wrong = Vec::new();
    for mut g in wingames::as_written(wingames::load_all) {
        let mut changed = change(&mut g.exe) | change(&mut g.prefix) | g.workdir.as_mut().is_some_and(&change);
        let discs: Vec<String> = g.cd_image.split(';').map(|d| now(Path::new(d)).map_or_else(|| d.to_string(), |p| p.display().to_string())).collect();
        changed |= discs.join(";") != g.cd_image;
        g.cd_image = discs.join(";");
        if let Some(os) = g.os.as_mut() {
            changed |= change(&mut os.disk);
        }
        if changed {
            wrong.extend(g.save().err());
        }
    }
    for c in Console::ALL {
        let touched = |k: &Known| [&k.path].into_iter().chain(&k.discs).chain(k.within.iter()).any(|p| now(p).is_some());
        for (id, _) in c.games().into_iter().filter(|(_, k)| touched(k)) {
            wrong.extend(c.change(&id, |k| {
                change(&mut k.path);
                k.discs.iter_mut().for_each(|d| {
                    change(d);
                });
                if let Some(w) = k.within.as_mut() {
                    change(w);
                }
            }).err());
        }
        if !c.all_extras().is_empty() {
            wrong.extend(c.moved(&now).err());
        }
    }
    relink_store(&change, &mut wrong);
    if wrong.is_empty() { Ok(()) } else { Err(wrong.join("\n")) }
}

/// A Store app that is played from where its package was unpacked: its records, and the links to the files.
fn relink_store(change: &dyn Fn(&mut PathBuf) -> bool, wrong: &mut Vec<String>) {
    let mut homes = vec![uwp::Data::main()];
    for name in std::fs::read_dir(crate::paths::versions_home()).into_iter().flatten().flatten() {
        homes.extend(std::fs::read_dir(name.path()).into_iter().flatten().flatten().map(|slot| uwp::Data::home(&slot.path())));
    }
    for d in homes {
        for name in d.list() {
            let Some(mut s) = d.read_source(&name) else { continue };
            if change(&mut s.pkg_dir) {
                wrong.extend(d.write_source(&name, &s).err());
                relink_within(&d.app_dir(&name), change);
            }
        }
        for slot in std::fs::read_dir(d.versions()).into_iter().flatten().flatten().flat_map(|n| std::fs::read_dir(n.path()).into_iter().flatten().flatten()) {
            let file = slot.path().join("source");
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            let mut dir = PathBuf::from(text.lines().next().unwrap_or_default());
            if change(&mut dir) {
                let rest: String = text.lines().skip(1).map(|l| format!("{l}\n")).collect();
                wrong.extend(crate::util::write_atomic(&file, format!("{}\n{rest}", dir.display()).as_bytes()).err().map(|e| e.to_string()));
            }
        }
    }
}

/// Point the links in an app's folder at where its files are now.
fn relink_within(dir: &Path, change: &dyn Fn(&mut PathBuf) -> bool) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if let Ok(mut to) = std::fs::read_link(&p) {
            if change(&mut to) && std::fs::remove_file(&p).is_ok() {
                let _ = std::os::unix::fs::symlink(&to, &p);
            }
        } else if p.is_dir() {
            relink_within(&p, change);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of a test's own with these files in it.
    fn made(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pogue-bringin-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        for (f, text) in files {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), text).unwrap();
        }
        d
    }

    fn files_of(what: &What) -> Vec<String> {
        let What::Files { files, base } = what else { panic!("{what:?}") };
        files.iter().map(|f| f.strip_prefix(base).unwrap().to_string_lossy().to_string()).collect()
    }

    #[test]
    fn a_disc_goes_with_its_tracks_and_every_other_disc() {
        let cue = |n: &str| format!("FILE \"{n}.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n");
        let (one, two) = (cue("Kites (Disc 1)"), cue("Kites (Disc 2)"));
        let d = made("discs", &[("Kites (Disc 1).cue", &one), ("Kites (Disc 1).bin", "a"), ("Kites (Disc 1).sbi", "s"), ("Kites (Disc 2).cue", &two),
                                ("Kites (Disc 2).bin", "b"), ("Boats.cue", "FILE \"Boats.bin\" BINARY\n"), ("Boats.bin", "c"), ("notes.txt", "n")]);
        let all = ["Kites (Disc 1).bin", "Kites (Disc 1).cue", "Kites (Disc 1).sbi", "Kites (Disc 2).bin", "Kites (Disc 2).cue"];
        // (a track that was given stands for its game too)
        for given in ["Kites (Disc 1).cue", "Kites (Disc 1).bin"] {
            let (what, name, _) = unit(&d.join(given), Hint::Console(Console::Psx)).unwrap();
            assert_eq!((name.as_str(), files_of(&what)), ("Kites", all.map(String::from).to_vec()), "{given}");
        }
        // a track that isn't there, or a list that names a whole path: what belongs to it can't be told
        std::fs::remove_file(d.join("Boats.bin")).unwrap();
        assert!(unit(&d.join("Boats.cue"), Hint::Console(Console::Psx)).is_none());
        std::fs::write(d.join("Boats.cue"), "FILE \"/somewhere/Boats.bin\" BINARY\n").unwrap();
        assert!(unit(&d.join("Boats.cue"), Hint::Console(Console::Psx)).is_none());
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(["Kites (Disc 2)", "Kites CD1", "Kites - Side B", "Kites", "Discus"].map(without_disc),
                   [Some("Kites".into()), Some("Kites".into()), Some("Kites".into()), None, None]);
    }

    #[test]
    fn one_file_and_a_games_folder() {
        let d = made("kinds", &[("loose/Paper.AppImage", "x"), ("flash/Paper.swf", "x"), ("loose/photo.jpg", "x"), ("games/Lagoon/default.xex", "x"),
                                ("games/Lagoon/data/a", "x"), ("games/Meadow/Meadow.exe", "x"), ("games/Meadow/engine.dll", "x")]);
        // what is surely one file goes as that file, wherever it lies
        for (given, c) in [("loose/Paper.AppImage", Console::Linux), ("flash/Paper.swf", Console::Flash)] {
            let (what, name, _) = unit(&d.join(given), Hint::Console(c)).unwrap();
            assert_eq!((name.as_str(), files_of(&what).len()), ("Paper", 1), "{given}");
        }
        // a program stands for the folder it is the program of
        let (what, name, _) = unit(&d.join("games/Lagoon/default.xex"), Hint::Console(Console::Xbox360)).unwrap();
        assert_eq!((name.as_str(), what), ("Lagoon", What::Folder(d.join("games/Lagoon"))));
        let (what, name, folder) = unit(&d.join("games/Meadow/Meadow.exe"), Hint::Program).unwrap();
        assert_eq!((name.as_str(), folder, what), ("Meadow", gamesdir::WINDOWS, What::Folder(d.join("games/Meadow"))));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_cant_be_told_to_go_along_keeps_the_game_where_it_is() {
        let d = made("along", &[("x/Kites", "x"), ("x/Kites.data/d0", "x"), ("f/game.swf", "x"), ("f/level.swf", "x"), ("p/Boats.iso", "x"), ("p/Boats.dkey", "k"),
                                ("m/Paper.AppImage", "x"), ("m/letter.docx", "x"), ("m/disc.iso", "x"), ("l/real.iso", "x")]);
        assert!(unit(&d.join("x/Kites"), Hint::Console(Console::Xbox360)).is_none());
        assert!(unit(&d.join("f/game.swf"), Hint::Console(Console::Flash)).is_none());
        assert!(unit(&d.join("m"), Hint::Console(Console::Linux)).is_none());
        let (what, ..) = unit(&d.join("p/Boats.iso"), Hint::Console(Console::Ps3)).unwrap();
        assert_eq!(files_of(&what), ["Boats.dkey", "Boats.iso"]);
        std::os::unix::fs::symlink("real.iso", d.join("l/link.iso")).unwrap();
        std::os::unix::fs::symlink(d.join("p"), d.join("also")).unwrap();
        assert!(linked(&What::Folder(d.join("also"))) && linked(&What::Files { base: d.join("l"), files: vec![d.join("l/link.iso")] }));
        assert!(!linked(&What::Files { base: d.join("l"), files: vec![d.join("l/real.iso")] }));
        // a path through a link is the same place, also once what was there has gone
        assert_eq!(canon(&d.join("also/Boats.iso")), d.join("p/Boats.iso"));
        assert_eq!(canon(&d.join("also/gone/file")), d.join("p/gone/file"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_program_among_other_things_is_only_kept() {
        let d = made("among", &[("stuff/Tool.exe", "x"), ("stuff/holiday/IMG_0001.jpg", "x"), ("stuff/letter.docx", "x"),
                                ("mine/Kites/Kites.exe", "x"), ("mine/Kites/tax.xlsx", "x"), ("Downloads/Kites.exe", "x")]);
        for (given, hint) in [("stuff/Tool.exe", Hint::Program), ("mine/Kites", Hint::Folder), ("Downloads/Kites.exe", Hint::Program)] {
            assert!(unit(&d.join(given), hint).is_none(), "{given}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_something_else_goes_by_stays() {
        let d = made("stays", &[("prefix/drive_c/Kites/Kites.exe", "x"), ("wine/system.reg", "x"), ("wine/games/Kites.exe", "x"),
                                ("library/steamapps/common/Kites/Kites.exe", "x"), ("free/Kites/Kites.exe", "x")]);
        for p in ["prefix/drive_c/Kites/Kites.exe", "wine/games/Kites.exe", "library/steamapps/common/Kites/Kites.exe"] {
            assert!(stays(&d.join(p)), "{p}");
        }
        assert!(!stays(&d.join("free/Kites/Kites.exe")));
        // and what is in the folder of games already
        let games = Settings::load().games_dir();
        assert!(stays(&games.join("Windows/Kites")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_is_offered_first() {
        let item = |same_disk, can_move, free| Item { given: "/a".into(), what: What::Folder("/a".into()), into: "/b".into(), name: "a".into(), size: 1 << 30,
                                                      same_disk, can_move, free };
        let (room, none) = (1 << 40, 1 << 20);
        assert_eq!(item(true, true, room).first(), How::Move);
        // another disk: a copy first
        assert_eq!(item(false, true, room).first(), How::Copy);
        // what can't be deleted isn't moved
        assert!(!item(true, false, room).can(How::Move) && item(true, false, room).first() == How::Copy);
        // no room: only kept, but a move on one disk takes none
        assert_eq!(item(false, true, none).first(), How::Keep);
        assert!(!item(false, true, none).can(How::Move) && item(true, true, none).can(How::Move));
    }

    #[test]
    fn what_the_library_had_goes_by_its_new_place() {
        let folder = (What::Folder("/old/Kites".into()), Done { folder: "/new/Kites".into(), left: Vec::new(), moved: true });
        let files = (What::Files { base: "/old".into(), files: vec!["/old/a.cue".into(), "/old/a.bin".into()] },
                     Done { folder: "/new/a".into(), left: Vec::new(), moved: false });
        let done = [folder, files];
        let now = now_at(&done);
        assert_eq!(now(Path::new("/old/Kites/bin/k.exe")), Some("/new/Kites/bin/k.exe".into()));
        assert_eq!(now(Path::new("/old/a.bin")), Some("/new/a/a.bin".into()));
        assert_eq!(now(Path::new("/old/other.bin")), None);
    }
}
