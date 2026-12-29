//! What games may reach, through Pogue's own commands: each test in a home of its own, with small scripts in place of Wine and of a
//! launcher. Nothing is sent that would leave the computer.
#![cfg(target_arch = "x86_64")]
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{ours, playable};

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(at: PathBuf, text: impl AsRef<[u8]>) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
}

fn script(at: PathBuf, text: &str) {
    write(at.clone(), format!("#!/bin/bash\n{text}"));
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Notes what it was told, and what it reaches where it is limited (an address of nobody's, and this computer).
const NOTE: &str = r#"note() {
  said="net=$WINE_UWP_NET block=$WINE_UWP_BLOCK_NET limit=$POGUE_NET"
  if [ -n "$POGUE_NET" ]; then
    for a in 192.0.2.1 127.0.0.1; do
      if e=$( { echo x > /dev/udp/$a/9; } 2>&1 ); then said+=" $a"; else case "$e" in *unreachable*) ;; *) said+=" $a:$e" ;; esac; fi
    done
  fi
  echo "$said" > "$HOME/ran"
}
"#;

impl Home {
    fn new(name: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-network-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        std::fs::create_dir_all(h.0.join("run")).unwrap();
        let ours = h.0.join("ours");
        let prefix = "P=$WINEPREFIX; mkdir -p \"$P/drive_c/windows\" \"$P/drive_c/users/$USER\"; [ -e \"$P/system.reg\" ] || echo 'WINE REGISTRY Version 2' > \"$P/system.reg\"\n";
        script(ours.join("bin/wine"), &format!("{NOTE}{prefix}for a; do case \"$a\" in *.exe) note ;; esac; done\n"));
        script(ours.join("bin/wineboot"), prefix);
        script(ours.join("bin/wineserver"), "[ \"$1\" != stay ] || while [ -e \"$HOME/stay\" ]; do sleep 0.05; done\n");
        script(ours.join("share/wine/uwp/uwptool.py"), "");
        // what a 64-bit Windows program begins with
        let mut b = vec![0u8; 1024];
        b[..2].copy_from_slice(b"MZ");
        b[0x3c] = 0x40;
        b[0x40..0x46].copy_from_slice(b"PE\0\0\x64\x86");
        b[0x58..0x5a].copy_from_slice(&[0x0b, 0x02]);
        write(h.0.join(playable("games/Kye/Kye.exe")), b);
        h.game(json!({}));
        h
    }

    fn prefix(&self) -> PathBuf {
        self.0.join(playable("prefix"))
    }

    fn game(&self, more: Value) {
        let mut g = json!({ "id": "kye", "title": "Kye", "exe": self.0.join(playable("games/Kye/Kye.exe")), "prefix": self.prefix(), "kind": "Windows", "runner": "WinePogue" });
        g.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        write(self.0.join(ours(".local/share/pogue/windows/kye.json")), g.to_string());
    }

    fn settings(&self, s: Value) {
        write(self.0.join(ours(".config/pogue/settings.json")), s.to_string());
    }

    /// Whether the wine-pogue there keeps games to the local network by itself.
    fn knows(&self, it: bool) {
        write(self.0.join("ours/share/wine/uwp/runner"), if it { "web electron\nnet lan\n" } else { "web electron\n" });
    }

    fn run(&self, id: &str) -> Output {
        let _ = std::fs::remove_file(self.0.join("ran"));
        Command::new(env!("CARGO_BIN_EXE_pogue")).args(["--run", id, "--from-gui"]).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", format!("{}:{}", self.0.join("bin").display(), std::env::var("PATH").unwrap()))
            .env("HOME", &self.0).env("USER", "player").env("XDG_RUNTIME_DIR", self.0.join("run")).env("LANG", "C").env("POGUE_NO_FOCUS", "1")
            .env("WINE_UWP_DIR", self.0.join("ours")).stdin(Stdio::null()).output().unwrap()
    }

    /// Play it: what it noted, or why it didn't start.
    fn play(&self, id: &str) -> String {
        let o = self.run(id);
        std::fs::read_to_string(self.0.join("ran")).map(|s| s.trim().to_string()).unwrap_or_else(|_| {
            let record = std::fs::read(self.0.join(ours(".local/share/pogue/play")).join(format!("{id}.json"))).unwrap_or_else(|e| panic!("{e}: {o:?}"));
            assert!(!o.status.success());
            serde_json::from_slice::<Value>(&record).unwrap()["last_error"].as_str().unwrap_or("").to_string()
        })
    }
}

#[test]
fn a_windows_game() {
    let h = Home::new("windows");
    let play = || h.play("win:kye");
    // nothing chosen: nothing changes
    h.knows(false);
    assert_eq!(play(), "net= block= limit=");
    // a wine-pogue that knows it does it by itself, one that doesn't is limited from outside
    h.settings(json!({ "games_net": "lan" }));
    assert_eq!(play(), "net=lan block= limit=lan 127.0.0.1");
    h.knows(true);
    assert_eq!(play(), "net=lan block= limit=");
    // the game's own choice comes first
    h.game(json!({ "net": "internet" }));
    assert_eq!(play(), "net= block= limit=");
    h.game(json!({ "net": "none" }));
    assert_eq!(play(), "net= block=1 limit=");
    h.settings(json!({}));
    h.game(json!({ "net": "lan" }));
    assert_eq!(play(), "net=lan block= limit=");
    // DOSBox isn't one of Wine's programs
    h.game(json!({ "net": "lan", "kind": "Win3x" }));
    assert_eq!(play(), "net=lan block= limit=lan 127.0.0.1");
    // written by a Pogue to come
    h.game(json!({ "net": "tomorrow" }));
    assert_eq!(play(), "net= block= limit=");
}

/// The internet, and nothing local. An older Pogue finds "none" where this one finds the level.
#[test]
fn internet_only() {
    let h = Home::new("remote");
    let play = || h.play("win:kye");
    let limited = |said: String| assert!(said.starts_with("net=remote block= limit=remote") && !said.ends_with(" 127.0.0.1"), "{said}");
    for (settings, game) in [(json!({ "games_net": "none", "games_net_level": "remote" }), json!({})), (json!({ "games_net": "remote" }), json!({})),
        (json!({ "runners_net": { "wine-pogue": "none" }, "runners_net_level": { "wine-pogue": "remote" } }), json!({})),
        (json!({}), json!({ "net": "none", "net_level": "remote" })), (json!({}), json!({ "net": "remote" }))] {
        h.settings(settings);
        h.game(game);
        // one that only knows the local network is limited from outside
        for knows in [false, true] {
            h.knows(knows);
            limited(play());
        }
        write(h.0.join("ours/share/wine/uwp/runner"), "net lan\nnet remote\n");
        assert_eq!(play(), "net=remote block= limit=");
    }
    h.game(json!({ "net": "remote", "kind": "Win3x" }));
    limited(play());
    // chosen again with an older Pogue, which leaves out what it doesn't know
    h.game(json!({ "net": "lan" }));
    assert_eq!(play(), "net=lan block= limit=");
}

#[test]
fn what_games_run_on_has_a_level_too() {
    let h = Home::new("runner");
    h.knows(true);
    let play = || h.play("win:kye");
    h.settings(json!({ "games_net": "lan", "runners_net": { "wine-pogue": "none", "dos": "internet", "android": "none" } }));
    assert_eq!(play(), "net= block=1 limit=");
    // the game's own still comes first
    h.game(json!({ "net": "internet" }));
    assert_eq!(play(), "net= block= limit=");
    h.game(json!({ "kind": "Win3x" }));
    assert_eq!(play(), "net= block= limit=");
    // one without a choice, and a word of a Pogue to come, are as for all games
    h.settings(json!({ "games_net": "lan", "runners_net": { "wine-pogue": "none", "dos": "tomorrow" } }));
    assert_eq!(play(), "net=lan block= limit=lan 127.0.0.1");
    h.game(json!({}));
    h.settings(json!({ "games_net": "lan", "runners_net": { "dos": "none" } }));
    assert_eq!(play(), "net=lan block= limit=");
    // settings that can't be read may have kept it from the network
    for bad in ["", "{\"games_net\":\"lan\"", "{\"runners_net\":[]}", "{\"games_net\":5}"] {
        write(h.0.join(ours(".config/pogue/settings.json")), bad);
        assert_eq!(play(), "net= block=1 limit=", "{bad}");
    }
    h.game(json!({ "net": "internet" }));
    assert_eq!(play(), "net= block= limit=");
}

#[test]
fn a_prefix_in_use_at_another_level() {
    let h = Home::new("server");
    h.knows(false);
    assert_eq!(h.play("win:kye"), "net= block= limit=");
    write(h.0.join("stay"), "");
    let mut server = Command::new(h.0.join("ours/bin/wineserver")).arg("stay").env("HOME", &h.0).env("WINEPREFIX", h.prefix()).spawn().unwrap();
    // a game goes beside one of its own level, and isn't started beside another
    assert_eq!(h.play("win:kye"), "net= block= limit=");
    h.settings(json!({ "games_net": "none" }));
    h.game(json!({ "kind": "Win3x" }));
    let begun = Instant::now();
    let why = h.play("win:kye");
    assert!(why.contains("Another game in the same prefix"), "{why} {:?}", begun.elapsed());
    // one that ends meanwhile is waited for
    let stay = h.0.join("stay");
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        std::fs::remove_file(stay).unwrap();
    });
    // (its zombie is this test's: it has no environment any more)
    assert_eq!(h.play("win:kye"), "net= block=1 limit=none 127.0.0.1");
    server.wait().unwrap();
}

#[test]
fn a_launchers_game() {
    let h = Home::new("launcher");
    let steam: &Path = &h.0.join(ours(".local/share/Steam"));
    write(steam.join("steamapps/appmanifest_90000001.acf"),
          "\"AppState\"\n{\n\t\"appid\"\t\t\"90000001\"\n\t\"name\"\t\t\"Kites\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Kites\"\n}\n");
    std::fs::create_dir_all(steam.join("steamapps/common/Kites")).unwrap();
    script(h.0.join("bin/steam"), &format!("{NOTE}note\n"));
    h.settings(json!({ "games_net": "lan" }));
    let why = h.play("steam:90000001");
    assert!(why.contains("Steam starts this game itself") && why.contains("Local network only"), "{why}");
    assert!(!h.0.join("ran").exists());
}
