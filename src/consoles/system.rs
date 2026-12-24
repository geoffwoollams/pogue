//! What a game was made for, as the player knows it: one runner can play the games of several consoles. Told by what is in
//! the file, as in detect.rs, from a few small parts of it.
use super::detect::Disc;
use super::Console;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum System {
    Nes,
    Snes,
    N64,
    GameCube,
    Wii,
    GameBoy,
    GameBoyColor,
    GameBoyAdvance,
    Nds,
    MasterSystem,
    MegaDrive,
    Dreamcast,
    Psp,
    Adventure,
    Flash,
    Shockwave,
    Linux,
}

impl System {
    pub const ALL: [System; 17] = [System::Nes, System::Snes, System::N64, System::GameCube, System::Wii, System::GameBoy, System::GameBoyColor, System::GameBoyAdvance,
                                   System::Nds, System::MasterSystem, System::MegaDrive, System::Dreamcast, System::Psp, System::Adventure, System::Flash,
                                   System::Shockwave, System::Linux];

    /// As the runners' `info` has it.
    pub fn key(self) -> &'static str {
        match self {
            System::Nes => "nes",
            System::Snes => "snes",
            System::N64 => "n64",
            System::GameCube => "gamecube",
            System::Wii => "wii",
            System::GameBoy => "gb",
            System::GameBoyColor => "gbc",
            System::GameBoyAdvance => "gba",
            System::Nds => "nds",
            System::MasterSystem => "mastersystem",
            System::MegaDrive => "megadrive",
            System::Dreamcast => "dreamcast",
            System::Psp => "psp",
            System::Adventure => "adventure",
            System::Flash => "flash",
            System::Shockwave => "shockwave",
            System::Linux => "linux",
        }
    }
    /// What such a game is called in the library.
    pub fn label(self) -> &'static str {
        match self {
            System::Nes => n!("NES game"),
            System::Snes => n!("Super NES game"),
            System::N64 => n!("Nintendo 64 game"),
            System::GameCube => n!("GameCube game"),
            System::Wii => n!("Wii game"),
            System::GameBoy => n!("Game Boy game"),
            System::GameBoyColor => n!("Game Boy Color game"),
            System::GameBoyAdvance => n!("Game Boy Advance game"),
            System::Nds => n!("Nintendo DS game"),
            System::MasterSystem => n!("Master System game"),
            System::MegaDrive => n!("Mega Drive game"),
            System::Dreamcast => n!("Dreamcast game"),
            System::Psp => n!("PSP game"),
            System::Adventure => n!("Classic adventure"),
            System::Flash => n!("Flash game"),
            System::Shockwave => n!("Shockwave game"),
            System::Linux => n!("Linux game"),
        }
    }
    /// Its name, in the library's filter.
    pub fn name(self) -> &'static str {
        match self {
            System::Nes => "NES",
            System::Snes => "Super NES",
            System::N64 => "Nintendo 64",
            System::GameCube => "GameCube",
            System::Wii => "Wii",
            System::GameBoy => "Game Boy",
            System::GameBoyColor => "Game Boy Color",
            System::GameBoyAdvance => "Game Boy Advance",
            System::Nds => "Nintendo DS",
            System::MasterSystem => "Master System",
            System::MegaDrive => "Mega Drive",
            System::Dreamcast => "Dreamcast",
            System::Psp => "PSP",
            System::Adventure => t!("Classic adventures"),
            System::Flash => "Flash",
            System::Shockwave => "Shockwave",
            System::Linux => "Linux",
        }
    }
    /// What plays it.
    pub fn console(self) -> Console {
        match self {
            System::GameCube | System::Wii => Console::Nintendo,
            System::Nds => Console::Nds,
            System::Dreamcast => Console::Dreamcast,
            System::Psp => Console::Psp,
            System::Adventure => Console::Adventure,
            System::Flash | System::Shockwave => Console::Flash,
            System::Linux => Console::Linux,
            System::Nes | System::Snes | System::N64 | System::GameBoy | System::GameBoyColor | System::GameBoyAdvance | System::MasterSystem | System::MegaDrive => Console::Cartridge,
        }
    }
    pub fn from_key(k: &str) -> Option<System> {
        System::ALL.into_iter().find(|s| s.key() == k)
    }
}

/// The names such files have, beside those of discs: in a folder only these are opened.
pub const FILES: [&str; 31] = ["nes", "sfc", "smc", "z64", "n64", "v64", "gcm", "gcz", "rvz", "wia", "wbfs", "ciso", "wad", "gb", "gbc", "gba", "nds", "srl",
                               "sms", "md", "gen", "smd", "gdi", "cdi", "swf", "dcr", "dir", "dxr", "appimage", "dsi", "zip"];

/// The start of every Nintendo handheld's picture, which it won't start a game without.
const LOGO_GB: [u8; 8] = [0xCE, 0xED, 0x66, 0x66, 0xCC, 0x0D, 0x00, 0x0B];
const LOGO_GBA: [u8; 8] = [0x24, 0xFF, 0xAE, 0x51, 0x69, 0x9A, 0xA2, 0x21];
const GAMECUBE: [u8; 4] = [0xC2, 0x33, 0x9F, 0x3D];
const WII: [u8; 4] = [0x5D, 0x1C, 0x9E, 0xA3];
pub const DREAMCAST: &[u8; 15] = b"SEGA SEGAKATANA";

fn at<const N: usize>(d: &mut dyn Disc, place: u64) -> Option<[u8; N]> {
    let mut b = [0u8; N];
    d.read(place, &mut b).map(|_| b)
}

fn nintendo_disc(d: &mut dyn Disc, start: u64) -> Option<System> {
    let head: [u8; 32] = at(d, start)?;
    match () {
        _ if head[24..28] == WII => Some(System::Wii),
        _ if head[28..32] == GAMECUBE => Some(System::GameCube),
        _ => None,
    }
}

/// A cartridge's, a Nintendo disc's, a Flash or Shockwave film's or a Linux program's file. `size`: the file's.
pub fn tell(d: &mut dyn Disc, size: u64) -> Option<System> {
    let head: [u8; 16] = at(d, 0)?;
    let le = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    match &head {
        h if h.starts_with(b"NES\x1a") => return Some(System::Nes),
        // the same game in three orders of its bytes
        h if [[0x80, 0x37, 0x12, 0x40], [0x37, 0x80, 0x40, 0x12], [0x40, 0x12, 0x37, 0x80]].iter().any(|m| h.starts_with(m)) => return Some(System::N64),
        // (a version nobody made is another kind of file)
        h if [&b"FWS"[..], b"CWS", b"ZWS"].contains(&&h[..3]) && (1..=60).contains(&h[3]) => return Some(System::Flash),
        h if h.starts_with(b"RIFX") && [&b"MV93"[..], b"FGDM", b"FGDC"].contains(&&h[8..12]) => return Some(System::Shockwave),
        h if h.starts_with(b"XFIR") && [&b"39VM"[..], b"MDGF", b"CDGF"].contains(&&h[8..12]) => return Some(System::Shockwave),
        h if h.starts_with(b"\x7fELF") => return (h[8..10] == *b"AI" && [1, 2].contains(&h[10])).then_some(System::Linux),
        // compressed images of Nintendo's discs, which say which of the two they are
        h if h.starts_with(b"RVZ\x01") || h.starts_with(b"WIA\x01") => {
            return match at::<4>(d, 0x48)? { [0, 0, 0, 1] => Some(System::GameCube), [0, 0, 0, 2] => Some(System::Wii), _ => None };
        }
        h if h.starts_with(&[0x01, 0xC0, 0x0B, 0xB1]) => return match le(&h[4..]) { 0 => Some(System::GameCube), 1 => Some(System::Wii), _ => None },
        h if h.starts_with(b"WBFS") => return (9..=20).contains(&h[8]).then(|| nintendo_disc(d, 1 << h[8]))?,
        // (the PlayStation's handheld has another kind of file with this start, whose header is 24 bytes)
        h if h.starts_with(b"CISO") && le(&h[4..]) >= 0x8000 => return nintendo_disc(d, 0x8000),
        h if *h == [0, 0, 0, 0x20, b'I', b's', 0, 0, h[8], h[9], h[10], h[11], h[12], h[13], h[14], h[15]] => return Some(System::Wii),
        _ => {}
    }
    if let Some(s) = nintendo_disc(d, 0) {
        return Some(s);
    }
    if at(d, 0x104) == Some(LOGO_GB) {
        return at::<1>(d, 0x143).map(|c| if c[0] & 0x80 != 0 { System::GameBoyColor } else { System::GameBoy });
    }
    if at(d, 4) == Some(LOGO_GBA) && at(d, 0xB2) == Some([0x96]) {
        return Some(System::GameBoyAdvance);
    }
    if at(d, 0xC0) == Some(LOGO_GBA) && at(d, 0x15C) == Some([0x56, 0xCF]) {
        return Some(System::Nds);
    }
    // (cartridges of these are small; the marks further on could be anywhere in a large file)
    if size > 16 << 20 {
        return None;
    }
    if let Some(name) = at::<16>(d, 0x100) {
        let name = String::from_utf8_lossy(&name).to_string();
        let name = name.trim_start();
        // (what was plugged into it has other games)
        if name.starts_with("SEGA") && !["SEGA 32X", "SEGA PICO", "SEGA SEGAKATANA", "SEGADISC"].iter().any(|o| name.starts_with(o)) {
            return Some(System::MegaDrive);
        }
    }
    if size % 1024 == 512 && head[8..11] == [0xAA, 0xBB, 0x06] {
        return Some(System::MegaDrive);
    }
    for place in [0x7FF0u64, 0x3FF0, 0x1FF0] {
        if let Some(mark) = at::<16>(d, place).filter(|m| m.starts_with(b"TMR SEGA")) {
            // (the others are the handheld's)
            return [3, 4].contains(&(mark[15] >> 4)).then_some(System::MasterSystem);
        }
    }
    let extra = if size % 1024 == 512 { 512 } else { 0 };
    for place in [0x7FC0u64, 0xFFC0, 0x40FFC0] {
        let Some(h) = at::<32>(d, place + extra) else { continue };
        let (not, sum) = (u16::from_le_bytes([h[28], h[29]]), u16::from_le_bytes([h[30], h[31]]));
        if not ^ sum == 0xFFFF && h[21] & 0xE0 == 0x20 && h[23] <= 0x0D && h[..21].iter().all(|c| *c >= 0x20) {
            return Some(System::Snes);
        }
    }
    None
}

/// The files a .gdi names, in its folder's words: a line for each track, with the file's name in the fifth place.
pub fn gdi_files(text: &str) -> Vec<String> {
    let mut lines = text.lines();
    let Some(count) = lines.next().and_then(|l| l.trim().parse::<usize>().ok()).filter(|n| (3..=99).contains(n)) else { return Vec::new() };
    lines.take(count).filter_map(|l| {
        let mut rest = l.trim();
        for _ in 0..4 {
            rest = rest.split_once(char::is_whitespace)?.1.trim_start();
        }
        let name = match rest.strip_prefix('"') {
            Some(r) => r.split('"').next()?,
            None => rest.split_whitespace().next()?,
        };
        (!name.is_empty() && !name.contains(['/', '\\'])).then(|| name.to_string())
    }).collect()
}

/// A Dreamcast disc as DiscJuggler wrote it, by the version its last bytes have.
pub fn is_cdi(d: &mut dyn Disc, size: u64) -> bool {
    size > 1 << 20 && at::<8>(d, size - 8).is_some_and(|e| {
        let (version, header) = (u32::from_le_bytes([e[0], e[1], e[2], e[3]]), u32::from_le_bytes([e[4], e[5], e[6], e[7]]));
        [0x8000_0004, 0x8000_0005, 0x8000_0006].contains(&version) && header > 0 && u64::from(header) < size
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Bytes(Vec<u8>);
    impl Disc for Bytes {
        fn read(&mut self, at: u64, buf: &mut [u8]) -> Option<()> {
            let at = at as usize;
            buf.copy_from_slice(self.0.get(at..at.checked_add(buf.len())?)?);
            Some(())
        }
    }

    /// A file of this size with these bytes at these places.
    fn file(size: usize, parts: &[(usize, &[u8])]) -> Option<System> {
        let mut b = vec![0u8; size];
        for (at, p) in parts {
            b[*at..at + p.len()].copy_from_slice(p);
        }
        tell(&mut Bytes(b), size as u64)
    }

    #[test]
    fn each_kind_of_file() {
        let k = 1024;
        for (want, size, parts) in [
            (System::Nes, 40 * k, &[(0, &b"NES\x1a\x02"[..])][..]),
            (System::N64, 1024 * k, &[(0, &[0x80, 0x37, 0x12, 0x40])]),
            (System::N64, 1024 * k, &[(0, &[0x37, 0x80, 0x40, 0x12])]),
            (System::N64, 1024 * k, &[(0, &[0x40, 0x12, 0x37, 0x80])]),
            (System::GameCube, 64 * k, &[(28, &GAMECUBE)]),
            (System::Wii, 64 * k, &[(24, &WII)]),
            (System::Wii, 2048 * k, &[(0, b"WBFS\0\0\0\x01\x09\x15"), (512 + 24, &WII)]),
            (System::GameCube, 64 * k, &[(0, b"RVZ\x01"), (0x48, &[0, 0, 0, 1])]),
            (System::Wii, 64 * k, &[(0, b"WIA\x01"), (0x48, &[0, 0, 0, 2])]),
            (System::Wii, 64 * k, &[(0, &[1, 0xC0, 0x0B, 0xB1, 1])]),
            (System::GameCube, 64 * k, &[(0, b"CISO\0\0\x20\0\x01"), (0x8000 + 28, &GAMECUBE)]),
            (System::Wii, 64 * k, &[(0, b"\0\0\0\x20Is\0\0\0\0\x0a")]),
            (System::GameBoy, 32 * k, &[(0x104, &LOGO_GB)]),
            (System::GameBoyColor, 32 * k, &[(0x104, &LOGO_GB), (0x143, &[0xC0])]),
            (System::GameBoyAdvance, 64 * k, &[(4, &LOGO_GBA), (0xB2, &[0x96])]),
            (System::Nds, 64 * k, &[(0xC0, &LOGO_GBA), (0x15C, &[0x56, 0xCF])]),
            (System::MegaDrive, 512 * k, &[(0x100, b"SEGA MEGA DRIVE ")]),
            (System::MegaDrive, 512 * k, &[(0x100, b" SEGA GENESIS   ")]),
            (System::MegaDrive, 512 * k + 512, &[(8, &[0xAA, 0xBB, 6])]),
            (System::MasterSystem, 32 * k, &[(0x7FF0, b"TMR SEGA\0\0\0\0\0\0\0\x4c")]),
            (System::Snes, 512 * k, &[(0x7FC0, b"A GAME               \x20\x02\x09\0\x01\x33\0\x34\x12\xcb\xed")]),
            (System::Snes, 512 * k + 512, &[(0xFFC0 + 512, b"A GAME               \x31\x02\x09\0\x01\x33\0\x34\x12\xcb\xed")]),
            (System::Flash, 4 * k, &[(0, b"CWS\x08")]),
            (System::Shockwave, 4 * k, &[(0, b"XFIR\0\0\0\0MDGF")]),
            (System::Shockwave, 4 * k, &[(0, b"RIFX\0\0\0\0MV93")]),
            (System::Linux, 4 * k, &[(0, b"\x7fELF\x02\x01\x01\0AI\x02")]),
        ] {
            assert_eq!(file(size, parts), Some(want), "{parts:?}");
        }
    }

    #[test]
    fn what_is_none_of_them() {
        let k = 1024;
        for (size, parts) in [
            (64 * k, &[][..]),
            (3, &[]),
            // a program that isn't an AppImage, the handheld's compressed disc, a handheld's cartridge, what was plugged into another
            (64 * k, &[(0, &b"\x7fELF\x02\x01\x01\0\0\0\0"[..])]),
            (64 * k, &[(0, b"CISO\x18\0\0\0"), (0x8000 + 28, &GAMECUBE)]),
            (32 * k, &[(0x7FF0, b"TMR SEGA\0\0\0\0\0\0\0\x6c")]),
            (512 * k, &[(0x100, b"SEGA 32X        ")]),
            // cut short, and sizes no file has
            (64, &[(0, b"WBFS\0\0\0\x01\xff\xff")]),
            (0x40, &[(0, b"RVZ\x01")]),
            (4 * k, &[(0, b"FWS\xff")]),
            // the mark of another kind of file, a long way into a film
            (17 << 20, &[(0x100, b"SEGA MEGA DRIVE ")]),
        ] {
            assert_eq!(file(size, parts), None, "{parts:?}");
        }
    }

    #[test]
    fn dreamcast_lists() {
        let t = "3\n1 0 4 2352 track01.bin 0\r\n2 756 0 2352 \"track 02.raw\" 0\n3 45000 4 2352 track03.bin 0\n4 9 9 9 more.bin 0\n";
        assert_eq!(gdi_files(t), ["track01.bin", "track 02.raw", "track03.bin"]);
        assert!(gdi_files("").is_empty() && gdi_files("9999999\nx").is_empty() && gdi_files("3\n1 0 4 2352 ../../x 0\n1 2").is_empty());
        let mut b = vec![0u8; 2 << 20];
        assert!(!is_cdi(&mut Bytes(b.clone()), 2 << 20));
        let n = b.len();
        b[n - 8..].copy_from_slice(&[6, 0, 0, 0x80, 0, 1, 0, 0]);
        assert!(is_cdi(&mut Bytes(b), 2 << 20) && !is_cdi(&mut Bytes(Vec::new()), 0));
    }

    #[test]
    fn keys() {
        assert!(System::ALL.iter().all(|s| System::from_key(s.key()) == Some(*s)) && System::from_key("x").is_none());
    }
}
