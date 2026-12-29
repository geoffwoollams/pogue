//! Games removed with their files, their saves, both or neither, through Pogue's own command: each test in a home of its own in
//! the temporary folder, with small scripts in place of Wine.
use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::{symlink, PermissionsExt};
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
        c.args(["--test-remove-game", id]).args(args).env_clear().env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("USER", "kim")
            .env("LANG", "C").env("WINE_UWP_DIR", self.p("wine")).stdin(Stdio::null());
        c
    }
    /// What the window offers.
    fn offer(&self, id: &str) -> String {
        let o = self.command(id, &[]).output().unwrap();
        assert!(o.status.success(), "{}", text(&o));
        text(&o)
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

/// On another drive: a game's folder there goes, the drive's top never.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn another_drive() {
    let h = Home::new("drive");
    h.prefix("p");
    let drive = PathBuf::from("/dev/shm");
    if !drive.is_dir() {
        return;
    }
    let dir = drive.join(format!("pogue-removal-{}", std::process::id()));
    file(dir.join("kites.exe"));
    let game = |exe: &Path| h.win("kites", "Kites", "Windows", exe.to_str().unwrap(), "p", json!({}));
    game(&drive.join("kites.exe"));
    let said = h.offer("win:kites");
    game(&dir.join("kites.exe"));
    h.remove("win:kites", &["files"]);
    assert!(said.contains("why: Some(General)") && !dir.exists() && drive.is_dir(), "{said}");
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
    let c = h.command("win:kites", &["--go", "files"]);
    let mut run = Command::new("unshare");
    run.args(["-rm", "sh", "-c", "mount --bind \"$HOME/disk\" \"$HOME/again\" || exit 77; exec \"$@\"", "sh"]).arg(c.get_program()).args(c.get_args()).env_clear()
        .envs(c.get_envs().filter_map(|(k, v)| Some((k, v?)))).stdin(Stdio::null());
    // (not every computer lets a test mount something)
    let Ok(o) = run.output() else { return };
    if o.status.code() == Some(77) || text(&o).contains("unshare") {
        return;
    }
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
    c.args(["--run", "win:kites", "--from-gui"]).env_clear().env("PATH", std::env::var("PATH").unwrap()).env("HOME", &h.0).env("USER", "kim").env("LANG", "C").env("WINE_UWP_DIR", h.p("wine"))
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
    assert!(h.offer("Boats").contains("files: Choice { go: [], why: None, hidden: true }"));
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
        assert!(said.contains("files: Choice { go: [], why: Some(General)"), "{what}: {said}");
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
    use std::os::unix::fs::MetadataExt;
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
    let o = c.args(["--run", "win:kites", "--from-gui"]).env_clear().env("PATH", std::env::var("PATH").unwrap()).env("HOME", &h.0).env("USER", "kim").env("LANG", "C")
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
    closed(save.parent().unwrap(), 0o555);
    let said = h.cant("psp:kites", &["files", "saves"]);
    closed(save.parent().unwrap(), 0o755);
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
