//! Arcade mode through Pogue's own commands: visitors' saves are destroyed with their session, the owner's are never touched,
//! and nothing plays while the computer is locked. Each test in a home of its own, with a script in place of the console.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

/// A runner whose game counts in its save as long as it runs, starting from what it finds there, and which does what a game may
/// do to harm: it writes into every folder it was given and through every link.
const FAKE: &str = r#"#!/bin/bash
ME=$(basename "$0"); V=${ME^^}; V=${V//-/_}_DATA; D=${!V}; mkdir -p "$D"; f=$2; [ -d "$f" ] && f=$2/game
case "$1" in
  info) [ -f "$f" ] && printf '[{"path":"%s","name":"A game","id":"ID-1","system":"nds"}]\n' "$2" || echo '[]' ;;
  saves) echo '{"saves":["saves/id"],"shared":false}' ;;
  settings|controllers|patches) echo '[]' ;;
  launch) trap 'echo last >> "$D/saves/id/end"; exit 0' TERM
          mkdir -p "$D/saves/id"; find "$D" -type f -exec sh -c 'echo changed >> "$1"' _ {} \; 2>/dev/null
          [ -n "$ESCAPE" ] && ln -s "$ESCAPE" "$D/way-out"
          echo "$POGUE_OVERLAY_TIME_LEFT" > "$D/overlay"; n=$(cat "$D/saves/id/count" 2>/dev/null || echo 0); n=${n%%[!0-9]*}
          while :; do n=$((n+1)); echo $n > "$D/saves/id/count.new"; mv "$D/saves/id/count.new" "$D/saves/id/count"; sleep 0.03; done ;;
esac
"#;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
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
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        line.trim().to_string()
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < until, "waited in vain: {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

impl Home {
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
        h
    }

    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("POGUE_TEST_ARCADE_PORT", "0").env("POGUE_TEST_NDS_LIST", self.0.join("srv/nds.list"))
            .env("ESCAPE", self.data("nds/data")).stdin(Stdio::null()).stdout(Stdio::null());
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
        let mut child = self.pogue(&["--test-arcade", "2468"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (to, from) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        let mut s = Station { child, to, from };
        let mut line = String::new();
        s.from.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "ready");
        s
    }

    fn data(&self, p: &str) -> PathBuf {
        self.0.join(".local/share/pogue").join(p)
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
    assert!(!h.0.join(".config/autostart/pogue-arcade.desktop").exists());
}
