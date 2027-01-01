//! Pogue started by the desktop at the login. An entry in the desktop's own folder for that is the whole setting, so what the
//! desktop's settings do with it counts too.
use crate::{paths, selfinstall, util};
use std::path::PathBuf;

fn file(name: &str) -> PathBuf {
    paths::config_home().join("autostart").join(format!("{name}.desktop"))
}

/// The entry of the player's own choice. (Arcade mode has another, so that neither takes the other's away.)
pub const PLAYER: &str = "pogue";
pub const ARCADE: &str = "pogue-arcade";

fn entry(exe: &str, args: &str) -> String {
    format!("[Desktop Entry]\nType=Application\nName=Pogue\nIcon={}\nExec={}{args}\nX-GNOME-Autostart-enabled=true\n", selfinstall::APP_ID, selfinstall::exec_quote(exe))
}

/// Whether an entry's text is in force: desktops switch one off by a line in it.
fn counts(text: &str) -> bool {
    !text.lines().map(|l| l.replace(' ', "").to_lowercase()).any(|l| l == "hidden=true" || l == "x-gnome-autostart-enabled=false")
}

pub fn is_on(name: &str) -> bool {
    !paths::DEV && std::fs::read_to_string(file(name)).is_ok_and(|t| counts(&t))
}

pub fn set(name: &str, on: bool) -> Result<(), String> {
    if paths::DEV {
        return Ok(());
    }
    let f = file(name);
    let done = if on {
        let exe = Some(paths::installed_exe()).filter(|e| e.is_file()).or_else(selfinstall::exe_path).unwrap_or_else(paths::installed_exe);
        util::write_atomic(&f, entry(&exe.to_string_lossy(), if name == PLAYER { " --at-login" } else { "" }).as_bytes())
    } else {
        std::fs::remove_file(&f).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
    };
    done.map_err(|e| format!("{}: {e}", f.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_can_be_switched_off_by_the_desktop() {
        let e = entry("/home/player/my games/pogue", " --at-login");
        assert!(counts(&e) && e.contains("Exec=\"/home/player/my games/pogue\" --at-login\n"), "{e}");
        assert!(!counts(&e.replace("enabled=true", "enabled=false")));
        assert!(!counts(&format!("{e}Hidden=true\n")));
        assert!(entry("/home/player/100% Games/pogue", "").contains("Exec=\"/home/player/100%% Games/pogue\"\n"));
    }
}
