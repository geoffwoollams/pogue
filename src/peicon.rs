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

/// The largest image of the program's main icon, as PNG bytes.
pub fn icon_png(f: &mut (impl std::io::Read + std::io::Seek)) -> Option<Vec<u8>> {
    let r = rsrc(f)?;
    let group = r.find(RT_GROUP_ICON, None)?;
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
    let (_, _, id, dir) = best?;
    let img = r.find(RT_ICON, Some(id as u32))?;
    if img.starts_with(b"\x89PNG") {
        return Some(img.to_vec());
    }
    // a bitmap icon: wrap it in a one-image .ico and let the image crate read that
    let mut ico = vec![0, 0, 1, 0, 1, 0];
    ico.extend_from_slice(&dir[..8]);
    ico.extend_from_slice(&(img.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(img);
    let decoded = image::load_from_memory_with_format(&ico, image::ImageFormat::Ico).ok()?;
    let mut out = std::io::Cursor::new(Vec::new());
    decoded.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// Save the program's icon as a PNG file. False when it has none (or isn't a Windows program).
pub fn save_icon(exe: &Path, dest: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(exe) else { return false };
    let Some(png) = icon_png(&mut f) else { return false };
    crate::util::write_atomic(dest, &png).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn png_icon() {
        let mut png = Vec::new();
        image::DynamicImage::new_rgba8(4, 4).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let exe = exe_with_icon(&png);
        assert_eq!(icon_png(&mut std::io::Cursor::new(exe)), Some(png));
        assert_eq!(icon_png(&mut std::io::Cursor::new(b"MZ not really".to_vec())), None);
    }
}
