//! UDF (ECMA-167 as OSTA's UDF 1.02 to 2.60 profiles it): DVDs' and Blu-rays' file system, and the other half of
//! many DVDs whose ISO 9660 side is only a stub. Read: the anchor and volume descriptors (main sequence, else the
//! reserve one), the logical volume's partition maps (physical; sparable, remapping a rewritable disc's bad
//! packets; virtual, a recordable disc's allocation table; metadata, UDF 2.50 and later's, through its file or that
//! file's mirror), the file set, and file entries and extended ones with short, long or extended allocation
//! descriptors, continued in allocation extent descriptors, or their data kept inline.
use super::{push_run, safe_name, Data, Entry, Listing, Reader, SECTOR};
use std::collections::HashSet;
use std::path::PathBuf;

const TAG_AVDP: u16 = 2;
const TAG_PVD: u16 = 1;
const TAG_VDP: u16 = 3;
const TAG_PD: u16 = 5;
const TAG_LVD: u16 = 6;
const TAG_TD: u16 = 8;
const TAG_FSD: u16 = 256;
const TAG_FID: u16 = 257;
const TAG_AED: u16 = 258;
const TAG_IE: u16 = 259;
const TAG_FE: u16 = 261;
const TAG_EFE: u16 = 266;
/// A sparing table's header and as many entries as its count can say.
const LONGEST_SPARING: usize = 56 + 8 * 0xffff;

fn u16le(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
fn u64le(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

/// A descriptor's tag id, if its tag's checksum holds.
fn tag(b: &[u8]) -> Option<u16> {
    if b.len() < 16 {
        return None;
    }
    let sum = b[..16].iter().enumerate().filter(|(i, _)| *i != 4).fold(0u8, |s, (_, &v)| s.wrapping_add(v));
    (sum == b[4]).then(|| u16le(b, 0))
}

/// Whether the disc has UDF: an NSR02 or NSR03 descriptor in the volume recognition sequence after sector 16.
pub fn present(r: &mut Reader) -> bool {
    for i in 16..48 {
        let Ok(b) = r.bytes(i * SECTOR, 6) else { return false };
        match &b[1..6] {
            b"NSR02" | b"NSR03" => return true,
            b"BEA01" | b"BOOT2" | b"CD001" | b"CDW02" | b"TEA01" => {}
            _ => return false,
        }
    }
    false
}

/// OSTA compressed Unicode: 8 bits a character or 16 (big-endian) after the first byte giving which.
fn dchars(b: &[u8]) -> String {
    match b.first() {
        Some(8) | Some(254) => b[1..].iter().map(|&c| c as char).collect(),
        Some(16) | Some(255) => char::decode_utf16(b[1..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])))
            .map(|c| c.unwrap_or('_')).collect(),
        _ => String::new(),
    }
}

/// A fixed-size dstring field: its last byte is how much of it is used.
fn dstring(f: &[u8]) -> String {
    let n = *f.last().unwrap_or(&0) as usize;
    if n == 0 || n >= f.len() { String::new() } else { dchars(&f[..n]) }
}

#[derive(Debug)]
enum Map {
    Physical,
    /// Packets of `packet` blocks, some moved elsewhere on the disc: (first block, its new sector).
    Sparable { packet: u32, moved: Vec<(u32, u32)> },
    /// Virtual block n is the partition's block vat[n].
    Virtual { vat: Vec<u32> },
    /// Blocks are the metadata file's: where its bytes are.
    Metadata { file: Vec<(Option<u64>, u64)> },
}

/// A partition map: its partition's number, the map, and the map that reads the partition itself (its own index
/// when physical or sparable; else a physical map of the same partition, added for it if the volume has none).
#[derive(Debug)]
struct Part {
    num: u16,
    map: Map,
    under: usize,
    /// It reads its partition itself (physical or sparable).
    own: bool,
}

struct Udf {
    /// The logical block size.
    bs: u64,
    parts: Vec<Part>,
    /// Partition number to its first sector.
    starts: std::collections::HashMap<u16, u64>,
}

/// A file entry: its type (4 a directory, 5 a file, ...) and its data.
struct Node {
    ftype: u8,
    data: Data,
}

impl Udf {
    fn start(&self, part: usize) -> Result<u64, String> {
        let num = self.parts.get(part).ok_or_else(|| t!("a partition reference that isn't in the volume").to_string())?.num;
        self.starts.get(&num).copied().ok_or_else(|| t!("partition {num} isn't described on the disc", num))
    }

    /// Where `len` bytes from block `block` of partition reference `part` are, as runs of the track's data.
    fn locate(&self, part: usize, block: u32, len: u64) -> Result<Vec<(Option<u64>, u64)>, String> {
        let p = self.parts.get(part).ok_or_else(|| t!("a partition reference that isn't in the volume").to_string())?;
        let mut out = Vec::new();
        match &p.map {
            Map::Physical => push_run(&mut out, Some((self.start(part)? + block as u64) * self.bs), len),
            Map::Sparable { packet, moved } => {
                let start = self.start(part)?;
                let mut b = block as u64;
                let mut left = len;
                while left > 0 {
                    let first = b - b % *packet as u64;
                    let n = ((first + *packet as u64 - b) * self.bs).min(left);
                    let at = match moved.iter().find(|m| m.0 as u64 == first) {
                        Some(m) => (m.1 as u64 + (b - first)) * self.bs,
                        None => (start + b) * self.bs,
                    };
                    push_run(&mut out, Some(at), n);
                    left -= n;
                    b += n.div_ceil(self.bs);
                }
            }
            Map::Virtual { vat } => {
                let start = self.start(p.under)?;
                for i in 0..len.div_ceil(self.bs) {
                    let v = block as u64 + i;
                    let phys = *vat.get(v as usize).ok_or_else(|| t!("virtual block {v} isn't in the allocation table", v))?;
                    push_run(&mut out, Some((start + phys as u64) * self.bs), self.bs.min(len - i * self.bs));
                }
            }
            Map::Metadata { file } => {
                // the metadata file's bytes from block * bs on
                let (mut skip, mut left) = (block as u64 * self.bs, len);
                for &(pos, n) in file {
                    if left == 0 {
                        break;
                    }
                    if skip >= n {
                        skip -= n;
                        continue;
                    }
                    let take = (n - skip).min(left);
                    push_run(&mut out, pos.map(|p| p + skip), take);
                    left -= take;
                    skip = 0;
                }
                if left > 0 {
                    return Err(t!("metadata block {block} is past the metadata file's end", block));
                }
            }
        }
        Ok(out)
    }

    /// One block of partition reference `part`.
    fn block(&self, r: &mut Reader, part: usize, block: u32) -> Result<Vec<u8>, String> {
        self.read(r, &self.locate(part, block, self.bs)?)
    }

    fn read(&self, r: &mut Reader, runs: &[(Option<u64>, u64)]) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        for &(pos, len) in runs {
            match pos {
                Some(p) => out.extend(r.bytes(p, len as usize)?),
                None => out.resize(out.len() + len as usize, 0),
            }
        }
        Ok(out)
    }

    /// The file entry at block `block` of partition reference `part` (through indirect entries).
    fn node(&self, r: &mut Reader, part: usize, block: u32) -> Result<Node, String> {
        let (mut part, mut block) = (part, block);
        for _ in 0..8 {
            let b = self.block(r, part, block)?;
            let (lea_at, base) = match tag(&b) {
                Some(TAG_FE) => (168, 176),
                Some(TAG_EFE) => (208, 216),
                Some(TAG_IE) => {
                    block = u32le(&b, 40);
                    part = u16le(&b, 44) as usize;
                    continue;
                }
                t => return Err(t!("block {block} isn't a file entry (tag {tag})", block, tag = format!("{t:?}"))),
            };
            let size = u64le(&b, 56);
            let ftype = b[16 + 11];
            let ad_type = u16le(&b, 16 + 18) & 7;
            let (lea, lad) = (u32le(&b, lea_at) as usize, u32le(&b, lea_at + 4) as usize);
            let ads = b.get(base + lea..base + lea + lad).ok_or_else(|| t!("a file entry's allocation descriptors run past it").to_string())?.to_vec();
            let data = if ad_type == 3 {
                Data::Inline(ads[..(size as usize).min(ads.len())].to_vec())
            } else {
                Data::Extents(self.extents(r, ads, ad_type, part, size)?)
            };
            return Ok(Node { ftype, data });
        }
        Err(t!("too many indirect entries").into())
    }

    /// A file's data from its allocation descriptors (short ones are in the entry's own partition), `size` bytes.
    fn extents(&self, r: &mut Reader, mut ads: Vec<u8>, ad_type: u16, part: usize, size: u64) -> Result<Vec<(Option<u64>, u64)>, String> {
        let step = match ad_type { 0 => 8, 1 => 16, 2 => 20, _ => return Err(t!("allocation descriptors of type {ad_type}", ad_type)) };
        let mut out = Vec::new();
        let mut total = 0u64;
        let mut i = 0;
        let mut continued = 0;
        while i + step <= ads.len() && total < size {
            let a = &ads[i..i + step];
            i += step;
            let (raw, recorded, block, p) = match ad_type {
                0 => (u32le(a, 0), u32le(a, 0), u32le(a, 4), part),
                1 => (u32le(a, 0), u32le(a, 0), u32le(a, 4), u16le(a, 8) as usize),
                _ => (u32le(a, 0), u32le(a, 4), u32le(a, 12), u16le(a, 16) as usize),
            };
            let (kind, len) = (raw >> 30, (raw & 0x3fff_ffff) as u64);
            if len == 0 {
                break;
            }
            if kind == 3 {
                // the rest of the descriptors are in an allocation extent descriptor there
                continued += 1;
                if continued > 100_000 {
                    return Err(t!("allocation extent descriptors loop").into());
                }
                // (one takes a block at most)
                let b = self.read(r, &self.locate(p, block, len.clamp(24, self.bs))?)?;
                if tag(&b) != Some(TAG_AED) {
                    return Err(t!("block {block} isn't an allocation extent descriptor", block));
                }
                let n = u32le(&b, 20) as usize;
                ads = b.get(24..24 + n).ok_or_else(|| t!("an allocation extent descriptor runs past its extent").to_string())?.to_vec();
                i = 0;
                continue;
            }
            let len = len.min(size - total);
            let rec = if kind == 0 { ((recorded & 0x3fff_ffff) as u64).min(len) } else { 0 };
            for (pos, n) in if rec > 0 { self.locate(p, block, rec)? } else { vec![] } {
                push_run(&mut out, pos, n);
            }
            push_run(&mut out, None, len - rec);
            total += len;
        }
        push_run(&mut out, None, size - total);
        Ok(out)
    }

    /// A directory's files and folders, and theirs, into `out`.
    #[allow(clippy::too_many_arguments)]
    fn walk(&self, r: &mut Reader, dir: &Node, at: PathBuf, depth: usize, seen: &mut HashSet<(usize, u32)>, out: &mut Vec<Entry>) -> Result<(), String> {
        let b = dir.data.read_all(r, 64 << 20)?;
        let mut pos = 0;
        let mut dirs = Vec::new();
        while pos + 38 <= b.len() {
            if tag(&b[pos..]) != Some(TAG_FID) {
                break;
            }
            let (chars, lfi, liu) = (b[pos + 18], b[pos + 19] as usize, u16le(&b, pos + 36) as usize);
            let (block, part) = (u32le(&b, pos + 24), u16le(&b, pos + 28) as usize);
            let name = b.get(pos + 38 + liu..pos + 38 + liu + lfi).map(dchars).unwrap_or_default();
            pos += (38 + liu + lfi + 3) & !3;
            // deleted, or the parent
            if chars & 0x0c != 0 {
                continue;
            }
            let Some(name) = safe_name(&name) else { continue };
            let node = self.node(r, part, block).map_err(|e| format!("{}: {e}", at.join(&name).display()))?;
            let path = at.join(&name);
            match node.ftype {
                4 => {
                    out.push(Entry { path: path.clone(), dir: true, data: Data::Extents(vec![]) });
                    if depth < 64 && seen.insert((part, block)) {
                        dirs.push((node, path));
                    }
                }
                // a file (0: of no stated type, as some writers leave it)
                0 | 5 => out.push(Entry { path, dir: false, data: node.data }),
                // links, stream directories and the like aren't installed from
                _ => {}
            }
        }
        for (node, path) in dirs {
            self.walk(r, &node, path, depth + 1, seen, out)?;
        }
        Ok(())
    }
}

/// The volume descriptor sequence's partitions and logical volume, from the anchor at sector 256 (or the disc's
/// last sector, or 256 before it), the main sequence first, else the reserve one.
fn volume(r: &mut Reader) -> Result<(Vec<u8>, Vec<Vec<u8>>, String), String> {
    let last = r.sectors().saturating_sub(1);
    let anchor = [256, last, last.saturating_sub(256)].into_iter()
        .find_map(|s| r.bytes(s * SECTOR, 512).ok().filter(|b| tag(b) == Some(TAG_AVDP)))
        .ok_or_else(|| t!("it has no UDF anchor").to_string())?;
    let mut why = String::new();
    for (len_at, loc_at) in [(16, 20), (24, 28)] {
        let (mut len, mut loc) = (u32le(&anchor, len_at) as u64, u32le(&anchor, loc_at) as u64);
        let mut lvd: Option<Vec<u8>> = None;
        let mut pds: Vec<Vec<u8>> = Vec::new();
        let mut pvd_label = String::new();
        let mut n = 0;
        while len >= SECTOR && n < 512 {
            n += 1;
            let Ok(b) = r.bytes(loc * SECTOR, SECTOR as usize) else { break };
            match tag(&b) {
                Some(TAG_TD) | None => break,
                Some(TAG_VDP) => {
                    (len, loc) = (u32le(&b, 20) as u64, u32le(&b, 24) as u64);
                    continue;
                }
                Some(TAG_PVD) if pvd_label.is_empty() => pvd_label = dstring(&b[24..56]),
                Some(TAG_PD) => {
                    // the latest of a partition's descriptors (by sequence number) counts
                    let num = u16le(&b, 22);
                    match pds.iter_mut().find(|d| u16le(d, 22) == num) {
                        Some(d) if u32le(d, 16) >= u32le(&b, 16) => {}
                        Some(d) => *d = b,
                        None => pds.push(b),
                    }
                }
                Some(TAG_LVD) if lvd.as_ref().map(|l| u32le(l, 16) < u32le(&b, 16)).unwrap_or(true) => lvd = Some(b),
                _ => {}
            }
            len -= SECTOR;
            loc += 1;
        }
        match lvd {
            Some(l) if !pds.is_empty() => return Ok((l, pds, pvd_label)),
            _ => why = t!("its volume descriptors have no logical volume or partition").into(),
        }
    }
    Err(why)
}

pub fn list(r: &mut Reader) -> Result<Listing, String> {
    let (lvd, pds, pvd_label) = volume(r)?;
    let bs = u32le(&lvd, 212) as u64;
    if bs != SECTOR {
        return Err(t!("its logical blocks are {bs} bytes", bs));
    }
    let revision = u16le(&lvd, 216 + 24);
    let label = Some(dstring(&lvd[84..212])).filter(|l| !l.trim().is_empty()).unwrap_or(pvd_label).trim().to_string();
    let mut udf = Udf { bs, parts: Vec::new(), starts: pds.iter().map(|d| (u16le(d, 22), u32le(d, 188) as u64)).collect() };

    // the partition maps
    let count = u32le(&lvd, 268) as usize;
    let mut at = 440;
    let mut pending = Vec::new();
    for i in 0..count {
        let (ty, len) = (*lvd.get(at).ok_or_else(|| t!("its partition maps run past their descriptor").to_string())?, *lvd.get(at + 1).unwrap_or(&0) as usize);
        let m = lvd.get(at..at + len).filter(|_| len >= 6).ok_or_else(|| t!("a partition map runs past its descriptor").to_string())?;
        match ty {
            1 => udf.parts.push(Part { num: u16le(m, 4), map: Map::Physical, under: i, own: true }),
            2 if len >= 40 => {
                let ident = String::from_utf8_lossy(&m[5..28]).trim_end_matches('\0').to_string();
                let num = u16le(m, 38);
                udf.parts.push(Part { num, map: Map::Physical, under: i, own: false });
                if len < 48 && ident != "*UDF Virtual Partition" {
                    return Err(t!("a partition map runs past its descriptor").into());
                }
                match ident.as_str() {
                    "*UDF Sparable Partition" => {
                        let (packet, tables, table_len) = (u16le(m, 40) as u32, m[42] as usize, u32le(m, 44) as usize);
                        let locs: Vec<u32> = (0..tables.min(4)).filter_map(|k| m.get(48 + 4 * k..52 + 4 * k).map(|b| u32le(b, 0))).collect();
                        let moved = locs.iter().find_map(|&loc| {
                            let t = r.bytes(loc as u64 * SECTOR, table_len.clamp(56, LONGEST_SPARING)).ok()?;
                            (tag(&t) == Some(0) && &t[17..35] == b"*UDF Sparing Table").then(|| {
                                (0..u16le(&t, 48) as usize).filter_map(|k| t.get(56 + 8 * k..64 + 8 * k))
                                    .map(|e| (u32le(e, 0), u32le(e, 4))).filter(|e| e.0 < 0xffff_fff0).collect::<Vec<_>>()
                            })
                        }).ok_or_else(|| t!("its sparing tables can't be read").to_string())?;
                        udf.parts[i].map = Map::Sparable { packet: packet.max(1), moved };
                        udf.parts[i].own = true;
                    }
                    "*UDF Virtual Partition" => pending.push((i, ident, 0, 0)),
                    "*UDF Metadata Partition" => pending.push((i, ident, u32le(m, 40), u32le(m, 44))),
                    other => return Err(t!("a partition map of a kind not known here ({other})", other)),
                }
            }
            _ => return Err(t!("a partition map of type {ty}", ty)),
        }
        at += len;
    }
    // virtual and metadata partitions read through a physical map of their partition
    for (i, ident, file, mirror) in pending {
        let num = udf.parts[i].num;
        let under = match udf.parts.iter().position(|p| p.num == num && p.own) {
            Some(u) => u,
            None => {
                udf.parts.push(Part { num, map: Map::Physical, under: udf.parts.len(), own: true });
                udf.parts.len() - 1
            }
        };
        udf.parts[i].under = under;
        if ident == "*UDF Metadata Partition" {
            let file = [file, mirror].into_iter().find_map(|b| udf.node(r, under, b).ok().map(|n| n.data))
                .ok_or_else(|| t!("neither its metadata file nor that file's mirror can be read").to_string())?;
            let Data::Extents(file) = file else { return Err(t!("its metadata file is kept inline").into()) };
            udf.parts[i].map = Map::Metadata { file };
        } else {
            udf.parts[i].map = Map::Virtual { vat: vat(&udf, r, under)? };
        }
    }

    // the file set, and its root directory
    let (fsd_block, fsd_part) = (u32le(&lvd, 252), u16le(&lvd, 256) as usize);
    let fsd = udf.block(r, fsd_part, fsd_block)?;
    if tag(&fsd) != Some(TAG_FSD) {
        return Err(t!("its file set descriptor isn't where the volume says").into());
    }
    let (root_block, root_part) = (u32le(&fsd, 404), u16le(&fsd, 408) as usize);
    let root = udf.node(r, root_part, root_block)?;
    let mut entries = Vec::new();
    let mut seen = HashSet::from([(root_part, root_block)]);
    udf.walk(r, &root, PathBuf::new(), 0, &mut seen, &mut entries)?;
    Ok(Listing { label, fs: format!("UDF {}.{:02x}", revision >> 8, revision & 0xff), entries })
}

/// A recordable disc's virtual allocation table: in the file entry at (or near) the disc's last recorded sector (an
/// image may have blank space after it),
/// of file type 248 (UDF 2.00 and later: a header, then the table), or for UDF 1.50 of no type, its table ending in
/// "*UDF Virtual Alloc Tbl" and the previous table's place.
fn vat(udf: &Udf, r: &mut Reader, under: usize) -> Result<Vec<u32>, String> {
    let start = udf.start(under)?;
    let last = r.last_written().ok_or_else(|| t!("the image is blank").to_string())?;
    for s in (last.saturating_sub(512)..=last).rev() {
        let Some(block) = s.checked_sub(start) else { break };
        let Ok(node) = udf.node(r, under, block as u32) else { continue };
        let Ok(b) = node.data.read_all(r, 64 << 20) else { continue };
        let entries = match node.ftype {
            248 if b.len() >= 2 => &b[(u16le(&b, 0) as usize).min(b.len())..],
            0 if b.len() >= 36 && &b[b.len() - 35..b.len() - 13] == b"*UDF Virtual Alloc Tbl" => &b[..b.len() - 36],
            _ => continue,
        };
        return Ok(entries.chunks_exact(4).map(|c| u32le(c, 0)).collect());
    }
    Err(t!("its virtual allocation table can't be found").into())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    const S: usize = SECTOR as usize;

    /// The partitions a test image is made with.
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Kind {
        Physical,
        Metadata,
        Sparable,
        Virtual,
    }

    fn set_tag(img: &mut [u8], sector: usize, id: u16, loc: u32) {
        let b = &mut img[sector * S..][..S];
        b[0..2].copy_from_slice(&id.to_le_bytes());
        b[2..4].copy_from_slice(&3u16.to_le_bytes());
        b[12..16].copy_from_slice(&loc.to_le_bytes());
        b[4] = 0;
        b[4] = b[..16].iter().enumerate().filter(|(i, _)| *i != 4).fold(0u8, |s, (_, &v)| s.wrapping_add(v));
    }

    fn dstr(s: &str, size: usize) -> Vec<u8> {
        let mut v = vec![0u8; size];
        v[0] = 8;
        v[1..1 + s.len()].copy_from_slice(s.as_bytes());
        v[size - 1] = (s.len() + 1) as u8;
        v
    }

    fn long_ad(len: u32, block: u32, part: u16) -> Vec<u8> {
        let mut v = vec![0u8; 16];
        v[0..4].copy_from_slice(&len.to_le_bytes());
        v[4..8].copy_from_slice(&block.to_le_bytes());
        v[8..10].copy_from_slice(&part.to_le_bytes());
        v
    }

    fn short_ad(len: u32, block: u32) -> Vec<u8> {
        let mut v = vec![0u8; 8];
        v[0..4].copy_from_slice(&len.to_le_bytes());
        v[4..8].copy_from_slice(&block.to_le_bytes());
        v
    }

    fn fid(name: &str, chars: u8, block: u32, part: u16) -> Vec<u8> {
        let n: Vec<u8> = if name.is_empty() { vec![] } else { std::iter::once(16).chain(name.encode_utf16().flat_map(|c| c.to_be_bytes())).collect() };
        let mut v = vec![0u8; (38 + n.len() + 3) & !3];
        v[0..2].copy_from_slice(&TAG_FID.to_le_bytes());
        v[2..4].copy_from_slice(&3u16.to_le_bytes());
        v[18] = chars;
        v[19] = n.len() as u8;
        v[20..36].copy_from_slice(&long_ad(S as u32, block, part));
        v[38..38 + n.len()].copy_from_slice(&n);
        v[4] = v[..16].iter().enumerate().filter(|(i, _)| *i != 4).fold(0u8, |s, (_, &x)| s.wrapping_add(x));
        v
    }

    /// A UDF-only image (no ISO 9660) with Setup.exe, Data/ReadMe.txt (inline) and Data/big.dat (an extended file
    /// entry: a recorded extent, an unrecorded one, and the last continued in an allocation extent descriptor).
    pub fn image(kind: Kind) -> Vec<u8> {
        let part_start = 300usize;
        // (blank space after sector 699, as a padded image of a recordable disc has)
        let mut img = vec![0u8; 900 * S];
        for (i, id) in [b"BEA01", b"NSR03", b"TEA01"].iter().enumerate() {
            img[(16 + i) * S + 1..][..5].copy_from_slice(*id);
        }
        // anchor, then the main sequence: primary, partition, logical volume, terminator
        img[256 * S + 16..][..4].copy_from_slice(&(16 * S as u32).to_le_bytes());
        img[256 * S + 20..][..4].copy_from_slice(&32u32.to_le_bytes());
        set_tag(&mut img, 256, TAG_AVDP, 256);
        img[32 * S + 24..][..32].copy_from_slice(&dstr("PVD NAME", 32));
        set_tag(&mut img, 32, TAG_PVD, 32);
        img[33 * S + 188..][..4].copy_from_slice(&(part_start as u32).to_le_bytes());
        img[33 * S + 192..][..4].copy_from_slice(&390u32.to_le_bytes());
        set_tag(&mut img, 33, TAG_PD, 33);
        // the structures (file set, entries, folders) are at block k of the partition `icb`: where that is on disc
        let (icb, sector_of): (u16, Box<dyn Fn(usize) -> usize>) = match kind {
            Kind::Physical => (0, Box::new(move |k| part_start + k)),
            Kind::Metadata => (1, Box::new(move |k| part_start + 60 + k)),
            Kind::Sparable => (0, Box::new(|k| 600 + k)),
            Kind::Virtual => (1, Box::new(move |k| part_start + 150 + k)),
        };
        let lvd = 34 * S;
        img[lvd + 84..][..128].copy_from_slice(&dstr("UDF Game", 128));
        img[lvd + 212..][..4].copy_from_slice(&(S as u32).to_le_bytes());
        img[lvd + 216 + 1..][..19].copy_from_slice(b"*OSTA UDF Compliant");
        img[lvd + 216 + 24..][..2].copy_from_slice(&0x250u16.to_le_bytes());
        img[lvd + 248..][..16].copy_from_slice(&long_ad(S as u32, 0, icb));
        let mut maps = vec![1u8, 6, 1, 0, 0, 0];
        let type2 = |ident: &[u8]| {
            let mut m = vec![0u8; 64];
            m[0] = 2;
            m[1] = 64;
            m[5..5 + ident.len()].copy_from_slice(ident);
            m
        };
        match kind {
            Kind::Physical => {}
            Kind::Metadata => {
                let mut m = type2(b"*UDF Metadata Partition");
                m[40..44].copy_from_slice(&999u32.to_le_bytes()); // a broken main file: the mirror is read
                m[44..48].copy_from_slice(&50u32.to_le_bytes());
                maps.extend(m);
            }
            Kind::Sparable => {
                let mut m = type2(b"*UDF Sparable Partition");
                m[40..42].copy_from_slice(&32u16.to_le_bytes());
                m[42] = 1;
                m[44..48].copy_from_slice(&(S as u32).to_le_bytes());
                m[48..52].copy_from_slice(&40u32.to_le_bytes());
                maps = m;
                // packet 0 (blocks 0 to 31) moved to sector 600
                let t = 40 * S;
                img[t + 17..][..18].copy_from_slice(b"*UDF Sparing Table");
                img[t + 48..][..2].copy_from_slice(&1u16.to_le_bytes());
                img[t + 56..][..4].copy_from_slice(&0u32.to_le_bytes());
                img[t + 60..][..4].copy_from_slice(&600u32.to_le_bytes());
                set_tag(&mut img, 40, 0, 40);
            }
            Kind::Virtual => maps.extend(type2(b"*UDF Virtual Partition")),
        }
        img[lvd + 264..][..4].copy_from_slice(&(maps.len() as u32).to_le_bytes());
        img[lvd + 268..][..4].copy_from_slice(&(if maps.len() > 64 { 2u32 } else { 1 }).to_le_bytes());
        img[lvd + 440..][..maps.len()].copy_from_slice(&maps);
        set_tag(&mut img, 34, TAG_LVD, 34);
        set_tag(&mut img, 35, TAG_TD, 35);

        // file entries: (structure block, file type, info length, allocation descriptor type, descriptors), extended
        // when `ext`
        let fe = |img: &mut Vec<u8>, k: usize, ftype: u8, size: u64, ad: u16, ads: &[u8], ext: bool| {
            let s = sector_of(k);
            let b = &mut img[s * S..][..S];
            b[16 + 11] = ftype;
            b[16 + 18..16 + 20].copy_from_slice(&ad.to_le_bytes());
            b[56..64].copy_from_slice(&size.to_le_bytes());
            let (lea, base) = if ext { (208, 216) } else { (168, 176) };
            b[lea + 4..lea + 8].copy_from_slice(&(ads.len() as u32).to_le_bytes());
            b[base..base + ads.len()].copy_from_slice(ads);
            set_tag(img, s, if ext { TAG_EFE } else { TAG_FE }, k as u32);
        };
        // file set: root at structure block 1
        let s = sector_of(0);
        img[s * S + 400..][..16].copy_from_slice(&long_ad(S as u32, 1, icb));
        set_tag(&mut img, s, TAG_FSD, 0);
        // root: its folder's records in block 2 (a short descriptor: the entry's own partition)
        let root: Vec<u8> = [fid("", 8, 1, icb), fid("Setup.exe", 0, 3, icb), fid("Data", 2, 5, icb), fid("gone.txt", 4, 6, icb)].concat();
        img[sector_of(2) * S..][..root.len()].copy_from_slice(&root);
        fe(&mut img, 1, 4, root.len() as u64, 0, &short_ad(root.len() as u32, 2), false);
        // Setup.exe: its data at block 100 of the physical partition (reference 0), a long descriptor
        fe(&mut img, 3, 5, 3, 1, &long_ad(3, 100, 0), false);
        img[(part_start + 100) * S..][..3].copy_from_slice(b"MZ!");
        // Data: its records kept inline
        let data: Vec<u8> = [fid("", 8, 1, icb), fid("ReadMe.txt", 0, 6, icb), fid("big.dat", 0, 7, icb)].concat();
        fe(&mut img, 5, 4, data.len() as u64, 3, &data, false);
        fe(&mut img, 6, 5, 5, 3, b"hello", false);
        // big.dat: 2048 bytes at block 101, 2048 unrecorded, then 2 bytes at block 102 listed in an allocation extent
        // descriptor at structure block 8
        let ads = [long_ad(S as u32, 101, 0), long_ad((1 << 30) | S as u32, 0, 0), long_ad((3 << 30) | S as u32, 8, icb)].concat();
        fe(&mut img, 7, 5, 2 * S as u64 + 2, 1, &ads, true);
        let aed = sector_of(8) * S;
        let rest = long_ad(2, 102, 0);
        img[aed + 20..][..4].copy_from_slice(&(rest.len() as u32).to_le_bytes());
        img[aed + 24..][..rest.len()].copy_from_slice(&rest);
        set_tag(&mut img, sector_of(8), TAG_AED, 8);
        img[(part_start + 101) * S..][..S].fill(b'a');
        img[(part_start + 102) * S..][..2].copy_from_slice(b"bb");

        match kind {
            Kind::Metadata => {
                // the metadata file's (mirror's) entry at physical block 50: its blocks are physical 60 to 79
                let b = (part_start + 50) * S;
                img[b + 16 + 11] = 251;
                img[b + 56..b + 64].copy_from_slice(&(20 * S as u64).to_le_bytes());
                img[b + 168 + 4..b + 176].copy_from_slice(&8u32.to_le_bytes());
                img[b + 176..b + 184].copy_from_slice(&short_ad(20 * S as u32, 60));
                set_tag(&mut img, part_start + 50, TAG_FE, 50);
            }
            Kind::Virtual => {
                // the allocation table in the last sector: virtual block k is physical block 150 + k
                let mut t = vec![0u8; 152];
                t[0..2].copy_from_slice(&152u16.to_le_bytes());
                for k in 0..20u32 {
                    t.extend((150 + k).to_le_bytes());
                }
                let s = 699;
                let b = s * S;
                img[b + 16 + 11] = 248;
                img[b + 16 + 18] = 3;
                img[b + 56..b + 64].copy_from_slice(&(t.len() as u64).to_le_bytes());
                img[b + 168 + 4..b + 176].copy_from_slice(&(t.len() as u32).to_le_bytes());
                img[b + 176..b + 176 + t.len()].copy_from_slice(&t);
                set_tag(&mut img, s, TAG_FE, (s - part_start) as u32);
            }
            _ => {}
        }
        img
    }

    /// Lengths far past any structure's, in raw sectors, where room for a read is made at once.
    #[test]
    fn huge_lengths() {
        let dir = super::super::tests::temp("udf-huge");
        let path = dir.join("huge.bin");
        let mut img = image(Kind::Sparable);
        img[34 * S + 440 + 44..][..4].copy_from_slice(&u32::MAX.to_le_bytes());
        std::fs::write(&path, super::super::tests::raw(&img, 1, 2352)).unwrap();
        let mut r = Reader::open(super::super::track(&path).unwrap()).unwrap();
        assert_eq!(list(&mut r).unwrap().entries.len(), 4);
        assert!(r.bytes(0, u32::MAX as usize).is_err());
        assert!(r.bytes(u64::MAX, 2).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn udf_kinds() {
        let dir = super::super::tests::temp("udf");
        for kind in [Kind::Physical, Kind::Metadata, Kind::Sparable, Kind::Virtual] {
            let path = dir.join(format!("{kind:?}.udf"));
            std::fs::write(&path, image(kind)).unwrap();
            assert!(super::super::is_disc_image(&path), "{kind:?}");
            let mut r = Reader::open(super::super::track(&path).unwrap()).unwrap();
            assert!(present(&mut r));
            let l = list(&mut r).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            assert_eq!((l.label.as_str(), l.fs.as_str()), ("UDF Game", "UDF 2.50"), "{kind:?}");
            let paths: Vec<_> = l.entries.iter().map(|e| e.path.to_string_lossy().to_string()).collect();
            assert_eq!(paths, ["Setup.exe", "Data", "Data/ReadMe.txt", "Data/big.dat"], "{kind:?}");
            let ctx = crate::jobs::Ctx::for_test(std::sync::mpsc::channel().0);
            let out = dir.join("out");
            super::super::unpack(&ctx, &path, &out).unwrap();
            assert_eq!(std::fs::read(out.join("Setup.exe")).unwrap(), b"MZ!", "{kind:?}");
            assert_eq!(std::fs::read(out.join("Data/ReadMe.txt")).unwrap(), b"hello", "{kind:?}");
            let big = std::fs::read(out.join("Data/big.dat")).unwrap();
            assert_eq!(big.len(), 2 * S + 2);
            assert!(big[..S].iter().all(|&c| c == b'a') && big[S..2 * S].iter().all(|&c| c == 0) && &big[2 * S..] == b"bb", "{kind:?}");
            std::fs::remove_dir_all(&out).unwrap();
        }
        // a raw CD image of UDF reads the same
        let path = dir.join("raw.bin");
        std::fs::write(&path, super::super::tests::raw(&image(Kind::Physical), 1, 2352)).unwrap();
        let mut r = Reader::open(super::super::track(&path).unwrap()).unwrap();
        assert_eq!(list(&mut r).unwrap().entries.len(), 4);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
