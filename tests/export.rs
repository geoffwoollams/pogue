//! Standalone copies of Windows games through Pogue's own command, each test in a home of its own, with small scripts in place
//! of Wine: whether a copy has the .NET its game needs, and starts with it.
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

mod common;
use common::ours;

/// Notes what it was started with, and installs Wine Mono as Wine's own installer would.
const WINE: &str = r#"#!/bin/bash
case "$*" in
  *install_mono*) case "$WINEDLLOVERRIDES" in *mscoree*) exit 1;; esac; mkdir -p "$WINEPREFIX/drive_c/windows/mono/mono-2.0" ;;
  *.exe) echo "$WINEDLLOVERRIDES" > "$HOME/started"
    [ ! -e "$HOME/port" ] || { (exec 3<> "/dev/tcp/127.0.0.1/$(cat "$HOME/port")") 2>/dev/null && r=reached || r=cut; echo "$WINE_UWP_NET $WINE_UWP_BLOCK_NET $r" > "$HOME/net"; } ;;
esac
"#;
/// Gets Wine Mono, unless the test is without a network.
const TOOL: &str = r#"import os, sys
if len(sys.argv) > 1 and sys.argv[1] == "install-mono":
    off = os.path.exists(os.path.join(os.environ["HOME"], "offline"))
    print("FAILED\twine-mono\tno network" if off else "INSTALLED\twine-mono\t1\tx.msi")
"#;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn program(at: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// A 64-bit Windows program importing one DLL.
fn exe(dll: &str) -> Vec<u8> {
    let mut b = vec![0u8; 0x1200];
    let mut put = |at: usize, bytes: &[u8]| b[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, b"MZ");
    put(0x3c, &[0x40]);
    put(0x40, b"PE\0\0\x64\x86\x01");
    put(0x54, &[0xf0]);
    put(0x58, &0x20bu16.to_le_bytes());
    put(0x58 + 120, &0x1000u32.to_le_bytes());
    for (i, v) in [0x1000u32, 0x1000, 0x1000, 0x200].into_iter().enumerate() {
        put(0x148 + 8 + i * 4, &v.to_le_bytes());
    }
    put(0x200 + 12, &0x1800u32.to_le_bytes());
    put(0xa00, dll.as_bytes());
    b
}

impl Home {
    /// With wine-pogue, and a game that imports `dll` and has these files beside it.
    fn new(name: &str, dll: &str, beside: &[&str]) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-export-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        for (f, t) in [("bin/wine", WINE), ("bin/wineserver", "#!/bin/sh\n"), ("bin/wineboot", "#!/bin/sh\n"), ("bin/wine-pogue", "#!/bin/sh\n"), ("share/wine/uwp/uwptool.py", TOOL),
                       ("share/wine/wine.inf", ""), ("lib/wine/x86_64-windows/ntdll.dll", "")] {
            program(&h.0.join("wine").join(f), t);
        }
        let prefix = h.0.join("prefix");
        for d in ["drive_c/users/kim", "drive_c/windows/system32"] {
            std::fs::create_dir_all(prefix.join(d)).unwrap();
        }
        for f in ["system.reg", "user.reg", "userdef.reg"] {
            std::fs::write(prefix.join(f), "WINE REGISTRY Version 2\n").unwrap();
        }
        let kites = h.0.join("games/Kites/Kites.exe");
        for f in beside {
            program(&kites.with_file_name(f), "");
        }
        std::fs::create_dir_all(kites.parent().unwrap()).unwrap();
        std::fs::write(&kites, exe(dll)).unwrap();
        let list = h.0.join(ours(".local/share/pogue/windows"));
        std::fs::create_dir_all(&list).unwrap();
        let game = serde_json::json!({ "id": "kites", "title": "Kites", "exe": kites, "prefix": prefix, "kind": "Windows", "runner": "WinePogue" });
        std::fs::write(list.join("kites.json"), game.to_string()).unwrap();
        h
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut c = Command::new(program);
        c.env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("USER", "kim").env("LANG", "C").stdin(Stdio::null());
        c
    }

    /// Export it: what was said.
    fn export(&self) -> String {
        let o = self.export_with(&[]);
        assert!(o.status.success(), "{}", text(&o));
        text(&o)
    }

    fn export_with(&self, options: &[&str]) -> Output {
        std::fs::create_dir_all(self.0.join("out")).unwrap();
        self.command(env!("CARGO_BIN_EXE_pogue")).args(["--export", "win:kites"]).arg(self.0.join("out")).args(options)
            .env("WINE_UWP_DIR", self.0.join("wine")).output().unwrap()
    }

    /// Start the copy: the DLLs that are turned off for it.
    fn start(&self) -> String {
        let o = self.command(self.0.join("out/Kites/start.sh")).output().unwrap();
        assert!(o.status.success(), "{}", text(&o));
        std::fs::read_to_string(self.0.join("started")).unwrap()
    }

    fn mono_in_the_copy(&self) -> bool {
        self.0.join("out/Kites/prefix/drive_c/windows/mono/mono-2.0").is_dir()
    }
}

#[test]
fn a_game_that_uses_mono_has_it() {
    let h = Home::new("mono", "mscoree.dll", &[]);
    assert!(!h.export().contains("Mono"));
    assert!(h.mono_in_the_copy());
    let off = h.start();
    assert!(off.contains("winemenubuilder.exe=d") && !off.contains("mscoree"), "{off}");
}

/// Mono can't be had: that is said, and the copy doesn't leave .NET on, which would ask for it.
#[test]
fn without_mono_it_is_said() {
    let h = Home::new("offline", "mscoree.dll", &[]);
    std::fs::write(h.0.join("offline"), "").unwrap();
    assert!(h.export().contains("Wine Mono"));
    assert!(!h.mono_in_the_copy() && h.start().contains("mscoree=d"));
}

#[test]
fn a_game_with_its_own_dotnet_needs_no_mono() {
    let h = Home::new("own", "kernel32.dll", &["data_Kites_windows_x86_64/hostfxr.dll"]);
    assert!(!h.export().contains("Mono"));
    assert!(!h.mono_in_the_copy() && !h.start().contains("mscoree"));
}

#[test]
fn a_game_without_dotnet_has_it_off() {
    let h = Home::new("none", "kernel32.dll", &[]);
    assert!(!h.export().contains("Mono"));
    assert!(!h.mono_in_the_copy() && h.start().contains("mscoree=d"));
    // (nor does the copy have what updates wine-pogue)
    let wine = h.0.join("out/Kites/wine-pogue/bin");
    assert!(wine.join("wineserver").is_file() && !wine.join("wine-pogue").exists());
}

/// A copy is kept to what its game may reach here, or to what was asked for it: told to its Wine, which does it by itself, and
/// not made or started where it couldn't be. (There is a server on this computer to reach for.)
#[test]
fn a_copy_keeps_to_its_network() {
    let h = Home::new("net", "kernel32.dll", &[]);
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    std::fs::write(h.0.join("port"), server.local_addr().unwrap().port().to_string()).unwrap();
    program(&h.0.join("wine/lib/wine/i386-windows/ntdll.dll"), "");
    let (list, settings, conf) = (h.0.join(ours(".local/share/pogue/windows/kites.json")), h.0.join(ours(".config/pogue/settings.json")), h.0.join("out/Kites/game.conf"));
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let plain: serde_json::Value = serde_json::from_slice(&std::fs::read(&list).unwrap()).unwrap();
    let knows = |levels: &str| std::fs::write(h.0.join("wine/share/wine/uwp/runner"), format!("web electron\n{levels}")).unwrap();
    // (the setting for all, the game's own, the option): what its Wine is told, and whether it reaches the server
    let copy = |all: &str, own: &str, kind: &str, options: &[&str]| -> Result<String, String> {
        let _ = std::fs::remove_dir_all(h.0.join("out"));
        std::fs::write(&settings, format!(r#"{{"games_net":"{all}"}}"#)).unwrap();
        let mut g = plain.clone();
        g["kind"] = kind.into();
        if !own.is_empty() {
            g["net"] = own.into();
        }
        std::fs::write(&list, g.to_string()).unwrap();
        let o = h.export_with(options);
        if o.status.success() { start(&h) } else { Err(text(&o)) }
    };
    fn start(h: &Home) -> Result<String, String> {
        let _ = std::fs::remove_file(h.0.join("net"));
        let o = h.command(h.0.join("out/Kites/start.sh")).output().unwrap();
        std::fs::read_to_string(h.0.join("net")).map(|s| s.trim_end().to_string()).map_err(|_| text(&o))
    }
    knows("net lan\nnet remote\n");
    assert_eq!(copy("internet", "", "Windows", &[]).unwrap(), "  reached");
    for (all, own, option, told) in [("lan", "", "", "lan 0"), ("none", "", "", " 1"), ("remote", "", "", "remote 0"), ("internet", "lan", "", "lan 0"), ("none", "remote", "", "remote 0"),
        ("internet", "", "--internet-only", "remote 0"), ("internet", "none", "--local-net", "lan 0"), ("lan", "", "--block-net", " 1"), ("none", "lan", "--allow-net", "")] {
        let options: Vec<&str> = Some(option).filter(|o| !o.is_empty()).into_iter().collect();
        assert_eq!(copy(all, own, "Windows", &options).unwrap(), format!("{} reached", if told.is_empty() { " " } else { told }), "{all} {own} {option}");
    }
    // changed in its game.conf, and with a Wine that can't do it
    copy("lan", "", "Windows", &[]).unwrap();
    std::fs::write(h.0.join("out/Kites/wine-pogue/share/wine/uwp/runner"), "net remote\n").unwrap();
    assert!(start(&h).unwrap_err().contains("isn't started"));
    let text = std::fs::read_to_string(&conf).unwrap();
    std::fs::write(&conf, text.replace("LOCAL_NET=1", "LOCAL_NET=0")).unwrap();
    assert_eq!(start(&h).unwrap(), "  reached");
    knows("net lan\n");
    assert!(copy("internet", "", "Windows", &["--internet-only"]).unwrap_err().contains("Internet only, no local") && !h.0.join("out/Kites").exists());

    // DOSBox isn't one of Wine's programs: all or nothing
    assert_eq!(copy("internet", "", "Win3x", &[]).unwrap(), "  reached");
    for (all, options) in [("lan", &[][..]), ("internet", &["--internet-only"][..]), ("internet", &["--local-net"][..])] {
        let said = copy(all, "", "Win3x", options).unwrap_err();
        assert!(said.contains(r#"Choose "Internet" or "No network" for the copy"#) && !said.contains("Update") && !h.0.join("out/Kites").exists(), "{said}");
    }
    let can = Command::new("unshare").args(["--map-current-user", "--net", "true"]).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    match copy("internet", "none", "Win3x", &[]) {
        Ok(s) => assert!(can && s == " 1 cut", "{s}"),
        Err(e) => assert!(!can && e.contains("isn't started"), "{e}"),
    }
}
