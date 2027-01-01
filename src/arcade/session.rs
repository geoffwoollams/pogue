//! The login session that shows only Pogue: an entry for the login screen, and what it starts. The window manager is one of
//! those that come with the big desktops, without the rest of its desktop: no panel, no menu, no other program.
use crate::{paths, selfinstall, util};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const ENTRY: &str = "/usr/local/share/wayland-sessions/pogue-arcade.desktop";

/// Set in this session.
pub const INSIDE: &str = "POGUE_ARCADE_SESSION";
/// The player's own XDG_CONFIG_HOME, while the window manager has another.
const CONFIG: &str = "POGUE_ARCADE_CONFIG_HOME";

/// A keyboard without the keys that switch to another login.
const NO_KEYS: &str = "srvrkeys:none";

/// The window manager with a folder of settings of its own: these files, and links to the player's others.
fn own_config(c: &mut Command, name: &str, files: &[(&str, String)], links: &[&str]) {
    let (dir, own) = (super::dir().join(name), paths::config_home());
    let _ = std::fs::remove_dir_all(&dir);
    for (f, text) in files {
        if let Err(e) = util::write_atomic(&dir.join(f), text.as_bytes()) {
            eprintln!("pogue: {}: {e}", dir.display());
            return;
        }
    }
    for l in links.iter().filter(|l| own.join(l).exists()) {
        let _ = std::os::unix::fs::symlink(own.join(l), dir.join(l));
    }
    c.env(CONFIG, std::env::var_os("XDG_CONFIG_HOME").unwrap_or_default()).env("XDG_CONFIG_HOME", &dir);
}

/// The keyboard the computer is set to: layouts, variants and options, as X names them.
fn system_keyboard() -> (String, String, String) {
    let get = |name: &str| {
        let ask = || -> zbus::Result<String> {
            let bus = zbus::blocking::Connection::system()?;
            zbus::blocking::Proxy::new(&bus, "org.freedesktop.locale1", "/org/freedesktop/locale1", "org.freedesktop.locale1")?.get_property(name)
        };
        ask().unwrap_or_default()
    };
    (get("X11Layout"), get("X11Variant"), get("X11Options"))
}

/// The file of American layouts with another one, the first of those given, as its default.
fn as_us(us: &str, layout: &str, variant: &str) -> Option<String> {
    let first = |l: &str| l.split(',').next().unwrap_or("").trim().to_string();
    let (layout, variant) = (first(layout), first(variant));
    let fine = |n: &str| n.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c));
    if us.is_empty() || layout.is_empty() || (layout == "us" && variant.is_empty()) || !fine(&layout) || !fine(&variant) {
        return None;
    }
    let from = match (layout.as_str(), variant.is_empty()) {
        (_, true) => layout,
        _ => format!("{layout}({variant})"),
    };
    let rest: String = us.lines().map(|l| format!("{}\n", l.strip_prefix("default").map_or(l, str::trim_start))).collect();
    Some(format!("default partial alphanumeric_keys modifier_keys xkb_symbols \"pogue\" {{ include \"{from}\" }};\n{rest}"))
}

/// KDE's keyboard settings with NO_KEYS among the options. None: there are none, and the defaults do.
fn keyboard(text: &str) -> Option<String> {
    let (mut out, mut inside, mut found, mut options) = (String::new(), false, false, String::new());
    for l in text.lines() {
        if l.trim_start().starts_with('[') {
            inside = l.trim() == "[Layout]";
            found |= inside;
        }
        match l.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
            Some((k, v)) if inside && k.starts_with("Options") => options = v.into(),
            Some((k, _)) if inside && k.starts_with("ResetOldOptions") => {}
            _ => out += &format!("{l}\n"),
        }
    }
    let all: Vec<&str> = options.split(',').filter(|o| !o.is_empty() && *o != NO_KEYS).chain([NO_KEYS]).collect();
    found.then(|| out.replacen("[Layout]\n", &format!("[Layout]\nResetOldOptions=true\nOptions={}\n", all.join(",")), 1))
}

fn no_switching() -> String {
    let keys: String = (1..=12).map(|n| format!("switch-to-session-{n}=@as []\n")).collect();
    format!("[org/gnome/mutter/wayland/keybindings]\n{keys}")
}

pub fn is_there() -> bool {
    Path::new(ENTRY).exists()
}

/// What keeps the windows, by name.
pub fn compositor() -> Option<&'static str> {
    [("kwin_wayland", "KWin"), ("mutter", "Mutter")].into_iter().find(|(p, _)| util::which(p).is_some()).map(|(_, n)| n)
}

fn exe() -> PathBuf {
    selfinstall::exe_path().unwrap_or_else(paths::installed_exe)
}

fn entry(exe: &Path) -> String {
    format!("[Desktop Entry]\nName=Pogue Arcade\nComment=Only Pogue\nExec={} --arcade-session\nType=Application\n", crate::selfinstall::exec_quote(&exe.to_string_lossy()))
}

/// A shell script that the system asks for the password for.
pub fn as_administrator(script: &str, args: &[&str]) -> Result<(), String> {
    // (what is changed for the whole computer has one place, which is the regular one's)
    if paths::DEV {
        return Err("PogueDev changes nothing of the system: the regular Pogue can".into()); // not translated: PogueDev's
    }
    let root = unsafe { libc::geteuid() } == 0;
    let mut c = Command::new(if root { "sh" } else { "pkexec" });
    if !root {
        c.arg("sh");
    }
    let out = c.args(["-c", script, "sh"]).args(args).output().map_err(|e| format!("pkexec: {e}"))?; // not translated: a program's name and the error
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if matches!(out.status.code(), Some(126 | 127)) { t!("the password wasn't given").into() } else { said });
    }
    Ok(())
}

/// Add or remove the entry, for which the system asks for the password.
pub fn set(on: bool) -> Result<String, String> {
    let dir = Path::new(ENTRY).parent().unwrap().to_string_lossy();
    let script = if on { r#"mkdir -p "$1" && printf %s "$3" > "$2" && chmod 644 "$2""# } else { r#"rm -f "$2""# };
    as_administrator(script, &[&dir, ENTRY, &entry(&exe())])?;
    Ok(if on { t!("The login screen has the session Pogue Arcade now") } else { t!("The session Pogue Arcade is gone from the login screen") }.into())
}

/// `pogue --arcade-session`, what the login screen starts: the window manager, and Pogue in it.
pub fn run() -> i32 {
    let exe = exe();
    if std::env::var_os(INSIDE).is_some() {
        // (the window manager's settings are for it only)
        if let Some(config) = std::env::var_os(CONFIG) {
            std::env::remove_var("GSETTINGS_BACKEND");
            std::env::remove_var(CONFIG);
            if config.is_empty() { std::env::remove_var("XDG_CONFIG_HOME") } else { std::env::set_var("XDG_CONFIG_HOME", config) }
        }
        return keep(&exe);
    }
    std::env::set_var(INSIDE, "1");
    let mut cmd = match compositor() {
        Some("KWin") => {
            let mut c = Command::new("kwin_wayland");
            // no Ctrl+Alt+F-keys, which lead to a text login: the keyboard doesn't have them
            let (layout, variant, options) = system_keyboard();
            c.env("XKB_DEFAULT_OPTIONS", if options.is_empty() { NO_KEYS.into() } else { format!("{options},{NO_KEYS}") });
            c.env("XKB_DEFAULT_LAYOUT", layout).env("XKB_DEFAULT_VARIANT", variant);
            // (options of the owner's own come before those)
            let own = paths::config_home();
            if let Some(keyboard) = std::fs::read_to_string(own.join("kxkbrc")).ok().and_then(|t| keyboard(&t)) {
                let files = ["kwinrc", "kwinrulesrc", "kwinoutputconfig.json", "kcminputrc", "kdeglobals"];
                own_config(&mut c, "kwin", &[("kxkbrc", keyboard)], &files);
            }
            // (one word, which it splits as a shell does)
            c.args(["--xwayland", "--no-lockscreen", "--no-global-shortcuts", "--exit-with-session"]).arg(format!("{} --arcade-session", util::shell_quote(&exe.to_string_lossy())));
            c
        }
        Some(_) => {
            let mut c = Command::new("mutter");
            // the same: Mutter has them as shortcuts, in its settings
            let mut files = vec![("glib-2.0/settings/keyfile", no_switching())];
            // Mutter alone has the American layout only: what goes by its name is the computer's
            let (layout, variant, _) = system_keyboard();
            let us = std::fs::read_to_string("/usr/share/X11/xkb/symbols/us").unwrap_or_default();
            files.extend(as_us(&us, &layout, &variant).map(|t| ("xkb/symbols/us", t)));
            own_config(&mut c, "mutter", &files, &["monitors.xml"]);
            c.env("GSETTINGS_BACKEND", "keyfile");
            c.args(["--wayland", "--display-server", "--"]).arg(&exe).arg("--arcade-session");
            c
        }
        None => {
            eprintln!("pogue: the arcade session needs kwin_wayland or mutter");
            return 1;
        }
    };
    eprintln!("pogue: {}", cmd.exec());
    1
}

/// Pogue again and again as long as arcade mode is on. Off: the session ends with it, and the login screen is back.
fn keep(exe: &Path) -> i32 {
    loop {
        let began = Instant::now();
        let _ = Command::new(exe).status();
        // (read again: it is Pogue's own process that turns it off)
        if !super::is_set_up() {
            return 0;
        }
        if began.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keyboard_keeps_its_layout() {
        let k = keyboard("[$Version]\nupdate=1\n\n[Layout]\nLayoutList=de\nOptions=compose:caps\nUse=true\n").unwrap();
        assert_eq!(k, "[$Version]\nupdate=1\n\n[Layout]\nResetOldOptions=true\nOptions=compose:caps,srvrkeys:none\nLayoutList=de\nUse=true\n");
        assert_eq!(keyboard(&k).unwrap(), k);
        assert_eq!(keyboard("[Daemon]\nAutoload=true\n"), None);
    }

    #[test]
    fn another_layout_goes_by_the_american_ones_name() {
        let us = "default  partial alphanumeric_keys modifier_keys\nxkb_symbols \"basic\" {\n};\n";
        let t = as_us(us, "ch,us", "fr,").unwrap();
        assert!(t.contains("include \"ch(fr)\"") && t.matches("default").count() == 1 && t.contains("\npartial alphanumeric_keys modifier_keys\n"), "{t}");
        assert!(as_us(us, "us", "").is_none() && as_us(us, "", "").is_none() && as_us(us, "de\"", "").is_none() && as_us("", "de", "").is_none());
    }

    #[test]
    fn the_entry_starts_pogue() {
        let e = entry(Path::new("/home/player/.local/share/pogue/bin/pogue"));
        assert!(e.contains("\nExec=/home/player/.local/share/pogue/bin/pogue --arcade-session\n") || e.contains("\nExec=\"/home/player/.local/share/pogue/bin/pogue\" --arcade-session\n"));
        assert!(!e.contains("TryExec"));
    }
}
