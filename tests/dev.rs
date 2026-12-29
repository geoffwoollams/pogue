//! PogueDev beside a regular Pogue, whose files are made up here, in a home of the test's own: nothing of the regular one's may
//! change, whatever PogueDev does. All of it is looked at before and after: names, contents, sizes, rights and dates.
#![cfg(feature = "dev")]
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// A program for Windows.
fn exe() -> Vec<u8> {
    let mut b = vec![0u8; 0x400];
    b[..2].copy_from_slice(b"MZ");
    (b[0x18], b[0x3c]) = (0x40, 0x80);
    b[0x80..0x82].copy_from_slice(b"PE");
    b[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
    b[0x94] = 0xf0;
    b[0x98..0x9a].copy_from_slice(&0x20bu16.to_le_bytes());
    b
}

const PS1: &[u8] = include_bytes!("../src/testdata/psx.chd");
const RUNNER: &str = r#"#!/bin/bash
case "$1" in
  info) f=$2; [ -d "$f" ] && f=$(ls "$f"/*.chd); printf '[{"path":"%s","name":"Lakes","id":"SLES-00001"}]' "$f" ;;
  *) echo '[]' ;;
esac
"#;

/// Every file, link and folder: what it is, and when anything of it last changed.
type Seen = BTreeMap<PathBuf, String>;

impl Home {
    /// `regular`: with a Pogue that has been played with.
    fn new(name: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-dev-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        std::fs::create_dir_all(h.p("run")).unwrap();
        std::fs::set_permissions(h.p("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        // the regular one, with a wine-pogue of scripts and a game that has saves
        for f in ["bin/wine", "bin/wineserver", "share/wine/uwp/uwptool.py", "share/wine/wine.inf", "lib/wine/x86_64-windows/ntdll.dll", "lib/wine/i386-windows/ntdll.dll"] {
            for to in ["wine", ".local/share/pogue/runners/wine-pogue"] {
                h.program(&format!("{to}/{f}"), if f.starts_with("bin") { "#!/bin/sh\n" } else { "" });
            }
        }
        h.put(".local/share/pogue/runners/wine-pogue/INSTALLED_TAG", b"12.0-pogue1");
        let prefix = ".local/share/pogue/prefixes/apps/kites";
        h.put(&format!("{prefix}/system.reg"), b"WINE REGISTRY Version 2\n");
        h.put(&format!("{prefix}/drive_c/windows/system32/a.dll"), b"");
        h.put(&format!("{prefix}/drive_c/users/kim/Documents/Kites/1.sav"), b"level 7");
        h.put("Games/Pogue/Windows/Kites/kites.exe", &exe());
        h.put("Games/Pogue/Windows/Kites/data/sky.txt", b"blue");
        let g = json!({ "id": "kites", "title": "Kites", "exe": h.p("Games/Pogue/Windows/Kites/kites.exe"), "prefix": h.p(prefix), "created_prefix": true });
        h.put(".local/share/pogue/windows/kites.json", g.to_string().as_bytes());
        h.put(".local/share/pogue/play/win:kites.json", br#"{"sessions":3,"seconds":100}"#);
        h.program(".local/share/pogue/psx/runtime/psx-pogue", RUNNER);
        h.put(".local/share/pogue/psx/data/cards/1.mcr", b"a card");
        h.put(".local/share/pogue/installed", b"x");
        h.program(".local/share/pogue/bin/pogue", "#!/bin/sh\necho pogue 0.0.1\n");
        h.put(".local/share/wine-pogue/frameworks/x", b"x");
        h.put(".local/share/waydroid-pogue/data/app", b"x");
        h.put(".config/pogue/settings.json", json!({ "gamertag": "Kim", "wine_default": true, "library_folders": [h.p("disk/ROMs")] }).to_string().as_bytes());
        h.put(".cache/pogue/known.json", b"{}");
        h.put(".cache/wine-pogue/x", b"x");
        h.put("disk/ROMs/PlayStation/Lakes.chd", PS1);
        // what the desktop and other programs have
        h.put(".local/share/applications/pogue.desktop", b"[Desktop Entry]\nExec=pogue\n");
        h.put(".local/share/applications/pogue-win-kites.desktop", b"[Desktop Entry]\nExec=pogue --run win:kites\n");
        h.put(".local/share/icons/hicolor/256x256/apps/pogue.png", b"x");
        h.put(".local/share/mime/packages/pogue.xml", b"x");
        h.put(".config/mimeapps.list", b"[Default Applications]\nx-scheme-handler/pogue=pogue.desktop\n");
        h.put(".config/autostart/pogue.desktop", b"x");
        h.put(".config/user-dirs.dirs", b"XDG_DESKTOP_DIR=\"$HOME/Desktop\"\n");
        h.put(".steam/steam/userdata/1/config/shortcuts.vdf", b"\0shortcuts\0\x08\x08");
        h.put(".local/share/Steam/userdata/1/config/shortcuts.vdf", b"\0shortcuts\0\x08\x08");
        h.put(".wine/system.reg", b"WINE REGISTRY Version 2\n");
        h.put("Desktop/Kites.desktop", b"x");
        h.put("Documents/letter", b"x");
        // and folders with games to test with
        h.put("tests/Windows/Boats/boats.exe", &exe());
        h.put("tests/Windows/Boats/boats.ini", b"new");
        h.put("tests/PlayStation/Lakes.chd", PS1);
        h
    }
    fn p(&self, p: &str) -> PathBuf {
        self.0.join(p)
    }
    fn own(&self, p: &str) -> PathBuf {
        self.0.join(".local/share/pogue-dev").join(p)
    }
    fn put(&self, p: &str, what: &[u8]) -> PathBuf {
        let p = self.p(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, what).unwrap();
        p
    }
    fn program(&self, p: &str, what: &str) {
        std::fs::set_permissions(self.put(p, what.as_bytes()), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("USER", "kim").env("LANG", "C")
            .env("XDG_RUNTIME_DIR", self.p("run")).env("POGUE_NO_FOCUS", "1").stdin(Stdio::null());
        // set for the regular one's programs by somebody: not to be followed
        for var in ["UWP_PREFIX", "WINEPREFIX"] {
            c.env(var, self.p(".local/share/pogue/prefixes/apps/kites"));
        }
        for (var, dir) in [("UWP_DATA_DIR", ".local/share/wine-pogue"), ("WAYDROID_POGUE_HOME", ".local/share/waydroid-pogue"), ("PSX_POGUE_DATA", ".local/share/pogue/psx/data")] {
            c.env(var, self.p(dir));
        }
        c
    }
    fn dev(&self, args: &[&str]) -> Result<String, String> {
        let o = self.command(&[&["--dev"], args].concat()).env("WINE_UWP_DIR", self.p("wine")).output().unwrap();
        if o.status.success() { Ok(text(&o).trim().to_string()) } else { Err(text(&o).trim().to_string()) }
    }

    /// All but PogueDev's own.
    fn seen(&self) -> Seen {
        fn go(at: &Path, home: &Path, out: &mut Seen) {
            let own = [".local/share/pogue-dev", ".config/pogue-dev", ".cache/pogue-dev", "Games/PogueDev", "run", ".local/share/applications/pogue-dev.desktop", ".local/share/icons/hicolor/256x256/apps/pogue-dev.png"];
            // (folders that the two of them have something in)
            let shared = ["", ".local", ".local/share", ".config", ".cache", "Games", ".local/share/applications", ".local/share/icons/hicolor/256x256/apps"];
            let rel = at.strip_prefix(home).unwrap().to_path_buf();
            if own.iter().any(|o| rel == Path::new(o)) {
                return;
            }
            let m = at.symlink_metadata().unwrap();
            let when = if shared.iter().any(|s| rel == Path::new(s)) { String::new() } else { format!("{}.{} {}.{}", m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()) };
            let what = if m.is_file() { format!("{:?}", std::fs::read(at).unwrap()) } else { format!("{:?}", std::fs::read_link(at).ok()) };
            out.insert(rel, format!("{:o} {when} {what}", m.mode()));
            if m.is_dir() {
                for e in std::fs::read_dir(at).unwrap().flatten() {
                    go(&e.path(), home, out);
                }
            }
        }
        let mut out = Seen::new();
        go(&self.0, &self.0, &mut out);
        out
    }

    fn same(&self, before: &Seen, after: &str) {
        let now = self.seen();
        for (p, was) in before {
            assert_eq!(now.get(p), Some(was), "{} changed: {after}", p.display());
        }
        let new: Vec<_> = now.keys().filter(|p| !before.contains_key(*p)).collect();
        assert!(new.is_empty(), "{new:?} came: {after}");
    }

    /// PogueDev's own games of a kind.
    fn games(&self, kind: &str) -> Vec<Value> {
        std::fs::read_dir(self.own("pogue").join(kind)).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .map(|e| serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap()).collect()
    }
}

/// The window's start, on a display of the test's own.
fn window(h: &Home, more: &[(&str, &str)]) -> bool {
    use std::io::BufRead;
    let Ok(mut x) = Command::new("Xvfb").args(["-displayfd", "1", "-screen", "0", "1280x800x24", "-nolisten", "tcp"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
        eprintln!("no Xvfb here: the window wasn't tested");
        return false;
    };
    let mut n = String::new();
    std::io::BufReader::new(x.stdout.take().unwrap()).read_line(&mut n).unwrap();
    let mut c = h.command(&[]);
    c.env("DISPLAY", format!(":{}", n.trim())).env("WINE_UWP_DIR", h.p("wine")).env("LIBGL_ALWAYS_SOFTWARE", "1").env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
        .env("https_proxy", "http://127.0.0.1:9").env("http_proxy", "http://127.0.0.1:9").envs(more.iter().copied()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut p = c.spawn().unwrap();
    let socket = h.p("run/pogue-dev.sock");
    let there = (0..300).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        socket.exists()
    });
    // (it looks through its folders, writes its menu entry, asks for nothing)
    std::thread::sleep(Duration::from_secs(8));
    let alive = p.try_wait().unwrap().is_none();
    let _ = p.kill();
    let _ = p.wait();
    let _ = x.kill();
    let _ = x.wait();
    assert!(there && alive, "it didn't open");
    true
}

#[test]
fn nothing_of_the_regular_ones_changes() {
    let h = Home::new("beside");
    let before = h.seen();
    let said = h.dev(&["paths"]).unwrap();
    let all: Value = serde_json::from_str(&said).unwrap();
    for (name, p) in all["own"].as_object().unwrap() {
        assert!(p.as_str().unwrap().to_lowercase().replace('-', "").contains("poguedev"), "{name}: {p}");
    }
    h.same(&before, "paths");
    h.dev(&["test-games", h.p("tests").to_str().unwrap()]).unwrap();
    // as it is installed, and started twice: the first start and another
    let o = h.command(&["--install-self"]).output().unwrap();
    assert!(o.status.success(), "{}", text(&o));
    let entry = std::fs::read_to_string(h.p(".local/share/applications/pogue-dev.desktop")).unwrap();
    assert!(entry.contains("bin/PogueDev") && !entry.contains("MimeType") && !entry.contains("%U") && h.own("pogue/bin/PogueDev").is_file(), "{entry}");
    h.same(&before, "--install-self");
    if window(&h, &[]) {
        h.same(&before, "the first start");
        let s: Value = serde_json::from_slice(&std::fs::read(h.p(".config/pogue-dev/pogue/settings.json")).unwrap()).unwrap();
        assert_eq!(s["library_folders"], json!([h.p("tests")]));
        window(&h, &[]);
        h.same(&before, "the second start");
    }
    for args in [&["--list-games"][..], &["--known-games"], &["--uninstall-self"]] {
        h.command(args).env("WINE_UWP_DIR", h.p("wine")).output().unwrap();
        h.same(&before, args[0]);
    }
    assert!(!h.p(".local/share/applications/pogue-dev.desktop").exists() && h.p(".local/share/applications/pogue.desktop").exists());
}

#[test]
fn test_games_are_only_read() {
    let h = Home::new("games");
    let before = h.seen();
    h.dev(&["test-games", h.p("tests").to_str().unwrap()]).unwrap();
    h.put(".config/pogue-dev/pogue/settings.json", json!({ "library_folders": [h.p("tests")] }).to_string().as_bytes());
    h.program(".local/share/pogue-dev/pogue/psx/runtime/psx-pogue", RUNNER);
    std::fs::write(h.own("pogue/psx/installed.json"), r#"{"ready":true}"#).unwrap();
    // (the shared prefixes, as they are once set up)
    h.put(".local/share/pogue-dev/pogue/prefixes/default/system.reg", b"WINE REGISTRY Version 2\n");
    h.put(".local/share/pogue-dev/pogue/prefixes/default/drive_c/windows/system32/a.dll", b"");
    let mut open = h.command(&["--test-folders"]).env("WINE_UWP_DIR", h.p("wine")).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let discs = || std::fs::read_to_string(h.own("pogue/psx/games.json")).unwrap_or_default();
    for _ in 0..600 {
        if !h.games("windows").is_empty() && discs().contains("Lakes") {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(open.stdin.take());
    let _ = open.wait();
    let g = h.games("windows");
    // the program is played from a copy, the disc from where it is
    assert_eq!(g.len(), 1, "{g:?}");
    assert_eq!(g[0]["exe"], json!(h.p("Games/PogueDev/Windows/Boats/boats.exe")));
    assert!(discs().contains(h.p("tests/PlayStation/Lakes.chd").to_str().unwrap()), "{}", discs());
    std::fs::write(h.p("Games/PogueDev/Windows/Boats/boats.ini"), "played").unwrap();
    h.same(&before, "the folder with test games was added");
    // what is the regular one's isn't added at all
    let o = h.command(&["--test-psx-add", h.p("Games/Pogue/Windows/Kites").to_str().unwrap()]).output().unwrap();
    h.same(&before, &text(&o));
}

#[test]
fn starting_over_deletes_only_its_own() {
    let h = Home::new("reset");
    h.dev(&["build"]).unwrap();
    h.dev(&["sources", "/nowhere"]).unwrap();
    // links to what is the regular one's and the player's, a hard link, and a folder nothing may be deleted in
    for (from, to) in [(".local/share/pogue", "pogue/windows"), ("Documents", "pogue/prefixes/apps/a/drive_c/users/kim/Documents"), ("", "pogue/prefixes/apps/a/dosdevices/z:"),
                       (".local/share/waydroid-pogue", "waydroid-pogue"), (".local/share/pogue/windows/kites.json", "pogue/kites.json")] {
        std::fs::create_dir_all(h.own(to).parent().unwrap()).unwrap();
        symlink(h.p(from), h.own(to)).unwrap();
    }
    std::fs::hard_link(h.p("Documents/letter"), h.own("pogue/letter")).unwrap();
    symlink(h.p("Games/Pogue"), h.p("Games/PogueDev/Windows")).unwrap();
    symlink(h.p(".cache/pogue"), h.p(".cache/pogue-dev/pogue")).unwrap();
    symlink(h.p(".config/pogue"), h.p(".config/pogue-dev/pogue")).unwrap();
    h.put(".local/share/pogue-dev/pogue/shut/file", b"x");
    h.put(".local/share/pogue-dev/pogue/bin/PogueDev", b"x");
    std::fs::set_permissions(h.own("pogue/shut"), std::fs::Permissions::from_mode(0o500)).unwrap();
    std::fs::remove_file(h.own("pogue/letter")).unwrap(); // (its going changes the date of the other)
    let before = h.seen();
    assert_eq!(h.dev(&["reset"]).unwrap(), "PogueDev is as on its first start");
    h.same(&before, "reset");
    let left = |d: &str| {
        let mut all: Vec<_> = std::fs::read_dir(h.p(d)).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        all.sort();
        all
    };
    assert_eq!(left(".local/share/pogue-dev"), [".pogue-dev", "home", "pogue"]);
    assert_eq!(left(".local/share/pogue-dev/pogue"), ["bin"]);
    assert_eq!(left(".config/pogue-dev"), [".pogue-dev", "dev.json", "user-dirs.dirs"]);
    assert_eq!((left(".cache/pogue-dev"), left("Games/PogueDev")), (vec![".pogue-dev".to_string()], vec![".pogue-dev".to_string()]));

    // folders that aren't surely its own are left alone, and so is everything else then
    let refused = |why: &str| {
        h.put(".local/share/pogue-dev/pogue/x", b"x");
        let before = h.seen();
        let e = h.dev(&["reset"]).unwrap_err();
        assert!(e.contains(why), "{e}");
        h.same(&before, why);
        assert!(h.own("pogue/x").exists());
    };
    std::fs::remove_file(h.p("Games/PogueDev/.pogue-dev")).unwrap();
    h.put("Games/PogueDev/mine", b"x");
    refused("PogueDev didn't make it");
    assert!(h.p("Games/PogueDev/mine").exists());
    std::fs::remove_dir_all(h.p("Games/PogueDev")).unwrap();
    symlink(h.p("Games/Pogue"), h.p("Games/PogueDev")).unwrap();
    refused("it is a link");
    std::fs::remove_file(h.p("Games/PogueDev")).unwrap();
    // the regular one has its games in it
    h.dev(&["build"]).unwrap();
    let mut s: Value = serde_json::from_slice(&std::fs::read(h.p(".config/pogue/settings.json")).unwrap()).unwrap();
    s["games_folder"] = json!(h.p("Games/PogueDev/theirs"));
    h.put(".config/pogue/settings.json", s.to_string().as_bytes());
    h.put("Games/PogueDev/theirs/x", b"x");
    refused("the regular Pogue has");
    s["games_folder"] = Value::Null;
    h.put(".config/pogue/settings.json", s.to_string().as_bytes());
    // something of it is running
    let mut p = Command::new("sleep").arg("60").env("XDG_DATA_HOME", h.p(".local/share/pogue-dev")).spawn().unwrap();
    refused("is still running");
    let _ = p.kill();
    let _ = p.wait();
    h.dev(&["reset"]).unwrap();
    assert!(!h.own("pogue/x").exists());
}

#[test]
fn a_state_is_saved_and_comes_back() {
    let h = Home::new("states");
    h.dev(&["build"]).unwrap();
    h.put(".local/share/pogue-dev/pogue/prefixes/apps/a/save", b"one");
    h.put(".local/share/pogue-dev/pogue/bin/PogueDev", b"old program");
    h.put(".local/share/pogue-dev/waydroid-pogue/apps.json", b"[]");
    h.put(".config/pogue-dev/pogue/settings.json", b"{\"gamertag\":\"One\"}");
    h.put("Games/PogueDev/Windows/Boats/boats.ini", b"one");
    symlink(h.p("Documents"), h.own("pogue/prefixes/apps/a/Documents")).unwrap();
    let before = h.seen();
    h.dev(&["save", "one"]).unwrap();
    for bad in ["", "..", "../x", "/x", ".x", "a/b"] {
        assert!(h.dev(&["save", bad]).is_err() && h.dev(&["restore", bad]).is_err() && h.dev(&["forget", bad]).is_err(), "{bad:?}");
    }
    h.put(".local/share/pogue-dev/pogue/prefixes/apps/a/save", b"two");
    h.put(".local/share/pogue-dev/pogue/prefixes/apps/b/save", b"two");
    h.put(".local/share/pogue-dev/pogue/bin/PogueDev", b"new program");
    h.put(".config/pogue-dev/pogue/settings.json", b"{}");
    std::fs::remove_dir_all(h.p("Games/PogueDev/Windows")).unwrap();
    for again in [false, true] {
        h.dev(&["restore", "one"]).unwrap();
        // (Android's isn't in a state: it stays, until all is started over)
        assert_eq!(h.own("waydroid-pogue/apps.json").exists(), !again);
        let read = |p: PathBuf| std::fs::read_to_string(p).unwrap();
        assert_eq!(read(h.own("pogue/prefixes/apps/a/save")), "one");
        assert!(!h.own("pogue/prefixes/apps/b").exists());
        assert_eq!(std::fs::read_link(h.own("pogue/prefixes/apps/a/Documents")).unwrap(), h.p("Documents"));
        assert_eq!((read(h.own("pogue/bin/PogueDev")), read(h.p("Games/PogueDev/Windows/Boats/boats.ini"))), ("new program".into(), "one".into()));
        assert!(read(h.p(".config/pogue-dev/pogue/settings.json")).contains("One"));
        h.dev(&["reset"]).unwrap();
        assert_eq!(h.dev(&["states"]).unwrap(), "one");
    }
    // a link in the place of a state
    symlink(h.p("Documents"), h.own("states/two")).unwrap();
    assert!(h.dev(&["restore", "two"]).is_err() && h.dev(&["forget", "two"]).is_err());
    h.dev(&["forget", "one"]).unwrap();
    assert_eq!(h.dev(&["states"]).unwrap(), "");
    h.same(&before, "states");
}

#[test]
fn a_game_is_copied_with_its_saves() {
    let h = Home::new("copy");
    // a link out of the game's folder, and one in the saves
    symlink(h.p("Documents"), h.p("Games/Pogue/Windows/Kites/letters")).unwrap();
    h.put(".local/share/pogue-dev/pogue/prefixes/default/system.reg", b"WINE REGISTRY Version 2\n");
    h.put(".local/share/pogue-dev/pogue/prefixes/default/drive_c/windows/system32/a.dll", b"");
    let before = h.seen();
    let list = h.dev(&["copy"]).unwrap();
    assert!(list.contains("win:kites\tKites"), "{list}");
    h.same(&before, "the list");
    let said = h.dev(&["copy", "win:kites"]).unwrap();
    h.same(&before, &said);
    let g = h.games("windows");
    assert_eq!(g.len(), 1, "{said}");
    let (exe, prefix) = (PathBuf::from(g[0]["exe"].as_str().unwrap()), PathBuf::from(g[0]["prefix"].as_str().unwrap()));
    let own = |p: &Path| p.starts_with(h.own("")) || p.starts_with(h.p("Games/PogueDev"));
    assert!(own(&exe) && own(&prefix) && exe.is_file(), "{exe:?} {prefix:?}");
    assert_eq!(std::fs::read(exe.with_file_name("data").join("sky.txt")).unwrap(), b"blue");
    assert_eq!(std::fs::read(prefix.join("drive_c/users/kim/Documents/Kites/1.sav")).unwrap(), b"level 7", "{said}");
    let left = std::fs::read_dir(h.p(".cache/pogue-dev/pogue")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("copy-")).count();
    assert_eq!(left, 0);
    // one that is being played isn't
    assert!(h.dev(&["copy", "win:none"]).unwrap_err().contains("has no game"));
    h.same(&before, "copies");
}

#[test]
fn builds_of_this_computer_are_followed() {
    let h = Home::new("builds");
    // (a program for this computer, as the runners are; what it does isn't asked here)
    let bytes = std::fs::read("/usr/bin/true").unwrap();
    let build = |more: &[u8]| {
        let p = h.put("src/psx-pogue/dist/psx-pogue", &[&bytes, more].concat());
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    build(b"one");
    let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(h.p("src/psx-pogue")).args(["-c", "user.name=x", "-c", "user.email=x@x", "-c", "maintenance.auto=false"]).args(args).output().unwrap().status.success());
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "x", "--date=2020-01-01T00:00:00"]);
    let before = h.seen();
    h.dev(&["sources", h.p("src").to_str().unwrap()]).unwrap();
    assert!(h.dev(&["runners"]).unwrap().contains("psx\tnot installed\t"));
    let set_up = || h.command(&["--test-psx-setup"]).env("https_proxy", "http://127.0.0.1:9").output().unwrap();
    let o = set_up();
    assert!(o.status.success(), "{}", text(&o));
    let there = || std::fs::read(h.own("pogue/psx/runtime/psx-pogue")).unwrap();
    assert!(there().ends_with(b"one"));
    assert!(h.dev(&["runners"]).unwrap().contains("psx\tlocal-"));
    h.same(&before, "a build was put in place");
    build(b"another");
    let before = h.seen();
    assert!(set_up().status.success() && there().ends_with(b"another"));
    // the released one is only had by downloading it
    h.dev(&["runner", "psx", "released"]).unwrap();
    assert!(!set_up().status.success() && there().ends_with(b"another"));
    h.dev(&["runner", "psx", "local"]).unwrap();
    assert!(set_up().status.success() && h.dev(&["runner", "nothing", "local"]).is_err());
    h.same(&before, "builds");
}

#[test]
fn an_update_is_tried_out() {
    let h = Home::new("rehearsal");
    let o = h.command(&["--install-self"]).output().unwrap();
    assert!(o.status.success(), "{}", text(&o));
    let installed = h.own("pogue/bin/PogueDev");
    let dev = |args: &[&str]| {
        let mut c = Command::new(&installed);
        let from = h.command(&[]);
        c.env_clear().envs(from.get_envs().filter_map(|(k, v)| Some((k, v?)))).arg("--dev").args(args);
        c.output().unwrap()
    };
    // a regular Pogue is never put in its place, nor something that only says it is a PogueDev
    h.program("other/pogue", "#!/bin/sh\ntouch \"$HOME/started\"\necho 'PogueDev 99.0.0 (x)'\n");
    let before = h.seen();
    for bad in ["other/pogue", ".local/share/pogue/bin/pogue"] {
        let o = dev(&["rehearse", "0.0.1", h.p(bad).to_str().unwrap()]);
        assert!(!o.status.success() && text(&o).contains("isn't a PogueDev"), "{}", text(&o));
    }
    assert!(!h.p("started").exists());
    let new = env!("CARGO_BIN_EXE_pogue");
    assert!(!dev(&["rehearse", "99.0.0", new]).status.success(), "it isn't older");
    let o = dev(&["rehearse", "0.0.1", new]);
    assert!(o.status.success() && text(&o).contains("PogueDev is 0.0.1"), "{}", text(&o));
    // the window finds it, puts it in place and starts it
    let inode = || installed.metadata().unwrap().ino();
    let (was, choices) = (inode(), || std::fs::read_to_string(h.p(".config/pogue-dev/dev.json")).unwrap());
    assert!(choices().contains("0.0.1"));
    h.put(".config/pogue-dev/pogue/settings.json", br#"{"auto_update_self":true}"#);
    let x = Command::new("Xvfb").args(["-displayfd", "1", "-screen", "0", "1280x800x24", "-nolisten", "tcp"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    if let Ok(mut x) = x {
        use std::io::BufRead;
        let mut n = String::new();
        std::io::BufReader::new(x.stdout.take().unwrap()).read_line(&mut n).unwrap();
        let mut c = Command::new(&installed);
        let from = h.command(&[]);
        let mut p = c.env_clear().envs(from.get_envs().filter_map(|(k, v)| Some((k, v?)))).env("DISPLAY", format!(":{}", n.trim())).env("WINE_UWP_DIR", h.p("wine"))
            .env("LIBGL_ALWAYS_SOFTWARE", "1").env("https_proxy", "http://127.0.0.1:9").env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent").stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let done = (0..400).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            inode() != was && !choices().contains("0.0.1")
        });
        std::thread::sleep(Duration::from_secs(3));
        let alive = p.try_wait().unwrap().is_none();
        let _ = p.kill();
        let _ = p.wait();
        let _ = x.kill();
        let _ = x.wait();
        assert!(done && alive, "it wasn't updated: {}", choices());
        assert_eq!(std::fs::read(&installed).unwrap(), std::fs::read(new).unwrap());
    }
    h.same(&before, "an update");
}
