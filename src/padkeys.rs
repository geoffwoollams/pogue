//! A controller's own keyboard, out of the way while a game runs. The Steam Deck's built-in controller (and a Steam
//! Controller) has a keyboard interface of its own, which types keys outside Steam games (Steam's desktop layout, or
//! the controller's "lizard mode" without Steam): the D-pad and left stick are the arrow keys, A Enter, B Escape. A game
//! started from Pogue isn't a Steam game, so those keys reached it as well as the controller itself: every move
//! happened twice in a Windows 3.x or DOS game (wine-pogue's controller layout presses the arrows too), and B, which
//! that layout makes Alt, became Alt+Escape, which sends the window to the back in KDE. While a game runs, Pogue
//! takes those keyboards for itself (EVIOCGRAB), so only the game's own controller layout acts; they're given back when
//! the game ends (also when Pogue's run of it dies: the kernel lets go with the file). The trackpads' mouse is left as
//! it is. POGUE_KEEP_PAD_KEYS=1 leaves them alone.

use std::os::fd::AsRawFd;
use std::path::Path;

/// The keyboards held, until dropped.
pub struct Grab {
    _held: Vec<std::fs::File>,
}

const EVIOCGRAB: libc::c_ulong = 0x4004_4590; // _IOW('E', 0x90, int)
const VALVE: &str = "28de";

/// Take every keyboard a Valve controller has (none elsewhere).
pub fn grab() -> Grab {
    let mut held = Vec::new();
    if std::env::var("POGUE_KEEP_PAD_KEYS").is_ok_and(|v| v == "1") {
        return Grab { _held: held };
    }
    for e in std::fs::read_dir("/sys/class/input").into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("event") || !is_controller_keyboard(&e.path()) {
            continue;
        }
        let Ok(f) = std::fs::OpenOptions::new().read(true).open(Path::new("/dev/input").join(&name)) else { continue };
        if unsafe { libc::ioctl(f.as_raw_fd(), EVIOCGRAB as _, 1 as libc::c_int) } == 0 {
            held.push(f);
        }
    }
    Grab { _held: held }
}

/// A Valve controller's keyboard interface: a real (USB or Bluetooth) device of Valve's that has the arrow keys and
/// Enter. Steam's own virtual devices (its Xbox pad) are left out.
fn is_controller_keyboard(event: &Path) -> bool {
    let dev = event.join("device");
    let read = |f: &str| std::fs::read_to_string(dev.join(f)).map(|s| s.trim().to_lowercase()).unwrap_or_default();
    if read("id/vendor") != VALVE {
        return false;
    }
    if std::fs::canonicalize(&dev).map(|p| p.to_string_lossy().contains("/virtual/")).unwrap_or(true) {
        return false;
    }
    has_keys(&read("capabilities/key"), &[28, 103, 108]) // Enter, Up, Down
}

/// Whether a capabilities/key bitmap (hex words, the highest first) has these key codes.
fn has_keys(bitmap: &str, keys: &[usize]) -> bool {
    let words: Vec<u64> = bitmap.split_whitespace().rev().filter_map(|w| u64::from_str_radix(w, 16).ok()).collect();
    let bits = if std::mem::size_of::<libc::c_long>() == 8 { 64 } else { 32 };
    keys.iter().all(|&k| words.get(k / bits).is_some_and(|w| w >> (k % bits) & 1 == 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_bitmaps() {
        // a keyboard's bitmap: Enter (28) in the lowest word, Up (103) and Down (108) in the second
        let bm = format!("{:x} {:x}", (1u64 << (103 - 64)) | (1u64 << (108 - 64)), 1u64 << 28);
        assert!(has_keys(&bm, &[28, 103, 108]));
        assert!(!has_keys(&format!("0 {:x}", 1u64 << 28), &[28, 103]));
        assert!(!has_keys("", &[28]));
    }
}
