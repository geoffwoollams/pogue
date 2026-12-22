//! Microsoft's Visual C++ 2012 MFC DLLs for the games that import them (Worms W.M.D. imports mfc110u.dll, which Wine
//! has no copy of). wine-pogue's uwptool.py downloads the redistributable in Pogue's first setup (fetch-frameworks) and
//! unpacks the DLLs a game needs into its prefix: here, as the game starts, from the names the game's executable
//! imports. A game that has its own copy next to its executable keeps it.
use crate::paths;
use crate::runtime::Runtime;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Stdio;

/// The MFC DLLs wine-pogue can unpack (uwptool.py's VCREDIST_MFC).
const MFC: [&str; 4] = ["mfc110.dll", "mfc110u.dll", "mfcm110.dll", "mfcm110u.dll"];

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}
fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// The DLL names (lower case) a PE file imports, and whether it is 32-bit; None when it isn't a PE file.
fn imports(exe: &Path) -> Option<(Vec<String>, bool)> {
    let mut f = std::fs::File::open(exe).ok()?;
    let mut mz = [0u8; 0x40];
    f.read_exact(&mut mz).ok()?;
    let pe = u32_at(&mz, 0x3c)?;
    let mut nt = vec![0u8; 0x400];
    f.seek(SeekFrom::Start(pe as u64)).ok()?;
    let n = f.read(&mut nt).ok()?;
    nt.truncate(n);
    if nt.get(..4)? != b"PE\0\0" {
        return None;
    }
    let sections = u16_at(&nt, 6)?;
    let opt_size = u16_at(&nt, 20)?;
    let magic = u16_at(&nt, 24)?;
    let (is32, dir) = match magic {
        0x10b => (true, 24 + 96),
        0x20b => (false, 24 + 112),
        _ => return None,
    };
    let import_rva = u32_at(&nt, dir + 8)?;
    if import_rva == 0 {
        return Some((Vec::new(), is32));
    }
    let table = 24 + opt_size;
    let mut map = Vec::new();   // (virtual address, virtual size, file offset)
    for i in 0..sections {
        let s = table + i * 40;
        map.push((u32_at(&nt, s + 12)?, u32_at(&nt, s + 8)?.max(u32_at(&nt, s + 16)?), u32_at(&nt, s + 20)?));
    }
    let offset = |rva: usize| map.iter().find(|(va, size, _)| rva >= *va && rva < va + size).map(|(va, _, raw)| rva - va + raw);
    let mut names = Vec::new();
    let mut at = offset(import_rva)? as u64;
    for _ in 0..256 {
        let mut d = [0u8; 20];
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(&mut d).ok()?;
        let name_rva = u32_at(&d, 12)?;
        if name_rva == 0 {
            break;
        }
        let mut name = [0u8; 64];
        f.seek(SeekFrom::Start(offset(name_rva)? as u64)).ok()?;
        let n = f.read(&mut name).ok()?;
        let end = name[..n].iter().position(|c| *c == 0).unwrap_or(n);
        names.push(String::from_utf8_lossy(&name[..end]).to_lowercase());
        at += 20;
    }
    Some((names, is32))
}

/// Unpack the MFC DLLs `exe` imports into `prefix`, unless it has its own beside it; quietly, a game that then fails to
/// start says so itself.
pub fn install_for(rt: &Runtime, exe: &Path, prefix: &Path) {
    let Some((names, is32)) = imports(exe) else { return };
    let dir = exe.parent().unwrap_or(Path::new("."));
    let wanted: Vec<&str> = MFC.iter().copied().filter(|m| names.iter().any(|n| n == m) && !dir.join(m).exists()).collect();
    if wanted.is_empty() {
        return;
    }
    let mut c = rt.python();
    c.arg("install-vcredist")
        .arg(prefix.join("drive_c"))
        .arg(paths::uwp_data().join("frameworks"))
        .arg(if is32 { "x86" } else { "x64" })
        .args(&wanted)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = c.status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_imports_of_a_pe_file() {
        let dir = std::env::temp_dir().join("pogue-vcredist-test");
        let _ = std::fs::create_dir_all(&dir);
        // a minimal PE32 with one import, mfc110u.dll
        let mut b = vec![0u8; 0x400];
        b[0x3c] = 0x40;
        b[0x40..0x44].copy_from_slice(b"PE\0\0");
        b[0x40 + 6] = 1;                                   // one section
        b[0x40 + 20] = 0xe0;                               // optional header size
        b[0x40 + 24..0x40 + 26].copy_from_slice(&0x10bu16.to_le_bytes());
        b[0x40 + 24 + 96 + 8..0x40 + 24 + 96 + 12].copy_from_slice(&0x1000u32.to_le_bytes());   // import table at RVA 0x1000
        let s = 0x40 + 24 + 0xe0;
        b[s + 8..s + 12].copy_from_slice(&0x200u32.to_le_bytes());       // virtual size
        b[s + 12..s + 16].copy_from_slice(&0x1000u32.to_le_bytes());     // virtual address
        b[s + 16..s + 20].copy_from_slice(&0x200u32.to_le_bytes());      // raw size
        b[s + 20..s + 24].copy_from_slice(&0x200u32.to_le_bytes());      // raw offset
        b[0x200 + 12..0x200 + 16].copy_from_slice(&0x1100u32.to_le_bytes());   // first descriptor: name at RVA 0x1100
        b[0x300..0x300 + 12].copy_from_slice(b"MFC110U.dll\0");
        let exe = dir.join("t.exe");
        std::fs::write(&exe, &b).unwrap();
        assert_eq!(imports(&exe), Some((vec!["mfc110u.dll".to_string()], true)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
