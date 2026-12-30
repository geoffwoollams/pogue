//! Shared shaders with whole Pogues: a desk, two stations with the same graphics card and one with another. The game is a script that
//! keeps shaders as the drivers and the console's program do, and says which it found.
use pogue_arcade_protocol::message::SharedFile;
use pogue_arcade_protocol::owner::{Console, Stock, View};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::ours;

/// It makes what it is told to in "draws" (two letters, which are the shader's name as well), and dies if it is to.
const FAKE: &str = r#"#!/bin/bash
D=$PPSSPP_POGUE_DATA; f=$2; [ -d "$f" ] && f=$2/game
case "$1" in
  info) [ -f "$f" ] && printf '[{"path":"%s","name":"A game","id":"ID-1","system":"psp"}]\n' "$2" || echo '[]' ;;
  saves) echo '{"saves":["saves/id"],"shared":false}' ;;
  launch) M=$MESA_SHADER_CACHE_DIR/mesa_shader_cache; N=$__GL_SHADER_DISK_CACHE_PATH/GLCache; O=$D/memstick/PSP/SYSTEM/CACHE
          (cd "$M" 2>/dev/null && ls -d */*; cd "$N" 2>/dev/null && ls -d */*/*; cd "$O" 2>/dev/null && ls *.glshadercache) | sort > "$HOME/found"
          H=0123456789abcdef; mkdir -p "$D/saves/id" "$O"; echo mine > "$D/saves/id/save"; echo mine > "$D/memstick/secret"
          for x in $(cat "$HOME/draws" 2>/dev/null); do
            mkdir -p "$M/$x" "$N/$H$H/$H"; head -c 3000 /dev/urandom > "$M/$x/${H}${H}012345"
            { printf CDVN; head -c 3000 /dev/urandom; } > "$N/$H$H/$H/${x}23456789abcdef.bin"; { printf CDVN; echo "$x"; } > "$N/$H$H/$H/${x}23456789abcdef.toc"
            head -c 2000 /dev/urandom > "$O/$x.glshadercache"
          done
          [ -e "$HOME/dies" ] && exit 3
          exit 0 ;;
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
        let _ = std::fs::remove_dir_all(&self.h);
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(90);
    while !done() {
        assert!(Instant::now() < until, "waited in vain: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn pogue(h: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
    c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", h).env("XDG_RUNTIME_DIR", h.join("run"))
        .env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("POGUE_TEST_ARCADE_PORT", "0").env("POGUE_TEST_PSP_LIST", h.join("srv/psp.list")).env("POGUE_TEST_CARD", h.join("card"))
        .stdin(Stdio::null()).stdout(Stdio::null());
    c
}

impl Pc {
    fn new(root: &Path, name: &str, card: &str, desk: &Console) -> Pc {
        use std::os::unix::fs::PermissionsExt;
        let h = root.join(name);
        for d in ["srv/t", "run", "games/a"] {
            std::fs::create_dir_all(h.join(d)).unwrap();
        }
        std::fs::set_permissions(h.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(h.join("card"), card).unwrap();
        std::fs::write(h.join("srv/t/ppsspp-pogue"), FAKE).unwrap();
        std::fs::set_permissions(h.join("srv/t/ppsspp-pogue"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let tar = h.join("srv/psp.tar");
        assert!(Command::new("tar").arg("-cJf").arg(&tar).arg("-C").arg(h.join("srv/t")).arg(".").status().unwrap().success());
        let (hash, _) = pogue_arcade_protocol::update::sha256(&tar).unwrap();
        std::fs::write(h.join("srv/psp.list"), format!("runtime v1 {hash} 0 {}\n", tar.display())).unwrap();
        std::fs::write(h.join("games/a/game"), "x").unwrap();
        for a in [vec!["--test-psp-setup".to_string()], vec!["--test-psp-add".into(), h.join("games/a").display().to_string()]] {
            let o = pogue(&h, &a.iter().map(String::as_str).collect::<Vec<_>>()).output().unwrap();
            assert!(o.status.success(), "{a:?}: {o:?}");
        }
        let mut child = pogue(&h, &["--test-arcade", "2468"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (to, from) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        let mut pc = Pc { h, child, to, from, key: [0; 32] };
        assert_eq!(pc.line(), "ready");
        let said = pc.order("pair");
        let (code, port) = said.split_once(' ').unwrap();
        let known: Vec<_> = desk.stations().iter().map(|s| s.key).collect();
        desk.pair(&format!("127.0.0.1:{port}"), code).unwrap();
        pc.key = desk.stations().iter().map(|s| s.key).find(|k| !known.contains(k)).unwrap();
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
    fn begin(&mut self) {
        self.order("new 600");
        wait("a session", || self.order("status").contains(r#""locked":false"#));
    }
    fn end(&mut self) {
        self.order("end");
        let all = self.data("arcade/sessions");
        wait("the end", || std::fs::read_dir(&all).into_iter().flatten().count() == 0);
    }
    /// What the game found, and whether it came to a good end.
    fn play(&self, draws: &str) -> (Vec<String>, bool) {
        std::fs::write(self.h.join("draws"), draws).unwrap();
        let good = pogue(&self.h, &["--run", "psp:id-1", "--from-gui"]).status().unwrap().success();
        (std::fs::read_to_string(self.h.join("found")).unwrap().lines().map(str::to_string).collect(), good)
    }
    fn data(&self, p: &str) -> PathBuf {
        self.h.join(ours(&format!(".local/share/pogue/{p}")))
    }
    fn lent(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.data("arcade/shaders/lent")).into_iter().flatten().flatten().map(|f| f.path()).collect()
    }
}

/// What the game finds of these: Mesa's, NVIDIA's, and the program's own.
fn all(of: &[&str]) -> Vec<String> {
    let h = "0123456789abcdef";
    let mut l: Vec<String> = of.iter().flat_map(|x| [format!("{x}/{h}{h}012345"), format!("{h}{h}/{h}/{x}23456789abcdef.bin"), format!("{h}{h}/{h}/{x}23456789abcdef.toc"), format!("{x}.glshadercache")]).collect();
    l.sort();
    l
}

#[test]
fn stations_with_the_same_card_share() {
    let root = std::env::temp_dir().join(format!("pogue-shaders-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let desk = Console::open(&root.join("desk"), "Desk", std::sync::Arc::new(|| {})).unwrap();
    let (mut one, mut two, mut other) = (Pc::new(&root, "one", "Card A|1.0", &desk), Pc::new(&root, "two", "Card A|1.0", &desk), Pc::new(&root, "other", "Card B|1.0", &desk));
    // (what the manager does all the time: each station is given what fits it)
    let mut last = vec![Vec::<SharedFile>::new(); 3];
    let mut n = 0;
    let mut give = |keys: [&[u8; 32]; 3]| for (i, k) in keys.into_iter().enumerate() {
        let now: Vec<Stock> = desk.shaders_for(k);
        let files: Vec<SharedFile> = now.iter().map(|s| s.file.clone()).collect();
        n += 1;
        if files != last[i] && desk.send_files(k, &format!("plan-{n}"), std::sync::Arc::new(now)) {
            last[i] = files;
        }
    };
    let keys = [one.key, two.key, other.key];
    let mut until = |what: &str, done: &mut dyn FnMut() -> bool| wait(what, || {
        give([&keys[0], &keys[1], &keys[2]]);
        done()
    });
    let view = |k: &[u8; 32]| -> View { desk.stations().into_iter().find(|s| s.key == *k).unwrap() };
    until("the desk knows them", &mut || desk.shaders().iter().map(|a| a.members.len()).sum::<usize>() == 3 && keys.iter().all(|k| view(k).status.is_some()));
    let kinds = desk.shaders();
    assert_eq!(kinds.iter().map(|a| (a.card.as_str(), a.members.len())).collect::<std::collections::BTreeSet<_>>(), [("Card A", 2), ("Card B", 1)].into());

    // nobody supplies any yet: what a game made ends with the session, but lasts as long
    one.begin();
    assert_eq!(one.play("aa"), (vec![], true));
    assert_eq!(one.play(""), (all(&["aa"]), true));
    one.end();
    assert!(!one.data("arcade/shaders/made").exists() || std::fs::read_dir(one.data("arcade/shaders/made")).unwrap().count() == 0);

    desk.take_shaders_from(&one.key, true);
    let collects = one.data("arcade/shaders/collect.json");
    until("it was told", &mut || std::fs::read_to_string(&collects).is_ok_and(|t| t.contains('"')));
    one.begin();
    assert_eq!(one.play("aa bb"), (vec![], true));
    one.end();
    until("they are there", &mut || one.lent().len() == 1 && two.lent().len() == 1);
    assert!(other.lent().is_empty());
    // only shaders went along
    let bytes = std::fs::read(&two.lent()[0]).unwrap();
    let has = |what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
    assert!(has("own/memstick/PSP/SYSTEM/CACHE/aa.glshadercache") && !has("secret") && !has("saves/"));
    two.begin();
    assert_eq!(two.play(""), (all(&["aa", "bb"]), true));
    two.end();
    other.begin();
    assert_eq!(other.play(""), (vec![], true));
    other.end();

    // more is added to it
    one.begin();
    assert_eq!(one.play("cc"), (all(&["aa", "bb"]), true));
    one.end();
    let old = two.lent();
    until("more is there", &mut || two.lent().len() == 1 && two.lent() != old);
    // a damaged one: the game starts without
    let file = two.lent().remove(0);
    let mut b = std::fs::read(&file).unwrap();
    let middle = b.len() / 2;
    b[middle] ^= 0x55;
    std::fs::write(&file, b).unwrap();
    two.begin();
    assert_eq!(two.play(""), (vec![], true));
    two.end();

    // the driver is updated at one of them, between two games: what was made with the old one is no longer used there
    std::fs::write(two.h.join("card"), "Card A|2.0").unwrap();
    two.begin();
    assert_eq!(two.play(""), (vec![], true));
    two.end();
    std::fs::write(one.h.join("card"), "Card A|2.0").unwrap();
    until("the old ones are gone", &mut || one.lent().is_empty() && two.lent().is_empty() && desk.shaders().iter().all(|a| a.games == 0));
    until("the desk knows", &mut || desk.shaders().iter().any(|a| a.driver == "2.0" && a.members.len() == 2));
    // and comes again once one has made it
    one.begin();
    assert_eq!(one.play("dd"), (vec![], true));
    one.end();
    until("the new ones are there", &mut || one.lent().len() == 1 && two.lent().len() == 1);
    two.begin();
    assert_eq!(two.play(""), (all(&["dd"]), true));
    two.end();

    // it comes to a bad end with them: from then on it starts without there, and what it made doesn't count
    std::fs::write(two.h.join("dies"), "").unwrap();
    two.begin();
    assert_eq!(two.play(""), (all(&["dd"]), false));
    std::fs::remove_file(two.h.join("dies")).unwrap();
    two.end();
    two.begin();
    assert_eq!(two.play(""), (vec![], true));
    two.end();
    one.begin();
    assert_eq!(one.play(""), (all(&["dd"]), true));
    // at a second one too: the desk throws them away
    std::fs::write(one.h.join("dies"), "").unwrap();
    assert!(!one.play("").1);
    one.end();
    until("they are thrown away", &mut || desk.shaders().iter().all(|a| a.games == 0));
    drop((one, two, other));
    let _ = std::fs::remove_dir_all(&root);
}
