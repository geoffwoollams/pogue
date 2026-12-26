//! For testing only, in debug builds (never in a release): a receiver that accepts every offer and a sender, from the
//! terminal, so two Pogues (two HOMEs) can be tried against each other without their windows.
//!
//!   pogue --net-test-receive CODE-FILE [--policy replace|newer|skip]   accept everything; the pairing code goes in CODE-FILE
//!   pogue --net-test-send NAME CODE-FILE [--saves] [--saves-only] ID...  send to the Pogue called NAME, the code read from CODE-FILE
use super::proto::Want;
use crate::jobs::{Ctx, Event, UiEvent};
use std::time::{Duration, Instant};

fn printing_ctx(code_file: Option<String>, received: Option<std::sync::mpsc::Sender<super::receive::Received>>) -> Ctx {
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Event)>();
    std::thread::spawn(move || {
        for (_, e) in rx {
            match e {
                Event::Line(l) => println!("  {l}"),
                Event::Step(s) => println!("==> {s}"),
                Event::Warning(w) => println!("warning: {w}"),
                Event::Progress(_) | Event::Stage(_) => {}
                Event::Finished(r) => println!("finished: {r:?}"),
                Event::Ui(UiEvent::NetAskCode { reply, wrong, .. }) => {
                    let code = code_file.as_ref().and_then(|f| {
                        let start = Instant::now();
                        loop {
                            if let Ok(c) = std::fs::read_to_string(f) {
                                if !c.trim().is_empty() {
                                    return Some(c.trim().to_string());
                                }
                            }
                            if start.elapsed() > Duration::from_secs(30) {
                                return None;
                            }
                            std::thread::sleep(Duration::from_millis(200));
                        }
                    });
                    // a wrong try, to see a second one go through
                    let code = match (std::env::var("POGUE_TEST_WRONG_CODE").is_ok(), wrong) {
                        (true, false) => Some("000000".to_string()),
                        _ => code,
                    };
                    println!("code: {code:?}");
                    let _ = reply.send(code);
                }
                Event::Ui(UiEvent::NetPaired { ok, tries, .. }) => println!("paired: {ok} ({tries} tries left)"),
                Event::Ui(UiEvent::NetReceived(r)) => {
                    if let Some(t) = &received {
                        let _ = t.send(*r);
                    }
                }
                Event::Ui(_) => {}
            }
        }
    });
    let ctx = Ctx::for_test(tx);
    // cancelled after this many seconds, as the notice's Cancel does
    match std::env::var("POGUE_TEST_CANCEL_AFTER").ok().and_then(|v| v.parse::<f64>().ok()) {
        Some(secs) => {
            let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let f = flag.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs_f64(secs));
                println!("cancelling");
                f.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            ctx.with_cancel(flag)
        }
        None => ctx,
    }
}

pub fn receive(args: &[String]) -> i32 {
    let code_file = args.first().cloned().unwrap_or_else(|| "/tmp/pogue-code".into());
    let policy = match args.iter().position(|a| a == "--policy").and_then(|i| args.get(i + 1)).map(String::as_str) {
        Some("newer") => crate::bundle::SavesPolicy::Newer,
        Some("skip") => crate::bundle::SavesPolicy::Skip,
        _ => crate::bundle::SavesPolicy::Replace,
    };
    let settings = crate::settings::Settings::load();
    let name = super::computer_name(&settings);
    let svc = match super::Service::start(&name, super::discover::Shown { offers: true, player: false }, &super::lobby::Hub::new(), std::sync::Arc::new(|| {})) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    println!("receiving as {name} on port {} ({})", svc.port, super::identity::short(&svc.id.fingerprint()));
    loop {
        let Ok(ev) = svc.events.recv() else { return 1 };
        let (inc, resumed) = match ev {
            super::Event::Offer(i) => (i, false),
            super::Event::Resume(i) => (i, true),
            _ => continue,
        };
        println!("offer from {} ({}): {}", inc.name, if inc.trusted { "trusted" } else { "not trusted" },
                 inc.offer.games.iter().map(|g| format!("{} [{} {}B saves {}B]", g.title, g.kind, g.size, g.saves)).collect::<Vec<_>>().join(", "));
        println!("along: {}; unchecked: {}; refused: {}", super::parts::shown(&inc.parts.take).iter().map(|(n, s)| format!("{n} {s}B")).collect::<Vec<_>>().join(", "),
                 inc.parts.names_unchecked(), inc.parts.names_refused());
        let choice = match &inc.resume {
            Some(st) => st.choice.clone(),
            None => super::receive::Choice {
                games: inc.offer.games.iter().zip(&inc.here).map(|(g, h)| (g.id.clone(), match h {
                    Some(_) if g.saves > 0 => Want::Saves,
                    Some(_) => Want::None,
                    None if inc.offer.what == "saves" => Want::None,
                    None => Want::All,
                })).collect(),
                titles: inc.offer.games.iter().map(|g| (g.id.clone(), g.title.clone())).collect(),
                saves: policy,
                base: crate::paths::games_dir(),
                parts: inc.parts.take.clone(),
                launcher: false,
                trust: std::env::var("POGUE_TEST_TRUST").is_ok(),
            },
        };
        let code = (!inc.trusted && !resumed).then(super::pair::new_code);
        if let Some(c) = &code {
            let _ = std::fs::write(&code_file, c);
        }
        let session = inc.session.lock().unwrap().take().expect("session");
        let (rtx, rrx) = std::sync::mpsc::channel();
        let ctx = printing_ctx(None, Some(rtx));
        let r = super::receive::run(&ctx, svc.id.clone(), inc.info(), session, choice, code);
        let _ = std::fs::remove_file(&code_file);
        println!("received: {r:?}");
        if r.is_ok() {
            if let Ok(rec) = rrx.recv_timeout(Duration::from_secs(5)) {
                let rt = crate::runtime::Runtime::current(&crate::settings::Settings::load());
                println!("installed: {:?}", super::receive::install(&ctx, &rt, rec));
            }
        }
        if std::env::var("POGUE_TEST_ONCE").is_ok() {
            std::thread::sleep(Duration::from_millis(300));
            return if r.is_ok() { 0 } else { 1 };
        }
    }
}

pub fn send(args: &[String]) -> i32 {
    let (Some(to), Some(code_file)) = (args.first(), args.get(1)) else {
        eprintln!("usage: pogue --net-test-send NAME CODE-FILE [--saves] [--saves-only] ID...");
        return 2;
    };
    let saves = args.iter().any(|a| a == "--saves");
    let saves_only = args.iter().any(|a| a == "--saves-only");
    let ids: Vec<&String> = args[2..].iter().filter(|a| !a.starts_with("--")).collect();
    let settings = crate::settings::Settings::load();
    let rt = crate::runtime::Runtime::current(&settings);
    let mut apps = crate::apps::load(&rt).unwrap_or_default();
    apps.extend(super::lobby::library().into_iter().filter(|a| a.other.is_some() && !a.id().starts_with("win:")));
    apps.extend(crate::wingames::load_all().iter().map(|g| crate::others::to_app(&crate::others::from_wingame(g))));
    let chosen: Vec<crate::apps::App> = ids.iter().filter_map(|id| apps.iter().find(|a| a.id() == **id).cloned()).collect();
    if chosen.len() != ids.len() {
        eprintln!("not found: {:?} (have {:?})", ids, apps.iter().map(|a| a.id()).collect::<Vec<_>>());
        return 1;
    }
    let name = super::computer_name(&settings);
    let svc = match super::Service::start(&name, super::discover::Shown { offers: false, player: false }, &super::lobby::Hub::new(), std::sync::Arc::new(|| {})) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let start = Instant::now();
    let peer = loop {
        if let Some(p) = svc.peers().into_iter().find(|p| p.name == *to) {
            break p;
        }
        if start.elapsed() > Duration::from_secs(20) {
            eprintln!("{to} not found; found {:?}", svc.peers().iter().map(|p| &p.name).collect::<Vec<_>>());
            return 1;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    println!("found {} at {:?}", peer.name, peer.addrs);
    let ctx = printing_ctx(Some(code_file.clone()), None);
    let req = super::send::Request { peer, apps: chosen, saves, saves_only, name };
    let r = super::send::run(&ctx, &rt, svc.id.clone(), req);
    println!("sent: {r:?}");
    std::thread::sleep(Duration::from_millis(300));
    if r.is_ok() { 0 } else { 1 }
}

/// `pogue --net-test-play`: a Pogue without its window that plays together with others as standard input says, one order a
/// line, each answered with one line of JSON. Games it gets are set up at once.
pub fn play() -> i32 {
    use super::lobby::{self, Happened, Hub, Invitation};
    use std::io::BufRead;
    use std::sync::{atomic::AtomicBool, Arc, Mutex};
    let settings = crate::settings::Settings::load();
    let hub = Hub::new();
    hub.set_library(&lobby::library());
    let shown = super::discover::Shown { offers: settings.takes_offers(), player: settings.visible_to_players() };
    // (a computer in arcade mode takes that mode's orders too: "arcade", then one)
    let mode = crate::arcade::is_on().then(|| crate::arcade::Mode::start(Some(hub.clone()), false, || {}));
    let _service = match super::Service::start(&super::shown_name(&settings), shown, &hub, Arc::new(|| {})) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let accepted: Arc<Mutex<Option<Invitation>>> = Default::default();
    let fetched: Arc<Mutex<Option<Result<String, String>>>> = Default::default();
    let mut stop = Arc::new(AtomicBool::new(false));
    let mut happened: Vec<String> = Vec::new();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let words: Vec<&str> = line.split('\t').collect();
        let arg = words.get(1).copied().unwrap_or_default();
        let around = hub.around(true);
        let id = |name: &str| around.iter().find(|(_, s)| s.card.name == name).map(|(p, _)| p.id.clone()).unwrap_or_default();
        for h in hub.happened() {
            happened.push(match h {
                Happened::Invited(i) => format!("invited by {} to {}", i.name, i.game.title),
                Happened::Start(id) => format!("start {id}"),
                Happened::Out(why) => format!("out: {why}"),
            });
        }
        let said = match words[0] {
            "arcade" => serde_json::json!(mode.as_ref().and_then(|m| Some(crate::arcade::order(m.arcade.as_ref().ok()?, &m.shown, &hub.names(), arg)))),
            "play" => serde_json::json!(lobby::library().iter().find(|a| a.id() == arg).map(|a| {
                crate::play::start_with(a, false, None, &words[2..].iter().map(|w| w.to_string()).collect::<Vec<_>>())
            })),
            "library" => serde_json::json!(lobby::library().iter().map(|a| a.id()).collect::<Vec<_>>()),
            "around" => serde_json::json!(around.iter().map(|(p, s)| serde_json::json!({"name": s.card.name, "playing": s.card.playing, "picture": s.picture.is_some(),
                "computer": p.name, "offers": p.offers, "room": s.card.room.as_ref().map(|r| &r.1.title)})).collect::<Vec<_>>()),
            "open" => serde_json::json!(lobby::library().iter().find(|a| a.id() == arg).map(|a| hub.open(a))),
            "close" => { hub.close(); true.into() }
            "invite" => { hub.invite(&id(arg)); true.into() }
            "uninvite" => { hub.uninvite(&id(arg)); true.into() }
            "away" => { hub.send_away(&id(arg)); true.into() }
            "start" => serde_json::json!(hub.start()),
            "host" => serde_json::json!(hub.hosting().map(|h| serde_json::json!({"files": format!("{:?}", h.files), "room": h.room,
                "invited": h.invited.iter().map(|i| serde_json::json!([i.name, format!("{:?}", i.answer), i.download])).collect::<Vec<_>>()}))),
            "seats" => serde_json::json!(hub.visiting().map(|v| v.seats).unwrap_or_else(|| hub.seats())),
            "standing" => serde_json::json!(hub.visiting().map(|v| format!("{:?}", v.standing))),
            "invites" => serde_json::json!(hub.invites().iter().map(|i| serde_json::json!([i.name, i.game.title, i.size, i.parts.as_ref().map(|p| serde_json::json!({"along": super::parts::shown(&p.take), "unchecked": p.names_unchecked(), "refused": p.names_refused()}))])).collect::<Vec<_>>()),
            "accept" => {
                let i = hub.invites().first().and_then(|i| hub.accept(&i.room.clone()));
                let some = i.is_some();
                *accepted.lock().unwrap() = i;
                some.into()
            }
            "decline" => { if let Some(i) = hub.invites().first() { hub.decline(&i.room) }; true.into() }
            "ignore" => serde_json::json!(hub.invites().first().map(|i| hub.ignore(&i.room, arg.parse().ok()))),
            "unignore" => serde_json::json!(super::ignore::list().iter().map(|i| super::ignore::remove(&i.id)).collect::<Vec<_>>()),
            "join" => match around.iter().find(|(_, s)| s.card.name == arg).and_then(|(p, s)| Some((p.id.clone(), s.card.room.clone()?))) {
                Some((id, (room, game))) => { hub.join(&id, &room, &game); true.into() }
                None => false.into(),
            },
            "ready" => { hub.set_ready(true); true.into() }
            "leave" => { hub.leave(); true.into() }
            // the last invite accepted, or another's as it was written down ("steal"), to see that it is refused
            "fetch" | "steal" => {
                let inv = if words[0] == "steal" { serde_json::from_str(arg).ok() } else { accepted.lock().unwrap().clone() };
                let (hub, to) = (hub.clone(), fetched.clone());
                stop = Arc::new(AtomicBool::new(false));
                let stop = stop.clone();
                *to.lock().unwrap() = None;
                std::thread::spawn(move || {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let ctx = Ctx::watched(tx, stop);
                    let mut r = inv.ok_or("nothing was accepted".to_string()).and_then(|i| lobby::fetch(&ctx, &hub, &i));
                    drop(ctx);
                    for (_, e) in rx {
                        if let Event::Ui(UiEvent::NetReceived(rec)) = e {
                            let rt = crate::runtime::Runtime::current(&crate::settings::Settings::load());
                            r = super::receive::install(&Ctx::quiet(), &rt, *rec);
                        }
                    }
                    hub.set_library(&lobby::library());
                    *to.lock().unwrap() = Some(r);
                });
                true.into()
            }
            "invitation" => serde_json::json!(accepted.lock().unwrap().as_ref().map(|i| serde_json::to_string(i).unwrap())),
            "stop" => { stop.store(true, std::sync::atomic::Ordering::SeqCst); true.into() }
            "fetched" => serde_json::json!(fetched.lock().unwrap().clone().map(|r| r.unwrap_or_else(|e| format!("failed: {e}")))),
            "happened" => serde_json::json!(happened),
            "hand-over" => { hub.hand_over(); true.into() }
            other => format!("no such order: {other}").into(),
        };
        println!("{said}");
    }
    0
}
