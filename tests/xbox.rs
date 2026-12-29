//! Original Xbox games through Pogue's own commands (`--test-xbox-…`, `--run`, `--stop`, `--list-games`), each test in a
//! home of its own, with a small script in place of xbox-pogue and its download as a file here.
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::ours;

const FAKE: &str = r#"#!/bin/bash
# what xbox-pogue does, without a console: a game is any .iso, named as its file, and `launch` runs until it is stopped
D=$XBOX_POGUE_DATA; mkdir -p "$D"; echo "$*" >> "$D/calls"
fail() { printf '{\n  "error": {\n    "code": "%s",\n    "message": "%s"\n  }\n}\n' "$1" "$2"; echo "xbox-pogue: $2" >&2; exit "${3:-1}"; }
case "$1" in
  info) case "$2" in *Cut*) fail incomplete "the game's files are damaged";; esac
        printf '['; s=; for f in "$2" "$2"/*; do case "$f" in *.iso) ;; *) continue;; esac; [ -f "$f" ] || continue
          n=$(basename "$f" .iso); printf '%s{"path":"%s","name":"%s","title_id":"%s","version":1,"regions":["PAL"],"icon":null}' "$s" "$f" "$n" "$(tail -c 8 "$f")"; s=,; done; echo ']' ;;
  patches) echo '[{"name":"Wide","kind":"widescreen","author":"","description":""}]' ;;
  settings) cat "$D/settings" 2> /dev/null ;;
  controllers) echo '[{"id":"0300","name":"Pad"}]' ;;
  launch) env | grep ^POGUE_OVERLAY_ | sort > "$D/env"
          case "$2" in *Broken*) echo "a driver's { noise"; fail no-graphics "no Vulkan";; *Crash*) fail crashed "the game crashed" 139;; *Killed*) kill -SEGV $$;; *Second*) case "$D" in *-2) fail crashed "the game crashed" 139;; esac;; esac
          trap 'rm -f "$D/running"; exit 0' TERM; touch "$D/running"; while :; do sleep 0.05; done ;;
esac
"#;

/// In place of the windows' holder: starts what it is told to, asks them to end when it is, and tells how each did.
const SHARE: &str = r#"#!/usr/bin/env python3
import json, os, signal, subprocess, sys, time
spec = json.load(sys.stdin)
json.dump(spec, open(os.environ["HOME"] + "/spec", "w"))
all = []
signal.signal(signal.SIGTERM, lambda *_: [p.terminate() for p in all])
for i in spec["instances"]:
    env = {k: v for k, v in {**os.environ, **i["env"]}.items() if v is not None}
    out = open(i["stdout"], "a")
    all.append(subprocess.Popen(i["command"], env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=out))
left = dict(enumerate(all))
while left:
    time.sleep(0.05)
    for n in [n for n, p in left.items() if p.poll() is not None]:
        code = left.pop(n).returncode
        print(json.dumps({"instance": n, "code": code if code >= 0 else None, "signal": -code if code < 0 else None}), flush=True)
"#;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(cmd: &mut Command) -> Output {
    let o = cmd.output().unwrap();
    assert!(o.status.success(), "{cmd:?}: {}", text(&o));
    o
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn sha256(p: &Path) -> String {
    String::from_utf8_lossy(&run(Command::new("sha256sum").arg(p)).stdout)[..64].to_string()
}

impl Home {
    fn new(name: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-xbox-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        for d in ["srv", "run", "games"] {
            std::fs::create_dir_all(h.0.join(d)).unwrap();
        }
        h.publish("1");
        h
    }

    /// The download of version `v`.
    fn publish(&self, v: &str) {
        use std::os::unix::fs::PermissionsExt;
        let s = self.0.join("srv");
        std::fs::create_dir_all(s.join("t/mods")).unwrap();
        std::fs::write(s.join("t/mods/a"), v).unwrap();
        std::fs::write(s.join("t/xbox-pogue"), format!("{FAKE}# version {v}\n")).unwrap();
        std::fs::set_permissions(s.join("t/xbox-pogue"), std::fs::Permissions::from_mode(0o755)).unwrap();
        run(Command::new("tar").arg("-cJf").arg(s.join("runtime")).arg("-C").arg(s.join("t")).arg("."));
        std::fs::write(s.join("list"), format!("# what is here\nruntime v{v} {} 0 {}\n", sha256(&s.join("runtime")), s.join("runtime").display())).unwrap();
    }

    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("POGUE_TEST_XBOX_LIST", self.0.join("srv/list")).stdin(Stdio::null());
        c
    }

    fn data(&self, p: &str) -> PathBuf {
        self.0.join(ours(&format!(".local/share/pogue/{p}")))
    }

    fn games(&self) -> String {
        text(&run(&mut self.pogue(&["--list-games"])))
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.data("xbox/data/calls")).unwrap_or_default()
    }

    /// A disc image with the console's file system and this game on it, its title id at the end.
    fn disc(&self, name: &str, id: &str, program: &str) -> String {
        let mut d = vec![0u8; 0x10000];
        d.extend(b"MICROSOFT*XBOX*MEDIA");
        d.extend([33u32, 2048].map(u32::to_le_bytes).concat());
        d.resize(33 * 2048, 0);
        d.extend([0u32, 40, 100].map(u32::to_le_bytes).concat());
        d.extend([0x80, program.len() as u8]);
        d.extend(program.as_bytes());
        d.resize(34 * 2048, 0xFF);
        d.extend(id.as_bytes());
        let f = self.0.join("games").join(format!("{name}.iso"));
        std::fs::write(&f, d).unwrap();
        f.display().to_string()
    }
    fn iso(&self, name: &str, id: &str) -> String {
        self.disc(name, id, "default.xbe")
    }

    fn wait(&self, what: &str, f: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(15);
        while !f() {
            assert!(Instant::now() < until, "waiting for {what}; calls:\n{}", self.calls());
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

#[test]
fn set_up_add_play_and_remove() {
    let h = Home::new("all");
    run(&mut h.pogue(&["--test-xbox-setup"]));
    assert!(h.data("xbox/runtime/mods/a").is_file());
    assert_eq!(std::fs::read_dir(h.0.join(ours(".cache/pogue/xbox"))).unwrap().count(), 1);

    // a folder of games, and what isn't one
    for (name, id) in [("Racing", "4D530003"), ("Broken", "000000B0"), ("Crash", "000000C0"), ("Killed", "000000D0")] {
        h.iso(name, id);
    }
    let folder = h.0.join("games").display().to_string();
    run(&mut h.pogue(&["--test-xbox-add", &folder]));
    assert!(h.games().contains("xbox:4d530003\tRacing") && h.games().contains("xbox:000000b0\tBroken"), "{}", h.games());
    let o = h.pogue(&["--test-xbox-add", "/etc", &h.iso("Cut", "00000001")]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("no Xbox game was found") && text(&o).contains("Cut.iso: its files are damaged"), "{}", text(&o));
    let launcher = h.0.join(ours(".local/share/applications/pogue-xbox-4d530003.desktop"));
    assert!(std::fs::read_to_string(&launcher).unwrap().contains("xbox:4d530003"));

    // played with its options and by the players chosen, without a patch that isn't there any more, then stopped as the
    // library does
    std::fs::write(h.data("xbox/options.json"), r#"{"4d530003":{"patches":["Gone", "Wide"],"windowed":true,"resolution":2,"vibration":false}}"#).unwrap();
    std::fs::write(h.data("xbox/players.json"), r#"{"0300#2":2}"#).unwrap();
    let running = h.data("xbox/data/running");
    for (full, end) in [("", "--title Racing --patch Wide --set resolution=2 --set rumble=off --set language=en --player 0300#2=2 --windowed"),
                        ("1", "--set language=en --player 0300#2=2")] {
        let mut game = h.pogue(&["--run", "xbox:4d530003", "--from-gui"]).env("UWP_GUI_FULLSCREEN", full).spawn().unwrap();
        h.wait("the game to start", || running.exists());
        assert!(h.calls().trim_end().ends_with(end), "{}", h.calls());
        run(&mut h.pogue(&["--stop", "xbox:4d530003"]));
        assert!(game.wait().unwrap().success() && !running.exists());
    }
    let env = std::fs::read_to_string(h.data("xbox/data/env")).unwrap();
    assert!(env.contains("POGUE_OVERLAY_LANGUAGE=en\n") && env.contains("POGUE_OVERLAY_GAMERTAG=") && env.contains("POGUE_OVERLAY_GAMERPIC=/"), "{env}");
    let record = |id: &str| std::fs::read_to_string(h.data(&format!("play/xbox:{id}.json"))).unwrap();
    assert!(record("4d530003").contains("\"last_stopped\": true"), "{}", record("4d530003"));

    // ones that don't start, and that crash, say why
    for (id, why) in [("000000b0", "Xbox games need Vulkan"), ("000000c0", "the game crashed"), ("000000d0", "the game crashed")] {
        assert!(!h.pogue(&["--run", &format!("xbox:{id}"), "--from-gui"]).status().unwrap().success());
        assert!(record(id).contains(why), "{}", record(id));
    }

    // removed: its record, launcher, options, saves and states, and not its files or another game's saves
    let saves = |id: &str| h.data(&format!("xbox/data/hdd/Partition1/UDATA/{id}"));
    std::fs::create_dir_all(saves("4d530003")).unwrap();
    std::fs::create_dir_all(saves("000000b0")).unwrap();
    std::fs::create_dir_all(h.data("xbox/data/states/4D530003.1")).unwrap();
    run(&mut h.pogue(&["--test-xbox-remove", "4d530003"]));
    assert!(!h.games().contains("4d530003") && !launcher.exists() && !h.data("play/xbox:4d530003.json").exists());
    assert!(!saves("4d530003").exists() && !h.data("xbox/data/states/4D530003.1").exists());
    assert!(saves("000000b0").exists() && h.0.join("games/Racing.iso").exists());
    assert!(!std::fs::read_to_string(h.data("xbox/options.json")).unwrap().contains("4d530003"));
}

#[test]
fn several_players_at_one_computer() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("several");
    run(&mut h.pogue(&["--test-xbox-setup"]));
    for (name, id) in [("Racing", "4D530003"), ("Second", "000000E0"), ("Broken", "000000B0")] {
        h.iso(name, id);
    }
    run(&mut h.pogue(&["--test-xbox-add", &h.0.join("games").display().to_string()]));
    let share = h.0.join("share");
    std::fs::write(&share, SHARE).unwrap();
    std::fs::set_permissions(&share, std::fs::Permissions::from_mode(0o755)).unwrap();
    let start = |id: &str| {
        let mut c = h.pogue(&["--run", &format!("xbox:{id}"), "--from-gui"]);
        c.env("POGUE_SEVERAL", "").env("POGUE_TEST_SHARE", &share);
        c
    };
    let record = |id: &str| std::fs::read_to_string(h.data(&format!("play/xbox:{id}.json"))).unwrap();
    let main = h.data("xbox/data");
    std::fs::create_dir_all(main.join("hdd")).unwrap();
    std::fs::write(main.join("hdd/eeprom.bin"), "one console").unwrap();

    // a runner that can't keep the controllers apart isn't started so
    assert!(!start("4d530003").status().unwrap().success());
    assert!(record("4d530003").contains("has to be updated first"), "{}", record("4d530003"));
    std::fs::write(main.join("settings"), r#"[{"name":"lan_peers"},{"name":"--only-players"}]"#).unwrap();

    // two: the controller's player has the console that was always there, the keyboard's one of their own
    let running = |n: &str| h.data(&format!("xbox/data{n}/running"));
    let mut game = start("4d530003").spawn().unwrap();
    h.wait("both to start", || running("").exists() && running("-2").exists());
    let calls = |n: &str| std::fs::read_to_string(h.data(&format!("xbox/data{n}/calls"))).unwrap();
    assert!(calls("").trim_end().ends_with("--player 0300=1 --only-players"), "{}", calls(""));
    assert!(calls("-2").trim_end().ends_with("--player keyboard=1 --only-players") && !calls("-2").contains("--windowed"), "{}", calls("-2"));
    assert!(std::fs::read_to_string(h.data("xbox/data-2/env")).unwrap().contains("POGUE_OVERLAY_GAMERTAG=Player 2\n"));
    assert!(!h.data("xbox/data-2/hdd").exists() && h.data("xbox/data-2/patches/mods").is_symlink());
    let spec = std::fs::read_to_string(h.0.join("spec")).unwrap();
    assert!(spec.contains("\"keyboard\": true") && spec.contains("\"spread\": true"), "{spec}");
    run(&mut h.pogue(&["--stop", "xbox:4d530003"]));
    assert!(game.wait().unwrap().success() && !running("").exists() && !running("-2").exists());
    let r = record("4d530003");
    assert!(r.contains("\"last_stopped\": true") && r.contains("\"sessions\": 1"), "{r}");

    // one that crashes leaves the other alone, and the game didn't fail. Each has the player's name, with a number, where the runner can
    assert!(!calls("-2").contains("player_name"));
    std::fs::write(main.join("settings"), r#"[{"name":"player_name"},{"name":"--only-players"}]"#).unwrap();
    let mut game = start("000000e0").spawn().unwrap();
    h.wait("the first to start", || running("").exists());
    std::thread::sleep(Duration::from_millis(500));
    assert!(running("").exists() && game.try_wait().unwrap().is_none());
    let named = |n: &str| calls(n).lines().last().unwrap().split_once(" --set player_name=").unwrap().1.to_string();
    assert!(!named("").is_empty() && named("-2").ends_with(" 2") && named("").starts_with(named("-2").trim_end_matches(" 2")), "{}", calls("-2"));
    let pid = text(&run(Command::new("pgrep").args(["-f", &format!("{} launch.*Second", h.data("xbox/runtime/xbox-pogue").display())])));
    run(Command::new("kill").args(pid.split_whitespace()));
    assert!(game.wait().unwrap().success());
    let r = record("000000e0");
    assert!(r.contains("player 2's game ended by itself: the game crashed") && r.contains("\"last_error\": null"), "{r}");
    // and it's told when the others are stopped later
    let mut game = start("000000e0").spawn().unwrap();
    h.wait("the first to start", || running("").exists());
    std::thread::sleep(Duration::from_millis(1000));
    run(&mut h.pogue(&["--stop", "xbox:000000e0"]));
    assert!(game.wait().unwrap().success());
    let r = record("000000e0");
    assert!(r.contains("player 2's game ended by itself: the game crashed") && r.contains("\"last_stopped\": true"), "{r}");
    // all of them: it did
    assert!(!start("000000b0").status().unwrap().success());
    assert!(record("000000b0").contains("Xbox games need Vulkan"), "{}", record("000000b0"));

    // more players than controllers, and a removed game's saves are gone from every console
    std::fs::write(h.data("xbox/instances.json"), r#"{"4d530003":{"count":3}}"#).unwrap();
    assert!(!start("4d530003").status().unwrap().success());
    assert!(record("4d530003").contains("enough controllers for 3 players"), "{}", record("4d530003"));
    // nobody else's is taken for one that isn't there
    std::fs::write(h.data("xbox/instances.json"), r#"{"4d530003":{"count":2,"devices":["0300#2","keyboard"]}}"#).unwrap();
    assert!(!start("4d530003").status().unwrap().success());
    assert!(record("4d530003").contains("player 1's controller isn't plugged in"), "{}", record("4d530003"));
    let saves = |n: &str| h.data(&format!("xbox/data{n}/hdd/Partition1/UDATA/4d530003"));
    std::fs::create_dir_all(saves("")).unwrap();
    std::fs::create_dir_all(saves("-2")).unwrap();
    run(&mut h.pogue(&["--test-xbox-remove", "4d530003"]));
    assert!(!saves("").exists() && !saves("-2").exists() && main.join("hdd/eeprom.bin").exists());
    assert!(!std::fs::read_to_string(h.data("xbox/instances.json")).unwrap().contains("4d530003"));
}

#[test]
fn nothing_to_download_and_updates() {
    let h = Home::new("update");
    let list = h.0.join("srv/list");
    let good = std::fs::read_to_string(&list).unwrap();
    // no list, one without entries, and one only for a later Pogue
    std::fs::remove_file(&list).unwrap();
    for list_text in [None, Some("# There is no release yet\n".to_string()), Some(good.replace(" 0 /", " 99.0 /"))] {
        if let Some(t) = list_text {
            std::fs::write(&list, t).unwrap();
        }
        let o = h.pogue(&["--test-xbox-setup"]).output().unwrap();
        assert!(!o.status.success() && text(&o).contains("can't be downloaded at the moment"), "{}", text(&o));
        assert!(!h.data("xbox/runtime").exists());
    }
    std::fs::write(&list, good).unwrap();
    run(&mut h.pogue(&["--test-xbox-setup"]));
    let runtime = || std::fs::read_to_string(h.data("xbox/runtime/xbox-pogue")).unwrap();
    assert!(runtime().ends_with("# version 1\n"));
    h.publish("2");
    run(&mut h.pogue(&["--test-xbox-setup"]));
    assert!(runtime().ends_with("# version 2\n"));
    // one that isn't the one listed is never used, and the list gone again changes nothing
    h.publish("3");
    std::fs::write(h.0.join("srv/runtime"), "something else").unwrap();
    assert!(!h.pogue(&["--test-xbox-setup"]).status().unwrap().success());
    std::fs::remove_file(&list).unwrap();
    assert!(!h.pogue(&["--test-xbox-setup"]).status().unwrap().success());
    assert!(runtime().ends_with("# version 2\n"));
}

#[test]
fn the_offline_installers_files_need_no_internet() {
    let h = Home::new("offline");
    let cache = h.0.join(ours(".cache/pogue/xbox"));
    std::fs::create_dir_all(&cache).unwrap();
    let srv = h.0.join("srv");
    let list = std::fs::read_to_string(srv.join("list")).unwrap().replace(&srv.display().to_string(), "/nowhere");
    std::fs::write(cache.join("downloads_xbox.txt"), list).unwrap();
    std::fs::rename(srv.join("runtime"), cache.join(sha256(&srv.join("runtime")))).unwrap();
    std::fs::remove_file(srv.join("list")).unwrap();
    run(&mut h.pogue(&["--test-xbox-setup"]));
    assert!(h.data("xbox/runtime/xbox-pogue").is_file());
}

#[test]
fn each_console_is_told_by_its_discs() {
    let h = Home::new("told");
    let (one, two) = (h.iso("A", "00000001"), h.disc("B", "00000002", "default.xex"));
    let o = text(&run(&mut h.pogue(&["--test-consoles", &one, &two, &h.0.join("games").display().to_string(), "/etc"])));
    let said: Vec<&str> = o.lines().filter_map(|l| l.split('\t').next()).collect();
    assert_eq!((said[0], said[1], said[3]), ("Games([Xbox])", "Games([Xbox360])", "Other"), "{o}");
    assert!(said[2].contains("Xbox360") && said[2].contains("Xbox,") || said[2].ends_with("Xbox])"), "{o}");
}
