//! Windows/386's 386 mode, on a real MS-DOS. Its WIN386.EXE runs on MS-DOS 3.1 to 4.0x only (its table of DOS
//! versions), and its 386 control program finds MS-DOS's own code in memory and patches it, which DOSBox-X's DOS (in
//! C++) doesn't have: so the player gives Pogue an MS-DOS boot floppy (a copy is kept with the entry), and each start
//! boots a hard disk image made from the entry's C: folder with that MS-DOS on it (winevdm boots an image as it does
//! 9x's). When DOSBox-X ends, what Windows changed on the image is copied back into the folder, which stays the
//! Windows' own C: (its tuning, icon and real mode work as before).
//!
//! The image: an MBR (Pogue's own small loader) with one FAT16 partition, under 32 MB for MS-DOS 3.30 (type 04; MS-DOS
//! 4 also asks for SHARE on a bigger one), its boot sector MS-DOS's own (from its SYS.COM or FORMAT.COM: a floppy's can
//! be an older version's) with the disk's BPB, IO.SYS and MSDOS.SYS its first two entries in its first clusters, in one
//! piece (their boot sectors load IO.SYS whole from there), then COMMAND.COM, CONFIG.SYS, AUTOEXEC.BAT (the folder's,
//! starting WIN386 in the end, then POGUEOFF.COM), and the folder's files. POGUEOFF.COM switches the PC off through
//! DOSBox-X's APM BIOS (MS-DOS 3 and 4 have no APM of their own), which ends DOSBox-X once Windows has exited.
use crate::disc::fat::{Entry, Fat};
use crate::guestos::Folder;
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// The MS-DOS boot disk chosen for a Windows/386 (guestos::OsSettings::dos).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct DosBoot {
    /// Pogue's copy of the floppy image (systems/<id>/MSDOS.img).
    pub disk: PathBuf,
    /// Its version, as COMMAND.COM says it ("3.30").
    pub version: String,
}

/// What Pogue takes from an MS-DOS boot floppy.
pub struct DosFiles {
    pub version: String,
    boot: Vec<u8>,
    /// IO.SYS and MSDOS.SYS (IBMBIO.COM and IBMDOS.COM for PC DOS), in that order.
    system: Vec<(String, Vec<u8>)>,
    command: Vec<u8>,
}

/// The files a generated image has of Pogue's own, at its root: never copied back into the folder.
const OWN: &[&str] = &["IO.SYS", "MSDOS.SYS", "IBMBIO.COM", "IBMDOS.COM", "COMMAND.COM", "CONFIG.SYS", "AUTOEXEC.BAT", "POGUEOFF.COM"];

/// POGUEOFF.COM: connects to the APM BIOS (INT 15h 5301h), asks for APM 1.2 (530Eh) and switches the PC off (5307h,
/// all devices, off), which ends DOSBox-X; INT 20h when there's no APM.
const POWER_OFF: &[u8] = &[
    0xb8, 0x01, 0x53, 0x31, 0xdb, 0xcd, 0x15, // mov ax,5301h; xor bx,bx; int 15h
    0xb8, 0x0e, 0x53, 0x31, 0xdb, 0xb9, 0x02, 0x01, 0xcd, 0x15, // mov ax,530Eh; xor bx,bx; mov cx,0102h; int 15h
    0xb8, 0x07, 0x53, 0xbb, 0x01, 0x00, 0xb9, 0x03, 0x00, 0xcd, 0x15, // mov ax,5307h; mov bx,1; mov cx,3; int 15h
    0xcd, 0x20, // int 20h
];

/// The MBR's code: moves itself to 0000:0600, finds the active partition, loads its boot sector to 0000:7C00 from the
/// first hard disk (CHS from the partition table) and jumps there with DL=80h; stops if there's none or it can't read.
const MBR_CODE: &[u8] = &[
    0xfa, 0x31, 0xc0, 0x8e, 0xd0, 0xbc, 0x00, 0x7c, 0x8e, 0xd8, 0x8e, 0xc0, 0xfb, 0xfc, // cli; ss=ds=es=0; sp=7C00h; sti; cld
    0xbe, 0x00, 0x7c, 0xbf, 0x00, 0x06, 0xb9, 0x00, 0x01, 0xf3, 0xa5, // si=7C00h; di=0600h; cx=100h; rep movsw
    0xea, 0x1e, 0x06, 0x00, 0x00, // jmp 0000:061Eh
    0xbe, 0xbe, 0x07, 0xb9, 0x04, 0x00, // si=07BEh (the partition table); cx=4
    0x80, 0x3c, 0x80, 0x74, 0x07, 0x83, 0xc6, 0x10, 0xe2, 0xf6, // cmp byte [si],80h; je found; add si,16; loop
    0xeb, 0xfe, // stop
    0x8a, 0x74, 0x01, 0x8b, 0x4c, 0x02, 0xb2, 0x80, // found: dh=head; cx=cylinder/sector; dl=80h
    0xbb, 0x00, 0x7c, 0xb8, 0x01, 0x02, 0xcd, 0x13, // bx=7C00h; ax=0201h; int 13h
    0x72, 0xec, // jc stop
    0xea, 0x00, 0x7c, 0x00, 0x00, // jmp 0000:7C00h
];

const HEADS: u64 = 16;
const SECTORS: u64 = 63;

/// The MS-DOS version a program's text names ("Version 3.30"): the highest one in it.
fn version_in(data: &[u8]) -> Option<(u8, u8)> {
    let mut best = None;
    for w in data.windows(12) {
        if &w[..8] == b"Version " && w[8].is_ascii_digit() && w[9] == b'.' && w[10].is_ascii_digit() && w[11].is_ascii_digit() {
            let v = (w[8] - b'0', (w[10] - b'0') * 10 + (w[11] - b'0'));
            if best.is_none_or(|b| v > b) {
                best = Some(v);
            }
        }
    }
    best
}

/// An 8.3 name as a folder entry stores it ("IO      SYS").
fn raw_name(name: &str) -> Option<[u8; 11]> {
    let (base, ext) = name.split_once('.').unwrap_or((name, ""));
    let ok = |s: &str, max: usize| s.len() <= max && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-~!#$%&'()@^`{}".contains(&c));
    if base.is_empty() || !ok(base, 8) || !ok(ext, 3) || name.ends_with('.') {
        return None;
    }
    let mut out = [b' '; 11];
    out[..base.len()].copy_from_slice(base.to_ascii_uppercase().as_bytes());
    out[8..8 + ext.len()].copy_from_slice(ext.to_ascii_uppercase().as_bytes());
    Some(out)
}

/// MS-DOS's own boot sector, kept in its SYS.COM and FORMAT.COM: 512 bytes that start with a short jump, end with
/// 55AA and name its IO.SYS.
fn boot_record(program: &[u8], io: &[u8; 11]) -> Option<Vec<u8>> {
    (0..program.len().saturating_sub(511)).find(|&i| {
        let b = &program[i..i + 512];
        b[0] == 0xeb && b[2] == 0x90 && b[510] == 0x55 && b[511] == 0xaa && b.windows(11).any(|w| w == io)
    }).map(|i| program[i..i + 512].to_vec())
}

/// The MS-DOS on a boot floppy image, when it can start Windows/386's 386 mode (3.1 to 4.0x).
pub fn read_floppy(path: &Path) -> Result<DosFiles, String> {
    let file = path.display().to_string();
    let mut fat = Fat::open(path).ok_or_else(|| t!("{file} isn't a floppy disk image Pogue can read", file))?;
    let root = fat.root();
    let get = |fat: &mut Fat, name: &str| -> Option<Vec<u8>> {
        let e = root.iter().find(|e| !e.dir && e.name.eq_ignore_ascii_case(name))?;
        fat.read(e, 1 << 20)
    };
    let pair = [("IO.SYS", "MSDOS.SYS"), ("IBMBIO.COM", "IBMDOS.COM")].into_iter()
        .find(|(a, b)| root.iter().any(|e| e.name.eq_ignore_ascii_case(a)) && root.iter().any(|e| e.name.eq_ignore_ascii_case(b)));
    let (Some((io, dos)), Some(command)) = (pair, get(&mut fat, "COMMAND.COM")) else {
        return Err(t!("{file} isn't an MS-DOS boot floppy: it has no IO.SYS, MSDOS.SYS and COMMAND.COM", file));
    };
    let (io_data, dos_data) = match (get(&mut fat, io), get(&mut fat, dos)) {
        (Some(a), Some(b)) => (a, b),
        _ => return Err(t!("{file} isn't a floppy disk image Pogue can read", file)),
    };
    let (major, minor) = version_in(&command).or_else(|| version_in(&dos_data)).or_else(|| version_in(&io_data))
        .ok_or_else(|| t!("Pogue can't tell which MS-DOS is on {file}", file))?;
    let version = format!("{major}.{minor:02}");
    if !(major == 3 && minor >= 10 || major == 4) {
        return Err(t!("MS-DOS {version} can't start Windows/386 in 386 mode: it needs MS-DOS 3.1 to 4.01", version));
    }
    let io_raw = raw_name(io).unwrap_or([b' '; 11]);
    let boot = ["SYS.COM", "FORMAT.COM"].iter().find_map(|p| get(&mut fat, p).and_then(|d| boot_record(&d, &io_raw)))
        .or_else(|| {
            let mut b = vec![0u8; 512];
            let mut f = File::open(path).ok()?;
            std::io::Read::read_exact(&mut f, &mut b).ok()?;
            Some(b)
        })
        .ok_or_else(|| t!("{file} isn't a floppy disk image Pogue can read", file))?;
    Ok(DosFiles { version, boot, system: vec![(io.to_string(), io_data), (dos.to_string(), dos_data)], command })
}

/// Whether a Windows 2.x is Windows/386 (WIN386.EXE in its folder), whose options offer its 386 mode.
pub fn is_win386(os: &crate::guestos::OsSettings) -> bool {
    os.version == Some(crate::guestos::OsVersion::Win2) && os.disk.is_dir() && os.install.is_none()
        && Folder(os.disk.clone()).resolve(&[if os.windir.is_empty() { "WINDOWS" } else { &os.windir }, "WIN386.EXE"]).is_some()
}

/// Where an entry's MS-DOS floppy copy and its generated hard disk image are.
pub fn dos_copy(id: &str) -> PathBuf {
    crate::guestsetup::systems_dir().join(id).join("MSDOS.img")
}
pub fn image_path(id: &str) -> PathBuf {
    crate::guestsetup::systems_dir().join(id).join("386.img")
}
/// The list of what an image was made with (manifest), beside it: what a later run copies back.
fn list_path(image: &Path) -> PathBuf {
    image.with_extension("files")
}

/// Takes a floppy for an entry: checks it, keeps a copy of it with the entry.
pub fn choose(id: &str, floppy: &Path) -> Result<DosBoot, String> {
    let files = read_floppy(floppy)?;
    let copy = dos_copy(id);
    if let Some(dir) = copy.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    if std::fs::canonicalize(floppy).ok() != std::fs::canonicalize(&copy).ok() {
        std::fs::copy(floppy, &copy).map_err(|e| format!("{}: {e}", copy.display()))?;
    }
    Ok(DosBoot { disk: copy, version: files.version })
}

/// A file's contents fingerprint (FNV-1a), to tell later whether DOS changed it.
fn fingerprint(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
}

/// A file's time as a DOS folder entry keeps it (local time): (time, date).
fn dos_time(t: std::time::SystemTime) -> (u16, u16) {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as libc::time_t).unwrap_or(0);
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        tm
    };
    let year = (tm.tm_year + 1900 - 1980).clamp(0, 127) as u16;
    ((tm.tm_hour as u16) << 11 | (tm.tm_min as u16) << 5 | tm.tm_sec as u16 / 2,
     year << 9 | ((tm.tm_mon + 1) as u16) << 5 | tm.tm_mday as u16)
}

/// The AUTOEXEC.BAT the image starts with: the folder's own, without a line starting Windows, then WIN386 from its
/// folder, a pause when it couldn't start (its error stays on screen), and the PC switched off.
fn autoexec(own: Option<&[u8]>, windir: &str) -> Vec<u8> {
    let mut out = String::new();
    let text = own.map(|b| String::from_utf8_lossy(b).to_string()).unwrap_or_default();
    for line in text.lines() {
        let l = line.trim().trim_start_matches('@');
        let word = l.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        let word = word.rsplit(['\\', ':']).next().unwrap_or("").to_ascii_uppercase();
        let word = word.trim_end_matches(".COM").trim_end_matches(".EXE").trim_end_matches(".BAT");
        if ["WIN", "WIN86", "WIN386", "EXIT"].contains(&word) || l.is_empty() {
            continue;
        }
        out.push_str(line.trim_end());
        out.push_str("\r\n");
    }
    if !out.to_ascii_uppercase().starts_with("@ECHO OFF") {
        out.insert_str(0, "@ECHO OFF\r\n");
    }
    out.push_str(&format!("CD \\{windir}\r\nWIN386\r\nIF ERRORLEVEL 1 PAUSE\r\nCD \\\r\nC:\\POGUEOFF.COM\r\n"));
    out.into_bytes()
}

/// CONFIG.SYS: the folder's own, with files and buffers enough for Windows; without HMA use (Windows/386 says "High
/// memory area in use").
fn config(own: Option<&[u8]>) -> Vec<u8> {
    let mut out = String::new();
    let text = own.map(|b| String::from_utf8_lossy(b).to_string()).unwrap_or_default();
    let key = |l: &str| l.split('=').next().unwrap_or("").trim().to_ascii_uppercase();
    for line in text.lines().filter(|l| !l.trim().is_empty() && key(l) != "DOS") {
        out.push_str(line.trim_end());
        out.push_str("\r\n");
    }
    if !text.lines().any(|l| key(l) == "FILES") {
        out.push_str("FILES=30\r\n");
    }
    if !text.lines().any(|l| key(l) == "BUFFERS") {
        out.push_str("BUFFERS=20\r\n");
    }
    out.into_bytes()
}

/// A file or folder of the C: folder that goes on the image.
enum Item {
    File { name: [u8; 11], path: PathBuf, rel: String },
    Dir { name: [u8; 11], path: PathBuf, rel: String },
}

/// A folder's files and folders that have DOS names (8.3; others, and links, stay out), sorted, each name once.
fn items(dir: &Path, rel: &str, root: bool) -> Vec<Item> {
    let mut v: Vec<(String, PathBuf, bool)> = std::fs::read_dir(dir).into_iter().flatten().flatten()
        .filter_map(|e| {
            let t = e.file_type().ok()?;
            (t.is_file() || t.is_dir()).then(|| (e.file_name().to_string_lossy().to_string(), e.path(), t.is_dir()))
        }).collect();
    v.sort();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (n, p, dir) in v {
        let Some(name) = raw_name(&n) else { continue };
        let upper = n.to_ascii_uppercase();
        if (root && OWN.contains(&upper.as_str())) || !seen.insert(name) {
            continue;
        }
        let rel = if rel.is_empty() { upper } else { format!("{rel}/{upper}") };
        out.push(if dir { Item::Dir { name, path: p, rel } } else { Item::File { name, path: p, rel } });
    }
    out
}

struct Writer {
    file: File,
    data: u64,
    cluster: u64,
    clusters: u32,
    next: u32,
    fat: Vec<u16>,
    list: Vec<String>,
}

impl Writer {
    /// `size` bytes of clusters in one piece, written with `data` (the rest zeros).
    fn alloc(&mut self, data: &[u8], size: usize) -> Result<u16, String> {
        let n = size.div_ceil(self.cluster as usize) as u32;
        if n == 0 {
            return Ok(0);
        }
        if self.next + n > self.clusters + 2 {
            return Err(t!("Its C: folder doesn't fit on MS-DOS's hard disk").to_string());
        }
        let first = self.next;
        for c in first..first + n {
            self.fat[c as usize] = if c + 1 == first + n { 0xffff } else { (c + 1) as u16 };
        }
        self.next += n;
        self.write(self.data + (first as u64 - 2) * self.cluster, data)?;
        Ok(first as u16)
    }
    fn write(&mut self, at: u64, data: &[u8]) -> Result<(), String> {
        self.file.seek(SeekFrom::Start(at)).and_then(|_| self.file.write_all(data)).map_err(|e| e.to_string())
    }
    fn entry(name: [u8; 11], attr: u8, first: u16, size: u32, when: (u16, u16)) -> [u8; 32] {
        let mut e = [0u8; 32];
        e[..11].copy_from_slice(&name);
        e[11] = attr;
        e[22..24].copy_from_slice(&when.0.to_le_bytes());
        e[24..26].copy_from_slice(&when.1.to_le_bytes());
        e[26..28].copy_from_slice(&first.to_le_bytes());
        e[28..32].copy_from_slice(&size.to_le_bytes());
        e
    }
    /// A file of the folder: its entry, and its fingerprint in the list.
    fn file(&mut self, name: [u8; 11], path: &Path, rel: &str) -> Result<[u8; 32], String> {
        let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if data.len() as u64 > u32::MAX as u64 {
            return Err(t!("Its C: folder doesn't fit on MS-DOS's hard disk").to_string());
        }
        let first = self.alloc(&data, data.len())?;
        let when = std::fs::metadata(path).and_then(|m| m.modified()).map(dos_time).unwrap_or((0, 0x21));
        self.list.push(format!("F {:016x} {rel}", fingerprint(&data)));
        Ok(Writer::entry(name, 0x20, first, data.len() as u32, when))
    }
    /// A folder of the folder, with everything in it: its entry.
    fn dir(&mut self, name: [u8; 11], path: &Path, rel: &str, parent: u16) -> Result<[u8; 32], String> {
        let children = items(path, rel, false);
        let size = (children.len() + 2) * 32;
        let first = self.alloc(&[], size)?;
        let when = std::fs::metadata(path).and_then(|m| m.modified()).map(dos_time).unwrap_or((0, 0x21));
        self.list.push(format!("D {rel}"));
        let mut raw = Vec::with_capacity(size);
        raw.extend(Writer::entry(*b".          ", 0x10, first, 0, when));
        raw.extend(Writer::entry(*b"..         ", 0x10, parent, 0, when));
        for c in children {
            raw.extend(match c {
                Item::File { name, path, rel } => self.file(name, &path, &rel)?,
                Item::Dir { name, path, rel } => self.dir(name, &path, &rel, first)?,
            });
        }
        self.write(self.data + (first as u64 - 2) * self.cluster, &raw)?;
        Ok(Writer::entry(name, 0x10, first, 0, when))
    }
}

/// The size of everything in a folder (bytes, each file rounded up to 4 KB), to size the disk.
fn folder_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| match e.file_type() {
        Ok(t) if t.is_dir() => 4096 + folder_size(&e.path()),
        Ok(t) if t.is_file() => e.metadata().map(|m| m.len().div_ceil(4096) * 4096).unwrap_or(0),
        _ => 0,
    }).sum()
}

/// Makes the hard disk image a Windows/386 boots in 386 mode: `folder` (its C:) with MS-DOS from `dos` on it, `windir`
/// its Windows folder. Writes the list of the folder's files it has beside it (sync_back's).
pub fn build(dos: &DosFiles, folder: &Path, windir: &str, out: &Path) -> Result<(), String> {
    // under 32 MB (MS-DOS 3.30's most, and MS-DOS 4 wants SHARE for more) unless the folder needs more: up to 500 MB
    // for MS-DOS 3.31 and 4
    let need = folder_size(folder) + (8 << 20);
    let cylinders = if need <= 24 << 20 { 64 } else {
        if dos.version.as_str() < "3.31" {
            return Err(t!("Its C: folder doesn't fit on MS-DOS's hard disk").to_string());
        }
        (need * 3 / 2 / (HEADS * SECTORS * 512) + 1).min(1023)
    };
    let total = cylinders * HEADS * SECTORS;
    let start = SECTORS;
    let sectors = total - start;
    let mut per_cluster = 4u64;
    while sectors / per_cluster > 65_000 {
        per_cluster *= 2;
    }
    let root_entries = 512u64;
    let root_sectors = root_entries * 32 / 512;
    let mut fat_sectors = 1u64;
    loop {
        let clusters = (sectors - 1 - 2 * fat_sectors - root_sectors) / per_cluster;
        let need = ((clusters + 2) * 2).div_ceil(512);
        if need <= fat_sectors {
            break;
        }
        fat_sectors = need;
    }
    let clusters = ((sectors - 1 - 2 * fat_sectors - root_sectors) / per_cluster) as u32;

    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let _ = std::fs::remove_file(out);
    let file = File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
    file.set_len(total * 512).map_err(|e| format!("{}: {e}", out.display()))?;
    let part = start * 512;
    let mut w = Writer { file, data: part + (1 + 2 * fat_sectors + root_sectors) * 512, cluster: per_cluster * 512,
                         clusters, next: 2, fat: vec![0; clusters as usize + 2], list: Vec::new() };
    w.fat[0] = 0xfff8;
    w.fat[1] = 0xffff;

    // the MBR: its code, and one active partition (CHS and LBA)
    let mut mbr = vec![0u8; 512];
    mbr[..MBR_CODE.len()].copy_from_slice(MBR_CODE);
    let chs = |lba: u64| {
        let (c, h, s) = (lba / SECTORS / HEADS, lba / SECTORS % HEADS, lba % SECTORS + 1);
        [h as u8, (s as u8) | ((c >> 2) as u8 & 0xc0), c as u8]
    };
    let p = &mut mbr[446..462];
    p[0] = 0x80;
    p[1..4].copy_from_slice(&chs(start));
    p[4] = if sectors < 65536 { 0x04 } else { 0x06 };
    p[5..8].copy_from_slice(&chs(total - 1));
    p[8..12].copy_from_slice(&(start as u32).to_le_bytes());
    p[12..16].copy_from_slice(&(sectors as u32).to_le_bytes());
    mbr[510] = 0x55;
    mbr[511] = 0xaa;
    w.write(0, &mbr)?;

    // the boot sector: MS-DOS's, with this disk's BPB and drive 80h (MS-DOS 3's keeps it at 1FDh, 4's in its extended
    // BPB)
    let mut b = dos.boot.clone();
    b[11..13].copy_from_slice(&512u16.to_le_bytes());
    b[13] = per_cluster as u8;
    b[14..16].copy_from_slice(&1u16.to_le_bytes());
    b[16] = 2;
    b[17..19].copy_from_slice(&(root_entries as u16).to_le_bytes());
    b[19..21].copy_from_slice(&(if sectors < 65536 { sectors as u16 } else { 0 }).to_le_bytes());
    b[21] = 0xf8;
    b[22..24].copy_from_slice(&(fat_sectors as u16).to_le_bytes());
    b[24..26].copy_from_slice(&(SECTORS as u16).to_le_bytes());
    b[26..28].copy_from_slice(&(HEADS as u16).to_le_bytes());
    b[28..32].copy_from_slice(&(start as u32).to_le_bytes());
    b[32..36].copy_from_slice(&(if sectors < 65536 { 0 } else { sectors as u32 }).to_le_bytes());
    if b[0x26] == 0x29 {
        b[0x24] = 0x80;
        b[0x36..0x3e].copy_from_slice(b"FAT16   ");
    } else {
        b[0x1fd] = 0x80;
    }
    w.write(part, &b)?;

    // the root folder: MS-DOS's files first, IO.SYS in the first clusters, then the folder's
    let now = dos_time(std::time::SystemTime::now());
    let mut root: Vec<[u8; 32]> = Vec::new();
    for (name, data) in &dos.system {
        let first = w.alloc(data, data.len())?;
        root.push(Writer::entry(raw_name(name).unwrap_or([b' '; 11]), 0x07, first, data.len() as u32, now));
    }
    let resolve = |name: &str| Folder(folder.to_path_buf()).resolve(&[name]).filter(|p| p.is_file()).and_then(|p| std::fs::read(p).ok());
    let windir = windir.to_ascii_uppercase();
    for (name, data) in [("COMMAND.COM", dos.command.clone()), ("CONFIG.SYS", config(resolve("CONFIG.SYS").as_deref())),
                         ("AUTOEXEC.BAT", autoexec(resolve("AUTOEXEC.BAT").as_deref(), &windir)), ("POGUEOFF.COM", POWER_OFF.to_vec())] {
        let first = w.alloc(&data, data.len())?;
        root.push(Writer::entry(raw_name(name).unwrap_or([b' '; 11]), 0x20, first, data.len() as u32, now));
    }
    for item in items(folder, "", true) {
        root.push(match item {
            Item::File { name, path, rel } => w.file(name, &path, &rel)?,
            Item::Dir { name, path, rel } => w.dir(name, &path, &rel, 0)?,
        });
    }
    if root.len() as u64 > root_entries {
        return Err(t!("Its C: folder has more files and folders at its top than MS-DOS takes (512 at most)").to_string());
    }
    let raw: Vec<u8> = root.concat();
    w.write(part + (1 + 2 * fat_sectors) * 512, &raw)?;
    let fat: Vec<u8> = w.fat.iter().flat_map(|v| v.to_le_bytes()).collect();
    for copy in 0..2 {
        w.write(part + (1 + copy * fat_sectors) * 512, &fat)?;
    }
    w.file.flush().map_err(|e| e.to_string())?;
    let mut list = w.list.join("\n");
    list.push('\n');
    crate::util::write_atomic(&list_path(out), list.as_bytes()).map_err(|e| e.to_string())
}

/// The deepest folder copied back (DOS's paths are too short for half as many).
const DEEPEST: usize = 32;

/// Copies back into the folder what DOS changed on an image `build` made: files it added or changed (a file also
/// changed in the folder meanwhile is still taken from the image: it was Windows'), files and empty folders it
/// deleted (only those the image was made with, and only when unchanged in the folder). The image and its list are
/// deleted once done. What was done, for the log (English).
pub fn sync_back(image: &Path, folder: &Path) -> Result<Vec<String>, String> {
    let list = std::fs::read_to_string(list_path(image)).map_err(|e| format!("{}: {e}", list_path(image).display()))?;
    let mut files: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut dirs: Vec<String> = Vec::new();
    for l in list.lines() {
        if let Some(rest) = l.strip_prefix("F ") {
            if let Some((h, rel)) = rest.split_once(' ') {
                files.insert(rel.to_string(), u64::from_str_radix(h, 16).unwrap_or(0));
            }
        } else if let Some(rel) = l.strip_prefix("D ") {
            dirs.push(rel.to_string());
        }
    }
    let mut fat = Fat::open(image).ok_or_else(|| t!("{file} isn't a hard disk image Pogue can read", file = image.display()))?;
    let mut out = Vec::new();
    let mut seen_files = std::collections::HashSet::new();
    let mut seen_dirs = std::collections::HashSet::new();
    // a depth-first walk of the image, Pogue's own root files left out. A damaged image may lead back into a folder
    // or go on for ever: such folders aren't walked, and nothing in them counts as deleted
    let mut walked = std::collections::HashSet::from([0]);
    let mut skipped: Vec<String> = Vec::new();
    let mut stack: Vec<(Option<Entry>, String)> = vec![(None, String::new())];
    while let Some((dir, rel)) = stack.pop() {
        let entries = match &dir { None => fat.root(), Some(d) => fat.list(d) };
        for e in entries {
            let name = e.name.to_ascii_uppercase();
            // (never out of the folder)
            if name == "." || name == ".." || name.contains(['/', '\\']) {
                continue;
            }
            if rel.is_empty() && OWN.contains(&name.as_str()) {
                continue;
            }
            let path = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let parts: Vec<&str> = path.split('/').collect();
            let target = Folder(folder.to_path_buf()).resolve(&parts).unwrap_or_else(|| {
                // a new one: in its folder as found, under its DOS name
                let parent = Folder(folder.to_path_buf()).resolve(&parts[..parts.len() - 1]).unwrap_or_else(|| folder.join(parts[..parts.len() - 1].join("/")));
                parent.join(&name)
            });
            if e.dir {
                seen_dirs.insert(path.clone());
                if !target.is_dir() {
                    std::fs::create_dir_all(&target).map_err(|err| format!("{}: {err}", target.display()))?;
                    out.push(format!("new folder {path}"));
                }
                if path.split('/').count() <= DEEPEST && walked.insert(e.first()) {
                    stack.push((Some(e), path));
                } else {
                    skipped.push(format!("{path}/"));
                }
                continue;
            }
            seen_files.insert(path.clone());
            let data = fat.read(&e, u32::MAX as u64).ok_or_else(|| t!("{file} couldn't be read from {image}", file = path, image = image.display()))?;
            let print = fingerprint(&data);
            if files.get(&path) == Some(&print) {
                continue;
            }
            if std::fs::read(&target).ok().is_some_and(|d| d == data) {
                continue;
            }
            crate::util::write_atomic(&target, &data).map_err(|err| format!("{}: {err}", target.display()))?;
            out.push(format!("{} {path}", if files.contains_key(&path) { "changed" } else { "new" }));
        }
    }
    let unknown = |path: &str| skipped.iter().any(|s| path.starts_with(s.as_str()));
    for (path, print) in &files {
        if seen_files.contains(path) || unknown(path) {
            continue;
        }
        let parts: Vec<&str> = path.split('/').collect();
        if let Some(p) = Folder(folder.to_path_buf()).resolve(&parts) {
            if std::fs::read(&p).ok().is_some_and(|d| fingerprint(&d) == *print) && std::fs::remove_file(&p).is_ok() {
                out.push(format!("deleted {path}"));
            }
        }
    }
    dirs.sort_by_key(|d| std::cmp::Reverse(d.len()));
    for path in dirs.iter().filter(|d| !seen_dirs.contains(*d) && !unknown(d)) {
        let parts: Vec<&str> = path.split('/').collect();
        if let Some(p) = Folder(folder.to_path_buf()).resolve(&parts) {
            if std::fs::remove_dir(&p).is_ok() {
                out.push(format!("deleted folder {path}"));
            }
        }
    }
    let _ = std::fs::remove_file(image);
    let _ = std::fs::remove_file(list_path(image));
    Ok(out)
}

/// Before a Windows/386 starts in 386 mode: what a run that ended without copying back left on its image is copied
/// back first (Pogue stopped meanwhile), then its image is made. The image to boot, and lines for the log.
pub fn prepare(id: &str, os: &crate::guestos::OsSettings, dos: &DosBoot) -> Result<(PathBuf, Vec<String>), String> {
    let image = image_path(id);
    let mut log = Vec::new();
    if image.is_file() && list_path(&image).is_file() {
        match sync_back(&image, &os.disk) {
            Ok(done) => log.extend(done.into_iter().map(|d| format!("from the last run: {d}"))),
            Err(e) => return Err(t!("What Windows changed in its last run couldn't be copied back into its C: folder: {e}", e)),
        }
    }
    let files = read_floppy(&dos.disk)?;
    build(&files, &os.disk, if os.windir.is_empty() { "WINDOWS" } else { &os.windir }, &image)?;
    log.push(format!("booting MS-DOS {} from {}", files.version, image.display()));
    Ok((image, log))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disc::fat::testimg;

    fn temp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("pogue-test-dosboot-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        let _ = std::fs::remove_file(&p);
        p
    }

    /// A floppy with a made-up MS-DOS of this version, its SYS.COM holding a boot record.
    fn floppy(version: &str) -> Vec<u8> {
        let mut record = vec![0u8; 512];
        record[0] = 0xeb;
        record[1] = 0x34;
        record[2] = 0x90;
        record[3..11].copy_from_slice(b"MSDOS3.3");
        record[0x1d0..0x1db].copy_from_slice(b"IO      SYS");
        record[510] = 0x55;
        record[511] = 0xaa;
        let mut sys = b"SYS program ".to_vec();
        sys.extend(&record);
        let command = format!("Microsoft(R) MS-DOS(R)  Version {version}\r\n");
        testimg::build(&[("IO.SYS", &vec![1u8; 3000]), ("MSDOS.SYS", &vec![2u8; 5000]), ("COMMAND.COM", command.as_bytes()),
                         ("SYS.COM", &sys)], false, false)
    }

    #[test]
    fn reads_dos_floppies() {
        let p = temp("floppy330.img");
        std::fs::write(&p, floppy("3.30")).unwrap();
        let d = read_floppy(&p).unwrap();
        assert_eq!(d.version, "3.30");
        assert_eq!(&d.boot[3..11], b"MSDOS3.3");
        assert_eq!(d.system[0].0, "IO.SYS");
        std::fs::write(&p, floppy("6.22")).unwrap();
        assert!(read_floppy(&p).is_err());
        std::fs::write(&p, testimg::build(&[("COMMAND.COM", b"Version 3.30")], false, false)).unwrap();
        assert!(read_floppy(&p).is_err());
        let _ = std::fs::remove_file(&p);
        assert_eq!(version_in(b"x MS DOS Version 4.00 y Version 4.01 z"), Some((4, 1)));
    }

    /// Real MS-DOS floppies (POGUE_TEST_DOS=<folder of .img files>): each one's version, or why it can't be used.
    #[test]
    #[ignore]
    fn real_floppies() {
        let Ok(dir) = std::env::var("POGUE_TEST_DOS") else { return };
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            match read_floppy(&p) {
                Ok(d) => println!("{}: MS-DOS {} ({} {}), boot record {:?}", p.display(), d.version, d.system[0].0, d.system[1].0,
                                  String::from_utf8_lossy(&d.boot[3..11])),
                Err(e) => println!("{}: {e}", p.display()),
            }
        }
    }

    #[test]
    fn autoexec_and_config() {
        let a = String::from_utf8(autoexec(Some(b"PATH C:\\;C:\\WIN386\r\nC:\\WIN386\\WIN86.COM\r\nwin\r\n"), "WIN386")).unwrap();
        assert_eq!(a, "@ECHO OFF\r\nPATH C:\\;C:\\WIN386\r\nCD \\WIN386\r\nWIN386\r\nIF ERRORLEVEL 1 PAUSE\r\nCD \\\r\nC:\\POGUEOFF.COM\r\n");
        let c = String::from_utf8(config(Some(b"DOS=HIGH\r\nFILES=40\r\nDEVICE=C:\\WIN386\\HIMEM.SYS\r\n"))).unwrap();
        assert_eq!(c, "FILES=40\r\nDEVICE=C:\\WIN386\\HIMEM.SYS\r\nBUFFERS=20\r\n");
    }

    #[test]
    fn builds_and_copies_back() {
        let fl = temp("floppy.img");
        std::fs::write(&fl, floppy("3.30")).unwrap();
        let dos = read_floppy(&fl).unwrap();
        let c = temp("C");
        std::fs::create_dir_all(c.join("WIN386/PIF")).unwrap();
        let big: Vec<u8> = (0..20000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(c.join("WIN386/WIN386.EXE"), &big).unwrap();
        std::fs::write(c.join("WIN386/WIN.INI"), b"[windows]\r\n").unwrap();
        std::fs::write(c.join("WIN386/OLD.TXT"), b"old").unwrap();
        std::fs::write(c.join("WIN386/PIF/A.PIF"), b"pif").unwrap();
        std::fs::write(c.join("AUTOEXEC.BAT"), b"PATH C:\\WIN386\r\n").unwrap();
        std::fs::write(c.join("long file name.txt"), b"not DOS").unwrap();
        let img = temp("386.img");
        build(&dos, &c, "WIN386", &img).unwrap();

        // what MS-DOS's boot sector needs: IO.SYS then MSDOS.SYS first, IO.SYS from the first cluster on
        let raw = std::fs::read(&img).unwrap();
        assert_eq!(&raw[510..512], &[0x55, 0xaa]);
        assert_eq!(raw[446], 0x80);
        assert_eq!(raw[450], 0x04);
        let boot = &raw[63 * 512..64 * 512];
        assert_eq!(&boot[3..11], b"MSDOS3.3");
        assert_eq!(boot[0x1fd], 0x80);
        let mut f = Fat::open(&img).unwrap();
        let root = f.root();
        assert_eq!(root[0].name, "IO.SYS");
        assert_eq!(root[1].name, "MSDOS.SYS");
        let at = 63 * 512 + (1 + 2 * u16::from_le_bytes([boot[22], boot[23]]) as usize) * 512;
        assert_eq!(u16::from_le_bytes([raw[at + 26], raw[at + 27]]), 2);
        assert!(root.iter().any(|e| e.name == "POGUEOFF.COM"));
        assert!(!root.iter().any(|e| e.name.starts_with("LONG")));
        let e = f.find(&["WIN386", "WIN386.EXE"]).unwrap();
        assert_eq!(f.read(&e, 1 << 20).unwrap(), big);
        let e = f.find(&["AUTOEXEC.BAT"]).unwrap();
        let text = String::from_utf8(f.read(&e, 4096).unwrap()).unwrap();
        assert!(text.contains("PATH C:\\WIN386\r\nCD \\WIN386\r\nWIN386\r\n"));
        drop(f);

        // DOS changes a file, adds one, deletes one
        let mut f = Fat::open_rw(&img).unwrap();
        f.write_file(&["WIN386", "WIN.INI"], b"[windows]\r\nload=clock\r\n").unwrap();
        f.write_file(&["WIN386", "NEW.TXT"], b"new").unwrap();
        f.write_file(&["AUTOEXEC.BAT"], b"changed").unwrap();
        drop(f);
        delete_on_image(&img, &["WIN386", "OLD.TXT"]);
        let done = sync_back(&img, &c).unwrap();
        assert_eq!(std::fs::read(c.join("WIN386/WIN.INI")).unwrap(), b"[windows]\r\nload=clock\r\n");
        assert_eq!(std::fs::read(c.join("WIN386/NEW.TXT")).unwrap(), b"new");
        assert!(!c.join("WIN386/OLD.TXT").exists());
        assert_eq!(std::fs::read(c.join("AUTOEXEC.BAT")).unwrap(), b"PATH C:\\WIN386\r\n");
        assert_eq!(std::fs::read(c.join("WIN386/WIN386.EXE")).unwrap(), big);
        assert!(c.join("long file name.txt").exists());
        assert_eq!(done.len(), 3, "{done:?}");
        assert!(!img.exists());
        let _ = std::fs::remove_dir_all(&c);
        let _ = std::fs::remove_file(&fl);
    }

    /// A folder that is the one above it, and a name that would lead out of the folder.
    #[test]
    fn copies_back_from_a_damaged_image() {
        let img = temp("damaged.img");
        let c = temp("damaged-C");
        std::fs::create_dir_all(c.join("SUB/DEEP")).unwrap();
        std::fs::write(c.join("SUB/DEEP/KEPT.TXT"), b"kept").unwrap();
        let mut raw = testimg::build(&[("SUB/DEEP/KEPT.TXT", b"x"), ("SUB/A.TXT", b"a")], false, true);
        let find = |raw: &[u8], name: &[u8; 11]| raw.windows(11).position(|w| w == name).unwrap();
        // DEEP is SUB again
        let (sub, deep) = (find(&raw, b"SUB        "), find(&raw, b"DEEP       "));
        let first = [raw[sub + 26], raw[sub + 27]];
        raw[deep + 26..deep + 28].copy_from_slice(&first);
        // A.TXT's name becomes ".."
        let a = find(&raw, b"A       TXT");
        raw[a..a + 11].copy_from_slice(b"        .  ");
        std::fs::write(&img, raw).unwrap();
        let print = fingerprint(b"kept");
        std::fs::write(list_path(&img), format!("D SUB\nD SUB/DEEP\nF {print:x} SUB/DEEP/KEPT.TXT\n")).unwrap();
        let done = sync_back(&img, &c).unwrap();
        // nothing of the folder that couldn't be walked is taken for deleted
        assert!(done.is_empty(), "{done:?}");
        assert!(c.join("SUB/DEEP/KEPT.TXT").exists());
        let _ = std::fs::remove_dir_all(&c);
    }

    /// Marks a file deleted on a FAT16 image, as DOS does (its entry's first byte E5h; its clusters stay, unused).
    fn delete_on_image(img: &Path, path: &[&str]) {
        let mut raw = std::fs::read(img).unwrap();
        let mut name = [b' '; 11];
        let (b, x) = path.last().unwrap().split_once('.').unwrap();
        name[..b.len()].copy_from_slice(b.as_bytes());
        name[8..8 + x.len()].copy_from_slice(x.as_bytes());
        let at = raw.windows(11).position(|w| w == name).unwrap();
        raw[at] = 0xe5;
        std::fs::write(img, raw).unwrap();
    }
}
