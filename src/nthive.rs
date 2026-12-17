//! Windows NT's registry hives (the regf files in SYSTEM32\CONFIG and a user's NTUSER.DAT), read and changed while
//! Windows is off, for tuning a Windows NT 3.1, 3.51 or 4.0 Pogue installed (guestsetup.rs): a value set or added in
//! a key that is there, a key without subkeys taken out. Nothing else (no new keys): what tuning needs.
//!
//! The format, as those versions write it (hive format 1.1 for NT 3.1, 1.2 for 3.5x, 1.3 for 4.0): a 4 KB base block
//! (its two sequence numbers, the root key's cell, the length of the bins, a checksum), then bins of cells. A cell
//! starts with its size (negative while in use; NT 3.1's cells also hold the offset of the cell before them) and is
//! named by its offset from the first bin. Keys (nk) list their subkeys (li, lf, lh, or ri lists of those) and values
//! (a list of vk cells, whose data of up to 4 bytes is kept in the vk itself). New cells are cut from free ones, so the
//! file keeps its size; a hive whose last write was interrupted (its sequence numbers differ: Windows recovers it from
//! its log at its next start) is left alone.
//!
//! Its errors are for the log (English, not translated): guestsetup.rs shows them inside a translated message.

const BASE: usize = 0x1000;

pub struct Hive {
    d: Vec<u8>,
    /// the cell header's size: 8 in format 1.1 (size and the previous cell's offset), else 4
    hdr: usize,
    /// cells' sizes are multiples of this: 16 in format 1.1, else 8
    align: usize,
    /// names kept as 8-bit characters where they can be (format 1.2 on)
    compressed: bool,
}

pub const REG_SZ: u32 = 1;
pub const REG_BINARY: u32 = 3;
#[cfg_attr(not(test), allow(dead_code))]
pub const REG_DWORD: u32 = 4;

/// A string value's data: UTF-16 with its terminating NUL.
pub fn sz(s: &str) -> Vec<u8> {
    s.encode_utf16().chain(std::iter::once(0)).flat_map(|c| c.to_le_bytes()).collect()
}

/// A REG_SZ value's text.
pub fn text(data: &[u8]) -> String {
    let units: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&units)
}

impl Hive {
    /// A hive's file, when it is one this understands and its last write finished.
    pub fn parse(d: Vec<u8>) -> Option<Hive> {
        if d.len() < BASE + 0x20 || &d[0..4] != b"regf" {
            return None;
        }
        let le = |at: usize| u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]);
        let (major, minor) = (le(0x14), le(0x18));
        if major != 1 || !(1..=5).contains(&minor) || le(0x04) != le(0x08) || BASE + le(0x28) as usize > d.len() {
            return None;
        }
        let old = minor <= 1;
        Some(Hive { d, hdr: if old { 8 } else { 4 }, align: if old { 16 } else { 8 }, compressed: !old })
    }

    fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.d[at], self.d[at + 1]])
    }
    fn u32(&self, at: usize) -> u32 {
        u32::from_le_bytes([self.d[at], self.d[at + 1], self.d[at + 2], self.d[at + 3]])
    }
    fn i32(&self, at: usize) -> i32 {
        self.u32(at) as i32
    }
    fn put16(&mut self, at: usize, v: u16) {
        self.d[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn put32(&mut self, at: usize, v: u32) {
        self.d[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn end(&self) -> usize {
        BASE + self.u32(0x28) as usize
    }

    /// The start of a cell in use (its size field), from its offset.
    fn cell_at(&self, off: u32) -> Option<usize> {
        let at = BASE.checked_add(off as usize)?;
        if off == u32::MAX || at + self.hdr > self.end() {
            return None;
        }
        let size = self.i32(at);
        (size < 0 && at + (size.unsigned_abs() as usize) <= self.end()).then_some(at)
    }
    /// A cell's data (after its header) and its room in bytes.
    fn cell(&self, off: u32) -> Option<(usize, usize)> {
        let at = self.cell_at(off)?;
        Some((at + self.hdr, (self.i32(at).unsigned_abs() as usize).saturating_sub(self.hdr)))
    }
    fn sig(&self, off: u32, sig: &[u8; 2], min: usize) -> Option<usize> {
        let (at, room) = self.cell(off)?;
        (room >= min && &self.d[at..at + 2] == sig).then_some(at)
    }
    fn nk(&self, off: u32) -> Option<usize> {
        self.sig(off, b"nk", 0x4c)
    }

    fn name(&self, at: usize, len: usize, compressed: bool) -> String {
        let Some(raw) = self.d.get(at..at + len) else { return String::new() };
        if compressed {
            raw.iter().map(|&c| c as char).collect()
        } else {
            text(&[raw, &[0, 0]].concat())
        }
    }
    fn key_name(&self, nk: usize) -> String {
        self.name(nk + 0x4c, self.u16(nk + 0x48) as usize, self.u16(nk + 2) & 0x20 != 0)
    }
    fn value_name(&self, vk: usize) -> String {
        self.name(vk + 0x14, self.u16(vk + 2) as usize, self.u16(vk + 0x10) & 1 != 0)
    }

    /// The keys a subkey list names (ri lists of lists followed).
    fn list(&self, off: u32, depth: u32) -> Vec<u32> {
        let Some((at, room)) = self.cell(off) else { return Vec::new() };
        if room < 4 || depth > 2 {
            return Vec::new();
        }
        let n = self.u16(at + 2) as usize;
        match &self.d[at..at + 2] {
            b"lf" | b"lh" if room >= 4 + 8 * n => (0..n).map(|i| self.u32(at + 4 + 8 * i)).collect(),
            b"li" if room >= 4 + 4 * n => (0..n).map(|i| self.u32(at + 4 + 4 * i)).collect(),
            b"ri" if room >= 4 + 4 * n => (0..n).flat_map(|i| self.list(self.u32(at + 4 + 4 * i), depth + 1)).collect(),
            _ => Vec::new(),
        }
    }

    fn subkey(&self, nk: usize, name: &str) -> Option<u32> {
        if self.u32(nk + 0x14) == 0 {
            return None;
        }
        self.list(self.u32(nk + 0x1c), 0).into_iter().find(|&k| self.nk(k).is_some_and(|at| self.key_name(at).eq_ignore_ascii_case(name)))
    }

    /// A key's cell, from the root (its path without the root key's own name).
    fn key(&self, path: &[&str]) -> Option<u32> {
        let mut off = self.u32(0x24);
        self.nk(off)?;
        for part in path {
            off = self.subkey(self.nk(off)?, part)?;
        }
        Some(off)
    }

    /// Whether a key is there.
    pub fn has_key(&self, path: &[&str]) -> bool {
        self.key(path).is_some()
    }

    /// The names of a key's subkeys.
    pub fn subkeys(&self, path: &[&str]) -> Vec<String> {
        let Some(nk) = self.key(path).and_then(|k| self.nk(k)) else { return Vec::new() };
        if self.u32(nk + 0x14) == 0 {
            return Vec::new();
        }
        self.list(self.u32(nk + 0x1c), 0).into_iter().filter_map(|k| self.nk(k)).map(|at| self.key_name(at)).collect()
    }

    /// A key's values' cells (vk).
    fn values(&self, nk: usize) -> Vec<u32> {
        let n = self.u32(nk + 0x24) as usize;
        let Some((at, room)) = self.cell(self.u32(nk + 0x28)).filter(|_| n > 0) else { return Vec::new() };
        (0..n.min(room / 4)).map(|i| self.u32(at + 4 * i)).filter(|&v| self.sig(v, b"vk", 0x14).is_some()).collect()
    }

    fn find_value(&self, nk: usize, name: &str) -> Option<u32> {
        self.values(nk).into_iter().find(|&v| self.sig(v, b"vk", 0x14).is_some_and(|at| self.value_name(at).eq_ignore_ascii_case(name)))
    }

    /// A value's type and data ("" names the key's default value).
    pub fn value(&self, path: &[&str], name: &str) -> Option<(u32, Vec<u8>)> {
        let nk = self.nk(self.key(path)?)?;
        let vk = self.sig(self.find_value(nk, name)?, b"vk", 0x14)?;
        let (len, data, ty) = (self.u32(vk + 4), self.u32(vk + 8), self.u32(vk + 0x0c));
        if len & 0x8000_0000 != 0 {
            let n = (len & 0x7fff_ffff).min(4) as usize;
            return Some((ty, data.to_le_bytes()[..n].to_vec()));
        }
        if len == 0 {
            return Some((ty, Vec::new()));
        }
        let (at, room) = self.cell(data)?;
        (len as usize <= room).then(|| (ty, self.d[at..at + len as usize].to_vec()))
    }

    /// A new cell with room for `size` bytes, cut from a free one: its offset.
    fn alloc(&mut self, size: usize) -> Option<u32> {
        let need = (size + self.hdr).div_ceil(self.align) * self.align;
        let mut bin = BASE;
        while bin + 0x20 <= self.end() {
            if &self.d[bin..bin + 4] != b"hbin" {
                return None;
            }
            let bin_end = bin + self.u32(bin + 8) as usize;
            if bin_end <= bin || bin_end > self.end() {
                return None;
            }
            let mut c = bin + 0x20;
            while c + self.hdr <= bin_end {
                let size = self.i32(c);
                let len = size.unsigned_abs() as usize;
                if len < self.hdr || c + len > bin_end {
                    return None;
                }
                if size > 0 && len >= need {
                    let rest = len - need;
                    if rest >= 2 * self.align {
                        self.put32(c, (-(need as i32)) as u32);
                        let r = c + need;
                        self.put32(r, rest as u32);
                        if self.hdr == 8 {
                            // NT 3.1's cells name the one before them, by its offset in their bin
                            self.put32(r + 4, (c - bin) as u32);
                            if c + len < bin_end {
                                self.put32(c + len + 4, (r - bin) as u32);
                            }
                        }
                    } else {
                        self.put32(c, (-(len as i32)) as u32);
                    }
                    let used = self.i32(c).unsigned_abs() as usize;
                    self.d[c + self.hdr..c + used].fill(0);
                    return Some((c - BASE) as u32);
                }
                c += len;
            }
            bin = bin_end;
        }
        None
    }

    /// A cell given back (free cells next to each other are joined by Windows as it loads the hive).
    fn free(&mut self, off: u32) {
        if let Some(at) = self.cell_at(off) {
            let size = self.i32(at);
            self.put32(at, size.unsigned_abs());
        }
    }

    fn touch(&mut self, nk: usize) {
        let t = (crate::util::now() + 11_644_473_600) * 10_000_000;
        self.d[nk + 4..nk + 12].copy_from_slice(&t.to_le_bytes());
    }

    /// Sets a value of a key that is there (adding it when it isn't). Whether anything changed.
    pub fn set_value(&mut self, path: &[&str], name: &str, ty: u32, data: &[u8]) -> Result<bool, String> {
        let key = self.key(path).ok_or_else(|| format!("no key {}", path.join("\\")))?; // not translated: for the log (see the module's doc)
        let nk = self.nk(key).ok_or("bad key")?;
        if self.value(path, name).is_some_and(|(t, d)| t == ty && d == data) {
            return Ok(false);
        }
        let vk_off = match self.find_value(nk, name) {
            Some(v) => v,
            None => {
                // a new vk (its name in 8-bit characters where the format has them), and the list with it added
                let ascii = self.compressed && name.bytes().all(|c| (0x20..0x7f).contains(&c));
                let raw: Vec<u8> = if ascii { name.as_bytes().to_vec() } else { sz(name)[..name.encode_utf16().count() * 2].to_vec() };
                let v = self.alloc(0x14 + raw.len()).ok_or("no room in the hive")?;
                let (at, _) = self.cell(v).ok_or("bad cell")?;
                self.d[at..at + 2].copy_from_slice(b"vk");
                self.put16(at + 2, raw.len() as u16);
                self.put32(at + 8, u32::MAX);
                self.put16(at + 0x10, ascii as u16);
                self.d[at + 0x14..at + 0x14 + raw.len()].copy_from_slice(&raw);
                let old: Vec<u32> = self.values(nk);
                let list = self.alloc(4 * (old.len() + 1)).ok_or("no room in the hive")?;
                let (la, _) = self.cell(list).ok_or("bad cell")?;
                for (i, o) in old.iter().chain(std::iter::once(&v)).enumerate() {
                    self.put32(la + 4 * i, *o);
                }
                let nk = self.nk(key).ok_or("bad key")?;
                self.free(self.u32(nk + 0x28));
                self.put32(nk + 0x24, old.len() as u32 + 1);
                self.put32(nk + 0x28, list);
                let max = self.u32(nk + 0x3c).max(2 * name.encode_utf16().count() as u32);
                self.put32(nk + 0x3c, max);
                v
            }
        };
        let vk = self.sig(vk_off, b"vk", 0x14).ok_or("bad value")?;
        let (old_len, old_data) = (self.u32(vk + 4), self.u32(vk + 8));
        let old_cell = (old_len & 0x8000_0000 == 0 && old_len > 0).then_some(old_data).filter(|&o| self.cell(o).is_some());
        let (len, field) = if data.len() <= 4 {
            if let Some(o) = old_cell {
                self.free(o);
            }
            let mut b = [0u8; 4];
            b[..data.len()].copy_from_slice(data);
            (data.len() as u32 | 0x8000_0000, u32::from_le_bytes(b))
        } else {
            let fits = old_cell.and_then(|o| self.cell(o).map(|(_, room)| (o, room))).filter(|(_, room)| *room >= data.len());
            let off = match fits {
                Some((o, _)) => o,
                None => {
                    let o = self.alloc(data.len()).ok_or("no room in the hive")?;
                    if let Some(old) = old_cell {
                        self.free(old);
                    }
                    o
                }
            };
            let (at, _) = self.cell(off).ok_or("bad cell")?;
            self.d[at..at + data.len()].copy_from_slice(data);
            (data.len() as u32, off)
        };
        let vk = self.sig(vk_off, b"vk", 0x14).ok_or("bad value")?;
        self.put32(vk + 4, len);
        self.put32(vk + 8, field);
        self.put32(vk + 0x0c, ty);
        let nk = self.nk(key).ok_or("bad key")?;
        let max = self.u32(nk + 0x40).max(data.len() as u32);
        self.put32(nk + 0x40, max);
        self.touch(nk);
        Ok(true)
    }

    /// Takes out a key that has no subkeys (its values with it). Whether it was there.
    pub fn delete_key(&mut self, path: &[&str]) -> Result<bool, String> {
        let Some((name, parent_path)) = path.split_last() else { return Err("the root key stays".into()) };
        let Some(off) = self.key(path) else { return Ok(false) };
        let parent = self.key(parent_path).ok_or("no parent key")?;
        let nk = self.nk(off).ok_or("bad key")?;
        if self.u32(nk + 0x14) != 0 || self.u32(nk + 0x18) != 0 {
            return Err(format!("{name} has subkeys")); // not translated: for the log (see the module's doc)
        }
        let pk = self.nk(parent).ok_or("bad key")?;
        let list = self.u32(pk + 0x1c);
        let (la, _) = self.cell(list).ok_or("bad subkey list")?;
        let step = match &self.d[la..la + 2] {
            b"lf" | b"lh" => 8,
            b"li" => 4,
            _ => return Err("a key list this doesn't change".into()),
        };
        let n = self.u16(la + 2) as usize;
        let i = (0..n).find(|&i| self.u32(la + 4 + step * i) == off).ok_or("not in its key's list")?;
        self.d.copy_within(la + 4 + step * (i + 1)..la + 4 + step * n, la + 4 + step * i);
        self.put16(la + 2, (n - 1) as u16);
        let count = self.u32(pk + 0x14);
        self.put32(pk + 0x14, count.saturating_sub(1));
        if n == 1 {
            self.free(list);
            self.put32(pk + 0x1c, u32::MAX);
        }
        // its values, class and security (shared: one reference fewer), then itself
        let nk = self.nk(off).ok_or("bad key")?;
        for v in self.values(nk) {
            if let Some(vk) = self.sig(v, b"vk", 0x14) {
                let len = self.u32(vk + 4);
                if len & 0x8000_0000 == 0 && len > 0 {
                    self.free(self.u32(vk + 8));
                }
            }
            self.free(v);
        }
        if self.u32(nk + 0x24) > 0 {
            self.free(self.u32(nk + 0x28));
        }
        if self.u32(nk + 0x30) != u32::MAX && self.u16(nk + 0x4a) > 0 {
            self.free(self.u32(nk + 0x30));
        }
        if let Some(sk) = self.sig(self.u32(nk + 0x2c), b"sk", 0x10) {
            let refs = self.u32(sk + 0x0c);
            if refs > 1 {
                self.put32(sk + 0x0c, refs - 1);
            }
        }
        self.free(off);
        let pk = self.nk(parent).ok_or("bad key")?;
        self.touch(pk);
        Ok(true)
    }

    /// The hive's file: its sequence numbers one on (`bump` more for SYSTEM.ALT, as Windows writes it) and its
    /// checksum made again.
    pub fn bytes(&self, bump: u32) -> Vec<u8> {
        let mut d = self.d.clone();
        let seq = u32::from_le_bytes([d[4], d[5], d[6], d[7]]).wrapping_add(1 + bump);
        d[4..8].copy_from_slice(&seq.to_le_bytes());
        d[8..12].copy_from_slice(&seq.to_le_bytes());
        let t = (crate::util::now() + 11_644_473_600) * 10_000_000;
        d[12..20].copy_from_slice(&t.to_le_bytes());
        let mut sum = 0u32;
        for i in 0..127 {
            sum ^= u32::from_le_bytes([d[4 * i], d[4 * i + 1], d[4 * i + 2], d[4 * i + 3]]);
        }
        sum = match sum {
            u32::MAX => u32::MAX - 1,
            0 => 1,
            s => s,
        };
        d[0x1fc..0x200].copy_from_slice(&sum.to_le_bytes());
        d
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small hive: root, root\A (with value "x"; A named `a`), root\A\B, in format 1.`minor`, with one big free
    /// cell (also guestsetup.rs's tests).
    pub(crate) fn sample(minor: u32, a: &str) -> Vec<u8> {
        let hdr = if minor <= 1 { 8 } else { 4 };
        let mut d = vec![0u8; BASE + 0x1000];
        d[0..4].copy_from_slice(b"regf");
        d[4..8].copy_from_slice(&5u32.to_le_bytes());
        d[8..12].copy_from_slice(&5u32.to_le_bytes());
        d[0x14..0x18].copy_from_slice(&1u32.to_le_bytes());
        d[0x18..0x1c].copy_from_slice(&minor.to_le_bytes());
        d[0x28..0x2c].copy_from_slice(&0x1000u32.to_le_bytes());
        d[BASE..BASE + 4].copy_from_slice(b"hbin");
        d[BASE + 8..BASE + 12].copy_from_slice(&0x1000u32.to_le_bytes());
        let mut at = 0x20usize; // offsets from BASE
        let mut prev = u32::MAX;
        let mut cell = |d: &mut Vec<u8>, body: Vec<u8>, at: &mut usize| -> u32 {
            let align = if hdr == 8 { 16 } else { 8 };
            let size = (body.len() + hdr).div_ceil(align) * align;
            let off = *at as u32;
            d[BASE + *at..BASE + *at + 4].copy_from_slice(&(-(size as i32)).to_le_bytes());
            if hdr == 8 {
                d[BASE + *at + 4..BASE + *at + 8].copy_from_slice(&prev.to_le_bytes());
            }
            d[BASE + *at + hdr..BASE + *at + hdr + body.len()].copy_from_slice(&body);
            prev = off;
            *at += size;
            off
        };
        let nk = |name: &str, parent: u32, subs: u32, list: u32, vals: u32, vlist: u32| {
            let mut b = vec![0u8; 0x4c];
            b[0..2].copy_from_slice(b"nk");
            b[2..4].copy_from_slice(&(if hdr == 4 { 0x20u16 } else { 0 }).to_le_bytes());
            b[0x10..0x14].copy_from_slice(&parent.to_le_bytes());
            b[0x14..0x18].copy_from_slice(&subs.to_le_bytes());
            b[0x1c..0x20].copy_from_slice(&list.to_le_bytes());
            b[0x20..0x24].copy_from_slice(&u32::MAX.to_le_bytes());
            b[0x24..0x28].copy_from_slice(&vals.to_le_bytes());
            b[0x28..0x2c].copy_from_slice(&vlist.to_le_bytes());
            b[0x2c..0x30].copy_from_slice(&u32::MAX.to_le_bytes());
            b[0x30..0x34].copy_from_slice(&u32::MAX.to_le_bytes());
            let raw: Vec<u8> = if hdr == 4 { name.as_bytes().to_vec() } else { name.encode_utf16().flat_map(|c| c.to_le_bytes()).collect() };
            b[0x48..0x4a].copy_from_slice(&(raw.len() as u16).to_le_bytes());
            b.extend(raw);
            b
        };
        // the cells' offsets are known before they are written: root 0x20, then A, B, the lists, the value
        let root = cell(&mut d, nk("ROOT", 0, 1, 0, 0, u32::MAX), &mut at);
        let a_name = a;
        let a = cell(&mut d, nk(a_name, root, 1, 0, 1, 0), &mut at);
        let b = cell(&mut d, nk("B", a, 0, u32::MAX, 0, u32::MAX), &mut at);
        let li = |k: u32, hint: &[u8; 4]| {
            let mut v = if hdr == 4 { b"lf".to_vec() } else { b"li".to_vec() };
            v.extend(1u16.to_le_bytes());
            v.extend(k.to_le_bytes());
            if hdr == 4 {
                v.extend(hint);
            }
            v
        };
        let mut hint = [0u8; 4];
        a_name.bytes().take(4).enumerate().for_each(|(i, c)| hint[i] = c);
        let root_list = cell(&mut d, li(a, &hint), &mut at);
        let a_list = cell(&mut d, li(b, b"B\0\0\0"), &mut at);
        let mut vk = vec![0u8; 0x14];
        vk[0..2].copy_from_slice(b"vk");
        let vname: Vec<u8> = if hdr == 4 { b"x".to_vec() } else { vec![b'x', 0] };
        vk[2..4].copy_from_slice(&(vname.len() as u16).to_le_bytes());
        vk[4..8].copy_from_slice(&0x8000_0004u32.to_le_bytes());
        vk[8..12].copy_from_slice(&7u32.to_le_bytes());
        vk[0x0c..0x10].copy_from_slice(&REG_DWORD.to_le_bytes());
        vk[0x10..0x12].copy_from_slice(&(if hdr == 4 { 1u16 } else { 0 }).to_le_bytes());
        vk.extend(vname);
        let v = cell(&mut d, vk, &mut at);
        let vlist = cell(&mut d, v.to_le_bytes().to_vec(), &mut at);
        // the rest: one free cell
        let free = 0x1000 - at;
        d[BASE + at..BASE + at + 4].copy_from_slice(&(free as u32).to_le_bytes());
        if hdr == 8 {
            d[BASE + at + 4..BASE + at + 8].copy_from_slice(&prev.to_le_bytes());
        }
        // the keys' lists, now that their offsets are known
        let fix = |d: &mut Vec<u8>, key: u32, field: usize, val: u32| {
            let p = BASE + key as usize + hdr + field;
            d[p..p + 4].copy_from_slice(&val.to_le_bytes());
        };
        fix(&mut d, root, 0x1c, root_list);
        fix(&mut d, a, 0x1c, a_list);
        fix(&mut d, a, 0x28, vlist);
        d[0x24..0x28].copy_from_slice(&root.to_le_bytes());
        d
    }

    /// Whether a hive's cells fill its bins, NT 3.1's naming the cell before them (by its offset in the bin).
    fn cells_ok(d: &[u8], hdr: usize) -> bool {
        let mut bin = BASE;
        while bin < d.len() {
            let size = u32::from_le_bytes(d[bin + 8..bin + 12].try_into().unwrap()) as usize;
            let (mut c, mut prev) = (bin + 0x20, u32::MAX);
            while c < bin + size {
                let len = i32::from_le_bytes(d[c..c + 4].try_into().unwrap()).unsigned_abs() as usize;
                if len == 0 || (hdr == 8 && u32::from_le_bytes(d[c + 4..c + 8].try_into().unwrap()) != prev) {
                    return false;
                }
                prev = (c - bin) as u32;
                c += len;
            }
            if c != bin + size {
                return false;
            }
            bin += size;
        }
        true
    }

    #[test]
    fn cells_in_a_second_bin() {
        // the sample's free cell taken, and a second bin with one free cell: new cells go there
        for minor in [1, 3] {
            let hdr = if minor <= 1 { 8 } else { 4 };
            let mut d = sample(minor, "A");
            let mut c = BASE + 0x20;
            loop {
                let size = i32::from_le_bytes(d[c..c + 4].try_into().unwrap());
                if size > 0 {
                    d[c..c + 4].copy_from_slice(&(-size).to_le_bytes());
                    break;
                }
                c += size.unsigned_abs() as usize;
            }
            let bin = d.len();
            d.resize(bin + 0x1000, 0);
            d[bin..bin + 4].copy_from_slice(b"hbin");
            d[bin + 4..bin + 8].copy_from_slice(&0x1000u32.to_le_bytes());
            d[bin + 8..bin + 12].copy_from_slice(&0x1000u32.to_le_bytes());
            d[bin + 0x20..bin + 0x24].copy_from_slice(&0xfe0u32.to_le_bytes());
            if hdr == 8 {
                d[bin + 0x24..bin + 0x28].copy_from_slice(&u32::MAX.to_le_bytes());
            }
            d[0x28..0x2c].copy_from_slice(&0x2000u32.to_le_bytes());
            let mut h = Hive::parse(d).unwrap();
            assert!(h.set_value(&["A"], "AutoAdminLogon", REG_SZ, &sz("1")).unwrap());
            assert!(h.set_value(&["A", "B"], "Longer", REG_SZ, &sz("Administrator")).unwrap());
            let out = h.bytes(0);
            assert!(cells_ok(&out, hdr), "format 1.{minor}");
            let h = Hive::parse(out).unwrap();
            assert_eq!(h.value(&["A"], "AutoAdminLogon").map(|(_, v)| text(&v)), Some("1".into()));
            assert_eq!(h.value(&["A", "B"], "Longer").map(|(_, v)| text(&v)), Some("Administrator".into()));
        }
    }

    #[test]
    fn values_and_keys() {
        for minor in [1, 3] {
            let mut h = Hive::parse(sample(minor, "A")).unwrap();
            assert_eq!(h.value(&["a"], "X"), Some((REG_DWORD, 7u32.to_le_bytes().to_vec())));
            assert!(h.has_key(&["A", "b"]) && !h.has_key(&["C"]));
            assert_eq!(h.subkeys(&["A"]), vec!["B".to_string()]);
            // the same value: nothing to do
            assert!(!h.set_value(&["A"], "x", REG_DWORD, &7u32.to_le_bytes()).unwrap());
            assert!(h.set_value(&["A"], "x", REG_DWORD, &0u32.to_le_bytes()).unwrap());
            assert!(h.set_value(&["A"], "Name", REG_SZ, &sz("Administrator")).unwrap());
            assert!(h.set_value(&["A"], "Empty", REG_SZ, &sz("")).unwrap());
            assert!(h.set_value(&["A", "B"], "Show", REG_BINARY, &[0, 0, 0, 0]).unwrap());
            // a longer string than the cell it had
            assert!(h.set_value(&["A"], "Name", REG_SZ, &sz("Administrator of everything")).unwrap());
            assert!(h.set_value(&["A"], "Name", REG_SZ, &sz("Ad")).unwrap());
            assert!(h.set_value(&["C"], "x", REG_SZ, &sz("1")).is_err());
            let h2 = Hive::parse(h.bytes(0)).unwrap();
            assert_eq!(h2.value(&["A"], "x"), Some((REG_DWORD, vec![0; 4])));
            assert_eq!(text(&h2.value(&["A"], "name").unwrap().1), "Ad");
            assert_eq!(h2.value(&["A"], "Empty"), Some((REG_SZ, vec![0, 0])));
            assert_eq!(h2.value(&["A", "B"], "Show"), Some((REG_BINARY, vec![0; 4])));
            // the cells still add up to the bin, each naming the one before it in format 1.1
            let d = h.bytes(0);
            let hdr = if minor <= 1 { 8 } else { 4 };
            let (mut c, mut prev) = (BASE + 0x20, u32::MAX);
            while c < BASE + 0x1000 {
                let size = i32::from_le_bytes(d[c..c + 4].try_into().unwrap()).unsigned_abs() as usize;
                assert!(size >= hdr && size % if hdr == 8 { 16 } else { 8 } == 0);
                if hdr == 8 {
                    assert_eq!(u32::from_le_bytes(d[c + 4..c + 8].try_into().unwrap()), prev);
                }
                prev = (c - BASE) as u32;
                c += size;
            }
            assert_eq!(c, BASE + 0x1000);
            // its checksum and sequence numbers
            let mut sum = 0u32;
            for i in 0..127 {
                sum ^= u32::from_le_bytes(d[4 * i..4 * i + 4].try_into().unwrap());
            }
            assert_eq!(sum, u32::from_le_bytes(d[0x1fc..0x200].try_into().unwrap()));
            assert_eq!(&d[4..8], &6u32.to_le_bytes());
            assert_eq!(&h.bytes(1)[8..12], &7u32.to_le_bytes());
            // a key taken out
            assert!(h.delete_key(&["A"]).is_err());
            assert!(h.delete_key(&["A", "B"]).unwrap());
            assert!(!h.delete_key(&["A", "B"]).unwrap());
            let h3 = Hive::parse(h.bytes(0)).unwrap();
            assert!(!h3.has_key(&["A", "B"]) && h3.has_key(&["A"]) && h3.subkeys(&["A"]).is_empty());
        }
        // an interrupted write: left alone
        let mut d = sample(3, "A");
        d[8] = 9;
        assert!(Hive::parse(d).is_none());
    }
}
