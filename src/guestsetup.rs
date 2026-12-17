//! Setting a whole Windows up for Pogue (guestos.rs): installing it from its own media, tuning it, and its drivers.
//!
//! - Installing. Windows 3.x from its setup disks (folders, or floppy images): their files are copied into one folder,
//!   C:\WININST of a new C: folder, and its SETUP runs from there in DOSBox-X's DOS, with no disk to swap. Windows 95,
//!   98 and ME from their CD (a folder, an .iso or a .cue): DOSBox-X's own way, an empty formatted hard disk image
//!   (FAT16 for 95, which its first release needs; FAT32 for 98 and ME), the CD's setup folder copied onto it and its
//!   SETUP run from there, an answer file (MSBATCH.INF, with the product key the player types) skipping most of its
//!   questions; once its first restart has put WIN.COM on C:, C: boots. wine-pogue's winevdm does it
//!   (WINEDOSBOX_BOOT_SETUP ...); the entry boots as usual once the run that installed it ends with Windows there.
//! - Tuning (`tune`): changes made while Windows is off, each listed to the player first. No ScanDisk at start
//!   after a force quit, no logo or wait (MSDOS.SYS); Windows 98 and ME's file cache limited, so that they can have
//!   256 MB (up to 512 MB); no screen saver; no power management standby.
//! - Drivers (`drivers`), for Windows 3.x (9x and ME have their own for DOSBox-X's S3 card and Sound Blaster 16):
//!   S3's display driver (downloaded by wine-pogue's win16rt, with its SHA-256 pinned), 800x600 with 256 colours, and
//!   Windows 3.1's own Sound Blaster driver from its setup files.
use crate::disc::fat::Fat;
use crate::guestos::{Disk, Folder, OsSettings, OsVersion};
use crate::paths;
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::path::{Path, PathBuf};

/// How a Windows being installed is set up: kept with its entry until the run that installs it ends with it there.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct OsInstall {
    /// Windows 9x's CD: its folder, .iso or .cue. Empty for Windows 3.x (its files are copied onto C:).
    pub media: PathBuf,
    /// The setup folder: on the CD (WIN95, WIN98, WIN9X), copied to C: with it; Windows 3.x's on C: (WININST).
    pub setup_dir: String,
    /// SETUP's arguments.
    pub args: String,
    /// A folder of files copied beside SETUP (MSBATCH.INF), deleted once Windows is installed (its product key).
    pub files: PathBuf,
    /// The disk image to make, as IMGMAKE's type and FAT ("hd_8gig 32").
    pub make: String,
}

impl OsInstall {
    /// winevdm's variables for it.
    pub fn env(&self, version: OsVersion) -> Vec<(&'static str, String)> {
        let mut v = Vec::new();
        if version.is_9x() {
            v.push(("WINEDOSBOX_BOOT_SETUP", self.media.to_string_lossy().to_string()));
            v.push(("WINEDOSBOX_BOOT_SETUP_DIR", self.setup_dir.clone()));
        } else {
            v.push(("WINEDOSBOX_BOOT_SETUP", self.setup_dir.clone()));
        }
        if !self.args.is_empty() {
            v.push(("WINEDOSBOX_BOOT_SETUP_ARGS", self.args.clone()));
        }
        if !self.files.as_os_str().is_empty() && self.files.is_dir() {
            v.push(("WINEDOSBOX_BOOT_SETUP_FILES", self.files.to_string_lossy().to_string()));
        }
        if !self.make.is_empty() {
            v.push(("WINEDOSBOX_BOOT_MAKE", self.make.clone()));
        }
        v
    }
}

/// Windows' own setup media, found where a folder or file was dropped.
#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub version: OsVersion,
    pub kind: MediaKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MediaKind {
    /// Windows 3.x's setup disks, in order: folders, or floppy images.
    Disks(Vec<PathBuf>),
    /// Windows 9x's CD (a folder, an .iso or a .cue) and its setup folder on it.
    Cd { source: PathBuf, dir: String },
}

impl Media {
    /// Where it was found, to show.
    pub fn source(&self) -> &Path {
        match &self.kind {
            MediaKind::Disks(d) => d.first().map(PathBuf::as_path).unwrap_or(Path::new("")),
            MediaKind::Cd { source, .. } => source,
        }
    }
}

/// The 9x setup folders, by version.
const CD_DIRS: [&str; 3] = ["WIN95", "WIN98", "WIN9X"];

fn ext_is(p: &Path, exts: &[&str]) -> bool {
    p.extension().is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A floppy disk image's file system (at most a 2.88 MB disk).
fn floppy(p: &Path) -> Option<Fat> {
    if !p.is_file() || !ext_is(p, &["img", "ima", "vfd", "flp", "dsk"]) || p.metadata().ok()?.len() > 2949120 {
        return None;
    }
    Fat::open(p)
}

/// Whether a disk (folder or floppy) is Windows 3.x's first setup disk: its SETUP.EXE and SETUP.INF, with
/// Windows' compressed files beside them.
fn is_win3_disk1(d: &mut dyn Disk) -> bool {
    d.exists(&["SETUP.EXE"]) && d.exists(&["SETUP.INF"])
        && ["WIN.SR_", "USER.EX_", "GDI.EX_", "KRNL386.EX_", "SYSTEM.SR_"].iter().any(|f| d.exists(&[f]))
}

/// Whether a disk holds compressed setup files ("*.??_"), as each of Windows 3.x's setup disks does.
fn has_setup_files(d: &mut dyn Disk) -> bool {
    d.list(&[]).iter().any(|(n, dir)| !dir && n.ends_with('_'))
}

/// 3.0 or 3.1, from the disks' files: SHELL.DLL came with 3.1.
fn win3_version(disks: &mut [Box<dyn Disk>]) -> OsVersion {
    if disks.iter_mut().any(|d| d.exists(&["SHELL.DL_"]) || d.exists(&["SHELL.DLL"])) { OsVersion::Win31 } else { OsVersion::Win30 }
}

fn open_disk(p: &Path) -> Option<Box<dyn Disk>> {
    if p.is_dir() {
        return Some(Box::new(Folder(p.to_path_buf())));
    }
    floppy(p).map(|f| Box::new(f) as Box<dyn Disk>)
}

/// Natural order, so DISK10 comes after DISK9.
fn natural_key(p: &Path) -> (String, u64) {
    let n = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let digits: String = n.chars().rev().take_while(|c| c.is_ascii_digit() || !c.is_alphanumeric()).collect::<String>().chars().rev().filter(char::is_ascii_digit).collect();
    let stem: String = n.trim_end_matches(|c: char| c.is_ascii_digit() || !c.is_alphanumeric()).to_string();
    (stem, digits.parse().unwrap_or(0))
}

/// Windows 3.x's setup disks around its first one: the other folders or floppy images beside it holding setup files.
fn disks_around(first: &Path) -> Vec<PathBuf> {
    let Some(dir) = first.parent() else { return vec![first.to_path_buf()] };
    let folder = first.is_dir();
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().take(100).map(|e| e.path())
        .filter(|p| p != first && p.is_dir() == folder)
        .filter(|p| open_disk(p).is_some_and(|mut d| has_setup_files(d.as_mut())))
        .collect();
    found.sort_by_key(|p| natural_key(p));
    let mut out = vec![first.to_path_buf()];
    out.extend(found);
    out
}

/// The version of 9x setup on a CD, from its SETUP.EXE's version resource.
fn cd_version(dir: &str, setup: Option<&[u8]>) -> OsVersion {
    match setup.and_then(crate::guestos::file_version) {
        Some((4, 0, _)) => OsVersion::Win95,
        Some((4, 10, b)) if b >= 2222 => OsVersion::Win98Se,
        Some((4, 10, _)) => OsVersion::Win98,
        Some((4, 90, _)) => OsVersion::WinMe,
        _ => match dir {
            "WIN95" => OsVersion::Win95,
            "WIN9X" => OsVersion::WinMe,
            _ => OsVersion::Win98,
        },
    }
}

/// Windows' setup media in a folder or file: 3.x's setup disks (a folder of them, the first one, or a floppy image),
/// or 95, 98 or ME's CD (its folder, .iso or .cue).
pub fn detect_media(p: &Path) -> Option<Media> {
    if p.is_dir() {
        // a 9x CD's folder
        let mut cd = Folder(p.to_path_buf());
        for dir in CD_DIRS {
            if cd.exists(&[dir, "SETUP.EXE"]) {
                let setup = cd.read(&[dir, "SETUP.EXE"], 4 << 20);
                return Some(Media { version: cd_version(dir, setup.as_deref()), kind: MediaKind::Cd { source: p.to_path_buf(), dir: dir.into() } });
            }
        }
        // Windows 3.x's first disk, or a folder of its disks (folders or floppy images)
        let first = if is_win3_disk1(&mut Folder(p.to_path_buf())) { Some(p.to_path_buf()) } else {
            let mut inside: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().take(100).map(|e| e.path()).collect();
            inside.sort_by_key(|x| natural_key(x));
            inside.into_iter().find(|x| open_disk(x).is_some_and(|mut d| is_win3_disk1(d.as_mut())))
        };
        let first = first?;
        let disks = disks_around(&first);
        let mut opened: Vec<Box<dyn Disk>> = disks.iter().filter_map(|d| open_disk(d)).collect();
        return Some(Media { version: win3_version(&mut opened), kind: MediaKind::Disks(disks) });
    }
    if let Some(mut f) = floppy(p) {
        if !is_win3_disk1(&mut f) {
            return None;
        }
        let disks = disks_around(p);
        let mut opened: Vec<Box<dyn Disk>> = disks.iter().filter_map(|d| open_disk(d)).collect();
        return Some(Media { version: win3_version(&mut opened), kind: MediaKind::Disks(disks) });
    }
    // a CD image DOSBox-X mounts itself
    if p.is_file() && ext_is(p, &["iso", "cue"]) {
        let mut r = crate::disc::Reader::open(crate::disc::track(p).ok()?).ok()?;
        let listing = crate::disc::list(&mut r).ok()?;
        for dir in CD_DIRS {
            let want = Path::new(dir).join("SETUP.EXE");
            let Some(e) = listing.entries.iter().find(|e| !e.dir && e.path.to_string_lossy().eq_ignore_ascii_case(&want.to_string_lossy())) else { continue };
            let setup = crate::disc::read_file(&mut r, e, 4 << 20).ok();
            return Some(Media { version: cd_version(dir, setup.as_deref()), kind: MediaKind::Cd { source: p.to_path_buf(), dir: dir.into() } });
        }
    }
    None
}

/// Where Pogue keeps the Windows it installs: a folder each.
pub fn systems_dir() -> PathBuf {
    paths::gui_data().join("systems")
}

/// The C: a new Windows gets: Windows 3.x's folder, or the disk image of 9x.
pub fn new_disk(version: OsVersion, id: &str) -> PathBuf {
    let dir = systems_dir().join(id);
    if version.is_9x() { dir.join("C.img") } else { dir.join("C") }
}

/// An answer file for 9x setup: the questions it can skip (no startup disk, no network, the usual components), the
/// player's name, and the product key when one was typed (else setup asks).
pub fn msbatch(version: OsVersion, name: &str, key: &str) -> String {
    let clean = |s: &str| s.chars().filter(|c| !matches!(c, '"' | '\r' | '\n')).collect::<String>();
    let key = clean(key).trim().to_uppercase();
    let mut s = String::from("[Setup]\r\nExpress=1\r\nInstallType=1\r\nInstallDir=\"C:\\WINDOWS\"\r\nEBD=0\r\nChangeDir=0\r\n\
        OptionalComponents=1\r\nNetwork=0\r\nSystem=0\r\nCCP=0\r\nCleanBoot=0\r\nDisplay=0\r\nPenWinWarning=0\r\nProductType=1\r\n\
        Uninstall=0\r\nNoPrompt2Boot=1\r\nNoDirWarn=1\r\nVRC=0\r\nDevicePath=0\r\n");
    if !key.is_empty() {
        // 95's CD key is its product ID; 98 and ME's is the 25-character product key
        if version == OsVersion::Win95 {
            s += &format!("ProductID=\"{key}\"\r\n");
        } else {
            s += &format!("ProductKey=\"{key}\"\r\n");
        }
    }
    s += &format!("\r\n[NameAndOrg]\r\nName=\"{}\"\r\nOrg=\"\"\r\nDisplay=0\r\n", clean(name).trim());
    s += "\r\n[Network]\r\nDisplay=0\r\nClients=\r\nProtocols=\r\nServices=\r\n";
    s
}

/// A new Windows' entry settings: where it goes and how it installs. `files`: the folder its answer file goes in.
pub fn plan_install(media: &Media, id: &str) -> (OsSettings, OsInstall) {
    let disk = new_disk(media.version, id);
    let install = match &media.kind {
        MediaKind::Disks(_) => OsInstall { setup_dir: "WININST".into(), ..Default::default() },
        MediaKind::Cd { source, dir } => {
            let (args, make) = match media.version {
                // 95's first release can't use FAT32
                OsVersion::Win95 => ("MSBATCH.INF /is /iq", "hd_2gig 16"),
                OsVersion::WinMe => ("MSBATCH.INF /is /iq /ie /im /nm", "hd_8gig 32"),
                _ => ("MSBATCH.INF /is /iq /ie /im /nm", "hd_8gig 32"),
            };
            OsInstall { media: source.clone(), setup_dir: dir.clone(), args: args.into(), files: systems_dir().join(id).join("setup"),
                        make: make.into() }
        }
    };
    let os = OsSettings { version: Some(media.version), disk, ..Default::default() };
    (os, install)
}

/// Copies Windows 3.x's setup disks' files into one folder (C:\WININST): every file of each, names in capitals.
pub fn copy_disks(disks: &[PathBuf], dest: &Path) -> Result<usize, String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut n = 0;
    for d in disks {
        if d.is_dir() {
            for e in std::fs::read_dir(d).map_err(|e| format!("{}: {e}", d.display()))?.flatten() {
                if e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                    let name = e.file_name().to_string_lossy().to_uppercase();
                    std::fs::copy(e.path(), dest.join(&name)).map_err(|err| format!("{}: {err}", e.path().display()))?;
                    n += 1;
                }
            }
        } else {
            let mut f = floppy(d).ok_or_else(|| t!("{file} isn't a floppy disk image Pogue can read", file = d.display()))?;
            for e in f.root() {
                if e.dir {
                    continue;
                }
                let data = f.read(&e, 4 << 20).ok_or_else(|| format!("{}: {}", d.display(), e.name))?;
                std::fs::write(dest.join(&e.name), data).map_err(|err| format!("{}: {err}", dest.display()))?;
                n += 1;
            }
        }
    }
    Ok(n)
}

/// Whether a Windows being installed is there now: its WIN.COM (and 9x's kernel32) on C:.
pub fn installed(os: &OsSettings) -> bool {
    let Some(mut d) = open_system(os, false) else { return false };
    crate::guestos::which_windows(d.as_mut()).is_some()
}

/// Its C: to read (or write): the folder, or the image's file system.
fn open_system(os: &OsSettings, write: bool) -> Option<Box<dyn Disk>> {
    if os.disk.is_dir() {
        return Some(Box::new(Folder(os.disk.clone())));
    }
    let f = if write { Fat::open_rw(&os.disk) } else { Fat::open(&os.disk) }?;
    Some(Box::new(f))
}

// ---- INI files ----

/// A key's value in an INI file's section (names compared without regard to case).
pub fn ini_get(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            inside = l.trim_start_matches('[').trim_end_matches(']').trim().eq_ignore_ascii_case(section);
            continue;
        }
        if inside {
            if let Some((k, v)) = l.split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

/// An INI file with a key set (Some) or removed (None) in a section, the rest as it was (its CR LF line ends); the
/// section is added at its end when it isn't there. A key set the same is left alone.
pub fn ini_set(text: &str, section: &str, key: &str, value: Option<&str>) -> String {
    let nl = if text.contains("\r\n") || text.is_empty() { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(|l| l.trim_end_matches('\r').to_string()).collect();
    let mut start = None;
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        if t.starts_with('[') && t.trim_start_matches('[').trim_end_matches(']').trim().eq_ignore_ascii_case(section) {
            start = Some(i);
            break;
        }
    }
    match start {
        Some(s) => {
            let end = lines.iter().enumerate().skip(s + 1).find(|(_, l)| l.trim().starts_with('[')).map(|(i, _)| i).unwrap_or(lines.len());
            let found = (s + 1..end).find(|&i| lines[i].split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))
                && !lines[i].trim_start().starts_with(';'));
            match (found, value) {
                (Some(i), Some(v)) => lines[i] = format!("{key}={v}"),
                (Some(i), None) => { lines.remove(i); }
                (None, Some(v)) => {
                    // after the section's last line that isn't empty
                    let mut at = end;
                    while at > s + 1 && lines[at - 1].trim().is_empty() {
                        at -= 1;
                    }
                    lines.insert(at, format!("{key}={v}"));
                }
                (None, None) => {}
            }
        }
        None => {
            let Some(v) = value else { return text.to_string() };
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push(format!("[{section}]"));
            lines.push(format!("{key}={v}"));
        }
    }
    let mut out = lines.join(nl);
    out.push_str(nl);
    out
}

/// Text from a Windows file (code page 437/1252 bytes kept as they are, through Latin-1).
fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}
fn bytes(s: &str) -> Vec<u8> {
    s.chars().map(|c| c as u32 as u8).collect()
}

/// MSDOS.SYS with its [Options] set, kept at least as long as it was (and at least 1024 bytes, which Windows 9x
/// needs: its padding lines of x's grow or shrink to make up the difference).
pub fn msdos_sys(old: &[u8], options: &[(&str, &str)]) -> Vec<u8> {
    let text = latin1(old);
    let mut kept: Vec<&str> = text.lines().filter(|l| !(l.starts_with(";x") || l.trim_start_matches(';').chars().all(|c| c == 'x') && l.len() > 10)).collect();
    // the comment that goes with the padding comes back with it
    kept.retain(|l| !(l.contains("The following lines are required for compatibility") || l.contains("Do not remove them (MSDOS.SYS") || l.trim() == ";"));
    let mut body = kept.join("\r\n");
    while body.ends_with("\r\n\r\n") {
        body.truncate(body.len() - 2);
    }
    for (k, v) in options {
        body = ini_set(&body, "Options", k, Some(v));
    }
    let mut out = body.trim_end().to_string() + "\r\n;\r\n;The following lines are required for compatibility with other programs.\r\n\
        ;Do not remove them (MSDOS.SYS needs to be >1024 bytes).\r\n";
    let want = old.len().max(1024);
    while out.len() < want {
        let left = want - out.len();
        // ";xxx...\r\n": at most 70 x's a line, at least one
        let xs = left.saturating_sub(3).clamp(1, 70);
        out += &format!(";{}\r\n", "x".repeat(xs));
    }
    bytes(&out)
}

// ---- tuning ----

/// The changes `tune` makes to this Windows, to list to the player.
pub fn tune_plan(version: OsVersion) -> Vec<String> {
    let mut v = Vec::new();
    if version.is_9x() {
        v.push(t!("ScanDisk doesn't run at start after a force quit, and Windows starts without its logo or waiting for keys (MSDOS.SYS)").to_string());
    }
    if matches!(version, OsVersion::Win98 | OsVersion::Win98Se | OsVersion::WinMe) {
        v.push(t!("Its file cache is limited (SYSTEM.INI's MaxFileCache), so that it can have more memory: 256 MB, up to 512 MB").to_string());
    }
    v.push(t!("No screen saver").to_string());
    if matches!(version, OsVersion::Win98 | OsVersion::Win98Se | OsVersion::WinMe) {
        v.push(t!("Power management never puts the PC on standby (its Always On scheme, set as Windows next starts)").to_string());
    }
    v
}

/// The registry settings imported once, by REGEDIT in DOS (AUTOEXEC.BAT) before Windows next starts: the Always On power
/// scheme. (WIN.INI's run= can't do it: it takes each word for a program of its own.)
const POGUE_REG: &str = "REGEDIT4\r\n\r\n[HKEY_CURRENT_USER\\Control Panel\\PowerCfg]\r\n\"CurrentPowerPolicy\"=\"2\"\r\n\r\n\
    [HKEY_CURRENT_USER\\Control Panel\\Desktop]\r\n\"ScreenSaveActive\"=\"0\"\r\n";

/// Tunes it for Pogue, while it is off: what tune_plan lists. The memory it is given goes up to match (98 and ME:
/// 256 MB). What was done, to say.
pub fn tune(version: OsVersion, os: &mut OsSettings) -> Result<Vec<String>, String> {
    let mut d = open_system(os, true).ok_or_else(|| t!("{file} can't be opened", file = os.disk.display()))?;
    let (_, windir) = crate::guestos::which_windows(d.as_mut()).ok_or_else(|| t!("There's no Windows on {file}", file = os.disk.display()))?;
    let w = windir.as_str();
    let read = |d: &mut Box<dyn Disk>, path: &[&str]| d.read(path, 1 << 20).map(|b| latin1(&b));
    if version.is_9x() {
        if let Some(old) = d.read(&["MSDOS.SYS"], 64 << 10) {
            let new = msdos_sys(&old, &[("AutoScan", "0"), ("BootDelay", "0"), ("Logo", "0")]);
            if new != old {
                d.write(&["MSDOS.SYS"], &new)?;
            }
        }
    }
    let mut system = read(&mut d, &[w, "SYSTEM.INI"]).ok_or_else(|| t!("{file} has no SYSTEM.INI", file = os.disk.display()))?;
    let before = system.clone();
    let big = matches!(version, OsVersion::Win98 | OsVersion::Win98Se | OsVersion::WinMe);
    if big {
        system = ini_set(&system, "vcache", "MaxFileCache", Some("393216"));
    }
    system = ini_set(&system, "boot", "SCRNSAVE.EXE", None);
    if system != before {
        d.write(&[w, "SYSTEM.INI"], &bytes(&system))?;
    }
    if let Some(win) = read(&mut d, &[w, "WIN.INI"]) {
        let mut new = ini_set(&win, "windows", "ScreenSaveActive", Some("0"));
        if big {
            d.write(&[w, "POGUE.REG"], POGUE_REG.as_bytes())?;
            // what an earlier Pogue put there
            if let Some(run) = ini_get(&new, "windows", "run").filter(|r| r.to_ascii_lowercase().contains("pogue.reg")) {
                let lower = run.to_ascii_lowercase();
                let at = lower.find("regedit /s").unwrap_or(0);
                let end = lower.find("pogue.reg").map_or(run.len(), |i| i + "pogue.reg".len());
                let rest = format!("{} {}", &run[..at], &run[end..]);
                new = ini_set(&new, "windows", "run", Some(rest.split_whitespace().collect::<Vec<_>>().join(" ").as_str()));
            }
            let auto = d.read(&["AUTOEXEC.BAT"], 1 << 20).map(|b| latin1(&b)).unwrap_or_default();
            if !auto.to_ascii_lowercase().contains("pogue.reg") {
                let mut auto = auto.trim_end_matches(['\r', '\n', '\x1a']).to_string();
                if !auto.is_empty() {
                    auto += "\r\n";
                }
                auto += &format!("if exist C:\\{w}\\POGUE.REG C:\\{w}\\REGEDIT.EXE C:\\{w}\\POGUE.REG\r\n\
                    if exist C:\\{w}\\POGUE.REG del C:\\{w}\\POGUE.REG\r\n");
                d.write(&["AUTOEXEC.BAT"], &bytes(&auto))?;
            }
        }
        if new != win {
            d.write(&[w, "WIN.INI"], &bytes(&new))?;
        }
    }
    if big && os.memory.is_none_or(|m| m < 256) {
        os.memory = Some(256);
    }
    os.tuned = true;
    Ok(tune_plan(version))
}

// ---- drivers (Windows 3.x) ----

/// S3's driver archive, as win16rt downloads it (wine-pogue's downloads.txt and win16rt's table: the same).
const S3_ARCHIVE: &str = "s3drivers.zip";
const S3_SHA256: &str = "52bd9c40a791b51651652e569bd9ccdf3f6aebf93819ee694719f9b6cec97c1c";

/// Where win16rt keeps what it downloads (Wine's download cache).
fn win16_cache() -> PathBuf {
    paths::cache_home().join("wine").join("win16")
}

/// The drivers `drivers` installs, to list.
pub fn drivers_plan(version: OsVersion) -> Vec<String> {
    if version != OsVersion::Win31 {
        return Vec::new();
    }
    vec![
        t!("S3's display driver: 800 by 600 with 256 colours (downloaded from the Internet Archive)").to_string(),
        t!("Windows' own Sound Blaster driver, and Ad Lib music, from its setup files").to_string(),
    ]
}

/// The S3 archive, checked against its SHA-256, when win16rt has it.
fn s3_archive() -> Option<Vec<u8>> {
    let data = std::fs::read(win16_cache().join(S3_ARCHIVE)).ok()?;
    let sum = sha2::Sha256::digest(&data);
    (sum.iter().map(|b| format!("{b:02x}")).collect::<String>() == S3_SHA256).then_some(data)
}

/// Whether the S3 driver is ready to install (win16rt --drivers fetches it).
pub fn have_s3() -> bool {
    s3_archive().is_some()
}

/// A file from Windows 3.1's setup: in its WINDOWS\SYSTEM folder already, or compressed on its disks (WININST).
fn setup_file(d: &mut Box<dyn Disk>, w: &str, name: &str) -> Option<Vec<u8>> {
    if let Some(b) = d.read(&[w, "SYSTEM", name], 4 << 20) {
        return Some(b);
    }
    let packed = format!("{}_", &name[..name.len() - 1]);
    let b = d.read(&["WININST", &packed], 4 << 20)?;
    szdd_expand(&b).or_else(|| kwaj_expand(&b))
}

/// Installs Windows 3.1's drivers into its folder (only a folder: Windows 3.x from an image keeps its own): S3's
/// display driver at 800x600, 256 colours, when it isn't using another than VGA's; its Sound Blaster and Ad Lib
/// drivers when it has no sound driver. What was done.
pub fn drivers(version: OsVersion, os: &OsSettings) -> Result<Vec<String>, String> {
    if version != OsVersion::Win31 || !os.disk.is_dir() {
        return Ok(Vec::new());
    }
    let mut d: Box<dyn Disk> = Box::new(Folder(os.disk.clone()));
    let (_, windir) = crate::guestos::which_windows(d.as_mut()).ok_or_else(|| t!("There's no Windows on {file}", file = os.disk.display()))?;
    let w = windir.as_str();
    let mut system = d.read(&[w, "SYSTEM.INI"], 1 << 20).map(|b| latin1(&b)).ok_or_else(|| t!("{file} has no SYSTEM.INI", file = os.disk.display()))?;
    let before = system.clone();
    let mut done = Vec::new();

    // display: only over Windows' VGA driver (or none chosen yet)
    let display = ini_get(&system, "boot", "display.drv").unwrap_or_default().to_ascii_lowercase();
    if display.is_empty() || display == "vga.drv" {
        let zip = s3_archive().ok_or_else(|| t!("S3's display driver hasn't been downloaded (wine-pogue's win16rt --drivers)").to_string())?;
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(|e| e.to_string())?;
        for name in ["S3VSND.DRV", "VDDS3VSN.386", "S3911GRB.3GR", "VGACOLOR.2GR"] {
            let mut f = z.by_name(name).map_err(|e| t!("{archive} has no {file}: {error}", archive = S3_ARCHIVE, file = name, error = e.to_string()).to_string())?;
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut data).map_err(|e| e.to_string())?;
            d.write(&[w, "SYSTEM", name], &data)?;
        }
        for (k, v) in [("display.drv", "s3vsnd.drv"), ("386grabber", "s3911grb.3gr"), ("286grabber", "vgacolor.2gr")] {
            system = ini_set(&system, "boot", k, Some(v));
        }
        system = ini_set(&system, "boot.description", "display.drv", Some("S3 864 1.41B5  800x600   256 colors SF"));
        system = ini_set(&system, "386Enh", "display", Some("vdds3vsn.386"));
        for (k, v) in [("dac-type", "nbt"), ("polygon-support", "on"), ("ellipse-support", "on"), ("scache", "on"), ("textrmw", "0"),
                       ("fastmmio", "on"), ("screen-size", "800"), ("color-format", "8"), ("dpi", "96")] {
            system = ini_set(&system, "DISPLAY", k, Some(v));
        }
        done.push(drivers_plan(version)[0].clone());
    }

    // sound: Windows' Sound Blaster 1.5 driver (DOSBox-X's Sound Blaster 16 plays what it sends) and Ad Lib music
    let has_wave = ini_get(&system, "drivers", "wave").is_some_and(|v| !v.is_empty());
    if !has_wave {
        let files = ["SNDBLST2.DRV", "VSBD.386", "MSADLIB.DRV", "VADLIBD.386"];
        let mut got = Vec::new();
        for name in files {
            match setup_file(&mut d, w, name) {
                Some(b) => got.push((name, b)),
                None => break,
            }
        }
        if got.len() == files.len() {
            for (name, b) in &got {
                d.write(&[w, "SYSTEM", name], b)?;
            }
            system = ini_set(&system, "drivers", "Wave", Some("sndblst2.drv"));
            system = ini_set(&system, "drivers", "MIDI", Some("msadlib.drv"));
            // [386Enh] can hold several device= lines: added, never replacing another
            for dev in ["vsbd.386", "vadlibd.386"] {
                if !system.to_ascii_lowercase().contains(&format!("device={dev}")) {
                    system = add_line(&system, "386Enh", &format!("device={dev}"));
                }
            }
            for (k, v) in [("Port", "220"), ("Int", "7"), ("DmaChannel", "1")] {
                system = ini_set(&system, "sndblst.drv", k, Some(v));
            }
            done.push(drivers_plan(version)[1].clone());
        }
    }
    if system != before {
        d.write(&[w, "SYSTEM.INI"], &bytes(&system))?;
    }
    Ok(done)
}

/// An INI file with a line added at the end of a section (made when missing), for keys a section has several of.
fn add_line(text: &str, section: &str, line: &str) -> String {
    let marker = "__pogue_marker__";
    let with = ini_set(text, section, marker, Some("1"));
    with.replace(&format!("{marker}=1"), line)
}

// ---- Microsoft's COMPRESS.EXE files ----

/// A file compressed by Microsoft's COMPRESS.EXE (SZDD, as on Windows 3.x's setup disks: "SNDBLST2.DR_").
pub fn szdd_expand(b: &[u8]) -> Option<Vec<u8>> {
    if b.len() < 14 || &b[..8] != b"SZDD\x88\xf0\x27\x33" || b[8] != b'A' {
        return None;
    }
    let size = u32::from_le_bytes([b[10], b[11], b[12], b[13]]) as usize;
    let mut out = Vec::with_capacity(size);
    let mut window = [b' '; 4096];
    let mut pos = 4096 - 16;
    let mut i = 14;
    while i < b.len() && out.len() < size {
        let flags = b[i];
        i += 1;
        for bit in 0..8 {
            if i >= b.len() || out.len() >= size {
                break;
            }
            if flags & (1 << bit) != 0 {
                let c = b[i];
                i += 1;
                out.push(c);
                window[pos] = c;
                pos = (pos + 1) & 4095;
            } else {
                if i + 1 >= b.len() {
                    break;
                }
                let (lo, hi) = (b[i] as usize, b[i + 1] as usize);
                i += 2;
                let mut at = lo | ((hi & 0xf0) << 4);
                let len = (hi & 0x0f) + 3;
                for _ in 0..len {
                    let c = window[at];
                    out.push(c);
                    window[pos] = c;
                    pos = (pos + 1) & 4095;
                    at = (at + 1) & 4095;
                }
            }
        }
    }
    out.truncate(size);
    (out.len() == size).then_some(out)
}

/// A file compressed by COMPRESS.EXE's later KWAJ format, as on Windows 3.1's setup disks: stored, XORed, or LZ
/// with Huffman codes (method 3: libmspack's kwajd.c describes it).
pub fn kwaj_expand(b: &[u8]) -> Option<Vec<u8>> {
    if b.len() < 14 || &b[..8] != b"KWAJ\x88\xf0\x27\xd1" {
        return None;
    }
    let le16 = |at: usize| b.get(at..at + 2).map(|x| u16::from_le_bytes([x[0], x[1]]) as usize);
    let (method, offset, flags) = (le16(8)?, le16(10)?, le16(12)?);
    let size = if flags & 1 != 0 { Some(u32::from_le_bytes(b.get(14..18)?.try_into().ok()?) as usize) } else { None };
    let data = b.get(offset..)?;
    let out = match method {
        0 => data.to_vec(),
        1 => data.iter().map(|c| c ^ 0xff).collect(),
        3 => kwaj_lzh(data, size.unwrap_or(16 << 20))?,
        _ => return None,
    };
    match size {
        Some(n) if out.len() >= n => Some(out[..n].to_vec()),
        Some(_) => None,
        None => Some(out),
    }
}

/// KWAJ's method 3, MSB-first bits.
fn kwaj_lzh(data: &[u8], max: usize) -> Option<Vec<u8>> {
    struct Bits<'a> { data: &'a [u8], pos: usize }
    impl Bits<'_> {
        fn bit(&mut self) -> Option<u32> {
            let byte = *self.data.get(self.pos / 8)?;
            let b = (byte >> (7 - self.pos % 8)) & 1;
            self.pos += 1;
            Some(b as u32)
        }
        fn bits(&mut self, n: u32) -> Option<u32> {
            let mut v = 0;
            for _ in 0..n {
                v = (v << 1) | self.bit()?;
            }
            Some(v)
        }
    }
    /// A canonical Huffman code from its lengths: (length, code) -> symbol.
    struct Huff { map: std::collections::HashMap<(u32, u32), u32> }
    impl Huff {
        fn new(lens: &[u32]) -> Huff {
            let mut map = std::collections::HashMap::new();
            let mut code = 0u32;
            for len in 1..=16 {
                for (sym, l) in lens.iter().enumerate() {
                    if *l == len {
                        map.insert((len, code), sym as u32);
                        code += 1;
                    }
                }
                code <<= 1;
            }
            Huff { map }
        }
        fn sym(&self, r: &mut Bits) -> Option<u32> {
            let mut code = 0;
            for len in 1..=16 {
                code = (code << 1) | r.bit()?;
                if let Some(s) = self.map.get(&(len, code)) {
                    return Some(*s);
                }
            }
            None
        }
    }
    fn lens(r: &mut Bits, kind: u32, n: usize) -> Option<Vec<u32>> {
        let mut l = vec![0u32; n];
        match kind {
            0 => l.fill(match n { 16 => 4, 32 => 5, 64 => 6, 256 => 8, _ => 0 }),
            1 => {
                let mut c = r.bits(4)?;
                l[0] = c;
                for x in l.iter_mut().skip(1) {
                    if r.bit()? == 0 {
                    } else if r.bit()? == 0 {
                        c += 1;
                    } else {
                        c = r.bits(4)?;
                    }
                    *x = c;
                }
            }
            2 => {
                let mut c = r.bits(4)?;
                l[0] = c;
                for x in l.iter_mut().skip(1) {
                    let sel = r.bits(2)?;
                    c = if sel == 3 { r.bits(4)? } else { (c + sel).checked_sub(1)? };
                    *x = c;
                }
            }
            3 => {
                for x in l.iter_mut() {
                    *x = r.bits(4)?;
                }
            }
            _ => return None,
        }
        Some(l)
    }
    let mut r = Bits { data, pos: 0 };
    let mut types = [0u32; 6];
    for t in types.iter_mut() {
        *t = r.bits(4)?;
    }
    let matchlen1 = Huff::new(&lens(&mut r, types[0], 16)?);
    let matchlen2 = Huff::new(&lens(&mut r, types[1], 16)?);
    let litlen = Huff::new(&lens(&mut r, types[2], 32)?);
    let offsets = Huff::new(&lens(&mut r, types[3], 64)?);
    let literal = Huff::new(&lens(&mut r, types[4], 256)?);
    let mut window = [b' '; 4096];
    let (mut pos, mut lit_run) = (0usize, false);
    let mut out = Vec::new();
    // the stream just ends: whatever can't be read whole is the end
    'outer: while out.len() < max {
        let Some(len) = (if lit_run { matchlen2.sym(&mut r) } else { matchlen1.sym(&mut r) }) else { break };
        if len > 0 {
            lit_run = false;
            let (Some(hi), Some(lo)) = (offsets.sym(&mut r), r.bits(6)) else { break };
            let offset = ((hi << 6) | lo) as usize;
            for _ in 0..len + 2 {
                let c = window[(pos + 4096 - offset) & 4095];
                window[pos] = c;
                out.push(c);
                pos = (pos + 1) & 4095;
            }
        } else {
            let Some(n) = litlen.sym(&mut r) else { break };
            let n = n + 1;
            lit_run = n != 32;
            for _ in 0..n {
                let Some(c) = literal.sym(&mut r) else { break 'outer };
                window[pos] = c as u8;
                out.push(c as u8);
                pos = (pos + 1) & 4095;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disc::fat::testimg;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pogue-test-setup-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn ini_files() {
        let t = "[boot]\r\nshell=progman.exe\r\nSCRNSAVE.EXE=ssmyst.scr\r\n\r\n[386Enh]\r\ndevice=*vpicd\r\n";
        let a = ini_set(t, "BOOT", "scrnsave.exe", None);
        assert_eq!(a, "[boot]\r\nshell=progman.exe\r\n\r\n[386Enh]\r\ndevice=*vpicd\r\n");
        let b = ini_set(&a, "boot", "display.drv", Some("s3vsnd.drv"));
        assert_eq!(ini_get(&b, "Boot", "DISPLAY.DRV").as_deref(), Some("s3vsnd.drv"));
        assert!(b.starts_with("[boot]\r\nshell=progman.exe\r\ndisplay.drv=s3vsnd.drv\r\n\r\n[386Enh]"));
        let c = ini_set(&b, "vcache", "MaxFileCache", Some("393216"));
        assert!(c.ends_with("device=*vpicd\r\n\r\n[vcache]\r\nMaxFileCache=393216\r\n"));
        let d = add_line(&c, "386Enh", "device=vsbd.386");
        assert!(d.contains("device=*vpicd\r\ndevice=vsbd.386\r\n"));
        assert_eq!(ini_set("[a]\nk=1\n", "a", "k", Some("2")), "[a]\nk=2\n");
    }

    #[test]
    fn msdos_sys_keeps_its_size() {
        let mut old = String::from("[Paths]\r\nWinDir=C:\\WINDOWS\r\n\r\n[Options]\r\nBootMulti=1\r\nLogo=1\r\n;\r\n\
            ;The following lines are required for compatibility with other programs.\r\n;Do not remove them (MSDOS.SYS needs to be >1024 bytes).\r\n");
        while old.len() < 1100 {
            old += ";xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxa\r\n";
        }
        let new = msdos_sys(old.as_bytes(), &[("AutoScan", "0"), ("BootDelay", "0"), ("Logo", "0")]);
        let s = String::from_utf8(new.clone()).unwrap();
        assert!(new.len() >= old.len() && new.len() >= 1024, "{}", new.len());
        assert_eq!(ini_get(&s, "Options", "logo").as_deref(), Some("0"));
        assert_eq!(ini_get(&s, "Options", "AutoScan").as_deref(), Some("0"));
        assert_eq!(ini_get(&s, "Paths", "WinDir").as_deref(), Some("C:\\WINDOWS"));
        assert_eq!(s.matches("required for compatibility").count(), 1);
        assert_eq!(s.matches("Do not remove them").count(), 1);
        assert!(s.find("Logo=0").unwrap() < s.find("required for compatibility").unwrap());
        // again: the same
        assert_eq!(msdos_sys(&new, &[("AutoScan", "0"), ("BootDelay", "0"), ("Logo", "0")]).len(), new.len());
    }

    #[test]
    fn kwaj() {
        let stored = b"KWAJ\x88\xf0\x27\xd1\0\0\x0e\0\0\0hello";
        assert_eq!(kwaj_expand(stored).unwrap(), b"hello");
        // a Windows 3.1 setup disk's, when POGUE_TEST_KWAJ names one and its expanded copy (FILE.38_:FILE.386)
        if let Some((packed, plain)) = std::env::var("POGUE_TEST_KWAJ").ok().as_deref().and_then(|v| v.split_once(':')).map(|(a, b)| (a.to_string(), b.to_string())) {
            assert_eq!(kwaj_expand(&std::fs::read(packed).unwrap()).unwrap(), std::fs::read(plain).unwrap());
        }
    }

    #[test]
    fn szdd() {
        // "ABCABCABCABC!" with a back reference: literals A B C, then 9 bytes from 4096-16, then "!"
        let mut f = b"SZDD\x88\xf0\x27\x33A\0".to_vec();
        f.extend(13u32.to_le_bytes());
        f.push(0b0001_0111);
        f.extend(b"ABC");
        // offset 4080 (0xff0): low byte 0xf0, high nibble 0xf in the second byte's top, length 9 - 3 = 6
        f.extend([0xf0, 0xf6]);
        f.push(b'!');
        assert_eq!(szdd_expand(&f).unwrap(), b"ABCABCABCABC!");
        assert!(szdd_expand(b"MZ").is_none());
    }

    #[test]
    fn finds_setup_media() {
        // Windows 3.1's disks as folders
        let d = temp("disks");
        for (disk, files) in [("disk1", vec!["SETUP.EXE", "SETUP.INF", "WIN.SR_", "GDI.EX_"]), ("disk2", vec!["SHELL.DL_", "X.DR_"]),
                              ("disk10", vec!["Y.FO_"]), ("other", vec!["readme.txt"])] {
            std::fs::create_dir_all(d.join(disk)).unwrap();
            for f in files {
                std::fs::write(d.join(disk).join(f), b"x").unwrap();
            }
        }
        let want = Media { version: OsVersion::Win31, kind: MediaKind::Disks(vec![d.join("disk1"), d.join("disk2"), d.join("disk10")]) };
        assert_eq!(detect_media(&d), Some(want.clone()));
        assert_eq!(detect_media(&d.join("disk1")), Some(want));
        assert_eq!(detect_media(&d.join("disk2")), None);
        // floppy images, copied into one folder
        let f = temp("floppies");
        std::fs::write(f.join("win31-1.img"), testimg::build(&[("SETUP.EXE", b"mz"), ("SETUP.INF", b"[data]"), ("KRNL386.EX_", b"k")], false, false)).unwrap();
        std::fs::write(f.join("win31-2.img"), testimg::build(&[("USER.EX_", b"u")], false, false)).unwrap();
        let m = detect_media(&f.join("win31-1.img")).unwrap();
        assert_eq!(m.version, OsVersion::Win30);
        assert_eq!(m.kind, MediaKind::Disks(vec![f.join("win31-1.img"), f.join("win31-2.img")]));
        let c = temp("c");
        let MediaKind::Disks(disks) = m.kind else { panic!() };
        assert_eq!(copy_disks(&disks, &c.join("WININST")).unwrap(), 4);
        assert_eq!(std::fs::read(c.join("WININST/USER.EX_")).unwrap(), b"u");
        // a 9x CD folder
        let cd = temp("cd");
        std::fs::create_dir_all(cd.join("win98")).unwrap();
        let mut setup = vec![0u8; 64];
        setup.extend([0xbd, 0x04, 0xef, 0xfe, 0, 0, 1, 0]);
        setup.extend(((4u32 << 16) | 10).to_le_bytes());
        setup.extend(2222u32.to_le_bytes());
        std::fs::write(cd.join("win98/setup.exe"), &setup).unwrap();
        let m = detect_media(&cd).unwrap();
        assert_eq!(m.version, OsVersion::Win98Se);
        assert_eq!(m.kind, MediaKind::Cd { source: cd.clone(), dir: "WIN98".into() });
        let (os, inst) = plan_install(&m, "w98");
        assert!(os.disk.ends_with("w98/C.img"));
        assert_eq!(inst.make, "hd_8gig 32");
        for p in [d, f, c, cd] {
            let _ = std::fs::remove_dir_all(p);
        }
    }

    #[test]
    fn tunes_an_image() {
        let mut msdos = String::from("[Paths]\r\nWinDir=C:\\WINDOWS\r\n[Options]\r\nLogo=1\r\n");
        while msdos.len() < 1030 {
            msdos += ";xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\r\n";
        }
        let mut k = vec![0u8; 64];
        k.extend([0xbd, 0x04, 0xef, 0xfe, 0, 0, 1, 0]);
        k.extend(((4u32 << 16) | 10).to_le_bytes());
        k.extend(1998u32.to_le_bytes());
        let img = testimg::build(&[("IO.SYS", b"io"), ("MSDOS.SYS", msdos.as_bytes()), ("WINDOWS/WIN.COM", b"w"),
                                   ("WINDOWS/SYSTEM/KERNEL32.DLL", &k), ("WINDOWS/SYSTEM.INI", b"[boot]\r\nSCRNSAVE.EXE=x.scr\r\n"),
                                   ("WINDOWS/WIN.INI", b"[windows]\r\nload=\r\n")], true, true);
        let d = temp("tune");
        let p = d.join("98.img");
        std::fs::write(&p, img).unwrap();
        let mut os = OsSettings { version: Some(OsVersion::Win98), disk: p.clone(), ..Default::default() };
        assert!(installed(&os));
        tune(OsVersion::Win98, &mut os).unwrap();
        assert_eq!(os.memory, Some(256));
        assert!(os.tuned);
        let mut f = Fat::open(&p).unwrap();
        let mut read = |path: &[&str]| { let e = f.find(path).unwrap(); latin1(&f.read(&e, 1 << 20).unwrap()) };
        let sys = read(&["WINDOWS", "SYSTEM.INI"]);
        assert_eq!(ini_get(&sys, "vcache", "MaxFileCache").as_deref(), Some("393216"));
        assert!(ini_get(&sys, "boot", "SCRNSAVE.EXE").is_none());
        let win = read(&["WINDOWS", "WIN.INI"]);
        assert!(ini_get(&win, "windows", "run").is_none());
        assert!(read(&["AUTOEXEC.BAT"]).contains("C:\\WINDOWS\\REGEDIT.EXE C:\\WINDOWS\\POGUE.REG\r\n"));
        assert!(read(&["WINDOWS", "POGUE.REG"]).starts_with("REGEDIT4"));
        let m = read(&["MSDOS.SYS"]);
        assert_eq!(ini_get(&m, "Options", "AutoScan").as_deref(), Some("0"));
        assert!(m.len() >= 1024);
        let _ = std::fs::remove_dir_all(d);
    }
}
