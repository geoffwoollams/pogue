//! The games of the runners that all speak alike (src/standard.rs) through Pogue's own commands, each test in a home of its
//! own, with a small script in place of every runner.
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{ours, playable};

/// (the source's key, the runner, its list's name in the tests, a console)
const ALL: [(&str, &str, &str, &str); 8] = [
    ("gamecube", "dolphin-pogue", "GAMECUBE", "wii"), ("psp", "ppsspp-pogue", "PSP", "psp"), ("dreamcast", "flycast-pogue", "DREAMCAST", "dreamcast"),
    ("nds", "melonds-pogue", "NDS", "nds"), ("cartridge", "retro-pogue", "CARTRIDGE", "snes"), ("adventure", "scummvm-pogue", "ADVENTURE", "adventure"),
    ("flash", "ruffle-pogue", "FLASH", "flash"), ("linux", "linux-pogue", "LINUX", "linux"),
];

const FAKE: &str = r#"#!/bin/bash
# what the runners do, without a console: a file says what it is, `saves` where its saves are, and `launch` runs until it is stopped
ME=$(basename "$0"); V=${ME^^}; V=${V//-/_}_DATA; D=${!V}; mkdir -p "$D"; echo "$*" >> "$D/calls"
fail() { echo "$ME: $2" >&2; printf '{"error":{"code":"%s","message":"%s"}}\n' "$1" "$2"; exit 1; }
f=$2; p=$2; [ -f "$f/run" ] && p=$2/run; [ -d "$f" ] && f=$2/game; [ "$(basename "$f")" = run ] && f=$(dirname "$f")/game
case "$1" in
  info) case "$ME $*" in (retro*--icons*|scummvm*--icons*|ruffle*--icons*) echo "usage: $ME info PATH" >&2; exit 2;; esac
        [ -f "$f" ] || { echo '[]'; exit; }
        grep -q Broken "$f" && fail damaged "cut short"
        printf '[{"path":"%s",%s}]\n' "$p" "$(grep -a -o '"name".*' "$f")" ;;
  saves) printf '{"saves":["saves/%s","../outside","/etc"],"shared":false}\n' "$(grep -a -o '"id":"[^"]*' "$f" | cut -c7-)" ;;
  settings|controllers) echo '[]' ;;
  launch) if grep -q Stuck "$f"; then trap '' TERM; sleep 300 & echo $! > "$D/child"; touch "$D/running"; while :; do sleep 0.05; done; fi
          grep -q Slow "$f" && trap 'rm -f "$D/running"; sleep 10; echo late > "$D/saves/ID-1/save"; exit 0' TERM && touch "$D/running" && mkdir -p "$D/saves/ID-1" && while :; do sleep 0.05; done
          trap 'rm -f "$D/running"; exit 0' TERM; id=$(grep -a -o '"id":"[^"]*' "$f" | cut -c7-); mkdir -p "$D/saves/$id"; date +%s%N > "$D/saves/$id/save"
          touch "$D/running"; while :; do sleep 0.05; done ;;
esac
"#;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn run(cmd: &mut Command) -> String {
    let o = cmd.output().unwrap();
    assert!(o.status.success(), "{cmd:?}: {}", text(&o));
    text(&o)
}

fn fails(cmd: &mut Command) -> String {
    let o = cmd.output().unwrap();
    assert!(!o.status.success(), "{cmd:?}: {}", text(&o));
    text(&o)
}

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

impl Home {
    fn new(name: &str) -> Home {
        use std::os::unix::fs::PermissionsExt;
        let h = Home(std::env::temp_dir().join(format!("pogue-runners-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        for d in ["srv", "run", "games"] {
            std::fs::create_dir_all(h.0.join(d)).unwrap();
        }
        std::fs::set_permissions(h.0.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        for (key, program, ..) in ALL {
            let t = h.0.join("srv").join(key);
            std::fs::create_dir_all(&t).unwrap();
            std::fs::write(t.join(program), FAKE).unwrap();
            std::fs::set_permissions(t.join(program), std::fs::Permissions::from_mode(0o755)).unwrap();
            let tar = h.0.join(format!("srv/{key}.tar"));
            run(Command::new("tar").arg("-cJf").arg(&tar).arg("-C").arg(t).arg("."));
            let hash = run(Command::new("sha256sum").arg(&tar))[..64].to_string();
            std::fs::write(h.0.join(format!("srv/{key}.list")), format!("runtime v1 {hash} 0 {}\n", tar.display())).unwrap();
        }
        h
    }

    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("LANG", "C").env("POGUE_NO_FOCUS", "1").stdin(Stdio::null());
        for (key, _, var, _) in ALL {
            c.env(format!("POGUE_TEST_{var}_LIST"), self.0.join(format!("srv/{key}.list")));
        }
        c
    }

    fn data(&self, p: &str) -> PathBuf {
        self.0.join(ours(&format!(".local/share/pogue/{p}")))
    }

    /// What there is for a player of this console's: set up, with a game.
    fn game(&self, key: &str, system: &str, what: &str) -> PathBuf {
        run(&mut self.pogue(&[&format!("--test-{key}-setup")]));
        let place = self.0.join(playable(&format!("games/{key} game")));
        std::fs::create_dir_all(&place).unwrap();
        std::fs::write(place.join("game"), format!(r#""name":"A game for {key}","id":"ID-1","system":"{system}"{what}"#)).unwrap();
        run(&mut self.pogue(&[&format!("--test-{key}-add"), &place.display().to_string()]));
        place
    }

    /// Start a game, stop it as the library does, and what the runner was called with.
    fn play(&self, key: &str) -> String {
        let (id, data) = (format!("{key}:id-1"), self.data(key).join("data"));
        let mut game = self.pogue(&["--run", &id, "--from-gui"]).spawn().unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !data.join("running").exists() {
            assert!(Instant::now() < until, "{id} didn't start: {}", read(self.data(&format!("play/{id}.json"))));
            std::thread::sleep(Duration::from_millis(30));
        }
        run(&mut self.pogue(&["--stop", &id]));
        assert!(game.wait().unwrap().success() && !data.join("running").exists());
        read(data.join("calls")).lines().rfind(|l| l.starts_with("launch")).unwrap().to_string()
    }
}

/// Each is set up, has its game in the library, plays it, keeps copies of its saves, and lets go of it.
#[test]
fn each_of_them_plays() {
    let h = Home::new("each");
    std::thread::scope(|s| for (key, .., system) in ALL {
        let h = &h;
        s.spawn(move || {
            let place = h.game(key, system, "");
            let games = run(&mut h.pogue(&["--list-games"]));
            assert_eq!(games.matches(&format!("{key}:id-1\tA game for {key}")).count(), 1, "{games}");
            assert!(read(h.data(key).join("games.json")).contains(&format!(r#""system": "{system}""#)));
            std::fs::write(h.data(key).join("options.json"), r#"{"id-1":{"set":{"show_fps":"on","gone":"x","window":"sideways"}}}"#).unwrap();
            let said = h.play(key);
            assert!(said.starts_with(&format!("launch {} --title A game for {key}", place.display())), "{said}");
            assert_eq!(said.contains("show_fps=on"), !["adventure", "linux"].contains(&key), "{said}");
            assert!(!said.contains("gone") && !said.contains("sideways"), "{said}");
            // what it keeps, and nothing outside its data folder
            let kept = read(h.data(key).join("saves.json"));
            assert!(kept.contains("saves/ID-1") && !kept.contains("outside") && !kept.contains("etc"), "{key}: {kept}");
            // removed: its files are the player's
            std::fs::create_dir_all(h.data(key).join("data/saves/ID-2")).unwrap();
            run(&mut h.pogue(&[&format!("--test-{key}-remove"), "id-1"]));
            let left = |d: &str| h.data(key).join("data/saves").join(d).exists();
            assert!(!left("ID-1") && left("ID-2") && place.join("game").exists(), "{key}");
            assert!(!run(&mut h.pogue(&["--list-games"])).contains(&format!("{key}:")));
        });
    });
}

/// Options that can't be read may have kept a game from the network: it isn't started without them.
#[test]
fn options_that_are_damaged() {
    let h = Home::new("options");
    let (key, .., system) = ALL[0];
    h.game(key, system, "");
    let options = h.data(key).join("options.json");
    let id = format!("{key}:id-1");
    for bad in ["{\"id-1\":", r#"{"id-1":{"windowed":"often"}}"#] {
        std::fs::write(&options, bad).unwrap();
        assert!(!h.pogue(&["--run", &id, "--from-gui"]).output().unwrap().status.success());
        let record = read(h.data(&format!("play/{id}.json")));
        assert!(record.contains("can't read this game's options") && record.contains("options.json"), "{record}");
        assert_eq!(read(&options), bad);
    }
    // another game's are no matter
    std::fs::write(&options, r#"{"id-2":{"windowed":"often"}}"#).unwrap();
    h.play(key);
}

/// One that takes long to end gets that time: its last save is there, and copied, and it is no crash. One that never does is
/// ended with what it started.
#[test]
fn slow_to_end() {
    let h = Home::new("slow");
    std::thread::scope(|s| {
        s.spawn(|| {
            h.game("linux", "linux", r#","x":"Slow""#);
            h.play("linux");
            assert_eq!(read(h.data("linux/data/saves/ID-1/save")), "late\n");
            let record = read(h.data("play/linux:id-1.json"));
            assert!(record.contains(r#""last_stopped": true"#) && record.contains(r#""last_error": null"#) && record.contains(r#""last_exit": 0"#), "{record}");
            assert!(read(h.data("history/linux:id-1/index.json")).contains("save"), "no copy of the last save");
        });
        s.spawn(|| {
            let place = h.game("nds", "nds", r#","x":"Stuck""#);
            assert!(place.exists());
            let mut game = h.pogue(&["--run", "nds:id-1", "--from-gui"]).spawn().unwrap();
            let child = h.data("nds/data/child");
            let until = Instant::now() + Duration::from_secs(20);
            while read(&child).is_empty() || !h.data("nds/data/running").exists() {
                assert!(Instant::now() < until, "it didn't start");
                std::thread::sleep(Duration::from_millis(30));
            }
            run(&mut h.pogue(&["--stop", "nds:id-1"]));
            assert!(game.wait().unwrap().success());
            let there = || std::fs::read_to_string(format!("/proc/{}/cmdline", read(&child).trim())).is_ok_and(|c| c.contains("sleep"));
            let until = Instant::now() + Duration::from_secs(3);
            while there() {
                assert!(Instant::now() < until, "what it started is still there");
                std::thread::sleep(Duration::from_millis(30));
            }
        });
    });
}

/// Where a list has nothing yet, that is said, and nothing is left behind.
#[test]
fn nothing_to_download_yet() {
    let h = Home::new("empty");
    for (i, (key, ..)) in ALL.into_iter().enumerate() {
        let list = h.0.join(format!("srv/{key}.list"));
        if i % 2 == 0 { std::fs::write(list, "# nothing yet\n").unwrap() } else { std::fs::remove_file(list).unwrap() }
        let said = fails(&mut h.pogue(&[&format!("--test-{key}-setup")]));
        assert!(said.contains("can't be downloaded at the moment"), "{key}: {said}");
    }
    assert_eq!(run(&mut h.pogue(&["--list-games"])).lines().filter(|l| l.contains(':')).count(), 0);
}

/// What the runner says of a file it can't play is said in the player's words.
#[test]
fn a_game_that_is_damaged() {
    let h = Home::new("damaged");
    run(&mut h.pogue(&["--test-nds-setup"]));
    let f = h.0.join("games/x.nds");
    std::fs::write(&f, "Broken").unwrap();
    assert!(fails(&mut h.pogue(&["--test-nds-add", &f.display().to_string()])).contains("its files are damaged or incomplete"));
}

/// A Linux game goes to another computer with its folder, without what it saved there, and is asked about again there.
#[test]
fn a_linux_game_in_a_folder_goes_along() {
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
    let (h, to) = (Home::new("folder-from"), Home::new("folder-to"));
    let place = h.0.join(playable("games/linux game"));
    std::fs::create_dir_all(place.join("game-data")).unwrap();
    std::fs::create_dir_all(place.join("lib")).unwrap();
    for (f, what) in [("run", "#!/bin/sh"), ("lib/libx.so.1", "\x7fELF"), ("lib/helper", "\x7fELF"), ("lib/readme", "words")] {
        std::fs::write(place.join(f), what).unwrap();
    }
    std::fs::set_permissions(place.join("lib/helper"), std::fs::Permissions::from_mode(0o755)).unwrap();
    symlink("libx.so.1", place.join("lib/libx.so")).unwrap();
    h.game("linux", "linux", r#","kind":"script","executable":false"#);
    // (Ren'Py's games save there)
    std::fs::remove_dir(place.join("game-data")).unwrap();
    let text = read(place.join("game"));
    let bundle = h.0.join("a.pogue").display().to_string();
    run(&mut h.pogue(&["--bundle", &bundle, "linux:id-1"]));
    run(&mut to.pogue(&["--test-linux-setup"]));
    run(&mut to.pogue(&["--test-unbundle", &bundle]));
    let there = std::fs::read_dir(to.0.join(ours("Games/Pogue/Linux"))).unwrap().next().unwrap().unwrap().path();
    assert_eq!((read(there.join("game")), read(there.join("lib/libx.so"))), (text, "\x7fELF".to_string()));
    let mode = |f: &str| std::fs::metadata(there.join(f)).unwrap().permissions().mode() & 0o111;
    assert_eq!((mode("run"), mode("lib/helper")), (0, 0));
    // (what Pogue itself did to them since they were noted isn't a change)
    let list = std::fs::read_dir(to.data("put-there")).unwrap().next().unwrap().unwrap().path();
    let list: serde_json::Value = serde_json::from_str(&read(list)).unwrap();
    let noted = list["changed"].as_object().unwrap();
    assert!(noted.contains_key("lib/helper") && noted.iter().all(|(f, t)| {
        let m = std::fs::metadata(there.join(f)).unwrap();
        *t == serde_json::json!([m.ctime(), m.ctime_nsec()])
    }), "{list}");
    // it can go on from there, too
    let again = h.0.join("b.pogue").display().to_string();
    run(&mut to.pogue(&["--bundle", &again, "linux:id-1"]));
    // a program whose folder isn't known, or is everybody's, doesn't take along what is beside it
    std::fs::write(h.0.join(playable("games/letter")), "private").unwrap();
    run(&mut h.pogue(&["--test-linux-add", &place.join("run").display().to_string()]));
    let said: serde_json::Value = serde_json::from_str(&run(&mut h.pogue(&["--games-for-stations"]))).unwrap();
    assert!(said[0]["why"].as_str().unwrap().contains("whole folder"), "{said}");
}

/// Games that come go into the folder chosen for them. When that isn't there, nothing is put anywhere else.
#[test]
fn new_games_go_into_the_folder_chosen() {
    let h = Home::new("games-folder");
    h.game("nds", "nds", "");
    let bundle = h.0.join("a.pogue").display().to_string();
    run(&mut h.pogue(&["--bundle", &bundle, "nds:id-1"]));
    let choose = |s: serde_json::Value| {
        std::fs::create_dir_all(h.0.join(ours(".config/pogue"))).unwrap();
        std::fs::write(h.0.join(ours(".config/pogue/settings.json")), s.to_string()).unwrap();
    };
    let there = |d: &str| files_below(&h.0.join(d));
    // (PogueDev says of its own folder there that it is its own)
    let no_games = || there("Games").iter().all(|f| f.ends_with(".pogue-dev") || f.ends_with(".pogue-ignore")) && (cfg!(feature = "dev") || !h.0.join("Games").exists());
    let disk = h.0.join("disk/My games");
    choose(serde_json::json!({ "games_folder": disk }));
    let said = fails(&mut h.pogue(&["--test-unbundle", &bundle]));
    assert!(said.contains("isn't there at the moment") && !disk.exists() && no_games(), "{said}");
    std::fs::create_dir_all(&disk).unwrap();
    // the empty folder a disk is put in, without the disk
    choose(serde_json::json!({ "games_folder": disk, "games_folder_disk": h.0.join("disk") }));
    assert!(fails(&mut h.pogue(&["--test-unbundle", &bundle])).contains("isn't there at the moment") && there("disk").is_empty());
    choose(serde_json::json!({ "games_folder": disk }));
    run(&mut h.pogue(&["--test-unbundle", &bundle]));
    assert!(there("disk/My games/Nintendo DS").len() == 1 && no_games(), "{:?}", there("disk"));
    // one that can't be written to is an error of that game's too
    use std::os::unix::fs::PermissionsExt;
    let shut = h.0.join("shut");
    std::fs::create_dir_all(&shut).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o555)).unwrap();
    choose(serde_json::json!({ "games_folder": shut }));
    assert!(fails(&mut h.pogue(&["--test-unbundle", &bundle])).contains("shut") && no_games());
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn files_below(d: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(d).into_iter().flatten().flatten().flat_map(|e| if e.path().is_dir() { files_below(&e.path()) } else { vec![e.path()] }).collect()
}
