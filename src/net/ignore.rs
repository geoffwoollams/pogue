//! Players whose invites and games aren't shown, each for a time or forever (~/.config/pogue/network/ignored.json).
use super::now;
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The times to choose from, in seconds. None is forever.
pub const TIMES: [(&str, Option<u64>); 5] = [
    (crate::n!("For 1 minute"), Some(60)),
    (crate::n!("For 1 hour"), Some(3600)),
    (crate::n!("For 1 day"), Some(86400)),
    (crate::n!("For 1 week"), Some(7 * 86400)),
    (crate::n!("Forever"), None),
];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Ignored {
    /// Its Pogue's fingerprint.
    pub id: String,
    /// What the player was called then.
    pub name: String,
    /// Until when (seconds since 1970). None is forever.
    pub until: Option<u64>,
}

impl Ignored {
    /// How long it still lasts, in seconds. None is forever.
    pub fn left(&self) -> Option<u64> {
        self.until.map(|t| t.saturating_sub(now()))
    }

    fn lasts(&self) -> bool {
        self.left() != Some(0)
    }
}

fn file() -> PathBuf {
    paths::gui_config().join("network/ignored.json")
}

pub fn list() -> Vec<Ignored> {
    list_in(&file())
}

/// Whether nothing of this player's is shown. (In arcade mode each visitor is somebody else: the list isn't theirs.)
pub fn is_ignored(id: &str) -> bool {
    !crate::arcade::is_on() && list().iter().any(|i| i.id == id)
}

pub fn add(id: &str, name: &str, secs: Option<u64>) -> Result<(), String> {
    change(&file(), id, Some(Ignored { id: id.into(), name: name.into(), until: secs.map(|s| now() + s) }))
}

pub fn remove(id: &str) -> Result<(), String> {
    change(&file(), id, None)
}

fn list_in(file: &Path) -> Vec<Ignored> {
    let all: Vec<Ignored> = std::fs::read(file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
    all.into_iter().filter(Ignored::lasts).collect()
}

fn change(file: &Path, id: &str, to: Option<Ignored>) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", file.display());
    let mut all: Vec<Ignored> = util::json_to_change(file)?;
    all.retain(|i| i.id != id && i.lasts());
    all.extend(to);
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("."))).map_err(fail)?;
    util::write_atomic(file, &serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?).map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn for_a_time_or_forever() {
        let dir = std::env::temp_dir().join(format!("pogue-ignored-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let f = dir.join("network/ignored.json");
        let one = |id: &str, until: Option<u64>| Some(Ignored { id: id.into(), name: "Ana".into(), until });
        let ids = || list_in(&f).into_iter().map(|i| i.id).collect::<Vec<_>>();
        assert!(ids().is_empty());
        change(&f, "a", one("a", Some(now() + 60))).unwrap();
        change(&f, "b", one("b", None)).unwrap();
        change(&f, "c", one("c", Some(now() - 1))).unwrap();
        assert_eq!(ids(), ["a", "b"]);
        // chosen again: the new time counts
        change(&f, "a", one("a", None)).unwrap();
        assert_eq!((ids(), list_in(&f)[1].left()), (vec!["b".to_string(), "a".into()], None));
        change(&f, "b", None).unwrap();
        assert_eq!(ids(), ["a"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
