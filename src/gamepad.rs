//! Game controllers, read from the kernel's evdev devices (/dev/input/event*, which the desktop's seat lets the user
//! read for controllers): a direction (D-pad or left stick) and the buttons the library uses. No library, no daemon:
//! controllers plugged in later are found by looking again every two seconds. Only what Pogue needs is read, and
//! nothing is grabbed, so games and Steam see the controller as before.
use std::collections::HashSet;
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// A (south): choose.
    Accept,
    /// B (east): back.
    Back,
    /// X, Y or Start: the game menu.
    Menu,
    /// Select / Back / View: fullscreen.
    View,
    /// The left shoulder button or trigger: smaller cards.
    ZoomOut,
    /// The right one: larger cards.
    ZoomIn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadEvent {
    /// The direction held now on one controller (None: let go).
    Dir(Option<Dir>),
    Press(Button),
}

const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const BTN_SOUTH: u16 = 0x130;
const BTN_EAST: u16 = 0x131;
const BTN_NORTH: u16 = 0x133;
const BTN_WEST: u16 = 0x134;
const BTN_TL: u16 = 0x136;
const BTN_TR: u16 = 0x137;
const BTN_TL2: u16 = 0x138;
const BTN_TR2: u16 = 0x139;
const BTN_SELECT: u16 = 0x13a;
const BTN_START: u16 = 0x13b;
// generic USB controllers without a gamepad mapping number their buttons from BTN_TRIGGER; their 9th and 10th
// (BTN_BASE3, BTN_BASE4) are the Select and Start in the middle on nearly every one
const BTN_TRIGGER: u16 = 0x120;
const BTN_BASE3: u16 = 0x128;
const BTN_BASE4: u16 = 0x129;
// the D-pad as buttons (some controllers): up, down, left, right
const BTN_DPAD_UP: u16 = 0x220;
const BTN_DPAD_RIGHT: u16 = 0x223;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

/// Look for controllers now and every two seconds after, sending what they do to `tx` and calling `wake` after each.
pub fn watch(tx: Sender<PadEvent>, wake: impl Fn() + Send + Sync + 'static) {
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
    let open: Arc<Mutex<HashSet<PathBuf>>> = Arc::default();
    std::thread::spawn(move || loop {
        for e in std::fs::read_dir("/dev/input").into_iter().flatten().flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with("event") || open.lock().unwrap().contains(&path) || !is_gamepad(&name) {
                continue;
            }
            let Ok(file) = std::fs::File::open(&path) else { continue };
            open.lock().unwrap().insert(path.clone());
            let (tx, wake, open) = (tx.clone(), wake.clone(), open.clone());
            std::thread::spawn(move || {
                read_device(file, &tx, &*wake);
                open.lock().unwrap().remove(&path);
            });
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    });
}

/// Is the device a controller? As udev says (ID_INPUT_JOYSTICK, what lets the user read it), and with a gamepad's A
/// button (BTN_SOUTH) or a generic controller's first button (BTN_TRIGGER), from the key capability bitmap in sysfs:
/// a virtual keyboard can claim every key there is. Without udev's data, the bitmap alone.
fn is_gamepad(event: &str) -> bool {
    let caps = std::fs::read_to_string(format!("/sys/class/input/{event}/device/capabilities/key")).unwrap_or_default();
    if !has_bit(&caps, BTN_SOUTH as usize) && !has_bit(&caps, BTN_TRIGGER as usize) {
        return false;
    }
    let dev = std::fs::read_to_string(format!("/sys/class/input/{event}/dev")).unwrap_or_default();
    match std::fs::read_to_string(format!("/run/udev/data/c{}", dev.trim())) {
        Ok(data) => data.lines().any(|l| l == "E:ID_INPUT_JOYSTICK=1"),
        Err(_) => true,
    }
}

/// The key capability bitmap's words are the machine's long size, in hex, the highest first.

fn has_bit(caps: &str, bit: usize) -> bool {
    let words: Vec<&str> = caps.split_whitespace().collect();
    let bits = usize::BITS as usize;
    let (word, pos) = (bit / bits, bit % bits);
    if word >= words.len() {
        return false;
    }
    let w = words[words.len() - 1 - word];
    usize::from_str_radix(w, 16).map(|v| v >> pos & 1 == 1).unwrap_or(false)
}

/// The range of an absolute axis (EVIOCGABS), for the stick's middle and ends.
fn abs_range(file: &std::fs::File, code: u16) -> Option<(i32, i32)> {
    use std::os::unix::io::AsRawFd;
    let mut info = [0i32; 6]; // value, minimum, maximum, fuzz, flat, resolution
    let req = (2u64 << 30) | ((std::mem::size_of_val(&info) as u64) << 16) | ((b'E' as u64) << 8) | (0x40 + code as u64);
    let r = unsafe { libc::ioctl(file.as_raw_fd(), req as _, info.as_mut_ptr()) };
    (r >= 0 && info[2] > info[1]).then_some((info[1], info[2]))
}

/// How long the two middle buttons are held together to quit the game being played: Start and Back (Xbox: Menu and
/// View), Options and Create (PlayStation), + and − (Switch), Start and Select (others). The kernel's drivers give
/// each controller's pair as BTN_START and BTN_SELECT, generic USB controllers as BTN_BASE4 and BTN_BASE3.
const QUIT_HOLD: std::time::Duration = std::time::Duration::from_secs(3);

/// The controller's Alt+F4: stop every game Pogue started that is running now (as its Stop button does: closed, then
/// killed if it doesn't close). Nothing when no game runs, so the library itself is never closed this way.
fn quit_running_games() {
    for key in crate::play::all_running() {
        crate::play::stop(&key);
    }
}

#[derive(Default)]
struct State {
    hat: (i32, i32),
    dpad: [bool; 4],
    stick: (f32, f32),
    sent: Option<Dir>,
}

impl State {
    fn dir(&self) -> Option<Dir> {
        let [u, d, l, r] = self.dpad;
        let (mut x, mut y) = (self.hat.0 as f32 + r as i32 as f32 - l as i32 as f32, self.hat.1 as f32 + d as i32 as f32 - u as i32 as f32);
        if x == 0.0 && y == 0.0 {
            // the stick, past half way
            let (sx, sy) = self.stick;
            if sx.abs().max(sy.abs()) > 0.5 {
                (x, y) = (sx, sy);
            }
        }
        if x == 0.0 && y == 0.0 {
            None
        } else if x.abs() > y.abs() {
            Some(if x > 0.0 { Dir::Right } else { Dir::Left })
        } else {
            Some(if y > 0.0 { Dir::Down } else { Dir::Up })
        }
    }
}

fn read_device(mut file: std::fs::File, tx: &Sender<PadEvent>, wake: &dyn Fn()) {
    let range = |code| abs_range(&file, code);
    let (rx, ry) = (range(ABS_X), range(ABS_Y));
    let norm = |v: i32, r: Option<(i32, i32)>| match r {
        Some((min, max)) => (2.0 * (v - min) as f32 / (max - min) as f32 - 1.0).clamp(-1.0, 1.0),
        None => 0.0,
    };
    let mut st = State::default();
    // the two middle buttons held together: a game's quit, after QUIT_HOLD (any change in between starts it again)
    let (mut start, mut select) = (false, false);
    let quit_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
    // struct input_event: a timeval (two longs), type u16, code u16, value i32
    const SIZE: usize = 2 * std::mem::size_of::<libc::c_long>() + 8;
    let mut buf = [0u8; SIZE];
    while file.read_exact(&mut buf).is_ok() {
        let t = u16::from_ne_bytes([buf[SIZE - 8], buf[SIZE - 7]]);
        let code = u16::from_ne_bytes([buf[SIZE - 6], buf[SIZE - 5]]);
        let value = i32::from_ne_bytes([buf[SIZE - 4], buf[SIZE - 3], buf[SIZE - 2], buf[SIZE - 1]]);
        let send = |e| {
            let _ = tx.send(e);
            wake();
        };
        if t == EV_KEY && matches!(code, BTN_START | BTN_SELECT | BTN_BASE4 | BTN_BASE3) && value != 2 {
            if matches!(code, BTN_START | BTN_BASE4) { start = value != 0 } else { select = value != 0 }
            let gen = quit_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if start && select {
                let quit_gen = quit_gen.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(QUIT_HOLD);
                    if quit_gen.load(std::sync::atomic::Ordering::SeqCst) == gen {
                        quit_running_games();
                    }
                });
            }
        }
        match (t, code) {
            (EV_KEY, BTN_DPAD_UP..=BTN_DPAD_RIGHT) => st.dpad[(code - BTN_DPAD_UP) as usize] = value != 0,
            (EV_KEY, _) if value == 1 => {
                let b = match code {
                    BTN_SOUTH => Some(Button::Accept),
                    BTN_EAST => Some(Button::Back),
                    BTN_NORTH | BTN_WEST | BTN_START => Some(Button::Menu),
                    BTN_SELECT => Some(Button::View),
                    BTN_TL | BTN_TL2 => Some(Button::ZoomOut),
                    BTN_TR | BTN_TR2 => Some(Button::ZoomIn),
                    _ => None,
                };
                if let Some(b) = b {
                    send(PadEvent::Press(b));
                }
            }
            (EV_ABS, ABS_HAT0X) => st.hat.0 = value.signum(),
            (EV_ABS, ABS_HAT0Y) => st.hat.1 = value.signum(),
            (EV_ABS, ABS_X) => st.stick.0 = norm(value, rx),
            (EV_ABS, ABS_Y) => st.stick.1 = norm(value, ry),
            _ => {}
        }
        let d = st.dir();
        if d != st.sent {
            st.sent = d;
            send(PadEvent::Dir(d));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_bits() {
        // an Xbox controller's key bitmap (64-bit words): BTN_SOUTH, 0x130, is bit 48 of the fifth word from the end
        let xbox = "7cdb000000000000 0 0 0 0";
        assert!(has_bit(xbox, BTN_SOUTH as usize));
        assert!(!has_bit("1 0 0 0 0", BTN_SOUTH as usize));
        assert!(!has_bit("", BTN_SOUTH as usize));
    }

    #[test]
    fn direction() {
        let mut s = State::default();
        assert_eq!(s.dir(), None);
        s.stick = (0.2, -0.9);
        assert_eq!(s.dir(), Some(Dir::Up));
        s.hat = (1, 0);
        assert_eq!(s.dir(), Some(Dir::Right));
    }
}
