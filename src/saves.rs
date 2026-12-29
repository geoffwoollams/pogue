//! Where a Windows game keeps its saves: folders in its prefix's user folder named after the game, its program, its
//! folder, or the product and company names in its program (Documents\My Games\<Game>, Saved Games\<Game>,
//! AppData\Roaming\<Company>\<Game>, AppData\LocalLow\<Company>\<Game> for Unity games ...). Found for sending a game
//! to another Pogue with its saves. DOS and Windows 3.x games keep theirs in their own folder.
use crate::wingames::WinGame;
use std::path::{Path, PathBuf};

/// A folder of saves: where it is, and its place in the user's folder ("AppData/Roaming/Studio/Game").
#[derive(Debug, Clone, PartialEq)]
pub struct SaveDir {
    pub path: PathBuf,
    pub place: String,
}

/// Where a user's saves may be, in their folder: the folder itself holds games' folders, or companies' holding them.
const PLACES: &[(&str, bool)] = &[
    ("Documents", false),
    ("Documents/My Games", true),
    ("Saved Games", true),
    ("AppData/Roaming", true),
    ("AppData/Local", true),
    ("AppData/LocalLow", true),
];

/// Folders that are never a game's own, whatever they match.
const NOT_SAVES: &[&str] = &["microsoft", "packages", "temp", "wine", "mygames", "programs", "crashdumps", "nvidia", "amd", "intel",
                             "d3dscache", "unity", "unitycrashhandler", "dxvk", "vkd3d", "steam", "mesa"];

/// Letters and digits only, lower case: how names are compared.
pub fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Whether a folder's name is one of the game's names.
fn matches(name: &str, keys: &[String]) -> bool {
    let n = norm(name);
    if n.len() < 3 || NOT_SAVES.contains(&n.as_str()) {
        return false;
    }
    keys.iter().any(|k| *k == n || (k.len() >= 5 && n.len() >= 5 && (n.contains(k.as_str()) || k.contains(n.as_str()))))
}

/// The prefix's user folder the game ran as: this computer's user's, else the only one there.
pub fn user_dir(prefix: &Path) -> Option<PathBuf> {
    let users = prefix.join("drive_c/users");
    let me = std::env::var("USER").unwrap_or_default();
    if !me.is_empty() && users.join(&me).is_dir() {
        return Some(users.join(me));
    }
    let others: Vec<PathBuf> = std::fs::read_dir(&users).ok()?.flatten()
        // (Windows has these in each prefix)
        .filter(|e| !["public", "default", "default user", "all users"].contains(&e.file_name().to_string_lossy().to_lowercase().as_str()))
        .map(|e| e.path()).filter(|p| p.is_dir()).collect();
    (others.len() == 1).then(|| others[0].clone())
}

/// The names a game's saves folder could have.
pub(crate) fn keys(g: &WinGame) -> (Vec<String>, Vec<String>) {
    let mut names = vec![g.title.clone()];
    if let Some(s) = g.exe.file_stem() {
        names.push(s.to_string_lossy().to_string());
    }
    if let Some(d) = g.install_dir().file_name() {
        names.push(d.to_string_lossy().to_string());
    }
    let strings = crate::peicon::version_strings(&g.exe, &["ProductName", "CompanyName"]);
    let company: Vec<String> = strings.get(1).map(|c| norm(c)).into_iter().filter(|c| c.len() >= 3).collect();
    if let Some(p) = strings.first() {
        names.push(p.clone());
    }
    let generic = ["game", "launcher", "start", "play", "main", "setup", "bin"];
    let mut keys: Vec<String> = names.iter().map(|n| norm(n)).filter(|n| n.len() >= 3 && !generic.contains(&n.as_str())).collect();
    keys.sort();
    keys.dedup();
    (keys, company)
}

/// A Windows game's save folders (none for DOS and Windows 3.x games: theirs are in their folder).
pub fn find(g: &WinGame) -> Vec<SaveDir> {
    use crate::wingames::GameKind;
    if !matches!(g.kind(), GameKind::Windows) {
        return Vec::new();
    }
    let Some(user) = user_dir(&g.prefix) else { return Vec::new() };
    let (keys, company) = keys(g);
    find_in(&user, &keys, &company)
}

pub(crate) fn find_in(user: &Path, keys: &[String], company: &[String]) -> Vec<SaveDir> {
    let mut out: Vec<SaveDir> = Vec::new();
    let mut add = |path: PathBuf, place: String| {
        // never a whole folder of the user's (Documents itself), never one inside another found
        if place.split('/').count() < 2 || out.iter().any(|o| path.starts_with(&o.path)) {
            return;
        }
        out.retain(|o| !o.path.starts_with(&path));
        out.push(SaveDir { path, place });
    };
    for (place, companies) in PLACES {
        let dir = user.join(place);
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut entries: Vec<_> = rd.flatten().filter(|e| e.path().is_dir()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().to_string();
            if matches(&name, keys) {
                add(e.path(), format!("{place}/{name}"));
                continue;
            }
            // a company's folder: the game's folder in it, or all of it when it is the game's company's and holds
            // nothing else of another game's (one folder)
            if *companies {
                let inner: Vec<_> = std::fs::read_dir(e.path()).map(|r| r.flatten().filter(|x| x.path().is_dir()).collect()).unwrap_or_default();
                let mut found = false;
                for x in &inner {
                    let n = x.file_name().to_string_lossy().to_string();
                    if matches(&n, keys) {
                        add(x.path(), format!("{place}/{name}/{n}"));
                        found = true;
                    }
                }
                if !found && company.contains(&norm(&name)) && inner.len() <= 1 && !NOT_SAVES.contains(&norm(&name).as_str()) {
                    add(e.path(), format!("{place}/{name}"));
                }
            }
        }
    }
    out
}

/// The size of a folder's files and the newest file's time (seconds since 1970), links to files followed.
pub fn size_and_newest(dir: &Path) -> (u64, u64) {
    let (mut size, mut newest) = (0u64, 0u64);
    fn walk(d: &Path, size: &mut u64, newest: &mut u64, depth: usize) {
        if depth > 64 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(lm) = std::fs::symlink_metadata(&p) else { continue };
            if lm.is_dir() {
                walk(&p, size, newest, depth + 1);
            } else if let Ok(m) = std::fs::metadata(&p) {
                if m.is_file() {
                    *size += m.len();
                    let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                    *newest = (*newest).max(t);
                }
            }
        }
    }
    walk(dir, &mut size, &mut newest, 0);
    (size, newest)
}

/// The folders for saves that are called just as the game is, for deleting them: whatever the case, spaces and punctuation. A
/// company's name says nothing. With whether that name is from its program itself: its title, and its own folder's name
/// (`folder`), may be anybody's words.
pub fn named(g: &WinGame, folder: &Path) -> Vec<(PathBuf, bool)> {
    let Some(user) = user_dir(&g.prefix).filter(|_| matches!(g.kind(), crate::wingames::GameKind::Windows)) else { return Vec::new() };
    let text = |s: Option<&std::ffi::OsStr>| s.map(|s| norm(&s.to_string_lossy())).unwrap_or_default();
    let strings = |k: &str| crate::peicon::version_strings(&g.exe, &[k]).first().map(|s| norm(s)).unwrap_or_default();
    let (company, title) = (strings("CompanyName"), norm(&g.title));
    let sure: Vec<String> = [text(g.exe.file_stem()), strings("ProductName")].into_iter().filter(|k| *k != company).collect();
    // (every folder that its program is in: a title is often one of theirs)
    let folders: Vec<String> = g.exe.ancestors().skip(1).chain([folder]).map(|d| text(d.file_name())).collect();
    let all: Vec<String> = sure.iter().cloned().chain([text(folder.file_name())].into_iter().filter(|k| *k != company)).chain([title.clone()]).collect();
    named_in(&user, &all).into_iter().map(|p| {
        let is_sure = sure.contains(&text(p.file_name()));
        (p, is_sure)
    }).filter(|(p, sure)| *sure || p.parent() != Some(&user.join("Documents")) || text(p.file_name()) == title && !folders.contains(&title)).collect()
}

pub fn named_in(user: &Path, keys: &[String]) -> Vec<PathBuf> {
    const GENERIC: &[&str] = &["game", "games", "launcher", "start", "play", "main", "setup", "bin", "win32", "win64", "x64", "release", "system", "client", "app", "data", "save", "saves", "savegames"];
    let is = |p: &Path| {
        let n = norm(&p.file_name().unwrap_or_default().to_string_lossy());
        n.len() >= 3 && !NOT_SAVES.contains(&n.as_str()) && !GENERIC.contains(&n.as_str()) && keys.contains(&n)
    };
    let folders = |d: &Path| -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        all.sort();
        all
    };
    let mut out: Vec<PathBuf> = Vec::new();
    for (place, companies) in PLACES {
        for d in folders(&user.join(place)) {
            if is(&d) {
                out.push(d);
            } else if *companies && !NOT_SAVES.contains(&norm(&d.file_name().unwrap_or_default().to_string_lossy()).as_str()) {
                out.extend(folders(&d).into_iter().filter(|x| is(x)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_game_folders() {
        let tmp = std::env::temp_dir().join(format!("pogue-saves-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let u = tmp.join("drive_c/users/player");
        for d in ["Documents/My Games/Fallout3/Saves", "AppData/Roaming/Microsoft/Windows", "AppData/LocalLow/Bethesda Softworks/Fallout 3",
                  "AppData/LocalLow/Other Co/Other Game", "Saved Games/Halo", "AppData/Local/Temp", "Documents/Letters"] {
            std::fs::create_dir_all(u.join(d)).unwrap();
        }
        let keys = vec![norm("Fallout 3"), norm("Fallout3")];
        let found: Vec<String> = find_in(&u, &keys, &[norm("Bethesda Softworks")]).into_iter().map(|s| s.place).collect();
        assert_eq!(found, ["Documents/My Games/Fallout3", "AppData/LocalLow/Bethesda Softworks/Fallout 3"]);
        assert!(matches("Fallout 3 GOTY", &keys));
        assert!(!matches("Microsoft", &[norm("microsoft")]));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
