//! Archives with nothing but updates in them: they are unpacked into the folder of games, by their console and their game, and
//! are there for that game from then on.
use super::{Console, Extra};
use crate::jobs::Ctx;
use crate::{archives, gamesdir, util};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The folder of a console's that updates are in.
pub const UPDATES: &str = "Updates";

/// The folder in this folder of games that a console's are unpacked into.
fn home(c: Console, games: &Path) -> PathBuf {
    gamesdir::place(games, gamesdir::of_console(c, "", "")).join(UPDATES)
}

/// Some were taken out of these folders: those in there that are empty now go too, and what they were in.
pub fn tidy<'a>(c: Console, from: impl Iterator<Item = &'a PathBuf>) {
    let Ok(home) = home(c, &crate::settings::Settings::load().games_dir()).canonicalize() else { return };
    for d in from {
        // (one with something in it isn't removed by this)
        let _ = d.ancestors().take_while(|a| a.starts_with(&home)).try_for_each(std::fs::remove_dir);
    }
}

/// Whether an archive is one of these, and all is there to take it: its console's runner, and the folder of games.
pub fn is_one(p: &Path) -> Option<Console> {
    let c = archives::only_updates(p)?;
    (c.installed() && gamesdir::of_console(c, "", "").is_some() && gamesdir::ready(&crate::settings::Settings::load().games_dir()).is_ok()).then_some(c)
}

/// Unpack these, and add what is in them. `done` is told of each that isn't needed any more.
pub fn take(ctx: &Ctx, c: Console, next: &mut dyn FnMut() -> Option<PathBuf>, done: &dyn Fn(&Path)) -> Result<String, String> {
    let games = crate::settings::Settings::load().games_dir();
    gamesdir::ready(&games)?;
    let home = home(c, &games);
    std::fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
    let (mut files, mut failed, mut n): (Vec<PathBuf>, Vec<String>, usize) = Default::default();
    // (a game's are together, whatever each of them calls it)
    let folders = RefCell::new(HashMap::new());
    for e in c.all_extras().into_iter().filter(Extra::is_update) {
        if let Some(its) = e.path.strip_prefix(&home).ok().and_then(|r| r.iter().next()) {
            folders.borrow_mut().entry(e.title_id.to_lowercase()).or_insert_with(|| home.join(its));
        }
    }
    while let Some(p) = next() {
        // (nobody else takes what is only half there)
        let _putting = gamesdir::putting();
        match archives::unpack_in(ctx, &p, &home, &|from, name| put(c, from, name, &home, &mut folders.borrow_mut())) {
            Ok(its) => {
                files.extend(its);
                n += 1;
                done(&p);
            }
            Err(e) if ctx.cancelled() => {
                failed.push(e);
                break;
            }
            Err(e) => failed.push(t!("{name}: {message}", name = file_name(&p), message = e)),
        }
    }
    files.sort();
    files.dedup();
    if files.is_empty() {
        return Err(failed.join("\n"));
    }
    let added = c.add(ctx, &files, false).unwrap_or_else(|e| e);
    let mut said = vec![tn!(n, "It is unpacked in {folder}: the archive isn't needed any more, and can be deleted or moved.",
                  "They are unpacked in {folder}: the {n} archives aren't needed any more, and can be deleted or moved.", folder = util::short(&home)).to_string(), added];
    if !failed.is_empty() {
        ctx.warning(failed.join("\n"));
        said.extend(failed);
    }
    Ok(said.join("\n"))
}

/// Move the updates in a folder to their games' folders in `home`, and say where they are. None is moved unless all are whole.
fn put(c: Console, from: &Path, name: &str, home: &Path, folders: &mut HashMap<String, PathBuf>) -> Result<Vec<PathBuf>, String> {
    let old = |_| t!("what {console} games run on has to be updated first: add it again after that", console = c.name()).to_string();
    let all = c.runner().extras(c, from).map_err(old)?;
    if all.iter().any(|e| e.place.is_empty()) {
        return Err(t!("its files are damaged or incomplete").into());
    }
    if all.is_empty() || !all.iter().all(Extra::is_update) {
        return Err(t!("no {console} game was found in it", console = c.name()).to_string());
    }
    let games = c.games();
    let (mut files, mut new) = (Vec::new(), Vec::new());
    let top = if archives::is_unpacking(from) { "" } else { name };
    let moved = all.iter().try_for_each(|e| {
        let folder = folders.entry(e.title_id.to_lowercase()).or_insert_with(|| {
            // (the shortest: others have a language in it, as "Kites [DE]")
            let own = || all.iter().filter(|o| o.title_id == e.title_id).map(title_of).min_by_key(|t| (*t == e.title_id, t.len()));
            let title = games.values().find(|k| e.is_for(k)).map(|k| k.name.as_str()).or_else(own).unwrap_or(&e.title_id);
            home.join(folder_name(title, &e.title_id))
        });
        // (a folder that everything is in says which edition it is, often)
        let rel = e.path.strip_prefix(from).map_err(|_| e.path.display().to_string())?;
        let (at, is_new) = move_to(&e.path, folder, &Path::new(top).join(rel))?;
        if is_new {
            new.push(at.clone());
        }
        files.push(at);
        Ok(())
    });
    // (all of them, or none)
    moved.map(|()| files).inspect_err(|_| new.iter().for_each(|f: &PathBuf| {
        let _ = std::fs::remove_file(f);
        let _ = f.ancestors().skip(1).take_while(|d| *d != home).try_for_each(std::fs::remove_dir);
    }))
}

/// Where it is now. Nothing that is there is replaced: the same update isn't kept twice (false), and another one of that name
/// goes beside it.
fn move_to(file: &Path, folder: &Path, rel: &Path) -> Result<(PathBuf, bool), String> {
    for n in 1u32.. {
        let to = if n == 1 { folder.join(rel) } else { folder.join(n.to_string()).join(rel) };
        let bad = |e: std::io::Error| format!("{}: {e}", to.display());
        std::fs::create_dir_all(to.parent().unwrap_or(folder)).map_err(bad)?;
        match std::fs::hard_link(file, &to) {
            Ok(()) => return std::fs::remove_file(file).map_err(bad).map(|()| (to, true)),
            Err(_) if to.symlink_metadata().is_ok() => {
                if same(file, &to) {
                    return Ok((to, false));
                }
            }
            // (a disk without such links)
            Err(_) => return std::fs::rename(file, &to).map_err(bad).map(|()| (to, true)),
        }
    }
    unreachable!()
}

fn same(a: &Path, b: &Path) -> bool {
    let size = |p: &Path| p.symlink_metadata().ok().filter(|m| m.is_file()).map(|m| m.len());
    size(a).is_some() && size(a) == size(b) && std::fs::read(a).ok().is_some_and(|x| std::fs::read(b).is_ok_and(|y| x == y))
}

/// The game's name; many say it only in their own ("Kites Title Update #3").
fn title_of(e: &Extra) -> &str {
    if !e.game.trim().is_empty() {
        return e.game_title();
    }
    let lower = e.name.to_ascii_lowercase();
    lower.find("title update").map(|at| e.name[..at].trim_matches(|c: char| " -:(".contains(c))).filter(|n| !n.is_empty()).unwrap_or(&e.title_id)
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
        let of = |game: &str, name: &str| title_of(&Extra { game: game.into(), name: name.into(), title_id: "4D530001".into(), ..Default::default() }).to_string();
        assert_eq!([of("Kites", "x"), of("", "Kites II - Title Update #3"), of("", "Title Update 1"), of("", "Kites 3")], ["Kites", "Kites II", "4D530001", "4D530001"]);
    }

    #[test]
    fn nothing_there_is_replaced() {
        let d = std::env::temp_dir().join(format!("pogue-updates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let put = |what: &str| {
            std::fs::write(d.join("new"), what).unwrap();
            move_to(&d.join("new"), &d.join("Kites"), Path::new("TU 1/a")).unwrap();
        };
        ["one", "two", "one", "two"].iter().for_each(|w| put(w));
        let read = |f: &str| std::fs::read_to_string(d.join("Kites").join(f)).unwrap();
        assert_eq!((read("TU 1/a"), read("2/TU 1/a"), d.join("Kites/3").exists()), ("one".into(), "two".into(), false));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
