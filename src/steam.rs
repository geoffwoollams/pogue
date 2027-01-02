//! "Add to Steam": a non-Steam game shortcut in Steam's shortcuts.vdf (binary VDF) for each Steam user on this PC,
//! starting `pogue --run <package>`, with the app's artwork. Steam rewrites the file when it exits, so changes
//! are only made while Steam is closed.
use crate::apps::App;
use crate::{paths, util};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Map(Vec<(String, Value)>),
    Str(String),
    Int(u32),
    U64(u64),
}

fn cstr(d: &[u8], pos: &mut usize) -> Result<String, String> {
    let rest = d.get(*pos..).ok_or("truncated")?;
    let end = rest.iter().position(|&b| b == 0).ok_or("unterminated string")?;
    let s = String::from_utf8_lossy(&rest[..end]).to_string();
    *pos += end + 1;
    Ok(s)
}

fn parse_map(d: &[u8], pos: &mut usize) -> Result<Vec<(String, Value)>, String> {
    let mut out = Vec::new();
    loop {
        let t = *d.get(*pos).ok_or("truncated")?;
        *pos += 1;
        if t == 0x08 {
            return Ok(out);
        }
        let key = cstr(d, pos)?;
        let v = match t {
            0x00 => Value::Map(parse_map(d, pos)?),
            0x01 => Value::Str(cstr(d, pos)?),
            0x02 => {
                let b = d.get(*pos..*pos + 4).ok_or("truncated")?;
                *pos += 4;
                Value::Int(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            }
            0x07 => {
                let b = d.get(*pos..*pos + 8).ok_or("truncated")?;
                *pos += 8;
                Value::U64(u64::from_le_bytes(b.try_into().unwrap()))
            }
            t => return Err(format!("unknown VDF type {t:#x}")), // not translated: about the file's bytes
        };
        out.push((key, v));
    }
}

pub fn parse(d: &[u8]) -> Result<Vec<(String, Value)>, String> {
    let mut pos = 0;
    parse_map(d, &mut pos)
}

fn write_map(out: &mut Vec<u8>, m: &[(String, Value)]) {
    for (k, v) in m {
        let t = match v {
            Value::Map(_) => 0x00,
            Value::Str(_) => 0x01,
            Value::Int(_) => 0x02,
            Value::U64(_) => 0x07,
        };
        out.push(t);
        out.extend_from_slice(k.as_bytes());
        out.push(0);
        match v {
            Value::Map(inner) => write_map(out, inner),
            Value::Str(s) => {
                out.extend_from_slice(s.as_bytes());
                out.push(0);
            }
            Value::Int(i) => out.extend_from_slice(&i.to_le_bytes()),
            Value::U64(i) => out.extend_from_slice(&i.to_le_bytes()),
        }
    }
    out.push(0x08);
}

pub fn serialize(m: &[(String, Value)]) -> Vec<u8> {
    let mut out = Vec::new();
    write_map(&mut out, m);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// The id Steam gives a non-Steam shortcut, also the name of its artwork files.
pub fn shortcut_id(exe: &str, name: &str) -> u32 {
    crc32(format!("{exe}{name}").as_bytes()) | 0x8000_0000
}

/// Steam's user config folders (userdata/<id>/config) on this PC, native installs only: the Flatpak Steam can't run
/// programs from the host.
pub fn user_configs() -> Vec<PathBuf> {
    if paths::DEV {
        return Vec::new();
    }
    let home = paths::home();
    let mut roots: Vec<PathBuf> = Vec::new();
    for r in [home.join(".steam/steam"), home.join(".local/share/Steam"), home.join(".steam/root")] {
        if let Ok(c) = std::fs::canonicalize(&r) {
            if !roots.contains(&c) {
                roots.push(c);
            }
        }
    }
    let mut out = Vec::new();
    for r in roots {
        if let Ok(rd) = std::fs::read_dir(r.join("userdata")) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n != "0" && n.chars().all(|c| c.is_ascii_digit()) {
                    out.push(e.path().join("config"));
                }
            }
        }
    }
    out
}

pub fn available() -> bool {
    !user_configs().is_empty()
}

pub fn steam_running() -> bool {
    std::fs::read_dir("/proc").map(|rd| rd.flatten().any(|e| {
        std::fs::read_to_string(e.path().join("comm")).map(|c| c.trim() == "steam").unwrap_or(false)
    })).unwrap_or(false)
}

fn launch_options(app: &App) -> String {
    format!("--run {}", app.id())
}

/// The shortcuts there are. An error: there may be some that can't be read, so the file has to stay as it is.
fn entries(file: &Path) -> Result<Vec<(String, Value)>, String> {
    let fail = |e: String| format!("{}: {e}", file.display());
    let data = match std::fs::read(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        r => r.map_err(|e| fail(e.to_string()))?,
    };
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let top = parse(&data).map_err(fail)?;
    Ok(top.into_iter().find(|(k, _)| k.eq_ignore_ascii_case("shortcuts")).and_then(|(_, v)| match v { Value::Map(m) => Some(m), _ => None }).unwrap_or_default())
}

fn get<'a>(m: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    m.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)
}

fn is_ours(entry: &Value, app: &App) -> bool {
    let Value::Map(m) = entry else { return false };
    let exe = match get(m, "Exe") { Some(Value::Str(s)) => s.clone(), _ => return false };
    let opts = match get(m, "LaunchOptions") { Some(Value::Str(s)) => s.clone(), _ => String::new() };
    is_pogue_exe(&exe) && opts.trim() == launch_options(app)
}

/// Is a shortcut's Exe (quoted) Pogue: pogue, pogue-x86_64, pogue-aarch64, or its name before 0.5, wine-uwp-gui[-x86_64]?
pub(crate) fn is_pogue_exe(exe: &str) -> bool {
    let name = Path::new(exe.trim().trim_matches('"')).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    name.starts_with("pogue") || name.starts_with("wine-uwp-gui")
}

/// Pogue's shortcuts from before 0.5 start wine-uwp-gui: point them at Pogue now, keeping their appid (Steam names
/// the artwork and keeps the play time by it). false while Steam is running (it rewrites the file when it exits).
pub fn migrate_shortcuts() -> bool {
    if steam_running() {
        return false;
    }
    let exe = util::desktop_quote(&paths::launcher_exe().to_string_lossy());
    let (old_data, new_data) = (format!("{}/", paths::data_home().join("wine-uwp-gui").display()), format!("{}/", paths::gui_data().display()));
    for c in user_configs() {
        let file = c.join("shortcuts.vdf");
        let mut list = entries(&file).unwrap_or_default();
        if migrate_entries(&mut list, &exe, &old_data, &new_data) {
            let _ = std::fs::copy(&file, file.with_extension("vdf.pogue.bak"));
            if util::write_atomic(&file, &serialize(&[("shortcuts".into(), Value::Map(list))])).is_err() {
                return false;
            }
        }
    }
    true
}

/// Pogue's shortcuts that start another copy of it (a download, a build, wine-uwp-gui before 0.5) start `exe`, the
/// installed one, now, keeping their appid (Steam names the artwork and keeps the play time by it). false while Steam
/// is running (it rewrites the file when it exits): the next start tries again.
pub fn repoint_shortcuts(exe: &Path) -> bool {
    if steam_running() {
        return false;
    }
    let exe = util::desktop_quote(&exe.to_string_lossy());
    let data = format!("{}/", paths::gui_data().display());
    for c in user_configs() {
        let file = c.join("shortcuts.vdf");
        let mut list = entries(&file).unwrap_or_default();
        if migrate_entries(&mut list, &exe, &data, &data) {
            let _ = std::fs::copy(&file, file.with_extension("vdf.pogue.bak"));
            if util::write_atomic(&file, &serialize(&[("shortcuts".into(), Value::Map(list))])).is_err() {
                return false;
            }
        }
    }
    true
}

/// Point the shortcuts that start a copy of Pogue other than `exe` at `exe`, and their icons from `old_data` to
/// `new_data`; everything else (appid, name, launch options, artwork) stays. Whether any changed.
fn migrate_entries(list: &mut [(String, Value)], exe: &str, old_data: &str, new_data: &str) -> bool {
    let mut changed = false;
    for (_, e) in list.iter_mut() {
        let Value::Map(m) = e else { continue };
        let old = matches!(m.iter().find(|(k, _)| k.eq_ignore_ascii_case("Exe")), Some((_, Value::Str(s))) if is_pogue_exe(s) && s.trim().trim_matches('"') != exe.trim_matches('"'));
        if !old {
            continue;
        }
        for (k, v) in m.iter_mut() {
            if let Value::Str(s) = v {
                if k.eq_ignore_ascii_case("Exe") {
                    *s = exe.to_string();
                } else if k.eq_ignore_ascii_case("icon") {
                    *s = s.replace(old_data, new_data);
                }
            }
        }
        changed = true;
    }
    changed
}

/// Is the app in Steam (for any user)?
pub fn has_shortcut(app: &App) -> bool {
    user_configs().iter().any(|c| entries(&c.join("shortcuts.vdf")).unwrap_or_default().iter().any(|(_, e)| is_ours(e, app)))
}

/// Add (or update) the app's shortcut for every Steam user. Steam must be closed.
pub fn add(app: &App) -> Result<usize, String> {
    if steam_running() {
        return Err(t!("Steam is running: close it first (it rewrites its shortcuts when it exits)").into());
    }
    let configs = user_configs();
    if configs.is_empty() {
        return Err(t!("no Steam user found (only the native Steam is supported, not the Flatpak)").into());
    }
    let exe = util::desktop_quote(&paths::launcher_exe().to_string_lossy());
    let name = app.title().to_string();
    let id = shortcut_id(&exe, &name);
    // the icon is copied, so switching versions (whose files differ) doesn't break it
    let cover = || crate::covericon::file(app.title(), crate::covericon::Logo::of(app));
    let icon = app.icon.clone().or_else(cover).and_then(|i| {
        let dest = paths::gui_data().join("icons").join(format!("{}.png", app.id()));
        std::fs::create_dir_all(dest.parent()?).ok()?;
        std::fs::copy(&i, &dest).ok()?;
        Some(dest)
    });
    let entry = Value::Map(vec![
        ("appid".into(), Value::Int(id)),
        ("AppName".into(), Value::Str(name.clone())),
        ("Exe".into(), Value::Str(exe.clone())),
        ("StartDir".into(), Value::Str(util::desktop_quote(&paths::home().to_string_lossy()))),
        ("icon".into(), Value::Str(icon.map(|p| p.to_string_lossy().to_string()).unwrap_or_default())),
        ("ShortcutPath".into(), Value::Str(String::new())),
        ("LaunchOptions".into(), Value::Str(launch_options(app))),
        ("IsHidden".into(), Value::Int(0)),
        ("AllowDesktopConfig".into(), Value::Int(1)),
        ("AllowOverlay".into(), Value::Int(1)),
        ("OpenVR".into(), Value::Int(0)),
        ("Devkit".into(), Value::Int(0)),
        ("DevkitGameID".into(), Value::Str(String::new())),
        ("DevkitOverrideAppID".into(), Value::Int(0)),
        ("LastPlayTime".into(), Value::Int(0)),
        ("FlatpakAppID".into(), Value::Str(String::new())),
        ("tags".into(), Value::Map(vec![("0".into(), Value::Str("UWP".into()))])),
    ]);
    let (mut n, mut failed) = (0, None);
    for c in &configs {
        let file = c.join("shortcuts.vdf");
        let mut list = match entries(&file) {
            Ok(list) => list,
            // (the other users of Steam here still get it)
            Err(e) => {
                failed = Some(e);
                continue;
            }
        };
        list.retain(|(_, e)| !is_ours(e, app));
        list.push((String::new(), entry.clone()));
        for (i, (k, _)) in list.iter_mut().enumerate() {
            *k = i.to_string();
        }
        if file.exists() {
            let _ = std::fs::copy(&file, file.with_extension("vdf.pogue.bak"));
        }
        util::write_atomic(&file, &serialize(&[("shortcuts".into(), Value::Map(list))])).map_err(|e| format!("{}: {e}", file.display()))?;
        // artwork: the wide tile as the header and hero, the square tile as the logo, a cover (2:3) as the library's
        let grid = c.join("grid");
        let _ = std::fs::create_dir_all(&grid);
        let art = [(app.wide_image.as_ref(), format!("{id}")), (app.wide_image.as_ref(), format!("{id}_hero")),
                   (app.square_image.as_ref().or(app.icon.as_ref()), format!("{id}_logo")), (app.cover.as_ref().or(app.square_image.as_ref()), format!("{id}p"))];
        for (src, stem) in art {
            if let Some(src) = src {
                let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "png".into());
                let _ = std::fs::copy(src, grid.join(format!("{stem}.{ext}")));
            }
        }
        n += 1;
    }
    failed.map_or(Ok(n), Err)
}

pub fn remove(app: &App) -> Result<(), String> {
    if steam_running() {
        return Err(t!("Steam is running: close it first").into());
    }
    for c in user_configs() {
        let file = c.join("shortcuts.vdf");
        let mut list = entries(&file).unwrap_or_default();
        let before = list.len();
        list.retain(|(_, e)| !is_ours(e, app));
        if list.len() == before {
            continue;
        }
        for (i, (k, _)) in list.iter_mut().enumerate() {
            *k = i.to_string();
        }
        util::write_atomic(&file, &serialize(&[("shortcuts".into(), Value::Map(list))])).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_cant_be_read_is_not_an_empty_one() {
        let f = std::env::temp_dir().join(format!("pogue-vdf-{}", std::process::id()));
        assert_eq!(entries(&f).map(|l| l.len()), Ok(0));
        std::fs::write(&f, b"").unwrap();
        assert_eq!(entries(&f).map(|l| l.len()), Ok(0));
        let one = serialize(&[("shortcuts".into(), Value::Map(vec![("0".into(), Value::Map(vec![("AppName".into(), Value::Str("x".into()))]))]))]);
        std::fs::write(&f, &one).unwrap();
        assert_eq!(entries(&f).map(|l| l.len()), Ok(1));
        std::fs::write(&f, &one[..one.len() - 4]).unwrap();
        assert!(entries(&f).is_err());
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn migrated_shortcuts() {
        let entry = |exe: &str| Value::Map(vec![("appid".into(), Value::Int(0x8123_4567)), ("AppName".into(), Value::Str("Halo Wars 2".into())),
            ("Exe".into(), Value::Str(exe.into())), ("icon".into(), Value::Str("/h/.local/share/wine-uwp-gui/icons/x.png".into())),
            ("LaunchOptions".into(), Value::Str("--run X".into()))]);
        let mut list = vec![("0".into(), entry("\"/h/.local/share/wine-uwp-gui/bin/wine-uwp-gui\"")), ("1".into(), entry("\"/usr/bin/other\""))];
        assert!(migrate_entries(&mut list, "\"/h/.local/share/pogue/bin/pogue\"", "/h/.local/share/wine-uwp-gui/", "/h/.local/share/pogue/"));
        let Value::Map(m) = &list[0].1 else { panic!() };
        assert_eq!(get(m, "Exe"), Some(&Value::Str("\"/h/.local/share/pogue/bin/pogue\"".into())));
        assert_eq!(get(m, "icon"), Some(&Value::Str("/h/.local/share/pogue/icons/x.png".into())));
        assert_eq!(get(m, "appid"), Some(&Value::Int(0x8123_4567)));
        assert_eq!(get(m, "LaunchOptions"), Some(&Value::Str("--run X".into())));
        let Value::Map(o) = &list[1].1 else { panic!() };
        assert_eq!(get(o, "Exe"), Some(&Value::Str("\"/usr/bin/other\"".into())));
        assert!(!migrate_entries(&mut list, "\"/h/.local/share/pogue/bin/pogue\"", "a", "b"));
        // a download or a build of Pogue started the shortcut: the installed copy does now
        let mut list = vec![("0".into(), entry("\"/h/Downloads/pogue-x86_64\""))];
        assert!(migrate_entries(&mut list, "\"/h/.local/share/pogue/bin/pogue\"", "/x/", "/x/"));
    }

    #[test]
    fn round_trip() {
        let top = vec![("shortcuts".to_string(), Value::Map(vec![("0".into(), Value::Map(vec![
            ("appid".into(), Value::Int(0x8123_4567)),
            ("AppName".into(), Value::Str("Halo Wars 2".into())),
            ("tags".into(), Value::Map(vec![("0".into(), Value::Str("UWP".into()))])),
        ]))]))];
        let bytes = serialize(&top);
        assert_eq!(bytes[0], 0x00);
        assert_eq!(&bytes[bytes.len() - 2..], &[0x08, 0x08]);
        assert_eq!(parse(&bytes).unwrap(), top);
    }

    #[test]
    fn ids() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert!(shortcut_id("\"/x\"", "y") & 0x8000_0000 != 0);
    }
}
