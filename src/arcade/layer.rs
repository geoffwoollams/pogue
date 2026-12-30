//! What a visitor's game writes, whatever kind of game it is: into a layer over the owner's files, which goes with the session.
//!
//! Before the game starts, its `--run` process moves into a view of the disk of its own (user and mount namespaces, which need
//! no administrator) with an overlay over the home folder, other disks mounted in it, and the places outside it that the game
//! uses. The game and Wine see everything where it always is, but what they change is in `sessions/<id>/layers/<game>`. Linux makes no
//! overlay over a folder with a disk mounted somewhere below it: there, each folder beside the way to that disk gets one of its own
//! (`Split`). Other disks can't be written to, nor arcade mode's own files; of the session a game has only what is its own, and what the owner set for arcade
//! mode isn't there, nor the services of the desktop but for picture, sound and controllers. The `--run` process writes its logs,
//! markers and records by folders of their own (`real`), and has the rest done outside (keeper.rs).
//!
//! The library isn't in that view: what it starts for a running game goes in by `join`.
use crate::paths;
use std::ffi::{CStr, CString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

/// A mounted file system, from /proc/self/mountinfo.
#[derive(Debug, PartialEq, Clone)]
struct Mounted {
    at: PathBuf,
    kind: String,
    from: String,
    read_only: bool,
}

fn mounted(info: &str) -> Vec<Mounted> {
    let plain = |s: &str| {
        let mut out = Vec::new();
        let b = s.as_bytes();
        let mut i = 0;
        while i < b.len() {
            // (a space is \040)
            match b.get(i + 1..i + 4).filter(|_| b[i] == b'\\').and_then(|o| u8::from_str_radix(std::str::from_utf8(o).ok()?, 8).ok()) {
                Some(c) => { out.push(c); i += 4; }
                None => { out.push(b[i]); i += 1; }
            }
        }
        PathBuf::from(std::ffi::OsStr::from_bytes(&out))
    };
    info.lines().filter_map(|l| {
        let (a, b) = l.split_once(" - ")?;
        let (a, mut b) = (a.split(' ').collect::<Vec<_>>(), b.split(' '));
        Some(Mounted { at: plain(a.get(4)?), read_only: a.get(5)?.split(',').any(|o| o == "ro"), kind: b.next()?.into(), from: b.next()?.into() })
    }).collect()
}

impl Mounted {
    /// Files on a disk or in the network, and not something the system shows as files.
    fn has_files(&self) -> bool {
        const NONE: [&str; 20] = ["proc", "sysfs", "devtmpfs", "devpts", "tmpfs", "cgroup", "cgroup2", "securityfs", "debugfs", "tracefs", "configfs", "fusectl", "mqueue", "hugetlbfs",
                                  "pstore", "bpf", "autofs", "efivarfs", "binfmt_misc", "nsfs"];
        !NONE.contains(&self.kind.as_str()) && !self.kind.starts_with("fuse.portal") && !self.kind.starts_with("fuse.gvfs")
    }
}

/// What gets a layer over it, the outer ones first, and which other mounts are only to be read.
fn plan(home: &Path, needed: &[PathBuf], mounts: &[Mounted]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut over = vec![home.to_path_buf()];
    let inside = |over: &[PathBuf], p: &Path| over.iter().any(|o| p.starts_with(o));
    // (a folder kept in memory, too, where it is mounted in another's)
    let below = |over: &[PathBuf]| mounts.iter().filter(|m| (m.has_files() || m.kind == "tmpfs") && inside(over, &m.at)).map(|m| m.at.clone()).collect::<Vec<_>>();
    over.extend(below(&over));
    for p in needed {
        // (one inside the home folder may be on a disk mounted there, which is among them already)
        if inside(&over, p) {
            continue;
        }
        let at = mounts.iter().filter(|m| p.starts_with(&m.at)).map(|m| m.at.as_path()).max_by_key(|m| m.components().count()).unwrap_or(Path::new("/"));
        // (the system's own disk: only the folder in it, /opt or /srv)
        let first = |p: &Path| p.components().take(2).collect::<PathBuf>();
        let system = |p: &Path| ["/", "/usr", "/etc", "/tmp", "/var", "/run", "/dev", "/proc", "/sys", "/boot"].iter().any(|s| p == Path::new(s));
        let top = if at == Path::new("/") { first(p) } else { at.to_path_buf() };
        over.push(if system(&top) { p.clone() } else { top });
    }
    // (one in another keeps to it, unless it is a mount of its own)
    let is_mount = |p: &Path| mounts.iter().any(|m| m.at == p);
    let all = over.clone();
    over.retain(|o| is_mount(o) || o == home || !all.iter().any(|a| a != o && o.starts_with(a)));
    over.extend(below(&over));
    let mut seen = std::collections::HashSet::new();
    over.retain(|o| seen.insert(o.clone()));
    over.sort_by_key(|o| o.components().count());
    let shut = mounts.iter().filter(|m| m.has_files() && !m.read_only && m.at != Path::new("/") && !inside(&over, &m.at) && !home.starts_with(&m.at)).map(|m| m.at.clone()).collect();
    (over, shut)
}

/// A folder that other disks are mounted in, or below: it can't have one layer over all of it. Its layer is over a copy of the folders
/// on the way there, with the files right in them; what else is in those gets a layer for each folder.
#[derive(Debug, Default, PartialEq)]
struct Split {
    /// The folders on the way, the folder itself first.
    way: Vec<PathBuf>,
    /// The folders beside it.
    beside: Vec<PathBuf>,
    /// Files and links right in those on the way. (No sockets: something else listens there.)
    files: Vec<PathBuf>,
    /// What is mounted there or has a layer of its own, but not what is below another of them. One without a layer (what the system or
    /// a service shows as files) isn't there for games.
    at: Vec<PathBuf>,
}

impl Split {
    /// None: nothing is mounted below it.
    fn of(top: &Path, over: &[PathBuf], mounts: &[Mounted]) -> io::Result<Option<Split>> {
        let is = |p: &Path| !matches!(p.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound);
        let below = |p: &Path| p != top && p.starts_with(top) && is(p);
        if !mounts.iter().any(|m| below(&m.at)) {
            return Ok(None);
        }
        let mut at: Vec<PathBuf> = mounts.iter().map(|m| &m.at).chain(over).filter(|p| below(p)).cloned().collect();
        at.sort();
        at.dedup();
        let all = at.clone();
        at.retain(|p| !all.iter().any(|a| a != p && p.starts_with(a)));
        let mut s = Split { way: vec![top.to_path_buf()], at, ..Split::default() };
        let mut i = 0;
        while let Some(d) = s.way.get(i).cloned() {
            i += 1;
            for f in std::fs::read_dir(&d)? {
                let f = f?;
                let p = f.path();
                if s.at.contains(&p) {
                } else if s.at.iter().any(|a| a.starts_with(&p)) {
                    s.way.push(p);
                } else {
                    let kind = f.file_type()?;
                    if kind.is_dir() { s.beside.push(p) } else if kind.is_file() || kind.is_symlink() { s.files.push(p) }
                }
            }
        }
        Ok(Some(s))
    }

    /// Lay the copy at `low`. The files that are too large for it, or can't be read, are returned: they are shown as they are.
    fn lay(&self, top: &Path, low: &Path, part: &Path) -> io::Result<Vec<PathBuf>> {
        use std::os::unix::fs::PermissionsExt;
        let to = |p: &Path| p.strip_prefix(top).map(|r| low.join(r)).map_err(io::Error::other);
        for d in &self.way {
            std::fs::create_dir_all(to(d)?)?;
            std::fs::set_permissions(to(d)?, std::fs::Permissions::from_mode(d.metadata()?.permissions().mode() & 0o777 | 0o700))?;
        }
        for d in &self.beside {
            std::fs::create_dir_all(to(d)?)?;
        }
        for p in &self.at {
            // (a file can have another over it, too)
            if p.symlink_metadata().map_or(true, |m| m.is_dir()) { std::fs::create_dir_all(to(p)?)? } else { std::fs::write(to(p)?, "")? }
        }
        let (mut shown, mut left) = (Vec::new(), MOST_COPIED_IN_ALL);
        for f in &self.files {
            let (to, m) = (to(f)?, match f.symlink_metadata() {
                // (gone since)
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                m => m?,
            });
            let there = to.symlink_metadata().ok();
            if m.is_symlink() {
                if there.is_none() {
                    std::os::unix::fs::symlink(std::fs::read_link(f)?, &to)?;
                }
            } else if there.as_ref().is_some_and(|t| t.len() == m.len()) {
                // (copied when the game was started before)
                left = left.saturating_sub(m.len());
            } else if m.len() <= MOST_COPIED.min(left) && std::fs::File::open(f).is_ok() {
                left -= m.len();
                let _ = std::fs::remove_file(part);
                std::fs::copy(f, part)?;
                // (one that nobody may write to keeps the time of the copy)
                if let (Ok(p), Ok(t)) = (std::fs::OpenOptions::new().append(true).open(part), m.modified()) {
                    let _ = p.set_modified(t);
                }
                std::fs::rename(part, &to)?;
            } else {
                if there.is_none() {
                    std::fs::write(&to, "")?;
                }
                shown.push(f.clone());
            }
        }
        Ok(shown)
    }
}

/// The largest file that is copied for `Split`, and how much of them all.
const MOST_COPIED: u64 = 16 << 20;
const MOST_COPIED_IN_ALL: u64 = 64 << 20;

fn c(s: impl AsRef<std::ffi::OsStr>) -> io::Result<CString> {
    CString::new(s.as_ref().as_bytes()).map_err(io::Error::other)
}
fn ok(r: libc::c_int) -> io::Result<()> {
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}
fn mount(from: Option<&CStr>, at: &CStr, kind: Option<&CStr>, flags: libc::c_ulong, options: Option<&CStr>) -> io::Result<()> {
    let p = |s: Option<&CStr>| s.map_or(std::ptr::null(), CStr::as_ptr);
    ok(unsafe { libc::mount(p(from), at.as_ptr(), p(kind), flags, p(options).cast()) })
}
/// A folder as it is now, whatever is mounted over it later.
fn hold(p: &Path) -> io::Result<OwnedFd> {
    use std::os::unix::fs::OpenOptionsExt;
    Ok(std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_DIRECTORY).open(p)?.into())
}
fn held(fd: &OwnedFd) -> String {
    format!("/proc/self/fd/{}", fd.as_raw_fd())
}

/// The same for any file, but not for what a link leads to.
fn hold_file(p: &Path) -> io::Result<OwnedFd> {
    use std::os::unix::fs::OpenOptionsExt;
    Ok(std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_NOFOLLOW).open(p)?.into())
}
/// A folder by itself, whatever is mounted over it later: nothing above it can be reached from there.
fn hold_only(p: &Path) -> io::Result<OwnedFd> {
    let fd = unsafe { libc::syscall(libc::SYS_open_tree, libc::AT_FDCWD, c(p)?.as_ptr(), libc::OPEN_TREE_CLONE | libc::OPEN_TREE_CLOEXEC) };
    ok(fd as libc::c_int)?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd as libc::c_int) })
}

/// This process, which has one thread only, gets a view of its own, where it may mount things. Its programs may not.
pub(crate) fn own_view() -> io::Result<()> {
    let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
    ok(unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS) })?;
    std::fs::write("/proc/self/setgroups", "deny")?;
    std::fs::write("/proc/self/uid_map", format!("{uid} {uid} 1"))?;
    std::fs::write("/proc/self/gid_map", format!("{gid} {gid} 1"))?;
    // (the library reads what this process was started with)
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 1) };
    mount(None, c"/", None, libc::MS_REC | libc::MS_SLAVE, None)
}

/// Make what is mounted here only readable, and else as it is.
fn read_only(at: &Path) -> io::Result<()> {
    let at = c(at)?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    ok(unsafe { libc::statvfs(at.as_ptr(), &mut s) })?;
    let same = [(libc::ST_NOSUID, libc::MS_NOSUID), (libc::ST_NODEV, libc::MS_NODEV), (libc::ST_NOEXEC, libc::MS_NOEXEC), (libc::ST_NOATIME, libc::MS_NOATIME),
                (libc::ST_NODIRATIME, libc::MS_NODIRATIME), (libc::ST_RELATIME, libc::MS_RELATIME)];
    let flags = same.iter().filter(|f| s.f_flag & f.0 != 0).fold(0, |all, f| all | f.1);
    mount(None, &at, None, libc::MS_REMOUNT | libc::MS_BIND | libc::MS_RDONLY | flags, None)
}

/// An overlay over a folder: what changes goes into `upper`.
fn cover(lower: &OwnedFd, at: &Path, upper: &Path) -> io::Result<()> {
    let (up, work) = (upper.join("up"), upper.join("work"));
    std::fs::create_dir_all(&up)?;
    std::fs::create_dir_all(&work)?;
    let (up, work) = (hold(&up)?, hold(&work)?);
    // (folders by number: a name may have a colon or a comma in it)
    let options = c(format!("userxattr,lowerdir={},upperdir={},workdir={}", held(lower), held(&up), held(&work)))?;
    mount(Some(c"overlay"), &c(at)?, Some(c"overlay"), 0, Some(&options))
}

/// A name for a layer that can be a folder's.
fn name_of(p: &str) -> String {
    let plain: String = p.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).take(60).collect();
    // (two that look the same then differ)
    let sum = p.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{}-{sum:016x}", plain.trim_start_matches('.'))
}

/// The layers of one game in a session.
pub fn dir_of(session: &Path, id: &str) -> PathBuf {
    session.join("layers").join(name_of(id))
}

struct Plan {
    home: PathBuf,
    /// Where the files are, in full.
    needed: Vec<PathBuf>,
    mounts: Vec<Mounted>,
    over: Vec<PathBuf>,
    shut: Vec<PathBuf>,
}

/// What gets a layer over it for these files, and what is only to be read.
fn plan_here(needed: &[PathBuf]) -> io::Result<Plan> {
    let home = std::fs::canonicalize(paths::home())?;
    let mut all: Vec<PathBuf> = needed.iter().chain(&[paths::gui_data(), paths::gui_config(), paths::gui_cache(), paths::uwp_data()]).filter_map(|p| there(p)).collect();
    all.sort();
    all.dedup();
    let mounts = mounted(&std::fs::read_to_string("/proc/self/mountinfo")?);
    let (over, shut) = plan(&home, &all, &mounts);
    Ok(Plan { home, needed: all, mounts, over, shut })
}

/// Where a layer has what is changed in this folder.
fn upper_of(layers: &Path, over: &Path) -> PathBuf {
    layers.join(name_of(&over.to_string_lossy()))
}

/// The folders beside the way that get a layer. Not one that the session made for itself, when there was none yet.
fn beside(s: &Split, top: &Path, layers: &Path) -> Vec<PathBuf> {
    let up = upper_of(layers, top).join("up");
    s.beside.iter().filter(|d| !d.strip_prefix(top).is_ok_and(|r| up.join(r).symlink_metadata().is_ok())).cloned().collect()
}

/// A game's layers in a session as the library sees them: what each is over, and the folder with what was changed there.
pub fn uppers(session: &Path, id: &str, needed: &[PathBuf]) -> io::Result<Vec<(PathBuf, PathBuf)>> {
    let layers = dir_of(session, id);
    let p = plan_here(needed)?;
    let mut all = Vec::new();
    for o in &p.over {
        all.push(o.clone());
        // (one that can't be looked into has no layer either)
        if let Ok(Some(s)) = Split::of(o, &p.over, &p.mounts) {
            all.extend(beside(&s, o, &layers));
        }
    }
    Ok(all.into_iter().map(|o| { let up = upper_of(&layers, &o).join("up"); (o, up) }).collect())
}

/// The folders that this process writes to itself in a game's view, by their names: its markers and records, its note on shaders, and
/// the logs. Nothing that a game may not know is in them.
static REAL: OnceLock<Vec<(PathBuf, OwnedFd)>> = OnceLock::new();

/// A file or folder in one of those for this process itself. Never for what it starts.
pub fn real(p: PathBuf) -> PathBuf {
    REAL.get().into_iter().flatten().find_map(|(name, fd)| Some(PathBuf::from(held(fd)).join(p.strip_prefix(name).ok()?))).unwrap_or(p)
}

/// The processes in a game's view, whatever they are called and whoever started them, but for those that are told by `but`.
pub fn inside(but: impl Fn(i32) -> bool) -> Vec<i32> {
    // (what is hidden is so in no other view)
    let Ok(at) = std::fs::canonicalize(super::config_dir()) else { return Vec::new() };
    let at = at.strip_prefix("/").unwrap_or(&at).join(HIDDEN);
    std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok())
        .filter(|p| Path::new("/proc").join(p.to_string()).join("root").join(&at).symlink_metadata().is_ok() && !but(*p)).collect()
}

/// The one file in a folder that isn't there for games.
const HIDDEN: &str = "not-for-games";
/// Whether this folder is hidden here, as it is for what a game starts, Pogue too.
pub fn is_hidden(at: &Path) -> bool {
    at.join(HIDDEN).exists()
}

/// An empty folder over this one, with `kept` of what was there: each a folder, by its place below it.
fn hide(at: &Path, kept: &[(PathBuf, OwnedFd)]) -> io::Result<()> {
    mount(Some(c"tmpfs"), &c(at)?, Some(c"tmpfs"), libc::MS_NOSUID | libc::MS_NODEV, Some(c"mode=0700,size=1m"))?;
    for (place, fd) in kept {
        let to = at.join(place);
        std::fs::create_dir_all(&to)?;
        mount(Some(&c(held(fd))?), &c(&to)?, None, libc::MS_BIND, None)?;
    }
    if kept.is_empty() {
        std::fs::write(at.join(HIDDEN), "")?;
    }
    read_only(at)
}

/// A layer to be made: over `at`, as it was (`lower`), with what changes in `upper`.
struct Layer {
    at: PathBuf,
    lower: PathBuf,
    upper: PathBuf,
    /// Without it the game can't be played: where that isn't so, the folder can only be read instead.
    must: bool,
}

/// What is shown as it is in a split folder, only to be read.
struct Shown {
    at: PathBuf,
    /// It and what is mounted below it, by whether they can be only read already.
    mounts: Vec<(PathBuf, bool)>,
}

/// The layers for a plan, the outer ones first, and what is shown between them. Makes the folders they need.
fn layers_for(p: &Plan, layers: &Path) -> io::Result<(Vec<Layer>, Vec<Shown>)> {
    let (mut all, mut shown) = (Vec::new(), Vec::new());
    for o in &p.over {
        // (a file that another is mounted over)
        if o.is_file() {
            shown.push(Shown { at: o.clone(), mounts: vec![(o.clone(), false)] });
            continue;
        }
        let upper = upper_of(layers, o);
        std::fs::create_dir_all(&upper)?;
        let must = |d: &Path| p.home.starts_with(d) || d == p.home || p.needed.iter().any(|n| n.starts_with(d) && !p.over.iter().any(|x| x != d && x.starts_with(d) && n.starts_with(x)));
        // (a disk that has only to be there, and doesn't let itself be looked into, is as one without anything mounted in it)
        let split = Split::of(o, &p.over, &p.mounts).or_else(|e| if must(o) { Err(e) } else { Ok(None) })?;
        let Some(s) = split else {
            all.push(Layer { at: o.clone(), lower: o.clone(), must: must(o), upper });
            continue;
        };
        let low = upper.join("low");
        let large = s.lay(o, &low, &upper.join("part"))?;
        let beside = beside(&s, o, layers);
        // (without this one nothing there would be covered)
        all.push(Layer { at: o.clone(), lower: low, upper, must: true });
        for d in beside {
            let upper = upper_of(layers, &d);
            std::fs::create_dir_all(&upper)?;
            all.push(Layer { lower: d.clone(), must: must(&d), at: d, upper });
        }
        shown.extend(large.into_iter().map(|f| Shown { mounts: vec![(f.clone(), false)], at: f }));
    }
    Ok((all, shown))
}

/// Show a file or folder again where a layer hides it, with all that is mounted there, only to be read. If that can't be, it isn't there.
fn show(s: &Shown, from: &OwnedFd) -> io::Result<()> {
    let at = c(&s.at)?;
    if let Err(e) = mount(Some(&c(held(from))?), &at, None, libc::MS_BIND | libc::MS_REC, None) {
        // (the visitor may have deleted what it would be over)
        if e.kind() != io::ErrorKind::NotFound {
            eprintln!("pogue: arcade mode: {}: not there for games: {e}", s.at.display()); // not translated: for the log
        }
        return Ok(());
    }
    let shut = mount(None, &at, None, libc::MS_PRIVATE | libc::MS_REC, None).and_then(|()| {
        s.mounts.iter().filter(|m| !m.1).try_for_each(|m| match read_only(&m.0) {
            // (nobody here can look into it, nor write)
            Err(e) if matches!(e.raw_os_error(), Some(libc::EACCES | libc::ENOENT)) => Ok(()),
            r => r,
        })
    });
    if let Err(e) = shut {
        eprintln!("pogue: arcade mode: {}: not there for games: {e}", s.at.display()); // not translated: for the log
        ok(unsafe { libc::umount2(at.as_ptr(), libc::MNT_DETACH) })?;
    }
    Ok(())
}

/// Move this process into the game's view. `needed`: where its files are; `own`: the folders of the session that it may write to.
/// Everything before this has to be on one thread.
pub fn enter(session: &Path, id: &str, needed: &[PathBuf], own: &[PathBuf]) -> Result<(), String> {
    let go = || -> io::Result<()> {
        let plan = plan_here(needed)?;
        let layers = dir_of(session, id);
        std::fs::create_dir_all(&layers)?;
        let layers = std::fs::canonicalize(layers)?;
        let (data, set) = (super::dir(), super::config_dir());
        let mine = [super::play_dir(), super::log::running(), session.join("notes"), crate::play::own_logs()];
        for o in [&data, &set].into_iter().chain(&mine).chain(own) {
            std::fs::create_dir_all(o)?;
        }
        let sessions = std::fs::canonicalize(super::sessions())?;
        let own = own.iter().map(|o| {
            let o = std::fs::canonicalize(o)?;
            let place = o.strip_prefix(&sessions).map_err(io::Error::other)?.to_path_buf();
            Ok((o, place))
        }).collect::<io::Result<Vec<_>>>()?;
        let (over, shown) = layers_for(&plan, &layers)?;
        // (a home folder in there is for testing)
        let tmp = (!plan.over.iter().any(|o| o.starts_with("/tmp"))).then(|| layers.join("tmp"));
        if let Some(t) = &tmp {
            std::fs::create_dir_all(t)?;
        }
        let here = std::env::current_dir().ok();
        super::keeper::start()?;
        own_view()?;
        let mine = mine.into_iter().map(|p| { let fd = hold_only(&p)?; Ok((p, fd)) }).collect::<io::Result<Vec<_>>>()?;
        let services = services();
        let tmp = tmp.map(|t| hold(&t)).transpose()?;
        // (opened in the new view, where they can be mounted; by name they can't be reached once the home folder is covered)
        let real = (hold(&data)?, std::fs::canonicalize(&data)?);
        let own = own.into_iter().map(|(o, place)| Ok((place, hold(&o)?))).collect::<io::Result<Vec<_>>>()?;
        let set = std::fs::canonicalize(set)?;
        let named = |at: &Path, e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", at.display()));
        let folders = over.iter().map(|l| Ok((hold(&l.lower).map_err(|e| named(&l.at, e)), hold(&l.upper)?))).collect::<io::Result<Vec<_>>>()?;
        let shown = shown.into_iter().map(|s| { let fd = hold_file(&s.at); (s, fd) }).collect::<Vec<_>>();
        for (l, (lower, upper)) in over.iter().zip(folders) {
            let lower = match lower {
                Ok(fd) => fd,
                Err(e) if l.must => return Err(e),
                // (under the layer around it there is nothing in its place)
                Err(e) => { eprintln!("pogue: arcade mode: {e}"); continue }
            };
            if let Err(e) = cover(&lower, &l.at, Path::new(&held(&upper))) {
                if l.must {
                    return Err(named(&l.at, e));
                }
                eprintln!("pogue: arcade mode: {}: it can only be read: {e}", l.at.display()); // not translated: for the log
                let mounts = plan.mounts.iter().filter(|m| m.at.starts_with(&l.at) && m.at != l.at).map(|m| (m.at.clone(), m.read_only));
                show(&Shown { at: l.at.clone(), mounts: std::iter::once((l.at.clone(), false)).chain(mounts).collect() }, &lower)?;
            }
        }
        for (s, fd) in &shown {
            match fd {
                Ok(fd) => show(s, fd)?,
                Err(e) => eprintln!("pogue: arcade mode: {}: {e}", s.at.display()),
            }
        }
        mount(Some(&c(held(&real.0))?), &c(&real.1)?, None, libc::MS_BIND | libc::MS_REC, None)?;
        read_only(&real.1)?;
        for m in plan.mounts.iter().filter(|m| m.at != real.1 && m.at.starts_with(&real.1) && !m.read_only) {
            read_only(&m.at)?;
        }
        hide(&sessions, &own)?;
        hide(&set, &[])?;
        for s in &plan.shut {
            // (one that this account can't even look into is no matter)
            match read_only(s) {
                Err(e) if !matches!(e.raw_os_error(), Some(libc::EACCES | libc::ENOENT)) => eprintln!("pogue: arcade mode: {}: {e}", s.display()),
                _ => {}
            }
        }
        if let Some(t) = &tmp {
            own_tmp(t)?;
        }
        for (at, kept) in &services {
            only(at, kept)?;
        }
        // (a path where nothing is: without one, some programs start a bus of their own)
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");
        // (the folder it was started in is the uncovered one)
        let _ = std::env::set_current_dir(here.unwrap_or(plan.home));
        let _ = REAL.set(mine);
        Ok(())
    };
    go().map_err(|e| e.to_string())
}

/// What a game needs of the folder with the sockets of this account's programs: the screen, sound and controllers. Not the session's
/// bus, nor the system's manager of services and others: what those start for a game would run outside its view.
const NEEDED: [&str; 10] = ["wayland-", "gamescope-", "pipewire-", "pulse", "pogue-controllers", "xauth", ".mutter-Xwaylandauth", "ICEauthority", "iceauth", "discord-ipc-"];

/// That folder (there may be two), with what stays of it.
fn services() -> Vec<(PathBuf, Vec<(PathBuf, OwnedFd)>)> {
    let set = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute());
    // (what the others say about controllers is in there, once one has said something)
    if let Some(d) = &set {
        let _ = std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(d.join("pogue-controllers"));
    }
    let mut all: Vec<PathBuf> = set.into_iter().chain([PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() }))])
        .filter_map(|p| std::fs::canonicalize(p).ok()).filter(|p| p.is_dir()).collect();
    all.dedup();
    let named: Vec<PathBuf> = ["WAYLAND_DISPLAY", "GAMESCOPE_WAYLAND_DISPLAY", "XAUTHORITY", "ICEAUTHORITY"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
    all.into_iter().map(|at| {
        let kept = std::fs::read_dir(&at).into_iter().flatten().flatten().filter(|f| {
            let name = f.file_name();
            let name = name.to_string_lossy();
            let needed = NEEDED.iter().any(|n| name.starts_with(n)) && !name.contains("-manager");
            needed || named.iter().any(|n| *n == f.path() || n.as_os_str() == f.file_name().as_os_str())
        }).filter_map(|f| Some((f.file_name().into(), hold_file(&f.path()).ok()?))).collect();
        (at, kept)
    }).collect()
}

/// An empty folder over this one that the game can write to, with only these files, sockets and folders of what was there.
fn only(at: &Path, kept: &[(PathBuf, OwnedFd)]) -> io::Result<()> {
    if !at.is_dir() {
        return Ok(());
    }
    mount(Some(c"tmpfs"), &c(at)?, Some(c"tmpfs"), libc::MS_NOSUID | libc::MS_NODEV, Some(c"mode=0700,size=64m"))?;
    for (name, fd) in kept {
        let (to, from) = (at.join(name), PathBuf::from(held(fd)));
        let kind = from.metadata()?.file_type();
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            std::fs::create_dir(&to)?;
        } else {
            std::fs::write(&to, "")?;
        }
        mount(Some(&c(&from)?), &c(&to)?, None, libc::MS_BIND, None)?;
    }
    Ok(())
}

/// A /tmp of its own, but for what leads to the screen.
fn own_tmp(tmp: &OwnedFd) -> io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let dir = PathBuf::from(held(tmp));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o1777))?;
    let key = std::env::var_os("XAUTHORITY").map(PathBuf::from).filter(|x| x.starts_with("/tmp") && x.components().all(|c| c != Component::ParentDir));
    let mut keep = Vec::new();
    for p in [PathBuf::from("/tmp/.X11-unix"), PathBuf::from("/tmp/.ICE-unix")].into_iter().chain(key).filter(|p| p.exists()) {
        let own = dir.join(p.strip_prefix("/tmp").unwrap_or(&p));
        std::fs::create_dir_all(own.parent().unwrap_or(&dir))?;
        if p.is_dir() {
            std::fs::create_dir_all(own)?;
        } else {
            std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(own)?;
        }
        keep.push((OwnedFd::from(std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH).open(&p)?), p));
    }
    mount(Some(&c(held(tmp))?), c"/tmp", None, libc::MS_BIND, None)?;
    keep.iter().try_for_each(|(fd, p)| mount(Some(&c(held(fd))?), &c(p)?, None, libc::MS_BIND, None))
}

/// The nearest folder that is there of a path, in full.
fn there(p: &Path) -> Option<PathBuf> {
    let p = p.is_absolute().then_some(p)?;
    let is = p.ancestors().find_map(|a| std::fs::canonicalize(a).ok())?;
    let folder = if is.is_dir() { is } else { is.parent()?.to_path_buf() };
    (folder.components().count() > 1 && !folder.components().any(|c| c == Component::ParentDir)).then_some(folder)
}

static WORKS: Mutex<Option<Result<(), String>>> = Mutex::new(None);

/// Whether this system lets Pogue do that; if not, why. Asked once.
pub fn works() -> Result<(), String> {
    super::held(&WORKS).get_or_insert_with(|| {
        if std::env::var_os("POGUE_TEST_NO_LAYERS").is_some() {
            return Err("test".into()); // not translated: for tests
        }
        let exe = crate::selfinstall::exe_path().ok_or("no program")?; // not translated: for the log
        let o = Command::new(exe).arg("--test-layer").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output().map_err(|e| e.to_string())?;
        tidy();
        if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
    }).clone()
}

/// Ubuntu lets only programs it knows have a view of their own: this makes Pogue one of them.
const PROFILE_AT: &str = "/etc/apparmor.d/pogue";
const PROFILE: &str = "abi <abi/4.0>,\ninclude <tunables/global>\n\nprofile pogue @{HOME}/.local/share/pogue/bin/pogue flags=(unconfined) {\n  userns,\n  include if exists <local/pogue>\n}\n";

/// Whether it is the system's rule about that which is in the way, and it can be changed.
pub fn can_be_allowed() -> bool {
    std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").is_ok_and(|v| v.trim() == "1") && works().is_err()
}

/// What an administrator's shell does for it, given PROFILE_AT and PROFILE.
pub const ALLOW: &str = r#"printf %s "$2" > "$1" && chmod 644 "$1" && apparmor_parser -r "$1""#;
pub fn allow_args() -> [&'static str; 2] {
    [PROFILE_AT, PROFILE]
}

/// Allow it, for which the system asks for the password.
pub fn allow() -> Result<String, String> {
    super::session::as_administrator(ALLOW, &allow_args())?;
    *super::held(&WORKS) = None;
    works().map_err(|e| t!("it still isn't allowed: {error}", error = e))?;
    Ok(t!("Visitors can play Windows games now").into())
}

/// `pogue --test-layer`: try it, over an empty folder where the sessions are.
pub fn try_out() -> i32 {
    let dir = super::dir().join(format!("try-{}", std::process::id()));
    let go = || -> io::Result<()> {
        let (low, up) = (dir.join("low"), dir.join("over"));
        std::fs::create_dir_all(&low)?;
        std::fs::create_dir_all(&up)?;
        std::fs::write(low.join("a"), "1")?;
        own_view()?;
        let (l, u) = (hold(&low)?, hold(&up)?);
        cover(&l, &low, Path::new(&held(&u)))?;
        std::fs::write(low.join("a"), "2")?;
        std::fs::remove_file(low.join("a"))
    };
    let r = go().and_then(|()| if dir.join("low/a").exists() { Err(io::Error::other("the layer doesn't hold")) } else { Ok(()) });
    // (seen from here it is covered still, and its emptied folder can't be deleted: the parent does)
    if let Err(e) = &r {
        eprintln!("{e}");
    }
    r.is_err() as i32
}

/// Throw away what `try_out` left. Not what one that still runs has there: two games may start at the same time.
fn tidy() {
    for f in std::fs::read_dir(super::dir()).into_iter().flatten().flatten() {
        let name = f.file_name();
        let ended = |pid: &str| !Path::new("/proc").join(pid).exists();
        if name.to_str().and_then(|n| n.strip_prefix("try-")).is_some_and(ended) {
            let _ = delete(&f.path());
        }
    }
}

/// Start a program in the view of a running game, whose `--run` process is `pid`. Without a layer it starts as any other.
pub fn join(cmd: &mut Command, pid: i32) -> &mut Command {
    let open = |what: &str| std::fs::File::open(format!("/proc/{pid}/ns/{what}")).ok();
    let same = |what: &str| std::fs::read_link(format!("/proc/{pid}/ns/{what}")).ok() == std::fs::read_link(format!("/proc/self/ns/{what}")).ok();
    if pid <= 0 || same("mnt") {
        return cmd;
    }
    let (Some(user), Some(mnt)) = (open("user"), open("mnt")) else { return cmd };
    let user = (!same("user")).then_some(user);
    unsafe {
        cmd.pre_exec(move || {
            if let Some(u) = &user {
                ok(libc::setns(u.as_raw_fd(), libc::CLONE_NEWUSER))?;
            }
            ok(libc::setns(mnt.as_raw_fd(), libc::CLONE_NEWNS))
        })
    }
}

/// Delete a folder with layers in it: overlays leave folders that nobody may open.
pub fn delete(p: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if std::fs::remove_dir_all(p).is_ok() {
        return Ok(());
    }
    fn open_up(d: &Path) {
        let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
        for f in std::fs::read_dir(d).into_iter().flatten().flatten().filter(|f| f.file_type().is_ok_and(|t| t.is_dir())) {
            open_up(&f.path());
        }
    }
    if p.symlink_metadata()?.is_dir() {
        open_up(p);
    }
    std::fs::remove_dir_all(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_covered() {
        let info = "22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw\n23 22 0:5 / /proc rw - proc proc rw\n30 22 8:3 / /mnt/big\\040disk rw - ext4 /dev/sdb1 rw\n\
                    31 22 8:4 / /home/player/Games rw - btrfs /dev/sdc1 rw\n32 22 8:5 / /mnt/other rw - ntfs3 /dev/sdd1 rw\n33 22 8:6 / /mnt/disc ro - iso9660 /dev/sr0 ro\n\
                    34 22 0:50 / /run/user/1000/doc rw - fuse.portal portal rw\n";
        let m = mounted(info);
        assert_eq!(m[2].at, Path::new("/mnt/big disk"));
        let home = Path::new("/home/player");
        let p = |s: &[&str]| s.iter().map(PathBuf::from).collect::<Vec<_>>();
        let (over, shut) = plan(home, &p(&["/home/player/Games/kites", "/mnt/big disk/kites/bin", "/opt/kites", "/home/player/.local/share/pogue"]), &m);
        assert_eq!(over, p(&["/opt", "/home/player", "/mnt/big disk", "/home/player/Games"]));
        assert_eq!(shut, p(&["/mnt/other"]));
        // never the system's own folders
        assert_eq!(plan(home, &p(&["/var/games/kites"]), &m).0, p(&["/home/player", "/home/player/Games", "/var/games/kites"]));
        assert_ne!(name_of("/a b"), name_of("/a_b"));
        // a disk below another's folder, or below that of all accounts, is among them, but not what only looks like files
        let m = mounted("22 1 8:2 / / rw - ext4 /dev/sda2 rw\n30 22 8:3 / /mnt/big rw - ext4 /dev/sdb1 rw\n31 30 8:4 / /mnt/big/more rw - ext4 /dev/sdc1 rw\n\
                         32 22 8:5 / /home/third/disk rw - ext4 /dev/sdd1 rw\n33 22 0:9 / /home/player/.cache rw - tmpfs tmpfs rw\n34 22 0:7 / /home/player/net rw - autofs systemd-1 rw\n");
        let (over, shut) = plan(home, &p(&["/mnt/big/kites", "/home/other/kites"]), &m);
        assert_eq!(over, p(&["/home", "/home/player", "/mnt/big", "/home/player/.cache", "/mnt/big/more", "/home/third/disk"]));
        assert_eq!(shut, p(&[]));
    }

    #[test]
    fn a_folder_with_a_disk_below_it() {
        let d = std::env::temp_dir().join(format!("pogue-split-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (top, low, part) = (d.join("top"), d.join("low"), d.join("part"));
        for f in ["a/disk/deep", "a/b/c", "e", "own/x", "up"] {
            std::fs::create_dir_all(top.join(f)).unwrap();
        }
        std::fs::write(top.join("a/f"), "small").unwrap();
        std::fs::File::create(top.join("a/large")).unwrap().set_len(MOST_COPIED + 1).unwrap();
        std::os::unix::fs::symlink("nowhere", top.join("l")).unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(top.join("s")).unwrap();
        let on = |p: &str| Mounted { at: top.join(p), kind: "ext4".into(), from: "x".into(), read_only: false };
        assert_eq!(Split::of(&top, &[top.clone(), top.join("own")], &[on(""), on("gone")]).unwrap(), None);
        let mut s = Split::of(&top, &[top.clone(), top.join("own")], &[on(""), on("a/disk"), on("a/disk/deep"), on("gone")]).unwrap().unwrap();
        let all = |s: &[&str]| s.iter().map(|p| if p.is_empty() { top.clone() } else { top.join(p) }).collect::<Vec<_>>();
        for l in [&mut s.beside, &mut s.files] {
            l.sort();
        }
        assert_eq!(s, Split { way: all(&["", "a"]), beside: all(&["a/b", "e", "up"]), files: all(&["a/f", "a/large", "l"]), at: all(&["a/disk", "own"]) });
        // twice, as for a game that is started again
        for _ in 0..2 {
            assert_eq!(s.lay(&top, &low, &part).unwrap(), all(&["a/large"]));
            assert_eq!(std::fs::read_to_string(low.join("a/f")).unwrap(), "small");
            assert_eq!(low.join("a/f").metadata().unwrap().modified().unwrap(), top.join("a/f").metadata().unwrap().modified().unwrap());
            assert!(low.join("l").is_symlink() && !low.join("s").exists() && low.join("a/disk").is_dir() && !low.join("a/disk/deep").exists());
            assert_eq!(low.join("a/large").metadata().unwrap().len(), 0);
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
