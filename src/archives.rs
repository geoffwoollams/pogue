//! Games in archives (zip, 7z, rar) that lie in a watched folder. One with a game in it is offered for installing; only
//! when the player asks is it unpacked, into a folder beside it. The archive stays.
//!
//! What is in an archive may be made to do harm: nothing is unpacked from one with a name that leads out of its folder, and
//! no link that leads out of it stays. It is unpacked to a hidden folder first, so that nothing half done is taken for a game.
use crate::consoles::{detect, Console};
use crate::jobs::Ctx;
use crate::{bundle, gamesdir, util, wingames};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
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

/// The console whose updates are all there is in it, by their names. (What is said about them beside them is no matter.)
pub fn only_updates(p: &Path) -> Option<Console> {
    let (_, all) = list(p).ok()?;
    let text = |f: &Path| ["txt", "nfo", "url", "htm", "html", "jpg", "png"].contains(&ext(f).as_str());
    let update = |f: &Path| f.file_name().is_some_and(|n| detect::is_update_name(&n.to_string_lossy()))
        || f.parent().and_then(Path::file_name).is_some_and(|d| d.eq_ignore_ascii_case("000b0000")) && ext(f).is_empty();
    let mut files = all.iter().filter(|e| !e.folder).filter(|e| !text(Path::new(&e.name))).peekable();
    (files.peek().is_some() && files.all(|e| !e.link && update(Path::new(&e.name)))).then_some(Console::Xbox360)
}

fn any_game(all: &[Entry], console: Option<&str>) -> bool {
    let files = || all.iter().filter(|e| !e.folder && !e.link).map(|e| Path::new(&e.name));
    // these say by their name what they are
    let sure = |f: &Path| ["iso", "chd", "cue", "gdi", "cdi", "rvz", "wbfs", "gcz", "gcm", "wia", "ciso", "cso", "pbp", "ccd", "mds", "nes", "sfc", "smc", "z64", "n64", "v64", "gb",
                           "gbc", "gba", "nds", "sms", "smd", "swf", "dcr", "apk", "xapk", "appimage", "edat"].contains(&ext(f).as_str())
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
/// until this is done, so that another Pogue tells it from one that was left half done.
struct Coming {
    dir: PathBuf,
    note: PathBuf,
    _lock: util::Alone,
}

const NOTES: &str = "unpacking-";

/// Whether this is such a folder itself, not one in it.
pub fn is_unpacking(dir: &Path) -> bool {
    name_of(dir).starts_with(UNPACKING)
}

fn random() -> String {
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
        let (dir, note) = (home.join(format!("{UNPACKING}{id}")), notes().join(format!("{NOTES}{id}")));
        let lock = util::alone_unless(&format!("{NOTES}{id}"), &|| true)?.ok_or_else(|| note.display().to_string())?;
        let bad = |e: std::io::Error| format!("{}: {e}", dir.display());
        let made = std::fs::create_dir(&dir).and_then(|()| dir.symlink_metadata());
        let written = made.and_then(|m| std::fs::write(&note, serde_json::json!([dir, m.ino()]).to_string()));
        if let Err(e) = written {
            let _ = std::fs::remove_dir(&dir);
            let _ = std::fs::remove_file(&note);
            return Err(bad(e));
        }
        Ok(Coming { dir, note, _lock: lock })
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        let _ = std::fs::remove_file(&self.note);
    }
}

/// What a Pogue that has ended left half done: only the folders that one noted, as long as they are the same.
fn clean() {
    for e in std::fs::read_dir(notes()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with(NOTES) {
            continue;
        }
        let Ok(Some(_lock)) = util::alone_unless(&name, &|| true) else { continue };
        let Ok((dir, inode)) = std::fs::read(e.path()).map_err(|e| e.to_string()).and_then(|d| serde_json::from_slice::<(PathBuf, u64)>(&d).map_err(|e| e.to_string())) else {
            let _ = std::fs::remove_file(e.path());
            continue;
        };
        let is = dir.symlink_metadata();
        if is.as_ref().is_ok_and(|m| m.is_dir() && m.ino() == inode) && name_of(&dir).starts_with(UNPACKING) {
            let _ = std::fs::remove_dir_all(&dir);
        }
        // (one on a disk that isn't there now stays noted)
        if dir.symlink_metadata().is_err() && dir.parent().is_some_and(Path::is_dir) || is.is_ok_and(|m| m.ino() != inode) {
            let _ = std::fs::remove_file(e.path());
        }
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
    unpack_in(ctx, p, home, &|from, name| {
        let name = if name.is_empty() || gamesdir::named(name.as_ref()).is_some() { format!("{name} game").trim().to_string() } else { name.to_string() };
        for n in 1u32.. {
            let to = home.join(if n == 1 { name.clone() } else { format!("{name} ({n})") });
            // (made here, so that nobody else takes it; what is moved takes the place of an empty folder)
            match std::fs::create_dir(&to) {
                Ok(()) => {
                    let all = crate::removal::all_in(from).unwrap_or_default();
                    std::fs::rename(from, &to).map_err(|e| {
                        let _ = std::fs::remove_dir(&to);
                        format!("{}: {e}", to.display())
                    })?;
                    crate::removal::note(&to, &all, false);
                    return Ok(to);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("{}: {e}", to.display())),
            }
        }
        unreachable!()
    })
}

/// Unpack it for a moment into a folder in `home`, which goes again: `then` gets that folder and a name for what is in it,
/// and moves what is to stay.
pub fn unpack_in<T>(ctx: &Ctx, p: &Path, home: &Path, then: &dyn Fn(&Path, &str) -> Result<T, String>) -> Result<T, String> {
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
        return Err(t!("There isn't room: unpacked, it takes about {size}, and {free} are free.", size = util::human_size(total), free = util::human_size(free)));
    }
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let stem = stem.strip_suffix(".part1").or(stem.strip_suffix(".part01")).unwrap_or(&stem).trim_start_matches('.').to_string();
    clean();
    let coming = Coming::new(home)?;
    let dir = &coming.dir;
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
            std::fs::rename(&d, &from).map_err(|e| format!("{}: {e}", d.display()))?;
            (from, name_of(&d).trim_start_matches('.').to_string())
        }
        (None, _) => return Err(t!("{file} is damaged, or locked with a password", file)),
        _ => (dir.clone(), stem),
    };
    tidy(&from)?;
    then(&from, &name)
}

/// Until a program has unpacked it, or the player has had enough.
fn wait(ctx: &Ctx, c: &mut Command, dir: &Path, total: u64) -> Result<(), String> {
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let mut n = 0u32;
    loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            return if s.success() { Ok(()) } else { Err(t!("it couldn't be unpacked: it may be damaged, or locked with a password").into()) };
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
        let bad = |e: std::io::Error| format!("{name}: {e}");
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
            let n = f.read(&mut b).map_err(bad)?;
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
fn tidy(dir: &Path) -> Result<(), String> {
    let real = dir.canonicalize().map_err(|e| e.to_string())?;
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let (p, Ok(m)) = (e.path(), e.path().symlink_metadata()) else { continue };
            if m.is_symlink() {
                let inside = std::fs::read_link(&p).is_ok_and(|t| t.is_relative()) && p.canonicalize().is_ok_and(|t| t.starts_with(&real));
                if !inside {
                    std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                }
            } else if m.is_dir() {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
                todo.push(p);
            } else if m.is_file() {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644));
            } else {
                std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            }
        }
    }
    Ok(())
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
