//! Xbox 360 games through Pogue's own commands (`--test-xbox360-…`, `--run`, `--stop`, `--list-games`), each test in a
//! home of its own, with a small script in place of xenia-pogue and its downloads as files here.
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::ours;

const FAKE: &str = r#"#!/bin/bash
# what xenia-pogue does, without a console: a game is any .iso, named as its file, and `launch` runs until it is stopped
D=$XENIA_POGUE_DATA; mkdir -p "$D"; echo "$*" >> "$D/calls"
case "$1" in
  info) printf '['; s=; for f in "$2" "$2"/*; do case "$f" in *.iso) ;; *) continue;; esac; [ -f "$f" ] || continue
          n=$(basename "$f" .iso); printf '%s{"path":"%s","name":"%s","title_id":"%s","media_id":"1","hash":"%s","icon":null,"discs":[]}' "$s" "$f" "${n%% disc*}" "$(tail -c 8 "$f")" "$n"; s=,; done; echo ']' ;;
  content) [ -f "$3" ] && grep -q "^EXTRA" "$3" || { [ "$2" = list ] && echo '[]'; exit 0; }
          grep -q broken "$3" && [ "$2" = install ] && { echo "xenia-pogue: the file is damaged or incomplete: $3" >&2; exit 1; }
          [ "$2" = install ] && echo '{"progress": {"done": 1, "total": 2}}' && echo '{"progress": null}'
          printf '[{"kind":"dlc","title_id":"%s","name":"More","game":"Its Game","installed":true}]' "$(sed -n 2p "$3")" ;;
  settings) cat "$D/knows" 2> /dev/null || echo '[]' ;;
  controllers) echo '[{"id":"0300","name":"Pad"}]' ;;
  launch) case "$2" in *Broken*) echo "xenia-pogue: disc 2 of the game is missing" >&2; exit 1;; esac
          trap 'rm -f "$D/running"; exit 0' TERM; touch "$D/running"; while :; do sleep 0.05; done ;;
esac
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
        let h = Home(std::env::temp_dir().join(format!("pogue-xbox360-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        for d in ["srv", "run", "games"] {
            std::fs::create_dir_all(h.0.join(d)).unwrap();
        }
        h.publish("1");
        h
    }

    /// The downloads of version `v`: the runtime, and the patches as their repository's archive has them.
    fn publish(&self, v: &str) {
        use std::os::unix::fs::PermissionsExt;
        let s = self.0.join("srv");
        let (t, p) = (s.join("t"), s.join("game-patches-abc"));
        for d in [&t, &p.join("patches"), &p.join("docs")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(t.join("xenia-pogue"), format!("{FAKE}# version {v}\n")).unwrap();
        std::fs::set_permissions(t.join("xenia-pogue"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(p.join("patches/1 - A.patch.toml"), v).unwrap();
        std::fs::write(p.join("docs/x.md"), v).unwrap();
        run(Command::new("tar").arg("-cJf").arg(s.join("runtime")).arg("-C").arg(&t).arg("."));
        run(Command::new("tar").arg("-czf").arg(s.join("patches")).arg("-C").arg(&s).arg("game-patches-abc"));
        let list: String = ["runtime", "patches"].iter().map(|n| format!("{n} v{v} {} 0 {}\n", sha256(&s.join(n)), s.join(n).display())).collect();
        std::fs::write(s.join("list"), list).unwrap();
    }

    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("POGUE_TEST_XBOX360_LIST", self.0.join("srv/list")).stdin(Stdio::null());
        c
    }

    fn data(&self, p: &str) -> PathBuf {
        self.0.join(ours(&format!(".local/share/pogue/{p}")))
    }

    fn games(&self) -> String {
        text(&run(&mut self.pogue(&["--list-games"])))
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.data("xbox360/data/calls")).unwrap_or_default()
    }

    /// A disc image with the console's file system, its title id at the end.
    fn iso(&self, name: &str, id: &str) -> String {
        let mut d = vec![0u8; 0x10100];
        d[0x10000..0x10014].copy_from_slice(b"MICROSOFT*XBOX*MEDIA");
        d.extend(id.as_bytes());
        let f = self.0.join("games").join(format!("{name}.iso"));
        std::fs::write(&f, d).unwrap();
        f.display().to_string()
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
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    // of the patches' repository, only the patches
    assert!(h.data("xbox360/data/patches/1 - A.patch.toml").is_file());
    assert_eq!(std::fs::read_dir(h.data("xbox360/data/patches")).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(h.0.join(ours(".cache/pogue/xbox360"))).unwrap().count(), 1);

    // a folder of games, and what isn't one
    h.iso("Wet", "425307DB");
    h.iso("Broken", "000000B0");
    let folder = h.0.join("games").display().to_string();
    run(&mut h.pogue(&["--test-xbox360-add", &folder]));
    assert!(h.games().contains("xbox360:425307db\tWet") && h.games().contains("xbox360:000000b0\tBroken"), "{}", h.games());
    let o = h.pogue(&["--test-xbox360-add", "/etc"]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("no Xbox 360 game was found"), "{}", text(&o));
    let launcher = h.0.join(ours(".local/share/applications/pogue-xbox360-425307db.desktop"));
    assert!(std::fs::read_to_string(&launcher).unwrap().contains("xbox360:425307db"));

    // played with its patches, by the players chosen, then stopped as the library does
    std::fs::write(h.data("xbox360/options.json"), r#"{"425307db":{"patches":["60 FPS"],"windowed":true,"resolution":1,"vibration":false}}"#).unwrap();
    std::fs::write(h.data("xbox360/players.json"), r#"{"0300#2":2}"#).unwrap();
    let running = h.data("xbox360/data/running");
    for (full, end) in [
        ("", "--patch 60 FPS --set draw_resolution_scale_x=1 --set draw_resolution_scale_y=1 --set vibration=false --set license_mask=1 --player 0300#2=2 --windowed"),
        ("1", "--patch 60 FPS --set draw_resolution_scale_x=1 --set draw_resolution_scale_y=1 --set vibration=false --set license_mask=1 --player 0300#2=2")] {
        let mut game = h.pogue(&["--run", "xbox360:425307db", "--from-gui"]).env("UWP_GUI_FULLSCREEN", full).spawn().unwrap();
        h.wait("the game to start", || running.exists());
        assert!(h.calls().trim_end().ends_with(end), "{}", h.calls());
        run(&mut h.pogue(&["--stop", "xbox360:425307db"]));
        assert!(game.wait().unwrap().success() && !running.exists());
    }
    let record = |id: &str| std::fs::read_to_string(h.data(&format!("play/xbox360:{id}.json"))).unwrap();
    assert!(record("425307db").contains("\"last_stopped\": true"), "{}", record("425307db"));

    // one that doesn't start says why
    assert!(!h.pogue(&["--run", "xbox360:000000b0", "--from-gui"]).status().unwrap().success());
    assert!(record("000000b0").contains("it asks for disc 2"), "{}", record("000000b0"));

    // removed: its record, launcher, options and saves, and not its files or another game's saves
    let saves = |id: &str| h.data(&format!("xbox360/data/content/E030000000000001/{id}"));
    std::fs::create_dir_all(saves("425307DB")).unwrap();
    std::fs::create_dir_all(saves("000000B0")).unwrap();
    run(&mut h.pogue(&["--test-xbox360-remove", "425307db"]));
    assert!(!h.games().contains("425307db") && !launcher.exists() && !h.data("play/xbox360:425307db.json").exists());
    assert!(!saves("425307DB").exists() && saves("000000B0").exists() && h.0.join("games/Wet.iso").exists());
    assert!(!std::fs::read_to_string(h.data("xbox360/options.json")).unwrap().contains("425307db"));
}

#[test]
fn on_the_internet_only_where_it_was_chosen() {
    let h = Home::new("internet");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    run(&mut h.pogue(&["--test-xbox360-add", &h.iso("Wet", "425307DB")]));
    let running = h.data("xbox360/data/running");
    let asked = |own: &str| {
        std::fs::write(h.data("xbox360/options.json"), format!(r#"{{"425307db":{{{own}}}}}"#)).unwrap();
        let mut game = h.pogue(&["--run", "xbox360:425307db", "--from-gui"]).spawn().unwrap();
        h.wait("the game to start", || running.exists());
        run(&mut h.pogue(&["--stop", "xbox360:425307db"]));
        assert!(game.wait().unwrap().success() && !running.exists());
        h.calls().trim_end().lines().last().unwrap().contains("--set internet=on")
    };
    // (one from before there was this would refuse it)
    assert!(!asked(r#""net":"internet""#));
    std::fs::write(h.data("xbox360/data/knows"), r#"[{"name":"internet"}]"#).unwrap();
    assert!(!asked(""));
    assert!(asked(r#""net":"internet""#) && asked(r#""net":"none","net_level":"remote""#));
    assert!(!asked(r#""net":"lan""#) && !asked(r#""net":"none""#));
    // and with a console for each of several players, all of them
    let share = h.0.join("share");
    std::fs::write(&share, "#!/bin/sh\ncat > \"$HOME/spec\"\n").unwrap();
    std::fs::set_permissions(&share, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(h.data("xbox360/data/knows"), r#"[{"name":"internet"},{"name":"--only-players"}]"#).unwrap();
    let settings = h.0.join(ours(".config/pogue/settings.json"));
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(settings, r#"{"heavy_instances":true}"#).unwrap();
    let told = |own: &str| {
        std::fs::write(h.data("xbox360/options.json"), format!(r#"{{"425307db":{{{own}}}}}"#)).unwrap();
        let _ = std::fs::remove_file(h.0.join("spec"));
        let o = h.pogue(&["--run", "xbox360:425307db", "--from-gui"]).env("POGUE_SEVERAL", "").env("POGUE_TEST_SHARE", &share).output().unwrap();
        let spec = std::fs::read_to_string(h.0.join("spec")).unwrap_or_else(|e| panic!("{e}: {}{}", text(&o), std::fs::read_to_string(h.data("play/xbox360:425307db.json")).unwrap_or_default()));
        assert_eq!(spec.matches("--only-players").count(), 2, "{spec}");
        spec.matches("internet=on").count()
    };
    assert_eq!((told(""), told(r#""net":"internet""#), told(r#""net":"lan""#)), (0, 2, 0));
}

#[test]
fn discs_of_one_game_are_one_game() {
    let h = Home::new("discs");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    let (one, two) = (h.iso("Quest disc 1", "11223344"), h.iso("Quest disc 2", "11223344"));
    run(&mut h.pogue(&["--test-xbox360-add", &one]));
    run(&mut h.pogue(&["--test-xbox360-add", &two]));
    run(&mut h.pogue(&["--test-xbox360-add", &two]));
    assert_eq!(h.games().matches("Quest").count(), h.games().lines().filter(|l| l.contains("11223344")).count() * h.games().lines().next().unwrap().matches("Quest").count());
    let games = std::fs::read_to_string(h.data("xbox360/games.json")).unwrap();
    assert_eq!((games.matches("Quest disc 2.iso").count(), games.matches("\"path\"").count()), (1, 1), "{games}");
}

#[test]
fn updates_and_wrong_files() {
    let h = Home::new("update");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    h.publish("2");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    let runtime = || std::fs::read_to_string(h.data("xbox360/runtime/xenia-pogue")).unwrap();
    assert!(runtime().ends_with("# version 2\n"));
    assert_eq!(std::fs::read_to_string(h.data("xbox360/data/patches/1 - A.patch.toml")).unwrap(), "2");
    // the patches are somebody else's to keep there: games play on without the newest
    h.publish("3");
    std::fs::write(h.0.join("srv/patches"), "something else").unwrap();
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    assert!(runtime().ends_with("# version 3\n"));
    // a runtime that isn't the one listed is never used
    h.publish("4");
    std::fs::write(h.0.join("srv/runtime"), "something else").unwrap();
    assert!(!h.pogue(&["--test-xbox360-setup"]).status().unwrap().success());
    assert!(runtime().ends_with("# version 3\n"));
}

#[test]
fn the_offline_installers_files_need_no_internet() {
    let h = Home::new("offline");
    let cache = h.0.join(ours(".cache/pogue/xbox360"));
    std::fs::create_dir_all(&cache).unwrap();
    let srv = h.0.join("srv");
    let list = std::fs::read_to_string(srv.join("list")).unwrap().replace(&srv.display().to_string(), "/nowhere");
    std::fs::write(cache.join("downloads_xenia.txt"), list).unwrap();
    for n in ["runtime", "patches"] {
        std::fs::rename(srv.join(n), cache.join(sha256(&srv.join(n)))).unwrap();
    }
    std::fs::remove_file(srv.join("list")).unwrap();
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    assert!(h.data("xbox360/runtime/xenia-pogue").is_file() && h.data("xbox360/data/patches").is_dir());
}

/// A game's updates and extra content go to another computer with it; saves and profiles don't.
#[test]
fn updates_and_extra_content_go_along() {
    let (h, to) = (Home::new("along-from"), Home::new("along-to"));
    for h in [&h, &to] {
        run(&mut h.pogue(&["--test-xbox360-setup"]));
    }
    run(&mut h.pogue(&["--test-xbox360-add", &h.iso("Kites", "4D530001")]));
    let write = |h: &Home, f: &str, what: &str| {
        let f = h.data("xbox360/data/content").join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, what).unwrap();
    };
    const ALL: &str = "0000000000000000/4D530001";
    let go = ["000B0000/tu00000001_00000000", "00000002/DEADBEEF/a", "Headers/00000002/DEADBEEF.header"];
    go.iter().for_each(|f| write(&h, &format!("{ALL}/{f}"), "sent"));
    for f in ["E000000000000001/4D530001/00000001/save/x", "E000000000000001/FFFE07D1/00010000/E000000000000001/Account", "0000000000000000/4D530001/00000001/save",
              "0000000000000000/4D530002/00000002/other"] {
        write(&h, f, "stays");
    }
    let bundle = h.0.join("a.pogue").display().to_string();
    run(&mut h.pogue(&["--bundle", &bundle, "xbox360:4d530001"]));
    write(&to, &format!("{ALL}/{}", go[0]), "was there");
    run(&mut to.pogue(&["--test-unbundle", &bundle]));
    assert!(to.games().contains("xbox360:4d530001"));
    let content = to.data("xbox360/data/content");
    let there = |f: &str| std::fs::read_to_string(content.join(ALL).join(f)).unwrap();
    assert_eq!(go.map(there), ["was there", "sent", "sent"]);
    let all = String::from_utf8(run(Command::new("find").arg(&content).args(["-type", "f"])).stdout).unwrap();
    assert_eq!(all.lines().count(), 3, "{all}");
}

#[test]
fn extra_content_is_installed_for_its_game() {
    let h = Home::new("extra");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    let file = |name: &str, text: &str| {
        let f = h.0.join("games").join(name);
        std::fs::write(&f, text).unwrap();
        f.display().to_string()
    };
    let (extra, broken) = (file("extra", "EXTRA\n425307DB\n"), file("broken", "EXTRA broken\n425307DB\n"));
    // without its game, then with it: it is never a game of its own
    let said = text(&run(&mut h.pogue(&["--test-xbox360-add", &extra])));
    assert!(said.contains("More is installed, but its game isn't in your library yet: Its Game"), "{said}");
    assert!(!h.games().contains("xbox360:"), "{}", h.games());
    run(&mut h.pogue(&["--test-xbox360-add", &h.iso("Wet", "425307DB")]));
    let said = text(&run(&mut h.pogue(&["--test-xbox360-add", &extra])));
    assert!(said.contains("More is added to Wet"), "{said}");
    assert_eq!(h.games().matches("xbox360:").count(), 1);
    assert!(h.calls().contains(&format!("content install {extra} --progress")), "{}", h.calls());
    let o = h.pogue(&["--test-xbox360-add", &broken]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("its files are damaged or incomplete"), "{}", text(&o));
}
