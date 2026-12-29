//! Looking for updates again while Pogue stays open: after every 24 hours, with the time the computer slept counted, but
//! not in the first minutes after it woke up.
use crate::consoles::Console;
use crate::github::Release;
use std::time::Duration;

const EVERY: u64 = 24 * 3600;
/// After a look that failed, and after waking up.
const AGAIN: u64 = 3600;
const SETTLE: u64 = 600;

/// (for tests: a day in a moment)
fn faster() -> f64 {
    if cfg!(debug_assertions) { std::env::var("POGUE_TEST_FASTER").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.0) } else { 1.0 }
}

/// This many seconds, as long as they are here.
pub fn secs(n: u64) -> Duration {
    Duration::from_secs_f64(n as f64 / faster())
}

/// Seconds since the computer started: with the time it slept, and without.
fn clocks() -> (u64, u64) {
    let read = |c| {
        let mut t: libc::timespec = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(c, &mut t) };
        ((t.tv_sec as f64 + t.tv_nsec as f64 / 1e9) * faster()) as u64
    };
    (read(libc::CLOCK_BOOTTIME), read(libc::CLOCK_MONOTONIC))
}

pub struct Daily {
    due: u64,
    slept: u64,
    /// When it was last seen to have woken up (on the clock that stops while it sleeps).
    woke: Option<u64>,
}

impl Daily {
    /// From now on: what is looked for at the start has just been.
    pub fn new() -> Daily {
        Daily::at(clocks())
    }
    fn at((whole, awake): (u64, u64)) -> Daily {
        Daily { due: whole + EVERY, slept: whole - awake.min(whole), woke: None }
    }

    /// Whether it is time. It is asked once: the next time is a day later.
    pub fn is_due(&mut self) -> bool {
        self.is_due_at(clocks())
    }
    fn is_due_at(&mut self, (whole, awake): (u64, u64)) -> bool {
        let slept = whole.saturating_sub(awake);
        // (the two clocks are read one after the other)
        if slept > self.slept + 5 {
            self.slept = slept;
            self.woke = Some(awake);
        }
        if whole < self.due || self.woke.is_some_and(|w| awake < w + SETTLE) {
            return false;
        }
        self.due = whole + EVERY;
        true
    }

    /// The look failed: another one sooner.
    pub fn failed(&mut self) {
        self.due = clocks().0 + AGAIN;
    }

    /// How long nothing needs to be asked.
    pub fn wait(&self) -> Duration {
        secs(self.due.saturating_sub(clocks().0).clamp(30, SETTLE))
    }
}

/// What goes from the window to the process that stays without it, and back: when the next look is due, and what was found.
const HANDED: &str = "POGUE_UPDATES";

pub fn hand_over(d: &Daily, found: &[String]) {
    std::env::set_var(HANDED, format!("{}\n{}", d.due, found.join("\n")));
}

/// What the Pogue this one was before left, if it was one.
pub fn handed_over() -> Option<(Daily, Vec<String>)> {
    let said = std::env::var(HANDED).ok()?;
    std::env::remove_var(HANDED);
    let (due, found) = said.split_once('\n')?;
    let mut d = Daily::new();
    d.due = due.parse::<u64>().ok()?.min(d.due);
    Some((d, found.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()))
}

/// The new versions there are of Pogue and of anything games run on here.
#[derive(Default)]
pub struct Found {
    pub pogue: Option<Release>,
    pub wine: Option<Release>,
    pub android: bool,
    pub consoles: Vec<Console>,
    /// The other runners for Windows games.
    pub runners: Vec<crate::runners::Family>,
}

pub fn pogue_name(r: &Release) -> String {
    format!("Pogue {}", r.tag_name.trim_start_matches('v'))
}
pub fn wine_name(r: &Release) -> String {
    format!("wine-{}", r.tag_name)
}
pub fn console_name(c: Console) -> String {
    t!("What {console} games run on", console = c.name())
}

impl Found {
    pub fn names(&self) -> Vec<String> {
        let mut all: Vec<String> = self.pogue.iter().map(pogue_name).chain(self.wine.iter().map(wine_name)).collect();
        if self.android {
            all.push(t!("What Android games run on").into());
        }
        all.extend(self.consoles.iter().map(|c| console_name(*c)));
        all.extend(self.runners.iter().map(|f| f.name().to_string()));
        all
    }
}

pub fn find(settings: &crate::settings::Settings) -> Result<Found, String> {
    // (PogueDev only looks when it is told to)
    if crate::paths::DEV {
        return Ok(Found::default());
    }
    let mut found = Found::default();
    if crate::selfinstall::can_self_update() {
        found.pogue = crate::selfinstall::check_update()?.filter(|r| settings.skipped_self_version.as_deref() != Some(r.tag_name.as_str()));
    }
    if crate::runtime::custom_dir(settings).is_none() {
        found.wine = Some(crate::github::newest_release(crate::runtime::REPO)?).filter(crate::runtime::outdated);
    }
    found.android = crate::android::installed() && crate::android::outdated().unwrap_or(false);
    found.consoles = Console::ALL.into_iter().filter(|c| c.installed() && c.outdated().unwrap_or(false)).collect();
    found.runners = crate::runners::outdated().unwrap_or_default();
    Ok(found)
}

/// Their names, for the window.
pub fn look() -> Result<Vec<String>, String> {
    // (updates come from the owner's desk then)
    if crate::arcade::is_on() {
        return Ok(Vec::new());
    }
    // (for tests: what is found)
    #[cfg(debug_assertions)]
    if let Ok(f) = std::env::var("POGUE_TEST_UPDATES") {
        return if f == "fail" { Err("no network".into()) } else { Ok(f.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect()) };
    }
    find(&crate::settings::Settings::load()).map(|f| f.names())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_a_day_and_not_right_after_waking() {
        let mut d = Daily::at((1000, 1000));
        assert!(!d.is_due_at((1000 + EVERY - 1, 1000 + EVERY - 1)));
        assert!(d.is_due_at((1000 + EVERY, 1000 + EVERY)) && !d.is_due_at((1001 + EVERY, 1001 + EVERY)));
        // asleep for two days: once it has been up for ten minutes, and once only
        let (whole, awake) = (1000 + 3 * EVERY, 1000 + EVERY + 60);
        assert!(!d.is_due_at((whole, awake)) && !d.is_due_at((whole + SETTLE - 1, awake + SETTLE - 1)));
        assert!(d.is_due_at((whole + SETTLE, awake + SETTLE)) && !d.is_due_at((whole + SETTLE + 9, awake + SETTLE + 9)));
    }
}
