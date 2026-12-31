//! A customer's saves: what goes from a session to the owner's desk, and is put in place in their next one at any computer.
//!
//! All that a session changed is in its own folder already: the consoles' data, and the layers over everything else (layer.rs).
//! Taken from there is what is a save, by the same rules in both directions: for each game a folder of files, named by the kind of
//! place they belong in. The protocol crate keeps them until the desk has them, and brings them. What comes back was on a
//! visitor's computer, so nothing in it is believed: every name and size is looked at, no program is taken, and it can only get
//! into the folder of the session it is for.
use super::{layer, place_of, places_of, session_dir, Place};
use crate::consoles::{Console, Known};
use crate::downloads::Installed;
use pogue_arcade_protocol::saves::MOST_FILES;
use pogue_arcade_protocol::station::Came;
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// More than this in the game's own folder is one of the game's files, changed by an update of its own.
const MOST_BESIDE: u64 = 64 << 20;
const REGISTRY: [&str; 2] = ["user.reg", "system.reg"];

enum What {
    File(PathBuf),
    Text(String),
}

struct Found {
    /// What kind of place it goes to, and the path in it.
    place: String,
    what: What,
}

// --------------------------------------------------------------------------------------------------------- what is a save

/// Folders with nothing of the player's progress in them, whatever they are in.
const NOT_KEPT: &[&str] = &["cache", "caches", "code cache", "gpucache", "shadercache", "shader cache", "shadercaches", "d3dscache", "dxcache", "glcache", "pipelinecache", "webcache",
    "service worker", "logs", "log", "crashes", "crashdumps", "crash dumps", "crash reports", "crashreports", "crashpad", "temp", "tmp", "tempstate", "localcache", "inetcache",
    "inetcookies", "cookies", "history", "__pycache__", "blob_storage", "start menu",
    // (who is signed in to a shop, and its launcher's own things)
    "steam", "epic", "epicgameslauncher", "epic games launcher", "ubisoft game launcher", "origin", "electronic arts desktop", "ea desktop", "battle.net", "battle.net_components",
    "social club", "gog.com", "goggalaxy", "xboxlive", "credentials", "crypto", "protect", "vault", "autostart", "systemd", "applications", "mozilla", "chromium", "google-chrome",
    ".ssh", ".gnupg", ".pki", ".mozilla", ".steam", ".cache", ".nv", ".local/state", "keyrings", "dconf", "pogue", "uwp-manager", "trash", "recently-used.xbel"];
const NOT_ENDINGS: &[&str] = &["log", "dmp", "mdmp", "etl", "tmp", "trace"];
const PROGRAMS: &[&str] = &["exe", "dll", "com", "scr", "bat", "cmd", "ps1", "vbs", "vbe", "wsf", "wsh", "msi", "msp", "lnk", "url", "pif", "cpl", "sys", "drv", "ocx", "vxd", "386", "hta",
    "inf", "reg", "jar", "sh", "so", "desktop", "appimage", "py", "pyc", "pyo", "elf", "asi", "node"];

fn ending(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |(_, e)| e)
}

/// Whether something at this place can be a save, by its name.
fn may_be(place: &str) -> bool {
    let lower = place.to_lowercase();
    if let Some(file) = lower.strip_prefix("registry/") {
        return REGISTRY.iter().any(|r| r.strip_suffix(".reg") == Some(file));
    }
    let mut parts: Vec<&str> = lower.split('/').collect();
    let (Some(name), Some(kind)) = (parts.pop(), (!parts.is_empty()).then(|| parts.remove(0))) else { return false };
    if PROGRAMS.contains(&ending(name)) || name.contains(".so.") || NOT_ENDINGS.contains(&ending(name)) || ["output_log.txt", "desktop.ini", "thumbs.db"].contains(&name) {
        return false;
    }
    let rest = parts.join("/");
    let within = |d: &str| rest == d || rest.strip_prefix(d).is_some_and(|r| r.starts_with('/'));
    match kind {
        "console" => true,
        // (a Store app's own folders have such names, and are looked at one by one)
        "user" if within("appdata/local/wine-pogue/titlestorage") => true,
        "user" => !["appdata/local/microsoft", "appdata/roaming/microsoft", "appdata/locallow/microsoft", "appdata/local/programs", "appdata/local/wine-pogue"].iter().any(|d| within(d))
            && !parts.iter().any(|p| NOT_KEPT.contains(p)) && !within("appdata/local/packages") | store_part(&parts),
        "all" => !within("microsoft") && !within("package cache") && !parts.iter().any(|p| NOT_KEPT.contains(p)),
        "home" => !parts.is_empty() && !parts.iter().any(|p| NOT_KEPT.contains(p)) && !within(".local/state") && (within(".local/share") || within(".config") || rest.starts_with('.')),
        "game" => !parts.iter().any(|p| NOT_KEPT.contains(p)),
        _ => false,
    }
}

/// AppData/Local/Packages/<app>/<one of its own folders>/…: all but those for temporary files.
fn store_part(parts: &[&str]) -> bool {
    parts.len() >= 5 && parts[..3] == ["appdata", "local", "packages"] && !["ac", "tempstate", "localcache", "temp"].contains(&parts[4])
}

/// Whether something that starts so is a program, whatever it is called.
fn is_program(start: &[u8]) -> bool {
    start.starts_with(b"MZ") || start.starts_with(b"\x7fELF") || start.starts_with(b"#!")
}

/// Which of a game's places a name is in, for one that isn't a console's.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Store,
    Windows,
    Old,
    Linux,
}

/// The places of a game: what they are called in the file, and where they are at this computer.
struct Places {
    kind: Kind,
    /// The prefix whose registry the game has.
    registry: Option<PathBuf>,
    all: Vec<(String, PathBuf)>,
    /// Of a Store app: the only folder of the user's that is its own.
    app: Option<PathBuf>,
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

impl Places {
    fn of(id: &str) -> Option<Places> {
        use crate::others::Source;
        let native = id.split_once(':').map_or("", |i| i.1);
        let mut all = Vec::new();
        let (mut prefix, mut registry, mut app) = (None, None, None);
        let kind = match crate::others::source_of(id) {
            Some(Source::Linux) => {
                let k = Console::Linux.known(native)?;
                let folder = k.within.clone().or_else(|| if k.path.is_dir() { Some(k.path.clone()) } else { k.path.parent().map(Path::to_path_buf) })?;
                all.push(("game".to_string(), real(&folder)));
                all.push(("home".to_string(), real(&crate::paths::home())));
                Kind::Linux
            }
            Some(Source::Windows) => {
                let g = crate::wingames::load(native)?;
                all.push(("game".to_string(), real(&crate::bundle::game_root(&g))));
                prefix = Some(g.prefix.clone());
                registry = Some(crate::runners::prefix::runs_in(&g));
                if g.kind() == crate::wingames::GameKind::Windows { Kind::Windows } else { Kind::Old }
            }
            Some(_) => return None,
            None => {
                let a = crate::run_mode::quick_app(id)?;
                app = Some(real(&a.data_dir));
                prefix = Some(a.prefix);
                Kind::Store
            }
        };
        if let Some(p) = &prefix {
            if let Some(user) = crate::saves::user_dir(p) {
                // (a folder of the user's may be a link to one in the home folder)
                let links = std::fs::read_dir(&user).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_symlink()) && e.path().is_dir());
                all.extend(links.map(|e| (format!("user/{}", e.file_name().to_string_lossy()), real(&e.path()))));
                all.push(("user".into(), real(&user)));
            }
            all.push(("all".into(), real(&p.join("drive_c/ProgramData"))));
        }
        Some(Places { kind, registry: registry.or(prefix), all, app })
    }

    /// What a file is called in the saves; None: it isn't one.
    fn name(&self, at: &Path) -> Option<String> {
        let (name, dir) = self.all.iter().filter(|(_, d)| at.starts_with(d)).max_by_key(|(_, d)| d.components().count())?;
        let place = format!("{name}/{}", at.strip_prefix(dir).ok()?.to_str()?);
        let its_own = self.kind != Kind::Store || self.app.as_ref().is_some_and(|a| at.starts_with(a)) || place.to_lowercase().starts_with("user/appdata/local/wine-pogue/titlestorage/");
        (its_own && may_be(&place)).then_some(place)
    }

    /// Where that is here. (In Windows upper and lower case are the same: what is there already has the say.)
    fn find(&self, place: &str) -> Option<PathBuf> {
        let mut parts = place.split('/');
        let kind = parts.next()?;
        let mut at = self.all.iter().find(|(n, _)| n == kind)?.1.clone();
        for p in parts {
            let next = at.join(p);
            at = if self.kind == Kind::Linux || next.symlink_metadata().is_ok() {
                next
            } else {
                let same = std::fs::read_dir(&at).into_iter().flatten().flatten().find(|e| e.file_name().to_string_lossy().to_lowercase() == p.to_lowercase());
                same.map_or(next, |e| e.path())
            };
        }
        // (the owner's links are followed, as the game does)
        let there = at.ancestors().find(|a| a.exists())?;
        let at = real(there).join(at.strip_prefix(there).ok()?);
        (self.name(&at).is_some() && !at.is_dir()).then_some(at)
    }
}

// -------------------------------------------------------------------------------------------------------------- the registry

/// Sections of Wine's registry that can be a game's own: a company's or a game's, never Wine's or Windows' settings.
fn is_a_games(key: &str) -> bool {
    let lower = key.to_lowercase();
    let Some(rest) = lower.strip_prefix("software\\") else { return false };
    let rest = rest.strip_prefix("wow6432node\\").unwrap_or(rest);
    let first = rest.split('\\').next().unwrap_or_default();
    !first.is_empty() && !["microsoft", "classes", "wine", "policies", "clients", "registeredapplications", "odbc", "khronos", "wow6432node", "valve", "epic games", "gog.com",
                           "electronic arts", "ubisoft", "blizzard entertainment", "mozilla", "google", "wine-pogue", "pogue", "apple inc.", "nvidia corporation", "intel", "amd"].contains(&first)
}

/// The key of a line that begins a section.
fn key_of(line: &str) -> Option<String> {
    Some(line.strip_prefix('[')?.rsplit_once(']')?.0.replace("\\\\", "\\"))
}

fn sections(text: &str) -> BTreeMap<String, (String, Vec<&str>)> {
    sections_of(text, &is_a_games)
}

/// The sections of these keys, by the key in small letters: how it is written, and the lines of values in it.
pub(crate) fn sections_of<'a>(text: &'a str, wanted: &dyn Fn(&str) -> bool) -> BTreeMap<String, (String, Vec<&'a str>)> {
    let mut all: BTreeMap<String, (String, Vec<&str>)> = BTreeMap::new();
    let mut now: Option<String> = None;
    let mut more = false;
    for l in text.lines() {
        if let Some(k) = key_of(l).filter(|_| !more) {
            now = wanted(&k).then(|| k.to_lowercase());
            if let Some(n) = &now {
                all.insert(n.clone(), (l.rsplit_once(']').map_or(l, |x| x.0).to_string() + "]", Vec::new()));
            }
        } else if let Some((_, lines)) = now.as_ref().and_then(|n| all.get_mut(n)) {
            if more || l.starts_with(['"', '@']) {
                lines.push(l);
            }
        }
        more = l.ends_with('\\') && (more || l.starts_with(['"', '@']));
    }
    all
}

/// The games' sections that a session changed or added.
fn changed_sections(before: &str, after: &str) -> String {
    let was = sections(before);
    let mut out = String::new();
    for (k, (head, lines)) in sections(after) {
        if was.get(&k).map_or(!lines.is_empty(), |w| w.1 != lines) {
            out += &format!("{head}\n{}\n\n", lines.join("\n"));
        }
    }
    out
}

/// A registry file with these sections in place of its own.
fn with_sections(text: &str, new: &str) -> String {
    let new = sections(new);
    let mut out = String::with_capacity(text.len());
    let (mut leave, mut more) = (false, false);
    for l in text.lines() {
        if let Some(k) = key_of(l).filter(|_| !more) {
            leave = new.contains_key(&k.to_lowercase());
        }
        more = l.ends_with('\\') && (more || l.starts_with(['"', '@']));
        if !leave {
            out += l;
            out.push('\n');
        }
    }
    for (head, lines) in new.values() {
        out += &format!("\n{head} 1\n{}\n", lines.join("\n"));
    }
    out
}

// ---------------------------------------------------------------------------------------------------------- out of a session

/// A game is started in this session.
pub fn plays(session: &Path, id: &str) {
    let f = std::fs::OpenOptions::new().create(true).append(true).open(session.join("played"));
    if let Err(e) = f.and_then(|mut f| f.write_all(format!("{id}\n").as_bytes())) {
        eprintln!("pogue: arcade mode: {e}");
    }
}

fn played(session: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_to_string(session.join("played")).unwrap_or_default().lines().map(String::from).collect();
    all.sort();
    all.dedup();
    all
}

fn console_of(id: &str) -> Option<(Console, Known)> {
    let (_, native) = id.split_once(':')?;
    let c = Console::of(crate::others::source_of(id)?)?;
    Some((c, c.known(native)?))
}

fn title_of(id: &str) -> String {
    let shared = id.strip_suffix(SHARED).and_then(|k| Console::ALL.into_iter().find(|c| c.source().key() == k));
    if let Some(c) = shared {
        return t!("{console} memory cards", console = c.name()).into();
    }
    if let Some((_, k)) = console_of(id) {
        return k.name;
    }
    match id.strip_prefix("win:") {
        Some(n) => crate::wingames::load(n).map(|g| g.title),
        None => crate::run_mode::quick_app(id).map(|a| a.title().to_string()),
    }.unwrap_or_else(|| id.into())
}

/// What the games of a console share goes by its name and this.
const SHARED: &str = ":+shared";

pub(crate) fn version_of(c: Console) -> String {
    Installed::load(c.dir()).parts.get(crate::consoles::RUNTIME).map(|p| p.version.clone()).unwrap_or_default()
}

/// The files at these paths, and in these folders. A link, or a file that isn't one, isn't there.
fn files_in(dir: &Path, each: &mut dyn FnMut(PathBuf, &std::fs::Metadata) -> io::Result<()>) -> io::Result<()> {
    let m = match dir.symlink_metadata() {
        Ok(m) => m,
        Err(_) => return Ok(()),
    };
    if m.is_file() {
        return each(dir.to_path_buf(), &m);
    }
    if m.is_dir() {
        let mut all: Vec<PathBuf> = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).collect();
        all.sort();
        for p in all {
            files_in(&p, each)?;
        }
    }
    Ok(())
}

fn starts_as_program(p: &Path) -> bool {
    let mut b = Vec::new();
    std::fs::File::open(p).and_then(|f| f.take(4).read_to_end(&mut b)).is_ok() && is_program(&b)
}

fn same(a: &Path, b: &Path) -> bool {
    let (Ok(x), Ok(y)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    if x.metadata().map(|m| m.len()).ok() != y.metadata().map(|m| m.len()).ok() {
        return false;
    }
    let (mut x, mut y) = (io::BufReader::with_capacity(1 << 18, x), io::BufReader::with_capacity(1 << 18, y));
    loop {
        use std::io::BufRead;
        let n = match (x.fill_buf(), y.fill_buf()) {
            (Ok([]), Ok([])) => return true,
            (Ok(a), Ok(b)) if !a.is_empty() && !b.is_empty() => {
                let n = a.len().min(b.len());
                if a[..n] != b[..n] {
                    return false;
                }
                n
            }
            _ => return false,
        };
        x.consume(n);
        y.consume(n);
    }
}

/// The folders and files of a console game's progress in a data folder, its saved states among them.
pub(crate) fn units(c: Console, data: &Path, k: &Known) -> Vec<String> {
    let r = c.runner();
    if !r.names_folders(k) {
        return Vec::new();
    }
    let states = r.saves(data, k).into_iter().filter(|p| p.starts_with(data.join("states"))).collect();
    let mut all = r.kept(c, data, k);
    all.extend(crate::consoles::within(data, states));
    all.retain(|u| crate::history::is_inside(u));
    all.sort();
    all.dedup();
    all
}

/// All that this game's saves are in the session.
fn look(session: &Path, id: &str) -> io::Result<Vec<Found>> {
    let mut all: Vec<Found> = Vec::new();
    let shared = id.strip_suffix(SHARED).and_then(|k| Console::ALL.into_iter().find(|c| c.source().key() == k));
    let console = console_of(id);
    if let Some(c) = shared.or(console.as_ref().map(|c| c.0)) {
        let data = session.join(c.source().key()).join("data");
        let its = match &console {
            Some((_, k)) => units(c, &data, k),
            // (how loud it was goes with them)
            None => c.runner().shared().iter().copied().chain(["volume"]).map(String::from).collect(),
        };
        for u in its {
            files_in(&data.join(&u), &mut |p, _| {
                let place = p.strip_prefix(&data).ok().and_then(Path::to_str).map(|r| format!("console/{r}")).filter(|p| may_be(p));
                all.extend(place.filter(|_| !starts_as_program(&p)).map(|n| Found { place: n, what: What::File(p.clone()) }));
                Ok(())
            })?;
        }
    }
    if shared.is_none() && place_of(id) == Place::Layer {
        if let Some(places) = Places::of(id) {
            for (over, up) in layer::uppers(session, id, &places_of(id))? {
                files_in(&up, &mut |p, m| {
                    let Ok(rel) = p.strip_prefix(&up) else { return Ok(()) };
                    let at = over.join(rel);
                    let Some(place) = places.name(&at) else { return Ok(()) };
                    if place.starts_with("game/") && m.len() > MOST_BESIDE || starts_as_program(&p) || same(&p, &at) {
                        return Ok(());
                    }
                    all.push(Found { place, what: What::File(p) });
                    Ok(())
                })?;
                for f in REGISTRY {
                    let Some(at) = places.registry.as_ref().map(|p| real(&p.join(f))) else { continue };
                    let Some(now) = at.strip_prefix(&over).ok().map(|r| up.join(r)).filter(|n| n.symlink_metadata().is_ok_and(|m| m.is_file())) else { continue };
                    let text = |p: &Path| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
                    let new = changed_sections(&text(&at), &text(&now));
                    if !new.is_empty() {
                        all.push(Found { place: format!("registry/{}", f.trim_end_matches(".reg")), what: What::Text(new) });
                    }
                }
            }
        }
    }
    // (two places can lead to the same one)
    all.sort_by(|a, b| a.place.cmp(&b.place));
    all.dedup_by(|a, b| a.place == b.place);
    Ok(all)
}

/// Everything the session has to keep now: `keep` gets each game's name here, its title, what it was made with, and a folder with
/// its saves, which is gone afterwards. False: it couldn't keep them, and may be asked once more.
pub fn collect(session: &str, keep: &mut dyn FnMut(&str, &str, &str, &Path) -> bool) {
    // (one at a time: a game ended, and the owner keeps the visitor as a customer)
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = super::held(&ONE);
    let Some(folder) = session_dir(session) else { return };
    let mut ids = played(&folder);
    let consoles: std::collections::BTreeSet<&str> = ids.iter().filter_map(|i| console_of(i)).map(|(c, _)| c.source().key()).collect();
    ids.extend(consoles.into_iter().map(|c| format!("{c}{SHARED}")));
    let root = folder.join("keep");
    for id in ids {
        // (the game may be writing)
        for again in (0..5).rev() {
            let _ = std::fs::remove_dir_all(&root);
            let laid = look(&folder, &id).and_then(|all| lay(&root, &all).map(|()| !all.is_empty()));
            let made_with = console_of(&id).map(|(c, _)| version_of(c)).unwrap_or_default();
            match laid {
                Ok(false) => break,
                Ok(_) if keep(&id, &title_of(&id), &made_with, &root) => break,
                Ok(_) => {}
                Err(e) if again == 0 => eprintln!("pogue: arcade mode: the saves of {id}: {e}"),
                Err(_) => {}
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// The same files once more, in a folder of their own: nothing is copied for that.
fn lay(root: &Path, all: &[Found]) -> io::Result<()> {
    std::fs::create_dir_all(root)?;
    for f in all {
        let to = root.join(&f.place);
        std::fs::create_dir_all(to.parent().unwrap_or(root))?;
        match &f.what {
            What::Text(t) => std::fs::write(&to, t)?,
            What::File(p) => std::fs::hard_link(p, &to).or_else(|_| std::fs::copy(p, &to).map(|_| ()))?,
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------------------------- into a session

fn bad(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("these saves aren't as Pogue writes them: {why}")) // not translated: for the log
}

/// Whether these can be saves: their places and sizes.
fn check(files: &[(String, u64)], most: u64) -> io::Result<()> {
    if files.len() > MOST_FILES {
        return Err(bad("too many files"));
    }
    let mut seen = std::collections::HashSet::new();
    let mut folders = std::collections::HashSet::new();
    let mut total = 0u64;
    for (place, size) in files {
        let parts: Vec<&str> = place.split('/').collect();
        let sound = |p: &&str| !p.is_empty() && p.len() <= 255 && *p != "." && *p != ".." && !p.chars().any(|c| c.is_control() || c == '\\') && !p.ends_with([' ', '.']);
        if place.len() > 2000 || parts.len() < 2 || parts.len() > 60 || !parts.iter().all(sound) || !crate::history::is_inside(place) || !may_be(place) {
            return Err(bad("a name"));
        }
        let lower = place.to_lowercase();
        for (i, _) in lower.match_indices('/') {
            folders.insert(lower[..i].to_string());
        }
        if !seen.insert(lower) {
            return Err(bad("a name twice"));
        }
        total = total.saturating_add(*size);
    }
    if total > most {
        return Err(bad("too large"));
    }
    if seen.iter().any(|f| folders.contains(f)) {
        return Err(bad("a file that is a folder"));
    }
    Ok(())
}

/// A copy of one that came, if it is no program.
fn bring(from: &Path, to: &Path, time: i64, tell: &mut dyn FnMut(u64)) -> io::Result<()> {
    let mut f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(from)?;
    if !f.metadata()?.is_file() {
        return Err(bad("something that is no file"));
    }
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(to)?;
    let mut buf = vec![0u8; 1 << 18];
    let mut first = true;
    loop {
        let n = f.read(&mut buf)?;
        if std::mem::take(&mut first) && is_program(&buf[..n]) {
            return Err(bad("a program"));
        }
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        tell(n as u64);
    }
    let _ = out.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(time.clamp(0, 1 << 46) as u64));
    Ok(())
}

/// The folders of a path below `top`, made one by one: none may be a link. `like`: where they are without the layer, for
/// their permissions.
fn folders(top: &Path, below: &Path, like: Option<&Path>) -> io::Result<()> {
    let mut at = top.to_path_buf();
    let mut same = like.map(Path::to_path_buf);
    for part in below.components() {
        at.push(part);
        if let Some(s) = &mut same {
            s.push(part);
        }
        match at.symlink_metadata() {
            Ok(m) if m.is_dir() => continue,
            Ok(_) => return Err(bad("a folder that is something else")),
            Err(_) => std::fs::create_dir(&at)?,
        }
        let mode = same.as_ref().and_then(|s| s.metadata().ok()).map_or(0o755, |m| m.permissions().mode() & 0o777);
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(mode | 0o700))?;
    }
    Ok(())
}

/// Put a file where nothing is yet, but what Pogue itself put there.
fn place(from: &Path, top: &Path, rel: &Path, like: Option<&Path>) -> io::Result<()> {
    folders(top, rel.parent().unwrap_or(Path::new("")), like)?;
    let to = top.join(rel);
    if to.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(bad("a file that is something else"));
    }
    std::fs::set_permissions(from, std::fs::Permissions::from_mode(0o644))?;
    std::fs::rename(from, to)
}

/// Nothing of a session is there yet: what an earlier try left goes.
pub fn afresh(session: &str) {
    if let Some(f) = session_dir(session).filter(|d| super::is_folder(d)) {
        let _ = layer::delete(&f);
        let _ = std::fs::create_dir_all(&f);
    }
}

/// Put a game's saves in a session that has just begun. `Ok(false)`: this computer doesn't have the game, and they stay where
/// they are. `tell` hears how many bytes more are done.
pub fn put(session: &str, s: &Came, most: u64, tell: &mut dyn FnMut(u64)) -> io::Result<bool> {
    let folder = session_dir(session).filter(|d| super::is_folder(d)).ok_or_else(|| io::Error::other("there is no session"))?; // not translated: for the log
    let shared = s.game.strip_suffix(SHARED).and_then(|k| Console::ALL.into_iter().find(|c| c.source().key() == k));
    let console = console_of(&s.game);
    let layered = shared.is_none() && place_of(&s.game) == Place::Layer;
    let places = if layered { Places::of(&s.game) } else { None };
    if shared.is_none() && console.is_none() && places.is_none() {
        return Ok(false);
    }
    let coming = folder.join("coming");
    let _ = std::fs::remove_dir_all(&coming);
    let mut go = || -> io::Result<()> {
        std::fs::create_dir_all(&coming)?;
        let sizes = s.files.iter().map(|f| Ok((f.path.clone(), f.file.metadata()?.len()))).collect::<io::Result<Vec<_>>>()?;
        check(&sizes, most)?;
        let uppers = if layered { layer::uppers(&folder, &s.game, &places_of(&s.game))? } else { Vec::new() };
        let c = shared.or(console.as_ref().map(|c| c.0));
        // a console's: first in a data folder of their own, where what is this game's can be seen
        let (data, own) = (c.map(|c| folder.join(c.source().key()).join("data")), coming.join("data"));
        for (i, l) in s.files.iter().enumerate() {
            let from = coming.join(i.to_string());
            bring(&l.file, &from, l.time, tell)?;
            let (kind, rel) = l.path.split_once('/').ok_or_else(|| bad("a name"))?; // not translated: for the log
            match (kind, &places) {
                ("console", _) if c.is_some() => {
                    // (a state is for the version that wrote it)
                    if !rel.starts_with("states/") || c.is_some_and(|c| s.made_with == version_of(c)) {
                        std::fs::create_dir_all(&own)?;
                        place(&from, &own, Path::new(rel), None)?;
                    }
                }
                ("registry", Some(p)) => {
                    let new = String::from_utf8(std::fs::read(&from)?).map_err(|_| bad("the registry"))?;
                    let Some(at) = p.registry.as_ref().map(|p| real(&p.join(format!("{rel}.reg")))) else { return Err(bad("the registry")) };
                    std::fs::write(&from, with_sections(&String::from_utf8_lossy(&std::fs::read(&at)?), &new))?;
                    into_layer(&uppers, &from, &at)?;
                }
                (_, Some(p)) => {
                    // (one that has no place here is left out: a folder may be another's there)
                    let Some(at) = p.find(&l.path) else {
                        eprintln!("pogue: arcade mode: {} of {} has no place here", l.path, s.game); // not translated: for the log
                        continue;
                    };
                    into_layer(&uppers, &from, &at)?;
                }
                _ => return Err(bad("a place")),
            }
        }
        if let (Some(c), Some(data)) = (c, data) {
            let its: Vec<String> = match &console {
                Some((_, k)) => units(c, &own, k),
                None => c.runner().shared().iter().copied().chain(["volume"]).map(String::from).collect(),
            };
            std::fs::create_dir_all(&data)?;
            for u in its {
                files_in(&own.join(&u), &mut |p, _| p.strip_prefix(&own).map_err(io::Error::other).and_then(|rel| place(&p, &data, rel, None)))?;
            }
        }
        Ok(())
    };
    let r = go();
    let _ = std::fs::remove_dir_all(&coming);
    r?;
    if shared.is_none() {
        // (they are the session's now, as if they were made in it)
        plays(&folder, &s.game);
    }
    Ok(true)
}

fn into_layer(uppers: &[(PathBuf, PathBuf)], from: &Path, at: &Path) -> io::Result<()> {
    let (over, up) = uppers.iter().filter(|(o, _)| at.starts_with(o)).max_by_key(|(o, _)| o.components().count()).ok_or_else(|| bad("a place without a layer"))?; // not translated: for the log
    std::fs::create_dir_all(up)?;
    place(from, up, at.strip_prefix(over).map_err(io::Error::other)?, Some(over))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_a_save() {
        for good in ["user/Documents/My Games/Kites/slot1.sav", "user/AppData/LocalLow/Studio/Kites/save.dat", "user/AppData/Local/Packages/Kites_abc/LocalState/s.bin",
                     "all/Kites/save", "home/.local/share/kites/s1", "home/.config/kites/progress", "home/.kites/s", "game/SAVE/1.SAV", "console/cards/shared/card1.ps2", "registry/user"] {
            assert!(may_be(good), "{good}");
        }
        for not in ["user/AppData/Local/Kites/a.dll", "user/AppData/Local/Temp/x", "user/AppData/Roaming/Microsoft/Windows/x", "user/AppData/Local/Packages/Kites_abc/AC/x",
                    "user/AppData/Local/Packages/x", "home/.bashrc", "home/Desktop/x", "home/.config/autostart/x", "home/.ssh/known", "game/kites.exe", "game/lib.so.1", "game/logs/a", "game/a.log",
                    "registry/x/user", "registry/sam", "registry/user.reg", "elsewhere/x", "game", "", "user/AppData/Local/Steam/x", "home/.local/share/pogue/x"] {
            assert!(!may_be(not), "{not}");
        }
    }

    #[test]
    fn a_games_part_of_the_registry() {
        let before = "WINE REGISTRY Version 2\n\n[Software\\\\Studio\\\\Kites] 5\n#time=1\n\"best\"=dword:1\n\n[Software\\\\Wine\\\\DllOverrides] 5\n\"a\"=\"b\"\n";
        let after = "WINE REGISTRY Version 2\n\n[Software\\\\Studio\\\\Kites] 9\n#time=2\n\"best\"=hex:01,\\\n  02\n\n[Software\\\\Wine\\\\DllOverrides] 5\n\"a\"=\"native\"\n\n[Software\\\\New] 5\n\"x\"=\"y\"\n";
        let new = changed_sections(before, after);
        assert_eq!(new, "[Software\\\\New]\n\"x\"=\"y\"\n\n[Software\\\\Studio\\\\Kites]\n\"best\"=hex:01,\\\n  02\n\n");
        let there = with_sections(before, &(new.clone() + "[Software\\\\Wine\\\\DllOverrides]\n\"evil\"=\"x\"\n\n[Environment]\n\"PATH\"=\"x\"\n"));
        assert!(there.contains("\"a\"=\"b\"") && !there.contains("evil") && !there.contains("PATH") && !there.contains("dword:1") && there.contains("  02"));
        assert_eq!(changed_sections(before, &there), new, "the same goes out again");
        assert_eq!(changed_sections(before, before), "");
    }

    #[test]
    fn nothing_hostile_is_put_in_place() {
        const SMALL: u64 = 1000;
        let try_it = |files: &[(&str, u64)]| check(&files.iter().map(|f| (f.0.to_string(), f.1)).collect::<Vec<_>>(), SMALL).is_ok();
        assert!(try_it(&[("game/a.sav", 3), ("game/b/c", 0)]));
        for p in ["../x", "game/../../x", "/etc/x", "game//x", "game/./x", "game/a\\..\\b", "game/a\nb", "game/x.exe", "game/x.EXE", "game/x.exe.", "game/x.exe ", "nowhere/x", "game"] {
            assert!(!try_it(&[(p, 1)]), "{p:?}");
        }
        for files in [&[("game/a", 1), ("game/A", 1)][..], &[("game/a", 1), ("game/a/b", 1)], &[("game/a", 999), ("game/b", 9)], &[("game/a", u64::MAX), ("game/b", 9)]] {
            assert!(!try_it(files), "{files:?}");
        }
        let many: Vec<_> = (0..=MOST_FILES).map(|i| (format!("game/{i}"), 0)).collect();
        assert!(check(&many, SMALL).is_err());
        let d = std::env::temp_dir().join(format!("pogue-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("x"), "x").unwrap();
        std::fs::write(d.join("program"), "MZ and more").unwrap();
        std::os::unix::fs::symlink("/", d.join("link")).unwrap();
        std::os::unix::fs::symlink(d.join("x"), d.join("to-x")).unwrap();
        let mut n = 0;
        let mut brought = |name: &str| { n += 1; bring(&d.join(name), &d.join(format!("out{n}")), 5000, &mut |_| {}) };
        assert!(brought("x").is_ok() && brought("program").is_err() && brought("to-x").is_err());
        assert_eq!(std::fs::metadata(d.join("out1")).unwrap().modified().unwrap(), std::time::UNIX_EPOCH + std::time::Duration::from_secs(5));
        // a folder that is a link is never gone through
        assert!(place(&d.join("x"), &d, Path::new("link/tmp/pogue-was-here"), None).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
