//! The runtimes games expect Windows to have and Wine hasn't: Microsoft's Visual C++ MFC DLLs (2005 to 2022; Worms
//! W.M.D. imports mfc110u.dll), the Visual Basic 5/6 runtime and controls, NVIDIA's PhysX legacy software, Wine Mono, and
//! (a knownapps entry names them) DirectX June 2010 DLLs. wine-pogue's uwptool.py downloads each in Pogue's first setup
//! (fetch-frameworks) and unpacks what a game needs into its prefix: here, as the game starts, from the names the
//! game's executable imports. A game that has its own copy next to its executable keeps it.
use crate::paths;
use crate::runtime::Runtime;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Stdio;

/// The MFC DLLs wine-pogue can unpack (uwptool.py's VCREDIST_MFC).
const MFC: [&str; 24] = ["mfc80.dll", "mfc80u.dll", "mfcm80.dll", "mfcm80u.dll", "mfc90.dll", "mfc90u.dll", "mfcm90.dll", "mfcm90u.dll",
    "mfc100.dll", "mfc100u.dll", "mfcm100.dll", "mfcm100u.dll", "mfc110.dll", "mfc110u.dll", "mfcm110.dll", "mfcm110u.dll",
    "mfc120.dll", "mfc120u.dll", "mfcm120.dll", "mfcm120u.dll", "mfc140.dll", "mfc140u.dll", "mfcm140.dll", "mfcm140u.dll"];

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
    let mut nt = Vec::new();
    f.seek(SeekFrom::Start(pe as u64)).ok()?;
    Read::by_ref(&mut f).take(24).read_to_end(&mut nt).ok()?;
    if nt.get(..4)? != b"PE\0\0" {
        return None;
    }
    // (Windows loads no more than 96 sections)
    let sections = u16_at(&nt, 6)?.min(96);
    let opt_size = u16_at(&nt, 20)?;
    // the rest of the header, and the table of sections after it
    Read::by_ref(&mut f).take((opt_size + sections * 40).max(0x400) as u64).read_to_end(&mut nt).ok()?;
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

/// The Visual Basic 5/6 runtimes (uwptool.py's VB_RUNTIMES); a game importing one gets the SP6 common controls too.
const VB_RUNTIMES: [&str; 2] = ["msvbvm60.dll", "msvbvm50.dll"];
/// Visual Basic's common controls (uwptool.py installs every one of the SP6 set): a program that names one of them.
const OCX: [&str; 17] = ["mscomctl.ocx", "comctl32.ocx", "comdlg32.ocx", "mscomct2.ocx", "richtx32.ocx", "mswinsck.ocx",
    "msinet.ocx", "tabctl32.ocx", "msflxgrd.ocx", "mshflxgd.ocx", "msmask32.ocx", "msadodc.ocx", "dblist32.ocx", "comct332.ocx",
    "mschrt20.ocx", "msdatgrd.ocx", "mscal.ocx"];
/// NVIDIA's PhysX legacy loader and what it loads.
const PHYSX: [&str; 5] = ["physxloader.dll", "physxloader64.dll", "physxcore.dll", "nxcooking.dll", "physxdevice.dll"];
/// Files of a prefix's own that record what was put in it (one line each), so a start doesn't ask again.
const DONE: &str = "pogue-runtimes.txt";
/// The .NET runtime's start-up library: a program importing it is a managed one.
const MSCOREE: &str = "mscoree.dll";

/// A game that brings its own .NET (made with Godot or published with it): what runs it is beside the program, or in the data
/// folder Godot makes. It needs Wine's mscoree.dll to be there, and nothing of Wine Mono.
pub fn own_dotnet(exe: &Path) -> bool {
    fn runs(dir: &Path) -> bool {
        std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n == "hostfxr.dll" || n == "coreclr.dll" || n.ends_with(".runtimeconfig.json")
        })
    }
    let Some(dir) = exe.parent() else { return false };
    runs(dir) || std::fs::read_dir(dir).into_iter().flatten().flatten()
        .any(|e| e.file_name().to_string_lossy().to_lowercase().starts_with("data_") && runs(&e.path()))
}

/// A .NET Framework program, which Wine Mono runs.
pub fn wants_mono(exe: &Path) -> bool {
    !own_dotnet(exe) && all_imports(exe).is_some_and(|(names, _)| names.iter().any(|n| n == MSCOREE))
}

/// Wine Mono is in this prefix.
pub fn has_mono(prefix: &Path) -> bool {
    prefix.join("drive_c/windows/mono/mono-2.0").is_dir()
}

fn done(prefix: &Path, key: &str) -> bool {
    std::fs::read_to_string(prefix.join(DONE)).map(|s| s.lines().any(|l| l == key)).unwrap_or(false)
}
fn mark(prefix: &Path, key: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(prefix.join(DONE)) {
        let _ = writeln!(f, "{key}");
    }
}

/// uwptool.py's output (stdout, whatever the result), or None when it couldn't be started.
fn tool(rt: &Runtime, args: &[&std::ffi::OsStr]) -> Option<String> {
    let mut c = rt.python();
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    let out = c.output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

/// The `.reg` files and Windows paths uwptool.py asked the caller to import or register.
fn lines_of<'a>(out: &'a str, word: &'a str) -> impl Iterator<Item = &'a str> {
    out.lines().filter_map(move |l| l.strip_prefix(word)?.strip_prefix('\t'))
}

fn failed(out: &str) -> bool {
    out.lines().any(|l| l.starts_with("FAILED\t"))
}

fn wine_quiet(rt: &Runtime, prefix: &Path, args: &[&str], overrides: Option<&str>) -> bool {
    let mut c = crate::wingames::wine_command(rt, prefix);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(o) = overrides {
        c.env("WINEDLLOVERRIDES", o);
    }
    c.status().map(|s| s.success()).unwrap_or(false)
}

/// Whether `exe`'s bytes name any of `names` (as ASCII or UTF-16, in any case): a program that loads a control by name.
fn names_in(exe: &Path, names: &[&str]) -> Vec<String> {
    let Ok(f) = std::fs::File::open(exe) else { return Vec::new() };
    let mut bytes = Vec::new();
    if f.take(64 << 20).read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    named(&bytes, names)
}

/// Those of the names, lower case and all ending in .ocx, that are in there. One look through the bytes: only what
/// comes before each .ocx is compared.
fn named(bytes: &[u8], names: &[&str]) -> Vec<String> {
    let is = |at: Option<usize>, s: &[u8], step: usize| at.and_then(|a| bytes.get(a..a + s.len() * step))
        .is_some_and(|b| b.chunks(step).zip(s).all(|(b, c)| b[0].eq_ignore_ascii_case(c) && b[1..].iter().all(|z| *z == 0)));
    let mut found = vec![false; names.len()];
    for i in bytes.iter().enumerate().filter(|(_, b)| **b == b'.').map(|(i, _)| i) {
        for step in [1, 2] {
            if is(Some(i), b".ocx", step) {
                for (n, found) in names.iter().zip(&mut found) {
                    let stem = n.trim_end_matches(".ocx").as_bytes();
                    *found |= is(i.checked_sub(stem.len() * step), stem, step);
                }
            }
        }
    }
    names.iter().zip(found).filter(|(_, f)| *f).map(|(n, _)| n.to_string()).collect()
}

/// What a program and the DLLs beside it import (a game's plugins and engine DLLs: `mfc100u.dll` may be asked for by one of
/// them).
fn all_imports(exe: &Path) -> Option<(Vec<String>, bool)> {
    let (mut names, is32) = imports(exe)?;
    for e in std::fs::read_dir(exe.parent()?).into_iter().flatten().flatten().take(400) {
        let p = e.path();
        let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        if p != exe && (ext == "dll" || ext == "exe") {
            names.extend(imports(&p).filter(|(_, bits)| *bits == is32).into_iter().flat_map(|(more, _)| more));
        }
    }
    Some((names, is32))
}

fn wants_physx(dir: &Path, names: &[String]) -> bool {
    let loader = || std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| e.file_name().to_string_lossy().to_lowercase().starts_with("physxloader"));
    !dir.join("physxcore.dll").exists() && (names.iter().any(|n| PHYSX.contains(&n.as_str())) || loader())
}

/// What `install_for` puts in for a game, by the names of wine-pogue's downloads: for a computer that gets the game.
pub fn needed(exe: &Path, directx: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let dir = exe.parent().unwrap_or(Path::new("."));
    if let Some((names, is32)) = all_imports(exe) {
        let has = |n: &str| names.iter().any(|i| i == n) && !dir.join(n).exists();
        for m in MFC.iter().filter(|m| has(m)) {
            let release: String = m.chars().filter(char::is_ascii_digit).collect();
            let year = match release.as_str() { "80" => "2005", "90" => "2008", "100" => "2010", "110" => "2012", "120" => "2013", _ => "2022" };
            out.push(format!("vcredist/{year}/{}", if is32 { "x86" } else { "x64" }));
        }
        let vb: Vec<&str> = VB_RUNTIMES.iter().copied().filter(|m| has(m)).collect();
        out.extend(vb.iter().map(|m| if *m == VB_RUNTIMES[0] { "vb/vbrun60" } else { "vb/msvbvm50" }.to_string()));
        if !vb.is_empty() || names_in(exe, &OCX).iter().any(|o| !dir.join(o).exists()) {
            out.push("vb/controls6".into());
        }
        if wants_physx(dir, &names) {
            out.push("physx/legacy".into());
        }
        if names.iter().any(|n| n == MSCOREE) {
            out.push("mono/x86".into());
        }
    }
    if directx.split([',', ' ', ';']).any(|d| !d.trim().is_empty()) {
        out.push("directx/jun2010".into());
    }
    out.sort();
    out.dedup();
    out
}

/// What a game needs put in its prefix before it starts: the MFC DLLs of every Visual C++ release it imports, the Visual
/// Basic runtime and controls, NVIDIA's PhysX legacy software, Wine Mono for a .NET program, and the DirectX June 2010
/// DLLs its knownapps entry names (`directx`: "d3dx9_43,xactengine3_7"). Each comes from wine-pogue's downloads (Pogue's
/// first setup fetched them); none is put in where the game ships its own copy beside its executable, or has been
/// before. Quietly: a game that then fails to start says so itself. Returns whether Wine Mono is in the prefix (the
/// game is then started with .NET not turned off).
pub fn install_for(rt: &Runtime, exe: &Path, prefix: &Path, directx: &str) -> bool {
    let store = paths::uwp_data().join("frameworks");
    let drive_c = prefix.join("drive_c");
    let dir = exe.parent().unwrap_or(Path::new("."));
    let mut managed = false;
    if let Some((names, is32)) = all_imports(exe) {
        let arch = if is32 { "x86" } else { "x64" };
        let has = |n: &str| names.iter().any(|i| i == n);
        let beside = |n: &str| dir.join(n).exists();
        // Visual C++ MFC
        let wanted: Vec<&str> = MFC.iter().copied().filter(|m| has(m) && !beside(m)).collect();
        let key = format!("vcredist:{arch}:{}", wanted.join(","));
        if !wanted.is_empty() && !done(prefix, &key) {
            let mut args: Vec<&std::ffi::OsStr> = vec!["install-vcredist".as_ref(), drive_c.as_os_str(), store.as_os_str(), arch.as_ref()];
            args.extend(wanted.iter().map(|m| std::ffi::OsStr::new(*m)));
            if tool(rt, &args).is_some_and(|out| !failed(&out)) {
                mark(prefix, &key);
            }
        }
        // Visual Basic
        let vb: Vec<&str> = VB_RUNTIMES.iter().copied().filter(|m| has(m) && !beside(m)).collect();
        let ocx = names_in(exe, &OCX);
        if !vb.is_empty() || !ocx.is_empty() {
            let mut wanted: Vec<String> = vb.iter().map(|s| s.to_string()).collect();
            if !vb.is_empty() {
                wanted.push("controls".into());
            } else {
                wanted.extend(ocx.iter().filter(|o| !beside(o)).cloned());
            }
            let key = format!("vb:{}", wanted.join(","));
            if !wanted.is_empty() && !done(prefix, &key) {
                let (a, b): (&std::ffi::OsStr, &std::ffi::OsStr) = (drive_c.as_os_str(), store.as_os_str());
                let w: Vec<std::ffi::OsString> = wanted.iter().map(Into::into).collect();
                let mut args: Vec<&std::ffi::OsStr> = vec!["install-vb".as_ref(), a, b];
                args.extend(w.iter().map(|s| s.as_os_str()));
                if let Some(out) = tool(rt, &args) {
                    let mut ok = !failed(&out);
                    for path in lines_of(&out, "REGISTER") {
                        ok &= wine_quiet(rt, prefix, &[r"C:\windows\syswow64\regsvr32.exe", "/s", path], None);
                    }
                    if ok {
                        mark(prefix, &key);
                    }
                }
            }
        }
        // PhysX
        if wants_physx(dir, &names) && !done(prefix, "physx") {
            let args: [&std::ffi::OsStr; 3] = ["install-physx".as_ref(), drive_c.as_os_str(), store.as_os_str()];
            if let Some(out) = tool(rt, &args) {
                let mut ok = !failed(&out);
                for reg in lines_of(&out, "REGEDIT") {
                    ok &= wine_quiet(rt, prefix, &["regedit", "/S", reg], None);
                }
                if ok {
                    mark(prefix, "physx");
                }
            }
        }
        managed = has(MSCOREE);
    }
    if managed {
        managed = mono_ready(rt, prefix, &store);
    }
    // DirectX June 2010: only the DLLs named, as native
    let wanted: Vec<&str> = directx.split([',', ' ', ';']).map(str::trim).filter(|d| !d.is_empty()).collect();
    if !wanted.is_empty() {
        let is32 = imports(exe).map(|(_, is32)| is32).unwrap_or(false);
        let arch = if is32 { "x86" } else { "x64" };
        let key = format!("directx:{arch}:{}", wanted.join(","));
        if !done(prefix, &key) {
            let mut args: Vec<&std::ffi::OsStr> = vec!["install-directx".as_ref(), drive_c.as_os_str(), store.as_os_str(), arch.as_ref()];
            args.extend(wanted.iter().map(|d| std::ffi::OsStr::new(*d)));
            if let Some(out) = tool(rt, &args) {
                let mut ok = !failed(&out);
                for reg in lines_of(&out, "REGEDIT") {
                    ok &= wine_quiet(rt, prefix, &["regedit", "/S", reg], None);
                }
                if ok {
                    mark(prefix, &key);
                }
            }
        }
    }
    managed
}

/// Wine Mono in the prefix: installed from the copy Pogue's first setup downloaded (put in Wine's own download cache
/// by uwptool.py, where its add-on installer looks first), so nothing is fetched while a game starts.
fn mono_ready(rt: &Runtime, prefix: &Path, store: &Path) -> bool {
    if has_mono(prefix) {
        return true;
    }
    let args: [&std::ffi::OsStr; 2] = ["install-mono".as_ref(), store.as_os_str()];
    match tool(rt, &args) {
        Some(out) if !failed(&out) => {}
        _ => return false,
    }
    // Wine's add-on installer (appwiz.cpl), with .NET not turned off for it
    wine_quiet(rt, prefix, &["rundll32.exe", "shell32.dll,Control_RunDLL", "appwiz.cpl,,install_mono"], Some("winemenubuilder.exe=d;mshtml=d"))
        && has_mono(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_named_in_a_program() {
        // (each name looked for by itself)
        let slowly = |bytes: &[u8]| -> Vec<String> {
            let b = bytes.to_ascii_lowercase();
            OCX.iter().filter(|n| {
                let wide: Vec<u8> = n.bytes().flat_map(|b| [b, 0]).collect();
                b.windows(n.len()).any(|w| w == n.as_bytes()) || b.windows(wide.len()).any(|w| w == wide)
            }).map(|n| n.to_string()).collect()
        };
        assert!(OCX.iter().all(|n| n.ends_with(".ocx") && !n.trim_end_matches(".ocx").contains('.') && *n == n.to_lowercase()));
        let wide = |s: &str| s.bytes().flat_map(|b| [b, 0]).collect::<Vec<u8>>();
        let (a, b, c) = (OCX[0].to_uppercase(), OCX[OCX.len() - 1], OCX[1]);
        let inputs = [a.as_bytes().to_vec(), wide(&a), wide(b), [b"xx".to_vec(), wide(b), c.as_bytes().to_vec()].concat(), [vec![1], wide(c), vec![b'.', b'o']].concat(),
                      wide(b)[..b.len() * 2 - 1].to_vec(), b.as_bytes()[1..].to_vec(), b".ocx".to_vec(), Vec::new(), [&a.as_bytes()[..3], b"\0", &a.as_bytes()[3..]].concat()];
        for i in &inputs {
            assert_eq!(named(i, &OCX), slowly(i));
        }
        assert_eq!(named(&inputs[1], &OCX), [OCX[0]]);
        for n in OCX {
            assert_eq!(named(n.as_bytes(), &OCX), slowly(n.as_bytes()));
        }
    }

    #[test]
    fn games_with_their_own_dotnet() {
        let dir = std::env::temp_dir().join(format!("pogue-dotnet-{}", std::process::id()));
        let game = |files: &[&str]| {
            let _ = std::fs::remove_dir_all(&dir);
            for f in files.iter().chain(&["Kites.exe"]) {
                std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
                std::fs::write(dir.join(f), "").unwrap();
            }
            own_dotnet(&dir.join("Kites.exe"))
        };
        assert!(game(&["data_Kites_windows_x86_64/hostfxr.dll"]));
        assert!(game(&["data_Kites/Kites.runtimeconfig.json"]));
        assert!(game(&["CoreCLR.dll"]));
        // Unity's data folder, an old .NET program, and another program's folder
        assert!(!game(&["Kites_Data/Managed/mscorlib.dll", "Kites.exe.config", "tools/hostfxr.dll", "data_1/level.pak"]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A minimal PE32 (or PE32+) file importing the named DLLs.
    fn pe_with(names: &[&str], is32: bool) -> Vec<u8> {
        let mut b = vec![0u8; 0x1000];
        b[0x3c] = 0x40;
        b[0x40..0x44].copy_from_slice(b"PE\0\0");
        b[0x40 + 6] = 1;
        let (opt, dir) = if is32 { (0xe0usize, 96usize) } else { (0xf0, 112) };
        b[0x40 + 20] = opt as u8;
        b[0x40 + 24..0x40 + 26].copy_from_slice(&(if is32 { 0x10bu16 } else { 0x20b }).to_le_bytes());
        b[0x40 + 24 + dir + 8..0x40 + 24 + dir + 12].copy_from_slice(&0x1000u32.to_le_bytes());
        let s = 0x40 + 24 + opt;
        b[s + 8..s + 12].copy_from_slice(&0x1000u32.to_le_bytes());
        b[s + 12..s + 16].copy_from_slice(&0x1000u32.to_le_bytes());
        b[s + 16..s + 20].copy_from_slice(&0x1000u32.to_le_bytes());
        b[s + 20..s + 24].copy_from_slice(&0x200u32.to_le_bytes());
        b.resize(0x200 + 0x1000, 0);
        for (i, n) in names.iter().enumerate() {
            let name_at = 0x800 + i * 32;
            b[0x200 + i * 20 + 12..0x200 + i * 20 + 16].copy_from_slice(&((0x1000 + name_at) as u32).to_le_bytes());
            b[0x200 + name_at..0x200 + name_at + n.len()].copy_from_slice(n.as_bytes());
        }
        b
    }

    #[test]
    fn reads_the_imports_of_a_pe_file() {
        let dir = std::env::temp_dir().join("pogue-vcredist-test");
        let _ = std::fs::create_dir_all(&dir);
        let exe = dir.join("t.exe");
        std::fs::write(&exe, pe_with(&["MFC110U.dll", "KERNEL32.dll"], true)).unwrap();
        assert_eq!(imports(&exe), Some((vec!["mfc110u.dll".to_string(), "kernel32.dll".to_string()], true)));
        std::fs::write(&exe, pe_with(&["msvbvm60.dll"], false)).unwrap();
        assert_eq!(imports(&exe), Some((vec!["msvbvm60.dll".to_string()], false)));
        // more sections than the first KiB of the header holds, the one with the imports last
        let mut many = pe_with(&["MFC140.dll"], false);
        let (table, n) = (0x40 + 24 + 0xf0, 30);
        let section = many[table..table + 40].to_vec();
        many[table..table + 40].fill(0);
        // (the headers grow over the file's first bytes, so what was there moves up)
        many.splice(0x200..0x200, vec![0; 0x600]);
        many[table + (n - 1) * 40..table + n * 40].copy_from_slice(&section);
        many[table + (n - 1) * 40 + 20..table + (n - 1) * 40 + 24].copy_from_slice(&0x800u32.to_le_bytes());
        many[0x40 + 6] = n as u8;
        std::fs::write(&exe, &many).unwrap();
        assert_eq!(imports(&exe), Some((vec!["mfc140.dll".to_string()], false)));
        // a control named in the program's bytes, as ASCII or UTF-16
        let mut b = pe_with(&["msvbvm60.dll"], true);
        b.extend_from_slice(b"..MSCOMCTL.OCX..");
        b.extend("r\0i\0c\0h\0t\0x\0\x33\0\x32\0.\0o\0c\0x\0".bytes());
        std::fs::write(&exe, &b).unwrap();
        assert_eq!(names_in(&exe, &OCX), vec!["mscomctl.ocx".to_string(), "richtx32.ocx".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Everything installed into a fresh prefix by programs importing what each runtime is for: with POGUE_TEST_RUNNER (a
    /// wine-pogue runner folder), POGUE_TEST_PREFIX (an existing Wine prefix to put things in) and UWP_DATA_DIR
    /// (whose frameworks folder has the downloads); run with --ignored.
    #[test]
    #[ignore]
    fn installs_into_a_prefix() {
        let rt = Runtime::custom(Path::new(&std::env::var("POGUE_TEST_RUNNER").unwrap()));
        let prefix = std::path::PathBuf::from(std::env::var("POGUE_TEST_PREFIX").unwrap());
        let dir = std::env::temp_dir().join("pogue-vcredist-install");
        let _ = std::fs::create_dir_all(&dir);
        let exe = dir.join("g.exe");
        let c = prefix.join("drive_c");
        // MFC 2008 and 2010, 64-bit
        std::fs::write(&exe, pe_with(&["mfc90u.dll", "mfc100u.dll"], false)).unwrap();
        assert!(!install_for(&rt, &exe, &prefix, ""));
        assert!(c.join("windows/system32/mfc100u.dll").is_file());
        assert!(done(&prefix, "vcredist:x64:mfc90u.dll,mfc100u.dll"));
        assert!(std::fs::read_dir(c.join("windows/winsxs")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains("vc90.mfc")));
        // Visual Basic
        std::fs::write(&exe, pe_with(&["msvbvm60.dll"], true)).unwrap();
        install_for(&rt, &exe, &prefix, "");
        assert!(c.join("windows/syswow64/msvbvm60.dll").is_file());
        assert!(c.join("windows/syswow64/mscomctl.ocx").is_file());
        assert!(done(&prefix, "vb:msvbvm60.dll,controls"));
        // PhysX
        std::fs::write(&exe, pe_with(&["PhysXLoader.dll"], true)).unwrap();
        install_for(&rt, &exe, &prefix, "");
        assert!(done(&prefix, "physx"));
        assert!(c.join("Program Files (x86)/NVIDIA Corporation/PhysX/Engine/v2.7.2/PhysXCore.dll").is_file());
        // a DLL beside the program that imports MFC 2013 (not the program itself)
        let game = dir.join("game");
        let _ = std::fs::create_dir_all(&game);
        std::fs::write(game.join("g.exe"), pe_with(&["kernel32.dll"], false)).unwrap();
        std::fs::write(game.join("plugin.dll"), pe_with(&["mfc120u.dll"], false)).unwrap();
        install_for(&rt, &game.join("g.exe"), &prefix, "");
        assert!(c.join("windows/system32/mfc120u.dll").is_file());
        // .NET: Wine Mono, and DirectX DLLs
        std::fs::write(&exe, pe_with(&["mscoree.dll"], false)).unwrap();
        assert!(install_for(&rt, &exe, &prefix, "d3dx9_43, xactengine3_7"));
        assert!(c.join("windows/mono/mono-2.0").is_dir());
        assert!(c.join("windows/system32/d3dx9_43.dll").is_file());
        assert!(done(&prefix, "directx:x64:d3dx9_43,xactengine3_7"));
    }
}
