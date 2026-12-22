//! Which console a file or a folder has games for, told by what is in it and never by its name: an .iso can be either
//! Xbox's, another console's or a PC's, and so can a .chd. Only a few small parts are read, and nothing in them is
//! trusted: they may be cut short, damaged or made to do harm.
//!
//! Another console is a line in `file`, its images' extensions in `IMAGES`, and `BY_PROGRAM` when its games come as folders.
use super::Console;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// What was found.
#[derive(Clone, PartialEq, Debug)]
pub enum Seen {
    /// Games for these consoles (a folder can have some for several).
    Games(Vec<Console>),
    /// A console's disc, with its list of files cut off or damaged.
    Damaged,
    /// A console's disc without a game.
    Empty,
    /// Nothing of a console's.
    Other,
}

/// A game's program, by its name in the folder or on the disc and how it starts. A disc with both is the newer
/// console's, whose games may have older ones' programs among their files.
const BY_PROGRAM: [(&str, &[u8], Console); 2] = [("default.xex", b"XEX", Console::Xbox360), ("default.xbe", b"XBEH", Console::Xbox)];

/// In a folder, only files with one of these names are opened as disc images.
const IMAGES: [&str; 4] = ["iso", "xiso", "cci", "chd"];
/// How deep, and at how many files and folders, a folder is looked through.
const DEEPEST: u32 = 6;
const MOST_FILES: u32 = 4000;

pub fn look(p: &Path) -> Seen {
    if !p.is_dir() {
        return file(p);
    }
    // (a package's own data, in a folder beside it, isn't a game)
    let mut found = Vec::new();
    if !is_package_data(p) {
        folder(p, DEEPEST, &mut MOST_FILES.clone(), &mut found);
    }
    if found.is_empty() { Seen::Other } else { Seen::Games(found) }
}

fn file(p: &Path) -> Seen {
    // (a pipe or a device would never end)
    if !p.is_file() {
        return Seen::Other;
    }
    if let Some(c) = program(p) {
        return Seen::Games(vec![c]);
    }
    let Ok(mut f) = File::open(p) else { return Seen::Other };
    let mut start = [0u8; 124];
    let got = f.by_ref().take(start.len() as u64).read(&mut start).unwrap_or(0);
    match &start {
        // a package of the Xbox 360's own, signed by a console, by Xbox Live or by Microsoft (they have no extension)
        s if [&b"CON "[..], b"LIVE", b"PIRS"].contains(&&s[..4]) && p.extension().is_none() => Seen::Games(vec![Console::Xbox360]),
        // a compressed image only the original Xbox has: its header's size, the size of its sectors and its version
        s if s.starts_with(b"CCIM") && u32_at(s, 4) == Some(32) && u32_at(s, 24) == Some(2048) && s[28] == 1 => Seen::Games(vec![Console::Xbox]),
        // (the library that unpacks these gives up on some damaged ones with a panic)
        s if got == s.len() && s.starts_with(b"MComprHD") => {
            std::panic::catch_unwind(|| Chd::open(f, s).map(|mut c| xbox_disc(&mut c))).ok().flatten().unwrap_or(Seen::Other)
        }
        _ => xbox_disc(&mut f),
    }
}

/// A game's program itself, in its folder.
fn program(p: &Path) -> Option<Console> {
    let name = p.file_name()?.to_string_lossy().to_lowercase();
    let (_, magic, console) = BY_PROGRAM.iter().find(|b| b.0 == name)?;
    let mut start = vec![0u8; magic.len()];
    File::open(p).and_then(|mut f| f.read_exact(&mut start)).ok()?;
    (start == *magic).then_some(*console)
}

fn is_package_data(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("data"))
}

/// `left`: how many more files and folders are looked at.
fn folder(dir: &Path, depth: u32, left: &mut u32, found: &mut Vec<Console>) {
    let (mut folders, mut files): (Vec<PathBuf>, Vec<PathBuf>) = Default::default();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if *left == 0 {
            break;
        }
        *left -= 1;
        match e.file_type() {
            Ok(t) if t.is_dir() => folders.push(e.path()),
            Ok(_) => files.push(e.path()),
            _ => {}
        }
    }
    // a game's own folder: the rest in it is its files
    let own: Vec<Console> = files.iter().filter(|p| p.is_file()).filter_map(|p| program(p)).collect();
    if let Some((.., c)) = BY_PROGRAM.iter().find(|b| own.contains(&b.2)) {
        add(found, *c);
        return;
    }
    let worth_opening = |p: &&PathBuf| p.extension().is_none_or(|e| IMAGES.iter().any(|i| e.eq_ignore_ascii_case(i)));
    for p in files.iter().filter(worth_opening) {
        if found.len() == Console::ALL.len() {
            return;
        }
        if let Seen::Games(all) = file(p) {
            all.into_iter().for_each(|c| add(found, c));
        }
    }
    for f in folders.iter().filter(|f| depth > 0 && !is_package_data(f)) {
        if found.len() == Console::ALL.len() || *left == 0 {
            return;
        }
        folder(f, depth - 1, left, found);
    }
}

fn add(found: &mut Vec<Console>, c: Console) {
    if !found.contains(&c) {
        found.push(c);
    }
}

// ------------------------------------------------------------------------------------------------- what is on a disc

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// A disc image's bytes, however they are stored.
trait Disc {
    fn read(&mut self, at: u64, buf: &mut [u8]) -> Option<()>;
}

impl Disc for File {
    fn read(&mut self, at: u64, buf: &mut [u8]) -> Option<()> {
        self.seek(SeekFrom::Start(at)).ok()?;
        self.read_exact(buf).ok()
    }
}

const SECTOR: u64 = 2048;
/// The largest list of files in a disc's top folder that is read: a disc's has a few dozen.
const MOST_NAMES: u32 = 1 << 20;

/// A disc of either Xbox: they have the same file system, and differ in the program they start.
fn xbox_disc(d: &mut dyn Disc) -> Seen {
    const MAGIC: &[u8; 20] = b"MICROSOFT*XBOX*MEDIA";
    // where the game's part starts: at once when it is all there is, else after the part for DVD players, whose size
    // differs between the original Xbox's discs and the Xbox 360's three kinds (and two places tools put it)
    for start in [0u64, 0x18300000, 0xFD90000, 0x2080000, 0x20600, 0xFB20] {
        let mut head = [0u8; 28];
        if d.read(start + 32 * SECTOR, &mut head).is_none() || &head[..20] != MAGIC {
            continue;
        }
        let (Some(sector), Some(size)) = (u32_at(&head, 20), u32_at(&head, 24)) else { continue };
        if size == 0 {
            return Seen::Empty;
        }
        if size > MOST_NAMES {
            return Seen::Damaged;
        }
        let mut list = vec![0u8; size as usize];
        if d.read(start + u64::from(sector) * SECTOR, &mut list).is_none() {
            return Seen::Damaged;
        }
        let names = names(&list);
        return match BY_PROGRAM.iter().find(|b| names.iter().any(|n| n.eq_ignore_ascii_case(b.0.as_bytes()))) {
            Some((.., c)) => Seen::Games(vec![*c]),
            None if names.is_empty() => Seen::Damaged,
            None => Seen::Empty,
        };
    }
    Seen::Other
}

/// The names in a folder's list on the disc: a tree, whose entries say where the next ones are.
fn names(list: &[u8]) -> Vec<&[u8]> {
    let mut found = Vec::new();
    let mut todo = vec![0usize];
    let mut seen = std::collections::HashSet::new();
    while let Some(at) = todo.pop() {
        // (an entry can point back at one before it)
        if !seen.insert(at) {
            continue;
        }
        let Some(e) = list.get(at..at + 14) else { continue };
        let Some(name) = list.get(at + 14..at + 14 + usize::from(e[13])) else { continue };
        // (what fills up a sector)
        if e[..4] == [0xFF; 4] || name.is_empty() {
            continue;
        }
        found.push(name);
        todo.extend([[e[0], e[1]], [e[2], e[3]]].map(|n| usize::from(u16::from_le_bytes(n)) * 4).into_iter().filter(|n| *n > 0));
    }
    found
}

/// The most parts a compressed image is cut into: 32 GB in the 4 KB chdman makes them for a DVD.
const MOST_PARTS: u64 = 8 << 20;

/// A disc image compressed by MAME's chdman.
struct Chd {
    chd: chd::Chd<File>,
    hunk: u64,
    /// The part read last.
    last: Option<(u64, Vec<u8>)>,
}

impl Chd {
    /// `head`: how the file starts. Its sizes are checked before anything is made as large as they say.
    fn open(f: File, head: &[u8; 124]) -> Option<Chd> {
        let be = |at: usize, n: usize| head[at..at + n].iter().fold(0u64, |v, b| v << 8 | u64::from(*b));
        let (length, version, size, hunk) = (be(8, 4), be(12, 4), be(32, 8), be(56, 4));
        if length != 124 || version != 5 || !(512..=1 << 20).contains(&hunk) || size / hunk > MOST_PARTS {
            return None;
        }
        Some(Chd { chd: chd::Chd::open(f, None).ok()?, hunk, last: None })
    }
}

impl Disc for Chd {
    fn read(&mut self, at: u64, buf: &mut [u8]) -> Option<()> {
        let mut done = 0;
        while done < buf.len() {
            let (n, from) = ((at + done as u64) / self.hunk, ((at + done as u64) % self.hunk) as usize);
            if self.last.as_ref().is_none_or(|l| l.0 != n) {
                let (mut packed, mut out) = (Vec::new(), self.chd.get_hunksized_buffer());
                self.chd.hunk(u32::try_from(n).ok()?).ok()?.read_hunk_in(&mut packed, &mut out).ok()?;
                self.last = Some((n, out));
            }
            let part = self.last.as_ref()?.1.get(from..).filter(|p| !p.is_empty())?;
            let len = part.len().min(buf.len() - done);
            buf[done..done + len].copy_from_slice(&part[..len]);
            done += len;
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A folder of its own for each test.
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("pogue-detect-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
        fn write(&self, name: &str, what: &[u8]) -> PathBuf {
            let p = self.0.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, what).unwrap();
            p
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A disc's game part with these files in its top folder, each the right-hand side of the one before.
    fn disc(files: &[&str]) -> Vec<u8> {
        let mut list = Vec::new();
        for (i, f) in files.iter().enumerate() {
            let size = (14 + f.len()).next_multiple_of(4);
            let next = if i + 1 < files.len() { (list.len() + size) / 4 } else { 0 };
            let start = list.len();
            list.extend([0u8, 0]);
            list.extend((next as u16).to_le_bytes());
            list.extend([40u32, 100].map(u32::to_le_bytes).concat());
            list.extend([0x80, f.len() as u8]);
            list.extend(f.as_bytes());
            list.resize(start + size, 0xFF);
        }
        list.resize(2048, 0xFF);
        let mut d = vec![0u8; 0x10000];
        d.extend(b"MICROSOFT*XBOX*MEDIA");
        d.extend([33u32, 2048].map(u32::to_le_bytes).concat());
        d.resize(33 * 2048, 0);
        d.extend(list);
        d.resize(42 * 2048, 0);
        d
    }

    fn games(all: &[Console]) -> Seen {
        Seen::Games(all.to_vec())
    }

    #[test]
    fn the_same_disc_for_either_console() {
        let d = Dir::new("discs");
        for (files, console) in [(&["media", "default.xbe"][..], Console::Xbox), (&["AvatarAssetPack", "Default.XEX", "zz"], Console::Xbox360),
                                 (&["default.xbe", "default.xex"], Console::Xbox360)] {
            // only its game part, and a full disc of each kind, whatever they are called
            for start in [0u64, 0x18300000, 0xFD90000, 0x2080000] {
                let p = d.0.join("game.iso");
                let mut f = File::create(&p).unwrap();
                f.seek(SeekFrom::Start(start)).unwrap();
                f.write_all(&disc(files)).unwrap();
                assert_eq!(look(&p), games(&[console]), "{files:?} at {start:#x}");
            }
        }
        assert_eq!(look(&d.write("no name", &disc(&["default.xbe"]))), games(&[Console::Xbox]));
        assert_eq!(look(&d.write("video.iso", &disc(&["readme.txt"]))), Seen::Empty);
    }

    #[test]
    fn a_playstation_disc_is_no_xbox_ones() {
        let d = Dir::new("playstation");
        // the mark of its 17th sector, for sectors of 2048 bytes (.iso) and whole ones of 2352 (.bin), with a disc's rest
        // after it and an Xbox program's name among its files
        for (name, sector, skip) in [("a.iso", 2048usize, 0usize), ("a.bin", 2352, 24), ("a.img", 2352, 16)] {
            let mut b = vec![0u8; sector * 400];
            b[16 * sector + skip..][..19].copy_from_slice(b"\x01CD001\x01\0PLAYSTATION");
            b[23 * sector + skip..][..11].copy_from_slice(b"default.xbe");
            assert_eq!(look(&d.write(name, &b)), Seen::Other, "{name}");
        }
        assert_eq!(look(&d.write("a.cue", b"FILE \"a.bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n")), Seen::Other);
        assert_eq!(look(&d.0), Seen::Other);
    }

    #[test]
    fn broken_and_hostile_discs() {
        let d = Dir::new("broken");
        let whole = disc(&["a", "default.xbe"]);
        for len in [0, 3, 0x10000, 0x10013, 0x1001B] {
            assert_eq!(look(&d.write("cut.iso", &whole[..len])), Seen::Other, "{len}");
        }
        for len in [0x1001C, 33 * 2048, 33 * 2048 + 40, 34 * 2048 - 1] {
            assert_eq!(look(&d.write("cut.iso", &whole[..len])), Seen::Damaged, "{len}");
        }
        // a list that never ends, one far away, one too large, and ones that say nothing or point back at themselves
        for (at, what) in [(0x10014, u32::MAX), (0x10018, u32::MAX), (0x10018, MOST_NAMES + 1)] {
            let mut b = whole.clone();
            b[at..at + 4].copy_from_slice(&what.to_le_bytes());
            assert_eq!(look(&d.write("a.iso", &b)), Seen::Damaged);
        }
        let list = 33 * 2048;
        for (what, seen) in [(0u8, Seen::Damaged), (0xFF, Seen::Damaged), (1, Seen::Empty)] {
            let mut b = whole.clone();
            b[list..list + 2048].fill(what);
            assert_eq!(look(&d.write("a.iso", &b)), seen, "{what}");
        }
        // nothing in it makes it stop, whatever it is
        let mut r = 12345u64;
        for n in 0..300 {
            let mut b = whole.clone();
            for x in &mut b[if n % 2 == 0 { list } else { 0x10014 }..list + 200] {
                r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *x = (r >> 40) as u8;
            }
            look(&d.write("a.iso", &b));
        }
    }

    #[test]
    fn folders_and_loose_files() {
        let d = Dir::new("folders");
        assert_eq!(look(&d.0), Seen::Other);
        assert_eq!(look(&d.0.join("not there")), Seen::Other);
        let xbe = d.write("one/Game/Default.xbe", b"XBEH and the rest");
        assert_eq!((look(&xbe), look(&d.0)), (games(&[Console::Xbox]), games(&[Console::Xbox])));
        // named as a game's program, and something else
        assert_eq!(look(&d.write("two/default.xex", b"MZ")), Seen::Other);
        d.write("three/default.xex", b"XEX2 and the rest");
        // what is in a game's folder is its own
        d.write("three/videos/default.xbe", b"XBEH");
        assert_eq!(look(&d.0.join("three")), games(&[Console::Xbox360]));
        assert_eq!(look(&d.0).sorted(), games(&[Console::Xbox360, Console::Xbox]));
        // a package, and its data beside it
        let god = d.0.join("WET/425307DB/00007000");
        d.write("WET/425307DB/00007000/F5D5.data/Data0000", b"LIVE of something else");
        assert_eq!(look(&d.0.join("WET")), Seen::Other);
        d.write("WET/425307DB/00007000/F5D5", b"LIVE and the rest");
        assert_eq!((look(&d.0.join("WET")), look(&god.join("F5D5")), look(&god.join("F5D5.data"))), (games(&[Console::Xbox360]), games(&[Console::Xbox360]), Seen::Other));
        assert_eq!(look(&d.write("LIVE.txt", b"LIVE and the rest")), Seen::Other);
        // a folder of images of both, and one that is neither's
        for (n, f) in [("a.iso", "default.xbe"), ("b.ISO", "default.xex")] {
            d.write(&format!("images/{n}"), &disc(&[f]));
        }
        d.write("images/c.iso", &[0; 0x20000]);
        assert_eq!(look(&d.0.join("images")).sorted(), games(&[Console::Xbox360, Console::Xbox]));
        // a pipe never answers
        let pipe = std::ffi::CString::new(d.0.join("pipe/x.iso").to_str().unwrap()).unwrap();
        std::fs::create_dir_all(d.0.join("pipe")).unwrap();
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        assert_eq!((look(&d.0.join("pipe")), look(&d.0.join("pipe/x.iso"))), (Seen::Other, Seen::Other));
        // a link back to a folder it is in
        std::os::unix::fs::symlink(&d.0, d.0.join("images/again")).unwrap();
        assert_eq!(look(&d.0.join("pipe")), Seen::Other);
    }

    impl Seen {
        fn sorted(self) -> Seen {
            match self {
                Seen::Games(mut g) => {
                    g.sort_by_key(|c| *c as usize);
                    Seen::Games(g)
                }
                s => s,
            }
        }
    }

    #[test]
    fn compressed_images() {
        // made by `chdman createdvd` from disc()'s images, and a disc of another console's
        let (xbox, xbox360, other) = (include_bytes!("../testdata/xbox.chd"), include_bytes!("../testdata/xbox360.chd"), include_bytes!("../testdata/other.chd"));
        let d = Dir::new("chd");
        assert_eq!(look(&d.write("a.chd", xbox)), games(&[Console::Xbox]));
        assert_eq!(look(&d.write("a.chd", xbox360)), games(&[Console::Xbox360]));
        assert_eq!(look(&d.write("a.chd", other)), Seen::Other);
        // cut short anywhere, sizes that can't be, and any byte wrong
        for len in 0..xbox.len() {
            look(&d.write("a.chd", &xbox[..len]));
        }
        for at in 0..xbox.len() {
            for with in [0u8, 0x7F, 0xFF] {
                let mut b = xbox.to_vec();
                b[at] = with;
                look(&d.write("a.chd", &b));
            }
        }
        let mut cci = b"CCIM".to_vec();
        cci.extend([32u32, 0, 0, 0, 0, 2048, 1].map(u32::to_le_bytes).concat());
        assert_eq!(look(&d.write("a.cci", &cci)), games(&[Console::Xbox]));
        assert_eq!(look(&d.write("a.cci", b"CCIM")), Seen::Other);
    }
}
