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
    let svc = match super::Service::start(&name, true, std::sync::Arc::new(|| {})) {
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
                runners: inc.runners.iter().take(1).map(|r| r.kind.clone()).collect(),
                dosbox: inc.dosbox.is_some(),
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
    apps.extend(crate::wingames::load_all().iter().map(|g| crate::others::to_app(&crate::others::from_wingame(g))));
    let chosen: Vec<crate::apps::App> = ids.iter().filter_map(|id| apps.iter().find(|a| a.id() == **id).cloned()).collect();
    if chosen.len() != ids.len() {
        eprintln!("not found: {:?} (have {:?})", ids, apps.iter().map(|a| a.id()).collect::<Vec<_>>());
        return 1;
    }
    let name = super::computer_name(&settings);
    let svc = match super::Service::start(&name, false, std::sync::Arc::new(|| {})) {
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
