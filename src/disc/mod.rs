//! Disc images Pogue reads by itself, needing no tool, and unpacks into a folder: an ISO, a CD's .cue/.bin, Alcohol's
//! .mdf/.mds, CloneCD's .ccd/.img and Nero's .nrg, in plain 2048-byte sectors or raw ones (2336, 2352, or 2448 with
//! subchannel data; the first data track, read through its sectors' headers). Their file system is UDF (1.02 to
//! 2.60, the DVDs' and Blu-rays', with metadata, sparable and virtual partitions) when the disc has it, else ISO 9660
//! with Joliet's long names.
pub mod fat;
mod iso9660;
mod udf;

use crate::jobs::Ctx;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const SECTOR: u64 = 2048;
/// The 12 bytes a raw CD data sector starts with.
const SYNC: [u8; 12] = [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0];

/// A disc's data track: where its sectors are in a file and how its 2048 data bytes sit in each.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub file: PathBuf,
    /// Where the track starts in the file.
    pub start: u64,
    /// A sector's size in the file: 2048, 2336, 2352 or 2448.
    pub stride: u64,
    /// Where its data starts in a sector: past the sync and header of a raw one.
    pub offset: u64,
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// A disc image Pogue installs from: an .iso or a .cue, an .mds or .ccd beside its image, or a .bin, .img, .mdf,
/// .nrg or .udf that holds a disc's sectors.
pub fn is_disc_image(p: &Path) -> bool {
    match ext(p).as_str() {
        "iso" | "cue" => true,
        "mds" | "ccd" => sidecar_data(p).is_some(),
        "bin" | "img" | "mdf" | "nrg" | "udf" => p.is_file() && sniff(p).is_some(),
        _ => false,
    }
}

/// Not a plain .iso: read by Pogue itself, as udisks and 7-Zip don't read raw sectors or these formats.
pub fn read_by_pogue(p: &Path) -> bool {
    ext(p) != "iso"
}

/// The image an .mds (Alcohol: its .mdf) or a .ccd (CloneCD: its .img) describes.
fn sidecar_data(p: &Path) -> Option<PathBuf> {
    match ext(p).as_str() {
        "mds" => sibling(p, "mdf"),
        "ccd" => sibling(p, "img"),
        _ => None,
    }
}

/// The file beside `p` with the same name and extension `e`, whatever their case.
fn sibling(p: &Path, e: &str) -> Option<PathBuf> {
    let stem = p.file_stem()?.to_string_lossy().to_lowercase();
    std::fs::read_dir(p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."))).ok()?.flatten().map(|d| d.path())
        .find(|f| ext(f) == e && f.is_file() && f.file_stem().map(|s| s.to_string_lossy().to_lowercase() == stem).unwrap_or(false))
}

/// The data track of an image: a .cue's first data track (a .bin's own .cue's), the image an .mds or .ccd names,
/// or what the file's sectors show it to be.
pub fn track(p: &Path) -> Result<Track, String> {
    match ext(p).as_str() {
        "cue" => {
            let text = std::fs::read(p).map_err(|e| t!("couldn't read {file}: {e}", file = p.display(), e))?;
            return parse_cue(&String::from_utf8_lossy(&text), p.parent().unwrap_or(Path::new(".")))
                .ok_or_else(|| t!("{file} names no data track that's here", file = p.display()));
        }
        "mds" | "ccd" => {
            let data = sidecar_data(p).ok_or_else(|| t!("the image {file} describes isn't beside it", file = p.display()))?;
            return track(&data);
        }
        "bin" | "img" => {
            if let Some(t) = sibling(p, "cue").and_then(|c| track(&c).ok()).filter(|t| same_file(&t.file, p)) {
                return Ok(t);
            }
        }
        _ => {}
    }
    sniff(p).ok_or_else(|| t!("{file} isn't a CD, DVD or Blu-ray image Pogue can read", file = p.display()))
}

fn same_file(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    canon(a) == canon(b)
}

/// A file in `dir` by a name a .cue gave, whatever its case (cue files were mostly made on Windows).
pub fn find_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    let name = name.rsplit('/').next().unwrap_or(&name);
    let exact = dir.join(name);
    if exact.is_file() {
        return Some(exact);
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case(name)).unwrap_or(false))
}

/// The file a .cue's line names: FILE "name with spaces.bin" BINARY
pub fn cue_file(line: &str) -> Option<String> {
    let (_, rest) = line.trim().split_once(char::is_whitespace).filter(|(w, _)| w.eq_ignore_ascii_case("FILE"))?;
    let rest = rest.trim();
    Some(if let Some(q) = rest.strip_prefix('"') { q.split('"').next().unwrap_or("") } else { rest.rsplit_once(' ').map(|r| r.0).unwrap_or(rest) }.to_string())
}

/// The first data track a .cue names, in a file that's there.
pub fn parse_cue(text: &str, dir: &Path) -> Option<Track> {
    let mut file: Option<PathBuf> = None;
    let mut mode: Option<(u64, u64)> = None;
    for line in text.lines() {
        let line = line.trim();
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        match word.to_ascii_uppercase().as_str() {
            "FILE" => {
                file = find_in(dir, &cue_file(line).unwrap_or_default());
                mode = None;
            }
            "TRACK" => {
                mode = match rest.split_whitespace().nth(1).unwrap_or("").to_ascii_uppercase().as_str() {
                    "MODE1/2048" | "MODE2/2048" => Some((2048, 0)),
                    "MODE1/2352" => Some((2352, 16)),
                    "MODE2/2352" => Some((2352, 24)),
                    "MODE2/2336" => Some((2336, 8)),
                    _ => None,
                };
            }
            "INDEX" => {
                let mut f = rest.split_whitespace();
                if let (Some("01"), Some(at), Some((stride, offset)), Some(file)) = (f.next(), f.next(), mode, file.as_ref()) {
                    let n: Vec<u64> = at.split(':').filter_map(|v| v.parse().ok()).collect();
                    if let [m, s, fr] = n[..] {
                        // (numbers too large to be a place make it a line that can't be read)
                        let start = m.checked_mul(60).and_then(|v| v.checked_add(s)).and_then(|v| v.checked_mul(75))
                            .and_then(|v| v.checked_add(fr)).and_then(|v| v.checked_mul(stride));
                        if let Some(start) = start {
                            return Some(Track { file: file.clone(), start, stride, offset });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// What a file's sectors are, from what sector 16 holds (an ISO 9660 volume descriptor, or the start of UDF's
/// recognition sequence): plain or raw sectors (their mode in their header, perhaps with subchannel data after each),
/// from the file's start or after a two-second pregap (as Nero's images have).
fn sniff(p: &Path) -> Option<Track> {
    let mut f = File::open(p).ok()?;
    for start in [0, 150 * 2048, 150 * 2352, 150 * 2448] {
        let mut head = [0u8; 16];
        if f.seek(SeekFrom::Start(start)).is_err() || f.read_exact(&mut head).is_err() {
            break;
        }
        let mut tries = Vec::new();
        if head[..12] == SYNC {
            let off = if head[15] == 2 { 24 } else { 16 };
            tries.extend([(2352, off), (2448, off)]);
        }
        tries.extend([(2048, 0), (2336, 8)]);
        for (stride, offset) in tries {
            let mut id = [0u8; 6];
            if f.seek(SeekFrom::Start(start + 16 * stride + offset)).is_ok() && f.read_exact(&mut id).is_ok()
                && [b"CD001", b"BEA01", b"NSR02", b"NSR03"].iter().any(|v| &id[1..] == *v) {
                return Some(Track { file: p.to_path_buf(), start, stride, offset });
            }
        }
    }
    None
}

/// A data track's sectors, read as 2048-byte ones.
pub struct Reader {
    f: File,
    t: Track,
    len: u64,
}

impl Reader {
    pub fn open(t: Track) -> Result<Reader, String> {
        let f = File::open(&t.file).map_err(|e| t!("couldn't open {file}: {e}", file = t.file.display(), e))?;
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(Reader { f, t, len })
    }

    /// The track's size as 2048-byte sectors.
    pub fn sectors(&self) -> u64 {
        self.len.saturating_sub(self.t.start) / self.t.stride
    }

    /// The track's size in data bytes.
    pub fn data_size(&self) -> u64 {
        self.sectors() * SECTOR
    }

    /// The last sector holding anything but zeros: a recordable disc's last recorded one, when its image was padded.
    pub fn last_written(&mut self) -> Option<u64> {
        let mut end = self.sectors();
        let mut buf = Vec::new();
        while end > 0 {
            let n = end.min(256);
            self.read(end - n, n as usize, &mut buf).ok()?;
            if let Some(i) = buf.chunks(SECTOR as usize).rposition(|s| s.iter().any(|&b| b != 0)) {
                return Some(end - n + i as u64);
            }
            end -= n;
        }
        None
    }

    /// `n` sectors from `lba` into `out` (which grows to fit).
    fn read(&mut self, lba: u64, n: usize, out: &mut Vec<u8>) -> Result<(), String> {
        out.resize(n * SECTOR as usize, 0);
        let pos = self.t.start + lba * self.t.stride;
        self.f.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
        let short = |e: std::io::Error| t!("the image ends early (at sector {lba}): {e}", lba, e);
        if self.t.stride == SECTOR {
            return self.f.read_exact(out).map_err(short);
        }
        let mut raw = vec![0u8; n * self.t.stride as usize];
        self.f.read_exact(&mut raw).map_err(short)?;
        for (i, s) in raw.chunks(self.t.stride as usize).enumerate() {
            out[i * SECTOR as usize..][..SECTOR as usize].copy_from_slice(&s[self.t.offset as usize..][..SECTOR as usize]);
        }
        Ok(())
    }

    /// `len` data bytes from `pos` (in the track's data, as if its sectors were 2048 bytes and back to back).
    pub fn bytes(&mut self, pos: u64, len: usize) -> Result<Vec<u8>, String> {
        if self.t.stride == SECTOR {
            // (room is made as it is read: a damaged image may ask for far more than it has)
            let mut out = Vec::with_capacity(len.min(1 << 20));
            self.f.seek(SeekFrom::Start(self.t.start + pos)).map_err(|e| e.to_string())?;
            let read = Read::by_ref(&mut self.f).take(len as u64).read_to_end(&mut out);
            read.and_then(|n| if n == len { Ok(()) } else { Err(std::io::ErrorKind::UnexpectedEof.into()) })
                .map_err(|e| t!("the image ends early (at byte {pos}): {e}", pos, e))?;
            return Ok(out);
        }
        // (room is made for all of it at once: never more than the image has)
        if pos.checked_add(len as u64).is_none_or(|end| end > self.data_size()) {
            let e = std::io::Error::from(std::io::ErrorKind::UnexpectedEof);
            return Err(t!("the image ends early (at byte {pos}): {e}", pos, e));
        }
        let first = pos / SECTOR;
        let n = (pos + len as u64).div_ceil(SECTOR) - first;
        let mut buf = Vec::new();
        self.read(first, n as usize, &mut buf)?;
        let at = (pos - first * SECTOR) as usize;
        Ok(buf[at..at + len].to_vec())
    }
}

/// Where a file's bytes are.
#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    /// Runs of bytes in the track's data, in order: (where, how many), where None is a run of zeros (space the disc
    /// allocated but didn't record).
    Extents(Vec<(Option<u64>, u64)>),
    /// The bytes themselves (a small UDF file kept in its entry).
    Inline(Vec<u8>),
}

impl Data {
    pub fn len(&self) -> u64 {
        match self {
            Data::Extents(v) => v.iter().map(|e| e.1).sum(),
            Data::Inline(b) => b.len() as u64,
        }
    }

    /// All of it, for a directory's records (at most `cap` bytes).
    fn read_all(&self, r: &mut Reader, cap: u64) -> Result<Vec<u8>, String> {
        if self.len() > cap {
            return Err(t!("a folder's records are too big ({size} bytes)", size = self.len()));
        }
        match self {
            Data::Inline(b) => Ok(b.clone()),
            Data::Extents(v) => {
                let mut out = Vec::with_capacity(self.len() as usize);
                for &(pos, len) in v {
                    match pos {
                        Some(p) => out.extend(r.bytes(p, len as usize)?),
                        None => out.resize(out.len() + len as usize, 0),
                    }
                }
                Ok(out)
            }
        }
    }
}

/// A file's contents from the disc, at most `cap` bytes.
pub fn read_file(r: &mut Reader, e: &Entry, cap: u64) -> Result<Vec<u8>, String> {
    e.data.read_all(r, cap)
}

/// Add a run to a list of them, joining it to the last when it carries straight on.
fn push_run(v: &mut Vec<(Option<u64>, u64)>, pos: Option<u64>, len: u64) {
    if len == 0 {
        return;
    }
    if let Some(last) = v.last_mut() {
        match (last.0, pos) {
            (Some(a), Some(b)) if a + last.1 == b => return last.1 += len,
            (None, None) => return last.1 += len,
            _ => {}
        }
    }
    v.push((pos, len));
}

/// A file or folder on the disc.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub dir: bool,
    pub data: Data,
}

/// What's on a disc: its name, its file system ("UDF 2.50", "ISO 9660 (Joliet)") and its files and folders.
pub struct Listing {
    pub label: String,
    pub fs: String,
    pub entries: Vec<Entry>,
}

/// A name made safe as a file name here: no slashes or NULs, not "." or "..".
fn safe_name(n: &str) -> Option<String> {
    let n = n.replace(['/', '\0'], "_");
    (!n.is_empty() && n != "." && n != "..").then_some(n)
}

/// The disc's files: by UDF when it has it (a DVD's ISO 9660 side may be a stub saying it needs UDF), else ISO 9660.
pub fn list(r: &mut Reader) -> Result<Listing, String> {
    let mut why = None;
    if udf::present(r) {
        match udf::list(r) {
            Ok(l) if !l.entries.is_empty() => return Ok(l),
            Ok(_) => why = Some(t!("its UDF file system is empty").to_string()),
            Err(e) => why = Some(t!("its UDF file system couldn't be read ({e})", e)),
        }
    }
    match iso9660::list(r) {
        Ok(l) => Ok(l),
        Err(e) => Err(why.unwrap_or(e)),
    }
}

/// Unpack the disc's files into `dest`, and give the drive its name for Wine (.windows-label: installers that look
/// for their disc by name find it). Its listing's label and file system are returned.
pub fn unpack(ctx: &Ctx, image: &Path, dest: &Path) -> Result<(String, String), String> {
    let mut r = Reader::open(track(image)?)?;
    let l = list(&mut r)?;
    ctx.line(format!("{}: {}, {} files and folders", if l.label.is_empty() { "the disc" } else { &l.label }, l.fs, l.entries.len()));
    // (a damaged or made-up disc may say its files are far larger than the image)
    let total = l.entries.iter().fold(1u64, |t, e| t.saturating_add(e.data.len()));
    let parent = dest.ancestors().find(|d| d.is_dir()).unwrap_or(Path::new("/"));
    if crate::downloads::free_space(parent).is_some_and(|f| f < total) {
        return Err(t!("not enough free space in {folder} to unpack it", folder = parent.display()));
    }
    let mut done = 0u64;
    std::fs::create_dir_all(dest).map_err(|e| t!("couldn't make {folder}: {e}", folder = dest.display(), e))?;
    for e in &l.entries {
        let to = dest.join(&e.path);
        if e.dir {
            std::fs::create_dir_all(&to).map_err(|err| t!("couldn't make {folder}: {e}", folder = to.display(), e = err))?;
            continue;
        }
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut f = File::create(&to).map_err(|err| t!("couldn't write {file}: {e}", file = to.display(), e = err))?;
        let werr = |err: std::io::Error| t!("couldn't write {file}: {e}", file = to.display(), e = err);
        match &e.data {
            Data::Inline(b) => f.write_all(b).map_err(werr)?,
            Data::Extents(v) => {
                for &(pos, len) in v {
                    let mut left = len;
                    while left > 0 {
                        let n = left.min(1 << 20);
                        match pos {
                            Some(p) => f.write_all(&r.bytes(p + (len - left), n as usize)?).map_err(werr)?,
                            None => f.write_all(&vec![0u8; n as usize]).map_err(werr)?,
                        }
                        left -= n;
                        done += n;
                        ctx.progress(Some(done as f32 / total as f32));
                    }
                }
            }
        }
    }
    if !l.label.is_empty() {
        let _ = std::fs::write(dest.join(".windows-label"), &l.label);
    }
    ctx.progress(None);
    Ok((l.label, l.fs))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same image as raw sectors: each with a sync, header and error-correction bytes around it (and
    /// subchannel bytes after, for a 2448-byte stride).
    pub fn raw(iso: &[u8], mode: u8, stride: usize) -> Vec<u8> {
        let off = if mode == 2 { 24 } else { 16 };
        iso.chunks(SECTOR as usize).flat_map(|s| {
            let mut r = vec![0x55u8; stride];
            r[..12].copy_from_slice(&SYNC);
            r[15] = mode;
            r[off..off + SECTOR as usize].copy_from_slice(s);
            r
        }).collect()
    }

    pub fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pogue-disc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Unpack `image` and check it holds iso9660::tests::tiny_iso's files.
    fn check(dir: &Path, image: &Path) {
        let ctx = crate::jobs::Ctx::for_test(std::sync::mpsc::channel().0);
        let out = dir.join("out");
        assert_eq!(unpack(&ctx, image, &out).unwrap().0, "My Game");
        assert_eq!(std::fs::read(out.join("ReadMe.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(out.join("Games/Setup Program.exe")).unwrap(), b"MZ!");
        assert_eq!(std::fs::read_to_string(out.join(".windows-label")).unwrap(), "My Game");
        let big = std::fs::read(out.join("big.dat")).unwrap();
        assert_eq!((big.len(), &big[SECTOR as usize..]), (SECTOR as usize + 2, &b"bb"[..]));
        std::fs::remove_dir_all(&out).unwrap();
    }

    /// Games that start together with the same disc.
    #[test]
    fn a_disc_is_unpacked_once() {
        let dir = temp("one-disc");
        std::fs::write(dir.join("a.iso"), iso9660::tests::tiny_iso()).unwrap();
        let out = dir.join("out");
        for _ in 0..40 {
            std::thread::scope(|s| {
                let all: Vec<_> = (0..8).map(|_| s.spawn(|| crate::iso::unpack_once(&Ctx::quiet(), &dir.join("a.iso"), &out))).collect();
                all.into_iter().for_each(|r| assert_eq!(r.join().unwrap(), Ok(())));
            });
            for (name, size) in [("ReadMe.txt", 5), ("Games/Setup Program.exe", 3), ("big.dat", SECTOR + 2)] {
                assert_eq!(out.join(name).metadata().map(|m| m.len()).ok(), Some(size), "{name}");
            }
            assert!(!out.with_extension("part").exists());
            std::fs::remove_dir_all(&out).unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn image_formats() {
        let dir = temp("formats");
        let iso = iso9660::tests::tiny_iso();
        std::fs::write(dir.join("a.iso"), &iso).unwrap();
        check(&dir, &dir.join("a.iso"));

        // a .bin on its own: its sectors show it's raw
        std::fs::write(dir.join("b.bin"), raw(&iso, 2, 2352)).unwrap();
        assert!(is_disc_image(&dir.join("b.bin")));
        assert_eq!(track(&dir.join("b.bin")).unwrap().offset, 24);
        check(&dir, &dir.join("b.bin"));

        // a .cue naming its .bin in another case, an audio track first and the data track at 00:02:00
        let mut bin = vec![0u8; 150 * 2352];
        bin.extend(raw(&iso, 1, 2352));
        std::fs::write(dir.join("Game (Track 1).BIN"), &bin).unwrap();
        std::fs::write(dir.join("game.cue"), "FILE \"game (track 1).bin\" BINARY\r\n  TRACK 01 AUDIO\r\n    INDEX 01 00:00:00\r\n  \
                                              TRACK 02 MODE1/2352\r\n    INDEX 00 00:00:00\r\n    INDEX 01 00:02:00\r\n").unwrap();
        let t = track(&dir.join("game.cue")).unwrap();
        assert_eq!((t.start, t.stride, t.offset), (150 * 2352, 2352, 16));
        check(&dir, &dir.join("game.cue"));

        // Alcohol's .mdf with subchannel data after each sector, opened by its .mds
        std::fs::write(dir.join("c.mdf"), raw(&iso, 1, 2448)).unwrap();
        std::fs::write(dir.join("C.MDS"), b"MEDIA DESCRIPTOR").unwrap();
        assert!(is_disc_image(&dir.join("C.MDS")));
        assert_eq!(track(&dir.join("C.MDS")).unwrap().stride, 2448);
        check(&dir, &dir.join("C.MDS"));

        // CloneCD's .ccd beside its .img
        std::fs::write(dir.join("d.img"), raw(&iso, 1, 2352)).unwrap();
        std::fs::write(dir.join("d.ccd"), b"[CloneCD]").unwrap();
        check(&dir, &dir.join("d.ccd"));

        // Nero's .nrg: a two-second pregap first
        let mut nrg = vec![0u8; 150 * 2048];
        nrg.extend(&iso);
        nrg.extend(b"NER5\0\0\0\0\0\0\0\0");
        std::fs::write(dir.join("e.nrg"), &nrg).unwrap();
        assert_eq!(track(&dir.join("e.nrg")).unwrap().start, 150 * 2048);
        check(&dir, &dir.join("e.nrg"));

        std::fs::write(dir.join("other.bin"), b"not a disc").unwrap();
        assert!(!is_disc_image(&dir.join("other.bin")));
        assert!(!is_disc_image(&dir.join("missing.mds")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_cue_with_numbers_past_any_disc() {
        let dir = temp("cue-huge");
        std::fs::write(dir.join("a.bin"), b"x").unwrap();
        let cue = |at: &str| parse_cue(&format!("FILE \"a.bin\" BINARY\n TRACK 01 MODE1/2352\n INDEX 01 {at}\n"), &dir);
        assert!(cue("18446744073709551615:00:00").is_none());
        assert!(cue("00:18446744073709551615:00").is_none());
        assert!(cue("00:00:18446744073709551615").is_none());
        assert_eq!(cue("00:00:01").map(|t| t.start), Some(2352));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn runs_join() {
        let mut v = Vec::new();
        push_run(&mut v, Some(0), 10);
        push_run(&mut v, Some(10), 5);
        push_run(&mut v, None, 3);
        push_run(&mut v, None, 3);
        push_run(&mut v, Some(100), 1);
        assert_eq!(v, vec![(Some(0), 15), (None, 6), (Some(100), 1)]);
    }
}
