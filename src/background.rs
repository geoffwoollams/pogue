//! `pogue --background`: what is left of Pogue when its window is closed and others see the player. It waits for invites
//! and gives those invited their games, without a window or anything graphical; the window becomes this process, and this
//! process becomes the window again (ipc.rs hears a second start). `pogue --quit` ends it.
use crate::net::lobby::{Happened, Hub};
use crate::settings::Settings;
use crate::tray::{Did, Notifier, Shown, Tray};
use crate::{daily, ipc, util};
use std::os::unix::process::CommandExt;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;

enum Told {
    Ipc(ipc::Message),
    Did(Did),
    Net,
    Update(Result<Vec<String>, String>),
}

/// Set for the window that comes back to show the invites.
pub const INVITES: &str = "POGUE_SHOW_INVITES";

/// Whether Pogue stays when its window is closed.
pub fn stays(s: &Settings) -> bool {
    // (Steam's Game Mode has no place for an icon, nor for notifications)
    let bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() || std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| std::path::Path::new(&d).join("bus").exists());
    !crate::arcade::is_on() && s.visible_to_players() && s.keep_running && !util::game_mode() && bus
}

/// Become this program with other arguments: as Pogue's file is now, should it have been replaced.
pub fn become_(args: &[std::ffi::OsString]) -> ! {
    let exe = crate::selfinstall::exe_path().unwrap_or_else(|| "pogue".into());
    let e = util::restore_env(&mut std::process::Command::new(&exe)).args(args).exec();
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

pub fn run() -> i32 {
    if !stays(&Settings::load()) {
        return 0;
    }
    let (tx, rx) = channel::<Told>();
    ipc::listen(forward(&tx, Told::Ipc), || {});
    let hub = Hub::new();
    let did = forward(&tx, Told::Did);
    let shown = |s: &Settings, hub: &Hub, update: bool| Shown { visible: s.player_visible, do_not_disturb: s.do_not_disturb, invites: hub.invites().len(), update };
    let mut settings = Settings::load();
    let (mut next_look, mut found) = daily::handed_over().unwrap_or_else(|| (daily::Daily::new(), Vec::new()));
    let tray = Tray::new(shown(&settings, &hub, !found.is_empty()), did.clone());
    let notifier = Notifier::new(did);
    if let (Err(e), Err(_)) = (&tray, &notifier) {
        // nobody could see or end it
        eprintln!("pogue: {e}");
        return 0;
    }
    let start = |s: &Settings| {
        let tx = tx.clone();
        let tx = std::sync::Mutex::new(tx);
        let wake = Arc::new(move || {
            let _ = tx.lock().unwrap().send(Told::Net);
        });
        // (games sent by hand are asked about in the window: it isn't listed for them now)
        let shown = crate::net::discover::Shown { offers: false, player: s.visible_to_players() };
        crate::net::Service::start(&crate::net::lobby::player_name(s), shown, &hub, wake).map_err(|e| eprintln!("pogue: network: {e}")).ok()
    };
    let mut service = start(&settings);
    let open = |args: Vec<std::ffi::OsString>, service: Option<crate::net::Service>, next: &daily::Daily, found: &[String]| -> ! {
        hub.hand_over();
        daily::hand_over(next, found);
        drop(service);
        become_(&args)
    };
    loop {
        match rx.recv_timeout(next_look.wait()) {
            Ok(Told::Ipc(ipc::Message::Quit)) | Ok(Told::Did(Did::Quit)) => {
                hub.end();
                return 0;
            }
            Ok(Told::Ipc(ipc::Message::Show)) => {
                // (what is to be opened comes right behind it)
                let mut args = Vec::new();
                while let Ok(m) = rx.recv_timeout(std::time::Duration::from_millis(200)) {
                    match m {
                        Told::Ipc(ipc::Message::Quit) => return 0,
                        Told::Ipc(m) => args.extend(m.args()),
                        _ => {}
                    }
                }
                open(args, service, &next_look, &found)
            }
            Ok(Told::Did(Did::Invites)) => {
                std::env::set_var(INVITES, "1");
                open(Vec::new(), service, &next_look, &found)
            }
            Ok(Told::Did(Did::Open)) => open(Vec::new(), service, &next_look, &found),
            Ok(Told::Did(Did::Pressed(room, button))) => match button.as_str() {
                "no" => hub.decline(&room),
                _ => {
                    std::env::set_var(INVITES, "1");
                    open(Vec::new(), service, &next_look, &found)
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
            Ok(Told::Update(r)) => match r {
                Ok(f) => found = f,
                Err(_) => next_look.failed(),
            },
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
        if next_look.is_due() && found.is_empty() {
            let tx = tx.clone();
            std::thread::spawn(move || tx.send(Told::Update(daily::look())));
        }
        if let Ok(t) = &tray {
            t.show(shown(&settings, &hub, !found.is_empty()));
        }
    }
}
