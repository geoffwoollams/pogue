//! A Windows game's files as they go to other computers of the same owner (arcade mode's stations): all that its installer
//! put anywhere, and nothing of the person whose Pogue it comes from. What belongs to a user is taken by a list of what goes
//! along, not of what stays. Wine's own files stay too: the Wine over there puts its own in.
use super::{Entry, Plan};
use std::path::{Path, PathBuf};

/// The Windows user in such a copy, and that one's home folder.
pub const USER: &str = "player";
pub const HOME: &str = "/home/player";

/// Whose names are taken out.
pub struct Who {
    user: String,
    home: String,
    computer: String,
}

impl Who {
    /// `user`: the Windows user of the game's prefix.
    pub fn of(user: &str) -> Who {
        let mut name = [0u8; 256];
        unsafe { libc::gethostname(name.as_mut_ptr().cast(), 255) };
        let computer = String::from_utf8_lossy(&name[..name.iter().position(|b| *b == 0).unwrap_or(0)]).to_string();
        Who { user: user.into(), home: crate::paths::home().to_string_lossy().trim_end_matches('/').into(), computer }
    }

    /// Paths of theirs in a text, whatever they are written with.
    fn paths(&self) -> Vec<(String, String)> {
        let mut all = Vec::new();
        for slash in ["\\\\", "\\", "/"] {
            if self.home.len() > 1 {
                all.push((self.home.replace('/', slash), HOME.replace('/', slash)));
            }
            if !self.user.is_empty() {
                all.push((format!("{slash}users{slash}{}", self.user), format!("{slash}users{slash}{USER}")));
            }
        }
        all
    }

    /// The text in `bytes` without their folders' names; None when there were none.
    fn cleaned(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut out = std::borrow::Cow::Borrowed(bytes);
        for (from, to) in self.paths() {
            let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
            for (from, to, unit) in [(from.clone().into_bytes(), to.clone().into_bytes(), 1), (wide(&from), wide(&to), 2)] {
                if let Some(new) = replaced(&out, &from, &to, unit) {
                    out = new.into();
                }
            }
        }
        matches!(out, std::borrow::Cow::Owned(_)).then(|| out.into_owned())
    }
}

/// `from` replaced wherever it is a whole name: no letter or digit after it. Upper and lower case are the same.
fn replaced(text: &[u8], from: &[u8], to: &[u8], unit: usize) -> Option<Vec<u8>> {
    if from.is_empty() || text.len() < from.len() {
        return None;
    }
    let mut out = Vec::new();
    let (mut i, mut last) = (0, 0);
    while i + from.len() <= text.len() {
        let end = i + from.len();
        if text[i].eq_ignore_ascii_case(&from[0]) && text[i..end].eq_ignore_ascii_case(from) {
            let next = text.get(end).copied().unwrap_or(0);
            let high = if unit == 2 { text.get(end + 1).copied().unwrap_or(0) } else { 0 };
            if high == 0 && !(next.is_ascii_alphanumeric() || matches!(next, b'-' | b'_') || unit == 1 && next >= 0x80) {
                out.extend_from_slice(&text[last..i]);
                out.extend_from_slice(to);
                (i, last) = (end, end);
                continue;
            }
        }
        i += 1;
    }
    if last == 0 {
        return None;
    }
    out.extend_from_slice(&text[last..]);
    Some(out)
}

// ------------------------------------------------------------------------------------------------------------ registry

/// Keys that hold what somebody did, who they are, or what their computer has. With all that is below them.
const KEYS: &[&str] = &[
    // (of the user)
    r"Volatile Environment", r"Printers", r"Network", r"Software\Wine\Credential Manager", r"Software\Wine\Fonts\External Fonts", r"Software\Wine\WineDbg",
    r"Software\Microsoft\Protected Storage System Provider", r"Software\Microsoft\IdentityCRL", r"Software\Microsoft\IdentityStore",
    r"Software\Microsoft\AuthCookies", r"Software\Microsoft\XboxLive", r"Software\Microsoft\SystemCertificates\My",
    r"Software\Microsoft\Internet Explorer\TypedURLs", r"Software\Microsoft\Internet Explorer\IntelliForms", r"Software\Microsoft\Internet Explorer\LowRegistry",
    r"Software\Microsoft\Windows\CurrentVersion\Applets", r"Software\Microsoft\Windows\CurrentVersion\Explorer\RecentDocs",
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\RunMRU", r"Software\Microsoft\Windows\CurrentVersion\Explorer\TypedPaths",
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist", r"Software\Microsoft\Windows\CurrentVersion\Explorer\ComDlg32",
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StreamMRU", r"Software\Microsoft\Windows\CurrentVersion\Explorer\MountPoints2",
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\WordWheelQuery", r"Software\Microsoft\Windows\CurrentVersion\Explorer\Map Network Drive MRU",
    r"Software\Microsoft\Windows NT\CurrentVersion\Devices", r"Software\Microsoft\Windows NT\CurrentVersion\PrinterPorts",
    r"Software\Valve\Steam\Users", r"Software\Valve\Steam\ActiveProcess", r"Software\Epic Games\Unreal Engine\Identifiers",
    r"Software\Blizzard Entertainment\Battle.net\Identity", r"Software\Blizzard Entertainment\Battle.net\UnifiedAuth",
    r"Software\Blizzard Entertainment\Battle.net\EncryptionKey",
    // (of the computer)
    r"System\CurrentControlSet\Control\Print\Printers", r"System\ControlSet001\Control\Print\Printers",
    r"Software\Microsoft\Windows NT\CurrentVersion\Print\Printers", r"Software\Microsoft\Windows NT\CurrentVersion\NetworkList",
];
/// Values that do, wherever they are.
const VALUES: &[&str] = &["AutoLoginUser", "RememberPassword", "LastGameNameUsed", "PseudoUUID", "MachineGuid", "ComputerName", "Hostname", "NV Hostname",
                          "RegisteredOwner", "RegisteredOrganization", "DefaultUserName", "DefaultPassword", "Logon User Name", "Domain", "DhcpDomain"];

/// One of Wine's registry files without them.
fn registry(text: &str, who: &Who) -> String {
    let below = |key: &str| KEYS.iter().any(|k| key.get(..k.len()).is_some_and(|s| s.eq_ignore_ascii_case(k)) && matches!(key.as_bytes().get(k.len()), None | Some(b'\\')));
    let paths = who.paths();
    let mut out = String::with_capacity(text.len());
    let (mut keep, mut value, mut fonts) = (true, true, false);
    let mut more = false;
    for line in text.split_inclusive('\n') {
        let l = line.trim_end();
        if !more && l.starts_with('[') {
            let key = l[1..].rsplit_once(']').map_or("", |k| k.0).replace("\\\\", "\\");
            keep = !below(&key);
            fonts = key.to_ascii_lowercase().ends_with("\\fonts");
        } else if !more && l.starts_with(['"', '@']) {
            let (name, data) = l.strip_prefix('"').and_then(|l| l.split_once("\"=")).unwrap_or(("", l));
            let is = |v: &str| data.len() > 2 && data.trim_matches('"').eq_ignore_ascii_case(v);
            // (a game made with Unity keeps its saves and settings here, each name with a number of its own; fonts of the
            // system Wine finds again)
            let unity = name.rsplit_once("_h").is_some_and(|(n, h)| !n.is_empty() && h.len() >= 5 && h.bytes().all(|b| b.is_ascii_digit()));
            value = !VALUES.iter().any(|v| v.eq_ignore_ascii_case(name)) && !unity && !(fonts && data.starts_with("\"Z:")) && !is(&who.user) && !is(&who.computer);
        } else if !more {
            value = true;
        }
        // (a long value goes on in the next line)
        more = l.ends_with('\\') && (more || l.starts_with(['"', '@']));
        if keep && value {
            let lower = line.to_ascii_lowercase();
            if paths.iter().any(|(from, _)| lower.contains(&from.to_ascii_lowercase())) {
                out.push_str(&who.cleaned(line.as_bytes()).and_then(|b| String::from_utf8(b).ok()).unwrap_or_else(|| line.into()));
            } else {
                out.push_str(line);
            }
        }
    }
    out
}

// --------------------------------------------------------------------------------------------------------------- files

/// Files whose text a program reads, and which may name a folder.
const TEXTS: &[&str] = &["ini", "cfg", "conf", "config", "xml", "json", "txt", "reg", "inf", "properties", "yaml", "yml", "toml", "log", "bat", "cmd", "url", "vdf", "acf"];
const LARGEST_TEXT: u64 = 1 << 20;

fn is_text(p: &Path) -> bool {
    p.extension().is_some_and(|e| TEXTS.iter().any(|t| e.eq_ignore_ascii_case(t))) && p.metadata().is_ok_and(|m| m.len() <= LARGEST_TEXT)
}

/// What an installer writes for removing the game again: the name of who installed it, and where.
fn is_uninstaller(name: &str) -> bool {
    name.strip_prefix("unins").and_then(|n| n.split_once('.')).is_some_and(|(n, e)| n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit()) && matches!(e, "dat" | "msg" | "exe"))
}

/// Take the names out of the files that were added from number `from` on, and leave out what an installer keeps for itself.
pub fn files(plan: &mut Plan, from: usize, who: &Who) {
    let added = plan.entries.split_off(from);
    for (e, name) in added {
        let file = name.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
        if is_uninstaller(&file) {
            continue;
        }
        let e = match e {
            Entry::File(p) if is_text(&p) => match std::fs::read(&p).ok().and_then(|b| who.cleaned(&b)) {
                Some(b) => Entry::Bytes(b),
                None => Entry::File(p),
            },
            e => e,
        };
        plan.entries.push((e, name));
    }
}

/// Whether something in the prefix goes along; `own`: the game's folders, which do in any case. `rel`: in small letters.
fn goes(rel: &str, path: &Path, own: &[PathBuf]) -> bool {
    let within = |d: &str| rel == d || rel.starts_with(d) && rel.as_bytes().get(d.len()) == Some(&b'/');
    if own.iter().any(|o| path.starts_with(o) || o.starts_with(path)) {
        return true;
    }
    let name = rel.rsplit('/').next().unwrap_or_default();
    // (Wine makes these again, or they are what a program left lying)
    if ["dosdevices", "drive_c/windows/temp", "drive_c/windows/logs", "drive_c/windows/prefetch",
        // (their printers)
        "drive_c/windows/system32/spool", "drive_c/windows/syswow64/spool", "drive_c/windows/sysarm32/spool",
        "drive_c/crash.txt", "drive_c/uwp-launcher-d3d.reg", ".update-timestamp",
        // the installers of runtimes, which are put in already
        "drive_c/programdata/package cache", "drive_c/programdata/microsoft/windows/start menu", "drive_c/programdata/microsoft/crypto",
        "drive_c/programdata/microsoft/vault", "drive_c/programdata/microsoft/windows/wer", "drive_c/programdata/epic", "drive_c/programdata/battle.net",
        "drive_c/programdata/steam", "drive_c/programdata/gog.com"].iter().any(|d| within(d)) {
        return false;
    }
    if name.ends_with(".dmp") || rel.starts_with("drive_c/windows/") && (name.ends_with(".tmp") || name.ends_with(".log")) {
        return false;
    }
    // the users: only programs that were installed for one of them
    match rel.strip_prefix("drive_c/users/") {
        Some(r) => {
            let mut parts = r.splitn(2, '/');
            let (user, rest) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
            let programs = "appdata/local/programs";
            user != "public" && user != "default" && (rest.is_empty() || programs.starts_with(rest) && matches!(programs.as_bytes().get(rest.len()), Some(b'/') | None)
                || rest.starts_with("appdata/local/programs/"))
        }
        None => true,
    }
}

/// A game's whole prefix. `own`: its program's and its starting folder; `saves`: folders that stay empty.
pub fn add_prefix(plan: &mut Plan, prefix: &Path, into: &str, own: &[PathBuf], saves: &[PathBuf], who: &Who) -> u64 {
    fn walk(plan: &mut Plan, dir: &Path, rel: &str, into: &str, own: &[PathBuf], saves: &[PathBuf], who: &Who, depth: usize) {
        let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let (p, name) = (e.path(), e.file_name().to_string_lossy().to_string());
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let lower = r.to_lowercase();
            let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
            // (a link leads out of the prefix: to the home folder, or to somebody's other disk. A game's file may be there)
            if meta.file_type().is_symlink() && !(p.is_file() && own.iter().any(|o| p.starts_with(o))) || !goes(&lower, &p, own) || saves.contains(&p) {
                continue;
            }
            // the user's folder under the copy's name
            let to = match r.split('/').collect::<Vec<_>>().as_slice() {
                ["drive_c", users, user, rest @ ..] if users.eq_ignore_ascii_case("users") && user.eq_ignore_ascii_case(&who.user) => [&["drive_c", users, USER], rest].concat().join("/"),
                _ => r.clone(),
            };
            if meta.is_dir() {
                plan.entries.push((Entry::Dir, format!("{into}{to}")));
                if depth < 64 {
                    walk(plan, &p, &r, into, own, saves, who, depth + 1);
                }
            } else if p.is_file() {
                if matches!(lower.as_str(), "system.reg" | "user.reg" | "userdef.reg") {
                    let text = std::fs::read(&p).unwrap_or_default();
                    plan.entries.push((Entry::Bytes(registry(&String::from_utf8_lossy(&text), who).into_bytes()), format!("{into}{to}")));
                } else if !(lower.starts_with("drive_c/") && crate::wingames::is_wine_builtin(&p)) {
                    plan.entries.push((Entry::File(p), format!("{into}{to}")));
                }
            }
        }
    }
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let own: Vec<PathBuf> = own.iter().map(|p| real(p)).collect();
    let saves: Vec<PathBuf> = saves.iter().map(|p| real(p)).collect();
    let from = plan.entries.len();
    walk(plan, &real(prefix), "", into, &own, &saves, who, 0);
    files(plan, from, who);
    plan.entries[from..].iter().map(|(e, _)| e.size()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kiri() -> Who {
        Who { user: "kiri".into(), home: "/home/kiri".into(), computer: "attic".into() }
    }

    #[test]
    fn nobody_is_named() {
        let w = kiri();
        let c = |s: &str| w.cleaned(s.as_bytes()).map(|b| String::from_utf8(b).unwrap());
        assert_eq!(c(r"dir=C:\Users\Kiri\AppData").as_deref(), Some(r"dir=C:\users\player\AppData"));
        assert_eq!(c("a /home/kiri/Games\nb C:/users/kiri").as_deref(), Some("a /home/player/Games\nb C:/users/player"));
        assert_eq!(c(r"C:\users\kirikiri\x, /home/kiri2 and kiri"), None);
        let wide: Vec<u8> = r"C:\users\kiri\x".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let out: Vec<u16> = w.cleaned(&wide).unwrap().chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        assert_eq!(String::from_utf16(&out).unwrap(), r"C:\users\player\x");
        assert!(is_uninstaller("unins000.dat") && !is_uninstaller("uninstall.exe") && !is_uninstaller("unins.dat"));
    }

    #[test]
    fn a_registry_without_its_user() {
        let text = concat!("WINE REGISTRY Version 2\n;; All keys relative to \\\\User\\\\S-1-5-21-0-0-0-1000\n\n#arch=win64\n\n",
            "[Software\\\\Studio\\\\Kites] 1700000000\n#time=1\n\"Folder\"=\"C:\\\\Kites\"\n\"Docs\"=\"C:\\\\users\\\\kiri\\\\Documents\"\n\"Player\"=\"Kiri\"\n\"Best_h3421987\"=dword:00000007\n",
            "\"Blob\"=hex:00,01,\\\n  02,03\n\"MachineGuid\"=hex:09,\\\n  08\n\"Last\"=dword:00000001\n\n",
            "[Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Explorer\\\\RecentDocs\\\\.txt] 1\n\"0\"=\"letter\"\n\n",
            "[Software\\\\Microsoft\\\\Windows NT\\\\CurrentVersion\\\\Fonts] 1\n\"Hers\"=\"Z:\\\\home\\\\kiri\\\\hers.ttf\"\n\"Arial\"=\"arial.ttf\"\n\n",
            "[Volatile Environment] 1\n\"USERNAME\"=\"kiri\"\n\n[Volatile Environment Two] 1\n\"A\"=\"b\"\n");
        let out = registry(text, &kiri());
        assert_eq!(out, concat!("WINE REGISTRY Version 2\n;; All keys relative to \\\\User\\\\S-1-5-21-0-0-0-1000\n\n#arch=win64\n\n",
            "[Software\\\\Studio\\\\Kites] 1700000000\n#time=1\n\"Folder\"=\"C:\\\\Kites\"\n\"Docs\"=\"C:\\\\users\\\\player\\\\Documents\"\n",
            "\"Blob\"=hex:00,01,\\\n  02,03\n\"Last\"=dword:00000001\n\n",
            "[Software\\\\Microsoft\\\\Windows NT\\\\CurrentVersion\\\\Fonts] 1\n\"Arial\"=\"arial.ttf\"\n\n",
            "[Volatile Environment Two] 1\n\"A\"=\"b\"\n"));
    }

    #[test]
    fn of_the_users_only_programs() {
        let own = [PathBuf::from("/p/drive_c/users/kiri/Kites")];
        let g = |r: &str| goes(&r.to_lowercase(), &Path::new("/p").join(r), &own);
        for r in ["drive_c", "drive_c/users", "drive_c/users/kiri", "drive_c/users/kiri/Kites", "drive_c/users/kiri/Kites/a.log", "drive_c/users/kiri/AppData", "drive_c/users/kiri/AppData/Local",
                  "drive_c/users/kiri/AppData/Local/Programs/Boats/b.exe", "drive_c/ProgramData/Studio/x.dat", "drive_c/windows/system32/studio.dll", "system.reg", "drive_c/users.txt"] {
            assert!(g(r), "{r}");
        }
        for r in ["drive_c/users/kiri/Documents", "drive_c/users/kiri/AppData/Roaming", "drive_c/users/kiri/AppData/Local/Studio", "drive_c/users/Public", "drive_c/windows/temp/x",
                  "dosdevices", ".update-timestamp", "drive_c/windows/system32/dll15B8.tmp", "drive_c/ProgramData/Package Cache/x"] {
            assert!(!g(r), "{r}");
        }
    }
}
