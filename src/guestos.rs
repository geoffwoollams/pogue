//! Whole installations of Windows 3.x, 95, 98 and ME, booted in wine-pogue's DOSBox-X: found in a folder (Windows 3.x,
//! its C: drive) or a hard disk image (any of them), and started with `winevdm --boot` (wine-pogue's winevdm.c,
//! boot_dosbox), which gives each one the PC that suits it best. Quitting shuts Windows down with its own keys; Force
//! quit is offered when it doesn't (play.rs, winevdm's dosbox_window.c).
//!
//! Windows 9x runs from a disk image only: DOSBox-X can boot a folder as a FAT disk, but keeps what Windows writes to
//! it in memory, lost when it ends.
use crate::disc::fat::Fat;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsVersion {
    Win30,
    Win31,
    Win95,
    Win98,
    Win98Se,
    WinMe,
}

impl OsVersion {
    /// Its name in the library (a constant to translate where shown).
    pub fn label(self) -> &'static str {
        match self {
            OsVersion::Win30 => n!("Windows 3.0"),
            OsVersion::Win31 => n!("Windows 3.1"),
            OsVersion::Win95 => n!("Windows 95"),
            OsVersion::Win98 => n!("Windows 98"),
            OsVersion::Win98Se => n!("Windows 98 SE"),
            OsVersion::WinMe => n!("Windows ME"),
        }
    }
    /// winevdm's WINEDOSBOX_BOOT.
    pub fn key(self) -> &'static str {
        match self {
            OsVersion::Win30 => "win30",
            OsVersion::Win31 => "win31",
            OsVersion::Win95 => "win95",
            OsVersion::Win98 | OsVersion::Win98Se => "win98",
            OsVersion::WinMe => "winme",
        }
    }
    pub fn is_9x(self) -> bool {
        !matches!(self, OsVersion::Win30 | OsVersion::Win31)
    }
    /// The memory winevdm gives it (MB), and the most the Memory option offers: what it takes without changes to its
    /// own settings, and the most it can take at all (DOSBox-X's guides).
    pub fn memory(self) -> (u32, u32) {
        match self {
            OsVersion::Win30 => (16, 16),
            OsVersion::Win31 => (64, 256),
            OsVersion::Win95 => (128, 480),
            _ => (128, 512),
        }
    }
}

/// A Windows found to boot.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub version: OsVersion,
    /// The disk image, or for Windows 3.x the folder that is its C: drive.
    pub disk: PathBuf,
    /// Its Windows folder on C: ("WINDOWS").
    pub windir: String,
}

impl Found {
    #[cfg(test)]
    pub fn image(&self) -> bool {
        self.disk.is_file()
    }
}

/// What a folder or file holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Detected {
    Found(Found),
    /// Windows 9x in a folder (a disk's files copied out): it needs its disk image.
    NeedsImage(OsVersion, PathBuf),
}

/// A booted Windows' settings, kept with its entry in the library (wingames::WinGame::os). Each is empty for
/// winevdm's choice.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct OsSettings {
    pub version: Option<OsVersion>,
    /// Its disk image, or Windows 3.x's C: folder.
    pub disk: PathBuf,
    /// Its Windows folder on C: (Windows 3.x from a folder), when not WINDOWS.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub windir: String,
    /// The PC's memory in MB (WINEDOSBOX_MEMSIZE).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<u32>,
    /// Its graphics card (WINEDOSBOX_MACHINE): the one it was installed with, whose driver it has.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub machine: String,
    /// Its sound card (WINEDOSBOX_SBTYPE).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sound: String,
    /// Being installed from its media (guestsetup.rs): until the run that installs it ends with it there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install: Option<crate::guestsetup::OsInstall>,
    /// Tuned for Pogue (guestsetup::tune): not offered again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tuned: bool,
}

/// The CPU speeds offered (WINEDOSBOX_CYCLES, the DOS games' `cycles`): empty for as fast as the computer goes;
/// DOSBox-X's own figures for those PCs.
pub const SPEEDS: &[(&str, &str)] = &[
    ("", n!("As fast as this computer")),
    ("fixed 23880", n!("486 DX2, 66 MHz")),
    ("fixed 53430", n!("Pentium, 100 MHz")),
    ("fixed 95548", n!("Pentium MMX, 166 MHz")),
    ("fixed 193000", n!("AMD K6-2, 300 MHz")),
];

/// The graphics cards offered: DOSBox-X's machine types. The card has to be the one Windows was set up with (or
/// one it has a driver for).
pub const MACHINES: &[(&str, &str)] = &[
    ("", n!("S3 Trio64 (Windows' S3 driver)")),
    ("svga_et4000", n!("Tseng ET4000")),
    ("svga_paradise", n!("Paradise PVGA1A")),
    ("vesa_nolfb", n!("VESA (the VBEMP driver)")),
    ("vgaonly", n!("Standard VGA")),
];

/// The sound cards offered: DOSBox-X's sbtype.
pub const SOUNDS: &[(&str, &str)] = &[
    ("", n!("Sound Blaster 16 (Vibra 16 for Windows 9x)")),
    ("sb16", n!("Sound Blaster 16")),
    ("sb16vibra", n!("Sound Blaster 16 Vibra (plug and play)")),
    ("sbpro2", n!("Sound Blaster Pro 2")),
    ("none", n!("None")),
];

impl OsSettings {
    /// winevdm's variables for its start.
    pub fn env(&self, version: OsVersion) -> Vec<(&'static str, String)> {
        let mut v = vec![("WINEDOSBOX_BOOT", version.key().to_string()), ("WINEDOSBOX_BOOT_DISK", self.disk.to_string_lossy().to_string())];
        if !self.windir.is_empty() {
            v.push(("WINEDOSBOX_BOOT_WINDIR", self.windir.clone()));
        }
        if let Some(m) = self.memory {
            v.push(("WINEDOSBOX_MEMSIZE", m.min(version.memory().1).to_string()));
        }
        if !self.machine.is_empty() {
            v.push(("WINEDOSBOX_MACHINE", self.machine.clone()));
        }
        if !self.sound.is_empty() {
            v.push(("WINEDOSBOX_SBTYPE", self.sound.clone()));
        }
        if let Some(i) = &self.install {
            v.extend(i.env(version));
        }
        v
    }
}

/// A file or folder of a Windows installation, through either a folder or a FAT disk image.
pub(crate) trait Disk {
    /// The names in a folder (a path from the root).
    fn list(&mut self, dir: &[&str]) -> Vec<(String, bool)>;
    fn exists(&mut self, path: &[&str]) -> bool;
    fn read(&mut self, path: &[&str], max: u64) -> Option<Vec<u8>>;
    /// Writes a small file: replaces one that is there (its name's case kept), or adds it to its folder.
    fn write(&mut self, path: &[&str], data: &[u8]) -> Result<(), String>;
}

pub(crate) struct Folder(pub PathBuf);

impl Folder {
    /// A path from the root, each name found without regard to case.
    pub fn resolve(&self, path: &[&str]) -> Option<PathBuf> {
        let mut p = self.0.clone();
        for part in path {
            let exact = p.join(part);
            p = if exact.exists() {
                exact
            } else {
                std::fs::read_dir(&p).ok()?.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))?.path()
            };
        }
        Some(p)
    }
}

impl Disk for Folder {
    fn list(&mut self, dir: &[&str]) -> Vec<(String, bool)> {
        let Some(d) = self.resolve(dir) else { return Vec::new() };
        std::fs::read_dir(d).into_iter().flatten().flatten().take(500)
            .map(|e| (e.file_name().to_string_lossy().to_string(), e.file_type().map(|t| t.is_dir()).unwrap_or(false)))
            .collect()
    }
    fn exists(&mut self, path: &[&str]) -> bool {
        self.resolve(path).is_some()
    }
    fn read(&mut self, path: &[&str], max: u64) -> Option<Vec<u8>> {
        let p = self.resolve(path)?;
        if p.metadata().ok()?.len() > max {
            return None;
        }
        std::fs::read(p).ok()
    }
    fn write(&mut self, path: &[&str], data: &[u8]) -> Result<(), String> {
        let (name, dirs) = path.split_last().ok_or("no name")?;
        let dir = self.resolve(dirs).ok_or_else(|| format!("no folder {}", dirs.join("/")))?;
        let file = self.resolve(path).unwrap_or_else(|| dir.join(name));
        crate::util::write_atomic(&file, data).map_err(|e| format!("{}: {e}", file.display()))
    }
}

impl Disk for Fat {
    fn list(&mut self, dir: &[&str]) -> Vec<(String, bool)> {
        let entries = if dir.is_empty() { self.root() } else { match self.find(dir) { Some(d) => self.list(&d), None => Vec::new() } };
        entries.into_iter().take(500).map(|e| (e.name, e.dir)).collect()
    }
    fn exists(&mut self, path: &[&str]) -> bool {
        self.find(path).is_some()
    }
    fn read(&mut self, path: &[&str], max: u64) -> Option<Vec<u8>> {
        let e = self.find(path)?;
        Fat::read(self, &e, max)
    }
    fn write(&mut self, path: &[&str], data: &[u8]) -> Result<(), String> {
        self.write_file(path, data)
    }
}

/// The version in a Windows program's version resource (major, minor, build), from its VS_FIXEDFILEINFO.
pub(crate) fn file_version(data: &[u8]) -> Option<(u32, u32, u32)> {
    let at = data.windows(4).position(|w| w == [0xbd, 0x04, 0xef, 0xfe])?;
    let b = data.get(at + 8..at + 16)?;
    let ms = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let ls = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    // a.b.c.d, the build in d (Windows 98 SE's kernel32 is 4.10.0.2222)
    Some((ms >> 16, ms & 0xffff, ls & 0xffff))
}

/// Which Windows is on a disk, and its folder: a folder on it with WIN.COM and SYSTEM\KERNEL32.DLL (9x, with
/// IO.SYS or MSDOS.SYS at the root) or SYSTEM\KRNL386.EXE (3.x). The folder named WINDOWS first.
pub(crate) fn which_windows(disk: &mut dyn Disk) -> Option<(OsVersion, String)> {
    let mut dirs: Vec<String> = disk.list(&[]).into_iter().filter(|(_, d)| *d).map(|(n, _)| n).collect();
    dirs.sort_by_key(|d| !d.eq_ignore_ascii_case("windows"));
    for d in dirs {
        if !disk.exists(&[&d, "WIN.COM"]) {
            continue;
        }
        if disk.exists(&[&d, "SYSTEM", "KERNEL32.DLL"]) && (disk.exists(&["IO.SYS"]) || disk.exists(&["MSDOS.SYS"])) {
            let version = disk.read(&[&d, "SYSTEM", "KERNEL32.DLL"], 4 << 20).as_deref().and_then(file_version);
            let v = match version {
                Some((4, 0, _)) => OsVersion::Win95,
                Some((4, 10, b)) if b >= 2222 => OsVersion::Win98Se,
                Some((4, 10, _)) => OsVersion::Win98,
                Some((4, 90, _)) => OsVersion::WinMe,
                _ => OsVersion::Win98,
            };
            return Some((v, d));
        }
        if disk.exists(&[&d, "SYSTEM", "KRNL386.EXE"]) {
            // TrueType and the shell came with 3.1
            let v = if disk.exists(&[&d, "SYSTEM", "SHELL.DLL"]) { OsVersion::Win31 } else { OsVersion::Win30 };
            return Some((v, d));
        }
    }
    None
}

/// A Windows installation in a folder: the folder itself as its C: drive, or one of the folders in it, or the folder
/// is the Windows folder itself (C: is then the one it's in). Not a Wine prefix's drive_c.
pub fn detect_folder(dir: &Path) -> Option<Detected> {
    if !dir.is_dir() || crate::wingames::prefix_of(&dir.join("x")).is_some() || dir.join("../system.reg").exists() {
        return None;
    }
    let mut roots = vec![dir.to_path_buf()];
    let mut subdirs: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().take(200)
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).map(|e| e.path()).collect();
    subdirs.sort();
    roots.extend(subdirs);
    if let Some(parent) = dir.parent() {
        roots.push(parent.to_path_buf());
    }
    for (i, root) in roots.iter().enumerate() {
        let mut f = Folder(root.clone());
        let Some((version, windir)) = which_windows(&mut f) else { continue };
        // the folder dropped's parent counts only when the folder is that Windows' own
        if i == roots.len() - 1 && dir.parent() == Some(root.as_path()) && !windir.eq_ignore_ascii_case(&dir.file_name().unwrap_or_default().to_string_lossy()) {
            continue;
        }
        let root = f.resolve(&[]).unwrap_or_else(|| root.clone());
        if version.is_9x() {
            return Some(Detected::NeedsImage(version, root));
        }
        return Some(Detected::Found(Found { version, disk: root, windir }));
    }
    None
}

/// The extensions of hard disk images looked into.
pub fn maybe_disk_image(p: &Path) -> bool {
    p.is_file() && p.extension().map(|e| ["img", "ima", "vhd", "hdd", "raw"].iter().any(|x| e.eq_ignore_ascii_case(x))).unwrap_or(false)
}

/// A Windows installation in a hard disk image: its first FAT partition.
pub fn detect_image(p: &Path) -> Option<Found> {
    let mut fat = Fat::open(p)?;
    let (version, windir) = which_windows(&mut fat)?;
    Some(Found { version, disk: p.to_path_buf(), windir })
}

/// Its icon, from its Explorer (9x) or Program Manager (3.x), as a PNG. Whether there was one.
pub fn save_icon(f: &Found, dest: &Path) -> bool {
    let program = if f.version.is_9x() { "EXPLORER.EXE" } else { "PROGMAN.EXE" };
    if f.disk.is_dir() {
        return Folder(f.disk.clone()).resolve(&[&f.windir, program]).is_some_and(|p| crate::peicon::save_icon(&p, dest));
    }
    let Some(data) = Fat::open(&f.disk).and_then(|mut fat| Disk::read(&mut fat, &[&f.windir, program], 8 << 20)) else { return false };
    let temp = std::env::temp_dir().join(format!("pogue-os-icon-{}.exe", std::process::id()));
    let ok = std::fs::write(&temp, data).is_ok() && crate::peicon::save_icon(&temp, dest);
    let _ = std::fs::remove_file(&temp);
    ok
}

/// A title for it: its version, and the image's or folder's name when it says more ("Windows 98 SE (Games)").
pub fn title(f: &Found) -> String {
    let label = crate::i18n::tr(f.version.label()).to_string();
    let image = f.disk.extension().is_some_and(|e| ["img", "ima", "vhd", "hdd", "raw"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    let name = if image { f.disk.file_stem() } else { f.disk.file_name() }.map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let generic = ["cdrive", "c", "drivec", "hdd", "disk", "disk0", "hd", "image", "windows", "win", "c_drive"];
    let n = plain(&name);
    if n.is_empty() || generic.contains(&n.as_str()) || plain(&label).contains(&n) || n.contains(&plain(&label))
        || ["win95", "win98", "98se", "win98se", "winme", "win31", "win30", "95", "98", "me", "31"].contains(&n.as_str()) {
        return label;
    }
    format!("{label} ({name})")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disc::fat::testimg;

    /// A kernel32.dll with just a version resource's fixed part, of this version.
    fn kernel32(major: u16, minor: u16, build: u16) -> Vec<u8> {
        let mut v = vec![0u8; 300];
        v.extend([0xbd, 0x04, 0xef, 0xfe, 0, 0, 1, 0]);
        v.extend(((major as u32) << 16 | minor as u32).to_le_bytes());
        v.extend((build as u32).to_le_bytes());
        v.extend(vec![0u8; 100]);
        v
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pogue-test-os-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn images() {
        let d = temp("images");
        for ((major, minor, build), want) in [((4, 0, 950), OsVersion::Win95), ((4, 10, 1998), OsVersion::Win98),
                                              ((4, 10, 2222), OsVersion::Win98Se), ((4, 90, 3000), OsVersion::WinMe)] {
            let k = kernel32(major, minor, build);
            let img = testimg::build(&[("IO.SYS", b"io"), ("MSDOS.SYS", b"[Paths]"), ("WINDOWS/WIN.COM", b"w"),
                                       ("WINDOWS/SYSTEM/KERNEL32.DLL", &k)], true, true);
            let p = d.join(format!("{build}.img"));
            std::fs::write(&p, img).unwrap();
            assert!(maybe_disk_image(&p));
            let f = detect_image(&p).unwrap();
            assert_eq!((f.version, f.windir.as_str(), f.image()), (want, "WINDOWS", true));
        }
        // DOS and Windows 3.1 on an image, in a folder named otherwise
        let img = testimg::build(&[("IO.SYS", b"io"), ("WIN31/WIN.COM", b"w"), ("WIN31/SYSTEM/KRNL386.EXE", b"k"),
                                   ("WIN31/SYSTEM/SHELL.DLL", b"s")], false, false);
        std::fs::write(d.join("dos.img"), img).unwrap();
        assert_eq!(detect_image(&d.join("dos.img")).map(|f| (f.version, f.windir)), Some((OsVersion::Win31, "WIN31".into())));
        // a FAT image without Windows, and 9x without IO.SYS (not bootable)
        std::fs::write(d.join("empty.img"), testimg::build(&[("GAME/GAME.EXE", b"g")], true, false)).unwrap();
        assert!(detect_image(&d.join("empty.img")).is_none());
        let k = kernel32(4, 10, 2222);
        std::fs::write(d.join("noboot.img"), testimg::build(&[("WINDOWS/WIN.COM", b"w"), ("WINDOWS/SYSTEM/KERNEL32.DLL", &k)], false, false)).unwrap();
        assert!(detect_image(&d.join("noboot.img")).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn folders() {
        let d = temp("folders");
        // Windows 3.1's C: drive, in lower case
        let c = d.join("3.1/cdrive");
        std::fs::create_dir_all(c.join("windows/system")).unwrap();
        std::fs::write(c.join("windows/win.com"), b"w").unwrap();
        std::fs::write(c.join("windows/system/krnl386.exe"), b"k").unwrap();
        std::fs::write(c.join("windows/system/shell.dll"), b"s").unwrap();
        let want = Detected::Found(Found { version: OsVersion::Win31, disk: c.clone(), windir: "windows".into() });
        // the drive's folder, the folder it is in, and its Windows folder
        assert_eq!(detect_folder(&c), Some(want.clone()));
        assert_eq!(detect_folder(&d.join("3.1")), Some(want.clone()));
        assert_eq!(detect_folder(&c.join("windows")), Some(want));
        // 3.0: no SHELL.DLL
        std::fs::remove_file(c.join("windows/system/shell.dll")).unwrap();
        assert!(matches!(detect_folder(&c), Some(Detected::Found(Found { version: OsVersion::Win30, .. }))));
        // Windows 98's files in a folder: it needs its disk image
        let n = d.join("98");
        std::fs::create_dir_all(n.join("WINDOWS/SYSTEM")).unwrap();
        std::fs::write(n.join("IO.SYS"), b"io").unwrap();
        std::fs::write(n.join("WINDOWS/WIN.COM"), b"w").unwrap();
        std::fs::write(n.join("WINDOWS/SYSTEM/KERNEL32.DLL"), kernel32(4, 10, 1998)).unwrap();
        assert_eq!(detect_folder(&n), Some(Detected::NeedsImage(OsVersion::Win98, n.clone())));
        // a game's folder
        std::fs::create_dir_all(d.join("game/data")).unwrap();
        std::fs::write(d.join("game/game.exe"), b"MZ").unwrap();
        assert_eq!(detect_folder(&d.join("game")), None);
        assert_eq!(detect_folder(&d.join("game/data")), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn settings_and_titles() {
        let s = OsSettings { version: Some(OsVersion::Win98Se), disk: "/g/98se.img".into(), memory: Some(1024), sound: "none".into(), ..Default::default() };
        assert_eq!(s.env(OsVersion::Win98Se), vec![("WINEDOSBOX_BOOT", "win98".to_string()), ("WINEDOSBOX_BOOT_DISK", "/g/98se.img".into()),
                                                   ("WINEDOSBOX_MEMSIZE", "512".into()), ("WINEDOSBOX_SBTYPE", "none".into())]);
        let f = |v, disk: &str| Found { version: v, disk: disk.into(), windir: "WINDOWS".into() };
        assert_eq!(title(&f(OsVersion::Win98Se, "/g/98se.img")), "Windows 98 SE");
        assert_eq!(title(&f(OsVersion::Win31, "/g/3.1/cdrive")), "Windows 3.1");
        assert_eq!(title(&f(OsVersion::Win95, "/g/Games.img")), "Windows 95 (Games)");
    }
}
