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
                Event::Ui(UiEvent::NetTakenOver) => println!("the first one is over"),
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
    let svc = match super::Service::start(&name, super::discover::Shown { offers: true, player: false, family: false, gives: false }, &super::lobby::Hub::new(), std::sync::Arc::new(|| {})) {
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
        let (id, code_file) = (svc.id.clone(), code_file.clone());
        let work = move || {
            let r = super::receive::run(&ctx, id, inc.info(), session, choice, code);
            let _ = std::fs::remove_file(&code_file);
            println!("received: {r:?}");
            if r.is_ok() {
                if let Ok(rec) = rrx.recv_timeout(Duration::from_secs(5)) {
                    // (as when other jobs come first)
                    std::thread::sleep(Duration::from_secs(std::env::var("POGUE_TEST_INSTALL_AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(0)));
                    let rt = crate::runtime::Runtime::current(&crate::settings::Settings::load());
                    println!("installed: {:?}", super::receive::install(&ctx, &rt, rec));
                }
            }
            r.is_ok()
        };
        // (as in the window: others may come while one waits for its sender)
        if std::env::var("POGUE_TEST_ONCE").is_err() {
            std::thread::spawn(work);
            continue;
        }
        let ok = work();
        std::thread::sleep(Duration::from_millis(300));
        return if ok { 0 } else { 1 };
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
    let svc = match super::Service::start(&name, super::discover::Shown { offers: false, player: false, family: false, gives: false }, &super::lobby::Hub::new(), std::sync::Arc::new(|| {})) {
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
    let shown = super::discover::Shown { offers: settings.takes_offers(), player: settings.visible_to_players(), family: false, gives: super::source::gives() };
    // (a computer in arcade mode takes that mode's orders too: "arcade", then one)
    let mode = crate::arcade::is_on().then(|| crate::arcade::Mode::start(Some(hub.clone()), false, || {}));
    let service = match super::Service::start(&super::shown_name(&settings), shown, &hub, Arc::new(|| {})) {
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
    let mut family = FamilyOrders::new(&hub);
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
        service.events.try_iter().for_each(|e| family.event(e));
        let said = match words[0] {
            "family" => family.order(&service, &words[1..]),
            "source" => source(arg, words.get(2).copied().unwrap_or_default()),
            "arcade" => serde_json::json!(mode.as_ref().and_then(|m| Some(crate::arcade::order(m.arcade.as_ref().ok()?, &m.shown, &hub.names(), arg)))),
            "play" => serde_json::json!(lobby::library().iter().find(|a| a.id() == arg).map(|a| {
                crate::play::start_with(a, false, None, &words[2..].iter().map(|w| w.to_string()).collect::<Vec<_>>(), &[])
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

/// What games run on from others, for `play`: "source", then one of these. "first" and "rest" do the whole work before they answer.
fn source(order: &str, arg: &str) -> serde_json::Value {
    use super::source::{self, together};
    let ctx = Ctx::quiet();
    match order {
        "around" => source::around().len().into(),
        "has" => source::taking::Round::ask(&[arg.to_string()]).has(arg).into(),
        "first" => format!("{:?}", together::without_internet(&ctx)).into(),
        "tidy" => { super::parts::tidy_kept(std::time::Duration::ZERO); true.into() }
        "rest" => format!("{:?}", together::the_rest(&ctx)).into(),
        other => format!("no such order: {other}").into(),
    }
}

/// Shared libraries for `play`: "family", then one of these.
struct FamilyOrders {
    hub: std::sync::Arc<super::lobby::Hub>,
    asked: Vec<super::family::Asked>,
    visit: Option<super::family::Visit>,
    code: std::sync::Arc<std::sync::Mutex<Option<std::sync::mpsc::Sender<Option<String>>>>>,
    unchecked: std::sync::Arc<std::sync::Mutex<Option<(String, std::sync::mpsc::Sender<bool>)>>>,
    said: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl FamilyOrders {
    fn new(hub: &std::sync::Arc<super::lobby::Hub>) -> FamilyOrders {
        hub.family.set_can_ask(true);
        FamilyOrders { hub: hub.clone(), asked: Vec::new(), visit: None, code: Default::default(), unchecked: Default::default(), said: Default::default(), stop: Default::default() }
    }

    fn event(&mut self, e: super::Event) {
        match e {
            super::Event::Connect(a) => self.asked.push(a),
            super::Event::ConnectGone(key) => self.asked.retain(|a| a.key != key),
            _ => {}
        }
    }

    /// A job as the window has them, with what arrives set up at its end.
    fn job(&mut self, work: impl FnOnce(&Ctx, &std::sync::Arc<super::lobby::Hub>) -> Result<String, String> + Send + 'static) {
        self.stop = Default::default();
        let (hub, code, said, stop, unchecked) = (self.hub.clone(), self.code.clone(), self.said.clone(), self.stop.clone(), self.unchecked.clone());
        std::thread::spawn(move || {
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = Ctx::watched(tx, stop);
            let events = std::thread::spawn(move || {
                let mut came = Vec::new();
                for (_, e) in rx {
                    match e {
                        Event::Ui(UiEvent::NetAskCode { reply, .. }) => *code.lock().unwrap() = Some(reply),
                        Event::Ui(UiEvent::NetAskUnchecked { what, reply, .. }) => *unchecked.lock().unwrap() = Some((what, reply)),
                        Event::Ui(UiEvent::NetReceived(r)) => came.push(r),
                        _ => {}
                    }
                }
                came
            });
            let r = work(&ctx, &hub);
            drop(ctx);
            let mut all = Vec::new();
            for r in events.join().unwrap() {
                let rt = crate::runtime::Runtime::current(&crate::settings::Settings::load());
                match super::receive::install(&Ctx::quiet(), &rt, *r) {
                    Ok(t) if t.starts_with("In place now") => all.push(t),
                    Ok(_) => {}
                    Err(e) => all.push(format!("not set up: {e}")),
                }
            }
            hub.set_library(&super::lobby::library());
            hub.family.all_set_up();
            all.push(r.unwrap_or_else(|e| format!("failed: {e}")));
            said.lock().unwrap().extend(all);
        });
    }

    fn order(&mut self, service: &super::Service, words: &[&str]) -> serde_json::Value {
        use super::family;
        let arg = words.get(1).copied().unwrap_or_default();
        let peer = service.peers().into_iter().find(|p| p.name == arg);
        let known = self.hub.family.list().into_iter().find(|c| c.name == arg);
        match words.first().copied().unwrap_or_default() {
            "peers" => serde_json::json!(service.peers().iter().map(|p| &p.name).collect::<Vec<_>>()),
            "list" => serde_json::json!(self.hub.family.list().iter().map(|c| &c.name).collect::<Vec<_>>()),
            "connect" => {
                let Some(p) = peer else { return false.into() };
                self.job(move |ctx, hub| family::connect(ctx, hub, &p));
                true.into()
            }
            "asked" => serde_json::json!(self.asked.iter().map(|a| &a.name).collect::<Vec<_>>()),
            "yes" => {
                let a = self.asked.remove(0);
                let (code, session) = (super::pair::new_code(), a.session.lock().unwrap().take().unwrap());
                let c = code.clone();
                self.job(move |ctx, hub| family::accept(ctx, hub, &a.key, &a.name, session, &c));
                code.into()
            }
            "no" => {
                let a = self.asked.remove(0);
                let mut s = a.session.lock().unwrap().take().unwrap();
                super::receive::done_asking(&a.id);
                super::receive::mute(&a.id, None);
                serde_json::json!(s.ch.send_json(&super::proto::Msg::Decision(Default::default())).is_ok())
            }
            "asks-code" => self.code.lock().unwrap().is_some().into(),
            "code" => serde_json::json!(self.code.lock().unwrap().take().is_some_and(|r| r.send(Some(arg.into())).is_ok())),
            "said" => serde_json::json!(std::mem::take(&mut *self.said.lock().unwrap())),
            "look" => {
                self.visit = known.map(|c| family::Visit::begin(&self.hub, c));
                self.visit.is_some().into()
            }
            "shelf" => serde_json::json!(self.visit.as_ref().map(|v| {
                let (standing, games) = v.now();
                let here = self.hub.are_here(games.iter().map(|g| &g.game));
                serde_json::json!({"standing": format!("{standing:?}"), "games": games.iter().enumerate().map(|(n, g)| serde_json::json!({
                    "id": g.id, "title": g.title, "size": g.size, "kind": g.game.kind, "here": here.contains(&n)})).collect::<Vec<_>>()})
            })),
            "get" => {
                let Some(c) = known else { return false.into() };
                let (_, games) = self.visit.as_ref().map(|v| v.now()).unwrap_or((family::Standing::Over, Default::default()));
                let wanted: Vec<family::Shared> = games.iter().filter(|g| words[2..].contains(&g.id.as_str())).cloned().collect();
                self.job(move |ctx, hub| family::get(ctx, hub, &c, wanted));
                true.into()
            }
            "things" => serde_json::json!(self.visit.as_ref().and_then(|v| v.things()).map(|t| {
                serde_json::json!({"things": &t.0, "here": &t.1, "groups": super::parts::groups(&t.0).into_iter().map(|g| g.label).collect::<Vec<_>>()})
            })),
            "get-things" => {
                let (Some(c), Some(t)) = (known, self.visit.as_ref().and_then(|v| v.things())) else { return false.into() };
                let mut names: Vec<String> = words[2..].iter().map(|w| w.to_string()).collect();
                super::parts::with_what_they_need(&mut names, &t.0, &t.1);
                self.job(move |ctx, hub| family::get_things(ctx, hub, &c, &names));
                true.into()
            }
            "asks-unchecked" => serde_json::json!(self.unchecked.lock().unwrap().as_ref().map(|u| u.0.clone())),
            "unchecked" => serde_json::json!(self.unchecked.lock().unwrap().take().is_some_and(|(_, r)| r.send(arg == "yes").is_ok())),
            "getting" => serde_json::json!(known.map(|c| self.hub.family.getting(&c.id()).into_values().map(|g| format!("{g:?}")).collect::<Vec<_>>())),
            "giving" => serde_json::json!(self.hub.family.giving().iter().map(|g| serde_json::json!([g.name, g.title, g.progress])).collect::<Vec<_>>()),
            "stop" => { self.hub.family.giving().iter().for_each(|g| self.hub.family.stop_giving(&g.id)); true.into() }
            "cancel" => { self.stop.store(true, std::sync::atomic::Ordering::SeqCst); true.into() }
            "end" => serde_json::json!(known.map(|c| family::disconnect(&self.hub, &c))),
            "happened" => serde_json::json!(self.hub.family.happened().into_iter().map(|h| match h { family::Happened::Ended(n) => n }).collect::<Vec<_>>()),
            "arcade" if arg == "on" => serde_json::json!(crate::arcade::turn_on(Some("2468"))),
            "arcade" => serde_json::json!(crate::arcade::turn_off()),
            "nobody-here" => { self.hub.family.set_can_ask(false); true.into() }
            // anything at all, and what is answered
            "raw" => serde_json::json!(peer.map(|p| family::raw(&self.hub, &p, words[2]))),
            other => format!("no such order: {other}").into(),
        }
    }
}
