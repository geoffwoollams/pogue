//! `pogue --background`: what is left of Pogue when its window is closed, without a window or anything graphical.
//! It looks for updates once a day and has them put in place (quiet.rs), and while others see the player it waits for invites
//! and gives those invited their games. The window becomes this process, and this process becomes the window again (ipc.rs hears
//! a second start). `pogue --quit` ends it.
use crate::net::lobby::{Happened, Hub};
use crate::settings::Settings;
use crate::tray::{Did, Notifier, Shown, Tray};
use crate::quiet::{self, Line};
use crate::{daily, ipc, util};
use std::os::unix::process::CommandExt;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::path::PathBuf;

enum Told {
    Ipc(ipc::Message),
    Did(Did),
    Net,
    /// The helper that updates; None: it has ended.
    Update(Option<Line>),
}

/// Set for the window that comes back to show the invites.
pub const INVITES: &str = "POGUE_SHOW_INVITES";

/// Whether Pogue stays when its window is closed.
pub fn stays(s: &Settings) -> bool {
    s.keep_running && has_desktop()
}

/// Whether Pogue's icon is to be beside the clock, with its window or without.
pub fn has_icon(s: &Settings) -> bool {
    s.tray_icon && has_desktop()
}

/// Never at a computer in arcade mode, where a visitor could quit Pogue from it.
fn has_desktop() -> bool {
    // (Steam's Game Mode has no place for an icon, nor for notifications)
    let bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() || std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| std::path::Path::new(&d).join("bus").exists());
    !crate::arcade::is_on() && !util::game_mode() && bus
}

/// Become this program with other arguments: as Pogue's file is now, should it have been replaced.
pub fn become_(args: &[std::ffi::OsString]) -> ! {
    let exe = crate::selfinstall::exe_path().unwrap_or_else(|| "pogue".into());
    let mut cmd = std::process::Command::new(&exe);
    ipc::goes_along(&mut cmd, &exe);
    let e = util::restore_env(&mut cmd).args(args).exec();
    eprintln!("pogue: couldn't start {}: {e}", exe.display());
    std::process::exit(1)
}

/// Pass everything from one place on to where all of it is heard.
fn forward<T: Send + 'static>(to: &Sender<Told>, as_: impl Fn(T) -> Told + Send + 'static) -> Sender<T> {
    let (tx, rx) = channel::<T>();
    let to = to.clone();
    std::thread::spawn(move || for m in rx {
        if to.send(as_(m)).is_err() {
            return;
        }
    });
    tx
}

/// What is to be done without a window (quiet.rs), and how far that is.
#[derive(Default)]
struct Updates {
    /// Asked for: a look for new versions, or the prefixes alone.
    want: Option<&'static str>,
    work: Option<quiet::Work>,
    /// The helper said how it ended.
    over: Option<Line>,
    /// New versions that aren't in place, by their names.
    found: Vec<String>,
    /// A new Pogue, to change places with once nothing goes on.
    ready: Option<(PathBuf, String)>,
}

impl Updates {
    /// It is under way, or waits until Pogue is idle: nobody needs to be told.
    fn under_way(&self) -> bool {
        self.work.is_some() || self.want.is_some() || self.ready.is_some()
    }
}

/// How often it is seen whether a game has ended, when something waits for that; when what may be left of an earlier update
/// is done; and when the desktop has surely shown its panel.
const AGAIN: u64 = 60;
const LEFT_OVER: u64 = 60;
const PANEL: u64 = 20;

/// The notification that says where Pogue is.
const HERE: &str = "here";

pub fn run() -> i32 {
    if !stays(&Settings::load()) {
        return 0;
    }
    let (tx, rx) = channel::<Told>();
    let heard = std::sync::Mutex::new(tx.clone());
    ipc::hear(move |m| heard.lock().unwrap().send(Told::Ipc(m)).is_ok());
    crate::net::source::together::tidy_now_and_then();
    let hub = Hub::new();
    let did = forward(&tx, Told::Did);
    let shown = |s: &Settings, hub: &Hub, u: &Updates| Shown { visible: s.player_visible, do_not_disturb: s.do_not_disturb, invites: hub.invites().len(),
                                                              update: !u.found.is_empty() && !u.under_way() };
    let mut settings = Settings::load();
    let (mut next_look, found) = daily::handed_over().unwrap_or_else(|| (daily::Daily::new(), Vec::new()));
    // (what the window found and nobody answered)
    let mut updates = Updates { want: (!found.is_empty()).then_some("look"), found, ..Default::default() };
    let mut tray = if has_icon(&settings) { Tray::new(shown(&settings, &hub, &updates), did.clone()) } else { Err("it has no icon".into()) };
    let notifier = Notifier::new(did.clone());
    if let (Err(e), Err(_)) = (&tray, &notifier) {
        // nobody could see or end it
        eprintln!("pogue: {e}");
        return 0;
    }
    let start = |s: &Settings| {
        // (whether any computer is connected isn't to be seen: it is there for them whenever others may find it)
        let (player, family) = (s.visible_to_players(), crate::net::family::is_there(s));
        let gives = crate::net::source::gives();
        if !player && !family && !gives {
            return None;
        }
        let tx = std::sync::Mutex::new(tx.clone());
        let wake = Arc::new(move || {
            let _ = tx.lock().unwrap().send(Told::Net);
        });
        // (games sent by hand are asked about in the window: it isn't listed for them now)
        let shown = crate::net::discover::Shown { offers: false, player, family, gives };
        let name = if player { crate::net::lobby::player_name(s) } else { crate::net::computer_name(s) };
        crate::net::Service::start(&name, shown, &hub, wake).map_err(|e| eprintln!("pogue: network: {e}")).ok()
    };
    let mut service = start(&settings);
    quiet::works();
    let open = |mut args: Vec<std::ffi::OsString>, service: Option<crate::net::Service>, mut next: daily::Daily, u: Updates| -> ! {
        // (what came meanwhile is for the window)
        ipc::hold();
        if let Ok(n) = &notifier {
            n.end();
        }
        for m in rx.try_iter() {
            match m {
                Told::Ipc(ipc::Message::Quit) | Told::Did(Did::Quit) => {
                    ipc::end();
                    hub.end();
                    std::process::exit(0)
                }
                Told::Ipc(m) => args.extend(m.args()),
                Told::Did(Did::Invites) => std::env::set_var(INVITES, "1"),
                _ => {}
            }
        }
        hub.hand_over();
        if u.work.is_some() && u.found.is_empty() {
            // (it may not have got as far as looking)
            next.failed();
        }
        daily::hand_over(&next, &u.found);
        // (the helper sees that this one is another now, and leaves off)
        drop((service, u));
        become_(&args)
    };
    let began = Instant::now();
    let mut settled = Some(began + SETTLED);
    let mut left_over = Some(began + daily::secs(LEFT_OVER));
    let mut panel = (settings.tray_icon && !settings.keep_running_told).then(|| began + daily::secs(PANEL));
    loop {
        let mut wait = next_look.wait();
        for t in left_over.iter().chain(&panel).chain(&settled) {
            wait = wait.min(t.saturating_duration_since(Instant::now()));
        }
        if updates.work.is_none() && (updates.want.is_some() || updates.ready.is_some()) {
            wait = wait.min(daily::secs(AGAIN));
        }
        // (an invite gets too old by itself)
        if !hub.invites().is_empty() {
            wait = wait.min(Duration::from_secs(20));
        }
        match rx.recv_timeout(wait) {
            Ok(Told::Ipc(ipc::Message::Quit)) | Ok(Told::Did(Did::Quit)) => {
                ipc::end();
                hub.end();
                if let Ok(n) = &notifier {
                    n.end();
                }
                return 0;
            }
            Ok(Told::Ipc(ipc::Message::Show)) => {
                // (what is to be opened comes right behind it)
                let mut args = Vec::new();
                while let Ok(m) = rx.recv_timeout(std::time::Duration::from_millis(200)) {
                    match m {
                        Told::Ipc(ipc::Message::Quit) => {
                            ipc::end();
                            hub.end();
                            if let Ok(n) = &notifier {
                                n.end();
                            }
                            return 0;
                        }
                        Told::Ipc(m) => args.extend(m.args()),
                        _ => {}
                    }
                }
                open(args, service, next_look, updates)
            }
            Ok(Told::Did(Did::Invites)) => {
                std::env::set_var(INVITES, "1");
                open(Vec::new(), service, next_look, updates)
            }
            Ok(Told::Did(Did::Open)) => open(Vec::new(), service, next_look, updates),
            Ok(Told::Did(Did::Pressed(which, _))) if which == HERE => open(Vec::new(), service, next_look, updates),
            Ok(Told::Did(Did::Pressed(room, button))) => match button.as_str() {
                "no" => hub.decline(&room),
                _ => {
                    std::env::set_var(INVITES, "1");
                    open(Vec::new(), service, next_look, updates)
                }
            },
            Ok(Told::Did(d @ (Did::ToggleVisible | Did::ToggleDisturb))) => {
                settings = Settings::load();
                match d {
                    Did::ToggleVisible => settings.player_visible = !settings.player_visible,
                    _ => settings.do_not_disturb = !settings.do_not_disturb,
                }
                settings.save();
                if d == Did::ToggleVisible {
                    if !settings.player_visible {
                        hub.close();
                    }
                    drop(service.take());
                    service = start(&settings);
                }
            }
            Ok(Told::Ipc(_)) | Ok(Told::Net) => {}
            Ok(Told::Update(Some(l))) => match l {
                Line::Found(n) => {
                    if !updates.found.contains(&n) {
                        updates.found.push(n);
                    }
                }
                Line::Did(n) => updates.found.retain(|f| *f != n),
                Line::Ready(file, name) => updates.ready = Some((file, name)),
                Line::Offline => next_look.failed(),
                l => updates.over = Some(l),
            },
            Ok(Told::Update(None)) => {
                if let Some(w) = updates.work.take() {
                    w.ended();
                }
                settled = Some(Instant::now() + SETTLED);
                match updates.over.take() {
                    Some(Line::End) => updates.want = None,
                    // (once nothing goes on)
                    Some(_) => {}
                    // it was killed, or crashed
                    None => {
                        updates.want = None;
                        next_look.failed();
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return 1,
        }
        // (nobody looks at what else came: a transfer from another Pogue isn't offered to this one)
        if let Some(s) = &service {
            while s.events.try_recv().is_ok() {}
        }
        for h in hub.happened() {
            if let Happened::Invited(i) = h {
                if settings.do_not_disturb {
                    continue;
                }
                if let Ok(n) = &notifier {
                    let title = t!("{name} invites you to play", name = i.name);
                    n.say(&i.room, &title, &i.game.title, &[("open", t!("Show")), ("no", t!("Not now"))]);
                    hub.told(&i.room);
                }
            }
        }
        if let Ok(n) = &notifier {
            let waiting = hub.invites();
            n.keep(|which| which == HERE || waiting.iter().any(|i| i.room == which));
        }
        let now = Instant::now();
        if settled.is_some_and(|t| now >= t) {
            settled = None;
            give_back();
        }
        if panel.is_some_and(|t| now >= t) {
            panel = None;
            if let (Ok(n), false) = (&notifier, crate::tray::has_place()) {
                n.say(HERE, t!("Pogue is still running"), t!("Your desktop has no place for its icon. Start Pogue to have its window back, and \"pogue --quit\" quits Pogue."), &[]);
                settings = Settings::load();
                settings.keep_running_told = true;
                settings.save();
            }
        }
        if left_over.is_some_and(|t| now >= t) {
            left_over = None;
            if updates.want.is_none() && quiet::prefixes_wait() {
                updates.want = Some("prefixes");
            }
        }
        if next_look.is_due() {
            updates.want = Some("look");
        }
        let idle = || !hub.busy() && hub.hosting().is_none() && hub.invites().is_empty();
        if let (Some(what), None) = (updates.want, &updates.work) {
            if idle() && quiet::nothing_runs() {
                if what == "look" {
                    updates.found.clear();
                    updates.ready = None;
                }
                let tx = tx.clone();
                match quiet::Work::start(what, move |l| { let _ = tx.send(Told::Update(l)); }) {
                    Ok(w) => updates.work = Some(w),
                    Err(e) => {
                        eprintln!("pogue: {e}");
                        updates.want = None;
                    }
                }
            }
        } else if updates.work.is_none() && updates.ready.is_some() && idle() && quiet::nothing_runs() {
            let (file, name) = updates.ready.take().unwrap_or_default();
            // the new one has the icon, the network and the socket in its place from now on
            hub.hand_over();
            let left: Vec<String> = updates.found.iter().filter(|f| **f != name).cloned().collect();
            daily::hand_over(&next_look, &left);
            drop(service.take());
            drop(std::mem::replace(&mut tray, Err(String::new())));
            if quiet::change_places(&file, &name).is_ok() {
                // (what came meanwhile is for that one)
                ipc::hold();
                for m in rx.try_iter() {
                    pass_on(m);
                }
                return 0;
            }
            // as if nothing had been
            daily::hand_over(&next_look, &updates.found);
            ipc::hold();
            let (mut args, mut wanted) = (Vec::new(), false);
            for m in rx.try_iter() {
                match m {
                    Told::Ipc(ipc::Message::Quit) | Told::Did(Did::Quit) => {
                        ipc::end();
                        if let Ok(n) = &notifier {
                            n.end();
                        }
                        return 0;
                    }
                    Told::Ipc(ipc::Message::Changed) => {}
                    Told::Ipc(m) => {
                        wanted = true;
                        args.extend(m.args());
                    }
                    _ => {}
                }
            }
            if !wanted {
                args = vec!["--background".into()];
            }
            become_(&args);
        }
        if let Ok(t) = &tray {
            t.show(shown(&settings, &hub, &updates));
        }
    }
}

/// When what it took to start, or to update, isn't needed any more.
const SETTLED: Duration = Duration::from_secs(15);

/// Give back the memory that isn't used: what was freed, and what is in the program's own file (it is read again if need be).
fn give_back() {
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::malloc_trim(0);
    }
    let Ok(maps) = std::fs::read_to_string("/proc/self/maps") else { return };
    for l in maps.lines() {
        let mut f = l.split_whitespace();
        let (Some(at), Some(rights)) = (f.next(), f.next()) else { continue };
        // (never what was written to)
        if rights.contains('w') || !l.contains('/') {
            continue;
        }
        if let Some((a, b)) = at.split_once('-').and_then(|(a, b)| Some((usize::from_str_radix(a, 16).ok()?, usize::from_str_radix(b, 16).ok()?))) {
            // (it only asks: nothing is lost, whatever is in there)
            unsafe { libc::madvise(a as *mut libc::c_void, b - a, libc::MADV_PAGEOUT) };
        }
    }
}

fn pass_on(m: Told) {
    match m {
        Told::Ipc(ipc::Message::Quit) | Told::Did(Did::Quit) => { ipc::ask_to_quit(); }
        Told::Ipc(ipc::Message::Open(files)) => { ipc::forward(&files, None); }
        Told::Ipc(ipc::Message::Select(id)) => { ipc::forward(&[], Some(&id)); }
        Told::Ipc(ipc::Message::Show) | Told::Did(Did::Open | Did::Invites) => { ipc::forward(&[], None); }
        _ => {}
    }
}
