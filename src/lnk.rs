//! Reading Windows shortcut (.lnk) files, enough to find what an installer installed: the target path, working
//! folder and arguments. Follows [MS-SHLLINK]; for links without a LinkInfo block, falls back to any drive path in
//! the file.

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Link {
    pub target: Option<String>,
    pub working_dir: Option<String>,
    pub arguments: Option<String>,
    pub name: Option<String>,
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}
fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
fn cstr(d: &[u8], o: usize) -> Option<String> {
    let s = d.get(o..)?;
    let end = s.iter().position(|&b| b == 0)?;
    Some(String::from_utf8_lossy(&s[..end]).to_string())
}
fn wstr(d: &[u8], o: usize) -> Option<String> {
    let mut v = Vec::new();
    let mut i = o;
    loop {
        let c = u16_at(d, i)?;
        if c == 0 {
            break;
        }
        v.push(c);
        i += 2;
    }
    Some(String::from_utf16_lossy(&v))
}

pub fn parse(d: &[u8]) -> Option<Link> {
    if u32_at(d, 0)? != 0x4C {
        return None;
    }
    let flags = u32_at(d, 0x14)?;
    let unicode = flags & 0x80 != 0;
    let mut o = 0x4C;
    let mut link = Link::default();
    if flags & 0x1 != 0 {
        o += 2 + u16_at(d, o)? as usize;
    }
    if flags & 0x2 != 0 {
        let size = u32_at(d, o)? as usize;
        let header = u32_at(d, o + 4)? as usize;
        let info_flags = u32_at(d, o + 8)?;
        if info_flags & 0x1 != 0 {
            let suffix_off = u32_at(d, o + 24)? as usize;
            let mut base = if header >= 0x24 {
                let uoff = u32_at(d, o + 28)? as usize;
                wstr(d, o + uoff)
            } else {
                None
            };
            if base.is_none() {
                base = cstr(d, o + u32_at(d, o + 16)? as usize);
            }
            let suffix = cstr(d, o + suffix_off).unwrap_or_default();
            link.target = base.map(|b| b + &suffix).filter(|s| !s.is_empty());
        }
        o += size;
    }
    let strings = [&mut link.name, &mut None, &mut link.working_dir, &mut link.arguments, &mut None];
    let bits = [0x4, 0x8, 0x10, 0x20, 0x40];
    let mut relative = None;
    for (i, bit) in bits.iter().enumerate() {
        if flags & bit == 0 {
            continue;
        }
        let n = u16_at(d, o)? as usize;
        o += 2;
        let s = if unicode {
            let v: Vec<u16> = (0..n).filter_map(|k| u16_at(d, o + 2 * k)).collect();
            o += 2 * n;
            String::from_utf16_lossy(&v)
        } else {
            let s = String::from_utf8_lossy(d.get(o..o + n)?).to_string();
            o += n;
            s
        };
        if i == 1 {
            relative = Some(s);
        } else {
            *strings[i] = Some(s);
        }
    }
    if link.target.is_none() {
        link.target = drive_path_in(d).or(relative);
    }
    Some(link)
}

/// More than a Windows path has: as far as one is read.
const LONGEST: usize = 1024;

/// The longest "X:\..." path in the file, as UTF-16 or ANSI.
fn drive_path_in(d: &[u8]) -> Option<String> {
    let mut best: Option<String> = None;
    let mut consider = |s: String| {
        if s.len() > 3 && best.as_ref().map(|b| s.len() > b.len()).unwrap_or(true) {
            best = Some(s);
        }
    };
    let ok = |c: u16| c >= 0x20 && c != u16::from(b'"') && c < 0xD800;
    // UTF-16
    for start in 0..d.len().saturating_sub(6) {
        let c0 = u16_at(d, start).unwrap_or(0);
        if (c0 as u8 as char).is_ascii_alphabetic() && c0 < 0x80 && u16_at(d, start + 2) == Some(b':' as u16) && u16_at(d, start + 4) == Some(b'\\' as u16) {
            let mut v = Vec::new();
            let mut i = start;
            while let Some(c) = u16_at(d, i) {
                if !ok(c) || v.len() >= LONGEST {
                    break;
                }
                v.push(c);
                i += 2;
            }
            consider(String::from_utf16_lossy(&v));
        }
        if d[start].is_ascii_alphabetic() && d.get(start + 1) == Some(&b':') && d.get(start + 2) == Some(&b'\\') {
            let most = &d[start..d.len().min(start + LONGEST)];
            let end = start + most.iter().position(|&b| b < 0x20 || b >= 0x7F || b == b'"').unwrap_or(most.len());
            consider(String::from_utf8_lossy(&d[start..end]).to_string());
        }
    }
    best
}

/// Is this shortcut (by its file name, target or arguments) an uninstaller, a readme or a web link, rather than the game?
pub fn is_not_the_game(file_name: &str, link: &Link) -> bool {
    let words = ["uninstall", "unins0", "uninst", "remove", "readme", "manual", "support", "website", "eula", "licen"];
    let mut hay = file_name.to_lowercase();
    for s in [&link.target, &link.arguments, &link.name].into_iter().flatten() {
        hay.push(' ');
        hay.push_str(&s.to_lowercase());
    }
    words.iter().any(|w| hay.contains(w))
        || link.target.as_deref().map(|t| {
            let t = t.to_lowercase();
            t.ends_with(".url") || t.ends_with(".txt") || t.ends_with(".pdf") || t.ends_with(".htm") || t.ends_with(".html")
        }).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(target: &str, workdir: &str) -> Vec<u8> {
        // header with HasLinkInfo | HasWorkingDir | IsUnicode
        let mut d = vec![0u8; 0x4C];
        d[0] = 0x4C;
        d[0x14..0x18].copy_from_slice(&(0x2u32 | 0x10 | 0x80).to_le_bytes());
        // LinkInfo: header 0x1C, local base path at 0x1C, suffix "" after it
        let base = target.as_bytes();
        let size = 0x1C + base.len() + 1 + 1;
        let mut li = vec![0u8; 0x1C];
        li[0..4].copy_from_slice(&(size as u32).to_le_bytes());
        li[4..8].copy_from_slice(&0x1Cu32.to_le_bytes());
        li[8..12].copy_from_slice(&1u32.to_le_bytes());
        li[16..20].copy_from_slice(&0x1Cu32.to_le_bytes());
        li[24..28].copy_from_slice(&((0x1C + base.len() + 1) as u32).to_le_bytes());
        li.extend_from_slice(base);
        li.push(0);
        li.push(0);
        d.extend(li);
        let w: Vec<u16> = workdir.encode_utf16().collect();
        d.extend((w.len() as u16).to_le_bytes());
        for c in w {
            d.extend(c.to_le_bytes());
        }
        d
    }

    #[test]
    fn link_info() {
        let l = parse(&build("C:\\Games\\Halo Wars 2\\xgameplatform.exe", "C:\\Games\\Halo Wars 2")).unwrap();
        assert_eq!(l.target.as_deref(), Some("C:\\Games\\Halo Wars 2\\xgameplatform.exe"));
        assert_eq!(l.working_dir.as_deref(), Some("C:\\Games\\Halo Wars 2"));
    }

    #[test]
    fn fallback_scan() {
        let mut d = vec![0u8; 0x4C];
        d[0] = 0x4C;
        d.extend(b"junk\0C:\\Program Files\\Game\\game.exe\0more");
        assert_eq!(parse(&d).unwrap().target.as_deref(), Some("C:\\Program Files\\Game\\game.exe"));
    }

    #[test]
    fn a_path_without_end() {
        let mut d = vec![0u8; 0x4C];
        d[0] = 0x4C;
        d.extend("C:\\".repeat(200_000).bytes());
        assert_eq!(parse(&d).unwrap().target.map(|t| t.len()), Some(LONGEST));
    }

    #[test]
    fn made_by_wine() {
        // shortcuts made by a 32-bit installer (IShellLink) in a wine-pogue prefix
        let game = parse(include_bytes!("testdata/game.lnk")).unwrap();
        assert_eq!(game.target.as_deref().map(|t| t.to_lowercase()),
                   Some("c:\\program files (x86)\\test studio\\iso test game\\content\\test.exe".into()));
        assert!(!is_not_the_game("Iso Test Game.lnk", &game));
        let un = parse(include_bytes!("testdata/uninstall.lnk")).unwrap();
        assert!(is_not_the_game("Uninstall Iso Test Game.lnk", &un));
    }

    #[test]
    fn uninstallers() {
        let game = Link { target: Some("C:\\Games\\X\\x.exe".into()), ..Default::default() };
        let unins = Link { target: Some("C:\\Games\\X\\unins000.exe".into()), ..Default::default() };
        assert!(!is_not_the_game("X.lnk", &game));
        assert!(is_not_the_game("X.lnk", &unins));
        assert!(is_not_the_game("Uninstall X.lnk", &game));
    }
}
