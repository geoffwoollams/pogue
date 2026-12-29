//! Small helpers shared by the modules.
use std::collections::BTreeMap;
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

/// The day and the time here, with the year first.
pub fn date_and_time(at: u64) -> String {
    let t = at as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{}-{:02}-{:02} {}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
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

/// The same for one of the desktop's own programs, or another launcher: it has the player's folders, whatever this Pogue has.
pub fn desktop_env(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(feature = "dev")]
    crate::dev::desktop_env(cmd);
    restore_env(cmd)
}

/// A path as /proc/self/mountinfo has it.
#[cfg(feature = "dev")]
pub fn unescaped(p: &str) -> String {
    p.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\")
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
    let _ = reap(desktop_env(&mut std::process::Command::new("xdg-open"))
        .arg(p)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn());
}

/// Delete a file, a link itself, or a folder with all that is in it.
pub fn delete(p: &Path) -> Result<(), String> {
    let r = match p.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        _ => std::fs::remove_file(p),
    };
    r.map_err(|e| t!("couldn't delete {folder}: {e}", folder = p.display(), e))
}

/// Held while something here is changed that another copy of Pogue may be changing too: its window, a game's start, or one that
/// the owner's desk has started. It ends with the process, however that does.
pub struct Alone(#[allow(dead_code)] std::fs::File);

/// Waits for its turn with `what`. None: `stop` said so first.
pub fn alone_unless(what: &str, stop: &dyn Fn() -> bool) -> Result<Option<Alone>, String> {
    use std::os::fd::AsRawFd;
    let at = crate::paths::gui_data().join("locks").join(what);
    let bad = |e: std::io::Error| format!("{}: {e}", at.display());
    std::fs::create_dir_all(at.parent().unwrap_or(Path::new("/"))).map_err(bad)?;
    let f = std::fs::File::options().create(true).truncate(false).write(true).open(&at).map_err(bad)?;
    while unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = std::io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EWOULDBLOCK | libc::EINTR)) {
            return Err(bad(e));
        }
        if stop() {
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(Some(Alone(f)))
}

/// The same, however long it takes. (Where no lock can be had, on some network folders, it goes on without.)
pub fn alone(what: &str) -> Option<Alone> {
    alone_unless(what, &|| false).unwrap_or_else(|e| {
        eprintln!("pogue: {e}");
        None
    })
}

/// A place as the player is shown it: the home folder is ~.
pub fn short(p: &Path) -> String {
    match p.strip_prefix(crate::paths::home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// Write a file through a temporary file and a rename, so a reader never sees half of it.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    replace(path, data, false)
}

/// The same for what must not be lost when the power goes: the file is on the disk before it takes the old one's place.
pub fn write_safely(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    replace(path, data, true)?;
    // (some file systems have no way to do this for a folder: the file is there all the same)
    let _ = path.parent().and_then(|d| std::fs::File::open(d).ok()).map(|d| d.sync_all());
    Ok(())
}

fn replace(path: &Path, data: &[u8], sync: bool) -> std::io::Result<()> {
    use std::io::Write;
    // (a name of its own for each write: threads write at once, and files that differ only in their ending)
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp{}-{n}", std::process::id()));
    let done = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(data)?;
        if sync { f.sync_all() } else { Ok(()) }
    }).and_then(|_| std::fs::rename(&tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// A file that doesn't read as what it should be, out of the way of the one written next: it may still be put right by hand.
pub fn set_aside(path: &Path) -> std::io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    std::fs::rename(path, path.with_file_name(format!("{name}.damaged-{}", now())))
}

/// A JSON file that is about to be changed and written again. None yet is an empty one; one that is damaged is set aside
/// first; one that can't be read now is an error, so that nothing is written over it.
pub fn json_to_change<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(fail(e)),
        Ok(d) => match serde_json::from_slice(&d) {
            Ok(t) => Ok(t),
            Err(_) => set_aside(path).map(|_| T::default()).map_err(fail),
        },
    }
}

/// Settings: what can be read of them. In a damaged file, or one of a newer Pogue with a choice unknown here, every field
/// that can be read by itself is kept, and the file as it was is kept beside it.
pub fn json_settings<T: serde::de::DeserializeOwned + Default>(path: &Path, data: &[u8]) -> T {
    if let Ok(t) = serde_json::from_slice(data) {
        return t;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let _ = write_if_changed(&path.with_file_name(format!("{name}.damaged")), data);
    let Ok(serde_json::Value::Object(all)) = serde_json::from_slice(data) else { return T::default() };
    let good = all.into_iter().filter(|(k, v)| serde_json::from_value::<T>(serde_json::json!({ k.as_str(): v })).is_ok()).collect();
    serde_json::from_value(serde_json::Value::Object(good)).unwrap_or_default()
}

/// What a file has for each of its games, by id: none without the file, and an error where it can't be read.
fn entries(file: &Path) -> Result<BTreeMap<String, serde_json::Value>, String> {
    match std::fs::read(file) {
        Ok(d) => serde_json::from_slice(&d).map_err(|_| unreadable_options(file)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(_) => Err(unreadable_options(file)),
    }
}

/// The options of each game in this file, but for those that can't be read (`check_options`).
pub fn read_options<T: serde::de::DeserializeOwned>(file: &Path) -> BTreeMap<String, T> {
    entries(file).unwrap_or_default().into_iter().filter_map(|(id, v)| Some((id, serde_json::from_value(v).ok()?))).collect()
}

/// Whether this game's options in the file can be read: a game isn't started with others than those chosen for it, which may
/// have kept it from the network.
pub fn check_options<T: serde::de::DeserializeOwned>(file: &Path, id: &str) -> Result<(), String> {
    match entries(file)?.remove(id) {
        Some(v) if serde_json::from_value::<T>(v.clone()).is_err() => Err(unreadable_options(file)),
        _ => Ok(()),
    }
}

/// Writes them, without losing those that can't be read.
pub fn write_options<T: serde::Serialize + serde::de::DeserializeOwned>(file: &Path, all: &BTreeMap<String, T>) -> Result<(), String> {
    let mut there = entries(file)?;
    there.retain(|id, v| !all.contains_key(id) && serde_json::from_value::<T>(v.clone()).is_err());
    for (id, o) in all {
        there.insert(id.clone(), serde_json::to_value(o).map_err(|e| e.to_string())?);
    }
    crate::consoles::write_json(file, &there)
}

pub fn unreadable_options(file: &Path) -> String {
    t!("Pogue can't read this game's options, so it doesn't know what the game may reach on the network. The file is damaged: {file}. Repair it, or delete it to start with new options.", file = short(file))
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
    fn damaged_files_are_kept() {
        use std::collections::BTreeMap;
        let d = std::env::temp_dir().join(format!("pogue-damaged-{}", std::process::id()));
        let f = d.join("x.json");
        type All = BTreeMap<String, u32>;
        assert_eq!(json_to_change::<All>(&f), Ok(All::new()));
        write_safely(&f, br#"{"a": 1}"#).unwrap();
        assert_eq!(json_to_change::<All>(&f).unwrap()["a"], 1);
        write_atomic(&f, br#"{"a": 1"#).unwrap();
        assert_eq!(json_to_change::<All>(&f), Ok(All::new()));
        let names = || std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect::<Vec<_>>();
        assert!(names().len() == 1 && names()[0].starts_with("x.json.damaged-"), "{:?}", names());
        // one that can't be read isn't taken for none, and what can't be written leaves nothing behind
        std::fs::create_dir(&f).unwrap();
        assert!(json_to_change::<All>(&f).is_err());
        assert!(write_atomic(&f, b"x").is_err());
        assert_eq!(names().len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn settings_that_can_be_read_are_kept() {
        let d = std::env::temp_dir().join(format!("pogue-settings-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("settings.json");
        let read = |s: &str| json_settings::<crate::settings::Settings>(&f, s.as_bytes());
        assert_eq!(read(r#"{"gamertag": "Ana", "unknown": 1}"#).gamertag, "Ana");
        assert!(!d.join("settings.json.damaged").exists());
        let bad = r#"{"gamertag": "Ana", "sort": "SomethingNewer", "sidebar_hidden": true}"#;
        let s = read(bad);
        assert!(s.gamertag == "Ana" && s.sidebar_hidden);
        assert_eq!(std::fs::read_to_string(d.join("settings.json.damaged")).unwrap(), bad);
        assert_eq!(read("{\"gamertag\": \"A").gamertag, "");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn options_that_cant_be_read_are_kept() {
        let d = std::env::temp_dir().join(format!("pogue-options-{}", std::process::id()));
        let f = d.join("options.json");
        assert!(check_options::<u8>(&f, "a").is_ok() && read_options::<u8>(&f).is_empty());
        write_options(&f, &BTreeMap::from([("a".to_string(), 1u8)])).unwrap();
        std::fs::write(&f, r#"{"a":1,"b":"one","c":3}"#).unwrap();
        assert!(check_options::<u8>(&f, "a").is_ok() && check_options::<u8>(&f, "b").is_err() && check_options::<u8>(&f, "d").is_ok());
        let mut all = read_options::<u8>(&f);
        assert_eq!(all, BTreeMap::from([("a".to_string(), 1), ("c".to_string(), 3)]));
        all.remove("c");
        write_options(&f, &all).unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&std::fs::read(&f).unwrap()).unwrap(), serde_json::json!({ "a": 1, "b": "one" }));
        std::fs::write(&f, r#"{"a":1"#).unwrap();
        assert!(check_options::<u8>(&f, "d").is_err() && write_options(&f, &all).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), r#"{"a":1"#);
        let _ = std::fs::remove_dir_all(&d);
    }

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
        // names keep the marks they are spelt with, and are never cut between a letter and its marks
        for name in ["हिन्दी", "प्रिया शर्मा", "น้ำผึ้ง", "ปิ่น", "مُحَمَّد", "Nguye\u{302}\u{303}n", "ひかり", "민준"] {
            assert_eq!(clean_gamertag_shown(name), name);
            let games = clean_gamertag(name);
            assert!(games.len() <= GAMERTAG_MAX && !games.is_empty() && name.starts_with(&games), "{name}: {games}");
            let whole = unicode_segmentation::UnicodeSegmentation::grapheme_indices(name, true).any(|(at, _)| at == games.len()) || games == name;
            assert!(whole, "{name}: cut inside a letter: {games}");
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
    gamertag_of(typed, |out, g| out.len() + g.len() <= GAMERTAG_MAX)
}

/// The same for people to read: as many characters, however long these are.
pub fn clean_gamertag_shown(typed: &str) -> String {
    gamertag_of(typed, |out, g| out.chars().count() + g.chars().count() <= GAMERTAG_MAX)
}

fn gamertag_of(typed: &str, room: impl Fn(&str, &str) -> bool) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let mut out = String::new();
    // a letter with its marks at a time (Hindi's and Thai's vowels and tones, accents typed apart): they are part of
    // how a name is spelt, and one without the other would be another letter
    for g in typed.graphemes(true) {
        let first = g.chars().next().unwrap_or(' ');
        let g = if first.is_whitespace() { " " } else { g };
        let ok = if g == " " {
            !out.is_empty() && !out.ends_with(' ')
        } else if first.is_numeric() {
            !out.is_empty()
        } else {
            first.is_alphabetic()
        };
        if ok && !g.contains(char::is_control) {
            if !room(&out, g) {
                break;
            }
            out.push_str(g);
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
