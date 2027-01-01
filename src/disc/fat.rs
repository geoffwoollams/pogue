//! A FAT12, FAT16 or FAT32 file system in a hard disk image (its first FAT partition, or a disk without a partition
//! table): enough to find files and folders by their 8.3 names and read small files, to tell which Windows an image
//! holds (guestos.rs), and, opened for writing (`open_rw`), to rewrite a small file or add one to an existing folder
//! (the tuning of a Windows' MSDOS.SYS and INI files, guestos.rs). Nothing else is ever changed: no folder is made
//! or grows, and a file's clusters are only ever taken from free ones or given back.
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

/// The partition types of FAT file systems (hidden ones too), in an MBR's partition table.
const FAT_TYPES: &[u8] = &[0x01, 0x04, 0x06, 0x0b, 0x0c, 0x0e, 0x11, 0x14, 0x16, 0x1b, 0x1c, 0x1e];

pub struct Fat {
    file: File,
    /// Where the file system starts in the image.
    base: u64,
    sector: u64,
    cluster: u64,
    fat_start: u64,
    data_start: u64,
    bits: u8,
    clusters: u32,
    /// The FATs: how many, and each one's size in bytes.
    fats: u64,
    fat_bytes: u64,
    /// FAT32's FSInfo sector, where the free cluster count is kept.
    fsinfo: Option<u64>,
    /// FAT12 and FAT16: the root folder's place and number of entries; FAT32: its first cluster.
    root_start: u64,
    root_entries: u64,
    root_cluster: u32,
}

/// A file or folder in a folder.
#[derive(Debug, Clone)]
pub struct Entry {
    /// Its 8.3 name, as stored ("KERNEL32.DLL", "WINDOWS").
    pub name: String,
    pub dir: bool,
    pub size: u64,
    first: u32,
    /// Where its 32-byte entry is in the image.
    at: u64,
}

impl Entry {
    /// Its first cluster: which folder it is, whatever it is called.
    pub fn first(&self) -> u32 {
        self.first
    }
}

/// The letters DOS has beyond ASCII (code page 437).
const LETTERS: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";

fn letter(c: u8) -> char {
    if c < 0x80 { c as char } else { LETTERS.chars().nth(c as usize - 0x80).unwrap_or('?') }
}

fn le16(b: &[u8], at: usize) -> u64 {
    u16::from_le_bytes([b[at], b[at + 1]]) as u64
}
fn le32(b: &[u8], at: usize) -> u64 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as u64
}

impl Fat {
    /// The FAT file system of a hard disk image: its active FAT partition (else its first), or the whole image when
    /// it has no partition table (a floppy's, or a partition's own image). None when there's none.
    pub fn open(path: &Path) -> Option<Fat> {
        Fat::open_file(File::open(path).ok()?)
    }

    /// The same, opened for writing (write_file).
    pub fn open_rw(path: &Path) -> Option<Fat> {
        Fat::open_file(OpenOptions::new().read(true).write(true).open(path).ok()?)
    }

    fn open_file(mut file: File) -> Option<Fat> {
        let mut mbr = [0u8; 512];
        file.read_exact(&mut mbr).ok()?;
        if mbr[510] != 0x55 || mbr[511] != 0xaa {
            return None;
        }
        let mut parts: Vec<(bool, u64)> = (0..4).map(|i| &mbr[446 + 16 * i..462 + 16 * i])
            .filter(|p| FAT_TYPES.contains(&p[4]) && le32(p, 8) > 0)
            .map(|p| (p[0] != 0x80, le32(p, 8) * 512))
            .collect();
        parts.sort();
        for (_, base) in parts {
            if let Some(f) = Fat::at(&mut file, base) {
                return Some(Fat { file, ..f });
            }
        }
        Fat::at(&mut file, 0).map(|f| Fat { file, ..f })
    }

    /// The file system whose boot sector is at `base`, when it has a FAT one.
    fn at(file: &mut File, base: u64) -> Option<Fat> {
        let mut b = [0u8; 512];
        file.seek(SeekFrom::Start(base)).ok()?;
        file.read_exact(&mut b).ok()?;
        let (sector, per_cluster, reserved, fats) = (le16(&b, 11), b[13] as u64, le16(&b, 14), b[16] as u64);
        if ![512, 1024, 2048, 4096].contains(&sector) || per_cluster == 0 || !per_cluster.is_power_of_two() || reserved == 0
            || !(1..=2).contains(&fats) || !matches!(b[0], 0xeb | 0xe9) {
            return None;
        }
        let root_entries = le16(&b, 17);
        let total = match le16(&b, 19) { 0 => le32(&b, 32), n => n };
        let fat_size = match le16(&b, 22) { 0 => le32(&b, 36), n => n };
        if total == 0 || fat_size == 0 {
            return None;
        }
        let root_sectors = (root_entries * 32).div_ceil(sector);
        let data = reserved + fats * fat_size + root_sectors;
        if data >= total {
            return None;
        }
        let clusters = ((total - data) / per_cluster) as u32;
        let bits = if clusters < 4085 { 12 } else if clusters < 65525 { 16 } else { 32 };
        // a FAT32 file system has no fixed root folder; FAT12 and FAT16 have one
        if (bits == 32) != (root_entries == 0) {
            return None;
        }
        // (one that says it is larger than its file has nothing there)
        let has = file.metadata().map_or(0, |m| m.len()) / (sector * per_cluster);
        let clusters = clusters.min(has.min(u32::MAX as u64) as u32);
        Some(Fat {
            file: file.try_clone().ok()?,
            base,
            sector,
            cluster: sector * per_cluster,
            fat_start: base + reserved * sector,
            data_start: base + data * sector,
            bits,
            clusters,
            fats,
            fat_bytes: fat_size * sector,
            fsinfo: if bits == 32 { Some(le16(&b, 48)).filter(|s| *s > 0 && *s < reserved).map(|s| base + s * sector) } else { None },
            root_start: base + (reserved + fats * fat_size) * sector,
            root_entries,
            root_cluster: if bits == 32 { le32(&b, 44) as u32 } else { 0 },
        })
    }

    fn read_at(&mut self, at: u64, len: usize) -> Option<Vec<u8>> {
        let mut v = vec![0u8; len];
        self.file.seek(SeekFrom::Start(at)).ok()?;
        self.file.read_exact(&mut v).ok()?;
        Some(v)
    }

    /// The cluster after `c` in its chain, None at its end.
    fn next(&mut self, c: u32) -> Option<u32> {
        self.step(c).flatten()
    }

    /// The same, None where the chain is damaged: it goes on to a cluster that isn't used or isn't there.
    fn step(&mut self, c: u32) -> Option<Option<u32>> {
        let (at, mask, end) = match self.bits {
            12 => (c as u64 * 3 / 2, 0xfff, 0xff8),
            16 => (c as u64 * 2, 0xffff, 0xfff8),
            _ => (c as u64 * 4, 0x0fff_ffff, 0x0fff_fff8),
        };
        let b = self.read_at(self.fat_start + at, 4)?;
        let mut v = le32(&b, 0) as u32;
        if self.bits == 12 {
            v = if c & 1 == 1 { (v & 0xffff) >> 4 } else { v & 0xfff };
        }
        let v = v & mask;
        if v >= end { Some(None) } else { (v >= 2 && v < self.clusters + 2).then_some(Some(v)) }
    }

    /// A chain's contents, at most `max` bytes.
    fn read_chain(&mut self, first: u32, max: u64) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut c = Some(first).filter(|c| *c >= 2);
        while let Some(cl) = c {
            if out.len() as u64 >= max {
                break;
            }
            let at = self.data_start + (cl as u64 - 2) * self.cluster;
            out.extend(self.read_at(at, self.cluster as usize)?);
            c = self.next(cl);
        }
        out.truncate(max as usize);
        Some(out)
    }

    /// A folder's raw entries and where each is in the image: the fixed root folder (first 0, FAT12 and FAT16) or a
    /// chain's.
    fn dir_raw(&mut self, first: u32) -> Option<(Vec<u8>, Vec<u64>)> {
        if first == 0 && self.bits != 32 {
            let (at, len) = (self.root_start, self.root_entries as usize * 32);
            return Some((self.read_at(at, len)?, (0..self.root_entries).map(|i| at + i * 32).collect()));
        }
        let first = if first == 0 { self.root_cluster } else { first };
        let (mut raw, mut at) = (Vec::new(), Vec::new());
        for cl in self.chain(first) {
            let start = self.data_start + (cl as u64 - 2) * self.cluster;
            raw.extend(self.read_at(start, self.cluster as usize)?);
            at.extend((0..self.cluster / 32).map(|i| start + i * 32));
            if raw.len() >= 4 << 20 {
                break;
            }
        }
        Some((raw, at))
    }

    /// A chain's clusters, each once and at most as many as the file system has: a loop ends it.
    fn chain(&mut self, first: u32) -> Vec<u32> {
        let (mut out, mut seen) = (Vec::new(), std::collections::HashSet::new());
        let mut c = Some(first).filter(|c| *c >= 2 && *c < self.clusters + 2);
        while let Some(cl) = c {
            if out.len() as u32 >= self.clusters || !seen.insert(cl) {
                break;
            }
            out.push(cl);
            c = self.next(cl);
        }
        out
    }

    fn parse_dir(raw: &[u8], at: &[u64]) -> Vec<Entry> {
        let mut out = Vec::new();
        for (i, e) in raw.chunks_exact(32).enumerate() {
            match e[0] {
                0 => break,
                0xe5 => continue,
                _ => {}
            }
            let attr = e[11];
            // long names' parts, and the volume's label
            if attr & 0x0f == 0x0f || attr & 0x08 != 0 {
                continue;
            }
            let base: String = e[0..8].iter().map(|&c| letter(c)).collect::<String>().trim_end().to_string();
            let ext: String = e[8..11].iter().map(|&c| letter(c)).collect::<String>().trim_end().to_string();
            if base == "." || base == ".." {
                continue;
            }
            let name = if ext.is_empty() { base } else { format!("{base}.{ext}") };
            // (DOS has no such names, and one of only dots would be a folder or the one above)
            if name.trim_matches(['.', ' ']).is_empty() || name.contains(['/', '\\', '\0']) {
                continue;
            }
            let first = ((le16(e, 20) << 16) | le16(e, 26)) as u32;
            out.push(Entry { name, dir: attr & 0x10 != 0, size: le32(e, 28), first, at: at.get(i).copied().unwrap_or(0) });
        }
        out
    }

    /// The root folder's entries.
    pub fn root(&mut self) -> Vec<Entry> {
        self.dir_raw(0).map(|(r, at)| Fat::parse_dir(&r, &at)).unwrap_or_default()
    }

    /// A folder's entries.
    pub fn list(&mut self, dir: &Entry) -> Vec<Entry> {
        if !dir.dir {
            return Vec::new();
        }
        if dir.first == 0 {
            return self.root();
        }
        self.dir_raw(dir.first).map(|(r, at)| Fat::parse_dir(&r, &at)).unwrap_or_default()
    }

    /// The entries of a folder (None: the root folder), when all of it can be read.
    pub fn whole_list(&mut self, dir: Option<&Entry>) -> Option<Vec<Entry>> {
        let first = match dir {
            Some(d) if !d.dir || d.first == 0 => return None,
            Some(d) => d.first,
            None if self.bits != 32 => return self.dir_raw(0).map(|(r, at)| Fat::parse_dir(&r, &at)),
            None => self.root_cluster,
        };
        let mut left = 4 << 20;
        let mut c = Some(first).filter(|c| *c >= 2 && *c < self.clusters + 2)?;
        while let Some(next) = self.step(c)? {
            left = u64::checked_sub(left, self.cluster)?;
            c = next;
        }
        self.dir_raw(first).map(|(r, at)| Fat::parse_dir(&r, &at))
    }

    /// Copy a file's contents, bit by bit: None if not all of it can be read. `stop` is asked in between.
    pub fn copy(&mut self, e: &Entry, out: &mut dyn Write, stop: &dyn Fn() -> bool) -> Option<std::io::Result<()>> {
        let (mut left, mut c) = (e.size, Some(e.first));
        while left > 0 && !stop() {
            let cl = c.filter(|c| *c >= 2 && *c < self.clusters + 2)?;
            let n = left.min(self.cluster);
            let part = self.read_at(self.data_start + (cl as u64 - 2) * self.cluster, n as usize)?;
            if let Err(e) = out.write_all(&part) {
                return Some(Err(e));
            }
            left -= n;
            c = if left > 0 { self.step(cl)? } else { None };
        }
        Some(Ok(()))
    }

    /// A file or folder by its path from the root, each name compared without regard to case.
    pub fn find(&mut self, path: &[&str]) -> Option<Entry> {
        let mut entries = self.root();
        let mut found = None;
        for (i, part) in path.iter().enumerate() {
            let e = entries.into_iter().find(|e| e.name.eq_ignore_ascii_case(part))?;
            if i + 1 < path.len() {
                entries = self.list(&e);
            } else {
                found = Some(e);
                break;
            }
            found = None;
        }
        found
    }

    /// A file's contents, when it is no bigger than `max` bytes.
    pub fn read(&mut self, e: &Entry, max: u64) -> Option<Vec<u8>> {
        if e.dir || e.size > max || e.size > self.clusters as u64 * self.cluster {
            return None;
        }
        let mut v = self.read_chain(e.first, e.size)?;
        v.truncate(e.size as usize);
        (v.len() as u64 == e.size).then_some(v)
    }

    fn write_at(&mut self, at: u64, data: &[u8]) -> Result<(), String> {
        self.file.seek(SeekFrom::Start(at)).and_then(|_| self.file.write_all(data)).map_err(|e| e.to_string())
    }

    /// Sets cluster `c`'s FAT entry to `v` in every FAT.
    fn set_next(&mut self, c: u32, v: u32) -> Result<(), String> {
        for copy in 0..self.fats {
            let fat = self.fat_start + copy * self.fat_bytes;
            match self.bits {
                12 => {
                    let at = fat + c as u64 * 3 / 2;
                    let b = self.read_at(at, 2).ok_or("can't read the FAT")?;
                    let v = (v & 0xfff) as u16;
                    let w = if c & 1 == 1 { (u16::from_le_bytes([b[0], b[1]]) & 0x000f) | (v << 4) }
                            else { (u16::from_le_bytes([b[0], b[1]]) & 0xf000) | v };
                    self.write_at(at, &w.to_le_bytes())?;
                }
                16 => self.write_at(fat + c as u64 * 2, &(v as u16).to_le_bytes())?,
                _ => {
                    // FAT32's top four bits are kept
                    let at = fat + c as u64 * 4;
                    let old = le32(&self.read_at(at, 4).ok_or("can't read the FAT")?, 0) as u32;
                    self.write_at(at, &((old & 0xf000_0000) | (v & 0x0fff_ffff)).to_le_bytes())?;
                }
            }
        }
        Ok(())
    }

    /// Whether cluster `c` is free (0 in the first FAT).
    fn is_free(&mut self, c: u32) -> bool {
        let at = match self.bits { 12 => c as u64 * 3 / 2, 16 => c as u64 * 2, _ => c as u64 * 4 };
        let Some(b) = self.read_at(self.fat_start + at, 4) else { return false };
        let v = le32(&b, 0) as u32;
        match self.bits {
            12 => (if c & 1 == 1 { (v & 0xffff) >> 4 } else { v & 0xfff }) == 0,
            16 => v & 0xffff == 0,
            _ => v & 0x0fff_ffff == 0,
        }
    }

    fn end_mark(&self) -> u32 {
        match self.bits { 12 => 0xfff, 16 => 0xffff, _ => 0x0fff_ffff }
    }

    /// `n` free clusters, the first ones found.
    fn free_clusters(&mut self, n: usize) -> Result<Vec<u32>, String> {
        let mut out = Vec::new();
        let mut c = 2;
        while out.len() < n && c < self.clusters + 2 {
            if self.is_free(c) {
                out.push(c);
            }
            c += 1;
        }
        if out.len() < n {
            return Err("the disk is full".into());
        }
        Ok(out)
    }

    /// Writes a file of at most a few megabytes: an existing one's contents are replaced (its entry, attributes and
    /// all, kept; clusters it needs more of taken from free ones, those it no longer needs freed), a new one is
    /// added to its folder, which must exist and have a free entry (folders never grow). Its date becomes now.
    pub fn write_file(&mut self, path: &[&str], data: &[u8]) -> Result<(), String> {
        if data.len() > 8 << 20 {
            return Err("too big".into());
        }
        let (name, dirs) = path.split_last().ok_or("no name")?;
        let parent = if dirs.is_empty() { 0 } else {
            let d = self.find(dirs).filter(|d| d.dir).ok_or_else(|| t!("There's no folder {folder} on the disk", folder = dirs.join("\\")).to_string())?;
            d.first
        };
        let raw_name = short_name(name).ok_or_else(|| t!("{name} isn't a DOS file name (8.3)", name = name).to_string())?;
        let (raw, at) = self.dir_raw(parent).ok_or("can't read the folder")?;
        let existing = Fat::parse_dir(&raw, &at).into_iter().find(|e| e.name.eq_ignore_ascii_case(name));
        if existing.as_ref().is_some_and(|e| e.dir) {
            return Err(t!("{name} is a folder", name = name).to_string());
        }
        // the entry: the existing one, else a free slot (deleted, or the end of the folder when another slot follows
        // it or the folder ends there)
        let (entry_at, mut entry) = match &existing {
            Some(e) => (e.at, self.read_at(e.at, 32).ok_or("can't read the folder")?),
            None => {
                let mut slot = None;
                for (i, e) in raw.chunks_exact(32).enumerate() {
                    if e[0] == 0xe5 || e[0] == 0 {
                        slot = Some(i);
                        break;
                    }
                }
                let i = slot.ok_or("the folder is full")?;
                let mut e = vec![0u8; 32];
                e[0..11].copy_from_slice(&raw_name);
                e[11] = 0x20;
                (at[i], e)
            }
        };
        // its clusters
        let old: Vec<u32> = existing.as_ref().map(|e| self.chain(e.first)).unwrap_or_default();
        let need = (data.len() as u64).div_ceil(self.cluster) as usize;
        let mut chain: Vec<u32> = old.iter().copied().take(need).collect();
        if chain.len() < need {
            chain.extend(self.free_clusters(need - chain.len())?);
        }
        for (i, c) in chain.iter().enumerate() {
            let next = chain.get(i + 1).copied().unwrap_or(self.end_mark());
            self.set_next(*c, next)?;
            let start = (i as u64 * self.cluster) as usize;
            let mut block = data[start..(start + self.cluster as usize).min(data.len())].to_vec();
            block.resize(self.cluster as usize, 0);
            self.write_at(self.data_start + (*c as u64 - 2) * self.cluster, &block)?;
        }
        for c in old.iter().skip(need) {
            self.set_next(*c, 0)?;
        }
        let first = chain.first().copied().unwrap_or(0);
        entry[20..22].copy_from_slice(&((first >> 16) as u16).to_le_bytes());
        entry[26..28].copy_from_slice(&(first as u16).to_le_bytes());
        entry[28..32].copy_from_slice(&(data.len() as u32).to_le_bytes());
        let (date, time) = dos_now();
        entry[22..24].copy_from_slice(&time.to_le_bytes());
        entry[24..26].copy_from_slice(&date.to_le_bytes());
        self.write_at(entry_at, &entry)?;
        // FAT32 counts its free clusters: unknown now, counted again by the next check
        if let Some(fsinfo) = self.fsinfo {
            if self.read_at(fsinfo, 4).is_some_and(|b| b == b"RRaA") {
                self.write_at(fsinfo + 488, &0xffff_ffffu32.to_le_bytes())?;
            }
        }
        self.file.flush().map_err(|e| e.to_string())
    }

    #[allow(dead_code)]
    pub fn sector_size(&self) -> u64 {
        self.sector
    }
    #[allow(dead_code)]
    pub fn start(&self) -> u64 {
        self.base
    }
}

/// A name as a folder entry stores it ("MSDOS   SYS"), when it is a valid 8.3 one.
fn short_name(name: &str) -> Option<[u8; 11]> {
    let (base, ext) = name.split_once('.').unwrap_or((name, ""));
    let ok = |s: &str, max: usize| !s.is_empty() && s.len() <= max
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-~!#$%&'()@^`{}".contains(&c));
    if !ok(base, 8) || (!ext.is_empty() && !ok(ext, 3)) {
        return None;
    }
    let mut out = [b' '; 11];
    out[..base.len()].copy_from_slice(base.to_ascii_uppercase().as_bytes());
    out[8..8 + ext.len()].copy_from_slice(ext.to_ascii_uppercase().as_bytes());
    Some(out)
}

/// Now as a folder entry's date and time (local time, as DOS keeps it).
fn dos_now() -> (u16, u16) {
    let t = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    };
    let year = (t.tm_year + 1900 - 1980).clamp(0, 127) as u16;
    let date = (year << 9) | (((t.tm_mon + 1) as u16) << 5) | t.tm_mday as u16;
    let time = ((t.tm_hour as u16) << 11) | ((t.tm_min as u16) << 5) | (t.tm_sec as u16 / 2);
    (date, time)
}

/// Small FAT images built for tests: a FAT12 or FAT16 file system with files in folders, alone or behind an MBR.
#[cfg(test)]
pub mod testimg {
    /// `files`: paths ("WINDOWS/SYSTEM/KERNEL32.DLL") and contents. `mbr`: put a partition table in front, the file
    /// system at sector 63. `fat16`: enough sectors for FAT16.
    pub fn build(files: &[(&str, &[u8])], mbr: bool, fat16: bool) -> Vec<u8> {
        let bps = 512usize;
        let total: usize = if fat16 { 40960 } else { 2880 };
        let (fat_sectors, root_entries) = if fat16 { (160usize, 512usize) } else { (9, 224) };
        let reserved = 1usize;
        let root_start = reserved + 2 * fat_sectors;
        let data = root_start + root_entries * 32 / bps;
        let mut img = vec![0u8; total * bps];
        let mut next_cluster = 2u32;
        let mut fat = vec![0u32; (total - data) + 2];
        let bits = if fat16 { 16 } else { 12 };
        // directories: path -> (first cluster, entries)
        let mut dirs: std::collections::BTreeMap<String, (u32, Vec<[u8; 32]>)> = std::collections::BTreeMap::new();
        dirs.insert(String::new(), (0, Vec::new()));
        let entry = |name: &str, dir: bool, first: u32, size: u32| {
            let mut e = [0u8; 32];
            let (base, ext) = name.split_once('.').unwrap_or((name, ""));
            e[0..11].fill(b' ');
            e[..base.len()].copy_from_slice(base.as_bytes());
            e[8..8 + ext.len()].copy_from_slice(ext.as_bytes());
            e[11] = if dir { 0x10 } else { 0x20 };
            e[26..28].copy_from_slice(&(first as u16).to_le_bytes());
            e[28..32].copy_from_slice(&size.to_le_bytes());
            e
        };
        let mut alloc = |fat: &mut Vec<u32>, n: usize| -> u32 {
            let first = next_cluster;
            for i in 0..n {
                let c = next_cluster + i as u32;
                fat[c as usize] = if i + 1 == n { 0xffff_ffff } else { c + 1 };
            }
            next_cluster += n as u32;
            first
        };
        for (path, data_bytes) in files {
            let parts: Vec<&str> = path.split('/').collect();
            let mut cur = String::new();
            for d in &parts[..parts.len() - 1] {
                let next = if cur.is_empty() { d.to_string() } else { format!("{cur}/{d}") };
                if !dirs.contains_key(&next) {
                    let c = alloc(&mut fat, 1);
                    dirs.insert(next.clone(), (c, Vec::new()));
                    dirs.get_mut(&cur).unwrap().1.push(entry(d, true, c, 0));
                }
                cur = next;
            }
            let n = data_bytes.len().div_ceil(bps).max(1);
            let c = alloc(&mut fat, n);
            let at = (data + (c as usize - 2)) * bps;
            img[at..at + data_bytes.len()].copy_from_slice(data_bytes);
            dirs.get_mut(&cur).unwrap().1.push(entry(parts[parts.len() - 1], false, c, data_bytes.len() as u32));
        }
        for (path, (first, entries)) in &dirs {
            let at = if path.is_empty() { root_start * bps } else { (data + (*first as usize - 2)) * bps };
            for (i, e) in entries.iter().enumerate() {
                img[at + i * 32..at + i * 32 + 32].copy_from_slice(e);
            }
        }
        // boot sector
        let b = &mut img[0..512];
        b[0] = 0xeb;
        b[1] = 0x3c;
        b[2] = 0x90;
        b[11..13].copy_from_slice(&(bps as u16).to_le_bytes());
        b[13] = 1;
        b[14..16].copy_from_slice(&(reserved as u16).to_le_bytes());
        b[16] = 2;
        b[17..19].copy_from_slice(&(root_entries as u16).to_le_bytes());
        b[19..21].copy_from_slice(&(total as u16).to_le_bytes());
        b[21] = 0xf8;
        b[22..24].copy_from_slice(&(fat_sectors as u16).to_le_bytes());
        b[510] = 0x55;
        b[511] = 0xaa;
        // the FATs
        fat[0] = 0xffff_fff8;
        fat[1] = 0xffff_ffff;
        for copy in 0..2 {
            let start = (reserved + copy * fat_sectors) * bps;
            for (c, v) in fat.iter().enumerate() {
                if bits == 16 {
                    img[start + c * 2..start + c * 2 + 2].copy_from_slice(&(*v as u16).to_le_bytes());
                } else {
                    let v = (*v & 0xfff) as u16;
                    let at = start + c * 3 / 2;
                    if at + 1 >= start + fat_sectors * bps {
                        break;
                    }
                    if c & 1 == 0 {
                        img[at] = v as u8;
                        img[at + 1] = (img[at + 1] & 0xf0) | (v >> 8) as u8;
                    } else {
                        img[at] = (img[at] & 0x0f) | ((v << 4) as u8);
                        img[at + 1] = (v >> 4) as u8;
                    }
                }
            }
        }
        if !mbr {
            return img;
        }
        let mut disk = vec![0u8; 63 * 512];
        disk[446] = 0x80;
        disk[446 + 4] = if fat16 { 0x06 } else { 0x01 };
        disk[446 + 8..446 + 12].copy_from_slice(&63u32.to_le_bytes());
        disk[446 + 12..446 + 16].copy_from_slice(&(total as u32).to_le_bytes());
        disk[510] = 0x55;
        disk[511] = 0xaa;
        disk.extend(img);
        disk
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_as_dos_has_them() {
        let entry = |name: &[u8; 11]| {
            let mut e = [0u8; 32];
            e[..11].copy_from_slice(name);
            e
        };
        let raw = [entry(b"GOOD    TXT"), entry(b"../../AB   "), entry(b"/TMP/AB XYZ"), entry(b"A\\B     TXT"), entry(b"..      /X "), entry(b"NOEXT      "), entry(b"B\x9aRO    WRI"), entry(b"\x05A      TXT"),
                   entry(b"        .  "), entry(b"        .. "), entry(b".       .  "), entry(b"...        ")].concat();
        let names: Vec<String> = Fat::parse_dir(&raw, &[]).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["GOOD.TXT", "NOEXT", "BÜRO.WRI", "\u{5}A.TXT"]);
    }

    #[test]
    fn reads_fat12_and_fat16() {
        let big: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        for (mbr, fat16) in [(false, false), (true, false), (true, true), (false, true)] {
            let img = testimg::build(&[("IO.SYS", b"io"), ("WINDOWS/WIN.COM", b"win"), ("WINDOWS/SYSTEM/KERNEL32.DLL", &big)], mbr, fat16);
            let p = std::env::temp_dir().join(format!("pogue-test-fat-{}-{mbr}-{fat16}.img", std::process::id()));
            std::fs::write(&p, &img).unwrap();
            let mut f = Fat::open(&p).expect("a FAT file system");
            assert_eq!(f.bits, if fat16 { 16 } else { 12 });
            assert_eq!(f.start(), if mbr { 63 * 512 } else { 0 });
            assert!(f.find(&["io.sys"]).is_some());
            assert!(f.find(&["windows", "win.com"]).is_some());
            assert!(f.find(&["windows", "system"]).unwrap().dir);
            let k = f.find(&["WINDOWS", "SYSTEM", "Kernel32.dll"]).unwrap();
            assert_eq!(f.read(&k, 1 << 20).unwrap(), big);
            assert!(f.find(&["windows", "nothere.exe"]).is_none());
            assert!(f.find(&["win.com"]).is_none());
            let _ = std::fs::remove_file(&p);
        }
        // not a disk image
        let p = std::env::temp_dir().join(format!("pogue-test-fat-none-{}.img", std::process::id()));
        std::fs::write(&p, vec![0u8; 4096]).unwrap();
        assert!(Fat::open(&p).is_none());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn writes_files() {
        let big: Vec<u8> = (0..3000u32).map(|i| (i % 253) as u8).collect();
        for (mbr, fat16) in [(false, false), (true, true)] {
            let img = testimg::build(&[("MSDOS.SYS", b"[Options]\r\n"), ("WINDOWS/SYSTEM.INI", &big), ("WINDOWS/WIN.INI", b"x")], mbr, fat16);
            let p = std::env::temp_dir().join(format!("pogue-test-fatw-{}-{fat16}.img", std::process::id()));
            std::fs::write(&p, &img).unwrap();
            let mut f = Fat::open_rw(&p).unwrap();
            // the same size, longer, shorter, new
            f.write_file(&["MSDOS.SYS"], b"[Options]\r\nLogo=0\r\n").unwrap();
            let longer: Vec<u8> = big.iter().chain(big.iter()).copied().collect();
            f.write_file(&["windows", "system.ini"], &longer).unwrap();
            f.write_file(&["WINDOWS", "WIN.INI"], b"").unwrap();
            f.write_file(&["WINDOWS", "POGUE.REG"], b"REGEDIT4\r\n").unwrap();
            assert!(f.write_file(&["NOFOLDER", "A.TXT"], b"a").is_err());
            assert!(f.write_file(&["WINDOWS", "long name.txt"], b"a").is_err());
            drop(f);
            let mut f = Fat::open(&p).unwrap();
            let read = |f: &mut Fat, path: &[&str]| { let e = f.find(path).unwrap(); f.read(&e, 1 << 20).unwrap() };
            assert_eq!(read(&mut f, &["MSDOS.SYS"]), b"[Options]\r\nLogo=0\r\n");
            assert_eq!(read(&mut f, &["WINDOWS", "SYSTEM.INI"]), longer);
            assert_eq!(read(&mut f, &["WINDOWS", "WIN.INI"]), b"");
            assert_eq!(read(&mut f, &["WINDOWS", "POGUE.REG"]), b"REGEDIT4\r\n");
            // shrinking gave its clusters back: writing the long one again takes as many as before
            let mut f = Fat::open_rw(&p).unwrap();
            let free_before = (2..f.clusters + 2).filter(|c| f.is_free(*c)).count();
            f.write_file(&["WINDOWS", "SYSTEM.INI"], b"short").unwrap();
            let free_after = (2..f.clusters + 2).filter(|c| f.is_free(*c)).count();
            assert_eq!(free_after, free_before + longer.len().div_ceil(512) - 1);
            let _ = std::fs::remove_file(&p);
        }
    }

    #[test]
    fn loops_and_short_images_end() {
        let img = testimg::build(&[("SUB/A.TXT", b"a")], false, false);
        let p = std::env::temp_dir().join(format!("pogue-test-fat-loop-{}.img", std::process::id()));
        std::fs::write(&p, &img).unwrap();
        let mut f = Fat::open_rw(&p).unwrap();
        let sub = f.find(&["SUB"]).unwrap();
        f.set_next(sub.first, sub.first).unwrap();
        assert_eq!(f.chain(sub.first), [sub.first]);
        assert_eq!(f.list(&sub).len(), 1);
        // a file said to be larger than the disk isn't read
        let mut a = f.find(&["SUB", "A.TXT"]).unwrap();
        a.size = u32::MAX as u64;
        assert!(f.read(&a, u32::MAX as u64).is_none());
        // a boot sector alone: smaller than a cluster of its own
        let mut short = img[..512].to_vec();
        short[13] = 2;
        std::fs::write(&p, &short).unwrap();
        let mut f = Fat::open(&p).unwrap();
        assert_eq!(f.clusters, 0);
        assert!(f.chain(2).is_empty());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn not_an_image() {
        let p = std::env::temp_dir().join(format!("pogue-test-fat-none2-{}.img", std::process::id()));
        std::fs::write(&p, vec![0u8; 4096]).unwrap();
        assert!(Fat::open(&p).is_none());
        let _ = std::fs::remove_file(&p);
    }
}
