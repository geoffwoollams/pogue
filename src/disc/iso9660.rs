//! ISO 9660, with Joliet's long names when the disc has them.
use super::{safe_name, Data, Entry, Listing, Reader, SECTOR};
use std::path::PathBuf;

pub fn list(r: &mut Reader) -> Result<Listing, String> {
    let mut primary = None;
    let mut joliet = None;
    for lba in 16..64 {
        let vd = r.bytes(lba * SECTOR, SECTOR as usize)?;
        if &vd[1..6] != b"CD001" || vd[0] == 255 {
            break;
        }
        if vd[0] == 1 && primary.is_none() {
            primary = Some(vd);
        } else if vd[0] == 2 && [b"%/@", b"%/C", b"%/E"].iter().any(|e| &vd[88..91] == *e) {
            joliet = Some(vd);
        }
    }
    let (vd, j) = match (joliet, primary) {
        (Some(v), _) => (v, true),
        (None, Some(v)) => (v, false),
        _ => return Err(t!("it holds neither a UDF nor an ISO 9660 file system").into()),
    };
    let label = name(&vd[40..72], j).trim().to_string();
    let root = &vd[156..190];
    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    walk(r, j, u32le(&root[2..]) as u64, u32le(&root[10..]) as u64, PathBuf::new(), 0, &mut seen, &mut entries)?;
    Ok(Listing { label, fs: if j { "ISO 9660 (Joliet)".into() } else { "ISO 9660".into() }, entries })
}

fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// A name from the disc: UCS-2 (big-endian) on a Joliet one, else ISO 9660's d-characters.
fn name(b: &[u8], joliet: bool) -> String {
    let s: String = if joliet {
        char::decode_utf16(b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]]))).map(|c| c.unwrap_or('_')).collect()
    } else {
        b.iter().map(|&c| c as char).collect()
    };
    s.trim_end_matches('\0').to_string()
}

/// A file's name without its version (";1"), or the "." ISO 9660 leaves on a name with no extension.
fn file_name(b: &[u8], joliet: bool) -> Option<String> {
    let n = name(b, joliet);
    let n = n.split(';').next().unwrap_or("");
    safe_name(n.strip_suffix('.').unwrap_or(n))
}

#[allow(clippy::too_many_arguments)]
fn walk(r: &mut Reader, j: bool, lba: u64, size: u64, at: PathBuf, depth: usize, seen: &mut std::collections::HashSet<u64>,
        out: &mut Vec<Entry>) -> Result<(), String> {
    if depth > 64 || !seen.insert(lba) || size > 64 << 20 {
        return Ok(());
    }
    let buf = r.bytes(lba * SECTOR, size as usize)?;
    let mut pos = 0;
    let mut dirs = Vec::new();
    // a file split into extents (flag 0x80 on all but its last record) keeps adding to the one entry
    let mut continuing = false;
    while pos < buf.len() {
        let len = buf[pos] as usize;
        if len == 0 {
            // records don't cross sectors: the rest of this one is padding
            pos = (pos / SECTOR as usize + 1) * SECTOR as usize;
            continue;
        }
        if len < 34 || pos + len > buf.len() {
            break;
        }
        let rec = &buf[pos..pos + len];
        pos += len;
        let nl = rec[32] as usize;
        if 33 + nl > rec.len() || (nl == 1 && rec[33] <= 1) {
            continue;
        }
        let Some(n) = file_name(&rec[33..33 + nl], j) else { continue };
        let (flags, ext_lba, ext_size) = (rec[25], u32le(&rec[2..]) as u64, u32le(&rec[10..]) as u64);
        let path = at.join(&n);
        if flags & 2 != 0 {
            out.push(Entry { path: path.clone(), dir: true, data: Data::Extents(vec![]) });
            dirs.push((ext_lba, ext_size, path));
            continuing = false;
            continue;
        }
        match out.last_mut() {
            Some(Entry { path: p, data: Data::Extents(v), .. }) if continuing && *p == path => super::push_run(v, Some(ext_lba * SECTOR), ext_size),
            _ => out.push(Entry { path, dir: false, data: Data::Extents(vec![(Some(ext_lba * SECTOR), ext_size)]) }),
        }
        continuing = flags & 0x80 != 0;
    }
    for (l, s, p) in dirs {
        walk(r, j, l, s, p, depth + 1, seen, out)?;
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::super::SECTOR;
    const S: usize = SECTOR as usize;

    /// A tiny ISO 9660 image with Joliet names: ReadMe.txt, Games/Setup Program.exe, and big.dat in two extents.
    pub fn tiny_iso() -> Vec<u8> {
        let mut img = vec![0u8; 40 * S];
        let rec = |lba: u32, size: u32, flags: u8, name: &[u8]| {
            let mut r = vec![0u8; 33 + name.len() + (1 - name.len() % 2)];
            r[0] = r.len() as u8;
            r[2..6].copy_from_slice(&lba.to_le_bytes());
            r[10..14].copy_from_slice(&size.to_le_bytes());
            r[25] = flags;
            r[32] = name.len() as u8;
            r[33..33 + name.len()].copy_from_slice(name);
            r
        };
        let ucs = |s: &str| s.encode_utf16().flat_map(|c| c.to_be_bytes()).collect::<Vec<u8>>();
        let vd = |img: &mut Vec<u8>, lba: usize, ty: u8, joliet: bool, root: u32| {
            let v = &mut img[lba * S..][..S];
            v[0] = ty;
            v[1..6].copy_from_slice(b"CD001");
            let label = if joliet { ucs("My Game") } else { b"MY_GAME".to_vec() };
            v[40..72].fill(if joliet { 0 } else { b' ' });
            v[40..40 + label.len()].copy_from_slice(&label);
            if joliet {
                v[88..91].copy_from_slice(b"%/E");
            }
            v[156..190].copy_from_slice(&rec(root, S as u32, 2, &[0]));
        };
        vd(&mut img, 16, 1, false, 20);
        vd(&mut img, 17, 2, true, 22);
        img[18 * S] = 255;
        img[18 * S + 1..18 * S + 6].copy_from_slice(b"CD001");
        let dir = |img: &mut Vec<u8>, lba: usize, recs: Vec<Vec<u8>>| {
            let mut at = lba * S;
            for r in [rec(lba as u32, S as u32, 2, &[0]), rec(lba as u32, S as u32, 2, &[1])].into_iter().chain(recs) {
                img[at..at + r.len()].copy_from_slice(&r);
                at += r.len();
            }
        };
        // ISO 9660 names (20, 21) and Joliet ones (22, 23) for the same files
        dir(&mut img, 20, vec![rec(30, 5, 0, b"README.TXT;1"), rec(21, S as u32, 2, b"GAMES")]);
        dir(&mut img, 21, vec![rec(31, 3, 0, b"SETUP_PR.EXE;1")]);
        dir(&mut img, 22, vec![rec(30, 5, 0, &ucs("ReadMe.txt;1")), rec(23, S as u32, 2, &ucs("Games")),
                               rec(32, S as u32, 0x80, &ucs("big.dat;1")), rec(33, 2, 0, &ucs("big.dat;1"))]);
        dir(&mut img, 23, vec![rec(31, 3, 0, &ucs("Setup Program.exe;1"))]);
        img[30 * S..][..5].copy_from_slice(b"hello");
        img[31 * S..][..3].copy_from_slice(b"MZ!");
        img[32 * S..][..S].fill(b'a');
        img[33 * S..][..2].copy_from_slice(b"bb");
        img
    }
}
