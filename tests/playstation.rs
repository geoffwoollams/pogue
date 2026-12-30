//! PlayStation games through Pogue's own commands (`--test-ps2-…`, `--run`, `--stop`, `--list-games`), each test in a home of
//! its own, with a small script in place of the three runners and their downloads as files here.
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::ours;

const FAKE: &str = r#"#!/bin/bash
# what the runners do, without a console: a file says what it is in its last lines, and `launch` runs until it is stopped
ME=$(basename "$0"); V=${ME^^}; V=${V//-/_}_DATA; D=${!V}; mkdir -p "$D"; echo "$*" >> "$D/calls"
fail() { echo "$ME: $2" >&2; printf '{"error":{"code":"%s","message":"%s"}}\n' "$1" "$2"; exit 1; }
HDD=$D/rpcs3/dev_hdd0/game
case "$1" in
  info) at=$2; [ -d "$at" ] && [ -f "$at/game" ] && at=$at/game
        printf '['; s=; for f in "$at" "$at"/*; do [ -f "$f" ] || continue; g=$(grep -a '^GAME ' "$f" | tail -n 1); [ -n "$g" ] || continue
          p=$f; [ "$(basename "$f")" = game ] && p=$(dirname "$f"); printf '%s{"path":"%s",%s}' "$s" "$p" "${g#GAME }"; s=,; done; echo ']' ;;
  bios) printf '['; s=; for f in "$2" "$2"/*; do grep -aqs '^BIOS' "$f" || continue
          [ "$(tail -c 4 "$f")" = good ] && u=true || u=false
          printf '%s{"path":"%s","name":"Europe 1.60","id":"0a1b","usable":%s,"files":["%s"]}' "$s" "$f" $u "${f%.*}.nvm"; s=,; done; echo ']'
        [ -n "$s" ] ;;
  firmware) [ -n "$2" ] || { echo null; exit; }
        grep -aqs '^SOFTWARE' "$2" || fail not-firmware "that isn't it"
        echo '{"progress":{"done":1,"total":2}}'; echo '{"progress":null}'; echo 4.93 > "$D/firmware"; echo '{"version":"4.93"}' ;;
  install) grep -aq Broken "$2" && fail not-package "damaged"
        echo '{"progress":{"done":1,"total":2}}'; id=NPUA80001; mkdir -p "$HDD/$id"
        if grep -aq Update "$2"; then printf '{"installed":[{"id":"%s","category":"GD","path":"%s"}]}\n' $id "$HDD/$id"
        else echo 'GAME "name":"Shop game","id":"NPUA80001","kind":"installed"' > "$HDD/$id/game"
             printf '{"installed":[{"id":"%s","category":"HG","path":"%s"}]}\n' $id "$HDD/$id"; fi ;;
  patches) [ "$ME" = ps2-pogue ] && echo '[{"name":"A fix","kind":"fix","default":true},{"name":"Another","default":true},{"name":"Cheat","kind":"cheat","new":[1]}]' || echo '[]' ;;
  controllers) cat "$D/plugged" 2> /dev/null || echo '[]' ;;
  settings) cat "$D/knows" 2> /dev/null || echo '[]' ;;
  launch) echo '{"progress":{"done":1,"total":9}}'; [ -f "$D/slow" ] || echo '{"progress":null}'
          for a; do [ "$n" = 1 ] && cp "$a" "$D/advice"; [ "$a" = --recommended ] && n=1 || n=; done
          trap 'rm -f "$D/running"; exit 0' TERM; touch "$D/running"; while :; do sleep 0.05; done ;;
esac
"#;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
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

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn sha256(p: &Path) -> String {
    run(Command::new("sha256sum").arg(p))[..64].to_string()
}

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

impl Home {
    fn new(name: &str) -> Home {
        use std::os::unix::fs::PermissionsExt;
        let h = Home(std::env::temp_dir().join(format!("pogue-ps-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        for d in ["srv/patches/repo/patches", "run", "games", "Downloads"] {
            std::fs::create_dir_all(h.0.join(d)).unwrap();
        }
        let srv = h.0.join("srv");
        std::fs::set_permissions(h.0.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        for key in ["psx", "ps2", "ps3"] {
            let t = srv.join(key);
            std::fs::create_dir_all(&t).unwrap();
            std::fs::write(t.join(format!("{key}-pogue")), FAKE).unwrap();
            std::fs::set_permissions(t.join(format!("{key}-pogue")), std::fs::Permissions::from_mode(0o755)).unwrap();
            run(Command::new("tar").arg("-cJf").arg(srv.join(format!("{key}.tar"))).arg("-C").arg(t).arg("."));
        }
        std::fs::write(srv.join("patches/repo/patches/SLES-1_00.pnach"), "a patch").unwrap();
        std::fs::write(srv.join("patches/repo/README"), "").unwrap();
        run(Command::new("tar").arg("-czf").arg(srv.join("patches.tar")).arg("-C").arg(srv.join("patches")).arg("repo"));
        std::fs::write(srv.join("PS3UPDAT.PUP"), [&b"SCEUF\0\0\0"[..], &[b'\n'; 200], b"SOFTWARE\n"].concat()).unwrap();
        h.list("psx", &[("runtime", "psx.tar")]);
        h.list("ps2", &[("runtime", "ps2.tar"), ("patches", "patches.tar")]);
        h.list("ps3", &[("runtime", "ps3.tar"), ("firmware", "PS3UPDAT.PUP")]);
        std::fs::write(srv.join("settings"), r#"{"return_code":0,"games":{"BCUS98362":{"config":"Video:\n  Read Color Buffers: true"},"NPUA80001":{"config":"VFS:\n  /host/: /"}}}"#).unwrap();
        let yml = srv.join("yml");
        std::fs::write(&yml, "Version: 1.2\n").unwrap();
        std::fs::write(srv.join("game patches"), format!(r#"{{"return_code":0,"version":"1.2","sha256":"{}","patch":"Version: 1.2\n"}}"#, sha256(&yml))).unwrap();
        h
    }

    fn list(&self, key: &str, parts: &[(&str, &str)]) {
        let srv = self.0.join("srv");
        let all: String = parts.iter().map(|(name, file)| format!("{name} v1 {} 0 {}\n", sha256(&srv.join(file)), srv.join(file).display())).collect();
        std::fs::write(srv.join(format!("{key}.list")), all).unwrap();
    }

    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("LANG", "C").env("POGUE_NO_FOCUS", "1").stdin(Stdio::null());
        let srv = self.0.join("srv");
        for (var, file) in [("PSX_LIST", "psx.list"), ("PS2_LIST", "ps2.list"), ("PS3_LIST", "ps3.list"), ("PS3_SETTINGS", "settings"), ("PS3_PATCHES", "game patches")] {
            c.env(format!("POGUE_TEST_{var}"), srv.join(file));
        }
        c
    }

    fn data(&self, p: &str) -> PathBuf {
        self.0.join(ours(&format!(".local/share/pogue/{p}")))
    }

    /// A disc image of a console's with this said about it.
    fn disc(&self, name: &str, cnf: &str, about: &str) -> String {
        let mut b = vec![0u8; 2048 * 22];
        b[16 * 2048..][..6].copy_from_slice(b"\x01CD001");
        for (at, n) in [(158, 20u32), (166, 2048)] {
            b[16 * 2048 + at..][..4].copy_from_slice(&n.to_le_bytes());
        }
        let file = b"SYSTEM.CNF;1";
        let e = &mut b[20 * 2048..];
        e[0] = 46;
        e[2..6].copy_from_slice(&21u32.to_le_bytes());
        e[10..14].copy_from_slice(&(cnf.len() as u32).to_le_bytes());
        e[32] = file.len() as u8;
        e[33..45].copy_from_slice(file);
        b[21 * 2048..][..cnf.len()].copy_from_slice(cnf.as_bytes());
        b.extend(format!("\nGAME {about}\n").as_bytes());
        self.file(&format!("games/{name}"), &b)
    }

    fn file(&self, name: &str, what: &[u8]) -> String {
        let f = self.0.join(ours(name));
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, what).unwrap();
        f.display().to_string()
    }

    /// Start a game, stop it as the library does, and what the runner was called with.
    fn play(&self, id: &str) -> String {
        let data = self.data(id.split(':').next().unwrap()).join("data");
        let mut game = self.pogue(&["--run", id, "--from-gui"]).spawn().unwrap();
        let until = Instant::now() + Duration::from_secs(15);
        while !data.join("running").exists() {
            assert!(Instant::now() < until, "{id} didn't start: {}", read(self.data(&format!("play/{id}.json"))));
            std::thread::sleep(Duration::from_millis(30));
        }
        run(&mut self.pogue(&["--stop", id]));
        assert!(game.wait().unwrap().success() && !data.join("running").exists());
        read(data.join("calls")).lines().rfind(|l| l.starts_with("launch")).unwrap().to_string()
    }
}

#[test]
fn the_first_playstation() {
    let h = Home::new("one");
    assert!(run(&mut h.pogue(&["--test-psx-setup"])).contains("PlayStation games are ready to be added"));
    let about = |n: u32| format!(r#""name":"Red Alert","id":"SLES-00949","region":"Europe","disc_count":2,"needs_sbi":true,"kind":"{n}""#);
    let (two, one) = (h.disc("b/RA (Disc 2).iso", "BOOT=cdrom:X", &about(2)), h.disc("a/RA (Disc 1).iso", "BOOT=cdrom:X", &about(1)));
    // its discs, one by one
    run(&mut h.pogue(&["--test-psx-add", &two]));
    run(&mut h.pogue(&["--test-psx-add", &one]));
    assert_eq!(run(&mut h.pogue(&["--list-games"])).matches("psx:sles-00949\tRed Alert").count(), 1);
    std::fs::write(h.data("psx/options.json"), r#"{"sles-00949":{"set":{"resolution":"4","gone":"on","show_fps":"on","fast_loading":"sideways"}}}"#).unwrap();
    let said = h.play("psx:sles-00949");
    assert!(said.starts_with(&format!("launch {one} --title Red Alert --disc {one} --disc {two} --set ")), "{said}");
    assert!(said.contains("resolution=4") && said.contains("show_fps=on") && !said.contains("gone") && !said.contains("sideways"), "{said}");
    // removed with its saves, and not the card all games share
    for d in ["cards/SLES-00949", "states/SLES-00949", "cards/shared", "cards/SLES-00950"] {
        std::fs::create_dir_all(h.data("psx/data").join(d)).unwrap();
    }
    run(&mut h.pogue(&["--test-psx-remove", "sles-00949"]));
    let left = |d: &str| h.data("psx/data").join(d).exists();
    assert!(!left("cards/SLES-00949") && !left("states/SLES-00949") && left("cards/shared") && left("cards/SLES-00950") && Path::new(&one).exists());
}

#[test]
fn the_playstation_2_and_its_bios() {
    let h = Home::new("two");
    run(&mut h.pogue(&["--test-ps2-setup"]));
    assert!(h.data("ps2/data/patches/SLES-1_00.pnach").is_file(), "PCSX2's patches");
    let game = h.disc("Futurama.iso", "BOOT2=cdrom0:X", r#""name":"Futurama","id":"SLES-51507","disc_count":1"#);
    // without a BIOS it says so, and doesn't start
    run(&mut h.pogue(&["--test-ps2-add", &game]));
    fails(&mut h.pogue(&["--run", "ps2:sles-51507", "--from-gui"]));
    let record = || read(h.data("play/ps2:sles-51507.json"));
    assert!(record().contains("need the BIOS of a PlayStation 2"), "{}", record());
    assert!(!read(h.data("ps2/data/calls")).contains("launch"));
    // one in the Downloads folder is found when a game is added; a damaged one isn't taken
    let bios = |end: &str| {
        let mut b = vec![0u8; 4 << 20];
        for (i, name) in ["RESET", "ROMDIR", "EXTINFO", "ROMVER"].iter().enumerate() {
            b[0x2700 + i * 16..][..name.len()].copy_from_slice(name.as_bytes());
        }
        b.extend(format!("\nBIOS {end}").as_bytes());
        b
    };
    let bad = h.file("bad/scph.bin", &bios("cut!"));
    let said = fails(&mut h.pogue(&["--test-ps2-add", &bad]));
    assert!(said.contains("this BIOS is damaged or incomplete"), "{said}");
    let mine = h.file("Downloads/scph.bin", &bios("good"));
    h.file("Downloads/scph.nvm", b"the clock");
    let said = run(&mut h.pogue(&["--test-ps2-add", &game]));
    assert!(said.contains("made a copy of its own (Europe 1.60)"), "{said}");
    // Pogue has its own copy, with what belongs to it, and the player's are as they were
    assert!(h.data("ps2/bios/0a1b/scph.bin").is_file() && h.data("ps2/bios/0a1b/scph.nvm").is_file());
    assert!(Path::new(&mine).is_file() && h.0.join("Downloads/scph.nvm").is_file());
    std::fs::remove_file(&mine).unwrap();
    let said = h.play("ps2:sles-51507");
    assert!(said.contains(&format!("--bios {}", h.data("ps2/bios").display())), "{said}");
    // fixes count by themselves, but for one that was turned off; the rest only when it is chosen
    assert!(said.contains("--patch A fix --patch Another") && !said.contains("Cheat"), "{said}");
    std::fs::write(h.data("ps2/options.json"), r#"{"slus-1":{},"sles-51507":{"patches":["Cheat","Gone"],"no_patches":["Another"]}}"#).unwrap();
    let said = h.play("ps2:sles-51507");
    assert!(said.contains("--patch A fix --patch Cheat") && !said.contains("Another") && !said.contains("Gone"), "{said}");
    // dropped, it is taken too
    std::fs::remove_dir_all(h.data("ps2/bios")).unwrap();
    let mine = h.file("else/bios.bin", &bios("good"));
    let said = run(&mut h.pogue(&["--test-ps2-add", &mine]));
    assert!(said.contains("BIOS is in place (Europe 1.60)") && h.data("ps2/bios/0a1b/bios.bin").is_file(), "{said}");
}

#[test]
fn the_playstation_3() {
    let h = Home::new("three");
    // Sony's software is part of the setup, and nothing is ready without it
    let pup = h.0.join("srv/PS3UPDAT.PUP");
    std::fs::rename(&pup, h.0.join("away")).unwrap();
    fails(&mut h.pogue(&["--test-ps3-setup"]));
    std::fs::rename(h.0.join("away"), &pup).unwrap();
    run(&mut h.pogue(&["--test-ps3-setup"]));
    assert!(h.data("ps3/data/firmware").is_file() && h.data("ps3/recommended/settings.json").is_file());
    assert_eq!(read(h.data("ps3/data/patches/patch.yml")), "Version: 1.2\n");
    assert_eq!(std::fs::read_dir(h.0.join(ours(".cache/pogue/ps3"))).unwrap().count(), 1, "only the list stays there");

    // a disc's folder, with a first start that takes long
    let dir = h.0.join("games/LBP3");
    h.file("games/LBP3/PS3_GAME/PARAM.SFO", b"\0PSF");
    h.file("games/LBP3/game", b"GAME \"name\":\"LittleBigPlanet 3\",\"id\":\"BCUS98362\",\"version\":\"01.00\",\"kind\":\"disc\",\"names\":{\"en\":\"LBP 3\"}\n");
    run(&mut h.pogue(&["--test-ps3-add", &dir.display().to_string()]));
    assert!(run(&mut h.pogue(&["--list-games"])).contains("ps3:bcus98362\tLBP 3"));
    std::fs::write(h.data("ps3/data/slow"), "").unwrap();
    let said = h.play("ps3:bcus98362");
    assert!(said.contains("--wait-text Getting the game ready") && said.contains("--recommended"), "{said}");
    assert_eq!(read(h.data("ps3/data/advice")), "Video:\n  Read Color Buffers: true");
    assert!(!h.data("ps3/ready.json").exists(), "it was stopped before it was ready");
    std::fs::remove_file(h.data("ps3/data/slow")).unwrap();
    // without RPCS3's settings, when the player wants that
    std::fs::write(h.data("ps3/options.json"), r#"{"bcus98362":{"no_advice":true}}"#).unwrap();
    assert!(!h.play("ps3:bcus98362").contains("--recommended"));
    assert!(read(h.data("ps3/ready.json")).contains("bcus98362"));

    // packages: a game, something for one, and a damaged one
    let package = |name: &str| h.file(&format!("games/{name}.pkg"), &[&b"\x7fPKG\x80\0\0\x01"[..], &[b'\n'; 200], format!("GAME \"name\":\"{name}\",\"id\":\"NPUA80001\",\"kind\":\"package\"\n").as_bytes()].concat());
    assert!(run(&mut h.pogue(&["--test-ps3-add", &package("Update")])).contains("Update is installed"));
    assert!(!run(&mut h.pogue(&["--list-games"])).contains("npua80001"));
    run(&mut h.pogue(&["--test-ps3-add", &package("Shop")]));
    assert!(run(&mut h.pogue(&["--list-games"])).contains("ps3:npua80001\tShop game"));
    // what was installed is noted, apart from what a game writes there
    let noted = read(h.data("ps3/packages.json"));
    assert!(noted.contains("NPUA80001") && noted.contains("\"game\""), "{noted}");
    assert!(fails(&mut h.pogue(&["--test-ps3-add", &package("Broken")])).contains("this package is damaged"));
    // settings that name a place on this computer aren't used
    assert!(!h.play("ps3:npua80001").contains("--recommended"));

    // an encrypted image without its key
    let locked = h.disc("locked.iso", "", r#""name":"Locked","id":"BCUS00001","kind":"image","key":"missing""#);
    assert!(fails(&mut h.pogue(&["--test-ps3-add", &locked])).contains("its key isn't beside it"));

    // what a game installed goes with it (the test's option asks for that), and another's stays
    let hdd = h.data("ps3/data/rpcs3/dev_hdd0");
    for d in ["game/BCUS98362", "game/BCUS98362_DATA", "home/00000001/savedata/BCUS98362PROFILE", "home/00000001/savedata/NPUA80001"] {
        std::fs::create_dir_all(hdd.join(d)).unwrap();
    }
    run(&mut h.pogue(&["--test-ps3-remove", "bcus98362"]));
    assert_eq!(std::fs::read_dir(hdd.join("game")).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(hdd.join("home/00000001/savedata")).unwrap().count(), 1);
    assert!(dir.join("PS3_GAME/PARAM.SFO").is_file());
}

#[test]
fn on_the_internet_only_where_it_was_chosen() {
    let h = Home::new("internet");
    run(&mut h.pogue(&["--test-ps3-setup"]));
    h.file("games/Lan/PS3_GAME/PARAM.SFO", b"\0PSF");
    h.file("games/Lan/game", b"GAME \"name\":\"Lan\",\"id\":\"BCUS00002\",\"kind\":\"disc\"\n");
    run(&mut h.pogue(&["--test-ps3-add", &h.0.join("games/Lan").display().to_string()]));
    let asked = |own: &str| {
        std::fs::write(h.data("ps3/options.json"), format!(r#"{{"bcus00002":{{{own}}}}}"#)).unwrap();
        let said = h.play("ps3:bcus00002");
        // (playing with others in the local network is never switched off)
        assert!(!said.contains("lan_play"), "{said}");
        said.contains("--set internet=on")
    };
    // (one from before there was this would refuse it)
    assert!(!asked(r#""net":"internet""#));
    std::fs::write(h.data("ps3/data/knows"), r#"[{"name":"internet"}]"#).unwrap();
    assert!(!asked(""));
    assert!(asked(r#""net":"internet""#) && asked(r#""net":"none","net_level":"remote""#));
    assert!(!asked(r#""net":"lan""#) && !asked(r#""net":"none""#));

    // and so is each of several players at one computer
    std::fs::write(h.data("ps3/data/knows"), r#"[{"name":"internet"},{"name":"--only-players"}]"#).unwrap();
    h.file(".config/pogue/settings.json", br#"{"heavy_instances":true}"#);
    std::fs::write(h.data("ps3/data/plugged"), r#"[{"id":"0300","name":"Pad"}]"#).unwrap();
    let share = h.file("share", br#"#!/usr/bin/env python3
import json, os, signal, subprocess, sys
all = []
signal.signal(signal.SIGTERM, lambda *_: [p.terminate() for p in all])
for i in json.load(sys.stdin)["instances"]:
    all.append(subprocess.Popen(i["command"], env={k: v for k, v in {**os.environ, **i["env"]}.items() if v is not None}, stdout=subprocess.DEVNULL))
for n, p in enumerate(all):
    print(json.dumps({"instance": n, "code": p.wait(), "signal": None}), flush=True)
"#);
    run(Command::new("chmod").args(["+x", &share]));
    for (own, on) in [(r#""net":"internet""#, true), ("", false)] {
        std::fs::write(h.data("ps3/options.json"), format!(r#"{{"bcus00002":{{{own}}}}}"#)).unwrap();
        let mut game = h.pogue(&["--run", "ps3:bcus00002", "--from-gui"]).env("POGUE_SEVERAL", "").env("POGUE_TEST_SHARE", &share).spawn().unwrap();
        let copies = [h.data("ps3/data"), h.data("ps3/data-2")];
        let until = Instant::now() + Duration::from_secs(15);
        while !copies.iter().all(|d| d.join("running").exists()) {
            assert!(Instant::now() < until, "they didn't start: {}", read(h.data("play/ps3:bcus00002.json")));
            std::thread::sleep(Duration::from_millis(30));
        }
        run(&mut h.pogue(&["--stop", "ps3:bcus00002"]));
        assert!(game.wait().unwrap().success());
        for d in copies {
            let said = read(d.join("calls")).lines().rfind(|l| l.starts_with("launch")).unwrap().to_string();
            assert_eq!(said.contains("--set internet=on"), on, "{said}");
        }
    }
}

/// A PARAM.SFO with a version in it.
fn sfo(version: &str) -> Vec<u8> {
    let numbers = |n: &[u32]| n.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
    [&b"\0PSF"[..], &numbers(&[0x101, 36, 44, 1, 0x0204_0000, 6, 8, 0]), b"APP_VER\0", version.as_bytes(), b"\0"].concat()
}

/// A game goes to another computer with what was installed for it on the console's hard disk, and with nothing a player or
/// the game itself wrote there.
#[test]
fn what_is_on_the_consoles_disk_goes_along() {
    let (h, to) = (Home::new("disk-from"), Home::new("disk-to"));
    for h in [&h, &to] {
        run(&mut h.pogue(&["--test-ps3-setup"]));
    }
    h.file("games/Kites/PS3_GAME/PARAM.SFO", b"\0PSF");
    h.file("games/Kites/game", b"GAME \"name\":\"Kites\",\"id\":\"BCUS98362\",\"kind\":\"disc\"\n");
    run(&mut h.pogue(&["--test-ps3-add", &h.0.join("games/Kites").display().to_string()]));
    let shop = h.file("games/Shop.pkg", &[&b"\x7fPKG\x80\0\0\x01"[..], &[b'\n'; 200], b"GAME \"name\":\"Shop\",\"id\":\"NPUA80001\",\"kind\":\"package\"\n"].concat());
    run(&mut h.pogue(&["--test-ps3-add", &shop]));
    const HDD: &str = ".local/share/pogue/ps3/data/rpcs3/dev_hdd0";
    h.file(&format!("{HDD}/game/BCUS98362/PARAM.SFO"), &sfo("01.05"));
    h.file(&format!("{HDD}/game/BCUS98362/USRDIR/EBOOT.BIN"), b"the update");
    h.file(&format!("{HDD}/game/BCUS98362/USRDIR/diary"), b"written by the game");
    h.file(&format!("{HDD}/game/BCUS98362_DATA/x"), b"written by the game");
    h.file(&format!("{HDD}/home/00000001/savedata/BCUS98362A/PARAM.SFO"), b"a save");
    h.file(&format!("{HDD}/home/00000001/localusername"), b"kirihau");
    let mut noted: serde_json::Value = serde_json::from_str(&read(h.data("ps3/packages.json"))).unwrap();
    noted["BCUS98362"] = serde_json::json!({ "PARAM.SFO": [1, 1, 1], "USRDIR/EBOOT.BIN": [1, 1, 1], "../../home/00000001/localusername": [1, 1, 1] });
    std::fs::write(h.data("ps3/packages.json"), noted.to_string()).unwrap();
    std::fs::write(h.data("ps3/options.json"), r#"{"bcus98362":{"no_advice":true}}"#).unwrap();
    let bundle = h.0.join("a.pogue").display().to_string();
    run(&mut h.pogue(&["--bundle", &bundle, "ps3:bcus98362", "ps3:npua80001"]));
    let mut z = zip::ZipArchive::new(std::fs::File::open(&bundle).unwrap()).unwrap();
    let names: Vec<String> = (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().into_owned()).collect();
    assert!(!names.iter().any(|n| ["diary", "home", "_DATA", ".."].iter().any(|w| n.contains(w))), "{names:?}");
    // there: an older update makes way, and what was written beside it stays
    to.file(&format!("{HDD}/game/BCUS98362/PARAM.SFO"), &sfo("01.02"));
    to.file(&format!("{HDD}/game/BCUS98362/USRDIR/mine"), b"mine");
    std::fs::write(to.data("ps3/packages.json"), r#"{"BCUS98362":{"PARAM.SFO":[1,1,1]}}"#).unwrap();
    run(&mut to.pogue(&["--test-unbundle", &bundle]));
    let games = run(&mut to.pogue(&["--list-games"]));
    assert!(games.contains("ps3:bcus98362") && games.contains("ps3:npua80001\tShop game"), "{games}");
    let hdd = to.0.join(ours(HDD));
    assert_eq!((read(hdd.join("game/BCUS98362/USRDIR/EBOOT.BIN")).as_str(), read(hdd.join("game/BCUS98362/USRDIR/mine")).as_str()), ("the update", "mine"));
    assert!(read(to.data("ps3/packages.json")).contains("USRDIR/EBOOT.BIN") && !read(to.data("ps3/packages.json")).contains("mine"));
    assert!(!hdd.join("home").exists() && !to.data("ps3/data/.coming").exists());
    assert!(!to.play("ps3:bcus98362").contains("--recommended"), "it is set up as it was");
    to.play("ps3:npua80001");
    // a newer one stays
    to.file(&format!("{HDD}/game/BCUS98362/PARAM.SFO"), &sfo("01.09"));
    to.file(&format!("{HDD}/game/BCUS98362/USRDIR/EBOOT.BIN"), b"a newer one");
    run(&mut to.pogue(&["--test-unbundle", &bundle]));
    assert_eq!(read(hdd.join("game/BCUS98362/USRDIR/EBOOT.BIN")), "a newer one");
    // a folder there that nothing noted is the player's: it stays
    let own = Home::new("disk-own");
    run(&mut own.pogue(&["--test-ps3-setup"]));
    own.file(&format!("{HDD}/game/BCUS98362/PARAM.SFO"), &sfo("01.00"));
    own.file(&format!("{HDD}/game/BCUS98362/USRDIR/EBOOT.BIN"), b"mine");
    run(&mut own.pogue(&["--test-unbundle", &bundle]));
    assert_eq!(read(own.0.join(ours(HDD)).join("game/BCUS98362/USRDIR/EBOOT.BIN")), "mine");
    assert!(own.0.join(ours(HDD)).join("game/NPUA80001").is_dir(), "the other one came");
    // a bundle made by somebody else with another game's files, or with a save in it, is refused
    let other = h.0.join("other.pogue").display().to_string();
    std::fs::copy(&bundle, &other).unwrap();
    let mut z = zip::ZipWriter::new_append(std::fs::File::options().read(true).write(true).open(&other).unwrap()).unwrap();
    z.start_file("games/0/disk/rpcs3/dev_hdd0/game/BLES00001/USRDIR/EBOOT.BIN", zip::write::SimpleFileOptions::default()).unwrap();
    z.finish().unwrap();
    assert!(fails(&mut own.pogue(&["--test-unbundle", &other])).contains("can't be put anywhere safe"));
    assert!(!own.0.join(ours(HDD)).join("game/BLES00001").exists());
    let mut z = zip::ZipWriter::new_append(std::fs::File::options().read(true).write(true).open(&bundle).unwrap()).unwrap();
    z.start_file("games/0/disk/rpcs3/dev_hdd0/home/00000001/savedata/X/x", zip::write::SimpleFileOptions::default()).unwrap();
    z.finish().unwrap();
    assert!(fails(&mut to.pogue(&["--test-unbundle", &bundle])).contains("can't be put anywhere safe"));
    assert!(!hdd.join("home").exists() && !to.data("ps3/data/.coming").exists());
    // a bought game's licence stays where it is, and the game says so
    h.file(&format!("{HDD}/home/00000001/exdata/UP0001-NPUA80001_00-0000000000000000.rap"), b"0123456789abcdef");
    let all: serde_json::Value = serde_json::from_str(&run(&mut h.pogue(&["--games-for-stations"]))).unwrap();
    let why = |id: &str| all.as_array().unwrap().iter().find(|g| g["id"] == id).unwrap()["why"].clone();
    assert!(why("ps3:npua80001").as_str().unwrap().contains("licence") && why("ps3:bcus98362").is_null(), "{all}");
}

#[test]
fn without_the_makers_servers() {
    let h = Home::new("servers");
    // PCSX2's patches and RPCS3's settings can't be got: the consoles are set up without them
    for f in ["patches.tar", "settings", "game patches"] {
        std::fs::remove_file(h.0.join("srv").join(f)).unwrap();
    }
    run(&mut h.pogue(&["--test-ps2-setup"]));
    run(&mut h.pogue(&["--test-ps3-setup"]));
    assert!(!h.data("ps2/data/patches").exists() && !h.data("ps3/recommended/settings.json").exists());
    h.file("games/LBP3/PS3_GAME/PARAM.SFO", b"\0PSF");
    h.file("games/LBP3/game", b"GAME \"name\":\"LittleBigPlanet 3\",\"id\":\"BCUS98362\",\"kind\":\"disc\"\n");
    run(&mut h.pogue(&["--test-ps3-add", &h.0.join("games/LBP3").display().to_string()]));
    assert!(!h.play("ps3:bcus98362").contains("--recommended"));
    // got a while ago, and something else is there now: the last ones are used
    std::fs::create_dir_all(h.data("ps3/recommended")).unwrap();
    std::fs::write(h.data("ps3/recommended/settings.json"), r#"{"games":{"BCUS98362":{"config":"Core:\n  PPU Threads: 2"}}}"#).unwrap();
    std::fs::write(h.data("ps3/fetched.json"), r#"{"settings":{"at":1000,"tried":1000},"patches":{"at":1000,"tried":1000}}"#).unwrap();
    for bad in ["<html>", r#"{"return_code":-1}"#, r#"{"return_code":0,"games":{},"patch":"x","sha256":"00"}"#] {
        for f in ["settings", "game patches"] {
            std::fs::write(h.0.join("srv").join(f), bad).unwrap();
        }
        assert!(h.play("ps3:bcus98362").contains("--recommended"));
        assert_eq!(read(h.data("ps3/data/advice")), "Core:\n  PPU Threads: 2");
        assert!(!h.data("ps3/data/patches/patch.yml").exists());
        std::fs::write(h.data("ps3/fetched.json"), "{}").unwrap();
    }
}

/// The settings and patches from the list, in place of the addresses that change: only an entry has to be added.
#[test]
fn packs_of_our_own() {
    let h = Home::new("packs");
    run(&mut h.pogue(&["--test-ps3-setup"]));
    let srv = h.0.join("srv");
    for (pack, file, what) in [("settings", "settings.json", r#"{"games":{"BCUS98362":{"config":"Core:\n  PPU Threads: 4"}}}"#), ("patches", "patch.yml", "ours")] {
        h.file(&format!("srv/our-{pack}/{file}"), what.as_bytes());
        run(Command::new("tar").arg("-czf").arg(srv.join(format!("our-{pack}.tar.gz"))).arg("-C").arg(srv.join(format!("our-{pack}"))).arg("."));
    }
    let all = [("runtime", "ps3.tar"), ("firmware", "PS3UPDAT.PUP"), ("settings", "our-settings.tar.gz"), ("patches", "our-patches.tar.gz")];
    h.list("ps3", &all);
    run(&mut h.pogue(&["--test-ps3-setup"]));
    let ours = || read(h.data("ps3/recommended/settings.json")).contains("PPU Threads: 4") && read(h.data("ps3/data/patches/patch.yml")) == "ours";
    assert!(ours());
    // the addresses aren't asked any more
    std::fs::write(h.data("ps3/fetched.json"), "{}").unwrap();
    h.file("games/LBP3/PS3_GAME/PARAM.SFO", b"\0PSF");
    h.file("games/LBP3/game", b"GAME \"name\":\"LittleBigPlanet 3\",\"id\":\"BCUS98362\",\"kind\":\"disc\"\n");
    run(&mut h.pogue(&["--test-ps3-add", &h.0.join("games/LBP3").display().to_string()]));
    h.play("ps3:bcus98362");
    assert_eq!((ours(), read(h.data("ps3/fetched.json")).as_str(), read(h.data("ps3/data/advice")).as_str()), (true, "{}", "Core:\n  PPU Threads: 4"));
    // a newer one that can't be got: the last good one stays
    std::fs::write(srv.join("our-patches.tar.gz"), "newer").unwrap();
    h.list("ps3", &all);
    std::fs::write(srv.join("our-patches.tar.gz"), "<html>").unwrap();
    let said = run(&mut h.pogue(&["--test-ps3-setup"]));
    assert!(ours() && said.contains("The game patches can't be downloaded at the moment"), "{said}");
}

#[test]
fn the_offline_installers_files_need_no_internet() {
    let h = Home::new("offline");
    let (cache, srv) = (h.0.join(ours(".cache/pogue/ps3")), h.0.join("srv"));
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("downloads_ps3.txt"), read(srv.join("ps3.list")).replace(&srv.display().to_string(), "/nowhere")).unwrap();
    for f in ["ps3.tar", "PS3UPDAT.PUP"] {
        std::fs::copy(srv.join(f), cache.join(sha256(&srv.join(f)))).unwrap();
    }
    // (what the installer leaves of RPCS3's)
    std::fs::rename(srv.join("settings"), cache.join("live-settings.json")).unwrap();
    std::fs::rename(srv.join("game patches"), cache.join("live-patches.json")).unwrap();
    std::fs::remove_file(srv.join("ps3.list")).unwrap();
    run(&mut h.pogue(&["--test-ps3-setup"]));
    assert!(h.data("ps3/runtime/ps3-pogue").is_file() && h.data("ps3/data/firmware").is_file());
    assert!(h.data("ps3/recommended/settings.json").is_file() && h.data("ps3/data/patches/patch.yml").is_file());
}

#[test]
fn each_console_is_told_by_its_discs() {
    let h = Home::new("told");
    let all = [h.disc("a.iso", "BOOT=cdrom:X", "x"), h.disc("b.iso", "BOOT2=cdrom0:X", "x"), h.0.join("srv/PS3UPDAT.PUP").display().to_string()];
    let o = run(&mut h.pogue(&["--test-consoles", &all[0], &all[1], &all[2]]));
    let said: Vec<&str> = o.lines().filter_map(|l| l.split('\t').next()).collect();
    assert_eq!(said, ["Games([Psx])", "Games([Ps2])", "Firmware"], "{o}");
}
