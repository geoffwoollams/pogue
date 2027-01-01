//! Everything Pogue plays games with, downloaded ahead of time so that any game starts at once: wine-pogue (mod.rs starts
//! that one), what old and newer Windows games need (setup.rs), and what the consoles' and Android games run on. Nothing is
//! asked: it starts with Pogue, in the background, and what couldn't be downloaded is tried again at the next start.
//! One card over the library's foot shows how far each of them is (the welcome screen has the same in it), small if the
//! player folds it, and gone once all of it is there. Their updates have the same tiles, in the same card and in Settings; for
//! them it is small until the player opens it, and small again for a moment once they are in place.
use super::fonts::Weight;
use super::notes;
use super::{theme, Gui};
use crate::jobs::{Job, JobState};
use crate::consoles::Console;
use crate::runners::Family;
use crate::{android, setup};
use std::sync::{Arc, Mutex};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke, Vec2};

/// How long the card stays once everything is there.
const STAY: f64 = 7.0;
/// The same for updates, which it only says small.
const STAY_UPDATED: f64 = 3.0;
/// From the last download's end to another try of what failed, in seconds.
const PAUSE: f64 = 5.0;
const TILE: f32 = 116.0;
const LOW_WIDTH: f32 = 172.0;
/// The card at its widest, with room for a tile more when there is another kind of game.
pub(super) const CARD: f32 = 5.0 * 160.0;
/// About how many MB each part of what Windows games need is to download: wine-pogue, and the first setup's two.
const WINE: f32 = 250.0;
const OLD: f32 = 40.0;
const NEW: f32 = 640.0;
const RING: f32 = 27.0;
/// The same where only one fits beside another: lower, so that all of them fit below each other.
const LOW_TILE: f32 = 44.0;
const LOW_RING: f32 = 17.0;

/// The kinds of game there are, as in the library's filter.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    /// wine-pogue, and what old and newer games and Store apps need.
    Windows,
    /// Both the original's and the Xbox 360's.
    Xbox,
    /// All of theirs.
    PlayStation,
    /// Nintendo's own, and what plays the cartridges of both.
    Nintendo,
    Sega,
    Adventures,
    Linux,
    Android,
}

impl Kind {
    const ALL: [Kind; 8] = [Kind::Windows, Kind::Xbox, Kind::PlayStation, Kind::Nintendo, Kind::Sega, Kind::Adventures, Kind::Linux, Kind::Android];

    fn name(self) -> &'static str {
        match self {
            Kind::Windows => t!("Windows games"),
            Kind::Xbox => t!("Xbox games"),
            Kind::PlayStation => t!("PlayStation games"),
            Kind::Nintendo => t!("Nintendo games"),
            Kind::Sega => t!("Sega games"),
            Kind::Adventures => t!("Adventures and Flash"),
            Kind::Linux => t!("Linux games"),
            Kind::Android => t!("Android games"),
        }
    }

    /// Its share of the whole: about how many MB it is to download.
    fn weight(self) -> f32 {
        match self {
            Kind::Windows => WINE + OLD + NEW,
            Kind::Xbox => 13.0,
            Kind::PlayStation => 252.0,
            Kind::Nintendo => 22.0,
            Kind::Sega => 13.0,
            Kind::Adventures => 75.0,
            Kind::Linux => 3.0,
            Kind::Android => 570.0,
        }
    }

    /// The consoles whose games it is for.
    fn consoles(self) -> &'static [Console] {
        match self {
            Kind::Xbox => &[Console::Xbox360, Console::Xbox],
            Kind::PlayStation => &[Console::Psx, Console::Ps2, Console::Ps3, Console::Psp],
            Kind::Nintendo => &[Console::Cartridge, Console::Nds, Console::Nintendo],
            Kind::Sega => &[Console::Cartridge, Console::Dreamcast],
            Kind::Adventures => &[Console::Adventure, Console::Flash],
            Kind::Linux => &[Console::Linux],
            _ => &[],
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Now {
    /// An update is looked for.
    Looking,
    /// There is one, which the player starts.
    Available,
    Waiting,
    /// How far (None: not known yet) and what is being done.
    Busy(Option<f32>, String),
    Done,
    /// All is here but a file only the player can bring, and which.
    Needs(String),
    Failed(String),
    /// It failed, and why: it is tried once more by itself when the rest is through.
    Again(String),
    /// This computer can't run them, and why.
    Never(String),
}

/// How long the card still stays once there is nothing left to do or to answer.
#[derive(Default, Debug)]
struct Stay {
    /// Since when that is so, and nobody did anything in the card.
    since: Option<f64>,
}

impl Stay {
    /// The seconds of `stay` that are left at the time `now` (None: it isn't over). `used`: the player just did something in it.
    fn left(&mut self, stay: f64, now: f64, over: bool, used: bool) -> Option<f64> {
        if !over {
            self.since = None;
            return None;
        }
        if used {
            self.since = Some(now);
        }
        Some((stay - (now - *self.since.get_or_insert(now))).max(0.0))
    }
}

/// Whether nothing is left to do: all of it is there, or can't be here.
fn over(all: &[(Kind, Now)]) -> bool {
    all.iter().all(|(_, n)| matches!(n, Now::Done | Now::Never(_)))
}

#[derive(Default)]
pub(super) struct Available {
    pub wine: Option<crate::github::Release>,
    pub android: bool,
    pub consoles: Vec<Console>,
}

#[derive(Default)]
pub(super) struct Ready {
    /// Tried since Pogue started (or since Try again).
    tried: bool,
    /// Something was missing: the card shows.
    showing: bool,
    small: bool,
    /// What failed was tried once more by itself: from then on the card says so, and offers Try again.
    again: bool,
    /// When that is to begin.
    again_at: Option<f64>,
    /// The same for the wine-pogue everything else waits for.
    pub(super) wine_again: bool,
    wine_again_at: Option<f64>,
    /// The furthest the whole got: it never goes back (a step whose progress isn't known counts as nothing).
    furthest: f32,
    /// How far the newer Windows games' downloads were last said to be: each file's start says nothing.
    modern: Option<f32>,
    stay: Stay,
    setup: Option<usize>,
    /// Each console's.
    pub(super) consoles: [Option<usize>; Console::ALL.len()],
    /// The consoles whose runner was looked for and is there to be downloaded.
    out: Arc<Mutex<Vec<Console>>>,
    pub(super) android: Option<usize>,
    /// Whether there is an Android for this computer, once it was looked up.
    android_out: Arc<Mutex<Option<bool>>>,
    /// Why Android games can't run here, looked up once.
    no_android: Option<Option<String>>,
    /// The card is about updates of what is here already, and what each kind's is: wine-pogue's (the others' are above).
    updating: bool,
    pub(super) wine: Option<usize>,
    /// The other runners' for Windows games.
    pub(super) runners: [Option<usize>; Family::ALL.len()],
    /// The wine-pogue being put in place, for another try.
    pub(super) release: Option<crate::github::Release>,
    /// Updates that wait for the player to start them.
    pub(super) available: Available,
    /// What else comes from other computers here once a new one is ready to play.
    rest: Option<usize>,
    /// Whether a BIOS is here for the PlayStation 2, and when that was looked at.
    bios: Option<(bool, f64)>,
}

impl Ready {
    /// The jobs its card shows, while it is there. (What else comes from others here never has a notice.)
    fn jobs(&self) -> Vec<usize> {
        if !self.showing {
            return self.rest.into_iter().collect();
        }
        [self.setup, self.wine, self.android, self.rest].into_iter().chain(self.consoles).chain(self.runners).flatten().collect()
    }

    /// Its card is there, about updates.
    fn has_updates(&self) -> bool {
        self.showing && self.updating
    }

    /// The card for updates, from its start: small, unless the player has it open.
    fn update_card(&mut self) {
        self.small |= !self.has_updates();
        (self.updating, self.showing, self.furthest, self.stay) = (true, true, 0.0, Stay::default());
        (self.setup, self.android, self.wine, self.consoles, self.runners) = (None, None, None, Default::default(), Default::default());
        (self.again, self.again_at) = (false, None);
    }

    pub(super) fn was_tried(&self) -> bool {
        self.tried
    }

    /// What is missing may be another thing than at the start.
    pub(super) fn look_again(&mut self) {
        self.tried = false;
    }
}

impl Gui {
    /// Start what isn't here yet. Called with every frame: it does something once, when wine-pogue is there.
    pub(super) fn get_ready(&mut self) {
        if std::env::var_os("POGUE_TEST_READY").is_some() {
            if !self.ready.tried && !self.ready.updating && std::env::var("POGUE_TEST_READY").is_ok_and(|v| v.starts_with("update")) {
                self.ready.update_card();
            }
            self.ready.showing = !self.ready.tried;
            return;
        }
        // (a test's screenshot downloads nothing)
        if std::env::var_os("POGUE_TEST_SCREENSHOT").is_some() {
            return;
        }
        if self.pogue_comes_first() {
            return;
        }
        self.again_by_itself();
        self.ready.showing |= self.runtime_job.is_some() && !self.rt.installed();
        let out = std::mem::take(&mut *self.ready.out.lock().unwrap());
        for c in out {
            self.console_get_ready(c);
        }
        let android = self.ready.android_out.lock().unwrap().take();
        if let Some(out) = android {
            self.ready.no_android = None;
            if out {
                self.android_begin();
            }
        }
        if self.ready.tried || self.runtime_job.is_some() || (!self.rt.installed() && self.rt.managed()) {
            return;
        }
        self.ready.tried = true;
        self.first_setup();
        // the owner's desk sends what is missing (and PogueDev has the builds of this computer, or is told to download)
        if crate::arcade::updates::from_desk() || crate::paths::DEV {
            return;
        }
        for c in Console::ALL.into_iter().filter(|c| !c.installed()) {
            if !c.may_not_be_out() {
                self.console_get_ready(c);
                continue;
            }
            // (nothing is shown for one that can't be downloaded yet)
            let (out, wake) = (self.ready.out.clone(), self.wake());
            std::thread::spawn(move || if c.may_be_out() {
                out.lock().unwrap().push(c);
                wake();
            });
        }
        if crate::arch::Arch::HERE == crate::arch::Arch::X86_64 {
            self.android_begin();
        } else if !android::installed() {
            let (out, wake) = (self.ready.android_out.clone(), self.wake());
            std::thread::spawn(move || {
                *out.lock().unwrap() = Some(android::is_out());
                wake();
            });
        }
    }

    /// What didn't download is tried once more, a moment after everything else is through: mostly it was the connection.
    fn again_by_itself(&mut self) {
        let now = self.ctx.input(|i| i.time);
        // (wine-pogue comes first: the rest hasn't begun without it)
        if let Some(at) = self.ready.wine_again_at {
            if now >= at {
                self.ready.wine_again_at = None;
                if !self.rt.installed() && self.runtime_job.is_none() {
                    // (also the others here: one may have been starting itself)
                    self.asked_others = false;
                    self.start_checks(true);
                }
            } else {
                self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(at - now));
            }
        }
        if !self.ready.showing || self.ready.again {
            return;
        }
        // (one the player stopped isn't begun again)
        let stopped = self.ready_jobs().into_iter().filter_map(|id| self.job(Some(id))).any(|j| matches!(j.state, JobState::Failed(_)) && j.stopped());
        if stopped {
            self.ready.again = true;
            return;
        }
        let all = if self.ready.updating { self.updates() } else { self.how_far() };
        let Some(failed) = to_try_again(&all) else {
            self.ready.again_at = None;
            return;
        };
        let at = *self.ready.again_at.get_or_insert(now + PAUSE);
        if now < at {
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(at - now));
            return;
        }
        if self.ready.updating {
            self.update_again(&failed);
        } else {
            self.first_again();
        }
        // (last: an update that begins may start the card again)
        self.ready.again = true;
    }

    /// Try what isn't here yet once more (what is here already isn't downloaded again).
    fn first_again(&mut self) {
        let r = std::mem::take(&mut self.ready);
        self.ready = Ready { no_android: r.no_android, showing: true, small: r.small, furthest: r.furthest, wine_again: r.wine_again, again: true, rest: r.rest, ..Default::default() };
    }

    /// wine-pogue's own first download failed. Whether it is tried once more by itself.
    pub(super) fn wine_failed(&mut self) -> bool {
        if self.ready.wine_again {
            return false;
        }
        self.ready.wine_again = true;
        self.ready.wine_again_at = Some(self.ctx.input(|i| i.time) + PAUSE);
        true
    }

    fn android_begin(&mut self) {
        if !android::installed() && self.no_android().is_none() {
            self.ready.showing = true;
            self.android_get_ready();
            self.ready.android = self.android_job();
        }
    }

    fn console_get_ready(&mut self, c: Console) {
        if !c.installed() {
            self.ready.showing = true;
            self.console_set_up(c);
            self.ready.consoles[c as usize] = self.console_job(c);
        }
    }

    /// An update of what games run on has begun: `set` says whose. The card shows it (the first downloads' card, if that is
    /// there still).
    pub(super) fn show_update(&mut self, set: impl FnOnce(&mut Ready)) {
        let r = &self.ready;
        let going = |id: &Option<usize>| self.job(*id).is_some_and(|j| matches!(j.state, JobState::Queued | JobState::Running));
        let busy = [r.wine, r.android, r.setup].iter().chain(&r.consoles).chain(&r.runners).any(going);
        // (what a new wine-pogue needs is part of its update)
        let setup = r.setup.filter(|id| going(&Some(*id)));
        if !self.ready.showing || self.ready.updating && !busy {
            self.ready.update_card();
            self.ready.setup = setup;
        }
        set(&mut self.ready);
        if self.ready.updating {
            notes::updates_shown(&mut self.banners);
        } else if self.banners.iter().any(|b| b.about == notes::About::update(notes::GAMES_RUN_ON)) {
            // (one fewer waits now)
            self.updates_wait();
        }
    }

    /// The names of the updates that wait for the player.
    pub(super) fn updates_waiting(&self) -> Vec<String> {
        let on = &self.ready.available;
        let mut all: Vec<String> = on.wine.iter().map(crate::daily::wine_name).chain(self.runners.available.iter().map(|f| f.name().to_string())).collect();
        all.extend(on.consoles.iter().map(|c| c.name().to_string()));
        all.extend(on.android.then(|| "Android".to_string()));
        let mut seen = std::collections::HashSet::new();
        all.retain(|n| seen.insert(n.clone()));
        all
    }

    pub(super) fn update_all_waiting(&mut self) {
        Kind::ALL.into_iter().for_each(|k| self.update_kind(k));
    }

    fn update_again(&mut self, kinds: &[Kind]) {
        let failed = |id: Option<usize>| self.job(id).is_some_and(|j| matches!(j.state, JobState::Failed(_)));
        let wine = kinds.contains(&Kind::Windows) && failed(self.ready.wine);
        let android = kinds.contains(&Kind::Android) && failed(self.ready.android);
        let setup = kinds.contains(&Kind::Windows) && self.job(self.ready.setup).is_some_and(|j| setup_failed(j).is_some());
        let runners: Vec<Family> = Family::ALL.into_iter().filter(|f| kinds.contains(&Kind::Windows) && failed(self.ready.runners[*f as usize])).collect();
        let consoles: Vec<Console> = kinds.iter().flat_map(|k| k.consoles()).copied().filter(|c| failed(self.ready.consoles[*c as usize])).collect();
        self.ready.available.android |= android;
        self.ready.available.consoles.extend(consoles);
        self.runners.available.extend(runners);
        if wine {
            self.ready.available.wine = self.ready.release.clone();
        }
        if setup {
            self.first_setup();
        }
        kinds.iter().for_each(|k| self.update_kind(*k));
    }

    /// Start this kind's updates that wait for the player.
    fn update_kind(&mut self, k: Kind) {
        match k {
            Kind::Windows => {
                if let Some(rel) = self.ready.available.wine.clone() {
                    self.update_runner_in_background(rel);
                }
                self.runners.available.clone().into_iter().for_each(|f| self.runner_set_up(f));
            }
            Kind::Android => if self.ready.available.android { self.android_update() },
            _ => {
                let on = &self.ready.available.consoles;
                let all: Vec<Console> = k.consoles().iter().copied().filter(|c| on.contains(c)).collect();
                all.into_iter().for_each(|c| self.console_set_up(c));
            }
        }
    }

    /// The first setup's job, started by first_setup.
    pub(super) fn ready_setup(&mut self, job: usize) {
        self.ready.setup = Some(job);
        // (after a wine-pogue update it only fetches what is new: a notice says so, unless the card is there)
        self.ready.showing |= !self.state.first_setup_done;
    }

    /// A game is waiting for one of the downloads: the card is opened again.
    pub(super) fn show_ready(&mut self) {
        self.ready.small = false;
    }

    /// The jobs the card shows: they have no notice of their own.
    pub(super) fn ready_jobs(&self) -> Vec<usize> {
        self.ready.jobs()
    }

    /// The first downloads are through, and others here are asked for what else there is: the card says how far that is.
    pub(super) fn ready_rest(&mut self, job: usize) {
        self.ready.rest = Some(job);
    }

    /// What it does and how far it is while it goes on, and whether it was asked to stop.
    fn rest(&self) -> Option<(String, Option<f32>, bool)> {
        if std::env::var("POGUE_TEST_READY").is_ok_and(|v| v == "rest") {
            return Some((t!("Getting from another computer: {what}", what = "DOSBox-X"), Some(0.42), false));
        }
        self.job(self.ready.rest).filter(|j| j.state == JobState::Running).map(|j| (j.step.clone(), j.progress, j.stopped()))
    }

    /// The card is gone already when somebody here turns out to have something: it comes again.
    pub(super) fn show_rest(&mut self) {
        if !self.ready.showing && self.rest().is_some_and(|(_, far, _)| far.is_some()) {
            (self.ready.showing, self.ready.updating, self.ready.stay) = (true, false, Stay::default());
        }
    }

    fn no_android(&mut self) -> Option<String> {
        self.ready.no_android.get_or_insert_with(android::unsupported).clone()
    }

    pub(super) fn job(&self, id: Option<usize>) -> Option<&Job> {
        id.and_then(|id| self.jobs.list.iter().find(|j| j.id == id))
    }

    /// What is here, and its updates.
    fn updates(&mut self) -> Vec<(Kind, Now)> {
        // for a test's screenshot
        if let Ok(show) = std::env::var("POGUE_TEST_READY") {
            let no = || Now::Failed("no connection".into());
            let busy = |p: f32| Now::Busy(Some(p), String::new());
            let [windows, playstation, sega, android, rest] = match show.as_str() {
                "update-looking" => std::array::from_fn(|_| Now::Looking),
                "update-asks" => [Now::Available, Now::Done, Now::Available, Now::Done, Now::Done],
                "update-done" => std::array::from_fn(|_| Now::Done),
                "update-failed" => [Now::Done, Now::Done, no(), no(), Now::Done],
                _ => [busy(0.63), busy(0.28), Now::Waiting, no(), Now::Done],
            };
            return Kind::ALL.into_iter().filter(|k| show != "update-failed" || *k != Kind::Linux).map(|k| (k, match k {
                Kind::Windows => windows.clone(),
                Kind::PlayStation => playstation.clone(),
                Kind::Sega => sega.clone(),
                Kind::Android => android.clone(),
                _ => rest.clone(),
            })).collect();
        }
        let looking = self.looked_for_updates() == Some(false);
        let idle = |available: bool| if available { Now::Available } else if looking { Now::Looking } else { Now::Done };
        let job = |id: Option<usize>| self.job(id).map(|j| match &j.state {
            JobState::Queued => Now::Waiting,
            JobState::Running => Now::Busy(j.progress, j.step.clone()),
            JobState::Done(_) => Now::Done,
            JobState::Failed(e) => Now::Failed(e.clone()),
        });
        let (r, on) = (&self.ready, &self.ready.available);
        let mut all = Vec::new();
        for k in Kind::ALL {
            let now = match k {
                Kind::Windows if self.rt.installed() => {
                    let asks = on.wine.is_some() || !self.runners.available.is_empty();
                    let setup = self.job(r.setup).and_then(setup_failed).map(Now::Failed).or_else(|| job(r.setup));
                    let mut parts: Vec<_> = job(r.wine).map(|n| (WINE, n)).into_iter().chain(setup.map(|n| (OLD + NEW, n))).collect();
                    parts.extend(Family::ALL.into_iter().filter_map(|f| Some((f.size() as f32 / 1e6, job(r.runners[f as usize])?))));
                    match together(parts) {
                        Now::Done => idle(asks),
                        Now::Failed(_) if asks => Now::Available,
                        n => n,
                    }
                }
                Kind::Android if super::android_here(&self.ctx) => job(r.android).filter(|_| !on.android).unwrap_or_else(|| idle(on.android)),
                Kind::Windows | Kind::Android => continue,
                _ => {
                    let here: Vec<Console> = k.consoles().iter().copied().filter(|c| super::console_here(&self.ctx, *c)).collect();
                    if here.is_empty() {
                        continue;
                    }
                    // (how far goes by those that have an update)
                    let parts: Vec<_> = here.iter().filter_map(|c| Some((c.runner().parts().iter().map(|p| p.size as f32).sum(), job(r.consoles[*c as usize])?))).collect();
                    let asks = here.iter().any(|c| on.consoles.contains(c));
                    match parts.is_empty() {
                        true => idle(asks),
                        false => match together(parts) {
                            Now::Done => idle(asks),
                            n => n,
                        },
                    }
                }
            };
            all.push((k, now));
        }
        all
    }

    /// Whether this kind has an update in the card.
    fn has_update(&self, k: Kind) -> bool {
        match k {
            Kind::Windows => self.ready.wine.is_some() || self.ready.setup.is_some() || self.ready.runners.iter().any(Option::is_some),
            Kind::Android => self.ready.android.is_some(),
            _ => k.consoles().iter().any(|c| self.ready.consoles[*c as usize].is_some()),
        }
    }

    /// What a tile says once nothing is left to do for it, or when that failed.
    fn word(&self, k: Kind, now: &Now) -> &'static str {
        if matches!(now, Now::Failed(_)) {
            // (wine-pogue is there, and what isn't is only some of what it can use)
            if k == Kind::Windows && self.ready.showing && !self.ready.updating && self.rt.installed() {
                return t!("Not complete");
            }
            return if self.ready.showing && !self.ready.updating { t!("Not downloaded") } else { t!("Not updated") };
        }
        if self.ready.showing && !self.ready.updating {
            t!("Ready")
        } else if self.has_update(k) {
            t!("Updated")
        } else if self.looked_for_updates().is_some() && !(k == Kind::Windows && crate::runtime::custom_dir(&self.settings).is_some()) || std::env::var_os("POGUE_TEST_READY").is_some() {
            t!("Newest")
        } else {
            t!("Ready")
        }
    }

    /// The tiles in Settings, Updates.
    pub(super) fn updates_inline(&mut self, ui: &mut egui::Ui) {
        let first = self.ready.showing && !self.ready.updating;
        let all = if first { self.how_far() } else { self.updates() };
        let all = self.not_final(all);
        let text = ui.visuals().text_color();
        ui.scope(|ui| self.ready_tiles(ui, &all, text));
    }

    fn how_far(&mut self) -> Vec<(Kind, Now)> {
        // for a test's screenshot: busy, failed or done
        if let Ok(show) = std::env::var("POGUE_TEST_READY") {
            let busy = |p: f32| Now::Busy(Some(p), String::new());
            let more = |n: Now| std::iter::repeat_n(n, 4);
            let [windows, xbox, playstation, android, rest] = match show.as_str() {
                "done" | "rest" => [Now::Done, Now::Done, Now::Done, Now::Never(String::new()), Now::Done],
                "bios" => [Now::Done, Now::Done, Now::Needs(needs_bios()), Now::Done, Now::Done],
                "again" => [busy(0.63), Now::Done, Now::Failed("no connection".into()), busy(0.42), Now::Done],
                "failed" => [Now::Failed(String::new()), Now::Done, Now::Needs(needs_bios()), Now::Failed(String::new()), Now::Done],
                _ => [busy(0.63), Now::Done, Now::Waiting, busy(0.42), busy(0.2)],
            };
            return Kind::ALL.into_iter().zip([windows, xbox, playstation].into_iter().chain(more(rest)).chain([android])).collect();
        }
        let no_android = self.no_android();
        let of = |j: Option<&Job>, here: bool| match j.map(|j| (&j.state, j)) {
            Some((JobState::Running, j)) => Now::Busy(j.progress, j.step.clone()),
            Some((JobState::Failed(e), _)) => Now::Failed(e.clone()),
            // (its update, begun beside the first downloads)
            Some((JobState::Queued, _)) => Now::Waiting,
            _ if here => Now::Done,
            _ => Now::Waiting,
        };
        let ctx = self.ctx.clone();
        let here = |c: Console| super::console_here(&ctx, c);
        let android_here = super::android_here(&ctx);
        let no_bios = here(Console::Ps2) && !self.has_bios();
        let setup = self.job(self.ready.setup);
        let part = |p: setup::Part| match setup {
            _ if self.setup_done() => Now::Done,
            Some(j) => match j.state {
                JobState::Running if j.stage == p as usize => Now::Busy(j.progress, j.step.clone()),
                JobState::Queued => Now::Waiting,
                JobState::Running if j.stage < p as usize => Now::Waiting,
                JobState::Failed(_) if j.stage > p as usize => Now::Done,
                JobState::Failed(ref e) => Now::Failed(e.clone()),
                _ => j.warnings.iter().find(|w| *w == p.failed()).map_or(Now::Done, |w| Now::Failed(w.clone())),
            },
            None => Now::Waiting,
        };
        let mut modern = part(setup::Part::Modern);
        if let Now::Busy(far, _) = &mut modern {
            *far = far.or(self.ready.modern);
        }
        let wine = of(self.job(self.runtime_job.as_ref().map(|(id, _)| *id)), self.rt.installed());
        let mut windows = vec![(WINE, wine), (OLD, part(setup::Part::Retro)), (NEW, modern.clone())];
        windows.extend([(WINE, self.ready.wine)].into_iter().chain(Family::ALL.into_iter().map(|f| (f.size() as f32 / 1e6, self.ready.runners[f as usize])))
            .filter_map(|(size, id)| Some((size, of(Some(self.job(id)?), true)))));
        let windows = together(windows);
        let there = |c: &Console| !c.may_not_be_out() || here(*c) || c.unsupported().is_some() || self.ready.consoles[*c as usize].is_some();
        let consoles = |k: Kind| together(k.consoles().iter().filter(|c| there(c)).map(|c| {
            let now = c.unsupported().map_or_else(|| of(self.job(self.ready.consoles[*c as usize]), here(*c)), Now::Never);
            (c.runner().parts().iter().map(|p| p.size as f32).sum(), now)
        }).collect());
        let mut playstation = consoles(Kind::PlayStation);
        if playstation == Now::Done && no_bios {
            playstation = Now::Needs(needs_bios());
        }
        // (nothing is shown for consoles whose games can't be played yet)
        let some = |k: Kind| k.consoles().is_empty() || k.consoles().iter().any(there);
        let mut all = vec![
            (Kind::Windows, windows),
            (Kind::Xbox, consoles(Kind::Xbox)),
            (Kind::PlayStation, playstation),
            (Kind::Nintendo, consoles(Kind::Nintendo)),
            (Kind::Sega, consoles(Kind::Sega)),
            (Kind::Adventures, consoles(Kind::Adventures)),
            (Kind::Linux, consoles(Kind::Linux)),
            (Kind::Android, match no_android {
                Some(why) if !android_here => Now::Never(why),
                _ => of(self.job(self.ready.android), android_here),
            }),
        ];
        all.retain(|(k, _)| some(*k));
        if let Now::Busy(far, _) = modern {
            self.ready.modern = far;
        }
        all
    }

    /// What failed is shown as waiting while it is still to be tried again.
    fn not_final(&self, all: Vec<(Kind, Now)>) -> Vec<(Kind, Now)> {
        let test = std::env::var("POGUE_TEST_READY").is_ok_and(|v| v != "again");
        if !self.ready.showing || self.ready.again || test {
            return all;
        }
        all.into_iter().map(|(k, n)| (k, match n {
            Now::Failed(why) => Now::Again(why),
            n => n,
        })).collect()
    }

    /// The card is there, about updates.
    pub(super) fn updates_card(&self) -> bool {
        self.ready.has_updates()
    }

    pub(super) fn ready_shows(&self) -> bool {
        self.ready.showing
    }

    /// The card over the library's foot.
    pub(super) fn ready_card(&mut self, ui: &mut egui::Ui) {
        if !self.ready.showing {
            return;
        }
        let updating = self.ready.updating;
        let all = if updating { self.updates() } else { self.how_far() };
        let all = self.not_final(all);
        // (still looking: more may come)
        let busy = all.iter().any(|(_, n)| matches!(n, Now::Waiting | Now::Busy(..) | Now::Again(_) | Now::Looking));
        let asks = all.iter().any(|(_, n)| *n == Now::Available);
        let failed = all.iter().any(|(_, n)| matches!(n, Now::Failed(_)));
        // (what is missing is said once: the card then stays until it is closed)
        let needs = all.iter().any(|(_, n)| matches!(n, Now::Needs(_)));
        // (nothing runs any more, and something is missing: seen even if the card was folded)
        let rest = self.rest();
        let going = busy || rest.is_some();
        let updated = updating && !going && over(&all);
        self.ready.small |= updated;
        let small = self.ready.small && (going || updated);
        // (of the updates only those there are)
        let counted: Vec<_> = all.iter().filter(|(k, n)| !updating || self.has_update(*k) || matches!(n, Now::Waiting | Now::Busy(..) | Now::Again(_))).cloned().collect();
        self.ready.furthest = self.ready.furthest.max(whole(&counted));
        // (never at the end before all of it is)
        let whole = match &rest {
            _ if busy => self.ready.furthest.min(0.99),
            Some((_, far, _)) => far.unwrap_or(0.0).min(0.99),
            None => self.ready.furthest,
        };
        let (fill, edge, text) = theme::banner(ui, if failed && !busy { super::Level::Warning } else { super::Level::Info });
        let fold = |ui: &mut egui::Ui, label: &str, hover: &str| ui.add(egui::Button::new(label).min_size(theme::BAR_ICON)).on_hover_text(hover).clicked();
        if small {
            ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                let r = egui::Frame::default().fill(fill).stroke(Stroke::new(1.0, edge)).corner_radius(18.0).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
                    ui.set_max_width(220.0);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::hover());
                        ring(ui, r.center(), 9.0, 3.0, Some(if updated { 1.0 } else { whole }), text);
                        let percent = (whole * 100.0) as u32;
                        let word = if updated { t!("Updates Complete").to_string() } else if updating { t!("Downloading Updates: {percent}%", percent) } else { t!("Downloading: {percent}%", percent) };
                        ui.label(RichText::new(word).color(text));
                    });
                }).response;
                if !updated && r.interact(egui::Sense::click()).on_hover_text(t!("Show the downloads")).clicked() {
                    self.ready.small = false;
                }
            });
            // (counted from the start again when more begins)
            if let Some(left) = self.ready.stay.left(STAY_UPDATED, ui.input(|i| i.time), updated, false) {
                self.gone_in(left);
            }
            return;
        }
        let (mut close, mut again, mut elsewhere, mut stop) = (false, false, false, false);
        let card = egui::Frame::default().fill(fill).stroke(Stroke::new(1.0, edge)).corner_radius(12.0).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if going {
                        close = fold(ui, "–", t!("Make this smaller: it goes on in the background"));
                        // (what comes besides says so itself)
                        if busy {
                            ui.label(RichText::new(format!("{}%", (whole * 100.0) as u32)).title().size(super::theme::TITLE).color(text));
                        }
                    } else {
                        close = super::close_button(ui, t!("Dismiss")).clicked();
                        again = failed && ui.button(t!("Try again")).clicked();
                        elsewhere = failed && !updating && self.arcade.is_none() && ui.button(t!("Get it from another computer…")).clicked();
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let title = if updating && busy { t!("Updating what your games run on") } else if updating && failed { t!("Some updates didn't finish") } else if updating && asks { t!("Update available") } else if updating { t!("The updates are in place") } else if busy { t!("Getting Pogue ready for every kind of game") } else if failed { t!("Some downloads didn't finish") } else { t!("Everything is ready to play") };
                        ui.add(egui::Label::new(RichText::new(title).title().size(super::theme::SUBTITLE).color(text)).wrap().selectable(false));
                    });
                });
            });
            if busy || failed || needs {
                let about = if updating && busy { t!("You can play and add games meanwhile.") } else if updating { t!("Your games keep running on the versions that were there before.") } else if needs && !busy && !failed { t!("PlayStation 2 games also need a file from you, their BIOS: choose PlayStation games below to add it.") } else if busy { t!("You can play and add games meanwhile. This is done once.") } else { t!("Pogue also tries again the next time it starts.") };
                ui.add(egui::Label::new(RichText::new(about).color(text.gamma_multiply(0.8))).wrap().selectable(false));
            }
            ui.add_space(8.0);
            self.ready_tiles(ui, &all, text);
            if let Some((step, far, stopped)) = &rest {
                ui.add_space(8.0);
                stop = going_on(ui, step, *far, *stopped);
            }
        }).response.rect;
        let reading = self.output_job.is_some_and(|id| self.ready_jobs().contains(&id));
        let left = self.ready.stay.left(STAY, ui.input(|i| i.time), over(&all) && rest.is_none(), reading || used(ui, card));
        if let Some(left) = left {
            self.gone_in(left);
        }
        if stop {
            self.ready.rest.iter().for_each(|id| self.jobs.cancel(*id));
        }
        if elsewhere {
            self.open_family();
        } else if again && updating {
            let failed: Vec<Kind> = all.iter().filter(|(_, n)| matches!(n, Now::Failed(_))).map(|(k, _)| *k).collect();
            // (all of them are asked for first: the first to begin starts the card again)
            self.update_again(&failed);
            self.ready.again = true;
        } else if again {
            self.first_again();
            (self.ready.small, self.ready.furthest) = (false, 0.0);
        } else if close && going {
            self.ready.small = true;
        } else if close {
            self.gone_in(0.0);
        }
        ui.add_space(6.0);
    }

    /// The card goes away in this many seconds.
    fn gone_in(&mut self, left: f64) {
        if left > 0.0 {
            self.ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
            return;
        }
        self.ready.showing = false;
        self.ready.tried |= std::env::var_os("POGUE_TEST_READY").is_some();
    }

    /// The same without the card, in the welcome screen and the first start's popup.
    pub(super) fn ready_inline(&mut self, ui: &mut egui::Ui) {
        if !self.ready.showing {
            return;
        }
        let all = self.how_far();
        let all = self.not_final(all);
        ui.add_space(6.0);
        let text = ui.visuals().text_color();
        self.ready_tiles(ui, &all, text);
    }

    /// What a first start gets from another computer, below that.
    pub(super) fn coming_inline(&mut self, ui: &mut egui::Ui) {
        let ids = self.overlay_jobs();
        let Some(j) = self.jobs.list.iter().find(|j| ids.contains(&j.id) && j.cancel.is_some() && j.state == JobState::Running) else { return };
        ui.add_space(8.0);
        if going_on(ui, &j.step, j.progress, j.stopped()) {
            self.jobs.cancel(j.id);
        }
    }

    fn ready_tiles(&mut self, ui: &mut egui::Ui, all: &[(Kind, Now)], text: Color32) {
        let gap = 6.0;
        // (in a low window lines instead, or they reach over the top of it)
        let short = ui.ctx().screen_rect().height() < 700.0;
        let least = if short { LOW_WIDTH } else { TILE * 0.86 };
        let columns = columns((((ui.available_width() + gap) / (least + gap)) as usize).min(5), all.len()); // (more, and names are cut off)
        let width = (ui.available_width() - gap * (columns - 1) as f32) / columns as f32;
        ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
        let (mut output, mut ask, mut update) = (None, false, None);
        for row in all.chunks(columns) {
            ui.horizontal(|ui| {
                // (a shorter row stands in the middle under the others)
                ui.add_space((columns - row.len()) as f32 * (width + gap) / 2.0);
                for (k, n) in row {
                    if tile(ui, *k, n, self.word(*k, n), width, short || columns == 1, text).clicked() {
                        output = match k {
                            _ if *n == Now::Available => {
                                update = Some(*k);
                                None
                            }
                            Kind::Windows if self.ready.updating => {
                                let jobs = || [self.ready.wine, self.ready.setup].into_iter().chain(self.ready.runners).flatten();
                                jobs().find(|id| self.job(Some(*id)).is_some_and(|j| !matches!(j.state, JobState::Done(_)))).or(jobs().next())
                            }
                            // (wine-pogue comes first, the rest once it is there)
                            Kind::Windows => self.runtime_job.as_ref().map(|(id, _)| *id).or(self.ready.setup),
                            // (asked for once nothing is left to download)
                            Kind::PlayStation if matches!(n, Now::Needs(_)) => {
                                ask = true;
                                None
                            }
                            Kind::Xbox | Kind::PlayStation | Kind::Nintendo | Kind::Sega | Kind::Adventures | Kind::Linux => {
                                let jobs = || k.consoles().iter().filter_map(|c| self.ready.consoles[*c as usize]);
                                // (the one that has something to say)
                                jobs().find(|id| self.job(Some(*id)).is_some_and(|j| !matches!(j.state, JobState::Done(_)))).or(jobs().last())
                            }
                            Kind::Android => self.ready.android,
                        };
                    }
                }
            });
        }
        if ask {
            self.ask_bios(None);
        }
        if let Some(k) = update {
            self.update_kind(k);
        }
        if output.is_some() && self.job(output).is_some() {
            self.output_job = output;
        }
    }

    /// (looked at once a second: the card is drawn far more often)
    fn has_bios(&mut self) -> bool {
        let now = self.ctx.input(|i| i.time);
        if self.ready.bios.is_none_or(|(_, at)| now - at > 1.0) {
            self.ready.bios = Some((!crate::ps2::all_bios().is_empty(), now));
        }
        self.ready.bios.is_some_and(|b| b.0)
    }

    /// Whether the first setup has gone through for this wine-pogue version.
    pub(super) fn setup_done(&self) -> bool {
        // (the tag is a file; without one wine would be started to ask, which rt_version has done)
        self.state.first_setup_done && self.state.first_setup_for.is_some()
            && self.state.first_setup_for == self.rt.installed_tag().or_else(|| self.rt_version.clone())
    }
}

/// What comes from another computer: which, how far it is, and Stop. Whether that was pressed.
pub(super) fn going_on(ui: &mut egui::Ui, step: &str, far: Option<f32>, stopped: bool) -> bool {
    ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let stop = ui.add_enabled(!stopped, egui::Button::new(t!("Stop"))).clicked();
        if let Some(f) = far {
            ui.label(format!("{}%", (f * 100.0) as u32));
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(step).truncate().selectable(false)));
        stop
    }).inner).inner
}

/// Whether the player does something in the card at `rect`: the pointer moves, turns or presses there, or the keyboard or a
/// controller goes through it. (A pointer left lying there does nothing.)
fn used(ui: &egui::Ui, rect: Rect) -> bool {
    let ctx = ui.ctx();
    let focused = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).is_some_and(|r| rect.intersects(r.rect));
    let (at, moves, keys) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.delta() != Vec2::ZERO || i.pointer.any_down() || i.smooth_scroll_delta != Vec2::ZERO,
                                           i.events.iter().any(|e| matches!(e, egui::Event::Key { .. }))));
    moves && at.is_some_and(|p| rect.contains(p)) || keys && focused
}

/// Why the first setup's job didn't get all of what Windows games need, if so.
fn setup_failed(j: &Job) -> Option<String> {
    match &j.state {
        JobState::Failed(e) => Some(e.clone()),
        JobState::Done(_) => j.warnings.iter().find(|w| [setup::Part::Retro, setup::Part::Modern].iter().any(|p| **w == p.failed())).cloned(),
        _ => None,
    }
}

/// The kinds that failed, once nothing is under way any more.
fn to_try_again(all: &[(Kind, Now)]) -> Option<Vec<Kind>> {
    if all.iter().any(|(_, n)| matches!(n, Now::Waiting | Now::Busy(..))) {
        return None;
    }
    let failed: Vec<Kind> = all.iter().filter(|(_, n)| matches!(n, Now::Failed(_))).map(|(k, _)| *k).collect();
    (!failed.is_empty()).then_some(failed)
}

/// How many tiles go in a row where `room` fit: as many in each row as can be, not one left over by itself.
fn columns(room: usize, all: usize) -> usize {
    // (nothing here yet: no tiles)
    let all = all.max(1);
    all.div_ceil(all.div_ceil(room.clamp(1, all)))
}

fn needs_bios() -> String {
    t!("PlayStation 2 games need the BIOS of a PlayStation 2. Click to add yours.").into()
}

/// What is going on with several that share a tile, each with how much it is to download.
fn together(mut parts: Vec<(f32, Now)>) -> Now {
    // (one that this computer can't run says so only when it is the only one)
    if parts.iter().any(|(_, n)| !matches!(n, Now::Never(_))) {
        parts.retain(|(_, n)| !matches!(n, Now::Never(_)));
    }
    let far = parts.iter().map(|(size, n)| size * match n {
        Now::Done => 1.0,
        Now::Busy(p, _) => p.unwrap_or(0.0),
        _ => 0.0,
    }).sum::<f32>() / parts.iter().map(|p| p.0).sum::<f32>().max(1.0);
    let parts: Vec<Now> = parts.into_iter().map(|p| p.1).collect();
    let busy = parts.iter().find(|n| matches!(n, Now::Busy(..)));
    match busy {
        Some(Now::Busy(p, step)) => Now::Busy(p.map(|_| far).or((far > 0.0).then_some(far)), step.clone()),
        _ if parts.contains(&Now::Waiting) => Now::Waiting,
        _ => parts.into_iter().find(|n| *n != Now::Done).unwrap_or(Now::Done),
    }
}

/// All of it as one, by how much there is to download of each.
fn whole(all: &[(Kind, Now)]) -> f32 {
    let (mut got, mut of) = (0.0, 0.0);
    for (k, n) in all {
        if matches!(n, Now::Never(_)) {
            continue;
        }
        of += k.weight();
        got += k.weight() * match n {
            Now::Done | Now::Needs(_) => 1.0,
            Now::Busy(p, _) => p.unwrap_or(0.0),
            _ => 0.0,
        };
    }
    if of > 0.0 { got / of } else { 1.0 }
}

/// One kind of game: its picture in a ring that fills, its name, and what is going on.
/// `word`: what it says when nothing is left to do, or when it failed. `low`: beside each other instead of below.
fn tile(ui: &mut egui::Ui, kind: Kind, now: &Now, word: &str, width: f32, low: bool, text: Color32) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(width, if low { LOW_TILE } else { TILE }), egui::Sense::click());
    let p = ui.painter_at(rect);
    let strength = if matches!(now, Now::Waiting | Now::Again(_) | Now::Never(_) | Now::Looking) { 0.5 } else { 1.0 };
    p.rect_filled(rect, 10.0, text.gamma_multiply(if r.hovered() { 0.14 } else { 0.07 }));
    let size = if low { LOW_RING } else { RING };
    let c = if low { egui::pos2(rect.left() + 6.0 + size, rect.center().y) } else { egui::pos2(rect.center().x, rect.top() + 12.0 + size) };
    let colour = match now {
        Now::Done => theme::ok(ui),
        Now::Failed(_) => theme::red(ui),
        Now::Needs(_) => theme::warn(ui),
        _ => theme::accent(ui),
    };
    // (full once it is done, filling the last of the way rather than jumping there)
    let far = match now { Now::Looking => None, Now::Done => Some(1.0), Now::Busy(p, _) => *p, Now::Failed(_) | Now::Needs(_) => Some(1.0), _ => Some(0.0) };
    let shown = far.map(|f| ui.ctx().animate_value_with_time(ui.id().with(("ready", kind.name())), f, 0.4));
    ring(ui, c, size, if low { 3.0 } else { 4.0 }, shown, colour);
    picture(&p, kind, c, size / RING, text.gamma_multiply(strength));
    if *now == Now::Done {
        let (b, k) = (c + Vec2::splat(size * 0.75), if low { 0.7 } else { 1.0 });
        p.circle_filled(b, 9.0 * k, colour);
        let dark = if ui.visuals().dark_mode { Color32::from_gray(20) } else { Color32::WHITE };
        p.line([(-4.0, 0.0), (-1.0, 3.2), (4.2, -3.2)].map(|(x, y)| b + k * egui::vec2(x, y)).to_vec(), Stroke::new(2.0 * k, dark));
    }
    let ring_size = size;
    let line = |y: f32, s: &str, size: f32, color: Color32, family: egui::FontFamily| {
        let left = if low { 2.0 * ring_size + 16.0 } else { 6.0 };
        let room = width - left - 5.0;
        let fit = |size: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), egui::FontId::new(size, family.clone()), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(room);
            ui.fonts(|f| f.layout_job(job))
        };
        // a long name in some languages: smaller first, cut only if that isn't enough
        let whole = ui.fonts(|f| f.layout_no_wrap(s.to_string(), egui::FontId::new(size, family.clone()), color)).size().x;
        let g = fit((size * (room * 0.98 / whole).min(1.0)).max(10.0).min(size));
        p.galley(egui::pos2(if low { rect.left() + left } else { rect.center().x - g.size().x / 2.0 }, rect.top() + y), g, color);
    };
    let status = match now {
        Now::Waiting | Now::Again(_) => t!("Waiting").to_string(),
        Now::Busy(Some(f), _) => format!("{}%", (f * 100.0) as u32),
        Now::Busy(None, _) => t!("Working…").to_string(),
        Now::Looking => t!("Checking…").to_string(),
        Now::Available => t!("Update available").to_string(),
        Now::Done | Now::Failed(_) => word.to_string(),
        Now::Needs(_) => t!("Needs a file from you").to_string(),
        Now::Never(_) => t!("Not on this computer").to_string(),
    };
    line(if low { 6.0 } else { 76.0 }, kind.name(), 13.5, text.gamma_multiply(strength.max(0.75)), super::fonts::title_family());
    line(if low { 24.0 } else { 95.0 }, &status, 12.0, text.gamma_multiply(0.75), egui::FontFamily::Proportional);
    let hover = match now {
        Now::Busy(_, step) => step.as_str(),
        Now::Available => t!("Click to update"),
        Now::Failed(why) | Now::Again(why) if super::notes::is_offline(why) => super::notes::offline(),
        Now::Failed(why) | Now::Again(why) | Now::Never(why) | Now::Needs(why) => why.as_str(),
        _ => "",
    };
    if hover.is_empty() { r } else { r.on_hover_text(hover) }
}

/// A ring filled clockwise from the top; `far` None: an arc going round.
fn ring(ui: &egui::Ui, c: Pos2, radius: f32, thick: f32, far: Option<f32>, colour: Color32) {
    use std::f32::consts::TAU;
    let p = ui.painter();
    p.circle_stroke(c, radius, Stroke::new(thick, colour.gamma_multiply(0.22)));
    let (from, len) = match far {
        Some(f) => (0.0, f.clamp(0.0, 1.0)),
        None => {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
            ((ui.input(|i| i.time) * 0.8).fract() as f32, 0.25)
        }
    };
    if len <= 0.0 {
        return;
    }
    let steps = (len * 64.0).ceil().max(2.0) as usize;
    let at = |i: usize| {
        let a = (from + len * i as f32 / steps as f32 - 0.25) * TAU;
        // (clockwise in every language)
        c + radius * egui::vec2(if super::mirror::on() { -a.cos() } else { a.cos() }, a.sin())
    };
    p.add(egui::Shape::line((0..=steps).map(at).collect(), Stroke::new(thick, colour)));
}

/// What stands for each kind of game, about 24 points across (times `k`).
fn picture(p: &egui::Painter, kind: Kind, c: Pos2, k: f32, colour: Color32) {
    let at = |x: f32, y: f32| c + k * egui::vec2(x, y);
    let block = |x0: f32, y0: f32, x1: f32, y1: f32, round: f32| { p.rect_filled(Rect::from_min_max(at(x0, y0), at(x1, y1)), round * k, colour); };
    let line = |a: Pos2, b: Pos2, w: f32| { p.line_segment([a, b], Stroke::new(w * k, colour)); };
    let clear = |r: Rect, round: f32| { p.rect_filled(r, round, Color32::from_black_alpha(120)); };
    match kind {
        // a window with a title bar
        Kind::Windows => {
            block(-12.0, -10.0, 12.0, 10.0, 2.5);
            clear(Rect::from_min_max(at(-10.0, -5.0), at(10.0, 8.0)), 1.0);
            for x in [3.0, 6.0, 9.0] {
                p.circle_filled(at(x, -7.5), 1.0 * k, Color32::from_black_alpha(150));
            }
        }
        // a disc
        Kind::Xbox => {
            p.circle_filled(c, 11.0 * k, colour);
            p.circle_stroke(c, 6.0 * k, Stroke::new(1.0_f32, Color32::from_black_alpha(90)));
            p.circle_filled(c, 3.0 * k, Color32::from_black_alpha(140));
        }
        // a controller with two sticks
        Kind::PlayStation => {
            // (one outline from the left grip over the top to the right one, in strips from top to bottom: nothing overlaps)
            let edge = [(-8.0, 0.0, 8.5), (-6.5, 0.0, 10.5), (-3.0, 0.0, 12.0), (4.0, 0.0, 13.0), (4.0, 5.5, 13.0), (7.0, 8.0, 12.8), (9.0, 9.2, 11.8)];
            let mut mesh = egui::Mesh::default();
            for side in [-1.0, 1.0] {
                for (n, (y, inner, outer)) in edge.into_iter().enumerate() {
                    let v = mesh.vertices.len() as u32;
                    mesh.colored_vertex(at(side * inner, y), colour);
                    mesh.colored_vertex(at(side * outer, y), colour);
                    if n > 0 {
                        mesh.add_triangle(v - 2, v - 1, v);
                        mesh.add_triangle(v - 1, v + 1, v);
                    }
                }
            }
            p.add(egui::Shape::mesh(mesh));
            // (a mesh has hard edges: a thin line along them makes them smooth)
            let half = |side: f32| edge.into_iter().map(move |(y, _, outer)| (side * outer, y)).chain(edge.into_iter().rev().filter(|e| e.1 > 0.0).map(move |(y, inner, _)| (side * inner, y)));
            let around = half(-1.0).chain(half(1.0).collect::<Vec<_>>().into_iter().rev()).map(|(x, y)| at(x, y)).collect();
            p.add(egui::Shape::closed_line(around, Stroke::new(1.0 * k, colour)));
            for x in [-6.0, 6.0] {
                p.circle_filled(at(x, -1.0), 2.8 * k, Color32::from_black_alpha(140));
            }
        }
        // the cross on its controllers, and two buttons
        Kind::Nintendo => {
            block(-13.0, -3.0, 1.0, 3.0, 1.0);
            block(-9.0, -7.0, -3.0, 7.0, 1.0);
            p.circle_filled(at(5.0, 3.5), 2.9 * k, colour);
            p.circle_filled(at(10.8, -1.5), 2.9 * k, colour);
        }
        // a cartridge
        Kind::Sega => {
            block(-10.0, -11.0, 10.0, 7.0, 2.0);
            clear(Rect::from_min_max(at(-6.5, -7.5), at(6.5, 2.5)), 1.0);
            block(-6.5, 7.5, 6.5, 11.0, 0.5);
        }
        // a magnifying glass
        Kind::Adventures => {
            p.circle_stroke(at(-2.5, -2.5), 7.5 * k, Stroke::new(2.4 * k, colour));
            line(at(3.2, 3.2), at(10.5, 10.5), 3.4);
        }
        // a window with a prompt in it
        Kind::Linux => {
            block(-12.0, -10.0, 12.0, 10.0, 2.5);
            clear(Rect::from_min_max(at(-10.0, -6.0), at(10.0, 8.0)), 1.0);
            line(at(-7.0, -3.0), at(-3.5, 0.5), 1.8);
            line(at(-3.5, 0.5), at(-7.0, 4.0), 1.8);
            line(at(-1.0, 4.5), at(5.0, 4.5), 1.8);
        }
        // a phone
        Kind::Android => {
            block(-7.0, -12.0, 7.0, 12.0, 3.0);
            clear(Rect::from_min_max(at(-5.0, -9.0), at(5.0, 7.0)), 1.0);
            line(at(-2.0, 9.5), at(2.0, 9.5), 1.2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_goes_by_size() {
        let of = |n: [Now; 4]| whole(&[Kind::Windows, Kind::Xbox, Kind::PlayStation, Kind::Android].into_iter().zip(n).collect::<Vec<_>>());
        let wait = || Now::Waiting;
        assert_eq!(of([wait(), wait(), wait(), wait()]), 0.0);
        assert_eq!(of([Now::Done, Now::Done, Now::Needs(String::new()), Now::Done]), 1.0);
        // what this computer can't run isn't waited for
        assert_eq!(of([Now::Done, Now::Done, Now::Done, Now::Never(String::new())]), 1.0);
        let small = of([wait(), Now::Done, wait(), wait()]);
        let half = of([Now::Busy(Some(0.5), String::new()), wait(), wait(), wait()]);
        assert!(small < 0.01 && half > 0.25 && half < 0.28);
    }

    #[test]
    fn windows_games_are_ready_with_all_they_need() {
        let windows = |wine, old, new| super::together(vec![(WINE, wine), (OLD, old), (NEW, new)]);
        let busy = |p: Option<f32>| Now::Busy(p, "x".into());
        assert_eq!(windows(busy(None), Now::Waiting, Now::Waiting), busy(None));
        let Now::Busy(Some(far), _) = windows(Now::Done, busy(None), Now::Waiting) else { panic!() };
        assert!(far > 0.26 && far < 0.28);
        assert_eq!(windows(Now::Done, Now::Done, Now::Failed("why".into())), Now::Failed("why".into()));
        assert_eq!(windows(Now::Done, Now::Done, Now::Done), Now::Done);
    }

    #[test]
    fn what_failed_waits_for_the_rest() {
        let of = |n: [Now; 3]| to_try_again(&[Kind::Windows, Kind::Xbox, Kind::Android].into_iter().zip(n).collect::<Vec<_>>());
        let no = || Now::Failed("no connection".into());
        assert_eq!(of([Now::Busy(Some(0.9), String::new()), no(), Now::Done]), None);
        assert_eq!(of([Now::Done, no(), Now::Waiting]), None);
        assert_eq!(of([Now::Done, no(), no()]), Some(vec![Kind::Xbox, Kind::Android]));
        assert_eq!(of([Now::Done, no(), Now::Never(String::new())]), Some(vec![Kind::Xbox]));
        assert_eq!(of([Now::Done, Now::Needs(String::new()), Now::Done]), None);
    }

    #[test]
    fn the_card_goes_seven_seconds_after_all_is_done() {
        let mut stay = Stay::default();
        assert_eq!(stay.left(STAY, 10.0, false, false), None);
        assert_eq!(stay.left(STAY, 100.0, true, false), Some(7.0));
        assert_eq!(stay.left(STAY, 104.0, true, false), Some(3.0));
        assert!(stay.left(STAY, 106.9, true, false).is_some_and(|l| l > 0.0));
        assert_eq!(stay.left(STAY, 107.0, true, false), Some(0.0));
        assert_eq!(stay.left(STAY, 500.0, true, false), Some(0.0));
    }

    #[test]
    fn updates_are_small_unless_opened() {
        let mut ready = Ready::default();
        ready.update_card();
        assert!(ready.small);
        // the player opened it, and another update begins; the next ones are small again
        ready.small = false;
        ready.update_card();
        assert!(!ready.small);
        ready.showing = false;
        ready.update_card();
        assert!(ready.small);
        assert_eq!((ready.stay.left(STAY_UPDATED, 5.0, true, false), ready.stay.left(STAY_UPDATED, 8.0, true, false)), (Some(3.0), Some(0.0)));
    }

    #[test]
    fn no_notice_beside_the_card() {
        use super::super::{notes::About, Banner, Level};
        let note = |about, text: &str| Banner::new(about, Level::Info, text.into(), Vec::new());
        let job = |id, title: &str| Banner { job: Some((id, String::new())), ..note(About::Job(title.into()), title) };
        let texts = |all: &[Banner]| all.iter().map(|b| b.text.clone()).collect::<Vec<_>>();
        let going = || vec![(4, "Updating A".to_string()), (5, "Installing Kites".to_string())];

        // without the card, all of it is said
        let mut ready = Ready { wine: Some(4), ..Default::default() };
        let mut all = vec![note(About::Job("Updating A".into()), "Updating A failed")];
        assert_eq!(notes::hold_back(&mut all, &ready.jobs(), going()), going());
        assert_eq!(texts(&all), ["Updating A failed"]);
        notes::offer(&mut all, ready.has_updates(), note(About::update("A"), "A can be updated"));
        assert_eq!(texts(&all), ["Updating A failed", "A can be updated"]);

        // the card comes: what it shows goes, also of a job begun before, and how that one ended the last time
        ready.update_card();
        ready.wine = Some(4);
        all.extend([job(4, "Updating A"), job(5, "Installing Kites"), note(About::update("Pogue 1.0.0"), "Pogue can be updated")]);
        notes::updates_shown(&mut all);
        assert_eq!(notes::hold_back(&mut all, &ready.jobs(), going()), [(5, "Installing Kites".to_string())]);
        assert_eq!(texts(&all), ["Installing Kites", "Pogue can be updated"]);
        // and nothing new is said of it
        notes::offer(&mut all, ready.has_updates(), note(About::update("A"), "A can be updated"));
        assert_eq!(texts(&all), ["Installing Kites", "Pogue can be updated"]);

        // the card of the first downloads doesn't have the updates that wait
        ready.updating = false;
        assert!(!ready.has_updates() && ready.jobs() == [4]);

        // what else comes from other computers is on the card only, also while that isn't there
        ready.rest = Some(6);
        assert_eq!(ready.jobs(), [4, 6]);
        ready.showing = false;
        assert_eq!(notes::hold_back(&mut Vec::new(), &ready.jobs(), vec![(6, "Getting more".into())]), []);
    }

    #[test]
    fn the_card_stays_for_who_uses_it() {
        let mut stay = Stay::default();
        stay.left(STAY, 0.0, true, false);
        assert_eq!(stay.left(STAY, 6.0, true, true), Some(7.0));
        assert_eq!(stay.left(STAY, 12.0, true, false), Some(1.0));
        // more to do after all: from the start once that is done
        assert_eq!(stay.left(STAY, 12.5, false, false), None);
        assert_eq!(stay.left(STAY, 13.0, false, true), None);
        assert_eq!(stay.left(STAY, 20.0, true, false), Some(7.0));
    }

    #[test]
    fn the_card_stays_while_something_is_left() {
        let of = |n: Now| over(&[(Kind::Windows, Now::Done), (Kind::Xbox, n), (Kind::Android, Now::Never(String::new()))]);
        assert!(of(Now::Done));
        for n in [Now::Looking, Now::Available, Now::Waiting, Now::Busy(Some(1.0), String::new()), Now::Needs(String::new()), Now::Failed(String::new()), Now::Again(String::new())] {
            assert!(!of(n.clone()), "{n:?}");
        }
    }

    #[test]
    fn rows_are_even() {
        assert_eq!((columns(9, 5), columns(5, 5), columns(5, 6), columns(4, 6), columns(3, 7), columns(2, 5), columns(0, 5), columns(4, 0)), (5, 5, 3, 3, 3, 2, 1, 1));
    }

    #[test]
    fn several_in_one_tile() {
        let busy = |p: Option<f32>| Now::Busy(p, "x".into());
        // (the far larger download counts for more)
        assert_eq!(super::together(vec![(10.0, Now::Done), (90.0, busy(Some(0.5)))]), busy(Some(0.55)));
        let together = |all: Vec<Now>| super::together(all.into_iter().map(|n| (50.0, n)).collect());
        assert_eq!(together(vec![Now::Done]), Now::Done);
        assert_eq!(together(vec![Now::Done, Now::Done]), Now::Done);
        assert_eq!(together(vec![Now::Done, busy(None)]), busy(Some(0.5)));
        assert_eq!(together(vec![Now::Waiting, busy(None)]), busy(None));
        assert_eq!(together(vec![Now::Done, busy(Some(0.5))]), busy(Some(0.75)));
        assert_eq!(together(vec![Now::Done, Now::Failed("why".into())]), Now::Failed("why".into()));
        assert_eq!(together(vec![Now::Waiting, Now::Failed("why".into())]), Now::Waiting);
    }
}
