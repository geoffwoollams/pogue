//! What of the prefix's users folder goes into an export: only the exported game's own. The prefix is shared, and its
//! user folder holds other games' saves, photos and videos taken in Camera, web views' caches and so on: the standard
//! folders are made empty, and only what can be told to be this game's is copied, when saves are included.
use super::{Act, Copier};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

/// How to tell a game's files from the others' in the user folder.
#[derive(Default)]
pub struct Rules {
    /// The package family: AppData/Local/Packages/<family> and Roaming/Packages/<family>. Empty for none.
    pub family: String,
    /// The game's names, as saves.rs compares them with folder names (Documents\My Games\<Game> ...).
    pub keys: Vec<String>,
    pub company: Vec<String>,
    /// Folders of its own that its names don't match.
    pub folders: Vec<&'static str>,
    /// Where its files are: searched for the ids of its folders in wine-pogue's title storage (cloud saves).
    pub app_dir: PathBuf,
    pub include_saves: bool,
    /// The prefix is this game's alone: all of the player's folder is its own.
    pub whole: bool,
}

/// The entry of `dir` named `name`, whatever its case.
fn child(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name)).map(|e| e.path())
}

fn find(user: &Path, place: &str) -> Option<PathBuf> {
    place.split('/').try_fold(user.to_path_buf(), |d, n| child(&d, n))
}

/// The folders of `from`, `depth` levels down, made empty in `to` (links to folders too: Documents and the like).
fn skeleton(c: &mut Copier, from: &Path, to: &Path, depth: u32) -> std::io::Result<()> {
    c.mkdir(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        if depth > 1 && e.path().is_dir() {
            skeleton(c, &e.path(), &to.join(e.file_name()), depth - 1)?;
        } else if e.path().is_dir() {
            c.mkdir(&to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// Another user's folder that Wine expects (Public, Default): its folders, empty.
pub fn copy_shared(c: &mut Copier, from: &Path, to: &Path) -> std::io::Result<()> {
    skeleton(c, from, to, 1)
}

/// The player's user folder.
pub fn copy_player(c: &mut Copier, from: &Path, to: &Path, rules: &Rules) -> std::io::Result<()> {
    skeleton(c, from, to, 1)?;
    if rules.whole && rules.include_saves {
        // links (to the home folder's Documents and the like) stay the empty folders made above
        return c.tree(from, to, &|rel, abs| {
            let parts: Vec<String> = rel.iter().map(|p| p.to_string_lossy().to_lowercase()).collect();
            if parts == ["appdata", "local", "temp"] {
                Act::Empty
            } else if abs.is_symlink() && parts.len() == 1 {
                Act::Skip
            } else {
                Act::Follow.when(parts.len() == 4 && parts[2] == "packages")
            }
        });
    }
    for place in ["AppData/Local", "AppData/LocalLow", "AppData/Roaming"] {
        if find(from, place).is_some() {
            c.mkdir(&to.join(place))?;
        }
    }
    // Windows' own folders there, without what's in them
    for place in ["AppData/Local/Microsoft", "AppData/Roaming/Microsoft"] {
        if let Some(d) = find(from, place) {
            skeleton(c, &d, &to.join(place), 4)?;
        }
    }
    c.mkdir(&to.join("AppData/Local/Temp"))?;

    if !rules.family.is_empty() {
        let place = format!("AppData/Local/Packages/{}", rules.family);
        match find(from, &place) {
            // the app's temporary files (Unity's logs, say, with this computer's paths in them) are left out
            Some(d) if rules.include_saves => c.tree(&d, &to.join(&place), &|rel, _| {
                if rel.as_os_str().eq_ignore_ascii_case("tempstate") { Act::Empty } else { Act::Copy }
            })?,
            _ => c.mkdir(&to.join(&place))?,
        }
    }
    if !rules.include_saves {
        return Ok(());
    }

    let mut places: Vec<String> = rules.folders.iter().map(|f| f.to_string()).collect();
    if !rules.family.is_empty() {
        places.push(format!("AppData/Roaming/Packages/{}", rules.family));
        // the storage its publisher's apps share
        if let Some((_, publisher)) = rules.family.rsplit_once('_') {
            places.push(format!("AppData/Local/Publishers/{publisher}"));
        }
    }
    places.extend(crate::saves::find_in(from, &rules.keys, &rules.company).into_iter().map(|s| s.place));
    places.sort();
    places.dedup();
    let mut done: Vec<String> = Vec::new();
    for place in places {
        if done.iter().any(|d| place.starts_with(&format!("{d}/"))) {
            continue;
        }
        if let Some(d) = find(from, &place) {
            c.tree(&d, &to.join(&place), &|_, _| Act::Copy)?;
            done.push(place);
        }
    }

    // wine-pogue's title storage is named by the game's Xbox ids, not its package
    if let Some(store) = find(from, "AppData/Local/wine-pogue/titlestorage") {
        let ids = own_ids(&store, &rules.app_dir);
        if !ids.is_empty() {
            c.tree(&store, &to.join("AppData/Local/wine-pogue/titlestorage"), &|rel, abs| title_storage_action(rel, abs.is_dir(), &ids))?;
        }
    }
    Ok(())
}

/// Only what is under a scids/<id> or titlegroups/<id> folder of the game's.
fn title_storage_action(rel: &Path, is_dir: bool, ids: &HashSet<String>) -> Act {
    let parts: Vec<String> = rel.iter().map(|p| p.to_string_lossy().to_lowercase()).collect();
    match parts.iter().position(|p| p == "scids" || p == "titlegroups") {
        Some(i) => match parts.get(i + 1) {
            Some(id) if !ids.contains(id) => Act::Skip,
            _ => Act::Copy,
        },
        None if is_dir => Act::Copy,
        None => Act::Skip,
    }
}

/// The ids of the folders in the title storage that the game's own files name (xboxservices.config, or its programs).
pub(crate) fn own_ids(store: &Path, app_dir: &Path) -> HashSet<String> {
    named_in(app_dir, stored(store).into_iter().map(|d| d.file_name().unwrap_or_default().to_string_lossy().to_lowercase()).collect())
}

/// The folders of the title storage that are named by an id.
pub(crate) fn stored(store: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![(store.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        let holds_ids = d.file_name().is_some_and(|n| n.eq_ignore_ascii_case("scids") || n.eq_ignore_ascii_case("titlegroups"));
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten().filter(|e| e.path().is_dir()) {
            if holds_ids {
                found.push(e.path());
            } else if depth < 6 {
                stack.push((e.path(), depth + 1));
            }
        }
    }
    found
}

/// Which of `ids` appear in a file under `dir`, as text or as Windows' UTF-16.
pub(crate) fn named_in(dir: &Path, mut wanted: HashSet<String>) -> HashSet<String> {
    let mut found = HashSet::new();
    let mut stack = vec![dir.to_path_buf()];
    let mut buf = vec![0u8; 1 << 20];
    let mut seen = HashSet::new();
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = e.path();
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            if meta.is_dir() {
                if seen.insert(std::os::unix::fs::MetadataExt::ino(&meta)) {
                    stack.push(path);
                }
                continue;
            }
            let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if wanted.is_empty() || !matches!(ext.as_str(), "exe" | "dll" | "config" | "json" | "xml") {
                continue;
            }
            let Ok(mut f) = std::fs::File::open(&path) else { continue };
            // the end of one read is searched again with the next, for an id across them
            let mut kept = 0;
            loop {
                let Ok(n) = f.read(&mut buf[kept..]) else { break };
                if n == 0 {
                    break;
                }
                let len = kept + n;
                let text: Vec<u8> = buf[..len].iter().map(u8::to_ascii_lowercase).collect();
                wanted.retain(|id| {
                    let wide: Vec<u8> = id.bytes().flat_map(|b| [b, 0]).collect();
                    let here = contains(&text, id.as_bytes()) || contains(&text, &wide);
                    if here {
                        found.insert(id.clone());
                    }
                    !here
                });
                kept = len.min(128);
                buf.copy_within(len - kept..len, 0);
            }
        }
    }
    found
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w[0] == needle[0] && w == needle)
}
