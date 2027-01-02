//! A Windows installer is asked to put its game into the folder of games, where its kind takes the folder to install into on
//! its command line (Inno Setup and NSIS do, and the player can still change it there). An MSI package takes no such thing
//! that all of them know, and other installers none.
use crate::{gamesdir, settings::Settings, transfer};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Maker {
    Inno,
    Nsis,
}

/// Their own marks are in the first part of the program.
const LOOKED: u64 = 4 << 20;

pub fn maker(installer: &Path) -> Option<Maker> {
    let mut head = Vec::new();
    std::fs::File::open(installer).ok()?.take(LOOKED).read_to_end(&mut head).ok()?;
    if !head.starts_with(b"MZ") {
        return None;
    }
    let has = |mark: &[u8]| head.windows(mark.len()).any(|w| w == mark);
    if has(b"Nullsoft.NSIS.exehead") || has(b"NullsoftInst") {
        Some(Maker::Nsis)
    } else if has(b"JR.Inno.Setup") || has(b"Inno Setup Setup Data") {
        Some(Maker::Inno)
    } else {
        None
    }
}

/// A path as Windows programs in a prefix name it, by its drive Z:. None: Windows can't have such a name.
fn windows_path(p: &Path) -> Option<String> {
    let s = p.to_str()?;
    let bad = |c: char| c.is_control() || "\\:*?\"<>|".contains(c);
    if !p.is_absolute() || s.split('/').any(|part| part.chars().any(bad) || part.ends_with('.') || part.ends_with(' ')) {
        return None;
    }
    Some(format!("Z:{}", s.replace('/', "\\")))
}

/// What to give the installer so that it installs there. NSIS reads the rest of its command line, which must not be in quotes:
/// so the words of the folder's name go one by one (Wine puts them together again).
pub fn arguments(maker: Maker, folder: &Path) -> Option<Vec<String>> {
    let path = windows_path(folder)?;
    match maker {
        Maker::Inno => Some(vec![format!("/DIR={path}")]),
        Maker::Nsis => {
            if path.split(' ').any(|w| w.is_empty() || w.contains('\t')) {
                return None;
            }
            let mut words = path.split(' ');
            let first = format!("/D={}", words.next()?);
            Some(std::iter::once(first).chain(words.map(String::from)).collect())
        }
    }
}

/// A name's words, for comparing loosely.
fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// Whether two titles may be one game's: all the words of one are in the other (a patch's has more of them).
fn alike(a: &str, b: &str) -> bool {
    let (a, b) = (words(a), words(b));
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    !short.is_empty() && short.iter().all(|w| long.contains(w))
}

/// The names of what the prefix's programs can uninstall.
fn uninstallable(prefix: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for reg in ["system.reg", "user.reg"] {
        let Ok(text) = std::fs::read(prefix.join(reg)) else { continue };
        let mut inside = false;
        for line in String::from_utf8_lossy(&text).lines() {
            if line.starts_with('[') {
                inside = line.contains("\\\\Uninstall\\\\");
            } else if let Some(value) = line.strip_prefix("\"DisplayName\"=\"").filter(|_| inside) {
                // (other letters than ASCII's are written as \x and their number)
                let mut parts = value.trim_end_matches('"').split("\\x");
                let mut name = parts.next().unwrap_or_default().to_string();
                for p in parts {
                    let n = p.chars().take(4).take_while(char::is_ascii_hexdigit).count();
                    name.extend(u32::from_str_radix(&p[..n], 16).ok().and_then(char::from_u32));
                    name.push_str(&p[n..]);
                }
                names.push(name);
            }
        }
    }
    names
}

/// Whether an installer adds to a game that is there (a patch, an expansion, a newer version): it is to go where that one is,
/// which it remembers by itself, so no folder is asked of it. `known`: the titles of the games in the library.
pub fn adds_to_one(installer: &Path, title: &str, prefix: &Path, known: &[String]) -> bool {
    let file = installer.file_stem().unwrap_or_default().to_string_lossy();
    let says = |name: &str| {
        let w = words(name);
        w.iter().any(|w| ["patch", "update", "hotfix", "dlc", "expansion", "addon"].iter().any(|m| w.contains(m))) || w.windows(2).any(|p| p == ["add", "on"])
    };
    says(&file) || says(title) || uninstallable(prefix).iter().chain(known).any(|o| alike(o, title))
}

/// The folder an installer is to be given for a game of this title, and what says so. None: it installs where it chooses.
pub fn target(installer: &Path, title: &str) -> Option<(PathBuf, Vec<String>)> {
    let maker = maker(installer)?;
    let games = Settings::load().games_dir();
    gamesdir::ready(&games).ok()?;
    let into = gamesdir::place(&games, Some(gamesdir::WINDOWS));
    let name = transfer::name_for(title).split_whitespace().collect::<Vec<_>>().join(" ");
    let folder = transfer::free_name(&into, &name);
    let args = arguments(maker, &folder)?;
    std::fs::create_dir_all(&into).ok()?;
    Some((folder, args))
}

/// Whether there is nothing in a folder but empty folders.
fn is_bare(d: &Path) -> bool {
    std::fs::read_dir(d).is_ok_and(|all| all.into_iter().all(|e| e.is_ok_and(|e| e.file_type().is_ok_and(|t| t.is_dir()) && is_bare(&e.path()))))
}

/// A folder an installer or an uninstaller left with nothing in it goes.
pub fn drop_if_bare(d: &Path) {
    if !d.is_symlink() && is_bare(d) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            drop_if_bare(&e.path());
        }
        let _ = std::fs::remove_dir(d);
    }
}

/// The game's own folder among those for Windows games, that a program was in.
pub fn games_folder_of(program: &Path) -> Option<PathBuf> {
    let into = gamesdir::place(&Settings::load().games_dir(), Some(gamesdir::WINDOWS));
    let first = program.strip_prefix(&into).ok()?.components().next()?;
    Some(into.join(first)).filter(|d| d != program)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exe(dir: &Path, name: &str, mark: &[u8]) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, [b"MZ\0\0".as_slice(), &[0; 100], mark, &[0; 10]].concat()).unwrap();
        p
    }

    #[test]
    fn the_folder_to_install_into() {
        let d = std::env::temp_dir().join(format!("pogue-installdir-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(maker(&exe(&d, "a.exe", b"<assemblyIdentity name=\"JR.Inno.Setup\"/>")), Some(Maker::Inno));
        assert_eq!(maker(&exe(&d, "b.exe", b"NullsoftInst")), Some(Maker::Nsis));
        assert_eq!(maker(&exe(&d, "c.exe", b"some other")), None);
        assert_eq!(arguments(Maker::Inno, Path::new("/g/Windows/Kite Club")).unwrap(), ["/DIR=Z:\\g\\Windows\\Kite Club"]);
        assert_eq!(arguments(Maker::Nsis, Path::new("/g/Windows/Kite Club")).unwrap(), ["/D=Z:\\g\\Windows\\Kite", "Club"]);
        assert_eq!(arguments(Maker::Nsis, Path::new("/g/Windows/Kite  Club")), None);
        assert_eq!(arguments(Maker::Inno, Path::new("/g/What?/Kites")), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn no_folder_for_what_adds_to_a_game() {
        let d = std::env::temp_dir().join(format!("pogue-adds-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("system.reg"), "[Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Uninstall\\\\K_is1] 1\n\"DisplayName\"=\"Kite Club\"\n").unwrap();
        let adds = |file: &str, title: &str| adds_to_one(Path::new(file), title, &d, &["Paper Boats".into()]);
        assert!(adds("setup.exe", "Kite Club") && adds("setup.exe", "Kite Club 1.2") && adds("setup.exe", "Paper Boats Gold"));
        assert!(adds("meadow_patch_2.exe", "Meadow") && adds("setup.exe", "Meadow Add-On") && adds("MeadowUpdate.exe", "Meadow"));
        assert!(!adds("setup.exe", "Meadow") && !adds("setup_meadow.exe", "Meadow"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_a_bare_folder_goes() {
        let d = std::env::temp_dir().join(format!("pogue-bare-{}", std::process::id()));
        std::fs::create_dir_all(d.join("bare/a/b")).unwrap();
        std::fs::create_dir_all(d.join("kept/a")).unwrap();
        std::fs::write(d.join("kept/a/save"), "x").unwrap();
        drop_if_bare(&d.join("bare"));
        drop_if_bare(&d.join("kept"));
        assert!(!d.join("bare").exists() && d.join("kept/a/save").is_file());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
