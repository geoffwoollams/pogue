//! Playing together: three Pogues without their windows, each on a computer of its own as far as they can tell (a network
//! namespace each, joined by a bridge that reaches nothing else), with a small script in place of a console's runner.
//! Where the system doesn't let a program make such networks nothing is tested.
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const FAKE: &str = r#"#!/bin/bash
case "$1" in
  info) case "$2" in *.iso) n=$(head -c 12 "$2"); printf '[{"path":"%s","name":"%s","id":"%s","system":"psp"}]\n' "$2" "$n" "$n" ;; *) echo '[]' ;; esac ;;
  version) echo "${0##*/} 1.0" ;;
  saves) echo '{"saves":[],"shared":false}' ;;
  *) echo '[]' ;;
esac
"#;

/// One of the computers.
struct Station {
    name: &'static str,
    home: PathBuf,
    pid: u32,
    run: Option<(Child, ChildStdin, BufReader<ChildStdout>)>,
}

struct Net {
    dir: PathBuf,
    holders: Vec<Child>,
    all: Vec<Station>,
}

impl Drop for Net {
    fn drop(&mut self) {
        for s in &mut self.all {
            if let Some((mut c, ..)) = s.run.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        for h in &mut self.holders {
            let _ = h.kill();
            let _ = h.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn run(cmd: &mut Command) -> String {
    let o = cmd.output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(o.status.success(), "{cmd:?}: {said}");
    said
}

/// This test alone once more, where it may make networks. False: it ran there.
fn inside(test: &str) -> bool {
    if std::env::var_os("LOBBY_TEST_INSIDE").is_some() {
        return true;
    }
    let can = Command::new("unshare").args(["-Urnm", "ip", "link", "add", "b0", "type", "bridge"]).output();
    if !can.is_ok_and(|o| o.status.success()) {
        eprintln!("no networks can be made here: nothing was tested");
        return false;
    }
    let said = Command::new("unshare").arg("-Urnm").arg(std::env::current_exe().unwrap()).args([test, "--exact", "--nocapture"])
        .env("LOBBY_TEST_INSIDE", "1").output().unwrap();
    assert!(said.status.success(), "{}{}", String::from_utf8_lossy(&said.stdout), String::from_utf8_lossy(&said.stderr));
    false
}

impl Net {
    fn new(name: &str) -> Net {
        let dir = std::env::temp_dir().join(format!("pogue-lobby-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("srv/t")).unwrap();
        std::fs::write(dir.join("srv/t/ppsspp-pogue"), FAKE).unwrap();
        std::fs::set_permissions(dir.join("srv/t/ppsspp-pogue"), std::fs::Permissions::from_mode(0o755)).unwrap();
        run(Command::new("tar").arg("-cJf").arg(dir.join("srv/psp.tar")).arg("-C").arg(dir.join("srv/t")).arg("."));
        let hash = run(Command::new("sha256sum").arg(dir.join("srv/psp.tar")))[..64].to_string();
        std::fs::write(dir.join("srv/psp.list"), format!("runtime v1 {hash} 0 {}\n", dir.join("srv/psp.tar").display())).unwrap();
        let ip = |args: &[&str]| run(Command::new("ip").args(args));
        ip(&["link", "add", "b0", "type", "bridge"]);
        ip(&["link", "set", "b0", "up"]);
        let mut net = Net { dir, holders: Vec::new(), all: Vec::new() };
        for (n, name) in ["Ana", "Ben", "Cleo"].into_iter().enumerate() {
            let holder = Command::new("unshare").args(["-n", "sleep", "600"]).spawn().unwrap();
            let pid = holder.id();
            net.holders.push(holder);
            let own = std::fs::read_link("/proc/self/ns/net").unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while std::fs::read_link(format!("/proc/{pid}/ns/net")).is_ok_and(|l| l == own) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            ip(&["link", "add", &format!("v{n}"), "type", "veth", "peer", "name", "eth0", "netns", &pid.to_string()]);
            ip(&["link", "set", &format!("v{n}"), "master", "b0", "up"]);
            let there = |args: &[&str]| run(Command::new("nsenter").args(["-t", &pid.to_string(), "-n", "ip"]).args(args));
            there(&["addr", "add", &format!("10.77.0.{}/24", n + 1), "brd", "+", "dev", "eth0"]);
            there(&["link", "set", "lo", "up"]);
            there(&["link", "set", "eth0", "up"]);
            there(&["route", "add", "default", "dev", "eth0"]);
            let home = net.dir.join(name);
            for d in ["run", "games", ".config/pogue"] {
                std::fs::create_dir_all(home.join(d)).unwrap();
            }
            std::fs::set_permissions(home.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
            net.all.push(Station { name, home, pid, run: None });
        }
        net
    }
}

impl Station {
    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new("nsenter");
        c.args(["-t", &self.pid.to_string(), "-n", env!("CARGO_BIN_EXE_pogue")]).args(args).env_clear().env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", &self.home).env("XDG_RUNTIME_DIR", self.home.join("run")).env("LANG", "C").env("POGUE_NO_FOCUS", "1")
            .env("POGUE_TEST_ARCADE_PORT", "0").env("POGUE_TEST_TOLD", self.home.join("told")).env("POGUE_TEST_PSP_LIST", self.home.parent().unwrap().join("srv/psp.list"));
        c
    }

    /// Sit down: shown to others or not.
    fn open(&mut self, shown: bool) {
        // (one that is shown, and lets nobody send it games: no computer's name anywhere)
        let settings = format!(r#"{{"gamertag":"{}","player_visible":{shown},"network_visible":false}}"#, self.name);
        std::fs::write(self.home.join(".config/pogue/settings.json"), settings).unwrap();
        self.start(&[]);
    }

    /// A computer in arcade mode, whose visitor has time.
    fn arcade(&mut self, together: bool, env: &[(&str, &str)]) {
        std::fs::create_dir_all(self.home.join(".config/pogue/arcade")).unwrap();
        std::fs::write(self.home.join(".config/pogue/arcade/pogue.json"), format!(r#"{{"name":"{} PC","together":{together}}}"#, self.name)).unwrap();
        run(self.pogue(&["--test-arcade", "2468"]).stdin(Stdio::null()));
        self.start(env);
        self.visitor();
        self.told();
    }

    /// Another visitor sits down, and says who they are.
    fn visitor(&mut self) {
        self.say("arcade\tnew 600");
        self.until("arcade\tstatus", |v| v.as_str().unwrap().contains(r#""locked":false"#));
        // (the games hear of it a moment later)
        std::thread::sleep(Duration::from_millis(700));
        let name = self.name;
        self.say(&format!("arcade\tname {name}"));
    }

    /// What the owner's desk was told since the last time.
    fn told(&self) -> Vec<Value> {
        let all = std::fs::read_to_string(self.home.join("told")).unwrap_or_default();
        let _ = std::fs::remove_file(self.home.join("told"));
        all.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn start(&mut self, env: &[(&str, &str)]) {
        let mut c = self.pogue(&["--net-test-play"]).envs(env.iter().copied()).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (i, o) = (c.stdin.take().unwrap(), BufReader::new(c.stdout.take().unwrap()));
        self.run = Some((c, i, o));
    }

    fn quit(&mut self) {
        let (mut c, i, _) = self.run.take().unwrap();
        drop(i);
        c.wait().unwrap();
    }

    fn say(&mut self, order: &str) -> Value {
        let (_, i, o) = self.run.as_mut().unwrap();
        writeln!(i, "{order}").unwrap();
        let mut line = String::new();
        o.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("{order}: {line:?}"))
    }

    /// Ask until it is so.
    fn until(&mut self, order: &str, is: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(40);
        loop {
            let v = self.say(order);
            if is(&v) {
                return v;
            }
            assert!(Instant::now() < end, "{}: {order}: {v}", self.name);
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// A game of this name in the library, of so many bytes, in a folder with something of the player's own beside it.
    fn game(&self, name: &str, size: usize) -> PathBuf {
        run(&mut self.pogue(&["--test-psp-setup"]));
        let iso = self.home.join(format!("games/{name}.iso"));
        let mut data = name.as_bytes().to_vec();
        data.extend((0..size).map(|n| (n * 7 + n / 251) as u8));
        std::fs::write(&iso, data).unwrap();
        std::fs::write(self.home.join("games/private.txt"), "mine").unwrap();
        run(&mut self.pogue(&["--test-psp-add", &iso.display().to_string()]));
        iso
    }

    fn sees(&mut self, who: &str) {
        self.until("around", |v| v.as_array().unwrap().iter().any(|p| p["name"] == who && p["picture"] == true));
    }

    fn received(&self) -> PathBuf {
        self.home.join("Games/Pogue")
    }
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().is_dir() { out.extend(files(&e.path())) } else { out.push(e.path()) }
    }
    out
}

/// Seen by name, an invite with the game's files, everybody ready, and started for all: while somebody who isn't shown is
/// never seen, and one who wasn't invited gets nothing.
#[test]
fn invited_downloaded_and_started() {
    if !inside("invited_downloaded_and_started") {
        return;
    }
    let mut net = Net::new("whole");
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    let iso = ana.game("Kites 000001", 3_000_000);
    for s in [&mut *ana, &mut *ben] {
        s.open(true);
    }
    cleo.open(false);
    ana.sees("Ben");
    ben.sees("Ana");
    cleo.sees("Ana");
    let seen = ana.say("around");
    assert_eq!(seen.as_array().unwrap().len(), 1, "{seen}");
    assert_eq!(seen[0]["computer"], "Ben", "{seen}");
    assert_eq!(seen[0]["offers"], false);

    ana.say("open\tpsp:kites-000001");
    ana.until("host", |v| v["files"].as_str().unwrap().starts_with("Yes(3000012"));
    ana.say("invite\tBen");
    ana.until("host", |v| v["invited"][0][1] == "Waiting");
    let invited = ben.until("invites", |v| !v[0][3].is_null());
    assert_eq!((&invited[0][1], &invited[0][2]), (&"Kites 000001".into(), &3000012.into()));
    assert_eq!((&invited[0][3]["along"][0][0], &invited[0][3]["unchecked"]), (&"What PSP games run on".into(), &"".into()), "it is as published");
    // nothing comes by itself
    assert!(files(&ben.received()).is_empty());
    ben.say("accept");
    ben.until("seats", |v| v.as_array().unwrap().len() == 2 && v[1]["here"] == false);
    ben.say("ready");
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(ana.say("seats")[1]["ready"], false, "ready without the game");

    // somebody else with that very invite, and then the one it is for
    let stolen = ben.say("invitation").as_str().unwrap().to_string();
    cleo.say(&format!("steal\t{stolen}"));
    let said = cleo.until("fetched", |v| !v.is_null());
    assert!(said.as_str().unwrap().contains("this invite isn't open any more"), "{said}");
    let wrong = stolen.replacen(r#""key":""#, r#""key":"0"#, 1);
    let mut wrong: Value = serde_json::from_str(&wrong).unwrap();
    wrong["key"] = "0".repeat(32).into();
    ben.say(&format!("steal\t{wrong}"));
    let other = ben.until("fetched", |v| !v.is_null());
    assert_eq!(said, other, "both are told the same");
    ben.say("fetch");
    let said = ben.until("fetched", |v| !v.is_null());
    assert!(!said.as_str().unwrap().starts_with("failed"), "{said}");
    let got = files(&ben.received());
    assert_eq!(got.len(), 1, "only the game: {got:?}");
    assert!(std::fs::read(&got[0]).unwrap() == std::fs::read(&iso).unwrap());
    ana.until("host", |v| v["invited"][0][2] == 1.0);

    ben.until("seats", |v| v[1]["here"] == true);
    ben.say("ready");
    ana.until("seats", |v| v[1]["ready"] == true && v[1]["runner"] != "");
    assert_eq!(ana.say("start"), "psp:kites-000001");
    ben.until("happened", |v| v.as_array().unwrap().iter().any(|h| h == "start psp:kites-000001"));
    // the lobby outlives the window it was opened in
    ana.say("hand-over");
    ana.quit();
    ana.start(&[]);
    ana.until("seats", |v| v.as_array().unwrap().len() == 2);
    ana.say("close");
    ben.until("happened", |v| v.as_array().unwrap().iter().any(|h| h.as_str().unwrap().starts_with("out: ")));
}

/// Somebody ignored is told no once, and nothing of theirs is shown until the time is over.
#[test]
fn ignored_for_a_time() {
    if !inside("ignored_for_a_time") {
        return;
    }
    let mut net = Net::new("ignored");
    let [ana, ben, _] = &mut net.all[..] else { unreachable!() };
    ana.game("Kites 000001", 3000);
    for s in [&mut *ana, &mut *ben] {
        s.open(true);
    }
    ana.sees("Ben");
    ben.sees("Ana");
    ana.say("open\tpsp:kites-000001");
    ana.until("host", |v| v["files"].as_str().unwrap().starts_with("Yes("));
    let waiting = |v: &Value| v["invited"][0][1] == "Waiting";
    for time in ["12", "forever"] {
        ana.say("invite\tBen");
        ben.until("invites", |v| v.as_array().unwrap().len() == 1);
        assert_eq!(ben.say(&format!("ignore\t{time}")), serde_json::json!({"Ok": null}));
        assert_eq!(ben.say("invites"), serde_json::json!([]));
        ana.until("host", |v| v["invited"][0][1] == "Declined");
        ana.say("invite\tBen");
        ana.until("host", waiting);
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(ben.say("invites"), serde_json::json!([]), "ignored for {time}");
        ana.say("uninvite\tBen");
        if time == "forever" {
            // (kept: also after the next start)
            ben.quit();
            ben.start(&[]);
            assert_eq!(ben.say("unignore"), serde_json::json!([{"Ok": null}]));
            ana.sees("Ben");
            ben.sees("Ana");
        } else {
            std::thread::sleep(Duration::from_secs(12));
        }
    }
    ana.say("invite\tBen");
    ben.until("invites", |v| v.as_array().unwrap().len() == 1);
}

/// Visitors at computers in arcade mode invite each other, and each thing is told to the owner's desk once, by the computer
/// where it was done.
#[test]
fn visitors_play_together() {
    use serde_json::json;
    if !inside("visitors_play_together") {
        return;
    }
    let mut net = Net::new("arcade");
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    let game = "Kites 000001";
    for s in [&*ana, &*ben] {
        s.game(game, 1000);
    }
    let one = |what: &str, who: &str, name: &str| json!({"what": what, who: name, "game": game});
    ana.arcade(true, &[]);
    ben.arcade(true, &[("POGUE_TEST_INVITE_LIFE", "6")]);
    // (a player at home sees none of them, and they don't see this one)
    cleo.open(true);
    ana.sees("Ben");
    ben.sees("Ana");
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(cleo.say("around"), json!([]));
    assert_eq!(ana.say("around").as_array().unwrap().len(), 1);
    ana.told();
    ben.told();

    // invited, accepted, started for both, and left. No files go along
    ana.say("open\tpsp:kites-000001");
    ana.say("invite\tBen");
    ana.until("host", |v| v["invited"][0][1] == "Waiting" && v["files"] == "No(\"\")");
    ben.until("invites", |v| v[0].as_array().is_some_and(|v| v[..3] == [json!("Ana"), json!(game), json!(0)]));
    ben.say("accept");
    ben.until("standing", |v| v == "In");
    ben.say("ready");
    ana.until("seats", |v| v[1]["ready"] == true);
    assert_eq!(ana.say("start"), "psp:kites-000001");
    ben.until("happened", |v| v.as_array().unwrap().iter().any(|h| h == "start psp:kites-000001"));
    ana.say("play\tpsp:kites-000001\tBen");
    let end = Instant::now() + Duration::from_secs(20);
    while !std::fs::read_to_string(ana.home.join("told")).unwrap_or_default().contains("ended") {
        assert!(Instant::now() < end, "the game's end isn't told: {:?}", ana.told());
        std::thread::sleep(Duration::from_millis(100));
    }
    // a new name shows in the lobby at once; one that is taken gets a number
    assert_eq!(ben.say("arcade\tname ANA"), "ANA 2 / ANA 2");
    ana.until("seats", |v| v[1]["name"] == "ANA 2");
    assert_eq!(ana.say("arcade\tname Anahera"), "Anahera / Anahera");
    ben.until("seats", |v| v.to_string().contains("Anahera"));
    ben.say("arcade\tname Ben");
    ana.say("arcade\tname Ana");
    ana.until("seats", |v| v[1]["name"] == "Ben");
    ben.until("seats", |v| !v.to_string().contains("Anahera"));
    for s in [&*ana, &*ben] {
        let all: Vec<Value> = s.told();
        let rest: String = all.iter().filter(|t| t["what"] != "renamed").map(|t| t.to_string() + "\n").collect();
        assert_eq!(all.iter().filter(|t| t["what"] == "renamed").count(), 2);
        std::fs::write(s.home.join("told"), rest).unwrap();
    }
    ben.say("leave");
    ana.until("seats", |v| v.as_array().unwrap().len() == 1);
    ana.say("close");
    let told = ana.told();
    assert_eq!(told[..3], [one("lobby_opened", "game", game), json!({"what": "invited", "to": ["Ben"], "game": game}),
                           json!({"what": "launched", "game": game, "kind": "psp", "with": ["Ben"]})]);
    assert_eq!((told.len(), told[3]["what"].as_str(), &told[4]), (5, Some("ended"), &one("lobby_closed", "game", game)), "{told:?}");
    assert_eq!(ben.told(), [one("accepted", "from", "Ana"), one("joined", "host", "Ana"), one("left", "host", "Ana")]);

    // declined; taken back; sent away; and run out by itself
    ana.say("open\tpsp:kites-000001");
    ana.told();
    let invited = json!({"what": "invited", "to": ["Ben"], "game": game});
    let mut ask = |ana: &mut Station, ben: &mut Station| {
        ana.say("invite\tBen");
        ana.until("host", |v| v["invited"][0][1] == "Waiting");
        ben.until("invites", |v| v.as_array().unwrap().len() == 1);
        assert_eq!(ana.told(), std::slice::from_ref(&invited));
    };
    ask(ana, ben);
    ben.say("decline");
    ana.until("host", |v| v["invited"][0][1] == "Declined");
    assert_eq!(ben.told(), [one("declined", "from", "Ana")]);
    ask(ana, ben);
    ana.say("uninvite\tBen");
    ben.until("invites", |v| *v == json!([]));
    assert_eq!(ana.told(), [json!({"what": "withdrawn", "to": ["Ben"], "game": game})]);
    ask(ana, ben);
    ben.say("accept");
    ben.until("standing", |v| v == "In");
    ana.say("away\tBen");
    ben.until("standing", |v| v.as_str().unwrap().starts_with("Out"));
    ben.say("leave");
    assert_eq!(ana.told(), [one("removed", "who", "Ben")]);
    assert_eq!(ben.told(), [one("accepted", "from", "Ana"), one("joined", "host", "Ana")]);
    ask(ana, ben);
    std::thread::sleep(Duration::from_secs(8));
    assert_eq!(ben.say("invites"), json!([]));
    assert_eq!(ben.told(), [one("expired", "from", "Ana")]);

    // a session ends: with it the lobby, its invites and those that waited; and a locked computer has nobody at it
    ask(ana, ben);
    ben.say("arcade\tend");
    ana.until("host", |v| v["invited"][0][1] == "Declined");
    assert_eq!(ben.told(), [one("expired", "from", "Ana")]);
    ana.say("invite\tBen");
    ana.until("host", |v| v["invited"][0][1].as_str().unwrap().starts_with("Failed"));
    ana.until("around", |v| *v == json!([]));
    assert_eq!(ana.told(), Vec::<Value>::new());
    ben.visitor();
    ana.sees("Ben");
    ben.told();
    ask(ana, ben);
    ana.say("arcade\tend");
    ben.until("invites", |v| *v == json!([]));
    assert_eq!(ana.told(), [json!({"what": "withdrawn", "to": ["Ben"], "game": game}), one("lobby_closed", "game", game)]);
    assert_eq!(ben.told(), Vec::<Value>::new());
    ana.quit();
    ben.quit();

    // where the owner doesn't allow it nobody is seen
    ana.arcade(true, &[]);
    ben.arcade(false, &[]);
    std::thread::sleep(Duration::from_secs(8));
    assert_eq!(ana.say("around"), json!([]));
}

/// Everything that visitors do is in the desk's log, once, with who did it: also what happened while the desk was closed.
#[test]
fn the_desk_hears_it_all() {
    use pogue_arcade_protocol::events::What;
    use pogue_arcade_protocol::message::{Command as Order, Player};
    use pogue_arcade_protocol::owner::{Console, Link};
    if !inside("the_desk_hears_it_all") {
        return;
    }
    let mut net = Net::new("desk");
    run(Command::new("ip").args(["addr", "add", "10.77.0.100/24", "brd", "+", "dev", "b0"]));
    run(Command::new("ip").args(["link", "set", "lo", "up"]));
    let dir = net.dir.join("desk");
    let open = || Console::open(&dir, "Desk", std::sync::Arc::new(|| {})).unwrap();
    let [ana, ben, _] = &mut net.all[..] else { unreachable!() };
    let game = "Kites 000001".to_string();
    ana.game(&game, 1000);
    ben.game(&game, 1000);
    ana.arcade(true, &[]);
    ben.arcade(true, &[]);
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(40);
        while !done() {
            assert!(Instant::now() < end, "it never came: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let desk = open();
    for (s, at) in [(&mut *ana, "10.77.0.1"), (&mut *ben, "10.77.0.2")] {
        let said = s.say("arcade\tpair");
        let (code, port) = said.as_str().unwrap().split_once(' ').unwrap();
        desk.pair(&format!("{at}:{port}"), code).unwrap();
    }
    wait("both", &|| desk.stations().len() == 2 && desk.stations().iter().all(|s| s.link == Link::Connected && s.status.is_some()));
    ana.sees("Ben");
    ben.sees("Ana");
    let key = |desk: &Console, name: &str| desk.stations().iter().find(|s| s.status.as_ref().is_some_and(|s| s.name.starts_with(name))).unwrap().key;
    // (who, what) as the log has it, since the last time
    let mut read = 0;
    let mut news = |desk: &Console, of: &[(&str, What)]| {
        let all = || desk.log().read(|l| l.iter().filter(|e| !matches!(e.what, What::WentAway | What::CameBack | What::Lost { .. })).map(|e| (e.player.clone(), e.what.clone())).collect::<Vec<_>>());
        wait(&format!("{of:?} in {:?}", &all()[read.min(all().len())..]), &|| of.iter().all(|(who, w)| all()[read.min(all().len())..].iter().any(|e| e.0 == *who && e.1 == *w)));
        std::thread::sleep(Duration::from_secs(3));
        let new = all().split_off(read);
        for (who, w) in of {
            assert_eq!(new.iter().filter(|e| e.0 == *who && e.1 == *w).count(), of.iter().filter(|o| o.0 == *who && o.1 == *w).count(), "{who} {w:?} in {new:?}");
        }
        let rest: Vec<_> = new.iter().filter(|e| !of.iter().any(|(who, w)| e.0 == *who && e.1 == *w)).cloned().collect();
        read += new.len();
        rest
    };
    // (the sessions of before)
    news(&desk, &[]);

    // both invite each other: whatever is told is told by the one who did it
    let invite = |from: &mut Station, to: &mut Station| {
        let (a, b) = (from.name, to.name);
        from.say("open\tpsp:kites-000001");
        from.say(&format!("invite\t{b}"));
        to.until("invites", |v| v.as_array().unwrap().len() == 1);
        to.say("accept");
        to.until("standing", |v| v == "In");
        to.say("leave");
        from.until("seats", |v| v.as_array().unwrap().len() == 1);
        from.say("close");
        [(a, What::LobbyOpened { game: game.clone() }), (a, What::Invited { to: vec![b.into()], game: game.clone() }), (a, What::LobbyClosed { game: game.clone() }),
         (b, What::Accepted { from: a.into(), game: game.clone() }), (b, What::Joined { host: a.into(), game: game.clone() }), (b, What::Left { host: a.into(), game: game.clone() })]
    };
    let mut told = invite(ana, ben).to_vec();
    told.extend(invite(ben, ana));
    assert_eq!(news(&desk, &told), []);

    // the same with the desk closed meanwhile
    drop(desk);
    let mut told = invite(ana, ben).to_vec();
    ben.say("play\tpsp:kites-000001\tAna");
    std::thread::sleep(Duration::from_secs(8));
    ben.say("arcade\tname Moana");
    told.push(("Ben", What::Renamed { from: "Ben".into(), to: "Moana".into(), by_desk: false }));
    told.push(("Ben", What::Launched { game: game.clone(), kind: "psp".into(), with: vec!["Ana".into()] }));
    let desk = open();
    wait("the desk again", &|| desk.stations().iter().all(|s| s.link == Link::Connected));
    let rest = news(&desk, &told);
    assert!(rest.iter().all(|(who, w)| who == "Ben" && matches!(w, What::Ended { .. })) && rest.len() == 1, "{rest:?}");

    // the desk names a visitor, and a new one from the start
    let (a, b) = (key(&desk, "Ana"), key(&desk, "Ben"));
    let is = |k, name: &str, fixed| desk.stations().iter().any(|s| s.key == k && s.status.as_ref().and_then(|s| s.player.clone()) == Some(Player { name: name.into(), asks: false, fixed }));
    wait("the desk", &|| desk.stations().iter().all(|s| s.link == Link::Connected));
    assert!(desk.give(&b, None, Order::Rename { name: "ana".into(), fixed: true }));
    wait("the name", &|| is(b, "ana 2", true));
    assert_eq!(ben.say("arcade\tname Ben"), "no");
    assert!(desk.give(&a, None, Order::NewSessionFor { secs: 600, name: "Tama".into(), fixed: false }));
    wait("the next one", &|| is(a, "Tama", false));
    assert!(ana.say("arcade\twho").as_str().unwrap().contains(r#""asks":false"#));
    // and one who is asked
    assert!(desk.give(&a, None, Order::NewSession { secs: 600 }));
    wait("the question", &|| desk.stations().iter().any(|s| s.key == a && s.status.as_ref().and_then(|s| s.player.clone()).is_some_and(|p| p.asks)));
    let renamed = What::Renamed { from: "Moana".into(), to: "ana 2".into(), by_desk: true };
    let rest = news(&desk, &[("Moana", renamed)]);
    assert!(!rest.iter().any(|(who, w)| who == "Tama" && !matches!(w, What::SessionEnded | What::Renamed { .. } | What::SessionBegan { .. } | What::SessionReady | What::Unlocked)), "{rest:?}");
}

/// A PlayStation 2's runner: a file says in its last lines what it is.
const PS2: &str = r#"#!/bin/bash
D=$PS2_POGUE_DATA; mkdir -p "$D"; echo "$*" >> "$D/calls"
case "$1" in
  info) printf '['; g=$(grep -a '^GAME ' "$2" | tail -n 1); [ -n "$g" ] && printf '{"path":"%s",%s}' "$2" "${g#GAME }"; echo ']' ;;
  bios) printf '['; s=; for f in "$2" "$2"/*; do g=$(grep -as '^BIOS' "$f") || continue
          printf '%s{"path":"%s","name":"%s 1.60","id":"%s","usable":true,"files":[]}' "$s" "$f" $(echo "${g#BIOS}"); s=,; done; echo ']'; [ -n "$s" ] ;;
  version) echo "ps2-pogue 1.0" ;;
  launch) trap 'exit 0' TERM; for n in {1..100}; do sleep 0.05; done ;;
  *) echo '[]' ;;
esac
"#;

/// Something of the player's own, which nobody else ever gets.
const MINE: &str = "only for my own eyes";

impl Net {
    /// What PlayStation 2 games run on, as its makers publish it, and the list that says so.
    fn ps2(&self, name: &str) -> PathBuf {
        let (t, tar) = (self.dir.join("srv").join(name), self.dir.join(format!("srv/{name}.tar")));
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(t.join("ps2-pogue"), format!("{PS2}# {name}\n")).unwrap();
        std::fs::set_permissions(t.join("ps2-pogue"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(t.join("README"), "").unwrap();
        run(Command::new("tar").arg("-cJf").arg(&tar).arg("-C").arg(&t).arg("."));
        let hash = run(Command::new("sha256sum").arg(&tar))[..64].to_string();
        let list = self.dir.join(format!("srv/{name}.list"));
        std::fs::write(&list, format!("runtime v1 {hash} 0 {}\npatches v1 {hash} 0 {}\n", tar.display(), tar.display())).unwrap();
        list
    }
}

impl Station {
    /// Its Pogue with this list for the PlayStation 2 (one that isn't there: no list, and no internet).
    fn with(&self, args: &[&str], list: &Path) -> Command {
        let mut c = self.pogue(args);
        c.env("POGUE_TEST_PS2_LIST", list).env("WINE_POGUE_DOWNLOADS_URL", "http://127.0.0.1:1/").stdin(Stdio::null());
        c
    }

    fn data(&self, p: &str) -> PathBuf {
        self.home.join(".local/share/pogue").join(p)
    }

    fn bios(&self, list: &Path, region: &str, id: &str) {
        let f = self.home.join("Downloads/a bios.bin");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let mut b = vec![0u8; 4 << 20];
        for (i, name) in ["RESET", "ROMDIR", "EXTINFO", "ROMVER"].iter().enumerate() {
            b[0x2700 + i * 16..][..name.len()].copy_from_slice(name.as_bytes());
        }
        b.extend(format!("\nBIOS {region} {id}\n").as_bytes());
        std::fs::write(&f, b).unwrap();
        run(&mut self.with(&["--test-ps2-setup"], list));
        run(&mut self.with(&["--test-ps2-add", &f.display().to_string()], list));
        assert!(self.data(&format!("ps2/bios/{id}")).is_dir());
    }

    /// A PlayStation 2 game, and all sorts of things of the player's around it.
    fn ps2_game(&self, list: &Path) -> Vec<u8> {
        self.bios(list, "Europe", "0a1b");
        let cnf = b"BOOT2 = cdrom0:\\SLES_123.45;1\r\nVER = 1.00\r\n";
        let mut b = vec![0u8; 2048 * 22];
        b[16 * 2048..][..6].copy_from_slice(b"\x01CD001");
        for (at, n) in [(158, 20u32), (166, 2048)] {
            b[16 * 2048 + at..][..4].copy_from_slice(&n.to_le_bytes());
        }
        let e = &mut b[20 * 2048..];
        e[0] = 46;
        e[2..6].copy_from_slice(&21u32.to_le_bytes());
        e[10..14].copy_from_slice(&(cnf.len() as u32).to_le_bytes());
        e[32] = 12;
        e[33..45].copy_from_slice(b"SYSTEM.CNF;1");
        b[21 * 2048..][..cnf.len()].copy_from_slice(cnf);
        b.extend(b"\nGAME \"name\":\"Kites\",\"id\":\"SLES-12345\",\"region\":\"Europe\"\n");
        let iso = self.home.join("games/Kites.iso");
        std::fs::write(&iso, &b).unwrap();
        run(&mut self.with(&["--test-ps2-add", &iso.display().to_string()], list));
        for f in ["ps2/data/memcards/card1.ps2", "ps2/data/states/SLES-12345.p2s", "ps2/data/config/account.ini", "profile/me.png", "time.json"] {
            let f = self.data(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, MINE).unwrap();
        }
        std::fs::write(self.home.join("games/private.txt"), MINE).unwrap();
        b
    }

    fn has_nothing_private(&self) {
        for f in files(&self.home) {
            let all = std::fs::read(&f).unwrap_or_default();
            assert!(!all.windows(MINE.len()).any(|w| w == MINE.as_bytes()), "{}", f.display());
        }
    }
}

/// A console's game comes with all it runs on to one who has nothing, not even the internet: who is told what comes and that
/// it can't be checked. Another's BIOS stays, a runner that isn't the published one is refused, and nothing private goes along.
#[test]
fn a_game_comes_with_what_it_runs_on() {
    use serde_json::json;
    if !inside("a_game_comes_with_what_it_runs_on") {
        return;
    }
    let mut net = Net::new("along");
    let (good, other, none) = (net.ps2("good"), net.ps2("other"), net.dir.join("srv/none"));
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    let iso = ana.ps2_game(&good);
    // Cleo has a BIOS and no program for it any more, and a list that names another file
    cleo.bios(&other, "Japan", "beef");
    std::fs::remove_dir_all(cleo.data("ps2/runtime")).unwrap();
    std::fs::remove_file(cleo.data("ps2/installed.json")).unwrap();
    for (s, list) in [(&mut *ana, &good), (&mut *ben, &none), (&mut *cleo, &other)] {
        std::fs::write(s.home.join(".config/pogue/settings.json"), format!(r#"{{"gamertag":"{}","player_visible":true,"network_visible":false}}"#, s.name)).unwrap();
        s.start(&[("POGUE_TEST_PS2_LIST", list.to_str().unwrap()), ("WINE_POGUE_DOWNLOADS_URL", "http://127.0.0.1:1/")]);
    }
    let id = ana.say("library").as_array().unwrap()[0].as_str().unwrap().to_string();
    for n in ["Ben", "Cleo"] {
        ana.sees(n);
    }
    ana.say(&format!("open\t{id}"));
    ana.until("host", |v| v["files"].as_str().unwrap().starts_with("Yes("));
    for s in [&mut *ben, &mut *cleo] {
        s.sees("Ana");
        ana.say(&format!("invite\t{}", s.name));
        let said = s.until("invites", |v| !v[0][3].is_null())[0][3].clone();
        let runs_on = "What PlayStation 2 games run on";
        if s.name == "Ben" {
            let names: Vec<&Value> = said["along"].as_array().unwrap().iter().map(|a| &a[0]).collect();
            assert_eq!(names, [&json!(runs_on), &json!("The PlayStation 2's BIOS")], "{said}");
            assert_eq!((&said["unchecked"], &said["refused"]), (&json!(runs_on), &json!("")));
        } else {
            assert_eq!(said, json!({"along": [], "unchecked": "", "refused": runs_on}));
        }
        // nothing comes before the answer
        assert!(files(&s.received()).is_empty() && !s.data("ps2/runtime").exists());
        s.say("accept");
        s.say("fetch");
        let said = s.until("fetched", |v| !v.is_null());
        assert!(!said.as_str().unwrap().starts_with("failed"), "{said}");
        let got = files(&s.received());
        assert!(got.len() == 1 && std::fs::read(&got[0]).unwrap() == iso, "{got:?}");
        s.has_nothing_private();
        assert_eq!(s.say(&format!("play\t{id}")), json!({"Ok": null}));
        let calls = || std::fs::read_to_string(s.data("ps2/data/calls")).unwrap_or_default();
        let end = Instant::now() + Duration::from_secs(20);
        while !calls().contains("launch") {
            assert!(Instant::now() < end, "{}: {}", s.name, calls());
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(calls().contains("--bios"));
    }
    let all = |s: &Station| std::fs::read_dir(s.data("ps2/bios")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect::<Vec<_>>();
    assert_eq!((all(ben), all(cleo)), (vec!["0a1b".to_string()], vec!["beef".to_string()]));
    let program = |s: &Station| std::fs::read_to_string(s.data("ps2/runtime/ps2-pogue")).unwrap();
    assert!(program(ben).ends_with("# good\n") && program(cleo).ends_with("# other\n"));
    // what came is kept as it is, for the next one
    assert!(ben.home.join(".cache/pogue/given/kept.json").is_file());
}

/// The same by "Send to another Pogue", with a code; and a computer in arcade mode neither gives a laptop beside it anything
/// nor takes anything from it.
#[test]
fn sent_to_another_pogue_and_never_from_a_station() {
    if !inside("sent_to_another_pogue_and_never_from_a_station") {
        return;
    }
    let mut net = Net::new("sent");
    let (good, none) = (net.ps2("good"), net.dir.join("srv/none"));
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    let iso = ana.ps2_game(&good);
    for (s, name) in [(&*ben, "Ben PC"), (&*cleo, "Cleo PC")] {
        std::fs::write(s.home.join(".config/pogue/settings.json"), format!(r#"{{"network_name":"{name}"}}"#)).unwrap();
    }
    let send = |from: &Station, to: &Station, name: &str| {
        let code = to.home.join("code").display().to_string();
        let mut there = to.with(&["--net-test-receive", &code], &none).env("POGUE_TEST_ONCE", "1").stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let o = from.with(&["--net-test-send", name, &code, "ps2:sles-12345"], &good).output().unwrap();
        if !o.status.success() {
            let _ = there.kill();
        }
        let said = String::from_utf8_lossy(&there.wait_with_output().unwrap().stdout).to_string();
        (o.status.success(), format!("{}{}\n{said}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    let (sent, said) = send(ana, ben, "Ben PC");
    assert!(sent && said.contains("unchecked: What PlayStation 2 games run on; refused: \n") && said.contains("Sending (3 of 3): Kites")
            && said.contains("(2 of 3): The PlayStation 2's BIOS"), "{said}");
    let got = files(&ben.received());
    assert!(got.len() == 1 && std::fs::read(&got[0]).unwrap() == iso, "{got:?}");
    assert!(ben.data("ps2/bios/0a1b").is_dir() && ben.data("ps2/runtime/ps2-pogue").is_file());
    ben.has_nothing_private();

    ana.arcade(true, &[]);
    ana.quit();
    let (sent, said) = send(ana, cleo, "Cleo PC");
    assert!(!sent && said.contains("through the owner's desk only"), "{said}");
    let (sent, said) = send(ben, ana, "Ana PC");
    assert!(!sent && said.contains("not found"), "{said}");
    assert!(files(&cleo.received()).is_empty() && !cleo.data("ps2").exists());
}

/// A Windows game that is set to run on another runner brings it along: to one who has no internet, unchecked and said so; one
/// whose list names another file takes the game alone.
#[test]
fn a_windows_game_brings_its_runner() {
    if !inside("a_windows_game_brings_its_runner") || std::env::consts::ARCH != "x86_64" {
        return;
    }
    let mut net = Net::new("runner");
    let srv = net.dir.join("srv");
    let list = |name: &str| {
        let bin = srv.join(name).join("wine-9.9/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("wine"), format!("#!/bin/sh\n# {name}\n")).unwrap();
        std::fs::set_permissions(bin.join("wine"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let file = srv.join(format!("{name}.tar.xz"));
        run(Command::new("tar").arg("-cJf").arg(&file).arg("-C").arg(srv.join(name)).arg("wine-9.9"));
        let sum = run(Command::new("sha256sum").arg(&file))[..64].to_string();
        std::fs::write(srv.join(format!("{name}.list")), format!("wine 9.9 {sum} 0 {}\n", file.display())).unwrap();
        srv.join(format!("{name}.list"))
    };
    let (good, other, none) = (list("good"), list("other"), srv.join("none"));
    // (a wine-pogue that does nothing: the game's prefix is made with it)
    let ours = srv.join("ours/bin");
    std::fs::create_dir_all(&ours).unwrap();
    std::fs::create_dir_all(srv.join("ours/share/wine/uwp")).unwrap();
    for name in ["wine", "wineboot", "wineserver", "../share/wine/uwp/uwptool.py"] {
        std::fs::write(ours.join(name), "#!/bin/sh\nmkdir -p \"$WINEPREFIX/drive_c/windows\"\n[ -e \"$WINEPREFIX/system.reg\" ] || echo 'WINE REGISTRY Version 2' > \"$WINEPREFIX/system.reg\"\n").unwrap();
        std::fs::set_permissions(ours.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    let with = |s: &Station, list: &Path, args: &[&str]| {
        let mut c = s.with(args, &none);
        c.env("POGUE_TEST_RUNNERS_LIST", list);
        c
    };
    let exe = ana.home.join("games/Kites/kites.exe");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::create_dir_all(ana.data("windows")).unwrap();
    std::fs::write(&exe, "MZ kites").unwrap();
    let game = serde_json::json!({ "id": "kites", "title": "Kites", "exe": exe, "prefix": ana.data("prefixes/default"), "kind": "Windows",
                                   "runner": "WinePogue", "runner_family": "wine" });
    std::fs::write(ana.data("windows/kites.json"), game.to_string()).unwrap();
    run(&mut with(ana, &good, &["--test-runner", "get", "wine"]));
    let runner = |s: &Station| std::fs::read_to_string(s.data("wine-runners/wine-9.9/bin/wine")).ok();
    assert!(runner(ana).is_some_and(|t| t.contains("# good")));
    for (to, its, name) in [(&*ben, &none, "Ben PC"), (&*cleo, &other, "Cleo PC")] {
        std::fs::write(to.home.join(".config/pogue/settings.json"), format!(r#"{{"network_name":"{name}"}}"#)).unwrap();
        let code = to.home.join("code").display().to_string();
        let mut there = with(to, its, &["--net-test-receive", &code]).env("POGUE_TEST_ONCE", "1").env("WINE_UWP_DIR", srv.join("ours")).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let o = with(ana, &good, &["--net-test-send", name, &code, "win:kites"]).output().unwrap();
        if !o.status.success() {
            let _ = there.kill();
        }
        let there = there.wait_with_output().unwrap();
        let said = format!("{o:?}\n{}{}", String::from_utf8_lossy(&there.stdout), String::from_utf8_lossy(&there.stderr));
        assert!(o.status.success(), "{said}");
        if name == "Ben PC" {
            assert!(said.contains("unchecked: Wine; refused: \n") && runner(to).is_some_and(|t| t.contains("# good")), "{said}");
        } else {
            assert!(said.contains("unchecked: ; refused: Wine\n") && runner(to).is_none(), "{said}");
        }
        assert!(files(&to.received()).iter().any(|f| f.ends_with("kites.exe")), "{said}");
        // and the game is set to it, whether it came or not
        assert!(files(&to.data("windows")).iter().any(|f| std::fs::read_to_string(f).unwrap_or_default().contains(r#""runner_family": "wine""#)), "{said}");
    }
}

/// Joined without an invite by one who has the game; declined, taken back, sent away; and a download that is cut off goes on.
#[test]
fn joined_declined_and_cut_off() {
    if !inside("joined_declined_and_cut_off") {
        return;
    }
    let mut net = Net::new("cut");
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    ana.game("Kites 000001", 6_000_000);
    cleo.game("Kites 000001", 10);
    for s in [&mut *ben, &mut *cleo] {
        s.open(true);
    }
    ana.open(true);
    ana.quit();
    ana.start(&[("POGUE_TEST_CUT_AFTER", "2000000")]);
    ana.sees("Ben");
    ana.sees("Cleo");
    ana.say("open\tpsp:kites-000001");
    cleo.until("around", |v| v.as_array().unwrap().iter().any(|p| p["room"] == "Kites 000001"));
    assert_eq!(cleo.say("join\tAna"), true);
    ana.until("seats", |v| v.as_array().unwrap().len() == 2 && v[1]["here"] == true && v[1]["name"] == "Cleo" && v[1]["unseen"] == serde_json::json!([]));
    ana.say("away\tCleo");
    cleo.until("standing", |v| v.as_str().unwrap().starts_with("Out("));

    ana.say("invite\tBen");
    ben.until("invites", |v| v.as_array().unwrap().len() == 1);
    ben.say("decline");
    ana.until("host", |v| v["invited"][0][1] == "Declined");
    assert_eq!(ben.say("invites"), serde_json::json!([]));

    // taken back, or the lobby closed, before there was an answer: it is gone there too
    for over in ["uninvite\tBen", "close"] {
        ana.say("invite\tBen");
        ben.until("invites", |v| v.as_array().unwrap().len() == 1);
        ana.until("host", |v| v["invited"][0][1] == "Waiting");
        ana.say(over);
        ben.until("invites", |v| v.as_array().unwrap().is_empty());
    }
    ana.say("open\tpsp:kites-000001");
    ana.say("invite\tBen");
    ben.until("invites", |v| v.as_array().unwrap().len() == 1);
    ben.say("accept");
    ben.say("fetch");
    let said = ben.until("fetched", |v| !v.is_null());
    assert!(!said.as_str().unwrap().starts_with("failed"), "{said}");
    assert_eq!(std::fs::metadata(&files(&ben.received())[0]).unwrap().len(), 6_000_012);

    // taken back: nothing more is to be had with it
    ana.say("uninvite\tBen");
    ben.say("fetch");
    let said = ben.until("fetched", |v| !v.is_null());
    assert!(said.as_str().unwrap().contains("isn't open any more"), "{said}");
}

/// Over a way that carries no broadcasts, as a VPN: found because one of them named the other's address.
#[test]
fn named_computers_are_found() {
    if !inside("named_computers_are_found") {
        return;
    }
    let mut net = Net::new("named");
    let cleo = net.all[2].pid.to_string();
    let ip = |args: &[&str]| run(Command::new("ip").args(args));
    ip(&["link", "set", "v2", "nomaster"]);
    ip(&["addr", "add", "10.88.0.1/24", "dev", "v2"]);
    ip(&["addr", "add", "10.77.0.9/24", "dev", "b0"]);
    std::fs::write("/proc/sys/net/ipv4/ip_forward", "1").unwrap();
    for i in ["v2", "b0"] {
        std::fs::write(format!("/proc/sys/net/ipv4/conf/{i}/proxy_arp"), "1").unwrap();
    }
    let there = |args: &[&str]| run(Command::new("nsenter").args(["-t", &cleo, "-n", "ip"]).args(args));
    there(&["addr", "flush", "dev", "eth0"]);
    there(&["addr", "add", "10.88.0.3/24", "brd", "+", "dev", "eth0"]);
    there(&["route", "add", "default", "dev", "eth0"]);
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    for s in [&mut *ana, &mut *ben, &mut *cleo] {
        s.open(true);
    }
    ana.sees("Ben");
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(ana.say("around").as_array().unwrap().len(), 1, "found without being named");
    cleo.quit();
    let file = cleo.home.join(".config/pogue/settings.json");
    let settings = std::fs::read_to_string(&file).unwrap().replacen('{', r#"{"lan_peers":"10.77.0.1:47700","#, 1);
    std::fs::write(&file, settings).unwrap();
    cleo.start(&[]);
    cleo.sees("Ana");
    ana.sees("Cleo");
}

/// Without its window Pogue is still seen and gets invites, and `--quit` ends it. (Needs a D-Bus of its own to run.)
#[test]
fn there_without_a_window() {
    if !inside("there_without_a_window") {
        return;
    }
    let mut net = Net::new("tray");
    let [ana, ben, _] = &mut net.all[..] else { unreachable!() };
    ana.game("Kites 000001", 10);
    ana.open(true);
    ben.open(true);
    ben.quit();
    let bus = ben.home.join("run/bus");
    // (nothing on it, and nothing of the system's is started for it)
    let conf = ben.home.join("bus.conf");
    std::fs::write(&conf, format!(r#"<busconfig><type>session</type><listen>unix:path={}</listen><policy context="default"><allow send_destination="*" eavesdrop="true"/>
        <allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#, bus.display())).unwrap();
    let Ok(mut daemon) = Command::new("dbus-daemon").arg("--nofork").arg(format!("--config-file={}", conf.display())).stderr(Stdio::null()).spawn() else {
        eprintln!("no dbus-daemon here: nothing was tested");
        return;
    };
    let end = Instant::now() + Duration::from_secs(10);
    while !bus.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    // where releases would be: it counts who asks
    let asked = Arc::new(AtomicUsize::new(0));
    let mut releases = Command::new("nsenter").args(["-t", &ben.pid.to_string(), "-n", "python3", "-I", "-u", "-c",
        "import http.server as h\nh.HTTPServer(('127.0.0.1',5999),h.BaseHTTPRequestHandler).serve_forever()"]).stderr(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let (said, n) = (releases.stderr.take().unwrap(), asked.clone());
    std::thread::spawn(move || std::io::BufReader::new(said).lines().map_while(Result::ok).filter(|l| l.contains("GET")).for_each(|_| { n.fetch_add(1, Ordering::SeqCst); }));
    // (it looks every second)
    let mut there = ben.pogue(&["--background"]).env("POGUE_TEST_GITHUB", "http://127.0.0.1:5999").env("POGUE_TEST_FASTER", "86400").spawn().unwrap();
    let looks = |what: &str| {
        let (before, end) = (asked.load(Ordering::SeqCst), Instant::now() + Duration::from_secs(15));
        while asked.load(Ordering::SeqCst) == before {
            assert!(Instant::now() < end, "no look for updates {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    looks("at first");
    ana.sees("Ben");
    ana.say("open\tpsp:kites-000001");
    ana.say("invite\tBen");
    ana.until("host", |v| v["invited"][0][1] == "Waiting");
    assert!(there.try_wait().unwrap().is_none());
    // none while the invite is open, and again after it was taken back
    std::thread::sleep(Duration::from_secs(1));
    let before = asked.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(asked.load(Ordering::SeqCst), before, "it looks for updates with an invite open");
    ana.say("close");
    looks("after the invite");
    run(&mut ben.pogue(&["--quit"]));
    let end = Instant::now() + Duration::from_secs(10);
    let ended = loop {
        match there.try_wait().unwrap() {
            Some(s) => break s.success(),
            None if Instant::now() > end => break false,
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let _ = there.kill();
    let _ = there.wait();
    let _ = releases.kill();
    let _ = releases.wait();
    let _ = daemon.kill();
    let _ = daemon.wait();
    assert!(ended, "--quit doesn't end it");
}
