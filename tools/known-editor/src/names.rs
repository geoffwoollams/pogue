//! Names a program suggests for its game: a Windows 3.x program's own (as Pogue reads it), a Windows program's version
//! resource (ProductName, FileDescription), and its folder's and file's names.
use crate::peicon::{self, ExeKind};
use std::path::Path;

pub fn suggestions(exe: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: Option<String>| {
        if let Some(s) = s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(&s)) {
                out.push(s);
            }
        }
    };
    match peicon::kind(exe) {
        ExeKind::Win16 => add(peicon::win16_title(exe)),
        ExeKind::Dos => {}
        _ => {
            for key in ["ProductName", "FileDescription"] {
                add(version_string(exe, key).and_then(|s| peicon::name_from(&s)));
            }
        }
    }
    let folder = exe.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string());
    add(folder.map(|f| tidy(&f)));
    add(exe.file_stem().map(|n| tidy(&n.to_string_lossy())));
    out
}

/// "commander_keen" -> "Commander Keen", "KEEN1" -> "Keen1".
fn tidy(s: &str) -> String {
    s.split(['_', '-', ' ', '.']).filter(|w| !w.is_empty()).map(|w| {
        let w = if w.chars().all(|c| !c.is_lowercase()) { w.to_lowercase() } else { w.to_string() };
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    }).collect::<Vec<_>>().join(" ")
}

/// A string of a Windows program's version resource: found as its UTF-16 key, then its value (padded to 4 bytes).
fn version_string(exe: &Path, key: &str) -> Option<String> {
    use std::io::Read;
    let mut data = Vec::new();
    std::fs::File::open(exe).ok()?.take(64 << 20).read_to_end(&mut data).ok()?;
    let needle: Vec<u8> = key.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect();
    let at = data.windows(needle.len()).rposition(|w| w == needle.as_slice())?;
    let mut i = at + needle.len();
    while i % 4 != 0 {
        i += 1;
    }
    let mut units = Vec::new();
    while let Some(b) = data.get(i..i + 2) {
        let u = u16::from_le_bytes([b[0], b[1]]);
        if u == 0 || units.len() > 200 {
            break;
        }
        units.push(u);
        i += 2;
    }
    String::from_utf16(&units).ok().filter(|s| !s.trim().is_empty())
}

#[cfg(test)]
mod tests {
    #[test]
    fn tidying() {
        assert_eq!(super::tidy("commander_keen"), "Commander Keen");
        assert_eq!(super::tidy("KEEN1"), "Keen1");
    }
}
