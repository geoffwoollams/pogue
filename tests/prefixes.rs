//! The prefixes games run in, through Pogue's own commands: each test in a home of its own, with small scripts in place of
//! wine-pogue's Wine that do what matters here of what it does.
#![cfg(target_arch = "x86_64")]
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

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

/// As Wine does it: noted as done first, then the system folders one after the other (slowly, where $HOME/slow is), and skipped
/// where it is noted already. What it begins stops with its server.
const BOOT: &str = r#"[ -n "$WINEPREFIX" ] || exit 0
echo "$$" >> "$WINEPREFIX.pids"
inf=$(stat -c %Y "$(dirname "$0")/../share/wine/wine.inf")
[ "$(cat "$WINEPREFIX/.update-timestamp" 2>/dev/null)" = "$inf" ] && exit 0
echo "$inf" > "$WINEPREFIX/.update-timestamp"
echo made >> "$HOME/boots"
echo 'WINE REGISTRY Version 2' > "$WINEPREFIX/system.reg"
for d in x86_64:system32 i386:syswow64 arm:sysarm32; do
    mkdir -p "$WINEPREFIX/drive_c/windows/${d#*:}"
    for f in "$(dirname "$0")/../lib/wine/${d%:*}-windows"/*; do
        cp "$f" "$WINEPREFIX/drive_c/windows/${d#*:}/"
        [ ! -e "$HOME/slow" ] || sleep 0.05
    done
done
"#;

/// The game runs until it is ended, and what it starts beside itself too.
const WINE: &str = r#"[ -n "$WINEPREFIX" ] || exit 0
no_dotnet() {
    [ -e "$HOME/online" ] && exit 0
    printf 'wine: preparing the app package Toys.Phone (frameworks, components)\nFAILED\tMicrosoft.NETCore.App/x64\thttps://example.org/a.nupkg: <urlopen error [Errno -3] Temporary failure in name resolution>\n'
    exit 1
}
for a; do case "$a" in *.exe) g=$a ;; esac; done
[ -e "$WINEPREFIX/system.reg" ] || "$(dirname "$0")/wineboot" --init
mkdir -p "$WINEPREFIX/drive_c/users/$USER"
case "$g" in *kites*|*marbles*) ;; *phone*) no_dotnet ;; *) exit 0 ;; esac
echo "$$" >> "$WINEPREFIX.pids"
n=$(basename "$g" .exe)
setsid bash -c 'echo $$ >> "$WINEPREFIX.pids"; echo $$ > "$HOME/'"$n"'.more"; exec -a "C:\\Games\\more.exe" sleep 300' &
(exec -a 'C:\windows\system32\services.exe' sleep 300) &
echo $! > "$HOME/$n.services"; echo $! >> "$WINEPREFIX.pids"
echo $$ > "$HOME/$n.pid"
exec -a "$g" sleep 300
"#;

const SERVER: &str = r#"[ -n "$WINEPREFIX" ] || exit 0
case "$1" in
-k) echo ended >> "$HOME/ends"; [ ! -e "$WINEPREFIX.pids" ] || kill -9 $(cat "$WINEPREFIX.pids") 2>/dev/null; rm -f "$WINEPREFIX.pids" ;;
-w) exec -a wineserver python3 -I -c '
import os, sys, time
def runs(p):
    try: return "State:\tZ" not in open("/proc/%s/status" % p).read()
    except OSError: return False
pids = open(sys.argv[1]).read().split() if os.path.exists(sys.argv[1]) else []
while any(map(runs, pids)): time.sleep(.1)' "$WINEPREFIX.pids" ;;
esac
exit 0
"#;

/// The framework packages there are: Toys.Both for x64 and ARM, Toys.Pc for x64 only.
const TOOL: &str = r#"
import os, sys
what, args = sys.argv[1], sys.argv[2:]
have = lambda store: os.listdir(store) if os.path.isdir(store) else []
if what == "is-framework": sys.exit(1)
elif what == "info": print("Toys.Phone\tphone.exe")
elif what == "family": print("Toys.Phone_abc")
elif what == "resolve": print(os.path.join(args[0], args[1]))
elif what == "link-package":
    for n in os.listdir(args[0]):
        if not os.path.lexists(os.path.join(args[1], n)): os.symlink(os.path.join(args[0], n), os.path.join(args[1], n))
elif what == "download-frameworks":
    for n in ("Toys.Both", "Toys.Pc"):
        os.makedirs(os.path.join(args[1], n + "_1.0_x64"), exist_ok=True)
        print("DOWNLOADED\t%s\t1.0" % n)
elif what == "download-framework":
    if args[2:] != ["arm"] or args[0] != "Toys.Both": sys.exit("%s: no arm download of %s" % (args[0], args[0]))
    if not os.path.exists(os.path.expanduser("~/online")): sys.exit("%s: https://example.org/b.appx: no network" % args[0])
    os.makedirs(os.path.join(args[1], args[0] + "_1.0_arm"))
elif what == "link-frameworks":
    for n in ("Toys.Both", "Toys.Pc"):
        print("LINKED\t%s" % n if n + "_1.0_arm" in have(args[1]) else "MISSING\t%s\t1.0" % n)
"#;

fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(40);
    while !f() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Home {
    fn new(name: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-prefixes-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        for d in ["run", ".config/pogue", ".local/share/pogue/windows"].map(ours) {
            std::fs::create_dir_all(h.0.join(d)).unwrap();
        }
        let wine = h.0.join("ours");
        script(&wine.join("bin/wine"), WINE);
        script(&wine.join("bin/wineboot"), BOOT);
        script(&wine.join("bin/wineserver"), SERVER);
        std::fs::create_dir_all(wine.join("share/wine/uwp")).unwrap();
        std::fs::write(wine.join("share/wine/uwp/uwptool.py"), TOOL).unwrap();
        std::fs::write(wine.join("share/wine/wine.inf"), "").unwrap();
        for d in ["x86_64", "i386", "arm"] {
            let d = wine.join(format!("lib/wine/{d}-windows"));
            std::fs::create_dir_all(&d).unwrap();
            for n in (0..40).map(|n| format!("part{n:02}.dll")).chain(["ntdll.dll".into()]) {
                std::fs::write(d.join(n), "").unwrap();
            }
        }
        h
    }

    fn data(&self, p: &str) -> PathBuf {
        self.0.join(ours(&format!(".local/share/pogue/{p}")))
    }

    fn prefix(&self) -> PathBuf {
        self.data("prefixes/apps/toys")
    }

    /// A game in a folder of its own; all of them share a prefix.
    fn game(&self, id: &str) {
        let exe = self.0.join(playable(&format!("games/{id}/{id}.exe")));
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        let mut b = vec![0u8; 1024];
        b[..2].copy_from_slice(b"MZ");
        b[0x3c] = 0x40;
        b[0x40..0x46].copy_from_slice(b"PE\0\0\x64\x86");
        b[0x58..0x5a].copy_from_slice(&[0x0b, 0x02]);
        std::fs::write(&exe, b).unwrap();
        let g = serde_json::json!({ "id": id, "title": id, "exe": exe, "prefix": self.prefix(), "kind": "Windows", "runner": "WinePogue", "runner_family": "wine-pogue" });
        std::fs::write(self.data(&format!("windows/{id}.json")), g.to_string()).unwrap();
    }

    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("USER", "player")
            .env("XDG_RUNTIME_DIR", self.0.join("run")).env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("WINE_UWP_DIR", self.0.join("ours"))
            .stdin(Stdio::null()).stdout(Stdio::null()).process_group(0);
        c
    }

    fn start(&self, id: &str) -> Child {
        let _ = std::fs::remove_file(self.0.join(format!("{id}.pid")));
        self.pogue(&["--run", &format!("win:{id}")]).spawn().unwrap()
    }

    fn stop(&self, id: &str) {
        assert!(self.pogue(&["--stop", &format!("win:{id}")]).status().unwrap().success());
    }

    fn lines(&self, name: &str) -> usize {
        std::fs::read_to_string(self.0.join(name)).unwrap_or_default().lines().count()
    }

    fn runs(&self, name: &str) -> bool {
        let Ok(pid) = std::fs::read_to_string(self.0.join(name)) else { return false };
        std::fs::read_to_string(format!("/proc/{}/status", pid.trim())).is_ok_and(|s| !s.contains("State:\tZ"))
    }

    fn has(&self, folder: &str) -> usize {
        std::fs::read_dir(self.prefix().join("drive_c/windows").join(folder)).into_iter().flatten().count()
    }

    fn is_whole(&self) -> bool {
        ["system32", "syswow64", "sysarm32"].iter().all(|d| self.has(d) == 41)
    }
}

#[test]
fn a_prefix_left_half_made_is_finished() {
    let h = Home::new("half");
    h.game("kites");
    let save = h.prefix().join("drive_c/users/player/kites.sav");
    let slow = h.0.join("slow");

    // stopped in the middle of its first start, by Stop and by the power
    for (n, folder) in [(1, "syswow64"), (2, "sysarm32")] {
        std::fs::write(&slow, "").unwrap();
        let mut run = h.start("kites");
        until("Wine makes the prefix", || h.lines("boots") == n && h.has(folder) > 3);
        if n == 1 {
            h.stop("kites");
        } else {
            unsafe { libc::kill(-(run.id() as i32), libc::SIGKILL) };
        }
        run.wait().unwrap();
        assert!(!h.is_whole() && !h.runs("kites.pid"));
        std::fs::create_dir_all(save.parent().unwrap()).unwrap();
        std::fs::write(&save, "level 7").unwrap();
    }
    std::fs::remove_file(&slow).unwrap();
    let mut run = h.start("kites");
    until("the game runs", || h.runs("kites.pid"));
    assert!(h.is_whole());
    h.stop("kites");
    run.wait().unwrap();
    assert_eq!((h.lines("boots"), std::fs::read_to_string(&save).unwrap()), (3, "level 7".into()));

    // it isn't done again
    let mut run = h.start("kites");
    until("the game runs", || h.runs("kites.pid"));
    h.stop("kites");
    run.wait().unwrap();
    assert_eq!(h.lines("boots"), 3);

    // one that an older Pogue left half made says nothing of it; one that lacks a file or two is as it should be
    let old = |gone: std::ops::Range<usize>| {
        for f in [".pogue-complete", ".pogue-updating"] {
            let _ = std::fs::remove_file(h.prefix().join(f));
        }
        gone.for_each(|n| std::fs::remove_file(h.prefix().join(format!("drive_c/windows/sysarm32/part{n:02}.dll"))).unwrap());
        let mut run = h.start("kites");
        until("the game runs", || h.runs("kites.pid"));
        h.stop("kites");
        run.wait().unwrap();
        h.lines("boots")
    };
    assert_eq!((old(0..2), h.has("sysarm32")), (3, 39));
    assert_eq!((old(10..30), h.is_whole()), (4, true));
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "level 7");
}

/// Two games share a prefix, as all Store apps do: stopping one of them leaves the other, and what Wine runs for both.
#[test]
fn stopping_one_of_two_games_in_a_prefix() {
    let h = Home::new("two");
    let (first, second) = ("kites", "marbles");
    h.game(first);
    h.game(second);
    for (stopped, other) in [(second, first), (first, second)] {
        let mut runs = [first, second].map(|g| {
            let run = h.start(g);
            until("it runs", || h.runs(&format!("{g}.pid")) && h.runs(&format!("{g}.more")) && std::fs::read_dir(h.data("play")).unwrap().flatten()
                .any(|f| f.file_name().to_string_lossy().contains(g) && std::fs::read_to_string(f.path()).is_ok_and(|t| t.contains("prefix="))));
            run
        });
        let ends = h.lines("ends");
        h.stop(stopped);
        runs[usize::from(stopped == second)].wait().unwrap();
        assert!(!h.runs(&format!("{stopped}.pid")) && !h.runs(&format!("{stopped}.more")), "all of {stopped} ends");
        assert!(h.runs(&format!("{other}.pid")) && h.runs(&format!("{other}.more")), "{other} goes on");
        assert!([first, second].iter().all(|g| h.runs(&format!("{g}.services"))));
        assert_eq!(h.lines("ends"), ends);
        // the last one ends Wine too
        h.stop(other);
        runs[usize::from(other == second)].wait().unwrap();
        assert!(h.lines("ends") > ends && ![first, second].iter().any(|g| h.runs(&format!("{g}.services"))));
    }
}

/// A game that ends by itself has ended, also where another one goes on in its prefix: its time isn't counted any further.
#[test]
fn a_game_ends_beside_another() {
    let h = Home::new("beside");
    let (first, second) = ("kites", "marbles");
    h.game(first);
    h.game(second);
    for (ended, other) in [(second, first), (first, second)] {
        let mut runs = [first, second].map(|g| {
            let run = h.start(g);
            until("it runs", || h.runs(&format!("{g}.pid")) && h.runs(&format!("{g}.more")));
            run
        });
        let i = usize::from(ended == second);
        let end = |what: &str| {
            let pid: i32 = std::fs::read_to_string(h.0.join(format!("{ended}.{what}"))).unwrap().trim().parse().unwrap();
            unsafe { libc::kill(pid, libc::SIGTERM) };
        };
        // what it started beside itself is the game too
        end("pid");
        std::thread::sleep(Duration::from_secs(4));
        assert!(runs[i].try_wait().unwrap().is_none(), "a part of {ended} still runs");
        end("more");
        let late = Instant::now() + Duration::from_secs(12);
        while runs[i].try_wait().unwrap().is_none() {
            assert!(Instant::now() < late, "the session of {ended} goes on without it");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(h.runs(&format!("{other}.pid")) && h.runs(&format!("{other}.more")), "{other} goes on");
        assert!([first, second].iter().all(|g| h.runs(&format!("{g}.services"))));
        let r: serde_json::Value = serde_json::from_slice(&std::fs::read(h.data(&format!("play/win:{ended}.json"))).unwrap()).unwrap();
        assert!(r["last_seconds"].as_u64().unwrap() < 20, "{r}");
        h.stop(other);
        runs[1 - i].wait().unwrap();
    }
}

/// An app for a phone, and what adding it says.
fn phone(h: &Home) -> impl Fn() -> (String, String) + '_ {
    let package = h.0.join(playable("games/phone"));
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("phone.exe"), "MZ").unwrap();
    std::fs::write(package.join("AppxManifest.xml"), r#"<Package><Identity Name="Toys.Phone" Version="1.0.0.0" Publisher="CN=Toys" ProcessorArchitecture="arm"/>
<Properties><DisplayName>Phone</DisplayName></Properties><Applications><Application Id="App" Executable="phone.exe"/></Applications></Package>"#).unwrap();
    move || {
        let o = h.pogue(&["--test-app-add", package.to_str().unwrap(), "download"]).stdout(Stdio::piped()).stderr(Stdio::piped()).output().unwrap();
        assert!(o.status.success(), "{o:?}");
        (String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string())
    }
}

/// An app for ARM gets its framework packages for ARM, and is told of those there are none of.
#[test]
fn an_arm_apps_framework_packages() {
    let h = Home::new("arm");
    let add = phone(&h);
    let store = h.0.join(ours(".local/share/wine-pogue/frameworks"));
    let (_, said) = add();
    assert!(said.contains("couldn't download the framework package Toys.Both: https://example.org/b.appx: no network"), "{said}");
    std::fs::write(h.0.join("online"), "").unwrap();
    let (lines, said) = add();
    assert!(lines.contains("Downloaded the framework package Toys.Both") && !lines.contains("Downloaded the framework package Toys.Pc"), "{lines}");
    assert!(!said.contains("Toys.Both") && said.contains("needs the framework package Toys.Pc"), "{said}");
    assert!(store.join("Toys.Both_1.0_arm").is_dir() && !store.join("Toys.Both_1.0_x64").exists());
}

/// One that can't begin because its .NET couldn't be downloaded says so.
#[test]
fn an_app_without_its_dotnet() {
    let h = Home::new("dotnet");
    phone(&h)();
    let run = || {
        h.pogue(&["--run", "Toys.Phone"]).stderr(Stdio::null()).status().unwrap();
        let r: serde_json::Value = serde_json::from_slice(&std::fs::read(h.data("play/Toys.Phone.json")).unwrap()).unwrap();
        r["last_error"].as_str().map(String::from)
    };
    assert_eq!(run().as_deref(), Some("couldn't download .NET: Temporary failure in name resolution"));
    std::fs::write(h.0.join("online"), "").unwrap();
    assert_eq!(run(), None);
}
