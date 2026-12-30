//! PlayStation 3 games made ready before anybody plays, with whole Pogues: a desk, two stations with the same processor and one with
//! another. The console's program is a script that takes its time to make some files, as the real one does before a game's first start.
//! It needs Xvfb, and without one nothing is tested.
use pogue_arcade_protocol::message::SharedFile;
use pogue_arcade_protocol::owner::{Console, Stock};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::ours;

const PARTS: usize = 8;
/// "broken" in a file is a program that crashes it, but only with what came from elsewhere, and "worn" one that doesn't start.
const FAKE: &str = r#"#!/bin/bash
D=$PS3_POGUE_DATA; case "$2" in *b.iso) N=BLES00002 ;; *) N=BLES00001 ;; esac; C=$D/cache/rpcs3/cache/$N/ppu-abc-EBOOT.BIN; S=$D/cache/rpcs3/cache/ppu-abc-lib.sprx
hold() { while [ -e "$HOME/holds" ] && [ "$1" -gt "$(cat "$HOME/holds")" ]; do sleep 0.1; done; }
case "$1" in
  info) echo "[{\"path\":\"$2\",\"name\":\"A game\",\"id\":\"$N\",\"kind\":\"image\"}]" ;;
  firmware) mkdir -p "$D/rpcs3/dev_flash/vsh/etc"; [ -z "$2" ] || echo release:04.9000: > "$D/rpcs3/dev_flash/vsh/etc/version.txt"; echo '{"version":"4.90"}' ;;
  launch) echo "$D $*" >> "$HOME/starts"; mkdir -p "$C" "$D/rpcs3/dev_hdd0/home/00000001/savedata/BLES00001"
          # (the console's own, for all games. Only the second one uses it)
          [ -s "$S/v9-1.obj.gz" ] || { mkdir -p "$S"; hold 1; cat "$HOME/what" > "$S/v9-1.obj.gz"; }
          [ $N = BLES00002 ] && grep -qs broken "$S/v9-1.obj.gz" && { echo '{"error": "it is broken"}'; exit 3; }
          grep -qs worn "$C/v9-1.obj.gz" && { echo '{"error": "it is broken"}'; exit 3; }
          for i in 1 2 3 4 5 6 7 8; do
            echo "{\"progress\": {\"step\": \"programs\", \"done\": $i, \"total\": 8}}"; f=$C/v9-$i.obj.gz
            [ -e "$HOME/slow" ] && sleep 0.5
            [ $i = 8 ] && grep -qs broken "$f" && kill -SEGV $$
            [ -s "$f" ] || hold $i
            [ -s "$f" ] || { echo $i >> "$HOME/made"; sleep "$(cat "$HOME/pace")"; echo "part" > "$C/new.tmp"; cat "$HOME/what" >> "$C/new.tmp"; mv "$C/new.tmp" "$f"; }
          done
          echo '{"progress": null}'; echo mine > "$D/rpcs3/dev_hdd0/home/00000001/savedata/BLES00001/save"
          case "$D" in */ahead/*) exec sleep 60 ;; esac ;;
  *) echo '[]' ;;
esac
"#;

struct Pc {
    h: PathBuf,
    child: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
    key: [u8; 32],
}
impl Drop for Pc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
struct Screen(Child);
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(90);
    while !done() {
        assert!(Instant::now() < until, "waited in vain: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn pogue(h: &Path, display: &str, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
    c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", h).env("XDG_RUNTIME_DIR", h.join("run")).env("DISPLAY", display)
        .env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("POGUE_TEST_ARCADE_PORT", "0").env("POGUE_TEST_PS3_LIST", h.join("srv/ps3.list")).env("POGUE_TEST_CARD", h.join("card"))
        .env("POGUE_TEST_PS3_SETTINGS", "/nonexistent").env("POGUE_TEST_PS3_PATCHES", "/nonexistent").env("POGUE_TEST_PROCESSOR", h.join("processor")).stdin(Stdio::null()).stdout(Stdio::null());
    c
}

impl Pc {
    fn new(root: &Path, display: &str, name: &str, card: &str, processor: &str, desk: &Console) -> Pc {
        use std::os::unix::fs::PermissionsExt;
        let h = root.join(name);
        for d in ["srv/t", "run", "games"] {
            std::fs::create_dir_all(h.join(d)).unwrap();
        }
        std::fs::set_permissions(h.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        for (f, what) in [("card", card), ("processor", processor), ("what", name), ("pace", if name == "two" { "0.1" } else { "0.4" }), ("holds", match name { "two" => "3", "idle" => "0", _ => "9" }), ("srv/t/ps3-pogue", FAKE), ("games/a.iso", "x"), ("srv/PS3UPDAT.PUP", "software")] {
            std::fs::write(h.join(f), what).unwrap();
        }
        std::fs::set_permissions(h.join("srv/t/ps3-pogue"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut me = Pc::start(h, display);
        let said = me.order("pair");
        let (code, port) = said.split_once(' ').unwrap();
        let known: Vec<_> = desk.stations().iter().map(|s| s.key).collect();
        desk.pair(&format!("127.0.0.1:{port}"), code).unwrap();
        me.key = desk.stations().iter().map(|s| s.key).find(|k| !known.contains(k)).unwrap();
        me
    }
    /// The runner's list with this version, installed, and the game.
    fn install(h: &Path, display: &str, version: &str) {
        let tar = h.join("srv/ps3.tar");
        assert!(Command::new("tar").arg("-cJf").arg(&tar).arg("-C").arg(h.join("srv/t")).arg(".").status().unwrap().success());
        let sum = |p: &Path| pogue_arcade_protocol::update::sha256(p).unwrap().0;
        let soft = h.join("srv/PS3UPDAT.PUP");
        std::fs::write(h.join("srv/ps3.list"), format!("runtime {version} {} 0 {}\nfirmware 4.90 {} 0 {}\n", sum(&tar), tar.display(), sum(&soft), soft.display())).unwrap();
        for a in [vec!["--test-ps3-setup".to_string()], vec!["--test-ps3-add".into(), h.join("games/a.iso").display().to_string()]] {
            let o = pogue(h, display, &a.iter().map(String::as_str).collect::<Vec<_>>()).output().unwrap();
            assert!(o.status.success(), "{a:?}: {o:?}");
        }
    }
    fn start(h: PathBuf, display: &str) -> Pc {
        Pc::install(&h, display, "v1");
        let mut child = pogue(&h, display, &["--test-arcade", "2468"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (to, from) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        let mut pc = Pc { h, child, to, from, key: [0; 32] };
        assert_eq!(pc.line(), "ready");
        pc
    }
    fn line(&mut self) -> String {
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        line.trim().to_string()
    }
    fn order(&mut self, what: &str) -> String {
        writeln!(self.to, "{what}").unwrap();
        self.line()
    }
    fn data(&self, p: &str) -> PathBuf {
        self.h.join(ours(&format!(".local/share/pogue/{p}")))
    }
    fn lines(&self, f: &str) -> usize {
        std::fs::read_to_string(self.h.join(f)).unwrap_or_default().lines().count()
    }
    fn cache(&self) -> PathBuf {
        self.data("ps3/data/cache/rpcs3/cache/BLES00001/ppu-abc-EBOOT.BIN")
    }
    fn parts(&self) -> usize {
        std::fs::read_dir(self.cache()).into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().ends_with(".obj.gz")).count()
    }
    fn said(&mut self) -> serde_json::Value {
        serde_json::from_str(&self.order("ready")).unwrap()
    }
    fn is_ready(&mut self) -> bool {
        let s = self.said();
        s["done"] == 1 && s["of"] == 1 && s["working"] == false && s["failed"].as_array().is_some_and(|f| f.is_empty())
    }
    fn lent(&self) -> usize {
        std::fs::read_dir(self.data("arcade/shaders/lent")).into_iter().flatten().count()
    }
}

/// A display that nobody sees, or none where there is no program for that.
fn screen() -> Option<(Screen, String)> {
    let mut x = Command::new("Xvfb").args(["-displayfd", "1", "-screen", "0", "640x480x24"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut n = String::new();
    BufReader::new(x.stdout.take().unwrap()).read_line(&mut n).unwrap();
    Some((Screen(x), format!(":{}", n.trim())))
}

/// One station gives, and another one with the same processor, which has made nothing yet, has it from there.
struct Two {
    _x: Screen,
    display: String,
    desk: Console,
    one: Pc,
    idle: Pc,
    last: std::collections::BTreeMap<[u8; 32], Vec<SharedFile>>,
    n: u32,
}
impl Drop for Two {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.one.h.parent().unwrap());
    }
}
impl Two {
    fn new(name: &str, own: &str) -> Option<Two> {
        let (x, display) = screen()?;
        let root = std::env::temp_dir().join(format!("pogue-made-ready-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let desk = Console::open(&root.join("desk"), "Desk", std::sync::Arc::new(|| {})).unwrap();
        let mut one = Pc::new(&root, &display, "one", "Card A|1.0", "cpu 1", &desk);
        wait("it is ready", || one.is_ready());
        std::fs::write(one.data("ps3/data/cache/rpcs3/cache/ppu-abc-lib.sprx/v9-1.obj.gz"), own).unwrap();
        desk.take_shaders_from(&one.key, true);
        let idle = Pc::new(&root, &display, "idle", "Card B|1.0", "cpu 1", &desk);
        let mut t = Two { _x: x, display, desk, one, idle, last: Default::default(), n: 0 };
        t.until("it came", |t| t.idle.lent() == 1);
        t.until("it is tried", |t| std::fs::read_to_string(t.idle.h.join("starts")).unwrap_or_default().contains("/ahead/tried/"));
        std::fs::remove_file(t.idle.h.join("holds")).unwrap();
        t.until("it is ready there", |t| t.idle.is_ready());
        assert!(t.idle.text("BLES00001", 8).contains("one"));
        Some(t)
    }
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Two) -> bool) {
        wait(what, || {
            for s in self.desk.stations() {
                let now: Vec<Stock> = self.desk.shaders_for(&s.key);
                let files: Vec<SharedFile> = now.iter().map(|s| s.file.clone()).collect();
                self.n += 1;
                if self.last.get(&s.key) != Some(&files) && self.desk.send_files(&s.key, &format!("plan-{}", self.n), std::sync::Arc::new(now)) {
                    self.last.insert(s.key, files);
                }
            }
            done(self)
        });
    }
    /// The other one has a second game, too.
    fn second(&mut self) {
        let b = self.idle.h.join("games/b.iso");
        std::fs::write(&b, "x").unwrap();
        assert!(pogue(&self.idle.h, &self.display, &["--test-ps3-add", b.to_str().unwrap()]).status().unwrap().success());
        self.idle.order("get-ready");
    }
}
impl Pc {
    fn text(&self, title: &str, i: usize) -> String {
        std::fs::read_to_string(self.data(&format!("ps3/data/cache/rpcs3/cache/{title}/ppu-abc-EBOOT.BIN/v9-{i}.obj.gz"))).unwrap_or_default()
    }
    fn both_ready(&mut self) -> bool {
        let s = self.said();
        assert_eq!(s["failed"].as_array().map(Vec::len), Some(0), "{s}");
        s["done"] == 2 && s["of"] == 2 && s["working"] == false
    }
    fn own_lib(&self) -> String {
        std::fs::read_to_string(self.data("ps3/data/cache/rpcs3/cache/ppu-abc-lib.sprx/v9-1.obj.gz")).unwrap_or_default()
    }
}

/// What all games use is never another station's: the game it came with may not show that it is no good.
#[test]
fn a_second_game_uses_nothing_of_the_firsts() {
    let Some(mut t) = Two::new("second", "broken") else { return };
    assert_eq!(t.idle.own_lib(), "idle");
    t.second();
    t.until("the second one is ready", |t| t.idle.both_ready());
    assert_eq!(t.idle.own_lib(), "idle");
}

/// What comes for one game leaves the files of another alone, whatever is in it.
#[test]
fn only_a_games_own_files_come_with_it() {
    let Some(mut t) = Two::new("others", "one") else { return };
    t.second();
    t.until("the second one is ready", |t| t.idle.both_ready());
    let shades = pogue_arcade_protocol::shaders::Shades::open(&t.one.data("arcade/shaders")).unwrap();
    let old = t.desk.shaders_for(&t.idle.key)[0].file.clone();
    let bad = t.one.h.join("bad");
    std::fs::write(&bad, "broken, and longer than what is there").unwrap();
    let place = |d: &str, i: usize| (format!("own/cache/rpcs3/cache/{d}/v9-{i}.obj.gz"), bad.clone());
    shades.keep(old.name.trim_start_matches("shaders/"), &[place("BLES00002/ppu-abc-EBOOT.BIN", 1), place("BLES00002/ppu-abc-EBOOT.BIN", 9), place("ppu-abc-other.sprx", 1)]).unwrap();
    let has = |t: &Two| std::fs::read_dir(t.idle.data("arcade/shaders/lent")).unwrap().flatten().next().map(|f| f.file_name());
    let had = has(&t);
    t.until("the new one came", |t| has(t).is_some_and(|h| Some(&h) != had.as_ref()));
    // (the first game's file is another one: it is made ready anew)
    std::fs::write(t.idle.h.join("games/a.iso"), "another").unwrap();
    let tries = |t: &Two| std::fs::read_to_string(t.idle.h.join("starts")).unwrap().matches("/ahead/tried/").count();
    let before = tries(&t);
    t.idle.order("get-ready");
    t.until("it was tried, and is ready", |t| tries(t) > before && t.idle.both_ready());
    assert!((1..=PARTS).all(|i| t.idle.text("BLES00002", i).contains("idle")) && t.idle.text("BLES00002", 9).is_empty());
    assert!(!t.idle.data("ps3/data/cache/rpcs3/cache/ppu-abc-other.sprx").exists());
}

/// What was good when it came may be to blame later: it is made here then, before the game counts as one that can't be made ready.
#[test]
fn made_here_when_what_came_is_no_good() {
    let Some(mut t) = Two::new("later", "one") else { return };
    std::fs::write(t.idle.data("ps3/data/cache/rpcs3/cache/BLES00001/ppu-abc-EBOOT.BIN/v9-1.obj.gz"), "worn").unwrap();
    std::fs::write(t.idle.h.join("games/a.iso"), "another").unwrap();
    t.idle.order("get-ready");
    t.until("all of it is its own", |t| {
        let s = t.idle.said();
        assert_eq!(s["failed"].as_array().map(Vec::len), Some(0), "{s}");
        t.idle.is_ready() && (1..=PARTS).all(|i| t.idle.text("BLES00001", i).contains("idle"))
    });
}

/// What is taken back while another game is made ready doesn't come back with that.
#[test]
fn nothing_taken_back_returns() {
    let Some(mut t) = Two::new("back", "one") else { return };
    std::fs::write(t.idle.h.join("holds"), "3").unwrap();
    t.second();
    t.until("the second one is being made", |t| !t.idle.text("BLES00001", 1).is_empty() && std::fs::read_to_string(t.idle.h.join("starts")).unwrap().contains("b.iso"));
    t.desk.take_shaders_from(&t.one.key, false);
    t.until("it is thrown away", |t| t.idle.lent() == 0);
    std::fs::remove_file(t.idle.h.join("holds")).unwrap();
    t.until("both are its own", |t| t.idle.both_ready() && (1..=PARTS).all(|i| t.idle.text("BLES00001", i).contains("idle") && t.idle.text("BLES00002", i).contains("idle")));
    assert_eq!(t.idle.own_lib(), "idle");
}

#[test]
fn made_ready_before_anybody_plays() {
    let x = Command::new("Xvfb").args(["-displayfd", "1", "-screen", "0", "800x600x24", "-nolisten", "tcp"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let Ok(mut x) = x else { return eprintln!("not tested, no Xvfb") };
    let mut n = String::new();
    BufReader::new(x.stdout.take().unwrap()).read_line(&mut n).unwrap();
    let (_x, display) = (Screen(x), format!(":{}", n.trim()));
    let root = std::env::temp_dir().join(format!("pogue-made-ready-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let desk = Console::open(&root.join("desk"), "Desk", std::sync::Arc::new(|| {})).unwrap();

    // somebody comes in the middle: it stops at once, what is done stays, and the visitor's game goes on from there
    let mut one = Pc::new(&root, &display, "one", "Card A|1.0", "cpu 1", &desk);
    wait("it began", || one.lines("made") >= 3);
    assert_eq!(one.said()["working"], true);
    one.order("new 600");
    wait("a session", || one.order("status").contains(r#""locked":false"#));
    wait("it stopped", || !one.data("arcade/shaders/ahead/own").exists());
    let (had, starts) = (one.parts(), one.lines("starts"));
    assert!((2..PARTS).contains(&had) && starts == 1, "{had} {starts}");
    assert!(pogue(&one.h, &display, &["--run", "ps3:bles00001", "--from-gui"]).status().unwrap().success());
    // (one was cut off in the middle)
    assert!((PARTS..=PARTS + 1).contains(&one.lines("made")), "{}", one.lines("made"));
    // what the visitor's game made is the visitor's
    assert_eq!(one.parts(), had);
    one.order("end");
    wait("the rest", || one.is_ready());
    assert_eq!(one.parts(), PARTS);
    // nothing else is left of it: neither its folder nor a save
    assert!(!one.data("arcade/shaders/ahead/own").exists() && !one.data("ps3/data/rpcs3/dev_hdd0/home/00000001/savedata/BLES00001").exists());
    let all = std::fs::read_to_string(one.h.join("starts")).unwrap();
    assert!(all.lines().last().unwrap().contains("volume=0") && all.contains("--only-players"));
    // ready is ready
    let (starts, made) = (one.lines("starts"), one.lines("made"));
    // (also where nothing says yet which version it was made with: it is from after that was installed)
    std::fs::remove_file(one.data("ps3/data/cache/translated-with")).unwrap();
    one.order("get-ready");
    wait("it was looked at again", || one.lines("starts") == starts + 1 && one.is_ready());
    assert_eq!(one.lines("made"), made);

    // the computer is turned off in the middle: what was done isn't lost, and a file that was cut off is made again
    for (i, what) in [(1, ""), (2, "")] {
        std::fs::write(one.cache().join(format!("v9-{i}.obj.gz")), what).unwrap();
    }
    std::fs::remove_file(one.cache().join("v9-3.obj.gz")).unwrap();
    let left = one.data("arcade/shaders/ahead/own/data/cache/rpcs3/cache/BLES00001/ppu-abc-EBOOT.BIN");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("v9-1.obj.gz"), "saved").unwrap();
    std::fs::write(left.join("v9-3.obj.gz"), "saved too").unwrap();
    // (what came from elsewhere, and wasn't known to be any good yet, doesn't get there)
    let tried = one.data("arcade/shaders/ahead/tried/data/cache/rpcs3/cache/BLES00001/ppu-abc-EBOOT.BIN");
    std::fs::create_dir_all(&tried).unwrap();
    std::fs::write(tried.join("v9-2.obj.gz"), "broken").unwrap();
    std::fs::write(tried.join("v9-9.obj.gz"), "broken").unwrap();
    one.order("get-ready");
    let size = |i: usize| one.cache().join(format!("v9-{i}.obj.gz")).metadata().map_or(0, |m| m.len());
    wait("it is ready again", || [1, 2, 3].iter().all(|i| size(*i) > 0));
    wait("and done", || one.is_ready());
    assert!(!one.data("arcade/shaders/ahead/tried").exists() && one.parts() == PARTS);
    assert!((1..=PARTS).all(|i| !std::fs::read_to_string(one.cache().join(format!("v9-{i}.obj.gz"))).unwrap().contains("broken")));

    // it gives: one with the same processor gets it, whatever its graphics card, and one with another makes its own
    desk.take_shaders_from(&one.key, true);
    let mut last = std::collections::BTreeMap::<[u8; 32], Vec<SharedFile>>::new();
    let mut n = 0;
    let mut give = || for s in desk.stations() {
        let now: Vec<Stock> = desk.shaders_for(&s.key);
        let files: Vec<SharedFile> = now.iter().map(|s| s.file.clone()).collect();
        n += 1;
        if last.get(&s.key) != Some(&files) && desk.send_files(&s.key, &format!("plan-{n}"), std::sync::Arc::new(now)) {
            last.insert(s.key, files);
        }
    };
    wait("the desk has it", || { give(); desk.shaders().iter().any(|a| a.games == 1) });
    let mut two = Pc::new(&root, &display, "two", "Card B|1.0", "cpu 1", &desk);
    let mut other = Pc::new(&root, &display, "other", "Card A|1.0", "cpu 2", &desk);
    wait("both are ready", || { give(); two.lent() == 1 && two.is_ready() && other.is_ready() });
    assert_eq!((two.parts(), other.parts(), other.lent()), (PARTS, PARTS, 0));
    let text = |p: &Pc, i: usize| std::fs::read_to_string(p.cache().join(format!("v9-{i}.obj.gz"))).unwrap_or_default();
    // (it had begun by itself, and stopped when that came. What it had made stays, also where the other one's is larger)
    assert_eq!(two.lines("made"), 3);
    assert!((1..=PARTS).all(|i| text(&two, i).contains("two") == (i <= 3)) && text(&one, 3) == "saved too");
    assert!(text(&two, PARTS).contains("one") && text(&other, PARTS).contains("other"));

    // it isn't to give any more: what it gave is thrown away at the other one too, which makes its own then
    std::fs::remove_file(two.h.join("holds")).unwrap();
    desk.take_shaders_from(&one.key, false);
    wait("it has its own", || { give(); two.lent() == 0 && (1..=PARTS).all(|i| text(&two, i).contains("two")) && two.is_ready() });
    assert!((1..=PARTS).all(|i| !text(&one, i).contains("two")));
    assert!(desk.shaders().iter().all(|a| a.games == 0));
    desk.take_shaders_from(&one.key, true);
    wait("the desk has it again", || { give(); desk.shaders().iter().any(|a| a.games == 1) });

    let old = desk.shaders_for(&two.key)[0].file.name.trim_start_matches("shaders/").to_string();

    // the runner is updated: the one that gives makes it anew, and the other one leaves it to that
    drop(other);
    for (p, runner, what) in [(&one, FAKE.replace("grep -qs broken", "false"), "broken"), (&two, FAKE.to_string(), "two")] {
        std::fs::write(p.h.join("srv/t/ps3-pogue"), runner).unwrap();
        for (f, what) in [("pace", "0.4"), ("what", what), ("holds", "0")] {
            std::fs::write(p.h.join(f), what).unwrap();
        }
        std::fs::remove_file(p.h.join("made")).unwrap();
        Pc::install(&p.h, &display, "v2");
    }
    let kept = two.data("arcade/shaders/ahead.json");
    let comes = || !serde_json::from_slice::<serde_json::Value>(&std::fs::read(&kept).unwrap()).unwrap()["coming"].as_object().unwrap().values().flat_map(|c| c.as_array().unwrap()).all(|f| *f == old.as_str());
    wait("it is told that it comes", || { give(); comes() });
    // (it may have begun before that)
    wait("it leaves it", || two.said()["working"] == false && !two.data("arcade/shaders/ahead/own").exists());
    std::fs::remove_file(two.h.join("holds")).unwrap();
    two.order("get-ready");
    std::thread::sleep(Duration::from_secs(3));
    // (what was made for the old one is gone)
    assert_eq!(two.parts(), 0);
    assert_eq!((two.lines("made"), two.said()["done"].as_u64()), (0, Some(0)));
    std::fs::remove_file(one.h.join("holds")).unwrap();
    one.order("get-ready");
    wait("it is made anew", || one.is_ready() && one.lines("made") >= PARTS && (1..=PARTS).all(|i| text(&one, i).contains("broken")));
    // it is tried at the other one, and somebody comes in the middle: nothing of it is there for their game
    std::fs::write(two.h.join("slow"), "").unwrap();
    let tries = |p: &Pc| std::fs::read_to_string(p.h.join("starts")).unwrap().lines().filter(|l| l.contains("/ahead/tried/")).count();
    let before = tries(&two);
    wait("it is tried", || { give(); tries(&two) > before });
    two.order("new 600");
    wait("a session there", || two.order("status").contains(r#""locked":false"#));
    wait("the try is over", || !two.data("arcade/shaders/ahead/tried").exists());
    assert_eq!((two.parts(), two.lent()), (0, 1));
    assert!(pogue(&two.h, &display, &["--run", "ps3:bles00001", "--from-gui"]).status().unwrap().success());
    two.order("end");
    // but the game crashes with it at the other one: it is thrown away, and made there after all
    wait("it is ready without", || { give(); two.parts() == PARTS && two.is_ready() && two.lent() == 0 });
    assert!(tries(&two) > before + 1);
    assert!((1..=PARTS).all(|i| text(&two, i).contains("two")) && text(&one, 1).contains("broken"));
    assert_eq!(std::fs::read_dir(two.data("arcade/shaders/bad")).unwrap().count(), 1);
    drop((one, two));
    let _ = std::fs::remove_dir_all(&root);
}
