//! Which runner a Windows game begins on and stays on, through Pogue's own commands: each test in a home of its own, with small
//! scripts in place of wine-pogue and GE-Proton that note what they are asked to run.
#![cfg(target_arch = "x86_64")]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

mod common;
use common::{ours, playable};

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn script(at: &Path, text: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, format!("#!/bin/bash\n{text}")).unwrap();
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn out(c: &mut Command) -> String {
    let o = c.output().unwrap();
    assert!(o.status.success(), "{c:?}: {o:?}");
    String::from_utf8_lossy(&o.stdout).to_string()
}

/// What a 64-bit Windows program begins with.
fn program() -> Vec<u8> {
    let mut b = vec![0u8; 1024];
    b[..2].copy_from_slice(b"MZ");
    b[0x3c] = 0x40;
    b[0x40..0x46].copy_from_slice(b"PE\0\0\x64\x86");
    b[0x58..0x5a].copy_from_slice(&[0x0b, 0x02]);
    b
}

const PREFIX: &str = "mkdir -p \"$P/drive_c/windows\" \"$P/drive_c/users/$USER\"; [ -e \"$P/system.reg\" ] || echo 'WINE REGISTRY Version 2' > \"$P/system.reg\"\n";

impl Home {
    fn new(name: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-default-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        for d in ["run", ".config/pogue", ".local/share/pogue/windows"].map(|d| ours(d)) {
            std::fs::create_dir_all(h.0.join(d)).unwrap();
        }
        let ours = h.0.join("ours");
        script(&ours.join("bin/wine"), &format!("P=$WINEPREFIX; {PREFIX}for a; do case \"$a\" in *.exe) echo \"wine-pogue ${{a##*/}}\" >> \"$HOME/ran\" ;; esac; done\n"));
        script(&ours.join("bin/wineboot"), &format!("P=$WINEPREFIX; {PREFIX}"));
        script(&ours.join("bin/wineserver"), "");
        script(&ours.join("share/wine/uwp/uwptool.py"), "");
        // what GE-Proton is made of, as it is downloaded
        let srv = h.0.join("srv");
        script(&srv.join("GE/proton"), &format!("P=$STEAM_COMPAT_DATA_PATH/pfx; {PREFIX}for a; do case \"$a\" in *.exe) echo \"ge-proton ${{a##*/}}\" >> \"$HOME/ran\" ;; esac; done\n"));
        script(&srv.join("GE/files/bin/wineserver"), "");
        script(&srv.join("RT/_v2-entry-point"), "while [ \"$1\" != -- ]; do shift; done; shift; exec \"$@\"\n");
        let mut list = String::new();
        for (name, top) in [("ge-proton", "GE"), ("steamrt4", "RT")] {
            let file = srv.join(format!("{name}.tar.xz"));
            out(Command::new("tar").arg("-cJf").arg(&file).arg("-C").arg(&srv).arg(top));
            list += &format!("{name} 1 {} 0 {}\n", &out(Command::new("sha256sum").arg(&file))[..64], file.display());
        }
        // (without the internet: the list that is known, and nothing where it says)
        std::fs::write(srv.join("none"), list.replace(".tar.xz", ".gone")).unwrap();
        std::fs::write(srv.join("list"), list).unwrap();
        h
    }

    fn data(&self, p: &str) -> PathBuf {
        self.0.join(ours(&format!(".local/share/pogue/{p}")))
    }

    /// `list`: what can be downloaded, by its name in srv/ ("none": there is nothing to be had).
    fn pogue(&self, list: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_pogue")).args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("USER", "player")
            .env("XDG_RUNTIME_DIR", self.0.join("run")).env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("WINE_UWP_DIR", self.0.join("ours"))
            .env("POGUE_TEST_RUNNERS_LIST", self.0.join("srv").join(list)).stdin(Stdio::null()).output().unwrap()
    }

    fn ticked(&self, on: bool) {
        std::fs::write(self.0.join(ours(".config/pogue/settings.json")), format!(r#"{{"ge_proton_by_default":{on}}}"#)).unwrap();
    }

    /// A game in a folder of its own, with this more in its file.
    fn game(&self, id: &str, more: serde_json::Value) {
        self.game_at(id, &self.0.join(playable(&format!("games/{id}/{id}.exe"))), more);
    }
    fn game_at(&self, id: &str, exe: &Path, more: serde_json::Value) {
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(exe, program()).unwrap();
        let mut g = serde_json::json!({ "id": id, "title": id, "exe": exe, "prefix": self.data(&format!("prefixes/apps/{id}")), "kind": "Windows", "runner": "WinePogue" });
        g.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        std::fs::write(self.data(&format!("windows/{id}.json")), g.to_string()).unwrap();
    }

    fn began_on(&self, id: &str) -> String {
        let g: serde_json::Value = serde_json::from_slice(&std::fs::read(self.data(&format!("windows/{id}.json"))).unwrap()).unwrap();
        g["began_on"].as_str().unwrap_or("").to_string()
    }

    /// Play it: what it ran on.
    fn play(&self, id: &str) -> String {
        let _ = std::fs::remove_file(self.0.join("ran"));
        let o = self.pogue("none", &["--run", &format!("win:{id}"), "--from-gui"]);
        let ran = std::fs::read_to_string(self.0.join("ran")).unwrap_or_default();
        let ran = ran.lines().find_map(|l| l.strip_suffix(&format!(" {id}.exe")));
        ran.unwrap_or_else(|| {
            let logs = std::fs::read_dir(self.data("logs")).into_iter().flatten().flatten().filter_map(|f| std::fs::read_to_string(f.path()).ok()).collect::<String>();
            panic!("{id} didn't run: {o:?}\n{logs}")
        }).to_string()
    }
}

#[test]
fn games_begin_on_it_and_stay_where_they_began() {
    let h = Home::new("begin");
    let none = || serde_json::json!({});
    for id in ["before", "during", "after", "later", "last"] {
        h.game(id, none());
    }
    h.game("ours", serde_json::json!({ "runner_family": "wine-pogue" }));
    h.game("theirs", serde_json::json!({ "runner_family": "ge-proton" }));
    // one from before games noted it, set up by its installer or played already
    h.game_at("installed", &h.data("prefixes/apps/installed/drive_c/Kites/installed.exe"), none());
    h.game("played", none());
    std::fs::create_dir_all(h.data("play")).unwrap();
    std::fs::write(h.data("play/win:played.json"), r#"{"sessions":1,"seconds":60}"#).unwrap();

    // off by default
    assert_eq!((h.play("before"), h.began_on("before")), ("wine-pogue".into(), "wine-pogue".into()));

    // ticked, without the internet: nothing breaks, and nothing is held up
    h.ticked(true);
    assert!(!h.pogue("none", &["--test-runner", "get", "ge-proton"]).status.success());
    assert_eq!((h.play("during"), h.began_on("during")), ("wine-pogue".into(), "wine-pogue".into()));
    // a file that isn't the right one is not taken either
    let list = std::fs::read_to_string(h.0.join("srv/list")).unwrap();
    std::fs::write(h.0.join("srv/wrong"), list.replace(" 1 ", " 1 0000").split_inclusive('\n').map(|l| {
        let mut f: Vec<String> = l.split(' ').map(String::from).collect();
        f[2].truncate(64);
        f.join(" ")
    }).collect::<String>()).unwrap();
    assert!(!h.pogue("wrong", &["--test-runner", "get", "ge-proton"]).status.success());
    assert!(!h.data("wine-runners/ge-proton-1").exists());

    // Pogue looks for updates: it comes, though there was none to update
    let o = h.pogue("list", &["--test-runner", "update"]);
    assert!(o.status.success() && h.data("wine-runners/ge-proton-1/proton").is_file(), "{o:?}");
    assert_eq!((h.play("after"), h.began_on("after")), ("ge-proton".into(), "ge-proton".into()));
    for id in ["before", "during", "installed", "played", "ours"] {
        assert_eq!(h.play(id), "wine-pogue", "{id}");
    }
    assert_eq!(h.play("theirs"), "ge-proton");
    // what was chosen is the player's: nothing is noted beside it
    assert_eq!((h.began_on("ours"), h.began_on("theirs")), (String::new(), String::new()));

    // unticked: the same the other way round, and nothing is deleted
    h.ticked(false);
    assert_eq!((h.play("later"), h.play("after")), ("wine-pogue".into(), "ge-proton".into()));
    h.ticked(true);
    assert_eq!((h.play("later"), h.play("last")), ("wine-pogue".into(), "ge-proton".into()));

    // removed: its games run on wine-pogue, and are back on it once it is
    assert!(h.pogue("list", &["--test-runner", "remove", "ge-proton"]).status.success());
    assert_eq!((h.play("after"), h.began_on("after")), ("wine-pogue".into(), "ge-proton".into()));
    assert!(h.pogue("list", &["--test-runner", "get", "ge-proton"]).status.success());
    assert_eq!(h.play("after"), "ge-proton");
}

/// Nothing is looked for while the box isn't ticked.
#[test]
fn nothing_comes_unasked() {
    let h = Home::new("unasked");
    let o = h.pogue("list", &["--test-runner", "update"]);
    assert!(o.status.success() && !h.data("wine-runners").join("ge-proton-1").exists(), "{o:?}");
}

/// An installer runs on what its game will.
#[test]
fn an_installer_runs_on_the_same() {
    let h = Home::new("installer");
    h.ticked(true);
    assert!(h.pogue("list", &["--test-runner", "get", "ge-proton"]).status.success());
    let setup = h.0.join("setup.exe");
    std::fs::write(&setup, program()).unwrap();
    for (more, on) in [(None, "ge-proton"), (Some("wine-pogue"), "wine-pogue")] {
        let _ = std::fs::remove_file(h.0.join("ran"));
        let prefix = h.data(&format!("prefixes/apps/{on}"));
        let mut args = vec!["--test-win-install", setup.to_str().unwrap(), prefix.to_str().unwrap()];
        args.extend(more);
        let o = h.pogue("none", &args);
        let said = String::from_utf8_lossy(&o.stdout).to_string();
        assert_eq!(std::fs::read_to_string(h.0.join("ran")).unwrap_or_default(), format!("{on} setup.exe\n"), "{o:?}");
        assert!(said.contains(&format!("began on: {}", if more.is_none() { "Some(\"ge-proton\")" } else { "None" })), "{said}");
    }
}
