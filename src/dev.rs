//! PogueDev, the build with the feature `dev`: Pogue beside the Pogue people play with, to try things out in. It has folders, a
//! socket, a menu entry and an icon of its own (paths.rs says which), and never reads or writes the regular Pogue's, except to
//! copy a game from it, which is done where nothing can be written (copy.rs).
//!
//! Everything it starts gets folders of its own too: the XDG variables of this process, which they all inherit, name them.
//! What belongs to the desktop (other launchers, the file manager) is started with the desktop's (`desktop_env`).
pub mod builds;
pub mod copy;
pub mod rehearsal;
pub mod state;

use crate::{icon, paths, util};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// The commit and the date of this build, which scripts/build.sh gives.
pub fn build() -> String {
    static B: OnceLock<String> = OnceLock::new();
    B.get_or_init(|| option_env!("POGUE_DEV_BUILD").filter(|b| !b.is_empty()).map(str::to_string).unwrap_or_else(|| {
        let made = std::env::current_exe().and_then(|e| e.metadata()).map(|m| m.mtime()).unwrap_or(0);
        format!("no commit, {}", builds::date(made))
    })).clone()
}

/// The desktop's own folders, for each variable that names another one here.
const XDG: [(&str, &str); 4] = [("XDG_DATA_HOME", ".local/share"), ("XDG_CONFIG_HOME", ".config"), ("XDG_CACHE_HOME", ".cache"), ("XDG_STATE_HOME", ".local/state")];
fn was(var: &str) -> String {
    format!("POGUE_DEV_WAS_{var}")
}

/// What says that a folder is PogueDev's: only it makes one, in a folder that was new.
pub const MARK: &str = ".pogue-dev";

/// First of all, while there is one thread: from here on this process and all it starts use PogueDev's folders.
pub fn enter() {
    let (data, config, cache) = (paths::data_home(), paths::config_home(), paths::cache_home());
    let state = data.join("state");
    for ((var, _), own) in XDG.iter().zip([&data, &config, &cache, &state]) {
        // (one that PogueDev started has them already)
        if std::env::var_os(was(var)).is_none() {
            std::env::set_var(was(var), std::env::var_os(var).unwrap_or_default());
        }
        std::env::set_var(var, own);
    }
    // what somebody set for the regular one's programs leads to its files
    let mine = |v: &std::ffi::OsStr| [&data, &config, &cache].iter().any(|d| Path::new(v).starts_with(d));
    let runners = crate::consoles::Console::ALL.into_iter().map(|c| c.runner().data_var());
    for var in ["UWP_DATA_DIR", "UWP_PREFIX", "UWP_LOGS", "WINEPREFIX", "WAYDROID_POGUE_HOME"].into_iter().chain(runners) {
        if std::env::var_os(var).is_some_and(|v| !mine(&v)) {
            std::env::remove_var(var);
        }
    }
    if std::env::var_os("WAYDROID_POGUE_HOME").is_none() {
        std::env::set_var("WAYDROID_POGUE_HOME", android_home());
    }
    // (wine-pogue looks for these in the home folder)
    for (var, dir) in [("WINE_UWP_STEAM_DIR", "steam"), ("WINE_UWP_GFWL_DIR", "gfwl"), ("WINE_UWP_GOG_DIR", "gog")] {
        std::env::set_var(var, data.join("wine-pogue").join(dir));
    }
}

/// Make the folders, for all but the commands that only say something.
pub fn make_folders() {
    for dir in [paths::data_home(), paths::config_home(), paths::cache_home()] {
        mark(&dir);
    }
    mark_games(&paths::default_games_dir());
    // Wine and wine-pogue take the player's Documents, Desktop and so on from this list
    let data = paths::data_home();
    let mut dirs = String::new();
    for name in ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos", "Templates", "PublicShare"] {
        let dir = data.join("home").join(name);
        let _ = std::fs::create_dir_all(&dir);
        dirs += &format!("XDG_{}_DIR=\"{}\"\n", name.to_uppercase(), dir.display());
    }
    let _ = util::write_if_changed(&paths::config_home().join("user-dirs.dirs"), dirs.as_bytes());
}

/// Make a folder PogueDev's, if it is new or empty.
pub fn mark(dir: &Path) {
    let empty = std::fs::read_dir(dir).map(|mut d| d.next().is_none()).unwrap_or(true);
    if empty && std::fs::create_dir_all(dir).is_ok() {
        let _ = std::fs::write(dir.join(MARK), paths::ID);
    }
}

/// The folder of games, which a Pogue that looks through a folder around it passes over.
fn mark_games(dir: &Path) {
    mark(dir);
    if is_marked(dir) && !dir.join(crate::gamesdir::PASSED_OVER).exists() {
        let _ = std::fs::write(dir.join(crate::gamesdir::PASSED_OVER), "");
    }
}

fn is_marked(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(MARK)).is_ok_and(|t| t == paths::ID)
}

/// Android's own files, whose path may have neither a comma nor a colon in it.
pub fn android_home() -> PathBuf {
    paths::data_home().join("waydroid-pogue")
}

/// For a program of the desktop's: the folders it has.
pub fn desktop_env(cmd: &mut Command) {
    for (var, _) in XDG {
        if let Some(v) = std::env::var_os(was(var)) {
            if v.is_empty() { cmd.env_remove(var) } else { cmd.env(var, v) };
        }
        cmd.env_remove(was(var));
    }
    for var in ["WAYDROID_POGUE_HOME", "WINE_UWP_STEAM_DIR", "WINE_UWP_GFWL_DIR", "WINE_UWP_GOG_DIR"] {
        cmd.env_remove(var);
    }
}

// ------------------------------------------------------------------------------------------------------------- choices

/// What was chosen for PogueDev itself. It stays when everything else is started over.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Choices {
    /// The folder with the runners' repositories, whose builds are used.
    pub sources: Option<PathBuf>,
    /// The runners that are to be the released ones all the same, by their consoles' keys ("wine", "android").
    pub released: BTreeSet<String>,
    /// It finds other Pogues on the network, and they find it.
    pub network: bool,
    /// Folders with games that are only read. They are library folders from the first start on.
    pub test_games: Vec<PathBuf>,
    pub rehearsal: Option<rehearsal::Rehearsal>,
}

fn choices_file() -> PathBuf {
    paths::config_home().join("dev.json")
}

impl Choices {
    pub fn load() -> Choices {
        crate::consoles::read_json(&choices_file())
    }
    pub fn save(&self) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        util::write_atomic(&choices_file(), &text).map_err(|e| format!("{}: {e}", choices_file().display()))
    }
    pub fn change(f: impl FnOnce(&mut Choices)) -> Result<(), String> {
        let mut c = Choices::load();
        f(&mut c);
        c.save()
    }
    pub fn sources(&self) -> Option<PathBuf> {
        std::env::var_os("POGUE_DEV_SOURCES").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| self.sources.clone())
    }
}

/// Whether this process is on the network with the regular ones: as it was when it began.
pub fn on_network() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| Choices::load().network)
}

/// Whether nothing was set up yet; the folders with test games are in the library from then on.
pub fn is_first_start() -> bool {
    if crate::settings::Settings::path().exists() {
        return false;
    }
    let mut s = crate::settings::Settings::load();
    s.library_folders = Choices::load().test_games;
    s.save();
    std::env::vars_os().all(|(k, _)| !k.to_string_lossy().starts_with("POGUE_TEST_"))
}

// ------------------------------------------------------------------------------------------------- the regular Pogue's

/// The regular Pogue's own folders: its data, its runners' and its games'.
pub fn regulars() -> Vec<PathBuf> {
    let (data, config, cache) = (paths::desktop_data_home(), paths::desktop_config_home(), paths::desktop_cache_home());
    let mut all = vec![data.join("pogue"), data.join("wine-pogue"), data.join("waydroid-pogue"), config.join("pogue"), cache.join("pogue"), cache.join("wine-pogue"), cache.join("waydroid-pogue")];
    let set = regular_settings();
    all.push(set["games_folder"].as_str().filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| paths::games_root().join("Pogue")));
    all.extend(folders_in(&set["games_folders_before"]));
    all
}

fn regular_settings() -> serde_json::Value {
    crate::consoles::read_json(&paths::desktop_config_home().join("pogue/settings.json"))
}
fn folders_in(list: &serde_json::Value) -> Vec<PathBuf> {
    list.as_array().into_iter().flatten().filter_map(|d| Some(PathBuf::from(d.as_str()?))).collect()
}

fn real(p: &Path) -> PathBuf {
    // (of what isn't there yet, the folder it would be in)
    p.ancestors().find_map(|a| Some(a.canonicalize().ok()?.join(p.strip_prefix(a).ok()?))).unwrap_or_else(|| p.to_path_buf())
}

fn is_in(p: &Path, dirs: &[PathBuf]) -> bool {
    let p = real(p);
    dirs.iter().any(|d| p.starts_with(real(d)))
}

/// PogueDev's own folders, the only ones it writes to and deletes in: a link that leads to others isn't one.
fn own() -> Vec<PathBuf> {
    let theirs = regulars();
    let apart = |d: &Path| !is_in(d, &theirs) && !theirs.iter().any(|r| real(r).starts_with(real(d)));
    let mut own = vec![paths::data_home(), paths::config_home(), paths::cache_home(), paths::default_games_dir()];
    own.retain(|d| apart(d) && (!d.is_symlink() || is_marked(d)));
    own.extend(crate::gamesdir::all().into_iter().filter(|d| *d != paths::default_games_dir() && may_have_games(d)));
    own
}

/// Whether this is a place that PogueDev only reads, which is every one but its own, whoever's it is.
pub fn only_read(p: &Path) -> bool {
    !is_in(p, &own())
}

/// Nothing is played, or set up, that would write to a place that is only read.
pub fn check<'a>(places: impl IntoIterator<Item = &'a Path>) -> Result<(), String> {
    match places.into_iter().find(|p| p.is_absolute() && only_read(p)) {
        Some(p) => Err(not_own(p)),
        None => Ok(()),
    }
}

fn not_own(p: &Path) -> String {
    format!("{} isn't in PogueDev's own folders, the only ones it writes to. Copy a game of the regular Pogue's from it (Settings, Development); put others into {}, or into a folder with test games.",
        p.display(), paths::games_dir().display())
}

/// Whether new games may go into this folder: an empty one, or one that was when it was chosen (`mark`), and neither one of
/// the regular one's or with test games, nor around such a folder.
pub fn may_have_games(dir: &Path) -> bool {
    let kept = [regulars(), Choices::load().test_games, folders_in(&regular_settings()["library_folders"])].concat();
    let empty = std::fs::read_dir(dir).map(|mut d| d.next().is_none()).unwrap_or(true);
    let dir = real(dir);
    (empty || is_marked(&dir)) && !is_in(&dir, &regulars()) && !is_in(&dir, &Choices::load().test_games) && !kept.iter().any(|k| real(k).starts_with(&dir))
}

/// Make a folder that was chosen for games PogueDev's, if it may have some.
pub fn take_for_games(dir: &Path) {
    if dir.is_dir() && may_have_games(dir) {
        mark_games(dir);
    }
}

/// Where an archive in this folder is unpacked: beside it, or in the folder of games.
pub fn own_folder(dir: &Path) -> Result<PathBuf, String> {
    if !only_read(dir) {
        return Ok(dir.to_path_buf());
    }
    let console = console_in_test_games(&real(dir)).unwrap_or("");
    let to = paths::games_dir().join(console);
    mark_games(&paths::games_dir());
    std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    Ok(to)
}

/// The console's folder it is in, in a folder with test games; "" for one directly in it.
pub fn console_in_test_games(p: &Path) -> Option<&'static str> {
    let rel = Choices::load().test_games.iter().find_map(|d| p.strip_prefix(real(d)).ok().map(Path::to_path_buf))?;
    Some(rel.iter().next().and_then(crate::gamesdir::named).unwrap_or(""))
}

pub fn is_test_games(dir: &Path) -> bool {
    Choices::load().test_games.iter().any(|d| real(d) == real(dir))
}

/// What the library never deletes from, however sure it is that something is a game's.
pub fn never_deleted() -> Vec<PathBuf> {
    [regulars(), folders_in(&regular_settings()["library_folders"]), Choices::load().test_games].concat()
}

/// The same for a program: with the folder its game is in, which is the first one below its console's.
pub fn own_program(exe: &Path) -> Result<PathBuf, String> {
    if !only_read(exe) {
        return Ok(exe.to_path_buf());
    }
    let test = Choices::load().test_games;
    let Some(root) = test.iter().find(|d| is_in(exe, std::slice::from_ref(*d))) else { return Err(not_own(exe)) };
    let exe = real(exe);
    let rel: PathBuf = exe.strip_prefix(real(root)).map_err(|e| e.to_string())?.into();
    let parts: Vec<_> = rel.iter().collect();
    let console = parts.first().and_then(|c| crate::gamesdir::named(c)).unwrap_or("");
    // (one that lies in the console's folder by itself has no other files)
    let deep = if console.is_empty() { 1 } else { 2 };
    let top: PathBuf = parts.iter().take(deep).collect();
    Ok(own_place(&real(root).join(&top), console)?.join(rel.strip_prefix(&top).unwrap_or(Path::new(""))).components().collect())
}

/// What was copied, by where the copy is.
fn copies_file() -> PathBuf {
    paths::gui_data().join("copies.json")
}

/// The place a game that writes beside itself is played from: a copy in the folder of games, if it is a test game. The same
/// one again, if there is one, but never another game that has its name. `console`: the folder it goes into.
pub fn own_place(p: &Path, console: &str) -> Result<PathBuf, String> {
    if !only_read(p) {
        return Ok(p.to_path_buf());
    }
    if !is_in(p, &Choices::load().test_games) {
        return Err(not_own(p));
    }
    let name = p.file_name().ok_or("it has no name")?;
    let games = paths::games_dir();
    let _one = util::alone("copies");
    let from = real(p);
    let mut copies: std::collections::BTreeMap<PathBuf, PathBuf> = crate::consoles::read_json(&copies_file());
    copies.retain(|to, _| to.symlink_metadata().is_ok());
    if let Some((to, _)) = copies.iter().find(|(to, f)| **f == from && !only_read(to)) {
        return Ok(to.clone());
    }
    let into = if console.is_empty() { games.clone() } else { games.join(console) };
    let (stem, ext) = match (p.is_file(), p.file_stem(), p.extension()) {
        (true, Some(s), Some(e)) => (s.to_string_lossy(), format!(".{}", e.to_string_lossy())),
        _ => (name.to_string_lossy(), String::new()),
    };
    let to = std::iter::once(into.join(name)).chain((2u32..).map(|n| into.join(format!("{stem} ({n}){ext}")))).find(|t| t.symlink_metadata().is_err()).ok_or("")?;
    if only_read(&to) {
        return Err(not_own(&to));
    }
    let _putting = crate::gamesdir::putting();
    mark_games(&games);
    let beside = to.with_file_name(format!(".{}.{}", name.to_string_lossy(), std::process::id()));
    std::fs::create_dir_all(to.parent().unwrap_or(&games)).map_err(|e| format!("{}: {e}", to.display()))?;
    // (what a link leads to is copied: a game would write through the link)
    let done = Command::new("cp").args(["-aL", "--reflink=auto", "--"]).arg(p).arg(&beside).status().is_ok_and(|s| s.success())
        && Command::new("chmod").args(["-R", "u+rwX", "--"]).arg(&beside).status().is_ok_and(|s| s.success())
        && std::fs::rename(&beside, &to).is_ok();
    if !done {
        let _ = std::fs::remove_dir_all(&beside);
        return Err(format!("{} couldn't be copied to {}", p.display(), to.display()));
    }
    copies.insert(to.clone(), from);
    crate::consoles::write_json(&copies_file(), &copies)?;
    Ok(to)
}

// ------------------------------------------------------------------------------------------------------------- the desktop

/// What is still there once it was removed from the menu.
pub fn what_stays() -> String {
    let all = [paths::data_home(), paths::config_home(), paths::cache_home(), paths::default_games_dir()];
    let there: Vec<String> = all.iter().filter(|d| d.is_dir()).map(|d| format!("  {}", d.display())).collect();
    format!("PogueDev's games, saves and settings stay, in\n{}", there.join("\n"))
}

/// Its menu entry: no kinds of files and no links, which stay the regular one's.
pub fn write_menu_entry(exe: &Path) -> Result<(), String> {
    let (file, picture) = (crate::selfinstall::desktop_file(), crate::selfinstall::icon_file());
    let entry = format!("[Desktop Entry]\nType=Application\nName={}\nComment=Pogue, to try things out in\nExec={}\nIcon={}\nTerminal=false\nCategories=Game;\nStartupWMClass={}\nStartupNotify=true\n",
        paths::NAME, crate::selfinstall::exec_quote(&exe.to_string_lossy()), picture.display(), paths::ID);
    util::write_if_changed(&picture, &icon::png()).map_err(|e| e.to_string())?;
    util::write_if_changed(&file, entry.as_bytes()).map_err(|e| e.to_string())?;
    Ok(())
}

// --------------------------------------------------------------------------------------------------------- the command line

const HELP: &str = "PogueDev --dev <what>
  build                        the commit and date of this build
  paths                        every place it uses, and those of the regular Pogue it keeps off
  sources [FOLDER]             where the runners' repositories are, whose builds are used
  test-games [FOLDER...]       folders with games that are only read
  runners                      what each runner is
  runner KEY local|released    which one is used
  network on|off               whether other Pogues find it
  reset                        start over as on the first start
  states                       the saved states
  save NAME, restore NAME, forget NAME
  copy [ID]                    copy a game with its saves from the regular Pogue (without ID: list them)
  rehearse VERSION FILE|off    be an older version, and update to a program from this computer
";

/// `PogueDev --dev ...`
pub fn main(args: Vec<String>) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    // (this one is where nothing can be written)
    if let ["copy-from", out, rest @ ..] = a.as_slice() {
        return copy::inside(Path::new(out), rest.first().copied());
    }
    let full = |p: &str| std::path::absolute(p).map_err(|e| format!("{p}: {e}"));
    make_folders();
    let r: Result<String, String> = (|| match a.as_slice() {
        ["build"] => Ok(build()),
        ["paths"] => Ok(serde_json::to_string_pretty(&serde_json::json!({ "own": places(), "regular": regulars() })).unwrap_or_default()),
        ["sources"] => Ok(Choices::load().sources().map(|d| d.display().to_string()).unwrap_or_default()),
        ["sources", dir] => full(dir).and_then(|d| Choices::change(|c| c.sources = Some(d))).map(|()| "chosen".into()),
        ["test-games", dirs @ ..] => {
            let dirs = dirs.iter().map(|d| full(d)).collect::<Result<Vec<_>, _>>()?;
            add_test_games(dirs)?;
            Ok("chosen".into())
        }
        ["runners"] => Ok(builds::all().iter().map(|b| format!("{}\t{}\t{}", b.key, b.used, b.local.as_deref().unwrap_or("no local build"))).collect::<Vec<_>>().join("\n")),
        ["runner", key, which @ ("local" | "released")] => builds::choose(key, *which == "released").map(|()| "chosen".into()),
        ["network", on @ ("on" | "off")] => Choices::change(|c| c.network = *on == "on").map(|()| "from the next start on".into()),
        ["reset"] => state::reset(),
        ["states"] => Ok(state::all().join("\n")),
        ["save", name] => state::save(name),
        ["restore", name] => state::restore(name),
        ["forget", name] => state::forget(name),
        ["copy"] => copy::list().map(|l| l.iter().map(|g| format!("{}\t{}", g.id, g.title)).collect::<Vec<_>>().join("\n")),
        ["copy", id] => {
            let (id, mut jobs) = (id.to_string(), crate::jobs::Jobs::new(std::sync::Arc::new(|| {})));
            jobs.queue("copy", move |ctx| copy::game(ctx, &id));
            std::process::exit(crate::job_in_terminal(jobs));
        }
        ["rehearse", "off"] => Choices::change(|c| c.rehearsal = None).map(|()| "off".into()),
        ["rehearse", version, file] => rehearsal::set(version, &full(file)?),
        _ => Err(HELP.into()),
    })();
    match r {
        Ok(said) => {
            println!("{said}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// Folders with test games: in the library too, if it was set up already.
pub fn add_test_games(dirs: Vec<PathBuf>) -> Result<(), String> {
    if crate::settings::Settings::path().exists() {
        let mut s = crate::settings::Settings::load();
        let before = Choices::load().test_games;
        s.library_folders.retain(|d| !before.contains(d));
        s.library_folders.extend(dirs.iter().cloned());
        s.save();
    }
    Choices::change(|c| c.test_games = dirs)
}

/// Every place PogueDev uses, by what it is for.
pub fn places() -> std::collections::BTreeMap<&'static str, PathBuf> {
    let mut all = paths::every();
    all.insert("choices", choices_file());
    all.insert("states", state::folder());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_game_is_played_from_a_copy() {
        let dir = std::env::temp_dir().join(format!("pogue-dev-real-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        let _ = std::fs::remove_file(dir.join("b"));
        std::os::unix::fs::symlink(dir.join("a"), dir.join("b")).unwrap();
        // by a link, and what isn't there yet, too
        assert!(is_in(&dir.join("b/new/one"), &[dir.join("a")]));
        assert!(!is_in(&dir.join("ab"), &[dir.join("a")]));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
