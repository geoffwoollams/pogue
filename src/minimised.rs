//! The window minimised, on Wayland itself (Pogue is there only without an X server). There a frame waits for the screen to show the
//! one before it, which it never does while minimised, so nothing would go on, not even an order to quit: without the focus frames
//! don't wait.

use std::ffi::{c_char, c_int, c_void};
use std::time::{Duration, Instant};

/// Whether Pogue's window is on Wayland itself, not on its X server.
pub fn wayland() -> bool {
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()))
}

/// How frames are paced.
#[derive(Default)]
pub struct Frames {
    waits: Option<bool>,
    last: Option<Instant>,
}

impl Frames {
    /// At each frame, before it is drawn: they wait for the screen while the window has the focus, else for a moment.
    pub fn focused(&mut self, yes: bool) {
        if self.waits != Some(yes) && wait_for_screen(yes) {
            self.waits = Some(yes);
        }
        if self.waits == Some(false) {
            if let Some(rest) = self.last.and_then(|t| Duration::from_millis(12).checked_sub(t.elapsed())) {
                std::thread::sleep(rest);
            }
        }
        self.last = Some(Instant::now());
    }
}

fn wait_for_screen(yes: bool) -> bool {
    let find = |lib: *mut c_void, name: &std::ffi::CStr| unsafe { libc::dlsym(lib, name.as_ptr() as *const c_char) };
    // (the one that draws here already, or none)
    let lib = unsafe { libc::dlopen(c"libEGL.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD) };
    if lib.is_null() {
        return false;
    }
    let (display, interval) = (find(lib, c"eglGetCurrentDisplay"), find(lib, c"eglSwapInterval"));
    let done = !display.is_null() && !interval.is_null() && unsafe {
        let display: extern "C" fn() -> *mut c_void = std::mem::transmute(display);
        let interval: extern "C" fn(*mut c_void, c_int) -> u32 = std::mem::transmute(interval);
        let d = display();
        !d.is_null() && interval(d, yes as c_int) != 0
    };
    unsafe { libc::dlclose(lib) };
    done
}
