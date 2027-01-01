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

mod common;
use common::ours;

const FAKE: &str = r#"#!/bin/bash
case "$1" in
  info) case "$2" in *.iso) n=$(head -c 12 "$2"); printf '[{"path":"%s","name":"%s","id":"%s","system":"psp"}]\n' "$2" "$n" "$n" ;; *) echo '[]' ;; esac ;;
  version) echo "${0##*/} 1.0" ;;
  saves) echo '{"saves":[],"shared":false}' ;;
  *) echo "$@" >> "$HOME/ran"; echo '[]' ;;
esac
"#;

/// One of the computers.
struct Station {
    name: &'static str,
    home: PathBuf,
    pid: u32,
    /// Nothing there names a list of its own: there is only what a real one would have.
    alone: bool,
    /// The program, if it isn't the one that was just built.
    program: Option<PathBuf>,
    /// More for its surroundings.
    env: Vec<(String, String)>,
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

/// What joins them: a home's network, or a cable between computers that got no address from anybody.
#[derive(Clone, Copy, PartialEq)]
enum Link {
    Home,
    Cable4,
    Cable6,
}

/// Any of these tests beside an older Pogue: LOBBY_TEST_OLD is its program (a debug build), LOBBY_TEST_OLD_AT who has it.
fn older(name: &str) -> Option<PathBuf> {
    std::env::var("LOBBY_TEST_OLD_AT").is_ok_and(|n| n == name).then(|| std::env::var_os("LOBBY_TEST_OLD").map(PathBuf::from)).flatten()
}

impl Net {
    fn new(name: &str) -> Net {
        Net::joined(name, Link::Home)
    }

    fn joined(name: &str, link: Link) -> Net {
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
            match link {
                Link::Home => { there(&["addr", "add", &format!("10.77.0.{}/24", n + 1), "brd", "+", "dev", "eth0"]); }
                Link::Cable4 => { there(&["addr", "add", &format!("169.254.7.{}/16", n + 1), "brd", "+", "scope", "link", "dev", "eth0"]); }
                Link::Cable6 => {}
            }
            there(&["link", "set", "lo", "up"]);
            there(&["link", "set", "eth0", "up"]);
            if link == Link::Home {
                there(&["route", "add", "default", "dev", "eth0"]);
            }
            let home = net.dir.join(name);
            for d in ["run", "games", ".config/pogue"].map(|d| ours(d)) {
                std::fs::create_dir_all(home.join(d)).unwrap();
            }
            std::fs::set_permissions(home.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
            net.all.push(Station { name, home, pid, alone: false, program: older(name), env: Vec::new(), run: None });
        }
        net
    }
}

impl Station {
    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new("nsenter");
        c.args(["-t", &self.pid.to_string(), "-n"]).arg(self.program.as_deref().unwrap_or(Path::new(env!("CARGO_BIN_EXE_pogue")))).args(args).env_clear().env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", &self.home).env("XDG_RUNTIME_DIR", self.home.join("run")).env("LANG", "C").env("POGUE_NO_FOCUS", "1")
            .env("POGUE_TEST_ARCADE_PORT", "0").env("POGUE_TEST_TOLD", self.home.join("told")).env("POGUE_TEST_PSP_LIST", self.home.parent().unwrap().join("srv/psp.list"));
        if self.alone {
            c.env_remove("POGUE_TEST_PSP_LIST");
        }
        c.envs(self.env.iter().map(|(k, v)| (k, v)));
        c
    }

    /// Where it keeps what it downloaded.
    fn given(&self) -> PathBuf {
        self.home.join(ours(if older(self.name).is_some() { ".cache/pogue/given" } else { ".local/share/pogue/given" }))
    }

    /// Sit down: shown to others or not.
    fn open(&mut self, shown: bool) {
        // (one that is shown, and lets nobody send it games: no computer's name anywhere)
        let settings = format!(r#"{{"gamertag":"{}","player_visible":{shown},"network_visible":false}}"#, self.name);
        std::fs::write(self.home.join(ours(".config/pogue/settings.json")), settings).unwrap();
        self.start(&[]);
    }

    /// A computer in arcade mode, whose visitor has time.
    fn arcade(&mut self, together: bool, env: &[(&str, &str)]) {
        std::fs::create_dir_all(self.home.join(ours(".config/pogue/arcade"))).unwrap();
        std::fs::write(self.home.join(ours(".config/pogue/arcade/pogue.json")), format!(r#"{{"name":"{} PC","together":{together}}}"#, self.name)).unwrap();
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
    #[track_caller]
    fn until(&mut self, order: &str, is: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(70);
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
        self.home.join(ours("Games/Pogue"))
    }
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        // (what says that the folder is PogueDev's is no game)
        if e.path().is_dir() { out.extend(files(&e.path())) } else if ![".pogue-dev", ".pogue-ignore"].iter().any(|n| e.file_name() == *n) { out.push(e.path()) }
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
    let ask = |ana: &mut Station, ben: &mut Station| {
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
    // (a moment later nobody is found there at all)
    ana.until("host", |v| v["invited"][0][1].as_str().is_some_and(|a| a.starts_with("Failed") || a == "Declined"));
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
        self.home.join(ours(&format!(".local/share/pogue/{p}")))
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
        std::fs::write(s.home.join(ours(".config/pogue/settings.json")), format!(r#"{{"gamertag":"{}","player_visible":true,"network_visible":false}}"#, s.name)).unwrap();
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
    assert!(ben.given().join("kept.json").is_file());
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
        std::fs::write(s.home.join(ours(".config/pogue/settings.json")), format!(r#"{{"network_name":"{name}"}}"#)).unwrap();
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
        std::fs::write(to.home.join(common::ours(".config/pogue/settings.json")), format!(r#"{{"network_name":"{name}"}}"#)).unwrap();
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
    let file = cleo.home.join(ours(".config/pogue/settings.json"));
    let settings = std::fs::read_to_string(&file).unwrap().replacen('{', r#"{"lan_peers":"10.77.0.1:47700","#, 1);
    std::fs::write(&file, settings).unwrap();
    cleo.start(&[]);
    cleo.sees("Ana");
    ana.sees("Cleo");
}

/// Without its window Pogue is still seen and gets invites, and `--quit` ends it. (Needs a D-Bus of its own to run.)
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev never looks for updates by itself")]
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
    // once others aren't to find it, beside the clock too: it goes on with its work, and nobody hears of it
    ana.quit();
    run(Command::new("ip").args(["addr", "add", "10.77.0.100/24", "brd", "+", "dev", "b0"]));
    std::fs::write(ben.home.join(ours(".config/pogue/settings.json")), r#"{"network_visible":false}"#).unwrap();
    let mut there = ben.pogue(&["--background"]).env("POGUE_TEST_GITHUB", "http://127.0.0.1:5999").env("POGUE_TEST_FASTER", "86400").spawn().unwrap();
    looks("when it isn't to be found");
    let seen = (overheard("10.77.0.2", 12), open_ports("10.77.0.2"));
    let runs = there.try_wait().unwrap().is_none();
    let _ = there.kill();
    let _ = there.wait();
    let _ = releases.kill();
    let _ = releases.wait();
    let _ = daemon.kill();
    let _ = daemon.wait();
    assert!(ended, "--quit doesn't end it");
    // (5999 is where the releases are here, for this computer alone)
    assert!(runs && seen == (Vec::new(), Vec::new()), "{runs} {seen:?}");
}

// --------------------------------------------------------------------------------------------------- shared libraries

/// Something running as far as Pogue can tell, until this goes.
struct Played(Child);

impl Drop for Played {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Station {
    /// Found by others as "Ana PC", with some games hidden.
    fn found(&mut self, env: &[(&str, &str)]) {
        let settings = format!(r#"{{"gamertag":"Player{0}","network_name":"{0} PC","hidden":["psp:secret-00009"]}}"#, self.name);
        std::fs::write(self.home.join(ours(".config/pogue/settings.json")), settings).unwrap();
        self.start(env);
    }

    fn family(&mut self, order: &str) -> Value {
        self.say(&format!("family\t{order}"))
    }

    fn network(&self, file: &str) -> PathBuf {
        self.home.join(ours(".config/pogue/network")).join(file)
    }

    /// What a job said at its end.
    #[track_caller]
    fn said(&mut self) -> String {
        self.until("family\tsaid", |v| !v.as_array().unwrap().is_empty())[0].as_str().unwrap().to_string()
    }

    /// Another computer's games, once they are there: their ids by title.
    fn looks(&mut self, at: &str) -> std::collections::BTreeMap<String, Value> {
        assert_eq!(self.family(&format!("look\t{at}")), true, "{} isn't connected with {at}", self.name);
        let v = self.until("family\tshelf", |v| v["standing"] == "Here");
        v["games"].as_array().unwrap().iter().map(|g| (g["title"].as_str().unwrap().to_string(), g.clone())).collect()
    }

    /// Take these, by their titles.
    fn takes(&mut self, from: &str, titles: &[&str]) {
        let all = self.looks(from);
        let ids: Vec<&str> = titles.iter().map(|t| all[*t]["id"].as_str().unwrap()).collect();
        assert_eq!(self.family(&format!("get\t{from}\t{}", ids.join("\t"))), true);
    }

    fn raw(&mut self, to: &str, msg: Value) -> String {
        let v = self.family(&format!("raw\t{to}\t{msg}"));
        v["Ok"].as_str().map(String::from).unwrap_or_else(|| format!("failed: {v}"))
    }

    fn plays(&self, key: &str) -> Played {
        let c = Command::new("bash").args(["-c", "sleep 300; true", "pogue", "--run", key]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        std::fs::create_dir_all(self.home.join(ours(".local/share/pogue/play"))).unwrap();
        std::fs::write(self.home.join(ours(&format!(".local/share/pogue/play/{key}.running"))), format!("pid={}\n", c.id())).unwrap();
        // (looked at every other second)
        std::thread::sleep(Duration::from_millis(2100));
        Played(c)
    }
}

const STRANGER: &str = r#"{"t":"shut","why":"stranger"}"#;

/// One asks, the other says yes, and the code goes across.
fn connect(a: &mut Station, b: &mut Station) {
    let (an, bn) = (format!("{} PC", a.name), format!("{} PC", b.name));
    a.until("family\tpeers", |v| v.as_array().unwrap().contains(&bn.clone().into()));
    b.until("family\tpeers", |v| v.as_array().unwrap().contains(&an.clone().into()));
    assert_eq!(a.family(&format!("connect\t{bn}")), true);
    b.until("family\tasked", |v| v == &serde_json::json!([an]));
    let code = b.family("yes").as_str().unwrap().to_string();
    a.until("family\tasks-code", |v| v == true);
    a.family(&format!("code\t{code}"));
    for s in [&mut *a, &mut *b] {
        let said = s.said();
        assert!(said.starts_with("Connected with"), "{}: {said}", s.name);
    }
    assert!(a.family("list").as_array().unwrap().contains(&bn.into()) && b.family("list").as_array().unwrap().contains(&an.into()));
}

/// Connected once, each looks through the other's games and gets one, both at the same time and with nobody asked; what is
/// hidden isn't there, and somebody else gets the same answer whatever there is.
#[test]
fn libraries_are_shared_both_ways() {
    use serde_json::json;
    if !inside("libraries_are_shared_both_ways") {
        return;
    }
    let mut net = Net::new("family");
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    let kites = ana.game("Kites 000001", 9_000_000);
    ana.game("Secret 00009", 3000);
    let marbles = ben.game("Marbles 0002", 9_000_000);
    let play = ana.home.join(ours(".local/share/pogue/play"));
    std::fs::create_dir_all(&play).unwrap();
    std::fs::write(play.join("psp:kites-000001.json"), r#"{"seconds":424242424242424242,"last_played":170000000170000000}"#).unwrap();
    for s in [&mut *ana, &mut *ben, &mut *cleo] {
        s.found(&[]);
    }
    cleo.until("family\tpeers", |v| v.as_array().unwrap().len() == 2);
    let asks = [json!({"t": "library", "seen": ""}), json!({"t": "pictures", "ids": ["x"]}), json!({"t": "take", "id": "0".repeat(32)}), json!({"t": "disconnect"})];
    let before: Vec<String> = asks.iter().map(|m| cleo.raw("Ana PC", m.clone())).collect();
    assert!(before.iter().all(|a| a == STRANGER), "{before:?}");

    // no, then yes with the code wrong at first
    ben.until("family\tpeers", |v| v.as_array().unwrap().len() == 2);
    ben.family("connect\tCleo PC");
    cleo.until("family\tasked", |v| v == &json!(["Ben PC"]));
    cleo.family("no");
    assert!(ben.said().contains("Cleo PC declined"));
    ana.until("family\tpeers", |v| v.as_array().unwrap().len() == 2);
    ana.family("connect\tBen PC");
    ben.until("family\tasked", |v| v == &json!(["Ana PC"]));
    let code = ben.family("yes").as_str().unwrap().to_string();
    ana.until("family\tasks-code", |v| v == true);
    assert_eq!(ana.family("list"), json!([]));
    ana.family(&format!("code\t{}", if code == "111111" { "222222" } else { "111111" }));
    ana.until("family\tasks-code", |v| v == true);
    assert_eq!((ana.family("list"), ben.family("list")), (json!([]), json!([])), "connected with a wrong code");
    ana.family(&format!("code\t{code}"));
    assert!(ana.said().starts_with("Connected with Ben PC") && ben.said().starts_with("Connected with Ana PC"));

    // what is there: not the hidden one, nor that there is one
    let there = ben.looks("Ana PC");
    assert_eq!(there.keys().collect::<Vec<_>>(), ["Kites 000001"]);
    assert_eq!((&there["Kites 000001"]["here"], &there["Kites 000001"]["size"]), (&json!(false), &json!(9_000_012)));
    let list = ben.raw("Ana PC", json!({"t": "library", "seen": ""}));
    assert!(!list.to_lowercase().contains("secret") && !list.contains("PlayerAna") && !list.contains("424242424242424242") && !list.contains(&ana.home.display().to_string()), "{list}");
    let hidden = ben.raw("Ana PC", json!({"t": "take", "id": sha("shared psp:secret-00009")}));
    assert_eq!(hidden, r#"{"t":"shut","why":"gone"}"#);

    // both at once, and nobody is asked
    ana.takes("Ben PC", &["Marbles 0002"]);
    ben.takes("Ana PC", &["Kites 000001"]);
    for (s, iso, other) in [(&mut *ana, &marbles, "Ben PC"), (&mut *ben, &kites, "Ana PC")] {
        let said = s.said();
        assert_eq!(said, format!("Received 1 game from {other}"));
        assert_eq!(s.family("asked"), json!([]));
        let got = files(&s.received());
        assert!(got.len() == 1 && std::fs::read(&got[0]).unwrap() == std::fs::read(iso).unwrap(), "{got:?}");
        assert!(s.looks(other).values().all(|g| g["here"] == true));
        assert!(files(&s.home.join(ours(".local/share/pogue/incoming"))).is_empty());
    }
    // (numbers so long that they don't turn up by chance, in the time a file was made at, say)
    assert!(files(&ben.home.join(ours(".local/share/pogue/play"))).is_empty());
    for f in files(&ben.home) {
        let all = std::fs::read(&f).unwrap();
        for mine in ["PlayerAna", "424242424242424242", "170000000170000000"] {
            assert!(!all.windows(mine.len()).any(|w| w == mine.as_bytes()), "{mine} in {}", f.display());
        }
    }

    // to somebody else nothing has changed, and one who may send without a code is somebody else too
    assert_eq!(asks.iter().map(|m| cleo.raw("Ana PC", m.clone())).collect::<Vec<_>>(), before);
    connect(cleo, ana);
    let all: Value = serde_json::from_slice(&std::fs::read(ana.network("connected.json")).unwrap()).unwrap();
    let key = all.as_array().unwrap().iter().find(|c| c["name"] == "Cleo PC").unwrap()["key"].clone();
    assert_eq!(ana.family("end\tCleo PC"), json!({"Ok": null}));
    cleo.until("family\thappened", |v| v == &json!(["Ana PC"]));
    assert_eq!(cleo.family("list"), json!([]));
    std::fs::write(ana.network("trusted.json"), json!([{"key": key, "name": "Cleo PC"}]).to_string()).unwrap();
    assert_eq!(asks.iter().map(|m| cleo.raw("Ana PC", m.clone())).collect::<Vec<_>>(), before);
    assert_eq!(ana.family("list"), json!(["Ben PC"]));
}

fn sha(text: &str) -> String {
    let mut c = Command::new("sha256sum").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    String::from_utf8_lossy(&c.wait_with_output().unwrap().stdout)[..32].to_string()
}

/// A game goes on after the line was cut, slowly while somebody plays, not at all while it is that game, and stops at once
/// when somebody there stops it or the two are disconnected.
#[test]
fn shared_games_stop_and_go_on() {
    use serde_json::json;
    if !inside("shared_games_stop_and_go_on") {
        return;
    }
    let mut net = Net::new("familycut");
    let [ana, ben, _] = &mut net.all[..] else { unreachable!() };
    let kites = ana.game("Kites 000001", 40_000_000);
    ana.game("Marbles 0002", 30_000);
    ana.found(&[("POGUE_TEST_CUT_AFTER", "10000000")]);
    ben.found(&[]);
    connect(ben, ana);

    // the game that is played there doesn't come, the other does
    let played = ana.plays("psp:marbles-0002");
    ben.takes("Ana PC", &["Marbles 0002"]);
    let said = ben.said();
    assert!(said.contains("Somebody is playing it on Ana PC"), "{said}");

    // stopped there: nothing more for a while
    ben.takes("Ana PC", &["Kites 000001"]);
    ana.until("family\tgiving", |v| v[0][0] == "Ben PC" && v[0][1] == "Kites 000001" && v[0][2].as_f64().unwrap() > 0.0);
    ana.family("stop");
    let said = ben.said();
    assert!(said.contains("Somebody at Ana PC stopped it"), "{said}");
    ana.until("family\tgiving", |v| v == &json!([]));
    ben.takes("Ana PC", &["Kites 000001"]);
    assert!(ben.said().contains("stopped it"));
    let part = files(&ben.home.join(ours(".local/share/pogue/incoming"))).iter().map(|f| std::fs::metadata(f).unwrap().len()).max().unwrap_or(0);
    assert!(part > 100_000, "what came is kept: {part}");
    assert!(files(&ben.received()).is_empty());
    std::thread::sleep(Duration::from_secs(60));

    // disconnected in the middle: it ends there, and nothing is left
    ben.takes("Ana PC", &["Kites 000001"]);
    ana.until("family\tgiving", |v| v[0][2].as_f64().is_some_and(|p| p > 0.0));
    let at = Instant::now();
    assert_eq!(ana.family("end\tBen PC"), json!({"Ok": null}));
    let said = ben.said();
    assert!(said.contains("isn't connected with this computer any more") && at.elapsed() < Duration::from_secs(5), "{said} {:?}", at.elapsed());
    assert_eq!((ben.family("list"), ana.family("giving")), (json!([]), json!([])));
    assert_eq!(ben.raw("Ana PC", json!({"t": "library", "seen": ""})), STRANGER);
    assert!(files(&ben.received()).is_empty() && files(&ben.home.join(ours(".local/share/pogue/incoming"))).is_empty());
    assert_eq!(ben.family("look\tAna PC"), false);

    // connected again: the line is cut once on the way, and it goes on by itself
    drop(played);
    connect(ana, ben);
    ben.takes("Ana PC", &["Kites 000001"]);
    assert_eq!(ben.said(), "Received 1 game from Ana PC");
    assert!(std::fs::read(&files(&ben.received())[0]).unwrap() == std::fs::read(&kites).unwrap());

    // given up here: nothing is left of it
    let _played = ana.plays("psp:another");
    std::fs::remove_dir_all(ben.received()).unwrap();
    ben.quit();
    ben.start(&[]);
    ben.until("family\tpeers", |v| v == &json!(["Ana PC"]));
    ben.takes("Ana PC", &["Kites 000001"]);
    ana.until("family\tgiving", |v| v[0][2].as_f64().is_some_and(|p| p > 0.0));
    ben.family("cancel");
    assert!(ben.said().contains("Cancelled"));
    assert!(files(&ben.home.join(ours(".local/share/pogue/incoming"))).is_empty());
    ana.until("family\tgiving", |v| v == &json!([]));

    // the other side finds out later that it ended while it wasn't there
    ben.quit();
    ana.family("end\tBen PC");
    ben.start(&[]);
    ben.until("family\tpeers", |v| v == &json!(["Ana PC"]));
    assert_eq!(ben.family("list"), json!(["Ana PC"]));
    ben.family("look\tAna PC");
    ben.until("family\tshelf", |v| v["standing"] == "Over");
    assert_eq!(ben.family("list"), json!([]));
}

/// Older Pogues, computers in arcade mode, nobody at the window, odd questions, and a computer that sends what it shouldn't.
#[test]
fn shared_libraries_keep_out_the_rest() {
    use serde_json::json;
    if !inside("shared_libraries_keep_out_the_rest") {
        return;
    }
    let mut net = Net::new("familyodd");
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    ana.game("Kites 000001", 300_000);
    cleo.game("Marbles 0002", 3000);
    ana.found(&[("POGUE_TEST_EVIL", "path")]);
    ben.found(&[]);
    cleo.found(&[("POGUE_TEST_WITHOUT", "library")]);

    ben.until("family\tpeers", |v| v.as_array().unwrap().len() == 2);
    ben.family("connect\tCleo PC");
    let said = ben.said();
    assert!(said.contains("too old to share its library"), "{said}");
    ana.family("nobody-here");
    ben.family("connect\tAna PC");
    let said = ben.said();
    assert!(said.contains("is busy") && ana.family("asked") == json!([]), "{said}");
    ana.quit();
    ana.start(&[("POGUE_TEST_EVIL", "path")]);
    connect(ben, ana);

    let id = ben.looks("Ana PC")["Kites 000001"]["id"].as_str().unwrap().to_string();
    let gone = r#"{"t":"shut","why":"gone"}"#;
    for odd in ["", "psp:kites-000001", "../../../etc/passwd", "/etc/passwd", &"9".repeat(32), &id.to_uppercase().replace('0', "O"), &"x".repeat(100_000)] {
        assert_eq!(ben.raw("Ana PC", json!({"t": "take", "id": odd})), gone, "{odd:.40}");
    }
    let many: Vec<String> = (0..5000).map(|n| format!("../{n}")).collect();
    assert_eq!(ben.raw("Ana PC", json!({"t": "pictures", "ids": many})), r#"{"t":"pictured","pictures":[]}"#);
    for wrong in [json!({"t": "take"}), json!({"t": "library", "seen": 5}), json!({"t": "shelf", "games": []}), json!({"t": "write", "path": "/x"}), json!(7)] {
        assert!(ben.raw("Ana PC", wrong.clone()).starts_with("failed"), "{wrong}");
    }
    // (it says it sends a file outside the game's folder)
    ben.takes("Ana PC", &["Kites 000001"]);
    let said = ben.said();
    assert!(said.starts_with("failed"), "{said}");
    assert!(files(&ben.received()).is_empty() && !files(&ben.home).iter().any(|f| f.ends_with("evil.sh")));

    // in arcade mode there is none of it, whatever its files say
    ana.quit();
    ana.arcade(true, &[]);
    assert!(ana.network("connected.json").is_file());
    assert_eq!(ana.family("list"), json!([]));
    ana.until("family\tpeers", |v| !v.as_array().unwrap().is_empty());
    for (m, to) in [(json!({"t": "library", "seen": ""}), "Ben PC"), (json!({"t": "connect"}), "Ben PC")] {
        assert!(ana.raw(to, m).contains("In arcade mode"));
    }
    ben.family("look\tAna PC");
    let v = ben.until("family\tshelf", |v| v["standing"].as_str().unwrap().starts_with("Trouble"));
    assert_eq!(v["games"], json!([]));
    assert_eq!(ben.family("list"), json!(["Ana PC"]), "it isn't ended by that");
}

/// In place of wine-pogue's helper: one framework package, and what desk_tool.py asks it for.
const TOOL: &str = r#"import os, sys, json
SUM = "@SUM@"
CLR_DOWNLOADS = {}
def load_downloads(): return []
def framework_names(): return ["Made.Up.Framework"]
def framework_offers(name, arch): return [("1.0", SUM, [("https://made.up/framework.appx", None)])] if arch == "x64" else []
def clr_offers(key): return []
def version_key(v): return [int(n) for n in v.split(".")]
def stored_version(store, name, arch): return "1.0" if os.path.exists(os.path.join(store, name + "-" + arch)) else None
def fetch_source(url, member, out): raise OSError("no internet")
def download_framework(name, store, arch):
    os.makedirs(store, exist_ok=True)
    fetch_source("https://made.up/framework.appx", None, os.path.join(store, name + "-" + arch))
    return "1.0"
if __name__ == "__main__":
    pass
"#;

fn script(at: &Path, text: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn whole_sha(f: &Path) -> String {
    run(Command::new("sha256sum").arg(f))[..64].to_string()
}

/// A computer with nothing on it and no way to the internet gets all it needs from another one that has no internet either,
/// and kept the files of some things only: what games run on alone, then a game that starts.
#[test]
fn a_new_computer_without_internet() {
    use serde_json::json;
    if !inside("a_new_computer_without_internet") {
        return;
    }
    // (a DOSBox of this system's own would do too: out of sight)
    for name in ["dosbox-x", "dosbox-staging", "dosbox"] {
        let _ = Command::new("mount").args(["--bind", "/dev/null", &format!("/usr/bin/{name}")]).stderr(Stdio::null()).status();
    }
    let mut net = Net::joined("familynew", Link::Cable4);
    let [ana, ben, _] = &mut net.all[..] else { unreachable!() };
    let kites = ana.game("Kites 000001", 300_000);
    (ana.alone, ben.alone) = (true, true);
    // there: wine-pogue as an older Pogue left it (its archive wasn't kept), and a framework package that was kept
    let given = ana.given();
    std::fs::create_dir_all(&given).unwrap();
    std::fs::write(given.join("new"), "a framework package").unwrap();
    let sum = whole_sha(&given.join("new"));
    std::fs::rename(given.join("new"), given.join(&sum)).unwrap();
    let wine = ana.home.join(ours(".local/share/pogue/runners/wine-pogue"));
    script(&wine.join("bin/wine"), "#!/bin/sh\necho wine-12.0-pogue1\n");
    script(&wine.join("share/wine/uwp/uwptool.py"), &TOOL.replace("@SUM@", &sum));
    std::fs::write(wine.join("INSTALLED_TAG"), "12.0-pogue1\n").unwrap();
    let store = ana.home.join(ours(".local/share/wine-pogue/frameworks"));
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("Made.Up.Framework-x64"), "unpacked").unwrap();
    script(&ana.home.join(ours(".local/share/wine-pogue/dosbox-x/bin/dosbox-x")), "#!/bin/sh\n");
    std::fs::write(ana.home.join(ours(".local/share/wine-pogue/dosbox-x/.release")), "2026.01").unwrap();
    ana.found(&[("POGUE_TEST_PACKED_FOR", "3")]);
    ben.found(&[]);
    connect(ben, ana);
    assert!(!ben.home.join(ours(".local/share/pogue/runners")).exists() && !ben.home.join(ours(".local/share/pogue/psp")).exists());

    // what is there, with nothing of it here
    ben.looks("Ana PC");
    let there = ben.until("family\tthings", |v| !v.is_null());
    let names: Vec<&str> = there["things"].as_array().unwrap().iter().filter(|t| t["can"] == true).map(|t| t["name"].as_str().unwrap()).collect();
    for name in ["wine-pogue", "dosbox-x", "framework/Made.Up.Framework/x64", "psp/runtime", "list/downloads_psp.txt"] {
        assert!(names.contains(&name), "{name}: {there}");
    }
    assert_eq!(there["groups"], json!(["What Windows games run on", "What DOS games run on", "What PSP games run on"]));

    // no: nothing comes; and it is asked again the next time
    ben.family("get-things\tAna PC\tpsp/runtime");
    let what = ben.until("family\tasks-unchecked", |v| !v.is_null());
    assert_eq!(what, "What PSP games run on");
    ben.family("unchecked\tno");
    let said = ben.said();
    assert!(said.contains("there is nothing in it that this computer can use") && said.contains("Left out, as you chose: What PSP games run on"), "{said}");
    assert!(!ben.home.join(ours(".local/share/pogue/psp/runtime")).exists());

    // yes: a framework package brings wine-pogue with it, packed there again
    ben.family("get-things\tAna PC\tframework/Made.Up.Framework/x64");
    ben.until("family\tasks-unchecked", |v| !v.is_null());
    ben.family("unchecked\tyes");
    let said = ben.until("family\tsaid", |v| v.as_array().unwrap().len() == 2);
    assert_eq!(said[0], "In place now: What Windows games run on, What the game needs from Microsoft and others", "{said}");
    let here = ben.home.join(ours(".local/share/pogue/runners/wine-pogue"));
    assert_eq!(run(&mut Command::new(here.join("bin/wine"))), "wine-12.0-pogue1\n");
    assert_eq!(std::fs::read_to_string(here.join("INSTALLED_TAG")).unwrap().trim(), "12.0-pogue1");
    assert_eq!(std::fs::read_to_string(ben.home.join(ours(".local/share/wine-pogue/frameworks/Made.Up.Framework-x64"))).unwrap(), "a framework package");
    // (nobody can compare the one that was packed: it isn't kept here, and there only for a while)
    let kept = std::fs::read_to_string(ben.given().join("kept.json")).unwrap();
    assert!(!kept.contains("wine-pogue") && kept.contains("framework/"), "{kept}");
    assert_eq!(files(&ben.given()).len(), 2, "{kept}");
    let there = ana.given().join("kept.json");
    let end = Instant::now() + Duration::from_secs(20);
    while std::fs::read_to_string(&there).unwrap().contains("packed/") {
        assert!(Instant::now() < end, "it stays there");
        std::thread::sleep(Duration::from_millis(200));
    }
    // (the framework package, the PSP's program as it came, and the list of them)
    assert_eq!(files(&ana.given()).len(), 3);

    // the answer holds for this computer: a game comes with what it runs on, and nobody is asked, here or there
    ben.takes("Ana PC", &["Kites 000001"]);
    assert_eq!(ben.said(), "Received 1 game from Ana PC");
    assert_eq!((ben.family("asks-unchecked"), ana.family("asked")), (Value::Null, json!([])));
    let got = files(&ben.received());
    assert!(got.len() == 1 && std::fs::read(&got[0]).unwrap() == std::fs::read(&kites).unwrap(), "{got:?}");
    assert!(ben.home.join(ours(".cache/pogue/psp/downloads_psp.txt")).is_file(), "the list came along");
    run(&mut ben.pogue(&["--run", "psp:kites-000001"]));
    let ran = std::fs::read_to_string(ben.home.join("ran")).unwrap_or_default();
    assert!(ran.contains("Kites 000001.iso"), "it didn't start: {ran}");

    // the rest, and then all of it is here
    let v = ben.until("family\tthings", |v| !v.is_null());
    // (a DOSBox of the system's own does too)
    if !v["here"].as_array().unwrap().contains(&"dosbox-x".into()) {
        assert_eq!(ben.family("get-things\tAna PC\tdosbox-x"), true);
        let said = ben.until("family\tsaid", |v| v.as_array().unwrap().len() == 2);
        assert_eq!(said[0], "In place now: What DOS games run on");
    }
    ben.looks("Ana PC");
    let v = ben.until("family\tthings", |v| !v.is_null());
    for name in ["wine-pogue", "dosbox-x", "framework/Made.Up.Framework/x64", "psp/runtime"] {
        assert!(v["here"].as_array().unwrap().contains(&name.into()), "{name}: {v}");
    }

    // what a list here says is another file never comes, whatever was said
    let list = ben.home.join(ours(".cache/pogue/psp/downloads_psp.txt"));
    std::fs::write(&list, format!("runtime v1 {} 0\n", "0".repeat(64))).unwrap();
    std::fs::remove_dir_all(ben.home.join(ours(".local/share/pogue/psp/runtime"))).unwrap();
    assert_eq!(ben.family("get-things\tAna PC\tpsp/runtime"), true);
    let said = ben.said();
    assert!(said.contains("it isn't what its makers publish: What PSP games run on"), "{said}");
    assert!(!ben.home.join(ours(".local/share/pogue/psp/runtime")).exists());
}

/// Two computers with a cable between them that only have the addresses each gave itself, here without even IPv4.
#[test]
fn a_cable_is_enough() {
    if !inside("a_cable_is_enough") {
        return;
    }
    let mut net = Net::joined("familycable", Link::Cable6);
    let [ana, ben, _] = &mut net.all[..] else { unreachable!() };
    let kites = ana.game("Kites 000001", 300_000);
    ana.found(&[]);
    ben.found(&[]);
    connect(ben, ana);
    ben.takes("Ana PC", &["Kites 000001"]);
    assert_eq!(ben.said(), "Received 1 game from Ana PC");
    assert!(std::fs::read(&files(&ben.received())[0]).unwrap() == std::fs::read(&kites).unwrap());
}

/// Shut while something is copied, by the setting or by arcade mode: it ends at once, says nothing about why, and nobody is
/// disconnected by it. It goes on later. So it is with a game that somebody begins to play there.
#[test]
fn shared_libraries_can_be_shut_for_a_time() {
    use serde_json::json;
    if !inside("shared_libraries_can_be_shut_for_a_time") {
        return;
    }
    let mut net = Net::new("familyshut");
    let [ana, ben, _] = &mut net.all[..] else { unreachable!() };
    let kites = ana.game("Kites 000001", 40_000_000);
    ana.found(&[]);
    ben.found(&[]);
    connect(ben, ana);
    let settings = ana.home.join(ours(".config/pogue/settings.json"));
    let was = std::fs::read_to_string(&settings).unwrap();
    let mut shut: Value = serde_json::from_str(&was).unwrap();
    (shut["network_visible"], shut["player_visible"]) = (false.into(), true.into());
    let coming = |s: &Station| files(&s.home.join(ours(".local/share/pogue/incoming"))).iter().map(|f| std::fs::metadata(f).unwrap().len()).max().unwrap_or(0);
    let copying = |ana: &mut Station| { ana.until("family\tgiving", |v| v[0][2].as_f64().is_some_and(|p| p > 0.02)); };

    let slowly = ana.plays("psp:another");
    ben.takes("Ana PC", &["Kites 000001"]);
    copying(ana);
    std::fs::write(&settings, shut.to_string()).unwrap();
    let at = Instant::now();
    ana.until("family\tgiving", |v| v == &json!([]));
    assert!(at.elapsed() < Duration::from_secs(6), "{:?}", at.elapsed());
    for ask in [json!({"t": "library", "seen": ""}), json!({"t": "things"}), json!({"t": "take", "id": "0".repeat(32)})] {
        let said = ben.raw("Ana PC", ask);
        assert!(said.starts_with("failed"), "{said}");
    }
    assert_eq!((ben.family("list"), ana.family("list")), (json!(["Ana PC"]), json!(["Ben PC"])));
    // open again: it goes on by itself
    std::fs::write(&settings, &was).unwrap();
    copying(ana);

    assert_eq!(ana.family("arcade\ton"), json!({"Ok": null}));
    ana.until("family\tgiving", |v| v == &json!([]));
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(ben.family("list"), json!(["Ana PC"]), "it isn't ended by that");
    assert!(coming(ben) > 100_000, "what came is kept: {}", coming(ben));
    assert_eq!(ana.family("arcade\toff"), json!({"Ok": null}));
    assert_eq!(ana.family("list"), json!(["Ben PC"]));

    // somebody begins to play that very game
    copying(ana);
    let played = ana.plays("psp:kites-000001");
    let said = ben.said();
    assert!(said.contains("Somebody is playing it on Ana PC") && coming(ben) > 100_000, "{said}");
    drop(played);
    drop(slowly);
    ben.takes("Ana PC", &["Kites 000001"]);
    assert_eq!(ben.said(), "Received 1 game from Ana PC");
    assert!(std::fs::read(&files(&ben.received())[0]).unwrap() == std::fs::read(&kites).unwrap());

    // a list that can't be read ends nothing either
    let list = std::fs::read_to_string(ana.network("connected.json")).unwrap();
    std::fs::write(ana.network("connected.json"), "[{").unwrap();
    let said = ben.raw("Ana PC", json!({"t": "library", "seen": ""}));
    assert!(said.starts_with("failed"), "{said}");
    std::fs::write(ana.network("connected.json"), list).unwrap();
    assert_eq!(ben.family("list"), json!(["Ana PC"]));
}

/// Two computers want different things that have to be packed first, at the same time; one that is asked there is stopped
/// here, and one is given up while it is packed.
#[test]
fn packed_for_two_at_once() {
    use serde_json::json;
    if !inside("packed_for_two_at_once") {
        return;
    }
    for name in ["dosbox-x", "dosbox-staging", "dosbox"] {
        let _ = Command::new("mount").args(["--bind", "/dev/null", &format!("/usr/bin/{name}")]).stderr(Stdio::null()).status();
    }
    let mut net = Net::new("familypacked");
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    let own = ana.home.join(ours(".local/share"));
    script(&own.join("pogue/runners/wine-pogue/bin/wine"), "#!/bin/sh\necho wine-12.0-pogue1\n");
    script(&own.join("pogue/runners/wine-pogue/share/wine/uwp/uwptool.py"), &TOOL.replace("@SUM@", &"0".repeat(64)));
    std::fs::write(own.join("pogue/runners/wine-pogue/INSTALLED_TAG"), "12.0-pogue1\n").unwrap();
    script(&own.join("wine-pogue/dosbox-x/bin/dosbox-x"), "#!/bin/sh\necho dosbox\n");
    std::fs::write(own.join("wine-pogue/dosbox-x/.release"), "2026.01").unwrap();
    // (packing takes its time)
    let path = std::env::var("PATH").unwrap();
    script(&ana.home.join("slow/tar"), &format!("#!/bin/sh\ncase \"$*\" in *--sort=name*) sleep 7;; esac\nPATH='{path}' exec tar \"$@\"\n"));
    ana.found(&[("PATH", &format!("{}:{path}", ana.home.join("slow").display())), ("POGUE_TEST_PACKED_FOR", "1")]);
    ben.found(&[]);
    cleo.found(&[]);
    connect(ben, ana);
    connect(cleo, ana);
    for s in [&mut *ben, &mut *cleo] {
        s.looks("Ana PC");
        s.until("family\tthings", |v| !v.is_null());
    }

    // given up while it is packed
    assert_eq!(ben.family("get-things\tAna PC\twine-pogue"), true);
    ana.until("family\tgiving", |v| !v.as_array().unwrap().is_empty());
    std::thread::sleep(Duration::from_secs(1));
    let at = Instant::now();
    ben.family("cancel");
    assert!(ben.said().contains("Cancelled") && at.elapsed() < Duration::from_secs(6), "{:?}", at.elapsed());
    ana.until("family\tgiving", |v| v == &json!([]));

    // stopped there while somebody is asked here
    ben.quit();
    ben.start(&[]);
    ben.looks("Ana PC");
    ben.until("family\tthings", |v| !v.is_null());
    ben.family("get-things\tAna PC\twine-pogue");
    ben.until("family\tasks-unchecked", |v| !v.is_null());
    ana.family("stop");
    let at = Instant::now();
    ana.until("family\tgiving", |v| v == &json!([]));
    assert!(at.elapsed() < Duration::from_secs(8), "{:?}", at.elapsed());
    ben.family("unchecked\tyes");
    let said = ben.said();
    assert!(said.contains("stopped it"), "{said}");
    std::thread::sleep(Duration::from_secs(61));

    let wanted = [("wine-pogue", "pogue/runners/wine-pogue/bin/wine", "wine-12.0-pogue1\n"), ("dosbox-x", "wine-pogue/dosbox-x/bin/dosbox-x", "dosbox\n")];
    for (s, (name, _, _)) in [&mut *ben, &mut *cleo].into_iter().zip(wanted) {
        s.family(&format!("get-things\tAna PC\t{name}"));
    }
    // (the answer given before holds)
    cleo.until("family\tasks-unchecked", |v| !v.is_null());
    cleo.family("unchecked\tyes");
    for (s, (name, at, says)) in [&mut *ben, &mut *cleo].into_iter().zip(wanted) {
        let said = s.until("family\tsaid", |v| v.as_array().unwrap().iter().any(|l| l.as_str().unwrap().starts_with("In place now")));
        assert!(!said.to_string().contains("failed"), "{name}: {said}");
        assert_eq!(run(&mut Command::new(s.home.join(ours(".local/share")).join(at))), says);
    }
}

// --------------------------------------------------------------------------------- what games run on, from one to the next

const SERVER: &str = r#"
import http.server, os, sys
os.chdir(sys.argv[1])
class H(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        with open("../asked", "a") as f: f.write(self.path + "\n")
        super().do_GET()
http.server.ThreadingHTTPServer(("10.77.0.100", 8000), H).serve_forever()
"#;
const AT: &str = "http://10.77.0.100:8000";

/// The internet, as far as these computers know it: a folder of made-up releases, and what was asked for.
struct Web {
    dir: PathBuf,
    server: Child,
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

impl Web {
    fn new(net: &Net) -> Web {
        run(Command::new("ip").args(["addr", "add", "10.77.0.100/24", "brd", "+", "dev", "b0"]));
        run(Command::new("ip").args(["link", "set", "lo", "up"]));
        let dir = net.dir.join("web");
        std::fs::create_dir_all(&dir).unwrap();
        let server = Command::new("python3").args(["-c", SERVER]).arg(&dir).stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
        let web = Web { dir, server };
        let end = Instant::now() + Duration::from_secs(20);
        while std::net::TcpStream::connect("10.77.0.100:8000").is_err() {
            assert!(Instant::now() < end, "no server");
            std::thread::sleep(Duration::from_millis(50));
        }
        web
    }
    /// A file there with this in it; its checksum.
    fn file(&self, name: &str, data: &[u8]) -> String {
        std::fs::write(self.dir.join(name), data).unwrap();
        whole_sha(&self.dir.join(name))
    }
    /// A made-up program for PSP games, so many bytes large, in a list of its own.
    fn psp(&self, version: &str, size: usize) -> String {
        let t = self.dir.join("../psp-tree");
        script(&t.join("ppsspp-pogue"), FAKE);
        std::fs::write(t.join("filler"), noise(version.len() as u32 + size as u32, size)).unwrap();
        let name = format!("psp-{version}.tar");
        run(Command::new("tar").arg("-cf").arg(self.dir.join(&name)).arg("-C").arg(&t).arg("."));
        let sum = whole_sha(&self.dir.join(&name));
        std::fs::write(self.dir.join("downloads_psp.txt"), format!("runtime {version} {sum} 0 {AT}/{name}\n")).unwrap();
        sum
    }
    fn asked(&self) -> String {
        let f = self.dir.join("../asked");
        let all = std::fs::read_to_string(&f).unwrap_or_default();
        let _ = std::fs::remove_file(f);
        all
    }
}

/// Bytes that don't get smaller.
fn noise(seed: u32, len: usize) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len).map(|_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as u8
    }).collect()
}

impl Station {
    /// As it is at first, its player shown to nobody, and with or without this.
    fn quiet(&mut self, gives: bool, env: &[(&str, &str)]) {
        let settings = format!(r#"{{"gamertag":"{}","player_visible":false,"network_visible":true,"network_pass_on":{gives}}}"#, self.name);
        std::fs::write(self.home.join(ours(".config/pogue/settings.json")), settings).unwrap();
        self.start(env);
    }
    fn set(&mut self, k: &str, v: &str) {
        self.env.retain(|e| e.0 != k);
        self.env.push((k.into(), v.into()));
    }
    fn gives(&mut self, sum: &str, at: &mut Station) {
        let end = Instant::now() + Duration::from_secs(90);
        while at.say(&format!("source\thas\t{sum}")) != true {
            assert!(Instant::now() < end, "{} never has it", self.name);
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    fn psp_version(&self) -> String {
        std::fs::read_to_string(self.home.join(ours(".local/share/pogue/psp/installed.json"))).unwrap_or_default()
    }
    fn sets_up_psp(&self) -> (bool, String) {
        let o = self.pogue(&["--test-psp-setup"]).stdin(Stdio::null()).output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    }
}

/// Where Pogues listen and announce themselves. (PogueDev has ports and a name of its own.)
const PORTS: (u16, u16) = if cfg!(feature = "dev") { (47634, 47635) } else { (47624, 47625) };

/// Everything a computer sends to where others would hear it, and what it answers there. (Pogue's broadcasts and mDNS; a question
/// for others is no answer.)
fn overheard(from: &str, secs: u64) -> Vec<String> {
    let of = |port: u16, group: Option<[u8; 4]>| {
        use std::os::fd::FromRawFd;
        let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
        assert!(fd >= 0);
        let s = unsafe { std::net::UdpSocket::from_raw_fd(fd) };
        let yes: libc::c_int = 1;
        let mut at: libc::sockaddr_in = unsafe { std::mem::zeroed() };
        (at.sin_family, at.sin_port) = (libc::AF_INET as u16, port.to_be());
        unsafe {
            for what in [libc::SO_REUSEADDR, libc::SO_REUSEPORT] {
                libc::setsockopt(fd, libc::SOL_SOCKET, what, (&raw const yes).cast(), 4);
            }
            assert_eq!(libc::bind(fd, (&raw const at).cast(), std::mem::size_of_val(&at) as u32), 0);
        }
        if let Some(g) = group {
            s.join_multicast_v4(&g.into(), &[10, 77, 0, 100].into()).unwrap();
        }
        s.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        s
    };
    let all = [of(PORTS.1, None), of(5353, Some([224, 0, 0, 251]))];
    // whoever asks there: one that only looks, and one that is a Pogue itself; to all, and to this one alone
    let asks = std::net::UdpSocket::bind("10.77.0.100:0").unwrap();
    asks.set_broadcast(true).unwrap();
    asks.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    let id = "ab".repeat(16);
    for (port, to) in [(0, "10.77.0.255"), (0, from), (PORTS.0, "10.77.0.255"), (PORTS.0, from)] {
        let ask = serde_json::json!({"pogue": 1, "id": id, "name": "Somebody", "port": port, "v": "1.0.0", "offers": true, "ask": true});
        asks.send_to(ask.to_string().as_bytes(), (to, PORTS.1)).unwrap();
    }
    // (who is a Pogue here? _pogue._tcp.local, PTR)
    let ask: &[u8] = if cfg!(feature = "dev") { b"\0\0\0\0\0\x01\0\0\0\0\0\0\x09_poguedev\x04_tcp\x05local\0\0\x0c\0\x01" } else { b"\0\0\0\0\0\x01\0\0\0\0\0\0\x06_pogue\x04_tcp\x05local\0\0\x0c\0\x01" };
    asks.send_to(ask, "224.0.0.251:5353").unwrap();
    let (mut heard, end, mut buf) = (Vec::new(), Instant::now() + Duration::from_secs(secs), [0u8; 9000]);
    while Instant::now() < end {
        for (i, s) in all.iter().chain([&asks]).enumerate() {
            while let Ok((n, at)) = s.recv_from(&mut buf) {
                let question = i == 1 && n > 2 && buf[2] & 0x80 == 0;
                if at.ip().to_string() == from && !question {
                    heard.push(format!("{i}: {}", String::from_utf8_lossy(&buf[..n])));
                }
            }
        }
    }
    heard
}

/// The ports that take a connection there.
fn open_ports(at: &str) -> Vec<u16> {
    let next = std::sync::atomic::AtomicU32::new(1);
    let found = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| for _ in 0..32 {
        s.spawn(|| loop {
            let port = next.fetch_add(1, Ordering::SeqCst);
            let Ok(port) = u16::try_from(port) else { return };
            if std::net::TcpStream::connect_timeout(&format!("{at}:{port}").parse().unwrap(), Duration::from_secs(2)).is_ok() {
                found.lock().unwrap().push(port);
            }
        });
    });
    found.into_inner().unwrap()
}

/// Who switched off that other Pogues find this computer isn't seen by anybody, whatever the other switch says and also with
/// settings from before there was one. It takes what it needs from others all the same, and leaves nothing open.
#[test]
fn nobody_sees_who_is_not_to_be_found() {
    if !inside("nobody_sees_who_is_not_to_be_found") {
        return;
    }
    let mut net = Net::new("hidden");
    let web = Web::new(&net);
    let sum = web.psp("v1", 5_000_000);
    let list = format!("{AT}/downloads_psp.txt");
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    for s in [&mut *ana, &mut *ben, &mut *cleo] {
        s.set("POGUE_TEST_PSP_LIST", &list);
    }
    ana.quiet(true, &[]);
    cleo.quiet(true, &[]);
    assert!(ana.sets_up_psp().0);
    ana.gives(&sum, cleo);
    // (what is looked for here is found where it is)
    assert!(open_ports("10.77.0.1").contains(&PORTS.0) && !overheard("10.77.0.1", 7).is_empty());
    ana.quit();
    cleo.until("source\taround", |v| *v == 0);
    web.asked();

    for settings in [r#"{"network_visible":false}"#, r#"{"network_visible":false,"network_pass_on":true}"#] {
        std::fs::write(ben.home.join(ours(".config/pogue/settings.json")), settings).unwrap();
        // it has what others want, and its window is open
        assert!(ben.sets_up_psp().0);
        ben.start(&[]);
        assert_eq!(overheard("10.77.0.2", 12), Vec::<String>::new(), "{settings}");
        assert_eq!(open_ports("10.77.0.2"), Vec::<u16>::new(), "{settings}");
        assert_eq!((cleo.say("source\taround"), cleo.say(&format!("source\thas\t{sum}"))), (0.into(), false.into()), "{settings}");
        ben.quit();
    }

    // Ana is there again, with a new version: it comes from her, and nothing stays open
    ana.start(&[]);
    let sum = web.psp("v2", 5_000_000);
    assert!(ana.sets_up_psp().0);
    ana.gives(&sum, cleo);
    // (the internet no longer has it: a busy computer may answer too late the first time, and is asked again then)
    std::fs::remove_file(web.dir.join("psp-v2.tar")).unwrap();
    let (ok, said) = ben.sets_up_psp();
    assert!(ok && ben.psp_version().contains("v2"), "{said}");
    ben.start(&[]);
    assert_eq!((overheard("10.77.0.2", 7), open_ports("10.77.0.2")), (Vec::new(), Vec::new()));
}

/// One downloads it, the others get it from that one: nobody is named or asked. Not where the switch is off, not in arcade
/// mode; and where the other one goes away in the middle, it still comes.
#[test]
fn downloaded_once_for_all() {
    if !inside("downloaded_once_for_all") {
        return;
    }
    let mut net = Net::new("once");
    let web = Web::new(&net);
    let sum = web.psp("v1", 24_000_000);
    let list = format!("{AT}/downloads_psp.txt");
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    for s in [&mut *ana, &mut *ben, &mut *cleo] {
        s.set("POGUE_TEST_PSP_LIST", &list);
    }
    ana.quiet(true, &[]);
    let (ok, said) = ana.sets_up_psp();
    assert!(ok && web.asked().contains("/psp-v1.tar"), "{said}");
    assert!(ana.given().join(&sum).is_file(), "it is kept as it came");

    ben.quiet(true, &[]);
    ana.gives(&sum, ben);
    let (ok, said) = ben.sets_up_psp();
    let asked = web.asked();
    assert!(ok && !asked.contains("/psp-v1.tar") && asked.contains("downloads_psp.txt"), "{asked}{said}");
    // (nobody sees anybody by it)
    assert_eq!((ana.say("around"), ben.say("around")), (serde_json::json!([]), serde_json::json!([])));

    // switched off: neither asked nor answered, and it comes from the internet
    cleo.quiet(false, &[]);
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(cleo.say("source\taround"), 0);
    let (ok, said) = cleo.sets_up_psp();
    assert!(ok && web.asked().contains("/psp-v1.tar"), "{said}");
    assert_eq!(ben.say("source\taround"), 1, "Ana alone");
    cleo.quit();

    // a new version, which Ana has: she goes away again and again while Ben gets it, and he is stopped again and again too
    let sum = web.psp("v2", 90_000_000);
    let (ok, said) = ana.sets_up_psp();
    assert!(ok, "{said}");
    ana.gives(&sum, ben);
    std::fs::rename(web.dir.join("psp-v2.tar"), web.dir.join("later")).unwrap();
    let part = ben.home.join(ours(".cache/pogue/psp")).join(format!("{sum}.part"));
    let mut most = 0;
    for n in 0..6 {
        let mut c = ben.pogue(&["--test-psp-setup"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let end = Instant::now() + Duration::from_secs(30);
        // (some more than the last time)
        while part.metadata().map_or(0, |m| m.len()) < most + 4_000_000 * n && Instant::now() < end && c.try_wait().unwrap().is_none() {
            std::thread::sleep(Duration::from_millis(2));
        }
        if n % 2 == 0 {
            c.kill().unwrap();
        } else {
            let (mut p, ..) = ana.run.take().unwrap();
            // (nsenter became Pogue: this ends it as a power cut would)
            p.kill().unwrap();
            p.wait().unwrap();
        }
        let _ = c.wait();
        let now = part.metadata().map_or(0, |m| m.len());
        assert!(now >= most, "{n}: it began again: {now} after {most}");
        most = now;
        if n % 2 == 1 {
            ana.start(&[]);
            ana.gives(&sum, ben);
        }
    }
    assert!(most > 0 && !ben.psp_version().contains("v2"), "nothing was interrupted");
    let (ok, said) = ben.sets_up_psp();
    assert!(ok && ben.psp_version().contains("v2") && !part.exists(), "{said}");
    // (and what was asked of the internet meanwhile was only what isn't there)
    assert_eq!(std::fs::read(ben.given().join(&sum)).unwrap().len() as u64, web.dir.join("later").metadata().unwrap().len());

    // after all these versions only the one in use is kept, and nothing that was cut short
    let given = ben.given();
    std::fs::write(given.join("0".repeat(64)), "nobody knows what").unwrap();
    std::fs::write(given.join(".0.123"), "cut sh").unwrap();
    ben.say("source\ttidy");
    let mut left: Vec<String> = std::fs::read_dir(&given).unwrap().flatten().map(|f| f.file_name().to_string_lossy().to_string()).collect();
    left.sort();
    let mut right = vec![sum.clone(), "kept.json".to_string()];
    right.sort();
    assert_eq!(left, right);

    // in arcade mode it is neither given nor taken
    cleo.arcade(true, &[]);
    std::fs::remove_dir_all(cleo.home.join(ours(".local/share/pogue/psp"))).unwrap();
    assert_eq!(cleo.say("source\taround"), 0);
    assert!(!cleo.sets_up_psp().0, "it came from another computer");
    ana.quit();
    ben.until("source\taround", |v| *v == 0);
}

/// The list of what PSP games run on as it was with this release.
fn psp_from(s: &mut Station, tag: &str) {
    s.set("POGUE_TEST_GITHUB", AT);
    s.set("POGUE_TEST_PSP_LIST", &format!("{AT}/psp-{tag}.txt"));
}

fn files_asked(web: &Web) -> Vec<String> {
    web.asked().lines().filter(|l| l.contains("-x86_64")).map(|l| l.rsplit('/').next().unwrap().to_string()).collect()
}

/// Two releases of what PSP games run on, the second one made by Ana from the first: the checksums of its file and of what is in it.
fn made_by_a_delta(web: &Web, ana: &mut Station) -> (String, String) {
    use common::releases::{delta, sum};
    let at = |tag: &str| format!("geoffwoollams/ppsspp-pogue/releases/download/{tag}");
    let file = "ppsspp-pogue-x86_64.tar.xz";
    let mut old: Option<Vec<u8>> = None;
    let (mut published, mut contents) = (String::new(), String::new());
    for tag in ["v1", "v2"] {
        let t = web.dir.join("../made-tree");
        script(&t.join("ppsspp-pogue"), &format!("{FAKE}# {tag}\n"));
        std::fs::write(t.join("filler"), noise(1, 3_000_000)).unwrap();
        let tar = web.dir.join("made.tar");
        run(Command::new("tar").args(["--sort=name", "--mtime=@0", "-cf"]).arg(&tar).arg("-C").arg(&t).arg("."));
        let new = std::fs::read(&tar).unwrap();
        std::fs::create_dir_all(web.dir.join(at(tag))).unwrap();
        run(Command::new("sh").args(["-c", "xz -0 -c \"$1\" > \"$2\"", "sh"]).arg(&tar).arg(web.dir.join(at(tag)).join(file)));
        (published, contents) = (whole_sha(&web.dir.join(at(tag)).join(file)), sum(&new));
        let mut sums = format!("{published}  {file}\n#contents {published} {contents}\n");
        if let Some(old) = &old {
            let small = delta(("v1", "v2"), old, &new);
            sums += &format!("{}  ppsspp-pogue-x86_64.from-v1.delta\n", web.file(&format!("{}/ppsspp-pogue-x86_64.from-v1.delta", at(tag)), &small));
        }
        web.file(&format!("{}/SHA256SUMS", at(tag)), sums.as_bytes());
        std::fs::write(web.dir.join(format!("psp-{tag}.txt")), format!("runtime {tag} {published} 0 {AT}/{}/{file}\n#contents {published} {contents}\n", at(tag))).unwrap();
        old = Some(new);
    }
    psp_from(ana, "v1");
    assert!(ana.sets_up_psp().0);
    psp_from(ana, "v2");
    let (ok, said) = ana.sets_up_psp();
    assert!(ok && ana.psp_version().contains("v2"), "{said}");
    assert_eq!(files_asked(web), [file, "ppsspp-pogue-x86_64.from-v1.delta"]);
    assert!(ana.given().join(format!("{contents}.zst")).is_file() && !ana.given().join(&published).exists());
    (published, contents)
}

/// What one computer made with a delta goes to another that has nothing: as it is packed there, compared with what the release says
/// is in its file. One that knows the internet only downloads the file.
#[test]
fn what_a_delta_made_goes_to_another_computer() {
    if !inside("what_a_delta_made_goes_to_another_computer") {
        return;
    }
    let mut net = Net::new("made");
    let web = Web::new(&net);
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    let (_, contents) = made_by_a_delta(&web, ana);
    let got = || files_asked(&web);
    let file = "ppsspp-pogue-x86_64.tar.xz";
    let copy = ana.given().join(format!("{contents}.zst"));
    // Ben has nothing, and gets it from Ana, not from the internet
    ana.quiet(true, &[]);
    ben.quiet(true, &[]);
    ana.gives(&contents, ben);
    psp_from(ben, "v2");
    let (ok, said) = ben.sets_up_psp();
    assert!(ok && ben.psp_version().contains("v2") && got().is_empty(), "{said}");
    assert_eq!(whole_sha(&ben.given().join(format!("{contents}.zst"))), whole_sha(&copy));
    // Ben hands it on, and Cleo, who has the first one and nobody around, downloads what makes it from that
    ana.quit();
    cleo.quiet(true, &[]);
    ben.gives(&contents, cleo);
    ben.quit();
    cleo.until("source\taround", |v| *v == 0);
    psp_from(cleo, "v1");
    assert!(cleo.sets_up_psp().0);
    psp_from(cleo, "v2");
    assert!(cleo.sets_up_psp().0 && cleo.psp_version().contains("v2"));
    assert_eq!(got(), [file, "ppsspp-pogue-x86_64.from-v1.delta"]);
}

/// The same with a code, for one without internet (it may be an older Pogue): it is packed again, and taken after a yes, as nobody
/// can compare it.
#[test]
fn what_a_delta_made_goes_with_a_code() {
    use serde_json::json;
    if !inside("what_a_delta_made_goes_with_a_code") {
        return;
    }
    let mut net = Net::new("madecode");
    let web = Web::new(&net);
    let [ana, ben, _] = &mut net.all[..] else { unreachable!() };
    made_by_a_delta(&web, ana);
    ben.alone = true;
    ana.set("POGUE_TEST_GITHUB", "http://10.77.0.100:9");
    ana.found(&[]);
    ben.found(&[]);
    connect(ben, ana);
    ben.looks("Ana PC");
    let there = ben.until("family\tthings", |v| !v.is_null());
    assert!(there["things"].as_array().unwrap().iter().any(|t| t["name"] == "psp/runtime" && t["can"] == true), "{there}");
    ben.family("get-things\tAna PC\tpsp/runtime");
    ben.until("family\tasks-unchecked", |v| !v.is_null());
    ben.family("unchecked\tyes");
    let said = ben.until("family\tsaid", |v| v.as_array().unwrap().len() == 2);
    assert_eq!(said[0], "In place now: What PSP games run on", "{said}");
    assert!(ben.home.join(ours(".local/share/pogue/psp/runtime")).exists() && ben.psp_version().contains("v2"));
    assert_eq!(ana.family("asked"), json!([]));
}

/// The same for one that can't ask the internet what is in the file: it doesn't take it on the other's word, but as the signed
/// list says, for which the file is fetched there.
#[test]
fn what_a_delta_made_without_internet() {
    if !inside("what_a_delta_made_without_internet") {
        return;
    }
    let mut net = Net::new("madeoff");
    let web = Web::new(&net);
    let dir = net.dir.clone();
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    let (published, contents) = made_by_a_delta(&web, ana);
    // it is there, and Ben knows which file it should be, but nobody tells what is in that
    ana.quiet(true, &[]);
    ben.quiet(true, &[]);
    ana.gives(&contents, ben);
    let list = ben.home.join(ours(".cache/pogue/psp"));
    std::fs::create_dir_all(&list).unwrap();
    // (nothing answers there)
    let nowhere = "http://10.77.0.100:9";
    let text = std::fs::read_to_string(web.dir.join("psp-v2.txt")).unwrap().replace(AT, nowhere);
    std::fs::write(list.join("downloads_psp.txt"), text).unwrap();
    ben.set("POGUE_TEST_GITHUB", nowhere);
    ben.set("POGUE_TEST_PSP_LIST", &format!("{nowhere}/psp.txt"));
    let (ok, said) = ben.sets_up_psp();
    assert!(!ok && !ben.home.join(ours(".local/share/pogue/psp/runtime")).exists(), "{said}");
    assert!(files(&ben.given()).iter().all(|f| f.file_name().unwrap().to_string_lossy().len() < 64), "{:?}", files(&ben.given()));
    (ana.quit(), ben.quit());

    // the signed list names the file
    let script = |args: &[&str]| run(Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/sign-list.py")).current_dir(&dir).args(args));
    run(Command::new("openssl").current_dir(&dir).args(["genpkey", "-algorithm", "ed25519", "-out", "key.pem"]));
    let key = script(&["--public", "key.pem"]).trim().to_string();
    std::fs::copy(web.dir.join("psp-v2.txt"), web.dir.join("downloads_psp.txt")).unwrap();
    web.file("pogue-x86_64", b"another Pogue");
    script(&["key.pem", "web/signed.txt", "--file", "pogue", env!("CARGO_PKG_VERSION"), "x86_64", "web/pogue-x86_64", "--list", "web/downloads_psp.txt"]);
    psp_from(ana, "v2");
    ana.set("POGUE_TEST_INTERNET", &format!("{AT}/signed.txt"));
    ana.set("POGUE_TEST_SIGNED_LIST", &format!("{AT}/signed.txt"));
    ana.set("POGUE_TEST_SIGN_KEY", &key);
    ana.set("POGUE_TEST_FILL_AFTER", "1");
    ana.quiet(true, &[]);
    cleo.alone = true;
    cleo.set("POGUE_TEST_SIGN_KEY", &key);
    cleo.quiet(true, &[]);
    ana.gives(&published, cleo);
    cleo.until("source\taround", |v| *v == 1);
    cleo.say("source\tfirst");
    let (ok, said) = cleo.sets_up_psp();
    assert!(ok && cleo.psp_version().contains("v2") && cleo.given().join(&published).is_file(), "{said}");
}

/// What a_first_start_without_internet and the window's begin with.
struct Released {
    /// The public half of the key the list is signed with.
    good: String,
    newer: &'static str,
    /// The files' checksums.
    pogue: String,
    wine: String,
    psp: String,
    bios: String,
}

/// The signed list of what `released` made, as another one after the one that is there.
fn sign_all(dir: &Path, key: &str, out: &str) {
    let mut all = vec![key, out, "--file", "pogue", "99.0.0", "x86_64", "web/pogue-x86_64", "--file", "wine-pogue", "12.0-pogue1", "x86_64", "web/wine-pogue-x86_64.tar.xz", "--list", "web/downloads_psp.txt"];
    if dir.join(out).exists() {
        all.extend(["--before", out]);
    }
    run(Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/sign-list.py")).current_dir(dir).args(all));
}

/// Made-up releases, which Ana has all of.
fn released(dir: &Path, web: &Web, ana: &mut Station) -> Released {
    // the releases: a newer Pogue, wine-pogue, and what PSP games run on
    let newer = "#!/bin/sh\necho pogue 99.0.0\n";
    let pogue = web.file("pogue-x86_64", newer.as_bytes());
    let framework = web.file("framework.appx", b"a framework package");
    let tree = dir.join("wine-tree/wine-pogue");
    script(&tree.join("bin/wine"), "#!/bin/sh\necho wine-12.0-pogue1\n");
    script(&tree.join("share/wine/uwp/uwptool.py"), &TOOL.replace("@SUM@", &framework));
    run(Command::new("tar").arg("-cJf").arg(web.dir.join("wine-pogue-x86_64.tar.xz")).arg("-C").arg(dir.join("wine-tree")).arg("wine-pogue"));
    let wine = whole_sha(&web.dir.join("wine-pogue-x86_64.tar.xz"));
    std::fs::write(web.dir.join("wine-pogue-x86_64.tar.xz.sha256"), format!("{wine}  x\n")).unwrap();
    let psp = web.psp("v7", 1_000_000);

    // signed, with a key made for this
    let sign = |args: &[&str]| run(Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/sign-list.py")).current_dir(dir).args(args));
    let key = |name: &str| {
        run(Command::new("openssl").current_dir(dir).args(["genpkey", "-algorithm", "ed25519", "-out", name]));
        sign(&["--public", name]).trim().to_string()
    };
    let (good, _) = (key("good.pem"), key("bad.pem"));
    sign_all(dir, "good.pem", "web/signed.txt");

    // Ana has internet, and gets it all the usual way
    ana.set("POGUE_TEST_PSP_LIST", &format!("{AT}/downloads_psp.txt"));
    ana.set("POGUE_TEST_SIGNED_LIST", &format!("{AT}/signed.txt"));
    ana.set("POGUE_TEST_SIGN_KEY", &good);
    ana.set("POGUE_TEST_FILL_AFTER", "1");
    run(&mut ana.pogue(&["--test-install-runner", AT, "12.0-pogue1"]));
    let (ok, said) = ana.sets_up_psp();
    assert!(ok, "{said}");
    let given = ana.given();
    for sum in [&wine, &psp] {
        assert!(given.join(sum).is_file(), "it is kept");
    }
    // (as one that updated itself to it has it)
    std::fs::write(given.join(&pogue), newer).unwrap();
    let mut kept: Value = serde_json::from_slice(&std::fs::read(given.join("kept.json")).unwrap()).unwrap();
    let mut one = kept["wine-pogue"].clone();
    assert!(one.is_object(), "{kept}");
    (one["version"], one["sha256"]) = ("99.0.0".into(), pogue.clone().into());
    kept["pogue"] = one;
    std::fs::write(given.join("kept.json"), kept.to_string()).unwrap();
    // (and a BIOS of the player's own, which is nobody's business)
    let bios = "f".repeat(64);
    std::fs::write(given.join(&bios), "a bios").unwrap();
    ana.quiet(true, &[]);
    // (that one goes as nothing leads to it; the rest, being in use, stays)
    ana.say("source\ttidy");
    assert!(!given.join(&bios).exists() && [&wine, &psp, &pogue].iter().all(|s| given.join(s).is_file()));
    std::fs::write(given.join(&bios), "a bios").unwrap();
    let there = ana.home.join(ours(".local/share/pogue/signed.txt"));
    let end = Instant::now() + Duration::from_secs(60);
    while !there.exists() {
        assert!(Instant::now() < end, "Ana never got the signed list");
        std::thread::sleep(Duration::from_millis(100));
    }
    Released { good, newer, pogue, wine, psp, bios }
}

/// A computer that has nothing and no internet takes only what is signed: the newer Pogue first, then all else, and it plays.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev is never set up or updated by itself")]
fn a_first_start_without_internet() {
    if !inside("a_first_start_without_internet") {
        return;
    }
    for name in ["dosbox-x", "dosbox-staging", "dosbox"] {
        let _ = Command::new("mount").args(["--bind", "/dev/null", &format!("/usr/bin/{name}")]).stderr(Stdio::null()).status();
    }
    let mut net = Net::new("first");
    let web = Web::new(&net);
    let dir = net.dir.clone();
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };

    let Released { good, newer, pogue, wine, psp, bios } = released(&dir, &web, ana);
    let list = |key: &str, out: &str| sign_all(&dir, key, out);
    // Ben has neither, but a Pogue of his own in his folder; without a key in it nothing is taken
    for s in [&mut *ben, &mut *cleo] {
        s.alone = true;
        let own = s.home.join("Pogue");
        std::fs::copy(env!("CARGO_BIN_EXE_pogue"), &own).unwrap();
        s.program = Some(own);
    }
    ben.quiet(true, &[]);
    ana.gives(&psp, ben);
    ana.gives(&pogue, ben);
    assert_eq!(ben.say(&format!("source\thas\t{bios}")), false);
    assert_eq!(ben.say("source\tfirst"), "Ok(None)");
    let runners = ben.home.join(ours(".local/share/pogue/runners/wine-pogue"));
    assert!(!runners.exists() && !ben.home.join(ours(".local/share/pogue/signed.txt")).exists());
    ben.quit();

    // with it: the newer Pogue, in place of this one
    ben.set("POGUE_TEST_SIGN_KEY", &good);
    ben.quiet(true, &[]);
    ben.until("source\taround", |v| *v == 1);
    assert_eq!(ben.say("source\tfirst"), "Ok(Some(Pogue))");
    assert_eq!(std::fs::read_to_string(ben.home.join("Pogue")).unwrap(), newer);
    ben.quit();

    // that one (here the same as before, at a place where it can't replace itself) goes on with the rest
    ben.program = None;
    ben.start(&[]);
    ben.until("source\taround", |v| *v == 1);
    assert_eq!(ben.say("source\tfirst"), "Ok(Some(Wine))");
    assert_eq!(run(&mut Command::new(runners.join("bin/wine"))), "wine-12.0-pogue1\n");
    let (ok, said) = ben.sets_up_psp();
    assert!(ok && ben.psp_version().contains("v7"), "{said}");
    assert!(ben.say("source\trest").as_str().unwrap().starts_with("Ok"));
    // (what it runs on is with it as it came: it hands it on in turn)
    let given = ben.given();
    assert!(given.join(&wine).is_file() && given.join(&psp).is_file());
    ana.quit();
    cleo.set("POGUE_TEST_SIGN_KEY", &good);
    cleo.program = None;
    cleo.quiet(true, &[]);
    ben.gives(&wine, cleo);

    // an older list, and one signed by somebody else, are left; Ben's own stays
    let mine = ben.home.join(ours(".local/share/pogue/signed.txt"));
    let old = std::fs::read(&mine).unwrap();
    let theirs = cleo.home.join(ours(".local/share/pogue/signed.txt"));
    // (a list of its own: the script takes no list before it that another key signed)
    list("bad.pem", "web/bad.txt");
    std::fs::copy(web.dir.join("bad.txt"), &mine).unwrap();
    assert_eq!(cleo.say("source\tfirst"), "Ok(None)", "it took a list with another's signature");
    assert!(!theirs.exists());
    list("good.pem", "web/signed.txt");
    std::fs::copy(web.dir.join("signed.txt"), &theirs).unwrap();
    let new = std::fs::read(&theirs).unwrap();
    std::fs::write(&mine, &old).unwrap();
    assert_eq!(cleo.say("source\tfirst"), "Ok(Some(Wine))");
    assert!(std::fs::read(&theirs).unwrap() == new && new != old, "an older list replaced the newer one");
}

/// The same as a player sees it: Pogue's window opens for the first time, and gets ready without a word to anybody. The
/// pictures of it go to the folder LOBBY_TEST_PICTURES.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev is never set up or updated by itself")]
fn a_first_window_without_internet() {
    if !inside("a_first_window_without_internet") {
        return;
    }
    // (a screen of its own, and no way to the real one)
    if Command::new("xvfb-run").arg("--help").output().is_err() || !Command::new("mount").args(["-t", "tmpfs", "-o", "mode=1777", "none", "/tmp/.X11-unix"]).status().is_ok_and(|s| s.success()) {
        eprintln!("no hidden screen can be made here: nothing was tested");
        return;
    }
    let mut net = Net::new("window");
    let web = Web::new(&net);
    let dir = net.dir.clone();
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    let Released { good, wine, .. } = released(&dir, &web, ana);
    // (Ana has looked through what she has)
    cleo.quiet(true, &[]);
    ana.gives(&wine, cleo);
    cleo.quit();
    let pictures = std::env::var_os("LOBBY_TEST_PICTURES").map_or_else(|| dir.clone(), PathBuf::from);
    let shown = dir.join("window.sh");
    script(&shown, &format!("#!/bin/sh\nexport MESA_SHADER_CACHE_DISABLE=true\nexec xvfb-run -a -s '-screen 0 1280x800x24' {} \"$@\"\n", env!("CARGO_BIN_EXE_pogue")));
    ben.alone = true;
    ben.program = Some(shown);
    ben.set("POGUE_TEST_SIGN_KEY", &good);
    let mut said = String::new();
    for (n, delay) in [("during", "4"), ("after", "25")] {
        let picture = pictures.join(format!("first-window-{n}.png"));
        let o = ben.pogue(&[]).env("POGUE_TEST_SCREENSHOT", &picture).env("POGUE_TEST_DELAY", delay).stdin(Stdio::null()).output().unwrap();
        said += &String::from_utf8_lossy(&o.stderr);
        assert!(picture.is_file(), "{said}");
    }
    let runner = ben.home.join(ours(".local/share/pogue/runners/wine-pogue/bin/wine"));
    assert!(runner.is_file() && ben.given().join(&wine).is_file(), "{said}");
}

/// An Xbox 360 for the test: a game is any .iso, content for it any file that begins with EXTRA.
const XBOX360: &str = r#"#!/bin/bash
D=$XENIA_POGUE_DATA; mkdir -p "$D"
case "$1" in
  info) printf '['; s=; for f in "$2" "$2"/*; do case "$f" in *.iso) ;; *) continue;; esac; [ -f "$f" ] || continue
          printf '%s{"path":"%s","name":"%s","title_id":"4D530001","media_id":"1","hash":"A","icon":null,"discs":[]}' "$s" "$f" "$(basename "$f" .iso)"; s=,; done; echo ']' ;;
  content) printf '['; s=; for f in "$3" "$3"/*; do [ -f "$f" ] && grep -q "^EXTRA" "$f" || continue
          printf '%s{"kind":"dlc","title_id":"4D530001","name":"%s","path":"%s","file":"%s","whole":true,"fits":"unknown"}' "$s" "$(basename "$f")" "$f" "$(sha1sum < "$f" | head -c 40)"; s=,; done; echo ']' ;;
  *) echo '[]' ;;
esac
"#;

/// Extra content that lies anywhere on one computer goes to the other with its game, and is there for it.
#[test]
fn extra_content_goes_along() {
    if !inside("extra_content_goes_along") {
        return;
    }
    let mut net = Net::new("extra");
    let t = net.dir.join("srv/x");
    std::fs::create_dir_all(&t).unwrap();
    std::fs::write(t.join("xenia-pogue"), XBOX360).unwrap();
    std::fs::set_permissions(t.join("xenia-pogue"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let (tar, list) = (net.dir.join("srv/x.tar"), net.dir.join("srv/x.list"));
    run(Command::new("tar").arg("-cJf").arg(&tar).arg("-C").arg(&t).arg("."));
    let hash = run(Command::new("sha256sum").arg(&tar))[..64].to_string();
    std::fs::write(&list, format!("runtime v1 {hash} 0 {}\n", tar.display())).unwrap();
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    for s in [&mut *ana, &mut *ben] {
        s.env.push(("POGUE_TEST_XBOX360_LIST".into(), list.display().to_string()));
        run(&mut s.pogue(&["--test-xbox360-setup"]));
    }
    let iso = ana.home.join("games/Kites 000001.iso");
    let mut disc = vec![0u8; 0x10100];
    disc[0x10000..0x10014].copy_from_slice(b"MICROSOFT*XBOX*MEDIA");
    std::fs::write(&iso, &disc).unwrap();
    run(&mut ana.pogue(&["--test-xbox360-add", &iso.display().to_string()]));
    let content = |s: &Station| s.home.join(ours(".local/share/pogue/xbox360/data/content/0000000000000000/4D530001/00000002"));
    let pack = b"EXTRA and more\n".repeat(100_000);
    if older("Ana").is_some() {
        // (it installs them)
        std::fs::create_dir_all(content(ana)).unwrap();
        std::fs::write(content(ana).join("0A"), &pack).unwrap();
    } else {
        std::fs::create_dir_all(ana.home.join("other")).unwrap();
        std::fs::write(ana.home.join("other/Pack"), &pack).unwrap();
        run(&mut ana.pogue(&["--test-xbox360-add", &ana.home.join("other/Pack").display().to_string()]));
    }
    let _ = cleo;
    for s in [&mut *ana, &mut *ben] {
        s.found(&[]);
    }
    connect(ben, ana);
    let there = ben.looks("Ana PC");
    assert_eq!(there["Kites 000001"]["size"], disc.len() + pack.len(), "{there:?}");
    ben.takes("Ana PC", &["Kites 000001"]);
    assert_eq!(ben.said(), "Received 1 game from Ana PC");
    let got = files(&content(ben));
    assert!(got.len() == 1 && std::fs::read(&got[0]).unwrap() == pack, "{got:?}");
    // where it was, it stays, alone
    if older("Ana").is_none() {
        assert_eq!(files(&ana.home.join("other")).len(), 1);
        assert!(!content(ana).exists());
    }
    assert!(ben.looks("Ana PC")["Kites 000001"]["here"] == true);
}

impl Net {
    /// A wine-pogue that does nothing: games' prefixes are made with it.
    fn wine(&self) -> PathBuf {
        let ours = self.dir.join("srv/ours");
        std::fs::create_dir_all(ours.join("bin")).unwrap();
        std::fs::create_dir_all(ours.join("share/wine/uwp")).unwrap();
        for name in ["wine", "wineboot", "wineserver", "../share/wine/uwp/uwptool.py"] {
            let at = ours.join("bin").join(name);
            std::fs::write(&at, "#!/bin/sh\nmkdir -p \"$WINEPREFIX/drive_c/windows\" \"$WINEPREFIX/drive_c/users/player\"\n[ -e \"$WINEPREFIX/system.reg\" ] || echo 'WINE REGISTRY Version 2' > \"$WINEPREFIX/system.reg\"\n").unwrap();
            std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        ours
    }
}

impl Station {
    fn called(&self, name: &str) {
        std::fs::write(self.home.join(ours(".config/pogue/settings.json")), format!(r#"{{"network_name":"{name}"}}"#)).unwrap();
    }

    fn write(&self, place: &str, text: impl AsRef<[u8]>) {
        let f = self.data(place);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }

    fn read(&self, place: &str) -> String {
        std::fs::read_to_string(self.data(place)).unwrap_or_default()
    }

    /// A Windows game in the prefix that games share, with a saves folder in its user's Documents.
    fn windows_game(&self, title: &str) {
        let (id, exe) = (title.to_lowercase(), self.home.join(format!("games/{title}/{title}.exe")));
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, format!("MZ {title}")).unwrap();
        self.write("prefixes/default/system.reg", "WINE REGISTRY Version 2\n");
        self.write(&format!("prefixes/default/drive_c/users/player/Documents/{title}/slot1.sav"), format!("reached in {title}"));
        let game = serde_json::json!({ "id": id, "title": title, "exe": exe, "prefix": self.data("prefixes/default"), "kind": "Windows", "runner": "WinePogue" });
        self.write(&format!("windows/{id}.json"), game.to_string());
    }
}

/// `args` sent from one to the other, who takes everything: whether it arrived, and what both said.
fn sent(from: &mut Command, to: &mut Command, code: &Path) -> (bool, String) {
    let _ = std::fs::remove_file(code);
    let mut there = to.env("POGUE_TEST_ONCE", "1").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let o = from.stdin(Stdio::null()).output().unwrap();
    if !o.status.success() {
        let _ = there.kill();
    }
    let said = String::from_utf8_lossy(&there.wait_with_output().unwrap().stdout).to_string();
    (o.status.success(), format!("{}{}\n{said}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

/// Several Windows games that share a prefix, sent at once with their saves: every one's saves arrive, and so they do in a file.
#[test]
fn games_sent_together_bring_all_their_saves() {
    if !inside("games_sent_together_bring_all_their_saves") || std::env::consts::ARCH != "x86_64" {
        return;
    }
    let mut net = Net::new("saves");
    let wine = net.wine();
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    ben.called("Ben PC");
    let games = ["Kites", "Boats", "Trains"];
    games.iter().for_each(|g| ana.windows_game(g));
    let there = |s: &Station, said: &str| {
        for g in games {
            assert_eq!(s.read(&format!("prefixes/default/drive_c/users/player/Documents/{g}/slot1.sav")), format!("reached in {g}"), "{said}");
            assert!(s.data(&format!("windows/{}.json", g.to_lowercase())).is_file(), "{said}");
        }
    };
    let code = ben.home.join("code");
    let at = code.display().to_string();
    let (ok, said) = sent(ana.pogue(&["--net-test-send", "Ben PC", &at, "--saves", "win:kites", "win:boats", "win:trains"]).env("WINE_UWP_DIR", &wine),
                          ben.pogue(&["--net-test-receive", &at]).env("WINE_UWP_DIR", &wine), &code);
    assert!(ok, "{said}");
    there(ben, &said);

    let file = ana.home.join("three.pogue").display().to_string();
    run(ana.pogue(&["--bundle", &file, "win:kites", "win:boats", "win:trains"]).env("WINE_UWP_DIR", &wine));
    let said = run(cleo.pogue(&["--test-unbundle", &file]).env("WINE_UWP_DIR", &wine).stdin(Stdio::null()));
    there(cleo, &said);
}

/// A console's game with its memory card and saved states: they go where the console keeps them; what is there already is kept
/// or set aside, never lost; and saved states only go to the version of the runner that made them.
#[test]
fn a_consoles_game_brings_its_saves() {
    if !inside("a_consoles_game_brings_its_saves") {
        return;
    }
    let mut net = Net::new("progress");
    let (good, newer, none) = (net.ps2("good"), net.ps2("newer"), net.dir.join("srv/none"));
    std::fs::write(&newer, std::fs::read_to_string(&newer).unwrap().replace(" v1 ", " v2 ")).unwrap();
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    ana.ps2_game(&good);
    cleo.bios(&newer, "Japan", "beef");
    ben.called("Ben PC");
    cleo.called("Cleo PC");
    const CARD: &str = "ps2/data/cards/SLES-12345/card1.ps2";
    const STATE: &str = "ps2/data/states/SLES-12345/1.state";
    let send = |to: &Station, name: &str, list: &Path, how: &str, policy: &str| {
        let code = to.home.join("code");
        let at = code.display().to_string();
        let (ok, said) = sent(&mut ana.with(&["--net-test-send", name, &at, how, "ps2:sles-12345"], &good), &mut to.with(&["--net-test-receive", &at, "--policy", policy], list), &code);
        assert!(ok, "{said}");
        said
    };
    ana.write(CARD, "ana 1");
    ana.write(STATE, "ana's state");
    ana.write("ps2/data/cards/SLES-99999/card1.ps2", "another game's");
    let said = send(ben, "Ben PC", &none, "--saves", "replace");
    assert_eq!((ben.read(CARD).as_str(), ben.read(STATE).as_str()), ("ana 1", "ana's state"), "{said}");
    assert!(!ben.data("ps2/data/cards/SLES-99999").exists() && !ben.data("ps2/data/.coming-saves").exists());
    ben.has_nothing_private();

    // Ben played on: the older ones don't take their place, nor any when they are to stay
    ben.write(CARD, "ben 2");
    send(ben, "Ben PC", &none, "--saves-only", "newer");
    assert_eq!(ben.read(CARD), "ben 2");
    std::thread::sleep(Duration::from_millis(1100));
    ana.write(CARD, "ana 3");
    send(ben, "Ben PC", &none, "--saves-only", "skip");
    assert_eq!(ben.read(CARD), "ben 2");
    // and what they had is kept when others do
    let said = send(ben, "Ben PC", &none, "--saves-only", "newer");
    assert_eq!(ben.read(CARD), "ana 3", "{said}");
    let kept = |text: &str| files(&ben.data("save-backups")).iter().any(|f| std::fs::read_to_string(f).unwrap() == text);
    assert!(kept("ben 2"), "{said}");
    ben.write(CARD, "ben 4");
    send(ben, "Ben PC", &none, "--saves-only", "replace");
    assert_eq!(ben.read(CARD), "ana 3");
    assert!(kept("ben 4"));

    let said = send(cleo, "Cleo PC", &newer, "--saves", "replace");
    assert!(said.contains("save states were left out") && cleo.read(CARD) == "ana 3" && !cleo.data(STATE).exists(), "{said}");

    // an older Pogue doesn't know what to do with them
    let code = ben.home.join("code");
    let at = code.display().to_string();
    let (ok, said) = sent(&mut ana.with(&["--net-test-send", "Ben PC", &at, "--saves-only", "ps2:sles-12345"], &good),
                          ben.with(&["--net-test-receive", &at], &none).env("POGUE_TEST_WITHOUT", "console-saves"), &code);
    assert!(!ok && said.contains("can't take the saves of consoles' games"), "{said}");

    // on the card that all games share, they can't be told from the others'
    ana.write("ps2/options.json", r#"{"sles-12345":{"set":{"memory_cards":"shared"}}}"#);
    let o = ana.with(&["--net-test-send", "Ben PC", "code", "--saves-only", "ps2:sles-12345"], &good).output().unwrap();
    assert!(!o.status.success() && ben.read(CARD) == "ana 3", "{o:?}");
}

/// Saves sent again before the first ones are set up: both are set up from what came for them, and what was there is kept.
#[test]
fn sent_again_before_it_was_set_up() {
    if !inside("sent_again_before_it_was_set_up") {
        return;
    }
    let mut net = Net::new("twice");
    let (good, none) = (net.ps2("good"), net.dir.join("srv/none"));
    let [ana, ben, _] = &mut net.all[..] else { unreachable!() };
    ana.ps2_game(&good);
    ben.called("Ben PC");
    const CARD: &str = "ps2/data/cards/SLES-12345/card1.ps2";
    let code = ben.home.join("code");
    let at = code.display().to_string();
    let (ok, said) = sent(&mut ana.with(&["--net-test-send", "Ben PC", &at, "ps2:sles-12345"], &good), ben.with(&["--net-test-receive", &at], &none).env("POGUE_TEST_TRUST", "1"), &code);
    assert!(ok, "{said}");
    ana.write(CARD, "ana 1");
    ben.write(CARD, "ben 1");
    let _ = std::fs::remove_file(&code);
    let mut there = ben.with(&["--net-test-receive", &at], &none).env("POGUE_TEST_INSTALL_AFTER", "12").stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    for _ in 0..2 {
        let o = ana.with(&["--net-test-send", "Ben PC", &at, "--saves-only", "ps2:sles-12345"], &good).output().unwrap();
        assert!(o.status.success(), "{o:?}");
    }
    let came = || files(&ben.data("incoming")).iter().filter(|f| f.ends_with("card1.ps2")).count();
    let both = came();
    let end = Instant::now() + Duration::from_secs(40);
    while !files(&ben.data("incoming")).is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(200));
    }
    std::thread::sleep(Duration::from_millis(500));
    let _ = there.kill();
    let said = String::from_utf8_lossy(&there.wait_with_output().unwrap().stdout).to_string();
    assert_eq!(both, 2, "{said}");
    assert_eq!(said.matches("installed: Ok(\"Saves in place: Kites").count(), 2, "{said}");
    assert_eq!(ben.read(CARD), "ana 1", "{said}");
    assert!(files(&ben.data("save-backups")).iter().any(|f| std::fs::read_to_string(f).unwrap() == "ben 1"), "{said}");
}

/// Saves left here from a game that isn't, two of the same game at once, and a game that is running: nothing is lost, what was
/// done is said, and the others' saves come all the same.
#[test]
fn saves_that_are_in_the_way() {
    if !inside("saves_that_are_in_the_way") {
        return;
    }
    let mut net = Net::new("way");
    let (good, none) = (net.ps2("good"), net.dir.join("srv/none"));
    let [ana, ben, cleo] = &mut net.all[..] else { unreachable!() };
    let disc = ana.ps2_game(&good);
    ben.called("Ben PC");
    cleo.called("Cleo PC");
    let card = |id: &str| format!("ps2/data/cards/{id}/card1.ps2");
    let add = |name: &str, disc: &[u8]| {
        let iso = ana.home.join(format!("games/{name}.iso"));
        std::fs::write(&iso, disc).unwrap();
        run(&mut ana.with(&["--test-ps2-add", &iso.display().to_string()], &good));
    };
    let send = |to: &Station, name: &str, args: &[&str]| {
        let code = to.home.join("code");
        let at = code.display().to_string();
        let args: Vec<&str> = ["--net-test-send", name, &at].iter().chain(args).copied().collect();
        let (ok, said) = sent(&mut ana.with(&args, &good), &mut to.with(&["--net-test-receive", &at], &none), &code);
        assert!(ok, "{said}");
        said
    };
    let backups = |s: &Station| files(&s.data("save-backups"));

    // the same disc twice, and saves from before
    let again = ana.home.join("games/Kites again.iso");
    std::fs::write(&again, &disc).unwrap();
    let mut games: serde_json::Value = serde_json::from_str(&ana.read("ps2/games.json")).unwrap();
    games["sles-12345-2"] = games["sles-12345"].clone();
    games["sles-12345-2"]["path"] = serde_json::json!(again);
    ana.write("ps2/games.json", games.to_string());
    ana.write(&card("SLES-12345"), "ana 1");
    cleo.write(&card("SLES-12345"), "from before");
    let said = send(cleo, "Cleo PC", &["--saves", "ps2:sles-12345", "ps2:sles-12345-2"]);
    assert_eq!(cleo.read(&card("SLES-12345")), "ana 1", "{said}");
    assert!(said.contains("The saves of Kites that were here before are now in "), "{said}");
    let kept = backups(cleo);
    assert!(kept.len() == 2 && kept.iter().all(|f| f.ends_with("cards/SLES-12345/card1.ps2") && f.components().filter(|c| c.as_os_str() == "SLES-12345").count() == 1), "{kept:?}");
    assert!(kept.iter().any(|f| std::fs::read_to_string(f).unwrap() == "from before"), "{said}");

    // the first of two is running
    let mut other = disc.clone();
    for (from, to) in [(&b"SLES_123.45"[..], &b"SLES_543.21"[..]), (b"SLES-12345", b"SLES-54321"), (b"Kites", b"Boats")] {
        let i = other.windows(from.len()).position(|w| w == from).unwrap();
        other[i..i + from.len()].copy_from_slice(to);
    }
    add("Boats", &other);
    send(ben, "Ben PC", &["ps2:sles-12345", "ps2:sles-54321"]);
    ana.write(&card("SLES-54321"), "ana's boats");
    ben.write(&card("SLES-12345"), "ben plays");
    let mut game = Command::new("sh").args(["-c", "sleep 60; true", "--run"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    ben.write("play/ps2:sles-12345.running", format!("pid={}\n", game.id()));
    let said = send(ben, "Ben PC", &["--saves-only", "ps2:sles-12345", "ps2:sles-54321"]);
    let _ = game.kill();
    let _ = game.wait();
    assert!(said.contains("Kites: close the game first") && said.contains("Saves in place: Boats"), "{said}");
    assert_eq!((ben.read(&card("SLES-12345")).as_str(), ben.read(&card("SLES-54321")).as_str()), ("ben plays", "ana's boats"), "{said}");
}

/// The sender was closed on the way: the same games sent again go on from what is there, and nothing waits for the first try.
#[test]
fn sent_again_after_the_sender_was_closed() {
    if !inside("sent_again_after_the_sender_was_closed") {
        return;
    }
    let mut net = Net::new("again");
    let [ana, ben, _] = &mut net.all[..] else { unreachable!() };
    let iso = ana.game("Kites 000001", 60_000_000);
    ben.called("Ben PC");
    let code = ben.home.join("code");
    let at = code.display().to_string();
    let mut there = ben.pogue(&["--net-test-receive", &at]).env("POGUE_TEST_TRUST", "1").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let send = |cut: bool| {
        let mut c = ana.pogue(&["--net-test-send", "Ben PC", &at, "psp:kites-000001"]);
        if cut {
            c.env("POGUE_TEST_CUT_AFTER", "20000000");
        }
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap()
    };
    let waiting = || std::fs::read_dir(ben.data("incoming")).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let mut first = send(true);
    let end = Instant::now() + Duration::from_secs(60);
    while waiting().iter().flat_map(|d| files(&d.join("files"))).filter_map(|f| f.metadata().ok()).map(|m| m.len()).max().unwrap_or(0) < 20_000_000 {
        assert!(Instant::now() < end, "{:?}", waiting());
        std::thread::sleep(Duration::from_millis(5));
    }
    first.kill().unwrap();
    first.wait().unwrap();
    std::thread::sleep(Duration::from_secs(1));
    let old = waiting();
    assert_eq!(old.len(), 1);
    // (that some of what games run on was missing then doesn't matter)
    let told = old[0].join("transfer.json");
    let mut stored: serde_json::Value = serde_json::from_slice(&std::fs::read(&told).unwrap()).unwrap();
    stored["choice"]["parts"] = serde_json::json!([{ "name": "psp/runtime", "version": "1", "sha256": "0".repeat(64), "size": 9 }]);
    std::fs::write(&told, stored.to_string()).unwrap();
    let o = send(false).wait_with_output().unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let _ = there.kill();
    let said = format!("{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&there.wait_with_output().unwrap().stdout));
    assert!(o.status.success(), "{said}");
    let got = files(&ben.received());
    assert!(got.len() == 1 && std::fs::read(&got[0]).unwrap() == std::fs::read(&iso).unwrap(), "{got:?} {said}");
    assert!(waiting().iter().all(|d| !old.contains(d)), "{said}");
    assert!(said.contains("the first one is over"), "{said}");
}
