//! Games removed with their files, their saves, both or neither, through Pogue's own command: each test in a home of its own in
//! the temporary folder, with small scripts in place of Wine.
use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

mod common;
use common::ours;

/// The library's Store apps, as the runner's helper describes them.
const TOOL: &str = r#"import json, os, sys
if sys.argv[1] == "family": print(os.path.basename(sys.argv[2]) + "_x")
if sys.argv[1] == "apps-json":
    out = []
    for l in sys.stdin.read().splitlines():
        name, prefix, src, slot, app, launcher, settings, own = l.split("\t")
        out.append({"name": name, "prefix": prefix, "own_prefix": own == "1", "source": src or None, "slot": slot or None, "app_dir": app, "settings_file": settings,
                    "data_dir": prefix + "/drive_c/users/kim/AppData/Local/Packages/" + name + "_x", "versions": []})
    print(json.dumps(out))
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

fn file(p: impl AsRef<Path>) -> PathBuf {
    std::fs::create_dir_all(p.as_ref().parent().unwrap()).unwrap();
    std::fs::write(p.as_ref(), "x").unwrap();
    p.as_ref().to_path_buf()
}

impl Home {
    fn new(name: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-removal-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        for (f, t) in [("bin/wine", "#!/bin/sh\n"), ("bin/wineserver", "#!/bin/sh\n"), ("share/wine/uwp/uwptool.py", TOOL), ("share/wine/wine.inf", "")] {
            let p = file(h.p("wine").join(f));
            std::fs::write(&p, t).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        h
    }
    fn p(&self, p: &str) -> PathBuf {
        self.0.join(ours(p))
    }
    fn file(&self, p: &str) -> PathBuf {
        file(self.p(p))
    }
    fn there(&self, p: &str) -> bool {
        self.p(p).symlink_metadata().is_ok()
    }
    /// A Wine prefix with a user.
    fn prefix(&self, p: &str) -> PathBuf {
        for f in ["system.reg", "drive_c/windows/system32/a.dll", "drive_c/users/kim/x"] {
            self.file(&format!("{p}/{f}"));
        }
        self.p(p)
    }
    fn settings(&self, v: Value) {
        std::fs::write(self.file(".config/pogue/settings.json"), v.to_string()).unwrap();
    }
    /// A Windows game set up in Pogue.
    fn win(&self, id: &str, title: &str, kind: &str, exe: &str, prefix: &str, more: Value) {
        let mut g = json!({ "id": id, "title": title, "exe": self.p(exe), "prefix": self.p(prefix), "kind": kind, "runner": "WinePogue" });
        g.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        std::fs::write(self.file(&format!(".local/share/pogue/windows/{id}.json")), g.to_string()).unwrap();
    }
    fn is_in_library(&self, id: &str) -> bool {
        self.there(&format!(".local/share/pogue/windows/{id}.json"))
    }
    /// A console's games: (id, the game).
    fn console(&self, key: &str, games: &[(&str, Value)]) {
        let all: serde_json::Map<String, Value> = games.iter().map(|(id, k)| (id.to_string(), k.clone())).collect();
        std::fs::write(self.file(&format!(".local/share/pogue/{key}/games.json")), Value::Object(all).to_string()).unwrap();
    }
    fn games_of(&self, key: &str) -> Value {
        serde_json::from_slice(&std::fs::read(self.p(&format!(".local/share/pogue/{key}/games.json"))).unwrap()).unwrap()
    }
    fn command(&self, id: &str, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(["--test-remove-game", id]).args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("USER", "kim")
            .env("LANG", "C").env("WINE_UWP_DIR", self.p("wine")).stdin(Stdio::null());
        c
    }
    /// What the window offers.
    fn offer(&self, id: &str) -> String {
        let o = self.command(id, &[]).output().unwrap();
        assert!(o.status.success(), "{}", text(&o));
        text(&o)
    }
    /// What the window names: files that go though nothing but their place says that they are the game's.
    fn named(&self, id: &str) -> Vec<PathBuf> {
        named_in(&self.offer(id))
    }
    /// Unpack an archive with these files, as the window does when one is dropped on it.
    fn unpack(&self, zip: &str, files: &[&str]) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(self.file(zip)).unwrap());
        for f in files {
            z.start_file(*f, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"x").unwrap();
        }
        z.finish().unwrap();
        // (it may not know what to do with the programs in it)
        self.pogue(&["--test-unpack", self.p(zip).to_str().unwrap()]);
    }
    fn pogue(&self, args: &[&str]) -> Output {
        let base = self.command("", &[]);
        let env: Vec<_> = base.get_envs().filter_map(|(k, v)| Some((k.to_os_string(), v?.to_os_string()))).collect();
        Command::new(env!("CARGO_BIN_EXE_pogue")).args(args).env_clear().env("POGUE_TEST_ALONE", "1").envs(env).stdin(Stdio::null()).output().unwrap()
    }
    /// Remove with these boxes ticked.
    fn remove(&self, id: &str, ticked: &[&str]) -> String {
        let o = self.command(id, &[&["--go"], ticked].concat()).output().unwrap();
        assert!(o.status.success(), "{}", text(&o));
        text(&o)
    }
    fn cant(&self, id: &str, ticked: &[&str]) -> String {
        let o = self.command(id, &[&["--go"], ticked].concat()).output().unwrap();
        assert!(!o.status.success(), "{}", text(&o));
        text(&o)
    }
    /// The same where these have been mounted, in the home; `after` is run once it is done, before they are gone again. None:
    /// not every computer lets a test mount something.
    fn mounted(&self, mounts: &str, id: &str, ticked: &[&str], after: &str) -> Option<Output> {
        let c = self.command(id, &[&["--go"], ticked].concat());
        let mut run = Command::new("unshare");
        run.args(["-rm", "sh", "-c", &format!("cd \"$HOME\"; {{ {mounts}; }} || exit 77; \"$@\"; e=$?; {after}\nexit $e"), "sh"]).arg(c.get_program()).args(c.get_args()).env_clear()
            .envs(c.get_envs().filter_map(|(k, v)| Some((k, v?)))).stdin(Stdio::null());
        let o = run.output().ok()?;
        (o.status.code() != Some(77) && !text(&o).contains("unshare:")).then_some(o)
    }
    /// What is in the Trash: (its name there, where it was).
    fn trash(&self) -> Vec<(String, PathBuf)> {
        trash_in(&self.p(".local/share/Trash"), Path::new(""))
    }
    /// Put everything back from the Trash, as a file manager does.
    fn put_back(&self) {
        for (name, was) in self.trash() {
            let t = self.p(".local/share/Trash");
            std::fs::create_dir_all(was.parent().unwrap()).unwrap();
            assert!(was.symlink_metadata().is_err(), "{}", was.display());
            // (a folder that can't be written to is moved like this)
            let (from, m) = (t.join("files").join(&name), t.join("files").join(&name).symlink_metadata().unwrap());
            if m.is_dir() {
                std::fs::set_permissions(&from, std::fs::Permissions::from_mode(m.permissions().mode() | 0o200)).unwrap();
            }
            std::fs::rename(&from, &was).unwrap();
            if m.is_dir() {
                std::fs::set_permissions(&was, m.permissions()).unwrap();
            }
            std::fs::remove_file(t.join("info").join(format!("{name}.trashinfo"))).unwrap();
        }
    }
    /// A folder with everything in it: contents, links, permissions and times.
    fn tree(&self, p: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut todo = vec![self.p(p)];
        while let Some(d) = todo.pop() {
            let m = d.symlink_metadata().unwrap();
            let what = if m.is_symlink() { format!("-> {}", std::fs::read_link(&d).unwrap().display()) } else if m.is_dir() { "folder".into() } else { String::from_utf8_lossy(&std::fs::read(&d).unwrap()).to_string() };
            out.push(format!("{} {:o} {}.{} {what}", d.strip_prefix(&self.0).unwrap().display(), m.mode(), m.mtime(), m.mtime_nsec()));
            if m.is_dir() {
                todo.extend(std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().path()));
            }
        }
        out.sort();
        out
    }
}

fn isnt_its(said: &str) -> bool {
    said.contains("isn't only this game's") || said.contains("can't tell whether everything in its folder is this game's")
}

/// The files that an offer names.
fn named_in(offer: &str) -> Vec<PathBuf> {
    let lists = offer.split("also: [").skip(1).map(|l| l.split(']').next().unwrap());
    lists.flat_map(|l| l.split('"').skip(1).step_by(2)).map(PathBuf::from).collect()
}

/// What a Trash has, by its .trashinfo files, each of which has to have its file. `top`: what their places start at.
fn trash_in(t: &Path, top: &Path) -> Vec<(String, PathBuf)> {
    let names = |d: &str| -> Vec<String> {
        let mut all: Vec<String> = std::fs::read_dir(t.join(d)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        all.sort();
        all
    };
    let all: Vec<_> = names("info").iter().map(|n| {
        let about = std::fs::read_to_string(t.join("info").join(n)).unwrap();
        let lines: Vec<&str> = about.lines().collect();
        assert!(lines[0] == "[Trash Info]" && lines[2].len() == "DeletionDate=2026-01-01T00:00:00".len(), "{about}");
        let (mut path, coded) = (Vec::new(), lines[1].strip_prefix("Path=").unwrap().as_bytes());
        let mut i = 0;
        while i < coded.len() {
            let c = if coded[i] == b'%' { i += 2; u8::from_str_radix(std::str::from_utf8(&coded[i - 1..=i]).unwrap(), 16).unwrap() } else { coded[i] };
            path.push(c);
            i += 1;
        }
        (n.strip_suffix(".trashinfo").unwrap().to_string(), top.join(String::from_utf8(path).unwrap()))
    }).collect();
    let mut have: Vec<String> = all.iter().map(|x| x.0.clone()).collect();
    have.sort();
    assert_eq!(names("files"), have);
    all
}

const SAVES: &str = "drive_c/users/kim/AppData/Roaming/Kites";

/// A game installed in this prefix, with saves in it.
fn kites(h: &Home, prefix: &str, ours: bool) {
    h.prefix(prefix);
    h.file(&format!("{prefix}/drive_c/Program Files/Kites/data/a.pak"));
    h.file(&format!("{prefix}/{SAVES}/1.sav"));
    h.win("kites", "Kites", "Windows", &format!("{prefix}/drive_c/Program Files/Kites/kites.exe"), prefix, json!({ "created_prefix": ours }));
    h.file(&format!("{prefix}/drive_c/Program Files/Kites/kites.exe"));
}

#[test]
fn a_prefix_of_its_own_with_each_choice() {
    for (n, (ticked, game, saves, prefix)) in [(&[][..], true, true, true), (&["files"], false, true, true), (&["saves"], true, false, true), (&["files", "saves"], false, false, false)]
        .into_iter().enumerate() {
        let h = Home::new(&format!("own{n}"));
        kites(&h, "Games/Pogue/Kites", true);
        h.remove("win:kites", ticked);
        assert!(!h.is_in_library("kites"));
        let there = |p: &str| h.there(&format!("Games/Pogue/Kites/{p}"));
        assert_eq!((there("drive_c/Program Files/Kites"), there(&format!("{SAVES}/1.sav")), there("system.reg")), (game, saves, prefix), "{ticked:?}");
        assert!(h.there("Games/Pogue") && (!prefix || there("drive_c/Program Files") && there("drive_c/users/kim/x")));
    }
}

/// Player 2's copy of a game has a prefix of its own, which is all saves: it goes with them, and with nothing else.
#[test]
fn the_second_players_copy() {
    let second = ".local/share/pogue/players/kites-2";
    let made = |name: &str| {
        let h = Home::new(name);
        kites(&h, ".local/share/pogue/prefixes/apps/Kites", true);
        for p in ["players/kites-2", "players/kites-3", "players/boats-2"] {
            h.prefix(&format!(".local/share/pogue/{p}"));
        }
        // (links to the game, and to what isn't its)
        h.file("Music/song");
        symlink(h.p("Music"), h.p(&format!("{second}/drive_c/Tools"))).unwrap();
        symlink(h.p(".local/share/pogue/prefixes/apps/Kites/drive_c"), h.p(&format!("{second}/drive_c/Game"))).unwrap();
        h
    };
    let others = |h: &Home| assert!(["Music/song", ".local/share/pogue/players/boats-2/system.reg", ".local/share/pogue/players/kites-3/system.reg"].iter().all(|f| h.there(f)));
    for (n, ticked) in [&[][..], &["files"]].into_iter().enumerate() {
        let h = made(&format!("second-kept{n}"));
        h.remove("win:kites", ticked);
        assert!(h.there(&format!("{second}/system.reg")) && !h.is_in_library("kites"), "{ticked:?}");
        others(&h);
    }
    let h = made("second");
    assert!(h.offer("win:kites").contains("players/kites-2"), "{}", h.offer("win:kites"));
    h.remove("win:kites", &["saves"]);
    assert!(!h.there(second) && h.there(".local/share/pogue/prefixes/apps/Kites/drive_c/Program Files/Kites/kites.exe"));
    assert!(h.trash().iter().any(|t| t.1.ends_with("players/kites-2")), "{:?}", h.trash());
    others(&h);
    let h = made("second-all");
    h.remove("win:kites", &["files", "saves"]);
    assert!(!h.there(second) && !h.there(".local/share/pogue/prefixes/apps/Kites"));
    others(&h);
    // one that is a link stays
    let h = made("second-link");
    std::fs::rename(h.p(second), h.p("elsewhere")).unwrap();
    symlink(h.p("elsewhere"), h.p(second)).unwrap();
    h.remove("win:kites", &["saves"]);
    assert!(h.there("elsewhere/system.reg") && h.there(second));
    others(&h);
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_prefix_that_pogue_didnt_make_is_never_deleted() {
    let h = Home::new("lutris");
    kites(&h, "Games/kites", false);
    assert!(h.offer("win:kites").contains("whole: None"));
    h.remove("win:kites", &["files", "saves"]);
    assert!(!h.there("Games/kites/drive_c/Program Files/Kites") && !h.there(&format!("Games/kites/{SAVES}")));
    assert!(h.there("Games/kites/system.reg") && h.there("Games/kites/drive_c/Program Files") && h.there("Games/kites/drive_c/users/kim/x"));
}

#[test]
fn what_another_game_uses_stays() {
    let h = Home::new("shared");
    kites(&h, "Games/Pogue/Kites", true);
    // another program in the same folder, one that is only in the same prefix, and one that names the same saves
    h.win("editor", "Kites editor", "Windows", "Games/Pogue/Kites/drive_c/Program Files/Kites/edit.exe", "Games/Pogue/Kites", json!({}));
    let said = h.offer("win:kites");
    assert!(said.contains("Used(\"Kites editor\")") && said.contains("whole: None"), "{said}");
    assert!(h.cant("win:kites", &["files"]).contains("Kites editor uses this too"));
    assert!(h.is_in_library("kites") && h.there("Games/Pogue/Kites/drive_c/Program Files/Kites/kites.exe"));
    assert!(h.cant("win:kites", &["saves"]).contains("Nothing was removed"));
    assert!(h.is_in_library("kites") && h.there(&format!("Games/Pogue/Kites/{SAVES}/1.sav")));

    h.file("Games/Pogue/Kites/drive_c/Program Files/Boats/boats.exe");
    h.win("editor", "Boats", "Windows", "Games/Pogue/Kites/drive_c/Program Files/Boats/boats.exe", "Games/Pogue/Kites", json!({}));
    h.remove("win:kites", &["files", "saves"]);
    assert!(!h.there("Games/Pogue/Kites/drive_c/Program Files/Kites") && h.there("Games/Pogue/Kites/drive_c/Program Files/Boats/boats.exe") && h.there("Games/Pogue/Kites/system.reg"));
}

/// The other game gets to its files by a link that is in the folder, or is it.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn links_are_looked_through() {
    let h = Home::new("through");
    h.prefix("p");
    h.file("stuff/Kites/kites.exe");
    h.file("stuff/Boats/boats.exe");
    symlink("../Boats", h.p("stuff/Kites/boats")).unwrap();
    symlink("stuff", h.p("other")).unwrap();
    h.win("kites", "Kites", "Windows", "stuff/Kites/kites.exe", "p", json!({}));
    for exe in ["stuff/Kites/boats/boats.exe", "other/Kites/sub/boats.exe", "other/Kites/boats/boats.exe"] {
        h.win("boats", "Boats", "Windows", exe, "p", json!({}));
        assert!(h.offer("win:kites").contains("files: Choice { go: [], why: Some(Used(\"Boats\"))"), "{exe}");
    }
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_link_goes_itself_and_nothing_is_followed_out() {
    let h = Home::new("links");
    h.prefix("p");
    h.file("disk/Boats/boats.exe");
    h.file("precious/a");
    h.file("stuff/Kites/kites.exe");
    symlink(h.p("precious"), h.p("stuff/Kites/docs")).unwrap();
    symlink(h.p("disk/Boats"), h.p("stuff/Boats")).unwrap();
    h.win("kites", "Kites", "Windows", "stuff/Kites/kites.exe", "p", json!({}));
    h.win("boats", "Boats", "Windows", "stuff/Boats/boats.exe", "p", json!({}));
    h.remove("win:kites", &["files"]);
    assert!(!h.there("stuff/Kites") && h.there("precious/a"));
    assert!(h.offer("win:boats").contains("link: true"));
    h.remove("win:boats", &["files"]);
    assert!(!h.there("stuff/Boats") && h.there("disk/Boats/boats.exe"));
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn general_folders_stay() {
    let h = Home::new("general");
    h.prefix("p");
    h.settings(json!({ "library_folders": [h.p("disk/My library"), h.p("disk/Linked")], "games_folder": h.p("disk/New"), "games_folders_before": [h.p("disk/Before")] }));
    std::fs::create_dir_all(h.p("disk/Real")).unwrap();
    symlink(h.p("disk/Real"), h.p("disk/Linked")).unwrap();
    std::fs::write(h.file(".config/user-dirs.dirs"), "XDG_DESKTOP_DIR=\"$HOME/Bureau\"\n").unwrap();
    for (i, d) in [".", "Games", "Games/Pogue", "Desktop", "Bureau", "Downloads", "Documents", "disk/My library", "disk/Linked", "disk/Real", "disk", "disk/New", "disk/New/Wii", "disk/Before", "disk/Before/dos", "Games/Pogue/Windows", "Games/Pogue/PSP", "disk/ROMs", "disk/PlayStation 2",
        ".local/share/pogue", ".local/share/pogue/prefixes/apps", ".local/share/wine-pogue", ".local/share/wine-pogue/frameworks", ".local/share", ".config", ".cache/pogue/x",
        "p", "p/drive_c", "p/drive_c/windows", "p/drive_c/windows/system32", "p/drive_c/Program Files", "p/drive_c/users/kim", "p/drive_c/users/kim/AppData/Local", "bin", ".things"].into_iter().enumerate() {
        let exe = format!("{d}/kites.exe");
        h.file(&exe);
        h.win("kites", "Kites", "Windows", &exe, "p", json!({}));
        assert!(h.offer("win:kites").contains("files: Choice { go: [], why: Some(General)"), "{i} {d}: {}", h.offer("win:kites"));
        assert!(h.cant("win:kites", &["files"]).contains("Nothing was removed") && h.there(&exe) && h.is_in_library("kites"));
    }
    // and what isn't
    for d in ["Games/Pogue/Windows/Kites", "disk/Before/dos/Kites", "disk/My library/Kites", "disk/Real/Kites", "Games/Kites", "p/drive_c/Kites", "p/drive_c/users/kim/AppData/Local/Kites", "p/drive_c/Program Files/Maker/Kites"] {
        let exe = format!("{d}/kites.exe");
        h.file(&exe);
        h.file("p/drive_c/Program Files/Maker/Boats/boats.exe");
        h.win("kites", "Kites", "Windows", &exe, "p", json!({}));
        h.remove("win:kites", &["files"]);
        assert!(!h.there(d) && h.p(d).parent().unwrap().is_dir(), "{d}");
    }
    assert!(h.there("p/drive_c/Program Files/Maker/Boats/boats.exe"));
}

/// The same folder under another name: mounted in a second place, where the other game is.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn one_folder_in_two_places() {
    let h = Home::new("twice");
    h.prefix("p");
    h.file("disk/Kites/kites.exe");
    std::fs::create_dir_all(h.p("again")).unwrap();
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    h.win("boats", "Boats", "Windows", "again/Kites/boats.exe", "p", json!({}));
    let Some(o) = h.mounted("mount --bind disk again", "win:kites", &["files"], "") else { return };
    assert!(!o.status.success() && text(&o).contains("Boats uses this too"), "{}", text(&o));
    assert!(h.there("disk/Kites/kites.exe") && h.is_in_library("kites"));
}

/// Settings that can't be read may name a library folder: nothing is offered.
#[test]
fn settings_cut_short() {
    let h = Home::new("cut");
    h.prefix("p");
    h.file("disk/Kites/kites.exe");
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    std::fs::write(h.file(".config/pogue/settings.json"), "{ \"library_fol").unwrap();
    assert!(h.offer("win:kites").contains("files: Choice { go: [], why: Some(Unsure)"));
}

/// A game that is in another launcher's folder, which the library shows.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn another_launchers_game() {
    let h = Home::new("steam");
    h.prefix("p");
    let steam = ".local/share/Steam/steamapps";
    h.file(&format!("{steam}/common/Kites/bin/kites.exe"));
    std::fs::write(h.file(&format!("{steam}/appmanifest_10.acf")), "\"AppState\"\n{\n\"appid\" \"10\"\n\"name\" \"Kites on Steam\"\n\"installdir\" \"Kites\"\n\"StateFlags\" \"4\"\n}\n").unwrap();
    std::fs::write(h.file(&format!("{steam}/libraryfolders.vdf")), format!("\"libraryfolders\"\n{{\n\"0\"\n{{\n\"path\" \"{}\"\n}}\n}}\n", h.p(".local/share/Steam").display())).unwrap();
    h.win("kites", "Kites", "Windows", &format!("{steam}/common/Kites/bin/kites.exe"), "p", json!({}));
    h.settings(json!({ "sources_on": ["steam"] }));
    assert!(h.cant("win:kites", &["files"]).contains("Kites on Steam uses this too"));
}

#[test]
fn not_while_it_runs() {
    let h = Home::new("running");
    kites(&h, "Games/Pogue/Kites", true);
    std::fs::write(h.p("wine/bin/wine"), "#!/bin/bash\ncase \"$*\" in *kites.exe*) touch \"$HOME/started\"; exec sleep 60;; esac\n").unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
    c.args(["--run", "win:kites", "--from-gui"]).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &h.0).env("USER", "kim").env("LANG", "C").env("WINE_UWP_DIR", h.p("wine"))
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut game = c.spawn().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !h.there("started") && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let said = h.there("started").then(|| h.cant("win:kites", &["files", "saves"]));
    unsafe { libc::kill(game.id() as i32, libc::SIGTERM) };
    let _ = game.wait();
    assert!(said.expect("it started").contains("is running") && h.is_in_library("kites") && h.there(&format!("Games/Pogue/Kites/{SAVES}/1.sav")));
}

/// Folders for saves in the game's own.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn saves_among_the_files() {
    for (ticked, files, saves) in [(&["files"][..], false, true), (&["saves"], true, false), (&["files", "saves"], false, false)] {
        let h = Home::new(&format!("among{}", ticked.concat()));
        h.prefix("p");
        h.file("disk/Kites/kites.exe");
        h.file("disk/Kites/data/SaveGames/1");
        h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
        h.remove("win:kites", ticked);
        assert_eq!((h.there("disk/Kites/kites.exe"), h.there("disk/Kites/data/SaveGames/1"), h.there("disk/Kites")), (files, saves, files || saves), "{ticked:?}");
    }
}

/// Saves in the game's own folder stay when only the files go, and so does a prefix in it.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn what_stays_in_a_folder_that_goes() {
    let h = Home::new("within");
    h.prefix("Games/Kites/pfx");
    h.file("Games/Kites/kites.exe");
    h.file(&format!("Games/Kites/pfx/{SAVES}/1.sav"));
    let game = |ours: bool| h.win("kites", "Kites", "Windows", "Games/Kites/kites.exe", "Games/Kites/pfx", json!({ "created_prefix": ours }));
    game(true);
    h.remove("win:kites", &["files"]);
    assert!(!h.there("Games/Kites/kites.exe") && h.there(&format!("Games/Kites/pfx/{SAVES}/1.sav")) && h.there("Games/Kites/pfx/system.reg"));
    // one that Pogue didn't make: the saves in it, and it stays
    h.file("Games/Kites/kites.exe");
    game(false);
    h.remove("win:kites", &["files", "saves"]);
    assert!(!h.there("Games/Kites/kites.exe") && !h.there(&format!("Games/Kites/pfx/{SAVES}")) && h.there("Games/Kites/pfx/system.reg"));
    h.file("Games/Kites/kites.exe");
    game(true);
    h.remove("win:kites", &["files", "saves"]);
    assert!(!h.there("Games/Kites") && h.there("Games"));
}

#[test]
fn a_dos_game_has_its_saves_in_its_folder() {
    let h = Home::new("dos");
    let shared = ".local/share/pogue/prefixes/retro";
    h.prefix(shared);
    let dir = format!("{shared}/drive_c/DIGGER");
    let sub = h.file(&format!("{dir}/CD/a.dat"));
    h.file(&format!("{dir}/DIGGER.EXE"));
    // (as copied from a CD)
    std::fs::set_permissions(sub.parent().unwrap(), std::fs::Permissions::from_mode(0o555)).unwrap();
    let game = || h.win("digger", "Digger", "Dos", &format!("{dir}/DIGGER.EXE"), shared, json!({ "created_prefix": true }));
    game();
    let said = h.offer("win:digger");
    assert!(said.contains("why: Some(InFiles)") && said.contains("whole: None"), "{said}");
    h.remove("win:digger", &[]);
    assert!(h.there(&dir) && !h.is_in_library("digger"));
    game();
    h.remove("win:digger", &["files"]);
    assert!(!h.there(&dir) && h.there(&format!("{shared}/system.reg")) && h.there(&format!("{shared}/drive_c/users/kim/x")));
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_whole_windows() {
    let h = Home::new("os");
    h.prefix("p");
    let systems = ".local/share/pogue/systems";
    let os = |disk: &str| json!({ "os": { "version": "Win98", "disk": h.p(disk) } });
    for d in ["w98/C.img", "w98/setup/a", "other/C.img"] {
        h.file(&format!("{systems}/{d}"));
    }
    let disk = format!("{systems}/w98/C.img");
    h.win("w98", "Windows 98", "Windows", &disk, "p", os(&disk));
    h.remove("win:w98", &["files"]);
    assert!(!h.there(&format!("{systems}/w98")) && h.there(&format!("{systems}/other/C.img")));
    // one from an image of the player's: that file
    h.file("disk/w98.img");
    h.file("disk/w95.img");
    h.win("w98", "Windows 98", "Windows", "disk/w98.img", "p", os("disk/w98.img"));
    h.remove("win:w98", &["files"]);
    assert!(!h.there("disk/w98.img") && h.there("disk/w95.img"));
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn every_disc_and_track_of_a_consoles_game() {
    let h = Home::new("discs");
    let cue = |name: &str, tracks: &[&str]| {
        let p = h.file(&format!("isos/{name}"));
        std::fs::write(&p, tracks.iter().map(|t| format!("FILE \"{t}\" BINARY\n  TRACK 01 MODE2/2352\n")).collect::<String>()).unwrap();
        p
    };
    for f in ["Kites 1a.bin", "Kites 1b.bin", "Kites 1.sbi", "Kites 2.bin", "Boats.bin", "notes.txt"] {
        h.file(&format!("isos/{f}"));
    }
    h.file("outside.bin");
    let (one, two) = (cue("Kites 1.cue", &["Kites 1a.bin", "Kites 1b.bin", "../outside.bin"]), cue("Kites 2.cue", &["Kites 2.bin"]));
    let boats = cue("Boats.cue", &["Boats.bin"]);
    let game = |boats: &Path| h.console("psx", &[("slus-00001", json!({ "path": one, "name": "Kites", "title_id": "SLUS-00001", "discs": [one, two] })),
                                                  ("slus-00002", json!({ "path": boats, "name": "Boats", "title_id": "SLUS-00002" }))]);
    let card = ".local/share/pogue/psx/data/cards";
    // one track is another game's: all stay
    game(&cue("Mixed.cue", &["Kites 1b.bin"]));
    assert!(h.offer("psx:slus-00001").contains("Used(\"Boats\")"));
    assert!(h.cant("psx:slus-00001", &["files"]).contains("Boats uses this too"));
    assert!(h.games_of("psx").as_object().unwrap().len() == 2 && h.there("isos/Kites 2.bin"));

    game(&boats);
    h.remove("psx:slus-00001", &["files"]);
    for f in ["Kites 1a.bin", "Kites 1b.bin", "Kites 1.sbi", "Kites 1.cue", "Kites 2.bin", "Kites 2.cue"] {
        assert!(!h.there(&format!("isos/{f}")), "{f}");
    }
    assert!(h.there("isos/Boats.bin") && h.there("isos/Boats.cue") && h.there("isos/notes.txt") && h.there("outside.bin"));
    assert_eq!(h.games_of("psx").as_object().unwrap().keys().collect::<Vec<_>>(), ["slus-00002"]);
    assert!(!h.there(card));
}

/// The folder a disc was in goes once it is empty, if it was the game's.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn an_empty_folder_left_behind() {
    let h = Home::new("empty");
    for (dir, goes) in [("disk/PSP/Kites", true), ("disk/PSP", false), ("Downloads", false), ("disk/Kites 2", false)] {
        let iso = h.file(&format!("{dir}/kites.iso"));
        if dir.ends_with('2') {
            h.file(&format!("{dir}/readme.txt"));
        }
        h.console("psp", &[("kites", json!({ "path": iso, "name": "Kites", "title_id": "KITES00001" }))]);
        h.remove("psp:kites", &["files"]);
        assert!(!iso.exists());
        assert_eq!(h.there(dir), !goes, "{dir}");
    }
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_linux_game_and_the_saves_beside_it() {
    for ticked in [&[][..], &["files"], &["saves"], &["files", "saves"]] {
        let h = Home::new(&format!("linux{}", ticked.concat()));
        let run = h.file("disk/Kites/kites.sh");
        h.file("disk/Kites/game/saves/1.save");
        h.file("disk/Kites/game/a.rpa");
        h.console("linux", &[("kites", json!({ "path": run, "name": "Kites", "title_id": "kites", "within": h.p("disk/Kites") }))]);
        h.remove("linux:kites", ticked);
        let on = |x: &str| ticked.contains(&x);
        assert_eq!((run.exists(), h.there("disk/Kites/game/a.rpa"), h.there("disk/Kites/game/saves/1.save"), h.there("disk/Kites")),
                   (!on("files"), !on("files"), !on("saves"), ticked.len() < 2), "{ticked:?}");
    }
    // only its program is known: the folder around it may be anything
    let h = Home::new("linux-alone");
    let run = h.file("disk/things/kites.sh");
    h.console("linux", &[("kites", json!({ "path": run, "name": "Kites", "title_id": "kites" }))]);
    assert!(h.offer("linux:kites").contains("why: Some(General)"));
}

/// What was asked about isn't the same any more: nothing goes, not even the game from the library.
#[test]
fn it_is_looked_at_again_before_anything_goes() {
    let h = Home::new("again");
    h.prefix("p");
    h.file("disk/Kites/kites.exe");
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    let meanwhile = |what: &dyn Fn()| {
        let mut c = h.command("win:kites", &["--go", "--wait", "files"]);
        let mut c = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        // (its first line is what it found)
        let mut out = std::io::BufReader::new(c.stdout.take().unwrap());
        std::io::BufRead::read_line(&mut out, &mut String::new()).unwrap();
        what();
        c.stdin.take().unwrap().write_all(b"\n").unwrap();
        assert!(!c.wait().unwrap().success());
        assert!(h.is_in_library("kites") && h.there("disk/Kites") && h.there("disk/Moved/kites.exe") == h.p("disk/Kites").is_symlink());
    };
    meanwhile(&|| h.win("boats", "Boats", "Windows", "disk/Kites/boats.exe", "p", json!({})));
    std::fs::remove_file(h.p(".local/share/pogue/windows/boats.json")).unwrap();
    // a list that can't be read may name it
    meanwhile(&|| drop(std::fs::write(h.p(".local/share/pogue/windows/boats.json"), "{ cut sho")));
    std::fs::remove_file(h.p(".local/share/pogue/windows/boats.json")).unwrap();
    meanwhile(&|| {
        std::fs::rename(h.p("disk/Kites"), h.p("disk/Moved")).unwrap();
        symlink("Moved", h.p("disk/Kites")).unwrap();
    });
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_store_app() {
    let shared = ".local/share/pogue/prefixes/uwp";
    let data = |p: &str| format!("{p}/drive_c/users/kim/AppData/Local/Packages/Kites_x");
    let set_up = |h: &Home, name: &str, from: &str, prefix: &str| {
        h.prefix(shared);
        h.prefix(prefix);
        h.file(&format!("{from}/AppxManifest.xml"));
        h.file(&format!("{prefix}/drive_c/UWP/{name}/AppxManifest.xml"));
        h.file(&format!("{}/LocalState/save", data(prefix)));
        let own = if prefix == shared { String::new() } else { h.p(prefix).display().to_string() };
        std::fs::write(h.file(&format!(".local/share/wine-pogue/apps/{name}.source")), format!("{}\n\n{own}\n\n", h.p(from).display())).unwrap();
    };
    for ticked in [&[][..], &["files"], &["saves"], &["files", "saves"]] {
        let on = |x: &str| ticked.contains(&x);
        // from a folder, in the prefix they share
        let h = Home::new(&format!("store{}", ticked.concat()));
        set_up(&h, "Kites", "disk/Kites", shared);
        h.remove("Kites", ticked);
        assert_eq!((h.there("disk/Kites"), h.there(&data(shared))), (!on("files"), !on("saves")), "{ticked:?}");
        assert!(h.there(&format!("{shared}/system.reg")) && !h.there(&format!("{shared}/drive_c/UWP/Kites")));
        // in a prefix that Pogue made for its installer
        let own = "Games/Pogue/Kites";
        set_up(&h, "Kites", &format!("{own}/drive_c/Apps/Kites"), own);
        std::fs::write(h.file(".local/share/pogue/state.json"), json!({ "created_prefixes": { "Kites": h.p(own) } }).to_string()).unwrap();
        h.remove("Kites", ticked);
        assert_eq!((h.there(&format!("{own}/drive_c/Apps/Kites")), h.there(&data(own)), h.there(own)), (!on("files"), !on("saves"), ticked.len() < 2), "{ticked:?}");
    }
    // one from another launcher's prefix, and one whose folder another version is from
    let h = Home::new("store-other");
    let lutris = "Games/kites";
    set_up(&h, "Kites", &format!("{lutris}/drive_c/Apps/Kites"), lutris);
    h.remove("Kites", &["files", "saves"]);
    assert!(!h.there(&format!("{lutris}/drive_c/Apps/Kites")) && h.there(&format!("{lutris}/system.reg")) && h.there(&format!("{lutris}/drive_c/users/kim/x")));
    set_up(&h, "Kites", "disk/Kites", shared);
    set_up(&h, "Boats", "disk/Kites", shared);
    assert!(h.offer("Kites").contains("Used(\"Boats\")"));
    // unpacked by wine-pogue: it goes in any case, and isn't asked about
    set_up(&h, "Boats", ".local/share/wine-pogue/packages/Boats", shared);
    assert!(h.offer("Boats").contains("files: Choice { go: [], why: None, hidden: true"));
    h.remove("Boats", &[]);
    assert!(!h.there(".local/share/wine-pogue/packages/Boats") && h.there(".local/share/wine-pogue"));
}

/// Saves by their name: only a folder that is called just as the game goes, and only from the game's own prefix.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn only_saves_that_are_surely_the_games() {
    let h = Home::new("exact");
    h.prefix("p");
    let user = "p/drive_c/users/kim";
    // wine gives a prefix the player's own Documents
    h.file("Documents/Papers/thesis.odt");
    h.file("Documents/Papers Please/save");
    symlink(h.p("Documents"), h.p(&format!("{user}/Documents"))).unwrap();
    h.file("disk/PP/pp.exe");
    h.win("papers", "Papers, Please", "Windows", "disk/PP/pp.exe", "p", json!({}));
    let said = h.offer("win:papers");
    assert!(said.contains("saves: Choice { go: []"), "{said}");
    h.file(&format!("{user}/Saved Games/PapersPlease/1.sav"));
    h.remove("win:papers", &["saves"]);
    assert!(h.there("Documents/Papers/thesis.odt") && h.there("Documents/Papers Please/save") && !h.there(&format!("{user}/Saved Games/PapersPlease")));

    // another game's with a longer name, there or in the library
    for f in ["Kites/1.sav", "Kites 2/1.sav", "Maker/Kites/1.sav", "Maker/Boats/1.sav", "KITES/x"] {
        h.file(&format!("{user}/AppData/Roaming/{f}"));
    }
    h.file("p/drive_c/Maker/Kites/kites.exe");
    h.file("p/drive_c/Maker/Kites 2/kites2.exe");
    h.win("kites2", "Kites 2", "Windows", "p/drive_c/Maker/Kites 2/kites2.exe", "p", json!({}));
    h.win("kites", "Kites", "Windows", "p/drive_c/Maker/Kites/kites.exe", "p", json!({}));
    h.remove("win:kites", &["saves"]);
    let there = |f: &str| h.there(&format!("{user}/AppData/Roaming/{f}"));
    assert!(!there("Kites") && !there("Maker/Kites") && there("Kites 2/1.sav") && there("Maker/Boats/1.sav"));
}

/// A folder with more in it than the game: nothing of it is offered.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_folder_with_more_than_the_game() {
    let h = Home::new("mixed");
    h.prefix("p");
    let general = |id: &str, what: &str| {
        let said = h.offer(id);
        assert!(["General", "Unknown"].iter().any(|w| said.contains(&format!("files: Choice {{ go: [], why: Some({w})"))), "{what}: {said}");
        assert!(h.cant(id, &["files"]).contains("Nothing was removed"));
    };
    let kites = |exe: &str| {
        h.file(exe);
        h.win("kites", "Kites", "Windows", exe, "p", json!({}));
    };
    for (i, beside) in ["Boats/boats.exe", "Photos/a.jpg", "Boats.iso", "holiday.mp4", "letter.odt", "me.jpg", "boats.exe", "Boats/boats.chd", "Stuff/IMG_2041.JPG"].into_iter().enumerate() {
        let d = format!("disk/Mix{i}");
        h.file(&format!("{d}/{beside}"));
        kites(&format!("{d}/kites.exe"));
        general("win:kites", beside);
        assert!(h.there(&format!("{d}/{beside}")));
    }
    for d in ["Old Games", "My ROMs (new)", "PC_games", "old-downloads"] {
        kites(&format!("disk/{d}/kites.exe"));
        general("win:kites", d);
    }
    let x = h.file("disk/Mix/default.xex");
    h.file("disk/Mix/Boats.iso");
    h.console("xbox360", &[("kites", json!({ "path": x, "name": "Kites", "title_id": "4D530001" }))]);
    general("xbox360:kites", "an Xbox 360 game");
    let run = h.file("disk/Tools/kites.sh");
    h.file("disk/Tools/boats/boats.sh");
    h.console("linux", &[("kites", json!({ "path": run, "name": "Kites", "title_id": "kites", "within": h.p("disk/Tools") }))]);
    general("linux:kites", "a Linux game");
    // beside others in its console's folder: only its own files, never the folder
    for (dir, key) in [("Games/Pogue/PSP", "psp"), ("Games/Pogue/PlayStation", "psx")] {
        let iso = h.file(&format!("{dir}/kites.iso"));
        h.console(key, &[("kites", json!({ "path": iso, "name": "Kites", "title_id": "KITES00001" }))]);
        h.remove(&format!("{key}:kites"), &["files"]);
        assert!(!iso.exists() && h.there(dir), "{dir}");
    }
    let x = h.file("Games/Pogue/Xbox 360/default.xex");
    h.console("xbox360", &[("kites", json!({ "path": x, "name": "Kites", "title_id": "4D530001" }))]);
    general("xbox360:kites", "in the console's folder itself");

    // what games have beside their program isn't another's
    for f in ["kites.exe", "config.exe", "Kites manual.pdf", "readme.doc", "icon.png", "bin/server.exe", "redist/vcredist.exe", "data/movies/intro.mp4", "maps/a.jpg", "KITES.CUE", "docs/help.pdf"] {
        h.file(&format!("disk/Kites/{f}"));
    }
    kites("disk/Kites/kites.exe");
    h.remove("win:kites", &["files"]);
    assert!(!h.there("disk/Kites"));
}

/// Extra content that another game is started with, in this one's folder: that stays.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn extra_content_of_another_game() {
    let h = Home::new("extra");
    let (kites, boats, pack) = (h.file("disk/Kites/default.xex"), h.file("disk/Boats/default.xex"), h.file("disk/Kites/DLC/pack"));
    let game = |p: &Path, name: &str, title: &str| json!({ "path": p, "name": name, "title_id": title });
    h.console("xbox360", &[("kites", game(&kites, "Kites", "4D530001")), ("boats", game(&boats, "Boats", "4D530002"))]);
    let extra = |title: &str| std::fs::write(h.p(".local/share/pogue/xbox360/extras.json"), json!([{ "path": pack, "kind": "dlc", "title_id": title, "place": "x" }]).to_string()).unwrap();
    extra("4d530002");
    assert!(h.cant("xbox360:kites", &["files"]).contains("Boats uses this too"));
    assert!(pack.is_file() && kites.is_file());
    // its own, elsewhere, is the player's
    extra("4D530002");
    h.remove("xbox360:boats", &["files"]);
    assert!(pack.is_file() && !h.there("disk/Boats"));
}

/// Updates and extra content that a game is started with from where they are have a box of their own, with the game and without
/// it. Those another edition here is started with too aren't in it.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn loose_extra_content_has_its_own_box() {
    let h = Home::new("loose-extra");
    let (kites, near, far) = (h.file("disk/Kites/default.xex"), h.file("disk/Kites/DLC/near"), h.file("disk/packs/far"));
    let list = h.p(".local/share/pogue/xbox360/extras.json");
    let known = |all: &[&PathBuf]| {
        let all: Vec<_> = all.iter().map(|p| json!({ "path": p, "kind": "dlc", "title_id": "4D530001", "game": "Kites", "place": p.file_name().unwrap().to_str() })).collect();
        std::fs::write(&list, json!(all).to_string()).unwrap();
    };
    let game = || json!({ "path": kites, "name": "Kites", "title_id": "4D530001" });
    let other = h.file("disk/Kites 2/default.xex");
    let again = |all: &[(&str, serde_json::Value)]| {
        let _ = std::fs::remove_file(h.p(".local/share/pogue/folders/extras.json"));
        h.console("xbox360", all);
        known(&[&near, &far]);
    };
    // not ticked: they stay, also in the game's folder
    again(&[("kites", game())]);
    h.remove("xbox360:kites", &["files"]);
    assert!(near.is_file() && far.is_file() && !kites.exists());
    // another edition has them too
    h.file("disk/Kites/default.xex");
    again(&[("kites", game()), ("kites2", json!({ "path": other, "name": "Kites 2", "title_id": "4D530001" }))]);
    assert!(h.cant("xbox360:kites", &["files"]).contains("Kites 2 uses this too"));
    assert!(h.cant("xbox360:kites", &["extras"]).contains("Kites 2 uses this too"));
    assert!(near.is_file() && far.is_file() && kites.is_file());
    // ticked, the game's files stay
    again(&[("kites", game())]);
    h.remove("xbox360:kites", &["extras"]);
    assert!(!near.exists() && !far.exists() && kites.is_file());
    assert_eq!(std::fs::read_to_string(&list).unwrap().trim(), "[]");
    // without the game there is nothing but that box
    let (near, far) = (h.file("disk/Kites/DLC/near"), h.file("disk/packs/far"));
    again(&[]);
    let said = String::from_utf8(h.pogue(&["--test-remove-game", "xbox360:4d530001"]).stdout).unwrap();
    assert!(said.contains("files: Choice { go: [], why: None, hidden: true") && said.contains("saves: Choice { go: [], why: None, hidden: true"), "{said}");
    h.remove("xbox360:4d530001", &[]);
    assert!(near.is_file() && far.is_file());
    again(&[]);
    h.remove("xbox360:4d530001", &["extras"]);
    assert!(!near.exists() && !far.exists());
}

/// A company's folder with its games in it, and something loose.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_companys_folder_is_no_game() {
    let h = Home::new("company");
    h.prefix("p");
    for (dir, exe, other) in [("Program Files/Maker", "Kites/kites.exe", "Boats/boats.exe"), ("SIERRA", "SQ/kites.exe", "KQ/boats.exe"), ("Alone", "Kites/bin/kites.exe", "readme.txt")] {
        let d = format!("p/drive_c/{dir}");
        for f in [exe, other, "readme.txt", "SIERRA.INI"] {
            h.file(&format!("{d}/{f}"));
        }
        h.win("kites", "Kites", "Windows", &format!("{d}/{exe}"), "p", json!({}));
        h.remove("win:kites", &["files"]);
        assert!(!h.there(&format!("{d}/{}", exe.split('/').next().unwrap())) && h.there(&format!("{d}/{other}")) && h.there(&format!("{d}/SIERRA.INI")), "{dir}");
    }
    // the same outside of a prefix, started in the company's folder
    h.file("disk/Maker/Boats/a.dat");
    h.file("disk/Maker/readme.txt");
    h.file("disk/Maker/Kites/kites.exe");
    h.win("kites", "Kites", "Windows", "disk/Maker/Kites/kites.exe", "p", json!({ "workdir": h.p("disk/Maker") }));
    h.remove("win:kites", &["files"]);
    assert!(!h.there("disk/Maker/Kites") && h.there("disk/Maker/Boats/a.dat") && h.there("disk/Maker/readme.txt"));
}

/// A prefix whose place can't be told may be in what would go.
#[test]
fn a_prefix_that_cant_be_placed() {
    let h = Home::new("dots");
    h.prefix("disk/Kites/pfx");
    h.file("disk/Kites/kites.exe");
    h.file(&format!("disk/Kites/pfx/{SAVES}/1.sav"));
    for prefix in ["disk/Kites/data/../pfx", "disk/Boats/../Kites/pfx"] {
        h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", prefix, json!({}));
        assert!(h.cant("win:kites", &["files"]).contains("Nothing was removed"), "{prefix}");
        assert!(h.cant("win:kites", &["saves"]).contains("Nothing was removed"), "{prefix}");
    }
    assert!(h.there("disk/Kites/kites.exe") && h.there(&format!("disk/Kites/pfx/{SAVES}/1.sav")) && h.is_in_library("kites"));
}

/// Another game's entry that can't be understood may be about this folder.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn entries_that_say_nothing() {
    let h = Home::new("unread");
    h.prefix("p");
    h.file("disk/Kites/kites.exe");
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    let unsure = |what: &str| assert!(h.offer("win:kites").contains("files: Choice { go: [], why: Some(Unsure)"), "{what}");
    let source = h.file(".local/share/wine-pogue/apps/Boats.source");
    std::fs::write(&source, b"/disk/\xff\xfe\n\n\n\n").unwrap();
    unsure("a source that isn't text");
    std::fs::remove_file(&source).unwrap();
    let version = h.file(".local/share/wine-pogue/versions/Boats/1.0/source");
    std::fs::write(&version, b"/disk/\xff\xfe\n").unwrap();
    unsure("the same of a version");
    std::fs::remove_dir_all(h.p(".local/share/wine-pogue")).unwrap();
    h.win("boats", "Boats", "Windows", "p/x.exe", "p", json!({ "exe": "disk/Kites/boats.exe" }));
    unsure("a place that isn't whole");
    std::fs::remove_file(h.p(".local/share/pogue/windows/boats.json")).unwrap();
    h.remove("win:kites", &["files"]);
    assert!(!h.there("disk/Kites"));
}

/// Another game is told to take its files from this one's folder.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn files_another_game_is_started_with() {
    let h = Home::new("named");
    h.prefix("p");
    h.file("disk/Kites/kites.exe");
    h.file("disk/Kites/kites.wad");
    h.file("disk/Port/port.exe");
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    symlink("/", h.file("p/dosdevices/x").with_file_name("z:")).unwrap();
    let wad = h.p("disk/Kites/kites.wad").display().to_string();
    let windows = format!("Z:{}", wad.replace('/', "\\"));
    for more in [json!({ "args": format!("-iwad {wad}") }), json!({ "args": format!("-iwad \"{windows}\" -x") }), json!({ "args": "-iwad ../Kites/kites.wad" }),
                 json!({ "args": "-iwad=..\\Kites\\kites.wad" }), json!({ "env": format!("A=1\nWADDIR={}", h.p("disk/Kites").display()) }),
                 json!({ "args": "Kites/kites.wad", "workdir": h.p("disk") })] {
        h.win("port", "Port", "Windows", "disk/Port/port.exe", "p", more.clone());
        assert!(h.offer("win:kites").contains("files: Choice { go: [], why: Some(Used(\"Port\"))"), "{more}");
    }
    h.win("port", "Port", "Windows", "disk/Port/port.exe", "p", json!({ "args": "-fast /nosound -skill 4" }));
    h.remove("win:kites", &["files"]);
    assert!(!h.there("disk/Kites") && h.there("disk/Port/port.exe"));
}

/// The game's folder is gone, and there is a copy of it elsewhere: that is no part of it.
#[test]
fn a_copy_isnt_the_game() {
    let h = Home::new("copy");
    h.prefix("p");
    let program: Vec<u8> = (0..5000u32).flat_map(|i| i.to_le_bytes()).collect();
    let put = |p: &str| std::fs::write(h.file(p), &program).unwrap();
    put("disk/Kites/kites.exe");
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    // (its program is known by what is in it once it was matched with the list of games)
    use sha2::Digest;
    let m = h.p("disk/Kites/kites.exe").metadata().unwrap();
    let sha: String = sha2::Sha256::digest(&program).iter().map(|b| format!("{b:02x}")).collect();
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({ "exe_hash": { "sha256": sha, "size": m.len(), "mtime": m.mtime() } }));
    std::fs::remove_dir_all(h.p("disk/Kites")).unwrap();
    put("disk/copies/Kites/kites.exe");
    let said = h.offer("win:kites");
    assert!(said.contains("why: Some(Gone)"), "{said}");
    h.remove("win:kites", &[]);
    assert!(h.there("disk/copies/Kites/kites.exe") && !h.is_in_library("kites"));
}

/// It is started while it is being removed.
#[test]
fn a_start_during_a_removal() {
    let h = Home::new("start");
    kites(&h, "Games/Pogue/Kites", true);
    std::fs::write(h.p("wine/bin/wine"), "#!/bin/bash\ncase \"$*\" in *kites.exe*) touch \"$HOME/started\";; esac\n").unwrap();
    // (stopping what runs in its prefix is where the removal waits here)
    std::fs::write(h.p("wine/bin/wineserver"), "#!/bin/bash\ntouch \"$HOME/removing\"; for i in $(seq 200); do [ -e \"$HOME/go\" ] && exit; sleep 0.05; done\n").unwrap();
    let mut removing = h.command("win:kites", &["--go", "files", "saves"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !h.there("removing") && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.win("kites", "Kites", "Windows", "Games/Pogue/Kites/drive_c/Program Files/Kites/kites.exe", "Games/Pogue/Kites", json!({}));
    let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
    let o = c.args(["--run", "win:kites", "--from-gui"]).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &h.0).env("USER", "kim").env("LANG", "C")
        .env("WINE_UWP_DIR", h.p("wine")).stdin(Stdio::null()).output().unwrap();
    std::fs::write(h.p("go"), "").unwrap();
    assert!(removing.wait().unwrap().success());
    assert!(!h.there("started") && !o.status.success(), "{}", text(&o));
}

/// A console's save that can't be deleted: the rest goes all the same, and what is left is said.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_save_that_cant_be_deleted() {
    let h = Home::new("stuck");
    let iso = h.file("disk/Kites/kites.iso");
    h.console("psp", &[("kites", json!({ "path": iso, "name": "Kites", "title_id": "KITES00001" }))]);
    let save = h.file(".local/share/pogue/psp/data/states/KITES00001/x");
    let closed = |p: &Path, mode| std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    let states = save.parent().unwrap().parent().unwrap();
    closed(states, 0o555);
    let said = h.cant("psp:kites", &["files", "saves"]);
    closed(states, 0o755);
    assert!(said.contains("is removed, but not all of its files") && said.contains("KITES00001"), "{said}");
    assert!(!iso.exists() && h.games_of("psp").as_object().unwrap().is_empty() && save.exists());
}

/// A folder that can't be deleted from: the game is out of the library, and what is left is said.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_deletion_that_fails_halfway() {
    let h = Home::new("halfway");
    h.prefix("p");
    h.file("disk/Kites/kites.exe");
    h.file("disk/Kites/data/a");
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    std::fs::set_permissions(h.p("disk"), std::fs::Permissions::from_mode(0o555)).unwrap();
    let said = h.cant("win:kites", &["files"]);
    std::fs::set_permissions(h.p("disk"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(said.contains("Kites is removed, but not all of its files") && said.contains("disk/Kites"), "{said}");
    assert!(!h.is_in_library("kites") && h.there("disk") && h.there("p/system.reg"));
}

/// One version of a Store app that isn't the one in use.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn one_version_of_a_store_app() {
    let h = Home::new("version");
    let shared = ".local/share/pogue/prefixes/uwp";
    h.prefix(shared);
    for v in ["1.0", "2.0"] {
        h.file(&format!("disk/Kites {v}/AppxManifest.xml"));
        std::fs::write(h.file(&format!(".local/share/wine-pogue/versions/Kites/{v}/source")), format!("{}\n", h.p(&format!("disk/Kites {v}")).display())).unwrap();
        h.file(&format!(".local/share/wine-pogue/versions/Kites/{v}/data/LocalState/save"));
    }
    h.file("disk/Kites 3.0/AppxManifest.xml");
    h.file(&format!("{shared}/drive_c/UWP/Kites/AppxManifest.xml"));
    std::fs::write(h.file(".local/share/wine-pogue/apps/Kites.source"), format!("{}\n\n\n3.0\n", h.p("disk/Kites 3.0").display())).unwrap();
    let said = h.offer("Kites@1.0");
    assert!(said.contains("Kites 1.0") && !said.contains("Kites 2.0") && !said.contains("Kites 3.0"), "{said}");
    h.remove("Kites@1.0", &["files"]);
    assert!(!h.there("disk/Kites 1.0") && h.there("disk/Kites 2.0/AppxManifest.xml") && h.there("disk/Kites 3.0/AppxManifest.xml"));
    assert!(!h.there(".local/share/wine-pogue/versions/Kites/1.0/source") && h.there(".local/share/wine-pogue/versions/Kites/2.0/source") && h.there(".local/share/wine-pogue/apps/Kites.source"));
}

/// Its own prefix, and nothing in it that looks like saves: that is said, and the prefix goes only with both.
#[test]
fn a_prefix_without_known_saves() {
    let h = Home::new("nosaves");
    h.prefix("Games/Pogue/Kites");
    h.file("Games/Pogue/Kites/drive_c/Kites/kites.exe");
    h.win("kites", "Kites", "Windows", "Games/Pogue/Kites/drive_c/Kites/kites.exe", "Games/Pogue/Kites", json!({ "created_prefix": true }));
    let said = h.offer("win:kites");
    assert!(said.contains("none_found: true") && said.contains("whole: Some"), "{said}");
    h.remove("win:kites", &["files"]);
    assert!(!h.there("Games/Pogue/Kites/drive_c/Kites") && h.there("Games/Pogue/Kites/system.reg"));
}

/// The way to the games is a link, and the game is written down by the one name and its prefix by the other.
#[test]
fn games_behind_a_link() {
    let h = Home::new("behind");
    std::fs::create_dir_all(h.p("disk/G")).unwrap();
    symlink(h.p("disk/G"), h.p("Games")).unwrap();
    h.prefix("disk/G/Pogue/Kites");
    h.file("disk/G/Pogue/Kites/drive_c/Program Files/Kites/bin/kites.exe");
    h.file("disk/G/Pogue/Kites/drive_c/Program Files/Kites/data/a");
    h.win("kites", "Kites", "Windows", "Games/Pogue/Kites/drive_c/Program Files/Kites/bin/kites.exe", "disk/G/Pogue/Kites", json!({}));
    h.remove("win:kites", &["files"]);
    assert!(!h.there("disk/G/Pogue/Kites/drive_c/Program Files/Kites") && h.there("disk/G/Pogue/Kites/system.reg") && h.there("Games"));
}

/// Another game's list of discs names this one's file.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_playlist_of_another_game() {
    let h = Home::new("playlist");
    let track = h.file("isos/kites.bin");
    let iso = h.file("isos/kites.chd");
    std::fs::write(h.file("isos/kites.cue"), "FILE \"kites.bin\" BINARY\n  TRACK 01 MODE2/2352\n").unwrap();
    for (name, list) in [("set/all.m3u", "../isos/kites.chd\n".to_string()), ("set/all.m3u", format!("{}\n", iso.display())), ("set/all.cue", "FILE \"../isos/kites.chd\" BINARY\n".into()),
                         ("isos/all.gdi", "1\n1 0 4 2352 kites.chd 0\n".into()), ("isos/all.m3u", "# mine\nKITES.CHD\n".into())] {
        std::fs::write(h.file(name), &list).unwrap();
        h.file("isos/boats.chd");
        for discs in [json!([]), json!([h.p("isos/boats.chd")])] {
            h.console("psx", &[("kites", json!({ "path": iso, "name": "Kites", "title_id": "SLUS-00001" })),
                               ("all", json!({ "path": h.p(name), "name": "Everything", "title_id": "SLUS-00002", "discs": discs }))]);
            assert!(h.cant("psx:kites", &["files"]).contains("Everything uses this too"), "{name} {list}");
        }
    }
    // a list of a list, and a Windows game's CD
    std::fs::write(h.file("set/all.m3u"), "../isos/kites.cue\n").unwrap();
    h.console("psx", &[("kites", json!({ "path": track, "name": "Kites", "title_id": "SLUS-00001" })), ("all", json!({ "path": h.p("set/all.m3u"), "name": "Everything", "title_id": "SLUS-00002" }))]);
    assert!(h.cant("psx:kites", &["files"]).contains("Everything uses this too"));
    h.console("psx", &[("kites", json!({ "path": track, "name": "Kites", "title_id": "SLUS-00001" }))]);
    h.prefix("p");
    h.file("disk/Boats/boats.exe");
    h.win("boats", "Boats", "Windows", "disk/Boats/boats.exe", "p", json!({ "cd_image": h.p("isos/kites.cue") }));
    assert!(h.cant("psx:kites", &["files"]).contains("Boats uses this too"));
    assert!(iso.exists() && track.exists());
}


// ------------------------------------------------------------------------------------------- only what is surely the game's

/// Loose things beside a program: there is no proof that its folder is the game's.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn loose_things_in_the_same_folder() {
    let h = Home::new("loose");
    h.prefix("p");
    let beside = ["taxes.txt", "photos.zip", "passwords.kdbx", "thesis.tex", "song.mp3", "Old/2019/letter.odt", "Pets/cat.jpg", "boats.bat", "Boats/bin/boats.exe", "Boats/data/boats.dat", "Kites backup.7z",
                  "painting.psd", "family.png", "plan.md", "list"];
    for (i, f) in beside.into_iter().enumerate() {
        // (the second is called like nothing Pogue could know of)
        for d in [format!("Stuff{i}"), format!("disk/Evening {i}")] {
            h.file(&format!("{d}/kites.exe"));
            h.file(&format!("{d}/{f}"));
            h.win("kites", "Kites", "Windows", &format!("{d}/kites.exe"), "p", json!({}));
            let said = h.offer("win:kites");
            assert!(["General", "Unknown"].iter().any(|w| said.contains(&format!("files: Choice {{ go: [], why: Some({w})"))), "{d}/{f}: {said}");
            assert!(h.cant("win:kites", &["files"]).contains("Nothing was removed") && h.there(&format!("{d}/{f}")));
        }
    }
    // the folder's name proves nothing when the game's title may be from it
    h.file("disk/Evening/run.exe");
    h.file("disk/Evening/taxes.txt");
    h.win("evening", "Evening", "Windows", "disk/Evening/run.exe", "p", json!({}));
    assert!(isnt_its(&h.cant("win:evening", &["files"])));
    std::fs::remove_file(h.p("disk/Evening/taxes.txt")).unwrap();
    h.file("disk/Evening/data/a.pak");
    assert!(isnt_its(&h.cant("win:evening", &["files"])));
    std::fs::remove_dir_all(h.p("disk/Evening/data")).unwrap();
    h.file("disk/Evening/run.ini");
    h.remove("win:evening", &["files"]);
    assert!(!h.there("disk/Evening"));
    // everything there is known to be the game's, whatever the folder is called
    for f in ["kites.exe", "kites.ini", "KITES.DAT"] {
        h.file(&format!("disk/Noon/{f}"));
    }
    h.win("kites", "Kites", "Windows", "disk/Noon/kites.exe", "p", json!({}));
    h.remove("win:kites", &["files"]);
    assert!(!h.there("disk/Noon") && h.there("disk"));
}

/// Its folder has its program's name, and something in it is another game; or the player's, and then the window says so.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn something_else_in_a_folder_with_its_name() {
    let h = Home::new("named-mixed");
    h.prefix("p");
    for (i, f) in ["Kites 2/kites2.exe", "x/Boats/bin/boats.exe", "Boats/play.exe", "x/Boats.iso", "Kites 3.iso", ".git/config", "other/drive_c/a", ".Trash-1000/files/a"].into_iter().enumerate() {
        let d = format!("disk{i}/Kites");
        h.file(&format!("{d}/kites.exe"));
        h.file(&format!("{d}/{f}"));
        h.win("kites", "Kites", "Windows", &format!("{d}/kites.exe"), "p", json!({}));
        assert!(h.cant("win:kites", &["files"]).contains("isn't only this game's"), "{f}");
    }
    let theirs = ["a/b/c/letter.docx", "x/IMG_2041.JPG", "passwords.kdbx", "photos.zip", "x/DCIM/a.png", "Documents/a", "tool.exe", "docs/will.pdf", "data/a.pak"];
    theirs.iter().for_each(|f| drop(h.file(&format!("disk/Kites/{f}"))));
    h.file("disk/Kites/kites.exe");
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    let mut said: Vec<String> = h.named("win:kites").into_iter().map(|p| p.strip_prefix(h.p("disk/Kites")).unwrap().display().to_string()).collect();
    said.sort();
    let mut all = theirs.map(str::to_string);
    all.sort();
    assert_eq!(said, all);
    h.remove("win:kites", &["files"]);
    assert_eq!(h.trash(), [("Kites".to_string(), h.p("disk/Kites"))]);
    // a folder in it that can't be looked into
    let closed = h.file("disk/Kites/secret/a").with_file_name("");
    h.file("disk/Kites/kites.exe");
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0)).unwrap();
    let said = h.cant("win:kites", &["files"]);
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(said.contains("couldn't read all"), "{said}");
}

/// Folders that are the game's, as they come.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn folders_with_the_games_name() {
    let h = Home::new("names");
    h.prefix("p");
    for (dir, title, exe) in [("disk/Kites v1.2 (GOG)", "Kites", "kites.exe"), ("disk/Kites-1.2-win64", "My flying game", "kites.exe"), ("disk/Kites", "Kites", "bin/x64/kites.exe"),
                              ("disk/The Kites", "Kites", "Kites.exe"), ("p/drive_c/KITE4", "Kites four", "KITE4E.EXE"), ("Games/Pogue/Windows/Kites", "Kites: Gold Edition", "kites.exe")] {
        h.file(&format!("{dir}/{exe}"));
        for f in ["readme.txt", "data/a.pak", "manual.pdf", "KitesEditor/kiteseditor.exe", "movies/intro.mp4"] {
            h.file(&format!("{dir}/{f}"));
        }
        if title == "Kites four" {
            std::fs::remove_dir_all(h.p(&format!("{dir}/KitesEditor"))).unwrap();
        }
        h.win("kites", title, "Windows", &format!("{dir}/{exe}"), "p", json!({}));
        h.remove("win:kites", &["files"]);
        assert!(!h.there(dir) && h.p(dir).parent().unwrap().is_dir(), "{dir}");
    }
}

/// A folder that Pogue unpacked for a game is its own, whatever it is called; not one that took its place.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_folder_that_pogue_made() {
    let h = Home::new("made");
    h.prefix("p");
    let unpack = || h.unpack("disk/noon.zip", &["kites.exe", "levels.txt", "a.xyz"]);
    unpack();
    let game = || h.win("kites", "Kites", "Windows", "disk/noon/kites.exe", "p", json!({}));
    game();
    h.remove("win:kites", &["files"]);
    assert!(!h.there("disk/noon"));
    // (what is put there later stays, and the window says so)
    unpack();
    h.file("disk/noon/boats.exe");
    game();
    assert!(h.offer("win:kites").contains(&format!("stays: [{:?}]", h.p("disk/noon/boats.exe"))));
    h.remove("win:kites", &["files"]);
    assert!(h.there("disk/noon/boats.exe") && !h.there("disk/noon/kites.exe") && !h.there("disk/noon/a.xyz"));
    std::fs::remove_dir_all(h.p("disk/noon")).unwrap();
    // another folder in its place
    unpack();
    std::fs::rename(h.p("disk/noon"), h.p("disk/moved")).unwrap();
    for f in ["kites.exe", "levels.txt"] {
        h.file(&format!("disk/noon/{f}"));
    }
    game();
    assert!(isnt_its(&h.cant("win:kites", &["files"])));
}

#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_store_package_among_other_things() {
    let h = Home::new("package");
    let shared = ".local/share/pogue/prefixes/uwp";
    h.prefix(shared);
    let from = |d: &str| {
        h.file(&format!("{d}/AppxManifest.xml"));
        h.file(&format!("{shared}/drive_c/UWP/Kites/AppxManifest.xml"));
        std::fs::write(h.file(".local/share/wine-pogue/apps/Kites.source"), format!("{}\n\n\n\n", h.p(d).display())).unwrap();
    };
    for f in ["letter.odt", "Photos/IMG_2041.JPG", "taxes.txt"] {
        h.file(&format!("disk/Evening/{f}"));
        from("disk/Evening");
        assert!(isnt_its(&h.cant("Kites", &["files"])), "{f}");
        std::fs::remove_dir_all(h.p("disk/Evening")).unwrap();
    }
    // its own list of files names all that is there; and its whole name
    from("disk/Evening");
    std::fs::write(h.file("disk/Evening/AppxBlockMap.xml"), "<BlockMap><File Name=\"Assets\\a &amp; b.png\" Size=\"1\"/><File Name=\"kites.exe\"/></BlockMap>").unwrap();
    h.file("disk/Evening/assets/a & b.png");
    h.file("disk/Evening/Kites.exe");
    h.remove("Kites", &["files"]);
    assert!(!h.there("disk/Evening"));
    from("disk/Kites_1.0.0.0_x64__abcde12345");
    h.file("disk/Kites_1.0.0.0_x64__abcde12345/data.bin");
    h.remove("Kites", &["files"]);
    assert!(!h.there("disk/Kites_1.0.0.0_x64__abcde12345") && h.there("disk"));
}

#[test]
fn a_whole_windows_that_is_a_folder() {
    let h = Home::new("os-folder");
    h.prefix("p");
    for d in ["Stuff", "disk/Evening"] {
        for f in ["WINDOWS/WIN.COM", "letter.odt", "Photos/IMG_2041.JPG"] {
            h.file(&format!("{d}/{f}"));
        }
        h.win("w31", "Windows 3.1", "Windows", d, "p", json!({ "os": { "version": "Win31", "disk": h.p(d) } }));
        assert!(isnt_its(&h.cant("win:w31", &["files"])));
    }
    // without the rest it may still be the player's
    std::fs::remove_file(h.p("disk/Evening/letter.odt")).unwrap();
    std::fs::remove_dir_all(h.p("disk/Evening/Photos")).unwrap();
    assert!(isnt_its(&h.cant("win:w31", &["files"])));
}

/// The prefix that has to stay is in the game's folder, and named in another way.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_prefix_by_another_name() {
    let set_up = |name: &str, prefix: &str| {
        let h = Home::new(name);
        h.prefix("disk/Kites/pfx");
        h.file("disk/Kites/kites.exe");
        h.file("disk/Kites/data/a");
        h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", prefix, json!({}));
        h
    };
    let h = set_up("by-link", "mypfx");
    symlink(h.p("disk/Kites/pfx"), h.p("mypfx")).unwrap();
    h.remove("win:kites", &["files"]);
    assert!(h.there("disk/Kites/pfx/system.reg") && h.there("disk/Kites/pfx/drive_c/users/kim/x") && !h.there("disk/Kites/kites.exe") && !h.there("disk/Kites/data"));
    let h = set_up("by-mount", "again/Kites/pfx");
    std::fs::create_dir_all(h.p("again")).unwrap();
    if h.mounted("mount --bind disk again", "win:kites", &["files"], "").is_some() {
        assert!(h.there("disk/Kites/pfx/system.reg") && h.there("disk/Kites/pfx/drive_c/users/kim/x"));
    }
}

/// Another game was put into the prefix of a Store app's second version, which goes in any case.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_game_in_a_store_versions_prefix() {
    let home = ".local/share/pogue/versions/Kites/2.0";
    let set_up = |name: &str| {
        let h = Home::new(name);
        h.prefix(".local/share/pogue/prefixes/uwp");
        h.prefix(&format!("{home}/prefix"));
        h.file("disk/Kites 2.0/AppxManifest.xml");
        h.file(&format!("{home}/prefix/drive_c/UWP/Kites/AppxManifest.xml"));
        std::fs::write(h.file(&format!("{home}/apps/Kites.source")), format!("{}\n\n\n2.0\n", h.p("disk/Kites 2.0").display())).unwrap();
        h.file(&format!("{home}/versions/Kites/2.0/data/LocalState/save"));
        h
    };
    for ticked in [&[][..], &["files", "saves"]] {
        let h = set_up(&format!("version-game{}", ticked.len()));
        h.file(&format!("{home}/prefix/drive_c/Boats/boats.exe"));
        h.win("boats", "Boats", "Windows", &format!("{home}/prefix/drive_c/Boats/boats.exe"), &format!("{home}/prefix"), json!({}));
        let said = h.cant("whole=Kites@2.0", ticked);
        assert!(said.contains("Boats uses this too") && h.there(&format!("{home}/apps/Kites.source")) && h.there("disk/Kites 2.0/AppxManifest.xml"), "{said}");
        // the same when it isn't in the library: the app goes, and what else is in there stays
        std::fs::remove_file(h.p(".local/share/pogue/windows/boats.json")).unwrap();
        let said = h.cant("whole=Kites@2.0", ticked);
        assert!(said.contains("is removed") && h.there(&format!("{home}/prefix/drive_c/Boats/boats.exe")) && !h.there(&format!("{home}/apps/Kites.source")), "{said}");
    }
    let h = set_up("version-alone");
    h.remove("whole=Kites@2.0", &[]);
    assert!(!h.there(&format!("{home}/prefix")) && h.there(&format!("{home}/versions/Kites/2.0/data/LocalState/save")) && h.there("disk/Kites 2.0"));
    let h = set_up("version-saves");
    h.remove("whole=Kites@2.0", &["saves", "files"]);
    assert!(!h.there(home) && !h.there("disk/Kites 2.0"));
    let was: Vec<PathBuf> = h.trash().into_iter().map(|x| x.1).collect();
    assert!(was.contains(&h.p(&format!("{home}/versions/Kites/2.0/data"))) && was.contains(&h.p(&format!("{home}/prefix"))), "{was:?}");
}

/// Steam's games are safe also when the library doesn't show them, and so is what other launchers name in any way.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn launchers_that_arent_shown() {
    let h = Home::new("not-shown");
    h.prefix("p");
    h.settings(json!({ "sources_on": [] }));
    let steam = ".local/share/Steam/steamapps";
    h.file(&format!("{steam}/common/Kites/kites.exe"));
    std::fs::write(h.file(&format!("{steam}/libraryfolders.vdf")), format!("\"libraryfolders\"\n{{\n\"0\"\n{{\n\"path\" \"{}\"\n}}\n}}\n", h.p(".local/share/Steam").display())).unwrap();
    h.win("kites", "Kites", "Windows", &format!("{steam}/common/Kites/kites.exe"), "p", json!({}));
    assert!(h.cant("win:kites", &["files"]).contains("Steam uses this too"));

    h.file("disk/Kites/kites.exe");
    h.file("disk/Kites/kites.wad");
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    let wad = h.p("disk/Kites/kites.wad").display().to_string();
    let lutris = ".local/share/lutris/games/port-1.yml";
    let yml = |text: String| std::fs::write(h.file(lutris), text).unwrap();
    for args in [format!("  args: -iwad {wad}"), format!("  args: -iwad \"Z:{}\"", wad.replace('/', "\\")), "  args: '-iwad ~/disk/Kites/kites.wad'".into(), format!("  working_dir: {}", h.p("disk/Kites").display())] {
        yml(format!("name: Port\ngame:\n  exe: /usr/bin/port\n{args}\n"));
        let said = h.cant("win:kites", &["files"]);
        assert!(said.contains("Port uses this too"), "{args}: {said}");
    }
    std::fs::remove_file(h.p(lutris)).unwrap();
    // a link in a launcher's game leads into the folder
    h.file("disk/Port/port.exe");
    let config = ".config/heroic/GamesConfig/a.json";
    std::fs::write(h.file(config), json!({ "a": { "launcherArgs": format!("-file {wad}"), "winePrefix": h.p("Games/Heroic/pfx") } }).to_string()).unwrap();
    assert!(h.cant("win:kites", &["files"]).contains("Heroic uses this too"));
    std::fs::write(h.file(config), "{ cut").unwrap();
    assert!(h.offer("win:kites").contains("files: Choice { go: [], why: Some(Unsure)"));
    std::fs::remove_file(h.p(config)).unwrap();
    let options = h.file(".local/share/Steam/userdata/1/config/localconfig.vdf");
    std::fs::write(&options, format!("\"LaunchOptions\"\t\t\"%command% -iwad \\\"{wad}\\\"\"\n")).unwrap();
    assert!(h.cant("win:kites", &["files"]).contains("Steam uses this too"));
    std::fs::write(&options, "\"LaunchOptions\"\t\t\"%command% -fast\"\n").unwrap();
    h.remove("win:kites", &["files"]);
    assert!(!h.there("disk/Kites") && h.there(&format!("{steam}/common/Kites/kites.exe")));
}

/// What a link in another game's folder leads to is that game's too.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn another_games_link_into_the_folder() {
    let h = Home::new("link-in");
    h.prefix("p");
    h.file("disk/Kites/kites.exe");
    h.file("disk/Kites/music/a.ogg");
    h.file("disk/Boats/boats.exe");
    symlink(h.p("disk/Kites/music"), h.p("disk/Boats/music")).unwrap();
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    h.win("boats", "Boats", "Windows", "disk/Boats/boats.exe", "p", json!({}));
    assert!(h.cant("win:kites", &["files"]).contains("Boats uses this too"));
}

/// A list that can't be read isn't an empty one.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn lists_that_cant_be_read() {
    let h = Home::new("lists");
    h.prefix("p");
    let iso = h.file("disk/Kites/kites.iso");
    h.win("boats", "Boats", "Windows", "disk/Boats/boats.exe", "p", json!({ "cd_image": iso }));
    h.console("psp", &[("kites", json!({ "path": iso, "name": "Kites", "title_id": "KITES00001" }))]);
    let unsure = |what: &str| {
        assert!(h.offer("psp:kites").contains("files: Choice { go: [], why: Some(Unsure)"), "{what}");
        assert!(h.cant("psp:kites", &["files"]).contains("Nothing was removed") && iso.exists());
    };
    let closed = |p: &str, mode| std::fs::set_permissions(h.p(p), std::fs::Permissions::from_mode(mode)).unwrap();
    closed(".local/share/pogue/windows", 0);
    unsure("the folder of Windows games");
    closed(".local/share/pogue/windows", 0o755);
    std::fs::remove_file(h.p(".local/share/pogue/windows/boats.json")).unwrap();
    for d in [".local/share/wine-pogue/apps", ".local/share/wine-pogue/versions", ".local/share/pogue/versions", ".local/share/pogue/versions/Boats", ".local/share/lutris/games"] {
        std::fs::create_dir_all(h.p(d)).unwrap();
        closed(d, 0);
        unsure(d);
        closed(d, 0o755);
    }
    // a console that this Pogue doesn't know
    h.console("newconsole", &[("boats", json!({ "path": iso, "name": "Boats", "title_id": "X" }))]);
    unsure("another console's list");
    h.console("newconsole", &[]);
    h.remove("psp:kites", &["files"]);
    assert!(!iso.exists());
}

/// Nobody can be kept from starting it meanwhile.
#[test]
fn where_no_lock_can_be_made() {
    let h = Home::new("lock");
    kites(&h, "Games/Pogue/Kites", true);
    h.file(".local/share/pogue/locks");
    assert!(h.cant("win:kites", &["files", "saves"]).contains("Nothing was removed"));
    assert!(h.is_in_library("kites") && h.there(&format!("Games/Pogue/Kites/{SAVES}/1.sav")));
    h.remove("win:kites", &[]);
    assert!(h.there("Games/Pogue/Kites/system.reg"));
}

/// Another game's prefix for its runner, while the disk with that game isn't connected.
#[test]
fn a_runners_prefix_while_a_disk_is_away() {
    let h = Home::new("away");
    h.prefix("p");
    std::fs::create_dir_all(h.p("mnt")).unwrap();
    let made = |name: &str, of: &str, disk: &str| {
        let d = format!(".local/share/pogue/runner-prefixes/wine/{name}");
        std::fs::write(h.file(&format!("{d}/made.json")), json!({ "version": "1", "of": h.p(of), "disk": if disk.is_empty() { PathBuf::new() } else { h.p(disk) }, "own": [] }).to_string()).unwrap();
        h.file(&format!("{d}/pfx/drive_c/x.sav"));
        d
    };
    h.file("disk2/other/a");
    let stay = [made("away", "mnt/boats", ""), made("noted", "disk2/boats", "disk2"), made("used", "p2/gone", "")];
    h.file("p2/a");
    h.file("disk/Boats/boats.exe");
    h.win("boats", "Boats", "Windows", "disk/Boats/boats.exe", "p2/gone", json!({}));
    let goes = made("gone", "p2/no-more", "");
    h.file("disk/Kites/kites.exe");
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    h.remove("win:kites", &[]);
    for d in stay {
        assert!(h.there(&format!("{d}/pfx/drive_c/x.sav")), "{d}");
    }
    // the one of a prefix that is gone does go, to the Trash
    assert!(!h.there(&goes) && h.trash() == [("gone".to_string(), h.p(&goes))], "{:?}", h.trash());
}

/// A program that isn't in the library, or something of the player's, in the prefix Pogue made for the game.
#[test]
fn something_else_in_its_own_prefix() {
    let own = "Games/Pogue/Kites";
    for (i, f) in ["drive_c/Program Files/Boats/boats.exe", "drive_c/users/kim/AppData/Roaming/Boats/1.sav", "drive_c/users/kim/AppData/Roaming/Maker/Boats/1.sav", "drive_c/users/kim/Documents/letter.docx", "drive_c/taxes.txt",
                   "drive_c/ProgramData/Boats/a", "notes.txt", "drive_c/users/kim/Saved Games/Boats/1"].into_iter().enumerate() {
        let h = Home::new(&format!("inprefix{i}"));
        kites(&h, own, true);
        h.file(&format!("{own}/{f}"));
        assert!(h.offer("win:kites").contains("whole: None"), "{f}");
        h.remove("win:kites", &["files", "saves"]);
        assert!(h.there(&format!("{own}/{f}")) && h.there(&format!("{own}/system.reg")) && !h.there(&format!("{own}/drive_c/Program Files/Kites")) && !h.there(&format!("{own}/{SAVES}")), "{f}");
    }
    // what Windows and games bring along isn't another program
    let h = Home::new("inprefix");
    kites(&h, own, true);
    for f in ["drive_c/Program Files/Common Files/a.dll", "drive_c/Program Files (x86)/NVIDIA Corporation/PhysX/a.dll", "drive_c/users/kim/AppData/Local/Microsoft/a", "drive_c/users/kim/Temp/x",
              "drive_c/ProgramData/Package Cache/a.exe", "drive_c/users/kim/AppData/LocalLow/Kites Studio/a.sav", "user.reg", "dosdevices/x"] {
        h.file(&format!("{own}/{f}"));
    }
    h.remove("win:kites", &["files", "saves"]);
    assert!(!h.there(own));
}

/// A folder of games that isn't in the settings any more.
#[test]
fn a_folder_of_games_from_before() {
    let h = Home::new("before");
    h.prefix("p");
    h.settings(json!({ "games_folder": h.p("disk/New") }));
    h.file("disk/Evening/kites.exe");
    h.file("disk/Evening/Boats/data/boats.dat");
    h.win("kites", "Kites", "Windows", "disk/Evening/kites.exe", "p", json!({}));
    assert!(h.cant("win:kites", &["files"]).contains("Nothing was removed") && h.there("disk/Evening/Boats/data/boats.dat"));
}

/// Lists of discs with .mds and .ccd files, whose data has the same name beside them.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn lists_with_their_data_beside_them() {
    for (list, data) in [("mds", &["mdf"][..]), ("ccd", &["img", "sub"])] {
        let h = Home::new(&format!("beside-{list}"));
        for e in data.iter().chain([&list]) {
            h.file(&format!("isos/Kites.{e}"));
            h.file(&format!("isos/Boats.{e}"));
        }
        std::fs::write(h.file("set/all.m3u"), format!("../isos/Kites.{list}\n")).unwrap();
        let kites = ("kites", json!({ "path": h.p(&format!("isos/Kites.{}", data[0])), "name": "Kites", "title_id": "SLUS-00001" }));
        h.console("psx", &[kites.clone(), ("all", json!({ "path": h.p("set/all.m3u"), "name": "Everything", "title_id": "SLUS-00002" }))]);
        assert!(h.cant("psx:kites", &["files"]).contains("Everything uses this too"), "{list}");
        // and with nobody else: all of it, and nothing of the other
        h.console("psx", &[("kites", json!({ "path": h.p(&format!("isos/Kites.{list}")), "name": "Kites", "title_id": "SLUS-00001" }))]);
        h.remove("psx:kites", &["files"]);
        for e in data.iter().chain([&list]) {
            assert!(!h.there(&format!("isos/Kites.{e}")) && h.there(&format!("isos/Boats.{e}")), "{e}");
        }
    }
    // somebody's list with another game in it, and one that names something that is no disc
    let h = Home::new("lists-mixed");
    h.file("isos/Kites (Disc 1).chd");
    h.file("isos/Boats.chd");
    h.file("isos/taxes.txt");
    let list = h.file("isos/Kites.m3u");
    h.console("psx", &[("kites", json!({ "path": list, "name": "Kites", "title_id": "SLUS-00001" }))]);
    for (more, goes) in [("Boats.chd\n", false), ("taxes.txt\n", false), ("", true)] {
        std::fs::write(&list, format!("Kites (Disc 1).chd\n{more}")).unwrap();
        if goes {
            h.remove("psx:kites", &["files"]);
        } else {
            assert!(h.cant("psx:kites", &["files"]).contains("Nothing was removed"), "{more}");
        }
    }
    assert!(!h.there("isos/Kites (Disc 1).chd") && h.there("isos/Boats.chd") && h.there("isos/taxes.txt"));
}

// ----------------------------------------------------------------------------------------------------------- the Trash

/// Put back from the Trash, everything is as it was.
#[test]
fn back_from_the_trash() {
    let h = Home::new("back");
    kites(&h, "Games/Pogue/Kites", true);
    h.file("precious/a");
    let game = "Games/Pogue/Kites/drive_c/Program Files/Kites";
    symlink(h.p("precious"), h.p(&format!("{game}/docs"))).unwrap();
    symlink("kites.exe", h.p(&format!("{game}/same é %41.exe"))).unwrap();
    std::fs::set_permissions(h.p(&format!("{game}/kites.exe")), std::fs::Permissions::from_mode(0o751)).unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::new(900_000_000, 123_456_789);
    std::fs::File::options().write(true).open(h.p(&format!("{game}/data/a.pak"))).unwrap().set_modified(old).unwrap();
    std::fs::File::open(h.p(&format!("{game}/data"))).unwrap().set_modified(old).unwrap();
    std::fs::set_permissions(h.p(&format!("{game}/data")), std::fs::Permissions::from_mode(0o555)).unwrap();
    std::fs::set_permissions(h.p(game), std::fs::Permissions::from_mode(0o555)).unwrap();
    let set_up = std::fs::read(h.p(".local/share/pogue/windows/kites.json")).unwrap();
    for (ticked, names) in [(&["files"][..], &["Kites"][..]), (&["saves"], &["Kites"]), (&["files", "saves"], &["Kites"])] {
        let was = [h.tree(game), h.tree(&format!("Games/Pogue/Kites/{SAVES}")), h.tree("Games/Pogue/Kites/drive_c/windows")];
        h.remove("win:kites", ticked);
        assert_eq!(h.trash().iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), names, "{ticked:?}");
        h.put_back();
        assert_eq!([h.tree(game), h.tree(&format!("Games/Pogue/Kites/{SAVES}")), h.tree("Games/Pogue/Kites/drive_c/windows")], was, "{ticked:?}");
        std::fs::write(h.p(".local/share/pogue/windows/kites.json"), &set_up).unwrap();
    }
    assert!(h.there("precious/a"));
    // (or the temporary folder couldn't be deleted)
    for d in [game.to_string(), format!("{game}/data")] {
        std::fs::set_permissions(h.p(&d), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// The same name several times: each has a place of its own there, and nothing that was in it is touched.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn the_same_name_in_the_trash() {
    let h = Home::new("again-trash");
    h.prefix("p");
    // (a file without its .trashinfo, as some leave behind)
    std::fs::create_dir_all(h.p(".local/share/Trash/info")).unwrap();
    std::fs::write(h.file(".local/share/Trash/files/Kites/mine"), "mine").unwrap();
    std::fs::write(h.file(".local/share/Trash/info/Kites.2.trashinfo"), "somebody's").unwrap();
    for i in 0..3 {
        std::fs::write(h.file(&format!("disk{i}/Kites/kites.exe")), format!("{i}")).unwrap();
        h.win("kites", "Kites", "Windows", &format!("disk{i}/Kites/kites.exe"), "p", json!({}));
        h.remove("win:kites", &["files"]);
    }
    assert_eq!(std::fs::read_to_string(h.p(".local/share/Trash/files/Kites/mine")).unwrap(), "mine");
    assert_eq!(std::fs::read_to_string(h.p(".local/share/Trash/info/Kites.2.trashinfo")).unwrap(), "somebody's");
    std::fs::remove_dir_all(h.p(".local/share/Trash/files/Kites")).unwrap();
    std::fs::remove_file(h.p(".local/share/Trash/info/Kites.2.trashinfo")).unwrap();
    let got = h.trash();
    assert_eq!(got.len(), 3, "{got:?}");
    h.put_back();
    for i in 0..3 {
        assert_eq!(std::fs::read_to_string(h.p(&format!("disk{i}/Kites/kites.exe"))).unwrap(), format!("{i}"));
    }
}

/// On another drive: into that drive's own Trash, by a rename; and where there can't be one, it stays.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn another_drive() {
    let h = Home::new("drive");
    h.prefix("p");
    h.file("src/Games2/Kites/kites.exe");
    h.file("src/Games2/Kites/data/a");
    std::fs::create_dir_all(h.p("disk")).unwrap();
    h.file("p/drive_c/users/kim/AppData/Roaming/Kites/1.sav");
    let game = |exe: &str| h.win("kites", "Kites", "Windows", exe, "p", json!({}));
    let mount = "mount -t tmpfs none disk && cp -a src/. disk";
    let after = "ls -a disk > ls; cp -a disk after";
    game("disk/Games2/Kites/kites.exe");
    let Some(o) = h.mounted(mount, "win:kites", &["files", "saves"], after) else { return };
    assert!(o.status.success(), "{}", text(&o));
    // (who runs it is 0 there)
    let there = trash_in(&h.p("after/.Trash-0"), Path::new("/top"));
    assert_eq!(there, [("Kites".to_string(), PathBuf::from("/top/Games2/Kites"))]);
    assert!(h.there("after/.Trash-0/files/Kites/data/a") && !h.there("after/Games2/Kites"));
    assert_eq!(h.p("after/.Trash-0").metadata().unwrap().mode() & 0o777, 0o700);
    // its saves are on the home's drive
    assert_eq!(h.trash().iter().map(|x| x.1.clone()).collect::<Vec<_>>(), [h.p("p/drive_c/users/kim/AppData/Roaming/Kites")]);

    // no Trash can be made there, and the drive can't be written to
    for (i, more) in ["touch disk/.Trash-0", "mount -o remount,ro none disk"].into_iter().enumerate() {
        let _ = std::fs::remove_dir_all(h.p("after"));
        let _ = std::fs::remove_dir_all(h.p(".local/share/Trash"));
        h.file("p/drive_c/users/kim/AppData/Roaming/Kites/1.sav");
        game("disk/Games2/Kites/kites.exe");
        let o = h.mounted(&format!("{mount} && {more}"), "win:kites", &["files", "saves"], after).unwrap();
        let said = text(&o);
        assert!(!o.status.success() && said.contains("is removed, but not all") && said.contains("disk/Games2/Kites couldn't be moved to the Trash") && said.contains("no Trash on its drive"), "{i}: {said}");
        // it is there as before, and the rest went on
        assert!(h.there("after/Games2/Kites/kites.exe") && h.there("after/Games2/Kites/data/a") && !h.is_in_library("kites"));
        assert_eq!(h.trash().len(), 1);
    }
    // the drive's top itself is no game's
    h.file("src/kites.exe");
    game("disk/kites.exe");
    let o = h.mounted(mount, "win:kites", &["files"], "").unwrap();
    assert!(!o.status.success() && text(&o).contains("why: Some(General)"), "{}", text(&o));
}

/// Something else is mounted in the game's folder: that isn't the game's.
#[test]
fn a_drive_in_the_games_folder() {
    let h = Home::new("mount-in");
    h.prefix("p");
    h.file("disk/Kites/kites.exe");
    std::fs::create_dir_all(h.p("disk/Kites/data")).unwrap();
    h.file("precious/a");
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    for mount in ["mount -t tmpfs none disk/Kites/data", "mount --bind precious disk/Kites/data"] {
        let Some(o) = h.mounted(mount, "win:kites", &["files"], "") else { return };
        assert!(!o.status.success() && text(&o).contains("Nothing was removed"), "{}", text(&o));
        assert!(h.there("disk/Kites/kites.exe") && h.there("precious/a") && h.is_in_library("kites"));
    }
}

/// The home's own Trash can't be used: nothing is deleted instead.
#[test]
fn no_trash_at_home() {
    let h = Home::new("no-trash");
    kites(&h, "Games/Pogue/Kites", true);
    h.file(".local/share/Trash");
    let said = h.cant("win:kites", &["files", "saves"]);
    assert!(said.contains("Kites is removed, but not all of its files") && said.contains(&ours("Games/Pogue/Kites couldn't be moved to the Trash and stays")), "{said}");
    assert!(!h.is_in_library("kites") && h.there(&format!("Games/Pogue/Kites/{SAVES}/1.sav")) && h.there("Games/Pogue/Kites/drive_c/Program Files/Kites/kites.exe"));
}

/// Only a part of a folder goes: each piece by its own name, and one that can't go doesn't keep the others.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn pieces_in_the_trash() {
    let h = Home::new("pieces");
    h.prefix("disk/Kites/pfx");
    for f in ["kites.exe", "data/a", "data/SaveGames/1", "music/b"] {
        h.file(&format!("disk/Kites/{f}"));
    }
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "disk/Kites/pfx", json!({}));
    let was = h.tree("disk/Kites");
    // (from a folder that can't be written to, nothing can be taken)
    std::fs::set_permissions(h.p("disk/Kites/data"), std::fs::Permissions::from_mode(0o555)).unwrap();
    let said = h.cant("win:kites", &["files"]);
    std::fs::set_permissions(h.p("disk/Kites/data"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(said.contains("disk/Kites/data/a: "), "{said}");
    let mut got = h.trash();
    got.sort();
    assert_eq!(got, [("kites.exe".to_string(), h.p("disk/Kites/kites.exe")), ("music".to_string(), h.p("disk/Kites/music"))]);
    assert!(h.there("disk/Kites/data/SaveGames/1") && h.there("disk/Kites/pfx/system.reg"));
    h.put_back();
    let names = |t: &[String]| t.iter().map(|l| l.split(' ').next().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(&h.tree("disk/Kites")), names(&was));
}

/// A console's saves, and what its game installed.
#[test]
fn a_consoles_saves_in_the_trash() {
    let h = Home::new("console-trash");
    let iso = h.file("disk/Kites/kites.iso");
    h.console("psp", &[("kites", json!({ "path": iso, "name": "Kites", "title_id": "KITES00001" }))]);
    let state = h.file(".local/share/pogue/psp/data/states/KITES00001/x");
    h.remove("psp:kites", &["saves"]);
    assert!(iso.exists() && !state.exists());
    assert!(h.trash().iter().any(|x| state.starts_with(&x.1)), "{:?}", h.trash());
}

// ------------------------------------------------------------------------------------------------ the player's own things in the game's places

/// What of these was offered and went, though nothing says that it is the game's.
fn lost(h: &Home, dir: &str, exe: &str, title: &str, theirs: &[&str]) -> Vec<String> {
    let mut lost = Vec::new();
    for f in theirs {
        let _ = std::fs::remove_dir_all(h.p(dir));
        h.file(&format!("{dir}/{exe}"));
        h.file(&format!("{dir}/{f}"));
        h.win("it", title, "Windows", &format!("{dir}/{exe}"), "p", json!({}));
        let _ = h.command("win:it", &["--go", "files"]).output().unwrap();
        if !h.there(&format!("{dir}/{f}")) {
            lost.push(f.to_string());
        }
    }
    lost
}

/// The title is from the folder's name, and the player's things are in folders called as games have them too.
#[test]
fn title_from_the_folder_and_common_subfolders() {
    let h = Home::new("theirs-title");
    h.prefix("p");
    let l = lost(&h, "disk/Evening", "run.exe", "Evening", &["docs/will.pdf", "docs/novel.txt", "video/wedding.mp4", "images/beach.jpg", "music/our song.mp3", "data/taxes.csv", "Setup/keys.txt", "content/diary.md"]);
    assert!(l.is_empty(), "went with the game: {l:?}");
}

/// The same with other programs beside it, which may be other games.
#[test]
fn title_from_the_folder_and_other_programs() {
    let h = Home::new("theirs-programs");
    h.prefix("p");
    let l = lost(&h, "disk/Evening", "solitaire.exe", "Evening", &["chess.exe", "Chess/play.exe", "chess.sav", "recording.wav", "accounts.db"]);
    assert!(l.is_empty(), "went with the game: {l:?}");
}

/// Pogue unpacked it, and the player put things in later.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn put_into_a_made_folder_later() {
    let h = Home::new("theirs-made");
    h.prefix("p");
    let mut l = Vec::new();
    for f in ["thesis.pdf", "photos.zip", "wedding.mp4", "novel.txt", "Boats/play.exe", "me.jpg", "Boats.iso"] {
        let _ = std::fs::remove_dir_all(h.p("disk/noon"));
        h.unpack("disk/noon.zip", &["kites.exe", "a.xyz"]);
        assert!(h.there("disk/noon/a.xyz"));
        h.file(&format!("disk/noon/{f}"));
        h.win("kites", "Kites", "Windows", "disk/noon/kites.exe", "p", json!({}));
        let _ = h.command("win:kites", &["--go", "files"]).output().unwrap();
        if !h.there(&format!("disk/noon/{f}")) {
            l.push(f);
        }
    }
    assert!(l.is_empty(), "went with the game: {l:?}");
}

/// The list of what Pogue put into a folder: a changed file is still the game's, what the game makes itself goes and is named,
/// and a list that can't be read says nothing.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_folder_with_its_list() {
    let h = Home::new("listed");
    h.prefix("p");
    let came = ["Evening/run.exe", "Evening/GAMEMAPS.CK4", "Evening/data/a.pak", "Evening/data/readme.txt"];
    let set_up = |kind: &str| {
        let _ = std::fs::remove_dir_all(h.p("disk/Evening"));
        h.unpack("disk/e.zip", &came);
        h.win("evening", "Evening", kind, "disk/Evening/run.exe", "p", json!({}));
    };
    set_up("Dos");
    std::fs::write(h.p("disk/Evening/data/readme.txt"), "changed since").unwrap();
    let made = ["SAVEGAM0.CK4", "data/run.cfg", "saves/slot1", "screenshots/0001.png"];
    let theirs = ["NOTES.DOC", "saves/letter.odt", "screenshots/IMG_2041.JPG", "accounts.db", "Boats/saves/slot1", "Boats/boats.exe", "docs/will.pdf"];
    made.iter().chain(&theirs).for_each(|f| drop(h.file(&format!("disk/Evening/{f}"))));
    let mut said: Vec<String> = h.named("win:evening").iter().map(|p| p.strip_prefix(h.p("disk/Evening")).unwrap().display().to_string()).collect();
    said.sort();
    // (one that came and is another by now is named too)
    assert_eq!(said, ["SAVEGAM0.CK4", "data/readme.txt", "data/run.cfg", "saves/slot1", "screenshots/0001.png"]);
    h.remove("win:evening", &["files"]);
    for f in came.map(|f| f.strip_prefix("Evening/").unwrap()).iter().chain(&made) {
        assert!(!h.there(&format!("disk/Evening/{f}")), "{f}");
    }
    theirs.iter().for_each(|f| assert!(h.there(&format!("disk/Evening/{f}")), "{f}"));

    // no list, one that is cut short, and one about another folder
    let lists = h.p(".local/share/pogue/put-there");
    let list = || std::fs::read_dir(&lists).unwrap().map(|e| e.unwrap().path()).find(|p| std::fs::read_to_string(p).unwrap().contains("disk/Evening")).unwrap();
    for broken in 0..3 {
        set_up("Windows");
        assert!(h.offer("win:evening").contains("files: Choice { go: [Target"));
        let (at, text) = (list(), std::fs::read_to_string(list()).unwrap());
        match broken {
            0 => std::fs::remove_file(at).unwrap(),
            1 => std::fs::write(at, &text[..text.len() / 2]).unwrap(),
            _ => std::fs::write(at, text.replace("disk/Evening", "disk/Morning")).unwrap(),
        }
        assert!(isnt_its(&h.cant("win:evening", &["files"])) && h.there("disk/Evening/data/a.pak"), "{broken}");
    }
    // several games in one archive: each its own folder only
    h.unpack("disk/two.zip", &["Two/Kites/kites.exe", "Two/Kites/a.pak", "Two/Boats/boats.exe"]);
    h.win("kites", "Kites", "Windows", "disk/Two/Kites/kites.exe", "p", json!({}));
    h.remove("win:kites", &["files"]);
    assert!(!h.there("disk/Two/Kites") && h.there("disk/Two/Boats/boats.exe"));
}

/// What an installer put into a folder of its own is known, and what a later one adds there; not what was there before.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn what_an_installer_put_there() {
    let h = Home::new("installer");
    h.prefix("p");
    let c = h.p("p/drive_c").display().to_string();
    let install = |files: &[&str]| {
        let lines: String = files.iter().map(|f| format!("mkdir -p \"$(dirname \"{c}/{f}\")\"; echo x > \"{c}/{f}\"\n")).collect();
        std::fs::write(h.p("wine/bin/wine"), format!("#!/bin/sh\ncase \"$*\" in *setup.exe*) :;; *) exit 0;; esac\n{lines}")).unwrap();
        // (a Windows program)
        let mut exe = vec![0u8; 0x100];
        exe[..2].copy_from_slice(b"MZ");
        exe[0x3c] = 0x80;
        exe[0x80..0x86].copy_from_slice(b"PE\0\0\x64\x86");
        exe[0x98..0x9a].copy_from_slice(&[0x0b, 0x02]);
        std::fs::write(h.p("setup.exe"), exe).unwrap();
        let o = h.pogue(&["--test-win-install", h.p("setup.exe").to_str().unwrap(), h.p("p").to_str().unwrap()]);
        assert!(h.there(&format!("p/drive_c/{}", files[0])), "{}", text(&o));
    };
    h.file("p/drive_c/Program Files/Old/a");
    install(&["Program Files/Evening/run.exe", "Program Files/Evening/data/a.pak", "Program Files/Old/b"]);
    h.file("p/drive_c/Program Files/Evening/novel.txt");
    install(&["Program Files/Evening/data/patch.pak", "Program Files/Evening/run.exe"]);
    h.win("evening", "Evening", "Windows", "p/drive_c/Program Files/Evening/run.exe", "p", json!({}));
    h.remove("win:evening", &["files"]);
    let left = h.tree("p/drive_c/Program Files/Evening");
    assert!(left.len() == 2 && left[1].contains("novel.txt"), "{left:?}");
    // (nothing is known of a folder that was there)
    h.file("p/drive_c/Program Files/Old/run.exe");
    h.win("old", "Old", "Windows", "p/drive_c/Program Files/Old/run.exe", "p", json!({}));
    assert!(h.cant("win:old", &["files"]).contains("Nothing was removed"));
}

/// A folder in the prefix's Documents that has the game's title, which may be from its folder: letters, not saves.
#[test]
fn saves_by_title_alone() {
    let h = Home::new("theirs-saves");
    h.prefix("p");
    let mut l = Vec::new();
    for f in ["Documents/Letters/to mum.docx", "AppData/Roaming/Letters/profile.kdbx", "Saved Games/Letters/IMG_2041.JPG"] {
        h.file("disk/Letters/run.exe");
        let at = format!("p/drive_c/users/kim/{f}");
        h.file(&at);
        h.win("it", "Letters", "Windows", "disk/Letters/run.exe", "p", json!({}));
        let _ = h.command("win:it", &["--go", "saves"]).output().unwrap();
        if !h.there(&at) {
            l.push(f);
        }
    }
    assert!(l.is_empty(), "went as saves: {l:?}");
}

/// The player's things in the prefix Pogue made, of kinds that aren't listed.
#[test]
fn whole_prefix() {
    let own = "Games/Pogue/Kites";
    let mut l = Vec::new();
    for (i, f) in ["drive_c/users/kim/Documents/novel.md", "drive_c/users/kim/Documents/budget.csv", "drive_c/users/kim/Documents/letter.odp", "drive_c/users/kim/Music/song.flac", "drive_c/users/kim/Desktop/film.mkv",
                   "drive_c/backup.tar", "drive_c/windows/letter.docx", "drive_c/Program Files/Common Files/budget.xlsx", "drive_c/users/kim/Documents/Kites notes/thesis.docx", "drive_c/users/kim/Temp/letter.docx"].into_iter().enumerate() {
        let h = Home::new(&format!("theirs-prefix{i}"));
        kites(&h, own, true);
        h.file(&format!("{own}/{f}"));
        let _ = h.command("win:kites", &["--go", "files", "saves"]).output().unwrap();
        if !h.there(&format!("{own}/{f}")) {
            l.push(f);
        }
    }
    assert!(l.is_empty(), "went with the prefix: {l:?}");
}

/// The home's data folder is a link, and the game is in the Trash already; and a Trash within the game's folder.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn trash_and_game_in_one_another() {
    let h = Home::new("theirs-trash");
    h.prefix("p");
    std::fs::create_dir_all(h.p("big/share")).unwrap();
    std::fs::create_dir_all(h.p(".local")).unwrap();
    symlink(h.p("big/share"), h.p(".local/share")).unwrap();
    h.file("big/share/Trash/files/Kites/kites.exe");
    h.file("big/share/Trash/info/x");
    h.win("kites", "Kites", "Windows", ".local/share/Trash/files/Kites/kites.exe", "p", json!({}));
    let said = text(&h.command("win:kites", &["--go", "files"]).output().unwrap());
    let still = h.there("big/share/Trash/files/Kites/kites.exe") && !h.there("big/share/Trash/info/Kites.trashinfo") && !h.there("big/share/Trash/info/Kites.2.trashinfo");
    let h = Home::new("theirs-trash2");
    h.prefix("p");
    h.file("disk/Kites/kites.exe");
    h.file("disk/Kites/.Trash-1000/files/private");
    h.file("disk/Kites/bin/files/mine");
    std::fs::create_dir_all(h.p("disk/Kites/bin/info")).unwrap();
    std::fs::create_dir_all(h.p(".local/share")).unwrap();
    symlink(h.p("disk/Kites/bin"), h.p(".local/share/Trash")).unwrap();
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    let _ = h.command("win:kites", &["--go", "files"]).output().unwrap();
    assert!(h.there("disk/Kites/bin/files/mine") && h.there("disk/Kites/.Trash-1000/files/private"), "the Trash in the game's folder went");
    assert!(still, "from the Trash to the Trash: {said}");
}

// ------------------------------------------------------------------------------------------------- many made-up libraries

/// (splitmix64)
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn one<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[(self.next() % of.len() as u64) as usize]
    }
    fn is(&mut self, one_in: u64) -> bool {
        self.next() % one_in == 0
    }
}

/// Every file says whose it is. Whatever is ticked, and however the library lies, only the removed game's own ever leave their
/// place, and what the window named: all of it is in the Trash. Of a game that Pogue unpacked, nothing else goes at all, but for
/// what is where the game keeps its saves.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn many_libraries() {
    const MANY: u64 = 300;
    let took = [std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0)];
    let next = std::sync::atomic::AtomicU64::new(0);
    let one = |seed: u64| {
        let mut d = Dice(seed);
        let h = Home::new(&format!("many{seed}"));
        let put = |p: &str, whose: &str| if !h.there(p) { std::fs::write(h.file(p), format!("{whose}:{p}")).unwrap() };
        let folders = ["disk", "disk/Evening", "disk/Maker", "Stuff", "Games/Pogue/Windows", "shared/drive_c", "shared/drive_c/Program Files", "own/drive_c", "own/drive_c/Program Files/Maker", "Games", "disk/Kites", "disk/Boats"];
        h.prefix("shared");
        h.prefix("own");
        // the games: each in a folder by its name, one that is shared, or in another's
        let names = [("kites", "Kites"), ("kites2", "Kites 2"), ("boats", "Boats"), ("lakes", "Lakes")];
        let mut at = Vec::new();
        let mut listed = None;
        for (id, title) in names {
            let base = *d.one(&folders);
            let dir = match d.next() % 5 {
                0 => base.to_string(),
                1 => format!("{base}/{title}/bin"),
                2 if !at.is_empty() => format!("{}/{title}", d.one(&at)),
                _ => format!("{base}/{title}"),
            };
            // (Pogue unpacked it)
            if id == "kites" && d.is(3) && dir != base && !h.there(&dir) {
                std::fs::create_dir_all(h.p(&dir)).unwrap();
                std::fs::remove_dir(h.p(&dir)).unwrap();
                let name = Path::new(&dir).file_name().unwrap().to_str().unwrap();
                h.unpack(&format!("{dir}.zip"), &["kites.exe", "data/a.pak", "levels/1.lvl", "SaveGames/1.sav"].map(|f| format!("{name}/{f}")).each_ref().map(|f| f.as_str()));
                std::fs::remove_file(h.p(&format!("{dir}.zip"))).unwrap();
                let _ = std::fs::remove_dir_all(h.p(".local/share/pogue/windows"));
                for f in ["kites.exe", "data/a.pak", "levels/1.lvl", "SaveGames/1.sav"] {
                    std::fs::write(h.p(&dir).join(f), format!("{id}:{dir}/{f}")).unwrap();
                }
                listed = Some(dir.clone());
            }
            put(&format!("{dir}/{id}.exe"), id);
            for f in ["data/a.pak", "levels/1.lvl", "SaveGames/1.sav"] {
                // (beside a program that is loose among others', whose they are can't be told: they are nobody's to take)
                let own = dir != base;
                put(&format!("{dir}/{f}"), if own { id } else { "nobody" });
            }
            let prefix = if d.is(2) { "own" } else { "shared" };
            put(&format!("{prefix}/drive_c/users/kim/AppData/Roaming/{title}/1.sav"), id);
            at.push(dir.clone());
            // some aren't in the library, some are only in another launcher's
            let by_link = d.is(5);
            let exe = if by_link {
                let link = format!("links/{id}");
                std::fs::create_dir_all(h.p("links")).unwrap();
                symlink(h.p(&dir), h.p(&link)).unwrap();
                format!("{link}/{id}.exe")
            } else {
                format!("{dir}/{id}.exe")
            };
            let more = if d.is(6) { json!({ "args": format!("-file {}", h.p(d.one::<String>(&at)).join("data/a.pak").display()) }) } else { json!({}) };
            let mut more = more;
            more["created_prefix"] = json!(prefix == "own");
            if id != "kites" && d.is(5) {
                std::fs::write(h.file(&format!(".local/share/lutris/games/{id}.yml")), format!("name: {title}\ngame:\n  exe: {}\n", h.p(&exe).display())).unwrap();
            } else if id == "kites" || !d.is(5) {
                h.win(id, title, "Windows", &exe, prefix, more);
            }
        }
        // the player's own things, anywhere; what nobody could tell from a game's (a loose text) not in a folder that has the
        // game's own name
        for i in 0..d.next() % 7 {
            let known = d.is(2);
            let base = if d.is(3) { d.one(&at).clone() } else { d.one(&folders).to_string() };
            let f = if known || base.contains("Kites") || at.contains(&base) { *d.one(&["letter.odt", "a/b/IMG_2041.JPG", "passwords.kdbx", "x/y/plan.docx", "photos.zip", "Photos/a.gif"]) }
                    else { *d.one(&["taxes.txt", "Old/list.csv", "song.mp3", "a.bin", "Pets/cat.jpg", "work/x"]) };
            put(&format!("{base}/{i}/{f}"), "player");
            // (loose too, where it isn't deep in something)
            put(&format!("{base}/{f}"), "player");
        }
        // and of every kind at any depth, where the games and their saves are
        let saves = |p: &str, t: &str| format!("{p}/drive_c/users/kim/{t}");
        let mut near = vec![at[0].clone(), at[0].clone(), at[0].clone()];
        for p in ["own", "shared"] {
            near.extend(["AppData/Roaming/Kites", "Saved Games/Kites", "Documents/Kites", "Documents", "Desktop", "Temp", "AppData/Local/Kites notes"].map(|t| saves(p, t)));
            near.push(format!("{p}/drive_c"));
        }
        for _ in 0..d.next() % 4 {
            let deep = *d.one(&["", "a/", "deep/er/", "docs/", "data/", "saves/", "Boats/", "Kites/"]);
            let f = *d.one(&["thesis.pdf", "novel.txt", "plan.docx", "budget.csv", "me.jpg", "IMG_2041.JPG", "film.mp4", "old.zip", "passwords.kdbx", "main.c", "list", "accounts.db", "mine.nds", "tool.exe"]);
            put(&format!("{}/{deep}{f}", d.one(&near)), "player");
        }
        // consoles' games: images in any of these folders, their lists, and lists that name another's
        let mut images = Vec::new();
        for (id, title) in [("kites", "Kites"), ("hills", "Hills"), ("kites3", "Kites 3")] {
            let dir = format!("{}{}", d.one(&folders), if d.is(2) { format!("/{title} disc") } else { String::new() });
            let (cue, bin) = (format!("{dir}/{title}.cue"), format!("{dir}/{title}.bin"));
            put(&bin, id);
            put(&format!("{dir}/{title}.txt"), "player");
            if !h.there(&cue) {
                let other = if d.is(5) && !images.is_empty() { format!("FILE \"{}\" BINARY\n", h.p(d.one::<String>(&images)).display()) } else { String::new() };
                std::fs::write(h.file(&cue), format!("REM {id}:\nFILE \"{title}.bin\" BINARY\n  TRACK 01 MODE2/2352\n{other}")).unwrap();
            }
            images.push(bin.clone());
            let path = if d.is(4) { &bin } else { &cue };
            // (some are in the library's list, some aren't)
            if id == "kites" || !d.is(5) {
                let file = h.p(".local/share/pogue/psx/games.json");
                let mut all: Value = std::fs::read(&file).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or(json!({}));
                all[id] = json!({ "path": h.p(path), "name": title, "title_id": format!("SLUS-{id}") });
                h.console("psx", &[]);
                std::fs::write(&file, all.to_string()).unwrap();
            }
        }
        // links between all of these
        for i in 0..d.next() % 4 {
            let (from, to) = (d.one(&at).clone(), d.one(&at).clone());
            let _ = symlink(h.p(&to), h.p(&from).join(format!("link{i}")));
        }
        let files = |h: &Home| -> Vec<(PathBuf, String)> {
            let (mut out, mut todo) = (Vec::new(), ["disk", "Stuff", "Games", "shared", "own"].map(|p| h.p(p)).to_vec());
            while let Some(p) = todo.pop() {
                for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
                    match e.file_type().unwrap() {
                        t if t.is_dir() => todo.push(e.path()),
                        t if t.is_file() => out.push((e.path(), std::fs::read_to_string(e.path()).unwrap())),
                        _ => {}
                    }
                }
            }
            out
        };
        let before = files(&h);
        let ticked: &[&str] = d.one::<&[&str]>(&[&["files"], &["saves"], &["files", "saves"], &["files", "saves"]]);
        let game = if d.is(3) { "psx:kites" } else { "win:kites" };
        let named = h.named(game);
        let o = h.command(game, &[&["--go"], ticked].concat()).output().unwrap();
        let after: std::collections::BTreeMap<PathBuf, String> = files(&h).into_iter().collect();
        let mut gone = 0;
        for (p, what) in &before {
            // (what a prefix has of its own goes with the prefix)
            let its = what.starts_with("kites:") || what.starts_with("REM kites:") || what == "x" && p.starts_with(h.p("own"));
            match after.get(p) {
                Some(now) => assert_eq!(now, what, "{seed}: {}", p.display()),
                None => {
                    let known = what.starts_with("kites:") && (p.extension().is_some_and(|e| e == "exe" || e == "bin") || listed.as_ref().is_some_and(|d| p.starts_with(h.p(d))))
                        || what.starts_with("REM") || p.starts_with(h.p("own/drive_c/windows")) || *p == h.p("own/system.reg");
                    assert!(known || named.contains(p), "{seed} {ticked:?}: {} ({what}) went, and nobody was told: {}", p.display(), text(&o));
                    let theirs = what.starts_with("player:") || what.starts_with("nobody:");
                    if let Some(at) = listed.as_ref().filter(|_| theirs).and_then(|d| p.strip_prefix(h.p(d)).ok()) {
                        assert!(at.starts_with("saves") && !["pdf", "txt", "docx", "csv", "jpg", "JPG", "mp4", "zip", "kdbx", "nds", "exe"].iter().any(|e| at.extension().is_some_and(|x| x == *e)), "{seed}: {} went", p.display());
                    }
                    assert!(its || theirs, "{seed} {ticked:?}: {} ({what}) is gone: {}", p.display(), text(&o));
                    let kept = h.trash().iter().any(|(n, was)| p.strip_prefix(was).is_ok_and(|r| {
                        let at = h.p(".local/share/Trash/files").join(n);
                        std::fs::read_to_string(if r.as_os_str().is_empty() { at } else { at.join(r) }).is_ok_and(|t| t == *what)
                    }));
                    assert!(kept, "{seed}: {} isn't in the Trash", p.display());
                    gone += 1;
                }
            }
        }
        assert_eq!(after.len() + gone, before.len(), "{seed}");
        if gone > 0 {
            took[usize::from(game == "psx:kites")].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    };
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if seed >= MANY {
                    return;
                }
                one(seed);
            });
        }
    });
    // (it says something only if enough of them did lose the game)
    let took = took.map(|t| t.into_inner() as u64);
    assert!(took[0] > MANY / 8 && took[1] > MANY / 12, "only {took:?} of {MANY} had anything to take");
}

/// A Windows program, for an installer that a script plays.
fn fake_setup(h: &Home, script: &str) -> String {
    std::fs::write(h.p("wine/bin/wine"), format!("#!/bin/sh\ncase \"$*\" in *setup.exe*) :;; *) exit 0;; esac\n{script}")).unwrap();
    let mut exe = vec![0u8; 0x100];
    exe[..2].copy_from_slice(b"MZ");
    exe[0x3c] = 0x80;
    exe[0x80..0x86].copy_from_slice(b"PE\0\0\x64\x86");
    exe[0x98..0x9a].copy_from_slice(&[0x0b, 0x02]);
    std::fs::write(h.p("setup.exe"), exe).unwrap();
    text(&h.pogue(&["--test-win-install", h.p("setup.exe").to_str().unwrap(), h.p("p").to_str().unwrap()]))
}

/// While an installer is open, the player puts something into the folder of a game that was there before it. It is then on that
/// game's list, and goes without being named.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn put_there_while_an_installer_runs() {
    let h = Home::new("n-during");
    h.prefix("p");
    let c = h.p("p/drive_c/Program Files").display().to_string();
    fake_setup(&h, &format!("mkdir -p \"{c}/Evening\"; echo x > \"{c}/Evening/evening.exe\"\n"));
    fake_setup(&h, &format!("mkdir -p \"{c}/Boats\"; echo x > \"{c}/Boats/boats.exe\"; echo mine > \"{c}/Evening/thesis.pdf\"\n"));
    h.win("evening", "Evening", "Windows", "p/drive_c/Program Files/Evening/evening.exe", "p", json!({}));
    let named = h.named("win:evening");
    h.remove("win:evening", &["files"]);
    assert!(h.there("p/drive_c/Program Files/Evening/thesis.pdf") || named.iter().any(|p| p.ends_with("thesis.pdf")), "went unnamed");
}

/// A file that came with the game, and that the player has made another one of since: it goes, and nobody says so.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_noted_file_that_is_another_by_now() {
    let h = Home::new("n-changed");
    h.prefix("p");
    h.unpack("disk/k.zip", &["Kites/kites.exe", "Kites/readme.txt", "Kites/a.pak"]);
    std::fs::remove_file(h.p("disk/Kites/readme.txt")).unwrap();
    std::fs::write(h.p("disk/Kites/readme.txt"), "what the player wrote, for a month").unwrap();
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    let named = h.named("win:kites");
    h.remove("win:kites", &["files"]);
    assert!(h.there("disk/Kites/readme.txt") || named.iter().any(|p| p.ends_with("readme.txt")), "went unnamed");
}

/// Another program in a prefix that goes whole, in the folders that installers use: gone without a name.
#[test]
fn programs_in_the_systems_folders() {
    let own = "Games/Pogue/Kites";
    let mut unnamed = Vec::new();
    for (i, f) in ["Temp/Boats/boats.exe", "Program Files/Common Files/Boats/boats.exe", "ProgramData/Microsoft/Boats/boats.exe"].into_iter().enumerate() {
        let h = Home::new(&format!("n-sys{i}"));
        kites(&h, own, true);
        h.file(&format!("{own}/drive_c/{f}"));
        let named = h.named("win:kites");
        let _ = h.command("win:kites", &["--go", "files", "saves"]).output().unwrap();
        if !h.there(&format!("{own}/drive_c/{f}")) && !named.iter().any(|p| p.ends_with(f)) {
            unnamed.push(f);
        }
    }
    assert!(unnamed.is_empty(), "went with the prefix, unnamed: {unnamed:?}");
}

/// Two games in one archive's folder, called like the one: the other goes with it, unnamed.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn another_game_on_the_same_list() {
    let h = Home::new("n-two");
    h.prefix("p");
    h.unpack("disk/Kites.zip", &["Kites/kites.exe", "Kites/a.pak", "Kites/Boats/boats.exe", "Kites/Boats/b.pak"]);
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    let named = h.named("win:kites");
    h.remove("win:kites", &["files"]);
    assert!(h.there("disk/Kites/Boats/boats.exe") || named.iter().any(|p| p.ends_with("boats.exe")), "went unnamed");
}

/// Ordinary games, as people have them: copied to where only games are put, unpacked by Pogue, or lying anywhere.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn ordinary_games() {
    let h = Home::new("n-ordinary");
    h.prefix("p");
    // (folder, program, other files)
    let all: &[(&str, &str, &[&str])] = &[
        ("Hollow Knight", "hollow_knight.exe", &["UnityPlayer.dll", "UnityCrashHandler64.exe", "hollow_knight_Data/level0", "MonoBleedingEdge/etc/mono/config"]),
        ("Celeste", "Celeste.exe", &["Content/a.xnb", "FNA.dll"]),
        ("The Witcher 3", "bin/x64/witcher3.exe", &["content/content0/blob.bundle", "bin/config/a.xml"]),
        ("Fallout New Vegas", "FalloutNV.exe", &["FalloutNVLauncher.exe", "Data/a.esm"]),
        ("DOOM 2016", "DOOMx64.exe", &["DOOMx64vk.exe", "base/a.resources"]),
        ("Summer Games", "summergames.exe", &["a.dat"]),
        ("California Games", "CALGAMES.EXE", &["A.DAT"]),
        ("Among Us", "Among Us.exe", &["Among Us_Data/a", "UnityCrashHandler32.exe"]),
        ("Undertale", "UNDERTALE.exe", &["data.win", "options.ini"]),
        ("Portal", "hl2.exe", &["portal/gameinfo.txt", "bin/engine.dll", "hl2/a.vpk"]),
        ("My Visual Novel-1.0-pc", "MyVisualNovel.exe", &["game/script.rpa", "lib/py3-windows-x86_64/python.exe", "lib/py3-windows-x86_64/pythonw.exe", "renpy/a.py"]),
        ("SomeUnreal", "SomeUnreal.exe", &["SomeUnreal/Binaries/Win64/SomeUnreal-Win64-Shipping.exe", "Engine/Binaries/ThirdParty/a.dll", "Engine/Extras/Redist/en-us/UE4PrereqSetup_x64.exe", "SomeUnreal/Content/Paks/a.pak"]),
        ("RPG Maker Thing", "Game.exe", &["Game.ini", "Audio/BGM/a.ogg", "Data/Map001.rvdata2", "notification_helper.exe"]),
        ("NWjs Thing", "Game.exe", &["nw.dll", "www/index.html", "www/js/rpg_core.js", "locales/en.pak", "notification_helper.exe", "credits.html"]),
        ("Commander Keen 4", "KEEN4E.EXE", &["GAMEMAPS.CK4", "README.TXT"]),
        ("Monkey Island", "MONKEY.EXE", &["000.LFL"]),
        ("Quake", "glquake.exe", &["quake.exe", "winquake.exe", "id1/pak0.pak", "qwcl.exe"]),
        ("Diablo II", "Diablo II.exe", &["Game.exe", "D2VidTst.exe", "BNUpdate.exe", "d2data.mpq"]),
        ("Age of Empires II", "empires2.exe", &["age2_x1/age2_x1.exe", "data/a.drs", "EBUEula.dll"]),
    ];
    for (dir, exe, more) in all {
        let mut said = Vec::new();
        for how in ["copied", "unpacked", "put"] {
            let at = if how == "put" { "Games/Pogue/Windows" } else { "disk" };
            let _ = std::fs::remove_dir_all(h.p(at));
            let files: Vec<String> = std::iter::once(*exe).chain(more.iter().copied()).map(|f| format!("{dir}/{f}")).collect();
            match how {
                "copied" | "put" => files.iter().for_each(|f| drop(h.file(&format!("{at}/{f}")))),
                _ => h.unpack("disk/x.zip", &files.iter().map(String::as_str).collect::<Vec<_>>()),
            }
            let _ = std::fs::remove_dir_all(h.p(".local/share/pogue/windows"));
            h.win("it", dir, "Windows", &format!("{at}/{dir}/{exe}"), "p", json!({}));
            let o = h.command("win:it", &["--go", "files"]).output().unwrap();
            said.push(format!("{how}: {}", if o.status.success() && !h.there(&format!("{at}/{dir}")) { "goes".into() } else { text(&o).lines().last().unwrap_or_default().to_string() }));
        }
        // (nothing says that all of it is one game's: programs that are called like nothing else there)
        let unclear = ["Quake", "Age of Empires II"].contains(dir);
        assert!((said[1] == "unpacked: goes") != unclear && (said[2] == "put: goes") != (unclear || dir.starts_with("My Visual")), "{dir}: {said:?}");
    }
}

/// Where the lists can't be written, games are unpacked as ever; and nothing of them is taken on a guess.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn lists_that_cant_be_written() {
    let h = Home::new("n-nolists");
    h.prefix("p");
    std::fs::write(h.file(".local/share/pogue/put-there"), "in the way").unwrap();
    h.unpack("disk/k.zip", &["Kites/run.exe", "Kites/a.pak"]);
    assert!(h.there("disk/Kites/a.pak"));
    h.win("kites", "Kites", "Windows", "disk/Kites/run.exe", "p", json!({}));
    h.cant("win:kites", &["files"]);
    assert!(h.there("disk/Kites/a.pak"));
}

/// The folder moved, and something else put in its place; and put back.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_list_and_another_folder() {
    let h = Home::new("n-moved");
    h.prefix("p");
    h.unpack("disk/k.zip", &["Kites/run.exe", "Kites/a.pak"]);
    h.win("kites", "Kites", "Windows", "disk/Kites/run.exe", "p", json!({}));
    std::fs::rename(h.p("disk/Kites"), h.p("disk/away")).unwrap();
    h.file("disk/Kites/run.exe");
    h.file("disk/Kites/a.pak");
    h.cant("win:kites", &["files"]);
    assert!(h.there("disk/Kites/a.pak"));
    std::fs::remove_dir_all(h.p("disk/Kites")).unwrap();
    // (another game is unpacked meanwhile, which tidies the lists)
    h.unpack("disk/b.zip", &["Boats/boats.exe"]);
    std::fs::rename(h.p("disk/away"), h.p("disk/Kites")).unwrap();
    assert!(h.offer("win:kites").contains("files: Choice { go: [Target"));
    // (one that has been away for long is forgotten)
    let of = |ext: &str| std::fs::read_dir(h.p(".local/share/pogue/put-there")).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == ext)).collect::<Vec<_>>();
    h.unpack("disk/e.zip", &["Eels/eels.exe"]);
    assert_eq!((of("json").len(), of("missing").len()), (3, 0));
    std::fs::rename(h.p("disk/Kites"), h.p("disk/away")).unwrap();
    h.unpack("disk/c.zip", &["Carts/carts.exe"]);
    assert_eq!((of("json").len(), of("missing").len()), (4, 1));
    std::fs::File::options().append(true).open(&of("missing")[0]).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(100 * 24 * 3600)).unwrap();
    h.unpack("disk/d.zip", &["Darts/darts.exe"]);
    std::fs::rename(h.p("disk/away"), h.p("disk/Kites")).unwrap();
    assert_eq!((of("json").len(), of("missing").len()), (4, 0));
    h.cant("win:kites", &["files"]);
}

/// Two removals at once, of the same game and of two in one folder.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn two_at_once() {
    for round in 0..15 {
        let h = Home::new(&format!("n-at-once{round}"));
        h.prefix("p");
        h.unpack("disk/k.zip", &["Kites/kites.exe", "Kites/boats.exe", "Kites/a.pak"]);
        h.file("disk/Kites/thesis.pdf");
        h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
        h.win("boats", "Boats", "Windows", "disk/Kites/boats.exe", "p", json!({}));
        let go = |id: &str| h.command(id, &["--go", "files"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let mut all = [go("win:kites"), go("win:boats")];
        all.iter_mut().for_each(|c| { c.wait().unwrap(); });
        assert!(h.there("disk/Kites/a.pak") && h.is_in_library("kites") && h.is_in_library("boats"));
        std::fs::remove_file(h.p(".local/share/pogue/windows/boats.json")).unwrap();
        let mut all = [go("win:kites"), go("win:kites")];
        all.iter_mut().for_each(|c| { c.wait().unwrap(); });
        assert!(h.there("disk/Kites/thesis.pdf"));
        let n = h.trash().len();
        assert!(h.there("disk/Kites/a.pak") == (n == 0), "{n}");
    }
}

/// What a game writes beside itself while it is played, with names of its own: it stays, and the window names it.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn what_a_game_writes() {
    let h = Home::new("n-writes");
    h.prefix("p");
    h.unpack("disk/k.zip", &["Kites/kites.exe", "Kites/a.pak"]);
    for f in ["settings.json", "highscores.dat", "player.db", "slot1.bin", "crash.txt", "updates/patch2.pak", "shadercache/a.bin"] {
        h.file(&format!("disk/Kites/{f}"));
    }
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    let said = h.pogue(&["--test-remove-game", "win:kites"]);
    assert!(text(&said).contains("highscores.dat"));
    h.remove("win:kites", &["files"]);
    assert!(!h.there("disk/Kites/kites.exe") && !h.there("disk/Kites/a.pak") && h.there("disk/Kites/highscores.dat") && h.there("disk/Kites/updates/patch2.pak"));
}

/// The size in the box is what goes, not what stays too.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn the_size_that_is_said() {
    let h = Home::new("n-size");
    h.prefix("p");
    h.unpack("disk/k.zip", &["Kites/kites.exe", "Kites/a.pak"]);
    std::fs::write(h.p("disk/Kites/holiday.mp4"), vec![1u8; 50 << 20]).unwrap();
    h.win("kites", "Kites", "Windows", "disk/Kites/kites.exe", "p", json!({}));
    let o = h.offer("win:kites");
    let size: u64 = o.split("size: ").nth(1).unwrap().split(',').next().unwrap().parse().unwrap();
    assert!(size < 1 << 20, "says {size} bytes go, of which {} stay", 50 << 20);
}

/// Games received from another Pogue, in a shared prefix and with one of their own: sent, received, removed with everything.
#[test]
fn received_and_removed() {
    for (name, whole) in [("shared", false), ("own", true)] {
        let from = Home::new(&format!("n-send-{name}"));
        let prefix = if whole { "Games/Pogue/Kites" } else { ".local/share/pogue/prefixes/default" };
        kites(&from, prefix, whole);
        for f in ["user.reg", "system.reg"] { std::fs::write(from.p(prefix).join(f), "WINE REGISTRY Version 2\n").unwrap(); }
        let bundle = from.p("k.pogue");
        let mut args = vec!["--bundle"];
        if whole { args.push("--for-stations"); }
        args.extend([bundle.to_str().unwrap(), "win:kites"]);
        let o = from.pogue(&args);
        assert!(o.status.success(), "{}", text(&o));
        let h = Home::new(&format!("n-get-{name}"));
        h.prefix(".local/share/pogue/prefixes/default");
        let o = h.pogue(&["--test-unbundle", bundle.to_str().unwrap()]);
        assert!(o.status.success(), "{}", text(&o));
        let g: Value = serde_json::from_slice(&std::fs::read(h.p(".local/share/pogue/windows/kites.json")).unwrap()).unwrap();
        let exe = PathBuf::from(g["exe"].as_str().unwrap());
        assert!(exe.is_file(), "{g}");
        h.remove("win:kites", &["files"]);
        assert!(!exe.exists());
    }
}

/// What lies where only games are put goes when it isn't clear whose all of it is, and the window names that; but not what has
/// more games in it, nor what isn't right there.
#[test]
fn put_where_games_are_put() {
    let h = Home::new("put");
    h.prefix("p");
    let set = |d: &str| h.win("it", "Evening", "Windows", &format!("{d}/run.exe"), "p", json!({}));
    for d in ["Games/Pogue/Windows/Evening", "Games/Pogue/DOS/California Games", "Games/Pogue/windows 3.x/x1", "Games/Pogue/DOS/1942"] {
        for f in ["run.exe", "a.dat", "thesis.pdf"] {
            h.file(&format!("{d}/{f}"));
        }
        set(d);
        let named = h.named("win:it");
        assert!(["a.dat", "thesis.pdf"].iter().all(|f| named.iter().any(|p| p.ends_with(f))), "{d}: {named:?}");
        h.remove("win:it", &["files"]);
        assert!(!h.there(d) && h.trash().iter().any(|t| t.1 == h.p(d)), "{d}");
    }
    for (d, more) in [("Games/Pogue/Windows/Evening", "Kites/kites.exe"), ("Games/Pogue/Windows/Evening", "kites.exe"), ("Games/Pogue/Windows/Evening", "kites.iso"), ("Games/Pogue/Windows/Evening", ".git/config"),
        ("Games/Pogue/Windows/Old Games", "a.dat"), ("Games/Pogue/Windows/Documents", "a.dat"), ("Games/Pogue/Windows/Wii", "a.dat"), ("Games/Pogue/Evening", "a.dat"), ("Games/Windows/Evening", "a.dat"),
        ("Games/Pogue/Windows/Maker/Evening", "a.dat"), ("Games/Pogue/Windows", "a.dat")] {
        let _ = std::fs::remove_dir_all(h.p("Games"));
        h.file(&format!("{d}/run.exe"));
        h.file(&format!("{d}/{more}"));
        set(d);
        h.cant("win:it", &["files"]);
        assert!(h.there(&format!("{d}/{more}")), "{d}/{more}");
    }
    // (nor one with another game of the library)
    let _ = std::fs::remove_dir_all(h.p("Games"));
    for f in ["run.exe", "a.dat"] {
        h.file(&format!("Games/Pogue/Windows/Evening/{f}"));
    }
    set("Games/Pogue/Windows/Evening");
    h.win("other", "Other", "Windows", "Games/Pogue/Windows/Evening/a.dat", "p", json!({}));
    assert!(h.cant("win:it", &["files"]).contains("Other uses this too"));
}

/// Every file and link below this home, but for what is Pogue's and the Trash's.
fn all_there(h: &Home) -> std::collections::BTreeSet<PathBuf> {
    let (mut out, mut todo) = (std::collections::BTreeSet::new(), vec![h.0.clone()]);
    while let Some(d) = todo.pop() {
        for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            if p == h.p(".local/share/Trash") || p == h.p(".local/share/pogue") || p == h.p(".config/pogue") { continue; }
            if p.symlink_metadata().unwrap().is_dir() { todo.push(p) } else { out.insert(p); }
        }
    }
    out
}

/// Remove the game with its files: what went without being named, but for the program itself.
fn what_goes(h: &Home, id: &str, exe: &Path) -> Vec<PathBuf> {
    let before = all_there(h);
    let named: Vec<PathBuf> = h.named(id).iter().map(|p| p.canonicalize().unwrap_or(p.clone())).collect();
    let real: std::collections::BTreeMap<PathBuf, PathBuf> = before.iter().map(|p| (p.clone(), p.parent().unwrap().canonicalize().unwrap().join(p.file_name().unwrap()))).collect();
    let exe = exe.canonicalize().unwrap();
    let raw: Vec<PathBuf> = h.named(id);
    let o_before = h.command(id, &[]).output().unwrap();
    h.command(id, &["--go", "files"]).output().unwrap();
    let now = all_there(h);
    // (the folder itself may be a link: the window says that only that goes)
    let itself = |p: &Path| p.is_symlink() || text(&o_before).contains(&format!("path: {:?}", p)) && text(&o_before).contains("link: true");
    let went: Vec<PathBuf> = before.difference(&now).filter(|p| real[*p] != exe && !itself(p)).cloned().collect();
    went.into_iter().filter(|p| !named.contains(&real[p]) && !raw.contains(&real[p])).collect()
}

/// Folders in the kind folders, with the player's things in them in every way: nothing goes unnamed, and nothing outside goes.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn folders_among_the_games() {
    let mut bad = Vec::new();
    type Set = fn(&Home);
    let cases: &[(&str, &str, Set)] = &[
        ("plain", "Games/Pogue/Windows/Stuffed", |h| { for f in ["letter.odt", "a/b/c/tax.csv", "saves/x", "data/me.jpg", "noext"] { h.file(&format!("Games/Pogue/Windows/Stuffed/{f}")); } }),
        ("links", "Games/Pogue/Windows/Linked", |h| { h.file("Photos/me.jpg"); symlink(h.p("Photos"), h.p("Games/Pogue/Windows/Linked/photos")).unwrap(); symlink(h.p("Photos/me.jpg"), h.p("Games/Pogue/Windows/Linked/me.jpg")).unwrap(); std::fs::hard_link(h.p("Photos/me.jpg"), h.p("Games/Pogue/Windows/Linked/hard.jpg")).unwrap(); }),
        ("kind is a link", "Games/Pogue/DOS/Sorted", |h| { h.file("big/things/Sorted/letter.odt"); std::fs::rename(h.p("Games/Pogue/DOS/Sorted/run.exe"), h.p("big/things/Sorted/run.exe")).unwrap(); std::fs::remove_dir_all(h.p("Games/Pogue/DOS")).unwrap(); symlink(h.p("big/things"), h.p("Games/Pogue/DOS")).unwrap(); }),
        ("kind leads to Documents", "Games/Pogue/DOS/Taxes", |h| { h.file("Documents/Taxes/2025.csv"); std::fs::rename(h.p("Games/Pogue/DOS/Taxes/run.exe"), h.p("Documents/Taxes/run.exe")).unwrap(); std::fs::remove_dir_all(h.p("Games/Pogue/DOS")).unwrap(); symlink(h.p("Documents"), h.p("Games/Pogue/DOS")).unwrap(); }),
        ("games folder is a link", "Games/Pogue/Windows/Mine", |h| { h.file("Games/Pogue/Windows/Mine/letter.odt"); std::fs::rename(h.p("Games/Pogue"), h.p("elsewhere")).unwrap(); symlink(h.p("elsewhere"), h.p("Games/Pogue")).unwrap(); }),
        ("the folder is a link", "Games/Pogue/Windows/Away", |h| { h.file("Work/letter.odt"); std::fs::rename(h.p("Games/Pogue/Windows/Away/run.exe"), h.p("Work/run.exe")).unwrap(); std::fs::remove_dir(h.p("Games/Pogue/Windows/Away")).unwrap(); symlink(h.p("Work"), h.p("Games/Pogue/Windows/Away")).unwrap(); }),
        ("Documents chosen", "Documents/Windows/Letters", |h| { h.settings(json!({ "games_folder": h.p("Documents") })); for f in ["a.docx", "2024/b.docx", "backup.zip"] { h.file(&format!("Documents/Windows/Letters/{f}")); } }),
        ("Games chosen", "Games/Linux/Evening", |h| { h.settings(json!({ "games_folder": h.p("Games") })); h.file("Games/Linux/Evening/mine.txt"); }),
        ("a folder from before", "old/Windows/Evening", |h| { h.settings(json!({ "games_folders_before": [h.p("old")] })); h.file("old/Windows/Evening/mine.txt"); }),
        ("two games", "Games/Pogue/Windows/Both", |h| { h.file("Games/Pogue/Windows/Both/chess.exe"); h.file("Games/Pogue/Windows/Both/chess.sav"); }),
        ("games in folders", "Games/Pogue/Windows/Many", |h| { h.file("Games/Pogue/Windows/Many/Chess/chess.exe"); }),
        ("games in usual folders", "Games/Pogue/Windows/Usual", |h| { for f in ["bin/chess.exe", "data/boats.exe", "game/play.sh"] { h.file(&format!("Games/Pogue/Windows/Usual/{f}")); } }),
        ("Linux games", "Games/Pogue/Linux/Several", |h| { for f in ["chess", "boats", "boats.swf", "a.love"] { h.file(&format!("Games/Pogue/Linux/Several/{f}")); } }),
        ("a repository", "Games/Pogue/Windows/Project", |h| { h.file("Games/Pogue/Windows/Project/.git/config"); h.file("Games/Pogue/Windows/Project/main.c"); }),
        ("a prefix in it", "Games/Pogue/Windows/Bottle", |h| { h.file("Games/Pogue/Windows/Bottle/x/drive_c/a"); h.file("Games/Pogue/Windows/Bottle/x/system.reg"); }),
        ("discs", "Games/Pogue/DOS/Discs", |h| { h.file("Games/Pogue/DOS/Discs/Boats.iso"); }),
        ("Heroic", "Games/Pogue/Windows/Shared", |h| { h.file("Games/Pogue/Windows/Shared/a.pak"); std::fs::write(h.file(".config/heroic/gog_store/installed.json"), json!({ "installed": [{ "install_path": h.p("Games/Pogue/Windows/Shared"), "appName": "1" }] }).to_string()).unwrap(); }),
        ("Heroic, below", "Games/Pogue/Windows/Shared2", |h| { h.file("Games/Pogue/Windows/Shared2/sub/a.pak"); std::fs::write(h.file(".config/heroic/sideload_apps/library.json"), json!({ "games": [{ "title": "B", "install": { "executable": h.p("Games/Pogue/Windows/Shared2/sub/a.pak") } }] }).to_string()).unwrap(); }),
        ("Lutris", "Games/Pogue/Windows/Shared3", |h| { h.file("Games/Pogue/Windows/Shared3/a.pak"); std::fs::write(h.file(".config/lutris/games/b.yml"), format!("name: B\ngame:\n  exe: {}\n", h.p("Games/Pogue/Windows/Shared3/run.exe").display())).unwrap(); }),
        ("a library folder", "Games/Pogue/Windows/Watched", |h| { h.settings(json!({ "library_folders": [h.p("Games/Pogue/Windows/Watched")] })); h.file("Games/Pogue/Windows/Watched/a.pak"); }),
        ("a library folder below", "Games/Pogue/Windows/Watched2", |h| { std::fs::create_dir_all(h.p("Games/Pogue/Windows/Watched2/sub")).unwrap(); h.settings(json!({ "library_folders": [h.p("Games/Pogue/Windows/Watched2/sub")] })); h.file("Games/Pogue/Windows/Watched2/a.pak"); }),
        ("called like the program", "Games/Pogue/Windows/Run", |h| { for f in ["run.dat", "run.ini", "run.sh", "run.cfg", "RUN.pak"] { h.file(&format!("Games/Pogue/Windows/Run/{f}")); } }),
        ("Old Games", "Games/Pogue/DOS/Old Games", |h| { h.file("Games/Pogue/DOS/Old Games/a.dat"); }),
        ("a kind in a kind", "Games/Pogue/Windows/DOS", |h| { h.file("Games/Pogue/Windows/DOS/a.dat"); }),
        ("deeper", "Games/Pogue/Windows/Deep/Inner", |h| { h.file("Games/Pogue/Windows/Deep/letter.odt"); h.file("Games/Pogue/Windows/Deep/Inner/a.dat"); }),
        ("deeper, usual", "Games/Pogue/Windows/Deep2/bin", |h| { h.file("Games/Pogue/Windows/Deep2/letter.odt"); h.file("Games/Pogue/Windows/Deep2/bin/a.dat"); }),
    ];
    for (i, (what, dir, set)) in cases.iter().enumerate() {
        let h = Home::new(&format!("n5-put{i}"));
        h.prefix("p");
        let exe = h.file(&format!("{dir}/run.exe"));
        h.win("it", "It", "Windows", &format!("{dir}/run.exe"), "p", json!({}));
        set(&h);
        let real = exe.canonicalize().unwrap();
        let unnamed = what_goes(&h, "win:it", &real);
        if !unnamed.is_empty() && *what != "called like the program" { bad.push((*what, unnamed)); }
        assert!(!h.p("Photos").exists() || h.there("Photos/me.jpg"));
    }
    assert!(bad.is_empty(), "went unnamed: {bad:#?}");
}

/// Another drive mounted in such a folder, or such a folder that is one.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_mount_in_a_folder_among_the_games() {
    for (n, at) in ["Games/Pogue/Windows/Kept/more", "Games/Pogue/Windows/Kept", "Games/Pogue/Windows"].into_iter().enumerate() {
        let h = Home::new(&format!("n5-mount{n}"));
        h.prefix("p");
        h.file("Games/Pogue/Windows/Kept/run.exe");
        h.file("Games/Pogue/Windows/Kept/a.dat");
        std::fs::create_dir_all(h.p(at)).unwrap();
        h.win("it", "It", "Windows", "Games/Pogue/Windows/Kept/run.exe", "p", json!({}));
        let Some(_) = h.mounted(&format!("mkdir -p '{at}'; mount -t tmpfs none '{at}'; mkdir -p Games/Pogue/Windows/Kept; echo x > '{at}/mine'; echo x > Games/Pogue/Windows/Kept/run.exe"), "win:it", &["files"],
            &format!("ls -A '{at}' > after")) else { return };
        assert!(std::fs::read_to_string(h.p("after")).unwrap().contains("mine"));
    }
}

/// The folder was away for a day only, but nothing was installed for long before: its list is still there.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_list_after_a_quiet_time() {
    let h = Home::new("n5-quiet");
    h.prefix("p");
    h.unpack("disk/k.zip", &["Kites/run.exe", "Kites/a.pak"]);
    let list = std::fs::read_dir(h.p(".local/share/pogue/put-there")).unwrap().next().unwrap().unwrap().path();
    std::fs::File::options().append(true).open(&list).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(100 * 24 * 3600)).unwrap();
    std::fs::rename(h.p("disk/Kites"), h.p("disk/away")).unwrap();
    h.unpack("disk/b.zip", &["Boats/boats.exe"]);
    assert!(list.exists(), "forgotten, though its folder was away for a day");
}

/// The top of a drive is the folder of games: a folder in one of its kinds goes to that drive's Trash, with its things named.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn a_drive_as_the_folder_of_games() {
    let h = Home::new("n5-drive");
    h.prefix("p");
    std::fs::create_dir_all(h.p("drive")).unwrap();
    h.settings(json!({ "games_folder": h.p("drive") }));
    h.win("it", "It", "Windows", "drive/Windows/Evening/run.exe", "p", json!({}));
    let set = "mount -t tmpfs none drive; mkdir -p drive/Windows/Evening drive/Windows/Boats; for f in Evening/run.exe Evening/letter.odt Boats/boats.exe; do echo x > drive/Windows/$f; done";
    let Some(o) = h.mounted(set, "win:it", &["files"], "find drive > after") else { return };
    let (said, after) = (text(&o), std::fs::read_to_string(h.p("after")).unwrap());
    assert!(said.contains("Evening/letter.odt\""), "{said}");
    assert!(after.contains("drive/Windows/Boats/boats.exe") && after.contains(".Trash-0/files/Evening/letter.odt") && !after.contains("drive/Windows/Evening"), "{said}{after}");
}

/// (updates and extra content that are kept in their game's folder)
#[test]
fn updates_in_the_games_folder() {
    for (ticked, stays) in [(&["files"][..], true), (&["files", "extras"][..], false)] {
        let h = Home::new(if stays { "updates-kept" } else { "updates-gone" });
        let game = h.file("Games/Pogue/Xbox 360/Kites/default.xex");
        let update = h.file("Games/Pogue/Xbox 360/Kites/Updates/TU_1");
        h.console("xbox360", &[("4d530001", json!({ "path": game, "name": "Kites", "title_id": "4D530001" }))]);
        std::fs::write(h.file(".local/share/pogue/xbox360/extras.json"), json!([{ "path": update, "kind": "update", "title_id": "4D530001", "name": "TU 1" }]).to_string()).unwrap();
        let said = h.offer("xbox360:4d530001");
        assert!(said.contains("TU_1"), "{said}");
        h.remove("xbox360:4d530001", ticked);
        assert!(!game.exists(), "{said}");
        assert_eq!(update.exists(), stays, "{said}");
    }
}
