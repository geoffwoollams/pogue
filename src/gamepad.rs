//! Game controllers, read from the kernel's evdev devices (/dev/input/event*, which the desktop's seat lets the user
//! read for controllers): a direction (D-pad or left stick) and the buttons the library uses. No library, no daemon:
//! controllers plugged in later are found by looking again every two seconds. Only what Pogue needs is read, and
//! nothing is grabbed, so games and Steam see the controller as before.
use std::collections::HashSet;
use std::ffi::CString;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

/// Every controller plugged in that can be read, in order.
pub fn devices() -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir("/dev/input").into_iter().flatten().flatten()
        .filter(|e| Some(e.file_name().to_string_lossy()).is_some_and(|n| n.starts_with("event") && is_gamepad(&n)))
        .map(|e| e.path()).filter(|p| std::fs::File::open(p).is_ok()).collect();
    all.sort_by_key(|p| p.to_string_lossy().trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().unwrap_or(0));
    all
}

/// After a change, so long it is looked again and again: a new device takes a moment until it can be read.
const SETTLES: Duration = Duration::from_secs(1);
/// And so often without any, should one go unnoticed.
const LOOKS_ANYWAY: Duration = Duration::from_secs(5);

/// Tells when `devices` may give something else than it did, so that it needn't be asked all the time.
pub struct Changes {
    /// An inotify watch on the folder. None: there is none to be had.
    watch: Option<OwnedFd>,
    looked: Instant,
    unsettled: Instant,
}

impl Changes {
    /// To be made before `devices` is first asked.
    pub fn new() -> Changes {
        Changes::of(Path::new("/dev/input"))
    }

    fn of(folder: &Path) -> Changes {
        let watch = || {
            let folder = CString::new(folder.as_os_str().as_bytes()).ok()?;
            let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
            // (closed when dropped, also when the watch fails)
            let fd = (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })?;
            let what = libc::IN_CREATE | libc::IN_DELETE | libc::IN_ATTRIB;
            (unsafe { libc::inotify_add_watch(fd.as_raw_fd(), folder.as_ptr(), what) } >= 0).then_some(fd)
        };
        Changes { watch: watch(), looked: Instant::now(), unsettled: Instant::now() }
    }

    /// Whether to look now.
    pub fn due(&mut self) -> bool {
        let mut seen = false;
        if let Some(fd) = &self.watch {
            let mut buf = [0u8; 1024];
            while unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {
                seen = true;
            }
        }
        let now = Instant::now();
        if seen {
            self.unsettled = now + SETTLES;
        }
        let due = seen || now < self.unsettled || now.duration_since(self.looked) >= LOOKS_ANYWAY;
        if due {
            self.looked = now;
        }
        due
    }
}

/// What a controller calls itself.
pub fn name(device: &Path) -> String {
    let event = device.file_name().unwrap_or_default().to_string_lossy().to_string();
    std::fs::read_to_string(format!("/sys/class/input/{event}/device/name")).unwrap_or_default().trim().to_string()
}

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
                read_device(file, &path, &tx, &*wake);
                open.lock().unwrap().remove(&path);
            });
        }
        for path in deck_hidraws() {
            if open.lock().unwrap().contains(&path) {
                continue;
            }
            let Ok(file) = std::fs::File::open(&path) else { continue };
            open.lock().unwrap().insert(path.clone());
            let open = open.clone();
            std::thread::spawn(move || {
                read_deck_quit(file, &path);
                open.lock().unwrap().remove(&path);
            });
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    });
}

/// The Steam Deck's own controller (Valve 28de:1205) as hidraw devices. While Steam runs, the kernel's input device
/// for it is gone and Steam's virtual controller only gets what Steam's layout gives it: on the desktop, View and B
/// are keys (Tab and Escape) there, never buttons. Its reports (which Steam and Wine read too; reading them takes
/// nothing from either) still carry every button, so the quit hold is read from them.
fn deck_hidraws() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for e in std::fs::read_dir("/sys/class/hidraw").into_iter().flatten().flatten() {
        let uevent = std::fs::read_to_string(e.path().join("device/uevent")).unwrap_or_default();
        if uevent.lines().any(|l| l.eq_ignore_ascii_case("HID_ID=0003:000028DE:00001205")) {
            found.push(PathBuf::from("/dev").join(e.file_name()));
        }
    }
    found
}

/// The Deck's state reports (type 9): the buttons are a little-endian word at byte 8, B 0x20 and View 0x1000 in it
/// (as SDL's Steam Deck driver reads them). View and B pressed together open the in-game menu (chord_pressed).
/// Only the interface that sends them (the third) gives any; the others' reads simply block.
fn read_deck_quit(mut file: std::fs::File, device: &Path) {
    const B: u32 = 0x20;
    const VIEW: u32 = 0x1000;
    let mut buf = [0u8; 64];
    let mut held_since: Option<std::time::Instant> = None;
    let mut fired = false;
    let mut sticks: [crate::arcade::touched::Axis; 4] = Default::default();
    while let Ok(n) = file.read(&mut buf) {
        if n < 12 || buf[2] != 0x09 {
            continue;
        }
        let buttons = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
        // (somebody is there: any button, or a stick, which are at byte 48)
        if buttons != 0 {
            crate::arcade::touched::now();
        }
        for (i, s) in sticks.iter_mut().enumerate().filter(|_| n >= 56) {
            s.is(i16::from_le_bytes([buf[48 + 2 * i], buf[49 + 2 * i]]).into(), 65535);
        }
        if buttons & (B | VIEW) == B | VIEW {
            let since = *held_since.get_or_insert_with(|| {
                // the menu at once
                chord_pressed(device);
                std::time::Instant::now()
            });
            if !fired && since.elapsed() >= QUIT_HOLD {
                fired = true;
                quit_once(device, behind_steam());
            }
        } else {
            held_since = None;
            fired = false;
        }
    }
}

/// View and B were just pressed together: wine-pogue's in-game menu (Resume, Quit Game) opens over the game being
/// played, when its runner has one (play::open_menu). Once for one press seen by several readers.
fn chord_pressed(device: &Path) {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let keys: Vec<String> = crate::play::all_running().into_iter().filter(|k| crate::play::has_menu(k) && crate::controllers::is_for(k, device)).collect();
    if keys.is_empty() {
        return;
    }
    let mut last = LAST.lock().unwrap();
    if !last.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(500)) {
        *last = Some(std::time::Instant::now());
        drop(last);
        // the menu opens over the game in front: any of them asks it
        crate::play::open_menu(&keys[0]);
    }
}

/// Whether Steam keeps the Deck's controller to itself, with no virtual one for programs either (its desktop layout):
/// wine-pogue's menu, which Pogue opens then, doesn't see View and B held either.
fn behind_steam() -> bool {
    !devices().iter().any(|d| {
        let event = d.file_name().unwrap_or_default().to_string_lossy();
        std::fs::read_to_string(format!("/sys/class/input/{event}/device/id/vendor")).is_ok_and(|v| v.trim() == "28de")
    })
}

/// quit_running_games, once for one hold seen by several readers (the Deck's evdev device without Steam, and its
/// hidraw reports).
fn quit_once(device: &Path, unseen: bool) {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if last.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(5)) {
        return;
    }
    *last = Some(std::time::Instant::now());
    drop(last);
    quit_running_games(device, unseen);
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

/// View and B pressed together open the in-game menu, and held this long they quit the game. A runner with the menu does
/// that itself (play::quits_itself); Pogue does it for the others (an older wine-pogue, another launcher's game): View
/// and B (Xbox), Create and Circle (PlayStation), − and A (Switch: the right-hand face button, as B is on Xbox), Select
/// and the right-hand face button (others). The kernel's drivers give each controller's pair as BTN_SELECT and BTN_EAST; generic USB controllers,
/// whose face buttons have no fixed order, use their Select and Start (BTN_BASE3 and BTN_BASE4). Not the middle
/// buttons together, as on the Steam Deck's desktop holding Menu (Start) switches Steam's controller layout.
const QUIT_HOLD: std::time::Duration = std::time::Duration::from_secs(5);

/// The controller's Alt+F4: stop every game Pogue started that is running now and that the controller is for (as its Stop button does: closed, then
/// killed if it doesn't close). Nothing when no game runs, so the library itself is never closed this way. A game that
/// quits itself is left to it; wine-pogue's menu is told when it can't see the buttons (`unseen`).
fn quit_running_games(device: &Path, unseen: bool) {
    let running: Vec<String> = crate::play::all_running().into_iter().filter(|k| crate::controllers::is_for(k, device)).collect();
    // the one whose menu chord_pressed opened
    if let Some(key) = running.iter().find(|k| unseen && crate::play::has_menu(k)) {
        crate::play::quit_by_menu(key);
    }
    // the hold is that menu's then, and never another game's
    if running.iter().any(|k| crate::play::quits_itself(k)) {
        return;
    }
    for key in &running {
        crate::play::stop(key);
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

fn read_device(mut file: std::fs::File, device: &Path, tx: &Sender<PadEvent>, wake: &dyn Fn()) {
    let range = |code| abs_range(&file, code);
    let (rx, ry) = (range(ABS_X), range(ABS_Y));
    let norm = |v: i32, r: Option<(i32, i32)>| match r {
        Some((min, max)) => (2.0 * (v - min) as f32 / (max - min) as f32 - 1.0).clamp(-1.0, 1.0),
        None => 0.0,
    };
    let mut st = State::default();
    // (every stick and trigger that says how far it goes)
    let mut axes: std::collections::HashMap<u16, (crate::arcade::touched::Axis, i32)> = (0..ABS_HAT0X).filter_map(|c| range(c).map(|(min, max)| (c, (Default::default(), max - min)))).collect();
    // View and B held together: a game's quit, after QUIT_HOLD (any change in between starts it again)
    let (mut b, mut select) = (false, false);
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
        match t {
            EV_KEY => crate::arcade::touched::now(),
            EV_ABS if code >= ABS_HAT0X && value != 0 => crate::arcade::touched::now(),
            EV_ABS => axes.get_mut(&code).into_iter().for_each(|(a, range)| a.is(value, *range)),
            _ => {}
        }
        if t == EV_KEY && matches!(code, BTN_EAST | BTN_SELECT | BTN_BASE4 | BTN_BASE3) && value != 2 {
            if matches!(code, BTN_EAST | BTN_BASE4) { b = value != 0 } else { select = value != 0 }
            let gen = quit_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if b && select {
                chord_pressed(device);
                let (quit_gen, device) = (quit_gen.clone(), device.to_path_buf());
                std::thread::spawn(move || {
                    std::thread::sleep(QUIT_HOLD);
                    if quit_gen.load(std::sync::atomic::Ordering::SeqCst) == gen {
                        quit_once(&device, false);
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
                if let Some(b) = b.filter(|_| crate::controllers::is_ours(device)) {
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
            // (one that is let go of counts in any case)
            if d.is_none() || crate::controllers::is_ours(device) {
                send(PadEvent::Dir(d));
            }
        }
    }
    // unplugged: that ends a hold
    quit_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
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
    fn a_change_in_the_folder_is_seen() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pogue-changes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut c = Changes::of(&dir);
        assert!(c.watch.is_some() && !c.due());
        let event = dir.join("event0");
        // a new device, one that may now be read, and one that is gone
        let all: [&dyn Fn(); 3] = [
            &|| std::fs::write(&event, "").unwrap(),
            &|| std::fs::set_permissions(&event, std::fs::Permissions::from_mode(0o600)).unwrap(),
            &|| std::fs::remove_file(&event).unwrap(),
        ];
        for change in all {
            c.unsettled = Instant::now();
            assert!(!c.due());
            change();
            assert!(c.due());
        }
        std::fs::remove_dir_all(&dir).unwrap();
        // without a watch it is looked now and then
        let mut none = Changes::of(&dir);
        assert!(none.watch.is_none() && !none.due());
        if let Some(then) = Instant::now().checked_sub(LOOKS_ANYWAY) {
            none.looked = then;
            assert!(none.due() && !none.due());
        }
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
