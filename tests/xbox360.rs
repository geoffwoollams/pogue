//! Xbox 360 games through Pogue's own commands (`--test-xbox360-…`, `--run`, `--stop`, `--list-games`), each test in a
//! home of its own, with a small script in place of xenia-pogue and its downloads as files here.
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{dead_share, ours};

const FAKE: &str = r#"#!/bin/bash
# what xenia-pogue does, without a console: a game is any .iso, named as its file, and `launch` runs until it is stopped
D=$XENIA_POGUE_DATA; mkdir -p "$D"; echo "$*" >> "$D/calls"
case "$1" in
  info) [ -z "$(find "$2" -maxdepth 2 -name '*.iso' -type f)" ] && { echo "xenia-pogue: no Xbox 360 game was found there" >&2; exit 1; }
        printf '['; s=; for f in "$2" "$2"/* "$2"/*/*; do case "$f" in *.iso) ;; *) continue;; esac; [ -f "$f" ] || continue
          n=$(basename "$f" .iso); which='"discs":[]'
          [[ $n =~ disc\ ([0-9])of([0-9]) && ! -e "$D/old" ]] && which="\"discs\":[\"$f\"],\"disc_numbers\":[${BASH_REMATCH[1]}],\"disc_count\":${BASH_REMATCH[2]}"
          printf '%s{"path":"%s","name":"%s","title_id":"%s","media_id":"1","hash":"%s","icon":null,%s}' "$s" "$f" "${n%% disc*}" "$(tail -c 8 "$f")" "$n" "$which"; s=,; done; echo ']' ;;
  content) printf '['; s=; for f in "$3" "$3"/* "$3"/*/* "$3"/*/*/* "$3"/*/*/*/*; do [ -f "$f" ] && grep -Eaq "^(LIVE)?EXTRA" "$f" 2> /dev/null || continue
          w=true; grep -q broken "$f" && w=false; k=dlc; grep -q UPDATE "$f" && k=update
          fits=unknown; [ "$4" = --game ] && { fits=no; grep -q "$(basename "$5")" "$f" && fits=yes; }; x=false; grep -q EXACT "$f" && x=true
          printf '%s{"kind":"%s","title_id":"%s","name":"%s","game":"Its Game","path":"%s","file":"%s","whole":%s,"fits":"%s","exact":%s}' "$s" $k "$(sed -n 2p "$f" | tr -d "\0")" "$(basename "$f")" "$f" "$(sha1sum < "$f" | head -c 40)" $w $fits $x; s=,; done; echo ']' ;;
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

    /// The downloads of version `v`: the runtime, the patches as their repository's archive has them, and Pogue's own.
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
        std::fs::create_dir_all(s.join("xbox360")).unwrap();
        std::fs::write(s.join("xbox360/2 - B.patch.toml"), v).unwrap();
        run(Command::new("tar").arg("-czf").arg(s.join("pogue-patches")).arg("-C").arg(&s).arg("xbox360"));
        let list: String = ["runtime", "patches", "pogue-patches"].iter().map(|n| format!("{n} v{v} {} 0 {}\n", sha256(&s.join(n)), s.join(n).display())).collect();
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
    assert_eq!(std::fs::read_to_string(h.data("xbox360/data/pogue-patches/2 - B.patch.toml")).unwrap(), "1");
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
    assert!(games.contains("Quest disc 1.iso"), "{games}");
}

#[test]
fn two_games_with_one_title_id() {
    let h = Home::new("one-id");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    std::fs::create_dir_all(h.data("xbox360/data")).unwrap();
    // an earlier runner didn't say which disc a file is: the two were one game
    std::fs::write(h.data("xbox360/data/old"), "").unwrap();
    let files = [h.iso("Harbour disc 1of1", "11223344"), h.iso("Lighthouse disc 1of1", "11223344")];
    files.iter().for_each(|f| drop(run(&mut h.pogue(&["--test-xbox360-add", f]))));
    let games = || -> std::collections::BTreeMap<String, serde_json::Value> { serde_json::from_slice(&std::fs::read(h.data("xbox360/games.json")).unwrap()).unwrap() };
    assert_eq!(games().len(), 1);
    std::fs::remove_file(h.data("xbox360/data/old")).unwrap();
    run(&mut h.pogue(&["--test-xbox360-add", &files[0]]));
    let names = || games().iter().map(|(id, k)| format!("{id} {} {}", k["name"].as_str().unwrap(), k["discs"].as_array().unwrap().len())).collect::<Vec<_>>();
    assert_eq!(names(), ["11223344 Harbour 1", "11223344-2 Lighthouse 1"]);

    // an update of each: neither game is started with the other's
    let updates = ["Harbour disc 1of1", "Lighthouse disc 1of1"].map(|n| {
        let f = h.0.join("games").join(format!("TU {}", &n[..n.len() - 10]));
        std::fs::write(&f, format!("EXTRA UPDATE EXACT {n}.iso\n11223344\n")).unwrap();
        f.display().to_string()
    });
    updates.iter().for_each(|u| drop(run(&mut h.pogue(&["--test-xbox360-add", u]))));
    let start = |id: &str, disc: &str| {
        let running = h.data("xbox360/data/running");
        let mut game = h.pogue(&["--run", id, "--from-gui"]).env("POGUE_START_DISC", disc).spawn().unwrap();
        h.wait("the game to start", || running.exists());
        run(&mut h.pogue(&["--stop", id]));
        game.wait().unwrap();
        h.calls().lines().rfind(|l| l.starts_with("launch")).unwrap().to_string()
    };
    for (id, mine, other) in [("xbox360:11223344", 0, 1), ("xbox360:11223344-2", 1, 0)] {
        let said = start(id, "");
        assert!(said.starts_with(&format!("launch {} ", files[mine])) && said.contains(&format!("--content {}", updates[mine])), "{said}");
        assert!(!said.contains(&files[other]) && !said.contains(&format!("--content {}", updates[other])), "{said}");
    }

    // two discs are one game, which can be started from either
    let (two, one) = (h.iso("Quest disc 2of2", "55667788"), h.iso("Quest disc 1of2", "55667788"));
    [&two, &one].map(|f| run(&mut h.pogue(&["--test-xbox360-add", f])));
    assert_eq!(names()[2..], ["55667788 Quest 2"]);
    for (disc, file) in [("", &one), ("2", &two), ("1", &one)] {
        let said = start("xbox360:55667788", disc);
        assert!(said.starts_with(&format!("launch {file} ")) && said.contains(&format!("--disc {one} --disc {two}")), "{said}");
    }

    // one of the two is taken out: the other stays, with its launcher
    run(&mut h.pogue(&["--test-xbox360-remove", "11223344"]));
    assert_eq!(names(), ["11223344-2 Lighthouse 1", "55667788 Quest 2"]);
    assert!(h.0.join(ours(".local/share/applications/pogue-xbox360-11223344-2.desktop")).exists());
}

/// The library as an earlier Pogue left it: two games with one id as one, and a real set, both without the discs' numbers.
#[test]
fn games_an_earlier_pogue_took_for_one() {
    let h = Home::new("parted");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    let two = [h.iso("Harbour disc 1of1", "11223344"), h.iso("Lighthouse disc 1of1", "11223344")];
    let set = [h.iso("Quest disc 1of2", "55667788"), h.iso("Quest disc 2of2", "55667788")];
    let entry = |name: &str, hash: &str, id: &str, discs: &[String; 2]| serde_json::json!({ "path": discs[0], "name": name, "title_id": id, "hash": hash, "icon": null, "discs": discs });
    let old = serde_json::json!({ "11223344": entry("Harbour", "Harbour disc 1of1", "11223344", &two), "55667788": entry("Quest", "Quest disc 1of2", "55667788", &set) });
    let list = h.data("xbox360/games.json");
    std::fs::write(&list, old.to_string()).unwrap();
    let kept = [("xbox360/options.json", r#"{"11223344":{"windowed":true},"55667788":{"vibration":false}}"#), ("play/xbox360:11223344.json", r#"{"seconds":5400}"#),
                ("play/xbox360:55667788.json", r#"{"seconds":60}"#), ("xbox360/data/content/E030000000000001/11223344/00000001/save", "a save")];
    for (p, text) in kept {
        std::fs::create_dir_all(h.data(p).parent().unwrap()).unwrap();
        std::fs::write(h.data(p), text).unwrap();
    }
    let part = || text(&run(&mut h.pogue(&["--test-xbox360-part"]))).trim().to_string();
    let games = || -> serde_json::Value { serde_json::from_slice(&std::fs::read(&list).unwrap()).unwrap() };

    // a runner that doesn't say, and a disc that is away: all stays as it was
    std::fs::write(h.data("xbox360/data/old"), "").unwrap();
    assert_eq!((part().as_str(), games()), ("false", old.clone()));
    std::fs::remove_file(h.data("xbox360/data/old")).unwrap();
    let away = format!("{}.away", two[1]);
    std::fs::rename(&two[1], &away).unwrap();
    assert_eq!((part().as_str(), &games()["11223344"]), ("false", &old["11223344"]));
    std::fs::rename(&away, &two[1]).unwrap();

    assert_eq!(part(), "true");
    let now = games();
    assert_eq!(now.as_object().unwrap().keys().collect::<Vec<_>>(), ["11223344", "11223344-2", "55667788"]);
    for (id, name, discs) in [("11223344", "Harbour", &two[..1]), ("11223344-2", "Lighthouse", &two[1..]), ("55667788", "Quest", &set[..])] {
        assert_eq!((&now[id]["name"], &now[id]["discs"], &now[id]["path"]), (&name.into(), &serde_json::json!(discs), &discs[0].as_str().into()), "{now}");
    }
    for (p, text) in kept {
        assert_eq!(std::fs::read_to_string(h.data(p)).unwrap(), text, "{p}");
    }
    assert_eq!((part().as_str(), games()), ("false", now));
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
    assert_eq!(std::fs::read_to_string(h.data("xbox360/data/pogue-patches/2 - B.patch.toml")).unwrap(), "2");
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
    for n in ["runtime", "patches", "pogue-patches"] {
        std::fs::rename(srv.join(n), cache.join(sha256(&srv.join(n)))).unwrap();
    }
    std::fs::remove_file(srv.join("list")).unwrap();
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    assert!(h.data("xbox360/runtime/xenia-pogue").is_file() && h.data("xbox360/data/patches").is_dir() && h.data("xbox360/data/pogue-patches").is_dir());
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

/// Extra content and updates stay where they are, and their game is started with them.
#[test]
fn extra_content_is_used_from_where_it_is() {
    let h = Home::new("extra");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    let file = |name: &str, text: &str| {
        let f = h.0.join("games").join(name);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, text).unwrap();
        f.display().to_string()
    };
    let add = |p: &str| text(&run(&mut h.pogue(&["--test-xbox360-add", p])));
    // the end of the last start's line: what it was given besides the game's options
    let given = || {
        let mut game = h.pogue(&["--run", "xbox360:425307db", "--from-gui"]).spawn().unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while !h.data("xbox360/data/running").is_file() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        run(&mut h.pogue(&["--stop", "xbox360:425307db"]));
        game.wait().unwrap();
        let calls = h.calls();
        let last = calls.lines().rfind(|l| l.starts_with("launch")).unwrap().to_string();
        last.split(" --content ").skip(1).map(|p| p.split(" --").next().unwrap().to_string()).collect::<Vec<_>>()
    };
    // without its game: it is never a game of its own
    let extra = file("Pack", "EXTRA\n425307DB\n");
    let said = add(&extra);
    assert!(said.contains("Pack is added, but its game isn't in your library yet: Its Game"), "{said}");
    assert!(!h.games().contains("xbox360:"), "{}", h.games());
    // a folder with the game, content for it and for another, and updates: one the game takes, and one it doesn't
    std::fs::create_dir_all(h.0.join("games/all")).unwrap();
    h.iso("all/Wet", "425307DB");
    let (more, good) = (file("all/dlc/More", "EXTRA\n425307DB\n2\n"), file("all/TU_1.00000000000G1", "EXTRA UPDATE Wet.iso\n425307DB\n"));
    file("all/TU_1.00000000000G2", "EXTRA UPDATE Other.iso\n425307DB\n");
    file("all/dlc/Else", "EXTRA\n4D530001\n");
    file("all/dlc/Bad", "EXTRA broken\n425307DB\n");
    let said = add(&h.0.join("games/all").display().to_string());
    for line in ["More is added to Wet", "TU_1.00000000000G1 is added to Wet", "TU_1.00000000000G2 was made for another edition of Wet", "Else is added, but its game",
                 "Bad: its files are damaged or incomplete"] {
        assert!(said.contains(line), "{line}: {said}");
    }
    assert_eq!(h.games().matches("xbox360:").count(), 1);
    let mut got = given();
    got.sort();
    let mut all = vec![extra.clone(), more.clone(), good.clone()];
    all.sort();
    assert_eq!(got, all);
    // nothing was copied, and the same again changes nothing
    assert!(!h.data("xbox360/data/content").exists() && !h.calls().contains("content install"));
    add(&extra);
    assert_eq!(given().len(), 3);
    // the same content in another place, after the first was moved, is there once
    let moved = h.0.join("games/moved").display().to_string();
    std::fs::rename(&more, &moved).unwrap();
    assert_eq!(given().len(), 2);
    add(&moved);
    let got = given();
    assert!(got.len() == 3 && got.contains(&moved), "{got:?}");
    // two copies of the same count once
    std::fs::copy(&moved, &more).unwrap();
    add(&more);
    assert_eq!(given().len(), 3);
    std::fs::remove_file(&more).unwrap();
    // one alone that is damaged
    let bad = file("broken", "EXTRA broken\n425307DB\n");
    let o = h.pogue(&["--test-xbox360-add", &bad]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("its files are damaged or incomplete"), "{}", text(&o));
    // it goes along to another computer, and is installed there
    let to = Home::new("extra-to");
    run(&mut to.pogue(&["--test-xbox360-setup"]));
    let bundle = h.0.join("a.pogue").display().to_string();
    run(&mut h.pogue(&["--bundle", &bundle, "xbox360:425307db"]));
    run(&mut to.pogue(&["--test-unbundle", &bundle]));
    let there = to.data("xbox360/data/content/0000000000000000/425307DB");
    assert_eq!((std::fs::read_dir(there.join("00000002")).unwrap().count(), std::fs::read_dir(there.join("000B0000")).unwrap().count()), (2, 1));
}

impl Home {
    fn file(&self, name: &str, text: &str) -> String {
        let f = self.0.join("games").join(name);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, text).unwrap();
        f.display().to_string()
    }

    fn add(&self, p: &str) -> String {
        text(&run(&mut self.pogue(&["--test-xbox360-add", p])))
    }

    /// What the last start was given as content.
    fn given(&self) -> Vec<String> {
        content_of(self.calls().lines().rfind(|l| l.starts_with("launch")).unwrap_or_default())
    }

    /// Start the game with this command, and stop it. What its record of play then has.
    fn starts(&self, mut c: Command) -> serde_json::Value {
        let _ = std::fs::remove_file(self.data("xbox360/data/calls"));
        let mut game = c.spawn().unwrap();
        let running = self.data("xbox360/data/running");
        self.wait("the game", || running.is_file());
        let marker = std::fs::read_to_string(self.data("play/xbox360:425307db.running")).unwrap();
        run(&mut self.pogue(&["--stop", "xbox360:425307db"]));
        game.wait().unwrap();
        serde_json::json!(marker.lines().find_map(|l| l.strip_prefix("without=")))
    }

    fn plays(&self) -> Command {
        self.pogue(&["--run", "xbox360:425307db", "--from-gui"])
    }

    fn asks(&self) -> serde_json::Value {
        let r = std::fs::read(self.data("play/xbox360:425307db.json")).unwrap();
        serde_json::from_slice::<serde_json::Value>(&r).unwrap()["last_asks"].clone()
    }

    fn saves(&self) {
        let d = self.data("xbox360/data/content/E030000000000001/425307DB/00000001/save");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("x"), "x").unwrap();
    }
}

fn content_of(launch: &str) -> Vec<String> {
    launch.split(" --content ").skip(1).map(|p| p.split(" --").next().unwrap().to_string()).collect()
}

/// Content that is away: the game starts without it and says so once, and where there are saves the player is asked first.
#[test]
fn extra_content_that_is_away() {
    use serde_json::{json, Value};
    let h = Home::new("away");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    h.add(&h.iso("Wet", "425307DB"));
    let (one, two) = (h.file("dlc/One", "EXTRA\n425307DB\n"), h.file("dlc/Two", "EXTRA\n425307DB\n2\n"));
    h.add(&h.0.join("games/dlc").display().to_string());
    assert_eq!(h.starts(h.plays()), Value::Null);
    assert_eq!(h.given().len(), 2);
    let (dlc, other) = (h.0.join("games/dlc"), h.0.join("elsewhere"));
    // nothing can suffer yet: started, and said once
    std::fs::rename(&dlc, &other).unwrap();
    assert_eq!(h.starts(h.plays()), json!("One, Two"));
    assert!(h.given().is_empty() && h.starts(h.plays()).is_null());
    // back, and away again: now there is something to lose
    std::fs::rename(&other, &dlc).unwrap();
    assert!(h.starts(h.plays()).is_null() && h.given().len() == 2);
    h.saves();
    std::fs::rename(&two, h.0.join("two")).unwrap();
    std::fs::remove_file(h.data("xbox360/data/calls")).unwrap();
    assert!(!h.plays().status().unwrap().success());
    assert!(!h.calls().contains("launch"), "{}", h.calls());
    assert_eq!(h.asks(), json!({"names": ["Two"], "several": false}));
    // from a launcher, where no window can be opened: that is a no
    assert!(!h.pogue(&["--run", "xbox360:425307db"]).output().unwrap().status.success());
    assert!(!h.calls().contains("launch"));
    // the player says yes
    run(&mut h.pogue(&["--test-xbox360-without", "425307db"]));
    assert!(h.starts(h.plays()).is_null() && h.asks().is_null());
    assert_eq!(h.given(), [one.clone()]);
    // the same content in another place, or installed, isn't missed
    std::fs::rename(h.0.join("two"), &two).unwrap();
    h.starts(h.plays());
    h.file("copy/Two", "EXTRA\n425307DB\n2\n");
    h.add(&h.0.join("games/copy").display().to_string());
    std::fs::remove_file(&two).unwrap();
    assert!(h.starts(h.plays()).is_null() && h.given().len() == 2);
    // nothing was ever written beside them
    let all = |d: &Path| std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>();
    assert_eq!((all(&dlc), all(&h.0.join("games/copy"))), (vec!["One".into()], vec!["Two".into()]));
}

/// A share that doesn't answer keeps neither the library nor a game's start waiting.
#[test]
fn extra_content_on_a_share_that_doesnt_answer() {
    let h = Home::new("dead");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    h.add(&h.iso("Wet", "425307DB"));
    let near = h.file("near/One", "EXTRA\n425307DB\n");
    h.file("share/Two", "EXTRA\n425307DB\n2\n");
    h.add(&near);
    h.add(&h.0.join("games/share").display().to_string());
    let share = h.0.join("games/share");
    let dead = |args: &[&str]| {
        let mut c = h.pogue(args);
        dead_share(&mut c, &share).then_some(c)
    };
    // (that it really doesn't answer)
    let mut c = Command::new("timeout");
    c.args(["-s", "KILL", "1", "stat"]).arg(share.join("Two"));
    if !dead_share(&mut c, &share) {
        return;
    }
    assert!(!c.output().unwrap().status.success());
    let quick = |what: &str, most: u64, c: &mut Command| {
        let since = Instant::now();
        let o = run(c);
        assert!(since.elapsed() < Duration::from_secs(most), "{what}: {:?}", since.elapsed());
        text(&o)
    };
    let mut notes = dead(&["--test-xbox360-notes", "425307db"]).unwrap();
    let said = quick("what is said about it", 6, notes.env("POGUE_TEST_PATIENCE", "1"));
    assert!(said.contains("content: One") && said.contains("without them: Two"), "{said}");
    quick("the library", 6, &mut dead(&["--list-games"]).unwrap());
    // others can be added
    let more = h.file("near/Three", "EXTRA\n425307DB\n3\n");
    let said = quick("adding", 12, &mut dead(&["--test-xbox360-add", &more]).unwrap());
    assert!(said.contains("Three is added to Wet"), "{said}");
    // it goes to another computer without it
    let bundle = h.0.join("a.pogue").display().to_string();
    quick("sending", 12, &mut dead(&["--bundle", &bundle, "xbox360:425307db"]).unwrap());
    // the start waits for a moment, as a disk that sleeps needs, and says what is missing
    let since = Instant::now();
    assert_eq!(h.starts(dead(&["--run", "xbox360:425307db", "--from-gui"]).unwrap()), "Two");
    assert!(since.elapsed() < Duration::from_secs(14), "{:?}", since.elapsed());
    assert_eq!(h.given(), [near, more]);
    // what would go with it can't be told, and it can be taken out of the library all the same
    let gone = |args: &[&str]| {
        let mut c = dead(&[&["--test-remove-game", "xbox360:425307db"], args].concat()).unwrap();
        c.env("POGUE_TEST_PATIENCE", "2");
        c
    };
    let said = quick("what its removal offers", 12, &mut gone(&[]));
    assert!(said.contains("files: Choice { go: [], why: Some(Unsure)"), "{said}");
    let games = h.data("xbox360/games.json");
    let before = std::fs::read(&games).unwrap();
    assert!(!gone(&["--go", "files"]).status().unwrap().success() && std::fs::read(&games).unwrap() == before);
    quick("removing it", 12, &mut gone(&["--go"]));
    assert!(!std::fs::read_to_string(&games).unwrap().contains("425307"));
    std::fs::write(&games, before).unwrap();
    // it is known all the same, and used once it is back
    assert!(h.starts(h.plays()).is_null() && h.given().len() == 3);
}

/// Each of several players has the content from where it is, and none a copy of it.
#[test]
fn several_players_share_the_files() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("several");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    h.add(&h.iso("Wet", "425307DB"));
    let one = h.file("One", "EXTRA\n425307DB\n");
    h.add(&one);
    std::fs::create_dir_all(h.0.join(ours(".config/pogue"))).unwrap();
    std::fs::write(h.0.join(ours(".config/pogue/settings.json")), r#"{"heavy_instances":true}"#).unwrap();
    std::fs::write(h.data("xbox360/data/knows"), r#"[{"name":"--only-players"}]"#).unwrap();
    let share = h.file("share", r#"#!/usr/bin/env python3
import json, os, signal, subprocess, sys
all = []
signal.signal(signal.SIGTERM, lambda *_: [p.terminate() for p in all])
for i in json.load(sys.stdin)["instances"]:
    all.append(subprocess.Popen(i["command"], env={k: v for k, v in {**os.environ, **i["env"]}.items() if v is not None}, stdout=subprocess.DEVNULL))
for n, p in enumerate(all):
    print(json.dumps({"instance": n, "code": p.wait(), "signal": None}), flush=True)
"#);
    std::fs::set_permissions(&share, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut game = h.plays().env("POGUE_SEVERAL", "").env("POGUE_TEST_SHARE", &share).spawn().unwrap();
    let copies = [h.data("xbox360/data"), h.data("xbox360/data-2")];
    h.wait("both", || copies.iter().all(|d| d.join("running").exists()));
    run(&mut h.pogue(&["--stop", "xbox360:425307db"]));
    assert!(game.wait().unwrap().success());
    for d in copies {
        let calls = std::fs::read_to_string(d.join("calls")).unwrap();
        assert_eq!(content_of(calls.lines().rfind(|l| l.starts_with("launch")).unwrap()), [one.clone()]);
        assert!(!d.join("content/0000000000000000").exists());
    }
}

/// So has whoever plays in arcade mode, who isn't asked about what is away.
#[test]
fn visitors_share_the_files() {
    use std::io::{BufRead, BufReader, Write};
    let h = Home::new("visitors");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    h.add(&h.iso("Wet", "425307DB"));
    let (one, two) = (h.file("One", "EXTRA\n425307DB\n"), h.file("Two", "EXTRA\n425307DB\n2\n"));
    h.add(&one);
    h.add(&two);
    h.saves();
    let mut station = h.pogue(&["--test-arcade", "2468"]).env("POGUE_TEST_ARCADE_PORT", "0").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let (mut to, mut from) = (station.stdin.take().unwrap(), BufReader::new(station.stdout.take().unwrap()));
    let mut order = |o: &str| {
        if !o.is_empty() {
            writeln!(to, "{o}").unwrap();
        }
        let mut l = String::new();
        from.read_line(&mut l).unwrap();
        l
    };
    assert_eq!(order(""), "ready\n");
    for away in [false, true] {
        if away {
            std::fs::remove_file(&two).unwrap();
        }
        assert_eq!(order("new 600"), "ok\n");
        let until = Instant::now() + Duration::from_secs(15);
        while !order("status").contains(r#""locked":false"#) {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut game = h.plays().env("POGUE_TEST_ARCADE_PORT", "0").spawn().unwrap();
        let session = || std::fs::read_dir(h.data("arcade/sessions")).into_iter().flatten().flatten().map(|f| f.path().join("xbox360/data")).find(|d| d.join("running").exists());
        h.wait("the visitor's game", || session().is_some());
        let d = session().unwrap();
        let calls = std::fs::read_to_string(d.join("calls")).unwrap();
        let mut got = content_of(calls.lines().rfind(|l| l.starts_with("launch")).unwrap());
        got.sort();
        assert_eq!(got, if away { vec![one.clone()] } else { vec![one.clone(), two.clone()] });
        assert!(!d.join("content/0000000000000000").exists());
        assert_eq!(order("end"), "ok\n");
        game.wait().unwrap();
    }
    drop(to);
    station.wait().unwrap();
}

/// Removing a game leaves the player's own files, also when it was started with them, and another game's in its folder too.
#[test]
fn removing_a_game_leaves_the_players_files() {
    let h = Home::new("leaves");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    h.add(&h.iso("Wet", "425307DB"));
    let (one, update) = (h.file("One", "EXTRA\n425307DB\n"), h.file("Up", "EXTRA UPDATE Wet.iso\n425307DB\n"));
    h.add(&one);
    h.add(&update);
    // (an older Pogue installed one)
    let old = h.data("xbox360/data/content/0000000000000000/425307DB/00000002");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("x"), "x").unwrap();
    // (with every box ticked)
    run(&mut h.pogue(&["--test-xbox360-remove", "425307db"]));
    assert!(Path::new(&one).is_file() && Path::new(&update).is_file() && !old.exists());
    // it is there again with the game
    h.add(&h.iso("Wet", "425307DB"));
    h.starts(h.plays());
    assert_eq!(h.given().len(), 2);
}

/// What is in an archive goes into the folder of games by themselves, and nothing there is replaced.
#[test]
fn dropped_archives_are_sorted() {
    use std::io::Write;
    let h = Home::new("updates");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    let zip = |name: &str, files: &[(&str, &str)]| {
        let f = h.0.join("srv").join(name);
        let mut z = zip::ZipWriter::new(std::fs::File::create(&f).unwrap());
        for (n, what) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            // (a package of the console's has its kind in its header)
            let mut d = what.as_bytes().to_vec();
            if what.starts_with("EXTRA") {
                d.splice(..0, *b"LIVE");
                d.resize(0x344, 0);
                d.extend(if what.contains("UPDATE") { 0xB0000u32 } else { 2 }.to_be_bytes());
            }
            z.write_all(&d).unwrap();
        }
        z.finish().unwrap();
        f.display().to_string()
    };
    let games = h.0.join(ours("Games/Pogue/Xbox 360"));
    let updates = games.join("Updates");
    let all = || {
        let o = run(Command::new("find").arg(&games).args(["-type", "f", "-printf", "%P\n"]));
        let mut all: Vec<String> = String::from_utf8(o.stdout).unwrap().lines().map(String::from).collect();
        all.sort();
        all
    };
    run(&mut h.pogue(&["--test-xbox360-add", &h.iso("Wet: 2", "425307DB")]));
    // for a game that is here, made for two editions that both fit, and for one that isn't
    let own = "EXTRA UPDATE EXACT Wet: 2.iso\n425307DB\n";
    let both = zip("wet.zip", &[("TU 1 - A/TU_1.00000000000G1", own), ("TU 1 - B/TU_1.00000000000G2", "EXTRA UPDATE Wet: 2.iso\n425307DB\n"), ("TU 1 - C/TU_1.00000000000G7", "EXTRA UPDATE\n425307DB\n"), ("readme.txt", "x")]);
    let other = zip("other.zip", &[("4D530001/000B0000/tu00000001_00000000", "EXTRA UPDATE\n4D530001\n")]);
    let said = text(&run(&mut h.pogue(&["--test-archives", &both, &other])));
    for line in ["TU_1.00000000000G1 is added to Wet: 2", "tu00000001_00000000 is added, but its game isn't in your library yet: Its Game", "Not needed any more, and can be deleted or moved: wet.zip, other.zip", &format!("done {both}")] {
        assert!(said.contains(line), "{line}: {said}");
    }
    assert!(!said.contains("G2 is added") && !said.contains("was made for another"), "{said}");
    let there = ["Updates/Its Game/4D530001/000B0000/tu00000001_00000000", "Updates/Wet 2/TU 1 - A/TU_1.00000000000G1", "Updates/Wet 2/TU 1 - B/TU_1.00000000000G2", "Updates/Wet 2/TU 1 - C/TU_1.00000000000G7", "Updates/Wet 2/readme.txt"];
    assert_eq!(all(), there);
    assert!(Path::new(&both).is_file() && Path::new(&other).is_file());
    // the game starts with the one made for it
    let mut game = h.pogue(&["--run", "xbox360:425307db", "--from-gui"]).spawn().unwrap();
    h.wait("the start", || h.data("xbox360/data/running").is_file());
    run(&mut h.pogue(&["--stop", "xbox360:425307db"]));
    game.wait().unwrap();
    let calls = h.calls();
    let last = calls.lines().rfind(|l| l.starts_with("launch")).unwrap();
    assert!(last.contains("/TU_1.00000000000G1") && !last.contains("G2"), "{last}");
    // the same again: no second copy. Another of that name goes beside it
    run(&mut h.pogue(&["--test-archives", &both]));
    assert_eq!(all(), there);
    let changed = zip("changed.zip", &[("TU 1 - A/TU_1.00000000000G1", "EXTRA UPDATE\n425307DB\nnew\n")]);
    run(&mut h.pogue(&["--test-archives", &changed]));
    assert_eq!((all().len(), std::fs::read_to_string(updates.join(there[1].strip_prefix("Updates/").unwrap())).unwrap().contains(own)), (6, true));
    assert!(updates.join("Wet 2/2/TU 1 - A/TU_1.00000000000G1").is_file());
    // a damaged one: nothing of it stays, it isn't said to be done with, and the others are taken
    let before = all();
    let bad = zip("bad.zip", &[("a/TU_1.00000000000G3", "EXTRA UPDATE\n425307DB\n"), ("b/TU_1.00000000000G4", "EXTRA UPDATE broken\n425307DB\n")]);
    let o = h.pogue(&["--test-archives", &bad]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("bad.zip: its files are damaged or incomplete") && !text(&o).contains("done "), "{}", text(&o));
    assert_eq!(all(), before);
    let said = text(&run(&mut h.pogue(&["--test-archives", &bad, &both])));
    assert!(said.contains("deleted or moved: wet.zip") && said.contains("bad.zip: its files") && !said.contains(&format!("done {bad}")), "{said}");
    // a name that leads elsewhere
    let away = zip("away.zip", &[("../../TU_1.00000000000G5", "EXTRA UPDATE\n425307DB\n")]);
    assert!(!h.pogue(&["--test-archives", &away]).status().unwrap().success());
    assert_eq!(all(), before);
    assert!(std::fs::read_dir(&updates).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with('.')));
    // everything in one: the game, its content and its updates each go where such things are
    // (a disc with the program that makes it a game's, and its title id at the end)
    let mut dry = vec![0u8; 0x10000];
    dry.extend(b"MICROSOFT*XBOX*MEDIA");
    dry.extend([33u32, 2048].map(u32::to_le_bytes).concat());
    dry.resize(33 * 2048, 0);
    dry.extend([0u8; 13]);
    dry.push(11);
    dry.extend(b"default.xex");
    dry.resize(35 * 2048, 0);
    dry.extend(b"4D530009");
    let dry = String::from_utf8(dry).unwrap();
    let all_in = zip("all.zip", &[("Dry/Dry.iso", &dry), ("Dry/TU_1.00000000000G8", "EXTRA UPDATE Dry.iso\n4D530009\n"), ("Dry/dlc/0123456789ABCDEF0123456789ABCDEF0123456789", "EXTRA\n4D530009\n")]);
    // extra content alone, for a game that isn't here
    let more = zip("more.zip", &[("4D530001/00000002/0123456789ABCDEF0123456789ABCDEF0123456780", "EXTRA\n4D530001\n")]);
    let said = text(&run(&mut h.pogue(&["--test-archives", &all_in, &more])));
    assert!(said.contains("Dry is in your library") && said.contains("deleted or moved: all.zip, more.zip"), "{said}");
    let mut now = before.clone();
    now.extend(["Dry/Dry.iso", "Updates/Dry/Dry/TU_1.00000000000G8", "DLC/Dry/Dry/dlc/0123456789ABCDEF0123456789ABCDEF0123456789",
                "DLC/Its Game/4D530001/00000002/0123456789ABCDEF0123456789ABCDEF0123456780"].map(String::from));
    now.sort();
    assert_eq!(all(), now, "{said}");
    // again: nothing new
    let said = text(&run(&mut h.pogue(&["--test-archives", &all_in, &more])));
    assert!(said.contains("Dry is in the library already."), "{said}");
    assert_eq!(all(), now);
}

/// Extra content whose game isn't there has an entry of its own, until the game comes. One the player took out comes back only
/// when they add its content again.
#[test]
fn extra_content_waits_for_its_game() {
    let h = Home::new("waits");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    std::fs::create_dir_all(h.0.join("games")).unwrap();
    let pack = |name: &str| {
        let f = h.0.join("games").join(name);
        std::fs::write(&f, "EXTRA\n425307DB\n").unwrap();
        f.display().to_string()
    };
    let add = |p: &str| { run(&mut h.pogue(&["--test-xbox360-add", p])); };
    let entries = || text(&run(&mut h.pogue(&["--list-games", "all"]))).lines().filter(|l| l.starts_with("xbox360:")).map(|l| l.split('\t').take(2).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>();
    let remove = || { run(&mut h.pogue(&["--test-remove-game", "xbox360:425307db", "--go"])); };
    let first = pack("Pack");
    add(&first);
    assert_eq!(entries(), ["xbox360:425307db Its Game"]);
    remove();
    assert_eq!(entries(), [""; 0]);
    assert!(Path::new(&first).is_file());
    add(&first);
    assert_eq!(entries(), ["xbox360:425307db Its Game"]);
    // the game takes its place, and leaves none when it goes
    add(&h.iso("Wet", "425307DB"));
    assert_eq!(entries(), ["xbox360:425307db Wet"]);
    remove();
    assert_eq!(entries(), [""; 0]);
    assert!(Path::new(&first).is_file());
}

/// Updates that were unpacked for a game which isn't here are its entry, until it comes. They go from the folder of games with
/// a tick, and leave no empty folder.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn unpacked_updates_wait_for_their_game() {
    use std::io::Write;
    let h = Home::new("unpacked");
    run(&mut h.pogue(&["--test-xbox360-setup"]));
    let archive = h.0.join("srv/updates.zip");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
    for (n, title) in [("TU 1 - A/TU_1.00000000000G1", "425307DB"), ("TU 1 - B/TU_1.00000000000G2", "425307DB")] {
        z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
        let mut d = format!("LIVEEXTRA UPDATE {n}\n{title}\n").into_bytes();
        d.resize(0x344, 0);
        d.extend(0xB0000u32.to_be_bytes());
        z.write_all(&d).unwrap();
    }
    z.finish().unwrap();
    let take = || { run(&mut h.pogue(&["--test-archives", archive.to_str().unwrap()])); };
    let entries = || text(&run(&mut h.pogue(&["--list-games", "all"]))).lines().filter(|l| l.starts_with("xbox360:")).map(|l| l.split('\t').take(2).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>();
    let remove = |on: &[&str]| text(&run(&mut h.pogue(&[&["--test-remove-game", "xbox360:425307db", "--go"], on].concat())));
    let games = h.0.join(ours("Games/Pogue/Xbox 360"));
    let there = || walk(&games.join("Updates"));
    // one entry, and its box has both
    take();
    assert_eq!((entries(), there()), (vec!["xbox360:425307db Its Game".to_string()], 2));
    let mine = games.join("Updates/Its Game/TU 1 - A/mine.txt");
    std::fs::write(&mine, "x").unwrap();
    remove(&["extras"]);
    assert_eq!((entries().len(), there()), (0, 1));
    assert!(mine.is_file() && !games.join("Updates/Its Game/TU 1 - B").exists());
    std::fs::remove_file(&mine).unwrap();
    // the game takes the entry's place, with the same box
    take();
    let iso = h.iso("Wet", "425307DB");
    run(&mut h.pogue(&["--test-xbox360-add", &iso]));
    assert_eq!((entries(), there()), (vec!["xbox360:425307db Wet".to_string()], 2));
    remove(&["extras"]);
    assert!(entries().is_empty() && !games.join("Updates").exists() && games.is_dir() && Path::new(&iso).is_file());
}

/// How many files are in a folder and those in it.
fn walk(d: &Path) -> usize {
    std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| if e.path().is_dir() { walk(&e.path()) } else { 1 }).sum()
}
