//! The icon of a Windows program: the largest image of the first icon group in its resources (RT_GROUP_ICON and
//! RT_ICON), saved as a PNG. Icons stored as PNG are copied as they are.
use std::path::Path;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
/// Far more than any program has: what one look through its resources reads of directory entries, and gives back.
const MOST_ENTRIES: usize = 1 << 16;
const MOST_LEAVES: usize = 4096;
/// The icon groups tried, one after another, until one has an image that can be read.
const MOST_GROUPS: usize = 32;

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

    /// The entries of a directory, as many as the walk may still look at (`left`).
    fn some_entries(&self, dir: usize, left: &mut usize) -> Vec<(Option<u32>, usize, bool)> {
        if *left == 0 {
            return Vec::new();
        }
        let mut all = self.entries(dir);
        all.truncate(*left);
        *left -= all.len();
        all
    }

    /// The bytes of the leaves under a directory entry (one for each language) into `w`, until it has enough.
    fn leaves<'a>(&'a self, off: usize, is_dir: bool, w: &mut Walk<'a>) {
        if w.out.len() >= w.most {
            return;
        }
        if is_dir {
            // (a directory that leads back to itself isn't followed)
            if w.path.len() < 4 && !w.path.contains(&off) {
                w.path.push(off);
                for (_, o, d) in self.some_entries(off, &mut w.left).into_iter().take(64) {
                    self.leaves(o, d, w);
                }
                w.path.pop();
            }
            return;
        }
        let one = || {
            let e = self.root.checked_add(off)?;
            let start = (u32_at(&self.data, e)? as usize).checked_sub(self.va)?;
            self.data.get(start..start + u32_at(&self.data, e + 4)? as usize)
        };
        w.out.extend(one());
    }

    /// The first `most` resources of a type with this id (or of all of them), in the program's order.
    fn first(&self, kind: u32, id: Option<u32>, most: usize) -> Vec<&[u8]> {
        let mut w = Walk { left: MOST_ENTRIES, most, path: Vec::new(), out: Vec::new() };
        for (_, types, _) in self.some_entries(0, &mut w.left).into_iter().filter(|(i, _, d)| *i == Some(kind) && *d) {
            for (i, o, d) in self.some_entries(types, &mut w.left) {
                if w.out.len() >= w.most {
                    return w.out;
                }
                if id.is_none() || i == id {
                    self.leaves(o, d, &mut w);
                }
            }
        }
        w.out
    }

    /// The resources of a type with this id (or all of them), in the program's order.
    fn all(&self, kind: u32, id: Option<u32>) -> Vec<&[u8]> {
        self.first(kind, id, MOST_LEAVES)
    }

    /// A resource by type and id (or the first of the type).
    fn find(&self, kind: u32, id: Option<u32>) -> Option<&[u8]> {
        self.first(kind, id, 1).pop()
    }
}

/// A look through a program's resources: the directory entries it may still read, the leaves found and how many are
/// wanted, and the directories it is in.
struct Walk<'a> {
    left: usize,
    most: usize,
    path: Vec<usize>,
    out: Vec<&'a [u8]>,
}

/// Read the resource section of a program: only its headers and that section, as games' programs can be large.
fn rsrc(f: &mut (impl std::io::Read + std::io::Seek)) -> Option<Rsrc> {
    use std::io::{Read, SeekFrom};
    // (the new header may come after a large program for DOS)
    let mut first = [0u8; 0x40];
    f.read_exact(&mut first).ok()?;
    let at = u32_at(&first, 0x3c).filter(|_| first.starts_with(b"MZ"))? as u64;
    let mut head = Vec::new();
    f.seek(SeekFrom::Start(at)).ok()?;
    f.by_ref().take(8192).read_to_end(&mut head).ok()?;
    let data = &head;
    let pe = 0;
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

/// Whether a 16-bit program (from its NE header on) is a DOS one after all: those that Borland's DOS extender runs look like
/// Windows', but take their functions from the extender's RTM, which Windows doesn't have.
fn is_extended_dos(ne: &[u8]) -> bool {
    let at = |o: usize| u16_at(ne, o).map(usize::from);
    let (Some(modules), Some(refs), Some(names)) = (at(0x1e), at(0x28), at(0x2a)) else { return false };
    (0..modules.min(256)).any(|i| {
        let Some(n) = at(refs + 2 * i).map(|o| names + o) else { return false };
        ne.get(n).and_then(|len| ne.get(n + 1..n + 1 + *len as usize)).is_some_and(|name| name.eq_ignore_ascii_case(b"RTM"))
    })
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
        Some(&[b'N', b'E', ..]) if lfarlc >= 0x40 => if new.is_some_and(|o| is_extended_dos(&head[o..])) { ExeKind::Dos } else { ExeKind::Win16 },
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
        // (as much as says what a 16-bit program takes from others)
        let mut new = Vec::new();
        if f.seek(SeekFrom::Start(o as u64)).is_ok() && f.take(64 << 10).read_to_end(&mut new).is_ok() && new.len() >= 4 {
            head.resize(o as usize, 0);
            head.extend_from_slice(&new);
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
        self.all(kind, id).into_iter().next()
    }

    fn all(&self, kind: u32, id: Option<u32>) -> Vec<&'a [u8]> {
        let mut out = Vec::new();
        let _ = self.each(kind, id, &mut out);
        out
    }

    fn each(&self, kind: u32, id: Option<u32>, out: &mut Vec<&'a [u8]>) -> Option<()> {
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
            for k in 0..if t == (kind | 0x8000) { n.min(4096) } else { 0 } {
                let e = p + k * 12;
                let rid = u16_at(d, e + 6)? as u32;
                if id.is_none_or(|id| rid == (id | 0x8000)) {
                    let off = (u16_at(d, e)? as usize) << shift;
                    let len = (u16_at(d, e + 2)? as usize) << shift;
                    out.extend(d.get(off..off + len).or_else(|| d.get(off..)));
                }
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

/// The best image of an icon group (GRPICONDIR: the same in PE and NE programs) that can be read, as PNG bytes, given a
/// lookup for its images by id.
fn group_png<'a>(group: &[u8], images_by_id: impl Fn(u32) -> Vec<&'a [u8]>) -> Option<Vec<u8>> {
    let count = u16_at(group, 4)? as usize;
    // GRPICONDIRENTRY: width, height, colours, reserved, planes, bit count, bytes, id (14 bytes each)
    let mut all: Vec<(u32, u16, u32)> = (0..count.min(64)).filter_map(|k| {
        let entry = group.get(6 + k * 14..6 + k * 14 + 14)?;
        Some((if entry[0] == 0 { 256 } else { entry[0] as u32 }, u16_at(entry, 6)?, u16_at(entry, 12)? as u32))
    }).collect();
    all.sort_by_key(|(w, bits, _)| std::cmp::Reverse((*w, *bits)));
    all.into_iter().flat_map(|(_, _, id)| images_by_id(id)).find_map(image_png)
}

/// One image of an icon: a PNG, or a bitmap without its file header, twice as high as it is for the mask under it.
fn image_png(img: &[u8]) -> Option<Vec<u8>> {
    if img.starts_with(b"\x89PNG") {
        return image::load_from_memory_with_format(img, image::ImageFormat::Png).is_ok().then(|| img.to_vec());
    }
    let size = u32_at(img, 0)? as usize;
    // (an OS/2 one's header is shorter, and so are its colours)
    let (w, h, bits, used, each) = match size {
        12 => (u16_at(img, 4)? as usize, u16_at(img, 6)? as usize, u16_at(img, 10)? as usize, 0, 3),
        40..=124 => (u32_at(img, 4)? as usize, (u32_at(img, 8)? as i32).unsigned_abs() as usize, u16_at(img, 14)? as usize, u32_at(img, 32)? as usize, 4),
        _ => return None,
    };
    let h = h / 2;
    if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) || ![1, 4, 8, 16, 24, 32].contains(&bits) {
        return None;
    }
    // (compressed ones aren't in icons; 3: only says which bits are which colour)
    let compression = if size == 12 { 0 } else { u32_at(img, 16)? };
    if ![0, 3].contains(&compression) {
        return None;
    }
    let colours = if bits > 8 { used.min(256) } else if used == 0 || used > 1 << bits { 1 << bits } else { used };
    let palette = img.get(size + if compression == 3 && size == 40 { 12 } else { 0 }..)?;
    let pixels = palette.get(colours * each..)?;
    let row = |b: usize| (w * b).div_ceil(32) * 4;
    let mask = pixels.get(row(bits) * h..);
    let pixels = pixels.get(..row(bits) * h)?;
    // (32 bits have their own transparency, which old programs left empty)
    let clear = bits != 32 || pixels.chunks_exact(4).all(|p| p[3] == 0);
    let mut out = image::RgbaImage::new(w as u32, h as u32);
    for (x, y, p) in out.enumerate_pixels_mut() {
        let (x, y) = (x as usize, h - 1 - y as usize);
        let line = &pixels[y * row(bits)..];
        let (b, g, r, a) = match bits {
            32 | 24 => (line[x * bits / 8], line[x * bits / 8 + 1], line[x * bits / 8 + 2], if clear { 255 } else { line[x * 4 + 3] }),
            16 => {
                let v = u16_at(line, x * 2)? as u32;
                let c = |s: u32| ((v >> s & 31) * 255 / 31) as u8;
                (c(0), c(5), c(10), 255)
            }
            _ => {
                let i = line[x * bits / 8] as usize >> (8 - bits - x * bits % 8) & ((1 << bits) - 1);
                let c = palette.get(i * each..i * each + 3).filter(|_| i < colours).unwrap_or(&[0, 0, 0]);
                (c[0], c[1], c[2], 255)
            }
        };
        let hidden = clear && mask.and_then(|m| m.get(y * row(1) + x / 8)).is_some_and(|m| m >> (7 - x % 8) & 1 == 1);
        *p = image::Rgba([r, g, b, if hidden { 0 } else { a }]);
    }
    // (nothing to see isn't an icon)
    if out.pixels().all(|p| p[3] == 0) {
        return None;
    }
    let mut png = std::io::Cursor::new(Vec::new());
    out.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// The best image of an .ico file that can be read, as PNG bytes.
pub fn ico_png(d: &[u8]) -> Option<Vec<u8>> {
    if d.get(..4)? != [0, 0, 1, 0] {
        // (some are pictures of another kind with this name)
        let png = image::load_from_memory(d).ok()?;
        let mut out = std::io::Cursor::new(Vec::new());
        png.write_to(&mut out, image::ImageFormat::Png).ok()?;
        return Some(out.into_inner());
    }
    let mut all: Vec<(u32, u16, &[u8])> = (0..u16_at(d, 4)?.min(64) as usize).filter_map(|k| {
        let e = d.get(6 + k * 16..6 + k * 16 + 16)?;
        let (len, at) = (u32_at(e, 8)? as usize, u32_at(e, 12)? as usize);
        Some((if e[0] == 0 { 256 } else { e[0] as u32 }, u16_at(e, 6)?, d.get(at..at.checked_add(len)?).or_else(|| d.get(at..))?))
    }).collect();
    all.sort_by_key(|(w, bits, _)| std::cmp::Reverse((*w, *bits)));
    all.into_iter().find_map(|(_, _, img)| image_png(img))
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
            let groups = ne.all(RT_GROUP_ICON, id);
            if groups.is_empty() {
                // a Windows 1.x or 2.x program's: icons came in groups with 3.0
                return ne.all(RT_ICON, id).into_iter().find_map(old_icon_png);
            }
            return groups.into_iter().find_map(|g| group_png(g, |i| ne.all(RT_ICON, Some(i))));
        }
    }
    let r = rsrc(f)?;
    // the first group is the one Windows shows; the next ones, if nothing of it can be read
    r.first(RT_GROUP_ICON, id, MOST_GROUPS).into_iter().find_map(|g| group_png(g, |i| r.all(RT_ICON, Some(i))))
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

/// A small icon (a Windows 3.x one is 32 pixels) made bigger, its pixels kept square and sharp rather than blurred
/// when the library shows it large.
pub fn sharp(png: Vec<u8>) -> Vec<u8> {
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

    /// A minimal PE32+ with one resource section: its icon groups (each the ids of its images) and the images (id, its
    /// bytes in each language).
    fn program(groups: &[(u32, &[(u16, u8, u16)])], images: &[(u32, &[&[u8]])]) -> Vec<u8> {
        let mut d = vec![0u8; 0x400];
        d[0..2].copy_from_slice(b"MZ");
        d[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        d[0x80..0x84].copy_from_slice(b"PE\0\0");
        d[0x86..0x88].copy_from_slice(&1u16.to_le_bytes()); // one section
        d[0x94..0x96].copy_from_slice(&240u16.to_le_bytes()); // optional header size
        let opt = 0x98;
        d[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        let rva = 0x1000u32;
        d[opt + 112 + 16..opt + 112 + 20].copy_from_slice(&rva.to_le_bytes());
        // the resources: a folder of types, each with one of ids, each with one of languages, whose entries say where the data is
        let sub = 0x8000_0000u32;
        let groups: Vec<(u32, Vec<u8>)> = groups.iter().map(|(id, of)| {
            let mut g = vec![0, 0, 1, 0, of.len() as u8, 0];
            of.iter().for_each(|(id, w, bits)| {
                g.extend([*w, *w, 0, 0, 1, 0]);
                g.extend(bits.to_le_bytes());
                g.extend([0; 4]);
                g.extend(id.to_le_bytes());
            });
            (*id, g)
        }).collect();
        let types: [(u32, Vec<(u32, Vec<&[u8]>)>); 2] = [(RT_ICON, images.iter().map(|(i, l)| (*i, l.to_vec())).collect()),
                                                       (RT_GROUP_ICON, groups.iter().map(|(i, g)| (*i, vec![g.as_slice()])).collect())];
        let mut s = vec![0u8; 32];
        s[14] = 2;
        let entry = |s: &mut Vec<u8>, at: usize, id: u32, to: u32| {
            s[at..at + 4].copy_from_slice(&id.to_le_bytes());
            s[at + 4..at + 8].copy_from_slice(&to.to_le_bytes());
        };
        for (t, (kind, ids)) in types.iter().enumerate() {
            let at = s.len();
            entry(&mut s, 16 + t * 8, *kind, sub | at as u32);
            s.resize(at + 16 + ids.len() * 8, 0);
            // (ids from 0x80000000 on are names)
            s[at + 14] = ids.len() as u8;
            for (i, (id, langs)) in ids.iter().enumerate() {
                let l = s.len();
                entry(&mut s, at + 16 + i * 8, *id, sub | l as u32);
                s.resize(l + 16 + langs.len() * 8, 0);
                s[l + 14] = langs.len() as u8;
                for (k, data) in langs.iter().enumerate() {
                    let e = s.len();
                    entry(&mut s, l + 16 + k * 8, 0x407 + k as u32, e as u32);
                    s.extend((rva + e as u32 + 16).to_le_bytes());
                    s.extend((data.len() as u32).to_le_bytes());
                    s.extend([0; 8]);
                    s.extend_from_slice(data);
                    s.resize(s.len().next_multiple_of(8), 0);
                }
            }
        }
        let sec = opt + 240;
        d[sec..sec + 5].copy_from_slice(b".rsrc");
        for (at, v) in [(8, s.len() as u32), (12, rva), (16, s.len() as u32), (20, 0x400)] {
            d[sec + at..sec + at + 4].copy_from_slice(&v.to_le_bytes());
        }
        d.extend(s);
        d
    }

    fn exe_with_icon(png: &[u8]) -> Vec<u8> {
        program(&[(1, &[(1, 0, 32)])], &[(1, &[png])])
    }

    fn a_png(colour: [u8; 4]) -> Vec<u8> {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(8, 8, image::Rgba(colour)).write_to(&mut png, image::ImageFormat::Png).unwrap();
        png.into_inner()
    }

    /// An 8 by 8 bitmap icon, red, with its top left pixel clear.
    fn bitmap(bits: usize) -> Vec<u8> {
        let mut b = Vec::new();
        for v in [40u32, 8, 16] {
            b.extend(v.to_le_bytes());
        }
        b.extend([1, 0, bits as u8, 0]);
        b.resize(40, 0);
        if bits <= 8 {
            // (colour 1 is red)
            b.extend([0, 0, 0, 0, 0, 0, 255, 0]);
            b.resize(40 + (4 << bits), 0);
        }
        let row: Vec<u8> = match bits {
            1 => vec![0xff, 0, 0, 0],
            4 => vec![0x11; 4],
            8 => vec![1; 8],
            16 => [0u8, 0x7c].repeat(8),
            24 => [0, 0, 255].repeat(8),
            _ => [0, 0, 255, 0].repeat(8),
        };
        (0..8).for_each(|_| b.extend(&row));
        (0..8).for_each(|y| b.extend([if y == 7 { 0x80 } else { 0 }, 0, 0, 0]));
        b
    }

    fn colours(png: &[u8]) -> [[u8; 4]; 2] {
        let i = image::load_from_memory(png).unwrap().to_rgba8();
        [i.get_pixel(0, 0).0, i.get_pixel(5, 5).0]
    }

    /// Every way an icon was ever stored, and what is left of a damaged one.
    #[test]
    fn old_and_odd_icons() {
        const RED: [u8; 4] = [255, 0, 0, 255];
        let of = |d: Vec<u8>| icon_png(&mut std::io::Cursor::new(d));
        for bits in [1, 4, 8, 16, 24, 32] {
            let b = bitmap(bits);
            let got = of(program(&[(1, &[(1, 8, bits as u16)])], &[(1, &[&b])])).unwrap_or_else(|| panic!("{bits} bits"));
            assert_eq!((colours(&got)[0][3], colours(&got)[1]), (0, RED), "{bits} bits");
            // the same in a file of its own
            let mut ico = vec![0, 0, 1, 0, 1, 0, 8, 8, 0, 0, 1, 0, bits as u8, 0];
            ico.extend((b.len() as u32).to_le_bytes());
            ico.extend(22u32.to_le_bytes());
            ico.extend(&b);
            assert_eq!(colours(&ico_png(&ico).unwrap())[1], RED, "{bits} bits");
            // cut short at any place: no more than none
            (0..b.len()).for_each(|n| drop(of(program(&[(1, &[(1, 8, bits as u16)])], &[(1, &[&b[..n]])]))));
        }
        let (red, blue, broken) = (a_png(RED), a_png([0, 0, 255, 255]), &b"\x89PNG\r\n\x1a\nnothing"[..]);
        // the first group is the program's; the next one only if that can't be read
        assert_eq!(of(program(&[(1, &[(1, 8, 32)]), (2, &[(2, 8, 32)])], &[(1, &[&red]), (2, &[&blue])])), Some(red.clone()));
        assert_eq!(of(program(&[(1, &[(1, 8, 32)]), (2, &[(2, 8, 32)])], &[(1, &[broken]), (2, &[&blue])])), Some(blue.clone()));
        // a smaller image where the largest is damaged or isn't there, and another language's
        assert_eq!(of(program(&[(1, &[(1, 0, 32), (9, 64, 32), (2, 8, 32)])], &[(1, &[broken]), (2, &[&blue])])), Some(blue.clone()));
        assert_eq!(of(program(&[(1, &[(1, 8, 32)])], &[(1, &[broken, &red])])), Some(red.clone()));
        // a group with a name instead of a number
        let mut named = program(&[(0x8000_0100, &[(1, 8, 32)])], &[(1, &[&red])]);
        assert_eq!(of(named.clone()), Some(red.clone()));
        // its new header far behind a program for DOS
        named.splice(0x40..0x40, vec![0; 0x3000]);
        named[0x3c..0x40].copy_from_slice(&0x3080u32.to_le_bytes());
        let raw = 0x3000 + 0x98 + 240 + 20;
        named[raw..raw + 4].copy_from_slice(&0x3400u32.to_le_bytes());
        assert_eq!(of(named), Some(red));
        assert_eq!(of(program(&[], &[])), None);
    }

    /// A resource section whose directories lead back to themselves, or to many others many times over.
    #[test]
    fn a_resource_tree_that_never_ends() {
        let sub = 0x8000_0000u32;
        let dir = |entries: &[(u32, u32)]| {
            let mut d = vec![0u8; 16];
            d[14..16].copy_from_slice(&(entries.len() as u16).to_le_bytes());
            entries.iter().for_each(|(id, to)| d.extend([id.to_le_bytes(), to.to_le_bytes()].concat()));
            d
        };
        let started = std::time::Instant::now();
        // the type's directory has 4096 names, each leading to one directory of 64 that lead to itself
        let mut data = dir(&[(RT_GROUP_ICON, sub | 24)]);
        let names = 24 + 16 + 4096 * 8;
        data.extend(dir(&vec![(1, sub | names); 4096]));
        data.extend(dir(&vec![(1, sub | names); 64]));
        let r = Rsrc { data, root: 0, va: 0 };
        assert_eq!(r.find(RT_GROUP_ICON, None), None);
        assert!(r.all(RT_GROUP_ICON, Some(1)).is_empty());
        // and one whose every path ends in a leaf, of which only so many are given
        let mut data = dir(&[(RT_GROUP_ICON, sub | 24)]);
        data.extend(dir(&vec![(1, sub | names); 4096]));
        let leaf = names + 16 + 64 * 8;
        data.extend(dir(&vec![(1, leaf); 64]));
        data.extend([0u32.to_le_bytes(), 4u32.to_le_bytes()].concat());
        let r = Rsrc { data, root: 0, va: 0 };
        assert_eq!(r.all(RT_GROUP_ICON, None).len(), MOST_LEAVES);
        assert!(r.find(RT_GROUP_ICON, None).is_some());
        assert!(started.elapsed().as_secs() < 10);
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
        // one that Borland's DOS extender runs: a 16-bit program that uses its RTM
        let with = |module: &[u8]| {
            let mut x = ne.clone();
            x.resize(0xa0, 0);
            x[0x40 + 0x1e] = 2;
            x[0x40 + 0x28] = 0x40;
            x[0x40 + 0x2a] = 0x48;
            x[0x80..0x84].copy_from_slice(&[1, 0, 8, 0]);
            x[0x89..0x90].copy_from_slice(b"\x06KERNEL");
            x[0x90] = module.len() as u8;
            x[0x91..0x91 + module.len()].copy_from_slice(module);
            kind_of(&x, false)
        };
        assert_eq!((with(b"RTM"), with(b"USER")), (ExeKind::Dos, ExeKind::Win16));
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
