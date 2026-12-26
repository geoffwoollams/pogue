//! Setting a whole Windows up for Pogue (guestos.rs): installing it from its own media, tuning it, and its drivers.
//!
//! - Installing. Windows 3.x from its setup disks (folders, or floppy images): their files are copied into one folder,
//!   C:\WININST of a new C: folder, and its SETUP runs from there in DOSBox-X's DOS, with no disk to swap. Windows 95,
//!   98 and ME from their CD (a folder, an .iso or a .cue): DOSBox-X's own way, an empty formatted hard disk image
//!   (FAT16 for 95, which its first release needs; FAT32 for 98 and ME), the CD's setup folder copied onto it and its
//!   SETUP run from there, an answer file (MSBATCH.INF, with the product key the player types) skipping most of its
//!   questions; once its first restart has put WIN.COM on C:, C: boots. wine-pogue's winevdm does it
//!   (WINEDOSBOX_BOOT_SETUP ...); the entry boots as usual once the run that installed it ends with Windows there.
//!   Windows 1.x and 2.x from their setup disks as 3.x, copied into C:\WININST, which winevdm makes drive A: for their
//!   SETUP (it reads its disks from there only): every disk is in the drive when SETUP asks for it.
//!   Windows NT from its CD (I386\WINNT.EXE, run in DOSBox-X's DOS) onto a new FAT16 disk image: 3.51 and 4.0's
//!   WINNT /B copies the CD's files onto it and makes it start NT's setup, an answer file (UNATTEND.TXT) answering all
//!   its questions; NT 3.1's WINNT (it has no /B, nor answer files) writes a setup boot floppy (a blank image winevdm
//!   makes), and its setup asks its questions (the Add dialog says what to answer). NT counts as installed once its
//!   setup has removed its copy of the CD ($WIN_NT$.~LS), at the end of its last part.
//! - Tuning (`tune`): changes made while Windows is off, each listed to the player first. No ScanDisk at start
//!   after a force quit, no logo or wait (MSDOS.SYS); Windows 98 and ME's file cache limited, so that they can have
//!   256 MB (up to 512 MB); no screen saver; no power management standby. Windows NT: no wait in its boot menu
//!   (BOOT.INI).
//! - Drivers (`drivers`), for Windows 3.x (9x and ME have their own for DOSBox-X's S3 card and Sound Blaster 16):
//!   S3's display driver and Creative's Sound Blaster 16 driver (downloaded by wine-pogue's win16rt, with their
//!   SHA-256s pinned), 800x600 with 256 colours; Windows 3.1's own Sound Blaster driver from its setup files when
//!   Creative's isn't downloaded.
use crate::disc::fat::Fat;
use crate::guestos::{Disk, Folder, OsSettings, OsVersion};
use crate::nthive::{self, Hive};
use crate::paths;
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::path::{Path, PathBuf};

/// How a Windows being installed is set up: kept with its entry until the run that installs it ends with it there.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct OsInstall {
    /// Windows 9x or NT's CD: its folder, .iso or .cue. Empty for Windows 3.x (its files are copied onto C:).
    pub media: PathBuf,
    /// The setup folder: on the CD (WIN95, WIN98, WIN9X; NT's I386), 9x's copied to C: with it; Windows 3.x's on C:
    /// (WININST).
    pub setup_dir: String,
    /// SETUP's arguments.
    pub args: String,
    /// A folder of files copied beside SETUP (MSBATCH.INF; NT's UNATTEND.TXT, drive E: for its WINNT, and NT 3.1's
    /// floppy images), deleted once Windows is installed (its product key).
    pub files: PathBuf,
    /// The disk image to make, as IMGMAKE's type and FAT ("hd_8gig 32").
    pub make: String,
}

impl OsInstall {
    /// winevdm's variables for it.
    pub fn env(&self, version: OsVersion) -> Vec<(&'static str, String)> {
        let mut v = Vec::new();
        if version.image_only() {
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
    /// Windows 9x or NT's CD (a folder, an .iso or a .cue) and its setup folder on it (NT's I386); whether its Windows
    /// can use FAT32 (all but 95's first releases: OSR2 on; NT 3.x and 4.0 can't).
    Cd { source: PathBuf, dir: String, fat32: bool },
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
/// Windows' compressed files beside them (3.1), or 3.0's WIN.CNF (its files aren't compressed; 2.x's have no WIN.CNF).
fn is_win3_disk1(d: &mut dyn Disk) -> bool {
    d.exists(&["SETUP.EXE"]) && d.exists(&["SETUP.INF"])
        && (["WIN.SR_", "USER.EX_", "GDI.EX_", "KRNL386.EX_", "SYSTEM.SR_"].iter().any(|f| d.exists(&[f]))
            || (d.exists(&["WIN.CNF"]) && early_setup(d).is_none()))
}

/// Which early Windows a first disk's SETUP.EXE sets up: 2.x's names WIN200.BIN, 1.x's WIN100.BIN.
fn early_setup(d: &mut dyn Disk) -> Option<OsVersion> {
    let setup = d.read(&["SETUP.EXE"], 4 << 20)?;
    let has = |s: &[u8]| setup.windows(s.len()).any(|w| w == s);
    if has(b"WIN200") {
        Some(OsVersion::Win2)
    } else if has(b"WIN100") {
        Some(OsVersion::Win1)
    } else {
        None
    }
}

/// Windows 1.x or 2.x's first setup disk: its SETUP.EXE with KERNEL.EXE beside it, not compressed (3.x's are); which
/// one from the files SETUP builds Windows into (WIN100.BIN, WIN200.BIN).
fn early_disk1(d: &mut dyn Disk) -> Option<OsVersion> {
    if !d.exists(&["SETUP.EXE"]) || !d.exists(&["KERNEL.EXE"]) || is_win3_disk1(d) {
        return None;
    }
    early_setup(d)
}

/// Whether a disk holds Windows 1.x or 2.x's files: drivers, fonts, programs, its label file (SETUP.LBL ...).
fn has_early_files(d: &mut dyn Disk) -> bool {
    d.list(&[]).iter().any(|(n, dir)| !dir && n.rsplit_once('.').is_some_and(|(_, e)| {
        ["DRV", "FON", "EXE", "GRB", "LGO", "3EX", "386", "LBL", "WRI", "PIF"].iter().any(|x| e.eq_ignore_ascii_case(x))
    }))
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

/// Windows 1.x to 3.x's setup disks around its first one: the other folders or floppy images beside it holding setup
/// files (3.1's compressed ones; 1.x and 2.x's own, when `early`); 3.0's aren't compressed, so its others are those
/// named as the first is (DISK2 beside DISK1).
fn disks_around(first: &Path, early: bool) -> Vec<PathBuf> {
    let Some(dir) = first.parent() else { return vec![first.to_path_buf()] };
    let folder = first.is_dir();
    // compared without the extension: Disk01.img's name is "disk"
    let named = |p: &Path| natural_key(&PathBuf::from(if p.is_dir() { p.file_name() } else { p.file_stem() }.unwrap_or_default())).0;
    let stem = named(first);
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().take(100).map(|e| e.path())
        .filter(|p| p != first && p.is_dir() == folder)
        .filter(|p| open_disk(p).is_some_and(|mut d| if early { has_early_files(d.as_mut()) } else { has_setup_files(d.as_mut()) }
                                                     || (!stem.is_empty() && named(p) == stem)))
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

/// Whether the Windows on a 9x CD can use FAT32: 95 from OSR2 on (SETUP.EXE's build 1111 and later; the first
/// release is 950), and 98 and ME.
fn cd_fat32(version: OsVersion, setup: Option<&[u8]>) -> bool {
    version != OsVersion::Win95 || matches!(setup.and_then(crate::guestos::file_version), Some((4, 0, b)) if b >= 1111)
}

/// Windows NT's setup folder on its CD, with its WINNT.EXE (the DOS setup winevdm runs).
const NT_DIR: &str = "I386";

/// Which Windows NT a CD's setup is for: 3.51 and later name their version in TXTSETUP.SIF's [SetupData]
/// (MajorVersion, MinorVersion); NT 3.1's setup has TXTSETUP.INF instead.
fn nt_version(sif: Option<&[u8]>, has_inf: bool) -> Option<OsVersion> {
    if let Some(sif) = sif {
        let text = latin1(sif);
        let get = |k: &str| ini_get(&text, "SetupData", k).and_then(|v| v.trim_matches('"').trim().parse::<u32>().ok());
        return OsVersion::nt_from_version(get("MajorVersion")?, get("MinorVersion")?);
    }
    has_inf.then_some(OsVersion::WinNt31)
}

/// Windows' setup media in a folder or file: 1.x, 2.x or 3.x's setup disks (a folder of
/// them, the first one, or a floppy image), or 95, 98, ME or NT's CD (its folder, .iso or .cue).
pub fn detect_media(p: &Path) -> Option<Media> {
    if p.is_dir() {
        // a 9x CD's folder
        let mut cd = Folder(p.to_path_buf());
        for dir in CD_DIRS {
            if cd.exists(&[dir, "SETUP.EXE"]) {
                let setup = cd.read(&[dir, "SETUP.EXE"], 4 << 20);
                let version = cd_version(dir, setup.as_deref());
                let fat32 = cd_fat32(version, setup.as_deref());
                return Some(Media { version, kind: MediaKind::Cd { source: p.to_path_buf(), dir: dir.into(), fat32 } });
            }
        }
        // an NT CD's folder
        if cd.exists(&[NT_DIR, "WINNT.EXE"]) {
            let sif = cd.read(&[NT_DIR, "TXTSETUP.SIF"], 4 << 20);
            if let Some(version) = nt_version(sif.as_deref(), cd.exists(&[NT_DIR, "TXTSETUP.INF"])) {
                return Some(Media { version, kind: MediaKind::Cd { source: p.to_path_buf(), dir: NT_DIR.into(), fat32: false } });
            }
        }
        // Windows 1.x or 2.x's first disk, or a folder of their disks
        if let Some(version) = early_disk1(&mut Folder(p.to_path_buf())) {
            return Some(Media { version, kind: MediaKind::Disks(disks_around(p, true)) });
        }
        let mut inside: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().take(100).map(|e| e.path()).collect();
        inside.sort_by_key(|x| natural_key(x));
        for x in &inside {
            if let Some(version) = open_disk(x).and_then(|mut d| early_disk1(d.as_mut())) {
                return Some(Media { version, kind: MediaKind::Disks(disks_around(x, true)) });
            }
        }
        // Windows 3.x's first disk, or a folder of its disks (folders or floppy images)
        let first = if is_win3_disk1(&mut Folder(p.to_path_buf())) { Some(p.to_path_buf()) } else {
            let mut inside: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().take(100).map(|e| e.path()).collect();
            inside.sort_by_key(|x| natural_key(x));
            inside.into_iter().find(|x| open_disk(x).is_some_and(|mut d| is_win3_disk1(d.as_mut())))
        };
        let first = first?;
        let disks = disks_around(&first, false);
        let mut opened: Vec<Box<dyn Disk>> = disks.iter().filter_map(|d| open_disk(d)).collect();
        return Some(Media { version: win3_version(&mut opened), kind: MediaKind::Disks(disks) });
    }
    if let Some(mut f) = floppy(p) {
        if let Some(version) = early_disk1(&mut f) {
            return Some(Media { version, kind: MediaKind::Disks(disks_around(p, true)) });
        }
        if !is_win3_disk1(&mut f) {
            return None;
        }
        let disks = disks_around(p, false);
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
            let version = cd_version(dir, setup.as_deref());
            let fat32 = cd_fat32(version, setup.as_deref());
            return Some(Media { version, kind: MediaKind::Cd { source: p.to_path_buf(), dir: dir.into(), fat32 } });
        }
        let find = |name: &str| {
            let want = Path::new(NT_DIR).join(name).to_string_lossy().to_string();
            listing.entries.iter().find(|e| !e.dir && e.path.to_string_lossy().eq_ignore_ascii_case(&want)).cloned()
        };
        if find("WINNT.EXE").is_some() {
            let sif = find("TXTSETUP.SIF").and_then(|e| crate::disc::read_file(&mut r, &e, 4 << 20).ok());
            if let Some(version) = nt_version(sif.as_deref(), find("TXTSETUP.INF").is_some()) {
                return Some(Media { version, kind: MediaKind::Cd { source: p.to_path_buf(), dir: NT_DIR.into(), fat32: false } });
            }
        }
    }
    None
}

/// Where Pogue keeps the Windows it installs: a folder each.
pub fn systems_dir() -> PathBuf {
    paths::gui_data().join("systems")
}

/// The C: a new Windows gets: Windows 3.x's folder, or the disk image of 9x and NT.
pub fn new_disk(version: OsVersion, id: &str) -> PathBuf {
    let dir = systems_dir().join(id);
    if version.image_only() { dir.join("C.img") } else { dir.join("C") }
}

/// The Windows 9x name of this computer's time zone (MSBATCH.INF's TimeZone), for the common ones; None: setup asks.
fn time_zone() -> Option<&'static str> {
    let tz = std::env::var("TZ").ok().map(|t| t.trim_start_matches(':').to_string()).filter(|t| t.contains('/'))
        .or_else(|| std::fs::read_to_string("/etc/timezone").ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()))
        .or_else(|| std::fs::read_link("/etc/localtime").ok().and_then(|l| {
            let l = l.to_string_lossy().to_string();
            l.find("zoneinfo/").map(|i| l[i + 9..].to_string())
        }))?;
    time_zone_name(&tz)
}

/// Windows 9x's time zone (its registry key's name) for an IANA zone.
fn time_zone_name(tz: &str) -> Option<&'static str> {
    const ZONES: &[(&str, &[&str])] = &[
        ("New Zealand", &["Pacific/Auckland", "NZ", "Antarctica/McMurdo"]),
        ("AUS Eastern", &["Australia/Sydney", "Australia/Melbourne", "Australia/Canberra", "Australia/ACT", "Australia/NSW", "Australia/Victoria"]),
        ("E. Australia", &["Australia/Brisbane", "Australia/Lindeman", "Australia/Queensland"]),
        ("Tasmania", &["Australia/Hobart", "Australia/Tasmania"]),
        ("Cen. Australia", &["Australia/Adelaide", "Australia/South", "Australia/Broken_Hill"]),
        ("AUS Central", &["Australia/Darwin", "Australia/North"]),
        ("W. Australia", &["Australia/Perth", "Australia/West"]),
        ("Tokyo", &["Asia/Tokyo", "Japan"]),
        ("Korea", &["Asia/Seoul", "ROK"]),
        ("China", &["Asia/Shanghai", "Asia/Hong_Kong", "Asia/Taipei", "Asia/Chongqing", "PRC", "Hongkong", "ROC"]),
        ("Singapore", &["Asia/Singapore", "Asia/Kuala_Lumpur", "Asia/Manila", "Singapore"]),
        ("SE Asia", &["Asia/Bangkok", "Asia/Jakarta", "Asia/Ho_Chi_Minh"]),
        ("India", &["Asia/Kolkata", "Asia/Calcutta"]),
        ("Arabian", &["Asia/Dubai", "Asia/Muscat"]),
        ("Russian", &["Europe/Moscow", "W-SU"]),
        ("Israel", &["Asia/Jerusalem", "Asia/Tel_Aviv", "Israel"]),
        ("Egypt", &["Africa/Cairo", "Egypt"]),
        ("South Africa", &["Africa/Johannesburg"]),
        ("E. Europe", &["Europe/Kyiv", "Europe/Kiev", "Europe/Bucharest", "Europe/Sofia", "Europe/Helsinki", "Europe/Riga", "Europe/Tallinn", "Europe/Vilnius", "Europe/Athens", "Europe/Istanbul", "Turkey"]),
        ("Central Europe", &["Europe/Warsaw", "Europe/Prague", "Europe/Budapest", "Europe/Belgrade", "Europe/Bratislava", "Europe/Ljubljana", "Europe/Zagreb", "Poland"]),
        ("Romance", &["Europe/Paris", "Europe/Brussels", "Europe/Madrid", "Europe/Copenhagen"]),
        ("W. Europe", &["Europe/Berlin", "Europe/Amsterdam", "Europe/Rome", "Europe/Stockholm", "Europe/Vienna", "Europe/Zurich", "Europe/Oslo", "Europe/Luxembourg", "Europe/Monaco"]),
        ("GMT", &["Europe/London", "Europe/Dublin", "Europe/Lisbon", "GB", "Eire", "Portugal", "UTC", "Etc/UTC", "Etc/GMT", "GMT", "UCT", "Zulu"]),
        ("E. South America", &["America/Sao_Paulo", "Brazil/East"]),
        ("SA Eastern", &["America/Argentina/Buenos_Aires", "America/Buenos_Aires"]),
        ("Atlantic", &["America/Halifax", "Canada/Atlantic"]),
        ("Newfoundland", &["America/St_Johns", "Canada/Newfoundland"]),
        ("Eastern", &["America/New_York", "America/Toronto", "America/Detroit", "America/Montreal", "US/Eastern", "Canada/Eastern", "EST5EDT"]),
        ("Central", &["America/Chicago", "America/Winnipeg", "US/Central", "Canada/Central", "CST6CDT"]),
        ("Mexico", &["America/Mexico_City", "Mexico/General"]),
        ("Mountain", &["America/Denver", "America/Edmonton", "America/Boise", "US/Mountain", "Canada/Mountain", "MST7MDT"]),
        ("US Mountain", &["America/Phoenix", "US/Arizona", "MST"]),
        ("Pacific", &["America/Los_Angeles", "America/Vancouver", "America/Tijuana", "US/Pacific", "Canada/Pacific", "PST8PDT"]),
        ("Alaskan", &["America/Anchorage", "US/Alaska"]),
        ("Hawaiian", &["Pacific/Honolulu", "US/Hawaii", "HST"]),
    ];
    ZONES.iter().find(|(_, z)| z.iter().any(|z| z.eq_ignore_ascii_case(tz))).map(|(w, _)| *w)
}

/// Windows NT 3.51 and 4.0's name for a Windows 9x time zone (their answer file's TimeZone: the names their setup
/// lists, as on their CDs; 4.0's Adelaide ends with a space).
fn nt_time_zone(zone: &str, version: OsVersion) -> Option<String> {
    const ZONES: &[(&str, &str)] = &[
        ("New Zealand", "(GMT+12:00) Wellington"),
        ("AUS Eastern", "(GMT+10:00) Brisbane, Melbourne, Sydney"),
        ("E. Australia", "(GMT+10:00) Brisbane, Melbourne, Sydney"),
        ("Tasmania", "(GMT+10:00) Hobart"),
        ("Cen. Australia", "(GMT+09:30) Adelaide"),
        ("AUS Central", "(GMT+09:30) Darwin"),
        ("W. Australia", "(GMT+08:00) Hong Kong, Perth, Singapore, Taipei"),
        ("Tokyo", "(GMT+09:00) Tokyo, Osaka, Sapporo, Seoul, Yakutsk"),
        ("Korea", "(GMT+09:00) Tokyo, Osaka, Sapporo, Seoul, Yakutsk"),
        ("China", "(GMT+08:00) Beijing, Chongqing, Urumqi"),
        ("Singapore", "(GMT+08:00) Hong Kong, Perth, Singapore, Taipei"),
        ("SE Asia", "(GMT+07:00) Bangkok, Jakarta, Hanoi"),
        ("India", "(GMT+05:30) Bombay, Calcutta, Madras, New Delhi, Colombo"),
        ("Arabian", "(GMT+04:00) Abu Dhabi, Muscat, Tbilisi, Kazan, Volgograd"),
        ("Russian", "(GMT+03:00) Moscow, St. Petersburg"),
        ("Israel", "(GMT+02:00) Israel"),
        ("Egypt", "(GMT+02:00) Cairo"),
        ("South Africa", "(GMT+02:00) Harare, Pretoria"),
        ("E. Europe", "(GMT+02:00) Eastern Europe"),
        ("Central Europe", "(GMT+01:00) Prague"),
        ("Romance", "(GMT+01:00) Paris, Madrid"),
        ("W. Europe", "(GMT+01:00) Berlin, Stockholm, Rome, Bern, Brussels, Vienna"),
        ("GMT", "(GMT) Greenwich Mean Time; Dublin, Edinburgh, London"),
        ("E. South America", "(GMT-03:00) Rio de Janeiro"),
        ("SA Eastern", "(GMT-03:00) Buenos Aires, Georgetown"),
        ("Atlantic", "(GMT-04:00) Atlantic Time (Canada)"),
        ("Newfoundland", "(GMT-03:30) Newfoundland"),
        ("Eastern", "(GMT-05:00) Eastern Time (US & Canada)"),
        ("Central", "(GMT-06:00) Central Time (US & Canada)"),
        ("Mexico", "(GMT-06:00) Mexico City, Tegucigalpa"),
        ("Mountain", "(GMT-07:00) Mountain Time (US & Canada)"),
        ("US Mountain", "(GMT-07:00) Arizona"),
        ("Pacific", "(GMT-08:00) Pacific Time (US & Canada); Tijuana"),
        ("Alaskan", "(GMT-09:00) Alaska"),
        ("Hawaiian", "(GMT-10:00) Hawaii"),
    ];
    let name = ZONES.iter().find(|(z, _)| *z == zone)?.1;
    // 4.0's own spelling, with its trailing spaces
    let spaced = version == OsVersion::WinNt4 && (name.ends_with("Adelaide") || name.ends_with("Volgograd"));
    Some(if spaced { format!("{name} ") } else { name.to_string() })
}

/// Windows NT 3.51 and 4.0's answer file (WINNT /U:UNATTEND.TXT): every question answered. Express setup, no network
/// (3.51's !SetupNetWork, whose name its setup reads with that capital W; 4.0 installs none without a [Network]
/// section), the player's name, the computer's name (POGUE), the time zone when it's a common one (else setup asks),
/// Windows in \WINNT on the FAT disk as it is, no waits at the ends of setup's parts, 4.0 at 800 by 600 with 256
/// colours and its Administrator without a password; 4.0's product key when one was typed (3.51's setup asks none).
/// NT 3.1 has no answer files: empty.
pub fn unattend_txt(version: OsVersion, name: &str, key: &str, zone: Option<&str>) -> String {
    let clean = |s: &str| s.chars().filter(|c| !matches!(c, '"' | '\r' | '\n')).collect::<String>().trim().to_string();
    let name = Some(clean(name)).filter(|n| !n.is_empty()).unwrap_or_else(|| "Player".into());
    let zone = zone.and_then(|z| nt_time_zone(z, version));
    match version {
        OsVersion::WinNt351 => {
            let mut s = String::from("[Unattended]\r\nMethod = express\r\nConfirmHardware = no\r\nNtUpgrade = no\r\nWin31Upgrade = no\r\n\
                TargetPath = WINNT\r\nOverwriteOemFilesOnUpgrade = no\r\n\r\n[GuiUnattended]\r\n!SetupNetWork = NO\r\n!SetupApplications = YES\r\n");
            if let Some(z) = zone {
                s += &format!("!TimeZone = \"{z}\"\r\n");
            }
            s += &format!("\r\n[UserData]\r\n!FullName = \"{name}\"\r\n!OrgName = \"Pogue\"\r\n!ComputerName = POGUE\r\n");
            s
        }
        OsVersion::WinNt4 => {
            let mut s = String::from("[Unattended]\r\nOemPreinstall = No\r\nConfirmHardware = No\r\nNtUpgrade = No\r\nWin31Upgrade = No\r\n\
                TargetPath = WINNT\r\nOverwriteOemFilesOnUpgrade = No\r\nNoWaitAfterTextMode = 1\r\nNoWaitAfterGUIMode = 1\r\nFileSystem = LeaveAlone\r\n");
            s += &format!("\r\n[UserData]\r\nFullName = \"{name}\"\r\nOrgName = \"Pogue\"\r\nComputerName = POGUE\r\n");
            let key = clean(key).to_uppercase();
            if !key.is_empty() {
                s += &format!("ProductId = \"{key}\"\r\n");
            }
            s += "\r\n[GuiUnattended]\r\nOemSkipWelcome = 1\r\nOEMBlankAdminPassword = 1\r\n";
            if let Some(z) = zone {
                s += &format!("TimeZone = \"{z}\"\r\n");
            }
            s += "\r\n[Display]\r\nConfigureAtLogon = 0\r\nBitsPerPel = 8\r\nXResolution = 800\r\nYResolution = 600\r\nVRefresh = 60\r\n\
                AutoConfirm = 1\r\n";
            s
        }
        _ => String::new(),
    }
}

/// The name of the answer file a Windows' setup is given (beside it, or for NT on drive E:): 9x's MSBATCH.INF, NT
/// 3.51 and 4.0's UNATTEND.TXT; Windows 3.1's goes with its disks' files (POGUE.SHH).
pub fn answer_name(version: OsVersion) -> Option<&'static str> {
    if version.is_9x() {
        Some("MSBATCH.INF")
    } else if matches!(version, OsVersion::WinNt351 | OsVersion::WinNt4) {
        Some("UNATTEND.TXT")
    } else {
        None
    }
}

/// An answer file for 9x setup: the questions it can skip (no startup disk, no network, the usual components, the
/// time zone when it's a common one, no printer), the player's name, and the product key when one was typed (else
/// setup asks, if that Windows asks for one).
pub fn msbatch(version: OsVersion, name: &str, key: &str) -> String {
    let clean = |s: &str| s.chars().filter(|c| !matches!(c, '"' | '\r' | '\n')).collect::<String>();
    let key = clean(key).trim().to_uppercase();
    let mut s = String::from("[Setup]\r\nExpress=1\r\nInstallType=1\r\nInstallDir=\"C:\\WINDOWS\"\r\nEBD=0\r\nChangeDir=0\r\n\
        OptionalComponents=1\r\nNetwork=0\r\nSystem=0\r\nCCP=0\r\nCleanBoot=0\r\nDisplay=0\r\nPenWinWarning=0\r\nProductType=1\r\n\
        Uninstall=0\r\nNoPrompt2Boot=1\r\nNoDirWarn=1\r\nVRC=0\r\nDevicePath=0\r\n");
    if let Some(zone) = time_zone() {
        s += &format!("TimeZone=\"{zone}\"\r\n");
    }
    // 98 and ME's 25-character product key; 95 is given none: a ProductID line makes its first releases' setup
    // ignore the whole answer file and ask every question, and from OSR2 on it needs no key
    if !key.is_empty() && version != OsVersion::Win95 {
        s += &format!("ProductKey=\"{key}\"\r\n");
    }
    s += &format!("\r\n[NameAndOrg]\r\nName=\"{}\"\r\nOrg=\"\"\r\nDisplay=0\r\n", clean(name).trim());
    // 95 given a [Network] section installs networking anyway (asking for a network card, the computer's name, and a
    // logon at each start): without one it installs none
    if version != OsVersion::Win95 {
        // its computer and workgroup names: without them setup asks (98 and ME)
        s += "\r\n[Network]\r\nDisplay=0\r\nComputerName=\"POGUE\"\r\nWorkgroup=\"WORKGROUP\"\r\nDescription=\"Pogue\"\r\n\
            Clients=\r\nProtocols=\r\nServices=\r\n";
    }
    s += "\r\n[Printers]\r\n";
    // Shut down chosen in the Shut Down dialog from the start, as tuning sets it later (pogue_reg): Pogue's Stop takes
    // the dialog's choice, which is Standby on a PC with power management until the player picks another, and a
    // Windows on standby doesn't quit (setup's AddReg: binary, as Explorer writes it)
    if let Some(choice) = shutdown_setting(version) {
        // ME's retail setup has its intro video (a Shockwave movie in an HTA) start with Windows' first desktop, at the
        // end of the run that installs it: in DOSBox-X it shows a white screen that never ends, its DirectDraw helper
        // hung (setup's Setup.RetailSKU adds it; this section is done after it)
        let me = version == OsVersion::WinMe;
        s += &format!("\r\n[Install]\r\nAddReg=Pogue.Reg\r\n{}\r\n[Pogue.Reg]\r\n\
            HKCU,\"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\",\"Shutdown Setting\",1,{choice:02X},00,00,00\r\n",
            if me { "DelReg=Pogue.DelReg\r\n" } else { "" });
        if me {
            s += &format!("\r\n[Pogue.DelReg]\r\nHKLM,\"Software\\Microsoft\\Windows\\CurrentVersion\\Run\",\"{ME_INTRO}\"\r\n");
        }
    }
    s
}

/// The Run value of ME's intro video (a retail ME's setup adds it).
const ME_INTRO: &str = "Windows Millennium Edition Intro Video";

/// The Shut Down dialog's choice for Shut down in "Shutdown Setting": 98 numbers its choices from Standby (0), ME
/// uses Shut down's flag (2); 95's dialog remembers none.
fn shutdown_setting(version: OsVersion) -> Option<u32> {
    match version {
        OsVersion::Win98 | OsVersion::Win98Se => Some(1),
        OsVersion::WinMe => Some(2),
        _ => None,
    }
}

/// The folder Windows 2.x's SETUP offers to install into, from its SETUP.INF ([data]'s third line, "C:\WIN386" for
/// Windows/386): empty for WINDOWS (1.x's, which has no SETUP.INF).
fn early_windir(disks: &[PathBuf]) -> String {
    let Some(inf) = disks.first().and_then(|d| open_disk(d)).and_then(|mut d| d.read(&["SETUP.INF"], 1 << 20)) else { return String::new() };
    let text = latin1(&inf);
    let mut data = text.lines().map(str::trim).skip_while(|l| !l.eq_ignore_ascii_case("[data]")).skip(1).take_while(|l| !l.starts_with('['));
    let Some(dir) = data.nth(2) else { return String::new() };
    let dir = dir.trim_matches(|c| matches!(c, '(' | ')' | '"' | ' '));
    let name = dir.rsplit('\\').next().unwrap_or("").to_uppercase();
    if name.is_empty() || name.len() > 8 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || name == "WINDOWS" {
        return String::new();
    }
    name
}

/// Windows 3.1's (and Windows for Workgroups') answer file, SETUP /H:POGUE.SHH: Setup runs without a question (no
/// network, printer or tutorial) and returns to DOS, which starts Windows. 3.0's setup takes none.
pub fn setup_shh(name: &str, language: &str, kblayout: &str) -> String {
    let name: String = name.chars().filter(|c| !matches!(c, '"' | '\r' | '\n')).collect();
    format!("[sysinfo]\r\nshowsysinfo=no\r\n\r\n[configuration]\r\nmachine=ibm_compatible\r\ndisplay=vga\r\nmouse=ps2mouse\r\n\
        network=nonet\r\nkeyboard=t4s0enha\r\nlanguage={language}\r\nkblayout={kblayout}\r\n\r\n[windir]\r\nc:\\windows\r\n\r\n\
        [userinfo]\r\n\"{}\"\r\n\"\"\r\n\r\n[endinstall]\r\nconfigfiles=modify\r\nendopt=exit\r\n", name.trim())
}

/// Windows 3.1's language and keyboard layout as its setup disks have them by default (SETUP.INF's [data] deflang and
/// defkeydll: a German 3.1's deu and gerdll), each kept only when listed in its [language] / [keyboard.tables]; English's
/// (enu, usadll) is enu and nodll, as Setup's own Express Setup chooses.
pub fn win31_locale(inf: &str) -> (String, String) {
    let section = |name: &str| -> Vec<(String, String)> {
        inf.lines().map(str::trim).skip_while(|l| !l.eq_ignore_ascii_case(&format!("[{name}]"))).skip(1).take_while(|l| !l.starts_with('['))
            .filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect()
    };
    let data = section("data");
    let get = |k: &str| data.iter().find(|(key, _)| key == k).map(|(_, v)| v.trim_matches('"').to_ascii_lowercase());
    let language = get("deflang").filter(|l| section("language").iter().any(|(k, _)| k == l)).unwrap_or_else(|| "enu".into());
    let kblayout = get("defkeydll").filter(|k| k != "usadll" && section("keyboard.tables").iter().any(|(t, _)| t == k)).unwrap_or_else(|| "nodll".into());
    (language, kblayout)
}

/// The answer file setup is given: 3.1's SETUP.SHH (in its disks' language), 9x's MSBATCH.INF; none before 3.1.
pub fn answer_file(media: &Media, name: &str, key: &str) -> String {
    match media.version {
        OsVersion::Win1 | OsVersion::Win2 | OsVersion::Win30 => String::new(),
        OsVersion::Win31 => {
            let inf = match &media.kind {
                MediaKind::Disks(d) => d.first().and_then(|d| open_disk(d)).and_then(|mut d| d.read(&["SETUP.INF"], 1 << 20)).map(|b| latin1(&b)),
                MediaKind::Cd { .. } => None,
            };
            let (language, kblayout) = win31_locale(&inf.unwrap_or_default());
            setup_shh(name, &language, &kblayout)
        }
        OsVersion::WinNt31 => String::new(),
        OsVersion::WinNt351 | OsVersion::WinNt4 => unattend_txt(media.version, name, key, time_zone()),
        _ => msbatch(media.version, name, key),
    }
}

/// A new Windows' entry settings: where it goes and how it installs. `files`: the folder its answer file goes in.
pub fn plan_install(media: &Media, id: &str) -> (OsSettings, OsInstall) {
    let disk = new_disk(media.version, id);
    let windir = match &media.kind {
        MediaKind::Disks(disks) if media.version.is_early() => early_windir(disks),
        _ => String::new(),
    };
    let install = match &media.kind {
        MediaKind::Disks(_) => OsInstall { setup_dir: "WININST".into(),
                                           args: if media.version == OsVersion::Win31 { "/H:POGUE.SHH".into() } else { String::new() },
                                           ..Default::default() },
        MediaKind::Cd { source, dir, .. } if media.version.is_nt() => {
            // WINNT in DOSBox-X's DOS (winevdm): the CD on D:, its answer file (and NT 3.1's floppy images) on E:. 3.51
            // and 4.0: /B, no setup floppies (C: starts setup); NT 3.1 writes one to A: (/F: without checking what it
            // copied, /T:C: its files go to C:), and needs a disk with no more than 16 heads (ATDISK can't translate)
            let (args, make) = match media.version {
                OsVersion::WinNt31 => (format!("/S:D:\\{dir} /T:C /F"), "hd_520 16"),
                _ => (format!("/B /S:D:\\{dir} /U:E:\\UNATTEND.TXT"), "hd_2gig 16"),
            };
            OsInstall { media: source.clone(), setup_dir: dir.clone(), args, files: systems_dir().join(id).join("setup"), make: make.into() }
        }
        MediaKind::Cd { source, dir, fat32 } => {
            // /iw: no licence agreement to accept
            let (args, make) = match media.version {
                // 95's first releases can't use FAT32; OSR2 can
                OsVersion::Win95 if *fat32 => ("MSBATCH.INF /is /iq /iw", "hd_8gig 32"),
                OsVersion::Win95 => ("MSBATCH.INF /is /iq /iw", "hd_2gig 16"),
                _ => ("MSBATCH.INF /is /iq /iw /ie /im /nm", "hd_8gig 32"),
            };
            OsInstall { media: source.clone(), setup_dir: dir.clone(), args: args.into(), files: systems_dir().join(id).join("setup"),
                        make: make.into() }
        }
    };
    let os = OsSettings { version: Some(media.version), disk, windir, ..Default::default() };
    (os, install)
}

/// Copies Windows 1.x to 3.x's setup disks' files into one folder (C:\WININST): every file of each, names in capitals,
/// and the files of their folders into folders of the same names (Windows 2.x's PIF folder, which its SETUP copies).
pub fn copy_disks(disks: &[PathBuf], dest: &Path) -> Result<usize, String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut n = 0;
    for d in disks {
        if d.is_dir() {
            for e in std::fs::read_dir(d).map_err(|e| format!("{}: {e}", d.display()))?.flatten() {
                let name = e.file_name().to_string_lossy().to_uppercase();
                let kind = e.file_type().ok();
                if kind.is_some_and(|t| t.is_file()) {
                    std::fs::copy(e.path(), dest.join(&name)).map_err(|err| format!("{}: {err}", e.path().display()))?;
                    n += 1;
                } else if kind.is_some_and(|t| t.is_dir()) {
                    let sub = dest.join(&name);
                    for f in std::fs::read_dir(e.path()).map_err(|err| format!("{}: {err}", e.path().display()))?.flatten() {
                        if f.file_type().map(|t| t.is_file()).unwrap_or(false) {
                            std::fs::create_dir_all(&sub).map_err(|err| format!("{}: {err}", sub.display()))?;
                            let file = f.file_name().to_string_lossy().to_uppercase();
                            std::fs::copy(f.path(), sub.join(&file)).map_err(|err| format!("{}: {err}", f.path().display()))?;
                            n += 1;
                        }
                    }
                }
            }
        } else {
            let mut f = floppy(d).ok_or_else(|| t!("{file} isn't a floppy disk image Pogue can read", file = d.display()))?;
            for e in f.root() {
                if e.dir {
                    if e.name == "." || e.name == ".." {
                        continue;
                    }
                    let sub = dest.join(&e.name);
                    for x in f.list(&e) {
                        if x.dir {
                            continue;
                        }
                        let data = f.read(&x, 4 << 20).ok_or_else(|| format!("{}: {}\\{}", d.display(), e.name, x.name))?;
                        std::fs::create_dir_all(&sub).map_err(|err| format!("{}: {err}", sub.display()))?;
                        std::fs::write(sub.join(&x.name), data).map_err(|err| format!("{}: {err}", sub.display()))?;
                        n += 1;
                    }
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

/// Whether a Windows being installed is there now: its WIN.COM (and 9x's kernel32) on C:, and for 9x its
/// SYSTEM.INI with setup's own folder gone (C:\WININST0.400 is there until setup's first part has finished: a setup
/// stopped while copying can leave the rest).
pub fn installed(os: &OsSettings) -> bool {
    let Some(mut d) = open_system(os, false) else { return false };
    let Some((version, windir)) = crate::guestos::which_windows(d.as_mut()) else { return false };
    // NT's kernel is there from its text mode setup on: its graphical setup, last, removes the CD's files it copied
    // ($WIN_NT$.~LS) and WINNT /B's boot files ($WIN_NT$.~BT) as it ends (NT 3.1's text mode setup already removes
    // them), and its last step marks setup done in the registry (SystemSetupInProgress, set by the text mode setup)
    if version.is_nt() {
        if d.exists(&["$WIN_NT$.~LS"]) || d.exists(&["$WIN_NT$.~BT"]) {
            return false;
        }
        let system = d.read(&[windir.as_str(), "SYSTEM32", "CONFIG", "SYSTEM"], HIVE_MAX).and_then(Hive::parse);
        return system.and_then(|h| h.value(&["Setup"], "SystemSetupInProgress")).is_some_and(|(_, v)| v.iter().all(|&b| b == 0));
    }
    if !version.is_9x() {
        return true;
    }
    // Windows' files are there minutes before its setup ends: 98 and ME make My Documents at its last start, named in
    // Windows' own language (MYDOCU~1, EIGENE~1, MESDOC~1 ...): a folder at C:'s top that setup's earlier parts
    // don't make
    let done = d.exists(&[windir.as_str(), "SYSTEM.INI"]) && !d.exists(&["WININST0.400"]);
    let early = |n: &str| {
        let n = n.to_ascii_uppercase();
        n.eq_ignore_ascii_case(&windir) || CD_DIRS.contains(&n.as_str())
            || ["PROGRA~1", "RECYCLED", "_RESTORE", "WININST0.400", "WINDOWS", "TEMP", "MSDOS", "DOS"].contains(&n.as_str())
    };
    done && (version == OsVersion::Win95 || d.list(&[]).iter().any(|(n, dir)| *dir && !early(n)))
}

/// The Windows on its C: and its folder, as which_windows finds them.
pub fn open_system_dir(os: &OsSettings) -> Option<(OsVersion, String)> {
    let mut d = open_system(os, false)?;
    crate::guestos::which_windows(d.as_mut())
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
    // an empty value takes the option out
    for (k, v) in options {
        body = ini_set(&body, "Options", k, Some(*v).filter(|v| !v.is_empty()));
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

/// The changes `tune` makes to this Windows, to list to the player: none for Windows 1.x and 2.x (no screen saver,
/// cache or power management to change).
pub fn tune_plan(version: OsVersion) -> Vec<String> {
    let mut v = Vec::new();
    if version.is_early() {
        return v;
    }
    if version.is_nt() {
        v.push(t!("Its boot menu doesn't wait 30 seconds at each start (BOOT.INI)").to_string());
        v.push(t!("It logs on as Administrator by itself at each start, without Ctrl+Alt+Del (when Administrator has no password)").to_string());
        if version == OsVersion::WinNt351 {
            v.push(t!("No Detected Display window at each start: the display driver setup chose is kept").to_string());
        }
        if version == OsVersion::WinNt4 {
            v.push(t!("No Welcome window at each start").to_string());
        }
        return v;
    }
    if version.is_9x() {
        v.push(t!("ScanDisk doesn't run at start after a force quit, and Windows starts without its logo or waiting for keys (MSDOS.SYS)").to_string());
        v.push(t!("No Welcome window at each start").to_string());
    }
    if matches!(version, OsVersion::Win98 | OsVersion::Win98Se | OsVersion::WinMe) {
        v.push(t!("Its file cache is limited (SYSTEM.INI's MaxFileCache), so that it can have more memory: 256 MB, up to 512 MB").to_string());
    }
    v.push(t!("No screen saver").to_string());
    if version == OsVersion::Win30 {
        v.push(t!("No network: Windows 3.0's setup finds one in DOSBox-X that isn't there, and warns about it at each start").to_string());
    }
    if matches!(version, OsVersion::Win98 | OsVersion::Win98Se | OsVersion::WinMe) {
        v.push(t!("Power management never puts the PC on standby (its Always On scheme, set as Windows next starts)").to_string());
        v.push(t!("Shut down is chosen in its Shut Down dialog, so that Windows shuts down when you quit it from Pogue").to_string());
    }
    v
}

/// An answer file with its product key's characters replaced by X, the same length.
fn scrub_key(data: &[u8]) -> Vec<u8> {
    let text = latin1(data);
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        // "ProductKey=" (9x), "ProductId = " (NT 4.0)
        let key = line.trim_start().to_ascii_lowercase().replace(' ', "");
        if key.starts_with("productkey=") || key.starts_with("productid=") {
            let eq = line.find('=').unwrap_or(0) + 1;
            out += &line[..eq];
            out.extend(line[eq..].chars().map(|c| if c.is_ascii_alphanumeric() { 'X' } else { c }));
        } else {
            out += line;
        }
    }
    bytes(&out)
}

/// The registry settings imported once (POGUE.REG) before Windows next starts, by REGEDIT in DOS (AUTOEXEC.BAT), or
/// by POGUE.BAT as ME starts (WIN.INI's run=; ME's DOS runs no programs from AUTOEXEC.BAT): the Always On power
/// scheme, no screen saver, no Welcome window at each start (95's Tips, 98's Run value; ME's intro video), and for 98 and ME Shut down
/// as the choice their Shut Down dialog remembers (a German 98's first one is Standby), which winevdm's shut down keys
/// take with Enter in any language. (WIN.INI's run= can't run REGEDIT itself: it takes each word for a program of its
/// own.)
fn pogue_reg(version: OsVersion) -> String {
    let mut reg = format!("REGEDIT4\r\n\r\n[HKEY_CURRENT_USER\\Control Panel\\PowerCfg]\r\n\"CurrentPowerPolicy\"=\"2\"\r\n\r\n\
        [HKEY_CURRENT_USER\\Control Panel\\Desktop]\r\n\"ScreenSaveActive\"=\"0\"\r\n\r\n\
        [HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Tips]\r\n\"Show\"=hex:00,00,00,00\r\n\r\n\
        [HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Run]\r\n\"Welcome\"=-\r\n\"{ME_INTRO}\"=-\r\n");
    if let Some(s) = shutdown_setting(version) {
        reg += &format!("\r\n[HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer]\r\n\"Shutdown Setting\"=dword:{s:08x}\r\n");
    }
    reg
}

/// ME's POGUE.BAT, run once from WIN.INI's run= (removed by `after_run` once POGUE.REG is gone): REGEDIT imports
/// POGUE.REG (START /W waits for it, a Windows program), which then goes; its window closes as it ends, the screen
/// clear.
fn pogue_bat(w: &str) -> String {
    format!("@echo off\r\nif not exist C:\\{w}\\POGUE.REG goto end\r\nC:\\{w}\\COMMAND\\START.EXE /w C:\\{w}\\REGEDIT.EXE /s C:\\{w}\\POGUE.REG\r\n\
        del C:\\{w}\\POGUE.REG\r\n:end\r\ncls\r\n")
}

/// WIN.INI's run= without POGUE.BAT (and what an earlier Pogue put there: REGEDIT /S POGUE.REG).
fn run_without_pogue(run: &str) -> String {
    let lower = run.to_ascii_lowercase();
    let mut rest = run.to_string();
    if lower.contains("pogue.reg") {
        let at = lower.find("regedit /s").unwrap_or(0);
        let end = lower.find("pogue.reg").map_or(run.len(), |i| i + "pogue.reg".len());
        rest = format!("{} {}", &run[..at], &run[end..]);
    }
    rest.split_whitespace().filter(|w| !w.to_ascii_lowercase().ends_with("pogue.bat")).collect::<Vec<_>>().join(" ")
}

/// After a run: ME's POGUE.BAT taken out of WIN.INI's run= once it has imported POGUE.REG (it is gone); a tuned NT's
/// AutoAdminLogon on again (Winlogon turns it off), and NT 4.0's Welcome window turned off for the profiles its logons
/// have made since. What was done (for the log).
pub fn after_run(os: &OsSettings) -> Option<String> {
    if os.version.is_some_and(|v| v.is_nt()) {
        if !os.tuned || !os.disk.is_file() {
            return None;
        }
        let mut d = open_system(os, true)?;
        let (_, windir) = crate::guestos::which_windows(d.as_mut())?;
        let w = windir.as_str();
        let mut said = Vec::new();
        // Winlogon turns AutoAdminLogon off once it has logged Administrator on with no password: on again for the
        // next start
        if nt_hive(&mut d, &[w, "SYSTEM32", "CONFIG", "SOFTWARE"], nt_autologon).unwrap_or(false) {
            said.push("logs on by itself again (AutoAdminLogon)".to_string());
        }
        if os.version == Some(OsVersion::WinNt4) {
            let done = nt4_no_welcome(&mut d, w).unwrap_or_default();
            if !done.is_empty() {
                said.push(format!("no Welcome window for {}", done.join(", ")));
            }
        }
        return (!said.is_empty()).then(|| said.join("; "));
    }
    if os.version != Some(OsVersion::WinMe) || !os.disk.is_file() {
        return None;
    }
    let mut d = open_system(os, true)?;
    let (_, windir) = crate::guestos::which_windows(d.as_mut())?;
    let w = windir.as_str();
    let win = d.read(&[w, "WIN.INI"], 1 << 20).map(|b| latin1(&b))?;
    let run = ini_get(&win, "windows", "run")?;
    if !run.to_ascii_lowercase().contains("pogue.bat") || d.exists(&[w, "POGUE.REG"]) {
        return None;
    }
    d.write(&[w, "WIN.INI"], &bytes(&ini_set(&win, "windows", "run", Some(&run_without_pogue(&run))))).ok()?;
    Some("POGUE.BAT is no longer run as Windows starts (POGUE.REG imported)".into())
}

/// Tunes it for Pogue, while it is off: what tune_plan lists. The memory it is given goes up to match (98 and ME:
/// 256 MB). What was done, to say.
pub fn tune(version: OsVersion, os: &mut OsSettings) -> Result<Vec<String>, String> {
    if version.is_early() {
        os.tuned = true;
        return Ok(Vec::new());
    }
    let mut d = open_system(os, true).ok_or_else(|| t!("{file} can't be opened", file = os.disk.display()))?;
    let (_, windir) = crate::guestos::which_windows(d.as_mut()).ok_or_else(|| t!("There's no Windows on {file}", file = os.disk.display()))?;
    let w = windir.as_str();
    let read = |d: &mut Box<dyn Disk>, path: &[&str]| d.read(path, 1 << 20).map(|b| latin1(&b));
    if version.is_nt() {
        // no 30 seconds in its boot menu (BOOT.INI's timeout)
        if let Some(old) = read(&mut d, &["BOOT.INI"]) {
            let new = ini_set(&old, "boot loader", "timeout", Some("0"));
            if new != old {
                d.write(&["BOOT.INI"], &bytes(&new))?;
            }
        }
        // the answer file its setup kept (4.0's product key in it)
        let inf = [w, "SYSTEM32", "$WINNT$.INF"];
        if let Some(old) = d.read(&inf, 1 << 20) {
            let new = scrub_key(&old);
            if new != old {
                d.write(&inf, &new)?;
            }
        }
        // its registry: Administrator logged on at each start
        nt_hive(&mut d, &[w, "SYSTEM32", "CONFIG", "SOFTWARE"], nt_autologon)?;
        // 3.51 asks to set the display up at each start until its Display applet's settings are tested and kept
        if version == OsVersion::WinNt351 {
            nt_hive(&mut d, &[w, "SYSTEM32", "CONFIG", "SYSTEM"], |h| {
                let mut changed = false;
                for set in h.subkeys(&[]).into_iter().filter(|k| k.to_ascii_lowercase().starts_with("controlset")) {
                    changed |= h.delete_key(&[&set, "Control", "GraphicsDrivers", "DetectDisplay"])?;
                }
                Ok(changed)
            })?;
        }
        if version == OsVersion::WinNt4 {
            nt4_no_welcome(&mut d, w)?;
        }
        os.tuned = true;
        return Ok(tune_plan(version));
    }
    if version.is_9x() {
        // the answer file setup was given, copied onto C: with the CD's files: its product key goes, overwritten in
        // place (the same length, so the same clusters); Windows keeps the key in its registry as it always does
        for dir in CD_DIRS {
            if let Some(old) = d.read(&[dir, "MSBATCH.INF"], 1 << 20).filter(|b| latin1(b).contains("NoPrompt2Boot=1")) {
                let new = scrub_key(&old);
                if new != old {
                    d.write(&[dir, "MSBATCH.INF"], &new)?;
                }
            }
        }
        if let Some(old) = d.read(&["MSDOS.SYS"], 64 << 10) {
            // AutoScan is OSR2's (kernel32 4.00.1111): the first 95 warns about it at each start
            let first95 = version == OsVersion::Win95
                && d.read(&[w, "SYSTEM", "KERNEL32.DLL"], 4 << 20).and_then(|k| crate::guestos::file_version(&k)).is_some_and(|(_, _, b)| b < 1111);
            let new = msdos_sys(&old, &[("AutoScan", if first95 { "" } else { "0" }), ("BootDelay", "0"), ("Logo", "0")]);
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
    // 3.0's setup takes DOSBox-X's DOS for a Microsoft Network one
    if version == OsVersion::Win30 && ini_get(&system, "boot", "network.drv").is_some_and(|n| n.eq_ignore_ascii_case("msnet.drv")) {
        system = ini_set(&system, "boot", "network.drv", Some(""));
        system = ini_set(&system, "386Enh", "network", None);
    }
    if system != before {
        d.write(&[w, "SYSTEM.INI"], &bytes(&system))?;
    }
    if let Some(win) = read(&mut d, &[w, "WIN.INI"]) {
        let mut new = ini_set(&win, "windows", "ScreenSaveActive", Some("0"));
        if version.is_9x() {
            d.write(&[w, "POGUE.REG"], pogue_reg(version).as_bytes())?;
            // what an earlier Pogue put there
            let me = version == OsVersion::WinMe;
            let mut run = ini_get(&new, "windows", "run").map(|r| run_without_pogue(&r)).unwrap_or_default();
            if me {
                d.write(&[w, "POGUE.BAT"], pogue_bat(w).as_bytes())?;
                run = format!("C:\\{w}\\POGUE.BAT {run}").trim_end().to_string();
            }
            if ini_get(&new, "windows", "run").is_some_and(|r| r != run) || (me && ini_get(&new, "windows", "run").is_none()) {
                new = ini_set(&new, "windows", "run", Some(&run));
            }
            // not shown as they run (@); an earlier Pogue's, which were, are replaced
            let old = d.read(&["AUTOEXEC.BAT"], 1 << 20).map(|b| latin1(&b)).unwrap_or_default();
            let lines = if me {
                String::new()
            } else {
                format!("@if exist C:\\{w}\\POGUE.REG C:\\{w}\\REGEDIT.EXE C:\\{w}\\POGUE.REG\r\n\
                    @if exist C:\\{w}\\POGUE.REG del C:\\{w}\\POGUE.REG\r\n")
            };
            let mut auto: String = old.trim_end_matches(['\r', '\n', '\x1a']).lines()
                .filter(|l| !l.to_ascii_lowercase().contains("pogue.reg")).map(|l| l.trim_end_matches('\r').to_string() + "\r\n").collect();
            auto += &lines;
            if auto != old {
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

/// The most a registry hive read from an NT's disk may take.
const HIVE_MAX: u64 = 16 << 20;

/// Changes a Windows NT's registry hive on its disk (and SYSTEM's mirror, SYSTEM.ALT, as Windows keeps them both):
/// whether anything changed. One whose last write didn't end (Windows recovers it from its log as it starts) is an
/// error: Windows has to start once first.
fn nt_hive(d: &mut Box<dyn Disk>, path: &[&str], change: impl FnOnce(&mut Hive) -> Result<bool, String>) -> Result<bool, String> {
    let Some(data) = d.read(path, HIVE_MAX) else { return Ok(false) };
    let mut hive = Hive::parse(data).ok_or_else(|| {
        t!("Windows' registry ({file}) wasn't written completely the last time Windows ran: start it, shut it down, then tune it again",
           file = path.join("\\")).to_string()
    })?;
    let changed = change(&mut hive).map_err(|e| {
        eprintln!("pogue: {} unchanged: {e}", path.join("\\"));
        t!("Pogue couldn't change Windows' registry ({file}): {error}", file = path.join("\\"), error = e).to_string()
    })?;
    if !changed {
        return Ok(false);
    }
    d.write(path, &hive.bytes(0))?;
    if let Some((name, dir)) = path.split_last() {
        let alt = format!("{name}.ALT");
        let alt_path: Vec<&str> = dir.iter().copied().chain(std::iter::once(alt.as_str())).collect();
        if d.exists(&alt_path) {
            d.write(&alt_path, &hive.bytes(1))?;
        }
    }
    Ok(true)
}

/// Winlogon logs Administrator on at each start (AutoAdminLogon), with no password unless one is set there already.
fn nt_autologon(h: &mut Hive) -> Result<bool, String> {
    let key = ["Microsoft", "Windows NT", "CurrentVersion", "Winlogon"];
    if !h.has_key(&key) {
        return Ok(false);
    }
    let mut changed = h.set_value(&key, "AutoAdminLogon", nthive::REG_SZ, &nthive::sz("1"))?;
    if h.value(&key, "DefaultUserName").is_none_or(|(_, v)| nthive::text(&v).trim().is_empty()) {
        changed |= h.set_value(&key, "DefaultUserName", nthive::REG_SZ, &nthive::sz("Administrator"))?;
    }
    if h.value(&key, "DefaultPassword").is_none() {
        changed |= h.set_value(&key, "DefaultPassword", nthive::REG_SZ, &nthive::sz(""))?;
    }
    Ok(changed)
}

/// NT 4.0's Welcome window off (Explorer's Tips\Show) for each profile that has had it (made at its first logon):
/// the profiles changed.
fn nt4_no_welcome(d: &mut Box<dyn Disk>, w: &str) -> Result<Vec<String>, String> {
    let tips = ["Software", "Microsoft", "Windows", "CurrentVersion", "Explorer", "Tips"];
    let mut done = Vec::new();
    for (dir, is_dir) in d.list(&[w, "PROFILES"]) {
        if !is_dir || dir == "." || dir == ".." {
            continue;
        }
        let path = [w, "PROFILES", dir.as_str(), "NTUSER.DAT"];
        let off = |h: &mut Hive| if h.has_key(&tips) { h.set_value(&tips, "Show", nthive::REG_BINARY, &[0; 4]) } else { Ok(false) };
        if nt_hive(d, &path, off)? {
            done.push(dir);
        }
    }
    Ok(done)
}

// ---- drivers (Windows 3.x) ----

/// S3's driver archive, as win16rt downloads it (wine-pogue's downloads.txt and win16rt's table: the same).
const S3_ARCHIVE: &str = "s3drivers.zip";
const S3_SHA256: &str = "52bd9c40a791b51651652e569bd9ccdf3f6aebf93819ee694719f9b6cec97c1c";

/// Creative's Sound Blaster 16 driver for Windows 3.1, file by file as win16rt downloads them (the same names and
/// checksums in wine-pogue's downloads.txt and win16rt's table): wave, FM music, mixer, its virtual device, its MIDI
/// map and the CSP manager the wave driver loads.
const SB16_FILES: [(&str, &str); 6] = [
    ("SB16SND.DRV", "fa15595fbdef826f2737c58c62604218fbf36c0ddfc8a8211c076b1577098523"),
    ("SB16FM.DRV", "4a0de0aae1ed0e6189821861daf9d41714516b49d9316a6a347d5e3ee01c011d"),
    ("SB16AUX.DRV", "0998702de485745c5a7a2870199f7c7415524730d6fbaabc08581af4012efbf8"),
    ("VSBPD.386", "3730551b8711ed6c803e8008935532dc6d75fac7a0c39c41cb265c8cef461633"),
    ("MIDIMAP.CFG", "3d76e0a826056a3141e6c35e9ca057864b6a49ffdb76c101d989818ae01d58dc"),
    ("CSPMAN.DLL", "d878a607932cbf7a10fdfae6a476910943496a5aac8002f4171b92f880539dad"),
];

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
        t!("Creative's Sound Blaster 16 driver, with FM music (downloaded from the Internet Archive)").to_string(),
    ]
}

/// A file win16rt downloaded, checked against its SHA-256.
fn cached(name: &str, sha256: &str) -> Option<Vec<u8>> {
    let data = std::fs::read(win16_cache().join(name)).ok()?;
    let sum = sha2::Sha256::digest(&data);
    (sum.iter().map(|b| format!("{b:02x}")).collect::<String>() == sha256).then_some(data)
}

/// Creative's Sound Blaster 16 files, when win16rt has them all.
fn sb16_files() -> Option<Vec<(&'static str, Vec<u8>)>> {
    SB16_FILES.iter().map(|(name, sha)| cached(name, sha).map(|b| (*name, b))).collect()
}

/// Whether every driver Pogue puts into a Windows 3.1 is downloaded (win16rt --drivers fetches them; a wine-pogue
/// older than Creative's driver fetches only S3's, and Windows' own Sound Blaster driver is used instead).
pub fn have_drivers() -> bool {
    have_s3() && sb16_files().is_some()
}

/// The S3 archive, checked against its SHA-256, when win16rt has it.
fn s3_archive() -> Option<Vec<u8>> {
    cached(S3_ARCHIVE, S3_SHA256)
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

/// Where Creative's SB16SND.DRV (2.30, the SHA-256 in SB16_FILES) waits for the MPU-401's answer to its UART mode
/// command (segment 2 at 0x73e in the file's 0x1fc0: `mov cx, 100`, then polls port 331h).
const SB16SND_MPU_WAIT: usize = 0x1fc0 + 0x73e;

/// Creative's wave and MIDI driver, made to wait long enough for DOSBox-X's MPU-401. Enabling it, the driver resets
/// the MPU-401 (FFh), reads its acknowledgement and at once sends UART mode (3Fh), then polls 100 times (about 0.1 ms
/// of ISA I/O) for that command's acknowledgement. DOSBox-X's MPU-401 (intelligent, as winevdm sets it) stays busy for
/// 14 ms after a reset and holds 3Fh until then, so the driver gave up: "Incorrect MIDIPORT setting in the SYSTEM.INI
/// file", and neither wave nor MIDI was enabled. 65535 polls (about 65 ms) cover it. Unchanged when the bytes there
/// aren't the ones expected.
fn sb16snd_mpu_wait(b: &[u8]) -> Vec<u8> {
    let mut b = b.to_vec();
    if b.get(SB16SND_MPU_WAIT..SB16SND_MPU_WAIT + 7) == Some(&[0xb9, 0x64, 0x00, 0xec, 0x24, 0x80, 0x3c][..]) {
        b[SB16SND_MPU_WAIT + 1..SB16SND_MPU_WAIT + 3].copy_from_slice(&[0xff, 0xff]);
    }
    b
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

    // sound: Creative's Sound Blaster 16 driver (16-bit sound, and the OPL3's FM music) when downloaded, else Windows'
    // Sound Blaster 1.5 driver (DOSBox-X's Sound Blaster 16 plays what it sends) and Ad Lib music
    let has_wave = ini_get(&system, "drivers", "wave").is_some_and(|v| !v.is_empty());
    let sb16 = if has_wave { None } else { sb16_files() };
    if let Some(files) = sb16 {
        for (name, b) in &files {
            let b = if *name == "SB16SND.DRV" { sb16snd_mpu_wait(b) } else { b.clone() };
            d.write(&[w, "SYSTEM", name], &b)?;
        }
        for (k, v) in [("Wave", "sb16snd.drv"), ("MIDI", "sb16fm.drv"), ("Aux", "sb16aux.drv"), ("MIDI1", "sb16snd.drv")] {
            system = ini_set(&system, "drivers", k, Some(v));
        }
        if !system.to_ascii_lowercase().contains("device=vsbpd.386") {
            system = add_line(&system, "386Enh", "device=vsbpd.386");
        }
        // DOSBox-X's Sound Blaster 16: its defaults. The mixer at full volume (0-31) as DOS games have it: the
        // mixer driver (SB16AUX.DRV) otherwise sets Master, Voice, FM and CD to 24 each, about 28 dB quieter
        for (k, v) in [("port", "220"), ("int", "7"), ("dmachannel", "1"), ("hdmachannel", "5"), ("MIDIport", "330"),
                       ("MasterVolume", "31,31"), ("VoiceVolume", "31,31"), ("FmVolume", "31,31"), ("CDVolume", "31,31")] {
            system = ini_set(&system, "sndblst.drv", k, Some(v));
        }
        done.push(drivers_plan(version)[1].clone());
    } else if !has_wave {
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
            done.push(t!("Windows' own Sound Blaster driver, and Ad Lib music, from its setup files").to_string());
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

    #[test]
    fn answer_files() {
        let a = msbatch(OsVersion::Win95, "Ana", "123-4567890");
        assert!(!a.contains("ProductID") && !a.contains("ProductKey") && a.contains("[Printers]") && !a.contains("[Network]"));
        let b = msbatch(OsVersion::Win98Se, "Ana", "");
        assert!(b.contains("[Network]") && !b.contains("ProductKey"));
        assert!(b.contains("[Install]\r\nAddReg=Pogue.Reg\r\n") && b.contains("\"Shutdown Setting\",1,01,00,00,00\r\n") && !a.contains("[Install]"));
        assert!(msbatch(OsVersion::WinMe, "Ana", "").contains("\"Shutdown Setting\",1,02,00,00,00\r\n"));
        assert_eq!(time_zone_name("Pacific/Auckland"), Some("New Zealand"));
        assert_eq!(time_zone_name("europe/london"), Some("GMT"));
        assert_eq!(time_zone_name("Mars/Olympus_Mons"), None);        // a German 3.1's SETUP.INF, and an English one's
        let de = "[data]\r\ndeflang = deu\r\ndefkeydll = gerdll\r\n[language]\r\ndeu = 2:langger.dll, \"Deutsch\", 1031\r\nenu = \"English\"\r\n\
            [keyboard.tables]\r\ngerdll = 2:kbdgr.dll, \"Deutsch\"\r\nnodll = \"US\"\r\n";
        assert_eq!(win31_locale(de), ("deu".into(), "gerdll".into()));
        assert_eq!(win31_locale("[data]\r\ndeflang = enu\r\ndefkeydll = usadll\r\n[language]\r\nenu = x\r\n[keyboard.tables]\r\nusadll = y\r\n"), ("enu".into(), "nodll".into()));
        assert_eq!(win31_locale(""), ("enu".into(), "nodll".into()));
        let k = msbatch(OsVersion::Win98, "Ana", "ABCDE-12345-FGHIJ-67890-KLMNO");
        let scrubbed = latin1(&scrub_key(k.as_bytes()));
        assert_eq!(scrubbed.len(), k.len());
        assert!(scrubbed.contains("ProductKey=\"XXXXX-XXXXX-XXXXX-XXXXX-XXXXX\"\r\n") && !scrubbed.contains("ABCDE"));
        assert!(setup_shh("Ana", "deu", "gerdll").contains("language=deu\r\nkblayout=gerdll\r\n"));
    }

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
    fn sb16snd_waits_for_the_mpu() {
        // the bytes around the MPU-401 wait, as in SB16SND.DRV 2.30: only `mov cx, 100` there becomes 65535
        let mut b = vec![0u8; SB16SND_MPU_WAIT + 16];
        b[SB16SND_MPU_WAIT..SB16SND_MPU_WAIT + 8].copy_from_slice(&[0xb9, 0x64, 0x00, 0xec, 0x24, 0x80, 0x3c, 0x00]);
        let p = sb16snd_mpu_wait(&b);
        assert_eq!(&p[SB16SND_MPU_WAIT..SB16SND_MPU_WAIT + 8], &[0xb9, 0xff, 0xff, 0xec, 0x24, 0x80, 0x3c, 0x00]);
        assert_eq!(p.len(), b.len());
        assert_eq!(p.iter().zip(&b).filter(|(x, y)| x != y).count(), 2);
        // another file (or version) is left alone, as is one too short
        b[SB16SND_MPU_WAIT + 3] = 0x90;
        assert_eq!(sb16snd_mpu_wait(&b), b);
        assert_eq!(sb16snd_mpu_wait(&b[..100]), &b[..100]);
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
        assert_eq!(m.kind, MediaKind::Cd { source: cd.clone(), dir: "WIN98".into(), fat32: true });
        let (os, inst) = plan_install(&m, "w98");
        assert!(os.disk.ends_with("w98/C.img"));
        assert_eq!(inst.make, "hd_8gig 32");
        for p in [d, f, c, cd] {
            let _ = std::fs::remove_dir_all(p);
        }
    }

    #[test]
    fn windows_nt() {
        // NT 4.0's CD: its version in TXTSETUP.SIF
        let cd = temp("nt4");
        std::fs::create_dir_all(cd.join("i386")).unwrap();
        std::fs::write(cd.join("i386/WINNT.EXE"), b"MZ").unwrap();
        std::fs::write(cd.join("i386/TXTSETUP.SIF"), b"[SetupData]\r\nMajorVersion = 4\r\nMinorVersion = 0\r\n").unwrap();
        let m = detect_media(&cd).unwrap();
        assert_eq!(m.version, OsVersion::WinNt4);
        assert_eq!(m.kind, MediaKind::Cd { source: cd.clone(), dir: "I386".into(), fat32: false });
        let (os, inst) = plan_install(&m, "nt");
        assert!(os.disk.ends_with("nt/C.img"));
        assert_eq!((inst.args.as_str(), inst.make.as_str()), ("/B /S:D:\\I386 /U:E:\\UNATTEND.TXT", "hd_2gig 16"));
        assert!(inst.env(OsVersion::WinNt4).iter().any(|(k, v)| *k == "WINEDOSBOX_BOOT_SETUP" && *v == cd.to_string_lossy()));
        std::fs::write(cd.join("i386/TXTSETUP.SIF"), b"[SetupData]\r\nMajorVersion = 3\r\nMinorVersion = 51\r\n").unwrap();
        assert_eq!(detect_media(&cd).unwrap().version, OsVersion::WinNt351);
        // NT 3.1's: TXTSETUP.INF, a setup floppy
        std::fs::remove_file(cd.join("i386/TXTSETUP.SIF")).unwrap();
        std::fs::write(cd.join("i386/TXTSETUP.INF"), b"x").unwrap();
        let m = detect_media(&cd).unwrap();
        assert_eq!(m.version, OsVersion::WinNt31);
        assert_eq!(plan_install(&m, "nt").1.make, "hd_520 16");
        assert_eq!(answer_name(OsVersion::WinNt31), None);
        let _ = std::fs::remove_dir_all(cd);

        // answer files: the name, the time zone, 4.0's key; none for 3.1
        let a = unattend_txt(OsVersion::WinNt4, "Ana \"x\"", "abc-1234567", Some("Cen. Australia"));
        assert!(a.contains("FullName = \"Ana x\"\r\n") && a.contains("ProductId = \"ABC-1234567\"\r\n"));
        assert!(a.contains("TimeZone = \"(GMT+09:30) Adelaide \"\r\n") && a.contains("OEMBlankAdminPassword = 1"));
        let b = unattend_txt(OsVersion::WinNt351, "", "abc-1234567", Some("Mars"));
        assert!(b.contains("!FullName = \"Player\"") && b.contains("!SetupNetWork = NO") && !b.contains("TimeZone") && !b.contains("ABC"));
        assert!(unattend_txt(OsVersion::WinNt31, "Ana", "", None).is_empty());
        let scrubbed = latin1(&scrub_key(a.as_bytes()));
        assert!(scrubbed.contains("ProductId = \"XXX-XXXXXXX\"\r\n") && !scrubbed.contains("ABC"));

        // installed once setup has removed its copy of the CD; tuning: no wait in the boot menu
        let mut k = vec![0u8; 64];
        k.extend([0xbd, 0x04, 0xef, 0xfe, 0, 0, 1, 0]);
        k.extend((4u32 << 16).to_le_bytes());
        k.extend(1381u32.to_le_bytes());
        let ini: &[u8] = b"[boot loader]\r\ntimeout=30\r\ndefault=multi(0)disk(0)rdisk(0)partition(1)\\WINNT\r\n";
        let d = temp("ntimg");
        let p = d.join("nt.img");
        std::fs::write(&p, testimg::build(&[("BOOT.INI", ini), ("WINNT/SYSTEM32/NTOSKRNL.EXE", &k), ("$WIN_NT$.~LS/I386/X", b"x")], true, false)).unwrap();
        let mut os = OsSettings { version: Some(OsVersion::WinNt4), disk: p.clone(), ..Default::default() };
        assert!(!installed(&os));
        // ... and once its registry says setup is done
        let system = |done: bool| {
            let mut h = Hive::parse(nthive::tests::sample(3, "Setup")).unwrap();
            h.set_value(&["Setup"], "SystemSetupInProgress", nthive::REG_DWORD, &u32::from(!done).to_le_bytes()).unwrap();
            h.bytes(0)
        };
        let winlogon = {
            let mut h = Hive::parse(nthive::tests::sample(3, "Microsoft")).unwrap();
            assert!(!nt_autologon(&mut h).unwrap()); // no Winlogon key: nothing
            h.bytes(0)
        };
        for done in [false, true] {
            std::fs::write(&p, testimg::build(&[("BOOT.INI", ini), ("WINNT/SYSTEM32/NTOSKRNL.EXE", &k),
                                                ("WINNT/SYSTEM32/CONFIG/SYSTEM", &system(done)), ("WINNT/SYSTEM32/CONFIG/SOFTWARE", &winlogon),
                                                ("WINNT/SYSTEM32/$WINNT$.INF", b"[UserData]\r\nProductId = \"ABC-1234567\"\r\n")], true, false)).unwrap();
            assert_eq!(installed(&os), done);
        }
        tune(OsVersion::WinNt4, &mut os).unwrap();
        let mut f = Fat::open(&p).unwrap();
        let mut read = |path: &[&str]| { let e = f.find(path).unwrap(); latin1(&f.read(&e, 1 << 20).unwrap()) };
        assert_eq!(ini_get(&read(&["BOOT.INI"]), "boot loader", "timeout").as_deref(), Some("0"));
        assert!(!read(&["WINNT", "SYSTEM32", "$WINNT$.INF"]).contains("ABC"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn finds_early_setup_disks() {
        // Windows 1.04's floppies: SETUP.EXE and KERNEL.EXE on the first, nothing compressed
        let f = temp("win1");
        std::fs::write(f.join("D1_Setup.img"), testimg::build(&[("SETUP.EXE", b"MZ..WIN100.BIN.."), ("KERNEL.EXE", b"MZ"), ("SETUP.LBL", b"s")], false, false)).unwrap();
        std::fs::write(f.join("D2_Build.img"), testimg::build(&[("GDI.EXE", b"MZ"), ("BUILD.LBL", b"b")], false, false)).unwrap();
        std::fs::write(f.join("D6_Write.img"), testimg::build(&[("WRITE.EXE", b"MZ"), ("PIF/WORD.PIF", b"p")], false, false)).unwrap();
        std::fs::write(f.join("notes.img"), b"not a disk").unwrap();
        let want = Media { version: OsVersion::Win1, kind: MediaKind::Disks(vec![f.join("D1_Setup.img"), f.join("D2_Build.img"), f.join("D6_Write.img")]) };
        assert_eq!(detect_media(&f.join("D1_Setup.img")), Some(want.clone()));
        assert_eq!(detect_media(&f), Some(want.clone()));
        let (os, inst) = plan_install(&want, "w1");
        assert_eq!((os.windir.as_str(), inst.setup_dir.as_str()), ("", "WININST"));
        // copied into one folder, the PIF folder too
        let c = temp("win1-c");
        let MediaKind::Disks(disks) = want.kind else { panic!() };
        assert_eq!(copy_disks(&disks, &c.join("WININST")).unwrap(), 7);
        assert_eq!(std::fs::read(c.join("WININST/PIF/WORD.PIF")).unwrap(), b"p");
        // Windows/386 2.1's first disk, as a folder: its SETUP.INF names the folder it goes in
        let d = temp("win2");
        std::fs::create_dir_all(d.join("disk1")).unwrap();
        std::fs::create_dir_all(d.join("disk2")).unwrap();
        std::fs::write(d.join("disk1/SETUP.EXE"), b"MZ WIN200.BIN WIN86.COM").unwrap();
        std::fs::write(d.join("disk1/KERNEL.EXE"), b"MZ").unwrap();
        std::fs::write(d.join("disk1/SETUP.INF"), b"[data]\r\n(\"WIN86.COM\")\r\n(\"\")\r\n(\"C:\\WIN386\")\r\n(\"Windows/386\")\r\n\r\n[diskette]\r\n").unwrap();
        std::fs::write(d.join("disk2/EGA.GRB"), b"g").unwrap();
        let m = detect_media(&d).unwrap();
        assert_eq!(m, Media { version: OsVersion::Win2, kind: MediaKind::Disks(vec![d.join("disk1"), d.join("disk2")]) });
        assert_eq!(plan_install(&m, "w2").0.windir, "WIN386");
        // nothing to tune
        assert!(tune_plan(OsVersion::Win2).is_empty());
        for p in [f, c, d] {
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
                                   ("WINDOWS/WIN.INI", b"[windows]\r\nload=\r\n"), ("MYDOCU~1/DESKTOP.INI", b"d")], true, true);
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
        assert!(read(&["WINDOWS", "POGUE.REG"]).contains("\"Shutdown Setting\"=dword:00000001"));
        let m = read(&["MSDOS.SYS"]);
        assert_eq!(ini_get(&m, "Options", "AutoScan").as_deref(), Some("0"));
        assert!(m.len() >= 1024);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn tunes_me_with_a_batch_file() {
        let mut k = vec![0u8; 64];
        k.extend([0xbd, 0x04, 0xef, 0xfe, 0, 0, 1, 0]);
        k.extend(((4u32 << 16) | 90).to_le_bytes());
        k.extend(3000u32.to_le_bytes());
        let img = testimg::build(&[("IO.SYS", b"io"), ("MSDOS.SYS", b"[Paths]\r\nWinDir=C:\\WINDOWS\r\n"), ("WINDOWS/WIN.COM", b"w"),
                                   ("WINDOWS/SYSTEM/KERNEL32.DLL", &k), ("WINDOWS/SYSTEM.INI", b"[boot]\r\n"),
                                   ("WINDOWS/WIN.INI", b"[windows]\r\nrun=\r\n"), ("AUTOEXEC.BAT", b"SET PATH=C:\\WINDOWS\r\n"),
                                   ("MYDOCU~1/DESKTOP.INI", b"d")], true, true);
        let d = temp("tune-me");
        let p = d.join("me.img");
        std::fs::write(&p, img).unwrap();
        let mut os = OsSettings { version: Some(OsVersion::WinMe), disk: p.clone(), ..Default::default() };
        tune(OsVersion::WinMe, &mut os).unwrap();
        let read = |path: &[&str]| { let mut f = Fat::open(&p).unwrap(); f.find(path).map(|e| latin1(&f.read(&e, 1 << 20).unwrap())) };
        assert_eq!(ini_get(&read(&["WINDOWS", "WIN.INI"]).unwrap(), "windows", "run").as_deref(), Some("C:\\WINDOWS\\POGUE.BAT"));
        assert!(read(&["WINDOWS", "POGUE.BAT"]).unwrap().contains("START.EXE /w C:\\WINDOWS\\REGEDIT.EXE /s C:\\WINDOWS\\POGUE.REG"));
        assert!(read(&["WINDOWS", "POGUE.REG"]).unwrap().contains("\"Shutdown Setting\"=dword:00000002"));
        assert!(!read(&["AUTOEXEC.BAT"]).unwrap().to_ascii_lowercase().contains("pogue"));
        // tuned again: still once
        tune(OsVersion::WinMe, &mut os).unwrap();
        assert_eq!(ini_get(&read(&["WINDOWS", "WIN.INI"]).unwrap(), "windows", "run").as_deref(), Some("C:\\WINDOWS\\POGUE.BAT"));
        // kept while POGUE.REG is there; taken out once POGUE.BAT has imported it (gone)
        assert!(after_run(&os).is_none());
        let img = testimg::build(&[("IO.SYS", b"io"), ("MSDOS.SYS", b"[Paths]\r\nWinDir=C:\\WINDOWS\r\n"), ("WINDOWS/WIN.COM", b"w"),
                                   ("WINDOWS/SYSTEM/KERNEL32.DLL", &k), ("WINDOWS/POGUE.BAT", b"x"),
                                   ("WINDOWS/WIN.INI", b"[windows]\r\nrun=C:\\WINDOWS\\POGUE.BAT a.exe\r\n")], true, true);
        let p2 = d.join("me2.img");
        std::fs::write(&p2, img).unwrap();
        let os2 = OsSettings { version: Some(OsVersion::WinMe), disk: p2.clone(), ..Default::default() };
        assert!(after_run(&os2).is_some());
        let mut f = Fat::open(&p2).unwrap();
        let e = f.find(&["WINDOWS", "WIN.INI"]).unwrap();
        assert_eq!(ini_get(&latin1(&f.read(&e, 1 << 20).unwrap()), "windows", "run").as_deref(), Some("a.exe"));
        assert_eq!(run_without_pogue("a.exe C:\\WINDOWS\\POGUE.BAT regedit /s c:\\windows\\pogue.reg b.exe"), "a.exe b.exe");
        let _ = std::fs::remove_dir_all(d);
    }
}
