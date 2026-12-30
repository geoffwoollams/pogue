//! A controller for one start of a game, and the same game twice, through Pogue's own commands: each test in a home of its
//! own, with small scripts in place of what games run on.
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{ours, playable};

const PAD: &str = "030000005e0400008e02000014010000";

/// A console's runner that has the rule, as its text says.
const CONSOLE: &str = r#"#!/bin/bash
# pogue-controllers
D=$XBOX_POGUE_DATA; mkdir -p "$D"
case "$1" in
  settings) [ -f "$HOME/old" ] || echo '[{"name":"--only-players"}]' ;;
  controllers) echo '[{"id":"030000005e0400008e02000014010000","name":"Pad"},{"id":"030000005e0400008e02000014010000#2","name":"Pad"}]' ;;
  launch) echo "$POGUE_CONTROLLERS $POGUE_START $*" > "$D/started"; env > "$D/env"; trap 'rm -f "$D/running"; exit 0' TERM; touch "$D/running"; while :; do sleep 0.05; done ;;
esac
"#;

/// Android: its games are files in games/, and `launch` runs until `stop`.
const ANDROID: &str = r#"#!/bin/bash
H=$WAYDROID_POGUE_HOME; mkdir -p "$H/games"; echo "[$WAYDROID_POGUE_SYSTEM] $*" >> "$H/calls"
case "$1" in
  check) echo '{"setup":[],"translator":"ndk","images":true,"wayland":"/run/x"}' ;;
  version) [ -f "$HOME/old" ] && echo 1.0 || echo '{"version":"2.0","can":["second-home","with","install-from","internet-only"]}' ;;
  controllers) echo '[{"id":"030000005e0400008e02000014010000","name":"Pad"}]' ;;
  apps) s=; printf '['; for g in "$H"/games/*; do [ -f "$g" ] || continue; printf '%s{"package":"%s","label":"Kites","version":"1"}' "$s" "$(basename "$g")"; s=,; done; echo ']' ;;
  install) mkdir -p "$H/data"; cp "$3/games/$4" "$H/games/" && echo '[]' ;;
  uninstall) rm "$H/games/$2"; rm -rf "$H/saves" ;;
  backup) python3 -Ic 'import sys, os, zipfile
h, p, to = sys.argv[1:]; z = zipfile.ZipFile(to, "x"); z.writestr("backup.json", "{\"package\":\"%s\"}" % p); z.writestr("apk/base.apk", "a")
if os.path.exists(h + "/saves"): z.write(h + "/saves/one", "data/files/save")' "$H" "$2" "$3" ;;
  restore) python3 -Ic 'import sys, os, zipfile
h, f = sys.argv[1:]; os.makedirs(h + "/saves"); open(h + "/saves/one", "wb").write(zipfile.ZipFile(f).read("data/files/save"))' "$H" "$2" && echo '[]' ;;
  packages) echo '[]' ;;
  purge) rm -rf "$H/data" ;;
  launch) env > "$H/env"; touch "$H/running"; while [ -f "$H/running" ]; do sleep 0.05; done ;;
  stop) rm -f "$H/running" ;;
  --help) echo "launch PACKAGE [--controller ID] disablenet" >&2 ;;
esac
"#;

const WINE: &str = r#"#!/bin/bash
echo "$POGUE_CONTROLLERS $POGUE_START $*" > "$WINEPREFIX/started"; env > "$WINEPREFIX/env"; touch "$WINEPREFIX/running"
trap 'rm -f "$WINEPREFIX/running"; exit 0' TERM; for i in {1..600}; do sleep 0.05; done
"#;
const WINEBOOT: &str = r#"#!/bin/bash
mkdir -p "$WINEPREFIX/drive_c/windows/system32" "$WINEPREFIX/drive_c/users/kim" "$WINEPREFIX/dosdevices"; ln -sfn ../drive_c "$WINEPREFIX/dosdevices/c:"
[ -e "$WINEPREFIX/system.reg" ] || echo "WINE REGISTRY Version 2" | tee "$WINEPREFIX/user.reg" > "$WINEPREFIX/system.reg"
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

impl Home {
    fn new(name: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-controllers-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        std::fs::create_dir_all(h.0.join("run")).unwrap();
        h.program("bin/newuidmap", "#!/bin/sh\n");
        h
    }
    fn p(&self, p: &str) -> PathBuf {
        self.0.join(ours(p))
    }
    fn write(&self, p: &str, text: &str) -> PathBuf {
        let p = self.p(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        p
    }
    fn program(&self, p: &str, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(self.write(p, text), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    fn read(&self, p: &str) -> String {
        std::fs::read_to_string(self.p(p)).unwrap_or_default()
    }
    fn there(&self, p: &str) -> bool {
        self.p(p).symlink_metadata().is_ok()
    }
    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        let path = format!("{}:{}", self.0.join("bin").display(), std::env::var("PATH").unwrap());
        c.args(args).env_clear().env("PATH", path).env("HOME", &self.0).env("XDG_RUNTIME_DIR", self.0.join("run")).env("USER", "kim").env("WAYLAND_DISPLAY", "none")
            .env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("WINE_UWP_DIR", self.0.join("wine")).stdin(Stdio::null());
        c
    }
    fn ok(&self, args: &[&str]) -> String {
        let o = self.pogue(args).output().unwrap();
        assert!(o.status.success(), "{args:?}: {}", text(&o));
        text(&o)
    }
    /// Start a game, until this file says that it runs.
    fn play(&self, args: &[&str], running: &str) -> Child {
        let game = self.pogue(&[&["--run"], args].concat()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        self.wait(running, || self.there(running));
        game
    }
    fn wait(&self, what: &str, f: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(40);
        while !f() {
            assert!(Instant::now() < until, "waiting for {what}: {:?}", self.logs());
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    fn logs(&self) -> Vec<String> {
        let all = std::fs::read_dir(self.p(".local/share/pogue/play")).into_iter().flatten().flatten();
        all.map(|e| format!("{:?}: {}", e.file_name(), std::fs::read_to_string(e.path()).unwrap_or_default())).collect()
    }
    fn stop(&self, key: &str, mut game: Child) {
        self.ok(&["--stop", key]);
        game.wait().unwrap();
    }
    /// The line of a running game's marker with this name.
    fn marker(&self, key: &str, name: &str) -> Option<String> {
        self.read(&format!(".local/share/pogue/play/{key}.running")).lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('=').map(str::to_string))
    }
    /// What the programs that run say of their controllers.
    fn notes(&self) -> String {
        let all = std::fs::read_dir(self.0.join("run/pogue-controllers")).into_iter().flatten().flatten();
        all.map(|e| std::fs::read_to_string(e.path()).unwrap_or_default()).collect()
    }
    fn chosen(&self, key: &str, id: &str, name: &str) {
        self.write(".local/share/pogue/controllers.json", &format!(r#"{{"{key}":{{"controller":{{"id":"{id}","name":"{name}"}}}}}}"#));
    }
}

/// A Windows game in this prefix.
fn windows_game(h: &Home, prefix: &str) {
    for (f, t) in [("system.reg", "WINE REGISTRY Version 2\n\n[Software\\\\Kite Makers\\\\Kites] 1\n\"Path\"=\"C:\\\\Kites\"\n"), ("user.reg", "WINE REGISTRY Version 2\n"),
                   ("drive_c/Kites/kites.exe", "MZ"), ("drive_c/Kites/save", "first"), ("drive_c/users/kim/x", "first"), ("drive_c/windows/a", "")] {
        h.write(&format!("{prefix}/{f}"), t);
    }
    // (the head of a 64-bit program)
    let mut exe = vec![0u8; 512];
    for (at, what) in [(0, &b"MZ"[..]), (0x3c, &[0x80]), (0x80, b"PE\0\0\x64\x86"), (0x94, &[0xf0]), (0x98, &[0x0b, 0x02])] {
        exe[at..at + what.len()].copy_from_slice(what);
    }
    std::fs::write(h.p(&format!("{prefix}/drive_c/Kites/kites.exe")), exe).unwrap();
    let set = serde_json::json!({ "id": "kites", "title": "Kites", "exe": h.p(&format!("{prefix}/drive_c/Kites/kites.exe")), "prefix": h.p(prefix),
                                  "kind": "Windows", "runner": "WinePogue", "created_prefix": true });
    h.write(".local/share/pogue/windows/kites.json", &set.to_string());
}

#[test]
fn a_consoles_game() {
    let h = Home::new("console");
    let game = h.write(&playable("games/Kites.iso"), "x");
    h.program(".local/share/pogue/xbox/runtime/xbox-pogue", CONSOLE);
    h.write(".local/share/pogue/xbox/installed.json", r#"{"parts":{},"ready":true}"#);
    h.write(".local/share/pogue/xbox/games.json", &format!(r#"{{"1":{{"path":"{}","name":"Kites","title_id":"00000001","version":1}}}}"#, game.display()));
    let (one, two) = (".local/share/pogue/xbox/data", ".local/share/pogue/xbox/data-2");
    let (runs, runs2) = (format!("{one}/running"), format!("{two}/running"));

    // as always, but for a name of its own
    let g = h.play(&["xbox:1"], &runs);
    let said = h.read(&format!("{one}/started"));
    assert!(said.starts_with("1 pogue-") && !said.contains("--player") && !said.contains("--only-players"), "{said}");
    assert_eq!(h.marker("xbox:1", "name").as_deref(), said.split(' ').nth(1));
    assert_eq!(h.marker("xbox:1", "waits"), None);
    h.stop("xbox:1", g);

    // the one that was chosen, and the keyboard
    h.chosen("xbox:1", PAD, "Pad");
    let g = h.play(&["xbox:1"], &runs);
    let said = h.read(&format!("{one}/started"));
    assert!(said.trim_end().ends_with(&format!("--player {PAD}=1 --player keyboard=1 --only-players")) && h.marker("xbox:1", "waits").is_none(), "{said}");
    h.stop("xbox:1", g);
    // one that isn't plugged in is waited for
    h.chosen("xbox:1", "05000000000000000000000000000000", "Red pad");
    let g = h.play(&["xbox:1"], &runs);
    assert!(h.read(&format!("{one}/started")).contains("--player 05000000000000000000000000000000=1"));
    assert_eq!(h.marker("xbox:1", "waits").as_deref(), Some("Red pad"));

    // once more beside it, with another one, by its name too; each ends by itself
    let g2 = h.play(&["xbox:1", "--player", "2", "--windowed", "--controller", &format!("{PAD}#2")], &runs2);
    let said2 = h.read(&format!("{two}/started"));
    assert!(said2.contains(&format!("--player {PAD}#2=1")) && said2.contains("--windowed"), "{said2}");
    assert_ne!(said2.split(' ').nth(1), h.read(&format!("{one}/started")).split(' ').nth(1));
    h.stop("xbox:1", g);
    assert!(!h.there(&runs) && h.there(&runs2));
    let o = h.pogue(&["--test-remove-game", "xbox:1", "--go"]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("is running"), "{}", text(&o));
    h.stop("xbox:1+2", g2);
    assert!(!h.there(&runs2) && h.there(".local/share/pogue/play/xbox:1+2.json"));

    let o = h.pogue(&["--run", "xbox:1", "--controller", "Blue"]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains(PAD) && text(&o).contains("Pad"), "{}", text(&o));
    // a runner without the rule: what was chosen counts for nothing, and nothing can be asked for
    h.write("old", "");
    let g = h.play(&["xbox:1"], &runs);
    assert!(!h.read(&format!("{one}/started")).contains("--player"));
    h.stop("xbox:1", g);
    for more in [["--controller", "Pad"], ["--player", "2"]] {
        assert!(!h.pogue(&[&["--run", "xbox:1"][..], &more].concat()).status().unwrap().success());
    }
    // it goes with the game
    h.ok(&["--test-remove-game", "xbox:1", "--go"]);
    assert_eq!(h.read(".local/share/pogue/controllers.json").trim(), "{}");
    assert!(!h.there(".local/share/pogue/play/xbox:1+2.json") && game.exists());
}

#[test]
fn an_android_game_twice() {
    let h = Home::new("android");
    h.program(".local/share/pogue/android/runtime/waydroid-pogue", ANDROID);
    h.write(".local/share/pogue/android/installed.json", r#"{"parts":{},"ready":true}"#);
    let (one, two) = (".local/share/waydroid-pogue", ".local/share/waydroid-pogue-2");
    for f in ["games/com.kites", "games/com.other", "saves/one", "rootfs/system.stamp", "rootfs/vendor.stamp"] {
        h.write(&format!("{one}/{f}"), "first");
    }
    let (runs, runs2) = (format!("{one}/running"), format!("{two}/running"));
    h.chosen("android:com.kites", PAD, "Pad");
    let g = h.play(&["android:com.kites"], &runs);
    let last = |home: &str| h.read(&format!("{home}/calls")).lines().filter(|l| l.contains(" launch ")).last().unwrap_or_default().to_string();
    assert_eq!(last(one), format!("[] launch com.kites --controller {PAD}"));

    let g2 = h.play(&["android:com.kites", "--player", "2", "--windowed"], &runs2);
    let main = h.p(one).display().to_string();
    assert_eq!(last(two), format!("[{main}] launch com.kites --with {main} --windowed"));
    assert!(h.read(&format!("{two}/calls")).contains(&format!("[{main}] install --from {main} com.kites")));
    // its saves are its own, and ending one leaves the other
    h.write(&format!("{two}/saves/one"), "second");
    h.stop("android:com.kites", g);
    assert!(h.there(&runs2) && !h.there(&runs));
    h.stop("android:com.kites+2", g2);

    // uninstalled: the saves of both are kept, each for its own, and an Android without games goes
    h.ok(&["--test-android-remove", "android:com.kites", "--keep"]);
    assert!(!h.there(two) && h.there(&format!("{one}/games/com.other")) && !h.there(&format!("{one}/games/com.kites")));
    assert!(h.there(".local/share/pogue/android/kept/com.kites.zip") && h.there(".local/share/pogue/android/kept-2/com.kites.zip"));
    assert_eq!(h.read(".local/share/pogue/controllers.json").trim(), "{}");
    h.write(&format!("{one}/games/com.kites"), "first");
    let g2 = h.play(&["android:com.kites", "--player", "2"], &runs2);
    assert_eq!(h.read(&format!("{two}/saves/one")), "second");
    h.stop("android:com.kites+2", g2);

    // kept to the internet, the two have no cable
    h.write(".local/share/pogue/android/options.json", r#"{"com.kites":{"block_net":true,"net":"none","net_level":"remote"}}"#);
    let g2 = h.play(&["android:com.kites", "--player", "2"], &runs2);
    assert!(last(two).ends_with("launch com.kites --internet-only"), "{}", last(two));
    h.stop("android:com.kites+2", g2);
    h.write(".local/share/pogue/android/options.json", "{}");

    // one that can't
    h.write("old", "");
    let o = h.pogue(&["--run", "android:com.kites", "--player", "2"]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("can't run for player 2"), "{}", text(&o));
}

#[test]
fn a_windows_game_twice() {
    let h = Home::new("windows");
    for (p, t) in [("bin/wine", WINE), ("bin/wineboot", WINEBOOT), ("bin/wineserver", "#!/bin/sh\n")] {
        h.program(&format!("wine/{p}"), t);
    }
    h.write("wine/share/wine/uwp/uwptool.py", "print('[]')\n");
    h.write("wine/share/wine/uwp/runner", "net lan\n");
    let prefix = ".local/share/pogue/prefixes/apps/Kites";
    windows_game(&h, prefix);
    let own = ".local/share/pogue/players/kites-2";
    let (runs, runs2) = (format!("{prefix}/running"), format!("{own}/running"));

    // a wine-pogue that doesn't have the rule yet
    for more in [["--controller", "keyboard"], ["--player", "2"]] {
        assert!(!h.pogue(&[&["--run", "win:kites"][..], &more].concat()).status().unwrap().success());
    }
    h.write("wine/share/wine/uwp/runner", "net lan\ncontrollers\n");
    let g = h.play(&["win:kites", "--controller", PAD], &runs);
    let name = h.marker("win:kites", "name").unwrap();
    // Pogue itself holds it, for as long as the game runs
    let notes = h.notes();
    assert!(notes.contains(&format!("start {name}\n")) && notes.contains("takes given"), "{notes}");
    assert_eq!(h.marker("win:kites", "waits").as_deref(), Some(PAD));
    let g2 = h.play(&["win:kites", "--player", "2"], &runs2);
    assert!(h.read(&format!("{own}/started")).contains(&h.p(&format!("{own}/drive_c/Kites/kites.exe")).display().to_string()), "{}", h.read(&format!("{own}/started")));
    assert!(h.read(&format!("{own}/system.reg")).contains("Kite Makers") && !h.there(&format!("{own}/drive_c/users/kim/x")));
    h.write(&format!("{own}/drive_c/Kites/save"), "second");
    h.stop("win:kites", g);
    assert!(h.there(&runs2) && !h.there(&runs), "{} {}", h.there(&runs2), h.there(&runs));
    assert!(!h.notes().contains("takes given"), "{}", h.notes());
    h.stop("win:kites+2", g2);
    let g2 = h.play(&["win:kites", "--player", "2"], &runs2);
    h.stop("win:kites+2", g2);
    assert_eq!((h.read(&format!("{own}/drive_c/Kites/save")), h.read(&format!("{prefix}/drive_c/Kites/save"))), ("second".into(), "first".into()));
}

/// A DOS game has a controller of its own where both wine-pogue and its DOSBox-X can do that, and no second copy.
#[test]
fn a_dos_game() {
    let h = Home::new("dos");
    for (p, t) in [("bin/wine", WINE), ("bin/wineboot", WINEBOOT), ("bin/wineserver", "#!/bin/sh\n")] {
        h.program(&format!("wine/{p}"), t);
    }
    h.write("wine/share/wine/uwp/uwptool.py", "print('[]')\n");
    h.write("wine/share/wine/uwp/runner", "controllers\n");
    h.write("wine/lib/wine/i386-windows/ntdll.dll", "");
    h.program(".local/share/wine-pogue/dosbox-x/bin/dosbox-x", "#!/bin/sh\n");
    h.write(".local/share/wine-pogue/dosbox-x/FEATURES", "embed keys nt\n");
    let prefix = ".local/share/pogue/prefixes/apps/Kites";
    h.write(&format!("{prefix}/system.reg"), "WINE REGISTRY Version 2\n");
    h.write(&format!("{prefix}/user.reg"), "WINE REGISTRY Version 2\n");
    let exe = h.write(&playable("games/KITES.EXE"), "MZ");
    let set = serde_json::json!({ "id": "kites", "title": "Kites", "exe": exe, "prefix": h.p(prefix), "kind": "Dos", "runner": "WinePogue" });
    h.write(".local/share/pogue/windows/kites.json", &set.to_string());
    let given = ["--run", "win:kites", "--controller", PAD];
    assert!(!h.pogue(&given).status().unwrap().success());
    h.write(".local/share/wine-pogue/dosbox-x/FEATURES", "embed keys nt controllers\n");
    assert!(!h.pogue(&["--run", "win:kites", "--player", "2"]).status().unwrap().success());
    let g = h.play(&given[1..], &format!("{prefix}/running"));
    assert!(h.notes().contains("takes given"));
    h.stop("win:kites", g);
}

/// The Xbox or PS button opens the in-game menu while Steam runs only when that is turned on, and never in Steam's gaming mode.
#[test]
fn the_home_button_with_steam() {
    let h = Home::new("home");
    let game = h.write(&playable("games/Kites.iso"), "x");
    h.program(".local/share/pogue/xbox/runtime/xbox-pogue", CONSOLE);
    h.write(".local/share/pogue/xbox/installed.json", r#"{"parts":{},"ready":true}"#);
    h.write(".local/share/pogue/xbox/games.json", &format!(r#"{{"1":{{"path":"{}","name":"Kites","title_id":"00000001","version":1}}}}"#, game.display()));
    h.program(".local/share/pogue/android/runtime/waydroid-pogue", ANDROID);
    h.write(".local/share/pogue/android/installed.json", r#"{"parts":{},"ready":true}"#);
    h.write(".local/share/waydroid-pogue/games/com.kites", "x");
    for (p, t) in [("bin/wine", WINE), ("bin/wineboot", WINEBOOT), ("bin/wineserver", "#!/bin/sh\n")] {
        h.program(&format!("wine/{p}"), t);
    }
    h.write("wine/share/wine/uwp/uwptool.py", "print('[]')\n");
    let prefix = ".local/share/pogue/prefixes/apps/Kites";
    windows_game(&h, prefix);
    let games = [("xbox:1", ".local/share/pogue/xbox/data"), ("android:com.kites", ".local/share/waydroid-pogue"), ("win:kites", prefix)];
    // (the third: turned off, but set for whatever started this Pogue)
    for (settings, desktop, before, passed) in [("{}", "KDE", None, false), (r#"{"home_with_steam":true}"#, "KDE", None, true), ("{}", "KDE", Some("1"), false),
                                                (r#"{"home_with_steam":true}"#, "gamescope", None, false)] {
        h.write(".config/pogue/settings.json", settings);
        for (id, data) in games {
            let _ = std::fs::remove_file(h.p(&format!("{data}/env")));
            let mut c = h.pogue(&["--run", id]);
            c.env("XDG_CURRENT_DESKTOP", desktop).envs(before.map(|b| ("POGUE_OVERLAY_HOME_WITH_STEAM", b))).stdout(Stdio::null()).stderr(Stdio::null());
            let game = c.spawn().unwrap();
            h.wait(id, || h.there(&format!("{data}/running")));
            let env = h.read(&format!("{data}/env"));
            let has: Vec<&str> = env.lines().filter(|l| l.starts_with("POGUE_OVERLAY_HOME_WITH_STEAM")).collect();
            assert!(env.contains("HOME=") && has == if passed { vec!["POGUE_OVERLAY_HOME_WITH_STEAM=1"] } else { vec![] }, "{id} {settings} {desktop}: {has:?}");
            h.stop(id, game);
        }
    }
}

/// Where the shared folder can't be, everything is as without it.
#[test]
fn without_the_rule() {
    let h = Home::new("without");
    let game = h.write(&playable("games/Kites.iso"), "x");
    h.program(".local/share/pogue/xbox/runtime/xbox-pogue", CONSOLE);
    h.write(".local/share/pogue/xbox/installed.json", r#"{"parts":{},"ready":true}"#);
    h.write(".local/share/pogue/xbox/games.json", &format!(r#"{{"1":{{"path":"{}","name":"Kites","title_id":"00000001","version":1}}}}"#, game.display()));
    assert!(Path::new("/proc/self").exists());
    let mut g = h.pogue(&["--run", "xbox:1"]).env("XDG_RUNTIME_DIR", "/proc/self").env("POGUE_CONTROLLERS", "1").env("POGUE_START", "another").spawn().unwrap();
    h.wait("the game", || h.there(".local/share/pogue/xbox/data/running"));
    let said = h.read(".local/share/pogue/xbox/data/started");
    assert!(said.starts_with("  launch "), "{said}");
    h.ok(&["--stop", "xbox:1"]);
    g.wait().unwrap();
}
