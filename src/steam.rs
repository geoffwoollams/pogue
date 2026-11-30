//! "Add to Steam": a non-Steam game shortcut in Steam's shortcuts.vdf (binary VDF) for each Steam user on this PC,
//! starting `wine-uwp-gui --run <package>`, with the app's artwork. Steam rewrites the file when it exits, so changes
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
            t => return Err(format!("unknown VDF type {t:#x}")),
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

fn entries(file: &Path) -> Vec<(String, Value)> {
    std::fs::read(file).ok().and_then(|d| parse(&d).ok()).and_then(|top| {
        top.into_iter().find(|(k, _)| k.eq_ignore_ascii_case("shortcuts")).and_then(|(_, v)| match v { Value::Map(m) => Some(m), _ => None })
    }).unwrap_or_default()
}

fn get<'a>(m: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    m.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)
}

fn is_ours(entry: &Value, app: &App) -> bool {
    let Value::Map(m) = entry else { return false };
    let exe = match get(m, "Exe") { Some(Value::Str(s)) => s.clone(), _ => return false };
    let opts = match get(m, "LaunchOptions") { Some(Value::Str(s)) => s.clone(), _ => String::new() };
    exe.contains("wine-uwp-gui") && opts.trim() == launch_options(app)
}

/// Is the app in Steam (for any user)?
pub fn has_shortcut(app: &App) -> bool {
    user_configs().iter().any(|c| entries(&c.join("shortcuts.vdf")).iter().any(|(_, e)| is_ours(e, app)))
}

/// Add (or update) the app's shortcut for every Steam user. Steam must be closed.
pub fn add(app: &App) -> Result<usize, String> {
    if steam_running() {
        return Err("Steam is running: close it first (it rewrites its shortcuts when it exits)".into());
    }
    let configs = user_configs();
    if configs.is_empty() {
        return Err("no Steam user found (only the native Steam is supported, not the Flatpak)".into());
    }
    let exe = util::desktop_quote(&paths::launcher_exe().to_string_lossy());
    let name = app.title().to_string();
    let id = shortcut_id(&exe, &name);
    // the icon is copied, so switching versions (whose files differ) doesn't break it
    let icon = app.icon.as_ref().and_then(|i| {
        let dest = paths::gui_data().join("icons").join(format!("{}.png", app.id()));
        std::fs::create_dir_all(dest.parent()?).ok()?;
        std::fs::copy(i, &dest).ok()?;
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
    let mut n = 0;
    for c in &configs {
        let file = c.join("shortcuts.vdf");
        let mut list = entries(&file);
        list.retain(|(_, e)| !is_ours(e, app));
        list.push((String::new(), entry.clone()));
        for (i, (k, _)) in list.iter_mut().enumerate() {
            *k = i.to_string();
        }
        if file.exists() {
            let _ = std::fs::copy(&file, file.with_extension("vdf.wine-uwp-gui.bak"));
        }
        util::write_atomic(&file, &serialize(&[("shortcuts".into(), Value::Map(list))])).map_err(|e| format!("{}: {e}", file.display()))?;
        // artwork: the wide tile as the header and hero, the square tile as the logo
        let grid = c.join("grid");
        let _ = std::fs::create_dir_all(&grid);
        let art = [(app.wide_image.as_ref(), format!("{id}")), (app.wide_image.as_ref(), format!("{id}_hero")),
                   (app.square_image.as_ref().or(app.icon.as_ref()), format!("{id}_logo")), (app.square_image.as_ref(), format!("{id}p"))];
        for (src, stem) in art {
            if let Some(src) = src {
                let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "png".into());
                let _ = std::fs::copy(src, grid.join(format!("{stem}.{ext}")));
            }
        }
        n += 1;
    }
    Ok(n)
}

pub fn remove(app: &App) -> Result<(), String> {
    if steam_running() {
        return Err("Steam is running: close it first".into());
    }
    for c in user_configs() {
        let file = c.join("shortcuts.vdf");
        let mut list = entries(&file);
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
