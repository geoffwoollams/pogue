//! Games put into the folder of games and its consoles' folders, through Pogue's own commands: each test in a home of its own
//! in the temporary folder, with made-up games and small scripts in place of Wine.
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod common;
use common::{chosen, dead_share, ours};

const PS1: &[u8] = include_bytes!("../src/testdata/psx.chd");
const PS2: &[u8] = include_bytes!("../src/testdata/ps2.chd");

/// What a console's runner says of its games: a disc is told by its size.
const RUNNER: &str = r#"#!/bin/bash
case "$1" in
  info) printf '['; s=; while read -r f; do [ "$(stat -c %s "$f")" = SIZE ] || continue; n=$(basename "$f" .chd); printf '%s{"path":"%s","name":"%s","id":"SLES-%05d"}' "$s" "$f" "$n" "$(printf %s "$n" | cksum | cut -c1-5)"; s=,
        done < <(find "$2" -name '*.chd' | sort); echo ']' ;;
  *) echo '[]' ;;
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

/// A program for Windows ("PE"), Windows 3.x ("NE") or DOS ("").
fn exe(kind: &str) -> Vec<u8> {
    let mut b = vec![0u8; 0x400];
    b[..2].copy_from_slice(b"MZ");
    if !kind.is_empty() {
        b[0x18] = 0x40;
        b[0x3c] = 0x80;
        b[0x80..0x82].copy_from_slice(kind.as_bytes());
    }
    if kind == "PE" {
        b[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        b[0x94] = 0xf0;
        b[0x98..0x9a].copy_from_slice(&0x20bu16.to_le_bytes());
    }
    if kind == "NE" {
        b[0x80 + 0x36] = 2;
    }
    b
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (n, what) in files {
        z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(what).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// Pogue with its window open, as far as the folders go.
struct Open {
    child: Child,
    said: Arc<Mutex<Vec<Value>>>,
}

impl Drop for Open {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

impl Open {
    fn until(&self, what: &str, is: impl Fn(&[Value]) -> bool) {
        let start = Instant::now();
        while !is(&self.said.lock().unwrap()) {
            assert!(start.elapsed() < Duration::from_secs(60), "{what}: {:#?}", self.said.lock().unwrap());
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    /// What the games folder has to install, by name.
    fn installs(said: &[Value]) -> Vec<String> {
        let last = said.iter().rfind(|v| v["here"] == true).map(|v| v["install"].clone()).unwrap_or_default();
        let mut all: Vec<String> = last.as_array().into_iter().flatten().map(|p| Path::new(p.as_str().unwrap()).file_name().unwrap().to_string_lossy().to_string()).collect();
        all.sort();
        all
    }
    fn added(said: &[Value]) -> Vec<String> {
        let mut all: Vec<String> = said.iter().filter_map(|v| v["added"].as_array()).flatten().map(|n| n.as_str().unwrap().to_string()).collect();
        all.sort();
        all
    }
}

impl Home {
    fn new(name: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-put-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        for f in ["bin/wine", "bin/wineserver", "share/wine/uwp/uwptool.py", "share/wine/wine.inf", "lib/wine/x86_64-windows/ntdll.dll", "lib/wine/i386-windows/ntdll.dll"] {
            let p = h.put(&format!("wine/{f}"), if f.starts_with("bin") { b"#!/bin/sh\n" } else { b"" });
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_ne!(PS1.len(), PS2.len());
        for (ps, size) in [("psx", PS1.len()), ("ps2", PS2.len())] {
            let p = h.put(&format!(".local/share/pogue/{ps}/runtime/{ps}-pogue"), RUNNER.replace("SIZE", &size.to_string()).as_bytes());
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            h.put(&format!(".local/share/pogue/{ps}/installed.json"), br#"{"ready":true}"#);
        }
        // (the shared prefixes, as they are once set up)
        for p in [".wine", ".local/share/pogue/prefixes/default", ".local/share/pogue/prefixes/retro"] {
            h.put(&format!("{p}/system.reg"), b"WINE REGISTRY Version 2\n");
            h.put(&format!("{p}/drive_c/windows/system32/a.dll"), b"");
        }
        h
    }
    fn p(&self, p: &str) -> PathBuf {
        self.0.join(ours(p))
    }
    fn put(&self, p: &str, what: &[u8]) -> PathBuf {
        let p = self.p(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, what).unwrap();
        p
    }
    fn settings(&self, v: Value) {
        self.put(".config/pogue/settings.json", v.to_string().as_bytes());
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("USER", "kim").env("LANG", "C")
            .env("WINE_UWP_DIR", self.p("wine")).stdin(Stdio::null());
        c
    }
    fn open(&self) -> Open {
        let mut child = self.command(&["--test-folders"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let said = Arc::new(Mutex::new(Vec::new()));
        let (all, out) = (said.clone(), std::io::BufReader::new(child.stdout.take().unwrap()));
        std::thread::spawn(move || {
            for l in out.lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str(&l) {
                    all.lock().unwrap().push(v);
                }
            }
        });
        Open { child, said }
    }
    /// The library's Windows and DOS games: (title, program, winver).
    fn windows(&self) -> Vec<(String, String, String)> {
        let all = std::fs::read_dir(self.p(".local/share/pogue/windows")).into_iter().flatten().flatten().map(|e| e.path());
        let mut all: Vec<_> = all.filter(|p| p.extension().is_some_and(|e| e == "json")).map(|p| {
            let v: Value = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
            let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
            (s("title"), s("exe").trim_start_matches(self.0.to_str().unwrap()).trim_start_matches(ours("/Games/Pogue/").as_str()).to_string(), s("winver"))
        }).collect();
        all.sort();
        all
    }
    fn games_of(&self, key: &str) -> usize {
        let v: Value = serde_json::from_slice(&std::fs::read(self.p(&format!(".local/share/pogue/{key}/games.json"))).unwrap_or_default()).unwrap_or_default();
        v.as_object().map_or(0, |o| o.len())
    }
}

#[test]
fn what_is_put_in_the_consoles_folders() {
    let h = Home::new("consoles");
    // folders that were there before, one with something in it
    h.put("Games/Pogue/windows/Kites/kites.exe", &exe("PE"));
    h.put("Games/Pogue/windows/Kites/unins000.exe", &exe("PE"));
    h.put("Games/Pogue/windows/Boats/setup.exe", &exe("PE"));
    h.put("Games/Pogue/windows/Two/one.exe", &exe("PE"));
    h.put("Games/Pogue/windows/Two/other.exe", &exe("PE"));
    h.put("Games/Pogue/Windows 9x/Stars/STARS.EXE", &exe("PE"));
    h.put("Games/Pogue/Windows 3.x/Fish/FISH.EXE", &exe("NE"));
    h.put("Games/Pogue/DOS/Snake (1991)/SNAKE.EXE", &exe(""));
    h.put("Games/Pogue/PSP/wrong.chd", PS1);
    h.put("Games/Pogue/Old/game.exe", &exe("PE"));
    h.put("Games/Pogue/DOS/Hills.zip", &zip_of(&[("HILLS.EXE", &exe("")), ("LEVELS/1.DAT", b"1")]));
    h.put("Games/Pogue/PSP/notes.zip", &zip_of(&[("notes.txt", b"1")]));
    let open = h.open();
    let done = ["Fish", "Kites", "Snake", "Stars"];
    open.until("the games are added", |s| done.iter().all(|t| Open::added(s).iter().any(|a| a == t)) && Open::added(s).len() == 5);
    open.until("the rest is listed", |s| Open::installs(s) == ["Boats", "Hills.zip", "Old", "Two"]);
    let all = h.windows();
    let is = |t: &str, exe: &str, ver: &str| assert!(all.contains(&(t.into(), exe.into(), ver.into())), "{t}: {all:?}");
    is("Kites", "windows/Kites/kites.exe", "");
    is("Stars", "Windows 9x/Stars/STARS.EXE", "win98");
    is("Fish", "Windows 3.x/Fish/FISH.EXE", "");
    is("Snake", "DOS/Snake (1991)/SNAKE.EXE", "");
    assert_eq!((all.len(), h.games_of("psx"), h.games_of("psp")), (4, 1, 0));
    // the folders: made once, one that is there is used whatever its capitals
    assert!(h.p("Games/Pogue/PlayStation 2").is_dir() && h.p("Games/Pogue/Nintendo DS").is_dir() && !h.p("Games/Pogue/Windows").exists());
    drop(open);
    std::fs::remove_dir(h.p("Games/Pogue/PlayStation 2")).unwrap();

    // one taken out of the library whose files stay doesn't come back, however often Pogue starts
    let id = std::fs::read_dir(h.p(".local/share/pogue/windows")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string())
        .find(|n| n.starts_with("kites") && n.ends_with(".json")).unwrap();
    let o = h.command(&["--test-remove-game", &format!("win:{}", id.trim_end_matches(".json")), "--go"]).output().unwrap();
    assert!(o.status.success(), "{}", text(&o));
    for f in std::fs::read_dir(h.p(".local/share/pogue/folders")).unwrap().flatten().filter(|f| !["kept.json", "made.json"].contains(&f.file_name().to_str().unwrap())) {
        // (nor when what was seen there is forgotten)
        std::fs::remove_file(f.path()).unwrap();
    }
    let open = h.open();
    h.put("Games/Pogue/DOS/Birds/BIRDS.EXE", &exe(""));
    open.until("the new one is added", |s| Open::added(s).contains(&"Birds".to_string()));
    open.until("the list is the same", |s| Open::installs(s) == ["Boats", "Hills.zip", "Old", "Two"]);
    assert_eq!(h.windows().iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["Birds", "Fish", "Snake", "Stars"]);
    assert!(h.p("Games/Pogue/windows/Kites/kites.exe").is_file());
    assert_eq!(h.games_of("psx"), 1);
    assert!(!h.p("Games/Pogue/PlayStation 2").exists());
}

#[test]
fn a_folder_can_be_passed_over() {
    let h = Home::new("passed-over");
    h.put("Games/Pogue/DOS/Snake/SNAKE.EXE", &exe(""));
    h.put("Games/Pogue/Others/PlayStation/a.chd", PS1);
    h.put("Games/Pogue/Others/Old/game.exe", &exe("PE"));
    h.put("Games/Pogue/Others/.pogue-ignore", b"");
    // (one that is there for its own sake is looked through all the same)
    h.put("Games/Pogue/.pogue-ignore", b"");
    h.put("Games/Pogue/Older/game.exe", &exe("PE"));
    let open = h.open();
    open.until("the others are there", |s| Open::added(s) == ["Snake"] && Open::installs(s) == ["Older"]);
    drop(open);
    assert_eq!((h.windows().len(), h.games_of("psx")), (1, 0));
}

#[test]
fn archives_are_unpacked_when_asked() {
    let h = Home::new("archives");
    std::fs::create_dir_all(h.p("Games/Pogue/DOS")).unwrap();
    let unpack = |p: &str| h.command(&["--test-unpack", h.p(p).to_str().unwrap()]).output().unwrap();
    // everything loose in it, and everything in one folder
    let hills = h.put("Games/Pogue/DOS/Hills.zip", &zip_of(&[("HILLS.EXE", &exe("")), ("LEVELS\\1.DAT", b"1")]));
    let o = unpack("Games/Pogue/DOS/Hills.zip");
    assert!(o.status.success(), "{}", text(&o));
    assert!(hills.is_file() && h.p("Games/Pogue/DOS/Hills/LEVELS/1.DAT").is_file());
    h.put("Games/Pogue/PlayStation 2/x.zip", &zip_of(&[("Lakes (Europe)/lakes.chd", PS2)]));
    let o = unpack("Games/Pogue/PlayStation 2/x.zip");
    assert!(o.status.success(), "{}", text(&o));
    assert!(h.p("Games/Pogue/PlayStation 2/Lakes (Europe)/lakes.chd").is_file());
    assert_eq!(h.windows(), [("Hills".into(), "DOS/Hills/HILLS.EXE".into(), "".into())]);
    // again: beside the first
    let o = unpack("Games/Pogue/DOS/Hills.zip");
    assert!(o.status.success() && h.p("Games/Pogue/DOS/Hills (2)/HILLS.EXE").is_file(), "{}", text(&o));

    // names that lead out of it, and one that is damaged: nothing is left
    let before = std::fs::read_dir(h.p("Games/Pogue/DOS")).unwrap().count();
    let bad = zip_of(&[("GOOD.EXE", &exe("")), ("a/../../../out.exe", b"x")]);
    let rooted = zip_of(&[("GOOD.EXE", &exe("")), ("/tmp/pogue-out.exe", b"x")]);
    let mut link = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    link.add_symlink("away", h.0.to_str().unwrap(), zip::write::SimpleFileOptions::default()).unwrap();
    link.start_file("away/out.exe", zip::write::SimpleFileOptions::default()).unwrap();
    link.write_all(b"x").unwrap();
    let link = link.finish().unwrap().into_inner();
    let mut cut = zip_of(&[("GOOD.EXE", &exe(""))]);
    cut.truncate(cut.len() / 2);
    for (n, what) in [bad, rooted, link, cut].into_iter().enumerate() {
        h.put(&format!("Games/Pogue/DOS/bad{n}.zip"), &what);
        let o = unpack(&format!("Games/Pogue/DOS/bad{n}.zip"));
        assert!(!o.status.success(), "{n}: {}", text(&o));
    }
    assert_eq!(std::fs::read_dir(h.p("Games/Pogue/DOS")).unwrap().count(), before + 4);
    assert!(!h.p("out.exe").exists() && !h.p("Games/out.exe").exists() && !h.p("Games/Pogue/out.exe").exists());

    // a link that leads out is left out, one within stays
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let plain = zip::write::SimpleFileOptions::default();
    z.start_file("CAVE.EXE", plain).unwrap();
    z.write_all(&exe("")).unwrap();
    z.add_symlink("home", h.0.to_str().unwrap(), plain).unwrap();
    z.add_symlink("up", "../..", plain).unwrap();
    z.add_symlink("same", "CAVE.EXE", plain).unwrap();
    h.put("Games/Pogue/DOS/Cave.zip", &z.finish().unwrap().into_inner());
    let o = unpack("Games/Pogue/DOS/Cave.zip");
    assert!(o.status.success(), "{}", text(&o));
    let there = |n: &str| h.p(&format!("Games/Pogue/DOS/Cave/{n}")).symlink_metadata().is_ok();
    assert!(there("same") && !there("home") && !there("up"));

    // the same with 7z, where it is installed
    if Command::new("7z").stdout(Stdio::null()).status().is_ok() {
        h.put("src/Dunes/DUNES.EXE", &exe(""));
        let o = Command::new("7z").current_dir(h.p("src")).args(["a", "-y"]).arg(h.p("Games/Pogue/DOS/d.7z")).arg("Dunes").output().unwrap();
        assert!(o.status.success(), "{}", text(&o));
        let o = unpack("Games/Pogue/DOS/d.7z");
        assert!(o.status.success() && h.p("Games/Pogue/DOS/Dunes/DUNES.EXE").is_file(), "{}", text(&o));
    }
}

/// A link in an archive that names the folder it says it unpacks to: that is another game's here, as this one gets a new name.
#[test]
fn a_link_to_the_game_that_has_the_name() {
    let h = Home::new("archive-link");
    h.put("Games/Pogue/DOS/Kites/KITES.EXE", &exe(""));
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let plain = zip::write::SimpleFileOptions::default();
    z.start_file("Kites/CAVE.EXE", plain).unwrap();
    z.write_all(&exe("")).unwrap();
    z.add_symlink("Kites/other", "../Kites/CAVE.EXE", plain).unwrap();
    z.add_symlink("Kites/all", "../Kites", plain).unwrap();
    z.add_symlink("Kites/same", "CAVE.EXE", plain).unwrap();
    h.put("Games/Pogue/DOS/k.zip", &z.finish().unwrap().into_inner());
    let o = h.command(&["--test-unpack", h.p("Games/Pogue/DOS/k.zip").to_str().unwrap()]).output().unwrap();
    assert!(o.status.success(), "{}", text(&o));
    let there = |n: &str| h.p(&format!("Games/Pogue/DOS/Kites (2)/{n}")).symlink_metadata().is_ok();
    assert!(there("CAVE.EXE") && there("same") && !there("other") && !there("all"));
}

/// What was left half unpacked goes only when it is known to be a Pogue's that has ended.
#[test]
fn half_done_unpackings() {
    let h = Home::new("half");
    h.put("Games/Pogue/DOS/Hills.zip", &zip_of(&[("HILLS.EXE", &exe(""))]));
    // one by another computer on the same disk, whose process number means nothing here
    let other = h.put("Games/Pogue/DOS/.pogue-unpacking-4000000-hills/HILLS.EXE", b"x");
    // one that was noted here, by a Pogue that is gone; one without its mark; and one that is under way
    let note = |n: &str, mark: &str| {
        let f = h.put(&format!("Games/Pogue/DOS/.pogue-unpacking-{n}/all/a"), b"x");
        let d = f.parent().unwrap().parent().unwrap();
        h.put(&format!("Games/Pogue/DOS/.pogue-unpacking-{n}/pogue"), mark.as_bytes());
        h.put(&format!(".local/share/pogue/locks/unpacking-{n}"), d.as_os_str().as_encoded_bytes());
        f
    };
    let (left, taken, busy) = (note("aa", "aa"), note("bb", "another's"), note("cc", "cc"));
    let lock = std::fs::File::open(h.p(".local/share/pogue/locks/unpacking-cc")).unwrap();
    lock.lock().unwrap();
    let o = h.command(&["--test-unpack", h.p("Games/Pogue/DOS/Hills.zip").to_str().unwrap()]).output().unwrap();
    assert!(o.status.success() && h.p("Games/Pogue/DOS/Hills/HILLS.EXE").is_file(), "{}", text(&o));
    assert!(other.exists() && !left.exists() && taken.exists() && busy.exists());
}

#[test]
fn a_copy_that_isnt_finished() {
    let h = Home::new("coming");
    let open = h.open();
    open.until("the folders are made", |s| s.iter().any(|v| v["here"] == true));
    // written slowly, and stalled for a while
    let to = h.p("Games/Pogue/PlayStation/a.chd");
    let mut f = std::fs::File::create(&to).unwrap();
    f.write_all(&PS1[..PS1.len() / 2]).unwrap();
    h.put("Games/Pogue/DOS/Snake/SNAKE.EXE", &exe(""));
    std::thread::sleep(Duration::from_secs(16));
    open.until("another is added meanwhile", |s| Open::added(s).contains(&"Snake".to_string()));
    assert!(!open.said.lock().unwrap().iter().any(|v| v["place"] == json!(to) || v["failed"].as_array().is_some_and(|f| !f.is_empty())));
    f.write_all(&PS1[PS1.len() / 2..]).unwrap();
    drop(f);
    open.until("it is added once it is there", |s| s.iter().any(|v| v["place"] == json!(to) && v["failed"].is_null()));
    assert_eq!(h.games_of("psx"), 1);
}

#[test]
fn another_folder_and_one_that_is_away() {
    let h = Home::new("elsewhere");
    h.put("Games/Pogue/DOS/Snake/SNAKE.EXE", &exe(""));
    let open = h.open();
    open.until("the first is added", |s| Open::added(s) == ["Snake"]);
    drop(open);
    // changed: its games stay, and only the new one is looked through
    std::fs::create_dir_all(h.p("disk/New")).unwrap();
    chosen(&h.p("disk/New"));
    h.settings(json!({ "games_folder": h.p("disk/New"), "games_folders_before": [h.p("Games/Pogue")] }));
    h.put("Games/Pogue/DOS/Late/LATE.EXE", &exe(""));
    h.put("disk/New/DOS/Birds/BIRDS.EXE", &exe(""));
    let open = h.open();
    open.until("the new folder's is added", |s| Open::added(s) == ["Birds"]);
    assert!(h.p("disk/New/Wii").is_dir());
    drop(open);
    assert_eq!(h.windows().iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["Birds", "Snake"]);
    // away: nothing is made in its place, and nothing is lost
    std::fs::rename(h.p("disk"), h.p("away")).unwrap();
    let open = h.open();
    open.until("it is away", |s| s.iter().any(|v| v["here"] == false));
    assert!(!h.p("disk").exists());
    std::fs::rename(h.p("away"), h.p("disk")).unwrap();
    open.until("it is back", |s| s.iter().any(|v| v["here"] == true && v["missing"] == json!([])));
    drop(open);
    assert_eq!(h.windows().len(), 2);
    // one that is taken out of the library while it is away doesn't come back with its disk
    std::fs::rename(h.p("disk"), h.p("away")).unwrap();
    let id = std::fs::read_dir(h.p(".local/share/pogue/windows")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string())
        .find(|n| n.starts_with("birds") && n.ends_with(".json")).unwrap();
    let o = h.command(&["--test-remove-game", &format!("win:{}", id.trim_end_matches(".json")), "--go"]).output().unwrap();
    assert!(o.status.success(), "{}", text(&o));
    std::fs::rename(h.p("away"), h.p("disk")).unwrap();
    for f in std::fs::read_dir(h.p(".local/share/pogue/folders")).unwrap().flatten().filter(|f| !["kept.json", "made.json"].contains(&f.file_name().to_str().unwrap())) {
        std::fs::remove_file(f.path()).unwrap();
    }
    h.put("disk/New/DOS/Crows/CROWS.EXE", &exe(""));
    let open = h.open();
    open.until("the new one is added", |s| Open::added(s).contains(&"Crows".to_string()));
    drop(open);
    assert_eq!(h.windows().iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["Crows", "Snake"]);
}

/// A program with a red icon: its resources are the last section, as in a real one.
fn with_icon(colour: [u8; 4]) -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(256, 256, image::Rgba(colour)).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    let mut b = exe("PE");
    b[0x86] = 1;
    b[0x98 + 112 + 16..0x98 + 112 + 20].copy_from_slice(&0x1000u32.to_le_bytes());
    let mut s = vec![0u8; 0x100];
    let mut put = |at: usize, v: &[u32]| v.iter().enumerate().for_each(|(i, v)| s[at + i * 4..at + i * 4 + 4].copy_from_slice(&v.to_le_bytes()));
    let sub = 0x8000_0000u32;
    put(0x0c, &[2 << 16, 3, sub | 0x20, 14, sub | 0x38]);
    put(0x2c, &[1 << 16, 1, sub | 0x50]);
    put(0x44, &[1 << 16, 1, sub | 0x68]);
    put(0x5c, &[1 << 16, 0x409, 0x80]);
    put(0x74, &[1 << 16, 0x409, 0x90]);
    put(0x80, &[0x1100, png.len() as u32, 0, 0, 0x10a0, 20]);
    put(0xa0, &[1 << 16, 1, 0x0001_0000, 0x20, 0x0001_0000]);
    s.extend(png);
    let sec = 0x98 + 240;
    for (at, v) in [(8, s.len()), (12, 0x1000), (16, s.len()), (20, 0x400)] {
        b[sec + at..sec + at + 4].copy_from_slice(&(v as u32).to_le_bytes());
    }
    b.extend(s);
    b
}

#[test]
fn every_program_shows_its_icon() {
    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    let h = Home::new("icons");
    let game = |id: &str, exe: &str, more: Value| {
        let mut g = json!({ "id": id, "title": id, "exe": h.p(exe), "prefix": h.p(".wine") });
        g.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        h.put(&format!(".local/share/pogue/windows/{id}.json"), g.to_string().as_bytes());
    };
    let fill = || {
        let o = h.command(&["--test-icons"]).output().unwrap();
        assert!(o.status.success(), "{}", text(&o));
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        let mut all: Vec<String> = v["filled"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        all.sort();
        all
    };
    let shows = |id: &str| image::open(h.p(&format!(".local/share/pogue/windows/{id}.png"))).ok().map(|i| i.to_rgba8().get_pixel(9, 9).0);
    let ico = |colour| {
        let mut b = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(32, 32, image::Rgba(colour)).write_to(&mut b, image::ImageFormat::Ico).unwrap();
        b.into_inner()
    };
    // however they came: with a menu entry, one the player gave a picture, one that is away, one with none, a DOS game
    h.put("g/Kites/kites.exe", &with_icon(RED));
    game("kites", "g/Kites/kites.exe", json!({}));
    h.put(".local/share/applications/pogue-win-kites.desktop", b"");
    h.put("g/Mine/mine.exe", &with_icon(RED));
    game("mine", "g/Mine/mine.exe", json!({ "icon_from": "user" }));
    h.put(".local/share/pogue/windows/mine.png", b"the player's");
    game("away", "disk/Away/away.exe", json!({}));
    h.put("g/None/none.exe", &exe("PE"));
    game("none", "g/None/none.exe", json!({}));
    h.put("g/Snake/SNAKE.EXE", &exe(""));
    h.put("g/Snake/AUTORUN.INF", b"[autorun]\r\nopen=x.exe\r\nICON=art\\s.ico,0\r\n");
    h.put("g/Snake/ART/S.ICO", &ico(BLUE));
    game("snake", "g/Snake/SNAKE.EXE", json!({}));
    h.put("g/Birds/BIRDS.EXE", &exe(""));
    game("birds", "g/Birds/BIRDS.EXE", json!({}));
    assert_eq!(fill(), ["kites", "snake"]);
    assert_eq!((shows("kites"), shows("snake"), shows("none")), (Some(RED), Some(BLUE), None));
    assert_eq!(std::fs::read(h.p(".local/share/pogue/windows/mine.png")).unwrap(), b"the player's");
    // (one without an icon of its own has a cover, and no file here)
    assert!(!h.p(".local/share/pogue/windows/birds.png").exists());
    assert!(fill().is_empty());

    // deleted, patched, and back again
    std::fs::remove_file(h.p(".local/share/pogue/windows/kites.png")).unwrap();
    let mut patched = with_icon(BLUE);
    patched.push(0);
    h.put("g/None/none.exe", &patched);
    h.put("disk/Away/away.exe", &with_icon(RED));
    assert_eq!(fill(), ["away", "kites", "none"]);
    assert_eq!((shows("kites"), shows("away"), shows("none")), (Some(RED), Some(RED), Some(BLUE)));
    assert!(fill().is_empty());

    // a Linux game with a picture in its folder
    h.put("g/Stars/stars", b"\x7fELF");
    h.put("g/Stars/icon.png", &{
        let mut b = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(32, 32, image::Rgba(RED)).write_to(&mut b, image::ImageFormat::Png).unwrap();
        b.into_inner()
    });
    h.put(".local/share/pogue/linux/games.json", json!({ "stars": { "title_id": "stars", "name": "Stars", "path": h.p("g/Stars") } }).to_string().as_bytes());
    let o = h.command(&["--test-icons"]).output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v["others"].to_string().contains("art/linux"), "{v}");
}

/// Which games can't be played, and why, as they are told of with the window open.
struct Told(Open);

impl Told {
    fn new(mut c: Command) -> Told {
        let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let said = Arc::new(Mutex::new(Vec::new()));
        let (all, out) = (said.clone(), std::io::BufReader::new(child.stdout.take().unwrap()));
        std::thread::spawn(move || {
            for v in out.lines().map_while(Result::ok).filter_map(|l| serde_json::from_str(&l).ok()) {
                all.lock().unwrap().push(v);
            }
        });
        Told(Open { child, said })
    }
    fn until(&self, what: &str, is: Value) {
        self.0.until(what, |all| all.last().is_some_and(|l| is.as_object().unwrap().iter().all(|(id, why)| l.get(id) == Some(why))));
    }
    fn times(&self) -> usize {
        self.0.said.lock().unwrap().len()
    }
}

/// PlayStation games that were added by hand: (what they are called by, their files).
fn by_hand(h: &Home, all: &[(&str, &str)]) {
    let all: serde_json::Map<String, Value> = all.iter().map(|(id, p)| (id.to_string(), json!({ "path": h.p(p), "name": id }))).collect();
    h.put(".local/share/pogue/psx/games.json", Value::Object(all).to_string().as_bytes());
}

#[test]
fn games_that_cant_be_played() {
    let h = Home::new("unplayable");
    for f in ["Mine/kites.chd", "Mine/Boats/boats.chd", "Library/hills.chd", "Library/lakes.chd", "Library/other.txt"] {
        h.put(f, PS1);
    }
    by_hand(&h, &[("kites", "Mine/kites.chd"), ("boats", "Mine/Boats/boats.chd"), ("hills", "Library/hills.chd"), ("lakes", "Library/lakes.chd"), ("stars", "Mine/stars.chd")]);
    h.settings(json!({ "watch_games_folder": false, "library_folders": [h.p("Library")] }));
    let kept = std::fs::read(h.p(".local/share/pogue/psx/games.json")).unwrap();
    let open = Told::new(h.command(&["--test-playable"]));
    open.until("one was gone before", json!({ "psx:stars": "gone", "psx:kites": null, "psx:boats": null, "psx:hills": null, "psx:lakes": null }));
    // a file, a folder around one, and a file in a library folder
    std::fs::rename(h.p("Mine/kites.chd"), h.p("kites.chd")).unwrap();
    std::fs::rename(h.p("Mine/Boats"), h.p("Boats")).unwrap();
    std::fs::rename(h.p("Library/hills.chd"), h.p("hills.chd")).unwrap();
    open.until("they are gone", json!({ "psx:kites": "gone", "psx:boats": "gone", "psx:hills": "gone", "psx:lakes": null }));
    std::fs::rename(h.p("Library"), h.p("Elsewhere")).unwrap();
    open.until("a whole folder is away", json!({ "psx:hills": "away", "psx:lakes": "away", "psx:kites": "gone" }));
    // nothing is looked at while nothing happens beside the games
    let n = open.times();
    h.put("Mine/notes.txt", b"");
    h.put("other.txt", b"");
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(open.times(), n);
    drop(open);
    // it is known at once the next time, and all come back by themselves
    let open = Told::new(h.command(&["--test-playable"]));
    open.until("as before", json!({ "psx:kites": "gone", "psx:hills": "away", "psx:lakes": "away" }));
    let first = open.0.said.lock().unwrap()[0].clone();
    assert_eq!((&first["psx:kites"], &first["psx:lakes"]), (&json!("gone"), &json!("away")));
    std::fs::rename(h.p("Elsewhere"), h.p("Library")).unwrap();
    std::fs::rename(h.p("Boats"), h.p("Mine/Boats")).unwrap();
    std::fs::rename(h.p("kites.chd"), h.p("Mine/kites.chd")).unwrap();
    h.put("Mine/stars.chd", PS1);
    open.until("they are back", json!({ "psx:kites": null, "psx:boats": null, "psx:stars": null, "psx:lakes": null, "psx:hills": "gone" }));
    assert_eq!(std::fs::read(h.p(".local/share/pogue/psx/games.json")).unwrap(), kept);
}

/// A disk that is taken out, and a share that gives no answer any more: the games on them are away, and no other's answer
/// waits for that.
#[test]
fn a_disk_or_share_that_is_away() {
    if !Command::new("unshare").args(["-rm", "true"]).status().is_ok_and(|s| s.success()) {
        eprintln!("nothing can be mounted here: not tested");
        return;
    }
    let h = Home::new("disks");
    for d in ["disk", "share"] {
        std::fs::create_dir_all(h.p(d)).unwrap();
    }
    std::os::unix::fs::symlink(h.p("share"), h.p("Linked")).unwrap();
    h.put("Mine/kites.chd", PS1);
    by_hand(&h, &[("kites", "Mine/kites.chd"), ("boats", "disk/boats.chd"), ("lakes", "Linked/lakes.chd"), ("gone", "share/gone.chd")]);
    h.settings(json!({ "watch_games_folder": false }));
    // (what is mounted there is seen by these programs only)
    let script = r#"
        mount -t tmpfs none "$HOME/disk"; mount -t tmpfs none "$HOME/share"; touch "$HOME/disk/boats.chd" "$HOME/share/lakes.chd"
        (while [ ! -e "$HOME/out" ]; do sleep 0.1; done; umount "$HOME/disk"
         while [ ! -e "$HOME/in" ]; do sleep 0.1; done; mount -t tmpfs none "$HOME/disk"; touch "$HOME/disk/boats.chd") > /dev/null 2>&1 < /dev/null &
        exec "$0" --test-playable"#;
    let mut c = Command::new("unshare");
    c.args(["-rm", "sh", "-c", script, env!("CARGO_BIN_EXE_pogue")]).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &h.0).env("LANG", "C")
        .env("WINE_UWP_DIR", h.p("wine")).env("POGUE_TEST_SILENT", h.p("share")).env("POGUE_TEST_PATIENCE", "2");
    let open = Told::new(c);
    open.until("all are there", json!({ "psx:kites": null, "psx:boats": null, "psx:lakes": null, "psx:gone": "gone" }));
    std::fs::write(h.p("out"), "").unwrap();
    open.until("the disk is out", json!({ "psx:kites": null, "psx:boats": "away", "psx:lakes": null, "psx:gone": "gone" }));
    std::fs::write(h.p("in"), "").unwrap();
    open.until("it is in again", json!({ "psx:boats": null }));
    // it is asked, and doesn't answer
    std::fs::write(h.p("share.silent"), "").unwrap();
    by_hand(&h, &[("kites", "Mine/kites.chd"), ("boats", "disk/boats.chd"), ("lakes", "Linked/lakes.chd"), ("gone", "share/gone.chd"), ("more", "share/more.chd")]);
    open.until("the share is silent", json!({ "psx:kites": null, "psx:boats": null, "psx:lakes": "away", "psx:gone": "away" }));
    std::fs::rename(h.p("Mine/kites.chd"), h.p("kites.chd")).unwrap();
    open.until("the others are answered", json!({ "psx:kites": "gone", "psx:lakes": "away" }));
    std::fs::remove_file(h.p("share.silent")).unwrap();
    open.until("it answers again", json!({ "psx:lakes": null, "psx:gone": "gone", "psx:more": "gone" }));
}

/// A library folder on a share that doesn't answer.
#[test]
fn a_library_folder_that_is_silent() {
    let h = Home::new("silent");
    h.put("Library/lakes.chd", PS1);
    h.put("Mine/kites.chd", PS1);
    by_hand(&h, &[("kites", "Mine/kites.chd"), ("lakes", "Library/lakes.chd")]);
    h.settings(json!({ "watch_games_folder": false, "library_folders": [h.p("Library")] }));
    let mut c = h.command(&["--test-playable"]);
    c.env("POGUE_TEST_SILENT", h.p("Library")).env("POGUE_TEST_PATIENCE", "2");
    let open = Told::new(c);
    open.until("both are there", json!({ "psx:kites": null, "psx:lakes": null }));
    std::fs::write(h.p("Library.silent"), "").unwrap();
    // (it is asked again when something in it changes)
    h.put("Library/new.txt", b"");
    open.until("the folder is silent", json!({ "psx:kites": null, "psx:lakes": "away" }));
    std::fs::remove_file(h.p("Library.silent")).unwrap();
    open.until("it answers again", json!({ "psx:kites": null, "psx:lakes": null }));
}

/// Extra content without its game: one entry that can't be played, gone once the game is there, and not back when the player
/// takes the game or the entry out.
#[test]
fn extra_content_without_its_game() {
    let h = Home::new("extras");
    let of = |n: &str, id: &str, game: &str| json!({ "path": h.put(&format!("Extras/{n}"), b"extra"), "kind": "dlc", "title_id": id, "name": n, "game": game, "place": format!("content/{n}") });
    h.put(".local/share/pogue/xbox360/extras.json", json!([of("First Island", "425307DB", "Paper Boats"), of("Second Island", "425307DB", ""), of("Kite Pack", "415607E6", "")]).to_string().as_bytes());
    h.settings(json!({ "watch_games_folder": false }));
    let games = ".local/share/pogue/xbox360/games.json";
    let boats = json!({ "425307db": { "path": h.put("Mine/boats.iso", b"x"), "name": "Paper Boats", "title_id": "425307DB" } }).to_string();
    let has = |open: &Told, what: &str, is: Value| open.0.until(what, |all| all.last() == Some(&is));
    let open = Told::new(h.command(&["--test-playable"]));
    has(&open, "an entry for each game", json!({ "xbox360:425307db": "extras", "xbox360:415607e6": "extras" }));
    h.put(games, boats.as_bytes());
    has(&open, "the game takes its place", json!({ "xbox360:425307db": null, "xbox360:415607e6": "extras" }));
    let remove = |args: &[&str]| {
        let o = h.command(&[&["--test-remove-game"], args, &["--go"]].concat()).output().unwrap();
        assert!(o.status.success(), "{}", text(&o));
    };
    remove(&["xbox360:425307db"]);
    has(&open, "the game is out, and so is its entry", json!({ "xbox360:415607e6": "extras" }));
    remove(&["xbox360:415607e6"]);
    has(&open, "the entry is out", json!({}));
    assert!(["First Island", "Second Island", "Kite Pack"].iter().all(|n| h.p("Extras").join(n).is_file()));
    // (PogueDev only deletes in its own folders)
    if cfg!(feature = "dev") {
        return;
    }
    // with the box for them ticked they go to the Trash, and nothing else does
    std::fs::remove_file(h.p(".local/share/pogue/folders/extras.json")).unwrap();
    remove(&["xbox360:415607e6", "extras"]);
    assert!(!h.p("Extras/Kite Pack").exists() && h.p("Extras/First Island").is_file() && h.p("Mine/boats.iso").is_file());
}

impl Home {
    /// A program that is running and was started as a game is.
    fn plays(&self) -> Child {
        let c = Command::new("sh").args(["-c", "sleep 600; :", "--run"]).spawn().unwrap();
        self.put(".local/share/pogue/play/x.running", format!("pid={}\n", c.id()).as_bytes());
        c
    }
    fn remembers(&self, why: Value) {
        self.put(".cache/pogue/playable.json", json!({ "why": why }).to_string().as_bytes());
    }
    fn windows_game(&self, id: &str, exe: &str) {
        self.put(&format!(".local/share/pogue/windows/{id}.json"), json!({ "id": id, "title": id, "exe": self.0.join(exe), "prefix": self.p("prefix") }).to_string().as_bytes());
    }
    fn remove(&self, args: &[&str], env: &[(&str, String)]) -> (bool, String) {
        let o = self.command(&[&["--test-remove-game"], args].concat()).envs(env.iter().cloned()).output().unwrap();
        (o.status.success(), text(&o))
    }
}

/// A disk that takes its time for each game, and much longer than it is given for one answer for all of them, is there.
#[test]
fn a_slow_disk_is_there() {
    let h = Home::new("slow");
    let all: Vec<(String, String)> = (0..40).map(|i| (format!("g{i}"), format!("disk/g{i}.chd"))).collect();
    all.iter().for_each(|(_, p)| drop(h.put(p, PS1)));
    by_hand(&h, &all.iter().map(|(i, p)| (i.as_str(), p.as_str())).collect::<Vec<_>>());
    h.settings(json!({ "watch_games_folder": false }));
    h.remembers(json!({ "psx:g3": "gone" }));
    let mut c = h.command(&["--test-playable"]);
    c.env("POGUE_TEST_SLOW", format!("150:{}", h.p("disk").display())).env("POGUE_TEST_PATIENCE", "2");
    let open = Told::new(c);
    open.until("all have answered", json!({ "psx:g3": null, "psx:g39": null }));
    std::thread::sleep(Duration::from_secs(8));
    let said = open.0.said.lock().unwrap().clone();
    assert!(said.iter().all(|s| s.as_object().unwrap().iter().all(|(id, why)| why.is_null() || id == "psx:g3" && why == "gone")), "{said:#?}");
}

/// The first look isn't put off until the game that runs is over.
#[test]
fn a_look_while_a_game_runs() {
    let h = Home::new("runs");
    h.put("Mine/kites.chd", PS1);
    by_hand(&h, &[("kites", "Mine/kites.chd"), ("gone", "Mine/gone.chd")]);
    h.settings(json!({ "watch_games_folder": false }));
    h.remembers(json!({ "psx:kites": "away" }));
    let mut game = h.plays();
    let open = Told::new(h.command(&["--test-playable"]));
    open.until("they were looked for", json!({ "psx:kites": null, "psx:gone": "gone" }));
    // (and nothing more is, until then)
    std::fs::remove_file(h.p("Mine/kites.chd")).unwrap();
    std::thread::sleep(Duration::from_secs(4));
    open.until("it is as it was", json!({ "psx:kites": null }));
    let _ = game.kill();
    let _ = game.wait();
    open.until("the game is over", json!({ "psx:kites": "gone" }));
}

/// A library folder that is a link: its games are its own, by either name.
#[test]
fn a_library_folder_that_is_a_link() {
    let h = Home::new("linked");
    h.put("real/Kites/kites.exe", &exe("PE"));
    std::os::unix::fs::symlink(h.p("real"), h.p("Linked")).unwrap();
    for (id, at) in [("kites", "Linked/Kites/kites.exe"), ("stars", "Linked/Stars/stars.exe"), ("plain", "real/Plain/plain.exe")] {
        h.windows_game(id, at);
    }
    h.settings(json!({ "watch_games_folder": false, "library_folders": [h.p("Linked")] }));
    h.remembers(json!({ "win:kites": "gone" }));
    let open = Told::new(h.command(&["--test-playable"]));
    open.until("each has its answer", json!({ "win:kites": null, "win:stars": "gone", "win:plain": "gone" }));
    // (also once the link leads nowhere)
    std::fs::rename(h.p("real"), h.p("other")).unwrap();
    open.until("the folder is away", json!({ "win:kites": "away", "win:stars": "away", "win:plain": "away" }));
    std::fs::remove_file(h.p("Linked")).unwrap();
    std::os::unix::fs::symlink(h.p("other"), h.p("Linked")).unwrap();
    open.until("it is back elsewhere", json!({ "win:kites": null, "win:stars": "gone" }));
}

/// A link on a good disk to a share that doesn't answer: only what is behind it is away.
#[test]
fn a_link_to_a_share_that_is_silent() {
    if !Command::new("unshare").args(["-rm", "true"]).status().is_ok_and(|s| s.success()) {
        eprintln!("nothing can be mounted here: not tested");
        return;
    }
    let h = Home::new("link");
    ["good", "share"].iter().for_each(|d| std::fs::create_dir_all(h.p(d)).unwrap());
    by_hand(&h, &[("kites", "good/kites.chd"), ("lakes", "good/lakes.chd"), ("boats", "good/link/boats.chd")]);
    h.settings(json!({ "watch_games_folder": false }));
    std::fs::write(h.p("share.silent"), "").unwrap();
    let script = r#"mount -t tmpfs none "$HOME/good"; mount -t tmpfs none "$HOME/share"; touch "$HOME/good/kites.chd" "$HOME/share/boats.chd"
        ln -s "$HOME/share" "$HOME/good/link"; exec "$0" --test-playable"#;
    let mut c = Command::new("unshare");
    c.args(["-rm", "sh", "-c", script, env!("CARGO_BIN_EXE_pogue")]).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &h.0).env("LANG", "C")
        .env("WINE_UWP_DIR", h.p("wine")).env("POGUE_TEST_SILENT", h.p("share")).env("POGUE_TEST_PATIENCE", "2");
    let open = Told::new(c);
    open.until("one is away", json!({ "psx:kites": null, "psx:lakes": "gone", "psx:boats": "away" }));
    std::fs::remove_file(h.p("share.silent")).unwrap();
    open.until("the share answers", json!({ "psx:kites": null, "psx:lakes": "gone", "psx:boats": null }));
}

/// A share that is mounted when somebody asks for it isn't asked for when nobody does: its games stay as they were.
#[test]
fn a_share_that_isnt_mounted_until_asked_for() {
    let h = Home::new("auto");
    by_hand(&h, &[("kites", "nas/kites.chd"), ("lakes", "nas/lakes.chd"), ("boats", "Mine/boats.chd")]);
    h.settings(json!({ "watch_games_folder": false }));
    h.put("Mine/boats.chd", PS1);
    h.remembers(json!({ "psx:lakes": "gone", "psx:boats": "gone" }));
    let nas = h.p("nas").display().to_string();
    let idle = format!("1 0 0:1 / / rw - ext4 /dev/sda1 rw\n2 1 0:2 / {nas} rw - autofs systemd-1 rw\n");
    let table = h.put("table", idle.as_bytes());
    let mut c = h.command(&["--test-playable"]);
    c.env("POGUE_TEST_MOUNTS", &table);
    let open = Told::new(c);
    let as_before = json!({ "psx:kites": null, "psx:lakes": "gone", "psx:boats": null });
    open.until("the others have answered", as_before.clone());
    // (nothing is there now, which would be told of if it was asked)
    std::thread::sleep(Duration::from_secs(3));
    open.until("they are as they were", as_before);
    h.put("nas/kites.chd", PS1);
    h.put("nas/lakes.chd", PS1);
    std::fs::write(&table, format!("{idle}3 2 0:3 / {nas} rw - nfs4 nas:/games rw\n")).unwrap();
    open.until("it is mounted", json!({ "psx:kites": null, "psx:lakes": null }));
    let n = open.times();
    std::fs::write(&table, &idle).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    std::fs::remove_dir_all(h.p("nas")).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    open.until("it is let go of again", json!({ "psx:kites": null, "psx:lakes": null }));
    assert_eq!(open.times(), n);
}

/// The library is read on when a share dies after it had answered.
#[test]
fn a_share_that_dies_later() {
    let h = Home::new("dies");
    h.put("one/lakes.chd", PS1);
    std::fs::create_dir_all(h.p("dead")).unwrap();
    std::os::unix::fs::symlink(h.p("one"), h.p("Linked")).unwrap();
    let mine = [("lakes", "Linked/lakes.chd")];
    by_hand(&h, &mine);
    h.settings(json!({ "watch_games_folder": false }));
    let mut c = h.command(&["--test-playable"]);
    c.env("POGUE_TEST_PATIENCE", "3");
    if !dead_share(&mut c, &h.p("dead")) {
        return;
    }
    let open = Told::new(c);
    open.until("it is there", json!({ "psx:lakes": null }));
    std::fs::remove_file(h.p("Linked")).unwrap();
    std::os::unix::fs::symlink(h.p("dead"), h.p("Linked")).unwrap();
    by_hand(&h, &[mine[0], ("kites", "Mine/kites.chd")]);
    h.put("Mine/kites.chd", PS1);
    open.until("the share is away, and a new game is there", json!({ "psx:lakes": "away", "psx:kites": null }));
}

/// What has no tick stays, however long its disk takes to say that it is there; and what can't be told can't be ticked.
#[test]
fn what_stays_in_a_games_folder() {
    let h = Home::new("stays");
    let game = h.put("disk/Kites/default.xex", b"x");
    let near = h.put("disk/Kites/DLC/near", b"extra");
    let games = json!({ "kites": { "path": game, "name": "Kites", "title_id": "425307DB" } }).to_string();
    h.put(".local/share/pogue/xbox360/games.json", games.as_bytes());
    let extras = json!([{ "path": near, "kind": "dlc", "title_id": "425307DB", "name": "Near", "game": "Kites", "place": "content/near" }]).to_string();
    h.put(".local/share/pogue/xbox360/extras.json", extras.as_bytes());
    h.settings(json!({ "watch_games_folder": false }));
    let there = || (game.is_file(), near.is_file());
    let dlc = near.parent().unwrap();
    // (nobody can say what is in there)
    std::fs::set_permissions(dlc, std::fs::Permissions::from_mode(0o000)).unwrap();
    let (ok, said) = h.remove(&["xbox360:kites", "files", "--go"], &[]);
    std::fs::set_permissions(dlc, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!ok && said.contains("files: Choice { go: [], why: Some(Unsure)"), "{said}");
    assert_eq!(there(), (true, true));
    if cfg!(feature = "dev") {
        return;
    }
    let (ok, said) = h.remove(&["xbox360:kites", "files", "--go"], &[("POGUE_TEST_SLOW", format!("3000:{}", dlc.display()))]);
    assert!(ok, "{said}");
    assert_eq!(there(), (false, true));
}

/// Extra content that another game here has too: the box for it is there, and says why it can't be ticked.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn extra_content_that_two_have() {
    let h = Home::new("both");
    let of = |n: &str| json!({ "path": h.put(&format!("{n}/default.xex"), b"x"), "name": n, "title_id": "425307DB" });
    h.put(".local/share/pogue/xbox360/games.json", json!({ "kites": of("Kites"), "kites2": of("Kites 2") }).to_string().as_bytes());
    let near = h.put("Extras/near", b"extra");
    h.put(".local/share/pogue/xbox360/extras.json", json!([{ "path": near, "kind": "dlc", "title_id": "425307DB", "name": "Near", "place": "content/near" }]).to_string().as_bytes());
    h.settings(json!({ "watch_games_folder": false }));
    let (ok, said) = h.remove(&["xbox360:kites"], &[]);
    let extras = said.split("extras: Choice").nth(1).unwrap_or_default();
    assert!(ok && extras.contains("near") && extras.contains("Used(\"Kites 2\")"), "{said}");
    let (ok, _) = h.remove(&["xbox360:kites", "extras", "--go"], &[]);
    assert!(!ok && near.is_file());
}

/// A game whose files are gone says so when it is started from a menu, and starts as soon as they are back, whatever was
/// known of it.
#[test]
fn started_from_a_menu() {
    let h = Home::new("menu");
    by_hand(&h, &[("kites", "Mine/kites.chd")]);
    h.settings(json!({ "watch_games_folder": false }));
    let run = || {
        let o = h.command(&["--run", "psx:kites"]).output().unwrap();
        (o.status.success(), text(&o))
    };
    let (ok, said) = run();
    assert!(!ok && said.contains("Its files aren't in their folder any more."), "{said}");
    h.remembers(json!({ "psx:kites": "gone" }));
    h.put("Mine/kites.chd", PS1);
    assert!(!run().1.contains("Its files aren't in their folder"));
}

/// The image of a small disk (FAT12) with these files, and one folder with these.
fn dos_disk(top: &[(&str, &[u8])], folder: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut img = vec![0u8; 2880 * 512];
    img[..3].copy_from_slice(&[0xeb, 0x3c, 0x90]);
    // (512 bytes in a sector, one in a cluster, one before the two FATs of 9, 224 names at the top, 2880 sectors)
    img[11..24].copy_from_slice(&[0, 2, 1, 1, 0, 2, 224, 0, 0x40, 0x0b, 0xf0, 9, 0]);
    img[510..512].copy_from_slice(&[0x55, 0xaa]);
    let (root, data) = (19 * 512, 33 * 512);
    let mut next = 2usize;
    let mut entry = |img: &mut Vec<u8>, at: usize, name: &str, kind: u8, body: &[u8]| -> usize {
        assert!(body.len() <= 512);
        let (base, ext) = name.split_once('.').unwrap_or((name, ""));
        let c = next;
        next += 1;
        img[at..at + 11].copy_from_slice(format!("{base:<8}{ext:<3}").as_bytes());
        img[at + 11] = kind;
        img[at + 26..at + 28].copy_from_slice(&(c as u16).to_le_bytes());
        img[at + 28..at + 32].copy_from_slice(&(if kind == 0x10 { 0 } else { body.len() as u32 }).to_le_bytes());
        let from = data + (c - 2) * 512;
        img[from..from + body.len()].copy_from_slice(body);
        // each is one cluster long
        for fat in [512, 10 * 512] {
            let at = fat + c * 3 / 2;
            if c % 2 == 1 { img[at] |= 0xf0; img[at + 1] = 0xff; } else { img[at] = 0xff; img[at + 1] |= 0x0f; }
        }
        from
    };
    for (i, (name, body)) in top.iter().enumerate() {
        entry(&mut img, root + 32 * i, name, 0x20, body);
    }
    let inside = entry(&mut img, root + 32 * top.len(), folder, 0x10, b"");
    for (i, (name, body)) in files.iter().enumerate() {
        entry(&mut img, inside + 32 * i, name, 0x20, body);
    }
    img
}

/// An archive that is dropped goes into the folder of games by itself, by what it is for and its game, and stays where it is.
#[test]
fn dropped_archives_go_where_they_belong() {
    use std::os::unix::fs::MetadataExt;
    let h = Home::new("dropped");
    let take = |all: &[&str]| {
        let all: Vec<String> = all.iter().map(|p| h.p(p).display().to_string()).collect();
        h.command(&[&["--test-archives"], &all.iter().map(String::as_str).collect::<Vec<_>>()[..]].concat()).output().unwrap()
    };
    let good = |all: &[&str]| {
        let o = take(all);
        assert!(o.status.success(), "{all:?}: {}", text(&o));
        assert!(all.iter().all(|p| h.p(p).is_file()), "{all:?}");
        text(&o)
    };
    // every file in the folder of games
    let there = || {
        let o = Command::new("find").arg(h.p("Games/Pogue")).args(["-type", "f", "-not", "-name", ".pogue-*", "-printf", "%P\n"]).output().unwrap();
        let mut all: Vec<String> = String::from_utf8(o.stdout).unwrap().lines().map(String::from).collect();
        all.sort();
        all
    };
    let mut all: Vec<String> = Vec::new();
    let mut now = |new: &[&str], why: &str| {
        all.extend(new.iter().map(|n| n.to_string()));
        all.sort();
        assert_eq!(there(), all, "{why}");
    };

    // a console's, and programs of each kind: loose or in a folder of their own
    h.put("in/x.zip", &zip_of(&[("Lakes (Europe)/lakes.chd", PS2), ("Lakes (Europe)/read me.txt", b"1")]));
    h.put("in/Hills (1991).zip", &zip_of(&[("HILLS.EXE", &exe("")), ("LEVELS\\1.DAT", b"1")]));
    h.put("in/k.zip", &zip_of(&[("Kites/kites.exe", &exe("PE")), ("Kites/unins000.exe", &exe("PE"))]));
    h.put("in/Fish.zip", &zip_of(&[("FISH.EXE", &exe("NE"))]));
    let four = ["in/x.zip", "in/Hills (1991).zip", "in/k.zip", "in/Fish.zip"];
    let said = good(&four);
    for line in ["Not needed any more, and can be deleted or moved: x.zip, Hills (1991).zip, k.zip, Fish.zip", "lakes is in your library", "Hills is in the library", "Kites is in the library", "Fish is in the library"] {
        assert!(said.contains(line), "{line}: {said}");
    }
    now(&["PlayStation 2/lakes/lakes.chd", "PlayStation 2/lakes/read me.txt", "DOS/Hills/HILLS.EXE", "DOS/Hills/LEVELS/1.DAT", "Windows/Kites/kites.exe", "Windows/Kites/unins000.exe",
          "Windows 3.x/Fish/FISH.EXE"], "each has its folder");
    assert_eq!((h.windows().len(), h.games_of("ps2")), (3, 1));
    // the same again: nothing new, and it is said
    let said = good(&four);
    assert!(said.contains("lakes is in the library already.") && said.contains("deleted or moved: x.zip, Hills (1991).zip, k.zip, Fish.zip"), "{said}");
    now(&[], "no second copy");
    assert_eq!((h.windows().len(), h.games_of("ps2")), (3, 1));
    // another game of that name goes beside it
    h.put("in/2/Kites.zip", &zip_of(&[("kites.exe", &exe("PE")), ("new.dat", b"1")]));
    good(&["in/2/Kites.zip"]);
    now(&["Windows/Kites (2)/kites.exe", "Windows/Kites (2)/new.dat"], "another of that name");

    // several games: each has its own folder, unless something is there that could be any's
    h.put("in/two.zip", &zip_of(&[("boats.chd", PS1), ("Stars/disc/stars.chd", PS2), ("about.nfo", b"1")]));
    h.put("in/Set (3).zip", &zip_of(&[("birds.chd", PS1), ("caves.chd", PS1), ("extra.bin", b"1")]));
    good(&["in/two.zip", "in/Set (3).zip"]);
    now(&["PlayStation/boats/boats.chd", "PlayStation 2/stars/disc/stars.chd", "PlayStation/boats/about.nfo", "PlayStation 2/stars/about.nfo", "PlayStation/Set/birds.chd", "PlayStation/Set/caves.chd", "PlayStation/Set/extra.bin"], "several games");
    assert_eq!((h.games_of("psx"), h.games_of("ps2")), (3, 2));
    // a game that is called as one of the folders
    h.put("in/dlc.zip", &zip_of(&[("DLC.chd", PS1)]));
    good(&["in/dlc.zip"]);
    now(&["PlayStation/DLC game/DLC.chd"], "a folder's name");

    // which program is the game isn't clear: the player says so, once it is there
    h.put("in/Two.zip", &zip_of(&[("one.exe", &exe("PE")), ("other.exe", &exe("PE"))]));
    let said = good(&["in/Two.zip"]);
    assert!(said.contains("Two.zip Some("), "{said}");
    now(&["Windows/Two/one.exe", "Windows/Two/other.exe"], "programs to choose from");
    h.put("in/Three.zip", &zip_of(&[("ONE.EXE", &exe("")), ("OTHER.EXE", &exe(""))]));
    good(&["in/Three.zip"]);
    now(&["DOS/Three/ONE.EXE", "DOS/Three/OTHER.EXE"], "the same for DOS");

    // a whole DOS hard disk with a game on it: the game alone, with the disc beside it
    let auto = b"@ECHO OFF\r\nLH C:\\DOS\\MOUSE\r\nCD PONDS\r\nRUNGAME\r\n\x1a";
    let small = [b"MZ".as_slice(), &[0; 98]].concat();
    let disk = dos_disk(&[("COMMAND.COM", b"x"), ("AUTOEXEC.BAT", auto)], "PONDS", &[("RUNGAME.BAT", b"@echo off\r\nsysctl SYS 90Mhz > NUL\r\nP /fast\r\n"), ("P.EXE", &small), ("OTHER.EXE", &small)]);
    h.put("in/Ponds.zip", &zip_of(&[("config/A.CFG", b"x"), ("_DOS/Ponds.mgl", b"x"), ("games/a/media/ponds/ponds.vhd", &disk), ("games/a/media/ponds/ponds.chd", b"a disc")]));
    let said = good(&["in/Ponds.zip"]);
    assert!(said.contains("Ponds is in the library") && said.contains("taken out of the disk image ponds.vhd") && !said.contains("needed any more"), "{said}");
    now(&["DOS/Ponds/RUNGAME.BAT", "DOS/Ponds/P.EXE", "DOS/Ponds/OTHER.EXE", "DOS/Ponds/ponds.chd"], "a DOS hard disk");
    let said = good(&["in/Ponds.zip"]);
    assert!(said.contains("Ponds is in the library already") && !said.contains("needed any more") && !said.contains("taken out of"), "{said}");
    let ponds: Value = serde_json::from_slice(&std::fs::read(h.p(".local/share/pogue/windows/ponds.json")).unwrap()).unwrap();
    assert!(ponds["exe"].as_str().unwrap().ends_with("/P.EXE") && ponds["args"] == "/fast" && ponds["kind"] == "Dos", "{ponds}");

    // with more on it nothing is guessed: all of it comes, and the image too
    let auto = b"CD MOORS\r\nMOORS\r\n";
    let disk = dos_disk(&[("COMMAND.COM", b"x"), ("AUTOEXEC.BAT", auto), ("OTHER.COM", b"a tool")], "MOORS", &[("MOORS.EXE", &small)]);
    h.put("in/Moors.zip", &zip_of(&[("moors.vhd", &disk), ("a/manual.pdf", b"1"), ("a/x.mgl", b"1")]));
    assert!(good(&["in/Moors.zip"]).contains("needed any more"));
    now(&["DOS/Moors/moors.vhd", "DOS/Moors/MOORS/MOORS.EXE", "DOS/Moors/OTHER.COM", "DOS/Moors/a/manual.pdf", "DOS/Moors/a/x.mgl"], "a disk with more");
    // nor when it is only beside a game for Windows
    h.put("in/Reefs.zip", &zip_of(&[("reefs.exe", &exe("PE")), ("boot/boot.img", &disk)]));
    good(&["in/Reefs.zip"]);
    now(&["Windows/Reefs/reefs.exe", "Windows/Reefs/boot/boot.img"], "a disk beside a game");
    // a damaged one: nothing comes
    let mut bad = disk.clone();
    let folder = (0..224).map(|i| 19 * 512 + 32 * i).find(|at| bad[*at..*at + 5] == *b"MOORS").unwrap();
    let c = u16::from_le_bytes([bad[folder + 26], bad[folder + 27]]) as usize;
    let at = 512 + c * 3 / 2;
    if c % 2 == 1 { bad[at] &= 0x0f; bad[at + 1] = 0; } else { bad[at] = 0; bad[at + 1] &= 0xf0; }
    h.put("in/Broken.zip", &zip_of(&[("broken.vhd", &bad)]));
    let o = take(&["in/Broken.zip"]);
    assert!(!o.status.success() && text(&o).contains("broken.vhd is damaged"), "{}", text(&o));
    now(&[], "a damaged disk");

    // a disc that offers to install its game is left to the player
    h.put("in/Disc.zip", &zip_of(&[("AUTORUN.EXE", &exe("PE")), ("Setup/setup.exe", &exe("PE")), ("game.exe", &exe("PE"))]));
    assert!(text(&take(&["in/Disc.zip"])).contains("asks"));
    now(&[], "something to install");
    // a game for a console and one for Windows
    h.put("in/Mix.zip", &zip_of(&[("dells.chd", PS2), ("Capes/capes.exe", &exe("PE")), ("Capes/save/1.sav", b"1")]));
    good(&["in/Mix.zip"]);
    now(&["PlayStation 2/dells/dells.chd", "Windows/Capes/capes.exe", "Windows/Capes/save/1.sav"], "two kinds");
    // what the library has from another folder
    h.put("Games/Pogue/Mires/mires.exe", &exe("PE"));
    h.put("Games/Pogue/Mires/mires.cfg", b"1");
    h.put(".local/share/pogue/windows/mires.json", json!({ "id": "mires", "title": "Mires", "exe": h.p("Games/Pogue/Mires/mires.exe"), "prefix": h.p(".wine") }).to_string().as_bytes());
    h.put("in/Mires.zip", &zip_of(&[("mires.exe", &exe("PE")), ("mires.cfg", b"1")]));
    assert!(good(&["in/Mires.zip"]).contains("Mires is in the library already"));
    now(&["Mires/mires.exe", "Mires/mires.cfg"], "in the library from elsewhere");
    // with a difference in any file it is another one, also when that has the same size
    h.put("Games/Pogue/Mires/mires.cfg", b"2");
    assert!(!good(&["in/Mires.zip"]).contains("library already"));
    now(&["Windows/Mires/mires.exe", "Windows/Mires/mires.cfg"], "a changed copy");
    assert!(good(&["in/Mires.zip"]).contains("Mires is in the library already"));

    // another edition of a game that is there is called as its archive, and is known again
    for (name, more) in [("Gulls (German)", b"de"), ("Gulls (French)", b"fr")] {
        h.put(&format!("in/{name}.zip"), &zip_of(&[("gulls.exe", &exe("PE")), ("gulls.txt", more)]));
        good(&[&format!("in/{name}.zip")]);
    }
    now(&["Windows/Gulls/gulls.exe", "Windows/Gulls/gulls.txt", "Windows/Gulls (French)/gulls.exe", "Windows/Gulls (French)/gulls.txt"], "two editions");
    assert!(good(&["in/Gulls (French).zip"]).contains("library already"));
    now(&[], "two editions again");
    // a third by the same name gets a number, and is known again too
    h.put("in/Gulls (French).zip", &zip_of(&[("gulls.exe", &exe("PE")), ("gulls.txt", b"qc")]));
    good(&["in/Gulls (French).zip"]);
    now(&["Windows/Gulls (French) (2)/gulls.exe", "Windows/Gulls (French) (2)/gulls.txt"], "another by that name");
    assert!(good(&["in/Gulls (French).zip"]).contains("library already"));
    now(&[], "another by that name again");

    // programs beside a console's game of which none is clear are named, and come by themselves if the game is there
    let more = ("More/one.exe", exe("PE"));
    let other = ("More/other.exe", exe("PE"));
    h.put("in/Fens.zip", &zip_of(&[("fens.chd", PS2), (more.0, &more.1), (other.0, &other.1)]));
    let said = good(&["in/Fens.zip"]);
    assert!(said.contains("There are also programs in") && said.contains("PlayStation 2/fens/More."), "{said}");
    now(&["PlayStation 2/fens/fens.chd", "PlayStation 2/fens/More/one.exe", "PlayStation 2/fens/More/other.exe"], "programs beside it");
    let said = good(&["in/Fens.zip"]);
    assert!(said.contains("fens is in the library already") && said.contains("Windows/More\")"), "{said}");
    now(&["Windows/More/one.exe", "Windows/More/other.exe"], "only the programs are new");

    // what the library doesn't have is named, and the archive is still needed
    h.put("in/Lakes.zip", &zip_of(&[("lakes.chd", PS2), ("save.mcr", b"save"), ("read me.txt", b"1")]));
    let said = good(&["in/Lakes.zip"]);
    assert!(said.contains("lakes is in the library already") && said.contains("Not unpacked from Lakes.zip: ") && said.contains("save.mcr") && !said.contains("deleted"), "{said}");
    now(&[], "beside a game that is there");

    // what was left half done goes with the next, also on a disk that was away. One on a disk that is still away stays noted
    let (back, away) = (h.p("disk/back/.pogue-unpacking-1"), h.p("disk/away/.pogue-unpacking-2"));
    h.put("disk/back/.pogue-unpacking-1/all/a", b"1");
    std::fs::create_dir_all(away.parent().unwrap()).unwrap();
    h.put("disk/back/.pogue-unpacking-1/pogue", b"1");
    for (n, dir) in [("1", &back), ("2", &away)] {
        h.put(&format!(".local/share/pogue/locks/unpacking-{n}"), dir.as_os_str().as_encoded_bytes());
    }
    good(&["in/Mires.zip"]);
    let noted = |n: &str| h.p(&format!(".local/share/pogue/locks/unpacking-{n}")).exists();
    assert!(!back.exists() && !noted("1") && noted("2"));

    // nobody knows what it was made for: never beside the consoles' folders
    h.put("in/Dells.zip", &zip_of(&[("DELLS.EXE", &exe(""))]));
    h.put("in/Riddle.zip", &zip_of(&[("riddle.001", b"1"), ("riddle.002", b"2")]));
    let said = good(&["in/Riddle.zip", "in/Dells.zip"]);
    assert!(said.contains("Riddle.zip went to ") && said.contains("Unknown/Riddle: it isn't clear") && !said.contains("Dells.zip went"), "{said}");
    now(&["Unknown/Riddle/riddle.001", "Unknown/Riddle/riddle.002", "DOS/Dells/DELLS.EXE"], "unknown");

    // damaged, or with names that lead out of it: nothing is left, and the others are taken
    h.put("in/bad.zip", &zip_of(&[("GOOD.EXE", &exe("")), ("a/../../../out.exe", b"x")]));
    let mut cut = zip_of(&[("GOOD.EXE", &exe(""))]);
    cut.truncate(cut.len() / 2);
    h.put("in/cut.zip", &cut);
    h.put("in/Dunes.zip", &zip_of(&[("DUNES.EXE", &exe(""))]));
    for bad in ["in/bad.zip", "in/cut.zip"] {
        let o = take(&[bad]);
        assert!(!o.status.success() && !text(&o).contains("done "), "{bad}: {}", text(&o));
    }
    now(&[], "nothing is left");
    let said = good(&["in/bad.zip", "in/Dunes.zip"]);
    assert!(said.contains("deleted or moved: Dunes.zip") && said.contains("bad.zip: "), "{said}");
    now(&["DOS/Dunes/DUNES.EXE"], "the others are taken");
    let hidden = Command::new("find").arg(h.p("Games/Pogue")).args(["-name", ".pogue-unpacking*"]).output().unwrap();
    assert!(hidden.stdout.is_empty());

    // a console's folder on another disk
    let shm = PathBuf::from(format!("/dev/shm/pogue-put-{}", std::process::id()));
    if std::fs::create_dir(&shm).is_ok() {
        if shm.metadata().unwrap().dev() != h.0.metadata().unwrap().dev() {
            std::fs::create_dir_all(h.p("Games/Pogue")).unwrap();
            let _ = std::fs::remove_dir(h.p("Games/Pogue/PSP"));
            std::os::unix::fs::symlink(&shm, h.p("Games/Pogue/Windows 9x")).or_else(|_| std::fs::remove_dir(h.p("Games/Pogue/Windows 9x")).and_then(|()| std::os::unix::fs::symlink(&shm, h.p("Games/Pogue/Windows 9x")))).unwrap();
            std::fs::write(shm.join("Snow.zip"), zip_of(&[("SNOW.EXE", &exe("PE")), ("a/b.dat", b"1")])).unwrap();
            let o = h.command(&["--test-archives", h.p("Games/Pogue/Windows 9x/Snow.zip").to_str().unwrap()]).output().unwrap();
            assert!(o.status.success() && shm.join("Snow/SNOW.EXE").is_file() && shm.join("Snow/a/b.dat").is_file(), "{}", text(&o));
        }
        std::fs::remove_dir_all(&shm).unwrap();
    }
    now(&[], "on the other disk");

    // removed with its files: its folder goes, and what the player has beside it stays
    h.put("Games/Pogue/DOS/mine.txt", b"1");
    let id = std::fs::read_dir(h.p(".local/share/pogue/windows")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string())
        .find(|n| n.starts_with("hills") && n.ends_with(".json")).unwrap();
    let o = h.command(&["--test-remove-game", &format!("win:{}", id.trim_end_matches(".json")), "files", "--go"]).output().unwrap();
    assert!(o.status.success() && !h.p("Games/Pogue/DOS/Hills").exists(), "{}", text(&o));
    assert!(h.p("Games/Pogue/DOS/mine.txt").is_file() && h.p("Games/Pogue/DOS/Dunes/DUNES.EXE").is_file() && h.p("in/Hills (1991).zip").is_file());

    // with a file of the player's in it: that stays
    h.put("Games/Pogue/DOS/Dunes/my notes.txt", b"1");
    let o = h.command(&["--test-remove-game", "win:dunes", "files", "--go"]).output().unwrap();
    assert!(h.p("Games/Pogue/DOS/Dunes/my notes.txt").is_file(), "{}", text(&o));

    // something to install, and a folder of games that isn't there: the player is asked first
    h.put("in/Setup.zip", &zip_of(&[("setup.exe", &exe("PE")), ("data.cab", b"1")]));
    assert!(good(&["in/Setup.zip"]).contains("asks"));
    h.settings(json!({"games_folder": h.p("disk/G").to_str().unwrap()}));
    assert!(good(&["in/Fish.zip"]).contains("asks"));
}
