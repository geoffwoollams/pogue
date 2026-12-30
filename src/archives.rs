//! Games in archives (zip, 7z, rar) that lie in a watched folder. One with a game in it is offered for installing; only
//! when the player asks is it unpacked, into a folder beside it. The archive stays.
//!
//! What is in an archive may be made to do harm: nothing is unpacked from one with a name that leads out of its folder, and
//! no link that leads out of it stays. It is unpacked to a hidden folder first, so that nothing half done is taken for a game.
use crate::consoles::detect;
use crate::jobs::Ctx;
use crate::{bundle, gamesdir, util, wingames};
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How many files an archive may have.
const MOST: usize = 200_000;
const UNPACKING: &str = ".pogue-unpacking-";

#[derive(Debug, Clone, PartialEq, Default)]
struct Entry {
    name: String,
    size: u64,
    folder: bool,
    link: bool,
    locked: bool,
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// By its name. The later parts of one in several aren't.
pub fn is_archive(p: &Path) -> bool {
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let part = stem.rsplit_once(".part").and_then(|(_, n)| n.parse::<u32>().ok());
    matches!(ext(p).as_str(), "zip" | "7z" | "rar") && part.is_none_or(|n| n == 1)
}

fn has_tool(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)))
}

/// The programs on this computer that may open it. (Some 7z can't open a rar.)
fn tools(p: &Path) -> Vec<&'static str> {
    let all: &[&str] = if ext(p) == "rar" { &["unrar", "7zz", "7z"] } else { &["7zz", "7z", "7za", "7zr"] };
    all.iter().copied().filter(|t| has_tool(t)).collect()
}

fn command(tool: &str) -> Command {
    let mut c = Command::new(tool);
    util::restore_env(&mut c);
    c.env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).stderr(Stdio::null());
    c
}

/// What is in it, and what opened it.
fn list(p: &Path) -> Result<(Option<&'static str>, Vec<Entry>), String> {
    if ext(p) == "zip" {
        let mut z = open(p)?;
        let mut all = Vec::new();
        for i in 0..z.len().min(MOST + 1) {
            let f = z.by_index_raw(i).map_err(|e| e.to_string())?;
            let name = f.name().map_err(|e| e.to_string())?.replace('\\', "/");
            all.push(Entry { size: f.size(), folder: f.is_dir() || name.ends_with('/'), link: f.is_symlink(), locked: f.encrypted(), name });
        }
        return Ok((None, all));
    }
    let tools = tools(p);
    if tools.is_empty() {
        return Err(t!("a program that opens {file} isn't installed: install 7-Zip or unrar", file = name_of(p)));
    }
    for tool in tools {
        let mut c = command(tool);
        if tool == "unrar" { c.args(["lt", "-p-", "-cfg-", "--"]) } else { c.args(["l", "-slt", "-ba", "-p-", "--"]) };
        let Ok(o) = c.arg(p).output() else { continue };
        let text = String::from_utf8_lossy(&o.stdout);
        let all = if tool == "unrar" { of_unrar(&text) } else { of_7z(&text) };
        if o.status.success() && !all.is_empty() {
            return Ok((Some(tool), all));
        }
    }
    Err(t!("{file} is damaged, or locked with a password", file = name_of(p)))
}

fn open(p: &Path) -> Result<zip::ZipArchive<std::io::BufReader<std::fs::File>>, String> {
    let f = std::fs::File::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|_| t!("{file} is damaged, or locked with a password", file = name_of(p)))
}

/// `7z l -slt`: a few lines "Key = value" for each.
fn of_7z(text: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    for l in text.lines() {
        let Some((k, v)) = l.split_once(" = ").or_else(|| l.split_once(" =")) else { continue };
        if k == "Path" {
            all.push(Entry { name: v.replace('\\', "/"), ..Default::default() });
            continue;
        }
        let Some(e) = all.last_mut() else { continue };
        match k {
            "Size" => e.size = v.trim().parse().unwrap_or(0),
            "Folder" => e.folder |= v == "+",
            "Attributes" => {
                e.folder |= v.starts_with('D');
                // (the Unix kind stands behind Windows' letters)
                e.link |= v.split(' ').any(|w| w.len() == 10 && w.starts_with('l'));
            }
            "Symbolic Link" | "Hard Link" => e.link |= !v.trim().is_empty(),
            "Encrypted" => e.locked = v == "+",
            _ => {}
        }
    }
    all
}

/// `unrar lt`: the same with colons.
fn of_unrar(text: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    for l in text.lines() {
        let Some((k, v)) = l.trim_start().split_once(": ") else { continue };
        if k == "Name" {
            all.push(Entry { name: v.replace('\\', "/"), ..Default::default() });
            continue;
        }
        let Some(e) = all.last_mut() else { continue };
        match k {
            "Type" => {
                e.folder = v == "Directory";
                e.link = !["Directory", "File"].contains(&v);
            }
            "Size" => e.size = v.trim().parse().unwrap_or(0),
            "Flags" => e.locked = v.contains("encrypted"),
            _ => {}
        }
    }
    all
}

/// Whether there is a game in it, as far as the names in it say. `console`: the console's folder the archive is in ("" for
/// one directly in the folder of games, None anywhere else).
pub fn has_game(p: &Path, console: Option<&str>) -> bool {
    list(p).is_ok_and(|(_, all)| any_game(&all, console))
}

/// The same for one that was opened, wherever it is: how much room it takes unpacked.
pub fn size_with_game(p: &Path) -> Result<Option<u64>, String> {
    let (_, all) = list(p)?;
    // (what is in the folder of any console, or of Windows, could be one here)
    Ok(["", "any console's"].iter().any(|c| any_game(&all, Some(c))).then(|| all.iter().fold(0u64, |n, e| n.saturating_add(e.size))))
}

/// Whether what is in it has to be installed, as far as the names in it say: the player is asked before it is unpacked.
pub fn is_to_install(p: &Path) -> bool {
    let Ok((_, all)) = list(p) else { return false };
    let program = |f: &Path| ["exe", "com", "bat", "msi"].contains(&ext(f).as_str()) && !detect::is_program_name(&name_of(f));
    let files = || all.iter().filter(|e| !e.folder && !e.link).map(|e| Path::new(&e.name));
    let programs: Vec<&Path> = files().filter(|f| program(f)).collect();
    // (a disc with a program that offers to install it is one, whatever else is on it)
    let stem = |f: &Path| f.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let offers = files().any(|f| ["exe", "inf", "bat", "com"].contains(&ext(f).as_str()) && ["autorun", "autoplay", "autostart"].contains(&stem(f).as_str()));
    let starts = |f: &Path| ["start", "launch", "launcher", "menu"].contains(&stem(f).as_str());
    // (without them there may be games in it)
    let others: Vec<Entry> = all.iter().filter(|e| !program(Path::new(&e.name))).cloned().collect();
    let installer = |f: &Path| wingames::looks_like_installer(f) && !name_of(f).to_lowercase().starts_with("unins");
    programs.iter().any(|f| installer(f)) && (offers || programs.iter().all(|f| wingames::looks_like_installer(f) || wingames::is_helper(f) || starts(f))) && !any_game(&others, None)
}

fn any_game(all: &[Entry], console: Option<&str>) -> bool {
    let files = || all.iter().filter(|e| !e.folder && !e.link).map(|e| Path::new(&e.name));
    // these say by their name what they are
    let sure = |f: &Path| ["iso", "chd", "cue", "gdi", "cdi", "rvz", "wbfs", "gcz", "gcm", "wia", "ciso", "cso", "pbp", "ccd", "mds", "nes", "sfc", "smc", "z64", "n64", "v64", "gb",
                           "gbc", "gba", "nds", "sms", "smd", "swf", "dcr", "apk", "xapk", "appimage", "vhd", "edat"].contains(&ext(f).as_str())
        || f.file_name().is_some_and(|n| detect::is_program_name(&n.to_string_lossy()) || detect::is_package_name(&n.to_string_lossy()) || detect::is_of_folder(&n.to_string_lossy()))
        // the folders an Xbox 360 keeps its packages in, by their kind
        || f.parent().and_then(|d| d.file_name()).is_some_and(|d| ["00000002", "00007000", "000b0000", "000d0000"].iter().any(|k| d.eq_ignore_ascii_case(k)));
    let program = |f: &Path| ["exe", "com", "bat", "msi"].contains(&ext(f).as_str()) && (!wingames::is_helper(f) || wingames::looks_like_installer(f));
    let any = |is: &dyn Fn(&Path) -> bool| files().any(is);
    any(&sure) || match console {
        None => false,
        // (nothing in them says it is one, but the player has put it there)
        Some(gamesdir::ADVENTURES | gamesdir::LINUX) => files().next().is_some(),
        Some("" | gamesdir::WINDOWS | gamesdir::WINDOWS_3X | gamesdir::WINDOWS_9X | gamesdir::DOS | gamesdir::STORE) => any(&program),
        Some(_) => any(&|f| f.extension().is_some_and(|e| !e.eq_ignore_ascii_case("zip")) && !f.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("readme"))
                            && detect::worth_opening(&f.to_string_lossy())),
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().to_string()
}

/// The folder something is being unpacked in: made here, under a name nobody else has, and noted in a file that is locked
/// until this is done, so that another Pogue tells it from one that was left half done. What is unpacked is in a folder in it,
/// beside a mark.
struct Coming {
    hidden: PathBuf,
    all: PathBuf,
    note: PathBuf,
    _lock: util::Alone,
}

const NOTES: &str = "unpacking-";
/// The file beside what is unpacked that says it is ours, by the number the folder has in its name.
const MARK: &str = "pogue";
const ALL: &str = "all";

/// Whether this is such a folder itself, not one in it.
pub fn is_unpacking(dir: &Path) -> bool {
    name_of(dir) == ALL && dir.parent().is_some_and(|d| name_of(d).starts_with(UNPACKING))
}

pub fn random() -> String {
    let mut b = [0u8; 12];
    getrandom::fill(&mut b).expect("the system's random numbers");
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn notes() -> PathBuf {
    crate::paths::gui_data().join("locks")
}

impl Coming {
    fn new(home: &Path) -> Result<Coming, String> {
        let id = random();
        let (hidden, note) = (home.join(format!("{UNPACKING}{id}")), notes().join(format!("{NOTES}{id}")));
        let lock = util::alone_unless(&format!("{NOTES}{id}"), &|| true)?.ok_or_else(|| note.display().to_string())?;
        let coming = Coming { all: hidden.join(ALL), hidden, note, _lock: lock };
        // (noted first: whatever comes after it can be cleaned up)
        let made = std::fs::write(&coming.note, coming.hidden.as_os_str().as_bytes()).and_then(|()| std::fs::create_dir(&coming.hidden));
        if let Err(e) = made {
            let _ = std::fs::remove_file(&coming.note);
            return Err(plain(&e, home));
        }
        std::fs::write(coming.hidden.join(MARK), &id).map_err(|e| plain(&e, home))?;
        Ok(coming)
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        clear(vec![(self.hidden.clone(), self.note.clone())]);
    }
}

/// Remove such folders, and the notes of those that are gone. A disk that doesn't answer isn't waited for: its note stays.
fn clear(all: Vec<(PathBuf, PathBuf)>) {
    let dirs: Vec<PathBuf> = all.iter().map(|a| a.0.clone()).collect();
    let how = crate::reach::How { patience: crate::reach::patience().min(std::time::Duration::from_secs(3)), ..crate::reach::How::patient() };
    crate::reach::each(&dirs, how, |d, _| is_cleared(d), |d, gone| if gone == Ok(true) {
        all.iter().filter(|a| a.0 == d).for_each(|a| { let _ = std::fs::remove_file(&a.1); });
    });
}

/// Remove one, if it has our mark, which goes last. (One that isn't there may be on a disk that is away.)
fn is_cleared(hidden: &Path) -> bool {
    let is_folder = |d: &Path| d.symlink_metadata().is_ok_and(|m| m.is_dir());
    let Some(id) = name_of(hidden).strip_prefix(UNPACKING).map(str::to_string).filter(|_| is_folder(hidden)) else { return false };
    if std::fs::read(hidden.join(MARK)).is_ok_and(|m| m == id.as_bytes()) {
        let all = hidden.join(ALL);
        if all.symlink_metadata().is_ok() && !(is_folder(&all) && removed(&all)) && std::fs::remove_file(&all).is_err() {
            return false;
        }
        let _ = std::fs::remove_file(hidden.join(MARK));
    }
    // (nothing but an empty one goes by this)
    std::fs::remove_dir(hidden).is_ok()
}

/// Remove a folder with all in it. (Its disk answers all the while, however long it takes.)
fn removed(dir: &Path) -> bool {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        crate::reach::beat();
        if e.file_type().is_ok_and(|t| t.is_dir()) { removed(&e.path()); } else { let _ = std::fs::remove_file(e.path()); }
    }
    std::fs::remove_dir(dir).is_ok()
}

/// What a Pogue that has ended, or a disk that went away, left half done: only the folders that one noted.
fn clean() {
    let mut left = Vec::new();
    for e in std::fs::read_dir(notes()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        // (one that is locked is under way)
        if !name.starts_with(NOTES) || !matches!(util::alone_unless(&name, &|| true), Ok(Some(_))) {
            continue;
        }
        // (a disk that never comes back is forgotten some day)
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t.as_secs() > 180 * 24 * 3600);
        match std::fs::read(e.path()) {
            Ok(dir) if !dir.is_empty() && !old => left.push((PathBuf::from(std::ffi::OsString::from_vec(dir)), e.path())),
            _ => { let _ = std::fs::remove_file(e.path()); }
        }
    }
    if !left.is_empty() {
        clear(left);
    }
}

/// Unpack it into a new folder beside it, which is returned.
pub fn unpack(ctx: &Ctx, p: &Path) -> Result<PathBuf, String> {
    let home = p.parent().ok_or_else(|| p.display().to_string())?;
    #[cfg(feature = "dev")]
    let home = &crate::dev::own_folder(home)?;
    unpack_to(ctx, p, home)
}

fn unpack_to(ctx: &Ctx, p: &Path, home: &Path) -> Result<PathBuf, String> {
    unpack_in(ctx, p, home, &|from, name, _| {
        let name = if name.is_empty() || gamesdir::is_for_many(name.as_ref()) { format!("{name} game").trim().to_string() } else { name.to_string() };
        settle(ctx, from, home, &name, false)
    })
}

/// What went wrong with a file, for the player. (Never by the name of the folder it is unpacked in.)
pub fn plain(e: &std::io::Error, at: &Path) -> String {
    match e.raw_os_error() {
        Some(libc::ENOSPC | libc::EDQUOT) => t!("There isn't enough room for it.").into(),
        Some(libc::EIO | libc::ENOTCONN | libc::ESTALE | libc::EHOSTDOWN | libc::EHOSTUNREACH | libc::ETIMEDOUT | libc::ENODEV | libc::ENXIO | libc::ENOLINK) => away(at),
        _ if at.symlink_metadata().is_ok_and(|m| m.is_symlink()) && !at.exists() => away(at),
        Some(libc::EROFS | libc::EACCES | libc::EPERM) => t!("Pogue can't write to {folder}.", folder = util::short(shown(at.parent().unwrap_or(at)))).into(),
        _ => format!("{}: {e}", name_of(at)),
    }
}

/// Not the folder something is unpacked in, but the one that is in.
fn shown(at: &Path) -> &Path {
    at.ancestors().find(|d| !d.components().any(|c| c.as_os_str().to_string_lossy().starts_with(UNPACKING))).unwrap_or(at)
}

fn away(at: &Path) -> String {
    t!("{folder} isn't there at the moment. Connect its disk, or choose another folder for new games in Settings.", folder = shown(at).display())
}

/// Put a folder into another, under this name, or with a number if that is taken. `one`: it has one game in it.
pub fn settle(ctx: &Ctx, from: &Path, home: &Path, name: &str, one: bool) -> Result<PathBuf, String> {
    for n in 1u32.. {
        let to = home.join(if n == 1 { name.to_string() } else { format!("{name} ({n})") });
        // (made here, so that nobody else takes it; what is moved takes the place of an empty folder)
        match std::fs::create_dir(&to) {
            Ok(()) => {
                let all = crate::removal::all_in(from).unwrap_or_default();
                match std::fs::rename(from, &to) {
                    Ok(()) => {}
                    Err(e) => {
                        // (never a folder of that name that has nothing in it while the files come)
                        let _ = std::fs::remove_dir(&to);
                        if e.raw_os_error() != Some(libc::EXDEV) {
                            return Err(plain(&e, &to));
                        }
                        let (_coming, near) = come_near(ctx, from, home)?;
                        std::fs::create_dir(&to).or_else(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { Ok(()) } else { Err(e) }).map_err(|e| plain(&e, &to))?;
                        // (one that somebody else has made since isn't empty)
                        if std::fs::rename(&near, &to).is_err() {
                            return settle(ctx, &near, home, name, one);
                        }
                    }
                }
                crate::removal::note(&to, &all, one);
                return Ok(to);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(plain(&e, &to)),
        }
    }
    unreachable!()
}

/// Move a file or folder to a place where nothing is, to another disk too (a console's folder can be a link to one). It is
/// there under its name once all of it is.
pub fn bring(ctx: &Ctx, from: &Path, to: &Path) -> Result<(), String> {
    match std::fs::rename(from, to) {
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {}
        r => return r.map_err(|e| plain(&e, to)),
    }
    let (_coming, near) = come_near(ctx, from, to.parent().unwrap_or(to))?;
    std::fs::rename(&near, to).map_err(|e| plain(&e, to))
}

/// Copy something to the disk that `home` is on, into a hidden folder there: it goes with what is returned, unless it was moved.
fn come_near(ctx: &Ctx, from: &Path, home: &Path) -> Result<(Coming, PathBuf), String> {
    let size = crate::sizes::folder_size(from);
    if let Some(free) = bundle::free_space(home).filter(|f| *f < size.saturating_add(256 << 20)) {
        return Err(no_room(size, free));
    }
    let coming = Coming::new(home)?;
    let near = coming.all.clone();
    copy(ctx, from, &near).map_err(|e| if ctx.cancelled() { t!("cancelled").to_string() } else { short_of(&e, &near, size) })?;
    Ok((coming, near))
}

fn no_room(size: u64, free: u64) -> String {
    t!("There isn't room: unpacked, it takes about {size}, and {free} are free.", size = util::human_size(size), free = util::human_size(free)).into()
}

/// The same as `plain`, with what all of it takes if the disk is full.
fn short_of(e: &std::io::Error, at: &Path, size: u64) -> String {
    match e.raw_os_error() {
        Some(libc::ENOSPC | libc::EDQUOT) => no_room(size, at.ancestors().find(|d| d.is_dir()).and_then(bundle::free_space).unwrap_or(0)),
        _ => plain(e, at),
    }
}

/// Copy a file or folder. It ends early, with an error, when the player has had enough.
pub fn copy(ctx: &Ctx, from: &Path, to: &Path) -> std::io::Result<()> {
    let stop = || if ctx.cancelled() { Err(std::io::Error::other(t!("cancelled"))) } else { Ok(()) };
    stop()?;
    let m = from.symlink_metadata()?;
    if m.is_symlink() {
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
    }
    if !m.is_dir() {
        let (mut a, mut b) = (std::fs::File::open(from)?, std::fs::File::options().write(true).create_new(true).open(to)?);
        let mut part = vec![0u8; 1 << 20];
        loop {
            stop()?;
            let n = a.read(&mut part)?;
            if n == 0 {
                break;
            }
            std::io::Write::write_all(&mut b, &part[..n])?;
        }
        let _ = b.set_permissions(m.permissions());
        let _ = m.modified().and_then(|t| b.set_modified(t));
        return Ok(());
    }
    std::fs::create_dir_all(to)?;
    std::fs::read_dir(from)?.try_for_each(|e| e.and_then(|e| copy(ctx, &e.path(), &to.join(e.file_name()))))
}

/// Unpack it for a moment into a folder in `home`, which goes again: `then` gets that folder and a name for what is in it,
/// and moves what is to stay. It is told too whether something in the archive couldn't be taken (a link that leads out of it).
pub fn unpack_in<T>(ctx: &Ctx, p: &Path, home: &Path, then: &dyn Fn(&Path, &str, bool) -> Result<T, String>) -> Result<T, String> {
    let file = name_of(p);
    ctx.step(t!("Unpacking {title}", title = file));
    let (tool, all) = list(p)?;
    if all.iter().any(|e| e.locked) {
        return Err(t!("{file} is damaged, or locked with a password", file));
    }
    let links: Vec<PathBuf> = all.iter().filter(|e| e.link).map(|e| PathBuf::from(e.name.trim_end_matches('/'))).collect();
    let bad = |e: &&Entry| {
        let n = Path::new(&e.name);
        e.name.contains('\0') || bundle::safe_relative(&e.name).is_none_or(|r| r.as_os_str().is_empty()) || n.ancestors().skip(1).any(|a| links.iter().any(|l| l == a))
    };
    if let Some(e) = all.iter().find(bad) {
        return Err(t!("a file that can't be put anywhere safe: {file}", file = e.name));
    }
    if all.len() > MOST {
        return Err(t!("there are too many files in {file}", file));
    }
    let total: u64 = all.iter().fold(0, |n, e| n.saturating_add(e.size));
    if let Some(free) = bundle::free_space(home).filter(|f| *f < total.saturating_add(256 << 20)) {
        return Err(no_room(total, free));
    }
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let stem = stem.strip_suffix(".part1").or(stem.strip_suffix(".part01")).unwrap_or(&stem).trim_start_matches('.').to_string();
    clean();
    let coming = Coming::new(home)?;
    let dir = &coming.all;
    std::fs::create_dir(dir).map_err(|e| plain(&e, home))?;
    match tool {
        None => of_zip(ctx, p, dir, total)?,
        Some(t) => {
            let mut c = command(t);
            if t == "unrar" {
                c.args(["x", "-p-", "-cfg-", "-o-", "-y", "-idq", "--"]).arg(p).arg(format!("{}/", dir.display()));
            } else {
                c.args(["x", "-p-", "-y", "-bd"]).arg(format!("-o{}", dir.display())).arg("--").arg(p);
            }
            wait(ctx, c.stdout(Stdio::null()), dir, total)?;
        }
    }
    // a folder with everything in it is the game's; else one is made
    let mut top = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let (from, name) = match (top.next(), top.next()) {
        (Some(d), None) if d.symlink_metadata().is_ok_and(|m| m.is_dir()) => {
            // (under a name that no link in it can know: "../Kites" would lead to another game's folder once this is "Kites (2)")
            let from = dir.join(random());
            std::fs::rename(&d, &from).map_err(|e| plain(&e, &d))?;
            (from, name_of(&d).trim_start_matches('.').to_string())
        }
        (None, _) => return Err(t!("{file} is damaged, or locked with a password", file)),
        _ => (dir.clone(), stem),
    };
    let cut = tidy(&from)?;
    then(&from, &name, cut)
}

/// Until a program has unpacked it, or the player has had enough.
fn wait(ctx: &Ctx, c: &mut Command, dir: &Path, total: u64) -> Result<(), String> {
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let mut n = 0u32;
    loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            let free = bundle::free_space(dir).filter(|f| *f < 16 << 20);
            return if s.success() { Ok(()) } else if let Some(free) = free { Err(no_room(total, free)) } else { Err(t!("it couldn't be unpacked: it may be damaged, or locked with a password").into()) };
        }
        let over = n % 20 == 19 && {
            let is = crate::sizes::folder_size(dir);
            ctx.progress((total > 0).then(|| (is as f32 / total as f32).min(1.0)));
            // (more than it said it has)
            is > total.saturating_mul(2).saturating_add(256 << 20)
        };
        if ctx.cancelled() || over {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if over { t!("it couldn't be unpacked: it may be damaged, or locked with a password") } else { t!("cancelled") }.into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        n += 1;
    }
}

fn of_zip(ctx: &Ctx, p: &Path, dir: &Path, total: u64) -> Result<(), String> {
    let mut z = open(p)?;
    let mut done = 0u64;
    let mut links = Vec::new();
    for i in 0..z.len() {
        if ctx.cancelled() {
            return Err(t!("cancelled").into());
        }
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().map_err(|e| e.to_string())?.replace('\\', "/");
        let to = dir.join(bundle::safe_relative(&name).ok_or_else(|| t!("a file that can't be put anywhere safe: {file}", file = name))?);
        // (a file and a folder of one name, or two files)
        let bad = |e: std::io::Error| if [Some(libc::EEXIST), Some(libc::ENOTDIR), Some(libc::EISDIR)].contains(&e.raw_os_error()) {
            t!("{file} is damaged, or locked with a password", file = name_of(p)).into()
        } else {
            short_of(&e, &to, total)
        };
        if f.is_dir() || name.ends_with('/') {
            std::fs::create_dir_all(&to).map_err(bad)?;
            continue;
        }
        std::fs::create_dir_all(to.parent().unwrap_or(dir)).map_err(bad)?;
        if f.is_symlink() {
            let mut text = String::new();
            f.take(4096).read_to_string(&mut text).map_err(bad)?;
            links.push((to, text));
            continue;
        }
        // (never more than it said: the room was counted by that)
        let size = f.size();
        let mut out = std::fs::File::options().write(true).create_new(true).open(&to).map_err(bad)?;
        let mut b = vec![0u8; 1 << 20];
        let mut left = size;
        loop {
            // (what can't be read here is the archive's fault)
            let n = f.read(&mut b).map_err(|_| t!("{file} is damaged, or locked with a password", file = name_of(p)))?;
            if n == 0 {
                break;
            }
            left = left.checked_sub(n as u64).ok_or_else(|| t!("{file} is damaged, or locked with a password", file = name_of(p)))?;
            std::io::Write::write_all(&mut out, &b[..n]).map_err(bad)?;
            done += n as u64;
            ctx.progress((total > 0).then(|| done as f32 / total as f32));
            if ctx.cancelled() {
                return Err(t!("cancelled").into());
            }
        }
        if let Some(t) = f.last_modified().and_then(|t| bundle::file_time(t)) {
            let _ = out.set_modified(t);
        }
    }
    for (at, to) in links {
        let _ = std::os::unix::fs::symlink(to, at);
    }
    Ok(())
}

/// No link that leads out of it stays, nothing runs that the player hasn't allowed, and everything can be read and deleted.
/// Whether a link had to go is said.
pub fn tidy(dir: &Path) -> Result<bool, String> {
    let real = dir.canonicalize().map_err(|e| e.to_string())?;
    let (mut todo, mut cut) = (vec![dir.to_path_buf()], false);
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let (p, Ok(m)) = (e.path(), e.path().symlink_metadata()) else { continue };
            if m.is_symlink() {
                let inside = std::fs::read_link(&p).is_ok_and(|t| t.is_relative()) && p.canonicalize().is_ok_and(|t| t.starts_with(&real));
                if !inside {
                    cut = true;
                    std::fs::remove_file(&p).map_err(|e| plain(&e, &p))?;
                }
            } else if m.is_dir() {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
                todo.push(p);
            } else if m.is_file() {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644));
            } else {
                std::fs::remove_file(&p).map_err(|e| plain(&e, &p))?;
            }
        }
    }
    Ok(cut)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::AtomicBool;
    use std::sync::{mpsc, Arc};

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pogue-archives-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// `files` of zeros; each says in the archive's list that it has `says` bytes.
    fn zip_of(at: &Path, files: usize, size: usize, says: Option<u32>) -> PathBuf {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for n in 0..files {
            z.start_file(format!("Kites/{n}.iso"), zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(&vec![0; size]).unwrap();
        }
        let mut b = z.finish().unwrap().into_inner();
        if let Some(says) = says {
            for at in (0..b.len() - 4).filter(|i| b[*i..*i + 4] == *b"PK\x01\x02").collect::<Vec<_>>() {
                b[at + 24..at + 28].copy_from_slice(&says.to_le_bytes());
            }
        }
        let f = at.join("Kites.zip");
        std::fs::write(&f, b).unwrap();
        f
    }

    fn there(d: &Path) -> usize {
        std::fs::read_dir(d).unwrap().count()
    }

    #[test]
    fn nothing_is_left_of_one_that_lies_is_too_large_or_is_cancelled() {
        let d = folder("bad");
        // more than it says it has
        let f = zip_of(&d, 1, 5 << 20, Some(1000));
        assert_eq!(size_with_game(&f), Ok(Some(1000)));
        let said = unpack_to(&Ctx::quiet(), &f, &d);
        assert!(said.is_err(), "{said:?}");
        assert_eq!(there(&d), 1);
        // a small file that says it is larger than any disk
        let f = zip_of(&d, 20_000, 1, Some(u32::MAX - 1));
        assert!(size_with_game(&f).unwrap().unwrap() > 70 << 40);
        assert!(unpack_to(&Ctx::quiet(), &f, &d).unwrap_err().contains("There isn't room"));
        assert_eq!(there(&d), 1);
        // cancelled
        let f = zip_of(&d, 3, 1 << 20, None);
        let (tx, _rx) = mpsc::channel();
        assert_eq!(unpack_to(&Ctx::watched(tx, Arc::new(AtomicBool::new(true))), &f, &d).unwrap_err(), t!("cancelled").to_string());
        assert_eq!(there(&d), 1);
        // and as it should be: what is there already isn't touched
        std::fs::create_dir(d.join("Kites")).unwrap();
        assert_eq!(unpack_to(&Ctx::quiet(), &f, &d).unwrap(), d.join("Kites (2)"));
        assert_eq!((there(&d.join("Kites")), there(&d.join("Kites (2)"))), (0, 3));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn why_one_cant_be_opened() {
        let d = folder("why");
        let f = d.join("a.zip");
        std::fs::write(&f, "no archive").unwrap();
        assert!(size_with_game(&f).unwrap_err().contains("a.zip is damaged"));
        let mut z = zip::ZipWriter::new(std::fs::File::create(&f).unwrap());
        z.start_file("letters/one.doc", zip::write::SimpleFileOptions::default()).unwrap();
        z.finish().unwrap();
        assert_eq!(size_with_game(&f), Ok(None));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
