//! The icon of a Windows program: the largest image of the first icon group in its resources (RT_GROUP_ICON and
//! RT_ICON), saved as a PNG. Icons stored as PNG are copied as they are; the older bitmap ones go through an .ico.
use std::path::Path;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}
fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

struct Rsrc {
    /// The resource section's bytes, the resource directory's offset in them, and the section's virtual address.
    data: Vec<u8>,
    root: usize,
    va: usize,
}

impl Rsrc {
    /// The entries of the resource directory at `dir` (relative to the root): (id, offset, is a directory).
    fn entries(&self, dir: usize) -> Vec<(Option<u32>, usize, bool)> {
        let base = self.root + dir;
        let (Some(named), Some(ids)) = (u16_at(&self.data, base + 12), u16_at(&self.data, base + 14)) else { return Vec::new() };
        let mut out = Vec::new();
        for k in 0..(named as usize + ids as usize).min(4096) {
            let e = base + 16 + k * 8;
            let (Some(name), Some(target)) = (u32_at(&self.data, e), u32_at(&self.data, e + 4)) else { break };
            let id = (name & 0x8000_0000 == 0).then_some(name);
            out.push((id, (target & 0x7FFF_FFFF) as usize, target & 0x8000_0000 != 0));
        }
        out
    }

    /// The bytes of the first leaf under a directory entry (the first language).
    fn leaf(&self, mut off: usize, mut is_dir: bool) -> Option<&[u8]> {
        for _ in 0..4 {
            if !is_dir {
                let e = self.root + off;
                let rva = u32_at(&self.data, e)? as usize;
                let size = u32_at(&self.data, e + 4)? as usize;
                let start = rva.checked_sub(self.va)?;
                return self.data.get(start..start + size);
            }
            let (_, o, d) = *self.entries(off).first()?;
            off = o;
            is_dir = d;
        }
        None
    }

    /// A resource by type and id (or the first of the type).
    fn find(&self, kind: u32, id: Option<u32>) -> Option<&[u8]> {
        let (_, off, _) = self.entries(0).into_iter().find(|(i, _, d)| *i == Some(kind) && *d)?;
        let list = self.entries(off);
        let (_, o, d) = match id {
            Some(id) => list.into_iter().find(|(i, _, _)| *i == Some(id))?,
            None => list.into_iter().next()?,
        };
        self.leaf(o, d)
    }
}

/// Read the resource section of a program: only its headers and that section, as games' programs can be large.
fn rsrc(f: &mut (impl std::io::Read + std::io::Seek)) -> Option<Rsrc> {
    use std::io::{Read, SeekFrom};
    let mut head = vec![0u8; 4096];
    let n = f.read(&mut head).ok()?;
    head.truncate(n);
    let data = &head;
    if data.get(0..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(data, 0x3c)? as usize;
    if data.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let sections = u16_at(data, pe + 6)? as usize;
    let opt_size = u16_at(data, pe + 20)? as usize;
    let opt = pe + 24;
    // the resource table's entry in the data directories: index 2, after 96 (PE32) or 112 (PE32+) bytes
    let dirs = match u16_at(data, opt)? { 0x10b => opt + 96, 0x20b => opt + 112, _ => return None };
    let res_rva = u32_at(data, dirs + 16)? as usize;
    if res_rva == 0 {
        return None;
    }
    let table = opt + opt_size;
    for s in 0..sections.min(96) {
        let h = table + s * 40;
        let va = u32_at(data, h + 12)? as usize;
        let raw_size = u32_at(data, h + 16)? as usize;
        let vsize = (u32_at(data, h + 8)? as usize).max(raw_size);
        let raw = u32_at(data, h + 20)? as usize;
        if res_rva >= va && res_rva < va + vsize {
            if raw_size > 256 << 20 {
                return None;
            }
            let mut buf = Vec::new();
            f.seek(SeekFrom::Start(raw as u64)).ok()?;
            f.take(raw_size as u64).read_to_end(&mut buf).ok()?;
            return Some(Rsrc { data: buf, root: res_rva - va, va });
        }
    }
    None
}

/// What kind of program a file is, from its headers: Windows (PE), Windows 3.x (NE), or DOS (a plain MZ, a DOS
/// extender's LE, or a .com file). Wine runs the last two with winevdm, the DOS ones in DOSBox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExeKind {
    Windows,
    Win16,
    Dos,
    Other,
}

impl ExeKind {
    /// A Windows 3.x or DOS program, which Wine runs with its 32-bit side.
    pub fn is_retro(self) -> bool {
        matches!(self, ExeKind::Win16 | ExeKind::Dos)
    }
}

pub fn kind_of(head: &[u8], com: bool) -> ExeKind {
    if !matches!(head.get(0..2), Some(b"MZ" | b"ZM")) {
        // a .com file has no header at all
        return if com && !head.is_empty() { ExeKind::Dos } else { ExeKind::Other };
    }
    // e_lfanew points at the new header only when e_lfarlc (the relocations' offset) leaves room for it
    let lfarlc = u16_at(head, 0x18).unwrap_or(0);
    let new = u32_at(head, 0x3c).map(|o| o as usize).filter(|&o| o >= 0x40);
    match new.and_then(|o| head.get(o..o + 4)) {
        Some(b"PE\0\0") => ExeKind::Windows,
        Some(&[b'N', b'E', ..]) if lfarlc >= 0x40 => ExeKind::Win16,
        _ => ExeKind::Dos,
    }
}

/// The kind of program a file is.
pub fn kind(exe: &Path) -> ExeKind {
    use std::io::{Read, Seek, SeekFrom};
    let com = exe.extension().map(|e| e.eq_ignore_ascii_case("com")).unwrap_or(false);
    let Ok(mut f) = std::fs::File::open(exe) else { return ExeKind::Other };
    let mut head = vec![0u8; 0x40];
    let n = f.read(&mut head).unwrap_or(0);
    head.truncate(n);
    if let Some(o) = u32_at(&head, 0x3c).filter(|&o| (0x40..1 << 24).contains(&o)) {
        let mut sig = [0u8; 4];
        if f.seek(SeekFrom::Start(o as u64)).is_ok() && f.read_exact(&mut sig).is_ok() {
            head.resize(o as usize, 0);
            head.extend_from_slice(&sig);
        }
    }
    kind_of(&head, com)
}

/// A Windows 3.x program's resources (NE): by type and id, as in a PE (the NE table marks ids with 0x8000).
struct Ne<'a> {
    data: &'a [u8],
    /// The new header's offset.
    at: usize,
}

impl<'a> Ne<'a> {
    fn new(data: &'a [u8]) -> Option<Ne<'a>> {
        let at = u32_at(data, 0x3c)? as usize;
        (data.get(at..at + 2)? == b"NE").then_some(Ne { data, at })
    }

    fn find(&self, kind: u32, id: Option<u32>) -> Option<&'a [u8]> {
        let d = self.data;
        let table = self.at + u16_at(d, self.at + 0x24)? as usize;
        let shift = u16_at(d, table)? as u32;
        if shift > 16 {
            return None;
        }
        let mut p = table + 2;
        for _ in 0..256 {
            let t = u16_at(d, p)? as u32;
            if t == 0 {
                return None;
            }
            let n = u16_at(d, p + 2)? as usize;
            p += 8;
            if t == (kind | 0x8000) {
                for k in 0..n.min(4096) {
                    let e = p + k * 12;
                    let rid = u16_at(d, e + 6)? as u32;
                    if id.map(|id| rid == (id | 0x8000)).unwrap_or(true) {
                        let off = (u16_at(d, e)? as usize) << shift;
                        let len = (u16_at(d, e + 2)? as usize) << shift;
                        return d.get(off..off + len).or_else(|| d.get(off..));
                    }
                }
                return None;
            }
            p += n * 12;
        }
        None
    }

    /// The module's description: the first entry of the non-resident names table (often the program's name).
    fn description(&self) -> Option<String> {
        let off = u32_at(self.data, self.at + 0x2c)? as usize;
        let len = *self.data.get(off)? as usize;
        let s: String = self.data.get(off + 1..off + 1 + len)?.iter().map(|&b| b as char).collect();
        Some(s.trim().to_string())
    }

    /// A string of its version resource (ProductName, FileDescription), whose strings are ANSI in 16-bit programs.
    fn version_string(&self, key: &str) -> Option<String> {
        const RT_VERSION: u32 = 16;
        let v = self.find(RT_VERSION, None)?;
        let mut k = key.as_bytes().to_vec();
        k.push(0);
        let at = v.windows(k.len()).position(|w| w == k.as_slice())?;
        let start = (at + k.len() + 3) & !3;
        let rest = v.get(start..)?;
        let end = rest.iter().position(|&b| b == 0)?;
        Some(rest[..end].iter().map(|&b| b as char).collect::<String>().trim().to_string())
    }
}

/// A name for a Windows 3.x program: its module description (where games of the time put their name), else its
/// version resource's product name or description, when one reads like a name.
pub fn win16_title(exe: &Path) -> Option<String> {
    use std::io::Read;
    let mut data = Vec::new();
    std::fs::File::open(exe).ok()?.take(32 << 20).read_to_end(&mut data).ok()?;
    let ne = Ne::new(&data)?;
    let stem = exe.file_stem().unwrap_or_default().to_string_lossy().to_string();
    [ne.description(), ne.version_string("ProductName"), ne.version_string("FileDescription")]
        .into_iter().flatten().find_map(|s| name_from(&s))
        .or_else(|| name_in_strings(&data, &stem))
        .or_else(|| help_title(exe))
        // MAXWELL.EXE -> Maxwell, at least
        .or_else(|| (stem.len() > 3 && stem.chars().all(|c| !c.is_lowercase())).then(|| {
            let mut c = stem.chars();
            c.next().map(|f| f.to_string() + &c.as_str().to_lowercase()).unwrap_or_default()
        }))
}

/// A name the program spells out among its strings, starting with its file's name: MAXWELL.EXE says "Maxwell's
/// Maniac".  Only a whole string of capitalised words, found at least twice (titles of its windows and boxes), so
/// "Chess already running" or "TriPeaks Penalty" aren't taken.
fn name_in_strings(data: &[u8], stem: &str) -> Option<String> {
    if stem.len() < 4 {
        return None;
    }
    let mut counts: Vec<(String, usize)> = Vec::new();
    for run in data.split(|b| !(0x20..0x7f).contains(b)) {
        if run.len() <= stem.len() || run.len() > 60 || !run[..stem.len()].eq_ignore_ascii_case(stem.as_bytes()) {
            continue;
        }
        let s = String::from_utf8_lossy(run).trim().to_string();
        let Some(next) = s.get(stem.len()..).map(|r| r.chars().next().unwrap_or(' ')) else { continue };
        let words: Vec<&str> = s.split_whitespace().collect();
        let lower = s.to_lowercase();
        if next.is_alphanumeric() || words.len() > 4 || words.iter().skip(1).any(|w| !w.starts_with(|c: char| c.is_uppercase()))
            || [".exe", ".hlp", ".ini", ".dll", ".dat"].iter().any(|x| lower.ends_with(x)) {
            continue;
        }
        match counts.iter_mut().find(|(t, _)| *t == s) {
            Some((_, n)) => *n += 1,
            None => counts.push((s, 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    counts.into_iter().filter(|(_, n)| *n >= 2).find_map(|(s, _)| name_from(&s))
}

/// The title of the program's help file beside it (<name>.HLP, as most games had): WinHelp's |SYSTEM file holds it.
fn help_title(exe: &Path) -> Option<String> {
    let stem = exe.file_stem()?.to_string_lossy().to_lowercase();
    let hlp = std::fs::read_dir(exe.parent()?).ok()?.flatten().map(|e| e.path())
        .find(|p| p.extension().map(|e| e.eq_ignore_ascii_case("hlp")).unwrap_or(false)
              && p.file_stem().map(|s| s.to_string_lossy().to_lowercase() == stem).unwrap_or(false))?;
    let d = std::fs::read(hlp).ok()?;
    let at = d.windows(8).position(|w| w == b"|SYSTEM\0")?;
    let file = u32_at(&d, at + 8)? as usize;
    // the file's header (reserved, used size, flags), then |SYSTEM's: magic, minor and major version, date, flags
    let used = u32_at(&d, file + 4)? as usize;
    let h = file + 9;
    if u16_at(&d, h)? != 0x036c {
        return None;
    }
    let minor = u16_at(&d, h + 2)?;
    let mut p = h + 12;
    let cstr = |from: usize| -> Option<String> {
        let rest = d.get(from..)?;
        Some(rest[..rest.iter().position(|&b| b == 0)?].iter().map(|&b| b as char).collect())
    };
    let title = if minor <= 16 {
        cstr(p)?
    } else {
        // WinHelp 3.1: records of a type and a size; type 1 is the title
        let end = (file + 9 + used).min(d.len());
        loop {
            if p + 4 > end {
                return None;
            }
            let (kind, size) = (u16_at(&d, p)?, u16_at(&d, p + 2)? as usize);
            if kind == 1 {
                break cstr(p + 4)?;
            }
            p += 4 + size;
        }
    };
    name_from(title.trim().trim_start_matches("Help for ").trim_end_matches(" Help"))
}

/// A string of a Windows program's version resource (ProductName, FileDescription): the UTF-16 key, then its value
/// at the next 32-bit boundary.
fn pe_version_string(ver: &[u8], key: &str) -> Option<String> {
    let mut pat: Vec<u8> = key.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    pat.extend_from_slice(&[0, 0]);
    let at = ver.windows(pat.len()).position(|w| w == pat.as_slice())?;
    let start = (at + pat.len() + 3) & !3;
    let units: Vec<u16> = ver.get(start..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).take(200).collect();
    Some(String::from_utf16_lossy(&units).trim().to_string()).filter(|s| !s.is_empty())
}

/// Strings of a Windows program's version resource ("ProductName", "CompanyName"), those it has.
pub fn version_strings(exe: &Path, keys: &[&str]) -> Vec<String> {
    if kind(exe) != ExeKind::Windows {
        return Vec::new();
    }
    let Some(mut f) = std::fs::File::open(exe).ok() else { return Vec::new() };
    let Some(r) = rsrc(&mut f) else { return Vec::new() };
    let Some(ver) = r.find(16, None) else { return Vec::new() };
    keys.iter().filter_map(|k| pe_version_string(ver, k)).collect()
}

/// A program's own name for itself, for a folder holding several: a Windows 3.x program's (win16_title), a Windows
/// program's product name or description; never a helper's ("Setup", "Help", "Uninstall", "Configuration").
pub fn program_title(exe: &Path) -> Option<String> {
    let t = match kind(exe) {
        ExeKind::Win16 => win16_title(exe)?,
        ExeKind::Windows => {
            let mut f = std::fs::File::open(exe).ok()?;
            let r = rsrc(&mut f)?;
            let ver = r.find(16, None)?;
            ["ProductName", "FileDescription"].iter().filter_map(|k| pe_version_string(ver, k)).find_map(|s| name_from(&s))?
        }
        _ => return None,
    };
    (!helper_name(&t)).then_some(t)
}

/// A name a helper program gives itself.
fn helper_name(t: &str) -> bool {
    let l = t.to_lowercase();
    let words = ["help", "setup", "set up", "install", "installer", "uninstall", "uninstaller", "readme", "read me", "config",
                 "configuration", "configure", "settings", "options", "update", "updater", "patch", "register", "registration",
                 "crash reporter", "launcher", "editor", "manual", "order form", "sound setup", "setsound", "dos4gw"];
    words.iter().any(|w| l == *w || l.starts_with(&format!("{w} ")) || l.ends_with(&format!(" {w}")))
        || l.contains("uninstall") || l.contains("installation") || l.contains("redistributable") || l == "wine"
}

/// "Taipei for Windows 3.0" -> "Taipei", "BlackJack (c) Someone, 1992" -> "BlackJack"; nothing for what isn't a name
/// (a file name, "?", "APP Windows Application", "Microsoft® Windows(TM) Operating System").
pub fn name_from(s: &str) -> Option<String> {
    let mut s = s.split('\0').next().unwrap_or_default().trim().to_string();
    // (only the plain letters, so that a place in it is the same place in `s`)
    let lower = s.to_ascii_lowercase();
    for cut in ["(c)", "©", "copyright", " for windows", " for win3", " for win 3"] {
        if let Some(i) = lower.find(cut) {
            s.truncate(i.min(s.len()));
            break;
        }
    }
    let s = s.trim_end_matches(|c: char| c.is_whitespace() || ",-:;".contains(c)).to_string();
    let l = s.to_lowercase();
    let generic = l.ends_with(".exe") || l.contains("operating system") || l.ends_with("windows application")
        || l.ends_with("mfc application") || l.ends_with("application file") || l.contains("tel:") || l == "setup" || l == "install";
    ((2..=60).contains(&s.chars().count()) && !generic && s.chars().all(|c| !c.is_control()) && s.chars().any(|c| c.is_alphabetic()))
        .then_some(s)
}

/// The largest image of an icon group (GRPICONDIR: the same in PE and NE programs) as PNG bytes, given a lookup for
/// its images by id.
fn group_png<'a>(group: &[u8], image_by_id: impl Fn(u32) -> Option<&'a [u8]>) -> Option<Vec<u8>> {
    let count = u16_at(group, 4)? as usize;
    // GRPICONDIRENTRY: width, height, colours, reserved, planes, bit count, bytes, id (14 bytes each)
    let mut best: Option<(u32, u16, u16, [u8; 12])> = None;
    for k in 0..count.min(64) {
        let e = 6 + k * 14;
        let entry = group.get(e..e + 14)?;
        let w = if entry[0] == 0 { 256 } else { entry[0] as u32 };
        let bits = u16_at(entry, 6)?;
        let id = u16_at(entry, 12)?;
        let mut dir = [0u8; 12];
        dir.copy_from_slice(&entry[..12]);
        if best.as_ref().map(|(bw, bb, _, _)| (w, bits) > (*bw, *bb)).unwrap_or(true) {
            best = Some((w, bits, id, dir));
        }
    }
    let (_, _, id, mut dir) = best?;
    let img = image_by_id(id as u32)?;
    if img.starts_with(b"\x89PNG") {
        return Some(img.to_vec());
    }
    // a bitmap icon: wrap it in a one-image .ico and let the image crate read that (with the image's real size: an NE
    // table's sizes are rounded up to its alignment)
    let len = u32_at(img, 0).filter(|&h| h == 40).and_then(|_| {
        let (w, h2) = (u32_at(img, 4)? as usize, u32_at(img, 8)? as usize);
        let bits = u16_at(img, 14)? as usize;
        let colours = match u32_at(img, 32)? as usize { 0 if bits <= 8 => 1 << bits, n => n };
        let row = |b: usize| (w * b).div_ceil(32) * 4;
        Some(40 + colours * 4 + (row(bits) + row(1)) * (h2 / 2))
    }).unwrap_or(img.len()).min(img.len());
    let img = &img[..len];
    dir[8..12].copy_from_slice(&(len as u32).to_le_bytes());
    let mut ico = vec![0, 0, 1, 0, 1, 0];
    ico.extend_from_slice(&dir[..8]);
    ico.extend_from_slice(&(len as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(img);
    let decoded = image::load_from_memory_with_format(&ico, image::ImageFormat::Ico).ok()?;
    let mut out = std::io::Cursor::new(Vec::new());
    decoded.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// A Windows 1.x or 2.x icon (before icons came in groups) as PNG bytes: a header (its format, hot spot, width, height,
/// bytes a row, planes and bits, 14 bytes), then its AND mask and its image, one bit a pixel (64 by 64, drawn for any
/// display). Where the mask is set and the image isn't, it's clear.
fn old_icon_png(img: &[u8]) -> Option<Vec<u8>> {
    let (w, h, row) = (u16_at(img, 6)? as usize, u16_at(img, 8)? as usize, u16_at(img, 10)? as usize);
    if !(8..=128).contains(&w) || !(8..=128).contains(&h) || row * 8 < w || row > 32 {
        return None;
    }
    let mask = img.get(14..14 + h * row)?;
    let bits = img.get(14 + h * row..14 + 2 * h * row)?;
    let bit = |m: &[u8], x: usize, y: usize| m[y * row + x / 8] >> (7 - x % 8) & 1 == 1;
    let mut out = image::RgbaImage::new(w as u32, h as u32);
    for (x, y, p) in out.enumerate_pixels_mut() {
        let (x, y) = (x as usize, y as usize);
        *p = match (bit(mask, x, y), bit(bits, x, y)) {
            (true, false) => image::Rgba([0, 0, 0, 0]),
            (false, true) => image::Rgba([255, 255, 255, 255]),
            _ => image::Rgba([0, 0, 0, 255]),
        };
    }
    let mut png = std::io::Cursor::new(Vec::new());
    out.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// The largest image of the program's main icon (or of icon group `id`), as PNG bytes: a Windows program's, or a
/// Windows 3.x one's.
pub fn group_icon_png(f: &mut (impl std::io::Read + std::io::Seek), id: Option<u32>) -> Option<Vec<u8>> {
    use std::io::{Read, SeekFrom};
    let mut head = [0u8; 0x40];
    f.read_exact(&mut head).ok()?;
    f.seek(SeekFrom::Start(0)).ok()?;
    if head[0..2] == *b"MZ" && u16_at(&head, 0x18)? >= 0x40 {
        let at = u32_at(&head, 0x3c)? as u64;
        let mut sig = [0u8; 2];
        f.seek(SeekFrom::Start(at)).ok()?;
        let is_ne = f.read_exact(&mut sig).is_ok() && sig == *b"NE";
        f.seek(SeekFrom::Start(0)).ok()?;
        if is_ne {
            // Windows 3.x programs are small: read it whole
            let mut data = Vec::new();
            f.take(32 << 20).read_to_end(&mut data).ok()?;
            let ne = Ne::new(&data)?;
            let Some(group) = ne.find(RT_GROUP_ICON, id) else {
                // a Windows 1.x or 2.x program's: icons came in groups with 3.0
                return ne.find(RT_ICON, id).and_then(old_icon_png);
            };
            return group_png(group, |i| ne.find(RT_ICON, Some(i)));
        }
    }
    let r = rsrc(f)?;
    let group = r.find(RT_GROUP_ICON, id)?;
    group_png(group, |i| r.find(RT_ICON, Some(i)))
}

/// The largest image of the program's main icon, as PNG bytes.
pub fn icon_png(f: &mut (impl std::io::Read + std::io::Seek)) -> Option<Vec<u8>> {
    group_icon_png(f, None)
}

/// Wine's own icon (user32's IDI_WINLOGO, the glass), from a Wine's user32.dll, as a PNG file: what a program with
/// no icon of its own (a Windows 3.x one) shows.
pub fn save_wine_icon(user32: &Path, dest: &Path) -> bool {
    const IDI_WINLOGO: u32 = 32517;
    let Ok(mut f) = std::fs::File::open(user32) else { return false };
    let Some(png) = group_icon_png(&mut f, Some(IDI_WINLOGO)) else { return false };
    crate::util::write_atomic(dest, &png).is_ok()
}

/// Save the program's icon as a PNG file. False when it has none (or isn't a Windows program).
pub fn save_icon(exe: &Path, dest: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(exe) else { return false };
    let Some(png) = icon_png(&mut f) else { return false };
    crate::util::write_atomic(dest, &sharp(png)).is_ok()
}

/// A small icon (a Windows 3.x one is 32 pixels) made bigger, its pixels kept square and sharp rather than blurred
/// when the library shows it large.
fn sharp(png: Vec<u8>) -> Vec<u8> {
    let Ok(img) = image::load_from_memory_with_format(&png, image::ImageFormat::Png) else { return png };
    let k = 256 / img.width().max(img.height()).max(1);
    if k < 2 {
        return png;
    }
    let big = img.resize(img.width() * k, img.height() * k, image::imageops::FilterType::Nearest);
    let mut out = std::io::Cursor::new(Vec::new());
    match big.write_to(&mut out, image::ImageFormat::Png) {
        Ok(()) => out.into_inner(),
        Err(_) => png,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_letters_of_other_lengths() {
        // (the Kelvin sign is three bytes, and one in lower case)
        assert_eq!(name_from("\u{212a}\u{212a}é (c) 1996"), Some("\u{212a}\u{212a}é".into()));
        assert_eq!(name_from("Game Copyright 1996"), Some("Game".into()));
        assert_eq!(name_in_strings(b"GAME  \0GAME  \0Game One\0Game One\0", "GAME "), None);
        assert_eq!(name_in_strings(b"Game One\0Game One\0", "GAME"), Some("Game One".into()));
    }

    /// A minimal PE32+ with one resource section holding an icon group and one PNG icon.
    fn exe_with_icon(png: &[u8]) -> Vec<u8> {
        let mut d = vec![0u8; 0x400];
        d[0..2].copy_from_slice(b"MZ");
        d[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        d[0x80..0x84].copy_from_slice(b"PE\0\0");
        d[0x86..0x88].copy_from_slice(&1u16.to_le_bytes()); // one section
        d[0x94..0x96].copy_from_slice(&240u16.to_le_bytes()); // optional header size
        let opt = 0x98;
        d[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        let res_rva = 0x1000u32;
        d[opt + 112 + 16..opt + 112 + 20].copy_from_slice(&res_rva.to_le_bytes());
        let sec = opt + 240;
        d[sec..sec + 5].copy_from_slice(b".rsrc");
        d[sec + 8..sec + 12].copy_from_slice(&0x1000u32.to_le_bytes());
        d[sec + 12..sec + 16].copy_from_slice(&res_rva.to_le_bytes());
        d[sec + 16..sec + 20].copy_from_slice(&0x1000u32.to_le_bytes());
        d[sec + 20..sec + 24].copy_from_slice(&0x400u32.to_le_bytes());
        // the section: root dir with two types, each a dir of one id, each a dir of one language, each a data entry
        let mut s = vec![0u8; 0x200];
        let dir = |s: &mut Vec<u8>, at: usize, entries: &[(u32, u32)]| {
            s[at + 14..at + 16].copy_from_slice(&(entries.len() as u16).to_le_bytes());
            for (k, (id, target)) in entries.iter().enumerate() {
                let e = at + 16 + k * 8;
                s[e..e + 4].copy_from_slice(&id.to_le_bytes());
                s[e + 4..e + 8].copy_from_slice(&target.to_le_bytes());
            }
        };
        let sub = 0x8000_0000u32;
        dir(&mut s, 0x00, &[(RT_ICON, sub | 0x20), (RT_GROUP_ICON, sub | 0x40)]);
        dir(&mut s, 0x20, &[(1, sub | 0x60)]);
        dir(&mut s, 0x40, &[(1, sub | 0x80)]);
        dir(&mut s, 0x60, &[(0x409, 0xA0)]);
        dir(&mut s, 0x80, &[(0x409, 0xB0)]);
        let group_at = 0xC0usize;
        let icon_at = 0x100usize;
        let mut group = vec![0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 32, 0];
        group.extend_from_slice(&(png.len() as u32).to_le_bytes());
        group.extend_from_slice(&1u16.to_le_bytes());
        s[group_at..group_at + group.len()].copy_from_slice(&group);
        let data_entry = |s: &mut Vec<u8>, at: usize, off: usize, len: usize| {
            s[at..at + 4].copy_from_slice(&(res_rva + off as u32).to_le_bytes());
            s[at + 4..at + 8].copy_from_slice(&(len as u32).to_le_bytes());
        };
        data_entry(&mut s, 0xA0, icon_at, png.len());
        data_entry(&mut s, 0xB0, group_at, group.len());
        s.resize(icon_at, 0);
        s.extend_from_slice(png);
        d.extend(s);
        d
    }

    #[test]
    fn helper_names() {
        assert!(helper_name("Setup"));
        assert!(helper_name("Chip's Challenge Help"));
        assert!(helper_name("Uninstall Foo"));
        assert!(!helper_name("Chip's Challenge"));
        assert!(!helper_name("Helpless"));
        let mut v = Vec::new();
        for (k, val) in [("FileVersion", "1.0"), ("ProductName", "Jezz")] {
            let k: Vec<u8> = k.encode_utf16().flat_map(|c| c.to_le_bytes()).chain([0, 0]).collect();
            v.extend_from_slice(&[0; 6]);
            v.extend(k);
            while v.len() % 4 != 0 { v.push(0); }
            v.extend(val.encode_utf16().flat_map(|c| c.to_le_bytes()).chain([0, 0]));
            while v.len() % 4 != 0 { v.push(0); }
        }
        assert_eq!(pe_version_string(&v, "ProductName").as_deref(), Some("Jezz"));
        assert_eq!(pe_version_string(&v, "FileVersion").as_deref(), Some("1.0"));
    }

    #[test]
    fn names() {
        assert_eq!(name_from("Taipei for Windows 3.0").as_deref(), Some("Taipei"));
        assert_eq!(name_from("BLackJack Teaching Program (c) Mike Blaylock, 1992").as_deref(), Some("BLackJack Teaching Program"));
        assert_eq!(name_from("Rodent's Revenge\0\0\0").as_deref(), Some("Rodent's Revenge"));
        assert_eq!(name_from("Kye").as_deref(), Some("Kye"));
        for bad in ["?", "TYRIAN2.EXE", "APP Windows Application", "SETUP MFC Application", "Microsoft® Windows(TM) Operating System", ""] {
            assert_eq!(name_from(bad), None, "{bad}");
        }
    }

    #[test]
    fn names_in_strings() {
        let data = b"\0Maxwell's Maniac\0x\0Maxwell's Maniac\0MAXWELL.INI\0Maxwell Fame\0".to_vec();
        assert_eq!(name_in_strings(&data, "MAXWELL").as_deref(), Some("Maxwell's Maniac"));
        assert_eq!(name_in_strings(b"\0Chess already running\0Chess already running\0", "CHESS"), None);
        assert_eq!(name_in_strings(&data, "MAX"), None);
    }

    #[test]
    fn kinds() {
        let mut ne = vec![0u8; 0x48];
        ne[0..2].copy_from_slice(b"MZ");
        ne[0x18] = 0x40;
        ne[0x3c] = 0x40;
        ne[0x40..0x42].copy_from_slice(b"NE");
        assert_eq!(kind_of(&ne, false), ExeKind::Win16);
        let mut pe = ne.clone();
        pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        assert_eq!(kind_of(&pe, false), ExeKind::Windows);
        // a DOS program: no new header (e_lfarlc 0x1e), or a DOS extender's LE
        let mut dos = ne.clone();
        dos[0x18] = 0x1e;
        assert_eq!(kind_of(&dos, false), ExeKind::Dos);
        let mut le = ne.clone();
        le[0x40..0x42].copy_from_slice(b"LE");
        assert_eq!(kind_of(&le, false), ExeKind::Dos);
        assert_eq!(kind_of(b"\xe9\x10\x00", true), ExeKind::Dos);
        assert_eq!(kind_of(b"#!/bin/sh", false), ExeKind::Other);
    }

    #[test]
    fn png_icon() {
        let mut png = Vec::new();
        image::DynamicImage::new_rgba8(4, 4).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let exe = exe_with_icon(&png);
        assert_eq!(icon_png(&mut std::io::Cursor::new(exe)), Some(png));
        assert_eq!(icon_png(&mut std::io::Cursor::new(b"MZ not really".to_vec())), None);
    }

    #[test]
    fn old_icon() {
        // 8 by 8: the left half clear (mask set), the right half white, black in the bottom row
        let mut icon = vec![1, 1, 0, 0, 0, 0, 8, 0, 8, 0, 1, 0, 0, 0];
        icon.extend([0xf0u8; 8]);
        icon.extend([0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0x0f, 0x00]);
        let img = image::load_from_memory(&old_icon_png(&icon).unwrap()).unwrap().to_rgba8();
        assert_eq!((img.width(), img.height()), (8, 8));
        assert_eq!(img.get_pixel(0, 0).0[3], 0);
        assert_eq!(img.get_pixel(7, 0).0, [255, 255, 255, 255]);
        assert_eq!(img.get_pixel(7, 7).0, [0, 0, 0, 255]);
        assert!(old_icon_png(&icon[..20]).is_none());
        // a Windows 1.x or 2.x program's, when POGUE_TEST_OLD_ICON names one (its CONTROL.EXE)
        if let Ok(exe) = std::env::var("POGUE_TEST_OLD_ICON") {
            let png = icon_png(&mut std::fs::File::open(exe).unwrap()).unwrap();
            assert_eq!(image::load_from_memory(&png).unwrap().width(), 64);
        }
    }
}
