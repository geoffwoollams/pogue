//! When somebody last touched something: a session that runs on an account ends when nobody is there. Controllers say it
//! from where Pogue reads them anyway (gamepad.rs), and the keyboard, the mouse and the screen through the X server, whatever
//! window has them. Which key it was isn't looked at.
use super::clock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::Event;

static LAST: AtomicU64 = AtomicU64::new(0);
/// The X server tells of it.
static HEARD: AtomicBool = AtomicBool::new(false);

/// Somebody touched something now.
pub fn now() {
    LAST.store(clock(), Ordering::Relaxed);
}

/// How long ago; None: nothing here could tell.
pub fn ago() -> Option<Duration> {
    // (tests, which touch nothing: seconds, from a file)
    #[cfg(debug_assertions)]
    if let Some(f) = std::env::var_os("POGUE_TEST_UNTOUCHED") {
        return std::fs::read_to_string(f).ok()?.trim().parse().ok().map(Duration::from_secs);
    }
    HEARD.load(Ordering::Relaxed).then(|| Duration::from_millis(clock().saturating_sub(LAST.load(Ordering::Relaxed))))
}

/// A stick or a trigger of a controller: only a real movement counts, as many never lie quite still.
#[derive(Default)]
pub struct Axis(Option<i32>);

impl Axis {
    /// `range`: from its one end to the other.
    pub fn is(&mut self, value: i32, range: i32) {
        match self.0 {
            Some(was) if (value.saturating_sub(was)).abs() <= range / 6 => {}
            was => {
                self.0 = Some(value);
                if was.is_some() {
                    now();
                }
            }
        }
    }
}

/// Listen from now on.
pub fn listen() {
    static ONE: AtomicBool = AtomicBool::new(false);
    if ONE.swap(true, Ordering::SeqCst) {
        return;
    }
    now();
    std::thread::spawn(|| loop {
        if let Err(e) = hear() {
            HEARD.store(false, Ordering::Relaxed);
            eprintln!("pogue: arcade mode: nothing says whether somebody is there: {e}");
        }
        std::thread::sleep(Duration::from_secs(30));
    });
}

fn hear() -> Result<(), Box<dyn std::error::Error>> {
    let (conn, n) = x11rb::connect(None)?;
    // (raw events come from 2.1 on also while another program holds the mouse)
    conn.xinput_xi_query_version(2, 2)?.reply()?;
    let mask = xinput::XIEventMask::RAW_KEY_PRESS | xinput::XIEventMask::RAW_BUTTON_PRESS | xinput::XIEventMask::RAW_MOTION | xinput::XIEventMask::RAW_TOUCH_BEGIN | xinput::XIEventMask::RAW_TOUCH_UPDATE;
    let root = conn.setup().roots.get(n).ok_or("no screen")?.root;
    conn.xinput_xi_select_events(root, &[xinput::EventMask { deviceid: xinput::Device::ALL_MASTER.into(), mask: vec![mask] }])?.check()?;
    now();
    HEARD.store(true, Ordering::Relaxed);
    loop {
        if let Event::XinputRawKeyPress(_) | Event::XinputRawButtonPress(_) | Event::XinputRawMotion(_) | Event::XinputRawTouchBegin(_) | Event::XinputRawTouchUpdate(_) = conn.wait_for_event()? {
            now();
        }
        // (a mouse says so a thousand times a second)
        while conn.poll_for_event()?.is_some() {}
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stick_that_trembles_is_nobody() {
        LAST.store(0, Ordering::Relaxed);
        let mut a = Axis::default();
        // (where it lies at first says nothing)
        for v in [300, -200, 900, 0, -1500] {
            a.is(v, 65535);
        }
        assert_eq!(LAST.load(Ordering::Relaxed), 0);
        a.is(30000, 65535);
        assert!(LAST.load(Ordering::Relaxed) > 0);
    }
}
