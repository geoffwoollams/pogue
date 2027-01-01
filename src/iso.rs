//! Installing from a disc image (an ISO, or a CD's .cue/.bin): mount it without root, or unpack it, find what is on
//! it, run its installer in a new prefix, and find what the installer installed.
use crate::install::{self, PackageInfo};
use crate::jobs::{Ctx, UiEvent};
use crate::runtime::Runtime;
use crate::{lnk, paths, util};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq)]
pub enum MountKind {
    /// udisksctl loop-setup and mount: `loop_dev` is the loop device.
    Udisks { loop_dev: String },
    Fuse,
    /// Unpacked into the cache with 7z or bsdtar: nothing to unmount, a folder to delete.
    Extracted,
}

#[derive(Debug, Clone)]
pub struct Mount {
    pub iso: PathBuf,
    pub dir: PathBuf,
    pub kind: MountKind,
    /// The disc's name, when it was read by Pogue (a mounted disc's folder is named after it).
    pub label: Option<String>,
}

impl Mount {
    /// What state.json remembers, to clean up after a crash: "udisks:<dev>", "fuse:<dir>" or "extract:<dir>".
    pub fn record(&self) -> String {
        match &self.kind {
            MountKind::Udisks { loop_dev } => format!("udisks:{loop_dev}"),
            MountKind::Fuse => format!("fuse:{}", self.dir.display()),
            MountKind::Extracted => format!("extract:{}", self.dir.display()),
        }
    }
}

fn output(cmd: &mut Command) -> Result<String, String> {
    let o = cmd.stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    if o.status.success() { Ok(text) } else { Err(text.trim().to_string()) }
}

pub fn mount(ctx: &Ctx, iso: &Path) -> Result<Mount, String> {
    let mut why = Vec::new();
    // a .cue/.bin, .mdf, .nrg and the like are read by Pogue itself: udisks and 7-Zip don't read them
    if crate::disc::read_by_pogue(iso) {
        return unpack_here(ctx, iso, &mut why).ok_or_else(|| t!("couldn't open the disc image: {why}", why = why.join("; ")));
    }
    if util::have("udisksctl") {
        ctx.step(t!("Mounting the ISO with udisks"));
        match output(Command::new("udisksctl").args(["loop-setup", "-r", "--no-user-interaction", "-f"]).arg(iso)) {
            Ok(text) => {
                // "Mapped file /x.iso as /dev/loop12."
                if let Some(dev) = text.split_whitespace().find(|w| w.starts_with("/dev/loop")).map(|w| w.trim_end_matches('.').to_string()) {
                    // the desktop may auto-mount it; else mount it ourselves
                    std::thread::sleep(std::time::Duration::from_millis(800));
                    let mounted = mount_point_of(&dev).or_else(|| {
                        output(Command::new("udisksctl").args(["mount", "--no-user-interaction", "-b", &dev])).ok()?;
                        mount_point_of(&dev)
                    });
                    match mounted {
                        Some(dir) => return Ok(Mount { iso: iso.into(), dir, kind: MountKind::Udisks { loop_dev: dev }, label: None }),
                        None => {
                            let _ = output(Command::new("udisksctl").args(["loop-delete", "-b", &dev]));
                            why.push(t!("udisks set up a loop device but couldn't mount it").to_string());
                        }
                    }
                } else {
                    why.push(t!("udisksctl said: {text}", text = text.trim()));
                }
            }
            Err(e) => why.push(format!("udisks: {e}")),
        }
    } else {
        why.push(t!("udisksctl isn't installed").into());
    }
    let dir = paths::gui_cache().join("mnt").join(folder_name(iso));
    if util::have("fuseiso") {
        ctx.step(t!("Mounting the ISO with fuseiso"));
        let _ = std::fs::create_dir_all(&dir);
        match output(Command::new("fuseiso").arg(iso).arg(&dir)) {
            Ok(_) => return Ok(Mount { iso: iso.into(), dir, kind: MountKind::Fuse, label: None }),
            Err(e) => why.push(format!("fuseiso: {e}")),
        }
    }
    if !room_to_unpack(iso, &mut why) {
        return Err(t!("couldn't open the ISO: {why}", why = why.join("; ")));
    }
    for tool in ["7z", "bsdtar"] {
        if !util::have(tool) {
            continue;
        }
        ctx.step(t!("Unpacking the ISO with {tool} (it couldn't be mounted)", tool));
        let dir = unpack_dir(iso);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(tool);
        if tool == "7z" {
            cmd.arg("x").arg("-y").arg(format!("-o{}", dir.display())).arg(iso);
        } else {
            cmd.arg("-xf").arg(iso).arg("-C").arg(&dir);
        }
        match ctx.run(&mut cmd) {
            Ok(0) => return Ok(Mount { iso: iso.into(), dir, kind: MountKind::Extracted, label: None }),
            Ok(rc) => why.push(t!("{tool} failed (exit status {rc})", tool, rc)),
            Err(e) => why.push(e),
        }
    }
    unpack_here(ctx, iso, &mut why).ok_or_else(|| t!("couldn't open the ISO: {why}. Installing udisks2 (or 7-Zip) helps.", why = why.join("; ")))
}

/// Where a disc image is unpacked when it isn't mounted.
fn unpack_dir(iso: &Path) -> PathBuf {
    paths::gui_cache().join("iso").join(folder_name(iso))
}

/// A disc image's own name for a folder: its file's, and a hash of its whole path, as files in different folders may
/// have the same name (and names in other alphabets come to the same one here).
fn folder_name(image: &Path) -> String {
    use sha2::{Digest, Sha256};
    let id = format!("{:x}", Sha256::digest(image.to_string_lossy().as_bytes()));
    format!("{}-{}", util::slug(&image.file_stem().unwrap_or_default().to_string_lossy()), &id[..10])
}

fn room_to_unpack(iso: &Path, why: &mut Vec<String>) -> bool {
    let size = crate::disc::track(iso).ok().and_then(|t| crate::disc::Reader::open(t).ok()).map(|r| r.data_size())
        .unwrap_or_else(|| iso.metadata().map(|m| m.len()).unwrap_or(0));
    let ok = free_space(&paths::gui_cache()) >= size + (1 << 30);
    if !ok {
        why.push(t!("not enough free space in {folder} to unpack it", folder = paths::gui_cache().display()));
    }
    ok
}

/// Unpack a disc image with Pogue's own reader (crate::disc), needing no tool.
fn unpack_here(ctx: &Ctx, iso: &Path, why: &mut Vec<String>) -> Option<Mount> {
    if !room_to_unpack(iso, why) {
        return None;
    }
    ctx.step(t!("Unpacking the disc image"));
    let dir = unpack_dir(iso);
    let _ = std::fs::remove_dir_all(&dir);
    match crate::disc::unpack(ctx, iso, &dir) {
        Ok((label, _)) => Some(Mount { iso: iso.into(), dir, kind: MountKind::Extracted, label: Some(label).filter(|l| !l.is_empty()) }),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            why.push(e);
            None
        }
    }
}

fn mount_point_of(dev: &str) -> Option<PathBuf> {
    let mounts = std::fs::read_to_string("/proc/self/mounts").ok()?;
    for line in mounts.lines() {
        let mut f = line.split_whitespace();
        if f.next()? == dev {
            // /proc/mounts escapes spaces as \040
            return Some(PathBuf::from(f.next()?.replace("\\040", " ")));
        }
    }
    None
}

fn free_space(p: &Path) -> u64 {
    let _ = std::fs::create_dir_all(p);
    let c = std::ffi::CString::new(p.to_string_lossy().as_bytes()).unwrap_or_default();
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return u64::MAX;
    }
    s.f_bavail as u64 * s.f_frsize as u64
}

// ------------------------------------------------------------------------------------------------- a game's disc

/// Where a game's disc image is kept unpacked (a .cue/.bin, .mdf ...: Pogue reads these itself, so they are unpacked
/// once and kept while a game uses them; an .iso is mounted at each start instead).
pub fn disc_dir(image: &Path) -> PathBuf {
    paths::gui_data().join("discs").join(folder_name(image))
}

const DISC_DONE: &str = ".pogue-unpacked";

/// A game's disc in its prefix's CD drive (D:) while it plays: taken out again when dropped.
pub struct GameDisc {
    dos: PathBuf,
    lock: PathBuf,
    mount: Option<Mount>,
}

impl Drop for GameDisc {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.dos.join("d:"));
        let _ = std::fs::remove_file(self.dos.join("d::"));
        if let Some(m) = &self.mount {
            unmount(m);
        }
        let _ = std::fs::remove_file(&self.lock);
    }
}

/// Unpack a disc image, unless it is already. Games that start together (a game with several players, two games of one disc) wait
/// for the first one's.
pub fn unpack_once(ctx: &Ctx, image: &Path, dir: &Path) -> Result<(), String> {
    if dir.join(DISC_DONE).is_file() {
        return Ok(());
    }
    let _one = util::alone(&format!("disc-{}", dir.file_name().unwrap_or_default().to_string_lossy()));
    if dir.join(DISC_DONE).is_file() {
        return Ok(());
    }
    let part = dir.with_extension("part");
    let _ = std::fs::remove_dir_all(&part);
    let _ = std::fs::remove_dir_all(dir);
    crate::disc::unpack(ctx, image, &part).map_err(|e| { let _ = std::fs::remove_dir_all(&part); t!("couldn't read its disc: {e}", e) })?;
    let _ = std::fs::write(part.join(DISC_DONE), "");
    std::fs::rename(&part, dir).map_err(|e| e.to_string())
}

/// Put a game's disc in its prefix's CD drive (D:): unpacked the first time (a .cue/.bin), or mounted (an .iso). The
/// drive is the prefix's, so another game of the prefix playing with its own disc keeps it: that one is named.
pub fn insert_disc(prefix: &Path, image: &Path, title: &str) -> Result<GameDisc, String> {
    if !image.is_file() {
        return Err(t!("its disc image {file} isn't there any more", file = image.display()));
    }
    let lock = prefix.join(".pogue-cd");
    if let Ok(text) = std::fs::read_to_string(&lock) {
        let mut l = text.lines();
        let pid: i32 = l.next().and_then(|p| p.trim().parse().ok()).unwrap_or(0);
        let other = l.next().unwrap_or(t!("Another game")).to_string();
        let record = l.next().unwrap_or("").to_string();
        if pid > 0 && pid != std::process::id() as i32 && unsafe { libc::kill(pid, 0) } == 0 {
            return Err(t!("{other} is using the CD drive: close it first", other));
        }
        // left by a game that didn't finish (Pogue was closed, the computer turned off)
        if !record.is_empty() {
            unmount_record(&record);
        }
    }
    let ctx = Ctx::quiet();
    let (dir, mount) = if crate::disc::read_by_pogue(image) {
        let dir = disc_dir(image);
        unpack_once(&ctx, image, &dir)?;
        (dir, None)
    } else {
        let m = mount(&ctx, image)?;
        (m.dir.clone(), Some(m))
    };
    let dos = prefix.join("dosdevices");
    let _ = std::fs::create_dir_all(&dos);
    let _ = std::fs::remove_file(dos.join("d:"));
    let _ = std::fs::remove_file(dos.join("d::"));
    let disc = GameDisc { dos: dos.clone(), lock: lock.clone(), mount };
    std::os::unix::fs::symlink(&dir, dos.join("d:")).map_err(|e| t!("couldn't make the CD drive D: {e}", e))?;
    if let Some(Mount { kind: MountKind::Udisks { loop_dev }, .. }) = &disc.mount {
        let _ = std::os::unix::fs::symlink(loop_dev, dos.join("d::"));
    }
    let record = disc.mount.as_ref().map(Mount::record).unwrap_or_default();
    let _ = std::fs::write(&lock, format!("{}\n{}\n{record}\n", std::process::id(), title.replace('\n', " ")));
    Ok(disc)
}

/// The unpacked copy of a disc image no game uses any more, deleted.
pub fn forget_disc(image: &Path) {
    let used = crate::wingames::load_all().iter().any(|g| crate::wingames::cd_images(g).iter().any(|i| i == image));
    if !used {
        let _ = std::fs::remove_dir_all(disc_dir(image));
    }
}

pub fn unmount(m: &Mount) {
    unmount_record(&m.record());
}

/// Undo a mount from its record (also used on start for leftovers).
pub fn unmount_record(rec: &str) {
    if let Some(dev) = rec.strip_prefix("udisks:") {
        let _ = output(Command::new("udisksctl").args(["unmount", "--no-user-interaction", "-b", dev]));
        let _ = output(Command::new("udisksctl").args(["loop-delete", "--no-user-interaction", "-b", dev]));
    } else if let Some(dir) = rec.strip_prefix("fuse:") {
        let _ = output(Command::new("fusermount").arg("-u").arg(dir));
        let _ = std::fs::remove_dir(dir);
    } else if let Some(dir) = rec.strip_prefix("extract:") {
        let dir = PathBuf::from(dir);
        // only our own cache folder
        if dir.starts_with(paths::gui_cache().join("iso")) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// What is on a disc.
#[derive(Debug, Clone)]
pub struct Inspection {
    pub mount: Mount,
    pub label: String,
    /// Package files on the disc (.appx/.msix and bundles).
    pub packages: Vec<(PathBuf, PackageInfo)>,
    /// Unpacked package folders on the disc.
    pub folders: Vec<(PathBuf, PackageInfo)>,
    /// Installer programs, the likeliest first.
    pub installers: Vec<PathBuf>,
}

pub fn inspect(ctx: &Ctx, iso: &Path) -> Result<Inspection, String> {
    let mount = mount(ctx, iso)?;
    ctx.step(t!("Looking at what is on the disc"));
    let root = mount.dir.clone();
    // the folder of a disc udisks mounted has its name; Pogue's own folders are named for the image's file, so not that
    let label = mount.label.clone()
        .or_else(|| matches!(mount.kind, MountKind::Udisks { .. }).then(|| root.file_name().map(|n| n.to_string_lossy().to_string())).flatten())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| iso.file_stem().unwrap_or_default().to_string_lossy().to_string());
    let mut packages = Vec::new();
    let mut folders = Vec::new();
    let mut exes = Vec::new();
    walk(&root, 3, &mut |p| {
        // framework packages (the VC++ runtime in a redist folder) aren't what the disc installs: setup imports the
        // ones an app needs by itself
        if install::is_package_file(p) {
            if let Ok(i) = install::inspect_package_file(p) {
                if !i.framework {
                    packages.push((p.to_path_buf(), i));
                }
            }
        } else if p.file_name().map(|n| n.eq_ignore_ascii_case("AppxManifest.xml")).unwrap_or(false) {
            let dir = p.parent().unwrap().to_path_buf();
            if let Some(i) = install::inspect_folder(&dir).filter(|i| !i.framework) {
                folders.push((dir, i));
            }
        } else if p.extension().map(|e| e.eq_ignore_ascii_case("exe")).unwrap_or(false) {
            exes.push(p.to_path_buf());
        }
    });
    let installers = rank_installers(&root, exes);
    if packages.is_empty() && folders.is_empty() && installers.is_empty() {
        unmount(&mount);
        return Err(t!("there is no package and no installer program on this disc").into());
    }
    Ok(Inspection { mount, label, packages, folders, installers })
}

fn walk(dir: &Path, depth: usize, f: &mut dyn FnMut(&Path)) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => {
                if depth > 0 {
                    walk(&p, depth - 1, f)
                }
            }
            Ok(_) => f(&p),
            _ => {}
        }
    }
}

/// The first MiB of a small text file on a disc (autorun.inf). Only a real file: a link may lead to one with no end.
pub fn small_file(p: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    if !p.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return None;
    }
    let mut out = Vec::new();
    std::fs::File::open(p).ok()?.take(1 << 20).read_to_end(&mut out).ok()?;
    Some(out)
}

/// autorun.inf's open= first, then setup/install programs near the root, then the other programs at the root.
fn rank_installers(root: &Path, exes: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(autorun) = std::fs::read_dir(root).ok().and_then(|rd| rd.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("autorun.inf"))) {
        if let Some(text) = small_file(&autorun.path()) {
            let text = String::from_utf8_lossy(&text);
            for line in text.lines() {
                let l = line.trim();
                if let Some(rest) = l.get(..5).filter(|w| w.eq_ignore_ascii_case("open=")).and_then(|_| l.get(5..)) {
                    let target = rest.trim().trim_matches('"').split(" /").next().unwrap_or("").replace('\\', "/");
                    if let Some(p) = exes.iter().find(|e| e.strip_prefix(root).map(|r| r.to_string_lossy().eq_ignore_ascii_case(&target)).unwrap_or(false)) {
                        out.push(p.clone());
                    }
                }
            }
        }
    }
    let score = |p: &PathBuf| {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let depth = p.strip_prefix(root).map(|r| r.components().count()).unwrap_or(9);
        let named = if name.starts_with("setup") { 0 } else if name.starts_with("install") { 1 } else if name.contains("setup") || name.contains("install") { 2 } else { 3 };
        if name.contains("unins") || name.starts_with("vc_redist") || name.starts_with("vcredist") || name.starts_with("dxsetup") || name.contains("dotnet") {
            return (9, depth);
        }
        (named, depth)
    };
    let mut rest: Vec<PathBuf> = exes.into_iter().filter(|e| !out.contains(e)).filter(|e| score(e).0 < 9).collect();
    rest.sort_by_key(|e| score(e));
    // programs deep inside redistributable folders are rarely what to run
    rest.retain(|e| score(e).1 <= 2 || score(e).0 <= 1);
    out.extend(rest);
    out
}

/// A snapshot of a prefix before the installer runs: every manifest folder and shortcut, and drive_c's folders.
#[derive(Default)]
struct Snapshot {
    manifests: BTreeSet<PathBuf>,
    links: BTreeSet<PathBuf>,
    top: BTreeSet<PathBuf>,
}

fn link_dirs(prefix: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    let users = prefix.join("drive_c/users");
    if let Ok(rd) = std::fs::read_dir(&users) {
        for e in rd.flatten() {
            v.push(e.path().join("Desktop"));
            v.push(e.path().join("AppData/Roaming/Microsoft/Windows/Start Menu"));
        }
    }
    v.push(prefix.join("drive_c/ProgramData/Microsoft/Windows/Start Menu"));
    v
}

fn top_dirs(prefix: &Path) -> BTreeSet<PathBuf> {
    let mut s = BTreeSet::new();
    let c = prefix.join("drive_c");
    for base in [c.clone(), c.join("Program Files"), c.join("Program Files (x86)"), c.join("Games")] {
        if let Ok(rd) = std::fs::read_dir(&base) {
            for e in rd.flatten() {
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    s.insert(e.path());
                }
            }
        }
    }
    s
}

fn snapshot(prefix: &Path) -> Snapshot {
    let mut s = Snapshot::default();
    let mut found = Vec::new();
    install::find_manifests(&prefix.join("drive_c"), 6, &mut found);
    s.manifests = found.into_iter().collect();
    for d in link_dirs(prefix) {
        walk(&d, 4, &mut |p| {
            if p.extension().map(|e| e.eq_ignore_ascii_case("lnk")).unwrap_or(false) {
                s.links.insert(p.to_path_buf());
            }
        });
    }
    s.top = top_dirs(prefix);
    s
}

/// A Windows path in a prefix as a Linux path, matching each part regardless of case as Windows does.
pub fn unix_path(prefix: &Path, win: &str) -> Option<PathBuf> {
    let win = win.trim().trim_matches('"');
    let (drive, rest) = win.split_once(":\\").or_else(|| win.split_once(":/"))?;
    let mut p = prefix.join("dosdevices").join(format!("{}:", drive.to_lowercase()));
    if !p.exists() {
        if drive.eq_ignore_ascii_case("c") { p = prefix.join("drive_c") } else { return None }
    }
    let parts: Vec<&str> = rest.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    resolve_in(&p, &parts)
}

/// `parts` found under `dir`, whatever their case. A DOS short name (PROG~FBU for Program Files, as old installers'
/// shortcuts give) is each folder its first letters begin, tried in turn until the rest of the path is found there.
fn resolve_in(dir: &Path, parts: &[&str]) -> Option<PathBuf> {
    let Some((part, rest)) = parts.split_first() else { return Some(dir.to_path_buf()) };
    let entries: Vec<std::fs::DirEntry> = std::fs::read_dir(dir).ok()?.flatten().collect();
    if let Some(e) = entries.iter().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part)) {
        return resolve_in(&e.path(), rest);
    }
    let (stem, _) = part.split_once('~')?;
    let squash = |s: &str| s.chars().filter(|c| !c.is_whitespace() && *c != '.').collect::<String>().to_uppercase();
    let stem = squash(stem);
    let ext = part.rsplit_once('.').map(|(_, x)| x.to_uppercase());
    let mut fits: Vec<&std::fs::DirEntry> = entries.iter().filter(|e| {
        let n = e.file_name().to_string_lossy().to_string();
        let same_ext = match (&ext, n.rsplit_once('.')) { (Some(x), Some((_, y))) => y.to_uppercase().starts_with(x.as_str()), (None, _) => true, _ => false };
        !stem.is_empty() && squash(&n).starts_with(&stem) && same_ext
    }).collect();
    fits.sort_by_key(|e| e.file_name());
    fits.into_iter().find_map(|e| resolve_in(&e.path(), rest))
}

/// The nearest folder at or above `p` (inside drive_c) holding AppxManifest.xml.
fn manifest_above(prefix: &Path, p: &Path) -> Option<PathBuf> {
    let stop = prefix.join("drive_c");
    let mut d = if p.is_dir() { p.to_path_buf() } else { p.parent()?.to_path_buf() };
    while d.starts_with(&stop) && d != stop {
        if d.join("AppxManifest.xml").is_file() {
            return Some(d);
        }
        d = d.parent()?.to_path_buf();
    }
    None
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub dir: PathBuf,
    pub info: PackageInfo,
    /// How it was found, for the dialog: "new package folder", "from the shortcut X".
    pub how: String,
}

#[derive(Debug, Clone)]
pub struct Installed {
    pub prefix: PathBuf,
    pub title: String,
    /// The disc image it was installed from: a Windows game it installed gets it as its CD.
    pub image: PathBuf,
    pub candidates: Vec<Candidate>,
    /// Windows programs it installed (a regular Windows game, not a UWP one).
    pub programs: Vec<crate::wingames::Program>,
    pub launcher: bool,
}

fn is_unwanted_dir(p: &Path) -> bool {
    let s = p.to_string_lossy().to_lowercase();
    s.contains("uninstall") || s.contains("redist") || s.contains("directx")
}

/// What the installer added, likeliest first. Shortcuts named like uninstallers (and readmes, web links) are skipped.
fn detect(prefix: &Path, before: &Snapshot) -> Vec<Candidate> {
    let after = snapshot(prefix);
    let mut out: Vec<Candidate> = Vec::new();
    let push = |dir: PathBuf, how: String, out: &mut Vec<Candidate>| {
        if out.iter().any(|c| c.dir == dir) || is_unwanted_dir(&dir) {
            return;
        }
        if let Some(info) = install::inspect_folder(&dir) {
            if let Ok(xml) = std::fs::read_to_string(dir.join("AppxManifest.xml")) {
                if xml.contains("<Framework>true</Framework>") {
                    return;
                }
            }
            out.push(Candidate { dir, info, how });
        }
    };
    // 1. new package folders, newest first
    let mut new: Vec<PathBuf> = after.manifests.difference(&before.manifests).cloned().collect();
    new.sort_by_key(|d| std::cmp::Reverse(d.join("AppxManifest.xml").metadata().and_then(|m| m.modified()).ok()));
    for d in new {
        push(d, t!("a new package folder").into(), &mut out);
    }
    // 2. new shortcuts
    for l in after.links.difference(&before.links) {
        let Ok(data) = std::fs::read(l) else { continue };
        let Some(link) = lnk::parse(&data) else { continue };
        let fname = l.file_name().unwrap_or_default().to_string_lossy().to_string();
        if lnk::is_not_the_game(&fname, &link) {
            continue;
        }
        for win in [link.target.as_deref(), link.working_dir.as_deref()].into_iter().flatten() {
            if let Some(p) = unix_path(prefix, win) {
                if let Some(d) = manifest_above(prefix, &p) {
                    push(d, t!("the shortcut \"{name}\"", name = fname.trim_end_matches(".lnk")), &mut out);
                    break;
                }
            }
        }
    }
    // 3. new top-level folders
    for t in after.top.difference(&before.top) {
        let mut found = Vec::new();
        install::find_manifests(t, 4, &mut found);
        for d in found {
            push(d, t!("the new folder {name}", name = t.file_name().unwrap_or_default().to_string_lossy()), &mut out);
        }
    }
    out
}

/// Is a Windows program 32-bit (x86)? From its PE header's machine field.
pub fn pe_is_32bit(exe: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(exe) else { return false };
    let mut b = [0u8; 4];
    if f.seek(SeekFrom::Start(0x3c)).is_err() || f.read_exact(&mut b).is_err() {
        return false;
    }
    let pe = u32::from_le_bytes(b) as u64;
    let mut h = [0u8; 6];
    if f.seek(SeekFrom::Start(pe)).is_err() || f.read_exact(&mut h).is_err() || &h[..4] != b"PE\0\0" {
        return false;
    }
    u16::from_le_bytes([h[4], h[5]]) == 0x14c
}

/// Does a .NET program run as 32-bit although its package is neutral? An IL-only PE32 executable that requires or prefers
/// 32-bit (Visual Studio's "Prefer 32-bit", the default of Windows 8.x C# apps built for Any CPU), which Windows, and
/// wine-pogue, run as a 32-bit process.
pub fn il_runs_32bit(exe: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(exe) else { return false };
    let mut head = vec![0u8; 4096];
    let Ok(n) = f.read(&mut head) else { return false };
    head.truncate(n);
    let u16_at = |o: usize| head.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let u32_at = |o: usize| head.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let flags = (|| {
        let pe = u32_at(0x3c)?;
        if head.get(pe..pe + 4)? != b"PE\0\0" {
            return None;
        }
        let opt = pe + 24;
        if u16_at(opt)? != 0x10b || u32_at(opt + 92)? <= 14 {
            return None; // PE32+ runs as 64-bit anyway
        }
        let com = u32_at(opt + 96 + 14 * 8)?;
        if com == 0 {
            return None; // native code
        }
        let mut sec = opt + u16_at(pe + 20)?;
        for _ in 0..u16_at(pe + 6)? {
            let (va, size, raw) = (u32_at(sec + 12)?, u32_at(sec + 16)?, u32_at(sec + 20)?);
            if com >= va && com < va + size {
                return Some((raw + com - va + 16) as u64);
            }
            sec += 40;
        }
        None
    })()
    .and_then(|at| {
        let mut b = [0u8; 4];
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(u32::from_le_bytes(b))
    });
    // ILONLY, and 32BITREQUIRED or 32BITPREFERRED
    flags.is_some_and(|f| f & 1 != 0 && f & 0x20002 != 0)
}

/// Create the prefix, run the installer in it, and find what it installed. Unmounts the disc at the end.
pub fn run_installer(ctx: &Ctx, rt: &Runtime, insp: &Inspection, exe: &Path, prefix: &Path, title: &str, launcher: bool)
    -> Result<String, String> {
    let mut kept: Vec<(PathBuf, PathBuf)> = Vec::new();
    let result = (|| -> Result<(Vec<Candidate>, Vec<crate::wingames::Program>), String> {
        let bin = rt.wine_bin();
        let env = |c: &mut Command| {
            c.env("WINEPREFIX", prefix)
                .env("WINEARCH", "win64")
                .env("WINEDEBUG", "-all")
                // no Linux menu entries for the installer's shortcuts: the launcher comes from Pogue's set-up
                .env("WINEDLLOVERRIDES", rt.setup_overrides())
                .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()));
        };
        if pe_is_32bit(exe) && !bin.join("../lib/wine/i386-windows/ntdll.dll").exists() {
            return Err(t!("{program} is a 32-bit program, and this wine-pogue ({version}) can't run 32-bit programs: wine-uwp 11.22-uwp7 \
                           and later can. Update wine-pogue (Settings) and try again.",
                          program = exe.file_name().unwrap_or_default().to_string_lossy(), version = rt.wine_version().unwrap_or_else(|| "?".into())));
        }
        if !prefix.join("system.reg").exists() {
            ctx.step(t!("Creating the Wine prefix {folder}", folder = prefix.display()));
            std::fs::create_dir_all(prefix).map_err(|e| e.to_string())?;
            let mut c = Command::new(bin.join("wineboot"));
            c.arg("-i");
            env(&mut c);
            let mut ran = Ok(());
            crate::runtime::set_up(rt, prefix, || {
                ran = ctx.run_ok(&mut c, "wineboot");
                ran.is_ok()
            });
            ran?;
        }
        // only two drives: C: and D: (the disc). No Z: exposing the whole Linux filesystem, so installers default to C:
        let dos = prefix.join("dosdevices");
        let _ = std::fs::create_dir_all(&dos);
        // a shared prefix's drives are its other games' too: put back as they were afterwards
        if crate::paths::is_shared_prefix(prefix) {
            for d in ["z:", "z::", "d:"] {
                if let Ok(t) = std::fs::read_link(dos.join(d)) {
                    kept.push((dos.join(d), t));
                }
            }
        }
        for z in ["z:", "z::"] {
            let _ = std::fs::remove_file(dos.join(z));
        }
        // Wine reads a disc drive's name, which installers may check, from its device (d::): the loop device udisks
        // set up, or for an unpacked disc, none (its .windows-label has the name). One Wine made for another disc
        // mounted here would give that disc's name.
        let _ = std::fs::remove_file(dos.join("d:"));
        let _ = std::fs::remove_file(dos.join("d::"));
        std::os::unix::fs::symlink(&insp.mount.dir, dos.join("d:")).map_err(|e| t!("couldn't make drive D: for the disc: {e}", e))?;
        if let MountKind::Udisks { loop_dev } = &insp.mount.kind {
            let _ = std::os::unix::fs::symlink(loop_dev, dos.join("d::"));
        }
        let mut c = Command::new(bin.join("wine"));
        c.args(["reg", "add", "HKCU\\Software\\Wine\\Drives", "/v", "d:", "/d", "cdrom", "/f"]);
        env(&mut c);
        let _ = ctx.run(&mut c);
        let win_exe = match exe.strip_prefix(&insp.mount.dir) {
            Ok(rel) => format!("D:\\{}", rel.to_string_lossy().replace('/', "\\")),
            Err(_) => exe.to_string_lossy().to_string(),
        };
        let before = snapshot(prefix);
        let before_programs = crate::wingames::snapshot(prefix);
        let noted = crate::removal::before(prefix);
        ctx.step(t!("Installer running: finish it in its own window ({program})", program = exe.file_name().unwrap_or_default().to_string_lossy()));
        let mut c = Command::new(bin.join("wine"));
        c.arg(&win_exe).current_dir(exe.parent().unwrap_or(&insp.mount.dir));
        env(&mut c);
        let rc = ctx.run(&mut c)?;
        ctx.step(t!("Waiting for the installer's programs to finish"));
        let mut c = Command::new(bin.join("wineserver"));
        c.arg("-w");
        env(&mut c);
        let _ = ctx.run(&mut c);
        ctx.step(t!("Looking for what it installed"));
        let candidates = detect(prefix, &before);
        if let Some(n) = noted {
            n.after(crate::wingames::snapshot(prefix).new_folders(&before_programs));
        }
        // the programs it installed that aren't inside a UWP package: a regular Windows game
        let programs: Vec<crate::wingames::Program> = crate::wingames::detect(prefix, &before_programs).into_iter()
            .filter(|p| !candidates.iter().any(|c| p.exe.starts_with(&c.dir))).collect();
        if rc != 0 {
            if candidates.is_empty() && programs.is_empty() {
                return Err(t!("the installer didn't run to the end (exit status {rc}); its notice's Output button shows what it said", rc));
            }
            ctx.warning(t!("the installer exited with status {rc}", rc));
        }
        Ok((candidates, programs))
    })();
    // an unpacked disc that installed a Windows game is kept as that game's disc (insert_disc), not unpacked again
    if insp.mount.kind == MountKind::Extracted && result.as_ref().is_ok_and(|(_, p)| !p.is_empty()) {
        let dest = disc_dir(&insp.mount.iso);
        let _ = std::fs::remove_dir_all(&dest);
        if std::fs::create_dir_all(dest.parent().unwrap_or(&dest)).is_ok() && std::fs::rename(&insp.mount.dir, &dest).is_ok() {
            let _ = std::fs::write(dest.join(DISC_DONE), "");
        }
    }
    ctx.step(t!("Unmounting the disc"));
    unmount(&insp.mount);
    // the loop device may be another disc's next
    let _ = std::fs::remove_file(prefix.join("dosdevices/d::"));
    if crate::paths::is_shared_prefix(prefix) {
        let _ = std::fs::remove_file(prefix.join("dosdevices/d:"));
        for (link, target) in &kept {
            let _ = std::fs::remove_file(link);
            let _ = std::os::unix::fs::symlink(target, link);
        }
    }
    let (candidates, programs) = result?;
    let n = candidates.len();
    let p = programs.len();
    ctx.ui(UiEvent::IsoInstalled(Installed { prefix: prefix.to_path_buf(), title: title.to_string(), image: insp.mount.iso.clone(),
                                             candidates, programs, launcher }));
    Ok(match (n, p) {
        (0, 0) => t!("The installer finished, but nothing to set up was found: choose its folder").into(),
        (0, _) => t!("The installer finished: it installed a Windows game").into(),
        (1, _) => t!("The installer finished").into(),
        (n, _) => tn!(n, "The installer finished: {n} package found", "The installer finished: {n} packages found"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names() {
        let t = std::env::temp_dir().join(format!("pogue-short-{}", std::process::id()));
        let c = t.join("drive_c");
        std::fs::create_dir_all(c.join("Program Files/Myst32")).unwrap();
        std::fs::create_dir_all(c.join("Program Files (x86)")).unwrap();
        std::fs::create_dir_all(c.join("ProgramData")).unwrap();
        std::fs::write(c.join("Program Files/Myst32/myst32.exe"), b"MZ").unwrap();
        assert_eq!(unix_path(&t, "C:\\PROG~FBU\\Myst32\\myst32.exe"), Some(c.join("Program Files/Myst32/myst32.exe")));
        assert_eq!(unix_path(&t, "C:\\PROGRA~1\\MYST32\\MYST32.EXE"), Some(c.join("Program Files/Myst32/myst32.exe")));
        assert_eq!(unix_path(&t, "C:\\PROG~FBU\\Nothing\\x.exe"), None);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn an_autorun_in_another_alphabet() {
        let root = std::env::temp_dir().join(format!("pogue-autorun-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // (Shift-JIS, which isn't UTF-8)
        std::fs::write(root.join("AUTORUN.INF"), b"[autorun]\r\n;\x93\xfa\x96\x7b\x8c\xea\r\nOPEN=start.exe /x\r\n").unwrap();
        let r = rank_installers(&root, vec![root.join("setup.exe"), root.join("Start.exe")]);
        assert_eq!(r[0], root.join("Start.exe"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_autorun_that_is_a_link_or_endless() {
        let root = std::env::temp_dir().join(format!("pogue-autorun-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink("/dev/zero", root.join("autorun.inf")).unwrap();
        assert_eq!(small_file(&root.join("autorun.inf")), None);
        assert_eq!(rank_installers(&root, vec![root.join("setup.exe")]), [root.join("setup.exe")]);
        std::fs::write(root.join("big"), vec![b'a'; (1 << 20) + 5]).unwrap();
        assert_eq!(small_file(&root.join("big")).map(|d| d.len()), Some(1 << 20));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn images_of_one_name_have_their_own_folders() {
        let (a, b) = (unpack_dir(Path::new("/a/Game.iso")), unpack_dir(Path::new("/b/Game.iso")));
        assert_ne!(a, b);
        assert_eq!(a.file_name(), disc_dir(Path::new("/a/Game.iso")).file_name());
    }

    #[test]
    fn ranking() {
        let root = PathBuf::from("/m");
        let exes = vec![root.join("Redist/vc_redist.x64.exe"), root.join("game.exe"), root.join("Setup.exe"), root.join("deep/a/b/setup2.exe")];
        let r = rank_installers(&root, exes);
        assert_eq!(r[0], root.join("Setup.exe"));
        assert!(!r.iter().any(|p| p.to_string_lossy().contains("vc_redist")));
    }

    #[test]
    fn il_32bit_preference() {
        // wine-pogue's CLR test apps (its tests/clr/build.sh), when copied into target/clrtest: Any CPU, and Any CPU
        // preferring 32-bit
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/clrtest");
        if dir.join("xamlapp32.exe").is_file() {
            assert!(il_runs_32bit(&dir.join("xamlapp32.exe")));
            assert!(!il_runs_32bit(&dir.join("xamlapp.exe")));
        }
        assert!(!il_runs_32bit(std::path::Path::new("/nonexistent.exe")));
    }

    #[test]
    fn pe_machine() {
        let t = std::env::temp_dir().join(format!("uwp-pe-{}", std::process::id()));
        for (machine, want) in [(0x14cu16, true), (0x8664u16, false)] {
            let mut d = vec![0u8; 0x100];
            d[0] = b'M';
            d[1] = b'Z';
            d[0x3c] = 0x80;
            d[0x80..0x84].copy_from_slice(b"PE\0\0");
            d[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
            std::fs::write(&t, &d).unwrap();
            assert_eq!(pe_is_32bit(&t), want);
        }
        let _ = std::fs::remove_file(&t);
    }

    #[test]
    fn frameworks() {
        assert!(install::manifest_is_framework("<Properties><Framework>true</Framework></Properties>"));
        assert!(!install::manifest_is_framework("<Properties><DisplayName>x</DisplayName></Properties>"));
    }

    #[test]
    fn win_paths() {
        let t = std::env::temp_dir().join(format!("uwp-iso-{}", std::process::id()));
        std::fs::create_dir_all(t.join("drive_c/Games/Halo Wars 2")).unwrap();
        assert_eq!(unix_path(&t, "C:\\games\\HALO WARS 2"), Some(t.join("drive_c/Games/Halo Wars 2")));
        assert_eq!(unix_path(&t, "C:\\nope"), None);
        std::fs::remove_dir_all(&t).unwrap();
    }
}
