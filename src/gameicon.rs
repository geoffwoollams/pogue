//! A game without a picture gets its program's icon, however it came into the library. This is asked for whenever the library
//! is read; a program is only opened again once its file has changed.
use crate::consoles::{read_json, write_json};
use crate::wingames::{self, GameKind, WinGame};
use crate::{knownapps, others, paths, peicon, util};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Raise it when more icons can be read: programs that had none are asked again.
const EDITION: u32 = 1;

/// A program (or a game's folder) as it was when its icon was looked for, and whether it had one.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
struct Seen {
    at: PathBuf,
    size: u64,
    time: i64,
    edition: u32,
    had: bool,
}

impl Seen {
    fn now(p: &Path) -> Option<Seen> {
        use std::os::unix::fs::MetadataExt;
        let m = p.metadata().ok()?;
        Some(Seen { at: p.into(), size: if m.is_dir() { 0 } else { m.len() }, time: m.mtime(), edition: EDITION, had: false })
    }
    fn same(&self, o: &Seen) -> bool {
        Seen { had: false, ..self.clone() } == Seen { had: false, ..o.clone() }
    }
}

static ONE: Mutex<()> = Mutex::new(());

fn file() -> PathBuf {
    paths::gui_data().join("icons.json")
}

/// An .ico that lies beside the program and is meant for it: named like it or its folder, the one its disc's autorun.inf
/// names, or the only one there is. `alone`: the folder is this game's alone.
fn beside(exe: &Path, alone: bool) -> Option<Vec<u8>> {
    let dir = exe.parent()?;
    let norm = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let stem = |p: &Path| norm(&p.file_stem().unwrap_or_default().to_string_lossy());
    let is = |p: &Path, e: &str| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(e));
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| is(p, "ico") || is(p, "inf")).collect();
    all.sort();
    let read = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() < 8 << 20).then(|| std::fs::read(p).ok()).flatten().and_then(|d| peicon::ico_png(&d));
    let icons: Vec<&PathBuf> = all.iter().filter(|p| is(p, "ico")).collect();
    let folder = norm(&wingames::title_from_folder(dir));
    if let Some(png) = icons.iter().filter(|p| stem(p) == stem(exe)).find_map(|p| read(p)) {
        return Some(png);
    }
    if !alone {
        return None;
    }
    let named = |p: &Path| stem(p) == folder || ["icon", "game", "app"].contains(&stem(p).as_str()) || stem(p).starts_with("goggame");
    if let Some(png) = icons.iter().filter(|p| named(p)).find_map(|p| read(p)) {
        return Some(png);
    }
    // autorun.inf: icon=GAME.ICO, or icon=GAME.EXE,0
    if let Some(inf) = all.iter().find(|p| is(p, "inf") && stem(p) == "autorun") {
        let text = String::from_utf8_lossy(&crate::iso::small_file(inf).unwrap_or_default()).to_string();
        let line = text.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim().eq_ignore_ascii_case("icon")).map(|(_, v)| v.trim().trim_matches('"').to_string());
        let place = line.map(|v| v.split(',').next().unwrap_or_default().trim().replace('\\', "/")).and_then(|v| crate::bundle::safe_relative(v.trim_start_matches("./")));
        if let Some(p) = place.and_then(|r| {
            r.components().try_fold(dir.to_path_buf(), |d, c| crate::tiles::find_ci(&d, &c.as_os_str().to_string_lossy()))
        }) {
            let png = if is(&p, "ico") { read(&p) } else { std::fs::File::open(&p).ok().and_then(|mut f| peicon::icon_png(&mut f)) };
            if png.is_some() {
                return png;
            }
        }
    }
    let other = ["unins", "setup", "install", "help", "manual", "readme", "support", "register", "website", "web", "favicon"];
    match icons.as_slice() {
        [one] if !other.iter().any(|o| stem(one).starts_with(o)) => read(one),
        _ => None,
    }
}

/// Whether nothing else is in the program's folder that would have an icon.
fn is_alone(exe: &Path) -> bool {
    exe.parent().is_some_and(|d| !crate::removal::is_shared_folder(d))
}

/// The icon of a program or for it.
pub fn find(exe: &Path) -> Option<Vec<u8>> {
    let own = std::fs::File::open(exe).ok().and_then(|mut f| peicon::icon_png(&mut f));
    own.or_else(|| beside(exe, is_alone(exe))).map(peicon::sharp)
}

/// Whether what stands for a game's icon isn't one of its own.
pub fn is_missing(g: &WinGame) -> bool {
    !g.icon().is_file() || is_stock(&g.icon())
}

/// Whether it is the picture that older Pogues gave every DOS game.
pub fn is_stock(icon: &Path) -> bool {
    let stock = crate::icon::dos_png();
    icon.metadata().is_ok_and(|m| m.len() == stock.len() as u64) && std::fs::read(icon).is_ok_and(|d| d == stock)
}

/// Every Windows and DOS game without an icon of its own gets its program's. Those that got one, by their ids.
pub fn fill() -> Vec<String> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let before: BTreeMap<String, Seen> = read_json(&file());
    let mut all = before.clone();
    let mut changed = Vec::new();
    let games = wingames::load_all();
    for g in games.iter().filter(|g| g.os.is_none() && g.icon_from != Some(knownapps::IconFrom::User)) {
        let id = format!("win:{}", g.id);
        if is_stock(&g.icon()) && std::fs::remove_file(g.icon()).is_ok() {
            if let Some(cover) = crate::covericon::of_id(&id, &g.title) {
                others::launcher_icon(&id, &cover);
            }
            changed.push(g.id.clone());
        }
        if !crate::folders::is_there(&id, &g.exe) {
            continue;
        }
        let Some(now) = Seen::now(&g.exe) else { continue };
        let (seen, missing) = (all.get(&id), is_missing(g));
        let same = seen.is_some_and(|s| s.same(&now));
        // (one from the list of games stays, unless its file is gone)
        let listed = g.icon_from.is_some() && !missing;
        let look = !listed && if same { missing && seen.is_some_and(|s| s.had) } else { missing || seen.is_some() || g.kind() == GameKind::Win3x };
        if same && !look {
            continue;
        }
        let png = if look { find(&g.exe) } else { None };
        all.insert(id.clone(), Seen { had: if look { png.is_some() } else { true }, ..now });
        let Some(png) = png.filter(|p| std::fs::read(g.icon()).ok().as_ref() != Some(p)) else { continue };
        // (as it is now: it may have been given another meanwhile)
        let Some(mut g) = wingames::load(&g.id).filter(|n| n.icon_from == g.icon_from && n.exe == g.exe) else { continue };
        if util::write_atomic(&g.icon(), &png).is_err() {
            continue;
        }
        if g.icon_from.take().is_some() {
            // (the list puts its own back once it is here)
            if let Some(k) = g.known.as_mut() {
                k.art.remove("icon");
            }
            let _ = g.save();
        }
        others::launcher_icon(&id, &g.icon());
        others::remove_window_entry(&id);
        if !changed.contains(&g.id) {
            changed.push(g.id);
        }
    }
    all.retain(|id, _| !id.starts_with("win:") || games.iter().any(|g| id[4..] == g.id));
    if all != before {
        let _ = write_json(&file(), &all);
    }
    changed
}

/// icons.json, held while `with` looks things up in it: read once, and written only when an entry changed.
fn with_seen<T>(with: impl FnOnce(&mut BTreeMap<String, Seen>) -> T) -> T {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let before: BTreeMap<String, Seen> = read_json(&file());
    let mut all = before.clone();
    let out = with(&mut all);
    if all != before {
        let _ = write_json(&file(), &all);
    }
    out
}

/// The icon for another kind of game that has no picture: its program's (`at`: that, or the folder it is in), kept at `dest`.
pub fn of_other(key: &str, at: &Path, dest: &Path) -> Option<PathBuf> {
    with_seen(|all| other(all, key, at, dest))
}

fn other(all: &mut BTreeMap<String, Seen>, key: &str, at: &Path, dest: &Path) -> Option<PathBuf> {
    // (a disk that is away: what was found stays)
    let have = || dest.is_file().then(|| dest.to_path_buf());
    let Some(now) = Seen::now(at) else { return have() };
    if let Some(s) = all.get(key).filter(|s| s.same(&now)) {
        if !s.had || dest.is_file() {
            return have();
        }
    }
    let png = if at.is_dir() { of_folder(at) } else { find(at) };
    all.insert(key.into(), Seen { had: png.is_some(), ..now });
    if let Some(png) = png {
        let _ = util::write_atomic(dest, &png);
    }
    have()
}

/// A folder's: a picture that says it is its icon, else that of the likeliest program.
fn of_folder(dir: &Path) -> Option<Vec<u8>> {
    let folder = wingames::title_from_folder(dir).to_lowercase();
    let picture = |n: &str| {
        let n = n.to_lowercase();
        n.strip_suffix(".png").is_some_and(|s| ["icon", "logo", "game", "gameicon", &folder].contains(&s))
    };
    let mut near: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    near.sort();
    // (where the Unity engine has it)
    near.extend(near.clone().iter().filter(|p| p.extension().is_none() && p.to_string_lossy().ends_with("_Data")).map(|p| p.join("Resources/UnityPlayer.png")));
    let is = |p: &&PathBuf| p.file_name().is_some_and(|n| n == "UnityPlayer.png" || picture(&n.to_string_lossy())) && p.metadata().is_ok_and(|m| m.is_file() && m.len() < 8 << 20);
    for p in near.iter().filter(is) {
        if let Some(d) = std::fs::read(p).ok().filter(|d| image::load_from_memory_with_format(d, image::ImageFormat::Png).is_ok_and(|i| i.width().abs_diff(i.height()) * 4 <= i.width())) {
            return Some(peicon::sharp(d));
        }
    }
    let programs = wingames::programs_in(dir).into_iter().filter(|p| !wingames::is_helper(p) && !wingames::looks_like_installer(p));
    programs.take(8).find_map(|p| find(&p))
}

/// For Store apps whose package has no picture that can be shown.
pub fn fill_apps(all: &mut [crate::apps::App]) {
    let there = |p: &Option<PathBuf>| p.as_ref().is_some_and(|i| i.is_file());
    with_seen(|seen| for a in all.iter_mut().filter(|a| !there(&a.icon) && !there(&a.square_image) && a.app_dir.is_absolute()) {
        let exe = a.executable.as_ref().and_then(|e| crate::bundle::safe_relative(&e.replace('\\', "/"))).map(|e| a.app_dir.join(e)).filter(|e| e.is_file());
        let dest = paths::gui_cache().join("art").join(format!("{}-program.png", util::slug(&a.id())));
        a.icon = other(seen, &a.id(), exe.as_ref().unwrap_or(&a.app_dir), &dest).or(a.icon.take());
    });
}

/// For games of others that came without a picture.
pub fn fill_others(all: &mut [others::Game]) {
    with_seen(|seen| for g in all.iter_mut().filter(|g| ![others::Source::Windows, others::Source::Android].contains(&g.source) && !g.icon.as_ref().is_some_and(|i| i.is_file())) {
        // (what a console's game is made of has no program in it that could be asked)
        if crate::consoles::Console::of(g.source).is_some_and(|c| c != crate::consoles::Console::Linux) {
            continue;
        }
        let Some(at) = g.dir.clone().filter(|d| d.is_absolute()) else { continue };
        if crate::playable::is_there(&g.id, &at) == Some(true) && !crate::removal::is_shared_folder(&at) {
            let dest = paths::gui_cache().join("art").join(format!("{}-program.png", util::slug(&g.id)));
            g.icon = other(seen, &g.id, &at, &dest).or(g.icon.take());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_every_dos_game_had_is_none_of_its_own() {
        let f = std::env::temp_dir().join(format!("pogue-stock-{}.png", std::process::id()));
        std::fs::write(&f, crate::icon::dos_png()).unwrap();
        assert!(is_stock(&f));
        let mut other = crate::icon::dos_png().to_vec();
        *other.last_mut().unwrap() ^= 1;
        std::fs::write(&f, other).unwrap();
        assert!(!is_stock(&f));
        std::fs::remove_file(&f).unwrap();
        assert!(!is_stock(&f));
    }
}
