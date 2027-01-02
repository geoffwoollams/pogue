//! Other runners for Windows games, beside wine-pogue: plain Wine, and GE-Proton with the Steam Linux Runtime it is made for.
//! The player downloads them in Settings, or they come along with a game; Pogue keeps them up to date. A game remembers the
//! family (`Family`), never a version: it runs on the one that is here, and on wine-pogue while there is none.
//!
//! What there is to download is in `downloads_runners.txt` in pogue-data (lines as in downloads.rs), so that a new version needs
//! no new Pogue; one is built in for when there is no list yet. Each version lies in a folder of its own: an update is put beside
//! the one that games run on, which goes once nothing uses it.
//!
//! Each family has prefixes of its own (prefix.rs).
use crate::arch::Arch;
use crate::downloads::{entry, fetch, free_space, parse, Entry, Installed};
use crate::jobs::Ctx;
use crate::settings::Settings;
use crate::wingames::{GameKind, Runner, WinGame, OURS};
use crate::{github, given, paths, procs, util};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

pub mod prefix;

pub const LIST_FILE: &str = "downloads_runners.txt";
const LIST_URL: &str = "https://raw.githubusercontent.com/geoffwoollams/pogue-data/main/downloads_runners.txt";
const BUILT_IN: &str = include_str!("runners.txt");
/// For testing: another list (a file or an address), whose own sources may be files and plain http.
const LIST_VAR: &str = "POGUE_TEST_RUNNERS_LIST";
/// What their files are called where files for all kinds of games are together (parts.rs, arcade/files.rs).
pub const PLACE: &str = "runner/";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    Wine,
    GeProton,
}

/// One download.
pub struct Part {
    pub name: &'static str,
    /// About how big it is to download, and unpacked.
    pub size: u64,
    pub disk: u64,
    /// What has to be in it.
    program: &'static str,
}

const WINE: Part = Part { name: "wine", size: 73_200_000, disk: 480_000_000, program: "bin/wine" };
const GE_PROTON: Part = Part { name: "ge-proton", size: 600_000_000, disk: 1_700_000_000, program: "proton" };
const STEAM_RUNTIME: Part = Part { name: "steamrt4", size: 175_400_000, disk: 735_000_000, program: "_v2-entry-point" };
const PARTS: [&Part; 3] = [&WINE, &GE_PROTON, &STEAM_RUNTIME];

pub fn part(name: &str) -> Option<&'static Part> {
    PARTS.into_iter().find(|p| p.name == name)
}

impl Family {
    pub const ALL: [Family; 2] = [Family::Wine, Family::GeProton];

    /// What it is called in a game's file.
    pub fn key(self) -> &'static str {
        match self {
            Family::Wine => "wine",
            Family::GeProton => "ge-proton",
        }
    }
    pub fn from_key(s: &str) -> Option<Family> {
        Family::ALL.into_iter().find(|f| f.key() == s)
    }
    pub fn name(self) -> &'static str {
        match self {
            Family::Wine => "Wine",
            Family::GeProton => "GE-Proton",
        }
    }
    pub fn parts(self) -> &'static [&'static Part] {
        match self {
            Family::Wine => &[&WINE],
            Family::GeProton => &[&GE_PROTON, &STEAM_RUNTIME],
        }
    }
    pub fn installed(self) -> bool {
        let have = Installed::load(dir());
        self.parts().iter().all(|p| place_in(&have, p).is_some())
    }
    pub fn version(self) -> Option<String> {
        let v = Installed::load(dir()).parts.get(self.parts()[0].name)?.version.clone();
        // ("GE-Proton11-20" says whose it is already)
        self.installed().then(|| v.strip_prefix(self.name()).map(str::to_string).unwrap_or(v))
    }
    /// About how much there is to download.
    pub fn size(self) -> u64 {
        let have = Installed::load(dir());
        self.parts().iter().filter(|p| place_in(&have, p).is_none()).map(|p| p.size).sum()
    }
    pub fn disk(self) -> u64 {
        self.parts().iter().map(|p| p.disk).sum()
    }
}

/// There are only builds for x86-64 computers.
pub fn exist_here() -> bool {
    Arch::HERE == Arch::X86_64
}

/// What this game runs on now: its family is only for Windows games, and wine-pogue stands in for one that isn't here.
pub fn effective(g: &WinGame) -> Runner {
    if g.runner == Runner::Umu {
        return Runner::Umu;
    }
    if g.os.is_some() || g.kind() != GameKind::Windows {
        return Runner::WinePogue;
    }
    match chosen(g).or_else(|| stands_for(g)) {
        Some(f) if f.installed() => Runner::Other(f),
        _ => Runner::WinePogue,
    }
}

/// The family it is set to run on, or began on without one chosen, whether that is here or not.
pub fn chosen(g: &WinGame) -> Option<Family> {
    match g.runner {
        Runner::Default => g.began_on.as_deref().and_then(Family::from_key),
        r => r.family(),
    }
}

/// The family that is the default for a game that has yet to begin. One that began on wine-pogue, or was set up in its prefix,
/// has its registry there and stays.
fn stands_for(g: &WinGame) -> Option<Family> {
    if g.runner != Runner::Default || g.began_on.is_some() || g.exe.starts_with(&g.prefix) && !g.prefix.as_os_str().is_empty() {
        return None;
    }
    // (in an arcade every session is the first)
    let f = by_default()?;
    (crate::arcade::is_on() || crate::play::record(&format!("win:{}", g.id)).sessions == 0).then_some(f)
}

/// The family that new Windows games get, as it is set.
pub fn by_default() -> Option<Family> {
    (exist_here() && Settings::load().ge_proton_by_default).then_some(Family::GeProton)
}

/// What something new begins on where this was chosen for it, and what is noted of that (`WinGame::began_on`): the same for a
/// game's installer and then the game.
pub fn begins_on(runner: Runner, exe: &Path) -> (Runner, Option<String>) {
    if runner != Runner::Default {
        return (runner, None);
    }
    let r = effective(&WinGame { exe: exe.to_path_buf(), kind: Some(GameKind::of(exe)), ..Default::default() });
    (r, Some(r.family().map_or(OURS, Family::key).into()))
}

/// The one this game would begin on now, were it here.
pub fn waited_for(g: &WinGame) -> Option<Family> {
    (g.os.is_none() && g.kind() == GameKind::Windows).then(|| stands_for(g))?.filter(|f| !f.installed())
}

// -------------------------------------------------------------------------------------------------------------- places

pub fn dir() -> PathBuf {
    paths::gui_data().join("wine-runners")
}
pub fn cache() -> PathBuf {
    paths::gui_cache().join("wine-runners")
}

fn folder(name: &str, version: &str) -> PathBuf {
    dir().join(format!("{name}-{version}"))
}

fn place_in(have: &Installed, p: &Part) -> Option<PathBuf> {
    let at = folder(p.name, &have.parts.get(p.name)?.version);
    at.join(p.program).is_file().then_some(at)
}

/// Where the installed one is.
pub fn place(name: &str) -> Option<PathBuf> {
    place_in(&Installed::load(dir()), part(name)?)
}

/// A version that can be a part of a folder's name.
fn is_plain(version: &str) -> bool {
    !version.is_empty() && version.len() <= 80 && !version.starts_with('.') && version.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// One process at a time changes what is here.
pub fn alone() -> Result<std::fs::File, String> {
    std::fs::create_dir_all(dir()).map_err(|e| format!("{}: {e}", dir().display()))?;
    let at = dir().join("lock");
    let f = std::fs::File::options().create(true).truncate(false).write(true).open(&at).map_err(|e| format!("{}: {e}", at.display()))?;
    unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
    Ok(f)
}

// ------------------------------------------------------------------------------------------------------------ the list

fn test_list() -> Option<String> {
    std::env::var(LIST_VAR).ok().filter(|v| !v.is_empty())
}

fn read_list(text: &str) -> Vec<Entry> {
    parse(text, crate::selfinstall::version(), test_list().is_some()).into_iter().filter(|e| is_plain(&e.version)).collect()
}

/// Whether a text is such a list.
pub fn reads(text: &str) -> bool {
    parse(text, "999", false).iter().any(|e| part(&e.name).is_some())
}

/// The list as it was last seen, or the one that is built in.
pub fn list_here() -> Vec<Entry> {
    let last = std::fs::read_to_string(cache().join(LIST_FILE)).map(|t| read_list(&t)).unwrap_or_default();
    if last.is_empty() { read_list(BUILT_IN) } else { last }
}

/// Whether the list has this file among its lines, those of older versions too.
pub fn knows(name: &str, sha256: &str) -> bool {
    let last = std::fs::read_to_string(cache().join(LIST_FILE)).unwrap_or_default();
    let is = |l: &str| {
        let mut f = l.split_whitespace();
        f.next() == Some(name) && f.nth(1).is_some_and(|s| s.eq_ignore_ascii_case(sha256))
    };
    last.lines().chain(BUILT_IN.lines()).any(is)
}

/// The installed parts of a family.
pub fn parts_here(f: Family) -> Vec<(&'static Part, crate::downloads::Part)> {
    let have = Installed::load(dir());
    f.parts().iter().filter_map(|p| Some((*p, have.parts.get(p.name)?.clone()))).collect()
}

/// The list as it is online now.
pub fn online_list() -> Result<Vec<Entry>, String> {
    let at = test_list();
    let text = match &at {
        Some(p) if !p.contains("://") => Some(std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?),
        None if crate::arcade::files::from() => None,
        Some(u) => github::fetch_text_if_there(u)?,
        None => crate::net::signed::list(LIST_URL)?,
    };
    let Some((text, list)) = text.map(|t| (read_list(&t), t)).map(|(l, t)| (t, l)).filter(|(_, l)| !l.is_empty()) else { return Ok(list_here()) };
    let _ = std::fs::create_dir_all(cache()).and_then(|()| util::write_atomic(&cache().join(LIST_FILE), text.as_bytes()));
    Ok(list)
}

/// The installed ones that something newer is out for, and the default one if it isn't here yet.
pub fn outdated() -> Result<Vec<Family>, String> {
    let default = by_default();
    let wanted: Vec<Family> = Family::ALL.into_iter().filter(|f| f.installed() || default == Some(*f)).collect();
    // (nothing is asked for those who have none)
    if wanted.is_empty() {
        return Ok(wanted);
    }
    crate::net::signed::asked()?;
    let (list, have) = (online_list()?, Installed::load(dir()));
    Ok(wanted.into_iter().filter(|f| !f.installed() || f.parts().iter().any(|p| entry(&list, p.name).is_ok_and(|e| !have.has(e)))).collect())
}

// ---------------------------------------------------------------------------------------------------------- downloading

/// Download and put in place what this family needs, or what is newer than what is here. Games go on running on theirs.
pub fn set_up(ctx: &Ctx, f: Family) -> Result<String, String> {
    ctx.step(t!("Looking for what to download"));
    // (without the internet, what is known already may still lie here)
    let list = online_list().unwrap_or_else(|_| list_here());
    let have = Installed::load(dir());
    let mut todo = Vec::new();
    for p in f.parts() {
        let e = entry(&list, p.name)?;
        if !have.has(e) || place_in(&have, p).is_none() {
            todo.push((*p, e));
        }
    }
    let kept = |e: &Entry| given::whole(&e.sha256);
    let all: u64 = todo.iter().filter(|(_, e)| kept(e).is_none()).map(|(p, _)| p.size).sum();
    let need = todo.iter().map(|(p, _)| p.size + p.disk).sum::<u64>() + (300 << 20);
    if !todo.is_empty() && free_space(&dir()).is_some_and(|f| f < need) {
        return Err(t!("there isn't enough room in {folder}: it needs {size}", folder = dir().display(), size = util::human_size(need)));
    }
    let mut done = 0;
    for (p, e) in &todo {
        let file = match kept(e) {
            Some(f) => f,
            None => {
                ctx.step(t!("Downloading ({size})", size = util::human_size(all)));
                let f = fetch(ctx, e, &cache(), test_list().is_some(), &mut |n| ctx.progress(Some(((done + n.min(p.size)) as f32 / all.max(1) as f32).min(1.0))))?;
                done += p.size;
                f
            }
        };
        put(ctx, e, &file)?;
        given::keep(&format!("{PLACE}{}", e.name), &e.version, &e.sha256, &file);
    }
    ctx.progress(None);
    Ok(t!("{runner} is ready: choose it in a game's options", runner = f.name()))
}

/// Put a checked archive in place. The version before it stays until nothing uses it.
pub fn put(ctx: &Ctx, e: &Entry, file: &Path) -> Result<(), String> {
    let p = part(&e.name).filter(|_| is_plain(&e.version)).ok_or_else(|| t!("the list of downloads has no {name} for this Pogue", name = e.name))?;
    if !exist_here() {
        return Err(t!("it is for other computers").into());
    }
    ctx.step(t!("Unpacking"));
    ctx.progress(None);
    let _alone = alone()?;
    let new = dir().join(".new");
    let _ = std::fs::remove_dir_all(&new);
    let r = unpack(ctx, file, &new).and_then(|()| {
        if !util::is_executable(&new.join(p.program)) {
            return Err(t!("couldn't unpack {file}: {e}", file = file.display(), e = p.program));
        }
        let to = folder(p.name, &e.version);
        util::put_in_place(&new, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        Installed::load(dir()).set(e)
    });
    let _ = std::fs::remove_dir_all(&new);
    sweep();
    r
}

/// Unpack an archive's one folder as `to`. Nothing in it may lead out of that folder, and nothing of it is run.
fn unpack(ctx: &Ctx, file: &Path, to: &Path) -> Result<(), String> {
    let bad = |e: String| t!("couldn't unpack {file}: {e}", file = file.display(), e);
    let mut head = [0; 6];
    let mut f = std::fs::File::open(file).map_err(|e| bad(e.to_string()))?;
    f.read_exact(&mut head).map_err(|e| bad(e.to_string()))?;
    if head[..2] == [0x1f, 0x8b] {
        let f = std::fs::File::open(file).map_err(|e| bad(e.to_string()))?;
        return unpack_from(ctx, flate2::read::MultiGzDecoder::new(std::io::BufReader::new(f)), to).map_err(bad);
    }
    if head != *b"\xfd7zXZ\0" {
        // (another Pogue packed it: net/parts.rs)
        let f = std::fs::File::open(file).map_err(|e| bad(e.to_string()))?;
        return unpack_from(ctx, std::io::BufReader::new(f), to).map_err(bad);
    }
    let mut xz = Command::new("xz").args(["-dc", "-T0"]).arg(file).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
        .map_err(|e| t!("couldn't start {command}: {error}", command = "xz", error = e))?;
    let r = unpack_from(ctx, xz.stdout.take().unwrap(), to);
    if r.is_err() {
        let _ = xz.kill();
    }
    let ended = xz.wait().is_ok_and(|s| s.success());
    r.and_then(|()| if ended { Ok(()) } else { Err("xz".into()) }).map_err(bad)
}

fn unpack_from(ctx: &Ctx, mut from: impl Read, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    let mut top: Option<std::ffi::OsString> = None;
    let mut archive = tar::Archive::new(&mut from);
    for e in archive.entries().map_err(|e| e.to_string())? {
        if ctx.cancelled() {
            return Err(crate::downloads::stopped());
        }
        let mut e = e.map_err(|e| e.to_string())?;
        let name = e.path().map_err(|e| e.to_string())?.into_owned();
        let wrong = || format!("{:?}", name.to_string_lossy()); // not translated: a file's name
        let mut parts = name.components().filter(|c| *c != Component::CurDir);
        let Some(first) = parts.next() else { continue };
        let Component::Normal(first) = first else { return Err(wrong()) };
        if top.get_or_insert_with(|| first.into()) != first {
            return Err(wrong());
        }
        let inside: PathBuf = parts.collect();
        if !inside.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(wrong());
        }
        let kind = e.header().entry_type();
        let link = e.link_name().map_err(|e| e.to_string())?.map(|l| l.into_owned());
        match (kind, &link) {
            (tar::EntryType::Regular | tar::EntryType::Continuous | tar::EntryType::Directory, _) => {}
            (tar::EntryType::Symlink, Some(_)) => {}
            _ => return Err(wrong()),
        }
        if inside.as_os_str().is_empty() {
            continue;
        }
        let at = to.join(&inside);
        let folder = at.parent().unwrap_or(to);
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        // (one of the links before this may be on the way there)
        let (top, real) = (std::fs::canonicalize(to).map_err(|e| e.to_string())?, std::fs::canonicalize(folder).map_err(|e| e.to_string())?);
        let Ok(real) = real.strip_prefix(&top) else { return Err(wrong()) };
        if link.is_some_and(|l| kind == tar::EntryType::Symlink && !stays_inside(real, &l)) {
            return Err(wrong());
        }
        // (the crate keeps no owner, and none of the bits that run a program as somebody else)
        e.unpack(&at).map_err(|e| e.to_string())?;
    }
    // (the archive goes on after its last file: read to its end, for what unpacks it to say whether all was well)
    drop(archive);
    std::io::copy(&mut from, &mut std::io::sink()).map_err(|e| e.to_string())?;
    Ok(())
}

/// Whether a link in this folder of an archive (where it really is) leads to something in the archive. Only its beginning may
/// lead up: what comes after a name may be behind another link.
fn stays_inside(folder: &Path, link: &Path) -> bool {
    let up = link.components().take_while(|c| *c == Component::ParentDir).count();
    up <= folder.components().count() && link.components().skip(up).all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn is_used(at: &Path) -> bool {
    let real = std::fs::canonicalize(at).unwrap_or_else(|_| at.to_path_buf());
    procs::programs().iter().any(|p| p.starts_with(&real))
}

/// Versions that aren't in use any more go, once no game runs.
pub fn sweep() {
    if !crate::play::all_alive().is_empty() {
        return;
    }
    let have = Installed::load(dir());
    let now: Vec<PathBuf> = have.parts.iter().map(|(n, p)| folder(n, &p.version)).collect();
    for e in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let ours = PARTS.iter().any(|p| name.strip_prefix(p.name).is_some_and(|r| r.starts_with('-')));
        if ours && e.path().is_dir() && !now.contains(&e.path()) && !is_used(&e.path()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Whether a game here is set to run on this part's family, or new ones are.
fn is_wanted(p: &Part) -> bool {
    Family::ALL.into_iter().any(|f| f.parts().iter().any(|q| q.name == p.name) && (by_default() == Some(f) || games_of(f) > 0))
}

/// What an arcade's desk has of them, as arcade/files.rs asks: None, it is no use here; else whether it is here.
pub fn at_station(name: &str, sha256: &str) -> Option<bool> {
    let p = part(name).filter(|p| exist_here() && is_wanted(p))?;
    let list = list_here();
    let e = entry(&list, p.name).ok().filter(|e| e.sha256 == sha256)?;
    let have = Installed::load(dir());
    Some(have.has(e) && place_in(&have, p).is_some())
}

/// Take a family away. The games that use it run on wine-pogue from then on, and keep what they had with it.
pub fn remove(f: Family) -> Result<String, String> {
    let _alone = alone()?;
    if f.parts().iter().filter_map(|p| place(p.name)).any(|p| is_used(&p)) {
        return Err(t!("a game is running on {runner}: close it first", runner = f.name()));
    }
    let mut have = Installed::load(dir());
    for p in f.parts() {
        have.parts.remove(p.name);
        given::forget(&format!("{PLACE}{}", p.name));
    }
    have.save()?;
    sweep();
    Ok(t!("{runner} is removed", runner = f.name()))
}

/// The games that use it.
pub fn games_of(f: Family) -> usize {
    crate::wingames::load_all().iter().filter(|g| chosen(g) == Some(f)).count()
}

// ------------------------------------------------------------------------------------------------------------- starting

/// A Windows program on this family, in this place of its prefixes: `wine` with its environment, to which the program and its
/// arguments are added. `before`: what it is started through (MangoHud), `open`: the folders the program needs.
pub fn command(f: Family, home: &prefix::Home, before: &[String], open: &[PathBuf]) -> Result<Command, String> {
    let missing = || t!("{runner} isn't here any more: download it in Settings", runner = f.name());
    let mut all: Vec<std::ffi::OsString> = before.iter().map(Into::into).collect();
    let mut env: Vec<(&str, std::ffi::OsString)> = vec![("WINEDEBUG", std::env::var_os("WINEDEBUG").unwrap_or_else(|| "-all".into())), ("WINEPREFIX", home.prefix().into())];
    match f {
        Family::Wine => {
            let bin = place(WINE.name).ok_or_else(missing)?.join("bin");
            all.push(bin.join("wine").into());
            env.push(("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()).into()));
            env.push(("WINEDLLOVERRIDES", "winemenubuilder.exe=d".into()));
        }
        Family::GeProton => {
            let (proton, runtime) = (place(GE_PROTON.name).ok_or_else(missing)?, place(STEAM_RUNTIME.name).ok_or_else(missing)?);
            all.push(runtime.join(STEAM_RUNTIME.program).into());
            all.extend(["--verb=waitforexitandrun", "--"].map(Into::into));
            all.push(proton.join(GE_PROTON.program).into());
            all.push("waitforexitandrun".into());
            let steam = home.dir.join("steam");
            let _ = std::fs::create_dir_all(&steam);
            let join = |l: &[PathBuf]| std::env::join_paths(l.iter().filter(|p| p.is_dir())).unwrap_or_default();
            let mut mounts = vec![paths::gui_data(), home.of.clone()];
            mounts.extend(open.iter().cloned());
            // (Proton as it runs without Steam, as umu starts it too)
            env.push(("UMU_ID", "umu-default".into()));
            // (else it asks for newer DLSS and FSR files on the internet at every start; a game's own variables can turn that on)
            env.push(("PROTONFIXES_DISABLE_UPSCALERS", "1".into()));
            env.push(("STEAM_COMPAT_DATA_PATH", home.dir.clone().into()));
            env.push(("STEAM_COMPAT_CLIENT_INSTALL_PATH", steam.into()));
            env.push(("STEAM_COMPAT_INSTALL_PATH", open.first().unwrap_or(&home.of).clone().into()));
            env.push(("STEAM_COMPAT_TOOL_PATHS", join(&[proton, runtime])));
            env.push(("STEAM_COMPAT_MOUNTS", join(&mounts)));
            env.push(("PRESSURE_VESSEL_VARIABLE_DIR", dir().join("var").into()));
            for k in ["STEAM_COMPAT_APP_ID", "SteamAppId", "SteamGameId"] {
                env.push((k, "0".into()));
            }
            if let Some(l) = std::env::var_os("LC_ALL") {
                env.push(("HOST_LC_ALL", l));
            }
        }
    }
    let mut c = Command::new(&all[0]);
    util::restore_env(&mut c).args(&all[1..]).envs(env);
    Ok(c)
}

/// Its wineserver, for what can be asked of it from outside.
pub fn wineserver(f: Family) -> Option<PathBuf> {
    match f {
        Family::Wine => place(WINE.name).map(|p| p.join("bin/wineserver")),
        Family::GeProton => place(GE_PROTON.name).map(|p| p.join("files/bin/wineserver")),
    }
}

/// End everything that runs in this prefix.
pub fn kill(f: Family, home: &prefix::Home) {
    if let Some(s) = wineserver(f) {
        let _ = Command::new(s).arg("-k").env("WINEPREFIX", home.prefix()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    procs::signal(&home.programs(), libc::SIGKILL);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_list_has_every_part() {
        assert!(reads(BUILT_IN));
        let list = parse(BUILT_IN, crate::selfinstall::version(), false);
        for p in PARTS {
            let e = entry(&list, p.name).unwrap();
            assert!(!e.sources.is_empty() && is_plain(&e.version), "{}", p.name);
        }
        assert!(!reads("# nothing\n") && !reads(&format!("other 1 {} 0 https://x/y\n", "a".repeat(64))));
        assert!(!is_plain("../x") && !is_plain("") && !is_plain(".x") && !is_plain("a/b"));
    }

    /// Only ordinary Windows games ever run on another, whatever was chosen or is the default.
    #[test]
    fn others_stay_with_wine_pogue() {
        use crate::guestos::OsVersion;
        for kind in [GameKind::Dos, GameKind::Win3x, GameKind::Os(OsVersion::Win98)] {
            for (runner, began_on) in [(Runner::Default, None), (Runner::Default, Some("ge-proton".to_string())), (Runner::Other(Family::GeProton), None)] {
                let g = WinGame { exe: "/g/x.exe".into(), kind: Some(kind), runner, began_on, ..Default::default() };
                assert_eq!(effective(&g), Runner::WinePogue, "{kind:?} {runner:?}");
            }
        }
        let g = |runner, began_on: Option<&str>| WinGame { runner, began_on: began_on.map(String::from), ..Default::default() };
        assert_eq!(chosen(&g(Runner::Default, Some("ge-proton"))), Some(Family::GeProton));
        // what is chosen counts, not what it began on
        assert_eq!(chosen(&g(Runner::WinePogue, Some("ge-proton"))), None);
        assert_eq!(chosen(&g(Runner::Other(Family::Wine), Some("ge-proton"))), Some(Family::Wine));
    }

    fn archive(fill: impl FnOnce(&mut tar::Builder<Vec<u8>>)) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        fill(&mut b);
        b.into_inner().unwrap()
    }
    fn add(b: &mut tar::Builder<Vec<u8>>, name: &str, kind: tar::EntryType, link: &str) {
        let mut h = tar::Header::new_gnu();
        // (written as it is: the crate itself refuses such names)
        h.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        h.as_mut_bytes()[157..157 + link.len()].copy_from_slice(link.as_bytes());
        let text: &[u8] = if kind == tar::EntryType::Regular { b"x" } else { b"" };
        h.set_entry_type(kind);
        h.set_mode(0o4755);
        h.set_size(text.len() as u64);
        h.set_cksum();
        b.append(&h, text).unwrap();
    }

    #[test]
    fn archives_stay_in_their_folder() {
        use std::os::unix::fs::PermissionsExt;
        use tar::EntryType::{Block, Link, Regular, Symlink};
        let d = std::env::temp_dir().join(format!("pogue-runners-{}", std::process::id()));
        let to = d.join("in");
        let try_it = |l: &[(&str, tar::EntryType, &str)]| {
            let _ = std::fs::remove_dir_all(&to);
            unpack_from(&Ctx::quiet(), &archive(|b| l.iter().for_each(|(n, k, l)| add(b, n, *k, l)))[..], &to)
        };
        try_it(&[("top/bin/wine", Regular, ""), ("top/lib/a/b", Symlink, "../../bin/wine")]).unwrap();
        assert_eq!(std::fs::read(to.join("lib/a/b")).unwrap(), b"x");
        assert_eq!(to.join("bin/wine").metadata().unwrap().permissions().mode() & 0o7777, 0o755);
        for wrong in [
            &[("top/../../out", Regular, "")][..], &[("/out", Regular, "")], &[("../out", Regular, "")], &[("top/a", Regular, ""), ("other/b", Regular, "")],
            &[("top/a", Symlink, "/etc")], &[("top/a", Symlink, "../b")], &[("top/a/b", Symlink, "../../../x")], &[("top/a", Link, "/etc/passwd")], &[("top/a", Block, "")],
            &[("top/x", Symlink, "."), ("top/x/y", Symlink, "..")], &[("top/x", Symlink, "."), ("top/y", Symlink, "x/..")],
        ] {
            assert!(try_it(wrong).is_err(), "{wrong:?}");
        }
        assert!(!d.join("out").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
