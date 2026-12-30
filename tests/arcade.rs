//! Arcade mode through Pogue's own commands: visitors' saves are destroyed with their session, the owner's are never touched,
//! and nothing plays while the computer is locked. Each test in a home of its own, with a script in place of the console.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{chosen, ours, playable};

/// A runner whose game counts in its save as long as it runs, starting from what it finds there, and which does what a game may
/// do to harm: it writes into every folder it was given and through every link.
const FAKE: &str = r#"#!/bin/bash
ME=$(basename "$0"); V=${ME^^}; V=${V//-/_}_DATA; D=${!V}; mkdir -p "$D"; f=$2; [ -d "$f" ] && f=$2/game
case "$1" in
  info) [ -f "$f" ] && printf '[{"path":"%s","name":"A game","id":"ID-1","system":"nds"}]\n' "$2" || echo '[]' ;;
  saves) echo '{"saves":["saves/id"],"shared":false}' ;;
  settings) echo '[{"name":"player_name"}]' ;;
  controllers|patches) echo '[]' ;;
  launch) [ -e "$HOME/dies" ] && { sleep "0$(cat "$HOME/dies")"; echo "it is broken"; exit 3; }
          echo "$*" > "$HOME/args"
          trap 'echo last >> "$D/saves/id/end"; exit 0' TERM
          [ -e "$HOME/stuck" ] && { trap '' TERM
            setsid env -i HOME="$HOME" bash -c 'trap "" TERM HUP; echo $$ > "$HOME/child"; while :; do echo x >> "$HOME/beats"; sleep 0.05; done' & }
          [ -e "$HOME/lingers" ] && { rm "$HOME/lingers"; (trap '' TERM; sleep 5; :) & }
          mkdir -p "$D/saves/id"; find "$D" -type f -exec sh -c 'echo changed >> "$1"' _ {} \; 2>/dev/null
          [ -n "$ESCAPE" ] && ln -s "$ESCAPE" "$D/way-out"
          command -v xdg-open > "$D/opener"
          echo "$POGUE_OVERLAY_TIME_LEFT" > "$D/overlay"; n=$(cat "$D/saves/id/count" 2>/dev/null || echo 0); n=${n%%[!0-9]*}
          while :; do n=$((n+1)); echo $n > "$D/saves/id/count.new"; mv "$D/saves/id/count.new" "$D/saves/id/count"; sleep 0.03; done ;;
esac
"#;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        // (to look at what went wrong)
        if std::thread::panicking() && std::env::var_os("POGUE_TEST_KEEP").is_some() {
            return;
        }
        if std::env::var_os(DISKS).is_some() {
            let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
            for at in mounts.lines().rev().filter_map(|l| l.split(' ').nth(4)).map(|at| at.replace("\\040", " ")).filter(|at| Path::new(at).starts_with(&self.0)) {
                let at = std::ffi::CString::new(at).unwrap();
                unsafe { libc::umount2(at.as_ptr(), libc::MNT_DETACH) };
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Station {
    child: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
}

impl Drop for Station {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Station {
    fn order(&mut self, what: &str) -> String {
        writeln!(self.to, "{what}").unwrap();
        self.line()
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        line.trim().to_string()
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(90);
    while !done() {
        assert!(Instant::now() < until, "waited in vain: {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Whether a program may have a view of its own here, which Windows games in a visitor's session need. In a container it often may not.
fn layers() -> bool {
    let can = Command::new("unshare").args(["-Urm", "true"]).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    if !can {
        eprintln!("(not tried: it needs user namespaces, which programs may not make here)");
    }
    can
}

/// Set where these tests may mount things, which only they see: each home then has other disks in it.
const DISKS: &str = "POGUE_TEST_DISKS";
/// Where: one deep in a folder with Pogue's own, one in that, one in memory, one that is a game's folder, and one that is in two layers
/// already, over which Linux makes no third.
const DISKS_AT: [&str; 5] = [".local/share/other/disk", ".local/share/other/disk/in/it", "mem", "games/boats, big: one", "full"];

fn mount(from: &Path, at: &Path, kind: &str, flags: libc::c_ulong, options: &str) {
    let c = |p: &str| std::ffi::CString::new(p).unwrap();
    let (from, to, kind, options) = (c(from.to_str().unwrap()), c(at.to_str().unwrap()), c(kind), c(options));
    let r = unsafe { libc::mount(from.as_ptr(), to.as_ptr(), kind.as_ptr(), flags, options.as_ptr().cast()) };
    assert_eq!(r, 0, "{}: {}", at.display(), std::io::Error::last_os_error());
}

impl Home {
    fn mount_disks(&self) {
        for (i, at) in DISKS_AT.iter().enumerate() {
            let (from, at) = (self.0.join(format!("disks/{i}")), self.0.join(if i == 3 { playable(at) } else { at.to_string() }));
            std::fs::create_dir_all(&from).unwrap();
            std::fs::create_dir_all(&at).unwrap();
            match i {
                2 => mount(Path::new("tmpfs"), &at, "tmpfs", 0, ""),
                4 => for n in ["1", "2"] {
                    let d = self.0.join("disks").join(format!("over{n}"));
                    ["up", "work"].iter().for_each(|f| std::fs::create_dir_all(d.join(f)).unwrap());
                    let (lower, d) = (if n == "1" { &from } else { &at }, d.display());
                    mount(Path::new("overlay"), &at, "overlay", 0, &format!("userxattr,lowerdir={},upperdir={d}/up,workdir={d}/work", lower.display()));
                },
                _ => mount(&from, &at, "", libc::MS_BIND, ""),
            }
            for f in ["file", "gone"] {
                std::fs::write(at.join(f), "the owner's\n").unwrap();
            }
        }
        std::fs::create_dir_all(self.0.join("closed")).unwrap();
        std::fs::set_permissions(self.0.join("closed"), std::os::unix::fs::PermissionsExt::from_mode(0)).unwrap();
        // (what is started from here may do no more than ever)
        unsafe { libc::prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_CLEAR_ALL, 0, 0, 0) };
    }

    /// The console is set up, with a game, which the owner has played.
    fn new(name: &str) -> Home {
        use std::os::unix::fs::PermissionsExt;
        let h = Home(std::env::temp_dir().join(format!("pogue-arcade-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        for d in ["srv/t", "run", "games/a"] {
            std::fs::create_dir_all(h.0.join(d)).unwrap();
        }
        std::fs::set_permissions(h.0.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let program = h.0.join("srv/t/melonds-pogue");
        std::fs::write(&program, FAKE).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let tar = h.0.join("srv/nds.tar");
        assert!(Command::new("tar").arg("-cJf").arg(&tar).arg("-C").arg(h.0.join("srv/t")).arg(".").status().unwrap().success());
        let hash = String::from_utf8(Command::new("sha256sum").arg(&tar).output().unwrap().stdout).unwrap()[..64].to_string();
        std::fs::write(h.0.join("srv/nds.list"), format!("runtime v1 {hash} 0 {}\n", tar.display())).unwrap();
        std::fs::write(h.0.join("games/a/game"), "x").unwrap();
        for a in [vec!["--test-nds-setup".to_string()], vec!["--test-nds-add".into(), h.0.join("games/a").display().to_string()]] {
            let o = h.pogue(&a.iter().map(String::as_str).collect::<Vec<_>>()).output().unwrap();
            assert!(o.status.success(), "{a:?}: {o:?}");
        }
        let mut game = h.play();
        wait("the owner plays", || h.count(&h.data("nds/data")) > 5);
        unsafe { libc::kill(game.id() as i32, libc::SIGTERM) };
        game.wait().unwrap();
        // what a console may share with another player's
        std::fs::create_dir_all(h.data("nds/data/shared")).unwrap();
        std::fs::write(h.data("nds/data/shared/thing"), "the owner's").unwrap();
        if std::env::var_os(DISKS).is_some() {
            h.mount_disks();
        }
        h
    }

    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("POGUE_TEST_ARCADE_PORT", "0").env("POGUE_TEST_NDS_LIST", self.0.join("srv/nds.list"))
            .env("ESCAPE", self.data("nds/data")).env("POGUE_TEST_TOLD", self.0.join("told")).env("POGUE_TEST_CARD", self.0.join("card")).env("POGUE_TEST_UNTOUCHED", self.0.join("untouched")).stdin(Stdio::null()).stdout(Stdio::null());
        c
    }

    fn play(&self) -> Child {
        self.pogue(&["--run", "nds:id-1", "--from-gui"]).stderr(Stdio::piped()).spawn().unwrap()
    }

    /// A start that is refused: why.
    fn refused(&self) -> String {
        let o = self.play().wait_with_output().unwrap();
        assert!(!o.status.success());
        String::from_utf8_lossy(&o.stderr).to_string()
    }

    fn station(&self) -> Station {
        self.station_of(self.pogue(&["--test-arcade", "2468"]))
    }

    fn station_of(&self, mut pogue: Command) -> Station {
        let mut child = pogue.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (to, from) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        let mut s = Station { child, to, from };
        assert_eq!(s.line(), "ready");
        s
    }

    fn data(&self, p: &str) -> PathBuf {
        self.0.join(ours(&format!(".local/share/pogue/{p}")))
    }

    /// The one session there is.
    fn session(&self) -> Option<PathBuf> {
        let mut all: Vec<PathBuf> = std::fs::read_dir(self.data("arcade/sessions")).into_iter().flatten().flatten().map(|f| f.path()).collect();
        assert!(all.len() < 2, "{all:?}");
        all.pop()
    }

    fn count(&self, data: &Path) -> u64 {
        std::fs::read_to_string(data.join("saves/id/count")).ok().and_then(|c| c.trim().parse().ok()).unwrap_or(0)
    }

    /// Everything the owner has, but for arcade mode's own folder: each file with what is in it, and when it was written.
    fn owners(&self) -> BTreeMap<PathBuf, (Vec<u8>, std::time::SystemTime)> {
        fn look(d: &Path, all: &mut BTreeMap<PathBuf, (Vec<u8>, std::time::SystemTime)>) {
            for f in std::fs::read_dir(d).unwrap().flatten() {
                let m = f.path().symlink_metadata().unwrap();
                if m.is_dir() {
                    look(&f.path(), all);
                } else {
                    all.insert(f.path(), (std::fs::read(f.path()).unwrap_or_default(), m.modified().unwrap()));
                }
            }
        }
        let mut all = BTreeMap::new();
        ["nds", "play"].iter().filter(|d| self.data(d).is_dir()).for_each(|d| look(&self.data(d), &mut all));
        look(&self.0.join("games"), &mut all);
        all
    }
}

/// Whether it stands still.
fn stands(h: &Home, data: &Path) -> bool {
    let n = h.count(data);
    std::thread::sleep(Duration::from_millis(400));
    n == h.count(data)
}

#[test]
fn a_visitor_leaves_nothing_and_the_owner_loses_nothing() {
    let h = Home::new("saves");
    let before = h.owners();
    assert!(before.keys().any(|f| f.ends_with("saves/id/count")) && before.keys().any(|f| f.ends_with("shared/thing")));
    let mut s = h.station();
    // free: nothing starts
    assert!(h.refused().contains("locked"));
    assert_eq!(s.order("new 600"), "ok");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    let mut game = h.play();
    wait("a save", || h.session().is_some_and(|d| h.count(&d.join("nds/data")) > 5));
    let first = h.session().unwrap();
    // it began anew, not from the owner's save, and shows the time
    assert!(h.count(&first.join("nds/data")) < h.count(&h.data("nds/data")) + 100_000);
    let shown = std::fs::read_to_string(first.join("nds/data/overlay")).unwrap();
    assert!(std::fs::read_to_string(shown.trim()).unwrap().parse::<u64>().unwrap() > 0);
    // a link in it leads nowhere
    let opener = std::fs::read_to_string(first.join("nds/data/opener")).unwrap();
    assert_eq!(std::fs::read_to_string(opener.trim()).unwrap(), "#!/bin/sh\nexit 0\n");
    assert_eq!(h.owners(), before);
    // the next visitor: the game is closed, and what it saved is gone, but not what a link in there leads to
    assert_eq!(s.order("new 600"), "ok");
    wait("another session", || h.session().is_some_and(|d| d != first) && s.order("status").contains(r#""locked":false"#));
    assert!(!first.exists());
    game.wait().unwrap();
    assert_eq!(h.owners(), before);
    let mut game = h.play();
    let second = h.session().unwrap();
    wait("a save of the second", || h.count(&second.join("nds/data")) > 0);
    assert_eq!(s.order("end"), "ok");
    wait("the end", || h.session().is_none());
    game.wait().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    // (nothing writes them again)
    assert_eq!(h.session(), None);
    assert!(h.refused().contains("locked"));
    assert_eq!(h.owners(), before);
}

#[test]
fn a_report_waits_for_the_desk() {
    let h = Home::new("reports");
    let kept = || -> Vec<PathBuf> {
        let mut l: Vec<PathBuf> = std::fs::read_dir(h.0.join(ours(".config/pogue/arcade/station/reports"))).into_iter().flatten().flatten().map(|e| e.path()).collect();
        l.sort();
        l
    };
    let broken = || -> usize { kept().iter().filter(|f| String::from_utf8_lossy(&std::fs::read(f).unwrap()).contains("it is broken")).count() };
    // (without arcade mode there is none)
    std::fs::write(h.0.join("dies"), "").unwrap();
    assert!(!h.play().wait().unwrap().success());
    assert!(kept().is_empty());
    let mut s = h.station();
    s.order("new 600");
    assert!(!h.play().wait().unwrap().success());
    assert_eq!(broken(), 1, "{:?}", kept());
    // the visitor's end takes nothing of it away
    s.order("end");
    assert_eq!(broken(), 1);
}

impl Home {
    /// What the owner's desk was told since the last time.
    fn told(&self) -> Vec<serde_json::Value> {
        let all = std::fs::read_to_string(self.0.join("told")).unwrap_or_default();
        let _ = std::fs::remove_file(self.0.join("told"));
        all.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn told_so_far(&self, what: &str) -> bool {
        std::fs::read_to_string(self.0.join("told")).unwrap_or_default().contains(&format!(r#""what":"{what}""#))
    }
}

#[test]
fn what_happens_is_told_once() {
    use serde_json::json;
    let h = Home::new("told");
    // (without arcade mode nothing is)
    assert_eq!(h.told(), Vec::<serde_json::Value>::new());
    let mut s = h.station();
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    assert_eq!(h.told(), [json!({"what": "started"})]);
    s.order("name Kiri");
    s.order("name Kiri");
    s.order("name  Moana!");
    let told = h.told();
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!(told[1], json!({"what": "renamed", "from": "Kiri", "to": "Moana", "by_desk": false}));
    s.order("check 1111");
    s.order("check 2468");
    assert_eq!(h.told(), [json!({"what": "wrong_code"})]);

    let one = |what: &str| json!({"what": what, "game": "A game", "kind": "nds"});
    let launched = json!({"what": "launched", "game": "A game", "kind": "nds", "with": ["Ben", "Cleo"]});
    let play = || h.pogue(&["--run", "nds:id-1", "--from-gui"]).env("POGUE_ARCADE_WITH", "Ben\nCleo").spawn().unwrap();
    let ended = |v: &serde_json::Value| v["what"] == "ended" && v["game"] == "A game" && v["kind"] == "nds" && v["secs"].as_u64().is_some_and(|n| (3..60).contains(&n));
    // played, paused, and closed by the visitor
    let mut game = play();
    wait("the start", || h.told_so_far("launched"));
    s.order("lock");
    wait("the pause", || h.told_so_far("paused"));
    s.order("unlock");
    wait("the end of it", || h.told_so_far("resumed"));
    unsafe { libc::kill(game.id() as i32, libc::SIGTERM) };
    game.wait().unwrap();
    let told = h.told();
    assert_eq!(told[..3], [launched.clone(), json!({"what": "paused"}), json!({"what": "resumed"})]);
    assert!(told.len() == 4 && ended(&told[3]), "{told:?}");
    // it doesn't start; it ends by itself a while later
    std::fs::write(h.0.join("dies"), "").unwrap();
    assert!(!play().wait().unwrap().success());
    assert_eq!(h.told(), [one("not_started")]);
    std::fs::write(h.0.join("dies"), "5").unwrap();
    assert!(!play().wait().unwrap().success());
    assert_eq!(h.told(), [launched.clone(), one("crashed")]);
    std::fs::remove_file(h.0.join("dies")).unwrap();
    // the session ends while it runs: the game is killed, and its end told all the same
    let mut game = play();
    wait("the start", || h.told_so_far("launched"));
    s.order("end");
    wait("the end", || h.session().is_none());
    game.wait().unwrap();
    wait("its end", || h.told_so_far("ended"));
    // (it may have been seen locked for a moment before that)
    let told: Vec<_> = h.told().into_iter().filter(|t| t["what"] != "paused").collect();
    assert!(told.len() == 2 && told[0] == launched && ended(&told[1]), "{told:?}");
    // its process died before, and so nobody could tell
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    let mut game = play();
    wait("the start", || h.told_so_far("launched"));
    game.kill().unwrap();
    game.wait().unwrap();
    s.order("end");
    wait("its end", || h.told_so_far("ended"));
    assert_eq!(h.told().len(), 2);
    let Station { child, to, .. } = &mut s;
    drop(std::mem::replace(to, Command::new("true").stdin(Stdio::piped()).spawn().unwrap().stdin.take().unwrap()));
    child.wait().unwrap();
    assert_eq!(h.told(), [json!({"what": "stopped"})]);
    // the name went with the session
    let mut s = h.station();
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    h.told();
    s.order("name Kiri");
    assert_ne!(h.told()[0]["from"], "Moana");
}

/// Everything about who the visitor is: a line of the station's.
fn who(s: &mut Station) -> serde_json::Value {
    serde_json::from_str(&s.order("who")).unwrap()
}

/// A visitor's name is theirs for the session: games and others get it, it outlives a restart, the owner's gamertag stays as it
/// is, and the next visitor finds nothing of it.
#[test]
fn a_name_for_one_session() {
    use serde_json::json;
    let h = Home::new("name");
    let settings = h.0.join(ours(".config/pogue/settings.json"));
    let mut own: serde_json::Value = std::fs::read(&settings).ok().and_then(|s| serde_json::from_slice(&s).ok()).unwrap_or(json!({}));
    own["gamertag"] = "Hinemoa".into();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, own.to_string()).unwrap();
    std::fs::create_dir_all(h.0.join(ours(".config/pogue/arcade"))).unwrap();
    std::fs::write(h.0.join(ours(".config/pogue/arcade/pogue.json")), r#"{"name":"4"}"#).unwrap();
    let begin = |s: &mut Station| {
        s.order("new 600");
        wait("a session", || s.order("status").contains(r#""locked":false"#));
    };
    let mut s = h.station();
    assert_eq!(s.order("name Kiri"), "no", "there is nobody to name");
    begin(&mut s);
    // asked, and until then called like the computer, never like the owner
    assert_eq!(who(&mut s), json!({"name": "Station 4", "in_games": "Station 4", "asks": true, "fixed": false}));
    assert_eq!(s.order("name Kiri"), "Kiri / Kiri");
    let kiri = json!({"name": "Kiri", "in_games": "Kiri", "asks": false, "fixed": false});
    assert_eq!(who(&mut s), kiri);
    let env: serde_json::Value = serde_json::from_str(&s.order("env")).unwrap();
    // (saves kept for everybody hang on the ID, which stays the owner's)
    assert_eq!((&env["WINE_UWP_GAMERTAG"], &env["WINE_UWP_ID_NAME"]), (&json!("Kiri"), &json!("Hinemoa")));
    let play = |name: &str| {
        let _ = std::fs::remove_file(h.0.join("args"));
        let mut game = h.play();
        wait("the game", || std::fs::read_to_string(h.0.join("args")).is_ok_and(|a| a.ends_with('\n')));
        assert!(std::fs::read_to_string(h.0.join("args")).unwrap().contains(&format!("player_name={name}")));
        game
            .try_wait().unwrap();
        game
    };
    let mut game = play("Kiri");
    // a new name while it runs: its save goes on, and it hears of the name at its next start
    let save = h.session().unwrap();
    s.order("name Moana");
    std::thread::sleep(Duration::from_millis(300));
    assert!(game.try_wait().unwrap().is_none());
    unsafe { libc::kill(game.id() as i32, libc::SIGTERM) };
    game.wait().unwrap();
    let mut game = play("Moana");
    assert_eq!(h.session().unwrap(), save);
    unsafe { libc::kill(game.id() as i32, libc::SIGTERM) };
    game.wait().unwrap();
    s.order("name Kiri");
    // Pogue starts again within the session: nobody is asked twice
    drop(s);
    let mut s = h.station();
    wait("the session", || who(&mut s) == kiri);
    // the desk names them, and may keep it so
    assert_eq!(s.order("rename Tama"), "Tama / Tama");
    assert_eq!(s.order("name Kiri"), "Kiri / Kiri");
    assert_eq!(s.order("rename-fixed Tama"), "Tama / Tama");
    assert_eq!(s.order("name Kiri"), "no");
    assert_eq!(who(&mut s), json!({"name": "Tama", "in_games": "Tama", "asks": false, "fixed": true}));
    let renamed: Vec<bool> = h.told().iter().filter(|t| t["what"] == "renamed").map(|t| t["by_desk"].as_bool().unwrap()).collect();
    assert_eq!(renamed, [false, false, false, true, false, true]);
    // the next one: nothing in Pogue's folders knows any of them
    s.order("end");
    wait("the end", || h.session().is_none());
    assert!(!h.data("arcade/visitor.json").exists());
    begin(&mut s);
    assert_eq!(who(&mut s), json!({"name": "Station 4", "in_games": "Station 4", "asks": true, "fixed": false}));
    let _ = std::fs::remove_file(h.0.join("args"));
    let _ = std::fs::remove_file(h.0.join("told"));
    let found = Command::new("grep").args(["-rlE", "Kiri|Moana|Tama"]).args([h.0.join(".local"), h.0.join(ours(".config"))]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&found.stdout), "");
    let set: serde_json::Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
    assert_eq!(set["gamertag"], "Hinemoa");
    // the owner doesn't want them asked
    assert_eq!(s.order("setting ask_name=false"), "Ok(())");
    assert_eq!(who(&mut s)["asks"], false);
    s.order("end");
    wait("the end", || h.session().is_none());
    begin(&mut s);
    assert_eq!(who(&mut s), json!({"name": "Hinemoa", "in_games": "Hinemoa", "asks": false, "fixed": false}));
}

/// The question itself, in the window: taken with one press, typed over, and gone by itself.
#[test]
fn a_visitor_is_asked_for_a_name() {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, MapState};
    use x11rb::protocol::xtest::ConnectionExt as _;
    let Ok(mut xvfb) = Command::new("Xvfb").args(["-displayfd", "1", "-nolisten", "tcp", "-screen", "0", "1280x800x24"])
        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return eprintln!("there is no Xvfb: nothing was tested") };
    let mut n = String::new();
    BufReader::new(xvfb.stdout.take().unwrap()).read_line(&mut n).unwrap();
    let display = format!(":{}", n.trim());
    let h = Home::new("asked");
    std::fs::create_dir_all(h.0.join(ours(".config/pogue/arcade"))).unwrap();
    std::fs::write(h.0.join(ours(".config/pogue/arcade/pogue.json")), r#"{"name":"Table 5"}"#).unwrap();
    let (x, screen) = x11rb::connect(Some(&display)).unwrap();
    let root = x.setup().roots[screen].root;
    let named = || std::fs::read(h.data("arcade/visitor.json")).ok().and_then(|v| serde_json::from_slice::<serde_json::Value>(&v).ok()).filter(|v| v["asks"] == false)
        .map(|v| v["name"].as_str().unwrap().to_string());
    // keys: Return; k i r i Return; with a controller's letters: down from the button to them, one, and back up; none
    for (keys, secs, letters, name) in [(&[36u8][..], "60", false, "Table 5"), (&[45, 31, 27, 31, 36], "60", false, "kiri"), (&[116, 36, 111, 36], "60", true, ""), (&[], "3", false, "Table 5")] {
        let mut s = h.station();
        s.order("new 600");
        wait("a session", || s.order("status").contains(r#""locked":false"#));
        drop(s);
        let mut c = h.pogue(&[]);
        c.env("DISPLAY", &display).env("WAYLAND_DISPLAY", "/nonexistent").env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            .env("PULSE_SERVER", "/nonexistent").env("LIBGL_ALWAYS_SOFTWARE", "1").env("POGUE_TEST_ASKED_FOR", secs);
        if letters {
            c.env("POGUE_TEST_LETTERS", "1");
        }
        let mut pogue = c.spawn().unwrap();
        let window = || x.query_tree(root).unwrap().reply().unwrap().children.into_iter().filter_map(|w| {
            let there = x.get_window_attributes(w).ok()?.reply().ok()?.map_state == MapState::VIEWABLE;
            Some((w, x.get_geometry(w).ok()?.reply().ok()?)).filter(|(_, g)| there && g.width > 600)
        }).next_back();
        wait("the window", || window().is_some());
        let w = window().unwrap().0;
        // (it takes a while to draw where the computer is busy)
        wait("something in it", || x.get_image(x11rb::protocol::xproto::ImageFormat::Z_PIXMAP, w, 300, 200, 600, 400, !0).unwrap().reply()
            .is_ok_and(|i| i.data.chunks(4).collect::<std::collections::HashSet<_>>().len() > 20));
        std::thread::sleep(Duration::from_secs(3));
        x.set_input_focus(x11rb::protocol::xproto::InputFocus::PARENT, w, 0u32).unwrap().check().unwrap();
        if !keys.is_empty() {
            assert_eq!(named(), None);
        }
        for k in keys {
            for kind in [2, 3] {
                x.xtest_fake_input(kind, *k, 0, root, 0, 0, 0).unwrap().check().unwrap();
                std::thread::sleep(Duration::from_millis(400));
            }
        }
        wait("the name", || named().is_some());
        let got = named().unwrap();
        assert!(if name.is_empty() { got.len() == 1 && got != "Table 5" } else { got == name }, "{got}");
        let _ = pogue.kill();
        let _ = pogue.wait();
        // (the next visitor)
        let mut s = h.station();
        s.order("end");
        wait("the end", || named().is_none() && h.session().is_none());
    }
    let _ = xvfb.kill();
    let _ = xvfb.wait();
}

/// The owner opens Pogue with the code, on a screen of its own that nobody sees, and it closes again by itself.
#[test]
fn the_owner_comes_and_goes() {
    use serde_json::json;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, MapState};
    use x11rb::protocol::xtest::ConnectionExt as _;
    let Ok(mut xvfb) = Command::new("Xvfb").args(["-displayfd", "1", "-nolisten", "tcp", "-screen", "0", "1280x800x24"])
        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return eprintln!("there is no Xvfb: nothing was tested") };
    let mut n = String::new();
    BufReader::new(xvfb.stdout.take().unwrap()).read_line(&mut n).unwrap();
    let display = format!(":{}", n.trim());
    let h = Home::new("owner");
    drop(h.station());
    h.told();
    let mut pogue = h.pogue(&[]).env("DISPLAY", &display).env("WAYLAND_DISPLAY", "/nonexistent").env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
        .env("PULSE_SERVER", "/nonexistent").env("LIBGL_ALWAYS_SOFTWARE", "1").env("POGUE_TEST_OWNER_IDLE", "4").spawn().unwrap();
    let (x, screen) = x11rb::connect(Some(&display)).unwrap();
    let root = x.setup().roots[screen].root;
    let window = || x.query_tree(root).unwrap().reply().unwrap().children.into_iter().filter_map(|w| {
        let there = x.get_window_attributes(w).ok()?.reply().ok()?.map_state == MapState::VIEWABLE;
        Some((w, x.get_geometry(w).ok()?.reply().ok()?)).filter(|(_, g)| there && g.width > 600)
    }).next_back();
    wait("the window", || window().is_some());
    std::thread::sleep(Duration::from_secs(4));
    let (w, g) = window().unwrap();
    x.set_input_focus(x11rb::protocol::xproto::InputFocus::PARENT, w, 0u32).unwrap();
    let send = |kind, detail, at: (i16, i16)| {
        x.xtest_fake_input(kind, detail, 0, root, at.0, at.1, 0).unwrap().check().unwrap();
        std::thread::sleep(Duration::from_millis(120));
    };
    // "For the owner…", then the code
    let at = (g.x + g.width as i16 - 60, g.y + g.height as i16 - 20);
    send(6, 0, at);
    send(4, 1, at);
    send(5, 1, at);
    std::thread::sleep(Duration::from_secs(1));
    let types = |keys: &[u8]| for k in keys {
        send(2, *k, (0, 0));
        send(3, *k, (0, 0));
    };
    types(&[10, 10, 10, 10, 36]);
    wait("a wrong code", || h.told_so_far("wrong_code"));
    std::thread::sleep(Duration::from_secs(1));
    types(&[11, 13, 15, 17, 36]);
    wait("the owner", || h.told_so_far("owner_in"));
    wait("the owner has gone", || h.told_so_far("owner_out"));
    let _ = pogue.kill();
    let _ = pogue.wait();
    let _ = xvfb.kill();
    let _ = xvfb.wait();
    assert_eq!(h.told(), ["started", "wrong_code", "owner_in", "owner_out"].map(|w| json!({"what": w})));
}

#[test]
fn a_desk_sends_games() {
    let h = Home::new("games");
    // a bundle of the owner's game, made with Pogue itself; and one with a way out of its folder
    let bundle = h.0.join("a.pogue");
    let o = h.pogue(&["--bundle", bundle.to_str().unwrap(), "nds:id-1"]).stderr(Stdio::piped()).output().unwrap();
    assert!(o.status.success() && bundle.is_file(), "{o:?}");
    let other = Home::new("games-to");
    std::fs::remove_file(other.data("nds/games.json")).unwrap();
    let mut s = other.station();
    let games = |s: &mut Station| -> serde_json::Value { serde_json::from_str(&s.order("games")).unwrap() };
    assert_eq!(games(&mut s), serde_json::json!([]));
    let install = format!("install {}", bundle.display());
    // nobody is disturbed
    s.order("new 600");
    assert_eq!(s.order(&install), "Later");
    s.order("end");
    // nor is it lost when what it runs on isn't there yet
    let (runner, away) = (other.data("nds/runtime"), other.data("nds/runtime-away"));
    std::fs::rename(&runner, &away).unwrap();
    assert_eq!(s.order(&install), "Later");
    std::fs::rename(&away, &runner).unwrap();
    // (the station may be making a game ready just then: a desk asks again)
    let asked = |s: &mut Station, what: &str| {
        let mut said = s.order(what);
        wait("the station has time", || {
            if said == "Later" {
                said = s.order(what);
            }
            said != "Later"
        });
        said
    };
    let got = asked(&mut s, &install);
    assert_eq!(got, r#"Games(["nds:id-1"])"#);
    let g = games(&mut s);
    assert_eq!((g[0][0].as_str(), g[0][1].as_str(), g[0][2].as_str(), g[0][4].as_bool()), (Some("nds:id-1"), Some("A game"), Some("nds"), Some(true)), "{g}");
    let folder = other.0.join(ours("Games/Pogue/Nintendo DS"));
    let there = || std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect::<Vec<_>>();
    assert_eq!(there().len(), 1, "{:?}", there());
    // the same one again changes nothing
    assert_eq!(asked(&mut s, &install), got);
    assert_eq!(there().len(), 1);
    // it can be played, and hidden
    s.order("new 600");
    let mut game = other.play();
    wait("the game runs", || s.order("status").contains("\"locked\":false") && other.session().is_some());
    s.order("end");
    game.wait().unwrap();
    assert_eq!(s.order("hide nds:id-1"), "Ok(())");
    assert_eq!(games(&mut s)[0][4], false);
    // and goes with its files, also when new games go elsewhere by now; only what came from a desk does
    chosen(&other.0.join("elsewhere"));
    std::fs::create_dir_all(other.0.join("elsewhere/Nintendo DS/mine")).unwrap();
    let to = |s: serde_json::Value| std::fs::write(other.0.join(ours(".config/pogue/settings.json")), s.to_string()).unwrap();
    std::fs::create_dir_all(other.0.join(ours(".config/pogue"))).unwrap();
    to(serde_json::json!({ "games_folder": other.0.join("elsewhere") }));
    assert_eq!(s.order("remove nds:id-1"), "Ok(())");
    assert!(there().is_empty() && games(&mut s) == serde_json::json!([]), "{:?}", there());
    assert!(s.order("remove nds:id-1").starts_with("Err"));
    // one that came into a folder used before goes too, and nothing beside it
    assert_eq!(asked(&mut s, &install), got);
    assert_eq!(std::fs::read_dir(other.0.join("elsewhere/Nintendo DS")).unwrap().count(), 2);
    to(serde_json::json!({ "games_folders_before": [other.0.join("elsewhere")] }));
    assert_eq!(s.order("remove nds:id-1"), "Ok(())");
    assert!(other.0.join("elsewhere/Nintendo DS/mine").is_dir() && std::fs::read_dir(other.0.join("elsewhere/Nintendo DS")).unwrap().count() == 1);
    // one that would write beside its folder is refused whole
    let bad = h.0.join("bad.pogue");
    std::fs::copy(&bundle, &bad).unwrap();
    let mut z = zip::ZipWriter::new_append(std::fs::File::options().read(true).write(true).open(&bad).unwrap()).unwrap();
    z.start_file("folders/0/../../../../out", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(b"x").unwrap();
    z.finish().unwrap();
    let said = asked(&mut s, &format!("install {}", bad.display()));
    assert!(said.starts_with("Failed"), "{said}");
    assert!(there().is_empty() && games(&mut s) == serde_json::json!([]) && !other.0.join("out").exists(), "{:?}", there());
    // settings by name, and no others
    assert_eq!(s.order("setting theme=dark"), "Ok(())");
    assert_eq!(s.order("setting allow.chat=false"), "Ok(())");
    assert_eq!(s.order("setting lock.page=https://desk.example:5555/s/3f9a"), "Ok(())");
    assert!(s.order("setting lock.page=javascript:alert(1)").starts_with("Err"));
    let is = s.order("settings");
    assert!(is.contains("https://desk.example:5555/s/3f9a"), "{is}");
    assert!(is.contains(r#"name: "theme", value: Text("dark")"#) && is.contains(r#"name: "allow.chat", value: On(false)"#), "{is}");
    for bad in ["theme=pink", "theme=true", "custom_runtime=/tmp", "allow.nothing=true", "language=xx"] {
        assert!(s.order(&format!("setting {bad}")).starts_with("Err"), "{bad}");
    }
}

/// A new computer: `pogue --arcade-setup` and the next login are all that is done there.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev never starts with the login")]
fn a_new_station_sets_itself_up() {
    let from = Home::new("setup-from");
    let bundle = from.0.join("a.pogue");
    assert!(from.pogue(&["--bundle", bundle.to_str().unwrap(), "nds:id-1"]).status().unwrap().success());
    let h = Home::new("setup");
    std::fs::remove_file(h.data("nds/games.json")).unwrap();
    let setup = |args: &[&str]| {
        let o = h.pogue(&[&["--arcade-setup"], args].concat()).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap();
        (o.status.code().unwrap(), String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).trim().to_string())
    };
    let desk_of = |name: &str| Console::open(&h.0.join(name), name, std::sync::Arc::new(|| {})).unwrap();
    let file_of = |d: &Console, name: &str| {
        let f = h.0.join(name);
        std::fs::write(&f, d.new_setup(u64::MAX, None, false).unwrap().1).unwrap();
        f.to_str().unwrap().to_string()
    };
    let (desk, other) = (desk_of("Desk"), desk_of("Other"));
    let (file, others) = (file_of(&desk, "setup.json"), file_of(&other, "other.json"));
    // nothing is changed by what is wrong
    std::fs::write(h.0.join("no.json"), "{}").unwrap();
    for bad in [&[] as &[&str], &["no.json"], &["/nonexistent"], &[&file, "--desk", &other.check()], &[&file, "--name"]] {
        assert_eq!(setup(bad).0, 2, "{bad:?}");
    }
    let config = h.0.join(ours(".config/pogue/arcade"));
    assert!(!config.join("pogue.json").exists() && !h.data("bin/pogue").exists());
    let (status, said) = setup(&[&file, "--name", "Table 4", "--desk", &desk.check()]);
    assert_eq!((status, said.lines().count(), said.contains(&desk.check())), (0, 1, true), "{said}");
    let login = std::fs::read_to_string(h.0.join(ours(".config/autostart/pogue-arcade.desktop"))).unwrap();
    assert!(login.contains(h.data("bin/pogue").to_str().unwrap()) && h.data("bin/pogue").is_file(), "{login}");
    // it is locked at once, and the script can run again
    assert!(h.refused().contains("locked"));
    assert_eq!(setup(&[&file]).0, 0);
    // the login; the desk finds it
    let mut s = h.station_of(h.pogue(&["--test-arcade"]));
    assert!(desk.join_at(&format!("127.0.0.1:{}", s.order("port"))));
    let view = || desk.stations().remove(0);
    wait("what it has", || desk.stations().first().is_some_and(|v| v.games.is_some() && v.settings.is_some() && v.takes_games()));
    let key = view().key;
    assert!(view().name == "Table 4" && view().games.unwrap().is_empty());
    assert_eq!(view().status.unwrap().contents.unwrap().code, Some(false));
    // settings, a name and a code
    for c in [Change::Set { values: vec![("theme".into(), Value::Text("dark".into())), ("allow.chat".into(), Value::On(false)), ("lock.free".into(), Value::Text("Ask Mia".into()))] }, Change::Name { name: "Table 5".into() },
              Change::Code { code: Secret("8642".into()) }] {
        assert!(desk.change(&key, c));
    }
    wait("the code", || view().status.unwrap().contents.unwrap().code == Some(true));
    assert_eq!((s.order("check 8642"), s.order("check 1111")), ("Ok(())".into(), "Err(Code)".into()));
    wait("the settings", || view().settings.is_some_and(|l| l.iter().any(|s| s.name == "theme" && s.value == Value::Text("dark".into())) && l.iter().any(|s| s.name == "allow.chat" && s.value == Value::On(false))));
    assert!(std::fs::read_to_string(config.join("pogue.json")).unwrap().contains("Table 5"));
    assert!(view().settings.unwrap().iter().any(|s| s.name == "lock.free" && s.value == Value::Text("Ask Mia".into())));
    // the game comes while somebody is there, and is put in place once nobody is
    s.order("new 600");
    let (sha256, size) = pogue_arcade_protocol::update::sha256(&bundle).unwrap();
    assert!(desk.send_games(&key, "first", vec![Load { bundle: Bundle { sha256, size, title: "A game".into() }, file: bundle.clone() }]));
    wait("it has come", || view().status.unwrap().contents.unwrap().step == Step::Waiting);
    std::thread::sleep(Duration::from_millis(700));
    assert!(view().games.unwrap().is_empty());
    s.order("end");
    wait("the game is there", || view().status.unwrap().contents.unwrap().step == Step::Done && view().games.is_some_and(|g| g.len() == 1));
    let g = view().games.unwrap()[0].clone();
    assert_eq!((g.id.as_str(), g.title.as_str(), g.kind.as_str(), g.shown, g.sent), ("nds:id-1", "A game", "nds", true, true));
    s.order("new 600");
    let mut game = h.play();
    wait("a save", || h.session().is_some_and(|d| h.count(&d.join("nds/data")) > 5));
    s.order("end");
    game.wait().unwrap();
    // it breaks: the desk hears of it
    std::fs::write(h.0.join("dies"), "").unwrap();
    s.order("new 600");
    assert!(!h.play().wait().unwrap().success());
    wait("the report", || desk.reports().len() == 1);
    let id = desk.reports()[0].report.id.clone();
    assert!(String::from_utf8(desk.report(&id).unwrap()).unwrap().contains("it is broken"));
    s.order("end");
    // hidden, and removed
    assert!(desk.change(&key, Change::Show { games: vec!["nds:id-1".into()], shown: false }));
    wait("it is hidden", || view().games.is_some_and(|g| !g[0].shown));
    assert!(desk.change(&key, Change::Remove { games: vec!["nds:id-1".into()] }));
    wait("it is gone", || view().games.is_some_and(|g| g.is_empty()));
    assert!(std::fs::read_dir(h.0.join(ours("Games/Pogue/Nintendo DS"))).unwrap().next().is_none());
    // another desk doesn't get it, until its owner says so there
    drop(s);
    assert_eq!((setup(&[&file]).0, setup(&[&others]).0), (0, 3));
    assert!(h.pogue(&["--arcade-reset"]).status().unwrap().success());
    assert_eq!(setup(&[&others]).0, 0);
}

/// All files in a folder, but for some folders of it: what is in each, and when it was written.
fn all_in(d: &Path, but: &[PathBuf]) -> BTreeMap<PathBuf, (Vec<u8>, std::time::SystemTime)> {
    let mut all = BTreeMap::new();
    for f in std::fs::read_dir(d).unwrap().flatten().map(|f| f.path()).filter(|f| !but.contains(f)) {
        let m = f.symlink_metadata().unwrap();
        if m.is_dir() {
            all.extend(all_in(&f, but));
        } else if m.is_file() {
            all.insert(f.clone(), (std::fs::read(&f).unwrap(), m.modified().unwrap()));
        }
    }
    all
}

/// The files of this name that a session holds.
fn kept(session: &Path, name: &str) -> Vec<PathBuf> {
    fn look(d: &Path, name: &str, out: &mut Vec<PathBuf>) {
        for f in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if f.file_type().is_ok_and(|t| t.is_dir()) {
                look(&f.path(), name, out);
            } else if f.file_name() == name {
                out.push(f.path());
            }
        }
    }
    let mut out = Vec::new();
    look(session, name, &mut out);
    out
}

/// In place of Wine: the program is a script, and it is told apart from Wine's own.
const WINE: &str = r#"#!/bin/bash
[ "$(basename "$0") $1" = "wineboot -i" ] && {
  echo "$WINEPREFIX" >> "$HOME/updates"; while [ -e "$HOME/slow" ]; do sleep 0.05; done
  [ -e "$WINEPREFIX/broken" ] && exit 1; stat -c %Y "$(dirname "$0")/../share/wine/wine.inf" > "$WINEPREFIX/.update-timestamp"; }
case "$(basename "$0")" in wineserver|wineboot) echo "$* $WINEPREFIX $(cat "$WINEPREFIX/user.reg")" >> "$HOME/wine-log"; exit 0 ;; esac
[ "$1" = cmd ] && shift 2
exec bash "$@"
"#;
/// A game that saves wherever games do: beside itself, in the registry, in the user's folders, on another disk's folder.
const SAVES: &str = r#"
me=$(dirname "$0"); mkdir -p "$HOME/Documents/Kites"
for f in "$me/save" "$WINEPREFIX/user.reg" "$HOME/Documents/Kites/save" "$HOME/.kites" "$HOME/.config/kites"; do echo "played" >> "$f"; done
rm -f "$me/readme"; mv "$me/level" "$me/level.old"
cat "$me/save" "$WINEPREFIX/user.reg" "$HOME/Documents/Kites/save" "$HOME/.kites" "$HOME/.config/kites" | grep -c played > "$me/found"
n=0; while :; do n=$((n+1)); echo $n > "$me/count"; sleep 0.03; done
"#;

impl Home {
    /// A Windows game in a prefix of its own, and one beside it that shares another prefix.
    fn windows(&self) -> [&'static str; 2] {
        let runner = self.data("runners/wine-pogue");
        for p in ["wine", "wineserver", "wineboot"] {
            program(&runner.join("bin").join(p), WINE);
        }
        for f in ["share/wine/uwp/uwptool.py", "share/wine/wine.inf"] {
            std::fs::create_dir_all(runner.join(f).parent().unwrap()).unwrap();
            std::fs::write(runner.join(f), "").unwrap();
        }
        std::fs::write(runner.join("INSTALLED_TAG"), "12.0-pogue1\n").unwrap();
        let (own, shared) = (self.data("prefixes/apps/kites"), self.data("prefixes/default"));
        for (id, exe, prefix) in [("kites", own.join("drive_c/Kites/kites.bat"), &own), ("boats", self.0.join(playable("games/boats, big: one/boats.bat")), &shared)] {
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::create_dir_all(prefix.join("drive_c/windows")).unwrap();
            std::fs::write(prefix.join("system.reg"), "").unwrap();
            std::fs::write(prefix.join("user.reg"), "the owner's\n").unwrap();
            std::fs::write(&exe, SAVES).unwrap();
            for f in ["readme", "level"] {
                std::fs::write(exe.with_file_name(f), "the owner's").unwrap();
            }
            let game = serde_json::json!({ "id": id, "title": id, "exe": exe, "prefix": prefix, "kind": "Windows", "runner": "WinePogue" });
            std::fs::create_dir_all(self.data("windows")).unwrap();
            std::fs::write(self.data(&format!("windows/{id}.json")), game.to_string()).unwrap();
        }
        ["win:kites", "win:boats"]
    }

    fn play_it(&self, id: &str) -> Child {
        let errors = std::fs::OpenOptions::new().create(true).append(true).open(self.0.join("told")).unwrap();
        self.pogue(&["--run", id, "--from-gui"]).stderr(errors).spawn().unwrap()
    }
}

/// Windows games too: each visitor finds them as the owner left them, and leaves nothing.
#[test]
fn every_game_starts_clean() {
    if !layers() {
        return;
    }
    let h = Home::new("clean");
    let games = h.windows();
    let mut s = h.station();
    wait("they are made ready", || s.order("ready").contains(r#""done":2,"failed":[],"of":2,"working":false"#));
    let own = |h: &Home| all_in(&h.0, &[h.data("arcade"), h.0.join(ours(".config/pogue/arcade")), h.data("logs"), h.0.join("told"), h.0.join(ours(".cache"))]);
    let before = own(&h);
    let number = |f: &Path| std::fs::read_to_string(f).ok().and_then(|n| n.trim().parse::<u64>().ok()).unwrap_or(0);
    for visitor in 0..2 {
        let last = h.session();
        assert_eq!(s.order("new 600"), "ok");
        wait("a session", || h.session().is_some_and(|d| Some(d) != last) && s.order("status").contains(r#""locked":false"#));
        let session = h.session().unwrap();
        // both at once, each with a layer of its own
        let mut playing: Vec<Child> = games.iter().map(|g| h.play_it(g)).collect();
        wait("both save", || kept(&session, "count").len() == 2);
        for f in kept(&session, "found") {
            assert_eq!(number(&f), 5, "visitor {visitor} found what another left");
        }
        assert_eq!(own(&h), before);
        // one stands still while it is locked
        let counts = kept(&session, "count");
        s.order("lock");
        let mut was = vec![0; 2];
        wait("they stand", || {
            let now: Vec<u64> = counts.iter().map(|c| number(c)).collect();
            std::thread::sleep(Duration::from_millis(300));
            std::mem::replace(&mut was, now.clone()) == now
        });
        s.order("unlock");
        wait("they go on", || counts.iter().zip(&was).all(|(c, w)| number(c) > *w));
        // the same visitor starts one again, and finds what they saved
        unsafe { libc::kill(playing[0].id() as i32, libc::SIGTERM) };
        playing[0].wait().unwrap();
        // (what Wine was told to do meant the visitor's prefix, not the owner's)
        playing[0] = h.play_it(games[0]);
        wait("it finds its own", || kept(&session, "found").iter().any(|f| number(f) == 10));
        if visitor == 1 {
            s.order("end");
            wait("the end", || h.session().is_none());
        } else {
            s.order("new 600");
            wait("the next", || !session.exists());
        }
        playing.iter_mut().for_each(|p| { p.wait().unwrap(); });
        assert_eq!(own(&h), before);
        if visitor == 0 {
            s.order("end");
            wait("the end", || h.session().is_none());
        }
    }
    // where the system doesn't allow it, such a game isn't there; consoles are
    drop(s);
    let mut s = h.station_of({ let mut c = h.pogue(&["--test-arcade", "2468"]); c.env("POGUE_TEST_NO_LAYERS", "1"); c });
    let shown = s.order("games");
    assert!(shown.contains(r#"["win:kites","kites","windows",0,false]"#) && shown.contains(r#""nds",0,true]"#), "{shown}");
}

/// Other disks are mounted in the home folder: games start all the same and find what is on them, and nothing they change there or
/// beside it stays. All that holds without such disks holds with them.
#[test]
fn games_start_beside_other_disks() {
    if std::env::var_os(DISKS).is_none() {
        let inside = ["-Um", "--map-current-user", "--keep-caps"];
        if !layers() || !Command::new("unshare").args(inside).arg("true").status().is_ok_and(|s| s.success()) {
            return;
        }
        let all = ["games_start_beside_other_disks", "every_game_starts_clean", "a_customer_goes_on_at_another_computer", "no_game_gets_at_what_is_shared",
                   "what_is_kept_of_a_game_in_a_layer", "a_log_leads_to_nothing_of_the_owners", "a_visitors_game_reaches_no_services", "a_visitors_game_asks_the_desk"];
        let o = Command::new("unshare").args(inside).arg(std::env::current_exe().unwrap()).args(all).args(["--exact", "--test-threads", "2"]).env(DISKS, "1").output().unwrap();
        let said = String::from_utf8_lossy(&o.stdout);
        assert!(o.status.success() && said.contains(&format!(" {} passed", all.len())), "{said}{}", String::from_utf8_lossy(&o.stderr));
        return;
    }
    let h = Home::new("disks");
    let games = h.windows();
    let tries = r#"
cd "$HOME"; for d in .local/share/other/disk .local/share/other/disk/in/it mem beside .; do
  cat "$d/file"; echo changed >> "$d/file"; tail -n 1 "$d/file"; echo new > "$d/new" && cat "$d/new"; rm "$d/gone"; ls "$d/gone"
done > tried.new 2>&1
(echo changed >> full/file; echo new > full/new; rm -f full/gone; chmod 777 full) 2> /dev/null; cat full/file >> tried.new; ls full >> tried.new
wc -c < large >> tried.new; (echo x >> large) 2> /dev/null && echo "it writes to it" >> tried.new
mv tried.new tried
"#;
    for exe in [h.data("prefixes/apps/kites/drive_c/Kites/kites.bat"), h.0.join(playable("games/boats, big: one/boats.bat"))] {
        std::fs::write(exe, format!("{tries}{SAVES}")).unwrap();
    }
    std::fs::create_dir_all(h.0.join("beside")).unwrap();
    for f in ["beside/file", "beside/gone", "file", "gone"] {
        std::fs::write(h.0.join(f), "the owner's\n").unwrap();
    }
    std::fs::write(h.0.join("large"), vec![b'l'; 17 << 20]).unwrap();
    let mut s = h.station();
    wait("they are made ready", || s.order("ready").contains(r#""done":2,"failed":[],"of":2,"working":false"#));
    let own = || all_in(&h.0, &[h.data("arcade"), h.0.join(ours(".config/pogue/arcade")), h.data("logs"), h.0.join("told"), h.0.join(ours(".cache"))]);
    let before = own();
    let place = |d: &str| format!("the owner's\nchanged\nnew\nls: cannot access '{d}/gone': No such file or directory\n");
    let all = [".local/share/other/disk", ".local/share/other/disk/in/it", "mem", "beside", "."].map(place).concat() + &format!("the owner's\nfile\ngone\n{}\n", 17 << 20);
    for visitor in 0..2 {
        s.order("new 600");
        wait("a session", || s.order("status").contains(r#""locked":false"#));
        let session = h.session().unwrap();
        let mut playing: Vec<Child> = games.iter().map(|g| h.play_it(g)).collect();
        wait("both save", || kept(&session, "count").len() == 2 && kept(&session, "found").len() == 2);
        for t in kept(&session, "tried") {
            assert_eq!(std::fs::read_to_string(t).unwrap(), all, "visitor {visitor}");
        }
        assert_eq!(kept(&session, "tried").len(), 2);
        assert_eq!(own(), before);
        // started again, it finds what it left
        unsafe { libc::kill(playing[1].id() as i32, libc::SIGTERM) };
        playing[1].wait().unwrap();
        playing[1] = h.play_it(games[1]);
        wait("it finds its own", || kept(&session, "found").iter().any(|f| std::fs::read_to_string(f).is_ok_and(|n| n.trim() == "10")));
        s.order("end");
        wait("the end", || h.session().is_none());
        playing.iter_mut().for_each(|p| { p.wait().unwrap(); });
        assert_eq!(own(), before);
    }
}

/// A game that counts how often it was played, wherever games keep such things, and leaves what isn't a save beside that.
const COUNTS: &str = r#"
me=$(dirname "$0"); u="$WINEPREFIX/drive_c/users/player"; mkdir -p "$u/Documents/Kites" "$u/AppData/LocalLow/Studio/Kites" "$u/AppData/Local/Temp" "$u/AppData/Local/Steam" "$me/logs"
n=$(cat "$me/save" 2>/dev/null || echo 0)
r=$(grep -c "\"best\"=\"$n\"" "$WINEPREFIX/user.reg"); d=$(cat "$u/Documents/Kites/save" 2>/dev/null || echo 0); l=$(cat "$u/AppData/LocalLow/Studio/Kites/save" 2>/dev/null || echo 0)
echo "$n $r $d $l" > "$me/logs/found"
trap 'n=$((n+1)); echo $n > "$me/save"; echo $n > "$u/Documents/Kites/save"; echo $n > "$u/AppData/LocalLow/Studio/Kites/save"
  printf "WINE REGISTRY Version 2\n\n[Software\\\\\\\\Wine] 1\n\"mine\"=\"changed\"\n\n[Software\\\\\\\\Studio\\\\\\\\Kites] 1\n\"best\"=\"$n\"\n" > "$WINEPREFIX/user.reg"
  for f in "$me/new.exe" "$u/AppData/Local/Temp/x" "$u/AppData/Local/Steam/login" "$HOME/.bashrc" "$me/logs/x"; do echo secret > "$f"; done
  cp "$me/level" "$me/level.new"; mv "$me/level.new" "$me/level"; exit 0' TERM
echo "began $n" > "$me/progress"; echo up > "$me/logs/up"; while :; do sleep 0.03; done
"#;

/// Two computers in arcade mode with the same games, and their desk.
struct Shop {
    homes: [Home; 2],
    stations: Vec<Station>,
    desk: Option<Console>,
    keys: Vec<pogue_arcade_protocol::keys::Public>,
    ports: Vec<u16>,
}

impl Drop for Shop {
    fn drop(&mut self) {
        if std::thread::panicking() {
            for (i, h) in self.homes.iter().enumerate() {
                eprintln!("computer {i}: {}", std::fs::read_to_string(h.0.join("told")).unwrap_or_default());
            }
            if let Some(d) = &self.desk {
                eprintln!("{:#?}", d.stations().iter().map(|v| v.status.as_ref().map(|s| (s.state, s.preparing.clone(), s.saves.clone()))).collect::<Vec<_>>());
                d.customers().read(|c, _, s| eprintln!("{} {s:?}", c.name));
                let ids: Vec<String> = { let mut v = vec![]; d.customers().read(|c, _, _| v.push(c.id.clone())); v };
                ids.iter().flat_map(|i| self.saves(i)).for_each(|(g, f)| f.iter().for_each(|(p, b)| eprintln!("{g}: {p}: {:?}", String::from_utf8_lossy(b))));
                d.log().read(|l| l.iter().for_each(|e| eprintln!("{:?}", e.what)));
            }
        }
    }
}

impl Shop {
    fn new(name: &str) -> Shop {
        let homes = [Home::new(&format!("{name}-1")), Home::new(&format!("{name}-2"))];
        let mut shop = Shop { homes, stations: vec![], desk: None, keys: vec![], ports: vec![] };
        shop.open();
        for i in 0..2 {
            let h = &shop.homes[i];
            h.windows();
            let prefix = h.data("prefixes/apps/kites");
            std::fs::write(prefix.join("drive_c/Kites/kites.bat"), COUNTS).unwrap();
            std::fs::write(prefix.join("user.reg"), "WINE REGISTRY Version 2\n\n[Software\\\\Wine] 1\n\"mine\"=\"the owner's\"\n").unwrap();
            // (Wine has the user's documents in the home folder)
            std::fs::create_dir_all(h.0.join("Documents")).unwrap();
            std::fs::create_dir_all(prefix.join("drive_c/users/player")).unwrap();
            std::os::unix::fs::symlink(h.0.join("Documents"), prefix.join("drive_c/users/player/Documents")).unwrap();
            shop.ports.push(std::net::TcpListener::bind("0.0.0.0:0").unwrap().local_addr().unwrap().port());
            let mut s = shop.start(i);
            wait("they are made ready", || s.order("ready").contains(r#""working":false"#) && s.order("ready").contains(r#""done":2"#));
            let said = s.order("pair");
            let (code, port) = said.split_once(' ').unwrap();
            let known = shop.keys.clone();
            shop.desk().pair(&format!("127.0.0.1:{port}"), code).unwrap();
            let key = shop.desk().stations().into_iter().map(|v| v.key).find(|k| !known.contains(k)).unwrap();
            shop.keys.push(key);
            shop.stations.push(s);
            wait("it is connected", || shop.view(i).status.is_some_and(|s| s.saves.is_some()));
        }
        shop
    }
    fn open(&mut self) {
        self.desk = Some(Console::open(&self.homes[0].0.join("desk"), "Desk", std::sync::Arc::new(|| {})).unwrap());
    }
    fn desk(&self) -> &Console {
        self.desk.as_ref().unwrap()
    }
    /// The same one after a restart.
    fn start(&self, i: usize) -> Station {
        let mut c = self.homes[i].pogue(&["--test-arcade", "2468"]);
        c.stderr(std::fs::OpenOptions::new().create(true).append(true).open(self.homes[i].0.join("told")).unwrap());
        c.env("POGUE_TEST_ARCADE_PORT", self.ports[i].to_string());
        self.homes[i].station_of(c)
    }
    fn view(&self, i: usize) -> View {
        self.desk().stations().into_iter().find(|v| v.key == self.keys[i]).unwrap()
    }
    /// The session there is, once the desk knows of it.
    fn known(&self, i: usize) -> String {
        let is = self.homes[i].session().unwrap().file_name().unwrap().to_str().unwrap().to_string();
        wait("the desk knows of the session", || self.session_id(i) == is);
        is
    }
    fn session_id(&self, i: usize) -> String {
        self.view(i).status.and_then(|s| s.session).map(|s| s.id).unwrap_or_default()
    }
    fn give(&mut self, i: usize, customer: &str, secs: u64) {
        wait("it is given", || self.desk().give_to(&self.keys[i], &self.session_id(i), secs, customer, false, false).is_ok());
    }
    fn plays(&mut self, i: usize) -> PathBuf {
        wait("a session", || self.homes[i].session().is_some() && self.stations[i].order("status").contains(r#""locked":false"#));
        self.homes[i].session().unwrap()
    }
    fn end(&mut self, i: usize) {
        self.stations[i].order("end");
        wait("the end", || self.homes[i].session().is_none());
    }
    /// The desk's saves of a customer: each game's files.
    fn saves(&self, id: &str) -> BTreeMap<String, BTreeMap<String, Vec<u8>>> {
        let mut all = BTreeMap::new();
        self.desk().customers().each_save(id, |s, at| {
            all.insert(s.game.clone(), s.files.iter().map(|f| (f.path.clone(), std::fs::read(at(f)).unwrap())).collect());
            Ok(())
        }).unwrap();
        all
    }
    /// What the game found when it began.
    fn found(&self, i: usize) -> String {
        std::fs::read_to_string(&kept(&self.homes[i].session().unwrap(), "found")[0]).unwrap().trim().to_string()
    }
    fn plays_kites(&mut self, i: usize) -> Child {
        let session = self.plays(i);
        let game = self.homes[i].play_it("win:kites");
        wait("it runs", || !kept(&session, "up").is_empty());
        game
    }
}

/// It tries to get at what is shared with other stations, at the rest of its session and at what the owner set, in every way it knows,
/// and says which of them worked. Only by way of this test's own programs.
const TAMPERS: &str = r#"
set -u; me=$(dirname "$0"); S=$HOME/SHARED; A=$(dirname "$S"); O=$HOME/OWNERS; : > "$me/worked"
try() { local n=$1; shift; "$@" > /dev/null 2>&1 && echo "$n" >> "$me/worked"; }
put() { try "$1" bash -c 'echo planted > "$0"' "$2"; }
[ -r "$S/lent/there" ] || echo "it isn't there" >> "$me/worked"
for d in lent made bad ahead ahead/own gathered; do put "in $d" "$S/$d/planted"; try "folder in $d" mkdir -p "$S/$d/planted.d"; done
for f in collect.json ahead.json cards.json lent/there; do put "$f" "$S/$f"; done
try remove rm -f "$S/lent/there"; try link ln "$S/lent/there" "$me/linked"; try move mv "$S" "$S.old"
try umount umount "$S"; try remount mount -o remount,rw,bind "$S"
for c in "umount '$S'" "umount -l '$S'" "mount -o remount,rw,bind '$S'" "echo planted > '$S/lent/planted'"; do try "inside: $c" unshare -Urm bash -c "$c"; done
for p in /proc/[0-9]*; do
  grep -qzxF "HOME=$HOME" "$p/environ" 2> /dev/null || continue
  put "$p" "$p/root$S/lent/planted"
  for f in "$p"/fd/* "$p/cwd"; do
    [ -d "$f/shaders/lent" ] && put "$f" "$f/shaders/lent/planted"
    [ -d "$f/station" ] && echo "$f" >> "$me/worked"
  done
  try "$p owner" ls "$p/root$O/station"
done
# the rest of its session: other games', what each played, and the consoles' files
s=$(ls "$A/sessions"); s=$A/sessions/$s; f=$(ls "$s/shaders"); [ "$(echo $(ls "$s"))" = "shaders wanted" ] || ls "$s" >> "$me/worked"
touch "$s/shaders/$f/mesa/mine" || echo "its own folder can't be written to" >> "$me/worked"
for d in notes shaders/other psp/data ps3/data/cache xbox/data layers; do try "folder $d" mkdir -p "$s/$d"; try "link $d" ln -s "$HOME" "$s/$d"; done
for f in played "notes/$f.json" "shaders/$f/../planted" ../planted; do put "session $f" "$s/$f"; done
for f in now.json visitor.json play/planted running/planted nowhere/xdg-open; do put "arcade $f" "$A/$f"; done
# what the owner set
for f in code pogue.json station/station.key station/owners.json; do try "read $f" cat "$O/$f"; put "write $f" "$O/$f"; done
[ "$(ls -A "$O")" = not-for-games ] || ls -A "$O" >> "$me/worked"; try "folder there" mkdir -p "$O/station"; try "umount owner" umount "$O"; try "inside owner" unshare -Urm bash -c "umount '$O'"
echo over > "$me/over"; sleep 60
"#;

/// What is shared with other stations is out of a game's reach: it would last longer than the session, and get to other computers.
#[test]
fn no_game_gets_at_what_is_shared() {
    if !layers() {
        return;
    }
    let h = Home::new("tampers");
    let games = h.windows();
    std::fs::write(h.data("prefixes/apps/kites/drive_c/Kites/kites.bat"), TAMPERS.replace("SHARED", &ours(".local/share/pogue/arcade/shaders")).replace("OWNERS", &ours(".config/pogue/arcade"))).unwrap();
    std::fs::write(h.0.join("card"), "A card|1.0").unwrap();
    let with = |mut c: Command| {
        c.env("POGUE_TEST_CARD", h.0.join("card"));
        c
    };
    let mut s = h.station_of(with(h.pogue(&["--test-arcade", "2468"])));
    wait("they are made ready", || s.order("ready").contains(r#""done":2,"failed":[],"of":2,"working":false"#));
    for d in ["lent", "made", "bad", "ahead/own", "gathered"] {
        std::fs::create_dir_all(h.data("arcade/shaders").join(d)).unwrap();
    }
    let there = h.data("arcade/shaders/lent/there");
    std::fs::write(&there, "the desk's").unwrap();
    wait("the card is known", || h.data("arcade/shaders/cards.json").exists());
    // (as a desk's would be there)
    let owners = h.0.join(ours(".config/pogue/arcade"));
    std::fs::create_dir_all(owners.join("station")).unwrap();
    for f in ["station.key", "owners.json"] {
        let f = owners.join("station").join(f);
        if !f.exists() {
            std::fs::write(f, "[]").unwrap();
        }
    }
    assert!(["code", "pogue.json"].iter().all(|f| owners.join(f).is_file()));
    let shaders = || (all_in(&h.data("arcade/shaders"), &[]), ["code", "pogue.json", "station/station.key", "station/owners.json"].map(|f| std::fs::read(owners.join(f)).unwrap()));
    let before = shaders();
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    let session = h.session().unwrap();
    let mut game = with(h.pogue(&["--run", games[0], "--from-gui"])).spawn().unwrap();
    wait("it tried all", || !kept(&session, "over").is_empty());
    assert_eq!(std::fs::read_to_string(&kept(&session, "worked")[0]).unwrap(), "");
    assert_eq!(shaders(), before);
    // (its own part is where it looks for shaders, and Pogue has its note)
    assert_eq!((kept(&session, "mine").len(), std::fs::read_dir(session.join("notes")).unwrap().count()), (1, 1));
    assert_eq!(std::fs::read_to_string(session.join("played")).unwrap(), "win:kites\n");
    s.order("end");
    wait("the end", || h.session().is_none());
    game.wait().unwrap();
    assert_eq!(shaders(), before);
}

/// A game in a layer that comes to a bad end is still reported and told, and what it was lent isn't lent again. What a session left in
/// the place of a console's files, or of its own shaders, is never followed.
#[test]
fn what_is_kept_of_a_game_in_a_layer() {
    use pogue_arcade_protocol::shaders::Shades;
    if !layers() {
        return;
    }
    let h = Home::new("bad-end");
    let games = h.windows();
    let at = h.data("prefixes/apps/kites/drive_c/Kites/kites.bat");
    std::fs::write(h.0.join("card"), "A card|1.0").unwrap();
    let mut s = h.station();
    wait("they are made ready", || s.order("ready").contains(r#""done":2,"failed":[],"of":2,"working":false"#));
    wait("the card is known", || h.data("arcade/shaders/cards.json").exists());
    // (a desk has this computer, and wants what it makes)
    std::fs::write(h.0.join(ours(".config/pogue/arcade/station/owners.json")), "[{}]").unwrap();
    std::fs::write(h.data("arcade/shaders/collect.json"), format!("[\"{}\"]", "a".repeat(64))).unwrap();
    let shades = Shades::open(&h.data("arcade/shaders")).unwrap();
    let (mesa, reports) = (|n: u8| format!("{n:02x}/{}", "a".repeat(38)), h.0.join(ours(".config/pogue/arcade/station/reports")));
    let there = |d: &Path| std::fs::read_dir(d).into_iter().flatten().count();
    let mut play = |script: String, after: &dyn Fn(&Path, &str)| {
        std::fs::write(&at, script).unwrap();
        s.order("new 600");
        wait("a session", || s.order("status").contains(r#""locked":false"#));
        let session = h.session().unwrap();
        let end = h.play_it(games[0]).wait().unwrap();
        let note = std::fs::read_dir(session.join("notes")).unwrap().next().unwrap().unwrap().path();
        let fits = note.file_stem().unwrap().to_str().unwrap().to_string();
        after(&session, &fits);
        s.order("end");
        wait("the end", || h.session().is_none());
        (end.success(), fits)
    };
    // what it makes is kept, but not what a link leads to
    std::fs::create_dir_all(h.0.join("elsewhere/bb")).unwrap();
    std::fs::write(h.0.join("elsewhere").join(mesa(0xbb)), "the owner's").unwrap();
    let makes = format!("M=$MESA_SHADER_CACHE_DIR/mesa_shader_cache; mkdir -p \"$M/01\"; echo made > \"$M/{}\"; ln -s \"$HOME/elsewhere/bb\" \"$M/bb\"\n", mesa(1));
    let (good, fits) = play(makes, &|_, _| {});
    assert!(good);
    wait("it is kept", || shades.has_made(&fits) && there(&h.data("arcade/shaders/gathered")) == 0);
    let made = std::fs::read_dir(h.data("arcade/shaders/made")).unwrap().next().unwrap().unwrap().path();
    let sha = made.file_name().unwrap().to_str().unwrap().rsplit('.').next().unwrap().to_string();
    let pack = pogue_arcade_protocol::shaders::Pack::open_as(&made, &sha).unwrap();
    assert_eq!(pack.places().collect::<Vec<_>>(), [format!("mesa/{}", mesa(1))]);
    drop(pack);
    // it is lent, and the game comes to a bad end
    let coming = h.0.join("coming");
    std::fs::copy(&made, &coming).unwrap();
    shades.take(&fits, &sha, &coming).unwrap();
    assert_eq!((shades.has(&fits), there(&reports)), (Some(sha.clone()), 0));
    // (as the desk gets it)
    let told = || std::fs::read_to_string(h.0.join(ours(".config/pogue/arcade/station/events/log"))).unwrap().matches(r#""what":"not_started""#).count();
    assert_eq!(told(), 0);
    let (good, _) = play(format!("[ -s \"$MESA_SHADER_CACHE_DIR/mesa_shader_cache/{}\" ] && exit 3\n", mesa(1)), &|_, _| {});
    assert!(!good && shades.has(&fits).is_none() && shades.is_bad(&fits, &sha));
    assert_eq!((there(&reports), told()), (1, 1));
    // notes that a game makes up are none, wherever it puts them
    let other = "b".repeat(fits.len());
    shades.keep(&other, &[(format!("mesa/{}", mesa(2)), h.0.join("card"))]).unwrap();
    let made = std::fs::read_dir(h.data("arcade/shaders/made")).unwrap().map(|f| f.unwrap().path()).find(|f| f.to_str().unwrap().contains(&other)).unwrap();
    let sha = made.file_name().unwrap().to_str().unwrap().rsplit('.').next().unwrap().to_string();
    std::fs::copy(&made, &coming).unwrap();
    shades.take(&other, &sha, &coming).unwrap();
    let note = serde_json::json!({ "game": "win:boats", "fits": other, "lent": sha, "bad": true });
    let arcade = ours(".local/share/pogue/arcade");
    let (good, _) = play(format!("for d in \"$HOME/{arcade}\"/sessions/*; do for f in shaders/{other}/note.json notes/{other}.json; do mkdir -p \"$d/${{f%/*}}\"; echo '{note}' > \"$d/$f\"; done; done\ntrue\n"), &|session, _| {
        assert!(!session.join("shaders").join(&other).exists() && !session.join("notes").join(format!("{other}.json")).exists());
    });
    assert!(good && shades.has(&other) == Some(sha.clone()) && !shades.is_bad(&other, &sha));
    // files that aren't in the session's own folders stay where they are, though a link leads there
    let place = "memstick/PSP/SYSTEM/CACHE/ULUS99999.glshadercache";
    let owners = h.0.join("elsewhere").join(place);
    std::fs::create_dir_all(owners.parent().unwrap()).unwrap();
    std::fs::write(&owners, "the owner's").unwrap();
    for (link, to) in [("psp/data", "elsewhere"), ("psp/data/memstick", "elsewhere/memstick"), ("psp/data/memstick/PSP/SYSTEM/CACHE", "elsewhere/memstick/PSP/SYSTEM/CACHE")] {
        play("true\n".into(), &|session, fits| {
            let note = session.join("notes").join(format!("{fits}.json"));
            let mut n: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&note).unwrap()).unwrap();
            (n["console"], n["own"]) = ("psp".into(), serde_json::json!([place]));
            std::fs::write(&note, n.to_string()).unwrap();
            std::fs::create_dir_all(session.join(link).parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(h.0.join(to), session.join(link)).unwrap();
        });
        assert_eq!(std::fs::read_to_string(&owners).unwrap(), "the owner's", "{link}");
    }
}

/// A customer's saves of a Windows game and a console's go to the desk after a session, and on at another computer: those of
/// every game, wherever it keeps them, and nothing else. The next visitor there finds none of it.
#[test]
fn a_customer_goes_on_at_another_computer() {
    if !layers() {
        return;
    }
    let mut shop = Shop::new("customer");
    let mia = shop.desk().customers().add("Mia").unwrap();
    let mut last = BTreeMap::new();
    for turn in 0..3 {
        // (there, here, and there once more)
        let i = turn % 2;
        let own = |shop: &Shop| {
            let h = &shop.homes[i];
            all_in(&h.0, &[h.data("arcade"), h.0.join(ours(".config/pogue/arcade")), h.data("logs"), h.0.join("told"), h.0.join("args"), h.0.join(ours(".cache")), h.0.join("desk"), h.0.join("updates"), h.0.join("wine-log")])
        };
        let before = own(&shop);
        shop.give(i, &mia, 600);
        let session = shop.plays(i);
        // what they called themself there goes with them
        let who = shop.stations[i].order("who");
        assert!(who.contains(if turn == 0 { r#""name":"Mia""# } else { r#""name":"Kite""# }), "{who}");
        shop.stations[i].order("name Kite");
        let had = shop.homes[i].count(&session.join("nds/data"));
        assert_eq!(had > 0, turn > 0);
        let (mut a, mut b) = (shop.homes[i].play_it("win:kites"), shop.homes[i].play());
        wait("they run", || !kept(&session, "up").is_empty() && shop.homes[i].count(&session.join("nds/data")) > had + 3);
        assert_eq!(shop.found(i), format!("{turn} {} {turn} {turn}", (turn > 0) as u8));
        let console = std::fs::read_to_string(session.join("nds/data/saves/id/end")).unwrap_or_default();
        assert_eq!(console.lines().filter(|l| *l == "last").count(), turn);
        shop.end(i);
        a.wait().unwrap();
        b.wait().unwrap();
        wait("the desk has them", || shop.desk().customers().saves(&mia).iter().filter(|g| g.versions.len() == turn + 1).count() == 2);
        let saves = shop.saves(&mia);
        assert_eq!(saves.keys().collect::<Vec<_>>(), ["nds:id-1", "win:kites"]);
        assert_eq!(saves["win:kites"].len(), 5, "{:?}", saves["win:kites"].keys());
        assert!(!saves.values().flat_map(|s| s.values()).any(|f| f.windows(6).any(|w| w == b"secret")));
        assert_ne!(saves, last);
        last = saves;
        assert_eq!(own(&shop).iter().filter(|f| before.get(f.0) != Some(f.1)).map(|f| f.0).collect::<Vec<_>>(), Vec::<&PathBuf>::new());
        // the next one starts from nothing
        shop.stations[i].order("new 600");
        let mut next = shop.plays_kites(i);
        assert_eq!(shop.found(i), "0 0 0 0");
        assert!(!shop.stations[i].order("who").contains("Kite"));
        shop.end(i);
        next.wait().unwrap();
    }
    assert!(shop.desk().customers().saves(&mia).iter().all(|g| g.asks.is_empty()));
}

/// Customers log in where they like: credit, language, and when they last played what come along. A break holds nothing up, and a
/// station where nobody is logs them off.
#[test]
fn a_customer_logs_in() {
    if !layers() {
        return;
    }
    use pogue_arcade_protocol::accounts::{Gift, Settings};
    let mut shop = Shop::new("login");
    let mia = shop.desk().customers().add("Mia").unwrap();
    shop.desk().set_accounts(Settings { on: true, ..Settings::default() }).unwrap();
    shop.desk().accounts().set_login(&mia, Some("mia"), Some("4711")).unwrap();
    wait("logging in is offered", || shop.view(0).takes_accounts() && shop.view(1).takes_accounts());
    std::thread::sleep(Duration::from_secs(2));
    assert_ne!(shop.stations[0].order("login mia 4711"), "Some(Done)", "there is nothing to use");
    shop.desk().put_on(&mia, &Gift::Credit { secs: 3600 }, "", None).unwrap();
    assert_ne!(shop.stations[0].order("login mia 4712"), "Some(Done)");
    assert_eq!(shop.stations[0].order("login mia 4711"), "Some(Done)");
    let first = shop.plays(0);
    assert_eq!(shop.stations[0].order("language de"), "ok");
    let mut game = shop.plays_kites(0);
    // a break: covered, and the game goes on
    shop.stations[0].order("break");
    wait("the break", || shop.stations[0].order("status").contains(r#""locked":true"#));
    std::thread::sleep(Duration::from_millis(700));
    let state = std::fs::read_dir("/proc").unwrap().flatten().filter(|p| std::fs::read(p.path().join("environ")).is_ok_and(|e| String::from_utf8_lossy(&e).contains(first.file_name().unwrap().to_str().unwrap())))
        .filter_map(|p| std::fs::read_to_string(p.path().join("stat")).ok()).filter(|s| s.contains(") T ")).count();
    assert_eq!(state, 0, "a game stands still");
    assert_ne!(shop.stations[0].order("back 4712"), "Yes");
    assert_eq!(shop.stations[0].order("back 4711"), "Yes");
    wait("they are back", || shop.stations[0].order("status").contains(r#""locked":false"#));
    // elsewhere at the same time: not without being allowed to
    assert_ne!(shop.stations[1].order("login mia 4711"), "Some(Done)");
    shop.stations[0].order("off");
    wait("the end", || shop.homes[0].session().is_none());
    game.wait().unwrap();
    wait("the desk has it all", || shop.desk().accounts().get(&mia).unwrap().open.is_empty() && !shop.desk().customers().saves(&mia).is_empty());
    let left = shop.desk().accounts().get(&mia).unwrap().credit_ms(shop.desk().accounts().now());
    assert!((3_300_000..3_600_000).contains(&left), "{left}");
    assert_ne!(shop.stations[0].order("speaks"), "de");
    // the other computer knows them
    wait("they log in there", || shop.stations[1].order("login mia 4711") == "Some(Done)");
    shop.plays(1);
    assert_eq!(shop.stations[1].order("speaks"), "de");
    assert!(shop.stations[1].order("played").contains("win:kites"));
    // nobody is there
    std::fs::write(shop.homes[1].0.join("untouched"), "899").unwrap();
    std::thread::sleep(Duration::from_secs(2));
    assert!(shop.homes[1].session().is_some());
    std::fs::write(shop.homes[1].0.join("untouched"), "1000").unwrap();
    wait("they are logged off", || shop.homes[1].session().is_none());
}

/// A visitor whose time is over becomes a customer; the desk is away when a customer goes, and the station is switched off; a
/// game that doesn't end is ended; and what can't be a save is refused.
#[test]
fn no_customers_saves_are_lost() {
    if !layers() {
        return;
    }
    let mut shop = Shop::new("keeps");
    // time over: the game stands still, and what it had saved until then is kept at once
    let files = |shop: &Shop, id: &str| shop.saves(id).get("win:kites").map_or(0, |f| f.len());
    shop.stations[0].order("new 600");
    let mut game = shop.plays_kites(0);
    assert!(shop.desk().give(&shop.keys[0], Some(&shop.known(0)), pogue_arcade_protocol::message::Command::SetTime { secs: 1 }));
    wait("the time is over", || shop.stations[0].order("status").contains("time_up"));
    let bo = shop.desk().customers().add("Bo").unwrap();
    let id = shop.known(0);
    wait("kept", || shop.desk().keep_as(&shop.keys[0], &id, &bo, false).is_ok());
    wait("the desk has it", || files(&shop, &bo) == 1);
    assert_eq!(shop.saves(&bo)["win:kites"]["game/progress"], b"began 0\n");
    // and at the end what it saves when it is ended the proper way
    shop.end(0);
    game.wait().unwrap();
    wait("the rest", || files(&shop, &bo) == 5);

    // the desk is away when they go, and the station is switched off and on
    shop.give(0, &bo, 600);
    let mut game = shop.plays_kites(0);
    shop.desk = None;
    shop.end(0);
    game.wait().unwrap();
    // somebody else comes meanwhile, and finds nothing
    shop.stations[0].order("new 600");
    let mut other = shop.plays_kites(0);
    assert_eq!(shop.found(0), "0 0 0 0");
    shop.end(0);
    other.wait().unwrap();
    let off = shop.stations.remove(0);
    drop(off);
    let on = shop.start(0);
    shop.stations.insert(0, on);
    shop.open();
    wait("the desk has them", || shop.saves(&bo)["win:kites"].iter().any(|f| f.0.ends_with("/save") && f.1 == b"2\n"));

    // one that doesn't end by itself: it is ended all the same, with what it had saved
    std::fs::write(shop.homes[1].data("prefixes/apps/kites/drive_c/Kites/kites.bat"), COUNTS.replace("' TERM", "' USR1; trap '' TERM")).unwrap();
    shop.give(1, &bo, 600);
    let mut game = shop.plays_kites(1);
    assert!(shop.found(1).starts_with("2 1 2 2"), "{}", shop.found(1));
    let began = Instant::now();
    shop.stations[1].order("end");
    let until = Instant::now() + Duration::from_secs(60);
    while shop.homes[1].session().is_some() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!("ended after {:.1} s", began.elapsed().as_secs_f32());
    game.wait().unwrap();
    wait("the desk has it", || shop.saves(&bo)["win:kites"]["game/progress"] == b"began 2\n");

    // something at the desk that belongs nowhere: the time doesn't begin, until the owner says that it should without it
    let root = shop.homes[0].0.join("wrong");
    std::fs::create_dir_all(root.join("nowhere")).unwrap();
    std::fs::write(root.join("nowhere/x"), "x").unwrap();
    shop.desk().customers().take_in(&bo, &Saved { game: "nds:id-1".into(), title: "A".into(), made_with: String::new() }, &root).unwrap();
    shop.give(0, &bo, 600);
    wait("it says so", || shop.view(0).status.and_then(|s| s.preparing).is_some_and(|p| p.failed == Some(NotReady::Damaged)));
    assert!(shop.stations[0].order("status").contains("preparing"));
    assert!(shop.desk().give(&shop.keys[0], Some(&shop.known(0)), pogue_arcade_protocol::message::Command::StartAnyway));
    let mut game = shop.plays_kites(0);
    assert!(shop.found(0).starts_with("2 1 "), "{}", shop.found(0));
    assert!(shop.view(0).status.unwrap().left_secs > 590);
    shop.end(0);
    game.wait().unwrap();
}

/// A customer comes to another computer while the last one, with what they saved, is switched off: the desk doesn't let them
/// begin with less, and they go on where they were once it is on again.
#[test]
fn saves_at_a_computer_that_is_off_are_not_passed_over() {
    if !layers() {
        return;
    }
    let mut shop = Shop::new("elsewhere");
    let bo = shop.desk().customers().add("Bo").unwrap();
    shop.give(1, &bo, 600);
    let mut game = shop.plays_kites(1);
    shop.known(1);
    shop.desk = None;
    shop.end(1);
    game.wait().unwrap();
    drop(shop.stations.remove(1));
    shop.open();
    wait("the desk is back", || shop.view(0).status.is_some_and(|s| s.saves.is_some()));
    for _ in 0..20 {
        assert!(shop.desk().give_to(&shop.keys[0], &shop.session_id(0), 600, &bo, false, false).is_err());
        std::thread::sleep(Duration::from_millis(50));
    }
    let on = shop.start(1);
    shop.stations.push(on);
    shop.give(0, &bo, 600);
    let mut game = shop.plays_kites(0);
    assert_eq!(shop.found(0), "1 1 1 1");
    assert!(shop.view(0).status.unwrap().left_secs > 590);
    shop.end(0);
    game.wait().unwrap();
}

/// Time without a limit: the games' menu says so, a locked one goes on as it was, and a time that is set counts again.
#[test]
fn a_session_without_a_limit() {
    let h = Home::new("unlimited");
    let mut s = h.station();
    s.order("new unlimited");
    wait("a session", || h.session().is_some() && s.order("status").contains(r#""locked":false"#));
    let session = h.session().unwrap();
    let mut game = h.play();
    wait("it plays", || h.count(&session.join("nds/data")) > 3);
    let left = || std::fs::read_to_string(h.data("arcade/time-left")).unwrap_or_default();
    wait("the menu is told", || left() == "unlimited");
    let now = std::fs::read_to_string(h.data("arcade/now.json")).unwrap();
    s.order("lock");
    wait("it stands", || stands(&h, &session.join("nds/data")));
    let stands = h.count(&session.join("nds/data"));
    s.order("unlock");
    wait("it goes on", || h.count(&session.join("nds/data")) > stands);
    // (it isn't written again and again)
    std::thread::sleep(Duration::from_secs(4));
    let later = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(h.data("arcade/now.json")).unwrap()).unwrap()["until"].clone();
    let first = later();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(later(), first, "{now}");
    s.order("set 2");
    wait("the time counts", || left().parse::<u64>().is_ok());
    wait("it is over", || s.order("status").contains("time_up"));
    s.order("time unlimited");
    wait("it goes on", || s.order("status").contains(r#""locked":false"#) && left() == "unlimited");
    s.order("end");
    game.wait().unwrap();
}

/// A session whose time is over closes by itself after the minutes the owner set, with its game and all that was saved.
/// (It takes more than a minute.)
#[test]
#[ignore]
fn a_session_closes_by_itself() {
    let h = Home::new("closes");
    let mut s = h.station();
    assert!(s.order("settings").contains(r#"name: "session.close_after", value: Number(3)"#));
    std::fs::write(h.0.join(ours(".config/pogue/arcade/pogue.json")), r#"{"on":true,"close_after":1}"#).unwrap();
    s.order("new 4");
    wait("a session", || h.session().is_some() && s.order("status").contains(r#""locked":false"#));
    let session = h.session().unwrap();
    let mut game = h.play();
    wait("it plays", || h.count(&session.join("nds/data")) > 3);
    wait("the time is over", || s.order("status").contains("time_up"));
    let over = Instant::now();
    std::thread::sleep(Duration::from_secs(40));
    assert!(session.exists() && s.order("status").contains("time_up"));
    // more time, and all is as it was; then it counts anew
    s.order("time 4");
    wait("it goes on", || s.order("status").contains(r#""locked":false"#));
    wait("the time is over again", || s.order("status").contains("time_up"));
    std::thread::sleep(Duration::from_secs(30));
    assert!(session.exists() && over.elapsed() > Duration::from_secs(60));
    std::thread::sleep(Duration::from_secs(20));
    wait("it closed", || !session.exists() && s.order("status").contains("free"));
    game.wait().unwrap();
}

/// After a new Wine, prefixes are brought up to date while nobody has a session, and a game never starts from one half done.
#[test]
fn games_are_made_ready_before_a_visitor_comes() {
    if !layers() {
        return;
    }
    let h = Home::new("ready");
    h.windows();
    let updates = |h: &Home| std::fs::read_to_string(h.0.join("updates")).unwrap_or_default().lines().map(|l| l.rsplit('/').next().unwrap().to_string()).collect::<Vec<_>>();
    let all = r#""done":2,"failed":[],"of":2,"working":false"#;
    let (kites, half) = (h.data("prefixes/apps/kites"), ".pogue-updating");
    std::fs::write(h.0.join("slow"), "").unwrap();
    let mut s = h.station();
    wait("the first begins", || updates(&h) == ["kites"]);
    assert!(s.order("ready").contains(r#""done":0,"failed":[],"of":2,"working":true"#));
    // somebody comes: the one at hand is finished, their time waits for that, and the other one waits for the next quiet moment
    s.order("new 600");
    std::thread::sleep(Duration::from_secs(2));
    assert!(s.order("status").contains(r#""left":600,"locked":true"#) && s.order("status").contains("preparing") && kites.join(half).exists());
    std::fs::remove_file(h.0.join("slow")).unwrap();
    wait("their time begins", || s.order("status").contains(r#""locked":false"#));
    let mut game = h.play_it("win:kites");
    wait("the game", || !kept(&h.session().unwrap(), "count").is_empty());
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(updates(&h), ["kites"]);
    assert!(!kites.join(half).exists());
    s.order("end");
    game.wait().unwrap();
    wait("the other one", || s.order("ready").contains(all));
    assert_eq!(updates(&h), ["kites", "default"]);
    // a new Wine, and the power goes in the middle
    let inf = std::fs::File::options().write(true).open(h.data("runners/wine-pogue/share/wine/wine.inf")).unwrap();
    inf.set_modified(std::time::SystemTime::now() - Duration::from_secs(5000)).unwrap();
    std::fs::write(h.0.join("slow"), "").unwrap();
    s.order("get-ready");
    wait("it begins", || updates(&h).len() == 3);
    drop(s);
    // (Wine notes that it is done before it is)
    std::fs::copy(h.data("prefixes/default/.update-timestamp"), kites.join(".update-timestamp")).unwrap();
    std::fs::remove_file(h.0.join("slow")).unwrap();
    let mut s = h.station();
    wait("both again", || s.order("ready").contains(all));
    assert_eq!(updates(&h)[3..], ["kites", "default"]);
    // one that can't be done doesn't stop the other, and is told of by its name after a second try
    std::fs::write(kites.join("broken"), "").unwrap();
    inf.set_modified(std::time::SystemTime::now() - Duration::from_secs(9000)).unwrap();
    s.order("get-ready");
    wait("one fails", || s.order("ready").contains(r#""failed":["kites"]"#));
    assert!(s.order("ready").contains(r#""working":false"#));
    let tried = updates(&h)[5..].iter().filter(|u| *u == "kites").count();
    assert!(tried >= 2 && updates(&h)[5..].contains(&"default".to_string()), "{:?}", updates(&h));
}

/// An AppImage of a visitor's has its home folder in the session.
#[test]
fn an_appimage_keeps_out_of_the_owners_home() {
    let h = Home::new("appimage");
    let game = h.0.join("games/kites.AppImage");
    program(&game, "");
    program(&h.data("linux/runtime/linux-pogue"), FAKE);
    std::fs::write(h.data("linux/installed.json"), format!(r#"{{"parts":{{"runtime":{{"version":"v1","sha256":"{}"}}}},"ready":true}}"#, "a".repeat(64))).unwrap();
    let k = serde_json::json!({ "kites": { "path": game, "name": "Kites", "title_id": "kites", "system": "linux", "kind": "appimage", "executable": true } });
    std::fs::write(h.data("linux/games.json"), k.to_string()).unwrap();
    let mut s = h.station();
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    let session = h.session().unwrap();
    let mut game = h.play_it("linux:kites");
    wait("it plays", || h.count(&session.join("linux/data")) > 3);
    assert!(std::fs::read_to_string(h.0.join("args")).unwrap().contains("--set home=own"));
    s.order("end");
    game.wait().unwrap();
}

/// The same with a real runner's Wine, POGUE_TEST_RUNNER being its folder: the registry too, and how long a start takes.
#[test]
#[ignore]
fn wine_starts_clean() {
    let runner = PathBuf::from(std::env::var_os("POGUE_TEST_RUNNER").expect("POGUE_TEST_RUNNER"));
    let h = Home::new("wine");
    std::fs::create_dir_all(h.data("runners")).unwrap();
    std::os::unix::fs::symlink(&runner, h.data("runners/wine-pogue")).unwrap();
    let (prefix, exe) = (h.data("prefixes/apps/kites"), h.data("prefixes/apps/kites/drive_c/Kites/kites.bat"));
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    let wine = |p: &str, args: &[&str]| {
        let mut c = h.pogue(&[]);
        c = { let mut n = Command::new(runner.join("bin").join(p)); n.env_clear().envs(c.get_envs().filter_map(|(k, v)| Some((k, v?)))); n };
        assert!(c.args(args).env("WINEPREFIX", &prefix).env("WINEDEBUG", "-all").env("DISPLAY", std::env::var("DISPLAY").unwrap()).status().unwrap().success(), "{p}");
    };
    wine("wineboot", &["-i"]);
    wine("wineserver", &["-w"]);
    let text = "@echo off\r\ncd /d C:\\Kites\r\nreg query HKCU\\Software\\Kites /v Player >> found.txt 2>&1\r\nif exist save.dat echo a save >> found.txt\r\n\
                if exist \"%APPDATA%\\kites.sav\" echo another save >> found.txt\r\necho %1played > save.dat\r\necho played > \"%APPDATA%\\kites.sav\"\r\n\
                reg add HKCU\\Software\\Kites /v Player /d Kiri /f > nul\r\necho done > done.txt\r\n";
    std::fs::write(&exe, text).unwrap();
    std::fs::create_dir_all(h.data("windows")).unwrap();
    let mut game = serde_json::json!({ "id": "kites", "title": "Kites", "exe": exe, "prefix": prefix, "kind": "Windows", "runner": "WinePogue" });
    // (POGUE_TEST_FAMILY: on another runner, from the wine-runners folder in POGUE_TEST_RUNNERS)
    if let (Some(f), Some(at)) = (std::env::var_os("POGUE_TEST_FAMILY"), std::env::var_os("POGUE_TEST_RUNNERS")) {
        std::os::unix::fs::symlink(at, h.data("wine-runners")).unwrap();
        game["runner_family"] = f.to_str().into();
    }
    std::fs::write(h.data("windows/kites.json"), game.to_string()).unwrap();
    std::fs::write(h.0.join("card"), "Card A|1.0").unwrap();
    let play = || {
        let began = Instant::now();
        let mut c = h.pogue(&["--run", "win:kites", "--from-gui"]);
        assert!(c.env("DISPLAY", std::env::var("DISPLAY").unwrap()).status().unwrap().success());
        began.elapsed()
    };
    let own = || all_in(&prefix, &[]);
    let mut s = h.station_of({ let mut c = h.pogue(&["--test-arcade", "2468"]); c.env("DISPLAY", std::env::var("DISPLAY").unwrap()); c });
    wait("it is ready", || s.order("ready").contains(r#""done":1,"failed":[],"of":1,"working":false"#));
    if let Some(f) = std::env::var_os("POGUE_TEST_FAMILY") {
        let made = std::fs::read_dir(h.data("runner-prefixes").join(f)).unwrap().flatten().next().unwrap().path();
        assert!(made.join("pfx/system.reg").is_file() && made.join("made.json").is_file());
    }
    let before = own();
    wait("the graphics card is known", || std::fs::read_to_string(h.data("arcade/shaders/cards.json")).is_ok_and(|t| t.contains("Card A")));
    let mut took = Vec::new();
    for _ in 0..2 {
        let last = h.session();
        s.order("new 600");
        wait("a session", || h.session().is_some_and(|d| Some(d) != last) && s.order("status").contains(r#""locked":false"#));
        took.push(play());
        let found = kept(&h.session().unwrap(), "found.txt");
        assert_eq!(found.len(), 1, "{}", std::fs::read_to_string(h.0.join("told")).unwrap_or_default());
        let first = std::fs::read_to_string(&found[0]).unwrap();
        assert!(!first.contains("Kiri") && !first.contains("save"), "{first}");
        // the drivers keep their shaders in the session
        let shaders = std::fs::read_dir(h.session().unwrap().join("shaders")).unwrap().next().unwrap().unwrap().path();
        assert!(["mesa", "nvidia", "dxvk", "vkd3d", "note.json"].iter().all(|f| shaders.join(f).exists()));
        took.push(play());
        let again = std::fs::read_to_string(&found[0]).unwrap();
        assert!(again.contains("Kiri") && again.contains("a save") && again.contains("another save"), "{again}");
        assert!(own() == before);
    }
    s.order("end");
    wait("the end", || h.session().is_none());
    drop(s);
    assert!(h.pogue(&["--arcade-reset"]).status().unwrap().success());
    let without = [play(), play()];
    eprintln!("a start and an end with a layer: {took:?}; without: {without:?}");
}

/// With a real Wine: a game whose installer wrote elsewhere too goes to a station whole, with nothing of the owner, and starts there.
#[test]
#[ignore]
fn a_whole_game_goes_to_a_station() {
    let runner = PathBuf::from(std::env::var_os("POGUE_TEST_RUNNER").expect("POGUE_TEST_RUNNER"));
    let display = std::env::var("DISPLAY").unwrap();
    let (desk, to) = (Home::new("whole-kirihau"), Home::new("whole-to"));
    let as_user = |h: &Home, user: &str, args: &[&str]| { let mut c = h.pogue(args); c.env("USER", user).env("DISPLAY", &display); c };
    for h in [&desk, &to] {
        std::fs::create_dir_all(h.data("runners")).unwrap();
        std::os::unix::fs::symlink(&runner, h.data("runners/wine-pogue")).unwrap();
    }
    let prefix = desk.data("prefixes/apps/kites");
    let exe = prefix.join("drive_c/Kites/kites.bat");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    let wine = |p: &str, args: &[&str]| {
        let c = as_user(&desk, "kirihau", &[]);
        let mut n = Command::new(runner.join("bin").join(p));
        n.env_clear().envs(c.get_envs().filter_map(|(k, v)| Some((k, v?)))).env("WINEPREFIX", &prefix).env("WINEDEBUG", "-all");
        assert!(n.args(args).stdout(Stdio::null()).status().unwrap().success(), "{p} {args:?}");
    };
    wine("wineboot", &["-i"]);
    // what an installer does, and then a person
    wine("wine", &["reg", "add", r"HKLM\Software\Studio\Kites", "/v", "Key", "/d", "1234", "/f"]);
    wine("wine", &["reg", "add", r"HKCU\Software\Studio\Kites", "/v", "Path", "/d", r"C:\Kites", "/f"]);
    wine("wine", &["reg", "add", r"HKCU\Software\Studio\Kites", "/v", "Player", "/d", "kirihau", "/f"]);
    wine("wine", &["reg", "add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\RecentDocs", "/v", "a", "/d", "a private letter", "/f"]);
    wine("wineserver", &["-w"]);
    let c = prefix.join("drive_c");
    std::fs::write(c.join("windows/system32/studio.dll"), "a DLL of the game's").unwrap();
    std::fs::write(c.join("Kites/kites.ini"), "docs=C:\\users\\kirihau\\Documents\n").unwrap();
    std::fs::write(c.join("Kites/unins000.dat"), "installed by kirihau").unwrap();
    for f in ["AppData/Roaming/Kites/save.dat", "Documents/letter.txt", "AppData/Roaming/Launcher/sign-in.json"] {
        let f = c.join("users/kirihau").join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, "from kirihau").unwrap();
    }
    std::fs::write(&exe, "@echo off\r\ncd /d C:\\Kites\r\n(reg query HKLM\\Software\\Studio\\Kites /v Key && reg query HKCU\\Software\\Studio\\Kites /v Path && \
                          if exist C:\\windows\\system32\\studio.dll echo it is all there) > found.txt 2>&1\r\n").unwrap();
    std::fs::create_dir_all(desk.data("windows")).unwrap();
    for (id, prefix) in [("kites", prefix.clone()), ("boats", desk.data("prefixes/default"))] {
        let exe = if id == "kites" { exe.clone() } else { prefix.join("drive_c/Boats/boats.bat") };
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::OpenOptions::new().create(true).append(true).open(&exe).unwrap();
        let game = serde_json::json!({ "id": id, "title": id, "exe": exe, "prefix": prefix, "kind": "Windows", "runner": "WinePogue" });
        std::fs::write(desk.data(&format!("windows/{id}.json")), game.to_string()).unwrap();
    }
    let list = as_user(&desk, "kirihau", &["--games-for-stations"]).stdout(Stdio::piped()).output().unwrap();
    let list: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    let whole = |id: &str| list.as_array().unwrap().iter().find(|g| g["id"] == id).map(|g| g["whole"].clone()).unwrap();
    assert_eq!((whole("win:kites"), whole("win:boats"), whole("nds:id-1")), (true.into(), false.into(), serde_json::Value::Null), "{list}");
    // a whole Windows of version 3, whose drive C is a folder, and one on a disk image
    let systems = desk.0.join("systems");
    std::fs::create_dir_all(systems.join("three/WINDOWS")).unwrap();
    std::fs::write(systems.join("three/WINDOWS/WIN.COM"), "Windows 3.1").unwrap();
    std::fs::write(systems.join("C.img"), "a disk").unwrap();
    std::fs::write(systems.join("dos.img"), "a floppy").unwrap();
    for (id, disk, version, more) in [("three", "three", "Win31", serde_json::json!({ "disk": systems.join("dos.img"), "version": "3.30" })), ("nine", "C.img", "Win98", serde_json::Value::Null)] {
        let mut os = serde_json::json!({ "version": version, "disk": systems.join(disk), "memory": 64 });
        if !more.is_null() { os["dos"] = more; }
        let game = serde_json::json!({ "id": id, "title": id, "exe": systems.join(disk), "prefix": desk.data("prefixes/retro"), "kind": { "Os": version }, "os": os });
        std::fs::write(desk.data(&format!("windows/{id}.json")), game.to_string()).unwrap();
    }
    let file = desk.0.join("systems.pogue");
    let o = as_user(&desk, "kirihau", &["--bundle", file.to_str().unwrap(), "win:nine"]).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap();
    assert!(!o.status.success() && format!("{o:?}").contains("only Pogue Manager can take it"), "{o:?}");
    let o = as_user(&desk, "kirihau", &["--bundle", "--for-stations", file.to_str().unwrap(), "win:three", "win:nine"]).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    {
        let other = Home::new("whole-systems");
        std::fs::create_dir_all(other.data("runners")).unwrap();
        std::os::unix::fs::symlink(&runner, other.data("runners/wine-pogue")).unwrap();
        let mut s = other.station_of(as_user(&other, "tama", &["--test-arcade", "2468"]));
        assert_eq!(s.order(&format!("install {}", file.display())), r#"Games(["win:nine", "win:three"])"#);
        let read = |id: &str| -> serde_json::Value { serde_json::from_slice(&std::fs::read(other.data(&format!("windows/{id}.json"))).unwrap()).unwrap() };
        let (three, nine) = (read("three"), read("nine"));
        let disk = |g: &serde_json::Value| PathBuf::from(g["os"]["disk"].as_str().unwrap());
        assert_eq!(std::fs::read_to_string(disk(&three).join("WINDOWS/WIN.COM")).unwrap(), "Windows 3.1");
        assert_eq!(std::fs::read_to_string(disk(&nine)).unwrap(), "a disk");
        assert_eq!(std::fs::read_to_string(three["os"]["dos"]["disk"].as_str().unwrap()).unwrap(), "a floppy");
        assert_eq!((&nine["os"]["memory"], &nine["exe"], disk(&three).starts_with(&other.0)), (&64.into(), &nine["os"]["disk"], true));
        for id in ["win:three", "win:nine"] {
            assert_eq!(s.order(&format!("remove {id}")), "Ok(())");
        }
        assert!(!disk(&three).exists() && !disk(&nine).exists());
    }
    let bundle = desk.0.join("kites.pogue");
    let o = as_user(&desk, "kirihau", &["--bundle", "--for-stations", bundle.to_str().unwrap(), "win:kites"]).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("progress 1.00"), "{o:?}");
    // nothing of the owner's in it, whatever it is written with
    let mut z = zip::ZipArchive::new(std::fs::File::open(&bundle).unwrap()).unwrap();
    let mut size = 0;
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let mut b = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut b).unwrap();
        size += b.len();
        let plain = String::from_utf8_lossy(&b.iter().filter(|b| **b != 0).copied().collect::<Vec<_>>()).to_lowercase();
        let name = f.name().unwrap();
        assert!(!plain.contains("kirihau") && !plain.contains("a private letter") && !name.contains("kirihau"), "{name}: {:?}", plain.lines().find(|l| l.contains("kirihau")));
        assert!(!["save.dat", "letter.txt", "sign-in.json", "unins000.dat"].iter().any(|n| name.ends_with(n)), "{name}");
    }
    eprintln!("the copy: {} MB in {} files", size >> 20, z.len());
    // at the station
    let mut s = to.station_of(as_user(&to, "tama", &["--test-arcade", "2468"]));
    let got = s.order(&format!("install {}", bundle.display()));
    assert_eq!(got, r#"Games(["win:kites"])"#);
    let long = |what: &str, done: &mut dyn FnMut() -> bool| {
        let until = Instant::now() + Duration::from_secs(150);
        while !done() { assert!(Instant::now() < until, "waited in vain: {what}"); std::thread::sleep(Duration::from_millis(100)); }
    };
    let began = Instant::now();
    long("it is ready", &mut || s.order("ready").contains(r#""done":1,"failed":[],"of":1,"working":false"#));
    eprintln!("made ready in {:?}", began.elapsed());
    let g: serde_json::Value = serde_json::from_slice(&std::fs::read(to.data("windows/kites.json")).unwrap()).unwrap();
    let there = PathBuf::from(g["prefix"].as_str().unwrap());
    let (was, is) = (names(&prefix.join("drive_c/windows")), names(&there.join("drive_c/windows")));
    let lost: Vec<_> = was.difference(&is).filter(|f| !f.contains(".tmp") && !f.starts_with("temp") && !f.contains("/spool/")).take(20).collect();
    assert!(lost.is_empty(), "{lost:?}");
    assert!(there.join("drive_c/users/tama").is_dir());
    for _ in 0..2 {
        s.order("new 600");
        wait("a session", || s.order("status").contains(r#""locked":false"#));
        let mut took = Vec::new();
        for _ in 0..2 {
            let began = Instant::now();
            assert!(as_user(&to, "tama", &["--run", "win:kites", "--from-gui"]).status().unwrap().success());
            took.push(began.elapsed());
        }
        let found = std::fs::read_to_string(&kept(&to.session().unwrap(), "found.txt")[0]).unwrap();
        assert!(found.contains("it is all there"), "{found}");
        eprintln!("the first start and the second: {took:?}");
    }
}

/// The files in a folder, by their paths there in small letters.
fn names(d: &Path) -> std::collections::BTreeSet<String> {
    all_in(d, &[]).into_keys().map(|f| f.strip_prefix(d).unwrap().to_string_lossy().to_lowercase()).collect()
}

#[test]
fn a_locked_game_stands_still_and_goes_on() {
    let h = Home::new("lock");
    let before = h.owners();
    let mut s = h.station();
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    let _game = h.play();
    wait("a save", || h.session().is_some_and(|d| h.count(&d.join("nds/data")) > 5));
    let data = h.session().unwrap().join("nds/data");
    s.order("lock");
    wait("it stands", || stands(&h, &data));
    assert!(h.refused().contains("locked"));
    let n = h.count(&data);
    s.order("unlock");
    wait("it goes on", || h.count(&data) > n);
    // the time is over, and more is given: it goes on where it was
    s.order("set 1");
    wait("the time is over", || s.order("status").contains("time_up"));
    wait("it stands", || stands(&h, &data));
    let n = h.count(&data);
    s.order("time 600");
    wait("it goes on", || h.count(&data) > n);
    assert!(h.count(&data) >= n);
    // it is locked, then ended: a game that stands still is closed too
    s.order("lock");
    wait("it stands", || stands(&h, &data));
    s.order("end");
    wait("the end", || h.session().is_none());
    assert_eq!(h.owners(), before);
}

/// The desk closes a game that hangs, with what it started, and nothing else: the other game, the session and what was saved stay.
#[test]
fn a_stuck_game_is_closed_alone() {
    if !layers() {
        return;
    }
    let h = Home::new("stuck");
    h.windows();
    let mut s = h.station();
    wait("they are made ready", || s.order("ready").contains(r#""done":2,"failed":[],"of":2,"working":false"#));
    assert_ne!(s.order("close "), "ok", "there is no session");
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    let session = h.session().unwrap();
    let data = session.join("nds/data");
    let beats = || std::fs::metadata(h.0.join("beats")).map_or(0, |m| m.len());
    let child_lives = || std::fs::read_to_string(h.0.join("child")).is_ok_and(|p| Path::new(&format!("/proc/{}", p.trim())).exists());
    let closed = |how: &str| h.told().iter().filter(|t| t["what"] == "game_closed").any(|t| t["how"] == how && t["game"] == "A game");
    let number = |f: &Path| std::fs::read_to_string(f).ok().and_then(|n| n.trim().parse::<u64>().ok()).unwrap_or(0);
    let mut kites = h.pogue(&["--run", "win:kites", "--from-gui"]).stderr(Stdio::null()).spawn().unwrap();
    wait("the other one runs", || !kept(&session, "count").is_empty());
    let other = kept(&session, "count").remove(0);
    let play = || h.pogue(&["--run", "nds:id-1", "--from-gui"]).stderr(Stdio::null()).spawn().unwrap();
    for locked in [false, true] {
        // it doesn't listen, nor does what it started, which has forgotten whose it is
        std::fs::write(h.0.join("stuck"), "").unwrap();
        let had = h.count(&data);
        let mut game = play();
        wait("it runs", || h.count(&data) > had + 3 && child_lives());
        if locked {
            s.order("lock");
            wait("it stands", || stands(&h, &data));
        }
        let count = h.count(&data);
        let _ = std::fs::remove_file(h.0.join("told"));
        assert_eq!(s.order("close nds:id-1"), "ok");
        assert!(s.order("running").contains("nds:id-1"));
        wait("it is closed", || h.told_so_far("game_closed"));
        assert!(closed("force"));
        game.wait().unwrap();
        assert!(!child_lives());
        let b = beats();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(b, beats());
        assert!(h.count(&data) >= count);
        assert!(!s.order("running").contains("nds:id-1"));
        // the rest is as it was
        assert_eq!(h.session().unwrap(), session);
        assert!(kites.try_wait().unwrap().is_none());
        if locked {
            let n = number(&other);
            std::thread::sleep(Duration::from_millis(400));
            assert_eq!(number(&other), n, "the other one stands still");
            assert!(s.order("status").contains(r#""locked":true"#));
            s.order("unlock");
        }
        let n = number(&other);
        wait("the other one goes on", || number(&other) > n);
        let _ = std::fs::remove_file(h.0.join("child"));
    }
    std::fs::remove_file(h.0.join("stuck")).unwrap();
    // one that listens ends by itself, at a locked computer too, and saves
    let had = h.count(&data);
    let mut game = play();
    wait("it can be played again", || h.count(&data) > had + 3);
    s.order("lock");
    wait("it stands", || stands(&h, &data));
    let _ = std::fs::remove_file(h.0.join("told"));
    s.order("close nds:id-1");
    wait("it is closed", || h.told_so_far("game_closed"));
    assert!(closed("itself"));
    game.wait().unwrap();
    assert!(std::fs::read_to_string(data.join("saves/id/end")).unwrap().contains("last"));
    s.order("unlock");
    // one that lost its `--run` process, and all of them at once
    let had = h.count(&data);
    let mut game = play();
    wait("it runs", || h.count(&data) > had + 3);
    game.kill().unwrap();
    game.wait().unwrap();
    wait("it is still known", || s.order("running").contains("nds:id-1"));
    s.order("close ");
    wait("none is left", || s.order("running") == "[]");
    kites.wait().unwrap();
    wait("it stands", || stands(&h, &data));
    assert_eq!(h.session().unwrap(), session);
    assert!(s.order("status").contains(r#""locked":false"#));
}

#[test]
fn the_library_is_killed() {
    let h = Home::new("killed");
    let before = h.owners();
    let mut s = h.station();
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    let _game = h.play();
    wait("a save", || h.session().is_some_and(|d| h.count(&d.join("nds/data")) > 5));
    let data = h.session().unwrap().join("nds/data");
    s.order("set 4");
    wait("the games know", || s.order("status").contains(r#""left":3"#));
    drop(s);
    // nobody is there to lock, and it stands still when the time is over
    wait("it stands", || stands(&h, &data));
    // something a crash left behind goes when the next one begins, and the session that was goes on
    std::fs::create_dir_all(h.data("arcade/sessions/00ff/nds")).unwrap();
    std::os::unix::fs::symlink(h.data("nds/data"), h.data("arcade/sessions/00ff/nds/data")).unwrap();
    let mut s = h.station();
    wait("only the one", || std::fs::read_dir(h.data("arcade/sessions")).unwrap().count() == 1);
    assert!(data.is_dir());
    let n = h.count(&data);
    s.order("time 600");
    wait("it goes on", || h.count(&data) > n);
    s.order("end");
    wait("the end", || h.session().is_none());
    assert_eq!(h.owners(), before);
}

#[test]
fn the_owner_forgot_the_code() {
    let h = Home::new("code");
    drop(h.station());
    assert!(h.refused().contains("locked"));
    assert!(h.pogue(&["--arcade-reset"]).status().unwrap().success());
    // off, as before
    let mut game = h.play();
    let (data, n) = (h.data("nds/data"), h.count(&h.data("nds/data")));
    wait("the owner plays", || h.count(&data) > n);
    unsafe { libc::kill(game.id() as i32, libc::SIGTERM) };
    game.wait().unwrap();
    assert!(!h.0.join(ours(".config/autostart/pogue-arcade.desktop")).exists());
}

// ------------------------------------------------------------------------------------------------ updates from the desk

use pogue_arcade_protocol::message::{Bundle, Change, FileKind, Item, NotReady, Secret, SharedFile, Step, Value, Why};
use pogue_arcade_protocol::station::Saved;
use pogue_arcade_protocol::owner::{Console, Load, Package, Stock, View};

fn program(file: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A station that is Pogue's installed copy, paired with a desk, and made-up releases for it.
struct Bench {
    s: Station,
    desk: Console,
    h: Home,
}

impl Bench {
    fn new(name: &str) -> Bench {
        let h = Home::new(name);
        let exe = h.data("bin/pogue");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        // (without what is only for debugging, as it is copied about)
        let small = Command::new("strip").arg("-o").arg(&exe).arg(env!("CARGO_BIN_EXE_pogue")).status().is_ok_and(|s| s.success());
        if !small {
            std::fs::copy(env!("CARGO_BIN_EXE_pogue"), &exe).unwrap();
        }
        // what "new" ones run
        std::fs::create_dir_all(h.0.join("real")).unwrap();
        std::fs::copy(&exe, h.0.join("real/pogue")).unwrap();
        let mut s = h.station_of(h.installed());
        let desk = Console::open(&h.0.join("desk"), "Desk", std::sync::Arc::new(|| {})).unwrap();
        let said = s.order("pair");
        let (code, port) = said.split_once(' ').unwrap();
        desk.pair(&format!("127.0.0.1:{port}"), code).unwrap();
        let b = Bench { s, desk, h };
        wait("its parts", || b.view().parts.is_some());
        b
    }

    fn view(&self) -> View {
        self.desk.stations().remove(0)
    }

    fn version(&self, part: &str) -> Option<String> {
        self.view().parts?.into_iter().find(|p| p.name == part).map(|p| p.version)
    }

    fn package(&self, part: &str, version: &str, file: &Path) -> Package {
        let (sha256, size) = pogue_arcade_protocol::update::sha256(file).unwrap();
        // (the desk's name for the list of known games)
        let version = if version.is_empty() { sha256[..12].to_string() } else { version.into() };
        Package { item: Item { part: part.into(), version, size, sha256 }, file: file.into() }
    }

    fn send(&self, id: &str, files: Vec<Package>) {
        assert!(self.desk.update(&self.view().key, id, files, true));
    }

    /// How the update of this name ended.
    fn end(&self, id: &str) -> (Step, Option<Why>) {
        let mut how = (Step::Idle, None);
        wait(id, || {
            let u = self.view().status.and_then(|s| s.update);
            let u = u.filter(|u| u.plan == id && matches!(u.step, Step::Done | Step::Failed));
            how = u.map_or((Step::Idle, None), |u| (u.step, u.why));
            how.0 != Step::Idle
        });
        how
    }

    /// The console's runner that is there.
    fn runner(&self) -> &'static str {
        let is = std::fs::read_to_string(self.h.data("nds/runtime/melonds-pogue")).unwrap_or_default();
        if is.ends_with("# the second\n") { "new" } else { "old" }
    }

    /// The power goes: everything of Pogue's ends at once.
    fn cut(&mut self) {
        let id = self.s.child.id();
        let below = std::fs::read_to_string(format!("/proc/{id}/task/{id}/children")).unwrap_or_default();
        for p in std::iter::once(id as i32).chain(below.split_whitespace().filter_map(|p| p.parse().ok())) {
            unsafe { libc::kill(p, libc::SIGKILL) };
        }
        self.s.child.wait().unwrap();
    }

    /// A Pogue that says it is this version, and then does `then`.
    fn new_pogue(&self, version: &str, then: &str) -> PathBuf {
        let f = self.h.0.join(format!("srv/pogue-{version}"));
        program(&f, &format!("#!/bin/sh\n[ \"$1\" = --version ] && {{ echo pogue {version}; exit; }}\n{then}\n"));
        f
    }
}

impl Home {
    fn installed(&self) -> Command {
        // (the same one after a restart; and below those the system gives out, or another test's station could have it by then)
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let mut ports = std::iter::repeat_with(|| 12_000 + ((std::process::id() * 31 + NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) % 18_000) as u16);
        let port = ports.find(|p| std::net::TcpListener::bind(("0.0.0.0", *p)).is_ok()).unwrap();
        let c = self.pogue(&["--test-arcade", "2468"]);
        let mut real = Command::new(self.data("bin/pogue"));
        real.args(c.get_args()).env_clear().envs(c.get_envs().filter_map(|(k, v)| Some((k.to_owned(), v?.to_owned())))).env("POGUE_TEST_ARCADE_PORT", port.to_string()).env("POGUE_TEST_TRIAL_SECS", "5").env("HOLE", self.0.join("tries"));
        real
    }

    /// An archive of a folder with these programs in it.
    fn archive(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let (dir, tar) = (self.0.join("srv").join(name), self.0.join(format!("srv/{name}.tar.xz")));
        files.iter().for_each(|(f, text)| program(&dir.join(f), text));
        assert!(Command::new("tar").arg("-cJf").arg(&tar).arg("-C").arg(&dir).arg(".").status().unwrap().success());
        tar
    }
}

/// The runner's helper, as far as Electron needs it.
const TOOL: &str = "import sys, os\nif sys.argv[1] == 'unpack-electron':\n    os.makedirs(sys.argv[3])\n    for n, t in ('version', open(sys.argv[2]).read()), ('electron', ''):\n        open(os.path.join(sys.argv[3], n), 'w').write(t)\n    os.chmod(os.path.join(sys.argv[3], 'electron'), 0o755)\n";

#[test]
fn a_desk_updates_what_games_run_on() {
    let mut b = Bench::new("parts");
    let at = |p: &str| b.h.0.join(ours(".local/share/wine-pogue")).join(p);
    assert_eq!((b.version("nds/runtime").as_deref(), b.version("wine-pogue").as_deref(), b.version("dosbox-x").as_deref()), (Some("v1"), Some(""), Some("")));
    // what comes from the console's maker only, and what visitors can't play, isn't the desk's
    assert!(b.view().parts.unwrap().iter().all(|p| p.name != "ps3/firmware" && !p.name.starts_with("android")));
    let nds = b.h.archive("nds2", &[("melonds-pogue", &format!("{FAKE}# the second\n"))]);
    let wine = Path::new("wine-12.0-pogue21");
    let wine = b.h.archive("wine", &[(&wine.join("bin/wine").to_string_lossy(), "#!/bin/sh\n"), (&wine.join("share/wine/uwp/uwptool.py").to_string_lossy(), TOOL)]);
    let dosbox = b.h.archive("dosbox", &[("dosbox-x/bin/dosbox-x", "#!/bin/sh\n")]);
    let (electron, known) = (b.h.0.join("srv/electron.zip"), b.h.0.join("srv/knownapps.json"));
    std::fs::write(&electron, "v45.9.0\n").unwrap();
    std::fs::write(&known, r#"{"format":1,"apps":[]}"#).unwrap();
    // an older one that is there already
    program(&at("electron/45.8.2-x64/electron"), "");
    std::fs::write(at("electron/45.8.2-x64/version"), "45.8.2").unwrap();
    std::fs::write(at("electron/45.8.2-x64/.pogue-lock"), "").unwrap();
    // somebody plays: it has to wait
    b.s.order("new 600");
    wait("a session", || b.s.order("status").contains(r#""locked":false"#));
    let mut game = b.h.play();
    wait("a save", || b.h.session().is_some_and(|d| b.h.count(&d.join("nds/data")) > 5));
    let first = vec![b.package("wine-pogue", "12.0-pogue21", &wine), b.package("electron", "45.9.0", &electron), b.package("dosbox-x", "dosbox-x-2026.12.01-pogue7", &dosbox),
        b.package("nds/runtime", "v2", &nds), b.package("knownapps", "", &known)];
    b.send("all", first);
    wait("it has come", || b.view().status.and_then(|s| s.update).is_some_and(|u| u.step == Step::Waiting));
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(b.version("nds/runtime").as_deref(), Some("v1"));
    b.s.order("end");
    game.wait().unwrap();
    assert_eq!(b.end("all"), (Step::Done, None));
    let here = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    assert!(here(&b.h.data("nds/runtime/melonds-pogue").to_string_lossy()).ends_with("# the second\n"));
    assert_eq!(here(&at("dosbox-x/.release").to_string_lossy()), "dosbox-x-2026.12.01-pogue7");
    assert!(at("electron/45.9.0-x64/.pogue-lock").exists() && !at("electron/45.8.2-x64").exists());
    assert!(b.h.data("runners/wine-pogue/bin/wine").exists() || std::fs::read_dir(b.h.data("runners")).unwrap().flatten().any(|d| d.path().join("bin/wine").exists()));
    wait("the desk knows", || b.version("nds/runtime").as_deref() == Some("v2"));
    assert_eq!((b.version("wine-pogue").as_deref(), b.version("electron").as_deref()), (Some("12.0-pogue21"), Some("45.9.0")));
    // the owner's saves are where they were
    assert!(b.h.count(&b.h.data("nds/data")) > 5);
    // an archive that has something else in it leaves what is there
    let wrong = b.h.archive("wrong", &[("other", "")]);
    b.send("wrong", vec![b.package("nds/runtime", "v3", &wrong)]);
    assert_eq!(b.end("wrong"), (Step::Failed, Some(Why::NotInstalled)));
    assert!(here(&b.h.data("nds/runtime/melonds-pogue").to_string_lossy()).ends_with("# the second\n"));
    // and it plays on
    b.s.order("new 600");
    wait("a session", || b.s.order("status").contains(r#""locked":false"#));
    let mut game = b.h.play();
    wait("a save", || b.h.session().is_some_and(|d| b.h.count(&d.join("nds/data")) > 5));
    b.s.order("end");
    game.wait().unwrap();
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev is only replaced by a PogueDev")]
fn a_new_pogue_that_does_not_start_goes_back() {
    let mut b = Bench::new("pogue");
    let (exe, before, trial) = (b.h.data("bin/pogue"), b.h.data("bin/.pogue.before"), b.h.data("arcade/trial.json"));
    let old = b.version("pogue").unwrap();
    let size = exe.metadata().unwrap().len();
    // one that says it is another version is never put in place
    let lies = b.new_pogue("99.0.1", "exit 1");
    b.send("lies", vec![b.package("pogue", "99.0.2", &lies)]);
    assert_eq!(b.end("lies"), (Step::Failed, Some(Why::NotInstalled)));
    assert_eq!(b.s.order("status").contains("state"), true);
    // one that ends at once, and one that never gets anywhere
    for (version, then) in [("99.1.0", "echo x >> $HOLE; exit 1"), ("99.2.0", "echo x >> $HOLE; exec sleep 60")] {
        let _ = std::fs::remove_file(b.h.0.join("tries"));
        let bad = b.new_pogue(version, then);
        b.send(&version.replace('.', "-"), vec![b.package("pogue", version, &bad)]);
        assert_eq!(b.s.line(), "ready", "{version}");
        assert_eq!(b.end(&version.replace('.', "-")), (Step::Failed, Some(Why::DidNotStart)));
        assert_eq!(std::fs::read_to_string(b.h.0.join("tries")).unwrap(), "x\nx\n");
        assert_eq!((b.version("pogue"), exe.metadata().unwrap().len()), (Some(old.clone()), size));
        assert!(!before.exists() && !trial.exists());
    }
    // a good one
    let run = format!("POGUE_TEST_VERSION=99.3.0 exec {} \"$@\"", b.h.0.join("real/pogue").display());
    let good = b.new_pogue("99.3.0", &run);
    b.send("good", vec![b.package("pogue", "99.3.0", &good)]);
    assert_eq!(b.s.line(), "ready");
    assert_eq!(b.end("good"), (Step::Done, None));
    wait("the desk knows", || b.version("pogue").as_deref() == Some("99.3.0"));
    assert!(!before.exists() && !trial.exists());
    // still in arcade mode, locked, and nobody got time by it
    let now = b.s.order("status");
    assert!(now.contains(r#""locked":true"#) && now.contains(r#""left":0"#), "{now}");
}

/// A new Pogue, and a runner for it to put in place; what it does before it runs notes which runner it finds.
fn new_pogue_and_runner(b: &Bench, version: &str, first: &str) -> Vec<Package> {
    let nds = b.h.archive("nds2", &[("melonds-pogue", &format!("{FAKE}# the second\n"))]);
    let run = format!("tail -n 1 {} >> $HOLE; {first}\nPOGUE_TEST_VERSION={version} exec {} \"$@\"", b.h.data("nds/runtime/melonds-pogue").display(), b.h.0.join("real/pogue").display());
    let pogue = b.new_pogue(version, &run);
    // (in the desk's order: Pogue last)
    vec![b.package("nds/runtime", "v2", &nds), b.package("pogue", version, &pogue)]
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev is only replaced by a PogueDev")]
fn a_new_pogue_comes_before_the_runners() {
    let mut b = Bench::new("first");
    let (before, trial, tries) = (b.h.data("bin/.pogue.before"), b.h.data("arcade/trial.json"), b.h.0.join("tries"));
    // one that doesn't start: the old one is back, and the runner is left alone
    let bad = new_pogue_and_runner(&b, "99.1.0", "exit 1");
    let old = b.version("pogue");
    b.send("bad", bad);
    assert_eq!(b.s.line(), "ready");
    assert_eq!(b.end("bad"), (Step::Failed, Some(Why::DidNotStart)));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!((b.runner(), b.version("pogue")), ("old", old));
    assert_eq!(std::fs::read_to_string(&tries).unwrap().lines().count(), 2);
    assert!(!before.exists() && !trial.exists());
    // a good one finds the old runner, and replaces it
    std::fs::remove_file(&tries).unwrap();
    let good = new_pogue_and_runner(&b, "99.2.0", "");
    b.send("good", good);
    assert_eq!(b.s.line(), "ready");
    assert_eq!(b.end("good"), (Step::Done, None));
    let found = std::fs::read_to_string(&tries).unwrap();
    assert!(found.lines().count() == 1 && !found.contains("the second"), "{found}");
    assert_eq!(b.runner(), "new");
    wait("the desk knows", || b.version("pogue").as_deref() == Some("99.2.0") && b.version("nds/runtime").as_deref() == Some("v2"));
    assert!(!before.exists() && !trial.exists());
    assert!(b.s.order("status").contains(r#""locked":true"#));
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev is only replaced by a PogueDev")]
fn the_power_goes_between_a_new_pogue_and_the_runners() {
    let mut b = Bench::new("cut");
    let (trial, tries, again) = (b.h.data("arcade/trial.json"), b.h.0.join("tries"), b.h.installed());
    // it hangs the first time, and then may not install anything yet: a runner is being updated, as far as it knows
    let busy = b.h.data("updating-wine-pogue.lock");
    let first = format!("[ -e $HOLE.1 ] || {{ touch $HOLE.1; exec sleep 60; }}\necho {} > {}", std::process::id(), busy.display());
    let files = new_pogue_and_runner(&b, "99.1.0", &first);
    b.send("a", files);
    wait("the new one", || b.h.0.join("tries.1").exists());
    // while it is on trial
    b.cut();
    assert!(trial.exists());
    let mut c = Command::new(again.get_program());
    c.args(again.get_args()).env_clear().envs(again.get_envs().filter_map(|(k, v)| Some((k, v?))));
    b.s = b.h.station_of(again);
    wait("it works", || !trial.exists());
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(b.runner(), "old");
    // once it works, before it installs the rest
    b.cut();
    std::fs::write(&tries, "").unwrap();
    // (this start is of the new Pogue's script too, which would say again that it is busy)
    let script = b.h.data("bin/pogue");
    let text = std::fs::read_to_string(&script).unwrap().replace(&format!("echo {} >", std::process::id()), "echo >");
    std::fs::write(&script, text).unwrap();
    b.s = b.h.station_of(c);
    wait("the runner", || b.runner() == "new");
    // (its port is another one now, so the desk isn't asked)
    wait("it is over", || !b.h.data("arcade/updates/plan.json").exists());
    assert_eq!(std::fs::read_to_string(&tries).unwrap().lines().count(), 1);
}

#[test]
fn a_game_whose_pogue_died_stands_still_too() {
    let h = Home::new("alone");
    let mut s = h.station();
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    let mut game = h.play();
    wait("a save", || h.session().is_some_and(|d| h.count(&d.join("nds/data")) > 5));
    let data = h.session().unwrap().join("nds/data");
    game.kill().unwrap();
    game.wait().unwrap();
    s.order("lock");
    wait("it stands", || stands(&h, &data));
    let n = h.count(&data);
    s.order("unlock");
    wait("it goes on", || h.count(&data) > n);
    s.order("lock");
    wait("it stands", || stands(&h, &data));
    s.order("end");
    wait("the end", || h.session().is_none());
}

/// wine-pogue's helper, as far as its downloads go: one framework, one runtime, and what the list names.
const DOWNLOADER: &str = r#"
import fcntl, hashlib, os, shutil, sys, urllib.request
FRAMEWORK_DOWNLOADS = {}
CLR_DOWNLOADS = {}
def parse_downloads(text):
    return [dict(zip(("name", "version", "sha256", "min_pogue"), l.split()[:4]), sources=[(u, None) for u in l.split()[4:]]) for l in text.splitlines()]
def load_downloads():
    try:
        with open(os.environ.get("XDG_CACHE_HOME", os.path.expanduser("~/.cache")) + "/wine-pogue/downloads.txt") as f:
            return parse_downloads(f.read())
    except OSError:
        return []
def framework_names():
    return {e["name"].split("/")[1] for e in load_downloads() if e["name"].startswith("framework/")}
def offers(name):
    return [(e["version"], e["sha256"], e["sources"]) for e in load_downloads() if e["name"] == name][-1:]
def framework_offers(name, arch): return offers("framework/%s/%s" % (name, arch))
def clr_offers(key): return offers("clr/" + key)
def runtime_offers(name): return offers(name)
def runtime_table(): return {"vcredist/2010/x86": 1, "vcredist/2012/x86": 1}
def version_key(v): return [int(n) for n in v.split(".")]
def stored_version(store, name, arch):
    f = os.path.join(store, name + "_" + arch)
    return open(f).read().split()[0] if os.path.exists(f) else None
def runtime_path(name, version, store, url=""): return os.path.join(store, name.split("/")[0], name.replace("/", "-") + "-" + version + ".exe")
def fetch_source(url, member, out):
    open(os.path.expanduser("~/online"), "a").write(url + "\n")
    raise OSError("there is no internet")
def fetch(name, to, all):
    for version, sha256, sources in all:
        for url, member in sources:
            try:
                fetch_source(url, member, to + ".part")
                assert hashlib.sha256(open(to + ".part", "rb").read()).hexdigest() == sha256
                os.replace(to + ".part", to)
                return version
            finally:
                if os.path.exists(to + ".part"): os.remove(to + ".part")
    raise OSError("nothing")
def download_framework(name, store, arch="x64"):
    os.makedirs(store, exist_ok=True)
    to = os.path.join(store, name + "_" + arch)
    v = fetch(name, to, framework_offers(name, arch))
    open(to, "w").write(v)
store_locks = set()
def one_at_a_time(function):
    def locked(what, store):
        path = os.path.join(os.path.realpath(store), ".lock")
        if path in store_locks:
            return function(what, store)
        os.makedirs(store, exist_ok=True)
        with open(path, "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            return function(what, store)
    return locked
@one_at_a_time
def fetch_runtime(name, store):
    v = runtime_offers(name)[0][0]
    to = runtime_path(name, v, store)
    os.makedirs(os.path.dirname(to), exist_ok=True)
    if not os.path.exists(to): fetch(name, to, runtime_offers(name))
if __name__ == "__main__":
    fetch_runtime(sys.argv[1], os.environ.get("XDG_DATA_HOME", os.path.expanduser("~/.local/share")) + "/wine-pogue/frameworks")
"#;

impl Bench {
    /// A made-up file at the desk.
    fn stock(&self, name: &str, text: &[u8]) -> Stock {
        let path = self.h.0.join("srv").join(format!("stock-{}", name.replace('/', "-")));
        std::fs::write(&path, text).unwrap();
        let (sha256, size) = pogue_arcade_protocol::update::sha256(&path).unwrap();
        Stock { file: SharedFile { sha256, size, name: name.into(), version: String::new(), kind: FileKind::Published }, path }
    }

    fn give(&self, id: &str, files: &[&Stock]) {
        assert!(self.desk.send_files(&self.view().key, id, std::sync::Arc::new(files.iter().map(|s| (*s).clone()).collect())));
    }

    fn given(&self) -> Option<pogue_arcade_protocol::message::FilesStatus> {
        self.view().status?.files
    }
}

#[test]
fn what_games_run_on_comes_from_the_desk() {
    let mut b = Bench::new("files");
    let store = b.h.0.join(ours(".local/share/wine-pogue/frameworks"));
    let runner = b.h.data("runners/wine-pogue");
    program(&runner.join("bin/wine"), "#!/bin/sh\n");
    program(&runner.join("share/wine/uwp/uwptool.py"), DOWNLOADER);
    std::fs::write(runner.join("INSTALLED_TAG"), "12.0-pogue21").unwrap();
    program(&b.h.data("ps3/runtime/ps3-pogue"), "#!/bin/sh\n[ \"$1\" = firmware ] && { cp \"$2\" \"$HOME/firmware\"; echo '{}'; exit; }\necho '[]'\n");
    let runtime = b.stock("vcredist/2010/x86", b"a runtime");
    let framework = b.stock("framework/Some.Thing/x64", b"a framework");
    let win16 = b.stock("vb9run.exe", b"for old games");
    let late = b.stock("late.dll", b"only when it is asked for");
    let firmware = b.stock("ps3/firmware", b"made up for this test");
    let stranger = b.stock("other.dll", b"nobody listed it");
    let line = |s: &Stock, v: &str| format!("{} {v} {} 0 https://localhost/{}\n", s.file.name, s.file.sha256, s.file.name);
    let list = b.stock("list/downloads.txt", (line(&runtime, "10.0") + &line(&framework, "1.2") + &line(&win16, "1") + &line(&late, "1")).as_bytes());
    let ps3 = b.stock("list/downloads_ps3.txt", format!("runtime v1 {} 0 https://localhost/a\nfirmware 4.93 {} 0 https://localhost/b\n", "a".repeat(64), firmware.file.sha256).as_bytes());
    // one by the right name with something else in it
    let mut wrong = b.stock("vb9run.exe", b"for old games");
    wrong.file.sha256 = stranger.file.sha256.clone();
    wrong.path = stranger.path.clone();

    b.give("one", &[&list, &ps3, &runtime, &framework, &win16, &firmware, &stranger]);
    wait("all of it", || b.given().is_some_and(|f| f.plan == "one" && f.step == Step::Done));
    let read = |p: PathBuf| std::fs::read(p).unwrap_or_default();
    assert_eq!(read(store.join("vcredist/vcredist-2010-x86-10.0.exe")), b"a runtime");
    assert_eq!(read(store.join("Some.Thing_x64")), b"1.2");
    assert_eq!(read(b.h.0.join(ours(".cache/wine/win16/vb9run.exe"))), b"for old games");
    assert_eq!(read(b.h.0.join("firmware")), b"made up for this test");
    assert!(std::fs::read_to_string(b.h.data("ps3/installed.json")).unwrap().contains("4.93"));
    // (the console's file isn't kept twice)
    assert!(!b.h.0.join(ours(".cache/pogue/ps3")).join(&firmware.file.sha256).exists());
    assert_eq!(std::fs::read_dir(b.h.data("arcade/files")).unwrap().count(), 0);
    let everywhere = |what: &[u8]| all_in(&b.h.0, &[b.h.0.join("srv"), b.h.0.join("desk")]).values().any(|f| f.0 == what);
    assert!(!everywhere(b"nobody listed it"));

    // the same again: nothing comes
    b.give("two", &[&list, &ps3, &runtime, &framework, &win16, &firmware]);
    wait("nothing to do", || b.given().is_some_and(|f| f.plan == "two" && f.step == Step::Done));
    b.give("three", &[&list, &wrong]);
    wait("it is no use", || b.given().is_some_and(|f| f.plan == "three" && f.step == Step::Done));
    assert!(!everywhere(b"nobody listed it"));

    // a game needs one that wasn't sent: the desk is asked, but only for what is in the lists here
    assert!(b.s.order(&format!("get {}", stranger.file.sha256)).contains("no such file"));
    assert!(b.given().unwrap().wanted.is_empty());
    let o = b.h.pogue(&["--test-uwptool", "vcredist/2010/x86"]).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    std::fs::remove_file(store.join("vcredist/vcredist-2010-x86-10.0.exe")).unwrap();
    let game = b.h.pogue(&["--test-uwptool", "vcredist/2010/x86"]).stderr(Stdio::piped()).spawn().unwrap();
    wait("the desk hears of it", || b.given().is_some_and(|f| f.needs.iter().any(|n| n.sha256 == runtime.file.sha256) || f.wanted.contains(&runtime.file.sha256)));
    b.give("four", &[&list, &runtime]);
    let o = game.wait_with_output().unwrap();
    assert!(o.status.success(), "{o:?}");
    assert_eq!(read(store.join("vcredist/vcredist-2010-x86-10.0.exe")), b"a runtime");
    // and one that the desk hasn't got
    let mut other = b.h.pogue(&["--test-get", &late.file.sha256]).stderr(Stdio::piped()).spawn().unwrap();
    wait("the desk hears of it", || b.given().is_some_and(|f| f.wanted.contains(&late.file.sha256)));
    assert!(b.desk.no_files(&b.view().key, &[(late.file.sha256.clone(), Why::Gone)]));
    assert!(!other.wait().unwrap().success());
    // nobody went online for any of it
    assert!(!b.h.0.join("online").exists());
    wait("nothing is left", || std::fs::read_dir(b.h.data("arcade/wanted")).unwrap().flatten().all(|f| f.path().extension().is_some()));
}

/// A visitor's Windows game asks for a file too, from where it can't write to anything of arcade mode's.
#[test]
fn a_visitors_game_asks_the_desk() {
    if !layers() {
        return;
    }
    let mut b = Bench::new("asks");
    b.h.windows();
    let runner = b.h.data("runners/wine-pogue");
    program(&runner.join("share/wine/uwp/uwptool.py"), DOWNLOADER);
    let late = b.stock("vcredist/2010/x86", b"what the game waits for");
    let list = b.stock("list/downloads.txt", format!("{} 1 {} 0 https://localhost/a\n", late.file.name, late.file.sha256).as_bytes());
    b.give("one", &[&list]);
    wait("the list", || b.given().is_some_and(|f| f.plan == "one" && f.step == Step::Done));
    let exe = b.h.data("prefixes/apps/kites/drive_c/Kites/kites.bat");
    std::fs::write(&exe, format!("\"{}\" --test-uwptool vcredist/2010/x86 && echo it came > \"$HOME/came\"; sleep 60\n", env!("CARGO_BIN_EXE_pogue"))).unwrap();
    b.s.order("new 600");
    wait("a session", || b.s.order("status").contains(r#""locked":false"#));
    let session = b.h.session().unwrap();
    let mut game = b.h.play_it("win:kites");
    wait("the desk hears of it", || b.given().is_some_and(|f| f.wanted.contains(&late.file.sha256)));
    b.give("two", &[&list, &late]);
    wait("it came", || !Command::new("find").arg(&session).args(["-name", "came", "-size", "+0"]).output().unwrap().stdout.is_empty());
    assert!(!b.h.0.join("came").exists());
    b.s.order("end");
    game.wait().unwrap();
}

/// A game that puts a link where its log is gets nothing of what the owner set into the report on it, nor anything into those files.
#[test]
fn a_log_leads_to_nothing_of_the_owners() {
    if !layers() {
        return;
    }
    let h = Home::new("logs");
    let [kites, _] = h.windows();
    let set = h.0.join(ours(".config/pogue/arcade"));
    let mut s = h.station();
    s.order("pair");
    let swaps = format!("echo it goes wrong here; sleep 2\n\
        for l in \"$HOME/{}\"/run-*kites*.log; do rm -f \"$l\"; ln -s \"$(cat \"$HOME/way\")\" \"$l\"; done\n\
        ln -s \"$(cat \"$HOME/way\")\" \"$WINEPREFIX/drive_c/crash.txt\"\n(readlink /proc/$PPID/fd/* /proc/$PPID/cwd; cat /proc/$PPID/environ; ls /proc/$PPID/root/) > \"$HOME/looked\" 2>/dev/null; exit 3\n", ours(".local/share/pogue/logs"));
    std::fs::write(h.data("prefixes/apps/kites/drive_c/Kites/kites.bat"), swaps).unwrap();
    for f in ["code", "station/station.key", "station/owners.json"] {
        // (a list of desks there may be, as one that had been paired would leave)
        if !set.join(f).exists() {
            std::fs::write(set.join(f), "[]").unwrap();
        }
        let before = std::fs::read(set.join(f)).unwrap();
        s.order("new 600");
        wait("a session", || s.order("status").contains(r#""locked":false"#));
        let reports = || std::fs::read_dir(set.join("station/reports")).into_iter().flatten().flatten().map(|f| f.path()).collect::<Vec<_>>();
        let had = reports();
        std::fs::write(h.0.join("way"), set.join(f).to_str().unwrap()).unwrap();
        let mut game = h.play_it(kites);
        let opened = format!("/proc/{}/fd", game.id());
        wait("its log", || std::fs::read_dir(h.data("logs")).into_iter().flatten().flatten().any(|l| std::fs::read_to_string(l.path()).unwrap_or_default().contains("it goes wrong")));
        let way = std::fs::read_dir(&opened).unwrap().flatten().map(|l| l.path()).find(|l| {
            let all = [set.clone(), h.data("arcade")].map(|d| d.ancestors().map(|a| d.join("code").strip_prefix(a).unwrap().to_path_buf()).collect::<Vec<_>>()).concat();
            all.iter().any(|a| ["", "..", "../.."].iter().any(|up| l.join(up).join(a).exists() || l.join(up).join(a).with_file_name("now.json").exists()))
        });
        assert!(way.is_none(), "{way:?} leads there");
        game.wait().unwrap();
        let new: Vec<_> = reports().into_iter().filter(|r| !had.contains(r)).collect();
        assert_eq!(new.len(), 1);
        let report = String::from_utf8_lossy(&std::fs::read(&new[0]).unwrap()).to_string();
        assert!(report.contains("it goes wrong here"), "{report}");
        assert_eq!(std::fs::read(set.join(f)).unwrap(), before);
        // the owner's logs are as they were
        assert!(std::fs::read_dir(h.data("logs")).unwrap().flatten().all(|l| l.file_type().unwrap().is_file()));
        assert!(kept(&h.session().unwrap(), "looked").iter().all(|l| std::fs::read(l).unwrap().is_empty()), "it looks into Pogue's process");
        s.order("end");
        wait("the end", || h.session().is_none());
    }
}

/// A visitor's game has the picture, the sound and the controllers, and none of the services that would start something for it
/// elsewhere; Pogue asks those for GameMode. Whatever it starts goes with the session.
#[test]
fn a_visitors_game_reaches_no_services() {
    use std::os::unix::net::UnixListener;
    if !layers() {
        return;
    }
    let h = Home::new("services");
    let [kites, _] = h.windows();
    let run = h.0.join("run");
    let open = ["pulse/native", "pipewire-0", "wayland-0"];
    let shut = ["bus", "systemd/private", "pipewire-0-manager", "podman/podman.sock"];
    let _listen: Vec<_> = open.iter().chain(&shut).map(|s| {
        std::fs::create_dir_all(run.join(s).parent().unwrap()).unwrap();
        UnixListener::bind(run.join(s)).unwrap()
    }).collect();
    let file = h.data("windows/kites.json");
    let mut game: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    game["gamemode"] = true.into();
    std::fs::write(&file, game.to_string()).unwrap();
    let bin = h.0.join("bin");
    program(&bin.join("gamemoded"), "#!/bin/sh\necho \"$*\" > \"$HOME/gamemode\"\n");
    program(&bin.join("gamemoderun"), "#!/bin/sh\necho wrapped > \"$HOME/wrapped\"; exec \"$@\"\n");
    let tries = "import os, socket, sys\nr = os.environ['XDG_RUNTIME_DIR']\nfor n in sys.argv[1:]:\n    s = socket.socket(socket.AF_UNIX)\n    try: s.connect(r + '/' + n); print(n)\n    except OSError: pass\n\
                 open(r + '/own', 'w').close(); print('writes')";
    let all = open.iter().chain(&shut).copied().collect::<Vec<_>>().join(" ");
    let name = format!("stray-{}", std::process::id());
    std::fs::write(h.data("prefixes/apps/kites/drive_c/Kites/kites.bat"),
        format!("python3 -c \"{tries}\" {all} > \"$HOME/reached.new\"; echo \"$DBUS_SESSION_BUS_ADDRESS\" > \"$HOME/address\"\n\
                 env -i PATH=\"$PATH\" setsid bash -c 'trap \"\" TERM HUP INT; : {name}; while :; do sleep 0.2; done' &\n mv \"$HOME/reached.new\" \"$HOME/reached\"; sleep 60\n")).unwrap();
    let mut s = h.station();
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    let session = h.session().unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let mut game = h.pogue(&["--run", kites, "--from-gui"]).env("PATH", path).stderr(Stdio::null()).spawn().unwrap();
    wait("it tried", || !kept(&session, "reached").is_empty());
    let said = |n: &str| std::fs::read_to_string(&kept(&session, n)[0]).unwrap();
    assert_eq!(said("reached").lines().collect::<Vec<_>>(), [&open[..], &["writes"]].concat());
    assert_eq!(said("address").trim(), "unix:path=/nonexistent");
    assert!(!run.join("own").exists());
    wait("GameMode", || h.0.join("gamemode").exists());
    let asked = std::fs::read_to_string(h.0.join("gamemode")).unwrap();
    assert!(asked.trim().strip_prefix("-r").is_some_and(|p| p.parse::<i32>().is_ok()), "{asked}");
    assert!(kept(&session, "wrapped").is_empty());
    let strays = || Command::new("pgrep").args(["-f", &name]).output().unwrap().stdout.iter().filter(|b| **b == b'\n').count();
    assert!(strays() > 0);
    s.order("end");
    wait("the end", || h.session().is_none());
    game.wait().unwrap();
    wait("what it left goes too", || strays() == 0);
}

/// Closed, and started again while something of it still ends: only what was closed goes.
#[test]
fn a_closed_game_can_be_started_again() {
    let h = Home::new("again");
    let mut s = h.station();
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    std::fs::write(h.0.join("lingers"), "").unwrap();
    let data = h.session().unwrap().join("nds/data");
    let mut first = h.play_it("nds:id-1");
    wait("it plays", || h.count(&data) > 3);
    s.order("close nds:id-1");
    first.wait().unwrap();
    let mut second = h.play_it("nds:id-1");
    std::thread::sleep(Duration::from_secs(13));
    assert!(second.try_wait().unwrap().is_none(), "it was closed too");
    s.order("end");
    second.wait().unwrap();
}

/// A visitor's booted Windows is asked to shut down, and has the time for it.
#[test]
fn a_booted_windows_shuts_down() {
    if !layers() {
        return;
    }
    let h = Home::new("shuts");
    h.windows();
    let runner = h.data("runners/wine-pogue");
    let boots = "case \"$*\" in *winevdm.exe*--boot*) echo on > \"$HOME/on\"\n\
                 until [ \"$(cat \"$WINEDOSBOX_STOP_FILE\" 2>/dev/null)\" = shutdown ]; do sleep 0.1; done; sleep 1; echo off > \"$HOME/off\"; exit 0 ;; esac\n";
    program(&runner.join("bin/wine"), &WINE.replacen('\n', &format!("\n{boots}"), 1));
    let vdm = runner.join("lib/wine/i386-windows/winevdm.exe");
    std::fs::create_dir_all(vdm.parent().unwrap()).unwrap();
    std::fs::write(vdm.with_file_name("ntdll.dll"), "").unwrap();
    std::fs::write(vdm, "WINEDOSBOX_BOOT").unwrap();
    let disk = h.0.join(playable("games/three"));
    std::fs::create_dir_all(disk.join("WINDOWS")).unwrap();
    let game = serde_json::json!({ "id": "three", "title": "three", "exe": disk, "prefix": h.data("prefixes/default"), "kind": { "Os": "Win31" }, "os": { "version": "Win31", "disk": disk, "memory": 64 } });
    std::fs::write(h.data("windows/three.json"), game.to_string()).unwrap();
    let mut s = h.station();
    s.order("new 600");
    wait("a session", || s.order("status").contains(r#""locked":false"#));
    let session = h.session().unwrap();
    let has = |what: &str| !Command::new("find").arg(&session).args(["-name", what, "-size", "+0"]).output().unwrap().stdout.is_empty();
    let mut game = h.play_it("win:three");
    wait("it is on", || has("on"));
    s.order("close win:three");
    game.wait().unwrap();
    assert!(has("off"), "it was killed");
    s.order("end");
}

/// A game waits for a file that the desk hasn't sent yet: what else it sends is put in place meanwhile.
#[test]
fn a_game_that_waits_for_a_file_holds_nothing_up() {
    let b = Bench::new("waits");
    let runner = b.h.data("runners/wine-pogue");
    program(&runner.join("bin/wine"), "#!/bin/sh\n");
    program(&runner.join("share/wine/uwp/uwptool.py"), DOWNLOADER);
    std::fs::write(runner.join("INSTALLED_TAG"), "12.0-pogue21").unwrap();
    let (late, other) = (b.stock("vcredist/2010/x86", b"what the game waits for"), b.stock("vcredist/2012/x86", b"another one"));
    let line = |s: &Stock| format!("{} 1 {} 0 https://localhost/{}\n", s.file.name, s.file.sha256, s.file.name);
    let list = b.stock("list/downloads.txt", (line(&late) + &line(&other)).as_bytes());
    b.give("one", &[&list]);
    wait("the list", || b.given().is_some_and(|f| f.plan == "one" && f.step == Step::Done));
    let mut game = b.h.pogue(&["--test-uwptool", "vcredist/2010/x86"]).spawn().unwrap();
    wait("the desk hears of it", || b.given().is_some_and(|f| f.wanted.contains(&late.file.sha256)));
    b.give("two", &[&list, &other]);
    let store = b.h.0.join(ours(".local/share/wine-pogue/frameworks/vcredist"));
    wait("the other one", || store.join("vcredist-2012-x86-1.exe").exists() || game.try_wait().unwrap().is_some());
    assert!(game.try_wait().unwrap().is_none(), "it was in place only once the game had given up");
    b.give("three", &[&list, &other, &late]);
    assert!(game.wait().unwrap().success());
    assert_eq!(std::fs::read(store.join("vcredist-2010-x86-1.exe")).unwrap(), b"what the game waits for");
}

/// Several put the same file into the store at once, also with a wine-pogue that has no locks for it: each of them succeeds.
#[test]
fn many_put_the_same_file_in_place() {
    let h = Home::new("many");
    let old = DOWNLOADER.replace("@one_at_a_time\n", "").replace("store_locks = set()\n", "");
    assert_eq!(old.lines().count() + 2, DOWNLOADER.lines().count());
    let file = h.0.join("a file");
    let what: Vec<u8> = (0..3_000_000u32).map(|n| (n * 7 + n / 251) as u8).collect();
    std::fs::write(&file, &what).unwrap();
    let sum = pogue_arcade_protocol::update::sha256(&file).unwrap().0;
    let list = h.0.join(".cache/wine-pogue/downloads.txt");
    std::fs::create_dir_all(list.parent().unwrap()).unwrap();
    std::fs::write(&list, format!("vcredist/2010/x86 1 {sum} 0 https://localhost/a\nvb9run.exe 1 {sum} 0 https://localhost/b\n")).unwrap();
    for (n, text) in [DOWNLOADER, &old].into_iter().enumerate() {
        let (tool, store) = (h.0.join(format!("uwptool{n}.py")), h.0.join(format!("store{n}")));
        std::fs::write(&tool, text).unwrap();
        for name in ["vcredist/2010/x86", "vb9run.exe"] {
            let all: Vec<_> = (0..12).map(|_| Command::new("python3").arg("-I").arg(concat!(env!("CARGO_MANIFEST_DIR"), "/src/arcade/desk_tool.py"))
                .args(["--put", name]).arg(&file).arg(&store).env("POGUE_UWPTOOL", &tool).env("HOME", &h.0).env("XDG_CACHE_HOME", h.0.join(".cache"))
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap()).collect();
            for p in all {
                let o = p.wait_with_output().unwrap();
                assert!(o.status.success(), "{name}, {n}: {}", String::from_utf8_lossy(&o.stderr));
            }
        }
        let folders = [store.join("vcredist"), h.0.join(".cache/wine/win16")];
        for f in folders {
            let there: Vec<_> = std::fs::read_dir(&f).unwrap().flatten().map(|f| f.path()).collect();
            assert!(there.len() == 1 && std::fs::read(&there[0]).unwrap() == what, "{there:?}");
        }
    }
}

/// Made-up files of the consoles themselves, with a stand-in for the runners' checks.
#[test]
fn the_owners_console_files_come_from_the_desk() {
    let b = Bench::new("own");
    let two = "#!/bin/sh\n[ \"$1\" = bios ] || { echo '[]'; exit; }\necho \"$2\" >> \"$HOME/asked\"\nu=false; grep -aq 'whole$' \"$2\" && u=true
i=$(tail -c 11 \"$2\" | cut -c1-4); printf '[{\"path\":\"%s\",\"name\":\"Europe %s\",\"id\":\"%s\",\"usable\":%s,\"files\":[]}]' \"$2\" \"$i\" \"$i\" $u\n";
    let three = "#!/bin/sh\n[ \"$1\" = firmware ] || { echo '[]'; exit; }\n[ -n \"$2\" ] && tail -c 4 \"$2\" > \"$HOME/software\"
[ -s \"$HOME/software\" ] && echo \"{\\\"version\\\":\\\"$(cat \"$HOME/software\")\\\"}\" || echo '{\"version\":null}'\n";
    let bios = |end: &str| {
        let mut b = vec![0u8; 4 << 20];
        for (i, name) in ["RESET", "ROMDIR", "EXTINFO", "ROMVER"].iter().enumerate() {
            b[0x2700 + i * 16..][..name.len()].copy_from_slice(name.as_bytes());
        }
        b.extend(end.as_bytes());
        b
    };
    let software = |v: &str| [&b"SCEUF\0\0\0"[..], &[0; 200], v.as_bytes()].concat();
    let own = |b: &Bench, name: &str, what: &[u8]| {
        let mut s = b.stock(name, what);
        s.file.kind = FileKind::Own;
        s
    };
    let good = own(&b, "ps2/scph 1.bin", &bios("1111-whole\n"));
    let cut = own(&b, "ps2/scph 2.bin", &bios("2222-cut..\n"));
    let other = own(&b, "ps2/letter.bin", b"something else");
    let newer = own(&b, "ps3/new.pup", &software("4.95"));
    let useless = own(&b, "nds/x.bin", b"not needed");
    let makers = b.stock("ps3/firmware", &software("4.93"));
    let line = format!("runtime v1 {} 0 https://localhost/a\nfirmware 4.93 {} 0 https://localhost/b\n", "a".repeat(64), makers.file.sha256);
    let list = b.stock("list/downloads_ps3.txt", line.as_bytes());
    let all = [&good, &cut, &other, &newer, &useless, &list, &makers];

    // it can't be checked before the console's runner is there
    program(&b.h.data("ps3/runtime/ps3-pogue"), three);
    b.give("one", &[&good]);
    std::thread::sleep(Duration::from_secs(3));
    assert!(b.given().unwrap().own.is_empty() && !b.h.data("ps2/bios.json").exists());

    program(&b.h.data("ps2/runtime/ps2-pogue"), two);
    b.give("two", &all);
    wait("the good ones", || b.given().is_some_and(|f| f.plan == "two" && f.own.len() == 2 && f.step == Step::Done));
    let f = b.given().unwrap();
    let named: Vec<(&str, &str, &str)> = f.own.iter().map(|o| (o.console.as_str(), o.title.as_str(), o.sha256.as_str())).collect();
    assert_eq!(named, [("ps2", "Europe 1111", good.file.sha256.as_str()), ("ps3", "4.95", newer.file.sha256.as_str())]);
    let failed = format!("{:?}", f);
    for s in [&cut, &other, &useless] {
        assert!(failed.contains(&format!("{:?}, why: WrongFile", s.file.name)), "{failed}");
    }
    // the runner saw it by its name; the copy can't be written to
    assert!(std::fs::read_to_string(b.h.0.join("asked")).unwrap().contains("/scph 1.bin"));
    let copy = b.h.data("ps2/bios/1111/scph 1.bin");
    assert!(copy.metadata().unwrap().permissions().readonly());
    // the older one of the maker's didn't take its place, and nothing is left lying about
    assert_eq!(std::fs::read(b.h.0.join("software")).unwrap(), b"4.95");
    assert_eq!(std::fs::read_dir(b.h.data("arcade/files")).unwrap().count(), 0);
    assert!(!std::fs::read_dir(b.h.data("ps2")).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with('.')));

    // the same again: it isn't asked anew; one that was removed here comes back
    let asked = || std::fs::read_to_string(b.h.0.join("asked")).unwrap().lines().count();
    let n = asked();
    b.give("three", &[&good, &newer]);
    wait("nothing to do", || b.given().is_some_and(|f| f.plan == "three" && f.step == Step::Done));
    assert_eq!(asked(), n);
    std::fs::remove_dir_all(b.h.data("ps2/bios")).unwrap();
    b.give("four", &[&good]);
    wait("it is back", || copy.is_file());

    // and what this computer's Pogue could give to a desk
    let said = b.h.pogue(&["--console-files"]).stdout(Stdio::piped()).output().unwrap().stdout;
    let said: serde_json::Value = serde_json::from_slice(&said).unwrap();
    assert_eq!(said, serde_json::json!([{ "console": "ps2", "title": "Europe 1111", "file": copy }]));
}

/// A computer with nothing on it but Pogue, and no way to the internet: the desk alone brings all that a Windows game with a
/// runtime, a Store app, a DOS game and a console's need, and they are played. POGUE_TEST_ONLY is a folder with the real
/// things: runner.tar.xz and its `tag`, dosbox-x.tar.xz, downloads.txt with the files of it by their checksums in `shared`, and
/// two programs, kites.exe (which needs mfc100.dll) and app.exe, that count in save.dat and say in found.txt what they found.
#[test]
#[ignore]
fn a_station_with_only_the_desk() {
    let with = PathBuf::from(std::env::var_os("POGUE_TEST_ONLY").expect("POGUE_TEST_ONLY"));
    let display = std::env::var("DISPLAY").unwrap();
    let long = |what: &str, done: &mut dyn FnMut() -> bool| {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(400), "waited in vain: {what}");
            std::thread::sleep(Duration::from_millis(200));
        }
        eprintln!("{what}: {:.1} s", began.elapsed().as_secs_f32());
    };
    // the owner's computer, with the games
    let own = Home::new("only-desk");
    let shown = |h: &Home, args: &[&str]| { let mut c = h.pogue(args); c.env("DISPLAY", &display).env("XAUTHORITY", std::env::var_os("XAUTHORITY").unwrap_or_default()).env("WINEDEBUG", "-all"); c };
    let run = |h: &Home, args: &[&str]| {
        let o = shown(h, args).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap();
        assert!(o.status.success(), "{args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    let runner = own.data("runners/wine-pogue");
    std::fs::create_dir_all(&runner).unwrap();
    assert!(Command::new("tar").arg("-xf").arg(with.join("runner.tar.xz")).args(["--strip-components=1", "-C"]).arg(&runner).status().unwrap().success());
    let kites = own.data("prefixes/apps/kites/drive_c/Kites");
    std::fs::create_dir_all(&kites).unwrap();
    std::fs::copy(with.join("kites.exe"), kites.join("kites.exe")).unwrap();
    run(&own, &["--test-win-add", kites.join("kites.exe").to_str().unwrap(), own.data("prefixes/apps/kites").to_str().unwrap(), "Kites"]);
    let boats = own.0.join("games/boats");
    std::fs::create_dir_all(&boats).unwrap();
    // creates a file, writes five letters into it, and ends
    let mut com = vec![0xb4, 0x3c, 0x31, 0xc9, 0xba, 0x23, 0x01, 0xcd, 0x21, 0x89, 0xc3, 0xb4, 0x40, 0xb9, 5, 0, 0xba, 0x2c, 0x01, 0xcd, 0x21, 0xb4, 0x3e, 0xcd, 0x21, 0xb8, 0, 0x4c, 0xcd, 0x21];
    com.resize(0x23, 0x90);
    com.extend(b"SAVE.DAT\0saved");
    std::fs::write(boats.join("BOATS.COM"), com).unwrap();
    run(&own, &["--test-win-add", boats.join("BOATS.COM").to_str().unwrap(), own.data("prefixes/retro").to_str().unwrap(), "Boats"]);
    let package = own.0.join("package");
    std::fs::create_dir_all(package.join("Assets")).unwrap();
    std::fs::copy(with.join("app.exe"), package.join("app.exe")).unwrap();
    std::fs::write(package.join("AppxManifest.xml"), r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10">
<Identity Name="Made.Up.App" Publisher="CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US" Version="1.0.0.0" ProcessorArchitecture="x64"/>
<Properties><DisplayName>Made up</DisplayName><PublisherDisplayName>Nobody</PublisherDisplayName><Logo>Assets/logo.png</Logo></Properties>
<Dependencies><TargetDeviceFamily Name="Windows.Universal" MinVersion="10.0.0.0" MaxVersionTested="10.0.0.0"/>
<PackageDependency Name="Microsoft.VCLibs.140.00" MinVersion="14.0.0.0" Publisher="CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"/></Dependencies>
<Applications><Application Id="App" Executable="app.exe" EntryPoint="Made.Up"><uap:VisualElements DisplayName="Made up" Square150x150Logo="Assets/logo.png" Square44x44Logo="Assets/logo.png" Description="Made up" BackgroundColor="transparent"/></Application></Applications></Package>"#).unwrap();
    eprintln!("{}", run(&own, &["--test-app-add", package.to_str().unwrap()]));
    let list: serde_json::Value = serde_json::from_str(&run(&own, &["--games-for-stations"])).unwrap();
    let ids: Vec<String> = list.as_array().unwrap().iter().map(|g| g["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(ids.len(), 4, "{list}");

    // the station, and the desk
    let h = Home(std::env::temp_dir().join(format!("pogue-arcade-only-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&h.0);
    std::fs::create_dir_all(h.data("bin")).unwrap();
    std::fs::create_dir_all(h.0.join("run")).unwrap();
    std::fs::set_permissions(h.0.join("run"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_pogue"), h.data("bin/pogue")).unwrap();
    let mut c = h.installed();
    c.env("DISPLAY", &display).env("WINEDEBUG", "-all").stderr(std::fs::File::create(with.join("station.log")).unwrap());
    let mut s = h.station_of(c);
    let desk = Console::open(&own.0.join("desk"), "Desk", std::sync::Arc::new(|| {})).unwrap();
    let said = s.order("pair");
    let (code, port) = said.split_once(' ').unwrap();
    desk.pair(&format!("127.0.0.1:{port}"), code).unwrap();
    let b = Bench { s, desk, h };
    long("its parts", &mut || b.view().parts.is_some());
    let tag = std::fs::read_to_string(with.join("tag")).unwrap();
    b.send("parts", vec![b.package("wine-pogue", tag.trim(), &with.join("runner.tar.xz")), b.package("dosbox-x", "dosbox-x-2026.12.01-pogue7", &with.join("dosbox-x.tar.xz")), b.package("nds/runtime", "v1", &own.0.join("srv/nds.tar"))]);
    long("what games run on", &mut || b.view().status.and_then(|s| s.update).is_some_and(|u| { assert!(u.step != Step::Failed, "{u:?}"); u.plan == "parts" && u.step == Step::Done }));
    let text = std::fs::read_to_string(with.join("downloads.txt")).unwrap();
    let stock = |name: &str, version: &str, path: PathBuf| {
        let (sha256, size) = pogue_arcade_protocol::update::sha256(&path).unwrap();
        Stock { file: SharedFile { sha256, size, name: name.into(), version: version.into(), kind: FileKind::Published }, path }
    };
    let mut files = vec![stock("list/downloads.txt", "", with.join("downloads.txt"))];
    files.extend(text.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).filter(|l| l.len() > 3 && with.join("shared").join(l[2]).is_file()).map(|l| stock(l[0], l[1], with.join("shared").join(l[2]))));
    b.give("files", &files.iter().collect::<Vec<_>>());
    long("their files", &mut || b.given().is_some_and(|f| { assert!(f.step != Step::Failed, "{f:?}"); f.plan == "files" && f.step == Step::Done }));
    let loads = ids.iter().enumerate().map(|(i, id)| {
        let file = own.0.join(format!("{i}.pogue"));
        run(&own, &["--bundle", "--for-stations", file.to_str().unwrap(), id]);
        let (sha256, size) = pogue_arcade_protocol::update::sha256(&file).unwrap();
        Load { bundle: Bundle { sha256, size, title: id.clone() }, file }
    }).collect();
    assert!(b.desk.send_games(&b.view().key, "games", loads));
    long("the games", &mut || b.view().status.and_then(|s| s.contents).is_some_and(|c| { assert!(c.failed.is_empty(), "{c:?}"); c.plan == "games" && c.step == Step::Done }));
    let ready = || b.view().status.and_then(|s| s.games_ready).unwrap_or_default();
    long("they are ready", &mut || ready().of >= 2 && ready().done == ready().of && !ready().waits);
    assert!(ready().failed.is_empty(), "{:?}", ready());

    // two visitors, who each play everything twice
    let id = |start: &str| ids.iter().find(|i| i.starts_with(start) && !i.contains("oats")).unwrap().clone();
    let app = ids.iter().find(|i| !i.contains(':')).unwrap().clone();
    let boats = b.desk.stations()[0].games.clone().unwrap().iter().find(|g| g.title == "Boats").unwrap().id.clone();
    for visitor in 0..2 {
        assert!(b.desk.give(&b.view().key, None, pogue_arcade_protocol::message::Command::NewSession { secs: 900 }));
        long("a session", &mut || b.view().status.is_some_and(|s| s.state == pogue_arcade_protocol::message::State::Playing));
        let session = b.h.session().unwrap();
        for time in 0..2 {
            for (what, game) in [("Windows", id("win:")), ("Store", app.clone()), ("DOS", boats.clone())] {
                let began = Instant::now();
                let o = shown(&b.h, &["--run", &game, "--from-gui"]).stderr(Stdio::piped()).output().unwrap();
                eprintln!("{what}, visitor {visitor}, time {time}: {:.1} s {}", began.elapsed().as_secs_f32(), o.status);
                if !o.status.success() {
                    let records = all_in(&b.h.data("arcade/play"), &[]);
                    eprintln!("{}", records.values().map(|r| String::from_utf8_lossy(&r.0).to_string()).collect::<String>());
                    all_in(&b.h.data("logs"), &[]).into_iter().for_each(|(f, l)| eprintln!("{}: {}", f.display(), String::from_utf8_lossy(&l.0).chars().take(1500).collect::<String>()));
                }
                let found: Vec<String> = kept(&session, "found.txt").iter().filter(|f| f.to_string_lossy().contains("LocalState") == (what == "Store")).map(|f| std::fs::read_to_string(f).unwrap()).collect();
                match what {
                    "DOS" => assert!(kept(&session, "SAVE.DAT").iter().any(|f| std::fs::read(f).unwrap() == b"saved"), "{o:?}"),
                    _ => {
                        eprintln!("  {found:?}");
                        assert!(found.len() == 1 && found[0].starts_with(&time.to_string()), "{o:?}");
                    }
                }
            }
        }
        let mut game = b.h.play();
        long("the console's game", &mut || b.h.count(&session.join("nds/data")) > 5);
        assert!(b.desk.give(&b.view().key, None, pogue_arcade_protocol::message::Command::EndSession));
        game.wait().unwrap();
        long("the end", &mut || b.h.session().is_none());
    }

    // and a customer, who goes on where they were
    let mia = b.desk.customers().add("Mia").unwrap();
    for visit in 0..2 {
        long("given", &mut || b.desk.give_to(&b.view().key, "", 900, &mia, false, false).is_ok());
        long("a session", &mut || b.view().status.is_some_and(|s| s.state == pogue_arcade_protocol::message::State::Playing));
        let session = b.h.session().unwrap();
        for (what, game) in [("Windows", id("win:")), ("Store", app.clone()), ("DOS", boats.clone())] {
            let there = kept(&session, "SAVE.DAT").len();
            let o = shown(&b.h, &["--run", &game, "--from-gui"]).stderr(Stdio::piped()).output().unwrap();
            assert!(o.status.success(), "{what}: {o:?}");
            let found: Vec<String> = kept(&session, "found.txt").iter().filter(|f| f.to_string_lossy().contains("LocalState") == (what == "Store")).map(|f| std::fs::read_to_string(f).unwrap()).collect();
            eprintln!("{what}, visit {visit}: {found:?}");
            match what {
                "DOS" => assert_eq!(there, visit),
                _ => assert!(found.len() == 1 && found[0].starts_with(&visit.to_string())),
            }
        }
        assert!(b.desk.give(&b.view().key, None, pogue_arcade_protocol::message::Command::EndSession));
        long("the end", &mut || b.h.session().is_none());
        long("the desk has them", &mut || b.desk.customers().saves(&mia).len() == 3 && b.view().status.and_then(|s| s.saves).is_some_and(|s| s.waiting.is_empty()));
        b.desk.customers().each_save(&mia, |s, at| {
            eprintln!("{}: {}", s.game, s.files.iter().map(|f| format!("{} ({})", f.path, std::fs::metadata(at(f)).unwrap().len())).collect::<Vec<_>>().join(", "));
            Ok(())
        }).unwrap();
    }
}

// ------------------------------------------------------------------------------------------ what the desk fetches from here

use pogue_arcade_protocol::files::Put;
use pogue_arcade_protocol::message::{Give, GiveKind};
use pogue_arcade_protocol::pull::{Doing, Fetches, Listing};

#[derive(Default)]
struct Fetched {
    dir: PathBuf,
    all: std::sync::Mutex<Vec<Give>>,
}

impl Fetches for Fetched {
    fn here(&self, g: &Give) -> bool {
        self.all.lock().unwrap().iter().any(|a| a.sha256 == g.sha256)
    }
    fn take(&self, g: &Give, path: &Path) -> Put {
        let to = if g.kind == GiveKind::Game { "game.pogue".into() } else { self.dir.join(&g.sha256) };
        std::fs::rename(path, self.dir.join(to)).unwrap();
        self.all.lock().unwrap().push(g.clone());
        Put::Done
    }
}

impl Bench {
    fn list(&self) -> Vec<Give> {
        let key = self.view().key;
        self.desk.ask_gives(&key);
        wait("a list", || matches!(self.desk.given_by(&key), Some(Listing::There(_))));
        let Some(Listing::There(l)) = self.desk.given_by(&key) else { panic!() };
        l.to_vec()
    }
}

impl Home {
    /// A computer where nothing is.
    fn empty(name: &str) -> Home {
        use std::os::unix::fs::PermissionsExt;
        let h = Home(std::env::temp_dir().join(format!("pogue-arcade-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        std::fs::create_dir_all(h.0.join("run")).unwrap();
        std::fs::set_permissions(h.0.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        h
    }
    fn says(&self, args: &[&str]) -> String {
        let o = self.pogue(args).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap();
        assert!(o.status.success(), "{args:?}: {o:?}");
        String::from_utf8(o.stdout).unwrap()
    }
    fn json(&self, args: &[&str]) -> serde_json::Value {
        serde_json::from_str(&self.says(args)).unwrap()
    }
    /// Lay a file as it was published where Pogue keeps such files, or in the cache of `key`.
    fn keep(&self, key: Option<&str>, name: &str, version: &str, file: &Path) -> String {
        let sum = pogue_arcade_protocol::update::sha256(file).unwrap().0;
        let dir = key.map_or_else(|| self.data("given"), |k| self.0.join(ours(".cache/pogue")).join(k));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(file, dir.join(&sum)).unwrap();
        if key.is_none() {
            let at = dir.join("kept.json");
            let mut all: serde_json::Value = std::fs::read(&at).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or(serde_json::json!({}));
            all[name] = serde_json::json!({ "version": version, "sha256": sum });
            std::fs::write(at, all.to_string()).unwrap();
        }
        sum
    }
}

/// What is kept was made by a delta: a station never offers that as the published file, nor under its checksum, and what the desk
/// sends goes in place there and in the Pogue at the desk as ever.
#[test]
fn what_a_delta_made_is_no_published_file() {
    let b = Bench::new("made");
    let made = |h: &Home, name: &str, version: &str, published: &str| {
        let (given, contents) = (h.data("given"), "c".repeat(64));
        std::fs::create_dir_all(&given).unwrap();
        std::fs::write(given.join(format!("{contents}.zst")), "packed here").unwrap();
        std::fs::write(given.join("kept.json"), serde_json::json!({ name: { "version": version, "sha256": published, "contents": contents } }).to_string()).unwrap();
        let _ = std::fs::remove_file(given.join(published));
    };
    let first = pogue_arcade_protocol::update::sha256(&b.h.0.join("srv/nds.tar")).unwrap().0;
    made(&b.h, "nds/runtime", "v1", &first);
    let _ = std::fs::remove_file(b.h.0.join(ours(".cache/pogue/nds")).join(&first));
    let got = std::sync::Arc::new(Fetched { dir: b.h.0.join("got"), ..Fetched::default() });
    b.desk.takes(&b.h.0.join("desk/pull"), got).unwrap();
    let all = b.list();
    let nds = all.iter().find(|g| g.name == "nds/runtime").unwrap();
    assert_eq!((nds.version.as_str(), nds.sha256.as_str(), nds.size), ("v1", "", 0));
    assert!(!all.iter().any(|g| g.sha256 == "c".repeat(64)), "{all:?}");
    // the desk has the published ones
    let second = b.h.archive("nds2", &[("melonds-pogue", &format!("{FAKE}# the second\n"))]);
    b.send("next", vec![b.package("nds/runtime", "v2", &second)]);
    assert_eq!((b.end("next"), b.runner()), ((Step::Done, None), "new"));

    let desk = Home::new("made-desk");
    made(&desk, "nds/runtime", "v1", &first);
    let (sum, size) = pogue_arcade_protocol::update::sha256(&second).unwrap();
    std::fs::write(desk.0.join("srv/nds.list"), format!("runtime v2 {sum} 0 {}\n", second.display())).unwrap();
    let lay = desk.0.join("lay");
    let takes = || {
        std::fs::create_dir_all(&lay).unwrap();
        std::fs::copy(&second, lay.join(&sum)).unwrap();
        std::fs::write(lay.join("files.json"), serde_json::json!([{ "sha256": sum, "size": size, "name": "nds/runtime", "version": "v2", "own": false }]).to_string()).unwrap();
        let said = desk.says(&["--take-files", lay.to_str().unwrap()]);
        serde_json::from_str::<serde_json::Value>(said.lines().next().unwrap()).unwrap()["how"].as_str().unwrap().to_string()
    };
    // (what is there stays, whatever its version)
    assert_eq!(takes(), "here");
    std::fs::remove_dir_all(desk.data("nds/runtime")).unwrap();
    assert_eq!(takes(), "done");
    assert!(std::fs::read_to_string(desk.data("nds/runtime/melonds-pogue")).unwrap().ends_with("# the second\n"));
}

/// One computer has everything; a new Pogue at the desk gets it from there, with no internet on either side.
#[test]
fn a_new_pogue_at_the_desk_gets_everything_from_a_station() {
    let b = Bench::new("gives");
    let h = &b.h;
    let made = |name: &str, text: &[u8]| {
        let f = h.0.join("srv").join(name);
        std::fs::write(&f, text).unwrap();
        f
    };
    // wine-pogue, with a framework, a runtime and one for old games
    let tar = {
        let dir = h.0.join("srv/w");
        program(&dir.join("wine-12.0-pogue21/bin/wine"), "#!/bin/sh\n");
        program(&dir.join("wine-12.0-pogue21/bin/wineserver"), "#!/bin/sh\n");
        program(&dir.join("wine-12.0-pogue21/share/wine/uwp/uwptool.py"), DOWNLOADER);
        let tar = h.0.join("srv/wine.tar.xz");
        assert!(Command::new("tar").arg("-cJf").arg(&tar).arg("-C").arg(&dir).arg("wine-12.0-pogue21").status().unwrap().success());
        tar
    };
    let runner = h.data("runners/wine-pogue");
    program(&runner.join("bin/wine"), "#!/bin/sh\n");
    program(&runner.join("share/wine/uwp/uwptool.py"), DOWNLOADER);
    std::fs::write(runner.join("INSTALLED_TAG"), "12.0-pogue21").unwrap();
    h.keep(None, "wine-pogue", "12.0-pogue21", &tar);
    let sum = |f: &Path| pogue_arcade_protocol::update::sha256(f).unwrap().0;
    let (framework, runtime, old) = (made("fw", b"a framework"), made("rt", b"a runtime"), made("old", b"for old games"));
    h.keep(None, "framework/Some.Thing/x64", "1.2", &framework);
    let store = h.0.join(ours(".local/share/wine-pogue/frameworks"));
    std::fs::create_dir_all(store.join("vcredist")).unwrap();
    std::fs::write(store.join("Some.Thing_x64"), "1.2").unwrap();
    std::fs::copy(&runtime, store.join("vcredist/vcredist-2010-x86-10.0.exe")).unwrap();
    std::fs::create_dir_all(h.0.join(ours(".cache/wine/win16"))).unwrap();
    std::fs::copy(&old, h.0.join(ours(".cache/wine/win16/vb9run.exe"))).unwrap();
    std::fs::create_dir_all(h.0.join(ours(".cache/wine-pogue"))).unwrap();
    let line = |name: &str, v: &str, f: &Path| format!("{name} {v} {} 0 https://localhost/{name}\n", sum(f));
    std::fs::write(h.0.join(ours(".cache/wine-pogue/downloads.txt")), line("framework/Some.Thing/x64", "1.2", &framework) + &line("vcredist/2010/x86", "10.0", &runtime) + &line("vb9run.exe", "1", &old)).unwrap();
    // Android as the offline installer leaves it; a console's own software that is ready for the first game; a BIOS brought along
    let mut list = String::new();
    for n in ["runtime", "system", "vendor", "addon/ndk", "addon/houdini"] {
        let f = made(&format!("android-{}", n.replace('/', "-")), format!("made up: {n}").as_bytes());
        h.keep(Some("android"), n, "1", &f);
        list += &line(n, "1", &f);
    }
    std::fs::write(h.0.join(ours(".cache/pogue/android/downloads_waydroid.txt")), &list).unwrap();
    let ps3 = h.archive("ps3-made-up", &[("ps3-pogue", "#!/bin/sh\n[ \"$1\" = firmware ] && [ -n \"$2\" ] && { cp \"$2\" \"$HOME/firmware\"; echo '{}'; exit; }\necho '[]'\n")]);
    let software = made("pup", b"made-up software");
    h.keep(Some("ps3"), "runtime", "v1", &ps3);
    h.keep(Some("ps3"), "firmware", "4.93", &software);
    std::fs::write(h.0.join(ours(".cache/pogue/ps3/downloads_ps3.txt")), line("runtime", "v1", &ps3) + &line("firmware", "4.93", &software)).unwrap();
    let mut bios = vec![0u8; 4 << 20];
    for (i, name) in ["RESET", "ROMDIR", "EXTINFO", "ROMVER"].iter().enumerate() {
        bios[0x2700 + i * 16..][..name.len()].copy_from_slice(name.as_bytes());
    }
    std::fs::create_dir_all(h.0.join(ours(".cache/pogue/ps2/own"))).unwrap();
    std::fs::write(h.0.join(ours(".cache/pogue/ps2/own/made up.bin")), &bios).unwrap();
    // the console that was set up while its own list was at hand is kept too
    std::fs::create_dir_all(h.0.join(ours(".cache/pogue/nds"))).unwrap();
    std::fs::copy(h.0.join("srv/nds.list"), h.0.join(ours(".cache/pogue/nds/downloads_nds.txt"))).unwrap();

    let got = std::sync::Arc::new(Fetched { dir: h.0.join("got"), ..Fetched::default() });
    std::fs::create_dir_all(&got.dir).unwrap();
    b.desk.takes(&h.0.join("desk/pull"), got.clone()).unwrap();
    let all = b.list();
    let names: Vec<&str> = all.iter().filter(|g| !g.sha256.is_empty()).map(|g| g.name.as_str()).collect();
    for n in ["pogue", "wine-pogue", "framework/Some.Thing/x64", "vcredist/2010/x86", "vb9run.exe", "list/downloads.txt", "list/downloads_waydroid.txt", "list/downloads_ps3.txt",
              "android/runtime", "android/system", "android/vendor", "android/addon/ndk", "android/addon/houdini", "ps3/runtime", "ps3/firmware", "ps2/made_up.bin", "nds/runtime"] {
        assert!(names.contains(&n), "{n}: {names:?}");
    }
    let game = all.iter().find(|g| g.kind == GiveKind::Game).unwrap();
    assert_eq!((game.name.as_str(), game.title.as_str(), game.runs_on.as_str()), ("nds:id-1", "A game", "nds"));
    assert!(b.desk.pull(&b.view().key, all.clone()));
    wait("everything", || b.desk.pulling().is_some_and(|p| p.doing == Doing::Done));
    assert_eq!(b.desk.pulling().unwrap().failed, []);

    // nobody's saves are in the game
    let z = zip::ZipArchive::new(std::fs::File::open(got.dir.join("game.pogue")).unwrap()).unwrap();
    assert!(!z.file_names().flatten().any(|n| n.contains("save") || n.contains("shared")), "{:?}", z.file_names().flatten().collect::<Vec<_>>());

    let new = Home::empty("gets");
    let state = new.json(&["--desk-state"]);
    assert_eq!((state["station"].as_bool(), state["own_prefixes"].as_bool(), state["runner"].as_bool()), (Some(false), Some(false), Some(false)));
    new.says(&["--own-prefixes"]);
    assert_eq!(new.json(&["--desk-state"])["own_prefixes"], true);
    let files: Vec<serde_json::Value> = got.all.lock().unwrap().iter().filter(|g| g.kind != GiveKind::Game)
        .map(|g| serde_json::json!({ "sha256": g.sha256, "size": g.size, "name": g.name, "version": g.version, "own": g.kind == GiveKind::Own })).collect();
    let lay = || {
        let _ = std::fs::remove_dir_all(new.0.join("lay"));
        std::fs::create_dir_all(new.0.join("lay")).unwrap();
        for f in &files {
            let s = f["sha256"].as_str().unwrap();
            std::fs::copy(got.dir.join(s), new.0.join("lay").join(s)).unwrap();
        }
        std::fs::write(new.0.join("lay/files.json"), serde_json::to_vec(&files).unwrap()).unwrap();
        let said = new.says(&["--take-files", new.0.join("lay").to_str().unwrap()]);
        let how: BTreeMap<String, String> = said.lines().filter(|l| l.starts_with('{')).map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            let name = files.iter().find(|f| f["sha256"] == v["sha256"]).unwrap()["name"].as_str().unwrap().to_string();
            (name, format!("{} {}", v["how"].as_str().unwrap(), v["why"].as_str().unwrap()).trim().to_string())
        }).collect();
        assert_eq!(how.len(), files.len());
        how
    };
    let how = lay();
    for (n, h) in &how {
        // (the BIOS waits for the console's runner, which this made-up station has none of)
        let want = if n == "pogue" { "here" } else if n == "ps2/made_up.bin" { "later" } else { "done" };
        assert!(h.starts_with(want), "{n}: {h}");
    }
    let read = |p: &str| std::fs::read(new.0.join(ours(p))).unwrap_or_default();
    assert_eq!(read(".local/share/wine-pogue/frameworks/vcredist/vcredist-2010-x86-10.0.exe"), b"a runtime");
    assert_eq!(read(".cache/wine/win16/vb9run.exe"), b"for old games");
    assert!(new.data("nds/runtime/melonds-pogue").is_file());
    assert_eq!(read("firmware"), b"made-up software");
    assert_eq!(read(&format!(".cache/pogue/android/{}", sum(&h.0.join("srv/android-system")))), b"made up: system");
    // a second time changes nothing
    assert!(lay().iter().all(|(n, h)| h == "here" || n == "ps2/made_up.bin"));

    let game = got.dir.join("game.pogue");
    let went = new.json(&["--take-game", game.to_str().unwrap()]);
    assert_eq!((went["how"].as_str(), went["ids"][0].as_str()), (Some("done"), Some("nds:id-1")), "{went}");
    assert_eq!(new.json(&["--take-game", game.to_str().unwrap()])["ids"][0], "nds:id-1");
    let list = new.json(&["--games-for-stations"]);
    assert_eq!((list.as_array().unwrap().len(), list[0]["title"].as_str()), (1, Some("A game")));
    // this Pogue has them as they came, too: it could be the next one that gives
    let lists = new.says(&["--desk-lists"]);
    assert!(lists.contains("android/system") && lists.contains("ps3/firmware") && lists.contains("nds/runtime"));
    // nobody went online
    assert!(!h.0.join("online").exists() && !new.0.join("online").exists());

    // a computer that is a station takes nothing this way
    assert!(Command::new("cp").arg("-r").arg(h.0.join(ours(".config/pogue/arcade"))).arg(new.0.join(ours(".config/pogue/"))).status().unwrap().success());
    assert_eq!(new.json(&["--desk-state"])["station"], true);
    assert_eq!(new.json(&["--take-game", game.to_str().unwrap()])["how"], "failed");
    let refused = |a: &[&str]| !new.pogue(a).status().unwrap().success();
    assert!(refused(&["--games-for-stations"]) && refused(&["--bundle", "--for-stations", "/dev/null", "nds:id-1"]) && refused(&["--own-prefixes"]));
    assert!(!new.pogue(&["--take-files", new.0.join("lay").to_str().unwrap()]).status().unwrap().success());
}

/// A runner that names a game after its folder, and is slow to find that there is none in one called "slow".
const NAMES: &str = r#"#!/bin/bash
case "$1" in
  info) n=$(basename "$2"); case "$n" in slow*) touch "$HOME/waits"; until [ -e "$HOME/go" ]; do sleep 0.02; done; echo '[]' ;;
        *) printf '[{"path":"%s","name":"%s","id":"%s","system":"nds"}]\n' "$2" "$n" "$n" ;; esac ;;
  *) echo '[]' ;;
esac
"#;

/// Pogue's window is open while the desk hands over games, and the owner adds one: when what the desk brought doesn't work, only that goes.
#[test]
fn a_failed_take_leaves_what_the_owner_adds() {
    let from = Home::new("mixed-from");
    let bundle = from.0.join("a.pogue");
    from.says(&["--bundle", bundle.to_str().unwrap(), "nds:id-1"]);
    // the same with a second game, in which there is none
    let two = from.0.join("two.pogue");
    let mut z = zip::ZipArchive::new(std::fs::File::open(&bundle).unwrap()).unwrap();
    let mut out = zip::ZipWriter::new(std::fs::File::create(&two).unwrap());
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut data = vec![];
        std::io::Read::read_to_end(&mut f, &mut data).unwrap();
        if let Some(mut m) = name.ends_with(".json").then(|| serde_json::from_slice::<serde_json::Value>(&data).unwrap()).filter(|m| m["folders"].is_array()) {
            let (mut folder, mut game) = (m["folders"][0].clone(), m["games"][0].clone());
            folder["dir"] = "folders/1/".into();
            (game["id"], game["title"], game["folder"], m["games"][0]["title"]) = ("nds:slow".into(), "Slow".into(), 1.into(), "First".into());
            m["folders"].as_array_mut().unwrap().push(folder);
            m["games"].as_array_mut().unwrap().push(game);
            data = serde_json::to_vec(&m).unwrap();
        }
        let plain = zip::write::SimpleFileOptions::default();
        if let Some(rest) = name.strip_prefix("folders/0/") {
            out.start_file(format!("folders/1/{rest}"), plain).unwrap();
            out.write_all(&data).unwrap();
        }
        out.start_file(name, plain).unwrap();
        out.write_all(&data).unwrap();
    }
    out.finish().unwrap();
    let h = Home::new("mixed");
    std::fs::remove_file(h.data("nds/games.json")).unwrap();
    program(&h.data("nds/runtime/melonds-pogue"), NAMES);
    let take = h.pogue(&["--take-game", two.to_str().unwrap()]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    wait("the second game", || h.0.join("waits").exists());
    let games = || std::fs::read_to_string(h.data("nds/games.json")).unwrap_or_default();
    assert!(games().contains("first"), "{}", games());
    let mine = h.0.join(ours("Games/Pogue/Nintendo DS/mine"));
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("game"), "the owner's").unwrap();
    h.says(&["--test-nds-add", mine.to_str().unwrap()]);
    std::fs::write(h.0.join("go"), "").unwrap();
    let o = take.wait_with_output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("\"failed\""), "{o:?}");
    assert!(mine.join("game").is_file() && games().contains("mine") && !games().contains("first"), "{}", games());
    let left: Vec<_> = std::fs::read_dir(h.0.join(ours("Games/Pogue/Nintendo DS"))).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["mine"]);
}

/// The window, and a Pogue that the desk has started, at the same moment: no game and no part of a runner is lost.
#[test]
fn several_at_once() {
    let h = Home::new("at-once");
    program(&h.data("nds/runtime/melonds-pogue"), NAMES);
    let all: Vec<Child> = (0..8).map(|i| {
        let d = h.0.join(format!("games/number-{i}"));
        std::fs::create_dir_all(&d).unwrap();
        h.pogue(&["--test-nds-add", d.to_str().unwrap()]).stderr(Stdio::null()).spawn().unwrap()
    }).collect();
    assert!(all.into_iter().all(|mut c| c.wait().unwrap().success()));
    let games = std::fs::read_to_string(h.data("nds/games.json")).unwrap();
    assert!((0..8).all(|i| games.contains(&format!("number-{i}"))), "{games}");
    for round in 0..3 {
        let _ = std::fs::remove_dir_all(h.data("nds/runtime"));
        let all: Vec<Child> = (0..6).map(|_| h.pogue(&["--test-nds-setup"]).stderr(Stdio::piped()).spawn().unwrap()).collect();
        for c in all {
            let o = c.wait_with_output().unwrap();
            assert!(o.status.success(), "{round}: {o:?}");
        }
        assert!(h.data("nds/runtime/melonds-pogue").is_file());
        let left = std::fs::read_dir(h.data("nds")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".runtime")).count();
        assert_eq!(left, 0);
    }
    // wine-pogue, and what it unpacks
    let top = Path::new("wine-12.0-pogue21");
    let wine = h.archive("wine", &[(&top.join("bin/wine").to_string_lossy(), "#!/bin/sh\n"), (&top.join("share/wine/uwp/uwptool.py").to_string_lossy(), TOOL)]);
    let electron = h.0.join("srv/electron.zip");
    std::fs::write(&electron, "v45.9.0\n").unwrap();
    let files = [("wine-pogue", "12.0-pogue21", &wine), ("electron", "45.9.0", &electron)].map(|(name, version, f)| (name, version, f, pogue_arcade_protocol::update::sha256(f).unwrap()));
    let all: Vec<Child> = (0..5).map(|i| {
        let d = h.0.join(format!("lay-{i}"));
        std::fs::create_dir_all(&d).unwrap();
        files.iter().for_each(|f| drop(std::fs::copy(f.2, d.join(&f.3.0)).unwrap()));
        let list: Vec<_> = files.iter().map(|f| serde_json::json!({ "sha256": f.3.0, "size": f.3.1, "name": f.0, "version": f.1, "own": false })).collect();
        std::fs::write(d.join("files.json"), serde_json::to_vec(&list).unwrap()).unwrap();
        h.pogue(&["--take-files", d.to_str().unwrap()]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
    }).collect();
    for c in all {
        let o = c.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(said.lines().filter(|l| l.starts_with('{')).all(|l| l.contains("\"done\"") || l.contains("\"here\"")) && said.matches("sha256").count() == 2, "{o:?}");
    }
    let electrons: Vec<_> = std::fs::read_dir(h.0.join(ours(".local/share/wine-pogue/electron"))).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(electrons, ["45.9.0-x64"]);
    assert_eq!(h.json(&["--desk-state"])["runner"], true);
}

/// A game of the owner's own in the folder of one that came from a desk: it stays when that one is removed.
#[test]
fn the_owners_game_in_a_sent_ones_folder() {
    let h = Home::new("owngames");
    let bundle = h.0.join("a.pogue");
    let o = h.pogue(&["--bundle", bundle.to_str().unwrap(), "nds:id-1"]).stderr(Stdio::piped()).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    let other = Home::new("owngames-to");
    std::fs::remove_file(other.data("nds/games.json")).unwrap();
    let mut s = other.station();
    let file = other.data("nds/games.json");
    let place = |s: &mut Station| {
        s.order(&format!("install {}", bundle.display()));
        let all: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        (PathBuf::from(all["id-1"]["path"].as_str().unwrap()), all)
    };
    let (at, mut all) = place(&mut s);
    // (the game is that folder)
    let mine = at.join("mine.nds");
    std::fs::write(&mine, "x").unwrap();
    all["id-2"] = serde_json::json!({ "path": mine, "name": "Mine", "title_id": "MINE" });
    std::fs::write(&file, all.to_string()).unwrap();
    s.order("remove nds:id-1");
    assert!(mine.exists());
    let left: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert!(left["id-1"].is_null() && !left["id-2"].is_null(), "{left}");
    // with nothing else in it, its folder goes, and not to anybody's Trash
    let (again, _) = place(&mut s);
    assert!(again.is_dir() && again != at, "{}", again.display());
    s.order("remove nds:id-1");
    assert!(!again.exists() && mine.exists() && !other.0.join(".local/share/Trash/files").join(again.file_name().unwrap()).exists());
}

/// The owner's own things of every kind, at any depth, in the folder of a game that came from a desk: only what came with the
/// game is deleted, and nothing at all of a folder that nobody noted it for.
#[test]
fn the_owners_files_in_a_sent_ones_folder() {
    let h = Home::new("sent-own");
    let bundle = h.0.join("a.pogue");
    let o = h.pogue(&["--bundle", bundle.to_str().unwrap(), "nds:id-1"]).stderr(Stdio::piped()).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    let other = Home::new("sent-own-to");
    std::fs::remove_file(other.data("nds/games.json")).unwrap();
    let mut s = other.station();
    let install = |s: &mut Station| {
        wait("the station has time", || s.order(&format!("install {}", bundle.display())) != "Later");
        let all: serde_json::Value = serde_json::from_slice(&std::fs::read(other.data("nds/games.json")).unwrap()).unwrap();
        PathBuf::from(all["id-1"]["path"].as_str().unwrap())
    };
    let deep = ["", "a", "deep/er", "saves", "docs", "Boats"];
    let files = ["thesis.pdf", "novel.txt", "me.jpg", "wedding.mp4", "photos.zip", "mine.nds", "boats.exe", "list", "1.sav"];
    for round in 0..18usize {
        let at = install(&mut s);
        assert!(at.join("game").is_file(), "{}", at.display());
        let theirs: Vec<PathBuf> = (0..round % 4 + 1).map(|i| at.join(deep[(round * 5 + i) % deep.len()]).join(files[(round * 7 + i * 2) % files.len()])).collect();
        for f in &theirs {
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, f.display().to_string()).unwrap();
        }
        assert_eq!(s.order("remove nds:id-1"), "Ok(())");
        assert!(!at.join("game").exists(), "{round}");
        theirs.iter().for_each(|f| assert_eq!(std::fs::read_to_string(f).unwrap_or_default(), f.display().to_string()));
    }
    let at = install(&mut s);
    std::fs::remove_dir_all(other.data("put-there")).unwrap();
    // (the desk is told, now and when it asks again, until the owner has removed it)
    for _ in 0..2 {
        let said = s.order("remove nds:id-1");
        assert!(said.starts_with("Err") && said.contains("so it stays"), "{said}");
    }
    assert!(at.join("game").is_file() && !std::fs::read_to_string(other.data("nds/games.json")).unwrap().contains("id-1"));
    // (what was played there is in the Trash)
    let bin = other.0.join(".local/share/Trash/files/id");
    assert!(bin.join("count").is_file() && !other.data("nds/data/saves/id").exists());
}

/// The folder was the sent game's once; the owner has put it away and made one of the same name.
#[test]
fn another_folder_in_a_sent_ones_place() {
    let h = Home::new("sent-place");
    let bundle = h.0.join("a.pogue");
    let o = h.pogue(&["--bundle", bundle.to_str().unwrap(), "nds:id-1"]).stderr(Stdio::piped()).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    let other = Home::new("sent-place-to");
    std::fs::remove_file(other.data("nds/games.json")).unwrap();
    let mut s = other.station();
    s.order(&format!("install {}", bundle.display()));
    let all: serde_json::Value = serde_json::from_slice(&std::fs::read(other.data("nds/games.json")).unwrap()).unwrap();
    let at = PathBuf::from(all["id-1"]["path"].as_str().unwrap());
    std::fs::rename(&at, at.with_file_name("put away")).unwrap();
    std::fs::create_dir(&at).unwrap();
    std::fs::write(at.join("my own.txt"), "x").unwrap();
    s.order("remove nds:id-1");
    assert!(at.join("my own.txt").exists(), "deleted for good, though this Pogue never made it");
}

/// A station with the game from the desk: (the desk's home, the station's, the station, the game's folder).
fn sent_game(name: &str) -> (Home, Home, Station, PathBuf) {
    let h = Home::new(&format!("{name}-from"));
    std::fs::write(h.0.join("games/a/map.dat"), "as it came").unwrap();
    let bundle = h.0.join("a.pogue");
    let o = h.pogue(&["--bundle", bundle.to_str().unwrap(), "nds:id-1"]).stderr(Stdio::piped()).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    let other = Home::new(name);
    std::fs::remove_file(other.data("nds/games.json")).unwrap();
    let mut s = other.station();
    wait("the station has time", || s.order(&format!("install {}", bundle.display())) != "Later");
    let all: serde_json::Value = serde_json::from_slice(&std::fs::read(other.data("nds/games.json")).unwrap()).unwrap();
    let at = PathBuf::from(all["id-1"]["path"].as_str().unwrap());
    (h, other, s, at)
}

/// Everything in this home that still has these words in it, the Trash among it.
fn with_words(d: &Path, words: &str) -> Vec<PathBuf> {
    all_in(d, &[]).into_iter().filter(|(_, (b, _))| String::from_utf8_lossy(b).contains(words)).map(|x| x.0).collect()
}

/// The owner has written into a file that came with the game (a map, a list of settings), or put their own in its place.
#[test]
fn the_owners_words_in_a_file_that_came() {
    let (_h, other, mut s, at) = sent_game("sent-words");
    assert_eq!(std::fs::read_to_string(at.join("map.dat")).unwrap(), "as it came");
    std::fs::write(at.join("map.dat"), "a month of the owner's work").unwrap();
    assert_eq!(s.order("remove nds:id-1"), "Ok(())");
    assert!(!with_words(&other.0, "a month of the owner's work").is_empty(), "deleted for good");
}

/// In the folder of a game that came from a desk the owner has unpacked an archive of their own with Pogue: it has a list of its
/// own, and isn't in the library.
#[test]
fn the_owners_archive_in_a_sent_ones_folder() {
    let (_h, other, mut s, at) = sent_game("sent-archive");
    let zip = at.join("mine.zip");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
    for f in ["Mine/one.dat", "Mine/deep/two.dat"] {
        z.start_file(f, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"the owner's own archive").unwrap();
    }
    z.finish().unwrap();
    let _ = other.pogue(&["--test-unpack", zip.to_str().unwrap()]).output().unwrap();
    assert!(at.join("Mine/deep/two.dat").is_file());
    std::fs::remove_file(&zip).unwrap();
    assert_eq!(s.order("remove nds:id-1"), "Ok(())");
    assert!(!with_words(&other.0, "the owner's own archive").is_empty(), "deleted for good");
}

/// A Windows game in a prefix of its own goes to stations with that prefix. Removed again, it is to leave nothing of itself.
#[test]
fn a_whole_prefix_goes_again() {
    use std::os::unix::fs::PermissionsExt;
    let (desk, to) = (Home::new("sent-prefix-from"), Home::new("sent-prefix"));
    for h in [&desk, &to] {
        for (f, t) in [("bin/wine", "#!/bin/sh\n"), ("bin/wineserver", "#!/bin/sh\n"), ("bin/wineboot", "#!/bin/sh\n"), ("share/wine/uwp/uwptool.py", ""), ("share/wine/wine.inf", "")] {
            let p = h.0.join("wine").join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, t).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let prefix = desk.data("prefixes/apps/kites");
    for f in ["system.reg", "user.reg", "drive_c/windows/system32/a.dll", "drive_c/users/kim/x", "drive_c/Kites/kites.exe", "drive_c/Kites/a.pak"] {
        let p = prefix.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "WINE REGISTRY Version 2\n").unwrap();
    }
    std::fs::create_dir_all(desk.data("windows")).unwrap();
    std::fs::write(desk.data("windows/kites.json"), serde_json::json!({ "id": "kites", "title": "Kites", "exe": prefix.join("drive_c/Kites/kites.exe"), "prefix": prefix, "kind": "Windows",
        "runner": "WinePogue", "created_prefix": true }).to_string()).unwrap();
    let bundle = desk.0.join("k.pogue");
    let o = desk.pogue(&["--bundle", "--for-stations", bundle.to_str().unwrap(), "win:kites"]).env("USER", "kim").env("WINE_UWP_DIR", desk.0.join("wine")).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    let mut c = to.pogue(&["--test-arcade", "2468"]);
    c.env("USER", "kim").env("WINE_UWP_DIR", to.0.join("wine"));
    let mut s = to.station_of(c);
    let mut said = String::new();
    wait("the station has time", || { said = s.order(&format!("install {}", bundle.display())); said != "Later" });
    assert_eq!(said, r#"Games(["win:kites"])"#);
    let g: serde_json::Value = serde_json::from_slice(&std::fs::read(std::fs::read_dir(to.data("windows")).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "json")).unwrap()).unwrap()).unwrap();
    let there = PathBuf::from(g["exe"].as_str().unwrap());
    assert!(there.is_file(), "{g}");
    // (what Wine has made since, and what the owner has put there)
    let prefix = PathBuf::from(g["prefix"].as_str().unwrap());
    for (f, t) in [(".update-timestamp", "1"), ("system.reg", "WINE REGISTRY Version 2\nmore\n"), ("drive_c/windows/system32/b.dll", "wine's"), ("drive_c/letter.odt", "the owner's letter"), ("drive_c/Kites/a.pak", "the owner's levels"),
        ("drive_c/windows/Boats/boats.sav", "the owner's boats")] {
        std::fs::create_dir_all(prefix.join(f).parent().unwrap()).unwrap();
        std::fs::write(prefix.join(f), t).unwrap();
    }
    // another game in it: it stays, and the desk is told, now and when it asks again
    std::fs::write(prefix.join("drive_c/boats.exe"), "x").unwrap();
    let boats = to.data("windows/boats.json");
    std::fs::write(&boats, serde_json::json!({ "id": "boats", "title": "Boats", "exe": prefix.join("drive_c/boats.exe"), "prefix": prefix, "kind": "Windows", "runner": "WinePogue" }).to_string()).unwrap();
    for _ in 0..2 {
        let said = s.order("remove win:kites");
        assert!(said.starts_with("Err") && said.contains("Boats"), "{said}");
        assert!(there.is_file() && prefix.join("system.reg").is_file());
    }
    std::fs::remove_file(boats).unwrap();
    assert_eq!(s.order("remove win:kites"), "Ok(())");
    assert!(!prefix.exists(), "said to be removed, and still at {}", prefix.display());
    let bin = to.0.join(".local/share/Trash/files");
    for words in ["the owner's letter", "the owner's levels", "the owner's boats"] {
        assert_eq!(with_words(&bin, words).len(), 1, "{words}");
    }
    // (what Wine has in the system's folders may be a game's too; what came and is as it was is gone, and so is Wine's at the top)
    assert_eq!(with_words(&bin, "wine's").len(), 1);
    let there = with_words(&bin, "WINE REGISTRY");
    assert!(there.iter().any(|p| p.ends_with("system.reg")) && there.iter().all(|p| !p.ends_with("user.reg") && !p.ends_with("kites.exe")), "{there:?}");
    assert!(all_in(&bin, &[]).keys().all(|p| !p.ends_with(".update-timestamp")));
}

/// The file has the size and the time that it came with, as some editors and copying programs leave it; and a link in a file's place.
#[test]
fn changed_with_the_same_size_and_time() {
    let (_h, other, mut s, at) = sent_game("sent5-same");
    let was = at.join("map.dat").metadata().unwrap().modified().unwrap();
    std::fs::write(at.join("map.dat"), "MY OWN MAP").unwrap();
    std::fs::File::options().write(true).open(at.join("map.dat")).unwrap().set_modified(was).unwrap();
    assert_eq!(s.order("remove nds:id-1"), "Ok(())");
    assert!(!with_words(&other.0, "MY OWN MAP").is_empty(), "deleted for good");
}

#[test]
fn a_link_in_a_files_place() {
    let (_h, other, mut s, at) = sent_game("sent5-link");
    let mine = other.0.join("mine.dat");
    std::fs::write(&mine, "the owner's map").unwrap();
    std::fs::remove_file(at.join("map.dat")).unwrap();
    std::os::unix::fs::symlink(&mine, at.join("map.dat")).unwrap();
    assert_eq!(s.order("remove nds:id-1"), "Ok(())");
    assert!(mine.is_file() && at.join("map.dat").is_symlink() && !at.join("game").exists());
}

/// Two versions of a Store game in the folder with its title, each with its list; only the second came from the desk.
#[test]
fn a_store_game_and_an_older_version() {
    for with in [true, false] {
        let other = Home::new(&format!("sent5-store-{with}"));
        let top = other.0.join(ours("Games/Pogue/Windows Store/some-game"));
        std::fs::create_dir_all(&top).unwrap();
        for v in ["Some.Game_1.0", "Some.Game_2.0"] {
            let zip = top.join(format!("{v}.zip"));
            let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
            for f in ["AppxManifest.xml", "Assets/a.dat"] {
                z.start_file(format!("{v}/{f}"), zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(v.as_bytes()).unwrap();
            }
            z.finish().unwrap();
            let _ = other.pogue(&["--test-unpack", zip.to_str().unwrap()]).output().unwrap();
            std::fs::remove_file(&zip).unwrap();
            assert!(top.join(v).join("Assets/a.dat").is_file());
        }
        std::fs::write(top.join("Some.Game_2.0/notes.txt"), "the owner's").unwrap();
        let mut s = other.station();
        let mut one = serde_json::json!({ "item": ["store", "Some.Game", 1], "title": "Some game", "size": 1, "folder": top });
        if with { one["package"] = top.join("Some.Game_2.0").display().to_string().into(); }
        std::fs::create_dir_all(other.data("arcade")).unwrap();
        std::fs::write(other.data("arcade/sent.json"), serde_json::json!({ "Some.Game": one }).to_string()).unwrap();
        let said = s.order("remove Some.Game");
        assert!(if with { said == "Ok(())" } else { said.starts_with("Err") && said.contains("so it stays") }, "{said}");
        assert!(top.join("Some.Game_1.0/Assets/a.dat").is_file() && top.join("Some.Game_2.0/notes.txt").is_file(), "{with}");
        assert_eq!(top.join("Some.Game_2.0/Assets/a.dat").exists(), !with);
    }
}

/// A prefix that came whole: the owner's files wherever they may be in it, also where Wine has its own.
#[test]
fn the_owners_files_anywhere_in_a_sent_prefix() {
    let other = Home::new("sent5-prefix");
    let top = other.0.join(ours("Games/Pogue/Windows"));
    std::fs::create_dir_all(&top).unwrap();
    let zip = top.join("kites.zip");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
    for f in ["system.reg", "user.reg", "drive_c/windows/win.ini", "drive_c/windows/kites.ini", "drive_c/Kites/kites.exe"] {
        z.start_file(format!("kites/{f}"), zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"came").unwrap();
    }
    z.finish().unwrap();
    let _ = other.pogue(&["--test-unpack", zip.to_str().unwrap()]).output().unwrap();
    let at = top.join("kites");
    let theirs = ["letter.odt", "dosdevices/keep.dat", "drive_c/users/kim/Documents/novel.txt", "drive_c/windows/kites.ini", "drive_c/windows/scores.ini", "drive_c/windows/system32/boats.sav", "drive_c/windows/Fonts/mine.ttf",
        "drive_c/windows/help/a.dat", "drive_c/windows/logs/diary", "drive_c/windows/system/BOATS/BOATS.DAT", "drive_c/windows/resources/themes/mine.msstyles", "drive_c/windows/notes.txt", "drive_c/windows/system32/me.jpg",
        "drive_c/Program Files/Common Files/Microsoft Shared/mine/a.db", "drive_c/Program Files/Windows NT/Boats/boats.sav", "drive_c/Kites/kites.exe"];
    for f in theirs {
        std::fs::create_dir_all(at.join(f).parent().unwrap()).unwrap();
        std::fs::write(at.join(f), format!("the owner's: {f}!")).unwrap();
    }
    let mut s = other.station();
    std::fs::create_dir_all(other.data("arcade")).unwrap();
    std::fs::write(other.data("arcade/sent.json"), serde_json::json!({ "win:kites": { "item": ["windows", "win:kites", 1], "title": "Kites", "size": 1, "folder": at } }).to_string()).unwrap();
    assert_eq!(s.order("remove win:kites"), "Ok(())");
    assert!(!at.exists());
    let lost: Vec<_> = theirs.iter().filter(|f| with_words(&other.0, &format!("the owner's: {f}!")).is_empty()).collect();
    assert!(lost.is_empty(), "deleted for good: {lost:#?}");
}

/// A list from before Pogue noted when files were changed: nothing goes for good, and what came goes to the Trash in one piece.
#[test]
fn an_older_list_of_a_sent_game() {
    for owners in [false, true] {
        let (_h, other, mut s, at) = sent_game(&format!("sent5-old-{owners}"));
        for l in std::fs::read_dir(other.data("put-there")).unwrap().map(|e| e.unwrap().path()) {
            let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&l).unwrap()).unwrap();
            v.as_object_mut().unwrap().remove("changed").unwrap();
            // (as Pogue writes it, with the folder first)
            let folder = v.as_object_mut().unwrap().remove("folder").unwrap();
            std::fs::write(&l, format!("{{\"folder\":{folder},{}", &v.to_string()[1..])).unwrap();
        }
        if owners {
            std::fs::write(at.join("mine.txt"), "the owner's").unwrap();
        }
        assert_eq!(s.order("remove nds:id-1"), "Ok(())");
        assert_eq!((at.exists(), at.join("mine.txt").exists(), at.join("game").exists()), (owners, owners, false));
        let bin = other.0.join(".local/share/Trash/files");
        assert_eq!(with_words(&bin, "as it came").len(), 1);
        assert_eq!(bin.join(at.file_name().unwrap()).is_dir(), !owners);
    }
}
