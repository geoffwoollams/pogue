//! Xbox 360 discs that only install extra content for a game, through Pogue's own commands: each test in a home of its own,
//! with a small script in place of the runner.
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::ours;

/// A disc is an .iso, or a default.xex, with "@@" and what the runner says about it at its end; the packs of an image are at
/// the places in it that this names, those of an unpacked disc in its folder. An older runner says nothing of either.
const FAKE: &str = r#"#!/usr/bin/env python3
import json, os, signal, sys, time
data = os.environ["XENIA_POGUE_DATA"]; os.makedirs(data, exist_ok=True)
with open(data + "/calls", "a") as calls: print(json.dumps(sys.argv[1:]), file=calls)
old = os.path.exists(data + "/old")
def files(at):
    if os.path.isfile(at): return [at]
    return sorted(os.path.join(d, n) for d, _, all in os.walk(at) for n in all)
def said(f):
    if not f.endswith((".iso", ".xex")): return None
    with open(f, "rb") as file: at = file.read()
    return json.loads(at[at.rindex(b"@@") + 2:]) if b"@@" in at else None
def unpacked(f): return [p for p in files(os.path.dirname(f)) if "/content/" in p] if f.endswith(".xex") else []
def about(f, name, title, more):
    with open(f, "rb") as file: whole = b"broken" not in file.read()
    return {"kind": "dlc", "title_id": title, "name": name, "game": "Paper Boats", "path": f, "file": name.replace(" ", "").upper(), "whole": whole, "fits": "yes", **more}
what, rest = sys.argv[1], sys.argv[2:]
if what == "info":
    games = []
    for f in files(rest[0]):
        s = said(f)
        if not s: continue
        n, of = s.get("disc", (1, 1))
        one = {"path": f, "name": "Paper Boats", "title_id": s["title"], "media_id": s["media"], "hash": "9A08", "icon": None, "discs": [f], "disc_numbers": [n], "disc_count": of}
        if not old: one["disc_extras"] = len(s["packs"]) + len(unpacked(f))
        games.append(one)
    if not games: print("xenia-pogue: no Xbox 360 game was found there", file=sys.stderr); sys.exit(1)
    print(json.dumps(games))
elif what == "content":
    found = []
    for f in files(rest[1]) if "--discs" in rest and not old else []:
        s = said(f)
        for name, at, size, whole in s["packs"] if s else []:
            found.append({**about(f, name, s["title"], {"inside": "content\\" + name, "offset": at, "size": size}), "whole": whole})
        for p in unpacked(f): found.append(about(p, os.path.basename(p), s["title"], {"size": os.path.getsize(p)}))
    print(json.dumps(found))
elif what == "launch":
    def end(*_): os.remove(data + "/running"); sys.exit(0)
    signal.signal(signal.SIGTERM, end)
    open(data + "/running", "w").close()
    while True: time.sleep(0.05)
else: print("[]")
"#;

const GAME: &str = "xbox360:4d530001";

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

fn pack(name: &str) -> Vec<u8> {
    format!("LIVE{}", name.repeat(300)).into_bytes()
}

/// An image with these packs, and whether each is whole.
fn disc(media: &str, packs: &[(&str, bool)]) -> Vec<u8> {
    let mut d = vec![0u8; 0x11000];
    d[0x10000..0x10014].copy_from_slice(b"MICROSOFT*XBOX*MEDIA");
    d[0x10014..0x1001C].copy_from_slice(&[33u32, 2048].map(u32::to_le_bytes).concat());
    let file = [&[0u32, 40, 100].map(u32::to_le_bytes).concat()[..], &[0x80, 11], b"default.xex"].concat();
    d[0x10800..0x10800 + file.len()].copy_from_slice(&file);
    let mut on_it = Vec::new();
    for (name, whole) in packs {
        on_it.push(json!([name, d.len(), pack(name).len(), whole]));
        d.extend(pack(name));
        d.resize(d.len().next_multiple_of(0x800), 0);
    }
    d.extend(format!("@@{}", json!({"title": "4D530001", "media": media, "packs": on_it})).bytes());
    d
}

fn plays() -> Vec<u8> {
    disc("0000000A", &[])
}
fn installs() -> Vec<u8> {
    disc("0000000B", &[("First Island", true), ("Second Island", true)])
}

impl Home {
    fn new(name: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-discs-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        std::fs::create_dir_all(h.0.join("run")).unwrap();
        let p = h.put(".local/share/pogue/xbox360/runtime/xenia-pogue", FAKE.as_bytes());
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        h.put(".local/share/pogue/xbox360/installed.json", br#"{"ready":true}"#);
        h
    }

    fn put(&self, p: &str, what: &[u8]) -> PathBuf {
        let p = self.0.join(ours(p));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, what).unwrap();
        p
    }

    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("USER", "kim").env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("WINE_UWP_DIR", self.0.join("wine")).stdin(Stdio::null());
        c
    }

    fn of(&self, p: &str) -> PathBuf {
        self.0.join(ours(&format!(".local/share/pogue/xbox360/{p}")))
    }

    fn add(&self, places: &[&Path]) -> String {
        run(self.pogue(&["--test-xbox360-add"]).args(places))
    }

    fn read(&self, p: &str) -> Value {
        std::fs::read(self.of(p)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// The library's games: their ids and files.
    fn games(&self) -> Vec<(String, PathBuf)> {
        self.read("games.json").as_object().into_iter().flatten().map(|(id, k)| (id.clone(), k["path"].as_str().unwrap().into())).collect()
    }

    /// The extra content that is known: its file and name.
    fn extras(&self) -> Vec<(PathBuf, String)> {
        let text = |v: &Value| v.as_str().unwrap().to_string();
        self.read("extras.json").as_array().into_iter().flatten().map(|e| (text(&e["path"]).into(), text(&e["name"]))).collect()
    }

    /// It is one game, which is started from this disc and with what is on the other.
    fn is_one(&self, game: &Path, with: &Path) {
        assert_eq!(self.games(), [("4d530001".to_string(), game.to_path_buf())]);
        assert_eq!(self.extras(), ["First Island", "Second Island"].map(|n| (with.to_path_buf(), n.to_string())));
        assert_eq!(self.given(), [with]);
    }

    /// Start the game and stop it: the content it was given.
    fn given(&self) -> Vec<PathBuf> {
        let _ = std::fs::remove_file(self.of("data/calls"));
        let mut p = self.pogue(&["--run", GAME, "--from-gui"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !self.of("data/running").exists() {
            assert!(Instant::now() < until && p.try_wait().unwrap().is_none(), "it doesn't start");
            std::thread::sleep(Duration::from_millis(20));
        }
        run(&mut self.pogue(&["--stop", GAME]));
        p.wait().unwrap();
        let calls = std::fs::read_to_string(self.of("data/calls")).unwrap();
        let launch: Vec<String> = calls.lines().map(|l| serde_json::from_str::<Vec<String>>(l).unwrap()).rfind(|c| c[0] == "launch").unwrap();
        launch.windows(2).filter(|w| w[0] == "--content").map(|w| (&w[1]).into()).collect()
    }
}

#[test]
fn whichever_disc_comes_first() {
    for order in [["plays", "installs"], ["installs", "plays"]] {
        // one after the other, both at once, and in one folder
        for how in ["each", "both", "folder"] {
            let h = Home::new(&format!("{}-{how}", order[0]));
            // (a folder is looked through by name)
            let (first, second) = (h.put("discs/a.iso", &if order[0] == "plays" { plays() } else { installs() }), h.put("discs/b.iso", &if order[1] == "plays" { plays() } else { installs() }));
            let (game, with) = if order[0] == "plays" { (&first, &second) } else { (&second, &first) };
            let said = match how {
                "each" => {
                    h.add(&[&first]);
                    // (alone, either may be the game)
                    assert_eq!((h.games(), h.extras().len()), (vec![("4d530001".to_string(), first.clone())], 0));
                    h.add(&[&second])
                }
                "both" => h.add(&[&first, &second]),
                _ => h.add(&[&h.0.join("discs")]),
            };
            assert!(said.contains("First Island is added to Paper Boats") && said.contains("Second Island is added to Paper Boats"), "{how}: {said}");
            h.is_one(game, with);
            // each again changes nothing
            h.add(&[with]);
            h.add(&[game]);
            h.is_one(game, with);
        }
    }
}

#[test]
fn copies_and_sets_stay_what_they_are() {
    let h = Home::new("copies");
    let (game, copy) = (h.put("a.iso", &plays()), h.put("b.iso", &plays()));
    h.add(&[&game]);
    h.add(&[&copy]);
    assert_eq!((h.games().len(), h.extras().len()), (1, 0));
    // two pressings of the game, neither with anything on it
    h.add(&[&h.put("c.iso", &disc("0000000C", &[]))]);
    assert_eq!((h.games().len(), h.extras().len()), (1, 0));

    // the discs of a set
    let h = Home::new("sets");
    let of_set = |n: u32, media: &str| {
        let mut d = disc(media, &[]);
        d.truncate(d.len() - 1);
        d.extend(format!(",\"disc\":[{n},2]}}").bytes());
        h.put(&format!("set/{n}.iso"), &d)
    };
    let discs = [of_set(1, "0000000A"), of_set(2, "0000000B")];
    h.add(&[&h.0.join("set")]);
    assert_eq!((h.games(), h.extras().len()), (vec![("4d530001".to_string(), discs[0].clone())], 0));
    assert_eq!(h.read("games.json")["4d530001"]["discs"], json!(discs));
}

#[test]
fn a_library_from_before() {
    for first in ["plays", "installs"] {
        let h = Home::new(&format!("before-{first}"));
        let (game, with) = (h.put("plays.iso", &plays()), h.put("installs.iso", &installs()));
        let (old, new) = if first == "plays" { (&game, &with) } else { (&with, &game) };
        // with a runner that doesn't say what is on a disc
        h.put(".local/share/pogue/xbox360/data/old", b"");
        h.add(&[old]);
        h.add(&[new]);
        assert_eq!((h.games().len(), h.extras().len()), (1, 0));
        // (as it was then, and as a Pogue before this kept it)
        let mut all = h.read("games.json");
        all["4d530001"]["path"] = json!(old);
        all["4d530001"]["discs"] = json!([old]);
        all["4d530001"].as_object_mut().unwrap().remove("media_id");
        std::fs::write(h.of("games.json"), all.to_string()).unwrap();
        std::fs::remove_file(h.of("data/old")).unwrap();
        h.add(&[new]);
        h.is_one(&game, &with);
    }
}

#[test]
fn an_unpacked_disc() {
    let h = Home::new("unpacked");
    let game = h.put("plays.iso", &plays());
    let program = h.put("installs/default.xex", &disc("0000000B", &[]));
    let packs = ["First Island", "Second Island"].map(|n| h.put(&format!("installs/content/0000000000000000/4D530001/00000002/{n}"), &pack(n)));
    let is = |h: &Home| {
        assert_eq!(h.games(), [("4d530001".to_string(), game.clone())]);
        assert_eq!(h.given(), packs);
    };
    h.add(&[&game]);
    h.add(&[&program]);
    is(&h);
    // it stays that when its game isn't here
    run(&mut h.pogue(&["--test-xbox360-remove", "4d530001"]));
    h.add(&[&program]);
    assert!(h.games().is_empty(), "{:?}", h.games());
    h.add(&[&game]);
    is(&h);
}

#[test]
fn damaged_content_on_a_disc() {
    let h = Home::new("damaged");
    let game = h.put("plays.iso", &plays());
    let with = h.put("installs.iso", &disc("0000000B", &[("First Island", true), ("Second Island", false)]));
    h.add(&[&game]);
    let o = h.pogue(&["--test-xbox360-add", with.to_str().unwrap()]).output().unwrap();
    assert!(text(&o).contains("its files are damaged or incomplete") && text(&o).contains("First Island is added to Paper Boats"), "{}", text(&o));
    assert_eq!((h.games().len(), h.extras()), (1, vec![(with.clone(), "First Island".to_string())]));
    // another disc in its place: what was on the first is no longer there
    std::fs::write(&with, disc("0000000B", &[("Third Island", true)])).unwrap();
    h.add(&[&with]);
    assert_eq!(h.extras(), [(with, "Third Island".to_string())]);
}

#[test]
fn found_in_the_folder_of_games() {
    for (a, b) in [("plays", "installs"), ("installs", "plays")] {
        let h = Home::new(&format!("found-{a}"));
        let put = |name: &str, what: &str| h.put(&format!("Games/Pogue/{name}.iso"), &if what == "plays" { plays() } else { installs() });
        let first = put("a", a);
        let mut open = h.pogue(&["--test-folders"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let wait = |what: &dyn Fn() -> bool| {
            let until = Instant::now() + Duration::from_secs(40);
            while !what() {
                assert!(Instant::now() < until, "{:?} {:?}", h.games(), h.extras());
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        wait(&|| h.games().len() == 1);
        // the other one comes later
        let second = put("b", b);
        wait(&|| h.extras().len() == 2);
        drop(open.stdin.take());
        open.wait().unwrap();
        let (game, with) = if a == "plays" { (&first, &second) } else { (&second, &first) };
        h.is_one(game, with);
    }
}

/// A disc that was a copy to an older runner is looked at again once there is a newer one.
#[test]
fn a_runner_that_is_updated_later() {
    for (a, b) in [("plays", "installs"), ("installs", "plays")] {
        let h = Home::new(&format!("later-{a}"));
        let version = |v: &str| h.put(".local/share/pogue/xbox360/installed.json", json!({"ready": true, "parts": {"runtime": {"version": v, "sha256": ""}}}).to_string().as_bytes());
        let looked_at = |f: &Path| std::fs::read_to_string(h.of("data/calls")).unwrap_or_default().lines().filter(|l| l.contains("\"info\"") && l.contains(f.to_str().unwrap())).count();
        let open_until = |what: &dyn Fn() -> bool| {
            let mut open = h.pogue(&["--test-folders"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            let until = Instant::now() + Duration::from_secs(40);
            while !what() {
                assert!(Instant::now() < until, "{:?} {:?}", h.games(), h.extras());
                std::thread::sleep(Duration::from_millis(100));
            }
            // (until what became of it is written down)
            std::thread::sleep(Duration::from_secs(1));
            drop(open.stdin.take());
            open.wait().unwrap();
        };
        let put = |name: &str, what: &str| h.put(&format!("Games/Pogue/{name}.iso"), &if what == "plays" { plays() } else { installs() });
        version("v1");
        h.put(".local/share/pogue/xbox360/data/old", b"");
        let first = put("a", a);
        open_until(&|| h.games().len() == 1);
        let second = put("b", b);
        open_until(&|| looked_at(&second) == 1);
        assert_eq!((h.games().len(), h.extras().len()), (1, 0));
        // the same runner isn't asked again
        open_until(&|| true);
        assert_eq!(looked_at(&second), 1);
        std::fs::remove_file(h.of("data/old")).unwrap();
        version("v2");
        open_until(&|| h.extras().len() == 2);
        let (game, with) = if a == "plays" { (&first, &second) } else { (&second, &first) };
        let asked = looked_at(&second);
        open_until(&|| true);
        assert_eq!(looked_at(&second), asked);
        h.is_one(game, with);
    }
}

/// Another computer gets the packs as files of their own.
#[test]
fn it_goes_along() {
    let (h, to) = (Home::new("along-from"), Home::new("along-to"));
    let (game, with) = (h.put("plays.iso", &plays()), h.put("installs.iso", &installs()));
    h.add(&[&game, &with]);
    let bundle = h.0.join("a.pogue").display().to_string();
    run(&mut h.pogue(&["--bundle", &bundle, GAME]));
    run(&mut to.pogue(&["--test-unbundle", &bundle]));
    let there = to.of("data/content/0000000000000000/4D530001/00000002");
    for (file, name) in [("FIRSTISLAND", "First Island"), ("SECONDISLAND", "Second Island")] {
        assert_eq!(std::fs::read(there.join(file)).unwrap(), pack(name));
    }
    assert_eq!((std::fs::read_dir(&there).unwrap().count(), to.games().len()), (2, 1));
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn removed_with_its_game() {
    for ticked in [false, true] {
        let h = Home::new(&format!("removed-{ticked}"));
        let (game, with) = (h.put("mine/plays.iso", &plays()), h.put("mine/installs.iso", &installs()));
        h.add(&[&game, &with]);
        let mut args = vec!["--test-remove-game", GAME, "--go"];
        args.extend(ticked.then_some("extras"));
        run(&mut h.pogue(&args));
        assert_eq!((h.games().len(), game.is_file(), with.is_file(), h.extras().len()), (0, true, !ticked, if ticked { 0 } else { 2 }));
    }
}
