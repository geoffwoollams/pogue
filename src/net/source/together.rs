//! What the computers of a network do for each other as a whole: what a new one takes from those that are there, and that each keeps
//! what it runs on as it came, so that it can hand it on.
use super::giving;
use super::taking::{Else, Not, Round};
use crate::jobs::{Ctx, UiEvent};
use crate::net::proto::Part;
use crate::net::{parts, signed};
use crate::{given, github, paths, play, quiet, selfinstall, util};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long after the start, and how often, it is seen whether something is missing; and what stays free on the disk.
const AFTER: Duration = Duration::from_secs(600);
const EVERY: Duration = Duration::from_secs(86400);
const FREE: u64 = 10 << 30;

/// For testing (debug builds): how long after the start.
fn after() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(s) = std::env::var("POGUE_TEST_FILL_AFTER").ok().and_then(|s| s.parse().ok()) {
        return Duration::from_secs(s);
    }
    AFTER
}

/// What is used here and wasn't kept as it came is fetched again: quietly, while nothing runs, once a day at most.
pub(super) fn keep_whole(stop: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new().name("pogue-keeps".into()).spawn(move || {
        let stopped = || stop.load(Ordering::SeqCst);
        let sleep = |d: Duration| {
            let end = Instant::now() + d;
            while Instant::now() < end && !stopped() {
                std::thread::sleep(Duration::from_millis(500));
            }
        };
        let seen = paths::gui_cache().join("kept-whole");
        sleep(after());
        while !stopped() {
            let due = seen.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|a| a > EVERY);
            if due && super::is_on() && quiet::nothing_runs() && fill(&stop) {
                let _ = util::write_atomic(&seen, b"");
            }
            sleep(after().min(Duration::from_secs(300)));
        }
    });
}

/// For testing (debug builds): how long what is kept is left alone.
fn young() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(s) = std::env::var("POGUE_TEST_TIDY_AFTER").ok().and_then(|s| s.parse().ok()) {
        return Duration::from_secs(s);
    }
    Duration::from_secs(86400)
}

/// Once a day, in the window or beside the clock, whether files are handed on or not: what is kept and has no use goes,
/// and downloads that were never finished.
pub fn tidy_now_and_then() {
    let _ = std::thread::Builder::new().name("pogue-tidies".into()).spawn(|| loop {
        std::thread::sleep(after().min(Duration::from_secs(120)));
        let seen = paths::gui_cache().join("kept-tidy");
        let due = seen.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|a| a > young().min(EVERY));
        if due && quiet::nothing_runs() {
            parts::tidy_kept(young());
            crate::downloads::clean(&paths::fetched());
            let _ = util::write_atomic(&seen, b"");
        }
        std::thread::sleep(after());
    });
}

/// False: it was stopped, or somebody began to play.
fn fill(stop: &Arc<AtomicBool>) -> bool {
    if let Err(e) = signed::fetch() {
        eprintln!("pogue: {e}");
    }
    if let Some(sum) = released() {
        giving::keep_pogue(&sum);
    }
    let leave = Arc::new(AtomicBool::new(false));
    let ctx = Ctx::quiet().with_cancel(leave.clone());
    let over = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| while !over.load(Ordering::SeqCst) {
            if stop.load(Ordering::SeqCst) || !play::all_alive().is_empty() {
                leave.store(true, Ordering::SeqCst);
            }
            std::thread::sleep(Duration::from_millis(500));
        });
        // (what a delta made will do for those who can ask its release; one without internet has the signed list alone, and needs the file)
        let lacks = |p: &Part| !given::has_contents(&p.name, &p.version) || signed::here().is_some_and(|l| l.names(&p.sha256));
        for h in parts::things().iter().filter(|h| h.can_be_fetched() && lacks(&h.part)) {
            if ctx.cancelled() {
                break;
            }
            if giving::room() < h.part.size + FREE {
                continue;
            }
            if let Err(e) = parts::fetch(&ctx, h) {
                eprintln!("pogue: {}: {}", h.part.name, crate::i18n::to_english(&e));
            }
        }
        over.store(true, Ordering::SeqCst);
    });
    !ctx.cancelled()
}

/// The checksum of the released Pogue of this version, if there is one.
fn released() -> Option<String> {
    let version = selfinstall::VERSION;
    if given::all().get("pogue").is_some_and(|k| k.version == version) {
        return None;
    }
    let here = crate::arch::Arch::HERE.name();
    let known = signed::here().and_then(|l| l.files.iter().find(|f| f.name == "pogue" && f.version == version && f.arch == here).map(|f| f.sha256.clone()));
    // (where the list counts, a release's own word on it doesn't)
    known.or_else(|| {
        if signed::rules() {
            return None;
        }
        let r = github::release(selfinstall::REPO, &format!("v{version}")).ok()??;
        let sum = r.asset(&format!("{}.sha256", selfinstall::ASSET))?;
        github::parse_sha256(&github::fetch_text(&sum.browser_download_url).ok()?)
    })
}

/// Those of these files that somebody here has, one after the other, in Pogue's folder for downloads. What is there from an
/// earlier time is taken up again. None: it was stopped.
fn bring(ctx: &Ctx, round: &mut Round, wanted: &[Part], or: Else) -> Option<Vec<Part>> {
    let dir = paths::fetched();
    for p in wanted {
        match p.size {
            0 if p.name.starts_with("art/") => round.sized(&p.sha256, 1..=super::taking::PICTURE),
            0 => {}
            size => round.sized(&p.sha256, size..=size),
        }
    }
    let there: Vec<&Part> = wanted.iter().filter(|p| parts::is_sound(p) && (round.has(&p.sha256) || dir.join(&p.sha256).is_file())).collect();
    let size = |p: &Part| round.size(&p.sha256).unwrap_or(p.size);
    let all = there.iter().map(|p| size(p)).sum::<u64>().max(1);
    let sizes: Vec<u64> = there.iter().map(|p| size(p)).collect();
    let (mut done, mut got) = (0, Vec::new());
    for (p, size) in there.iter().zip(sizes) {
        ctx.step(t!("Getting from another computer: {what}", what = parts::label(p)));
        match crate::downloads::fetch_near(round, &p.sha256, &dir, or, &|| ctx.cancelled(), &mut |n| ctx.progress(Some(((done + n) as f32 / all as f32).min(1.0)))) {
            Ok(_) => got.push(Part { size, ..(*p).clone() }),
            Err(Not::Stopped) => return None,
            Err(Not::Here) => {
                // (without the internet there is mostly another time: a large one goes on then)
                if p.name.starts_with("art/") {
                    let _ = std::fs::remove_file(dir.join(format!("{}.part", p.sha256)));
                }
                ctx.line(format!("{}: nobody here could send it", p.name)) // not translated: for the output
            }
        }
        done += size;
    }
    ctx.progress(None);
    Some(got)
}

/// They are in place now, or of no use.
fn tidy(all: &[Part]) {
    all.iter().for_each(|p| {
        let _ = std::fs::remove_file(paths::fetched().join(&p.sha256));
    });
}

/// Before wine-pogue downloads the runtimes and frameworks itself: those that somebody here has.
pub fn runtimes(ctx: &Ctx) {
    if !super::may_give() {
        return;
    }
    let wanted = parts::lacking_runtimes();
    let sums: Vec<String> = wanted.iter().map(|p| p.sha256.clone()).collect();
    if sums.is_empty() {
        return;
    }
    if let Some(got) = bring(ctx, &mut Round::ask(&sums), &wanted, Else::Internet) {
        // (what doesn't fit is downloaded as ever: nothing to tell)
        parts::put(&Ctx::quiet(), &paths::fetched(), &got);
        tidy(&got);
    }
}

/// What a first start found without the internet.
#[derive(Debug, PartialEq)]
pub enum Came {
    /// A newer Pogue is in place: Pogue restarts into it, and goes on from there.
    Pogue,
    Wine,
}

/// A first start that can't reach the internet: a newer Pogue, or else wine-pogue, from somebody here, as the signed list says.
/// The lists of downloads come with it, for all that is set up afterwards.
pub fn without_internet(ctx: &Ctx) -> Result<Option<Came>, String> {
    let stop = || ctx.cancelled();
    ctx.step(t!("Looking for other Pogues on this network…"));
    if !signed::is_on() || !super::wait_for_somebody(&stop) || !super::taking::signed_list(&stop) {
        return if stop() { Err(crate::downloads::stopped()) } else { Ok(None) };
    }
    let Some(list) = signed::here() else { return Ok(None) };
    signed::lay_lists(&list);
    let part = |f: &signed::File| Part { name: f.name.clone(), version: f.version.clone(), sha256: f.sha256.clone(), size: f.size, arch: f.arch.clone(), ..Default::default() };
    // the newest that somebody has
    let newest = |round: &Round, name: &str| list.files.iter().filter(|f| f.name == name && f.is_for_here() && round.has(&f.sha256))
        .reduce(|a, b| if is_newer(name, &b.version, &a.version) { b } else { a }).map(&part);
    let sums: Vec<String> = list.files.iter().filter(|f| f.is_for_here() && ["pogue", "wine-pogue"].contains(&f.name.as_str())).map(|f| f.sha256.clone()).collect();
    let mut round = Round::ask(&sums);
    if let Some(p) = newest(&round, "pogue").filter(|p| github::newer(&p.version, selfinstall::version()) && selfinstall::can_self_update()) {
        let got = bring(ctx, &mut round, std::slice::from_ref(&p), Else::Nothing).ok_or_else(crate::downloads::stopped)?;
        // (one that can't be put in place doesn't keep the rest away)
        match got.first().map(|p| put_pogue(p)) {
            Some(Ok(())) => {
                ctx.ui(UiEvent::NewPogue);
                return Ok(Some(Came::Pogue));
            }
            Some(Err(e)) => ctx.line(e),
            None => {}
        }
    }
    let Some(p) = newest(&round, "wine-pogue") else { return Ok(None) };
    let got = bring(ctx, &mut round, std::slice::from_ref(&p), Else::Nothing).ok_or_else(crate::downloads::stopped)?;
    if got.is_empty() {
        return Ok(None);
    }
    let bad = parts::put(ctx, &paths::fetched(), &got);
    tidy(&got);
    match bad.into_iter().next() {
        Some(e) => Err(e),
        None => Ok(Some(Came::Wine)),
    }
}

/// Whether of two versions of this file in the signed list the first is the newer: wine-pogue's tags have an order of
/// their own.
fn is_newer(name: &str, candidate: &str, current: &str) -> bool {
    if name == "wine-pogue" { github::runtime_newer(candidate, current) } else { github::newer(candidate, current) }
}

fn put_pogue(p: &Part) -> Result<(), String> {
    let cur = selfinstall::exe_path().ok_or(t!("can't tell where Pogue is"))?;
    let tmp = selfinstall::download_name(cur.parent().ok_or(t!("bad path"))?);
    let r = selfinstall::lay_program(&paths::fetched().join(&p.sha256), &tmp, &p.version, &p.sha256)
        .and_then(|()| selfinstall::says(&tmp, &p.version)).and_then(|()| crate::util::switch(&[(&tmp, &cur)]).map_err(|e| format!("{}: {e}", cur.display()))); // not translated: a path and the system's error
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Once a new computer is ready to play: the rest of what somebody here has, that it would else download when it needs it.
pub fn the_rest(ctx: &Ctx) -> Result<String, String> {
    // (nothing to tell: what came is there when it is needed)
    let done = || Ok(String::new());
    if !super::may_give() {
        return done();
    }
    ctx.step(t!("Looking for other Pogues on this network…"));
    let mut wanted = parts::lacking();
    let sums: Vec<String> = wanted.iter().map(|p| p.sha256.clone()).collect();
    let mut round = Round::ask(&sums);
    wanted.retain(|p| round.has(&p.sha256));
    // (each is unpacked beside itself)
    let need = wanted.iter().map(|p| round.size(&p.sha256).unwrap_or(p.size)).sum::<u64>();
    if giving::room() < need.saturating_mul(4) + FREE {
        wanted.retain(|p| p.name.starts_with("art/") || p.name.starts_with("font/"));
    }
    let Some(got) = bring(ctx, &mut round, &wanted, Else::Nothing) else { return done() };
    parts::put(ctx, &paths::fetched(), &got);
    tidy(&got);
    if !got.is_empty() {
        ctx.ui(UiEvent::ThingsCame);
    }
    done()
}

/// A picture of a known game, when the internet can't be asked for it.
pub fn picture(sha256: &str, to: &Path) -> bool {
    let came = super::taking::get_picture(sha256, to);
    if !came {
        let _ = std::fs::remove_file(to);
    }
    came
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_of_each_name() {
        assert!(is_newer("wine-pogue", "12.0-rc3-pogue23", "12.0-rc3-pogue22"));
        assert!(is_newer("wine-pogue", "12.0-pogue23", "12.0-rc3-pogue22") && !is_newer("wine-pogue", "12.0-rc3-pogue22", "12.0-pogue23"));
        assert!(is_newer("pogue", "1.0.0", "1.0.0-rc1") && !is_newer("pogue", "0.9.3", "0.10.0"));
    }
}
