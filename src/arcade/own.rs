//! Files of the consoles themselves that the owner has and the desk sends: a PlayStation 2's BIOS, and system software of a
//! PlayStation 3 that is newer than what its maker's server has. No list knows them: whether one is good, and what it is, the
//! console's runner says, as when a player drops one on Pogue. Pogue's log names only the console.
use crate::consoles::{detect, read_json, write_json, Console};
use crate::jobs::Ctx;
use crate::{play, ps2};
use pogue_arcade_protocol::files::{Look, Put};
use pogue_arcade_protocol::message::{OwnFile, SharedFile};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Those that came from a desk, by their checksum: which BIOS it was, or which version. (It goes with the console.)
type Came = BTreeMap<String, Vec<String>>;

fn list(c: Console) -> PathBuf {
    c.dir().join("from-desk.json")
}

fn of(f: &SharedFile) -> Option<(Console, &str)> {
    let (key, name) = f.name.split_once('/')?;
    Some((Console::ALL.into_iter().find(|c| c.source().key() == key)?, name))
}

pub fn look(f: &SharedFile) -> Look {
    let Some((c, _)) = of(f) else { return Look::NoUse };
    let is_here = |ids: &Vec<String>| c != Console::Ps2 || ps2::all_bios().iter().any(|b| ids.contains(&b.id));
    if read_json::<Came>(&list(c)).get(&f.sha256).is_some_and(is_here) { Look::Here } else { Look::Lacking }
}

pub fn take(f: &SharedFile, file: &Path) -> Put {
    let Some((c, name)) = of(f) else { return Put::Wrong("no such console".into()) };
    if !matches!(c, Console::Ps2 | Console::Ps3) {
        return Put::Wrong("it has no use for one".into());
    }
    if !c.has_program() || c == Console::Ps3 && !play::all_alive().is_empty() {
        return Put::Later;
    }
    // (by its own name, in a folder with nothing else)
    let dir = c.dir().join(format!(".from-desk.{}", std::process::id()));
    let name = Path::new(name).file_name().filter(|n| !n.to_string_lossy().starts_with('.')).unwrap_or("file".as_ref());
    let to = dir.join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let laid = std::fs::create_dir_all(&dir).and_then(|()| std::fs::hard_link(file, &to).or_else(|_| std::fs::copy(file, &to).map(|_| ())));
    let done = match laid {
        Ok(()) => check(c, &to),
        Err(e) if e.raw_os_error() == Some(libc::ENOSPC) => Err(Put::NoRoom),
        Err(e) => Err(Put::Failed(e.to_string())),
    };
    let _ = std::fs::remove_dir_all(&dir);
    let ids = match done {
        Ok(ids) => ids,
        Err(p) => return p,
    };
    let mut came: Came = read_json(&list(c));
    came.insert(f.sha256.clone(), ids);
    write_json(&list(c), &came).map_or_else(Put::Failed, |()| Put::Done)
}

fn check(c: Console, file: &Path) -> Result<Vec<String>, Put> {
    let kind = if c == Console::Ps2 { detect::Seen::Bios } else { detect::Seen::Firmware };
    if detect::look(file) != kind {
        return Err(Put::Wrong("it isn't one".into()));
    }
    if c == Console::Ps2 {
        return ps2::take_bios(file).map(|all| all.into_iter().map(|b| b.id).collect()).map_err(Put::Wrong);
    }
    match c.runner().take(&Ctx::quiet(), c, file) {
        Some(Ok(_)) => Ok(c.system_software().into_iter().collect()),
        Some(Err(e)) => Err(Put::Wrong(e)),
        None => Err(Put::Wrong("it isn't one".into())),
    }
}

/// Every one that is in place, for the desk to show.
pub fn all() -> Vec<OwnFile> {
    let came = |c| read_json::<Came>(&list(c));
    let sum = |came: &Came, id: &str| came.iter().find(|(_, ids)| ids.iter().any(|i| i == id)).map(|(s, _)| s.clone()).unwrap_or_default();
    let two = came(Console::Ps2);
    let mut all: Vec<OwnFile> = ps2::all_bios().into_iter().map(|b| OwnFile { sha256: sum(&two, &b.id), console: "ps2".into(), title: b.name }).collect();
    if let Some(v) = Console::Ps3.has_program().then(|| Console::Ps3.system_software()).flatten() {
        all.push(OwnFile { sha256: sum(&came(Console::Ps3), &v), console: "ps3".into(), title: v });
    }
    all
}

/// Those of this computer's Pogue that a desk could send (`pogue --console-files`). (System software isn't kept once it is
/// installed.)
pub fn to_give() -> String {
    let all: Vec<serde_json::Value> = ps2::all_bios().iter()
        .map(|b| serde_json::json!({ "console": "ps2", "title": b.name, "file": ps2::bios_file(b) })).collect();
    serde_json::to_string_pretty(&all).unwrap_or_default()
}
