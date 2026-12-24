//! The login session that shows only Pogue: an entry for the login screen, and what it starts. The window manager is one of
//! those that come with the big desktops, without the rest of its desktop: no panel, no menu, no other program.
use crate::{paths, selfinstall, util};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const ENTRY: &str = "/usr/local/share/wayland-sessions/pogue-arcade.desktop";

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
    format!("[Desktop Entry]\nName=Pogue Arcade\nComment=Only Pogue\nExec={} --arcade-session\nType=Application\n", util::desktop_quote(&exe.to_string_lossy()))
}

/// Add or remove the entry, for which the system asks for the password.
pub fn set(on: bool) -> Result<String, String> {
    let dir = Path::new(ENTRY).parent().unwrap().to_string_lossy();
    let script = if on { r#"mkdir -p "$1" && printf %s "$3" > "$2" && chmod 644 "$2""# } else { r#"rm -f "$2""# };
    let out = Command::new("pkexec").args(["sh", "-c", script, "sh", &dir, ENTRY, &entry(&exe())]).output().map_err(|e| format!("pkexec: {e}"))?; // not translated: a program's name and the error
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if matches!(out.status.code(), Some(126 | 127)) { t!("the password wasn't given").into() } else { said });
    }
    Ok(if on { t!("The login screen has the session Pogue Arcade now") } else { t!("The session Pogue Arcade is gone from the login screen") }.into())
}

/// `pogue --arcade-session`, what the login screen starts: the window manager, and Pogue in it.
pub fn run() -> i32 {
    const INSIDE: &str = "POGUE_ARCADE_SESSION";
    let exe = exe();
    if std::env::var_os(INSIDE).is_some() {
        return keep(&exe);
    }
    std::env::set_var(INSIDE, "1");
    let mut cmd = match compositor() {
        Some("KWin") => {
            let mut c = Command::new("kwin_wayland");
            // (one word, which it splits as a shell does)
            c.args(["--xwayland", "--no-lockscreen", "--no-global-shortcuts", "--exit-with-session"]).arg(format!("{} --arcade-session", util::shell_quote(&exe.to_string_lossy())));
            c
        }
        Some(_) => {
            let mut c = Command::new("mutter");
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
        if !(super::Config::load().on && super::code().is_set()) {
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
    fn the_entry_starts_pogue() {
        let e = entry(Path::new("/home/player/.local/share/pogue/bin/pogue"));
        assert!(e.contains("\nExec=/home/player/.local/share/pogue/bin/pogue --arcade-session\n") || e.contains("\nExec=\"/home/player/.local/share/pogue/bin/pogue\" --arcade-session\n"));
        assert!(!e.contains("TryExec"));
    }
}
