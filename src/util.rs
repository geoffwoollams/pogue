//! Small helpers shared by the modules.
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The local time of day, as hours and minutes.
pub fn time_of_day(at: u64) -> String {
    let t = at as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{}:{:02}", tm.tm_hour, tm.tm_min)
}

/// Whether this process runs: one that has ended and that nobody has waited for yet doesn't.
pub fn is_alive(pid: i32) -> bool {
    let ended = || std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()
        .and_then(|s| Some(s.rsplit_once(')')?.1.trim_start().starts_with(['Z', 'X']))).unwrap_or(false);
    pid > 0 && unsafe { libc::kill(pid, 0) } == 0 && !ended()
}

pub fn human_size(bytes: u64) -> String {
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1000.0 && i < 4 {
        v /= 1000.0;
        i += 1;
    }
    let n = if v < 10.0 { format!("{v:.1}") } else { format!("{v:.0}") };
    match i {
        0 => t!("{n} B", n = bytes),
        1 => t!("{n} KB", n),
        2 => t!("{n} MB", n),
        3 => t!("{n} GB", n),
        _ => t!("{n} TB", n),
    }
}

pub fn human_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    if h > 0 {
        t!("{h} h {m} min", h, m)
    } else if m > 0 {
        t!("{m} min", m)
    } else if secs > 0 {
        t!("under a minute").into()
    } else {
        t!("never played").into()
    }
}

/// "Today", "Yesterday", "3 days ago", or a date.
pub fn human_when(unix: u64) -> String {
    let now = now();
    if unix == 0 || unix > now + 60 {
        return t!("never").into();
    }
    let days = (now - unix) / 86400;
    match days {
        0 => t!("today").into(),
        1 => t!("yesterday").into(),
        2..=30 => tn!(days, "{n} day ago", "{n} days ago"),
        _ => {
            // a date without a time-zone library: civil-from-days (Howard Hinnant's algorithm), in UTC
            let z = (unix / 86400) as i64 + 719468;
            let era = z.div_euclid(146097);
            let doe = z - era * 146097;
            let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = if mp < 10 { mp + 3 } else { mp - 9 };
            let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
            format!("{y}-{m:02}-{d:02}")
        }
    }
}

/// Quote a string for a desktop entry's Exec key (and for a shell: the rules are compatible for what we write).
pub fn desktop_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// Quote a value for a bash `export` line.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// A folder name made from a title: "Halo Wars 2" -> "halo-wars-2", as Lutris names its game folders.
pub fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "game".into() } else { out }
}

/// Is a command on PATH?
pub fn have(cmd: &str) -> bool {
    which(cmd).is_some()
}

pub fn which(cmd: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(cmd)).find(|p| is_executable(p))
}

pub fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata().map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

/// Give a child process the Wayland session the library window gave up for XWayland (see main).
pub fn restore_env(cmd: &mut std::process::Command) -> &mut std::process::Command {
    if let Some(w) = std::env::var_os("UWP_GUI_SAVED_WAYLAND_DISPLAY") {
        cmd.env("WAYLAND_DISPLAY", w).env_remove("UWP_GUI_SAVED_WAYLAND_DISPLAY");
    }
    cmd
}

/// A program started and left to run: waited for on a thread of its own, so it doesn't stay behind as a zombie in a
/// long-running Pogue.
pub fn reap(child: std::io::Result<std::process::Child>) -> std::io::Result<()> {
    let mut child = child?;
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}

/// Open a file or folder with the desktop's default application.
pub fn open_path(p: &Path) {
    let _ = reap(restore_env(&mut std::process::Command::new("xdg-open"))
        .arg(p)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn());
}

/// Write a file through a temporary file and a rename, so a reader never sees half of it.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

/// Like `write_atomic`, but leaves the file alone when it already holds `data`. Returns whether it was written.
pub fn write_if_changed(path: &Path, data: &[u8]) -> std::io::Result<bool> {
    if std::fs::read(path).map(|old| old == data).unwrap_or(false) {
        return Ok(false);
    }
    write_atomic(path, data)?;
    Ok(true)
}

/// The value of an XML attribute in the first element named `tag` (with or without a namespace prefix).
/// Package manifests are simple enough that this beats pulling in an XML parser.
pub fn xml_attr(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let mut rest = xml;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let end = rest.find('>')?;
        let element = &rest[..end];
        let name = element.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        let local = name.rsplit(':').next().unwrap_or(name);
        if local == tag {
            let needle = format!("{attr}=\"");
            let mut search = element;
            while let Some(j) = search.find(&needle) {
                let before = search[..j].chars().last();
                let value = &search[j + needle.len()..];
                if before.map(|c| c.is_whitespace()).unwrap_or(false) {
                    let v = &value[..value.find('"')?];
                    return Some(xml_unescape(v));
                }
                search = value;
            }
            return None;
        }
    }
    None
}

/// The text of the first element named `tag`.
pub fn xml_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let i = xml.find(&open)? + open.len();
    let j = xml[i..].find('<')? + i;
    Some(xml_unescape(xml[i..j].trim()))
}

pub fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_paths_ignore_case() {
        let d = std::env::temp_dir().join(format!("pogue-ci-{}", std::process::id()));
        std::fs::create_dir_all(d.join("real/bin")).unwrap();
        std::fs::write(d.join("real/bin/forzamotorsport7.exe"), b"MZ").unwrap();
        std::fs::write(d.join("real/Game.exe"), b"MZ").unwrap();
        // a package linked into the prefix file by file, as wine-pogue sets one up from its folder
        std::fs::create_dir_all(d.join("pkg")).unwrap();
        std::os::unix::fs::symlink(d.join("real/bin"), d.join("pkg/bin")).unwrap();
        std::os::unix::fs::symlink(d.join("real/Game.exe"), d.join("pkg/Game.exe")).unwrap();
        let pkg = d.join("pkg");
        assert_eq!(find_case_insensitive(&pkg, "Bin\\ForzaMotorsport7.exe"), Some(pkg.join("bin/forzamotorsport7.exe")));
        assert_eq!(find_case_insensitive(&pkg, "Game.exe"), Some(pkg.join("Game.exe")));
        assert_eq!(find_case_insensitive(&pkg, "Other.exe"), None);
        assert_eq!(find_exes(&pkg, 2), vec!["bin\\forzamotorsport7.exe".to_string(), "Game.exe".to_string()]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1_500_000), "1.5 MB");
        assert_eq!(human_size(38_000_000_000), "38 GB");
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Halo Wars 2"), "halo-wars-2");
        assert_eq!(slug("Crackdown 3: Campaign"), "crackdown-3-campaign");
        assert_eq!(slug("!!!"), "game");
    }

    #[test]
    fn xml() {
        let m = r##"<Package><Identity Name="Microsoft.HoganThreshold" Publisher="CN=Microsoft" Version="1.11.2931.2" ProcessorArchitecture="x64" />
            <Properties><DisplayName>Halo Wars 2</DisplayName></Properties>
            <uap:VisualElements DisplayName="Halo &amp; Wars" BackgroundColor="#000000"/></Package>"##;
        assert_eq!(xml_attr(m, "Identity", "Name").as_deref(), Some("Microsoft.HoganThreshold"));
        assert_eq!(xml_attr(m, "Identity", "Version").as_deref(), Some("1.11.2931.2"));
        assert_eq!(xml_attr(m, "VisualElements", "DisplayName").as_deref(), Some("Halo & Wars"));
        assert_eq!(xml_text(m, "DisplayName").as_deref(), Some("Halo Wars 2"));
        // "Name" must not match inside "DisplayName"
        let m2 = r#"<Identity DisplayName="x" Name="y"/>"#;
        assert_eq!(xml_attr(m2, "Identity", "Name").as_deref(), Some("y"));
    }

    #[test]
    fn gamertags() {
        for (typed, got) in [("  Kiri  Te 9 ", "Kiri Te 9"), ("99 Luft:ballons!", "Luftballons"), ("Tāne Māhuta", "Tāne Māhuta"),
                             ("abcdefghijklmnopq", "abcdefghijklmno"), ("Даниил Ким", "Даниил К"), ("123", ""), ("x'\"$y", "xy")] {
            assert_eq!(clean_gamertag(typed), got.trim_end(), "{typed}");
        }
    }

    #[test]
    fn quoting() {
        assert_eq!(desktop_quote("/a b/$x"), "\"/a b/\\$x\"");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }
}

/// This account's name and full name.
fn account() -> (String, String) {
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() {
            return (std::env::var("USER").unwrap_or_default(), String::new());
        }
        let s = |p: *const libc::c_char| if p.is_null() { String::new() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() };
        (s((*pw).pw_name), s((*pw).pw_gecos))
    }
}

pub fn account_name() -> Option<String> {
    Some(account().0).filter(|n| !n.is_empty())
}

/// The player name wine-pogue gives games when none is set (WINE_UWP_GAMERTAG): the first name of the account's full
/// name, else the user name with a capital first letter.
pub fn default_gamertag() -> String {
    let (user, full) = account();
    if let Some(first) = full.split(',').next().and_then(|n| n.split_whitespace().next()).filter(|f| !f.is_empty()) {
        return first.to_string();
    }
    let mut c = user.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_else(|| "Player".into())
}

/// The longest gamertag in bytes: Xbox's classic gamertag holds 15 characters, and GDK games read it into a buffer of
/// 16 bytes, so a longer one (in UTF-8) makes their XUserGetGamertag fail.
pub const GAMERTAG_MAX: usize = 15;

/// What games get for a gamertag typed: letters, digits and single spaces, no leading digit, at most GAMERTAG_MAX
/// bytes, as Xbox and Minecraft take them. Empty when nothing of it is left.
pub fn clean_gamertag(typed: &str) -> String {
    gamertag_of(typed, |out, c| out.len() + c.len_utf8() <= GAMERTAG_MAX)
}

/// The same for people to read: as many characters, however long these are.
pub fn clean_gamertag_shown(typed: &str) -> String {
    gamertag_of(typed, |out, _| out.chars().count() < GAMERTAG_MAX)
}

fn gamertag_of(typed: &str, room: impl Fn(&str, char) -> bool) -> String {
    let mut out = String::new();
    for c in typed.chars() {
        let c = if c.is_whitespace() { ' ' } else { c };
        let ok = if c == ' ' { !out.is_empty() && !out.ends_with(' ') } else if c.is_numeric() { !out.is_empty() } else { c.is_alphabetic() };
        if ok {
            if !room(&out, c) {
                break;
            }
            out.push(c);
        }
    }
    out.trim_end().to_string()
}

/// The Windows programs in a folder and its subfolders (to `depth`), as paths inside it the way Windows writes them
/// (`Bin\Game.exe`), sorted.
/// `root` joined with a path from a manifest (`\\` or `/` between its parts), each part matched regardless of case as
/// Windows and Wine do: a manifest's ForzaMotorsport7.exe is the package's forzamotorsport7.exe. None if a part isn't
/// there in any case.
pub fn find_case_insensitive(root: &std::path::Path, relative: &str) -> Option<std::path::PathBuf> {
    let mut path = root.to_path_buf();
    for part in relative.split(['\\', '/']).filter(|p| !p.is_empty() && *p != ".") {
        let exact = path.join(part);
        if exact.exists() {
            path = exact;
            continue;
        }
        let found = std::fs::read_dir(&path).ok()?.flatten()
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))?;
        path = found.path();
    }
    Some(path)
}

pub fn find_exes(dir: &std::path::Path, depth: usize) -> Vec<String> {
    fn walk(base: &std::path::Path, dir: &std::path::Path, depth: usize, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            // followed through symlinks: a package set up from its folder is linked into the prefix file by file
            if p.is_dir() && depth > 0 {
                walk(base, &p, depth - 1, out);
            } else if p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")) {
                if let Ok(rel) = p.strip_prefix(base) {
                    out.push(rel.to_string_lossy().replace('/', "\\"));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, depth, &mut out);
    out.sort_by_key(|s| s.to_lowercase());
    out
}

/// On a Steam Deck, or in a gamescope session (Steam's Gaming Mode): played with a controller, on a TV or handheld.
pub fn couch() -> bool {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    env("SteamDeck") == "1"
        || ["Jupiter", "Galileo"].contains(&std::fs::read_to_string("/sys/class/dmi/id/product_name").unwrap_or_default().trim())
        || game_mode()
}

/// In a gamescope session, which has no desktop around the games.
pub fn game_mode() -> bool {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    !env("GAMESCOPE_WAYLAND_DISPLAY").is_empty() || env("XDG_CURRENT_DESKTOP").eq_ignore_ascii_case("gamescope")
}

/// "A", "A and B", "A, B and C".
pub fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
